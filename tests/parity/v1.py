"""Drives a real v1 build (Odin), as programs only: its core, session holder and CLI.

Who a step is `as` (README): `user`, Deckhand's window; `atlas`, a control token, as Atlas and the
user's own scripts have; `script`, v1's script caller; or an agent's name, the stand-in in its tab.
"""
import json
import os
import re
import select
import shutil
import signal
import socket
import struct
import subprocess
import sys
import threading
import time

from isolation import AGENTS, MAC, Tracker, clean_env, open_files_outside, processes
from scenario import Miss, Reply, Unreadable, dig, readers, short

ANSWER = 30  # seconds a reply may take
# What a how-to may `ask` to see a fact: these change nothing, so looking can't do what a step should have done.
READS = {"get_state", "list_commands", "changes_list", "job_run_report", "notifications_list", "service_list", "skill_list"}
EVENT = "event"  # the key of an event that says which kind it is
VAGUE = {"command": {"command.type"}, "finished": {"request_id"}}  # kinds that say only that something was sent: a match must also hold one of these, which say what


class Trouble(Exception):
    """v1 didn't start, answer or stop as it must for any scenario."""


class Link:
    """One connection: requests by id, and what else the core sends."""

    def __init__(self):
        self.cond = threading.Condition()
        self.results, self.finished, self.events = {}, {}, []
        self.views, self.state = {}, {}  # what the window is shown, and the state it is told
        self.n, self.open = 0, True

    def take(self, m):
        with self.cond:
            kind = m.get("type")
            if kind == "result":
                self.results[m.get("id")] = m
            elif kind == "finished" or m.get("event") == "finished":
                self.finished[m.get("request_id")] = m
            if kind == "event":
                self.events.append(m)
            elif kind == "view.full":
                self.views = dict(m["views"])
            elif kind == "view.delta":
                self.views.update(m["views"])
            elif kind in ("state.full", "state.delta"):
                self.state.update(m.get("state") or m.get("sections") or {})
            self.cond.notify_all()

    def gone(self):
        with self.cond:
            self.open = False
            self.cond.notify_all()

    def wait(self, what, ready, secs=ANSWER):
        with self.cond:
            deadline = time.monotonic() + secs
            while (got := ready()) is None:  # once per look: ready may take what it finds
                if not self.open or not self.cond.wait(deadline - time.monotonic()):
                    raise Trouble(f"{what}: " + ("no answer in %d s" % secs if self.open else "the core closed the connection"))
            return got

    def ask(self, message):
        self.n += 1
        key = f"r{self.n}"
        self.put({"id": key, "v": 1, **message})
        m = self.wait(json.dumps(message)[:200], lambda: self.results.pop(key, None))
        if m["result"].get("pending"):
            m = self.wait(json.dumps(message)[:200] + " (pending)", lambda: self.finished.pop(m["request_id"], None), 60)
        return m["result"]


class Lines(Link):
    """core.sock with a token: one JSON object a line."""

    def __init__(self, path, token, events=False):
        super().__init__()
        self.s = socket.socket(socket.AF_UNIX)
        self.s.setsockopt(socket.SOL_SOCKET, socket.SO_SNDTIMEO, struct.pack("ll", ANSWER, 0))  # a core that stops reading
        self.s.connect(path)
        self.f = self.s.makefile("rb")
        threading.Thread(target=self._read, daemon=True).start()
        r = self.ask({"type": "hello", "token": token})
        if not r["ok"]:
            raise Trouble(f"hello refused: {r['error']}")
        if events:
            self.ask({"type": "subscribe", "since": 0})

    def put(self, m):
        self.s.sendall((json.dumps(m) + "\n").encode())

    def _read(self):
        try:
            for line in self.f:
                self.take(json.loads(line))
        except (OSError, ValueError):
            pass
        self.gone()

    def close(self):
        self.s.close() if not self.open else self.s.shutdown(socket.SHUT_RDWR)


