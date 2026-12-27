#!/bin/sh
# Writes v1.txt beside it: which lines v1's own code reads of made-up timelines, and which block it sums up next. Nobody runs it again
# unless the table is to have other timelines in it: v1 doesn't change any more.
#
#     make.sh V1 ODIN      V1: v1's source at v0.32.3, with its build/sqlite made. ODIN: the compiler that it was built with.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
V1=$1 ODIN=$2
W=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$W"' EXIT
mkdir -p "$W/src/sqlite" "$W/src/tree" "$W/build/sqlite"
cp "$V1/src/sqlite/sqlite.odin" "$W/src/sqlite/"
cp "$V1/build/sqlite/libsqlite3.a" "$W/build/sqlite/"
cp "$HERE/table.odin" "$W/src/tree/"
{
    printf 'package main\nimport "core:encoding/json"\nimport "core:fmt"\nimport "core:slice"\nimport "core:strings"\nimport sq "../sqlite"\n'
    for name in Tree_Value tree_stmt tree_exec tree_int memory_tree_size Memory_Tree_Line memory_tree_line memory_tree_children memory_tree_read_cover memory_tree_next_nap; do
        awk -v name="$name" '$1 == name && $2 == "::" { on = 1 } on { print } on && (/^}/ || /}$/ && $1 == name) { exit }' "$V1/src/core/memory_tree.odin"
    done
} > "$W/src/tree/v1.odin"
"$ODIN" run "$W/src/tree" -out:"$W/table" -- "$W/db" > "$W/v1.txt"
mv "$W/v1.txt" "$HERE/v1.txt"
