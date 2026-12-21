#!/bin/sh
# Signs the cargo-built Rust window (window/, docs/plans/gpui-frontend-rewrite.md) as build.sh
# signs the Odin one: identifier dev.deckhand.app with scripts/sign.sh's identity, so a core
# (src/core/window_sock.odin's WINDOW_IDS) takes its hello and macOS keeps its privacy grants.
#
#   scripts/sign-window-dev.sh [BINARY]   default: window/target/debug/deckhand
#
# DECKHAND_SIGN_IDENTITY overrides the identity for one run (scripts/sign.sh).
set -eu

case "${1:-}" in
  -h|--help)
    sed -n '2,8p' "$0" | sed 's/^# \{0,1\}//'
    exit 0
    ;;
esac

ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=${1:-"$ROOT/window/target/debug/deckhand"}
if [ ! -f "$OUT" ]; then
  echo "sign-window-dev: no $OUT (build it: devbox run -- cargo build --manifest-path window/Cargo.toml)" >&2
  exit 1
fi

. "$ROOT/scripts/sign.sh"
sign_resolve
sign_code -i dev.deckhand.app "$OUT"
echo "signed $OUT as dev.deckhand.app ($SIGN_AS)"
