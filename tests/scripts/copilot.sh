#!/bin/sh
# GitHub Copilot CLI tabs in quiet test mode (src/core/copilot.odin): never a real copilot binary.
# A fake copilot (tests/scripts/fake-copilot.py) checks Deckhand's command line (--plugin-dir,
# --additional-mcp-config with local stdio server and ${VAR} env refs with zero raw token in argv,
# and --session-id <uuid>), runs the real hook commands parsed from integrations/copilot/hooks/hooks.json
# for sessionStart (camelCase JSON), userPromptSubmitted, and agentStop, and checks MCP access.
#
# Run 1 (copilot-1.txt): + New session's picker lists Copilot; New_Claude_Session{harness=.Copilot}
# starts in .Starting until sessionStart fires, transitions to ready/idle, shows Copilot title/tooltip,
# handles a held prompt + a typed turn (userPromptSubmitted -> working -> agentStop -> idle),
# exercises MCP, refuses disallowed flags/composer commands, quits.
# Run 2 (copilot-2.txt): the Copilot session persists and resumes cleanly with the exact same
# --session-id <uuid>.
# Then the fake's log, token non-leakage, and untouched ~/.copilot are checked.
# Needs build/deckhand and build/deckhand-cli (./build.sh). Writes build/copilot/ and build/shots/copilot/.
# Usage: tests/scripts/copilot.sh
set -eu
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
cd "$ROOT"
. tests/scripts/fresh-build.sh
W="$ROOT/build/copilot"
rm -rf "$W" build/shots/copilot
FAKE_HOME="$W/home"
PROJ="$FAKE_HOME/proj"
mkdir -p "$PROJ" "$W/data" build/shots/copilot
[ -x build/deckhand ] || { echo "copilot scene: build/deckhand missing (./build.sh)"; exit 1; }
[ -x build/deckhand-cli ] || { echo "copilot scene: build/deckhand-cli missing (./build.sh)"; exit 1; }
# Copilot "installed" by npm (a stand-in package, never run: the tab runs the fake); its version
# from package.json >= COPILOT_MIN_VERSION (1.0.119)
pkg="$W/npm/lib/node_modules/@github/copilot"
mkdir -p "$pkg/bin" "$W/npm/bin"
printf '{"name":"@github/copilot","version":"1.0.120"}\n' > "$pkg/package.json"
printf '#!/bin/sh\necho "stand-in copilot (tests): never run" >&2\nexit 1\n' > "$pkg/bin/copilot.js"
chmod 755 "$pkg/bin/copilot.js"
ln -sf "$pkg/bin/copilot.js" "$W/npm/bin/copilot"
LOG="$W/copilot.log"
fail=0
for n in 1 2; do
  RUN=$(mktemp -d "${TMPDIR:-/tmp}/pdx.XXXXXX")
  extra=""
  if [ "$n" = 1 ]; then
    extra="FAKE_COPILOT_DEFER_START=1 FAKE_COPILOT_SOURCE=startup"
  else
    extra="FAKE_COPILOT_DEFER_START=0 FAKE_COPILOT_SOURCE=resume"
  fi
  env $extra HOME="$FAKE_HOME" CFFIXED_USER_HOME="$FAKE_HOME" SHELL=/bin/sh \
    DECKHAND_SCRIPT=tests/scripts/copilot-$n.txt \
    DECKHAND_DATA_DIR="$W/data" DECKHAND_RUNTIME_DIR="$RUN" DECKHAND_CMD='exec sleep 600' \
    DECKHAND_COPILOT_BIN="$W/npm/bin/copilot" \
    DECKHAND_COPILOT_PLUGIN="$ROOT/integrations/copilot" \
    DECKHAND_COPILOT_CMD="exec python3 -I '$ROOT/tests/scripts/fake-copilot.py' \"\$@\"" \
    FAKE_COPILOT_LOG="$LOG" FAKE_COPILOT_TOKEN_FILE="$W/tokens" FAKE_COPILOT_TURN_MS=500 \
    build/deckhand > "$W/run$n.log" 2>&1 || true
  rm -rf "$RUN"
  grep -E "ASSERT FAILED|done:|TIMEOUT|unknown command|no element" "$W/run$n.log" | sed "s/^/run $n: /" || true
  if grep -qE "ASSERT FAILED|TIMEOUT|unknown command|no element" "$W/run$n.log" || ! grep -q 'ui_command {"type":"quit","confirm"' "$W/run$n.log"; then
    echo "run $n: FAILED (log: $W/run$n.log)"; fail=1
  fi
