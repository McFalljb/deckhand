#!/usr/bin/env python3
"""Unit tests for tests/memory_bench.py (synthetic benchmark + --metrics-report).
Run with python3 -B tests/memory_bench_test.py -q or python3 -m unittest tests/memory_bench_test.py."""

from __future__ import annotations

import contextlib
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

TESTS_DIR = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, TESTS_DIR)
import memory_bench as mb  # noqa: E402


def _iso(ts: float) -> str:
    return datetime.fromtimestamp(ts, tz=timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def _write_jsonl(path: Path, lines: list[str | dict]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    raw = [ln if isinstance(ln, str) else json.dumps(ln) for ln in lines]
    path.write_text("\n".join(raw) + "\n", encoding="utf-8")


class MemoryBenchMetricsReportTest(unittest.TestCase):
    def setUp(self):
        self._stack = contextlib.ExitStack()
        self.addCleanup(self._stack.close)
        self.tmp = Path(self._stack.enter_context(tempfile.TemporaryDirectory(prefix="dh-mem-bench-test-")))

    def _run_cli(self, *args: str, env_override: dict[str, str] | None = None) -> subprocess.CompletedProcess:
        env = dict(os.environ, **(env_override or {}))
        return subprocess.run(
            [sys.executable, "-B", str(Path(TESTS_DIR) / "memory_bench.py"), *args],
            capture_output=True, text=True, env=env, check=False,
        )

    def test_synthetic_mode_and_path_resolution(self):
        proc = self._run_cli()
        self.assertEqual(proc.returncode, 0, proc.stderr)
        payload = json.loads(proc.stdout)
        self.assertEqual(payload["mode"], "synthetic")
        self.assertGreaterEqual(payload["recall_at_5"], 0.90)
        self.assertGreaterEqual(payload["mrr"], 0.80)

        fake_home = self.tmp / "home"
        fake_home.mkdir()
        legacy = fake_home / "Library" / "Application Support" / "pi-desk" / "memory-metrics.jsonl"
        cases = [
            ("darwin", {"DECKHAND_DATA_DIR": "/tmp/custom-dh"}, False, Path("/tmp/custom-dh/memory-metrics.jsonl")),
            ("darwin", {}, False, fake_home / "Library" / "Application Support" / "Deckhand" / "memory-metrics.jsonl"),
            ("darwin", {}, True, legacy),
            ("linux", {}, False, fake_home / ".local" / "share" / "deckhand" / "memory-metrics.jsonl"),
            ("linux", {"XDG_DATA_HOME": "/tmp/xdg-data"}, False, fake_home / ".local" / "share" / "deckhand" / "memory-metrics.jsonl"),
        ]
        for platform, env, create_legacy, want in cases:
            if create_legacy:
                _write_jsonl(legacy, ["{}"])
            self.assertEqual(mb.default_metrics_path(platform=platform, env=env, home=fake_home), want, (platform, env, create_legacy))

    def test_missing_and_malformed_metrics_handled_gracefully(self):
        missing = self.tmp / "does-not-exist" / "memory-metrics.jsonl"
        proc = self._run_cli("--metrics-report", "--metrics-file", str(missing))
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("No memory metrics found", proc.stdout)

        proc_json = self._run_cli("--metrics-report", "--metrics-file", str(missing), "--json")
        self.assertEqual(proc_json.returncode, 0, proc_json.stderr)
        data = json.loads(proc_json.stdout)
        self.assertEqual((data["mode"], data["found"], data["entries_parsed"]), ("metrics_report", False, 0))
        self.assertEqual((data["windows"]["7d"]["searches"], data["windows"]["30d"]["searches"]), (0, 0))

        mfile = self.tmp / "memory-metrics.jsonl"
        _write_jsonl(mfile, ["", "not json at all", "[1, 2, 3]", {"op": "search"}, {"ts": "bad-date", "op": "search"}])
        rep = mb.collect_metrics_report(mfile, now_ts=1_796_000_000)
        self.assertEqual((rep["found"], rep["entries_parsed"], rep["malformed_lines"]), (True, 0, 4))
        self.assertIn("No memory metrics found", mb.format_metrics_report(rep))

    def test_7d_and_30d_windows_percentiles_rotation_and_privacy(self):
        now = 1_796_000_000.0
        mfile = self.tmp / "memory-metrics.jsonl"
        # Rotated .1 file: earliest entry 12d ago (30d truncated, 7d NOT truncated).
        _write_jsonl(self.tmp / "memory-metrics.jsonl.1", [
            {"ts": _iso(now - 12 * 86400), "op": "search", "hits": 3, "zero_hit": False, "latency_ms": 40},
            {"ts": _iso(now - 10 * 86400), "op": "search", "hits": 0, "zero_hit": True, "latency_ms": 80},
            {"ts": _iso(now - 10 * 86400), "op": "open", "found": True, "latency_ms": 5},
            {"ts": _iso(now - 9 * 86400), "op": "read_session", "found": True, "latency_ms": 60},
            {"ts": _iso(now - 9 * 86400), "op": "query", "ok": True, "latency_ms": 90},
        ])
        _write_jsonl(mfile, [
            "corrupt line {{{",
            {"ts": _iso(now - 2 * 86400), "op": "search", "hits": 2, "zero_hit": False, "latency_ms": 10, "query": "DO_NOT_PRINT_SECRET_QUERY"},
            {"ts": _iso(now - 2 * 86400), "op": "search", "hits": 1, "zero_hit": False, "latency_ms": 20},
            {"ts": _iso(now - 1 * 86400), "op": "search", "hits": 5, "zero_hit": False, "latency_ms": 30},
            {"ts": _iso(now - 3600), "op": "search", "hits": 0, "latency_ms": 100},
            {"ts": _iso(now - 3500), "op": "open", "found": True, "latency_ms": 2},
            {"ts": _iso(now - 3400), "op": "open", "found": True, "latency_ms": 3},
            {"ts": _iso(now - 3300), "op": "open", "found": False, "latency_ms": 1},
            {"ts": _iso(now - 3200), "op": "read_session", "found": True, "latency_ms": 12},
            {"ts": _iso(now - 3100), "op": "read_session", "found": True, "latency_ms": 48},
            {"ts": _iso(now - 3000), "op": "query", "ok": True, "latency_ms": 15},
            {"ts": _iso(now - 2900), "op": "query", "ok": True, "latency_ms": 55},
        ])

        rep = mb.collect_metrics_report(mfile, now_ts=now)
        self.assertEqual((rep["found"], rep["rotated_read"], rep["malformed_lines"]), (True, True, 1))
        w7, w30 = rep["windows"]["7d"], rep["windows"]["30d"]
        self.assertEqual(
            (w7["searches"], w7["zero_hits"], w7["zero_hit_rate"], w7["zero_hit_pct"], w7["opens"], w7["search_to_open_ratio"], w7["p50_ms"], w7["p95_ms"], w7["window_truncated"]),
            (4, 1, 0.25, 25.0, 2, 0.5, 20.0, 100.0, False),
        )
        self.assertEqual((w7["read_session"]["count"], w7["read_session"]["p95_ms"], w7["memory_query"]["count"], w7["memory_query"]["p95_ms"]), (2, 48.0, 2, 55.0))
        self.assertEqual(
            (w30["searches"], w30["zero_hits"], w30["opens"], w30["search_to_open_ratio"], w30["p50_ms"], w30["p95_ms"], w30["window_truncated"]),
            (6, 2, 3, 0.5, 30.0, 100.0, True),
        )
        self.assertEqual((w30["read_session"]["count"], w30["read_session"]["p95_ms"], w30["memory_query"]["count"], w30["memory_query"]["p95_ms"]), (3, 60.0, 3, 90.0))

        rendered = mb.format_metrics_report(rep)
        for tok in ("7d:", "30d:", "read_session:", "memory_query:", "window_truncated"):
            self.assertIn(tok, rendered)
        self.assertNotIn("DO_NOT_PRINT_SECRET_QUERY", rendered)

    def test_cli_respects_deckhand_data_dir_and_skips_symlinks(self):
        ddir = self.tmp / "dh-data"
        mfile = ddir / "memory-metrics.jsonl"
        _write_jsonl(mfile, [{"ts": _iso(datetime.now(tz=timezone.utc).timestamp() - 60), "op": "search", "hits": 1, "zero_hit": False, "latency_ms": 7}])
        proc = self._run_cli("--metrics-report", "--json", env_override={"DECKHAND_DATA_DIR": str(ddir)})
        self.assertEqual(proc.returncode, 0, proc.stderr)
        data = json.loads(proc.stdout)
        self.assertEqual((data["found"], data["windows"]["7d"]["searches"], data["windows"]["7d"]["p50_ms"]), (True, 1, 7.0))

        sym_dir = self.tmp / "sym-data"
        sym_dir.mkdir()
        sym_file = sym_dir / "memory-metrics.jsonl"
        os.symlink(mfile, sym_file)
        proc_sym = self._run_cli("--metrics-report", "--metrics-file", str(sym_file), "--json")
        self.assertEqual(proc_sym.returncode, 0, proc_sym.stderr)
        self.assertFalse(json.loads(proc_sym.stdout)["found"])


if __name__ == "__main__":
    unittest.main()
