#!/usr/bin/env python3
"""The self-improving loop's eval replay (plans: revision §8): what the loop would have seen on a past
day, with no record written after that day.

The limit: the index snapshot is frozen after the cutoff, so every tool_calls row was classified by
code written after it (is_polling, err_sig, dur_reliable, is_benign_err). The events are from before
the cutoff; how they are grouped and named is today's. check-leak proves no later rows, text, commits
or files; it cannot prove that classification was not tuned on later knowledge.

  prepare     build a replay root from a frozen index snapshot: the index cut at the cutoff, each
              repository as a fresh clone of its main branch as it was then, memory notes and files
              that existed unchanged then. plans/ and subagent artifacts are never copied.
  check-leak  check a replay root holds no record from after its cutoff, independently of prepare
              (exit 1 and one line per leak)
  evidence    the only way the replay's investigator reads: SQL on the cut index, a session's
              transcript, a regex over the root's files, read-only git in a cut repository
  rank        the ranked candidates on the cutoff day (the deterministic baseline step 2 replaces)
  score       where each answer-key item ranks; precision from a labelled sheet
  sheet       the top candidates that are not answer-key items, as a sheet for labelling
  placebo     how much untreated candidates drop on their own, per class

Private data (the config with the answer key, roots, sheets, reports) lives outside the repository.
Standard library only. Usage: scripts/loop-eval/replay.py COMMAND --help
"""
from __future__ import annotations

import argparse
import datetime as dt
import json
import os
import re
import shutil
import sqlite3
import statistics
import subprocess
import sys
import urllib.parse

DAY_MS = 86_400_000

# ---- ranking rules (frozen before the first score run; a change is listed with before/after scores) ----

WINDOW_DAYS = 14  # candidates come from the 14 days before the cutoff
BASELINE_DAYS = 28  # a slow op's own baseline: the 28 days before that window
RECENT_DAYS = 3  # still happening in the last 3 days: chronicity x RECENT_BONUS
RECENT_BONUS = 1.25
MIN_ROOT_SESSIONS = 2  # a candidate spans sessions; one session's loop is that session's problem
SLOW_MIN_CUR, SLOW_MIN_BASE = 3, 5  # the existing slow_step rule (atlas_problems.odin): reliable,
SLOW_RATIO, SLOW_MIN_DELTA_MS = 1.5, 10_000  # non-polling shell calls only (a wait tool waits on purpose)
SHELL_TOOLS = ("bash", "shell", "run_command", "bash_bg")  # tool_calls.odin TOOL_CALLS_SHELL_TOOLS
DEFAULT_STEP_S = 30.0  # seconds per model step when session_stats has no durations

# Normal work, never a candidate (is_benign_err already drops benign no-match exits in the index).
# Each entry: (pattern on the error signature, why).
NORMAL_WORK = [
    (re.compile(r"(?:^|[:> ])(?:rg|grep|egrep|fgrep|git grep):exit_1$"),
     "grep and rg exit 1 when no line matched; exit 2 is an error and stays"),
    (re.compile(r"finished <n> tests? in|tests: <n> failed|<n> tests? failed|all tests failed|the test failed"),
     "a test runner reporting failing tests is the edit-test loop working"),
    (re.compile(r"user doesn't want to proceed|tool use was rejected|user rejected"),
     "the user declined the call"),
]

# Read-time bridge dedup: a Claude row mirroring a pi call (tool_calls.odin TOOL_CALLS_DEDUP_PREDICATE_SQL;
# tests/loop_eval_test.py checks the two match).
DEDUP_PREDICATE_SQL = """NOT (s.harness = 'claude' AND tc.is_bridge_id = 1 AND EXISTS (
	SELECT 1 FROM tool_calls p JOIN sources ps ON ps.source_id = p.source_id
	WHERE p.is_bridge_id = 1 AND p.call_id_hash = tc.call_id_hash AND ps.harness = 'pi'))"""

ROOT_SQL = "CASE WHEN s.parent_session_id != '' THEN s.parent_session_id ELSE s.session_id END"

# The slow population, for rank and placebo alike: reliable, non-polling shell calls (tc, tl = its tool).
SLOW_ROWS_SQL = f"tc.dur_reliable = 1 AND tc.is_polling = 0 AND tl.val IN ({','.join(repr(t) for t in SHELL_TOOLS)})"


def die(msg: str) -> None:
    print(f"replay: {msg}", file=sys.stderr)
    sys.exit(2)


def parse_cutoff(s: str) -> dt.datetime:
    t = dt.datetime.fromisoformat(s.replace("Z", "+00:00"))
    if t.tzinfo is None:
        die(f"--cutoff needs a UTC offset: {s}")
    return t


def ms(t: dt.datetime) -> int:
    return int(t.timestamp() * 1000)


def utc_day(t: dt.datetime) -> str:
    """The UTC date the index gives a chunk written at t (memory_parsers.odin: the message's timestamp)."""
    return t.astimezone(dt.timezone.utc).strftime("%Y-%m-%d")


def tz_ms(t: dt.datetime) -> int:
    return int(t.utcoffset().total_seconds() * 1000)


def ro_uri(path: str) -> str:
    return f"file:{urllib.parse.quote(path)}?mode=ro&immutable=1"


def open_ro(path: str) -> sqlite3.Connection:
    if not os.path.isfile(path):
        die(f"no database at {path}")
    db = sqlite3.connect(ro_uri(path), uri=True)
    db.execute("PRAGMA query_only = 1")
    return db


def load_config(path: str) -> dict:
    with open(path) as f:
        cfg = json.load(f)
    return cfg


def expand(p: str) -> str:
    return os.path.realpath(os.path.expanduser(p))


def private_dir(path: str) -> None:
    os.makedirs(path, mode=0o700, exist_ok=True)
    os.chmod(path, 0o700)


def write_private(path: str, text: str) -> None:
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC | os.O_NOFOLLOW, 0o600)
    with os.fdopen(fd, "w") as f:
        f.write(text)


def git_env(ceiling: str | None = None) -> dict[str, str]:
    """A clean environment: nothing inherited that points git elsewhere (GIT_DIR, GIT_WORK_TREE, an
    external diff, a pager), no user or system config; with a ceiling, no repository above it."""
    env = {k: v for k, v in os.environ.items() if k in ("PATH", "HOME", "TMPDIR")}
    env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull, GIT_TERMINAL_PROMPT="0", GIT_OPTIONAL_LOCKS="0")
    if ceiling:
        env["GIT_CEILING_DIRECTORIES"] = ceiling
    return env


def git_run(*args: str, cwd: str | None = None, ceiling: str | None = None) -> subprocess.CompletedProcess:
    return subprocess.run(["git", *args], cwd=cwd, env=git_env(ceiling), capture_output=True, text=True)


def git(*args: str, cwd: str | None = None, check: bool = True, ceiling: str | None = None) -> str:
    p = git_run(*args, cwd=cwd, ceiling=ceiling)
    if check and p.returncode != 0:
        die(f"git {' '.join(args)}: {p.stderr.strip()}")
    return p.stdout


