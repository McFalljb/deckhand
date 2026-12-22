#!/bin/sh
# The window's control plane comes from its core (docs/plans/state-model.md PR 3, #635): the
# window renders the core's gather (the state stream's control_plane section), never one of its own
# over its own copies of the stores. A fake HOME, a fake pi, a mod in the data
# dir; the window's views are dumped as it renders them (view_file) and checked here:
# - the Ship's Log shows a change the core recorded after the window started (B1: the window's own
#   ledger was read once and never again);
# - the Tools page's runtime column knows the running pi tab (B3: what a tab loaded is the core's);
# - the catalog lists the mod's tool (B4: the mods run in the core);
# - a change the core made for a command that did not come from the window shows, with its
#   undo (B5: the window mirrored only its own clicks);
# - the Mods page counts a mod's use (a use the core counts moves what the window shows).
# Usage: tests/scripts/cp-window.sh
set -eu
unset CLAUDE_CONFIG_DIR
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
cd "$ROOT"
. tests/scripts/fresh-build.sh
W="$ROOT/build/cp-window"
rm -rf "$W" build/cp-window-*.json
RUN=$(mktemp -d "${TMPDIR:-/tmp}/dkcp.XXXXXX") # core.sock's path must fit in sun_path
cleanup() {
  cp "$RUN/core.log" "$W/core.log" 2>/dev/null || true
  pkill -9 -f "deckhand-core-serve serve --run $RUN" 2>/dev/null || true
  pkill -9 -f "deckhand-core hold --run $RUN" 2>/dev/null || true
  rm -rf "$RUN"
}
trap cleanup EXIT
FAKE_HOME="$W/home"
PROJ="$W/proj"
MODS="$W/data/mods"
mkdir -p "$PROJ" "$FAKE_HOME" "$MODS/notes/worker"
cat > "$MODS/notes/mod.toml" <<'T'
id = "notes"
name = "Sticky notes"
version = "0.3"
api = 1
description = "A panel of notes beside your sessions."
capabilities = ["display"]
T
printf "deck.log('notes')\n" > "$MODS/notes/worker/main.js"
env HOME="$FAKE_HOME" SHELL=/bin/sh DECKHAND_SCRIPT=tests/scripts/cp-window.txt \
  DECKHAND_DATA_DIR="$W/data" DECKHAND_RUNTIME_DIR="$RUN" \
  DECKHAND_CMD='while [ "${1:-}" = -e ]; do shift 2; done; echo "ARGS: $*"; exec sleep 600' build/deckhand "$PROJ" > "$W/run.log" 2>&1 || true
ENDED=$(python3 -c 'import time; print(time.time())')
if grep -qE "ASSERT FAILED|TIMEOUT|unknown command" "$W/run.log" || ! grep -q "done:" "$W/run.log"; then
  echo "cp-window scene failed (log: $W/run.log)"; tail -20 "$W/run.log"; exit 1
fi
# (window/src/app.rs, on_connected: a test build says which process it connected to)
grep -Eq "deckhand: connected core_version=.* peer_pid=[1-9][0-9]*" "$W/run.log" || { echo "the window did not attach to a separate core"; exit 1; }
# (window/src/script_host.rs, quit_core: the window goes once the core answered its quit and let the link go)
grep -q "the core did not quit" "$W/run.log" && { echo "the core did not answer the window's quit"; exit 1; }
python3 - "$W/run.log" "$ENDED" <<'PY'
import re, sys
took = float(sys.argv[2]) - float(re.search(r"\[autotest ([\d.]+)\] done:", open(sys.argv[1]).read())[1])
print(f"quit in {took:.2f} s")
if took > 5: sys.exit("the window waited for a core that was quitting")
PY
python3 - build/cp-window-tools.json build/cp-window-atlas.json build/cp-window-settings.json <<'PY'
import json, sys
tools, atlas, settings = (json.load(open(p)) for p in sys.argv[1:4])
fail = []
rows = tools.get("catalog", {}).get("items", [])
# B3: the pi tab runs, so no tool active for it here is merely "configured" (launched with it)
here = [t["here"]["runtime"] for t in rows if t.get("here", {}).get("on")]
if not here or all(r == "configured" for r in here):
    fail.append(f"B3: the Tools page does not know the running pi tab (runtime {here})")
# B4: the mod's tool is in the catalog
if not any(t.get("id") == "mod:notes" for t in rows):
    fail.append(f"B4: the catalog has no mod:notes ({[t.get('id') for t in rows]})")
# B1: the Ship's Log has the change the core recorded after the window started
if not any(c.get("entry") == "setup:project-harnesses" for c in atlas.get("log", {}).get("items", [])):
    fail.append(f"B1: the Ship's Log shows no change ({atlas.get('log')})")
# a mod's use the core counts shows (its use count moves the Atlas part: mod_host.odin)
if [m.get("use_count") for m in atlas.get("mods", {}).get("items", []) if m.get("id") == "notes"] != [1]:
    fail.append(f"the Mods page does not show the mod's use ({atlas.get('mods')})")
# B5: the change the core made outside the window shows, with its undo
undo = settings.get("undo", {})
if undo.get("area") != "harnesses" or not undo.get("change_id"):
    fail.append(f"B5: the window does not show the core's change and its undo ({undo})")
for f in fail: print(f)
sys.exit(1 if fail else 0)
PY
echo "cp-window scene ok"
