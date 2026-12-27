//! Compiles the grammars in vendor/tree-sitter. The Tree-sitter library itself comes with the `tree-sitter` crate.

use std::path::{Path, PathBuf};

fn main() {
    let here = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    let grammars = here.join("../../vendor/tree-sitter/grammars");
    let mut build = cc::Build::new();
    build.warnings(false).flag_if_supported("-w");
    build.std("c11"); // C++'s scanner says `static_assert`, which Microsoft's compiler has only then
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        build.flag("/utf-8"); // (or it reads the sources in the machine's own code page)
    }
    build.include(grammars.join("typescript/src")); // for common/scanner.h; the others find their headers themselves
    for grammar in folders(&grammars) {
        let name = grammar.file_name().and_then(|n| n.to_str()).expect("an ASCII name").to_owned();
        if name == "common" {
            continue;
        }
        build.file(grammar.join("src/parser.c"));
        let (scanner, bounded) = (grammar.join("src/scanner.c"), here.join(format!("scanners/{name}.c")));
        if bounded.exists() {
            build.file(bounded);
        } else if scanner.exists() {
            build.file(scanner);
        }
        // Names of their own: the window has its editor's versions of the same grammars, too, and a linker takes one for both
        // without a word. (`_scan_multiline_string_end`: TOML's)
        for part in ["", "_create", "_destroy", "_scan", "_serialize", "_deserialize", "_scan_multiline_string_end"] {
            let known = format!("tree_sitter_{name}{}{part}", if part.is_empty() { "" } else { "_external_scanner" });
            build.define(&known, &*format!("deckhand_{known}"));
        }
    }
    build.compile("deckhand-grammars");
    for input in [here.join("build.rs"), here.join("scanners"), grammars] {
        println!("cargo:rerun-if-changed={}", input.display());
    }
}

fn folders(parent: &Path) -> Vec<PathBuf> {
    let entries = parent.read_dir().unwrap_or_else(|e| panic!("{}: {e}", parent.display()));
    let mut folders: Vec<PathBuf> = entries.map(|entry| entry.expect("a readable folder").path()).filter(|path| path.is_dir()).collect();
    folders.sort();
    folders
}
