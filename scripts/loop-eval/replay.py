#!/usr/bin/env python3
"""The self-improving loop's eval replay (plans: revision §8): what the loop would have seen on a past
day, with no record written after that day.

The limit: the index snapshot is frozen after the cutoff, so every tool_calls row was classified by
code written after it (is_polling, err_sig, dur_reliable, is_benign_err). The events are from before
the cutoff; how they are grouped and named is today's. check-leak finds no later rows, text, commits
or files; it cannot show that classification was not tuned on later knowledge.

  prepare     build a replay root from a frozen index snapshot: the index cut at the cutoff, each
              repository as a fresh clone of its main branch as it was then, memory notes and files
              that existed unchanged then. plans/ and subagent artifacts are never copied. Last, it
              writes manifest.json (every path's type, size, sha256 or link target), makes the root
              read-only and prints the manifest's sha256.
  check-leak  integrity: the root is exactly what its manifest lists. Cut correctness: no row, text,
              commit or file dated after the cutoff (exit 1 and one line per leak)
  evidence    the only way the replay's investigator reads: SQL on the cut index, a session's
              transcript, a regex over the root's files, and four git verbs on a cut repository's
              committed objects (log, show, cat, blame), whose arguments the script builds
  rank        the ranked candidates on the cutoff day (the deterministic baseline step 2 replaces)
  compare     the product's ranked list (deckhand-core-serve rank) against rank on the same index:
              one line per difference, exit 1 on any
  score       where each answer-key item ranks; precision from a labelled sheet
  sheet       the top candidates that are not answer-key items, as a sheet for labelling
  placebo     how much untreated candidates drop on their own, per class
  triage-export  mix aggregate packets for blind review; keep the key private
  triage-score   reconcile two independent verdict lists against that key

Private data (the config with the answer key, roots, sheets, reports) lives outside the repository.
Standard library only. Usage: scripts/loop-eval/replay.py COMMAND --help
"""
from __future__ import annotations

import argparse
import contextlib
import datetime as dt
import hashlib
import json
import os
import random
import re
import secrets
import shutil
import sqlite3
import stat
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
RATE_MIN_CALLS = 3  # placebo: an err or poll rate over fewer calls of the tools is no data (as SLOW_MIN_CUR)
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


DATED_SQL = "date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]*'"  # a chunk with no date is never kept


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


def cut_git(root: str, repo: str, *args: str, check: bool = True, objects_only: bool = False,
            stdin: str | None = None) -> subprocess.CompletedProcess:
    """git on a cut repository only: its own .git, no repository above repos/ found. objects_only: a
    bare view with literal pathspecs and no work tree, so git reads committed objects only."""
    dotgit = os.path.join(repo, ".git")
    env = git_env(os.path.join(root, "repos"))
    if objects_only:
        env["GIT_LITERAL_PATHSPECS"] = "1"
        base = ["--no-pager", "-c", "core.fsmonitor=false", "-c", "core.bare=true", f"--git-dir={dotgit}"]
    else:
        base = ["--no-pager", "-c", "core.fsmonitor=false", f"--git-dir={dotgit}", f"--work-tree={repo}"]
    p = subprocess.run(["git", *base, *args], cwd=dotgit if objects_only else repo, env=env, input=stdin,
                       capture_output=True, text=True, errors="replace")
    if check and p.returncode != 0:
        die(f"git {args[0]}: {p.stderr.strip()}")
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
        db.execute(f"INSERT INTO main.chunks SELECT * FROM src.chunks WHERE kind = 'transcript' AND {DATED_SQL} AND date < ?", (c_day,))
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
            hits = [(ts, act) for ts, act, t in log if t and t == text]  # exact: a later extension is not the dated text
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


MANIFEST = "manifest.json"


def file_sha256(p: str) -> str:
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def tree_entries(root: str) -> dict[str, dict]:
    """Every path under root but the manifest, by its lstat: a folder, a link and its target, a file
    and its size and sha256."""
    out = {}
    for dirpath, dirs, files in os.walk(root):
        dirs.sort()
        for n in sorted(dirs + files):
            p = os.path.join(dirpath, n)
            rel = os.path.relpath(p, root)
            if rel == MANIFEST:
                continue
            mode = os.lstat(p).st_mode
            if stat.S_ISLNK(mode):
                out[rel] = {"type": "link", "target": os.readlink(p)}
            elif stat.S_ISDIR(mode):
                out[rel] = {"type": "dir"}
            elif stat.S_ISREG(mode):
                out[rel] = {"type": "file", "size": os.lstat(p).st_size, "sha256": file_sha256(p)}
            else:
                out[rel] = {"type": "other"}
    return out


def manifest_sha256(root: str) -> str | None:
    p = os.path.join(root, MANIFEST)
    return file_sha256(p) if os.path.isfile(p) and not os.path.islink(p) else None


def seal_root(root: str) -> str:
    """Written last: the manifest of everything else, then the whole root read-only. Returns the
    manifest's sha256, which rank and score print so a result names the root it came from."""
    write_private(os.path.join(root, MANIFEST), json.dumps({"version": 1, "entries": tree_entries(root)}, indent=1, sort_keys=True) + "\n")
    for dirpath, dirs, files in os.walk(root, topdown=False):
        for n in files + dirs:
            p = os.path.join(dirpath, n)
            if not os.path.islink(p):
                os.chmod(p, stat.S_IMODE(os.lstat(p).st_mode) & ~0o222)
    os.chmod(root, stat.S_IMODE(os.lstat(root).st_mode) & ~0o222)
    return manifest_sha256(root)


def manifest_diffs(root: str) -> list[str]:
    """Integrity: the root is exactly what its manifest lists, nothing added, gone or changed. This
    shows the root is still what prepare wrote, not that prepare cut it right."""
    p = os.path.join(root, MANIFEST)
    if manifest_sha256(root) is None:
        return ["integrity: no manifest.json (not a root this prepare sealed)"]
    try:
        with open(p) as f:
            want = json.load(f)["entries"]
    except (ValueError, KeyError, TypeError):
        return ["integrity: manifest.json is unreadable"]
    have = tree_entries(root)
    out = []
    for rel in sorted(set(want) | set(have)):
        if rel not in have:
            out.append(f"integrity: {rel} is gone")
        elif rel not in want:
            out.append(f"integrity: {rel} was added")
        elif have[rel] != want[rel]:
            out.append(f"integrity: {rel} changed ({want[rel].get('type')} -> {have[rel].get('type')})")
    return out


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
    report["manifest_sha256"] = seal_root(out)
    print(json.dumps(report, indent=2))


# ---- check-leak ----

def root_cutoff(root: str) -> dt.datetime:
    db = open_ro(os.path.join(root, "index.db"))
    v = db.execute("SELECT value FROM replay_meta WHERE key = 'cutoff'").fetchone()
    db.close()
    if not v:
        die(f"{root}: not a replay root")
    return parse_cutoff(v[0])


