// Copyright (c) 2026 Bobby "Zero" Spicer
// SPDX-License-Identifier: MPL-2.0

//! A deterministic engine for tests and smoke screenshots.
//!
//! It fetches nothing and runs no script: a page is drawn from its URL
//! alone, with the Spleen bitmap font, so the same URL, size and input
//! always give the same pixels on any machine. It still behaves like an
//! engine to the shell: loading takes one pump (`Loading(true)`, then the
//! URL, title, history, `Loading(false)` and a frame), input changes the
//! page (typed text, click marks, wheel scrolling, the hovered box),
//! history works, and [`WebEngine::extract`] answers with the page's text.
//! A click on box 3 opens a new window on the page's address + `#opened`
//! (as `target="_blank"` would), one on box 6 closes the page's window (as
//! `window.close()`). [`TestHost`] makes one per tab.

use sovereign_gfx::color::{Color, rgb};
use sovereign_gfx::{Font, Image, Rect};
use sovereign_wire::mods;

use crate::engine::{Button, EngineHost, Input, Notice, Page, WebEngine};

/// Page background.
const PAGE: Color = rgb(0xf6, 0xf7, 0xfb);
/// Text.
const INK: Color = rgb(0x1d, 0x22, 0x2e);
/// The header band.
const BAND: Color = rgb(0x2b, 0x4c, 0x9c);
/// Box colours.
const BOXES: [Color; 6] = [
    rgb(0xe0, 0x6c, 0x75),
    rgb(0x98, 0xc3, 0x79),
    rgb(0xe5, 0xc0, 0x7b),
    rgb(0x61, 0xaf, 0xef),
    rgb(0xc6, 0x78, 0xdd),
    rgb(0x56, 0xb6, 0xc2),
];
/// Most typed characters kept.
const MAX_TYPED: usize = 64;
/// Most click marks kept.
const MAX_MARKS: usize = 16;
/// Pixels per wheel detent.
const SCROLL_STEP: i32 = 48;
/// Backspace.
const BACKSPACE: u16 = 14;

/// Makes [`TestEngine`]s.
#[derive(Debug, Default)]
pub struct TestHost;

impl EngineHost for TestHost {
    fn name(&self) -> &'static str {
        "test"
    }

    fn create(&mut self) -> Box<dyn WebEngine> {
        Box::new(TestEngine::new())
    }
}

/// The test engine.
#[derive(Debug)]
pub struct TestEngine {
    width: u32,
    height: u32,
    history: Vec<String>,
    at: usize,
    /// A load asked for and not yet done.
    pending: Option<String>,
    typed: String,
    marks: Vec<(i32, i32)>,
    scroll: i32,
    hover: Option<usize>,
    focused: bool,
    dirty: bool,
    notices: Vec<Notice>,
    /// A new window the page opened, waiting for the shell.
    opened: Option<Box<TestEngine>>,
    /// The modifiers of the last key event, as a Servo document keeps
    /// them: a click while they hold Ctrl is a Ctrl+click.
    modifiers: u8,
}

impl Default for TestEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TestEngine {
    /// An engine with no page.
    pub fn new() -> Self {
        Self {
            width: 1,
            height: 1,
            history: Vec::new(),
            at: 0,
            pending: None,
            typed: String::new(),
            marks: Vec::new(),
            scroll: 0,
            hover: None,
            focused: false,
            dirty: false,
            notices: Vec::new(),
            opened: None,
            modifiers: 0,
        }
    }

    fn url(&self) -> Option<&str> {
        self.history.get(self.at).map(String::as_str)
    }

    /// The page title for `url`.
    pub fn title_of(url: &str) -> String {
        format!("Test page: {}", url.rsplit('/').find(|s| !s.is_empty()).unwrap_or(url))
    }

