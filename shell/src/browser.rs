//! The browser window: a toolbar (back, forward, reload, the address bar,
//! a loading mark) above the page, as one `sovereign-wire` v3 window.
//!
//! [`Browser`] is a deterministic state machine like Sovereign OS's other
//! clients: compositor events go in ([`Browser::handle`]), the engine is
//! driven through [`WebEngine`] and its notices come back in
//! ([`Browser::pump`]), and requests come out ([`Browser::take_requests`]).
//! The page's pixels are the engine's: each frame is copied into the
//! window image below the toolbar, and one commit is in flight at a time.
//!
//! Keys: Ctrl+L focuses the address bar (Enter loads, Esc goes back to the
//! page), F5 or Ctrl+R reloads, Alt+Left/Right go back and forward;
//! everything else goes to whichever has the keyboard. The window is
//! resizable: a `Configure` resizes the page area.

use sovereign_gfx::color::{Color, rgb};
use sovereign_gfx::{Damage, Font, Image, Rect};
use sovereign_wire::{Area, Event, KeyState, PointerButton, Request, VERSION, mods};

use crate::address;
use crate::engine::{Button, Input, Notice, WebEngine};

/// The name the browser gives the compositor.
pub const NAME: &str = "sovereign-browser";
/// Window title (after the page's own).
pub const TITLE: &str = "Sovereign Browser";
/// The browser's window id.
pub const WINDOW: u32 = 1;
/// The window's content size where the screen has room.
pub const SIZE: (u32, u32) = (1024, 640);
/// The smallest content size.
pub const MIN_SIZE: (u32, u32) = (480, 320);

/// Toolbar background.
pub const BAR: Color = rgb(0x1f, 0x23, 0x2d);
/// Toolbar text and icons.
pub const BAR_INK: Color = rgb(0xd5, 0xd9, 0xe2);
/// A button that cannot be used.
pub const BAR_DIM: Color = rgb(0x5c, 0x63, 0x70);
/// The address field.
pub const FIELD: Color = rgb(0x2b, 0x30, 0x3c);
/// The address field with the keyboard.
pub const FIELD_ACTIVE: Color = rgb(0x34, 0x3a, 0x48);
/// The focus ring, caret and loading mark.
pub const ACCENT: Color = rgb(0x4f, 0x8c, 0xff);
/// An error in the address bar.
pub const ERROR: Color = rgb(0xff, 0x7b, 0x86);
/// The page area before the first frame.
pub const BLANK: Color = rgb(0xff, 0xff, 0xff);

/// Linux key codes the browser uses itself.
mod keys {
    pub const ESC: u16 = 1;
    pub const BACKSPACE: u16 = 14;
    pub const ENTER: u16 = 28;
    pub const KPENTER: u16 = 96;
    pub const R: u16 = 19;
    pub const L: u16 = 38;
    pub const F5: u16 = 63;
    pub const HOME: u16 = 102;
    pub const LEFT: u16 = 105;
    pub const RIGHT: u16 = 106;
    pub const END: u16 = 107;
    pub const DELETE: u16 = 111;
}

/// Toolbar buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    Back,
    Forward,
    Reload,
}

/// 8x8 icons, drawn at the toolbar's scale.
const ICON_BACK: [&str; 8] =
    ["...#....", "..##....", ".#######", "########", ".#######", "..##....", "...#....", "........"];
const ICON_FORWARD: [&str; 8] =
    ["....#...", "....##..", "#######.", "########", "#######.", "....##..", "....#...", "........"];
const ICON_RELOAD: [&str; 8] =
    ["..####.#", ".#....##", "#....###", "#.......", "#.......", ".#....#.", "..####..", "........"];
const ICON_STOP: [&str; 8] =
    ["#......#", ".#....#.", "..#..#..", "...##...", "...##...", "..#..#..", ".#....#.", "#......#"];

/// Sizes from the screen's font.
#[derive(Clone, Copy, Debug)]
struct Metrics {
    font: &'static Font,
    /// Toolbar height.
    bar: i32,
    /// Icon scale (pixels per icon cell).
    scale: i32,
    pad: i32,
}

impl Metrics {
    fn new(screen_height: u32) -> Self {
        let font = Font::for_screen(screen_height);
        let pad = (font.width as i32 / 2).max(4);
        let bar = font.height as i32 + 2 * pad + 4;
        let scale = (font.height as i32 / 8).max(1);
        Self { font, bar, scale, pad }
    }

