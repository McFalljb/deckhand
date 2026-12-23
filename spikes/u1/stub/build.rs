use std::{env, fmt::Write, fs, path::PathBuf};
fn has(f: &str) -> bool { env::var(format!("CARGO_FEATURE_{f}")).is_ok() }
fn main() {
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let v1 = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../..");
    if has("JSON") { protocol(&out, if has("PROTO400") { 400 } else { 40 }); }
    if has("QUICKJS") {
        // scripts/build-quickjs.sh's flags
        let q = v1.join("vendor/quickjs-ng");
        let mut b = cc::Build::new();
        b.include(&q).std("gnu11").flag("-funsigned-char").flag("-fwrapv").flag("-fno-strict-aliasing").warnings(false).flag("-w").define("_GNU_SOURCE", None);
        for f in ["quickjs", "dtoa", "libregexp", "libunicode"] { b.file(q.join(format!("{f}.c"))); }
        b.file(v1.join("src/js_sandbox/guard.c")).compile("quickjs");
        println!("cargo:rustc-env=U1_PRELUDE={}", fs::canonicalize(v1.join("src/js_sandbox/prelude.js")).unwrap().display());
    }
    println!("cargo:rerun-if-changed=build.rs");
}
// n made-up commands with 2 to 8 fields of the types v1's commands have, each a struct of its own,
// one tagged enum over them, and a result for every fourth. Field names differ, so nothing folds.
fn protocol(out: &std::path::Path, n: u32) {
    let words = ["tab", "text", "folder", "session", "limit", "force", "model", "cursor", "host", "width", "reason", "after", "branch", "path", "kind", "title"];
    let types = ["String", "Option<String>", "u64", "Option<u32>", "bool", "Vec<String>", "Option<Place>", "Mode", "Vec<Item>", "f64"];
    let mut seed = 1u32;
    let mut r = |m: usize| { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); (seed >> 8) as usize % m };
    let mut s = String::from("use serde::{Deserialize, Serialize};
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)] pub struct Place { pub machine: Option<String>, pub id: u64 }
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)] pub struct Item { pub name: String, pub at: Option<Place>, pub size: u64 }
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)] #[serde(rename_all = \"snake_case\")] pub enum Mode { Ask, Edit, Auto, Off }
");
    let mut e = String::from("#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)] #[serde(tag = \"cmd\")] pub enum Command {\n");
    for i in 0..n {
        let k = 2 + r(7);
        write!(s, "#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)] pub struct C{i} {{ ").unwrap();
        for f in 0..k { write!(s, "#[serde(default)] pub {}_{}: {}, ", words[r(16)], (i * 7 + f as u32) % 97, ["String", "Option<String>", "u64", "Option<u32>", "bool", "Vec<String>", "Option<Place>", "Vec<Item>", "f64", types[r(1)]][r(9)]).unwrap(); }
        s.push_str("}\n");
        writeln!(e, "#[serde(rename = \"{}.{}{i}\")] C{i}(C{i}),", words[r(16)], words[r(16)]).unwrap();
        if i % 4 == 0 { writeln!(e, "#[serde(rename = \"result.{i}\")] R{i} {{ ok: bool, item: Option<Item>, mode: Option<Mode>, note_{i}: Option<String> }},").unwrap(); }
    }
    std::fs::write(out.join("protocol.rs"), s + &e + "}\n").unwrap();
}