    fn font(&self) -> &'static Font {
        // The page's own text size, independent of the screen.
        sovereign_gfx::font::FONTS[0]
    }

    /// The boxes' rectangles (page coordinates, before scrolling).
    pub fn boxes(&self) -> [Rect; 6] {
        let f = self.font();
        let top = 3 * f.height as i32 + 24;
        let w = ((self.width as i32 - 4 * 16) / 3).max(8);
        let h = 72;
        std::array::from_fn(|i| {
            let (col, row) = ((i % 3) as i32, (i / 3) as i32);
            Rect::new(16 + col * (w + 16), top + row * (h + 16), w, h)
        })
    }

    fn start_load(&mut self, url: String) {
        self.pending = Some(url);
        self.notices.push(Notice::Loading(true));
    }

    fn arrive(&mut self) {
        let Some(url) = self.url().map(str::to_string) else { return };
        (self.typed, self.marks, self.scroll, self.hover) = (String::new(), Vec::new(), 0, None);
        self.notices.push(Notice::Url(url.clone()));
        self.notices.push(Notice::Title(Some(Self::title_of(&url))));
        self.notices.push(Notice::History { back: self.at > 0, forward: self.at + 1 < self.history.len() });
        self.notices.push(Notice::Loading(false));
        self.dirty = true;
    }

    fn paint(&self, out: &mut Image) {
        let f = self.font();
        let mut c = out.canvas();
        let (w, h) = (self.width as i32, self.height as i32);
        c.fill(Rect::new(0, 0, w, h), PAGE);
        let Some(url) = self.url() else { return };
        let dy = -self.scroll;
        let band = 2 * f.height as i32 + 8;
        c.fill(Rect::new(0, dy, w, band), BAND);
        c.text(f, 16, dy + 4, &Self::title_of(url), rgb(0xff, 0xff, 0xff));
        c.text(f, 16, dy + 4 + f.height as i32, url, rgb(0xc8, 0xd4, 0xf0));
        for (i, r) in self.boxes().into_iter().enumerate() {
            let r = Rect::new(r.x, r.y + dy, r.w, r.h);
            c.fill(r, BOXES[i]);
            if self.hover == Some(i) {
                c.outline(r, 3, INK);
            }
            c.text(f, r.x + 8, r.y + 8, &format!("box {}", i + 1), INK);
        }
        let below = self.boxes()[5].y + 72 + 16 + dy;
        c.text(f, 16, below, &format!("typed: {}", self.typed), INK);
        c.text(
            f,
            16,
            below + f.height as i32,
            if self.focused { "keyboard: page" } else { "keyboard: elsewhere" },
            INK,
        );
        // A tall page, so there is something to scroll.
        for i in 0..20 {
            let y = below + (3 + i) * f.height as i32;
            c.text(f, 16, y, &format!("line {:02} of the test page", i + 1), INK);
        }
        for &(x, y) in &self.marks {
            c.fill(Rect::new(x - 3, y - 3 + dy, 7, 7), INK);
        }
    }

    fn page_height(&self) -> i32 {
        let f = self.font();
        self.boxes()[5].y + 72 + 16 + 23 * f.height as i32
    }

    fn box_at(&self, x: i32, y: i32) -> Option<usize> {
        let y = y + self.scroll;
        self.boxes().iter().position(|r| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h)
    }
}

