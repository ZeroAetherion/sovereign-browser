// Copyright (c) 2026 Bobby "Zero" Spicer
// SPDX-License-Identifier: MPL-2.0

//! The browser's two ways to run an engine.
//!
//! * [`run_desktop`]: a window on the Sovereign OS desktop. One `epoll`
//!   loop watches the compositor's socket, a wake-up socket pair that the
//!   engines' threads write to ([`Waker`]) and `/dev/aetherion-bus`, where
//!   the browser serves the assistant's `app.ai.browser.*` intents and the
//!   shell's `app.browser.open` ([`Bridge`]); every turn pumps the engines on this thread, answers
//!   what it can and commits what changed.
//! * [`run_headless`]: no compositor. The same [`Browser`] window is fed a
//!   screen size and answered at once, following a script of addresses,
//!   until every pane's page has been shown and stayed unchanged for a
//!   moment; the window image is the result. The smoke test renders its
//!   reference frames this way on the build host, with the same pinned
//!   binary the image ships.

use std::io::Write;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use sovereign_bridge as bridge;
use sovereign_bridge::session;
use sovereign_client::Connection;
use sovereign_gfx::Image;
use sovereign_sdk::bus::{self, Bus, bool_field, str_field, u64_field};
use sovereign_sdk::poll::Poller;
use sovereign_sdk::unix::Stream;
use sovereign_wire::{Event, Request, VERSION};

use crate::browser::{Browser, Call, WINDOW};
use crate::engine::EngineHost;

macro_rules! log {
    ($($t:tt)*) => {{
        // One write per line: the console is shared.
        let line = format!("sovereign-browser: {}\n", format_args!($($t)*));
        let _ = std::io::stdout().lock().write_all(line.as_bytes());
    }};
}

/// Wakes the loop from any thread (the engine's).
#[derive(Clone, Debug)]
pub struct Waker(Arc<Stream>);

impl Waker {
    /// Wake the loop (a byte on the socket pair; a full pair is awake
    /// already).
    pub fn wake(&self) {
        let _ = self.0.send(b"w", None);
    }
}

/// The loop's end of the wake-up pair.
#[derive(Debug)]
pub struct WakeSource(Stream);

/// A connected [`Waker`] and the end the loop watches.
pub fn wake_pair() -> Result<(Waker, WakeSource), String> {
    let (a, b) = Stream::pair().map_err(|e| format!("socket pair: {e}"))?;
    for s in [&a, &b] {
        s.set_nonblocking(true).map_err(|e| format!("socket pair: {e}"))?;
    }
    Ok((Waker(Arc::new(a)), WakeSource(b)))
}

impl WakeSource {
    fn drain(&self) {
        let mut buf = [0u8; 256];
        let mut fds = Vec::new();
        while matches!(self.0.recv(&mut buf, &mut fds), Ok(n) if n > 0) {}
    }
}

const COMPOSITOR: u64 = 0;
const WAKE: u64 = 1;
const BUS: u64 = 2;

/// The intents the browser serves on `/dev/aetherion-bus`, each for one
/// program read from `/proc/PID/exe` (anything else gets `-EPERM`): the
/// `app.ai.browser.*` intents for Sovereign AI ([`bridge::CALLER`]) and
/// `app.browser.open` for the shell ([`session::BROWSER_OPEN_CALLER`]),
/// which asks on behalf of `xdg-open`.
pub struct Bridge {
    bus: Bus,
    exe: fn(u32) -> Option<String>,
}

impl std::fmt::Debug for Bridge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Bridge").finish_non_exhaustive()
    }
}

/// The program process `pid` runs (`/proc/PID/exe`).
pub fn exe(pid: u32) -> Option<String> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok().map(|p| p.to_string_lossy().into_owned())
}

/// The one program allowed to call intent `name`.
pub fn caller_of(name: &str) -> &'static str {
    if name == session::BROWSER_OPEN { session::BROWSER_OPEN_CALLER } else { bridge::CALLER }
}

