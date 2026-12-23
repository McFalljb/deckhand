#!/usr/bin/env bash
# What each Rust program may be built from (docs/plans/rust-core-rewrite.md §3.1). It reads manifests,
# lockfiles and sources, and compiles nothing. Fails if:
#   tokio     the core, the holder or the CLI, or a crate they use, needs Tokio or the network edge
#   lean      the CLI or the holder needs a JavaScript engine, SQLite, AppKit or Cocoa
#   gpui      the root Cargo.lock has a GPUI crate
#   engines   both QuickJS engines can meet in one program: the root lockfile has another one than ours
#             (deckhand-plugin-host's), or the window's has deckhand-plugin-host
#   leaf      a leaf crate depends on deckhand-core
#   pre_exec  a file calls CommandExt::pre_exec (Clippy says so too, but not on every system the window's
#             code is for, and only once the window is built)
#   v1-names  a file has a name of v1's: only the importer may
#   modules   a source file that no `mod` declares: it would never be compiled
#   lints     a crate without the workspace's lints
# The files that broke `pre_exec` or `v1-names` before there was this check are listed below. The lists
# only get shorter: a file that is on one and clean fails too.
#
#   scripts/check-rust-boundary.sh [ROOT]   ROOT: the tree to check (default: this one; the test,
#                                           tests/check-rust-boundary-test.sh, passes a copy)
set -euo pipefail
cd "${1:-$(dirname "$0")/..}"

PRE_EXEC='
window/crates/deckhand-app-tab/src/process.rs
window/crates/deckhand-core-client/src/launch.rs
window/crates/deckhand-core-client/src/login_env.rs
'
V1_NAMES='
crates/deckhand-trust/src/lib.rs
window/crates/deckhand-app-tab/src/wire.rs
window/crates/deckhand-browser/src/files.rs
window/crates/deckhand-core-client/src/client.rs
window/crates/deckhand-core-client/src/ctl.rs
window/crates/deckhand-core-client/src/env.rs
window/crates/deckhand-core-client/src/launch.rs
window/crates/deckhand-core-client/src/login_env.rs
window/crates/deckhand-core-client/src/paths.rs
window/src/autotest.rs
window/src/surfaces.rs
'
failed=0
fail() { echo "check-rust-boundary: $1: $2"; failed=1; }

# ---- what each crate is built from, on every system and with every feature

uses() { # RULE PATTERN CRATE...: none of these crates, nor any crate they use, has a name like PATTERN
  local rule=$1 pattern=$2 crate tree found; shift 2
  for crate in "$@"; do
    tree=$(cargo tree --quiet --locked -p "$crate" --all-features -e normal,build --target all --prefix none --format '{p}')
    found=$(cut -d' ' -f1 <<<"$tree" | grep -Ex "$pattern" | sort -u | paste -sd' ' -) || continue
    fail "$rule" "$crate needs $found"
  done
}
uses tokio '(tokio|mio|hyper|axum|quinn)(-.*)?' deckhand-core deckhand-holder deckhand-cli
uses lean '.*quickjs.*|deckhand-plugin-host|v8|boa_engine|deno_core|rusqlite|(lib)?sqlite.*|cocoa.*|appkit.*|objc2-app-kit' deckhand-cli deckhand-holder
uses leaf 'deckhand-core' deckhand-protocol deckhand-holder-wire deckhand-trust deckhand-os deckhand-files deckhand-release deckhand-syntax ghostty-sys deckhand-plugin-host

locked() { sed -n 's/^name = "\(.*\)"$/\1/p' "$1" | grep -Ex "$2" | sort -u | paste -sd' ' -; }
if found=$(locked Cargo.lock 'gpui.*'); then fail gpui "Cargo.lock has $found"; fi
if found=$(locked Cargo.lock '.*quickjs.*'); then fail engines "Cargo.lock has $found, beside deckhand-plugin-host's own engine"; fi
if found=$(locked window/Cargo.lock 'deckhand-plugin-host'); then fail engines "window/Cargo.lock has $found, beside the panels' engine"; fi

# ---- what the sources say

sources=$(find crates window \( -name target -o -name vendor -o -name node_modules \) -prune -o -name '*.rs' -print | sort)
only_in() { # RULE PATTERN LIST EXEMPT: a line like PATTERN is only in LIST's files, and in each of them
  local rule=$1 list=$3 found file
  found=$(tr '\n' '\0' <<<"$sources" | xargs -0 grep -lE "$2" | grep -vE "$4" || true)
  for file in $found; do
    case "$list" in *"
$file
"*) ;; *) fail "$rule" "$file: $(grep -nE -m1 "$2" "$file" | cut -c1-160)" ;; esac
  done
  for file in $list; do
    case "
$found
" in *"
$file
"*) ;; *) fail "$rule" "$file has none any more: take it off the list in scripts/check-rust-boundary.sh" ;; esac
  done
}
only_in pre_exec '\bpre_exec *\(|::pre_exec\b' "$PRE_EXEC" '/tests/'
only_in v1-names 'workspace\.json|machines\.json|PI_DESK_|pi-desk' "$V1_NAMES" '^crates/deckhand-serve/(src/import_v1/|tests/import_v1\.rs$)'

for file in $(grep '^crates/[^/]*/src/' <<<"$sources" | grep -vE '^crates/[^/]*/src/((lib|main)\.rs|bin/[^/]*\.rs)$'); do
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

if [ $failed = 0 ]; then echo "check-rust-boundary: ok ($(wc -l <<<"$sources" | tr -d ' ') sources)"; fi
exit $failed
