#!/bin/sh
# Build Deckhand. macOS only for now.
#   ./build.sh          release build -> build/deckhand
#   ./build.sh debug    debug build
#   ./build.sh run      release build, then run
#   ./build.sh test     binding tests (tests/), command-layer tests (src/core/*_test.odin) and the
#                       window's (src/*_test.odin), the core boundary (scripts/check-core-boundary.sh),
#                       the holder's, wires' and trust rules' tests (src/holder, src/holderwire, src/corewire,
#                       src/trust),
#                       and the fake app for app tabs (build/fake-app, tests/fake-app/); TEST_JOBS bounds build/check jobs
#   ./build.sh scenes [ARGS]   build, then the test-mode scenes (tests/scenes.py ARGS; e.g.
#                       --changed, --all, NAME...): docs/TESTING.md
# With CEF (default on macOS arm64): build/Deckhand.app (the framework and the five
# helper apps, signed with DECKHAND_SIGN_IDENTITY: scripts/sign.sh) and build/deckhand, a wrapper that execs the app's
# binary, so `build/deckhand ARGS` works as before (build/pi-desk is the same wrapper,
# for older scripts). DECKHAND_NO_CEF=1: the bare binary at build/deckhand (and a
# build/pi-desk link to it), no browser (docs/BROWSER.md §1.5).
# DECKHAND_RELEASE=1 (scripts/release.sh): the release or debug build without the test hooks
# (-define:DECKHAND_TEST_HOOKS=false, src/core/test_hooks.odin): no test mode, no DECKHAND_* overrides,
# no --print-token. Scenes need the hooks: build again without it before running them.
# Needs: odin, clang (Xcode command line tools). Does NOT need Zig: libghostty-vt
# comes prebuilt from vendor/libghostty-vt/ (see scripts/build-ghostty.sh). The zstd decoder the
# core links (src/zstd) is compiled from vendor/zstd/ into build/zstd/ (scripts/build-zstd.sh), and
# SQLite (src/sqlite, read only) from vendor/sqlite/ into build/sqlite/ (scripts/build-sqlite.sh).
set -eu
ROOT=$(cd "$(dirname "$0")" && pwd)
cd "$ROOT"
# code signing (DECKHAND_SIGN_IDENTITY, default the self-signed "Deckhand Self-Signed"; ad hoc with a
# warning when it is not in the keychain): scripts/sign.sh, docs/DEVELOPING.md "Code signing"
. scripts/sign.sh
. scripts/cache-archive.sh
MODE=${1:-release}
# the scenes: tests/scenes.py builds (./build.sh, ./build.sh fake-app) and runs them
if [ "$MODE" = scenes ]; then shift; exec python3 tests/scenes.py "$@"; fi
# minimum macOS: 14 (libghostty-vt and the CEF framework target 13; current Chromium needs 12).
# check_link_minos below fails the build on any linked object or bundled file newer than this.
MACOS_MIN=14.0
export MACOSX_DEPLOYMENT_TARGET=$MACOS_MIN

case "$(uname -s)-$(uname -m)" in
  Darwin-arm64)  GHOSTTY_TARGET=aarch64-macos; SOKOL_ARCH=arm64 ;;
  Darwin-x86_64) GHOSTTY_TARGET=x86_64-macos;  SOKOL_ARCH=x64 ;;
  *) echo "Deckhand: only macOS is wired up so far"; exit 1 ;;
esac

mkdir -p build

# app tabs' frame channel (Mach + IOSurface + Metal; docs/ENGINE-BRIDGE.md §2)
build_frames() {
  if [ ! -f build/dh_frames.a ] || [ src/native/frames_macos.m -nt build/dh_frames.a ]; then
    clang -c -O2 -Wall -fobjc-arc src/native/frames_macos.m -o build/dh_frames.o
    ar rcs build/dh_frames.a build/dh_frames.o
  fi
}

