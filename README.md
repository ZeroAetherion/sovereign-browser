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

Version **v0.5.0** (Sovereign OS Phase 5 M1) follows the third 9800X3D run:

- **For claude.ai:** the CSS Font Loading API (`FontFace`,
  `document.fonts`) and IndexedDB are on (Servo implements both behind
  prefs). Signed in, claude.ai's app shell threw `FontFace is not
  defined` and `document.fonts.add is not a function` and found no
  `indexedDB`, then showed "Couldn't load this page". Whether the signed-in
  page now loads is still to be checked on the 9800X3D. IndexedDB lives in
  a temporary directory: nothing outlives the browser.
- **Address bar selection:** a click on the bar, `Ctrl+L` or a new tab
  selects the whole address, so one keystroke replaces it; a double click
  selects a word, a triple click all; `Ctrl+A`, Shift+arrows, `Ctrl+X`.
- **Dark chrome in layers:** a darker tab strip, the focused tab lifted
  to the toolbar's shade with rounded top corners, a rounded address pill,
  thin anti-aliased back/forward/reload icons. The tab layout button left
  the toolbar (`Ctrl+B` still switches to the vertical strip).
- **Quieter console log:** page console lines lose the query and fragment
  of every address in them before they reach the log.

Release **v0.4.0** (Sovereign OS Phase 5 M1) fixed what
the first bare-metal runs found in everyday browsing:

- **Tabs on top:** a tab row above the toolbar by default, each tab with
  a close button (×, or a middle click) and `+` at the end; `Ctrl+B`
  switches to the vertical strip, which has the same buttons. Closing the
  last tab (× or `Ctrl+W`) closes the window, as other browsers do.
- **New windows as tabs:** `target="_blank"` links and `window.open`
  popups (a provider's sign-in window) open as a tab right after their
  opener, through Servo's auxiliary `WebView`, so `window.opener` and
  `postMessage` work. A page may open one only within 5 s of a click or
  key in its tab; other popups are blocked and logged. `window.close()`
  closes the tab.
- **Clicks after shortcuts:** a page is told every key it saw go down
  is up when it loses the keyboard, and never sees the release of a key
  it did not see go down. Before, Ctrl+L or Ctrl+W left Ctrl down in the
  page, so every later click was a Ctrl+click (a new window, refused
  before this release): the dead links of the first bare-metal runs.
- **Resizing:** the window follows the compositor's maximize, restore and
  edge drags. A burst of sizes is applied once, the old frame is shown at
  the new size at once, and hidden tabs are resized only when they show.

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
`+ADDRESS`, `@panes=N`, `@click=X,Y`, `@close=N`, `@size=WxH` and `@ctrl=K`), and Sovereign OS pins the release by its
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
