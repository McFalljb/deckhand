#!/usr/bin/env bash
# scripts/check-rust-boundary.sh catches each forbidden thing (docs/plans/rust-core-rewrite.md §3.1): it
# passes on a copy of this tree, and says exactly what was planted in it. Then what other tools hold: the
# Clippy lists and where they count, the crates that must unwind, and check-rust.sh's proof of its tools'
# versions. Needs the pinned Rust on PATH, and compiles next to nothing.
#
#   tests/check-rust-boundary-test.sh [domains]   only the rules of the domains: a few seconds, without Rust
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
T=$(cd "$(mktemp -d "${TMPDIR:-/tmp}/rust-boundary.XXXXXX")" && pwd -P)
trap 'rm -rf "$T"' EXIT
failed=0
wrong() { echo "check-rust-boundary-test: FAILED: $1"; failed=1; }

# ---- what the domains of the core use of each other: a small core of the test's own, so that no lane's work changes it

# (Each case is a tree of its own, `$T/domains/N`, with what is planted in it. One Python then checks them all: to start one for each
# took longer than what they do)
cases=0
small_core() { # the next case, with nothing wrong yet. (`settings` and the engine stand in packages of their own, as in the real one)
  cases=$((cases + 1))
  core="$T/domains/$cases/crates/deckhand-core/src"
  [ $cases = 1 ] || { cp -R "$T/domains/1" "$T/domains/$cases"; return; }
  mkdir -p "$core"/{engine,docs,activity,sessions,web} "$T"/domains/1/crates/deckhand-{engine/src/engine,settings/src/settings}
  printf 'pub use deckhand_engine::{model, views};\npub use deckhand_settings as settings;\n' > "$core/lib.rs"
  echo 'mod settings; pub use settings::*;' > "$core/../../deckhand-settings/src/lib.rs"
  echo 'pub struct Cx;' > "$core/../../deckhand-engine/src/engine/mod.rs"
  cat > "$core/tables.rs" <<'RUST'
domains! {
    // The lowest first.
    settings: Settings [];
    docs: Docs [Settings];
    activity: Activity [];
    sessions: Sessions [Docs Activity];
    web: Web [Docs Sessions];
    #[cfg(test)]
    probe: Probe [Settings];
}
commands! {
    engine: StateGet;
    docs: DocOpen DocSave;
    sessions: TabClose;
}
RUST
  : > "$core/../../deckhand-settings/src/settings/mod.rs"; : > "$core/activity/mod.rs"
  echo 'impl Handle<Own> for StateGet {}' > "$core/engine/mod.rs"
  printf 'mod text;\n#[cfg(test)]\nmod proofs;\nuse crate::settings;\nstate! { pub struct Docs {} }\nstubs! { Docs; files: DocOpen DocSave; }\n' > "$core/docs/mod.rs"
  : > "$core/docs/text.rs"; echo 'use crate::sessions;' > "$core/docs/proofs.rs"
  echo 'use crate::{activity::Activity, docs}; fn hear(cx: &mut Cx<'"'_'"'>, news: &News) { if let Some(docs::News::Saved) = news.of() { cx.model[Activity].post() } }' > "$core/sessions/mod.rs"
  printf 'use crate::docs;\nstubs! {}\n' > "$core/web/mod.rs" # (half built: it will use `sessions`)
}
whats=() saids=() tells=()
refuses() { whats[cases]=$1 saids[cases]=$2; } # WHAT, what is said of this case, as `rule: the first words`, or nothing
says_to() { tells[cases]="${tells[cases]:-}$1"$'\n'; } # each refusal says what to do
small_core
refuses "nothing wrong" ""
while IFS=@ read -r file code said; do
  small_core; mkdir -p "$core/${file%/*}"; echo "${code//\\n/$'\n'}" >> "$core/$file"
  refuses "$code in $file" "$said"
