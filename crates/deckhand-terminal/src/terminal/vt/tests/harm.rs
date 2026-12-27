//! Output that means harm: numbers at their limits and beyond, sequences inside one another, bytes that aren't text. Whatever it
//! is, a picture of it comes back, memory and time are bounded, and nothing that a shell could run comes back as an answer.

use std::collections::BTreeSet;

use super::*;

/// In every free text here. No answer has it, but the one that is known to.
const MARK: &str = "Zq";

// ---- what is written

/// Numbers that look chosen by chance, and are the same for the same seed.
struct Dice(u64);
impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let it = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let it = (it ^ (it >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        it ^ (it >> 31)
    }
    fn below(&mut self, end: usize) -> usize {
        (self.next() % end as u64) as usize
    }
    fn one<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())]
    }
}

const NUMBERS: &[&str] = &[
    "",
    "0",
    "1",
    "2",
    "3",
    "5",
    "8",
    "23",
    "24",
    "25",
    "79",
    "80",
    "81",
    "132",
    "255",
    "256",
    "999",
    "10000",
    "32767",
    "65535",
    "65536",
    "2147483647",
    "2147483648",
    "4294967295",
    "4294967296",
    "18446744073709551616",
    "99999999999999999999",
    "-1",
    "-2147483648",
];
const MODES: &[&str] = &[
    "1", "3", "5", "6", "7", "12", "25", "40", "45", "47", "66", "69", "1000", "1002", "1004", "1006", "1016", "1045", "1047", "1048", "1049", "2004", "2026", "2027", "2031", "2033", "2048", "5522",
    "4", "20",
];
const OSCS: &[&str] = &[
    "0", "1", "2", "4", "5", "7", "8", "9", "10", "11", "12", "17", "19", "21", "22", "50", "52", "66", "72", "99", "104", "105", "110", "111", "112", "117", "133", "777", "1337", "3008", "5522",
    "7501",
];
const PARTS: &[&str] = &[
    "?",
    ";",
    ":",
    "=",
    "Zq",
    "rgb:12/34/56",
    "#010203",
    "1;?",
    "foreground=?",
    "300=?",
    "file://Zq/Zq",
    "A",
    "B",
    "C",
    "D;1",
    "P;k=c",
    "A;k=r",
    "id=Zq;https://Zq",
    "state=working",
    "state=blocked:kind=auth",
    "state=clear",
    "id=Zq/Zq",
    "id=",
    "app=Zq",
    "msg=WnE=",
    "progress=101",
    "type=read",
    "type=write",
    "type=wdata:mime=Zq",
    "type=walias",
    "loc=primary",
    "pw=WnE=:name=WnE=",
    "Lg==",
    "WnE=",
    "t=a",
    "t=q:i=5",
    "t=r:x=1:y=2:Y=3",
    "t=o:x=0",
    "t=p",
    "t=A",
    "m=1",
    "m=0",
    "s=2:w=3",
    "\u{202e}",
    "日本",
    "👩‍👩‍👧",
    "\x7f",
    "\n",
    "%00",
    "\x01",
];
const IMAGE: &[&str] = &[
    "a=t", "a=T", "a=p", "a=q", "a=d", "a=f", "a=a", "a=c", "d=A", "d=i", "d=z", "f=24", "f=32", "f=100", "t=d", "t=f", "t=t", "t=s", "o=z", "m=1", "m=0", "q=1", "U=1", "C=1", "P=1", "Q=1", "H=-1",
    "s=", "v=", "S=", "O=", "i=", "I=", "p=", "c=", "r=", "x=", "y=", "w=", "h=", "X=", "Y=", "z=",
];
const GLYPH: &[&str] = &["s", "q", "r", "c", "cp=e0a0", "cp=5a71", "cp=110000", "fmt=glyf", "fmt=colrv0", "upm=1000", "reply=1", "Zq"];

