// Copyright (c) 2026 Bobby "Zero" Spicer
// SPDX-License-Identifier: MPL-2.0

//! What the address bar accepts, and the browser's own pages.
//!
//! The browser has no search engine (zero bloat): text is either an
//! address or it is refused. A bare host name becomes `https://`, a bare
//! IPv4 address or `localhost` `http://` (LAN devices rarely have
//! certificates).
//!
//! `sovereign:NAME` pages are files the browser ships in
//! `<share>/pages/NAME.html` (`/usr/share/sovereign-browser` on Sovereign
//! OS): [`resolve`] turns the short form into the `file:` URL the engine
//! loads, [`display`] turns it back for the address bar.

use std::net::Ipv4Addr;

/// Where the browser's files are on Sovereign OS.
pub const SHARE: &str = "/usr/share/sovereign-browser";
/// The page a new window opens.
pub const START: &str = "sovereign:start";
/// Schemes taken as they are.
const SCHEMES: [&str; 7] = ["http://", "https://", "file://", "about:", "data:", "sovereign:", "view-source:"];

/// The URL for what was typed, or why it is not an address.
pub fn normalise(typed: &str) -> Result<String, String> {
    let t = typed.trim();
    if t.is_empty() {
        return Err("type an address".into());
    }
    if SCHEMES.iter().any(|s| t.len() >= s.len() && t[..s.len()].eq_ignore_ascii_case(s)) {
        return Ok(t.to_string());
    }
    if t.contains(char::is_whitespace) {
        return Err(format!("not an address: {t} (the browser has no search engine)"));
    }
    let host = t.split(['/', '?', '#']).next().unwrap_or(t);
    let name = host.rsplit_once(':').filter(|(_, p)| p.parse::<u16>().is_ok()).map_or(host, |(h, _)| h);
    if name.is_empty() {
        return Err(format!("not an address: {t}"));
    }
    if name.eq_ignore_ascii_case("localhost") || name.parse::<Ipv4Addr>().is_ok() {
        return Ok(format!("http://{t}"));
    }
    let label = |l: &str| !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if name.contains('.') && name.split('.').all(label) {
        return Ok(format!("https://{t}"));
    }
    Err(format!("not an address: {t} (the browser has no search engine)"))
}

/// The `file:` URL for a `sovereign:` page under `share`; other URLs as
/// they are.
pub fn resolve(url: &str, share: &str) -> String {
    match url.strip_prefix("sovereign:") {
        Some(name) if !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') => {
            format!("file://{share}/pages/{name}.html")
        }
        _ => url.to_string(),
    }
}

/// What the address bar shows for `url`: the short form of the browser's
/// own pages.
pub fn display(url: &str, share: &str) -> String {
    let prefix = format!("file://{share}/pages/");
    match url.strip_prefix(&prefix).and_then(|n| n.strip_suffix(".html")) {
        Some(name) if !name.contains('/') => format!("sovereign:{name}"),
        _ => url.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(normalise("example.com").as_deref(), Ok("https://example.com"));
        assert_eq!(normalise("  example.com/a b").ok(), None);
        assert_eq!(normalise("Example.org/path?q=1").as_deref(), Ok("https://Example.org/path?q=1"));
        assert_eq!(normalise("10.0.2.102:8080/x").as_deref(), Ok("http://10.0.2.102:8080/x"));
        assert_eq!(normalise("localhost:3000").as_deref(), Ok("http://localhost:3000"));
        assert_eq!(normalise("HTTPS://servo.org").as_deref(), Ok("HTTPS://servo.org"));
        assert_eq!(normalise("about:blank").as_deref(), Ok("about:blank"));
        assert_eq!(normalise("sovereign:start").as_deref(), Ok("sovereign:start"));
        assert!(normalise("rust programming").is_err());
        assert!(normalise("intranet").is_err());
        assert!(normalise("").is_err());
        assert!(normalise("a..b").is_err());
    }

    #[test]
    fn own_pages() {
        assert_eq!(resolve(START, SHARE), "file:///usr/share/sovereign-browser/pages/start.html");
        assert_eq!(display("file:///usr/share/sovereign-browser/pages/start.html", SHARE), START);
        assert_eq!(resolve("sovereign:../etc", SHARE), "sovereign:../etc");
        assert_eq!(
            display("file:///usr/share/sovereign-browser/pages/a/b.html", SHARE),
            "file:///usr/share/sovereign-browser/pages/a/b.html"
        );
        assert_eq!(resolve("https://x.org", SHARE), "https://x.org");
    }
}
