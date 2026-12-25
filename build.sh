#!/bin/sh
# Build Deckhand. macOS only for now.
# The window is Rust and GPUI (window/, cargo); the core, the session holder, the CLI and the mod
# host are Odin (src/, tools/).
#   ./build.sh          release build -> build/deckhand
#   ./build.sh debug    debug build
#   ./build.sh run      release build, then run
#   ./build.sh test     the unit tests (tests/unit.py: src/core, src/js_sandbox, tools/deckhand-cli), the
#                       window's (cargo test in window/, bun test in window/defaults), the binding tests
#                       (tests/), the holder's, wires', parsers' and trust rules' (src/holder,
#                       src/holderwire, src/corewire, src/parsers, src/trust), every guard
#                       (test_guards); the window's build the app that app tabs' start (crates/deckhand-fake-app);
#                       TEST_JOBS bounds build/check jobs
#   ./build.sh test --changed [BASE]   only the test jobs, crates and test files that what changed since BASE
#                       (default: main's merge base) can affect (tests/changed.py)
#   ./build.sh test I/N   the unit tests' shard I of N; shard 1 also runs every other test job
#   ./build.sh test build [PKG]   CI (ci.yml): only what the unit tests run (their binaries, the mod
#                       host, the hooks holder; with a package, that package's), for
#                       `tests/unit.py --no-build [--package PKG] --shard I/N` after it
#   ./build.sh test checks   CI (ci.yml): every test job but the core's unit tests (shard 1's others)
#   ./build.sh scenes [ARGS]   build, then the test-mode scenes (tests/scenes.py ARGS; e.g.
#                       --changed, --all, NAME...): docs/TESTING.md
# With CEF (default on macOS arm64): build/Deckhand.app (the framework and the five
# helper apps, signed with DECKHAND_SIGN_IDENTITY: scripts/sign.sh) and build/deckhand, a wrapper that execs the app's
# binary, so `build/deckhand ARGS` works as before (build/pi-desk is the same wrapper,
# for older scripts). DECKHAND_NO_CEF=1: the bare binary at build/deckhand (and a
# build/pi-desk link to it), no browser (docs/BROWSER.md §1.5).
# DECKHAND_RELEASE=1 (scripts/release.sh): the release or debug build without the test hooks
# (-define:DECKHAND_TEST_HOOKS=false, src/core/test_hooks.odin; the window without its test-hooks
# feature): no test mode, no DECKHAND_* overrides, no --print-token. Scenes need the hooks: build
# again without it before running them.
# Needs: odin, clang (Xcode command line tools), the Rust release in window/rust-toolchain.toml (rustup
# or devbox: scripts/window_cargo.py). Does NOT need Zig: libghostty-vt
# comes prebuilt from vendor/libghostty-vt/ (see scripts/build-ghostty.sh). The zstd decoder the
# core links (src/zstd) is compiled from vendor/zstd/ into build/zstd/ (scripts/build-zstd.sh), and
# SQLite (src/sqlite, read only) from vendor/sqlite/ into build/sqlite/ (scripts/build-sqlite.sh).
set -eu
ROOT=$(cd "$(dirname "$0")" && pwd)
cd "$ROOT"
# code signing (DECKHAND_SIGN_IDENTITY, default the self-signed "Deckhand Self-Signed"; ad hoc with a
# warning when it is not in the keychain): scripts/sign.sh, docs/DEVELOPING.md "Code signing"
. scripts/sign.sh
MODE=${1:-release}
# the scenes: tests/scenes.py builds (./build.sh, ./build.sh fake-app) and runs them
if [ "$MODE" = scenes ]; then shift; exec python3 tests/scenes.py "$@"; fi
# minimum macOS: 14 (libghostty-vt and the CEF framework target 13; current Chromium needs 12).
# check_link_minos below fails the build on any linked object or bundled file newer than this.
MACOS_MIN=14.0
export MACOSX_DEPLOYMENT_TARGET=$MACOS_MIN
# Odin's undocumented -internal-module-per-file: one LLVM module per source file instead of one per
# package, so LLVM uses every core inside the big packages (the core's test binary 42 s -> 7 s). Test, debug and probe builds only: a release (-o:speed) stays one module per
# package, as it ships (DECKHAND_RELEASE_FAST_CODEGEN=1 below opts out). Verified on Odin dev-2026-09 (tests/unit.py passes the same flag:
# ODIN_MODULE_PER_FILE there); check it again whenever ODIN_VERSION (.github/workflows) is bumped.
ODIN_MODULE_PER_FILE=-internal-module-per-file

case "$(uname -s)-$(uname -m)" in
  Darwin-arm64)  GHOSTTY_TARGET=aarch64-macos ;;
  Darwin-x86_64) GHOSTTY_TARGET=x86_64-macos ;;
  *) echo "Deckhand: only macOS is wired up so far"; exit 1 ;;
