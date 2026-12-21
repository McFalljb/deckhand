#!/usr/bin/env python3
"""The command-layer tests (src/core/*_test.odin, package core) and the window's (src/*_test.odin,
package main) in parallel processes.

The tests share the global State, so each process runs one thread; the speed comes from running
several processes at once, each with its own TMPDIR (temp folders, the control socket's runtime
dir). One test binary is built per package (the core's links no sokol, Clay or CEF), then every
file's tests run as one chunk (an ALONE test in its own, a SPLIT file's over several, a PER_TEST
file's each in its own); chunks go to
-j workers, the slowest first (build/unit-times.json, from the last run; --shard I/N balances by
measured CI seconds, tests/unit-weights.json). The timing tests
(TIMING below) run after the rest, one at a time, so the other chunks' load does not skew them.

The perf layer: a time budget (perf_expect, src/core/cpu_clock_test.odin) never fails this run unless
it is 10x over (an accidentally quadratic change); over the budget it is a warning in the summary
("perf: over budget"), so a busy machine cannot fail a gate. --perf-strict
(DECKHAND_PERF_STRICT=1, for a quiet machine) fails at the budget itself.

Fails if a test fails, or if the number of tests that ran is not the number of @(test) procs
found in src/*.odin and src/core/*.odin (a test that silently stopped running is a failure too).

Usage: tests/unit.py [-j N] [--timeout S] [--no-build | --build-only] [--package PKG] [--shard I/N] [--only NAME,...] [--file STEM,...] [--timing-only] [--timing-after FILE [--timing-after-pid PID]] [--perf-strict]
       tests/unit.py --merge-weights OUT TIMES...   (chunk seconds from CI's unit-times-* artifacts)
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
import resource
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
# On macOS, run a token-only batch ps -E sweep at most once per SWEEP_INTERVAL_S while parallel
# chunks are running (plus once at phase end) to catch short-lived setsid/setpgrp orphans promptly
# without paying ps -E on every chunk exit.
SWEEP_INTERVAL_S = 2.0
# --timing-after: the longest wait for build.sh's other test jobs (they take ~1 min)
TIMING_AFTER_TIMEOUT = 900.0

_live_lock = threading.Lock()
_live_procs = set()
_finished_chunks = []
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
    "markdown_pathological",
    "markdown_layout_pathological",
    "markdown_html_pathological",
    "memory_snapshot_warm_perf_5000_entries_and_virtualization",
    "tool_calls_perf_and_row_size_10000",
    "reload_burst",
    "editor_perf_50k",
    "syntax_large_parse",
    "buffer_large_file",
    "w06_perf_budget_measurement",
    "viewport_projection",
]
# Slow tests that get a process of their own (their file's other tests run in another): the slowest
# chunk bounds the parallel phase
ALONE = [
    "markdown_preview_audit", "state_wire_decode_is_bounded",
    "job_form_in_place_sequences_clean_1", "job_form_in_place_sequences_clean_2", "job_form_in_place_sequences_clean_3", "job_form_in_place_sequences_clean_4", "job_form_in_place_sequences_clean_5", "job_form_in_place_sequences_clean_6", "job_form_in_place_sequences_clean_7", "job_form_in_place_sequences_clean_8",
    "job_form_in_place_sequences_dirty_1", "job_form_in_place_sequences_dirty_2", "job_form_in_place_sequences_dirty_3", "job_form_in_place_sequences_dirty_4", "job_form_in_place_sequences_dirty_5", "job_form_in_place_sequences_dirty_6", "job_form_in_place_sequences_dirty_7", "job_form_in_place_sequences_dirty_8",
]
# Slow files whose tests run in N processes instead of one (chunks "<stem>.1" to "<stem>.N"), for the
# same reason. Their tests must not depend on one another's order or leftovers: each passes run alone
# (-tests:NAME). The tests are dealt out by TEST_COSTS, the costliest first, each to the part with
# the least so far (deterministic: every shard agrees), and run in file order within a part.
SPLIT = {
    "core/changes_test": 2,
    "core/holder_client_test": 2,
    "term_view_stream_test": 2,
}
# Files whose every test runs in a process of its own, however many there are: the transcript
# scripts (docs/TESTING.md, "Transcripts"), so one that panics does not hide the others; an area's
# file (core/transcript_AREA_test) is one of them too.
PER_TEST = ["core/transcript_test"]
PER_TEST_AREA = re.compile(r"(^|/)transcript_\w+_test$")
# Seconds per test run alone on a quiet machine (process start included), for the SPLIT files' tests
# of ~0.8 s or more; the others count TEST_COST_DEFAULT. Only their ratios within a file matter.
TEST_COSTS = {
    "changes_stage_unstage_discard": 1.7, "changes_commit_timeout_stops_the_group": 1.3,
    "changes_commit_runs_hooks": 1.2,
    "holder_socket_liveness_and_backlog": 1.6, "holder_shell_busy_check": 1.1,
    "stream_history_after_ready": 2.2, "stream_scrollback_limit": 1.3,
}
TEST_COST_DEFAULT = 0.3
# Measured seconds per chunk (a process: a file, an ALONE test, a SPLIT part "<stem>.N", a PER_TEST
# test; "timing", "core/timing": each package's timing group) on CI's macOS unit jobs (UNIT_JOBS of
# them at once). --shard balances by them (LPT: every shard computes the same bins from the same
# checked-in file and fixed SHARD_TIMING_JOBS, never local -j), and each run starts the slowest
# first. Refresh WEIGHTS_FILE from CI's unit-times-* artifacts with --merge-weights when tests got
# much faster or slower. A chunk never measured counts UNMEASURED_PROCESS + UNMEASURED_TEST a test.
WEIGHTS_FILE = "tests/unit-weights.json"
UNMEASURED_PROCESS, UNMEASURED_TEST = 0.15, 0.025
# the timing group's seconds when not measured; it runs alone after the parallel phase of shard 1,
# weighted by SHARD_TIMING_JOBS (CI's UNIT_JOBS) so --shard membership never depends on local -j
TIMING_SECS = 5.0
SHARD_TIMING_JOBS = 5
WEIGHTS = {}  # chunk name -> seconds (load_weights)
# The test packages: (source folder, test binary, chunk name prefix). src/core is the core
# (docs/plans/background-core.md §10.2, M2-B); before the move everything is in src.
PACKAGES = [("src", "build/deckhand-core-tests", ""), ("src/core", "build/deckhand-core-unit-tests", "core/")]
DEFINES = ["-define:ODIN_TEST_THREADS=1", "-define:DECKHAND_UPDATE_TEST=true"]
# Odin's undocumented -internal-module-per-file: one LLVM module per source file instead of one per
# package, so LLVM runs on every core inside the big packages (a test binary in ~7-10 s, not 23-42 s).
# Test and debug builds only (build.sh's ODIN_MODULE_PER_FILE, the same flag); verified on Odin
# dev-2026-09 (2757 tests pass on it): check it again whenever ODIN_VERSION is bumped.
ODIN_MODULE_PER_FILE = ["-internal-module-per-file"]


def packages():
    return [p for p in PACKAGES if os.path.isdir(os.path.join(ROOT, p[0]))]


def build_cmd(pkg, binary):
    return ["odin", "build", pkg, "-build-mode:test", "-out:" + binary] + DEFINES + ODIN_MODULE_PER_FILE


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


def load_weights(path=None):
    """WEIGHTS_FILE's chunk seconds (none when it is missing)."""
    try:
        with open(path or os.path.join(ROOT, WEIGHTS_FILE)) as fh:
            data = json.load(fh)
    except FileNotFoundError:
        return {}
    return {str(k): float(v) for k, v in data.items() if isinstance(v, (int, float)) and v >= 0}


