#!/usr/bin/env python3
"""The command-layer tests (src/core/*_test.odin, package core) and the window's (src/*_test.odin,
package main) in parallel processes.

The tests share the global State, so each process runs one thread; the speed comes from running
several processes at once, each with its own TMPDIR (temp folders, the control socket's runtime
dir). One test binary is built per package (the core's links no sokol, Clay or CEF), then every
file's tests run as one chunk; chunks go to -j workers, the slowest first (build/unit-times.json,
from the last run). The timing tests
(TIMING below) run after the rest, one at a time, so the other chunks' load does not skew them.

The perf layer: a time budget (perf_expect, src/core/cpu_clock_test.odin) never fails this run unless
it is 10x over (an accidentally quadratic change); over the budget it is a warning in the summary
("perf: over budget"), so a busy machine cannot fail a gate. --perf-strict
(DECKHAND_PERF_STRICT=1, for a quiet machine) fails at the budget itself.

Fails if a test fails, or if the number of tests that ran is not the number of @(test) procs
found in src/*.odin and src/core/*.odin (a test that silently stopped running is a failure too).

Usage: tests/unit.py [-j N] [--timeout S] [--no-build | --build-only] [--shard I/N] [--only NAME,...] [--timing-only] [--perf-strict]
Logs: build/unit/<chunk>.log. Never runs a real pi or claude (the tests use stand-ins).
"""
import argparse
import atexit
import concurrent.futures as cf
import glob
import json
import math
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
LOGS = "build/unit"
TIMES = "build/unit-times.json"
# Per-process wall-clock limit (seconds; UNIT_TIMEOUT / --timeout): ~6-10x the slowest chunk
# (home_test, ~55-100 s on a loaded machine), well under CI's 20 min unit job limit.
DEFAULT_TIMEOUT = 600
KILL_GRACE = 2.0

_live_lock = threading.Lock()
_live_procs = set()
_shutting_down = False
_in_cleanup = False
_stop_signal = 0


class _Interrupted(BaseException):
    def __init__(self, signo):
        super().__init__(signo)
        self.signo = signo


def _ignore_stop_signals():
    for sig_name in ("SIGINT", "SIGTERM", "SIGHUP"):
        sig = getattr(signal, sig_name, None)
        if sig is not None:
            signal.signal(sig, signal.SIG_IGN)


def _handle_signal(signo, _frame):
    global _stop_signal
    if not _stop_signal:
        _stop_signal = signo
    if _in_cleanup:
        return
    raise _Interrupted(signo)
# Tests with time budgets (perf_expect: reported, gating only at 10x): run last, alone, so their
# numbers mean something (see docs/TESTING.md, "Timing tests")
TIMING = [
    "markdown_parse_1mb",
    "markdown_layout_pathological",
    "markdown_html_pathological",
    "memory_snapshot_warm_perf_5000_entries_and_virtualization",
    "reload_burst",
    "editor_perf_50k",
    "syntax_large_parse",
    "buffer_large_file",
]
# Slow tests that get a process of their own (their file's other tests run in another)
ALONE = ["layout_no_overlap_1", "layout_no_overlap_2", "layout_no_overlap_3", "layout_no_overlap_4"]
# The test packages: (source folder, test binary, chunk name prefix). src/core is the core
# (docs/plans/background-core.md §10.2, M2-B); before the move everything is in src.
PACKAGES = [("src", "build/deckhand-core-tests", ""), ("src/core", "build/deckhand-core-unit-tests", "core/")]
DEFINES = ["-define:ODIN_TEST_THREADS=1", "-define:DECKHAND_UPDATE_TEST=true"]


def packages():
    return [p for p in PACKAGES if os.path.isdir(os.path.join(ROOT, p[0]))]


def build_cmd(pkg, binary):
    return ["odin", "build", pkg, "-build-mode:test", "-out:" + binary] + DEFINES


def find_tests():
    """(chunk stem, test name, binary) for every @(test) proc in the packages' files, in file
    order. A chunk stem is the file's stem, "core/" before it for the core's."""
    out = []
    for pkg, binary, prefix in packages():
        out += find_tests_in(pkg, binary, prefix)
    return out


