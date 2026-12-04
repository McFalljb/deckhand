#!/usr/bin/env python3
"""A fake pi bridge for tests/scripts/action-items.sh.

Connects to Deckhand's socket (DECKHAND_SOCKET, DECKHAND_TOKEN), announces
pi.session and working pi.status, publishes two action items via action_items.set,
handles pi.action_item_answer by transitioning items to answered_pending and
re-publishing action_items.set, and simulates turn-end delivery when "deliver"
is typed into stdin.
"""
import json
import os
import select
import socket
import sys

log_path = os.environ.get("ACTION_ITEMS_LOG", "")


def note(line):
    print(line, flush=True)
    if log_path:
        with open(log_path, "a", encoding="utf-8") as f:
            f.write(line + "\n")


sock = socket.socket(socket.AF_UNIX)
sock.connect(os.environ["DECKHAND_SOCKET"])
seq = 0


def send(msg):
    global seq
    seq += 1
    msg.setdefault("v", 1)
    msg.setdefault("id", f"fb-{seq}")
    sock.sendall((json.dumps(msg) + "\n").encode("utf-8"))


items = [
    {
        "id": "ai-1",
        "rev": 1,
        "title": "Choose cache strategy",
        "context": "## Context\n\nPick the cache backend for [docs](file:///etc/passwd).\n\n- Redis is shared\n- SQLite is local",
        "mode": "single",
        "options": [
            {"label": "Redis", "description": "Shared across workers"},
            {"label": "SQLite", "description": "Embedded on disk"},
        ],
        "allow_free_text": True,
        "default_plan": "Keep in-memory cache for now",
        "status": "open",
        "answer_selected": [],
        "answer_text": "",
    },
    {
        "id": "ai-2",
        "rev": 1,
        "title": "Target release branch?",
        "context": "Which branch should this PR target?",
        "mode": "open",
        "options": [],
        "allow_free_text": True,
        "default_plan": "",
        "status": "open",
        "answer_selected": [],
        "answer_text": "",
    },
]


def publish():
    send({"type": "action_items.set", "items": items})


print("\x1b[2J\x1b[H\x1b[1mpi\x1b[0m  fake action-items bridge\n", flush=True)
send({"id": "h", "type": "hello", "token": os.environ["DECKHAND_TOKEN"]})
send({"id": "s", "type": "pi.session", "pi_session_id": "act-sess-1", "session_file": "", "cwd": os.getcwd()})
send({"id": "st", "type": "pi.status", "agent": "working", "waiting": False, "blockers": []})
publish()

buf = b""
typed = b""
fds = [sock, sys.stdin]
while True:
    r, _, _ = select.select(fds, [], [], 1)
    if sys.stdin in r:
        data = os.read(sys.stdin.fileno(), 4096)
        if not data:
            fds.remove(sys.stdin)
            continue
        typed += data.replace(b"\r", b"\n")
        while b"\n" in typed:
            line, typed = typed.split(b"\n", 1)
            cmd = line.decode(errors="replace").strip()
            if cmd == "deliver":
                delivered_ids = [it["id"] for it in items if it["status"] == "answered_pending"]
                items = [it for it in items if it["status"] != "answered_pending"]
                publish()
                send({"type": "pi.status", "agent": "idle", "waiting": False, "blockers": []})
                note("delivered " + ",".join(delivered_ids))
    if sock not in fds or sock not in r:
        continue
    data = sock.recv(1 << 20)
    if not data:
        fds.remove(sock)
        continue
    buf += data
    while b"\n" in buf:
        raw, buf = buf.split(b"\n", 1)
        try:
            m = json.loads(raw)
        except ValueError:
            continue
        if m.get("type") != "pi.action_item_answer":
            continue
        iid = m.get("item_id", "")
        sel = m.get("selected") or []
        txt = m.get("text") or ""
        found = False
        for it in items:
            if it["id"] == iid:
                it["status"] = "answered_pending"
                it["answer_selected"] = sel
                it["answer_text"] = txt
                found = True
                break
        if not found:
            send({"id": m["id"], "type": "result", "result": {"ok": False, "error": "no such item"}})
            continue
        note(f"answer {iid} selected={json.dumps(sel)} text={json.dumps(txt)}")
        publish()
        send({"id": m["id"], "type": "result", "result": {"ok": True}})