impl Bridge {
    /// Open the bus and register the intents (`PUBLIC`: the caller is
    /// checked by its program instead, as the kernel grants by pid only).
    pub fn serve() -> Result<Self, String> {
        let bus = Bus::open().map_err(|e| format!("{}: {e}", bus::PATH))?;
        for name in bridge::ALL {
            let specs = bridge::specs(name).ok_or("no specs")?;
            bus.register(name, bridge::VERSION, true, specs).map_err(|e| format!("register {name}: {e}"))?;
        }
        let specs = session::specs(session::BROWSER_OPEN).ok_or("no specs")?;
        bus.register(session::BROWSER_OPEN, session::VERSION, true, specs)
            .map_err(|e| format!("register {}: {e}", session::BROWSER_OPEN))?;
        Ok(Self { bus, exe })
    }

    /// Take the calls queued on the bus into `b`.
    fn read(&mut self, b: &mut Browser) -> Result<(), String> {
        while let Some(ev) = self.bus.recv().map_err(|e| format!("bus: {e}"))? {
            let bus::Event::Delivery { token, pid, name, fields } = ev else { continue };
            let allowed = caller_of(&name);
            if (self.exe)(pid).as_deref() != Some(allowed) {
                log!("refused {name} from pid {pid}: not {allowed}");
                self.answer(token, -bridge::EPERM, format!("{name} answers only {allowed}").into_bytes());
                continue;
            }
            let call = match name.as_str() {
                bridge::STATUS => Call::Status,
                bridge::READ => Call::Read {
                    tab: u64_field(&fields, 0).unwrap_or(0),
                    offset: u64_field(&fields, 1).unwrap_or(0),
                    fresh: bool_field(&fields, 2).unwrap_or(false),
                },
                bridge::OPEN => Call::Open {
                    url: str_field(&fields, 0).unwrap_or("").to_string(),
                    new_tab: bool_field(&fields, 1).unwrap_or(false),
                },
                bridge::REDIRECT => Call::Redirect { state: str_field(&fields, 0).unwrap_or("").to_string() },
                session::BROWSER_OPEN => Call::ForProgram { url: str_field(&fields, 0).unwrap_or("").to_string() },
                _ => {
                    self.answer(token, -bridge::EINVAL, Vec::new());
                    continue;
                }
            };
            b.call(token, call);
        }
        Ok(())
    }

    fn answer(&self, token: u64, result: i64, data: Vec<u8>) {
        if let Err(e) = self.bus.answer(token, result, data) {
            log!("bus answer: {e}");
        }
    }
}
/// How often a busy engine (loading, animating) is pumped without a
/// wake-up.
const BUSY_TICK: Duration = Duration::from_millis(16);
/// How often an idle engine is pumped anyway.
const IDLE_TICK: Duration = Duration::from_millis(250);

fn flush(conn: &mut Connection, b: &mut Browser) -> Result<(), String> {
    let reqs = b.take_requests();
    conn.send(reqs, |id| b.image(id))
}

