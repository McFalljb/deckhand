#!/bin/sh
# The prompt rail in quiet test mode (tests/scripts/prompt-rail.txt; docs/GUIDE.md "Prompt rail"):
# a session whose pi tab runs a fake pi (tests/scripts/fake-pi-prompts.py: pi.status prompt_title
# per message, as pi's bridge), then a Claude Code, a Codex and a Copilot tab running their fakes
# (fake-claude.py, fake-codex.py, fake-copilot.py: their hooks); never a real one. Prompts and
# things that are not prompts (a trust dialog, a numbered menu, an API key at a login). Then, from
# Deckhand's own event log and the scene's `assert_rail` lines: in every tab the rail's texts are
# the prompt.submitted titles that are not empty, a slash command or sent full screen (the
# alternate screen: a Codex tab with Inline mode off), in order, and none holds the key; Codex's
# command lines carry --no-alt-screen once with Inline mode on, none with it off; pi's carry
# --tui-mode regular once (the fake pi, as pi 1.0 and later, runs full screen without it). A fake HOME, a temp data dir. Needs build/deckhand, build/deckhand-cli and build/claude-code
# (./build.sh), and a python3 with tomllib (3.11+) for the fake codex. Writes build/prompt-rail/ and
# build/shots/prompt-rail/ (the rail at rest, its hover card, after a jump, after a click).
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
PI_SESSION="$FAKE_HOME/.pi/agent/sessions/--proj--/2026-10-30T10-00-00-000Z_cccc-1.jsonl"
# the pi session's history before Deckhand starts: two prompts and their answers, as pi writes them
{
  printf '{"type":"session","version":3,"id":"cccc-1","cwd":"%s"}\n' "$PROJ"
  printf '{"type":"message","timestamp":"2026-10-30T10:00:01.000Z","message":{"role":"user","content":[{"type":"text","text":"Earlier: tidy the **cart** styles"}]}}\n'
  printf '{"type":"message","timestamp":"2026-10-30T10:00:02.000Z","message":{"role":"assistant","content":[{"type":"text","text":"Tidied."}]}}\n'
  printf '{"type":"message","timestamp":"2026-10-30T10:01:01.000Z","message":{"role":"user","content":"Earlier: bump the version"}}\n'
  printf '{"type":"message","timestamp":"2026-10-30T10:01:02.000Z","message":{"role":"assistant","content":[{"type":"text","text":"Bumped."}]}}\n'
} > "$PI_SESSION"
# Claude Code "installed": a stand-in, never run (the tab runs the fake below)
. tests/scripts/claude-stub.sh
claude_stub "$FAKE_HOME"
# the user's own choice: Claude Code's fullscreen renderer (Inline mode overrides it in Deckhand)
mkdir -p "$FAKE_HOME/.claude"
printf '{"tui":"fullscreen"}\n' > "$FAKE_HOME/.claude/settings.json"
# Codex and Copilot "installed" by npm (stand-in packages, never run: the tabs run the fakes)
npm_stub() { # SCOPE/NAME BIN VERSION
  pkg="$W/npm/lib/node_modules/$1"
  mkdir -p "$pkg/bin" "$W/npm/bin"
  printf '{"name":"%s","version":"%s"}\n' "$1" "$3" > "$pkg/package.json"
  printf '#!/bin/sh\necho "stand-in %s (tests): never run" >&2\nexit 1\n' "$2" > "$pkg/bin/$2.js"
  chmod 755 "$pkg/bin/$2.js"
  ln -sf "$pkg/bin/$2.js" "$W/npm/bin/$2"
}
npm_stub @openai/codex codex 0.167.2
npm_stub @github/copilot copilot 1.0.120
# the fake codex needs tomllib (Python 3.11+), as tests/scripts/codex.sh finds it
PY=
for c in python3 python3.14 python3.13 python3.12 python3.11 /opt/homebrew/bin/python3 /usr/local/bin/python3; do
  PY=$("$c" -I -c 'import sys, tomllib; print(sys.executable)' 2>/dev/null) && break
  PY=
done
[ -n "$PY" ] || { echo "prompt-rail scene: no python3 with tomllib (Python 3.11+ needed; docs/DEVELOPING.md#requirements)"; exit 1; }
# a short runtime dir: the socket path must fit sun_path
RUN=$(mktemp -d "${TMPDIR:-/tmp}/pdr.XXXXXX")
HOME="$FAKE_HOME" CFFIXED_USER_HOME="$FAKE_HOME" SHELL=/bin/sh DECKHAND_SCRIPT=tests/scripts/prompt-rail.txt \
  DECKHAND_DATA_DIR="$W/data" DECKHAND_RUNTIME_DIR="$RUN" \
  DECKHAND_CMD="exec python3 -I '$ROOT/tests/scripts/fake-pi-prompts.py' \"\$@\"" FAKE_PI_LOG="$W/pi.log" FAKE_PI_ARGV="$W/pi-argv.log" \
  FAKE_PI_SESSION_FILE="$PI_SESSION" FAKE_PI_START_DELAY=1.5 \
  DECKHAND_CLAUDE_CMD="exec python3 -I '$ROOT/tests/scripts/fake-claude.py' \"\$@\"" \
  FAKE_CLAUDE_LOG="$W/claude.log" FAKE_CLAUDE_SESSION=0c1a0de0-3333-4222-8333-444455556666 \
  FAKE_CLAUDE_TURN_MS=200 FAKE_CLAUDE_ANSWER_LINES=60 \
  FAKE_CLAUDE_PROJECTS="$FAKE_HOME/.claude/projects" FAKE_CLAUDE_KEEP_TRANSCRIPT=1 \
  DECKHAND_CODEX_BIN="$W/npm/bin/codex" FAKE_CODEX_SIGNED_OUT=1 \
  DECKHAND_CODEX_CMD="exec '$PY' -I '$ROOT/tests/scripts/fake-codex.py' \"\$@\"" \
  FAKE_CODEX_LOG="$W/codex.log" FAKE_CODEX_SESSION=01a1d0d6-5353-7ff3-9308-ff91070ad531 FAKE_CODEX_TURN_MS=200 \
  DECKHAND_COPILOT_BIN="$W/npm/bin/copilot" DECKHAND_COPILOT_PLUGIN="$ROOT/integrations/copilot" \
  DECKHAND_COPILOT_CMD="exec python3 -I '$ROOT/tests/scripts/fake-copilot.py' \"\$@\"" \
  FAKE_COPILOT_LOG="$W/copilot.log" FAKE_COPILOT_DEFER_START=0 FAKE_COPILOT_SOURCE=startup FAKE_COPILOT_TURN_MS=200 \
  build/deckhand > "$W/run.log" 2>&1 || true
