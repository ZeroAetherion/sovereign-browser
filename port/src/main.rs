/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! `sovereign-browser`: Servo, rendered in software (SWGL), in a Sovereign
//! OS window.
//!
//! ```text
//! sovereign-browser [OPTIONS] [ADDRESS]          a desktop window (default sovereign:start)
//! sovereign-browser --headless --out FILE.ppm [--screen WxH] [OPTIONS] [ADDRESS...]
//!     render the window a desktop of that size would show, without a
//!     compositor (each next ADDRESS typed in once the one before has been
//!     shown), write it as a PPM and print its SHA-256
//! OPTIONS: --engine servo|test   --ca FILE (extra trusted CAs, PEM)   --hosts FILE
//! ```
//!
//! The network goes through `sovereign-netd` (Popcorn has no `AF_INET`):
//! every HTTP(S) connection is a netd `Connect`, and TLS 1.3 (rustls with
//! the RustCrypto provider) runs here, in the browser's process. Files:
//! `SOVEREIGN_BROWSER_SHARE` (default `/usr/share/sovereign-browser`:
//! `pages/`, `fonts/`); `SOVEREIGN_BROWSER_FONTS` overrides the fonts
//! directory, `SOVEREIGN_NET_SOCKET` netd's socket.

#![forbid(unsafe_code)]

mod keys;
mod servo_engine;
mod swgl_context;

use std::process::ExitCode;
use std::time::Duration;

use servo::{Opts, Preferences, ServoBuilder};
use sovereign_browser_shell::address;
use sovereign_browser_shell::app::{self, WakeSource};
use sovereign_browser_shell::engine::WebEngine;
use sovereign_browser_shell::test_engine::TestEngine;

use crate::servo_engine::{ServoEngine, ServoWaker};

macro_rules! log {
    ($($t:tt)*) => {{
        use std::io::Write as _;
        let line = format!("sovereign-browser: {}\n", format_args!($($t)*));
        let _ = std::io::stdout().lock().write_all(line.as_bytes());
    }};
}

const USAGE: &str = "usage: sovereign-browser [--engine servo|test] [--ca FILE] [--hosts FILE] [ADDRESS]
       sovereign-browser --headless --out FILE.ppm [--screen WxH] [--engine servo|test] [--ca FILE] [--hosts FILE] [ADDRESS...]
         (each next ADDRESS is typed into the address bar once the one before has been shown)";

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

/// Every HTTP(S) connection through sovereign-netd.
fn install_netd() {
    net::connector::set_connect_hook(Box::new(|host, port| {
        Box::pin(sovereign_browser_shell::netd::connect(host, port))
    }));
}

fn servo_engine(a: &Args, waker: &app::Waker) -> ServoEngine {
    let mut prefs = Preferences::default();
    // No proxies, no platform certificate store (Popcorn has none): the
    // Mozilla roots built in, plus --ca.
    prefs.network_http_proxy_uri = String::new();
    prefs.network_https_proxy_uri = String::new();
    prefs.network_use_webpki_roots = true;
    // WebAssembly needs fault handlers Popcorn does not run yet
    // (Zero19-85/Popcorn#19): a trap would kill the browser.
    prefs.js_wasm_enabled = false;
    let opts = Opts { certificate_path: a.ca.clone(), host_file: a.hosts.clone().map(Into::into), ..Opts::default() };
    let servo = ServoBuilder::default()
        .opts(opts)
        .preferences(prefs)
        .event_loop_waker(Box::new(ServoWaker(waker.clone())))
        .build();
    if std::env::var_os("SOVEREIGN_BROWSER_DEBUG").is_some() {
        servo.setup_logging();
    }
    ServoEngine::new(servo)
}

fn run(a: Args) -> Result<(), String> {
    let share = std::env::var("SOVEREIGN_BROWSER_SHARE").unwrap_or_else(|_| address::SHARE.to_string());
    let addresses = if a.addresses.is_empty() { vec![address::START.to_string()] } else { a.addresses.clone() };
    let start = addresses[0].clone();
    let (waker, source): (app::Waker, WakeSource) = app::wake_pair()?;
    let mut engine: Box<dyn WebEngine> = if a.engine_test {
        Box::new(TestEngine::new())
    } else {
        install_tls()?;
        install_netd();
        Box::new(servo_engine(&a, &waker))
    };
    if a.headless {
        let out = a.out.as_deref().unwrap_or_default();
        let shot = app::run_headless(
            engine.as_mut(),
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
    log!("engine {}, start {start}", engine.name());
    app::run_desktop(engine.as_mut(), &source, &start, &share)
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
