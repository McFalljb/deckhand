//! Programs' real output and some made up, cut in every way: always the same screen and the same answers.

use std::fmt::Write as _;

use ghostty_sys::{PointSpace, RenderState, Screen};
use proptest::prelude::*;

use super::*;

const SIZE: Size = Size { columns: 80, rows: 24, width: 640, height: 384 };
fn now() -> Wall {
    Wall::at(1)
}
fn new() -> Vt {
    Vt::new(SIZE, &Look::of("deckhand", false)).unwrap()
}
/// What the program is answered.
fn ask(vt: &mut Vt, bytes: &[u8]) -> String {
    let heard = vt.feed(bytes, Read::First, now());
    vt.check();
    String::from_utf8(heard.answers).unwrap()
}

// ---- the same screen

/// All that can be read of a terminal, a line for each thing, to compare two by. (Pictures of two that show the same may differ.)
pub(in crate::terminal) fn screen(terminal: &Terminal) -> String {
    let mut all = String::new();
    let it = terminal;
    let modes =
        [1, 3, 4, 5, 6, 7, 8, 9, 12, 25, 40, 45, 47, 66, 67, 69, 1000, 1002, 1003, 1004, 1005, 1006, 1007, 1015, 1016, 1035, 1036, 1039, 1045, 1047, 1048, 1049, 2004, 2026, 2027, 2031, 2048, 5522];
    writeln!(all, "{it:?}, {} rows, {} of them gone by, {:?}, {:?}", it.total_rows(), it.scrollback_rows(), it.pixel_size(), it.active_screen()).unwrap();
    writeln!(all, "cursor {:?}, shown: {}, wraps next: {}, writes {:?}", it.cursor(), it.cursor_visible(), it.cursor_pending_wrap(), it.pen()).unwrap();
    writeln!(all, "modes {:?} {:?}", modes.map(|mode| it.dec_mode(mode)), [2, 4, 12, 20].map(|mode| it.ansi_mode(mode))).unwrap();
    writeln!(all, "keys {}, mouse: {}, title {:?}, folder {:?}, inside {:?}", it.kitty_keyboard_flags(), it.mouse_tracking(), it.title(), it.pwd(), it.continuation()).unwrap();
    writeln!(all, "colours {:?} {:?} {:?} {:?}", it.foreground(), it.background(), it.cursor_color(), it.palette()).unwrap();
    rows(it, &mut all);
    // two things can be read only of one that may be changed
    let mut copy = copy(it);
    let mut drawn = RenderState::new().unwrap();
    drawn.update(&mut copy).unwrap();
    writeln!(all, "{:?}, blinks: {}", drawn.cursor().shape, drawn.cursor().blinking).unwrap();
    if it.active_screen() == Screen::Alternate {
        copy.write(b"\x18\x1b[?1049l\x1b[?1047l\x1b[?47l");
        assert_eq!(copy.active_screen(), Screen::Primary);
        writeln!(all, "behind it").unwrap();
        rows(&copy, &mut all);
    }
    all
}
fn rows(it: &Terminal, all: &mut String) {
    for y in 0..it.total_rows() as u32 {
        for x in 0..it.cols() {
            let cell = it.cell(PointSpace::Screen, ghostty_sys::Point::new(x, y)).unwrap();
            if x == 0 {
                // (not `row_continues`: on a new size the library forgets that of some rows, and the row above says it, too)
                write!(all, "\n{y} {} {}: ", cell.row_wraps(), cell.row_prompt()).unwrap();
            }
            cell.push_grapheme(all);
            let more = (cell.wide(), cell.style(), cell.hyperlink(), cell.protected(), cell.semantic());
            if more != Default::default() {
                write!(all, "{more:?}").unwrap();
            }
        }
    }
    all.push('\n');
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

/// What nearly every program asks, with the answers of a dark `deckhand`.
const ASKED: [(&str, &str); 17] = [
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
    ("\x1bP$qm\x1b\\", "\x1bP1$r0m\x1b\\"),
];

fn corpus() -> Vec<(&'static str, Vec<u8>)> {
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
        ("questions", ASKED.map(|(asked, _)| asked).concat().into_bytes()),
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
            let look = Look::of("deckhand", false);
            *vt = Vt::of(copy(vt.terminal()), vt.marks().clone(), &look);
        }
        if !pieces.is_empty() {
            vt.untrimmed = TRIM_EVERY;
        }
        let (piece, after) = rest.split_at(pieces.get(at).map_or(rest.len(), |piece| *piece.min(&rest.len())));
        answers.extend(vt.feed(piece, Read::First, now()).answers);
        rest = after;
        if rest.is_empty() && through.is_none_or(|through| at >= through) {
            break;
        }
    }
    answers
}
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
        (0..text.len().min(300)).for_each(|cut| assert_cut(name, &text, &uncut, &[cut], None));
    }
}
#[test]
#[ignore = "two minutes in a release build"]
fn a_text_cut_at_every_byte_is_the_same() {
    std::thread::scope(|threads| {
        for (name, text) in corpus() {
            threads.spawn(move || {
                let uncut = whole(&text);
                (0..text.len().min(64 << 10)).for_each(|cut| assert_cut(name, &text, &uncut, &[cut], None));
            });
        }
    });
}
/// Takes a picture after each byte. How many of them lost something that they may lose.
fn pictures(text: &[u8]) -> usize {
    let mut vt = new();
    let lose = text.iter().enumerate().filter(|(at, byte)| {
        vt.feed(&[**byte], Read::First, now());
        let copy = copy(vt.terminal());
        let same = copy.snapshot().unwrap() == vt.terminal().snapshot().unwrap() || screen(&copy) == screen(vt.terminal());
        assert_ne!(same, a_picture_loses(vt.terminal()), "after byte {at}, {:?}", String::from_utf8_lossy(&text[at.saturating_sub(20)..=*at]));
        !same
    });
    lose.count()
}
#[test]
fn a_picture_after_any_byte_is_the_same() {
    let lost: usize = corpus().iter().map(|(_, text)| pictures(&text[..text.len().min(400)])).sum();
    assert!(lost > 0, "if the library doesn't lose it any more, `a_picture_loses` can go");
}
#[test]
#[ignore = "four minutes in a release build"]
fn a_picture_after_every_byte_is_the_same() {
    std::thread::scope(|threads| {
        for (_, text) in corpus() {
            threads.spawn(move || pictures(&text[..text.len().min(64 << 10)]));
        }
    });
}
/// Also if it goes through a picture in between, in the middle of whatever it is.
#[test]
fn a_text_in_any_pieces_is_the_same() {
    let corpus: Vec<_> = corpus().into_iter().map(|(name, text)| (name, whole(&text), text)).collect();
    let piece = prop_oneof![1..4usize, 1..64usize, 1..4096usize, 1..40_000usize];
    let any = (0..corpus.len(), prop::collection::vec(piece, 1..40), prop::option::of(0..40usize));
    proptest!(ProptestConfig { failure_persistence: None, ..ProptestConfig::with_cases(300) }, |((which, pieces, through) in any)| {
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
    proptest!(ProptestConfig { failure_persistence: None, ..ProptestConfig::with_cases(200) }, |((which, at, size, pieces, through) in any)| {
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
        assert_eq!(ask(&mut new(), asked.as_bytes()), answer, "{asked:?}");
    }
    let mut vt = new();
    assert!(ask(&mut vt, b"\x1b]7501;?\x1b\\").starts_with("\x1b]7501;?:states="), "it is told that it may report");
    assert!(ask(&mut vt, b"\x1b[>q").starts_with("\x1bP>|libghostty"), "what reads it, as before");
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
            let before = new().feed(&text[..seen], Read::First, now()).answers;
            let mut vt = new();
            assert_eq!(vt.feed(&text[..seen], Read::Again, now()).answers, b"", "{name} {seen}");
            let after = vt.feed(&text[seen..], Read::First, now()).answers;
            assert_eq!([before, after].concat(), answered, "{name}, seen up to {seen}");
            assert_eq!(vt.marks(), uncut.marks());
            assert_same(vt.terminal(), uncut.terminal(), name);
        }
    }
}
#[test]
fn answers_have_a_bound_and_are_whole() {
    let mut vt = new();
    let answers = ask(&mut vt, &b"\x1b[6n".repeat(ANSWERS_MAX));
    assert!(answers.len() <= ANSWERS_MAX && answers.len() > ANSWERS_MAX - 6);
    assert_eq!(answers.replace("\x1b[1;1R", ""), "");
    assert_eq!(ask(&mut vt, b"\x1b[6n"), "\x1b[1;1R", "the next one is heard again");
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
    let mut back = Vt::of(copy(vt.terminal()), Marks::default(), &light);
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
    let mut vt = Vt::of(reads, Marks::default(), &Look::of("deckhand", false));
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
    let mut other = Vt::of(copy(vt.terminal()), vt.marks().clone(), &Look::of("deckhand", false));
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
#[ignore = "it measures, and says nothing in a debug build"]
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
