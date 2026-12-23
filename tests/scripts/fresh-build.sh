# Sourced by the scenes after `cd "$ROOT"`: they run build/deckhand as it is, so one built before
# the sources last changed (a merge or checkout since; ./build.sh test does not build it) would
# test an older Deckhand and fail in confusing ways ("not allowed for this caller"). Stop instead.
# What a build takes in: src/ (its own tests left out: they are not in the binary), the window's Rust,
# the deckhand CLI (tools/deckhand-cli) and the integrations it bundles (build.sh).
[ -x build/deckhand ] || { echo "build/deckhand missing: ./build.sh first"; exit 1; }
if [ "${DECKHAND_FRESH_CHECKED:-}" != "1" ]; then
  _stale=$(find src tools/deckhand-cli integrations/claude-code integrations/pi/extensions integrations/pi/lib \
    integrations/pi/skills integrations/pi/prompts integrations/pi/rules integrations/pi/extensions.json vendor window/src window/crates \
    -type f ! -name '*_test.odin' ! -path 'window/crates/*/tests/*' ! -name '*_metal_release.a' -newer build/deckhand 2>/dev/null | head -1)
  [ -z "$_stale" ] || { echo "build/deckhand is older than $_stale: ./build.sh first"; exit 1; }
fi
# a scene stops at its first failed check or wait (src/autotest.odin; DECKHAND_SCRIPT_FAIL_FAST=0
# to run every line anyway, e.g. to see all the failures of a script being written)
export DECKHAND_SCRIPT_FAIL_FAST="${DECKHAND_SCRIPT_FAIL_FAST:-1}"
# the fixtures' file modes as on CI, whatever the user's umask: with 077 every file a scene writes
# is 0600, and Deckhand takes a private file in pi's agent folder for a sign-in (settings_credential:
# not listed, watched or opened), so settings and reload saw none of theirs. tests/scenes.py too.
umask 022
