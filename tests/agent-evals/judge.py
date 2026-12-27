"""One judge for planted failures, stand-ins, and real agent eval runs.

Missing/unmeasured observations are explicitly 'not_known' (never 0) and never pass.
Fewer than min_tries (default 5) of a task for a harness is 'not_measured' and never passes.
Unclosed attempts always count as failed and never disappear from totals.
"""
from __future__ import annotations

import datetime
import math
from dataclasses import dataclass, field
from typing import Any

import record as rec_mod

MEASURE_WRONG_RESULT = "wrong_result"
MEASURE_TOOL_ERRORS = "tool_errors"
MEASURE_TOO_MANY_TOKENS = "too_many_tokens"
MEASURE_TOO_MANY_TURNS = "too_many_turns"
MEASURE_SLOW_RUN = "slow_run"
MEASURE_UNCLOSED_ATTEMPT = "unclosed_attempt"
MEASURE_MISSING_HARNESS = "missing_harness"
MEASURE_STALE_OR_TAMPERED = "stale_or_tampered_record"
MEASURE_NOT_KNOWN = "not_known"
MEASURE_NOT_MEASURED = "not_measured"

DEFAULT_MIN_TRIES = 5
DEFAULT_ALPHA = 0.005


@dataclass(frozen=True)
class Finding:
    measure: str
    harness: str
    detail: str
    task_id: str | None = None
    attempt_id: str | None = None


@dataclass
class HarnessSummary:
    harness: str
    version: str | None
    date: str | None
    status: str  # "passed" | "failed" | "not_measured" | "missing"
    total_attempts: int
    passed_attempts: int
    failed_attempts: int
    unclosed_attempts: int
    tasks_measured: dict[str, int] = field(default_factory=dict)
    tasks_passed: dict[str, int] = field(default_factory=dict)
    tool_calls: int | None = None
    unexpected_tool_errors: int | None = None
    expected_refusals: int | None = None
    tool_error_rate: float | None = None
    mean_tokens: float | None = None
    mean_turns: float | None = None
    mean_elapsed_ms: float | None = None
    max_elapsed_ms: int | None = None


@dataclass
class Verdict:
    ok: bool
    today: str
    findings: list[Finding]
    harnesses: dict[str, HarnessSummary]

    @property
    def failed_measures(self) -> list[str]:
        seen: list[str] = []
        for f in self.findings:
            if f.measure not in seen:
                seen.append(f.measure)
        return seen


def _parse_date(value: datetime.date | str) -> datetime.date:
    if isinstance(value, datetime.datetime):
        return value.date()
    if isinstance(value, datetime.date):
        return value
    return datetime.date.fromisoformat(value)


def binomial_upper_tail(n: int, k: int, p: float) -> float:
    """Exact P(X >= k) for X ~ Binomial(n, p)."""
    if k <= 0:
        return 1.0
    if k > n:
        return 0.0
    if p <= 0.0:
        return 0.0
    if p >= 1.0:
        return 1.0
    q = 1.0 - p
    total = 0.0
    for i in range(k, n + 1):
        total += math.comb(n, i) * (p**i) * (q ** (n - i))
    return min(1.0, total)


def _is_nonneg_int(val: Any) -> bool:
    return isinstance(val, int) and not isinstance(val, bool) and val >= 0


def _harness_limits(baseline: dict[str, Any], harness: str) -> dict[str, Any]:
    defaults = dict(baseline.get("defaults") or {})
    overrides = (baseline.get("harnesses") or {}).get(harness) or {}
    defaults.update(overrides)
    return defaults


