#!/bin/sh
# Browser scripts on a fake DOM and the bundled pi integration on Node 22.18+ (never runs pi).
# `pi` is the light CI lane for changes only in integrations/pi/.
set -eu
# Isolate from outer Deckhand/pi subagent or job environments when run from an agent tab: no
# DECKHAND_* or PI_* variable from outside (the tests set the ones they want; test/subagent-env.ts
# starts each as a process a subagent child started).
for v in $(env | sed -nE 's/^((DECKHAND|PI)_[A-Za-z0-9_]*)=.*/\1/p'); do unset "$v"; done
# a short temp folder: macOS's default TMPDIR (/var/folders/...) makes a Unix socket's path in it
# longer than sun_path's 104 bytes (listen EINVAL); tests/unit.py uses /tmp for the same reason
TMPDIR=$(mktemp -d /tmp/dhjs.XXXXXX)
trap 'rm -rf "$TMPDIR"' EXIT
export TMPDIR="$TMPDIR/"
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
if ! command -v node >/dev/null; then
  echo 'JavaScript tests: skipped (no node)'
  exit 0
fi
if [ "${1:-}" != pi ]; then
  node tests/browser_act_js_test.mjs
  node tests/browser_read_js_test.mjs
fi
# Pi's copies of the page's link are those of now
node scripts/share-link.mjs --check
mkdir -p build target
# confine.test.ts runs hundreds of processes: on its own, not next to the tests that time theirs
log=build/pi-integration-tests.log
pi_test() {
  result=$1
  shift
  node --test --test-timeout=120000 --import ./test/subagent-env.ts --test-reporter=spec --test-reporter-destination=stdout \
    --test-reporter=./test/results.ts --test-reporter-destination="../../target/pi-$result-junit.xml" "$@"
}
if ! (cd integrations/pi && pi_test integration test/v2.test.ts test/unit.test.ts test/deckhand.test.ts test/kit.test.ts \
  test/optional.test.ts test/conflicts.test.ts test/mode.test.ts test/antigravity.test.ts \
  test/agy-approvals.test.ts test/agy-mcp.test.ts test/agents.test.ts test/memory.test.ts test/action-items.test.ts test/panel-action.test.ts test/subagent-cards.test.ts test/peer-pi.test.ts test/peer-mail.test.ts test/tool-batch.test.ts test/core/link.test.ts &&
  pi_test confine test/confine.test.ts) > "$log" 2>&1; then
  grep -n -A 12 -E '^not ok |^  ✖' "$log" | head -80 || true
  tail -40 "$log"
  echo "integrations/pi tests failed ($log)"
  exit 1
fi
grep -E '^# (pass|fail)|^ℹ (pass|fail)' "$log"
