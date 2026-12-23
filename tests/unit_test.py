#!/usr/bin/env python3
"""Tests for tests/unit.py: per-process timeout, process-group/setsid kill, leak sweeps,
sharding, and scheduling (./build.sh test runs it; no odin). Run with python3 -B."""
from __future__ import annotations

import contextlib
import json
import os
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
import threading
import time
import unittest

TESTS_DIR = os.path.dirname(os.path.abspath(__file__))
HANG = 60

FAKE_BIN = f"""#!{sys.executable}
import os, subprocess, sys, time

repo = os.getcwd()
tests_arg = next((a[7:] for a in sys.argv[1:] if a.startswith("-tests:")), "")
names = [t for t in tests_arg.split(",") if t]


def record(gc_pid):
    tmp = os.path.join(repo, "pids.tmp")
    with open(tmp, "w") as fh:
        fh.write(f"{{os.getpid()}} {{gc_pid}}\\n")
    os.replace(tmp, os.path.join(repo, "pids.txt"))


def spawn_setsid(secs):
    gc = subprocess.Popen(
        [sys.executable, "-c", f"import os, time; os.setsid(); print(os.getpid(), flush=True); time.sleep({{secs}})"],
        stdout=subprocess.PIPE, text=True,
    )
    gc_pid = int(gc.stdout.readline().strip())
    gc.stdout.close()
    record(gc_pid)


if any(n.startswith("guard_fail_") for n in names):
    print('[FATAL] unit-test spawn guard (run_bounded_exit called from src/core/reload.odin:926 probe_worker): argv[0] "/bin/zsh" is not allowlisted', flush=True)
    sys.exit(1)

if any(n.startswith("hang_setsid_") for n in names):
    print("[INFO ] --- Starting test runner with 1 thread.", flush=True)
    spawn_setsid(60)
    time.sleep(60)
    sys.exit(0)

if any(n.startswith("hang_") for n in names):
    print("[INFO ] --- Starting test runner with 1 thread.", flush=True)
    gc_code = ("import signal, time; signal.signal(signal.SIGTERM, signal.SIG_IGN); time.sleep(60)"
               if any("stubborn" in n for n in names) else "import time; time.sleep(60)")
    record(subprocess.Popen([sys.executable, "-c", gc_code]).pid)
    time.sleep(60)
    sys.exit(0)

if any(n.startswith("slow_") for n in names):
    time.sleep(2.5)

if any(n.startswith("leak_setsid_short_") for n in names):
    spawn_setsid(1.5)
elif any(n.startswith("leak_setsid_") for n in names):
    spawn_setsid(60)
elif any(n.startswith("leak_pgroup_") for n in names):
    record(subprocess.Popen(["sleep", "60"], preexec_fn=os.setpgrp).pid)
elif any(n.startswith("leak_") for n in names):
    record(subprocess.Popen(["sleep", "60"]).pid)

with open(os.path.join(repo, "ran.txt"), "a") as fh:
    fh.write(",".join(names) + "\\n")
n = len(names)
print(f"Finished {{n}} {{'test' if n == 1 else 'tests'}} in 1.0ms. All tests were successful.")
"""

DRIVER = """
import json, os, sys
tests_dir, repo, timing_json, alone_json = sys.argv[1:5]
extra = sys.argv[5:]
sys.path.insert(0, tests_dir)
import unit
unit.ROOT = repo
unit.PACKAGES = [tuple(p) for p in json.loads(os.environ.get("UNIT_TEST_PACKAGES", "null"))
                 or [("src", "build/fake-test-bin", os.environ.get("UNIT_TEST_PREFIX", ""))]]
unit.TIMING = json.loads(timing_json)
unit.ALONE = json.loads(alone_json)
unit.SPLIT = json.loads(os.environ.get("UNIT_TEST_SPLIT", "{}"))
unit.PER_TEST = json.loads(os.environ.get("UNIT_TEST_PER_TEST", "[]"))
unit.TEST_COSTS = json.loads(os.environ.get("UNIT_TEST_COSTS", "{}"))
unit.TIMING_AFTER_TIMEOUT = float(os.environ.get("UNIT_TEST_TIMING_AFTER_TIMEOUT", "900"))
if os.environ.get("UNIT_TEST_SWEEP_INTERVAL"):
    unit.SWEEP_INTERVAL_S = float(os.environ["UNIT_TEST_SWEEP_INTERVAL"])
calls = []
if os.environ.get("UNIT_TEST_COUNT_SWEEPS"):
    orig = unit.find_all_chunk_leaks
    def counted(chunks_meta, pgid_sid_meta=None):
        meta = list(chunks_meta)
        calls.append(len(meta))
        return orig(meta, pgid_sid_meta=pgid_sid_meta)
    unit.find_all_chunk_leaks = counted
sys.argv = ["tests/unit.py", "--no-build"] + extra
try:
    unit.main()
finally:
    if os.environ.get("UNIT_TEST_COUNT_SWEEPS"):
        print(f"SWEEP_CALLS={json.dumps(calls)}", flush=True)
"""


