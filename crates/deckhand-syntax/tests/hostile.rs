//! Texts written to hurt: whoever can put a file into a project can choose what is read here.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use common::{ROOM, SYNTAX, read, samples};
use deckhand_syntax::{Language, Limits, Refused, Token};

/// What opens something, nests, or is looked at again and again.
#[rustfmt::skip]
const PIECES: &[&str] = &[
    "(", "[", "{", "<", "<a>", "<a ", "((a)", "{\"a\":", "[1,", "- ", "> ", "* - ", "\"", "'", "`", "``` ", "/*", "*/", "//", "#", "# a\n", "<!--", "**a ", "__a ", "![", "[a](", "<http://", "\\", "|a", "$(", "${",
    "f\"{", "R\"(", "<<A\n", "a:\n ", "a :", "a.", "a,", "a=", "if a ", "fn a(", "\n", "\r\n", "\r", "a", "é", "🎉", " ", "\t", "1", "-", "=", "a b", "@", ";", "::", "\n---\n", "```a\n```\n",
];

/// What is repeated, and how the text ends.
const WORST: &[(&str, &str, &str)] = &[
    ("cpp", "\r\n/*", ""),
    ("css", "__a ", ""),
    ("css", "\né", ""),
    ("ini", "\n", "\n{"),
    ("javascript", "'\\", ""),
    ("json", "[", ""),
    ("rust", "\n---\n", "\n}"),
    ("shell", "`", ""),
    ("zig", "\n---\n", ";"),
];

fn repeated(piece: &str, bytes: usize) -> String {
    piece.repeat(bytes / piece.len())
}

fn language(name: &str) -> Language {
    Language::from_name(name).unwrap()
}

/// The time this process worked: on a busy machine it says the same.
fn worked() -> Duration {
    let time = rustix::time::clock_gettime(rustix::time::ClockId::ProcessCPUTime);
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

/// On an idle machine none of them took half of it.
const MARGIN: Duration = Duration::from_secs(1);

/// Reads `text` with half a second for it: it comes back at most `latest` after that, and takes less than 300 MB. Both this
/// crate and Tree-sitter are optimised in tests too (the root Cargo.toml).
fn costs_little(name: &str, text: &str, latest: Duration) {
    let time = Duration::from_millis(500);
    read(language(name), "a").unwrap(); // compiles the query
    let start = worked();
    let result = SYNTAX.read(language(name), text, &Limits { out_of_time: &|| worked() - start > time, ..ROOM });
    let late = (worked() - start).saturating_sub(time);
    let begin: String = text.chars().take(12).collect();
    println!("{name} {begin:?}: {late:?} late, {:?}", result.as_ref().err());
    assert!(late < latest, "{name} {begin:?}: {late:?} late");
    assert!(matches!(result, Ok(_) | Err(Refused::OutOfTime | Refused::TooDeep)), "{name} {begin:?}: {:?}", result.err());
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let most: usize = status.lines().find_map(|line| line.strip_prefix("VmHWM:")).unwrap().trim_end_matches("kB").trim().parse().unwrap();
        assert!(most < 300 << 10, "{name} {begin:?}: {most} KiB of memory");
    }
}

/// The worst found among every piece in every language and thousands of pairs of them.
#[test]
fn a_huge_text_ends_soon_after_its_time_is_up() {
    for (name, piece, end) in WORST {
        costs_little(name, &(repeated(piece, (512 << 10) - end.len()) + end), MARGIN);
    }
}

/// The one kind of text that takes longer: up to 5.9 seconds were measured. An error makes Tree-sitter go through all
/// that is open many times.
#[test]
fn long_chains_with_an_error_after_them_end_a_little_later() {
    let chains = format!("{}\n", "a=".repeat(19_500)).repeat(4);
    for (name, text) in [("go", &"a:\n ".repeat(100_000)), ("typescript", &chains), ("zig", &chains), ("objc", &"@".repeat(500_000)), ("zig", &"[]".repeat(250_000))] {
        costs_little(name, &format!("{text}\n}}"), Duration::from_secs(12));
    }
}

/// Without our line in vendor/tree-sitter/rust these take 0.8 to 6 GB, in one step at the end that nothing can stop.
#[test]
fn syntax_errors_take_little_memory() {
    for (name, piece, bytes) in [("c", "a=;", 24_000), ("javascript", "* - a=", 12_000), ("objc", "-;", 24_000), ("shell", "|a", 24_000), ("typescript", "-;", 24_000)] {
        costs_little(name, &(repeated(piece, bytes) + "\n}"), MARGIN);
    }
}