/// One sequence, often a wrong one.
fn sequence(dice: &mut Dice, corpus: &[(&str, Vec<u8>)], out: &mut Vec<u8>) {
    let put = |out: &mut Vec<u8>, text: &str| out.extend_from_slice(text.as_bytes());
    match dice.below(16) {
        0..=4 => {
            put(out, dice.one(&["\x1b[", "\x1b[", "\x1b[", "\u{9b}"]));
            put(out, dice.one(&["", "", "", "?", ">", "<", "="]));
            for at in 0..dice.one(&[0, 1, 1, 2, 2, 3, 6, 30]) {
                put(out, if at == 0 { "" } else { dice.one(&[";", ";", ";", ":"]) });
                put(out, dice.one(NUMBERS));
            }
            put(out, dice.one(&["", "", "", "", "$", " ", "\"", "'", "*", "!", "#"]));
            out.push(b'@' + dice.below(63) as u8);
        }
        5 => {
            put(out, dice.one(&["\x1b[?", "\x1b[?", "\x1b["]));
            put(out, dice.one(MODES));
            put(out, dice.one(&["h", "h", "l", "$p", "s", "r"]));
        }
        6..=8 => {
            put(out, dice.one(&["\x1b]", "\x1b]", "\u{9d}"]));
            put(out, if dice.below(20) == 0 { dice.one(NUMBERS) } else { dice.one(OSCS) });
            put(out, ";");
            for _ in 0..dice.below(5) {
                put(out, dice.one(PARTS));
                put(out, dice.one(&["", ";", ":"]));
            }
        }
        9 => {
            put(out, dice.one(&["\x1bP$q", "\x1bP+q", "\x1bP1000p", "\x1bP", "\x1bP1;2;3|"]));
            put(out, dice.one(&["m", "r", "s", " q", "\"p", "544e", "5463;5A71", "736772", "Zq", "%exit\r\n"]));
        }
        10 => {
            put(out, "\x1b_G");
            for _ in 0..dice.below(9) {
                let key = dice.one(IMAGE);
                put(out, key);
                put(out, if key.ends_with('=') { dice.one(NUMBERS) } else { "" });
                put(out, ",");
            }
            put(out, dice.one(&["", ";AAAA", ";AAAAAAAAAAAAAAAA", ";eJwDAAAAAAE=", ";====", ";Zq"]));
        }
        11 => {
            put(out, "\x1b_25a1");
            for _ in 0..dice.below(6) {
                put(out, ";");
                put(out, dice.one(GLYPH));
            }
        }
        12 => put(
            out,
            dice.one(&[
                "\x1bc",
                "\x1b7",
                "\x1b8",
                "\x1bM",
                "\x1bD",
                "\x1bE",
                "\x1bH",
                "\x1b#8",
                "\x1b(0",
                "\x1b)B",
                "\x1bn",
                "\x1b~",
                "\x1bX",
                "\x1b^",
                "\x1b",
                "\x05",
                "\x07",
                "\t",
                "\r\n",
                "\x0e",
                "\x18",
                "\x1a",
                "\x00",
                "\x1b[?40h\x1b[?3h",
            ]),
        ),
        13 => put(out, dice.one(&["Zq", "日本語", "e\u{301}\u{301}\u{301}", "👩‍👩‍👧", "❤\u{fe0f}", "\u{10ffff}", "\u{feff}", "text that wraps and wraps and wraps and wraps", "\u{200d}", "🇯🇵🇯"])),
        14 => (0..dice.below(12)).for_each(|_| out.push(dice.next() as u8)),
        // a program's, with a few bytes changed
        _ => {
            let (_, text) = &corpus[dice.below(corpus.len())];
            let (from, begun) = (dice.below(text.len()), out.len());
            out.extend_from_slice(&text[from..text.len().min(from + 1 + dice.below(200))]);
            for _ in 0..dice.below(4) {
                let at = begun + dice.below(out.len() - begun);
                out[at] = dice.next() as u8;
            }
        }
    }
    // how it ends, if it does
    put(out, dice.one(&["\x07", "\x1b\\", "\x1b\\", "\u{9c}", "", "", "\x18"]));
}

// ---- what comes back

