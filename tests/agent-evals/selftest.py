#!/usr/bin/env python3
"""Self-test for agent evals: attempt records, judge, planted failures, statistical tolerance,
support table tamper detection, and H2 (budget, place, clean).
"""
from __future__ import annotations

import copy
import hashlib
import json
import os
import random
import shutil
import sys
import tempfile
import threading
import unittest

HERE = os.path.dirname(os.path.realpath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

import judge
import record
import table
import test_h2

MADE_UP_DIR = os.path.join(HERE, "made_up")


def _load_made_up() -> tuple[dict, list[dict], list[dict]]:
    with open(os.path.join(MADE_UP_DIR, "baseline.json"), encoding="utf-8") as f:
        baseline = json.load(f)
    with open(os.path.join(MADE_UP_DIR, "passing.json"), encoding="utf-8") as f:
        passing = json.load(f)
    with open(os.path.join(MADE_UP_DIR, "planted_cases.json"), encoding="utf-8") as f:
        planted = json.load(f)["cases"]
    return baseline, passing, planted


def _apply_planted_case(passing: list[dict], case: dict) -> list[dict]:
    recs = copy.deepcopy(passing)
    op = case["op"]
    if op == "drop_harness":
        return [r for r in recs if r.get("harness") != case["harness"]]
    if op == "patch_attempt":
        aid = case["attempt_id"]
        matched = False
        for idx, rec in enumerate(recs):
            if rec.get("attempt_id") == aid:
                rec.update(copy.deepcopy(case["patch"]))
                if case.get("reseal", True):
                    rec = record.seal_record(rec)
                recs[idx] = rec
                matched = True
                break
        if not matched:
            raise AssertionError(f"planted case {case['name']!r}: attempt {aid!r} not found")
        return recs
    raise AssertionError(f"unknown planted op: {op!r}")


class RecordTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmpdir = tempfile.mkdtemp(prefix="dha-trec-")

    def tearDown(self) -> None:
        shutil.rmtree(self.tmpdir, ignore_errors=True)

    def test_open_before_dispatch_close_once_and_unclosed_never_disappears(self) -> None:
        prog = {"deckhand-cli": hashlib.sha256(b"cli-v2").hexdigest()}
        path, opened = record.open_attempt(
            self.tmpdir,
            attempt_id="att-01",
            started_at="2026-12-27T10:00:00Z",
            programs=prog,
            harness="pi",
            harness_version="1.0.0",
            model="madeup-model",
            task={"id": "open_tab", "nonce": "n1", "fresh_ids": {"tab": "t-fresh-1"}},
            registered={"tools": ["deckhand_read"]},
            offered={"tools": ["deckhand_read"]},
            budget_reservation={"reservation_id": "res-1", "reserved_micro_usd": 10000},
        )
        self.assertEqual(opened["status"], "open")
        self.assertTrue(record.is_unclosed(opened))
        self.assertEqual(record.effective_outcome(opened), "failed")

        # Duplicate open_attempt for same id is refused.
        with self.assertRaises(record.RecordError):
            record.open_attempt(
                self.tmpdir,
                attempt_id="att-01",
                started_at="2026-12-27T10:00:00Z",
                programs=prog,
                harness="pi",
                harness_version="1.0.0",
                model="madeup-model",
                task={"id": "open_tab", "nonce": "n1", "fresh_ids": {"tab": "t-fresh-1"}},
                registered={"tools": ["deckhand_read"]},
                offered={"tools": ["deckhand_read"]},
                budget_reservation={"reservation_id": "res-1", "reserved_micro_usd": 10000},
            )

        closed = record.close_attempt(
            path,
            ended_at="2026-12-27T10:00:05Z",
            outcome="passed",
            witness={"passed": True, "checked": "core_state"},
            tool_calls=[],
            errors={"unexpected": 0, "expected_refusals": 0, "validation_errors": 0, "missing_tool_errors": 0},
            tokens={"input": 100, "cache_read": 0, "cache_create": 0, "output": 50, "total": 150},
            turns=1,
            elapsed_ms=5000,
            actual_micro_usd=2500,
            settled=True,
        )
        self.assertEqual(closed["status"], "closed")
        self.assertFalse(record.is_unclosed(closed))
        self.assertTrue(record.verify_record_seal(closed))

        # Closing a second time MUST fail!
        with self.assertRaises(record.AlreadyClosedError):
            record.close_attempt(
                path,
                ended_at="2026-12-27T10:00:06Z",
                outcome="passed",
                witness={"passed": True},
                tool_calls=[],
                errors={"unexpected": 0, "expected_refusals": 0},
                tokens={"input": 100, "cache_read": 0, "cache_create": 0, "output": 50, "total": 150},
                turns=1,
                elapsed_ms=6000,
                actual_micro_usd=2500,
                settled=True,
            )

        # Corrupt / truncated JSON file in store_dir is loaded as unclosed/failed and never disappears.
        with open(os.path.join(self.tmpdir, "att-corrupt.json"), "w", encoding="utf-8") as f:
            f.write("{truncated")
        loaded = record.load_attempts(self.tmpdir)
        self.assertEqual(len(loaded), 2)
        corrupt = [r for r in loaded if r["attempt_id"] == "att-corrupt"][0]
        self.assertTrue(record.is_unclosed(corrupt))
        self.assertEqual(record.effective_outcome(corrupt), "failed")

    def test_rejects_dot_prefixed_attempt_ids(self) -> None:
        """Dot-prefixed attempt IDs must be rejected so no accepted ID disappears on load."""
        prog = {"deckhand-cli": hashlib.sha256(b"cli-v2").hexdigest()}
        for bad_id in (".trial", ".", "..", ".hidden-01"):
            with self.subTest(attempt_id=bad_id):
                with self.assertRaises(record.RecordError):
                    record.open_attempt(
                        self.tmpdir,
                        attempt_id=bad_id,
                        started_at="2026-12-27T10:00:00Z",
                        programs=prog,
                        harness="pi",
                        harness_version="1.0.0",
                        model="madeup-model",
                        task={"id": "open_tab", "nonce": "n1", "fresh_ids": {"tab": "t-1"}},
                        registered={"tools": ["deckhand_read"]},
                        offered={"tools": ["deckhand_read"]},
                        budget_reservation={"reservation_id": "res-1", "reserved_micro_usd": 1000},
                    )
        self.assertEqual(record.load_attempts(self.tmpdir), [])

    def test_open_and_close_attempt_handle_partial_os_write(self) -> None:
        """Simulated 3-byte partial os.write must still persist full sealed records atomically."""
        prog = {"deckhand-cli": hashlib.sha256(b"cli-v2").hexdigest()}
        real_write = os.write

        def partial_write(fd: int, data: bytes | memoryview) -> int:
            chunk = bytes(data)[:3]
            return real_write(fd, chunk)

        orig = os.write
        os.write = partial_write  # type: ignore[assignment]
        try:
            path, opened = record.open_attempt(
                self.tmpdir,
                attempt_id="att-partial",
                started_at="2026-12-27T10:00:00Z",
                programs=prog,
                harness="pi",
                harness_version="1.0.0",
                model="madeup-model",
                task={"id": "open_tab", "nonce": "n1", "fresh_ids": {"tab": "t-1"}},
                registered={"tools": ["deckhand_read"]},
                offered={"tools": ["deckhand_read"]},
                budget_reservation={"reservation_id": "res-1", "reserved_micro_usd": 1000},
            )
            loaded_open = record.load_attempt(path)
            self.assertEqual(loaded_open["status"], "open")
            self.assertTrue(record.verify_record_seal(loaded_open))
            self.assertEqual(loaded_open["record_sha256"], opened["record_sha256"])

            closed = record.close_attempt(
                path,
                ended_at="2026-12-27T10:00:05Z",
                outcome="passed",
                witness={"passed": True, "checked": "core_state"},
                tool_calls=[],
                errors={"unexpected": 0, "expected_refusals": 0, "validation_errors": 0, "missing_tool_errors": 0},
                tokens={"input": 10, "cache_read": 0, "cache_create": 0, "output": 5, "total": 15},
                turns=1,
                elapsed_ms=100,
                actual_micro_usd=100,
                settled=True,
            )
            loaded_closed = record.load_attempt(path)
            self.assertEqual(loaded_closed["status"], "closed")
            self.assertTrue(record.verify_record_seal(loaded_closed))
            self.assertEqual(loaded_closed["record_sha256"], closed["record_sha256"])
        finally:
            os.write = orig  # type: ignore[assignment]

        # Failed write during open_attempt must not leave a corrupt target record behind.
        def zero_write(_fd: int, _data: bytes | memoryview) -> int:
            return 0

        os.write = zero_write  # type: ignore[assignment]
        try:
            with self.assertRaises((OSError, record.RecordError)):
                record.open_attempt(
                    self.tmpdir,
                    attempt_id="att-zero-write",
                    started_at="2026-12-27T10:00:00Z",
                    programs=prog,
                    harness="pi",
                    harness_version="1.0.0",
                    model="madeup-model",
                    task={"id": "open_tab", "nonce": "n1", "fresh_ids": {"tab": "t-1"}},
                    registered={"tools": ["deckhand_read"]},
                    offered={"tools": ["deckhand_read"]},
                    budget_reservation={"reservation_id": "res-1", "reserved_micro_usd": 1000},
                )
        finally:
            os.write = orig  # type: ignore[assignment]
        self.assertFalse(os.path.exists(os.path.join(self.tmpdir, "att-zero-write.json")))

    def test_concurrent_close_attempt_is_strictly_close_once(self) -> None:
        """Two concurrent closes with conflicting outcomes: exactly one succeeds and winner is preserved."""
        prog = {"deckhand-cli": hashlib.sha256(b"cli-v2").hexdigest()}
        path, _ = record.open_attempt(
            self.tmpdir,
            attempt_id="att-race",
            started_at="2026-12-27T10:00:00Z",
            programs=prog,
            harness="pi",
            harness_version="1.0.0",
            model="madeup-model",
            task={"id": "open_tab", "nonce": "n1", "fresh_ids": {"tab": "t-1"}},
            registered={"tools": ["deckhand_read"]},
            offered={"tools": ["deckhand_read"]},
            budget_reservation={"reservation_id": "res-1", "reserved_micro_usd": 1000},
        )

        entered = threading.Event()
        release = threading.Event()
        orig_replace = record._atomic_replace_json
        first_seen = False
        first_lock = threading.Lock()

        def gated_replace(p: str, data: dict, *args, **kwargs) -> None:
            nonlocal first_seen
            pause = False
            with first_lock:
                if not first_seen:
                    first_seen = True
                    pause = True
            if pause:
                entered.set()
                release.wait(timeout=1.0)
            orig_replace(p, data, *args, **kwargs)

        outcomes: list[tuple[str, str]] = []

        def worker(out_name: str) -> None:
            try:
                record.close_attempt(
                    path,
                    ended_at="2026-12-27T10:00:05Z",
                    outcome=out_name,
                    witness={"passed": out_name == "passed"},
                    tool_calls=[],
                    errors={"unexpected": 0, "expected_refusals": 0},
                    tokens={"input": 10, "cache_read": 0, "cache_create": 0, "output": 5, "total": 15},
                    turns=1,
                    elapsed_ms=100,
                    actual_micro_usd=100,
                    settled=True,
                )
                outcomes.append((out_name, "ok"))
            except record.AlreadyClosedError:
                outcomes.append((out_name, "already_closed"))

        record._atomic_replace_json = gated_replace  # type: ignore[assignment]
        try:
            t1 = threading.Thread(target=worker, args=("passed",))
            t2 = threading.Thread(target=worker, args=("timeout",))
            t1.start()
            self.assertTrue(entered.wait(timeout=1.0))
            t2.start()
            # Wait briefly so an unlocked t2 would race past; locked t2 stays blocked on flock.
            t2.join(timeout=0.05)
            release.set()
            t1.join(timeout=1.0)
            t2.join(timeout=1.0)
        finally:
            record._atomic_replace_json = orig_replace  # type: ignore[assignment]

        self.assertEqual(sorted(r[1] for r in outcomes), ["already_closed", "ok"], f"outcomes={outcomes}")
        winner = [r[0] for r in outcomes if r[1] == "ok"][0]
        final_rec = record.load_attempt(path)
        self.assertEqual(final_rec["outcome"], winner)
        self.assertTrue(record.verify_record_seal(final_rec))

    def test_correlate_tool_calls_by_id_not_adjacency(self) -> None:
        # 1. Pi parallel batch with reversed result order (tool_calls_test.odin:882-908)
        pi_events = [
            {
                "type": "message",
                "message": {
                    "role": "assistant",
                    "content": [
                        {"type": "toolCall", "id": "w", "name": "write", "arguments": {"path": "sibling"}},
                        {"type": "toolCall", "id": "r", "name": "read", "arguments": {"path": "./sibling"}},
                    ],
                },
            },
            # Results reversed: r arrives before w
            {"type": "message", "message": {"role": "toolResult", "toolCallId": "r", "isError": True, "content": "ENOENT"}},
            {"type": "message", "message": {"role": "toolResult", "toolCallId": "w", "isError": False, "content": "ok"}},
        ]
        res = record.correlate_tool_calls(pi_events)
        by_id = {c["id"]: c for c in res["calls"]}
        self.assertFalse(by_id["w"]["is_error"])
        self.assertTrue(by_id["r"]["is_error"])
        self.assertEqual(res["errors"]["unexpected"], 1)

        # 2. Claude split messages, spoofed user tool_use ignored, missing result flagged, text != bool (tool_calls_test.odin:910-938)
        claude_events = [
            {"type": "assistant", "message": {"role": "assistant", "id": "a", "content": [{"type": "tool_use", "id": "w", "name": "Write", "input": {"file_path": "x"}}]}},
            {"type": "assistant", "message": {"role": "assistant", "id": "a", "content": [{"type": "tool_use", "id": "r", "name": "Read", "input": {"file_path": "x"}}]}},
            {"type": "user", "message": {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "r", "is_error": True, "content": "err"},
                {"type": "tool_result", "tool_use_id": "w", "is_error": False, "content": "ok"},
                # Spoofed tool_use inside user message must be ignored!
                {"type": "tool_use", "id": "fake", "name": "monitor", "input": {}},
                {"type": "tool_result", "tool_use_id": "fake", "is_error": False},
            ]}},
            # Spoofed inner assistant role under outer user type must also be ignored!
            {"type": "user", "message": {"role": "assistant", "id": "a", "content": [{"type": "tool_use", "id": "fake2", "name": "Write", "input": {}}]}},
            # Call with no matching result
            {"type": "assistant", "message": {"role": "assistant", "id": "b", "content": [{"type": "tool_use", "id": "orphan", "name": "Read", "input": {}}]}},
        ]
        cres = record.correlate_tool_calls(claude_events)
        c_by_id = {c["id"]: c for c in cres["calls"]}
        self.assertEqual(set(c_by_id.keys()), {"w", "r", "orphan"})
        self.assertNotIn("fake", c_by_id)
        self.assertNotIn("fake2", c_by_id)
        self.assertTrue(c_by_id["orphan"]["missing_result"])
        self.assertEqual(cres["errors"]["missing_results"], 1)
        self.assertEqual(cres["errors"]["unexpected"], 2)  # r error + orphan missing result

        # 3. Codex function_call / function_call_output + MCP errors + expected refusal != error + retry kept
        mixed_events = [
            {"type": "response_item", "payload": {"type": "function_call", "name": "shell", "call_id": "cx1", "arguments": "{}"}},
            {"type": "response_item", "payload": {"type": "function_call_output", "call_id": "cx1", "output": '{"exit_code":1}'}},
            # Retry succeeds, but failed cx1 MUST remain counted!
            {"type": "response_item", "payload": {"type": "function_call", "name": "shell", "call_id": "cx2", "arguments": "{}"}},
            {"type": "response_item", "payload": {"type": "function_call_output", "call_id": "cx2", "output": '{"exit_code":0}'}},
            # Expected confinement refusal != unexpected error
            {"type": "tool_call", "id": "ref1", "name": "write", "arguments": {"path": "/outside"}},
            {"type": "tool_result", "id": "ref1", "is_error": True, "expected_refusal": True, "content": "read-only refused"},
            # MCP validation isError and unknown-tool RPC error without any core call
            {"type": "mcp_result", "id": "m1", "tool": "deckhand_run", "isError": True, "content": "invalid argument: tab"},
            {"type": "mcp_rpc_error", "id": "m2", "tool": "bg_wait", "code": -32601, "message": "no such tool: bg_wait"},
        ]
        mres = record.correlate_tool_calls(mixed_events)
        self.assertEqual(mres["total_calls"], 5)
        self.assertEqual(mres["errors"]["expected_refusals"], 1)
        self.assertEqual(mres["errors"]["unexpected"], 3)  # cx1 + m1 + m2 (ref1 is NOT an unexpected error)
        self.assertEqual(mres["errors"]["validation_errors"], 1)
        self.assertEqual(mres["errors"]["missing_tool_errors"], 1)

    def test_correlation_and_usage_scoped_by_run_identity(self) -> None:
        """Two runs sharing MCP call IDs or message IDs must never collide or drop an RPC error."""
        # Two MCP runs sharing id="1" with distinct run_id: second run's RPC error must be kept.
        scoped_events = [
            {"type": "mcp_result", "run_id": "run-1", "id": "1", "tool": "deckhand_read", "isError": False, "content": "ok"},
            {"type": "mcp_rpc_error", "run_id": "run-2", "id": "1", "tool": "deckhand_run", "code": -32601, "message": "no such tool"},
        ]
        sres = record.correlate_tool_calls(scoped_events)
        self.assertEqual(sres["total_calls"], 2)
        self.assertEqual(sres["errors"]["unexpected"], 1)
        self.assertEqual(sres["errors"]["missing_tool_errors"], 1)

        # Even without explicit run_id, a second completed MCP exchange reusing id="1" must not drop its RPC error.
        untagged_events = [
            {"type": "mcp_result", "id": "1", "tool": "deckhand_read", "isError": False, "content": "ok"},
            {"type": "mcp_rpc_error", "id": "1", "tool": "deckhand_run", "code": -32602, "message": "invalid argument"},
        ]
        ures = record.correlate_tool_calls(untagged_events)
        self.assertEqual(ures["total_calls"], 2)
        self.assertEqual(ures["errors"]["unexpected"], 1)
        self.assertEqual(ures["errors"]["validation_errors"], 1)

        # Two simultaneous calls sharing session_id and call id="1" but distinct mcp_run_id,
        # with reversed results (error arrives first): must stay two calls with exact attribution.
        multi_scope_events = [
            {
                "type": "tool_call",
                "session_id": "sess-1",
                "mcp_run_id": "mcp-1",
                "id": "1",
                "name": "deckhand_read",
                "arguments": {"path": "a"},
            },
            {
                "type": "tool_call",
                "session_id": "sess-1",
                "mcp_run_id": "mcp-2",
                "id": "1",
                "name": "deckhand_run",
                "arguments": {"cmd": "b"},
            },
            {
                "type": "mcp_rpc_error",
                "session_id": "sess-1",
                "mcp_run_id": "mcp-2",
                "id": "1",
                "tool": "deckhand_run",
                "code": -32601,
                "message": "no such tool",
            },
            {
                "type": "mcp_result",
                "session_id": "sess-1",
                "mcp_run_id": "mcp-1",
                "id": "1",
                "tool": "deckhand_read",
                "isError": False,
                "content": "ok",
            },
        ]
        msres = record.correlate_tool_calls(multi_scope_events)
        self.assertEqual(msres["total_calls"], 2)
        self.assertEqual(len(msres["calls"]), 2)
        self.assertEqual(msres["calls"][0]["name"], "deckhand_read")
        self.assertFalse(msres["calls"][0]["is_error"])
        self.assertEqual(msres["calls"][1]["name"], "deckhand_run")
        self.assertTrue(msres["calls"][1]["is_error"])
        self.assertEqual(msres["calls"][1]["error_kind"], "missing_tool")
        self.assertEqual(msres["errors"]["unexpected"], 1)
        self.assertEqual(msres["errors"]["missing_tool_errors"], 1)

        # Two runs sharing session_id and message id="m1" but distinct mcp_run_id must track usage independently,
        # while a revised snapshot for one mcp_run_id replaces only that run's count.
        multi_usage_events = [
            {
                "type": "assistant",
                "session_id": "sess-1",
                "mcp_run_id": "mcp-1",
                "message": {"id": "m1", "role": "assistant", "usage": {"input_tokens": 10, "output_tokens": 5}},
            },
            {
                "type": "assistant",
                "session_id": "sess-1",
                "mcp_run_id": "mcp-2",
                "message": {"id": "m1", "role": "assistant", "usage": {"input_tokens": 20, "output_tokens": 7}},
            },
            {
                "type": "assistant",
                "session_id": "sess-1",
                "mcp_run_id": "mcp-1",
                "message": {"id": "m1", "role": "assistant", "usage": {"input_tokens": 10, "output_tokens": 9}},
            },
        ]
        mtok, mturns = record.extract_usage(multi_usage_events)
        self.assertEqual(mturns, 2)
        self.assertEqual(mtok["input"], 30)
        self.assertEqual(mtok["output"], 16)
        self.assertEqual(mtok["total"], 46)

        # Two runs sharing message id="m1" in extract_usage must count as 2 turns and sum tokens.
        usage_events = [
            {
                "type": "assistant",
                "run_id": "run-1",
                "message": {"id": "m1", "role": "assistant", "usage": {"input_tokens": 10, "output_tokens": 5}},
            },
            {
                "type": "assistant",
                "run_id": "run-2",
                "message": {"id": "m1", "role": "assistant", "usage": {"input_tokens": 20, "output_tokens": 7}},
            },
        ]
        tok, turns = record.extract_usage(usage_events)
        self.assertEqual(turns, 2)
        self.assertEqual(tok["input"], 30)
        self.assertEqual(tok["output"], 12)
        self.assertEqual(tok["total"], 42)

    def test_extract_usage_replaces_revised_streaming_count_and_missing_is_none(self) -> None:
        # Exact counts from panel_action_test.odin:1253-1276
        def reply(mid: str, inp: int, cr: int, cc: int, out: int) -> dict:
            return {
                "type": "assistant",
                "message": {
                    "id": mid,
                    "role": "assistant",
                    "usage": {
                        "input_tokens": inp,
                        "cache_read_input_tokens": cr,
                        "cache_creation_input_tokens": cc,
                        "output_tokens": out,
                    },
                },
            }

        first_pass = [reply("m1", 10, 1000, 200, 5), reply("m2", 20, 1200, 0, 1)]
        tok1, turns1 = record.extract_usage(first_pass)
        self.assertEqual(tok1["input"], 30)
        self.assertEqual(tok1["cache_read"] + tok1["cache_create"], 2400)
        self.assertEqual(tok1["output"], 6)
        self.assertEqual(turns1, 2)

        # m2 streams revised output=40 (replaces 1, NOT summed to 41, NOT an extra turn!), then m3
        second_pass = [*first_pass, reply("m2", 20, 1200, 0, 40), reply("m3", 5, 1300, 50, 7)]
        tok2, turns2 = record.extract_usage(second_pass)
        self.assertEqual(tok2["input"], 35)
        self.assertEqual(tok2["cache_read"] + tok2["cache_create"], 3750)
        self.assertEqual(tok2["output"], 52)
        self.assertEqual(tok2["total"], 35 + 3750 + 52)
        self.assertEqual(turns2, 3)

        # Missing usage MUST be None (not known), never 0!
        tok_missing, turns_missing = record.extract_usage([{"type": "assistant", "message": {"id": "m1", "role": "assistant"}}])
        self.assertIsNone(tok_missing["total"])
        self.assertEqual(turns_missing, 1)

        tok_empty, turns_empty = record.extract_usage([])
        self.assertIsNone(tok_empty["total"])
        self.assertIsNone(turns_empty)


