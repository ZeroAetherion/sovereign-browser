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
| JS faults | SpiderMonkey catches WebAssembly out-of-bounds accesses with `SIGSEGV`/`SIGBUS` handlers. Popcorn accepts the handler but never calls it (PUI-18, Zero19-85/Popcorn#19). | Until that is fixed, build SpiderMonkey with WebAssembly signal handling off (explicit bounds checks), or WebAssembly off. To be confirmed in the build. |
| Event loop | mio's Linux waker is an `eventfd` (Popcorn: `ENOSYS`, PUI-17, Zero19-85/Popcorn#18). mio has an opt-in `--cfg mio_unsupported_force_waker_pipe`. | Interim: build with that cfg. |
| Network | hyper 1 + hyper-util + hyper-rustls; rustls with `aws-lc-rs` (C). Popcorn has no `AF_INET`. | A custom connector over `sovereign-net` (Resolve/Connect through netd), with TLS in process. The crypto provider is `aws-lc-rs`, or `rustls-rustcrypto` as in Sovereign OS. |
| Media | GStreamer by default. | Build with `media-dummy` (no GStreamer). |
| Fonts | `yeslogic-fontconfig-sys`, `freetype-sys`, harfbuzz. | Link statically (C, inside the browser exception). Fonts are shipped on the image. |
| IPC | `ipc-channel` 0.23 (Unix sockets, `SCM_RIGHTS`, memfd). | Run single-process first (`force-inprocess`, as Servo's OHOS port does). |

## Host build (blocked: needs packages)

This machine has gcc 15 but no clang, cmake, ninja, pkg-config or musl-tools, and no `sudo` without a password. SpiderMonkey requires clang. Install the packages once with:

```
sudo apt-get install -y clang lld llvm-dev libclang-dev cmake ninja-build m4 pkg-config \
  musl-tools ccache gperf libfreetype6-dev libharfbuzz-dev libfontconfig-dev liblzma-dev \
  libunwind-dev libegl1-mesa-dev libgles2-mesa-dev libgl1-mesa-dri libudev-dev libdbus-1-dev
curl -LsSf https://astral.sh/uv/install.sh | sh   # Servo's mach uses uv
```

Then the spike runs these steps, each a go/no-go:
1. `servoshell` for `x86_64-unknown-linux-gnu`, headless, `media-dummy`: a page renders to a PNG. This is the baseline.
2. The same for `x86_64-unknown-linux-musl`, static (`-C target-feature=+crt-static`), with `MOZJS_CREATE_ARCHIVE` (the cache), `--cfg mio_unsupported_force_waker_pipe`, single-process.
3. `SwglRenderingContext` in place of surfman: the same PNG from a static binary that loads no shared object.
4. Run it on the host with `eventfd` and fault handlers unavailable (a seccomp filter returning `ENOSYS` for `eventfd2`/`timerfd_*`), to confirm the build no longer needs them.
5. Report: binary size, peak RSS on a test page, and the list of syscalls it makes (`strace -f -c`), checked against Popcorn's `mod nr`.