impl WebEngine for TestEngine {
    fn name(&self) -> &'static str {
        "test"
    }

    fn resize(&mut self, width: u32, height: u32) {
        (self.width, self.height) = (width.max(1), height.max(1));
        self.dirty = true;
    }

    fn load(&mut self, url: &str) {
        self.start_load(url.to_string());
    }

    fn reload(&mut self) {
        if let Some(url) = self.url().map(str::to_string) {
            self.history.truncate(self.at);
            self.start_load(url);
        }
    }

    fn back(&mut self) {
        if self.at > 0 {
            self.at -= 1;
            self.notices.push(Notice::Loading(true));
            self.arrive();
        }
    }

    fn forward(&mut self) {
        if self.at + 1 < self.history.len() {
            self.at += 1;
            self.notices.push(Notice::Loading(true));
            self.arrive();
        }
    }

    fn set_focused(&mut self, focused: bool) {
        if self.focused != focused {
            self.focused = focused;
            self.dirty = true;
        }
    }

    fn extract(&mut self) {
        let n = match self.url().map(str::to_string) {
            Some(url) if self.pending.is_none() => {
                let boxes: Vec<String> = (1..=6).map(|i| format!("box {i}")).collect();
                Notice::Extract(Ok(Page {
                    title: Self::title_of(&url),
                    text: format!("{}\n{}\ntyped: {}", Self::title_of(&url), boxes.join(" "), self.typed),
                    links: vec![("next".into(), format!("{url}#next"))],
                    url,
                }))
            }
            _ => Notice::Extract(Err("no page".into())),
        };
        self.notices.push(n);
    }

    fn input(&mut self, input: Input) {
        if let Input::Key { mods: m, .. } = input {
            self.modifiers = m;
        }
        match input {
            Input::Key { code, ch, mods: m, pressed: true, .. } if m & (mods::CTRL | mods::ALT | mods::META) == 0 => {
                if code == BACKSPACE {
                    self.typed.pop();
                } else if let Some(ch) = ch.filter(|c| !c.is_control()) {
                    if self.typed.chars().count() < MAX_TYPED {
                        self.typed.push(ch);
                    }
                } else {
                    return;
                }
                self.dirty = true;
            }
            Input::Move { x, y } => {
                let hover = self.box_at(x, y);
                if hover != self.hover {
                    self.hover = hover;
                    self.dirty = true;
                    self.notices.push(Notice::Status(hover.map(|i| format!("box {}", i + 1))));
                }
            }
            Input::Button { x, y, button: Button::Left, pressed: true } => {
                if self.marks.len() == MAX_MARKS {
                    self.marks.remove(0);
                }
                self.marks.push((x, y + self.scroll));
                self.dirty = true;
                let ctrl = self.modifiers & mods::CTRL != 0;
                match (self.box_at(x, y), self.url().map(str::to_string)) {
                    // Box 3 opens a window; so does a Ctrl+click on any box.
                    (Some(i), Some(url)) if i == 2 || ctrl => {
                        let mut e = TestEngine::new();
                        e.start_load(format!("{url}#opened"));
                        self.opened = Some(Box::new(e));
                        self.notices.push(Notice::NewWindow);
                    }
                    (Some(5), Some(_)) => self.notices.push(Notice::Closed),
                    _ => {}
                }
            }
            Input::Scroll { delta, .. } => {
                let max = (self.page_height() - self.height as i32).max(0);
                let to = (self.scroll - i32::from(delta) * SCROLL_STEP).clamp(0, max);
                if to != self.scroll {
                    self.scroll = to;
                    self.dirty = true;
                }
            }
            Input::Leave if self.hover.take().is_some() => {
                self.dirty = true;
                self.notices.push(Notice::Status(None));
            }
            _ => {}
        }
    }

    fn pump(&mut self) -> Vec<Notice> {
        if let Some(url) = self.pending.take() {
            self.history.truncate(self.at + usize::from(!self.history.is_empty()));
            self.history.push(url);
            self.at = self.history.len() - 1;
            self.arrive();
        }
        if self.dirty {
            self.notices.push(Notice::Frame);
        }
        std::mem::take(&mut self.notices)
    }

    fn take_frame(&mut self, out: &mut Image) -> bool {
        if !self.dirty || out.width() != self.width || out.height() != self.height {
            return false;
        }
        self.paint(out);
        self.dirty = false;
        true
    }

    fn busy(&self) -> bool {
        self.pending.is_some()
    }

    fn take_new_window(&mut self) -> Option<Box<dyn WebEngine>> {
        self.opened.take().map(|e| e as Box<dyn WebEngine>)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded(url: &str) -> (TestEngine, Image) {
        let mut e = TestEngine::new();
        e.resize(640, 400);
        e.load(url);
        assert!(e.busy());
        let n = e.pump();
        assert_eq!(n.first(), Some(&Notice::Loading(true)));
        assert!(n.contains(&Notice::Url(url.into())));
        assert!(n.contains(&Notice::Loading(false)));
        assert_eq!(n.last(), Some(&Notice::Frame));
        let mut img = Image::new(640, 400, 0);
        assert!(e.take_frame(&mut img));
        assert!(!e.take_frame(&mut img), "one frame per change");
        (e, img)
    }

    #[test]
    fn same_url_same_pixels() {
        let (_, a) = loaded("sovereign:test");
        let (_, b) = loaded("sovereign:test");
        assert_eq!(a.pixels(), b.pixels());
        let (_, c) = loaded("sovereign:other");
        assert_ne!(a.pixels(), c.pixels());
    }

    #[test]
    fn input_changes_the_page() {
        let (mut e, before) = loaded("sovereign:test");
        let key = |ch| Input::Key { code: 30, ch: Some(ch), mods: 0, pressed: true, repeat: false };
        e.input(key('a'));
        e.input(Input::Button { x: 100, y: 200, button: Button::Left, pressed: true });
        assert_eq!(e.pump(), [Notice::Frame]);
        let mut after = Image::new(640, 400, 0);
        assert!(e.take_frame(&mut after));
        assert_ne!(before.pixels(), after.pixels());
        assert_eq!(e.typed, "a");
        e.input(Input::Scroll { x: 0, y: 0, delta: -2 });
        assert_eq!(e.scroll, 2 * SCROLL_STEP);
        e.input(Input::Scroll { x: 0, y: 0, delta: 100 });
        assert_eq!(e.scroll, 0);
        let b = e.boxes()[1];
        e.input(Input::Move { x: b.x + 1, y: b.y + 1 });
        assert_eq!(e.pump().first(), Some(&Notice::Status(Some("box 2".into()))));
        // Box 3 opens a window, box 6 closes this one.
        let b = e.boxes()[2];
        e.input(Input::Button { x: b.x + 1, y: b.y + 1, button: Button::Left, pressed: true });
        assert!(e.pump().contains(&Notice::NewWindow));
        let mut w = e.take_new_window().expect("the new window");
        assert!(e.take_new_window().is_none());
        w.resize(64, 64);
        assert!(w.pump().contains(&Notice::Url("sovereign:test#opened".into())));
        let b = e.boxes()[5];
        e.input(Input::Button { x: b.x + 1, y: b.y + 1, button: Button::Left, pressed: true });
        assert!(e.pump().contains(&Notice::Closed));
    }

    #[test]
    fn history() {
        let (mut e, _) = loaded("sovereign:a");
        e.load("sovereign:b");
        let n = e.pump();
        assert!(n.contains(&Notice::History { back: true, forward: false }));
        e.back();
        let n = e.pump();
        assert!(n.contains(&Notice::Url("sovereign:a".into())));
        assert!(n.contains(&Notice::History { back: false, forward: true }));
        e.load("sovereign:c");
        let n = e.pump();
        assert!(n.contains(&Notice::History { back: true, forward: false }), "{n:?}");
        assert_eq!(e.history, ["sovereign:a", "sovereign:c"]);
        e.reload();
        e.pump();
        assert_eq!(e.history, ["sovereign:a", "sovereign:c"]);
    }
}