def meta_time_s(v: str) -> float | None:
    """A meta value read as a time in seconds: an ISO date or time (UTC when it has no offset), or a
    number of seconds, ms, us or ns; None for anything else (a version number)."""
    v = v.strip()
    if re.match(r"\d{4}-\d{2}-\d{2}", v):
        try:
            t = dt.datetime.fromisoformat(re.sub(r"(\d\d:\d\d:\d\d)[.,]\d+", r"\1", v.replace("Z", "+00:00")))
        except ValueError:
            return float("inf")  # dated but unreadable: count it as late
        return (t if t.tzinfo else t.replace(tzinfo=dt.timezone.utc)).timestamp()
    if not re.fullmatch(r"\d+(?:\.\d+)?", v):
        return None
    x = float(v)
    for scale, lo in ((1e9, 1e17), (1e6, 1e14), (1e3, 1e11), (1, 1e8)):
        if x >= lo:
            return x / scale
    return None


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
    for key, val in db.execute("SELECT key, value FROM meta"):
        t = meta_time_s(str(val))
        if t is not None and t >= c_s:
            out.append(f"index: meta {key} holds a time at or after the cutoff")
    if n := q("SELECT COUNT(*) FROM tool_calls WHERE ts_ms >= ? OR ts_ms <= 0", c_ms):
        out.append(f"index: {n} tool_calls at or after the cutoff")
    if n := q(f"SELECT COUNT(*) FROM chunks WHERE kind != 'transcript' OR date IS NULL OR NOT {DATED_SQL} OR date >= ?", utc_day(cutoff)):
        out.append(f"index: {n} chunks from the cutoff day or later or with no date, or notes and skills as they are now")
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
    integrity = manifest_diffs(root)
    for line in integrity[:50]:
        print(line)
    if len(integrity) > 50:
        print(f"integrity: and {len(integrity) - 50} more")
    sys.stdout.flush()
    # cut correctness: nothing dated after the cutoff, whatever the manifest says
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
                if os.lstat(p).st_mtime >= cutoff.timestamp():  # circular for memory/: cut_memory sets it
                    leaks.append(f"{sub}: {os.path.relpath(p, root)} changed after the cutoff")
                with open(p, "rb") as fh:
                    data = fh.read()
                for tok in tokens:
                    if tok.encode() in data:
                        leaks.append(f"{sub}: answer-key token {tok!r} in {os.path.relpath(p, root)}")
    for line in leaks:
        print(line)
    n = len(integrity) + len(leaks)
    print(f"check-leak: {'no leaks' if not n else f'{n} leaks'} ({len(integrity)} integrity, {len(leaks)} cut; cutoff {cutoff.isoformat()}, "
          f"{len(tokens)} answer-key tokens, manifest sha256 {manifest_sha256(root)})")
    sys.exit(1 if n else 0)


# ---- evidence ----

# evidence git has four typed verbs, and the script builds every argument git sees. A user's string
# reaches git only attached to an option the script wrote (--grep=T, -ST, --since=D), after "--",
# on cat-file's stdin, or as a 40-hex oid rev-parse returned for a hex id. Every verb names a commit,
# so git reads objects, never a work-tree file; there is no option table to keep in step with git's.
COMMIT_ID = re.compile(r"[0-9a-f]{7,40}")  # rev-parse resolves names like HEAD@{now} too: hex only
GIT_LOG_MAX = 1000


def user_text(v: str, what: str, nonempty: bool = False) -> str:
    if "\0" in v or (nonempty and not v):
        die(f"{what}: give some text with no NUL")
    return v


def repo_path(p: str) -> str:
    """A path inside a repository's tree: relative, no "." or ".." part, no newline (cat's stdin is
    line-framed)."""
    if not p or "\n" in p or "\0" in p or p.startswith("/") or any(x in ("", ".", "..") for x in p.split("/")):
        die(f"{p!r}: give a path inside the repository: relative, with no . or .. parts")
    return p


def resolve_commit(root: str, repo: str, sha: str | None) -> str:
    """The commit a hex id names, as its 40-hex oid; no id: the cut branch's tip."""
    if sha is None:
        spec = "refs/heads/replay^{commit}"
    elif COMMIT_ID.fullmatch(sha):
        spec = f"{sha}^{{commit}}"
    else:
        die(f"{sha!r}: not a commit id (7 to 40 lowercase hex digits)")
    oid = cut_git(root, repo, "rev-parse", "--verify", "--end-of-options", spec, check=False, objects_only=True).stdout.strip()
    if not re.fullmatch(r"[0-9a-f]{40}", oid):
        die(f"{sha}: no such commit in the cut repository")
    return oid


def git_log(root: str, name: str, path: str | None = None, grep: str | None = None, pickaxe: str | None = None,
            since: str | None = None, n: int = 20) -> str:
    repo = cut_repo_dir(root, name)
    if not isinstance(n, int) or not 1 <= n <= GIT_LOG_MAX:
        die(f"-n: 1 to {GIT_LOG_MAX}")
    args = ["log", "--format=medium", "--stat", f"--max-count={n}"]
    if grep is not None:
        args.append("--grep=" + user_text(grep, "--grep"))
    if pickaxe is not None:
        args.append("-S" + user_text(pickaxe, "--pickaxe", nonempty=True))  # attached: never the next argument
    if since is not None:
        args.append("--since=" + user_text(since, "--since"))
    args += ["--end-of-options", resolve_commit(root, repo, None), "--"]
    if path is not None:
        args.append(repo_path(path))
    return cut_git(root, repo, *args, objects_only=True).stdout


def git_show(root: str, name: str, sha: str) -> str:
    repo = cut_repo_dir(root, name)
    oid = resolve_commit(root, repo, sha)
    return cut_git(root, repo, "show", "--format=medium", "--stat", "-p", "--no-ext-diff", "--no-textconv", "--no-color",
                   "--end-of-options", oid, "--", objects_only=True).stdout


def git_cat(root: str, name: str, sha: str, path: str) -> str:
    repo = cut_repo_dir(root, name)
    oid = resolve_commit(root, repo, sha)
    out = cut_git(root, repo, "cat-file", "--batch", stdin=f"{oid}:{repo_path(path)}\n", objects_only=True).stdout
    head, _, body = out.partition("\n")
    kind = head.split(" ")[1] if head.count(" ") == 2 and not head.endswith(" missing") else ""
    if kind != "blob":
        die(f"{path}: {'a ' + kind + ', not a file' if kind else 'not in that commit'}")
    return body[:-1] if body.endswith("\n") else body


