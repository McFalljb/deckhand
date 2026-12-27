"""Durable monthly budget with atomic locking, worst-case reservation, and fail-closed checks.

All monetary amounts use exact integer micro-USD (1 USD = 1_000_000 micro-USD) to avoid float drift.
A single sibling .lock file serializes concurrent readers/writers across atomic os.replace commits.
"""
from __future__ import annotations

import contextlib
import datetime
import fcntl
import json
import math
import os
import re
import uuid
from dataclasses import dataclass
from typing import Any, Callable, Iterator

SCHEMA_VERSION = 1
MICRO_USD_PER_USD = 1_000_000
_MONTH_RE = re.compile(r"^\d{4}-\d{2}$")

# Number of fsync calls performed by this module (observable by tests; 1 per durable commit).
SYNC_COUNT = 0


class BudgetRefused(Exception):
    """Raised whenever launch or retry must be refused for budget/pricing/durability reasons."""


@dataclass(frozen=True)
class Reservation:
    reservation_id: str
    attempt_id: str
    month: str
    reserved_micro_usd: int
    children_micro_usd: int
    total_micro_usd: int


def _is_nonneg_int(val: Any) -> bool:
    return isinstance(val, int) and not isinstance(val, bool) and val >= 0


def _is_pos_int(val: Any) -> bool:
    return isinstance(val, int) and not isinstance(val, bool) and val > 0


def _is_finite_nonneg_number(val: Any) -> bool:
    if isinstance(val, bool) or not isinstance(val, (int, float)):
        return False
    return math.isfinite(val) and val >= 0


def _utc_now() -> str:
    return datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def check_state(state: dict[str, Any]) -> None:
    """Verify every invariant on a monthly balance state. Raises BudgetRefused on any violation."""
    if not isinstance(state, dict):
        raise BudgetRefused("budget state is not a JSON object")
    if state.get("schema_version") != SCHEMA_VERSION:
        raise BudgetRefused(f"unsupported budget schema_version: {state.get('schema_version')!r}")
    month = state.get("month")
    if not isinstance(month, str) or not _MONTH_RE.match(month):
        raise BudgetRefused(f"invalid budget month: {month!r}")
    limit = state.get("monthly_limit_micro_usd")
    spent = state.get("spent_micro_usd")
    if not _is_nonneg_int(limit) or not _is_nonneg_int(spent):
        raise BudgetRefused("budget limit and spent must be non-negative integers")
    reservations = state.get("reservations")
    if not isinstance(reservations, dict):
        raise BudgetRefused("budget reservations must be a mapping")

    active_reserved = 0
    for rid, r in reservations.items():
        if not isinstance(rid, str) or not rid or not isinstance(r, dict):
            raise BudgetRefused(f"malformed reservation entry: {rid!r}")
        status = r.get("status")
        if status not in ("reserved", "settled", "uncertain"):
            raise BudgetRefused(f"invalid reservation status {status!r} for {rid!r}")
        rmain = r.get("reserved_micro_usd")
        rchild = r.get("children_micro_usd")
        rtotal = r.get("total_micro_usd")
        if not _is_nonneg_int(rmain) or not _is_nonneg_int(rchild) or not _is_pos_int(rtotal):
            raise BudgetRefused(f"invalid reservation amounts for {rid!r}")
        if rmain + rchild != rtotal:
            raise BudgetRefused(f"reservation total mismatch for {rid!r}")
        if status in ("reserved", "uncertain"):
            active_reserved += rtotal
            if r.get("actual_micro_usd") is not None:
                raise BudgetRefused(f"unsettled reservation {rid!r} must have actual_micro_usd=None")
        else:
            actual = r.get("actual_micro_usd")
            if not _is_nonneg_int(actual):
                raise BudgetRefused(f"settled reservation {rid!r} missing valid actual_micro_usd")

    if active_reserved > limit:
        raise BudgetRefused(
            f"budget invariant broken: active_reserved({active_reserved}) > limit({limit})"
        )


def active_reserved_micro_usd(state: dict[str, Any]) -> int:
    return sum(
        r["total_micro_usd"]
        for r in state["reservations"].values()
        if r["status"] in ("reserved", "uncertain")
    )


def remaining_micro_usd(state: dict[str, Any]) -> int:
    return max(0, state["monthly_limit_micro_usd"] - state["spent_micro_usd"] - active_reserved_micro_usd(state))


