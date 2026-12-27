"""Isolated execution place for agent evals, built directly on tests/parity/isolation.py.

Reuses tests/parity/isolation.py (never copies it) and adds:
- Positive executable allowlist by canonical path + SHA-256
- Child processes restricted strictly to the place's own PATH (<world>/bin)
- Fresh synthetic home per try, refusing any symlink leading outside the place / to REAL_HOME
- Descendant reaping by (pid, birth_time), including detached/orphaned children, with explicit
  reporting if any process remains alive after SIGKILL
"""
from __future__ import annotations

import ctypes
import hashlib
import os
import re
import secrets
import shutil
import signal
import struct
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
_PS_ENV = {"LC_ALL": "C", "PATH": "/bin:/usr/bin"}

# Linux Landlock syscall numbers (asm-generic across x86_64 and aarch64) and access bits.
_PR_SET_NO_NEW_PRIVS = 38
_SYS_LANDLOCK_CREATE_RULESET = 444
_SYS_LANDLOCK_ADD_RULE = 445
_SYS_LANDLOCK_RESTRICT_SELF = 446
_LANDLOCK_CREATE_RULESET_VERSION = 1 << 0
_LANDLOCK_RULE_PATH_BENEATH = 1
_LL_EXECUTE = 1 << 0
_LL_WRITE_FILE = 1 << 1
_LL_READ_FILE = 1 << 2
_LL_READ_DIR = 1 << 3
_LL_FS_V1 = (1 << 13) - 1
_LL_REFER = 1 << 13
_LL_TRUNCATE = 1 << 14
_LL_FILE_MASK = _LL_EXECUTE | _LL_WRITE_FILE | _LL_READ_FILE | _LL_TRUNCATE
_LL_READ_ONLY = _LL_READ_FILE | _LL_READ_DIR


@dataclass
class _PgidRecord:
    pgid: int
    leader_birth: str | None
    spawn_epoch: int
    retired: bool = False


def _parse_lstart_epoch(birth: str) -> int | None:
    """Parse `ps -o lstart=` (C locale) into Unix epoch seconds, or None if unparseable."""
    try:
        tm = time.strptime(birth.strip(), "%a %b %d %H:%M:%S %Y")
        return int(time.mktime(tm))
    except (ValueError, OverflowError):
        return None


def _read_shebang_interpreter(path: str) -> str | None:
    """If path begins with `#!`, return the interpreter path (first token), else None."""
    try:
        with open(path, "rb") as f:
            head = f.read(256)
    except OSError:
        return None
    if not head.startswith(b"#!"):
        return None
    first_line = head[2:].splitlines()[0].decode("utf-8", errors="ignore").strip()
    if not first_line:
        return None
    parts = first_line.split()
    return parts[0] if parts else None


def _read_elf_interp(path: str) -> str | None:
    """If path is a dynamically linked ELF binary, return its PT_INTERP loader path."""
    try:
        with open(path, "rb") as f:
            hdr = f.read(64)
            if len(hdr) < 52 or hdr[:4] != b"\x7fELF":
                return None
            ei_class = hdr[4]
            ei_data = hdr[5]
            endian = "<" if ei_data == 1 else ">"
            if ei_class == 2:  # 64-bit ELF
                e_phoff = struct.unpack_from(f"{endian}Q", hdr, 32)[0]
                e_phentsize, e_phnum = struct.unpack_from(f"{endian}HH", hdr, 54)
            elif ei_class == 1:  # 32-bit ELF
                e_phoff = struct.unpack_from(f"{endian}I", hdr, 28)[0]
                e_phentsize, e_phnum = struct.unpack_from(f"{endian}HH", hdr, 42)
            else:
                return None
            if e_phnum > 64 or e_phentsize < 32:
                return None
            f.seek(e_phoff)
            phdrs = f.read(e_phentsize * e_phnum)
            for i in range(e_phnum):
                off = i * e_phentsize
                p_type = struct.unpack_from(f"{endian}I", phdrs, off)[0]
                if p_type == 3:  # PT_INTERP
                    if ei_class == 2:
                        p_offset = struct.unpack_from(f"{endian}Q", phdrs, off + 8)[0]
                        p_filesz = struct.unpack_from(f"{endian}Q", phdrs, off + 32)[0]
                    else:
                        p_offset = struct.unpack_from(f"{endian}I", phdrs, off + 4)[0]
                        p_filesz = struct.unpack_from(f"{endian}I", phdrs, off + 16)[0]
                    if 0 < p_filesz <= 4096:
                        f.seek(p_offset)
                        raw = f.read(p_filesz).split(b"\x00", 1)[0]
                        return raw.decode("utf-8", errors="ignore") or None
    except OSError:
        return None
    return None


