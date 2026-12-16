# Sovereign Browser

A zero-bloat Rust browser shell on [Servo](https://servo.org) for Sovereign OS.

Created by Bobby "Zero" Spicer.

> **License:** Sovereign Browser is `MPL-2.0`, the same license as Servo: the verbatim text is in
> **[LICENSE](LICENSE)**, and **[LICENSING.md](LICENSING.md)** explains what it means for forks,
> binaries and future `MIT OR Apache-2.0` SDK crates. No GPL code is compiled into the binary.
> Third-party attributions (Servo, SpiderMonkey, `sovereign-net`) are in **[NOTICE](NOTICE)**.
> The names Sovereign Browser, Sovereign OS, Aetherion and the Runic Logo are not licensed: modified
> versions must be renamed, see **[TRADEMARKS.md](TRADEMARKS.md)**.

- **Builds:** locally, with a compile cache. SpiderMonkey is built once into an archive (`MOZJS_CREATE_ARCHIVE`), and later builds link that archive (`MOZJS_ARCHIVE`). Releases are pinned static binaries with a manifest and SBOM. Sovereign OS fetches one by hash (`cargo xtask fetch-browser`), so its CI never compiles Servo or SpiderMonkey.
- **Desktop path (Phase 4):** a `WebEngine` trait, rendered in software into `sovereign-wire` v3 surfaces, ready for Vulkan/GSP later.
- **Network:** through `gabriel-net-angel` (`sovereign-net`). The Aetherion kernel has no `AF_INET` sockets, and TLS runs in the browser's own process.

## Status

Release **v0.3.0** (Sovereign OS Phase 5 M1) lets programs open addresses
in the browser, so `claude auth login` can sign in through it:

- **Open for a program:** `sovereign-browser --open URL` starts on an
  address, and `app.browser.open` on `/dev/aetherion-bus` opens one in a
  new tab of the running browser and raises its window. It is answered
  only for `/bin/sovereign-shell`, which serves programs through its
  `app.session.open_url` (asked by Sovereign OS's `xdg-open`). Only
  `http` and `https` addresses are opened.
- **Top-level-only loopback:** a loopback address (`localhost`,
  `*.localhost`, `127.0.0.0/8`, `[::1]`) loads when it is typed, opened or
  reached by a top-level GET, as a command-line program's sign-in
  redirect is. A web page cannot post a form to this machine or embed
  anything from it (`sovereign_bridge::session::loopback_load`,
  `shell/src/filter.rs`).
- **Sign-in capture only for Sovereign AI:** a loopback redirect is kept
  (never loaded) only in a tab Sovereign AI opened for its own sign-in,
  and only when its `state` matches; every other redirect, `claude`'s
  included, loads normally.
- **Address bar clipboard:** `Ctrl+C` copies the address, `Ctrl+V` or
  `Shift+Insert` pastes one line (`sovereign-wire` v4).
- **No queries in logs:** addresses are logged cut at `?` and `#`, so no
  sign-in `code` or `state` reaches a log.

Release **v0.2.0** (Phase 4 milestone 4) added, on the same static musl
Servo with SWGL:

- **Tabs and panes:** a collapsible vertical tab strip (`Ctrl+B`), tabs
  (`Ctrl+T`, `Ctrl+W`, `Ctrl+Tab`), and one, two or three columns
  (`Ctrl+Shift+1/2/3`, `F6` to move between them). Hidden tabs beyond the
  two shown last sleep: their engine (a Servo `WebView`) is dropped and
  they load again when shown.
- **Two-level ad and tracker blocking:** `gabriel-net-angel` sinkholes the
  names on `sovereign_net::blocklist` at DNS for every program; the
  browser cancels requests to the same list, and known ad paths on other
  sites, before they leave (`shell/src/filter.rs`).
- **Sign-in redirect capture:** an OAuth redirect to a loopback address
  (`http://127.0.0.1:8085/?state=...&code=...`) is never loaded. The browser
  keeps it, shows `sovereign:signin`, and hands it to Sovereign AI, which
  collects it by its `state` over `app.ai.browser.redirect` (since v0.3.0
  only in the tab Sovereign AI opened for that sign-in).
- **The assistant's bridge:** `app.ai.browser.{status,read,open,redirect}`
  on `/dev/aetherion-bus`, answered only for `/bin/sovereign-ai` (checked
  by `/proc/PID/exe`). Page text goes back as untrusted data. Opening an
  address is Tier 2: it waits for the person's approval at Michael's gate
  in Sovereign OS.

It renders headless for tests (`--headless`, with script steps
`+ADDRESS` and `@panes=N`), and Sovereign OS pins the release by its
MANIFEST's SHA-256 and compares it with host renders in CI. WebAssembly
stays off for now.

## Layout

- `shell/`: the engine-independent browser.
  - the `WebEngine` and `EngineHost` traits;
  - the window state machine on `sovereign-wire` (tabs, panes, the
    assistant's calls);
  - the in-browser request filter;
  - a deterministic test engine;
  - the net angel client;
  - safe Rust only.
- `port/`: the `sovereign-browser` binary, which is Servo behind `WebEngine`.
  It builds inside the pinned Servo tree as `ports/sovereign-browser`.
- `patches/`: the patches applied to the pinned Servo and `mozjs_sys`.
- `pages/`: `sovereign:` pages (start, network test, sign-in received).
- `tools/`: pins, preparation, build and release (see `docs/building.md`).
- `docs/spike.md`: the feasibility spike.
