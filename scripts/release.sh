#!/bin/sh
# Make a Deckhand release, on the release signer's Mac, in one command (docs/DEVELOPING.md,
# "Releases"): checks, CI's tests passed at exactly the tag's commit (or the tests here:
# --run-tests), the build (with CEF), the version in Info.plist, code signing
# (optional Developer ID and notarization), the zip and its SHA-256, the updater's signature
# (.sig) from the bundle just built, the Linux core's tarball that CI built for the tag
# (scripts/release-linux.sh: downloaded, checked against CI's sha256, signed here), then a DRAFT
# GitHub Release with the six files, whose .sigs are downloaded again and verified against the
# local files. Publish the draft on GitHub.
#
# Usage: scripts/release.sh --version X.Y.Z [--prepare | --no-upload | --upload-only] [--key FILE]
#                           [--repo OWNER/NAME [--allow-other-repo]] [--rotating-from OLDPUB]
#                           [--prev vX.Y.Z | --skip-prev-updater] [--run-tests] [--fast-codegen]
#   --version      the version; HEAD must be exactly the tag vX.Y.Z (git describe
#                  --exact-match), already pushed to the release repository
#   --prepare      only the slow parts, right after tagging while CI runs (no CI gate, nothing
#                  signed for release or uploaded): the release build (DECKHAND_RELEASE=1, checked as
#                  below) and the current release's updater (tests/scripts/update-from-release.sh
#                  --prepare). The release.sh --version X.Y.Z that follows reuses both
#   --no-upload    a dry run: everything into dist/, nothing uploaded (gh still reads CI's runs)
#   --upload-only  draft what an earlier --no-upload run left in dist/ (checked again first)
#   --run-tests    run the tests here (./build.sh test, then the time budgets at their limits as a
#                  warning) instead of requiring CI's
#   --fast-codegen (or DECKHAND_RELEASE_FAST_CODEGEN=1) the release compiles with one LLVM module
#                  per file instead of per package (build.sh): about a minute faster, but it
#                  CHANGES THE SHIPPED CODE (no inlining across files within a package)
#   --key FILE     the update key (default: $DECKHAND_UPDATE_KEY_FILE, else
#                  ~/.config/deckhand/update.key); a 600 file of yours in a private folder,
#                  read only by build/update-sign
#   --repo         the GitHub repository (default: $DECKHAND_RELEASE_REPO, else UPDATE_REPO in
#                  src/core/update_core.odin, the repository the app's updater reads)
#   --allow-other-repo
#                  release to a repository that is not UPDATE_REPO (a fork, a test): installed
#                  copies never look there
#   --prev TAG     the current release whose updater must install the new zip
#                  (tests/scripts/update-from-release.sh; default: the latest published one, by gh;
#                  its build is cached and starts in the background before the release build)
#   --skip-prev-updater
#                  leave that test out (only when there is no earlier release to test with)
#   --rotating-from OLDPUB
#                  the key-rotation bridge release only: this checkout's UPDATE_PUBLIC_KEY is the
#                  NEW key, and the release is signed with the OLD key (--key OLDFILE, whose
#                  public half must be OLDPUB), the one installed copies trust
#
# Refuses, before building anything, unless: X.Y.Z (no pre-releases: the updater never offers
# them); the worktree is clean (no changes, no untracked files); HEAD is exactly the tag vX.Y.Z;
# src/core/update_key.odin has a real key; the key file's public half is that key; the CI workflow
# (.github/workflows/ci.yml) has a successful run, for a push or by hand (workflow_dispatch), at
# exactly HEAD's commit (unless --run-tests or --prepare; a pull request's run does not count: it
# runs only some of the jobs). After the build: the app's main executable holds UPDATE_PUBLIC_KEY
# and not the test key, and no binary holds a test hook (scripts/check-release-build.sh: env
# overrides, test mode, --print-token).
#
# The release build is reused, not built again, when build/release-build.stamp says build/ holds
# one of exactly this commit, made from a clean tree with the same flags and toolchain (odin,
# clang, the SDK, node), and build/Deckhand.app still has the CDHash recorded then and verifies
# (codesign --deep --strict); release.sh always ensures the release signature on the staged copy,
# and every check after the build runs all the same.
#
# Code signing, from the environment (never printed): MACOS_CERT_P12 (base64 of a .p12 with a
#   "Developer ID Application" identity) and MACOS_CERT_PASSWORD: Developer ID signature,
#   hardened runtime, the entitlements in scripts/entitlements/. Plus APPLE_ID, APPLE_TEAM_ID
#   and APPLE_APP_PASSWORD (an app-specific password): notarized and stapled. Without them:
#   signed with DECKHAND_SIGN_IDENTITY from the login keychain (scripts/sign.sh; default the
#   self-signed "Deckhand Self-Signed"), as build.sh already does, not notarized; the notes say how
#   to open it. Refused when that identity is not in the keychain (never a silent ad-hoc
#   release: macOS would forget the users' privacy grants at the update). DECKHAND_SIGN_IDENTITY=-
#   asks for an ad-hoc release on purpose. A "Developer ID Application: ..." identity there is
#   signed like MACOS_CERT_P12's (hardened runtime, timestamp).
#
# Writes dist/deckhand-<version>-macos-arm64.zip (holding Deckhand.app), its .sha256, its .sig,
# dist/deckhand-core-<version>-linux-x86_64.tar.gz with its .sha256 and .sig, and release-notes.md.
# The Linux tarball comes from the "Linux release tarball" workflow (.github/workflows/
# release-linux.yml) run that the tag's push started: release.sh checks before building that it
# has not failed, and after the Mac files that it passed.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"

VERSION="" UPLOAD=1 PACKAGE=1 ROTATING_FROM="" ALLOW_OTHER_REPO=0 SKIP_PREV=0 PREV_TAG="" PREPARE=0 RUN_TESTS=0
KEY=${DECKHAND_UPDATE_KEY_FILE:-$HOME/.config/deckhand/update.key}
# the key's place before the rename (0.2.0): used, with a warning, while the new one is missing
if [ -z "${DECKHAND_UPDATE_KEY_FILE:-}" ] && [ ! -e "$KEY" ] && [ -e "$HOME/.config/pi-desk/update.key" ]; then
  KEY=$HOME/.config/pi-desk/update.key
  echo "release: warning: using the key at its old place, $KEY; move it to ~/.config/deckhand/ (mkdir -m 700 ~/.config/deckhand && mv \"$KEY\" ~/.config/deckhand/)" >&2