def worst_case_cost_micro_usd(
    price_table: dict[str, dict[str, Any]],
    *,
    model: str,
    max_input_tokens: int | None,
    max_output_tokens: int | None,
    max_children: int | None = 0,
    child_model: str | None = None,
    child_max_input_tokens: int | None = None,
    child_max_output_tokens: int | None = None,
) -> tuple[int, int]:
    """Return (main_micro_usd, children_micro_usd) worst-case cost.

    Refuses missing prices, unbounded/non-positive token limits, or unbounded child counts.
    Prices in price_table are USD per 1,000,000 tokens:
      {model: {"input_usd_per_mtok": float, "output_usd_per_mtok": float}}
    """
    if not isinstance(price_table, dict) or not model or model not in price_table:
        raise BudgetRefused(f"missing price for model {model!r}")
    if not _is_pos_int(max_input_tokens) or not _is_pos_int(max_output_tokens):
        raise BudgetRefused("unbounded token limits: max_input_tokens and max_output_tokens must be positive ints")
    if not _is_nonneg_int(max_children):
        raise BudgetRefused("unbounded child count: max_children must be a non-negative int")

    def calc(m: str, in_tok: int, out_tok: int) -> int:
        entry = price_table.get(m)
        if not isinstance(entry, dict):
            raise BudgetRefused(f"missing price entry for model {m!r}")
        in_rate = entry.get("input_usd_per_mtok")
        out_rate = entry.get("output_usd_per_mtok")
        if not _is_finite_nonneg_number(in_rate) or not _is_finite_nonneg_number(out_rate):
            raise BudgetRefused(f"unbounded or invalid price rate for model {m!r}")
        # Rate is USD per 1e6 tokens -> micro-USD per token equals rate exactly!
        cost = math.ceil(in_tok * in_rate + out_tok * out_rate)
        if cost <= 0:
            raise BudgetRefused(f"computed non-positive worst-case price for model {m!r}")
        return int(cost)

    main_cost = calc(model, max_input_tokens, max_output_tokens)
    children_cost = 0
    if max_children > 0:
        c_model = child_model or model
        c_in = child_max_input_tokens if child_max_input_tokens is not None else max_input_tokens
        c_out = child_max_output_tokens if child_max_output_tokens is not None else max_output_tokens
        if not _is_pos_int(c_in) or not _is_pos_int(c_out):
            raise BudgetRefused("unbounded child token limits")
        children_cost = max_children * calc(c_model, c_in, c_out)

    return main_cost, children_cost


def _lock_path(balance_path: str) -> str:
    return balance_path + ".lock"


@contextlib.contextmanager
def _exclusive_lock(balance_path: str) -> Iterator[None]:
    folder = os.path.dirname(os.path.abspath(balance_path))
    if not os.path.isdir(folder):
        raise BudgetRefused(f"budget directory does not exist: {folder}")
    lock_file = _lock_path(balance_path)
    try:
        fd = os.open(lock_file, os.O_CREAT | os.O_RDWR, 0o600)
    except OSError as exc:
        raise BudgetRefused(f"cannot open budget lock file: {exc}") from exc
    try:
        fcntl.flock(fd, fcntl.LOCK_EX)
        try:
            yield
        finally:
            fcntl.flock(fd, fcntl.LOCK_UN)
    finally:
        os.close(fd)


def _read_state_unlocked(balance_path: str) -> dict[str, Any]:
    if not os.path.isfile(balance_path):
        raise BudgetRefused(f"no monthly balance file at {balance_path}")
    try:
        with open(balance_path, encoding="utf-8") as f:
            state = json.load(f)
    except (OSError, ValueError, json.JSONDecodeError) as exc:
        raise BudgetRefused(f"unreadable or corrupt monthly balance file: {exc}") from exc
    check_state(state)
    return state


def _write_state_atomic(
    balance_path: str,
    state: dict[str, Any],
    *,
    sync: bool = True,
    write_hook: Callable[[str], None] | None = None,
) -> None:
    global SYNC_COUNT
    check_state(state)
    folder = os.path.dirname(os.path.abspath(balance_path))
    tmp = os.path.join(folder, f".{os.path.basename(balance_path)}.tmp.{os.getpid()}.{uuid.uuid4().hex[:8]}")
    payload = (json.dumps(state, indent=2, sort_keys=True) + "\n").encode("utf-8")
    try:
        fd = os.open(tmp, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
        try:
            view = memoryview(payload)
            written = 0
            while written < len(view):
                n = os.write(fd, view[written:])
                if n <= 0:
                    raise OSError("short write on budget balance")
                written += n
            if write_hook is not None:
                write_hook(tmp)
            if sync:
                os.fsync(fd)
                SYNC_COUNT += 1
        finally:
            os.close(fd)
        os.replace(tmp, balance_path)
    except OSError as exc:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        raise BudgetRefused(f"failed to persist monthly balance: {exc}") from exc
    except Exception:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        raise


def init_budget(
    balance_path: str,
    *,
    month: str,
    monthly_limit_micro_usd: int,
    sync: bool = True,
) -> dict[str, Any]:
    """Create a fresh monthly balance file atomically."""
    if not isinstance(month, str) or not _MONTH_RE.match(month):
        raise BudgetRefused(f"invalid month: {month!r}")
    if not _is_nonneg_int(monthly_limit_micro_usd):
        raise BudgetRefused("monthly_limit_micro_usd must be a non-negative integer")
    os.makedirs(os.path.dirname(os.path.abspath(balance_path)), exist_ok=True)
    state: dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "month": month,
        "monthly_limit_micro_usd": monthly_limit_micro_usd,
        "spent_micro_usd": 0,
        "reservations": {},
    }
    with _exclusive_lock(balance_path):
        if os.path.lexists(balance_path):
            raise BudgetRefused(
                f"monthly balance already exists at {balance_path}: refusing destructive reinit"
            )
        _write_state_atomic(balance_path, state, sync=sync)
    return state