def chunk_weight(name, test_names):
    if name in WEIGHTS:
        return WEIGHTS[name]
    stem, _, part = name.rpartition(".")
    if stem in SPLIT and part.isdigit() and stem in WEIGHTS and name in _split_share:
        return WEIGHTS[stem] * _split_share[name]
    return UNMEASURED_PROCESS + len(test_names) * UNMEASURED_TEST


def timing_chunk_name(binary):
    """Per-package timing chunk name ("timing" for src, "core/timing" for src/core), so
    per-package CI runs never collide in unit-times.json."""
    for _, b, prefix in PACKAGES:
        if b == binary:
            return f"{prefix}timing"
    return "timing"


def timing_group_weight(jobs=SHARD_TIMING_JOBS, keys=None):
    """The timing group as serial chunk seconds: it runs alone, so its wall time counts `jobs` times."""
    if keys is None:
        valid = {f"{p}timing" for _, _, p in PACKAGES}
        secs = sum(v for k, v in WEIGHTS.items() if k in valid)
    else:
        secs = sum(WEIGHTS.get(k, 0.0) for k in keys)
    return (secs or TIMING_SECS) * jobs


def merge_weights(out, inputs, known=None):
    """out (else WEIGHTS_FILE) with every chunk in the unit-times.json files `inputs` (the newest
    measurement wins), without chunks no longer in `known` (when given); written to out."""
    base = out if os.path.exists(out) else os.path.join(ROOT, WEIGHTS_FILE)
    try:
        with open(base) as fh:
            merged = json.load(fh)
    except FileNotFoundError:
        merged = {}
    for path in inputs:
        with open(path) as fh:
            merged.update({k: round(float(v), 1) for k, v in json.load(fh).items()})
    if known is not None:
        timing_keys = {f"{p}timing" for _, _, p in PACKAGES}
        merged = {k: v for k, v in merged.items() if k in known or k in timing_keys}
    tmp = out + ".tmp"
    with open(tmp, "w") as fh:
        json.dump(merged, fh, indent=0, sort_keys=True)
        fh.write("\n")
    os.replace(tmp, out)
    return merged


