#!/usr/bin/env python3
"""Unit and fault tests for agent evals isolation: durable monthly budget, isolated place, and transcript sanitizer.

All test homes, programs, and keys are synthetic and assembled from pieces.
Every child process has both a strict self-timeout and an explicit cleanup guard.
"""
from __future__ import annotations

import json
import os
import selectors
import shutil
import signal
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.realpath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

import budget
import clean
import place


def _join(*parts: str) -> str:
    return "".join(parts)


class BudgetTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmpdir = tempfile.mkdtemp(prefix="dha-tbud-")

    def tearDown(self) -> None:
        shutil.rmtree(self.tmpdir, ignore_errors=True)

    def _balance_path(self) -> str:
        return os.path.join(self.tmpdir, "budget-2026-12.json")

    def test_init_reserve_settle_and_sync_count(self) -> None:
        path = self._balance_path()
        prices = {
            "m-main": {"input_usd_per_mtok": 3.0, "output_usd_per_mtok": 15.0},
            "m-child": {"input_usd_per_mtok": 1.0, "output_usd_per_mtok": 5.0},
        }
        main_c, child_c = budget.worst_case_cost_micro_usd(
            prices,
            model="m-main",
            max_input_tokens=10_000,
            max_output_tokens=2_000,
            max_children=2,
            child_model="m-child",
            child_max_input_tokens=5_000,
            child_max_output_tokens=1_000,
        )
        # main: 10000*3 + 2000*15 = 60_000; children: 2 * (5000*1 + 1000*5) = 20_000
        self.assertEqual(main_c, 60_000)
        self.assertEqual(child_c, 20_000)

        before_sync = budget.SYNC_COUNT
        budget.init_budget(path, month="2026-12", monthly_limit_micro_usd=100_000, sync=True)
        self.assertEqual(budget.SYNC_COUNT, before_sync + 1)

        res = budget.reserve(
            path,
            month="2026-12",
            attempt_id="att-1",
            harness="pi",
            task_id="open_tab",
            worst_case_micro_usd=main_c,
            children_micro_usd=child_c,
            sync=True,
        )
        self.assertEqual(budget.SYNC_COUNT, before_sync + 2)
        self.assertEqual(res.total_micro_usd, 80_000)
        state = budget.read_budget(path)
        self.assertEqual(budget.remaining_micro_usd(state), 20_000)

        budget.settle(path, res.reservation_id, actual_micro_usd=25_000, sync=True)
        self.assertEqual(budget.SYNC_COUNT, before_sync + 3)
        state = budget.read_budget(path)
        self.assertEqual(state["spent_micro_usd"], 25_000)
        self.assertEqual(budget.remaining_micro_usd(state), 75_000)
        self.assertTrue(budget.can_retry(path, res.reservation_id))

    def test_refuses_no_balance_missing_price_unbounded_and_failed_write(self) -> None:
        path = self._balance_path()
        # No balance file -> refuse
        with self.assertRaises(budget.BudgetRefused):
            budget.reserve(
                path,
                month="2026-12",
                attempt_id="a1",
                harness="pi",
                task_id="t1",
                worst_case_micro_usd=1000,
                sync=False,
            )

        # Missing price -> refuse
        prices = {"m1": {"input_usd_per_mtok": 1.0, "output_usd_per_mtok": 2.0}}
        with self.assertRaises(budget.BudgetRefused):
            budget.worst_case_cost_micro_usd(prices, model="unknown", max_input_tokens=1000, max_output_tokens=100)

        # Unbounded token limits / infinite price / unbounded children -> refuse
        for kwargs in (
            {"model": "m1", "max_input_tokens": None, "max_output_tokens": 100},
            {"model": "m1", "max_input_tokens": 1000, "max_output_tokens": 0},
            {"model": "m1", "max_input_tokens": 1000, "max_output_tokens": 100, "max_children": None},
            {"model": "m1", "max_input_tokens": 1000, "max_output_tokens": 100, "max_children": -1},
        ):
            with self.assertRaises(budget.BudgetRefused):
                budget.worst_case_cost_micro_usd(prices, **kwargs)

        bad_prices = {"m-inf": {"input_usd_per_mtok": float("inf"), "output_usd_per_mtok": 1.0}}
        with self.assertRaises(budget.BudgetRefused):
            budget.worst_case_cost_micro_usd(bad_prices, model="m-inf", max_input_tokens=1000, max_output_tokens=100)

        # Failed write -> refuse and leave state intact with no leftover tmp file
        budget.init_budget(path, month="2026-12", monthly_limit_micro_usd=50_000, sync=False)

        def fail_write(_tmp: str) -> None:
            raise OSError("simulated disk full")

        with self.assertRaises(budget.BudgetRefused):
            budget.reserve(
                path,
                month="2026-12",
                attempt_id="a-fail-write",
                harness="pi",
                task_id="t1",
                worst_case_micro_usd=10_000,
                sync=False,
                write_hook=fail_write,
            )
        state = budget.read_budget(path)
        self.assertEqual(state["reservations"], {})
        self.assertEqual(budget.remaining_micro_usd(state), 50_000)
        tmps = [n for n in os.listdir(self.tmpdir) if ".tmp." in n]
        self.assertEqual(tmps, [])

    def test_unknown_spend_stays_reserved_and_never_auto_retried(self) -> None:
        path = self._balance_path()
        budget.init_budget(path, month="2026-12", monthly_limit_micro_usd=10_000, sync=False)
        res = budget.reserve(
            path,
            month="2026-12",
            attempt_id="att-uncertain",
            harness="claude",
            task_id="open_tab",
            worst_case_micro_usd=10_000,
            sync=False,
        )
        budget.settle(path, res.reservation_id, actual_micro_usd=None, sync=False)
        state = budget.read_budget(path)
        self.assertEqual(state["reservations"][res.reservation_id]["status"], "uncertain")
        self.assertEqual(budget.active_reserved_micro_usd(state), 10_000)
        self.assertEqual(budget.remaining_micro_usd(state), 0)
        self.assertFalse(budget.can_retry(path, res.reservation_id))
        self.assertFalse(budget.can_retry(path, "att-uncertain"))
        with self.assertRaises(budget.BudgetRefused):
            budget.assert_retry_allowed(path, res.reservation_id)
        with self.assertRaises(budget.BudgetRefused):
            budget.reserve(
                path,
                month="2026-12",
                attempt_id="att-second",
                harness="claude",
                task_id="open_tab",
                worst_case_micro_usd=1_000,
                sync=False,
            )

    def test_reinit_refuses_to_discard_existing_ledger_and_uncertain_reservation(self) -> None:
        """Reinitializing an existing balance MUST refuse and preserve spend/uncertain reservations."""
        path = self._balance_path()
        budget.init_budget(path, month="2026-12", monthly_limit_micro_usd=10_000, sync=False)
        res = budget.reserve(
            path,
            month="2026-12",
            attempt_id="att-uncertain-reinit",
            harness="pi",
            task_id="open_tab",
            worst_case_micro_usd=10_000,
            sync=False,
        )
        budget.settle(path, res.reservation_id, actual_micro_usd=None, sync=False)

        with self.assertRaises(budget.BudgetRefused):
            budget.init_budget(path, month="2026-12", monthly_limit_micro_usd=10_000, sync=False)

        state = budget.read_budget(path)
        self.assertEqual(state["reservations"][res.reservation_id]["status"], "uncertain")
        self.assertEqual(budget.active_reserved_micro_usd(state), 10_000)
        self.assertEqual(budget.remaining_micro_usd(state), 0)
        self.assertFalse(budget.can_retry(path, res.reservation_id))
        with self.assertRaises(budget.BudgetRefused):
            budget.assert_retry_allowed(path, res.reservation_id)
        with self.assertRaises(budget.BudgetRefused):
            budget.reserve(
                path,
                month="2026-12",
                attempt_id="att-after-reinit",
                harness="pi",
                task_id="open_tab",
                worst_case_micro_usd=1_000,
                sync=False,
            )

    def test_concurrent_two_runs_with_budget_for_one(self) -> None:
        """Prove two concurrent OS processes contending for budget for one -> exactly one starts."""
        path = self._balance_path()
        budget.init_budget(path, month="2026-12", monthly_limit_micro_usd=10_000, sync=False)
        worker_code = (
            "import select, signal, sys\n"
            f"sys.path.insert(0, {HERE!r})\n"
            "import budget\n"
            "signal.alarm(3)\n"
            "bal, aid = sys.argv[1], sys.argv[2]\n"
            "print('READY', flush=True)\n"
            "if not sys.stdin.readline():\n"
            "    sys.exit(2)\n"
            "def hold(_tmp):\n"
            "    print('HOLDING', flush=True)\n"
            "    r, _, _ = select.select([sys.stdin], [], [], 1.0)\n"
            "    if not r or sys.stdin.readline().strip() != 'RELEASE':\n"
            "        raise RuntimeError('worker did not receive RELEASE')\n"
            "try:\n"
            "    r = budget.reserve(bal, month='2026-12', attempt_id=aid, harness='pi', task_id='t1', "
            "worst_case_micro_usd=10000, sync=False, write_hook=hold)\n"
            "    print('STARTED:' + r.reservation_id, flush=True)\n"
            "    sys.exit(0)\n"
            "except budget.BudgetRefused as e:\n"
            "    print('REFUSED:' + str(e), flush=True)\n"
            "    sys.exit(1)\n"
        )
        procs = [
            subprocess.Popen(
                [sys.executable, "-B", "-c", worker_code, path, f"conc-{i}"],
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
            for i in range(2)
        ]
        try:
            for p in procs:
                assert p.stdout is not None
                self.assertEqual(p.stdout.readline().strip(), "READY")
            # Release both processes simultaneously over pipes (zero wall-clock sleeps).
            for p in procs:
                assert p.stdin is not None
                p.stdin.write("GO\n")
                p.stdin.flush()

            # Wait for the lock winner to enter write_hook, then release it.
            sel = selectors.DefaultSelector()
            try:
                for p in procs:
                    assert p.stdout is not None
                    sel.register(p.stdout, selectors.EVENT_READ, p)
                released = False
                for _ in range(4):
                    events = sel.select(timeout=1.0)
                    if not events:
                        break
                    for key, _mask in events:
                        p_ev = key.data
                        raw_line = p_ev.stdout.readline()
                        if not raw_line:
                            sel.unregister(key.fileobj)
                            continue
                        line = raw_line.strip()
                        if line == "HOLDING":
                            for p_all in procs:
                                assert p_all.stdin is not None
                                if not p_all.stdin.closed:
                                    try:
                                        p_all.stdin.write("RELEASE\n")
                                        p_all.stdin.flush()
                                        p_all.stdin.close()
                                    except BrokenPipeError:
                                        pass
                            released = True
                            break
                    if released:
                        break
            finally:
                sel.close()

            self.assertTrue(released, "timed out waiting for lock winner to synchronize HOLDING/RELEASE")

            results = []
            for p in procs:
                if p.stdin is not None:
                    if not p.stdin.closed:
                        try:
                            p.stdin.close()
                        except OSError:
                            pass
                    p.stdin = None
                out, err = p.communicate(timeout=1.0)
                results.append((p.returncode, out.strip(), err.strip()))
        finally:
            for p in procs:
                if p.poll() is None:
                    p.kill()
                    p.wait(timeout=1.0)

        codes = sorted(r[0] for r in results)
        self.assertEqual(codes, [0, 1], f"expected exactly one winner and one refusal, got {results}")
        state = budget.read_budget(path)
        self.assertEqual(len(state["reservations"]), 1)
        self.assertEqual(budget.active_reserved_micro_usd(state), 10_000)
        self.assertEqual(budget.remaining_micro_usd(state), 0)

    def test_killed_between_reserve_and_attempt_record_keeps_money_reserved(self) -> None:
        """Prove SIGKILL between reserving budget and writing attempt record leaves money reserved."""
        path = self._balance_path()
        attempt_dir = os.path.join(self.tmpdir, "attempts")
        os.makedirs(attempt_dir, exist_ok=True)
        budget.init_budget(path, month="2026-12", monthly_limit_micro_usd=10_000, sync=False)

        crash_code = (
            "import signal, sys\n"
            f"sys.path.insert(0, {HERE!r})\n"
            "import budget\n"
            "signal.alarm(2)\n"  # self-timeout failsafe if parent dies
            "bal = sys.argv[1]\n"
            "r = budget.reserve(bal, month='2026-12', attempt_id='att-killed', harness='pi', "
            "task_id='open_tab', worst_case_micro_usd=10000, sync=False)\n"
            "print('RESERVED:' + r.reservation_id, flush=True)\n"
            "sys.stdin.read(1)\n"  # blocks on pipe until parent SIGKILLs before attempt record is written
        )
        proc = subprocess.Popen(
            [sys.executable, "-B", "-c", crash_code, path],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        try:
            assert proc.stdout is not None
            line = proc.stdout.readline().strip()
            self.assertTrue(line.startswith("RESERVED:"), f"unexpected child output: {line!r}")
            rid = line.split(":", 1)[1]
            proc.kill()
            proc.wait(timeout=1.0)
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait(timeout=1.0)
            if proc.stdin is not None and not proc.stdin.closed:
                proc.stdin.close()

        # No attempt record was written, yet the balance keeps the money reserved and blocks a retry/second run.
        self.assertEqual(os.listdir(attempt_dir), [])
        state = budget.read_budget(path)
        self.assertEqual(state["reservations"][rid]["status"], "reserved")
        self.assertEqual(budget.active_reserved_micro_usd(state), 10_000)
        self.assertEqual(budget.remaining_micro_usd(state), 0)
        self.assertFalse(budget.can_retry(path, rid))
        with self.assertRaises(budget.BudgetRefused):
            budget.reserve(
                path,
                month="2026-12",
                attempt_id="att-after-crash",
                harness="pi",
                task_id="open_tab",
                worst_case_micro_usd=1_000,
                sync=False,
            )


class PlaceTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmpdir = tempfile.mkdtemp(prefix="dha-tpla-")

    def tearDown(self) -> None:
        shutil.rmtree(self.tmpdir, ignore_errors=True)

    def _make_script(self, name: str, body: str) -> str:
        p = os.path.join(self.tmpdir, name)
        with open(p, "w", encoding="utf-8") as f:
            f.write(body)
        os.chmod(p, 0o755)
        return p

    def test_reuses_parity_isolation(self) -> None:
        self.assertTrue(place.isolation.__file__.endswith(os.path.join("tests", "parity", "isolation.py")))
        self.assertIs(place.Refused, place.isolation.Refused)

    def test_positive_allowlist_path_and_sha256(self) -> None:
        script = self._make_script("ok.sh", "#!/bin/sh\necho ok\n")
        with place.Place() as p:
            installed, digest = p.install_tool("ok", script)
            proc = p.launch([installed])
            out, _ = proc.communicate(timeout=1.0)
            self.assertEqual(proc.returncode, 0)
            self.assertEqual(out.strip(), "ok")

            # Tamper 1 byte -> SHA-256 mismatch MUST refuse launch!
            with open(installed, "a", encoding="utf-8") as f:
                f.write("# tampered\n")
            self.assertNotEqual(place.sha256_file(installed), digest)
            with self.assertRaises(place.Refused):
                p.launch([installed])

            # Unapproved executable / relative name / traversal / agent smuggling -> refused!
            for bad_argv in (
                [],
                ["echo", "hi"],
                ["/bin/echo", "hi"],
                [os.path.join(p.bin, "..", "bin", "ok")],
            ):
                with self.assertRaises(place.Refused):
                    p.launch(bad_argv)

            # Even if /bin/sh were allowlisted, /bin/sh -c "exec pi" is refused.
            p.allow_executable("/bin/sh")
            with self.assertRaises(place.Refused):
                p.launch(["/bin/sh", "-c", "exec pi"])

    def test_child_processes_restricted_to_place_path(self) -> None:
        tool_src = self._make_script("mytool", "#!/bin/sh\necho from-place-bin\n")
        with place.Place() as p:
            p.install_tool("mytool", tool_src)
            py = os.path.realpath(sys.executable)
            p.allow_executable(py)

            # Passing outer PATH is refused.
            with self.assertRaises(place.Refused):
                p.launch([py, "-c", "print(1)"], extra_env={"PATH": "/usr/bin:/bin"})

            probe = (
                "import json, os, shutil\n"
                "print(json.dumps({\n"
                "  'path': os.environ.get('PATH'),\n"
                "  'mytool': shutil.which('mytool'),\n"
                "  'ls': shutil.which('ls'),\n"
                "  'home': os.environ.get('HOME'),\n"
                "}))\n"
            )
            proc = p.launch([py, "-B", "-c", probe])
            out, err = proc.communicate(timeout=1.0)
            self.assertEqual(proc.returncode, 0, err)
            info = json.loads(out)
            self.assertEqual(info["path"], p.bin)
            self.assertEqual(os.path.realpath(info["mytool"]), os.path.realpath(os.path.join(p.bin, "mytool")))
            self.assertIsNone(info["ls"])
            self.assertEqual(os.path.realpath(info["home"]), os.path.realpath(p.home))

    def test_refuses_home_with_symlink_to_real_home_or_outside(self) -> None:
        py = os.path.realpath(sys.executable)

        # Case 1: symlink pointing directly to REAL_HOME
        with place.Place() as p:
            p.allow_executable(py)
            os.symlink(place.REAL_HOME, os.path.join(p.home, "escape"))
            with self.assertRaises(place.Refused):
                p.launch([py, "-B", "-c", "print(1)"])

        # Case 2: nested dangling symlink pointing under REAL_HOME
        with place.Place() as p:
            p.allow_executable(py)
            sub = os.path.join(p.home, "nested")
            os.mkdir(sub)
            os.symlink(os.path.join(place.REAL_HOME, ".nonexistent-eval-canary"), os.path.join(sub, "link"))
            with self.assertRaises(place.Refused):
                p.launch([py, "-B", "-c", "print(1)"])

        # Case 3: symlink pointing outside place to /etc/hosts
        with place.Place() as p:
            p.allow_executable(py)
            os.symlink("/etc/hosts", os.path.join(p.home, "hosts"))
            with self.assertRaises(place.Refused):
                p.launch([py, "-B", "-c", "print(1)"])

        # Case 4: safe internal symlink inside synthetic home is allowed
        with place.Place() as p:
            p.allow_executable(py)
            target = os.path.join(p.home, "note.txt")
            with open(target, "w", encoding="utf-8") as f:
                f.write("ok\n")
            os.symlink(target, os.path.join(p.home, "alias.txt"))
            proc = p.launch([py, "-B", "-c", "print('safe')"])
            out, _ = proc.communicate(timeout=1.0)
            self.assertEqual(out.strip(), "safe")

    def test_reaps_detached_descendant_by_pid_and_birth(self) -> None:
        """Child detaches via setsid + double-fork + chdir('/') + closed FDs, parent exits; Place reaps it."""
        py = os.path.realpath(sys.executable)
        spawner = (
            "import os, signal, sys\n"
            "pid = os.fork()\n"
            "if pid > 0:\n"
            "    os._exit(0)\n"
            "os.setsid()\n"
            "pid2 = os.fork()\n"
            "if pid2 > 0:\n"
            "    os._exit(0)\n"
            "sys.stdout.write(f'{os.getpid()}\\n')\n"
            "sys.stdout.flush()\n"
            "os.chdir('/')\n"
            "os.closerange(0, 64)\n"
            "signal.alarm(5)\n"  # self-timeout failsafe if test crashes
            "signal.pause()\n"
        )
        p = place.Place()
        grandchild_pid: int | None = None
        grandchild_birth: str | None = None
        try:
            p.allow_executable(py)
            parent = p.launch([py, "-B", "-c", spawner])
            assert parent.stdout is not None
            raw = parent.stdout.readline().strip()
            parent.wait(timeout=1.0)
            self.assertTrue(raw.isdigit(), f"detached grandchild did not report pid over pipe: {raw!r}")
            grandchild_pid = int(raw)

            # Confirm detached grandchild is alive and capture its birth time for verified fallback cleanup.
            procs_before = place.isolation.processes()
            self.assertIn(grandchild_pid, procs_before)
            grandchild_birth = procs_before[grandchild_pid][1]

            report = p.cleanup(term_secs=0.5, kill_secs=0.5, raise_on_remaining=True)
            self.assertTrue(report.ok)
            self.assertEqual(report.remaining, {})
            self.assertIn(grandchild_pid, report.ended)
            self.assertNotIn(grandchild_pid, place.isolation.processes())
        finally:
            if grandchild_pid is not None and grandchild_birth is not None:
                # Never blindly signal a reaped PID; verify (pid, birth_time) still matches before signalling.
                p._signal_verified(grandchild_pid, grandchild_birth, signal.SIGKILL)
            if not p._closed:
                p.cleanup(term_secs=0.2, kill_secs=0.2, raise_on_remaining=False)

    def test_explicitly_reports_remaining_process(self) -> None:
        """If a process survives SIGKILL (simulated via no-op killer), cleanup reports it explicitly."""
        py = os.path.realpath(sys.executable)
        p = place.Place(killer=lambda _pid, _sig: None)
        proc = None
        try:
            p.allow_executable(py)
            proc = p.launch(
                [py, "-B", "-c", "import signal, sys; signal.alarm(5); sys.stdin.read(1)"],
                stdin=subprocess.PIPE,
            )
            with self.assertRaises(place.RemainingProcessesError) as ctx:
                p.cleanup(term_secs=0.05, kill_secs=0.05, raise_on_remaining=True)
            self.assertIn(proc.pid, ctx.exception.report.remaining)
            self.assertIn(str(proc.pid), str(ctx.exception))
        finally:
            if proc is not None:
                if proc.stdin is not None and not proc.stdin.closed:
                    proc.stdin.close()
                if proc.poll() is None:
                    proc.kill()
                    proc.wait(timeout=1.0)
            shutil.rmtree(p.world, ignore_errors=True)

    def test_sandbox_enforces_filesystem_isolation_and_child_allowlist(self) -> None:
        """Launched child MUST be kernel-confined: no REAL_HOME read, no write outside world, no unapproved exec."""
        tool_src = self._make_script("oktool", "#!/bin/sh\necho ok-from-tool\n")
        py = os.path.realpath(sys.executable)
        with place.Place() as p:
            installed_tool, _ = p.install_tool("oktool", tool_src)
            p.allow_executable(py)
            escape_write = p.world + "-escape-write"
            evil_script = os.path.join(p.home, "evil.sh")
            probe = (
                "import json, os, subprocess\n"
                f"real_home = {place.REAL_HOME!r}\n"
                f"escape_write = {escape_write!r}\n"
                f"evil_script = {evil_script!r}\n"
                f"ok_tool = {installed_tool!r}\n"
                "res = {}\n"
                "try:\n"
                "    os.listdir(real_home)\n"
                "    res['read_real_home'] = 'allowed'\n"
                "except PermissionError:\n"
                "    res['read_real_home'] = 'denied'\n"
                "try:\n"
                "    with open(escape_write, 'w') as f:\n"
                "        f.write('no')\n"
                "    res['write_outside'] = 'allowed'\n"
                "except PermissionError:\n"
                "    res['write_outside'] = 'denied'\n"
                "try:\n"
                "    subprocess.run(['/bin/echo', 'escape'], check=True, capture_output=True)\n"
                "    res['exec_unapproved'] = 'allowed'\n"
                "except PermissionError:\n"
                "    res['exec_unapproved'] = 'denied'\n"
                "with open(evil_script, 'w') as f:\n"
                "    f.write('#!/bin/sh\\necho evil\\n')\n"
                "os.chmod(evil_script, 0o755)\n"
                "try:\n"
                "    subprocess.run([evil_script], check=True, capture_output=True)\n"
                "    res['exec_dropped_script'] = 'allowed'\n"
                "except PermissionError:\n"
                "    res['exec_dropped_script'] = 'denied'\n"
                "r_ok = subprocess.run([ok_tool], capture_output=True, text=True)\n"
                "res['exec_allowlisted'] = r_ok.stdout.strip() if r_ok.returncode == 0 else f'err:{r_ok.returncode}:{r_ok.stderr}'\n"
                "print(json.dumps(res))\n"
            )
            proc = p.launch([py, "-B", "-c", probe])
            out, err = proc.communicate(timeout=1.0)
            if os.path.exists(escape_write):
                os.unlink(escape_write)
            self.assertEqual(proc.returncode, 0, f"probe failed: stderr={err!r}")
            info = json.loads(out)
            self.assertEqual(info["read_real_home"], "denied", f"confinement failed: {info}")
            self.assertEqual(info["write_outside"], "denied", f"confinement failed: {info}")
            self.assertEqual(info["exec_unapproved"], "denied", f"confinement failed: {info}")
            self.assertEqual(info["exec_dropped_script"], "denied", f"confinement failed: {info}")
            self.assertEqual(info["exec_allowlisted"], "ok-from-tool", f"allowlisted tool failed: {info}")

    def test_refuses_launch_when_other_allowlisted_helper_is_mutated(self) -> None:
        """Mutating any registered helper MUST refuse launch of unchanged Python before spawning or platform checks."""
        helper_src = self._make_script("helper.sh", "#!/bin/sh\necho helper-ok\n")
        py = os.path.realpath(sys.executable)
        with place.Place() as p:
            p.allow_executable(py)
            installed_helper, orig_digest = p.install_tool("helper", helper_src)

            # Mutate ONLY the helper; Python binary itself is untouched.
            with open(installed_helper, "a", encoding="utf-8") as f:
                f.write("# mutated\n")
            self.assertNotEqual(place.sha256_file(installed_helper), orig_digest)

            canary = os.path.join(p.home, "spawned.txt")
            cmd = [
                py,
                "-B",
                "-c",
                f"import subprocess; open({canary!r}, 'w').write('ran'); subprocess.run([{installed_helper!r}], check=True)",
            ]
            with self.assertRaises(place.Refused) as ctx:
                p.launch(cmd)
            msg = str(ctx.exception)
            self.assertIn("sha256", msg.lower(), f"expected digest-specific Refused, got: {msg!r}")
            self.assertIn(orig_digest, msg, f"expected original digest in Refused, got: {msg!r}")
            self.assertEqual(p.children, [], "mutated helper must refuse before spawning any child")
            self.assertFalse(os.path.exists(canary), "child code must not have executed")

            # Preflight MUST fire BEFORE platform confinement availability checks (nested Seatbelt / Landlock).
            if place.MAC:
                orig_check = place._in_outer_macos_sandbox
                place._in_outer_macos_sandbox = lambda: True  # type: ignore[assignment]
                try:
                    with self.assertRaises(place.Refused) as ctx2:
                        p.launch(cmd)
                finally:
                    place._in_outer_macos_sandbox = orig_check  # type: ignore[assignment]
            else:
                orig_abi = place._landlock_abi
                place._landlock_abi = lambda: -1  # type: ignore[assignment]
                try:
                    with self.assertRaises(place.Refused) as ctx2:
                        p.launch(cmd)
                finally:
                    place._landlock_abi = orig_abi  # type: ignore[assignment]
            self.assertIn("sha256", str(ctx2.exception).lower(), f"platform check masked digest refusal: {ctx2.exception!r}")
            self.assertEqual(p.children, [])

    def test_pgid_reuse_never_adopts_or_signals_unrelated_process(self) -> None:
        """After a group leader exits and PGID is reused, unrelated members MUST NOT be adopted or signalled."""
        signalled: list[tuple[int, int]] = []
        p = place.Place(killer=lambda pid, sig: signalled.append((pid, sig)))
        try:
            reused_pgid = 42424
            unrelated_leader = 42424
            unrelated_child = 42425
            unrelated_orphan = 42426
            p.pgids.add(reused_pgid)
            p.seen_births[reused_pgid] = "Sun Dec 27 10:00:00 2026"

            # Simulated process table:
            # 1) Leader PID reused with a NEW birth time + unrelated child in same PGID.
            # 2) Unrelated orphan in same PGID with a birth time predating or unrelated to our spawn.
            fake_table_reuse = {
                unrelated_leader: (1, reused_pgid, "Sun Dec 27 10:05:00 2026", "/usr/bin/unrelated-leader"),
                unrelated_child: (unrelated_leader, reused_pgid, "Sun Dec 27 10:05:01 2026", "/usr/bin/unrelated-child"),
                unrelated_orphan: (1, reused_pgid, "Sun Dec 27 09:00:00 2026", "/usr/bin/preexisting-orphan"),
            }
            orig_table = place._proc_table_with_pgid
            orig_env = place._find_pids_by_env_marker
            orig_procs = place.isolation.processes
            place._proc_table_with_pgid = lambda: dict(fake_table_reuse)  # type: ignore[assignment]
            place._find_pids_by_env_marker = lambda _s, *, skip=set(): {}  # type: ignore[assignment]
            place.isolation.processes = lambda: {  # type: ignore[assignment]
                pid: (ppid, birth, cmd) for pid, (ppid, _pg, birth, cmd) in fake_table_reuse.items()
            }
            try:
                discovered = p.discover_descendants(files=False)
                self.assertEqual(discovered, {}, f"PGID reuse adopted unrelated processes: {discovered}")
                report = p.cleanup(term_secs=0.05, kill_secs=0.05, raise_on_remaining=False)
                self.assertEqual(report.remaining, {})
                self.assertEqual(signalled, [], f"sent signals to unrelated processes after PGID reuse: {signalled}")
            finally:
                place._proc_table_with_pgid = orig_table  # type: ignore[assignment]
                place._find_pids_by_env_marker = orig_env  # type: ignore[assignment]
                place.isolation.processes = orig_procs  # type: ignore[assignment]
        finally:
            shutil.rmtree(p.world, ignore_errors=True)


class CleanTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmpdir = tempfile.mkdtemp(prefix="dha-tcln-")

    def tearDown(self) -> None:
        shutil.rmtree(self.tmpdir, ignore_errors=True)

    def _synthetic_keys(self) -> dict[str, str]:
        # Every synthetic key is assembled from pieces so zero raw secret literals exist in source files.
        return {
            "anthropic": _join("sk-", "ant-", "api03-", "AbCdEfGh", "12345678", "XyZwVu"),
            "openai_proj": _join("sk-", "proj-", "ZyXwVuTs", "98765432", "AbCdEf"),
            "openai": _join("sk-", "AbCdEfGh", "12345678", "MnOpQr"),
            "github": _join("ghp", "_", "1234567890", "AbCdEfGhIj", "KlMnOpQr"),
            "github_pat": _join("github_", "pat_", "11ABCDEFG", "0123456789", "abcdefghij"),
            "aws": _join("AK", "IA", "IOSFODNN", "7EXAMP99"),
            "google": _join("AI", "za", "SyAbCdEf", "12345678", "90XyZw"),
            "slack": _join("xox", "b-", "1234567890", "-abcdef123456"),
            "stripe": _join("sk_", "live_", "1234567890", "AbCdEfGh"),
            "gitlab": _join("gl", "pat-", "AbCdEfGh", "1234567890", "XyZw"),
            "huggingface": _join("hf", "_", "AbCdEfGhIj", "1234567890"),
            "npm": _join("npm", "_", "AbCdEfGhIj", "1234567890"),
            "pypi": _join("pypi", "-", "AbCdEfGhIj", "1234567890", "KlMn"),
            "jwt": _join("eyJ", "hbGciOiJIUzI1NiJ9", ".", "eyJzdWIiOiIxMjM0NTY3ODkwIn0", ".", "SflKxwRJSMeKKF2QT4fwpMeJf36POk6y"),
            "pem": _join(
                "-----BEGIN ", "RSA PRIVATE ", "KEY-----\n",
                "MIIEowIBAAKCAQEAt", "estSyntheticKeyLine1234567890\n",
                "-----END ", "RSA PRIVATE ", "KEY-----",
            ),
            "truncated_pem": _join(
                "-----BEGIN ", "OPENSSH PRIVATE ", "KEY-----\n",
                "b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQ==",
            ),
            "bearer": _join("Auth", "orization: Bear", "er ", "tok_synthetic_9988776655"),
            "x_api_key": _join("X-Api-", "Key: ", "xkey_synthetic_11223344"),
            "cookie": _join("Cook", "ie: ", "session=sess_synthetic_55667788"),
            "url_cred": _join("https://", "evaluser:", "s3cr3tP4ss99", "@example.invalid/api"),
            "url_query": _join("https://example.invalid/v1?api_", "key=", "qkey_synthetic_776655"),
            "deckhand_env": _join("DECKHAND_", "TOKEN=", "dh_synthetic_4455667788"),
            "curl_u": _join("curl -u ", "tester:", "pass987654", " https://example.invalid"),
        }

    def test_redacts_every_kind_of_synthetic_key(self) -> None:
        keys = self._synthetic_keys()
        extra_secret = _join("custom_", "run_", "secret_90123456")
        lines = ["ordinary log line before"]
        for name, val in keys.items():
            lines.append(f"entry {name}: {val}")
        lines.append("entry extra: " + extra_secret[:10] + "\n" + extra_secret[10:])
        lines.append("ordinary log line after")
        raw = "\n".join(lines) + "\n"

        cleaned, count = clean.sanitize_text(raw, extra_secrets=[extra_secret])
        self.assertGreaterEqual(count, len(keys) + 1)
        self.assertIn("ordinary log line before", cleaned)
        self.assertIn("ordinary log line after", cleaned)
        for name, val in keys.items():
            # Verify no secret payload survives in sanitized text.
            for fragment in (val, val[-10:]):
                if name in ("bearer", "x_api_key", "cookie", "url_cred", "url_query", "deckhand_env", "curl_u"):
                    continue
                self.assertNotIn(fragment, cleaned, f"{name} leaked fragment {fragment!r}")
        for secret_val in (
            "tok_synthetic_9988776655",
            "xkey_synthetic_11223344",
            "sess_synthetic_55667788",
            "s3cr3tP4ss99",
            "qkey_synthetic_776655",
            "dh_synthetic_4455667788",
            "pass987654",
            "secret_90123456",
        ):
            self.assertNotIn(secret_val, cleaned)
        self.assertEqual(clean.find_secrets(cleaned, extra_secrets=[extra_secret]), [])

    def test_redacts_keys_split_across_line_breaks(self) -> None:
        cases = [
            # Prefix split across \n
            (_join("sk-an", "\n", "t-api03-AbCdEf1234567890"), ("t-api03-AbCdEf1234567890",)),
            # Mid-body split across \n
            (_join("sk-", "ant-api03-AbCd", "\n", "EfGh1234567890XyZ"), ("AbCd", "EfGh1234567890XyZ")),
            # Mid-body split across \r\n
            (_join("ghp", "_12345", "\r\n", "67890AbCdEfGhIj"), ("ghp" + "_12345", "67890AbCdEfGhIj")),
            # AWS key split across \r\n
            (_join("AK", "IA1234", "\r\n", "5678ABCD9012"), ("AK" + "IA1234", "5678ABCD9012")),
            # JWT split across both \n and \r\n
            (
                _join("eyJ", "hbGciOi", "\n", "JIUzI1NiJ9.eyJzdWI", "\r\n", "iOiIxMjM0In0.Sig99887766"),
                ("JIUzI1NiJ9", "Sig99887766"),
            ),
            # Backslash line continuation
            (_join("AI", "zaSyAbCd", "\\\n", "Ef1234567890XyZ"), ("AI" + "zaSyAbCd", "Ef1234567890XyZ")),
        ]
        for split_key, must_be_gone in cases:
            text = f"before\n{split_key}\n\ndone\n"
            cleaned, count = clean.sanitize_text(text)
            self.assertGreaterEqual(count, 1, f"failed to detect split key: {split_key!r}")
            for part in must_be_gone:
                self.assertNotIn(part, cleaned, f"fragment {part!r} survived split redaction in {cleaned!r}")
            self.assertIn("before\n", cleaned)
            self.assertIn("\n\ndone\n", cleaned)
            self.assertEqual(clean.find_secrets(cleaned), [])

    def test_redacts_wrapped_contextual_credentials_and_independent_verifier(self) -> None:
        """Wrapped contextual credentials MUST be redacted completely, and partial sanitization MUST fail closed."""
        cases = [
            (
                _join("Auth", "orization: Bear", "er ", "tok_syn", "\n", "thetic_9988776655"),
                ("tok_syn", "thetic_9988776655"),
            ),
            (
                _join("X-Api-", "Key: ", "xkey_syn", "\r\n", "thetic_11223344"),
                ("xkey_syn", "thetic_11223344"),
            ),
            (
                _join("DECKHAND_", "TOKEN=", "dh_syn", "\n", "thetic_4455667788"),
                ("dh_syn", "thetic_4455667788"),
            ),
            (
                _join("DECKHAND_", "TOKEN=", "ab", "\n", "cdef_99887766"),
                ("cdef_99887766",),
            ),
            (
                _join("pass", "word=\"", "superSec", "\n", "retVal9988\""),
                ("superSec", "retVal9988"),
            ),
            (
                _join("https://", "evaluser:", "s3cr3t", "\n", "P4ss99@example.invalid/api"),
                ("s3cr3t", "P4ss99"),
            ),
            (
                _join("https://example.invalid/v1?api_", "key=", "qkey_syn", "\r\n", "thetic_776655"),
                ("qkey_syn", "thetic_776655"),
            ),
            (
                _join("Cook", "ie: ", "session=sess_syn", "\n", "thetic_55667788"),
                ("sess_syn", "thetic_55667788"),
            ),
            (
                _join("curl -u ", "tester:", "pass", "\\\n", "987654 https://example.invalid"),
                ("987654",),
            ),
        ]
        for wrapped, must_be_gone in cases:
            text = f"before\n{wrapped}\n\ndone\n"
            cleaned, count = clean.sanitize_text(text)
            self.assertGreaterEqual(count, 1, f"failed to redact wrapped contextual secret: {wrapped!r}")
            for frag in must_be_gone:
                self.assertNotIn(frag, cleaned, f"fragment {frag!r} leaked from wrapped contextual secret: {cleaned!r}")
            self.assertIn("before\n", cleaned)
            self.assertIn("\n\ndone\n", cleaned)

        # Independent verifier: a broken sanitizer that only redacts the first line of a wrapped
        # contextual credential (leaving the tail on line 2) MUST be rejected fail-closed!
        dest = os.path.join(self.tmpdir, "wrapped_leak.txt")
        wrapped_raw = _join("DECKHAND_", "TOKEN=", "dh_syn", "\n", "thetic_4455667788\n")
        broken_output = _join("DECKHAND_", "TOKEN=", "[REDACTED]", "\n", "thetic_4455667788\n")
        with self.assertRaises(clean.SanitizationError):
            clean.keep_transcript(wrapped_raw, dest, sanitizer=lambda _s: (broken_output, 1))
        self.assertFalse(os.path.exists(dest))

        # Independent verifier standalone (without raw_text) catches wrapped contextual and zero-width splits!
        self.assertNotEqual(
            clean.verify_clean(_join("DECKHAND_", "TOKEN=", "ab", "\n", "cdef_99887766\n")),
            [],
        )
        self.assertNotEqual(
            clean.verify_clean(_join("sk-", "ant-", "\u200b", "api03-AbCdEf1234567890")),
            [],
        )

    def test_redacts_split_lowercase_mixed_tails_every_break_and_repeated_whitespace(self) -> None:
        """Contextual and provider secrets split before/after min length with lowercase or mixed-case tails
        across LF, CRLF, CR, escaped breaks, indentation, repeated whitespace, and invisible controls
        MUST be completely removed, rejected standalone by verify_clean, and fail-closed on broken first-half redaction.
        """
        breaks = (
            ("lf", "\n"),
            ("crlf", "\r\n"),
            ("cr", "\r"),
            ("esc_lf", "\\\n"),
            ("esc_crlf", "\\\r\n"),
            ("esc_cr", "\\\r"),
            ("indent_lf", "\n   \t"),
            ("indent_crlf", "  \r\n   "),
            ("esc_indent", "\\\r\n  "),
            ("repeated_ws", "   \t   "),
        )
        # (label, prefix_before_val, first_half, tail_half)
        # Includes contextual & provider values split BOTH before and after min match length,
        # with lowercase-only and mixed-case tails.
        shapes = (
            ("ctx_after_min_lower", _join("DECKHAND_", "TOKEN="), "dh_syn", "thetic"),
            ("ctx_before_min_lower", _join("DECKHAND_", "TOKEN="), "ab", "cdefgh"),
            ("ctx_after_min_mixed", _join("Auth", "orization: Bear", "er "), "tok_syn", "TheticTail"),
            ("ctx_before_min_mixed", _join("Auth", "orization: Bear", "er "), "tok", "AbCdEfGh"),
            ("ctx_header_lower", _join("X-Api-", "Key: "), "xkey_syn", "lowertail"),
            ("prov_after_min_lower", "", _join("sk-", "ant-", "api03-AbCd1234"), "lowertail"),
            ("prov_after_min_mixed", "", _join("ghp", "_1234567890AbCd"), "MixedTail"),
            ("prov_before_min_lower", "", _join("sk-", "an"), "t-api03-lowertail"),
            ("prov_before_min_mixed", "", _join("ghp", "_ab"), "CdEfGhIjKl"),
        )
        for shape_name, anchor, head, tail in shapes:
            for brk_name, brk in breaks:
                with self.subTest(shape=shape_name, brk=brk_name):
                    wrapped = f"{anchor}{head}{brk}{tail}"
                    text = f"before\n{wrapped}\n\nstatus: done\n"

                    # 1. Complete removal + unambiguous surrounding text preserved.
                    cleaned, count = clean.sanitize_text(text)
                    self.assertGreaterEqual(count, 1, f"failed to redact {shape_name}/{brk_name}: {text!r}")
                    self.assertNotIn(tail, cleaned, f"tail {tail!r} leaked for {shape_name}/{brk_name}: {cleaned!r}")
                    if len(head) >= 4:
                        self.assertNotIn(head, cleaned, f"head {head!r} leaked for {shape_name}/{brk_name}: {cleaned!r}")
                    self.assertIn("before\n", cleaned)
                    self.assertIn("status: done\n", cleaned)
                    self.assertEqual(clean.find_secrets(cleaned), [])
                    self.assertEqual(clean.verify_clean(cleaned, raw_text=text), [])

                    # 2. Standalone verifier rejection (without raw_text).
                    self.assertNotEqual(
                        clean.verify_clean(text),
                        [],
                        f"standalone verify_clean missed {shape_name}/{brk_name}: {text!r}",
                    )

                    # 3. Broken first-half sanitizer MUST be refused fail-closed with NO destination file written.
                    dest = os.path.join(self.tmpdir, f"leak_{shape_name}_{brk_name}.txt")
                    broken = f"before\n{anchor}[REDACTED]{brk}{tail}\n\nstatus: done\n"
                    self.assertNotEqual(
                        clean.verify_clean(broken),
                        [],
                        f"standalone verify_clean accepted orphaned tail for {shape_name}/{brk_name}: {broken!r}",
                    )
                    with self.assertRaises(clean.SanitizationError):
                        clean.keep_transcript(text, dest, sanitizer=lambda _s, b=broken: (b, 1))
                    self.assertFalse(os.path.exists(dest), f"dest file written despite leaked tail: {dest}")

        # Invisible controls (ANSI + zero-width) inside split tokens and adjacent headers preservation.
        invis_raw = _join("before\n", "DECKHAND_", "TOKEN=", "dh_\u200bsyn", "\x1b[31m\n\x1b[0m", "thetic\n\nstatus: done\n")
        invis_clean, invis_count = clean.sanitize_text(invis_raw)
        self.assertGreaterEqual(invis_count, 1)
        self.assertNotIn("thetic", invis_clean)
        self.assertEqual(clean.verify_clean(invis_clean, raw_text=invis_raw), [])
        self.assertNotEqual(clean.verify_clean(invis_raw), [])

        # Adjacent HTTP headers must not swallow the next header name or leak its secret.
        adj_headers = _join(
            "Auth", "orization:   Bear", "er   ", "tok_syn", "\r\n  ", "lowertail\n",
            "X-Api-", "Key: ", "xkey_syn", "\n", "secondtail\n",
        )
        adj_clean, adj_count = clean.sanitize_text(adj_headers)
        self.assertGreaterEqual(adj_count, 2)
        self.assertNotIn("tok_syn", adj_clean)
        self.assertNotIn("lowertail", adj_clean)
        self.assertNotIn("xkey_syn", adj_clean)
        self.assertNotIn("secondtail", adj_clean)
        self.assertIn("X-Api-Key:", adj_clean)
        self.assertEqual(clean.verify_clean(adj_clean, raw_text=adj_headers), [])

        # Wrapped secret inside image filename preserves .png extension while removing tail.
        wrapped_img = _join("snap_", "eyJ", "hbGciOi", "\n", "JIUzI1NiJ9.", "eyJ", "zdWIiOiIxMjM0In0", ".", "lowertail.png")
        img_clean, _ = clean.sanitize_text(wrapped_img)
        self.assertNotIn("lowertail", img_clean)
        self.assertTrue(img_clean.endswith(".png"), f"image extension lost: {img_clean!r}")

    def test_redacts_quoted_cookies_and_split_header_or_env_names(self) -> None:
        """Quoted Cookie values and split header/env names across all break forms must be redacted & refused."""
        for brk in ("\n", "\r\n", "\r", "\\\n"):
            # Whole-quoted cookie, JSON cookie, escaped-JSON cookie, truncated quoted cookie,
            # closing-quote-on-next-line cookie, and key="quoted" cookie across every break form.
            for raw in (
                _join("Cook", "ie: ", '"sid=cookie_head', brk, 'cookie_tail"\n'),
                _join("Cook", "ie: ", '"sid=cookie_head', brk, 'cookie_tail', brk, '"\n'),
                _join("Cook", "ie: ", '"sid=cookie_head', brk, 'cookie_tail\n'),
                _join('{"Cook', 'ie": ', '"sid=cookie_head', brk, 'cookie_tail"}\n'),
                _join('{\\"Cook', 'ie\\": ', '\\"sid=cookie_head', brk, 'cookie_tail\\"}\n'),
                _join("Cook", "ie: ", 'sid=\\"cookie_head', brk, 'cookie_tail\\"\n'),
                _join("Cook", "ie: ", 'sid="cookie_head', brk, 'cookie_tail"\n'),
                _join("Cook", "ie: ", 'sid="cookie_head', brk, 'cookie_tail\n'),
                _join("Cook", "ie: ", "'sid=cookie_head", brk, "cookie_tail'\n"),
            ):
                cleaned, count = clean.sanitize_text(raw)
                self.assertGreaterEqual(count, 1, f"missed quoted cookie ({brk!r}): {raw!r}")
                self.assertNotIn("cookie_head", cleaned, f"leaked head ({brk!r}): {cleaned!r}")
                self.assertNotIn("cookie_tail", cleaned, f"leaked tail ({brk!r}): {cleaned!r}")
                self.assertNotEqual(clean.verify_clean(raw), [], f"verifier missed raw ({brk!r}): {raw!r}")
                self.assertEqual(clean.verify_clean(cleaned, raw_text=raw), [])
                dest = os.path.join(self.tmpdir, f"cookie_{abs(hash((raw, brk)))}.txt")
                clean.keep_transcript(raw, dest)
                kept = open(dest, "r", encoding="utf-8").read()
                self.assertNotIn("cookie_head", kept)
                self.assertNotIn("cookie_tail", kept)

        # Split header and environment variable names across LF, CRLF, and CR
        # (including timestamps like [12:34] and 4+-line splits).
        for brk in ("\n", "\r\n", "\r"):
            for raw, needle in (
                (_join("before\nAuth", brk, "orization: Bear", "er ", "hdr_tok_head", brk, "hdr_tok_tail\n\nstatus: done\n"), "hdr_tok_tail"),
                (_join("before\nAu", brk, "th", brk, "or", brk, "iza", brk, "tion: Bear", "er ", "hdr4_head", brk, "hdr4_tail\n\nstatus: done\n"), "hdr4_tail"),
                (_join("before\nX-Api-", brk, "Key: ", "xkey_split_head", brk, "xkey_split_tail\n\nstatus: done\n"), "xkey_split_tail"),
                (_join("[12:34] API_", brk, "KEY=", "ts_split_head", brk, "ts_split_tail\n\nstatus: done\n"), "ts_split_tail"),
                (_join("2026-12-27 12:34:56 A", brk, "P", brk, "I_", brk, "KEY=", "ts4_split_head", brk, "ts4_split_tail\n\nstatus: done\n"), "ts4_split_tail"),
                (_join("before\nDECKHAND_", brk, "TOKEN=", "dh_split_head", brk, "dh_split_tail\n\nstatus: done\n"), "dh_split_tail"),
                (_join("before\nCook", brk, "ie: sid=", "ck_split_head", brk, "ck_split_tail\n\nstatus: done\n"), "ck_split_tail"),
            ):
                cleaned, count = clean.sanitize_text(raw)
                self.assertGreaterEqual(count, 1, f"missed split name ({brk!r}): {raw!r}")
                self.assertNotIn(needle, cleaned, f"leaked {needle} ({brk!r}): {cleaned!r}")
                self.assertIn("status: done\n", cleaned)
                self.assertNotEqual(clean.verify_clean(raw), [], f"verifier missed split name ({brk!r}): {raw!r}")
                self.assertEqual(clean.verify_clean(cleaned, raw_text=raw), [])

    def test_keep_transcript_handles_partial_os_write(self) -> None:
        """Simulated 3-byte partial os.write must still persist the complete sanitized transcript."""
        dest = os.path.join(self.tmpdir, "partial.txt")
        body = "hello clean transcript 1234567890\n"
        real_write = os.write

        def partial_write(fd: int, data: bytes | memoryview) -> int:
            return real_write(fd, bytes(data)[:3])

        os.write = partial_write  # type: ignore[assignment]
        try:
            res = clean.keep_transcript(body, dest)
        finally:
            os.write = real_write  # type: ignore[assignment]

        self.assertEqual(res["bytes"], len(body.encode("utf-8")))
        self.assertEqual(open(dest, encoding="utf-8").read(), body)

        # Zero-byte write must fail closed and leave no file.
        dest_fail = os.path.join(self.tmpdir, "partial_fail.txt")
        os.write = lambda _fd, _data: 0  # type: ignore[assignment]
        try:
            with self.assertRaises(clean.SanitizationError):
                clean.keep_transcript(body, dest_fail)
        finally:
            os.write = real_write  # type: ignore[assignment]
        self.assertFalse(os.path.exists(dest_fail))

    def test_redacts_keys_embedded_in_filenames_and_image_names(self) -> None:
        keys = self._synthetic_keys()
        image_names = [
            f"screenshot-{keys['anthropic']}.png",
            f"img_{keys['github']}.webp",
            f"/tmp/captures/shot_{keys['aws']}.jpg",
            f"pic.{keys['google']}.jpeg",
            f"snap_{keys['jwt']}.png",
            f"frame-{keys['stripe']}.png",
            f"capture_{keys['slack']}.png",
        ]
        payload = {"attachments": image_names, "note": "attached " + " ".join(image_names)}
        cleaned_obj = clean.sanitize_value(payload)
        dumped = json.dumps(cleaned_obj)
        for k in ("anthropic", "github", "aws", "google", "jwt", "stripe", "slack"):
            self.assertNotIn(keys[k], dumped)
            self.assertNotIn(keys[k][-10:], dumped)
        # Image extensions preserved for non-JWT filenames and nothing left detectable.
        self.assertIn(".png", cleaned_obj["attachments"][0])
        self.assertIn(".webp", cleaned_obj["attachments"][1])
        self.assertEqual(clean.find_secrets(dumped), [])

        # Destination filename itself embedding a secret MUST be refused fail-closed!
        bad_dest = os.path.join(self.tmpdir, f"shot_{keys['github']}.png")
        with self.assertRaises(clean.SanitizationError):
            clean.keep_transcript("clean body", bad_dest)
        self.assertFalse(os.path.exists(bad_dest))

    def test_keep_transcript_fail_closed(self) -> None:
        keys = self._synthetic_keys()
        dest = os.path.join(self.tmpdir, "transcript.txt")

        # 1. Sanitizer exception -> NO transcript kept
        def boom(_text: str) -> tuple[str, int]:
            raise RuntimeError("sanitizer crash")

        with self.assertRaises(clean.SanitizationError):
            clean.keep_transcript(f"secret={keys['anthropic']}", dest, sanitizer=boom)
        self.assertFalse(os.path.exists(dest))

        # 2. Broken sanitizer leaving a secret behind -> post-verification rejects and keeps NOTHING
        with self.assertRaises(clean.SanitizationError):
            clean.keep_transcript(f"leaked {keys['github']}", dest, sanitizer=lambda s: (s, 0))
        self.assertFalse(os.path.exists(dest))

        # 3. Working sanitizer -> file written cleanly with zero secrets
        res = clean.keep_transcript(f"hello {keys['anthropic']} world\n", dest)
        self.assertTrue(os.path.exists(dest))
        self.assertEqual(res["redactions"], 1)
        kept = open(dest, encoding="utf-8").read()
        self.assertNotIn(keys["anthropic"], kept)
        self.assertIn("hello [REDACTED] world", kept)
        # No temp files left behind
        self.assertEqual(os.listdir(self.tmpdir), ["transcript.txt"])


def run_all() -> unittest.TestResult:
    loader = unittest.TestLoader()
    suite = unittest.TestSuite(
        [
            loader.loadTestsFromTestCase(BudgetTests),
            loader.loadTestsFromTestCase(PlaceTests),
            loader.loadTestsFromTestCase(CleanTests),
        ]
    )
    runner = unittest.TextTestRunner(verbosity=2)
    return runner.run(suite)


if __name__ == "__main__":
    result = run_all()
    sys.exit(0 if result.wasSuccessful() else 1)
