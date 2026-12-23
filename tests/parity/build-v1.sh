#!/bin/sh
# Builds the v1 programs the parity runner drives: the core, the session holder, the CLI and the mod
# host, WITH TEST HOOKS, from a checkout of v1's source. No window, no app bundle, nothing installed.
# A release build is never made here: it finds the user's real data dir whatever HOME says
# (src/core/platform.odin, data_home).
#
# Usage: tests/parity/build-v1.sh V1_SOURCE    (writes V1_SOURCE/build/)
# Needs the pinned Odin (.github/workflows/ci.yml ODIN_VERSION): DECKHAND_ODIN, else the copy in
# ~/Library/Caches/deckhand/odin. Homebrew's newer one does not compile v1.
set -eu
SRC=$(cd "${1:?usage: build-v1.sh V1_SOURCE}" && pwd)
cd "$SRC"
[ -f src/coremain/main.odin ] || { echo "build-v1: $SRC holds no v1 source" >&2; exit 2; }
want=$(sed -n 's/^ *ODIN_VERSION: *//p' .github/workflows/ci.yml | head -1)
ODIN=${DECKHAND_ODIN:-$HOME/Library/Caches/deckhand/odin/$want/odin/odin}
[ -x "$ODIN" ] || ODIN=$(command -v odin || true)
case "$("$ODIN" version 2>/dev/null)" in
  *"$want"*) ;;
  *) echo "build-v1: needs Odin $want, found: $("$ODIN" version 2>/dev/null || echo none) ($ODIN)" >&2; exit 2 ;;
esac
# Xcode's clang and ld before nix's; ad hoc signing (no keychain)
PATH="$(dirname "$ODIN"):/usr/bin:/bin:$PATH"; export PATH
DECKHAND_SIGN_IDENTITY=-; export DECKHAND_SIGN_IDENTITY
unset DECKHAND_RELEASE DECKHAND_WEB_REQUIRED
MACOS_MIN=14.0; MACOSX_DEPLOYMENT_TARGET=$MACOS_MIN; export MACOSX_DEPLOYMENT_TARGET
. scripts/sign.sh
mkdir -p build
scripts/build-web.sh
scripts/build-zstd.sh
scripts/build-sqlite.sh
scripts/build-quickjs.sh
scripts/build-tree-sitter.sh
FLAGS="-o:none -internal-module-per-file -define:DECKHAND_TEST_HOOKS=true -minimum-os-version:$MACOS_MIN"
clang -c -O2 -Wall -fobjc-arc -mmacosx-version-min=$MACOS_MIN src/coremain/core_macos.m -o build/dh_coremain.o
rm -f build/dh_coremain.a; ar rcs build/dh_coremain.a build/dh_coremain.o
build() { # PACKAGE NAME
  rm -f "build/.$2.new"
  # shellcheck disable=SC2086 # a list of flags
  odin build "$1" -out:"build/.$2.new" $FLAGS
}
build src/holder deckhand-core
build src/coremain deckhand-core-serve
build tools/deckhand-cli deckhand-cli
build tools/deckhand-mod-host deckhand-mod-host
sign_resolve
sign_code -i dev.deckhand.core build/.deckhand-core.new
sign_code -i dev.deckhand.core build/.deckhand-core-serve.new
for n in deckhand-core deckhand-core-serve deckhand-cli deckhand-mod-host; do mv -f "build/.$n.new" "build/$n"; done
# what the core looks for beside itself (build.sh build_claude, build_pi)
rm -rf build/claude-code build/copilot build/pi
cp -R integrations/claude-code build/claude-code
cp -R integrations/copilot build/copilot
mkdir -p build/pi
for d in extensions lib skills prompts rules; do cp -R "integrations/pi/$d" build/pi/; done
cp integrations/pi/extensions.json integrations/pi/package.json integrations/pi/README.md build/pi/
git rev-parse HEAD > build/v1-commit 2>/dev/null || echo unknown > build/v1-commit
LC_ALL=C grep -aqF DECKHAND_SCRIPT_FAIL_FAST build/deckhand-core-serve || { echo "build-v1: the core has no test hooks" >&2; exit 1; }
shasum -a 256 build/deckhand-core build/deckhand-core-serve build/deckhand-cli build/deckhand-mod-host
