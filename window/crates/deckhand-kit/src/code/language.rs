//! What the editors know of a language beside its grammar: how it comments, which pairs surround a
//! selection or close themselves, and what indents the next line.

use gpui_kit::{
    App,
    component::input::{AutoClosingPair, BracketPair, IndentationRules, SyntaxContext, language_config::LanguageConfig, set_language_config},
};
use regex::Regex;

/// How a language comments (the old window's table: src/syntax/syntax.odin's LANGUAGES).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Comments {
    pub line: Option<&'static str>,
    pub block: Option<(&'static str, &'static str)>,
}

pub fn comments(language: &str) -> Comments {
    let of = |line, block| Comments { line, block };
    const C: Option<(&str, &str)> = Some(("/*", "*/"));
    const XML: Option<(&str, &str)> = Some(("<!--", "-->"));
    match language {
        "c" | "cpp" | "objc" | "odin" | "javascript" | "typescript" | "tsx" | "jsx" | "json" | "go" | "rust" | "java" | "kotlin" | "swift" | "csharp" | "scala" | "php" | "proto" => of(Some("//"), C),
        "zig" => of(Some("//"), None),
        "python" | "bash" | "yaml" | "toml" | "make" | "dockerfile" | "ruby" | "elixir" | "cmake" | "graphql" => of(Some("#"), None),
        "ini" => of(Some(";"), None),
        "lua" => of(Some("--"), Some(("--[[", "]]"))),
        "sql" => of(Some("--"), C),
        "css" => of(None, C),
        "markdown" | "html" | "svelte" | "astro" => of(None, XML),
        _ => Comments::default(),
    }
}

/// What closes `typed`, when it goes round a selection in this language.
pub fn surrounds(language: &str, typed: char) -> Option<char> {
    Some(match typed {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '"' | '\'' => typed,
        '`' if matches!(language, "javascript" | "typescript" | "tsx" | "go" | "markdown" | "bash" | "odin" | "sql" | "kotlin" | "scala") => typed,
        '*' | '_' | '~' if language == "markdown" => typed,
        _ => return None,
    })
}

/// Gives the component the pairs and the indenting its own defaults do not have (Python's `:` it has).
pub(crate) fn init(cx: &mut App) {
    let code = [SyntaxContext::String, SyntaxContext::Comment];
    let pairs = |open_close: &[(&'static str, &'static str)]| -> Vec<AutoClosingPair> { open_close.iter().map(|(open, close)| AutoClosingPair::new(*open, *close).not_in(code)).collect() };
    const BRACKETS: [(&str, &str); 3] = [("(", ")"), ("[", "]"), ("{", "}")];
    let with = |more: &[(&'static str, &'static str)]| LanguageConfig::default().auto_closing_pairs(pairs(&[&BRACKETS[..], more].concat()));

    for language in ["javascript", "typescript", "tsx", "go", "odin", "bash", "kotlin", "scala"] {
        set_language_config(language, with(&[("\"", "\""), ("'", "'"), ("`", "`")]), cx);
    }
    // a lifetime is no string
    set_language_config("rust", with(&[("\"", "\"")]), cx);
    // an apostrophe is no quote
    set_language_config("markdown", with(&[("`", "`")]), cx);
    let rules = |increase: &str| IndentationRules::new(Regex::new(increase).expect("a fixed pattern"), Regex::new(r"^\s*[\}\)\]]").expect("a fixed pattern"));
    // `key:`, `- key:`, `key: |` and `key: >-`, and not in a comment
    let yaml = rules(r"^[^#]*(?::|:\s+[|>][+-]?\d?|[\{\[])\s*$");
    set_language_config("yaml", with(&[("\"", "\""), ("'", "'")]).brackets([BracketPair::new("[", "]"), BracketPair::new("{", "}")]).indentation_rules(yaml), cx);
}