/// Run a desktop window that opens `start`, with engines from `host`,
/// until the window closes or the compositor goes away. `bridge`: serve
/// the assistant's intents.
pub fn run_desktop(
    host: Box<dyn EngineHost>,
    wake: &WakeSource,
    start: &str,
    share: &str,
    mut bridge: Option<Bridge>,
) -> Result<(), String> {
    let mut conn = Connection::connect(Duration::from_secs(5))?;
    let mut b = Browser::new(start, share, host);
    flush(&mut conn, &mut b)?;
    let mut poller = Poller::new().map_err(|e| format!("epoll: {e}"))?;
    conn.watch(&poller, COMPOSITOR)?;
    poller.add(&wake.0, WAKE).map_err(|e| format!("epoll: {e}"))?;
    if let Some(br) = &bridge {
        poller.add(&br.bus, BUS).map_err(|e| format!("epoll: {e}"))?;
        log!("serving {} for {}", bridge::ALL.join(", "), bridge::CALLER);
        log!("serving {} for {}", session::BROWSER_OPEN, session::BROWSER_OPEN_CALLER);
    }
    let started = Instant::now();
    loop {
        let tick = if b.busy() { BUSY_TICK } else { IDLE_TICK };
        let ready = poller.wait(Some(tick)).map_err(|e| format!("epoll: {e}"))?;
        b.tick(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX));
        if ready.contains(&WAKE) {
            wake.drain();
        }
        if ready.contains(&COMPOSITOR) {
            let Some(events) = conn.recv()? else {
                log!("the compositor closed the connection");
                return Ok(());
            };
            for ev in events {
                b.handle(ev)?;
            }
            if b.closed() {
                for line in b.take_log() {
                    log!("{line}");
                }
                log!("window closed");
                return Ok(());
            }
        }
        if ready.contains(&BUS)
            && let Some(br) = bridge.as_mut()
            && let Err(e) = br.read(&mut b)
        {
            log!("{e}; no longer serving the assistant");
            let _ = poller.remove(&br.bus);
            bridge = None;
        }
        b.pump();
        if let Some(br) = &bridge {
            for a in b.take_answers() {
                br.answer(a.token, a.result, a.data);
            }
        }
        for line in b.take_log() {
            log!("{line}");
        }
        flush(&mut conn, &mut b)?;
    }
}

/// What [`run_headless`] rendered.
#[derive(Debug)]
pub struct Shot {
    /// The whole window (toolbar and page).
    pub image: Image,
    /// The window title.
    pub title: String,
    /// The browser's log lines.
    pub log: Vec<String>,
}

/// One step of a headless script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Type an address into the focused tab's address bar.
    Go(String),
    /// Open an address in a new tab (`+ADDRESS`).
    NewTab(String),
    /// Show this many panes (`@panes=N`).
    Panes(usize),
}

impl Step {
    /// `+ADDRESS`, `@panes=N` or an address.
    pub fn parse(s: &str) -> Result<Self, String> {
        if let Some(a) = s.strip_prefix('+') {
            return Ok(Self::NewTab(a.to_string()));
        }
        if let Some(n) = s.strip_prefix("@panes=") {
            return n
                .parse()
                .ok()
                .filter(|n| (1..=crate::browser::MAX_PANES).contains(n))
                .map(Self::Panes)
                .ok_or(format!("{s}: 1 to {} panes", crate::browser::MAX_PANES));
        }
        if s.starts_with('@') {
            return Err(format!("unknown step {s}"));
        }
        Ok(Self::Go(s.to_string()))
    }
}

/// Render a script in a window as the desktop on a `screen` would open
/// it, without a compositor: the first address opens the window, each next
/// step ([`Step::parse`]: an address typed into the address bar, `+ADDRESS`
/// in a new tab, `@panes=N`) runs once every pane's page has been shown;
/// the result is the window when the last step's pages have been shown and
/// no new frame came for `quiet` (at most `timeout` in all).
pub fn run_headless(
    host: Box<dyn EngineHost>,
    wake: Option<&WakeSource>,
    script: &[String],
    share: &str,
    screen: (u32, u32),
    quiet: Duration,
    timeout: Duration,
) -> Result<Shot, String> {
    let (start, then) = script.split_first().ok_or("no address")?;
    let steps = then.iter().map(|s| Step::parse(s)).collect::<Result<Vec<_>, _>>()?;
    let mut steps = steps.into_iter();
    let mut b = Browser::new(start, share, host);
    let mut log = Vec::new();
    let started = Instant::now();
    let deadline = started + timeout;
    b.take_requests();
    b.handle(Event::Welcome { version: VERSION, width: screen.0, height: screen.1 })?;
    b.handle(Event::Focus { id: WINDOW, focused: true })?;
    let mut last_change = Instant::now();
    let mut title = String::new();
    loop {
        b.tick(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX));
        b.pump();
        for r in b.take_requests() {
            match r {
                Request::Commit { serial, .. } => {
                    last_change = Instant::now();
                    b.handle(Event::Done { id: WINDOW, serial })?;
                }
                Request::SetTitle { title: t, .. } => title = t,
                _ => {}
            }
        }
        for line in b.take_log() {
            if line.starts_with("failed: ") {
                log.push(line);
                return Err(log.join("\n"));
            }
            log.push(line);
        }
        let now = Instant::now();
        if b.settled() && now.duration_since(last_change) >= quiet {
            match steps.next() {
                Some(Step::Go(a)) => b.go(&a),
                Some(Step::NewTab(a)) => {
                    b.new_tab(&a).ok_or("too many tabs")?;
                }
                Some(Step::Panes(n)) => b.set_panes(n),
                None => break,
            }
            continue;
        }
        if now > deadline {
            return Err(format!("timed out after {timeout:?}; log:\n{}", log.join("\n")));
        }
        if let Some(w) = wake {
            w.drain();
        }
        std::thread::sleep(Duration::from_millis(if b.busy() { 2 } else { 10 }));
    }
    let image = b.image(WINDOW).ok_or("no window")?.clone();
    Ok(Shot { image, title, log })
}

