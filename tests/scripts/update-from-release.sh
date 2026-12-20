#!/bin/sh
# Release only (scripts/release.sh runs it after the zip is made): the new zip is installed by the
# CURRENT release's updater (docs/plans/background-core.md §7.1, §10.1 PR D).
#
# A published release binary cannot be pointed at a local release (its update fixtures and test
# hooks are compiled out, by design: src/core/test_hooks.odin), so "the current release's updater" is
# its source at its tag, built as that tag's update scene builds it (-define:DECKHAND_UPDATE_TEST=true):
#   1. the latest published release's tag (gh, read only; or --prev TAG), checked out in a
#      temporary worktree, its window, session holder (deckhand-core) and background core
#      (deckhand-core-serve) built side by side, as its Deckhand.app holds them (holder_bin_find,
#      core_serve_bin_find): the window starts that core, and the core runs the update (the window
#      shows it), so the core is the binary built with the test define. 0.2.0 and later only: 0.1.6
#      and older were one process (no src/coremain) and are not supported any more;
#   2. a release JSON and download folder (file://) offering VERSION with the new zip itself, its
#      .sha256, and a .sig over the zip and its bundle's CDHash signed with that tag's THROWAWAY
#      test key (the real .sig is checked by release.sh with build/update-sign verify: the same
#      updatesig code; the test build trusts only the test key);
#   3. that window and its core, in test mode with a fake installed Deckhand of the old version (never
#      /Applications), checks, downloads, checks (sha256, signature, names, links, bundle id,
#      version, codesign, CDHash) and swaps in the new bundle;
#   4. the installed bundle is VERSION, verifies (codesign --deep --strict), has CEF and the
#      session holder, and carries no test hooks (scripts/check-release-build.sh);
#   5. the bundle id flip (docs/DEVELOPING.md "The flip"): the zip is signed v3 (--v3, the format
#      releases use since the flip), the installed bundle is dev.deckhand.app, and over a pre-flip
#      $PREV (its WINDOW_IDS lacks dev.deckhand.app) this tree's HOLDER_REV is the flip's 10 in
#      both its places; this tree's core (a test build, with a fake HOME) moves a pre-flip
#      …/pi-desk to …/Deckhand and links it back at its start.
# The tag's binaries (1.: the window, holder, core, its update-sign and test key) are cached in
# ~/Library/Caches/deckhand/update-from-release/<tag>-<odin version>-<fingerprint>/ (the
# fingerprint: odin, clang, the SDK and this script), checked before each use (the tag's commit
# recorded, every file there with its recorded sha256) and built again when anything differs; this
# tree's core for the move test (5.) in build/update-from-release-core/, reused only for the same
# clean commit and fingerprint. --prepare builds both and stops (release.sh starts it in the
# background at its start, so the test after the zip finds them ready).
# Nothing is uploaded, tagged or published; the worktree is removed at the end.
# Usage: tests/scripts/update-from-release.sh ZIP VERSION [--prev vX.Y.Z]
#        tests/scripts/update-from-release.sh --prepare [--prev vX.Y.Z]
set -eu
umask 022 # the fixtures' modes as on CI, whatever the user's umask (as fresh-build.sh)
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
cd "$ROOT"
USAGE="usage: tests/scripts/update-from-release.sh ZIP VERSION [--prev vX.Y.Z] | --prepare [--prev-only] [--prev vX.Y.Z]"
PREPARE=0 PREV_ONLY=0 ZIP="" VERSION=""
if [ "${1:-}" = --prepare ]; then
  PREPARE=1
  shift
else
  [ $# -ge 2 ] || { echo "$USAGE" >&2; exit 2; }
  ZIP=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
  VERSION=$2
  shift 2
  [ -s "$ZIP" ] || { echo "update-from-release: no zip at $ZIP" >&2; exit 1; }
fi
PREV=""
while [ $# -gt 0 ]; do
  case "$1" in
    --prev) PREV=${2:?--prev needs a tag}; shift 2 ;;
    --prev-only) [ $PREPARE = 1 ] || { echo "update-from-release: --prev-only requires --prepare" >&2; exit 2; }; PREV_ONLY=1; shift ;;
    *) echo "$USAGE" >&2; exit 2 ;;
  esac