def git_blame(root: str, name: str, path: str, sha: str | None = None, lines: str | None = None) -> str:
    repo = cut_repo_dir(root, name)
    oid = resolve_commit(root, repo, sha)
    args = ["blame"]
    if lines is not None:
        m = re.fullmatch(r"([1-9][0-9]{0,8}),([1-9][0-9]{0,8})", lines)
        if not m or int(m.group(2)) < int(m.group(1)):
            die(f"--lines {lines!r}: give A,B with 1 <= A <= B")
        args.append(f"-L{int(m.group(1))},{int(m.group(2))}")
    return cut_git(root, repo, *args, oid, "--", repo_path(path), objects_only=True).stdout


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
    if a.kind in ("sql", "session"):
        with contextlib.closing(open_ro(os.path.join(root, "index.db"))) as db:
            if a.kind == "sql":
                db.set_authorizer(deny_attach)
                try:
                    cur = db.execute(a.query)
                    names = [d[0] for d in cur.description or []]
                    rows = cur.fetchmany(a.limit)
                except sqlite3.Error as e:
                    die(f"sql: {e}")
                print("\t".join(names))
                for row in rows:
                    print("\t".join("" if v is None else str(v) for v in row))
                return
            rows = db.execute("SELECT role, date, body FROM chunks WHERE session_id = ? ORDER BY source_path, start_pos", (a.session_id,)).fetchall()
        if not rows:
            die(f"session {a.session_id}: not in the replay")
        for role, date, body in rows[:a.limit]:
            print(f"--- {role} {date}\n{body}")
    elif a.kind == "grep":
        rx = re.compile(a.regex)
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
    elif a.verb == "log":
        sys.stdout.write(git_log(root, a.repo, a.path, a.grep, a.pickaxe, a.since, a.n))
    elif a.verb == "show":
        sys.stdout.write(git_show(root, a.repo, a.sha))
    elif a.verb == "cat":
        sys.stdout.write(git_cat(root, a.repo, a.sha, a.path))
    elif a.verb == "blame":
        sys.stdout.write(git_blame(root, a.repo, a.path, a.sha, a.lines))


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


def rank(db: sqlite3.Connection, cutoff: dt.datetime, top: int = 20, *, slow_baselines: dict | None = None) -> list[dict]:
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
        if sig == TOOL_SECRET_REDACTED_OP or normal_work(sig):
            continue
        add("err", sig, rows, len(rows) * step_s)

    groups = {}
    for ts, root, op in db.execute(f"SELECT tc.ts_ms, {ROOT_SQL}, op.val {frm} JOIN tool_strings op ON op.id = tc.op_id {where} AND tc.is_polling = 1", (lo, c)):
        groups.setdefault(op, []).append((ts, root))
    for op, rows in groups.items():
        if op == TOOL_SECRET_REDACTED_OP:
            continue
        add("poll", op, rows, len(rows) * step_s)

    durs: dict[str, list[tuple]] = {}
    for ts, root, op, d in db.execute(f"""SELECT tc.ts_ms, {ROOT_SQL}, op.val, tc.duration_ms
			{frm} JOIN tool_strings op ON op.id = tc.op_id JOIN tool_strings tl ON tl.id = tc.tool_id
			{where} AND {SLOW_ROWS_SQL}""", (lo - BASELINE_DAYS * DAY_MS, c)):
        durs.setdefault(op, []).append((ts, root, d))
    for op, rows in durs.items():
        if op == TOOL_SECRET_REDACTED_OP:
            continue
        before = [d for ts, _, d in rows if ts < lo]
        cur = [(ts, root, d) for ts, root, d in rows if ts >= lo]
        b50, c50 = p50(before), p50([d for *_, d in cur])
        if len(before) < SLOW_MIN_BASE or len(cur) < SLOW_MIN_CUR or c50 < SLOW_RATIO * b50 or c50 - b50 < SLOW_MIN_DELTA_MS:
            continue
        if slow_baselines is not None:  # discovery needs the exact median, not the display value
            slow_baselines[op] = b50
        excess = [(ts, root) for ts, root, d in cur if d > b50]
        add("slow", op, excess, sum(max(0, d - b50) for *_, d in cur) / 1000, baseline_p50_s=round(b50 / 1000, 1), p50_s=round(c50 / 1000, 1))

    cands.sort(key=lambda x: (-x["score"], x["class"], x["key"]))
    for i, x in enumerate(cands, 1):
        x["rank"] = i
    return cands[:top] if top else cands


# As in loop_discovery_json: private to offline replay, never a new rank or sheet format.
TOOL_CALLS_SCHEMA_VER = 4  # tool_calls.odin: sources not yet backfilled can have incomplete history
TOOL_SECRET_REDACTED_OP = "<secret_redacted>"
ERROR_FAMILIES = {"read_only_blocked", "blocked_sleep", "enoent", "python_import_error", "timeout",
                  "sed_invalid_command", "cwd_missing", "text_not_found", "compiler_linker_error", "rate_limit"}
BLIND_OPS = {"bash:sleep": "sleep", "bash:wait": "wait", "bash:build": "build", "bash:test": "test"}
MAX_RELIABLE_DURATION_MS = 7_200_000


def has_fact_schema(db: sqlite3.Connection) -> bool:
    return {'fact_ver', 'fact_bits'} <= {r[1] for r in db.execute('PRAGMA table_info(tool_calls)')}


def measured_duration(reliable, duration, f=None) -> int | None:
    if (f is not None and f[4] != 'Complete') or reliable != 1 or type(duration) is not int:
        return None
    return duration if 0 <= duration <= MAX_RELIABLE_DURATION_MS else None


def row_subject(failed, sig, op) -> str:
    family = sig.rpartition(':')[2] if failed and sig and ':' in sig else None
    return family if family in ERROR_FAMILIES else BLIND_OPS.get(op, 'other')