def find_tests_in(pkg, binary, prefix):
    out = []
    for f in sorted(glob.glob(os.path.join(ROOT, pkg, "*.odin"))):
        lines = open(f, encoding="utf-8").read().split("\n")
        # a file for other OSes only (#+build linux: src/core/proc_linux_test.odin) is not built here
        if lines[0].startswith("#+build") and ("darwin" if sys.platform == "darwin" else "linux") not in lines[0]:
            continue
        for i, line in enumerate(lines):
            if re.match(r"\s*@\(test\)", line):
                m = re.search(r"(\w+)\s*::\s*proc", line) or re.match(r"\s*(\w+)\s*::\s*proc", lines[i + 1])
                if not m:
                    sys.exit(f"unit.py: cannot read the test name after {f}:{i + 1}")
                out.append((prefix + os.path.basename(f)[:-5], m.group(1), binary))
    return out


def parse_timeout(raw):
    try:
        val = float(raw)
    except (TypeError, ValueError):
        return None
    return val if math.isfinite(val) and val > 0 else None


def capture_sample(pid, log):
    """On macOS, capture a 2 s stack sample before killing a timed-out test process."""
    if sys.platform != "darwin" or not shutil.which("sample"):
        return ""
    sample_log = os.path.splitext(log)[0] + ".sample.txt"
    try:
        subprocess.run(
            ["sample", str(pid), "2", "-file", sample_log],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=10,
        )
    except (OSError, subprocess.TimeoutExpired):
        return ""
    return sample_log if os.path.exists(sample_log) and os.path.getsize(sample_log) > 0 else ""