esac

mkdir -p build
: > build/.metadata_never_index # (nothing here for Spotlight)

# PID and every process under it, children before parents (a background job's compile ignores
# SIGINT, and a grandchild outlives a killed parent: the whole tree is listed first, then stopped)
job_tree() {
  for _jt in $(pgrep -P "$1" 2>/dev/null); do job_tree "$_jt"; done
  echo "$1"
}
# job_tree of a job this shell started, if it is still ours: a reaped job's pid may already be
# another process's (only a child of this shell, $$, is walked)
own_tree() {
  if [ "$(ps -o ppid= -p "$1" 2>/dev/null | tr -d ' ')" = "$$" ]; then job_tree "$1"; fi
}

# app tabs' frame channel (Mach + IOSurface + Metal; docs/ENGINE-BRIDGE.md §2)
build_frames() {
  if [ ! -f build/dh_frames.a ] || [ src/native/frames_macos.m -nt build/dh_frames.a ]; then
    clang -c -O2 -Wall -fobjc-arc src/native/frames_macos.m -o build/dh_frames.o
    ar rcs build/dh_frames.a build/dh_frames.o
  fi
}

# fake-app only links the frame channel and its renderer: don't prepare the app or its web client.
# the fake app for app-tab scenes (tests/fake-app/): test builds only. (The window's tests have v2's, crates/deckhand-fake-app)
build_fake_render() {
  if [ ! -f build/fake_render.a ] || [ tests/fake-app/render_macos.m -nt build/fake_render.a ]; then
    clang -c -O2 -Wall -fobjc-arc tests/fake-app/render_macos.m -o build/fake_render.o
    ar rcs build/fake_render.a build/fake_render.o
  fi
}
build_fake_app() {
  build_frames
  build_fake_render
  python3 scripts/odin_build.py fake-app tests/fake-app -minimum-os-version:$MACOS_MIN -show-system-calls > build/.fake-app-link.txt 2>&1 ||
    { cat build/.fake-app-link.txt; return 1; }
  if [ -e build/.fake-app.new ]; then linked_minos build/.fake-app-link.txt; fi
  python3 scripts/odin_build.py --installed fake-app
  touch build/fake-app # (tests/scenes.py goes by its time)
}

# every native object linked into a build (the foreign imports, as Odin passes them to
# the linker) must target MACOS_MIN or older: scripts/check-minos.sh lists the ones that
# don't. Checked before the binary is moved into place, so a failure leaves the last good one. Odin's own
# objects are built for MACOS_MIN (-minimum-os-version).
linked_minos() { # FILE: what odin build … -show-system-calls printed
  set -- $(grep -oE '"[^"]+\.(a|o|dylib)"' "$1" | tr -d '"' | while read -r f; do if [ -e "$f" ]; then echo "$f"; fi; done)
  if [ $# = 0 ]; then echo "check-minos: found no link inputs"; return 1; fi
  scripts/check-minos.sh $MACOS_MIN "$@"
}
check_link_minos() { # NAME PACKAGE
  # a package that doesn't compile is left to the build itself to report; only the linker flags
  # are wanted, so the cheapest build that prints them
  python3 scripts/odin_build.py "$1" "$2" -o:none $ODIN_MODULE_PER_FILE -minimum-os-version:$MACOS_MIN -show-system-calls > "build/.$1.txt" 2>&1 || return 0
  if [ -e "build/.$1.new" ]; then linked_minos "build/.$1.txt"; fi
  python3 scripts/odin_build.py --installed "$1"
}
if [ "$MODE" = fake-app ]; then
  if [ "${DECKHAND_RELEASE:-0}" = 1 ]; then
    echo "build.sh: DECKHAND_RELEASE=1 is for release builds, not $MODE"
    exit 1
  fi
  build_fake_app
  exit 0
fi

GHOSTTY_LIB="vendor/libghostty-vt/$GHOSTTY_TARGET/lib/libghostty-vt.a"
if [ ! -f "$GHOSTTY_LIB" ]; then
  echo "missing $GHOSTTY_LIB: run scripts/build-ghostty.sh $GHOSTTY_TARGET (needs toolchain/ Zig)"
  exit 1
fi

# what the compiles need, made at once (`prepared` waits for all of it)
prepare_pids=
prepare() { "$@" & prepare_pids="$prepare_pids $!"; }
prepared() {
  _pr_failed=0
  for _pr_pid in $prepare_pids; do wait "$_pr_pid" || _pr_failed=1; done
  prepare_pids=
  [ $_pr_failed = 0 ] || exit 1
}
# the zstd decoder (vendor/zstd/zstddeclib.c) the core links, for MACOS_MIN: build/zstd/libzstddec.a
prepare scripts/build-zstd.sh
# SQLite (vendor/sqlite/sqlite3.c) the core links, read only, for MACOS_MIN: build/sqlite/libsqlite3.a
prepare scripts/build-sqlite.sh
# QuickJS-NG (vendor/quickjs-ng) for `deckhand do` and the mod host (src/js_sandbox): build/libquickjs.a
prepare scripts/build-quickjs.sh
# Tree-sitter and the editor grammars, also linked by the headless core
prepare scripts/build-tree-sitter.sh
# CEF (docs/BROWSER.md §1.5, §1.6): the pinned distribution (scripts/fetch-cef.sh) and the helper
# (src/native/cef_helper.c), against CEF's C API headers only: no C++ wrapper, no CMake. The shim
# (src/native/cef_macos.m) is compiled into the window by window/crates/deckhand-browser/build.rs.
CEF_API_VERSION=15600 # the C API version the helper is written against (and the shim: that build.rs)
WITH_CEF=0
if [ "${DECKHAND_NO_CEF:-0}" != 1 ] && [ "$MODE" != test ]; then
  case "$(uname -m)" in
    arm64) WITH_CEF=1 ;;
    *) echo "Deckhand: CEF is wired up for arm64 only so far; building without it" ;;
  esac
