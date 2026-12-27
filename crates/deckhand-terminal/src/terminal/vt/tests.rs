//! Programs' real output and some made up, cut in every way: always the same screen and the same answers.

use std::fmt::Write as _;

use ghostty_sys::{PointSpace, Screen, Style, Wide};
use proptest::prelude::*;

use super::*;

mod harm;

const SIZE: Size = Size { columns: 80, rows: 24, width: 640, height: 384 };
fn now() -> Wall {
    Wall::at(1)
}
fn new() -> Vt {
    Vt::new(SIZE, &Look::of("deckhand", false)).unwrap()
}
/// In the holder's pieces. What the program is answered.
fn read(vt: &mut Vt, bytes: &[u8], read: Read) -> Vec<u8> {
    let answers = bytes.chunks(PIECE_MAX).flat_map(|piece| vt.feed(piece, read, now()).answers).collect();
    vt.check();
    answers
}
fn ask(vt: &mut Vt, bytes: &[u8]) -> String {
    String::from_utf8(read(vt, bytes, Read::First)).unwrap()
}
fn picture(vt: &Vt) -> Vec<u8> {
    vt.terminal().snapshot().unwrap()
}
/// As after a restart: from a picture, and then it is told the size of now.
fn back(vt: &Vt) -> Vt {
    let mut back = Vt::of(picture(vt), vt.size(), vt.marks().clone(), &Look::of("deckhand", false)).unwrap();
    assert_eq!(back.resize(vt.size(), Read::First).unwrap(), b"");
    back
}

// ---- the same screen

/// All that can be read of a terminal, a line for each thing, to compare two by. (Pictures of two that show the same may differ.)
pub(in crate::terminal) fn screen(terminal: &Terminal) -> String {
    let (all, gone) = (terminal.total_rows(), terminal.scrollback_rows());
    format!("{all} rows, {gone} of them gone by, {}", newest(terminal, usize::MAX))
}
/// The same with so many rows at most, the last ones.
pub(in crate::terminal) fn newest(it: &Terminal, count: usize) -> String {
    let mut all = all(it, count, true);
    if it.active_screen() == Screen::Alternate {
        let mut copy = copy(it);
        copy.write(b"\x18\x1b[?1049l\x1b[?1047l\x1b[?47l");
        assert_eq!(copy.active_screen(), Screen::Primary);
        writeln!(all, "behind it").unwrap();
        rows(&copy, count, true, &mut all);
    }
    all
}
/// The same without what no text can say: `picture`.
pub(in crate::terminal) fn shown(it: &Terminal, count: usize) -> String {
    all(it, count, false)
}
/// `count` rows starting at `first` from the top of scrollback (exact).
pub(in crate::terminal) fn slice(it: &Terminal, first: usize, count: usize) -> String {
    let mut out = String::new();
    let end = (first + count).min(it.total_rows());
    for y in first..end {
        for x in 0..it.cols() {
            let cell = it.cell(PointSpace::Screen, ghostty_sys::Point::new(x, y as u32)).unwrap();
            if x == 0 {
                write!(out, "\n{} {}: ", y - first, cell.row_prompt()).unwrap();
            }
            cell.push_grapheme(&mut out);
        }
    }
    out
}
fn all(it: &Terminal, count: usize, exact: bool) -> String {
    let mut all = String::new();
    let modes =
        [1, 3, 4, 5, 6, 7, 8, 9, 12, 25, 40, 45, 47, 66, 67, 69, 1000, 1002, 1003, 1004, 1005, 1006, 1007, 1015, 1016, 1035, 1036, 1039, 1045, 1047, 1048, 1049, 2004, 2026, 2027, 2031, 2048, 5522];
    writeln!(all, "{it:?}, {:?}, {:?}", it.pixel_size(), it.active_screen()).unwrap();
    writeln!(all, "cursor {:?}, shown: {}, wraps next: {}, writes {:?}", it.cursor(), it.cursor_visible(), it.cursor_pending_wrap(), it.pen()).unwrap();
    writeln!(all, "modes {:?} {:?}", modes.map(|mode| it.dec_mode(mode)), [2, 4, 12, 20].map(|mode| it.ansi_mode(mode))).unwrap();
    writeln!(all, "keys {}, mouse: {}, title {:?}, folder {:?}, inside {:?}", it.kitty_keyboard_flags(), it.mouse_tracking(), it.title(), it.pwd(), it.continuation()).unwrap();
    writeln!(all, "colours {:?} {:?} {:?} {:?}", it.foreground(), it.background(), it.cursor_color(), it.palette()).unwrap();
    rows(it, count, exact, &mut all);
    // two things can be read only of one that may be changed
    let mut copy = copy(it);
    let mut drawn = RenderState::new().unwrap();
    drawn.update(&mut copy).unwrap();
    writeln!(all, "{:?}, blinks: {}", drawn.cursor().shape, drawn.cursor().blinking).unwrap();
    all
}
fn rows(it: &Terminal, count: usize, exact: bool, all: &mut String) {
    // A row that ends before the last column wraps into none. After a screen that wraps nothing anew was narrow and is wide again
    // the library still says so of some, if there was room for the wide one, and of a restored screen there isn't.
    let is_full = |it: &Terminal, y| {
        let last = it.cell(PointSpace::Screen, ghostty_sys::Point::new(it.cols() - 1, y)).unwrap();
        let mut text = String::new();
        last.push_grapheme(&mut text);
        !text.is_empty() || last.wide() != Default::default()
    };
    for up in (1..=it.total_rows().min(count)).rev() {
        let y = (it.total_rows() - up) as u32;
        for x in 0..it.cols() {
            let cell = it.cell(PointSpace::Screen, ghostty_sys::Point::new(x, y)).unwrap();
            if x == 0 {
                // (not `row_continues`: on a new size the library forgets that of some rows, and the row above says it, too)
                // (nor is a program's own screen ever wrapped anew, and what a row there says of it depends on that room, too)
                let wraps = cell.row_wraps() && it.active_screen() == Screen::Primary && is_full(it, y);
                let row = if exact { (wraps, cell.row_prompt()) } else { Default::default() };
                write!(all, "\n{up} {} {}: ", row.0, row.1).unwrap();
            }
            let before = all.len();
            cell.push_grapheme(all);
            if !exact && all.len() == before {
                all.push(' '); // (an empty cell looks like one with a space, and as text it is one)
            }
            let marks = if exact { (cell.protected(), cell.semantic()) } else { Default::default() };
            let mut more = (cell.wide(), cell.style(), cell.hyperlink(), marks);
            if !exact && all.ends_with(' ') {
                let Style { bg, inverse, strikethrough, overline, underline, .. } = more.1;
                if more.0 == Wide::SpacerHead {
                    (more.0, more.1) = Default::default(); // (`picture` says why)
                } else if !(inverse || strikethrough || overline || underline != Default::default()) {
                    more.1 = Style { bg, ..Style::default() };
                }
            }
            if more != Default::default() {
                write!(all, "{more:?}").unwrap();
            }
        }
        if !exact {
            all.truncate(all.trim_end_matches(' ').len());
        }
    }
    all.push('\n');
}
/// That two texts of these are the same, and else where they first differ.
#[track_caller]
pub(in crate::terminal) fn assert_lines(one: &str, other: &str, what: &str) {
    let differs = one.lines().zip(other.lines()).find(|(one, other)| one != other);
    assert!(differs.is_none(), "{what}:\n{}\n{}", differs.unwrap().0, differs.unwrap().1);
    assert_eq!(one.len(), other.len(), "{what}");
}
/// One like it, by way of a picture.
fn copy(terminal: &Terminal) -> Terminal {
    let mut copy = Terminal::restore(terminal.snapshot().unwrap(), CONTINUATION_MAX).unwrap();
    while copy.restore_history().unwrap() {}
    copy
}
/// The only thing that the library's picture loses: that the next character wraps, while the cursor waits for one at a right
/// margin inside the screen. (Hardly any program sets one.) It would overwrite the last one of its line instead.
fn a_picture_loses(terminal: &Terminal) -> bool {
    terminal.cursor_pending_wrap() && terminal.cursor().x + 1 < terminal.cols()
}
#[track_caller]
fn assert_same(one: &Terminal, other: &Terminal, what: &str) {
    if one.snapshot().unwrap() == other.snapshot().unwrap() {
        return;
    }
    let (mut one, mut other) = (copy(one), copy(other));
    // what shows only when it is used: the saved cursor, margins, tab stops, the other alphabet
    for used in ["", "\x18Pqx\tT\tT\x1b8R\x1b[999;1HA\n\n\nB\x1bMC\x1b[1;1HD\x1b[5SE\x1b[2TF", "\x1b[?1049l\x1b[?47lQ\x1b8S\x1b[999;999HZ"] {
        one.write(used.as_bytes());
        other.write(used.as_bytes());
        let (one, other) = (screen(&one), screen(&other));
        if let Some((one, other)) = one.lines().zip(other.lines()).find(|(one, other)| one != other) {
            panic!("{what}, after {used:?}:\n{one}\n{other}");
        }
        assert_eq!(one.len(), other.len(), "{what}");
    }
}