def cut_repo_dir(root: str, name: str) -> str:
    """A cut repository under root/repos: a plain name, a real .git folder (not a file or link that
    could point elsewhere)."""
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]*", name) or ".." in name:
        die(f"{name}: not a repository name")
    repo = os.path.join(root, "repos", name)
    dotgit = os.path.join(repo, ".git")
    if os.path.islink(repo) or os.path.islink(dotgit) or not os.path.isdir(dotgit):
        die(f"{name}: not a cut repository (no repos/{name}/.git folder)")
    return repo


def cut_git(root: str, repo: str, *args: str, check: bool = True) -> subprocess.CompletedProcess:
    """git on a cut repository only: its own .git, no repository above repos/ found."""
    p = git_run("--no-pager", "-c", "core.fsmonitor=false", f"--git-dir={os.path.join(repo, '.git')}", f"--work-tree={repo}",
                *args, cwd=repo, ceiling=os.path.join(root, "repos"))
    if check and p.returncode != 0:
        die(f"git {' '.join(args)}: {p.stderr.strip()}")
    return p


# ---- prepare ----

def is_shadow(name: str, fts: set[str]) -> bool:
    return any(name.startswith(f + "_") for f in fts)


def cut_index(snapshot: str, out_db: str, cutoff: dt.datetime) -> dict:
    """Copies the snapshot's rows from before the cutoff. A session still running at the cutoff keeps
    only what can be recomputed from its pre-cutoff rows; file stamps and sizes are stripped."""
    c_ms, c_s = ms(cutoff), ms(cutoff) // 1000
    c_day = utc_day(cutoff)  # chunk dates are whole UTC days: only days before the cutoff's
    os.close(os.open(out_db, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600))
    db = sqlite3.connect(f"file:{urllib.parse.quote(out_db)}", uri=True)
    db.execute("ATTACH DATABASE ? AS src", (ro_uri(snapshot),))
    objs = db.execute("SELECT type, name, sql FROM src.sqlite_master WHERE sql IS NOT NULL ORDER BY rowid").fetchall()
    fts = {n for t, n, s in objs if t == "table" and s.upper().startswith("CREATE VIRTUAL TABLE")}
    for t, n, s in objs:
        if n.startswith("sqlite_") or n in fts or is_shadow(n, fts):
            continue
        if t in ("table", "index"):
            db.execute(s)
    cols = lambda t: [r[1] for r in db.execute(f"PRAGMA src.table_info({t})")]  # noqa: E731
    with db:
        db.execute("INSERT INTO main.meta SELECT * FROM src.meta WHERE key != 'tool_calls_last_prune_s'")
        db.execute("INSERT INTO main.tool_calls SELECT * FROM src.tool_calls WHERE ts_ms > 0 AND ts_ms < ?", (c_ms,))
        db.execute("INSERT INTO main.chunks SELECT * FROM src.chunks WHERE kind = 'transcript' AND date < ?", (c_day,))
        # sessions: ended before the cutoff, or still running then with rows from before it
        db.execute("""CREATE TEMP TABLE keep AS
			SELECT s.path, s.source_id, s.date_ts < ? AND s.mtime_s < ? AS whole FROM (
				SELECT src.sources.path, src.sources.source_id, src.sources.mtime_ns / 1000000000 AS mtime_s,
					COALESCE(ss.date_ts, src.sources.mtime_ns / 1000000000) AS date_ts
				FROM src.sources LEFT JOIN src.session_stats ss ON ss.source_path = src.sources.path
				WHERE src.sources.kind = 'transcript') s
			WHERE s.date_ts < ?
			   OR EXISTS (SELECT 1 FROM main.tool_calls tc WHERE tc.source_id = s.source_id)
			   OR EXISTS (SELECT 1 FROM main.chunks c WHERE c.source_path = s.path)""", (c_s, c_s, c_s))
        sc = cols("sources")
        sel = []
        for col in sc:
            if col in ("size", "inode"):
                sel.append("0")
            elif col == "mtime_ns":
                sel.append(f"MIN(s.mtime_ns, {c_s * 1_000_000_000 - 1})")
            elif col == "updated_at":
                sel.append(f"MIN(s.updated_at, {c_s - 1})")
            elif col in ("episode_summary",):
                sel.append("CASE WHEN k.whole THEN s.episode_summary ELSE '' END")
            elif col in ("chunks_complete", "turn_count"):
                sel.append(f"CASE WHEN k.whole THEN s.{col} ELSE 0 END")
            else:
                sel.append(f"s.{col}")
        db.execute(f"INSERT INTO main.sources SELECT {', '.join(sel)} FROM src.sources s JOIN keep k ON k.path = s.path")
        db.execute("INSERT INTO main.session_stats SELECT ss.* FROM src.session_stats ss JOIN keep k ON k.path = ss.source_path WHERE k.whole")
        db.execute("DELETE FROM main.tool_calls WHERE source_id NOT IN (SELECT source_id FROM keep)")
        db.execute("DELETE FROM main.chunks WHERE source_path NOT IN (SELECT path FROM keep)")
    clamped = clamp_running_sessions(db, c_s)
    with db:
        used = "SELECT tool_id FROM main.tool_calls UNION SELECT op_id FROM main.tool_calls UNION SELECT err_sig_id FROM main.tool_calls UNION SELECT model_id FROM main.tool_calls"
        db.execute(f"INSERT INTO main.tool_strings SELECT * FROM src.tool_strings WHERE id IN ({used})")
        for t, n, s in objs:  # the full-text tables, rebuilt over the kept chunks only
            if n in fts:
                db.execute(s)
        if "transcript_fts" in fts:
            db.execute("INSERT INTO transcript_fts(rowid, title, body) SELECT rowid, title, body FROM chunks WHERE role != 'tool'")
        if "tool_fts" in fts:
            db.execute("INSERT INTO tool_fts(rowid, title, body) SELECT rowid, title, body FROM chunks WHERE role = 'tool'")
        db.execute("CREATE TABLE replay_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL)")
        db.execute("CREATE TABLE replay_clamped(source_path TEXT PRIMARY KEY)")
        db.executemany("INSERT INTO replay_clamped VALUES (?)", [(p,) for p in clamped])
        db.executemany("INSERT INTO replay_meta VALUES (?, ?)", [("cutoff", cutoff.isoformat()), ("snapshot", os.path.basename(snapshot))])
    db.execute("DETACH DATABASE src")
    counts = {t: db.execute(f"SELECT COUNT(*) FROM {t}").fetchone()[0] for t in ("tool_calls", "chunks", "sources", "session_stats", "tool_strings")}
    db.execute("VACUUM")
    db.close()
    counts["clamped_sessions"] = len(clamped)
    return counts


STATS_RECOMPUTED = ("tool_calls", "max_err_streak", "max_identical_call_streak", "turn_count")
STATS_KEPT = ("source_path", "session_id", "harness", "account_id", "project_root", "model", "title",
              "parent_session_id", "is_subagent", "agent_role")


