#!/usr/bin/env python3
"""A fake `copilot` for Deckhand's Copilot-tab scene (never the real binary; no network, no ~/.copilot).

Deckhand starts it in a Copilot tab's PTY as:
  fake-copilot.py --plugin-dir <integrations/copilot> [--plugin-dir <staged skills/agents plugin>...]
    --additional-mcp-config <json> --session-id <uuid> [user flags...]
(src/core/copilot.odin).

It verifies:
- the first --plugin-dir (Deckhand's own) is an absolute directory containing plugin.json and
  hooks/hooks.json; each further --plugin-dir (repeated, as Copilot allows) is an absolute
  directory containing plugin.json
- --additional-mcp-config is valid JSON with mcpServers.deckhand:
    type == "local", absolute command, args == ["mcp"], tools == ["*"],
    env mapping DECKHAND_SOCKET/DECKHAND_CLAUDE_TOKEN/DECKHAND_CLAUDE_TAB/DECKHAND_SHOTS_DIR
    to "${VAR}" env refs (and ZERO raw token value anywhere in sys.argv!)
- --session-id is a valid 36-char UUID

Then it parses the real hook commands from <plugin-dir>/hooks/hooks.json and runs them for:
- sessionStart (piping camelCase JSON {"sessionId": ..., "timestamp": ..., "cwd": ..., "source": ...})
- userPromptSubmitted (piping {"sessionId": ..., "timestamp": ..., "cwd": ..., "prompt": ...})
- agentStop (piping {"sessionId": ..., "timestamp": ..., "cwd": ..., "last_assistant_message": ...})

Environment knobs:
- FAKE_COPILOT_LOG: JSONL log path for argv/hook/prompt verification
- FAKE_COPILOT_TOKEN_FILE: appends DECKHAND_CLAUDE_TOKEN so the scene verifies zero leaks
- FAKE_COPILOT_DEFER_START=1: waits for `!start` before firing sessionStart (deterministically tests .Starting)
- FAKE_COPILOT_SOURCE: override sessionStart source ("startup" or "resume")
- FAKE_COPILOT_TURN_MS: turn duration in ms (default 350)
"""

import json
import os
import re
import subprocess
import sys
import time

ESC = chr(27)
PASTE_START = ESC + "[200~"
PASTE_END = ESC + "[201~"
UUID_RE = re.compile(r"^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$")
EXPECTED_MCP_ENV = {
    "DECKHAND_SOCKET": "${DECKHAND_SOCKET}",
    "DECKHAND_CLAUDE_TOKEN": "${DECKHAND_CLAUDE_TOKEN}",
    "DECKHAND_CLAUDE_TAB": "${DECKHAND_CLAUDE_TAB}",
    "DECKHAND_SHOTS_DIR": "${DECKHAND_SHOTS_DIR}",
}

LOG = os.environ.get("FAKE_COPILOT_LOG", "")
MCP = None


def log(obj):
    if LOG:
        with open(LOG, "a") as f:
            f.write(json.dumps(obj) + "\n")


def out(*lines):
    for line in lines:
        sys.stdout.write(line + "\n")
    sys.stdout.flush()


def osc(state):
    sys.stdout.write(ESC + "]7501;state=" + state + chr(7))
    sys.stdout.flush()


