//! What v1 gave for the same texts (tests/v1/README.md).

use std::fmt::Write;

use crate::common::{read, samples};
use deckhand_syntax::{Code, Language};

/// Lines that are meant to differ: the sample, v1's line, ours. "" is no such line.
const MEANT: &[(&str, &str, &str)] = &[
    ("cpp", "", "32-32 0 fn ref"),
    ("dockerfile", "2-2 0 struct VERSION", "2-2 0 const VERSION"),
    ("dockerfile", "", "5-5 0 const PATH"),
    ("dockerfile", "", "5-5 0 const LIMIT"),
    ("dockerfile", "17-17 0 struct TARGET", "17-17 0 const TARGET"),
    // as v1's window had them
    ("ini", "4-6 0 key [*.{js,ts}]", "4-6 0 key *.{js,ts}"),
    ("ini", "8-10 0 key [remote \"origin\"]", "8-10 0 key remote \"origin\""),
    ("rust", "", "13-13 0 struct Bits"),
    ("rust", "41-41 1 method helper", "41-41 1 fn helper"),
    ("rust", "42-42 2 method inner", "42-42 2 fn inner"),
];

#[test]
fn every_sample_reads_as_in_v1() {
    let samples = samples();
    let (mut wrong, mut meant) = (String::new(), 0);
    for (sample, text) in &samples {
        let v1 = std::fs::read_to_string(format!("{}/tests/v1/{sample}.v1", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let language = Language::from_name(sample.split('.').next().unwrap()).unwrap();
        let code = read(language, text).unwrap();
        for (v1, ours) in differences(&v1, &show(&code, text)) {
            if MEANT.contains(&(sample, &v1, &ours)) {
                meant += 1;
            } else {
                writeln!(wrong, "    ({sample:?}, {v1:?}, {ours:?}),").unwrap();
            }
        }
    }
    assert!(wrong.is_empty(), "not as in v1:\n{wrong}");
    assert_eq!(meant, MEANT.len(), "a difference in the list is gone");
    let missing: Vec<&str> = Language::all().map(Language::name).filter(|name| !samples.iter().any(|sample| sample.0 == *name)).collect();
    assert!(missing.is_empty(), "no sample for {missing:?}");
}

/// In the form of the program that wrote the `.v1` files.
fn show(code: &Code, text: &str) -> String {
    let mut out = String::new();
    for span in &code.spans {
        let words = text[span.start as usize..span.end as usize].replace('\n', "\\n");
        writeln!(out, "{}..{} {:?} {words}", span.start, span.end, span.token).unwrap();
    }
    out.push_str("outline\n");
    for symbol in &code.symbols {
        writeln!(out, "{}-{} {} {} {}", symbol.line, symbol.end_line, symbol.depth, symbol.kind.label(), symbol.name).unwrap();
    }
    out
}

/// Pairs of differing lines; a line only one side has is beside "". Both sides are in the order of the text.
fn differences(v1: &str, ours: &str) -> Vec<(String, String)> {
    let place = |line: &str| line.split(['.', '-']).next().and_then(|n| n.parse().ok()).unwrap_or(u32::MAX);
    let mut pairs = Vec::new();
    for (v1, ours) in v1.split("outline\n").zip(ours.split("outline\n")) {
        let (mut a, mut b) = (v1.lines().peekable(), ours.lines().peekable());
        while a.peek().is_some() || b.peek().is_some() {
            let (x, y) = (a.peek().map_or(u32::MAX, |line| place(line)), b.peek().map_or(u32::MAX, |line| place(line)));
            let old = if x <= y { a.next().unwrap_or_default() } else { "" };
            let new = if y <= x { b.next().unwrap_or_default() } else { "" };
            if old != new {
                pairs.push((old.to_owned(), new.to_owned()));
            }
        }
    }
    pairs
}
