#!/usr/bin/env python3
"""Tests for tests/unit.py: per-process timeout, process-group kill, and normal fast path
(./build.sh test runs it; no odin). Run with python3 -B (no __pycache__ in tests/)."""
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
# A deadline that only catches a hang: what a test waits for (the runner's own messages, its exit)
# comes in seconds, but a loaded machine (other builds, load 50-150) has taken 12 s and more
HANG = 60

# Executable stand-in for an Odin test binary:
# - Chunks with "hang" in -tests: print only a runner header (no test name), spawn a grandchild
#   (optionally ignoring SIGTERM when "stubborn" is in -tests:), record both PIDs, and sleep.
# - Chunks with "leak_" in -tests: leave a background sleep in their process group and exit 0.
# - Other chunks record a marker file and exit 0 with Odin's "Finished N tests in ..." summary.
FAKE_BIN = f"""#!{sys.executable}
import os, signal, subprocess, sys, time

repo = os.getcwd()
tests_arg = ""
for a in sys.argv[1:]:
    if a.startswith("-tests:"):
        tests_arg = a[len("-tests:"):]
names = [t for t in tests_arg.split(",") if t]

if any(n.startswith("guard_fail_") for n in names):
    print('[FATAL] unit-test spawn guard (run_bounded_exit called from src/core/reload.odin:926 probe_worker): argv[0] "/bin/zsh" is not allowlisted', flush=True)
    sys.exit(1)

if any(n.startswith("hang_setsid_") for n in names):
    print("[INFO ] --- Starting test runner with 1 thread.", flush=True)
    gc = subprocess.Popen(
        [sys.executable, "-c", "import os, time; os.setsid(); print(os.getpid(), flush=True); time.sleep(60)"],
        stdout=subprocess.PIPE, text=True,
    )
    gc_pid = int(gc.stdout.readline().strip())
    gc.stdout.close()
    pids_tmp = os.path.join(repo, "pids.tmp")
    with open(pids_tmp, "w") as fh:
        fh.write(f"{{os.getpid()}} {{gc_pid}}\\n")
    os.replace(pids_tmp, os.path.join(repo, "pids.txt"))
    time.sleep(60)
    sys.exit(0)

if any(n.startswith("hang_") for n in names):
    print("[INFO ] --- Starting test runner with 1 thread.", flush=True)
    if any("stubborn" in n for n in names):
        gc_code = "import signal, time; signal.signal(signal.SIGTERM, signal.SIG_IGN); time.sleep(60)"
    else:
        gc_code = "import time; time.sleep(60)"
    gc = subprocess.Popen([sys.executable, "-c", gc_code])
    pids_tmp = os.path.join(repo, "pids.tmp")
    with open(pids_tmp, "w") as fh:
        fh.write(f"{{os.getpid()}} {{gc.pid}}\\n")
    os.replace(pids_tmp, os.path.join(repo, "pids.txt"))
    time.sleep(60)
    sys.exit(0)

if any(n.startswith("slow_") for n in names):
    time.sleep(2.5)

if any(n.startswith("leak_setsid_short_") for n in names):
    gc = subprocess.Popen(
        [sys.executable, "-c", "import os, time; os.setsid(); print(os.getpid(), flush=True); time.sleep(1.5)"],
        stdout=subprocess.PIPE, text=True,
    )
    gc_pid = int(gc.stdout.readline().strip())
    gc.stdout.close()
    pids_tmp = os.path.join(repo, "pids.tmp")
    with open(pids_tmp, "w") as fh:
        fh.write(f"{{os.getpid()}} {{gc_pid}}\\n")
    os.replace(pids_tmp, os.path.join(repo, "pids.txt"))
elif any(n.startswith("leak_setsid_") for n in names):
    gc = subprocess.Popen(
        [sys.executable, "-c", "import os, time; os.setsid(); print(os.getpid(), flush=True); time.sleep(60)"],
        stdout=subprocess.PIPE, text=True,
    )
    gc_pid = int(gc.stdout.readline().strip())
    gc.stdout.close()
    pids_tmp = os.path.join(repo, "pids.tmp")
    with open(pids_tmp, "w") as fh:
        fh.write(f"{{os.getpid()}} {{gc_pid}}\\n")
    os.replace(pids_tmp, os.path.join(repo, "pids.txt"))
elif any(n.startswith("leak_pgroup_") for n in names):
    gc = subprocess.Popen(["sleep", "60"], preexec_fn=os.setpgrp)
    pids_tmp = os.path.join(repo, "pids.tmp")
    with open(pids_tmp, "w") as fh:
        fh.write(f"{{os.getpid()}} {{gc.pid}}\\n")
    os.replace(pids_tmp, os.path.join(repo, "pids.txt"))
elif any(n.startswith("leak_") for n in names):
    gc = subprocess.Popen(["sleep", "60"])
    pids_tmp = os.path.join(repo, "pids.tmp")
    with open(pids_tmp, "w") as fh:
        fh.write(f"{{os.getpid()}} {{gc.pid}}\\n")
    os.replace(pids_tmp, os.path.join(repo, "pids.txt"))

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
unit.PACKAGES = [("src", "build/fake-test-bin", os.environ.get("UNIT_TEST_PREFIX", ""))]
unit.TIMING = json.loads(timing_json)
unit.ALONE = json.loads(alone_json)
unit.SPLIT = json.loads(os.environ.get("UNIT_TEST_SPLIT", "{}"))
unit.PER_TEST = json.loads(os.environ.get("UNIT_TEST_PER_TEST", "[]"))
unit.TEST_COSTS = json.loads(os.environ.get("UNIT_TEST_COSTS", "{}"))
unit.TIMING_AFTER_TIMEOUT = float(os.environ.get("UNIT_TEST_TIMING_AFTER_TIMEOUT", "900"))
sys.argv = ["tests/unit.py", "--no-build"] + extra
unit.main()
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
    """A process's output, read on a thread as it comes: wait_for(text) returns once it is there (True)
    or once the output ends without it or HANG passes (False)."""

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
        self.tmp = tempfile.mkdtemp(prefix="unit-test-", dir="/tmp")
        os.makedirs(os.path.join(self.tmp, "src"))
        os.makedirs(os.path.join(self.tmp, "build"))
        fake = os.path.join(self.tmp, "build", "fake-test-bin")
        with open(fake, "w") as fh:
            fh.write(FAKE_BIN)
        os.chmod(fake, os.stat(fake).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        self.pids_to_clean = []

    def tearDown(self):
        for pid in self.pids_to_clean:
            kill_pid(pid)
        shutil.rmtree(self.tmp, ignore_errors=True)

    def write_test_file(self, filename, test_names):
        body = ["package main\n"]
        for name in test_names:
            body.append(f"@(test)\n{name} :: proc(t: ^testing.T) {{}}\n")
        with open(os.path.join(self.tmp, "src", filename), "w") as fh:
            fh.write("\n".join(body))

    def no_sample(self):
        """env_extra for a timeout test that does not check the macOS stack sample: a `sample` that
        captures nothing, so the runner's no-sample path (as off macOS) skips the 2 s capture.
        test_timeout_kills_process_group_and_continues keeps the real one and checks it."""
        d = tempfile.mkdtemp(prefix="no-sample-", dir="/tmp")
        self.addCleanup(shutil.rmtree, d, True)
        path = os.path.join(d, "sample")
        with open(path, "w") as fh:
            fh.write("#!/bin/sh\nexit 0\n")
        os.chmod(path, 0o755)
        return {"PATH": d + os.pathsep + os.environ.get("PATH", "")}

    def run_runner(self, timing=(), alone=(), extra_args=(), env_extra=None, outer_timeout=12):
        env = dict(os.environ, UNIT_JOBS="1")
        env.pop("UNIT_TIMEOUT", None)
        if env_extra:
            env.update(env_extra)
        cmd = [
            sys.executable, "-B", "-c", DRIVER,
            TESTS_DIR, self.tmp, json.dumps(list(timing)), json.dumps(list(alone)),
            *extra_args,
        ]
        p = subprocess.Popen(
            cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            text=True, env=env, start_new_session=True,
        )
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
        """The runner started, its output read as it comes (Output): for a test that acts on what the
        runner says (its wait for --timing-after's file) instead of on a timer."""
        env = dict(os.environ, UNIT_JOBS="1")
        env.pop("UNIT_TIMEOUT", None)
        if env_extra:
            env.update(env_extra)
        cmd = [sys.executable, "-B", "-c", DRIVER, TESTS_DIR, self.tmp, json.dumps(list(timing)), "[]", *extra_args]
        p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, env=env,
                             start_new_session=True)
        self.addCleanup(lambda: p.poll() is None and os.killpg(p.pid, signal.SIGKILL))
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
                for tok in fh.read().split():
                    if tok.isdigit():
                        self.pids_to_clean.append(int(tok))

    def test_timeout_kills_process_group_and_continues(self):
        # 2 tests in a_hang_test vs 1 in b_fast_test ensures a_hang_test is scheduled first.
        self.write_test_file("a_hang_test.odin", ["hang_stubborn_one", "hang_stubborn_two"])
        self.write_test_file("b_fast_test.odin", ["fast_followup"])
        # (the fake hangs for good: the run ending at all is the timeout's kill; its 1 s, the sample's
        # 2 s and the kill's grace took over 12 s under load, so only a hang fails it)
        rc, out, secs = self.run_runner(env_extra={"UNIT_TIMEOUT": "1"}, outer_timeout=HANG)
        self._record_pids_for_cleanup()

        self.assertNotEqual(rc, 0, f"expected non-zero exit on timeout:\n{out}")
        self.assertIn("unit: TIMEOUT: a_hang_test after ", out)
        self.assertIn("hang_stubborn_one", out)
        self.assertIn("hang_stubborn_two", out)
        self.assertIn("rerun:", out)
        self.assertIn("does not identify which test hung", out)

        # Child AND grandchild (which ignored SIGTERM) must both be dead.
        pids_path = os.path.join(self.tmp, "pids.txt")
        self.assertTrue(os.path.exists(pids_path), f"hung fake binary never recorded pids:\n{out}")
        with open(pids_path) as fh:
            child_pid, grandchild_pid = map(int, fh.read().split())
        # Brief wait for OS process reaping after SIGKILL.
        deadline = time.monotonic() + 2.0
        while (pid_alive(child_pid) or pid_alive(grandchild_pid)) and time.monotonic() < deadline:
            time.sleep(0.05)
        self.assertFalse(pid_alive(child_pid), f"child pid {child_pid} still alive after timeout")
        self.assertFalse(pid_alive(grandchild_pid), f"grandchild pid {grandchild_pid} still alive after timeout")

        # On macOS with sample available, a non-empty stack sample should be captured.
        if sys.platform == "darwin" and shutil.which("sample"):
            sample_path = os.path.join(self.tmp, "build", "unit", "a_hang_test.sample.txt")
            self.assertTrue(os.path.exists(sample_path) and os.path.getsize(sample_path) > 0,
                            f"expected non-empty macOS sample at {sample_path}:\n{out}")
            self.assertIn("sample: build/unit/a_hang_test.sample.txt", out)

        # Runner must have continued and run b_fast_test.
        ran_path = os.path.join(self.tmp, "ran.txt")
        self.assertTrue(os.path.exists(ran_path), f"next file did not run after timeout:\n{out}")
        with open(ran_path) as fh:
            self.assertIn("fast_followup", fh.read())
        self.assertIn("1/3 tests ran", out)

    def test_fast_process_unaffected(self):
        self.write_test_file("fast_test.odin", ["fast_one", "fast_two"])
        rc, out, secs = self.run_runner(env_extra={"UNIT_TIMEOUT": "5"}, outer_timeout=12)
        self.assertEqual(rc, 0, f"fast test failed:\n{out}")
        self.assertLess(secs, 5)
        self.assertIn("unit: all passed", out)
        self.assertNotIn("TIMEOUT", out)

    def test_split_file_runs_in_parts(self):
        # a SPLIT file's tests dealt out over its parts, each its own process; every test counted
        self.write_test_file("big_test.odin", ["big_1", "big_2", "big_3", "big_4", "big_5"])
        self.write_test_file("small_test.odin", ["small_1"])
        rc, out, _ = self.run_runner(env_extra={"UNIT_TIMEOUT": "5", "UNIT_TEST_SPLIT": '{"big_test": 2}'})
        self.assertEqual(rc, 0, f"split run failed:\n{out}")
        self.assertIn("6/6 tests ran in 3 processes", out)
        with open(os.path.join(self.tmp, "ran.txt")) as fh:
            ran = sorted(fh.read().split())
        self.assertEqual(ran, ["big_1,big_3,big_5", "big_2,big_4", "small_1"])

    def test_transcript_area_file_runs_each_alone(self):
        # an area's transcript file (transcript_AREA_test) runs each test alone without being listed;
        # the areas are the core package's, so their stems are core/transcript_AREA_test
        self.write_test_file("transcript_bell_test.odin", ["cmd_a", "cmd_b", "cmd_c"])
        self.write_test_file("small_test.odin", ["small_1", "small_2"])
        rc, out, _ = self.run_runner(env_extra={"UNIT_TIMEOUT": "5", "UNIT_TEST_PREFIX": "core/"})
        self.assertEqual(rc, 0, f"area run failed:\n{out}")
        self.assertIn("5/5 tests ran in 4 processes", out)
        with open(os.path.join(self.tmp, "ran.txt")) as fh:
            ran = sorted(fh.read().split())
        self.assertEqual(ran, ["cmd_a", "cmd_b", "cmd_c", "small_1,small_2"])

    def test_per_test_file_runs_each_alone(self):
        # a PER_TEST file's tests each in a process of its own, however many; --only still picks one
        names = [f"script_{i}" for i in range(1, 11)]
        self.write_test_file("script_test.odin", names)
        self.write_test_file("small_test.odin", ["small_1", "small_2"])
        env = {"UNIT_TIMEOUT": "5", "UNIT_TEST_PER_TEST": '["script_test"]'}
        rc, out, _ = self.run_runner(env_extra=env)
        self.assertEqual(rc, 0, f"per-test run failed:\n{out}")
        self.assertIn("12/12 tests ran in 11 processes", out)
        with open(os.path.join(self.tmp, "ran.txt")) as fh:
            ran = sorted(fh.read().split())
        self.assertEqual(ran, sorted(names + ["small_1,small_2"]))
        os.remove(os.path.join(self.tmp, "ran.txt"))
        rc, out, _ = self.run_runner(env_extra=env, extra_args=["--only", "script_7"])
        self.assertEqual(rc, 0, f"--only run failed:\n{out}")
        self.assertIn("1/1 tests ran in 1 process", out)
        with open(os.path.join(self.tmp, "ran.txt")) as fh:
            self.assertEqual(fh.read().split(), ["script_7"])

    def test_per_test_names_a_missing_file(self):
        self.write_test_file("small_test.odin", ["small_1"])
        rc, out, _ = self.run_runner(env_extra={"UNIT_TEST_PER_TEST": '["gone_test"]'})
        self.assertNotEqual(rc, 0)
        self.assertIn("gone_test is listed in SPLIT or PER_TEST", out)

    def test_split_names_a_missing_file(self):
        self.write_test_file("small_test.odin", ["small_1"])
        rc, out, _ = self.run_runner(env_extra={"UNIT_TEST_SPLIT": '{"gone_test": 2}'})
        self.assertNotEqual(rc, 0)
        self.assertIn("gone_test is listed in SPLIT or PER_TEST", out)

    def test_timing_waits_for_timing_after_file(self):
        # --timing-after: the timing group starts only once the file exists (build.sh's other jobs done)
        self.write_test_file("fast_test.odin", ["fast_one"])
        self.write_test_file("perf_test.odin", ["timing_one"])
        # The file is made once the runner says it waits for it (not on a timer: under load the runner
        # reached its timing phase after the timer had fired, and never waited); the timing test must
        # not have run until then, and must run after
        flag = os.path.join(self.tmp, "checks-done")
        p, out = self.start_runner(timing=["timing_one"], extra_args=["--timing-after", flag],
                                   env_extra={"UNIT_TIMEOUT": "5"})
        self.assertTrue(out.wait_for("the timing tests wait for " + flag), f"never waited for the file:\n{out.text()}")
        # still waiting (it cannot go on without the file): the summary counts a wait of 0.1 s or more
        # from before that line, so this one is at least 0.2 s
        time.sleep(0.2)
        self.assertIn("fast_one", self.ran())
        self.assertNotIn("timing_one", self.ran(), f"the timing group ran before the file existed:\n{out.text()}")
        open(flag, "w").close()
        self.assertTrue(out.wait_end(), f"runner still running after the file existed:\n{out.text()}")
        self.assertEqual(p.wait(HANG), 0, f"run failed:\n{out.text()}")
        self.assertIn("timing_one", self.ran())
        self.assertIn("waiting for the other jobs", out.text())
        self.assertIn("2/2 tests ran", out.text())

    def test_split_deals_by_cost(self):
        # the costliest tests spread over the parts, not dealt round robin; file order within a part
        self.write_test_file("big_test.odin", ["big_1", "big_2", "big_3", "big_4", "big_5", "big_6"])
        rc, out, _ = self.run_runner(env_extra={
            "UNIT_TIMEOUT": "5", "UNIT_TEST_SPLIT": '{"big_test": 2}',
            "UNIT_TEST_COSTS": '{"big_1": 3, "big_3": 3, "big_2": 1}',
        })
        self.assertEqual(rc, 0, f"split run failed:\n{out}")
        with open(os.path.join(self.tmp, "ran.txt")) as fh:
            ran = sorted(fh.read().split())
        self.assertEqual(ran, ["big_1,big_2", "big_3,big_4,big_5,big_6"])

    def test_timing_after_gives_up_after_timeout(self):
        self.write_test_file("fast_test.odin", ["fast_one"])
        self.write_test_file("perf_test.odin", ["timing_one"])
        rc, out, secs = self.run_runner(
            timing=["timing_one"], extra_args=["--timing-after", os.path.join(self.tmp, "never")],
            env_extra={"UNIT_TIMEOUT": "5", "UNIT_TEST_TIMING_AFTER_TIMEOUT": "1"}, outer_timeout=HANG)
        self.assertEqual(rc, 0, f"run failed:\n{out}")
        self.assertIn("the timing tests wait for", out)
        self.assertIn("gave up waiting", out)
        # the timing group ran after it gave up, not before
        self.assertLess(out.index("gave up waiting"), out.index("2/2 tests ran"))
        with open(os.path.join(self.tmp, "ran.txt")) as fh:
            self.assertEqual(fh.read().split(), ["fast_one", "timing_one"])

    def test_timing_after_stops_when_orphaned(self):
        # build.sh killed (SIGKILL: no trap): unit.py must not wait for its file forever. As in
        # build.sh, a job subshell sits between them and outlives the shell: unit.py's parent stays
        # alive, so it watches the shell named by --timing-after-pid ($$, the main shell's pid)
        self.write_test_file("fast_test.odin", ["fast_one"])
        self.write_test_file("perf_test.odin", ["timing_one"])
        log = os.path.join(self.tmp, "orphan.log")
        # (its own give-up far past HANG: only the shell's going can end the wait in time)
        env = dict(os.environ, UNIT_JOBS="1", UNIT_TIMEOUT="5", UNIT_TEST_TIMING_AFTER_TIMEOUT="600")
        # the shell starts a job subshell running the runner, then exits once the test makes $0.go:
        # after the runner said it waits (not after a fixed sleep), so the wait is what ends
        sh = subprocess.Popen(["sh", "-c", '( "$@" --timing-after-pid $$ >"$0" 2>&1 & echo $! > "$0.pid"; wait ) & '
                               'while [ ! -e "$0.go" ]; do sleep 0.05; done', log,
                               sys.executable, "-B", "-c", DRIVER, TESTS_DIR, self.tmp, '["timing_one"]', "[]",
                               "--timing-after", os.path.join(self.tmp, "never")], env=env)
        self.addCleanup(lambda: sh.poll() is None and sh.kill())

        def read(path):
            try:
                with open(path) as fh:
                    return fh.read()
            except FileNotFoundError:
                return ""
        deadline = time.monotonic() + HANG
        while not ("the timing tests wait for" in read(log) and read(log + ".pid").strip()) \
                and time.monotonic() < deadline:
            if read(log + ".pid").strip() and not pid_alive(int(read(log + ".pid"))):
                break  # it ended without waiting
            time.sleep(0.05)
        out = read(log)
        self.assertIn("the timing tests wait for", out, "the runner never waited for the file")
        pid = int(read(log + ".pid"))
        self.pids_to_clean.append(pid)
        # its parent still runs: it waits
        self.assertTrue(pid_alive(pid), f"unit.py ended before the shell did:\n{out}")
        open(log + ".go", "w").close()
        sh.wait(HANG)
        deadline = time.monotonic() + HANG
        while pid_alive(pid) and time.monotonic() < deadline:
            time.sleep(0.05)
        out = read(log)
        self.assertFalse(pid_alive(pid), f"unit.py still waiting after its parent left:\n{out}")
        self.assertIn("the process that started tests/unit.py is gone", out)
        self.assertNotIn("timing_one", self.ran())

    def test_timing_phase_enforces_timeout(self):
        self.write_test_file("fast_test.odin", ["fast_one"])
        self.write_test_file("perf_test.odin", ["hang_timing_one"])
        rc, out, secs = self.run_runner(
            timing=["hang_timing_one"],
            env_extra={"UNIT_TIMEOUT": "1", **self.no_sample()},
            outer_timeout=HANG,  # (the fake hangs for good: ending at all is the timeout's kill)
        )
        self._record_pids_for_cleanup()
        self.assertNotEqual(rc, 0, f"expected non-zero exit on timing timeout:\n{out}")
        self.assertIn("unit: TIMEOUT: timing after ", out)
        self.assertIn("hang_timing_one", out)
        pids_path = os.path.join(self.tmp, "pids.txt")
        self.assertTrue(os.path.exists(pids_path))
        with open(pids_path) as fh:
            child_pid, grandchild_pid = map(int, fh.read().split())
        deadline = time.monotonic() + 2.0
        while (pid_alive(child_pid) or pid_alive(grandchild_pid)) and time.monotonic() < deadline:
            time.sleep(0.05)
        self.assertFalse(pid_alive(child_pid))
        self.assertFalse(pid_alive(grandchild_pid))
        # Both members of this group obey SIGTERM. The token sweep would also kill them
        # if the group kill failed, but would report them as leaks.
        self.assertNotIn("unit: LEAK: timing:", out)

    def test_invalid_timeout_rejected(self):
        self.write_test_file("fast_test.odin", ["fast_one"])
        for env_val, args in (("0", ()), ("-5", ()), ("bogus", ()), (None, ("--timeout", "0"))):
            extra_env = {"UNIT_TIMEOUT": env_val} if env_val is not None else None
            rc, out, _ = self.run_runner(extra_args=args, env_extra=extra_env, outer_timeout=10)
            self.assertNotEqual(rc, 0, f"expected error for env={env_val!r} args={args!r}:\n{out}")

    def test_package_option_validated(self):
        self.write_test_file("fast_test.odin", ["fast_one"])
        rc, out, _ = self.run_runner(extra_args=("--package", "src/nope"), outer_timeout=10)
        self.assertNotEqual(rc, 0, out)
        self.assertIn("unknown package", out)
        rc, out, _ = self.run_runner(extra_args=("--package", "src"), outer_timeout=10)
        self.assertNotEqual(rc, 0, out)
        self.assertIn("--package is for --build-only", out)

    def _assert_signal_cleans_up(self, sig, test_name):
        self.write_test_file("a_hang_test.odin", [test_name])
        env = dict(os.environ, UNIT_JOBS="1", UNIT_TIMEOUT="30")
        cmd = [
            sys.executable, "-B", "-c", DRIVER,
            TESTS_DIR, self.tmp, "[]", "[]",
        ]
        p = subprocess.Popen(
            cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            text=True, env=env, start_new_session=True,
        )
        pids_path = os.path.join(self.tmp, "pids.txt")
        try:
            deadline = time.monotonic() + 5.0
            while not os.path.exists(pids_path) and time.monotonic() < deadline:
                if p.poll() is not None:
                    break
                time.sleep(0.05)
            self.assertTrue(os.path.exists(pids_path), "fake hung test never started")
            with open(pids_path) as fh:
                child_pid, grandchild_pid = map(int, fh.read().split())
            self.pids_to_clean.extend([child_pid, grandchild_pid])
            self.assertTrue(pid_alive(child_pid), "child should be alive before signal")
            self.assertTrue(pid_alive(grandchild_pid), "grandchild should be alive before signal")

            # Signal ONLY the runner PID (not its process group): the runner must clean up its
            # detached start_new_session child groups itself.
            t0 = time.monotonic()
            os.kill(p.pid, sig)
            if "stubborn" in test_name:
                # A second signal during the SIGTERM->SIGKILL grace period must not skip SIGKILL.
                time.sleep(0.3)
                try:
                    os.kill(p.pid, sig)
                except ProcessLookupError:
                    pass
            try:
                out, _ = p.communicate(timeout=8)
            except subprocess.TimeoutExpired:
                os.killpg(p.pid, signal.SIGKILL)
                out, _ = p.communicate()
                self.fail(f"runner did not exit promptly after {sig.name}:\n{out}")
            secs = time.monotonic() - t0
            self.assertEqual(p.returncode, 128 + int(sig), f"expected exit {128 + int(sig)} on {sig.name}:\n{out}")
            self.assertLess(secs, 8, f"runner cleanup after {sig.name} took {secs:.1f}s:\n{out}")

            wait_dead = time.monotonic() + 2.0
            while (pid_alive(child_pid) or pid_alive(grandchild_pid)) and time.monotonic() < wait_dead:
                time.sleep(0.05)
            self.assertFalse(pid_alive(child_pid), f"child pid {child_pid} survived runner {sig.name}")
            self.assertFalse(pid_alive(grandchild_pid), f"grandchild pid {grandchild_pid} survived runner {sig.name}")
        finally:
            if p.poll() is None:
                try:
                    os.killpg(p.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                p.wait()

    def test_sigterm_to_runner_cleans_up_children(self):
        self._assert_signal_cleans_up(signal.SIGTERM, "hang_stubborn_term")

    def test_sigint_to_runner_cleans_up_children(self):
        self._assert_signal_cleans_up(signal.SIGINT, "hang_int")

    def test_leaked_child_reported_and_cleaned_up(self):
        self.write_test_file("a_leak_test.odin", ["leak_background_sleep"])
        self.write_test_file("b_fast_test.odin", ["fast_followup"])
        rc, out, secs = self.run_runner(env_extra={"UNIT_TIMEOUT": "10"}, outer_timeout=12)
        self._record_pids_for_cleanup()

        self.assertNotEqual(rc, 0, f"expected non-zero exit on leaked child:\n{out}")
        self.assertLess(secs, 10, f"leak handling took too long ({secs:.1f}s):\n{out}")

        pids_path = os.path.join(self.tmp, "pids.txt")
        self.assertTrue(os.path.exists(pids_path), f"leaking fake binary never recorded pids:\n{out}")
        with open(pids_path) as fh:
            _child_pid, leaked_pid = map(int, fh.read().split())

        self.assertIn("unit: LEAK: a_leak_test", out)
        self.assertIn(str(leaked_pid), out)
        self.assertIn("sleep", out)
        self.assertIn("a_leak_test (LEAK)", out)

        deadline = time.monotonic() + 2.0
        while pid_alive(leaked_pid) and time.monotonic() < deadline:
            time.sleep(0.05)
        self.assertFalse(pid_alive(leaked_pid), f"leaked sleep pid {leaked_pid} still alive after cleanup")

        ran_path = os.path.join(self.tmp, "ran.txt")
        self.assertTrue(os.path.exists(ran_path), f"next file did not run after leak:\n{out}")
        with open(ran_path) as fh:
            self.assertIn("fast_followup", fh.read())

    def test_leaked_pgroup_child_reported_and_cleaned_up(self):
        self.write_test_file("a_pgroup_leak_test.odin", ["leak_pgroup_sleep"])
        self.write_test_file("b_fast_test.odin", ["fast_followup"])
        rc, out, secs = self.run_runner(env_extra={"UNIT_TIMEOUT": "10"}, outer_timeout=12)
        self._record_pids_for_cleanup()

        self.assertNotEqual(rc, 0, f"expected non-zero exit on SETPGROUP leak:\n{out}")
        self.assertLess(secs, 10, f"leak handling took too long ({secs:.1f}s):\n{out}")

        pids_path = os.path.join(self.tmp, "pids.txt")
        self.assertTrue(os.path.exists(pids_path), f"leaking fake binary never recorded pids:\n{out}")
        with open(pids_path) as fh:
            _child_pid, leaked_pid = map(int, fh.read().split())

        self.assertIn("unit: LEAK: a_pgroup_leak_test", out)
        self.assertIn(str(leaked_pid), out)
        self.assertIn("sleep", out)
        self.assertIn("a_pgroup_leak_test (LEAK)", out)

        deadline = time.monotonic() + 2.0
        while pid_alive(leaked_pid) and time.monotonic() < deadline:
            time.sleep(0.05)
        self.assertFalse(pid_alive(leaked_pid), f"leaked SETPGROUP sleep pid {leaked_pid} still alive after cleanup")

    def test_leaked_setsid_child_reported_and_cleaned_up(self):
        self.write_test_file("a_setsid_leak_test.odin", ["leak_setsid_sleep"])
        self.write_test_file("b_fast_test.odin", ["fast_followup"])
        rc, out, secs = self.run_runner(env_extra={"UNIT_TIMEOUT": "10"}, outer_timeout=12)
        self._record_pids_for_cleanup()

        self.assertNotEqual(rc, 0, f"expected non-zero exit on setsid leak:\n{out}")
        self.assertLess(secs, 10, f"leak handling took too long ({secs:.1f}s):\n{out}")

        pids_path = os.path.join(self.tmp, "pids.txt")
        self.assertTrue(os.path.exists(pids_path), f"leaking fake binary never recorded pids:\n{out}")
        with open(pids_path) as fh:
            _child_pid, leaked_pid = map(int, fh.read().split())

        self.assertIn("unit: LEAK: a_setsid_leak_test", out)
        self.assertIn(str(leaked_pid), out)
        self.assertIn("a_setsid_leak_test (LEAK)", out)
        # Never dump the process's environment into leak output.
        self.assertNotIn("DECKHAND_UNIT_CHUNK=", out)

        deadline = time.monotonic() + 2.0
        while pid_alive(leaked_pid) and time.monotonic() < deadline:
            time.sleep(0.05)
        self.assertFalse(pid_alive(leaked_pid), f"leaked setsid pid {leaked_pid} still alive after cleanup")

        ran_path = os.path.join(self.tmp, "ran.txt")
        self.assertTrue(os.path.exists(ran_path), f"next file did not run after setsid leak:\n{out}")
        with open(ran_path) as fh:
            self.assertIn("fast_followup", fh.read())

    def test_timeout_reports_and_stops_setsid_child(self):
        self.write_test_file("a_hang_setsid_test.odin", ["hang_setsid_one", "hang_setsid_two"])
        self.write_test_file("b_fast_test.odin", ["fast_followup"])
        # (the fake hangs for good: the run ending at all is the timeout's kill)
        rc, out, secs = self.run_runner(extra_args=("--timeout", "1"), env_extra=self.no_sample(), outer_timeout=HANG)
        self._record_pids_for_cleanup()

        self.assertNotEqual(rc, 0, f"expected non-zero exit on setsid hang timeout:\n{out}")

        pids_path = os.path.join(self.tmp, "pids.txt")
        self.assertTrue(os.path.exists(pids_path), f"hung setsid fake binary never recorded pids:\n{out}")
        with open(pids_path) as fh:
            child_pid, setsid_pid = map(int, fh.read().split())

        self.assertIn("unit: TIMEOUT: a_hang_setsid_test after ", out)
        self.assertIn("unit: LEAK: a_hang_setsid_test", out)
        self.assertIn(str(setsid_pid), out)
        self.assertNotIn("DECKHAND_UNIT_CHUNK=", out)

        deadline = time.monotonic() + 2.0
        while (pid_alive(child_pid) or pid_alive(setsid_pid)) and time.monotonic() < deadline:
            time.sleep(0.05)
        self.assertFalse(pid_alive(child_pid), f"hung child pid {child_pid} still alive after timeout")
        self.assertFalse(pid_alive(setsid_pid), f"detached setsid pid {setsid_pid} still alive after timeout")

        ran_path = os.path.join(self.tmp, "ran.txt")
        self.assertTrue(os.path.exists(ran_path), f"next file did not run after timeout:\n{out}")
        with open(ran_path) as fh:
            self.assertIn("fast_followup", fh.read())

    def test_spawn_guard_failure_prints_rerun_hint(self):
        self.write_test_file("a_guard_test.odin", ["guard_fail_one", "guard_fail_two"])
        rc, out, _ = self.run_runner(env_extra={"UNIT_TIMEOUT": "10"}, outer_timeout=12)
        self.assertNotEqual(rc, 0, f"expected non-zero exit on spawn guard failure:\n{out}")
        self.assertIn("unit-test spawn guard names the spawning function, not the test", out)
        self.assertIn("guard_fail_one guard_fail_two", out)
        self.assertIn("--no-build --only", out)

    def test_batch_sweep_runs_once_for_clean_chunks(self):
        for i in range(5):
            self.write_test_file(f"clean_{i}_test.odin", [f"clean_{i}_one"])
        count_driver = """
import json, sys
tests_dir, repo = sys.argv[1:3]
sys.path.insert(0, tests_dir)
import unit
unit.ROOT = repo
unit.PACKAGES = [("src", "build/fake-test-bin", "")]
unit.TIMING = []
unit.ALONE = []
unit.SPLIT = {}
unit.PER_TEST = []
unit.TEST_COSTS = {}
calls = []
orig = unit.find_all_chunk_leaks
def counted(chunks_meta, pgid_sid_meta=None):
    meta = list(chunks_meta)
    calls.append(len(meta))
    return orig(meta, pgid_sid_meta=pgid_sid_meta)
unit.find_all_chunk_leaks = counted
sys.argv = ["tests/unit.py", "--no-build", "-j", "2"]
try:
    unit.main()
finally:
    print(f"SWEEP_CALLS={json.dumps(calls)}", flush=True)
"""
        env = dict(os.environ, UNIT_TIMEOUT="10")
        p = subprocess.run(
            [sys.executable, "-B", "-c", count_driver, TESTS_DIR, self.tmp],
            capture_output=True, text=True, env=env, timeout=15,
        )
        self.assertEqual(p.returncode, 0, f"clean batch failed:\n{p.stdout}\n{p.stderr}")
        if sys.platform == "darwin":
            self.assertIn("SWEEP_CALLS=[5]", p.stdout, f"expected single batch sweep of 5 chunks:\n{p.stdout}")

    def test_periodic_sweep_catches_short_lived_setsid_leak(self):
        # Fast chunk exits immediately leaving a 1.5 s setsid orphan while a 2.5 s chunk runs.
        # Periodic sweeping (0.4 s interval) must catch and kill the short-lived orphan before the
        # slow chunk finishes (a final-only sweep after 2.5 s would miss it).
        self.write_test_file("a_fast_leak_test.odin", ["leak_setsid_short_one"])
        self.write_test_file("b_slow_test.odin", ["slow_one", "slow_two"])
        sweep_driver = """
import sys
tests_dir, repo = sys.argv[1:3]
sys.path.insert(0, tests_dir)
import unit
unit.ROOT = repo
unit.PACKAGES = [("src", "build/fake-test-bin", "")]
unit.TIMING = []
unit.ALONE = []
unit.SPLIT = {}
unit.PER_TEST = []
unit.TEST_COSTS = {}
unit.SWEEP_INTERVAL_S = 0.4
sys.argv = ["tests/unit.py", "--no-build", "-j", "2"]
unit.main()
"""
        env = dict(os.environ, UNIT_TIMEOUT="10")
        p = subprocess.run(
            [sys.executable, "-B", "-c", sweep_driver, TESTS_DIR, self.tmp],
            capture_output=True, text=True, env=env, timeout=15,
        )
        out = p.stdout + p.stderr
        self._record_pids_for_cleanup()
        self.assertNotEqual(p.returncode, 0, f"expected periodic sweep to catch short-lived setsid leak:\n{out}")
        pids_path = os.path.join(self.tmp, "pids.txt")
        self.assertTrue(os.path.exists(pids_path), f"leaking chunk never wrote pids:\n{out}")
        with open(pids_path) as fh:
            _child_pid, leaked_pid = map(int, fh.read().split())
        self.assertIn("unit: LEAK: a_fast_leak_test", out)
        self.assertIn(str(leaked_pid), out)
        self.assertIn("unit: FAILED: a_fast_leak_test (LEAK)", out)
        self.assertNotIn("b_slow_test (LEAK)", out)
        deadline = time.monotonic() + 2.0
        while pid_alive(leaked_pid) and time.monotonic() < deadline:
            time.sleep(0.05)
        self.assertFalse(pid_alive(leaked_pid), f"leaked short-lived setsid pid {leaked_pid} still alive")

    def test_batch_sweep_matches_token_only(self):
        sys.path.insert(0, TESTS_DIR)
        import unit
        # Spawn a session leader that forks a child (same pgid/sid, NO matching token) and exits,
        # so leader_pid is dead (not reused) while the child still carries pgid == sid == leader_pid.
        env_clean = {k: v for k, v in os.environ.items() if k != "DECKHAND_UNIT_CHUNK"}
        launcher = subprocess.Popen(
            [
                sys.executable, "-c",
                "import os, subprocess; p = subprocess.Popen(['sleep', '30']); print(os.getpid(), p.pid, flush=True)",
            ],
            env=env_clean, stdout=subprocess.PIPE, text=True, start_new_session=True,
        )
        line = launcher.stdout.readline().strip()
        launcher.stdout.close()
        launcher.wait(timeout=5)
        dead_leader_pid, pgid_child_pid = map(int, line.split())
        self.pids_to_clean.append(pgid_child_pid)
        token = f"unit-test-tok-{os.getpid()}-{time.monotonic_ns()}"
        # Use Python (not SIP-protected /bin/sleep) so ps -E exposes DECKHAND_UNIT_CHUNK on macOS.
        p_tagged = subprocess.Popen(
            [sys.executable, "-c", "import time; time.sleep(30)"],
            env=dict(env_clean, DECKHAND_UNIT_CHUNK=token),
            start_new_session=True,
        )
        self.pids_to_clean.append(p_tagged.pid)
        try:
            # Token-only batch sweep (pgid_sid_meta=None, as used for retired older chunks):
            # MUST NOT match pgid_child_pid by pgid/sid.
            got_batch = unit.find_all_chunk_leaks(
                [("reused_pid_chunk", dead_leader_pid, "nonexistent-token-xyz")],
            )
            self.assertEqual(got_batch, {}, f"token-only batch sweep matched by pgid/sid: {got_batch}")
            # Fresh/immediate scan (pgid_sid_meta set): DOES catch pgid_child_pid.
            imm = [("imm_chunk", dead_leader_pid, "nonexistent-token-xyz")]
            got_imm = unit.find_all_chunk_leaks(imm, pgid_sid_meta=imm)
            self.assertIn(pgid_child_pid, [pid for pid, _ in got_imm.get("imm_chunk", [])])
            # Token-only batch sweep with tagged token: matches ONLY p_tagged under tagged_chunk.
            got_tagged = unit.find_all_chunk_leaks(
                [("other_chunk", dead_leader_pid, "nonexistent-token-xyz"), ("tagged_chunk", 99999999, token)],
            )
            self.assertIn("tagged_chunk", got_tagged)
            self.assertNotIn("other_chunk", got_tagged)
            self.assertIn(p_tagged.pid, [pid for pid, _ in got_tagged["tagged_chunk"]])
        finally:
            kill_pid(pgid_child_pid)
            p_tagged.kill()
            p_tagged.wait()

    def test_batch_sweep_attributes_setsid_leak_to_exact_chunk(self):
        self.write_test_file("a_clean_test.odin", ["clean_a"])
        self.write_test_file("b_setsid_leak_test.odin", ["leak_setsid_middle"])
        self.write_test_file("c_clean_test.odin", ["clean_c"])
        rc, out, secs = self.run_runner(env_extra={"UNIT_JOBS": "3", "UNIT_TIMEOUT": "10"}, outer_timeout=12)
        self._record_pids_for_cleanup()
        self.assertNotEqual(rc, 0, f"expected failure on middle setsid leak:\n{out}")
        self.assertLess(secs, 10)
        pids_path = os.path.join(self.tmp, "pids.txt")
        self.assertTrue(os.path.exists(pids_path))
        with open(pids_path) as fh:
            _child_pid, leaked_pid = map(int, fh.read().split())
        self.assertIn("unit: LEAK: b_setsid_leak_test", out)
        self.assertIn("unit: FAILED: b_setsid_leak_test (LEAK)", out)
        self.assertNotIn("a_clean_test (LEAK)", out)
        self.assertNotIn("c_clean_test (LEAK)", out)
        deadline = time.monotonic() + 2.0
        while pid_alive(leaked_pid) and time.monotonic() < deadline:
            time.sleep(0.05)
        self.assertFalse(pid_alive(leaked_pid), f"leaked setsid pid {leaked_pid} still alive")

    def test_assign_shards_balances_by_duration_weight(self):
        sys.path.insert(0, TESTS_DIR)
        import unit
        # Heavy chunks with few tests (which count-based sharding would dump on one shard)
        # alongside light chunks with many tests.
        chunks = {
            "holder_client_test": ["t1"],
            "changes_test": ["t2"],
            "socket_test": ["t3"],
            "codex_test": ["t4"],
            "light_many_a": [f"a{i}" for i in range(15)],
            "light_many_b": [f"b{i}" for i in range(15)],
        }
        bins_a = unit.assign_shards(chunks, 2, timing_weight=unit.TIMING_WEIGHT)
        bins_b = unit.assign_shards(chunks, 2, timing_weight=unit.TIMING_WEIGHT)
        self.assertEqual(bins_a, bins_b)
        flat = bins_a[0] + bins_a[1]
        self.assertEqual(sorted(flat), sorted(chunks.keys()))
        w0 = unit.TIMING_WEIGHT + sum(unit.chunk_weight(c, chunks[c]) for c in bins_a[0])
        w1 = sum(unit.chunk_weight(c, chunks[c]) for c in bins_a[1])
        self.assertLess(abs(w0 - w1), 5.0, f"shards unbalanced: shard1={w0:.1f}s shard2={w1:.1f}s bins={bins_a}")


if __name__ == "__main__":
    unittest.main()