_split_share = {}  # SPLIT part -> its share of its file's TEST_COSTS (make_chunks)
# chunk -> its package's test binary (make_chunks): by file, not by test name, which two packages
# may share (enum_wire_names_pinned is in src and src/core)
_chunk_bin = {}


def wait_for_file(path, watch):
    """--timing-after: waits for path; stops (exit 1) once process `watch` is gone (build.sh killed:
    nothing will write it; --timing-after-pid, since a job subshell between them outlives it), and gives up after TIMING_AFTER_TIMEOUT s (then the
    timing tests run anyway, beside whatever still runs)."""
    if os.path.exists(path):
        return
    print(f"unit: the timing tests wait for {path} (build.sh's other test jobs; at most {TIMING_AFTER_TIMEOUT:g} s)",
          flush=True)
    end = time.monotonic() + TIMING_AFTER_TIMEOUT
    while not os.path.exists(path):
        if not pid_alive(watch):
            sys.exit(f"unit: FAILED: stopped waiting for {path}: the process that started tests/unit.py is gone")
        if time.monotonic() >= end:
            print(f"unit: gave up waiting for {path} after {TIMING_AFTER_TIMEOUT:g} s; the timing tests run now", flush=True)
            return
        time.sleep(0.1)


def make_chunks(tests):
    """{chunk name: [test names]} for (stem, name, binary) tests, the TIMING ones left out: one chunk
    per file, an ALONE test or a PER_TEST file's in its own, a SPLIT file's tests dealt out over its
    parts."""
    chunks = {}
    for stem, n, binary in tests:
        if n in ALONE or stem in PER_TEST or PER_TEST_AREA.search(stem):
            chunks[n] = [n]
            _chunk_bin[n] = binary
        elif n not in TIMING:
            chunks.setdefault(stem, []).append(n)
            _chunk_bin[stem] = binary
    for stem, parts in SPLIT.items():
        names = chunks.pop(stem, None)
        if names:
            k = min(parts, len(names))
            cost = lambda n: TEST_COSTS.get(n, TEST_COST_DEFAULT)
            bins, sums = [[] for _ in range(k)], [0.0] * k
            for i in sorted(range(len(names)), key=lambda i: (-cost(names[i]), i)):
                b = min(range(k), key=lambda b: (sums[b], b))
                bins[b].append(i)
                sums[b] += cost(names[i])
            for b in range(k):
                chunks[f"{stem}.{b + 1}"] = [names[i] for i in sorted(bins[b])]
                _chunk_bin[f"{stem}.{b + 1}"] = _chunk_bin[stem]
                _split_share[f"{stem}.{b + 1}"] = sums[b] / sum(sums)
    return chunks


def assign_shards(chunks, shards, timing_weight=0.0):
    """Deterministically LPT-assign chunks to `shards` bins by static weight.
    All workers must agree on shard membership: never consults local build/unit-times.json.
    `timing_weight` accounts for sequential TIMING tests that run on shard 1."""
    bins = [[] for _ in range(shards)]
    weights = [0.0] * shards
    if timing_weight > 0.0:
        weights[0] = timing_weight
    for name in sorted(chunks, key=lambda c: (-chunk_weight(c, chunks[c]), -len(chunks[c]), c)):
        i = min(range(shards), key=lambda idx: (weights[idx], len(bins[idx]), idx))
        bins[i].append(name)
        weights[i] += chunk_weight(name, chunks[name])
    return bins