def pid_alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def kill_pid(pid):
    try:
        os.kill(pid, signal.SIGKILL)
    except (ProcessLookupError, PermissionError):
        pass


class Output:
    """Streams process output on a daemon thread; wait_for(text) wakes as soon as text appears."""

    def __init__(self, stream):
        self._text, self._done, self._cond = "", False, threading.Condition()
        threading.Thread(target=self._pump, args=(stream,), daemon=True).start()

    def _pump(self, stream):
        with stream:
            for line in stream:
                with self._cond:
                    self._text += line
                    self._cond.notify_all()
        with self._cond:
            self._done = True
            self._cond.notify_all()

    def wait_for(self, text, timeout=HANG):
        with self._cond:
            return self._cond.wait_for(lambda: text in self._text or self._done, timeout) and text in self._text

    def wait_end(self, timeout=HANG):
        with self._cond:
            return self._cond.wait_for(lambda: self._done, timeout)

    def text(self):
        with self._cond:
            return self._text


class UnitRunnerTimeout(unittest.TestCase):
    def setUp(self):
        self._stack = contextlib.ExitStack()
        self.addCleanup(self._stack.close)
        self.tmp = self._stack.enter_context(tempfile.TemporaryDirectory(prefix="unit-test-", dir="/tmp"))
        os.makedirs(os.path.join(self.tmp, "src"))
        os.makedirs(os.path.join(self.tmp, "build"))
        fake = os.path.join(self.tmp, "build", "fake-test-bin")
        with open(fake, "w") as fh:
            fh.write(FAKE_BIN)
        os.chmod(fake, os.stat(fake).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        self.pids_to_clean = []
        self.addCleanup(lambda: [kill_pid(pid) for pid in self.pids_to_clean])

    def reset_src(self):
        src = os.path.join(self.tmp, "src")
        for f in os.listdir(src):
            os.remove(os.path.join(src, f))
        for f in ("ran.txt", "pids.txt", "pids.tmp"):
            p = os.path.join(self.tmp, f)
            if os.path.exists(p):
                os.remove(p)

    def write_test_file(self, filename, test_names):
        body = ["package main\n"] + [f"@(test)\n{name} :: proc(t: ^testing.T) {{}}\n" for name in test_names]
        with open(os.path.join(self.tmp, "src", filename), "w") as fh:
            fh.write("\n".join(body))

    def no_sample(self):
        d = self._stack.enter_context(tempfile.TemporaryDirectory(prefix="no-sample-", dir="/tmp"))
        path = os.path.join(d, "sample")
        with open(path, "w") as fh:
            fh.write("#!/bin/sh\nexit 0\n")
        os.chmod(path, 0o755)
        return {"PATH": d + os.pathsep + os.environ.get("PATH", "")}

    def _runner_cmd(self, timing=(), alone=(), extra_args=(), env_extra=None):
        env = dict(os.environ, UNIT_JOBS="1")
        env.pop("UNIT_TIMEOUT", None)
        if env_extra:
            env.update(env_extra)
        cmd = [sys.executable, "-B", "-c", DRIVER, TESTS_DIR, self.tmp, json.dumps(list(timing)), json.dumps(list(alone)), *extra_args]
        return cmd, env

    def run_runner(self, timing=(), alone=(), extra_args=(), env_extra=None, outer_timeout=12):
        cmd, env = self._runner_cmd(timing, alone, extra_args, env_extra)
        p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, env=env, start_new_session=True)
        t0 = time.monotonic()
        try:
            out, _ = p.communicate(timeout=outer_timeout)
            return p.returncode, out, time.monotonic() - t0
        except subprocess.TimeoutExpired:
            try:
                os.killpg(p.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            out, _ = p.communicate()
            self._record_pids_for_cleanup()
            self.fail(f"unit.py hung past outer_timeout={outer_timeout}s; output:\n{out}")

    def start_runner(self, timing=(), extra_args=(), env_extra=None):
        cmd, env = self._runner_cmd(timing, (), extra_args, env_extra)
        p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, env=env, start_new_session=True)

        def cleanup():
            if p.poll() is None:
                try:
                    os.killpg(p.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                p.wait(timeout=5)
        self.addCleanup(cleanup)
        return p, Output(p.stdout)

    def ran(self):
        path = os.path.join(self.tmp, "ran.txt")
        if not os.path.exists(path):
            return ""
        with open(path) as fh:
            return fh.read()

    def _record_pids_for_cleanup(self):
        pfile = os.path.join(self.tmp, "pids.txt")
        if os.path.exists(pfile):
            with open(pfile) as fh:
                self.pids_to_clean.extend(int(tok) for tok in fh.read().split() if tok.isdigit())

    def _read_pids(self, out: str) -> tuple[int, int]:
        pfile = os.path.join(self.tmp, "pids.txt")
        self.assertTrue(os.path.exists(pfile), f"fake binary never recorded pids:\n{out}")
        with open(pfile) as fh:
            child_pid, gc_pid = map(int, fh.read().split())
        self.pids_to_clean.extend([child_pid, gc_pid])
        return child_pid, gc_pid

    def _assert_dead(self, *pids: int, timeout: float = 2.0):
        deadline = time.monotonic() + timeout
        while any(pid_alive(pid) for pid in pids) and time.monotonic() < deadline:
            time.sleep(0.05)
        for pid in pids:
            self.assertFalse(pid_alive(pid), f"pid {pid} still alive after cleanup")

    def test_timeout_kills_process_group_captures_sample_and_continues(self):
        self.write_test_file("a_hang_test.odin", ["hang_stubborn_one", "hang_stubborn_two"])
        self.write_test_file("b_fast_test.odin", ["fast_followup"])
        rc, out, _ = self.run_runner(env_extra={"UNIT_TIMEOUT": "1"}, outer_timeout=HANG)
        child_pid, gc_pid = self._read_pids(out)

        self.assertNotEqual(rc, 0, out)
        for tok in ("unit: TIMEOUT: a_hang_test after ", "hang_stubborn_one", "hang_stubborn_two",
                    "rerun:", "does not identify which test hung", "1/3 tests ran"):
            self.assertIn(tok, out)
        self._assert_dead(child_pid, gc_pid)
        if sys.platform == "darwin" and shutil.which("sample"):
            sample_path = os.path.join(self.tmp, "build", "unit", "a_hang_test.sample.txt")
            self.assertTrue(os.path.exists(sample_path) and os.path.getsize(sample_path) > 0, out)
            self.assertIn("sample: build/unit/a_hang_test.sample.txt", out)
        self.assertIn("fast_followup", self.ran())

    def test_fast_split_area_per_test_and_cost_scheduling(self):
        # Fast path.
        self.write_test_file("fast_test.odin", ["fast_one", "fast_two"])
        rc, out, secs = self.run_runner(env_extra={"UNIT_TIMEOUT": "5"})
        self.assertEqual(rc, 0, out)
        self.assertLess(secs, 5)
        self.assertIn("unit: all passed", out)
        self.assertNotIn("TIMEOUT", out)
        # --package: that package's tests only, every one of them, each file's on its own package's
        # binary even when the other package has a test of the same name (the core's binary writes "core:")
        os.makedirs(os.path.join(self.tmp, "src", "core"))
        with open(os.path.join(self.tmp, "src", "core", "fast_test.odin"), "w") as fh:
            fh.write("package core\n@(test)\nfast_one :: proc(t: ^testing.T) {}\n@(test)\ncore_timing_one :: proc(t: ^testing.T) {}\n")
        core_bin = os.path.join(self.tmp, "build", "fake-core-bin")
        with open(core_bin, "w") as fh:
            fh.write(FAKE_BIN.replace('fh.write(",".join(names)', 'fh.write("core:" + ",".join(names)'))
        os.chmod(core_bin, 0o755)
        two = {"UNIT_TIMEOUT": "5", "UNIT_TEST_PACKAGES": json.dumps([["src", "build/fake-test-bin", ""],
                                                                       ["src/core", "build/fake-core-bin", "core/"]])}
        for args, want, ran in ((["--package", "src"], "2/2", ["fast_one", "fast_two"]),
                                (["--package", "src/core"], "2/2", ["core:fast_one", "core:core_timing_one"]),
                                (["--package", "src", "--timing-only"], "1/1", ["fast_two"]),
                                (["--package", "src/core", "--timing-only"], "1/1", ["core:core_timing_one"]),
                                ([], "4/4", ["core:core_timing_one", "core:fast_one", "fast_one", "fast_two"])):
            os.remove(os.path.join(self.tmp, "ran.txt"))
            rc, out, _ = self.run_runner(timing=["fast_two", "core_timing_one"], env_extra=two, extra_args=args)
            self.assertEqual(rc, 0, out)
            self.assertIn(f"{want} tests ran", out)
            self.assertEqual(sorted(self.ran().split()), sorted(ran))
        # Per-package timing keys never collide in unit-times.json ("timing" vs "core/timing").
        times = json.load(open(os.path.join(self.tmp, "build", "unit-times.json")))
        self.assertIn("timing", times)
        self.assertIn("core/timing", times)
        shutil.rmtree(os.path.join(self.tmp, "src", "core"))

        # SPLIT round-robin & cost-balanced.
        self.reset_src()
        self.write_test_file("big_test.odin", ["big_1", "big_2", "big_3", "big_4", "big_5"])
        self.write_test_file("small_test.odin", ["small_1"])
        rc, out, _ = self.run_runner(env_extra={"UNIT_TIMEOUT": "5", "UNIT_TEST_SPLIT": '{"big_test": 2}'})
        self.assertEqual(rc, 0, out)
        self.assertIn("6/6 tests ran in 3 processes", out)
        self.assertEqual(sorted(self.ran().split()), ["big_1,big_3,big_5", "big_2,big_4", "small_1"])

        self.reset_src()
        self.write_test_file("big_test.odin", [f"big_{i}" for i in range(1, 7)])
        rc, out, _ = self.run_runner(env_extra={"UNIT_TIMEOUT": "5", "UNIT_TEST_SPLIT": '{"big_test": 2}',
                                                "UNIT_TEST_COSTS": '{"big_1": 3, "big_3": 3, "big_2": 1}'})
        self.assertEqual(rc, 0, out)
        self.assertEqual(sorted(self.ran().split()), ["big_1,big_2", "big_3,big_4,big_5,big_6"])

        # Core transcript_AREA_test runs each test alone automatically.
        self.reset_src()
        self.write_test_file("transcript_bell_test.odin", ["cmd_a", "cmd_b", "cmd_c"])
        self.write_test_file("small_test.odin", ["small_1", "small_2"])
        rc, out, _ = self.run_runner(env_extra={"UNIT_TIMEOUT": "5", "UNIT_TEST_PREFIX": "core/"})
        self.assertEqual(rc, 0, out)
        self.assertIn("5/5 tests ran in 4 processes", out)
        self.assertEqual(sorted(self.ran().split()), ["cmd_a", "cmd_b", "cmd_c", "small_1,small_2"])

        # PER_TEST runs each alone; --only picks one.
        self.reset_src()
        names = [f"script_{i}" for i in range(1, 11)]
        self.write_test_file("script_test.odin", names)
        self.write_test_file("small_test.odin", ["small_1", "small_2"])
        env = {"UNIT_TIMEOUT": "5", "UNIT_TEST_PER_TEST": '["script_test"]'}
        rc, out, _ = self.run_runner(env_extra=env)
        self.assertEqual(rc, 0, out)
        self.assertIn("12/12 tests ran in 11 processes", out)
        self.assertEqual(sorted(self.ran().split()), sorted(names + ["small_1,small_2"]))
        os.remove(os.path.join(self.tmp, "ran.txt"))
        rc, out, _ = self.run_runner(env_extra=env, extra_args=["--only", "script_7"])
        self.assertEqual(rc, 0, out)
        self.assertIn("1/1 tests ran in 1 process", out)
        self.assertEqual(self.ran().split(), ["script_7"])

    def test_cli_and_config_validation_refusals(self):
        self.write_test_file("small_test.odin", ["small_1"])
        cases = [
            ((), {"UNIT_TEST_PER_TEST": '["gone_test"]'}, "gone_test is listed in SPLIT or PER_TEST"),
            ((), {"UNIT_TEST_SPLIT": '{"gone_test": 2}'}, "gone_test is listed in SPLIT or PER_TEST"),
            ((), {"UNIT_TIMEOUT": "0"}, ""),
            ((), {"UNIT_TIMEOUT": "-5"}, ""),
            ((), {"UNIT_TIMEOUT": "bogus"}, ""),
            (("--timeout", "0"), None, ""),
            (("--package", "src/nope"), None, "unknown package"),
        ]
        for args, env_extra, want in cases:
            with self.subTest(args=args, env=env_extra):
                rc, out, _ = self.run_runner(extra_args=args, env_extra=env_extra, outer_timeout=10)
                self.assertNotEqual(rc, 0, out)
                if want:
                    self.assertIn(want, out)

    def test_timing_after_wait_giveup_and_orphan_stop(self):
        self.write_test_file("fast_test.odin", ["fast_one"])
        self.write_test_file("perf_test.odin", ["timing_one"])

        # 1. Waits for flag file, runs timing group after it appears.
        flag = os.path.join(self.tmp, "checks-done")
        p, out = self.start_runner(timing=["timing_one"], extra_args=["--timing-after", flag], env_extra={"UNIT_TIMEOUT": "5"})
        self.assertTrue(out.wait_for("the timing tests wait for " + flag), out.text())
        time.sleep(0.2)
        self.assertIn("fast_one", self.ran())
        self.assertNotIn("timing_one", self.ran())
        with open(flag, "w"):
            pass
        self.assertTrue(out.wait_end(), out.text())
        self.assertEqual(p.wait(HANG), 0, out.text())
        self.assertIn("timing_one", self.ran())
        self.assertIn("waiting for the other jobs", out.text())
        self.assertIn("2/2 tests ran", out.text())

        # 2. Gives up after UNIT_TEST_TIMING_AFTER_TIMEOUT and runs timing group after.
        os.remove(os.path.join(self.tmp, "ran.txt"))
        rc, text, _ = self.run_runner(
            timing=["timing_one"], extra_args=["--timing-after", os.path.join(self.tmp, "never")],
            env_extra={"UNIT_TIMEOUT": "5", "UNIT_TEST_TIMING_AFTER_TIMEOUT": "1"}, outer_timeout=HANG,
        )
        self.assertEqual(rc, 0, text)
        self.assertIn("the timing tests wait for", text)
        self.assertLess(text.index("gave up waiting"), text.index("2/2 tests ran"))
        self.assertEqual(self.ran().split(), ["fast_one", "timing_one"])

        # 3. Stops waiting when --timing-after-pid shell exits (orphaned).
        os.remove(os.path.join(self.tmp, "ran.txt"))
        log = os.path.join(self.tmp, "orphan.log")
        env = dict(os.environ, UNIT_JOBS="1", UNIT_TIMEOUT="5", UNIT_TEST_TIMING_AFTER_TIMEOUT="600")
        sh = subprocess.Popen(
            ["sh", "-c", '( "$@" --timing-after-pid $$ >"$0" 2>&1 & echo $! > "$0.pid"; wait ) & '
                         'while [ ! -e "$0.go" ]; do sleep 0.05; done', log,
             sys.executable, "-B", "-c", DRIVER, TESTS_DIR, self.tmp, '["timing_one"]', "[]",
             "--timing-after", os.path.join(self.tmp, "never")],
            env=env,
        )
        self.addCleanup(lambda: (sh.kill(), sh.wait(timeout=5)) if sh.poll() is None else None)

        def read_opt(path):
            try:
                with open(path) as fh:
                    return fh.read()
            except FileNotFoundError:
                return ""

        deadline = time.monotonic() + HANG
        while not ("the timing tests wait for" in read_opt(log) and read_opt(log + ".pid").strip()) and time.monotonic() < deadline:
            if read_opt(log + ".pid").strip() and not pid_alive(int(read_opt(log + ".pid"))):
                break
            time.sleep(0.05)
        self.assertIn("the timing tests wait for", read_opt(log))
        pid = int(read_opt(log + ".pid"))
        self.pids_to_clean.append(pid)
        self.assertTrue(pid_alive(pid))
        with open(log + ".go", "w"):
            pass
        sh.wait(HANG)
        self._assert_dead(pid, timeout=HANG)
        self.assertIn("the process that started tests/unit.py is gone", read_opt(log))
        self.assertNotIn("timing_one", self.ran())

    def test_timing_phase_enforces_timeout_and_setsid_timeout_cleans_up(self):
        # Timing phase timeout kills group cleanly (no LEAK).
        self.write_test_file("fast_test.odin", ["fast_one"])
        self.write_test_file("perf_test.odin", ["hang_timing_one"])
        rc, out, _ = self.run_runner(timing=["hang_timing_one"], env_extra={"UNIT_TIMEOUT": "1", **self.no_sample()}, outer_timeout=HANG)
        child_pid, gc_pid = self._read_pids(out)
        self.assertNotEqual(rc, 0, out)
        self.assertIn("unit: TIMEOUT: timing after ", out)
        self.assertIn("hang_timing_one", out)
        self.assertNotIn("unit: LEAK: timing:", out)
        self._assert_dead(child_pid, gc_pid)

        # Setsid hang timeout reports both TIMEOUT and LEAK without dumping env, kills both, continues.
        self.reset_src()
        self.write_test_file("a_hang_setsid_test.odin", ["hang_setsid_one", "hang_setsid_two"])
        self.write_test_file("b_fast_test.odin", ["fast_followup"])
        rc, out, _ = self.run_runner(extra_args=("--timeout", "1"), env_extra=self.no_sample(), outer_timeout=HANG)
        child_pid, setsid_pid = self._read_pids(out)
        self.assertNotEqual(rc, 0, out)
        for tok in ("unit: TIMEOUT: a_hang_setsid_test after ", "unit: LEAK: a_hang_setsid_test", str(setsid_pid)):
            self.assertIn(tok, out)
        self.assertNotIn("DECKHAND_UNIT_CHUNK=", out)
        self._assert_dead(child_pid, setsid_pid)
        self.assertIn("fast_followup", self.ran())

    def test_sigterm_and_sigint_clean_up_detached_children(self):
        for sig, test_name in ((signal.SIGTERM, "hang_stubborn_term"), (signal.SIGINT, "hang_int")):
            with self.subTest(sig=sig.name):
                self.reset_src()
                self.write_test_file("a_hang_test.odin", [test_name])
                cmd, env = self._runner_cmd(env_extra={"UNIT_TIMEOUT": "30"})
                p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, env=env, start_new_session=True)
                pids_path = os.path.join(self.tmp, "pids.txt")
                try:
                    deadline = time.monotonic() + 5.0
                    while not os.path.exists(pids_path) and time.monotonic() < deadline and p.poll() is None:
                        time.sleep(0.05)
                    child_pid, gc_pid = self._read_pids("runner exited early")
                    self.assertTrue(pid_alive(child_pid) and pid_alive(gc_pid))
                    t0 = time.monotonic()
                    os.kill(p.pid, sig)
                    if "stubborn" in test_name:
                        time.sleep(0.3)
                        try:
                            os.kill(p.pid, sig)
                        except ProcessLookupError:
                            pass
                    out, _ = p.communicate(timeout=8)
                    self.assertEqual(p.returncode, 128 + int(sig), out)
                    self.assertLess(time.monotonic() - t0, 8, out)
                    self._assert_dead(child_pid, gc_pid)
                finally:
                    if p.poll() is None:
                        try:
                            os.killpg(p.pid, signal.SIGKILL)
                        except ProcessLookupError:
                            pass
                        p.communicate()

    def test_leaked_children_detected_attributed_and_cleaned_up(self):
        # Plain group, setpgrp, and setsid leaks.
        for stem, tname, expect_sleep, check_no_env in (
            ("a_leak_test", "leak_background_sleep", True, False),
            ("a_pgroup_leak_test", "leak_pgroup_sleep", True, False),
            ("a_setsid_leak_test", "leak_setsid_sleep", False, True),
        ):
            with self.subTest(stem=stem):
                self.reset_src()
                self.write_test_file(f"{stem}.odin", [tname])
                self.write_test_file("b_fast_test.odin", ["fast_followup"])
                rc, out, secs = self.run_runner(env_extra={"UNIT_TIMEOUT": "10"})
                _, leaked_pid = self._read_pids(out)
                self.assertNotEqual(rc, 0, out)
                self.assertLess(secs, 10, out)
                for tok in (f"unit: LEAK: {stem}", str(leaked_pid), f"{stem} (LEAK)"):
                    self.assertIn(tok, out)
                if expect_sleep:
                    self.assertIn("sleep", out)
                if check_no_env:
                    self.assertNotIn("DECKHAND_UNIT_CHUNK=", out)
                self._assert_dead(leaked_pid)
                self.assertIn("fast_followup", self.ran())

        # Parallel 3-chunk run attributes setsid leak to exact chunk only.
        self.reset_src()
        self.write_test_file("a_clean_test.odin", ["clean_a"])
        self.write_test_file("b_setsid_leak_test.odin", ["leak_setsid_middle"])
        self.write_test_file("c_clean_test.odin", ["clean_c"])
        rc, out, secs = self.run_runner(env_extra={"UNIT_JOBS": "3", "UNIT_TIMEOUT": "10"})
        _, leaked_pid = self._read_pids(out)
        self.assertNotEqual(rc, 0, out)
        self.assertLess(secs, 10)
        self.assertIn("unit: LEAK: b_setsid_leak_test", out)
        self.assertIn("unit: FAILED: b_setsid_leak_test (LEAK)", out)
        self.assertNotIn("a_clean_test (LEAK)", out)
        self.assertNotIn("c_clean_test (LEAK)", out)
        self._assert_dead(leaked_pid)

    def test_spawn_guard_batch_sweep_and_periodic_sweep(self):
        # Spawn guard prints rerun hint.
        self.write_test_file("a_guard_test.odin", ["guard_fail_one", "guard_fail_two"])
        rc, out, _ = self.run_runner(env_extra={"UNIT_TIMEOUT": "10"})
        self.assertNotEqual(rc, 0, out)
        for tok in ("unit-test spawn guard names the spawning function, not the test", "guard_fail_one guard_fail_two", "--no-build --only"):
            self.assertIn(tok, out)

        # Clean batch runs single sweep of all 5 chunks on macOS.
        self.reset_src()
        for i in range(5):
            self.write_test_file(f"clean_{i}_test.odin", [f"clean_{i}_one"])
        rc, out, _ = self.run_runner(extra_args=("-j", "2"), env_extra={"UNIT_TIMEOUT": "10", "UNIT_TEST_COUNT_SWEEPS": "1"}, outer_timeout=15)
        self.assertEqual(rc, 0, out)
        if sys.platform == "darwin":
            self.assertIn("SWEEP_CALLS=[5]", out)

        # Periodic 0.4s sweep catches short-lived 1.5s setsid orphan while 2.5s chunk runs.
        self.reset_src()
        self.write_test_file("a_fast_leak_test.odin", ["leak_setsid_short_one"])
        self.write_test_file("b_slow_test.odin", ["slow_one", "slow_two"])
        rc, out, _ = self.run_runner(extra_args=("-j", "2"), env_extra={"UNIT_TIMEOUT": "10", "UNIT_TEST_SWEEP_INTERVAL": "0.4"}, outer_timeout=15)
        _, leaked_pid = self._read_pids(out)
        self.assertNotEqual(rc, 0, out)
        self.assertIn("unit: LEAK: a_fast_leak_test", out)
        self.assertIn(str(leaked_pid), out)
        self.assertIn("unit: FAILED: a_fast_leak_test (LEAK)", out)
        self.assertNotIn("b_slow_test (LEAK)", out)
        self._assert_dead(leaked_pid)

    def test_batch_sweep_token_isolation_and_shard_balancing(self):
        sys.path.insert(0, TESTS_DIR)
        import unit

        env_clean = {k: v for k, v in os.environ.items() if k != "DECKHAND_UNIT_CHUNK"}
        launcher = subprocess.Popen(
            [sys.executable, "-c", "import os, subprocess; p = subprocess.Popen(['sleep', '30']); print(os.getpid(), p.pid, flush=True)"],
            env=env_clean, stdout=subprocess.PIPE, text=True, start_new_session=True,
        )
        line = launcher.stdout.readline().strip()
        launcher.stdout.close()
        launcher.wait(timeout=5)
        dead_leader_pid, pgid_child_pid = map(int, line.split())
        self.pids_to_clean.append(pgid_child_pid)

        token = f"unit-test-tok-{os.getpid()}-{time.monotonic_ns()}"
        p_tagged = subprocess.Popen(
            [sys.executable, "-c", "import time; time.sleep(30)"],
            env=dict(env_clean, DECKHAND_UNIT_CHUNK=token), start_new_session=True,
        )
        self.pids_to_clean.append(p_tagged.pid)
        try:
            self.assertEqual(unit.find_all_chunk_leaks([("reused_pid_chunk", dead_leader_pid, "nonexistent-token-xyz")]), {})
            imm = [("imm_chunk", dead_leader_pid, "nonexistent-token-xyz")]
            got_imm = unit.find_all_chunk_leaks(imm, pgid_sid_meta=imm)
            self.assertIn(pgid_child_pid, [pid for pid, _ in got_imm.get("imm_chunk", [])])
            got_tagged = unit.find_all_chunk_leaks([("other_chunk", dead_leader_pid, "nonexistent-token-xyz"), ("tagged_chunk", 99999999, token)])
            self.assertIn("tagged_chunk", got_tagged)
            self.assertNotIn("other_chunk", got_tagged)
            self.assertIn(p_tagged.pid, [pid for pid, _ in got_tagged["tagged_chunk"]])
        finally:
            kill_pid(pgid_child_pid)
            p_tagged.kill()
            p_tagged.wait()

        # Shard assignment: deterministic exact partition across shard counts + balanced measured weights
        # (an unmeasured chunk counts by its number of tests).
        chunks = {
            "holder_client_test": ["t1"], "changes_test": ["t2"], "socket_test": ["t3"], "codex_test": ["t4"],
            "light_many_a": [f"a{i}" for i in range(15)], "light_many_b": [f"b{i}" for i in range(15)],
        }
        saved = unit.WEIGHTS
        unit.WEIGHTS = {"holder_client_test": 9.0, "changes_test": 11.5, "socket_test": 3.4, "codex_test": 4.7, "cli/timing": 3.0, "core/timing": 2.0}
        try:
            tw = unit.timing_group_weight(3, keys=["cli/timing"])
            self.assertEqual(tw, 9.0)
            self.assertEqual(unit.timing_group_weight(3), 15.0)
            for n_shards in (2, 3, 4):
                bins_a = unit.assign_shards(chunks, n_shards, timing_weight=tw)
                bins_b = unit.assign_shards(chunks, n_shards, timing_weight=tw)
                self.assertEqual(bins_a, bins_b)
                self.assertEqual(sorted(c for b in bins_a for c in b), sorted(chunks.keys()))
            bins2 = unit.assign_shards(chunks, 2, timing_weight=tw)
            w0 = tw + sum(unit.chunk_weight(c, chunks[c]) for c in bins2[0])
            w1 = sum(unit.chunk_weight(c, chunks[c]) for c in bins2[1])
            self.assertLess(abs(w0 - w1), 5.0, f"shards unbalanced: shard1={w0:.1f}s shard2={w1:.1f}s")
        finally:
            unit.WEIGHTS = saved

        # Shard membership must not depend on local -j / UNIT_JOBS: shard 1 with -j 2 and shard 2
        # with -j 5 cover every test exactly once (no omissions or duplicates).
        self.reset_src()
        os.makedirs(os.path.join(self.tmp, "tests"), exist_ok=True)
        with open(os.path.join(self.tmp, "tests", "unit-weights.json"), "w") as fh:
            json.dump({"t0_test": 8.0, "t1_test": 7.0, "t2_test": 6.0, "t3_test": 5.0, "t4_test": 4.0, "t5_test": 3.0, "timing": 3.5}, fh)
        expected_tests = ["t_timing"]
        self.write_test_file("perf_test.odin", ["t_timing"])
        for i in range(6):
            self.write_test_file(f"t{i}_test.odin", [f"test_{i}"])
            expected_tests.append(f"test_{i}")
        ran_all = []
        for shard, j in (("1/2", "2"), ("2/2", "5")):
            p = os.path.join(self.tmp, "ran.txt")
            if os.path.exists(p):
                os.remove(p)
            rc, out, _ = self.run_runner(timing=["t_timing"], extra_args=["--shard", shard, "-j", j], env_extra={"UNIT_TIMEOUT": "5"})
            self.assertEqual(rc, 0, out)
            ran_all.extend(tok for line in self.ran().split() for tok in line.split(","))
        self.assertEqual(sorted(ran_all), sorted(expected_tests))

    def test_merge_weights_newest_wins_and_prunes(self):
        sys.path.insert(0, TESTS_DIR)
        import unit

        out = os.path.join(self.tmp, "weights.json")
        with open(out, "w") as fh:
            json.dump({"a_test": 9.0, "gone_test": 4.0, "cli/timing": 2.0, "timing-1": 1.5}, fh)
        runs = []
        for i, times in enumerate(({"a_test": 1.04, "b_test.1": 2.0}, {"b_test.1": 3.0, "core/timing": 1.0})):
            runs.append(os.path.join(self.tmp, f"times{i}.json"))
            with open(runs[-1], "w") as fh:
                json.dump(times, fh)
        merged = unit.merge_weights(out, runs, known={"a_test", "b_test.1"})
        self.assertEqual(merged, {"a_test": 1.0, "b_test.1": 3.0, "cli/timing": 2.0, "core/timing": 1.0})
        self.assertEqual(unit.load_weights(out), merged)  # what was written is what --shard reads
        self.assertEqual(unit.load_weights(os.path.join(self.tmp, "missing.json")), {})


