# Sourced by the vendor builders. The key covers the recipe, source contents and toolchain;
# cache entries are whole, immutable archives, never a directory of intermediate objects.
archive_digest() {
  case "$(uname -s)" in
    Darwin) shasum -a 256 ;;
    *) sha256sum ;;
  esac
}

cached_archive() ( # output, compiler (a shell word list like CC), build function, recipe and inputs...
  out=$1 cc=$2 recipe=$3
  shift 3
  case "$(uname -s)" in
    Darwin)
      cache=${DECKHAND_BUILD_CACHE:-${XDG_CACHE_HOME:-$HOME/Library/Caches}/deckhand-build}
      sdk=$(xcrun --sdk macosx --show-sdk-path)
      sdk_version=$(xcrun --sdk macosx --show-sdk-build-version) ;;
    *) cache=${DECKHAND_BUILD_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/deckhand-build}; sdk= sdk_version= ;;
  esac
  compiler=$($cc --version)
  machine=$(uname -sm)
  # Do not reuse artifacts when non-default include paths can inject untracked headers.
  reuse=1
  if [ -n "${CPATH:-}${C_INCLUDE_PATH:-}${OBJC_INCLUDE_PATH:-}${SDKROOT:-}" ]; then cache=0; reuse=0; fi
  stamp="build/vendor-keys/$(printf '%s' "$out" | tr / _)"
  mkdir -p "$(dirname "$out")" build/vendor-keys
  tmp=$(mktemp -d "$(dirname "$out")/.archive.XXXXXX")
  trap 'rm -rf "$tmp"' EXIT
  # Recipes pass the exact files they use, including vendored transitive headers.
  case "$machine" in
    Darwin*) shasum -a 256 "$@" > "$tmp/inputs" ;;
    *) sha256sum "$@" > "$tmp/inputs" ;;
  esac
  key=$({
    printf '%s\n' "$out" "$machine" "$cc" "$compiler" "$sdk" "$sdk_version" "${MACOSX_DEPLOYMENT_TARGET:-14.0}"
    cat "$tmp/inputs"
  } | archive_digest)
  key=${key%% *}
  if [ "$reuse" = 1 ] && [ -s "$out" ] && [ "$(cat "$stamp" 2>/dev/null || :)" = "$key" ]; then
    exit 0
  fi
  if [ "$cache" != 0 ] && [ -s "$cache/$key.a" ] && cp "$cache/$key.a" "$tmp/archive.a"; then
    echo "restored $out (vendor cache)"
  else
    echo "building $out"
    "$recipe" "$tmp/archive.a" "$tmp"
    if [ "$cache" != 0 ]; then
      # A missing/unwritable cache should not fail the build. Two worktrees may publish the
      # same key at once; rename exposes only a complete archive to either reader.
      if entry=$(mkdir -p "$cache" && mktemp "$cache/.archive.XXXXXX"); then
        if ! (cp "$tmp/archive.a" "$entry" && mv -f "$entry" "$cache/$key.a"); then rm -f "$entry"; fi
      fi
    fi
  fi
  mv -f "$tmp/archive.a" "$out"
  if [ "$reuse" = 1 ]; then
    printf '%s\n' "$key" > "$tmp/key"
    mv -f "$tmp/key" "$stamp"
  else
    rm -f "$stamp"
  fi
)
