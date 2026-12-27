//! `transform` beside a model that shares nothing with it, and examples of it for the web client, which has one of its own
//! (`web/src`). They are in the repository, and the TypeScript tests play them.
//!
//! An example is a text, two batches of that text by two clients with their serials, and the text at the end. That comes out on
//! both sides: whoever has `a` takes `b` moved over `a`, and whoever has `b` takes `a` moved over `b`. At one place the text of
//! the lower serial comes first. If both have one serial, both are the same client's: `a` is in the core's text already, an undo of
//! theirs that comes back, and `b` was typed before they heard of it. Then `a` comes first. The places are bytes of UTF-8, as on
//! the wire.

use std::{fs, path::Path};

use deckhand_protocol::number::Serial;
use serde_json::json;

use super::{
    edit::{self, Edit, transform},
    text::Text,
};

const FILE: &str = "web/tests/edits.cases.json";
const BYTES_MAX: usize = 300_000;
const CASES: usize = 700;

/// What no edit divides: a letter, or a line end.
pub type Unit = &'static str;
/// The same numbers every time (splitmix64).
pub struct Dice(pub u64);
impl Dice {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    pub fn units(&mut self, of: &[Unit], n: usize) -> Vec<Unit> {
        (0..n).map(|_| of[self.below(of.len())]).collect()
    }
}

/// What a batch does to a text, without a single number: what comes before each unit and after the last, and which units go.
#[derive(Debug, Clone, PartialEq)]
pub struct Marks {
    pub put: Vec<Vec<Unit>>,
    pub goes: Vec<bool>,
}
impl Marks {
    /// Each edit: from which unit to which one, and what comes there.
    pub fn of(units: usize, edits: &[(usize, usize, Vec<Unit>)]) -> Self {
        let mut marks = Self { put: vec![vec![]; units + 1], goes: vec![false; units] };
        for (from, to, insert) in edits {
            marks.put[*from].extend(insert);
            marks.goes[*from..*to].fill(true);
        }
        marks
    }
    pub fn after(&self, text: &[Unit]) -> Vec<Unit> {
        let kept = |n: usize| text.get(n).filter(|_| !self.goes[n]);
        (0..=text.len()).flat_map(|n| self.put[n].iter().chain(kept(n)).copied()).collect()
    }
    /// For the text that has `other`.
    pub fn over(&self, other: &Self, first: bool) -> Self {
        let mut out = Self { put: vec![vec![]], goes: vec![] };
        for n in 0..self.put.len() {
            if first {
                out.put.last_mut().unwrap().extend(&self.put[n]);
            }
            other.put[n].iter().for_each(|_| out.unit(false));
            if !first {
                out.put.last_mut().unwrap().extend(&self.put[n]);
            }
            if other.goes.get(n) == Some(&false) {
                out.unit(self.goes[n]);
            }
        }
        out
    }
    fn unit(&mut self, goes: bool) {
        self.goes.push(goes);
        self.put.push(vec![]);
    }
}

/// The same edits with places in bytes.
pub fn in_bytes(text: &[Unit], edits: &[(usize, usize, Vec<Unit>)]) -> Vec<Edit> {
    let place = |unit: usize| text[..unit].concat().len();
    edits.iter().map(|(from, to, insert)| Edit { at: place(*from), delete: place(*to) - place(*from), insert: insert.concat().into() }).collect()
}
pub fn after(text: &str, edits: &[Edit]) -> String {
    let mut out = String::from(text);
    for edit in edits.iter().rev() {
        out.replace_range(edit.at..edit.end(), &edit.insert);
    }
    out
}
fn is_a_batch(text: &str, edits: &[Edit]) -> bool {
    edits.is_sorted_by(|a, b| a.end() <= b.at) && Text::new(text).takes(edits)
}

/// Every batch of one or two edits of a text with so many units.
fn all(units: usize, inserts: [&[Unit]; 2]) -> Vec<Vec<(usize, usize, Vec<Unit>)>> {
    let mut one = vec![];
    for from in 0..=units {
        for to in from..=units {
            one.extend(inserts.iter().filter(|insert| from < to || !insert.is_empty()).map(|insert| (from, to, insert.to_vec())));
        }
    }
    let two = one.iter().flat_map(|a| one.iter().filter(|b| a.1 <= b.0).map(|b| vec![a.clone(), b.clone()]));
    let two: Vec<_> = two.collect();
    one.into_iter().map(|one| vec![one]).chain(two).collect()
}

const TEXT: [Unit; 4] = ["a", "é", "\r\n", "b"];