/// Takes the first answer off, if it is of a kind that holds only what the library says and numbers. `None`: it is another.
fn known(answers: &[u8]) -> Option<&[u8]> {
    let of = |text: &str, those: &str| !text.is_empty() && text.chars().all(|it| those.contains(it));
    let digits = |text: &str| of(text, "0123456789");
    let hex = |text: &str| of(text, "0123456789ABCDEFabcdef");
    let rgb = |text: &str| text.strip_prefix("rgb:").is_some_and(|text| text.split('/').count() == 3 && text.split('/').all(hex));
    if let Some(rest) = answers.strip_prefix(b"\x1b[") {
        let end = rest.iter().position(|byte| !b"0123456789;?>$".contains(byte))?;
        return b"cnRutTy".contains(&rest[end]).then(|| &rest[end + 1..]);
    }
    let (kind, rest) = (*answers.get(1)?, answers.strip_prefix(b"\x1b")?.get(1..)?);
    let end = rest.iter().position(|byte| *byte < b' ')?;
    let after = rest[end..].strip_prefix(b"\x07").or_else(|| rest[end..].strip_prefix(b"\x1b\\"))?;
    let said = str::from_utf8(&rest[..end]).ok()?;
    let is = match kind {
        b'P' => {
            said == ">|libghostty"
                || said == "!|00000000"
                || said == "0$r"
                || said.strip_prefix("1$r").is_some_and(|style| of(style, "0123456789;: mqrs"))
                || said.strip_prefix("1+r").is_some_and(|named| named.split('=').count() <= 2 && named.split('=').all(hex))
        }
        b']' => {
            let (number, rest) = said.split_once(';')?;
            match number {
                "4" => rest.split_once(';').is_some_and(|(at, colour)| digits(at) && rgb(colour)),
                "10" | "11" | "12" => rgb(rest),
                "21" => rest.split(';').all(|one| {
                    let (named, colour) = one.split_once('=').unwrap_or_default();
                    (digits(named) || ["foreground", "background", "cursor"].contains(&named)) && (colour.is_empty() || rgb(colour))
                }),
                "7501" => rest == "?:states=idle,working,done,blocked,error:kinds=permission,question,auth",
                // the one that repeats a word: of these letters, and at most 512 of them. (v1 answered it, too)
                "5522" => {
                    let (known, id) = rest.split_once(":id=").unwrap_or((rest, "none"));
                    let known = known.strip_suffix(":loc=primary").unwrap_or(known);
                    let status = known.strip_prefix("type=read:status=").or_else(|| known.strip_prefix("type=write:status="));
                    let word = |it: char| it.is_ascii_alphanumeric() || "-_+.".contains(it);
                    status.is_some_and(|it| it.starts_with('E') && it.chars().all(|it| it.is_ascii_uppercase())) && id.len() <= 512 && id.chars().all(word)
                }
                "72" => {
                    let (keys, why) = rest.split_once(";E").unwrap_or((rest, "NOENT"));
                    of(keys, "tqREmixyY=:-0123456789") && !why.contains(MARK) && why.chars().all(|it| it.is_ascii_alphabetic() || " :".contains(it))
                }
                _ => false,
            }
        }
        b'_' if said.starts_with('G') => {
            let (keys, why) = said[1..].split_once(';')?;
            of(keys, "iIpr=,0123456789") && !why.contains(MARK) && why.chars().all(|it| it.is_ascii_alphabetic() || " :".contains(it))
        }
        b'_' => said.strip_prefix("25a1;").is_some_and(|said| !said.contains(MARK) && of(said, "abcdefghijklmnopqrstuvwxyz_;=,0123456789")),
        _ => false,
    };
    is.then_some(after)
}
#[track_caller]
fn assert_known(answers: &[u8], asked: &[u8]) {
    let mut rest = answers;
    while !rest.is_empty() {
        rest = known(rest).unwrap_or_else(|| panic!("{:?} is answered to {:?}", String::from_utf8_lossy(&rest[..rest.len().min(200)]), String::from_utf8_lossy(asked)));
    }
}
#[test]
fn an_answer_repeats_only_numbers_and_one_word() {
    for (asked, answer) in ASKED {
        assert_known(answer.as_bytes(), asked.as_bytes());
        // (this would be found)
        assert_eq!(known(answer.replacen(|it: char| it.is_ascii_digit() || it == 'E', "\n", 1).as_bytes()).is_some(), !answer.contains(|it: char| it.is_ascii_digit() || it == 'E'));
    }
    // a word in every place that has one
    let word = "Zq;ls\n\r\x01\u{85}`id`$(id) |&<>";
    for asked in [
        format!("\x1b]5522;type=read:id={word};Lg==\x1b\\"),
        format!("\x1b]5522;type=read:id={};Lg==\x1b\\", "Z".repeat(5000)),
        format!("\x1bP$q{word}\x1b\\\x1bP+q{word}\x1b\\"),
        format!("\x1b]4;{word};?\x07\x1b]21;{word}=?\x07\x1b]10;{word};?\x07"),
        format!("\x1b_Ga={word},i=1;\x1b\\\x1b_Ga=t,i=1,t={word};{word}\x1b\\\x1b_G{word},i=1;AAAA\x1b\\"),
        format!("\x1b]72;t=q:i={word}\x07\x1b]72;t=r:x={word}\x07\x1b]72;t=o:i=1;{word}\x07"),
        format!("\x1b_25a1;q;cp={word}\x1b\\\x1b_25a1;r;cp=e0a0;{word}\x1b\\"),
        format!("\x1b]2;{word}\x07\x1b[21t\x1b]7;{word}\x07\x1b]52;c;{word}\x07\x1b]52;c;?\x07\x1b]7501;{word}\x07\x05"),
    ] {
        assert_known(&read(&mut new(), asked.as_bytes(), Read::First), asked.as_bytes());
    }
}

