"""Support table generator and tamper verifier for agent evals.

The support table is generated purely from attempt records through judge.evaluate.
Hand-editing any cell, row, or metadata turns verify_table RED.
"""
from __future__ import annotations

import datetime
import hashlib
import json
import re
from typing import Any

import judge as judge_mod

_FOOTER_RE = re.compile(
    r"^<!-- generated-by: tests/agent-evals/table\.py; "
    r"records-sha256: ([0-9a-f]{64}); body-sha256: ([0-9a-f]{64}); table-sha256: ([0-9a-f]{64}) -->$"
)


def _records_digest(records: list[dict[str, Any]]) -> str:
    cleaned = [
        {k: v for k, v in r.items() if not k.startswith("_")}
        for r in sorted(records, key=lambda item: (str(item.get("harness", "")), str(item.get("attempt_id", ""))))
    ]
    raw = json.dumps(cleaned, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
    return hashlib.sha256(raw).hexdigest()


def _body_digest(body: str) -> str:
    return hashlib.sha256(body.encode("utf-8")).hexdigest()


def _table_digest(body: str, records_sha: str, body_sha: str) -> str:
    """Bind body and metadata checksums together so standalone verification catches metadata tampering."""
    payload = f"records-sha256:{records_sha}\nbody-sha256:{body_sha}\n".encode("utf-8") + body.encode("utf-8")
    return hashlib.sha256(payload).hexdigest()


def _status_label(status: str) -> str:
    if status == "passed":
        return "passed"
    if status in ("not_measured", "missing"):
        return "not measured"
    return "failed"


def _passed_cell(summary: judge_mod.HarnessSummary) -> str:
    if summary.status in ("not_measured", "missing"):
        return "not measured"
    return f"{summary.passed_attempts}/{summary.total_attempts}"


def generate_table(
    records: list[dict[str, Any]],
    baseline: dict[str, Any],
    *,
    today: datetime.date | str,
    min_tries: int | None = None,
) -> tuple[str, judge_mod.Verdict]:
    """Generate the Markdown harness support table purely from attempt records."""
    verdict = judge_mod.evaluate(records, baseline, today=today, min_tries=min_tries)
    lines = [
        "# Harness Support",
        "",
        f"Evaluated: {verdict.today}",
        "",
        "| Harness | Version | Date | Passed | Status |",
        "|---|---|---|---|---|",
    ]
    for harness, summary in verdict.harnesses.items():
        version = summary.version or "—"
        date = summary.date or "—"
        passed = _passed_cell(summary)
        status = _status_label(summary.status)
        lines.append(f"| {harness} | {version} | {date} | {passed} | {status} |")

    body = "\n".join(lines) + "\n"
    rec_sha = _records_digest(records)
    body_sha = _body_digest(body)
    table_sha = _table_digest(body, rec_sha, body_sha)
    footer = (
        f"<!-- generated-by: tests/agent-evals/table.py; "
        f"records-sha256: {rec_sha}; body-sha256: {body_sha}; table-sha256: {table_sha} -->\n"
    )
    return body + "\n" + footer, verdict


def verify_table(
    table_text: str,
    records: list[dict[str, Any]] | None = None,
    baseline: dict[str, Any] | None = None,
    *,
    today: datetime.date | str | None = None,
    min_tries: int | None = None,
) -> tuple[bool, str]:
    """Verify a support table has not been hand-edited and matches its attempt records."""
    if not isinstance(table_text, str) or not table_text.strip():
        return False, "empty support table"

    lines = table_text.splitlines()
    footer_line = lines[-1] if lines else ""
    m = _FOOTER_RE.match(footer_line)
    if not m:
        return False, "missing or malformed generator checksum footer"

    recorded_rec_sha, recorded_body_sha, recorded_table_sha = m.group(1), m.group(2), m.group(3)
    # Reconstruct body: everything before the trailing blank line + footer.
    if len(lines) < 2 or lines[-2] != "":
        return False, "table layout tampered (missing separator before footer)"
    body = "\n".join(lines[:-2]) + "\n"
    actual_body_sha = _body_digest(body)
    if actual_body_sha != recorded_body_sha:
        return False, "support table body checksum mismatch (table was hand-edited)"
    actual_table_sha = _table_digest(body, recorded_rec_sha, recorded_body_sha)
    if actual_table_sha != recorded_table_sha:
        return False, "support table metadata checksum mismatch (footer metadata was tampered)"

    if records is not None:
        actual_rec_sha = _records_digest(records)
        if actual_rec_sha != recorded_rec_sha:
            return False, "support table records-sha256 does not match current attempt records"
        if baseline is not None and today is not None:
            expected, _ = generate_table(records, baseline, today=today, min_tries=min_tries)
            if expected != table_text:
                return False, "regenerated support table differs from provided table"

    return True, "ok"
