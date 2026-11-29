#!/bin/sh
# The vendored Lua 5.4.7 C library (vendor/lua/*.c: vendor/lua/VERSION) compiled into
# build/lua/liblua.a, which src/lua_sandbox links: `deckhand do <file.lua>` runs sandboxed
# Lua 5.4 scripts with it. Never the system's liblua; no readline, no dlopen (LUA_USE_DLOPEN
# is NOT set). Content-addressed by source, build recipe and toolchain.
# Run by build.sh, tests/unit.py, scripts/pack-linux.sh and CI's linux job before anything
# that links src/lua_sandbox; `odin check` does not need it.
#   macOS: clang for MACOSX_DEPLOYMENT_TARGET (build.sh's 14.0 when unset)
#   Linux: cc (CC), position independent
# Usage: scripts/build-lua.sh   (from anywhere)
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
OUT=build/lua/liblua.a
. scripts/cache-archive.sh
DEFS="-DLUA_USE_POSIX"
case "$(uname -s)" in
  Darwin) cc=clang; flags="-mmacosx-version-min=${MACOSX_DEPLOYMENT_TARGET:-14.0}" ;;
  *) cc=${CC:-cc}; flags=-fPIC ;;
esac
build_archive() {
  for f in vendor/lua/*.c; do
    base=$(basename "$f" .c)
    $cc -c -O2 -w $flags $DEFS -Ivendor/lua "$f" -o "$2/$base.o"
  done
  ar rcs "$1" "$2"/*.o
}
# shellcheck disable=SC2046
cached_archive "$OUT" "$cc" build_archive scripts/cache-archive.sh scripts/build-lua.sh \
  $(find vendor/lua -maxdepth 1 -type f \( -name '*.c' -o -name '*.h' \) | LC_ALL=C sort)