def read_budget(balance_path: str) -> dict[str, Any]:
    """Read and validate the durable monthly balance file under lock."""
    with _exclusive_lock(balance_path):
        return _read_state_unlocked(balance_path)


def reserve(
    balance_path: str,
    *,
    month: str,
    attempt_id: str,
    harness: str,
    task_id: str,
    worst_case_micro_usd: int,
    children_micro_usd: int = 0,
    now: str | None = None,
    sync: bool = True,
    write_hook: Callable[[str], None] | None = None,
) -> Reservation:
    """Atomically reserve worst-case cost (including children) BEFORE launch.

    Refuses if balance is missing/corrupt, month mismatches, amounts are invalid,
    remaining budget is insufficient, or the durable write fails.
    """
    if not attempt_id or not harness or not task_id:
        raise BudgetRefused("attempt_id, harness, and task_id are required")
    if not _is_pos_int(worst_case_micro_usd) or not _is_nonneg_int(children_micro_usd):
        raise BudgetRefused("reservation cost must be bounded positive integers")
    total = worst_case_micro_usd + children_micro_usd

    with _exclusive_lock(balance_path):
        state = _read_state_unlocked(balance_path)
        if state["month"] != month:
            raise BudgetRefused(f"balance month {state['month']!r} does not match requested month {month!r}")
        for existing in state["reservations"].values():
            if existing.get("attempt_id") == attempt_id:
                raise BudgetRefused(f"attempt {attempt_id!r} already has a budget reservation")
        avail = remaining_micro_usd(state)
        if total > avail:
            raise BudgetRefused(
                f"insufficient monthly budget: need {total} micro-USD, only {avail} remaining"
            )
        rid = f"res-{uuid.uuid4().hex[:16]}"
        state["reservations"][rid] = {
            "attempt_id": attempt_id,
            "harness": harness,
            "task_id": task_id,
            "reserved_micro_usd": worst_case_micro_usd,
            "children_micro_usd": children_micro_usd,
            "total_micro_usd": total,
            "created_at": now or _utc_now(),
            "settled_at": None,
            "status": "reserved",
            "actual_micro_usd": None,
        }
        if state["spent_micro_usd"] + active_reserved_micro_usd(state) > state["monthly_limit_micro_usd"]:
            raise BudgetRefused("budget invariant broken: reservation exceeds monthly limit")
        _write_state_atomic(balance_path, state, sync=sync, write_hook=write_hook)
        return Reservation(
            reservation_id=rid,
            attempt_id=attempt_id,
            month=month,
            reserved_micro_usd=worst_case_micro_usd,
            children_micro_usd=children_micro_usd,
            total_micro_usd=total,
        )


def settle(
    balance_path: str,
    reservation_id: str,
    *,
    actual_micro_usd: int | None,
    now: str | None = None,
    sync: bool = True,
) -> dict[str, Any]:
    """Settle a reservation after a try finishes.

    If actual_micro_usd is None (unknown spend after crash/ambiguous outcome),
    the reservation transitions to 'uncertain' and ALL reserved funds stay locked.
    """
    if actual_micro_usd is not None and not _is_nonneg_int(actual_micro_usd):
        raise BudgetRefused("actual_micro_usd must be None or a non-negative integer")

    with _exclusive_lock(balance_path):
        state = _read_state_unlocked(balance_path)
        entry = state["reservations"].get(reservation_id)
        if entry is None:
            raise BudgetRefused(f"unknown reservation_id: {reservation_id!r}")
        if entry["status"] == "settled":
            raise BudgetRefused(f"reservation {reservation_id!r} is already settled")

        ts = now or _utc_now()
        if actual_micro_usd is None:
            # Unknown spend stays reserved forever and forbids automatic retry.
            entry["status"] = "uncertain"
            entry["settled_at"] = ts
            entry["actual_micro_usd"] = None
        else:
            entry["status"] = "settled"
            entry["settled_at"] = ts
            entry["actual_micro_usd"] = actual_micro_usd
            state["spent_micro_usd"] += actual_micro_usd

        _write_state_atomic(balance_path, state, sync=sync)
        return dict(entry)


def can_retry(balance_path: str, attempt_or_reservation_id: str) -> bool:
    """False if the attempt/reservation is still reserved or uncertain (never auto-retry uncertain paid runs)."""
    state = read_budget(balance_path)
    for rid, entry in state["reservations"].items():
        if rid == attempt_or_reservation_id or entry.get("attempt_id") == attempt_or_reservation_id:
            return entry["status"] == "settled"
    return True


def assert_retry_allowed(balance_path: str, attempt_or_reservation_id: str) -> None:
    """Raise BudgetRefused if retrying an unclosed or uncertain paid attempt."""
    if not can_retry(balance_path, attempt_or_reservation_id):
        raise BudgetRefused(
            f"automatic retry refused for {attempt_or_reservation_id!r}: spend outcome is uncertain or unclosed"
        )