/// `img` as a binary PPM (P6).
pub fn ppm(img: &Image) -> Vec<u8> {
    let mut out = format!("P6\n{} {}\n255\n", img.width(), img.height()).into_bytes();
    out.reserve(img.pixels().len() * 3);
    for &p in img.pixels() {
        out.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
    }
    out
}

/// The SHA-256 of `bytes`, in hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_engine::TestHost;

    fn render(script: &[&str]) -> Result<Shot, String> {
        let s: Vec<String> = script.iter().map(|s| s.to_string()).collect();
        run_headless(Box::new(TestHost), None, &s, "/x", (1280, 800), Duration::ZERO, Duration::from_secs(5))
    }

    #[test]
    fn headless_is_deterministic() {
        let shot = || render(&["sovereign:start"]).expect("shot");
        let (a, b) = (shot(), shot());
        assert_eq!(a.image.pixels(), b.image.pixels());
        assert_eq!((a.image.width(), a.image.height()), (1024, 640));
        assert_eq!(a.title, "Test page: start.html - Sovereign Browser");
        assert!(a.log.iter().any(|l| l.starts_with("shown sovereign:start")), "{:?}", a.log);
        // A second address is typed after the first was shown: history.
        let c = render(&["sovereign:start", "sovereign:next"]).expect("two");
        assert_eq!(c.title, "Test page: next.html - Sovereign Browser");
        assert!(c.log.iter().any(|l| l.starts_with("shown sovereign:next")), "{:?}", c.log);
        assert_ne!(c.image.pixels(), a.image.pixels());
        // A new tab and two panes.
        let d = render(&["sovereign:start", "+sovereign:next", "@panes=2"]).expect("tabs");
        assert!(d.log.iter().any(|l| l == "panes 2"), "{:?}", d.log);
        assert_ne!(d.image.pixels(), c.image.pixels());
        assert_eq!(
            d.image.pixels(),
            render(&["sovereign:start", "+sovereign:next", "@panes=2"]).expect("again").image.pixels()
        );
        assert!(render(&["sovereign:start", "@panes=4"]).is_err());
        assert_eq!(Step::parse("@panes=3"), Ok(Step::Panes(3)));
        assert!(Step::parse("@nope").is_err());
        let p = ppm(&a.image);
        assert!(p.starts_with(b"P6\n1024 640\n255\n"));
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn waker_wakes() {
        let (w, s) = wake_pair().expect("pair");
        let w2 = w.clone();
        std::thread::spawn(move || w2.wake()).join().expect("thread");
        let mut p = Poller::new().expect("epoll");
        p.add(&s.0, 7).expect("add");
        assert_eq!(p.wait(Some(Duration::from_secs(1))).expect("wait"), [7]);
        s.drain();
        assert!(p.wait(Some(Duration::from_millis(10))).expect("wait").is_empty());
        w.wake();
    }
}