def pgroup_alive(pgid):
    """Fast non-blocking check for any surviving process in process group `pgid`."""
    try:
        os.killpg(pgid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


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


_CHUNK_ENV_RE = re.compile(r"(?:^|\s)DECKHAND_UNIT_CHUNK=(\S+)(?:\s|$)")


def find_all_chunk_leaks(chunks_meta, pgid_sid_meta=None):
    """Returns {chunk_name: [(pid, cmd)]} for surviving children of any chunk in chunks_meta.

    chunks_meta is an iterable of (name, leader_pid, token) matched strictly by
    DECKHAND_UNIT_CHUNK=<token> (safe across long runs with zero PID-reuse risk).
    pgid_sid_meta is an optional subset of freshly finished chunks (or a single chunk on immediate
    exit/timeout) that are also matched by pgid/sid while leader_pid is dead and not yet reused
    (needed on macOS where SIP strips ps -E env vars from /bin/* children launched with setpgrp).
    """
    chunks_list = list(chunks_meta)
    pgid_list = list(pgid_sid_meta) if pgid_sid_meta else []
    if not chunks_list and not pgid_list:
        return {}
    me = os.getpid()
    token_to_name = {token: name for name, _, token in chunks_list if token}
    for name, _, token in pgid_list:
        if token and token not in token_to_name:
            token_to_name[token] = name
    unreused_leaders = {
        leader_pid: name
        for name, leader_pid, _ in pgid_list
        if leader_pid > 0 and not pid_alive(leader_pid)
    }
    if not token_to_name and not unreused_leaders:
        return {}
    matched = {}
    seen = set()
    if sys.platform == "darwin":
        try:
            p = subprocess.run(
                ["ps", "-E", "-ww", "-U", str(os.getuid()), "-o", "pid=,pgid=,command="],
                capture_output=True, text=True, timeout=5,
            )
        except (OSError, subprocess.TimeoutExpired):
            return {}
        for ln in p.stdout.splitlines():
            parts = ln.strip().split(None, 2)
            if len(parts) < 2 or not parts[0].isdigit() or not parts[1].isdigit():
                continue
            pid, pgid = int(parts[0]), int(parts[1])
            if pid == me or pid in seen:
                continue
            rest = parts[2] if len(parts) > 2 else ""
            hit_name = None
            if token_to_name and "DECKHAND_UNIT_CHUNK=" in rest:
                for m in _CHUNK_ENV_RE.finditer(rest):
                    hit_name = token_to_name.get(m.group(1))
                    if hit_name is not None:
                        break
            if hit_name is None and unreused_leaders:
                hit_name = unreused_leaders.get(pgid)
                if hit_name is None:
                    hit_name = unreused_leaders.get(safe_getsid(pid))
            if hit_name is not None:
                seen.add(pid)
                matched.setdefault(hit_name, []).append((pid, cmd_for_pid(pid)))
    elif os.path.isdir("/proc"):
        prefix = b"DECKHAND_UNIT_CHUNK="
        token_to_name_b = {token.encode("utf-8"): name for token, name in token_to_name.items()}
        for ent in os.listdir("/proc"):
            if not ent.isdigit():
                continue
            pid = int(ent)
            if pid == me or pid in seen:
                continue
            hit_name = None
            if token_to_name_b:
                try:
                    with open(f"/proc/{pid}/environ", "rb") as fh:
                        for item in fh.read().split(b"\x00"):
                            if item.startswith(prefix):
                                hit_name = token_to_name_b.get(item[len(prefix):])
                                if hit_name is not None:
                                    break
                except OSError:
                    pass
            if hit_name is None and unreused_leaders:
                hit_name = unreused_leaders.get(safe_getpgid(pid))
                if hit_name is None:
                    hit_name = unreused_leaders.get(safe_getsid(pid))
            if hit_name is not None:
                seen.add(pid)
                matched.setdefault(hit_name, []).append((pid, cmd_for_pid(pid)))
    return matched


def find_chunk_leaks(leader_pid, token):
    """Returns [(pid, cmd)] for surviving children of one finished chunk (immediate scan)."""
    one = [("_", leader_pid, token)]
    return find_all_chunk_leaks(one, pgid_sid_meta=one).get("_", [])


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


def sweep_chunk_leaks(chunks_meta, wait_grace=0.0, kill_grace=KILL_GRACE, max_passes=3, pgid_sid_meta=None):
    """Single-sweep scan-then-kill for all chunks in chunks_meta; returns {name: summary}."""
    chunks_list = list(chunks_meta)
    pgid_list = list(pgid_sid_meta) if pgid_sid_meta else []
    if not chunks_list and not pgid_list:
        return {}
    left = find_all_chunk_leaks(chunks_list, pgid_sid_meta=pgid_list)
    if left and wait_grace > 0:
        deadline = time.monotonic() + wait_grace
        while left and time.monotonic() < deadline:
            time.sleep(0.05)
            left = find_all_chunk_leaks(chunks_list, pgid_sid_meta=pgid_list)
    if not left:
        return {}
    reported = {}
    for _ in range(max_passes):
        all_pids = []
        for name, items in sorted(left.items()):
            seen_for_chunk = reported.setdefault(name, {})
            new_items = [(pid, cmd) for pid, cmd in items if pid not in seen_for_chunk]
            for pid, cmd in new_items:
                seen_for_chunk[pid] = cmd
            if new_items:
                desc = ", ".join(f"{pid} ({cmd})" for pid, cmd in new_items)
                print(f"unit: LEAK: {name}: {desc}", flush=True)
            all_pids.extend(pid for pid, _ in items)
        kill_pids(all_pids, grace=kill_grace)
        left = find_all_chunk_leaks(chunks_list, pgid_sid_meta=pgid_list)
        if not left:
            break
    return {
        name: ", ".join(f"{pid} ({cmd})" for pid, cmd in pids.items())
        for name, pids in reported.items()
        if pids
    }


def reap_chunk_leaks(name, leader_pid, token, wait_grace=0.0, kill_grace=KILL_GRACE, max_passes=3):
    """Immediate single-chunk scan-then-kill (token + pgid/sid) returning a summary."""
    one = [(name, leader_pid, token)]
    return sweep_chunk_leaks(
        one,
        wait_grace=wait_grace,
        kill_grace=kill_grace,
        max_passes=max_passes,
        pgid_sid_meta=one,
    ).get(name, "")


def _accum_leaks(acc, new_leaks):
    """Merge newly discovered {chunk_name: summary} leaks into `acc`."""
    for name, summary in new_leaks.items():
        if not summary:
            continue
        acc[name] = f"{acc[name]}, {summary}" if name in acc else summary


def _merge_sweep_leaks(results, sweep_leaks):
    """Attribute leaks found in batch sweeps back to their exact chunk results."""
    if not sweep_leaks:
        return results
    merged = []
    for name, ok, ran, secs, log, timed_out, sample_log, leaked in results:
        extra = sweep_leaks.get(name, "")
        if extra:
            leaked = f"{leaked}, {extra}" if leaked else extra
            ok = False
        merged.append((name, ok, ran, secs, log, timed_out, sample_log, leaked))
    return merged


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
                finished = list(_finished_chunks)
                _finished_chunks.clear()
            if not procs and not finished:
                return
            if procs:
                kill_process_groups(procs, grace=grace)
            live_meta = []
            for p in procs:
                tok = getattr(p, "_dh_token", "")
                if tok:
                    live_meta.append((getattr(p, "_dh_chunk", str(p.pid)), p.pid, tok))
            if live_meta or finished:
                sweep_chunk_leaks(live_meta + finished, kill_grace=grace, pgid_sid_meta=live_meta)
            with _live_lock:
                for p in procs:
                    _live_procs.discard(p)
    finally:
        _in_cleanup = prev


def log_mentions_test(text, test_names):
    """True when the log mentions at least one test name from the chunk."""
    return any(re.search(r"(?<![A-Za-z0-9_])" + re.escape(t) + r"(?![A-Za-z0-9_])", text) for t in test_names)


def run_chunk(name, tests, tmp_root, index, binary, timeout=DEFAULT_TIMEOUT, finished_out=None):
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
                if finished_out is None or sys.platform != "darwin":
                    # Linux /proc scans are cheap, and standalone run_chunk calls have no batch sweep.
                    leaked = reap_chunk_leaks(name, p.pid, token, wait_grace=0.2)
                else:
                    # macOS fast path (~0.01 ms): only run ps -E immediately if the chunk's process
                    # group still has a live member; setsid/setpgrp orphans are caught in periodic
                    # and end-of-phase token-only batch sweeps.
                    if pgroup_alive(p.pid):
                        leaked = reap_chunk_leaks(name, p.pid, token, wait_grace=0.2)
                    meta = (name, p.pid, token)
                    with _live_lock:
                        finished_out.append(meta)
                        _finished_chunks.append(meta)
        except subprocess.TimeoutExpired:
            secs = time.monotonic() - t0
            if _shutting_down:
                return name, False, 0, secs, log, False, "", ""
            timed_out = True
            sample_log = capture_sample(p.pid, log)
            kill_process_group(p)
            leaked = reap_chunk_leaks(name, p.pid, token)
            if finished_out is not None:
                meta = (name, p.pid, token)
                with _live_lock:
                    finished_out.append(meta)
                    _finished_chunks.append(meta)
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
                    help="parallel processes (default: two thirds of the CPUs, at most 8; UNIT_JOBS)")
    ap.add_argument("--timeout", default=os.environ.get("UNIT_TIMEOUT", str(DEFAULT_TIMEOUT)),
                    help=f"per-process wall-clock limit in seconds (default: {DEFAULT_TIMEOUT}; UNIT_TIMEOUT)")
    build = ap.add_mutually_exclusive_group()
    build.add_argument("--no-build", action="store_true", help="use the existing test binaries")
    build.add_argument("--build-only", action="store_true", help="compile only (vendor archives already prepared by build.sh)")
    ap.add_argument("--package", metavar="PKG",
                    help="only this package's tests (src or src/core; CI's unit jobs, one or more per package): "
                         "its test binary, and with --shard its share")
    ap.add_argument("--shard", default="1/1", help="run shard I of N of the test chunks (timing tests on shard 1)")
    ap.add_argument("--only", help="comma-separated test names (still one process per file, per SPLIT part or per PER_TEST test)")
    ap.add_argument("--file", metavar="STEM,...",
                    help="comma-separated test file stems (view_stream_test, or core/view_stream_test): only their tests")
    ap.add_argument("--timing-after", metavar="FILE",
                    help="start the timing tests only once FILE exists (build.sh: when its other test jobs are done)")
    ap.add_argument("--timing-after-pid", metavar="PID", type=int,
                    help="with --timing-after: stop waiting once PID is gone (build.sh's own; default: the parent)")
    ap.add_argument("--timing-only", action="store_true", help="only the timing group (TIMING): the perf layer")
    ap.add_argument("--perf-strict", action="store_true",
                    help="a time budget over its limit fails the run (DECKHAND_PERF_STRICT=1; a quiet machine only)")
    ap.add_argument("--merge-weights", nargs="+", metavar=("OUT", "TIMES"),
                    help=f"merge unit-times.json files into OUT (else {WEIGHTS_FILE}'s), then exit: "
                         f"`--merge-weights {WEIGHTS_FILE} unit-times-*/unit-times.json` refreshes the checked-in one")
    a = ap.parse_args()
    if a.merge_weights:
        if len(a.merge_weights) < 2:
            ap.error("--merge-weights OUT TIMES [TIMES...]")
        os.chdir(ROOT)
        # chunks of files for another OS are not found here: prune only on the Mac CI measures
        known = set(make_chunks(find_tests())) if sys.platform == "darwin" else None
        merged = merge_weights(a.merge_weights[0], a.merge_weights[1:], known)
        print(f"unit: {len(merged)} chunk weights in {a.merge_weights[0]} ({sum(merged.values()):.0f} s in all)")
        return
    timeout = parse_timeout(a.timeout)
    if timeout is None:
        ap.error(f"--timeout / UNIT_TIMEOUT must be a positive number of seconds (got {a.timeout!r})")
    try:
        shard, shards = map(int, a.shard.split("/"))
        if not 1 <= shard <= shards:
            raise ValueError
    except ValueError:
        ap.error("--shard requires I/N with 1 <= I <= N")
    if a.package is not None:
        known = [pkg for pkg, _, _ in PACKAGES]
        if a.package not in known:
            ap.error(f"--package: unknown package {a.package!r} (one of: {', '.join(known)})")
    if a.perf_strict:
        os.environ["DECKHAND_PERF_STRICT"] = "1"
    os.chdir(ROOT)
    # most test processes wait on files and child processes about half their time (`unit: CPU`)
    jobs = a.j or max(2, min(8, (os.cpu_count() or 4) * 2 // 3))
    # --timing-after: this process gone (build.sh killed) is a reason to stop waiting
    watch = a.timing_after_pid or os.getppid()

    t_start = time.monotonic()
    only_bins = None
    if not a.build_only:
        tests = find_tests()
        names = {n for _, n, _ in tests}
        bin_of = {n: b for _, n, b in tests}
        for n in TIMING + ALONE:
            if n not in names:
                sys.exit(f"unit.py: {n} is listed in TIMING or ALONE but is not a test in src/ (renamed? update the list)")
        stems = {s for s, _, _ in tests}
        for s in list(SPLIT) + PER_TEST:
            if s not in stems:
                sys.exit(f"unit.py: {s} is listed in SPLIT or PER_TEST but is not a test file in src/ (renamed? update the list)")
        split_tests = {n for s, n, _ in tests if s in SPLIT}
        for n in TEST_COSTS:
            if n not in split_tests:
                sys.exit(f"unit.py: {n} is listed in TEST_COSTS but is not a test in a SPLIT file (renamed? update the list)")
        if a.package:
            tests = [t for t in tests if t[2] == dict((p, b) for p, b, _ in PACKAGES)[a.package]]
            names = {n for _, n, _ in tests}
        if a.timing_only:
            pkg_timing = [n for n in TIMING if n in names]
            if not pkg_timing:
                sys.exit(f"unit.py: no timing tests in {a.package}")
            a.only = ",".join(pkg_timing)
        if a.only:
            want = set(a.only.split(","))
            unknown = want - names
            if unknown:
                sys.exit(f"unit.py: no such test: {', '.join(sorted(unknown))}")
            tests = [t for t in tests if t[1] in want]
            if not a.timing_only:
                only_bins = {b for _, _, b in tests}
        if a.file:
            # a stem names a file in any package ("view_stream_test"), or one package's ("core/view_stream_test")
            want = {s.strip()[:-5] if s.strip().endswith(".odin") else s.strip() for s in a.file.split(",") if s.strip()}
            match = lambda stem: stem in want or stem.split("/")[-1] in want
            unknown = {w for w in want if not any(stem == w or stem.split("/")[-1] == w for stem, _, _ in tests)}
            if unknown:
                sys.exit(f"unit.py: no such test file: {', '.join(sorted(unknown))}")
            tests = [t for t in tests if match(t[0])]
            only_bins = {b for _, _, b in tests}

    if not a.no_build:
        b0 = time.monotonic()
        built = []
        if not a.build_only:  # build.sh has already built these in --build-only mode
            for lib in ("zstd", "sqlite", "lua", "quickjs", "tree-sitter"):
                script = f"scripts/build-{lib}.sh"
                if subprocess.run([os.path.join(ROOT, script)]).returncode != 0:
                    sys.exit(f"unit.py: {script} failed")
            # the mod host and the headless UI host, which the core's tests run
            for host in ("deckhand-mod-host", "deckhand-ui-host"):
                host_tmp = f"build/.{host}.new"
                host_cmd = ["odin", "build", f"tools/{host}", "-out:" + host_tmp, "-o:speed"]
                if sys.platform == "darwin":
                    host_cmd.append("-minimum-os-version:14.0")
                if subprocess.run(host_cmd).returncode != 0:
                    sys.exit(f"unit.py: the test build failed: build/{host}")
                os.replace(host_tmp, f"build/{host}")
                built.append(f"build/{host}")
        # every package at once: with ODIN_MODULE_PER_FILE each keeps several cores busy only part of the time
        signal.signal(signal.SIGTERM, lambda *_: sys.exit(128 + signal.SIGTERM))
        procs = []
        try:
            for pkg, binary, _ in packages():
                if a.package and pkg != a.package:
                    continue
                if only_bins is not None and binary not in only_bins:
                    continue
                procs.append((binary, subprocess.Popen(build_cmd(pkg, binary))))
            bad = [binary for binary, p in procs if p.wait() != 0]
        except BaseException:
            for _, p in procs:
                p.kill()
            raise
        if bad:
            sys.exit(f"unit.py: the test build failed: {', '.join(bad)}")
        built += [binary for binary, _ in procs]
        print(f"unit: built {', '.join(built)} in {time.monotonic() - b0:.1f} s")
    if a.build_only:
        return

    chunks = make_chunks(tests)
    timing = [n for _, n, _ in tests if n in TIMING]
    if sum(map(len, chunks.values())) + len(timing) != len(tests):
        sys.exit("unit: FAILED: not every discovered test was scheduled")
    global WEIGHTS
    WEIGHTS = load_weights()
    timing_keys = sorted({timing_chunk_name(bin_of[n]) for n in timing})
    # Fixed SHARD_TIMING_JOBS (never local -j / cpu_count) so every shard computes the exact same partition.
    timing_weight = timing_group_weight(SHARD_TIMING_JOBS, keys=timing_keys) if timing else 0.0
    if shard != 1:
        timing = []
    if shards > 1:
        # All workers must agree on shard membership: the same weights (WEIGHTS_FILE, CI's --weights),
        # never local timing history.
        bins = assign_shards(chunks, shards, timing_weight=timing_weight)
        chunks = {name: chunks[name] for name in bins[shard - 1]}
    expected = sum(map(len, chunks.values())) + len(timing)
    try:
        last = json.load(open(TIMES))
    except (OSError, ValueError):
        last = {}
    order = sorted(chunks, key=lambda c: (-last.get(c, chunk_weight(c, chunks[c])), c))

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
    par_finished = []
    timing_finished = []
    with _live_lock:
        _finished_chunks.clear()
    p0 = time.monotonic()
    ru0 = resource.getrusage(resource.RUSAGE_CHILDREN)
    ex = cf.ThreadPoolExecutor(jobs)
    try:
        pending = {
            ex.submit(run_chunk, c, chunks[c], tmp_root, i, _chunk_bin[c], timeout, par_finished)
            for i, c in enumerate(order)
        }
        par_leaks = {}
        swept_count = 0
        last_sweep = time.monotonic()
        while pending:
            wait_timeout = None
            if sys.platform == "darwin" and SWEEP_INTERVAL_S > 0:
                with _live_lock:
                    has_finished = bool(par_finished)
                if has_finished:
                    wait_timeout = max(0.0, SWEEP_INTERVAL_S - (time.monotonic() - last_sweep))
            done, pending = cf.wait(pending, timeout=wait_timeout, return_when=cf.FIRST_COMPLETED)
            for f in done:
                results.append(f.result())
            if sys.platform == "darwin" and SWEEP_INTERVAL_S > 0:
                now = time.monotonic()
                if now - last_sweep >= SWEEP_INTERVAL_S:
                    with _live_lock:
                        snapshot = list(par_finished)
                    if snapshot:
                        fresh = snapshot[swept_count:]
                        swept_count = len(snapshot)
                        _accum_leaks(par_leaks, sweep_chunk_leaks(snapshot, wait_grace=0.2, pgid_sid_meta=fresh))
                        last_sweep = time.monotonic()
        # Final batch sweep after all parallel chunks finish (macOS): checks newly finished chunks
        # once by pgid/sid (for SIP /bin/* setpgrp leaks) and all finished chunks by token only.
        if sys.platform == "darwin":
            with _live_lock:
                snapshot = list(par_finished)
            fresh = snapshot[swept_count:]
            _accum_leaks(par_leaks, sweep_chunk_leaks(snapshot, wait_grace=0.2, pgid_sid_meta=fresh))
            results = _merge_sweep_leaks(results, par_leaks)
            with _live_lock:
                _finished_chunks.clear()
        par_secs = time.monotonic() - p0
        w0 = time.monotonic()
        # alone: after the other test jobs build.sh runs beside this one, too
        if timing and a.timing_after:
            wait_for_file(a.timing_after, watch)
        wait_secs = time.monotonic() - w0
        t0 = time.monotonic()
        # the timing tests, one process per package they are in, one after the other
        for k, binary in enumerate(sorted({bin_of[n] for n in timing})):
            group = [n for n in timing if bin_of[n] == binary]
            name = timing_chunk_name(binary)
            chunk_tests[name] = group
            results.append(run_chunk(name, group, tmp_root, len(order) + k, binary, timeout, timing_finished))
        if sys.platform == "darwin" and timing_finished:
            timing_leaks = sweep_chunk_leaks(timing_finished, wait_grace=0.2, pgid_sid_meta=timing_finished)
            results = _merge_sweep_leaks(results, timing_leaks)
            with _live_lock:
                _finished_chunks.clear()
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
        print(f"rerun: {_chunk_bin.get(name, bin_of.get(names_[0], '?') if names_ else '?')} -tests:{','.join(names_)}   (or tests/unit.py --only NAME)")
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
          f"{par_secs:.1f} s, then the timing tests {timing_secs:.1f} s"
          + (f" (after {wait_secs:.1f} s waiting for the other jobs)" if wait_secs >= 0.1 else "")
          + f"; {time.monotonic() - t_start:.1f} s in all")
    # the test processes' CPU (and the runner's ps sweeps): system time well above user time is a
    # busy poll (src/core/test_runner_poll_test.odin)
    ru = resource.getrusage(resource.RUSAGE_CHILDREN)
    print(f"unit: CPU {ru.ru_utime - ru0.ru_utime:.1f} s user, {ru.ru_stime - ru0.ru_stime:.1f} s system "
          f"(load {os.getloadavg()[0]:.1f})")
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