def main_parallel():
    """Every test in a process of its own, several at once: they mostly wait on timeouts and child
    processes (~20 s one after the other; each has its own temp folder and runner token). At most
    half the CPUs at a time: their time bounds are tight, and a loaded machine misses them."""
    import concurrent.futures as cf

    names = [f"UnitRunnerTimeout.{m}" for m in unittest.TestLoader().getTestCaseNames(UnitRunnerTimeout)]

    def run(n):
        try:
            p = subprocess.run([sys.executable, "-B", os.path.abspath(__file__), "-q", n], stdout=subprocess.PIPE,
                               stderr=subprocess.STDOUT, text=True, timeout=10 * HANG)
            return n, p.returncode, p.stdout
        except subprocess.TimeoutExpired as e:
            return n, -1, f"timed out after {e.timeout} s\n{e.output or ''}"

    with cf.ThreadPoolExecutor(max(2, (os.cpu_count() or 4) // 2)) as ex:
        results = list(ex.map(run, names))
    failed = [n for n, rc, _ in results if rc != 0]
    for n, rc, out in results:
        if rc != 0:
            print(f"--- {n}: FAILED\n{out}")
    print(f"unit_test: {len(names) - len(failed)}/{len(names)} tests passed (one process each)")
    sys.exit(1 if failed or not names else 0)


if __name__ == "__main__":
    # no test named (build.sh: `-q` at most): all of them in parallel; else unittest's own command line
    if all(a == "-q" for a in sys.argv[1:]):
        main_parallel()
    unittest.main()
