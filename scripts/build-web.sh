#!/bin/sh
# Builds the browser client (web/, docs/PROTOCOL.md §5b) into web/dist/, which the core embeds
# (src/core/web_assets.odin). Needs Node 22.18 or later. Without it the build goes on and the core
# embeds a placeholder page, said here; DECKHAND_WEB_REQUIRED=1 (release builds: scripts/release.sh,
# scripts/pack-linux.sh) fails instead. npm ci runs only when web/package-lock.json changed.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT/web"
need=${DECKHAND_WEB_REQUIRED:-0}
skip() {
  if [ "$need" = 1 ]; then
    echo "build-web: $1: a release build must embed the web client" >&2
    exit 1
  fi
  if [ -f dist/index.html ]; then
    echo "build-web: skipped ($1): the core embeds the web/dist/ already there, which may be stale"
  else
    echo "build-web: skipped ($1): the core embeds a placeholder page instead of the web client"
  fi
  exit 0
}
command -v node >/dev/null 2>&1 || skip "no node"
node -e 'const [a,b]=process.versions.node.split(".").map(Number);process.exit(a>22||(a===22&&b>=18)?0:1)' ||
  skip "node $(node --version) is older than 22.18"
command -v npm >/dev/null 2>&1 || skip "no npm"
# The generated theme files are outputs; hash the theme files that produce them.
# Hash the bundle too: a manual npm build, partial restore, or edit must not use a stale stamp.
source_key() {
  {
    node --version
    shasum -a 256 package.json package-lock.json index.html build.mjs ../scripts/build-web.sh \
      ../window/defaults/themes/*.json ../assets/icon/Mark.svg ../assets/icon/deckhand.svg
    find src tools public -type f ! -name 'theme.gen.*' -exec shasum -a 256 {} + | LC_ALL=C sort
  } | shasum -a 256
}
web_key() { { source_key; shasum -a 256 dist/*; } | shasum -a 256; }
key=../build/web-dist.key
if [ -f dist/index.html ] && [ -f "$key" ] && [ "$(web_key)" = "$(cat "$key")" ]; then
  echo "build-web: bundle up to date"
  exit 0
fi
save_key() {
  mkdir -p ../build
  web_key > "$key.$$"
  mv -f "$key.$$" "$key"
}
# another checkout's bundle of the same sources (npm ci alone takes several seconds); never in a release, nor
# on CI, which has its own cache
case "$(uname -s)" in Darwin) cache=$HOME/Library/Caches/deckhand-build ;; *) cache=${XDG_CACHE_HOME:-$HOME/.cache}/deckhand-build ;; esac
cache=${DECKHAND_BUILD_CACHE:-$cache}
if [ "$need" = 1 ] || [ -n "${CI:-}" ]; then cache=0; fi
sources=$(source_key | cut -d' ' -f1)
if [ "$cache" != 0 ] && [ -f "$cache/web/$sources/index.html" ]; then
  touch "$cache/web/$sources" # (the last to go)
  rm -rf dist
  cp -R "$cache/web/$sources" dist
  save_key
  echo "build-web: restored (build cache)"
  exit 0
fi
if [ ! -f node_modules/.package-lock.json ] || [ package-lock.json -nt node_modules/.package-lock.json ]; then
  npm ci --no-audit --no-fund --loglevel=error
fi
npm run --silent build
[ -f dist/index.html ] || { echo "build-web: no web/dist/index.html after the build" >&2; exit 1; }
save_key
if [ "$cache" != 0 ] && [ "$(source_key | cut -d' ' -f1)" = "$sources" ] && new=$(mkdir -p "$cache/web" && mktemp -d "$cache/web/.new.XXXXXX"); then
  # (whole or not at all; the last eight stay)
  { cp -R dist "$new/dist" && [ ! -e "$cache/web/$sources" ] && mv "$new/dist" "$cache/web/$sources"; } || true
  rm -rf "$new"
  ls -t "$cache/web" | tail -n +9 | while IFS= read -r old; do rm -rf "$cache/web/$old"; done
fi
