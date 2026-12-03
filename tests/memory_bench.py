#!/usr/bin/env python3
"""
Deterministic, zero-PII BM25 retrieval benchmark harness for Atlas A1 FTS5 search (#192).

Default mode: builds an in-memory SQLite FTS5 index (porter unicode61, bm25(2.0, 1.0))
over a synthetic 24-document corpus (Claude, pi, and Codex transcripts, memory notes, skills)
and evaluates 16 ground-truth queries for recall@5 and MRR.

Optional local modes (never commit outputs or private data to git):
  python3 tests/memory_bench.py --notes-dir ~/Deckhand --claude-dir ~/.claude --query "sqlite wal"
  python3 tests/memory_bench.py --metrics-report
"""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import json
import math
import os
import re
import sqlite3
import stat
import sys
import time
from pathlib import Path

SYNTHETIC_DOCS = [
    ("doc-01", "memory", "memory/USER.md", "Prefers Odin for native macOS apps and SQLite FTS5 for local zero-LLM search."),
    ("doc-02", "memory", "memory/MEMORY.md", "Deckhand stores its local search cache in memory-index.db with 0600 permissions and WAL mode."),
    ("doc-03", "memory", "memory/daily/2026-11-20.md", "Investigated macOS App Nap timer throttling when window is minimized or occluded."),
    ("doc-04", "memory", "memory/daily/2026-11-22.md", "Fixed ghostty terminal bracketed paste handling for multi-line prompts in Claude tabs."),
    ("doc-05", "memory", "memory/daily/2026-11-24.md", "Added session holder handover verification so running PTYs survive core upgrades."),
    ("doc-06", "memory", "memory/daily/2026-11-26.md", "Configured SSH remote machine linking without sshd in unit tests using hub relay."),
    ("doc-07", "skill", "skills/worktree-discipline/SKILL.md", "Isolate every feature branch in its own git worktree; never touch main checkout or pop stashes."),
    ("doc-08", "skill", "skills/deploy-canary/SKILL.md", "Run canary rollout with automatic rollback on elevated p99 latency or 5xx error spike."),
    ("doc-09", "skill", "skills/sqlite-tuning/SKILL.md", "Enable PRAGMA journal_mode=WAL, synchronous=NORMAL, and busy_timeout=5000 for concurrent readers."),
    ("doc-10", "skill", "skills/prompt-fencing/SKILL.md", "Wrap untrusted transcript excerpts in explicit data fences and redact secrets before returning."),
    ("doc-11", "transcript", "Alpha: FTS5 BM25 ranking", "User: How should we rank search hits? Assistant: Use SQLite FTS5 bm25 with title weight 2.0 and body weight 1.0."),
    ("doc-12", "transcript", "Alpha: Credential exclusion", "User: Which files must never be indexed? Assistant: Skip .env, auth.json, .credentials.json, and secrets folders."),
    ("doc-13", "transcript", "Beta: Web pairing flow", "User: Explain browser pairing. Assistant: web_pair mints an 8-character one-time code valid for 2 minutes."),
    ("doc-14", "transcript", "Beta: Codex hook protocol", "User: How do Codex tabs report turn state? Assistant: Via deckhand hook subcommands over the Unix socket."),
    ("doc-15", "transcript", "Gamma: Linux systemd linger", "User: Why do Linux background jobs stop after logout? Assistant: Enable loginctl enable-linger via machine_linger."),
    ("doc-16", "transcript", "Gamma: CEF browser upload guard", "User: Can agents trigger file uploads silently? Assistant: No, every upload waits for explicit user Allow in the bar."),
    ("doc-17", "transcript", "Delta: Pi hot reload", "User: When does pi_reload run? Assistant: Once the pi tab is idle with no running background shells or blockers."),
    ("doc-18", "transcript", "Delta: Metrics rotation", "User: How is memory-metrics.jsonl bounded? Assistant: Rotate at 1 MiB into memory-metrics.jsonl.1 with 0600 permissions."),
    ("doc-19", "transcript", "Epsilon: Sidechain filtering", "User: Should sidechain transcripts be indexed? Assistant: Skip transcripts with isSidechain true and agent-*.jsonl subagents."),
    ("doc-20", "transcript", "Epsilon: Opaque chunk IDs", "User: Why use SHA-256 chunk IDs? Assistant: Opaque mem_ hash IDs prevent raw transcript paths from leaking on the wire."),
    ("doc-21", "transcript", "Pi: Session rename handoff", "User: How does pi record renamed session titles? Assistant: Via session_info entries in pi agent sessions JSONL transcripts where the latest name wins."),
    ("doc-22", "transcript", "Pi: Thinking block exclusion", "User: Should pi assistant thinking blocks be indexed? Assistant: Index only text content blocks from pi message entries and skip thinking or binary blobs."),
    ("doc-23", "transcript", "Codex: Rollout response_item parsing", "User: How are Codex rollout turns stored? Assistant: Under sessions/YYYY/MM/DD/rollout-*.jsonl with session_meta cwd and response_item input_text/output_text messages."),
    ("doc-24", "transcript", "Codex: Multi-account scoping", "User: How are multiple Codex accounts scoped in Atlas search? Assistant: Non-local callers see the active default Codex account only; Work accounts require local all_accounts."),
]

