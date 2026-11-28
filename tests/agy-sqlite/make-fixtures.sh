#!/bin/sh
# How the SQLite fixtures here were made (python3's own sqlite3 module: a developer's tool for this
# script only; Deckhand never uses a system sqlite), for src/core/sqlite_test.odin. Run once when
# they were written; the tests read the committed files. The schema is the columns of agy 1.5.18's
# conversation_summaries.db that Deckhand may read (agy's own has more), plus an fts5 table as agy's.
# Usage: tests/agy-sqlite/make-fixtures.sh [OUTDIR]   (default: this folder)
set -eu
O=${1:-$(cd "$(dirname "$0")" && pwd)}
rm -f "$O/summaries.db"
python3 -I - "$O/summaries.db" <<'PY'
import sqlite3, sys
db = sqlite3.connect(sys.argv[1])
db.executescript("""
CREATE TABLE conversation_summaries (
  conversation_id TEXT PRIMARY KEY, title TEXT, last_modified_time TEXT, workspace_uris TEXT,
  status TEXT, parent_conversation_id TEXT, nesting_depth INTEGER, killed INTEGER, app_data_dir TEXT);
CREATE VIRTUAL TABLE conversation_summaries_fts USING fts5(title);
""")
rows = [
  ("6f1c2a5e-8d0b-4c1e-9a7f-1b2c3d4e5f60", "Fix the login bug", "2026-11-20 10:00:00.123456", '["file:///Users/x/proj"]', "CASCADE_RUN_STATUS_IDLE", None, 0, 0, "antigravity-acp"),
  ("0e9d8c7b-6a5f-4e3d-8c2b-1a0f9e8d7c6b", "Ünïcødé title ✓", "2026-11-21 09:30:00.000001", '["file:///Users/x/proj%20two"]', "CASCADE_RUN_STATUS_IDLE", None, 0, 0, "antigravity-acp"),
  ("11111111-2222-4333-8444-555555555555", None, "2026-11-22 08:00:00.000000", "[]", "CASCADE_RUN_STATUS_RUNNING", "6f1c2a5e-8d0b-4c1e-9a7f-1b2c3d4e5f60", 1, 0, "antigravity-acp"),
]
db.executemany("INSERT INTO conversation_summaries VALUES (?,?,?,?,?,?,?,?,?)", rows)
db.executemany("INSERT INTO conversation_summaries_fts(title) VALUES (?)", [(r[1] or "",) for r in rows])
db.commit()
db.execute("PRAGMA journal_mode=DELETE")
db.close()
PY
echo "wrote $O/summaries.db"
