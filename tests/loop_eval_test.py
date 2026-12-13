#!/usr/bin/env python3
"""Tests for scripts/loop-eval/replay.py on synthetic data: index, git repo, notes, evidence
boundaries, ranking/compare/placebo, and blind triage export/score. Run with python3 -B."""
from __future__ import annotations

import contextlib
import datetime as dt
import hashlib
import importlib.util
import io
import json
import os
import re
import shlex
import shutil
import sqlite3
import subprocess
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(HERE)
spec = importlib.util.spec_from_file_location("replay", os.path.join(REPO, "scripts", "loop-eval", "replay.py"))
rp = importlib.util.module_from_spec(spec)
spec.loader.exec_module(rp)

C = dt.datetime(2026, 12, 1, tzinfo=dt.timezone(dt.timedelta(hours=-5)))
C_MS = int(C.timestamp() * 1000)
DAY = 86_400_000
TOKEN = "zz_answer_token"

SCHEMA = """
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE tool_strings (id INTEGER PRIMARY KEY, val TEXT UNIQUE NOT NULL);
CREATE TABLE tool_calls (id INTEGER PRIMARY KEY, source_id INTEGER NOT NULL, ts_ms INTEGER NOT NULL DEFAULT 0,
	call_id_hash INTEGER NOT NULL DEFAULT 0, is_bridge_id INTEGER NOT NULL DEFAULT 0, model_id INTEGER NOT NULL DEFAULT 0,
	tool_id INTEGER NOT NULL DEFAULT 0, op_id INTEGER NOT NULL DEFAULT 0, arg_hash INTEGER NOT NULL DEFAULT 0,
	is_error INTEGER NOT NULL DEFAULT 0, is_benign_err INTEGER NOT NULL DEFAULT 0, err_sig_id INTEGER NOT NULL DEFAULT 0,
	duration_ms INTEGER NOT NULL DEFAULT -1, dur_reliable INTEGER NOT NULL DEFAULT 0, retry_pos INTEGER NOT NULL DEFAULT 0,
	turn_idx INTEGER NOT NULL DEFAULT 0, is_polling INTEGER NOT NULL DEFAULT 0);
CREATE INDEX idx_tool_calls_source_ts ON tool_calls(source_id, ts_ms);
CREATE TABLE sources (path TEXT PRIMARY KEY, kind TEXT NOT NULL, harness TEXT NOT NULL DEFAULT '', account_id TEXT NOT NULL,
	account_label TEXT NOT NULL, project_path TEXT NOT NULL, canonical_project TEXT NOT NULL DEFAULT '',
	session_id TEXT NOT NULL DEFAULT '', title TEXT NOT NULL, turn_count INTEGER NOT NULL DEFAULT 0,
	chunks_complete INTEGER NOT NULL DEFAULT 0, skipped_oversized_lines INTEGER NOT NULL DEFAULT 0,
	episode_summary TEXT NOT NULL DEFAULT '', mtime_ns INTEGER NOT NULL, size INTEGER NOT NULL, inode INTEGER NOT NULL DEFAULT 0,
	updated_at INTEGER NOT NULL, source_id INTEGER NOT NULL DEFAULT 0, parent_session_id TEXT NOT NULL DEFAULT '',
	subagent_run TEXT NOT NULL DEFAULT '', is_subagent INTEGER NOT NULL DEFAULT 0, project_root TEXT NOT NULL DEFAULT '',
	tool_calls_ver INTEGER NOT NULL DEFAULT 0);
CREATE TABLE session_stats (source_path TEXT PRIMARY KEY, session_id TEXT NOT NULL DEFAULT '', harness TEXT NOT NULL DEFAULT '',
	account_id TEXT NOT NULL DEFAULT '', project_root TEXT NOT NULL DEFAULT '', model TEXT NOT NULL DEFAULT '',
	title TEXT NOT NULL DEFAULT '', date_ts INTEGER NOT NULL DEFAULT 0, turn_count INTEGER NOT NULL DEFAULT 0,
	tool_calls INTEGER NOT NULL DEFAULT 0, max_err_streak INTEGER NOT NULL DEFAULT 0, max_identical_call_streak INTEGER NOT NULL DEFAULT 0,
	interrupts INTEGER NOT NULL DEFAULT 0, parent_session_id TEXT NOT NULL DEFAULT '', is_subagent INTEGER NOT NULL DEFAULT 0,
	ended_in_error INTEGER NOT NULL DEFAULT 0, end_error_sig TEXT NOT NULL DEFAULT '', agent_role TEXT NOT NULL DEFAULT '',
	input_tokens INTEGER NOT NULL DEFAULT 0, cost_usd REAL NOT NULL DEFAULT 0.0, duration_ms INTEGER NOT NULL DEFAULT 0,
	outcome TEXT NOT NULL DEFAULT '');
CREATE TABLE chunks (rowid INTEGER PRIMARY KEY, chunk_id TEXT UNIQUE NOT NULL, source_path TEXT NOT NULL,
	session_id TEXT NOT NULL DEFAULT '', kind TEXT NOT NULL, harness TEXT NOT NULL DEFAULT '', account_id TEXT NOT NULL,
	account_label TEXT NOT NULL, project_path TEXT NOT NULL, canonical_project TEXT NOT NULL DEFAULT '', role TEXT NOT NULL DEFAULT '',
	date TEXT NOT NULL, title TEXT NOT NULL, start_pos INTEGER NOT NULL, end_pos INTEGER NOT NULL, body TEXT NOT NULL);
CREATE VIRTUAL TABLE transcript_fts USING fts5(title, body, content='', contentless_delete=1, tokenize='porter unicode61 remove_diacritics 2');
CREATE VIRTUAL TABLE tool_fts USING fts5(title, body, content='', contentless_delete=1, tokenize='porter unicode61 remove_diacritics 2');
"""

STRINGS = {
    1: "bash", 2: "read", 3: "bash:python_import_error", 4: "bash:grep:exit_1",
    5: "bash:finished <n> tests in <n>ms. <n> test failed", 6: "bash:the user doesn't want to proceed with this tool use",
    7: "bash:" + TOKEN, 8: "bash:sleep", 9: "bash:buildslot.sh > build.sh test", 10: "read:enoent",
    11: "bash:python3:exit_1", 12: "model-x", 13: "ask_user",
}

HOSTILE = [
    "--output=/tmp/x", "--no-index", "-U", "--contents", "-f", "/etc/hosts", "../x", "HEAD@{now}", "HEAD:../../x",
    ":(top)../x", "a b", "a\nb", "-", "--", "", "--end-of-options", "-S", "..", "x/../../y", "deadbeef\n", "HEAD", "-n5",
]

FAKE_GIT = """#!/bin/sh
rev= batch=
for a in "$@"; do
  case $a in rev-parse) rev=1 ;; --batch) batch=1 ;; esac
done
{{
  for a in "$@"; do printf 'A%s\\000' "$a"; done
  if [ -n "$batch" ]; then printf S; cat; printf '\\000'; fi
  printf 'E\\000'
}} >> {log}
if [ -n "$rev" ]; then echo {sha}
elif [ -n "$batch" ]; then printf '%s blob 3\\nok\\n\\n' {sha}
else echo ok
fi
"""


def day(t_ms: int) -> str:
    return dt.datetime.fromtimestamp(t_ms / 1000, dt.timezone.utc).strftime("%Y-%m-%d")


def sha256_of(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def read(p: str) -> str:
    with open(p) as f:
        return f.read()


def write(p: str, text: str) -> None:
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, "w") as f:
        f.write(text)


def set_mtime(p: str, t: dt.datetime) -> None:
    os.utime(p, (t.timestamp(), t.timestamp()))


def writable(path: str) -> None:
    for dirpath, _, files in os.walk(path):
        for p in [dirpath] + [os.path.join(dirpath, f) for f in files]:
            if not os.path.islink(p):
                os.chmod(p, os.lstat(p).st_mode | 0o200)


def exec_sql(db_path: str, stmt: str, script: bool = False) -> None:
    with contextlib.closing(sqlite3.connect(db_path)) as con:
        if script:
            con.executescript(stmt)
        else:
            con.execute(stmt)
        con.commit()


