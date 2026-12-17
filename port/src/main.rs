// Copyright (c) 2026 Bobby "Zero" Spicer
// SPDX-License-Identifier: MPL-2.0
/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! `sovereign-browser`: Servo, rendered in software (SWGL), in a Sovereign
//! OS window.
//!
//! ```text
//! sovereign-browser [OPTIONS] [ADDRESS]          a desktop window (default sovereign:start)
//! sovereign-browser [OPTIONS] --open URL         a desktop window opening an http(s) URL a program
//!                                                asked for (the shell's xdg-open path)
//! sovereign-browser --headless --out FILE.ppm [--screen WxH] [OPTIONS] [ADDRESS [STEP...]]
//!     render the window a desktop of that size would show, without a
//!     compositor, write it as a PPM and print its SHA-256; each STEP runs
//!     once every pane's page has been shown: an ADDRESS is typed into the
//!     address bar, +ADDRESS opens it in a new tab, @panes=N shows N panes,
//!     @click=X,Y clicks the focused page at X,Y, @close=N clicks tab N's
//!     close button, @size=WxH resizes the window, @ctrl=K presses Ctrl+K
//!     (the clicks are logged in window coordinates)
//! OPTIONS: --engine servo|test   --ca FILE (extra trusted CAs, PEM)   --hosts FILE
//! ```
//!
//! The network goes through `gabriel-net-angel` (Aetherion has no `AF_INET`):
//! every HTTP(S) connection is a net angel `Connect`, and TLS 1.3 (rustls with
//! the RustCrypto provider) runs here, in the browser's process. Files:
//! `SOVEREIGN_BROWSER_SHARE` (default `/usr/share/sovereign-browser`:
//! `pages/`, `fonts/`); `SOVEREIGN_BROWSER_FONTS` overrides the fonts
//! directory, `SOVEREIGN_NET_SOCKET` the net angel's socket.

#![forbid(unsafe_code)]

mod keys;
mod servo_engine;
mod swgl_context;

use std::process::ExitCode;
use std::time::Duration;

use servo::{Opts, Preferences, ServoBuilder};
use sovereign_browser_shell::address;
use sovereign_browser_shell::app::{self, WakeSource};
use sovereign_browser_shell::engine::EngineHost;
use sovereign_browser_shell::sovereign_bridge::session;
use sovereign_browser_shell::test_engine::TestHost;

use crate::servo_engine::{ServoHost, ServoWaker};

macro_rules! log {
    ($($t:tt)*) => {{
        use std::io::Write as _;
        let line = format!("sovereign-browser: {}\n", format_args!($($t)*));
        let _ = std::io::stdout().lock().write_all(line.as_bytes());
    }};
}

const USAGE: &str = "usage: sovereign-browser [--engine servo|test] [--ca FILE] [--hosts FILE] [ADDRESS | --open URL]
       sovereign-browser --headless --out FILE.ppm [--screen WxH] [--engine servo|test] [--ca FILE] [--hosts FILE] [ADDRESS [STEP...]]
         (each STEP runs once every pane's page has been shown: ADDRESS typed into the address bar,
          +ADDRESS in a new tab, @panes=N for N panes, @click=X,Y on the page, @close=N on tab N's ×,
          @size=WxH for the window, @ctrl=K for Ctrl+K)";

#[derive(Debug, Default)]
struct Args {
    engine_test: bool,
    headless: bool,
    out: Option<String>,
    screen: (u32, u32),
    ca: Option<String>,
    hosts: Option<String>,
    addresses: Vec<String>,
}

fn parse() -> Result<Args, String> {
    let mut a = Args { screen: (1280, 800), ..Args::default() };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = |what: &str| it.next().ok_or(format!("{arg} needs {what}"));
        match arg.as_str() {
            "-h" | "--help" => return Err(String::new()),
            "--engine" => match value("servo or test")?.as_str() {
                "servo" => a.engine_test = false,
                "test" => a.engine_test = true,
                other => return Err(format!("unknown engine {other}")),
            },
            "--headless" => a.headless = true,
            "--out" => a.out = Some(value("a file")?),
            "--screen" => {
                let v = value("WIDTHxHEIGHT")?;
                let (w, h) = v.split_once('x').ok_or(format!("--screen {v}: WIDTHxHEIGHT"))?;
                let n = |s: &str| s.parse::<u32>().ok().filter(|n| (320..=8192).contains(n));
                a.screen = (n(w).ok_or("bad --screen width")?, n(h).ok_or("bad --screen height")?);
            }
            "--ca" => a.ca = Some(value("a PEM file")?),
            "--hosts" => a.hosts = Some(value("a hosts file")?),
            "--open" => {
                let url = value("an http(s) address")?;
                session::web_address(&url).map_err(|e| format!("--open: {e}"))?;
                a.addresses.push(url);
            }
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            s => a.addresses.push(s.to_string()),
        }
    }
    if a.headless && a.out.is_none() {
        return Err("--headless needs --out FILE.ppm".into());
    }
    if !a.headless && a.addresses.len() > 1 {
        return Err("one address only (several: --headless)".into());
    }
    Ok(a)
}

