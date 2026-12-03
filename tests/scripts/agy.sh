#!/bin/sh
# Antigravity tabs in quiet test mode (src/core/agy.odin; docs/GUIDE.md "Antigravity tabs"): never a
# real agy. A fake agy (tests/scripts/fake-agy.py) checks Deckhand's command line and environment,
# asks OSC 7501 ; ? as agy 1.5.18 does and reports as it does (a moment of blocked:kind=auth at its
# start, then idle; working, a permission, done).
# Run 1 (agy-1.txt): + New session's picker lists Antigravity; its tab's status (the start's sign-in
# block neither rings nor marks it), a permission (the waiting mark, the bell), done; nothing typed
# into it; the palette's New Antigravity tab in a pi session; an exit and the dead-tab Restart; a
# signed-out agy (its sign-in block shows after 3 s; signing in clears it); quit.
# Run 2 (agy-2.txt): the pi session comes back with its Antigravity tab (kind agy), which starts again
# when shown (a new conversation: no id yet). Then the fake's log is checked. Needs build/deckhand
# (./build.sh). Writes build/agy/ and build/shots/agy/.
# Usage: tests/scripts/agy.sh
set -eu
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
cd "$ROOT"
. tests/scripts/fresh-build.sh
W="$ROOT/build/agy"
rm -rf "$W" build/shots/agy
FAKE_HOME="$W/home"
PROJ="$FAKE_HOME/proj"
mkdir -p "$PROJ" "$W/data" "$W/bin" "$FAKE_HOME/.pi/agent/sessions/--proj--" build/shots/agy
printf '{"type":"session","version":3,"id":"aaaa-1","cwd":"%s"}\n' "$PROJ" \
  > "$FAKE_HOME/.pi/agent/sessions/--proj--/2026-10-30T10-00-00-000Z_aaaa-1.jsonl"
# agy "installed" (a stand-in, never run: the tab runs the fake)
printf '#!/bin/sh\necho "stand-in agy (tests): never run" >&2\nexit 1\n' > "$W/bin/agy"
chmod 755 "$W/bin/agy"
LOG="$W/agy.log"
fail=0
for n in 1 2; do
  RUN=$(mktemp -d "${TMPDIR:-/tmp}/pdx.XXXXXX")
  env -u AGY_CLI_DISABLE_AUTO_UPDATE -u AGY_CLI_FORCE_FILE_TOKEN_STORAGE -u GEMINI_HOME -u DECKHAND_AGY_ACP \
    HOME="$FAKE_HOME" CFFIXED_USER_HOME="$FAKE_HOME" SHELL=/bin/sh DECKHAND_SCRIPT=tests/scripts/agy-$n.txt \
    DECKHAND_DATA_DIR="$W/data" DECKHAND_RUNTIME_DIR="$RUN" DECKHAND_CMD='exec sleep 600' \
    DECKHAND_AGY_BIN="$W/bin/agy" \
    DECKHAND_AGY_CMD="exec python3 -I '$ROOT/tests/scripts/fake-agy.py' \"\$@\"" \
    FAKE_AGY_LOG="$LOG" FAKE_AGY_TURN_MS=200 \
    build/deckhand > "$W/run$n.log" 2>&1 || true
  rm -rf "$RUN"
  grep -E "ASSERT FAILED|done:|TIMEOUT|unknown command|no element" "$W/run$n.log" | sed "s/^/run $n: /" || true
  if grep -qE "ASSERT FAILED|TIMEOUT|unknown command|no element" "$W/run$n.log" || ! grep -q 'ui_command {"type":"quit","confirm"' "$W/run$n.log"; then
    echo "run $n: FAILED (log: $W/run$n.log)"; fail=1
  fi
done
# what the fake agy saw: every start answered OSC 7501 and had a clean environment; never a
# --conversation (no id is known yet)
python3 -I - "$LOG" "$W/data" <<'PY' || fail=1
import json, sys
starts = [json.loads(l) for l in open(sys.argv[1]) if l.strip()]
data_dir = sys.argv[2]
argv = [s for s in starts if "argv" in s]
osc = [s for s in starts if "osc" in s]
bad = []
if len(argv) < 6: bad.append(f"{len(argv)} starts, want at least 6")
if not all(s["env_ok"] for s in argv): bad.append("a start's environment had a disallowed account/ACP/GEMINI_HOME variable")
if not all(s["osc"] for s in osc): bad.append("a start's OSC 7501 query went unanswered")
if any("--conversation" in s["argv"] for s in argv): bad.append("--conversation without a known id")
if not any(s["argv"] == ["--model", "gemini-test"] for s in argv): bad.append("the user's flags never reached agy")
if not any(s["argv"] == ["--agent", "signed-out"] for s in argv): bad.append("the signed-out start is missing")
if not all(s.get("app_data_dir") == "antigravity-acp" for s in argv): bad.append("a start missed --app_data_dir antigravity-acp")
def_dir = f"{data_dir}/antigravity/profiles/default"
work_dir = f"{data_dir}/antigravity/profiles/work"
if not any(s.get("gemini_dir") == def_dir and s.get("file_storage") == "" for s in argv): bad.append("default account start missing or forced file storage")
if not any(s.get("gemini_dir") == work_dir and s.get("file_storage") == "1" for s in argv): bad.append("work account start missing --gemini_dir or file token storage")
print("agy log: " + ("; ".join(bad) if bad else f"ok ({len(argv)} starts)"))
sys.exit(1 if bad else 0)
PY
# Deckhand wrote nothing under the fake ~/.gemini (it never existed)
if [ -e "$FAKE_HOME/.gemini" ]; then echo "FAILED: something wrote $FAKE_HOME/.gemini"; fail=1; else echo "ok: nothing under ~/.gemini"; fi
[ $fail = 0 ] && echo "agy scene ok" || { echo "agy scene failed"; exit 1; }
