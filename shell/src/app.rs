//! The browser's two ways to run an engine.
//!
//! * [`run_desktop`]: a window on the Sovereign OS desktop. One `epoll`
//!   loop watches the compositor's socket and a wake-up socket pair that
//!   the engine's threads write to ([`Waker`]); every turn pumps the
//!   engine on this thread and commits what changed.
//! * [`run_headless`]: no compositor. The same [`Browser`] window is fed a
//!   screen size and answered at once, until the page has been shown and
//!   stayed unchanged for a moment; the window image is the result. The
//!   smoke test renders its reference frames this way on the build host,
//!   with the same pinned binary the image ships.

use std::io::Write;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use sovereign_client::Connection;
use sovereign_gfx::Image;
use sovereign_sdk::poll::Poller;
use sovereign_sdk::unix::Stream;
use sovereign_wire::{Event, Request, VERSION};

use crate::browser::{Browser, WINDOW};
use crate::engine::WebEngine;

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
/// How often a busy engine (loading, animating) is pumped without a
/// wake-up.
const BUSY_TICK: Duration = Duration::from_millis(16);
/// How often an idle engine is pumped anyway.
const IDLE_TICK: Duration = Duration::from_millis(250);

fn flush(conn: &mut Connection, b: &mut Browser) -> Result<(), String> {
    let reqs = b.take_requests();
    conn.send(reqs, |id| b.image(id))
}

/// Run `engine` in a desktop window that opens `start`, until the window
/// closes or the compositor goes away.
pub fn run_desktop(engine: &mut dyn WebEngine, wake: &WakeSource, start: &str, share: &str) -> Result<(), String> {
    let mut conn = Connection::connect(Duration::from_secs(5))?;
    let mut b = Browser::new(start, share);
    flush(&mut conn, &mut b)?;
    let mut poller = Poller::new().map_err(|e| format!("epoll: {e}"))?;
    conn.watch(&poller, COMPOSITOR)?;
    poller.add(&wake.0, WAKE).map_err(|e| format!("epoll: {e}"))?;
    loop {
        let tick = if engine.busy() { BUSY_TICK } else { IDLE_TICK };
        let ready = poller.wait(Some(tick)).map_err(|e| format!("epoll: {e}"))?;
        if ready.contains(&WAKE) {
            wake.drain();
        }
        if ready.contains(&COMPOSITOR) {
            let Some(events) = conn.recv()? else {
                log!("the compositor closed the connection");
                return Ok(());
            };
            for ev in events {
                b.handle(ev, engine)?;
            }
            if b.closed() {
                for line in b.take_log() {
                    log!("{line}");
                }
                log!("window closed");
                return Ok(());
            }
        }
        b.pump(engine);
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

/// Render `addresses` in a window as the desktop on a `screen` would open
/// it, without a compositor: the first opens the window, each next one is
/// typed into the address bar once the one before has been shown; the
/// result is the window when the last page has been shown and no new frame
/// came for `quiet` (at most `timeout` in all).
pub fn run_headless(
    engine: &mut dyn WebEngine,
    wake: Option<&WakeSource>,
    addresses: &[String],
    share: &str,
    screen: (u32, u32),
    quiet: Duration,
    timeout: Duration,
) -> Result<Shot, String> {
    let (start, then) = addresses.split_first().ok_or("no address")?;
    let mut then = then.iter();
    let mut b = Browser::new(start, share);
    let mut log = Vec::new();
    let deadline = Instant::now() + timeout;
    b.take_requests();
    b.handle(Event::Welcome { version: VERSION, width: screen.0, height: screen.1 }, engine)?;
    b.handle(Event::Focus { id: WINDOW, focused: true }, engine)?;
    let mut shown = false;
    let mut last_change = Instant::now();
    let mut title = String::new();
    loop {
        b.pump(engine);
        for r in b.take_requests() {
            match r {
                Request::Commit { serial, .. } => {
                    last_change = Instant::now();
                    b.handle(Event::Done { id: WINDOW, serial }, engine)?;
                }
                Request::SetTitle { title: t, .. } => title = t,
                _ => {}
            }
        }
        for line in b.take_log() {
            shown |= line.starts_with("shown ");
            if line.starts_with("failed: ") {
                log.push(line);
                return Err(log.join("\n"));
            }
            log.push(line);
        }
        let now = Instant::now();
        if shown && now.duration_since(last_change) >= quiet {
            match then.next() {
                Some(next) => {
                    b.go(next, engine);
                    shown = false;
                    continue;
                }
                None => break,
            }
        }
        if now > deadline {
            return Err(format!("timed out after {timeout:?} (shown: {shown}); log:\n{}", log.join("\n")));
        }
        if let Some(w) = wake {
            w.drain();
        }
        std::thread::sleep(Duration::from_millis(if engine.busy() { 2 } else { 10 }));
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
    use crate::test_engine::TestEngine;

    #[test]
    fn headless_is_deterministic() {
        let shot = || {
            let mut e = TestEngine::new();
            let a = ["sovereign:start".to_string()];
            run_headless(&mut e, None, &a, "/x", (1280, 800), Duration::ZERO, Duration::from_secs(5)).expect("shot")
        };
        let (a, b) = (shot(), shot());
        assert_eq!(a.image.pixels(), b.image.pixels());
        assert_eq!((a.image.width(), a.image.height()), (1024, 640));
        assert_eq!(a.title, "Test page: start.html - Sovereign Browser");
        assert!(a.log.iter().any(|l| l.starts_with("shown sovereign:start")), "{:?}", a.log);
        // A second address is typed after the first was shown: history.
        let mut e = TestEngine::new();
        let two = ["sovereign:start".to_string(), "sovereign:next".to_string()];
        let c =
            run_headless(&mut e, None, &two, "/x", (1280, 800), Duration::ZERO, Duration::from_secs(5)).expect("two");
        assert_eq!(c.title, "Test page: next.html - Sovereign Browser");
        assert!(c.log.iter().any(|l| l.starts_with("shown sovereign:next")), "{:?}", c.log);
        assert_ne!(c.image.pixels(), a.image.pixels());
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