# fake-app only links the frame channel and its renderer: don't prepare the app or its web client.
# the fake app for app-tab scenes (tests/fake-app/): test builds only
build_fake_render() {
  if [ ! -f build/fake_render.a ] || [ tests/fake-app/render_macos.m -nt build/fake_render.a ]; then
    clang -c -O2 -Wall -fobjc-arc tests/fake-app/render_macos.m -o build/fake_render.o
    ar rcs build/fake_render.a build/fake_render.o
  fi
}
build_fake_app() {
  build_fake_render
  check_link_minos tests/fake-app
  odin build tests/fake-app -out:build/fake-app -minimum-os-version:$MACOS_MIN
}

# every native object linked into a build (the foreign imports, as Odin passes them to
# the linker) must target MACOS_MIN or older: scripts/check-minos.sh lists the ones that
# don't. Checked before linking, so a failure leaves the last good binary. Odin's own
# objects are built for MACOS_MIN (-minimum-os-version).
check_link_minos() { # odin build args (package and defines)
  # a package that doesn't compile is left to the build itself to report
  pkg=${1##*/}
  flags=$(odin build "$@" -out:build/.minos-probe-"$pkg" -minimum-os-version:$MACOS_MIN -print-linker-flags 2>/dev/null) || return 0
  set --
  for f in $(printf '%s\n' "$flags" | grep -oE '"[^"]+\.(a|o|dylib)"' | tr -d '"'); do
    if [ -e "$f" ]; then set -- "$@" "$f"; fi # Odin's own objects are not written yet
  done
  if [ $# = 0 ]; then echo "check-minos: found no link inputs"; exit 1; fi
  scripts/check-minos.sh $MACOS_MIN "$@"
}
if [ "$MODE" = fake-app ]; then
  if [ "${DECKHAND_RELEASE:-0}" = 1 ]; then
    echo "build.sh: DECKHAND_RELEASE=1 is for release builds, not $MODE"
    exit 1
  fi
  build_frames
  build_fake_app
  exit 0
fi

GHOSTTY_LIB="vendor/libghostty-vt/$GHOSTTY_TARGET/lib/libghostty-vt.a"
if [ ! -f "$GHOSTTY_LIB" ]; then
  echo "missing $GHOSTTY_LIB: run scripts/build-ghostty.sh $GHOSTTY_TARGET (needs toolchain/ Zig)"
  exit 1
fi

if [ ! -f vendor/sokol-odin/sokol/app/app.odin ]; then
  git submodule update --init vendor/sokol-odin vendor/clay
fi

# the zstd decoder (vendor/zstd/zstddeclib.c) the core links, for MACOS_MIN: build/zstd/libzstddec.a
scripts/build-zstd.sh
# SQLite (vendor/sqlite/sqlite3.c) the core links, read only, for MACOS_MIN: build/sqlite/libsqlite3.a
scripts/build-sqlite.sh
# Lua 5.4.7 (vendor/lua/*.c) for `deckhand do` (src/lua_sandbox), for MACOS_MIN: build/lua/liblua.a
scripts/build-lua.sh

# The Sokol bindings look for the archives in the submodule. Cache each one separately.
SDIR=vendor/sokol-odin/sokol
arch=$SOKOL_ARCH; [ "$arch" = x64 ] && arch=x86_64
build_sokol() {
  clang -c -O2 -x objective-c -arch "$arch" -DNDEBUG -DIMPL -DSOKOL_METAL \
    "$SDIR/c/$src.c" -o "$2/$src.o"
  ar rcs "$1" "$2/$src.o"
}
for m in log:sokol_log gfx:sokol_gfx app:sokol_app glue:sokol_glue gl:sokol_gl time:sokol_time; do
  dir=${m%%:*}; src=${m##*:}
  cached_archive "$SDIR/$dir/${src}_macos_${SOKOL_ARCH}_metal_release.a" clang build_sokol \
    scripts/cache-archive.sh build.sh "$SDIR/c/$src.c" "$SDIR"/c/*.h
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
cached_archive build/clay-odin/clay.a clang build_clay scripts/cache-archive.sh build.sh "$CLAY/clay.h"
if [ ! -f build/clay-odin/clay.odin ] || [ $CLAY_BIND/clay.odin -nt build/clay-odin/clay.odin ] || [ build.sh -nt build/clay-odin/clay.odin ]; then
  sed -e 's|foreign import Clay "macos-arm64/clay.a"|foreign import Clay "clay.a"|' \
      -e 's|foreign import Clay "macos/clay.a"|foreign import Clay "clay.a"|' \
      -e 's|foreign import Clay "\([a-z]*/clay\.[a-z]*\)"|foreign import Clay "../../'"$CLAY_BIND"'/\1"|' \
      $CLAY_BIND/clay.odin > build/clay-odin/clay.odin.tmp
  # the bindings' import block changed upstream: update the rewrite above
  if [ "$(grep -c '^[[:space:]]*foreign import Clay "clay.a"$' build/clay-odin/clay.odin.tmp)" != 2 ] ||
     [ "$(grep -c '^[[:space:]]*foreign import Clay ' build/clay-odin/clay.odin.tmp)" != 5 ]; then
    echo "build.sh: $CLAY_BIND/clay.odin's foreign imports are not the expected five; update the clay step"
    exit 1
  fi
  mv build/clay-odin/clay.odin.tmp build/clay-odin/clay.odin
fi

# text backend (macOS: CoreText + CoreGraphics), rebuilt when its source changes
if [ ! -f build/dh_text.a ] || [ src/native/text_coretext.c -nt build/dh_text.a ]; then
  clang -c -O2 -Wall src/native/text_coretext.c -o build/dh_text.o
  ar rcs build/dh_text.a build/dh_text.o
fi

# window pieces sokol lacks (macOS: title bar, input methods, window drag, the menu bar)
if [ ! -f build/dh_platform.a ] || [ src/native/platform_macos.m -nt build/dh_platform.a ] || [ src/native/menubar_macos.m -nt build/dh_platform.a ]; then
  clang -c -O2 -Wall -fobjc-arc src/native/platform_macos.m -o build/dh_platform.o
  clang -c -O2 -Wall -fobjc-arc src/native/menubar_macos.m -o build/dh_menubar.o
  rm -f build/dh_platform.a
  ar rcs build/dh_platform.a build/dh_platform.o build/dh_menubar.o
fi

# a Files drag out of the window: AppKit's drag session (macOS; src/files_drag_out_darwin.odin); its
# test hook a member of its own (only builds with test hooks call it, so only they link it)
if [ ! -f build/dh_dragout.a ] || [ src/native/dragout_macos.m -nt build/dh_dragout.a ] || [ src/native/dragout_test_macos.m -nt build/dh_dragout.a ]; then
  clang -c -O2 -Wall -fobjc-arc src/native/dragout_macos.m -o build/dh_dragout.o
  clang -c -O2 -Wall -fobjc-arc src/native/dragout_test_macos.m -o build/dh_dragout_test.o
  rm -f build/dh_dragout.a
  ar rcs build/dh_dragout.a build/dh_dragout.o build/dh_dragout_test.o
fi

# editor and file-system model: FSEvents watcher, Trash, Finder (macOS)
if [ ! -f build/dh_editor.a ] || [ src/native/editor_macos.m -nt build/dh_editor.a ]; then
  clang -c -O2 -Wall -fobjc-arc src/native/editor_macos.m -o build/dh_editor.o
  ar rcs build/dh_editor.a build/dh_editor.o
fi

build_frames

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
# Vendored paths are fixed and have no whitespace. The sorted file list makes deletions invalidate too.
# shellcheck disable=SC2046
cached_archive build/ts.a clang build_ts scripts/cache-archive.sh build.sh \
  $(find "$TS" -type f \( -name '*.c' -o -name '*.h' \) | LC_ALL=C sort)

# stb_truetype (the text backend on other OSes; src/text_stb.odin).
STB=$(odin root)/vendor/stb/src
build_stb() {
  clang -c -O2 "$STB/stb_truetype.c" -o "$2/stb_truetype.o"
  ar rcs "$1" "$2/stb_truetype.o"
}
cached_archive build/stb_truetype.a clang build_stb scripts/cache-archive.sh build.sh "$STB/stb_truetype.c" "$STB/stb_truetype.h"

# CEF (docs/BROWSER.md §1.5, §1.6): the pinned distribution (scripts/fetch-cef.sh),
# the shim (src/native/cef_macos.m) and the helper (src/native/cef_helper.c),
# against CEF's C API headers only: no C++ wrapper, no CMake.
CEF_API_VERSION=15600 # the C API version the shim and helper are written against
WITH_CEF=0
if [ "${DECKHAND_NO_CEF:-0}" != 1 ] && [ "$MODE" != test ]; then
  case "$(uname -m)" in
    arm64) WITH_CEF=1 ;;
    *) echo "Deckhand: CEF is wired up for arm64 only so far; building without it" ;;
  esac
