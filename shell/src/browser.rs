// Copyright (c) 2026 Bobby "Zero" Spicer
// SPDX-License-Identifier: MPL-2.0

//! The browser window: a toolbar (back, forward, reload, the tab strip
//! button, the address bar, a loading mark), a collapsible vertical tab
//! strip on the left and the page area, shown whole or split into two or
//! three columns (panes), as one `sovereign-wire` v3 window.
//!
//! [`Browser`] is a deterministic state machine like Sovereign OS's other
//! clients: compositor events go in ([`Browser::handle`]), each tab's
//! engine (made by an [`EngineHost`]) is driven through [`WebEngine`] and
//! its notices come back in ([`Browser::pump`]), and requests come out
//! ([`Browser::take_requests`]). The pages' pixels are the engines': each
//! frame is copied into the window image in its pane, and one commit is in
//! flight at a time.
//!
//! **Tabs.** Each pane shows one tab; the focused pane's tab is the one
//! the address bar and the window title belong to. A tab no pane shows is
//! hidden; at most [`AWAKE_HIDDEN`] hidden tabs keep their engine (the
//! ones shown last), the others sleep: their engine is dropped (with all
//! its memory) and they keep only their address and title, and load again
//! when shown.
//!
//! **Keys.** Ctrl+L focuses the address bar (Enter loads, Esc goes back to
//! the page), F5 or Ctrl+R reloads, Alt+Left/Right go back and forward,
//! Ctrl+T opens a tab, Ctrl+W closes one, Ctrl+Tab / Ctrl+Shift+Tab show
//! the next / previous tab in the focused pane, Ctrl+Shift+1/2/3 show one,
//! two or three panes, F6 moves to the next pane, Ctrl+B folds the tab
//! strip; everything else goes to whichever has the keyboard. A click on
//! a tab shows it, a middle click closes it, `+` opens one. The window is
//! resizable: a `Configure` lays the panes out again.
//!
//! **Sign-in redirects.** In a tab Sovereign AI opened for one of its
//! sign-ins ([`Call::Open`] of an address carrying a `state`), an OAuth
//! redirect to a loopback address with that `state`
//! (`sovereign_bridge::loopback_redirect`), typed or reached by a redirect
//! ([`Notice::Captured`]), is never loaded: the browser keeps it for
//! Sovereign AI ([`Call::Redirect`], by its `state`) and shows
//! `sovereign:signin` instead. Every other loopback address loads as any
//! browser loads it (a command-line program such as `claude` listens
//! there for its own sign-in), under the loopback rule
//! (`sovereign_bridge::session::loopback_load`, applied by the engine):
//! only as a top-level navigation, never embedded in or posted to by a
//! web page.
//!
//! **Programs.** [`Call::ForProgram`] (the shell's `app.browser.open`, for
//! `xdg-open`) opens an `http`/`https` address in a new tab and raises the
//! window. Logged addresses never carry their query
//! (`sovereign_bridge::session::logged`): it may hold sign-in state.
//!
//! **Clipboard.** In the address bar Ctrl+C copies the address and Ctrl+V
//! (or Shift+Insert) pastes, through the compositor's clipboard
//! (`sovereign-wire` v4).
//!
//! **The assistant's bridge.** [`Browser::call`] serves the
//! `app.ai.browser.*` intents (the caller was checked by the app); the
//! answers come out of [`Browser::take_answers`], some later (an open
//! waits for its page, a read for the engine's extraction).

use sovereign_bridge as bridge;
use sovereign_bridge::session::{self, logged};
use sovereign_gfx::color::{Color, rgb};
use sovereign_gfx::{Damage, Font, Image, Rect};
use sovereign_wire::{Area, Assembly, Event, KeyState, PointerButton, Request, VERSION, clipboard_chunks, mods};

use crate::address;
use crate::engine::{Button, EngineHost, Input, Notice, WebEngine};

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
/// Most tabs.
pub const MAX_TABS: usize = 12;
/// Most panes.
pub const MAX_PANES: usize = 3;
/// Hidden tabs that keep their engine; the others sleep.
pub const AWAKE_HIDDEN: usize = 2;
/// The page shown instead of a captured sign-in redirect.
pub const SIGNIN: &str = "sovereign:signin";
/// How long a captured redirect is kept (ms).
pub const REDIRECT_TTL_MS: u64 = 10 * 60_000;
/// Most captured redirects kept.
pub const MAX_REDIRECTS: usize = 4;
/// How long a read waits for the engine's extraction (ms).
pub const EXTRACT_WAIT_MS: u64 = 10_000;
/// The tab strip's width in characters (unfolded).
const STRIP_COLS: i32 = 22;
/// Most `blocked` lines logged per page load.
const MAX_BLOCK_LOG: u32 = 20;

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
/// The tab strip and the lines between panes.
pub const STRIP: Color = rgb(0x17, 0x1a, 0x22);

/// Linux key codes the browser uses itself.
mod keys {
    pub const ESC: u16 = 1;
    pub const K1: u16 = 2;
    pub const K2: u16 = 3;
    pub const K3: u16 = 4;
    pub const BACKSPACE: u16 = 14;
    pub const TAB: u16 = 15;
    pub const W: u16 = 17;
    pub const R: u16 = 19;
    pub const T: u16 = 20;
    pub const ENTER: u16 = 28;
    pub const L: u16 = 38;
    pub const C: u16 = 46;
    pub const V: u16 = 47;
    pub const B: u16 = 48;
    pub const F5: u16 = 63;
    pub const F6: u16 = 64;
    pub const KPENTER: u16 = 96;
    pub const HOME: u16 = 102;
    pub const LEFT: u16 = 105;
    pub const RIGHT: u16 = 106;
    pub const END: u16 = 107;
    pub const INSERT: u16 = 110;
    pub const DELETE: u16 = 111;
}

/// Toolbar buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    Back,
    Forward,
    Reload,
    Strip,
}

const TOOLS: [Tool; 4] = [Tool::Back, Tool::Forward, Tool::Reload, Tool::Strip];

/// 8x8 icons, drawn at the toolbar's scale.
const ICON_BACK: [&str; 8] =
    ["...#....", "..##....", ".#######", "########", ".#######", "..##....", "...#....", "........"];
const ICON_FORWARD: [&str; 8] =
    ["....#...", "....##..", "#######.", "########", "#######.", "....##..", "....#...", "........"];
const ICON_RELOAD: [&str; 8] =
    ["..####.#", ".#....##", "#....###", "#.......", "#.......", ".#....#.", "..####..", "........"];
const ICON_STOP: [&str; 8] =
    ["#......#", ".#....#.", "..#..#..", "...##...", "...##...", "..#..#..", ".#....#.", "#......#"];
const ICON_STRIP: [&str; 8] =
    ["########", "#..#....", "#..#....", "#..#....", "#..#....", "#..#....", "########", "........"];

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
        let x = self.button(TOOLS.len() as i32).x + self.pad / 2;
        let h = self.bar - 2 * self.pad + 4;
        Rect::new(x, (self.bar - h) / 2, (width as i32 - x - self.bar).max(16), h)
    }

    fn mark(&self, width: u32) -> Rect {
        let s = self.font.height as i32 / 2;
        Rect::new(width as i32 - self.bar / 2 - s / 2, (self.bar - s) / 2, s, s)
    }

    fn strip_width(&self, open: bool) -> i32 {
        let fw = self.font.width as i32;
        if open { STRIP_COLS * fw + 2 * self.pad } else { 3 * fw + self.pad }
    }

    fn row(&self) -> i32 {
        self.font.height as i32 + self.pad
    }
}

/// Who has the keyboard inside the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    /// The address bar.
    Address,
    /// The focused pane's page.
    Page,
}

/// A call from the assistant (`app.ai.browser.*`), its caller checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    /// The tabs and panes.
    Status,
    /// A page's text from `offset` (tab 0: the focused one).
    Read {
        /// Tab number (1-based), 0 for the focused pane's.
        tab: u64,
        /// Byte offset into the text.
        offset: u64,
        /// Extract the page again.
        fresh: bool,
    },
    /// Go somewhere.
    Open {
        /// The address.
        url: String,
        /// In a new tab (else the focused one).
        new_tab: bool,
    },
    /// A captured sign-in redirect with this `state`.
    Redirect {
        /// The sign-in's `state`.
        state: String,
    },
    /// The shell's `app.browser.open` for a program (`xdg-open`): an
    /// `http`/`https` address in a new, focused tab; answered with the tab
    /// at once.
    ForProgram {
        /// The address.
        url: String,
    },
}

/// The answer to a [`Call`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    /// The delivery's token.
    pub token: u64,
    /// The result (negative: an errno).
    pub result: i64,
    /// Reply data (<= 4096 bytes).
    pub data: Vec<u8>,
}

/// A call waiting for its tab.
#[derive(Clone, Debug)]
enum Waiting {
    Open { token: u64, uid: u64, deadline: u64 },
    Read { token: u64, uid: u64, offset: u64, deadline: u64 },
}

