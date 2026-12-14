//! # Sovereign Browser shell
//!
//! Everything of Sovereign Browser that does not depend on the web engine:
//!
//! * [`engine`]: the [`engine::WebEngine`] trait, the seam to an engine
//!   (Servo with SWGL in `port/`; a GPU engine later);
//! * [`test_engine`]: a deterministic engine for tests and screenshots;
//! * [`browser`]: the window (toolbar, address bar, the page) as a
//!   `sovereign-wire` v3 client state machine;
//! * [`address`]: what the address bar accepts, the browser's own pages;
//! * [`netd`]: TCP connections through `sovereign-netd` for the engine's
//!   async network stack (Popcorn has no `AF_INET`); TLS stays in the
//!   browser's process;
//! * [`app`]: the desktop loop and the headless renderer.
//!
//! The crate is safe Rust (`forbid(unsafe_code)`); the system calls it
//! needs go through `sovereign-sdk`.

#![forbid(unsafe_code)]

pub mod address;
pub mod app;
pub mod browser;
pub mod engine;
pub mod netd;
pub mod test_engine;

// The Sovereign OS types the engine side needs (frames, key modifiers).
pub use sovereign_gfx;
pub use sovereign_wire;
