"""Attempt records, tool-call correlation, and streaming usage accounting for agent evals.

One attempt record is created on disk BEFORE a try starts and closed ONCE afterwards.
An unclosed or corrupt record counts as failed and never disappears.
"""
from __future__ import annotations

import datetime
import hashlib
import json
import os
import re
from typing import Any, Callable, Iterable

SCHEMA_VERSION = 1
TERMINAL_OUTCOMES = frozenset({"passed", "failed", "timeout", "error", "refused", "aborted"})
_SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
_SAFE_ID_RE = re.compile(r"^[A-Za-z0-9._-]{1,128}$")


class RecordError(Exception):
    """Raised when an attempt record violates its contract."""


class AlreadyClosedError(RecordError):
    """Raised when code tries to close an attempt record a second time."""


def parse_utc_timestamp(ts: str) -> datetime.datetime:
    """Parse an ISO-8601 UTC timestamp (YYYY-MM-DDTHH:MM:SSZ or +00:00)."""
    if not isinstance(ts, str) or not ts:
        raise RecordError(f"invalid timestamp: {ts!r}")
    norm = ts[:-1] + "+00:00" if ts.endswith("Z") else ts
    try:
        dt = datetime.datetime.fromisoformat(norm)
    except ValueError as exc:
        raise RecordError(f"invalid timestamp {ts!r}: {exc}") from exc
    if dt.tzinfo is None:
        raise RecordError(f"timestamp must include timezone: {ts!r}")
    return dt.astimezone(datetime.timezone.utc)


