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
  reuse=1
  if [ -z "$compiler" ] || [ -n "${C_INCLUDE_PATH:-}${OBJC_INCLUDE_PATH:-}${CCC_OVERRIDE_OPTIONS:-}" ]; then
    reuse=0
  elif [ -n "$sdk_version" ] && [ "$cc" = clang ] && [ "$(command -v clang)" = /usr/bin/clang ] &&
       [ "$(command -v xcrun)" = /usr/bin/xcrun ]; then
    root=${SDKROOT:-} includes=${CPATH:-}
    case "$out" in
      build/ts.a|build/zstd/libzstddec.a|build/sqlite/libsqlite3.a|build/lua/liblua.a|build/libquickjs.a)
        # /usr/bin/python3 exports xcrun's defaults to tests/unit.py. In a clean shell
        # /usr/bin/clang gets them implicitly. Ask for the actual SDK spelling, not --sdk macosx's.
        if [ -z "${SDKROOT+x}${CPATH+x}" ]; then
          defaults=$(xcrun /bin/sh -c 'printf "%s:%s" "$CPATH" "$SDKROOT"') || reuse=0
          case "$defaults" in
            :*) ;; # no implicit include path
            /usr/local/include:*) includes=/usr/local/include; root=${defaults#*:} ;;
            *) reuse=0 ;;
          esac
        elif [ -z "$root$includes" ]; then
          reuse=0 # explicit empty CPATH can add the working directory
        fi ;;
    esac
    if [ -n "$root$includes" ]; then
      # -A includes dotfiles; -q keeps newline-only names visible in $(...).
      if [ -d "$sdk" ] && [ "$sdk" -ef "$root" ] && [ "$includes" = /usr/local/include ] &&
         [ -d "$includes" ] && entries=$(LC_ALL=C /bin/ls -Aq "$includes") && [ -z "$entries" ]; then
        export SDKROOT="$root" CPATH="$includes"
      else
        reuse=0
      fi
    fi
  elif [ -n "${CPATH:-}${SDKROOT:-}" ]; then
    reuse=0
  fi
  if [ "$reuse" = 0 ]; then cache=0; fi
  stamp="build/vendor-keys/$(printf '%s' "$out" | tr / _)"
  mkdir -p "$(dirname "$out")" build/vendor-keys
  tmp=$(mktemp -d "$(dirname "$out")/.archive.XXXXXX")
  trap 'rm -rf "$tmp"' EXIT
  # Recipes pass the exact files they use, including vendored transitive headers.
  # A `@tree:<dir>` argument hashes a clean git-tracked directory via its tree OID (~40ms)
  # instead of re-reading hundreds of MB, falling back to exact .c/.h hashing if dirty or outside git.
  case "$machine" in
    Darwin*) hash_files() { shasum -a 256 "$@"; } ;;
    *) hash_files() { sha256sum "$@"; } ;;
  esac
  : > "$tmp/inputs"
  n=$#
  while [ "$n" -gt 0 ]; do
    arg=$1; shift; n=$((n - 1))
    case "$arg" in
      @tree:*)
        dir=${arg#@tree:}
        if tree=$(git --no-optional-locks rev-parse --verify "HEAD:./$dir" 2>/dev/null) \
           && [ "$(git --no-optional-locks cat-file -t "$tree" 2>/dev/null || :)" = tree ] \
           && status=$(git --no-optional-locks status --porcelain --ignored=matching --untracked-files=all -- "$dir" 2>/dev/null) \
           && [ -z "$status" ]; then
          printf 'git-tree %s %s\n' "$tree" "$dir" >> "$tmp/inputs"
        else
          find "$dir" -type f \( -name '*.c' -o -name '*.h' \) | LC_ALL=C sort > "$tmp/tree-files"
          if [ ! -s "$tmp/tree-files" ]; then
            echo "cached_archive: no .c/.h inputs under $dir" >&2
            exit 1
          fi
          case "$machine" in
            Darwin*) tr '\n' '\0' < "$tmp/tree-files" | xargs -0 shasum -a 256 >> "$tmp/inputs" ;;
            *) tr '\n' '\0' < "$tmp/tree-files" | xargs -0 sha256sum >> "$tmp/inputs" ;;
          esac
        fi ;;
      *)
        set -- "$@" "$arg" ;;
    esac
  done
  if [ $# -gt 0 ]; then
    hash_files "$@" >> "$tmp/inputs"
  fi
  key=$({
    printf '%s\n' "$out" "$machine" "$cc" "$compiler" "$sdk" "$sdk_version" "${MACOSX_DEPLOYMENT_TARGET:-14.0}"
    printf '%s\n' "${SDKROOT:-}" "${CPATH:-}"
    cat "$tmp/inputs"
  } | archive_digest)
  key=${key%% *}
  # Two writers to the same output can interleave the archive and stamp renames.
  # A key alone cannot prove that the installed archive belongs to that writer.
  if [ "$reuse" = 1 ] && [ -s "$out" ] && [ -s "$stamp" ]; then
    stored=$(cat "$stamp" 2>/dev/null || :)
    if [ "${stored%% *}" = "$key" ] && digest=$(archive_digest 2>/dev/null < "$out") &&
       [ -n "$digest" ] && [ "$stored" = "$key $digest" ]; then
      exit 0
    fi
  fi
  if [ "$cache" != 0 ] && [ -s "$cache/$key.a" ] && cp "$cache/$key.a" "$tmp/archive.a"; then
    echo "restored $out (vendor cache)"
  else
    echo "building $out"
    # Keep SDKROOT so clang doesn't re-add the checked directory if a header appears later.
    if [ "$reuse" = 1 ] && [ -n "${CPATH:-}" ]; then unset CPATH; fi
    "$recipe" "$tmp/archive.a" "$tmp"
    if [ "$cache" != 0 ]; then
      # A missing/unwritable cache should not fail the build. Two worktrees may publish the
      # same key at once; rename exposes only a complete archive to either reader.
      if entry=$(mkdir -p "$cache" && mktemp "$cache/.archive.XXXXXX"); then
        if ! (cp "$tmp/archive.a" "$entry" && mv -f "$entry" "$cache/$key.a"); then rm -f "$entry"; fi
      fi
    fi
  fi
  if [ "$reuse" = 1 ]; then
    digest=$(archive_digest < "$tmp/archive.a")
    printf '%s %s\n' "$key" "$digest" > "$tmp/key"
  fi
  # An interruption after replacing the output must not leave the previous stamp.
  rm -f "$stamp"
  mv -f "$tmp/archive.a" "$out"
  if [ "$reuse" = 1 ]; then mv -f "$tmp/key" "$stamp"; fi
)
