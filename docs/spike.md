# Spike: Servo as a Popcorn program

**Question.** Can Servo run on Sovereign OS (Popcorn v3.2.1's Linux personality)? Specifically: as a static x86_64 musl ELF, rendered in software into a `sovereign-wire` v3 surface, with its network through `sovereign-netd`. What has to change in Servo, in its build and in the kernel?

**Servo audited:** `servo/servo` main at `de7fce6e` (2026-12-13). It uses Rust 1.99.1 (its own `rust-toolchain.toml`), mozjs_sys 153.8.0, surfman 0.14.0, webrender 0.70.1, mio 1.2.5.

## Source audit (done)

| Area | Finding | Consequence |
|---|---|---|
| GL / rendering | `SoftwareRenderingContext` (`components/shared/paint/rendering_context.rs`) uses surfman's software adapter. On Linux, surfman's EGL backends load `libEGL.so` with `dlopen` (`surfman/src/egl/...`). | Not possible in a static musl binary, and Popcorn has no Mesa. |
| GL, way out 1 | The `RenderingContext` trait is public: an embedder supplies `gleam_gl_api()` / `glow_gl_api()`, `make_current`, `present`, `read_to_image`. WebRender 0.70.1 has `sw_compositor = ["swgl"]`: SWGL, Firefox's CPU OpenGL, which needs no EGL. | **Preferred:** our own `SwglRenderingContext`, a CPU GL linked statically, read back into the wire surface. WebGL stays off until a `glow` context exists over SWGL. |
| GL, way out 2 | Popcorn's ELF loader accepts `ET_DYN` with `PT_INTERP` (`/lib/ld-musl-x86_64.so.1`). | Fallback: a dynamic musl build plus Mesa llvmpipe on the image. It is big, and the image would gain a C runtime. |
| JS engine | mozjs_sys builds from source, or links a prebuilt archive (`MOZJS_ARCHIVE`); `MOZJS_CREATE_ARCHIVE` writes one. | The compile cache: build SpiderMonkey once per mozjs version and target, then reuse it. |
| JS faults | SpiderMonkey catches WebAssembly out-of-bounds accesses with `SIGSEGV`/`SIGBUS` handlers. Popcorn accepts the handler but never calls it (PUI-18, ZeroAetherion/Aetherion#19). | Until that is fixed, build SpiderMonkey with WebAssembly signal handling off (explicit bounds checks), or WebAssembly off. To be confirmed in the build. |
| Event loop | mio's Linux waker is an `eventfd` (Popcorn: `ENOSYS`, PUI-17, ZeroAetherion/Aetherion#18). mio has an opt-in `--cfg mio_unsupported_force_waker_pipe`. | Interim: build with that cfg. |
| Network | hyper 1 + hyper-util + hyper-rustls; rustls with `aws-lc-rs` (C). Popcorn has no `AF_INET`. | A custom connector over `sovereign-net` (Resolve/Connect through netd), with TLS in process. The crypto provider is `aws-lc-rs`, or `rustls-rustcrypto` as in Sovereign OS. |
| Media | GStreamer by default. | Build with `media-dummy` (no GStreamer). |
| Fonts | `yeslogic-fontconfig-sys`, `freetype-sys`, harfbuzz. | Link statically (C, inside the browser exception). Fonts are shipped on the image. |
| IPC | `ipc-channel` 0.23 (Unix sockets, `SCM_RIGHTS`, memfd). | Run single-process first (`force-inprocess`, as Servo's OHOS port does). |

## Host build (done, 2026-12-13): go

No packages were installed with `sudo`: the toolchains are user-level under `~/.local/sovereign-tools` (LLVM 23.1.7, CMake 4.5.1, Ninja 1.13.2, Zig 0.17.1 for `cargo-zigbuild`, zlib 1.4 headers). `spike/env.sh` sets them up and `spike/build-musl.sh` runs the static build.

The spike is `spike/sovereign-spike` (an embedder in Servo's `ports/`, about 300 lines). It loads one URL with an `SwglRenderingContext` (SWGL from WebRender 0.70, no surfman and no EGL), takes a screenshot and writes a PPM. The test page `spike/test.html` has a CSS grid, rounded and shadowed cards, an inline SVG and a script that writes its result into the page and to the console.

| Step | Result |
|---|---|
| 1. glibc baseline (prebuilt SpiderMonkey) | Builds in about 1.5 min. 800x600 in 0.06 s, 4 frames, renderer "Software WebRender", console `spike script done 500500`. The picture is correct. |
| 2. static musl, SpiderMonkey from source | Builds in 3.5 min after the dependencies. `ELF 64-bit, statically linked`: no `PT_INTERP`, no dynamic section, no RWX segment. SpiderMonkey archive: `libmozjs-x86_64-unknown-linux-musl.tar.gz`, 17 MB (`libjs_static.a`, 71 MB). |
| 3. SWGL instead of surfman | Done in steps 1 and 2: the static binary loads no shared object, and its frame is **byte for byte the glibc frame**. |
| 4. without `eventfd`/`timerfd`/fault handlers | The run makes no `eventfd2`, `timerfd_*`, `signalfd` or `inotify_*` call (mio's pipe waker). Handlers are installed for SIGSEGV, SIGBUS, SIGILL and SIGPIPE (Rust std's stack guard, and SpiderMonkey's). On Popcorn they never run (PUI-18): a fault kills the process exactly as it would without them. Pages work; a WebAssembly trap would kill the browser instead of throwing. |
| 5. size, memory, syscalls | Static binary 102 MiB (stripped). Peak RSS 69 MiB (glibc 67 MiB). 0.11 s for the page. 6,704 system calls of **52 kinds, every one in Popcorn v3.2.1's table** (`spike/syscalls-musl.txt`, from a ptrace census, since strace is not installed). |

What it took (all in `spike/patches/` and the spike crate):
- **Fonts without fontconfig:** Servo's `ohos_mock` font list over a fixed fonts directory (`OHOS_SDK_FONTS_DIR`), FreeType and HarfBuzz `bundled`, fontconfig-sys with `dlopen` so nothing links it. The patch replaces one `ohos_deviceinfo` call under `ohos_mock`.
- **TLS:** rustls with `rustls-rustcrypto` as its `CryptoProvider`, installed by the embedder (the same provider Sovereign OS uses).
- **SWGL:** WebRender's clear-with-quads path asserts in SWGL's `DepthFunc(ALWAYS)`; the paint patch turns it off when the renderer is software.
- **Event loop:** `--cfg mio_unsupported_force_waker_pipe` (PUI-17).
- **zlib:** SpiderMonkey on `libz-rs` (pure Rust) instead of `libz-sys`, so its configure needs no pkg-config and one C library goes.
- **Static C++ runtime:** SpiderMonkey's configure refuses a statically linked libstdc++. Zig links libc++ statically into a static binary on purpose, so `mozjs_sys` is patched (`[patch.crates-io]`) to warn instead.

Remaining for M3 (bring-up on Popcorn): the `WebEngine` trait and drawing into a `sovereign-wire` v3 surface, the network through `sovereign-net` (no `AF_INET` on Popcorn), single-process (`ipc-channel` stays unused), WebAssembly behind PUI-18, a pinned binary with a manifest/SBOM and `cargo xtask fetch-browser` in Sovereign OS.
