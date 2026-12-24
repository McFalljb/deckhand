//! What a caller can rely on, beside v1's results (v1.rs) and texts written to hurt (hostile.rs).

mod common;

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use common::{ROOM, SYNTAX, read, samples};
use deckhand_syntax::{Code, Language, Limits, Refused, Token};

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

/// Stops each sample at every single point where the caller is asked, in turn, the last included.
#[test]
fn a_stopped_read_gives_nothing() {
    for (name, sample) in samples() {
        let language = language(name.split('.').next().unwrap());
        let whole = read(language, &sample).unwrap();
        for (stop_by_cancel, why) in [(true, Refused::Cancelled), (false, Refused::OutOfTime)] {
            let mut stopped = 0;
            loop {
                let (asked, cancelled, asked_by) = (AtomicUsize::new(0), AtomicBool::new(false), Mutex::new(None));
                let out_of_time = || {
                    let now = asked.fetch_add(1, Ordering::Relaxed) == stopped;
                    cancelled.fetch_or(now && stop_by_cancel, Ordering::Relaxed);
                    *asked_by.lock().unwrap() = Some(std::thread::current().id());
                    now && !stop_by_cancel
                };
                match SYNTAX.read(language, &sample, &Limits { cancelled: &cancelled, out_of_time: &out_of_time, ..ROOM }) {
                    Err(refused) => assert_eq!(refused, why),
                    Ok(code) => {
                        assert_eq!(code, whole, "{name}");
                        assert!(!cancelled.into_inner(), "{name}: cancelled at question {stopped}, and a result came");
                        // so nothing is left to do after it: even the thread that did the work is gone
                        assert_eq!(asked_by.into_inner().unwrap(), Some(std::thread::current().id()), "{name}: who asked last");
                        break;
                    }
                }
                stopped += 1;
            }
            assert!(stopped >= 3, "{name} was asked {stopped} times");
        }
    }
}

/// Punctuation that is only data, and a lot of it.
#[test]
fn ordinary_files_have_colours_and_an_outline() {
    let log = format!(r#"{{"log":"{}"}}"#, r"\u001b[32mok\u001b[0m\n".repeat(5001));
    let transcript = format!("# a\n```text\n{}```\n# b\n", "\u{1b}[32mok\u{1b}[0m\n".repeat(5001));
    let ids = format!("const ids = [{}];\n", "`a`,".repeat(25_001));
    let divider = format!("// {}\nfunction f() {{}}\n", "-".repeat(20_001));
    for (name, text, symbols) in [
        ("json", log, ["1-1 key log"].as_slice()),
        ("markdown", transcript, &["1-5004 heading a", "5005-5006 heading b"]),
        ("javascript", ids, &["1-1 const ids"]),
        ("javascript", divider, &["2-2 fn f"]),
    ] {
        assert_eq!(outline(name, &text), symbols, "{name}");
        assert!(!read(language(name), &text).unwrap().spans.is_empty());
    }
}

/// Generated files of half a megabyte in which no line ends with a semicolon or a comma.
#[test]
fn a_long_file_without_semicolons_is_read() {
    let files = [
        ("go", "package a\n\nconst (\n", "\tEvent00001 = 1\n", ")\n"),
        ("javascript", "", "exports.name00001 = lib.name00001\n", ""),
        ("typescript", "interface A {\n", "  field00001: string\n", "}\n"),
        ("typescript", "interface A {\n", "  field00001: Array<string>\n", "}\n"),
        ("tsx", "const icon = <svg>\n", "  <path d=\"M0 0\" /> // a -\n\n", "</svg>\n"),
    ];
    let read = files.map(|(name, head, line, foot)| {
        let text = [head, &line.repeat(((512 << 10) - 100) / line.len()), foot].concat();
        read(language(name), &text).map(|code| !code.spans.is_empty())
    });
    assert_eq!(read, [Ok(true); 5]);
}

/// Every file of this repository, as it is, as one JSON string, and in a code block. That is decided before the text is
/// parsed, so each is stopped soon after.
#[test]
fn no_file_here_is_too_deep() {
    let refused = |name: &str, text: &str| {
        let asked = AtomicUsize::new(0);
        let soon = || asked.fetch_add(1, Ordering::Relaxed) > 4;
        SYNTAX.read(language(name), text, &Limits { out_of_time: &soon, ..ROOM }) == Err(Refused::TooDeep)
    };
    let mut files = 0;
    let mut folders = vec![std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))];
    while let Some(folder) = folders.pop() {
        for entry in folder.read_dir().unwrap() {
            let entry = entry.unwrap();
            let (path, kind, name) = (entry.path(), entry.file_type().unwrap(), entry.file_name().into_string().unwrap());
            if kind.is_dir() && !name.starts_with('.') && !["build", "node_modules", "target", "vendor"].contains(&name.as_str()) {
                folders.push(path);
            } else if kind.is_file()
                && let Ok(text) = std::fs::read_to_string(&path)
            {
                files += 1;
                let ticks = "`".repeat(3 + text.split(|c| c != '`').map(str::len).max().unwrap());
                assert!(!Language::for_path(&name).is_some_and(|language| refused(language.name(), &text)), "{name}");
                assert!(!refused("json", &format!("{{\"text\": {}}}\n", json_string(&text))), "{name}");
                assert!(!refused("markdown", &format!("# a\n{ticks}text\n{text}\n{ticks}\n# b\n")), "{name}");
            }
        }
    }
    assert!(files > 1000, "{files} files");
}

