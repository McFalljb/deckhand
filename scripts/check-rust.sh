#!/usr/bin/env bash
# The root workspace's checks, as CI runs them, each after proving which version of its tool runs: cargo
# takes a subcommand from $CARGO_HOME/bin before PATH, so an old `cargo clippy` there would run unseen.
# The versions are those of rust-toolchain.toml and devbox.json.
#
#   scripts/check-rust.sh [STEP...]   fmt clippy test shipped deny cli links boundary (default: all of them)
#   scripts/check-rust.sh long        the tests that are left out of `test` because they are long, optimised
#
# On GitHub one machine builds the tests and others run them (.github/workflows/ci.yml, rust-tests):
#
#   … pack, long-pack   builds what `test` and `long` run, and packs it into target/tests.tar.zst. (Without `refused`)
#   … refused           the tests that call cargo: what mustn't compile
#   … mac               the tests of what is made for the system (MAC below). With BUILD_ONLY=1 it only builds them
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

# The tests that call cargo themselves, in a build folder of their own. What mustn't compile is the same on every system
REFUSED='test(=mistakes_that_dont_compile)'
# The packages that have code of their own for macOS, or whose tests start programs, use sockets, terminals or folders there. The others
# say the same on every system, and Linux says it.
MAC='os trust files engine launch holder-wire holder release terminal client session cli plugin-host fake-app serve'

# Everything in one go. (Some tests start another crate's program. Only `cargo build` writes down what one was built from, which tells
# them that it isn't an old one. `--bins` alone has other features of toml_datetime than the tests have, and then all is built twice)
built_programs=0
build_all() { cargo build --locked --workspace --all-features --all-targets; built_programs=1; }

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
        build_all
        cargo nextest run --locked --workspace --all-features ;;
      pack)
        tool cargo-nextest
        build_all
        cargo nextest archive --locked --workspace --all-features --archive-file target/tests.tar.zst ;;
      refused)
        tool cargo-nextest
        cargo nextest run --locked --all-features -p deckhand-not-allowed -p deckhand-protocol -p deckhand-trust --test it --test not_allowed --test after_fork -E "$REFUSED" ;;
      mac)
        tool cargo-nextest
        # (the programs that some of them start: see build_all)
        # shellcheck disable=SC2086
        packages="--all-features $(printf -- '-p deckhand-%s ' $MAC sim) -p ghostty-sys"
        # shellcheck disable=SC2086
        cargo build --locked --all-targets $packages
        built_programs=1
        # shellcheck disable=SC2086
        [ -n "${BUILD_ONLY:-}" ] || cargo nextest run --locked $packages -E "not (package(deckhand-sim) | $REFUSED)" ;;
      long | long-pack) # `#[ignore = "the same for long: …"]`, and what the lifecycle's own list calls so. Optimised, with the assertions
        tool cargo-nextest
        { read -r packages; read -r others; } < <(python3 -I scripts/check-rust-lessons.py --long) || true
        [ -n "${others:-}" ] || { echo "check-rust: long: no list of the tests" >&2; exit 1; }
        # (what some of them start, too: see build_all)
        packages="--all-features $packages -p deckhand-holder -p deckhand-sim -p deckhand-client"
        # shellcheck disable=SC2086
        cargo build --locked --profile long --all-targets $packages
        # shellcheck disable=SC2086
        case "$step" in
          long) cargo nextest run --locked --cargo-profile long --profile long $packages --run-ignored only -E "not ($others)" ;;
          *) cargo nextest archive --locked --cargo-profile long --profile long $packages --archive-file target/tests.tar.zst ;;
        esac ;;
      shipped) # `clippy` and `test` have every feature on, so the made-up world of the tests too (`sim`, `testing`). This is the
        # only step that builds the core as it is released, without it
        cargo check --locked -p deckhand-serve --lib --bins ;;
      deny)
        tool cargo-deny
        cargo deny --locked --all-features check ;;
      cli) cargo build --locked --profile release-cli -p deckhand-cli ;;
      links) # what the shipped programs load is on every machine (`test` has built it already)
        if [ "$(uname -s)" = Linux ] && [[ "$(readlink -f "$(command -v cc)")" == /nix/store/* ]]; then
          echo "check-rust: links: skipped, nix's compiler makes programs for nix only: CI builds Linux's, and checks them"
          continue
        fi
        [ "$built_programs" = 1 ] || build_all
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
