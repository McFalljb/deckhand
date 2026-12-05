#!/bin/sh
# Browser scripts on a fake DOM and the bundled pi integration on Node 22.18+ (never runs pi).
# `pi` is the light CI lane for changes only in integrations/pi/.
set -eu
# Isolate from outer Deckhand/pi subagent or job environments when run from an agent tab.
unset PI_SUBAGENT_CHILD PI_KIT_READONLY PI_KIT_NOTES_DIR DECKHAND_CONTROL_TOKEN DECKHAND_JOB DECKHAND_RUN_DIR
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
mkdir -p build
log=build/pi-integration-tests.log
if ! (cd integrations/pi && node --test --test-timeout=120000 test/unit.test.ts test/deckhand.test.ts test/kit.test.ts \
  test/optional.test.ts test/conflicts.test.ts test/mode.test.ts test/antigravity.test.ts \
  test/agy-approvals.test.ts test/agy-mcp.test.ts test/agents.test.ts test/memory.test.ts test/action-items.test.ts test/panel-action.test.ts test/subagent-cards.test.ts test/peer-pi.test.ts test/runtime-policies.test.ts) > "$log" 2>&1; then
  grep -n -A 12 -E '^not ok |^  ✖' "$log" | head -80 || true
  tail -40 "$log"
  echo "integrations/pi tests failed ($log)"
  exit 1
fi
grep -E '^# (pass|fail)|^ℹ (pass|fail)' "$log"
