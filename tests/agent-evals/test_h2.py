#!/usr/bin/env python3
"""Unit and fault tests for agent evals isolation: durable monthly budget, isolated place, and transcript sanitizer.

All test homes, programs, and keys are synthetic and assembled from pieces.
Every child process has both a strict self-timeout and an explicit cleanup guard.
"""
from __future__ import annotations

import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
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

    def test_concurrent_two_runs_with_budget_for_one(self) -> None:
        """Prove two concurrent OS processes contending for budget for one -> exactly one starts."""
        path = self._balance_path()
        budget.init_budget(path, month="2026-12", monthly_limit_micro_usd=10_000, sync=False)
        go_file = os.path.join(self.tmpdir, "go")
        worker_code = (
            "import os, sys, time\n"
            f"sys.path.insert(0, {HERE!r})\n"
            "import budget\n"
            "bal, go, aid = sys.argv[1], sys.argv[2], sys.argv[3]\n"
            "deadline = time.monotonic() + 5.0\n"
            "while not os.path.exists(go) and time.monotonic() < deadline:\n"
            "    time.sleep(0.005)\n"
            "def hold(_tmp):\n"
            "    time.sleep(0.15)\n"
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
                [sys.executable, "-B", "-c", worker_code, path, go_file, f"conc-{i}"],
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
            for i in range(2)
        ]
        try:
            time.sleep(0.05)
            with open(go_file, "w", encoding="utf-8") as f:
                f.write("go\n")
            results = []
            for p in procs:
                out, err = p.communicate(timeout=5.0)
                results.append((p.returncode, out.strip(), err.strip()))
        finally:
            for p in procs:
                if p.poll() is None:
                    p.kill()
                    p.wait()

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
            "import sys, time\n"
            f"sys.path.insert(0, {HERE!r})\n"
            "import budget\n"
            "bal = sys.argv[1]\n"
            "r = budget.reserve(bal, month='2026-12', attempt_id='att-killed', harness='pi', "
            "task_id='open_tab', worst_case_micro_usd=10000, sync=False)\n"
            "print('RESERVED:' + r.reservation_id, flush=True)\n"
            "time.sleep(5.0)\n"  # self-timeout; parent SIGKILLs before attempt record is written
        )
        proc = subprocess.Popen(
            [sys.executable, "-B", "-c", crash_code, path],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        try:
            assert proc.stdout is not None
            line = proc.stdout.readline().strip()
            self.assertTrue(line.startswith("RESERVED:"), f"unexpected child output: {line!r}")
            rid = line.split(":", 1)[1]
            os.kill(proc.pid, signal.SIGKILL)
            proc.wait(timeout=3.0)
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()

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
            out, _ = proc.communicate(timeout=3.0)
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
            out, err = proc.communicate(timeout=3.0)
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
            out, _ = proc.communicate(timeout=3.0)
            self.assertEqual(out.strip(), "safe")

    def test_reaps_detached_descendant_by_pid_and_birth(self) -> None:
        """Child detaches via setsid + double-fork + chdir('/') + closed FDs, parent exits; Place reaps it."""
        py = os.path.realpath(sys.executable)
        spawner = (
            "import os, sys, time\n"
            "pid_file = sys.argv[1]\n"
            "pid = os.fork()\n"
            "if pid > 0:\n"
            "    os._exit(0)\n"
            "os.setsid()\n"
            "pid2 = os.fork()\n"
            "if pid2 > 0:\n"
            "    os._exit(0)\n"
            "with open(pid_file, 'w', encoding='utf-8') as f:\n"
            "    f.write(str(os.getpid()))\n"
            "    f.flush()\n"
            "os.chdir('/')\n"
            "os.closerange(0, 64)\n"
            "time.sleep(15.0)\n"  # self-timeout so it can never outlive a crashed test
        )
        p = place.Place()
        grandchild_pid = None
        try:
            p.allow_executable(py)
            pid_file = os.path.join(p.tmp, "grandchild.pid")
            parent = p.launch([py, "-B", "-c", spawner, pid_file])
            parent.wait(timeout=3.0)

            deadline = time.monotonic() + 3.0
            while time.monotonic() < deadline:
                if os.path.exists(pid_file):
                    raw = open(pid_file, encoding="utf-8").read().strip()
                    if raw.isdigit():
                        grandchild_pid = int(raw)
                        break
                time.sleep(0.02)
            self.assertIsNotNone(grandchild_pid, "detached grandchild did not record its pid")
            assert grandchild_pid is not None

            # Confirm detached grandchild is alive and orphaned (not a direct child of parent).
            procs_before = place.isolation.processes()
            self.assertIn(grandchild_pid, procs_before)

            report = p.cleanup(term_secs=1.5, kill_secs=1.5, raise_on_remaining=True)
            self.assertTrue(report.ok)
            self.assertEqual(report.remaining, {})
            self.assertIn(grandchild_pid, report.ended)
            self.assertNotIn(grandchild_pid, place.isolation.processes())
        finally:
            if grandchild_pid is not None:
                try:
                    os.kill(grandchild_pid, signal.SIGKILL)
                except OSError:
                    pass
            if not p._closed:
                p.cleanup(raise_on_remaining=False)

    def test_explicitly_reports_remaining_process(self) -> None:
        """If a process survives SIGKILL (simulated via no-op killer), cleanup reports it explicitly."""
        py = os.path.realpath(sys.executable)
        p = place.Place(killer=lambda _pid, _sig: None)
        proc = None
        try:
            p.allow_executable(py)
            proc = p.launch([py, "-B", "-c", "import time; time.sleep(5.0)"])
            with self.assertRaises(place.RemainingProcessesError) as ctx:
                p.cleanup(term_secs=0.05, kill_secs=0.05, raise_on_remaining=True)
            self.assertIn(proc.pid, ctx.exception.report.remaining)
            self.assertIn(str(proc.pid), str(ctx.exception))
        finally:
            if proc is not None and proc.poll() is None:
                try:
                    os.kill(proc.pid, signal.SIGKILL)
                except OSError:
                    pass
                proc.wait(timeout=2.0)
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
            (_join("sk-ant-api03-AbCd", "\n", "EfGh1234567890XyZ"), ("AbCd", "EfGh1234567890XyZ")),
            # Mid-body split across \r\n
            (_join("ghp_12345", "\r\n", "67890AbCdEfGhIj"), ("ghp_12345", "67890AbCdEfGhIj")),
            # AWS key split across \r\n
            (_join("AKIA1234", "\r\n", "5678ABCD9012"), ("AKIA1234", "5678ABCD9012")),
            # JWT split across both \n and \r\n
            (
                _join("eyJhbGciOi", "\n", "JIUzI1NiJ9.eyJzdWI", "\r\n", "iOiIxMjM0In0.Sig99887766"),
                ("JIUzI1NiJ9", "Sig99887766"),
            ),
            # Backslash line continuation
            (_join("AIzaSyAbCd", "\\\n", "Ef1234567890XyZ"), ("AIzaSyAbCd", "Ef1234567890XyZ")),
        ]
        for split_key, must_be_gone in cases:
            text = f"before\n{split_key}\ndone\n"
            cleaned, count = clean.sanitize_text(text)
            self.assertGreaterEqual(count, 1, f"failed to detect split key: {split_key!r}")
            for part in must_be_gone:
                self.assertNotIn(part, cleaned, f"fragment {part!r} survived split redaction in {cleaned!r}")
            self.assertIn("before\n", cleaned)
            self.assertIn("\ndone\n", cleaned)
            self.assertEqual(clean.find_secrets(cleaned), [])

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
