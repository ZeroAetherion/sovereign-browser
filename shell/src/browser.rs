// Copyright (c) 2026 Bobby "Zero" Spicer
// SPDX-License-Identifier: MPL-2.0

//! The browser window: a row of tabs across the top (each with its close
//! button `×`, then `+`), a toolbar (back, forward, reload, the address
//! pill, a loading mark) and the page area, shown whole or split into two
//! or three columns (panes), as one `sovereign-wire` v3 window. Ctrl+B
//! moves the tabs to a vertical strip on the left instead, and back. The
//! chrome is dark in layers, as Edge's: the tab strip darkest, the toolbar
//! and the tab it shows lifted above it, the address in a rounded pill;
//! icons and rounded edges are anti-aliased ([`crate::chrome`]).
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
//! Ctrl+T opens a tab, Ctrl+W closes the focused one, Ctrl+Tab /
//! Ctrl+Shift+Tab show the next / previous tab in the focused pane,
//! Ctrl+Shift+1/2/3 show one, two or three panes, F6 moves to the next
//! pane, Ctrl+B switches between the top tab row and the vertical strip;
//! everything else goes to whichever has the keyboard. A click on a tab
//! shows it, a click on its `×` (or a middle click on the tab) closes it,
//! `+` opens one. As in Edge and Chrome, closing the last tab (Ctrl+W, its
//! `×`, or the page's own `window.close()`) closes the window.
//!
//! **New windows.** A page's request for a new window (`target="_blank"`,
//! `window.open`, a sign-in popup) opens a tab right after its opener,
//! shown in the focused pane; its engine comes from the opener's
//! ([`WebEngine::take_new_window`]), so the page keeps `window.opener`.
//! The engine allows one only within a few seconds of a click or key in
//! that tab (popups nobody asked for are blocked and logged).
//!
//! **Resizing.** The window is resizable (maximize, the frame's edges and
//! corners in the compositor): a `Configure` is answered with a window of
//! that size at once, the old page pixels kept where they fit, and only
//! the latest size of a burst reaches the shown tabs' engines (hidden tabs
//! take their pane's size when shown).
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
//! **The address bar.** Taking the keyboard (a click on it, Ctrl+L, a new
//! tab) selects the whole address, so one keystroke replaces it; with the
//! keyboard there, a click places the caret, a double click selects a word
//! and a triple click everything; Ctrl+A selects all, Shift with the arrow
//! keys, Home and End extends a selection, and typing, Backspace, Delete or
//! a paste replace it.
//!
//! **Clipboard.** In the address bar Ctrl+C copies the selection (the
//! whole address when nothing is selected), Ctrl+X cuts it and Ctrl+V (or
//! Shift+Insert) pastes, through the compositor's clipboard
//! (`sovereign-wire` v4).
//!
//! **Page console.** A page's console lines are logged without the query
//! or fragment of any address in them (cut before the length cap, so the
//! message survives).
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
use crate::chrome;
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
/// The vertical tab strip's width in characters.
const STRIP_COLS: i32 = 22;
/// The widest a tab of the top row gets, in characters.
const TAB_COLS: i32 = 26;
/// Most `blocked` lines logged per page load.
const MAX_BLOCK_LOG: u32 = 20;

/// The toolbar and the focused tab (Edge-style layered charcoal: the
/// tab strip darkest, the toolbar and the tab it shows lifted above it).
pub const BAR: Color = rgb(0x2c, 0x2c, 0x2f);
/// The focused tab's edge, a shade lighter than the toolbar.
pub const TAB_EDGE: Color = rgb(0x3e, 0x3e, 0x43);
/// A tab shown in another pane.
pub const TAB_PANE: Color = rgb(0x25, 0x25, 0x28);
/// Toolbar text and icons; the focused tab's title.
pub const BAR_INK: Color = rgb(0xec, 0xec, 0xee);
/// Other tabs' titles.
pub const TAB_INK: Color = rgb(0xb4, 0xb4, 0xba);
/// A button that cannot be used, a sleeping tab.
pub const BAR_DIM: Color = rgb(0x6a, 0x6a, 0x71);
/// The address pill.
pub const FIELD: Color = rgb(0x1f, 0x1f, 0x22);
/// The address pill's edge.
pub const FIELD_EDGE: Color = rgb(0x3a, 0x3a, 0x3f);
/// The address pill with the keyboard.
pub const FIELD_ACTIVE: Color = rgb(0x1a, 0x1a, 0x1c);
/// The focus ring, caret and loading mark.
pub const ACCENT: Color = rgb(0x60, 0xcd, 0xff);
/// Selected text in the address bar.
pub const SELECTION: Color = rgb(0x1d, 0x5c, 0x8f);
/// An error in the address bar.
pub const ERROR: Color = rgb(0xff, 0x7b, 0x86);
/// The page area before the first frame.
pub const BLANK: Color = rgb(0xff, 0xff, 0xff);
/// The tab strip and the lines between panes.
pub const STRIP: Color = rgb(0x1c, 0x1c, 0x1e);
/// The thin line between two tabs in the background.
pub const SEPARATOR: Color = rgb(0x3a, 0x3a, 0x3e);
/// A hovered close button's disc.
pub const CLOSE_HOVER: Color = rgb(0x45, 0x45, 0x4a);
/// Two clicks within this many ms on the same spot are a double click.
const DOUBLE_CLICK_MS: u64 = 500;

/// Linux key codes the browser uses itself.
mod keys {
    pub const ESC: u16 = 1;
    pub const K1: u16 = 2;
    pub const K2: u16 = 3;
    pub const K3: u16 = 4;
    pub const BACKSPACE: u16 = 14;
    pub const TAB: u16 = 15;
    pub const W: u16 = 17;
    pub const A: u16 = 30;
    pub const X: u16 = 45;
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

    /// The `mods` bit modifier key `code` holds (0: not a modifier).
    pub fn modifier(code: u16) -> u8 {
        use sovereign_wire::mods;
        match code {
            29 | 97 => mods::CTRL,
            42 | 54 => mods::SHIFT,
            56 | 100 => mods::ALT,
            125 | 126 => mods::META,
            _ => 0,
        }
    }
}

/// Toolbar buttons (the vertical tab strip has Ctrl+B, not a button).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    Back,
    Forward,
    Reload,
}

const TOOLS: [Tool; 3] = [Tool::Back, Tool::Forward, Tool::Reload];

/// Sizes from the screen's font.
#[derive(Clone, Copy, Debug)]
struct Metrics {
    font: &'static Font,
    /// Toolbar height.
    bar: i32,
    pad: i32,
}

impl Metrics {
    fn new(screen_height: u32) -> Self {
        let font = Font::for_screen(screen_height);
        let pad = (font.width as i32 / 2).max(4);
        let bar = font.height as i32 + 2 * pad + 4;
        Self { font, bar, pad }
    }

    /// Toolbar button `i`, the toolbar's top at `y0`.
    fn button(&self, y0: i32, i: i32) -> Rect {
        let side = self.bar - 2 * self.pad + 4;
        Rect::new(self.pad + i * (side + self.pad / 2), y0 + (self.bar - side) / 2, side, side)
    }

