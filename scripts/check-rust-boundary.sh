#!/usr/bin/env bash
# What each Rust program may be built from (docs/plans/rust-core-rewrite.md §3.1). It reads manifests,
# lockfiles and sources, and compiles nothing. Fails if:
#   tokio, sqlite, appkit, host, core, engine
#             a crate leads to one of these that isn't on its list below, in the workspace as it is built
#             whole: a feature that one crate turns on is on for all
#   sim       a manifest but deckhand-sim's asks for `sim`, the world that the tests make up: it would be in a program. Or one asks
#             for `testing`, what a package of the core has of that world, and not only for its tests
#   gpui      the root Cargo.lock has a GPUI crate
#   engines   a lockfile has another JavaScript engine than its own: two copies of QuickJS export the same
#             names. The root's is deckhand-plugin-host's, compiled from vendor/; the window's is quickjs-jit
#   pre_exec  a new call of CommandExt::pre_exec (Clippy says so too, but sees only the code of the system
#             it runs on, and CI doesn't run it on the window)
#   v1-names  a new use of a name of v1's, in any text file: only the importer may
#   modules   a source file that no `mod` declares, which would never be compiled, or a #[path], which
#             could hide one
#   lints     a crate without the workspace's lints
#   clippy    a package of the core without the core's clippy.toml: Clippy reads only the one beside the manifest
# and what the domains of the core use of each other: scripts/check-rust-domains.py, whose head names its rules
# and what once went wrong is written again: scripts/check-rust-lessons.py
#
#   scripts/check-rust-boundary.sh [ROOT]   ROOT: the tree to check (default: this one; the test,
#                                           tests/check-rust-boundary-test.sh, passes a copy)
set -euo pipefail
scripts=$(cd "$(dirname "$0")" && pwd)
cd "${1:-$scripts/..}"
export LC_ALL=C # sort the same everywhere
failed=0
fail() { echo "check-rust-boundary: $1: $2"; failed=1; }

# ---- what the crates are built from, on every system and with every feature

locked() { # LOCKFILE PATTERN: the packages with such a name, as name@version
  awk -F'"' '/^name = /{n=$2} /^version = /{print n "@" $2}' "$1" | grep -Ex "($2)@.*" | sort || true
}
only() { # RULE PATTERN CRATE...: no other crate of ours leads to a package with such a name
  local rule=$1 pattern=$2 inverted=() package tree crate; shift 2
  for package in $(locked Cargo.lock "$pattern"); do inverted+=(-i "$package"); done
  [ ${#inverted[@]} -gt 0 ] || return 0
  tree=$(cargo tree --quiet --locked --workspace --all-features -e normal,build --target all --prefix none --format '{p}' "${inverted[@]}")
  for crate in $(sed -n "s|^\([^ ]*\) .*($(pwd -P)/crates/.*|\1|p" <<<"$tree" | sort -u); do
    case " $* " in *" $crate "*) ;; *) fail "$rule" "$crate leads to it" ;; esac
  done
}
only tokio '(tokio|mio|hyper|axum|quinn)(-.*)?' deckhand-serve
CORE='deckhand-core deckhand-serve deckhand-sim' ENGINE=$(python3 -I "$scripts/rust_source.py")
# shellcheck disable=SC2086 # lists of crates
only sqlite 'rusqlite|(lib)?sqlite.*' deckhand-files $ENGINE $CORE
only appkit 'cocoa.*|appkit.*|objc2-app-kit' deckhand-serve
only host 'deckhand-plugin-host' deckhand-plugin-host
# shellcheck disable=SC2086
only core 'deckhand-core' $CORE
# shellcheck disable=SC2086
only engine 'deckhand-engine' $ENGINE $CORE
for manifest in Cargo.toml crates/*/Cargo.toml; do
  [ "$manifest" = crates/deckhand-sim/Cargo.toml ] || ! grep -qE '"([^"]*/)?sim"' "$manifest" || fail sim "$manifest asks for it"
  # (what a feature called `sim` or `testing` itself turns on is that world, too)
  awk '/^\[/{tests = /dev-dependencies/} !tests && !/^(sim|testing) = / && /"([^"]*\/)?testing"/{found = 1} END{exit !found}' "$manifest" &&
    fail sim "$manifest asks for \`testing\`, and not for its tests"
done

