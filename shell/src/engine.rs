// Copyright (c) 2026 Bobby "Zero" Spicer
// SPDX-License-Identifier: MPL-2.0

//! The seam between the browser window and a web engine.
//!
//! [`WebEngine`] is all the shell knows of one tab's engine: it loads and
//! navigates, takes input in content pixels, reports what changed when the
//! shell pumps it, and hands over finished frames as XRGB pixels.
//! [`EngineHost`] makes one per tab (a tab that sleeps drops its engine)
//! and runs the work they share. Servo with SWGL (WebRender's CPU OpenGL)
//! is one host (`port/`: one Servo, a `WebView` per tab), the
//! deterministic [`crate::test_engine::TestHost`] another. A GPU engine
//! (Vulkan/GSP, Phase 6) is a third implementation of the same traits: the
//! shell does not change.

use sovereign_gfx::Image;

/// A pointer button, as the compositor numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    /// Left (primary).
    Left,
    /// Right.
    Right,
    /// Middle.
    Middle,
}

/// Input for the page, in content pixels (the page's top left is 0, 0).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    /// A key (Linux key code), with the character it types (US layout)
    /// and the `sovereign_wire::mods` held.
    Key {
        /// Linux key code.
        code: u16,
        /// What it types, if anything.
        ch: Option<char>,
        /// `sovereign_wire::mods` bits.
        mods: u8,
        /// Down (`true`) or up.
        pressed: bool,
        /// A repeat of a held key.
        repeat: bool,
    },
    /// The pointer moved.
    Move {
        /// Column.
        x: i32,
        /// Row.
        y: i32,
    },
    /// A button went down or up.
    Button {
        /// Column.
        x: i32,
        /// Row.
        y: i32,
        /// Which.
        button: Button,
        /// Down (`true`) or up.
        pressed: bool,
    },
    /// The wheel turned: detents, up (away from the user) positive.
    Scroll {
        /// Column.
        x: i32,
        /// Row.
        y: i32,
        /// Detents.
        delta: i16,
    },
    /// The pointer left the page.
    Leave,
}

/// What changed in the engine since the last pump.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// The page's address (after redirects, history moves, ...).
    Url(String),
    /// The page's title.
    Title(Option<String>),
    /// Loading started (`true`) or finished.
    Loading(bool),
    /// Whether going back and forward is possible.
    History {
        /// Back.
        back: bool,
        /// Forward.
        forward: bool,
    },
    /// The status text (a link's target under the pointer).
    Status(Option<String>),
    /// A page wrote to its console.
    Console(String),
    /// The page could not be loaded or the engine failed: shown as is.
    Failed(String),
    /// A new frame is ready ([`WebEngine::take_frame`]).
    Frame,
    /// A request was cancelled by the browser's filter
    /// (`sovereign_net::blocklist`): the host and why.
    Blocked {
        /// The host asked for.
        host: String,
        /// The rule.
        reason: String,
    },
    /// The page was sent to the sign-in redirect this engine expects
    /// ([`WebEngine::expect_signin`]: a loopback address whose `state` is
    /// that sign-in's, `sovereign_bridge::loopback_redirect`); the engine
    /// did not load it.
    Captured(String),
    /// The answer to [`WebEngine::extract`].
    Extract(Result<Page, String>),
    /// The page opened a new window (`target="_blank"`, `window.open`):
    /// its engine waits in [`WebEngine::take_new_window`].
    NewWindow,
    /// The page asked for a new window without a click or key in the tab
    /// shortly before: refused.
    PopupBlocked,
    /// The page closed its own window (`window.close()`).
    Closed,
}

/// What a page shows, as text ([`WebEngine::extract`]). All of it is
/// written by the page: untrusted data.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    /// `document.title`.
    pub title: String,
    /// The page's address.
    pub url: String,
    /// Its visible text.
    pub text: String,
    /// Its links: text and address.
    pub links: Vec<(String, String)>,
}

impl Page {
    /// The page as one text: title, address, text (at most `max_text`
    /// bytes, cut on a character boundary) and up to `max_links` links.
    pub fn render(&self, max_text: usize, max_links: usize) -> String {
        let mut end = self.text.len().min(max_text);
        while !self.text.is_char_boundary(end) {
            end -= 1;
        }
        let cut = if end < self.text.len() { "\n[page text cut]" } else { "" };
        let mut out = format!("Title: {}\nURL: {}\n\n{}{cut}\n", self.title.trim(), self.url, self.text[..end].trim());
        if !self.links.is_empty() {
            out.push_str("\nLinks:\n");
            for (text, href) in self.links.iter().take(max_links) {
                let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
                out.push_str(&format!("- {} -> {href}\n", text.chars().take(120).collect::<String>()));
            }
            if self.links.len() > max_links {
                out.push_str(&format!("({} more links)\n", self.links.len() - max_links));
            }
        }
        out
    }
}

/// A web engine the browser window drives.
pub trait WebEngine {
    /// Its name, for logs (`servo`, `test`).
    fn name(&self) -> &'static str;
    /// The page area is now `width` x `height` pixels.
    fn resize(&mut self, width: u32, height: u32);
    /// Load `url` (already normalised: [`crate::address::normalise`]).
    fn load(&mut self, url: &str);
    /// Load the page again.
    fn reload(&mut self);
    /// One step back in history.
    fn back(&mut self);
    /// One step forward in history.
    fn forward(&mut self);
    /// The window gained (`true`) or lost the keyboard for the page.
    fn set_focused(&mut self, focused: bool);
    /// The tab is shown in a pane (`true`) or hidden behind others.
    fn set_visible(&mut self, _visible: bool) {}
    /// The `state` of the sign-in Sovereign AI started in this tab: a
    /// redirect to a loopback address carrying it is reported as
    /// [`Notice::Captured`] and not loaded. `None`: every loopback address
    /// loads (under the loopback rule).
    fn expect_signin(&mut self, _state: Option<&str>) {}
    /// Extract the page's text and links; the answer is a later
    /// [`Notice::Extract`].
    fn extract(&mut self);
    /// Input for the page.
    fn input(&mut self, input: Input);
    /// Report what changed (after [`EngineHost::spin`]).
    fn pump(&mut self) -> Vec<Notice>;
    /// Copy the newest frame into `out` (the page area's size) if one came
    /// since the last call; returns whether it did.
    fn take_frame(&mut self, out: &mut Image) -> bool;
    /// Whether it wants to be pumped again soon even without a wake-up
    /// (loading, animating).
    fn busy(&self) -> bool;
    /// The engine of a new window this page opened ([`Notice::NewWindow`]):
    /// already loading, `window.opener` kept.
    fn take_new_window(&mut self) -> Option<Box<dyn WebEngine>> {
        None
    }
}

/// Makes an engine per tab and runs what they share.
pub trait EngineHost {
    /// Its name, for logs (`servo`, `test`).
    fn name(&self) -> &'static str;
    /// A new engine with no page.
    fn create(&mut self) -> Box<dyn WebEngine>;
    /// Run whatever is pending (the engines' event loop, on this thread).
    fn spin(&mut self) {}
}
