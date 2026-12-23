"""Keeps the parity runner away from the user's real Deckhand, agents and files.

runs.py works in halves. The OUTER half (outside any sandbox) copies the programs under test and the
runner into one short temp folder (the base), checks the copy, then starts the sandboxed half there:
a KEEPER and, below it, the INNER half that runs the scenarios. On macOS those and everything they
start share ONE sandbox: no process in it can open anything under the user's home, write outside the
base, reach a socket outside the base, use a network other than loopback, or signal a process that
isn't its own. On top of that every program gets an environment built from an explicit list
(clean_env), never a copy of ours. Processes are ended from inside, where the sandbox itself is the
proof that they are ours; the outer half checks afterwards that nothing is left (Tracker).
"""
import fcntl
import functools
import hashlib
import os
import pwd
import re
import shutil
import signal
import socket
import subprocess
import sys
import time

MAC = sys.platform == "darwin"
HERE = os.path.dirname(os.path.realpath(__file__))
REAL_HOME = os.path.realpath(pwd.getpwuid(os.getuid()).pw_dir)  # the account's, whatever HOME says
AGENTS = ("pi", "claude", "codex", "agy", "copilot", "gemini", "opencode")
BASE_PREFIX = "dhp-"
V1_PROGRAMS = ("deckhand-core-serve", "deckhand-core", "deckhand-cli", "deckhand-mod-host")
V1_FOLDERS = ("pi", "claude-code", "copilot")
# test hooks whose names a release build doesn't hold (src/core/test_hooks.odin); each program that
# finds the data dir by itself must have them
V1_HOOKS = {"deckhand-core-serve": (b"DECKHAND_SCRIPT_FAIL_FAST", b"DECKHAND_DATA_DIR", b"DECKHAND_RUNTIME_DIR")}


class Refused(Exception):
    """The runner won't start: said in one sentence, nothing was started."""


# ---- the programs under test ----

def take_build(build, dest):
    """The private copy of a v1 build that is what runs, checked after it was made: whatever happens to
    `build` from then on changes nothing. {program: sha256} of the copy."""
    if not build:
        raise Refused("no v1 build: give --v1-build DIR or set DECKHAND_V1_BUILD (tests/parity/build-v1.sh makes one)")
    os.mkdir(dest)
    for name in (*V1_PROGRAMS, *V1_FOLDERS, "v1-commit"):
        if os.path.lexists(f"{build}/{name}"):  # -c: a clone (macOS), so nothing is really copied; -P: a link stays a link
            subprocess.run(["cp", *(["-c"] if MAC else []), "-RP", f"{build}/{name}", f"{dest}/{name}"], check=True)
    return check_build(dest, build)


def check_build(folder, said=None):
    """Refuses a v1 build that isn't one with test hooks, by reading it. Nothing is started: a
    release build finds the user's real data dir whatever HOME says. `said`: what to call it."""
    said = said or folder
    for path, dirs, files in os.walk(folder):
        for f in dirs + files:
            if os.path.islink(f"{path}/{f}"):
                raise Refused(f"{said}/{os.path.relpath(f'{path}/{f}', folder)} is a symbolic link: what it names could change, or be the user's")
    hashes = {}
    for name in V1_PROGRAMS:
        path = os.path.join(folder, name)
        if not os.path.isfile(path):
            raise Refused(f"{said} holds no {name}: not a v1 build (tests/parity/build-v1.sh)")
        with open(path, "rb") as f:
            data = f.read()  # once: the hooks and the hash are of the same bytes
        gone = [h.decode() for h in V1_HOOKS.get(name, ()) if h not in data]
        if gone:
            raise Refused(f"{said}/{name} has no test hooks ({', '.join(gone)}): a release build would open the user's real "
                          "data. It was not started")
        hashes[name] = hashlib.sha256(data).hexdigest()
    return hashes


# ---- the environment ----

RUN = "PARITY_RUN"  # a variable with this run's own secret: a process that has it was started by this run


def clean_env(world, extra=None):
    """The whole environment of a program under test (world: its throwaway folder)."""
    env = {
        "HOME": f"{world}/home", "CFFIXED_USER_HOME": f"{world}/home", "TMPDIR": f"{world}/tmp", "SHELL": "/bin/sh", "TERM": "xterm-256color",
        "LANG": "en_US.UTF-8", "USER": "parity", "LOGNAME": "parity",
        "PATH": f"{world}/bin:/usr/bin:/bin:/usr/sbin:/sbin",
        "GIT_CONFIG_NOSYSTEM": "1", "GIT_AUTHOR_NAME": "Parity", "GIT_AUTHOR_EMAIL": "parity@example.invalid",
        "GIT_COMMITTER_NAME": "Parity", "GIT_COMMITTER_EMAIL": "parity@example.invalid",
        "DECKHAND_SCRIPT": "parity",  # test mode: no launchd, no real notifications, no real Trash
        "DECKHAND_DATA_DIR": f"{world}/data", "DECKHAND_RUNTIME_DIR": f"{world}/run",
        "DECKHAND_TEMP_ROOTS": f"{world}/tmp",  # the world is under /tmp, its projects aren't temporary
    }
    if os.environ.get(RUN):
        env[RUN] = os.environ[RUN]
    env.update(extra or {})
    check_env(env, world, set(extra or {}))
    return env