fi
# the repository: the one the app's updater reads (src/core/update_core.odin's UPDATE_REPO)
APP_REPO=$(sed -n 's/^UPDATE_REPO :: "\(.*\)"$/\1/p' src/core/update_core.odin)
[ -n "$APP_REPO" ] || { echo "release: no UPDATE_REPO in src/core/update_core.odin" >&2; exit 1; }
REPO=${DECKHAND_RELEASE_REPO:-$APP_REPO}
while [ $# -gt 0 ]; do
  case "$1" in
    --version) VERSION=${2:?--version needs a value}; shift 2 ;;
    --no-upload) UPLOAD=0; shift ;;
    --upload-only) PACKAGE=0; shift ;;
    --prepare) PREPARE=1; shift ;;
    --run-tests) RUN_TESTS=1; shift ;;
    --fast-codegen) DECKHAND_RELEASE_FAST_CODEGEN=1; export DECKHAND_RELEASE_FAST_CODEGEN; shift ;;
    --key) KEY=${2:?--key needs a file}; shift 2 ;;
    --repo) REPO=${2:?--repo needs OWNER/NAME}; shift 2 ;;
    --rotating-from) ROTATING_FROM=${2:?--rotating-from needs the old public key}; shift 2 ;;
    --allow-other-repo) ALLOW_OTHER_REPO=1; shift ;;
    --prev) PREV_TAG=${2:?--prev needs a tag}; shift 2 ;;
    --skip-prev-updater) SKIP_PREV=1; shift ;;
    -h|--help) sed -n '2,/^set -eu/p' "$0" | sed '$d'; exit 0 ;;
    *) echo "release: unknown argument $1" >&2; exit 2 ;;
  esac
done
if [ "$REPO" != "$APP_REPO" ] && [ $ALLOW_OTHER_REPO = 0 ]; then
  echo "release: $REPO (from --repo or DECKHAND_RELEASE_REPO) is not the repository the app updates from ($APP_REPO, UPDATE_REPO in src/core/update_core.odin): installed copies would never see this release. Pass --allow-other-repo if that is what you want" >&2
  exit 1
fi
if [ $PACKAGE = 0 ] && [ $UPLOAD = 0 ]; then
  echo "release: --upload-only and --no-upload leave nothing to do" >&2; exit 2
fi
if [ $PREPARE = 1 ]; then
  [ $PACKAGE = 1 ] || { echo "release: --prepare builds; --upload-only builds nothing" >&2; exit 2; }
  [ $RUN_TESTS = 0 ] || { echo "release: --prepare runs no tests (--run-tests goes with the release itself)" >&2; exit 2; }
  UPLOAD=0
fi
if [ "$(uname -s)-$(uname -m)" != Darwin-arm64 ]; then
  echo "release: macOS arm64 only (the browser tab's CEF is wired up for arm64)" >&2; exit 1
fi
if [ "${DECKHAND_NO_CEF:-0}" = 1 ]; then
  echo "release: DECKHAND_NO_CEF=1 is for development builds, never a release" >&2; exit 1
fi

# --- what is released: a clean tree at exactly the tag ----------------------------------------
VERSION=${VERSION#v}
case "$VERSION" in *-*|*+*) echo "release: $VERSION is a pre-release: Deckhand releases X.Y.Z only (the updater never offers pre-releases)" >&2; exit 1 ;; esac
if ! printf %s "$VERSION" | grep -Eq '^(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})$'; then
  echo "release: --version X.Y.Z is needed (got '$VERSION')" >&2
  exit 1
fi
TAG="v$VERSION"
PLIST_VERSION=$VERSION
if [ -n "$(git status --porcelain --untracked-files=normal)" ]; then
  echo "release: the worktree is not clean (commit or remove every change and untracked file first)" >&2
  exit 1
fi
AT=$(git describe --tags --exact-match --match "$TAG" HEAD 2>/dev/null || true)
[ "$AT" = "$TAG" ] || { echo "release: HEAD is not exactly the tag $TAG (git tag $TAG at the commit to release, push it, check it out)" >&2; exit 1; }

# --- the update key: real, and the one this checkout's app trusts ----------------------------
APP_PUB=$(sed -n 's/^UPDATE_PUBLIC_KEY :: "\(.*\)"$/\1/p' src/core/update_key.odin)
case "$APP_PUB" in
  ""|PLACEHOLDER*) echo "release: src/core/update_key.odin still has the placeholder update key: put the real public key in first (docs/DEVELOPING.md, \"Update signing\")" >&2; exit 1 ;;
esac
mkdir -p build
[ -x build/update-sign ] && [ ! tools/update-sign/main.odin -nt build/update-sign ] && [ ! src/updatesig/updatesig.odin -nt build/update-sign ] ||
  odin build tools/update-sign -out:build/update-sign
KEY_PUB=$(build/update-sign pubkey "$KEY") || { echo "release: the update key file is not usable: $KEY" >&2; exit 1; }
# SIGN_PUB: the public key the .sig must verify under (the one installed copies trust)
if [ -z "$ROTATING_FROM" ]; then
  [ "$KEY_PUB" = "$APP_PUB" ] ||
    { echo "release: the key file's public half is not src/core/update_key.odin's UPDATE_PUBLIC_KEY (wrong key, or a checkout from before a key rotation)" >&2; exit 1; }
  SIGN_PUB=$APP_PUB
else
  [ "$ROTATING_FROM" != "$APP_PUB" ] ||
    { echo "release: --rotating-from is the old key, and src/core/update_key.odin already has the new one: they are the same here" >&2; exit 1; }
  [ "$KEY_PUB" = "$ROTATING_FROM" ] ||
    { echo "release: --rotating-from: the key file's public half is not OLDPUB (sign the bridge release with the old key)" >&2; exit 1; }
  echo "release: key rotation bridge release: signed with the old key, the app trusts the new one"
  SIGN_PUB=$ROTATING_FROM
fi

