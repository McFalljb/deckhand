//! The outline: what a text declares, read from its syntax tree.

use tree_sitter::{Node, Tree};

use crate::languages::Language;
use crate::watch::Watch;
use crate::{Refused, Symbol, SymbolKind};

/// Nothing that belongs in an outline is this deep, and the walk is recursive.
const MAX_DEPTH: u32 = 32;

/// The symbols found so far, and whether there were more than the caller wants.
pub(crate) struct Outline {
    symbols: Vec<Symbol>,
    max: usize,
    more: bool,
}

impl Outline {
    pub(crate) fn new(max: usize) -> Self {
        Self { symbols: Vec::new(), max, more: false }
    }

    /// Its name is cut to one short line. A symbol without a name isn't one.
    pub(crate) fn add(&mut self, symbol: Symbol) {
        let name = short(&symbol.name);
        if name.is_empty() {
            return;
        }
        if self.symbols.len() == self.max {
            self.more = true;
            return;
        }
        self.symbols.push(Symbol { name: name.to_owned(), end_line: symbol.end_line.max(symbol.line), ..symbol });
    }

    pub(crate) fn full(&self) -> bool {
        self.more
    }

    pub(crate) fn done(self) -> (Vec<Symbol>, bool) {
        (self.symbols, self.more)
    }
}

/// Its first line, and at most [`Symbol::NAME_BYTES`] of that.
fn short(name: &str) -> &str {
    let name = name.split(['\r', '\n']).next().unwrap_or(name).trim();
    name[..name.floor_char_boundary(Symbol::NAME_BYTES)].trim_end()
}

/// The lines a node is on, from 1. One that ends with its last line's end isn't on the next line.
pub(crate) fn lines(node: Node) -> (u32, u32) {
    let (start, end) = (node.start_position(), node.end_position());
    let last = if end.column == 0 && end.row > start.row { end.row } else { end.row + 1 };
    (start.row as u32 + 1, last as u32)
}

pub(crate) fn symbols(language: Language, tree: &Tree, text: &str, max: usize, watch: &Watch) -> Result<(Vec<Symbol>, bool), Refused> {
    let mut walk = Walk { look: look_for(language), text, watch, outline: Outline::new(max) };
    walk.node(tree.root_node(), Place { depth: 0, nested: 0, of: "", in_module: false })?;
    Ok(walk.outline.done())
}

/// Where the walk is.
#[derive(Clone, Copy)]
struct Place<'a> {
    /// Nodes above this one.
    depth: u32,
    /// Symbols above this one.
    nested: u32,
    /// The class, module or the like that it is in: a function there is a method.
    of: &'a str,
    in_module: bool,
}

/// A symbol's name, and the node that says it.
struct Name<'t> {
    text: String,
    node: Node<'t>,
    /// What it is of, if that isn't what it is in.
    of: Option<String>,
}

/// What a node is for the outline.
enum Look<'t> {
    /// Nothing: look at its children.
    Into,
    /// Nothing, and neither is what it holds.
    Past,
    /// A symbol.
    Is(Name<'t>, SymbolKind),
    /// The same, with more symbols in the children of the node, if there is one.
    Holds(Name<'t>, SymbolKind, Option<Node<'t>>),
}
use Look::{Holds, Into, Is, Past};

type LookFn = for<'t> fn(Node<'t>, &str, Place) -> Look<'t>;

struct Walk<'a> {
    look: LookFn,
    text: &'a str,
    watch: &'a Watch<'a>,
    outline: Outline,
}

impl Walk<'_> {
    fn node(&mut self, node: Node, place: Place) -> Result<(), Refused> {
        self.watch.work(64)?; // about what a visit costs, next to a loop over bytes
        match (self.look)(node, self.text, place) {
            Into => self.children(node, place),
            Past => Ok(()),
            Is(name, kind) => self.add(node, name, kind, place),
            Holds(name, kind, body) => {
                let of = short(name.text.strip_prefix("impl ").unwrap_or(&name.text)).to_owned();
                self.add(node, name, kind, place)?;
                match body {
                    Some(body) => self.children(body, Place { depth: place.depth + 1, nested: place.nested + 1, of: &of, in_module: kind == SymbolKind::Module }),
                    None => Ok(()),
                }
            }
        }
    }

    fn add(&mut self, node: Node, name: Name, kind: SymbolKind, place: Place) -> Result<(), Refused> {
        let ((line, end_line), at) = (lines(node), name.node.start_position());
        let before = &self.text[name.node.start_byte() - at.column..name.node.start_byte()];
        self.watch.work(before.len())?; // a text may be one long line
        let at = (at.row as u32 + 1, before.chars().count() as u32 + 1);
        self.outline.add(Symbol { name: name.text, kind, line, end_line, depth: place.nested, at, of: short(name.of.as_deref().unwrap_or(place.of)).to_owned() });
        Ok(())
    }

    fn children(&mut self, node: Node, place: Place) -> Result<(), Refused> {
        if place.depth >= MAX_DEPTH {
            return Ok(());
        }
        for child in node.named_children(&mut node.walk()) {
            if self.outline.full() {
                break;
            }
            self.node(child, Place { depth: place.depth + 1, ..place })?;
        }
        Ok(())
    }
}

