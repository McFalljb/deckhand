#!/usr/bin/env python3
"""A fake pi for tests/scripts/prompt-rail.sh (never the real one): a prompt `> ` in line mode (what
is typed is not echoed: pi's editor is cleared when a message is sent), and each message drawn as
pi draws a user message (UserMessageComponent: Markdown on its own background, one column and one
line of padding, **bold**, _italic_ and `code` without their marks; no OSC 133 zone: pi 1.5 and
later write none in regular mode, tests/pi-tui/capture.mjs has pi's own bytes) and reported to Deckhand as pi's bridge reports a turn (integrations/pi/extensions/bridge): pi.status
working with its prompt_title, then FAKE_PI_ANSWER_LINES (default 12) lines `answer line N to:
<first line>`, then pi.status idle. FAKE_PI_SESSION_FILE: pi's session file (JSON lines, as pi
writes them): its user messages and answers are drawn at the start, as pi draws a resumed session,
each message sent is appended to it (with its answer), and pi.session names it.
FAKE_PI_START_DELAY: seconds before anything is drawn (a slow start; the bridge has reported).
A bracketed paste is one message, whatever its lines. Three commands that are not prompts (no
status): `!trust` (a folder-trust dialog, answered with Return), `!menu` (a numbered menu, answered
with its number) and `!login` (an API key, read without echo); each prints what it read as
`<what> DONE`, never the key. Connects with DECKHAND_SOCKET and DECKHAND_TOKEN (the tab's): hello,
pi.session, pi.status; Deckhand's replies go to FAKE_PI_LOG when it is set. As pi 1.0 and later, it
runs full screen (the alternate screen) unless its arguments say `--tui-mode regular`; each start's
arguments go to FAKE_PI_ARGV (a JSON line) when it is set."""
import json
import os
import re
import socket
import sys
import termios
import time

ESC = "\x1b"
PASTE_START, PASTE_END = ESC + "[200~", ESC + "[201~"
ANSWER = int(os.environ.get("FAKE_PI_ANSWER_LINES", "12"))

sock = socket.socket(socket.AF_UNIX)
sock.connect(os.environ["DECKHAND_SOCKET"])
sock.setblocking(False)


def send(m):
    m.setdefault("v", 1)
    sock.setblocking(True)
    sock.sendall((json.dumps(m) + "\n").encode())
    sock.setblocking(False)
    try:  # replies: logged (FAKE_PI_LOG), else dropped
        while True:
            b = sock.recv(65536)
            if not b:
                break
            if os.environ.get("FAKE_PI_LOG"):
                with open(os.environ["FAKE_PI_LOG"], "ab") as f:
                    f.write(b)
    except BlockingIOError:
        pass


def status(agent, title=""):
    m = {"id": "st", "type": "pi.status", "agent": agent, "waiting": False, "blockers": []}
    if title:
        m["prompt_title"] = title
    send(m)


def out(s):
    sys.stdout.write(s + "\r\n")
    sys.stdout.flush()


def read_line(echo=True):
    fd = sys.stdin.fileno()
    old = termios.tcgetattr(fd)
    if not echo:
        new = termios.tcgetattr(fd)
        new[3] &= ~termios.ECHO
        termios.tcsetattr(fd, termios.TCSANOW, new)
    try:
        line = sys.stdin.readline()
        if line and PASTE_START in line and PASTE_END not in line:
            parts = [line]
            while True:
                more = sys.stdin.readline()
                if not more:
                    break
                parts.append(more)
                if PASTE_END in more:
                    break
            line = "".join(parts)
    finally:
        termios.tcsetattr(fd, termios.TCSANOW, old)
    if not line:
        return None
    return line.replace(PASTE_START, "").replace(PASTE_END, "").rstrip("\r\n")


SESSION = os.environ.get("FAKE_PI_SESSION_FILE", "")
BG = ESC + "[48;5;236m"


