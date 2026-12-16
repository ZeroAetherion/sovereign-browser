// Copyright (c) 2026 Bobby "Zero" Spicer
// SPDX-License-Identifier: MPL-2.0

//! The in-browser ad and tracker filter: the second level of blocking.
//!
//! The first is `gabriel-net-angel`'s DNS sinkhole, which refuses the
//! names on `sovereign_net::blocklist` for every program. The browser
//! checks each request before it leaves (`WebViewDelegate::load_web_resource`
//! in the Servo port) against the same list, and also cancels known ad
//! paths on other sites (`/pagead/`, `/prebid`, ...), which DNS cannot
//! see. A blocked request fails like a network error; the tab counts it.

use sovereign_net::blocklist;

/// Why a request for `url` from a page at `page_url` (`None`: a page the
/// person navigates to) is blocked, if it is. Only `http`/`https`
/// requests are checked.
pub fn verdict(url: &str, page_url: Option<&str>) -> Option<(String, String)> {
    let (host, path) = split(url)?;
    let page = page_url.and_then(split).map(|(h, _)| h);
    blocklist::browser_verdict(&host, &path, page.as_deref()).map(|why| (host, why))
}

/// Why a request for the loopback address `url` is refused, if it is
/// (`sovereign_bridge::session::loopback_load`): `main`: for the
/// top-level page (`get`: not a form post; `referrer`: where it came
/// from); else embedded in the page at `page_url`.
pub fn loopback(
    url: &str,
    main: bool,
    get: bool,
    referrer: Option<&str>,
    page_url: Option<&str>,
) -> Option<(String, String)> {
    use sovereign_bridge::session::{Load, Verdict, loopback_load};
    let load = if main { Load::TopLevel { from: referrer, get } } else { Load::Embedded { from: page_url } };
    if loopback_load(url, load) != Verdict::Refused {
        return None;
    }
    let host = split(url).map_or_else(|| "loopback".into(), |(h, _)| h);
    let why = if main {
        "loopback: a web page cannot post to this machine"
    } else {
        "loopback: a web page cannot load from this machine"
    };
    Some((host, why.into()))
}

/// The host (lower case, no port, no brackets) and path of an `http(s)`
/// URL.
fn split(url: &str) -> Option<(String, String)> {
    let lower = url.get(..8)?.to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &url[8..]
    } else if lower.starts_with("http://") {
        &url[7..]
    } else {
        return None;
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host.rsplit_once(':').filter(|(_, p)| p.bytes().all(|b| b.is_ascii_digit())).map_or(host, |(h, _)| h),
    };
    let path = rest[end..].split('#').next().unwrap_or("");
    (!host.is_empty()).then(|| (host.to_ascii_lowercase(), if path.is_empty() { "/".into() } else { path.into() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verdicts() {
        let (host, why) =
            verdict("https://securepubads.g.doubleclick.net/tag/js/gpt.js", Some("https://news.example/"))
                .expect("blocked");
        assert_eq!(
            (host.as_str(), why.as_str()),
            ("securepubads.g.doubleclick.net", "ad/tracker blocklist (doubleclick.net)")
        );
        assert!(verdict("https://www.google-analytics.com/analytics.js", None).is_some(), "listed hosts always");
        assert_eq!(
            verdict("https://cdn.other.example/pagead/show.js?x=1", Some("https://news.example/a")).map(|v| v.1),
            Some("third-party ad path (/pagead/)".into())
        );
        assert_eq!(
            verdict("https://news.example/pagead/own.js", Some("https://www.news.example/")),
            None,
            "first party"
        );
        assert_eq!(verdict("https://news.example/", None), None);
        assert_eq!(verdict("file:///usr/share/x.html", None), None);
        assert_eq!(
            verdict("HTTP://User@Ads.Doubleclick.NET:8080/x", None).map(|v| v.0),
            Some("ads.doubleclick.net".into())
        );
        assert_eq!(split("http://[::1]:8085/?a"), Some(("::1".into(), "/?a".into())));
    }

    #[test]
    fn loopback_only_for_the_top_level_page() {
        let cb = "http://localhost:43117/callback?code=c&state=s";
        let web = Some("https://news.example/");
        // claude's sign-in: the provider redirects the tab to the program.
        assert_eq!(loopback(cb, true, true, Some("https://claude.com/"), None), None);
        assert_eq!(loopback(cb, true, true, None, None), None);
        // A web page posting there, embedding it, fetching it.
        assert_eq!(
            loopback(cb, true, false, web, None),
            Some(("localhost".into(), "loopback: a web page cannot post to this machine".into()))
        );
        assert_eq!(
            loopback("http://127.0.0.1:9/pixel.png", false, true, None, web),
            Some(("127.0.0.1".into(), "loopback: a web page cannot load from this machine".into()))
        );
        // The program's own page, and everything not on loopback.
        assert_eq!(
            loopback("http://localhost:43117/app.css", false, true, None, Some("http://localhost:43117/")),
            None
        );
        assert_eq!(loopback("https://news.example/x.js", false, true, None, web), None);
        assert_eq!(split("http://"), None);
    }
}
