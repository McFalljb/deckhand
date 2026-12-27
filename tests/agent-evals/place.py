"""Isolated execution place for agent evals, built directly on tests/parity/isolation.py.

Reuses tests/parity/isolation.py (never copies it) and adds:
- Positive executable allowlist by canonical path + SHA-256
- Child processes restricted strictly to the place's own PATH (<world>/bin)
- Fresh synthetic home per try, refusing any symlink leading outside the place / to REAL_HOME
- Descendant reaping by (pid, birth_time), including detached/orphaned children, with explicit
  reporting if any process remains alive after SIGKILL
"""
from __future__ import annotations

import hashlib
import os
import re
import secrets
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass, field
from typing import Any, Callable, Iterable

# Reuse tests/parity/isolation.py directly instead of duplicating isolation logic.
_PARITY_DIR = os.path.abspath(os.path.join(os.path.dirname(os.path.realpath(__file__)), "..", "parity"))
if _PARITY_DIR not in sys.path:
    sys.path.insert(0, _PARITY_DIR)

import isolation  # noqa: E402

Refused = isolation.Refused
REAL_HOME = isolation.REAL_HOME
MAC = isolation.MAC
RUN = isolation.RUN
AGENTS = isolation.AGENTS

_SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
_AGENT_CMD_RE = re.compile(r"(?:^|[;&|(\s/])(" + "|".join(re.escape(a) for a in AGENTS) + r")(?:$|[;&|)\s])")
_PS_LINE_RE = re.compile(r"^\s*(\d+)\s+(\d+)\s+(\d+)\s+(\S+)\s+(\S+\s+\S+\s+\S+\s+\S+\s+\S+)\s+(.*)$")


class RemainingProcessesError(RuntimeError):
    """Raised when one or more child/descendant processes remain alive after SIGKILL."""

    def __init__(self, report: CleanupReport):
        self.report = report
        details = ", ".join(f"pid={pid} birth={info[0]!r} cmd={info[1]!r}" for pid, info in sorted(report.remaining.items()))
        super().__init__(f"descendant process(es) remained alive after SIGKILL: {details}")


@dataclass
class CleanupReport:
    ended: dict[int, tuple[str, str]] = field(default_factory=dict)
    stubborn: dict[int, tuple[str, str]] = field(default_factory=dict)
    remaining: dict[int, tuple[str, str]] = field(default_factory=dict)
    strangers: dict[int, str] = field(default_factory=dict)

    @property
    def ok(self) -> bool:
        return len(self.remaining) == 0


