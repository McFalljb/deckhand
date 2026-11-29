#!/bin/sh
# The vendored zstd decoder (vendor/zstd/zstddeclib.c, zstd's single-file decoder: vendor/zstd/VERSION)
# compiled into build/zstd/libzstddec.a, which src/zstd links (the core reads Codex's compressed
# rollouts with it: src/core/codex_disk.odin). Content-addressed by source, build recipe and toolchain.
# Run by build.sh, tests/unit.py, scripts/pack-linux.sh and CI's linux job before anything that
# links the core; `odin check` does not need it.
#   macOS: clang for MACOSX_DEPLOYMENT_TARGET (build.sh's 14.0 when unset)
#   Linux: cc (CC), position independent
# Usage: scripts/build-zstd.sh   (from anywhere)
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
SRC=vendor/zstd/zstddeclib.c
OUT=build/zstd/libzstddec.a
. scripts/cache-archive.sh
case "$(uname -s)" in
  Darwin) cc=clang; flags="-mmacosx-version-min=${MACOSX_DEPLOYMENT_TARGET:-14.0}" ;;
  *) cc=${CC:-cc}; flags=-fPIC ;;
esac
build_archive() {
  $cc -c -O2 -w $flags "$SRC" -o "$2/zstddeclib.o"
  ar rcs "$1" "$2/zstddeclib.o"
}
cached_archive "$OUT" "$cc" build_archive scripts/cache-archive.sh scripts/build-zstd.sh "$SRC"