// ---- what it costs

/// What 8 bytes can take at worst: the library repeats a character 65535 times (`ESC [ 65535 b`), and most slowly with a link open.
/// It is about 50 ms, and as much for 132 columns and back with full scrollback. More than this would be news. (After it comes a
/// picture for another machine, with up to 36 ms: `picture`.)
const SLOWEST: u64 = 400_000_000;

/// How much time this thread has worked, in nanoseconds.
fn worked() -> u64 {
    unsafe extern "C" {
        fn clock_gettime(clock: i32, time: *mut [i64; 2]) -> i32;
    }
    let mut time = [0; 2];
    // SAFETY: the system's own function, given room for a `timespec` of two 64-bit numbers. The clock is this thread's.
    assert_eq!(unsafe { clock_gettime(if cfg!(target_os = "macos") { 16 } else { 3 }, &mut time) }, 0);
    (time[0] * 1_000_000_000 + time[1]) as u64
}

/// `cargo test --release -p deckhand-core --lib -- --ignored --nocapture what_a_piece_can_cost`
#[test]
#[ignore = "measures: what a piece can cost"]
fn what_a_piece_can_cost() {
    let mut all = Vec::new();
    let mut cost = |what: String, before: &[u8], one: &str| {
        let mut vt = new();
        read(&mut vt, before, Read::First);
        let many = one.repeat((PIECE_MAX / one.len()).min(50));
        let start = worked();
        let _ = vt.feed(many.as_bytes(), Read::First, now());
        all.push(((worked() - start) / many.len() as u64, one.len(), what));
    };
    let full = "a line of text that is there\r\n".repeat(200_000);
    let long = format!("\x1b]8;;https://example.com\x07\x1b[1m{}", "x".repeat(4000));
    for (state, before) in [("", "x"), ("full, ", &full), ("linked, ", &long), ("alternate, ", "\x1b[?1049hx"), ("margins, ", "\x1b[?69h\x1b[2;79s\x1b[2;23rx")] {
        for last in b'@'..=b'~' {
            for (mark, middle) in [("", ""), ("?", ""), ("", " "), ("", "$")] {
                let one = format!("\x1b[{mark}65535{middle}{}", char::from(last));
                cost(format!("{state}{one:?}"), before.as_bytes(), &one);
            }
        }
        for one in
            ["\x1b[?40h\x1b[?3h\x1b[?3l", "\x1b[?1049h\x1b[?1049l", "\x1b#8", "\x1bc", "\x1b[2J", "\x1b[3J", "\x1b[22J", "\x1bM", "\n", "\t", "x", "👩‍👩‍👧", "\u{301}", "\x1b]104\x07", "\x1b_Ga=d\x1b\\"]
        {
            cost(format!("{state}{one:?}"), before.as_bytes(), one);
        }
    }
    all.sort_unstable_by(|a, b| b.cmp(a));
    assert!(all.iter().all(|(each, bytes, _)| each * (*bytes as u64) < SLOWEST), "{:?}", all[0]);
    all[..25].iter().for_each(|(each, bytes, what)| println!("{each:>9} ns a byte, {:>7} us each: {what}", each * *bytes as u64 / 1000));
}

// ---- all of it at once

