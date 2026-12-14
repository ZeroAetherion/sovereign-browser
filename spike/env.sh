# Toolchains for the Servo spike (user-level, no root): see sovereign-browser docs/spike.md.
T=$HOME/.local/sovereign-tools
export PATH="$T/llvm/bin:$T/cmake/bin:$T/bin:$T/zig:$HOME/.cargo/bin:$PATH"
export LIBCLANG_PATH="$T/llvm/lib"
export CC=clang CXX=clang++ AR=llvm-ar
export CARGO_BUILD_JOBS=12
# zlib 1.4 headers for the bundled FreeType/libpng (no zlib1g-dev on the host).
export CFLAGS="-I$T/zlib-1.4"
# Popcorn configuration: no fontconfig (a fixed fonts directory, Servo's ohos_mock font list),
# mio's pipe waker (no eventfd on Popcorn: PUI-17).
export OHOS_SDK_FONTS_DIR=/usr/share/fonts/truetype/dejavu
export RUSTFLAGS="--cfg ohos_mock --cfg mio_unsupported_force_waker_pipe"