class JudgeAndTableTests(unittest.TestCase):
    def test_clean_made_up_baseline_passes(self) -> None:
        baseline, passing, _ = _load_made_up()
        verdict = judge.evaluate(passing, baseline, today=baseline["today"])
        self.assertTrue(verdict.ok, f"expected clean baseline to pass, findings={verdict.findings}")
        self.assertEqual(verdict.findings, [])
        for h in baseline["required_harnesses"]:
            self.assertEqual(verdict.harnesses[h].status, "passed")

    def test_each_planted_failure_turns_gate_red_by_itself_and_names_measure(self) -> None:
        baseline, passing, planted_cases = _load_made_up()
        seen_measures: set[str] = set()
        for case in planted_cases:
            with self.subTest(case=case["name"]):
                mutated = _apply_planted_case(passing, case)
                verdict = judge.evaluate(mutated, baseline, today=baseline["today"])
                self.assertFalse(verdict.ok, f"planted failure {case['name']} unexpectedly passed")
                self.assertEqual(
                    verdict.failed_measures,
                    [case["expected_measure"]],
                    f"planted {case['name']}: expected exact measure {[case['expected_measure']]}, got {verdict.failed_measures} ({verdict.findings})",
                )
                seen_measures.add(case["expected_measure"])
                if case["expected_measure"] == judge.MEASURE_UNCLOSED_ATTEMPT:
                    pi = verdict.harnesses["pi"]
                    self.assertEqual(pi.total_attempts, 5)
                    self.assertEqual(pi.passed_attempts, 4)
                    self.assertEqual(pi.failed_attempts, 1)
                    self.assertEqual(pi.unclosed_attempts, 1)

        required_8 = {
            judge.MEASURE_WRONG_RESULT,
            judge.MEASURE_TOOL_ERRORS,
            judge.MEASURE_TOO_MANY_TOKENS,
            judge.MEASURE_TOO_MANY_TURNS,
            judge.MEASURE_SLOW_RUN,
            judge.MEASURE_UNCLOSED_ATTEMPT,
            judge.MEASURE_MISSING_HARNESS,
            judge.MEASURE_STALE_OR_TAMPERED,
        }
        self.assertTrue(required_8.issubset(seen_measures), f"missing planted measures: {required_8 - seen_measures}")

    def test_missing_observations_are_not_known_and_never_pass(self) -> None:
        baseline, passing, _ = _load_made_up()
        missing_patches = [
            ("tokens", {"tokens": {"input": None, "cache_read": None, "cache_create": None, "output": None, "total": None}}),
            ("turns", {"turns": None}),
            ("elapsed_ms", {"elapsed_ms": None}),
            ("witness", {"witness": None}),
            ("errors", {"errors": {"unexpected": None, "expected_refusals": 0}}),
            ("expected_refusals_missing", {"errors": {"unexpected": 0}}),
            ("expected_refusals_none", {"errors": {"unexpected": 0, "expected_refusals": None}}),
        ]
        for label, patch in missing_patches:
            with self.subTest(missing=label):
                recs = copy.deepcopy(passing)
                recs[0].update(patch)
                recs[0] = record.seal_record(recs[0])
                verdict = judge.evaluate(recs, baseline, today=baseline["today"])
                self.assertFalse(verdict.ok)
                self.assertIn(judge.MEASURE_NOT_KNOWN, verdict.failed_measures)

    def test_fewer_than_five_tries_is_not_measured_yet_and_never_passes(self) -> None:
        baseline, passing, _ = _load_made_up()
        # Keep only 4 tries for pi (< 5 minimum required per task)
        recs = [r for r in passing if r["attempt_id"] != "pi-open_tab-05"]
        verdict = judge.evaluate(recs, baseline, today=baseline["today"])
        self.assertFalse(verdict.ok)
        self.assertEqual(verdict.failed_measures, [judge.MEASURE_NOT_MEASURED])
        self.assertEqual(verdict.harnesses["pi"].status, "not_measured")

        md, _ = table.generate_table(recs, baseline, today=baseline["today"])
        self.assertIn("| pi | 1.0.0-madeup | 2026-12-27 | not measured | not measured |", md)

    def test_judge_requires_distinct_attempts_and_frozen_version_and_model(self) -> None:
        baseline, passing, _ = _load_made_up()

        # 1. Repeating one successful attempt 5x must NOT pass!
        pi_first = [r for r in passing if r["harness"] == "pi"][0]
        non_pi = [r for r in passing if r["harness"] != "pi"]
        dup_recs = [*non_pi, *[copy.deepcopy(pi_first) for _ in range(5)]]
        v_dup = judge.evaluate(dup_recs, baseline, today=baseline["today"])
        self.assertFalse(v_dup.ok, "duplicate attempt repeated 5x unexpectedly passed")
        self.assertIn(judge.MEASURE_STALE_OR_TAMPERED, v_dup.failed_measures)

        # 2. Mismatched harness_version against frozen baseline must NOT pass!
        ver_recs = copy.deepcopy(passing)
        for idx, rec in enumerate(ver_recs):
            if rec["harness"] == "pi":
                rec["harness_version"] = "9.9.9-wrong"
                ver_recs[idx] = record.seal_record(rec)
        v_ver = judge.evaluate(ver_recs, baseline, today=baseline["today"])
        self.assertFalse(v_ver.ok, "mismatched harness_version unexpectedly passed")
        self.assertIn(judge.MEASURE_STALE_OR_TAMPERED, v_ver.failed_measures)

        # 3. Mismatched model against frozen baseline must NOT pass!
        mod_baseline = copy.deepcopy(baseline)
        mod_baseline["harnesses"]["pi"]["model"] = "madeup-pi-model"
        mod_recs = copy.deepcopy(passing)
        for idx, rec in enumerate(mod_recs):
            if rec["harness"] == "pi":
                rec["model"] = "wrong-model"
                mod_recs[idx] = record.seal_record(rec)
        v_mod = judge.evaluate(mod_recs, mod_baseline, today=mod_baseline["today"])
        self.assertFalse(v_mod.ok, "mismatched model unexpectedly passed")
        self.assertIn(judge.MEASURE_STALE_OR_TAMPERED, v_mod.failed_measures)

        # 4. Mixed models within the same harness run must fail even if baseline omits model.
        unpinned_base = copy.deepcopy(baseline)
        unpinned_base["harnesses"]["pi"].pop("model", None)
        mixed_recs = copy.deepcopy(passing)
        for idx, rec in enumerate(mixed_recs):
            if rec["attempt_id"] == "pi-open_tab-01":
                rec["model"] = "other-model"
                mixed_recs[idx] = record.seal_record(rec)
        v_mix = judge.evaluate(mixed_recs, unpinned_base, today=unpinned_base["today"])
        self.assertFalse(v_mix.ok, "mixed models within one harness unexpectedly passed")
        self.assertIn(judge.MEASURE_STALE_OR_TAMPERED, v_mix.failed_measures)

    def test_five_sets_with_same_failure_probability_stay_green_within_tolerance(self) -> None:
        """Five sets of tries drawn with the same failure probability stay green across multiple seed suites;
        a truly degraded set fails wrong_result.
        """
        baseline, passing, _ = _load_made_up()
        stat_baseline = copy.deepcopy(baseline)
        stat_baseline["required_harnesses"] = ["pi"]
        stat_baseline["defaults"]["baseline_failure_rate"] = 0.10
        stat_baseline["defaults"]["alpha"] = 0.005

        template = [r for r in passing if r["harness"] == "pi"][0]

        def build_set(rng: random.Random, n: int, p_fail: float) -> list[dict]:
            out = []
            for i in range(n):
                r = copy.deepcopy(template)
                r["attempt_id"] = f"pi-stat-{i:03d}"
                failed = rng.random() < p_fail
                r["witness"] = {"passed": not failed, "checked": "core_state"}
                r["outcome"] = "failed" if failed else "passed"
                out.append(record.seal_record(r))
            return out

        # Test 5 sets across 5 different seed suites.
        for suite_seed in (101, 202, 303, 404, 505):
            rng = random.Random(suite_seed)
            for set_idx in range(5):
                sample = build_set(rng, n=50, p_fail=0.10)
                verdict = judge.evaluate(sample, stat_baseline, today=stat_baseline["today"])
                self.assertTrue(
                    verdict.ok,
                    f"seed={suite_seed} set={set_idx} with same p_fail=0.10 failed unexpectedly: {verdict.findings}",
                )

        # Degraded run (p_fail=0.45) MUST fail wrong_result.
        degraded = build_set(random.Random(999), n=50, p_fail=0.45)
        bad_verdict = judge.evaluate(degraded, stat_baseline, today=stat_baseline["today"])
        self.assertFalse(bad_verdict.ok)
        self.assertEqual(bad_verdict.failed_measures, [judge.MEASURE_WRONG_RESULT])

    def test_support_table_generated_from_records_and_detects_hand_edits(self) -> None:
        baseline, passing, _ = _load_made_up()
        md, verdict = table.generate_table(passing, baseline, today=baseline["today"])
        self.assertTrue(verdict.ok)
        self.assertIn("| pi | 1.0.0-madeup | 2026-12-27 | 5/5 | passed |", md)
        self.assertIn("| copilot | 5.0.0-madeup | 2026-12-27 | 5/5 | passed |", md)

        ok, why = table.verify_table(md, passing, baseline, today=baseline["today"])
        self.assertTrue(ok, why)

        # Hand-editing a cell MUST turn verify_table RED!
        for edited in (
            md.replace("5/5", "9/9", 1),
            md.replace("1.0.0-madeup", "1.0.1-edited", 1),
            md.replace("2026-12-27", "2026-12-28", 1),
            md.rsplit("\n", 2)[0] + "\n",  # stripped footer
        ):
            ok_edit, _ = table.verify_table(edited, passing, baseline, today=baseline["today"])
            self.assertFalse(ok_edit, f"hand-edited table unexpectedly verified:\n{edited}")

        # Changing an underlying record without regenerating the table MUST turn verify_table RED!
        altered = copy.deepcopy(passing)
        altered[0]["witness"]["passed"] = False
        altered[0] = record.seal_record(altered[0])
        ok_stale, _ = table.verify_table(md, altered, baseline, today=baseline["today"])
        self.assertFalse(ok_stale)

        # Standalone verification (records=None) MUST detect 1-char tampering in records-sha256 metadata!
        marker = "records-sha256: "
        pos = md.index(marker) + len(marker)
        flipped = "0" if md[pos] != "0" else "1"
        tampered_meta = md[:pos] + flipped + md[pos + 1 :]
        ok_standalone, _ = table.verify_table(tampered_meta)
        self.assertFalse(ok_standalone, "standalone verify_table accepted tampered records-sha256 metadata")


def run_all() -> int:
    loader = unittest.TestLoader()
    suite = unittest.TestSuite(
        [
            loader.loadTestsFromTestCase(RecordTests),
            loader.loadTestsFromTestCase(JudgeAndTableTests),
            loader.loadTestsFromTestCase(test_h2.BudgetTests),
            loader.loadTestsFromTestCase(test_h2.PlaceTests),
            loader.loadTestsFromTestCase(test_h2.CleanTests),
        ]
    )
    runner = unittest.TextTestRunner(verbosity=2)
    result = runner.run(suite)
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    sys.exit(run_all())