done <<'ROWS'
docs/mod.rs@fn f(cx: &mut Cx<'_>) { crate::sessions::close(cx) }@domains: docs uses sessions
docs/mod.rs@use crate::{engine::Cx, sessions::{self as above, Tab}};@domains: docs uses sessions
docs/text.rs@use crate as root; fn f() { root::sessions::close() }@domains: docs uses sessions
docs/text.rs@use super::super::activity;@domains: docs uses activity
docs/text.rs@type Bell = Vec<crate::activity::Notice>;@domains: docs uses activity
docs/text.rs@use crate::*;@domains: crate::* takes whatever there is
docs/text.rs@fn f(see: &See<'_>) { see .model [crate::sessions::Sessions].tab() }@domains: docs uses sessions
docs/text.rs@use crate::sessions::Sessions as All; fn f(all: &Model) { all[All].tab() }@domains: docs uses sessions
docs/text.rs@fn hear(news: &News) { if let Some(it) = news.of::<crate::sessions::News>() {} }@domains: docs uses sessions
docs/text.rs@use crate::tables::*;@domains: crate::tables::* takes whatever there is
docs/text.rs@fn f(cx: &mut Cx<'_>) { (crate::ALL.above.terminals.holder_gone)(cx) }@domains: crate::ALL leads to every domain
../../deckhand-settings/src/settings/mod.rs@use crate::docs;@domains: settings uses docs
activity/mod.rs@use deckhand_settings::Settings;@domains: activity uses settings
activity/mod.rs@use deckhand_engine::engine::Cx;@
engine/mod.rs@pub use deckhand_settings::Settings;@passed-on: crate::settings::Settings is offered here
docs/mod.rs@// crate::sessions, cx.model[Sessions] /* " */@
docs/mod.rs@const SAID: &str = "\"crate::sessions"; const RAW: &str = r#"crate::activity"#; const MARK: char = '"'; fn f<'a>(_: &'a str) {}@
docs/mod.rs@#[cfg(test)] mod tests { use crate::sessions; fn f(cx: &Cx<'_>) { cx.model[crate::activity::Activity].post() } }@
docs/mod.rs@#[cfg(test)] pub(crate) fn f() -> [u8; 2] { crate::sessions::two() }@
docs/mod.rs@#[cfg(any(test, feature = "sim"))] pub(crate) mod tests { use crate::sessions; }@
docs/mod.rs@#[cfg(any(test, feature = "testing"))] pub(crate) mod tests { use crate::sessions; }@
docs/mod.rs@#[cfg(any(test, feature = "web"))] mod more { use crate::sessions; }@domains: docs uses sessions
docs/mod.rs@fn f(view: &View) { let sessions = view.sessions.len(); activity::seen(sessions, view.activity) }@
docs/mod.rs@use deckhand_protocol::{activity::Exit, view::sessions, news::News::Sessions};@
docs/mod.rs@pub enum News { Sessions } fn f() { News::Sessions; }@
engine/mod.rs@use crate::sessions::Sessions; fn f(cx: &Cx<'_>) { cx.model[Sessions].tab() }@
more/mod.rs@state! { pub struct More {} }@place: more has a state More
docs/text.rs@state! { #[derive(Debug)] pub struct Extra {} } impl Domain for Extra {}@place: docs has a state Extra
../../deckhand-engine/src/engine/mod.rs@state! { pub struct Own {} }@
../../deckhand-engine/src/engine/mod.rs@state! { pub struct Own {} } state! { pub struct More {} }@place: engine has a state More
docs/text.rs@impl engine::above::StartsPrograms for Text {}@keys: only launch may name StartsPrograms
docs/mod.rs@use engine::above::StartsPrograms as Permit; mod local { impl super::Permit for Local {} }@keys: only launch may name StartsPrograms
activity/mod.rs@pub(super) use above::{Machines, SpeaksForTerminals as It};@keys: only terminal may name SpeaksForTerminals
engine/mod.rs@pub use deckhand_engine::engine::above::StartsPrograms;@keys: only launch may name StartsPrograms
../../deckhand-engine/src/engine/mod.rs@pub trait StartsPrograms {} fn f(_: impl StartsPrograms) {}@
launch/mod.rs@use engine::above::StartsPrograms; impl StartsPrograms for Sole {}@
sessions/mod.rs@pub use crate::docs::Doc;@passed-on: crate::docs::Doc is offered here
sessions/mod.rs@pub use crate::docs;@passed-on: crate::docs is offered here
engine/mod.rs@pub use deckhand_settings as settings;@passed-on: crate::settings is offered here
engine/mod.rs@use crate::docs; pub(crate) type Text = docs::Doc;@passed-on: crate::docs::Doc is offered here
docs/mod.rs@pub use text::Text; pub type Texts = Vec<Text>;@
docs/mod.rs@pub(crate) mod outline;@door: everybody can reach into the part outline of docs
docs/text.rs@impl Docs { fn a(&self) {} pub(crate) const fn peek(&self) {} }@door: a part of docs offers everybody Docs::peek
docs/mod.rs@impl Docs { pub fn peek(&self) {} } mod outline; #[cfg(test)] pub(crate) mod testing;@
docs/text.rs@impl Docs { pub(super) fn peek(&self) {} } pub struct Text; impl Text { pub fn len(&self) {} }@
docs/text.rs@impl engine::Handle<Docs> for desk::TabClose {}@handlers: TabClose is handled here
docs/text.rs@use desk::TabClose as It; impl Handle<Docs> for It {}@handlers: TabClose is handled here
engine/mod.rs@stubs! { Own; files: DocSave; }@handlers: DocSave is handled here
docs/text.rs@impl Handle<Docs> for DocSave {} impl Unasked for TabClose {}@
../../deckhand-settings/src/limits.rs@deckhand_engine::limits! {\n    /// Of these.\n    RULES_MAX: usize = 2, Wire Refuse;\n}@limits: no test is named for RULES_MAX
engine/../limits.rs@limits! {\n    A_MAX: usize = 2, Wire Refuse;\n}\nconst _: fn(Which) -> fn() = |of| match of { W::A_MAX => full };@
docs/text.rs@use deckhand_files::{system::git as it, save::Saved};@files: deckhand_files::system::git may reach files or programs
docs/text.rs@use deckhand_files::program::{Ran, act};@files: deckhand_files::program::act may reach files or programs
docs/text.rs@use deckhand_files::save::{self, Why}; fn f() { save::save(it); save::save(it) }@files: deckhand_files::save::save may reach files or programs
docs/text.rs@use deckhand_files::save::*;@files: deckhand_files::save::* may reach files or programs
engine/mod.rs@fn f(deckhand_home: &Place) { deckhand_os::process::fork() }@files: deckhand_os::process::fork may reach files or programs
docs/text.rs@use deckhand_files::{parsers::toml, save::{self, Saved}}; fn f(_: save::Why) { toml::parse() }@
docs/text.rs@use deckhand_files::sqlite::memory::{Index, Sees}; fn f(index: &mut Index) { index.search(Sees::nothing()) }@
docs/text.rs@use deckhand_files::sqlite::memory::Index; fn f() { Index::open(at) }@files: deckhand_files::sqlite::memory::Index::open may reach files or programs
docs/text.rs@use deckhand_files::sqlite::memory; fn f() { memory::Index::open(at) }@files: deckhand_files::sqlite::memory::Index::open may reach files or programs
ROWS
# a line that isn't used, once the domain is built. What only its tests use doesn't count
small_core; echo '#[cfg(test)] mod tests { use crate::sessions; }' >> "$core/web/mod.rs"
refuses "half built" ""
small_core; echo '#[cfg(test)] mod tests { use crate::sessions; }' >> "$core/web/mod.rs"
sed -i.bak '/^stubs/d' "$core/web/mod.rs"
refuses "built" "unused: web doesn't use sessions"
says_to "Take that off its line."
small_core; echo 'use crate::{docs, sessions};' >> "$core/activity/mod.rs"
says_to "Add it to that line"
says_to "Let \`sessions\` call \`activity\`"
refuses "a lower one uses two above it" $'domains: activity uses docs\ndomains: activity uses sessions'
python3 -I - "$ROOT/scripts/check-rust-domains.py" "$T/domains" $cases <<'PY'
import contextlib, os, pathlib, runpy, sys
script, trees, cases = sys.argv[1], pathlib.Path(sys.argv[2]), int(sys.argv[3])
for case in range(1, cases + 1):
    os.chdir(trees / str(case))
    with open("said", "w") as said, contextlib.redirect_stdout(said), contextlib.suppress(SystemExit):
        runpy.run_path(script)
PY
for case in $(seq $cases); do
  all=$(cat "$T/domains/$case/said")
  got=$(sed 's/^check-rust-boundary: \([a-z-]*: \)[^ ]*: /\1/; /^    /d; s/`//g; s/,.*//' <<<"$all")
  [ "$got" = "${saids[case]}" ] || wrong "domains: ${whats[case]}: said \"$got\", not \"${saids[case]}\""
  while read -r told; do [[ "$all" == *"$told"* ]] || wrong "domains: nobody is told \"$told\""; done <<<"${tells[case]:-}"
done
[ "${1:-}" != domains ] || { [ $failed != 0 ] || echo "check-rust-boundary-test: domains ok"; exit $failed; }

# ---- the boundary check, on a copy

copy() { # (once: what is planted before the last case is all in manifests, and `fresh` takes that back)
  mkdir -p "$T/tree/window" "$T/tree/vendor/tree-sitter" "$T/tree/tests"
  cp -R "$ROOT/tests/fixtures.lock" "$ROOT/tests/readonly-corpus" "$ROOT/tests/import-v1" "$T/tree/tests/"
  cp -R "$ROOT/Cargo.toml" "$ROOT/Cargo.lock" "$ROOT/rust-toolchain.toml" "$ROOT/crates" "$T/tree/"
  cp -R "$ROOT/vendor/tree-sitter/rust" "$T/tree/vendor/tree-sitter/" # (the root Cargo.toml's [patch] names it)
  cp "$ROOT/window/Cargo.lock" "$T/tree/window/"
  (cd "$ROOT/window" && find src crates \( -name target -o -name vendor -o -name node_modules \) -prune -o -name '*.rs' -print | tar -cf - -T -) | tar -xf - -C "$T/tree/window"
}
fresh() { (cd "$ROOT" && tar -cf - Cargo.toml Cargo.lock crates/*/Cargo.toml) | tar -xf - -C "$T/tree"; }
says() { # WHAT, the lines the check must say, and no other (but for the number of a line)
  local got; got=$("$ROOT/scripts/check-rust-boundary.sh" "$T/tree" 2>&1) && [ -n "$2" ] && wrong "$1: the check passed"
  got=$(sed -n 's/^\(check-rust-boundary: .*\.rs\):[0-9]*:/\1:/; s/^check-rust-boundary: //p; s/^\(error: [a-z ]*\).*/\1/p' <<<"$got" | grep -vx ok | sort || true)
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

# every way to need a crate counts. (Each in a program that nothing else needs, so that each has a line of its own)
needs deckhand-fake-app tokio
needs deckhand-plugin-host mio build-dependencies
needs deckhand-cli quinn-udp "target.'cfg(windows)'.dependencies"
needs deckhand-sim hyper dependencies 'optional = true'
relock
says "tokio in four ways" "\
tokio: deckhand-cli leads to it
tokio: deckhand-fake-app leads to it
tokio: deckhand-plugin-host leads to it
tokio: deckhand-sim leads to it"
# so does a feature of a shared crate that only deckhand-serve turns on: the core is built with it too
fresh
needs deckhand-protocol tokio dependencies 'optional = true'
sed -i.bak 's/^deckhand-protocol\.workspace = true$/deckhand-protocol = { workspace = true, features = ["planted-tokio"] }/' "$T/tree/crates/deckhand-serve/Cargo.toml"
relock
says "a feature that deckhand-serve turns on" "\
tokio: deckhand-activity leads to it
tokio: deckhand-cli leads to it
tokio: deckhand-client leads to it
tokio: deckhand-core leads to it
tokio: deckhand-docs leads to it
tokio: deckhand-engine leads to it
tokio: deckhand-fake-app leads to it
tokio: deckhand-harness leads to it
tokio: deckhand-launch leads to it
tokio: deckhand-ledger leads to it
tokio: deckhand-memory leads to it
tokio: deckhand-plugin-host leads to it
tokio: deckhand-policy leads to it
tokio: deckhand-protocol leads to it
tokio: deckhand-session leads to it
tokio: deckhand-settings leads to it
tokio: deckhand-shown leads to it
tokio: deckhand-sim leads to it
tokio: deckhand-terminal leads to it
tokio: deckhand-workspace leads to it"

fresh
ours deckhand-trust deckhand-core
relock
says "a leaf crate that depends on the core" "\
core: deckhand-holder leads to it
core: deckhand-session leads to it
core: deckhand-trust leads to it
engine: deckhand-holder leads to it
engine: deckhand-session leads to it
engine: deckhand-trust leads to it
sqlite: deckhand-holder leads to it
sqlite: deckhand-session leads to it
sqlite: deckhand-trust leads to it"
# (a leaf crate that the core itself uses would make a circle, which cargo refuses)
fresh
ours deckhand-files deckhand-core
says "a circle" "error: cyclic package dependency"

fresh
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
sed -i.bak '/^pub mod jobs;$/d; s/^pub mod web;$/#[path = "other.inc"]\n&/' crates/deckhand-core/src/lib.rs
echo '#[path = "elsewhere.rs"] mod elsewhere;' >> crates/deckhand-policy/src/policy/matrix/mod.rs # which has one already
echo 'use crate::toolset;' >> crates/deckhand-settings/src/settings/mod.rs
echo 'const OLD: &str = "machines.json";' > crates/deckhand-core/src/other.inc
FORK='fn f(c: &mut std::process::Command) { unsafe { c.pre_exec(|| Ok(())) }; }'
echo "$FORK" >> crates/deckhand-serve/src/login_agent/mod.rs
echo "$FORK" >> window/src/os.rs
echo 'const OLD = "PI_DESK_HOME";' > window/defaults/old.js
echo 'const OLD: &str = "workspace.json";' >> window/src/os.rs
echo 'const OLD: &str = "workspace.json";' >> crates/deckhand-serve/src/import_v1/mod.rs # the importer may
cat >> crates/deckhand-serve/src/edge/mod.rs <<'RUST'
fn f() { rustix::io::read(it, room); std::fs::copy(a, b); File::create(a); file.sync_all(); File::options().append(true); libc::waitid(it) }
fn goes_on() { process::reset_signals(); goes(on) }
fn does_right() { process::reset_signals_but(&[1]); process::ignore_broken_pipes(); }
// std::fs::copy(a, b)
const SAID: &str = "std::fs::copy(a, b)";
#[cfg(test)] mod planted { fn f() { std::fs::copy(a, b); } #[test] #[ignore = "it fails"]
#[ignore = "it fails"] fn it_fails() {} }
RUST
echo 'fn f(it: &str) { it.parse::<jiff::ZonedDateTime>() }' >> crates/deckhand-settings/src/settings/mod.rs
sed -i.bak 's/waitid/waits/' window/src/git/run.rs
rm crates/deckhand-terminal/clippy.toml crates/deckhand-policy/clippy.toml; echo 'disallowed-methods = []' > crates/deckhand-policy/clippy.toml
echo more >> tests/readonly-corpus/words.txt; rm tests/import-v1/box.py
sed -i.bak '/^\[lints\]$/,/^workspace/d' crates/deckhand-os/Cargo.toml
sed -i.bak 's/^deckhand-core\.workspace = true$/deckhand-core = { workspace = true, features = ["sim"] }/' crates/deckhand-serve/Cargo.toml
sed -i.bak 's/^sim = .*$/&\ndefault = ["sim"]/' crates/deckhand-core/Cargo.toml
sed -i.bak '/^\[dependencies\]$/,/^$/s/^deckhand-engine\.workspace = true$/deckhand-engine = { workspace = true, features = ["testing"] }/' crates/deckhand-policy/Cargo.toml
cd "$ROOT"
EDGE=crates/deckhand-serve/src/edge/mod.rs LIST='and the list in check-rust-lessons.py'
says "one of each" "\
sqlite: deckhand-cli leads to it
appkit: deckhand-cli leads to it
host: deckhand-fake-app leads to it
sim: crates/deckhand-core/Cargo.toml asks for it
sim: crates/deckhand-policy/Cargo.toml asks for \`testing\`, and not for its tests
sim: crates/deckhand-serve/Cargo.toml asks for it
gpui: Cargo.lock has gpui-fast@99.0.0
engines: Cargo.lock has quickjs-jit@99.0.0
engines: window/Cargo.lock has deckhand-plugin-host quickjs-jit quickjs-jit-core quickjs-jit-macro quickjs-jit-stdlib quickjs-jit-sys rquickjs-sys
pre_exec: in the sources, but not listed: 1 crates/deckhand-serve/src/login_agent/mod.rs
pre_exec: in the sources, but not listed: 1 window/src/os.rs
v1-names: in the sources, but not listed: 1 crates/deckhand-core/src/other.inc
v1-names: in the sources, but not listed: 1 window/defaults/old.js
v1-names: in the sources, but not listed: 1 window/src/os.rs
modules: in the sources, but not listed: 1 crates/deckhand-core/src/lib.rs
modules: in the sources, but not listed: 2 crates/deckhand-policy/src/policy/matrix/mod.rs
modules: listed in this script, but not so any more: 1 crates/deckhand-policy/src/policy/matrix/mod.rs
modules: crates/deckhand-core/src/forgotten/mod.rs is declared in none of: crates/deckhand-core/src/lib.rs crates/deckhand-core/src/main.rs
modules: crates/deckhand-core/src/jobs/mod.rs is declared in none of: crates/deckhand-core/src/lib.rs crates/deckhand-core/src/main.rs
modules: crates/deckhand-serve/src/edge/forgotten.rs is declared in none of: crates/deckhand-serve/src/edge/mod.rs crates/deckhand-serve/src/edge.rs
clippy: crates/deckhand-policy/clippy.toml isn't a link to ../deckhand-core/clippy.toml
clippy: crates/deckhand-terminal/clippy.toml isn't a link to ../deckhand-core/clippy.toml
domains: crates/deckhand-settings/src/settings/mod.rs: \`settings\` uses \`toolset\`, which comes after it in \`domains!\` (tables.rs)
raw-read: $EDGE has 1, $LIST says 0
file-acts: $EDGE has 1, $LIST says 0
waitid: $EDGE has 1, $LIST says 0
waitid: window/src/git/run.rs has 0, $LIST still says 1
program-copy: $EDGE has 1, $LIST says 0
log-append: $EDGE has 1, $LIST says 0
drive-flush: $EDGE has 1, $LIST says 0
signals-pair: $EDGE has 1, $LIST says 0
zoned-parse: crates/deckhand-settings/src/settings/mod.rs has 1, $LIST says 0
ignored: $EDGE: it_fails is left out because \"it fails\"
fixtures: not as tests/fixtures.lock says: tests/import-v1/box.py tests/readonly-corpus/words.txt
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
crate crates deckhand-core; crate crates deckhand-engine; crate crates deckhand-serve; crate window/crates deckhand-app-tab
cp "$ROOT/crates/deckhand-core/clippy.toml" "$T/lint/crates/deckhand-core/"
cp -P "$ROOT/crates/deckhand-engine/clippy.toml" "$T/lint/crates/deckhand-engine/" # (a link: Clippy goes along it)
lint() { # FOLDER CRATE BODIES MESSAGES: of each line of BODIES Clippy says what MESSAGES has for its number, as `N message`, and nothing else
  awk '{print "pub fn planted_" NR "() { " $0 " }"}' <<<"$3" > "$T/lint/$1/crates/$2/src/lib.rs"
  local got all; all=$(cd "$T/lint/$1" && CARGO_TARGET_DIR="$T/lint/target" cargo clippy --quiet --offline --message-format short -p "$2" -- -D warnings 2>&1) || true
  got=$(sed -n 's/^.*lib\.rs:\([0-9]*\):[0-9]*: error: use of a \(disallowed [a-z]* `[^`]*`\).*/\1 \2/p' <<<"$all" | sort -u)
  [ "$got" = "$(sort -u <<<"$4")" ] || { wrong "clippy on $2. Not as expected (<: expected, >: said):"; diff <(sort -u <<<"$4") <(echo "$got") || true; }
  got=$(grep error <<<"$all" | grep -vE 'error: use of a disallowed |^error: could not compile ' || true); [ -z "$got" ] || wrong "clippy on $2: $got"
}
CALL='use std::os::unix::process::CommandExt as _; let mut c = std::process::Command::new("x"); /* SAFETY: planted */ unsafe { c.pre_exec(|| Ok(())); }'
fork='disallowed method `std::os::unix::process::CommandExt::pre_exec`'
bodies=$CALL messages="1 $fork"$'\n''1 disallowed type `std::process::Command`' n=1
while IFS='|' read -r body said; do
  n=$((n + 1)) bodies+=$'\n'$body messages+=$'\n'"$n $said"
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
lint . deckhand-core "$bodies" "$messages"
lint . deckhand-serve "$bodies" "1 $fork"
lint window deckhand-app-tab "$CALL" "1 $fork"
lint . deckhand-engine 'let _ = std::fs::read("x");' '1 disallowed method `std::fs::read`'

# ---- panic = "abort" is for the CLI alone

for crate in deckhand-engine/src/lib.rs deckhand-serve/src/lib.rs deckhand-holder/src/lib.rs deckhand-plugin-host/src/main.rs deckhand-cli/src/main.rs; do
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