// ---- what programs print

/// One question of each kind that the library answers, with the answers of a dark `deckhand`. (What it can answer is read in its
/// source: each call of `writePty` in stream_terminal.zig. Those that a callback of ours would have to say are silent.)
const ASKED: &[(&str, &str)] = &[
    ("\x1b[c", "\x1b[?62;22c"),
    ("\x1b[>c", "\x1b[>1;0;0c"),
    ("\x1b[5n", "\x1b[0n"),
    ("\x1b[3;7H\x1b[6n", "\x1b[3;7R"),
    ("\x1b[?u", "\x1b[?0u"),
    ("\x1b[>5u\x1b[?u", "\x1b[?5u"),
    ("\x1b[?2004$p", "\x1b[?2004;2$y"),
    ("\x1b[?2004h\x1b[?2004$p", "\x1b[?2004;1$y"),
    ("\x1b]10;?\x07", "\x1b]10;rgb:dddd/e3e3/ecec\x07"),
    ("\x1b]11;?\x1b\\", "\x1b]11;rgb:1111/1414/1919\x1b\\"),
    ("\x1b]12;?\x07", "\x1b]12;rgb:e6e6/ebeb/f3f3\x07"),
    ("\x1b]4;1;?\x07", "\x1b]4;1;rgb:e5e5/7373/7a7a\x07"),
    ("\x1b[?996n", "\x1b[?997;1n"),
    ("\x1b[14t", "\x1b[4;384;640t"),
    ("\x1b[16t", "\x1b[6;16;8t"),
    ("\x1b[18t", "\x1b[8;24;80t"),
    ("\x1b[19t", "\x1b[9;24;80t"),
    ("\x1b[=c", "\x1bP!|00000000\x1b\\"),
    ("\x1b[?6n", "\x1b[?1;1;1R"),
    ("\x1b[?998n", "\x1b[?999;1n"),
    ("\x1b[4$p", "\x1b[4;2$y"),
    ("\x1b[?65535$p", "\x1b[?65535;0$y"),
    ("\x1b[>q", "\x1bP>|libghostty\x1b\\"),
    ("\x1bP$qm\x1b\\", "\x1bP1$r0m\x1b\\"),
    ("\x1bP$q q\x1b\\", "\x1bP1$r2 q\x1b\\"),
    ("\x1bP$qr\x1b\\", "\x1bP1$r1;24r\x1b\\"),
    ("\x1bP$qZq\x1b\\", "\x1bP0$r\x1b\\"),
    ("\x1bP+q5463;5A71\x1b\\", "\x1bP1+r5463\x1b\\"),
    ("\x1b]21;foreground=?;1=?;Zq=?\x07", "\x1b]21;foreground=rgb:dd/e3/ec;1=rgb:e5/73/7a\x07"),
    ("\x1b]7501;?\x07", "\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth\x07"),
    ("\x1b]5522;type=read:id=Zq;Lg==\x07", "\x1b]5522;type=read:status=EPERM:id=Zq\x07"),
    ("\x1b]72;t=q:i=5\x07", "\x1b]72;t=q:i=5\x07"),
    ("\x1b]72;t=r:x=7\x07", "\x1b]72;t=R:x=7:m=0;ENOENT:no drop data available\x07"),
    ("\x1b_Gi=31,s=1,v=1,a=q,f=24;AAAA\x1b\\", "\x1b_Gi=31;OK\x1b\\"),
    ("\x1b_Ga=p,i=9\x1b\\", "\x1b_Gi=9;ENOENT: image not found\x1b\\"),
    ("\x1b_25a1;s\x1b\\", "\x1b_25a1;s;fmt=glyf\x1b\\"),
    ("\x1b_25a1;q;cp=5a71\x1b\\", "\x1b_25a1;q;cp=5a71;status=\x1b\\"),
];
/// The question that brings the most for its length: how a style is set, as a terminfo entry says it.
const LONGEST: (&str, usize) = ("736772;", 204);