def discovery(db: sqlite3.Connection, cutoff: dt.datetime, *, triage: list | None = None) -> dict:
    """Unscoped funnel and blind packets over an immutable replay index. Count rows once, not
    once per mechanism. Never use rank's per-tool opportunities as an eligible denominator."""
    hi = ms(cutoff)
    lo = hi - WINDOW_DAYS * DAY_MS
    e = dict.fromkeys(('out_of_scope', 'bridge_duplicate', 'missing_schema', 'missing_key', 'benign_demoted',
                       'normal_work', 'below_group_threshold', 'not_excess', 'unreliable_timing', 'not_applicable'), 0)
    f = dict(evidence_status="unknown", total_in_window=0, eligible=0, exclusions=e, missing_schema_sources=0,
             unsupported_harness_sources=0, eligible_groups=0, passing_groups=0, ranked_groups=0, top_20=0, top_5=0)
    baselines = {}
    try:
        cs = rank(db, cutoff, 0, slow_baselines=baselines)
        stale, unsupported = db.execute(f"""SELECT SUM(s.harness IN ('pi','claude') AND s.tool_calls_ver < {TOOL_CALLS_SCHEMA_VER}),
            SUM(s.harness NOT IN ('pi','claude')) FROM sources s WHERE s.kind = 'transcript' AND (
            EXISTS (SELECT 1 FROM tool_calls t WHERE t.source_id = s.source_id AND t.ts_ms >= ?1 AND t.ts_ms < ?2)
            OR EXISTS (SELECT 1 FROM session_stats st WHERE st.source_path = s.path
            AND st.date_ts * 1000 >= ?1 AND st.date_ts * 1000 < ?2))""", (lo, hi)).fetchone()
        extra = ""
        if triage is not None:
            columns = "tc.fact_ver, tc.fact_bits" if has_fact_schema(db) else "NULL, NULL"
            extra = f", {ROOT_SQL}, tc.ts_ms, tc.op_id, tc.tool_id, {columns}"
        rows = db.execute(f"""SELECT s.source_id, {DEDUP_PREDICATE_SQL}, tc.is_error, tc.is_benign_err,
            tc.is_polling, tc.dur_reliable, tc.duration_ms, es.val, op.val, tl.val{extra}
            FROM tool_calls tc LEFT JOIN sources s ON s.source_id = tc.source_id
            LEFT JOIN tool_strings es ON es.id = tc.err_sig_id LEFT JOIN tool_strings op ON op.id = tc.op_id
            LEFT JOIN tool_strings tl ON tl.id = tc.tool_id WHERE tc.ts_ms >= ? AND tc.ts_ms < ?""", (lo, hi))
    except sqlite3.OperationalError as exc:
        if not str(exc).startswith(("no such table:", "no such column:")):
            raise
        n, = db.execute("SELECT COUNT(*) FROM tool_calls WHERE ts_ms >= ? AND ts_ms < ?", (lo, hi)).fetchone()
        f["total_in_window"] = e["missing_schema"] = n
        return dict(funnel=f, packets=[])

    f["missing_schema_sources"], f["unsupported_harness_sources"] = stale or 0, unsupported or 0
    timing = {(x["class"], x["key"]): [0, 0] for x in cs}
    if triage is not None:
        off = tz_ms(cutoff)
        support = {k: dict(calls=0, roots=set(), days=set(), episodes=set(), subjects=set(), duration=0, missing=0,
                           counts=dict.fromkeys((*FACT_CLASSES, "unknown"), 0)) for k in timing}
    groups = set()
    saw_missing_key = False
    for src, keep, failed, benign, poll, rel, duration, sig, op, tool, *rest in rows:
        f["total_in_window"] += 1
        if src is None or not keep:
            e["missing_schema" if src is None else "bridge_duplicate"] += 1
            continue
        # Even a ranked hit can lack an op. Track coverage before choosing one disposition.
        if op is None or (failed and sig is None):
            saw_missing_key = True
        shell = not poll and tool in SHELL_TOOLS
        normal = failed and normal_work(sig or "")
        hit = grouped = not_excess = False
        for cls, key, population, eligible in (("err", sig, failed and not normal, True),
                                               ("poll", op, True, poll), ("slow", op, shell, rel)):
            if key is None or not population:
                continue
            if (cls, key) in timing:
                timing[cls, key][1 if rel == 1 else 0] += 1
            if not eligible:
                continue
            groups.add((cls, key))
            grouped = True
            if (cls, key) in timing:
                if cls == "slow" and duration <= baselines[key]:
                    not_excess = True
                else:
                    hit = True
                    # Count support only, not the broader timing population. Match rank's SQL flags exactly.
                    if triage is not None and {"err": failed, "poll": poll, "slow": rel}[cls] == 1:
                        root, ts, op_id, tool_id, ver, bits = rest
                        day = (ts + off) // DAY_MS
                        facts = unpack_facts(ver, bits)
                        name = challenger_class(facts) if root and (op_id or tool_id) else None
                        measured = measured_duration(rel, duration, facts)
                        g = support[cls, key]
                        g["calls"] += 1
                        g["roots"].add(root)
                        g["days"].add(day)
                        g["episodes"].add((root, day))
                        g["subjects"].add(row_subject(failed, sig, op))
                        g["counts"][name if name in FACT_CLASSES else "unknown"] += 1
                        g["duration"] += measured or 0
                        g["missing"] += measured is None
        if hit:
            f["eligible"] += 1
        elif benign:
            e["benign_demoted"] += 1
        elif normal:
            e["normal_work"] += 1
        elif failed and sig is None or (poll or shell and rel) and op is None:
            e["missing_key"] += 1
        elif not_excess:
            e["not_excess"] += 1
        elif grouped:
            e["below_group_threshold"] += 1
        elif shell and not rel:
            e["unreliable_timing"] += 1
        else:
            e["not_applicable"] += 1

    partial = stale or unsupported or e["missing_schema"] or saw_missing_key
    if f["total_in_window"] > e["missing_schema"]:
        f["evidence_status"] = "partial" if partial else "observed"
    f.update(eligible_groups=len(groups), passing_groups=len(groups.intersection(timing)), ranked_groups=len(cs),
             top_20=min(20, len(cs)), top_5=min(5, len(cs)))
    packets = []
    for x in cs:
        cls, key = x["class"], x["key"]
        missing, reliable = timing[cls, key]
        if cls == "err":
            mechanism, definition = "recurring_error", "unknown"
            label = row_subject(True, key, None)
        else:
            mechanism, definition = ("polling", "indexed_same_op") if cls == "poll" else ("slow_op", "reliable_nonpoll_shell_same_op")
            label = BLIND_OPS.get(key, "other")
        n = reliable + missing
        known = not partial and cls != "err"
        den = reliable if cls == "slow" else n
        packets.append(dict(mechanism=mechanism, key=label, eligible_observations=x["count"], distinct_roots=x["root_sessions"],
                            distinct_days=x["days"], opportunity_definition=definition, denominator=den if known else "unknown",
                            counterexamples=den - x["count"] if known else "unknown", reliable_timing=reliable, missing_timing=missing,
                            reliable_fraction=reliable / n, missing_schema_sources=stale or 0, unsupported_harness_sources=unsupported or 0,
                            evidence_status="observed" if known and not missing else "partial", avoidability="unknown"))
        if triage is not None:
            p, g = packets[-1], support[cls, key]
            roots, days = len(g["roots"]), len(g["days"])
            assert (g["calls"], roots, days) == (p["eligible_observations"], p["distinct_roots"], p["distinct_days"])
            evidence = blind_row(p, subjects=g["subjects"], observations=g["calls"], episodes=len(g["episodes"]),
                                 distinct_roots=roots, distinct_days=days, reliable_duration_ms=g["duration"],
                                 missing_timing=g["missing"], fact_counts=g["counts"])
            triage.append(("incumbent", p, evidence))
    return dict(funnel=f, packets=sorted(packets, key=json.dumps))


# ---- preregistered offline challenger (loop_challenger.odin); never used by rank ----

TOOL_CALL_FACT_VER = 1
FACT_FIELDS = (  # shift, mask, enum names indexed by the packed value (tool_calls.odin)
    (0, 7, ('Unknown', 'Trusted_Tool_Event', 'Transcript_Inferred', 'Guard_Event', 'Validator_Event')),
    (3, 7, ('Unknown', 'Success', 'Dev_Failure', 'User_Cancel', 'Policy_Denial', 'Validation_Refusal', 'Runtime_Failure')),
    (6, 3, ('Unknown', 'Foreground', 'Background', 'Parallel_Batch')),
    (8, 7, ('Unknown', 'Setup_Worktree', 'Build', 'Test', 'Search_Read', 'Edit_Write', 'Wait_Watch', 'Control_Guard')),
    (11, 7, ('Unknown', 'Complete', 'Partial_Timing', 'Missing_Result', 'Unsupported_Producer')),
    (14, 7, ('Unknown', 'Batch_Write_Read', 'Explicit_Watch_Wait', 'Repeated_Foreground_Poll',
             'Pre_Dispatch_Refusal', 'Missing_Runtime_Prerequisite', 'Python_Import_Error')),
    (17, 3, ('Unknown', 'Repo_Write_Protected', 'Scratch_Denied', 'External_Path')),
)