/// Every two batches of up to two edits, in either order.
#[test]
fn two_batches_come_to_what_the_model_says() {
    let whole = TEXT.concat();
    let made = |inserts| all(TEXT.len(), inserts).into_iter().map(|edits| (Marks::of(TEXT.len(), &edits), in_bytes(&TEXT, &edits))).collect::<Vec<_>>();
    let (ours, theirs) = (made([&[], &["X"]]), made([&[], &["é", "\r\n"]]));
    let (mut cases, mut splits, mut ties, mut overlaps) = (0, 0, 0, 0);
    for (a, a_edits) in &ours {
        for (b, b_edits) in &theirs {
            for a_first in [true, false] {
                let want = a.over(b, a_first).after(&b.after(&TEXT)).concat();
                assert_eq!(b.over(a, !a_first).after(&a.after(&TEXT)).concat(), want, "the model goes both ways");
                let (a_moved, b_moved) = (transform(a_edits, b_edits, a_first), transform(b_edits, a_edits, !a_first));
                for (first, then) in [(b_edits, &a_moved), (a_edits, &b_moved)] {
                    let between = after(&whole, first);
                    assert!(is_a_batch(&between, then), "{first:?}, then {then:?}");
                    assert_eq!(after(&between, then), want, "{first:?}, then {then:?}");
                }
                cases += 1;
                splits += usize::from(a_moved.len() > a_edits.len());
                ties += usize::from(a.put.iter().zip(&b.put).any(|(a, b)| !a.is_empty() && !b.is_empty()));
                overlaps += usize::from(a.goes.iter().zip(&b.goes).any(|(a, b)| *a && *b));
            }
        }
    }
    assert!(cases > 40_000 && splits > 0 && ties > 0 && overlaps > 0, "{cases}: {splits}, {ties}, {overlaps}");
}

/// A key press, a paste, a deletion or several of them, often where the other one is, too.
fn some(dice: &mut Dice, units: &[Unit], text: usize, near: usize) -> Vec<(usize, usize, Vec<Unit>)> {
    let mut edits: Vec<(usize, usize, Vec<Unit>)> = vec![];
    for _ in 0..=dice.below(3) {
        let begin = edits.last().map_or(0, |edit| edit.1);
        let from = if dice.below(2) == 0 { near.max(begin) } else { begin + dice.below(text - begin + 1) };
        let to = if dice.below(2) == 0 { from } else { from + dice.below((text - from).min(5) + 1) };
        let some = usize::from(from == to) + dice.below(3);
        edits.push((from, to, dice.units(units, some)));
    }
    edits
}

#[test]
fn the_web_client_is_tested_by_what_this_transform_does() {
    // (the last ones make one letter with what is before them, and an edit can still be between)
    let units: [Unit; 11] = ["a", "b", " ", "é", "€", "𝄞", "\r\n", "\t", "👩", "\u{200d}", "\u{301}"];
    let (mut dice, mut cases, mut seen) = (Dice(11), vec![], [0; 11]);
    for n in 0..CASES {
        let length = dice.below(12);
        let text = dice.units(&units, length);
        let near = dice.below(text.len() + 1);
        let [a, mut b] = [(); 2].map(|()| some(&mut dice, &units, text.len(), near));
        if n % 10 == 0 {
            b = vec![(0, text.len(), vec![])];
        }
        // Small ones, too: as texts `9` comes after `10`. And real ones, that differ only in the last bits: as a `Number` in JavaScript
        // both are the same.
        let bits = [4, 8, 64][n % 3];
        let mut serial = || Serial::random(dice.next() >> (64 - bits));
        let (mut a_serial, mut b_serial) = (serial(), serial());
        if n % 4 == 0 {
            [a_serial, b_serial] = [1 + n / 4 % 2, 2 - n / 4 % 2].map(|run| Serial::new(2 << 60 | run as u64).unwrap());
        }
        if n % 4 == 2 {
            b_serial = a_serial;
        }
        let a_first = a_serial <= b_serial;
        let (a_marks, b_marks) = (Marks::of(text.len(), &a), Marks::of(text.len(), &b));
        let (a, b, whole) = (in_bytes(&text, &a), in_bytes(&text, &b), text.concat());
        let (a_moved, b_moved) = (transform(&a, &b, a_first), transform(&b, &a, !a_first));
        let end = a_marks.over(&b_marks, a_first).after(&b_marks.after(&text)).concat();
        assert_eq!((after(&after(&whole, &b), &a_moved), after(&after(&whole, &a), &b_moved)), (end.clone(), end.clone()), "{whole:?}, {a:?}, {b:?}");
        let wrong = after(&after(&whole, &b), &transform(&a, &b, !a_first));
        let has = [
            whole.contains('é'),
            whole.contains('𝄞'),
            whole.contains("\r\n"),
            whole.contains('\t'),
            whole.contains("👩\u{200d}") || whole.contains("e\u{301}"),
            a_moved.len() > a.len(),
            wrong != end,
            n % 4 == 0 && wrong != end,
            a_serial == b_serial && wrong != end,
            a_moved.len() < a.len(),
            whole.is_empty(),
        ];
        seen.iter_mut().zip(has).for_each(|(seen, has)| *seen += usize::from(has));
        let side = |serial: Serial, edits: &[Edit]| json!({ "serial": serial, "changes": edit::tell(edits) });
        cases.push(json!({ "text": whole, "a": side(a_serial, &a), "b": side(b_serial, &b), "end": end }).to_string());
    }
    assert!(seen.iter().all(|seen| *seen >= 10), "each kind comes up: {seen:?}");
    let made = format!("[\n{}\n]\n", cases.join(",\n"));
    assert!(made.len() < BYTES_MAX, "{} bytes", made.len());
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if fs::read_to_string(root.join(FILE)).ok().as_deref() != Some(made.as_str()) {
        fs::create_dir_all(root.join("target")).unwrap();
        fs::write(root.join("target/edits.cases.json"), &made).unwrap();
        panic!("{FILE} isn't what `transform` does now. What it does is in target/edits.cases.json: copy that over it, and see whether the web client's own still does the same");
    }
}

