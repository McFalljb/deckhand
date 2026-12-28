#!/usr/bin/env python3
"""Runs test-mode scenes (tests/scripts/*.sh) in parallel: docs/TESTING.md.

Which scenes (tests/scenes.txt lists them, with their areas, tags and typical times):
  NAME...           those scenes
  --all             every required and full scene (not the manual tools, never a paid one)
  --required        the required ones (what CI runs on main)
  --pr-smoke        the quick non-CEF subset of required scenes (what CI runs on native PRs)
  --changed [BASE]  the scenes whose areas hold a file changed since BASE (default: main's merge
                    base), committed or not, plus smoke. @core adds required scenes; @all runs everything.
  --area PATH       the scenes whose areas cover PATH (a file, or a folder prefix such as src/native)
  --shard I/N       of those, shard I of N (balanced by the typical times)
  --ci              leave out the scenes tagged noci

Cargo builds the Rust programs once. Each attempt has a private home, a launch record
(build/scenes/<name>.launch.json) and its own cleanup guard. A scene marked `waits PIECE`
is counted but never started. Runs -j scenes at a time (one at a time per lock,
--cef-jobs Chromium scenes at a time), retries a failed scene once and reports it as FLAKY if
the retry passes, then prints a table: result, time, log. Each scene stops at its first failed
check or wait (DECKHAND_SCRIPT_FAIL_FAST=1; --no-fail-fast to run every line) and is killed after
its timeout (3x its typical time, at least 120 s; --timeout to set one for all); a failed or
killed scene says which script line it was on (build/scenes/<scene>.step). Logs: build/scenes/<scene>.log (the
first, failed attempt of a retried scene: <scene>.1.log). Exit status 1 if a scene failed both
times; flaky scenes do not fail the run (--strict: they do).

Never starts a real pi or claude: every scene uses fakes, and paid scenes are refused.
Other commands: --list (the scenes and why they would run), --check-map (every source file is in
some scene's areas, in @all or in @unit; every area glob matches a file).
"""
import argparse
import ctypes
import fnmatch
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import select as io_select
import shlex
import shutil
import signal
import stat
import subprocess
import sys
import threading
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DATA = os.path.join(ROOT, "tests", "scenes.txt")
LOGS = os.path.join(ROOT, "build", "scenes")
TIMES = os.path.join(ROOT, "build", "scene-times.json")
LOCKS = ("test-data", "test-trash")
TAGS = {"smoke", "pr-smoke", "cef", "alone", "noci", "idle"} | set(LOCKS)
TIERS = ("required", "full", "manual", "paid")
GHA = os.environ.get("GITHUB_ACTIONS") == "true"
IDLE_JOBS = 2  # idle scenes at a time, beside the -j others
# The memory budget (total RSS of the attempts' process groups): what a
# scene grows to (a busy Chromium scene 0.6-1.1 GB, an idle one ~0.6, any other ~0.17), and for
# how long after its start it may still be growing (counted at that size meanwhile)
MEM_NEED = {"cef": 1.0 * 2**30, "idle": 0.6 * 2**30, "other": 0.2 * 2**30}
MEM_YOUNG = 20.0
# a scene is killed after max(TIMEOUT_MIN, TIMEOUT_X * its typical time) (--timeout: one for all)
# (SCENE_TIMEOUT_X: CI's slower runners use more)
TIMEOUT_X, TIMEOUT_MIN = float(os.environ.get("SCENE_TIMEOUT_X", "3")), 120
PROGRAMS = {"window": "deckhand", "core": "deckhand-core-serve", "holder": "deckhand-core",
            "cli": "deckhand-cli", "fake_app": "deckhand-fake-app"}


class Scene:
    def __init__(self, name, tier, tags, secs, areas, command):
        self.name, self.tier, self.tags, self.secs, self.areas = name, tier, tags, secs, areas
        self.command = command or f"tests/scripts/{name}.sh"
        self.why = ""
        self.waits = ""

    def covers(self, path):
        return any(fnmatch.fnmatchcase(path, a) for a in self.areas)


def load():
    scenes, special = [], {}
    with open(DATA, encoding="utf-8") as fh:
        for n, line in enumerate(fh, 1):
            line = line.split("#", 1)[0] if line.lstrip().startswith("#") else line
            if not line.strip():
                continue
            cols = [c.strip() for c in line.rstrip("\n").split("|")]
            cols += [""] * (6 - len(cols))
            name, tier, tags, secs, areas, command = cols[:6]
            if name.startswith("@"):
                special.setdefault(name, []).extend(areas.split())
                continue
            if tier not in TIERS:
                sys.exit(f"scenes.txt:{n}: {name}: tier {tier!r} is not one of {', '.join(TIERS)}")
            tags = tags.replace(",", " ").split()
            piece = ""
            if "waits" in tags:
                i = tags.index("waits")
                if i + 1 == len(tags) or not re.fullmatch(r"[A-Z][A-Za-z0-9.-]*", tags[i + 1]):
                    sys.exit(f"scenes.txt:{n}: {name}: waits needs a piece name")
                piece = tags[i + 1]
                del tags[i:i + 2]
            unknown = set(tags) - TAGS
            if unknown:
                sys.exit(f"scenes.txt:{n}: {name}: unknown tags {', '.join(sorted(unknown))}")
            scene = Scene(name, tier, set(tags), float(secs or 30), areas.split(), command)
            scene.waits = piece
            scenes.append(scene)
    names = [s.name for s in scenes]
    dup = {x for x in names if names.count(x) > 1}
    if dup:
        sys.exit(f"scenes.txt: listed twice: {', '.join(sorted(dup))}")
    return scenes, special