def unpack_facts(ver: int, bits: int) -> tuple | None:
    """V1 only. Reject the entire observation on a reserved enum or contradiction."""
    if not isinstance(ver, int) or ver != TOOL_CALL_FACT_VER or not isinstance(bits, int) or not 0 <= bits < 1 << 19:
        return None
    try:
        fields = tuple(names[(bits >> shift) & mask] for shift, mask, names in FACT_FIELDS)
    except IndexError:
        return None
    source, result, mode, phase, coverage, mechanism, dest = fields
    if coverage == 'Missing_Result' and result == 'Success':
        return None
    if source in ('Unknown', 'Transcript_Inferred'):
        return fields if result == mechanism == dest == 'Unknown' else None
    if (coverage == 'Unsupported_Producer' or (source == 'Guard_Event') != (result == 'Policy_Denial')
            or (source == 'Validator_Event') != (result == 'Validation_Refusal')
            or dest != 'Unknown' and result != 'Policy_Denial'):
        return None
    if mechanism == 'Batch_Write_Read' and (mode != 'Parallel_Batch' or phase != 'Search_Read'):
        return None
    if mechanism in ('Explicit_Watch_Wait', 'Repeated_Foreground_Poll') and phase != 'Wait_Watch':
        return None
    if mechanism == 'Repeated_Foreground_Poll' and mode != 'Foreground':
        return None
    if mechanism == 'Pre_Dispatch_Refusal' and result != 'Validation_Refusal':
        return None
    if mechanism in ('Missing_Runtime_Prerequisite', 'Python_Import_Error') and result != 'Runtime_Failure':
        return None
    return fields


def challenger_class(f: tuple | None) -> str | None:
    if not f:
        return None
    source, outcome, _, _, coverage, mechanism, _ = f
    if source not in ('Trusted_Tool_Event', 'Guard_Event', 'Validator_Event') or coverage == 'Missing_Result':
        return None
    if outcome in ('User_Cancel', 'Dev_Failure'):
        return None
    if outcome in ('Policy_Denial', 'Validation_Refusal', 'Runtime_Failure'):
        return outcome.lower()
    if mechanism in ('Batch_Write_Read', 'Repeated_Foreground_Poll'):
        return mechanism.lower()
    return 'clean' if outcome == 'Success' else None