pub(in crate::terminal) fn corpus() -> Vec<(&'static str, Vec<u8>)> {
    let made = |texts: &[&str]| texts.concat().into_bytes();
    let mut unicode = String::new();
    let mut links = String::new();
    let mut wraps = String::new();
    for n in 0..30 {
        write!(unicode, "日本語 中文 한국어 👨‍👩‍👧 🇯🇵 👍🏽 ❤️ e\u{301} \x1b[3{}m{n}\x1b[0m\r\n", n % 8).unwrap();
        write!(links, "see \x1b]8;id=l{n};https://example.com/{n}\x1b\\link\x1b]8;;\x1b\\ \x1b]8;;file:///tmp/f{n}\x07\x1b[4mfile\x1b[24m\x1b]8;;\x07\r\n").unwrap();
        write!(wraps, "\x1b[3{}mline {n} \x1b[0m{}\r\n", n % 8, "text that wraps ".repeat(1 + n % 12)).unwrap();
    }
    let state = [
        "shell\r\n\x1b]7;file://host/tmp/proj\x1b\\\x1b]4;1;rgb:12/34/56\x1b\\\x1b]10;rgb:ee/dd/cc\x1b\\\x1b]12;rgb:ff/00/ff\x1b\\",
        "\x1b[3g\x1b[1;5H\x1bH\x1b[1;13H\x1bH\x1b[H\tA\tB\r\n\x1b(0lqqk\x1b(B\r\n\x1b)0\x0elqk\x0f SO/SI\r\n",
        "\x1b[1\"qprotected\x1b[0\"q not\r\n\x1b[?69h\x1b[5;60s\x1b[5;20r\x1b[?7l\x1b[6;55Hno autowrap past the margin\x1b[?7h",
        "\x1b[?45h\x1b[?1004h\x1b[?2031h\x1b[>1u\x1b[>4;2m\x1b[20h\x1b[?5h\x1b[?12h\x1b]133;A\x1b\\$ \x1b]133;B\x1b\\ls\x1b]133;C\x1b\\",
        "\x1b[1;3;38;5;208m\x1b[10;8H\x1b7\x1b[15;30H\x1b[0;48;5;22m\x1b[24;80HX\x1b[?1049h\x1b[2J\x1b[4 qin front",
    ];
    vec![
        ("ls", include_bytes!("../../../../../tests/vt-corpus/ls.bin").to_vec()),
        ("vim", include_bytes!("../../../../../tests/vt-corpus/programs/vim.bin").to_vec()),
        ("less", include_bytes!("../../../../../tests/vt-corpus/programs/less.bin").to_vec()),
        ("top", include_bytes!("../../../../../tests/vt-corpus/programs/top.bin").to_vec()),
        ("zsh", include_bytes!("../../../../../tests/vt-corpus/programs/zsh.bin").to_vec()),
        ("unicode", made(&[&unicode, "\x1b[5;40H漢字\x1b[8;79H😀😀"])),
        ("links", made(&[&links, "\x1b]8;;https://open.example/\x1b\\open"])),
        ("wraps", made(&[&wraps, "$ "])),
        ("state", made(&state)),
        ("questions", ASKED.iter().map(|(asked, _)| *asked).collect::<String>().into_bytes()),
        (
            "status",
            made(&[
                "\x1b]133;A\x07$ \x1b]133;B\x07make\r\n\x1b]133;C\x07\x1b]7501;?\x07",
                "\x1b]7501;state=blocked:kind=auth:id=a/b:app=make:msg=8J+YgA==\x1b\\",
                "\x1b]2;a title 日本\x07\x1b_Ga=T,f=24,s=1,v=1,i=7;AAAA\x1b\\\x1b[?2048h",
            ]),
        ),
        ("broken", b"\xff\xe6\x97\x1b[31mred\x1b\x1b[\x18m\x1b]2;never ends\x1b[1mbold \xf0\x9f\x98 \x1b[999999999999999999m\x1b[;;;;H\x1bP1$rno\x9c\x1b\\ \x1b]4;1".to_vec()),
    ]
}

