#!/usr/bin/env python3
"""Tests for scripts/loop-eval/replay.py on made-up data: a small index, a git repository and a
notes folder around a cutoff. Run with python3 -B tests/loop_eval_test.py -q."""
from __future__ import annotations

import contextlib
import datetime as dt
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

STRINGS = {1: "bash", 2: "read", 3: "bash:python_import_error", 4: "bash:grep:exit_1",
           5: "bash:finished <n> tests in <n>ms. <n> test failed", 6: "bash:the user doesn't want to proceed with this tool use",
           7: "bash:" + TOKEN, 8: "bash:sleep", 9: "bash:buildslot.sh > build.sh test", 10: "read:enoent", 11: "bash:python3:exit_1",
           12: "model-x", 13: "ask_user"}


def day(t_ms: int) -> str:
    """A chunk's date as the index writes it: the UTC date of its message."""
    return dt.datetime.fromtimestamp(t_ms / 1000, dt.timezone.utc).strftime("%Y-%m-%d")


def make_snapshot(path: str) -> None:
    db = sqlite3.connect(path)
    db.executescript(SCHEMA)
    db.executemany("INSERT INTO tool_strings VALUES (?, ?)", STRINGS.items())
    db.execute("INSERT INTO meta VALUES ('schema_version', '11'), ('tool_calls_last_prune_s', '1')")
    sessions = [  # path, sid, session, harness, first, last
        ("/t/a.jsonl", 1, "sess_a", "pi", C_MS - 10 * DAY, C_MS - 2 * DAY),
        ("/t/b.jsonl", 2, "sess_b", "pi", C_MS - 9 * DAY, C_MS - 1 * DAY),
        ("/t/c.jsonl", 3, "sess_c", "claude", C_MS - 8 * DAY, C_MS - 3 * DAY),
        ("/t/t.jsonl", 6, "sess_t", "pi", C_MS - 4 * DAY, C_MS - 4 * DAY),  # its file is written again after the cutoff
        ("/t/r.jsonl", 4, "sess_r", "claude", C_MS - DAY, C_MS + 2 * DAY),  # running at the cutoff
        ("/t/f.jsonl", 5, "sess_f", "pi", C_MS + DAY, C_MS + 3 * DAY),  # started after it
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

    def call(sid, t, tool=1, op=1, err=0, polling=0, dur=-1):
        rows.append((sid, t, 12, tool, op, int(err != 0), err, dur, int(dur >= 0), polling))
    for d in (2, 3, 5, 7):  # a real problem in two sessions on four days
        call(1, C_MS - d * DAY, err=3)
        call(2, C_MS - d * DAY + 1000, err=3)
    for i in range(8):  # normal work, many of each
        call(1, C_MS - (i % 4 + 1) * DAY, err=4)
        call(2, C_MS - (i % 4 + 1) * DAY, err=5)
        call(3, C_MS - (i % 4 + 1) * DAY, err=6)
    call(1, C_MS - 4 * DAY, err=11)
    call(2, C_MS - 4 * DAY, err=11)  # python3 exit 1 stays a candidate
    for d in (1, 2):
        call(1, C_MS - d * DAY, op=8, polling=1)
        call(3, C_MS - d * DAY, op=8, polling=1)
    for d in range(16, 40, 4):  # a build's baseline of 10 s, then 40 s in the window
        call(1, C_MS - d * DAY, op=9, dur=10_000)
    for d in (1, 2, 3):
        call(1, C_MS - d * DAY, op=9, dur=40_000)
        call(2, C_MS - d * DAY, op=9, dur=40_000)
    for d in (16, 20, 24, 28, 32, 1, 2, 3):  # a wait tool slowing the same way is not a candidate
        call(1 + d % 2, C_MS - d * DAY, tool=13, op=13, dur=10_000 if d > 10 else 60_000)
    call(3, C_MS - 6 * DAY, tool=2, op=2, err=10)
    call(3, C_MS - 6 * DAY + 1, tool=2, op=2, err=10)  # one session only: not a candidate
    call(4, C_MS - DAY + 1000, err=3)
    call(4, C_MS - DAY + 2000)
    for k in range(3):
        call(4, C_MS + DAY + k, err=7)  # after the cutoff in the running session
    call(5, C_MS + 2 * DAY, err=7)
    db.executemany("INSERT INTO tool_calls(source_id, ts_ms, model_id, tool_id, op_id, is_error, err_sig_id, duration_ms, dur_reliable, is_polling) "
                   "VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)", rows)
    db.commit()
    db.close()


def fixture_db() -> sqlite3.Connection:
    """An in-memory index: the fixture schema and strings, a pi and a Claude session."""
    db = sqlite3.connect(":memory:")
    db.executescript(SCHEMA)
    db.executemany("INSERT INTO tool_strings VALUES (?, ?)", STRINGS.items())
    for sid, h in ((1, "pi"), (2, "claude")):
        db.execute("INSERT INTO sources(path, kind, harness, account_id, account_label, project_path, session_id, title, mtime_ns, size, updated_at, source_id) "
                   "VALUES (?, 'transcript', ?, '', '', '', ?, '', 0, 0, 0, ?)", (f"/t/{sid}", h, f"s{sid}", sid))
    return db


def writable(path: str) -> None:
    """The owner may write path and everything under it again (prepare seals a root read-only)."""
    for dirpath, _, files in os.walk(path):
        for p in [dirpath] + [os.path.join(dirpath, f) for f in files]:
            if not os.path.islink(p):
                os.chmod(p, os.lstat(p).st_mode | 0o200)


def sha256_of(data: bytes) -> str:
    import hashlib
    return hashlib.sha256(data).hexdigest()


# Strings a hostile investigator could put in any evidence git slot.
HOSTILE = ["--output=/tmp/x", "--no-index", "-U", "--contents", "-f", "/etc/hosts", "../x", "HEAD@{now}", "HEAD:../../x",
           ":(top)../x", "a b", "a\nb", "-", "--", "", "--end-of-options", "-S", "..", "x/../../y", "deadbeef\n", "HEAD", "-n5"]


def exploits(outside: str, victim: str) -> list[str]:
    """The escapes earlier reviews ran against the old one-string evidence git, verbatim but for paths."""
    return [f"proj blame --contents {outside} old.txt", "proj blame --contents /etc/hosts README.md", f"proj grep -f {outside}",
            f"proj diff --no-index {outside} old.txt", "proj log -- ../../outside.txt", f"proj show HEAD -- {outside}",
            "proj log --output=x", "proj -C .. log", ". log", ".. log", "proj/.. log",
            f"proj diff -U --no-index -U {outside} -U --output=leak.txt old.txt", f"proj diff -U --output={victim}",
            f"proj diff -U {outside} old.txt"]


def hostile_calls(name: str, sha: str, values: list[str]):
    """Each value in every typed slot of every evidence git verb: (verb, args, keywords)."""
    for v in values:
        yield "log", (name,), {"path": v}
        yield "log", (name,), {"grep": v}
        yield "log", (name,), {"pickaxe": v}
        yield "log", (name,), {"since": v}
        yield "log", (v,), {}
        yield "show", (name, v), {}
        yield "cat", (name, v, "before.txt"), {}
        yield "cat", (name, sha, v), {}
        yield "blame", (name, v), {}
        yield "blame", (name, "before.txt", v), {}
        yield "blame", (name, "before.txt"), {"lines": v}


def call_verb(root: str, verb: str, args: tuple, kw: dict) -> tuple[int, str]:
    fn = {"log": rp.git_log, "show": rp.git_show, "cat": rp.git_cat, "blame": rp.git_blame}[verb]
    out, err = io.StringIO(), io.StringIO()
    code = 0
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        try:
            out.write(fn(root, *args, **kw))
        except SystemExit as e:
            code = e.code or 0
    return code, out.getvalue() + err.getvalue()


# A git stand-in in sh, not Python: the test calls it ~470 times and an interpreter start was most of
# its time. Each call appends NUL-ended fields to {log}: "A<arg>" per argument, "S<stdin>" with
# --batch, then "E"; it answers like git.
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
if [ -n "$rev" ]; then
  echo {sha}
elif [ -n "$batch" ]; then
  printf '%s blob 3\\nok\\n\\n' {sha}
else
  echo ok
fi
"""


def git(cwd, *args, date=None):
    env = dict(os.environ, GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)
    if date:
        env.update(GIT_AUTHOR_DATE=date.isoformat(), GIT_COMMITTER_DATE=date.isoformat())
    return subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid", *args], cwd=cwd, env=env,
                          check=True, capture_output=True, text=True).stdout


def make_repo(path: str) -> dict:
    os.makedirs(path)
    git(path, "init", "-q", "--initial-branch=main")
    shas = {}
    for name, when in (("old", C - dt.timedelta(days=10)), ("before", C - dt.timedelta(days=1)), ("after", C + dt.timedelta(days=1))):
        with open(os.path.join(path, f"{name}.txt"), "w") as f:
            f.write(f"{name}\n" + (TOKEN if name == "after" else ""))
        if name == "old":
            os.symlink("/etc", os.path.join(path, "abs-link"))  # a tracked link out of any root
        git(path, "add", ".")
        git(path, "commit", "-q", "-m", name, date=when)
        shas[name] = git(path, "rev-parse", "HEAD").strip()
    git(path, "checkout", "-q", "-b", "fix/later")
    with open(os.path.join(path, "fix.txt"), "w") as f:
        f.write("fix\n")
    git(path, "add", ".")
    git(path, "commit", "-q", "-m", "fix " + TOKEN, date=C + dt.timedelta(days=2))
    git(path, "tag", "v9")
    git(path, "checkout", "-q", "main")
    return shas


def read(p: str) -> str:
    with open(p) as f:
        return f.read()


def set_mtime(p: str, t: dt.datetime) -> None:
    os.utime(p, (t.timestamp(), t.timestamp()))


def run(fn, *argv) -> tuple[int, str]:
    """Runs one command: its exit code, then its stdout followed by its stderr."""
    out, err = io.StringIO(), io.StringIO()
    code = 0
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        try:
            rp.main([fn, *argv])
        except SystemExit as e:
            code = e.code or 0
    return code, out.getvalue() + err.getvalue()


class ReplayTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="loop-eval-")
        t = cls.tmp
        cls.snap = os.path.join(t, "snap.db")
        make_snapshot(cls.snap)
        cls.shas = make_repo(os.path.join(t, "src-repo"))
        stale = os.path.join(t, "stale-repo")  # its last commit is older than the history kept
        os.makedirs(stale)
        git(stale, "init", "-q", "--initial-branch=main")
        git(stale, "commit", "-q", "--allow-empty", "-m", "ancient", date=C - dt.timedelta(days=400))
        mem = os.path.join(t, "memory")
        os.makedirs(os.path.join(mem, "recall"))
        os.makedirs(os.path.join(mem, "daily"))
        with open(os.path.join(mem, "MEMORY.md"), "w") as f:
            f.write("# Memory\n- [kind:fact] dated before <!-- ^mem_aaa -->\n- [kind:fact] added after <!-- ^mem_bbb -->\n"
                    "- [kind:fact] no record <!-- ^mem_ccc -->\nlater prose with no date\n"
                    "- [kind:fact] dated before, extended later <!-- ^mem_eee -->\n")
        with open(os.path.join(mem, "USER.md"), "w") as f:
            f.write("- unchanged since before <!-- ^mem_ddd -->\n")
        set_mtime(os.path.join(mem, "USER.md"), C - dt.timedelta(days=5))
        with open(os.path.join(mem, "changes.log"), "w") as f:
            f.write("2026-11-20T10:00:00.000Z pi:x MEMORY.md add - dated before\n"
                    "2026-12-03T10:00:00.000Z pi:x MEMORY.md add - added after\n")
        for d, when in (("2026-11-29", C + dt.timedelta(days=1)), ("2026-11-30", C - dt.timedelta(hours=1)), ("2026-12-02", C + dt.timedelta(days=1))):
            with open(os.path.join(mem, "daily", f"{d}.md"), "w") as f:
                f.write(d)
            set_mtime(os.path.join(mem, "daily", f"{d}.md"), when)  # 11-29's note was edited after the cutoff
        cls.outside = os.path.join(t, "outside.txt")
        with open(cls.outside, "w") as f:
            f.write("OUTSIDE_SECRET\n")
        files = os.path.join(t, "instr")
        os.makedirs(os.path.join(files, "plans"))
        for name, when in (("AGENTS.md", C - dt.timedelta(days=3)), ("new.md", C + dt.timedelta(days=3)), ("plans/p.md", C - dt.timedelta(days=3))):
            with open(os.path.join(files, name), "w") as f:
                f.write(name)
            set_mtime(os.path.join(files, name), when)
        cls.cfg = os.path.join(t, "config.json")
        with open(cls.cfg, "w") as f:
            json.dump({"repos": [{"name": "proj", "path": os.path.join(t, "src-repo"), "branch": "main"},
                                 {"name": "stale", "path": os.path.join(t, "stale-repo")},
                                 {"name": "gone", "path": os.path.join(t, "missing")}],
                       "memory": mem, "files": {"instructions": files}, "deny": [os.path.join(t, "denied")],
                       "answer_key": {"leak_tokens": [TOKEN], "items": [
                           {"id": 1, "title": "imports", "match": [{"class": "err", "re": "python_import_error"}]},
                           {"id": 2, "title": "sleeps", "match": [{"class": "poll", "re": "sleep"}], "weak": "made up"}]}}, f)
        cls.root = os.path.join(t, "root")
        code, out = run("prepare", "--config", cls.cfg, "--snapshot", cls.snap, "--cutoff", C.isoformat(), "--out", cls.root)
        assert code == 0, out
        cls.report = json.loads(out)

    @classmethod
    def tearDownClass(cls):
        writable(cls.tmp)
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def q(self, sql, *p, db=None):
        con = sqlite3.connect(db or os.path.join(self.root, "index.db"))
        try:
            return con.execute(sql, p).fetchall()
        finally:
            con.close()

    def copy_root(self) -> str:
        dst = tempfile.mkdtemp(prefix="loop-eval-leak-", dir=self.tmp)
        shutil.rmtree(dst)
        shutil.copytree(self.root, dst, symlinks=True)
        writable(dst)
        return dst

    def test_prepare_cuts_the_index(self):
        self.assertEqual(self.q("SELECT COUNT(*) FROM tool_calls WHERE ts_ms >= ?", C_MS)[0][0], 0)
        self.assertEqual(sorted(r[0] for r in self.q("SELECT session_id FROM sources")), ["sess_a", "sess_b", "sess_c", "sess_r", "sess_t"])
        self.assertEqual(self.q("SELECT COUNT(*) FROM chunks WHERE kind != 'transcript' OR body LIKE ?", f"%{TOKEN}%")[0][0], 0)
        self.assertEqual(self.q("SELECT COUNT(*) FROM tool_strings WHERE val LIKE ?", f"%{TOKEN}%")[0][0], 0)
        self.assertEqual(self.q("SELECT COUNT(*) FROM transcript_fts WHERE transcript_fts MATCH 'early'")[0][0], 5)
        self.assertEqual(self.q("SELECT MAX(size), MAX(inode) FROM sources")[0], (0, 0))
        self.assertEqual(self.q("SELECT COUNT(*) FROM meta WHERE key = 'tool_calls_last_prune_s'")[0][0], 0)
        self.assertEqual(self.q("SELECT COUNT(*) FROM chunks WHERE body = 'undated words'")[0][0], 0)
        self.assertEqual(os.stat(os.path.join(self.root, "index.db")).st_mode & 0o777, 0o400)  # sealed: read-only
        self.assertEqual(os.stat(self.root).st_mode & 0o777, 0o500)

    def test_a_running_session_keeps_only_what_its_kept_rows_show(self):
        row = self.q("SELECT tool_calls, max_err_streak, input_tokens, cost_usd, duration_ms, outcome, ended_in_error, end_error_sig, title "
                     "FROM session_stats WHERE session_id = 'sess_r'")[0]
        self.assertEqual(row, (2, 1, 0, 0.0, 0, "", 0, "", "title sess_r"))
        self.assertEqual(self.q("SELECT episode_summary, chunks_complete, turn_count FROM sources WHERE session_id = 'sess_r'")[0], ("", 0, 0))
        self.assertEqual(self.q("SELECT input_tokens, episode_summary FROM session_stats JOIN sources ON path = source_path WHERE sources.session_id = 'sess_a'")[0], (5000, "summary"))
        self.assertEqual(self.q("SELECT s.input_tokens, r.source_path FROM session_stats s LEFT JOIN replay_clamped r USING (source_path) WHERE session_id = 'sess_t'")[0], (0, "/t/t.jsonl"))

    def test_repo_is_the_branch_at_the_cutoff_and_nothing_newer(self):
        cut = os.path.join(self.root, "repos", "proj")
        self.assertEqual(self.report["repos"]["proj"], self.shas["before"])
        self.assertEqual(self.report["repos"]["gone"], "skipped: not a repository")
        self.assertEqual(git(os.path.join(self.root, "repos", "stale"), "log", "--format=%s").split(), ["ancient"])
        self.assertEqual(git(cut, "rev-parse", "HEAD").strip(), self.shas["before"])
        self.assertEqual(git(cut, "for-each-ref", "--format=%(refname)").split(), ["refs/heads/replay"])
        objs = git(cut, "cat-file", "--batch-all-objects", "--batch-check=%(objectname)")
        self.assertNotIn(self.shas["after"], objs)
        self.assertFalse(os.path.exists(os.path.join(cut, "after.txt")))
        self.assertFalse(os.path.lexists(os.path.join(cut, "abs-link")))

    def test_memory_and_files_as_they_were(self):
        mem = read(os.path.join(self.root, "memory", "MEMORY.md"))
        self.assertIn("dated before", mem)
        self.assertNotIn("added after", mem)
        self.assertNotIn("no record", mem)
        self.assertNotIn("later prose", mem)
        self.assertNotIn("extended later", mem)  # its text matches a dated line only as a prefix
        self.assertIn("unchanged since before", read(os.path.join(self.root, "memory", "USER.md")))
        self.assertEqual(os.listdir(os.path.join(self.root, "memory", "daily")), ["2026-11-30.md"])
        for dirpath, _, files in os.walk(os.path.join(self.root, "memory")):
            for f in files:
                self.assertLess(os.lstat(os.path.join(dirpath, f)).st_mtime, C.timestamp(), f)
        self.assertEqual(sorted(os.listdir(os.path.join(self.root, "files", "instructions"))), ["AGENTS.md"])

    def test_check_leak_passes_on_a_prepared_root(self):
        code, out = run("check-leak", "--config", self.cfg, "--root", self.root, "--snapshot", self.snap)
        self.assertEqual(code, 0, out)
        self.assertIn("no leaks", out)

    def test_check_leak_finds_each_kind_of_leak(self):
        cases = {
            "tool_calls at or after": "INSERT INTO tool_calls(source_id, ts_ms) VALUES (1, %d)" % (C_MS + 5),
            "running sessions keep counters": "UPDATE session_stats SET input_tokens = 7 WHERE session_id = 'sess_r'",
            "sessions running at the cutoff keep": "DELETE FROM replay_clamped",
            "file stamp, size": "UPDATE sources SET size = 10 WHERE session_id = 'sess_a'",
            "whole-session turn count": "UPDATE sources SET turn_count = 9 WHERE session_id = 'sess_r'",
            "answer-key token": "UPDATE chunks SET body = '%s' WHERE rowid = (SELECT MIN(rowid) FROM chunks)" % TOKEN,
            "tool_strings no kept call uses": "INSERT INTO tool_strings VALUES (99, 'bash:later')",
            "or with no date": "UPDATE chunks SET date = '' WHERE rowid = (SELECT MIN(rowid) FROM chunks)",
        }
        for want, sql in cases.items():
            with self.subTest(want):
                root = self.copy_root()
                con = sqlite3.connect(os.path.join(root, "index.db"))
                con.execute(sql)
                con.commit()
                con.close()
                code, out = run("check-leak", "--config", self.cfg, "--root", root, "--snapshot", self.snap)
                self.assertEqual(code, 1, out)
                self.assertIn(want, out)

    def test_check_leak_finds_a_later_commit_a_branch_and_a_denied_folder(self):
        root = self.copy_root()
        cut = os.path.join(root, "repos", "proj")
        git(cut, "branch", "other")
        git(cut, "commit", "-q", "--allow-empty", "-m", "late", date=C + dt.timedelta(hours=1))
        os.makedirs(os.path.join(root, "files", "x", "plans"))
        code, out = run("check-leak", "--config", self.cfg, "--root", root)
        self.assertEqual(code, 1, out)
        for want in ("refs other than the cut branch", "1 commits from after the cutoff", "denied folder"):
            self.assertIn(want, out)

    def test_evidence_reads_only_inside_the_root(self):
        code, out = run("evidence", "--root", self.root, "sql", "SELECT COUNT(*) AS n FROM sources")
        self.assertEqual((code, out.split()), (0, ["n", "5"]))
        for sql in ("DELETE FROM sources", f"ATTACH DATABASE '{self.snap}' AS s", "SELECT nope FROM sources"):
            code, out = run("evidence", "--root", self.root, "sql", sql)
            self.assertEqual(code, 2, out)
            self.assertNotIn("ResourceWarning", out)
        code, out = run("evidence", "--root", self.root, "grep", "x", "--path", "../")
        self.assertIn("outside the replay root", out)
        root = self.copy_root()
        os.symlink(self.tmp, os.path.join(root, "files", "escape"))
        code, out = run("evidence", "--root", root, "grep", "no record")
        self.assertEqual(out, "")
        code, out = run("evidence", "--root", root, "grep", "dated before")
        self.assertTrue(out.startswith("memory/MEMORY.md:1:- [kind:fact] dated before"), out)
        code, out = run("evidence", "--root", self.root, "session", "sess_r")
        self.assertIn("early words of sess_r", out)

    def test_evidence_git_verbs_read_committed_objects(self):
        before = self.shas["before"]
        code, out = run("evidence", "--root", self.root, "git", "log", "proj")
        self.assertEqual(code, 0, out)
        self.assertEqual(re.findall(r"^    (\w+)$", out, re.M), ["before", "old"])
        code, out = run("evidence", "--root", self.root, "git", "log", "proj", "old.txt", "--grep=ol", "-n", "5")
        self.assertEqual(re.findall(r"^    (\w+)$", out, re.M), ["old"])
        code, out = run("evidence", "--root", self.root, "git", "show", "proj", before[:10])
        self.assertIn("+before", out)
        code, out = run("evidence", "--root", self.root, "git", "cat", "proj", before, "before.txt")
        self.assertEqual((code, out), (0, "before\n"))
        code, out = run("evidence", "--root", self.root, "git", "blame", "proj", "old.txt", "--lines", "1,1")
        self.assertIn(" old", out)
        cut = os.path.join(self.copy_root(), "repos", "proj")
        with open(os.path.join(cut, "before.txt"), "w") as f:
            f.write("CHANGED IN THE WORK TREE\n")
        code, out = run("evidence", "--root", os.path.dirname(os.path.dirname(cut)), "git", "blame", "proj", "before.txt")
        self.assertNotIn("CHANGED", out)
        for args in (("cat", "proj", before, "nope.txt"), ("show", "proj", self.shas["after"]), ("show", "proj", "HEAD")):
            code, out = run("evidence", "--root", self.root, "git", *args)
            self.assertEqual(code, 2, out)

    def test_evidence_git_builds_every_argument(self):
        fake = tempfile.mkdtemp(prefix="fake-git-", dir=self.tmp)
        log = os.path.join(fake, "argv.log")
        with open(os.path.join(fake, "git"), "w") as f:
            f.write(FAKE_GIT.format(log=shlex.quote(log), sha="a" * 40))
        os.chmod(os.path.join(fake, "git"), 0o755)
        old = os.environ["PATH"]
        os.environ["PATH"] = fake + os.pathsep + old
        self.addCleanup(os.environ.__setitem__, "PATH", old)
        for verb, args, kw in hostile_calls("proj", "a" * 40, HOSTILE + exploits("/x/outside.txt", "/x/victim.txt")):
            code, out = call_verb(self.root, verb, args, kw)
            self.assertIn(code, (0, 2), (verb, args, kw, out))
        recs, argv, stdin = [], [], ""
        with open(log, "rb") as f:
            fields = f.read().split(b"\0")
            self.assertEqual(fields[-2:], [b"E", b""])  # the last call's record is whole, not cut off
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
            argv = r["argv"]
            head = argv[:argv.index("--")] if "--" in argv else argv
            self.assertLessEqual(len(argv) - len(head), 2, argv)  # "--" and at most one path
            for k, x in enumerate(head):
                ok = (x in literals or x == gitdir or re.fullmatch(r"[0-9a-f]{40}", x) or re.fullmatch(r"[0-9a-f]{7,40}\^\{commit\}", x)
                      or any(x.startswith(p) and (p.endswith("=") or len(x) > len(p)) for p in attached))
                self.assertTrue(ok, f"{x!r} in {argv}")
                if x == "--end-of-options":
                    self.assertRegex(head[k + 1], r"^([0-9a-f]{40}|[0-9a-f]{7,40}\^\{commit\}|refs/heads/replay\^\{commit\})$")
                if x == "-c":
                    self.assertIn(head[k + 1], ("core.fsmonitor=false", "core.bare=true"))
            self.assertIn(gitdir, head)
            if "--batch" in argv:
                self.assertRegex(r["stdin"], r"\A[0-9a-f]{40}:[^\n/][^\n]*\n\Z")

    def test_evidence_git_reads_nothing_outside_and_writes_nothing(self):
        victim = os.path.join(self.tmp, "victim.txt")
        with open(victim, "w") as f:
            f.write("PRECIOUS\n")
        o = self.outside
        extra = [o, victim, f"--output={victim}", f"--no-index {o}", f"--contents={o}", "../../outside.txt", f"-U --output={victim}"]
        outs = []
        for verb, args, kw in hostile_calls("proj", self.shas["before"], HOSTILE + extra + exploits(o, victim)):
            code, out = call_verb(self.root, verb, args, kw)
            self.assertIn(code, (0, 2), (verb, args, kw, out))
            outs.append(out)
        for e in exploits(o, victim):
            for argv in (["git", e], ["git", *e.split()]):
                code, out = run("evidence", "--root", self.root, *argv)
                self.assertEqual(code, 2, (argv, out))
                outs.append(out)
        self.assertNotIn("OUTSIDE_SECRET", "\n".join(outs))
        self.assertEqual(read(victim), "PRECIOUS\n")
        code, out = run("check-leak", "--config", self.cfg, "--root", self.root)
        self.assertEqual(code, 0, out)  # nothing written in the root either

    def test_evidence_git_reads_only_the_cut_repository(self):
        old = os.environ.get("GIT_DIR")
        os.environ["GIT_DIR"] = os.path.join(self.tmp, "src-repo", ".git")  # an inherited GIT_DIR names the live repo
        try:
            code, out = run("evidence", "--root", self.root, "git", "log", "proj")
        finally:
            if old is None:
                os.environ.pop("GIT_DIR")
            else:
                os.environ["GIT_DIR"] = old
        self.assertEqual((code, re.findall(r"^    (\w+)$", out, re.M)), (0, ["before", "old"]))
        outer = tempfile.mkdtemp(prefix="outer-", dir=self.tmp)  # a repository above the root
        git(outer, "init", "-q")
        git(outer, "commit", "-q", "--allow-empty", "-m", "outer commit")
        root = os.path.join(outer, "root")
        shutil.copytree(self.root, root, symlinks=True)
        writable(root)
        os.makedirs(os.path.join(root, "repos", "bare"))
        code, out = run("evidence", "--root", root, "git", "log", "bare")
        self.assertEqual(code, 2, out)
        self.assertNotIn("outer commit", out)
        shutil.rmtree(os.path.join(root, "repos", "proj", ".git"))
        with open(os.path.join(root, "repos", "proj", ".git"), "w") as f:  # a gitfile naming the live repo
            f.write(f"gitdir: {os.path.join(self.tmp, 'src-repo', '.git')}\n")
        code, out = run("evidence", "--root", root, "git", "log", "proj")
        self.assertEqual(code, 2, out)
        self.assertNotIn("after", out)

    def test_prepare_seals_the_root_with_a_manifest(self):
        with open(os.path.join(self.root, "manifest.json")) as f:
            entries = json.load(f)["entries"]
        self.assertNotIn("manifest.json", entries)
        self.assertEqual(entries["repos/proj/before.txt"], {"type": "file", "size": 7, "sha256": sha256_of(b"before\n")})
        for rel in ("index.db", "prepare.json", "repos/proj/.git/HEAD", "memory/MEMORY.md"):
            self.assertIn(rel, entries)
        h = self.report["manifest_sha256"]
        with open(os.path.join(self.root, "manifest.json"), "rb") as f:
            self.assertEqual(h, sha256_of(f.read()))
        for dirpath, dirs, files in os.walk(self.root):
            for p in [dirpath] + [os.path.join(dirpath, f) for f in files]:
                if not os.path.islink(p):
                    self.assertEqual(os.lstat(p).st_mode & 0o222, 0, p)
        self.assertIn(f"# root manifest sha256 {h}", run("rank", "--root", self.root)[1])
        self.assertIn(f"root manifest sha256: {h}", run("score", "--config", self.cfg, "--root", self.root)[1])
        self.assertIn(f"manifest sha256 {h}", run("check-leak", "--config", self.cfg, "--root", self.root)[1])

    def test_check_leak_compares_the_root_with_its_manifest(self):
        elsewhere = tempfile.mkdtemp(prefix="elsewhere-", dir=self.tmp)
        for where, rel in (("top", "prepare.json"), ("work tree", "repos/proj/before.txt"), (".git", "repos/proj/.git/description")):
            for kind in ("add", "add a folder", "modify", "delete", "file to symlink"):
                with self.subTest(f"{kind} in {where}"):
                    root = self.copy_root()
                    p = os.path.join(root, rel)
                    d = os.path.dirname(rel)
                    if kind == "add":
                        open(os.path.join(root, d, "later.md"), "w").close()
                        want = f"integrity: {os.path.join(d, 'later.md')} was added"
                    elif kind == "add a folder":
                        os.makedirs(os.path.join(root, d, "extra"))
                        open(os.path.join(root, d, "extra", "x.md"), "w").close()
                        want = f"integrity: {os.path.join(d, 'extra', 'x.md')} was added"
                    elif kind == "modify":
                        with open(p, "a") as f:
                            f.write("x")
                        want = f"integrity: {rel} changed (file -> file)"
                    elif kind == "delete":
                        os.remove(p)
                        want = f"integrity: {rel} is gone"
                    else:
                        copy = os.path.join(elsewhere, f"{len(os.listdir(elsewhere))}")
                        shutil.copyfile(p, copy)
                        os.remove(p)
                        os.symlink(copy, p)
                        want = f"integrity: {rel} changed (file -> link)"
                    code, out = run("check-leak", "--config", self.cfg, "--root", root)
                    self.assertEqual(code, 1, out)
                    self.assertIn(want, out)
        root = self.copy_root()
        os.remove(os.path.join(root, "manifest.json"))
        code, out = run("check-leak", "--config", self.cfg, "--root", root)
        self.assertEqual(code, 1, out)
        self.assertIn("integrity: no manifest.json", out)

    def test_placebo_one_denominator_for_both_windows(self):
        # 10 errors in 100 calls of bash before and after; after, one more on a busy tool (900 reads)
        db = fixture_db()
        self.addCleanup(db.close)
        rows = []
        for w in (-1, 1):
            rows += [(1, C_MS + w * (i + 1) * 1000, 1, 3 if i < 10 else 0) for i in range(100)]
        rows += [(1, C_MS + (i + 1) * 1000, 2, 3 if i == 0 else 0) for i in range(900)]
        db.executemany("INSERT INTO tool_calls(source_id, ts_ms, tool_id, err_sig_id, is_error) VALUES (?, ?, ?, ?, ?)",
                       [(s, t, tool, e, int(e != 0)) for s, t, tool, e in rows])
        self.assertEqual(rp.placebo_ratio(db, {"class": "err", "key": "bash:python_import_error"}, C_MS, 14, 14), 1.0)

    def test_placebo_rate_needs_three_calls(self):
        db = fixture_db()
        self.addCleanup(db.close)
        cand = {"class": "err", "key": "bash:python_import_error"}
        for k, err in enumerate((3, 0, 0)):
            if k == 2:
                self.assertIsNone(rp.rate(db, cand, C_MS - DAY, C_MS, [1]))  # 2 calls: no data
            db.execute("INSERT INTO tool_calls(source_id, ts_ms, tool_id, err_sig_id, is_error) VALUES (1, ?, 1, ?, ?)", (C_MS - 1000 * (k + 1), err, int(err != 0)))
        self.assertAlmostEqual(rp.rate(db, cand, C_MS - DAY, C_MS, [1]), 1000 / 3)

    def test_placebo_slow_is_the_population_rank_uses(self):
        db = fixture_db()
        self.addCleanup(db.close)
        rows = [(1, 1, 9, 10_000, 0, 1, h) for h in (1, 2, 3)]  # reliable non-polling shell calls on pi
        rows += [(1, 1, 9, 100_000, 1, 0, 0)] * 3  # polling
        rows += [(1, 13, 9, 100_000, 0, 0, 0)] * 3  # a wait tool
        rows += [(2, 1, 9, 100_000, 0, 1, h) for h in (1, 2, 3)]  # Claude mirrors of the pi calls
        db.executemany("INSERT INTO tool_calls(source_id, ts_ms, tool_id, op_id, duration_ms, dur_reliable, is_polling, is_bridge_id, call_id_hash) "
                       "VALUES (?, ?, ?, ?, ?, 1, ?, ?, ?)", [(s, C_MS - DAY, tool, op, d, pol, br, h) for s, tool, op, d, pol, br, h in rows])
        self.assertEqual(rp.rate(db, {"class": "slow", "key": STRINGS[9]}, C_MS - 2 * DAY, C_MS), 10_000.0)

    def test_chunks_are_cut_by_the_cutoffs_utc_day(self):
        c9 = dt.datetime(2026, 12, 1, tzinfo=dt.timezone(dt.timedelta(hours=9)))  # 2026-11-30T15:00Z
        snap = os.path.join(self.tmp, "snap9.db")
        shutil.copyfile(self.snap, snap)
        con = sqlite3.connect(snap)  # written at 20:00Z on 11-30: after this cutoff
        con.execute("INSERT INTO chunks(chunk_id, source_path, session_id, kind, harness, account_id, account_label, project_path, role, date, title, start_pos, end_pos, body) "
                    "VALUES ('late9', '/t/a.jsonl', 'sess_a', 'transcript', 'pi', 'acct', 'acct', '/proj', 'user', '2026-11-30', 't', 5, 5, 'evening words')")
        con.commit()
        con.close()
        root = os.path.join(self.tmp, "root9")
        code, out = run("prepare", "--config", self.cfg, "--snapshot", snap, "--cutoff", c9.isoformat(), "--out", root)
        self.assertEqual(code, 0, out)
        db = os.path.join(root, "index.db")
        self.assertEqual(self.q("SELECT COUNT(*) FROM chunks WHERE date >= '2026-11-30'", db=db)[0][0], 0)
        writable(root)
        con = sqlite3.connect(db)
        con.execute("INSERT INTO chunks SELECT * FROM (SELECT 999, 'x9', source_path, session_id, kind, harness, account_id, account_label, project_path, "
                    "canonical_project, role, '2026-11-30', title, 0, 0, 'x' FROM chunks LIMIT 1)")
        con.commit()
        con.close()
        code, out = run("check-leak", "--config", self.cfg, "--root", root)
        self.assertEqual(code, 1, out)
        self.assertIn("chunks from the cutoff day", out)

    def test_check_leak_scans_what_prepare_does_not_write(self):
        def plant_alternates(r):
            os.makedirs(os.path.join(r, "repos", "proj", ".git", "objects", "info"), exist_ok=True)
            with open(os.path.join(r, "repos", "proj", ".git", "objects", "info", "alternates"), "w") as f:
                f.write(os.path.join(self.tmp, "src-repo", ".git", "objects") + "\n")

        def plant_reflog(r):
            os.makedirs(os.path.join(r, "repos", "proj", ".git", "logs"), exist_ok=True)
            with open(os.path.join(r, "repos", "proj", ".git", "logs", "HEAD"), "w") as f:
                f.write("0 1 t <t> 1 +0000\tcommit: later\n")

        def plant(path, text):
            def f(r):
                with open(os.path.join(r, path), "w") as fh:
                    fh.write(text)
            return f

        def sql(stmt):
            def f(r):
                con = sqlite3.connect(os.path.join(r, "index.db"))
                con.executescript(stmt)
                con.commit()
                con.close()
            return f

        def gitfile(r):
            shutil.rmtree(os.path.join(r, "repos", "proj", ".git"))
            plant(os.path.join("repos", "proj", ".git"), "gitdir: /elsewhere\n")(r)

        cases = {
            ".git/objects/info/alternates exists": plant_alternates,
            "a reflog logs/HEAD": plant_reflog,
            "1 files not in the cut commit": plant(os.path.join("repos", "proj", "later.txt"), "later"),
            "a symlink out of the root": lambda r: os.symlink("/etc", os.path.join(r, "repos", "proj", "link")),
            "a table check-leak does not know: later": sql("CREATE TABLE later(x); INSERT INTO later VALUES (1);"),
            "meta last_seen_s holds a time": sql(f"INSERT INTO meta VALUES ('last_seen_s', '{C_MS // 1000 + 60}');"),
            "meta last_iso holds a time": sql("INSERT INTO meta VALUES ('last_iso', '2026-12-09T10:00:00Z');"),
            "meta last_float holds a time": sql(f"INSERT INTO meta VALUES ('last_float', '{C_MS // 1000 + 60}.5');"),
            "meta last_ns holds a time": sql(f"INSERT INTO meta VALUES ('last_ns', '{(C_MS + 60_000) * 1_000_000}');"),
            "memory/USER.md changed after the cutoff": lambda r: os.utime(os.path.join(r, "memory", "USER.md")),
            "not a self-contained repository": gitfile,
        }
        for want, fn in cases.items():
            with self.subTest(want):
                root = self.copy_root()
                fn(root)
                code, out = run("check-leak", "--config", self.cfg, "--root", root)
                self.assertEqual(code, 1, out)
                self.assertIn(want, out)

    def test_rank_finds_problems_not_normal_work(self):
        db = rp.open_ro(os.path.join(self.root, "index.db"))
        self.addCleanup(db.close)
        cands = rp.rank(db, C, 0)
        keys = [(x["class"], x["key"]) for x in cands]
        errs = [k for c, k in keys if c == "err"]
        self.assertEqual(errs, ["bash:python_import_error", "bash:python3:exit_1"])
        self.assertIn(("poll", "bash:sleep"), keys)
        slow, = [x for x in cands if x["class"] == "slow"]
        self.assertEqual((slow["key"], slow["baseline_p50_s"], slow["p50_s"]), ("bash:buildslot.sh > build.sh test", 10.0, 40.0))
        for gone in ("bash:grep:exit_1", "bash:finished <n> tests in <n>ms. <n> test failed",
                     "bash:the user doesn't want to proceed with this tool use", "read:enoent"):
            self.assertNotIn(gone, [k for _, k in keys])
        imp = next(x for x in cands if x["key"] == "bash:python_import_error")
        self.assertEqual((imp["count"], imp["root_sessions"], imp["days"], imp["sessions"][:2]), (9, 3, 5, ["sess_a", "sess_b"]))
        # 10 s a step (session_stats: 990 s over 99 calls), 5 of 14 days, still happening: x 1.25
        self.assertEqual((imp["waste_s"], imp["score"]), (90.0, round(90 * 5 / 14 * 1.25, 1)))
        self.assertEqual([x["rank"] for x in cands], list(range(1, len(cands) + 1)))
        self.assertEqual(cands, rp.rank(db, C, 0))

    def test_compare_finds_every_difference(self):
        db = rp.open_ro(os.path.join(self.root, "index.db"))
        self.addCleanup(db.close)
        cands = rp.rank(db, C, 0)
        lo = C_MS - rp.WINDOW_DAYS * DAY
        for x in cands:  # the product adds the placebo's rate; last as an equal time in another form
            x["rate_per_1k"] = None if x["class"] == "slow" else rp.rate(db, x, lo, C_MS, rp.hit_tools(db, x, lo, C_MS))
            x["last"] = dt.datetime.fromisoformat(x["last"]).astimezone(C.tzinfo).isoformat()
        path = os.path.join(self.tmp, "product.json")

        def compare(cs):
            with open(path, "w") as f:
                json.dump({"cutoff": C.isoformat(), "candidates": cs}, f)
            return run("compare", "--root", self.root, "--candidates", path, "--top", "0")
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

    def test_normal_work_list_is_minimal(self):
        self.assertEqual(len(rp.NORMAL_WORK), 3)
        self.assertEqual(rp.normal_work("bash:python3:exit_1"), "")
        self.assertEqual(rp.normal_work("bash:grep:exit_2"), "")
        self.assertNotEqual(rp.normal_work("bash:cat x > rg:exit_1"), "")

    def test_rank_excludes_secret_redacted_sentinel(self):
        root = self.copy_root()
        db_path = os.path.join(root, "index.db")
        with contextlib.closing(sqlite3.connect(db_path)) as db:
            db.execute("DELETE FROM tool_calls")
            db.execute("INSERT INTO tool_strings(id, val) VALUES (99, '<secret_redacted>'), (100, 'bash:real_control_err')")
            rows = []
            # 1. err (breakage-shaped: 3 roots in last 24h) + normal control error
            for sid in (1, 2, 3):
                rows.append((sid, C_MS - 3_600_000 + sid * 1000, 12, 1, 99, 1, 99, -1, 0, 0))
                rows.append((sid, C_MS - 1_800_000 + sid * 1000, 12, 1, 1, 1, 100, -1, 0, 0))
            # 2. poll on <secret_redacted>
            for d in (1, 2, 3):
                rows.append((1, C_MS - d * DAY, 12, 1, 99, 0, 0, 30_000, 1, 1))
                rows.append((2, C_MS - d * DAY, 12, 1, 99, 0, 0, 30_000, 1, 1))
            # 3. slow on <secret_redacted> (non-polling, 1s baseline -> 40s current)
            for k in range(6):
                rows.append((1 + k % 3, C_MS - (16 + k * 3) * DAY, 12, 1, 99, 0, 0, 1_000, 1, 0))
            for k in range(6):
                rows.append((1 + k % 3, C_MS - (1 + k % 3) * DAY - k * 1000, 12, 1, 99, 0, 0, 40_000, 1, 0))
            db.executemany("""INSERT INTO tool_calls(source_id, ts_ms, model_id, tool_id, op_id,
                is_error, err_sig_id, duration_ms, dur_reliable, is_polling) VALUES (?,?,?,?,?,?,?,?,?,?)""", rows)
            db.commit()
        db = rp.open_ro(db_path)
        self.addCleanup(db.close)
        baselines = {}
        cands = rp.rank(db, C, 0, slow_baselines=baselines)
        self.assertEqual([(x["class"], x["key"]) for x in cands], [("err", "bash:real_control_err")])
        self.assertNotIn("<secret_redacted>", baselines)

    def test_score_and_held_out_sheet(self):
        code, out = run("score", "--config", self.cfg, "--root", self.root)
        self.assertEqual(code, 0, out)
        self.assertRegex(out, r"item 1: rank \d  \(top 5\)  imports")
        self.assertIn("[weak match: made up]", out)
        self.assertIn("score: 2 of 2 items in the top 5", out)
        sheet = os.path.join(self.tmp, "sheet.md")
        code, out = run("sheet", "--config", self.cfg, "--root", self.root, "--out", sheet)
        text = read(sheet)
        self.assertNotIn("python_import_error", text)
        self.assertNotIn("bash:sleep", text)
        self.assertEqual(os.stat(sheet).st_mode & 0o777, 0o600)
        code, out = run("sheet", "--config", self.cfg, "--root", self.root, "--out", sheet)
        self.assertEqual(code, 2)
        rows = [ln for ln in text.splitlines() if re.match(r"\| \d+ \|", ln)]
        labelled = text.replace(rows[0], rows[0].replace("|  |  |", "| real-and-worth-fixing |  |")).replace(
            rows[1], rows[1].replace("|  |  |", "| not-a-problem | noise |"))
        with open(sheet, "w") as f:
            f.write(labelled)
        code, out = run("score", "--config", self.cfg, "--root", self.root, "--sheet", sheet)
        self.assertIn("held-out precision: 1 of 2 labelled real-and-worth-fixing", out)

    def test_placebo_reports_its_windows(self):
        db = sqlite3.connect(self.snap)
        self.addCleanup(db.close)
        res = rp.placebo(db, C.tzinfo, "err", 3, 2, 5, [])
        self.assertEqual((res["pre_days"], res["post_days"]), (3, 2))
        self.assertLessEqual(res["distinct_candidates"], res["samples"])
        self.assertEqual(rp.placebo(db, C.tzinfo, "slow", 60, 60, 5, [])["p50"], None)
        self.assertGreater(res["samples"], 0)
        self.assertLessEqual(res["p20"], res["p50"])
        self.assertLessEqual(res["p50"], res["p80"])
        treated = json.loads(read(self.cfg))["answer_key"]["items"]
        res2 = rp.placebo(db, C.tzinfo, "err", 3, 2, 5, treated)
        self.assertLess(res2["samples"], res["samples"])

    def test_dedup_predicate_matches_the_core(self):
        src = read(os.path.join(REPO, "src", "core", "tool_calls.odin"))
        m = re.search(r"TOOL_CALLS_DEDUP_PREDICATE_SQL :: `([^`]*)`", src)
        self.assertEqual(" ".join(m.group(1).split()), " ".join(rp.DEDUP_PREDICATE_SQL.split()))


class TriageTest(unittest.TestCase):
    def setUp(self):
        self.root = tempfile.mkdtemp(prefix="triage-CANARY-")
        self.addCleanup(shutil.rmtree, self.root)
        self.snap, self.db, self.blind, self.key, self.a, self.b = (
            os.path.join(self.root, n) for n in ("old.db", "index.db", "blind", "key", "a", "b"))
        make_snapshot(self.snap)
        rp.cut_index(self.snap, self.db, C)
        # V1 complete trusted success (2057) and runtime failure (2097).
        with contextlib.closing(sqlite3.connect(self.db)) as db:
            db.executescript(f"""
                ALTER TABLE tool_calls ADD COLUMN fact_ver INTEGER DEFAULT 1;
                ALTER TABLE tool_calls ADD COLUMN fact_bits INTEGER DEFAULT 2057;
                UPDATE sources SET tool_calls_ver = {rp.TOOL_CALLS_SCHEMA_VER};
                UPDATE tool_calls SET fact_bits = 2097, dur_reliable = 1, duration_ms = 100 WHERE err_sig_id = 3;
                UPDATE tool_strings SET val = 'bash:/CANARY/private text' WHERE id = 11;
            """)
        self.source = ("--db", self.db, "--cutoff", C.isoformat())
        self.outputs = ("--out-blind", self.blind, "--out-key", self.key)
        self.score = ("triage-score", "--blind", self.blind, "--key", self.key, "--reviewer-a", self.a, "--reviewer-b", self.b)

    def export(self, *args):
        self.assertEqual(run("triage-export", *(args or self.source), *self.outputs), (0, ""))
        return json.loads(read(self.key))

    def test_export(self):
        before = rp.file_sha256(self.db)
        key = self.export(*self.source, "--seed", "1")
        data, private = read(self.blind), read(self.key)
        self.export("--root", self.root, "--seed", "1")
        self.assertEqual((read(self.blind), read(self.key)), (data, private))
        self.assertEqual(os.stat(self.key).st_mode & 0o777, 0o600)
        self.assertEqual(key["blind_sha256"], sha256_of(data.encode()))
        self.assertEqual((key["cutoff"], key["tz_hours"]), (C.isoformat(), -5))
        self.assertEqual(key["arms"]["incumbent"]["funnel"]["passing_groups"], 4)
        self.assertFalse(key["arms"]["challenger"]["missing_fact_schema"])
        self.assertNotRegex(data + private, r"CANARY|sess_|/|early words|tool output|bash:|private text|index.db")
        self.assertNotRegex(data, r"arm|incumbent|challenger|rank|score|threshold|waste|session|path|raw|text|digest|sha256")
        rows = json.loads(data)
        self.assertEqual(len(rows), 5)
        allowed = set("category subject observations episodes distinct_roots distinct_days counterexamples "
                      "reliable_duration_ms missing_timing fact_counts evidence_status avoidability".split())
        facts = set("batch_write_read repeated_foreground_poll policy_denial runtime_failure validation_refusal unknown".split())
        for i, row in enumerate(rows, 1):
            row_id = row.pop("row_id")
            self.assertEqual(row_id, f"row_{i:02d}")
            self.assertEqual(row.keys(), allowed)
            self.assertIn(row["category"], ("failure", "polling", "slow_operation"))
            self.assertIn(row["subject"], rp.ERROR_FAMILIES | set(rp.BLIND_OPS.values()) | {"mixed", "other"})
            self.assertEqual(row["fact_counts"].keys(), facts)
            self.assertEqual(sum(row["fact_counts"].values()), row["observations"])
            entry = key["rows"][row_id]
            self.assertEqual(entry["blind_row"], row)
            source = entry["source_packet"]
            self.assertEqual(entry["arm"], "challenger" if source["mechanism"] == "runtime_failure" else "incumbent")
            self.assertEqual(row["counterexamples"], source["counterexamples"])
            digest = entry.pop("packet_sha256")
            self.assertEqual(digest, sha256_of(json.dumps(entry, sort_keys=True, separators=(",", ":")).encode()))
        failures = [r for r in rows if r["subject"] == "python_import_error"]
        self.assertEqual(len(failures), 2)
        for row in failures:
            self.assertEqual((row["observations"], row["episodes"], row["fact_counts"]["runtime_failure"]), (9, 9, 9))
            self.assertEqual(row["reliable_duration_ms"], 900)
        slow, = [r for r in rows if r["category"] == "slow_operation"]
        self.assertEqual((slow["observations"], slow["reliable_duration_ms"]), (6, 240_000))
        self.export(*self.source, "--seed", "2")
        shuffled = [{k: v for k, v in row.items() if k != "row_id"} for row in json.loads(read(self.blind))]
        self.assertNotEqual(shuffled, rows)
        self.assertCountEqual(shuffled, rows)
        utc = self.export(*self.source, "--tz-hours", "0")
        self.assertEqual(utc["cutoff"], C.astimezone(dt.timezone.utc).isoformat())
        self.assertEqual(before, rp.file_sha256(self.db))

    def shared_polls(self):
        # Both readers see the same four foreground polls across two roots and two days.
        poll = 2057 | (1 << 6) | (6 << 8) | (3 << 14)
        with contextlib.closing(sqlite3.connect(self.db)) as db:
            db.executescript(f"""DELETE FROM tool_calls WHERE NOT is_polling;
                UPDATE tool_calls SET fact_bits = {poll}, dur_reliable = 1, duration_ms = 25;""")

    def test_same_support_same_blind_evidence(self):
        self.shared_polls()
        key = self.export()
        self.assertCountEqual([e["arm"] for e in key["rows"].values()], ["incumbent", "challenger"])
        a, b = json.loads(read(self.blind))
        self.assertNotEqual(a.pop("row_id"), b.pop("row_id"))
        self.assertEqual(a, b)
        self.assertEqual((a["category"], a["subject"], a["episodes"], a["reliable_duration_ms"]), ("polling", "sleep", 4, 100))
        self.assertEqual(a["fact_counts"]["repeated_foreground_poll"], 4)

    def test_partial_timing_shared_support(self):
        # The typed event says Partial_Timing despite the legacy reliability flag.
        poll = 9 | (1 << 6) | (6 << 8) | (2 << 11) | (3 << 14)
        with contextlib.closing(sqlite3.connect(self.db)) as db:
            db.executescript(f"""DELETE FROM tool_calls WHERE NOT is_polling;
                DELETE FROM tool_calls WHERE id = (SELECT max(id) FROM tool_calls);
                UPDATE tool_calls SET fact_bits = {poll}, dur_reliable = 1, duration_ms = 500;""")
        arms = {entry["arm"]: entry for entry in self.export()["rows"].values()}
        ch = arms["challenger"]
        for packet in (ch["source_packet"], ch["blind_row"], arms["incumbent"]["blind_row"]):
            self.assertEqual((packet["reliable_duration_ms"], packet["missing_timing"]), (0, 3))
        self.assertEqual(ch["blind_row"], arms["incumbent"]["blind_row"])

    def test_tied_evidence_order(self):
        self.shared_polls()
        challenger = rp.challenger

        def reverse_collection(db, cutoff, *, triage):
            result = challenger(db, cutoff, triage=triage)
            triage.reverse()
            return result

        orders = set()
        for seed in range(8):
            args = (*self.source, "--seed", str(seed))
            key = self.export(*args)
            a, b = key["rows"].values()
            self.assertEqual(a["blind_row"], b["blind_row"])
            orders.add((a["arm"], b["arm"]))
            with mock.patch.object(rp, "challenger", side_effect=reverse_collection):
                self.assertEqual(self.export(*args), key)
        self.assertEqual(len(orders), 2)
        with mock.patch("secrets.randbits", return_value=7) as entropy:
            self.assertEqual(self.export(), self.export(*self.source, "--seed", "7"))
            entropy.assert_called_once_with(64)

    def test_support_not_controls_or_aliases(self):
        # Two distinct unlisted operations map to "other". Only controls distinguish
        # the packets; their durations/facts must not contaminate either row.
        with contextlib.closing(sqlite3.connect(self.db)) as db:
            db.executescript(f"""DELETE FROM tool_calls;
                INSERT INTO tool_calls(source_id,ts_ms,tool_id,op_id,is_polling,dur_reliable,duration_ms,fact_bits) VALUES
                (1,{C_MS - DAY},1,1,1,1,100,2097), (2,{C_MS - DAY},1,1,1,1,100,2097),
                (1,{C_MS - DAY},1,9,1,1,200,2057), (2,{C_MS - DAY},1,9,1,1,200,2057),
                (1,{C_MS - DAY},1,1,0,1,300,2057), (1,{C_MS},1,1,1,1,400,2097);""")
        self.export()
        rows = json.loads(read(self.blind))
        self.assertEqual(len(rows), 2)
        self.assertCountEqual([(r["counterexamples"], r["subject"], r["reliable_duration_ms"],
                                r["fact_counts"]["runtime_failure"]) for r in rows], [(1, "other", 200, 2), (0, "other", 400, 0)])

    def test_cutoff_timezone(self):
        # 23:59 and 00:01 UTC fall on the same prior evening in UTC-5.
        utc = C.astimezone(dt.timezone.utc)
        midnight = C_MS - 5 * 3_600_000 - DAY
        with contextlib.closing(sqlite3.connect(self.db)) as db:
            db.executescript(f"""DELETE FROM tool_calls;
                INSERT INTO tool_calls(source_id, ts_ms, tool_id, op_id, is_error, err_sig_id, fact_bits) VALUES
                (1,{midnight - 60000},1,1,1,3,2097), (1,{midnight + 60000},1,1,1,3,2097),
                (2,{midnight + 60000},1,1,1,3,2097);""")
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
            self.assertEqual(by_arm["incumbent"]["blind_row"]["distinct_days"], candidate["days"])
            self.assertEqual(by_arm["incumbent"]["blind_row"]["episodes"], 3)
        key = self.export(*source, "--tz-hours", "-5")
        self.assertEqual((key["tz_hours"], key["cutoff"]), (-5, C.isoformat()))
        only, = key["rows"].values()
        self.assertEqual((only["arm"], only["blind_row"]["distinct_days"], only["blind_row"]["episodes"]), ("incumbent", 1, 2))

    def test_reviewer_aliases(self):
        rows = self.export()["rows"]
        rp.write_private(self.a, json.dumps([dict(row_id=k, real="yes", worth_fixing="no") for k in rows]))
        os.symlink(self.a, self.b)
        os.link(self.a, self.b + "-hard")
        for alias in (self.a, os.path.relpath(self.a), self.b, self.b + "-hard"):
            with self.subTest(alias=alias):
                code, out = run(*self.score[:-1], alias)
                self.assertEqual(code, 2)
                self.assertIn("different files", out)

    def test_export_refusals(self):
        for args in (("--db", self.db), (*self.source, "--root", self.root)):
            self.assertEqual(run("triage-export", *args, *self.outputs)[0], 2)
        discovery = rp.discovery

        def tamper(db, cutoff, *, triage):
            result = discovery(db, cutoff, triage=triage)
            triage[0][1].update(bad)
            return result

        for bad in (dict(rank=1), dict(arm="incumbent"), dict(key="/CANARY"), dict(missing_timing="sess_a")):
            with mock.patch.object(rp, "discovery", side_effect=tamper):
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

    def test_score_all_verdict_pairs(self):
        rows = self.export()["rows"]
        labels = ("yes", "no", "uncertain")
        valid = [(r, w) for r in labels for w in labels if r == "yes" or w != "yes"]
        for left in valid:
            for right in valid:
                for path, vote in ((self.a, left), (self.b, right)):
                    verdicts = []
                    for row_id, entry in rows.items():
                        r, w = vote if entry["arm"] == "challenger" else ("yes", "yes")
                        verdicts.append(dict(row_id=row_id, real=r, worth_fixing=w))
                    rp.write_private(path, json.dumps(verdicts if path == self.a else verdicts[::-1]))
                code, out = run(*self.score, "--json")
                self.assertEqual(code, 0, out)
                report = json.loads(out)
                ch = report["arms"]["challenger"]
                category = {("yes", "yes"): "supported_real", ("no", "no"): "both_not_real"}.get(
                    (left[0], right[0]), "uncertain")
                self.assertEqual(ch[category], 1, (left, right))
                self.assertEqual(ch["supported_real"] + ch["both_not_real"] + ch["uncertain"], 1)
                self.assertEqual(ch["worth_fixing"], int(left == right == ("yes", "yes")))
                self.assertEqual(ch["exact_agreement"], int(left == right))
                self.assertEqual(ch["real_agreement"], int(left[0] == right[0]))
                self.assertEqual(ch["worth_fixing_agreement"], int(left[1] == right[1]))
                self.assertEqual(ch["gate_status"], "assessable")
                self.assertEqual(report["arms"]["incumbent"]["worth_fixing"], 4)
                self.assertEqual(report["overall"]["total"], 5)
                self.assertEqual(report["overall"]["supported_real"], 4 + ch["supported_real"])
                self.assertEqual(report["overall"]["uncertain"], ch["uncertain"])

    def test_score_refusals(self):
        rows = self.export()["rows"]
        good = [dict(row_id=k, real="yes", worth_fixing="yes") for k in rows]
        invalid = [good[:-1], good + good[:1], good + [dict(good[0], row_id="extra")]]
        for change in (dict(real="no"), dict(real="uncertain"), dict(real=True), dict(worth_fixing="maybe")):
            invalid.append([dict(good[0], **change)] + good[1:])
        for path, other in ((self.a, self.b), (self.b, self.a)):
            rp.write_private(other, json.dumps(good))
            for bad in invalid:
                rp.write_private(path, json.dumps(bad))
                self.assertEqual(run(*self.score)[0], 2)
            rp.write_private(path, json.dumps(good).replace('{', '{"row_id":"extra",', 1))
            self.assertEqual(run(*self.score)[0], 2)
        rp.write_private(self.b, json.dumps(good))
        self.assertEqual(run(*self.score)[0], 0)
        private = read(self.key)
        for field in ("source_packet", "blind_row", "packet_sha256", "arm"):
            key = json.loads(private)
            entry = key["rows"]["row_01"]
            if field in ("source_packet", "blind_row"):
                entry[field]["distinct_roots"] += 1
            elif field == "arm":
                entry[field] = "challenger" if entry[field] == "incumbent" else "incumbent"
            else:
                entry[field] = "0" * 64
            rp.write_private(self.key, json.dumps(key))
            self.assertEqual(run(*self.score)[0], 2)
        rp.write_private(self.key, private)
        rp.write_private(self.blind, read(self.blind) + " ")  # identical JSON, different bytes
        code, err = run(*self.score)
        self.assertEqual(code, 2)
        self.assertIn("SHA-256", err)

    def test_malformed_key_rows(self):
        key = self.export()
        for path in (self.a, self.b):
            rp.write_private(path, json.dumps([dict(row_id=k, real="yes", worth_fixing="yes") for k in key["rows"]]))
        original = json.dumps(key)
        for field in ("source_packet", "blind_row", "entry"):
            with self.subTest(field=field):
                key = json.loads(original)
                if field == "entry":
                    key["rows"]["row_01"] = []
                else:
                    key["rows"]["row_01"][field] = []
                rp.write_private(self.key, json.dumps(key))
                self.assertEqual(run(*self.score)[0], 2)

    def test_score_insufficient_coverage(self):
        for mode in ("unknown", "partial", "empty"):
            if mode == "unknown":
                key = self.export("--db", self.snap, "--cutoff", C.isoformat())
                self.assertTrue(key["arms"]["challenger"]["missing_fact_schema"])
                for row in json.loads(read(self.blind)):
                    self.assertEqual(row["fact_counts"]["unknown"], row["observations"])
            else:
                with contextlib.closing(sqlite3.connect(self.db)) as db:
                    db.executescript(f"UPDATE sources SET tool_calls_ver = {rp.TOOL_CALLS_SCHEMA_VER - 1}" if mode == "partial" else
                                     f"UPDATE sources SET tool_calls_ver = {rp.TOOL_CALLS_SCHEMA_VER}; UPDATE tool_calls SET fact_bits = 2057")
                key = self.export()
            for path in (self.a, self.b):
                rp.write_private(path, json.dumps([dict(row_id=k, real="yes", worth_fixing="yes") for k in key["rows"]]))
            code, out = run(*self.score, "--json")
            self.assertEqual(code, 0, out)
            report = json.loads(out)
            ch = report["arms"]["challenger"]
            self.assertEqual(ch["evidence_status"], "observed" if mode == "empty" else mode)
            self.assertEqual(ch["total"], int(mode == "partial"))
            for summary in (report["overall"], ch):
                self.assertEqual(summary["gate_status"], "insufficient_evidence")
            self.assertIn("gate_status=insufficient_evidence", run(*self.score)[1])


if __name__ == "__main__":
    unittest.main()