fi
OUT=build/deckhand
OPT=-o:speed
if [ "$MODE" = debug ]; then OPT=-o:none; fi
DEFINES=""
if [ "${DECKHAND_RELEASE:-0}" = 1 ]; then
  [ "$MODE" = test ] && { echo "build.sh: DECKHAND_RELEASE=1 is for release builds, not $MODE"; exit 1; }
  DEFINES="-define:DECKHAND_TEST_HOOKS=false -define:DECKHAND_WEB_REQUIRED=true"
  export DECKHAND_WEB_REQUIRED=1 # scripts/build-web.sh: no Node is an error, not a placeholder
fi
# the browser client (web/, docs/PROTOCOL.md §5b) into web/dist/, which the core embeds
scripts/build-web.sh
if [ $WITH_CEF = 1 ]; then
  CEF=$(scripts/fetch-cef.sh)
  CEF_CFLAGS="-O2 -Wall -DCEF_API_VERSION=$CEF_API_VERSION"
  # a release shim has no DECKHAND_CEF_SPARE or DECKHAND_CEF_NETLOG (src/core/test_hooks.odin);
  # build/dh_cef.mode says which one build/dh_cef.a is
  CEF_MODE=dev CEF_SHIM_FLAGS=$CEF_CFLAGS
  if [ "${DECKHAND_RELEASE:-0}" = 1 ]; then CEF_MODE=release CEF_SHIM_FLAGS="$CEF_CFLAGS -DDH_RELEASE=1"; fi
  if [ ! -f build/dh_cef.a ] || [ "$(cat build/dh_cef.mode 2>/dev/null)" != $CEF_MODE ] || [ src/native/cef_macos.m -nt build/dh_cef.a ] || [ src/native/cef_polish.inc -nt build/dh_cef.a ] || [ src/native/cef_polish_pure.h -nt build/dh_cef.a ] || [ vendor/cef/VERSION -nt build/dh_cef.a ]; then
    clang -c $CEF_SHIM_FLAGS -I"$CEF" -fobjc-arc src/native/cef_macos.m -o build/dh_cef.o
    rm -f build/dh_cef.a
    ar rcs build/dh_cef.a build/dh_cef.o
    echo $CEF_MODE > build/dh_cef.mode
  fi
  if [ ! -f build/cef_helper ] || [ src/native/cef_helper.c -nt build/cef_helper ] || [ vendor/cef/VERSION -nt build/cef_helper ]; then
    clang $CEF_CFLAGS -I"$CEF" src/native/cef_helper.c -o build/cef_helper
  fi
  OUT=build/Deckhand.app/Contents/MacOS/Deckhand
  DEFINES="$DEFINES -define:DECKHAND_CEF=true"
  mkdir -p build/Deckhand.app/Contents/MacOS
  # build/deckhand (the wrapper, or a bare binary from a DECKHAND_NO_CEF build) stays until
  # bundle-app.sh rewrites it: a failed compile leaves the last working command in place
