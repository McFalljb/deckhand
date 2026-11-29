#!/usr/bin/env python3
"""
Deterministic, zero-PII BM25 retrieval benchmark harness for Atlas A1 FTS5 search (#192).

Default mode: builds an in-memory SQLite FTS5 index (porter unicode61, bm25(2.0, 1.0))
over a synthetic 24-document corpus (Claude, pi, and Codex transcripts, memory notes, skills)
and evaluates 16 ground-truth queries for recall@5 and MRR.

Optional local mode (never commit outputs or private data to git):
  python3 tests/memory_bench.py --notes-dir ~/Deckhand --claude-dir ~/.claude --query "sqlite wal"
"""

import argparse
import json
import os
import re
import sqlite3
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


def main() -> int:
    ap = argparse.ArgumentParser(description="Atlas A1 FTS5 BM25 retrieval benchmark")
    ap.add_argument("--notes-dir", help="Optional local notes dir (never committed to git)")
    ap.add_argument("--claude-dir", help="Optional local Claude config dir (never committed to git)")
    ap.add_argument("--query", default="sqlite wal", help="Query for local mode")
    ap.add_argument("--limit", type=int, default=5, help="Max hits for local mode")
    args = ap.parse_args()
    if args.notes_dir or args.claude_dir:
        return run_local(args.notes_dir, args.claude_dir, args.query, args.limit)
    return run_synthetic()


if __name__ == "__main__":
    sys.exit(main())