fi
OUT=build/deckhand
OPT=-o:speed
if [ "$MODE" = debug ] || [ "$MODE" = test ]; then OPT="-o:none $ODIN_MODULE_PER_FILE"; fi
# the window's cargo profile and features: cargo's defaults have the test hooks and CEF
# (deckhand-browser/build.rs leaves CEF out for DECKHAND_NO_CEF=1)
CARGO_ARGS=--release CARGO_OUT=release
if [ "$MODE" = debug ]; then CARGO_ARGS="" CARGO_OUT=debug; fi
DEFINES=""
if [ "${DECKHAND_RELEASE:-0}" = 1 ]; then
  [ "$MODE" = test ] && { echo "build.sh: DECKHAND_RELEASE=1 is for release builds, not $MODE"; exit 1; }
  [ "${DECKHAND_NO_CEF:-0}" = 1 ] && { echo "build.sh: DECKHAND_NO_CEF=1 is for development builds, never with DECKHAND_RELEASE=1"; exit 1; }
  DEFINES="-define:DECKHAND_TEST_HOOKS=false -define:DECKHAND_WEB_REQUIRED=true"
  CARGO_ARGS="$CARGO_ARGS --no-default-features --features cef --locked"
  export DECKHAND_WEB_REQUIRED=1 # scripts/build-web.sh: no Node is an error, not a placeholder
  # DECKHAND_RELEASE_FAST_CODEGEN=1 (scripts/release.sh --fast-codegen): the -o:speed compiles one
  # LLVM module per file, not per package. This CHANGES THE SHIPPED CODE
  # (no inlining across files within a package): opt-in only, never the default.
  if [ "${DECKHAND_RELEASE_FAST_CODEGEN:-0}" = 1 ] && [ "$MODE" != debug ]; then OPT="-o:speed $ODIN_MODULE_PER_FILE"; fi
fi
# the browser client (web/, docs/PROTOCOL.md §5b) into web/dist/, which the core embeds
prepare scripts/build-web.sh
if [ $WITH_CEF = 1 ]; then
  CEF=$(scripts/fetch-cef.sh)
  if [ ! -f build/cef_helper ] || [ src/native/cef_helper.c -nt build/cef_helper ] || [ vendor/cef/VERSION -nt build/cef_helper ]; then
    clang -O2 -Wall -DCEF_API_VERSION=$CEF_API_VERSION -I"$CEF" src/native/cef_helper.c -o build/cef_helper
  fi
  OUT=build/Deckhand.app/Contents/MacOS/Deckhand
  mkdir -p build/Deckhand.app/Contents/MacOS
  # build/deckhand (the wrapper, or a bare binary from a DECKHAND_NO_CEF build) stays until
  # bundle-app.sh rewrites it: a failed compile leaves the last working command in place