class Window(Link):
    """The user's window: a stand-in for it (window_relay.c), speaking the window's framed wire. It
    has no page, app, editor view or screen: whatever needs one it answers as "no window"."""

    def __init__(self, relay, path, run, env, track):
        super().__init__()
        with open(f"{run}/window.token") as f:
            token = f.read()
        self.p = subprocess.Popen([relay, path], stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env, start_new_session=True)
        track.add(self.p.pid)
        self.lock = threading.Lock()
        try:
            self._hello(token)
        except Exception:
            self.close()
            raise

    def _hello(self, token):
        self._write((json.dumps({"id": "hello", "v": 1, "type": "hello", "token": token, "framed": True, "snapshot": ["vt"]}) + "\n").encode())
        if not select.select([self.p.stdout], [], [], ANSWER)[0]:
            raise Trouble(f"the window's hello: no answer in {ANSWER} s")
        r = json.loads(self.p.stdout.readline() or b'{"result": {"ok": false, "error": "closed"}}')["result"]
        if not r["ok"]:
            raise Trouble(f"the window's hello was refused: {r['error']}")
        threading.Thread(target=self._read, daemon=True).start()
        self.put({"v": 1, "type": "state.subscribe"})
        self.put({"v": 1, "type": "window.facts", "facts": {"active": False, "unsaved": []}})
        self.put({"v": 1, "type": "view.subscribe", "id": "views", "profile": "desktop", "platform": "macos"})
        self.wait("the window's views", lambda: self.views or None)

    def _write(self, b):
        with self.lock:
            self.p.stdin.write(b)
            self.p.stdin.flush()

    def put(self, m):
        b = json.dumps(m).encode()
        try:
            self._write(struct.pack("<IBI", 0, 1, len(b)) + b)
        except OSError:
            raise Trouble("the core closed the window's link")

    def _read(self):
        f = self.p.stdout
        while len(h := f.read(9)) == 9:
            channel, kind, n = struct.unpack("<IBI", h)
            body = f.read(n)
            if channel != 0 or kind != 1:
                continue
            m = json.loads(body)
            try:
                if m.get("type") == "window.request" and m.get("id"):
                    fit = m["request"].get("op") == "term_fit"
                    self.put({"v": 1, "type": "window.reply", "id": m["id"], "reply": {"ok": fit, "cols": 80, "rows": 24}})
                elif m.get("type") == "tab_host.call":
                    self.put({"v": 1, "type": "finished", "id": m["id"], "changed": False,
                              "result": {"ok": False, "error": "no window: the parity runner has none", "data": {"code": "no_window"}}})
            except Trouble:
                break
            self.take(m)
        self.gone()

    def close(self):
        try:
            self.p.stdin.close()
            self.p.wait(5)
        except (OSError, subprocess.TimeoutExpired):  # it is blocked, on a core that doesn't read
            self.p.kill()
            self.p.wait()


