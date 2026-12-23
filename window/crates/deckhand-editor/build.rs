//! Compiles the grammars of vendor/tree-sitter that gpui-component has no crate for (src/languages.rs),
//! as scripts/build-tree-sitter.sh does for the core, but small: these four are 7 MB of tables.

use std::path::Path;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    for name in ["dockerfile", "ini", "objc", "odin"] {
        let dir = Path::new("../../../vendor/tree-sitter/grammars").join(name).join("src");
        println!("cargo::rerun-if-changed={}", dir.display());
        let scanner = dir.join("scanner.c");
        let mut build = cc::Build::new();
        build.include(&dir).file(dir.join("parser.c")).warnings(false).opt_level_str("s");
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
            build.flag("-mmacosx-version-min=14.0"); // build.sh's MACOS_MIN
        }
        if scanner.exists() {
            build.file(scanner);
        }
        build.compile(&format!("dh_tree_sitter_{name}"));
    }
}