def git(*args):
    return subprocess.run(["git", *args], cwd=ROOT, capture_output=True, text=True, check=True).stdout


def changed_files(base):
    if not base:
        for ref in ("origin/main", "main"):
            try:
                base = git("merge-base", "HEAD", ref).strip()
                break
            except subprocess.CalledProcessError:
                continue
        else:
            sys.exit("scenes: no main or origin/main to compare with: give --changed BASE")
    files = set(git("diff", "--name-only", base).split())  # committed since base, and uncommitted
    files |= set(git("ls-files", "--others", "--exclude-standard").split())
    return base, sorted(files)


SOURCE = ("crates/", "src/", "window/", "examples/", "tests/scripts/", "integrations/", "tools/")


def matches(path, areas):
    return any(fnmatch.fnmatchcase(path, g) or g.startswith(path.rstrip("/") + "/") for g in areas)


def select(a, scenes, special):
    by_name = {s.name: s for s in scenes}
    for s in scenes:
        s.why = ""
    if a.names:
        out = []
        for n in dict.fromkeys(a.names):
            s = by_name.get(n)
            if not s:
                sys.exit(f"scenes: no scene {n!r} in tests/scenes.txt (--list shows them)")
            s.why = "named"
            out.append(s)
    elif a.changed is not None or a.area:
        if a.area:
            files, label = list(a.area), "area " + " ".join(a.area)
        else:
            base, files = changed_files(a.changed or None)
            label = f"changed since {base[:12]}"
        files = [f for f in files if not f.endswith(".odin")]
        everything = [f for f in files if matches(f, special.get("@all", []))]
        core = [f for f in files if matches(f, special.get("@core", []))]
        out = []
        for s in scenes:
            if s.tier not in ("required", "full"):
                continue
            hits = [f for f in files if matches(f, s.areas)]
            if everything:
                s.why = f"{everything[0]} (every scene)"
            elif hits:
                s.why = hits[0] + (f" +{len(hits) - 1}" if len(hits) > 1 else "")
            elif core and s.tier == "required":
                s.why = f"{core[0]} (required)"
            elif "smoke" in s.tags and not a.area:
                s.why = "smoke"
            if s.why:
                out.append(s)
        unmapped = [f for f in files if f.startswith(SOURCE)
                    and not any(matches(f, s.areas) for s in scenes)
                    and not any(fnmatch.fnmatchcase(f, g) for g in special.get("@all", []) + special.get("@core", []) + special.get("@unit", []))]
        print(f"scenes: {label}: {len(files)} files", file=sys.stderr)
        if unmapped:
            print("scenes: no scene covers: " + " ".join(unmapped) + " (add it to tests/scenes.txt)", file=sys.stderr)
    else:
        tiers = ("required",) if a.required or a.pr_smoke else ("required", "full")
        out = [s for s in scenes if s.tier in tiers and (not a.pr_smoke or "pr-smoke" in s.tags)]
        for s in out:
            s.why = "pr-smoke" if a.pr_smoke else s.tier
    if a.ci:
        out = [s for s in out if "noci" not in s.tags]
    paid = [s.name for s in out if s.tier == "paid"]
    if paid:
        sys.exit(f"scenes: {', '.join(paid)} start a real pi on paid models: never from this runner "
                 "(docs/DEVELOPING.md, \"Test mode and scenes\")")
    out = [s for s in out if not s.waits]
    if a.shard:
        i, n = (int(x) for x in a.shard.split("/"))
        if not 1 <= i <= n:
            sys.exit("scenes: --shard I/N with 1 <= I <= N")
        bins = [[0.0, []] for _ in range(n)]
        for s in sorted(out, key=lambda s: (-s.secs, s.name)):
            b = min(bins, key=lambda b: b[0])
            b[0] += s.secs
            b[1].append(s)
        out = bins[i - 1][1]
    return out


def check_map(scenes, special):
    tracked = git("ls-files").split()
    src = [f for f in tracked if f.startswith(SOURCE) and not f.endswith((".md", ".odin"))]
    globs = special.get("@all", []) + special.get("@core", []) + special.get("@unit", [])
    bad = 0
    for f in src:
        if not (any(s.covers(f) for s in scenes) or any(fnmatch.fnmatchcase(f, g) for g in globs)):
            if f.startswith("tests/scripts/") and not f.endswith((".sh", ".txt", ".py")):
                continue
            print(f"no scene, @all, @core or @unit covers {f}")
            bad += 1
    for s in scenes:
        for g in s.areas:
            if not g.endswith(".odin") and not any(fnmatch.fnmatchcase(f, g) for f in tracked):
                print(f"{s.name}: area {g} matches no file")
                bad += 1
        cmd = s.command.split()
        script = next((c for c in cmd if c.startswith("tests/scripts/")), None)
        if script and not os.path.exists(os.path.join(ROOT, script)):
            print(f"{s.name}: {script} does not exist")
            bad += 1
    for sh in sorted(f for f in tracked if f.startswith("tests/scripts/") and f.endswith(".sh")):
        if not any(sh in s.command.split() for s in scenes) and sh not in (
                "tests/scripts/fresh-build.sh", "tests/scripts/claude-stub.sh", "tests/scripts/fake-bridge.sh",
                "tests/scripts/fake-fish.sh", "tests/scripts/fake-install.sh", "tests/scripts/text-sample.sh",
                "tests/scripts/install-test.sh"):  # (build.sh test runs it, not a scene)
            print(f"{sh} is not in tests/scenes.txt")
            bad += 1
    print(f"check-map: {bad} problem(s)")
    return bad == 0


