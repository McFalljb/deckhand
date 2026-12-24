#!/usr/bin/env bash
# scripts/check-rust-boundary.sh catches each forbidden thing (docs/plans/rust-core-rewrite.md §3.1): it
# passes on a copy of this tree, and says exactly what was planted in it. Then what other tools hold: the
# Clippy lists and where they count, the crates that must unwind, and check-rust.sh's proof of its tools'
# versions. Needs the pinned Rust on PATH, and compiles next to nothing.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
T=$(cd "$(mktemp -d "${TMPDIR:-/tmp}/rust-boundary.XXXXXX")" && pwd -P)
trap 'rm -rf "$T"' EXIT
failed=0
wrong() { echo "check-rust-boundary-test: FAILED: $1"; failed=1; }

# ---- the boundary check, on a copy

copy() {
  rm -rf "$T/tree"; mkdir -p "$T/tree/window" "$T/tree/vendor/tree-sitter"
  cp -R "$ROOT/Cargo.toml" "$ROOT/Cargo.lock" "$ROOT/rust-toolchain.toml" "$ROOT/crates" "$T/tree/"
  cp -R "$ROOT/vendor/tree-sitter/rust" "$T/tree/vendor/tree-sitter/" # (the root Cargo.toml's [patch] names it)
  cp "$ROOT/window/Cargo.lock" "$T/tree/window/"
  (cd "$ROOT/window" && find src crates \( -name target -o -name vendor -o -name node_modules \) -prune -o -name '*.rs' -print | tar -cf - -T -) | tar -xf - -C "$T/tree/window"
}
says() { # WHAT, the lines the check must say, and no other
  local got; got=$("$ROOT/scripts/check-rust-boundary.sh" "$T/tree" 2>&1) && [ -n "$2" ] && wrong "$1: the check passed"
  got=$(sed -n 's/^check-rust-boundary: //p; s/^\(error: [a-z ]*\).*/\1/p' <<<"$got" | grep -vx ok | sort || true)
  [ "$got" = "$(sort <<<"$2")" ] || { wrong "$1. Not as expected (<: expected, >: said):"; diff <(sort <<<"$2") <(echo "$got") || true; }
}
needs() { # CRATE NAME [KIND [EXTRA]]: gives CRATE a dependency called NAME, an empty crate of ours
  local kind=${3:-dependencies} fake="$T/fakes/$2"
  mkdir -p "$fake/src"; : > "$fake/src/lib.rs"
  printf '[package]\nname = "%s"\nversion = "99.0.0"\nedition = "2024"\n' "$2" > "$fake/Cargo.toml"
  printf '\n[%s.planted-%s]\npackage = "%s"\npath = "%s"\n%s\n' "$kind" "$2" "$2" "$fake" "${4:-}" >> "$T/tree/crates/$1/Cargo.toml"
}
ours() { printf '\n[dependencies.%s]\npath = "../%s"\n' "$2" "$2" >> "$T/tree/crates/$1/Cargo.toml"; } # CRATE needs the crate NAME
relock() { (cd "$T/tree" && cargo update --quiet --offline --workspace); }

copy
says "this tree" ""

# every way to need a crate counts
while IFS='|' read -r name kind extra; do
  copy; needs deckhand-fake-app "$name" "$kind" "$extra"; relock
  says "$name in [$kind] $extra" "tokio: deckhand-fake-app leads to it"
done <<'ROWS'
tokio|dependencies|
mio|build-dependencies|
quinn-udp|target.'cfg(windows)'.dependencies|
hyper|dependencies|optional = true
ROWS
# so does a feature of a shared crate that only deckhand-serve turns on: the core is built with it too
copy
needs deckhand-protocol tokio dependencies 'optional = true'
sed -i.bak 's/^deckhand-protocol\.workspace = true$/deckhand-protocol = { workspace = true, features = ["planted-tokio"] }/' "$T/tree/crates/deckhand-serve/Cargo.toml"
relock
says "a feature that deckhand-serve turns on" "\
tokio: deckhand-cli leads to it
tokio: deckhand-core leads to it
tokio: deckhand-plugin-host leads to it
tokio: deckhand-protocol leads to it
tokio: deckhand-sim leads to it"

copy
ours deckhand-trust deckhand-core
relock
says "a leaf crate that depends on the core" "\
core: deckhand-holder leads to it
core: deckhand-trust leads to it
sqlite: deckhand-holder leads to it
sqlite: deckhand-trust leads to it"
# (a leaf crate that the core itself uses would make a circle, which cargo refuses)
copy
ours deckhand-files deckhand-core
says "a circle" "error: cyclic package dependency"

