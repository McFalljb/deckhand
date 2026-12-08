#!/bin/sh
# Subagents v2 end-to-end offline fake-app integration scene:
# - Isolated HOME, main folder (notes), DECKHAND_DATA_DIR, and DECKHAND_RUNTIME_DIR
# - Never runs real pi, claude, codex, copilot, or agy
# - Exercises custom global & project subagent profile CRUD (create, list, clone,
#   adopt native .claude/agents/*.md, delete), structured v2 right-sidebar
#   execution cards + panel.action round-trip via fake bridge, and clean navigation
#   of Atlas (Instructions & Skills) and Usage (including Subagents Breakdown).
# Usage: tests/scripts/subagents-v2.sh
set -eu
unset CLAUDE_CONFIG_DIR CODEX_HOME COPILOT_HOME
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
cd "$ROOT"
. tests/scripts/fresh-build.sh
[ -x build/deckhand ] || { echo "subagents-v2 scene: build/deckhand missing (./build.sh)"; exit 1; }

W="$ROOT/build/subagents-v2"
rm -rf "$W" build/shots/subagents-v2
FAKE_HOME="$W/home"
NOTES="$W/notes"
PROJ="$FAKE_HOME/code/demo"
DATA="$W/data"
SESS_DIR="$FAKE_HOME/.pi/agent/sessions/--code-demo--"
SUB_DIR="$SESS_DIR/subagents"
NATIVE_CLAUDE_DIR="$FAKE_HOME/.claude/agents"
NATIVE_AGENT="$NATIVE_CLAUDE_DIR/legacy-auditor.md"
BRIDGE_LOG="$W/bridge-actions.jsonl"
mkdir -p "$PROJ" "$NOTES" "$DATA" "$SUB_DIR" "$NATIVE_CLAUDE_DIR"

# Seed a native Claude Code subagent for discovery + adoption
cat > "$NATIVE_AGENT" <<'EOF'
---
name: legacy-auditor
description: Native Claude auditor ready for Deckhand adoption
model: sonnet
tools: Read, Grep, Glob
---
Inspect code carefully for security and boundary flaws and report concrete evidence.
EOF

# Seed minimal parent + nested subagent pi transcripts so Usage renders Subagents Breakdown offline
NOW_MS=$(( $(date +%s) * 1000 ))
T0=$((NOW_MS - 60000))
T1=$((NOW_MS - 30000))
python3 -I - "$SESS_DIR" "$SUB_DIR" "$PROJ" "$T0" "$T1" <<'PY'
import json, os, sys
sdir, sub_dir, proj, t0, t1 = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4]), int(sys.argv[5])
with open(os.path.join(sdir, "2026-12-07T10-00-00-000Z_sv2-seed.jsonl"), "w", encoding="utf-8") as f:
    f.write(json.dumps({"type": "session", "version": 3, "id": "sv2-seed", "cwd": proj}) + "\n")
    f.write(json.dumps({"type": "message", "timestamp": t0, "message": {"role": "user", "content": "Ship subagents v2"}}) + "\n")
    f.write(json.dumps({
        "type": "message", "timestamp": t1,
        "message": {
            "role": "assistant", "provider": "anthropic", "model": "claude-sonnet-4-5",
            "usage": {"input": 4000, "output": 800, "cacheRead": 1000, "cost": {"total": 0.08}},
            "content": [{"type": "text", "text": "Working on it."}],
        },
    }) + "\n")
with open(os.path.join(sub_dir, "2026-12-07T10-00-10-000Z_sv2-worker.jsonl"), "w", encoding="utf-8") as f:
    f.write(json.dumps({"type": "session", "version": 3, "id": "sv2-worker", "cwd": proj}) + "\n")
    f.write(json.dumps({"type": "message", "timestamp": t0 + 1000, "message": {"role": "user", "content": '<active_agent name="deckhand.worker"/>\nImplement docs and scene.'}}) + "\n")
    f.write(json.dumps({
        "type": "message", "timestamp": t1,
        "message": {
            "role": "assistant", "provider": "anthropic", "model": "claude-sonnet-4-5",
            "usage": {"input": 2500, "output": 600, "cacheRead": 500, "cost": {"total": 0.05}},
            "content": [{"type": "text", "text": "Done."}],
        },
    }) + "\n")