def compute_record_sha256(rec: dict[str, Any]) -> str:
    """Canonical SHA-256 over all record fields except the seal and transient loader metadata."""
    body = {k: v for k, v in rec.items() if k != "record_sha256" and not k.startswith("_")}
    raw = json.dumps(body, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
    return hashlib.sha256(raw).hexdigest()


def seal_record(rec: dict[str, Any]) -> dict[str, Any]:
    """Return a shallow copy of rec with its canonical record_sha256 populated."""
    out = dict(rec)
    out["record_sha256"] = compute_record_sha256(out)
    return out


def verify_record_seal(rec: dict[str, Any]) -> bool:
    """True iff the record holds a valid canonical SHA-256 seal."""
    digest = rec.get("record_sha256")
    if not isinstance(digest, str) or not _SHA256_RE.match(digest):
        return False
    return digest == compute_record_sha256(rec)


def _validate_programs(programs: dict[str, str]) -> dict[str, str]:
    if not isinstance(programs, dict) or not programs:
        raise RecordError("programs must be a non-empty {name: sha256} mapping")
    out: dict[str, str] = {}
    for name, digest in programs.items():
        if not isinstance(name, str) or not name:
            raise RecordError(f"invalid program name: {name!r}")
        if not isinstance(digest, str) or not _SHA256_RE.match(digest):
            raise RecordError(f"invalid sha256 for program {name!r}: {digest!r}")
        out[name] = digest
    return out


def _validate_task(task: dict[str, Any]) -> dict[str, Any]:
    if not isinstance(task, dict):
        raise RecordError("task must be a mapping")
    if not isinstance(task.get("id"), str) or not task["id"]:
        raise RecordError("task.id must be a non-empty string")
    if not isinstance(task.get("nonce"), str) or not task["nonce"]:
        raise RecordError("task.nonce must be a non-empty string")
    fresh = task.get("fresh_ids")
    if not isinstance(fresh, dict) or not fresh:
        raise RecordError("task.fresh_ids must be a non-empty mapping")
    return dict(task)


def _atomic_replace_json(path: str, data: dict[str, Any]) -> None:
    folder = os.path.dirname(os.path.abspath(path))
    tmp = os.path.join(folder, f".{os.path.basename(path)}.tmp.{os.getpid()}")
    payload = (json.dumps(data, indent=2, sort_keys=True) + "\n").encode("utf-8")
    fd = os.open(tmp, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
    try:
        try:
            os.write(fd, payload)
        finally:
            os.close(fd)
        os.replace(tmp, path)
    except Exception:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        raise


def open_attempt(
    store_dir: str,
    *,
    attempt_id: str,
    started_at: str,
    programs: dict[str, str],
    harness: str,
    harness_version: str,
    model: str,
    task: dict[str, Any],
    registered: dict[str, Any],
    offered: dict[str, Any],
    budget_reservation: dict[str, Any],
) -> tuple[str, dict[str, Any]]:
    """Create and persist a new open attempt record BEFORE dispatch.

    Uses O_CREAT|O_EXCL so two tries can never overwrite the same attempt id.
    """
    if not isinstance(attempt_id, str) or not _SAFE_ID_RE.match(attempt_id):
        raise RecordError(f"invalid attempt_id: {attempt_id!r}")
    start_dt = parse_utc_timestamp(started_at)
    if not harness or not harness_version or not model:
        raise RecordError("harness, harness_version, and model are required")
    progs = _validate_programs(programs)
    task_clean = _validate_task(task)
    if not isinstance(registered, dict) or not isinstance(offered, dict):
        raise RecordError("registered and offered must be mappings")
    if not isinstance(budget_reservation, dict):
        raise RecordError("budget_reservation must be a mapping")
    reserved = budget_reservation.get("reserved_micro_usd")
    if not isinstance(reserved, int) or isinstance(reserved, bool) or reserved < 0:
        raise RecordError("budget_reservation.reserved_micro_usd must be a non-negative int")

    os.makedirs(store_dir, exist_ok=True)
    path = os.path.join(store_dir, f"{attempt_id}.json")
    rec: dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "attempt_id": attempt_id,
        "status": "open",
        "started_at": start_dt.strftime("%Y-%m-%dT%H:%M:%SZ"),
        "ended_at": None,
        "date": start_dt.strftime("%Y-%m-%d"),
        "programs": progs,
        "harness": harness,
        "harness_version": harness_version,
        "model": model,
        "task": task_clean,
        "registered": dict(registered),
        "offered": dict(offered),
        "budget": {
            "reservation_id": budget_reservation.get("reservation_id"),
            "reserved_micro_usd": reserved,
            "actual_micro_usd": None,
            "settled": False,
        },
        "witness": None,
        "tool_calls": None,
        "errors": {
            "unexpected": None,
            "expected_refusals": None,
            "validation_errors": None,
            "missing_tool_errors": None,
        },
        "tokens": {
            "input": None,
            "cache_read": None,
            "cache_create": None,
            "output": None,
            "total": None,
        },
        "turns": None,
        "elapsed_ms": None,
        "outcome": None,
        "transcript_path": None,
    }
    sealed = seal_record(rec)
    payload = (json.dumps(sealed, indent=2, sort_keys=True) + "\n").encode("utf-8")
    try:
        fd = os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
    except FileExistsError as exc:
        raise RecordError(f"attempt record already exists: {attempt_id}") from exc
    try:
        os.write(fd, payload)
    finally:
        os.close(fd)
    return path, sealed


def close_attempt(
    path: str,
    *,
    ended_at: str,
    outcome: str,
    witness: dict[str, Any] | None,
    tool_calls: list[dict[str, Any]] | None,
    errors: dict[str, int | None] | None,
    tokens: dict[str, int | None] | None,
    turns: int | None,
    elapsed_ms: int | None,
    actual_micro_usd: int | None,
    settled: bool,
    transcript_path: str | None = None,
) -> dict[str, Any]:
    """Close an open attempt record ONCE. Refuses any second close."""
    with open(path, encoding="utf-8") as f:
        existing = json.load(f)
    if existing.get("status") != "open":
        raise AlreadyClosedError(
            f"attempt {existing.get('attempt_id')!r} is already {existing.get('status')!r} and cannot be closed again"
        )
    if not verify_record_seal(existing):
        raise RecordError(f"attempt {existing.get('attempt_id')!r} seal failed before close")
    if outcome not in TERMINAL_OUTCOMES:
        raise RecordError(f"invalid terminal outcome: {outcome!r}")
    start_dt = parse_utc_timestamp(existing["started_at"])
    end_dt = parse_utc_timestamp(ended_at)
    if end_dt < start_dt:
        raise RecordError(f"ended_at {ended_at!r} is before started_at {existing['started_at']!r}")
    if actual_micro_usd is not None and (
        not isinstance(actual_micro_usd, int) or isinstance(actual_micro_usd, bool) or actual_micro_usd < 0
    ):
        raise RecordError("actual_micro_usd must be None or a non-negative int")
    if turns is not None and (not isinstance(turns, int) or isinstance(turns, bool) or turns < 0):
        raise RecordError("turns must be None or a non-negative int")
    if elapsed_ms is not None and (not isinstance(elapsed_ms, int) or isinstance(elapsed_ms, bool) or elapsed_ms < 0):
        raise RecordError("elapsed_ms must be None or a non-negative int")

    updated = dict(existing)
    updated["status"] = "closed"
    updated["ended_at"] = end_dt.strftime("%Y-%m-%dT%H:%M:%SZ")
    updated["outcome"] = outcome
    updated["witness"] = dict(witness) if isinstance(witness, dict) else None
    updated["tool_calls"] = list(tool_calls) if tool_calls is not None else None
    updated["errors"] = dict(errors) if isinstance(errors, dict) else None
    updated["tokens"] = dict(tokens) if isinstance(tokens, dict) else None
    updated["turns"] = turns
    updated["elapsed_ms"] = elapsed_ms
    budget = dict(existing["budget"])
    budget["actual_micro_usd"] = actual_micro_usd
    budget["settled"] = bool(settled)
    updated["budget"] = budget
    updated["transcript_path"] = transcript_path
    sealed = seal_record(updated)
    _atomic_replace_json(path, sealed)
    return sealed


def is_unclosed(rec: dict[str, Any]) -> bool:
    """True when an attempt record never reached a valid closed state."""
    return (
        rec.get("status") != "closed"
        or rec.get("ended_at") is None
        or rec.get("outcome") not in TERMINAL_OUTCOMES
    )


def effective_outcome(rec: dict[str, Any]) -> str:
    """Outcome used by the judge: unclosed attempts count as failed; witness overrides agent claims."""
    if is_unclosed(rec):
        return "failed"
    witness = rec.get("witness")
    if not isinstance(witness, dict) or witness.get("passed") is not True:
        return "failed"
    return str(rec["outcome"])


def load_attempt(path: str) -> dict[str, Any]:
    """Load one attempt JSON. Corrupt/truncated files return an explicit unclosed record rather than disappearing."""
    stem = os.path.splitext(os.path.basename(path))[0]
    try:
        with open(path, encoding="utf-8") as f:
            data = json.load(f)
        if not isinstance(data, dict):
            raise ValueError("top-level JSON is not an object")
        data["_path"] = path
        return data
    except (OSError, ValueError, json.JSONDecodeError) as exc:
        return {
            "schema_version": SCHEMA_VERSION,
            "attempt_id": stem,
            "status": "corrupt",
            "started_at": None,
            "ended_at": None,
            "date": None,
            "harness": None,
            "harness_version": None,
            "model": None,
            "task": None,
            "witness": None,
            "outcome": None,
            "_path": path,
            "_corrupt_error": str(exc),
        }


def load_attempts(store_dir: str) -> list[dict[str, Any]]:
    """Load every attempt record in store_dir in deterministic filename order."""
    if not os.path.isdir(store_dir):
        return []
    out: list[dict[str, Any]] = []
    for name in sorted(os.listdir(store_dir)):
        if name.startswith(".") or not name.endswith(".json"):
            continue
        out.append(load_attempt(os.path.join(store_dir, name)))
    return out


# ---- Tool call correlation (by id, never adjacency) ----


def _codex_output_is_error(output: Any) -> bool:
    if isinstance(output, dict):
        if output.get("is_error") is True:
            return True
        code = output.get("exit_code")
        return isinstance(code, int) and code != 0
    if isinstance(output, str):
        try:
            parsed = json.loads(output)
            if isinstance(parsed, dict):
                if parsed.get("is_error") is True:
                    return True
                code = parsed.get("exit_code")
                return isinstance(code, int) and code != 0
        except json.JSONDecodeError:
            pass
    return False


def _classify_error_kind(text: str, explicit_kind: str | None = None, rpc_code: int | None = None) -> str | None:
    if explicit_kind in ("validation", "missing_tool"):
        return explicit_kind
    if rpc_code == -32601:
        return "missing_tool"
    if rpc_code == -32602:
        return "validation"
    low = text.lower()
    if "no such tool" in low or "unknown tool" in low or "tool not found" in low:
        return "missing_tool"
    if "invalid argument" in low or "validation" in low or "missing required" in low:
        return "validation"
    return None


def correlate_tool_calls(
    events: Iterable[dict[str, Any]],
    *,
    expected_refusal_ids: Iterable[str] = (),
    expected_refusal_matcher: Callable[[dict[str, Any], dict[str, Any] | None], bool] | None = None,
) -> dict[str, Any]:
    """Correlate tool calls and results strictly by call id (never adjacency).

    Matches Pi, Claude (including split assistant messages), Codex, MCP tool/RPC errors,
    and normalized eval events. Ignores spoofed tool_use entries inside user messages.
    Expected refusals are NOT counted as unexpected errors; all retries are retained.
    """
    expected_ids = set(expected_refusal_ids)
    calls_order: list[str] = []
    calls_by_id: dict[str, dict[str, Any]] = {}
    results_by_id: dict[str, dict[str, Any]] = {}
    mcp_orphan_errors: list[dict[str, Any]] = []

    def add_call(call_id: str, name: str, arguments: Any, source: str, message_id: str | None = None) -> None:
        if not call_id or call_id in calls_by_id:
            return
        calls_order.append(call_id)
        calls_by_id[call_id] = {
            "id": call_id,
            "name": name,
            "arguments": arguments,
            "source": source,
            "message_id": message_id,
        }

    def add_result(
        call_id: str,
        *,
        is_error: bool,
        content: Any,
        expected_refusal: bool = False,
        error_kind: str | None = None,
        rpc_code: int | None = None,
    ) -> None:
        if not call_id or call_id in results_by_id:
            return
        results_by_id[call_id] = {
            "is_error": bool(is_error),
            "content": content,
            "expected_refusal": bool(expected_refusal),
            "error_kind": error_kind,
            "rpc_code": rpc_code,
        }

    for ev in events:
        if not isinstance(ev, dict):
            continue
        etype = ev.get("type")

        # 1. Normalized eval events
        if etype == "tool_call":
            add_call(str(ev.get("id", "")), str(ev.get("name", "")), ev.get("arguments"), "eval", ev.get("message_id"))
            continue
        if etype == "tool_result":
            add_result(
                str(ev.get("id") or ev.get("tool_call_id") or ""),
                is_error=ev.get("is_error") is True,
                content=ev.get("content", ""),
                expected_refusal=ev.get("expected_refusal") is True,
                error_kind=ev.get("error_kind"),
            )
            continue

        # 2. MCP exchange results / RPC errors (even without a core call)
        if etype in ("mcp_result", "mcp_rpc_error"):
            cid = str(ev.get("id", ""))
            tool_name = str(ev.get("tool") or ev.get("name") or "")
            rpc_code = ev.get("code") if isinstance(ev.get("code"), int) else None
            is_err = True if etype == "mcp_rpc_error" else (ev.get("isError") is True or ev.get("is_error") is True)
            content = ev.get("message") if etype == "mcp_rpc_error" else ev.get("content", "")
            ekind = _classify_error_kind(str(content), ev.get("error_kind"), rpc_code)
            if cid and cid in calls_by_id:
                add_result(
                    cid,
                    is_error=is_err,
                    content=content,
                    expected_refusal=ev.get("expected_refusal") is True,
                    error_kind=ekind,
                    rpc_code=rpc_code,
                )
            elif cid:
                add_call(cid, tool_name, ev.get("arguments"), "mcp")
                add_result(
                    cid,
                    is_error=is_err,
                    content=content,
                    expected_refusal=ev.get("expected_refusal") is True,
                    error_kind=ekind,
                    rpc_code=rpc_code,
                )
            elif is_err:
                mcp_orphan_errors.append(
                    {
                        "id": f"mcp-orphan-{len(mcp_orphan_errors) + 1}",
                        "name": tool_name,
                        "is_error": True,
                        "expected_refusal": False,
                        "missing_result": False,
                        "error_kind": ekind,
                    }
                )
            continue

        # 3. Pi transcript messages
        if etype == "message":
            msg = ev.get("message")
            if not isinstance(msg, dict):
                continue
            role = msg.get("role")
            if role == "assistant":
                content = msg.get("content")
                if isinstance(content, list):
                    for item in content:
                        if isinstance(item, dict) and item.get("type") == "toolCall":
                            add_call(
                                str(item.get("id", "")),
                                str(item.get("name", "")),
                                item.get("arguments"),
                                "pi",
                                msg.get("id"),
                            )
            elif role == "toolResult":
                add_result(
                    str(msg.get("toolCallId", "")),
                    is_error=msg.get("isError") is True,
                    content=msg.get("content", ""),
                    expected_refusal=msg.get("expectedRefusal") is True,
                    error_kind=msg.get("errorKind"),
                )
            continue

        # 4. Claude transcript messages (outer type must be "assistant" for tool_use!)
        if etype == "assistant":
            msg = ev.get("message")
            if isinstance(msg, dict) and msg.get("role") == "assistant":
                content = msg.get("content")
                if isinstance(content, list):
                    for item in content:
                        if isinstance(item, dict) and item.get("type") == "tool_use":
                            add_call(
                                str(item.get("id", "")),
                                str(item.get("name", "")),
                                item.get("input"),
                                "claude",
                                msg.get("id"),
                            )
            continue
        if etype == "user":
            # Only structured tool_result items are accepted here; tool_use inside user messages is ignored.
            msg = ev.get("message")
            if isinstance(msg, dict) and msg.get("role") == "user":
                content = msg.get("content")
                if isinstance(content, list):
                    for item in content:
                        if isinstance(item, dict) and item.get("type") == "tool_result":
                            # Strict bool check: text like "is_error: false" never counts as a bool flag.
                            is_err = item.get("is_error") is True
                            add_result(
                                str(item.get("tool_use_id", "")),
                                is_error=is_err,
                                content=item.get("content", ""),
                                expected_refusal=item.get("expected_refusal") is True,
                                error_kind=item.get("error_kind"),
                            )
            continue

        # 5. Codex response_item events
        if etype == "response_item":
            payload = ev.get("payload")
            if not isinstance(payload, dict):
                continue
            ptype = payload.get("type")
            if ptype == "function_call":
                add_call(
                    str(payload.get("call_id", "")),
                    str(payload.get("name", "")),
                    payload.get("arguments"),
                    "codex",
                )
            elif ptype == "function_call_output":
                out = payload.get("output", "")
                add_result(
                    str(payload.get("call_id", "")),
                    is_error=_codex_output_is_error(out),
                    content=out,
                    expected_refusal=payload.get("expected_refusal") is True,
                )

    correlated: list[dict[str, Any]] = []
    unexpected = 0
    expected_refusals = 0
    validation_errors = 0
    missing_tool_errors = 0
    missing_results = 0

    for cid in calls_order:
        call = calls_by_id[cid]
        res = results_by_id.get(cid)
        if res is None:
            missing_results += 1
            unexpected += 1
            correlated.append(
                {
                    "id": cid,
                    "name": call["name"],
                    "source": call["source"],
                    "is_error": True,
                    "expected_refusal": False,
                    "missing_result": True,
                    "error_kind": "missing_result",
                }
            )
            continue

        is_err = res["is_error"]
        is_exp_refusal = (
            res["expected_refusal"]
            or cid in expected_ids
            or (expected_refusal_matcher is not None and bool(expected_refusal_matcher(call, res)))
        )
        ekind = _classify_error_kind(str(res.get("content", "")), res.get("error_kind"), res.get("rpc_code")) if is_err else None
        if is_exp_refusal:
            expected_refusals += 1
        elif is_err:
            unexpected += 1
            if ekind == "validation":
                validation_errors += 1
            elif ekind == "missing_tool":
                missing_tool_errors += 1

        correlated.append(
            {
                "id": cid,
                "name": call["name"],
                "source": call["source"],
                "is_error": is_err,
                "expected_refusal": is_exp_refusal,
                "missing_result": False,
                "error_kind": ekind,
            }
        )

    for orphan in mcp_orphan_errors:
        unexpected += 1
        if orphan["error_kind"] == "validation":
            validation_errors += 1
        elif orphan["error_kind"] == "missing_tool":
            missing_tool_errors += 1
        correlated.append(orphan)

    return {
        "calls": correlated,
        "total_calls": len(correlated),
        "errors": {
            "unexpected": unexpected,
            "expected_refusals": expected_refusals,
            "validation_errors": validation_errors,
            "missing_tool_errors": missing_tool_errors,
            "missing_results": missing_results,
        },
    }


# ---- Streaming usage & turn extraction (latest revision replaces earlier) ----


def extract_usage(events: Iterable[dict[str, Any]]) -> tuple[dict[str, int | None], int | None]:
    """Extract (tokens, turns) from assistant usage events.

    When the same message_id streams multiple usage snapshots, the latest snapshot REPLACES
    the earlier count (never summed, never counted as an extra turn).
    Missing usage is returned as None (not known), NEVER 0.
    """
    by_msg: dict[str, dict[str, int] | None] = {}
    anon_seq = 0

    for ev in events:
        if not isinstance(ev, dict):
            continue
        msg: dict[str, Any] | None = None
        if ev.get("type") == "assistant" and isinstance(ev.get("message"), dict):
            msg = ev["message"]
        elif ev.get("type") == "message" and isinstance(ev.get("message"), dict) and ev["message"].get("role") == "assistant":
            msg = ev["message"]
        elif ev.get("type") == "usage":
            msg = ev
        if msg is None:
            continue

        mid = msg.get("id") or msg.get("message_id")
        if not isinstance(mid, str) or not mid:
            anon_seq += 1
            mid = f"__anon_{anon_seq}"

        usage = msg.get("usage")
        if not isinstance(usage, dict):
            # Preserve missing observation explicitly as None rather than coercing to 0.
            by_msg[mid] = None
            continue

        inp = usage.get("input_tokens")
        out = usage.get("output_tokens")
        cr = usage.get("cache_read_input_tokens", 0)
        cc = usage.get("cache_creation_input_tokens", 0)
        if (
            not isinstance(inp, int)
            or isinstance(inp, bool)
            or not isinstance(out, int)
            or isinstance(out, bool)
            or not isinstance(cr, int)
            or isinstance(cr, bool)
            or not isinstance(cc, int)
            or isinstance(cc, bool)
            or inp < 0
            or out < 0
            or cr < 0
            or cc < 0
        ):
            by_msg[mid] = None
            continue

        # Latest revision for this message_id replaces any earlier count.
        by_msg[mid] = {
            "input": inp,
            "cache_read": cr,
            "cache_create": cc,
            "output": out,
        }

    if not by_msg:
        return (
            {"input": None, "cache_read": None, "cache_create": None, "output": None, "total": None},
            None,
        )

    turns = len(by_msg)
    if any(v is None for v in by_msg.values()):
        return (
            {"input": None, "cache_read": None, "cache_create": None, "output": None, "total": None},
            turns,
        )

    inp_sum = sum(v["input"] for v in by_msg.values() if v is not None)
    cr_sum = sum(v["cache_read"] for v in by_msg.values() if v is not None)
    cc_sum = sum(v["cache_create"] for v in by_msg.values() if v is not None)
    out_sum = sum(v["output"] for v in by_msg.values() if v is not None)
    return (
        {
            "input": inp_sum,
            "cache_read": cr_sum,
            "cache_create": cc_sum,
            "output": out_sum,
            "total": inp_sum + cr_sum + cc_sum + out_sum,
        },
        turns,
    )