done
REPO=$(sed -n 's/^UPDATE_REPO :: "\(.*\)"$/\1/p' src/core/update_core.odin)
if [ -z "$PREV" ]; then
  command -v gh >/dev/null || { echo "update-from-release: gh is needed to find the current release (or pass --prev vX.Y.Z)" >&2; exit 1; }
  PREV=$(gh release view --repo "$REPO" --json tagName -q .tagName)
fi
printf %s "$PREV" | grep -Eq '^v[0-9]+\.[0-9]+\.[0-9]+$' || { echo "update-from-release: the current release's tag is '$PREV'" >&2; exit 1; }
PREV_COMMIT=$(git rev-parse -q --verify "refs/tags/$PREV^{commit}") || { echo "update-from-release: no tag $PREV here (git fetch --tags)" >&2; exit 1; }
PREV_V=${PREV#v}
[ "$PREV_V" != "$VERSION" ] || { echo "update-from-release: $VERSION is already the current release" >&2; exit 1; }
git cat-file -e "$PREV_COMMIT:src/coremain" 2>/dev/null || { echo "update-from-release: $PREV has no separate core (0.1.6 and older): not supported" >&2; exit 1; }

# --- the caches' keys: the toolchain and this script (its build recipes) ------------------------
ODIN_V=$(odin version)
FP=$({ printf '%s\n' "$ODIN_V"; odin root; clang --version; xcrun --sdk macosx --show-sdk-build-version; uname -sm; cat "$0"; } | shasum -a 256 | cut -c1-16)
PREV_CACHE="$HOME/Library/Caches/deckhand/update-from-release/$PREV-${ODIN_V##* }-$FP"
PREV_FILES="deckhand deckhand-core deckhand-core-serve update-sign test.key"
CORE_CACHE="$ROOT/build/update-from-release-core"
COMMIT=$(git rev-parse HEAD)
CORE_KEY="$COMMIT $FP"
[ -z "$(git status --porcelain --untracked-files=normal)" ] || CORE_KEY="" # a changed tree: never reused

# DIR FILE...: DIR holds each FILE with the exact sha256 listing recorded in DIR/SHA256SUMS
# (fresh shasum compared whole, never shasum -c which ignores malformed lines when another passes)
cache_files_ok() {
  _d=$1; shift
  [ -s "$_d/SHA256SUMS" ] || return 1
  for _f in "$@"; do [ -s "$_d/$_f" ] || return 1; done
  _got=$(cd "$_d" && shasum -a 256 "$@") || return 1
  [ "$_got" = "$(cat "$_d/SHA256SUMS")" ]
}
# shellcheck disable=SC2086 # PREV_FILES: one name per word
prev_ok() { [ "$(cat "$PREV_CACHE/commit" 2>/dev/null)" = "$PREV_COMMIT" ] && cache_files_ok "$PREV_CACHE" $PREV_FILES; }
core_ok() { [ -n "$CORE_KEY" ] && [ "$(cat "$CORE_CACHE/key" 2>/dev/null)" = "$CORE_KEY" ] && cache_files_ok "$CORE_CACHE" deckhand-core-serve; }

# the tag's binaries, built in a temporary worktree (removed however this ends) into a new folder,
# renamed in when whole
prev_build() (
  _new="$PREV_CACHE.new.$$"
  _wt=$(mktemp -d "$ROOT/build/update-from-release-prev.XXXXXX")
  trap 'git worktree remove --force "$_wt/src" >/dev/null 2>&1 || true; rm -rf "$_wt" "$_new"' EXIT
  rm -rf "$_new"
  mkdir -p "$_new"
  git worktree add --detach "$_wt/src" "$PREV_COMMIT" >/dev/null 2>&1 || { echo "update-from-release: cannot check out $PREV" >&2; exit 1; }
  if ! (cd "$_wt/src" && prev_build_in "$_new" "$_wt") > "$ROOT/build/update-from-release-prev.log" 2>&1; then
    tail -20 "$ROOT/build/update-from-release-prev.log"
    echo "update-from-release: $PREV did not build (log: $ROOT/build/update-from-release-prev.log)" >&2
    exit 1
  fi
  printf '%s\n' "$PREV_COMMIT" > "$_new/commit"
  # shellcheck disable=SC2086 # one name per word
  (cd "$_new" && shasum -a 256 $PREV_FILES > SHA256SUMS)
  rm -rf "$PREV_CACHE"
  mv "$_new" "$PREV_CACHE"
)
# in the tag's worktree: its native libraries, then its window, holder and core with
# DECKHAND_UPDATE_TEST=true (as its tests/scripts/update.sh builds them), its signer and test key.
# The quick way: its submodules, the vendor scripts its build.sh runs (scripts/build-*.sh: the
# vendor cache), its build.sh's own native-library rules, then the four compiles at once (test
# binaries, one LLVM module per file). Anything failing there: the full way, as before (its
# DECKHAND_NO_CEF=1 ./build.sh debug, then each compile in turn).
prev_build_in() { # OUT SCRATCH
  export MACOSX_DEPLOYMENT_TARGET=14.0
  if ! prev_build_quick "$1" "$2"; then
    echo "update-from-release: the quick build failed (above): the full one"
    DECKHAND_NO_CEF=1 DECKHAND_SIGN_IDENTITY=- ./build.sh debug &&
      odin build src -out:"$1/deckhand" -define:DECKHAND_UPDATE_TEST=true -minimum-os-version:14.0 &&
      odin build src/holder -out:"$1/deckhand-core" -minimum-os-version:14.0 &&
      prev_coremain_shim &&
      odin build src/coremain -out:"$1/deckhand-core-serve" -define:DECKHAND_UPDATE_TEST=true -minimum-os-version:14.0 &&
      odin build tools/update-sign -out:"$1/update-sign" || return 1
  fi
  # the identifiers the window and the core check in each other (trust.WINDOW_IDS, the core's)
  codesign -f -s - -i dev.deckhand.core "$1/deckhand-core" &&
    codesign -f -s - -i dev.deckhand.core "$1/deckhand-core-serve" &&
    codesign -f -s - -i dev.pi-desk.app "$1/deckhand" &&
    cp tests/update/test-key.txt "$1/test.key" && chmod 600 "$1/test.key"
}
# the core's Obj-C shim (its build.sh's build_core makes it; fake-app does not)
prev_coremain_shim() {
  clang -c -O2 -Wall -fobjc-arc -mmacosx-version-min=14.0 src/coremain/core_macos.m -o build/dh_coremain.o &&
    ar rcs build/dh_coremain.a build/dh_coremain.o
}
prev_build_quick() { # OUT SCRATCH
  mkdir -p build
  git submodule update --init vendor/sokol-odin vendor/clay || return 1
  # its build.sh's vendor scripts (not libghostty-vt's: prebuilt) and native-library rules
  # shellcheck disable=SC2016 # written for that script, expanded there
  { echo 'set -eu'
    grep -E '^scripts/build-[a-z-]+\.sh$' build.sh | grep -v build-ghostty
    for f in build_text build_platform build_editor build_frames; do sed -n "/^$f() {/,/^}/p" build.sh; done
    echo 'p=; for f in build_text build_platform build_editor build_frames; do $f & p="$p $!"; done'
    echo 'for i in $p; do wait $i; done'
  } > "$2/natives.sh"
  sh "$2/natives.sh" && prev_coremain_shim || return 1
  _p=
  odin build src -out:"$1/deckhand" -define:DECKHAND_UPDATE_TEST=true -minimum-os-version:14.0 -internal-module-per-file & _p="$_p $!"
  odin build src/holder -out:"$1/deckhand-core" -minimum-os-version:14.0 -internal-module-per-file & _p="$_p $!"
  odin build src/coremain -out:"$1/deckhand-core-serve" -define:DECKHAND_UPDATE_TEST=true -minimum-os-version:14.0 -internal-module-per-file & _p="$_p $!"
  odin build tools/update-sign -out:"$1/update-sign" & _p="$_p $!"
  _rc=0
  for _i in $_p; do wait "$_i" || _rc=1; done
  return $_rc
}
# this tree's core (a test build) for the move test, beside the cache folder, renamed in when built
core_build() {
  mkdir -p "$CORE_CACHE"
  rm -f "$CORE_CACHE/key" "$CORE_CACHE/SHA256SUMS"
  : > "$CORE_CACHE/build.log"
  # ensure the core's Obj-C shim exists if --prepare runs standalone on a fresh checkout
  if [ ! -f "$ROOT/build/dh_coremain.a" ] || [ "$ROOT/src/coremain/core_macos.m" -nt "$ROOT/build/dh_coremain.a" ]; then
    clang -c -O2 -Wall -fobjc-arc -mmacosx-version-min=14.0 "$ROOT/src/coremain/core_macos.m" -o "$ROOT/build/.dh_coremain.$$.o" >> "$CORE_CACHE/build.log" 2>&1 || return 1
    ar rcs "$ROOT/build/.dh_coremain.$$.a" "$ROOT/build/.dh_coremain.$$.o" >> "$CORE_CACHE/build.log" 2>&1 || { rm -f "$ROOT/build/.dh_coremain.$$.o" "$ROOT/build/.dh_coremain.$$.a"; return 1; }
    rm -f "$ROOT/build/.dh_coremain.$$.o"
    mv -f "$ROOT/build/.dh_coremain.$$.a" "$ROOT/build/dh_coremain.a"
  fi
  odin build src/coremain -out:"$CORE_CACHE/.deckhand-core-serve.new" -minimum-os-version:14.0 -internal-module-per-file >> "$CORE_CACHE/build.log" 2>&1 || return 1
  mv -f "$CORE_CACHE/.deckhand-core-serve.new" "$CORE_CACHE/deckhand-core-serve"
  (cd "$CORE_CACHE" && shasum -a 256 deckhand-core-serve > SHA256SUMS)
  # stamp only if HEAD is still COMMIT and the worktree stayed clean through the build
  if [ -n "$CORE_KEY" ] && [ "$(git rev-parse HEAD)" = "$COMMIT" ] && [ -z "$(git status --porcelain --untracked-files=normal)" ]; then
    printf '%s\n' "$CORE_KEY" > "$CORE_CACHE/key"
  fi
}
# both at once, each only when its cache does not check out (--prev-only: skip this tree's core
# while build.sh is writing build/)
PREV_PID="" CORE_PID=""
stop_builders() {
  for _p in $PREV_PID $CORE_PID; do kill "$_p" 2>/dev/null || true; done
  for _p in $PREV_PID $CORE_PID; do wait "$_p" 2>/dev/null || true; done
  PREV_PID="" CORE_PID=""
}
trap 'stop_builders; exit 130' INT TERM
PREV_OK=1 CORE_OK=1
prev_ok || { echo "update-from-release: building $PREV's updater ($PREV_CACHE)"; prev_build & PREV_PID=$!; PREV_OK=0; }
if [ $PREV_ONLY = 0 ]; then
  core_ok || { core_build & CORE_PID=$!; CORE_OK=0; }
fi
if [ $PREV_OK = 0 ]; then
  wait "$PREV_PID" || { PREV_PID=""; stop_builders; exit 1; }
  PREV_PID=""
fi
if [ $CORE_OK = 0 ]; then
  wait "$CORE_PID" || { CORE_PID=""; stop_builders; echo "update-from-release: this tree's core did not build (log: $CORE_CACHE/build.log)" >&2; exit 1; }
  CORE_PID=""
fi
trap - INT TERM
prev_ok || { echo "update-from-release: $PREV's cached updater does not check out after its build ($PREV_CACHE)" >&2; exit 1; }
if [ $PREV_ONLY = 1 ]; then
  echo "update-from-release: $PREV's updater is ready"
  exit 0
fi
{ [ -z "$CORE_KEY" ] && cache_files_ok "$CORE_CACHE" deckhand-core-serve || core_ok; } ||
  { echo "update-from-release: this tree's core is not there after its build ($CORE_CACHE)" >&2; exit 1; }
if [ $PREPARE = 1 ]; then
  echo "update-from-release: $PREV's updater and this tree's core are ready"
  exit 0
fi

W="$ROOT/build/update-from-release"
rm -rf "$W"
mkdir -p "$W"
chmod 700 "$W"
B="$W/bin"
RUN=$(mktemp -d "${TMPDIR:-/tmp}/dkufr.XXXXXX") # the holder's socket path must fit in sun_path
cleanup() {
  # its core, holder or relaunch helper, if one outlived the window (they all run with --run $RUN)
  for p in $(pgrep -f -- "--run $RUN" || true); do kill -9 "$p" 2>/dev/null || true; done
  rm -rf "$RUN"
}
trap cleanup EXIT
echo "update-from-release: $PREV's updater installs $VERSION ($ZIP)"
mkdir -p "$B" "$W/keys"
chmod 700 "$W/keys"
for f in deckhand deckhand-core deckhand-core-serve; do cp -c "$PREV_CACHE/$f" "$B/$f"; done
cp -c "$PREV_CACHE/update-sign" "$W/update-sign"
cp "$PREV_CACHE/test.key" "$W/keys/test.key"
chmod 600 "$W/keys/test.key"

# the release, as the old updater would find it on GitHub
NAME=$(basename "$ZIP")
D="$W/rel/download/v$VERSION"
mkdir -p "$D" "$W/x"
cp "$ZIP" "$D/$NAME"
ditto -x -k "$D/$NAME" "$W/x" # the copy: the one signed and offered
CDHASH=$(codesign -d -vvv "$W/x/Deckhand.app" 2>&1 | sed -n 's/^CDHash=//p' | head -1)
[ -n "$CDHASH" ] || { echo "update-from-release: the zip's Deckhand.app has no CDHash" >&2; exit 1; }
rm -rf "$W/x"
# v3, as release.sh signs since the flip: the old updater must take that format (every 0.2.0+ does)
"$W/update-sign" sign --v3 "$W/keys/test.key" "$VERSION" "$D/$NAME" "$CDHASH" "$D/$NAME.sig" >/dev/null
(cd "$D" && shasum -a 256 "$NAME" > "$NAME.sha256")
printf '{"tag_name":"v%s","draft":false,"prerelease":false,"html_url":"https://example.invalid/","assets":[{"name":"%s","size":%s},{"name":"%s.sig","size":%s},{"name":"%s.sha256","size":%s}]}\n' \
  "$VERSION" "$NAME" "$(stat -f%z "$D/$NAME")" "$NAME" "$(stat -f%z "$D/$NAME.sig")" "$NAME" "$(stat -f%z "$D/$NAME.sha256")" > "$W/rel/latest.json"

# a fake installed Deckhand of the old version (the old updater replaces only this)
I="$W/install/Deckhand.app"
mkdir -p "$I/Contents/MacOS"
cp /usr/bin/true "$I/Contents/MacOS/Deckhand"
cat > "$I/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>dev.pi-desk.app</string>
<key>CFBundleExecutable</key><string>Deckhand</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$PREV_V</string>
<key>CFBundleVersion</key><string>$PREV_V</string>
</dict></plist>
PLIST
codesign --force --sign - "$I" 2>/dev/null

cat > "$W/script.txt" <<SCRIPT
# the current release's window and core ($PREV) install $VERSION (tests/scripts/update-from-release.sh)
wait 1500
waitstate 10000 update.available true
assert_state update.latest $VERSION
# what the update bar's Download button sends (0.26.1 and later draw it in Lua: no update_go id)
ui_command {"type":"update_download"}
waitstate 240000 update.phase ready
ui_command {"type":"update_install"}
waitstate 10000 update.phase installed
quit
SCRIPT
mkdir -p "$W/home" "$W/data"
HOME="$W/home" SHELL=/bin/sh DECKHAND_SCRIPT="$W/script.txt" DECKHAND_DATA_DIR="$W/data" DECKHAND_RUNTIME_DIR="$RUN" \
  DECKHAND_UPDATE_URL="file://$W/rel/latest.json" DECKHAND_UPDATE_DOWNLOAD="file://$W/rel/download/" \
  DECKHAND_UPDATE_VERSION="$PREV_V" DECKHAND_UPDATE_APP="$I" \
  "$B/deckhand" > "$W/run.log" 2>&1 || true
# the core's own log (the download, the checks, the swap), without its control token
if [ -f "$RUN/core.log" ]; then grep -v '^export DECKHAND_SOCKET=' "$RUN/core.log" > "$W/core.log" || true; fi

fail=0
grep -E "ASSERT FAILED|TIMEOUT|done:" "$W/run.log" || true
if grep -qE "ASSERT FAILED|TIMEOUT|no element|unknown command" "$W/run.log" || ! grep -q "done:" "$W/run.log"; then fail=1; fi
v=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$I/Contents/Info.plist" 2>/dev/null || true)
[ "$v" = "$VERSION" ] || { echo "update-from-release: the install is $v, not $VERSION"; fail=1; }
codesign --verify --deep --strict "$I" || { echo "update-from-release: the installed bundle does not verify"; fail=1; }
[ -d "$I/Contents/Frameworks/Chromium Embedded Framework.framework" ] || { echo "update-from-release: no CEF in the installed bundle"; fail=1; }
CORE="$I/Contents/Helpers/Deckhand Core.app"
[ -x "$CORE/Contents/MacOS/deckhand-core" ] || { echo "update-from-release: no session holder (Deckhand Core.app) in the installed bundle"; fail=1; }
scripts/check-release-build.sh "$I/Contents/MacOS/Deckhand" "$CORE/Contents/MacOS/deckhand-core" "$CORE/Contents/MacOS/deckhand" || fail=1
# the flip (5. above)
id=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$I/Contents/Info.plist" 2>/dev/null || true)
[ "$id" = dev.deckhand.app ] || { echo "update-from-release: the installed bundle id is '$id', not dev.deckhand.app"; fail=1; }
if ! git show "$PREV_COMMIT:src/trust/trust.odin" | grep -Eq '^WINDOW_IDS ::.*"dev\.deckhand\.app"'; then
  for f in src/holder/holder.odin src/core/holder_install.odin; do
    grep -Eq '^HOLDER_REV :: 10( |$)' "$f" || { echo "update-from-release: over pre-flip $PREV, $f's HOLDER_REV is not the flip's 10"; fail=1; }
  done
fi
MH="$W/move-home"
MD="$MH/Library/Application Support"
mkdir -p "$MD/pi-desk"
printf '{}\n' > "$MD/pi-desk/workspace.json"
MRUN=$(mktemp -d "${TMPDIR:-/tmp}/dkufm.XXXXXX")
# no script and no DECKHAND_DATA_DIR (data_dir_migrate runs then); an unusable --data makes it
# refuse at its instance lock right after the move, so no core is left running
env -u DECKHAND_SCRIPT -u DECKHAND_DATA_DIR -u PI_DESK_SCRIPT -u PI_DESK_DATA_DIR HOME="$MH" \
  "$CORE_CACHE/deckhand-core-serve" serve --run "$MRUN" --data /dev/null/no-data-dir > "$W/move.log" 2>&1 || true
{ [ -L "$MD/pi-desk" ] && [ "$(readlink "$MD/pi-desk")" = "$MD/Deckhand" ] && [ -f "$MD/Deckhand/workspace.json" ]; } ||
  { echo "update-from-release: the core did not move pi-desk to Deckhand with a link back (log: $W/move.log)"; fail=1; }
rm -rf "$MRUN" "$MH"
if [ $fail = 1 ]; then echo "update-from-release: FAILED (logs: $W/run.log, $W/core.log)"; exit 1; fi
rm -rf "$W/install" "$W/rel"
echo "update-from-release: $PREV's updater installed $VERSION"