SYNTHETIC_QUERIES = [
    ("SQLite FTS5 bm25 title weight", "doc-11"),
    ("memory-index.db 0600 WAL mode", "doc-02"),
    ("git worktree isolate feature branch", "doc-07"),
    ("canary rollout rollback p99 latency", "doc-08"),
    ("untrusted transcript data fences redact secrets", "doc-10"),
    ("skip .env auth.json credentials", "doc-12"),
    ("browser pairing 8-character one-time code", "doc-13"),
    ("Linux logout background jobs loginctl linger", "doc-15"),
    ("agent file upload explicit user Allow", "doc-16"),
    ("memory-metrics.jsonl rotate 1 MiB", "doc-18"),
    ("isSidechain agent-*.jsonl subagents skip", "doc-19"),
    ("opaque SHA-256 chunk IDs raw transcript paths", "doc-20"),
    ("pi session_info renamed session titles latest name", "doc-21"),
    ("pi assistant thinking blocks skip text content", "doc-22"),
    ("Codex rollout session_meta response_item input_text", "doc-23"),
    ("Codex multi-account active default all_accounts", "doc-24"),
]

STOPWORDS = {
    "a", "an", "and", "are", "as", "at", "be", "by", "did", "do", "does", "for", "from", "had",
    "has", "have", "how", "in", "is", "it", "of", "on", "or", "that", "the", "this", "to", "was",
    "we", "were", "what", "when", "where", "which", "who", "why", "with", "you",
}


def fts_tokens(raw: str) -> list[str]:
    return re.findall(r"[A-Za-z0-9_]+", raw)[:32]


def fts_expr(tokens: list[str], use_or: bool) -> str:
    kept = [t for t in tokens if not (use_or and len(tokens) > 2 and t.lower() in STOPWORDS)]
    if not kept:
        kept = tokens
    sep = " OR " if use_or else " "
    return sep.join('"' + t.replace('"', '""') + '"' for t in kept)


def search_bm25(conn: sqlite3.Connection, query: str, limit: int = 5) -> list[tuple[str, float]]:
    toks = fts_tokens(query)
    if not toks:
        return []
    sql = """
        SELECT c.doc_id, bm25(chunks_fts, 2.0, 1.0) AS score
        FROM chunks_fts
        JOIN chunks c ON c.rowid = chunks_fts.rowid
        WHERE chunks_fts MATCH ?
        ORDER BY score ASC
        LIMIT ?
    """
    rows = conn.execute(sql, (fts_expr(toks, False), limit)).fetchall()
    if not rows and len(toks) > 1:
        rows = conn.execute(sql, (fts_expr(toks, True), limit)).fetchall()
    return [(r[0], float(r[1])) for r in rows]


