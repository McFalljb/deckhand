//! What a file has in it: its functions, types, headings or keys, in their order. It is the core's outline
//! ([`deckhand_syntax`]), as the editor and the panels take it.

use std::{
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

use deckhand_syntax::{Language, Limits, SymbolKind};
use serde::Serialize;

const SYMBOLS_MAX: usize = 2000;
/// A longer text, or one that takes longer to read, is a table or a bundle: it has none.
const BYTES_MAX: usize = 4 << 20;
const TIME_MAX: Duration = Duration::from_secs(1);

#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct Symbol {
    pub name: String,
    pub kind: &'static str,
    /// Where its name is, both from 1; the column in characters.
    pub line: usize,
    pub column: usize,
    /// The lines it is on, the last one too.
    #[serde(skip)]
    pub lines: (usize, usize),
    /// How many others it is in.
    pub depth: usize,
    /// What it is in, or a method's receiver.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

/// The symbols of the file at `path`, which has this `text`. None for a kind of file it cannot read.
pub fn symbols(path: &str, text: &str) -> Vec<Symbol> {
    within(TIME_MAX, path, text)
}

fn within(most: Duration, path: &str, text: &str) -> Vec<Symbol> {
    static NEVER: AtomicBool = AtomicBool::new(false);
    let started = Instant::now();
    let late = || started.elapsed() > most;
    let limits = Limits { bytes: BYTES_MAX, symbols: SYMBOLS_MAX, embedded_bytes: 0, cancelled: &NEVER, out_of_time: &late, embedded_out_of_time: &late };
    let read = Language::for_path(path).and_then(|language| deckhand_syntax::outline(language, text, &limits).ok()).unwrap_or_default();
    // (an empty line at the end is in none)
    let last = text.lines().count().max(1);
    let own = |one: deckhand_syntax::Symbol| Symbol {
        name: one.name,
        kind: match one.kind {
            SymbolKind::Interface => "interface",
            SymbolKind::Module => "module",
            kind => kind.label(),
        },
        line: one.at.0 as usize,
        column: one.at.1 as usize,
        lines: (one.line as usize, (one.end_line as usize).min(last)),
        depth: one.depth as usize,
        detail: one.of,
    };
    read.symbols.into_iter().map(own).collect()
}

/// Those the caret on `line` is in, the outermost first.
pub fn around(all: &[Symbol], line: usize) -> Vec<&Symbol> {
    let mut path: Vec<&Symbol> = Vec::new();
    for one in all.iter().filter(|one| (one.lines.0..=one.lines.1).contains(&line)) {
        while path.last().is_some_and(|above| above.depth >= one.depth) {
            path.pop();
        }
        path.push(one);
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each as `depth kind name @line:column first-last (detail)`.
    fn told(path: &str, text: &str) -> Vec<String> {
        let one = |s: Symbol| {
            format!("{} {} {} @{}:{} {}-{}{}", s.depth, s.kind, s.name, s.line, s.column, s.lines.0, s.lines.1, if s.detail.is_empty() { String::new() } else { format!(" ({})", s.detail) })
        };
        symbols(path, text).into_iter().map(one).collect()
    }

    #[test]
    fn rust_has_its_methods_in_what_they_are_of() {
        let text = "/// é\npub struct A;\n\nimpl Shape for A {\n    const N: u8 = 1;\n    fn area(&self) {\n        fn inner() {}\n    }\n}\nmod m {\n    pub fn f() {}\n}\nstatic S: u8 = 0;\nmacro_rules! mac { () => {} }\n";
        assert_eq!(
            told("/p/a.rs", text),
            [
                "0 struct A @2:12 2-2",
                "0 type impl Shape for A @4:16 4-9",
                "1 method area @6:8 6-8 (Shape for A)",
                "0 module m @10:5 10-12",
                "1 fn f @11:12 11-11 (m)",
                "0 const S @13:8 13-13",
                "0 fn mac @14:14 14-14"
            ]
        );
    }

    #[test]
    fn odin_is_read_by_the_cores_own_grammar() {
        let text = "package p\n\nMAX :: 10\n\nThing :: struct {\n\ta: int,\n}\n\nKind :: enum { A, B }\n\nrun :: proc(a: int) -> int {\n\tinner :: proc() {}\n\treturn a\n}\n";
        assert_eq!(told("/p/a.odin", text), ["0 const MAX @3:1 3-3", "0 struct Thing @5:1 5-7", "0 enum Kind @9:1 9-9", "0 fn run @11:1 11-14"]);
    }

    #[test]
    fn the_other_languages() {
        for (path, text, want) in [
            (
                "a.ts",
                "export const f = () => 1, n = 2;\nexport class A {\n  go(): void { const x = 1; }\n}\ninterface I {}\ntype T = string;\nenum E { A }\nfunction g() { const deep = 1; }\n",
                &[
                    "0 fn f @1:14 1-1",
                    "0 const n @1:27 1-1",
                    "0 class A @2:14 2-4",
                    "1 method go @3:3 3-3 (A)",
                    "0 interface I @5:11 5-5",
                    "0 type T @6:6 6-6",
                    "0 enum E @7:6 7-7",
                    "0 fn g @8:10 8-8",
                ][..],
            ),
            ("a.jsx", "const A = () => <div />;\n", &["0 fn A @1:7 1-1"]),
            ("a.py", "class A:\n    def go(self):\n        pass\n\n@d\ndef f():\n    pass\n", &["0 class A @1:7 1-3", "1 method go @2:9 2-3 (A)", "0 fn f @6:5 6-7"]),
            (
                "a.go",
                "package p\n\nconst N = 1\n\ntype T struct{}\n\nfunc (t *T) Go() {}\n\nfunc f() {}\n",
                &["0 const N @3:7 3-3", "0 struct T @5:6 5-5", "0 method Go @7:13 7-7 ((t *T))", "0 fn f @9:6 9-9"],
            ),
            (
                "a.h",
                "#define N 1\nstruct S { int a; };\ntypedef int T;\nstatic char *f(int a) { return 0; }\nstruct S s;\n",
                &["0 const N @1:9 1-1", "0 struct S @2:8 2-2", "0 type T @3:13 3-3", "0 fn f @4:14 4-4"],
            ),
            ("a.cpp", "namespace n {\nclass A {\n  void go() {}\n};\n}\n", &["0 module n @1:11 1-5", "1 class A @2:7 2-4 (n)", "2 method go @3:8 3-3 (A)"]),
            ("a.zig", "const S = struct {};\nfn f() void {}\ntest \"it\" {}\n", &["0 struct S @1:7 1-1", "0 fn f @2:4 2-2", "0 fn it @3:6 3-3 (test)"]),
            ("a.sh", "f() {\n  :\n}\n", &["0 fn f @1:1 1-3"]),
            ("a.lua", "function f() end\n", &["0 fn f @1:10 1-1"]),
            ("a.json", "{\"a\": {\"b\": 1}, \"c\": 2}\n", &["0 key a @1:2 1-1", "0 key c @1:17 1-1"]),
            ("a.yaml", "a:\n  b: 1\nc: 2\n", &["0 key a @1:1 1-2", "0 key c @3:1 3-3"]),
            ("a.toml", "top = 1\n[a.b]\nc = 1\n[[d]]\n", &["0 key top @1:1 1-1", "0 key a.b @2:2 2-3", "0 key d @4:3 4-4"]),
            ("Makefile", "all: a\n\techo\n", &["0 fn all @1:1 1-2"]),
            ("a.ini", "[one]\na=1\n[two]\n", &["0 key one @1:1 1-2", "0 key two @3:1 3-3"]),
            // (only the quotes around a key aren't its name's)
            ("a.ini", "[remote \"origin\"]\na=1\n", &["0 key remote \"origin\" @1:1 1-2"]),
            ("a.json", "{\"'\": 1, \"\": 2, \"'a'\": 3}\n", &["0 key ' @1:2 1-1", "0 key 'a' @1:17 1-1"]),
            ("a.md", "# \"One\"\n", &["0 heading \"One\" @1:1 1-1"]),
            ("a.txt", "fn f() {}\n", &[]),
        ] {
            assert_eq!(told(path, text), want, "{path}");
        }
    }

    #[test]
    fn markdown_has_its_headings_with_what_is_under_them() {
        let text = "---\ntitle: # no\n---\n# One #\ntext\n```sh\n# no\n```\n## Two\nThree\n---\n- a\n---\n# Four\n";
        assert_eq!(told("a.md", text), ["0 heading One @4:1 4-13", "1 heading Two @9:1 9-9", "1 heading Three @10:1 10-13", "0 heading Four @14:1 14-14"]);
    }

    #[test]
    fn a_line_is_in_the_innermost() {
        let all = symbols("a.py", "class A:\n    def go(self):\n        pass\n\nx = 1\n");
        let names = |line| around(&all, line).iter().map(|one| one.name.as_str()).collect::<Vec<_>>();
        assert_eq!([names(1), names(3), names(5)], [vec!["A"], vec!["A", "go"], vec![]]);
    }

    #[test]
    fn what_is_broken_or_huge_is_no_trouble() {
        for text in ["fn f( {", "impl", "\u{0}", "", "fn é"] {
            symbols("a.rs", text);
        }
        let long = |bytes: usize| format!("fn f() {{}}{}", " ".repeat(bytes - 9));
        assert_eq!((symbols("a.rs", &long(BYTES_MAX)).len(), symbols("a.rs", &long(BYTES_MAX + 1)).len()), (1, 0));
        assert_eq!(within(Duration::ZERO, "a.rs", "fn f() {}"), [], "its time is up");
        let deep = format!("{}fn f() {{}}{}", "mod a {".repeat(200), "}".repeat(200));
        assert!(symbols("a.rs", &deep).len() < 32);
        assert_eq!(symbols("a.rs", &"fn f() {}\n".repeat(3000)).len(), SYMBOLS_MAX);
    }
}
