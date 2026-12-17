#!/bin/sh
# The Mods page end to end in test mode (docs/GUIDE.md "The Mods page"): three mods in a temp data
# dir's mods folder (one that opens a page on this Mac, one whose card opens its details, one whose
# new version asks to run commands), Lua mods turned on, the Bridge's Mods with its count and dot,
# the cards and their status words, the details beside the cards, the switch, a card's click
# opening a browser tab labelled with the mod's name (the label survives a navigation), and
# Settings › Safety › Mods keeping only the switches and the link to the page.
# Screenshots: build/shots/mods-page/.
# Usage: tests/scripts/mods-page.sh
set -eu
unset CLAUDE_CONFIG_DIR
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
cd "$ROOT"
. tests/scripts/fresh-build.sh
W="$ROOT/build/mods-page"
rm -rf "$W" build/shots/mods-page
FAKE_HOME="$W/home"
PROJ="$FAKE_HOME/proj"
MODS="$W/data/mods"
mkdir -p "$PROJ" "$FAKE_HOME/.pi/agent/sessions/--proj--" "$MODS/pr-dash" "$MODS/notes" "$MODS/runner"
printf '{"type":"session","version":3,"id":"mmmm-1","cwd":"%s"}\n' "$PROJ" \
  > "$FAKE_HOME/.pi/agent/sessions/--proj--/2026-10-30T10-00-00-000Z_mmmm-1.jsonl"
cat > "$MODS/pr-dash/mod.toml" <<'T'
id = "pr-dash"
name = "PR Dashboard"
version = "1.4"
api = 1
description = "Open pull requests across your projects, on a page served on this Mac."
capabilities = ["display"]
icon = "clock"
open = "url:http://127.0.0.1:8787/prs"
T
printf "deck.log('pr-dash')\n" > "$MODS/pr-dash/init.lua"
cat > "$MODS/notes/mod.toml" <<'T'
id = "notes"
name = "Sticky notes"
version = "0.3"
api = 1
description = "A panel of notes beside your sessions."
capabilities = ["display"]
icon = "file_doc"
T
printf "deck.log('notes')\n" > "$MODS/notes/init.lua"
cat > "$MODS/runner/mod.toml" <<'T'
id = "runner"
name = "Test runner"
version = "2.0"
api = 1
description = "Runs the project's tests when you save."
capabilities = ["display", "exec"]
icon = "file_shell"
T
printf "deck.log('runner')\n" > "$MODS/runner/init.lua"
HOME="$FAKE_HOME" SHELL=/bin/sh DECKHAND_SCRIPT=tests/scripts/mods-page.txt DECKHAND_DATA_DIR="$W/data" \
  DECKHAND_CMD='while [ "${1:-}" = -e ]; do shift 2; done; echo "ARGS: $*"; exec sleep 600' build/deckhand "$PROJ" > "$W/run.log" 2>&1 || true
grep -E "ASSERT FAILED|done:|TIMEOUT|no element|no node" "$W/run.log" || true
if grep -qE "ASSERT FAILED|TIMEOUT|no element|no node" "$W/run.log" || ! grep -q "done:" "$W/run.log"; then
  echo "mods-page scene failed (log: $W/run.log)"; exit 1
fi
echo "mods-page scene ok"
