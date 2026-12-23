// The vendored grammars, compiled by cc at this package's opt-level (OPT_LEVEL).
use std::{env, fs, path::PathBuf};
fn main() {
    let v1 = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../..");
    let drop = env::var("CARGO_FEATURE_NO_BIG3").is_ok();
    for g in fs::read_dir(v1.join("vendor/tree-sitter/grammars")).unwrap() {
        let g = g.unwrap().path();
        let n = g.file_name().unwrap().to_str().unwrap().to_owned();
        if !g.join("src/parser.c").exists() || (drop && ["objc", "cpp", "odin"].contains(&&*n)) { continue }
        let mut b = cc::Build::new();
        b.include(g.join("src")).file(g.join("src/parser.c")).warnings(false).flag("-w");
        if g.join("src/scanner.c").exists() { b.file(g.join("src/scanner.c")); }
        b.compile(&format!("ts_{n}"));
    }
    println!("cargo:rustc-env=U1_GRAMMARS={}", fs::canonicalize(v1.join("vendor/tree-sitter/grammars")).unwrap().display());
    println!("cargo:rerun-if-changed=build.rs");
}