copy
needs deckhand-cli rusqlite
needs deckhand-cli objc2-app-kit "target.'cfg(target_os = \"macos\")'.dependencies"
needs deckhand-sim gpui-fast
needs deckhand-serve quickjs-jit
: > "$T/tree/crates/deckhand-plugin-host/src/lib.rs" # (only a library can be a dependency)
ours deckhand-fake-app deckhand-plugin-host
relock
for name in deckhand-plugin-host rquickjs-sys; do printf '\n[[package]]\nname = "%s"\nversion = "0.1.0"\n' $name >> "$T/tree/window/Cargo.lock"; done
cd "$T/tree"
mkdir crates/deckhand-core/src/forgotten window/defaults
echo '//! In a folder that nobody declares.' > crates/deckhand-core/src/forgotten/mod.rs
echo '//! Beside modules that are declared.' > crates/deckhand-serve/src/edge/forgotten.rs
sed -i.bak '/^pub mod jobs;$/d; s/^pub mod ledger;$/#[path = "other.inc"]\n&/' crates/deckhand-core/src/lib.rs
echo 'const OLD: &str = "machines.json";' > crates/deckhand-core/src/other.inc
FORK='fn f(c: &mut std::process::Command) { unsafe { c.pre_exec(|| Ok(())) }; }'
echo "$FORK" >> crates/deckhand-serve/src/pty/mod.rs
echo "$FORK" >> window/src/os.rs
echo "$FORK" >> window/crates/deckhand-core-client/src/launch.rs # which has one already
: > window/crates/deckhand-app-tab/src/process.rs                # which had one
echo 'const OLD = "PI_DESK_HOME";' > window/defaults/old.js
echo 'const OLD: &str = "workspace.json";' >> window/src/os.rs
echo 'const OLD: &str = "workspace.json";' >> crates/deckhand-serve/src/import_v1/mod.rs # the importer may
sed -i.bak '/^\[lints\]$/,/^workspace/d' crates/deckhand-os/Cargo.toml
sed -i.bak 's/^deckhand-core\.workspace = true$/deckhand-core = { workspace = true, features = ["sim"] }/' crates/deckhand-serve/Cargo.toml
sed -i.bak 's/^sim = \[\]$/&\ndefault = ["sim"]/' crates/deckhand-core/Cargo.toml
cd "$ROOT"
says "one of each" "\
sqlite: deckhand-cli leads to it
appkit: deckhand-cli leads to it
host: deckhand-fake-app leads to it
sim: crates/deckhand-core/Cargo.toml asks for it
sim: crates/deckhand-serve/Cargo.toml asks for it
gpui: Cargo.lock has gpui-fast@99.0.0
engines: Cargo.lock has quickjs-jit@99.0.0
engines: window/Cargo.lock has deckhand-plugin-host quickjs-jit quickjs-jit-core quickjs-jit-macro quickjs-jit-stdlib quickjs-jit-sys rquickjs-sys
pre_exec: in the sources, but not listed: 1 crates/deckhand-serve/src/pty/mod.rs
pre_exec: in the sources, but not listed: 1 window/src/os.rs
pre_exec: in the sources, but not listed: 2 window/crates/deckhand-core-client/src/launch.rs
pre_exec: listed in this script, but not so any more: 1 window/crates/deckhand-core-client/src/launch.rs
pre_exec: listed in this script, but not so any more: 1 window/crates/deckhand-app-tab/src/process.rs
v1-names: in the sources, but not listed: 1 crates/deckhand-core/src/other.inc
v1-names: in the sources, but not listed: 1 window/defaults/old.js
v1-names: in the sources, but not listed: 1 window/src/os.rs
modules: in the sources, but not listed: 1 crates/deckhand-core/src/lib.rs
modules: crates/deckhand-core/src/forgotten/mod.rs is declared in none of: crates/deckhand-core/src/lib.rs crates/deckhand-core/src/main.rs
modules: crates/deckhand-core/src/jobs/mod.rs is declared in none of: crates/deckhand-core/src/lib.rs crates/deckhand-core/src/main.rs
modules: crates/deckhand-serve/src/edge/forgotten.rs is declared in none of: crates/deckhand-serve/src/edge/mod.rs crates/deckhand-serve/src/edge.rs
lints: crates/deckhand-os/Cargo.toml lacks: [lints] workspace = true"

# ---- Clippy: the core's list counts in the core only, the short one everywhere, the window included