fi
# supervised sandboxed Lua mod host (src/core/mod_host.odin): built for both app builds and `./build.sh test`
build_mod_host() {
  rm -f build/.deckhand-mod-host.new
  odin build tools/deckhand-mod-host -out:build/.deckhand-mod-host.new $OPT -minimum-os-version:$MACOS_MIN
  mv -f build/.deckhand-mod-host.new build/deckhand-mod-host
}
# Claude Code tabs (src/core/claude.odin, docs/CLAUDE-TABS.md): the deckhand CLI the plugin's bin/deckhand
# (and its alias bin/pi-desk) runs (tools/deckhand-cli; from src/ only src/jsonguard, which imports only core), and the plugin itself next to the binary
# (build/claude-code; bundle-app.sh copies both into the app)
build_claude() {
  odin build tools/deckhand-cli -out:build/deckhand-cli $OPT -minimum-os-version:$MACOS_MIN
  build_mod_host
  rm -rf build/claude-code build/copilot
  cp -R integrations/claude-code build/claude-code
  cp -R integrations/copilot build/copilot
  build_pi
}
# pi tabs (src/core/pi_integration.odin, docs/HARNESSES.md): Deckhand's pi integration, loaded per tab
# with `pi -e`, next to the binary (build/pi; bundle-app.sh copies it into the app). Its tests stay
# behind: only what pi loads ships.
build_pi() {
  rm -rf build/pi
  mkdir -p build/pi
  cp -R integrations/pi/extensions integrations/pi/lib integrations/pi/skills integrations/pi/prompts integrations/pi/rules build/pi/
  cp integrations/pi/extensions.json integrations/pi/package.json integrations/pi/README.md build/pi/
}