/// What was met on the way. Each has to have been.
#[derive(Debug, Default)]
struct Met {
    /// Which seed produced this batch.
    seed: u64,
    /// Of so many pictures one is compared, which takes the most time.
    each: usize,
    /// By the library, which had made them itself. Not one should be.
    refused: usize,
    pictures: usize,
    in_a_sequence: usize,
    with_images: usize,
    with_marks: usize,
    alternate: usize,
    columns_of_its_own: usize,
    lost_a_wrap: usize,
    answers: usize,
    /// Nanoseconds for one sequence, on the average of a piece.
    slowest: u64,
    /// Bytes of all that this program uses.
    largest: usize,
}
fn images(terminal: &Terminal) -> Vec<(u32, u32, u32, usize)> {
    (1..=8).filter_map(|id| terminal.kitty_image(id).map(|it| (id, it.width, it.height, it.pixels.len()))).collect()
}
fn resident() -> usize {
    std::fs::read_to_string("/proc/self/statm").map_or(0, |all| all.split(' ').nth(1).unwrap().parse::<usize>().unwrap() * 4096)
}
/// Feeds so many sequences to one terminal after another, and looks at each after every piece. The seed says which.
fn harm(seed: u64, sequences: usize, each: usize, corpus: &[(&str, Vec<u8>)]) -> Met {
    let (mut dice, mut met, mut done) = (Dice(seed), Met { seed, each, ..Met::default() }, 0);
    while done < sequences {
        let size = Size { columns: dice.one(&[1, 2, 40, 80, 80, 132, 200]), rows: dice.one(&[1, 2, 24, 24, 50]), width: 800, height: 600 };
        let mut look = Look::of("deckhand", false);
        let mut vt = Vt::new(size, &look).unwrap();
        for _ in 0..100 {
            let many = 1 + dice.below(24);
            let mut piece = Vec::new();
            (0..many).for_each(|_| sequence(&mut dice, corpus, &mut piece));
            piece.truncate(PIECE_MAX);
            done += many;
            let start = worked();
            let heard = vt.feed(&piece, Read::First, now());
            let each = (worked() - start) / many as u64;
            assert!(each < SLOWEST, "seed {seed}: {each} ns for each of {many}: {:?}", String::from_utf8_lossy(&piece));
            met.slowest = met.slowest.max(each);
            met.answers += usize::from(!heard.answers.is_empty());
            assert_known(&heard.answers, &piece);
            vt.check();
            let Some(copy) = pictured(&vt, &look, &mut met, &piece) else { break };
            match dice.below(12) {
                0..=2 => vt = copy,
                3 => {
                    let size = Size { columns: 1 + dice.below(200) as u16, rows: 1 + dice.below(60) as u16, ..size };
                    assert_known(&vt.resize(dice.one(&[size, vt.size()]), Read::First).unwrap(), b"a size");
                    vt.check();
                }
                4 => {
                    look = Look::of("warm", dice.below(2) == 0);
                    assert_known(vt.wear(&look), b"a look");
                }
                5 => drop((vt.title(), vt.folder("Zq"), vt.marks_mut().ended(), vt.marks_mut().seen())),
                _ => {}
            }
        }
        met.largest = met.largest.max(resident());
    }
    met
}
/// Takes a picture, and gives what comes back from it. `None`: nothing does.
fn pictured(vt: &Vt, look: &Look, met: &mut Met, piece: &[u8]) -> Option<Vt> {
    let unfinished = vt.terminal().continuation().unwrap();
    let Ok(copy) = vt.terminal().snapshot().and_then(|picture| Vt::of(picture, vt.size(), vt.marks().clone(), look)) else {
        met.refused += 1;
        return None;
    };
    copy.check();
    met.pictures += 1;
    met.in_a_sequence += usize::from(!unfinished.is_empty());
    met.with_marks += usize::from(vt.marks().count() > 0);
    met.alternate += usize::from(vt.terminal().active_screen() == Screen::Alternate);
    met.columns_of_its_own += usize::from(vt.terminal().cols() != vt.size().columns);
    met.with_images += usize::from(!images(vt.terminal()).is_empty());
    let what = || format!("after {:?}", String::from_utf8_lossy(piece));
    assert_eq!(images(copy.terminal()), images(vt.terminal()), "{}", what());
    if a_picture_loses(vt.terminal()) {
        met.lost_a_wrap += 1;
    } else if met.pictures.is_multiple_of(met.each) {
        // the oldest rows can be missing: the limit is the memory of the pages that they are in, however empty those are
        let count = copy.terminal().total_rows().min(vt.terminal().total_rows()).min(300);
        let (one, other) = (newest(copy.terminal(), count), newest(vt.terminal(), count));
        if let Some((one, other)) = one.lines().zip(other.lines()).find(|(one, other)| one != other) {
            panic!("{}:\n{one}\n{other}", what());
        }
    }
    Some(copy)
}
fn comes_back(terminal: &Terminal) -> Result<Terminal, Error> {
    let mut copy = Terminal::restore(terminal.snapshot()?, CONTINUATION_MAX)?;
    while copy.restore_history()? {}
    Ok(copy)
}
/// Ghostty 1.4.0 has a fault here, which ours is without: `vendor/libghostty-vt/deckhand.patch`.
#[test]
fn a_wider_window_leaves_a_picture_that_comes_back() {
    let mut vt = new();
    read(&mut vt, "plain\r\n".repeat(500).as_bytes(), Read::First);
    for link in 0..200 {
        read(&mut vt, format!("x\u{301}\x1b]8;;https://example.com/{link}\x07{}\x1b]8;;\x07\r\n", "l".repeat(70)).as_bytes(), Read::First);
    }
    read(&mut vt, b"\x1b[?7l", Read::First);
    comes_back(vt.terminal()).unwrap();
    vt.resize(Size { columns: 200, ..SIZE }, Read::First).unwrap();
    comes_back(vt.terminal()).unwrap();
}
/// The same place. When some rows found room in the page before and the next didn't, whatever pointed at those that did went on
/// pointing at their old page, which is gone.
#[test]
fn a_wider_window_leaves_every_image_where_it_is() {
    /// Where images stand, in lines from the first.
    fn stand(terminal: &Terminal) -> BTreeSet<(u32, i64, i32)> {
        let mut copy = comes_back(terminal).unwrap();
        let (rows, all) = (usize::from(copy.rows()), copy.total_rows());
        let mut drawn = RenderState::new().unwrap();
        let mut seen = BTreeSet::new();
        for top in (0..all).step_by(rows) {
            copy.scroll_to_row(top);
            let first = copy.scrollbar().offset as i64;
            drawn.update(&mut copy).unwrap();
            seen.extend(drawn.images().iter().map(|it| (it.image_id, first + i64::from(it.row), it.col)));
        }
        seen
    }
    let mut vt = new();
    read(&mut vt, b"\x1b_Ga=t,f=24,s=1,v=1,i=1,q=2;AAAA\x1b\\", Read::First);
    read(&mut vt, "plain\r\n".repeat(400).as_bytes(), Read::First);
    for n in 1..=300 {
        let link = if n > 100 { format!("x\u{301}\x1b]8;;https://example.com/{n}\x07{}\x1b]8;;\x07", "l".repeat(35)) } else { "plain".into() };
        read(&mut vt, format!("\x1b_Ga=p,i=1,p={n},C=1,q=2\x1b\\{link}\r\n").as_bytes(), Read::First);
    }
    read(&mut vt, b"\x1b[?7l", Read::First);
    let before = stand(vt.terminal());
    assert_eq!(before.len(), 300);
    vt.resize(Size { columns: 200, ..SIZE }, Read::First).unwrap();
    assert_eq!(stand(vt.terminal()), before, "wider");
    read(&mut vt, b"\x1b[?7h", Read::First);
    vt.resize(SIZE, Read::First).unwrap();
    assert_eq!(stand(vt.terminal()).len(), 300, "and back");
}
/// Another of its faults that ours is without. A row went from one page of the library's to another and needed more room there for
/// its links than the one whose place it took. It was begun again without an end: what was copied of it stayed, and filled the room
/// each time. It is rare (77,000 screens made for it didn't have it), so this is what `whatever_is_printed_it_holds_for_long` met,
/// made as short as it goes.
#[test]
fn a_row_that_finds_no_room_in_another_page_is_not_begun_for_ever() {
    const COMES_BACK: &[u8] = b"comes back from its picture";
    const ONE_BY_EIGHT: &[u8] = b"a window of one column and eight rows";
    let steps: &[&[u8]] = &[
        b"94967296;79;2147483648;99999999999999999999;256:81;2147483647;3;;25;2147483648;23:999;80;",
        b"073709551616;2147483647;256;422m24;80HX\x1b[?1049h",
        b"\x1b[?1049r",
        b"5;\x97\xa5\x9c\xac;t=q:i=5;104;s=2:w=3:file://Zq/Zq;file://Zq/Zq;file://[2031s112;t=A;file://Zq/Zq:=yrv065536;65536;18446744073709551616:-2147483648:18446744073709551616;18446744073709551616;25:256;3:99999999999999999999:24;65536;132;3;-1;8;2;4294967295;79:25;2147483648;32767;80;32767;23;132;2147483648:-2147483648;2147483647:255\"\\",
        COMES_BACK,
        b"99999999999:32767;81;2147483648;23;2;3;10000:3;0;65535;132;256;65535;99999999999999999999;32767;132:4294967296;3;10000:8:18446744073709551616;2;28446744073709551616;5;256;999999994294967295;]5;\x1b#8\xc217;\n[?3r4294967295:2147483647;1;10000;23;2147483648$",
        ONE_BY_EIGHT,
        b"B(); // t\x9c\xac\x9e, \xa3\x9f\x91\xa9\x80, e\n    sen.push(0x001f);\n    if far > 31 { Some(far) } else { None }\n\n\n/// _AAA\\\xf8\xbe\x95\xb2\x80\xc5)MU\x9b\"",
        b"\n\n",
        COMES_BACK,
        b"`\x1b]8;;t\x1b\\",
        b"=d,v=256,C=1,m=0,C=1,a=f,v=132,;text that wraps [>89999999999999reply=1\x1b[?40h\x1b[?3h",
        b"\x1b8\r\n",
        COMES_BACK,
        b"SO/SI\ne\n\x1b[?69h\x1b[5;6s\x1b[5r\x1b",
        b"[24;70H$\xa4",
        b"=d,t=d,;AAAA\x1b\\65536:255;214740:=;WnE=B105;B:pw=WnE=:name=WnE=:",
        b"8;1e\x1b[24s\x1b[16;61H\n \x1b]8;;t\x1b\\ \x1b]8;;1\x07;\n:0;79;65536;18446744073709551616;25;255;4294967296;10000:65536;10000*n\n",
    ];
    let (size, look) = (Size { columns: 40, rows: 1, ..SIZE }, Look::of("deckhand", false));
    let mut vt = Vt::new(size, &look).unwrap();
    for step in steps {
        match *step {
            COMES_BACK => vt = Vt::of(vt.terminal().snapshot().unwrap(), vt.size(), vt.marks().clone(), &look).unwrap(),
            ONE_BY_EIGHT => _ = vt.resize(Size { columns: 1, rows: 8, ..size }, Read::First).unwrap(),
            bytes => _ = read(&mut vt, bytes, Read::First),
        }
    }
    vt.check();
}
/// And another. A window got wider, a cell with a combined character and a link found no room for the link, and was written once more
/// on the next page, to which its combined character had gone along already. So that was there twice, and no picture came back.
#[test]
fn a_cell_that_is_written_again_has_nothing_twice() {
    let resize = |vt: &mut Vt, columns, rows| drop(vt.resize(Size { columns, rows, ..SIZE }, Read::First).unwrap());
    let comes_back = |vt: &Vt| Vt::of(vt.terminal().snapshot().unwrap(), vt.size(), vt.marks().clone(), &Look::of("deckhand", false)).unwrap();
    let mut vt = Vt::new(Size { rows: 1, ..SIZE }, &Look::of("deckhand", false)).unwrap();
    resize(&mut vt, 83, 50);
    read(&mut vt, b"\x1b]8;;f\x1bm\n\n\x97\xa5\x9c\xac\xaa\x9e \xb8\xad\x96\x87 \x95\x9c\xb5\xad\x96\xb4 \x91\xa8\x9f\xdb", Read::First);
    let mut vt = comes_back(&vt);
    let link = b"5522;t=r:x=1:y=2:Y=3:id=Zq;https://Zq:state=working:mdiffstat\nxr-xr-x    1 root   wheel   4273072 Aug 12 22:51 diZer e1mbold\xf2\xf0\x9f\x98\xaf\x9e\xbbmY\xf2\xd921A132:80'|\x1b[32767b\xa4\x9d3008;";
    read(&mut vt, link, Read::First);
    let mut vt = comes_back(&vt);
    read(&mut vt, b"\t\x1b\\\xc265535;81'H\xc2L\x1b\x91\xa9\xe2\x80\x8d", Read::First);
    resize(&mut vt, 132, 57);
    comes_back(&vt).check();
}
/// The fifth. What came back from a picture kept a blank row at the bottom that the one it was taken of lost, once both got smaller:
/// whoever looks saw every line one row higher than the core has it. So it is behind a program's own screen, too. And whoever has
/// scrolled to the top stays there.
#[test]
fn one_that_came_back_gets_smaller_like_the_other() {
    let lines: String = (0..20).map(|n| format!("{n} {}\r\n", "text that wraps ".repeat(4))).collect();
    let (shown, behind) = (["", "\x1b[2J\x1b[H", "$ "], ["\x1b[?1049h", "\x1b[?1049l\x1b[2J\x1b[H\x1b[?1049h", "\x1b[?1049l$ "]);
    for (what, [before, clears, at_the_end], at_the_top) in [("shown", shown, false), ("behind another", behind, false), ("scrolled to the top", shown, true)] {
        let mut vt = Vt::new(Size { columns: 40, rows: 10, ..SIZE }, &Look::of("deckhand", false)).unwrap();
        read(&mut vt, lines.as_bytes(), Read::First);
        read(&mut vt, before.as_bytes(), Read::First);
        let mut back = Vt::of(vt.terminal().snapshot().unwrap(), vt.size(), vt.marks().clone(), &Look::of("deckhand", false)).unwrap();
        if at_the_top {
            [&mut vt, &mut back].into_iter().for_each(|vt| vt.terminal.scroll_to_top());
        }
        for (columns, rows, text) in [(40, 11, clears), (5, 2, ""), (40, 11, at_the_end)] {
            for vt in [&mut vt, &mut back] {
                drop(vt.resize(Size { columns, rows, ..SIZE }, Read::First).unwrap());
                read(vt, text.as_bytes(), Read::First);
            }
            assert_eq!(screen(back.terminal()), screen(vt.terminal()), "{what}: {columns} x {rows}");
            let bars = [&vt, &back].map(|vt| vt.terminal().scrollbar());
            assert!(bars[0] == bars[1] && (!at_the_top || bars[0].offset == 0 && !bars[0].at_bottom()), "{what}: {columns} x {rows}, {bars:?}");
        }
    }
}
#[test]
fn whatever_is_printed_it_holds() {
    let corpus = corpus();
    let met = harm(1, 1_500, 1, &corpus);
    assert!([met.pictures, met.in_a_sequence, met.with_images, met.with_marks, met.alternate, met.columns_of_its_own, met.answers].iter().all(|it| *it > 0), "{met:?}");
    assert!(met.refused == 0 && met.largest < 300 << 20, "{met:?}");
}
/// Others each time. `HARM_SEED=7` begins with those of seed 7. `cargo test --release -p deckhand-core --lib -- --ignored --nocapture whatever_is_printed_it_holds_for_long`
#[test]
#[ignore = "the same for long: a minute"]
fn whatever_is_printed_it_holds_for_long() {
    const THREADS: usize = 6;
    let corpus = corpus();
    let seed = std::env::var("HARM_SEED").map_or_else(|_| super::anywhere() as u64, |it| it.parse().unwrap());
    let began = std::time::Instant::now();
    let all: Vec<_> = std::thread::scope(|threads| {
        let each: Vec<_> = (0..THREADS as u64)
            .map(|thread| {
                let corpus = &corpus;
                threads.spawn(move || {
                    let seeds = (seed + thread..).step_by(THREADS).enumerate().take_while(|(n, _)| *n == 0 || began.elapsed().as_secs() < 55).map(|(_, s)| s);
                    seeds
                        .inspect(|seed| println!("seed {seed}"))
                        .map(|seed| std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| harm(seed, 20_000, 16, corpus))).unwrap_or_else(|err| panic!("HARM_SEED={seed} panicked: {err:?}")))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        each.into_iter().flat_map(|it| it.join().unwrap()).collect()
    });
    all.iter().for_each(|met| println!("{met:?}"));
    assert!(!all.is_empty(), "ran no batches");
    for met in &all {
        assert!(met.largest < 2 << 30, "HARM_SEED={}: {met:?}", met.seed);
        assert_eq!(met.refused, 0, "HARM_SEED={}: pictures refused, see `a_wider_window_leaves_a_picture_that_comes_back`: {met:?}", met.seed);
    }
}