def challenger(db: sqlite3.Connection, cutoff: dt.datetime, *, triage: list | None = None) -> dict:
    """One read snapshot. One episode per root/local day, regardless of retry count."""
    hi, off = ms(cutoff), tz_ms(cutoff)
    window = (hi - WINDOW_DAYS * DAY_MS, hi)
    groups, strata, op_tools = {}, {}, {}
    total = unknown = 0
    db.execute('BEGIN DEFERRED')
    try:
        missing = not has_fact_schema(db)
        extra = joins = ''
        if triage is not None and not missing:
            extra = ', tc.is_error, es.val, op.val'
            joins = ' LEFT JOIN tool_strings es ON es.id = tc.err_sig_id LEFT JOIN tool_strings op ON op.id = tc.op_id'
        source = f"""FROM tool_calls tc JOIN sources s ON s.source_id = tc.source_id{joins}
            WHERE tc.ts_ms >= ?1 AND tc.ts_ms < ?2 AND {DEDUP_PREDICATE_SQL}"""
        if missing:
            try:
                count, = db.execute(f'SELECT COUNT(*) {source}', window).fetchone()
            except sqlite3.OperationalError as exc:
                if not str(exc).startswith(('no such table:', 'no such column:')):
                    raise
                count = 'unknown'
            return dict(evidence_status='unknown', missing_fact_schema=True, unknown_or_untrusted=count,
                        ranked=[], blind_packets=[])
        # Include unsupported transcripts even if they produced only session stats.
        incomplete, = db.execute(f"""SELECT EXISTS (SELECT 1 FROM sources s WHERE s.kind = 'transcript'
            AND (s.harness NOT IN ('pi','claude') OR s.tool_calls_ver < {TOOL_CALLS_SCHEMA_VER}) AND (
            EXISTS (SELECT 1 FROM tool_calls t WHERE t.source_id = s.source_id AND t.ts_ms >= ?1 AND t.ts_ms < ?2)
            OR EXISTS (SELECT 1 FROM session_stats st WHERE st.source_path = s.path
            AND st.date_ts * 1000 >= ?1 AND st.date_ts * 1000 < ?2)))
            OR EXISTS (SELECT 1 FROM tool_calls tc WHERE tc.ts_ms >= ?1 AND tc.ts_ms < ?2
            AND NOT EXISTS (SELECT 1 FROM main.sources ms WHERE ms.source_id = tc.source_id))""", window).fetchone()
        rows = db.execute(f"""SELECT tc.fact_ver, tc.fact_bits, tc.op_id, tc.tool_id, {ROOT_SQL},
            tc.ts_ms, tc.dur_reliable, tc.duration_ms{extra} {source}""", window)
        for ver, bits, op, tool, root, ts, reliable, duration, *rest in rows:
            total += 1
            key = (op, 0) if op else (0, tool)
            if op > 0 and tool:
                op_tools.setdefault(op, set()).add(tool)
            counts = strata.setdefault(key, [0, 0])  # unknown, clean
            f = unpack_facts(ver, bits)
            name = challenger_class(f) if root and (op or tool) else None
            if name is None:
                counts[0] += 1
                unknown += 1
                continue
            if name == 'clean':
                counts[1] += 1
                continue
            if name not in groups:
                groups[name] = dict(keys=set(), episodes=set(), subjects=set(), calls=0, duration=0, missing=0)
            g = groups[name]
            g['keys'].add(key)
            g['episodes'].add((root, (ts + off) // DAY_MS))
            g['calls'] += 1
            measured = measured_duration(reliable, duration, f)
            g['duration'] += measured or 0
            g['missing'] += measured is None
            if triage is not None:
                g['subjects'].add(row_subject(*rest))
    finally:
        db.rollback()

    ranked = []
    for name, g in groups.items():
        episodes = len(g['episodes'])
        roots = len({r for r, d in g['episodes']})
        days = len({d for r, d in g['episodes']})
        if episodes < 3 or roots < 2 or days < 2:
            continue
        possible = g['keys'] | {(0, 0)}
        for op, _ in g['keys']:
            possible.update((0, tool) for tool in op_tools.get(op, ()))
        unseen = sum(strata[k][0] for k in possible if k in strata)
        clean = sum(strata[k][1] for k in g['keys'])
        counts_known = not incomplete and unseen == 0
        ranked.append(dict(mechanism=name, supporting_calls=g['calls'], supporting_episodes=episodes,
                           distinct_roots=roots, distinct_days=days, counterexamples=clean if counts_known else 'unknown',
                           unknown_observations=unseen, reliable_duration_ms=g['duration'], missing_timing=g['missing'],
                           evidence_status='observed' if counts_known and not g['missing'] else 'partial',
                           avoidability='unknown'))
        if triage is not None:
            p = ranked[-1]
            counts = dict.fromkeys((*FACT_CLASSES, 'unknown'), 0)
            counts[name] = g['calls']
            evidence = blind_row(p, subjects=g['subjects'], observations=g['calls'], episodes=episodes,
                                 distinct_roots=roots, distinct_days=days, reliable_duration_ms=g['duration'],
                                 missing_timing=g['missing'], fact_counts=counts)
            assert evidence['observations'] == p['supporting_calls'] and evidence['episodes'] == p['supporting_episodes']
            assert all(evidence[k] == p[k] for k in BLIND_FIELDS & p.keys())
            triage.append(('challenger', p, evidence))
    ranked.sort(key=lambda p: (-p['supporting_episodes'], -p['reliable_duration_ms'], p['mechanism']))
    partial = incomplete or unknown or any(g['missing'] for g in groups.values())
    status = 'unknown' if total == unknown else 'partial' if partial else 'observed'
    return dict(evidence_status=status, missing_fact_schema=missing, unknown_or_untrusted=unknown,
                ranked=ranked, blind_packets=sorted(ranked, key=json.dumps))


# ---- offline blind triage ----

ARMS = ('incumbent', 'challenger')
FACT_CLASSES = ('batch_write_read', 'repeated_foreground_poll', 'policy_denial', 'runtime_failure', 'validation_refusal')
BLIND_FIELDS = set('category subject observations episodes distinct_roots distinct_days counterexamples '
                   'reliable_duration_ms missing_timing fact_counts evidence_status avoidability'.split())
PACKET_FIELDS = {
    'incumbent': set('mechanism key eligible_observations distinct_roots distinct_days opportunity_definition '
                     'denominator counterexamples reliable_timing missing_timing reliable_fraction missing_schema_sources '
                     'unsupported_harness_sources evidence_status avoidability'.split()),
    'challenger': set('mechanism supporting_calls supporting_episodes distinct_roots distinct_days counterexamples '
                      'unknown_observations reliable_duration_ms missing_timing evidence_status avoidability'.split()),
}
PACKET_VALUES = {
    'category': {'failure', 'polling', 'slow_operation'},
    'subject': ERROR_FAMILIES | set(BLIND_OPS.values()) | {'other', 'mixed'},
    'mechanism': {'recurring_error', 'polling', 'slow_op', *FACT_CLASSES},
    'key': ERROR_FAMILIES | set(BLIND_OPS.values()) | {'other'},
    'opportunity_definition': {'unknown', 'indexed_same_op', 'reliable_nonpoll_shell_same_op'},
    'avoidability': {'unknown'},
    'evidence_status': {'observed', 'partial', 'unknown'},
}


def canonical_json(value) -> bytes:
    return json.dumps(value, sort_keys=True, separators=(',', ':'), allow_nan=False).encode()


def packet_digest(arm: str, packet: dict, blind_row: dict) -> str:
    # Check both names and values: even an allowed label must never carry arbitrary index text.
    if (arm not in ARMS or not isinstance(packet, dict) or not isinstance(blind_row, dict)
            or packet.keys() != PACKET_FIELDS[arm] or blind_row.keys() != BLIND_FIELDS):
        die('unexpected blind packet fields')
    for k, v in (*packet.items(), *blind_row.items()):
        if k in PACKET_VALUES:
            ok = isinstance(v, str) and v in PACKET_VALUES[k]
        elif k == 'fact_counts':
            ok = (isinstance(v, dict) and v.keys() == {*FACT_CLASSES, 'unknown'}
                  and all(type(n) is int and n >= 0 for n in v.values()) and sum(v.values()) == blind_row['observations'])
        elif k == 'reliable_fraction':
            ok = type(v) in (float, int) and 0 <= v <= 1
        else:
            ok = (type(v) is int and v >= 0) or (k in ('denominator', 'counterexamples') and v == 'unknown')
        if not ok:
            die('unexpected blind packet value')
    bound = dict(arm=arm, source_packet=packet, blind_row=blind_row)
    return hashlib.sha256(canonical_json(bound)).hexdigest()


def blind_row(packet, *, subjects, observations, episodes, distinct_roots, distinct_days,
              reliable_duration_ms, missing_timing, fact_counts) -> dict:
    categories = {'polling': 'polling', 'repeated_foreground_poll': 'polling', 'slow_op': 'slow_operation'}
    status = packet['evidence_status']
    return dict(category=categories.get(packet['mechanism'], 'failure'),
                subject=next(iter(subjects)) if len(subjects) == 1 else 'mixed', observations=observations,
                episodes=episodes, distinct_roots=distinct_roots, distinct_days=distinct_days,
                counterexamples=packet['counterexamples'], reliable_duration_ms=reliable_duration_ms,
                missing_timing=missing_timing, fact_counts=fact_counts, avoidability='unknown',
                evidence_status='partial' if missing_timing and status == 'observed' else status)


def cmd_triage_export(a: argparse.Namespace) -> None:
    if os.path.realpath(a.out_blind) == os.path.realpath(a.out_key):
        die('blind and key must be different files')
    db_path = os.path.join(a.root, 'index.db') if a.root else expand(a.db)
    cutoff = parse_cutoff(a.cutoff) if a.cutoff else root_cutoff(a.root)
    if a.tz_hours is not None:
        cutoff = cutoff.astimezone(dt.timezone(dt.timedelta(hours=a.tz_hours)))
    triage = []
    with contextlib.closing(open_ro(db_path)) as db:
        inc = discovery(db, cutoff, triage=triage)
        ch = challenger(db, cutoff, triage=triage)
    assert len(triage) == len(inc['packets']) + len(ch['blind_packets'])
    funnel = inc['funnel']
    # Schema availability is a property of the snapshot; only the challenger depends on it.
    missing = ch['missing_fact_schema']
    arms = dict(incumbent=dict(evidence_status=funnel['evidence_status'], missing_fact_schema=missing, funnel=funnel),
                challenger=dict(evidence_status=ch['evidence_status'], missing_fact_schema=missing,
                                funnel=dict(unknown_or_untrusted=ch['unknown_or_untrusted'],
                                            passing_groups=len(ch['blind_packets']))))
    # Even a known seed must not recover the rank order or an arm partition.
    seed = secrets.randbits(64) if a.seed is None else a.seed
    entries = [(arm, packet, evidence, packet_digest(arm, packet, evidence)) for arm, packet, evidence in triage]
    entries.sort(key=lambda e: (canonical_json(e[2]), hashlib.sha256(f'{seed}:{e[3]}'.encode()).digest()))
    random.Random(seed).shuffle(entries)
    blind, rows = [], {}
    for i, (arm, packet, evidence, digest) in enumerate(entries, 1):
        row_id = f'row_{i:02d}'
        rows[row_id] = dict(arm=arm, source_packet=packet, blind_row=evidence, packet_sha256=digest)
        blind.append(dict(row_id=row_id, **evidence))
    data = canonical_json(blind)
    key = canonical_json(dict(blind_sha256=hashlib.sha256(data).hexdigest(), cutoff=cutoff.isoformat(),
                              tz_hours=cutoff.utcoffset().total_seconds() / 3600, arms=arms, rows=rows))
    # Open without truncation first: aliases (including hard links and case folding) must
    # never put the key in the reviewer's file or overwrite the source snapshot.
    flags = os.O_WRONLY | os.O_CREAT | os.O_NOFOLLOW
    with os.fdopen(os.open(a.out_blind, flags, 0o600), 'wb') as b, os.fdopen(os.open(a.out_key, flags, 0o600), 'wb') as k:
        if (os.path.samefile(b.fileno(), k.fileno()) or os.path.samefile(b.fileno(), db_path)
                or os.path.samefile(k.fileno(), db_path)):
            die('blind, key and snapshot must be different files')
        for file, content in ((b, data), (k, key)):
            os.fchmod(file.fileno(), 0o600)
            file.truncate(0)
            file.write(content)


def unique_fields(pairs: list) -> dict:
    # JSON's default last-value-wins would silently discard duplicate IDs or labels.
    obj = dict(pairs)
    if len(obj) != len(pairs):
        die('duplicate triage JSON field')
    return obj


def read_verdicts(f, rows: dict) -> dict:
    labels = ('yes', 'no', 'uncertain')
    verdicts = json.load(f, object_pairs_hook=unique_fields)
    if not isinstance(verdicts, list):
        die('expected a verdict list')
    result = {}
    for v in verdicts:
        row_id, real, worth = v['row_id'], v['real'], v['worth_fixing']
        if row_id not in rows or row_id in result:
            die('unknown or duplicate verdict row_id')
        if real not in labels or worth not in labels or (worth == 'yes' and real != 'yes'):
            die('invalid or contradictory verdict')
        result[row_id] = real, worth
    if result.keys() != rows.keys():
        die('missing verdict row_id')
    return result


def cmd_triage_score(a: argparse.Namespace) -> None:
    with open(a.key) as f:
        key = json.load(f, object_pairs_hook=unique_fields)
    with open(a.blind, 'rb') as f:
        data = f.read()
    if hashlib.sha256(data).hexdigest() != key['blind_sha256']:
        die('blind SHA-256 mismatch')
    rows, blind = key['rows'], json.loads(data, object_pairs_hook=unique_fields)
    if not isinstance(rows, dict) or not isinstance(blind, list) or len(rows) != len(blind):
        die('blind/key row mismatch')
    for i, packet in enumerate(blind, 1):
        if not isinstance(packet, dict):
            die('invalid blind row')
        row_id = packet.pop('row_id')
        entry = rows[row_id]
        if (not isinstance(entry, dict) or row_id != f'row_{i:02d}'
                or canonical_json(entry['blind_row']) != canonical_json(packet)
                or packet_digest(entry['arm'], entry['source_packet'], packet) != entry['packet_sha256']):
            die('blind/key packet mismatch')
    with open(a.reviewer_a) as fa, open(a.reviewer_b) as fb:
        if os.path.samefile(fa.fileno(), fb.fileno()):
            die('reviewer verdicts must be different files')
        left, right = read_verdicts(fa, rows), read_verdicts(fb, rows)
    fields = ('total', 'supported_real', 'both_not_real', 'uncertain', 'worth_fixing',
              'exact_agreement', 'real_agreement', 'worth_fixing_agreement')
    arms = {arm: dict.fromkeys(fields, 0) for arm in ARMS}
    for row_id, entry in rows.items():
        counts = arms[entry['arm']]
        (r1, w1), (r2, w2) = left[row_id], right[row_id]
        counts['total'] += 1
        counts['real_agreement'] += r1 == r2
        counts['worth_fixing_agreement'] += w1 == w2
        counts['exact_agreement'] += left[row_id] == right[row_id]
        if r1 == r2 == 'yes':
            counts['supported_real'] += 1
            counts['worth_fixing'] += w1 == w2 == 'yes'
        elif r1 == r2 == 'no':
            counts['both_not_real'] += 1
        else:
            counts['uncertain'] += 1
    overall = {k: sum(c[k] for c in arms.values()) for k in fields}
    for arm, counts in arms.items():
        status = key['arms'][arm]['evidence_status']
        if status not in PACKET_VALUES['evidence_status']:
            die('invalid snapshot status')
        counts['evidence_status'] = status
        counts['gate_status'] = 'assessable' if status == 'observed' and counts['total'] else 'insufficient_evidence'
    overall['gate_status'] = ('assessable' if all(c['gate_status'] == 'assessable' for c in arms.values())
                              else 'insufficient_evidence')
    if a.json:
        print(json.dumps(dict(overall=overall, arms=arms), indent=2))
    else:
        for name, summary in [('overall', overall), *arms.items()]:
            print(name, ' '.join(f'{k}={v}' for k, v in summary.items()))


def cmd_rank(a: argparse.Namespace) -> None:
    db_path = os.path.join(a.root, "index.db") if a.root else expand(a.db)
    cutoff = parse_cutoff(a.cutoff) if a.cutoff else root_cutoff(a.root)
    with contextlib.closing(open_ro(db_path)) as db:
        rows = rank(db, cutoff, a.top)
    sealed = manifest_sha256(os.path.abspath(a.root)) if a.root else None
    if a.json:
        print(json.dumps({"cutoff": cutoff.isoformat(), "manifest_sha256": sealed, "candidates": rows}, indent=2))
        return
    if a.root:
        print(f"# root manifest sha256 {sealed}")
    for x in rows:
        print(f"{x['rank']:3d}  {x['score']:10.1f}  {x['class']:4s}  n={x['count']:<5d} sess={x['root_sessions']:<4d} days={x['days']:<2d}  {x['key'][:110]}")


COMPARED = ("rank", "class", "key", "count", "root_sessions", "days", "waste_s", "chronicity", "score", "sessions",
            "baseline_p50_s", "p50_s")


def compare(db: sqlite3.Connection, cutoff: dt.datetime, ours: list[dict], theirs: dict) -> list[str]:
    """Every difference between rank()'s candidates and another list in rank --json's shape. A
    rate_per_1k in theirs is checked against placebo's rate over the window (none for slow)."""
    out = []
    if not isinstance(theirs, dict) or not isinstance(theirs.get("candidates"), list):
        return ["candidates: not rank --json's shape"]
    if "cutoff" in theirs and parse_cutoff(theirs["cutoff"]) != cutoff:
        out.append(f"cutoff: replay {cutoff.isoformat()}, candidates {theirs['cutoff']}")
    cands = theirs["candidates"]
    if len(cands) != len(ours):
        out.append(f"length: replay {len(ours)}, candidates {len(cands)}")
    c = ms(cutoff)
    lo = c - WINDOW_DAYS * DAY_MS
    for i, (x, y) in enumerate(zip(ours, cands), 1):
        if not isinstance(y, dict):
            out.append(f"#{i}: not an object")
            continue
        for k in COMPARED:
            if x.get(k) != y.get(k):
                out.append(f"#{i} {k}: replay {x.get(k)!r}, candidates {y.get(k)!r}")
        try:
            same_last = dt.datetime.fromisoformat(y["last"]) == dt.datetime.fromisoformat(x["last"])
        except (KeyError, TypeError, ValueError):
            same_last = False
        if not same_last:
            out.append(f"#{i} last: replay {x['last']!r}, candidates {y.get('last')!r}")
        if "rate_per_1k" in y:
            want = None if x["class"] == "slow" else rate(db, x, lo, c, hit_tools(db, x, lo, c))
            if want != y["rate_per_1k"]:
                out.append(f"#{i} rate_per_1k: replay {want!r}, candidates {y['rate_per_1k']!r}")
    return out


def cmd_compare(a: argparse.Namespace) -> None:
    db_path = os.path.join(a.root, "index.db") if a.root else expand(a.db)
    cutoff = parse_cutoff(a.cutoff) if a.cutoff else root_cutoff(a.root)
    with open(a.candidates) as f:
        theirs = json.load(f)
    with contextlib.closing(open_ro(db_path)) as db:
        ours = rank(db, cutoff, a.top)
        diffs = compare(db, cutoff, ours, theirs)
    for d in diffs:
        print(d)
    if diffs:
        print(f"compare: {len(diffs)} differences")
        sys.exit(1)
    print(f"compare: {len(ours)} candidates equal")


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
    with contextlib.closing(open_ro(os.path.join(root, "index.db"))) as db:
        cands = rank(db, cutoff, 0)
    res = scored(cfg, cands)
    found = sum(r["top5"] for r in res)
    for r in res:
        where = f"rank {r['rank']}" if r["rank"] else "not ranked"
        print(f"item {r['item']}: {where}{'  (top 5)' if r['top5'] else ''}  {r['title']}{'  [weak match: ' + r['weak'] + ']' if r['weak'] else ''}")
    print(f"score: {found} of {len(res)} items in the top 5 at {cutoff.isoformat()} ({len(cands)} candidates)")
    print(f"root manifest sha256: {manifest_sha256(root)}")
    if a.sheet and os.path.isfile(a.sheet):
        labels = read_labels(a.sheet)
        real = sum(v == "real-and-worth-fixing" for v in labels.values())
        print(f"held-out precision: {real} of {len(labels)} labelled real-and-worth-fixing")


def cmd_sheet(a: argparse.Namespace) -> None:
    cfg = load_config(a.config)
    root = os.path.abspath(a.root)
    cutoff = root_cutoff(root)
    with contextlib.closing(open_ro(os.path.join(root, "index.db"))) as db:
        cands = [x for x in rank(db, cutoff, 0) if not any(match_item(i, x) for i in cfg["answer_key"]["items"])][:a.n]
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
    return hits * 1000 / opp if opp >= RATE_MIN_CALLS else None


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
    tz = dt.timezone(dt.timedelta(hours=a.tz_hours))
    with contextlib.closing(open_ro(os.path.join(a.root, "index.db") if a.root else expand(a.db))) as db:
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
    s.add_argument("--limit", type=int, default=200, help="rows or lines at most (sql, session, grep)")
    s.set_defaults(fn=cmd_evidence)
    ev = s.add_subparsers(dest="kind", required=True)
    ev.add_parser("sql", help="one read-only query on the cut index").add_argument("query")
    ev.add_parser("session", help="a session's transcript chunks").add_argument("session_id")
    e = ev.add_parser("grep", help="a regex over the root's files (not .git, not index.db)")
    e.add_argument("regex")
    e.add_argument("--path", help="a folder inside the root")
    gv = ev.add_parser("git", help="a committed object in a cut repository").add_subparsers(dest="verb", required=True)
    g = gv.add_parser("log", help="the cut branch's history")
    g.add_argument("repo")
    g.add_argument("path", nargs="?")
    g.add_argument("--grep", help="commit messages matching")
    g.add_argument("--pickaxe", help="commits that change how often this text occurs (git -S)")
    g.add_argument("--since", help="a date git understands")
    g.add_argument("-n", type=int, default=20)
    g = gv.add_parser("show", help="a commit: message, stat and patch")
    g.add_argument("repo")
    g.add_argument("sha")
    g = gv.add_parser("cat", help="a file as a commit has it")
    g.add_argument("repo")
    g.add_argument("sha")
    g.add_argument("path")
    g = gv.add_parser("blame", help="who last changed each line, as of a commit (default: the cut tip)")
    g.add_argument("repo")
    g.add_argument("path")
    g.add_argument("sha", nargs="?")
    g.add_argument("--lines", help="A,B")
    s = sub.add_parser("rank", help="the ranked candidates at the cutoff")
    g = s.add_mutually_exclusive_group(required=True)
    g.add_argument("--root")
    g.add_argument("--db", help="any index database; needs --cutoff")
    s.add_argument("--cutoff")
    s.add_argument("--top", type=int, default=20)
    s.add_argument("--json", action="store_true")
    s.set_defaults(fn=cmd_rank)
    s = sub.add_parser("compare", help="another ranked list (deckhand-core-serve rank) against rank, exit 1 on a difference")
    g = s.add_mutually_exclusive_group(required=True)
    g.add_argument("--root")
    g.add_argument("--db", help="any index database; needs --cutoff")
    s.add_argument("--cutoff")
    s.add_argument("--candidates", required=True, help="rank --json's shape")
    s.add_argument("--top", type=int, default=20, help="as the list was made with (0: all)")
    s.set_defaults(fn=cmd_compare)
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
    s = sub.add_parser("triage-export", help="shuffle blind aggregate packets; keep --out-key private")
    g = s.add_mutually_exclusive_group(required=True)
    g.add_argument("--root")
    g.add_argument("--db", help="immutable snapshot; needs --cutoff")
    s.add_argument("--cutoff", help="ISO time with a UTC offset")
    s.add_argument("--tz-hours", type=float, help="override the cutoff UTC offset for day boundaries")
    s.add_argument("--seed", type=int, help="reproduce a shuffle (default: fresh random seed)")
    s.add_argument("--out-blind", required=True)
    s.add_argument("--out-key", required=True)
    s.set_defaults(fn=cmd_triage_export)
    s = sub.add_parser("triage-score", help="reconcile two blind reviews",
                       description="Each review is a JSON list of {row_id, real, worth_fixing}; labels: yes, no, uncertain.")
    s.add_argument("--blind", required=True)
    s.add_argument("--key", required=True)
    s.add_argument("--reviewer-a", required=True)
    s.add_argument("--reviewer-b", required=True)
    s.add_argument("--json", action="store_true")
    s.set_defaults(fn=cmd_triage_score)
    a = p.parse_args(argv)
    if a.cmd in ("rank", "compare", "triage-export") and a.db and not a.cutoff:
        die(f"{a.cmd} --db needs --cutoff")
    if a.cmd in ("triage-export", "triage-score"):
        try:
            return a.fn(a)
        except (OSError, KeyError, TypeError, ValueError, OverflowError) as exc:
            die(f"invalid triage input or output ({type(exc).__name__})")
    a.fn(a)


if __name__ == "__main__":
    main()
