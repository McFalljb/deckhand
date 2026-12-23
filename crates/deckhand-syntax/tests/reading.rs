//! What a caller can rely on, beside v1's results (v1.rs) and texts written to hurt (hostile.rs).

mod common;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use common::{SYNTAX, read, samples};
use deckhand_syntax::{Code, Language, Limits, Refused, Symbol, Token};

fn language(name: &str) -> Language {
    Language::from_name(name).unwrap()
}

fn outline(name: &str, text: &str) -> Vec<String> {
    read(language(name), text).unwrap().symbols.iter().map(|s| format!("{}-{} {} {}", s.line, s.end_line, s.kind.label(), s.name)).collect()
}

fn token_of(code: &Code, text: &str, words: &str) -> Token {
    let at = text.find(words).unwrap() as u32;
    code.spans.iter().find(|span| (span.start..span.end).contains(&at)).map_or(Token::Plain, |span| span.token)
}

/// Clients know the colours by these numbers.
#[test]
fn a_token_keeps_its_number() {
    use Token::*;
    let tokens = [Plain, Comment, Keyword, String, Escape, Number, Constant, Function, Type, Property, Attribute, Tag, Operator, Punctuation, Heading, Link];
    assert!(tokens.iter().enumerate().all(|(number, token)| *token as usize == number));
}

#[test]
fn a_file_name_gives_its_language() {
    for (path, name) in [
        ("/a/b.c/main.RS", Some("rust")),
        ("x.h", Some("c")),
        ("x.hpp", Some("cpp")),
        ("x.mm", Some("objc")),
        ("/home/.zshrc", Some("shell")),
        ("Makefile", Some("make")),
        ("GNUmakefile", Some("make")),
        ("makefile.local", Some("make")),
        ("Dockerfile", Some("dockerfile")),
        ("Containerfile.dev", Some("dockerfile")),
        (".editorconfig", Some("ini")),
        ("a.tsx", Some("tsx")),
        ("rs", None),
        ("notes.txt", None),
        ("Makefiles", None),
        ("a.rs/", None),
        ("", None),
    ] {
        assert_eq!(Language::for_path(path).map(Language::name), name, "{path}");
    }
}

#[test]
fn a_fence_gives_its_language() {
    for (info, name) in [
        ("rs", Some("rust")),
        ("Rust,ignore", Some("rust")),
        ("js {1,3}", Some("javascript")),
        ("node", Some("javascript")),
        ("golang", Some("go")),
        ("python3", Some("python")),
        ("console", Some("shell")),
        ("zsh", Some("shell")),
        ("c++", Some("cpp")),
        ("objective-c", Some("objc")),
        ("docker", Some("dockerfile")),
        ("makefile", Some("make")),
        ("yml", Some("yaml")),
        ("md", Some("markdown")),
        ("text", None),
        ("{.rust}", None),
        ("", None),
    ] {
        assert_eq!(Language::for_fence(info).map(Language::name), name, "{info}");
    }
}

/// Stops each sample at every single point where the caller is asked, in turn.
#[test]
fn a_stopped_read_gives_nothing() {
    for (name, sample) in samples() {
        let language = language(name.split('.').next().unwrap());
        let whole = read(language, &sample).unwrap();
        for (stop_by_cancel, why) in [(true, Refused::Cancelled), (false, Refused::OutOfTime)] {
            let mut stopped = 0;
            loop {
                let (asked, cancelled) = (AtomicUsize::new(0), AtomicBool::new(false));
                let out_of_time = || {
                    let now = asked.fetch_add(1, Ordering::Relaxed) == stopped;
                    cancelled.fetch_or(now && stop_by_cancel, Ordering::Relaxed);
                    now && !stop_by_cancel
                };
                match SYNTAX.read(language, &sample, &Limits { bytes: sample.len(), symbols: 2000, cancelled: &cancelled, out_of_time: &out_of_time }) {
                    Err(refused) => assert_eq!(refused, why),
                    Ok(code) => {
                        assert_eq!(code, whole, "{name}");
                        break;
                    }
                }
                stopped += 1;
            }
            // a wish to cancel that comes with the last question is too late
            assert!(stopped >= if stop_by_cancel { 1 } else { 2 }, "{name} was asked {stopped} times");
        }
    }
}

