//! Compiles the JavaScript engine: vendor/quickjs-ng (its VERSION lists Deckhand's patches) and the C
//! half of the sandbox, src/js_sandbox/guard.c. The language only: no os or std module is vendored.

fn main() {
    let (engine, guard) = ("../../vendor/quickjs-ng", "../../src/js_sandbox/guard.c");
    let mut build = cc::Build::new();
    // Upstream's flags and assumptions. Its asserts stay on (no NDEBUG): a value that leaked ends the process.
    build.std("gnu11").flag("-funsigned-char").flag("-fwrapv").flag("-fno-strict-aliasing").flag("-w").define("_GNU_SOURCE", None);
    // Also for a debug build: the time limits are measured on it, and without optimization a call takes several times the stack.
    build.opt_level(2);
    build.include(engine).files(["quickjs.c", "dtoa.c", "libregexp.c", "libunicode.c"].map(|file| format!("{engine}/{file}"))).file(guard);
    build.compile("deckhand_quickjs");
    for path in ["build.rs", engine, guard] {
        println!("cargo:rerun-if-changed={path}");
    }
}
