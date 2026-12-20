#!/bin/sh
# The core and the holder link no window code (docs/plans/background-core.md §10.2, "How the
# compiler enforces the boundary"). Odin already refuses a core file that uses a window name (no
# import cycles, `package main` can't be imported); this catches what it can't. Fails if a file
# in src/core/ or src/holder/, or in the pure packages they import (src/fsio, src/ghostty, src/zstd,
# src/sqlite, src/syntax, src/jsonguard, src/parsers, src/transcript, src/trust, src/corewire, src/updatesig, src/holderwire,
# src/uiir), tests too, and src/uilua (the Lua UI runtime, which the core never imports):
#   - imports anything but base:*, core:* (not core:sys/darwin/Foundation, the Obj-C bindings),
#     and the pure packages beside it: the core ../fsio, ../ghostty, ../syntax, ../zstd, ../sqlite, ../holderwire, ../updatesig,
#     ../jsonguard, ../parsers, ../transcript, ../trust, ../corewire, ../uiir; the holder ../holderwire, ../trust and
#     ../jsonguard; holderwire and uiir ../jsonguard; uilua ../uiir, ../jsonguard and ../lua_sandbox;
#     transcript ../fsio, ../zstd and ../jsonguard; the others none;
#   - has a foreign import other than system: libraries (so no build/dh_*.a, the Obj-C shims;
#     ghostty may link its vendored vendor/libghostty-vt, zstd the decoder scripts/build-zstd.sh
#     builds from vendor/zstd, build/zstd/libzstddec.a, sqlite SQLite scripts/build-sqlite.sh builds
#     from vendor/sqlite, build/sqlite/libsqlite3.a, syntax the vendored Tree-sitter archive build/ts.a);
#   - names a dh_ symbol in a foreign block (the shims' prefix);
#   - uses intrinsics.objc_* (under any import name) or an objc_* attribute (on one line or
#     across several).
#
# src/coremain (deckhand-core-serve) may import only ../core and ../holder besides base:*/core:*.
#
#   scripts/check-core-boundary.sh [ROOT]   ROOT: the tree to check (default: this one; the test,
#                                           tests/check-core-boundary-test.sh, passes a copy)
set -eu
ROOT=${1:-$(cd "$(dirname "$0")/.." && pwd)}
cd "$ROOT"

check_dir() { # folder, allowed relative imports, allowed non-system foreign imports (globs)
  dir=$1 allowed=$2 foreign=${3:-}
  [ -d "$dir" ] || return 0
  set -- "$dir"/*.odin
  [ -f "$1" ] || return 0
  # One pass over each folder, rather than running grep/sed/awk for each file/import.
  awk -v allowed="$allowed" -v foreign="$foreign" -v main="$( [ "$dir" = src/coremain ] && echo 1 || echo 0 )" '
    BEGIN { n_allowed = split(allowed, imports); n_foreign = split(foreign, libraries) }
    function report(n, msg) { print FILENAME ":" n ": " msg }
    function check_import(path,    i) {
      if (path ~ /^base:/) return
      if (path ~ /^core:/) {
        if (!main && path ~ /^core:sys\/darwin\/Foundation/) report(FNR, "imports " path " (Obj-C bindings)")
        return
      }
      for (i = 1; i <= n_allowed; i++) if (path == imports[i]) return
      report(FNR, "imports " path)
    }
    function check_libraries(line, n,    lib, i, ok) {
      while (match(line, /"[^"]+"/)) {
        lib = substr(line, RSTART + 1, RLENGTH - 2)
        line = substr(line, RSTART + RLENGTH)
        ok = lib ~ /^system:/
        for (i = 1; i <= n_foreign; i++) {
          if (lib == libraries[i] || (libraries[i] == "../../vendor/libghostty-vt/*" &&
              index(lib, "../../vendor/libghostty-vt/") == 1)) ok = 1
        }
        if (!ok) report(n, "foreign import " lib " (not a system: library)")
      }
    }
    FNR == 1 { lib_line = in_block = depth = 0 }
    /^[[:space:]]*import[[:space:]]/ {
      path = ""
      if (match($0, /"[^"]*"/)) path = substr($0, RSTART + 1, RLENGTH - 2)
      check_import(path)
    }
    main { next }
    lib_line {
      check_libraries($0, lib_line)
      if ($0 ~ /}/) lib_line = 0
    }
    /^[[:space:]]*foreign[[:space:]]+import/ {
      check_libraries($0, FNR)
      if ($0 ~ /{/ && $0 !~ /{.*}/) lib_line = FNR
    }
    !in_block && /^[[:space:]]*(@\([^)]*\)[[:space:]]*)*foreign([[:space:]]+[A-Za-z_][A-Za-z0-9_]*)?[[:space:]]*\{/ && !/foreign[[:space:]]+import/ {
      in_block = 1; depth = 0
    }
    in_block {
      line = $0; sub(/\/\/.*/, "", line)
      if (line ~ /(^|[^A-Za-z0-9_])dh_/) report(FNR, $0 " (a dh_ shim symbol)")
      depth += gsub(/\{/, "{", line) - gsub(/\}/, "}", line)
      if (depth <= 0) in_block = 0
    }
    /intrinsics\.objc_|[A-Za-z0-9_]\.objc_[A-Za-z0-9_]|(^|[^A-Za-z0-9_])objc_[a-z_]+\(|@\(objc_|@\([^)]*objc_|^[[:space:]]*objc_[A-Za-z0-9_]*[[:space:]]*=/ {
      report(FNR, $0 " (Obj-C)")
    }' "$@"
}

out=$(
  check_dir src/syntax "" "../../build/ts.a"
  check_dir src/fsio ""
  check_dir src/transcript "../fsio ../zstd ../jsonguard"
  check_dir src/core "../fsio ../syntax ../ghostty ../zstd ../sqlite ../holderwire ../updatesig ../jsonguard ../parsers ../transcript ../trust ../corewire ../uiir"
  check_dir src/holder "../holderwire ../trust ../jsonguard"
  check_dir src/ghostty "" "../../vendor/libghostty-vt/*"
  check_dir src/zstd "" "../../build/zstd/libzstddec.a"
  check_dir src/sqlite "" "../../build/sqlite/libsqlite3.a"
  check_dir src/jsonguard ""
  check_dir src/parsers ""
  check_dir src/trust ""
  check_dir src/corewire ""
  check_dir src/updatesig ""
  check_dir src/holderwire "../jsonguard"
  check_dir src/uiir "../jsonguard"
  # the Lua UI runtime (the window's local VM and deckhand-ui-host): never the core, never window
  # code; the core reaches it only over deckhand-ui-host's pipes (src/core/ui_supervisor.odin)
  check_dir src/uilua "../uiir ../jsonguard ../lua_sandbox"
  # deckhand-core-serve's headless main: the core and the holder only (its Obj-C shim is allowed)
  check_dir src/coremain "../core ../holder"
)
if [ -n "$out" ]; then
  printf '%s\n' "$out" | while IFS= read -r l; do echo "check-core-boundary: $l"; done
  echo "check-core-boundary: FAILED: src/core and src/holder must not link window code (docs/plans/background-core.md §10.2)"
  exit 1
fi
n=$(ls src/core/*.odin 2>/dev/null | wc -l | tr -d ' ')
h=$(ls src/holder/*.odin 2>/dev/null | wc -l | tr -d ' ')
echo "check-core-boundary: ok ($n core files, $h holder files)"
