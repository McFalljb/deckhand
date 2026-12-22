#!/bin/sh
# The first close over a separate core (src/quit_notice.odin): the notice shows in the window, never
# an AppKit alert, and the window stays until it is answered. Run 1: the bar takes no keys, Cancel
# keeps the window with nothing written, Close Window writes the data dir's background-core-noticed
# and closes. Run 2 (the same data dir): a close goes straight through. Run 3 (a fresh data dir):
# the Dock's Quit shows it, activating the app; ⌘Q while it shows closes the window. The core runs on
# throughout. Run 4 (a fresh data dir): its Stop All Sessions and Quit… stops the core too.
# A fake HOME, temp data dirs and a short runtime dir (never the user's).
# Usage: tests/scripts/quit-notice.sh
set -eu
unset CLAUDE_CONFIG_DIR
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
cd "$ROOT"
. tests/scripts/fresh-build.sh
W="$ROOT/build/quit-notice"
rm -rf "$W"
RUN=$(mktemp -d "${TMPDIR:-/tmp}/dkqn.XXXXXX") # core.sock's path must fit in sun_path
RUN3=$(mktemp -d "${TMPDIR:-/tmp}/dkqn.XXXXXX")
RUN4=$(mktemp -d "${TMPDIR:-/tmp}/dkqn.XXXXXX")
APP=
cores() { pgrep -f "deckhand-core-serve serve --run $1" || true; }
cleanup() {
  [ -n "$APP" ] && kill -9 "$APP" 2>/dev/null || true
  for r in "$RUN" "$RUN3" "$RUN4"; do
    for p in $(cores "$r"); do kill -9 "$p" 2>/dev/null || true; done
    pkill -9 -f "deckhand-core hold --run $r" 2>/dev/null || true
    rm -rf "$r"
  done
}
trap cleanup EXIT INT TERM
FAKE_HOME="$W/home"
mkdir -p "$W/data" "$W/data3" "$W/data4" "$FAKE_HOME"
run() { # n DATA RUN: a window in the background until it closes
  env HOME="$FAKE_HOME" SHELL=/bin/sh DECKHAND_SEPARATE_CORE=1 DECKHAND_SCRIPT="tests/scripts/quit-notice-$1.txt" \
    DECKHAND_DATA_DIR="$2" DECKHAND_RUNTIME_DIR="$3" \
    DECKHAND_CMD='while [ "${1:-}" = -e ]; do shift 2; done; echo "ARGS: $*"; exec sleep 600' build/deckhand > "$W/run$1.log" 2>&1 &
  APP=$!
  i=0
  while kill -0 "$APP" 2>/dev/null; do
    i=$((i + 1))
    [ $i -le 600 ] || { echo "quit-notice run $1: the window did not close within 60 s"; tail -20 "$W/run$1.log"; exit 1; }
    sleep 0.1
  done
  wait "$APP" 2>/dev/null || true
  APP=
  if grep -qE "ASSERT FAILED|TIMEOUT|no element|unknown command|core refused" "$W/run$1.log"; then
    echo "quit-notice run $1 failed (log: $W/run$1.log)"; tail -20 "$W/run$1.log"; exit 1
  fi
  grep -q "deckhand: connected core_version=.* peer_pid=[1-9]" "$W/run$1.log" || { echo "run $1: the window did not attach to a separate core"; exit 1; }
}
noticed() { grep -c "quit notice shown" "$W/run$1.log" || true; }

run 1 "$W/data" "$RUN"
[ "$(noticed 1)" = 2 ] || { echo "run 1: the notice showed $(noticed 1) times, want 2 (closed, cancelled, closed)"; tail -20 "$W/run1.log"; exit 1; }
grep -q "quit notice: Cancel" "$W/run1.log" || { echo "run 1: no Cancel"; exit 1; }
grep -q "quit notice: Close" "$W/run1.log" || { echo "run 1: no Close Window"; exit 1; }
# the windows went only after Close Window
python3 - "$W/run1.log" <<'PY'
import sys
l = open(sys.argv[1]).read()
c, h = l.find("quit notice: Close"), l.find("quit: windows hidden")
if h < 0 or h < c: sys.exit(f"run 1: the windows hid before Close Window (close at {c}, hidden at {h})")
PY
grep -q shown "$W/data/background-core-noticed" || { echo "run 1: Close Window wrote no background-core-noticed"; exit 1; }
[ -n "$(cores "$RUN")" ] || { echo "run 1: no core running after the window closed"; exit 1; }

run 2 "$W/data" "$RUN"
[ "$(noticed 2)" = 0 ] || { echo "run 2: the notice showed again"; tail -20 "$W/run2.log"; exit 1; }
grep -q "quit: windows hidden" "$W/run2.log" || { echo "run 2: the window did not close"; tail -20 "$W/run2.log"; exit 1; }

run 3 "$W/data3" "$RUN3"
[ "$(noticed 3)" = 1 ] || { echo "run 3: the notice showed $(noticed 3) times, want 1"; tail -20 "$W/run3.log"; exit 1; }
grep -q "terminate: Dock" "$W/run3.log" || { echo "run 3: the Dock's Quit did not reach on_terminate"; exit 1; }
grep -q "quit notice shown (activating)" "$W/run3.log" || { echo "run 3: the Dock's Quit did not activate the app for the notice"; tail -20 "$W/run3.log"; exit 1; }
grep -q "quit: windows hidden" "$W/run3.log" || { echo "run 3: ⌘Q while the notice showed did not close the window"; tail -20 "$W/run3.log"; exit 1; }
grep -q shown "$W/data3/background-core-noticed" || { echo "run 3: no background-core-noticed after the second close"; exit 1; }

run 4 "$W/data4" "$RUN4"
[ "$(noticed 4)" = 1 ] || { echo "run 4: the notice showed $(noticed 4) times, want 1"; tail -20 "$W/run4.log"; exit 1; }
grep -q "quit notice: Stop_All" "$W/run4.log" || { echo "run 4: no Stop All"; exit 1; }
[ ! -e "$W/data4/background-core-noticed" ] || { echo "run 4: Stop All wrote background-core-noticed"; exit 1; }
for _ in $(seq 100); do [ -z "$(cores "$RUN4")" ] && break; sleep 0.1; done
[ -z "$(cores "$RUN4")" ] || { echo "run 4: the core runs on after Stop All Sessions and Quit…"; exit 1; }
echo "quit-notice: ok"