# the session holder (src/holder, docs/plans/background-core.md §3): build/deckhand-core, and the
# separate core (src/coremain, §10.3 M4-C): build/deckhand-core-serve; signed
# (scripts/sign.sh) with its own identifier (bundle-app.sh copies it into the app). Links libSystem, and
# Security and CoreFoundation (an upgrade checks the new image's code: src/trust/code_darwin.odin).
# Built and signed beside it, then renamed in: a holder running build/deckhand-core (a scene's)
# keeps its file (a signed binary changed in place is killed at its next page-in).
build_core() {
  rm -f build/.deckhand-core.new build/.deckhand-core-serve.new
  odin build src/holder -out:build/.deckhand-core.new $OPT -minimum-os-version:$MACOS_MIN
  # the separate core (src/coremain: `deckhand-core-serve serve`, the core package headless; its
  # own executable: see src/coremain/main.odin), with its Obj-C shim (App Nap, the Trash), which
  # is linked only here, never into src/core
  if [ ! -f build/dh_coremain.a ] || [ src/coremain/core_macos.m -nt build/dh_coremain.a ]; then
    clang -c -O2 -Wall -fobjc-arc -mmacosx-version-min=$MACOS_MIN src/coremain/core_macos.m -o build/dh_coremain.o
    rm -f build/dh_coremain.a
    ar rcs build/dh_coremain.a build/dh_coremain.o
  fi
  odin build src/coremain -out:build/.deckhand-core-serve.new $OPT -minimum-os-version:$MACOS_MIN $DEFINES
  sign_resolve
  sign_code -i dev.deckhand.core build/.deckhand-core.new
  sign_code -i dev.deckhand.core build/.deckhand-core-serve.new
  mv -f build/.deckhand-core.new build/deckhand-core
  mv -f build/.deckhand-core-serve.new build/deckhand-core-serve
}
# test builds only: the holder with its test hooks (src/holder/keeper.odin) for the re-exec tests,
# and the same binary signed with another identifier (the swapped binary they must refuse); ad hoc,
# so CI and every Mac test the same thing (the checks look at the identifier, not the signer)
build_core_hooks() {
  rm -f build/.deckhand-core-hooks.new build/.deckhand-core-swapped.new
  odin build src/holder -out:build/.deckhand-core-hooks.new -define:DECKHAND_TEST_HOOKS=true -minimum-os-version:$MACOS_MIN
  codesign -f -s - -i dev.deckhand.core build/.deckhand-core-hooks.new 2>/dev/null
  cp build/.deckhand-core-hooks.new build/.deckhand-core-swapped.new
  codesign -f -s - -i dev.deckhand.swapped build/.deckhand-core-swapped.new 2>/dev/null
  mv -f build/.deckhand-core-hooks.new build/deckhand-core-hooks
  mv -f build/.deckhand-core-swapped.new build/deckhand-core-swapped
}

