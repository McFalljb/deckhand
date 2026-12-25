use std::fmt::Write as _;

use deckhand_holder_wire::launch::Size;
use deckhand_protocol::text::Wall;
use proptest::{
    prelude::*,
    test_runner::{RngAlgorithm, TestRng, TestRunner},
};

use super::*;
use crate::{
    limits::{PICTURE_FOR_BROWSER_MAX, PICTURE_FOR_MACHINE_MAX, PICTURE_FOR_WINDOW_MAX},
    terminal::{
        look::Look,
        marks::Marks,
        vt::{
            Read,
            tests::{assert_lines, corpus, newest, shown},
        },
    },
};

fn new(size: Size) -> Vt {
    Vt::new(size, &Look::of("deckhand", false)).unwrap()
}
fn feed(vt: &mut Vt, text: &[u8]) {
    text.chunks(64 << 10).for_each(|piece| _ = vt.feed(piece, Read::First, Wall::at(1)));
}
fn taken(vt: &mut Vt, format: SnapshotFormat, most: usize) -> Vec<u8> {
    let mut out = b"before".to_vec();
    draw(vt, format, &mut out, most, PICTURE_FOR_WINDOW_MAX).unwrap();
    assert_eq!(&out[..6], b"before");
    out.split_off(6)
}
fn drawn(vt: &Vt, format: SnapshotFormat, picture: &[u8]) -> Vt {
    if format == SnapshotFormat::Ghostty {
        return Vt::of(picture.to_vec(), vt.size(), Marks::default(), &Look::of("deckhand", false)).unwrap();
    }
    let mut it = new(vt.size());
    feed(&mut it, picture);
    it
}
const SIZE: Size = Size { columns: 80, rows: 24, width: 640, height: 384 };