fn look_for(language: Language) -> LookFn {
    match language.name() {
        "odin" => odin,
        "go" => go,
        "rust" => rust,
        "python" => python,
        "javascript" | "typescript" | "tsx" => javascript,
        "c" | "cpp" | "objc" => c,
        "zig" => zig,
        "shell" | "lua" => functions,
        "json" => json,
        "yaml" => yaml,
        "toml" => toml,
        "ini" => ini,
        "make" => make,
        "dockerfile" => dockerfile,
        "html" | "css" => |_, _, _| Past,
        name => unreachable!("{name} has no outline: tested"),
    }
}

// ---- what a node says

fn words<'t>(node: Node<'t>, text: &str) -> Name<'t> {
    Name { text: text[node.byte_range()].to_owned(), node, of: None }
}

/// A key without its quotes.
fn key<'t>(node: Node<'t>, text: &str) -> Name<'t> {
    let key = text[node.byte_range()].trim();
    let bare = ['"', '\''].iter().find_map(|quote| key.strip_prefix(*quote)?.strip_suffix(*quote));
    Name { text: bare.unwrap_or(key).to_owned(), node, of: None }
}

pub(crate) fn first<'t>(node: Node<'t>, kinds: &[&str]) -> Option<Node<'t>> {
    node.named_children(&mut node.walk()).find(|child| kinds.contains(&child.kind()))
}

/// A symbol named by the field `name`.
fn named<'t>(node: Node<'t>, text: &str, kind: SymbolKind) -> Look<'t> {
    node.child_by_field_name("name").map_or(Past, |name| Is(words(name, text), kind))
}

/// The same, with the symbols in the field `body`.
fn named_with_body<'t>(node: Node<'t>, text: &str, kind: SymbolKind) -> Look<'t> {
    node.child_by_field_name("name").map_or(Past, |name| Holds(words(name, text), kind, node.child_by_field_name("body")))
}

/// A symbol named by the first child of one of these kinds.
fn by_child<'t>(node: Node<'t>, text: &str, kinds: &[&str], kind: SymbolKind) -> Look<'t> {
    first(node, kinds).map_or(Past, |name| Is(words(name, text), kind))
}

fn function_or_method(place: Place) -> SymbolKind {
    if place.of.is_empty() { SymbolKind::Function } else { SymbolKind::Method }
}

/// A constant is what its value is: the last child that says so.
fn kind_of_value(node: Node, kind_of: fn(&str) -> Option<SymbolKind>) -> SymbolKind {
    node.named_children(&mut node.walk()).filter_map(|child| kind_of(child.kind())).last().unwrap_or(SymbolKind::Constant)
}

// ---- the languages

fn odin<'t>(node: Node<'t>, text: &str, place: Place) -> Look<'t> {
    let kind = match node.kind() {
        "procedure_declaration" | "overloaded_procedure_declaration" => SymbolKind::Function,
        "struct_declaration" => SymbolKind::Struct,
        "enum_declaration" => SymbolKind::Enum,
        "union_declaration" | "bit_field_declaration" | "const_type_declaration" => SymbolKind::Type,
        "const_declaration" if place.depth <= 2 => kind_of_value(node, |value| match value {
            "procedure" => Some(SymbolKind::Function),
            "struct_type" => Some(SymbolKind::Struct),
            "enum_type" => Some(SymbolKind::Enum),
            "union_type" | "distinct_type" | "bit_set_type" | "bit_field_type" => Some(SymbolKind::Type),
            _ => None,
        }),
        "const_declaration" => return Past,
        _ => return Into,
    };
    by_child(node, text, &["identifier"], kind)
}

fn go<'t>(node: Node<'t>, text: &str, place: Place) -> Look<'t> {
    match node.kind() {
        "function_declaration" => named(node, text, SymbolKind::Function),
        "method_declaration" => node.child_by_field_name("name").map_or(Past, |name| {
            let receiver = node.child_by_field_name("receiver").map(|of| text[of.byte_range()].to_owned());
            Is(Name { of: receiver, ..words(name, text) }, SymbolKind::Method)
        }),
        "type_spec" | "type_alias" => {
            let kind = match node.child_by_field_name("type").map(|value| value.kind()) {
                Some("struct_type") => SymbolKind::Struct,
                Some("interface_type") => SymbolKind::Interface,
                _ => SymbolKind::Type,
            };
            named(node, text, kind)
        }
        "const_spec" if place.depth <= 3 => named(node, text, SymbolKind::Constant),
        "const_spec" => Past,
        _ => Into,
    }
}