PY

# Seed workspace.json with main folder (home_dir) and setup_seen
python3 -I - "$DATA/workspace.json" "$NOTES" <<'PY'
import json, sys
path, notes = sys.argv[1], sys.argv[2]
ws = {
    "v": 1,
    "settings": {
        "setup_seen": True,
        "home_dir": notes,
    },
}
with open(path, "w", encoding="utf-8") as f:
    json.dump(ws, f)
PY

# Write the offline fake pi bridge (publishes structured v2 Subagents panel & handles panel.action)
cat > "$W/fake-bridge.py" <<'PY'
#!/usr/bin/env python3
import json
import os
import select
import socket
import sys
import time

is_atlas = "--append-system-prompt" in sys.argv
log_path = os.environ.get("SUBAGENTS_V2_BRIDGE_LOG", "")
sock = socket.socket(socket.AF_UNIX)
sock.connect(os.environ["DECKHAND_SOCKET"])
seq = 0

def send(msg):
    global seq
    seq += 1
    msg.setdefault("v", 1)
    msg.setdefault("id", f"sv2-{seq}")
    sock.sendall((json.dumps(msg) + "\n").encode("utf-8"))

now_ms = int(time.time() * 1000)
worker_sub = "Add v2 docs and integration scene"

def publish_subagents():
    rows = [
        {"text": "Subagents · 2 running", "head": True},
        {
            "text": "● workflow · 2 agents — Ship Subagents v2",
            "tone": "accent",
            "id": "wf-1",
            "group_id": "wf-1",
            "collapsed": False,
            "title": "workflow · 2 agents",
            "subtitle": "Ship Subagents v2",
            "badge": "Running",
            "cost_text": "$0.14",
            "progress": 0.5,
            "progress_tone": "accent",
            "started_ms": now_ms - 45000,
            "clickable": True,
            "chips": [
                {"label": "claude-sonnet-4-5", "tone": "muted"},
                {"label": "high", "tone": "dim"},
            ],
        },
        {
            "text": "● deckhand.worker — " + worker_sub,
            "tone": "accent",
            "id": "run-worker",
            "group_id": "wf-1",
            "indent": 1,
            "title": "deckhand.worker",
            "subtitle": worker_sub,
            "badge": "Running",
            "cost_text": "$0.09",
            "progress": 0.75,
            "progress_tone": "warning",
            "started_ms": now_ms - 30000,
            "clickable": True,
            "chips": [
                {"label": "claude-sonnet-4-5", "tone": "muted"},
                {"label": "75%", "tone": "warning"},
            ],
            "actions": [
                {
                    "id": "steer",
                    "label": "Steer…",
                    "tone": "accent",
                    "prompt": "Message to steer deckhand.worker",
                },
                {
                    "id": "stop",
                    "label": "Stop run",
                    "tone": "warning",
                    "confirm": True,
                },
            ],
        },
    ]
    send({"type": "panel.set", "panel": "subagents", "title": "Subagents", "rows": rows})

if is_atlas:
    print("\x1b[2J\x1b[H\x1b[1mpi\x1b[0m  fake atlas (subagents-v2)\n", flush=True)
    send({"id": "h", "type": "hello", "token": os.environ["DECKHAND_TOKEN"]})
    send({"id": "s", "type": "pi.session", "pi_session_id": "sv2-atlas", "session_file": "", "cwd": os.getcwd()})
    send({"id": "st", "type": "pi.status", "agent": "idle", "waiting": False, "blockers": []})
else:
    print("\x1b[2J\x1b[H\x1b[1mpi\x1b[0m  fake bridge · subagents-v2\n", flush=True)
    send({"id": "h", "type": "hello", "token": os.environ["DECKHAND_TOKEN"]})
    send({"id": "s", "type": "pi.session", "pi_session_id": "sv2-main", "session_file": "", "cwd": os.getcwd()})
    send({"id": "st", "type": "pi.status", "agent": "working", "waiting": False, "blockers": []})
    publish_subagents()

