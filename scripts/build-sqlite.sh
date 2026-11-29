#!/bin/sh
# The vendored SQLite (vendor/sqlite/sqlite3.c, the amalgamation: vendor/sqlite/VERSION) compiled
# into build/sqlite/libsqlite3.a, which src/sqlite links: the core reads Antigravity's conversation
# list (agy's conversation_summaries.db) with it, read only. Never the system's libsqlite3. Content-addressed
# by source, build recipe and toolchain. Run by build.sh, tests/unit.py, scripts/pack-linux.sh
# and CI's linux job before anything that links the core; `odin check` does not need it.
#   macOS: clang for MACOSX_DEPLOYMENT_TARGET (build.sh's 14.0 when unset)
#   Linux: cc (CC), position independent
# What is left out (Deckhand only reads): extensions (no load_extension), the deprecated API, shared
# cache, double-quoted strings as literals, FTS5 (agy's search table: only conversation_summaries is
# read, and a table whose module is missing fails only when it is used); threads safe, URIs on.
# Usage: scripts/build-sqlite.sh   (from anywhere)
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
SRC=vendor/sqlite/sqlite3.c
OUT=build/sqlite/libsqlite3.a
. scripts/cache-archive.sh
DEFS="-DSQLITE_THREADSAFE=1 -DSQLITE_USE_URI=1 -DSQLITE_OMIT_LOAD_EXTENSION=1 -DSQLITE_OMIT_DEPRECATED=1 -DSQLITE_OMIT_SHARED_CACHE=1 -DSQLITE_DQS=0 -DSQLITE_DEFAULT_MEMSTATUS=0 -DSQLITE_LIKE_DOESNT_MATCH_BLOBS=1"
case "$(uname -s)" in
  Darwin) cc=clang; flags="-mmacosx-version-min=${MACOSX_DEPLOYMENT_TARGET:-14.0}" ;;
  *) cc=${CC:-cc}; flags=-fPIC ;;
esac
build_archive() {
  $cc -c -O2 -w $flags $DEFS "$SRC" -o "$2/sqlite3.o"
  ar rcs "$1" "$2/sqlite3.o"
}
cached_archive "$OUT" "$cc" build_archive scripts/cache-archive.sh scripts/build-sqlite.sh "$SRC" vendor/sqlite/sqlite3.h