mkdir -p "$T/lint/window"
cp "$ROOT/clippy.toml" "$T/lint/"
crate() { # FOLDER NAME
  mkdir -p "$T/lint/$1/$2/src"
  : > "$T/lint/$1/$2/src/lib.rs"
  printf '[package]\nname = "%s"\nversion = "0.0.0"\nedition = "2024"\n' "$2" > "$T/lint/$1/$2/Cargo.toml"
}
for at in . window; do printf '[workspace]\nresolver = "3"\nmembers = ["crates/*"]\nexclude = ["window"]\n' > "$T/lint/$at/Cargo.toml"; done
crate crates deckhand-core; crate crates deckhand-serve; crate window/crates deckhand-app-tab
cp "$ROOT/crates/deckhand-core/clippy.toml" "$T/lint/crates/deckhand-core/"
lint() { # FOLDER CRATE BODY MESSAGE: Clippy says MESSAGE, or nothing when it is empty
  echo "pub fn planted() { $3 }" > "$T/lint/$1/crates/$2/src/lib.rs"
  local got passed=1; got=$(cd "$T/lint/$1" && CARGO_TARGET_DIR="$T/lint/target" cargo clippy --quiet --offline -p "$2" -- -D warnings 2>&1) || passed=
  [ -z "$4" ] && [ -z "$passed" ] && wrong "clippy on $2: $3: $got"
  got=$(sed -n 's/^error: use of a //p' <<<"$got" | sort -u | paste -sd'|' -)
  [ "$got" = "$4" ] || wrong "clippy on $2: $3 said \"$got\", not \"$4\""
}
CALL='use std::os::unix::process::CommandExt as _; let mut c = std::process::Command::new("x"); /* SAFETY: planted */ unsafe { c.pre_exec(|| Ok(())); }'
fork='disallowed method `std::os::unix::process::CommandExt::pre_exec`'
lint . deckhand-core "$CALL" "$fork|disallowed type \`std::process::Command\`"
lint . deckhand-serve "$CALL" "$fork"
lint window deckhand-app-tab "$CALL" "$fork"
while IFS='|' read -r body said; do
  lint . deckhand-core "$body" "$said"
  lint . deckhand-serve "$body" ""
done <<'ROWS'
let _ = std::fs::read("x");|disallowed method `std::fs::read`
let _ = std::path::Path::new("x").exists();|disallowed method `std::path::Path::exists`
let _ = std::net::TcpStream::connect("x:1");|disallowed type `std::net::TcpStream`
std::process::exit(1);|disallowed method `std::process::exit`
std::thread::yield_now();|disallowed method `std::thread::yield_now`
let _ = std::time::SystemTime::UNIX_EPOCH;|disallowed type `std::time::SystemTime`
let _ = std::env::var_os("x");|disallowed method `std::env::var_os`
let _ = std::collections::HashMap::<u8, u8>::new();|disallowed type `std::collections::HashMap`
let _ = std::collections::hash_map::RandomState::new();|disallowed type `std::hash::RandomState`
let _ = std::path::absolute("x");|disallowed method `std::path::absolute`
let _ = std::os::unix::fs::lchown("x", None, None);|disallowed method `std::os::unix::fs::lchown`
let _ = std::io::stdin();|disallowed method `std::io::stdin`
let _ = std::io::stdout();|disallowed method `std::io::stdout`
let _ = std::io::stderr();|disallowed method `std::io::stderr`
let _ = std::io::pipe();|disallowed method `std::io::pipe`
println!("x");|disallowed macro `std::println`
ROWS

# ---- panic = "abort" is for the CLI alone

for crate in deckhand-core/src/lib.rs deckhand-serve/src/lib.rs deckhand-holder/src/lib.rs deckhand-plugin-host/src/main.rs deckhand-cli/src/main.rs; do
  for panic in abort unwind; do
    got=$(rustc --edition 2024 --crate-name planted --crate-type lib --emit metadata --out-dir "$T" -C panic=$panic "$ROOT/crates/$crate" 2>&1 | grep -c "^error: .*can't be built with panic") || true
    case "$panic $crate" in "abort deckhand-cli"*|unwind*) want=0 ;; *) want=1 ;; esac
    [ "$got" = $want ] || wrong "$crate with panic = $panic"
  done
done

# ---- an older tool in front of the pinned one is found

mkdir -p "$T/home/bin"
for tool in clippy nextest deny; do
  printf '#!/bin/sh\necho "cargo-%s 0.1.85"\n' $tool > "$T/home/bin/cargo-$tool"; chmod +x "$T/home/bin/cargo-$tool"
done
for step in clippy test deny; do
  if got=$(CARGO_HOME="$T/home" "$ROOT/scripts/check-rust.sh" $step 2>&1) || ! grep -q 'says "cargo-.* 0.1.85", not "' <<<"$got"; then wrong "check-rust.sh $step ran with another version: $got"; fi
done

[ $failed = 0 ] && echo "check-rust-boundary-test: ok"
exit $failed