#[test]
fn a_long_chain_of_operators_is_refused_where_they_nest() {
    let read = |name: &str, text: &str| SYNTAX.read(language(name), text, &ROOM).map(|_| ());
    let chain = |operators: usize| "-".repeat(operators);
    for name in ["go", "javascript", "rust", "tsx", "typescript", "zig"] {
        assert_eq!(read(name, &chain(20_000)), Ok(()), "{name}");
        assert_eq!(read(name, &chain(20_001)), Err(Refused::TooDeep), "{name}");
    }
    for name in ["c", "json", "markdown", "odin", "python", "yaml"] {
        assert_eq!(read(name, &chain(20_001)), Ok(()), "{name}");
    }
    for operator in "!#$%&*+-.:<=>?@^|~".chars() {
        assert_eq!(read("javascript", &operator.to_string().repeat(20_001)), Err(Refused::TooDeep), "{operator}");
    }
    for end in [";", ",", "a\n", "a // -\n", "a\n// -\n\n"] {
        assert_eq!(read("javascript", &format!("{}{end}a-", chain(20_000))), Ok(()), "{end:?}");
    }
    for on in ["-a\n", "a - // b\n\n", "a\n // b\n\t- ", "<-a\n", "a<\n", "-a)", "-a}", "[]-", "';' -"] {
        assert_eq!(read("javascript", &on.repeat(20_001)), Err(Refused::TooDeep), "nothing ends it: {on:?}");
    }
    for plain in ["// -\n", "'-'", "\"-\"", "`-`", "'\\'-'"] {
        assert_eq!(read("javascript", &plain.replace('-', &chain(20_001))), Ok(()), "no operators: {plain:?}");
    }
    for open in ["'-\n", "\"\\\"-\n", "`\n-`", "/*-*/"] {
        assert_eq!(read("javascript", &open.replace('-', &chain(20_001))), Err(Refused::TooDeep), "it doesn't end on its line: {open:?}");
    }
}

/// A block that is refused ends only itself.
#[test]
fn a_refused_block_is_plain_and_ends_nothing_else() {
    for (operators, coloured) in [(20_000, true), (20_001, false)] {
        let code = read(language("markdown"), &format!("# a\n```js\nvar b = 1;\n{}\n```\n", "-".repeat(operators))).unwrap();
        assert_eq!((code.symbols.len(), code.spans.iter().any(|span| span.token == Token::Keyword)), (1, coloured));
    }
}

/// Reads until the caller was asked `stop` times, and says how often it was asked.
fn asked(language: Language, text: &str, stop: usize) -> usize {
    let asked = AtomicUsize::new(0);
    let out_of_time = || asked.fetch_add(1, Ordering::Relaxed) + 1 >= stop;
    let result = SYNTAX.read(language, text, &Limits { out_of_time: &out_of_time, ..ROOM });
    assert_eq!(result.err(), (asked.load(Ordering::Relaxed) >= stop).then_some(Refused::OutOfTime));
    asked.into_inner()
}

/// A parse that is stopped halfway leaves a deep stack behind, which Tree-sitter frees by recursion, and it compares
/// two of them the same way. These go deepest among all pieces and thousands of pairs of them.
#[test]
fn the_deepest_texts_do_not_end_the_process() {
    #[rustfmt::skip]
    const DEEPEST: &[(&str, &str)] = &[
        ("c", "+;"), ("cpp", "<-;"), ("javascript", "..a ="), ("objc", "- ;"), ("odin", "[a]("), ("python", "|a::"), ("shell", "|a"), ("typescript", "a=::"), ("zig", "%a="),
    ];
    let every = Language::all().map(|language| (language, "[a]("));
    for (language, piece) in DEEPEST.iter().map(|(name, piece)| (language(name), *piece)).chain(every) {
        let text = repeated(piece, 24 << 10);
        let mut stop = 1;
        while stop < 5000 && asked(language, &text, stop) >= stop {
            stop += 1 + stop / 2;
        }
        // as long as v1 reads, where the stack's fixed part is nothing beside the text's
        let start = Instant::now();
        let result = SYNTAX.read(language, &repeated(piece, 512 << 10), &Limits { out_of_time: &|| start.elapsed() > Duration::from_millis(200), ..ROOM });
        assert!(matches!(result, Ok(_) | Err(Refused::OutOfTime | Refused::TooDeep)), "{}: {:?}", language.name(), result.err());
    }
}

/// Finding the colours takes time that grows with the square of these texts. When only Tree-sitter asked
/// whether to go on, seconds passed between two questions.
#[test]
fn the_caller_is_asked_while_colours_are_found() {
    for (name, piece) in [("yaml", "{"), ("rust", "{")] {
        let text = repeated(piece, 10_000);
        let asked = asked(language(name), &text, usize::MAX);
        assert!(asked > text.len() / 64, "{name}: asked {asked} times for {} bytes", text.len());
    }
}

/// This text is looked through to its end for each of the first characters, and that ends just before the end of the
/// text, so Tree-sitter keeps what it was given and doesn't ask for it again.
#[test]
fn the_caller_is_asked_during_a_long_look_ahead() {
    let text = "\r\n".repeat(8 << 10) + ";";
    let asked = asked(language("odin"), &text, usize::MAX);
    assert!(asked > text.len() / 2, "asked {asked} times for {} bytes", text.len());
}

/// Tree-sitter asks for the rest of a character that a piece of the text ends in, and an empty answer, which is how
/// a stopped parse ends, made it read the memory at address zero.
#[test]
fn a_parse_can_be_stopped_within_long_foreign_words() {
    for lead in ["", "x", "xx", "xxx"] {
        let text = format!("--[[{lead}{}", "\u{1f389}".repeat(20_000));
        let all = asked(language("lua"), &text, usize::MAX);
        for stop in 1..all {
            asked(language("lua"), &text, stop);
        }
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