# The test jobs have separate logs and outputs. Within a job, dependencies stay serial (ABI
# fixture before binding tests, signed hooks before holder tests, guard tests after their guards).
# On failure print the job's log immediately, drain the already running siblings, start no more.
test_start() {
  name=$1; shift
  log="build/test/$name.log"
  (
    trap 'status=$?; if [ "$status" -ne 0 ]; then printf "\n=== %s FAILED (%s) ===\n" "$name" "$log" >&3; cat "$log" >&3; fi' EXIT
    "$@"
  ) 3>&2 >"$log" 2>&1 &
  test_pids="$test_pids $!:$name"
  test_count=$((test_count + 1))
  if [ "$test_count" -ge "$TEST_JOBS" ]; then test_wait; fi
}
test_wait() {
  result=0
  for job in $test_pids; do
    name=${job#*:}
    if wait "${job%%:*}"; then
      printf '\n=== %s (build/test/%s.log) ===\n' "$name" "$name"
      cat "build/test/$name.log"
    else
      result=1
    fi
  done
  test_count=0 test_pids=
  return "$result"
}
test_stop() {
  code=$1
  trap - INT TERM HUP
  for job in $test_pids; do
    pid=${job%%:*}
    pkill -TERM -P "$pid" 2>/dev/null || true
    kill -TERM "$pid" 2>/dev/null || true
  done
  exit "$code"
}

test_bindings() {
  clang -Ivendor/libghostty-vt/include tests/abi_sizes.c -o build/abi_sizes
  build/abi_sizes > build/abi_sizes.txt
  # the CEF shim's popup slot matcher (pure C, no CEF needed)
  clang -Wall tests/cef_popup_slots_test.c -o build/cef_popup_slots_test
  build/cef_popup_slots_test
  clang -Wall tests/cef_polish_pure_test.c -o build/cef_polish_pure_test
  build/cef_polish_pure_test
  odin test tests -out:build/deckhand-tests
}
test_wires() {
  # the holder wire codec (src/holderwire): golden vectors, the released schema, a fuzz pass
  odin test src/holderwire -out:build/holderwire-tests
  # the window/core framed wire (src/corewire): golden vectors, a fuzz pass, the in-memory transport
  odin test src/corewire -out:build/corewire-tests
  # who may talk to the holder, its launcher and the app (src/trust): pure table tests
  odin test src/trust -out:build/trust-tests
  # the session holder (src/holder): an in-process holder and a fake core over a socketpair,
  # /bin/sh children; its half of the launcher's ready handshake; and UPGRADE with real
  # processes (build/deckhand-core-hooks: 5 re-execs under load, refusals, the keeper adopting)
  build_core_hooks
  odin test src/holder -out:build/holder-tests
}
test_targets() {
  # the core and the holder on Linux (docs/plans/background-core.md §10.4 M6-L1, L3): type-checked here, built and
  # unit-tested by CI's linux job (docs/DEVELOPING.md "Building the Linux core"); about a second
  odin check src/coremain -target:linux_amd64
  for p in core trust corewire holderwire lua_sandbox; do odin check src/$p -no-entry-point -target:linux_amd64; done
  odin check src/holder -target:linux_amd64
  odin check tools/deckhand-mod-host -target:linux_amd64
  # the release builds compile (no test hooks: a test that uses a hook-only helper must be behind
  # `when TEST_HOOKS`, as odin build compiles _test files too): the Mac's and the Linux tarball's
  odin check src/coremain -define:DECKHAND_TEST_HOOKS=false
  odin check src/coremain -target:linux_amd64 -define:DECKHAND_TEST_HOOKS=false -define:DECKHAND_VERSION=1.2.3
  # and the app itself (release.sh's DECKHAND_RELEASE=1 build): a window test using a hook-only helper
  # stopped the 0.3.0 release build after every other check had passed
  odin check src -define:DECKHAND_TEST_HOOKS=false
}
test_guards() {
  # the core and the holder link no window code (docs/plans/background-core.md §10.2): the check,
  # then its test (each forbidden import planted in a temporary tree)
  scripts/check-core-boundary.sh
  sh tests/check-core-boundary-test.sh
  # the M2-B move's verifier refuses a dropped `state^`, a kept `&state` and a declaration
  # moved out of its `when` block (a temporary repository; no odin)
  sh tests/core-move-verify-test.sh
  # scripts/install.sh's checks before any download (fake uname, sysctl, pgrep; no network)
  sh tests/scripts/install-test.sh
  # scripts/bundle-app.sh's Info.plist generator: valid XML and required TCC usage strings
  sh tests/bundle-plist-test.sh
  # the scenes runner's --changed selection (no app, no git)
  python3 -B tests/scenes_test.py -q
  # the memory benchmark & local telemetry report utility
  python3 -B tests/memory_bench_test.py -q
  # the unit test runner's per-process timeout and process-group kill
  python3 -B tests/unit_test.py -q
  # every environment read names a known variable (test knobs go through hook_env)
  python3 -I scripts/check-env-reads.py
  sh tests/check-env-reads-test.sh
  # a test stops only what it started: no unscoped pkill or killall in tests/ (and the check's test)
  python3 -I scripts/check-scoped-kills.py
  sh tests/check-scoped-kills-test.sh
}
case "$MODE" in
  test) ;;
  *) check_link_minos src $DEFINES ;;