fn rust<'t>(node: Node<'t>, text: &str, place: Place) -> Look<'t> {
    match node.kind() {
        "function_item" | "function_signature_item" => named(node, text, if place.in_module { SymbolKind::Function } else { function_or_method(place) }),
        "struct_item" | "union_item" => named(node, text, SymbolKind::Struct),
        "enum_item" => named(node, text, SymbolKind::Enum),
        "trait_item" => named_with_body(node, text, SymbolKind::Interface),
        "impl_item" => {
            let of = |field| node.child_by_field_name(field).map(|part| &text[part.byte_range()]);
            let label = match (of("trait"), of("type").unwrap_or_default()) {
                (Some(interface), of) => format!("impl {interface} for {of}"),
                (None, of) => format!("impl {of}"),
            };
            Holds(Name { text: label, node: node.child_by_field_name("type").unwrap_or(node), of: None }, SymbolKind::Type, node.child_by_field_name("body"))
        }
        "type_item" => named(node, text, SymbolKind::Type),
        "const_item" | "static_item" if place.depth <= 2 => named(node, text, SymbolKind::Constant),
        "const_item" | "static_item" => Past,
        "mod_item" => named_with_body(node, text, SymbolKind::Module),
        "macro_definition" => named(node, text, SymbolKind::Function),
        _ => Into,
    }
}

fn python<'t>(node: Node<'t>, text: &str, place: Place) -> Look<'t> {
    match node.kind() {
        "class_definition" => named_with_body(node, text, SymbolKind::Class),
        "function_definition" => named(node, text, function_or_method(place)),
        "type_alias_statement" => by_child(node, text, &["type", "identifier"], SymbolKind::Type),
        _ => Into,
    }
}

fn javascript<'t>(node: Node<'t>, text: &str, place: Place) -> Look<'t> {
    match node.kind() {
        "function_declaration" | "generator_function_declaration" | "function_signature" => named(node, text, SymbolKind::Function),
        "class_declaration" | "abstract_class_declaration" => named_with_body(node, text, SymbolKind::Class),
        "method_definition" | "method_signature" | "abstract_method_signature" => named(node, text, SymbolKind::Method),
        "interface_declaration" => named(node, text, SymbolKind::Interface),
        "type_alias_declaration" => named(node, text, SymbolKind::Type),
        "enum_declaration" => named(node, text, SymbolKind::Enum),
        "internal_module" | "module" => named_with_body(node, text, SymbolKind::Module),
        // `export const a = …` is four deep; what is deeper is in a function
        "variable_declarator" if place.depth <= 4 && node.child_by_field_name("name").is_some_and(|name| name.kind() == "identifier") => {
            let value = node.child_by_field_name("value");
            match value.map(|value| value.kind()) {
                Some("arrow_function" | "function_expression" | "generator_function") => named(node, text, SymbolKind::Function),
                Some("class") => match named(node, text, SymbolKind::Class) {
                    Is(name, kind) => Holds(name, kind, value.and_then(|class| class.child_by_field_name("body"))),
                    other => other,
                },
                _ => named(node, text, SymbolKind::Constant),
            }
        }
        "variable_declarator" => Past,
        _ => Into,
    }
}

fn c<'t>(node: Node<'t>, text: &str, place: Place) -> Look<'t> {
    let declared = |kind| node.child_by_field_name("declarator").and_then(declared_name).map_or(Past, |name| Is(words(name, text), kind));
    let has_body = node.child_by_field_name("body").is_some();
    match node.kind() {
        "function_definition" => declared(function_or_method(place)),
        "type_definition" => declared(SymbolKind::Type),
        "struct_specifier" if has_body => named_with_body(node, text, SymbolKind::Struct),
        "class_specifier" if has_body => named_with_body(node, text, SymbolKind::Class),
        "union_specifier" if has_body => named(node, text, SymbolKind::Type),
        "enum_specifier" if has_body => named(node, text, SymbolKind::Enum),
        "struct_specifier" | "class_specifier" | "union_specifier" | "enum_specifier" => Past,
        "namespace_definition" if node.child_by_field_name("name").is_some() => named_with_body(node, text, SymbolKind::Module),
        "preproc_def" if place.depth <= 2 => named(node, text, SymbolKind::Constant),
        "preproc_function_def" if place.depth <= 2 => named(node, text, SymbolKind::Function),
        "preproc_def" | "preproc_function_def" => Past,
        // Objective-C
        "class_interface" | "class_implementation" | "protocol_declaration" => match by_child(node, text, &["identifier"], SymbolKind::Class) {
            Is(name, _) if node.kind() == "protocol_declaration" => Holds(name, SymbolKind::Interface, Some(node)),
            Is(name, kind) => Holds(name, kind, Some(node)),
            other => other,
        },
        "method_definition" | "method_declaration" => by_child(node, text, &["identifier", "method_identifier"], SymbolKind::Method),
        _ => Into,
    }
}

