#!/usr/bin/env python3
"""Unit tests for tests/memory_bench.py (synthetic benchmark + --metrics-report).
Run with python3 -B tests/memory_bench_test.py -q or python3 -m unittest tests/memory_bench_test.py."""

from __future__ import annotations

from datetime import datetime, timezone
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

TESTS_DIR = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, TESTS_DIR)
import memory_bench as mb  # noqa: E402


def _iso(ts: float) -> str:
    return datetime.fromtimestamp(ts, tz=timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


class MemoryBenchMetricsReportTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="dh-mem-bench-test-"))

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def _run_cli(self, *args: str, env_override: dict[str, str] | None = None) -> subprocess.CompletedProcess:
        env = dict(os.environ)
        if env_override:
            env.update(env_override)
        return subprocess.run(
            [sys.executable, "-B", str(Path(TESTS_DIR) / "memory_bench.py"), *args],
            capture_output=True,
            text=True,
            env=env,
            check=False,
        )

    def test_default_synthetic_mode_unchanged(self):
        proc = self._run_cli()
        self.assertEqual(proc.returncode, 0, proc.stderr)
        payload = json.loads(proc.stdout)
        self.assertEqual(payload["mode"], "synthetic")
        self.assertGreaterEqual(payload["recall_at_5"], 0.90)
        self.assertGreaterEqual(payload["mrr"], 0.80)

    def test_default_metrics_path_resolution(self):
        fake_home = self.tmp / "home"
        fake_home.mkdir()

        p_env = mb.default_metrics_path(platform="darwin", env={"DECKHAND_DATA_DIR": "/tmp/custom-dh"}, home=fake_home)
        self.assertEqual(p_env, Path("/tmp/custom-dh/memory-metrics.jsonl"))

        p_mac = mb.default_metrics_path(platform="darwin", env={}, home=fake_home)
        self.assertEqual(
            p_mac,
            fake_home / "Library" / "Application Support" / "Deckhand" / "memory-metrics.jsonl",
        )

        # Legacy macOS pi-desk fallback when Deckhand metrics file does not exist.
        legacy = fake_home / "Library" / "Application Support" / "pi-desk" / "memory-metrics.jsonl"
        legacy.parent.mkdir(parents=True)
        legacy.write_text("{}\n", encoding="utf-8")
        p_mac_legacy = mb.default_metrics_path(platform="darwin", env={}, home=fake_home)
        self.assertEqual(p_mac_legacy, legacy)

        # Linux always uses ~/.local/share/deckhand and ignores $XDG_DATA_HOME (matching src/core/platform.odin).
        p_linux = mb.default_metrics_path(platform="linux", env={}, home=fake_home)
        self.assertEqual(
            p_linux,
            fake_home / ".local" / "share" / "deckhand" / "memory-metrics.jsonl",
        )
        p_xdg_ignored = mb.default_metrics_path(
            platform="linux", env={"XDG_DATA_HOME": "/tmp/xdg-data"}, home=fake_home
        )
        self.assertEqual(
            p_xdg_ignored,
            fake_home / ".local" / "share" / "deckhand" / "memory-metrics.jsonl",
        )

    def test_missing_file_exits_zero_gracefully(self):
        missing = self.tmp / "does-not-exist" / "memory-metrics.jsonl"
        proc = self._run_cli("--metrics-report", "--metrics-file", str(missing))
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("No memory metrics found", proc.stdout)

        proc_json = self._run_cli("--metrics-report", "--metrics-file", str(missing), "--json")
        self.assertEqual(proc_json.returncode, 0, proc_json.stderr)
        data = json.loads(proc_json.stdout)
        self.assertEqual(data["mode"], "metrics_report")
        self.assertFalse(data["found"])
        self.assertEqual(data["entries_parsed"], 0)
        self.assertEqual(data["windows"]["7d"]["searches"], 0)
        self.assertEqual(data["windows"]["30d"]["searches"], 0)

    def test_empty_and_malformed_lines_handled_gracefully(self):
        mfile = self.tmp / "memory-metrics.jsonl"
        mfile.write_text(
            "\nnot json at all\n[1, 2, 3]\n{\"op\":\"search\"}\n{\"ts\":\"bad-date\",\"op\":\"search\"}\n",
            encoding="utf-8",
        )
        rep = mb.collect_metrics_report(mfile, now_ts=1_796_000_000)
        self.assertTrue(rep["found"])
        self.assertEqual(rep["entries_parsed"], 0)
        self.assertEqual(rep["malformed_lines"], 4)
        self.assertIn("No memory metrics found", mb.format_metrics_report(rep))

    def test_7d_and_30d_windows_percentiles_and_rotation_truncation(self):
        now = 1_796_000_000.0
        mfile = self.tmp / "memory-metrics.jsonl"
        rot = self.tmp / "memory-metrics.jsonl.1"

        # Rotated .1 file: earliest entry is 12 days ago (so 30d IS truncated, 7d is NOT truncated!).
        rot_lines = [
            json.dumps({"ts": _iso(now - 12 * 86400), "op": "search", "hits": 3, "zero_hit": False, "latency_ms": 40}),
            json.dumps({"ts": _iso(now - 10 * 86400), "op": "search", "hits": 0, "zero_hit": True, "latency_ms": 80}),
            json.dumps({"ts": _iso(now - 10 * 86400), "op": "open", "found": True, "latency_ms": 5}),
            json.dumps({"ts": _iso(now - 9 * 86400), "op": "read_session", "found": True, "latency_ms": 60}),
            json.dumps({"ts": _iso(now - 9 * 86400), "op": "query", "ok": True, "latency_ms": 90}),
        ]
        rot.write_text("\n".join(rot_lines) + "\n", encoding="utf-8")

        # Active file: 4 searches in last 7d (1 zero-hit, latencies 10, 20, 30, 100),
        # 2 found opens + 1 not-found open (ignored in opens count), 2 read_session, 2 query,
        # plus 1 malformed line and 1 extra private field that must NEVER be printed.
        act_lines = [
            "corrupt line {{{",
            json.dumps({"ts": _iso(now - 2 * 86400), "op": "search", "hits": 2, "zero_hit": False, "latency_ms": 10, "query": "DO_NOT_PRINT_SECRET_QUERY"}),
            json.dumps({"ts": _iso(now - 2 * 86400), "op": "search", "hits": 1, "zero_hit": False, "latency_ms": 20}),
            json.dumps({"ts": _iso(now - 1 * 86400), "op": "search", "hits": 5, "zero_hit": False, "latency_ms": 30}),
            json.dumps({"ts": _iso(now - 3600), "op": "search", "hits": 0, "latency_ms": 100}),
            json.dumps({"ts": _iso(now - 3500), "op": "open", "found": True, "latency_ms": 2}),
            json.dumps({"ts": _iso(now - 3400), "op": "open", "found": True, "latency_ms": 3}),
            json.dumps({"ts": _iso(now - 3300), "op": "open", "found": False, "latency_ms": 1}),
            json.dumps({"ts": _iso(now - 3200), "op": "read_session", "found": True, "latency_ms": 12}),
            json.dumps({"ts": _iso(now - 3100), "op": "read_session", "found": True, "latency_ms": 48}),
            json.dumps({"ts": _iso(now - 3000), "op": "query", "ok": True, "latency_ms": 15}),
            json.dumps({"ts": _iso(now - 2900), "op": "query", "ok": True, "latency_ms": 55}),
        ]
        mfile.write_text("\n".join(act_lines) + "\n", encoding="utf-8")

        rep = mb.collect_metrics_report(mfile, now_ts=now)
        self.assertTrue(rep["found"])
        self.assertTrue(rep["rotated_read"])
        self.assertEqual(rep["malformed_lines"], 1)

        w7 = rep["windows"]["7d"]
        self.assertEqual(w7["searches"], 4)
        self.assertEqual(w7["zero_hits"], 1)
        self.assertEqual(w7["zero_hit_rate"], 0.25)
        self.assertEqual(w7["zero_hit_pct"], 25.0)
        self.assertEqual(w7["opens"], 2)
        self.assertEqual(w7["search_to_open_ratio"], 0.5)
        # Sorted 7d latencies: [10, 20, 30, 100] -> ceil(0.5*4)-1 = 1 -> 20; ceil(0.95*4)-1 = 3 -> 100
        self.assertEqual(w7["p50_ms"], 20.0)
        self.assertEqual(w7["p95_ms"], 100.0)
        self.assertEqual(w7["read_session"]["count"], 2)
        self.assertEqual(w7["read_session"]["p95_ms"], 48.0)
        self.assertEqual(w7["memory_query"]["count"], 2)
        self.assertEqual(w7["memory_query"]["p95_ms"], 55.0)
        self.assertFalse(w7["window_truncated"])

        w30 = rep["windows"]["30d"]
        self.assertEqual(w30["searches"], 6)
        self.assertEqual(w30["zero_hits"], 2)
        self.assertEqual(w30["opens"], 3)
        self.assertEqual(w30["search_to_open_ratio"], 0.5)
        # Sorted 30d latencies: [10, 20, 30, 40, 80, 100] -> ceil(0.5*6)-1 = 2 -> 30; ceil(0.95*6)-1 = 5 -> 100
        self.assertEqual(w30["p50_ms"], 30.0)
        self.assertEqual(w30["p95_ms"], 100.0)
        self.assertEqual(w30["read_session"]["count"], 3)
        self.assertEqual(w30["read_session"]["p95_ms"], 60.0)
        self.assertEqual(w30["memory_query"]["count"], 3)
        self.assertEqual(w30["memory_query"]["p95_ms"], 90.0)
        self.assertTrue(w30["window_truncated"])

        rendered = mb.format_metrics_report(rep)
        self.assertIn("7d:", rendered)
        self.assertIn("30d:", rendered)
        self.assertIn("read_session:", rendered)
        self.assertIn("memory_query:", rendered)
        self.assertIn("window_truncated", rendered)
        self.assertNotIn("DO_NOT_PRINT_SECRET_QUERY", rendered)

    def test_cli_respects_deckhand_data_dir_and_skips_symlinks(self):
        ddir = self.tmp / "dh-data"
        ddir.mkdir()
        mfile = ddir / "memory-metrics.jsonl"
        now_iso = _iso(datetime.now(tz=timezone.utc).timestamp() - 60)
        mfile.write_text(
            json.dumps({"ts": now_iso, "op": "search", "hits": 1, "zero_hit": False, "latency_ms": 7}) + "\n",
            encoding="utf-8",
        )
        proc = self._run_cli("--metrics-report", "--json", env_override={"DECKHAND_DATA_DIR": str(ddir)})
        self.assertEqual(proc.returncode, 0, proc.stderr)
        data = json.loads(proc.stdout)
        self.assertTrue(data["found"])
        self.assertEqual(data["windows"]["7d"]["searches"], 1)
        self.assertEqual(data["windows"]["7d"]["p50_ms"], 7.0)

        # Symlink metrics file must be skipped fail-closed.
        sym_dir = self.tmp / "sym-data"
        sym_dir.mkdir()
        sym_file = sym_dir / "memory-metrics.jsonl"
        os.symlink(mfile, sym_file)
        proc_sym = self._run_cli("--metrics-report", "--metrics-file", str(sym_file), "--json")
        self.assertEqual(proc_sym.returncode, 0, proc_sym.stderr)
        sym_data = json.loads(proc_sym.stdout)
        self.assertFalse(sym_data["found"])


if __name__ == "__main__":
    unittest.main()