    fn button(&self, i: i32) -> Rect {
        let side = self.bar - 2 * self.pad + 4;
        Rect::new(self.pad + i * (side + self.pad / 2), (self.bar - side) / 2, side, side)
    }

    fn field(&self, width: u32) -> Rect {
        let x = self.button(3).x + self.pad / 2;
        let h = self.bar - 2 * self.pad + 4;
        Rect::new(x, (self.bar - h) / 2, (width as i32 - x - self.bar).max(16), h)
    }

    fn mark(&self, width: u32) -> Rect {
        let s = self.font.height as i32 / 2;
        Rect::new(width as i32 - self.bar / 2 - s / 2, (self.bar - s) / 2, s, s)
    }
}

/// Who has the keyboard inside the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    /// The address bar.
    Address,
    /// The page.
    Page,
}

/// The browser window's state.
#[derive(Debug)]
pub struct Browser {
    m: Option<Metrics>,
    share: String,
    size: (u32, u32),
    image: Option<Image>,
    /// The page's latest frame.
    page: Option<Image>,
    damage: Option<Damage>,
    waiting: bool,
    serial: u32,
    out: Vec<Request>,
    log: Vec<String>,
    closed: bool,
    window_focused: bool,
    focus: Focus,
    /// The address bar's text and caret (a char index).
    text: String,
    caret: usize,
    /// Why the last typed address was refused.
    error: Option<String>,
    url: String,
    title: Option<String>,
    shown_title: String,
    loading: bool,
    back: bool,
    forward: bool,
    pressed: Option<Tool>,
    /// The button held over the page (it keeps the pointer).
    page_drag: bool,
    /// The first URL, loaded once the window has a size.
    start: Option<String>,
    frames: u64,
    /// Log when the frame after a finished load has been shown.
    announce: bool,
    announce_serial: Option<u32>,
}

impl Browser {
    /// A window about to say hello, that will open `start` (an address as
    /// typed). `share` is where `sovereign:` pages are ([`address::SHARE`]).
    pub fn new(start: &str, share: &str) -> Self {
        Self {
            m: None,
            share: share.to_string(),
            size: (0, 0),
            image: None,
            page: None,
            damage: None,
            waiting: false,
            serial: 0,
            out: vec![Request::Hello { version: VERSION, name: NAME.into() }],
            log: Vec::new(),
            closed: false,
            window_focused: false,
            focus: Focus::Page,
            text: start.to_string(),
            caret: start.chars().count(),
            error: None,
            url: String::new(),
            title: None,
            shown_title: TITLE.into(),
            loading: false,
            back: false,
            forward: false,
            pressed: None,
            page_drag: false,
            start: Some(start.to_string()),
            frames: 0,
            announce: false,
            announce_serial: None,
        }
    }

    /// Whether the user closed the window.
    pub const fn closed(&self) -> bool {
        self.closed
    }

    /// The window's pixels.
    pub fn image(&self, id: u32) -> Option<&Image> {
        (id == WINDOW).then_some(self.image.as_ref()).flatten()
    }

    /// The window's content size, once open.
    pub const fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Who has the keyboard.
    pub const fn focus(&self) -> Focus {
        self.focus
    }

    /// The address bar's text.
    pub fn address(&self) -> &str {
        &self.text
    }

    /// The window title.
    pub fn title(&self) -> &str {
        &self.shown_title
    }

