#!/usr/bin/env bash
# The tests of the crates that the window shares with the root workspace (window/Cargo.toml says which), for Windows: elsewhere the
# rust jobs run them. What is said behind it goes to cargo (--no-run).
set -euo pipefail
crates=()
for name in $(sed -n 's|.*path = "\.\./crates/\([^"]*\)".*|\1|p' window/Cargo.toml); do crates+=(-p "$name"); done
echo "${crates[*]}"
cargo test --locked --no-fail-fast "${crates[@]}" "$@"
