#!/bin/sh
# The vendored parser and all editor grammars, shared by the window and the
# headless core. Usage: scripts/build-tree-sitter.sh (from anywhere).
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
. scripts/cache-archive.sh
case "$(uname -s)" in
  Darwin) cc=clang; flags="-mmacosx-version-min=${MACOSX_DEPLOYMENT_TARGET:-14.0}"; cpus=$(sysctl -n hw.logicalcpu) ;;
  *) cc=${CC:-cc}; flags=-fPIC; cpus=$(getconf _NPROCESSORS_ONLN) ;;
esac
TS=vendor/tree-sitter
build_ts() {
  archive=$1 objs=$2
  ts_cc() { $cc -c -O2 -w $flags "$@"; }
  ts_wait() {
    status=0
    for pid in $pids; do wait "$pid" || status=1; done
    pids= n_jobs=0
    return "$status"
  }
  ts_start() {
    ts_cc "$@" &
    pids="$pids $!"; n_jobs=$((n_jobs + 1))
    if [ "$n_jobs" -ge "$ts_jobs" ]; then ts_wait; fi
  }
  ts_jobs=6
  if [ "$cpus" -lt 6 ]; then ts_jobs=3; fi
  pids= n_jobs=0
  ts_start -I"$TS/lib/include" -I"$TS/lib/src" "$TS/lib/src/lib.c" -o "$objs/lib.o"
  for g in "$TS"/grammars/*/; do
    n=$(basename "$g"); [ "$n" = common ] && continue
    ts_start -I"$g/src" "$g/src/parser.c" -o "$objs/$n-parser.o"
    if [ -f "$g/src/scanner.c" ]; then ts_start -I"$g/src" "$g/src/scanner.c" -o "$objs/$n-scanner.o"; fi
  done
  ts_wait
  ar rcs "$archive" "$objs"/*.o
}
cached_archive build/ts.a "$cc" build_ts scripts/cache-archive.sh scripts/build-tree-sitter.sh "@tree:$TS"
