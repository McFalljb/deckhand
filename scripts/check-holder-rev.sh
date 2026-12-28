#!/bin/sh
# Fails when the session holder's code changed without a holder_rev bump (docs/plans/
# background-core.md §7.3: a core upgrades a holder whose holder_rev is older than its own, so a
# change that keeps the number would never reach running holders).
#
#   scripts/check-holder-rev.sh [BASE]   compare HEAD with its merge base with BASE (default
#                                        origin/main; CI passes the PR's base, or the push's before)
#
# Guard both holders until v1 is removed. Its code: src/holder, src/holderwire and src/trust,
# tests (*_test.odin) aside. Also checks the app's copy of the number (src/core/holder_install.odin)
# is the same as the holder's (src/holder/holder.odin).
set -eu
cd "$(dirname "$0")/.."

rev_of() { sed -n 's/^HOLDER_REV :: \([0-9][0-9]*\).*/\1/p' | head -1; }

new=$(rev_of < src/holder/holder.odin)
app=$(rev_of < src/core/holder_install.odin)
if [ -z "$new" ] || [ -z "$app" ]; then
  echo "check-holder-rev: no HOLDER_REV :: N in src/holder/holder.odin or src/core/holder_install.odin"; exit 1
fi
if [ "$new" != "$app" ]; then
  echo "check-holder-rev: src/holder/holder.odin has HOLDER_REV $new, src/core/holder_install.odin has $app"; exit 1
fi

base=${1:-origin/main}
if ! git rev-parse -q --verify "$base^{commit}" >/dev/null 2>&1 || [ "$base" = 0000000000000000000000000000000000000000 ]; then
  base=HEAD~1 # a new branch's first push
fi
mb=$(git merge-base "$base" HEAD 2>/dev/null || true)
if [ -z "$mb" ]; then echo "check-holder-rev: no merge base with $base"; exit 1; fi

# A file counts only if a line other than a comment or a blank changed: a comment edit (a moved
# file's path, say) builds the same holder, and a bump would re-exec every running one for nothing.
# The holder runs on macOS and Linux (M6-L3): a change for either OS counts.
check_rev() { # NAME NEW OLD WHERE FILES...
  name=$1 new=$2 old=$3 where=$4; shift 4
  [ -n "$new" ] || { echo "check-holder-rev: no $name in $where"; exit 1; }
  changed=
  for f in $(git diff --no-renames --name-only "$mb" HEAD -- "$@"); do
    if git diff --no-renames -U0 "$mb" HEAD -- "$f" | grep -E '^[-+]' | grep -vE '^(\+\+\+|---) ' |
      grep -qvE '^[-+][[:space:]]*(//.*)?$'; then
      changed="$changed$f
"
    fi
  done
  if [ -z "$changed" ]; then echo "check-holder-rev: holder code unchanged since $mb ($name $new)"; return; fi
  if [ -z "$old" ]; then echo "check-holder-rev: no holder at $mb: $name $new is the first"; return; fi
  if [ "$new" -le "$old" ]; then
    echo "check-holder-rev: the holder's code changed since $mb but $name is still $new (was $old). Bump it in"
    echo "$where. Changed:"
    printf %s "$changed" | sed 's/^/  /'
    exit 1
  fi
  echo "check-holder-rev: $name $old -> $new"
}

old=$(git show "$mb:src/holder/holder.odin" 2>/dev/null | rev_of || true)
check_rev HOLDER_REV "$new" "$old" 'src/holder/holder.odin and src/core/holder_install.odin' \
  src/holder src/holderwire src/trust ':!*_test.odin'

rust=crates/deckhand-holder/src/lib.rs
revision() { sed -n 's/^pub const REVISION: u32 = \([0-9][0-9]*\);$/\1/p'; }
old=$(git show "$mb:$rust" 2>/dev/null | revision || true)
# The holder uses all OS modules except start (it starts its own children), and
# the trust crate except the window client. Integration tests aren't linked in.
check_rev REVISION "$(revision < "$rust")" "$old" "$rust" \
  crates/deckhand-holder/src crates/deckhand-holder-wire/src crates/deckhand-os/src crates/deckhand-trust/src \
  crates/deckhand-holder/Cargo.toml crates/deckhand-holder-wire/Cargo.toml crates/deckhand-os/Cargo.toml crates/deckhand-trust/Cargo.toml \
  ':!crates/deckhand-os/src/start.rs' ':!crates/deckhand-trust/src/window.rs' ':!*/tests.rs'