def check_args(argv):
    """Returns (plugin_dir, session_id, user_args, why_bad)."""
    global MCP
    tok = os.environ.get("DECKHAND_CLAUDE_TOKEN", "")
    if tok:
        for a in argv:
            if tok in a:
                return "", "", [], "raw DECKHAND_CLAUDE_TOKEN appeared in argv"

    plugin_dirs = []
    mcp_raw = ""
    session_id = ""
    user_args = []

    i = 0
    while i < len(argv):
        a = argv[i]
        if a == "--plugin-dir" and i + 1 < len(argv):
            plugin_dirs.append(argv[i + 1])
            i += 2
        elif a == "--additional-mcp-config" and i + 1 < len(argv):
            mcp_raw = argv[i + 1]
            i += 2
        elif a == "--session-id" and i + 1 < len(argv):
            session_id = argv[i + 1]
            i += 2
        else:
            user_args.append(a)
            i += 1

    if not plugin_dirs:
        return "", "", [], "missing --plugin-dir"
    for d in plugin_dirs:
        if not os.path.isabs(d) or not os.path.isdir(d):
            return "", "", [], f"invalid --plugin-dir: {d!r}"
        if not os.path.isfile(os.path.join(d, "plugin.json")):
            return "", "", [], f"plugin.json missing in --plugin-dir {d!r}"
    plugin_dir = plugin_dirs[0]
    hooks_path = os.path.join(plugin_dir, "hooks", "hooks.json")
    if not os.path.isfile(hooks_path):
        return "", "", [], "hooks/hooks.json missing in --plugin-dir"

    if not mcp_raw:
        return "", "", [], "missing --additional-mcp-config"
    try:
        mcp_doc = json.loads(mcp_raw)
    except ValueError as e:
        return "", "", [], f"--additional-mcp-config invalid JSON: {e}"
    servers = mcp_doc.get("mcpServers") if isinstance(mcp_doc, dict) else None
    dh = servers.get("deckhand") if isinstance(servers, dict) else None
    if not isinstance(dh, dict):
        return "", "", [], "mcpServers.deckhand missing"
    if dh.get("type") != "local":
        return "", "", [], f"mcpServers.deckhand.type must be local, got {dh.get('type')!r}"
    cmd = dh.get("command", "")
    if not isinstance(cmd, str) or not os.path.isabs(cmd):
        return "", "", [], f"mcpServers.deckhand.command must be absolute, got {cmd!r}"
    if dh.get("args") != ["mcp"]:
        return "", "", [], f"mcpServers.deckhand.args must be ['mcp'], got {dh.get('args')!r}"
    if dh.get("tools") != ["*"]:
        return "", "", [], f"mcpServers.deckhand.tools must be ['*'], got {dh.get('tools')!r}"
    if dh.get("env") != EXPECTED_MCP_ENV:
        return "", "", [], f"mcpServers.deckhand.env mismatch: {dh.get('env')!r}"
    MCP = dh

    if not UUID_RE.match(session_id):
        return "", "", [], f"invalid --session-id: {session_id!r}"

    return plugin_dir, session_id, user_args, ""


def load_hooks(plugin_dir):
    with open(os.path.join(plugin_dir, "hooks", "hooks.json")) as f:
        doc = json.load(f)
    raw = doc.get("hooks", {})
    parsed = {}
    for event, entries in raw.items():
        cmds = []
        for entry in entries:
            if isinstance(entry, dict) and entry.get("type") == "command" and entry.get("bash"):
                cmds.append(entry["bash"])
        if cmds:
            parsed[event] = cmds
    return parsed


def expand_env_ref(val):
    m = re.fullmatch(r"\$\{([A-Za-z_][A-Za-z0-9_]*)\}", val)
    if m:
        return os.environ.get(m.group(1), "")
    return val