def build():
    """Take paths from these builds, never from a previous run or the user's PATH."""
    programs = {}
    for window in (False, True):
        cargo = [sys.executable, "-B", "scripts/window_cargo.py"]
        if not window:
            cargo.extend(["--manifest", "Cargo.toml"])
        cargo.extend(["build", "--locked", "--bins", "--message-format=json-render-diagnostics", "-j", "6"])
        for package in (["deckhand"] if window else ["deckhand-serve", "deckhand-holder", "deckhand-cli", "deckhand-fake-app"]):
            cargo.extend(["-p", package])
        output = subprocess.run(cargo, cwd=ROOT, stdout=subprocess.PIPE, check=True, text=True).stdout
        for line in output.splitlines():
            if not line.startswith("{"):
                continue
            item = json.loads(line)
            if item.get("reason") != "compiler-artifact" or not item.get("executable"):
                continue
            for role, name in PROGRAMS.items():
                if item["target"]["name"] == name and (role == "window") == window:
                    path = Path(item["executable"]).resolve(strict=True)
                    if Path(ROOT).resolve() not in path.parents or not os.access(path, os.X_OK):
                        raise ValueError(f"not an executable in this checkout: {path}")
                    programs[role] = {"source": str(path), "sha256": sha256(path)}
    if programs.keys() != PROGRAMS.keys():
        raise ValueError(f"missing Cargo programs: {sorted(PROGRAMS.keys() - programs.keys())}")
    return programs


def refuse_external_dirs():
    for key in ("DECKHAND_DATA_DIR", "DECKHAND_RUNTIME_DIR"):
        if key in os.environ:
            raise ValueError(f"refusing external {key}: each scene needs its own folders")


def save(path, record):
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps(record, indent=2) + "\n")
    tmp.replace(path)


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda: f.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def prepare(programs, command, deadline):
    base = Path("/tmp", "dks-" + secrets.token_hex(6))
    record = {"argv": shlex.split(command), "deadline": deadline, "processes": [], "programs": {}}
    for folder in ("home", "data", "run", "tmp"):
        record[folder] = str(base / folder)
    for role, program in programs.items():
        record["programs"][role] = dict(program, path=str(base / PROGRAMS[role]))
    return record


MAC = sys.platform == "darwin"
LIBC = ctypes.CDLL(None, use_errno=True)


def mac_snapshot(pid):
    # PROC_PIDT_BSDINFOWITHUNIQID: proc_bsdinfo and proc_uniqidentifierinfo in one snapshot.
    info = (ctypes.c_uint32 * 48)()
    size = ctypes.sizeof(info)
    if LIBC.proc_pidinfo(pid, 18, 0, info, size) != size:
        err = ctypes.get_errno()
        raise OSError(err, os.strerror(err))
    if info[3] != pid or info[5] != os.getuid():  # pbi_pid, pbi_uid
        raise ProcessLookupError(pid)
    sec, usec = (ctypes.c_uint64 * 2).from_buffer(info, 120)
    return (sec * 1_000_000 + usec, info[4], info[25], info[42]), info[1]  # start, ppid, pgid, idversion; pbi_status


def mac_process(pid):
    return mac_snapshot(pid)[0]


def mac_still_running(pid, born, version):
    # kill(pid, 0) also succeeds for a reused PID or a zombie awaiting collection by its new parent.
    try:
        (now, _, _, current), status = mac_snapshot(pid)
    except ProcessLookupError:
        return False
    return (now, current) == (born, version) and status != 5  # Darwin SZOMB; stopped children still count


def mac_signal(pid, version, sig):
    # The kernel checks both pid and version at signal delivery, even after a slow save.
    token = (ctypes.c_uint32 * 8)(0, 0, 0, 0, 0, pid, 0, version)
    err = LIBC.proc_signal_with_audittoken(token, sig)
    if err:
        raise OSError(err, os.strerror(err))


def birth(pid):
    if MAC:
        return mac_process(pid)[0]
    # Linux reports ticks from boot. The command in parentheses can itself contain spaces or ')'.
    return int(Path(f"/proc/{pid}/stat").read_text(errors="replace").rsplit(")", 1)[1].split()[19])


def guard_command():
    return [sys.executable, "-I", "-B", os.path.abspath(__file__), "--mac-guard" if MAC else "--guard"]


def mac_guard():
    # Become responsible for this attempt, not part of the launching app. This identity
    # survives setsid, double fork and exec without putting a sandbox around the scene.
    attr = ctypes.c_void_p()
    ref = ctypes.byref(attr)
    if (LIBC.posix_spawnattr_init(ref) or LIBC.posix_spawnattr_setflags(ref, 0x40)  # POSIX_SPAWN_SETEXEC
            or LIBC.responsibility_spawnattrs_setdisclaim(ref, 1)):
        raise RuntimeError("cannot isolate guard")
    args = [*guard_command()[:-1], "--guard"]
    argv = (ctypes.c_char_p * (len(args) + 1))(*map(os.fsencode, args))
    env = (ctypes.c_char_p * (len(os.environb) + 1))(*(k + b"=" + v for k, v in os.environb.items()))
    err = LIBC.posix_spawn(None, argv[0], None, ref, argv, env)
    raise OSError(err, os.strerror(err))  # SETEXEC only returns on failure