ENV_NAMES = {"HOME", "CFFIXED_USER_HOME", "TMPDIR", "SHELL", "TERM", "LANG", "USER", "LOGNAME", "PATH", "GIT_CONFIG_NOSYSTEM", "GIT_AUTHOR_NAME",
             "GIT_AUTHOR_EMAIL", "GIT_COMMITTER_NAME", "GIT_COMMITTER_EMAIL", "DECKHAND_SCRIPT", "DECKHAND_DATA_DIR",
             "DECKHAND_RUNTIME_DIR", "DECKHAND_TEMP_ROOTS", RUN}


def check_env(env, world, extra=frozenset()):
    """The one gate before a program starts: Refused when this environment could reach the user's."""
    odd = sorted(set(env) - ENV_NAMES - set(extra))
    if odd:
        raise Refused(f"unsafe environment: {', '.join(odd)} not on the list")
    if not env.get("DECKHAND_SCRIPT"):
        raise Refused("unsafe environment: no DECKHAND_SCRIPT, so not test mode (launchd, notifications and the Trash would be real)")
    if env.get("SHELL") != "/bin/sh":
        raise Refused("unsafe environment: SHELL must be /bin/sh (never the user's login shell)")
    inside = os.path.realpath(world) + "/"
    for name in ("HOME", "CFFIXED_USER_HOME", "TMPDIR", "DECKHAND_DATA_DIR", "DECKHAND_RUNTIME_DIR"):
        if not (os.path.realpath(env.get(name) or "/") + "/").startswith(inside):
            raise Refused(f"unsafe environment: {name}={env.get(name)!r} is outside the throwaway folder")
    for name, value in env.items():
        if REAL_HOME in value:
            raise Refused(f"unsafe environment: {name} names the real home")
    if len(env["DECKHAND_RUNTIME_DIR"]) > 60:
        raise Refused("unsafe environment: the runtime dir is too long for a socket's path")


# ---- the sandbox (macOS) ----

def profile(base):
    q = lambda p: '"' + p.replace("\\", "\\\\").replace('"', '\\"') + '"'
    py = os.path.realpath(sys.base_prefix)
    agents = "|".join(AGENTS)
    ancestors = [REAL_HOME]
    while ancestors[-1] != "/":
        ancestors.append(os.path.dirname(ancestors[-1]))
    return f"""(version 1)
(allow default)
; The user's home, all of it: the real data dir and its sockets, ~/.pi, ~/.claude*, ~/.codex, ~/.gemini*,
; ~/.copilot, ~/.ssh, keychains, repositories. Nothing under test needs any of it: the programs run from a copy.
(deny file-read* file-write* (subpath {q(REAL_HOME)}))
(allow file-read-metadata {' '.join(f'(literal {q(a)})' for a in ancestors)})
{f'(allow file-read* (subpath {q(py)})) ; this Python lives there' if (py + '/').startswith(REAL_HOME + '/') else ''}
(deny file-read* (subpath "/Library/Keychains") (subpath "/Library/Application Support/ClaudeCode"))
; Writes: the base and terminals only.
(deny file-write*)
(allow file-write* (subpath {q(base)}) (literal "/dev/null") (literal "/dev/zero") (regex #"^/dev/(tty|pty|ptmx|fd/)"))
; Sockets: loopback, and Unix sockets in the base.
(deny network*)
(allow network-outbound (remote ip "localhost:*") (subpath {q(base)}))
(allow network-bind network-inbound (local ip "localhost:*") (subpath {q(base)}))
; Signals: only to processes of this same sandbox (one instance holds the whole run).
(deny signal)
(allow signal (target same-sandbox))
; Never launchd, AppleScript, `open`, the keychain tool, or a real agent wherever it is installed.
(deny process-exec* (literal "/bin/launchctl") (literal "/usr/bin/osascript") (literal "/usr/bin/open") (literal "/usr/bin/security")
  (literal "/usr/bin/ssh") (literal "/usr/bin/sudo") (regex #"/({agents})(\\.[a-z]+)?$"))
(allow process-exec* (subpath {q(base)})) ; the stand-ins
(deny appleevent-send)
(deny mach-lookup (global-name-regex #"^com\\.apple\\.(usernoted|usernotifications|lsd\\.open|SecurityServer)"))
; ps is setuid root, which a sandbox can't start; it only reads the process list.
(allow process-exec* (literal "/bin/ps") (with no-sandbox))
"""


