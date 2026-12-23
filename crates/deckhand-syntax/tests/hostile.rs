//! Texts written to hurt: whoever can put a file into a project can choose what is read here.

mod common;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use common::{SYNTAX, read, samples};
use deckhand_syntax::{Language, Limits, Refused};

/// What opens something, nests, or is looked at again and again.
#[rustfmt::skip]
const PIECES: &[&str] = &[
    "(", "[", "{", "<", "<a>", "<a ", "((a)", "{\"a\":", "[1,", "- ", "> ", "* - ", "\"", "'", "`", "``` ", "/*", "*/", "//", "#", "# a\n", "<!--", "**a ", "__a ", "![", "[a](", "<http://", "\\", "|a", "$(", "${",
    "f\"{", "R\"(", "<<A\n", "a:\n ", "a :", "a.", "a,", "a=", "if a ", "fn a(", "\n", "\r\n", "\r", "a", "é", "🎉", " ", "\t", "1", "-", "=", "a b", "@", ";", "::", "\n---\n", "```a\n```\n",
];

fn repeated(piece: &str, bytes: usize) -> String {
    piece.repeat(bytes / piece.len())
}

fn language(name: &str) -> Language {
    Language::from_name(name).unwrap()
}

/// Each took from seconds to forever, or ended the process, before something here bounded it.
#[test]
fn a_huge_text_ends_soon_after_its_time_is_up() {
    const BYTES: usize = 512 << 10;
    let budget = Duration::from_millis(300);
    for (name, piece) in [("odin", "[a]("), ("typescript", "/*"), ("css", "__a "), ("go", "((a)"), ("c", "((a)"), ("json", "["), ("yaml", "[1,"), ("markdown", "`"), ("shell", "``` ")] {
        let text = repeated(piece, BYTES);
        read(language(name), "a").unwrap(); // compiles the query
        let start = Instant::now();
        let out_of_time = || start.elapsed() > budget;
        let result = SYNTAX.read(language(name), &text, &Limits { bytes: BYTES, symbols: 2000, cancelled: &AtomicBool::new(false), out_of_time: &out_of_time });
        let took = start.elapsed();
        println!("{name} {piece:?}: {took:?}");
        assert!(took < Duration::from_secs(10), "{name} {piece:?} took {took:?}"); // unoptimised, on a busy machine
        assert!(result.is_ok() || result == Err(Refused::OutOfTime), "{name} {piece:?}: {:?}", result.err());
    }
}

/// Reads until the caller was asked `stop` times, and says how often it was asked.
fn asked(language: Language, text: &str, stop: usize) -> usize {
    let asked = AtomicUsize::new(0);
    let out_of_time = || asked.fetch_add(1, Ordering::Relaxed) + 1 >= stop;
    let result = SYNTAX.read(language, text, &Limits { bytes: text.len(), symbols: 2000, cancelled: &AtomicBool::new(false), out_of_time: &out_of_time });
    assert_eq!(result.err(), (asked.load(Ordering::Relaxed) >= stop).then_some(Refused::OutOfTime));
    asked.into_inner()
}

/// Finding the colours takes time that grows with the square of these texts. When only Tree-sitter asked
/// whether to go on, seconds passed between two questions.
#[test]
fn the_caller_is_asked_while_colours_are_found() {
    for (name, piece) in [("yaml", "{"), ("rust", "{")] {
        let text = repeated(piece, 16 << 10);
        let asked = asked(language(name), &text, usize::MAX);
        assert!(asked > text.len() / 64, "{name}: asked {asked} times for {} bytes", text.len());
    }
}

/// A parse that is stopped halfway leaves a deep stack behind, which Tree-sitter frees by recursion.
#[test]
fn stopping_a_deep_parse_does_not_end_the_process() {
    let text = repeated("[a](", 64 << 10);
    let all = asked(language("odin"), &text, usize::MAX);
    for tenths in [3, 5, 7, 9] {
        asked(language("odin"), &text, all * tenths / 10);
    }
}

/// The scanners of these two wrote past the buffer that Tree-sitter gives them.
#[test]
fn deep_indents_do_not_end_the_process() {
    read(language("yaml"), &"- ".repeat(1000)).unwrap();
    let mut deep: String = (0..600).map(|n| format!("{}if a:\n", " ".repeat(n))).collect();
    deep += &format!("{}b = f\"{{a}}\"\n", " ".repeat(600));
    read(language("python"), &deep).unwrap();
}

#[test]
fn every_piece_repeated_can_be_read() {
    for language in Language::all() {
        for piece in PIECES {
            read(language, &repeated(piece, 512)).unwrap();
        }
    }
}

/// Samples with pieces put in, taken out and doubled at random places, read as every language in turn.
#[test]
fn broken_samples_can_be_read() {
    let samples = samples();
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    for round in 0..400 {
        let mut text = samples[random.below(samples.len())].1.clone();
        for _ in 0..=random.below(8) {
            let (a, b) = (random.boundary(&text), random.boundary(&text));
            let part = a.min(b)..a.max(b).min(text.ceil_char_boundary(a.min(b) + 200));
            match random.below(3) {
                0 => text.insert_str(a, &PIECES[random.below(PIECES.len())].repeat(1 + random.below(10))),
                1 => text.replace_range(part, ""),
                _ => {
                    let part = text[part].to_owned();
                    text.insert_str(b, &part);
                }
            }
        }
        let language = Language::all().nth(round % Language::all().count()).unwrap();
        read(language, &text).unwrap_or_else(|refused| panic!("round {round}: {refused:?}"));
    }
}

/// SplitMix64
struct Random(u64);

impl Random {
    fn below(&mut self, end: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % end as u64) as usize
    }

    fn boundary(&mut self, text: &str) -> usize {
        let at = self.below(text.len() + 1);
        text.floor_char_boundary(at)
    }
}