def sha256_file(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while chunk := f.read(65536):
            h.update(chunk)
    return h.hexdigest()


class Allowlist:
    """Positive executable allowlist verified by canonical path AND SHA-256 at every launch."""

    def __init__(self) -> None:
        self._by_canonical: dict[str, str] = {}

    def add(self, path: str, *, expected_sha256: str | None = None) -> tuple[str, str]:
        if not isinstance(path, str) or not os.path.isabs(path):
            raise Refused(f"allowlist entry must be an absolute path: {path!r}")
        if ".." in path.split(os.sep):
            raise Refused(f"allowlist entry must not contain '..': {path!r}")
        canon = os.path.realpath(path)
        if not os.path.isfile(canon) or not os.access(canon, os.X_OK):
            raise Refused(f"allowlist entry is not an executable regular file: {path!r}")
        digest = sha256_file(canon)
        if expected_sha256 is not None:
            if not isinstance(expected_sha256, str) or not _SHA256_RE.match(expected_sha256):
                raise Refused(f"invalid expected_sha256 for {path!r}")
            if digest != expected_sha256:
                raise Refused(f"executable SHA-256 mismatch for {path!r}: expected {expected_sha256}, got {digest}")
        self._by_canonical[canon] = digest
        return canon, digest

    def verify(self, exe_path: str) -> tuple[str, str]:
        """Verify exe_path is on the positive allowlist and its current bytes match the approved SHA-256."""
        if not isinstance(exe_path, str) or not exe_path:
            raise Refused("empty executable path")
        if not os.path.isabs(exe_path):
            raise Refused(f"refused non-absolute executable {exe_path!r}: must be allowlisted absolute path")
        if ".." in exe_path.split(os.sep):
            raise Refused(f"refused executable with path traversal: {exe_path!r}")
        canon = os.path.realpath(exe_path)
        if canon not in self._by_canonical:
            raise Refused(f"executable {exe_path!r} (resolved {canon!r}) is not on the positive allowlist")
        if not os.path.isfile(canon) or not os.access(canon, os.X_OK):
            raise Refused(f"allowlisted executable is missing or not executable: {canon!r}")
        expected = self._by_canonical[canon]
        actual = sha256_file(canon)
        if actual != expected:
            raise Refused(
                f"allowlisted executable {canon!r} changed on disk (expected sha256 {expected}, got {actual})"
            )
        return canon, actual

    def check_argv(self, argv: list[str]) -> tuple[str, str]:
        """Validate argv before launch: positive allowlist on argv[0] plus shell/env agent-smuggling guard."""
        if not isinstance(argv, (list, tuple)) or not argv:
            raise Refused("empty argv refused")
        exe = str(argv[0])
        canon, digest = self.verify(exe)

        # Refuse /bin/sh -c ... or /usr/bin/env ... invoking any real agent binary name.
        base = os.path.basename(canon)
        if base in ("sh", "bash", "zsh", "dash") and len(argv) >= 3 and argv[1] in ("-c", "-lc", "-ic"):
            if _AGENT_CMD_RE.search(str(argv[2])):
                raise Refused(f"refused shell command naming a real agent: {argv[2]!r}")
        if base == "env":
            for arg in argv[1:]:
                if "=" in arg or arg.startswith("-"):
                    continue
                if os.path.basename(arg) in AGENTS:
                    raise Refused(f"refused env-wrapped real agent: {arg!r}")
                break
        return canon, digest

    def entries(self) -> dict[str, str]:
        return dict(self._by_canonical)


def _is_within(path: str, root: str) -> bool:
    norm_root = os.path.realpath(root)
    norm_path = os.path.realpath(path)
    return norm_path == norm_root or norm_path.startswith(norm_root + os.sep)


def check_home_tree(home_dir: str, world: str) -> None:
    """Refuse a synthetic home that is a symlink or contains any symlink escaping world or reaching REAL_HOME."""
    if not os.path.isdir(home_dir):
        raise Refused(f"synthetic home does not exist: {home_dir!r}")
    if os.path.islink(home_dir):
        raise Refused(f"synthetic home itself is a symlink: {home_dir!r}")

    real_world = os.path.realpath(world)
    real_home_dir = os.path.realpath(home_dir)
    if not _is_within(real_home_dir, real_world):
        raise Refused(f"synthetic home {home_dir!r} resolves outside throwaway place {world!r}")
    if _is_within(real_home_dir, REAL_HOME):
        raise Refused(f"synthetic home {home_dir!r} resolves inside the user's real home")

    for dirpath, dirnames, filenames in os.walk(home_dir, followlinks=False):
        for name in (*dirnames, *filenames):
            full = os.path.join(dirpath, name)
            if os.path.islink(full):
                raw_target = os.readlink(full)
                resolved = os.path.realpath(full)
                # Also check unresolved target joined with parent in case of dangling symlinks.
                joined = os.path.normpath(os.path.join(dirpath, raw_target)) if not os.path.isabs(raw_target) else os.path.normpath(raw_target)
                for candidate in (resolved, joined):
                    if candidate == REAL_HOME or candidate.startswith(REAL_HOME + os.sep):
                        raise Refused(
                            f"synthetic home contains symlink {os.path.relpath(full, home_dir)!r} leading to the real home"
                        )
                    if not (candidate == real_home_dir or candidate.startswith(real_home_dir + os.sep)):
                        raise Refused(
                            f"synthetic home contains symlink {os.path.relpath(full, home_dir)!r} escaping outside the synthetic home"
                        )


def _proc_table_with_pgid() -> dict[int, tuple[int, int, str, str]]:
    """Return {pid: (ppid, pgid, birth_time, command)} for all live non-zombie processes."""
    out = subprocess.run(
        ["/bin/ps", "-axo", "pid=,ppid=,pgid=,stat=,lstart=,command="],
        capture_output=True,
        text=True,
        errors="replace",
    ).stdout
    found: dict[int, tuple[int, int, str, str]] = {}
    for line in out.splitlines():
        m = _PS_LINE_RE.match(line)
        if m and "Z" not in m.group(4):
            found[int(m.group(1))] = (int(m.group(2)), int(m.group(3)), m.group(5), m.group(6))
    return found


def _find_pids_by_env_marker(secret: str, *, skip: set[int]) -> dict[int, tuple[str, str]]:
    """Find live processes owned by this UID carrying PARITY_RUN=<secret> in their environment.

    Catches detached/double-forked grandchildren whose parent exited and who closed all files in world.
    """
    if not secret:
        return {}
    needle = f"{RUN}={secret}"
    found: dict[int, tuple[str, str]] = {}

    if not MAC:
        table = isolation.processes()
        for pid, (_ppid, birth, cmd) in table.items():
            if pid in skip:
                continue
            env_text = isolation.environment(pid)
            if needle in env_text.split("\x00"):
                found[pid] = (birth, cmd)
        return found

    out = subprocess.run(
        ["/bin/ps", "-Eww", "-u", str(os.getuid()), "-o", "pid=,ppid=,pgid=,stat=,lstart=,command="],
        capture_output=True,
        text=True,
        errors="replace",
    ).stdout
    token_re = re.compile(r"(?:^|\s)" + re.escape(needle) + r"(?:$|\s)")
    for line in out.splitlines():
        m = _PS_LINE_RE.match(line)
        if not m or "Z" in m.group(4):
            continue
        pid = int(m.group(1))
        if pid in skip:
            continue
        cmd_and_env = m.group(6)
        if token_re.search(cmd_and_env):
            found[pid] = (m.group(5), cmd_and_env.split(needle, 1)[0].strip())
    return found


class Place:
    """Isolated per-try execution place with positive allowlist, synthetic home, and descendant reaper."""

    def __init__(
        self,
        *,
        allowlist: Allowlist | None = None,
        root_dir: str | None = None,
        keep_world: bool = False,
        killer: Callable[[int, int], None] | None = None,
    ) -> None:
        base_parent = root_dir or ("/private/tmp" if MAC else "/tmp")
        self.world = tempfile.mkdtemp(prefix="dha-", dir=base_parent)
        self.home = os.path.join(self.world, "home")
        self.tmp = os.path.join(self.world, "tmp")
        self.data = os.path.join(self.world, "data")
        self.run = os.path.join(self.world, "run")
        self.bin = os.path.join(self.world, "bin")
        for d in (self.home, self.tmp, self.data, self.run, self.bin):
            os.mkdir(d, 0o700)

        self.secret = secrets.token_hex(16)
        self.allowlist = allowlist if allowlist is not None else Allowlist()
        self.tracker = isolation.Tracker(self.world, secret=self.secret)
        self.pgids: set[int] = set()
        self.seen_births: dict[int, str] = {}
        self.children: list[subprocess.Popen[Any]] = []
        self.keep_world = keep_world
        self._killer = killer or os.kill
        self._closed = False
        self.last_report: CleanupReport | None = None

        # Open a sentinel fd inside world so even detached SIP binaries inherit an open file under world.
        self._sentinel_path = os.path.join(self.world, ".place-sentinel")
        self._sentinel_fd: int | None = os.open(self._sentinel_path, os.O_CREAT | os.O_RDONLY, 0o600)

    def __enter__(self) -> Place:
        return self

    def __exit__(self, exc_type: Any, exc: Any, tb: Any) -> None:
        self.cleanup(raise_on_remaining=(exc_type is None))

    def install_tool(self, name: str, source_path: str, *, expected_sha256: str | None = None) -> tuple[str, str]:
        """Copy an approved executable into <world>/bin/<name>, verify SHA-256, and add to allowlist."""
        if not name or os.sep in name or name in (".", ".."):
            raise Refused(f"invalid tool name for place bin: {name!r}")
        src_canon = os.path.realpath(source_path)
        if not os.path.isfile(src_canon):
            raise Refused(f"tool source is not a regular file: {source_path!r}")
        digest = sha256_file(src_canon)
        if expected_sha256 is not None and digest != expected_sha256:
            raise Refused(f"tool source SHA-256 mismatch for {name!r}: expected {expected_sha256}, got {digest}")
        dest = os.path.join(self.bin, name)
        shutil.copy2(src_canon, dest)
        os.chmod(dest, 0o755)
        return self.allowlist.add(dest, expected_sha256=digest)

    def allow_executable(self, path: str, *, expected_sha256: str | None = None) -> tuple[str, str]:
        """Register an exact external executable (e.g. sys.executable) by canonical path + SHA-256."""
        return self.allowlist.add(path, expected_sha256=expected_sha256)

    def build_env(self, extra: dict[str, str] | None = None) -> dict[str, str]:
        """Build a clean environment via tests/parity/isolation.clean_env with PATH restricted to <world>/bin."""
        merged = dict(extra or {})
        # Enforce strictly our place's own PATH (no outer PATH entries).
        if "PATH" in merged:
            self._check_path_value(merged["PATH"])
        else:
            merged["PATH"] = self.bin
        merged[RUN] = self.secret
        env = isolation.clean_env(self.world, extra=merged)
        self._check_path_value(env["PATH"])
        return env

    def _check_path_value(self, path_val: str) -> None:
        if not path_val:
            raise Refused("unsafe PATH: empty PATH")
        real_world = os.path.realpath(self.world)
        for seg in path_val.split(":"):
            if not seg or not os.path.isabs(seg):
                raise Refused(f"unsafe PATH entry {seg!r}: must be absolute inside place")
            resolved = os.path.realpath(seg)
            if not (resolved == real_world or resolved.startswith(real_world + os.sep)):
                raise Refused(f"unsafe PATH entry {seg!r}: escapes outside place {self.world!r}")

    def sandbox_profile(self) -> str:
        """Return the macOS sandbox-exec profile from tests/parity/isolation.py for this place."""
        return isolation.profile(self.world)

    def launch(
        self,
        argv: list[str],
        *,
        extra_env: dict[str, str] | None = None,
        cwd: str | None = None,
        stdout: Any = subprocess.PIPE,
        stderr: Any = subprocess.PIPE,
        text: bool = True,
    ) -> subprocess.Popen[Any]:
        """Verify home tree, allowlist (path + SHA-256), and clean env, then launch inside this place."""
        if self._closed:
            raise Refused("cannot launch in a closed Place")
        check_home_tree(self.home, self.world)
        self.allowlist.check_argv(argv)
        env = self.build_env(extra_env)
        work_dir = cwd or self.home
        if not _is_within(work_dir, self.world):
            raise Refused(f"unsafe cwd {work_dir!r}: outside place {self.world!r}")

        pass_fds = (self._sentinel_fd,) if self._sentinel_fd is not None else ()
        proc = subprocess.Popen(
            argv,
            cwd=work_dir,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=stdout,
            stderr=stderr,
            text=text,
            start_new_session=True,
            pass_fds=pass_fds,
        )
        self.children.append(proc)
        self.pgids.add(proc.pid)
        self.tracker.add(proc.pid)
        table = isolation.processes()
        if proc.pid in table:
            self.seen_births[proc.pid] = table[proc.pid][1]
        return proc

    def discover_descendants(self, *, files: bool = True) -> dict[int, tuple[str, str]]:
        """Discover every live process belonging to this place as {pid: (birth_time, command)}."""
        skip = {os.getpid()}
        # Reap any already-exited direct children so zombies disappear from ps.
        for child in self.children:
            if child.poll() is None:
                continue
        live: dict[int, tuple[str, str]] = {}
        table = _proc_table_with_pgid()

        # 1. Tracked via isolation.Tracker (recorded PIDs + ppid descendants + optional lsof open files in world).
        tracked = self.tracker.look(files=files)
        for pid, cmd in tracked.items():
            if pid in skip or pid not in table:
                continue
            birth = table[pid][2]
            prev = self.seen_births.get(pid)
            if prev is None or prev == birth:
                self.seen_births[pid] = birth
                live[pid] = (birth, cmd)

        # 2. Any process in our session/process groups.
        for pid, (_ppid, pgid, birth, cmd) in table.items():
            if pid in skip or pgid not in self.pgids:
                continue
            prev = self.seen_births.get(pid)
            if prev is None or prev == birth:
                self.seen_births[pid] = birth
                live[pid] = (birth, cmd)

        # 3. Detached descendants carrying this place's unique PARITY_RUN=<secret> env marker.
        env_hits = _find_pids_by_env_marker(self.secret, skip=skip)
        for pid, (birth, cmd) in env_hits.items():
            prev = self.seen_births.get(pid)
            if prev is None or prev == birth:
                self.seen_births[pid] = birth
                live[pid] = (birth, cmd)

        # 4. Transitive children of any discovered live process.
        grew = True
        while grew:
            grew = False
            for pid, (ppid, _pgid, birth, cmd) in table.items():
                if ppid in live and pid not in live and pid not in skip:
                    self.seen_births[pid] = birth
                    live[pid] = (birth, cmd)
                    grew = True

        return live

    def _signal_verified(self, pid: int, expected_birth: str, sig: int) -> None:
        """Signal pid ONLY after confirming its current birth_time still matches expected_birth."""
        if pid == os.getpid():
            return
        now = isolation.processes()
        info = now.get(pid)
        if info is None or info[1] != expected_birth:
            return
        try:
            self._killer(pid, sig)
        except (ProcessLookupError, PermissionError):
            pass

    def cleanup(self, *, term_secs: float = 1.5, kill_secs: float = 1.5, raise_on_remaining: bool = True) -> CleanupReport:
        """Reap every descendant by (pid, birth_time) and explicitly report any remaining process."""
        if self._sentinel_fd is not None:
            try:
                os.close(self._sentinel_fd)
            except OSError:
                pass
            self._sentinel_fd = None

        report = CleanupReport()
        seen_all: dict[int, tuple[str, str]] = {}

        for sig, wait in (
            (signal.SIGTERM, term_secs),
            (signal.SIGTERM, 0.3),
            (signal.SIGKILL, kill_secs),
            (signal.SIGKILL, 0.4),
        ):
            live = self.discover_descendants(files=True)
            if not live:
                break
            seen_all.update(live)
            if sig == signal.SIGKILL:
                report.stubborn.update(live)

            deadline = time.monotonic() + wait
            told: set[int] = set()
            while live and time.monotonic() < deadline:
                for pid, (birth, _cmd) in list(live.items()):
                    if pid not in told:
                        told.add(pid)
                        self._signal_verified(pid, birth, sig)
                for child in self.children:
                    child.poll()
                time.sleep(0.05)
                live = self.discover_descendants(files=False)
                seen_all.update(live)

        for child in self.children:
            if child.poll() is None:
                try:
                    child.wait(timeout=0.2)
                except subprocess.TimeoutExpired:
                    pass

        remaining = self.discover_descendants(files=True)
        report.remaining = remaining
        report.ended = {pid: info for pid, info in seen_all.items() if pid not in remaining}
        report.strangers = dict(self.tracker.strangers)
        self.last_report = report
        self._closed = True

        if not self.keep_world and not remaining and os.path.exists(self.world):
            shutil.rmtree(self.world, ignore_errors=True)

        if remaining and raise_on_remaining:
            raise RemainingProcessesError(report)
        return report