class Driver:
    """One v1 in one throwaway folder. Outside this runner (tests/import-v1): inside runs.outer's
    sandbox, `with Driver(world, programs, relay, prepared=DIR) as d: d.start(); …; d.core_log()`.
    DIR/data and DIR/home, each optional, are copied in first: v1's data folder and the home folder
    (the main folder is home/deckhand). They are used as they are, workspace.json included."""
    Trouble, READS = Trouble, READS

    def __init__(self, world, programs, relay, say=lambda *a: None, prepared=None):
        self.world, self.programs, self.relay, self.say = world, programs, relay, say
        self.run_dir, self.data = f"{world}/run", f"{world}/data"
        os.makedirs(world, mode=0o700, exist_ok=True)
        for d in ("data", "home"):
            if prepared and os.path.isdir(f"{prepared}/{d}"):
                shutil.copytree(f"{prepared}/{d}", f"{world}/{d}", symlinks=True)
        for place in ("home/.local", "home/.local/bin"):  # a prepared home's own link may lead anywhere
            if os.path.islink(f"{world}/{place}"):
                os.remove(f"{world}/{place}")
        for d in ("home/.local/bin", "data", "run", "tmp", "bin", "project", "agents", "log"):
            os.makedirs(f"{world}/{d}", mode=0o700, exist_ok=True)
        me = f"exec '{sys.executable}' -I '{world}/bin/agent.py'"
        with open(f"{world}/bin/agent.py", "w") as f, open(f"{os.path.dirname(os.path.realpath(__file__))}/agent.py") as src:
            f.write(src.read())
        # every agent's name is a stand-in, on PATH and where the installers put them
        for place in ("bin", "home/.local/bin"):
            for a in AGENTS:
                if os.path.lexists(f"{world}/{place}/{a}"):  # a prepared home's own is replaced, never written through
                    os.remove(f"{world}/{place}/{a}")
                with open(f"{world}/{place}/{a}", "x") as f:
                    f.write(f'#!/bin/sh\n{me} {a} "$@"\n')
                os.chmod(f.name, 0o755)
        git = "/Library/Developer/CommandLineTools/usr/bin/git"
        if os.path.exists(git):  # not through xcrun, which writes a cache outside the world
            os.symlink(git, f"{world}/bin/git")
        hooks = {f"DECKHAND_{h}_CMD": f'{me} {k} "$@"' for h, k in (("CLAUDE", "claude"), ("CODEX", "codex"), ("AGY", "agy"), ("COPILOT", "copilot"))}
        hooks.update({f"DECKHAND_{h}_BIN": f"{world}/bin/{k}" for h, k in (("CLAUDE", "claude"), ("CODEX", "codex"), ("AGY", "agy"), ("COPILOT", "copilot"))})
        self.env = clean_env(world, {"DECKHAND_CMD": f'{me} pi "$@"', "DECKHAND_CLAUDE_MANAGED_DIR": "", **hooks})
        # what a user who has set Deckhand up once has: a main folder, and sessions that outlive the core
        os.makedirs(f"{world}/home/deckhand", exist_ok=True)
        if not (prepared and os.path.isdir(f"{prepared}/data")):
            with open(f"{self.data}/workspace.json", "w") as f:
                json.dump({"v": 1, "settings": {"keep_sessions": True, "setup_seen": True, "home_dir": f"{world}/home/deckhand",
                                                "pi_path": f"{world}/bin/pi"}}, f)
        self.track = Tracker(world, skip=(os.getppid(),))
        self.core = self.user = self.atlas = None
        self.met, self.agents, self.last_asked = set(), {}, None
        self.past = []  # events of cores before this one
        self.over = False  # abandoned: nothing is started any more

    def __enter__(self):
        return self

    def __exit__(self, wrong, *_):
        forced = self.close()
        if not wrong and (forced or self.track.strangers):
            raise Trouble(f"had to be killed: {forced}; not ours, left alone: {self.track.strangers}")

    # ---- the core ----
    def core_log(self):
        """What every core of this world has printed so far."""
        try:
            with open(f"{self.run_dir}/core.log", errors="replace") as f:
                return f.read()
        except FileNotFoundError:
            return ""

    def start(self):
        """A core runs and answers: one that came back by itself after a crash, else a new one."""
        if self.core is not None:
            raise Trouble("the core runs already")
        log = f"{self.run_dir}/core.log"
        size = self.log_size
        p, deadline = None, time.monotonic() + 90  # v1's session holder takes up to a minute when it holds no terminal
        while True:
            if self.over:
                raise Trouble("ended while the core was starting")
            # after a crash the session holder starts the core again; one with no terminal to hold ends instead
            if not p and not (self.crashed and any(" hold --run " in c for c in self.track.look().values())):
                with open(log, "a") as f:
                    p = subprocess.Popen([f"{self.programs}/deckhand-core-serve", "serve", "--run", self.run_dir, "--data", self.data], env=self.env,
                                         cwd=self.world, stdin=subprocess.DEVNULL, stdout=f, stderr=f, start_new_session=True)
                self.track.add(p.pid)
            with open(log, errors="replace") as f:
                f.seek(size)
                text = f.read()
            m = re.search(r"serve: pid (\d+),.*?export DECKHAND_SOCKET='([^']+)' DECKHAND_TOKEN='([^']+)'", text, re.S)
            if m:
                break
            if time.monotonic() > deadline or (p and p.poll() is not None):
                raise Trouble(f"the core didn't start: {text[-2000:]}")
            time.sleep(0.02)
        self.core, self.sock, self.crashed = int(m[1]), m[2], False
        self.track.add(self.core)
        self.atlas = Lines(self.sock, m[3], events=True)
        self.user = Window(self.relay, self.sock, self.run_dir, self.env, self.track) if MAC else None
        self.say(f"    core {self.core}{'' if p else ' (it came back by itself)'}")

    crashed, log_size = False, 0

    def _down(self, sig):
        self.track.look()
        self.log_size = os.path.getsize(f"{self.run_dir}/core.log")
        start = processes().get(self.core, (0, ""))[1]
        os.kill(self.core, sig)
        deadline = time.monotonic() + 30
        while (p := processes().get(self.core)) and p[1] == start:
            if time.monotonic() > deadline:
                raise Trouble(f"the core didn't stop in 30 s after signal {sig}")
            time.sleep(0.02)
        self.past += self.atlas.events
        for link in (self.user, self.atlas):
            if link:
                link.gone()
                link.close()
        self.core = self.user = self.atlas = None

    def stop(self):
        """As at a logout or an update: the core ends cleanly, the sessions' programs run on."""
        self._down(signal.SIGTERM)

    def crash(self):
        """SIGKILL, once v1 has saved the sessions and tabs it has open: it does that up to a second
        late, and what was opened within that second is lost."""
        now = self.atlas.ask({"type": "command", "command": {"type": "get_state"}})["data"]["open_sessions"]
        open_now = sorted((s["pi_session_id"], len(s["tabs"])) for s in now if not s.get("home"))
        deadline = time.monotonic() + 10
        while True:
            with open(f"{self.data}/workspace.json") as f:
                saved = json.load(f).get("open_sessions", [])
            if sorted((s.get("pi_session_id", ""), len(s["tabs"])) for s in saved) == open_now:
                break
            if time.monotonic() > deadline:
                raise Trouble(f"v1 didn't save its open sessions in 10 s: open {open_now}, saved {short(saved)}")
            time.sleep(0.05)
        self._down(signal.SIGKILL)
        self.crashed = True

    def forget(self):
        """Loses what v1 has saved (the self-test's: a core that remembers nothing). The core is down."""
        for f in os.listdir(self.data):
            shutil.rmtree(f"{self.data}/{f}") if os.path.isdir(f"{self.data}/{f}") else os.remove(f"{self.data}/{f}")

    def abandon(self):
        """Ends every process of this world from another thread, so whatever waits for one stops waiting."""
        self.over = True
        track = Tracker(self.world)
        track.seen = dict(self.track.seen)
        track.end(5)

    def close(self):
        """Ends everything of this world. {pid: command} of what had to be killed: that is a failure."""
        try:
            if self.core and self.core in processes():
                self._down(signal.SIGTERM)
        finally:
            forced = self.track.end()
        return forced

    # ---- steps ----
    def act(self, who, how):
        if "cli" in how:
            r = self._cli(who, how)
            out = r["out"] + r["err"]
            return Reply("done" if r["exit"] == 0 else "refused", out if r["exit"] else "", _json(r["out"]), r["exit"], out)
        if "answer" in how:
            return self._reply(self._answer(who, how["answer"]), None)
        return self._reply(self._send(who, {"type": "command", "command": how["command"]}), how["command"])

    def _send(self, who, message):
        if who == "user":
            if not self.user:
                raise Trouble("the user's window is macOS only: v1 has none on Linux")
            return self.user.ask({**message, "now": True})
        if who == "script":
            return self.user.ask({**message, "now": True, "as": {"kind": "script"}})
        if who == "atlas":
            return self.atlas.ask(message)
        r = self._tell(who, {"send": message})
        return r["result"]

    def _reply(self, r, command):
        if r["ok"]:
            return Reply("done", data=r)
        if r.get("needs_confirmation"):
            self.last_asked = (command, r["needs_confirmation"]["id"])
            return Reply("asks", r["needs_confirmation"]["summary"], r)
        return Reply("refused", r.get("error", ""), r)

    def _answer(self, who, yes_or_no):
        """The last question's answer, by `who`. The token is the one the user's window holds, so an
        agent that answers has the best try possible."""
        command, number = self.last_asked
        row = self.user.wait(f"question {number} in the window", lambda: next((c for c in _items(self.user.state.get("confirmations", [])) if c.get("id") == number), None), 5)
        if yes_or_no == "no":
            return self._send(who, {"type": "command", "command": {"type": "cancel_confirmation", "token": row["token"]}})
        return self._send(who, {"type": "command", "command": {**command, "confirm": row["token"]}})

    def _cli(self, who, how):
        if who in self.agents:
            return self._tell(who, {"cli": how["cli"]})
        # a terminal of the user's own, outside Deckhand: nothing in its environment names the core
        env = {k: v for k, v in self.env.items() if not k.startswith("DECKHAND_")} | {"DECKHAND_SCRIPT": "parity"}
        p = subprocess.run([f"{self.programs}/deckhand-cli", *how["cli"]], env=env, cwd=f"{self.world}/project", capture_output=True, text=True, timeout=60)
        return {"exit": p.returncode, "out": p.stdout, "err": p.stderr}

    def look(self, viewer, how, last):
        if "reply" in how:
            return dig(last.data, how["reply"]) if last else None
        if "output" in how:
            return (dig(_json(last.out), how["output"]) if how["output"] else last.out) if last else None
        if "readers" in how:
            return readers(how["readers"])
        if "document" in how:  # only one that is open: asking for another would open it
            opened = dig(self._send("user", {"type": "command", "command": {"type": "get_state"}}) and self.user.state, "docs.docs[*].path") or []
            if how["document"] not in opened:
                return None
            how = {"ask": {"type": "doc_open", "path": how["document"]}, "path": "text"}
        if "view" in how or "window" in how:
            if viewer != "user":
                raise Trouble("only the user's window reads views here")
            with self.user.cond:
                return dig(self.user.views.get(how["view"]), how.get("path", "")) if "view" in how else dig(self.user.state, how["window"])
        command = how.get("ask") or {"type": "get_state"}
        r = self._send(viewer, {"type": "command", "command": command})
        if not r["ok"]:
            return Unreadable(r.get("error", ""))
        data = r.get("data")
        return dig(_json(data) if isinstance(data, str) else data, how.get("state", how.get("path", "")))

    # ---- agents ----
    def meet(self, name, deadline):
        """Names the next agent that started since the last one was met. Returns its conversation's id."""
        folder = f"{self.world}/agents"
        while True:
            for f in sorted(os.listdir(folder)):
                if re.fullmatch(r"\d+\.json", f) and f not in self.met:
                    with open(f"{folder}/{f}") as j:
                        a = json.load(j)
                    if a["ready"]:
                        self.met.add(f)
                        self.agents[name] = a["pid"]
                        self._tell(name, {"name": name})
                        self.say(f"    {name} is {a['kind']} {a['pid']}: {a['args']}")
                        with open(f"{folder}/{name}/conversation") as c:
                            return c.read()
            if time.monotonic() > deadline:
                raise Miss(f"no agent started for {name!r} ({sorted(os.listdir(folder))})")
            time.sleep(0.05)

    def _tell(self, name, order):
        if name not in self.agents:
            raise Trouble(f"no agent is named {name!r} (a step names it: agent = {name!r})")
        with socket.socket(socket.AF_UNIX) as s:
            s.settimeout(90)
            s.connect(f"{self.world}/agents/{self.agents[name]}.sock")
            f = s.makefile("rw")
            f.write(json.dumps(order) + "\n")
            f.flush()
            r = json.loads(f.readline() or '{"trouble": "it ended"}')
        if "trouble" in r:
            raise Trouble(f"{name}: {r['trouble']}")
        return r

    # ---- events ----
    def sync(self):
        """A round trip on every link: what the core did and said before it is now here."""
        for link in (self.atlas, self.user):
            if link:
                link.ask({"type": "command", "command": {"type": "list_commands"}})

    def mark(self):
        """Where the events from now on begin: those the core sent before are taken in first."""
        self.sync()
        return len(self.past) + (len(self.atlas.events) if self.atlas else 0)

    def events(self, since):
        return (self.past + (self.atlas.events if self.atlas else []))[since:]

    # ---- after the last step ----
    def verdict(self):
        """What went wrong whatever the scenario says: a broken invariant in v1's log, an agent nobody expected."""
        said = []
        if os.path.exists(f"{self.world}/agents/UNEXPECTED"):
            with open(f"{self.world}/agents/UNEXPECTED") as f:
                said.append("an agent was started that has no stand-in: " + f.read().strip())
        with open(f"{self.run_dir}/core.log", errors="replace") as f:
            said += [line.strip() for line in f if "BUG:" in line or "assertion" in line.lower()]
        return said


