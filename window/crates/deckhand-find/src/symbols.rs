//! What a file has in it: its functions, types, headings or keys, in their order. The rules are those
//! of the core's `src/syntax/symbols.odin`, which reads the files browsers show.

use std::{
    ops::ControlFlow,
    time::{Duration, Instant},
};

use serde::Serialize;
use tree_sitter::{Language, Node, ParseOptions, ParseState, Parser};
use tree_sitter_language::LanguageFn;

const SYMBOLS_MAX: usize = 2000;
const DEPTH_MAX: usize = 32;
/// A longer text, or one that takes longer to read, is a table or a bundle: it has none.
const BYTES_MAX: usize = 4 << 20;
const TIME_MAX: Duration = Duration::from_secs(1);
/// Of a name, in characters.
const NAME_MAX: usize = 160;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Fn,
    Method,
    Struct,
    Type,
    Class,
    Interface,
    Enum,
    Const,
    Module,
    Heading,
    Key,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct Symbol {
    pub name: String,
    pub kind: Kind,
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

unsafe extern "C" {
    fn tree_sitter_odin() -> *const ();
}
const ODIN: LanguageFn = unsafe { LanguageFn::from_raw(tree_sitter_odin) };

#[derive(Clone, Copy, PartialEq)]
enum Lang {
    Odin,
    Go,
    Rust,
    Python,
    Script,
    C,
    Zig,
    Shell,
    Lua,
    Json,
    Yaml,
    Toml,
    Make,
}

/// The symbols of the file at `path`, which has this `text`. None for a kind of file it cannot read.
pub fn symbols(path: &str, text: &str) -> Vec<Symbol> {
    let file = path.rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
    let (lang, grammar) = match file.rsplit_once('.').map_or(file.as_str(), |(_, extension)| extension) {
        "md" | "markdown" | "mdx" => return headings(text),
        "ini" | "editorconfig" | "gitconfig" => return sections(text),
        "odin" => (Lang::Odin, ODIN),
        "go" => (Lang::Go, tree_sitter_go::LANGUAGE),
        "rs" => (Lang::Rust, tree_sitter_rust::LANGUAGE),
        "py" | "pyi" | "pyw" => (Lang::Python, tree_sitter_python::LANGUAGE),
        "js" | "mjs" | "cjs" | "jsx" => (Lang::Script, tree_sitter_javascript::LANGUAGE),
        "ts" | "mts" | "cts" => (Lang::Script, tree_sitter_typescript::LANGUAGE_TYPESCRIPT),
        "tsx" => (Lang::Script, tree_sitter_typescript::LANGUAGE_TSX),
        "c" | "h" => (Lang::C, tree_sitter_c::LANGUAGE),
        "cpp" | "cc" | "cxx" | "c++" | "hpp" | "hh" | "hxx" | "h++" | "ipp" | "inl" => (Lang::C, tree_sitter_cpp::LANGUAGE),
        "zig" => (Lang::Zig, tree_sitter_zig::LANGUAGE),
        "sh" | "bash" | "zsh" | "bashrc" | "zshrc" | "profile" | "zprofile" | "envrc" => (Lang::Shell, tree_sitter_bash::LANGUAGE),
        "lua" => (Lang::Lua, tree_sitter_lua::LANGUAGE),
        "json" | "jsonc" | "json5" => (Lang::Json, tree_sitter_json::LANGUAGE),
        "yml" | "yaml" => (Lang::Yaml, tree_sitter_yaml::LANGUAGE),
        "toml" => (Lang::Toml, tree_sitter_toml_ng::LANGUAGE),
        "makefile" | "gnumakefile" | "mk" | "mak" => (Lang::Make, tree_sitter_make::LANGUAGE),
        _ => return Vec::new(),
    };
    let mut parser = Parser::new();
    if text.len() > BYTES_MAX || parser.set_language(&Language::new(grammar)).is_err() {
        return Vec::new();
    }
    let started = Instant::now();
    let mut in_time = |_: &ParseState| if started.elapsed() > TIME_MAX { ControlFlow::Break(()) } else { ControlFlow::Continue(()) };
    let bytes = text.as_bytes();
    let Some(tree) = parser.parse_with_options(&mut |at, _| &bytes[at.min(bytes.len())..], None, Some(ParseOptions::new().progress_callback(&mut in_time))) else { return Vec::new() };
    let mut walk = Walk { lang, text, out: Vec::new() };
    walk.inside(tree.root_node(), 0, &Parent::default());
    walk.out
}

/// What a node is in.
#[derive(Default)]
struct Parent {
    name: String,
    depth: usize,
}

/// What a node is to its file.
enum Is<'t> {
    /// Nothing, and what is in it may be something.
    Around,
    /// Nothing, with all that is in it.
    Nothing,
    A(Kind, Node<'t>),
    /// It is in this, not in what is around it.
    Of(Kind, Node<'t>, String),
    /// Others are in it.
    Holder(Kind, Node<'t>, Node<'t>),
    /// ...under a name of our own.
    Named(Kind, String, Node<'t>, Node<'t>),
}

struct Walk<'a> {
    lang: Lang,
    text: &'a str,
    out: Vec<Symbol>,
}

fn child<'t>(node: Node<'t>, kinds: &[&str]) -> Option<Node<'t>> {
    node.named_children(&mut node.walk()).find(|one| kinds.contains(&one.kind()))
}

