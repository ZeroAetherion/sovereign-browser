# Sovereign Browser

A zero-bloat Rust browser shell on [Servo](https://servo.org) for Sovereign OS.

- **Licence:** MPL-2.0 for the whole repository (see `LICENSE`), matching Servo.
- **Builds:** locally, with a compile cache. SpiderMonkey is built once into an archive (`MOZJS_CREATE_ARCHIVE`), and later builds link that archive (`MOZJS_ARCHIVE`). Releases are pinned static binaries with a manifest and SBOM. Sovereign OS fetches one by hash (`cargo xtask fetch-browser`), so its CI never compiles Servo or SpiderMonkey.
- **Desktop path (Phase 4):** a `WebEngine` trait, rendered in software into `sovereign-wire` v3 surfaces, ready for Vulkan/GSP later.
- **Network:** through `sovereign-netd` (`sovereign-net`). The Popcorn kernel has no `AF_INET` sockets, and TLS runs in the browser's own process.

## Status

Release **v0.1.0** (Phase 4 milestone 3) is a static musl binary of Servo
with SWGL. It renders into a Sovereign OS window (toolbar, address bar,
`sovereign:start`), fetches pages through `sovereign-netd` with TLS 1.3
in its own process, and renders headless for tests. Sovereign OS pins this
release by its MANIFEST's SHA-256 and checks it in CI by rendering on the
host.

On the guest it cannot start yet: Popcorn's `execve` refuses programs over
64 MiB and loads every page up front (PUI-20, Zero19-85/Popcorn#21). The
browser is not cut down to fit: the kernel gets fixed. WebAssembly stays
off until fault signals reach user handlers (Zero19-85/Popcorn#19).

## Layout

- `shell/`: the engine-independent browser.
  - the `WebEngine` trait;
  - the window state machine on `sovereign-wire`;
  - a deterministic test engine;
  - the netd client;
  - safe Rust only.
- `port/`: the `sovereign-browser` binary, which is Servo behind `WebEngine`.
  It builds inside the pinned Servo tree as `ports/sovereign-browser`.
- `patches/`: the patches applied to the pinned Servo and `mozjs_sys`.
- `pages/`: `sovereign:` pages (start, network test).
- `tools/`: pins, preparation, build and release (see `docs/building.md`).
- `docs/spike.md`: the feasibility spike.