/// The name inside pointers, parameters and the like.
fn declared_name(declarator: Node) -> Option<Node> {
    const NAMES: [&str; 6] = ["identifier", "field_identifier", "type_identifier", "qualified_identifier", "destructor_name", "operator_name"];
    let mut node = declarator;
    for _ in 0..=12 {
        if NAMES.contains(&node.kind()) {
            return Some(node);
        }
        let inner = if node.kind() == "reference_declarator" { node.named_child(0) } else { node.child_by_field_name("declarator") };
        match inner.or_else(|| node.child_by_field_name("name")) {
            Some(inner) => node = inner,
            None => return first(node, &NAMES[..4]),
        }
    }
    None
}

fn zig<'t>(node: Node<'t>, text: &str, place: Place) -> Look<'t> {
    match node.kind() {
        "function_declaration" => named(node, text, SymbolKind::Function),
        "variable_declaration" if place.depth <= 2 => {
            let kind = kind_of_value(node, |value| match value {
                "struct_declaration" => Some(SymbolKind::Struct),
                "enum_declaration" => Some(SymbolKind::Enum),
                "union_declaration" => Some(SymbolKind::Type),
                _ => None,
            });
            by_child(node, text, &["identifier"], kind)
        }
        "variable_declaration" => Past,
        "test_declaration" => first(node, &["string", "identifier"]).map_or(Past, |name| Is(Name { of: Some("test".into()), ..key(name, text) }, SymbolKind::Function)),
        _ => Into,
    }
}

/// Shell and Lua.
fn functions<'t>(node: Node<'t>, text: &str, _: Place) -> Look<'t> {
    match node.kind() {
        "function_definition" | "function_declaration" => named(node, text, SymbolKind::Function),
        _ => Into,
    }
}

/// The keys of the outermost object.
fn json<'t>(node: Node<'t>, text: &str, place: Place) -> Look<'t> {
    match node.kind() {
        "pair" => node.child_by_field_name("key").map_or(Past, |name| Is(key(name, text), SymbolKind::Key)),
        _ if place.depth < 2 => Into,
        _ => Past,
    }
}

/// The keys of each document's outermost mapping.
fn yaml<'t>(node: Node<'t>, text: &str, place: Place) -> Look<'t> {
    match node.kind() {
        "block_mapping_pair" => node.child_by_field_name("key").map_or(Past, |name| Is(key(name, text), SymbolKind::Key)),
        _ if place.depth < 6 => Into,
        _ => Past,
    }
}

/// The tables, and the keys before the first one.
fn toml<'t>(node: Node<'t>, text: &str, place: Place) -> Look<'t> {
    match node.kind() {
        "pair" if place.depth > 1 => Past, // in a table that isn't finished
        "pair" | "table" | "table_array_element" => first(node, &["bare_key", "dotted_key", "quoted_key"]).map_or(Past, |name| Is(key(name, text), SymbolKind::Key)),
        _ => Into,
    }
}

fn ini<'t>(node: Node<'t>, text: &str, _: Place) -> Look<'t> {
    match node.kind() {
        "section" => first(node, &["section_name"]).map_or(Past, |name| {
            let bare = text[name.byte_range()].trim().trim_start_matches('[').trim_end_matches(']').trim().to_owned();
            Is(Name { text: bare, ..words(name, text) }, SymbolKind::Key)
        }),
        _ => Into,
    }
}

fn make<'t>(node: Node<'t>, text: &str, _: Place) -> Look<'t> {
    match node.kind() {
        "rule" => by_child(node, text, &["targets"], SymbolKind::Function),
        _ => Into,
    }
}

fn dockerfile<'t>(node: Node<'t>, text: &str, _: Place) -> Look<'t> {
    match node.kind() {
        // `ENV A=1 B=2` has its names a level deeper
        "arg_instruction" | "env_instruction" | "env_pair" if node.child_by_field_name("name").is_some() => named(node, text, SymbolKind::Constant),
        _ => Into,
    }
}
