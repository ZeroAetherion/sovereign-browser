#!/bin/sh
# Assemble the release assets of the last build (tools/build.sh) into
# dist/v$VERSION and the local cache Sovereign OS fetches from
# (~/.cache/sovereign-browser/v$VERSION; `cargo xtask fetch-browser`).
# Publishing them as a GitHub release is a separate, deliberate step:
#   gh release create v$VERSION -R ZeroAetherion/sovereign-browser dist/v$VERSION/*
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
. "$here/tools/pins.sh"
. "$here/tools/env.sh"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/port/Cargo.toml" | head -n1)
fonts="$here/.cache/fonts/dejavu-fonts-ttf-$DEJAVU_VERSION.tar.bz2"
if [ ! -f "$fonts" ]; then
    mkdir -p "$(dirname "$fonts")"
    curl -fsSL -o "$fonts.part" "$DEJAVU_URL" && mv "$fonts.part" "$fonts"
fi
out="$here/dist/v$version"
python3 -I "$here/tools/release.py" "$version" "$here/third_party/servo" \
    "$here/target/servo/$TARGET/release/sovereign-browser" "$fonts" "$out"
cache="${SOVEREIGN_BROWSER_CACHE:-$HOME/.cache/sovereign-browser}/v$version"
rm -rf "$cache" && mkdir -p "$cache" && cp "$out"/* "$cache"/
echo "release: cached in $cache"