/// TLS 1.3 only, pure Rust (RustCrypto), as everywhere on Sovereign OS.
fn install_tls() -> Result<(), String> {
    let mut p = rustls_rustcrypto::provider();
    p.cipher_suites.retain(|s| matches!(s, rustls::SupportedCipherSuite::Tls13(_)));
    p.install_default().map_err(|_| "a TLS provider was installed already".to_string())
}

/// Every HTTP(S) connection through gabriel-net-angel.
fn install_net_angel() {
    net::connector::set_connect_hook(Box::new(|host, port| {
        Box::pin(sovereign_browser_shell::net_angel::connect(host, port))
    }));
}

fn servo_host(a: &Args, waker: &app::Waker) -> ServoHost {
    let mut prefs = Preferences::default();
    // No proxies, no platform certificate store (Aetherion has none): the
    // Mozilla roots built in, plus --ca.
    prefs.network_http_proxy_uri = String::new();
    prefs.network_https_proxy_uri = String::new();
    prefs.network_use_webpki_roots = true;
    // WebAssembly stays off until a run on Aetherion shows its traps reach
    // SpiderMonkey's handlers (the kernel runs fault handlers since v3.4.0,
    // ZeroAetherion/Aetherion#19, but no guest test covers WebAssembly yet).
    prefs.js_wasm_enabled = false;
    // The CSS Font Loading API (`FontFace`, `document.fonts.add`) and
    // IndexedDB: Servo implements both behind prefs that are off by default
    // (servoshell turns them on with its experimental features). claude.ai's
    // app shell calls `new FontFace` and `document.fonts.add` from inline
    // scripts and keeps its state in IndexedDB; without them it shows
    // "Couldn't load this page". IndexedDB lives in a temporary directory
    // (no config directory is set), so nothing outlives the browser.
    prefs.dom_fontface_enabled = true;
    prefs.dom_indexeddb_enabled = true;
    let opts = Opts { certificate_path: a.ca.clone(), host_file: a.hosts.clone().map(Into::into), ..Opts::default() };
    let servo = ServoBuilder::default()
        .opts(opts)
        .preferences(prefs)
        .event_loop_waker(Box::new(ServoWaker(waker.clone())))
        .build();
    if std::env::var_os("SOVEREIGN_BROWSER_DEBUG").is_some() {
        servo.setup_logging();
    }
    ServoHost::new(servo)
}

fn run(a: Args) -> Result<(), String> {
    let share = std::env::var("SOVEREIGN_BROWSER_SHARE").unwrap_or_else(|_| address::SHARE.to_string());
    let addresses = if a.addresses.is_empty() { vec![address::START.to_string()] } else { a.addresses.clone() };
    let start = addresses[0].clone();
    let (waker, source): (app::Waker, WakeSource) = app::wake_pair()?;
    let host: Box<dyn EngineHost> = if a.engine_test {
        Box::new(TestHost)
    } else {
        install_tls()?;
        install_net_angel();
        Box::new(servo_host(&a, &waker))
    };
    if a.headless {
        let out = a.out.as_deref().unwrap_or_default();
        let shot = app::run_headless(
            host,
            Some(&source),
            &addresses,
            &share,
            a.screen,
            Duration::from_millis(500),
            Duration::from_secs(60),
        )?;
        let ppm = app::ppm(&shot.image);
        std::fs::write(out, &ppm).map_err(|e| format!("{out}: {e}"))?;
        for line in &shot.log {
            log!("{line}");
        }
        log!(
            "headless {}x{} sha256 {} title {:?}",
            shot.image.width(),
            shot.image.height(),
            app::sha256_hex(&ppm),
            shot.title
        );
        return Ok(());
    }
    log!("engine {}, start {}", host.name(), session::logged(&start));
    // The assistant's bridge (app.ai.browser.*): without it the browser
    // still works.
    let bridge = match app::Bridge::serve() {
        Ok(b) => Some(b),
        Err(e) => {
            log!("not serving the assistant: {e}");
            None
        }
    };
    app::run_desktop(host, &source, &start, &share, bridge)
}

fn main() -> ExitCode {
    let a = match parse() {
        Ok(a) => a,
        Err(e) if e.is_empty() => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("sovereign-browser: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(a) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            log!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
