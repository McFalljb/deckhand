#!/usr/bin/env python3
"""The stand-in for every coding agent. Never a real one, no model, no network.

Deckhand starts it in an agent's tab as `agent.py KIND ARGS…`. It connects as that agent does, with
the token it was given, then does what the runner tells it over a socket of its own: send a request,
run the CLI, exit. So a step taken `as` an agent goes through that agent's real process and token.

Beside this file's folder is agents/. Each start leaves agents/<pid>.json there; once a scenario
gives the agent a name (`agent = "anna"`), agents/anna/ holds
  conversation   the conversation's id
  started        "new" or "resumed"
  heard          what reached it, one prompt a line
  skills         Claude Code only: the skills it was offered when it started, each name and its text
KIND `pi` also stands in for `pi --mode json` (a job's run): the prompt's first word says what to do.
"""
import json
import os
import re
import signal
import socket
import subprocess
import sys
import threading
import time
import uuid

HERE = os.path.dirname(os.path.dirname(os.path.realpath(__file__)))
OUT = f"{HERE}/agents"
HOME = os.environ["HOME"]


def option(args, *names):
    return next((args[i + 1] for i, a in enumerate(args[:-1]) if a in names), "")


class Agent:
    def __init__(self, kind, args):
        self.kind, self.args, self.name, self.heard, self.skills = kind, args, "", [], None
        self.lock = threading.RLock()
        self.path = os.environ.get("DECKHAND_SOCKET", "")
        self.token = os.environ.get("DECKHAND_TOKEN") or os.environ.get("DECKHAND_CLAUDE_TOKEN") or ""
        file = option(args, "--session")
        resume = option(args, "--resume", "-r") or (args[1] if args[:1] == ["resume"] else "")
        if file:
            with open(file) as f:
                resume = json.loads(f.readline())["id"]
        self.started = "resumed" if resume else "new"
        self.id = resume or option(args, "--session-id") or str(uuid.uuid4())
        self.file = file
        self.link = None
        self.ready = threading.Event()

    # ---- what the runner sees ----
    def note(self):
        with self.lock:
            files = {f"{os.getpid()}.json": json.dumps({"pid": os.getpid(), "kind": self.kind, "args": self.args, "cwd": os.getcwd(),
                                                        "ready": self.ready.is_set()})}
            if self.name:
                os.makedirs(f"{OUT}/{self.name}", exist_ok=True)
                files.update({f"{self.name}/conversation": self.id, f"{self.name}/started": self.started,
                              f"{self.name}/heard": "".join(h + "\n" for h in self.heard)})
                if self.skills is not None:
                    files[f"{self.name}/skills"] = "".join(f"{k}\n{text}\n" for k, text in self.skills)
            for f, text in files.items():
                with open(f"{OUT}/.{os.getpid()}", "w") as t:
                    t.write(text)
                os.replace(f"{OUT}/.{os.getpid()}", f"{OUT}/{f}")

    def hear(self, text):
        with self.lock:
            self.heard.append(text)
            print(f"heard: {text}", flush=True)
            self.note()

    # ---- the runner's orders ----
    def serve(self):
        s = socket.socket(socket.AF_UNIX)
        s.bind(f"{OUT}/{os.getpid()}.sock")
        s.listen(8)
        while True:
            c, _ = s.accept()
            threading.Thread(target=self.order, args=(c,), daemon=True).start()

    def order(self, c):
        with c, c.makefile("rw") as f:
            o = json.loads(f.readline())
            try:
                if "name" in o:
                    self.name = o["name"]
                    self.note()
                    r = {}
                elif "send" in o:
                    r = self.send(o["send"])
                elif "cli" in o:
                    p = subprocess.run([self.cli(), *map(str, o["cli"])], input=o.get("stdin", ""), capture_output=True, text=True, timeout=60)
                    r = {"exit": p.returncode, "out": p.stdout, "err": p.stderr}
                else:
                    os._exit(o["exit"])
            except Exception as e:  # the runner says it, with the step
                r = {"trouble": f"{type(e).__name__}: {e}"}
            f.write(json.dumps(r) + "\n")
            f.flush()

    def cli(self):
        return os.environ["DECKHAND_CLI"]

    # ---- the core ----
    def dial(self):
        s = socket.socket(socket.AF_UNIX)
        s.connect(self.path)
        f = s.makefile("rw")
        f.write(json.dumps({"id": "hello", "v": 1, "type": "hello", "token": self.token}) + "\n")
        f.flush()
        r = json.loads(f.readline())["result"]
        if not r["ok"]:
            raise ConnectionError(f"hello: {r['error']}")
        return f, r["data"]

    def send(self, message):
        """One request on a connection of its own; waits for a pending one's end."""
        f, _ = self.dial()
        with f:
            f.write(json.dumps({"id": "1", "v": 1, **message}) + "\n")
            f.flush()
            request = None
            for line in f:
                m = json.loads(line)
                if m.get("id") == "1":
                    if not m["result"].get("pending"):
                        return m
                    request = m["request_id"]
                elif m.get("event") == "finished" and m.get("request_id") == request:
                    return m
        raise ConnectionError("the core closed the connection")