    /// Log lines since the last call.
    pub fn take_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.log)
    }

    fn page_rect(&self) -> Rect {
        let bar = self.m.map_or(0, |m| m.bar);
        Rect::new(0, bar, self.size.0 as i32, (self.size.1 as i32 - bar).max(1))
    }

    /// Requests to send, in order (`sovereign_client::Connection::send`).
    pub fn take_requests(&mut self) -> Vec<Request> {
        let mut out = std::mem::take(&mut self.out);
        if !self.waiting
            && let Some(d) = self.damage.as_mut().filter(|d| !d.is_empty())
        {
            self.serial = self.serial.wrapping_add(1);
            let damage =
                d.take().into_iter().map(|r| Area::new(r.x as u32, r.y as u32, r.w as u32, r.h as u32)).collect();
            out.push(Request::Commit { id: WINDOW, serial: self.serial, damage });
            self.waiting = true;
            if self.announce && self.announce_serial.is_none() && self.frames > 0 && !self.loading {
                self.announce_serial = Some(self.serial);
            }
        }
        out
    }

    /// Apply one event from the compositor. `Err`: stop (refused).
    pub fn handle(&mut self, ev: Event, engine: &mut dyn WebEngine) -> Result<(), String> {
        match ev {
            Event::Welcome { version, width, height } => {
                if version != VERSION {
                    return Err(format!("compositor speaks protocol {version}, the browser {VERSION}"));
                }
                if self.m.is_none() {
                    self.open(width, height, engine);
                }
            }
            Event::Focus { id: WINDOW, focused } => {
                self.window_focused = focused;
                engine.set_focused(focused && self.focus == Focus::Page);
                self.paint_bar();
            }
            Event::Key { id: WINDOW, code, state, mods: m, ch } => self.key(code, state, m, ch, engine),
            Event::Motion { id: WINDOW, x, y, .. } => {
                let (x, y) = (x as i32, y as i32);
                let p = self.page_rect();
                if self.page_drag || y >= p.y {
                    engine.input(Input::Move { x, y: y - p.y });
                } else {
                    engine.input(Input::Leave);
                }
            }
            Event::Button { id: WINDOW, x, y, button, pressed } => {
                self.button(x as i32, y as i32, button, pressed, engine)
            }
            Event::Scroll { id: WINDOW, x, y, delta } => {
                let p = self.page_rect();
                if (y as i32) >= p.y {
                    engine.input(Input::Scroll { x: x as i32, y: y as i32 - p.y, delta });
                }
            }
            Event::Leave { id: WINDOW } => engine.input(Input::Leave),
            Event::Closed { id: WINDOW } => {
                self.closed = true;
                self.image = None;
            }
            Event::Done { id: WINDOW, serial } => {
                self.waiting = false;
                if self.announce_serial == Some(serial) {
                    self.log.push(format!(
                        "shown {} ({} frames)",
                        address::display(&self.url, &self.share),
                        self.frames
                    ));
                    (self.announce, self.announce_serial) = (false, None);
                }
            }
            Event::Configure { id: WINDOW, width, height, .. } => self.configure(width, height, engine),
            Event::Error { message } => return Err(format!("the compositor refused the browser: {message}")),
            _ => {}
        }
        Ok(())
    }

    fn open(&mut self, screen_w: u32, screen_h: u32, engine: &mut dyn WebEngine) {
        let m = Metrics::new(screen_h);
        self.m = Some(m);
        let (fw, fh) = (m.font.width, m.font.height);
        // Room for the frame, title bar and the compositor's bar.
        let w = SIZE.0.min(screen_w.saturating_sub(8 * fw)).max(MIN_SIZE.0);
        let h = SIZE.1.min(screen_h.saturating_sub(8 * fh)).max(MIN_SIZE.1);
        self.log.push(format!("connected: {screen_w}x{screen_h}, window {w}x{h}, engine {}", engine.name()));
        self.out.push(Request::CreateWindow { id: WINDOW, title: TITLE.into(), width: w, height: h });
        self.out.push(Request::Resizable { id: WINDOW, min_width: MIN_SIZE.0, min_height: MIN_SIZE.1 });
        self.resize(w, h, engine);
        if let Some(start) = self.start.take() {
            self.navigate(&start, engine);
        }
    }

    fn configure(&mut self, width: u32, height: u32, engine: &mut dyn WebEngine) {
        if self.image.is_none() || self.m.is_none() {
            return;
        }
        self.resize(width, height, engine);
        self.log.push(format!("resized to {width}x{height}"));
    }

    fn resize(&mut self, w: u32, h: u32, engine: &mut dyn WebEngine) {
        self.size = (w, h);
        self.image = Some(Image::new(w, h, BLANK));
        let p = self.page_rect();
        // The old frame stays until the engine paints the new size.
        self.page = Some(Image::new(p.w as u32, p.h as u32, BLANK));
        let mut d = Damage::new(w, h);
        d.add_screen();
        self.damage = Some(d);
        engine.resize(p.w as u32, p.h as u32);
        self.out.push(Request::Attach { id: WINDOW, width: w, height: h, stride: w });
        self.paint_bar();
    }

    /// Go to `typed` as if it had been typed into the address bar and
    /// Enter pressed.
    pub fn go(&mut self, typed: &str, engine: &mut dyn WebEngine) {
        self.text = typed.to_string();
        self.navigate(typed, engine);
    }

    /// Load what the address bar holds (or `typed`).
    fn navigate(&mut self, typed: &str, engine: &mut dyn WebEngine) {
        match address::normalise(typed) {
            Ok(url) => {
                self.error = None;
                self.log.push(format!("load {url}"));
                engine.load(&address::resolve(&url, &self.share));
                self.set_focus(Focus::Page, engine);
            }
            Err(e) => {
                self.log.push(format!("refused: {e}"));
                self.error = Some(e);
            }
        }
        self.paint_bar();
    }

    fn set_focus(&mut self, focus: Focus, engine: &mut dyn WebEngine) {
        if self.focus != focus {
            self.focus = focus;
            engine.set_focused(self.window_focused && focus == Focus::Page);
        }
        if focus == Focus::Address {
            self.caret = self.text.chars().count();
        }
    }

    fn key(&mut self, code: u16, state: KeyState, m: u8, ch: Option<char>, engine: &mut dyn WebEngine) {
        let down = state != KeyState::Released;
        let ctrl = m & mods::CTRL != 0;
        let alt = m & mods::ALT != 0;
        if down {
            match code {
                keys::L if ctrl => {
                    self.set_focus(Focus::Address, engine);
                    self.paint_bar();
                    return;
                }
                keys::R if ctrl => return engine.reload(),
                keys::F5 => return engine.reload(),
                keys::LEFT if alt => return engine.back(),
                keys::RIGHT if alt => return engine.forward(),
                _ => {}
            }
        }
        if self.focus == Focus::Page {
            engine.input(Input::Key { code, ch, mods: m, pressed: down, repeat: state == KeyState::Repeated });
            return;
        }
        if !down {
            return;
        }
        let len = self.text.chars().count();
        let at = |s: &str, i: usize| s.char_indices().nth(i).map_or(s.len(), |(b, _)| b);
        match code {
            keys::ENTER | keys::KPENTER => {
                let typed = self.text.clone();
                self.navigate(&typed, engine);
                return;
            }
            keys::ESC => {
                self.text = address::display(&self.url, &self.share);
                self.error = None;
                self.set_focus(Focus::Page, engine);
            }
            keys::BACKSPACE if self.caret > 0 => {
                let (a, b) = (at(&self.text, self.caret - 1), at(&self.text, self.caret));
                self.text.replace_range(a..b, "");
                self.caret -= 1;
            }
            keys::DELETE if self.caret < len => {
                let (a, b) = (at(&self.text, self.caret), at(&self.text, self.caret + 1));
                self.text.replace_range(a..b, "");
            }
            keys::LEFT => self.caret = self.caret.saturating_sub(1),
            keys::RIGHT => self.caret = (self.caret + 1).min(len),
            keys::HOME => self.caret = 0,
            keys::END => self.caret = len,
            _ => match ch.filter(|c| !c.is_control() && !ctrl && !alt) {
                Some(c) if len < 2048 => {
                    let b = at(&self.text, self.caret);
                    self.text.insert(b, c);
                    self.caret += 1;
                }
                _ => return,
            },
        }
        self.error = None;
        self.paint_bar();
    }

    fn tool_at(&self, x: i32, y: i32) -> Option<Tool> {
        let m = self.m?;
        [Tool::Back, Tool::Forward, Tool::Reload].into_iter().enumerate().find_map(|(i, t)| {
            let r = m.button(i as i32);
            (x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h).then_some(t)
        })
    }

    fn button(&mut self, x: i32, y: i32, button: PointerButton, pressed: bool, engine: &mut dyn WebEngine) {
        let p = self.page_rect();
        let b = match button {
            PointerButton::Left => Button::Left,
            PointerButton::Right => Button::Right,
            PointerButton::Middle => Button::Middle,
        };
        if self.page_drag || (pressed && y >= p.y) {
            if pressed {
                self.set_focus(Focus::Page, engine);
                self.paint_bar();
            }
            self.page_drag = pressed;
            engine.input(Input::Button { x, y: y - p.y, button: b, pressed });
            return;
        }
        if b != Button::Left {
            return;
        }
        let tool = self.tool_at(x, y);
        if pressed {
            self.pressed = tool;
            if tool.is_none() && self.m.is_some_and(|m| x >= m.field(self.size.0).x) {
                self.set_focus(Focus::Address, engine);
                self.paint_bar();
            }
            return;
        }
        if tool.is_some() && tool == self.pressed.take() {
            match tool {
                Some(Tool::Back) if self.back => engine.back(),
                Some(Tool::Forward) if self.forward => engine.forward(),
                Some(Tool::Reload) => engine.reload(),
                _ => {}
            }
        }
    }

    /// Pump the engine and take in what changed.
    pub fn pump(&mut self, engine: &mut dyn WebEngine) {
        let mut bar = false;
        for n in engine.pump() {
            match n {
                Notice::Url(url) => {
                    self.url = url;
                    if self.focus != Focus::Address {
                        self.text = address::display(&self.url, &self.share);
                        self.caret = self.text.chars().count();
                    }
                    bar = true;
                }
                Notice::Title(t) => {
                    self.title = t.filter(|t| !t.trim().is_empty());
                    let shown = match &self.title {
                        Some(t) if t.trim() == TITLE => TITLE.to_string(),
                        Some(t) => format!("{} - {TITLE}", t.trim()),
                        None => TITLE.to_string(),
                    };
                    let shown: String = shown.chars().take(120).collect();
                    if shown != self.shown_title {
                        self.shown_title = shown.clone();
                        self.out.push(Request::SetTitle { id: WINDOW, title: shown });
                    }
                }
                Notice::Loading(on) => {
                    // An engine may report only the end of a load.
                    bar |= self.loading != on;
                    self.loading = on;
                    if !on {
                        self.log.push(format!("loaded {}", address::display(&self.url, &self.share)));
                        self.announce = true;
                        self.announce_serial = None;
                    }
                }
                Notice::History { back, forward } => {
                    (self.back, self.forward) = (back, forward);
                    bar = true;
                }
                Notice::Status(_) => {}
                Notice::Console(line) => {
                    self.log.push(format!("console: {}", line.chars().take(200).collect::<String>()))
                }
                Notice::Failed(why) => {
                    self.log.push(format!("failed: {why}"));
                    self.error = Some(why);
                    bar = true;
                }
                Notice::Frame => self.frame(engine),
            }
        }
        if bar {
            self.paint_bar();
        }
    }

    fn frame(&mut self, engine: &mut dyn WebEngine) {
        let p = self.page_rect();
        let (Some(page), Some(img), Some(d)) = (self.page.as_mut(), self.image.as_mut(), self.damage.as_mut()) else {
            return;
        };
        if !engine.take_frame(page) {
            return;
        }
        self.frames += 1;
        for y in 0..page.height().min(img.height().saturating_sub(p.y as u32)) {
            let w = page.width().min(img.width()) as usize;
            img.row_mut(p.y as u32 + y)[..w].copy_from_slice(&page.row(y)[..w]);
        }
        d.add(p);
    }

    fn paint_bar(&mut self) {
        let Some(m) = self.m else { return };
        let (w, _) = self.size;
        let shown = self.text.clone();
        let (Some(img), Some(d)) = (self.image.as_mut(), self.damage.as_mut()) else { return };
        let mut c = img.canvas();
        let bar = Rect::new(0, 0, w as i32, m.bar);
        c.fill(bar, BAR);
        let tools = [(ICON_BACK, self.back), (ICON_FORWARD, self.forward), (ICON_RELOAD, true)];
        for (i, (icon, on)) in tools.into_iter().enumerate() {
            let r = m.button(i as i32);
            let icon = if i == 2 && self.loading { ICON_STOP } else { icon };
            let ink = if on { BAR_INK } else { BAR_DIM };
            let s = m.scale;
            c.mask(r.x + (r.w - 8 * s) / 2, r.y + (r.h - 8 * s) / 2, &icon, s, |ch| (ch == '#').then_some(ink));
        }
        let field = m.field(w);
        let active = self.focus == Focus::Address;
        c.fill_rounded(field, 4, if active { FIELD_ACTIVE } else { FIELD });
        if active {
            c.outline(field, 1, ACCENT);
        }
        let inner = Rect::new(field.x + m.pad, field.y, field.w - 2 * m.pad, field.h);
        let ty = field.y + (field.h - m.font.height as i32) / 2;
        let fw = m.font.width as i32;
        let cols = (inner.w / fw).max(1) as usize;
        let (text, ink) = match (&self.error, active) {
            (Some(e), false) => (e.clone(), ERROR),
            _ => (shown, BAR_INK),
        };
        // Keep the caret in view.
        let first = if active { self.caret.saturating_sub(cols.saturating_sub(1)) } else { 0 };
        let visible: String =
            text.chars().skip(first).take(cols).map(|c| if m.font.has(c) { c } else { '?' }).collect();
        {
            let mut t = c.clipped(inner);
            t.text(m.font, inner.x, ty, &visible, ink);
            if active && self.window_focused {
                let x = inner.x + (self.caret - first) as i32 * fw;
                t.fill(Rect::new(x, ty, 2, m.font.height as i32), ACCENT);
            }
        }
        if self.loading {
            c.fill_rounded(m.mark(w), m.mark(w).w / 2, ACCENT);
        }
        d.add(bar);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_engine::TestEngine;

    fn opened(start: &str) -> (Browser, TestEngine) {
        let mut e = TestEngine::new();
        let mut b = Browser::new(start, address::SHARE);
        assert_eq!(b.take_requests(), [Request::Hello { version: VERSION, name: NAME.into() }]);
        b.handle(Event::Welcome { version: VERSION, width: 1280, height: 800 }, &mut e).expect("welcome");
        let r = b.take_requests();
        assert!(matches!(r[0], Request::CreateWindow { width: 1024, height: 640, .. }), "{r:?}");
        assert!(matches!(r[1], Request::Resizable { .. }));
        assert!(matches!(r[2], Request::Attach { width: 1024, height: 640, .. }));
        let Request::Commit { serial, .. } = r[3] else { panic!("{r:?}") };
        b.handle(Event::Done { id: WINDOW, serial }, &mut e).expect("done");
        b.handle(Event::Focus { id: WINDOW, focused: true }, &mut e).expect("focus");
        b.pump(&mut e);
        (b, e)
    }

    fn done(b: &mut Browser, e: &mut TestEngine) -> Vec<Request> {
        let r = b.take_requests();
        if let Some(Request::Commit { serial, .. }) = r.iter().rev().find(|r| matches!(r, Request::Commit { .. })) {
            b.handle(Event::Done { id: WINDOW, serial: *serial }, e).expect("done");
        }
        r
    }

    fn key(b: &mut Browser, e: &mut TestEngine, code: u16, m: u8, ch: Option<char>) {
        for state in [KeyState::Pressed, KeyState::Released] {
            b.handle(Event::Key { id: WINDOW, code, state, mods: m, ch }, e).expect("key");
        }
    }

    #[test]
    fn opens_the_start_page_and_announces_it() {
        let (mut b, mut e) = opened("sovereign:start");
        let log = b.take_log();
        assert!(log.iter().any(|l| l == "load sovereign:start"), "{log:?}");
        assert!(log.iter().any(|l| l == "loaded sovereign:start"), "{log:?}");
        assert_eq!(b.address(), "sovereign:start");
        assert_eq!(b.focus(), Focus::Page);
        let r = done(&mut b, &mut e);
        assert!(
            r.iter().any(
                |r| matches!(r, Request::SetTitle { title, .. } if title == "Test page: start.html - Sovereign Browser")
            ),
            "{r:?}"
        );
        let log = b.take_log();
        assert_eq!(log, ["shown sovereign:start (1 frames)"]);
        // The page is below the toolbar.
        let img = b.image(WINDOW).expect("image");
        let m = Metrics::new(800);
        assert_eq!(img.pixel(0, 0), Some(BAR));
        assert_eq!(img.pixel(0, m.bar as u32 + 1), Some(rgb(0x2b, 0x4c, 0x9c)), "the test page's band");
    }

    #[test]
    fn typing_an_address() {
        let (mut b, mut e) = opened("sovereign:start");
        done(&mut b, &mut e);
        key(&mut b, &mut e, keys::L, mods::CTRL, Some('l'));
        assert_eq!(b.focus(), Focus::Address);
        for _ in 0..20 {
            key(&mut b, &mut e, keys::BACKSPACE, 0, None);
        }
        assert_eq!(b.address(), "");
        for c in "example.org".chars() {
            key(&mut b, &mut e, 0, 0, Some(c));
        }
        key(&mut b, &mut e, keys::LEFT, 0, None);
        key(&mut b, &mut e, 0, 0, Some('X'));
        assert_eq!(b.address(), "example.orXg");
        key(&mut b, &mut e, keys::DELETE, 0, None);
        key(&mut b, &mut e, keys::BACKSPACE, 0, None);
        key(&mut b, &mut e, keys::END, 0, None);
        key(&mut b, &mut e, 0, 0, Some('g'));
        key(&mut b, &mut e, keys::ENTER, 0, None);
        b.pump(&mut e);
        assert_eq!(b.address(), "https://example.org");
        assert_eq!(b.focus(), Focus::Page);
        let log = b.take_log();
        assert!(log.contains(&"load https://example.org".to_string()), "{log:?}");
        // Text that is not an address is refused and kept.
        key(&mut b, &mut e, keys::L, mods::CTRL, Some('l'));
        for _ in 0..30 {
            key(&mut b, &mut e, keys::BACKSPACE, 0, None);
        }
        for c in "two words".chars() {
            key(&mut b, &mut e, 0, 0, Some(c));
        }
        key(&mut b, &mut e, keys::ENTER, 0, None);
        assert_eq!(b.focus(), Focus::Address);
        assert!(b.take_log().iter().any(|l| l.starts_with("refused: not an address")));
        key(&mut b, &mut e, keys::ESC, 0, None);
        assert_eq!(b.address(), "https://example.org");
    }

    #[test]
    fn page_input_back_forward_and_resize() {
        let (mut b, mut e) = opened("sovereign:a");
        done(&mut b, &mut e);
        let bar = Metrics::new(800).bar as u32;
        // Keys go to the page.
        key(&mut b, &mut e, 30, 0, Some('a'));
        b.pump(&mut e);
        let r = done(&mut b, &mut e);
        assert!(r.iter().any(|r| matches!(r, Request::Commit { damage, .. } if damage.iter().any(|a| a.y == bar))));
        // A click in the page is in page coordinates.
        b.handle(Event::Button { id: WINDOW, x: 10, y: bar + 5, button: PointerButton::Left, pressed: true }, &mut e)
            .expect("press");
        b.handle(Event::Button { id: WINDOW, x: 10, y: bar + 5, button: PointerButton::Left, pressed: false }, &mut e)
            .expect("release");
        key(&mut b, &mut e, keys::L, mods::CTRL, Some('l'));
        for _ in 0..20 {
            key(&mut b, &mut e, keys::BACKSPACE, 0, None);
        }
        for c in "sovereign:b".chars() {
            key(&mut b, &mut e, 0, 0, Some(c));
        }
        key(&mut b, &mut e, keys::ENTER, 0, None);
        b.pump(&mut e);
        assert!(b.back && !b.forward);
        // The back button (a click on it) goes back.
        let r = Metrics::new(800).button(0);
        for pressed in [true, false] {
            b.handle(
                Event::Button {
                    id: WINDOW,
                    x: (r.x + 2) as u32,
                    y: (r.y + 2) as u32,
                    button: PointerButton::Left,
                    pressed,
                },
                &mut e,
            )
            .expect("back");
        }
        b.pump(&mut e);
        assert_eq!(b.address(), "sovereign:a");
        assert!(!b.back && b.forward);
        key(&mut b, &mut e, keys::RIGHT, mods::ALT, None);
        b.pump(&mut e);
        assert_eq!(b.address(), "sovereign:b");
        // Resizing gives a new surface and page size.
        done(&mut b, &mut e);
        b.handle(Event::Configure { id: WINDOW, serial: 1, width: 636, height: 700 }, &mut e).expect("configure");
        b.pump(&mut e);
        let r = b.take_requests();
        assert!(r.iter().any(|r| matches!(r, Request::Attach { width: 636, height: 700, .. })), "{r:?}");
        assert_eq!(b.size(), (636, 700));
        assert!(!e.take_frame(&mut Image::new(636, 700 - bar, 0)), "the frame was taken");
    }

    #[test]
    fn same_input_same_pixels() {
        let run = || {
            let (mut b, mut e) = opened("sovereign:start");
            done(&mut b, &mut e);
            b.pump(&mut e);
            done(&mut b, &mut e);
            b.image(WINDOW).expect("image").pixels().to_vec()
        };
        assert_eq!(run(), run());
    }
}