def make_base():
    import tempfile
    return tempfile.mkdtemp(prefix=BASE_PREFIX, dir="/private/tmp" if MAC else "/tmp")  # short: socket paths


# ---- processes ----

def processes():
    """{pid: (ppid, start, command)} of everything that runs now; one that is over but not collected
    by its parent (a zombie) doesn't."""
    out = subprocess.run(["/bin/ps", "-axo", "pid=,ppid=,stat=,lstart=,command="], capture_output=True, text=True, errors="replace").stdout
    found = {}
    for line in out.splitlines():
        m = re.match(r"\s*(\d+)\s+(\d+)\s+(\S+)\s+(\S+\s+\S+\s+\S+\s+\S+\s+\S+)\s+(.*)", line)
        if m and "Z" not in m[3]:
            found[int(m[1])] = (int(m[2]), m[4], m[5])
    return found


def environment(pid):
    """Another process's environment, as text; "" when the system doesn't show it (macOS never shows
    that of its own programs)."""
    if MAC:
        return subprocess.run(["/bin/ps", "-Eww", "-o", "command=", "-p", str(pid)], capture_output=True, text=True, errors="replace").stdout
    try:
        with open(f"/proc/{pid}/environ", errors="replace") as f:
            return f.read()
    except OSError:
        return ""


@functools.cache
def in_sandbox():
    """Whether this process is in a run's own sandbox (it can't list the real home)."""
    if not MAC or not os.environ.get(RUN):
        return False
    try:
        os.listdir(REAL_HOME)
        return False
    except PermissionError:
        return True


class Tracker:
    """The processes this run started, in one folder. Having a file open there proves nothing (the user
    may point an editor at it). One of ours is: a process added here, or the child of one; one that
    this sandbox lets us signal, which it allows only for its own; or one with this run's secret in
    its environment. Any other with a file open there is a stranger: named, never signalled.
    A process is a pid and its start time."""

    def __init__(self, folder, skip=(), secret=None):
        self.folder, self.seen, self.skip, self.strangers = folder, {}, {*skip, os.getpid()}, {}
        self.secret = secret or os.environ.get(RUN, "")

    def add(self, pid):
        p = processes().get(pid)
        if p:
            self.seen[pid] = p[1]

    def _ours(self, pid):
        if in_sandbox():
            try:
                os.kill(pid, 0)
                return True
            except OSError:
                return False
        return bool(self.secret) and f"{RUN}={self.secret}" in environment(pid)

    def look(self, files=False):
        """Ours that are alive now: {pid: command}. files: find those we lost sight of too (and `strangers`)."""
        now = processes()
        holders = {p for p in self._with_files() if p in now and p not in self.skip} if files else set()
        for pid in holders:
            if self.seen.get(pid) != now[pid][1] and self._ours(pid):
                self.seen[pid] = now[pid][1]
        live = {p for p, start in self.seen.items() if p in now and now[p][1] == start}
        grew = True
        while grew:
            grew = False
            for pid, (ppid, start, _) in now.items():
                if ppid in live and pid not in live and pid not in self.skip:
                    live.add(pid)
                    self.seen[pid] = start
                    grew = True
        if files:
            self.strangers = {p: now[p][2] for p in holders - live}
        return {p: now[p][2] for p in live}

    def _with_files(self):
        lsof = shutil.which("lsof", path="/usr/sbin:/usr/bin:/sbin:/bin")
        if not lsof:
            return []
        out = subprocess.run([lsof, "-n", "-P", "-w", "-u", str(os.getuid()), "-F", "pn"], capture_output=True, text=True, errors="replace").stdout
        found, pid = set(), 0
        for line in out.splitlines():
            if line.startswith("p"):
                pid = int(line[1:])
            elif line.startswith("n" + self.folder + "/") or line == "n" + self.folder:
                found.add(pid)
        return found

    def left(self, moment=3):
        """Ours that should be over: {pid: command} of those still there a moment later. One that is on
        its way out is given that moment, such as an lsof of the inner half's when that was told to
        stop. No command line in ps doesn't prove that it is over: only being gone does."""
        live, deadline = self.look(files=True), time.monotonic() + moment
        while live and time.monotonic() < deadline:
            time.sleep(0.05)
            live = self.look()
        return live and self.look(files=True)

    def end(self, secs=10):
        """Ends every one of ours: SIGTERM, then SIGKILL. Returns those that needed SIGKILL. Each signal
        goes round again for what was started by one of them just before it ended."""
        stubborn = {}
        for sig, wait in ((signal.SIGTERM, secs), (signal.SIGTERM, 2), (signal.SIGKILL, 5), (signal.SIGKILL, 5), (signal.SIGKILL, 5)):
            live = self.look(files=True)
            if not live:
                return stubborn
            if sig == signal.SIGKILL:
                stubborn |= live
            deadline, told = time.monotonic() + wait, set()
            while live and time.monotonic() < deadline:
                for pid in set(live) - told:
                    told.add(pid)
                    try:
                        os.kill(pid, sig)
                    except (ProcessLookupError, PermissionError):
                        pass
                time.sleep(0.05)
                live = self.look()
        left = self.look(files=True)
        if left:
            raise RuntimeError(f"still running after SIGKILL: {left}")
        return stubborn