/// What a C declarator declares, out of its pointers and parameters.
fn declared(node: Node, depth: usize) -> Option<Node> {
    const NAMES: &[&str] = &["identifier", "field_identifier", "type_identifier", "qualified_identifier", "destructor_name", "operator_name"];
    if depth > 12 || NAMES.contains(&node.kind()) {
        return (depth <= 12).then_some(node);
    }
    match node.child_by_field_name("declarator").or_else(|| node.child_by_field_name("name")) {
        Some(inner) => declared(inner, depth + 1),
        None => child(node, &NAMES[..4]),
    }
}

impl<'a> Walk<'a> {
    fn text(&self, node: Node) -> &'a str {
        let text = self.text.get(node.byte_range()).unwrap_or_default().lines().next().unwrap_or_default().trim();
        text.char_indices().nth(NAME_MAX).map_or(text, |(at, _)| &text[..at])
    }

    fn inside(&mut self, node: Node<'a>, depth: usize, parent: &Parent) {
        if depth >= DEPTH_MAX {
            return;
        }
        for one in node.named_children(&mut node.walk()) {
            if self.out.len() >= SYMBOLS_MAX {
                return;
            }
            self.one(one, depth + 1, parent);
        }
    }

    fn add(&mut self, node: Node, kind: Kind, named: Node, name: String, detail: String, depth: usize) {
        let quoted = name.trim_matches(['"', '\'']);
        if quoted.is_empty() {
            return;
        }
        let (start, end, at) = (node.start_position(), node.end_position(), named.start_position());
        // (what ends at the start of a line ends on the one before)
        let last = if end.column == 0 && end.row > start.row { end.row } else { end.row + 1 };
        let before = self.text.get(named.start_byte() - at.column..named.start_byte()).unwrap_or_default();
        self.out.push(Symbol { name: quoted.into(), kind, line: at.row + 1, column: before.chars().count() + 1, lines: (start.row + 1, last), depth, detail });
    }

    fn one(&mut self, node: Node<'a>, depth: usize, parent: &Parent) {
        let is = match self.lang {
            Lang::Odin => self.odin(node, depth),
            Lang::Go => self.go(node, depth),
            Lang::Rust => self.rust(node, depth, parent),
            Lang::Python => self.python(node, parent),
            Lang::Script => self.script(node, depth),
            Lang::C => self.c(node, depth, parent),
            Lang::Zig => self.zig(node, depth),
            Lang::Shell | Lang::Lua => match (node.kind(), node.child_by_field_name("name")) {
                ("function_definition" | "function_declaration", Some(name)) => Is::A(Kind::Fn, name),
                _ => Is::Around,
            },
            // the keys at the top, by where the grammars have them
            Lang::Json => match node.kind() {
                "pair" => node.child_by_field_name("key").map_or(Is::Nothing, |key| Is::A(Kind::Key, key)),
                _ if depth < 2 => Is::Around,
                _ => Is::Nothing,
            },
            Lang::Yaml => match node.kind() {
                "block_mapping_pair" => node.child_by_field_name("key").map_or(Is::Nothing, |key| Is::A(Kind::Key, key)),
                _ if depth < 6 => Is::Around,
                _ => Is::Nothing,
            },
            Lang::Toml => match (node.kind(), child(node, &["bare_key", "dotted_key", "quoted_key"])) {
                ("table" | "table_array_element", Some(key)) => Is::A(Kind::Key, key),
                ("pair", Some(key)) if depth <= 1 => Is::A(Kind::Key, key),
                _ => Is::Nothing,
            },
            Lang::Make => match (node.kind(), child(node, &["targets"])) {
                ("rule", Some(targets)) => Is::A(Kind::Fn, targets),
                ("rule", None) => Is::Nothing,
                _ => Is::Around,
            },
        };
        let (kind, name, named, detail, body) = match is {
            Is::Around => return self.inside(node, depth, parent),
            Is::Nothing => return,
            Is::A(kind, name) => (kind, self.text(name).to_owned(), name, parent.name.clone(), None),
            Is::Of(kind, name, of) => (kind, self.text(name).to_owned(), name, of, None),
            Is::Holder(kind, name, body) => (kind, self.text(name).to_owned(), name, parent.name.clone(), Some(body)),
            Is::Named(kind, own, name, body) => (kind, own, name, parent.name.clone(), Some(body)),
        };
        self.add(node, kind, named, name.clone(), detail, parent.depth);
        if let Some(body) = body {
            // (`impl Shape for Square`: its methods are in `Shape for Square`)
            let name = name.strip_prefix("impl ").map(str::to_owned).unwrap_or(name);
            self.inside(body, depth + 1, &Parent { name, depth: parent.depth + 1 });
        }
    }

    fn odin(&self, node: Node<'a>, depth: usize) -> Is<'a> {
        let kind = match node.kind() {
            // (what is declared in a procedure is its own)
            "procedure_declaration" | "overloaded_procedure_declaration" => Kind::Fn,
            "struct_declaration" => Kind::Struct,
            "enum_declaration" => Kind::Enum,
            "union_declaration" | "bit_field_declaration" | "const_type_declaration" => Kind::Type,
            "const_declaration" if depth <= 2 => node
                .named_children(&mut node.walk())
                .filter_map(|value| match value.kind() {
                    "procedure" => Some(Kind::Fn),
                    "struct_type" => Some(Kind::Struct),
                    "enum_type" => Some(Kind::Enum),
                    "union_type" | "distinct_type" | "bit_set_type" | "bit_field_type" => Some(Kind::Type),
                    _ => None,
                })
                .last()
                .unwrap_or(Kind::Const),
            "const_declaration" => return Is::Nothing,
            _ => return Is::Around,
        };
        child(node, &["identifier"]).map_or(Is::Nothing, |name| Is::A(kind, name))
    }

    fn go(&self, node: Node<'a>, depth: usize) -> Is<'a> {
        let Some(name) = node.child_by_field_name("name") else { return Is::Around };
        match node.kind() {
            "function_declaration" => Is::A(Kind::Fn, name),
            "method_declaration" => Is::Of(Kind::Method, name, node.child_by_field_name("receiver").map(|of| self.text(of).to_owned()).unwrap_or_default()),
            "type_spec" | "type_alias" => Is::A(
                match node.child_by_field_name("type").map(|of| of.kind()) {
                    Some("struct_type") => Kind::Struct,
                    Some("interface_type") => Kind::Interface,
                    _ => Kind::Type,
                },
                name,
            ),
            "const_spec" if depth <= 3 => Is::A(Kind::Const, name),
            "const_spec" => Is::Nothing,
            _ => Is::Around,
        }
    }

    fn rust(&self, node: Node<'a>, depth: usize, parent: &Parent) -> Is<'a> {
        let body = node.child_by_field_name("body");
        if node.kind() == "impl_item" {
            let Some(of) = node.child_by_field_name("type") else { return Is::Around };
            let what = node.child_by_field_name("trait").map(|of| format!("{} for ", self.text(of))).unwrap_or_default();
            return Is::Named(Kind::Type, format!("impl {what}{}", self.text(of)), of, body.unwrap_or(of));
        }
        let Some(name) = node.child_by_field_name("name") else { return Is::Around };
        let holder = |kind| body.map_or(Is::A(kind, name), |body| Is::Holder(kind, name, body));
        match node.kind() {
            // (a module's are functions, though they are in something)
            "function_item" | "function_signature_item" if parent.name.is_empty() || node.parent().and_then(|list| list.parent()).is_some_and(|of| of.kind() == "mod_item") => Is::A(Kind::Fn, name),
            "function_item" | "function_signature_item" => Is::A(Kind::Method, name),
            "struct_item" | "union_item" => Is::A(Kind::Struct, name),
            "enum_item" => Is::A(Kind::Enum, name),
            "trait_item" => holder(Kind::Interface),
            "mod_item" => holder(Kind::Module),
            "type_item" => Is::A(Kind::Type, name),
            "const_item" | "static_item" if depth <= 2 => Is::A(Kind::Const, name),
            "const_item" | "static_item" => Is::Nothing,
            "macro_definition" => Is::A(Kind::Fn, name),
            _ => Is::Around,
        }
    }

    fn python(&self, node: Node<'a>, parent: &Parent) -> Is<'a> {
        match (node.kind(), node.child_by_field_name("name"), node.child_by_field_name("body")) {
            ("class_definition", Some(name), Some(body)) => Is::Holder(Kind::Class, name, body),
            ("function_definition", Some(name), _) => Is::A(if parent.name.is_empty() { Kind::Fn } else { Kind::Method }, name),
            ("type_alias_statement", ..) => child(node, &["type", "identifier"]).map_or(Is::Nothing, |name| Is::A(Kind::Type, name)),
            _ => Is::Around,
        }
    }

    fn script(&self, node: Node<'a>, depth: usize) -> Is<'a> {
        let Some(name) = node.child_by_field_name("name") else { return Is::Around };
        let body = node.child_by_field_name("body");
        let holder = |kind, body: Option<Node<'a>>| body.map_or(Is::A(kind, name), |body| Is::Holder(kind, name, body));
        match node.kind() {
            "function_declaration" | "generator_function_declaration" | "function_signature" => Is::A(Kind::Fn, name),
            "class_declaration" | "abstract_class_declaration" => holder(Kind::Class, body),
            "method_definition" | "method_signature" | "abstract_method_signature" => Is::A(Kind::Method, name),
            "interface_declaration" => Is::A(Kind::Interface, name),
            "type_alias_declaration" => Is::A(Kind::Type, name),
            "enum_declaration" => Is::A(Kind::Enum, name),
            "internal_module" | "module" => holder(Kind::Module, body),
            // the file's own: `export const x = …` is four deep
            "variable_declarator" if depth <= 4 && name.kind() == "identifier" => match node.child_by_field_name("value") {
                Some(value) if value.kind() == "class" => holder(Kind::Class, value.child_by_field_name("body")),
                Some(value) if ["arrow_function", "function_expression", "generator_function"].contains(&value.kind()) => Is::A(Kind::Fn, name),
                _ => Is::A(Kind::Const, name),
            },
            "variable_declarator" => Is::Nothing,
            _ => Is::Around,
        }
    }

    fn c(&self, node: Node<'a>, depth: usize, parent: &Parent) -> Is<'a> {
        let (name, body) = (node.child_by_field_name("name"), node.child_by_field_name("body"));
        match (node.kind(), name, body) {
            ("function_definition", ..) => {
                node.child_by_field_name("declarator").and_then(|of| declared(of, 0)).map_or(Is::Nothing, |name| Is::A(if parent.name.is_empty() { Kind::Fn } else { Kind::Method }, name))
            }
            ("struct_specifier", Some(name), Some(body)) => Is::Holder(Kind::Struct, name, body),
            ("class_specifier", Some(name), Some(body)) => Is::Holder(Kind::Class, name, body),
            ("union_specifier", Some(name), Some(_)) => Is::A(Kind::Type, name),
            ("enum_specifier", Some(name), Some(_)) => Is::A(Kind::Enum, name),
            // (only named, not made, here)
            ("struct_specifier" | "class_specifier" | "union_specifier" | "enum_specifier", ..) => Is::Nothing,
            ("type_definition", ..) => node.child_by_field_name("declarator").and_then(|of| declared(of, 0)).map_or(Is::Nothing, |name| Is::A(Kind::Type, name)),
            ("namespace_definition", Some(name), Some(body)) => Is::Holder(Kind::Module, name, body),
            ("preproc_def", Some(name), _) if depth <= 2 => Is::A(Kind::Const, name),
            ("preproc_function_def", Some(name), _) if depth <= 2 => Is::A(Kind::Fn, name),
            _ => Is::Around,
        }
    }

    fn zig(&self, node: Node<'a>, depth: usize) -> Is<'a> {
        let kind = match node.kind() {
            "function_declaration" => Kind::Fn,
            "test_declaration" => return child(node, &["string", "identifier"]).map_or(Is::Nothing, |name| Is::Of(Kind::Fn, name, "test".into())),
            "variable_declaration" if depth <= 2 => node
                .named_children(&mut node.walk())
                .find_map(|value| match value.kind() {
                    "struct_declaration" => Some(Kind::Struct),
                    "enum_declaration" => Some(Kind::Enum),
                    "union_declaration" => Some(Kind::Type),
                    _ => None,
                })
                .unwrap_or(Kind::Const),
            "variable_declaration" => return Is::Nothing,
            _ => return Is::Around,
        };
        node.child_by_field_name("name").or_else(|| child(node, &["identifier"])).map_or(Is::Nothing, |name| Is::A(kind, name))
    }
}

/// Of an INI file: its `[sections]`.
fn sections(text: &str) -> Vec<Symbol> {
    let named = text.lines().enumerate().filter_map(|(i, line)| Some((i, line.trim().strip_prefix('[')?.split_once(']')?.0.trim())));
    let mut all: Vec<Symbol> = named
        .filter(|(_, name)| !name.is_empty())
        .take(SYMBOLS_MAX)
        .map(|(i, name)| Symbol { name: name.into(), kind: Kind::Key, line: i + 1, column: 1, lines: (i + 1, i + 1), depth: 0, detail: String::new() })
        .collect();
    end_at_the_next(&mut all, text);
    all
}

/// Each goes on until the next one that is no deeper.
fn end_at_the_next(all: &mut [Symbol], text: &str) {
    let (mut open, last): (Vec<usize>, usize) = (Vec::new(), text.lines().count().max(1));
    for i in 0..all.len() {
        while let Some(&before) = open.last().filter(|&&before| all[before].depth >= all[i].depth) {
            all[before].lines.1 = all[i].lines.0.saturating_sub(1).max(all[before].lines.0);
            open.pop();
        }
        open.push(i);
    }
    for i in open {
        all[i].lines.1 = last.max(all[i].lines.0);
    }
}

/// Of a Markdown file, but for what looks like one in its front matter or its code.
fn headings(text: &str) -> Vec<Symbol> {
    let mut out: Vec<Symbol> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut front = false;
    // the line before, when an underline makes it a heading
    let mut above: Option<(usize, &str)> = None;
    for (i, line) in text.lines().enumerate() {
        if out.len() >= SYMBOLS_MAX {
            break;
        }
        let (before, words) = (above.take(), line.trim());
        if i == 0 && words == "---" {
            front = true;
            continue;
        }
        if front {
            front = !matches!(words, "---" | "...");
            continue;
        }
        let rest = line.trim_start_matches(' ');
        let first = rest.chars().next().unwrap_or(' ');
        let run = rest.chars().take_while(|c| *c == first).count();
        if line.len() - rest.len() > 3 {
            continue; // code, or the paragraph's
        }
        if matches!(first, '`' | '~') && run >= 3 {
            match fence {
                None if first == '~' || !rest[run..].contains('`') => fence = Some((first, run)),
                Some((of, long)) if of == first && run >= long && rest[run..].trim().is_empty() => fence = None,
                _ => {}
            }
            continue;
        }
        if fence.is_some() {
            continue;
        }
        let mut heading = |line: usize, level: usize, name: &str| {
            if !name.is_empty() {
                out.push(Symbol { name: name.chars().take(NAME_MAX).collect(), kind: Kind::Heading, line, column: 1, lines: (line, line), depth: level - 1, detail: String::new() });
            }
        };
        if first == '#' && run <= 6 && (rest.len() == run || rest[run..].starts_with([' ', '\t'])) {
            let name = rest[run..].trim();
            let open = name.trim_end_matches('#');
            heading(i + 1, run, if open.is_empty() || open.ends_with([' ', '\t']) { open.trim_end() } else { name });
        } else if let (Some((line, name)), '=' | '-') = (before, first)
            && rest[run..].trim().is_empty()
        {
            heading(line, if first == '=' { 1 } else { 2 }, name);
        } else if !words.is_empty() && ![">", "- ", "* ", "|"].iter().any(|mark| words.starts_with(mark)) {
            above = Some((i + 1, words));
        }
    }
    end_at_the_next(&mut out, text);
    out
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
            format!("{} {:?} {} @{}:{} {}-{}{}", s.depth, s.kind, s.name, s.line, s.column, s.lines.0, s.lines.1, if s.detail.is_empty() { String::new() } else { format!(" ({})", s.detail) })
        };
        symbols(path, text).into_iter().map(one).collect()
    }

    #[test]
    fn rust_has_its_methods_in_what_they_are_of() {
        let text = "/// é\npub struct A;\n\nimpl Shape for A {\n    const N: u8 = 1;\n    fn area(&self) {\n        fn inner() {}\n    }\n}\nmod m {\n    pub fn f() {}\n}\nstatic S: u8 = 0;\nmacro_rules! mac { () => {} }\n";
        assert_eq!(
            told("/p/a.rs", text),
            [
                "0 Struct A @2:12 2-2",
                "0 Type impl Shape for A @4:16 4-9",
                "1 Method area @6:8 6-8 (Shape for A)",
                "0 Module m @10:5 10-12",
                "1 Fn f @11:12 11-11 (m)",
                "0 Const S @13:8 13-13",
                "0 Fn mac @14:14 14-14"
            ]
        );
    }

    #[test]
    fn odin_is_read_by_the_cores_own_grammar() {
        let text = "package p\n\nMAX :: 10\n\nThing :: struct {\n\ta: int,\n}\n\nKind :: enum { A, B }\n\nrun :: proc(a: int) -> int {\n\tinner :: proc() {}\n\treturn a\n}\n";
        assert_eq!(told("/p/a.odin", text), ["0 Const MAX @3:1 3-3", "0 Struct Thing @5:1 5-7", "0 Enum Kind @9:1 9-9", "0 Fn run @11:1 11-14"]);
    }

    #[test]
    fn the_other_languages() {
        for (path, text, want) in [
            (
                "a.ts",
                "export const f = () => 1, n = 2;\nexport class A {\n  go(): void { const x = 1; }\n}\ninterface I {}\ntype T = string;\nenum E { A }\nfunction g() { const deep = 1; }\n",
                &[
                    "0 Fn f @1:14 1-1",
                    "0 Const n @1:27 1-1",
                    "0 Class A @2:14 2-4",
                    "1 Method go @3:3 3-3 (A)",
                    "0 Interface I @5:11 5-5",
                    "0 Type T @6:6 6-6",
                    "0 Enum E @7:6 7-7",
                    "0 Fn g @8:10 8-8",
                ][..],
            ),
            ("a.jsx", "const A = () => <div />;\n", &["0 Fn A @1:7 1-1"]),
            ("a.py", "class A:\n    def go(self):\n        pass\n\n@d\ndef f():\n    pass\n", &["0 Class A @1:7 1-3", "1 Method go @2:9 2-3 (A)", "0 Fn f @6:5 6-7"]),
            (
                "a.go",
                "package p\n\nconst N = 1\n\ntype T struct{}\n\nfunc (t *T) Go() {}\n\nfunc f() {}\n",
                &["0 Const N @3:7 3-3", "0 Struct T @5:6 5-5", "0 Method Go @7:13 7-7 ((t *T))", "0 Fn f @9:6 9-9"],
            ),
            (
                "a.h",
                "#define N 1\nstruct S { int a; };\ntypedef int T;\nstatic char *f(int a) { return 0; }\nstruct S s;\n",
                &["0 Const N @1:9 1-1", "0 Struct S @2:8 2-2", "0 Type T @3:13 3-3", "0 Fn f @4:14 4-4"],
            ),
            ("a.cpp", "namespace n {\nclass A {\n  void go() {}\n};\n}\n", &["0 Module n @1:11 1-5", "1 Class A @2:7 2-4 (n)", "2 Method go @3:8 3-3 (A)"]),
            ("a.zig", "const S = struct {};\nfn f() void {}\ntest \"it\" {}\n", &["0 Struct S @1:7 1-1", "0 Fn f @2:4 2-2", "0 Fn it @3:6 3-3 (test)"]),
            ("a.sh", "f() {\n  :\n}\n", &["0 Fn f @1:1 1-3"]),
            ("a.lua", "function f() end\n", &["0 Fn f @1:10 1-1"]),
            ("a.json", "{\"a\": {\"b\": 1}, \"c\": 2}\n", &["0 Key a @1:2 1-1", "0 Key c @1:17 1-1"]),
            ("a.yaml", "a:\n  b: 1\nc: 2\n", &["0 Key a @1:1 1-2", "0 Key c @3:1 3-3"]),
            ("a.toml", "top = 1\n[a.b]\nc = 1\n[[d]]\n", &["0 Key top @1:1 1-1", "0 Key a.b @2:2 2-3", "0 Key d @4:3 4-4"]),
            ("Makefile", "all: a\n\techo\n", &["0 Fn all @1:1 1-2"]),
            ("a.ini", "[one]\na=1\n[two]\n", &["0 Key one @1:1 1-2", "0 Key two @3:1 3-3"]),
            ("a.txt", "fn f() {}\n", &[]),
        ] {
            assert_eq!(told(path, text), want, "{path}");
        }
    }

    #[test]
    fn markdown_has_its_headings_with_what_is_under_them() {
        let text = "---\ntitle: # no\n---\n# One #\ntext\n```sh\n# no\n```\n## Two\nThree\n---\n- a\n---\n# Four\n";
        assert_eq!(told("a.md", text), ["0 Heading One @4:1 4-13", "1 Heading Two @9:1 9-9", "1 Heading Three @10:1 10-13", "0 Heading Four @14:1 14-14"]);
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
        assert_eq!(symbols("a.rs", &" ".repeat(BYTES_MAX + 1)), []);
        let deep = format!("{}fn f() {{}}{}", "mod a {".repeat(200), "}".repeat(200));
        assert!(symbols("a.rs", &deep).len() < DEPTH_MAX);
        assert_eq!(symbols("a.rs", &"fn f() {}\n".repeat(3000)).len(), SYMBOLS_MAX);
    }
}