    fn field(&self, y0: i32, width: u32) -> Rect {
        let x = self.button(y0, TOOLS.len() as i32).x + self.pad / 2;
        let h = self.bar - 2 * self.pad + 4;
        Rect::new(x, y0 + (self.bar - h) / 2, (width as i32 - x - self.bar).max(16), h)
    }

    fn mark(&self, y0: i32, width: u32) -> Rect {
        let s = self.font.height as i32 / 2;
        Rect::new(width as i32 - self.bar / 2 - s / 2, y0 + (self.bar - s) / 2, s, s)
    }

    fn strip_width(&self) -> i32 {
        STRIP_COLS * self.font.width as i32 + 2 * self.pad
    }

    fn row(&self) -> i32 {
        self.font.height as i32 + self.pad
    }

    /// The top tab row's height.
    fn tabs_h(&self) -> i32 {
        self.font.height as i32 + 2 * self.pad
    }

    /// The close button's side.
    fn close_side(&self) -> i32 {
        self.font.height as i32
    }
}

/// What a point of the tab row or strip is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TabHit {
    /// A tab.
    Tab(usize),
    /// A tab's close button.
    Close(usize),
    /// The new-tab button.
    New,
}

/// `old`'s pixels in a `w` x `h` image (what does not fit dropped, the
/// rest blank): the frame shown at a new size until the engine paints it.
/// A tab's address for the log, without its query: a page that has not
/// loaded anything yet (a new window before its first navigation) is
/// `about:blank`.
fn logged_url(url: &str, share: &str) -> String {
    if url.is_empty() { "about:blank".into() } else { logged(&address::display(url, share)) }
}