done
# Verify what the fake copilot saw across both runs
python3 -I - "$LOG" "$ROOT/integrations/copilot" <<'PY' || fail=1
import json, sys

entries = [json.loads(l) for l in open(sys.argv[1]) if l.strip()]
want_plugin = sys.argv[2]
starts = [e for e in entries if "argv" in e]
hooks = [e for e in entries if "hook" in e]
prompts = [e for e in entries if "prompt" in e]
bad = []

if len(starts) < 2:
    bad.append(f"expected at least 2 starts (run 1 + resume run 2), got {len(starts)}")
for i, s in enumerate(starts):
    if s.get("bad"):
        bad.append(f"start {i}: {s['bad']}")
    if s.get("plugin_dir") != want_plugin:
        bad.append(f"start {i}: plugin_dir={s.get('plugin_dir')!r}, want {want_plugin!r}")
    if not s.get("mcp_ok"):
        bad.append(f"start {i}: mcp config check failed")
    if not s.get("no_token_in_argv"):
        bad.append(f"start {i}: raw token leaked into argv")

if len(starts) >= 2:
    sid1 = starts[0]["session_id"]
    sid2 = starts[1]["session_id"]
    if not sid1 or sid1 != sid2:
        bad.append(f"session_id did not persist across resume: run1={sid1!r}, run2={sid2!r}")

hook_names = [h["hook"] for h in hooks]
for req in ("sessionStart", "userPromptSubmitted", "agentStop"):
    if req not in hook_names:
        bad.append(f"missing hook execution: {req}")
for h in hooks:
    if h.get("timeout"):
        bad.append(f"hook {h['hook']} timed out")
    elif h.get("exit") != 0:
        bad.append(f"hook {h['hook']} exited {h.get('exit')}: {h.get('err')}")
    if h["hook"] == "sessionStart":
        try:
            json.loads(h.get("out", ""))
        except ValueError:
            bad.append(f"sessionStart stdout not valid JSON: {h.get('out')!r}")

ss_sources = [h.get("source") for h in hooks if h["hook"] == "sessionStart"]
if "startup" not in ss_sources or "resume" not in ss_sources:
    bad.append(f"expected startup and resume sessionStart hooks, got {ss_sources}")

if not any(p["prompt"] == "fix the tests" for p in prompts):
    bad.append("typed prompt never reached fake copilot")

print("copilot log: " + ("; ".join(bad) if bad else f"ok ({len(starts)} starts, {len(hooks)} hooks, sid={starts[0]['session_id']})"))
sys.exit(1 if bad else 0)
PY
# Verify no tab token leaked into Deckhand output, logs, or saved data
while read -r tok; do
  [ -z "$tok" ] && continue
  if grep -rqsF "$tok" "$W/run1.log" "$W/run2.log" "$W/data" "$LOG"; then
    echo "FAILED: a Copilot tab's token leaked into Deckhand output or data"
    fail=1
  fi
done < "$W/tokens"
# Verify Deckhand wrote nothing under the fake ~/.copilot
if [ -e "$FAKE_HOME/.copilot" ]; then
  echo "FAILED: something wrote $FAKE_HOME/.copilot"
  fail=1
else
  echo "ok: nothing under ~/.copilot"
fi
[ $fail = 0 ] && echo "copilot scene ok" || { echo "copilot scene failed"; exit 1; }