pub fn is_a_place(text: &str, at: usize) -> bool {
    text.is_char_boundary(at) && !(text[..at].ends_with('\r') && text[at..].starts_with('\n'))
}
/// The text itself, beside a plain one: its pieces are cut, joined and shared, and nobody sees it.
fn in_pieces(dice: &mut Dice, units: usize, rounds: usize) {
    const UNITS: [Unit; 6] = ["a", " ", "é", "𝄞", "\r\n", "\n"];
    let mut plain = dice.units(&UNITS, units).concat();
    let mut text = Text::new(&plain);
    let mut most = 0;
    for round in 0..rounds {
        let mut edits: Vec<Edit> = vec![];
        for _ in 0..=dice.below(3) {
            let begin = edits.last().map_or(0, Edit::end);
            let mut place = |from: usize, most: usize| (from + dice.below(most.min(plain.len() - from) + 1)..).find(|at| is_a_place(&plain, *at)).unwrap();
            let at = place(begin, plain.len());
            let end = place(at, [0, 4, 100, 20_000][round % 4]);
            let put = [0, 1, 30, 9_000][dice.below(4)];
            edits.push(Edit { at, delete: end - at, insert: dice.units(&UNITS, put).concat().into() });
        }
        assert!(text.takes(&edits), "round {round}");
        let (before, back) = (text.clone(), text.inverse(&edits));
        text = text.after(&edits);
        text.check();
        assert!(edit::len_before(text.len(), &edits) == before.len() && text.after(&back).bytes() == before.bytes(), "round {round}: back again");
        plain = after(&plain, &edits);
        assert!(text.bytes()[..] == *plain.as_bytes(), "round {round}");
        most = most.max(plain.len());
    }
    assert!(most > 50_000, "it has several pieces: {most}");
}
#[test]
fn a_text_in_pieces_is_the_same_text() {
    let mut dice = Dice(3);
    in_pieces(&mut dice, 0, 200);
    in_pieces(&mut dice, 30_000, 200);
}
#[test]
#[ignore = "the same for long: a minute"]
fn a_large_text_in_pieces_is_the_same_text() {
    for seed in 0..20 {
        in_pieces(&mut Dice(seed), 300_000, 1_000);
    }
}

/// Every place of a text, wherever its pieces end.
#[test]
fn an_edit_divides_no_letter_and_no_line_end() {
    let long = "x".repeat(20_000);
    for text in ["aé𝄞\r\nb\n\r".into(), format!("{long}\r\n{long}é{long}\r\n")] {
        let (whole, text) = (text.clone(), Text::new(&text));
        for at in 0..=whole.len() + 1 {
            let good = whole.is_char_boundary(at) && is_a_place(&whole, at);
            let edit = |at: usize, delete: usize| [Edit { at, delete, insert: "".into() }];
            assert_eq!((text.takes(&edit(at, 0)), text.takes(&edit(0, at))), (good, good), "at {at}");
        }
    }
}
