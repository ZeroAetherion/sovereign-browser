#!/bin/sh
# Build the static musl sovereign-browser binary in the prepared Servo
# tree (tools/prepare.sh). SpiderMonkey is compiled once per mozjs_sys
# version and target and kept as an archive in .cache/mozjs/; later builds
# link that archive (MOZJS_ARCHIVE). The binary: target/servo/$TARGET/release/sovereign-browser
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
. "$here/tools/pins.sh"
sh "$here/tools/prepare.sh"
. "$here/tools/env.sh"
export CARGO_TARGET_DIR="$here/target/servo"
cache="$here/.cache/mozjs"
archive="$cache/libmozjs-$MOZJS_SYS_VERSION-$TARGET.tar.gz"
mkdir -p "$cache"
if [ -f "$archive" ]; then
    export MOZJS_ARCHIVE="$archive"
else
    export MOZJS_FROM_SOURCE=1 MOZJS_CREATE_ARCHIVE=1
fi
cd "$here/third_party/servo"
# Zig provides the C/C++ compilers and libc++ per target.
unset CC CXX AR
# --locked: Servo's lock file (with this port's entries) comes from the
# patch. UNLOCKED=1 lets cargo update it, when a dependency changes.
locked=--locked
[ -n "${UNLOCKED:-}" ] && locked=
cargo zigbuild --release $locked --target "$TARGET" -p sovereign-browser "$@"
if [ ! -f "$archive" ]; then
    made=$(ls "$CARGO_TARGET_DIR"/libmozjs-"$TARGET".tar.gz 2>/dev/null || true)
    [ -n "$made" ] && cp "$made" "$archive" && echo "build: SpiderMonkey archived as $archive"
fi
ls -l "$CARGO_TARGET_DIR/$TARGET/release/sovereign-browser"
