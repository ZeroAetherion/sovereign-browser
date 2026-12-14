#!/bin/sh
# Static musl build of the spike: SpiderMonkey from source (archived for reuse), Zig's
# clang + musl + libc++ through cargo-zigbuild.
# usage: SERVO=/path/to/servo checkout (de7fce6e, patches/ applied, sovereign-spike in
#        ports/, mozjs_sys patched as [patch.crates-io]) sh build-musl.sh
set -e
here=$(cd "$(dirname "$0")" && pwd)
cd "${SERVO:?set SERVO to the Servo checkout}"
. "$here/env.sh"
# Zig provides the C/C++ compilers per target; leave CC/CXX to cargo-zigbuild.
unset CC CXX AR
export MOZJS_FROM_SOURCE=1 MOZJS_CREATE_ARCHIVE=1
export RUSTFLAGS="$RUSTFLAGS -C target-feature=+crt-static"
cargo zigbuild --release --target x86_64-unknown-linux-musl -p sovereign-spike
