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
  rm -rf "$T/tree"; mkdir -p "$T/tree/window"
  cp -R "$ROOT/Cargo.toml" "$ROOT/Cargo.lock" "$ROOT/rust-toolchain.toml" "$ROOT/crates" "$T/tree/"
  cp "$ROOT/window/Cargo.lock" "$T/tree/window/"
  (cd "$ROOT/window" && find src crates \( -name target -o -name vendor -o -name node_modules \) -prune -o -name '*.rs' -print | tar -cf - -T -) | tar -xf - -C "$T/tree/window"
}
says() { # WHAT, the lines the check must say, and no other
  local got; got=$("$ROOT/scripts/check-rust-boundary.sh" "$T/tree" 2>&1) && [ -n "$2" ] && wrong "$1: the check passed"
  got=$(sed -n 's/^check-rust-boundary: //p; s/^\(error: [a-z ]*\).*/\1/p' <<<"$got" | grep -v '^ok ' | sort || true)
  [ "$got" = "$(sort <<<"$2")" ] || { wrong "$1. Not as expected (<: expected, >: said):"; diff <(sort <<<"$2") <(echo "$got") || true; }
}
needs() { # CRATE NAME [KIND [EXTRA]]: gives CRATE a dependency called NAME, an empty crate of ours
  local kind=${3:-dependencies} fake="$T/fakes/$2"
  mkdir -p "$fake/src"; : > "$fake/src/lib.rs"
  printf '[package]\nname = "%s"\nversion = "99.0.0"\nedition = "2024"\n' "$2" > "$fake/Cargo.toml"
  printf '\n[%s.planted-%s]\npackage = "%s"\npath = "%s"\n%s\n' "$kind" "$2" "$2" "$fake" "${4:-}" >> "$T/tree/crates/$1/Cargo.toml"
}
relock() { (cd "$T/tree" && cargo update --quiet --offline --workspace); }

copy
says "this tree" ""

needs deckhand-files tokio # which the core uses
needs deckhand-core quinn-udp "target.'cfg(windows)'.dependencies"
needs deckhand-holder mio build-dependencies
needs deckhand-cli hyper dependencies 'optional = true'
needs deckhand-cli rusqlite
needs deckhand-holder objc2-app-kit "target.'cfg(target_os = \"macos\")'.dependencies"
needs deckhand-sim gpui-fast
needs deckhand-serve quickjs-jit
relock
printf '\n[[package]]\nname = "deckhand-plugin-host"\nversion = "0.1.0"\n' >> "$T/tree/window/Cargo.lock"
cd "$T/tree"
mkdir crates/deckhand-core/src/forgotten
echo '//! In a folder that nobody declares.' > crates/deckhand-core/src/forgotten/mod.rs
echo '//! Beside modules that are declared.' > crates/deckhand-serve/src/edge/forgotten.rs
sed -i.bak '/^pub mod jobs;$/d' crates/deckhand-core/src/lib.rs
echo 'fn f(c: &mut std::process::Command) { unsafe { c.pre_exec(|| Ok(())) }; }' >> crates/deckhand-serve/src/pty/mod.rs
echo 'fn f(c: &mut std::process::Command) { unsafe { c.pre_exec(|| Ok(())) }; }' >> window/src/os.rs
echo 'const OLD: &str = "PI_DESK_HOME";' >> window/src/os.rs
echo 'const OLD: &str = "machines.json";' >> crates/deckhand-serve/src/io/mod.rs
echo 'const OLD: &str = "workspace.json";' >> crates/deckhand-serve/src/import_v1/mod.rs # the importer may
: > window/crates/deckhand-core-client/src/launch.rs # on both lists, and clean now
sed -i.bak '/^\[lints\]$/,/^workspace/d' crates/deckhand-os/Cargo.toml
os=$(wc -l < window/src/os.rs | tr -d ' ') pty=$(wc -l < crates/deckhand-serve/src/pty/mod.rs | tr -d ' ') io=$(wc -l < crates/deckhand-serve/src/io/mod.rs | tr -d ' ')
cd "$ROOT"
says "one of each" "\
tokio: deckhand-core needs quinn-udp tokio
tokio: deckhand-holder needs mio
tokio: deckhand-cli needs hyper
lean: deckhand-cli needs rusqlite
lean: deckhand-holder needs objc2-app-kit
gpui: Cargo.lock has gpui-fast
engines: Cargo.lock has quickjs-jit, beside deckhand-plugin-host's own engine
engines: window/Cargo.lock has deckhand-plugin-host, beside the panels' engine
modules: crates/deckhand-core/src/forgotten/mod.rs is declared in none of: crates/deckhand-core/src/lib.rs crates/deckhand-core/src/main.rs
modules: crates/deckhand-core/src/jobs/mod.rs is declared in none of: crates/deckhand-core/src/lib.rs crates/deckhand-core/src/main.rs
modules: crates/deckhand-serve/src/edge/forgotten.rs is declared in none of: crates/deckhand-serve/src/edge/mod.rs crates/deckhand-serve/src/edge.rs
pre_exec: crates/deckhand-serve/src/pty/mod.rs: $pty:fn f(c: &mut std::process::Command) { unsafe { c.pre_exec(|| Ok(())) }; }
pre_exec: window/src/os.rs: $((os - 1)):fn f(c: &mut std::process::Command) { unsafe { c.pre_exec(|| Ok(())) }; }
pre_exec: window/crates/deckhand-core-client/src/launch.rs has none any more: take it off the list in scripts/check-rust-boundary.sh
v1-names: crates/deckhand-serve/src/io/mod.rs: $io:const OLD: &str = \"machines.json\";
v1-names: window/src/os.rs: $os:const OLD: &str = \"PI_DESK_HOME\";
v1-names: window/crates/deckhand-core-client/src/launch.rs has none any more: take it off the list in scripts/check-rust-boundary.sh
lints: crates/deckhand-os/Cargo.toml lacks: [lints] workspace = true"

copy
printf '\n[dependencies.deckhand-core]\nworkspace = true\n' >> "$T/tree/crates/deckhand-trust/Cargo.toml"
relock
says "a leaf crate that depends on the core" "\
leaf: deckhand-trust needs deckhand-core
lean: deckhand-holder needs libsqlite3-sys rusqlite sqlite-wasm-rs"
# (a leaf crate that the core itself uses would make a circle, which cargo refuses)
copy
printf '\n[dependencies.deckhand-core]\nworkspace = true\n' >> "$T/tree/crates/deckhand-files/Cargo.toml"
says "a circle" "error: cyclic package dependency"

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
FORK='use std::os::unix::process::CommandExt as _; let mut c = std::process::Command::new("x"); /* SAFETY: planted */ unsafe { c.pre_exec(|| Ok(())); }'
fork='disallowed method `std::os::unix::process::CommandExt::pre_exec`'
lint . deckhand-core "$FORK" "$fork|disallowed type \`std::process::Command\`"
lint . deckhand-serve "$FORK" "$fork"
lint window deckhand-app-tab "$FORK" "$fork"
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
