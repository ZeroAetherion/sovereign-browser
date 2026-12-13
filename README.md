# Sovereign Browser

A zero-bloat Rust browser shell on [Servo](https://servo.org) for Sovereign OS.

- **Licence:** MPL-2.0 for the whole repository (see `LICENSE`), matching Servo.
- **Builds:** locally, with a compile cache. SpiderMonkey is built once into an archive (`MOZJS_CREATE_ARCHIVE`), and later builds link that archive (`MOZJS_ARCHIVE`). Releases are pinned static binaries with a manifest and SBOM. Sovereign OS fetches one by hash (`cargo xtask fetch-browser`), so its CI never compiles Servo or SpiderMonkey.
- **Desktop path (Phase 4):** a `WebEngine` trait, rendered in software into `sovereign-wire` v3 surfaces, ready for Vulkan/GSP later.
- **Network:** through `sovereign-netd` (`sovereign-net`). The Popcorn kernel has no `AF_INET` sockets, and TLS runs in the browser's own process.

Status: the feasibility spike, see `docs/spike.md`.