class Pi(Agent):
    """The bridge: one connection held open, a session report, and Deckhand's requests answered."""

    def run(self):
        if not self.file:
            folder = option(self.args, "--session-dir") or f"{HOME}/.pi/agent/sessions/--{os.getcwd().lstrip('/').replace('/', '-')}--"
            os.makedirs(folder, exist_ok=True)
            self.file = f"{folder}/{time.strftime('%Y-%m-%dT%H-%M-%S-000Z')}_{self.id}.jsonl"
            with open(self.file, "w") as f:
                f.write(json.dumps({"type": "session", "version": 3, "id": self.id, "cwd": os.getcwd()}) + "\n")
        print("pi (a stand-in)", flush=True)
        while self.path:
            try:
                self.hold()
            except (OSError, ValueError) as e:
                print(f"bridge: {e}", flush=True)
            time.sleep(0.2)
        signal.pause()

    def hold(self):
        f, hello = self.dial()
        self.token = hello.get("reconnect_token", self.token)
        with f:
            def put(m):
                f.write(json.dumps({"v": 1, **m}) + "\n")
                f.flush()
            put({"id": "s", "type": "pi.session", "pi_session_id": self.id, "session_file": self.file, "cwd": os.getcwd()})
            put({"id": "t", "type": "pi.status", "agent": "idle", "waiting": False, "blockers": []})
            for line in f:
                m = json.loads(line)
                if m.get("id") == "t":
                    self.ready.set()
                    self.note()
                if m.get("type") == "pi.prompt":
                    self.hear(m["text"])
                if m.get("type") == "peer.deliver":
                    self.hear(m["payload"])
                if str(m.get("type", "")).startswith(("pi.", "panel.", "peer.")):
                    put({"id": m["id"], "type": "result", "result": {"ok": True}})


class Claude(Agent):
    """Claude Code (and Codex, which takes its hooks on its command line): the plugin's hooks run at
    the start, for each message typed into its terminal, and when its turn ends."""

    def run(self):
        plugin = option(self.args, "--plugin-dir")
        with open(f"{plugin}/hooks/hooks.json") as f:
            self.hooks = json.load(f)["hooks"]
        self.plugin = plugin
        self.skills = sorted((k, open(f"{place}/{k}/SKILL.md").read()) for place in (*(f"{p}/skills" for f, p in zip(self.args, self.args[1:]) if f == "--plugin-dir"), f"{HOME}/.claude/skills") if os.path.isdir(place)
                             for k in os.listdir(place) if os.path.isfile(f"{place}/{k}/SKILL.md"))
        self.hook("SessionStart", source="resume" if self.started == "resumed" else "startup", model="stand-in")
        self.ready.set()
        self.note()
        print("\x1b[?2004hclaude (a stand-in)\n> ", end="", flush=True)  # it takes pasted text, as the real one
        for line in sys.stdin:
            text = re.sub(r"\x1b\[20[01]~", "", line).strip()
            if text:
                self.hook("UserPromptSubmit", prompt=text)
                self.hear(text)
                self.hook("Stop", last_assistant_message="Done.")

    def cli(self):
        return f"{self.plugin}/bin/deckhand"

    def hook(self, event, **data):
        data = {"session_id": self.id, "transcript_path": "", "cwd": os.getcwd(), "hook_event_name": event, **data}
        for group in self.hooks.get(event, []):
            for h in group["hooks"]:
                subprocess.run(["/bin/sh", "-c", h["command"]], input=json.dumps(data), text=True, capture_output=True, timeout=30,
                               env={**os.environ, "CLAUDE_PLUGIN_ROOT": self.plugin, "CLAUDE_PROJECT_DIR": os.getcwd()})


def job(args):
    """A job's run: `REPORT text` answers with that text, `FAIL` fails, `HANG` works until it is stopped."""
    prompt = args[args.index("--") + 1] if "--" in args else args[-1]
    word, _, rest = prompt.strip().partition(" ")

    def put(o):
        print(json.dumps(o), flush=True)
    put({"type": "session", "version": 3, "id": option(args, "--session-id") or str(uuid.uuid4()), "cwd": os.getcwd()})
    put({"type": "agent_start"})
    while word == "HANG":
        put({"type": "tool_execution_start", "toolCallId": str(time.time()), "toolName": "read", "args": {"path": str(time.time())}})
        time.sleep(0.5)
    m = {"role": "assistant", "content": [{"type": "text", "text": rest}], "stopReason": "error" if word == "FAIL" else "stop",
         "usage": {"input": 1, "output": 1, "totalTokens": 2, "cost": {"total": 0.01}}}
    if word == "FAIL":
        m["errorMessage"] = "the stand-in was told to fail"
    put({"type": "message_end", "message": m})
    put({"type": "turn_end", "message": m, "toolResults": []})
    put({"type": "agent_end", "messages": [m]})
    put({"type": "agent_settled"})
    sys.exit(1 if word == "FAIL" else 0)


def main():
    kind, args = sys.argv[1], sys.argv[2:]
    if "--version" in args:
        return print({"pi": "1.4.0", "claude": "2.1.300 (Claude Code)"}.get(kind, "0.0.0"))
    if kind == "pi" and option(args, "--mode") == "json":
        return job(args)
    if kind not in ("pi", "claude"):
        with open(f"{OUT}/UNEXPECTED", "a") as f:
            f.write(f"{kind} {args}\n")
        sys.exit(f"parity: no stand-in for {kind}: a scenario must not start it")
    a = {"pi": Pi, "claude": Claude}[kind](kind, args)
    threading.Thread(target=a.serve, daemon=True).start()
    a.run()


if __name__ == "__main__":
    main()