def draw_user(text):
    """A user message as pi draws it (see the top)."""
    md = re.sub(r"\*\*(.+?)\*\*|`(.+?)`|(?<!\w)_(.+?)_(?!\w)", lambda m: next(g for g in m.groups() if g is not None), text)
    out(BG + ESC + "[K" + ESC + "[0m")
    for line in md.split("\n"):
        out(BG + " " + line + ESC + "[K" + ESC + "[0m")
    out(BG + ESC + "[K" + ESC + "[0m")


def answer(first):
    for i in range(1, ANSWER + 1):
        out(f"answer line {i} to: {first}")


def history():
    """The session file's messages, drawn as pi draws a resumed session."""
    if not SESSION or not os.path.exists(SESSION):
        return
    for line in open(SESSION, encoding="utf-8"):
        try:
            e = json.loads(line)
        except ValueError:
            continue
        m = e.get("message") or {}
        if e.get("type") != "message":
            continue
        content = m.get("content")
        text = content if isinstance(content, str) else "\n".join(p.get("text", "") for p in content or [] if p.get("type") == "text")
        if m.get("role") == "user":
            draw_user(text)
        elif m.get("role") == "assistant":
            out(text)


def remember(text):
    if not SESSION:
        return
    import datetime
    now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z"
    with open(SESSION, "a", encoding="utf-8") as f:
        f.write(json.dumps({"type": "message", "timestamp": now, "message": {"role": "user", "content": [{"type": "text", "text": text}]}}) + "\n")
        f.write(json.dumps({"type": "message", "timestamp": now, "message": {"role": "assistant", "content": [{"type": "text", "text": f"answered: {text.splitlines()[0]}"}]}}) + "\n")


def main():
    if os.environ.get("FAKE_PI_ARGV"):
        with open(os.environ["FAKE_PI_ARGV"], "a", encoding="utf-8") as f:
            f.write(json.dumps({"argv": sys.argv[1:]}) + "\n")
    args = sys.argv[1:]
    mode = next((args[i + 1] for i in range(len(args) - 1) if args[i] == "--tui-mode"), "fullscreen")
    if mode != "regular":  # pi's default since 1.0: full screen, no scrollback
        sys.stdout.write(ESC + "[?1049h")
    send({"id": "h", "type": "hello", "token": os.environ["DECKHAND_TOKEN"]})
    send({"id": "s", "type": "pi.session", "pi_session_id": "cccc-1", "session_file": SESSION, "cwd": os.getcwd()})
    status("idle")
    time.sleep(float(os.environ.get("FAKE_PI_START_DELAY", "0")))  # a slow start: nothing drawn yet
    history()
    sys.stdout.write(ESC + "[?2004h")  # bracketed paste, as pi's editor turns on
    out("FAKE PI PROMPTS READY")
    if SESSION:  # how many times this session's pi started (a reload starts another)
        with open(SESSION + ".starts", "a") as f:
            f.write("x")
        out(f"FAKE PI STARTS: {os.path.getsize(SESSION + '.starts')}")
    while True:
        sys.stdout.write("> ")
        sys.stdout.flush()
        line = read_line(echo=False)
        if line is None:
            return
        if not line.strip():
            continue
        out("")  # the editor cleared
        if line == "!trust":
            out("Do you trust the files in this folder?")
            out("❯ 1. Yes, proceed")
            out("  2. No, exit")
            read_line()
            out("TRUST DONE")
            continue
        if line == "!menu":
            out("Pick a model:")
            out("  1. alpha")
            out("  2. beta")
            read_line()
            out("MENU DONE")
            continue
        if line == "!login":
            sys.stdout.write("Paste your API key: ")
            sys.stdout.flush()
            read_line(echo=False)
            out("")
            out("LOGIN DONE")
            continue
        if line.startswith("/"):  # a command: reported, but no message drawn or kept
            status("working", line)
            answer(line)
            status("idle")
            continue
        draw_user(line)
        status("working", line)
        remember(line)
        answer(line.split("\n")[0])
        status("idle")


main()