/// The oldest goes first, and what can be seen never does.
#[test]
pub(crate) fn a_picture_has_its_limit() {
    let mut vt = new(SIZE);
    let mut text = String::new();
    for n in 0..60_000 {
        for part in 0..8 {
            write!(text, "\x1b[38;2;{};{part};3m{n:08} ", n % 256).unwrap();
        }
        text += "\r\n";
    }
    feed(&mut vt, text.as_bytes());
    let mut rows = vec![];
    for (format, most) in
        [(SnapshotFormat::Vt, PICTURE_FOR_BROWSER_MAX), (SnapshotFormat::Vt, PICTURE_FOR_MACHINE_MAX), (SnapshotFormat::Ghostty, 2 << 20), (SnapshotFormat::Ghostty, PICTURE_FOR_WINDOW_MAX)]
    {
        let picture = taken(&mut vt, format, most);
        assert!(picture.len() <= most && picture.len() > most / 4, "{} of {most}", picture.len());
        let it = drawn(&vt, format, &picture);
        assert_eq!(newest(it.terminal(), it.terminal().total_rows()), newest(vt.terminal(), it.terminal().total_rows()));
        rows.push(it.terminal().scrollback_rows());
    }
    assert!(rows[0] > 100 && rows[1] > 4 * rows[0] && rows[3] > 2 * rows[2], "{rows:?}");
    // Rows that are larger further up: there are fewer of them than it looked like, and still many.
    let mut vt = new(SIZE);
    feed(&mut vt, &text.as_bytes()[..4 << 20]);
    feed(&mut vt, "one\r\n".repeat(700).as_bytes());
    let picture = taken(&mut vt, SnapshotFormat::Vt, PICTURE_FOR_BROWSER_MAX);
    let count = drawn(&vt, SnapshotFormat::Vt, &picture).terminal().scrollback_rows();
    assert!(picture.len() <= PICTURE_FOR_BROWSER_MAX && count > 700, "{count}");
    // All of them, if there are only a few.
    for count in [1, 40, 70, 200] {
        let mut vt = new(SIZE);
        feed(&mut vt, "one\r\n".repeat(count + 23).as_bytes());
        let picture = taken(&mut vt, SnapshotFormat::Vt, PICTURE_FOR_BROWSER_MAX);
        assert_eq!(drawn(&vt, SnapshotFormat::Vt, &picture).terminal().scrollback_rows(), count);
    }
    // A screen that is larger than the limit is whole all the same, and has nothing above it.
    let mut wide = new(Size { columns: 1000, rows: 300, width: 0, height: 0 });
    let mut text = String::from("above\r\n");
    for n in 0..300_000 {
        write!(text, "\x1b[38;2;{};{};{}mx", n % 256, n / 256 % 256, n / 65536).unwrap();
    }
    feed(&mut wide, text.as_bytes());
    let picture = taken(&mut wide, SnapshotFormat::Vt, PICTURE_FOR_BROWSER_MAX);
    assert!(picture.len() > PICTURE_FOR_BROWSER_MAX);
    let it = drawn(&wide, SnapshotFormat::Vt, &picture);
    assert_eq!((shown(it.terminal(), 300), it.terminal().scrollback_rows()), (shown(wide.terminal(), 300), 0));
}
/// Then the images, and then all that is above the screen.
#[test]
fn images_go_before_the_last_rows_above_the_screen() {
    let mut vt = new(SIZE);
    let pixels = "A".repeat(4096);
    let mut image = format!("\x1b_Ga=T,f=24,s=512,v=512,i=1,q=2,m=1;{pixels}\x1b\\");
    (0..254).for_each(|_| write!(image, "\x1b_Gm=1;{pixels}\x1b\\").unwrap());
    write!(image, "\x1b_Gm=0;{pixels}\x1b\\").unwrap();
    feed(&mut vt, image.as_bytes());
    let lines: String = (0..200).map(|n| format!("line {n}\r\n")).collect();
    feed(&mut vt, lines.as_bytes());
    let all = taken(&mut vt, SnapshotFormat::Ghostty, PICTURE_FOR_WINDOW_MAX);
    assert!(all.len() > 700_000, "the image is in it: {}", all.len());
    let without = taken(&mut vt, SnapshotFormat::Ghostty, 200_000);
    let it = drawn(&vt, SnapshotFormat::Ghostty, &without);
    assert!(without.len() <= 200_000 && it.terminal().scrollback_rows() > 100);
    assert_eq!(it.terminal().kitty_image_limit(), vt.terminal().kitty_image_limit(), "the next one is shown");
    let screen = taken(&mut vt, SnapshotFormat::Ghostty, without.len() - 1);
    let it = drawn(&vt, SnapshotFormat::Ghostty, &screen);
    assert_eq!((it.terminal().scrollback_rows(), shown(it.terminal(), 24)), (0, shown(vt.terminal(), 24)));
}
/// Two emulators, one drawn from the other's picture in text: they show the same, and what comes next goes on from there, until
/// what the picture lacks shows. Then there is a new one. The window has three sizes: from the start, from `at[0]` on, and from
/// the `then`th piece after the picture on, which is taken at `at[1]`.
fn goes_on(name: &str, text: &[u8], mut at: [usize; 2], more: usize, then: usize, [first, before, after]: [Size; 3]) {
    // (a new size never comes in the middle of a letter: the picture's head)
    let after_letter = |at: usize| at + text[at..].iter().take_while(|byte| !byte.is_ascii()).count();
    at.sort_unstable();
    at[0] = after_letter(at[0]);
    at[1] = at[1].max(at[0]);
    let mut vt = new(first);
    feed(&mut vt, &text[..at[0]]);
    vt.resize(before, Read::First).unwrap();
    feed(&mut vt, &text[at[0]..at[1]]);
    let pictured = |vt: &mut Vt| {
        let picture = taken(vt, SnapshotFormat::Vt, PICTURE_FOR_BROWSER_MAX);
        (drawn(vt, SnapshotFormat::Vt, &picture), Lacks::of(vt, SnapshotFormat::Vt))
    };
    let same = |vt: &Vt, it: &Vt, what: &str| {
        let count = usize::from(vt.terminal().rows());
        assert_lines(&shown(vt.terminal(), count), &shown(it.terminal(), count), &format!("{name} at {at:?}, {what}"));
    };
    let (mut it, mut lacks) = pictured(&mut vt);
    same(&vt, &it, "at first");
    let mut from = at[1];
    for n in 0..more {
        let piece = &text[from..after_letter((from + 100).min(text.len()))];
        from += piece.len();
        if n == then {
            vt.resize(after, Read::First).unwrap();
            it.resize(after, Read::Again).unwrap();
            if !lacks.shows(&vt) {
                same(&vt, &it, "with another size");
            }
        }
        feed(&mut vt, piece);
        feed(&mut it, piece);
        if lacks.shows(&vt) {
            (it, lacks) = pictured(&mut vt);
        }
    }
    same(&vt, &it, "at the end");
}
fn cells(columns: u16, rows: u16) -> Size {
    Size { columns, rows, width: 0, height: 0 }
}
/// Real programs, cut anywhere, and any sizes.
#[test]
fn a_picture_in_text_goes_on_as_the_terminal_does() {
    goes_on_for(TestRunner::new_with_rng(cases(400), TestRng::deterministic_rng(RngAlgorithm::ChaCha)));
}
#[test]
#[ignore = "other ones each time, for long: some minutes in a release build"]
fn a_picture_in_text_goes_on_for_long() {
    goes_on_for(TestRunner::new(cases(50_000)));
}
fn cases(count: u32) -> ProptestConfig {
    ProptestConfig { failure_persistence: None, ..ProptestConfig::with_cases(count) }
}
fn goes_on_for(mut runner: TestRunner) {
    let corpus = corpus().into_iter().filter(|(name, _)| !matches!(*name, "state" | "status" | "broken"));
    let corpus: Vec<_> = corpus.map(|(name, text)| (name, without_prompts(&text))).collect();
    let size = || (5..120u16, 2..40u16).prop_map(|(columns, rows)| cells(columns, rows));
    let any = (0..corpus.len(), any::<[prop::sample::Index; 2]>(), 0..40usize, (1..40usize, [size(), size(), size()]));
    runner
        .run(&any, |(which, at, more, (then, sizes))| {
            let (name, text) = &corpus[which];
            goes_on(name, text, at.map(|at| at.index(text.len())), more, then, sizes);
            Ok(())
        })
        .unwrap_or_else(|why| panic!("{why}"));
}
/// Without the marks of a shell's prompts, which a picture in text doesn't have: its head.
fn without_prompts(text: &[u8]) -> Vec<u8> {
    const MARK: &[u8] = b"\x1b]133;";
    let (mut out, mut rest) = (vec![], text);
    while let Some(at) = rest.windows(MARK.len()).position(|it| it == MARK) {
        out.extend_from_slice(&rest[..at]);
        let end = rest[at..].iter().position(|byte| *byte == b'\x07').expect("a mark ends with that here");
        rest = &rest[at + end + 1..];
    }
    out.extend_from_slice(rest);
    out
}
/// What the long run has found, as small as it gets.
#[test]
fn rows_that_only_seem_to_be_one_line_are_drawn_as_they_stand() {
    let lines = "one\r\n".repeat(30);
    for (name, text, sizes) in [
        ("tabs in a narrow window", "\t\ttabs\r\n", [(40, 10), (16, 2), (5, 2)]),
        ("a wide letter that found no room", "\x1b[44G\u{1f600}\u{1f600}", [(44, 6), (44, 6), (30, 6)]),
        ("another in the place of a wide one that found no room", "a\x1b[44G\u{1f600}\x1b[2;1Hab", [(44, 6), (44, 6), (30, 6)]),
        ("a background that wrapped in the middle of the screen", &format!("{lines}\x1b[H\x1b[2J\x1b[41mred, {}", "and more ".repeat(6)), [(44, 6), (44, 6), (30, 6)]),
        ("a background that wrapped with a new size", &format!("{lines}\x1b[41mred, {}\x1b[0m\r\n", "and more ".repeat(4)), [(44, 6), (30, 6), (18, 12)]),
    ] {
        goes_on(name, text.as_bytes(), [text.len(); 2], 3, 1, sizes.map(|(columns, rows)| cells(columns, rows)));
    }
}
/// Also while a program has a screen of its own, however it went there. And that row stays when the window gets smaller.
#[test]
fn a_cursor_that_was_put_away_comes_back_where_it_was() {
    const BELOW: &str = "\x1b[20;30H";
    for (text, then) in [
        (format!("{BELOW}\x1b7\x1b[?1049h\x1b[?1049l\x1b[5;5H\x1b7\x1b[2;2H\x1b[31mtwo"), "\x1b8\x1b[0mthree"),
        (format!("\x1b[?1049h{BELOW}\x1b7\x1b[Hown"), "\x1b8three"),
        (format!("\x1b[?1049h{BELOW}\x1b[?1049h\x1b[Hown, and there twice"), "\x1b8three"),
        (format!("\x1b[?1047h{BELOW}\x1b7\x1b[Hown"), "\x1b8three"),
        (format!("\x1b[?47h{BELOW}\x1b7\x1b[Hown"), "\x1b8three"),
        (format!("{BELOW}\x1b[?1049h\x1b[Hown, and none there"), "\x1b8three"),
    ] {
        for smaller in [false, true] {
            let mut vt = new(SIZE);
            feed(&mut vt, text.as_bytes());
            let picture = taken(&mut vt, SnapshotFormat::Vt, PICTURE_FOR_BROWSER_MAX);
            let mut it = drawn(&vt, SnapshotFormat::Vt, &picture);
            assert_lines(&shown(vt.terminal(), 24), &shown(it.terminal(), 24), &format!("{text:?}, at first"));
            for vt in [&mut vt, &mut it] {
                if smaller {
                    let _ = vt.resize(cells(80, 6), Read::Again).unwrap();
                }
                feed(vt, then.as_bytes());
            }
            assert_lines(&shown(vt.terminal(), 24), &shown(it.terminal(), 24), &format!("{text:?}, and then, smaller: {smaller}"));
        }
    }
}
#[test]
fn there_is_none_in_the_middle_of_something_too_long() {
    let mut vt = new(SIZE);
    feed(&mut vt, b"\x1b_G");
    feed(&mut vt, &vec![b'A'; CONTINUATION_MAX + 1]);
    for format in [SnapshotFormat::Ghostty, SnapshotFormat::Vt] {
        assert!(draw(&mut vt, format, &mut vec![], PICTURE_FOR_WINDOW_MAX, PICTURE_FOR_WINDOW_MAX).is_err());
    }
}
