# Development builds against a local Sovereign OS checkout, before the
# commit the workspace pins is pushed: with SOVEREIGN_OS_DIR set, prints
# cargo --config arguments that patch the pinned git dependencies with that
# checkout's crates (`cargo build $(sh tools/local-os.sh)`). A release is
# built from the pinned commit, never from a local checkout.
set -eu
[ -n "${SOVEREIGN_OS_DIR:-}" ] || exit 0
for c in sovereign-sdk sovereign-gfx sovereign-wire sovereign-client sovereign-net sovereign-bridge; do
    printf -- '--config\npatch."https://github.com/ZeroAetherion/Sovereign-OS".%s.path="%s/crates/%s"\n' "$c" "$SOVEREIGN_OS_DIR" "$c"
done
