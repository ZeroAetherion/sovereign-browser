# Building and releasing Sovereign Browser

Everything runs as your user; nothing needs root.

## Toolchains

- **Rust:** `rust-toolchain.toml` (Servo's 1.99.1 with the musl target).
- **Zig:** `ZIG_VERSION` in `tools/pins.sh`. It is the C/C++ compiler, and supplies musl, libc++ and compiler-rt.
- **cargo-zigbuild:** wraps cargo with Zig.

`tools/env.sh` puts the toolchains on `PATH` and sets the flags: static CRT, `--cfg ohos_mock` for the font backend, and mio's pipe waker.

## Build

```sh
tools/build.sh
```

`tools/build.sh` does the following:

1. Runs `tools/prepare.sh`. That script fetches the pinned Servo commit into `third_party/servo` (or uses `SERVO_SOURCE`, a local mirror) and applies `patches/servo-*.patch`. It also checks and patches `mozjs_sys` into `third_party/mozjs_sys` and links `port/` in as `ports/sovereign-browser`.
2. Compiles SpiderMonkey from source once, into `.cache/mozjs/`. Later builds link that archive (`MOZJS_ARCHIVE`).
3. Runs `cargo zigbuild --release --locked`. The result is `target/servo/x86_64-unknown-linux-musl/release/sovereign-browser`, a static ELF64.

The default release profile is kept on purpose: no `panic=abort`, nothing stripped from SpiderMonkey (ICU/`Intl` stays).

### Against a local Sovereign OS checkout

The workspace pins its Sovereign OS crates to a commit. Before that commit is pushed, a development build can use a local checkout instead:

```sh
SOVEREIGN_OS_DIR=/path/to/sovereign-os UNLOCKED=1 sh -c 'IFS="
"; tools/build.sh $(sh tools/local-os.sh)'
```

`tools/local-os.sh` turns `SOVEREIGN_OS_DIR` into cargo `--config` patches. `tools/release.sh` honours the same variable and marks the MANIFEST and SBOM "development build, not reproducible". A published release is always built from the pinned commit.

## Release

```sh
tools/release.sh
```

This writes `dist/<tag>/` and copies it to `~/.cache/sovereign-browser/<tag>/`. The directory holds:

- **Flat assets:** the binary, the DejaVu fonts (checked against `DEJAVU_SHA256`) and the pages.
- **`LICENSES.txt`:** the licence texts.
- **`LICENSE`, `NOTICE`, `LICENSING.md`, `TRADEMARKS.md`:** the project's own legal files, copied from the repository (releases after v0.2.0; v0.2.0 does not have them).
- **`sbom.spdx.json`:** SPDX 2.3. It lists every Rust package of the normal dependency graph and every native C/C++ component, and names the binary's SHA-256.
- **`MANIFEST`:** `sha256  size  install-path` per file, plus the sources (this tree's content hash, the Servo commit, `mozjs_sys`, DejaVu, Zig).

The release fails on a native crate it does not know. The licences must stay within Sovereign OS's browser exception: permissive licences plus MPL-2.0, FTL, blessing, Unlicense and the DejaVu licence. GPL, LGPL and AGPL are never allowed.

Sovereign OS pins the MANIFEST's SHA-256 (`xtask/src/browser.rs`) and verifies every file against it (`cargo xtask fetch-browser`). Publishing is a GitHub release of the same assets:

```sh
gh release create <tag> dist/<tag>/* --repo ZeroAetherion/sovereign-browser
```

## Running it on the host

```sh
SOVEREIGN_BROWSER_SHARE=<dir with pages/ and fonts/> SOVEREIGN_NET_SOCKET=<net angel socket> \
  sovereign-browser --headless --out page.ppm --screen 1280x800 sovereign:start
```

Without a net angel on `SOVEREIGN_NET_SOCKET` (default `sovereign/net-1`), every network load fails with an error page. Nothing reaches the network any other way. For a net angel stand-in that uses the host's TCP, see `shell/examples/net-angel-host.rs`.