def _items(section):
    return section if isinstance(section, list) else next((v for v in section.values() if isinstance(v, list)), [])


def _json(text):
    try:
        return json.loads(text)
    except ValueError:
        return None


def preflight(world, programs, relay):
    """A started core, its session holder, a shell in a terminal, an agent and the window's stand-in
    have nothing of the real home open. The lines that say so."""
    d = Driver(world, programs, relay)
    try:
        d.start()
        project = d.act("user", {"command": {"type": "add_project", "cwd": f"{world}/project"}}).data["created_id"]
        session = d.act("user", {"command": {"type": "new_chat", "project_id": project}}).data["created_id"]
        d.act("user", {"command": {"type": "new_shell_tab", "session": session}})
        d.meet("anna", time.monotonic() + 20)
        live, deadline = {}, time.monotonic() + 20
        while time.monotonic() < deadline and not (any(" hold --run" in c for c in live.values()) and len(live) >= 4):
            live = d.track.look(files=True)
            time.sleep(0.05)
        kinds = {"core": " serve --run", "session holder": " hold --run", "agent": "agent.py", "shell": "sh"}
        said = []
        found = {k: [p for p, c in live.items() if has in c] for k, has in kinds.items()}
        for kind, pids in found.items():
            if not pids:
                raise Trouble(f"isolation: no {kind} was running, so nothing is proved ({live})")
        counts = open_files_outside(live)
        for kind, pids in found.items():
            if not set(pids) & set(counts):
                raise Trouble(f"isolation: the {kind} ended before it could be checked")
        for pid, n in sorted(counts.items()):
            said.append(f"pid {pid}: {n} files, sockets and folders open, none in the real home: {live[pid].replace(world, '$W')[:100]}")
    finally:
        forced = d.close()
    if forced:
        raise Trouble(f"isolation: these had to be killed: {forced}")
    said.append("all of them ended when told to")
    return said
