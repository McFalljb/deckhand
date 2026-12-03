#!/usr/bin/env python3
"""A fake `agy` (Google's Antigravity CLI) for Deckhand's Antigravity-tab scene (tests/scripts/agy.sh;
never the real one: no network, no ~/.gemini, no model).

Deckhand starts it in an Antigravity tab's PTY as `fake-agy.py [--conversation ID] <user flags>`
(DECKHAND_AGY_CMD replaces AGY_TAB_CMD, which would add `--app_data_dir antigravity-acp` before them;
src/core/agy.odin). It behaves like agy 1.5.18 where Deckhand can see it (the spike's findings):

- Checks the command line: only flags Deckhand passes on (--model, --effort, --mode, --add-dir,
  --agent, --dangerously-skip-permissions, --sandbox) and --conversation <uuid>; never --settings,
  --gemini_dir, --app_data_dir (the script's own), print mode or a word. Prints `FAKE AGY ARGS OK
  <argv>` (else `FAKE AGY ARGS BAD: <why>` and exit 3).
- Checks the environment: no Claude/Codex account variable, no AGY_CLI_DISABLE_AUTO_UPDATE, no
  GEMINI_HOME, and no DECKHAND_AGY_ACP (standalone agy tabs receive Deckhand's hook socket/token
  env for agy-plugin hooks, never ACP mode). Prints `FAKE AGY ENV OK` (else `FAKE AGY ENV BAD: <name>`).
- Asks the terminal `OSC 7501 ; ?` (BEL, as agy does). Answered: reports as agy does: at its
  start `blocked:kind=auth` ("Sign in required") then, 30 ms later, `idle`; no answer: no reports
  at all (`FAKE AGY NO 7501`).
- Bracketed paste on; each line typed: `PROMPT: <text>`, `working`, FAKE_AGY_TURN_MS (default 300),
  then `done` with the reply as msg. `!perm`: `blocked:kind=permission` ("Approve Bash: echo hi")
  until a line `y` (working, then done) or `n` (idle: a denied turn ends without done).
  `!exit N`: exits N. `/exit`: OSC 2 (empty title), idle, exit 0.
- `--agent signed-out` (a flag Deckhand passes through): agy stays signed out: `blocked:kind=auth`
  and `FAKE AGY SIGNED OUT` until a line `login`, then idle.
- FAKE_AGY_LOG: JSON lines {"argv", "env_ok", "osc"}.
"""

import base64
import json
import os
import select
import sys
import termios
import time
import tty

ESC = "\x1b"
BEL = "\x07"
PASTE_START = ESC + "[200~"
PASTE_END = ESC + "[201~"
LOG = os.environ.get("FAKE_AGY_LOG", "")
VALUE_FLAGS = {"--model", "--effort", "--mode", "--add-dir", "--agent", "--conversation", "--gemini_dir", "--app_data_dir"}
SWITCHES = {"--dangerously-skip-permissions", "--sandbox"}
NEVER_ENV = ("DECKHAND_CLAUDE_ACCOUNT", "DECKHAND_CODEX_ACCOUNT", "AGY_CLI_DISABLE_AUTO_UPDATE", "GEMINI_HOME", "DECKHAND_AGY_ACP")


def log(obj):
    if LOG:
        with open(LOG, "a") as f:
            f.write(json.dumps(obj) + "\n")


def out(s):
    b = s.encode()
    while b:
        n = os.write(1, b)
        b = b[n:]


def report(fields, msg=""):
    fields += ":app=antigravity"  # agy's order: state, kind, app, msg
    if msg:
        fields += ":msg=" + base64.b64encode(msg.encode()).decode()
    out(ESC + "]7501;" + fields + BEL)


def check_args(argv):
    i = 0
    while i < len(argv):
        a = argv[i]
        name, eq, val = a.partition("=")
        if name in VALUE_FLAGS:
            if not eq:
                if i + 1 >= len(argv) or argv[i + 1].startswith("-"):
                    return name + " without a value"
                val = argv[i + 1]
                i += 1
            if name == "--conversation" and (len(val) != 36 or val.count("-") != 4):
                return "--conversation " + val + " is not a UUID"
        elif name in SWITCHES:
            if eq and val not in ("true", "false"):
                return a + ": a switch"
        else:
            return "not a flag Deckhand passes: " + a
        i += 1
    return ""