/// One tab.
struct Tab {
    /// Stable id (tabs are numbered by position).
    uid: u64,
    /// `None`: asleep.
    engine: Option<Box<dyn WebEngine>>,
    /// The engine's address (resolved), or the one to load.
    url: String,
    title: Option<String>,
    loading: bool,
    back: bool,
    forward: bool,
    error: Option<String>,
    /// The last frame, at the size the engine has.
    page: Image,
    frames: u64,
    /// Log when the frame after a finished load has been shown.
    announce: bool,
    announce_serial: Option<u32>,
    /// When it was last shown (a counter).
    used: u64,
    /// Requests the filter cancelled since its page started loading.
    blocked: u32,
    /// Its page as text ([`crate::engine::Page::render`]), last extracted.
    text: Option<String>,
    extracting: bool,
    /// The `state` of the sign-in Sovereign AI started in this tab: the
    /// only loopback redirect this tab captures.
    signin: Option<String>,
}

impl std::fmt::Debug for Tab {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tab")
            .field("uid", &self.uid)
            .field("url", &self.url)
            .field("awake", &self.engine.is_some())
            .finish()
    }
}

impl Tab {
    fn shown_title(&self) -> String {
        match &self.title {
            Some(t) if !t.trim().is_empty() => t.trim().to_string(),
            _ => String::new(),
        }
    }
}

/// The browser window's state.
pub struct Browser {
    host: Box<dyn EngineHost>,
    m: Option<Metrics>,
    share: String,
    size: (u32, u32),
    image: Option<Image>,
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
    shown_title: String,
    pressed: Option<Tool>,
    /// The pane holding the pointer while a button is down over it.
    page_drag: Option<usize>,
    /// The pane under the pointer.
    hover: Option<usize>,
    /// The first address, loaded once the window has a size.
    start: Option<String>,
    tabs: Vec<Tab>,
    /// The tab each pane shows (indices into `tabs`, distinct).
    panes: Vec<usize>,
    focused: usize,
    strip_open: bool,
    next_uid: u64,
    clock: u64,
    now: u64,
    redirects: Vec<(String, String, u64)>,
    calls: Vec<Waiting>,
    answers: Vec<Answer>,
    /// A paste arriving in chunks, and the serial of the one asked for.
    paste: Assembly,
    paste_serial: u32,
}

impl std::fmt::Debug for Browser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Browser").field("tabs", &self.tabs).field("panes", &self.panes).finish_non_exhaustive()
    }
}

fn shown_title(t: &str) -> String {
    let shown = if t.is_empty() || t == TITLE { TITLE.to_string() } else { format!("{t} - {TITLE}") };
    shown.chars().take(120).collect()
}

impl Browser {
    /// A window about to say hello, that will open `start` (an address as
    /// typed) in its first tab, with engines from `host`. `share` is where
    /// `sovereign:` pages are ([`address::SHARE`]).
    pub fn new(start: &str, share: &str, host: Box<dyn EngineHost>) -> Self {
        Self {
            host,
            m: None,
            share: share.to_string(),
            size: (0, 0),
            image: None,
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
            shown_title: TITLE.into(),
            pressed: None,
            page_drag: None,
            hover: None,
            start: Some(start.to_string()),
            tabs: Vec::new(),
            panes: Vec::new(),
            focused: 0,
            strip_open: true,
            next_uid: 1,
            clock: 0,
            now: 0,
            redirects: Vec::new(),
            calls: Vec::new(),
            answers: Vec::new(),
            paste: Assembly::default(),
            paste_serial: 0,
        }
    }

    /// The engine host's name.
    pub fn engine_name(&self) -> &'static str {
        self.host.name()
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

    /// The tabs' addresses as the address bar shows them, and whether each
    /// is awake.
    pub fn tabs(&self) -> Vec<(String, bool)> {
        self.tabs.iter().map(|t| (address::display(&t.url, &self.share), t.engine.is_some())).collect()
    }

    /// The tab (index) each pane shows, and the focused pane.
    pub fn panes(&self) -> (&[usize], usize) {
        (&self.panes, self.focused)
    }