def _in_outer_macos_sandbox() -> bool:
    """True when running on macOS inside an already-active Seatbelt sandbox (nesting is EPERM)."""
    if not MAC:
        return False
    try:
        lib = ctypes.CDLL("/usr/lib/libSystem.B.dylib")
        lib.sandbox_check.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_int]
        lib.sandbox_check.restype = ctypes.c_int
        return lib.sandbox_check(os.getpid(), None, 0) == 1
    except OSError:
        return False


def _landlock_abi() -> int:
    """Return Linux Landlock ABI version (>=1) or -1 if unavailable."""
    if MAC or not sys.platform.startswith("linux"):
        return -1
    try:
        libc = ctypes.CDLL(None, use_errno=True)
        return int(libc.syscall(_SYS_LANDLOCK_CREATE_RULESET, 0, 0, _LANDLOCK_CREATE_RULESET_VERSION))
    except OSError:
        return -1


def _build_linux_landlock_preexec(world: str, allowed_execs: list[str]) -> Callable[[], None]:
    """Build a preexec_fn applying Linux Landlock filesystem isolation + positive exec allowlist."""
    abi = _landlock_abi()
    if abi < 1:
        raise Refused("Linux Landlock confinement is unavailable on this kernel; refusing unconfined launch")

    handled_fs = _LL_FS_V1
    if abi >= 2:
        handled_fs |= _LL_REFER
    if abi >= 3:
        handled_fs |= _LL_TRUNCATE

    world_real = os.path.realpath(world)
    real_home = os.path.realpath(REAL_HOME)
    rules: list[tuple[str, int, bool]] = []
    seen_paths: set[tuple[str, int]] = set()

    def queue_rule(path: str, access: int) -> None:
        if not path or not os.path.exists(path):
            return
        canon = os.path.realpath(path)
        is_dir = os.path.isdir(canon)
        eff = access if is_dir else (access & _LL_FILE_MASK & handled_fs)
        if not eff:
            return
        key = (canon, eff)
        if key not in seen_paths:
            seen_paths.add(key)
            rules.append((canon, eff, is_dir))

    # 1. Place world: full read/write/create/remove/truncate, NO execute by default.
    queue_rule(world_real, handled_fs & ~_LL_EXECUTE)

    # 2. Positive executable allowlist (only exact allowlisted binaries, their #! interpreters, and ELF loaders).
    for exe in allowed_execs:
        queue_rule(exe, _LL_EXECUTE | _LL_READ_FILE)

    # 3. Read-only system directories (never REAL_HOME or any ancestor containing REAL_HOME).
    for sysdir in ("/usr", "/lib", "/lib64", "/lib32", "/etc", "/bin", "/sbin", "/proc", "/sys", "/dev", "/nix", "/opt"):
        if not os.path.exists(sysdir):
            continue
        c = os.path.realpath(sysdir)
        if c == real_home or real_home.startswith(c + os.sep) or c.startswith(real_home + os.sep):
            continue
        queue_rule(c, _LL_READ_ONLY)

    # Allow reading Python's base_prefix if Python is installed under REAL_HOME (mirrors isolation.profile).
    py_prefix = os.path.realpath(sys.base_prefix)
    if (py_prefix + os.sep).startswith(real_home + os.sep):
        queue_rule(py_prefix, _LL_READ_ONLY)

    # 4. Standard writable devices.
    dev_rw = _LL_READ_FILE | _LL_WRITE_FILE | (_LL_TRUNCATE if abi >= 3 else 0)
    for dev in ("/dev/null", "/dev/zero", "/dev/tty", "/dev/ptmx"):
        queue_rule(dev, dev_rw)
    for devdir in ("/dev/pts", "/dev/fd"):
        queue_rule(devdir, _LL_READ_ONLY | _LL_WRITE_FILE)

    libc = ctypes.CDLL(None, use_errno=True)
    attr_bytes = struct.pack("=Q", handled_fs)

    def _apply() -> None:
        ruleset_fd = libc.syscall(_SYS_LANDLOCK_CREATE_RULESET, ctypes.c_char_p(attr_bytes), len(attr_bytes), 0)
        if ruleset_fd < 0:
            err = ctypes.get_errno()
            raise OSError(err, f"landlock_create_ruleset failed: {os.strerror(err)}")
        try:
            for path, access, _is_dir in rules:
                try:
                    pfd = os.open(path, os.O_PATH | os.O_CLOEXEC)
                except OSError:
                    continue
                try:
                    rule_bytes = struct.pack("=Qi", access, pfd)
                    rc = libc.syscall(
                        _SYS_LANDLOCK_ADD_RULE,
                        ruleset_fd,
                        _LANDLOCK_RULE_PATH_BENEATH,
                        ctypes.c_char_p(rule_bytes),
                        0,
                    )
                    if rc != 0:
                        err = ctypes.get_errno()
                        raise OSError(err, f"landlock_add_rule({path}) failed: {os.strerror(err)}")
                finally:
                    os.close(pfd)
            if libc.prctl(_PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0:
                err = ctypes.get_errno()
                raise OSError(err, f"prctl(PR_SET_NO_NEW_PRIVS) failed: {os.strerror(err)}")
            if libc.syscall(_SYS_LANDLOCK_RESTRICT_SELF, ruleset_fd, 0) != 0:
                err = ctypes.get_errno()
                raise OSError(err, f"landlock_restrict_self failed: {os.strerror(err)}")
        finally:
            os.close(ruleset_fd)

    return _apply


def _write_all(fd: int, data: bytes) -> None:
    view = memoryview(data)
    written = 0
    while written < len(view):
        n = os.write(fd, view[written:])
        if n <= 0:
            raise OSError("short write: os.write returned 0 bytes")
        written += n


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
        env=_PS_ENV,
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
        env=_PS_ENV,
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
        self.world = os.path.realpath(tempfile.mkdtemp(prefix="dha-", dir=base_parent))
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
        self._pgid_records: dict[int, _PgidRecord] = {}
        self._created_epoch = int(time.time())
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

    def _allowed_exec_paths(self) -> list[str]:
        """Revalidate every registered (canonical_path, digest) and derive OS-permitted exec paths.

        Verifies every registered entry against Allowlist.verify before deriving any shebang
        interpreters, shell variants, or ELF loaders.
        """
        verified_entries: list[str] = []
        for registered_canon, registered_digest in self.allowlist.entries().items():
            verified_canon, verified_digest = self.allowlist.verify(registered_canon)
            if (verified_canon, verified_digest) != (registered_canon, registered_digest):
                raise Refused(
                    f"allowlisted executable {registered_canon!r} verification mismatch "
                    f"(expected sha256 {registered_digest} at {registered_canon!r}, "
                    f"got {verified_digest} at {verified_canon!r})"
                )
            verified_entries.append(verified_canon)

        allowed: list[str] = []
        seen: set[str] = set()

        def add_path(p: str) -> None:
            if not p or not os.path.exists(p):
                return
            c = os.path.realpath(p)
            if os.path.basename(c) in AGENTS:
                return
            if c not in seen:
                seen.add(c)
                allowed.append(c)

        for canon in verified_entries:
            add_path(canon)
            # If this allowlisted executable is a #! script, permit its declared interpreter.
            interp = _read_shebang_interpreter(canon)
            if interp and os.path.isabs(interp):
                add_path(interp)
            # On macOS, /bin/sh spawns /bin/bash (or /bin/dash) as its shell variant.
            if MAC and (canon == "/bin/sh" or interp == "/bin/sh"):
                for sh_variant in ("/bin/sh", "/bin/bash", "/bin/dash"):
                    add_path(sh_variant)
            # On macOS, framework Python stubs posix_spawn Resources/Python.app/Contents/MacOS/Python.
            if MAC and "Python.framework" in canon:
                fw_py = os.path.join(os.path.dirname(canon), "..", "Resources", "Python.app", "Contents", "MacOS", "Python")
                add_path(fw_py)

        # On Linux, Landlock requires EXECUTE on the ELF PT_INTERP dynamic loader for allowed binaries.
        if not MAC:
            for p in list(allowed):
                ld = _read_elf_interp(p)
                if ld and os.path.isabs(ld):
                    add_path(ld)

        return allowed

    def sandbox_profile(self, *, allowed_execs: list[str] | None = None) -> str:
        """Return the macOS sandbox-exec profile built on tests/parity/isolation.py + positive exec allowlist."""
        q = lambda p: '"' + p.replace("\\", "\\\\").replace('"', '\\"') + '"'
        agents = "|".join(AGENTS)
        exec_paths = list(allowed_execs) if allowed_execs is not None else self._allowed_exec_paths()
        allow_lits = " ".join(f"(literal {q(p)})" for p in exec_paths)
        allow_clause = f"(allow process-exec* {allow_lits})\n" if allow_lits else ""
        return (
            isolation.profile(self.world)
            + "\n; Positive child-process executable allowlist (enforced for all descendants):\n"
            + "(deny process-exec*)\n"
            + f"(deny process-exec* (subpath {q(self.world)}))\n"
            + '(deny process-exec* (literal "/bin/ps"))\n'
            + allow_clause
            + "; Re-assert dangerous-tool and real-agent denials last (last-match wins in SBPL):\n"
            + '(deny process-exec* (literal "/bin/launchctl") (literal "/usr/bin/osascript") '
            + '(literal "/usr/bin/open") (literal "/usr/bin/security") (literal "/usr/bin/ssh") '
            + f'(literal "/usr/bin/sudo") (regex #"/({agents})(\\.[a-z]+)?$"))\n'
        )

    def launch(
        self,
        argv: list[str],
        *,
        extra_env: dict[str, str] | None = None,
        cwd: str | None = None,
        stdin: Any = subprocess.DEVNULL,
        stdout: Any = subprocess.PIPE,
        stderr: Any = subprocess.PIPE,
        text: bool = True,
    ) -> subprocess.Popen[Any]:
        """Verify home tree, allowlist (path + SHA-256), clean env, and launch under OS confinement."""
        if self._closed:
            raise Refused("cannot launch in a closed Place")
        check_home_tree(self.home, self.world)
        self.allowlist.check_argv(argv)
        env = self.build_env(extra_env)
        work_dir = cwd or self.home
        if not _is_within(work_dir, self.world):
            raise Refused(f"unsafe cwd {work_dir!r}: outside place {self.world!r}")
        # Preflight-revalidate every registered executable BEFORE platform confinement checks.
        allowed_execs = self._allowed_exec_paths()

        launch_argv = list(argv)
        preexec: Callable[[], None] | None = None

        if MAC:
            if not os.path.isfile("/usr/bin/sandbox-exec") or not os.access("/usr/bin/sandbox-exec", os.X_OK):
                raise Refused("macOS /usr/bin/sandbox-exec is unavailable; refusing unconfined launch")
            if _in_outer_macos_sandbox():
                raise Refused("cannot apply macOS sandbox-exec inside an existing Seatbelt sandbox")
            profile_path = os.path.join(self.world, f".profile-{len(self.children)}.sb")
            prof_bytes = self.sandbox_profile(allowed_execs=allowed_execs).encode("utf-8")
            pfd = os.open(profile_path, os.O_CREAT | os.O_TRUNC | os.O_WRONLY, 0o600)
            try:
                _write_all(pfd, prof_bytes)
            finally:
                os.close(pfd)
            launch_argv = ["/usr/bin/sandbox-exec", "-f", profile_path, "--", *argv]
        else:
            preexec = _build_linux_landlock_preexec(self.world, allowed_execs)

        pass_fds = (self._sentinel_fd,) if self._sentinel_fd is not None else ()
        spawn_epoch = int(time.time())
        proc = subprocess.Popen(
            launch_argv,
            cwd=work_dir,
            env=env,
            stdin=stdin,
            stdout=stdout,
            stderr=stderr,
            text=text,
            start_new_session=True,
            pass_fds=pass_fds,
            preexec_fn=preexec,
        )
        self.children.append(proc)
        self.pgids.add(proc.pid)
        self.tracker.add(proc.pid)
        table = isolation.processes()
        leader_birth = table[proc.pid][1] if proc.pid in table else None
        if leader_birth is not None:
            self.seen_births[proc.pid] = leader_birth
        self._pgid_records[proc.pid] = _PgidRecord(
            pgid=proc.pid,
            leader_birth=leader_birth,
            spawn_epoch=spawn_epoch,
        )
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

        # 2. Detached descendants carrying this place's unique PARITY_RUN=<secret> env marker.
        env_hits = _find_pids_by_env_marker(self.secret, skip=skip)
        for pid, (birth, cmd) in env_hits.items():
            prev = self.seen_births.get(pid)
            if prev is None or prev == birth:
                self.seen_births[pid] = birth
                live[pid] = (birth, cmd)

        # 3. Verified process-group members: validate PGID leader lifetime + spawn window + ownership.
        #    Never adopt an unrelated process after PGID reuse or outside this place's spawn window.
        for pgid in list(self.pgids):
            rec = self._pgid_records.get(pgid)
            if rec is None:
                rec = _PgidRecord(
                    pgid=pgid,
                    leader_birth=self.seen_births.get(pgid),
                    spawn_epoch=self._created_epoch,
                )
                self._pgid_records[pgid] = rec
            if rec.retired:
                continue

            leader_info = table.get(pgid)
            if leader_info is not None:
                if rec.leader_birth is not None and leader_info[2] != rec.leader_birth:
                    # Leader PID was reused with a new birth time -> PGID is no longer ours!
                    rec.retired = True
                    continue
                leader_verified_alive = rec.leader_birth is not None and leader_info[2] == rec.leader_birth
            else:
                leader_verified_alive = False

            group_has_verified_member = False
            for pid, (ppid, p_pgid, birth, cmd) in table.items():
                if pid in skip or p_pgid != pgid:
                    continue
                prev = self.seen_births.get(pid)
                if prev is not None:
                    if prev != birth:
                        continue  # PID reused with a different birth time
                    live[pid] = (birth, cmd)
                    group_has_verified_member = True
                    continue

                # Unseen process claiming our PGID: verify birth window AND active ownership proof.
                birth_epoch = _parse_lstart_epoch(birth)
                if birth_epoch is None or birth_epoch < rec.spawn_epoch - 1:
                    continue
                has_ownership = leader_verified_alive or (pid in env_hits) or (ppid in live)
                if not has_ownership:
                    continue
                self.seen_births[pid] = birth
                live[pid] = (birth, cmd)
                group_has_verified_member = True

            if not leader_verified_alive and not group_has_verified_member:
                rec.retired = True

        # 4. Transitive children of any already-verified live process.
        grew = True
        while grew:
            grew = False
            for pid, (ppid, _pgid, birth, cmd) in table.items():
                if ppid in live and pid not in live and pid not in skip:
                    prev = self.seen_births.get(pid)
                    if prev is not None and prev != birth:
                        continue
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

        for idx, (sig, wait) in enumerate(
            (
                (signal.SIGTERM, term_secs),
                (signal.SIGTERM, min(0.3, term_secs)),
                (signal.SIGKILL, kill_secs),
                (signal.SIGKILL, min(0.4, kill_secs)),
            )
        ):
            # Run lsof file scan on the initial pass; intermediate passes use fast ps/env/pgid lookup
            # (with a final lsof verification pass below once the loop finishes).
            live = self.discover_descendants(files=(idx == 0))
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
                time.sleep(0.02)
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