/// Feeds a text in pieces, and says what the program was answered. `through`: before this piece it goes through a picture.
/// Memory is given back after each piece that ends at ground, and never of a text in one.
fn feed(vt: &mut Vt, text: &[u8], pieces: &[usize], through: Option<usize>) -> Vec<u8> {
    let (mut rest, mut answers) = (text, Vec::new());
    for at in 0.. {
        if through == Some(at) && !a_picture_loses(vt.terminal()) {
            *vt = back(vt);
        }
        if !pieces.is_empty() {
            vt.untrimmed = TRIM_EVERY;
        }
        let (piece, after) = rest.split_at(*pieces.get(at).unwrap_or(&PIECE_MAX).min(&rest.len()));
        answers.extend(vt.feed(piece, Read::First, now()).answers);
        rest = after;
        if rest.is_empty() && through.is_none_or(|through| at >= through) {
            break;
        }
    }
    answers
}
/// In as few pieces as there can be.
fn whole(text: &[u8]) -> (Vt, Vec<u8>) {
    let mut vt = new();
    let answers = feed(&mut vt, text, &[], None);
    (vt, answers)
}
fn assert_cut(name: &str, text: &[u8], (uncut, answered): &(Vt, Vec<u8>), pieces: &[usize], through: Option<usize>) {
    let mut vt = new();
    let what = || format!("{name}, cut into {pieces:?}, a picture before {through:?}");
    assert_eq!(feed(&mut vt, text, pieces, through), *answered, "{}", what());
    assert_eq!(vt.marks(), uncut.marks(), "{}", what());
    assert_same(vt.terminal(), uncut.terminal(), &what());
    vt.check();
}

#[test]
fn a_text_byte_by_byte_and_cut_once_is_the_same() {
    for (name, text) in corpus() {
        let uncut = whole(&text);
        assert_cut(name, &text, &uncut, &vec![1; text.len()], None);
        (0..text.len().min(100)).for_each(|cut| assert_cut(name, &text, &uncut, &[cut], None));
    }
}
#[test]
#[ignore = "the same for long: at as many bytes as a minute allows, others each time"]
fn a_text_cut_at_every_byte_is_the_same() {
    let (began, start) = (std::time::Instant::now(), anywhere());
    std::thread::scope(|threads| {
        for (name, text) in corpus() {
            threads.spawn(move || {
                let uncut = whole(&text);
                let long = text.len().min(64 << 10);
                // (a prime, so that they lie everywhere, and each comes once)
                let cuts = (0..long).map(|n| (start + n * 65_537) % long);
                cuts.enumerate().take_while(|(n, _)| *n == 0 || began.elapsed().as_secs() < 55).for_each(|(_, cut)| assert_cut(name, &text, &uncut, &[cut], None));
            });
        }
    });
}
/// Where a long test begins this time. (What goes wrong says itself at which byte.)
fn anywhere() -> usize {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_micros() as usize
}
/// Takes a picture after each byte, or after `every` so many from `start` on. How many of them lost something that they may lose.
fn pictures(text: &[u8], every: usize, start: usize) -> usize {
    let mut vt = new();
    let lose = text.iter().enumerate().filter(|(at, byte)| {
        let _ = vt.feed(&[**byte], Read::First, now());
        if !(at + start).is_multiple_of(every) {
            return false;
        }
        let copy = copy(vt.terminal());
        let same = copy.snapshot().unwrap() == vt.terminal().snapshot().unwrap() || screen(&copy) == screen(vt.terminal());
        assert_ne!(same, a_picture_loses(vt.terminal()), "after byte {at}, {:?}", String::from_utf8_lossy(&text[at.saturating_sub(20)..=*at]));
        !same
    });
    lose.count()
}
#[test]
fn a_picture_after_any_byte_is_the_same() {
    let lost: usize = corpus().iter().map(|(_, text)| pictures(&text[..text.len().min(400)], 1, 0)).sum();
    assert!(lost > 0, "if the library doesn't lose it any more, `a_picture_loses` can go");
}
#[test]
#[ignore = "the same for long: a minute, and of the long texts others each time"]
fn a_picture_after_every_byte_is_the_same() {
    let start = anywhere();
    std::thread::scope(|threads| {
        for (_, text) in corpus() {
            threads.spawn(move || pictures(&text[..text.len().min(64 << 10)], if text.len() > 8_000 { 10 } else { 1 }, start));
        }
    });
}
/// Also if it goes through a picture in between, in the middle of whatever it is.
#[test]
fn a_text_in_any_pieces_is_the_same() {
    let corpus: Vec<_> = corpus().into_iter().map(|(name, text)| (name, whole(&text), text)).collect();
    let piece = prop_oneof![1..4usize, 1..64usize, 1..4096usize, 1..40_000usize];
    let any = (0..corpus.len(), prop::collection::vec(piece, 1..40), prop::option::of(0..40usize));
    proptest!(ProptestConfig { failure_persistence: None, ..ProptestConfig::with_cases(80) }, |((which, pieces, through) in any)| {
        let (name, uncut, text) = &corpus[which];
        assert_cut(name, text, uncut, &pieces, through.filter(|through| *through <= pieces.len()));
    });
}
/// A new size counts from the byte that it comes after, also in the middle of a sequence and for one that was restored.
#[test]
fn a_text_with_new_sizes_is_the_same() {
    let corpus = corpus();
    let size = (2..160u16, 1..60u16).prop_map(|(columns, rows)| Size { columns, rows, width: columns * 9, height: rows * 18 });
    let any = (0..corpus.len(), any::<prop::sample::Index>(), size, prop::collection::vec(1..4096usize, 1..20), prop::option::of(0..10usize));
    proptest!(ProptestConfig { failure_persistence: None, ..ProptestConfig::with_cases(50) }, |((which, at, size, pieces, through) in any)| {
        let (name, text) = &corpus[which];
        let (before, after) = text.split_at(at.index(text.len()));
        let play = |pieces: &[usize], through| {
            let mut vt = new();
            let mut answers = feed(&mut vt, before, pieces, through);
            answers.extend(vt.resize(size, Read::First).unwrap());
            answers.extend(feed(&mut vt, after, pieces, None));
            answers.extend(vt.resize(SIZE, Read::First).unwrap());
            (vt, answers)
        };
        let ((whole, answers), (cut, others)) = (play(&[], None), play(&pieces, through));
        assert_eq!(answers, others, "{name}");
        assert_same(cut.terminal(), whole.terminal(), name);
    });
}