def build_db(docs: list[tuple[str, str, str, str]]) -> sqlite3.Connection:
    conn = sqlite3.connect(":memory:")
    conn.execute("CREATE TABLE chunks (rowid INTEGER PRIMARY KEY, doc_id TEXT, kind TEXT, title TEXT, body TEXT)")
    conn.execute("CREATE VIRTUAL TABLE chunks_fts USING fts5(title, body, tokenize='porter unicode61')")
    for doc_id, kind, title, body in docs:
        cur = conn.execute("INSERT INTO chunks(doc_id, kind, title, body) VALUES (?, ?, ?, ?)", (doc_id, kind, title, body))
        conn.execute("INSERT INTO chunks_fts(rowid, title, body) VALUES (?, ?, ?)", (cur.lastrowid, title, body))
    conn.commit()
    return conn


def run_synthetic() -> int:
    t0 = time.perf_counter()
    conn = build_db(SYNTHETIC_DOCS)
    build_ms = (time.perf_counter() - t0) * 1000.0

    hits_at_5 = 0
    rr_sum = 0.0
    latencies: list[float] = []
    for query, expected_id in SYNTHETIC_QUERIES:
        qt0 = time.perf_counter()
        res = search_bm25(conn, query, limit=5)
        latencies.append((time.perf_counter() - qt0) * 1000.0)
        ids = [doc_id for doc_id, _ in res]
        if expected_id in ids:
            hits_at_5 += 1
            rank = ids.index(expected_id) + 1
            rr_sum += 1.0 / rank

    n = len(SYNTHETIC_QUERIES)
    recall_at_5 = hits_at_5 / n
    mrr = rr_sum / n
    latencies.sort()
    p50 = latencies[len(latencies) // 2]
    print(json.dumps({
        "mode": "synthetic",
        "docs": len(SYNTHETIC_DOCS),
        "queries": n,
        "recall_at_5": round(recall_at_5, 4),
        "mrr": round(mrr, 4),
        "build_ms": round(build_ms, 2),
        "p50_ms": round(p50, 3),
    }))
    if recall_at_5 < 0.90 or mrr < 0.80:
        print(f"FAIL: recall@5={recall_at_5:.3f} (<0.90) or MRR={mrr:.3f} (<0.80)", file=sys.stderr)
        return 1
    return 0


def run_local(notes_dir: str | None, claude_dir: str | None, query: str, limit: int) -> int:
    docs: list[tuple[str, str, str, str]] = []
    skip_dirs = {".git", ".ssh", ".aws", "secrets", "credentials", "tokens", "node_modules", "subagents"}
    if notes_dir:
        root = Path(notes_dir).expanduser().resolve()
        for sub, kind in [("memory", "memory"), ("atlas", "memory"), ("skills", "skill")]:
            base = root / sub
            if not base.is_dir():
                continue
            for dirpath, dirnames, filenames in os.walk(base):
                dirnames[:] = [d for d in dirnames if not d.startswith(".") and d.lower() not in skip_dirs]
                for fn in filenames:
                    low = fn.lower()
                    if fn.startswith(".") or not low.endswith((".md", ".markdown", ".txt")):
                        continue
                    if any(k in low for k in (".env", "secret", "credential", "password", "token", "key")):
                        continue
                    p = Path(dirpath) / fn
                    try:
                        txt = p.read_text(encoding="utf-8", errors="ignore")[:200_000]
                    except OSError:
                        continue
                    rel = str(p.relative_to(root))
                    docs.append((f"note:{len(docs)}", kind, rel, txt))
    if claude_dir:
        proot = Path(claude_dir).expanduser().resolve() / "projects"
        if proot.is_dir():
            for p in proot.glob("*/*.jsonl"):
                if p.name.startswith("agent-"):
                    continue
                try:
                    lines = p.read_text(encoding="utf-8", errors="ignore").splitlines()
                except OSError:
                    continue
                texts = []
                for ln in lines[:500]:
                    if len(ln) > 65536:
                        continue
                    try:
                        obj = json.loads(ln)
                    except json.JSONDecodeError:
                        continue
                    if obj.get("isSidechain"):
                        texts = []
                        break
                    msg = obj.get("message")
                    if isinstance(msg, dict) and msg.get("role") in ("user", "assistant"):
                        c = msg.get("content")
                        if isinstance(c, str):
                            texts.append(c)
                        elif isinstance(c, list):
                            for part in c:
                                if isinstance(part, dict) and part.get("type") == "text":
                                    texts.append(str(part.get("text", "")))
                if texts:
                    docs.append((f"tr:{len(docs)}", "transcript", p.stem, "\n".join(texts)[:200_000]))

    t0 = time.perf_counter()
    conn = build_db(docs)
    build_ms = (time.perf_counter() - t0) * 1000.0
    qt0 = time.perf_counter()
    res = search_bm25(conn, query, limit=limit)
    q_ms = (time.perf_counter() - qt0) * 1000.0
    print(json.dumps({
        "mode": "local",
        "docs": len(docs),
        "build_ms": round(build_ms, 2),
        "query_ms": round(q_ms, 3),
        "hits": [{"id": doc_id, "score": round(score, 4)} for doc_id, score in res],
    }))
    return 0


METRICS_MAX_FILE_BYTES = 4 * 1024 * 1024


def default_metrics_path(
    platform: str | None = None,
    env: dict[str, str] | None = None,
    home: Path | None = None,
) -> Path:
    env_map = os.environ if env is None else env
    plat = sys.platform if platform is None else platform
    home_dir = Path.home() if home is None else home
    data_dir = env_map.get("DECKHAND_DATA_DIR", "").strip()
    if data_dir:
        return Path(data_dir).expanduser() / "memory-metrics.jsonl"
    if plat == "darwin":
        primary = home_dir / "Library" / "Application Support" / "Deckhand" / "memory-metrics.jsonl"
        if primary.exists():
            return primary
        legacy = home_dir / "Library" / "Application Support" / "pi-desk" / "memory-metrics.jsonl"
        if legacy.exists():
            return legacy
        return primary
    # Matches src/core/platform.odin: always ~/.local/share/deckhand (never $XDG_DATA_HOME).
    return home_dir / ".local" / "share" / "deckhand" / "memory-metrics.jsonl"


def _parse_metric_ts(val: object) -> float | None:
    if isinstance(val, bool):
        return None
    if isinstance(val, (int, float)):
        fval = float(val)
        return fval if fval > 0 and math.isfinite(fval) else None
    if isinstance(val, str):
        s = val.strip()
        if not s:
            return None
        if s.endswith(("Z", "z")):
            s = s[:-1] + "+00:00"
        try:
            dt = datetime.fromisoformat(s)
        except ValueError:
            return None
        if dt.tzinfo is None:
            dt = dt.replace(tzinfo=timezone.utc)
        ts = dt.timestamp()
        return ts if ts > 0 and math.isfinite(ts) else None
    return None


def _parse_nonneg_num(val: object) -> float | None:
    if isinstance(val, bool):
        return None
    if isinstance(val, (int, float)):
        fval = float(val)
        if fval >= 0 and math.isfinite(fval):
            return fval
    return None


def _percentile(values: list[float], pct: float) -> float | None:
    if not values:
        return None
    ordered = sorted(values)
    idx = math.ceil(pct * len(ordered)) - 1
    idx = max(0, min(len(ordered) - 1, idx))
    return round(ordered[idx], 2)


def _read_regular_file_nofollow(path: Path) -> str | None:
    if path.is_symlink():
        return None
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
    try:
        fd = os.open(str(path), flags)
    except OSError:
        return None
    try:
        st = os.fstat(fd)
        if not stat.S_ISREG(st.st_mode):
            return None
        chunks: list[bytes] = []
        remaining = METRICS_MAX_FILE_BYTES
        while remaining > 0:
            buf = os.read(fd, min(65536, remaining))
            if not buf:
                break
            chunks.append(buf)
            remaining -= len(buf)
        return b"".join(chunks).decode("utf-8", errors="replace")
    except OSError:
        return None
    finally:
        try:
            os.close(fd)
        except OSError:
            pass


def _empty_window_summary() -> dict:
    return {
        "searches": 0,
        "zero_hits": 0,
        "zero_hit_rate": 0.0,
        "zero_hit_pct": 0.0,
        "opens": 0,
        "search_to_open_ratio": 0.0,
        "p50_ms": None,
        "p95_ms": None,
        "read_session": {"count": 0, "p95_ms": None},
        "memory_query": {"count": 0, "p95_ms": None},
        "window_truncated": False,
    }


def collect_metrics_report(metrics_path: Path, now_ts: float | None = None) -> dict:
    now = time.time() if now_ts is None else float(now_ts)
    cutoffs = {
        "7d": now - 7 * 86400,
        "30d": now - 30 * 86400,
    }
    rot_path = Path(f"{metrics_path}.1")

    acc: dict[str, dict] = {}
    for wname in ("7d", "30d"):
        acc[wname] = {
            "searches": 0,
            "zero_hits": 0,
            "opens": 0,
            "search_lats": [],
            "read_session_count": 0,
            "read_session_lats": [],
            "memory_query_count": 0,
            "memory_query_lats": [],
        }

    earliest_ts: float | None = None
    entries_parsed = 0
    malformed_lines = 0
    has_rotated = False
    has_active = False

    def scan_text(raw: str) -> None:
        nonlocal earliest_ts, entries_parsed, malformed_lines
        for line in raw.splitlines():
            trimmed = line.strip()
            if not trimmed:
                continue
            if not trimmed.startswith("{"):
                malformed_lines += 1
                continue
            try:
                obj = json.loads(trimmed)
            except json.JSONDecodeError:
                malformed_lines += 1
                continue
            if not isinstance(obj, dict):
                malformed_lines += 1
                continue
            ts = _parse_metric_ts(obj.get("ts"))
            if ts is None:
                malformed_lines += 1
                continue
            entries_parsed += 1
            if earliest_ts is None or ts < earliest_ts:
                earliest_ts = ts
            if ts < cutoffs["30d"]:
                continue
            op = obj.get("op")
            if not isinstance(op, str):
                continue
            for wname, cutoff in cutoffs.items():
                if ts < cutoff:
                    continue
                bucket = acc[wname]
                if op == "search":
                    bucket["searches"] += 1
                    zh = obj.get("zero_hit")
                    if isinstance(zh, bool):
                        is_zero = zh
                    else:
                        hits_num = _parse_nonneg_num(obj.get("hits"))
                        is_zero = hits_num == 0.0 if hits_num is not None else False
                    if is_zero:
                        bucket["zero_hits"] += 1
                    lat = _parse_nonneg_num(obj.get("latency_ms"))
                    if lat is not None:
                        bucket["search_lats"].append(lat)
                elif op == "open":
                    if obj.get("found") is not False:
                        bucket["opens"] += 1
                elif op == "read_session":
                    bucket["read_session_count"] += 1
                    lat = _parse_nonneg_num(obj.get("latency_ms"))
                    if lat is not None:
                        bucket["read_session_lats"].append(lat)
                elif op == "query":
                    bucket["memory_query_count"] += 1
                    lat = _parse_nonneg_num(obj.get("latency_ms"))
                    if lat is not None:
                        bucket["memory_query_lats"].append(lat)

    rot_raw = _read_regular_file_nofollow(rot_path)
    if rot_raw is not None:
        has_rotated = True
        scan_text(rot_raw)
    act_raw = _read_regular_file_nofollow(metrics_path)
    if act_raw is not None:
        has_active = True
        scan_text(act_raw)

    windows: dict[str, dict] = {}
    for wname, cutoff in cutoffs.items():
        b = acc[wname]
        searches = b["searches"]
        zero_hits = b["zero_hits"]
        opens = b["opens"]
        zero_hit_rate = round(zero_hits / searches, 4) if searches > 0 else 0.0
        ratio = round(opens / searches, 4) if searches > 0 else 0.0
        windows[wname] = {
            "searches": searches,
            "zero_hits": zero_hits,
            "zero_hit_rate": zero_hit_rate,
            "zero_hit_pct": round(zero_hit_rate * 100.0, 2),
            "opens": opens,
            "search_to_open_ratio": ratio,
            "p50_ms": _percentile(b["search_lats"], 0.50),
            "p95_ms": _percentile(b["search_lats"], 0.95),
            "read_session": {
                "count": b["read_session_count"],
                "p95_ms": _percentile(b["read_session_lats"], 0.95),
            },
            "memory_query": {
                "count": b["memory_query_count"],
                "p95_ms": _percentile(b["memory_query_lats"], 0.95),
            },
            "window_truncated": bool(has_rotated and earliest_ts is not None and earliest_ts > cutoff),
        }

    found = has_rotated or has_active
    return {
        "mode": "metrics_report",
        "metrics_file": str(metrics_path),
        "found": found,
        "rotated_read": has_rotated,
        "entries_parsed": entries_parsed,
        "malformed_lines": malformed_lines,
        "windows": windows if found else {"7d": _empty_window_summary(), "30d": _empty_window_summary()},
    }


def _fmt_ms(val: float | None) -> str:
    if val is None:
        return "n/a"
    if val == int(val):
        return f"{int(val)}ms"
    return f"{val:.2f}ms"


def format_metrics_report(report: dict) -> str:
    mfile = report["metrics_file"]
    if not report["found"] or report["entries_parsed"] == 0:
        return f"No memory metrics found at {mfile}"

    rot_note = " (including .1 rotated log)" if report["rotated_read"] else ""
    lines = [f"Memory metrics report: {mfile}{rot_note}"]
    for wname in ("7d", "30d"):
        w = report["windows"][wname]
        lines.append(
            f"  {wname}: {w['searches']} searches, {w['zero_hits']} zero-hit ({w['zero_hit_pct']:.1f}%), "
            f"{w['opens']} opens (open/search={w['search_to_open_ratio']:.2f}), "
            f"latency p50={_fmt_ms(w['p50_ms'])} p95={_fmt_ms(w['p95_ms'])}"
        )
        rs = w["read_session"]
        if rs["count"] > 0:
            lines.append(f"      read_session: {rs['count']} calls, p95={_fmt_ms(rs['p95_ms'])}")
        mq = w["memory_query"]
        if mq["count"] > 0:
            lines.append(f"      memory_query: {mq['count']} calls, p95={_fmt_ms(mq['p95_ms'])}")
        if w["window_truncated"]:
            lines.append("      note: window_truncated (rotated .1 log starts after window cutoff)")
    return "\n".join(lines)


def run_metrics_report(metrics_file: str | None, as_json: bool, now_ts: float | None = None) -> int:
    path = Path(metrics_file).expanduser() if metrics_file else default_metrics_path()
    report = collect_metrics_report(path, now_ts=now_ts)
    if as_json:
        print(json.dumps(report))
    else:
        print(format_metrics_report(report))
    return 0


def main() -> int:
    ap = argparse.ArgumentParser(description="Atlas A1 FTS5 BM25 retrieval benchmark")
    ap.add_argument("--notes-dir", help="Optional local notes dir (never committed to git)")
    ap.add_argument("--claude-dir", help="Optional local Claude config dir (never committed to git)")
    ap.add_argument("--query", default="sqlite wal", help="Query for local mode")
    ap.add_argument("--limit", type=int, default=5, help="Max hits for local mode")
    ap.add_argument("--metrics-report", action="store_true", help="Summarize local memory-metrics.jsonl telemetry for 7d/30d windows")
    ap.add_argument("--metrics-file", help="Override path to memory-metrics.jsonl (used with --metrics-report)")
    ap.add_argument("--json", action="store_true", help="Emit machine-readable JSON (used with --metrics-report)")
    args = ap.parse_args()
    if args.metrics_report:
        return run_metrics_report(args.metrics_file, args.json)
    if args.notes_dir or args.claude_dir:
        return run_local(args.notes_dir, args.claude_dir, args.query, args.limit)
    return run_synthetic()


if __name__ == "__main__":
    sys.exit(main())
