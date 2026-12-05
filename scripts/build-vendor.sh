#!/bin/sh
# macOS vendored C/Obj-C libraries compiled into static archives and cached via
# scripts/cache-archive.sh: Sokol (Metal), Clay, Tree-sitter + grammars, and stb_truetype.
# Kept separate from build.sh so unrelated build/test edits do not invalidate the vendor cache.
# Usage: scripts/build-vendor.sh   (from anywhere, on macOS)
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
. scripts/cache-archive.sh

MACOS_MIN=${MACOSX_DEPLOYMENT_TARGET:-14.0}
export MACOSX_DEPLOYMENT_TARGET=$MACOS_MIN

case "$(uname -s)-$(uname -m)" in
  Darwin-arm64)  SOKOL_ARCH=arm64; arch=arm64 ;;
  Darwin-x86_64) SOKOL_ARCH=x64;   arch=x86_64 ;;
  *) echo "build-vendor: macOS only" >&2; exit 1 ;;
esac

mkdir -p build

# The Sokol bindings look for the archives in the submodule. Cache each one separately.
SDIR=vendor/sokol-odin/sokol
build_sokol() {
  clang -c -O2 -x objective-c -arch "$arch" -DNDEBUG -DIMPL -DSOKOL_METAL \
    "$SDIR/c/$src.c" -o "$2/$src.o"
  ar rcs "$1" "$2/$src.o"
}
for m in log:sokol_log gfx:sokol_gfx app:sokol_app glue:sokol_glue gl:sokol_gl time:sokol_time; do
  dir=${m%%:*}; src=${m##*:}
  cached_archive "$SDIR/$dir/${src}_macos_${SOKOL_ARCH}_metal_release.a" clang build_sokol \
    scripts/cache-archive.sh scripts/build-vendor.sh "$SDIR/c/$src.c" "$SDIR"/c/*.h
done

# clay (the layout library): built from the pinned vendor/clay/clay.h for MACOS_MIN into
# build/clay-odin/, next to a copy of the submodule's Odin bindings whose macOS foreign
# import points at it (the submodule's prebuilt macOS clay.a targets macOS 15). src/ imports
# build/clay-odin; the other OSes' paths point back into the submodule's prebuilt libraries.
CLAY=vendor/clay
CLAY_BIND=$CLAY/bindings/odin/clay-odin
build_clay() {
  clang -c -x c -O3 -fPIC -arch "$arch" -mmacosx-version-min=$MACOS_MIN -DCLAY_IMPLEMENTATION "$CLAY/clay.h" -o "$2/clay.o"
  ar rcs "$1" "$2/clay.o"
}
cached_archive build/clay-odin/clay.a clang build_clay scripts/cache-archive.sh scripts/build-vendor.sh "$CLAY/clay.h"
if [ ! -f build/clay-odin/clay.odin ] || [ $CLAY_BIND/clay.odin -nt build/clay-odin/clay.odin ] || [ scripts/build-vendor.sh -nt build/clay-odin/clay.odin ]; then
  sed -e 's|foreign import Clay "macos-arm64/clay.a"|foreign import Clay "clay.a"|' \
      -e 's|foreign import Clay "macos/clay.a"|foreign import Clay "clay.a"|' \
      -e 's|foreign import Clay "\([a-z]*/clay\.[a-z]*\)"|foreign import Clay "../../'"$CLAY_BIND"'/\1"|' \
      $CLAY_BIND/clay.odin > build/clay-odin/clay.odin.tmp
  # the bindings' import block changed upstream: update the rewrite above
  if [ "$(grep -c '^[[:space:]]*foreign import Clay "clay.a"$' build/clay-odin/clay.odin.tmp)" != 2 ] ||
     [ "$(grep -c '^[[:space:]]*foreign import Clay ' build/clay-odin/clay.odin.tmp)" != 5 ]; then
    echo "build-vendor: $CLAY_BIND/clay.odin's foreign imports are not the expected five; update the clay step"
    exit 1
  fi
  mv build/clay-odin/clay.odin.tmp build/clay-odin/clay.odin
fi

# Tree-sitter and the editor's grammars (vendor/tree-sitter, src/editor_syntax.odin).
TS=vendor/tree-sitter
build_ts() {
  archive=$1 objs=$2
  ts_cc() { clang -c -O2 -w "$@"; }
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
  if [ "$(sysctl -n hw.logicalcpu)" -lt 6 ]; then ts_jobs=3; fi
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
cached_archive build/ts.a clang build_ts scripts/cache-archive.sh scripts/build-vendor.sh "@tree:$TS"

# stb_truetype (the text backend on other OSes; src/text_stb.odin).
STB=$(odin root)/vendor/stb/src
build_stb() {
  clang -c -O2 "$STB/stb_truetype.c" -o "$2/stb_truetype.o"
  ar rcs "$1" "$2/stb_truetype.o"
}
cached_archive build/stb_truetype.a clang build_stb scripts/cache-archive.sh scripts/build-vendor.sh "$STB/stb_truetype.c" "$STB/stb_truetype.h"