rm -rf "$RUN"
grep -E "ASSERT FAILED|done:|TIMEOUT|unknown command|no element" "$W/run.log" || true
if grep -qE "ASSERT FAILED|TIMEOUT|unknown command|no element" "$W/run.log" || ! grep -q 'ui_command {"type":"quit","confirm"' "$W/run.log"; then
  echo "prompt-rail scene failed (log: $W/run.log)"; exit 1
fi
# every tab's marks are its prompt.submitted titles, empty and slash commands left out
python3 -I - "$W/data" "$W/run.log" <<'PY' || { echo "prompt-rail scene failed: marks and prompt.submitted disagree"; exit 1; }
import glob, json, os, re, sys
data, run = sys.argv[1], sys.argv[2]
titles, harness = {}, {}
for path in sorted(glob.glob(os.path.join(data, "commands.log*")), reverse=True):
    for line in open(path, encoding="utf-8", errors="replace"):
        if '"prompt.submitted"' not in line:
            continue
        try:
            e = json.loads(line)
        except ValueError:
            continue
        if e.get("event") == "prompt.submitted":
            titles.setdefault(e["tab_id"], []).append(e.get("title", ""))
            harness[e["tab_id"]] = e.get("harness", "")
rails = {}
for line in open(run, encoding="utf-8", errors="replace"):
    m = re.search(r"assert ok: prompt rail marks = (\d+) tab (\d+) texts (\[.*\])\s*$", line)
    if m:
        rails[int(m.group(2))] = json.loads(m.group(3))
bad = []
EARLIER = ["Earlier: tidy the **cart** styles", "Earlier: bump the version"]
if sorted(harness.values()).count("pi") != 1:
    bad.append(f"prompt.submitted harnesses {harness}, want one pi tab")
if len(rails) != 6:
    bad.append(f"rails seen in {len(rails)} tabs, want 6 (pi, Claude, Codex, Copilot, Codex and Claude full screen)")
for tab, got in rails.items():
    # empty and slash-command titles make no mark, nor prompts sent on the alternate screen
    want = [t for t in titles.get(tab, []) if t and not t.startswith("/") and not t.startswith("Full screen:")]
    print(f"tab {tab}: {len(titles.get(tab, []))} prompt.submitted, {len(got)} marks: {got}")
    if harness.get(tab) == "pi" and got == EARLIER + want:  # the pi session's prompts from before Deckhand started (its history)
        continue
    if got != want:
        bad.append(f"tab {tab}: marks {got}, prompt.submitted {want}")
    if any("FAKEKEY" in t or "sk-ant" in t for t in got):
        bad.append(f"tab {tab}: a mark holds the key")
slashes = sum(1 for ts in titles.values() for t in ts if t.startswith("/"))
if slashes < 2:
    bad.append(f"slash commands reported: {slashes}, want 2 (the refusal ran)")
full = sum(1 for ts in titles.values() for t in ts if t.startswith("Full screen:"))
if full != 2:
    bad.append(f"prompts reported from the alternate screen: {full}, want 2 (the refusal ran)")
# Claude Code's renderer: "tui":"default" from Inline mode over the user's fullscreen (the first
# tab and its restart), then theirs (the tab started with Inline mode off)
tuis = [json.loads(l)["tui"] for l in open(os.path.join(os.path.dirname(data), "claude.log")) if l.startswith('{"tui"')]
if tuis != ["default", "default", "fullscreen"]:
    bad.append(f"Claude Code's renderers: {tuis}, want ['default', 'default', 'fullscreen']")
# Codex's command lines: --no-alt-screen once in the first (Inline mode on), none in the second (off)
runs = [json.loads(l)["argv"] for l in open(os.path.join(os.path.dirname(data), "codex.log")) if '"argv"' in l]
inline = [r.count("--no-alt-screen") for r in runs]
if inline != [1, 0]:
    bad.append(f"--no-alt-screen in Codex's command lines: {inline}, want [1, 0]")
# pi's command lines: --tui-mode regular once in each start (pi 1.0 and later run full screen by
# default, where the fake pi then runs too: no scrollback, no dots)
pis = [json.loads(l)["argv"] for l in open(os.path.join(os.path.dirname(data), "pi-argv.log"))]
modes = [[r[i + 1] for i in range(len(r) - 1) if r[i] == "--tui-mode"] for r in pis]
if not pis or any(m != ["regular"] for m in modes):
    bad.append(f"--tui-mode in pi's command lines: {modes}, want regular once in each")
for b in bad:
    print("FAILED:", b)
sys.exit(1 if bad else 0)
PY
echo "prompt-rail scene ok"
