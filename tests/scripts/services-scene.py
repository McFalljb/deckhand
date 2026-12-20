#!/usr/bin/env python3
"""Services, P3, end to end (docs/plans/mods-and-services.md §6 P3; tests/scripts/services-*.sh):
a test-mode `deckhand-core-serve serve` (a temp HOME, data dir and runtime dir: never the user's),
driven over its control socket with the control token test mode prints, runs stand-in HTTP servers
(tests/scripts/svc-server.py) as services in its session holder. Each service is seeded as a saved
spec: its service.toml, and services.json with the approval hash computed here from §4.2's formula
(an oracle apart from the core's). Keep sessions running is on in the seeded workspace.json.

After every scene: core.log has no "BUG: services_check" (test builds check after every command
and service event). Only this scene's processes are ever signalled (the runtime dir is in each
one's command line).

Usage: tests/scripts/services-scene.py basic|handover|stopall|orphan|away|group
"""
import hashlib
import json
import os
import re
import resource
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
SERVER = os.path.join(ROOT, "tests", "scripts", "svc-server.py")
PY = "/usr/bin/python3"


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p


def spec_hash(toml, argv0):
    t = toml.encode()
    return hashlib.sha256(b"deckhand-service-v1\x00" + str(len(t)).encode() + b":" + t + b"\x00argv0\x00" + argv0.encode()).hexdigest()


def pids(pattern):
    out = subprocess.run(["pgrep", "-f", pattern], capture_output=True, text=True).stdout.split()
    return sorted(int(p) for p in out)


def alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def ps(pid, field):
    return subprocess.run(["ps", "-o", field + "=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()


class Fail(Exception):
    pass


class Scene:
    def __init__(self, name):
        self.name = name
        self.w = os.path.join(ROOT, "build", "services-" + name)
        shutil.rmtree(self.w, ignore_errors=True)
        self.home = os.path.join(self.w, "home")
        self.data = os.path.join(self.w, "data")
        os.makedirs(self.home)
        os.makedirs(self.data, mode=0o700)
        self.run = tempfile.mkdtemp(prefix="dksv", dir=os.environ.get("TMPDIR", "/tmp"))  # sun_path
        self.core = None
        self.f = None
        self.n = 0
        with open(os.path.join(self.data, "workspace.json"), "w") as f:
            # Quit and Stop All by this scene's control caller needs no one at a window to confirm
            json.dump({"v": 1, "settings": {"keep_sessions": True, "setup_seen": True, "confirm": {"control": {"app_quit": "auto"}}}}, f)
        self.entries = []

    # ---- seeding ----
    def service(self, slug, *server_args, health=True, extra=""):
        port = free_port()
        argv = [PY, SERVER, "--port", str(port), "--tag", self.run] + list(server_args)
        toml = 'name = "%s"\nargv = [%s]\nports = [%d]\n' % (slug, ", ".join(json.dumps(a) for a in argv), port)
        if health:
            toml += 'health = "tcp:%d"\nopen = "http://127.0.0.1:%d/"\n' % (port, port)
        toml += extra
        d = os.path.join(self.data, "services", slug)
        os.makedirs(d, mode=0o700)
        with open(os.path.join(d, "service.toml"), "w") as f:
            f.write(toml)
        self.entries.append({"id": "u/" + slug, "owner": "user", "created_by": "user", "hash": spec_hash(toml, PY),
                             "argv0": PY, "approved_at": int(time.time()), "stopped_by_user": False, "restarts": 0, "toml": toml})
        with open(os.path.join(self.data, "services.json"), "w") as f:
            json.dump({"v": 1, "services": self.entries}, f)
        os.chmod(os.path.join(self.data, "services.json"), 0o600)
        return "u/" + slug, port

    # ---- the core ----
    def start(self):
        env = dict(os.environ, HOME=self.home, SHELL="/bin/sh", DECKHAND_SCRIPT="services-" + self.name,
                   DECKHAND_DATA_DIR=self.data, DECKHAND_RUNTIME_DIR=self.run)
        def low_nofile():  # as under launchd: svc-run must raise it for the service
            resource.setrlimit(resource.RLIMIT_NOFILE, (256, resource.getrlimit(resource.RLIMIT_NOFILE)[1]))
        self.core = subprocess.Popen([os.path.join(ROOT, "build", "deckhand-core-serve"), "serve", "--run", self.run, "--data", self.data], preexec_fn=low_nofile,
                                     env=env, stdout=subprocess.PIPE, stderr=open(os.path.join(self.run, "core.log"), "a"), text=True)
        sock = token = None
        deadline = time.time() + 20
        while time.time() < deadline and not token:
            line = self.core.stdout.readline()
            if not line:
                break
            m = re.match(r"export DECKHAND_SOCKET='([^']+)' DECKHAND_TOKEN='([^']+)'", line)
            if m:
                sock, token = m.groups()
        # only a test-hook build prints a control token: a release build would read the user's data
        if not token:
            raise Fail("the core printed no control token: not a test-hook build (./build.sh)")
        s = socket.socket(socket.AF_UNIX)
        s.settimeout(30)
        s.connect(sock)
        self.f = s.makefile("rw")
        r = self.send({"type": "hello", "token": token}, raw=True)
        if not r["result"]["ok"]:
            raise Fail("hello refused: %s" % r)

    def send(self, msg, raw=False):
        self.n += 1
        m = dict(msg) if raw else {"type": "command", "command": msg}
        m.update(id=str(self.n), v=1)
        self.f.write(json.dumps(m) + "\n")
        self.f.flush()
        while True:
            line = self.f.readline()
            if not line:
                raise Fail("the core closed the connection (%s)" % msg.get("type"))
            r = json.loads(line)
            if r.get("id") == str(self.n):
                return r

    def ask(self, cmd, ok=True):
        r = self.send(cmd)["result"]
        if ok and not r["ok"]:
            raise Fail("%s refused: %s" % (cmd["type"], r.get("error")))
        return r

    def answer(self, cmd):
        d = self.ask(cmd)["data"]
        return json.loads(d) if isinstance(d, str) else d

    def rows(self):
        return {s["id"]: s for s in self.answer({"type": "service_list"})["services"]}

    def row(self, sid):
        return self.rows()[sid]

    def wait(self, what, pred, secs=20):
        deadline = time.time() + secs
        last = None
        while time.time() < deadline:
            last = pred()
            if last:
                return last
            time.sleep(0.2)
        raise Fail("%s: not within %d s (%s)" % (what, secs, self.rows() if self.f else ""))

    def running(self, sid, secs=25, health=True):
        def ok():
            r = self.row(sid)
            return r if r["status"] == "running" and (not health or r["health"] == "ok") else None
        return self.wait(sid + " running" + (", health ok" if health else ""), ok, secs)

    def status(self, sid, want, secs=20):
        return self.wait("%s %s" % (sid, want), lambda: (lambda r: r if r["status"] == want else None)(self.row(sid)), secs)

    def stop_core(self, sig=signal.SIGTERM, secs=20):
        if self.f:
            self.f.close()
            self.f = None
        self.core.send_signal(sig)
        self.core.wait(timeout=secs)
        self.core = None

    def quit_all(self, secs=20):
        r = self.send({"type": "quit", "stop_sessions": True})["result"]
        if not r["ok"]:
            raise Fail("quit refused: %s" % r)
        self.f.close()
        self.f = None
        self.core.wait(timeout=secs)
        self.core = None

    # ---- the world ----
    def servers(self, port=None):
        return pids("svc-server.py --port %s --tag %s" % (port if port else "[0-9]*", self.run))

    def holders(self):
        return pids("deckhand-core hold --run " + self.run)

    def cores(self):
        return pids("deckhand-core-serve serve --run " + self.run)

    def http(self, port):
        with urllib.request.urlopen("http://127.0.0.1:%d/" % port, timeout=3) as r:
            return r.read().decode()

    def log(self, sid):
        # service logs are Mac-only (service_logs is User_Here): a control caller reads the file
        slug = sid.split("/", 1)[1]
        with open(os.path.join(self.data, "services", slug, "logs", "current.log"), errors="replace") as f:
            return f.read()

    def saved(self):
        with open(os.path.join(self.data, "services.json")) as f:
            return {s["id"]: s for s in json.load(f)["services"]}

    def finish(self):
        log = os.path.join(self.run, "core.log")
        text = open(log).read()
        check("deckhand-core serve: pid" in text and "data " + self.data in text, "the core ran on this scene's data dir (core.log)")
        check("BUG: services_check" not in text, "services_check failed (core.log)")

    def cleanup(self):
        for p in self.cores() + self.holders() + self.servers():
            try:
                os.kill(p, signal.SIGKILL)
            except ProcessLookupError:
                pass
        for name in ("core.log", "holder.log"):
            src = os.path.join(self.run, name)
            if os.path.exists(src):
                shutil.copy(src, os.path.join(self.w, name))
        shutil.rmtree(self.run, ignore_errors=True)


def check(cond, what):
    if not cond:
        raise Fail(what)


# ---- the scenes ----

def basic(sc):
    """A seeded service starts with the core; its program runs under the holder after svc-run's
    execv, holding the run lock it inherited (a second svc-run for it says "already running" and
    exits), answers, logs; Stop keeps it stopped (stopped_by_user), Start and Restart start it, a
    crash (SIGKILL) restarts it after a backoff; services.json records it in the temp data dir."""
    sid, port = sc.service("web")
    sc.start()
    r = sc.running(sid)
    pid = r["pid"]
    check(sc.http(port) == "ok %d\n" % pid, "the server answers as the recorded pid")
    check(int(ps(pid, "ppid")) in sc.holders(), "its parent is the session holder")
    check("svc-run" not in ps(pid, "command") and "svc-server.py" in ps(pid, "command"), "svc-run exec'd the program")
    check(int(ps(pid, "pgid")) == pid, "a session leader: its own group")
    lsof = subprocess.run(["lsof", "-a", "-p", str(pid), "-d", "100-199"], capture_output=True, text=True).stdout
    check("/dev/ttys" in lsof, "svc-run kept a PTY slave fd at 100 or above: %s" % lsof)
    lock = os.path.join(sc.data, "services", "web", "run.lock")
    check(any(l.split()[3].startswith("100") and l.endswith(lock) for l in lsof.splitlines() if len(l.split()) > 3), "the program inherited the run lock at fd 100: %s" % lsof)
    # a second svc-run for the same service (the same log, so the same run lock): refused
    logp = os.path.join(sc.data, "services", "web", "logs", "current.log")
    second = subprocess.run([os.path.join(ROOT, "build", "deckhand-core-serve"), "svc-run", "--log", logp, "--spec", "000000000000", "--", "/bin/sleep", "30"],
                            stdin=subprocess.DEVNULL, capture_output=True, timeout=10)
    check(second.returncode != 0, "a second svc-run for the service exits non-zero (%d)" % second.returncode)
    check("— already running" in sc.log(sid) and alive(pid) and sc.servers() == [pid], "it says so in the log, and the first runs on alone")
    text = sc.log(sid)
    check(re.search(r"— started pid %d, spec [0-9a-f]{12}…" % pid, text), "the start line: %s" % text)
    check("svc-server leader pid %d" % pid in text, "the program's output in its log")
    soft, hard = (int(x) if x.isdigit() else -1 for x in re.search(r"svc-server leader nofile (\S+) (\S+)", text).groups())
    check(soft >= 10240 or soft == hard, "svc-run raised RLIMIT_NOFILE (%d of %d)" % (soft, hard))
    check(sc.saved()[sid]["instance"]["pid"] == pid, "services.json (the temp data dir) records the instance")
    # logs are Mac-only: local interactive Atlas (control) can read service_logs, while state and
    # service_list carry no log text (script/panel/web/hub/job refusals are checked in unit tests)
    r = sc.ask({"type": "service_logs", "id": sid})
    check(r["ok"] and ("svc-server leader pid %d" % pid) in r.get("data", {}).get("text", ""), "local control reads service_logs: %s" % r)
    for what, d in (("get_state", sc.send({"type": "get_state"})), ("service_list", sc.answer({"type": "service_list"}))):
        check("svc-server leader" not in json.dumps(d), "%s carries no log text" % what)
    # Stop: kept stopped
    sc.ask({"type": "service_stop", "id": sid})
    r = sc.status(sid, "stopped")
    check(r["stopped_by_user"] and not alive(pid) and not sc.servers(), "stopped: no process, stopped_by_user")
    time.sleep(1.5)
    check(sc.row(sid)["status"] == "stopped", "a stopped service is not started again")
    # Start, then Restart: a new pid each time
    sc.ask({"type": "service_start", "id": sid})
    pid2 = sc.running(sid)["pid"]
    check(pid2 != pid and not sc.row(sid)["stopped_by_user"], "started again")
    sc.ask({"type": "service_restart", "id": sid})
    pid3 = sc.wait("restarted", lambda: (lambda r: r["pid"] if r["status"] == "running" and r["health"] == "ok" and r["pid"] != pid2 else None)(sc.row(sid)), 25)
    check(not alive(pid2) and sc.servers() == [pid3], "one server after Restart")
    # a crash: restarted after a backoff, counted
    before = sc.row(sid)["restarts"]
    os.kill(pid3, signal.SIGKILL)
    r = sc.wait("restarted after the crash", lambda: (lambda r: r if r["status"] == "running" and r["pid"] != pid3 and r["health"] == "ok" else None)(sc.row(sid)), 30)
    check(r["restarts"] == before + 1 and r["last_exit"]["signal"] == 9, "the crash counted: %s" % r)
    check("— exited signal 9" in sc.log(sid), "the exit line in its log")
    # refusals: a script's save, an unknown id
    check(not sc.ask({"type": "service_save", "toml": "x"}, ok=False)["ok"], "a control caller never saves")
    sc.quit_all()
    check(not sc.servers() and not sc.holders(), "Quit and Stop All left nothing")


def handover(sc):
    """The core quits with Keep sessions running on (SIGTERM: a handover), and crashes (SIGKILL):
    each time the next core claims the same process; nothing starts twice."""
    sid, port = sc.service("web")
    sc.start()
    pid = sc.running(sid)["pid"]
    holder = sc.holders()
    for sig in (signal.SIGTERM, signal.SIGKILL):
        sc.stop_core(sig)
        check(alive(pid) and sc.holders() == holder, "%s: the service and its holder run on" % sig.name)
        sc.start()
        r = sc.running(sid)
        check(r["pid"] == pid, "%s: claimed the same pid (%d, now %d)" % (sig.name, pid, r["pid"]))
        check(sc.servers() == [pid], "%s: one server: %s" % (sig.name, sc.servers()))
        check(sc.log(sid).count("— started pid") == 1, "%s: started once" % sig.name)
        check(sc.http(port) == "ok %d\n" % pid, "%s: it answers" % sig.name)
    sc.quit_all()
    check(not sc.servers(), "Stop All")


def stopall(sc):
    """Quit Deckhand and Stop All Sessions: every group goes with the core's stop path before the
    holder's shutdown, also one that ignores SIGTERM (SIGKILL after 10 s), within 12 s."""
    a, _ = sc.service("plain")
    b, _ = sc.service("stubborn", "--ignore-term")
    sc.start()
    pa, pb = sc.running(a)["pid"], sc.running(b)["pid"]
    t0 = time.time()
    sc.quit_all(secs=25)
    took = time.time() - t0
    check(not alive(pa) and not alive(pb) and not sc.servers(), "every service stopped")
    check(not sc.holders(), "the holder stopped")
    check(took < 15, "Stop All took %.1f s" % took)
    check(9.5 <= took, "SIGTERM was ignored: SIGKILL came after the 10 s grace (%.1f s)" % took)
    saved = sc.saved()
    check(all("instance" not in s for s in saved.values()), "services.json keeps no instance: %s" % saved)


def orphan(sc):
    """The holder dies (SIGKILL). A plain server goes with it (SIGHUP through the kept slave fd);
    one that ignores SIGHUP lives on as an orphan. With the core running: it proves the holder
    gone, starts a new one by itself (Recover automatically: once, no core restart), kills the
    orphan (the identity check) and starts both services again by their policy under the new
    holder. With the core down too: the next core finds the orphan in the recorded group, kills
    it and starts both again under a new holder."""
    a, pa_port = sc.service("plain")
    b, pb_port = sc.service("deaf", "--ignore-hup")

    def holder_dies(core_running):
        pa, pb = sc.running(a)["pid"], sc.running(b)["pid"]
        (holder,) = sc.holders()
        if not core_running:
            sc.stop_core(signal.SIGKILL)
        os.kill(holder, signal.SIGKILL)
        sc.wait("the plain server ended with its holder", lambda: not alive(pa), 10)
        if core_running:
            sc.wait("the orphan killed by the running core", lambda: not alive(pb), 15)
            ra = sc.wait("plain started again", lambda: (lambda r: r if r["status"] == "running" and r["pid"] not in (0, pa) else None)(sc.row(a)), 30)
            rb = sc.wait("deaf started again", lambda: (lambda r: r if r["status"] == "running" and r["pid"] not in (0, pb) else None)(sc.row(b)), 30)
            holders = sc.holders()
            check(len(holders) == 1 and holders != [holder], "one new holder, started by the core itself: %s" % holders)
            text = open(os.path.join(sc.run, "core.log")).read()
            check(text.count("Recover automatically)") == 1, "Recover automatically ran once (core.log)")
            check(int(ps(ra["pid"], "ppid")) in holders and int(ps(rb["pid"], "ppid")) in holders, "both run under the new holder")
            check(sc.servers(pa_port) == [ra["pid"]] and sc.servers(pb_port) == [rb["pid"]], "one server each")
            return
        check(alive(pb), "the SIGHUP-ignoring server outlived its holder (an orphan)")
        sc.start()
        ra, rb = sc.running(a), sc.running(b)
        check(not alive(pb), "the orphan was killed before the start")
        check(ra["pid"] != pa and rb["pid"] != pb, "both started again")
        check(sc.servers(pa_port) == [ra["pid"]] and sc.servers(pb_port) == [rb["pid"]], "one server each")
        check(sc.holders() and sc.holders() != [holder], "a new holder runs them")

    sc.start()
    holder_dies(core_running=True)
    holder_dies(core_running=False)
    sc.quit_all()


def away(sc):
    """The holder stops answering (SIGSTOP) across a core restart: the service is away, never
    started again, also past the holder's pong timeout (30 s) when tabs start fresh, and the
    holder is never replaced (Recover automatically needs it gone); Start is refused. Once the
    holder answers (SIGCONT) the next core claims the same process."""
    sid, port = sc.service("web")
    sc.start()
    pid = sc.running(sid)["pid"]
    (holder,) = sc.holders()
    sc.stop_core(signal.SIGKILL)
    os.kill(holder, signal.SIGSTOP)
    try:
        sc.start()
        sc.status(sid, "away", 30)
        r = sc.ask({"type": "service_start", "id": sid}, ok=False)
        check(not r["ok"] and "isn't answering" in r["error"], "Start refused while away: %s" % r)
        time.sleep(33)  # past PONG_TIMEOUT
        check(sc.row(sid)["status"] == "away", "still away past the pong timeout")
        check(sc.servers() == [pid], "nothing started twice: %s" % sc.servers())
        check(sc.holders() == [holder], "a holder that does not answer is never replaced: %s" % sc.holders())
    finally:
        os.kill(holder, signal.SIGCONT)
    sc.stop_core(signal.SIGKILL)
    sc.start()
    check(sc.running(sid)["pid"] == pid, "claimed the same process once its holder answers")
    sc.quit_all()


def group(sc):
    """A program whose group holds the port: Stop ends the whole group (leader and member); a
    leader that exits 0 at once while a member keeps the declared port daemonized: failed, and
    the member is killed (the group cleanup)."""
    a, pa_port = sc.service("pair", "--member", health=True)
    b, pb_port = sc.service("daemon", "--daemonize", health=False, extra='restart = "always"\n')
    sc.start()
    leader = sc.running(a)["pid"]
    members = [p for p in sc.servers(pa_port) if p != leader]
    check(len(members) == 1 and int(ps(members[0], "pgid")) == leader, "a member in the leader's group")
    sc.ask({"type": "service_stop", "id": a})
    sc.status(a, "stopped")
    check(not alive(leader) and not alive(members[0]), "Stop ended the group")
    r = sc.status(b, "failed", 20)
    check("daemon" in r["note"] or "background" in r["note"] or r["last_exit"]["code"] == 0, "daemonized: %s" % r)
    sc.wait("the daemon's member killed", lambda: not sc.servers(pb_port), 10)
    sc.quit_all()


def main():
    name = sys.argv[1] if len(sys.argv) > 1 else ""
    fn = {"basic": basic, "handover": handover, "stopall": stopall, "orphan": orphan, "away": away, "group": group}.get(name)
    if not fn:
        sys.exit(__doc__)
    sc = Scene(name)
    try:
        fn(sc)
        sc.finish()
        print("services-%s: ok" % name)
    except Fail as e:
        print("services-%s FAILED: %s (logs: %s)" % (name, e, sc.w))
        sys.exit(1)
    finally:
        sc.cleanup()


if __name__ == "__main__":
    main()