fn regrow(old: &Image, w: u32, h: u32) -> Image {
    let mut img = Image::new(w, h, BLANK);
    let cw = old.width().min(w) as usize;
    for y in 0..old.height().min(h) {
        img.row_mut(y)[..cw].copy_from_slice(&old.row(y)[..cw]);
    }
    img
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
    /// The keys its engine was told are down: their releases, and only
    /// theirs, reach it, and it is told they are up when it loses the
    /// keyboard ([`Browser::focus_engines`]). A Servo document keeps the
    /// modifiers of the last key event it saw: a Ctrl it never saw
    /// released would make every later click a Ctrl+click (a new window).
    held: Vec<u16>,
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
    /// The other end of the address bar's selection (a char index; the
    /// selection runs between it and the caret).
    anchor: Option<usize>,
    /// The first character the address bar shows.
    bar_first: usize,
    /// The last press on the address bar: when, at which character, and
    /// how many presses in a row (double and triple clicks).
    last_click: Option<(u64, usize, u8)>,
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
    /// The tabs are a vertical strip on the left (Ctrl+B), not the top row.
    vertical: bool,
    /// A tab-row press waiting for its release (a close button, `+`).
    pressed_tab: Option<TabHit>,
    /// The close button under the pointer.
    hover_close: Option<usize>,
    /// The newest size the compositor configured, not applied yet.
    configured: Option<(u32, u32)>,
    /// The focused pane's area as last logged.
    logged_area: Option<Rect>,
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
            anchor: None,
            bar_first: 0,
            last_click: None,
            error: None,
            shown_title: TITLE.into(),
            pressed: None,
            page_drag: None,
            hover: None,
            start: Some(start.to_string()),
            tabs: Vec::new(),
            panes: Vec::new(),
            focused: 0,
            vertical: false,
            pressed_tab: None,
            hover_close: None,
            configured: None,
            logged_area: None,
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

    /// Whether the tabs are the vertical strip (else the top row).
    pub const fn vertical_tabs(&self) -> bool {
        self.vertical
    }

    /// The top tab row (empty with the vertical strip).
    fn tabs_rect(&self) -> Rect {
        match self.m {
            Some(m) if !self.vertical => Rect::new(0, 0, self.size.0 as i32, m.tabs_h()),
            _ => Rect::new(0, 0, self.size.0 as i32, 0),
        }
    }

    /// The toolbar's top.
    fn bar_y(&self) -> i32 {
        self.tabs_rect().h
    }

    fn strip_rect(&self) -> Rect {
        let Some(m) = self.m else { return Rect::new(0, 0, 0, 0) };
        let top = self.bar_y() + m.bar;
        if !self.vertical {
            return Rect::new(0, top, 0, (self.size.1 as i32 - top).max(1));
        }
        let w = m.strip_width().min(self.size.0 as i32 / 3);
        Rect::new(0, top, w, (self.size.1 as i32 - top).max(1))
    }

    fn content_rect(&self) -> Rect {
        let top = self.bar_y() + self.m.map_or(0, |m| m.bar);
        let x = self.strip_rect().w;
        Rect::new(x, top, (self.size.0 as i32 - x).max(1), (self.size.1 as i32 - top).max(1))
    }

    /// The top row's tabs (each with its close button) and `+`.
    fn top_tabs(&self) -> (Vec<(Rect, Rect)>, Rect) {
        let Some(m) = self.m else { return (Vec::new(), Rect::new(0, 0, 0, 0)) };
        let row = self.tabs_rect();
        let (fw, side) = (m.font.width as i32, m.close_side());
        let top = row.y + m.pad / 2;
        let h = row.h - m.pad / 2;
        let plus_w = h;
        let n = self.tabs.len().max(1) as i32;
        let avail = (row.w - 2 * m.pad - plus_w).max(n);
        let each = (avail / n).min(TAB_COLS * fw).max(1);
        let tabs = (0..self.tabs.len() as i32)
            .map(|i| {
                let t = Rect::new(m.pad + i * each, top, (each - 2).max(1), h);
                let c = Rect::new(t.right() - m.pad / 2 - side, t.y + (t.h - side) / 2, side, side);
                (t, c)
            })
            .collect();
        (tabs, Rect::new(m.pad + n * each, top, plus_w, h))
    }

    /// The vertical strip's rows (each with its close button) and `+`.
    fn strip_rows(&self) -> (Vec<(Rect, Rect)>, Rect) {
        let Some(m) = self.m else { return (Vec::new(), Rect::new(0, 0, 0, 0)) };
        let s = self.strip_rect();
        let side = m.close_side();
        let row = |i: i32| Rect::new(s.x + 2, s.y + m.pad / 2 + i * m.row(), s.w - 4, m.row());
        let rows = (0..self.tabs.len() as i32)
            .map(|i| {
                let r = row(i);
                (r, Rect::new(r.right() - m.pad / 2 - side, r.y + (r.h - side) / 2, side, side))
            })
            .collect();
        (rows, row(self.tabs.len() as i32))
    }

    /// The tab-row or strip element at `x`, `y`.
    fn tab_hit(&self, x: i32, y: i32) -> Option<TabHit> {
        let area = if self.vertical { self.strip_rect() } else { self.tabs_rect() };
        if !area.contains(x, y) {
            return None;
        }
        let (tabs, plus) = if self.vertical { self.strip_rows() } else { self.top_tabs() };
        if plus.contains(x, y) {
            return Some(TabHit::New);
        }
        tabs.iter().enumerate().find_map(|(i, (t, c))| {
            if c.contains(x, y) { Some(TabHit::Close(i)) } else { t.contains(x, y).then_some(TabHit::Tab(i)) }
        })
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

    /// Window coordinates of point `x`, `y` of the focused pane's page.
    pub fn page_point(&self, x: i32, y: i32) -> Option<(i32, i32)> {
        let r = self.pane_rect(self.focused);
        (!self.panes.is_empty() && x >= 0 && y >= 0 && x < r.w && y < r.h).then_some((r.x + x, r.y + y))
    }

    /// Window coordinates of the middle of tab `i`'s close button.
    pub fn close_button(&self, i: usize) -> Option<(i32, i32)> {
        let (tabs, _) = if self.vertical { self.strip_rows() } else { self.top_tabs() };
        tabs.get(i).map(|(_, c)| (c.x + c.w / 2, c.y + c.h / 2))
    }

    /// Requests to send, in order (`sovereign_client::Connection::send`).
    pub fn take_requests(&mut self) -> Vec<Request> {
        // Only the newest of a burst of `Configure`s is taken (each one the
        // compositor sent may be answered; a later answer retires the
        // earlier sizes).
        if let Some((w, h)) = self.configured.take()
            && (w, h) != self.size
            && !self.closed
        {
            self.resize(w, h);
            self.log.push(format!("resized to {w}x{h}"));
        }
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
                    // Applied when the requests go out: a burst (a drag of
                    // the frame) resizes the engines once.
                    self.configured = Some((width, height));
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
            let what = logged_url(&t.url, &self.share);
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
            held: Vec::new(),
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
                // The old frame stays, where it fits, until the engine
                // paints the new size.
                t.page = regrow(&t.page, r.w as u32, r.h as u32);
                if let Some(e) = t.engine.as_mut() {
                    e.resize(r.w as u32, r.h as u32);
                }
            }
        }
        if !self.panes.is_empty() {
            // Where the page is in the window: page coordinates plus this
            // are window coordinates (on the console, for click offsets).
            let r = self.pane_rect(self.focused.min(self.panes.len() - 1));
            if self.logged_area != Some(r) {
                self.logged_area = Some(r);
                self.log.push(format!("page area {},{} {}x{}", r.x, r.y, r.w, r.h));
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
            let Some(e) = t.engine.as_mut() else {
                t.held.clear();
                continue;
            };
            let has = page && Some(i) == focused;
            if !has {
                // Every key it saw go down goes up, with no modifiers left.
                for code in t.held.drain(..) {
                    e.input(Input::Key { code, ch: None, mods: 0, pressed: false, repeat: false });
                }
            }
            e.set_focused(has);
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

    /// A new window tab `opener` opened: a tab right after it, shown in the
    /// focused pane, with `engine` (already loading the page).
    fn adopt(&mut self, opener: usize, mut engine: Box<dyn WebEngine>) {
        if self.tabs.len() >= MAX_TABS {
            self.log.push(format!("refused a new window from tab {}: at most {MAX_TABS} tabs", opener + 1));
            return;
        }
        engine.set_visible(false);
        let i = opener + 1;
        let uid = self.next_uid;
        self.next_uid += 1;
        self.tabs.insert(
            i,
            Tab {
                uid,
                held: Vec::new(),
                engine: Some(engine),
                url: String::new(),
                title: None,
                loading: true,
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
            },
        );
        for p in &mut self.panes {
            if *p >= i {
                *p += 1;
            }
        }
        self.log.push(format!("tab {} opened by tab {}", i + 1, opener + 1));
        self.show_tab(i);
        self.set_focus(Focus::Page);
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

    /// Close the window as its close button would (the last tab closed).
    fn close_window(&mut self, why: &str) {
        if self.closed {
            return;
        }
        self.log.push(format!("closing the window: {why}"));
        // Nothing more to draw: the window goes.
        self.out.retain(|r| !matches!(r, Request::Attach { .. } | Request::Commit { .. }));
        self.out.push(Request::Destroy { id: WINDOW });
        self.damage = None;
        self.configured = None;
        let uids: Vec<u64> = self.tabs.iter().map(|t| t.uid).collect();
        for uid in uids {
            self.finish_opens(uid, bridge::EIO, "the window was closed".into());
            self.fail_reads(uid, "the window was closed");
        }
        self.closed = true;
        self.image = None;
        self.tabs.clear();
        self.panes.clear();
    }

    /// Close tab `i`; the last one closes the window (as in Edge and
    /// Chrome).
    fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        if self.tabs.len() == 1 {
            self.close_window("the last tab was closed");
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
            // As in Edge and Chrome: the tab to its right, else to its
            // left, else the one shown last.
            let free = |x: &usize| !shown_elsewhere.contains(x) && !panes.contains(x);
            let mut rest: Vec<usize> = (0..self.tabs.len()).filter(free).collect();
            rest.sort_by_key(|&x| std::cmp::Reverse(self.tabs[x].used));
            let pick = [i, i.wrapping_sub(1)].into_iter().find(|x| *x < self.tabs.len() && free(x));
            if let Some(x) = pick.or(rest.first().copied()) {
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
            self.anchor = None;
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

    /// Copy the address bar's selection (all of it when nothing is
    /// selected) to the compositor's clipboard.
    fn copy_address(&mut self) {
        let text = match self.selection() {
            Some((a, b)) => self.text.chars().skip(a).take(b - a).collect(),
            None => self.text.clone(),
        };
        match clipboard_chunks(WINDOW, &text) {
            Some(reqs) => {
                self.log.push(format!("copied {} bytes", text.len()));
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
        self.delete_selection();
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
            self.select_all();
        } else {
            self.anchor = None;
        }
    }

    /// The selected characters of the address bar, `(start, end)`, if any.
    fn selection(&self) -> Option<(usize, usize)> {
        let a = self.anchor?;
        (a != self.caret).then(|| (a.min(self.caret), a.max(self.caret)))
    }

    /// Select the whole address (the caret at its end).
    fn select_all(&mut self) {
        self.caret = self.text.chars().count();
        self.anchor = Some(0);
    }

    /// Delete the selected characters (the caret where they were).
    /// Whether anything was selected.
    fn delete_selection(&mut self) -> bool {
        let sel = self.selection();
        self.anchor = None;
        let Some((a, b)) = sel else { return false };
        let at = |s: &str, i: usize| s.char_indices().nth(i).map_or(s.len(), |(b, _)| b);
        let (x, y) = (at(&self.text, a), at(&self.text, b));
        self.text.replace_range(x..y, "");
        self.caret = a;
        true
    }

    /// Select the word around character `i` (letters, digits, `-` and
    /// `_`; anything else alone).
    fn select_word(&mut self, i: usize) {
        let chars: Vec<char> = self.text.chars().collect();
        if chars.is_empty() {
            return;
        }
        let i = i.min(chars.len() - 1);
        let word = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
        let (mut a, mut b) = (i, i + 1);
        if word(chars[i]) {
            while a > 0 && word(chars[a - 1]) {
                a -= 1;
            }
            while b < chars.len() && word(chars[b]) {
                b += 1;
            }
        }
        self.anchor = Some(a);
        self.caret = b;
    }

    /// A press on the address bar at `x`: on an address bar without the
    /// keyboard it takes the keyboard and selects the whole address; with
    /// it, it places the caret, a double click selects the word and a
    /// triple click the whole address.
    fn press_field(&mut self, x: i32) {
        let Some(m) = self.m else { return };
        let field = m.field(self.bar_y(), self.size.0);
        let fw = m.font.width as i32;
        let len = self.text.chars().count();
        let i = (self.bar_first + ((x - field.x - field.h / 2 + fw / 2).max(0) / fw) as usize).min(len);
        let n = match self.last_click {
            Some((t, at, n)) if self.now.saturating_sub(t) <= DOUBLE_CLICK_MS && at.abs_diff(i) <= 1 => n % 3 + 1,
            _ => 1,
        };
        self.last_click = Some((self.now, i, n));
        if self.focus != Focus::Address {
            self.set_focus(Focus::Address);
        } else {
            match n {
                1 => {
                    self.caret = i;
                    self.anchor = None;
                }
                2 => self.select_word(i),
                _ => self.select_all(),
            }
        }
        self.paint_bar();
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
                keys::B if ctrl => return self.toggle_vertical(),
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
            let Some(t) = self.focused_tab().map(|i| &mut self.tabs[i]) else { return };
            let Some(e) = t.engine.as_mut() else { return };
            let mods = if down {
                if !t.held.contains(&code) {
                    t.held.push(code);
                }
                m
            } else if let Some(k) = t.held.iter().position(|&c| c == code) {
                t.held.remove(k);
                // A modifier's own release leaves it up.
                m & !keys::modifier(code)
            } else {
                // The release of a key the page never saw go down (a
                // shortcut's, or one pressed before the page had the
                // keyboard).
                return;
            };
            e.input(Input::Key { code, ch, mods, pressed: down, repeat: state == KeyState::Repeated });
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
                keys::X if ctrl && !alt => {
                    if self.selection().is_some() {
                        self.copy_address();
                        self.delete_selection();
                        self.error = None;
                        self.paint_bar();
                    }
                    return;
                }
                keys::V if ctrl && !alt => return self.ask_paste(),
                keys::INSERT if shift && !ctrl && !alt => return self.ask_paste(),
                keys::A if ctrl && !alt => {
                    self.select_all();
                    return self.paint_bar();
                }
                _ => {}
            }
        }
        // Moving the caret: Shift extends the selection; without it a
        // selection collapses (Left and Right to its start and end).
        let moved = match code {
            keys::LEFT => Some(match self.selection() {
                Some((a, _)) if !shift => a,
                _ => self.caret.saturating_sub(1),
            }),
            keys::RIGHT => Some(match self.selection() {
                Some((_, b)) if !shift => b,
                _ => (self.caret + 1).min(len),
            }),
            keys::HOME => Some(0),
            keys::END => Some(len),
            _ => None,
        };
        if let Some(to) = moved {
            if shift {
                self.anchor.get_or_insert(self.caret);
            } else {
                self.anchor = None;
            }
            self.caret = to;
            return self.paint_bar();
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
            // With a selection, Backspace and Delete remove it, and a typed
            // character replaces it.
            keys::BACKSPACE | keys::DELETE if self.delete_selection() => {}
            keys::BACKSPACE if self.caret > 0 => {
                let (a, b) = (at(&self.text, self.caret - 1), at(&self.text, self.caret));
                self.text.replace_range(a..b, "");
                self.caret -= 1;
            }
            keys::DELETE if self.caret < len => {
                let (a, b) = (at(&self.text, self.caret), at(&self.text, self.caret + 1));
                self.text.replace_range(a..b, "");
            }
            _ => match ch.filter(|c| !c.is_control() && !ctrl && !alt) {
                Some(c) if len < 2048 || self.selection().is_some() => {
                    self.delete_selection();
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

    /// Switch between the top tab row and the vertical strip.
    fn toggle_vertical(&mut self) {
        self.vertical = !self.vertical;
        self.hover_close = None;
        self.log.push(if self.vertical { "tabs: vertical strip".into() } else { "tabs: top row".into() });
        self.layout();
    }

    fn motion(&mut self, x: i32, y: i32) {
        let close = match self.tab_hit(x, y) {
            Some(TabHit::Close(i)) if self.page_drag.is_none() => Some(i),
            _ => None,
        };
        if close != self.hover_close {
            self.hover_close = close;
            self.paint_tabs();
        }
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
        let y0 = self.bar_y();
        TOOLS.into_iter().enumerate().find_map(|(i, t)| m.button(y0, i as i32).contains(x, y).then_some(t))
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
        let hit = self.tab_hit(x, y);
        if !pressed && let Some(was) = self.pressed_tab.take() {
            // A close button or `+` acts when released over itself.
            if hit == Some(was) && b == Button::Left {
                match was {
                    TabHit::Close(i) => self.close_tab(i),
                    TabHit::New => {
                        if self.new_tab(address::START).is_some() {
                            self.set_focus(Focus::Address);
                            self.paint_bar();
                        }
                    }
                    TabHit::Tab(_) => {}
                }
            }
            return;
        }
        if let Some(hit) = hit {
            if !pressed {
                return;
            }
            match (hit, b) {
                (TabHit::Tab(i), Button::Left) => self.show_tab(i),
                (TabHit::Tab(i) | TabHit::Close(i), Button::Middle) => self.close_tab(i),
                (TabHit::Close(_) | TabHit::New, Button::Left) => self.pressed_tab = Some(hit),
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
            if tool.is_none() && self.m.is_some_and(|m| m.field(self.bar_y(), self.size.0).contains(x, y)) {
                self.press_field(x);
            }
            return;
        }
        if tool.is_some() && tool == self.pressed.take() {
            let i = self.focused_tab();
            let (back, forward) = i.map_or((false, false), |i| (self.tabs[i].back, self.tabs[i].forward));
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
        // By uid: a notice may open a tab (a new window) or close one.
        let uids: Vec<u64> = self.tabs.iter().map(|t| t.uid).collect();
        for uid in uids {
            let Some(i) = self.tabs.iter().position(|t| t.uid == uid) else { continue };
            let notices = match self.tabs[i].engine.as_mut() {
                Some(e) => e.pump(),
                None => continue,
            };
            for n in notices {
                let Some(i) = self.tabs.iter().position(|t| t.uid == uid) else { break };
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
                self.paint_tabs();
            }
            Notice::Title(t) => {
                self.tabs[i].title = t.filter(|t| !t.trim().is_empty());
                if focused {
                    self.sync_bar();
                }
                self.paint_tabs();
            }
            Notice::Loading(on) => {
                let t = &mut self.tabs[i];
                t.loading = on;
                if on {
                    t.blocked = 0;
                    t.text = None;
                } else {
                    let what = logged_url(&t.url, &self.share);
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
            Notice::Console(line) => {
                let line = without_queries(&line);
                self.log.push(format!("console: {}", line.chars().take(300).collect::<String>()));
            }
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
                    self.paint_tabs();
                }
            }
            Notice::Captured(url) => {
                if self.capture(i, &url) {
                    self.load(i, SIGNIN);
                }
            }
            Notice::NewWindow => {
                let engine = self.tabs[i].engine.as_mut().and_then(|e| e.take_new_window());
                if let Some(e) = engine {
                    self.adopt(i, e);
                }
            }
            Notice::PopupBlocked => {
                self.log.push(format!("blocked a popup in tab {}: no click or key in the tab just before", i + 1));
            }
            Notice::Closed => {
                self.log.push(format!("tab {} closed by its page", i + 1));
                self.close_tab(i);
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
        self.paint_tabs();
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

    /// The tab labels: the title, else the address.
    fn tab_label(&self, i: usize) -> String {
        let t = &self.tabs[i];
        match t.shown_title() {
            n if n.is_empty() => address::display(&t.url, &self.share),
            n => n,
        }
    }

    /// The top tab row or the vertical strip, whichever shows.
    fn paint_tabs(&mut self) {
        let Some(m) = self.m else { return };
        let area = if self.vertical { self.strip_rect() } else { self.tabs_rect() };
        if area.w <= 0 || area.h <= 0 {
            return;
        }
        let (rects, plus) = if self.vertical { self.strip_rows() } else { self.top_tabs() };
        let focused = self.focused_tab();
        // Each tab: its label, ink, and background (the focused one lifted
        // to the toolbar's shade, one shown in another pane a little).
        let labels: Vec<(String, Color, Option<Color>)> = (0..self.tabs.len())
            .map(|i| {
                let label = if self.vertical { format!("{} {}", i + 1, self.tab_label(i)) } else { self.tab_label(i) };
                let ink = if self.tabs[i].engine.is_none() {
                    BAR_DIM
                } else if Some(i) == focused {
                    BAR_INK
                } else {
                    TAB_INK
                };
                let bg = if Some(i) == focused {
                    Some(BAR)
                } else if self.panes.contains(&i) {
                    Some(TAB_PANE)
                } else {
                    None
                };
                (label, ink, bg)
            })
            .collect();
        let blocked = focused.map_or(0, |i| self.tabs[i].blocked);
        let hover = self.hover_close;
        let vertical = self.vertical;
        let (Some(img), Some(d)) = (self.image.as_mut(), self.damage.as_mut()) else { return };
        let mut c = img.canvas();
        let mut c = c.clipped(area);
        c.fill(area, STRIP);
        let fw = m.font.width as i32;
        let radius = m.pad.max(6);
        for (i, ((label, ink, bg), (r, x))) in labels.iter().zip(&rects).enumerate() {
            match bg {
                // The focused tab of the top row: rounded at the top, a
                // shade-lighter edge, running into the toolbar below.
                Some(bg) if !vertical && *bg == BAR => {
                    chrome::rounded(&mut c, *r, radius, true, TAB_EDGE);
                    let inner = Rect::new(r.x + 1, r.y + 1, r.w - 2, r.h - 1);
                    chrome::rounded(&mut c, inner, radius - 1, true, BAR);
                }
                Some(bg) => chrome::rounded(&mut c, *r, radius, !vertical, *bg),
                None => {
                    // A thin line between two tabs in the background.
                    let next_plain = labels.get(i + 1).is_some_and(|l| l.2.is_none());
                    if !vertical && next_plain {
                        let lx = r.right() + (rects[i + 1].0.x - r.right()) / 2;
                        c.fill(Rect::new(lx, r.y + r.h / 4, 1, r.h / 2), SEPARATOR);
                    }
                }
            }
            let room = (x.x - r.x - m.pad).max(0);
            let cols = (room / fw).max(0) as usize;
            let text: String = label.chars().take(cols).map(|ch| if m.font.has(ch) { ch } else { '?' }).collect();
            let ty = r.y + (r.h - m.font.height as i32) / 2;
            c.clipped(Rect::new(r.x, r.y, room + m.pad, r.h)).text(m.font, r.x + m.pad, ty, &text, *ink);
            if hover == Some(i) {
                chrome::rounded(&mut c, *x, x.w / 2, false, CLOSE_HOVER);
            }
            let s = x.w / 2;
            let icon = Rect::new(x.x + (x.w - s) / 2, x.y + (x.h - s) / 2, s, s);
            chrome::stroke(&mut c, icon, chrome::CLOSE, 130, if bg.is_some() { BAR_INK } else { TAB_INK });
        }
        let s = (m.font.height as i32 * 3 / 4).min(plus.w).min(plus.h);
        let icon = Rect::new(plus.x + (plus.w - s) / 2, plus.y + (plus.h - s) / 2, s, s);
        chrome::stroke(&mut c, icon, chrome::PLUS, 110, BAR_INK);
        if vertical && blocked > 0 {
            c.text(m.font, area.x + m.pad / 2 + 2, plus.bottom() + m.pad / 2, &format!("{blocked} blocked"), BAR_DIM);
        }
        d.add(area);
    }

    fn paint_bar(&mut self) {
        let Some(m) = self.m else { return };
        let (w, _) = self.size;
        let shown = self.text.clone();
        let t = self.focused_tab().map(|i| &self.tabs[i]);
        let (back, forward, loading) = t.map_or((false, false, false), |t| (t.back, t.forward, t.loading));
        let error = self.error.clone().or_else(|| t.and_then(|t| t.error.clone()));
        let y0 = self.bar_y();
        let field = m.field(y0, w);
        let round = field.h / 2;
        let fw = m.font.width as i32;
        let cols = ((field.w - 2 * round) / fw).max(1) as usize;
        let active = self.focus == Focus::Address;
        // Keep the caret in view.
        let first = if active { self.caret.saturating_sub(cols.saturating_sub(1)) } else { 0 };
        self.bar_first = first;
        let (selection, caret, window_focused) = (self.selection(), self.caret, self.window_focused);
        let (Some(img), Some(d)) = (self.image.as_mut(), self.damage.as_mut()) else { return };
        let mut c = img.canvas();
        let bar = Rect::new(0, y0, w as i32, m.bar);
        c.fill(bar, BAR);
        let tools = [
            (chrome::BACK, back),
            (chrome::FORWARD, forward),
            (if loading { chrome::STOP } else { chrome::RELOAD }, true),
        ];
        for (i, (icon, on)) in tools.into_iter().enumerate() {
            let r = m.button(y0, i as i32);
            let s = r.h * 5 / 8;
            let r = Rect::new(r.x + (r.w - s) / 2, r.y + (r.h - s) / 2, s, s);
            chrome::stroke(&mut c, r, icon, 115, if on { BAR_INK } else { BAR_DIM });
        }
        // The address pill: fully rounded, a thin edge, an accent ring
        // while it has the keyboard.
        let inset = |r: Rect, n: i32| Rect::new(r.x + n, r.y + n, r.w - 2 * n, r.h - 2 * n);
        if active {
            chrome::rounded(&mut c, field, round, false, ACCENT);
            chrome::rounded(&mut c, inset(field, 2), round - 2, false, FIELD_ACTIVE);
        } else {
            chrome::rounded(&mut c, field, round, false, FIELD_EDGE);
            chrome::rounded(&mut c, inset(field, 1), round - 1, false, FIELD);
        }
        let inner = Rect::new(field.x + round, field.y, field.w - 2 * round, field.h);
        let ty = field.y + (field.h - m.font.height as i32) / 2;
        let (text, ink) = match (&error, active) {
            (Some(e), false) => (e.clone(), ERROR),
            _ => (shown, BAR_INK),
        };
        let visible: String =
            text.chars().skip(first).take(cols).map(|c| if m.font.has(c) { c } else { '?' }).collect();
        let selection = if active { selection } else { None };
        {
            let mut t = c.clipped(inner);
            if let Some((a, b)) = selection {
                let (a, b) = (a.max(first), b.min(first + cols));
                if a < b {
                    let x = inner.x + (a - first) as i32 * fw;
                    t.fill(Rect::new(x, ty - 1, (b - a) as i32 * fw, m.font.height as i32 + 2), SELECTION);
                }
            }
            t.text(m.font, inner.x, ty, &visible, ink);
            if active && window_focused && selection.is_none() {
                let x = inner.x + (caret - first) as i32 * fw;
                t.fill(Rect::new(x, ty, 2, m.font.height as i32), ACCENT);
            }
        }
        if loading {
            c.fill_rounded(m.mark(y0, w), m.mark(y0, w).w / 2, ACCENT);
        }
        d.add(bar);
    }
}

/// A page's console line for the log: every `http`/`https` address in it
/// loses its query and fragment (they may hold sign-in state or what was
/// searched), keeping a script position after it (`:LINE:COLUMN`), so the
/// message itself survives the log's length cap.
fn without_queries(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(i) = rest.find("http://").into_iter().chain(rest.find("https://")).min() {
        out.push_str(&rest[..i]);
        let url = &rest[i..];
        let end = url
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '(' | ')'))
            .unwrap_or(url.len());
        let token = &url[..end];
        match token.find(['?', '#']) {
            Some(q) => {
                // A trailing `:LINE` or `:LINE:COLUMN` is the script position.
                let tail = token.rsplitn(3, ':').take(2).collect::<Vec<_>>();
                let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
                let n = tail.iter().take_while(|p| digits(p)).count();
                let pos: usize = tail[..n].iter().map(|p| p.len() + 1).sum();
                let pos = if token.len() - pos > q { &token[token.len() - pos..] } else { "" };
                out.push_str(&token[..q]);
                out.push_str(pos);
            }
            None => out.push_str(token),
        }
        rest = &url[end..];
    }
    out.push_str(rest);
    out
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
        // The page is below the tab row and the toolbar, across the window.
        let img = b.image(WINDOW).expect("image");
        let m = Metrics::new(800);
        let top = (m.tabs_h() + m.bar) as u32;
        assert_eq!(img.pixel(1, 1), Some(STRIP), "the tab row");
        assert_eq!(img.pixel(1, m.tabs_h() as u32 + 1), Some(BAR), "the toolbar");
        assert_eq!(img.pixel(0, top + 1), Some(rgb(0x2b, 0x4c, 0x9c)), "the test page's band");
        let (tabs, plus) = b.top_tabs();
        assert_eq!(tabs.len(), 1);
        assert!(tabs[0].0.contains(tabs[0].1.x, tabs[0].1.y), "the close button is on its tab");
        assert!(plus.x >= tabs[0].0.right());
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
        let (bar, sx) = ((m.tabs_h() + m.bar) as u32, 0);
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
        let r = m.button(m.tabs_h(), 0);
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
        // Ctrl+B: the tabs move to a vertical strip on the left, and back.
        let before = b.content_rect();
        key(&mut b, keys::B, mods::CTRL, Some('b'));
        assert!(b.vertical_tabs());
        assert!(b.content_rect().w < before.w && b.content_rect().y < before.y);
        key(&mut b, keys::B, mods::CTRL, Some('b'));
        assert_eq!(b.content_rect(), before);
    }

    fn click(b: &mut Browser, button: PointerButton, x: i32, y: i32) {
        b.handle(Event::Motion { id: WINDOW, x: x as u32, y: y as u32, buttons: 0 }).expect("move");
        for pressed in [true, false] {
            b.handle(Event::Button { id: WINDOW, x: x as u32, y: y as u32, button, pressed }).expect("click");
        }
    }

    fn mid(r: Rect) -> (i32, i32) {
        (r.x + r.w / 2, r.y + r.h / 2)
    }

    #[test]
    fn tabs_close_with_their_button_and_the_last_closes_the_window() {
        let mut b = opened("sovereign:t1");
        settle(&mut b);
        // `+` opens a tab (on release) with the address bar focused.
        let (_, plus) = b.top_tabs();
        let (x, y) = mid(plus);
        click(&mut b, PointerButton::Left, x, y);
        assert_eq!(b.tabs().len(), 2);
        assert_eq!(b.focus(), Focus::Address);
        type_address(&mut b, "sovereign:t2");
        b.new_tab("sovereign:t3");
        settle(&mut b);
        assert_eq!(b.panes(), (&[2][..], 0));
        // A press on a close button that ends elsewhere closes nothing.
        let (tabs, _) = b.top_tabs();
        let (x, y) = mid(tabs[1].1);
        b.handle(Event::Button { id: WINDOW, x: x as u32, y: y as u32, button: PointerButton::Left, pressed: true })
            .expect("press");
        b.handle(Event::Button { id: WINDOW, x: 5, y: 300, button: PointerButton::Left, pressed: false })
            .expect("release");
        assert_eq!(b.tabs().len(), 3);
        // Its `×` closes tab 2; the shown tab 3 stays shown.
        click(&mut b, PointerButton::Left, x, y);
        assert_eq!(b.tabs().len(), 2);
        assert!(b.take_log().contains(&"tab 2 closed".to_string()));
        assert_eq!(b.address(), "sovereign:t3");
        // Closing the shown tab shows its left neighbour (none to its right).
        key(&mut b, keys::W, mods::CTRL, Some('w'));
        settle(&mut b);
        assert_eq!(b.address(), "sovereign:t1");
        assert!(!b.closed());
        // The last tab: Ctrl+W closes the window (Edge, Chrome).
        b.take_requests();
        key(&mut b, keys::W, mods::CTRL, Some('w'));
        assert!(b.closed());
        assert!(b.take_requests().contains(&Request::Destroy { id: WINDOW }));
        assert!(b.take_log().contains(&"closing the window: the last tab was closed".to_string()));
        // A middle click on a tab closes it too, and its last `×` the window.
        let mut b = opened("sovereign:a");
        b.new_tab("sovereign:b");
        settle(&mut b);
        let (tabs, _) = b.top_tabs();
        let (x, y) = mid(tabs[0].0);
        click(&mut b, PointerButton::Middle, x, y);
        assert_eq!(b.tabs().len(), 1);
        let (tabs, _) = b.top_tabs();
        let (x, y) = mid(tabs[0].1);
        click(&mut b, PointerButton::Left, x, y);
        assert!(b.closed());
    }

    #[test]
    fn the_vertical_strip_has_close_buttons_too() {
        let mut b = opened("sovereign:a");
        b.new_tab("sovereign:b");
        settle(&mut b);
        key(&mut b, keys::B, mods::CTRL, Some('b'));
        settle(&mut b);
        let (rows, plus) = b.strip_rows();
        assert_eq!(b.tab_hit(mid(rows[0].0).0 - rows[0].0.w / 3, mid(rows[0].0).1), Some(TabHit::Tab(0)));
        assert_eq!(b.tab_hit(mid(plus).0, mid(plus).1), Some(TabHit::New));
        let (x, y) = mid(rows[0].1);
        click(&mut b, PointerButton::Left, x, y);
        assert_eq!(b.tabs().len(), 1);
        assert_eq!(b.address(), "sovereign:b");
    }

    #[test]
    fn new_windows_open_as_tabs_after_their_opener() {
        let mut b = opened("sovereign:a");
        b.new_tab("sovereign:b");
        settle(&mut b);
        // Show tab 1 and click its box 3: a window opens as tab 2.
        key(&mut b, keys::TAB, mods::CTRL, None);
        settle(&mut b);
        b.take_log();
        let area = b.pane_rect(0);
        let mut probe = crate::test_engine::TestEngine::new();
        probe.resize(area.w as u32, area.h as u32);
        let (x, y) = mid(probe.boxes()[2]);
        click(&mut b, PointerButton::Left, area.x + x, area.y + y);
        settle(&mut b);
        let log = b.take_log();
        assert!(log.contains(&"tab 2 opened by tab 1".to_string()), "{log:?}");
        assert_eq!(b.tabs().len(), 3);
        assert!(b.address().ends_with("/a.html#opened"), "{}", b.address());
        assert_eq!(b.panes(), (&[1][..], 0));
        assert_eq!(b.focus(), Focus::Page);
        // The page closes its own window: the tab goes.
        let (x, y) = mid(probe.boxes()[5]);
        click(&mut b, PointerButton::Left, area.x + x, area.y + y);
        settle(&mut b);
        assert!(b.take_log().contains(&"tab 2 closed by its page".to_string()));
        assert_eq!(b.tabs().len(), 2);
    }

    /// The 9800X3D's dead links: Ctrl went down in the page, the shortcut
    /// took the keyboard away (Ctrl+L) or closed the tab (Ctrl+W), and the
    /// page never saw Ctrl go up, so every later click was a Ctrl+click
    /// (a new window, which v0.3.0 refused). Now the page is told every
    /// key it saw go down is up when it loses the keyboard, and a release
    /// it never saw go down does not reach it.
    #[test]
    fn shortcuts_leave_no_modifier_down_in_the_page() {
        const LEFTCTRL: u16 = 29;
        let ev = |b: &mut Browser, code, state, m| {
            b.handle(Event::Key { id: WINDOW, code, state, mods: m, ch: None }).expect("key");
        };
        let chord = |b: &mut Browser, code| {
            ev(b, LEFTCTRL, KeyState::Pressed, mods::CTRL);
            ev(b, code, KeyState::Pressed, mods::CTRL);
            ev(b, code, KeyState::Released, mods::CTRL);
            // As the compositor sends it: Ctrl's own release still says Ctrl.
            ev(b, LEFTCTRL, KeyState::Released, mods::CTRL);
        };
        let mut b = opened("sovereign:a");
        settle(&mut b);
        let area = b.pane_rect(0);
        let mut probe = crate::test_engine::TestEngine::new();
        probe.resize(area.w as u32, area.h as u32);
        let (x, y) = mid(probe.boxes()[0]);
        let box1 = |b: &mut Browser| {
            b.take_log();
            click(b, PointerButton::Left, area.x + x, area.y + y);
            settle(b);
            b.take_log().iter().any(|l| l.contains("opened by"))
        };
        assert!(!box1(&mut b), "a plain click opens nothing");
        // Ctrl+L, then a click back on the page (which takes the keyboard).
        chord(&mut b, keys::L);
        assert_eq!(b.focus(), Focus::Address);
        assert!(!box1(&mut b), "Ctrl+L left Ctrl down in the page");
        assert_eq!(b.focus(), Focus::Page);
        // Ctrl+W closes tab 2; tab 1 is not left with Ctrl down either.
        b.new_tab("sovereign:b");
        settle(&mut b);
        b.set_focus(Focus::Page);
        chord(&mut b, keys::W);
        assert_eq!(b.tabs().len(), 1);
        assert!(!box1(&mut b), "Ctrl+W left Ctrl down in the page");
        // Ctrl held over a click is a Ctrl+click: a new tab, as elsewhere.
        ev(&mut b, LEFTCTRL, KeyState::Pressed, mods::CTRL);
        assert!(box1(&mut b), "Ctrl+click");
        assert_eq!(b.tabs().len(), 2);
        // The new tab has the keyboard now; tab 1 was told Ctrl is up.
        ev(&mut b, LEFTCTRL, KeyState::Released, mods::CTRL);
        b.show_tab(0);
        settle(&mut b);
        b.set_focus(Focus::Page);
        assert!(!box1(&mut b), "tab 1 kept Ctrl down");
        // Ctrl pressed and released in the page: its release says no Ctrl.
        ev(&mut b, LEFTCTRL, KeyState::Pressed, mods::CTRL);
        ev(&mut b, LEFTCTRL, KeyState::Released, mods::CTRL);
        assert!(!box1(&mut b), "Ctrl's own release left Ctrl down");
    }

    #[test]
    fn a_burst_of_configures_resizes_once_keeping_the_old_frame() {
        let mut b = opened("sovereign:start");
        settle(&mut b);
        let top = b.content_rect().y;
        let before = b.image(WINDOW).expect("image").pixel(5, top as u32 + 5);
        for (i, w) in [700, 720, 760].into_iter().enumerate() {
            b.handle(Event::Configure { id: WINDOW, serial: i as u32 + 1, width: w, height: 500 }).expect("configure");
        }
        let r = b.take_requests();
        let attached: Vec<_> = r.iter().filter(|r| matches!(r, Request::Attach { .. })).collect();
        assert_eq!(attached, [&Request::Attach { id: WINDOW, width: 760, height: 500, stride: 760 }]);
        assert_eq!(b.take_log().iter().filter(|l| l.starts_with("resized to")).count(), 1);
        // The frame of the new size shows the old page where it fits.
        assert_eq!(b.image(WINDOW).expect("image").pixel(5, top as u32 + 5), before);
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
        assert!(
            !log.iter().any(|l| l.contains("0Ab") || l.contains("st8")),
            "neither code nor state is logged: {log:?}"
        );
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

    /// A point on character `i` of the address bar (its left half).
    fn on_char(b: &Browser, i: usize) -> (i32, i32) {
        let m = b.m.expect("metrics");
        let f = m.field(b.bar_y(), b.size.0);
        (f.x + f.h / 2 + i as i32 * m.font.width as i32 + 1, f.y + f.h / 2)
    }

    fn click_at(b: &mut Browser, now: u64, (x, y): (i32, i32)) {
        b.tick(now);
        click(b, PointerButton::Left, x, y);
    }

    #[test]
    fn a_click_on_the_address_bar_selects_the_whole_address() {
        let mut b = opened("sovereign:start");
        settle(&mut b);
        assert_eq!(b.focus, Focus::Page);
        let p = on_char(&b, 3);
        click_at(&mut b, 1000, p);
        assert_eq!((b.focus, b.selection()), (Focus::Address, Some((0, 15))));
        // The selection shows behind the text, and no caret with it.
        let m = b.m.expect("metrics");
        let f = m.field(b.bar_y(), b.size.0);
        let ty = f.y + (f.h - m.font.height as i32) / 2;
        let img = b.image(WINDOW).expect("image");
        assert_eq!(img.pixel((f.x + f.h / 2 + 1) as u32, (ty - 1) as u32), Some(SELECTION));
        // One keystroke replaces it.
        key(&mut b, 0, 0, Some('x'));
        assert_eq!((b.address(), b.selection(), b.caret), ("x", None, 1));
        // With the keyboard already there, a click places the caret.
        key(&mut b, keys::ESC, 0, None);
        let p = on_char(&b, 2);
        click_at(&mut b, 5000, p);
        assert_eq!(b.selection(), Some((0, 15)), "the bar had lost the keyboard: all again");
        click_at(&mut b, 9000, p);
        assert_eq!((b.selection(), b.caret), (None, 2));
    }

    #[test]
    fn double_and_triple_clicks_select_a_word_and_the_address() {
        let mut b = opened("sovereign:start");
        settle(&mut b);
        key(&mut b, keys::L, mods::CTRL, Some('l'));
        for c in "example.org/some-path?q=1".chars() {
            key(&mut b, 0, 0, Some(c));
        }
        let p = on_char(&b, 2);
        click_at(&mut b, 1000, p);
        assert_eq!((b.selection(), b.caret), (None, 2));
        click_at(&mut b, 1200, p);
        assert_eq!(b.selection(), Some((0, 7)), "a double click: \"example\"");
        click_at(&mut b, 1400, p);
        assert_eq!(b.selection(), Some((0, 25)), "a triple click: all of it");
        // Slower clicks are single ones; a double click on "some-path".
        let p = on_char(&b, 14);
        click_at(&mut b, 3000, p);
        click_at(&mut b, 3300, p);
        assert_eq!(b.selection(), Some((12, 21)));
        // Backspace removes the selection in one keystroke.
        key(&mut b, keys::BACKSPACE, 0, None);
        assert_eq!((b.address(), b.caret), ("example.org/?q=1", 12));
        // A double click on punctuation selects it alone.
        let p = on_char(&b, 7);
        click_at(&mut b, 6000, p);
        click_at(&mut b, 6100, p);
        assert_eq!(b.selection(), Some((7, 8)));
    }

    #[test]
    fn ctrl_l_and_ctrl_a_select_all_and_typing_replaces_it() {
        let mut b = opened("sovereign:start");
        settle(&mut b);
        key(&mut b, keys::L, mods::CTRL, Some('l'));
        assert_eq!(b.selection(), Some((0, 15)));
        key(&mut b, 0, 0, Some('a'));
        assert_eq!(b.address(), "a", "one keystroke replaced the address");
        for c in "bc".chars() {
            key(&mut b, 0, 0, Some(c));
        }
        // Ctrl+L again with the keyboard already in the bar: all again.
        key(&mut b, keys::L, mods::CTRL, Some('l'));
        assert_eq!(b.selection(), Some((0, 3)));
        key(&mut b, keys::LEFT, 0, None);
        assert_eq!((b.selection(), b.caret), (None, 0), "Left goes to the selection's start");
        key(&mut b, keys::A, mods::CTRL, Some('a'));
        assert_eq!(b.selection(), Some((0, 3)));
        key(&mut b, keys::RIGHT, 0, None);
        assert_eq!((b.selection(), b.caret), (None, 3), "Right goes to its end");
        // Shift extends a selection from the caret.
        key(&mut b, keys::HOME, mods::SHIFT, None);
        key(&mut b, keys::RIGHT, mods::SHIFT, None);
        assert_eq!(b.selection(), Some((1, 3)));
        b.take_requests();
        key(&mut b, keys::C, mods::CTRL, Some('c'));
        let r = b.take_requests();
        assert!(matches!(&r[0], Request::SetClipboard { bytes, .. } if bytes == b"bc"), "{r:?}");
        key(&mut b, keys::X, mods::CTRL, Some('x'));
        let r = b.take_requests();
        assert!(matches!(&r[0], Request::SetClipboard { bytes, .. } if bytes == b"bc"), "{r:?}");
        assert_eq!((b.address(), b.selection()), ("a", None));
        // A paste replaces a selection too.
        key(&mut b, keys::A, mods::CTRL, Some('a'));
        key(&mut b, keys::V, mods::CTRL, Some('v'));
        let r = b.take_requests();
        let Some(Request::RequestPaste { serial, .. }) = r.first().cloned() else { panic!("{r:?}") };
        let bytes = b"example.org".to_vec();
        b.handle(Event::Paste { id: WINDOW, serial, total: bytes.len() as u32, offset: 0, bytes }).expect("paste");
        assert_eq!(b.address(), "example.org");
        // Delete removes a selection; Ctrl+A in the page is the page's.
        key(&mut b, keys::A, mods::CTRL, Some('a'));
        key(&mut b, keys::DELETE, 0, None);
        assert_eq!(b.address(), "");
    }

    #[test]
    fn the_toolbar_has_no_tab_strip_button() {
        let mut b = opened("sovereign:start");
        settle(&mut b);
        assert_eq!(TOOLS, [Tool::Back, Tool::Forward, Tool::Reload]);
        // Where the strip button was, the address bar begins.
        let m = b.m.expect("metrics");
        let old = m.button(b.bar_y(), 3);
        assert!(m.field(b.bar_y(), b.size.0).contains(old.x + old.w / 2, old.y + old.h / 2));
        let (x, y) = mid(old);
        click_at(&mut b, 1000, (x, y));
        assert_eq!(b.focus, Focus::Address);
        assert!(!b.vertical, "Ctrl+B, not a button, shows the vertical strip");
        key(&mut b, keys::B, mods::CTRL, Some('b'));
        assert!(b.vertical);
    }

    #[test]
    fn console_lines_lose_their_queries() {
        assert_eq!(
            without_queries("Error at https://claude.ai/new?x=1&utm=2:13:991 document.fonts.add is not a function"),
            "Error at https://claude.ai/new:13:991 document.fonts.add is not a function"
        );
        assert_eq!(
            without_queries("see https://www.google.com/search?q=claude+ai&sxsrf=ABC#top and http://a.b/c?d"),
            "see https://www.google.com/search and http://a.b/c"
        );
        assert_eq!(without_queries("at http://localhost:8080/a.js:3:4 (x)"), "at http://localhost:8080/a.js:3:4 (x)");
        assert_eq!(without_queries("\"https://x.y/p#frag\" no address"), "\"https://x.y/p\" no address");
        assert_eq!(without_queries("plain text"), "plain text");
        let mut b = opened("sovereign:start");
        settle(&mut b);
        b.take_log();
        let i = b.focused_tab().expect("tab");
        b.notice(i, Notice::Console(format!("Error: Error at https://claude.ai/?q={}:1:5 boom", "x".repeat(300))));
        assert_eq!(b.take_log(), ["console: Error: Error at https://claude.ai/:1:5 boom"]);
    }
}
