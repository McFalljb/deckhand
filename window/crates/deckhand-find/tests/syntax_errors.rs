//! How much memory a text full of syntax errors takes. It has a program of its own: what is measured is the most that
//! this one ever held.
#![cfg(unix)]

use tree_sitter::{Language, Parser};

/// Tree-sitter as published takes 1 and 5 GB for these, in one step at the end that nothing can stop. The window is
/// built with our copy (vendor/tree-sitter/rust; its VERSIONS says what to do when a new version comes), and so are the
/// editor and the brackets: Cargo allows only one Tree-sitter in a program. No time limit here, which could end it early.
#[test]
fn syntax_errors_take_little_memory() {
    for (name, grammar, piece) in [
        ("typescript", tree_sitter_typescript::LANGUAGE_TYPESCRIPT, "-;"),
        ("javascript", tree_sitter_javascript::LANGUAGE, "* - a="),
    ] {
        let mut parser = Parser::new();
        parser.set_language(&Language::new(grammar)).unwrap();
        let tree = parser.parse(piece.repeat(24_000 / piece.len()), None).unwrap();
        assert!(tree.root_node().has_error(), "{name}");
        let most = most_held() >> 20;
        println!("{name}: {most} MB");
        assert!(most < 300, "{name}: {most} MB");
    }
}

/// The most memory this program ever held, in bytes.
fn most_held() -> usize {
    // SAFETY: all zeros is a valid `rusage`, and the call only writes to it.
    let usage = unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        assert_eq!(libc::getrusage(libc::RUSAGE_SELF, &mut usage), 0);
        usage
    };
    usage.ru_maxrss as usize * if cfg!(target_vendor = "apple") { 1 } else { 1024 }
}
