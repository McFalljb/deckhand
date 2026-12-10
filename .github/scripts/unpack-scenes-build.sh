#!/bin/sh
# ci.yml's scene jobs: unpack the build of `scenes build` ($RUNNER_TEMP/scenes-build.tar.zst).
# -m: unpacked after the checkout, so newer than the sources (tests/scripts/fresh-build.sh); the
# commit check is what proves it is this commit's build. Then its signature, as build.sh checks it.
set -eu
# to a file, then tar: in a pipe zstd's errors would not count (sh has no pipefail), and macOS tar
# may stop reading at the end-of-archive marker, failing zstd on its padding (EPIPE)
zstd -dqf "$RUNNER_TEMP/scenes-build.tar.zst" -o "$RUNNER_TEMP/scenes-build.tar"
tar -xmf "$RUNNER_TEMP/scenes-build.tar"
built=$(cat build/.ci-commit) head=$(git rev-parse HEAD)
[ "$built" = "$head" ] || { echo "::error::the build is of $built, not $head"; exit 1; }
if [ -d build/Deckhand.app ]; then
  codesign --verify --deep --strict build/Deckhand.app
else # a DECKHAND_NO_CEF build: the bare binary
  codesign --verify build/deckhand
fi
