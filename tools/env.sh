# Toolchains for building Servo statically (user-level, no root): LLVM,
# CMake, Ninja, Zig (cargo-zigbuild) and zlib headers under
# ~/.local/sovereign-tools. See docs/building.md.
T=${SOVEREIGN_TOOLS:-$HOME/.local/sovereign-tools}
export PATH="$T/llvm/bin:$T/cmake/bin:$T/bin:$T/zig:$HOME/.cargo/bin:$PATH"
export LIBCLANG_PATH="$T/llvm/lib"
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-12}
# zlib 1.4 headers for the bundled FreeType/libpng.
export CFLAGS="-I$T/zlib-1.4"
# Aetherion: no fontconfig (a fixed fonts directory and Servo's ohos_mock
# font list; SOVEREIGN_BROWSER_FONTS overrides it at run time), and mio's
# pipe waker (no eventfd on Aetherion: ZeroAetherion/Aetherion#18).
export OHOS_SDK_FONTS_DIR="$SHARE/fonts"
export RUSTFLAGS="--cfg ohos_mock --cfg mio_unsupported_force_waker_pipe -C target-feature=+crt-static"
# Private git dependencies (ZeroAetherion/Sovereign-OS) through git's own
# credential helpers.
export CARGO_NET_GIT_FETCH_WITH_CLI=true