buf = b""
while True:
    r, _, _ = select.select([sock], [], [], 1.0)
    if sock not in r:
        continue
    data = sock.recv(1 << 20)
    if not data:
        break
    buf += data
    while b"\n" in buf:
        raw, buf = buf.split(b"\n", 1)
        try:
            m = json.loads(raw)
        except ValueError:
            continue
        if m.get("type") == "panel.action":
            if log_path:
                with open(log_path, "a", encoding="utf-8") as lf:
                    lf.write(json.dumps({
                        "panel": m.get("panel", ""),
                        "row": m.get("row", ""),
                        "action": m.get("action", ""),
                        "text": m.get("text", ""),
                    }) + "\n")
            if m.get("row") == "run-worker" and m.get("action") == "steer":
                worker_sub = "Steered: " + str(m.get("text", ""))
                publish_subagents()
            send({"id": m["id"], "type": "result", "result": {"ok": True}})
PY
chmod 755 "$W/fake-bridge.py"

# Substitute scene paths into script
python3 -I - tests/scripts/subagents-v2.txt "$W/script.txt" "$PROJ" "$NATIVE_AGENT" <<'PY'
import sys
src, dst, proj, native_agent = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4]
text = open(src, "r", encoding="utf-8").read()
text = text.replace("@PROJ@", proj).replace("@NATIVE_AGENT@", native_agent)
open(dst, "w", encoding="utf-8").write(text)
PY

RUN=$(mktemp -d "${TMPDIR:-/tmp}/dhsv2.XXXXXX")
trap 'rm -rf "$RUN"' EXIT

env HOME="$FAKE_HOME" CFFIXED_USER_HOME="$FAKE_HOME" SHELL=/bin/sh \
  DECKHAND_SCRIPT="$W/script.txt" \
  DECKHAND_DATA_DIR="$DATA" \
  DECKHAND_RUNTIME_DIR="$RUN" \
  DECKHAND_CMD="exec python3 -I '$W/fake-bridge.py' \"\$@\"" \
  SUBAGENTS_V2_BRIDGE_LOG="$BRIDGE_LOG" \
  build/deckhand "$PROJ" > "$W/run.log" 2>&1 || true

fail=0
grep -E "ASSERT FAILED|done:|TIMEOUT|unknown command|no element" "$W/run.log" || true
if grep -qE "ASSERT FAILED|TIMEOUT|unknown command|no element" "$W/run.log" || ! grep -q 'done:' "$W/run.log"; then
  echo "FAILED (log: $W/run.log)"
  tail -n 40 "$W/run.log" || true
  fail=1
fi

# Verify bridge received the panel.action round-trip and disk files reflect final state
python3 -I - "$BRIDGE_LOG" "$NOTES" "$PROJ" <<'PY' || fail=1
import json, os, sys
log_path, notes, proj = sys.argv[1], sys.argv[2], sys.argv[3]
if not os.path.exists(log_path):
    print("FAILED: bridge action log missing")
    sys.exit(1)
rows = [json.loads(l) for l in open(log_path, encoding="utf-8") if l.strip()]
want = {"panel": "subagents", "row": "run-worker", "action": "steer", "text": "Focus on docs and scene"}
if want not in rows:
    print(f"FAILED: expected {want} in bridge actions, got {rows}")
    sys.exit(1)
# Deleted global custom profile should be gone from disk; project profile & adopted profile should exist
deleted = os.path.join(notes, "instructions", "agents", "perf-auditor.md")
cloned = os.path.join(notes, "instructions", "agents", "perf-auditor-clone.md")
proj_agent = os.path.join(proj, ".deckhand", "agents", "repo-helper.md")
adopted = os.path.join(notes, "instructions", "agents", "legacy-auditor.md")
if os.path.exists(deleted):
    print(f"FAILED: expected deleted profile {deleted} to be removed")
    sys.exit(1)
for p in (cloned, proj_agent, adopted):
    if not os.path.isfile(p):
        print(f"FAILED: expected profile file missing: {p}")
        sys.exit(1)
print("ok: bridge panel.action round-trip and profile files verified")
PY

[ $fail = 0 ] && echo "subagents-v2 scene ok" || { echo "subagents-v2 scene failed"; exit 1; }