// ---- answers

#[test]
fn a_program_is_answered_what_it_asks() {
    for (asked, answer) in ASKED {
        assert_eq!(ask(&mut new(), asked.as_bytes()), *answer, "{asked:?}");
    }
    let mut vt = new();
    // nobody reads the user's clipboard or a title that somebody else chose, and there is no other machine to name
    for asked in ["\x1b]52;c;?\x07", "\x1b[21t", "\x05"] {
        assert_eq!(ask(&mut vt, asked.as_bytes()), "", "{asked:?}");
    }
}
/// A core that comes after another reads again what that one had been sent, up to some byte. Whatever was asked before is
/// answered or lost, and the rest is answered once, also if its question began before.
#[test]
fn what_is_read_again_isnt_answered_again() {
    for (name, text) in corpus() {
        let (uncut, answered) = whole(&text);
        for seen in (0..=text.len()).step_by(1 + text.len() / 100) {
            let before = read(&mut new(), &text[..seen], Read::First);
            let mut vt = new();
            assert_eq!(read(&mut vt, &text[..seen], Read::Again), b"", "{name} {seen}");
            let after = read(&mut vt, &text[seen..], Read::First);
            assert_eq!([before, after].concat(), answered, "{name}, seen up to {seen}");
            assert_eq!(vt.marks(), uncut.marks());
            assert_same(vt.terminal(), uncut.terminal(), name);
        }
    }
}
/// Nothing is left out, however much was asked at once. What bounds it is what was read.
#[test]
fn all_that_was_asked_is_answered() {
    let text = b"\x1b]7501;?\x07".repeat(1200);
    let uncut = whole(&text);
    assert_eq!(uncut.1.len(), 1200 * 79);
    for piece in [1, 7, 4096, 7470] {
        assert_cut("1200 questions", &text, &uncut, &vec![piece; text.len() / piece], None);
    }
    // no kind brings more for each byte than the one that is known to
    let most = |asked: usize, answered: usize| assert!(answered * LONGEST.0.len() <= LONGEST.1 * asked, "{answered} bytes for {asked}");
    for (asked, _) in ASKED {
        let many = asked.repeat(PIECE_MAX / asked.len());
        most(many.len(), read(&mut new(), many.as_bytes(), Read::First).len());
    }
    // and the library collects 1 MiB of those before it answers
    let mut vt = new();
    ask(&mut vt, b"\x1bP+q");
    let list = LONGEST.0.repeat((1 << 20) / LONGEST.0.len());
    assert_eq!(ask(&mut vt, list.as_bytes()), "");
    let answers = ask(&mut vt, b"\x1b\\");
    assert_eq!(answers.len(), (1 << 20) / LONGEST.0.len() * LONGEST.1);
    most(list.len(), answers.len());
}
#[test]
fn a_size_is_told_where_it_is_known() {
    let mut vt = new();
    let wide = Size { columns: 100, rows: 30, width: 1850, height: 1110 };
    assert_eq!(vt.resize(wide, Read::First).unwrap(), b"", "it didn't ask");
    assert_eq!(ask(&mut vt, b"\x1b[?2048h\x1b[16t"), "\x1b[48;30;100;1110;1800t\x1b[6;37;18t");
    assert_eq!(vt.resize(SIZE, Read::First).unwrap(), b"\x1b[48;24;80;384;640t");
    assert_eq!(vt.resize(wide, Read::Again).unwrap(), b"");
    assert_eq!((vt.terminal().cols(), vt.terminal().rows()), (100, 30));
    // nobody has shown it yet, so nobody knows how large a cell is. (Only for these news a 0 says that)
    assert_eq!(vt.resize(Size { width: 0, height: 0, ..SIZE }, Read::First).unwrap(), b"\x1b[48;24;80;0;0t");
    assert_eq!(ask(&mut vt, b"\x1b[14t\x1b[16t\x1b[18t"), "");
}
/// The same size isn't a new one: a program that draws in one go (mode 2026) isn't interrupted, and nothing it has set changes.
#[test]
fn the_size_of_before_changes_nothing() {
    let known = new();
    let modes = (0..0x8000).filter(|mode| known.terminal().dec_mode(*mode).is_some());
    for (mode, on) in modes.flat_map(|mode| [(mode, 'h'), (mode, 'l')]) {
        let mut vt = new();
        read(&mut vt, format!("\x1b[?69h\x1b[5;60s\x1b[3;9r\x1b[3g\x1b[1;5H\x1bH\x1b[4hx\x1b[?{mode}{on}").as_bytes(), Read::First);
        let before = screen(vt.terminal());
        assert_eq!((vt.resize(SIZE, Read::First).unwrap(), screen(vt.terminal())), (vec![], before.clone()), "{mode}{on}");
        // (a picture loses no mode by itself)
        assert_eq!(screen(back(&vt).terminal()), before, "{mode}{on}, from a picture");
    }
    // whole pixels that make no other cells aren't news, and are kept
    let mut vt = new();
    ask(&mut vt, b"\x1b[?2048h\x1b[?2026h");
    assert_eq!(vt.resize(Size { width: 645, ..SIZE }, Read::First).unwrap(), b"");
    assert_eq!((vt.size().width, vt.terminal().dec_mode(2026)), (645, Some(true)));
}
/// A program can set 80 or 132 columns itself. The size that the terminal has on the screen puts it right, also after a restart.
#[test]
fn a_program_that_sets_the_columns_is_put_right() {
    let mut vt = Vt::new(Size { columns: 100, ..SIZE }, &Look::of("deckhand", false)).unwrap();
    ask(&mut vt, b"\x1b[?40h\x1b[?3h");
    assert_eq!((vt.terminal().cols(), vt.size().columns), (132, 100));
    let mut other = Vt::of(picture(&vt), vt.size(), Marks::default(), &Look::of("deckhand", false)).unwrap();
    for vt in [&mut vt, &mut other] {
        vt.resize(vt.size(), Read::First).unwrap();
        assert_eq!(vt.terminal().cols(), 100);
    }
}
#[test]
fn a_picture_and_a_size_that_dont_belong_together_are_refused() {
    let of = |vt: &Vt, size| Vt::of(picture(vt), size, Marks::default(), &Look::of("deckhand", false)).map(|_| ());
    // (what is less than a pixel for each cell makes no difference)
    for size in [SIZE, Size { width: 645, ..SIZE }] {
        assert_eq!(of(&new(), size), Ok(()), "{size:?}");
    }
    let others = [(81, 24, 640, 384), (80, 25, 640, 384), (0, 24, 640, 384), (80, 0, 640, 384), (80, 24, 1600, 384), (80, 24, 640, 960), (80, 24, 0, 0)];
    for (columns, rows, width, height) in others {
        assert_eq!(of(&new(), Size { columns, rows, width, height }), Err(Error::InvalidValue), "{columns} {rows} {width} {height}");
    }
    // without pixels nobody knows whether a program made these 80 columns itself
    let (small, large) = (Size { width: 0, height: 0, ..SIZE }, Size { columns: 81, rows: 24, width: 0, height: 0 });
    assert_eq!(of(&Vt::new(small, &Look::of("deckhand", false)).unwrap(), large), Ok(()));
    assert_eq!(of(&Vt::new(large, &Look::of("deckhand", false)).unwrap(), small), Err(Error::InvalidValue));
}
/// The library gives only the screen at first, and takes output for it already then.
#[test]
fn from_a_picture_everything_comes_back() {
    let mut vt = new();
    ask(&mut vt, b"\x1b_Ga=t,f=24,s=1,v=1,i=7,q=2;AAAA\x1b\\");
    ask(&mut vt, "line\r\n".repeat(5_000).as_bytes());
    let half = Terminal::restore(picture(&vt), CONTINUATION_MAX).unwrap();
    assert!(half.restoring() && half.scrollback_rows() < vt.terminal().scrollback_rows() && half.kitty_image(7).is_none(), "or this proves nothing");
    let back = back(&vt);
    assert!(!back.terminal().restoring() && back.terminal().kitty_image(7).is_some());
    assert_same(back.terminal(), vt.terminal(), "from a picture");
    let mut cut = picture(&vt);
    cut.truncate(cut.len() - 1);
    assert!(Vt::of(cut, SIZE, Marks::default(), &Look::of("deckhand", false)).is_err());
}
#[test]
fn a_look_changes_what_the_program_didnt() {
    let (warm, light) = (Look::of("warm", false), Look::of("warm", true));
    let mut vt = new();
    assert_eq!(vt.wear(&light), b"", "it didn't ask to be told");
    assert_eq!(ask(&mut vt, b"\x1b[?996n\x1b]11;?\x07"), "\x1b[?997;2n\x1b]11;rgb:fbfb/f8f8/f3f3\x07");
    ask(&mut vt, b"\x1b]4;1;#010203\x07\x1b]11;#040506\x07\x1b[?2031h");
    // (as dark as before, and other colours: it is told all the same)
    for (look, told) in [(&light, &b"\x1b[?997;2n"[..]), (&warm, b"\x1b[?997;1n"), (&Look::of("ghostty", false), b"\x1b[?997;1n")] {
        assert_eq!(vt.wear(look), told);
        let own = ask(&mut vt, b"\x1b]4;1;?;2;?\x07\x1b]10;?\x07\x1b]11;?\x07");
        assert!(own.contains("4;1;rgb:0101/0202/0303") && own.contains("]11;rgb:0404/0505/0606"), "its own stay: {own:?}");
        assert_eq!((vt.terminal().foreground(), vt.terminal().palette()[2]), (Some(look.fg), look.palette[2]));
    }
    ask(&mut vt, b"\x1b]104;1\x07\x1b]111\x07");
    let ghostty = Look::of("ghostty", false);
    assert_eq!((vt.terminal().background(), vt.terminal().palette()[1]), (Some(ghostty.bg), ghostty.palette[1]), "until it gives them back");
    // one that comes back from a picture has the colours of now, not those that it was taken in
    let mut back = Vt::of(picture(&vt), SIZE, Marks::default(), &light).unwrap();
    assert_eq!(ask(&mut back, b"\x1b[?996n\x1b]11;?\x07"), "\x1b[?997;2n\x1b]11;rgb:fbfb/f8f8/f3f3\x07");
}

