#!/bin/sh
# Prepare the pinned, patched Servo tree the port builds in:
#
#   third_party/servo      Servo at $SERVO_COMMIT + patches/servo-*.patch,
#                          with port/ linked in as ports/sovereign-browser
#   third_party/mozjs_sys  mozjs_sys $MOZJS_SYS_VERSION (checksum-verified)
#                          + patches/mozjs_sys-*.patch
#
# Both are recreated from scratch when their pin or patch changes (a stamp
# file records what they were made from). SERVO_SOURCE may name a local
# Servo clone to fetch from instead of GitHub.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
. "$here/tools/pins.sh"
tp="$here/third_party"
mkdir -p "$tp"

servo_patch="$here/patches/servo-${SERVO_COMMIT%"${SERVO_COMMIT#????????}"}.patch"
mozjs_patch="$here/patches/mozjs_sys-153.8.0-static-cxx.patch"
stamp() { cat "$@" | sha256sum | cut -d' ' -f1; }

# --- mozjs_sys -------------------------------------------------------------
want=$(printf '%s %s ' "$MOZJS_SYS_VERSION" "$(stamp "$mozjs_patch")")
if [ "$(cat "$tp/mozjs_sys.stamp" 2>/dev/null)" != "$want" ]; then
    crate="$tp/mozjs_sys-$MOZJS_SYS_VERSION.crate"
    if [ ! -f "$crate" ]; then
        cached=$(ls "$HOME"/.cargo/registry/cache/*/"mozjs_sys-$MOZJS_SYS_VERSION.crate" 2>/dev/null | head -n1 || true)
        if [ -n "$cached" ]; then
            cp "$cached" "$crate.part"
        else
            curl -fsSL -o "$crate.part" "https://static.crates.io/crates/mozjs_sys/mozjs_sys-$MOZJS_SYS_VERSION.crate"
        fi
        mv "$crate.part" "$crate"
    fi
    echo "$MOZJS_SYS_SHA256  $crate" | sha256sum -c --quiet
    rm -rf "$tp/mozjs_sys" "$tp/mozjs_sys-$MOZJS_SYS_VERSION"
    tar -xzf "$crate" -C "$tp"
    mv "$tp/mozjs_sys-$MOZJS_SYS_VERSION" "$tp/mozjs_sys"
    (cd "$tp/mozjs_sys" && patch -p1 --quiet < "$mozjs_patch")
    printf '%s' "$want" > "$tp/mozjs_sys.stamp"
    echo "prepare: mozjs_sys $MOZJS_SYS_VERSION patched"
fi

# --- Servo -----------------------------------------------------------------
want=$(printf '%s %s ' "$SERVO_COMMIT" "$(stamp "$servo_patch")")
if [ "$(cat "$tp/servo.stamp" 2>/dev/null)" != "$want" ]; then
    s="$tp/servo"
    if [ ! -d "$s/.git" ]; then
        rm -rf "$s"
        git init -q "$s"
    fi
    if ! git -C "$s" cat-file -e "$SERVO_COMMIT^{commit}" 2>/dev/null; then
        git -C "$s" fetch -q --depth 1 "${SERVO_SOURCE:-$SERVO_REPO}" "$SERVO_COMMIT"
    fi
    git -C "$s" checkout -q --force --detach "$SERVO_COMMIT"
    git -C "$s" clean -q -fdx
    git -C "$s" apply "$servo_patch"
    printf '%s' "$want" > "$tp/servo.stamp"
    echo "prepare: servo ${SERVO_COMMIT%"${SERVO_COMMIT#????????????}"} patched"
fi
# The port lives in this repository; Servo's workspace sees it as a member.
ln -sfn ../../../port "$tp/servo/ports/sovereign-browser"