esac

case "$MODE" in
  debug) odin build src -out:$OUT -debug -define:SOKOL_DEBUG=false -minimum-os-version:$MACOS_MIN $DEFINES; build_claude; build_core ;;
  test)
    # Keep a small number of compilers active; Odin already uses multiple threads internally.
    cpus=$(sysctl -n hw.logicalcpu)
    default_jobs=3; if [ "$cpus" -ge 8 ]; then default_jobs=6; fi
    TEST_JOBS=${TEST_JOBS:-$default_jobs}
    case "$TEST_JOBS" in ''|0*|*[!0-9]*) echo "TEST_JOBS must be a positive integer" >&2; exit 2 ;; esac
    trap 'test_stop 130' INT
    trap 'test_stop 143' TERM
    trap 'test_stop 129' HUP
    mkdir -p build/test
    test_count=0 test_pids=
    # The test-mode unit binaries need a fresh build/deckhand-mod-host, not the shipping core/CLI or plugin copies.
    # Keep the timing group and ordinary test processes away from the concurrent build jobs.
    shard=${2:-1/1}
    case "$shard" in 1/1|1/2|2/2) ;; *) echo "build.sh test: expected shard 1/2 or 2/2" >&2; exit 2 ;; esac
    test_start unit-build python3 tests/unit.py --build-only
    test_start mod-host build_mod_host
    if [ "$shard" != 2/2 ]; then
      test_start javascript scripts/test-js.sh
      test_start guards test_guards
      test_start link-check check_link_minos src
      test_start wires test_wires
      test_start targets test_targets
      test_start bindings test_bindings
      test_start fake-app build_fake_app
      # the Deckhand CLI for Claude tabs (its tests share a fake environment: one thread)
      test_start cli odin test tools/deckhand-cli -out:build/deckhand-cli-tests -define:ODIN_TEST_THREADS=1 -define:ODIN_TEST_TRACK_MEMORY=false
      # sandboxed Lua 5.4 runtime (`deckhand do`)
      test_start lua-sandbox odin test src/lua_sandbox -out:build/lua-sandbox-tests -define:ODIN_TEST_TRACK_MEMORY=false
    fi
    test_wait
    trap - INT TERM HUP
    exec python3 tests/unit.py --no-build --shard "$shard" ;;
  release|run) odin build src -out:$OUT -o:speed -minimum-os-version:$MACOS_MIN $DEFINES; build_claude; build_core ;;
  *) echo "usage: ./build.sh [release|debug|run|test|fake-app|scenes ARGS]"; exit 1 ;;
esac

if [ $WITH_CEF = 1 ]; then
  scripts/bundle-app.sh "$CEF" "$MACOS_MIN"
  # the whole bundle, Deckhand Core.app in it, sealed as macOS will check it (under a second)
  codesign --verify --deep --strict build/Deckhand.app || { echo "build.sh: build/Deckhand.app does not verify (codesign --verify --deep --strict)"; exit 1; }
  # what the app ships: the CEF framework (prebuilt) and the helpers
  scripts/check-minos.sh $MACOS_MIN build/Deckhand.app
elif [ "$MODE" != test ]; then
  # a bare binary (DECKHAND_NO_CEF): sign with the window identifier so the separate core accepts it,
  # and link build/pi-desk for older scripts
  sign_resolve
  sign_code -i dev.pi-desk.app "$OUT"
  rm -f build/pi-desk && ln -s deckhand build/pi-desk
fi

[ "$MODE" = run ] && exec build/deckhand
exit 0