DIST=dist
# the app, and the release files the updater looks for: read from its source, never typed here
# (src/core/update_core.odin UPDATE_APP; src/updatesig/updatesig.odin ZIP_PREFIX and ZIP_SUFFIX)
APP_NAME=$(sed -n 's/^UPDATE_APP :: "\(.*\)"$/\1/p' src/core/update_core.odin)
ZIP_PREFIX=$(sed -n 's/^ZIP_PREFIX :: "\(.*\)"$/\1/p' src/updatesig/updatesig.odin)
ZIP_SUFFIX=$(sed -n 's/^ZIP_SUFFIX :: "\(.*\)"$/\1/p' src/updatesig/updatesig.odin)
case "$APP_NAME" in */*|"") echo "release: no usable UPDATE_APP in src/core/update_core.odin" >&2; exit 1 ;; *.app) ;; *) echo "release: UPDATE_APP in src/core/update_core.odin is not an .app" >&2; exit 1 ;; esac
case "$ZIP_PREFIX" in */*|"") echo "release: no usable ZIP_PREFIX in src/updatesig/updatesig.odin" >&2; exit 1 ;; esac
case "$ZIP_SUFFIX" in */*|"") echo "release: no usable ZIP_SUFFIX in src/updatesig/updatesig.odin" >&2; exit 1 ;; *.zip) ;; *) echo "release: ZIP_SUFFIX in src/updatesig/updatesig.odin does not end in .zip" >&2; exit 1 ;; esac
NAME="$ZIP_PREFIX$VERSION${ZIP_SUFFIX%.zip}"
NOTES="$DIST/release-notes.md"
# the Linux core's tarball (src/updatesig/updatesig.odin LINUX_TAR_PREFIX and LINUX_TAR_SUFFIX;
# scripts/release-linux.sh)
LINUX_TAR="$(sed -n 's/^LINUX_TAR_PREFIX :: "\(.*\)"$/\1/p' src/updatesig/updatesig.odin)$VERSION$(sed -n 's/^LINUX_TAR_SUFFIX :: "\(.*\)"$/\1/p' src/updatesig/updatesig.odin)"
case "$LINUX_TAR" in "deckhand-core-$VERSION-linux-x86_64.tar.gz") ;; *) echo "release: no usable LINUX_TAR_PREFIX/SUFFIX in src/updatesig/updatesig.odin" >&2; exit 1 ;; esac
COMMIT=$(git rev-parse HEAD)

TMP=$(mktemp -d "${TMPDIR:-/tmp}/deckhand-release.XXXXXX")
KC=""
OLD_KEYCHAINS=""
PREV_PID=""
HOOKS_PID=""
LINUX_PID=""
UPDATE_PID=""
STAGED=0
# Launch a background job in its own process group (PGID == PID via setsid+execvp) so cleanup can
# stop the entire descendant tree (odin, clang, ditto, deckhand), never leaving orphan writers.
bg_run() { # LOG CMD...
  _bg_log=$1; shift
  python3 -I -S -c 'import os, sys; os.setsid(); os.execvp(sys.argv[1], sys.argv[1:])' "$@" > "$_bg_log" 2>&1 &
  BG_PID=$!
}
kill_bg() { # PID...
  for _pid in "$@"; do
    kill -TERM -- "-$_pid" 2>/dev/null || kill -TERM "$_pid" 2>/dev/null || true
  done
  for _pid in "$@"; do
    wait "$_pid" 2>/dev/null || true
    kill -KILL -- "-$_pid" 2>/dev/null || true
  done
}
cleanup() {
  # shellcheck disable=SC2086 # space-separated list of active PIDs
  kill_bg $PREV_PID $HOOKS_PID $LINUX_PID $UPDATE_PID
  PREV_PID="" HOOKS_PID="" LINUX_PID="" UPDATE_PID=""
  if [ -n "$KC" ]; then
    # shellcheck disable=SC2086 # the saved search list, one path per word
    [ -n "$OLD_KEYCHAINS" ] && security list-keychains -d user -s $OLD_KEYCHAINS >/dev/null 2>&1 || true
    security delete-keychain "$KC" >/dev/null 2>&1 || true
    KC=""
  fi
  [ -z "$TMP" ] || rm -rf "$TMP"
  TMP=""
}
trap cleanup EXIT
trap 'cleanup; exit 130' INT TERM

if [ $PACKAGE = 1 ]; then
# --- the signing identity: in the keychain, or ad hoc only when asked (scripts/sign.sh) --------
. scripts/sign.sh
if [ -z "${MACOS_CERT_P12:-}" ] || [ -z "${MACOS_CERT_PASSWORD:-}" ]; then
  DECKHAND_SIGN_REQUIRED=1
  export DECKHAND_SIGN_REQUIRED # build.sh's bundle-app.sh signs with it too
  sign_resolve || exit 1
  [ "$SIGN_AS" != - ] || echo "release: DECKHAND_SIGN_IDENTITY=-: an AD-HOC release, on purpose (users are asked for their privacy grants again)" >&2
fi
if [ $PREPARE = 0 ]; then
# --- the Linux tarball's CI run: there and not failed, before the long build ------------------
scripts/release-linux.sh --preflight --version "$VERSION" --commit "$COMMIT" --repo "$REPO" ||
  { echo "release: the Linux core's tarball is not on its way (above)" >&2; exit 1; }
# --- the tests: CI's, passed at exactly this commit (--run-tests: here, below) ---------------
if [ $RUN_TESTS = 0 ]; then
  command -v gh >/dev/null || { echo "release: gh (GitHub CLI) is needed to find CI's run (or --run-tests)" >&2; exit 1; }
  # newest first; each row: id, event, headSha, status, conclusion (argv only, read as data)
  CI_ROWS=$(gh run list --repo "$REPO" --workflow ci.yml --commit "$COMMIT" --limit 50 \
    --json databaseId,event,headSha,status,conclusion \
    --jq '.[] | [.databaseId, .event, .headSha, .status, .conclusion] | @tsv') ||
    { echo "release: gh run list failed for the CI workflow (ci.yml)" >&2; exit 1; }
  CI_OK="" CI_GOING="" CI_FAILED=""
  TABS=$(printf '\t')
  while IFS="$TABS" read -r id ev sha st co; do
    [ "$sha" = "$COMMIT" ] || continue
    printf %s "$id" | grep -Eq '^[0-9]+$' || continue
    # a pull request's run is not this commit's whole CI (ci.yml runs only some jobs for one)
    case "$ev" in push|workflow_dispatch) ;; *) continue ;; esac
    if [ "$st" != completed ]; then [ -n "$CI_GOING" ] || CI_GOING="$id ($st)"
    elif [ "$co" = success ]; then CI_OK=$id; break
    else [ -n "$CI_FAILED" ] || CI_FAILED="$id ($co)"; fi
  done <<ROWS
$CI_ROWS
ROWS
  if [ -z "$CI_OK" ]; then
    if [ -n "$CI_GOING" ]; then why="run $CI_GOING has not finished: wait for it (gh run watch ${CI_GOING%% *} --repo $REPO)"
    elif [ -n "$CI_FAILED" ]; then why="run $CI_FAILED did not pass: fix it, or run it again"
    else why="no run at $COMMIT (CI runs on pushes to main; for any other commit: gh workflow run ci.yml --repo $REPO --ref $TAG)"; fi
    echo "release: CI (.github/workflows/ci.yml) has not passed at exactly this commit: $why. Or --run-tests runs the tests here instead" >&2
    exit 1
  fi
  echo "release: CI passed at $COMMIT (run $CI_OK of ci.yml)"
fi
fi
# --- the current release's updater, built in the background meanwhile -----------------------
# (tests/scripts/update-from-release.sh --prepare: isolated $TMPDIR worktree, cached by tag
# and toolchain, never touches build/ while build.sh runs)
if [ $SKIP_PREV = 0 ]; then
  if [ -z "$PREV_TAG" ]; then
    command -v gh >/dev/null || { echo "release: gh is needed to find the current release (or --prev vX.Y.Z)" >&2; exit 1; }
    PREV_TAG=$(gh release view --repo "$APP_REPO" --json tagName -q .tagName) || { echo "release: cannot find the current release on $APP_REPO (or --prev vX.Y.Z)" >&2; exit 1; }
  fi
  bg_run build/release-prev-updater.log tests/scripts/update-from-release.sh --prepare --prev "$PREV_TAG"
  PREV_PID=$BG_PID
fi
# --- tests here (--run-tests) ------------------------------------------------------------------
if [ $RUN_TESTS = 1 ]; then
  ./build.sh test
  # the time budgets at their own limits (the perf layer: docs/TESTING.md "Timing tests"): a summary
  # to read, never a reason to stop (./build.sh test above gates on 10x and 3x)
  python3 tests/unit.py --no-build --timing-only --perf-strict >build/release-perf.log 2>&1 ||
    { grep -E "PERF OVER|^unit: perf" build/release-perf.log | sed 's/^/release: warning: /'; echo "release: warning: time budgets over their limits on this machine (build/release-perf.log); not stopping" >&2; }
fi
# --- the release build --------------------------------------------------------------------------
# with CEF and without the test hooks (src/core/test_hooks.odin); bundle-app.sh lays out and signs
# build/Deckhand.app (scripts/sign.sh). Reused when build/ already holds this one (the header)
BUILT=build/$APP_NAME
RB_STAMP=build/release-build.stamp
# Key the stamp on compiled-code inputs only (commit, codegen flag, toolchain). release.sh always
# ensures the release signature across every binary on the staged copy below, so changing certs
# never forces a recompile and never leaks stale signatures.
RB_KEY=$({
  printf 'commit %s\nfast-codegen %s\n' "$COMMIT" "${DECKHAND_RELEASE_FAST_CODEGEN:-0}"
  odin version; clang --version; xcrun --sdk macosx --show-sdk-build-version; node --version 2>&1 || true
} | shasum -a 256 | cut -d' ' -f1)
app_cdhash() { codesign -d -vvv "$1" 2>&1 | sed -n 's/^CDHash=//p' | head -1; }
RB_HASH=$(sed -n 2p "$RB_STAMP" 2>/dev/null || true)
if [ -n "$RB_HASH" ] && [ "$(sed -n 1p "$RB_STAMP")" = "$RB_KEY" ] && [ "$(app_cdhash "$BUILT")" = "$RB_HASH" ] &&
   codesign --verify --deep --strict "$BUILT" 2>/dev/null; then
  echo "release: reusing $BUILT, the release build of $COMMIT (CDHash $RB_HASH, $RB_STAMP)"
else
rm -f "$RB_STAMP"
if [ -n "${MACOS_CERT_P12:-}" ] && [ -n "${MACOS_CERT_PASSWORD:-}" ]; then
  # Developer ID signing re-signs every binary on the staged copy below; build.sh needs no keychain
  DECKHAND_SIGN_IDENTITY=-; export DECKHAND_SIGN_IDENTITY
fi
DECKHAND_RELEASE=1 ./build.sh
# recorded only if HEAD is still COMMIT and the tree stayed clean through the build
if [ "$(git rev-parse HEAD)" = "$COMMIT" ] && [ -z "$(git status --porcelain --untracked-files=normal)" ] && RB_HASH=$(app_cdhash "$BUILT") && [ -n "$RB_HASH" ]; then
  printf '%s\n%s\n' "$RB_KEY" "$RB_HASH" > "$RB_STAMP"
fi
fi
EXE_NAME=$(/usr/libexec/PlistBuddy -c "Print :CFBundleExecutable" "$BUILT/Contents/Info.plist" 2>/dev/null || true)
EXE=$BUILT/Contents/MacOS/$EXE_NAME
[ -n "$EXE_NAME" ] && [ -x "$EXE" ] || { echo "release: no $BUILT with its executable (run ./build.sh; UPDATE_APP must be what build.sh makes)" >&2; exit 1; }
# the bundle id since the flip (scripts/bundle-app.sh, UPDATE_BUNDLE_ID; docs/DEVELOPING.md "The rename")
BUILT_ID=$(/usr/libexec/PlistBuddy -c "Print :CFBundleIdentifier" "$BUILT/Contents/Info.plist" 2>/dev/null || true)
[ "$BUILT_ID" = dev.deckhand.app ] ||
  { echo "release: $BUILT has bundle id \"$BUILT_ID\", not dev.deckhand.app" >&2; exit 1; }
# the app must trust the release key, and never the test key (a test build would trust the
# public test key: -define:DECKHAND_UPDATE_TEST)
CORE_REL="Contents/Helpers/Deckhand Core.app"
SERVE="$BUILT/$CORE_REL/Contents/MacOS/deckhand-core-serve" # the core checks and installs the updates
LC_ALL=C grep -aqF "$APP_PUB" "$SERVE" ||
  { echo "release: $SERVE does not contain UPDATE_PUBLIC_KEY" >&2; exit 1; }
TEST_PUB=$(sed -n 's/^.*UPDATE_TEST_PUBLIC_KEY :: "\(.*\)"$/\1/p' src/core/update_key.odin)
if [ -n "$TEST_PUB" ] && LC_ALL=C grep -aqF "$TEST_PUB" "$SERVE"; then
  echo "release: $BUILT has the update TEST key in it (a test build?)" >&2
  exit 1
fi
# no test hook in anything Deckhand runs: the env overrides, test mode, --print-token; Deckhand
# Core.app's binaries too (the holder, the CLI, the mod host: scripts/bundle-app.sh)
[ -x "$BUILT/$CORE_REL/Contents/MacOS/deckhand-core" ] && [ -x "$BUILT/$CORE_REL/Contents/MacOS/deckhand" ] && [ -x "$SERVE" ] && [ -x "$BUILT/$CORE_REL/Contents/MacOS/deckhand-mod-host" ] ||
  { echo "release: $BUILT has no $CORE_REL with deckhand-core, deckhand-core-serve, deckhand and deckhand-mod-host" >&2; exit 1; }
# without them the window reads the source tree it was built in (window/src/host.rs, defaults_dir)
[ -s "$BUILT/Contents/Resources/window/defaults/layouts/main.json" ] ||
  { echo "release: $BUILT has no Contents/Resources/window/defaults" >&2; exit 1; }
[ ! -e "$BUILT/Contents/Helpers/deckhand-core" ] ||
  { echo "release: $BUILT still has the bare Contents/Helpers/deckhand-core (an old build/ tree? remove build/Deckhand.app and build again)" >&2; exit 1; }
# (meanwhile: joined by hooks_join before the app goes to Apple or the .sig is made, or before
# --prepare ends)
bg_run "$TMP/hooks.log" scripts/check-release-build.sh --window "$EXE" "$BUILT/Contents/MacOS/deckhand-cli" "$BUILT/$CORE_REL/Contents/MacOS/deckhand-core" "$SERVE" "$BUILT/$CORE_REL/Contents/MacOS/deckhand" "$BUILT/$CORE_REL/Contents/MacOS/deckhand-mod-host"
HOOKS_PID=$BG_PID
hooks_join() {
  [ -n "$HOOKS_PID" ] || return 0
  wait "$HOOKS_PID" && HOOKS_OK=1 || HOOKS_OK=0
  HOOKS_PID=""
  cat "$TMP/hooks.log"
  if [ "$HOOKS_OK" != 1 ]; then
    [ $STAGED = 0 ] || rm -f "$DIST/$NAME.zip" "$DIST/$NAME.zip.sha256"
    echo "release: $BUILT has test hooks in it" >&2
    exit 1
  fi
}
# the CLI's old name, a link Claude tabs started before 0.2.0 still run (scripts/bundle-app.sh)
[ "$(readlink "$BUILT/Contents/MacOS/pi-desk-cli" 2>/dev/null)" = deckhand-cli ] ||
  { echo "release: $BUILT has no Contents/MacOS/pi-desk-cli -> deckhand-cli link" >&2; exit 1; }
[ -d "$BUILT/Contents/Frameworks/Chromium Embedded Framework.framework" ] ||
  { echo "release: $BUILT has no CEF framework (a DECKHAND_NO_CEF build?)" >&2; exit 1; }
# the current release's updater, as the test after the zip needs it (built meanwhile, above): in
# --prepare a failure stops --prepare; during packaging it is reported and the test rebuilds it
join_prev() {
  [ -n "$PREV_PID" ] || return 0
  wait "$PREV_PID" && PREV_OK=1 || PREV_OK=0
  PREV_PID=""
  if [ "$PREV_OK" != 1 ]; then
    tail -5 build/release-prev-updater.log | sed 's/^/release: /' >&2
    if [ $PREPARE = 1 ]; then
      echo "release: --prepare: the current release's updater did not build (build/release-prev-updater.log)" >&2
      exit 1
    fi
    echo "release: warning: the current release's updater did not build in the background (build/release-prev-updater.log)" >&2
  fi
}
if [ $PREPARE = 1 ]; then
  hooks_join
  join_prev
  echo "release: --prepare: $BUILT is ready${PREV_TAG:+, and the updater of $PREV_TAG}; once CI has passed at $COMMIT: scripts/release.sh --version $VERSION"
  cleanup
  exit 0
fi

STAGE="$DIST/stage"
APP="$STAGE/$APP_NAME"
FW="$APP/Contents/Frameworks/Chromium Embedded Framework.framework"
CORE="$APP/$CORE_REL"
STAGED=1
rm -rf "$STAGE"
rm -f "$DIST/$NAME.zip" "$DIST/$NAME.zip.sha256" "$DIST/$NAME.zip.sig" \
  "$DIST/$LINUX_TAR" "$DIST/$LINUX_TAR.sha256" "$DIST/$LINUX_TAR.sig" "$NOTES"
mkdir -p "$STAGE"
ditto "$BUILT" "$APP"

# --- version into every Info.plist ---------------------------------------------------
PB=/usr/libexec/PlistBuddy
for p in "$APP/Contents/Info.plist" "$APP"/Contents/Frameworks/*Helper*.app/Contents/Info.plist "$CORE/Contents/Info.plist"; do
  $PB -c "Set :CFBundleShortVersionString $PLIST_VERSION" "$p"
  $PB -c "Set :CFBundleVersion $PLIST_VERSION" "$p"
done

for f in LICENSE THIRD_PARTY_NOTICES.md CEF-LICENSE.txt CHROMIUM-CREDITS.html; do
  [ -s "$APP/Contents/Resources/licenses/$f" ] || { echo "release: licenses/$f missing from the app" >&2; exit 1; }
done

# --- signing -------------------------------------------------------------------------
SIGNED=adhoc
NOTARIZED=0

if [ -n "${MACOS_CERT_P12:-}" ] && [ -n "${MACOS_CERT_PASSWORD:-}" ] || case "${SIGN_AS:-}" in "Developer ID Application:"*) true ;; *) false ;; esac; then
  echo "release: signing with a Developer ID (hardened runtime)"
  if [ -z "${MACOS_CERT_P12:-}" ] || [ -z "${MACOS_CERT_PASSWORD:-}" ]; then IDENTITY=$SIGN_AS; else
  # a throwaway keychain, so neither CI nor a local run touches the login keychain's identities
  KC="$TMP/signing.keychain-db"
  KC_PASS=$(openssl rand -hex 24)
  security create-keychain -p "$KC_PASS" "$KC"
  security set-keychain-settings -lut 7200 "$KC"
  security unlock-keychain -p "$KC_PASS" "$KC"
  printf %s "$MACOS_CERT_P12" | base64 --decode > "$TMP/cert.p12"
  security import "$TMP/cert.p12" -k "$KC" -P "$MACOS_CERT_PASSWORD" -T /usr/bin/codesign >/dev/null
  rm -f "$TMP/cert.p12"
  security set-key-partition-list -S apple-tool:,apple: -s -k "$KC_PASS" "$KC" >/dev/null
  OLD_KEYCHAINS=$(security list-keychains -d user | tr -d '"')
  # shellcheck disable=SC2086
  security list-keychains -d user -s "$KC" $OLD_KEYCHAINS
  IDENTITY=$(security find-identity -v -p codesigning "$KC" | sed -n 's/.*"\(Developer ID Application:[^"]*\)".*/\1/p' | head -1)
  [ -n "$IDENTITY" ] || { echo "release: MACOS_CERT_P12 has no 'Developer ID Application' identity" >&2; exit 1; }
  fi
  sign() { codesign --force --timestamp --options runtime ${KC:+--keychain "$KC"} --sign "$IDENTITY" "$@"; }
  # inside out: the framework's libraries, the framework, the helpers, the app (no --deep)
  for lib in "$FW/Libraries/"*.dylib; do sign "$lib"; done
  sign "$FW"
  for h in "$APP"/Contents/Frameworks/*Helper*.app; do
    case "$h" in
      *"Helper (Plugin).app") sign --entitlements scripts/entitlements/helper-plugin.plist "$h" ;;
      *) sign --entitlements scripts/entitlements/helper.plist "$h" ;;
    esac
  done
  sign "$APP/Contents/MacOS/deckhand-cli" # Claude tabs' CLI (src/core/claude.odin)
  # Deckhand Core.app (the session holder, core-serve, mod-host, CLI; identifier dev.deckhand.core)
  sign_core_app "$CORE" sign
  sign --entitlements scripts/entitlements/app.plist "$APP"
  SIGNED=developer-id
else
  echo "release: signing with \"$SIGN_AS\" (no Developer ID: not notarized; - is ad hoc)"
  # Always sign every Deckhand executable and helper on the staged copy (even if build/ was reused
  # after a cert rotation or identity change). Re-sign the CEF framework only if its signer differs.
  sign_code "$APP/Contents/MacOS/deckhand-cli"
  if [ "$(sign_signer "$FW")" != "$(sign_signer "$APP/Contents/MacOS/deckhand-cli")" ]; then
    for lib in "$FW/Libraries/"*.dylib; do sign_code "$lib"; done
    sign_code "$FW"
  fi
  for h in "$APP"/Contents/Frameworks/*Helper*.app; do sign_code "$h"; done
  sign_core_app "$CORE" sign_code
  sign_code "$APP"
  if [ "$SIGN_AS" != - ]; then SIGNED=self-signed; fi
fi
codesign --verify --deep --strict --verbose=2 "$APP"
# the nested Core.app on its own: sealed, its identifier, its version (src/trust reads the
# version from the signed Info.plist)
codesign --verify --deep --strict -R '=identifier "dev.deckhand.core"' "$CORE" ||
  { echo "release: $CORE does not verify as dev.deckhand.core" >&2; exit 1; }
[ "$($PB -c "Print :CFBundleShortVersionString" "$CORE/Contents/Info.plist")" = "$PLIST_VERSION" ] ||
  { echo "release: $CORE has not version $PLIST_VERSION" >&2; exit 1; }
# Uniform-signer invariant: every binary and bundle inside $APP has the exact same signer as $APP
# (so window/core peer checks in src/trust can never see a stale or mismatched leaf cert).
APP_SIGNER=$(sign_signer "$APP")
[ -n "$APP_SIGNER" ] || { echo "release: $APP has no signer" >&2; exit 1; }
for _b in "$APP" "$APP/Contents/MacOS/deckhand-cli" "$FW" "$APP"/Contents/Frameworks/*Helper*.app "$CORE" \
          "$CORE/Contents/MacOS/deckhand-core" "$CORE/Contents/MacOS/deckhand-core-serve" \
          "$CORE/Contents/MacOS/deckhand" "$CORE/Contents/MacOS/deckhand-mod-host"; do
  [ -e "$_b" ] || continue
  _s=$(sign_signer "$_b")
  [ "$_s" = "$APP_SIGNER" ] || { echo "release: $_b signer ($_s) does not match $APP ($APP_SIGNER)" >&2; exit 1; }
  if [ "$SIGNED" = developer-id ] && [ "$_b" != "$FW" ]; then
    codesign -dvv "$_b" 2>&1 | grep -Eq '^CodeDirectory .*flags=0x[0-9a-f]+\(([^)]*,)?runtime(,[^)]*)?\)' ||
      { echo "release: $_b does not have hardened runtime" >&2; exit 1; }
  fi
done

if [ $SIGNED = developer-id ] && [ -n "${APPLE_ID:-}" ] && [ -n "${APPLE_TEAM_ID:-}" ] && [ -n "${APPLE_APP_PASSWORD:-}" ]; then
  echo "release: notarizing (this waits for Apple)"
  hooks_join # nothing with a test hook goes to Apple
  ditto -c -k --keepParent "$APP" "$TMP/notarize.zip"
  # --wait returns when Apple decides; the verdict is read from the JSON, not the exit code
  xcrun notarytool submit "$TMP/notarize.zip" --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" \
    --password "$APPLE_APP_PASSWORD" --wait --timeout 30m --output-format json > "$TMP/notary.json" || true
  SUB_ID=$(plutil -extract id raw -o - "$TMP/notary.json" 2>/dev/null || true)
  SUB_STATUS=$(plutil -extract status raw -o - "$TMP/notary.json" 2>/dev/null || true)
  echo "release: notarization ${SUB_ID:-(no submission id)}: ${SUB_STATUS:-(no status)}"
  if [ "$SUB_STATUS" != Accepted ]; then
    if [ -n "$SUB_ID" ]; then
      xcrun notarytool log "$SUB_ID" --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" \
        --password "$APPLE_APP_PASSWORD" >&2 || true
    else
      cat "$TMP/notary.json" >&2 || true
    fi
    echo "release: notarization not accepted" >&2
    exit 1
  fi
  xcrun stapler staple "$APP"
  xcrun stapler validate "$APP"
  spctl --assess --type execute --verbose=2 "$APP"
  NOTARIZED=1
elif [ $SIGNED = developer-id ]; then
  echo "release: APPLE_ID, APPLE_TEAM_ID or APPLE_APP_PASSWORD missing: signed, not notarized" >&2
fi

# --- the Linux core's tarball: CI's, checked against CI's sha256, signed here ------------------
# fetched into $TMP/linux meanwhile; moved into $DIST only after both updater and Linux pass
mkdir -p "$TMP/linux"
bg_run "$TMP/linux.log" scripts/release-linux.sh --version "$VERSION" --commit "$COMMIT" --repo "$REPO" --key "$KEY" --pub "$SIGN_PUB" --out "$TMP/linux"
LINUX_PID=$BG_PID

# --- zip and checksum ----------------------------------------------------------------
ditto -c -k --keepParent "$APP" "$DIST/$NAME.zip"
(cd "$DIST" && shasum -a 256 "$NAME.zip" > "$NAME.zip.sha256")

# the new zip, installed by the current release's updater (its source at its tag: a release
# binary has no fixtures to point it here), meanwhile; joined after the .sig below.
# --skip-prev-updater: the first release.
if [ $SKIP_PREV = 0 ]; then
  join_prev
  bg_run "$TMP/prev-updater.log" tests/scripts/update-from-release.sh "$DIST/$NAME.zip" "$VERSION" --prev "$PREV_TAG"
  UPDATE_PID=$BG_PID
fi


# --- release notes -------------------------------------------------------------------
{
  echo "Deckhand $VERSION for macOS 14 or later on Apple silicon (arm64)."
  echo
  echo "Deckhand checks for new releases about once a day and asks before it updates itself;"
  echo "\`$NAME.zip.sig\` is the signature it checks. To install by hand, download"
  echo "\`$NAME.zip\` and check it against \`$NAME.zip.sha256\`:"
  echo
  echo '```sh'
  echo "shasum -a 256 -c $NAME.zip.sha256"
  echo '```'
  echo
  echo "\`$LINUX_TAR\` (with its \`.sha256\` and \`.sig\`) is Deckhand's core for another machine running"
  echo "Linux on x86_64, reached over ssh: you don't download it yourself. Settings › Machines installs it"
  echo "there and checks its signature first."
  echo
  if [ $NOTARIZED = 1 ]; then
    echo "The app is signed with a Developer ID and notarized by Apple."
  else
    echo "**This app is not signed with an Apple Developer ID or notarized** (it is $(if [ $SIGNED = adhoc ]; then echo signed ad hoc; else echo self-signed; fi)),"
    echo "so macOS refuses to open it the first time. After unzipping and moving \`$APP_NAME\` to"
    echo "Applications, either right-click it and choose **Open** (macOS 14), or open it once and then"
    echo "click **Open Anyway** in System Settings › Privacy & Security (macOS 15 and later), or clear"
    echo "the quarantine flag:"
    echo
    echo '```sh'
    echo "xattr -dr com.apple.quarantine /Applications/$APP_NAME"
    echo '```'
    if [ $SIGNED = self-signed ]; then
      echo
      echo "Releases are self-signed with the same certificate, so macOS keeps the permissions you give"
      echo "Deckhand (the Desktop, Documents and Downloads folders, the camera...) from one update to the"
      echo "next. Coming from a release signed ad hoc, it asks for them once more."
    fi
  fi
  echo
  echo "Deckhand runs your own [pi](https://www.npmjs.com/package/@earendil-works/pi-coding-agent)."
  echo "Third-party licences are in \`$APP_NAME/Contents/Resources/licenses/\`."
} > "$NOTES"

# --- the update signature: from the bundle just built, never from anything downloaded -----
# what the zip holds is what was zipped: unpack it, check it, take the CDHash from it
mkdir "$TMP/check"
ditto -x -k "$DIST/$NAME.zip" "$TMP/check"
[ "$(ls -A "$TMP/check")" = "$APP_NAME" ] || { echo "release: the zip does not hold exactly $APP_NAME" >&2; exit 1; }
codesign --verify --deep --strict "$TMP/check/$APP_NAME"
# it opens on a Mac that has nothing but macOS (0.32.1 wanted a library from /nix/store)
scripts/check-linked-libs.sh "$TMP/check/$APP_NAME"
CDHASH=$(codesign -d -vvv "$APP" 2>&1 | sed -n 's/^CDHash=//p' | head -1)
CHECK_CDHASH=$(codesign -d -vvv "$TMP/check/$APP_NAME" 2>&1 | sed -n 's/^CDHash=//p' | head -1)
[ -n "$CDHASH" ] && [ "$CDHASH" = "$CHECK_CDHASH" ] ||
  { echo "release: the zipped app's CDHash ($CHECK_CDHASH) is not the built one's ($CDHASH)" >&2; exit 1; }
hooks_join
# v3 (deckhand update v3) since the bundle id flip: Deckhand 0.1.6 and older cannot take it.
# Signed into $TMP and moved into $DIST only after the updater test passes, so a failed updater
# run can never leave signed assets for --upload-only.
build/update-sign sign --v3 "$KEY" "$VERSION" "$DIST/$NAME.zip" "$CDHASH" "$TMP/$NAME.zip.sig"
[ "$(head -1 "$TMP/$NAME.zip.sig")" = "deckhand-update-sig v3" ] ||
  { echo "release: $TMP/$NAME.zip.sig is not v3 ($(head -1 "$TMP/$NAME.zip.sig"))" >&2; exit 1; }
build/update-sign verify "$SIGN_PUB" "$VERSION" "$DIST/$NAME.zip" "$TMP/$NAME.zip.sig"

# the current release's updater installed the new zip (above)
if [ $SKIP_PREV = 0 ]; then
  wait "$UPDATE_PID" && UPDATE_OK=1 || UPDATE_OK=0
  UPDATE_PID=""
  cat "$TMP/prev-updater.log"
  [ "$UPDATE_OK" = 1 ] || { echo "release: the current release's updater did not install $DIST/$NAME.zip" >&2; exit 1; }
fi

# the Linux tarball (above)
wait "$LINUX_PID" && LINUX_OK=1 || LINUX_OK=0
LINUX_PID=""
cat "$TMP/linux.log"
[ "$LINUX_OK" = 1 ] || { echo "release: no Linux tarball (above); the Mac files are in $DIST/" >&2; exit 1; }
# publish both signatures and Linux assets into $DIST only once every verification has passed
mv -f "$TMP/$NAME.zip.sig" "$DIST/$NAME.zip.sig"
mv -f "$TMP/linux/$LINUX_TAR" "$TMP/linux/$LINUX_TAR.sha256" "$TMP/linux/$LINUX_TAR.sig" "$DIST/"

echo "release: $DIST/$NAME.zip ($(du -h "$DIST/$NAME.zip" | cut -f1)), signature: $SIGNED, notarized: $NOTARIZED, update CDHash: $CDHASH"
cat "$DIST/$NAME.zip.sha256"
cleanup
fi # PACKAGE

# --- the draft GitHub Release --------------------------------------------------------------
if [ $UPLOAD = 0 ]; then
  echo "release: --no-upload: stopping before GitHub (scripts/release.sh --version $VERSION --upload-only drafts it)"
  exit 0
fi
[ -n "$TMP" ] || TMP=$(mktemp -d "${TMPDIR:-/tmp}/deckhand-release.XXXXXX")
for f in "$DIST/$NAME.zip" "$DIST/$NAME.zip.sha256" "$DIST/$NAME.zip.sig" "$DIST/$LINUX_TAR" "$DIST/$LINUX_TAR.sha256" "$DIST/$LINUX_TAR.sig" "$NOTES"; do
  [ -s "$f" ] || { echo "release: $f missing (run without --upload-only first)" >&2; exit 1; }
done
# what goes up is what was signed here
(cd "$DIST" && shasum -a 256 -c "$NAME.zip.sha256") >/dev/null ||
  { echo "release: $DIST/$NAME.zip does not match its .sha256" >&2; exit 1; }
build/update-sign verify "$SIGN_PUB" "$VERSION" "$DIST/$NAME.zip" "$DIST/$NAME.zip.sig" >/dev/null ||
  { echo "release: $DIST/$NAME.zip.sig does not verify" >&2; exit 1; }
(cd "$DIST" && shasum -a 256 -c "$LINUX_TAR.sha256") >/dev/null ||
  { echo "release: $DIST/$LINUX_TAR does not match its .sha256" >&2; exit 1; }
build/update-sign verify "$SIGN_PUB" "$VERSION" "$DIST/$LINUX_TAR" "$DIST/$LINUX_TAR.sig" >/dev/null ||
  { echo "release: $DIST/$LINUX_TAR.sig does not verify" >&2; exit 1; }
command -v gh >/dev/null || { echo "release: gh (GitHub CLI) is needed to upload" >&2; exit 1; }
if gh release view "$TAG" --repo "$REPO" >/dev/null 2>&1; then
  # a re-run: replace the assets, but only on a release nobody has published yet
  IS_DRAFT=$(gh release view "$TAG" --repo "$REPO" --json isDraft -q .isDraft)
  if [ "$IS_DRAFT" != true ]; then
    echo "release: $TAG is already published: refusing to replace its assets" >&2
    exit 1
  fi
  gh release upload "$TAG" --repo "$REPO" --clobber "$DIST/$NAME.zip" "$DIST/$NAME.zip.sha256" "$DIST/$NAME.zip.sig" \
    "$DIST/$LINUX_TAR" "$DIST/$LINUX_TAR.sha256" "$DIST/$LINUX_TAR.sig"
else
  # --verify-tag: the tag must already be on GitHub (gh would otherwise make one)
  gh release create "$TAG" --repo "$REPO" --draft --verify-tag --title "Deckhand $VERSION" \
    --notes-file "$NOTES" --generate-notes "$DIST/$NAME.zip" "$DIST/$NAME.zip.sha256" "$DIST/$NAME.zip.sig" \
    "$DIST/$LINUX_TAR" "$DIST/$LINUX_TAR.sha256" "$DIST/$LINUX_TAR.sig"
fi
# the round trip: what GitHub serves is what was signed here
mkdir -p "$TMP/rt"
gh release download "$TAG" --repo "$REPO" -p "$NAME.zip.sig" -D "$TMP/rt"
cmp -s "$DIST/$NAME.zip.sig" "$TMP/rt/$NAME.zip.sig" || { echo "release: the uploaded .sig differs from the one signed" >&2; exit 1; }
build/update-sign verify "$SIGN_PUB" "$VERSION" "$DIST/$NAME.zip" "$TMP/rt/$NAME.zip.sig"
gh release download "$TAG" --repo "$REPO" -p "$LINUX_TAR.sig" -D "$TMP/rt"
cmp -s "$DIST/$LINUX_TAR.sig" "$TMP/rt/$LINUX_TAR.sig" || { echo "release: the uploaded Linux .sig differs from the one signed" >&2; exit 1; }
build/update-sign verify "$SIGN_PUB" "$VERSION" "$DIST/$LINUX_TAR" "$TMP/rt/$LINUX_TAR.sig"
echo "release: draft $TAG on $REPO has the zip and the Linux tarball, each with its .sha256 and .sig; check it and publish it on GitHub"