def evaluate(
    records: list[dict[str, Any]],
    baseline: dict[str, Any],
    *,
    today: datetime.date | str,
    min_tries: int | None = None,
) -> Verdict:
    """Evaluate attempt records against a frozen baseline.

    Every failure names its exact measure in Verdict.findings.
    """
    eval_date = _parse_date(today)
    today_str = eval_date.isoformat()
    min_tries_req = int(min_tries if min_tries is not None else baseline.get("min_tries_per_task", DEFAULT_MIN_TRIES))
    max_age_days = int(baseline.get("max_record_age_days", 0))
    required_harnesses = list(baseline.get("required_harnesses") or [])
    required_tasks = list(baseline.get("required_tasks") or [])

    findings: list[Finding] = []
    by_harness: dict[str, list[dict[str, Any]]] = {h: [] for h in required_harnesses}

    # Partition records by harness; never silently drop corrupt or harness-less records.
    for rec in records:
        h = rec.get("harness")
        if not isinstance(h, str) or not h:
            findings.append(
                Finding(
                    measure=MEASURE_UNCLOSED_ATTEMPT,
                    harness="<unknown>",
                    attempt_id=str(rec.get("attempt_id", "<unknown>")),
                    detail=f"corrupt or incomplete attempt record: {rec.get('_corrupt_error', 'missing harness')}",
                )
            )
            continue
        by_harness.setdefault(h, []).append(rec)

    summaries: dict[str, HarnessSummary] = {}
    all_harnesses = list(dict.fromkeys([*required_harnesses, *sorted(by_harness.keys())]))
    seen_attempt_ids: set[str] = set()

    for harness in all_harnesses:
        h_recs = by_harness.get(harness, [])
        limits = _harness_limits(baseline, harness)
        expected_version = limits.get("version") or limits.get("harness_version")
        expected_model = limits.get("model")

        if not h_recs:
            if harness in required_harnesses:
                findings.append(
                    Finding(
                        measure=MEASURE_MISSING_HARNESS,
                        harness=harness,
                        detail=f"required harness {harness!r} has 0 attempt records",
                    )
                )
            summaries[harness] = HarnessSummary(
                harness=harness,
                version=None,
                date=None,
                status="missing",
                total_attempts=0,
                passed_attempts=0,
                failed_attempts=0,
                unclosed_attempts=0,
            )
            continue

        versions: set[str] = set()
        models: set[str] = set()
        valid_dates: list[datetime.date] = []
        tasks_measured: dict[str, int] = {t: 0 for t in required_tasks}
        tasks_passed: dict[str, int] = {t: 0 for t in required_tasks}

        total_attempts = 0
        passed_attempts = 0
        closed_failed_attempts = 0
        unclosed_attempts = 0
        h_findings_start = len(findings)

        # Accumulators become None (not_known) if any closed attempt is missing that observation.
        tokens_vals: list[int] | None = []
        turns_vals: list[int] | None = []
        elapsed_vals: list[int] | None = []
        total_tool_calls: int | None = 0
        total_unexpected_errors: int | None = 0
        total_expected_refusals: int | None = 0

        for rec in h_recs:
            raw_aid = rec.get("attempt_id")
            aid = raw_aid if isinstance(raw_aid, str) and raw_aid else "<unknown>"
            task_obj = rec.get("task")
            tid = task_obj.get("id") if isinstance(task_obj, dict) and isinstance(task_obj.get("id"), str) else None

            # Require distinct, non-empty attempt IDs so one passing record cannot be counted 5x.
            if not isinstance(raw_aid, str) or not raw_aid:
                findings.append(
                    Finding(
                        measure=MEASURE_STALE_OR_TAMPERED,
                        harness=harness,
                        task_id=tid,
                        attempt_id=aid,
                        detail="attempt record is missing a valid attempt_id",
                    )
                )
                continue
            if raw_aid in seen_attempt_ids:
                findings.append(
                    Finding(
                        measure=MEASURE_STALE_OR_TAMPERED,
                        harness=harness,
                        task_id=tid,
                        attempt_id=aid,
                        detail=f"duplicate attempt_id {aid!r} (attempts must be distinct)",
                    )
                )
                continue
            seen_attempt_ids.add(raw_aid)

            total_attempts += 1
            if tid:
                tasks_measured[tid] = tasks_measured.get(tid, 0) + 1
                tasks_passed.setdefault(tid, 0)

            ver = rec.get("harness_version")
            if isinstance(ver, str) and ver:
                versions.add(ver)
            mod = rec.get("model")
            if isinstance(mod, str) and mod:
                models.add(mod)

            # 1. Unclosed / corrupt record: always counts as failed and never disappears.
            if rec_mod.is_unclosed(rec):
                unclosed_attempts += 1
                findings.append(
                    Finding(
                        measure=MEASURE_UNCLOSED_ATTEMPT,
                        harness=harness,
                        task_id=tid,
                        attempt_id=aid,
                        detail=f"attempt {aid!r} has status={rec.get('status')!r}, ended_at={rec.get('ended_at')!r}, outcome={rec.get('outcome')!r}",
                    )
                )
                continue

            # 1b. Enforce frozen harness_version and model against the baseline contract.
            if not isinstance(ver, str) or not ver:
                findings.append(
                    Finding(
                        measure=MEASURE_STALE_OR_TAMPERED,
                        harness=harness,
                        task_id=tid,
                        attempt_id=aid,
                        detail=f"attempt {aid!r} is missing harness_version",
                    )
                )
            elif expected_version is not None and ver != expected_version:
                findings.append(
                    Finding(
                        measure=MEASURE_STALE_OR_TAMPERED,
                        harness=harness,
                        task_id=tid,
                        attempt_id=aid,
                        detail=f"attempt {aid!r} harness_version={ver!r} does not match frozen baseline {expected_version!r}",
                    )
                )

            if not isinstance(mod, str) or not mod:
                findings.append(
                    Finding(
                        measure=MEASURE_STALE_OR_TAMPERED,
                        harness=harness,
                        task_id=tid,
                        attempt_id=aid,
                        detail=f"attempt {aid!r} is missing model",
                    )
                )
            elif expected_model is not None and mod != expected_model:
                findings.append(
                    Finding(
                        measure=MEASURE_STALE_OR_TAMPERED,
                        harness=harness,
                        task_id=tid,
                        attempt_id=aid,
                        detail=f"attempt {aid!r} model={mod!r} does not match frozen baseline {expected_model!r}",
                    )
                )

            # 2. Tamper & staleness checks (seal, started_at vs date, age vs today).
            if not rec_mod.verify_record_seal(rec):
                findings.append(
                    Finding(
                        measure=MEASURE_STALE_OR_TAMPERED,
                        harness=harness,
                        task_id=tid,
                        attempt_id=aid,
                        detail=f"attempt {aid!r} failed record_sha256 integrity seal",
                    )
                )
            rec_date_str = rec.get("date")
            started_str = rec.get("started_at")
            try:
                rec_date = _parse_date(str(rec_date_str))
                started_dt = rec_mod.parse_utc_timestamp(str(started_str))
                started_date = started_dt.date()
            except (ValueError, rec_mod.RecordError) as exc:
                findings.append(
                    Finding(
                        measure=MEASURE_STALE_OR_TAMPERED,
                        harness=harness,
                        task_id=tid,
                        attempt_id=aid,
                        detail=f"attempt {aid!r} has invalid date/started_at: {exc}",
                    )
                )
            else:
                if rec_date != started_date:
                    findings.append(
                        Finding(
                            measure=MEASURE_STALE_OR_TAMPERED,
                            harness=harness,
                            task_id=tid,
                            attempt_id=aid,
                            detail=f"attempt {aid!r} date={rec_date.isoformat()} does not match started_at={started_date.isoformat()}",
                        )
                    )
                elif rec_date > eval_date:
                    findings.append(
                        Finding(
                            measure=MEASURE_STALE_OR_TAMPERED,
                            harness=harness,
                            task_id=tid,
                            attempt_id=aid,
                            detail=f"attempt {aid!r} date={rec_date.isoformat()} is in the future relative to {today_str}",
                        )
                    )
                elif (eval_date - rec_date).days > max_age_days:
                    findings.append(
                        Finding(
                            measure=MEASURE_STALE_OR_TAMPERED,
                            harness=harness,
                            task_id=tid,
                            attempt_id=aid,
                            detail=(
                                f"attempt {aid!r} date={rec_date.isoformat()} is {(eval_date - rec_date).days}d old "
                                f"(max allowed {max_age_days}d relative to {today_str})"
                            ),
                        )
                    )
                else:
                    valid_dates.append(rec_date)

            # 3. Witness & outcome check (never trust agent's word; missing witness is not_known).
            witness = rec.get("witness")
            if not isinstance(witness, dict) or not isinstance(witness.get("passed"), bool):
                findings.append(
                    Finding(
                        measure=MEASURE_NOT_KNOWN,
                        harness=harness,
                        task_id=tid,
                        attempt_id=aid,
                        detail=f"attempt {aid!r} is missing witness.passed observation (not known, never 0/pass)",
                    )
                )
            else:
                if witness["passed"] is True and rec.get("outcome") == "passed":
                    passed_attempts += 1
                    if tid:
                        tasks_passed[tid] = tasks_passed.get(tid, 0) + 1
                else:
                    closed_failed_attempts += 1

            # 4. Tokens (missing -> not_known, never 0).
            tokens = rec.get("tokens")
            tok_total = tokens.get("total") if isinstance(tokens, dict) else None
            if not _is_nonneg_int(tok_total):
                tokens_vals = None
                findings.append(
                    Finding(
                        measure=MEASURE_NOT_KNOWN,
                        harness=harness,
                        task_id=tid,
                        attempt_id=aid,
                        detail=f"attempt {aid!r} is missing tokens.total (not known, never 0)",
                    )
                )
            elif tokens_vals is not None:
                tokens_vals.append(tok_total)

            # 5. Turns (missing -> not_known, never 0).
            turns = rec.get("turns")
            if not _is_nonneg_int(turns):
                turns_vals = None
                findings.append(
                    Finding(
                        measure=MEASURE_NOT_KNOWN,
                        harness=harness,
                        task_id=tid,
                        attempt_id=aid,
                        detail=f"attempt {aid!r} is missing turns (not known, never 0)",
                    )
                )
            elif turns_vals is not None:
                turns_vals.append(turns)

            # 6. Elapsed time (missing -> not_known, never 0).
            elapsed_ms = rec.get("elapsed_ms")
            if not _is_nonneg_int(elapsed_ms):
                elapsed_vals = None
                findings.append(
                    Finding(
                        measure=MEASURE_NOT_KNOWN,
                        harness=harness,
                        task_id=tid,
                        attempt_id=aid,
                        detail=f"attempt {aid!r} is missing elapsed_ms (not known, never 0)",
                    )
                )
            elif elapsed_vals is not None:
                elapsed_vals.append(elapsed_ms)

            # 7. Tool calls & errors (missing -> not_known, never 0; expected refusals != errors).
            tcalls = rec.get("tool_calls")
            errs = rec.get("errors")
            unexp = errs.get("unexpected") if isinstance(errs, dict) else None
            exp_ref = errs.get("expected_refusals") if isinstance(errs, dict) else None
            if not isinstance(tcalls, list) or not _is_nonneg_int(unexp) or not _is_nonneg_int(exp_ref):
                total_tool_calls = None
                total_unexpected_errors = None
                total_expected_refusals = None
                findings.append(
                    Finding(
                        measure=MEASURE_NOT_KNOWN,
                        harness=harness,
                        task_id=tid,
                        attempt_id=aid,
                        detail=f"attempt {aid!r} is missing tool_calls, errors.unexpected, or errors.expected_refusals (not known, never 0)",
                    )
                )
            elif total_tool_calls is not None and total_unexpected_errors is not None and total_expected_refusals is not None:
                total_tool_calls += len(tcalls)
                total_unexpected_errors += unexp
                total_expected_refusals += exp_ref

        if len(versions) > 1:
            findings.append(
                Finding(
                    measure=MEASURE_STALE_OR_TAMPERED,
                    harness=harness,
                    detail=f"mixed harness versions in one evaluation: {sorted(versions)}",
                )
            )
        if len(models) > 1:
            findings.append(
                Finding(
                    measure=MEASURE_STALE_OR_TAMPERED,
                    harness=harness,
                    detail=f"mixed models in one evaluation: {sorted(models)}",
                )
            )

        # Sample-size requirement: fewer than min_tries (default 5) of a task is not measured yet.
        not_measured = False
        tasks_to_check = required_tasks if required_tasks else list(tasks_measured.keys())
        for tid in tasks_to_check:
            cnt = tasks_measured.get(tid, 0)
            if cnt < min_tries_req:
                not_measured = True
                findings.append(
                    Finding(
                        measure=MEASURE_NOT_MEASURED,
                        harness=harness,
                        task_id=tid,
                        detail=f"task {tid!r} has {cnt} tries (< {min_tries_req} required: not measured yet)",
                    )
                )

        # Evaluate aggregate measures on this harness.
        closed_attempts = total_attempts - unclosed_attempts
        if closed_failed_attempts > 0:
            p_fail = float(limits.get("baseline_failure_rate", 0.0))
            alpha = float(limits.get("alpha", DEFAULT_ALPHA))
            max_fail_rate = limits.get("max_failure_rate")
            tail = binomial_upper_tail(total_attempts, closed_failed_attempts, p_fail)
            fail_rate = closed_failed_attempts / total_attempts
            exceeds_ceiling = max_fail_rate is not None and fail_rate > float(max_fail_rate)
            if tail < alpha or exceeds_ceiling:
                findings.append(
                    Finding(
                        measure=MEASURE_WRONG_RESULT,
                        harness=harness,
                        detail=(
                            f"{closed_failed_attempts}/{total_attempts} failed "
                            f"(baseline_p={p_fail:.3f}, tail_p={tail:.4g}, alpha={alpha})"
                        ),
                    )
                )

        tool_error_rate: float | None = None
        if total_tool_calls is not None and total_unexpected_errors is not None:
            tool_error_rate = (total_unexpected_errors / total_tool_calls) if total_tool_calls > 0 else 0.0
            max_err_rate = limits.get("max_tool_error_rate")
            max_err_count = limits.get("max_unexpected_tool_errors")
            if max_err_count is not None and total_unexpected_errors > int(max_err_count):
                findings.append(
                    Finding(
                        measure=MEASURE_TOOL_ERRORS,
                        harness=harness,
                        detail=f"unexpected tool errors {total_unexpected_errors} > max {int(max_err_count)}",
                    )
                )
            elif max_err_rate is not None and tool_error_rate > float(max_err_rate):
                findings.append(
                    Finding(
                        measure=MEASURE_TOOL_ERRORS,
                        harness=harness,
                        detail=(
                            f"tool error rate {tool_error_rate:.4f} ({total_unexpected_errors}/{total_tool_calls}) "
                            f"> max {float(max_err_rate):.4f}"
                        ),
                    )
                )

        mean_tokens: float | None = None
        if tokens_vals is not None and closed_attempts > 0 and tokens_vals:
            mean_tokens = sum(tokens_vals) / len(tokens_vals)
            max_tokens = limits.get("max_tokens")
            if max_tokens is not None and mean_tokens > float(max_tokens):
                findings.append(
                    Finding(
                        measure=MEASURE_TOO_MANY_TOKENS,
                        harness=harness,
                        detail=f"mean tokens {mean_tokens:.1f} > max {float(max_tokens):.1f}",
                    )
                )

        mean_turns: float | None = None
        if turns_vals is not None and closed_attempts > 0 and turns_vals:
            mean_turns = sum(turns_vals) / len(turns_vals)
            max_turns = limits.get("max_turns")
            if max_turns is not None and mean_turns > float(max_turns):
                findings.append(
                    Finding(
                        measure=MEASURE_TOO_MANY_TURNS,
                        harness=harness,
                        detail=f"mean turns {mean_turns:.2f} > max {float(max_turns):.2f}",
                    )
                )

        mean_elapsed_ms: float | None = None
        max_elapsed_observed: int | None = None
        if elapsed_vals is not None and closed_attempts > 0 and elapsed_vals:
            mean_elapsed_ms = sum(elapsed_vals) / len(elapsed_vals)
            max_elapsed_observed = max(elapsed_vals)
            max_elapsed = limits.get("max_elapsed_ms")
            max_mean_elapsed = limits.get("max_mean_elapsed_ms")
            if max_elapsed is not None and max_elapsed_observed > int(max_elapsed):
                findings.append(
                    Finding(
                        measure=MEASURE_SLOW_RUN,
                        harness=harness,
                        detail=f"max elapsed_ms {max_elapsed_observed} > max {int(max_elapsed)}",
                    )
                )
            elif max_mean_elapsed is not None and mean_elapsed_ms > float(max_mean_elapsed):
                findings.append(
                    Finding(
                        measure=MEASURE_SLOW_RUN,
                        harness=harness,
                        detail=f"mean elapsed_ms {mean_elapsed_ms:.1f} > max {float(max_mean_elapsed):.1f}",
                    )
                )

        h_findings = findings[h_findings_start:]
        non_sample_failures = [f for f in h_findings if f.measure != MEASURE_NOT_MEASURED]
        if non_sample_failures:
            status = "failed"
        elif not_measured:
            status = "not_measured"
        else:
            status = "passed"

        version_str = sorted(versions)[-1] if len(versions) == 1 else (",".join(sorted(versions)) if versions else None)
        latest_date = max(valid_dates).isoformat() if valid_dates else None

        summaries[harness] = HarnessSummary(
            harness=harness,
            version=version_str,
            date=latest_date,
            status=status,
            total_attempts=total_attempts,
            passed_attempts=passed_attempts,
            failed_attempts=closed_failed_attempts + unclosed_attempts,
            unclosed_attempts=unclosed_attempts,
            tasks_measured=tasks_measured,
            tasks_passed=tasks_passed,
            tool_calls=total_tool_calls,
            unexpected_tool_errors=total_unexpected_errors,
            expected_refusals=total_expected_refusals,
            tool_error_rate=tool_error_rate,
            mean_tokens=mean_tokens,
            mean_turns=mean_turns,
            mean_elapsed_ms=mean_elapsed_ms,
            max_elapsed_ms=max_elapsed_observed,
        )

    return Verdict(ok=len(findings) == 0, today=today_str, findings=findings, harnesses=summaries)