ENGINES='.*quickjs.*|boa_engine|deno_core|mozjs.*|(rusty_)?v8'
found=$(locked Cargo.lock 'gpui.*' | paste -sd' ' -); [ -z "$found" ] || fail gpui "Cargo.lock has $found"
found=$(locked Cargo.lock "$ENGINES" | paste -sd' ' -); [ -z "$found" ] || fail engines "Cargo.lock has $found"
found=$(locked window/Cargo.lock "$ENGINES|deckhand-plugin-host" | sed 's/@.*//' | sort | paste -sd' ' -)
[ "$found" = "quickjs-jit quickjs-jit-core quickjs-jit-macro quickjs-jit-stdlib quickjs-jit-sys" ] || fail engines "window/Cargo.lock has $found"

# ---- what the sources say

uses() { # RULE PATTERN LIST PATHSPEC...: how often each file has PATTERN is what LIST says. LIST only gets shorter
  local rule=$1 pattern=$2 list=$3 found line; shift 3
  found=$(git grep --no-index --exclude-standard -IoE "$pattern" -- "$@" ':!*/vendor/*' | cut -d: -f1 | sort | uniq -c | sed 's/^ *//' || true)
  while read -r line; do fail "$rule" "$line"; done < <(diff <(sed '/^$/d' <<<"$list" | sort) <(sed '/^$/d' <<<"$found" | sort) |
    sed -n 's/^< /listed in this script, but not so any more: /p; s/^> /in the sources, but not listed: /p')
}
uses pre_exec 'pre_exec *\(|::pre_exec' '' 'crates/*.rs' 'window/*.rs' ':!crates/*/tests/*' ':!window/crates/*/tests/*'
uses v1-names 'workspace\.json|machines\.json|PI_DESK_|pi-desk' '
1 crates/deckhand-os/src/places.rs
6 window/crates/deckhand-app-tab/src/wire.rs
1 window/crates/deckhand-browser/src/files.rs
1 window/crates/deckhand-core-client/src/client.rs
10 window/crates/deckhand-core-client/src/ctl.rs
7 window/crates/deckhand-core-client/src/env.rs
1 window/crates/deckhand-core-client/src/launch.rs
1 window/crates/deckhand-core-client/src/login_env.rs
2 window/src/autotest.rs
1 window/src/surfaces.rs
' crates window ':!crates/deckhand-serve/src/import_v1' ':!crates/deckhand-serve/tests/it/import_v1.rs'
# (Two files of tests, which are in no program: the core's reads the model of v1 that the protocol's own tests have, and that one
# what the importer makes of v1's settings, since two of either could say different things. Whoever wants another `#[path]` puts
# the module where Rust looks for it.)
uses modules '#!?\[[^]]*path *= *"[^"]*"' '
1 crates/deckhand-policy/src/policy/matrix/mod.rs
1 crates/deckhand-protocol/tests/it/v1/mod.rs
' 'crates/*.rs'

for file in $(find crates/*/src -name '*.rs' | grep -vE '^crates/[^/]*/src/((lib|main)\.rs|bin/[^/]*\.rs)$' | sort); do
  module=${file%.rs}; module=${module%/mod}
  name=${module##*/} folder=${module%/*}
  case "$folder" in
    crates/*/src) parents="$folder/lib.rs $folder/main.rs" ;;
    *) parents="$folder/mod.rs $folder.rs" ;;
  esac
  # shellcheck disable=SC2086 # a list of files
  declared=$(cat $parents 2>/dev/null || true)
  grep -qE "^ *(pub(\([a-z :]*\))? +)?mod +(r#)?$name *[;{]" <<<"$declared" || fail modules "$file is declared in none of: $parents"
done
for manifest in crates/*/Cargo.toml; do
  grep -A1 '^\[lints\]$' "$manifest" | grep -qx 'workspace = true' || fail lints "$manifest lacks: [lints] workspace = true"
done

for part in $ENGINE; do
  [ "$(readlink "crates/$part/clippy.toml")" = ../deckhand-core/clippy.toml ] || fail clippy "crates/$part/clippy.toml isn't a link to ../deckhand-core/clippy.toml"
done

python3 -I "$scripts/check-rust-domains.py" || failed=1
python3 -I "$scripts/check-rust-lessons.py" || failed=1

[ $failed != 0 ] || echo "check-rust-boundary: ok"
exit $failed
