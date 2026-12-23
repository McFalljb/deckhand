//! The language of a file, and the grammars gpui-component does not have: they are the core's, from
//! vendor/tree-sitter.

use gpui_kit::SharedString;
use gpui_kit::component::diff::DiffFile;
use gpui_kit::component::highlighter::{GrammarConfig, LanguageRegistry};
use regex::{Captures, Regex};
use tree_sitter_language::LanguageFn;

unsafe extern "C" {
    fn tree_sitter_dockerfile() -> *const ();
    fn tree_sitter_ini() -> *const ();
    fn tree_sitter_objc() -> *const ();
    fn tree_sitter_odin() -> *const ();
}

macro_rules! query {
    ($name:literal) => {
        include_str!(concat!("../../../../vendor/tree-sitter/grammars/", $name, "/queries/highlights.scm"))
    };
}

/// The language of the file at `path`, by its name (src/syntax/syntax.odin's LANGUAGES); "text": of none.
pub fn language_of(path: &str) -> SharedString {
    let file = path.rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
    if matches!(file.split('.').next(), Some("dockerfile" | "containerfile")) {
        return "dockerfile".into();
    }
    let language = match file.rsplit_once('.').map_or("", |(_, extension)| extension) {
        "odin" => "odin",
        "m" | "mm" => "objc",
        "dockerfile" => "dockerfile",
        "ini" | "editorconfig" | "gitconfig" => "ini",
        "json5" => "json",
        "markdown" => "markdown",
        "zsh" | "zshrc" | "zshenv" | "bashrc" | "bash_profile" | "profile" | "zprofile" | "envrc" => "bash",
        "hh" | "c++" | "h++" | "ipp" | "inl" => "cpp",
        "pyw" => "python",
        "xhtml" => "html",
        "zon" => "zig",
        "mk" | "mak" => "make",
        _ => return DiffFile::unchanged(path.to_owned(), "").language(),
    };
    language.into()
}

/// Gives the component the grammars it does not have.
pub(crate) fn init() {
    // SAFETY: each is a grammar's own entry, from the parser.c that build.rs compiles
    let grammars = unsafe {
        [
            ("dockerfile", LanguageFn::from_raw(tree_sitter_dockerfile), [query!("dockerfile"), ""]),
            ("ini", LanguageFn::from_raw(tree_sitter_ini), [query!("ini"), ""]),
            // (its grammar and its queries add to C's)
            ("objc", LanguageFn::from_raw(tree_sitter_objc), [query!("c"), query!("objc")]),
            ("odin", LanguageFn::from_raw(tree_sitter_odin), [query!("odin"), ""]),
        ]
    };
    for (name, grammar, queries) in grammars {
        let highlights = named(&queries.join("\n"));
        LanguageRegistry::singleton().register(name, &GrammarConfig::new(name, grammar.into(), Vec::new(), &highlights, "", ""));
    }
}

/// `query` with the names a theme has for what it captures, as src/syntax's syntax_token_for has them.
fn named(query: &str) -> String {
    // (a name in quotes is the language's own: "@import")
    let name = Regex::new(r#"(?m)(^|[\s(])@([a-z_]+)([a-z_.]*)"#).expect("a fixed pattern");
    let named = |c: &Captures| {
        let theme = match (&c[2], &c[3]) {
            ("function", ".macro" | ".macro.builtin") => "keyword",
            ("variable", ".builtin") => "variable.special",
            ("text", ".uri") => "link_uri",
            ("string", ".special") => "string.escape",
            ("conditional" | "repeat" | "include" | "storageclass" | "exception" | "preproc", _) => "keyword",
            ("method", _) => "function",
            ("namespace", _) => "type",
            ("float", _) => "number",
            ("character", _) => "string",
            ("field", _) => "property",
            ("delimiter", _) => "punctuation.delimiter",
            ("parameter", _) => "variable",
            (head, rest) => return format!("{}@{head}{rest}", &c[1]),
        };
        format!("{}@{theme}", &c[1])
    };
    name.replace_all(query, named).into_owned()
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::highlighter::{HighlightTheme, SyntaxHighlighter};
    use gpui_kit::component::input::Rope;

    use super::*;

    /// Every name of a file that the core colours, the editor does, in the same language.
    #[test]
    fn the_cores_languages_are_all_here() {
        init();
        let table = include_str!("../../../../src/syntax/syntax.odin");
        let row = Regex::new(r#"\{name = "([a-z]+)", exts = \{([^}]*)\}"#).unwrap();
        let rows: Vec<_> = row.captures_iter(table).collect();
        assert_eq!(rows.len(), 22);
        for row in rows {
            let language = if &row[1] == "shell" { "bash" } else { &row[1] };
            assert!(LanguageRegistry::singleton().language(language).is_some_and(|l| l.language.is_some()), "{language} has no grammar");
            for name in row[2].split(", ") {
                let name = name.trim_matches('"');
                let path = if name.starts_with('.') { format!("/p.d/A{}", name.to_uppercase()) } else { format!("/p.d/{name}") };
                assert_eq!(language_of(&path), language, "{path}");
            }
        }
        for (path, language) in [("/p.odin/README", "text"), ("/p/Dockerfile.dev", "dockerfile"), ("/h/.zshrc", "bash"), ("/p/.gitconfig", "ini")] {
            assert_eq!(language_of(path), language, "{path}");
        }
    }

    /// The queries of our own grammars compile, and colour with the names a theme has.
    #[test]
    fn our_own_grammars_colour() {
        init();
        let theme = HighlightTheme::default_dark();
        let colour = |name: &str| theme.style(name).and_then(|s| s.color);
        for (language, text, colours) in [
            (
                "odin",
                "package a\n// c\nf :: proc(x: int) -> string {\n\treturn \"s\"\n}\n",
                &[("package", "keyword"), ("// c", "comment"), ("int", "type"), ("return", "keyword"), ("\"s\"", "string")][..],
            ),
            ("objc", "#import <a.h>\n@interface A : NSObject\n@end\nint f(void) { return 1; } // c\n", &[("#import", "keyword"), ("return", "keyword"), ("// c", "comment"), ("1", "number")]),
            ("dockerfile", "# c\nFROM a:1\nENV A=\"s\"\n", &[("# c", "comment"), ("FROM", "keyword"), ("\"s\"", "string")]),
            ("ini", "; c\n[one]\na = b\n", &[("; c", "comment"), ("one", "type"), ("a", "property")]),
        ] {
            let mut highlighter = SyntaxHighlighter::new(language);
            highlighter.update(None, &Rope::from(text), None);
            let styles = highlighter.styles(&(0..text.len()), &*theme);
            for (word, name) in colours {
                let at = text.find(word).unwrap();
                let got = styles.iter().rev().find(|(range, _)| range.contains(&at)).and_then(|(_, s)| s.color);
                assert!(colour(name).is_some() && got == colour(name), "{language}: {word} is not coloured as {name}: {got:?}");
            }
        }
    }
}
