#!/bin/sh
# The prompt rail in quiet test mode (tests/scripts/prompt-rail.txt; docs/GUIDE.md "Prompt rail"):
# three prompts typed into a Claude tab running a fake claude (tests/scripts/fake-claude.py, never
# a real one) that answers each with 30 lines; the tab's prompt_marks, the window's rail, ⇧⌘↑/↓
# and a click on a dot. A fake HOME and pi, a temp data dir. Needs build/deckhand,
# build/deckhand-cli and build/claude-code (./build.sh). Writes build/prompt-rail/ and
# build/shots/prompt-rail/ (the rail at rest, its hover card, after a jump).
# Usage: tests/scripts/prompt-rail.sh
set -eu
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
cd "$ROOT"
. tests/scripts/fresh-build.sh
W="$ROOT/build/prompt-rail"
rm -rf "$W" build/shots/prompt-rail
FAKE_HOME="$W/home"
PROJ="$FAKE_HOME/proj"
mkdir -p "$PROJ" "$W/data" "$FAKE_HOME/.pi/agent/sessions/--proj--"
[ -x build/deckhand ] || { echo "prompt-rail scene: build/deckhand missing (./build.sh)"; exit 1; }
[ -x build/deckhand-cli ] && [ -f build/claude-code/.claude-plugin/plugin.json ] || { echo "build/deckhand-cli or build/claude-code missing: ./build.sh"; exit 1; }
printf '{"type":"session","version":3,"id":"cccc-1","cwd":"%s"}\n' "$PROJ" \
  > "$FAKE_HOME/.pi/agent/sessions/--proj--/2026-10-30T10-00-00-000Z_cccc-1.jsonl"
# Claude Code "installed": a stand-in, never run (the tab runs the fake below)
. tests/scripts/claude-stub.sh
claude_stub "$FAKE_HOME"
# a short runtime dir: the socket path must fit sun_path
RUN=$(mktemp -d "${TMPDIR:-/tmp}/pdr.XXXXXX")
HOME="$FAKE_HOME" CFFIXED_USER_HOME="$FAKE_HOME" SHELL=/bin/sh DECKHAND_SCRIPT=tests/scripts/prompt-rail.txt \
  DECKHAND_DATA_DIR="$W/data" DECKHAND_RUNTIME_DIR="$RUN" DECKHAND_CMD='exec sleep 600' \
  DECKHAND_CLAUDE_CMD="exec python3 -I '$ROOT/tests/scripts/fake-claude.py' \"\$@\"" \
  FAKE_CLAUDE_LOG="$W/claude.log" FAKE_CLAUDE_SESSION=0c1a0de0-3333-4222-8333-444455556666 \
  FAKE_CLAUDE_TURN_MS=200 FAKE_CLAUDE_ANSWER_LINES=30 \
  build/deckhand > "$W/run.log" 2>&1 || true
rm -rf "$RUN"
grep -E "ASSERT FAILED|done:|TIMEOUT|unknown command|no element" "$W/run.log" || true
if grep -qE "ASSERT FAILED|TIMEOUT|unknown command|no element" "$W/run.log" || ! grep -q 'ui_command {"type":"quit","confirm"' "$W/run.log"; then
  echo "prompt-rail scene failed (log: $W/run.log)"; exit 1
fi
echo "prompt-rail scene ok"
