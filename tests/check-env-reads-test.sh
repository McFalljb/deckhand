#!/bin/sh
# scripts/check-env-reads.py on a temporary tree: known names pass, by a literal or a same-file
# constant; an unknown name fails by either; any other way to the environment fails unless its
# line is marked (TypeScript's process.env as a whole, an alias of it read by key; Objective-C's
# NSProcessInfo environment). Under a second; run by ./build.sh test.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
T=$(mktemp -d "${TMPDIR:-/tmp}/envreads.XXXXXX")
trap 'rm -rf "$T"' EXIT
CHECK="python3 -I $ROOT/scripts/check-env-reads.py --root $T"
mkdir -p "$T/crates/x/src" "$T/src/native" "$T/tools" "$T/integrations/pi/lib" "$T/window/src" "$T/window/crates/x/src" "$T/window/crates/x/vendor/y" "$T/window/defaults/panels"
reset() {
  rm -f "$T/crates/x/src/bad.rs" "$T/src/bad.odin" "$T/src/native/bad.m" "$T/integrations/pi/lib/bad.ts" "$T/window/crates/x/src/bad.rs" "$T/window/defaults/panels/bad.js"
  cat > "$T/src/ok.odin" <<'ODIN'
package ok
HOME_VAR :: "HOME"
a :: proc() {
	_ = os.get_env("HOME", context.temp_allocator)
	_ = os.get_env(HOME_VAR, context.temp_allocator) // a constant: HOME
	_ = os.get_env(name, context.temp_allocator) // env-read-ok: a wrapper whose callers are checked
	/* os.get_env("DECKHAND_IN_A_COMMENT") */
	_ = os.get_env(TYPED_HOME, context.temp_allocator) // a typed constant: HOME
	_ = os.get_env(core.SOCKET_VAR, context.temp_allocator) // env-read-ok: DECKHAND_SOCKET
	env, _ := os.environ(context.temp_allocator) // env-read-ok: passed on to a child whole
	buf: [64]u8
	_ = os.get_env_buf(buf[:], "HOME")
	_, _ = os.lookup_env_alloc("PATH", context.allocator)
}
TYPED_HOME : string : "HOME"
ODIN
  cat > "$T/src/native/ok.m" <<'OBJC'
static void f(void) {
	NSString* h = [[NSProcessInfo processInfo] environment][@"HOME"];
	NSString* p = [NSProcessInfo.processInfo.environment objectForKey:@"PATH"];
	NSDictionary* all = [[NSProcessInfo processInfo] environment]; // env-read-ok: logged keys only
	const char* s = getenv("SHELL");
	NSLog(@"no environment here: a string");
	// environment, environ and secure_getenv in a comment
}
OBJC
  cat > "$T/integrations/pi/lib/ok.ts" <<'TS'
/** process.env in a doc comment is not a read */
const SOCK = "DECKHAND_SOCKET";
export const TOKEN = "DECKHAND_TOKEN" as const;
const a = process.env.PI_KIT_NOTES_DIR;
const b = process.env["PI_CODING_AGENT_DIR"];
const c = process.env[SOCK];
const d = deckhandEnv(TOKEN);
for (const k of Object.keys(process.env)) { // env-read-ok: names only
}
import { spawn } from "node:child_process";
const args = process.argv.slice(2);
const msg = "the process exited; = process; { env } = process";
if (args.length === 0) process.exit(1);
const job = { process: 1 }, opts = { process: 2 };
const p1 = opts.process;
const p2 = job.process ?? null;
const p3 = process?.env?.PI_KIT_NOTES_DIR;
const text = `the process } exited
  = process; http://x ${args.map((a) => `{${a}}`).join("}")} = process;`;
const ticks = args[0].split(/[`"/]/);
TS
  cat > "$T/window/src/ok.rs" <<'RS'
//! std::env::var("DECKHAND_IN_A_COMMENT")
fn a<'a>(env: &'a Env) {
    let h = std::env::var("HOME");
    let s = env.get("DECKHAND_SOCKET");
    let t = "std::env::var(name) in a string";
    let raw = r#"a " and std::env::var(name)"#;
    let quote = '"'; /* a /* nested */ std::env::var("DECKHAND_IN_A_COMMENT") */
    let broken = env
        .get("DECKHAND_SOCKET");
    let home = std::env::var(
        "HOME",
    );
}
#[cfg(test)]
mod tests {
    fn t() { std::env::var("DECKHAND_IN_A_TEST"); }
}
RS
  printf 'fn main() { std::env::var("CARGO_ANYTHING"); }\n' > "$T/window/crates/x/build.rs"
  printf 'fn v() { std::env::var("VENDORED"); }\n' > "$T/window/crates/x/vendor/y/lib.rs"
  # window/src/surfaces.rs's listed read
  printf 'fn hook(name: &str) { env.get(name); }\n' > "$T/window/src/surfaces.rs"
  printf '// process.env in a comment\nconst processed = "process.env.HOME";\nconst t = `process.env.HOME\n${processed} process.env.HOME`;\n' > "$T/window/defaults/panels/ok.js"
}
reset
$CHECK > "$T/out" 2>&1 || { echo "check-env-reads-test: a clean tree failed:"; cat "$T/out"; exit 1; }

# each bad line, alone in its file (where: odin | m | ts | rs | js), is refused on line 2
refused() {
  reset
  kind=$1 line=$2
  case $1 in
    odin) f="$T/src/bad.odin"; printf 'package bad\n%s\n' "$2" > "$f" ;;
    m)    f="$T/src/native/bad.m"; printf '// bad\n%s\n' "$2" > "$f" ;;
    ts)   f="$T/integrations/pi/lib/bad.ts"; printf '// bad\n%s\n' "$2" > "$f" ;;
    root) f="$T/crates/x/src/bad.rs"; printf '// bad\n%s\n' "$2" > "$f" ;;
    rs)   f="$T/window/crates/x/src/bad.rs"; printf '// bad\n%s\n' "$2" > "$f" ;;
    js)   f="$T/window/defaults/panels/bad.js"; printf '// bad\n%s\n' "$2" > "$f" ;;
  esac
  shift 2
  for extra in "$@"; do printf '%s\n' "$extra" >> "$f"; done
  if $CHECK > "$T/out" 2>&1; then echo "check-env-reads-test: not refused ($kind): $line"; exit 1; fi
  grep -q "bad\.[a-z]*:2:" "$T/out" || { echo "check-env-reads-test: no line 2 for ($kind): $line"; cat "$T/out"; exit 1; }
}
refused odin 'x := os.get_env("DECKHAND_FOO", context.temp_allocator)'
refused odin 'x := os.get_env(FOO, context.temp_allocator)' 'FOO :: "DECKHAND_FOO"'
refused odin 'x := os.get_env(name, context.temp_allocator)'
refused odin 'v, _ := env_lookup(env, FOO)' 'FOO :: "DECKHAND_FOO"'
refused m 'const char* s = getenv("DECKHAND_FOO");'
refused m 'NSString* s = [[NSProcessInfo processInfo] environment][@"DECKHAND_FOO"];'
refused m 'NSString* s = [[NSProcessInfo processInfo] environment][key];'
refused m 'NSDictionary* all = NSProcessInfo.processInfo.environment;'
refused ts 'const x = process.env.DECKHAND_FOO;'
refused ts 'const x = process.env[X];' 'const X = "DECKHAND_FOO";'
refused ts 'const x = deckhandEnv(X);' 'const X = "DECKHAND_FOO";'
refused ts 'const x = process.env[name];'
refused ts 'const env = process.env; const x = env[X];' 'const X = "DECKHAND_FOO";'
refused ts 'const { DECKHAND_FOO } = process.env;'
refused ts 'spawn("sh", [], { env: { ...process.env } });'
refused ts 'const x = process["env"].DECKHAND_FOO;'
refused ts 'const x = globalThis.process.env;'
# no marker needed to get past the old checks: process itself, aliased, destructured, imported
refused ts 'const { env } = process; const x = env.DECKHAND_X;'
refused ts 'const p = process; const x = p.env.DECKHAND_X;'
refused ts 'const x = (globalThis as any).process;'
refused ts 'import { env } from "node:process";'
refused ts 'import proc from "process";'
refused ts 'const { env } = require("process");'
refused ts 'const x = require("node:process").env.DECKHAND_X;'
refused m 'NSDictionary* e = [[NSProcessInfo processInfo] environment' '];'
refused m 'const char* s = secure_getenv("HOME");'
refused m 'extern char **environ;'
refused m 'char** e = *_NSGetEnviron();'
refused odin 'env, _ := os.environ(context.temp_allocator)'
# a marker does not hide a constant: resolved, its value checked; unresolved, refused unless the
# marker names the value (a known one)
refused odin 'x := os.get_env(FOO, context.temp_allocator) // env-read-ok: a constant' 'FOO :: "DECKHAND_FOO"'
refused odin 'x := os.get_env(Z, context.temp_allocator) // env-read-ok: a typed constant' 'Z : string : "DECKHAND_FOO"'
refused odin 'x := os.get_env(FOO, context.temp_allocator) // env-read-ok: defined elsewhere'
refused odin 'x := os.get_env(FOO, context.temp_allocator) // env-read-ok: defined twice' 'FOO :: "HOME"' 'FOO :: "DECKHAND_FOO"'
refused odin 'x := os.get_env(core.FOO, context.temp_allocator) // env-read-ok: another package'
refused odin 'x := os.get_env(core.FOO, context.temp_allocator) // env-read-ok: DECKHAND_FOO'
refused ts 'const x = envToken(ENV); // env-read-ok: ENV is a constant'
refused ts 'const x = envToken(ENV); // env-read-ok: a constant' 'const ENV = "DECKHAND_FOO";'
refused m 'const char* s = getenv(NAME); // env-read-ok: a constant'
# optional chaining (#212 round 2)
refused ts 'const x = process?.env?.DECKHAND_EVIL;'
refused ts 'const x = process?.env.DECKHAND_EVIL;'
refused ts 'const x = process.env?.DECKHAND_EVIL;'
refused ts 'const x = process.env?.["DECKHAND_EVIL"];'
refused ts 'const e = process?.env;'
refused ts 'const p = process ? 1 : 0;'
# Odin's other readers: _alloc and _buf, placeholders, an aliased os
refused odin 'x := os.get_env_alloc("DECKHAND_X", context.allocator)'
refused odin 'x, _ := os.lookup_env_alloc("DECKHAND_X", context.allocator)'
refused odin 'x := os.get_env_buf(buf[:], "DECKHAND_X")'
refused odin 'x, _ := os.lookup_env_buf(buf[:], "DECKHAND_X")'
refused odin 'x := os.replace_environment_placeholders(s)'
refused odin 'e, _ := os2.environ(context.temp_allocator)'
# Shipped core programs, not just the window.
refused root 'let x = std::env::var("DECKHAND_UNKNOWN");'
refused root 'let x = std::env::var_os(format!("DECKHAND_{name}"));'
refused root 'let x = std::env::vars();'
refused root 'let x = option_env!("UNKNOWN_BUILD_KNOB");'
# the window's Rust and its panels
refused rs 'let x = std::env::var("DECKHAND_FOO");'
refused rs 'let x = env::var_os("DECKHAND_FOO").is_some();'
refused rs 'let x = std::env::var(name);'
refused rs 'let x = names.iter().filter_map(std::env::var_os);'
refused rs 'let x: Vec<_> = std::env::vars().collect();'
refused rs 'let x = option_env!("DECKHAND_FOO");'
refused rs 'let x = env.get("DECKHAND_FOO");'
refused rs 'let x = env.get(k);'
refused rs 'let x = env.get("DECKHAND_SCRIPT_STEP"); // a hook, read outside autotest.rs'
refused rs 'use std::env::{self, var};'
refused rs 'let x = unsafe { libc::getenv(p) };'
refused js 'const x = process.env.HOME;'
refused js 'const x = Bun.env.HOME;'
# a call broken over lines
refused rs 'let x = env' '    .get("DECKHAND_SCRIPT");'
refused rs 'let x = std::env::var(' '    "DECKHAND_SCRIPT",' ');'
refused rs 'let x = std::env::var_os(' '    name,' ');'
refused rs 'let x = option_env!(' '    "DECKHAND_SCRIPT"' ');'
refused rs 'let x = env /* a /* nested */ comment */ .get( // and one more' '    "DECKHAND_SCRIPT");'
refused rs 'use std::env::{' '    self, var};'
refused rs "let q = '\"'; let x = env.get(\"DECKHAND_SCRIPT\");"
refused js 'const x = process' '  .env.HOME;'
# a template's ${...} is code, however deep; so is what follows a template of several lines
# shellcheck disable=SC2016 # JavaScript's, not the shell's
{
  refused js 'const x = `${process.env.DECKHAND_TEST_ONLY}`;'
  refused js 'const x = `a ${{ b: `}${process.env.DECKHAND_TEST_ONLY}` }.b} c`;'
  refused js 'const x = `${"}"} ${process.env.DECKHAND_TEST_ONLY}`;'
  refused ts 'const x = `${process.env.DECKHAND_TEST_ONLY}`;'
  refused ts 'const x = `${(process).env.DECKHAND_TEST_ONLY}`;'
  refused ts 'const x = `${process.env[' '"DECKHAND_TEST_ONLY"' ']}`;'
  refused rs 'let prefix = r#"std::env::var("#; let x = env.get("DECKHAND_SCRIPT");'
}
reset
printf 'const a = `\n`; const x = process.env.HOME;\n' > "$T/window/defaults/panels/bad.js"
if $CHECK > "$T/out" 2>&1 || ! grep -q "bad\.js:2:" "$T/out"; then echo "check-env-reads-test: a read after a template of several lines passed"; exit 1; fi
# a listed read that is gone
reset
printf 'fn f() {}\n' > "$T/window/src/surfaces.rs"
if $CHECK > "$T/out" 2>&1 || ! grep -q "no longer reads it" "$T/out"; then echo "check-env-reads-test: a stale RUST_OK entry passed"; exit 1; fi
echo "check-env-reads-test: ok"