def mac_uses_base(pid, prefixes):
    def inside(path):
        return any(path == base or path.startswith(base + b"/") for base in prefixes)

    buf = ctypes.create_string_buffer(4096)
    if LIBC.proc_pidpath(pid, buf, len(buf)) > 0 and inside(buf.value):
        return True
    # PROC_PIDVNODEPATHINFO: cwd. A detached holder may keep only its lock file open.
    if LIBC.proc_pidinfo(pid, 9, 0, buf, 2352) == 2352 and inside(buf[152:1176].split(b"\0", 1)[0]):
        return True
    size = LIBC.proc_pidinfo(pid, 1, 0, None, 0)  # PROC_PIDLISTFDS
    if size > 0:
        fds = ((ctypes.c_int * 2) * (size // 8))()
        count = LIBC.proc_pidinfo(pid, 1, 0, fds, ctypes.sizeof(fds))
        for fd, kind in fds[:count // 8]:
            if kind == 1 and LIBC.proc_pidfdinfo(pid, fd, 2, buf, 1200) == 1200:  # PROC_PIDFDVNODEPATHINFO
                if inside(buf[176:1200].split(b"\0", 1)[0]):
                    return True

    # KERN_PROCARGS2: skip the executable, padding and exactly argc arguments. Only
    # environment values count, never a command line that happens to name this attempt.
    mib = (ctypes.c_int * 3)(1, 49, pid)
    buf = ctypes.create_string_buffer(os.sysconf("SC_ARG_MAX"))
    size = ctypes.c_size_t(len(buf))
    if LIBC.sysctl(mib, 3, buf, ctypes.byref(size), None, 0) == 0:
        argc = ctypes.c_int.from_buffer(buf).value
        fields = buf[4:size.value].partition(b"\0")[2].lstrip(b"\0").split(b"\0")
        for entry in fields[argc:]:
            if not entry:
                break
            if inside(entry.partition(b"=")[2]):
                return True
    return False


def owned(record, stopped):
    """Choose a signal and (pid, birth, version) targets for one cleanup pass."""
    if not MAC:
        # Adopted orphans, not any other process on the machine. Reap before checking for more.
        while True:
            try:
                if not os.waitpid(-1, os.WNOHANG)[0]:
                    break
            except ChildProcessError:
                return signal.SIGKILL, []
        children = Path(f"/proc/self/task/{os.getpid()}/children").read_text().split()
        if not children:
            raise RuntimeError("a child is missing from the process list")
        return signal.SIGKILL, [(pid, birth(pid), None) for pid in map(int, children)]
    pids = (ctypes.c_int * 65536)()
    size = LIBC.proc_listpids(4, os.getuid(), pids, ctypes.sizeof(pids))  # PROC_UID_ONLY
    if not 0 < size < ctypes.sizeof(pids):
        raise OSError("incomplete process list")
    guard = os.getpid()
    base = Path(record["home"]).parent
    prefixes = {bytes(base), bytes(base.resolve())}
    roots, snapshot = {guard}, {}
    for pid in pids[:size // ctypes.sizeof(ctypes.c_int)]:
        if pid <= 1 or pid == guard:
            continue
        try:
            born, parent, group, version = mac_process(pid)
        except (ProcessLookupError, FileNotFoundError, PermissionError):
            continue
        if born < record["processes"][0]["birth"]:
            continue
        resp = LIBC.responsibility_get_pid_responsible_for_pid(pid)
        links = parent, resp, group
        snapshot[pid, born, version] = links
        if guard in links or mac_uses_base(pid, prefixes):
            roots.add(pid)

    # A holder takes responsibility for its own children, even across setsid and double fork.
    while True:
        before = len(roots)
        roots.update(pid for (pid, _, _), links in snapshot.items() if not roots.isdisjoint(links))
        if len(roots) == before:
            break
    targets = [key for key in snapshot if key[0] in roots]
    new = [key for key in targets if key not in stopped]
    if new:
        return signal.SIGSTOP, new
    # Killing a responsible process first would erase its children's link to it.
    parents = {p for key in targets for p in snapshot[key][:2] if p != key[0]}
    return signal.SIGKILL, [key for key in targets if key[0] not in parents] or targets


def clean(path, record):
    until = time.monotonic() + 2
    stopped = set()
    while True:
        sig, children = owned(record, stopped)
        if not children:
            return
        for pid, born, version in children:
            try:
                if MAC:
                    current, _, _, current_version = mac_process(pid)
                    if version != current_version:
                        continue
                else:
                    current = birth(pid)
            except (ProcessLookupError, FileNotFoundError, PermissionError):
                continue
            if current != born:
                continue
            process = {"pid": pid, "birth": born}
            if process not in record["processes"]:
                record["processes"].append(process)
                save(path, record)
            try:
                if MAC:
                    mac_signal(pid, version, sig)
                    if sig == signal.SIGSTOP:
                        stopped.add((pid, born, version))
                else:  # adopted child: cannot recycle until we wait
                    os.kill(pid, signal.SIGKILL)
            except (ProcessLookupError, FileNotFoundError, PermissionError):
                pass
        if time.monotonic() >= until:
            raise TimeoutError("descendants still running")
        if sig == signal.SIGKILL:
            io_select.select([], [], [], 0.01)


# The scene cannot exec until the guard has written its birth. Its alarm survives exec.
START = """import os, signal, sys, time
left = float(sys.argv[1]) - time.monotonic()
if left <= 0:
    sys.exit(124)
signal.setitimer(signal.ITIMER_REAL, left)
if os.read(0, 1) != b'!':
    sys.exit(125)
os.execvp(sys.argv[2], sys.argv[2:])
"""


def guard():
    """Own a single attempt independently of the scheduler. EOF means it died, even by SIGKILL."""
    if MAC:
        if os.getsid(0) != os.getpid() or LIBC.responsibility_get_pid_responsible_for_pid(os.getpid()) != os.getpid():
            raise RuntimeError("missing private guard session")
    elif LIBC.prctl(36, 1, 0, 0, 0):  # PR_SET_CHILD_SUBREAPER
        raise OSError("could not adopt descendants")
    path = Path(os.environ["DECKHAND_SCENE_RECORD"])
    signal.alarm(5)  # a scheduler blocked before sending its record cannot strand the guard
    record = json.loads(sys.stdin.buffer.readline())
    signal.alarm(0)
    base = Path(record["home"]).parent
    if not re.fullmatch(r"/tmp/dks-[0-9a-f]{12}", str(base)):
        raise ValueError("outside attempt folder")
    # Only the guard creates and removes this tree. A killed scheduler cannot leak it.
    base.mkdir(mode=0o700)
    try:
        for folder in ("home", "data", "run", "tmp"):
            if record[folder] != str(base / folder):
                raise ValueError(f"outside {folder} folder")
            (base / folder).mkdir(mode=0o700)
        for role, program in record["programs"].items():
            dest = base / PROGRAMS[role]
            shutil.copy2(program["source"], dest)
            if str(dest) != program["path"] or sha256(dest) != program["sha256"]:
                raise ValueError(f"{role} changed since the build")
        return run_child(path, record)
    finally:
        # A permission test can leave even the top directory unreadable. Repair parents
        # before listing them, never following links or changing files shared outside.
        pending = [base]
        while pending:
            entry = pending.pop()
            info = entry.lstat()
            if stat.S_ISDIR(info.st_mode):
                if info.st_mode & 0o700 != 0o700:
                    entry.chmod(0o700)
                pending.extend(entry.iterdir())
            elif stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and info.st_mode & 0o600 != 0o600:
                entry.chmod(0o600)
        shutil.rmtree(base)


def run_child(path, record):
    deadline = record["deadline"]
    record["processes"].append({"pid": os.getpid(), "birth": birth(os.getpid())})
    save(path, record)
    if io_select.select([0], [], [], 0)[0] or time.monotonic() >= deadline:
        return 124
    child = subprocess.Popen([sys.executable, "-I", "-c", START, str(deadline), *record["argv"]], stdin=subprocess.PIPE)
    try:
        try:
            with child.stdin:
                record["processes"].append({"pid": child.pid, "birth": birth(child.pid)})
                save(path, record)
                child.stdin.write(b"!")
        except (ProcessLookupError, BrokenPipeError):
            if child.wait(timeout=2) in (124, -signal.SIGALRM):
                return 124
            raise
        while child.poll() is None:
            left = deadline - time.monotonic()
            if left <= 0 or io_select.select([0], [], [], min(left, 0.02))[0]:
                return 124
        if child.returncode in (124, -signal.SIGALRM) or time.monotonic() >= deadline:
            return 124
        # Keep a script failure distinct from the guard itself crashing (Python exits 1).
        return 0 if child.returncode == 0 else 10
    finally:
        if child.poll() is None:
            child.kill()  # direct, unreaped child; this pid cannot have been reused
            child.wait(timeout=2)
        clean(path, record)


def mem_need(s):
    if "cef" in s.tags:
        return MEM_NEED["idle" if "idle" in s.tags else "cef"]
    return MEM_NEED["other"]


def last_step(name):
    """The script line the scene was on (DECKHAND_SCRIPT_STEP: window/src/autotest.rs), or ""."""
    try:
        with open(os.path.join(LOGS, name + ".step"), errors="replace") as fh:
            return fh.read().strip()
    except OSError:
        return ""


class Runner:
    def __init__(self, scenes, jobs, cef_jobs, retries, timeout, mem_budget=0, fail_fast=True, last=None, budget=0.0,
                 programs=None):
        self.pending = [s for s in scenes if not s.waits]
        refuse_external_dirs()
        self.programs = programs or {}
        self.groups = set()
        self.budget, self.t0 = budget, time.monotonic()  # seconds for the whole run (0: none)
        self.jobs, self.cef_jobs, self.retries, self.timeout = jobs, cef_jobs, retries, timeout
        self.fail_fast, self.last = fail_fast, last or {}
        self.mem_budget = mem_budget  # bytes; 0: no budget
        self.rss, self.started_at = 0, {}
        self.running = {}  # name -> Scene
        self.unconfirmed = set()  # child exit not confirmed: no more launches, even on a soft tier
        self.results = {}  # name -> dict
        self.cv = threading.Condition()
        self.order = []

    def can_start(self, s):
        # idle scenes (an idle period is what they test: browser-rlz, browser-netpolicy) sleep most
        # of their run: they take no -j slot (a Chromium slot still: its memory), at most IDLE_JOBS
        busy = [r for r in self.running.values() if "idle" not in r.tags]
        if "idle" in s.tags:
            if sum("idle" in r.tags for r in self.running.values()) >= IDLE_JOBS:
                return False
        elif len(busy) >= self.jobs:
            return False
        if self.running and ("alone" in s.tags or any("alone" in r.tags for r in self.running.values())):
            return False
        for lock in LOCKS:
            if lock in s.tags and any(lock in r.tags for r in self.running.values()):
                return False
        if "cef" in s.tags and sum("cef" in r.tags for r in self.running.values()) >= self.cef_jobs:
            return False
        # the memory budget: what runs now, what the scenes started lately may still grow to, and
        # what this one will take (one scene alone always starts)
        if self.mem_budget and self.running:
            now = time.monotonic()
            young = sum(mem_need(r) for r in self.running.values() if now - self.started_at.get(r.name, 0) < MEM_YOUNG)
            if self.rss + young + mem_need(s) > self.mem_budget:
                return False
        return True

    def remaining(self):
        if self.unconfirmed:
            return 0
        return self.budget - (time.monotonic() - self.t0) if self.budget else float("inf")

    def attempt(self, s, name):
        t0 = time.monotonic()
        own = self.timeout or max(TIMEOUT_MIN, TIMEOUT_X * max(s.secs, self.last.get(s.name, 0)))
        step = os.path.join(LOGS, name + ".step")
        log = os.path.join(LOGS, name + ".log")
        path = Path(LOGS, name + ".launch.json")
        deadline = t0 + min(own, self.remaining())
        record = prepare(self.programs, s.command, deadline)
        env = {"HOME": record["home"], "CFFIXED_USER_HOME": record["home"], "TMPDIR": record["tmp"],
               "PATH": "/usr/bin:/bin", "SHELL": "/bin/sh", "DECKHAND_DATA_DIR": record["data"],
               "DECKHAND_RUNTIME_DIR": record["run"], "DECKHAND_SCENE_RECORD": str(path),
               "DECKHAND_SCRIPT_STEP": step, "DECKHAND_SCRIPT_FAIL_FAST": "1" if self.fail_fast else "0"}
        for role, program in record["programs"].items():
            env["DECKHAND_" + role.upper()] = program["path"]
        if self.remaining() <= 0:
            return None, 0
        Path(step).unlink(missing_ok=True)
        with open(log, "w") as fh:
            fh.write(f"# {s.name}: {s.command}   (started {time.strftime('%H:%M:%S')}, load {os.getloadavg()[0]:.1f}, "
                     f"timeout {min(own, self.remaining()):.3g} s)\n")
            fh.flush()
            save(path, record)
            with self.cv:
                if self.remaining() <= 0:
                    os.remove(log)
                    return None, 0
                p = subprocess.Popen(guard_command(), cwd=ROOT, env=env, stdin=subprocess.PIPE, bufsize=0,
                                     stdout=fh, stderr=subprocess.STDOUT, start_new_session=True)
                self.groups.add(p.pid)
            rc = None
            try:
                message = json.dumps(record).encode() + b"\n"
                if p.stdin.write(message) != len(message):
                    raise OSError("incomplete launch record")
                rc = p.wait(timeout=max(0, deadline - time.monotonic()) + 5)
            finally:
                with self.cv:
                    self.groups.discard(p.pid)
                    if rc not in (0, 10, 124):
                        self.unconfirmed.add(s.name)
                p.stdin.close()
                if p.poll() is None:
                    try:
                        p.wait(timeout=3)
                    except subprocess.TimeoutExpired:
                        p.kill()
                        p.wait(timeout=2)
            secs = time.monotonic() - t0
            if rc == 10:
                rc = 1
            if rc == 124:
                why = "the run budget" if deadline < t0 + own else "the scene timeout"
                fh.write(f"\n# scenes.py: killed after {secs:.2f} s ({why})\n")
            if rc and last_step(name):
                fh.write(f"\n# last script step: {last_step(name)}\n")
            fh.write(f"\n# {s.name}: exit {rc} after {secs:.1f} s (load {os.getloadavg()[0]:.1f})\n")
        return rc, secs

    def not_run(self, s):
        reason = "child exit unconfirmed" if self.unconfirmed else f"the run's {self.budget:.0f} s budget was used up"
        self.results[s.name] = {"result": "NOT RUN", "times": [], "log": "-", "killed": False, "step": reason}
        print(f"NOT RUN {s.name} ({reason})", flush=True)

    def run_one(self, s):
        base = os.path.join(LOGS, s.name)
        log = base + ".log"
        times, step, killed, result = [], "", False, "NOT RUN"
        try:
            for name in (s.name, s.name + ".retry"):
                rc, secs = self.attempt(s, name)
                if rc is None:
                    break
                times.append(secs)
                killed = rc == 124
                # Keep the first failure intact until a retry actually ran.
                if name != s.name:
                    step = last_step(name) or step
                    os.link(log, base + ".1.log")  # keep the first log in place until atomic replacement
                    os.replace(base + ".retry.log", log)
                    if os.path.exists(base + ".retry.step"):
                        os.replace(base + ".retry.step", base + ".step")
                    elif os.path.exists(base + ".step"):
                        os.remove(base + ".step")
                if rc == 0:
                    result = "pass" if len(times) == 1 else "FLAKY"
                    break
                result, step = "FAIL", last_step(s.name)
                if killed or not self.retries or self.remaining() <= 0:
                    break  # never retry a timeout
        except Exception as e:
            # A worker error (e.g. a disappearing log) must also release the slot and wake the scheduler.
            result = "FAIL"
            step = f"{step + '; ' if step else ''}runner: {e}"
            if len(times) == 2 and os.path.isfile(base + ".retry.log"):
                log = base + ".retry.log"
        if s.name in self.unconfirmed:
            result, killed, step = "FAIL", False, f"infrastructure failure: child exit unconfirmed; {step}"
        with self.cv:
            del self.running[s.name]
            self.cv.notify_all()
            if result == "NOT RUN":
                self.not_run(s)
                return
            self.results[s.name] = {"result": result, "times": times, "log": os.path.relpath(log, ROOT),
                                    "killed": killed and result == "FAIL", "step": step}
            done = len(self.results)
            total = done + len(self.pending) + len(self.running)
            extra = (" (2 tries)" if len(times) > 1 else "") + (" KILLED (timeout)" if killed and result == "FAIL" else "")
            if result == "FAIL" and step:
                extra += f"  at {step}"
            print(f"[{done}/{total}] {result:5} {s.name} {sum(times):.0f}s{extra}", flush=True)

    def sample_memory(self):
        """Peak total RSS across the active attempts' process groups."""
        while not self.finished:
            try:
                out = subprocess.run(["/bin/ps", "-axo", "pgid=,rss="], capture_output=True, text=True,
                                     timeout=2, check=True).stdout
            except (OSError, subprocess.SubprocessError):
                # No reading: admit only one scene at a time until the next sample.
                self.rss = self.mem_budget
                time.sleep(0.5)
                continue
            kb = sum(int(r) for g, r in (l.split() for l in out.splitlines() if l.strip()) if int(g) in self.groups)
            self.rss = kb * 1024
            self.peak_rss = max(self.peak_rss, self.rss)
            time.sleep(0.5)

    def run(self):
        self.finished, self.peak_rss = False, 0
        self.t0 = time.monotonic()
        threading.Thread(target=self.sample_memory, daemon=True).start()
        try:
            self._run()
        finally:
            self.finished = True

    def _run(self):
        with self.cv:
            while self.pending or self.running:
                if self.pending and self.remaining() <= 0:
                    for s in self.pending:  # left unstarted: the summary prints before CI's job timeout
                        self.order.append(s.name)
                        self.not_run(s)
                    self.pending = []
                    continue
                started = False
                for s in list(self.pending):
                    if self.unconfirmed:
                        break
                    if self.can_start(s):
                        self.pending.remove(s)
                        self.running[s.name] = s
                        self.started_at[s.name] = time.monotonic()
                        self.order.append(s.name)
                        threading.Thread(target=self.run_one, args=(s,), daemon=True).start()
                        started = True
                if not started:
                    # memory goes down without a notify; the budget runs out without one
                    self.cv.wait(0.5 if self.mem_budget or self.budget else None)


def main():
    # the fixtures' file modes as on CI (a umask of 077 makes every file 0600, and Deckhand takes a
    # private file in pi's agent folder for a sign-in)
    os.umask(0o022)
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("names", nargs="*")
    ap.add_argument("--all", action="store_true")
    ap.add_argument("--required", action="store_true")
    ap.add_argument("--pr-smoke", action="store_true")
    ap.add_argument("--changed", nargs="?", const="", metavar="BASE")
    ap.add_argument("--area", metavar="PATH", action="append", help="repeatable")
    ap.add_argument("--shard", metavar="I/N")
    ap.add_argument("--ci", action="store_true", help="leave out noci scenes")
    ap.add_argument("-j", type=int, default=int(os.environ.get("SCENE_JOBS", "0")) or None,
                    help="scenes at a time, idle ones not counted (default: 8 with 10+ CPUs, 4 with 8+, "
                    "else 2; SCENE_JOBS)")
    ap.add_argument("--cef-jobs", type=int, default=int(os.environ.get("SCENE_CEF_JOBS", "0")) or None,
                    help="Chromium scenes at a time, idle ones counted: each holds 0.6-1.1 GB (default: 3 "
                    "with 10+ CPUs, else 1; SCENE_CEF_JOBS)")
    ap.add_argument("--mem-gb", type=float, default=float(os.environ.get("SCENE_MEM_GB", "3.5")),
                    help="start no scene that could take the run's total RSS past this (default 3.5; "
                    "SCENE_MEM_GB; 0: no budget)")
    ap.add_argument("--retries", type=int, default=1, choices=(0, 1))
    ap.add_argument("--timeout", type=int, default=0, help=f"seconds per attempt, for every scene (default: "
                    f"{TIMEOUT_X}x the scene's typical or last time, at least {TIMEOUT_MIN} s)")
    ap.add_argument("--max-minutes", type=float, default=float(os.environ.get("SCENE_MAX_MINUTES", "0")),
                    help="the whole run's budget: past it no scene starts and running ones are killed, so "
                    "the summary prints before a CI job's timeout (SCENE_MAX_MINUTES; default 0: none)")
    ap.add_argument("--no-fail-fast", action="store_true", help="run every script line after a failure "
                    "(DECKHAND_SCRIPT_FAIL_FAST=0): to see all of a script's failures at once")
    ap.add_argument("--strict", action="store_true", help="a flaky scene fails the run")
    ap.add_argument("--soft-tier", choices=TIERS, help="a failed scene of this tier is a warning, "
                    "not a failure (the nightly run's not-yet-required scenes)")
    ap.add_argument("--list", action="store_true")
    ap.add_argument("--check-map", action="store_true")
    a = ap.parse_args()
    os.chdir(ROOT)
    scenes, special = load()
    if a.check_map:
        sys.exit(0 if check_map(scenes, special) else 1)
    if not (a.names or a.all or a.required or a.pr_smoke or a.changed is not None or a.area):
        ap.error("name scenes, or use --all, --required, --pr-smoke, --changed or --area (--list shows them)")
    chosen = select(a, scenes, special)
    waiting = [f"{s.name} ({s.waits})" for s in scenes if s.waits]
    waits = f"{len(waiting)} waits" + (": " + ", ".join(waiting) if waiting else "")
    try:
        last = json.loads(Path(TIMES).read_text())
    except (OSError, ValueError):
        last = {}
    chosen.sort(key=lambda s: (-last.get(s.name, s.secs), s.name))  # longest first
    if a.list:
        for s in chosen:
            print(f"{s.name:20} {s.tier:9} {','.join(sorted(s.tags)) or '-':22} {s.secs:5.0f}s  {s.why}")
        print(f"{len(chosen)} scenes, {sum(s.secs for s in chosen) / 60:.1f} min serial; {waits}")
        return
    if not chosen:
        summary = f"scenes: nothing to run; {waits}"
        print(summary)
        os.makedirs(LOGS, exist_ok=True)
        Path(LOGS, "summary.txt").write_text(summary + "\n")
        return
    cpus = os.cpu_count() or 2
    jobs = a.j or (8 if cpus >= 10 else 4 if cpus >= 8 else 2)
    a.cef_jobs = a.cef_jobs or (3 if cpus >= 10 else 1)
    try:
        refuse_external_dirs()
        programs = build()
    except (OSError, ValueError, subprocess.CalledProcessError) as e:
        sys.exit(f"scenes: {e}")
    os.makedirs(LOGS, exist_ok=True)
    for s in chosen:
        for f in (s.name + ".log", s.name + ".1.log"):
            try:
                os.remove(os.path.join(LOGS, f))
            except FileNotFoundError:
                pass
    load0 = os.getloadavg()[0]
    print(f"scenes: {len(chosen)} scenes, {jobs} at a time (Chromium: {a.cef_jobs}; memory budget "
          f"{a.mem_gb:g} GB), load {load0:.1f}", flush=True)
    t0 = time.monotonic()
    r = Runner(chosen, jobs, a.cef_jobs, a.retries, a.timeout, int(a.mem_gb * 2**30), not a.no_fail_fast, last,
               a.max_minutes * 60, programs=programs)
    r.run()
    wall = time.monotonic() - t0

    times = dict(last)
    for name, res in r.results.items():
        if res["result"] == "pass":
            times[name] = round(res["times"][0], 1)
    try:
        Path(TIMES).write_text(json.dumps(times, indent=0, sort_keys=True))
    except OSError:
        pass
    rows = [f"{'scene':20} {'result':6} {'secs':>6}  log"]
    for name in r.order:
        res = r.results[name]
        t = " + ".join(f"{x:.0f}" for x in res["times"])
        rows.append(f"{name:20} {res['result']:6} {t:>6}  {res['log']}")
        if res["result"] == "NOT RUN":
            rows.append(f"{'':20} {res['step']}")
        elif res["result"] == "FAIL":
            rows.append(f"{'':20} {'killed after its timeout' if res['killed'] else 'failed'}; last script step: "
                        f"{res['step'] or '(none recorded)'}")
    tier_of = {s.name: s.tier for s in chosen}
    failed = [n for n in r.order if r.results[n]["result"] in ("FAIL", "NOT RUN")]
    soft = [n for n in failed if tier_of[n] == a.soft_tier and n not in r.unconfirmed]
    hard = [n for n in failed if n not in soft]
    flaky = [n for n in r.order if r.results[n]["result"] == "FLAKY"]
    serial = sum(sum(x["times"]) for x in r.results.values())
    rows.append(f"{len(r.order)} scenes in {wall / 60:.1f} min ({serial / 60:.1f} min of scene time, {jobs} at a time; "
                f"load {load0:.1f} -> {os.getloadavg()[0]:.1f}; peak memory {r.peak_rss / 2**30:.1f} GB)")
    rows.append(waits)
    if flaky:
        rows.append("FLAKY (failed, then passed on the retry; first log: <scene>.1.log): " + " ".join(flaky))
    if hard:
        rows.append("FAILED: " + " ".join(hard))
    if soft:
        rows.append(f"FAILED ({a.soft_tier}, not failing the run): " + " ".join(soft))
    text = "\n".join(rows)
    print("\n" + text)
    with open(os.path.join(LOGS, "summary.txt"), "w") as fh:
        fh.write(text + "\n")
    for n in failed:
        if r.results[n]["result"] == "NOT RUN":
            continue
        log = os.path.join(ROOT, r.results[n]["log"])
        try:
            with open(log, errors="replace") as fh:
                tail = fh.read().splitlines()[-30:]
        except OSError as e:
            tail = [f"log unavailable: {e}"]
        if GHA:
            kind = "warning" if n in soft else "error"
            print(f"::{kind}::scene {n} failed ({r.results[n]['log']})")
            print(f"::group::{n} (last 30 lines)")
        else:
            print(f"\n--- {n}: last 30 lines of {r.results[n]['log']}")
        print("\n".join(tail))
        if GHA:
            print("::endgroup::")
    if GHA:
        for n in flaky:
            print(f"::warning::scene {n} is flaky: failed, then passed ({r.results[n]['log'][:-4]}.1.log)")
    if hard or (a.strict and flaky):
        sys.exit(1)


if __name__ == "__main__":
    if sys.argv[1:] in (["--guard"], ["--mac-guard"]):
        try:
            if sys.argv[1] == "--mac-guard":
                mac_guard()
            status = guard()
        except Exception:
            import traceback
            traceback.print_exc()
            status = 125
        sys.exit(status)
    main()