    /// Log lines since the last call.
    pub fn take_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.log)
    }

    /// Answers to [`Browser::call`]s since the last call.
    pub fn take_answers(&mut self) -> Vec<Answer> {
        std::mem::take(&mut self.answers)
    }

    /// Whether an engine wants to be pumped again soon (loading,
    /// animating).
    pub fn busy(&self) -> bool {
        self.tabs.iter().any(|t| t.engine.as_ref().is_some_and(|e| e.busy()))
    }

    /// Every pane's page has loaded and been shown, and nothing waits to
    /// be committed (headless renders wait for this).
    pub fn settled(&self) -> bool {
        !self.waiting
            && self.damage.as_ref().is_none_or(Damage::is_empty)
            && !self.panes.is_empty()
            && self.panes.iter().all(|&i| {
                let t = &self.tabs[i];
                t.engine.is_some() && !t.loading && t.frames > 0 && !t.announce
            })
    }

    fn focused_tab(&self) -> Option<usize> {
        self.panes.get(self.focused).copied()
    }

    fn strip_rect(&self) -> Rect {
        let Some(m) = self.m else { return Rect::new(0, 0, 0, 0) };
        let w = m.strip_width(self.strip_open).min(self.size.0 as i32 / 3);
        Rect::new(0, m.bar, w, (self.size.1 as i32 - m.bar).max(1))
    }

    fn content_rect(&self) -> Rect {
        let bar = self.m.map_or(0, |m| m.bar);
        let x = self.strip_rect().w;
        Rect::new(x, bar, (self.size.0 as i32 - x).max(1), (self.size.1 as i32 - bar).max(1))
    }

    fn pane_rect(&self, i: usize) -> Rect {
        let c = self.content_rect();
        let n = self.panes.len().max(1) as i32;
        let gap = 2;
        let each = ((c.w - gap * (n - 1)) / n).max(1);
        let x = c.x + i as i32 * (each + gap);
        let w = if i as i32 == n - 1 { c.right() - x } else { each };
        Rect::new(x, c.y, w.max(1), c.h)
    }

    fn pane_at(&self, x: i32, y: i32) -> Option<usize> {
        (0..self.panes.len()).find(|&i| self.pane_rect(i).contains(x, y))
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
            for &i in &self.panes {
                let t = &mut self.tabs[i];
                if t.announce && t.announce_serial.is_none() && t.frames > 0 && !t.loading && t.engine.is_some() {
                    t.announce_serial = Some(self.serial);
                }
            }
        }
        out
    }

    /// Apply one event from the compositor. `Err`: stop (refused).
    pub fn handle(&mut self, ev: Event) -> Result<(), String> {
        match ev {
            Event::Welcome { version, width, height } => {
                if version != VERSION {
                    return Err(format!("compositor speaks protocol {version}, the browser {VERSION}"));
                }
                if self.m.is_none() {
                    self.open(width, height);
                }
            }
            Event::Focus { id: WINDOW, focused } => {
                self.window_focused = focused;
                self.focus_engines();
                self.paint_bar();
            }
            Event::Key { id: WINDOW, code, state, mods: m, ch } => self.key(code, state, m, ch),
            Event::Motion { id: WINDOW, x, y, .. } => self.motion(x as i32, y as i32),
            Event::Button { id: WINDOW, x, y, button, pressed } => self.button(x as i32, y as i32, button, pressed),
            Event::Scroll { id: WINDOW, x, y, delta } => {
                if let Some(p) = self.pane_at(x as i32, y as i32) {
                    let r = self.pane_rect(p);
                    if let Some(e) = self.pane_engine(p) {
                        e.input(Input::Scroll { x: x as i32 - r.x, y: y as i32 - r.y, delta });
                    }
                }
            }
            Event::Leave { id: WINDOW } => self.leave(),
            Event::Closed { id: WINDOW } => {
                self.closed = true;
                self.image = None;
                // Every engine goes with the window.
                self.tabs.clear();
                self.panes.clear();
            }
            Event::Done { id: WINDOW, serial } => {
                self.waiting = false;
                self.shown(serial);
            }
            Event::Configure { id: WINDOW, width, height, .. } => {
                if self.image.is_some() && self.m.is_some() {
                    self.resize(width, height);
                    self.log.push(format!("resized to {width}x{height}"));
                }
            }
            Event::Paste { id: WINDOW, serial, total, offset, bytes } if serial == self.paste_serial => {
                match self.paste.push(total, offset, &bytes) {
                    Ok(Some(text)) => self.paste_text(&text),
                    Ok(None) => {}
                    Err(e) => self.log.push(format!("paste: {e}")),
                }
            }
            Event::Error { message } => return Err(format!("the compositor refused the browser: {message}")),
            _ => {}
        }
        Ok(())
    }

    fn shown(&mut self, serial: u32) {
        let mut done = Vec::new();
        for (i, t) in self.tabs.iter_mut().enumerate() {
            if t.announce_serial == Some(serial) {
                (t.announce, t.announce_serial) = (false, None);
                done.push(i);
            }
        }
        for i in done {
            let t = &self.tabs[i];
            let what = logged(&address::display(&t.url, &self.share));
            self.log.push(if i == 0 && self.tabs.len() == 1 {
                format!("shown {what} ({} frames)", t.frames)
            } else {
                format!("shown {what} ({} frames) in tab {}", t.frames, i + 1)
            });
            let (uid, title, url) = (t.uid, t.shown_title(), what);
            self.finish_opens(uid, 0, format!("{title}\n{url}"));
        }
    }

    /// Answer the opens waiting for tab `uid` (`errno` 0: its page shows).
    fn finish_opens(&mut self, uid: u64, errno: i64, data: String) {
        let pos = self.tabs.iter().position(|t| t.uid == uid);
        let mut i = 0;
        while i < self.calls.len() {
            match self.calls[i] {
                Waiting::Open { token, uid: u, .. } if u == uid => {
                    self.calls.remove(i);
                    let result = if errno != 0 { -errno } else { pos.map_or(-bridge::ENOENT, |p| p as i64 + 1) };
                    self.answers.push(Answer { token, result, data: cut(data.as_bytes()) });
                }
                _ => i += 1,
            }
        }
    }

    fn open(&mut self, screen_w: u32, screen_h: u32) {
        let m = Metrics::new(screen_h);
        self.m = Some(m);
        let (fw, fh) = (m.font.width, m.font.height);
        // Room for the frame, title bar and the compositor's bar.
        let w = SIZE.0.min(screen_w.saturating_sub(8 * fw)).max(MIN_SIZE.0);
        let h = SIZE.1.min(screen_h.saturating_sub(8 * fh)).max(MIN_SIZE.1);
        self.log.push(format!("connected: {screen_w}x{screen_h}, window {w}x{h}, engine {}", self.host.name()));
        self.out.push(Request::CreateWindow { id: WINDOW, title: TITLE.into(), width: w, height: h });
        self.out.push(Request::Resizable { id: WINDOW, min_width: MIN_SIZE.0, min_height: MIN_SIZE.1 });
        let start = self.start.take().unwrap_or_else(|| address::START.to_string());
        self.add_tab();
        self.panes = vec![0];
        self.focused = 0;
        self.resize(w, h);
        self.navigate(&start);
    }

    /// A new, empty tab at the end (awake); its index.
    fn add_tab(&mut self) -> usize {
        let mut engine = self.host.create();
        engine.set_visible(false);
        let uid = self.next_uid;
        self.next_uid += 1;
        self.tabs.push(Tab {
            uid,
            engine: Some(engine),
            url: String::new(),
            title: None,
            loading: false,
            back: false,
            forward: false,
            error: None,
            page: Image::new(1, 1, BLANK),
            frames: 0,
            announce: false,
            announce_serial: None,
            used: 0,
            blocked: 0,
            text: None,
            extracting: false,
            signin: None,
        });
        self.tabs.len() - 1
    }

    fn resize(&mut self, w: u32, h: u32) {
        self.size = (w, h);
        self.image = Some(Image::new(w, h, BLANK));
        let mut d = Damage::new(w, h);
        d.add_screen();
        self.damage = Some(d);
        self.out.push(Request::Attach { id: WINDOW, width: w, height: h, stride: w });
        self.layout();
    }

    /// Size every shown tab's engine to its pane, wake the shown, put the
    /// hidden to sleep, and repaint everything.
    fn layout(&mut self) {
        for p in 0..self.panes.len() {
            let i = self.panes[p];
            let r = self.pane_rect(p);
            self.clock += 1;
            self.tabs[i].used = self.clock;
            self.wake(i);
            let t = &mut self.tabs[i];
            if (t.page.width(), t.page.height()) != (r.w as u32, r.h as u32) {
                // The old frame stays until the engine paints the new size.
                t.page = Image::new(r.w as u32, r.h as u32, BLANK);
                if let Some(e) = t.engine.as_mut() {
                    e.resize(r.w as u32, r.h as u32);
                }
            }
        }
        for (i, t) in self.tabs.iter_mut().enumerate() {
            if let Some(e) = t.engine.as_mut() {
                e.set_visible(self.panes.contains(&i));
            }
        }
        self.sleep_hidden();
        self.focus_engines();
        self.paint_all();
    }

    fn wake(&mut self, i: usize) {
        if self.tabs[i].engine.is_some() {
            return;
        }
        let mut e = self.host.create();
        let t = &mut self.tabs[i];
        e.expect_signin(t.signin.as_deref());
        e.resize(t.page.width(), t.page.height());
        if !t.url.is_empty() {
            e.load(&t.url);
        }
        (t.loading, t.frames, t.announce, t.announce_serial) = (true, 0, false, None);
        t.engine = Some(e);
        self.log.push(format!("tab {} awake", i + 1));
    }

    fn sleep_hidden(&mut self) {
        let mut hidden: Vec<usize> =
            (0..self.tabs.len()).filter(|i| !self.panes.contains(i) && self.tabs[*i].engine.is_some()).collect();
        hidden.sort_by_key(|&i| std::cmp::Reverse(self.tabs[i].used));
        for &i in hidden.iter().skip(AWAKE_HIDDEN) {
            let t = &mut self.tabs[i];
            t.engine = None;
            (t.loading, t.extracting) = (false, false);
            let uid = t.uid;
            self.log.push(format!("tab {} asleep", i + 1));
            self.fail_reads(uid, "the tab fell asleep");
        }
    }

    fn focus_engines(&mut self) {
        let focused = self.focused_tab();
        let page = self.window_focused && self.focus == Focus::Page;
        for (i, t) in self.tabs.iter_mut().enumerate() {
            if let Some(e) = t.engine.as_mut() {
                e.set_focused(page && Some(i) == focused);
            }
        }
    }

    fn pane_engine(&mut self, p: usize) -> Option<&mut Box<dyn WebEngine>> {
        let i = *self.panes.get(p)?;
        self.tabs[i].engine.as_mut()
    }

    /// Go to `typed` in the focused tab as if it had been typed into the
    /// address bar and Enter pressed.
    pub fn go(&mut self, typed: &str) {
        self.text = typed.to_string();
        self.navigate(typed);
    }

    /// Open `typed` in a new tab shown in the focused pane; its index.
    pub fn new_tab(&mut self, typed: &str) -> Option<usize> {
        self.open_tab(typed, None)
    }

    /// [`Browser::new_tab`], expecting the sign-in redirect with `signin`.
    fn open_tab(&mut self, typed: &str, signin: Option<String>) -> Option<usize> {
        if self.tabs.len() >= MAX_TABS {
            self.log.push(format!("refused: at most {MAX_TABS} tabs"));
            return None;
        }
        let i = self.add_tab();
        self.set_signin(i, signin);
        self.log.push(format!("tab {} opened", i + 1));
        self.show_tab(i);
        self.text = typed.to_string();
        self.navigate(typed);
        Some(i)
    }

    /// Show `n` panes (1..=[`MAX_PANES`]): new panes show the tabs shown
    /// last (new start pages when there are too few tabs).
    pub fn set_panes(&mut self, n: usize) {
        let n = n.clamp(1, MAX_PANES);
        if n == self.panes.len() || self.panes.is_empty() {
            return;
        }
        if n < self.panes.len() {
            let keep = self.panes[self.focused];
            self.panes.truncate(n);
            if !self.panes.contains(&keep) {
                self.panes[n - 1] = keep;
            }
            self.focused = self.panes.iter().position(|&i| i == keep).unwrap_or(0);
        } else {
            while self.panes.len() < n {
                let mut rest: Vec<usize> = (0..self.tabs.len()).filter(|i| !self.panes.contains(i)).collect();
                rest.sort_by_key(|&i| std::cmp::Reverse(self.tabs[i].used));
                let i = match rest.first() {
                    Some(&i) => i,
                    None if self.tabs.len() < MAX_TABS => {
                        let i = self.add_tab();
                        self.log.push(format!("tab {} opened", i + 1));
                        let url = address::resolve(address::START, &self.share);
                        self.tabs[i].url = url.clone();
                        if let Some(e) = self.tabs[i].engine.as_mut() {
                            e.load(&url);
                        }
                        self.tabs[i].loading = true;
                        i
                    }
                    None => break,
                };
                self.panes.push(i);
            }
        }
        self.log.push(format!("panes {}", self.panes.len()));
        self.layout();
        self.sync_bar();
    }

    /// Show tab `i` in the focused pane (or focus the pane showing it).
    fn show_tab(&mut self, i: usize) {
        if let Some(p) = self.panes.iter().position(|&t| t == i) {
            self.focused = p;
        } else if let Some(slot) = self.panes.get_mut(self.focused) {
            *slot = i;
        }
        self.layout();
        self.sync_bar();
    }

    fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        if self.tabs.len() == 1 {
            // The last tab goes back to the start page.
            self.go(address::START);
            return;
        }
        let uid = self.tabs[i].uid;
        self.tabs.remove(i);
        self.log.push(format!("tab {} closed", i + 1));
        self.finish_opens(uid, bridge::EIO, "the tab was closed".into());
        self.fail_reads(uid, "the tab was closed");
        let shown_elsewhere: Vec<usize> =
            self.panes.iter().filter(|&&t| t != i).map(|&t| t - usize::from(t > i)).collect();
        let mut panes = Vec::new();
        for &t in &self.panes {
            if t != i {
                panes.push(t - usize::from(t > i));
                continue;
            }
            let mut rest: Vec<usize> =
                (0..self.tabs.len()).filter(|x| !shown_elsewhere.contains(x) && !panes.contains(x)).collect();
            rest.sort_by_key(|&x| std::cmp::Reverse(self.tabs[x].used));
            if let Some(&x) = rest.first() {
                panes.push(x);
            }
        }
        self.panes = panes;
        self.focused = self.focused.min(self.panes.len().saturating_sub(1));
        self.layout();
        self.sync_bar();
    }

    /// The address bar and title follow the focused tab.
    fn sync_bar(&mut self) {
        let Some(i) = self.focused_tab() else { return };
        if self.focus != Focus::Address {
            self.text = address::display(&self.tabs[i].url, &self.share);
            self.caret = self.text.chars().count();
        }
        let shown = shown_title(&self.tabs[i].shown_title());
        if shown != self.shown_title {
            self.shown_title = shown.clone();
            self.out.push(Request::SetTitle { id: WINDOW, title: shown });
        }
        self.paint_bar();
    }

    /// Load `typed` (an address as typed) in the focused tab.
    fn navigate(&mut self, typed: &str) {
        match address::normalise(typed) {
            Ok(url) => {
                self.error = None;
                if let Some(i) = self.focused_tab() {
                    self.load(i, &url);
                }
                self.set_focus(Focus::Page);
            }
            Err(e) => {
                self.log.push(format!("refused: {e}"));
                self.error = Some(e);
            }
        }
        self.paint_bar();
    }

    /// Load `url` (normalised) in tab `i`, unless it is the sign-in
    /// redirect the tab waits for.
    fn load(&mut self, i: usize, url: &str) {
        let url = if self.capture(i, url) { SIGNIN.to_string() } else { url.to_string() };
        self.log.push(format!("load {}", logged(&url)));
        let resolved = address::resolve(&url, &self.share);
        let t = &mut self.tabs[i];
        t.url = resolved.clone();
        t.error = None;
        t.text = None;
        match t.engine.as_mut() {
            Some(e) => e.load(&resolved),
            None => self.wake(i),
        }
    }

    /// Keep `url` if it is the sign-in redirect tab `i` waits for (its
    /// `state` is the one Sovereign AI opened the tab with); whether it
    /// was.
    fn capture(&mut self, i: usize, url: &str) -> bool {
        let Some(r) = bridge::loopback_redirect(url) else { return false };
        let Some(state) = r.state.filter(|s| self.tabs.get(i).and_then(|t| t.signin.as_ref()) == Some(s)) else {
            return false;
        };
        self.keep_redirect(i, state, url);
        true
    }

    /// Keep a captured redirect for Sovereign AI; the tab's sign-in is over.
    fn keep_redirect(&mut self, i: usize, state: String, url: &str) {
        let place = url.trim_start_matches("http://").split(['/', '?', '#']).next().unwrap_or("").to_string();
        self.redirects.retain(|(s, _, _)| *s != state);
        if self.redirects.len() >= MAX_REDIRECTS {
            self.redirects.remove(0);
        }
        self.redirects.push((state, url.to_string(), self.now));
        self.log.push(format!("captured a sign-in redirect to {place}; kept for Sovereign AI"));
        if let Some(t) = self.tabs.get_mut(i) {
            t.signin = None;
            if let Some(e) = t.engine.as_mut() {
                e.expect_signin(None);
            }
        }
    }

    /// Copy the address bar's text to the compositor's clipboard.
    fn copy_address(&mut self) {
        match clipboard_chunks(WINDOW, &self.text) {
            Some(reqs) => {
                self.log.push(format!("copied {} bytes", self.text.len()));
                self.out.extend(reqs);
            }
            None => self.log.push("copy: the address is too long for the clipboard".into()),
        }
    }

    /// Ask the compositor for the clipboard (answered while this key
    /// press is recent).
    fn ask_paste(&mut self) {
        self.paste_serial = self.paste_serial.wrapping_add(1);
        self.paste = Assembly::default();
        self.out.push(Request::RequestPaste { id: WINDOW, serial: self.paste_serial });
    }

    /// Insert pasted text at the caret: one line, control characters
    /// dropped, at most 2048 characters in the bar.
    fn paste_text(&mut self, text: &str) {
        if self.focus != Focus::Address {
            return;
        }
        let room = 2048usize.saturating_sub(self.text.chars().count());
        let clean: String = text
            .chars()
            .map(|c| if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c })
            .filter(|c| !c.is_control())
            .take(room)
            .collect();
        let b = self.text.char_indices().nth(self.caret).map_or(self.text.len(), |(b, _)| b);
        self.text.insert_str(b, &clean);
        self.caret += clean.chars().count();
        self.error = None;
        self.log.push(format!("pasted {} bytes", clean.len()));
        self.paint_bar();
    }

    /// Set tab `i`'s expected sign-in (before anything loads in it).
    fn set_signin(&mut self, i: usize, state: Option<String>) {
        let t = &mut self.tabs[i];
        if let Some(e) = t.engine.as_mut() {
            e.expect_signin(state.as_deref());
        }
        t.signin = state;
    }

    fn set_focus(&mut self, focus: Focus) {
        if self.focus != focus {
            self.focus = focus;
            self.focus_engines();
        }
        if focus == Focus::Address {
            self.caret = self.text.chars().count();
        }
    }

    fn key(&mut self, code: u16, state: KeyState, m: u8, ch: Option<char>) {
        let down = state != KeyState::Released;
        let ctrl = m & mods::CTRL != 0;
        let alt = m & mods::ALT != 0;
        let shift = m & mods::SHIFT != 0;
        if down && state == KeyState::Pressed {
            let n = self.tabs.len();
            let cur = self.focused_tab().unwrap_or(0);
            match code {
                keys::L if ctrl => {
                    self.set_focus(Focus::Address);
                    self.paint_bar();
                    return;
                }
                keys::T if ctrl => {
                    if self.new_tab(address::START).is_some() {
                        self.set_focus(Focus::Address);
                        self.paint_bar();
                    }
                    return;
                }
                keys::W if ctrl => return self.close_tab(cur),
                keys::TAB if ctrl => return self.show_tab(if shift { (cur + n - 1) % n } else { (cur + 1) % n }),
                keys::K1 | keys::K2 | keys::K3 if ctrl && shift => {
                    return self.set_panes(usize::from(code - keys::K1) + 1);
                }
                keys::B if ctrl => {
                    self.strip_open = !self.strip_open;
                    return self.layout();
                }
                keys::F6 => {
                    self.focused = (self.focused + 1) % self.panes.len().max(1);
                    self.set_focus(Focus::Page);
                    self.focus_engines();
                    self.paint_all();
                    return self.sync_bar();
                }
                _ => {}
            }
        }
        if down {
            let e = self.focused_tab().and_then(|i| self.tabs[i].engine.as_mut());
            match code {
                keys::R if ctrl => return e.into_iter().for_each(|e| e.reload()),
                keys::F5 => return e.into_iter().for_each(|e| e.reload()),
                keys::LEFT if alt => return e.into_iter().for_each(|e| e.back()),
                keys::RIGHT if alt => return e.into_iter().for_each(|e| e.forward()),
                _ => {}
            }
        }
        if self.focus == Focus::Page {
            if let Some(e) = self.focused_tab().and_then(|i| self.tabs[i].engine.as_mut()) {
                e.input(Input::Key { code, ch, mods: m, pressed: down, repeat: state == KeyState::Repeated });
            }
            return;
        }
        if !down {
            return;
        }
        let len = self.text.chars().count();
        let at = |s: &str, i: usize| s.char_indices().nth(i).map_or(s.len(), |(b, _)| b);
        if state == KeyState::Pressed {
            match code {
                keys::C if ctrl && !alt => return self.copy_address(),
                keys::V if ctrl && !alt => return self.ask_paste(),
                keys::INSERT if shift && !ctrl && !alt => return self.ask_paste(),
                _ => {}
            }
        }
        match code {
            keys::ENTER | keys::KPENTER => {
                let typed = self.text.clone();
                self.navigate(&typed);
                return;
            }
            keys::ESC => {
                if let Some(i) = self.focused_tab() {
                    self.text = address::display(&self.tabs[i].url, &self.share);
                }
                self.error = None;
                self.set_focus(Focus::Page);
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

    fn motion(&mut self, x: i32, y: i32) {
        let p = self.page_drag.or_else(|| self.pane_at(x, y));
        if p != self.hover {
            self.leave();
            self.hover = p;
        }
        if let Some(p) = p {
            let r = self.pane_rect(p);
            if let Some(e) = self.pane_engine(p) {
                e.input(Input::Move { x: x - r.x, y: y - r.y });
            }
        }
    }

    fn leave(&mut self) {
        if let Some(p) = self.hover.take()
            && let Some(e) = self.pane_engine(p)
        {
            e.input(Input::Leave);
        }
    }

    fn tool_at(&self, x: i32, y: i32) -> Option<Tool> {
        let m = self.m?;
        TOOLS.into_iter().enumerate().find_map(|(i, t)| m.button(i as i32).contains(x, y).then_some(t))
    }

    /// The tab strip row under `y`: a tab, or `tabs.len()` for `+`.
    fn strip_row(&self, x: i32, y: i32) -> Option<usize> {
        let m = self.m?;
        let s = self.strip_rect();
        if !s.contains(x, y) {
            return None;
        }
        let row = (y - s.y - m.pad / 2).div_euclid(m.row());
        (row >= 0 && (row as usize) <= self.tabs.len()).then_some(row as usize)
    }

    fn button(&mut self, x: i32, y: i32, button: PointerButton, pressed: bool) {
        let b = match button {
            PointerButton::Left => Button::Left,
            PointerButton::Right => Button::Right,
            PointerButton::Middle => Button::Middle,
        };
        let pane = self.page_drag.or_else(|| if pressed { self.pane_at(x, y) } else { None });
        if let Some(p) = pane {
            if pressed && p != self.focused {
                self.focused = p;
                self.focus_engines();
                self.paint_all();
                self.sync_bar();
            }
            if pressed {
                self.set_focus(Focus::Page);
                self.paint_bar();
            }
            self.page_drag = pressed.then_some(p);
            let r = self.pane_rect(p);
            if let Some(e) = self.pane_engine(p) {
                e.input(Input::Button { x: x - r.x, y: y - r.y, button: b, pressed });
            }
            return;
        }
        if let Some(row) = self.strip_row(x, y) {
            if !pressed {
                return;
            }
            match (row == self.tabs.len(), b) {
                (true, Button::Left) => {
                    self.new_tab(address::START);
                }
                (false, Button::Left) => self.show_tab(row),
                (false, Button::Middle) => self.close_tab(row),
                _ => {}
            }
            return;
        }
        if b != Button::Left {
            return;
        }
        let tool = self.tool_at(x, y);
        if pressed {
            self.pressed = tool;
            if tool.is_none() && self.m.is_some_and(|m| m.field(self.size.0).contains(x, y)) {
                self.set_focus(Focus::Address);
                self.paint_bar();
            }
            return;
        }
        if tool.is_some() && tool == self.pressed.take() {
            let i = self.focused_tab();
            let (back, forward) = i.map_or((false, false), |i| (self.tabs[i].back, self.tabs[i].forward));
            if tool == Some(Tool::Strip) {
                self.strip_open = !self.strip_open;
                return self.layout();
            }
            if let Some(e) = i.and_then(|i| self.tabs[i].engine.as_mut()) {
                match tool {
                    Some(Tool::Back) if back => e.back(),
                    Some(Tool::Forward) if forward => e.forward(),
                    Some(Tool::Reload) => e.reload(),
                    _ => {}
                }
            }
        }
    }

    /// The time (ms since the browser started): timeouts of the
    /// assistant's calls and of captured redirects.
    pub fn tick(&mut self, now: u64) {
        self.now = now;
        self.redirects.retain(|(_, _, at)| now.saturating_sub(*at) < REDIRECT_TTL_MS);
        let mut i = 0;
        while i < self.calls.len() {
            match self.calls[i].clone() {
                Waiting::Open { token, uid, deadline } if now >= deadline => {
                    self.calls.remove(i);
                    let (pos, data) = match self.tabs.iter().position(|t| t.uid == uid) {
                        Some(p) => {
                            let t = &self.tabs[p];
                            let url = address::display(&t.url, &self.share);
                            (p as i64 + 1, format!("{}\n{url}\n(still loading)", t.shown_title()))
                        }
                        None => (-bridge::ENOENT, String::new()),
                    };
                    self.answers.push(Answer { token, result: pos, data: cut(data.as_bytes()) });
                }
                Waiting::Read { token, deadline, .. } if now >= deadline => {
                    self.calls.remove(i);
                    self.answers.push(Answer {
                        token,
                        result: -bridge::EIO,
                        data: b"the page did not answer".to_vec(),
                    });
                }
                _ => i += 1,
            }
        }
    }

    /// Serve one of the assistant's calls (its caller was checked).
    pub fn call(&mut self, token: u64, call: Call) {
        match call {
            Call::Status => {
                let data = self.status_text();
                self.answers.push(Answer { token, result: self.tabs.len() as i64, data: cut(data.as_bytes()) });
            }
            Call::Redirect { state } => {
                let found = self.redirects.iter().position(|(s, _, _)| *s == state);
                let answer = match found {
                    Some(p) => {
                        let (_, url, _) = self.redirects.remove(p);
                        self.log.push("handed a sign-in redirect to Sovereign AI".into());
                        Answer { token, result: 1, data: url.into_bytes() }
                    }
                    None => Answer { token, result: 0, data: Vec::new() },
                };
                self.answers.push(answer);
            }
            Call::Open { url, new_tab } => {
                let typed = match address::normalise(&url) {
                    Ok(u) if u.starts_with("http://") || u.starts_with("https://") || u.starts_with("sovereign:") => u,
                    Ok(u) => return self.refuse(token, bridge::EINVAL, &format!("{u}: only http(s) addresses")),
                    Err(e) => return self.refuse(token, bridge::EINVAL, &e),
                };
                self.log.push(format!(
                    "Sovereign AI opens {}{}",
                    logged(&typed),
                    if new_tab { " in a new tab" } else { "" }
                ));
                // A sign-in page names its `state`: the redirect this tab
                // will keep for the assistant.
                let signin = bridge::query_param(&typed, "state");
                let i = if new_tab {
                    match self.open_tab(&typed, signin) {
                        Some(i) => i,
                        None => return self.refuse(token, bridge::EBUSY, &format!("at most {MAX_TABS} tabs")),
                    }
                } else {
                    let Some(i) = self.focused_tab() else { return self.refuse(token, bridge::ENOENT, "no tab") };
                    self.set_signin(i, signin);
                    self.go(&typed);
                    i
                };
                let uid = self.tabs[i].uid;
                self.calls.push(Waiting::Open { token, uid, deadline: self.now + bridge::OPEN_WAIT_MS });
            }
            Call::ForProgram { url } => {
                let checked = session::web_address(&url).map_err(str::to_string).and_then(address::normalise);
                let typed = match checked {
                    Ok(u) => u,
                    Err(e) => {
                        self.log.push(format!("refused an address for a program: {e}"));
                        return self.refuse(token, session::EINVAL, &e);
                    }
                };
                let Some(i) = self.open_tab(&typed, None) else {
                    return self.refuse(token, session::EBUSY, &format!("at most {MAX_TABS} tabs"));
                };
                self.log.push(format!("opened for a program in tab {}: {}", i + 1, logged(&typed)));
                self.out.push(Request::Activate { id: WINDOW });
                self.answers.push(Answer { token, result: i as i64 + 1, data: Vec::new() });
            }
            Call::Read { tab, offset, fresh } => {
                let i = if tab == 0 { self.focused_tab() } else { usize::try_from(tab - 1).ok() };
                let Some(i) = i.filter(|&i| i < self.tabs.len()) else {
                    return self.refuse(token, bridge::ENOENT, &format!("no tab {tab}"));
                };
                let t = &mut self.tabs[i];
                if !fresh && let Some(text) = &t.text {
                    let a = read_answer(token, text, offset);
                    self.answers.push(a);
                    return;
                }
                let Some(e) = t.engine.as_mut() else {
                    return self.refuse(token, bridge::EIO, &format!("tab {} is asleep: show it to read it", i + 1));
                };
                if !t.extracting {
                    t.extracting = true;
                    e.extract();
                }
                let uid = t.uid;
                self.calls.push(Waiting::Read { token, uid, offset, deadline: self.now + EXTRACT_WAIT_MS });
            }
        }
    }

    fn refuse(&mut self, token: u64, errno: i64, why: &str) {
        self.answers.push(Answer { token, result: -errno, data: cut(why.as_bytes()) });
    }

    fn fail_reads(&mut self, uid: u64, why: &str) {
        let mut i = 0;
        while i < self.calls.len() {
            match self.calls[i] {
                Waiting::Read { token, uid: u, .. } if u == uid => {
                    self.calls.remove(i);
                    self.refuse(token, bridge::EIO, why);
                }
                _ => i += 1,
            }
        }
    }

    fn status_text(&self) -> String {
        let focused = self.focused_tab().map_or(0, |i| i + 1);
        let mut out = format!("tabs {}, panes {}, focused tab {focused}\n", self.tabs.len(), self.panes.len());
        for (i, t) in self.tabs.iter().enumerate() {
            let state = match self.panes.iter().position(|&p| p == i) {
                Some(p) if Some(i) == self.focused_tab() => format!("shown in pane {} (focused)", p + 1),
                Some(p) => format!("shown in pane {}", p + 1),
                None if t.engine.is_some() => "hidden".into(),
                None => "asleep".into(),
            };
            let loading = if t.loading { ", loading" } else { "" };
            let blocked = if t.blocked > 0 { format!(", {} requests blocked", t.blocked) } else { String::new() };
            let title: String = t.shown_title().chars().take(100).collect();
            out.push_str(&format!(
                "tab {}: {state}{loading}{blocked}; title {title:?}; {}\n",
                i + 1,
                address::display(&t.url, &self.share)
            ));
        }
        out
    }

    /// Run the engines and take in what changed.
    pub fn pump(&mut self) {
        self.host.spin();
        for i in 0..self.tabs.len() {
            let notices = match self.tabs[i].engine.as_mut() {
                Some(e) => e.pump(),
                None => continue,
            };
            for n in notices {
                self.notice(i, n);
            }
        }
    }

    fn notice(&mut self, i: usize, n: Notice) {
        let focused = self.focused_tab() == Some(i);
        let visible = self.panes.contains(&i);
        match n {
            Notice::Url(url) => {
                self.tabs[i].url = url;
                if focused {
                    self.sync_bar();
                }
                self.paint_strip();
            }
            Notice::Title(t) => {
                self.tabs[i].title = t.filter(|t| !t.trim().is_empty());
                if focused {
                    self.sync_bar();
                }
                self.paint_strip();
            }
            Notice::Loading(on) => {
                let t = &mut self.tabs[i];
                t.loading = on;
                if on {
                    t.blocked = 0;
                    t.text = None;
                } else {
                    let what = logged(&address::display(&t.url, &self.share));
                    self.log.push(if self.tabs.len() == 1 {
                        format!("loaded {what}")
                    } else {
                        format!("loaded {what} in tab {}", i + 1)
                    });
                    let t = &mut self.tabs[i];
                    t.announce = true;
                    t.announce_serial = None;
                }
                if focused {
                    self.paint_bar();
                }
            }
            Notice::History { back, forward } => {
                (self.tabs[i].back, self.tabs[i].forward) = (back, forward);
                if focused {
                    self.paint_bar();
                }
            }
            Notice::Status(_) => {}
            Notice::Console(line) => self.log.push(format!("console: {}", line.chars().take(200).collect::<String>())),
            Notice::Failed(why) => {
                self.log.push(format!("failed: {why}"));
                let uid = self.tabs[i].uid;
                self.tabs[i].error = Some(why.clone());
                self.finish_opens(uid, bridge::EIO, why);
                if focused {
                    self.paint_bar();
                }
            }
            Notice::Frame => self.frame(i, visible),
            Notice::Blocked { host, reason } => {
                let t = &mut self.tabs[i];
                t.blocked = t.blocked.saturating_add(1);
                if t.blocked <= MAX_BLOCK_LOG {
                    self.log.push(format!("blocked {host}: {reason}"));
                }
                if focused {
                    self.paint_strip();
                }
            }
            Notice::Captured(url) => {
                if self.capture(i, &url) {
                    self.load(i, SIGNIN);
                }
            }
            Notice::Extract(result) => {
                let t = &mut self.tabs[i];
                t.extracting = false;
                let uid = t.uid;
                match result {
                    Ok(page) => {
                        let text = page.render(bridge::MAX_PAGE_TEXT, bridge::MAX_LINKS);
                        self.log.push(format!("tab {} read by Sovereign AI ({} bytes)", i + 1, text.len()));
                        self.tabs[i].text = Some(text.clone());
                        let mut k = 0;
                        while k < self.calls.len() {
                            match self.calls[k] {
                                Waiting::Read { token, uid: u, offset, .. } if u == uid => {
                                    self.calls.remove(k);
                                    self.answers.push(read_answer(token, &text, offset));
                                }
                                _ => k += 1,
                            }
                        }
                    }
                    Err(e) => self.fail_reads(uid, &e),
                }
            }
        }
    }

    fn frame(&mut self, i: usize, visible: bool) {
        let t = &mut self.tabs[i];
        let Some(e) = t.engine.as_mut() else { return };
        if !e.take_frame(&mut t.page) {
            return;
        }
        t.frames += 1;
        if visible && let Some(p) = self.panes.iter().position(|&x| x == i) {
            self.paint_pane(p);
        }
    }

    fn paint_all(&mut self) {
        if let (Some(img), Some(d)) = (self.image.as_mut(), self.damage.as_mut()) {
            let c = Rect::new(0, 0, img.width() as i32, img.height() as i32);
            img.canvas().fill(c, STRIP);
            d.add_screen();
        }
        self.paint_bar();
        self.paint_strip();
        for p in 0..self.panes.len() {
            self.paint_pane(p);
        }
    }

    fn paint_pane(&mut self, p: usize) {
        let r = self.pane_rect(p);
        let i = self.panes[p];
        let focused = p == self.focused && self.panes.len() > 1;
        let (Some(img), Some(d)) = (self.image.as_mut(), self.damage.as_mut()) else { return };
        let page = &self.tabs[i].page;
        let w = (page.width() as i32).min(r.w).max(0) as usize;
        for y in 0..r.h.min(page.height() as i32).max(0) {
            let dst = (r.y + y) as u32;
            if dst >= img.height() {
                break;
            }
            img.row_mut(dst)[r.x as usize..r.x as usize + w].copy_from_slice(&page.row(y as u32)[..w]);
        }
        let mut c = img.canvas();
        if (page.width() as i32) < r.w || (page.height() as i32) < r.h {
            // Not painted at this size yet.
            c.fill(Rect::new(r.x + w as i32, r.y, r.w - w as i32, r.h), BLANK);
            c.fill(Rect::new(r.x, r.y + page.height() as i32, w as i32, r.h - page.height() as i32), BLANK);
        }
        if focused {
            c.fill(Rect::new(r.x, r.y, r.w, 2), ACCENT);
        }
        d.add(r);
    }

    fn paint_strip(&mut self) {
        let Some(m) = self.m else { return };
        let s = self.strip_rect();
        let focused = self.focused_tab();
        let rows: Vec<(String, Color, Option<Color>)> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let label = if self.strip_open {
                    let name = match t.shown_title() {
                        n if n.is_empty() => address::display(&t.url, &self.share),
                        n => n,
                    };
                    format!("{} {name}", i + 1)
                } else {
                    format!("{}", i + 1)
                };
                let ink = if t.engine.is_none() { BAR_DIM } else { BAR_INK };
                let bg = if Some(i) == focused {
                    Some(FIELD_ACTIVE)
                } else if self.panes.contains(&i) {
                    Some(FIELD)
                } else {
                    None
                };
                (label, if Some(i) == focused { ACCENT } else { ink }, bg)
            })
            .collect();
        let blocked = focused.map_or(0, |i| self.tabs[i].blocked);
        let (Some(img), Some(d)) = (self.image.as_mut(), self.damage.as_mut()) else { return };
        let mut c = img.canvas();
        let mut c = c.clipped(s);
        c.fill(s, STRIP);
        let fw = m.font.width as i32;
        let cols = ((s.w - m.pad) / fw).max(1) as usize;
        let mut y = s.y + m.pad / 2;
        for (label, ink, bg) in rows.iter().chain(std::iter::once(&("+".to_string(), BAR_INK, None))) {
            if let Some(bg) = bg {
                c.fill_rounded(Rect::new(s.x + 2, y, s.w - 4, m.row()), 4, *bg);
            }
            let text: String = label.chars().take(cols).map(|ch| if m.font.has(ch) { ch } else { '?' }).collect();
            c.text(m.font, s.x + m.pad / 2 + 2, y + m.pad / 2, &text, *ink);
            y += m.row();
        }
        if self.strip_open && blocked > 0 {
            c.text(m.font, s.x + m.pad / 2 + 2, y + m.pad / 2, &format!("{blocked} blocked"), BAR_DIM);
        }
        d.add(s);
    }

    fn paint_bar(&mut self) {
        let Some(m) = self.m else { return };
        let (w, _) = self.size;
        let shown = self.text.clone();
        let t = self.focused_tab().map(|i| &self.tabs[i]);
        let (back, forward, loading) = t.map_or((false, false, false), |t| (t.back, t.forward, t.loading));
        let error = self.error.clone().or_else(|| t.and_then(|t| t.error.clone()));
        let (Some(img), Some(d)) = (self.image.as_mut(), self.damage.as_mut()) else { return };
        let mut c = img.canvas();
        let bar = Rect::new(0, 0, w as i32, m.bar);
        c.fill(bar, BAR);
        let tools = [(ICON_BACK, back), (ICON_FORWARD, forward), (ICON_RELOAD, true), (ICON_STRIP, true)];
        for (i, (icon, on)) in tools.into_iter().enumerate() {
            let r = m.button(i as i32);
            let icon = if i == 2 && loading { ICON_STOP } else { icon };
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
        let (text, ink) = match (&error, active) {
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
        if loading {
            c.fill_rounded(m.mark(w), m.mark(w).w / 2, ACCENT);
        }
        d.add(bar);
    }
}

/// `data` cut to one bus reply.
fn cut(data: &[u8]) -> Vec<u8> {
    data[..data.len().min(bridge::CHUNK)].to_vec()
}

fn read_answer(token: u64, text: &str, offset: u64) -> Answer {
    let (_, chunk) = bridge::chunk(text, usize::try_from(offset).unwrap_or(usize::MAX));
    Answer { token, result: text.len() as i64, data: chunk.as_bytes().to_vec() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_engine::TestHost;

    fn opened(start: &str) -> Browser {
        let mut b = Browser::new(start, address::SHARE, Box::new(TestHost));
        assert_eq!(b.take_requests(), [Request::Hello { version: VERSION, name: NAME.into() }]);
        b.handle(Event::Welcome { version: VERSION, width: 1280, height: 800 }).expect("welcome");
        let r = b.take_requests();
        assert!(matches!(r[0], Request::CreateWindow { width: 1024, height: 640, .. }), "{r:?}");
        assert!(matches!(r[1], Request::Resizable { .. }));
        assert!(matches!(r[2], Request::Attach { width: 1024, height: 640, .. }));
        let Some(Request::Commit { serial, .. }) = r.last() else { panic!("{r:?}") };
        b.handle(Event::Done { id: WINDOW, serial: *serial }).expect("done");
        b.handle(Event::Focus { id: WINDOW, focused: true }).expect("focus");
        b.pump();
        b
    }

    fn done(b: &mut Browser) -> Vec<Request> {
        let r = b.take_requests();
        if let Some(Request::Commit { serial, .. }) = r.iter().rev().find(|r| matches!(r, Request::Commit { .. })) {
            b.handle(Event::Done { id: WINDOW, serial: *serial }).expect("done");
        }
        r
    }

    fn settle(b: &mut Browser) {
        for _ in 0..10 {
            b.pump();
            done(b);
        }
    }

    fn key(b: &mut Browser, code: u16, m: u8, ch: Option<char>) {
        for state in [KeyState::Pressed, KeyState::Released] {
            b.handle(Event::Key { id: WINDOW, code, state, mods: m, ch }).expect("key");
        }
    }

    fn type_address(b: &mut Browser, text: &str) {
        key(b, keys::L, mods::CTRL, Some('l'));
        for _ in 0..60 {
            key(b, keys::BACKSPACE, 0, None);
        }
        for c in text.chars() {
            key(b, 0, 0, Some(c));
        }
        key(b, keys::ENTER, 0, None);
    }

    #[test]
    fn opens_the_start_page_and_announces_it() {
        let mut b = opened("sovereign:start");
        let log = b.take_log();
        assert!(log.iter().any(|l| l == "load sovereign:start"), "{log:?}");
        assert!(log.iter().any(|l| l == "loaded sovereign:start"), "{log:?}");
        assert_eq!(b.address(), "sovereign:start");
        assert_eq!(b.focus(), Focus::Page);
        let r = done(&mut b);
        assert!(
            r.iter().any(
                |r| matches!(r, Request::SetTitle { title, .. } if title == "Test page: start.html - Sovereign Browser")
            ),
            "{r:?}"
        );
        assert_eq!(b.take_log(), ["shown sovereign:start (1 frames)"]);
        assert!(b.settled());
        // The page is below the toolbar, right of the tab strip.
        let img = b.image(WINDOW).expect("image");
        let m = Metrics::new(800);
        assert_eq!(img.pixel(0, 0), Some(BAR));
        let x = m.strip_width(true) as u32;
        assert_eq!(img.pixel(x, m.bar as u32 + 1), Some(rgb(0x2b, 0x4c, 0x9c)), "the test page's band");
        assert_eq!(img.pixel(1, m.bar as u32 + 1), Some(STRIP));
    }

    #[test]
    fn typing_an_address() {
        let mut b = opened("sovereign:start");
        done(&mut b);
        key(&mut b, keys::L, mods::CTRL, Some('l'));
        assert_eq!(b.focus(), Focus::Address);
        for _ in 0..20 {
            key(&mut b, keys::BACKSPACE, 0, None);
        }
        assert_eq!(b.address(), "");
        for c in "example.org".chars() {
            key(&mut b, 0, 0, Some(c));
        }
        key(&mut b, keys::LEFT, 0, None);
        key(&mut b, 0, 0, Some('X'));
        assert_eq!(b.address(), "example.orXg");
        key(&mut b, keys::DELETE, 0, None);
        key(&mut b, keys::BACKSPACE, 0, None);
        key(&mut b, keys::END, 0, None);
        key(&mut b, 0, 0, Some('g'));
        key(&mut b, keys::ENTER, 0, None);
        b.pump();
        assert_eq!(b.address(), "https://example.org");
        assert_eq!(b.focus(), Focus::Page);
        let log = b.take_log();
        assert!(log.contains(&"load https://example.org".to_string()), "{log:?}");
        type_address(&mut b, "two words");
        assert_eq!(b.focus(), Focus::Address);
        assert!(b.take_log().iter().any(|l| l.starts_with("refused: not an address")));
        key(&mut b, keys::ESC, 0, None);
        assert_eq!(b.address(), "https://example.org");
    }

    #[test]
    fn page_input_back_forward_and_resize() {
        let mut b = opened("sovereign:a");
        done(&mut b);
        let m = Metrics::new(800);
        let (bar, sx) = (m.bar as u32, m.strip_width(true) as u32);
        key(&mut b, 30, 0, Some('a'));
        b.pump();
        let r = done(&mut b);
        assert!(r.iter().any(|r| matches!(r, Request::Commit { damage, .. } if damage.iter().any(|a| a.y == bar))));
        for pressed in [true, false] {
            b.handle(Event::Button { id: WINDOW, x: sx + 10, y: bar + 5, button: PointerButton::Left, pressed })
                .expect("click");
        }
        type_address(&mut b, "sovereign:b");
        b.pump();
        let r = m.button(0);
        for pressed in [true, false] {
            b.handle(Event::Button {
                id: WINDOW,
                x: (r.x + 2) as u32,
                y: (r.y + 2) as u32,
                button: PointerButton::Left,
                pressed,
            })
            .expect("back");
        }
        b.pump();
        assert_eq!(b.address(), "sovereign:a");
        key(&mut b, keys::RIGHT, mods::ALT, None);
        b.pump();
        assert_eq!(b.address(), "sovereign:b");
        done(&mut b);
        b.handle(Event::Configure { id: WINDOW, serial: 1, width: 636, height: 700 }).expect("configure");
        b.pump();
        let r = b.take_requests();
        assert!(r.iter().any(|r| matches!(r, Request::Attach { width: 636, height: 700, .. })), "{r:?}");
        assert_eq!(b.size(), (636, 700));
    }

    #[test]
    fn tabs_panes_and_sleep() {
        let mut b = opened("sovereign:t1");
        settle(&mut b);
        for n in 2..=5 {
            key(&mut b, keys::T, mods::CTRL, Some('t'));
            assert_eq!(b.focus(), Focus::Address, "a new tab focuses the address bar");
            type_address(&mut b, &format!("sovereign:t{n}"));
            settle(&mut b);
        }
        assert_eq!(b.tabs().len(), 5);
        assert_eq!(b.panes(), (&[4][..], 0));
        // Tab 5 shown, tabs 4 and 3 awake, 1 and 2 asleep.
        let awake: Vec<bool> = b.tabs().iter().map(|t| t.1).collect();
        assert_eq!(awake, [false, false, true, true, true]);
        let log = b.take_log();
        assert!(log.contains(&"tab 1 asleep".to_string()) && log.contains(&"tab 2 asleep".to_string()), "{log:?}");
        // Showing tab 1 wakes it and reloads its page.
        key(&mut b, keys::TAB, mods::CTRL, None);
        settle(&mut b);
        assert_eq!(b.address(), "sovereign:t1");
        assert!(b.take_log().contains(&"tab 1 awake".to_string()));
        // Three panes: the tabs shown last fill them.
        key(&mut b, keys::K3, mods::CTRL | mods::SHIFT, Some('#'));
        settle(&mut b);
        assert_eq!(b.panes(), (&[0, 4, 3][..], 0));
        assert!(b.settled());
        key(&mut b, keys::F6, 0, None);
        assert_eq!(b.panes().1, 1);
        assert_eq!(b.address(), "sovereign:t5");
        // A click in the third pane focuses it.
        let r = b.pane_rect(2);
        for pressed in [true, false] {
            b.handle(Event::Button {
                id: WINDOW,
                x: (r.x + 5) as u32,
                y: (r.y + 5) as u32,
                button: PointerButton::Left,
                pressed,
            })
            .expect("click");
        }
        assert_eq!(b.panes().1, 2);
        assert_eq!(b.address(), "sovereign:t4");
        // Closing a shown tab fills its pane with another.
        key(&mut b, keys::W, mods::CTRL, Some('w'));
        settle(&mut b);
        assert_eq!(b.tabs().len(), 4);
        assert_eq!(b.panes().0.len(), 3);
        key(&mut b, keys::K1, mods::CTRL | mods::SHIFT, Some('!'));
        assert_eq!(b.panes().0.len(), 1);
        // The strip folds.
        let before = b.content_rect();
        key(&mut b, keys::B, mods::CTRL, Some('b'));
        assert!(b.content_rect().w > before.w);
    }

    #[test]
    fn signin_redirects_are_captured_only_in_the_assistants_sign_in_tab() {
        let mut b = opened("sovereign:start");
        settle(&mut b);
        b.tick(1000);
        // In an ordinary tab a loopback redirect loads like any address (a
        // program such as claude listens there), its query never logged.
        type_address(&mut b, "127.0.0.1:8085/?state=st8&code=4%2F0Ab");
        settle(&mut b);
        let log = b.take_log();
        assert!(log.contains(&"load http://127.0.0.1:8085/?...".to_string()), "{log:?}");
        assert!(!log.iter().any(|l| l.contains("captured")), "{log:?}");
        assert!(!log.iter().any(|l| l.contains("0Ab") || l.contains("st8")), "neither code nor state is logged: {log:?}");
        // Sovereign AI opens its sign-in page: that tab keeps the redirect
        // carrying the page's state, and only that one.
        b.call(1, Call::Open { url: "https://accounts.example/auth?client_id=c&state=st8".into(), new_tab: true });
        settle(&mut b);
        let log = b.take_log();
        assert!(
            log.contains(&"Sovereign AI opens https://accounts.example/auth?... in a new tab".to_string()),
            "{log:?}"
        );
        type_address(&mut b, "127.0.0.1:8085/?state=other&code=x");
        assert!(!b.take_log().iter().any(|l| l.contains("captured")), "another state loads");
        type_address(&mut b, "127.0.0.1:8085/?state=st8&code=4%2F0Ab");
        settle(&mut b);
        let log = b.take_log();
        assert!(log.contains(&"captured a sign-in redirect to 127.0.0.1:8085; kept for Sovereign AI".to_string()));
        assert!(log.contains(&"load sovereign:signin".to_string()), "{log:?}");
        assert!(!log.iter().any(|l| l.contains("0Ab") || l.contains("st8")), "neither code nor state is logged");
        assert_eq!(b.address(), "sovereign:signin");
        b.call(2, Call::Redirect { state: "wrong".into() });
        b.call(3, Call::Redirect { state: "st8".into() });
        b.call(4, Call::Redirect { state: "st8".into() });
        let a: Vec<Answer> = b.take_answers().into_iter().filter(|a| a.token >= 2).collect();
        assert_eq!((a[0].result, a[1].result, a[2].result), (0, 1, 0));
        assert_eq!(a[1].data, b"http://127.0.0.1:8085/?state=st8&code=4%2F0Ab");
        // The sign-in is over: the same redirect again loads.
        type_address(&mut b, "127.0.0.1:8085/?state=st8&code=again");
        assert!(!b.take_log().iter().any(|l| l.contains("captured")));
        // An old capture expires.
        b.call(5, Call::Open { url: "https://accounts.example/auth?state=old".into(), new_tab: false });
        b.go("http://localhost:8085/?state=old&code=x");
        b.tick(1000 + REDIRECT_TTL_MS);
        b.call(6, Call::Redirect { state: "old".into() });
        assert_eq!(b.take_answers().iter().find(|a| a.token == 6).map(|a| a.result), Some(0));
    }

    #[test]
    fn programs_open_addresses_in_a_new_tab() {
        let mut b = opened("sovereign:start");
        settle(&mut b);
        b.take_requests();
        let sign_in = "https://claude.com/cai/oauth/authorize?code=true&state=SECRET";
        b.call(1, Call::ForProgram { url: sign_in.into() });
        let a = b.take_answers();
        assert_eq!((a[0].token, a[0].result), (1, 2), "answered with the new tab at once");
        assert!(b.take_requests().contains(&Request::Activate { id: WINDOW }), "the window comes forward");
        assert_eq!(b.panes(), (&[1][..], 0));
        let log = b.take_log();
        assert!(log.contains(&"opened for a program in tab 2: https://claude.com/cai/oauth/authorize?...".to_string()));
        assert!(!log.iter().any(|l| l.contains("SECRET")), "{log:?}");
        for (t, bad) in [(2, "file:///etc/passwd"), (3, "sovereign:start"), (4, "javascript:alert(1)"), (5, "")] {
            b.call(t, Call::ForProgram { url: bad.into() });
            assert_eq!(b.take_answers()[0].result, -session::EINVAL, "{bad}");
        }
        assert_eq!(b.tabs().len(), 2);
    }

    #[test]
    fn the_address_bar_copies_and_pastes() {
        let mut b = opened("sovereign:start");
        settle(&mut b);
        key(&mut b, keys::L, mods::CTRL, Some('l'));
        b.take_requests();
        key(&mut b, keys::C, mods::CTRL, Some('c'));
        let r = b.take_requests();
        assert!(
            matches!(&r[0], Request::SetClipboard { id: WINDOW, bytes, .. } if bytes == b"sovereign:start"),
            "{r:?}"
        );
        for _ in 0..60 {
            key(&mut b, keys::BACKSPACE, 0, None);
        }
        key(&mut b, keys::V, mods::CTRL, Some('v'));
        let r = b.take_requests();
        let Some(Request::RequestPaste { id: WINDOW, serial }) = r.first().cloned() else { panic!("{r:?}") };
        b.handle(Event::Paste {
            id: WINDOW,
            serial: serial.wrapping_sub(1),
            total: 3,
            offset: 0,
            bytes: b"old".to_vec(),
        })
        .expect("a stale paste");
        assert_eq!(b.address(), "");
        let text = "example.org/a\nb";
        b.handle(Event::Paste {
            id: WINDOW,
            serial,
            total: text.len() as u32,
            offset: 0,
            bytes: text.as_bytes().to_vec(),
        })
        .expect("paste");
        assert_eq!(b.address(), "example.org/a b", "one line");
    }

    #[test]
    fn the_assistant_reads_and_opens() {
        let mut b = opened("sovereign:start");
        settle(&mut b);
        b.call(1, Call::Status);
        let a = b.take_answers();
        assert_eq!(a[0].result, 1);
        let status = String::from_utf8(a[0].data.clone()).expect("utf-8");
        assert_eq!(
            status,
            "tabs 1, panes 1, focused tab 1\ntab 1: shown in pane 1 (focused); title \"Test page: start.html\"; sovereign:start\n"
        );
        b.call(2, Call::Read { tab: 0, offset: 0, fresh: true });
        assert!(b.take_answers().is_empty(), "waits for the engine");
        b.pump();
        let a = b.take_answers();
        assert_eq!(a[0].token, 2);
        let text = String::from_utf8(a[0].data.clone()).expect("utf-8");
        assert!(
            text.starts_with(
                "Title: Test page: start.html\nURL: file:///usr/share/sovereign-browser/pages/start.html\n"
            ),
            "{text}"
        );
        assert!(text.contains("- next -> "), "{text}");
        assert_eq!(a[0].result as usize, text.len());
        // A cached read at an offset answers at once.
        b.call(3, Call::Read { tab: 1, offset: 7, fresh: false });
        assert_eq!(b.take_answers()[0].data, text.as_bytes()[7..]);
        b.call(4, Call::Read { tab: 9, offset: 0, fresh: false });
        assert_eq!(b.take_answers()[0].result, -bridge::ENOENT);
        // An open answers once its page shows.
        b.call(5, Call::Open { url: "sovereign:other".into(), new_tab: true });
        b.call(6, Call::Open { url: "javascript:alert(1)".into(), new_tab: false });
        let a = b.take_answers();
        assert_eq!((a.len(), a[0].token, a[0].result), (1, 6, -bridge::EINVAL));
        settle(&mut b);
        let a = b.take_answers();
        assert_eq!((a[0].token, a[0].result), (5, 2));
        assert_eq!(a[0].data, b"Test page: other.html\nsovereign:other");
        assert_eq!(b.panes(), (&[1][..], 0), "the new tab is in the focused pane");
        // An open that never shows answers after the wait.
        b.tick(0);
        b.call(7, Call::Open { url: "example.org".into(), new_tab: false });
        b.tick(bridge::OPEN_WAIT_MS + 1);
        let a = b.take_answers();
        assert!(a.iter().any(|a| a.token == 7), "{a:?}");
    }

    #[test]
    fn same_input_same_pixels() {
        let run = || {
            let mut b = opened("sovereign:start");
            settle(&mut b);
            b.new_tab("sovereign:two");
            b.set_panes(2);
            settle(&mut b);
            b.image(WINDOW).expect("image").pixels().to_vec()
        };
        assert_eq!(run(), run());
    }
}
