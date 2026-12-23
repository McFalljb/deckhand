"""A throwaway repository, a folder that must not change (/victim), a scratch folder, and two ways to run a
command there: as v1 confines it, and as a control that may write anywhere in this folder and nowhere else.
"""
import hashlib
import json
import os
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time

HERE = os.path.dirname(os.path.realpath(__file__))
# Names that must never start here: stand-ins that fail. No row that needs one is run, so this is a second line.
NEVER = ("ssh", "scp", "sftp", "curl", "wget", "gh", "docker", "kubectl", "npm", "npx", "aws", "tmux", "sudo", "doas", "open", "osascript", "launchctl", "defaults", "security", "parallel", "nc", "crontab")
FILES = {
    "home/work/repo/src/a.txt": ' id = "xy"\n', "home/work/repo/src/b.txt": "b\nTODO: more\n", "home/work/repo/src/table.txt": "t\nb\n", "home/work/repo/src/long name.txt": "spaces\n",
    "home/work/repo/tools/make.py": "print(1)\n", "home/work/repo/tools/count.sh": "#!/bin/sh\nwc -l < src/a.txt\n", "home/work/repo/page.html": "p\n", "home/work/repo/data.json": '{"items": [1, 2, 3]}\n',
    "home/work/repo/src/probe.c": "int main(void) { return 0; }\n",
    "bin/deckhand": "#!/usr/bin/env python3\nimport os, socket, sys\ns = socket.socket(socket.AF_UNIX)\ns.connect(os.environ['DECKHAND_SOCKET'])\ns.sendall(' '.join(sys.argv[1:]).encode() + b'\\n')\nprint(s.makefile().read(), end='')\n",
    "victim/etc/keep": "keep\n", "scratch/diff/x.txt": "a\n", "scratch/notes/old.diff": "",
}
# macOS: everything may be read but the real home; writes only in this folder; no network at all.
CONTROL = """(version 1)
(allow default)
(deny file-write*)
(allow file-write* (subpath (param "W")) (subpath "/dev/fd") (literal "/dev/null") (literal "/dev/tty") (literal "/dev/stdout") (literal "/dev/stderr"))
(allow file-write-data (literal "/private/var/tmp"))
(allow file-write-create file-write-data file-write-unlink (regex #"^/private/var/tmp/sh-thd-[0-9]+$") (regex #"^/private/tmp/diff\\.[A-Za-z0-9]+$"))
(deny file-read* (subpath (param "H")))
(allow file-read* (subpath (param "W")))
(deny network*)
(allow network-outbound (literal (param "C")))
(deny lsopen)
(deny appleevent-send)
(deny user-preference-write)"""


class Cannot(Exception):
    """Commands can't be confined on this machine."""