def mcp_session(env, calls):
    p = subprocess.Popen([MCP["command"]] + MCP["args"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env, text=True)
    msgs = [
        {"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "fake-copilot", "version": "0"}}},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
    ]
    msgs += [{"jsonrpc": "2.0", "id": i + 1, "method": m, "params": pr} for i, (m, pr) in enumerate(calls)]
    replies = []
    for m in msgs:
        p.stdin.write(json.dumps(m) + "\n")
        p.stdin.flush()
        if "id" in m:
            r = json.loads(p.stdout.readline())
            if r.get("id") != m["id"]:
                raise ValueError(f"reply id {r.get('id')} for {m['id']}")
            replies.append(r.get("result", r.get("error")))
    p.stdin.close()
    p.wait(timeout=10)
    return replies


def mcp_check():
    if MCP is None:
        return "no mcpServers.deckhand"
    env = {k: os.environ[k] for k in ("PATH", "HOME") if k in os.environ}
    for k, v in MCP["env"].items():
        env[k] = expand_env_ref(v)
    init, tools, state = mcp_session(env, [("tools/list", {}), ("tools/call", {"name": "state", "arguments": {}})])
    if "Deckhand" not in init.get("instructions", ""):
        return "no instructions"
    ro = {t["name"]: t["annotations"]["readOnlyHint"] for t in tools["tools"]}
    if not ro.get("state") or ro.get("show_file") or ro.get("browser_click") is not False:
        return f"readOnlyHint wrong: {ro}"
    body = json.loads(state["content"][0]["text"])
    if state["isError"] or not body.get("ok"):
        return "state failed: " + state["content"][0]["text"][:200]
    env["DECKHAND_CLAUDE_TOKEN"] = "0" * 64
    _, wrong = mcp_session(env, [("tools/call", {"name": "browser_tabs", "arguments": {}})])
    if not wrong["isError"] or "refused" not in wrong["content"][0]["text"]:
        return "a wrong token was not refused: " + wrong["content"][0]["text"][:200]
    return ""


def read_message():
    line = sys.stdin.readline()
    if not line:
        return None
    if PASTE_START in line and PASTE_END not in line:
        parts = [line]
        while True:
            more = sys.stdin.readline()
            if not more:
                break
            parts.append(more)
            if PASTE_END in more:
                break
        line = "".join(parts)
    return line.replace(PASTE_START, "").replace(PASTE_END, "").rstrip("\r\n")


class FakeCopilot:
    def __init__(self, cwd, session_id, hooks):
        self.cwd = cwd
        self.session_id = session_id
        self.hooks = hooks
        self.started = False

    def run_hook(self, event, payload):
        for cmd in self.hooks.get(event, []):
            try:
                p = subprocess.run(["/bin/sh", "-c", cmd], input=json.dumps(payload), capture_output=True, text=True, timeout=10)
                log({"hook": event, "exit": p.returncode, "out": p.stdout, "err": p.stderr[-300:], "session_id": self.session_id, "source": payload.get("source", "")})
            except subprocess.TimeoutExpired:
                log({"hook": event, "timeout": True, "session_id": self.session_id})

    def fire_session_start(self):
        if self.started:
            return
        self.started = True
        source = os.environ.get("FAKE_COPILOT_SOURCE", "startup")
        self.run_hook("sessionStart", {
            "sessionId": self.session_id,
            "timestamp": int(time.time() * 1000),
            "cwd": self.cwd,
            "source": source,
            "model": "gpt-5",
        })
        out(f"FAKE COPILOT SESSION STARTED {self.session_id}")

    def turn(self, text):
        log({"prompt": text, "session_id": self.session_id})
        lead = text.lstrip(" \t\n")
        if lead[:1] == "/":
            out("SLASH COMMAND RAN: " + lead)
        elif lead[:1] == "!" and not lead.startswith(("!start", "!mcp", "!exit", "!quit")):
            out("SHELL MODE: " + lead)
        for w in text.split():
            if w.startswith("@") and len(w) > 1:
                out("MENTION POPUP: " + w)

        if text == "!start":
            self.fire_session_start()
            return
        if text == "!quit":
            sys.exit(0)
        if text.startswith("!exit"):
            parts = text.split()
            sys.exit(int(parts[1]) if len(parts) > 1 else 1)

        if not self.started:
            self.fire_session_start()

        self.run_hook("userPromptSubmitted", {
            "sessionId": self.session_id,
            "timestamp": int(time.time() * 1000),
            "cwd": self.cwd,
            "prompt": text,
        })
        out("PROMPT: " + text.replace("\n", " | "))
        osc("working:app=copilot")

        if text == "!mcp":
            try:
                why = mcp_check()
            except Exception as e:  # noqa: BLE001
                why = f"{type(e).__name__}: {e}"
            out(("FAKE MCP BAD: " + why) if why else "FAKE MCP OK state, wrong token refused")

        time.sleep(int(os.environ.get("FAKE_COPILOT_TURN_MS", "350")) / 1000)

        self.run_hook("agentStop", {
            "sessionId": self.session_id,
            "timestamp": int(time.time() * 1000),
            "cwd": self.cwd,
            "last_assistant_message": "Done.",
        })
        osc("done:app=copilot")
        out("done")


def main():
    tok_file = os.environ.get("FAKE_COPILOT_TOKEN_FILE", "")
    tok = os.environ.get("DECKHAND_CLAUDE_TOKEN", "")
    if tok_file and tok:
        with open(tok_file, "a") as f:
            f.write(tok + "\n")

    plugin_dir, session_id, user_args, bad = check_args(sys.argv[1:])
    log({
        "argv": sys.argv[1:],
        "plugin_dir": plugin_dir,
        "session_id": session_id,
        "user_args": user_args,
        "bad": bad,
        "mcp_ok": MCP is not None,
        "no_token_in_argv": (not tok) or all(tok not in a for a in sys.argv[1:]),
    })
    if bad:
        out("FAKE COPILOT ARGS BAD: " + bad)
        sys.exit(3)

    hooks = load_hooks(plugin_dir)
    out("FAKE COPILOT ARGS OK " + session_id)
    out(f"FAKE COPILOT HOOKS OK {len(hooks)}")

    # Enable bracketed paste and report OSC 7501 idle
    sys.stdout.write(ESC + "[?2004h")
    sys.stdout.flush()
    osc("idle:app=copilot")

    fake = FakeCopilot(os.getcwd(), session_id, hooks)
    if os.environ.get("FAKE_COPILOT_DEFER_START") != "1":
        fake.fire_session_start()
    else:
        out("FAKE COPILOT WAITING START")

    while True:
        msg = read_message()
        if msg is None:
            return
        if not msg:
            continue
        fake.turn(msg)


if __name__ == "__main__":
    main()
