#!/usr/bin/env bash
# The root workspace's checks, as CI runs them, each after proving which version of its tool runs: cargo
# takes a subcommand from $CARGO_HOME/bin before PATH, so an old `cargo clippy` there would run unseen.
# The versions are those of rust-toolchain.toml and devbox.json.
#
#   scripts/check-rust.sh [STEP...]   fmt clippy test shipped deny cli links boundary (default: all of them)
#   scripts/check-rust.sh long        the tests that are left out of `test` because they are long, optimised
#
# Without the pinned Rust on PATH it runs itself through devbox.
set -euo pipefail
cd "$(dirname "$0")/.."
rust=$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)
if [ "$(rustc --version 2>/dev/null | cut -d' ' -f2)" != "$rust" ] && [ -z "${DEVBOX_SHELL_ENABLED:-}" ] && command -v devbox >/dev/null; then
  exec devbox run -q -- "$0" "$@"
fi

is() { # WANT COMMAND...: its first line starts with WANT
  local want=$1 got; shift
  got=$("$@" 2>&1 | head -1) || true
  case "$got " in "$want "*) echo "check-rust: $got" ;; *)
    echo "check-rust: \`$*\` says \"$got\", not \"$want\": another copy comes first (look in ${CARGO_HOME:-~/.cargo}/bin)" >&2
    exit 1 ;;
  esac
}
tool() { is "$1 $(sed -n "s/^ *\"$1@\([^\"]*\)\".*/\1/p" devbox.json)" cargo "${1#cargo-}" --version; }

is "rustc $rust" rustc --version
is "channel = \"$rust\"" grep '^channel' window/rust-toolchain.toml
for step in "${@:-fmt clippy test shipped deny cli links boundary}"; do
  for step in $step; do
    case "$step" in
      fmt) cargo fmt --all --check ;;
      clippy) # 1.98.1's Clippy calls itself 0.1.98
        is "clippy 0.${rust%.*}" cargo clippy --version
        cargo clippy --locked --workspace --all-targets --all-features -- -D warnings ;;
      test)
        tool cargo-nextest
        # (some tests start another crate's program. Only `cargo build` writes down what one was built from,
        # which tells them that it isn't an old one; `links` would build these anyway)
        cargo build --locked --workspace --all-features --bins
        cargo nextest run --locked --workspace --all-features ;;
      long) # `#[ignore = "the same for long: …"]`, and what the lifecycle's own list calls so. Optimised, with the assertions
        tool cargo-nextest
        { read -r packages; read -r others; } < <(python3 -I scripts/check-rust-lessons.py --long) || true
        [ -n "${others:-}" ] || { echo "check-rust: long: no list of the tests" >&2; exit 1; }
        # (what some of them start: see `test`)
        # shellcheck disable=SC2086
        cargo build --locked --profile sim --all-features --bins $packages -p deckhand-holder -p deckhand-sim
        cargo build --locked --profile sim --all-features -p deckhand-client --examples
        # shellcheck disable=SC2086
        cargo nextest run --locked --cargo-profile sim --profile long --all-features $packages --run-ignored only \
          ${LONG_PART:+--partition "count:$LONG_PART"} -E "not ($others)" ;;
      shipped) # `clippy` and `test` have every feature on, so the made-up world of the tests too (`sim`, `testing`). This is the
        # only step that builds the core as it is released, without it
        cargo check --locked -p deckhand-serve --lib --bins ;;
      deny)
        tool cargo-deny
        cargo deny --locked --all-features check ;;
      cli) cargo build --locked --profile release-cli -p deckhand-cli ;;
      links) # what the shipped programs load is on every machine (the same features as `test`: little to build)
        if [ "$(uname -s)" = Linux ] && [[ "$(readlink -f "$(command -v cc)")" == /nix/store/* ]]; then
          echo "check-rust: links: skipped, nix's compiler makes programs for nix only: CI builds Linux's, and checks them"
          continue
        fi
        cargo build --locked --workspace --all-features --bins
        programs=$(mktemp -d)
        for program in deckhand-core deckhand-core-serve deckhand-cli deckhand-plugin-host; do
          cp "${CARGO_TARGET_DIR:-target}/debug/$program" "$programs/"
        done
        scripts/check-linked-libs.sh "$programs" || { rm -rf "$programs"; exit 1; }
        rm -rf "$programs" ;;
      boundary) scripts/check-rust-boundary.sh ;;
      *) echo "check-rust: no step $step" >&2; exit 2 ;;
    esac
  done
done
echo "check-rust: ok"