def handshake():
    """Asks OSC 7501 ; ? (raw, so the answer is not echoed); the answer's body, or None."""
    fd = 0
    old = termios.tcgetattr(fd)
    tty.setraw(fd)
    try:
        out(ESC + "]7501;?" + BEL)
        buf = b""
        end = time.time() + 3.0
        while time.time() < end:
            r, _, _ = select.select([fd], [], [], 0.2)
            if not r:
                continue
            buf += os.read(fd, 256)
            for term in (b"\x07", b"\x1b\\"):
                j = buf.find(term)
                if j >= 0:
                    body = buf[:j].decode(errors="replace")
                    k = body.find("7501;")
                    return body[k + 5:] if k >= 0 else body
        return None
    finally:
        termios.tcsetattr(fd, termios.TCSADRAIN, old)


def read_message():
    line = sys.stdin.readline()
    if not line:
        return None
    if PASTE_START in line and PASTE_END not in line:
        while True:
            more = sys.stdin.readline()
            if not more:
                break
            line += more
            if PASTE_END in more:
                break
    return line.replace(PASTE_START, "").replace(PASTE_END, "").rstrip("\r\n")


def main():
    argv = sys.argv[1:]
    why = check_args(argv)
    bad_env = [n for n in NEVER_ENV if n in os.environ]
    gemini_dir = ""
    app_data_dir = ""
    user_argv = []
    i = 0
    while i < len(argv):
        if argv[i] == "--gemini_dir" and i + 1 < len(argv):
            gemini_dir = argv[i + 1]
            i += 2
        elif argv[i] == "--app_data_dir" and i + 1 < len(argv):
            app_data_dir = argv[i + 1]
            i += 2
        else:
            user_argv.append(argv[i])
            i += 1
    log({
        "argv": user_argv,
        "gemini_dir": gemini_dir,
        "app_data_dir": app_data_dir,
        "file_storage": os.environ.get("AGY_CLI_FORCE_FILE_TOKEN_STORAGE", ""),
        "env_ok": not bad_env,
    })
    if why:
        out("FAKE AGY ARGS BAD: " + why + "\r\n")
        sys.exit(3)
    out("FAKE AGY ARGS OK " + " ".join(user_argv) + "\r\n")
    if gemini_dir:
        out("FAKE AGY DIR " + gemini_dir + "\r\n")
    if "--conversation" in argv:
        out("resume " + argv[argv.index("--conversation") + 1] + "\r\n")
    out(("FAKE AGY ENV BAD: " + ",".join(bad_env)) if bad_env else "FAKE AGY ENV OK")
    out("\r\n")
    answer = handshake()
    osc = answer is not None and answer.startswith("?")
    log({"osc": osc, "answer": answer})
    if not osc:
        out("FAKE AGY NO 7501\r\n")
    status = report if osc else (lambda *a, **k: None)
    # every start: a moment of "Sign in required", then idle (agy 1.5.18)
    status("state=blocked:kind=auth", "Sign in required")
    if "signed-out" in argv:
        out("FAKE AGY SIGNED OUT\r\n")
        while True:
            line = read_message()
            if line is None:
                return
            if line == "login":
                break
    else:
        time.sleep(0.03)
    out(ESC + "[?2004h")  # bracketed paste
    status("state=idle")
    turn_ms = int(os.environ.get("FAKE_AGY_TURN_MS", "300"))
    while True:
        out("> ")
        line = read_message()
        if line is None:
            break
        if not line:
            continue
        if line == "/exit":
            out(ESC + "]2;" + BEL)
            status("state=idle")
            out("Resume with -c (or command below):\r\n")
            sys.exit(0)
        if line.startswith("!exit"):
            sys.exit(int(line.split()[1]) if len(line.split()) > 1 else 1)
        out("PROMPT: " + line + "\r\n")
        status("state=working")
        if line == "!perm":
            status("state=blocked:kind=permission", "Approve Bash: echo hi")
            answer = read_message()
            if answer != "y":
                out("DENIED\r\n")
                status("state=idle")
                continue
            status("state=working")
        time.sleep(turn_ms / 1000)
        out("Hi! How can I help you today?\r\n")
        status("state=done", "Hi! How can I help you today?")


if __name__ == "__main__":
    main()
