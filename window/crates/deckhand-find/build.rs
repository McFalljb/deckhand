//! Odin's grammar, which no crate has: the core's own copy.

fn main() {
    let src = "../../../vendor/tree-sitter/grammars/odin/src";
    println!("cargo::rerun-if-changed={src}");
    // (15 MB of tables: nothing to optimise in them, and slow to try)
    cc::Build::new().include(src).file(format!("{src}/parser.c")).file(format!("{src}/scanner.c")).warnings(false).opt_level(1).compile("tree-sitter-odin");
}