fn json_string(text: &str) -> String {
    let mut json = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => json.extend(['\\', c]),
            '\0'..='\x1f' => json += &format!("\\u{:04x}", c as u32),
            _ => json.push(c),
        }
    }
    json + "\""
}

#[test]
fn limits_are_exact() {
    let limits = |bytes, symbols| Limits { bytes, symbols, ..ROOM };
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

/// Clients leave room for 160 bytes.
#[test]
fn a_long_name_is_cut_between_characters() {
    let name = |heading: &str| read(language("markdown"), &format!("# {heading}\n")).unwrap().symbols[0].name.clone();
    let longest = "a".repeat(160);
    assert_eq!(name(&longest), longest);
    assert_eq!(name(&format!("{longest}b")), longest);
    // the 160th byte is in the middle of a character
    assert_eq!(name(&format!("x{}", "é".repeat(100))), format!("x{}", "é".repeat(79)));
}

/// The last line of a Markdown text counts the same without its end.
#[test]
fn markdown_needs_no_last_line_end() {
    for (name, sample) in samples().into_iter().filter(|(name, _)| name.starts_with("markdown")) {
        let bare = sample.trim_end_matches(['\r', '\n']);
        let (with, without) = (read(language("markdown"), &format!("{bare}\n")).unwrap(), read(language("markdown"), bare).unwrap());
        let last_line = 1 + bare.matches('\n').count() as u32;
        let cut = |mut code: Code| {
            code.spans.iter_mut().for_each(|span| span.end = span.end.min(bare.len() as u32));
            code.symbols.iter_mut().for_each(|symbol| symbol.end_line = symbol.end_line.min(last_line));
            code
        };
        assert_eq!(cut(with), without, "{name}");
    }
}

#[test]
fn an_underlined_heading_may_be_the_last_line() {
    for (text, heading) in [("Title\n===", "1-2 heading Title"), ("Title\n---", "1-2 heading Title"), ("a\n\nTitle\n=", "3-4 heading Title")] {
        assert_eq!(outline("markdown", text), [heading], "{text:?}");
    }
}

#[test]
fn a_long_line_keeps_only_its_block_colours() {
    let mark = "**b** ";
    for (bytes, token) in [(4096, Token::Heading), (4097, Token::Plain)] {
        for end in ["", "\n", "\nmore\n"] {
            let text = format!("{mark}{}{end}", "x".repeat(bytes - mark.len()));
            assert_eq!(token_of(&read(language("markdown"), &text).unwrap(), &text, mark), token, "{bytes} bytes and {end:?}");
        }
    }
}

/// A half of a link has 512 bytes with its opening bracket, and as much is between several backticks.
#[test]
fn a_pair_of_marks_reaches_so_far() {
    for (open, longest, close) in [("[", 510, "](a)"), ("[a](", 510, ")"), ("``", 511, "``")] {
        for (bytes, is_pair) in [(longest, true), (longest + 1, false)] {
            let code = read(language("markdown"), &format!("{open}{}{close}", "x".repeat(bytes))).unwrap();
            assert_eq!(!code.spans.is_empty(), is_pair, "{open} and {bytes} bytes");
        }
    }
}

/// The closing line may be the 512th.
#[test]
fn front_matter_has_so_many_lines() {
    for (keys, token) in [(510, Token::Property), (511, Token::Plain)] {
        let text = format!("---\n{}---\n", "key: 1\n".repeat(keys));
        assert_eq!(token_of(&read(language("markdown"), &text).unwrap(), &text, "key"), token, "{keys} keys");
    }
}

/// `impl`, `mod` and the like in one another: each is two nodes deeper.
#[test]
fn an_outline_has_so_many_levels() {
    let text = format!("{}{}", "mod a {".repeat(40), "}".repeat(40));
    let symbols = read(language("rust"), &text).unwrap().symbols;
    assert_eq!((symbols.len(), symbols.last().unwrap().depth), (16, 15));
}

// ---- embedded code

/// The heading, the code block and the bold words around it, and the colour of the block's first key.
fn around(limits: &Limits, code: &str) -> (usize, Token, Token) {
    let text = format!("# a\n\n```json\n{code}```\n\n**b**\n");
    let read = SYNTAX.read(language("markdown"), &text, limits).unwrap();
    (read.symbols.len(), token_of(&read, &text, "**b**"), token_of(&read, &text, "\"key\""))
}

#[test]
fn embedded_code_has_a_limit_of_its_own() {
    let code = "{\"key\": 1}\n";
    let key = token_of(&read(language("json"), code).unwrap(), code, "\"key\"");
    assert_eq!(around(&Limits { embedded_bytes: code.len(), ..ROOM }, code), (1, Token::Heading, key));
    assert_eq!(around(&Limits { embedded_bytes: code.len() - 1, ..ROOM }, code), (1, Token::Heading, Token::Plain));
}

/// Stops the embedded code at every single point where the caller is asked.
#[test]
fn slow_embedded_code_is_plain_and_ends_nothing_else() {
    let code = format!("[{}{{}}]\n", "{\"key\": 1},\n".repeat(10_000));
    let mut stop = 0;
    loop {
        let asked = AtomicUsize::new(0);
        let (_, bold, key) = around(&Limits { embedded_out_of_time: &|| asked.fetch_add(1, Ordering::Relaxed) >= stop, ..ROOM }, &code);
        assert_eq!(bold, Token::Heading);
        if asked.into_inner() <= stop {
            assert_ne!(key, Token::Plain);
            break;
        }
        assert_eq!(key, Token::Plain, "stopped at {stop}");
        stop += 1 + stop / 4;
    }
    assert!(stop > 10);
}

/// The time for all of the text, and a wish to cancel, end embedded code and everything with it.
#[test]
fn the_whole_time_counts_in_embedded_code_too() {
    let text = format!("# a\n```json\n[{}{{}}]\n```\n", "{\"key\": 1},\n".repeat(10_000));
    let embedding = AtomicBool::new(false);
    let limits = Limits { embedded_out_of_time: &|| embedding.fetch_or(true, Ordering::Relaxed) && false, ..ROOM };
    let stopped = SYNTAX.read(language("markdown"), &text, &Limits { out_of_time: &|| embedding.load(Ordering::Relaxed), ..limits });
    assert_eq!(stopped, Err(Refused::OutOfTime));
    embedding.store(false, Ordering::Relaxed);
    assert_eq!(SYNTAX.read(language("markdown"), &text, &Limits { cancelled: &embedding, ..limits }), Err(Refused::Cancelled));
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
