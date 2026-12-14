//! The seam between the browser window and a web engine.
//!
//! [`WebEngine`] is all the shell knows of an engine: it loads and
//! navigates, takes input in content pixels, runs its own work when the
//! shell pumps it, and hands over finished frames as XRGB pixels. Servo
//! with SWGL (WebRender's CPU OpenGL) is one engine (`port/`), the
//! deterministic [`crate::test_engine::TestEngine`] another. A GPU engine
//! (Vulkan/GSP, Phase 6) is a third implementation of the same trait: the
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
    /// Input for the page.
    fn input(&mut self, input: Input);
    /// Run whatever is pending (the engine's event loop, on this thread)
    /// and report what changed.
    fn pump(&mut self) -> Vec<Notice>;
    /// Copy the newest frame into `out` (the page area's size) if one came
    /// since the last call; returns whether it did.
    fn take_frame(&mut self, out: &mut Image) -> bool;
    /// Whether it wants to be pumped again soon even without a wake-up
    /// (loading, animating).
    fn busy(&self) -> bool;
}
