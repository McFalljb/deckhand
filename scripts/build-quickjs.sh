#!/bin/sh
# The vendored QuickJS-NG engine (vendor/quickjs-ng: its VERSION lists our patches) and the sandbox's
# C half (src/js_sandbox/guard.c) compiled into build/libquickjs.a, which src/js_sandbox links:
# `deckhand do <file.js>` and deckhand-mod-host run sandboxed JavaScript with it. The language only:
# no os or std module (quickjs-libc.c is not vendored). Its asserts stay on. Content-addressed by
# source, build recipe and toolchain.
# Run by build.sh, tests/unit.py, scripts/pack-linux.sh and CI's linux jobs before anything that
# links src/js_sandbox; `odin check` does not need it.
#   macOS: clang for MACOSX_DEPLOYMENT_TARGET (build.sh's 14.0 when unset)
#   Linux: cc (CC), position independent
# Usage: scripts/build-quickjs.sh   (from anywhere)
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
OUT=build/libquickjs.a
. scripts/cache-archive.sh
case "$(uname -s)" in
  Darwin) cc=clang; flags="-mmacosx-version-min=${MACOSX_DEPLOYMENT_TARGET:-14.0}" ;;
  *) cc=${CC:-cc}; flags="-fPIC -D_GNU_SOURCE" ;;
esac
build_archive() {
  for f in vendor/quickjs-ng/*.c src/js_sandbox/guard.c; do
    base=$(basename "$f" .c)
    # -funsigned-char, -fwrapv and no strict aliasing: upstream's own build flags and assumptions
    $cc -c -O2 -w -std=gnu11 -funsigned-char -fwrapv -fno-strict-aliasing $flags -Ivendor/quickjs-ng "$f" -o "$2/$base.o"
  done
  ar rcs "$1" "$2"/*.o
}
# shellcheck disable=SC2046
cached_archive "$OUT" "$cc" build_archive scripts/cache-archive.sh scripts/build-quickjs.sh src/js_sandbox/guard.c \
  $(find vendor/quickjs-ng -maxdepth 1 -type f \( -name '*.c' -o -name '*.h' \) | LC_ALL=C sort)