fi
case "$MODE" in debug|release|run) sign_resolve ;; esac # (meanwhile)
prepared
# NAME PACKAGE FLAGS...: compiles build/.NAME.new, unless build/NAME is what it would make already
# (scripts/odin_build.py; never skipped for a release)
odin_new() { python3 scripts/odin_build.py "$@"; }
# supervised sandboxed mod host (src/core/mod_host.odin): built for both app builds and `./build.sh test`
# Built beside (build/.deckhand-mod-host.new): install_new moves it in
build_mod_host() {
  odin_new deckhand-mod-host tools/deckhand-mod-host $OPT -minimum-os-version:$MACOS_MIN
}
# NAME...: build/.NAME.new (where built) renamed to build/NAME, each one atomic; a binary is never
# rewritten in place (a holder running build/deckhand-core keeps its file: a signed binary changed
# in place is killed at its next page-in). Called once every job passed, so a failed build leaves
# the last good set, not a mix.
install_new() { python3 scripts/odin_build.py --installed "$@"; }
# Claude Code tabs (src/core/claude.odin, docs/CLAUDE-TABS.md): the deckhand CLI the plugin's bin/deckhand
# (and its alias bin/pi-desk) runs (tools/deckhand-cli; from src/ only src/jsonguard, which imports only core), and the plugin itself next to the binary
# (build/claude-code; bundle-app.sh copies both into the app)
build_cli() {
  odin_new deckhand-cli tools/deckhand-cli $OPT -minimum-os-version:$MACOS_MIN
}
build_claude() { # after build_cli and build_mod_host
  integrations_made same && return 0
  rm -rf build/claude-code build/copilot
  cp -R integrations/claude-code build/claude-code
  cp -R integrations/copilot build/copilot
  build_pi
  integrations_made done
}
integrations_made() { # same|done: scripts/made.py
  python3 scripts/made.py "$1" integrations build/claude-code build/copilot build/pi -- integrations/claude-code integrations/copilot build.sh \
    integrations/pi/extensions integrations/pi/lib integrations/pi/skills integrations/pi/prompts integrations/pi/rules \
    integrations/pi/extensions.json integrations/pi/package.json integrations/pi/README.md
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
# Built and signed beside it, then renamed in (install_new): a holder running build/deckhand-core (a scene's)
# keeps its file (a signed binary changed in place is killed at its next page-in).
build_core() {
  sign_resolve
  export SIGNED_AS="$SIGN_AS" # (another identity: made again)
  odin_new deckhand-core src/holder $OPT -minimum-os-version:$MACOS_MIN
  # the separate core (src/coremain: `deckhand-core-serve serve`, the core package headless; its
  # own executable: see src/coremain/main.odin), with its Obj-C shim (App Nap, the Trash), which
  # is linked only here, never into src/core
  if [ ! -f build/dh_coremain.a ] || [ src/coremain/core_macos.m -nt build/dh_coremain.a ]; then
    clang -c -O2 -Wall -fobjc-arc -mmacosx-version-min=$MACOS_MIN src/coremain/core_macos.m -o build/dh_coremain.o
    rm -f build/dh_coremain.a
    ZERO_AR_DATE=1 ar rcs build/dh_coremain.a build/dh_coremain.o # (the same bytes each time: scripts/odin_build.py)
  fi
  odin_new deckhand-core-serve src/coremain $OPT -minimum-os-version:$MACOS_MIN $DEFINES -show-system-calls > build/.core-link.txt 2>&1 ||
    { cat build/.core-link.txt; return 1; }
  if [ -e build/.deckhand-core.new ]; then sign_code -i dev.deckhand.core build/.deckhand-core.new; fi
  if [ -e build/.deckhand-core-serve.new ]; then
    linked_minos build/.core-link.txt
    sign_code -i dev.deckhand.core build/.deckhand-core-serve.new
  fi
}
# test builds only: the holder with its test hooks (src/holder/keeper.odin) for the re-exec tests,
# and the same binary signed with another identifier (the swapped binary they must refuse); ad hoc,
# so CI and every Mac test the same thing (the checks look at the identifier, not the signer)
build_core_hooks() {
  odin_new deckhand-core-hooks src/holder -define:DECKHAND_TEST_HOOKS=true -minimum-os-version:$MACOS_MIN
  if [ -e build/.deckhand-core-hooks.new ]; then
    codesign -f -s - -i dev.deckhand.core build/.deckhand-core-hooks.new 2>/dev/null
    install_new deckhand-core-hooks
  fi
  rm -f build/.deckhand-core-swapped.new
  cp build/deckhand-core-hooks build/.deckhand-core-swapped.new
  codesign -f -s - -i dev.deckhand.swapped build/.deckhand-core-swapped.new 2>/dev/null
  mv -f build/.deckhand-core-swapped.new build/deckhand-core-swapped
}

# The build's and the test's jobs have separate logs and outputs ($JOB_DIR/NAME.log). Within a job,
# dependencies stay serial (ABI fixture before binding tests, signed hooks before holder tests, guard
# tests after their guards). Sliding worker pool of size TEST_JOBS: as soon as any job finishes, the
# next starts. On failure print the job's log immediately, drain the already running siblings,
# start no more. $JOB_DIR/NAME.done: the job's exit status and seconds (job_times).
test_reap() {
  _reap_active=
  _reap_count=0
  _reap_any=0
  for _reap_job in $test_active; do
    _reap_pid=${_reap_job%%:*}
    _reap_name=${_reap_job#*:}
    if [ -f "$JOB_DIR/$_reap_name.done" ] || ! kill -0 "$_reap_pid" 2>/dev/null; then
      if wait "$_reap_pid"; then
        test_ok="$test_ok $_reap_name"
      else
        test_failed=1
      fi
      _reap_any=1
    else
      _reap_active="$_reap_active $_reap_job"
      [ "$_reap_name" = "$JOB_EXEMPT" ] || _reap_count=$((_reap_count + 1))
    fi
  done
  test_active=$_reap_active
  test_active_count=$_reap_count
  [ "$_reap_any" -ne 0 ]
}
test_start() {
  _job_name=$1; shift
  if [ "$test_failed" -ne 0 ]; then return 0; fi
  _job_log="$JOB_DIR/$_job_name.log"
  _job_done="$JOB_DIR/$_job_name.done"
  rm -f "$_job_done" "$_job_done.tmp"
  while [ "$_job_name" != "$JOB_EXEMPT" ] && [ "$test_active_count" -ge "$TEST_JOBS" ]; do
    if ! test_reap; then sleep 0.1; fi
    if [ "$test_failed" -ne 0 ]; then return 0; fi
  done
  (
    _job_t0=$(date +%s)
    trap 'status=$?; if [ "$status" -ne 0 ]; then printf "\n=== %s FAILED (%s) ===\n" "'"$_job_name"'" "'"$_job_log"'" >&3; cat "'"$_job_log"'" >&3; fi; printf "%s %s\n" "$status" "$(($(date +%s) - _job_t0))" > "'"$_job_done"'.tmp" && mv -f "'"$_job_done"'.tmp" "'"$_job_done"'"; exit "$status"' EXIT
    "$@"
  ) 3>&2 >"$_job_log" 2>&1 &
  test_active="$test_active $!:$_job_name"
  [ "$_job_name" = "$JOB_EXEMPT" ] || test_active_count=$((test_active_count + 1))
  test_order="$test_order $_job_name"
  job_names="$job_names $_job_name"
}
# one line, the slowest first: each job's seconds (a regression shows here)
job_times() {
  for _t_name in $job_names; do
    _t_secs=$(cut -d' ' -f2 "$JOB_DIR/$_t_name.done" 2>/dev/null) || _t_secs=
    printf '%s %s\n' "${_t_secs:-?}" "$_t_name"
  done | sort -rn | awk -v total="$(($(date +%s) - job_t0))" '{ s = s sep $2 " " $1 "s"; sep = ", " } END { print "build.sh: jobs (" total " s in all): " s }'
}
job_init() { # DIR [EXEMPT]: the pool, its log folder and Ctrl-C handling
  JOB_DIR=$1
  mkdir -p "$JOB_DIR"
  test_active= test_active_count=0 test_ok= test_order= test_failed=0 job_names= job_t0=$(date +%s)
  JOB_EXEMPT=${2:-} # a job that waits for the others (the unit tests' timing group): not counted in TEST_JOBS
  trap 'test_stop 130' INT
  trap 'test_stop 143' TERM
  trap 'test_stop 129' HUP
}
test_wait() {
  for _wait_job in $test_active; do
    _wait_pid=${_wait_job%%:*}
    _wait_name=${_wait_job#*:}
    if wait "$_wait_pid"; then
      test_ok="$test_ok $_wait_name"
    else
      test_failed=1
    fi
  done
  test_active= test_active_count=0
  for _wait_name in $test_order; do
    case " $test_ok " in
      *" $_wait_name "*)
        if [ -s "$JOB_DIR/$_wait_name.log" ]; then
          printf '\n=== %s (%s/%s.log) ===\n' "$_wait_name" "$JOB_DIR" "$_wait_name"
          cat "$JOB_DIR/$_wait_name.log"
        fi ;;
    esac
  done
  result=$test_failed
  test_ok= test_order= test_failed=0
  return "$result"
}
test_stop() {
  code=$1
  trap - INT TERM HUP
  pids=
  for job in $test_active; do pids="$pids $(own_tree "${job%%:*}")"; done
  # shellcheck disable=SC2086
  [ -z "$pids" ] || kill -TERM $pids 2>/dev/null || true
  exit "$code"
}
# NAME: wait for a job started before this one; fails if it failed
wait_job() {
  while [ ! -f "$JOB_DIR/$1.done" ]; do sleep 0.1; done
  [ "$(cut -d' ' -f1 "$JOB_DIR/$1.done")" = 0 ] || { echo "build.sh: the $1 job failed"; return 1; }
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
  # the standalone file I/O layer (src/fsio): bounded reads, atomic writes, credentials, staging
  odin test src/fsio -out:build/fsio-tests
  # bounded JSONL/zstd streaming and per-harness transcript decoders
  odin test src/transcript -out:build/transcript-tests
  # the holder wire codec (src/holderwire): golden vectors, the released schema, a fuzz pass
  odin test src/holderwire -out:build/holderwire-tests
  # the window/core framed wire (src/corewire): golden vectors, a fuzz pass, the in-memory transport
  odin test src/corewire -out:build/corewire-tests
  # who may talk to the holder, its launcher and the app (src/trust): pure table tests
  odin test src/trust -out:build/trust-tests
  # shared frontmatter, TOML and shell parsers
  odin test src/parsers -out:build/parsers-tests
  # the session holder (src/holder): an in-process holder and a fake core over a socketpair,
  # /bin/sh children; its half of the launcher's ready handshake; and UPGRADE with real
  # processes (build/deckhand-core-hooks: 5 re-execs under load, refusals, the keeper adopting;
  # built by the hooks job, which the unit tests need too)
  wait_job hooks
  odin test src/holder -out:build/holder-tests
}
test_targets() {
  if [ "${DECKHAND_CI_MAC_UNIT:-0}" != 1 ]; then
    # the core and the holder on Linux (docs/plans/background-core.md §10.4 M6-L1, L3): type-checked here, built and
    # unit-tested by CI's linux job (docs/DEVELOPING.md "Building the Linux core"); about a second
    odin check src/coremain -target:linux_amd64
    for p in fsio transcript core trust corewire holderwire parsers js_sandbox; do odin check src/$p -no-entry-point -target:linux_amd64; done
    odin check src/holder -target:linux_amd64
    odin check tools/deckhand-mod-host -target:linux_amd64
    odin check src/coremain -target:linux_amd64 -define:DECKHAND_TEST_HOOKS=false -define:DECKHAND_VERSION=1.2.3
  fi
  # the release builds compile (no test hooks: a test that uses a hook-only helper must be behind
  # `when TEST_HOOKS`, as odin build compiles _test files too): the Mac's
  odin check src/coremain -define:DECKHAND_TEST_HOOKS=false
}
test_guards() {
  if [ "${DECKHAND_CI_MAC_UNIT:-0}" != 1 ]; then
    # the core and the holder link no window code (docs/plans/background-core.md §10.2): the check,
    # then its test (each forbidden import planted in a temporary tree); CI runs these in core-boundary
    scripts/check-core-boundary.sh
    sh tests/check-core-boundary-test.sh
  fi
  # scripts/install.sh's checks before any download (fake uname, sysctl, pgrep; no network)
  sh tests/scripts/install-test.sh
  # scripts/bundle-app.sh's Info.plist generator: valid XML and required TCC usage strings
  sh tests/bundle-plist-test.sh
  # an app that loads a library only this Mac has is refused (scripts/check-linked-libs.sh)
  if [ "$(uname -s)" = Darwin ]; then sh tests/check-linked-libs-test.sh; fi
  if [ "${DECKHAND_CI_MAC_UNIT:-0}" != 1 ]; then # CI runs these in window-defaults
    # the bundled panels are built from the design system (window/defaults/AGENTS.md)
    node scripts/check-ui-kit.mjs --self-test
    node scripts/check-ui-kit.mjs
    # and so are the native screens: no new raw size or colour outside deckhand-kit
    node scripts/check-native-kit.mjs --self-test
    node scripts/check-native-kit.mjs
    # every action, menu item, key and wire command is in the guide or the protocol
    python3 -I scripts/check-docs-coverage.py
    # UI-only redesigns keep every action a screen had at 0.26.1 (docs/programmable-ide/POLISH-V2.md)
    python3 -I scripts/check-ui-parity.py
    sh tests/check-ui-parity-test.sh
    # the core's terminal colours (src/core/term_palette.odin) are the window's themes'
    python3 -I tools/theme-sync.py --check
    # every environment read names a known variable (test knobs go through hook_env)
    python3 -I scripts/check-env-reads.py
    sh tests/check-env-reads-test.sh
  fi
  # tests/scenes.txt's map: every source file in a scene's areas, @all, @core or @unit; every area
  # glob matches a file (a scene's --changed selection depends on it)
  python3 -B tests/scenes.py --check-map
  if [ "${DECKHAND_CI_MAC_UNIT:-0}" != 1 ]; then
    # a test stops only what it started: no unscoped pkill or killall in tests/ (and the check's test);
    # CI runs these in core-boundary
    python3 -I scripts/check-scoped-kills.py
    sh tests/check-scoped-kills-test.sh
  fi
}
# the Python tools' tests (a job of their own: tests/unit_test.py runs its tests in parallel, ~6 s of waits)
test_runner_tests() {
  # the scenes runner's --changed selection (no app, no git)
  python3 -B tests/scenes_test.py -q
  # the memory benchmark & local telemetry report utility
  python3 -B tests/memory_bench_test.py -q
  # the unit test runner's per-process timeout and process-group kill
  python3 -B tests/unit_test.py -q
  # what the window's tests run with
  python3 -B tests/window_test.py -q
  # what a build leaves out, and what --changed does
  python3 -B tests/build_cache_test.py -q
  python3 -B tests/changed_test.py -q
  # every package and vendored archive is named where it is tested, cached and released
  python3 -B tests/build_wiring_test.py -q
  # the weekly check of the pinned Chromium, on a recorded index
  python3 -B tests/check-cef-pin-test.py -q
}
# the window's own compile, beside the installed one: installed once every job passed
build_window() {
  rm -f build/.deckhand-app.new
  # shellcheck disable=SC2086 # a list of flags
  python3 scripts/window_cargo.py --keep build build $CARGO_ARGS
  /bin/cp -c "window/target/$CARGO_OUT/deckhand" build/.deckhand-app.new 2>/dev/null || cp "window/target/$CARGO_OUT/deckhand" build/.deckhand-app.new
  # deckhand-browser/build.rs only warns when it builds a stub instead of the browser
  if [ $WITH_CEF = 1 ] && ! python3 -c 'import mmap, sys; f = open(sys.argv[1], "rb"); sys.exit(mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ).find(b"Chromium Embedded Framework.framework") < 0)' build/.deckhand-app.new; then
    echo "build.sh: the window was built without CEF (deckhand-browser's warning above says why)"
    return 1
  fi
}
# every crate of window/ (tests/window.py builds the app that deckhand-app-tab's tests start); a short TMPDIR, as tests/unit.py's: a Unix socket's path in macOS's default
# one is too long. (not --workspace: that takes in the vendored gpui-shell too, whose default features pull in
# the other GPUI backend, which Rust 1.98.1 does not compile)
test_window() {
  TMPDIR=/tmp python3 tests/window.py "$@"
  # the crates it shares with the core
  python3 scripts/window_cargo.py --manifest Cargo.toml test --locked -p ghostty-sys -p deckhand-trust
}
# the bundled panels, themes, keys and layout
test_window_defaults() (
  cd window/defaults
  bun test
  bun run typecheck
)
# the unit tests (tests/unit.py) for shard $1: their binaries and build/deckhand-mod-host (which they
# run) at once, then the tests (once the hooks job has built build/deckhand-core-hooks, which they
# run too), beside the other test jobs; the timing group waits for those (build/test/.checks-done)
# so it runs alone
test_unit_build() { # [package (tests/unit.py --package); the mod host with src/core]
  _unit_mh=
  if [ "${1:-src/core}" = src/core ]; then build_mod_host & _unit_mh=$!; fi
  python3 tests/unit.py --build-only ${1:+--package "$1"}
  if [ -n "$_unit_mh" ]; then wait $_unit_mh; install_new deckhand-mod-host; fi
}
test_unit() {
  test_unit_build
  wait_job hooks
  _unit_shard=$1; shift
  python3 tests/unit.py --no-build --shard "$_unit_shard" --timing-after build/test/.checks-done --timing-after-pid $$ "$@"
}
# `test checks`: the packages CI's unit job (src/core only) leaves out
test_unit_small() {
  for _pkg in src/js_sandbox tools/deckhand-cli; do python3 tests/unit.py --package $_pkg; done
}

case "$MODE" in
  debug|release|run)
    # the compiles don't depend on one another, and at -o:speed each is mostly LLVM on one core
    # (one module per package): all at once, so the build takes about as long as the app's; at most
    # one per core (a debug compile keeps several busy: a 3-core CI runner took longer all at once)
    cpus=$(sysctl -n hw.logicalcpu)
    TEST_JOBS=$((cpus < 8 ? cpus : 8))
    job_init build/jobs
    test_start window build_window
    test_start core build_core
    test_start cli build_cli
    test_start mod-host build_mod_host
    test_wait || { job_times; exit 1; }
    trap - INT TERM HUP
    job_times
    # every job passed: the whole set moves in together
    install_new deckhand-cli deckhand-mod-host deckhand-core deckhand-core-serve
    mv -f build/.deckhand-app.new "$OUT"
    build_claude ;;
  test)
    # Keep a small number of compilers active; Odin already uses multiple threads internally.
    cpus=$(sysctl -n hw.logicalcpu)
    default_jobs=3; if [ "$cpus" -ge 8 ]; then default_jobs=6; fi
    TEST_JOBS=${TEST_JOBS:-$default_jobs}
    case "$TEST_JOBS" in ''|0*|*[!0-9]*) echo "TEST_JOBS must be a positive integer" >&2; exit 2 ;; esac
    # shard I/N: the unit tests' share I of N (tests/unit.py --shard); shard 1 runs every other job.
    # `build`: only the unit tests' build half (test_unit_build); `checks`: shard 1 without the unit tests
    part=all unit_pkg= changed=
    if [ "${2:-}" = --changed ]; then
      changed=$(python3 tests/changed.py ${3:+"$3"})
      printf 'build.sh test --changed:\n%s\n' "$changed"
      set -- "$1"
    fi
    case "${2:-}" in build|checks) part=$2; unit_pkg=${3:-}; set -- "$1" 1/1 ;; esac
    shard=${2:-1/1}
    shard_i=${shard%/*} shard_n=${shard#*/}
    case "$shard" in
      [1-9]*/[1-9]*) case "$shard_i$shard_n" in *[!0-9]*) shard_n=0 ;; esac ;;
      *) shard_n=0 ;;
    esac
    if [ "$shard_n" -eq 0 ] || [ "$shard_i" -gt "$shard_n" ]; then
      echo "build.sh test: expected shard I/N with 1 <= I <= N (e.g. 1/2)" >&2; exit 2
    fi
    # the unit job waits for every other one (its timing group): outside the TEST_JOBS count, so
    # TEST_JOBS=1 cannot deadlock
    job_init build/test unit
    rm -f build/test/.checks-done
    # NAME FUNCTION ARGS...: starts it, unless --changed left it out (then with its arguments there)
    test_job() {
      _tj_name=$1; shift
      if [ -n "$changed" ]; then
        _tj_line=$(printf '%s\n' "$changed" | grep -E "^$_tj_name( |\$)") || return 0
        # shellcheck disable=SC2086 # a list of arguments
        set -- "$@" ${_tj_line#"$_tj_name"}
      fi
      test_start "$_tj_name" "$@"
    }
    # the holder with test hooks, which the unit tests and the holder's own (wires) run: first
    test_job hooks build_core_hooks
    # The unit tests are the longest job: then, and their tests start as soon as their binaries
    # exist. Then the slowest jobs first so shorter checks pack cleanly into the sliding pool.
    case $part in
      all) test_job unit test_unit "$shard" ;;
      build) test_job unit-build test_unit_build $unit_pkg ;;
    esac
    if [ "$shard_i" = 1 ] && [ $part != build ]; then
      # DECKHAND_CI_MAC_UNIT=1 (set only by ci.yml's macOS unit job) skips checks already covered by
      # dedicated jobs (window, window-defaults, pi, core-boundary, linux). Local
      # runs stay 100% full.
      if [ "${DECKHAND_CI_MAC_UNIT:-0}" != 1 ]; then
        test_job window test_window
        test_job window-defaults test_window_defaults
        test_job javascript scripts/test-js.sh
      fi
      [ $part != checks ] || test_job unit-small test_unit_small
      test_job guards test_guards
      test_job link-check check_link_minos minos-probe src/coremain
      test_job wires test_wires
      test_job runner-tests test_runner_tests
      test_job targets test_targets
      test_job bindings test_bindings
    fi
    # every job but the unit tests done (the unit job is not counted): their timing group may start
    while [ "$test_active_count" -gt 0 ]; do
      test_reap || sleep 0.1
    done
    : > build/test/.checks-done
    _order=; for _n in $test_order; do [ "$_n" = unit ] || _order="$_order $_n"; done
    test_order="$_order unit" # its summary last
    test_wait || { job_times; exit 1; }
    trap - INT TERM HUP
    job_times
    exit 0 ;;
  *) echo "usage: ./build.sh [release|debug|run|test|fake-app|scenes ARGS]"; exit 1 ;;
esac

verify_app() {
  codesign --verify --deep --strict build/Deckhand.app || { echo "build.sh: build/Deckhand.app does not verify (codesign --verify --deep --strict)"; return 1; }
}
if [ $WITH_CEF = 1 ]; then
  scripts/bundle-app.sh "$CEF" "$MACOS_MIN"
  # what the app ships: the CEF framework (prebuilt) and the helpers
  prepare scripts/check-minos.sh $MACOS_MIN build/Deckhand.app
  # the whole bundle, Deckhand Core.app in it, sealed as macOS will check it (under a second)
  prepare verify_app
  # nothing it loads is outside it, but what is part of macOS: it opens on any Mac
  scripts/check-linked-libs.sh build/Deckhand.app
  prepared
elif [ "$MODE" != test ]; then
  # a bare binary (DECKHAND_NO_CEF): sign with the window identifier so the separate core accepts it,
  # and link build/pi-desk for older scripts
  sign_resolve
  sign_code -i dev.deckhand.app "$OUT"
  rm -f build/pi-desk && ln -s deckhand build/pi-desk
fi

[ "$MODE" = run ] && exec build/deckhand
exit 0
