// Copyright (c) 2026 Bobby "Zero" Spicer
// SPDX-License-Identifier: MPL-2.0

//! # Sovereign Browser shell
//!
//! Everything of Sovereign Browser that does not depend on the web engine:
//!
//! * [`engine`]: the [`engine::WebEngine`] and [`engine::EngineHost`]
//!   traits, the seam to an engine (Servo with SWGL in `port/`; a GPU
//!   engine later);
//! * [`test_engine`]: a deterministic engine for tests and screenshots;
//! * [`browser`]: the window (toolbar, vertical tab strip, one to three
//!   panes, sleeping tabs, captured sign-in redirects, the assistant's
//!   calls) as a `sovereign-wire` v3 client state machine;
//! * [`address`]: what the address bar accepts, the browser's own pages;
//! * [`filter`]: the in-browser ad and tracker filter (the second level
//!   after `gabriel-net-angel`'s DNS sinkhole);
//! * [`net_angel`]: TCP connections through `gabriel-net-angel` for the
//!   engine's async network stack (Aetherion has no `AF_INET`); TLS stays
//!   in the browser's process;
//! * [`app`]: the desktop loop (with the `app.ai.browser.*` intents on
//!   `/dev/aetherion-bus`) and the headless renderer.
//!
//! The crate is safe Rust (`forbid(unsafe_code)`); the system calls it
//! needs go through `sovereign-sdk`.

#![forbid(unsafe_code)]

pub mod address;
pub mod app;
pub mod browser;
pub mod chrome;
pub mod engine;
pub mod filter;
pub mod net_angel;
pub mod test_engine;

// The Sovereign OS types the engine side needs (frames, key modifiers,
// the bridge's redirect test).
pub use sovereign_bridge;
pub use sovereign_gfx;
pub use sovereign_wire;
