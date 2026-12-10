#!/bin/sh
# ci.yml's scene jobs: unpack the build of `scenes build` ($RUNNER_TEMP/scenes-build.tar.zst).
# -m: unpacked after the checkout, so newer than the sources (tests/scripts/fresh-build.sh); the
# commit check is what proves it is this commit's build. Then its signature, as build.sh checks it.
set -eu
zstd -dc "$RUNNER_TEMP/scenes-build.tar.zst" | tar -xmf -
built=$(cat build/.ci-commit) head=$(git rev-parse HEAD)
[ "$built" = "$head" ] || { echo "::error::the build is of $built, not $head"; exit 1; }
if [ -d build/Deckhand.app ]; then
  codesign --verify --deep --strict build/Deckhand.app
else # a DECKHAND_NO_CEF build: the bare binary
  codesign --verify build/deckhand
fi