// ---- what it says of itself

#[test]
fn a_program_says_what_it_is_at() {
    let mut vt = new();
    let mut say = |bytes: &[u8]| {
        let heard = vt.feed(bytes, Read::First, Wall::at(5));
        vt.check();
        (heard.marks, vt.marks().loudest())
    };
    let (told, it) = say(b"\x1b]7501;state=blocked:kind=permission:id=a:app=claude-code:progress=40:msg=QXBwbHk/\x07");
    let it = it.unwrap();
    assert!(told);
    assert_eq!((it.state, it.waits_for, it.per_cent, it.at), (ReportedState::Waiting, Some(WaitsFor::Permission), Some(40), Wall::at(5)));
    assert_eq!([&it.id, &it.app, &it.title, &it.message].map(Line::as_str), ["a", "claude-code", "", "Apply?"]);
    for (kind, waits_for) in [("question", Some(WaitsFor::Question)), ("auth", Some(WaitsFor::SignIn)), ("other", None)] {
        assert_eq!(say(format!("\x1b]7501;state=blocked:kind={kind}\x07").as_bytes()).1.unwrap().waits_for, waits_for);
    }
    for (state, is) in [("idle", ReportedState::Idle), ("working", ReportedState::Working), ("done", ReportedState::Done), ("error", ReportedState::Error)] {
        say(b"\x1b]7501;state=clear\x07");
        let (_, it) = say(format!("\x1b]7501;state={state}:title=VA==\x07").as_bytes());
        assert_eq!(it.map(|it| (it.state, it.title.into_string(), it.per_cent)), Some((is, "T".into(), None)));
    }
    assert!(!say(b"\x1b]7501;state=sleeping\x07text").0);
    // its next prompt says that it has ended. Its error stays, and a prompt on the right or a second line's isn't a new one
    say(b"\x1b]7501;state=working:id=b\x07\x1b]133;C\x07");
    for more in ["\x1b]133;A;k=r\x07", "\x1b]133;P;k=c\x07", "\x1b]133;A;k=s\x07", "\x1b]133;D;1\x07"] {
        assert!(!say(more.as_bytes()).0, "{more:?}");
    }
    say(b"\x1b]7501;state=working:id=b\x07");
    assert!(say(b"\x1b]133;A\x07").0);
    assert_eq!(say(b"").1.map(|it| it.state), Some(ReportedState::Error));
    assert_eq!(say(b"\x1bc"), (true, None), "a full reset takes all");
    // whoever knows that it has gone, or was looked at, says so
    say(b"\x1b]7501;state=done\x07\x1b]7501;state=working:id=b\x07");
    assert!(vt.marks_mut().ended() && vt.marks().loudest().is_some());
    assert!(vt.marks_mut().seen() && vt.marks().loudest().is_none());
}
#[test]
fn a_shell_says_when_it_shows_a_prompt() {
    let mut vt = new();
    assert_eq!(vt.marks().prompt(), None);
    for (said, news, now) in [
        ("$ ", false, None),
        ("\x1b]133;A\x07$ ", true, Some(Prompt::Shown)),
        ("\x1b]133;B\x07", false, Some(Prompt::Shown)),
        ("\x1b]133;C\x07", true, Some(Prompt::Left)),
        ("\x1b]133;D\x07", false, Some(Prompt::Left)),
        ("\x1b]133;B\x07", true, Some(Prompt::Shown)),
    ] {
        assert_eq!((vt.feed(said.as_bytes(), Read::Again, Wall::at(1)).marks, vt.marks().prompt()), (news, now), "{said:?}");
    }
}
#[test]
fn a_title_and_a_folder_are_only_read() {
    let mut vt = new();
    assert_eq!((vt.title().as_str(), vt.folder("boat")), ("", None));
    ask(&mut vt, "\x1b]2;a \u{202e}title\x07\x1b]7;file://boat/srv/a%20b\x07".as_bytes());
    assert_eq!((vt.title().as_str(), vt.folder("boat").unwrap().as_str()), ("a title", "/srv/a b"));
    ask(&mut vt, b"\x1b]7;file://ship/srv\x07");
    assert_eq!(vt.folder("boat"), None);
}
/// Nothing that it prints reaches the clipboard or the user, and nothing of it is on the screen.
#[test]
fn printing_is_no_leave_to_act() {
    let mut vt = new();
    ask(&mut vt, b"text");
    let before = screen(vt.terminal());
    for acts in ["\x1b]52;c;aGk=\x07", "\x1b]9;a notice\x07", "\x1b]777;notify;a;notice\x07", "\x07", "\x1b[8;50;100t"] {
        assert_eq!(vt.feed(acts.as_bytes(), Read::First, now()), Heard::default(), "{acts:?}");
        assert_eq!(screen(vt.terminal()), before, "{acts:?}");
    }
}
/// A program can show an image that it sends, and not have the core read a file for it: also not in a terminal that would.
#[test]
fn an_image_is_sent_and_never_read_from_a_file() {
    let file = std::env::temp_dir().join(format!("deckhand-vt-{}", std::process::id()));
    std::fs::write(&file, [1; 3]).unwrap();
    // (its name in base64)
    let bits: String = file.to_str().unwrap().bytes().map(|byte| format!("{byte:08b}")).collect();
    let digit = |six: &[u8]| usize::from_str_radix(&format!("{:0<6}", str::from_utf8(six).unwrap()), 2).unwrap();
    let name: String = bits.as_bytes().chunks(6).map(|six| char::from(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"[digit(six)])).collect();
    let named = format!("\x1b_Ga=t,f=24,s=1,v=1,i=8,t=f,q=2;{name}\x1b\\");
    let mut reads = Terminal::new(SIZE.columns, SIZE.rows).unwrap();
    let on = true;
    // SAFETY: a live terminal, and a `bool` is what this option takes.
    unsafe { ghostty_terminal_set(reads.as_raw(), GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_MEDIUM_FILE, (&raw const on).cast()) };
    reads.write(named.as_bytes());
    let read = reads.kitty_image(8).is_some();
    reads.write(b"\x1b_Ga=d,d=I,i=8,q=2\x1b\\");
    let gone = reads.kitty_image(8).is_none();
    let mut vt = Vt::with(reads, Size { width: 0, height: 0, ..SIZE }, Marks::default(), &Look::of("deckhand", false));
    ask(&mut vt, named.as_bytes());
    ask(&mut vt, b"\x1b_Ga=t,f=24,s=1,v=1,i=7,q=2;AAAA\x1b\\");
    std::fs::remove_file(&file).unwrap();
    assert!(read && gone, "the library can do it, or this proves nothing");
    assert!(vt.terminal().kitty_image(8).is_none() && vt.terminal().kitty_image(7).is_some());
}

// ---- memory

/// The memory of a long one is given back, and never while anything is unfinished: its beginning would be lost.
#[test]
fn a_long_sequence_can_be_pictured_in_its_middle_and_costs_nothing_after_it() {
    let mut vt = new();
    ask(&mut vt, b"before \x1b]52;c;");
    for _ in 0..127 {
        ask(&mut vt, &[b'A'; PIECE_MAX]);
    }
    assert!(vt.untrimmed > TRIM_EVERY && !vt.terminal().at_ground());
    let begun = vt.terminal().continuation().unwrap();
    assert_eq!(begun.len(), 7 + 127 * PIECE_MAX, "all of it is there");
    let mut other = back(&vt);
    assert_eq!(other.terminal().continuation().unwrap(), begun, "and isn't forgotten when it is taken over");
    for vt in [&mut vt, &mut other] {
        ask(vt, b"\x07after \x1b[3");
    }
    assert_same(vt.terminal(), other.terminal(), "after the sequence");
    assert!(vt.untrimmed > TRIM_EVERY, "it isn't trimmed in the middle of the next one");
    ask(&mut vt, b"1mred");
    assert_eq!(vt.untrimmed, 0);
    assert_eq!(vt.terminal().cursor().x, 16, "before after red");
    // and what begins next is kept again
    ask(&mut vt, b"\x1b[3");
    assert_eq!(vt.terminal().continuation().unwrap(), b"\x1b[3");
}
/// It measures the whole process, so it needs one of its own, as nextest gives it: with `cargo test` its neighbours count too.
#[test]
#[cfg(target_os = "linux")]
fn the_memory_of_a_long_sequence_is_given_back() {
    let resident = || std::fs::read_to_string("/proc/self/statm").unwrap().split(' ').nth(1).unwrap().parse::<usize>().unwrap() * 4096;
    let before = resident();
    let all: Vec<_> = (0..30)
        .map(|_| {
            let mut vt = new();
            ask(&mut vt, b"\x1b]52;c;");
            (0..127).for_each(|_| drop(ask(&mut vt, &[b'A'; PIECE_MAX])));
            ask(&mut vt, b"\x07");
            vt
        })
        .collect();
    let kept = resident() - before;
    assert!(kept < 60 << 20, "{} terminals keep {kept} bytes", all.len());
}
#[test]
fn a_sequence_without_an_end_only_delays_the_picture() {
    let mut vt = new();
    ask(&mut vt, b"before\x1b_Ga=t,f=24,s=9,v=9,i=1;");
    for _ in 0..=CONTINUATION_MAX / PIECE_MAX {
        ask(&mut vt, &[b'A'; PIECE_MAX]);
    }
    assert_eq!(vt.terminal().snapshot(), Err(Error::InvalidValue));
    ask(&mut vt, b"\x1b\\after");
    assert!(screen(&copy(vt.terminal())).contains("beforeafter"));
}
#[test]
fn scrollback_has_a_bound() {
    let mut vt = new();
    let lines = "one line of some text and a number of columns\r\n".repeat(20_000);
    let mut most = 0;
    let rows: Vec<_> = (0..12)
        .map(|_| {
            ask(&mut vt, lines.as_bytes());
            most = most.max(vt.terminal().scrollback_rows());
            vt.terminal().scrollback_rows()
        })
        .collect();
    assert!(rows[0] >= 19_900 && rows[11] < 239_000, "{rows:?}");
    // (a page of memory more or less)
    assert!(most - rows[11] < 2_000 && most.abs_diff(rows[6]) < 2_000, "{rows:?}");
}
#[test]
fn a_family_is_one_character() {
    let mut vt = new();
    ask(&mut vt, "👩‍👩‍👧".as_bytes());
    assert_eq!(vt.terminal().cursor().x, 2);
}

// ---- what it costs

/// `cargo test --release -p deckhand-core --lib -- --ignored --nocapture what_a_text_costs`
/// Beside the bare library with v1's bounds and its pieces of up to 4 MiB: v1 has the same library.
#[test]
#[ignore = "measures: says nothing in a debug build"]
fn what_a_text_costs() {
    let many = |line: &dyn Fn(usize) -> String| (0..).map(line).scan(0, |all, line| (*all < MUCH).then(|| *all += line.len()).map(|()| line)).collect::<String>().into_bytes();
    const MUCH: usize = 64 << 20;
    let top = include_bytes!("../../../../../tests/vt-corpus/programs/top.bin");
    let texts = [
        ("plain text", many(&|n| format!("{n:08} the quick brown fox jumps over the lazy dog and goes back to sleep\r\n"))),
        ("colours", many(&|n| format!("\x1b[3{}m{n:08}\x1b[0m \x1b[1mbold\x1b[22m text \x1b[38;5;{}mcolour\x1b[0m\r\n", n % 8, n % 256))),
        ("full screen", top.repeat(MUCH / top.len())),
    ];
    for (name, text) in texts {
        let rate = |start: std::time::Instant| (text.len() as f64 / start.elapsed().as_secs_f64() / 1e6) as u64;
        let mut rates = [const { vec![] }; 2];
        for _ in 0..9 {
            let mut vt = new();
            let start = std::time::Instant::now();
            text.chunks(PIECE_MAX).for_each(|piece| assert_eq!(vt.feed(piece, Read::First, now()).answers, b""));
            rates[0].push(rate(start));
            let mut bare = Terminal::new(SIZE.columns, SIZE.rows).unwrap();
            bare.set_scrollback_max(SCROLLBACK_MAX);
            bare.set_continuation_max(CONTINUATION_MAX);
            bare.set_dec_mode(2027, true);
            let start = std::time::Instant::now();
            text.chunks(4 << 20).for_each(|piece| bare.write(piece));
            rates[1].push(rate(start));
        }
        rates.iter_mut().for_each(|rates| rates.sort_unstable());
        let [ours, bare] = rates.map(|rates| format!("{} MB/s (of 9 runs: {} to {})", rates[4], rates[0], rates[8]));
        println!("{name}: {ours}, the bare library {bare}");
    }
}