#[test]
fn limits_are_exact() {
    let (never, go_on) = (AtomicBool::new(false), || false);
    let limits = |bytes, symbols| Limits { bytes, symbols, cancelled: &never, out_of_time: &go_on };
    let text = "a=1\n\nb() { :; }\nc() { :; }\n";
    let read = |bytes, symbols| SYNTAX.read(language("shell"), text, &limits(bytes, symbols));
    assert_eq!(read(text.len() - 1, 2), Err(Refused::TooLong));
    let two = read(text.len(), 2).unwrap();
    assert_eq!((two.symbols.len(), two.more_symbols), (2, false));
    let one = read(text.len(), 1).unwrap();
    assert_eq!((one.symbols.as_slice(), one.more_symbols, &one.spans), (&two.symbols[..1], true, &two.spans));
    let headings = |symbols| SYNTAX.read(language("markdown"), "# a\ntext\n# b\n", &limits(100, symbols)).unwrap();
    assert_eq!((headings(1).symbols.as_slice(), headings(1).more_symbols), (&headings(2).symbols[..1], true));
    assert!(!headings(2).more_symbols);
    let none = read(text.len(), 0).unwrap();
    assert!(none.symbols.is_empty() && none.more_symbols);
}

#[test]
fn a_nul_is_no_text() {
    assert_eq!(read(language("shell"), "a\0b"), Err(Refused::NotText));
}

#[test]
fn an_empty_text_has_nothing() {
    for language in Language::all() {
        assert_eq!(read(language, "").unwrap(), Code::default());
    }
}

#[test]
fn a_long_name_is_cut_between_characters() {
    let name = "é".repeat(Symbol::NAME_BYTES);
    let code = read(language("markdown"), &format!("# x{name}\n")).unwrap();
    assert_eq!(code.symbols[0].name, format!("x{}", "é".repeat(Symbol::NAME_BYTES / 2 - 1)));
}

// ---- where v1 was wrong

/// v1 took any line that begins with `~` or a backtick for the start of a code block.
#[test]
fn only_three_marks_open_a_fence() {
    assert_eq!(outline("markdown", "# a\n~500 bytes\n`x\n## b\n"), ["1-5 heading a", "4-5 heading b"]);
}

/// v1 skipped everything after a `---` on the first line that nothing closed.
#[test]
fn a_rule_on_the_first_line_is_not_front_matter() {
    assert_eq!(outline("markdown", "---\n\n# a\n"), ["3-4 heading a"]);
}

/// v1 left out C++ functions that give a reference.
#[test]
fn a_function_that_returns_a_reference_is_in_the_outline() {
    assert_eq!(outline("cpp", "int &a() { return x; }\nT &&B::c() { return y; }\n"), ["1-1 fn a", "2-2 fn B::c"]);
}

/// v1 called an `ARG` a struct, because "instruction" has one in it, and an `ENV` only in its old form.
#[test]
fn a_dockerfile_lists_its_arguments_and_variables() {
    assert_eq!(outline("dockerfile", "ARG A=1\nENV B 2\nENV C=3 D=4\n"), ["1-1 const A", "2-2 const B", "3-3 const C", "3-3 const D"]);
}

/// v1 stopped after 4096 bytes of a line only for what is inside lines, and so does v2.
#[test]
fn a_very_long_line_keeps_its_block_colours() {
    let text = format!("# **a**{}\n\n**b**\n", " x".repeat(3000));
    let code = read(language("markdown"), &text).unwrap();
    assert_eq!((token_of(&code, &text, "# "), token_of(&code, &text, "**b**")), (Token::Punctuation, Token::Heading));
}