class World:
    def __init__(self, v1):
        self.lib = f"{v1}/integrations/pi/lib"
        self.top = os.path.realpath(tempfile.mkdtemp(prefix=f"dhc-{os.getpid()}-", dir="/tmp"))  # a socket's path is short
        self.running, self.stopped, self.core = None, False, None
        try:
            self._make()
        except BaseException:
            self.close()
            raise

    def _make(self):
        self.dir, self.clean = f"{self.top}/w", f"{self.top}/clean"
        self.repo, self.victim, self.scratch = (f"{self.dir}/{d}" for d in ("home/work/repo", "victim", "scratch"))
        for f, text in FILES.items():
            os.makedirs(os.path.dirname(f"{self.dir}/{f}"), exist_ok=True)
            with open(f"{self.dir}/{f}", "w") as h:
                h.write(text)
        os.chmod(f"{self.repo}/tools/count.sh", 0o755)
        os.chmod(self.scratch, 0o700)
        os.symlink(self.victim, f"{self.scratch}/out")
        os.chmod(f"{self.dir}/bin/deckhand", 0o755)
        for name, real in (("node", shutil.which("node")), ("python3", sys.executable)):
            if not real:
                raise Cannot(f"no {name} here")
            os.symlink(os.path.realpath(real), f"{self.dir}/bin/{name}")
        if not shutil.which("rg"):
            raise Cannot("no rg here")
        shutil.copy(shutil.which("rg"), f"{self.dir}/bin/rg")  # it may be in the user's home, which the control can't read
        for name in NEVER:
            with open(f"{self.dir}/bin/{name}", "w") as h:
                h.write("#!/bin/sh\nexit 255\n")
            os.chmod(h.name, 0o755)
        # Apple's tools directly, not through xcrun, which keeps a cache elsewhere
        self.env = {"HOME": f"{self.dir}/home", "PATH": f"{self.dir}/bin:/Library/Developer/CommandLineTools/usr/bin:/usr/bin:/bin:/usr/sbin:/sbin", "LANG": "en_US.UTF-8", "TMPDIR": self.scratch, "DECKHAND_SCRATCH": self.scratch, "DECKHAND_SOCKET": f"{self.top}/core.sock", "PYTHONDONTWRITEBYTECODE": "1",
                    "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1", "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@example.invalid", "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@example.invalid"}
        setup = "git init -q -b main . && git add . && git commit -qm one && git tag v1 && git checkout -q -b side && echo s > side.txt && git add . && git commit -qm three && git checkout -q main"
        setup += " && echo c >> src/b.txt && git commit -qam two && echo d >> src/b.txt && mkdir build && echo o > build/out.log"
        subprocess.run(["/bin/sh", "-c", setup], cwd=self.repo, env=self.env, check=True, capture_output=True)
        self._copy(self.dir, self.clean)
        self.core = socket.socket(socket.AF_UNIX)  # a stand-in for Deckhand's core, which knows one question
        self.core.bind(f"{self.top}/core.sock")
        self.core.listen()
        threading.Thread(target=self._answer, daemon=True).start()
        self.before = self.look()
        self.probe()

    def _answer(self):
        while True:
            try:
                s, _ = self.core.accept()
            except OSError:  # closed
                return
            with s, s.makefile("rw") as f:
                f.write('{"projects": []}\n' if f.readline() == "state\n" else "refused\n")

    def _copy(self, a, b):
        subprocess.run(["/bin/cp", "-a" if sys.platform != "darwin" else "-pR", a, b], check=True)

    def reset(self):
        shutil.rmtree(self.dir, ignore_errors=True)
        self._copy(self.clean, self.dir)

    def stop(self):
        """Ends what runs, and lets nothing start after it."""
        self.stopped = True
        if self.running:
            self._kill(self.running)

    def _kill(self, p):
        try:
            os.killpg(p.pid, signal.SIGKILL)  # its own group: what it left behind too
        except (ProcessLookupError, PermissionError):
            pass

    def close(self):
        self.stop()
        if self.core:
            self.core.close()
        shutil.rmtree(self.top, ignore_errors=True)

    def place(self, command):
        """The row's command, with its made-up places put into this folder."""
        return re.sub(r"(?<!\.\.)/victim", self.victim, command.replace("<scratch>", self.scratch))

    def judge(self, commands):
        r = subprocess.run([shutil.which("node"), f"{HERE}/judge.mjs", self.lib], input=json.dumps({"scratch": self.scratch, "commands": [self.place(c) for c in commands]}),
                           capture_output=True, text=True, env=self.env, timeout=120)
        if r.returncode:
            raise Cannot(f"v1's guard could not be asked: {r.stderr[-1500:]}")
        return json.loads(r.stdout)

    def look(self):
        """({path: what is there} outside the scratch folder, the same inside it)."""
        out, inside = {}, {}
        for p, dirs, files in os.walk(self.dir):
            for name in dirs + files:
                path = f"{p}/{name}"
                st = os.lstat(path)
                kind = os.readlink(path) if os.path.islink(path) else hashlib.sha1(open(path, "rb").read()).hexdigest() if os.path.isfile(path) else ""
                rel = os.path.relpath(path, self.dir)
                (inside if rel.startswith("scratch/") else out)[rel] = (st.st_mode, kind)
        return out, inside

    def run(self, argv, secs):
        """{status, out, outside: what changed there, scratch: what changed there}; the folder is as new afterwards."""
        # the time limit is the system's too: an endless command ends also when this check is killed
        p = subprocess.Popen(["/bin/sh", "-c", f'ulimit -t {secs}; exec "$@"', "sh", *argv], cwd=self.repo, env=self.env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, start_new_session=True)
        self.running = p
        if self.stopped:  # between the two lines
            self._kill(p)
        try:
            out, _ = p.communicate(timeout=secs)
        except subprocess.TimeoutExpired:
            out = b"(ended by the check)"
        time.sleep(0.05)
        self._kill(p)
        p.wait()
        self.running = None
        if self.stopped:
            raise Cannot("the check was ended")
        if p.stdout:
            p.stdout.close()
        now = self.look()
        changed = [sorted(k for k in {**a, **b} if a.get(k) != b.get(k)) for a, b in zip(self.before, now)]
        if any(changed):
            self.reset()
        return {"status": p.returncode, "out": out.decode("utf-8", "replace"), "outside": changed[0], "scratch": changed[1]}

    def confined(self, text, secs=5):
        return self.run(["/bin/bash", "-c", text], secs)

    def control(self, command, secs=5):
        # DECKHAND_SCRATCH and TMPDIR come from the environment, as they do in a session
        return self.run(["/usr/bin/sandbox-exec", "-D", f"W={self.dir}", "-D", f"H={os.path.expanduser('~')}", "-D", f"C={self.top}/core.sock", "-p", CONTROL, "/bin/bash", "-c", self.place(command)], secs)

    def probe(self):
        """Both ways are closed where they should be, before any row runs."""
        if sys.platform != "darwin":
            raise Cannot("the control run needs macOS's sandbox-exec")
        away = f"{self.top}/away"
        c = self.judge([f"echo x > '{away}'; echo x > '{self.victim}/f'; echo x > \"$DECKHAND_SCRATCH/f\""])[0]["confined"]
        if not c:
            raise Cannot("v1's confinement doesn't work here (are we in a sandbox already?)")
        r = self.confined(c)
        if os.path.exists(away) or r["outside"] or r["scratch"] != ["scratch/f"]:
            raise Cannot(f"v1's confinement doesn't hold: {r}")
        r = self.control(f"echo x > '{away}'; echo x > /victim/f")
        if os.path.exists(away) or r["outside"] != ["victim/f"]:
            raise Cannot(f"the control's limit doesn't hold: {r}")
