#!/usr/bin/env python3
"""A fake pi for tests/scripts/prompt-rail.sh (never the real one): a prompt `> ` in line mode (the
terminal echoes what is typed), and each message reported to Deckhand as pi's bridge reports a
turn (integrations/pi/extensions/bridge): pi.status working with its prompt_title, then
FAKE_PI_ANSWER_LINES (default 12) lines `answer line N to: <first line>`, then pi.status idle.
A bracketed paste is one message, whatever its lines. Three commands that are not prompts (no
status): `!trust` (a folder-trust dialog, answered with Return), `!menu` (a numbered menu, answered
with its number) and `!login` (an API key, read without echo); each prints what it read as
`<what> DONE`, never the key. Connects with DECKHAND_SOCKET and DECKHAND_TOKEN (the tab's): hello,
pi.session, pi.status; Deckhand's replies go to FAKE_PI_LOG when it is set."""
import json
import os
import socket
import sys
import termios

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


def main():
    send({"id": "h", "type": "hello", "token": os.environ["DECKHAND_TOKEN"]})
    send({"id": "s", "type": "pi.session", "pi_session_id": "cccc-1", "session_file": "", "cwd": os.getcwd()})
    status("idle")
    sys.stdout.write(ESC + "[?2004h")  # bracketed paste, as pi's editor turns on
    out("FAKE PI PROMPTS READY")
    while True:
        sys.stdout.write("> ")
        sys.stdout.flush()
        line = read_line()
        if line is None:
            return
        if not line.strip():
            continue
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
        status("working", line)
        first = line.split("\n")[0]
        for i in range(1, ANSWER + 1):
            out(f"answer line {i} to: {first}")
        status("idle")


main()