def slots(want, most=4):
    """Up to `want` of this machine's few places for a v1 core (shared by every runner): the open
    locks. Waits for the first one only."""
    folder = f"/tmp/dhp-slots-{os.getuid()}"
    os.makedirs(folder, mode=0o700, exist_ok=True)
    said = False
    while True:
        held = []
        for n in range(most):
            f = open(f"{folder}/{n}", "a")
            try:
                fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
                held.append(f)
            except OSError:
                f.close()
            if len(held) == want:
                break
        if held:
            return held
        if not said:
            print("waiting: four v1 cores run already (another parity run)", flush=True)
            said = True
        time.sleep(0.5)


# ---- the proof (the inner half, before the first scenario) ----

def canaries(base, outside):
    """The sandbox really denies. `outside`: what the outer half put outside the base for this:
    {file, exe, socket, pid} (a readable file, a program named as an agent, a listening socket, a
    process of ours). Each one worked from outside the sandbox: see outer canaries."""
    said = []

    def denied(what, attempt):
        try:
            attempt()
        except PermissionError:
            said.append(f"denied: {what}")
            return
        except FileNotFoundError:
            raise Refused(f"isolation: the canary for {what!r} is missing, so it proves nothing")
        raise Refused(f"isolation: NOT denied: {what}")

    def connect():
        s = socket.socket(socket.AF_UNIX)
        try:
            s.connect(outside["socket"])
        finally:
            s.close()

    def internet():
        s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        try:
            s.connect(("192.0.2.1", 9))  # TEST-NET-1; a datagram socket's connect sends nothing
        finally:
            s.close()

    denied("reading a file in the real home", lambda: open(outside["file"]).close())
    denied("listing the real home", lambda: os.listdir(REAL_HOME))
    denied("listing the real home by its other path", lambda: os.listdir("/System/Volumes/Data" + REAL_HOME))
    denied("writing next to that file", lambda: open(outside["file"] + ".w", "w").close())
    denied("writing in /tmp outside the base", lambda: open(base + "-w", "w").close())
    denied("a Unix socket outside the base", connect)
    denied("a network address outside this machine", internet)
    denied("a signal to a process outside the sandbox", lambda: os.kill(outside["pid"], 0))
    denied("starting a program named like an agent", lambda: subprocess.run([outside["exe"]]))
    for exe, args in (("/bin/launchctl", ["version"]), ("/usr/bin/osascript", ["-e", "1"]), ("/usr/bin/open", ["-h"]), ("/usr/bin/security", ["help"])):
        denied("starting " + exe, lambda: subprocess.run([exe, *args], capture_output=True))
    return said


def open_files_outside(pids):
    """Files, sockets and working dirs of these processes under the real home (lsof): none, or Refused."""
    lsof = shutil.which("lsof", path="/usr/sbin:/usr/bin")
    if not lsof:
        raise Refused("isolation: no lsof on this machine, so the open files can't be checked")
    counts = {}  # pid: how many it has open
    for pid in pids:
        out = subprocess.run([lsof, "-n", "-P", "-w", "-p", str(pid), "-F", "ftn"], capture_output=True, text=True, errors="replace").stdout
        names = [l[1:] for l in out.splitlines() if l.startswith("n")]
        if not names and pid not in processes():
            continue  # a short one (a git call), over before lsof looked
        if not names:
            raise Refused(f"isolation: lsof shows nothing for pid {pid}")
        bad = [n for n in names if REAL_HOME in n]
        if bad:
            raise Refused(f"isolation: pid {pid} has {bad} open, under the real home")
        counts[pid] = len(names)
    return counts
