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
import shutil
import sqlite3
import subprocess
import tempfile
import unittest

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
    return dt.datetime.fromtimestamp(t_ms / 1000, C.tzinfo).strftime("%Y-%m-%d")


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
                    "- [kind:fact] no record <!-- ^mem_ccc -->\n")
        with open(os.path.join(mem, "USER.md"), "w") as f:
            f.write("- unchanged since before <!-- ^mem_ddd -->\n")
        set_mtime(os.path.join(mem, "USER.md"), C - dt.timedelta(days=5))
        with open(os.path.join(mem, "changes.log"), "w") as f:
            f.write("2026-11-20T10:00:00.000Z pi:x MEMORY.md add - dated before\n"
                    "2026-12-03T10:00:00.000Z pi:x MEMORY.md add - added after\n")
        for d in ("2026-11-30", "2026-12-02"):
            with open(os.path.join(mem, "daily", f"{d}.md"), "w") as f:
                f.write(d)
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
        return dst

    def test_prepare_cuts_the_index(self):
        self.assertEqual(self.q("SELECT COUNT(*) FROM tool_calls WHERE ts_ms >= ?", C_MS)[0][0], 0)
        self.assertEqual(sorted(r[0] for r in self.q("SELECT session_id FROM sources")), ["sess_a", "sess_b", "sess_c", "sess_r", "sess_t"])
        self.assertEqual(self.q("SELECT COUNT(*) FROM chunks WHERE kind != 'transcript' OR body LIKE ?", f"%{TOKEN}%")[0][0], 0)
        self.assertEqual(self.q("SELECT COUNT(*) FROM tool_strings WHERE val LIKE ?", f"%{TOKEN}%")[0][0], 0)
        self.assertEqual(self.q("SELECT COUNT(*) FROM transcript_fts WHERE transcript_fts MATCH 'early'")[0][0], 5)
        self.assertEqual(self.q("SELECT MAX(size), MAX(inode) FROM sources")[0], (0, 0))
        self.assertEqual(self.q("SELECT COUNT(*) FROM meta WHERE key = 'tool_calls_last_prune_s'")[0][0], 0)
        self.assertEqual(os.stat(os.path.join(self.root, "index.db")).st_mode & 0o777, 0o600)
        self.assertEqual(os.stat(self.root).st_mode & 0o777, 0o700)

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

    def test_memory_and_files_as_they_were(self):
        mem = read(os.path.join(self.root, "memory", "MEMORY.md"))
        self.assertIn("dated before", mem)
        self.assertNotIn("added after", mem)
        self.assertNotIn("no record", mem)
        self.assertIn("unchanged since before", read(os.path.join(self.root, "memory", "USER.md")))
        self.assertEqual(os.listdir(os.path.join(self.root, "memory", "daily")), ["2026-11-30.md"])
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
        for sql in ("DELETE FROM sources", f"ATTACH DATABASE '{self.snap}' AS s"):
            code, out = run("evidence", "--root", self.root, "sql", sql)
            self.assertEqual(code, 2, out)
        code, out = run("evidence", "--root", self.root, "--path", "../", "grep", "x")
        self.assertIn("outside the replay root", out)
        os.symlink(self.tmp, os.path.join(self.root, "files", "escape"))
        try:
            code, out = run("evidence", "--root", self.root, "grep", "no record")
            self.assertEqual(out, "")
            code, out = run("evidence", "--root", self.root, "grep", "dated before")
            self.assertIn("memory/MEMORY.md:2:", out)
        finally:
            os.unlink(os.path.join(self.root, "files", "escape"))
        code, out = run("evidence", "--root", self.root, "git", "proj log --format=%s")
        self.assertEqual(out.split(), ["before", "old"])
        code, out = run("evidence", "--root", self.root, "git", "proj show --output=/tmp/x HEAD")
        self.assertIn("writes files", out)
        code, out = run("evidence", "--root", self.root, "session", "sess_r")
        self.assertIn("early words of sess_r", out)

    def test_rank_finds_problems_not_normal_work(self):
        cands = rp.rank(sqlite3.connect(os.path.join(self.root, "index.db")), C, 0)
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
        self.assertEqual(cands, rp.rank(sqlite3.connect(os.path.join(self.root, "index.db")), C, 0))

    def test_normal_work_list_is_minimal(self):
        self.assertEqual(len(rp.NORMAL_WORK), 3)
        self.assertEqual(rp.normal_work("bash:python3:exit_1"), "")
        self.assertEqual(rp.normal_work("bash:grep:exit_2"), "")
        self.assertNotEqual(rp.normal_work("bash:cat x > rg:exit_1"), "")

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
        res = rp.placebo(sqlite3.connect(self.snap), C.tzinfo, "err", 3, 2, 5, [])
        self.assertEqual((res["pre_days"], res["post_days"]), (3, 2))
        self.assertLessEqual(res["distinct_candidates"], res["samples"])
        self.assertEqual(rp.placebo(sqlite3.connect(self.snap), C.tzinfo, "slow", 60, 60, 5, [])["p50"], None)
        self.assertGreater(res["samples"], 0)
        self.assertLessEqual(res["p20"], res["p50"])
        self.assertLessEqual(res["p50"], res["p80"])
        treated = json.loads(read(self.cfg))["answer_key"]["items"]
        res2 = rp.placebo(sqlite3.connect(self.snap), C.tzinfo, "err", 3, 2, 5, treated)
        self.assertLess(res2["samples"], res["samples"])

    def test_dedup_predicate_matches_the_core(self):
        src = read(os.path.join(REPO, "src", "core", "tool_calls.odin"))
        m = re.search(r"TOOL_CALLS_DEDUP_PREDICATE_SQL :: `([^`]*)`", src)
        self.assertEqual(" ".join(m.group(1).split()), " ".join(rp.DEDUP_PREDICATE_SQL.split()))


if __name__ == "__main__":
    unittest.main()