def make_snapshot(path: str) -> None:
    with contextlib.closing(sqlite3.connect(path)) as db:
        db.executescript(SCHEMA)
        db.executemany("INSERT INTO tool_strings VALUES (?, ?)", STRINGS.items())
        db.execute("INSERT INTO meta VALUES ('schema_version', '11'), ('tool_calls_last_prune_s', '1')")
        sessions = [
            ("/t/a.jsonl", 1, "sess_a", "pi", C_MS - 10 * DAY, C_MS - 2 * DAY),
            ("/t/b.jsonl", 2, "sess_b", "pi", C_MS - 9 * DAY, C_MS - 1 * DAY),
            ("/t/c.jsonl", 3, "sess_c", "claude", C_MS - 8 * DAY, C_MS - 3 * DAY),
            ("/t/t.jsonl", 6, "sess_t", "pi", C_MS - 4 * DAY, C_MS - 4 * DAY),
            ("/t/r.jsonl", 4, "sess_r", "claude", C_MS - DAY, C_MS + 2 * DAY),
            ("/t/f.jsonl", 5, "sess_f", "pi", C_MS + DAY, C_MS + 3 * DAY),
        ]
        for p, sid, sess, h, first, last in sessions:
            mtime = C_MS + DAY if sess == "sess_t" else last
            db.execute("INSERT INTO sources VALUES (?, 'transcript', ?, 'acct', 'acct', '/proj', '/proj', ?, ?, 9, 1, 0, 'summary', ?, 1234, 77, ?, ?, '', '', 0, '/proj', 2)",
                       (p, h, sess, f"title {sess}", mtime * 1_000_000, mtime // 1000 + 100, sid))
            db.execute("INSERT INTO session_stats(source_path, session_id, harness, title, date_ts, tool_calls, input_tokens, cost_usd, duration_ms, outcome, ended_in_error, end_error_sig) "
                       "VALUES (?, ?, ?, ?, ?, 99, 5000, 1.5, 990000, 'done', 1, 'bash:late')", (p, sess, h, f"title {sess}", last // 1000))
            db.execute("INSERT INTO chunks(chunk_id, source_path, session_id, kind, harness, account_id, account_label, project_path, role, date, title, start_pos, end_pos, body) "
                       "VALUES (?, ?, ?, 'transcript', ?, 'acct', 'acct', '/proj', 'user', ?, 't', 0, 0, ?)",
                       (f"c{sid}a", p, sess, h, day(first), f"early words of {sess}"))
            db.execute("INSERT INTO chunks(chunk_id, source_path, session_id, kind, harness, account_id, account_label, project_path, role, date, title, start_pos, end_pos, body) "
                       "VALUES (?, ?, ?, 'transcript', ?, 'acct', 'acct', '/proj', 'tool', ?, 't', 1, 1, ?)",
                       (f"c{sid}b", p, sess, h, day(last), f"late words {TOKEN}" if last >= C_MS else f"tool output of {sess}"))
        db.execute("INSERT INTO chunks(chunk_id, source_path, kind, account_id, account_label, project_path, date, title, start_pos, end_pos, body) "
                   "VALUES ('m1', '/notes/MEMORY.md', 'memory', '', '', '', '2026-11-01', 'MEMORY', 0, 0, 'a note as it is today')")
        db.execute("INSERT INTO chunks(chunk_id, source_path, session_id, kind, account_id, account_label, project_path, date, title, start_pos, end_pos, body) "
                   "VALUES ('u1', '/t/a.jsonl', 'sess_a', 'transcript', 'acct', 'acct', '/proj', '', 't', 9, 9, 'undated words')")
        rows = []
        call = lambda sid, t, tool=1, op=1, err=0, polling=0, dur=-1: rows.append((sid, t, 12, tool, op, int(err != 0), err, dur, int(dur >= 0), polling))
        for d in (2, 3, 5, 7):
            call(1, C_MS - d * DAY, err=3)
            call(2, C_MS - d * DAY + 1000, err=3)
        for i in range(8):
            for sid, err in ((1, 4), (2, 5), (3, 6)):
                call(sid, C_MS - (i % 4 + 1) * DAY, err=err)
        call(1, C_MS - 4 * DAY, err=11)
        call(2, C_MS - 4 * DAY, err=11)
        for d in (1, 2):
            call(1, C_MS - d * DAY, op=8, polling=1)
            call(3, C_MS - d * DAY, op=8, polling=1)
        for d in range(16, 40, 4):
            call(1, C_MS - d * DAY, op=9, dur=10_000)
        for d in (1, 2, 3):
            call(1, C_MS - d * DAY, op=9, dur=40_000)
            call(2, C_MS - d * DAY, op=9, dur=40_000)
        for d in (16, 20, 24, 28, 32, 1, 2, 3):
            call(1 + d % 2, C_MS - d * DAY, tool=13, op=13, dur=10_000 if d > 10 else 60_000)
        call(3, C_MS - 6 * DAY, tool=2, op=2, err=10)
        call(3, C_MS - 6 * DAY + 1, tool=2, op=2, err=10)
        call(4, C_MS - DAY + 1000, err=3)
        call(4, C_MS - DAY + 2000)
        for k in range(3):
            call(4, C_MS + DAY + k, err=7)
        call(5, C_MS + 2 * DAY, err=7)
        db.executemany("INSERT INTO tool_calls(source_id, ts_ms, model_id, tool_id, op_id, is_error, err_sig_id, duration_ms, dur_reliable, is_polling) "
                       "VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)", rows)
        db.commit()


def fixture_db() -> sqlite3.Connection:
    db = sqlite3.connect(":memory:")
    db.executescript(SCHEMA)
    db.executemany("INSERT INTO tool_strings VALUES (?, ?)", STRINGS.items())
    for sid, h in ((1, "pi"), (2, "claude")):
        db.execute("INSERT INTO sources(path, kind, harness, account_id, account_label, project_path, session_id, title, mtime_ns, size, updated_at, source_id) "
                   "VALUES (?, 'transcript', ?, '', '', '', ?, '', 0, 0, 0, ?)", (f"/t/{sid}", h, f"s{sid}", sid))
    return db


def git(cwd, *args, date=None):
    env = dict(os.environ, GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)
    if date:
        env.update(GIT_AUTHOR_DATE=date.isoformat(), GIT_COMMITTER_DATE=date.isoformat())
    return subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid", *args],
                          cwd=cwd, env=env, check=True, capture_output=True, text=True).stdout


def make_repo(path: str) -> dict:
    os.makedirs(path)
    git(path, "init", "-q", "--initial-branch=main")
    shas = {}
    for name, when in (("old", C - dt.timedelta(days=10)), ("before", C - dt.timedelta(days=1)), ("after", C + dt.timedelta(days=1))):
        write(os.path.join(path, f"{name}.txt"), f"{name}\n" + (TOKEN if name == "after" else ""))
        if name == "old":
            os.symlink("/etc", os.path.join(path, "abs-link"))
        git(path, "add", ".")
        git(path, "commit", "-q", "-m", name, date=when)
        shas[name] = git(path, "rev-parse", "HEAD").strip()
    git(path, "checkout", "-q", "-b", "fix/later")
    write(os.path.join(path, "fix.txt"), "fix\n")
    git(path, "add", ".")
    git(path, "commit", "-q", "-m", "fix " + TOKEN, date=C + dt.timedelta(days=2))
    git(path, "tag", "v9")
    git(path, "checkout", "-q", "main")
    return shas


def exploits(outside: str, victim: str) -> list[str]:
    return [
        f"proj blame --contents {outside} old.txt", "proj blame --contents /etc/hosts README.md",
        f"proj grep -f {outside}", f"proj diff --no-index {outside} old.txt", "proj log -- ../../outside.txt",
        f"proj show HEAD -- {outside}", "proj log --output=x", "proj -C .. log", ". log", ".. log", "proj/.. log",
        f"proj diff -U --no-index -U {outside} -U --output=leak.txt old.txt",
        f"proj diff -U --output={victim}", f"proj diff -U {outside} old.txt",
    ]


def hostile_calls(name: str, sha: str, values: list[str]):
    for v in values:
        for kw in ({"path": v}, {"grep": v}, {"pickaxe": v}, {"since": v}):
            yield "log", (name,), kw
        yield "log", (v,), {}
        yield "show", (name, v), {}
        yield "cat", (name, v, "before.txt"), {}
        yield "cat", (name, sha, v), {}
        yield "blame", (name, v), {}
        yield "blame", (name, "before.txt", v), {}
        yield "blame", (name, "before.txt"), {"lines": v}


def run_captured(fn, *args, **kw) -> tuple[int, str]:
    out, err = io.StringIO(), io.StringIO()
    code = 0
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        try:
            res = fn(*args, **kw)
            if isinstance(res, str):
                out.write(res)
        except SystemExit as e:
            code = e.code or 0
    return code, out.getvalue() + err.getvalue()


def run(cmd: str, *argv: str) -> tuple[int, str]:
    return run_captured(rp.main, [cmd, *argv])


def call_verb(root: str, verb: str, args: tuple, kw: dict) -> tuple[int, str]:
    fn = {"log": rp.git_log, "show": rp.git_show, "cat": rp.git_cat, "blame": rp.git_blame}[verb]
    return run_captured(fn, root, *args, **kw)


class ReplayTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="loop-eval-")
        t = cls.tmp
        cls.snap = os.path.join(t, "snap.db")
        make_snapshot(cls.snap)
        cls.shas = make_repo(os.path.join(t, "src-repo"))
        stale = os.path.join(t, "stale-repo")
        os.makedirs(stale)
        git(stale, "init", "-q", "--initial-branch=main")
        git(stale, "commit", "-q", "--allow-empty", "-m", "ancient", date=C - dt.timedelta(days=400))

        mem = os.path.join(t, "memory")
        os.makedirs(os.path.join(mem, "recall"))
        write(os.path.join(mem, "MEMORY.md"),
              "# Memory\n- [kind:fact] dated before <!-- ^mem_aaa -->\n- [kind:fact] added after <!-- ^mem_bbb -->\n"
              "- [kind:fact] no record <!-- ^mem_ccc -->\nlater prose with no date\n"
              "- [kind:fact] dated before, extended later <!-- ^mem_eee -->\n")
        write(os.path.join(mem, "USER.md"), "- unchanged since before <!-- ^mem_ddd -->\n")
        set_mtime(os.path.join(mem, "USER.md"), C - dt.timedelta(days=5))
        write(os.path.join(mem, "changes.log"),
              "2026-11-20T10:00:00.000Z pi:x MEMORY.md add - dated before\n"
              "2026-12-03T10:00:00.000Z pi:x MEMORY.md add - added after\n")
        for d, when in (("2026-11-29", C + dt.timedelta(days=1)), ("2026-11-30", C - dt.timedelta(hours=1)), ("2026-12-02", C + dt.timedelta(days=1))):
            p = os.path.join(mem, "daily", f"{d}.md")
            write(p, d)
            set_mtime(p, when)

        cls.outside = os.path.join(t, "outside.txt")
        write(cls.outside, "OUTSIDE_SECRET\n")
        files = os.path.join(t, "instr")
        for name, when in (("AGENTS.md", C - dt.timedelta(days=3)), ("new.md", C + dt.timedelta(days=3)), ("plans/p.md", C - dt.timedelta(days=3))):
            p = os.path.join(files, name)
            write(p, name)
            set_mtime(p, when)

        cls.cfg = os.path.join(t, "config.json")
        write(cls.cfg, json.dumps({
            "repos": [{"name": "proj", "path": os.path.join(t, "src-repo"), "branch": "main"},
                      {"name": "stale", "path": os.path.join(t, "stale-repo")},
                      {"name": "gone", "path": os.path.join(t, "missing")}],
            "memory": mem, "files": {"instructions": files}, "deny": [os.path.join(t, "denied")],
            "answer_key": {"leak_tokens": [TOKEN], "items": [
                {"id": 1, "title": "imports", "match": [{"class": "err", "re": "python_import_error"}]},
                {"id": 2, "title": "sleeps", "match": [{"class": "poll", "re": "sleep"}], "weak": "made up"},
            ]},
        }))
        cls.root = os.path.join(t, "root")
        code, out = run("prepare", "--config", cls.cfg, "--snapshot", cls.snap, "--cutoff", C.isoformat(), "--out", cls.root)
        assert code == 0, out
        cls.report = json.loads(out)

    @classmethod
    def tearDownClass(cls):
        writable(cls.tmp)
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def q(self, sql, *p, db=None):
        with contextlib.closing(sqlite3.connect(db or os.path.join(self.root, "index.db"))) as con:
            return con.execute(sql, p).fetchall()

    def copy_root(self) -> str:
        dst = tempfile.mkdtemp(prefix="loop-eval-leak-", dir=self.tmp)
        shutil.rmtree(dst)
        shutil.copytree(self.root, dst, symlinks=True)
        writable(dst)
        return dst

    def test_prepare_cuts_index_sessions_repos_memory_files_and_seals_manifest(self):
        # Index & running sessions.
        self.assertEqual(self.q("SELECT COUNT(*) FROM tool_calls WHERE ts_ms >= ?", C_MS)[0][0], 0)
        self.assertEqual(sorted(r[0] for r in self.q("SELECT session_id FROM sources")), ["sess_a", "sess_b", "sess_c", "sess_r", "sess_t"])
        self.assertEqual(self.q("SELECT COUNT(*) FROM chunks WHERE kind != 'transcript' OR body LIKE ?", f"%{TOKEN}%")[0][0], 0)
        self.assertEqual(self.q("SELECT COUNT(*) FROM tool_strings WHERE val LIKE ?", f"%{TOKEN}%")[0][0], 0)
        self.assertEqual(self.q("SELECT COUNT(*) FROM transcript_fts WHERE transcript_fts MATCH 'early'")[0][0], 5)
        self.assertEqual(self.q("SELECT MAX(size), MAX(inode) FROM sources")[0], (0, 0))
        self.assertEqual(self.q("SELECT COUNT(*) FROM meta WHERE key = 'tool_calls_last_prune_s'")[0][0], 0)
        self.assertEqual(self.q("SELECT COUNT(*) FROM chunks WHERE body = 'undated words'")[0][0], 0)
        self.assertEqual(os.stat(os.path.join(self.root, "index.db")).st_mode & 0o777, 0o400)
        self.assertEqual(os.stat(self.root).st_mode & 0o777, 0o500)

        self.assertEqual(self.q("SELECT tool_calls, max_err_streak, input_tokens, cost_usd, duration_ms, outcome, ended_in_error, end_error_sig, title "
                                "FROM session_stats WHERE session_id = 'sess_r'")[0], (2, 1, 0, 0.0, 0, "", 0, "", "title sess_r"))
        self.assertEqual(self.q("SELECT episode_summary, chunks_complete, turn_count FROM sources WHERE session_id = 'sess_r'")[0], ("", 0, 0))
        self.assertEqual(self.q("SELECT input_tokens, episode_summary FROM session_stats JOIN sources ON path = source_path WHERE sources.session_id = 'sess_a'")[0], (5000, "summary"))
        self.assertEqual(self.q("SELECT s.input_tokens, r.source_path FROM session_stats s LEFT JOIN replay_clamped r USING (source_path) WHERE session_id = 'sess_t'")[0], (0, "/t/t.jsonl"))

        # Cut repos.
        cut = os.path.join(self.root, "repos", "proj")
        self.assertEqual((self.report["repos"]["proj"], self.report["repos"]["gone"]), (self.shas["before"], "skipped: not a repository"))
        self.assertEqual(git(os.path.join(self.root, "repos", "stale"), "log", "--format=%s").split(), ["ancient"])
        self.assertEqual(git(cut, "rev-parse", "HEAD").strip(), self.shas["before"])
        self.assertEqual(git(cut, "for-each-ref", "--format=%(refname)").split(), ["refs/heads/replay"])
        self.assertNotIn(self.shas["after"], git(cut, "cat-file", "--batch-all-objects", "--batch-check=%(objectname)"))
        self.assertFalse(os.path.exists(os.path.join(cut, "after.txt")))
        self.assertFalse(os.path.lexists(os.path.join(cut, "abs-link")))

        # Memory & files.
        mem = read(os.path.join(self.root, "memory", "MEMORY.md"))
        self.assertIn("dated before", mem)
        for gone in ("added after", "no record", "later prose", "extended later"):
            self.assertNotIn(gone, mem)
        self.assertIn("unchanged since before", read(os.path.join(self.root, "memory", "USER.md")))
        self.assertEqual(os.listdir(os.path.join(self.root, "memory", "daily")), ["2026-11-30.md"])
        for dirpath, _, files in os.walk(os.path.join(self.root, "memory")):
            for f in files:
                self.assertLess(os.lstat(os.path.join(dirpath, f)).st_mtime, C.timestamp(), f)
        self.assertEqual(sorted(os.listdir(os.path.join(self.root, "files", "instructions"))), ["AGENTS.md"])

        # Manifest seal & hash propagation.
        entries = json.loads(read(os.path.join(self.root, "manifest.json")))["entries"]
        self.assertNotIn("manifest.json", entries)
        self.assertEqual(entries["repos/proj/before.txt"], {"type": "file", "size": 7, "sha256": sha256_of(b"before\n")})
        for rel in ("index.db", "prepare.json", "repos/proj/.git/HEAD", "memory/MEMORY.md"):
            self.assertIn(rel, entries)
        h = self.report["manifest_sha256"]
        with open(os.path.join(self.root, "manifest.json"), "rb") as f:
            self.assertEqual(h, sha256_of(f.read()))
        for dirpath, _, files in os.walk(self.root):
            for p in [dirpath] + [os.path.join(dirpath, f) for f in files]:
                if not os.path.islink(p):
                    self.assertEqual(os.lstat(p).st_mode & 0o222, 0, p)
        self.assertIn(f"# root manifest sha256 {h}", run("rank", "--root", self.root)[1])
        self.assertIn(f"root manifest sha256: {h}", run("score", "--config", self.cfg, "--root", self.root)[1])
        code, out = run("check-leak", "--config", self.cfg, "--root", self.root, "--snapshot", self.snap)
        self.assertEqual(code, 0, out)
        self.assertIn("no leaks", out)
        self.assertIn(f"manifest sha256 {h}", out)

    def test_check_leak_detects_sql_repo_scan_utc_day_and_manifest_mutations(self):
        # 1. SQL leaks (8 cases).
        sql_cases = {
            "tool_calls at or after": f"INSERT INTO tool_calls(source_id, ts_ms) VALUES (1, {C_MS + 5})",
            "running sessions keep counters": "UPDATE session_stats SET input_tokens = 7 WHERE session_id = 'sess_r'",
            "sessions running at the cutoff keep": "DELETE FROM replay_clamped",
            "file stamp, size": "UPDATE sources SET size = 10 WHERE session_id = 'sess_a'",
            "whole-session turn count": "UPDATE sources SET turn_count = 9 WHERE session_id = 'sess_r'",
            "answer-key token": f"UPDATE chunks SET body = '{TOKEN}' WHERE rowid = (SELECT MIN(rowid) FROM chunks)",
            "tool_strings no kept call uses": "INSERT INTO tool_strings VALUES (99, 'bash:later')",
            "or with no date": "UPDATE chunks SET date = '' WHERE rowid = (SELECT MIN(rowid) FROM chunks)",
        }
        for want, sql in sql_cases.items():
            with self.subTest(sql=want):
                root = self.copy_root()
                exec_sql(os.path.join(root, "index.db"), sql)
                code, out = run("check-leak", "--config", self.cfg, "--root", root, "--snapshot", self.snap)
                self.assertEqual(code, 1, out)
                self.assertIn(want, out)

        # 2. Extra branch, later commit, denied folder.
        root = self.copy_root()
        cut = os.path.join(root, "repos", "proj")
        git(cut, "branch", "other")
        git(cut, "commit", "-q", "--allow-empty", "-m", "late", date=C + dt.timedelta(hours=1))
        os.makedirs(os.path.join(root, "files", "x", "plans"))
        code, out = run("check-leak", "--config", self.cfg, "--root", root)
        self.assertEqual(code, 1, out)
        for want in ("refs other than the cut branch", "1 commits from after the cutoff", "denied folder"):
            self.assertIn(want, out)

        # 3. Scan checks (11 cases).
        def sql_mut(stmt):
            return lambda r: exec_sql(os.path.join(r, "index.db"), stmt, script=True)

        def gitfile(r):
            shutil.rmtree(os.path.join(r, "repos", "proj", ".git"))
            write(os.path.join(r, "repos", "proj", ".git"), "gitdir: /elsewhere\n")

        scan_cases = {
            ".git/objects/info/alternates exists": lambda r: write(os.path.join(r, "repos", "proj", ".git", "objects", "info", "alternates"), os.path.join(self.tmp, "src-repo", ".git", "objects") + "\n"),
            "a reflog logs/HEAD": lambda r: write(os.path.join(r, "repos", "proj", ".git", "logs", "HEAD"), "0 1 t <t> 1 +0000\tcommit: later\n"),
            "1 files not in the cut commit": lambda r: write(os.path.join(r, "repos", "proj", "later.txt"), "later"),
            "a symlink out of the root": lambda r: os.symlink("/etc", os.path.join(r, "repos", "proj", "link")),
            "a table check-leak does not know: later": sql_mut("CREATE TABLE later(x); INSERT INTO later VALUES (1);"),
            "meta last_seen_s holds a time": sql_mut(f"INSERT INTO meta VALUES ('last_seen_s', '{C_MS // 1000 + 60}');"),
            "meta last_iso holds a time": sql_mut("INSERT INTO meta VALUES ('last_iso', '2026-12-09T10:00:00Z');"),
            "meta last_float holds a time": sql_mut(f"INSERT INTO meta VALUES ('last_float', '{C_MS // 1000 + 60}.5');"),
            "meta last_ns holds a time": sql_mut(f"INSERT INTO meta VALUES ('last_ns', '{(C_MS + 60_000) * 1_000_000}');"),
            "memory/USER.md changed after the cutoff": lambda r: os.utime(os.path.join(r, "memory", "USER.md")),
            "not a self-contained repository": gitfile,
        }
        for want, fn in scan_cases.items():
            with self.subTest(scan=want):
                r = self.copy_root()
                fn(r)
                code, out = run("check-leak", "--config", self.cfg, "--root", r)
                self.assertEqual(code, 1, out)
                self.assertIn(want, out)

        # 4. Manifest integrity (3 locations x 5 mutation kinds + missing manifest).
        elsewhere = tempfile.mkdtemp(prefix="elsewhere-", dir=self.tmp)
        for where, rel in (("top", "prepare.json"), ("work tree", "repos/proj/before.txt"), (".git", "repos/proj/.git/description")):
            for kind in ("add", "add a folder", "modify", "delete", "file to symlink"):
                with self.subTest(manifest=f"{kind} in {where}"):
                    r = self.copy_root()
                    p, d = os.path.join(r, rel), os.path.dirname(rel)
                    if kind == "add":
                        write(os.path.join(r, d, "later.md"), "")
                        want = f"integrity: {os.path.join(d, 'later.md')} was added"
                    elif kind == "add a folder":
                        write(os.path.join(r, d, "extra", "x.md"), "")
                        want = f"integrity: {os.path.join(d, 'extra', 'x.md')} was added"
                    elif kind == "modify":
                        with open(p, "a") as f:
                            f.write("x")
                        want = f"integrity: {rel} changed (file -> file)"
                    elif kind == "delete":
                        os.remove(p)
                        want = f"integrity: {rel} is gone"
                    else:
                        copy = os.path.join(elsewhere, str(len(os.listdir(elsewhere))))
                        shutil.copyfile(p, copy)
                        os.remove(p)
                        os.symlink(copy, p)
                        want = f"integrity: {rel} changed (file -> link)"
                    code, out = run("check-leak", "--config", self.cfg, "--root", r)
                    self.assertEqual(code, 1, out)
                    self.assertIn(want, out)

        r = self.copy_root()
        os.remove(os.path.join(r, "manifest.json"))
        code, out = run("check-leak", "--config", self.cfg, "--root", r)
        self.assertEqual(code, 1, out)
        self.assertIn("integrity: no manifest.json", out)

        # 5. Chunks cut by cutoff's UTC day (+09:00).
        c9 = dt.datetime(2026, 12, 1, tzinfo=dt.timezone(dt.timedelta(hours=9)))
        snap9 = os.path.join(self.tmp, "snap9.db")
        shutil.copyfile(self.snap, snap9)
        exec_sql(snap9, "INSERT INTO chunks(chunk_id, source_path, session_id, kind, harness, account_id, account_label, project_path, role, date, title, start_pos, end_pos, body) "
                        "VALUES ('late9', '/t/a.jsonl', 'sess_a', 'transcript', 'pi', 'acct', 'acct', '/proj', 'user', '2026-11-30', 't', 5, 5, 'evening words')")
        root9 = os.path.join(self.tmp, "root9")
        code, out = run("prepare", "--config", self.cfg, "--snapshot", snap9, "--cutoff", c9.isoformat(), "--out", root9)
        self.assertEqual(code, 0, out)
        db9 = os.path.join(root9, "index.db")
        self.assertEqual(self.q("SELECT COUNT(*) FROM chunks WHERE date >= '2026-11-30'", db=db9)[0][0], 0)
        writable(root9)
        exec_sql(db9, "INSERT INTO chunks SELECT * FROM (SELECT 999, 'x9', source_path, session_id, kind, harness, account_id, account_label, project_path, "
                      "canonical_project, role, '2026-11-30', title, 0, 0, 'x' FROM chunks LIMIT 1)")
        code, out = run("check-leak", "--config", self.cfg, "--root", root9)
        self.assertEqual(code, 1, out)
        self.assertIn("chunks from the cutoff day", out)

    def test_evidence_sql_grep_session_and_git_boundaries(self):
        # SQL, grep, session.
        code, out = run("evidence", "--root", self.root, "sql", "SELECT COUNT(*) AS n FROM sources")
        self.assertEqual((code, out.split()), (0, ["n", "5"]))
        for sql in ("DELETE FROM sources", f"ATTACH DATABASE '{self.snap}' AS s", "SELECT nope FROM sources"):
            code, out = run("evidence", "--root", self.root, "sql", sql)
            self.assertEqual(code, 2, out)
            self.assertNotIn("ResourceWarning", out)
        self.assertIn("outside the replay root", run("evidence", "--root", self.root, "grep", "x", "--path", "../")[1])
        r = self.copy_root()
        os.symlink(self.tmp, os.path.join(r, "files", "escape"))
        self.assertEqual(run("evidence", "--root", r, "grep", "no record")[1], "")
        self.assertTrue(run("evidence", "--root", r, "grep", "dated before")[1].startswith("memory/MEMORY.md:1:- [kind:fact] dated before"))
        self.assertIn("early words of sess_r", run("evidence", "--root", self.root, "session", "sess_r")[1])

        # Git verbs read committed objects only.
        before = self.shas["before"]
        code, out = run("evidence", "--root", self.root, "git", "log", "proj")
        self.assertEqual((code, re.findall(r"^    (\w+)$", out, re.M)), (0, ["before", "old"]))
        self.assertEqual(re.findall(r"^    (\w+)$", run("evidence", "--root", self.root, "git", "log", "proj", "old.txt", "--grep=ol", "-n", "5")[1], re.M), ["old"])
        self.assertIn("+before", run("evidence", "--root", self.root, "git", "show", "proj", before[:10])[1])
        self.assertEqual(run("evidence", "--root", self.root, "git", "cat", "proj", before, "before.txt"), (0, "before\n"))
        self.assertIn(" old", run("evidence", "--root", self.root, "git", "blame", "proj", "old.txt", "--lines", "1,1")[1])

        cut_root = self.copy_root()
        write(os.path.join(cut_root, "repos", "proj", "before.txt"), "CHANGED IN THE WORK TREE\n")
        self.assertNotIn("CHANGED", run("evidence", "--root", cut_root, "git", "blame", "proj", "before.txt")[1])
        for args in (("cat", "proj", before, "nope.txt"), ("show", "proj", self.shas["after"]), ("show", "proj", "HEAD")):
            self.assertEqual(run("evidence", "--root", self.root, "git", *args)[0], 2, args)

        # Inherited GIT_DIR, outer repo above root, and gitfile escape all refused/ignored.
        with mock.patch.dict(os.environ, {"GIT_DIR": os.path.join(self.tmp, "src-repo", ".git")}):
            code, out = run("evidence", "--root", self.root, "git", "log", "proj")
        self.assertEqual((code, re.findall(r"^    (\w+)$", out, re.M)), (0, ["before", "old"]))

        outer = tempfile.mkdtemp(prefix="outer-", dir=self.tmp)
        git(outer, "init", "-q")
        git(outer, "commit", "-q", "--allow-empty", "-m", "outer commit")
        nested = os.path.join(outer, "root")
        shutil.copytree(self.root, nested, symlinks=True)
        writable(nested)
        os.makedirs(os.path.join(nested, "repos", "bare"))
        code, out = run("evidence", "--root", nested, "git", "log", "bare")
        self.assertEqual(code, 2, out)
        self.assertNotIn("outer commit", out)
        shutil.rmtree(os.path.join(nested, "repos", "proj", ".git"))
        write(os.path.join(nested, "repos", "proj", ".git"), f"gitdir: {os.path.join(self.tmp, 'src-repo', '.git')}\n")
        code, out = run("evidence", "--root", nested, "git", "log", "proj")
        self.assertEqual(code, 2, out)
        self.assertNotIn("after", out)

    def test_evidence_git_builds_every_argument_and_blocks_escapes(self):
        # 1. Fake-git argv & stdin structural invariant verifier.
        fake = tempfile.mkdtemp(prefix="fake-git-", dir=self.tmp)
        log = os.path.join(fake, "argv.log")
        write(os.path.join(fake, "git"), FAKE_GIT.format(log=shlex.quote(log), sha="a" * 40))
        os.chmod(os.path.join(fake, "git"), 0o755)
        with mock.patch.dict(os.environ, {"PATH": fake + os.pathsep + os.environ["PATH"]}):
            for verb, args, kw in hostile_calls("proj", "a" * 40, HOSTILE + exploits("/x/outside.txt", "/x/victim.txt")):
                code, out = call_verb(self.root, verb, args, kw)
                self.assertIn(code, (0, 2), (verb, args, kw, out))

        recs, argv, stdin = [], [], ""
        with open(log, "rb") as f:
            fields = f.read().split(b"\0")
        self.assertEqual(fields[-2:], [b"E", b""])
        for field in fields[:-1]:
            kind, val = field[:1], field[1:].decode("utf-8", "surrogateescape")
            if kind == b"A":
                argv.append(val)
            elif kind == b"S":
                stdin = val
            else:
                self.assertEqual(field, b"E")
                recs.append({"argv": argv, "stdin": stdin})
                argv, stdin = [], ""
        self.assertGreater(len(recs), 100)
        literals = {"--no-pager", "-c", "core.fsmonitor=false", "core.bare=true", "rev-parse", "--verify", "--end-of-options",
                    "log", "show", "blame", "cat-file", "--batch", "--format=medium", "--stat", "-p", "--no-ext-diff",
                    "--no-textconv", "--no-color", "refs/heads/replay^{commit}"}
        attached = ("--grep=", "--since=", "--max-count=", "-S", "-L")
        gitdir = "--git-dir=" + os.path.join(self.root, "repos", "proj", ".git")
        for r in recs:
            av = r["argv"]
            head = av[:av.index("--")] if "--" in av else av
            self.assertLessEqual(len(av) - len(head), 2, av)
            for k, x in enumerate(head):
                ok = (x in literals or x == gitdir or re.fullmatch(r"[0-9a-f]{40}", x) or re.fullmatch(r"[0-9a-f]{7,40}\^\{commit\}", x)
                      or any(x.startswith(p) and (p.endswith("=") or len(x) > len(p)) for p in attached))
                self.assertTrue(ok, f"{x!r} in {av}")
                if x == "--end-of-options":
                    self.assertRegex(head[k + 1], r"^([0-9a-f]{40}|[0-9a-f]{7,40}\^\{commit\}|refs/heads/replay\^\{commit\})$")
                if x == "-c":
                    self.assertIn(head[k + 1], ("core.fsmonitor=false", "core.bare=true"))
            self.assertIn(gitdir, head)
            if "--batch" in av:
                self.assertRegex(r["stdin"], r"\A[0-9a-f]{40}:[^\n/][^\n]*\n\Z")

        # 2. Real git reads nothing outside and writes nothing.
        victim = os.path.join(self.tmp, "victim.txt")
        write(victim, "PRECIOUS\n")
        o = self.outside
        extra = [o, victim, f"--output={victim}", f"--no-index {o}", f"--contents={o}", "../../outside.txt", f"-U --output={victim}"]
        outs = []
        for verb, args, kw in hostile_calls("proj", self.shas["before"], HOSTILE + extra + exploits(o, victim)):
            code, out = call_verb(self.root, verb, args, kw)
            self.assertIn(code, (0, 2), (verb, args, kw, out))
            outs.append(out)
        for e in exploits(o, victim):
            for av in (["git", e], ["git", *e.split()]):
                code, out = run("evidence", "--root", self.root, *av)
                self.assertEqual(code, 2, (av, out))
                outs.append(out)
        self.assertNotIn("OUTSIDE_SECRET", "\n".join(outs))
        self.assertEqual(read(victim), "PRECIOUS\n")
        self.assertEqual(run("check-leak", "--config", self.cfg, "--root", self.root)[0], 0)

    def test_rank_compare_normal_work_score_sheet_placebo_and_dedup(self):
        with contextlib.closing(rp.open_ro(os.path.join(self.root, "index.db"))) as db:
            cands = rp.rank(db, C, 0)
            keys = [(x["class"], x["key"]) for x in cands]
            self.assertEqual([k for c, k in keys if c == "err"], ["bash:python_import_error", "bash:python3:exit_1"])
            self.assertIn(("poll", "bash:sleep"), keys)
            slow, = [x for x in cands if x["class"] == "slow"]
            self.assertEqual((slow["key"], slow["baseline_p50_s"], slow["p50_s"]), ("bash:buildslot.sh > build.sh test", 10.0, 40.0))
            for gone in ("bash:grep:exit_1", "bash:finished <n> tests in <n>ms. <n> test failed",
                         "bash:the user doesn't want to proceed with this tool use", "read:enoent"):
                self.assertNotIn(gone, [k for _, k in keys])
            imp = next(x for x in cands if x["key"] == "bash:python_import_error")
            self.assertEqual((imp["count"], imp["root_sessions"], imp["days"], imp["sessions"][:2]), (9, 3, 5, ["sess_a", "sess_b"]))
            self.assertEqual((imp["waste_s"], imp["score"]), (90.0, round(90 * 5 / 14 * 1.25, 1)))
            self.assertEqual([x["rank"] for x in cands], list(range(1, len(cands) + 1)))
            self.assertEqual(cands, rp.rank(db, C, 0))

            # Compare parity + every difference kind.
            lo = C_MS - rp.WINDOW_DAYS * DAY
            for x in cands:
                x["rate_per_1k"] = None if x["class"] == "slow" else rp.rate(db, x, lo, C_MS, rp.hit_tools(db, x, lo, C_MS))
                x["last"] = dt.datetime.fromisoformat(x["last"]).astimezone(C.tzinfo).isoformat()
            prod = os.path.join(self.tmp, "product.json")
            compare = lambda cs: (write(prod, json.dumps({"cutoff": C.isoformat(), "candidates": cs})),
                                  run("compare", "--root", self.root, "--candidates", prod, "--top", "0"))[1]
            code, out = compare(cands)
            self.assertEqual((code, out.strip()), (0, f"compare: {len(cands)} candidates equal"))
            self.assertTrue(any(x["rate_per_1k"] for x in cands))
            bad = json.loads(json.dumps(cands))
            bad[0]["score"] += 0.1
            bad[1]["sessions"] = bad[1]["sessions"][::-1]
            bad[2]["rate_per_1k"] = 1.0
            bad[3]["last"] = "2026-11-01T00:00:00+00:00"
            code, out = compare(bad)
            self.assertEqual(code, 1, out)
            for want in ("#1 score", "#2 sessions", "#3 rate_per_1k", "#4 last", "compare: 4 differences"):
                self.assertIn(want, out)
            code, out = compare(cands[:-1])
            self.assertEqual(code, 1, out)
            self.assertIn(f"length: replay {len(cands)}, candidates {len(cands) - 1}", out)

        # Normal work list.
        self.assertEqual(len(rp.NORMAL_WORK), 3)
        self.assertEqual((rp.normal_work("bash:python3:exit_1"), rp.normal_work("bash:grep:exit_2")), ("", ""))
        self.assertNotEqual(rp.normal_work("bash:cat x > rg:exit_1"), "")

        # Secret-redacted sentinel exclusion (err, poll, slow + slow_baselines).
        sec_root = self.copy_root()
        sec_db_path = os.path.join(sec_root, "index.db")
        with contextlib.closing(sqlite3.connect(sec_db_path)) as sdb:
            sdb.execute("DELETE FROM tool_calls")
            sdb.execute("INSERT INTO tool_strings(id, val) VALUES (99, '<secret_redacted>'), (100, 'bash:real_control_err')")
            srows = []
            # 1. err (breakage-shaped: 3 roots in last 24h) + normal control error
            for sid in (1, 2, 3):
                srows.append((sid, C_MS - 3_600_000 + sid * 1000, 12, 1, 99, 1, 99, -1, 0, 0))
                srows.append((sid, C_MS - 1_800_000 + sid * 1000, 12, 1, 1, 1, 100, -1, 0, 0))
            # 2. poll on <secret_redacted>
            for d in (1, 2, 3):
                srows.append((1, C_MS - d * DAY, 12, 1, 99, 0, 0, 30_000, 1, 1))
                srows.append((2, C_MS - d * DAY, 12, 1, 99, 0, 0, 30_000, 1, 1))
            # 3. slow on <secret_redacted> (non-polling, 1s baseline -> 40s current)
            for k in range(6):
                srows.append((1 + k % 3, C_MS - (16 + k * 3) * DAY, 12, 1, 99, 0, 0, 1_000, 1, 0))
            for k in range(6):
                srows.append((1 + k % 3, C_MS - (1 + k % 3) * DAY - k * 1000, 12, 1, 99, 0, 0, 40_000, 1, 0))
            sdb.executemany("""INSERT INTO tool_calls(source_id, ts_ms, model_id, tool_id, op_id,
                is_error, err_sig_id, duration_ms, dur_reliable, is_polling) VALUES (?,?,?,?,?,?,?,?,?,?)""", srows)
            sdb.commit()
        with contextlib.closing(rp.open_ro(sec_db_path)) as sdb:
            baselines = {}
            sec_cands = rp.rank(sdb, C, 0, slow_baselines=baselines)
            self.assertEqual([(x["class"], x["key"]) for x in sec_cands], [("err", "bash:real_control_err")])
            self.assertNotIn("<secret_redacted>", baselines)

        # Score & held-out sheet.
        code, out = run("score", "--config", self.cfg, "--root", self.root)
        self.assertEqual(code, 0, out)
        self.assertRegex(out, r"item 1: rank \d  \(top 5\)  imports")
        self.assertIn("[weak match: made up]", out)
        self.assertIn("score: 2 of 2 items in the top 5", out)
        sheet = os.path.join(self.tmp, "sheet.md")
        self.assertEqual(run("sheet", "--config", self.cfg, "--root", self.root, "--out", sheet)[0], 0)
        text = read(sheet)
        self.assertNotIn("python_import_error", text)
        self.assertNotIn("bash:sleep", text)
        self.assertEqual(os.stat(sheet).st_mode & 0o777, 0o600)
        self.assertEqual(run("sheet", "--config", self.cfg, "--root", self.root, "--out", sheet)[0], 2)
        rows = [ln for ln in text.splitlines() if re.match(r"\| \d+ \|", ln)]
        write(sheet, text.replace(rows[0], rows[0].replace("|  |  |", "| real-and-worth-fixing |  |"))
              .replace(rows[1], rows[1].replace("|  |  |", "| not-a-problem | noise |")))
        self.assertIn("held-out precision: 1 of 2 labelled real-and-worth-fixing",
                      run("score", "--config", self.cfg, "--root", self.root, "--sheet", sheet)[1])

        # Placebo invariants: shared denominator, >=3 calls, slow population, windows & treated exclusion.
        with contextlib.closing(fixture_db()) as db:
            prows = [(1, C_MS + w * (i + 1) * 1000, 1, 3 if i < 10 else 0) for w in (-1, 1) for i in range(100)]
            prows += [(1, C_MS + (i + 1) * 1000, 2, 3 if i == 0 else 0) for i in range(900)]
            db.executemany("INSERT INTO tool_calls(source_id, ts_ms, tool_id, err_sig_id, is_error) VALUES (?, ?, ?, ?, ?)",
                           [(s, t, tool, e, int(e != 0)) for s, t, tool, e in prows])
            self.assertEqual(rp.placebo_ratio(db, {"class": "err", "key": "bash:python_import_error"}, C_MS, 14, 14), 1.0)

        with contextlib.closing(fixture_db()) as db:
            cand = {"class": "err", "key": "bash:python_import_error"}
            for k, err in enumerate((3, 0, 0)):
                if k == 2:
                    self.assertIsNone(rp.rate(db, cand, C_MS - DAY, C_MS, [1]))
                db.execute("INSERT INTO tool_calls(source_id, ts_ms, tool_id, err_sig_id, is_error) VALUES (1, ?, 1, ?, ?)", (C_MS - 1000 * (k + 1), err, int(err != 0)))
            self.assertAlmostEqual(rp.rate(db, cand, C_MS - DAY, C_MS, [1]), 1000 / 3)
            self.assertIsNone(rp.placebo_ratio(db, cand, C_MS, 1, 1))

        with contextlib.closing(fixture_db()) as db:
            srows = ([(1, 1, 9, 10_000, 0, 1, h) for h in (1, 2, 3)] + [(1, 1, 9, 100_000, 1, 0, 0)] * 3
                     + [(1, 13, 9, 100_000, 0, 0, 0)] * 3 + [(2, 1, 9, 100_000, 0, 1, h) for h in (1, 2, 3)])
            db.executemany("INSERT INTO tool_calls(source_id, ts_ms, tool_id, op_id, duration_ms, dur_reliable, is_polling, is_bridge_id, call_id_hash) "
                           "VALUES (?, ?, ?, ?, ?, 1, ?, ?, ?)", [(s, C_MS - DAY, tool, op, d, pol, br, h) for s, tool, op, d, pol, br, h in srows])
            self.assertEqual(rp.rate(db, {"class": "slow", "key": STRINGS[9]}, C_MS - 2 * DAY, C_MS), 10_000.0)

        with contextlib.closing(sqlite3.connect(self.snap)) as db:
            res = rp.placebo(db, C.tzinfo, "err", 3, 2, 5, [])
            self.assertEqual((res["pre_days"], res["post_days"]), (3, 2))
            self.assertLessEqual(res["distinct_candidates"], res["samples"])
            self.assertIsNone(rp.placebo(db, C.tzinfo, "slow", 60, 60, 5, [])["p50"])
            self.assertTrue(res["samples"] > 0 and res["p20"] <= res["p50"] <= res["p80"])
            treated = json.loads(read(self.cfg))["answer_key"]["items"]
            self.assertLess(rp.placebo(db, C.tzinfo, "err", 3, 2, 5, treated)["samples"], res["samples"])

        # Dedup predicate matches core Odin SQL.
        src = read(os.path.join(REPO, "src", "core", "tool_calls.odin"))
        m = re.search(r"TOOL_CALLS_DEDUP_PREDICATE_SQL :: `([^`]*)`", src)
        self.assertEqual(" ".join(m.group(1).split()), " ".join(rp.DEDUP_PREDICATE_SQL.split()))


class TriageTest(unittest.TestCase):
    ALLOWED_FIELDS = set("category subject observations episodes distinct_roots distinct_days counterexamples "
                         "reliable_duration_ms missing_timing fact_counts evidence_status avoidability".split())
    FACT_KEYS = set("batch_write_read repeated_foreground_poll policy_denial runtime_failure validation_refusal unknown".split())

    def setUp(self):
        self._stack = contextlib.ExitStack()
        self.addCleanup(self._stack.close)
        self.root = self._stack.enter_context(tempfile.TemporaryDirectory(prefix="triage-CANARY-"))
        self.snap, self.db, self.blind, self.key, self.a, self.b = (
            os.path.join(self.root, n) for n in ("old.db", "index.db", "blind", "key", "a", "b"))
        make_snapshot(self.snap)
        rp.cut_index(self.snap, self.db, C)
        exec_sql(self.db, f"""
            ALTER TABLE tool_calls ADD COLUMN fact_ver INTEGER DEFAULT 1;
            ALTER TABLE tool_calls ADD COLUMN fact_bits INTEGER DEFAULT 2057;
            UPDATE sources SET tool_calls_ver = {rp.TOOL_CALLS_SCHEMA_VER};
            UPDATE tool_calls SET fact_bits = 2097, dur_reliable = 1, duration_ms = 100 WHERE err_sig_id = 3;
            UPDATE tool_strings SET val = 'bash:/CANARY/private text' WHERE id = 11;
        """, script=True)
        self.source = ("--db", self.db, "--cutoff", C.isoformat())
        self.outputs = ("--out-blind", self.blind, "--out-key", self.key)
        self.score = ("triage-score", "--blind", self.blind, "--key", self.key, "--reviewer-a", self.a, "--reviewer-b", self.b)

    def export(self, *args):
        self.assertEqual(run("triage-export", *(args or self.source), *self.outputs), (0, ""))
        return json.loads(read(self.key))

    def _write_verdicts(self, path: str, row_ids, real="yes", worth="yes", reverse=False):
        items = [dict(row_id=k, real=real, worth_fixing=worth) for k in row_ids]
        rp.write_private(path, json.dumps(items[::-1] if reverse else items))

    def _check_triage_invariants(self, data: str, private: str, key: dict) -> list[dict]:
        self.assertEqual(os.stat(self.key).st_mode & 0o777, 0o600)
        self.assertEqual(key["blind_sha256"], sha256_of(data.encode()))
        self.assertNotRegex(data + private, r"CANARY|sess_|/|early words|tool output|bash:|private text|index.db")
        self.assertNotRegex(data, r"arm|incumbent|challenger|rank|score|threshold|waste|session|path|raw|text|digest|sha256")
        rows = json.loads(data)
        for i, row in enumerate(rows, 1):
            row_id = row["row_id"]
            self.assertEqual(row_id, f"row_{i:02d}")
            body = {k: v for k, v in row.items() if k != "row_id"}
            self.assertEqual(body.keys(), self.ALLOWED_FIELDS)
            self.assertIn(body["category"], ("failure", "polling", "slow_operation"))
            self.assertIn(body["subject"], rp.ERROR_FAMILIES | set(rp.BLIND_OPS.values()) | {"mixed", "other"})
            self.assertEqual(body["fact_counts"].keys(), self.FACT_KEYS)
            self.assertEqual(sum(body["fact_counts"].values()), body["observations"])
            entry = dict(key["rows"][row_id])
            self.assertEqual(entry["blind_row"], body)
            source = entry["source_packet"]
            self.assertEqual(entry["arm"], "challenger" if source["mechanism"] == "runtime_failure" else "incumbent")
            self.assertEqual(body["counterexamples"], source["counterexamples"])
            digest = entry.pop("packet_sha256")
            self.assertEqual(digest, sha256_of(json.dumps(entry, sort_keys=True, separators=(",", ":")).encode()))
        return rows

    def shared_polls(self, poll_bits=2057 | (1 << 6) | (6 << 8) | (3 << 14), dur=25, drop_last=False):
        extra = "DELETE FROM tool_calls WHERE id = (SELECT max(id) FROM tool_calls);" if drop_last else ""
        exec_sql(self.db, f"DELETE FROM tool_calls WHERE NOT is_polling; {extra} "
                          f"UPDATE tool_calls SET fact_bits = {poll_bits}, dur_reliable = 1, duration_ms = {dur};", script=True)

    def test_export_invariants_shuffling_and_timezone(self):
        before = rp.file_sha256(self.db)
        key = self.export(*self.source, "--seed", "1")
        data, private = read(self.blind), read(self.key)
        self.export("--root", self.root, "--seed", "1")
        self.assertEqual((read(self.blind), read(self.key)), (data, private))
        self.assertEqual((key["cutoff"], key["tz_hours"]), (C.isoformat(), -5))
        self.assertEqual(key["arms"]["incumbent"]["funnel"]["passing_groups"], 4)
        self.assertFalse(key["arms"]["challenger"]["missing_fact_schema"])

        rows = self._check_triage_invariants(data, private, key)
        self.assertEqual(len(rows), 5)
        stripped = [{k: v for k, v in r.items() if k != "row_id"} for r in rows]
        failures = [r for r in stripped if r["subject"] == "python_import_error"]
        self.assertEqual(len(failures), 2)
        for row in failures:
            self.assertEqual((row["observations"], row["episodes"], row["fact_counts"]["runtime_failure"], row["reliable_duration_ms"]), (9, 9, 9, 900))
        slow, = [r for r in stripped if r["category"] == "slow_operation"]
        self.assertEqual((slow["observations"], slow["reliable_duration_ms"]), (6, 240_000))

        self.export(*self.source, "--seed", "2")
        shuffled = [{k: v for k, v in r.items() if k != "row_id"} for r in json.loads(read(self.blind))]
        self.assertNotEqual(shuffled, stripped)
        self.assertCountEqual(shuffled, stripped)
        self.assertEqual(self.export(*self.source, "--tz-hours", "0")["cutoff"], C.astimezone(dt.timezone.utc).isoformat())
        self.assertEqual(before, rp.file_sha256(self.db))

    def test_shared_support_partial_timing_tied_order_and_controls_isolation(self):
        # 1. Identical support -> identical blind rows across arms + tied ordering invariance.
        self.shared_polls()
        key = self.export()
        self.assertCountEqual([e["arm"] for e in key["rows"].values()], ["incumbent", "challenger"])
        a, b = json.loads(read(self.blind))
        self.assertNotEqual(a.pop("row_id"), b.pop("row_id"))
        self.assertEqual(a, b)
        self.assertEqual((a["category"], a["subject"], a["episodes"], a["reliable_duration_ms"], a["fact_counts"]["repeated_foreground_poll"]), ("polling", "sleep", 4, 100, 4))

        challenger = rp.challenger
        orders = set()
        for seed in range(8):
            args = (*self.source, "--seed", str(seed))
            k = self.export(*args)
            r1, r2 = k["rows"].values()
            self.assertEqual(r1["blind_row"], r2["blind_row"])
            orders.add((r1["arm"], r2["arm"]))
            with mock.patch.object(rp, "challenger", side_effect=lambda db, cutoff, *, triage: (res := challenger(db, cutoff, triage=triage), triage.reverse())[0]):
                self.assertEqual(self.export(*args), k)
        self.assertEqual(len(orders), 2)
        with mock.patch("secrets.randbits", return_value=7) as entropy:
            self.assertEqual(self.export(), self.export(*self.source, "--seed", "7"))
            entropy.assert_called_once_with(64)

        # 2. Partial_Timing overrides legacy dur_reliable.
        self.shared_polls(poll_bits=9 | (1 << 6) | (6 << 8) | (2 << 11) | (3 << 14), dur=500, drop_last=True)
        arms = {e["arm"]: e for e in self.export()["rows"].values()}
        for pkt in (arms["challenger"]["source_packet"], arms["challenger"]["blind_row"], arms["incumbent"]["blind_row"]):
            self.assertEqual((pkt["reliable_duration_ms"], pkt["missing_timing"]), (0, 3))
        self.assertEqual(arms["challenger"]["blind_row"], arms["incumbent"]["blind_row"])

        # 3. Controls & unlisted op aliases do not contaminate durations or facts.
        exec_sql(self.db, f"""DELETE FROM tool_calls;
            INSERT INTO tool_calls(source_id,ts_ms,tool_id,op_id,is_polling,dur_reliable,duration_ms,fact_bits) VALUES
            (1,{C_MS - DAY},1,1,1,1,100,2097), (2,{C_MS - DAY},1,1,1,1,100,2097),
            (1,{C_MS - DAY},1,9,1,1,200,2057), (2,{C_MS - DAY},1,9,1,1,200,2057),
            (1,{C_MS - DAY},1,1,0,1,300,2057), (1,{C_MS},1,1,1,1,400,2097);""", script=True)
        self.export()
        rows = json.loads(read(self.blind))
        self.assertEqual(len(rows), 2)
        self.assertCountEqual([(r["counterexamples"], r["subject"], r["reliable_duration_ms"], r["fact_counts"]["runtime_failure"]) for r in rows],
                              [(1, "other", 200, 2), (0, "other", 400, 0)])

    def test_cutoff_timezone_and_export_refusals(self):
        # 1. Timezone day boundary (23:59 & 00:01 UTC vs UTC-5).
        utc = C.astimezone(dt.timezone.utc)
        midnight = C_MS - 5 * 3_600_000 - DAY
        with contextlib.closing(sqlite3.connect(self.db)) as db:
            db.executescript(f"""DELETE FROM tool_calls;
                INSERT INTO tool_calls(source_id, ts_ms, tool_id, op_id, is_error, err_sig_id, fact_bits) VALUES
                (1,{midnight - 60000},1,1,1,3,2097), (1,{midnight + 60000},1,1,1,3,2097), (2,{midnight + 60000},1,1,1,3,2097);""")
            with db:
                db.execute("UPDATE replay_meta SET value = ? WHERE key = 'cutoff'", (utc.isoformat(),))
            expected = rp.challenger(db, utc)["blind_packets"]
        source = ("--db", self.db, "--cutoff", utc.isoformat())
        code, out = run("rank", *source, "--json")
        self.assertEqual(code, 0, out)
        candidate, = json.loads(out)["candidates"]
        self.assertEqual((candidate["days"], len(expected)), (2, 1))
        for args in (source, ("--root", self.root)):
            key = self.export(*args)
            self.assertEqual((key["tz_hours"], key["cutoff"]), (0, utc.isoformat()))
            by_arm = {e["arm"]: e for e in key["rows"].values()}
            self.assertEqual(by_arm["challenger"]["source_packet"], expected[0])
            self.assertEqual((by_arm["incumbent"]["blind_row"]["distinct_days"], by_arm["incumbent"]["blind_row"]["episodes"]), (candidate["days"], 3))
        key = self.export(*source, "--tz-hours", "-5")
        only, = key["rows"].values()
        self.assertEqual((key["tz_hours"], key["cutoff"], only["arm"], only["blind_row"]["distinct_days"], only["blind_row"]["episodes"]),
                         (-5, C.isoformat(), "incumbent", 1, 2))

        # 2. Export refusals (CLI args, discovery tampering, blind_row extra field, colliding targets).
        for p in (self.blind, self.key):
            if os.path.exists(p):
                os.remove(p)
        for args in (("--db", self.db), (*self.source, "--root", self.root)):
            self.assertEqual(run("triage-export", *args, *self.outputs)[0], 2)
        discovery = rp.discovery
        for bad in (dict(rank=1), dict(arm="incumbent"), dict(key="/CANARY"), dict(missing_timing="sess_a")):
            with mock.patch.object(rp, "discovery", side_effect=lambda db, cutoff, *, triage, b=bad: (res := discovery(db, cutoff, triage=triage), triage[0][1].update(b))[0]):
                code, err = run("triage-export", *self.source, *self.outputs)
                self.assertEqual(code, 2)
                self.assertIn("unexpected blind packet", err)
        project = rp.blind_row
        with mock.patch.object(rp, "blind_row", side_effect=lambda p, **kw: dict(project(p, **kw), mechanism="polling")):
            code, err = run("triage-export", *self.source, *self.outputs)
            self.assertEqual(code, 2)
            self.assertIn("unexpected blind packet fields", err)
        self.assertFalse(os.path.exists(self.blind))
        rp.write_private(self.blind, "unchanged")
        os.link(self.blind, self.key)
        for target in (self.key, self.blind, self.db):
            self.assertEqual(run("triage-export", *self.source, "--out-blind", self.blind, "--out-key", target)[0], 2)
            self.assertEqual(read(self.blind), "unchanged")

    def test_score_all_verdict_pairs_refusals_aliases_and_coverage(self):
        # 1. All 7x7 valid verdict pairs with reversed reviewer-b ordering.
        rows = self.export()["rows"]
        labels = ("yes", "no", "uncertain")
        valid = [(r, w) for r in labels for w in labels if r == "yes" or w != "yes"]
        for left in valid:
            for right in valid:
                for path, vote in ((self.a, left), (self.b, right)):
                    verdicts = [dict(row_id=rid, real=(vote[0] if e["arm"] == "challenger" else "yes"),
                                     worth_fixing=(vote[1] if e["arm"] == "challenger" else "yes")) for rid, e in rows.items()]
                    rp.write_private(path, json.dumps(verdicts if path == self.a else verdicts[::-1]))
                code, out = run(*self.score, "--json")
                self.assertEqual(code, 0, out)
                report = json.loads(out)
                ch = report["arms"]["challenger"]
                category = {("yes", "yes"): "supported_real", ("no", "no"): "both_not_real"}.get((left[0], right[0]), "uncertain")
                self.assertEqual((ch[category], ch["supported_real"] + ch["both_not_real"] + ch["uncertain"]), (1, 1), (left, right))
                self.assertEqual((ch["worth_fixing"], ch["exact_agreement"], ch["real_agreement"], ch["worth_fixing_agreement"], ch["gate_status"]),
                                 (int(left == right == ("yes", "yes")), int(left == right), int(left[0] == right[0]), int(left[1] == right[1]), "assessable"))
                self.assertEqual((report["arms"]["incumbent"]["worth_fixing"], report["overall"]["total"],
                                  report["overall"]["supported_real"], report["overall"]["uncertain"]),
                                 (4, 5, 4 + ch["supported_real"], ch["uncertain"]))

        # 2. Reviewer file alias refusals (same, relpath, symlink, hardlink).
        self._write_verdicts(self.a, rows, real="yes", worth="no")
        for p in (self.b, self.b + "-hard"):
            if os.path.lexists(p):
                os.remove(p)
        os.symlink(self.a, self.b)
        os.link(self.a, self.b + "-hard")
        for alias in (self.a, os.path.relpath(self.a), self.b, self.b + "-hard"):
            with self.subTest(alias=alias):
                code, out = run(*self.score[:-1], alias)
                self.assertEqual(code, 2)
                self.assertIn("different files", out)
        os.remove(self.b)

        # 3. Verdict & key/blind integrity refusals + malformed key rows.
        good = [dict(row_id=k, real="yes", worth_fixing="yes") for k in rows]
        invalid = [good[:-1], good + good[:1], good + [dict(good[0], row_id="extra")]]
        invalid += [[dict(good[0], **chg)] + good[1:] for chg in (dict(real="no"), dict(real="uncertain"), dict(real=True), dict(worth_fixing="maybe"))]
        for path, other in ((self.a, self.b), (self.b, self.a)):
            rp.write_private(other, json.dumps(good))
            for bad in invalid:
                rp.write_private(path, json.dumps(bad))
                self.assertEqual(run(*self.score)[0], 2)
            rp.write_private(path, json.dumps(good).replace("{", '{"row_id":"extra",', 1))
            self.assertEqual(run(*self.score)[0], 2)
        rp.write_private(self.b, json.dumps(good))
        self.assertEqual(run(*self.score)[0], 0)

        private = read(self.key)
        for field in ("source_packet", "blind_row", "packet_sha256", "arm"):
            k = json.loads(private)
            entry = k["rows"]["row_01"]
            if field in ("source_packet", "blind_row"):
                entry[field]["distinct_roots"] += 1
            elif field == "arm":
                entry[field] = "challenger" if entry[field] == "incumbent" else "incumbent"
            else:
                entry[field] = "0" * 64
            rp.write_private(self.key, json.dumps(k))
            self.assertEqual(run(*self.score)[0], 2, field)
        for field in ("source_packet", "blind_row", "entry"):
            k = json.loads(private)
            if field == "entry":
                k["rows"]["row_01"] = []
            else:
                k["rows"]["row_01"][field] = []
            rp.write_private(self.key, json.dumps(k))
            self.assertEqual(run(*self.score)[0], 2, f"malformed {field}")
        rp.write_private(self.key, private)
        rp.write_private(self.blind, read(self.blind) + " ")
        code, err = run(*self.score)
        self.assertEqual(code, 2)
        self.assertIn("SHA-256", err)

        # 4. Insufficient coverage modes (unknown, partial, empty).
        for mode in ("unknown", "partial", "empty"):
            if mode == "unknown":
                k = self.export("--db", self.snap, "--cutoff", C.isoformat())
                self.assertTrue(k["arms"]["challenger"]["missing_fact_schema"])
                for row in json.loads(read(self.blind)):
                    self.assertEqual(row["fact_counts"]["unknown"], row["observations"])
            else:
                exec_sql(self.db, f"UPDATE sources SET tool_calls_ver = {rp.TOOL_CALLS_SCHEMA_VER - 1}" if mode == "partial"
                         else f"UPDATE sources SET tool_calls_ver = {rp.TOOL_CALLS_SCHEMA_VER}; UPDATE tool_calls SET fact_bits = 2057", script=True)
                k = self.export()
            for path in (self.a, self.b):
                self._write_verdicts(path, k["rows"])
            code, out = run(*self.score, "--json")
            self.assertEqual(code, 0, out)
            report = json.loads(out)
            ch = report["arms"]["challenger"]
            self.assertEqual((ch["evidence_status"], ch["total"]), ("observed" if mode == "empty" else mode, int(mode == "partial")))
            for summary in (report["overall"], ch):
                self.assertEqual(summary["gate_status"], "insufficient_evidence")
            self.assertIn("gate_status=insufficient_evidence", run(*self.score)[1])


if __name__ == "__main__":
    unittest.main()