def clamp_running_sessions(db: sqlite3.Connection, c_s: int) -> list[str]:
    """Sessions running at the cutoff: their counters are recomputed from the kept rows; every other
    counter (tokens, cost, duration, outcome, how it ended) keeps its column default."""
    running = db.execute("""SELECT k.path, k.source_id FROM keep k WHERE NOT k.whole""").fetchall()
    cols = [r[1] for r in db.execute("PRAGMA src.table_info(session_stats)")]
    out = []
    with db:
        for path, sid in running:
            row = db.execute(f"SELECT {', '.join(cols)} FROM src.session_stats WHERE source_path = ?", (path,)).fetchone()
            if row is None:
                continue
            calls = db.execute("SELECT is_error, tool_id, arg_hash, turn_idx, ts_ms FROM main.tool_calls WHERE source_id = ? ORDER BY ts_ms, id", (sid,)).fetchall()
            err = best_err = same = best_same = 0
            prev = None
            for is_err, tool, arg, _turn, _ts in calls:
                err = err + 1 if is_err else 0
                best_err = max(best_err, err)
                same = same + 1 if prev == (tool, arg) else 1
                prev = (tool, arg)
                best_same = max(best_same, same)
            rec = {"tool_calls": len(calls), "max_err_streak": best_err, "max_identical_call_streak": best_same if calls else 0,
                   "turn_count": len({c[3] for c in calls}),
                   "date_ts": max((c[4] // 1000 for c in calls), default=c_s - 1)}
            vals = []
            for col, v in zip(cols, row):
                if col in STATS_KEPT:
                    vals.append(v)
                elif col in rec:
                    vals.append(rec[col])
                else:
                    vals.append("" if isinstance(v, str) else 0.0 if isinstance(v, float) else 0)
            db.execute(f"INSERT INTO main.session_stats({', '.join(cols)}) VALUES ({', '.join('?' * len(cols))})", vals)
            out.append(path)
    return out


def main_tip_at(repo: str, branch: str, cutoff: dt.datetime) -> str:
    """The branch tip at the cutoff: from the reflog when it reaches back that far, else the last
    first-parent commit made before it."""
    iso = cutoff.astimezone(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    log = git("reflog", "show", "--date=unix", "--format=%gd", branch, cwd=repo, check=False).split()
    times = [int(x[x.index("{") + 1:-1]) for x in log if "{" in x]
    if times and min(times) <= cutoff.timestamp():
        sha = git("rev-parse", "--verify", "-q", f"{branch}@{{{iso}}}", cwd=repo, check=False).strip()
        if sha:
            return sha
    sha = git("rev-list", "-1", "--first-parent", f"--before={iso}", branch, cwd=repo).strip()
    if not sha:
        die(f"{repo}: no {branch} commit before {iso}")
    return sha


def inside_path(p: str, root: str) -> bool:
    r = os.path.realpath(root)
    return p == r or p.startswith(r + os.sep)


def cut_repo(src: str, branch: str, dest: str, cutoff: dt.datetime, history_days: int) -> str:
    """A fresh repository holding the branch as it was at the cutoff and its history from
    history_days before: one branch, no tags, no remote, nothing newer."""
    sha = main_tip_at(src, branch, cutoff)
    since = (cutoff - dt.timedelta(days=history_days)).astimezone(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    tip_ts = int(git("show", "-s", "--format=%ct", sha, cwd=src).strip())
    depth = [f"--shallow-since={since}"] if tip_ts > cutoff.timestamp() - history_days * 86400 else ["--depth=1"]
    git("init", "-q", "--initial-branch=replay", dest)
    git("fetch", "-q", "--no-tags", "--no-write-fetch-head", *depth, src, sha, cwd=dest)
    git("update-ref", "refs/heads/replay", sha, cwd=dest)
    git("checkout", "-q", "replay", cwd=dest)
    git("reflog", "expire", "--expire=all", "--all", cwd=dest)
    for dirpath, dirs, files in os.walk(dest):  # a link leading out of the root would read live files
        dirs[:] = [d for d in dirs if d != ".git"]
        for f in dirs + files:
            p = os.path.join(dirpath, f)
            if os.path.islink(p) and not inside_path(os.path.realpath(p), dest):
                os.unlink(p)
    return sha


MEM_ID = re.compile(r"<!--\s*\^(mem_[0-9a-z]+)\s*-->")
LOG_LINE = re.compile(r"^(\S+)\s+\S+\s+(\S+)\s+(add|replace|remove|edit|forget|archive)\s+(.*)$")


def norm_entry(s: str) -> str:
    s = MEM_ID.sub("", s)
    s = re.sub(r"^\s*-\s*", "", s)
    s = re.sub(r"^\[[^\]]*\]\s*", "", s)
    return " ".join(s.split())


def memory_dates(changes_log: str) -> list[tuple[float, str, str]]:
    """(ts, action, normalised text) from changes.log: an add's text, and a replace's new text."""
    out = []
    if not os.path.isfile(changes_log):
        return out
    with open(changes_log, errors="replace") as f:
        lines = f.read().splitlines()
    for line in lines:
        m = LOG_LINE.match(line)
        if not m:
            continue
        ts = dt.datetime.fromisoformat(m.group(1).replace("Z", "+00:00")).timestamp()
        text = m.group(4)
        if m.group(3) == "replace" and " -> " in text:
            text = text.split(" -> ", 1)[1]
        out.append((ts, m.group(3), norm_entry(text)))
    return out


def cut_memory(mem_dir: str, dest: str, cutoff: dt.datetime) -> dict:
    """A notes file unchanged since before the cutoff is kept whole. In one changed since, only entries
    changes.log shows written before the cutoff and not touched after it are kept: an entry with no
    dated record, a heading or any other line is dropped. A daily note is kept when its date and its
    file are both from before the cutoff. Copies keep a modification time before the cutoff."""
    log = memory_dates(os.path.join(mem_dir, "changes.log"))
    c = cutoff.timestamp()
    kept = dropped = 0
    private_dir(dest)
    files = ["USER.md", "MEMORY.md"]
    if os.path.isdir(os.path.join(mem_dir, "recall")):
        files += [os.path.join("recall", f) for f in sorted(os.listdir(os.path.join(mem_dir, "recall")))]
    for rel in files:
        p = os.path.join(mem_dir, rel)
        if not os.path.isfile(p) or os.path.islink(p):
            continue
        whole = os.lstat(p).st_mtime < c
        lines = []
        with open(p, errors="replace") as f:
            src_lines = f.readlines()
        for line in src_lines:
            if whole or not MEM_ID.search(line):
                if whole:
                    lines.append(line)
                    kept += bool(MEM_ID.search(line))
                continue
            text = norm_entry(line)
            hits = [(ts, act) for ts, act, t in log if t and (text.startswith(t) or t.startswith(text))]
            if hits and min(ts for ts, _ in hits) < c and all(ts < c for ts, _ in hits):
                lines.append(line)
                kept += 1
            else:
                dropped += 1
        os.makedirs(os.path.dirname(os.path.join(dest, rel)), mode=0o700, exist_ok=True)
        write_private(os.path.join(dest, rel), "".join(lines))
        t = os.lstat(p).st_mtime if whole else c - 1
        os.utime(os.path.join(dest, rel), (t, t))
    daily = os.path.join(mem_dir, "daily")
    if os.path.isdir(daily):
        os.makedirs(os.path.join(dest, "daily"), mode=0o700, exist_ok=True)
        for f in sorted(os.listdir(daily)):
            p = os.path.join(daily, f)
            if (re.fullmatch(r"\d{4}-\d{2}-\d{2}\.md", f) and f[:10] < cutoff.strftime("%Y-%m-%d")
                    and not os.path.islink(p) and os.lstat(p).st_mtime < c):
                shutil.copy2(p, os.path.join(dest, "daily", f), follow_symlinks=False)
    return {"memory_entries_kept": kept, "memory_entries_dropped": dropped}


def denied(path: str, deny: list[str]) -> bool:
    rp = os.path.realpath(path)
    return any(rp == d or rp.startswith(d + os.sep) for d in deny) or any(
        part in ("plans", "subagent-artifacts") for part in rp.split(os.sep))


def cut_files(src: str, dest: str, cutoff: dt.datetime, deny: list[str]) -> int:
    """Files not modified since before the cutoff, so their content is what it was then."""
    n = 0
    c = cutoff.timestamp()
    for root, dirs, files in os.walk(src):
        dirs[:] = sorted(d for d in dirs if not d.startswith(".") and not denied(os.path.join(root, d), deny))
        for f in sorted(files):
            p = os.path.join(root, f)
            if os.path.islink(p) or denied(p, deny) or os.lstat(p).st_mtime >= c:
                continue
            out = os.path.join(dest, os.path.relpath(p, src))
            os.makedirs(os.path.dirname(out), mode=0o700, exist_ok=True)
            shutil.copy2(p, out, follow_symlinks=False)
            n += 1
    return n


def cmd_prepare(a: argparse.Namespace) -> None:
    cfg = load_config(a.config)
    cutoff = parse_cutoff(a.cutoff)
    out = os.path.abspath(a.out)
    if os.path.exists(out):
        die(f"{out} exists; a replay root is built once")
    deny = [expand(d) for d in cfg.get("deny", [])]
    private_dir(out)
    report = {"cutoff": cutoff.isoformat()}
    report.update(cut_index(expand(a.snapshot), os.path.join(out, "index.db"), cutoff))
    private_dir(os.path.join(out, "repos"))
    repos = {}
    for r in cfg.get("repos", []):
        src = expand(r["path"])
        if not os.path.isdir(os.path.join(src, ".git")) and not os.path.isfile(os.path.join(src, "HEAD")):
            repos[r["name"]] = "skipped: not a repository"
            continue
        repos[r["name"]] = cut_repo(src, r.get("branch", "main"), os.path.join(out, "repos", r["name"]), cutoff, int(cfg.get("history_days", 90)))
    report["repos"] = repos
    if cfg.get("memory"):
        report.update(cut_memory(expand(cfg["memory"]), os.path.join(out, "memory"), cutoff))
    private_dir(os.path.join(out, "files"))
    files = {}
    for name, p in sorted(cfg.get("files", {}).items()):
        src = expand(p)
        files[name] = 0 if denied(src, deny) or not os.path.isdir(src) else cut_files(src, os.path.join(out, "files", name), cutoff, deny)
    report["files"] = files
    write_private(os.path.join(out, "prepare.json"), json.dumps(report, indent=2) + "\n")
    print(json.dumps(report, indent=2))


# ---- check-leak ----

def root_cutoff(root: str) -> dt.datetime:
    db = open_ro(os.path.join(root, "index.db"))
    v = db.execute("SELECT value FROM replay_meta WHERE key = 'cutoff'").fetchone()
    db.close()
    if not v:
        die(f"{root}: not a replay root")
    return parse_cutoff(v[0])


INDEX_TABLES = {"meta", "tool_strings", "tool_calls", "sources", "session_stats", "chunks", "replay_meta", "replay_clamped"}


def leaks_in_index(db_path: str, cutoff: dt.datetime, snapshot: str | None, tokens: list[str]) -> list[str]:
    c_ms, c_s = ms(cutoff), ms(cutoff) // 1000
    db = open_ro(db_path)
    out = []
    q = lambda sql, *p: db.execute(sql, p).fetchone()[0]  # noqa: E731
    tables = db.execute("SELECT name, sql FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'").fetchall()
    fts = {n for n, sql in tables if (sql or "").upper().startswith("CREATE VIRTUAL TABLE")}
    for n, _ in tables:  # a table this check does not know could hold anything
        if n not in INDEX_TABLES and n not in fts and not is_shadow(n, fts):
            if rows := q(f'SELECT COUNT(*) FROM "{n}"'):
                out.append(f"index: {rows} rows in a table check-leak does not know: {n}")
    for key, val in db.execute("SELECT key, value FROM meta"):  # a time in seconds or ms
        if re.fullmatch(r"\d{9,14}", str(val).strip()) and (c_s <= int(val) < 10**11 or int(val) >= c_ms):
            out.append(f"index: meta {key} holds a time at or after the cutoff")
    if n := q("SELECT COUNT(*) FROM tool_calls WHERE ts_ms >= ? OR ts_ms <= 0", c_ms):
        out.append(f"index: {n} tool_calls at or after the cutoff")
    if n := q("SELECT COUNT(*) FROM chunks WHERE kind != 'transcript' OR date >= ?", utc_day(cutoff)):
        out.append(f"index: {n} chunks from the cutoff day or later, or notes and skills as they are now")
    if n := q("SELECT COUNT(*) FROM sources WHERE mtime_ns >= ? OR updated_at >= ? OR size != 0 OR inode != 0", c_s * 1_000_000_000, c_s):
        out.append(f"index: {n} sources with a file stamp, size or index time from after the cutoff")
    if n := q("SELECT COUNT(*) FROM session_stats WHERE date_ts >= ?", c_s):
        out.append(f"index: {n} session_stats rows active at or after the cutoff")
    if n := q("SELECT COUNT(*) FROM tool_strings WHERE id NOT IN (SELECT tool_id FROM tool_calls UNION SELECT op_id FROM tool_calls UNION SELECT err_sig_id FROM tool_calls UNION SELECT model_id FROM tool_calls)"):
        out.append(f"index: {n} tool_strings no kept call uses (text from later calls)")
    cols = [r[1] for r in db.execute("PRAGMA table_info(session_stats)")]
    zeroed = [c for c in cols if c not in STATS_KEPT and c not in STATS_RECOMPUTED and c != "date_ts"]
    if zeroed:
        cond = " OR ".join(f"(ss.{c} != 0 AND ss.{c} != '')" for c in zeroed)
        if n := q(f"SELECT COUNT(*) FROM session_stats ss JOIN replay_clamped r ON r.source_path = ss.source_path WHERE {cond}"):
            out.append(f"index: {n} running sessions keep counters covering turns after the cutoff")
    if n := q("""SELECT COUNT(*) FROM session_stats ss JOIN replay_clamped r ON r.source_path = ss.source_path JOIN sources s ON s.path = ss.source_path
			WHERE ss.tool_calls != (SELECT COUNT(*) FROM tool_calls tc WHERE tc.source_id = s.source_id)"""):
        out.append(f"index: {n} running sessions whose tool_calls count isn't their kept rows")
    if snapshot:  # every session the snapshot shows running at the cutoff is clamped
        db.execute("ATTACH DATABASE ? AS snap", (ro_uri(snapshot),))
        if n := q("""SELECT COUNT(*) FROM session_stats ss JOIN snap.session_stats o ON o.source_path = ss.source_path
				WHERE o.date_ts >= ? AND ss.source_path NOT IN (SELECT source_path FROM replay_clamped)""", c_s):
            out.append(f"index: {n} sessions running at the cutoff keep their whole-session counters")
        if n := q("""SELECT COUNT(*) FROM sources s JOIN snap.sources o ON o.path = s.path
				WHERE o.mtime_ns >= ? AND (s.chunks_complete != 0 OR s.turn_count != 0 OR s.episode_summary != '')""", c_s * 1_000_000_000):
            out.append(f"index: {n} sources running at the cutoff keep their whole-session turn count, summary or completeness")
    texts = [("chunks", "title"), ("chunks", "body"), ("sources", "title"), ("sources", "episode_summary"),
             ("session_stats", "title"), ("session_stats", "end_error_sig"), ("tool_strings", "val"), ("meta", "value")]
    for tok in tokens:
        for t, c in texts:
            if n := q(f"SELECT COUNT(*) FROM {t} WHERE instr({c}, ?) > 0", tok):
                out.append(f"index: answer-key token {tok!r} in {n} {t}.{c}")
    db.close()
    return out


def leaks_in_repo(root: str, path: str, cutoff: dt.datetime, tokens: list[str]) -> list[str]:
    name = os.path.basename(path)
    dotgit = os.path.join(path, ".git")
    if os.path.islink(path) or os.path.islink(dotgit) or not os.path.isdir(dotgit):
        return [f"repo {name}: not a self-contained repository (.git is not a folder)"]
    out = []
    g = lambda *args: cut_git(root, path, *args).stdout  # noqa: E731
    refs = g("for-each-ref", "--format=%(refname)").split()
    if refs != ["refs/heads/replay"]:
        out.append(f"repo {name}: refs other than the cut branch: {[r for r in refs if r != 'refs/heads/replay']}")
    for extra in ("FETCH_HEAD", "ORIG_HEAD", "packed-refs", os.path.join("objects", "info", "alternates")):
        if os.path.exists(os.path.join(dotgit, extra)):
            out.append(f"repo {name}: .git/{extra} exists")
    for dirpath, _, files in os.walk(os.path.join(dotgit, "logs")):
        for f in files:
            if os.path.getsize(os.path.join(dirpath, f)):
                out.append(f"repo {name}: a reflog {os.path.relpath(os.path.join(dirpath, f), dotgit)}")
    if g("remote").strip():
        out.append(f"repo {name}: has a remote")
    if others := g("ls-files", "--others").split("\n")[:-1]:
        out.append(f"repo {name}: {len(others)} files not in the cut commit")
    objs = g("cat-file", "--batch-all-objects", "--batch-check=%(objecttype) %(objectname)").split("\n")
    commits = [o.split()[1] for o in objs if o.startswith("commit ")]
    late = 0
    for i in range(0, len(commits), 500):
        for line in g("show", "-s", "--no-walk=unsorted", "--format=%ct", *commits[i:i + 500]).split():
            late += int(line) >= cutoff.timestamp()
    if late:
        out.append(f"repo {name}: {late} commits from after the cutoff")
    msgs = g("log", "--all", "--format=%B")
    for tok in tokens:
        if tok in msgs:
            out.append(f"repo {name}: answer-key token {tok!r} in a commit message")
        p = cut_git(root, path, "grep", "-q", "-F", "-e", tok, check=False)
        if p.returncode not in (0, 1):
            die(f"repo {name}: git grep failed: {p.stderr.strip()}")
        if p.returncode == 0:
            out.append(f"repo {name}: answer-key token {tok!r} in the checked-out files")
    return out


def cmd_check_leak(a: argparse.Namespace) -> None:
    cfg = load_config(a.config)
    root = os.path.abspath(a.root)
    cutoff = root_cutoff(root)
    tokens = cfg.get("answer_key", {}).get("leak_tokens", [])
    leaks = leaks_in_index(os.path.join(root, "index.db"), cutoff, expand(a.snapshot) if a.snapshot else None, tokens)
    repos = os.path.join(root, "repos")
    for r in sorted(os.listdir(repos)) if os.path.isdir(repos) else []:
        leaks += leaks_in_repo(root, os.path.join(repos, r), cutoff, tokens)
    for dirpath, dirs, files in os.walk(root):  # a link out of the root reads live files
        for f in dirs + files:
            p = os.path.join(dirpath, f)
            if os.path.islink(p) and not inside_path(os.path.realpath(p), root):
                leaks.append(f"a symlink out of the root: {os.path.relpath(p, root)}")
    for sub in ("memory", "files"):
        base = os.path.join(root, sub)
        for dirpath, dirs, files in os.walk(base):
            for part in ("plans", "subagent-artifacts"):
                if part in dirs:
                    leaks.append(f"{sub}: a denied folder {os.path.join(os.path.relpath(dirpath, root), part)}")
            for f in files:
                p = os.path.join(dirpath, f)
                if os.path.islink(p):
                    leaks.append(f"{sub}: a symlink {os.path.relpath(p, root)}")
                    continue
                if os.lstat(p).st_mtime >= cutoff.timestamp():
                    leaks.append(f"{sub}: {os.path.relpath(p, root)} changed after the cutoff")
                with open(p, "rb") as fh:
                    data = fh.read()
                for tok in tokens:
                    if tok.encode() in data:
                        leaks.append(f"{sub}: answer-key token {tok!r} in {os.path.relpath(p, root)}")
    for line in leaks:
        print(line)
    print(f"check-leak: {'no leaks' if not leaks else f'{len(leaks)} leaks'} (cutoff {cutoff.isoformat()}, {len(tokens)} answer-key tokens)")
    sys.exit(1 if leaks else 0)


# ---- evidence ----

# The reads evidence git allows, each with the only options it may take: "--x=" takes a value in the
# same argument; "-x:" a value attached (-n5) or as the next argument. Anything else is refused, so no
# option can name a file to read (blame --contents, grep -f, diff --no-index) or a program to run.
GIT_OPTS = {
    "log": ["--oneline", "--stat", "--name-only", "--name-status", "-p", "--patch", "--follow", "--first-parent",
            "--no-merges", "--reverse", "-i", "--format=", "--pretty=", "--date=", "--since=", "--until=",
            "--author=", "--grep=", "--max-count=", "-n:", "-S:", "-G:"],
    "show": ["--stat", "--name-only", "--name-status", "-p", "--patch", "-s", "--no-patch", "--format=", "--pretty=", "--date="],
    "grep": ["-n", "-i", "-w", "-l", "-c", "-E", "-F", "-I", "--heading", "-e:"],
    "ls-files": ["-s", "--stage"],
    "blame": ["-w", "-M", "-s", "--date=", "-L:"],
    "diff": ["--stat", "--name-only", "--name-status", "--numstat", "-w", "-U:"],
    "rev-list": ["--count", "--first-parent", "--no-merges", "--since=", "--until=", "--max-count=", "-n:"],
    "cat-file": ["-p", "-t", "-s"],
}


def git_args_refused(sub: str, args: list[str]) -> str:
    """Why evidence git refuses these arguments, or "": an option not on the list, or a path that is
    absolute or climbs with "..". """
    allowed = GIT_OPTS[sub]
    i, paths = 0, False
    while i < len(args):
        x = args[i]
        if not paths and x == "--":
            paths = True
        elif not paths and x.startswith("-"):
            if x.startswith("--") and "=" in x:
                if x.split("=", 1)[0] + "=" not in allowed:
                    return f"option {x.split('=', 1)[0]} is not allowed"
            elif x not in allowed:
                if x[:2] + ":" not in allowed:
                    return f"option {x} is not allowed"
                if len(x) == 2:
                    i += 1  # its value
        elif x.startswith("/") or ".." in x.split("/"):
            return f"{x}: an absolute or .. path"
        i += 1
    return ""


def inside(root: str, rel: str) -> str:
    p = os.path.realpath(os.path.join(root, rel))
    r = os.path.realpath(root)
    if p != r and not p.startswith(r + os.sep):
        die(f"{rel}: outside the replay root")
    return p


def deny_attach(action: int, *_args) -> int:
    return sqlite3.SQLITE_DENY if action in (sqlite3.SQLITE_ATTACH, sqlite3.SQLITE_DETACH) else sqlite3.SQLITE_OK


def cmd_evidence(a: argparse.Namespace) -> None:
    root = os.path.realpath(a.root)
    if a.kind == "sql":
        db = open_ro(os.path.join(root, "index.db"))
        db.set_authorizer(deny_attach)
        try:
            cur = db.execute(a.arg)
        except sqlite3.Error as e:
            die(f"sql: {e}")
        names = [d[0] for d in cur.description or []]
        print("\t".join(names))
        for row in cur.fetchmany(a.limit):
            print("\t".join("" if v is None else str(v) for v in row))
        db.close()
    elif a.kind == "session":
        db = open_ro(os.path.join(root, "index.db"))
        rows = db.execute("SELECT role, date, body FROM chunks WHERE session_id = ? ORDER BY source_path, start_pos", (a.arg,)).fetchall()
        db.close()
        if not rows:
            die(f"session {a.arg}: not in the replay")
        for role, date, body in rows[:a.limit]:
            print(f"--- {role} {date}\n{body}")
    elif a.kind == "grep":
        rx = re.compile(a.arg)
        base = inside(root, a.path or ".")
        shown = 0
        for dirpath, dirs, files in os.walk(base):
            dirs[:] = sorted(d for d in dirs if d != ".git" and not os.path.islink(os.path.join(dirpath, d)))
            for f in sorted(files):
                p = os.path.join(dirpath, f)
                if os.path.islink(p) or p.endswith("index.db"):
                    continue
                with open(p, errors="replace") as fh:
                    text = fh.read().splitlines()
                for i, line in enumerate(text, 1):
                    if rx.search(line):
                        print(f"{os.path.relpath(p, root)}:{i}:{line.rstrip()[:400]}")
                        shown += 1
                        if shown >= a.limit:
                            return
    elif a.kind == "git":
        parts = a.arg.split()
        if len(parts) < 2 or parts[1] not in GIT_OPTS:
            die(f"git: give REPO and one of {sorted(GIT_OPTS)}")
        if why := git_args_refused(parts[1], parts[2:]):
            die(f"git: {why}")
        repo = cut_repo_dir(root, parts[0])
        sys.stdout.write(cut_git(root, repo, parts[1], *parts[2:]).stdout)


# ---- rank ----

def normal_work(sig: str) -> str:
    for rx, why in NORMAL_WORK:
        if rx.search(sig):
            return why
    return ""


def step_seconds(db: sqlite3.Connection, lo_s: int, hi_s: int) -> float:
    r = db.execute("""SELECT SUM(duration_ms), SUM(tool_calls) FROM session_stats
		WHERE date_ts >= ? AND date_ts < ? AND duration_ms > 0 AND tool_calls > 0""", (lo_s, hi_s)).fetchone()
    return r[0] / 1000 / r[1] if r and r[1] else DEFAULT_STEP_S


def p50(xs: list[int]) -> float:
    return float(statistics.median(xs)) if xs else 0.0


def rank(db: sqlite3.Connection, cutoff: dt.datetime, top: int = 20) -> list[dict]:
    """Candidates over the WINDOW_DAYS before the cutoff, ranked by estimated waste x chronicity."""
    c = ms(cutoff)
    lo, off = c - WINDOW_DAYS * DAY_MS, tz_ms(cutoff)
    step_s = step_seconds(db, lo // 1000, c // 1000)
    frm = "FROM tool_calls tc JOIN sources s ON s.source_id = tc.source_id"
    where = f"WHERE tc.ts_ms >= ? AND tc.ts_ms < ? AND {DEDUP_PREDICATE_SQL}"
    cands = []

    def add(cls: str, key: str, rows: list[tuple], waste_s: float, **extra) -> None:
        roots = {r[1] for r in rows}
        if len(roots) < MIN_ROOT_SESSIONS:
            return
        days = {(r[0] + off) // DAY_MS for r in rows}
        last = max(r[0] for r in rows)
        chron = len(days) / WINDOW_DAYS * (RECENT_BONUS if last >= c - RECENT_DAYS * DAY_MS else 1.0)
        by_root: dict[str, int] = {}
        for r in rows:
            by_root[r[1]] = by_root.get(r[1], 0) + 1
        sessions = [k for k, _ in sorted(by_root.items(), key=lambda kv: (-kv[1], kv[0]))[:3]]
        cands.append({"class": cls, "key": key, "count": len(rows), "root_sessions": len(roots), "days": len(days),
                      "last": dt.datetime.fromtimestamp(last / 1000, dt.timezone.utc).isoformat(), "waste_s": round(waste_s, 1),
                      "chronicity": round(chron, 3), "score": round(waste_s * chron, 1), "sessions": sessions, **extra})

    groups: dict[str, list[tuple]] = {}
    for ts, root, sig in db.execute(f"SELECT tc.ts_ms, {ROOT_SQL}, es.val {frm} JOIN tool_strings es ON es.id = tc.err_sig_id {where} AND tc.is_error = 1", (lo, c)):
        groups.setdefault(sig, []).append((ts, root))
    for sig, rows in groups.items():
        if not normal_work(sig):
            add("err", sig, rows, len(rows) * step_s)

    groups = {}
    for ts, root, op in db.execute(f"SELECT tc.ts_ms, {ROOT_SQL}, op.val {frm} JOIN tool_strings op ON op.id = tc.op_id {where} AND tc.is_polling = 1", (lo, c)):
        groups.setdefault(op, []).append((ts, root))
    for op, rows in groups.items():
        add("poll", op, rows, len(rows) * step_s)

    durs: dict[str, list[tuple]] = {}
    for ts, root, op, d in db.execute(f"""SELECT tc.ts_ms, {ROOT_SQL}, op.val, tc.duration_ms
			{frm} JOIN tool_strings op ON op.id = tc.op_id JOIN tool_strings tl ON tl.id = tc.tool_id
			{where} AND {SLOW_ROWS_SQL}""", (lo - BASELINE_DAYS * DAY_MS, c)):
        durs.setdefault(op, []).append((ts, root, d))
    for op, rows in durs.items():
        before = [d for ts, _, d in rows if ts < lo]
        cur = [(ts, root, d) for ts, root, d in rows if ts >= lo]
        b50, c50 = p50(before), p50([d for *_, d in cur])
        if len(before) < SLOW_MIN_BASE or len(cur) < SLOW_MIN_CUR or c50 < SLOW_RATIO * b50 or c50 - b50 < SLOW_MIN_DELTA_MS:
            continue
        excess = [(ts, root) for ts, root, d in cur if d > b50]
        add("slow", op, excess, sum(max(0, d - b50) for *_, d in cur) / 1000, baseline_p50_s=round(b50 / 1000, 1), p50_s=round(c50 / 1000, 1))

    cands.sort(key=lambda x: (-x["score"], x["class"], x["key"]))
    for i, x in enumerate(cands, 1):
        x["rank"] = i
    return cands[:top] if top else cands


def cmd_rank(a: argparse.Namespace) -> None:
    db_path = os.path.join(a.root, "index.db") if a.root else expand(a.db)
    db = open_ro(db_path)
    cutoff = parse_cutoff(a.cutoff) if a.cutoff else root_cutoff(a.root)
    rows = rank(db, cutoff, a.top)
    if a.json:
        print(json.dumps({"cutoff": cutoff.isoformat(), "candidates": rows}, indent=2))
        return
    for x in rows:
        print(f"{x['rank']:3d}  {x['score']:10.1f}  {x['class']:4s}  n={x['count']:<5d} sess={x['root_sessions']:<4d} days={x['days']:<2d}  {x['key'][:110]}")


# ---- score and sheet ----

def match_item(item: dict, cand: dict) -> bool:
    return any(m["class"] == cand["class"] and re.search(m["re"], cand["key"]) for m in item["match"])


def scored(cfg: dict, cands: list[dict]) -> list[dict]:
    out = []
    for item in cfg["answer_key"]["items"]:
        hit = next((x for x in cands if match_item(item, x)), None)
        out.append({"item": item["id"], "title": item["title"], "rank": hit["rank"] if hit else None,
                    "top5": bool(hit and hit["rank"] <= 5), "key": hit["key"] if hit else None, "weak": item.get("weak", "")})
    return out


SHEET_LABELS = ("real-and-worth-fixing", "real-not-worth-it", "not-a-problem", "can't-tell")


def read_labels(path: str) -> dict[int, str]:
    labels = {}
    with open(path) as f:
        text = f.read().splitlines()
    for line in text:
        cells = [c.strip() for c in line.strip().strip("|").split("|")]
        if len(cells) >= 8 and cells[0].isdigit() and cells[-2] in SHEET_LABELS:
            labels[int(cells[0])] = cells[-2]
    return labels


def cmd_score(a: argparse.Namespace) -> None:
    cfg = load_config(a.config)
    root = os.path.abspath(a.root)
    cutoff = root_cutoff(root)
    cands = rank(open_ro(os.path.join(root, "index.db")), cutoff, 0)
    res = scored(cfg, cands)
    found = sum(r["top5"] for r in res)
    for r in res:
        where = f"rank {r['rank']}" if r["rank"] else "not ranked"
        print(f"item {r['item']}: {where}{'  (top 5)' if r['top5'] else ''}  {r['title']}{'  [weak match: ' + r['weak'] + ']' if r['weak'] else ''}")
    print(f"score: {found} of {len(res)} items in the top 5 at {cutoff.isoformat()} ({len(cands)} candidates)")
    if a.sheet and os.path.isfile(a.sheet):
        labels = read_labels(a.sheet)
        real = sum(v == "real-and-worth-fixing" for v in labels.values())
        print(f"held-out precision: {real} of {len(labels)} labelled real-and-worth-fixing")


def cmd_sheet(a: argparse.Namespace) -> None:
    cfg = load_config(a.config)
    root = os.path.abspath(a.root)
    cutoff = root_cutoff(root)
    cands = [x for x in rank(open_ro(os.path.join(root, "index.db")), cutoff, 0)
             if not any(match_item(i, x) for i in cfg["answer_key"]["items"])][:a.n]
    lines = [f"# Held-out candidates at {cutoff.isoformat()}", "",
             f"The top {len(cands)} ranked candidates that are not retro items. For each, put one label in the",
             f"label column: {', '.join(SHEET_LABELS)}. A note is optional.", "",
             "| # | rank | class | signal | count | sessions | days | est. waste | example sessions | label | note |",
             "|---|---|---|---|---|---|---|---|---|---|---|"]
    for i, x in enumerate(cands, 1):
        key = x["key"].replace("|", "\\|")[:160]
        lines.append(f"| {i} | {x['rank']} | {x['class']} | `{key}` | {x['count']} | {x['root_sessions']} | {x['days']} | "
                     f"{x['waste_s'] / 3600:.1f} h | {', '.join(x['sessions'])} |  |  |")
    if os.path.exists(a.out):
        die(f"{a.out} exists; it may hold labels")
    write_private(a.out, "\n".join(lines) + "\n")
    print(f"sheet: {len(cands)} rows in {a.out}")


# ---- placebo ----

def hit_sql(cand: dict) -> tuple[str, str]:
    return ("err_sig_id", "tc.is_error = 1") if cand["class"] == "err" else ("op_id", "tc.is_polling = 1")


def hit_tools(db: sqlite3.Connection, cand: dict, lo: int, hi: int) -> list[int]:
    """The tools an err or poll candidate hit on in [lo, hi)."""
    col, flag = hit_sql(cand)
    return sorted(r[0] for r in db.execute(f"""SELECT DISTINCT tc.tool_id FROM tool_calls tc JOIN tool_strings k ON k.id = tc.{col}
			JOIN sources s ON s.source_id = tc.source_id
			WHERE k.val = ? AND {flag} AND tc.ts_ms >= ? AND tc.ts_ms < ? AND {DEDUP_PREDICATE_SQL}""", (cand["key"], lo, hi)))


def rate(db: sqlite3.Connection, cand: dict, lo: int, hi: int, tools: list[int] | None = None) -> float | None:
    """In [lo, hi): for err or poll, hits per 1k calls of the given tools (hits on other tools do not
    count, so both windows share one denominator); for a slow op, the median duration of the
    population rank uses."""
    if cand["class"] == "slow":
        ds = [r[0] for r in db.execute(f"""SELECT tc.duration_ms FROM tool_calls tc JOIN sources s ON s.source_id = tc.source_id
			JOIN tool_strings op ON op.id = tc.op_id JOIN tool_strings tl ON tl.id = tc.tool_id
			WHERE op.val = ? AND {SLOW_ROWS_SQL} AND tc.ts_ms >= ? AND tc.ts_ms < ? AND {DEDUP_PREDICATE_SQL}""", (cand["key"], lo, hi))]
        return p50(ds) if len(ds) >= SLOW_MIN_CUR else None
    if not tools:
        return None
    col, flag = hit_sql(cand)
    ins = ",".join("?" * len(tools))
    hits = db.execute(f"""SELECT COUNT(*) FROM tool_calls tc JOIN tool_strings k ON k.id = tc.{col} JOIN sources s ON s.source_id = tc.source_id
		WHERE k.val = ? AND {flag} AND tc.tool_id IN ({ins}) AND tc.ts_ms >= ? AND tc.ts_ms < ? AND {DEDUP_PREDICATE_SQL}""", (cand["key"], *tools, lo, hi)).fetchone()[0]
    opp = db.execute(f"""SELECT COUNT(*) FROM tool_calls tc JOIN sources s ON s.source_id = tc.source_id
		WHERE tc.tool_id IN ({ins}) AND tc.ts_ms >= ? AND tc.ts_ms < ? AND {DEDUP_PREDICATE_SQL}""", (*tools, lo, hi)).fetchone()[0]
    return hits * 1000 / opp if opp else None


def placebo_ratio(db: sqlite3.Connection, cand: dict, c: int, pre_days: int, post_days: int) -> float | None:
    """post/pre for one candidate at c, err and poll over the tools it hit on before c in both windows;
    None when there is no data on either side (no calls after c is no data, not a drop)."""
    pre_lo, post_hi = c - pre_days * DAY_MS, c + post_days * DAY_MS
    tools = None if cand["class"] == "slow" else hit_tools(db, cand, pre_lo, c)
    pre = rate(db, cand, pre_lo, c, tools)
    post = rate(db, cand, c, post_hi, tools)
    return post / pre if pre and post is not None else None


def quantile(xs: list[float], q: float) -> float | None:
    xs = sorted(xs)
    if not xs:
        return None
    i = q * (len(xs) - 1)
    lo = int(i)
    return xs[lo] + (xs[min(lo + 1, len(xs) - 1)] - xs[lo]) * (i - lo)


def placebo(db: sqlite3.Connection, tz: dt.timezone, cls: str, pre_days: int, post_days: int, top: int,
            exclude: list[dict], step_days: int = 1) -> dict:
    """For each day D with pre_days of data before it and post_days after: the top candidates of
    the class at D that are not treated (exclude), and post/pre for each."""
    lo_ms, hi_ms = db.execute("SELECT MIN(ts_ms), MAX(ts_ms) FROM tool_calls WHERE ts_ms > 0").fetchone()
    if lo_ms is None:
        return {"class": cls, "samples": 0}
    first = dt.datetime.fromtimestamp(lo_ms / 1000, tz).replace(hour=0, minute=0, second=0, microsecond=0) + dt.timedelta(days=pre_days + 1)
    last = dt.datetime.fromtimestamp(hi_ms / 1000, tz) - dt.timedelta(days=post_days)
    ratios, dates, keys = [], [], set()
    d = first
    while d <= last:
        c = ms(d)
        picked = [x for x in rank(db, d, 0) if x["class"] == cls and not any(match_item(i, x) for i in exclude)][:top]
        for x in picked:
            if (r := placebo_ratio(db, x, c, pre_days, post_days)) is not None:
                ratios.append(r)
                dates.append(d.date().isoformat())
                keys.add(x["key"])
        d += dt.timedelta(days=step_days)
    return {"class": cls, "pre_days": pre_days, "post_days": post_days, "top_per_day": top, "days": len(set(dates)),
            "first_day": dates[0] if dates else None, "last_day": dates[-1] if dates else None,
            "samples": len(ratios), "distinct_candidates": len(keys), "sample": "one per (day, candidate)",
            **{f"p{q}": None if not ratios else round(quantile(ratios, q / 100), 3) for q in (20, 50, 80)},
            "share_at_or_below_0_4": round(sum(r <= 0.4 for r in ratios) / len(ratios), 3) if ratios else None,
            "measure": "post/pre median duration of reliable non-polling shell calls" if cls == "slow"
            else "post/pre hits per 1k calls of the tools it hit on before the day"}


def cmd_placebo(a: argparse.Namespace) -> None:
    exclude = load_config(a.config)["answer_key"]["items"] if a.config else []
    db = open_ro(os.path.join(a.root, "index.db") if a.root else expand(a.db))
    tz = dt.timezone(dt.timedelta(hours=a.tz_hours))
    res = [placebo(db, tz, cls, a.pre_days, a.post_days, a.top, exclude, a.step_days) for cls in a.cls]
    print(json.dumps(res, indent=2))


def main(argv: list[str] | None = None) -> None:
    p = argparse.ArgumentParser(prog="replay.py", description=__doc__.split("\n\n")[0])
    sub = p.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("prepare", help="build a replay root")
    s.add_argument("--config", required=True)
    s.add_argument("--snapshot", required=True, help="a frozen memory-index.db (opened read-only)")
    s.add_argument("--cutoff", required=True, help="ISO time with a UTC offset, e.g. 2026-12-01T00:00-05:00")
    s.add_argument("--out", required=True)
    s.set_defaults(fn=cmd_prepare)
    s = sub.add_parser("check-leak", help="prove a replay root has nothing from after its cutoff")
    s.add_argument("--config", required=True)
    s.add_argument("--root", required=True)
    s.add_argument("--snapshot", help="the snapshot the root came from, to check running sessions")
    s.set_defaults(fn=cmd_check_leak)
    s = sub.add_parser("evidence", help="read evidence inside a replay root")
    s.add_argument("--root", required=True)
    s.add_argument("--limit", type=int, default=200)
    s.add_argument("--path", help="grep: a folder inside the root")
    s.add_argument("kind", choices=["sql", "session", "grep", "git"])
    s.add_argument("arg", help="sql: a query; session: a session id; grep: a regex; git: 'REPO SUBCOMMAND ARGS'")
    s.set_defaults(fn=cmd_evidence)
    s = sub.add_parser("rank", help="the ranked candidates at the cutoff")
    g = s.add_mutually_exclusive_group(required=True)
    g.add_argument("--root")
    g.add_argument("--db", help="any index database; needs --cutoff")
    s.add_argument("--cutoff")
    s.add_argument("--top", type=int, default=20)
    s.add_argument("--json", action="store_true")
    s.set_defaults(fn=cmd_rank)
    s = sub.add_parser("score", help="where each answer-key item ranks")
    s.add_argument("--config", required=True)
    s.add_argument("--root", required=True)
    s.add_argument("--sheet", help="a labelled held-out sheet")
    s.set_defaults(fn=cmd_score)
    s = sub.add_parser("sheet", help="the held-out top N as a sheet to label")
    s.add_argument("--config", required=True)
    s.add_argument("--root", required=True)
    s.add_argument("--n", type=int, default=15)
    s.add_argument("--out", required=True)
    s.set_defaults(fn=cmd_sheet)
    s = sub.add_parser("placebo", help="how much untreated candidates drop on their own")
    g = s.add_mutually_exclusive_group(required=True)
    g.add_argument("--root")
    g.add_argument("--db", help="any index database, e.g. a fresh copy of the live index")
    s.add_argument("--config", help="its answer-key items count as treated and are left out")
    s.add_argument("--class", dest="cls", nargs="+", choices=["err", "poll", "slow"], default=["err", "poll", "slow"])
    s.add_argument("--pre-days", type=int, default=28)
    s.add_argument("--post-days", type=int, default=28)
    s.add_argument("--top", type=int, default=20, help="candidates of the class per day")
    s.add_argument("--step-days", type=int, default=1)
    s.add_argument("--tz-hours", type=float, default=-5, help="UTC offset for day boundaries")
    s.set_defaults(fn=cmd_placebo)
    a = p.parse_args(argv)
    if a.cmd == "rank" and a.db and not a.cutoff:
        die("rank --db needs --cutoff")
    a.fn(a)


if __name__ == "__main__":
    main()
