#!/bin/sh
# Action items end-to-end scene: right sidebar section, overlay answer & edit,
# command palette "Answer open action item", and turn-end delivery cleanup.
# Usage: tests/scripts/action-items.sh [SCRIPT]   (default tests/scripts/action-items.txt)
set -eu
unset CLAUDE_CONFIG_DIR
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
cd "$ROOT"
. tests/scripts/fresh-build.sh
SCRIPT=${1:-tests/scripts/action-items.txt}
FAKE_HOME="$ROOT/build/action-items-home"
PROJ="$FAKE_HOME/code/deckhand"
LOG="$FAKE_HOME/answers.log"
rm -rf "$FAKE_HOME" build/test-data
mkdir -p "$PROJ"
HOME="$FAKE_HOME" SHELL=/bin/sh ACTION_ITEMS_LOG="$LOG" \
  DECKHAND_SCRIPT="$SCRIPT" DECKHAND_BIN="$ROOT/build/deckhand" \
  DECKHAND_CMD="exec python3 '$ROOT/tests/scripts/fake-bridge-action-items.py' \"\$@\"" \
  build/deckhand "$PROJ"
grep -q 'answer ai-1 selected=\[1\] text="use ttl 5m"' "$LOG" || { echo "missing initial ai-1 answer in $LOG:"; cat "$LOG" 2>/dev/null || true; exit 1; }
grep -q 'answer ai-1 selected=\[0\] text="use ttl 5m"' "$LOG" || { echo "missing edited ai-1 answer in $LOG:"; cat "$LOG" 2>/dev/null || true; exit 1; }
grep -q 'answer ai-2 selected=\[\] text="release/v0.16"' "$LOG" || { echo "missing ai-2 answer in $LOG:"; cat "$LOG" 2>/dev/null || true; exit 1; }
grep -q 'delivered ai-1,ai-2' "$LOG" || { echo "missing delivery marker in $LOG:"; cat "$LOG" 2>/dev/null || true; exit 1; }