def kill_process_groups(procs, grace=KILL_GRACE):
    """SIGTERM every process group in procs, wait up to grace, then SIGKILL any survivors."""
    if not procs:
        return
    for p in procs:
        try:
            os.killpg(p.pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
    deadline = time.monotonic() + grace
    while True:
        alive = []
        for p in procs:
            if p.poll() is None:
                alive.append(p)
                continue
            try:
                os.killpg(p.pid, 0)
                alive.append(p)
            except (ProcessLookupError, PermissionError):
                pass
        if not alive:
            return
        rem = deadline - time.monotonic()
        if rem <= 0:
            break
        time.sleep(min(0.05, rem))
    for p in procs:
        try:
            os.killpg(p.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
    for p in procs:
        try:
            p.wait(timeout=5)
        except subprocess.TimeoutExpired:
            pass


def kill_process_group(p, grace=KILL_GRACE):
    kill_process_groups([p], grace=grace)


def pid_alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def safe_getsid(pid):
    try:
        return os.getsid(pid)
    except OSError:
        return -1


def safe_getpgid(pid):
    try:
        return os.getpgid(pid)
    except OSError:
        return -1


def cmd_for_pid(pid):
    if sys.platform != "darwin" and os.path.isdir("/proc"):
        try:
            with open(f"/proc/{pid}/cmdline", "rb") as fh:
                cmd = fh.read().replace(b"\x00", b" ").decode("utf-8", "replace").strip()
            if cmd:
                return cmd
        except OSError:
            pass
    try:
        p = subprocess.run(["ps", "-o", "command=", "-p", str(pid)], capture_output=True, text=True, timeout=5)
        cmd = p.stdout.strip()
        if cmd:
            return cmd
    except (OSError, subprocess.TimeoutExpired):
        pass
    return "?"


def find_chunk_leaks(leader_pid, token):
    """Returns [(pid, cmd)] for surviving children of a finished chunk.

    Catches (a) processes still in leader_pid's process group or session (plain spawns and
    POSIX_SPAWN_SETPGROUP; skipped if leader_pid was already reused after wait()), and
    (b) processes in a new session (forkpty / POSIX_SPAWN_SETSID) carrying DECKHAND_UNIT_CHUNK=<token>.
    """
    me = os.getpid()
    marker = f"DECKHAND_UNIT_CHUNK={token}"
    marker_pat = re.compile(r"(?:^|\s)" + re.escape(marker) + r"(?:\s|$)")
    leader_reused = pid_alive(leader_pid)
    matched = []
    seen = set()
    if sys.platform == "darwin":
        try:
            p = subprocess.run(
                ["ps", "-E", "-ww", "-eo", "pid=,pgid=,command="],
                capture_output=True, text=True, timeout=5,
            )
        except (OSError, subprocess.TimeoutExpired):
            return []
        for ln in p.stdout.splitlines():
            parts = ln.strip().split(None, 2)
            if len(parts) < 2 or not parts[0].isdigit() or not parts[1].isdigit():
                continue
            pid, pgid = int(parts[0]), int(parts[1])
            if pid == me or pid == leader_pid or pid in seen:
                continue
            rest = parts[2] if len(parts) > 2 else ""
            hit = bool(marker_pat.search(rest))
            if not hit and not leader_reused:
                hit = (pgid == leader_pid) or (safe_getsid(pid) == leader_pid)
            if hit:
                seen.add(pid)
                matched.append((pid, cmd_for_pid(pid)))
    elif os.path.isdir("/proc"):
        marker_b = marker.encode("utf-8")
        for ent in os.listdir("/proc"):
            if not ent.isdigit():
                continue
            pid = int(ent)
            if pid == me or pid == leader_pid or pid in seen:
                continue
            hit = False
            try:
                with open(f"/proc/{pid}/environ", "rb") as fh:
                    if marker_b in fh.read().split(b"\x00"):
                        hit = True
            except OSError:
                pass
            if not hit and not leader_reused:
                hit = (safe_getpgid(pid) == leader_pid) or (safe_getsid(pid) == leader_pid)
            if hit:
                seen.add(pid)
                matched.append((pid, cmd_for_pid(pid)))
    return matched


def kill_pids(pids, grace=KILL_GRACE):
    """SIGTERM matched pids only (never a whole group id), wait up to grace, then SIGKILL survivors."""
    if not pids:
        return
    for pid in pids:
        try:
            os.kill(pid, signal.SIGTERM)
        except (ProcessLookupError, PermissionError):
            pass
    deadline = time.monotonic() + grace
    while True:
        alive = [pid for pid in pids if pid_alive(pid)]
        if not alive:
            return
        rem = deadline - time.monotonic()
        if rem <= 0:
            break
        time.sleep(min(0.05, rem))
    for pid in pids:
        try:
            os.kill(pid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            pass
    wait_end = time.monotonic() + 0.5
    while any(pid_alive(pid) for pid in pids) and time.monotonic() < wait_end:
        time.sleep(0.02)


def reap_chunk_leaks(name, leader_pid, token, wait_grace=0.0, kill_grace=KILL_GRACE, max_passes=3):
    """Scan-then-kill leaked children (up to max_passes) and return a summary of all leaked pids."""
    left = find_chunk_leaks(leader_pid, token)
    if left and wait_grace > 0:
        deadline = time.monotonic() + wait_grace
        while left and time.monotonic() < deadline:
            time.sleep(0.05)
            left = find_chunk_leaks(leader_pid, token)
    if not left:
        return ""
    reported = {}
    for _ in range(max_passes):
        new_items = [(pid, cmd) for pid, cmd in left if pid not in reported]
        for pid, cmd in new_items:
            reported[pid] = cmd
        if new_items:
            desc = ", ".join(f"{pid} ({cmd})" for pid, cmd in new_items)
            print(f"unit: LEAK: {name}: {desc}", flush=True)
        kill_pids([pid for pid, _ in left], grace=kill_grace)
        left = find_chunk_leaks(leader_pid, token)
        if not left:
            break
    return ", ".join(f"{pid} ({cmd})" for pid, cmd in reported.items())


def cleanup_live_procs(grace=KILL_GRACE):
    """Idempotently terminate and reap every live child process group and any detached children."""
    global _shutting_down, _in_cleanup
    prev = _in_cleanup
    _in_cleanup = True
    try:
        while True:
            with _live_lock:
                _shutting_down = True
                procs = list(_live_procs)
            if not procs:
                return
            kill_process_groups(procs, grace=grace)
            for p in procs:
                tok = getattr(p, "_dh_token", "")
                if tok:
                    reap_chunk_leaks(getattr(p, "_dh_chunk", str(p.pid)), p.pid, tok, kill_grace=grace)
            with _live_lock:
                for p in procs:
                    _live_procs.discard(p)
    finally:
        _in_cleanup = prev


def log_mentions_test(text, test_names):
    """True when the log mentions at least one test name from the chunk."""
    return any(re.search(r"(?<![A-Za-z0-9_])" + re.escape(t) + r"(?![A-Za-z0-9_])", text) for t in test_names)


def run_chunk(name, tests, tmp_root, index, binary, timeout=DEFAULT_TIMEOUT):
    """Runs tests (names) in one process; returns (name, ok, ran, secs, log, timed_out, sample_log, leaked)."""
    # a short folder: the control socket's path in it must fit in sun_path (104 bytes)
    tmp = os.path.join(tmp_root, "c%d" % index)
    os.makedirs(tmp)
    token = f"{os.path.basename(tmp_root)}-c{index}"
    env = dict(os.environ, TMPDIR=tmp + "/", DECKHAND_UNIT_CHUNK=token)
    log = os.path.join(LOGS, name.replace("/", "-") + ".log")
    t0 = time.monotonic()
    timed_out = False
    sample_log = ""
    leaked = ""
    rc = -1
    p = None
    with open(log, "w") as fh:
        with _live_lock:
            if _shutting_down:
                return name, False, 0, 0.0, log, False, "", ""
            p = subprocess.Popen(
                [os.path.join(ROOT, binary), "-tests:" + ",".join(tests)],
                cwd=ROOT, env=env, stdout=fh, stderr=subprocess.STDOUT,
                start_new_session=True,
            )
            p._dh_token = token
            p._dh_chunk = name
            try:
                _live_procs.add(p)
            except BaseException:
                kill_process_group(p)
                raise
        try:
            rc = p.wait(timeout=timeout)
            secs = time.monotonic() - t0
            if not _shutting_down:
                leaked = reap_chunk_leaks(name, p.pid, token, wait_grace=0.2)
        except subprocess.TimeoutExpired:
            secs = time.monotonic() - t0
            if _shutting_down:
                return name, False, 0, secs, log, False, "", ""
            timed_out = True
            sample_log = capture_sample(p.pid, log)
            kill_process_group(p)
            leaked = reap_chunk_leaks(name, p.pid, token)
            print(f"unit: TIMEOUT: {name} after {secs:.1f} s (limit {timeout:g} s) log: {log}", flush=True)
        finally:
            if p is not None and p.poll() is not None:
                with _live_lock:
                    _live_procs.discard(p)
    if _shutting_down:
        return name, False, 0, secs, log, False, "", ""
    with open(log, errors="replace") as fh:
        text = fh.read()
    m = re.search(r"Finished (\d+) tests? in", text)
    ran = int(m.group(1)) if m else 0
    ok = (not timed_out) and (not leaked) and rc == 0 and ran == len(tests)
    if ok:
        shutil.rmtree(tmp, ignore_errors=True)
    return name, ok, ran, secs, log, timed_out, sample_log, leaked


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("-j", type=int, default=int(os.environ.get("UNIT_JOBS", "0")) or None,
                    help="parallel processes (default: half the CPUs, at most 6; UNIT_JOBS)")
    ap.add_argument("--timeout", default=os.environ.get("UNIT_TIMEOUT", str(DEFAULT_TIMEOUT)),
                    help=f"per-process wall-clock limit in seconds (default: {DEFAULT_TIMEOUT}; UNIT_TIMEOUT)")
    build = ap.add_mutually_exclusive_group()
    build.add_argument("--no-build", action="store_true", help="use the existing test binaries")
    build.add_argument("--build-only", action="store_true", help="compile only (vendor archives already prepared by build.sh)")
    ap.add_argument("--shard", default="1/1", help="run shard I of N of the test chunks (timing tests on shard 1)")
    ap.add_argument("--only", help="comma-separated test names (still one process per file)")
    ap.add_argument("--timing-only", action="store_true", help="only the timing group (TIMING): the perf layer")
    ap.add_argument("--perf-strict", action="store_true",
                    help="a time budget over its limit fails the run (DECKHAND_PERF_STRICT=1; a quiet machine only)")
    a = ap.parse_args()
    timeout = parse_timeout(a.timeout)
    if timeout is None:
        ap.error(f"--timeout / UNIT_TIMEOUT must be a positive number of seconds (got {a.timeout!r})")
    try:
        shard, shards = map(int, a.shard.split("/"))
        if not 1 <= shard <= shards:
            raise ValueError
    except ValueError:
        ap.error("--shard requires I/N with 1 <= I <= N")
    if a.perf_strict:
        os.environ["DECKHAND_PERF_STRICT"] = "1"
    os.chdir(ROOT)
    jobs = a.j or max(2, min(6, (os.cpu_count() or 4) // 2))

    t_start = time.monotonic()
    if not a.no_build:
        b0 = time.monotonic()
        # one package at a time (odin uses several cores already)
        built = []
        if not a.build_only:  # build.sh has already built these in --build-only mode
            for lib in ("zstd", "sqlite", "lua"):
                script = f"scripts/build-{lib}.sh"
                if subprocess.run([os.path.join(ROOT, script)]).returncode != 0:
                    sys.exit(f"unit.py: {script} failed")
            mod_host_tmp = "build/.deckhand-mod-host.new"
            mod_host_cmd = ["odin", "build", "tools/deckhand-mod-host", "-out:" + mod_host_tmp, "-o:speed"]
            if sys.platform == "darwin":
                mod_host_cmd.append("-minimum-os-version:14.0")
            if subprocess.run(mod_host_cmd).returncode != 0:
                sys.exit("unit.py: the test build failed: build/deckhand-mod-host")
            os.replace(mod_host_tmp, "build/deckhand-mod-host")
            built.append("build/deckhand-mod-host")
        for pkg, binary, _ in packages():
            if subprocess.run(build_cmd(pkg, binary)).returncode != 0:
                sys.exit(f"unit.py: the test build failed: {binary}")
            built.append(binary)
        print(f"unit: built {', '.join(built)} in {time.monotonic() - b0:.1f} s")
    if a.build_only:
        return

    tests = find_tests()
    names = {n for _, n, _ in tests}
    bin_of = {n: b for _, n, b in tests}
    for n in TIMING + ALONE:
        if n not in names:
            sys.exit(f"unit.py: {n} is listed in TIMING or ALONE but is not a test in src/ (renamed? update the list)")
    if a.timing_only:
        a.only = ",".join(TIMING)
    if a.only:
        want = set(a.only.split(","))
        unknown = want - names
        if unknown:
            sys.exit(f"unit.py: no such test: {', '.join(sorted(unknown))}")
        tests = [t for t in tests if t[1] in want]


    chunks = {}
    for stem, n, _ in tests:
        if n in ALONE:
            chunks[n] = [n]
        elif n not in TIMING:
            chunks.setdefault(stem, []).append(n)
    timing = [n for _, n, _ in tests if n in TIMING]
    if sum(map(len, chunks.values())) + len(timing) != len(tests):
        sys.exit("unit: FAILED: not every discovered test was scheduled")
    if shard != 1:
        timing = []
    if shards > 1:
        # All workers must agree on shard membership: don't use their local timing history.
        bins = [[] for _ in range(shards)]
        weights = [0] * shards
        for name in sorted(chunks, key=lambda c: (-len(chunks[c]), c)):
            i = min(range(shards), key=weights.__getitem__)
            bins[i].append(name)
            weights[i] += len(chunks[name])
        chunks = {name: chunks[name] for name in bins[shard - 1]}
    expected = sum(map(len, chunks.values())) + len(timing)
    try:
        last = json.load(open(TIMES))
    except (OSError, ValueError):
        last = {}
    order = sorted(chunks, key=lambda c: -last.get(c, len(chunks[c]) * 0.2))

    atexit.register(cleanup_live_procs)
    for sig_name in ("SIGINT", "SIGTERM", "SIGHUP"):
        sig = getattr(signal, sig_name, None)
        if sig is not None:
            signal.signal(sig, _handle_signal)

    shutil.rmtree(LOGS, ignore_errors=True)
    os.makedirs(LOGS)
    # /tmp, not $TMPDIR (/var/folders/...): tests nest folders in TMPDIR and put a socket there
    tmp_root = tempfile.mkdtemp(prefix="dku-", dir="/tmp")
    chunk_tests = dict(chunks)
    results = []
    p0 = time.monotonic()
    ex = cf.ThreadPoolExecutor(jobs)
    try:
        futs = [ex.submit(run_chunk, c, chunks[c], tmp_root, i, bin_of[chunks[c][0]], timeout) for i, c in enumerate(order)]
        for f in cf.as_completed(futs):
            results.append(f.result())
        par_secs = time.monotonic() - p0
        t0 = time.monotonic()
        # the timing tests, one process per package they are in, one after the other
        for k, binary in enumerate(sorted({bin_of[n] for n in timing})):
            group = [n for n in timing if bin_of[n] == binary]
            name = "timing" if k == 0 else "timing-%d" % k
            chunk_tests[name] = group
            results.append(run_chunk(name, group, tmp_root, len(order) + k, binary, timeout))
        timing_secs = time.monotonic() - t0
    except _Interrupted as exc:
        _ignore_stop_signals()
        cleanup_live_procs()
        ex.shutdown(wait=False, cancel_futures=True)
        signo = _stop_signal or exc.signo
        print(f"unit: interrupted by signal {signo}; stopped child test processes", file=sys.stderr, flush=True)
        sys.exit(128 + signo)
    except BaseException:
        cleanup_live_procs()
        ex.shutdown(wait=False, cancel_futures=True)
        raise
    else:
        ex.shutdown(wait=True)
    finally:
        cleanup_live_procs()

    if not any(not r[1] for r in results):
        shutil.rmtree(tmp_root, ignore_errors=True)
    ran = sum(r[2] for r in results)
    failed = [r for r in results if not r[1]]
    times = dict(last)
    for name, ok, _, secs, _, timed_out, _, _ in results:
        if not timed_out:
            times[name] = round(secs, 2)
    try:
        with open(TIMES, "w") as fh:
            json.dump(times, fh, indent=0, sort_keys=True)
    except OSError:
        pass
    for name, ok, n, secs, log, timed_out, sample_log, leaked in failed:
        names_ = chunk_tests.get(name, timing)
        with open(log, errors="replace") as fh:
            text = fh.read()
        lines = text.splitlines()
        if timed_out:
            print(f"\nunit: TIMEOUT: {name} after {secs:.1f} s (limit {timeout:g} s) log: {log}")
            if leaked:
                print(f"unit: LEAK: {name}: {leaked}")
            if sample_log:
                print(f"sample: {sample_log}")
            print("\n".join(lines[-40:]) if lines else "(log is empty)")
            if not log_mentions_test(text, names_):
                print("note: log does not identify which test hung; rerun tests individually with --only NAME")
            print(f"tests ({len(names_)}): {', '.join(names_)}")
        elif leaked:
            print(f"\nunit: LEAK: {name}: {leaked} log: {log}")
            bad = [ln for ln in lines if "[ERROR]" in ln or "[FATAL]" in ln or "failed" in ln.lower()]
            if bad or n != len(names_):
                print(f"--- {name}: FAILED ({n}/{len(names_)} tests ran)")
                print("\n".join((bad or lines)[-40:]))
        else:
            print(f"\n--- {name}: FAILED ({n}/{len(names_)} tests ran) log: {log}")
            bad = [ln for ln in lines if "[ERROR]" in ln or "[FATAL]" in ln or "failed" in ln.lower()]
            print("\n".join((bad or lines)[-40:]))
        if "unit-test spawn guard" in text:
            print(
                f"note: unit-test spawn guard names the spawning function, not the test; "
                f"rerun one at a time: for t in {' '.join(names_)}; do python3 tests/unit.py --no-build --only \"$t\" || break; done"
            )
        print(f"rerun: {bin_of.get(names_[0], '?') if names_ else '?'} -tests:{','.join(names_)}   (or tests/unit.py --only NAME)")
    over = []
    for _, _, _, _, log, _, _, _ in results:
        with open(log, errors="replace") as fh:
            over += [ln.strip() for ln in fh if ln.startswith("PERF OVER BUDGET")]
    if over:
        print(f"unit: perf: {len(over)} over budget (a warning, not a failure: busy machine? "
              f"load {os.getloadavg()[0]:.1f}; rerun with --only NAME --perf-strict on a quiet one):")
        for ln in over:
            print("  " + ln)
            if os.environ.get("GITHUB_ACTIONS") == "true":
                print("::warning::" + ln)
    slow = sorted(results, key=lambda r: -r[3])[:5]
    print("unit: slowest chunks: " + ", ".join(f"{r[0]} {r[3]:.1f}s" for r in slow))
    print(f"unit: {ran}/{expected} tests ran in {len(results)} processes, {jobs} at a time: "
          f"{par_secs:.1f} s, then the timing tests {timing_secs:.1f} s; {time.monotonic() - t_start:.1f} s in all")
    if failed:
        labels = [
            f"{r[0]} (TIMEOUT)" if r[5] else (f"{r[0]} (LEAK)" if r[7] else r[0])
            for r in failed
        ]
        sys.exit(f"unit: FAILED: {', '.join(labels)}")
    if ran != expected:
        sys.exit(f"unit: FAILED: {ran} tests ran, {expected} expected")
    print("unit: all passed")


if __name__ == "__main__":
    main()
