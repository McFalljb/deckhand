//! When a terminal is kept on the drive, what is in its file, and what becomes of that when something goes wrong.

use deckhand_protocol::command::desk::SettingSet;
use deckhand_protocol::{settings::Setting, text::Wall};

use super::*;
use crate::{
    engine::{
        Handle,
        ends::Ending,
        io::{Event, Pool, Where},
    },
    probe,
    terminal::{
        child::tests::{begins_again, rows, takes, turn, waits},
        viewers::tests::{Page, SIZE, Stage, TAB},
        vt::{self, CONTINUATION_MAX, Read, tests as emulator},
    },
};

pub(in crate::terminal) const FOLDER: &str = "/run/deckhand/screens";
pub(in crate::terminal) fn file(stage: &Stage, n: u64, end: &str) -> Option<Vec<u8>> {
    stage.desk.there.0.borrow().files.get(format!("{FOLDER}/{}{end}", stage.key(n).get()))
}
pub(in crate::terminal) fn is_due(stage: &mut Stage, n: u64) {
    let child = stage.key(n);
    stage.desk.happens(|cx| cx.model[Terminals].children.change(&child).unwrap().kept.is_due = true);
}
/// There is a picture of it as it is now.
pub(in crate::terminal) fn keeps(stage: &mut Stage, n: u64) {
    is_due(stage, n);
    stage.desk.later(SCREEN_REST);
    assert!(file(stage, n, "").is_some());
}
/// How often a worker was given one to keep, and whose it was last.
fn kept(stage: &Stage) -> Vec<String> {
    let there = stage.desk.there.0.borrow();
    there.trail.iter().filter_map(|it| it.strip_prefix("start AtDrive(Keep(ChildKey(")).map(|it| it.split(')').next().unwrap().to_owned()).collect()
}

/// It outlives what the holder has forgotten: old lines, and what a program switched on at its start. One that prints little has no file.
#[test]
pub(crate) fn a_terminal_that_prints_much_is_kept_from_time_to_time() {
    let mut stage = Stage::new();
    stage.starts(2, SIZE);
    stage.prints(2, b"little");
    stage.prints(1, b"\x1b[?2004h\x1b]2;a title\x07the first line\r\n");
    let lines: String = (0..3_200).map(|n| format!("\x1b[3{}mline {n:06}{}\r\n", n % 8, " long".repeat(13))).collect();
    assert!((SCREEN_DUE / 2..SCREEN_DUE).contains(&(lines.len() as u64)));
    for n in 0..5 {
        stage.prints(1, lines.as_bytes());
        stage.desk.later(Duration::ZERO);
        // (the fourth would make another due, and so soon after the first there is none)
        assert_eq!(kept(&stage).len(), [0, 1, 1, 1, 1][n], "after {n}");
    }
    stage.desk.later(SCREEN_REST - Duration::from_millis(1));
    assert_eq!(kept(&stage).len(), 1);
    stage.desk.later(Duration::from_millis(1));
    assert_eq!(kept(&stage).len(), 2);
    let before = emulator::newest(stage.screen(1).vt.terminal(), 300);
    begins_again(&mut stage);
    let vt = &stage.screen(1).vt;
    emulator::assert_lines(&emulator::newest(vt.terminal(), 300), &before, "as before");
    assert_eq!((vt.terminal().dec_mode(2004), vt.title().as_str(), rows(vt)[0].as_str()), (Some(true), "a title", "the first line"));
    assert_eq!((rows(&stage.screen(2).vt), file(&stage, 2, "")), (vec!["little".to_string()], None));

    let files = stage.desk.there.0.borrow().files.clone();
    let modes = |path: &str| files.about(path).unwrap().mode & 0o777;
    assert_eq!([modes(FOLDER), modes(&format!("{FOLDER}/{}", stage.key(1).get()))], [0o700, 0o600]);
    stage.closes(1);
    stage.desk.later(Duration::ZERO);
    assert_eq!(files.tree(FOLDER), Vec::<String>::new(), "it goes with its child, and nothing else was left");
}
/// The turn is used up by it, and one that comes after a key makes none. After it its own terminal rests longer than all others.
#[test]
fn a_picture_has_a_turn_of_its_own_and_no_key_waits_for_it() {
    let mut stage = Stage::new();
    stage.starts(2, SIZE);
    let mut page = Page::window(&mut stage, TAB);
    page.attaches();
    page.settles(&mut stage);
    takes(&stage, 4);
    stage.prints(1, &[b'.'; 2_000]);
    [1, 2].iter().for_each(|n| is_due(&mut stage, *n));
    page.types(b"k");
    page.arrives(&mut stage, 1);
    let before = waits(&stage, 1);
    turn(&mut stage);
    assert!(kept(&stage).is_empty() && waits(&stage, 1) < before, "a key came just now");
    let before = waits(&stage, 1);
    turn(&mut stage);
    assert_eq!((kept(&stage).len(), waits(&stage, 1)), (1, before), "a turn makes one, and reads nothing beside it");
    takes(&stage, 0);
    stage.desk.later(Duration::from_millis(150));
    assert_eq!(kept(&stage).len(), 1, "all rest");
    stage.desk.later(Duration::from_millis(100));
    assert_eq!(kept(&stage).len(), 2, "50 times 4 ms");
    is_due(&mut stage, 1);
    stage.desk.later(Duration::from_millis(3_500));
    assert_eq!(kept(&stage).len(), 2, "that one rests longer");
    stage.desk.later(Duration::from_millis(1_000));
    assert_eq!(kept(&stage).len(), 3, "1,000 times 4 ms");
}
/// The older one stays, the log says it once, and it is tried again after its rest.
#[test]
fn a_full_disk_leaves_the_older_picture_there() {
    let mut stage = Stage::new();
    stage.prints(1, b"older");
    keeps(&mut stage, 1);
    let older = file(&stage, 1, "");
    stage.prints(1, b" and newer");
    let disk = stage.desk.there.0.borrow().files.clone();
    disk.has_room(Some(0));
    is_due(&mut stage, 1);
    stage.desk.later(3 * SCREEN_REST);
    assert_eq!((kept(&stage).len(), file(&stage, 1, "")), (5, older), "tried at once, and after each rest");
    assert_eq!(stage.desk.there.0.borrow().notes.iter().filter(|line| line.contains("can't be kept")).count(), 1);
    disk.has_room(None);
    stage.desk.later(SCREEN_REST);
    let Back { vt, offset, .. } = is_read(&stage, &file(&stage, 1, "").unwrap()).unwrap();
    assert_eq!((rows(&vt), offset), (vec!["older and newer".to_string()], 15));
}
fn is_read(stage: &Stage, packed: &[u8]) -> Option<Back> {
    read(packed, stage.desk.model()[Terminals].holder().unwrap(), stage.key(1), 1_000, &Look::of("deckhand", false))
}
/// In the middle of a sequence that is longer than the library keeps there is none. It is tried again, and comes once that is over.
#[test]
fn in_the_middle_of_something_too_long_the_older_picture_stays() {
    let mut stage = Stage::new();
    stage.prints(1, b"older");
    keeps(&mut stage, 1);
    let (child, older) = (stage.key(1), file(&stage, 1, ""));
    stage.desk.happens(|cx| {
        let vt = &mut cx.model[Terminals].screen_mut(child).unwrap().vt;
        let long = [b"\x1b_G".to_vec(), vec![b'A'; CONTINUATION_MAX + 1]].concat();
        long.chunks(64 << 10).for_each(|piece| _ = vt.feed(piece, Read::First, Wall::at(1)));
    });
    is_due(&mut stage, 1);
    stage.desk.later(2 * SCREEN_REST);
    assert_eq!((kept(&stage).len(), file(&stage, 1, "")), (1, older));
    stage.prints(1, b"\x1b\\ and newer");
    stage.desk.later(SCREEN_REST);
    assert_eq!(rows(&is_read(&stage, &file(&stage, 1, "").unwrap()).unwrap().vt), ["older and newer"]);
}

// ---- what is in a file

fn a_head(vt: &Vt) -> Head {
    let (holder, child) = (Instance([7; 16]), ChildKey::new(3).unwrap());
    Head { format: FORMAT, holder, child, offset: 100, size: vt.size(), has_last_line: false, marks: vt.marks().clone() }
}
/// With what a picture can have: lines that are gone by, a second screen, modes, links, marks, wide letters, and the half of a sequence.
fn a_terminal() -> Vt {
    let mut vt = Vt::new(SIZE, &Look::of("deckhand", false)).unwrap();
    let lines: String = (0..60).map(|n| format!("\x1b[{}mline {n}\x1b[m \u{65e5}\u{672c} \u{1f469}\u{200d}\u{1f467} e\u{301}\r\n", 31 + n % 7)).collect();
    let marks = "\x1b[?2004h\x1b]2;pi \u{65e5}\u{672c}\x07\x1b[1;38;5;208mbold\x1b[m \x1b]8;;https://example.com\x07link\x1b]8;;\x07\r\n\x1b]133;A\x07$ \x1b]7501;state=blocked:kind=question:id=a/b:app=make\x07";
    let second = "\x1b7\x1b[?1049h\x1b[2;8r\x1b[?6h\x1b[?1006h\x1b[3;5Hsecond \x1b[48;2;1;2;3mscreen\x1b[4 q half of \x1b[3";
    let _ = vt.feed([&lines, marks, second].concat().as_bytes(), Read::First, Wall::at(5));
    vt
}
fn reads(packed: &[u8]) -> Option<Back> {
    read(packed, Instance([7; 16]), ChildKey::new(3).unwrap(), 100, &Look::of("deckhand", false))
}
#[test]
pub(crate) fn what_isnt_a_whole_picture_of_this_terminal_isnt_read() {
    let vt = a_terminal();
    let (head, picture) = (a_head(&vt), vt.terminal().snapshot().unwrap());
    let good = pack(&head, &picture);
    let back = reads(&good).unwrap();
    assert_eq!((emulator::screen(back.vt.terminal()), back.vt.marks(), back.offset), (emulator::screen(vt.terminal()), vt.marks(), 100));

    let is_none = |what: &str, head: Head| assert!(reads(&pack(&head, &picture)).is_none(), "{what}");
    is_none("another holder's", Head { holder: Instance([8; 16]), ..head.clone() });
    is_none("another child's", Head { child: ChildKey::new(4).unwrap(), ..head.clone() });
    is_none("a later format", Head { format: FORMAT + 1, ..head.clone() });
    is_none("more than was ever sent", Head { offset: 101, ..head.clone() });
    is_none("another size", Head { size: Size { rows: 11, ..SIZE }, ..head.clone() });
    is_none("no size", Head { size: Size { columns: 0, ..SIZE }, ..head.clone() });
    is_none("a size that nobody has", Head { size: Size { columns: u16::MAX, rows: u16::MAX, ..SIZE }, ..head.clone() });
    let marks = |change: fn(&mut serde_json::Value)| {
        let mut json = serde_json::to_value(&head).unwrap();
        change(&mut json["marks"]);
        json
    };
    let twice = |marks: &mut serde_json::Value| {
        let one = marks["records"][0].clone();
        marks["records"].as_array_mut().unwrap().push(one);
    };
    for (what, json) in [
        ("two with one name", marks(twice)),
        ("more than all", marks(|it| it["records"][0]["per_cent"] = 101.into())),
        ("said after the last", marks(|it| it["said"] = 0.into())),
        ("a text that is too long", marks(|it| it["records"][0]["app"] = "x".repeat(65).into())),
        ("waits, and is done", marks(|it| it["records"][0]["state"] = "done".into())),
        ("a field that nobody knows", marks(|it| it["more"] = 1.into())),
    ] {
        let all = [json.to_string().as_bytes(), b"\n", &picture].concat();
        assert!(reads(&squeeze(&all)).is_none(), "{what}");
    }
    for (what, line) in [("no head", "[1]".into()), ("no line", String::new()), ("too deep", "[".repeat(100_000)), ("no text", "\"".into())] {
        let all = [line.as_bytes(), b"\n", &picture].concat();
        assert!(reads(&squeeze(&all)).is_none(), "{what}");
    }
    // One frame with a checksum, and nothing else.
    let line = serde_json::to_vec(&head).unwrap();
    let all = [&line, &b"\n"[..], &picture].concat();
    assert!(reads(&squeeze(&all)).is_some(), "so it isn't the way they were made");
    assert!(reads(&zstd::bulk::compress(&all, LEVEL).unwrap()).is_none(), "no checksum");
    assert!(reads(&[&good[..], &[1, 2, 3]].concat()).is_none() && reads(b"").is_none(), "something behind it, or nothing at all");
    assert!(reads(&[squeeze(&all[..100]), squeeze(&all[100..])].concat()).is_none(), "two frames");
    assert!(reads(&[&good[..], &squeeze(b"")].concat()).is_none(), "one more that is empty");
    // Each part has a limit of its own. (What JSON lets stand before a value makes it long, and changes nothing.)
    let long = |bytes: usize| [vec![b' '; bytes - 1 - line.len()], line.clone(), b"\n".to_vec(), picture.clone()].concat();
    assert!(reads(&squeeze(&long(HEAD_BYTES_MAX))).is_some() && reads(&squeeze(&long(HEAD_BYTES_MAX + 1))).is_none(), "a long head");
    for at in (0..good.len()).step_by(7).chain([good.len() - 1]) {
        let mut other = good.clone();
        other[at] ^= 0x10;
        assert!(reads(&good[..at]).is_none(), "cut at {at}");
        // (a few bits of a frame mean nothing)
        let is_same = |back: Back| (emulator::screen(back.vt.terminal()), back.vt.marks()) == (emulator::screen(vt.terminal()), vt.marks());
        assert!(reads(&other).is_none_or(is_same), "changed at {at}");
    }
    assert!(reads(&pack(&head, &vec![0; SCREEN_BYTES_MAX + HEAD_BYTES_MAX])).is_none(), "too large");
}
/// What a picture says of its size is looked at before the library makes room for that, and its history is never read. Its own checksums are
/// right here: it is one of another terminal.
#[test]
fn a_picture_with_another_grid_is_never_given_to_the_library() {
    let picture = |columns, rows| {
        let size = Size { columns, rows, width: 0, height: 0 };
        let mut vt = Vt::new(size, &Look::of("deckhand", false)).unwrap();
        let _ = vt.feed("a line\r\n".repeat(200).as_bytes(), Read::First, Wall::at(5));
        (size, vt.terminal().snapshot().unwrap())
    };
    let head = |size| Head { size, marks: Marks::default(), ..a_head(&a_terminal()) };
    for (columns, rows) in [(40, 12), (1, 1), (100, 50), (400, 200)] {
        let (size, its) = picture(columns, rows);
        assert_eq!(vt::says_its_size(&its), Some((columns, rows)));
        assert!(reads(&pack(&head(size), &its)).is_some());
        for other in [Size { columns: columns + 1, ..size }, Size { rows: rows + 1, ..size }] {
            let before = vt::RESTORED.get();
            assert!(reads(&pack(&head(other), &its)).is_none());
            assert_eq!(vt::RESTORED.get(), before, "{columns} x {rows}: the library has read it");
        }
    }
    // (one byte too many, and it isn't even looked at)
    let (size, mut its) = picture(40, 12);
    for (bytes, is_given) in [(SCREEN_BYTES_MAX, 1), (SCREEN_BYTES_MAX + 1, 0)] {
        let (before, long) = (vt::RESTORED.get(), [&its[..], &vec![0; bytes - its.len()]].concat());
        assert!(reads(&pack(&head(size), &long)).is_none());
        assert_eq!(vt::RESTORED.get() - before, is_given, "{bytes}");
    }
    // (it says that it has as many as there can be, and nobody believes it)
    its[20..24].fill(0xff);
    let before = vt::RESTORED.get();
    assert!(reads(&pack(&head(size), &its)).is_none() && reads(&pack(&head(size), &its[..22])).is_none() && reads(&pack(&head(size), b"")).is_none());
    assert_eq!(vt::RESTORED.get(), before);
}
/// A picture as version 1 of the format has it. **If this fails, whoever updates loses the screens of all that runs:** Ghostty's library or
/// [`Head`] has changed. Then `FORMAT` goes up, and a new one stands beside this.
#[test]
fn a_picture_of_an_older_build_is_read() {
    let vt = a_terminal();
    let back = reads(include_bytes!("../../../../../tests/vt-corpus/screens/1.zst")).unwrap();
    assert_eq!((emulator::screen(back.vt.terminal()), back.vt.marks(), back.offset), (emulator::screen(vt.terminal()), vt.marks(), 100));
}

// ---- the end of a core

/// All that comes until nothing is on its way, and how long it was waited.
fn ends(stage: &mut Stage, how: Ending, each: u64) -> Vec<String> {
    let before = kept(stage).len();
    stage.desk.core.end(how);
    while let Some(until) = stage.desk.core.keeps_screens() {
        let now = {
            let mut there = stage.desk.there.0.borrow_mut();
            there.now += each;
            there.now
        };
        if Moment(now * 1_000_000) < until {
            stage.desk.works("AtDrive(");
        }
    }
    kept(stage)[before..].to_vec()
}
/// Whoever is in front goes first, then whoever printed most. What isn't there after 2 s is missing, and says so.
#[test]
pub(crate) fn at_an_orderly_end_what_is_missing_is_kept_in_two_seconds() {
    let begins = || {
        let mut stage = Stage::new();
        (2..=5).for_each(|n| stage.starts(n, SIZE));
        stage.shows(4, Some(4), false);
        let mut page = Page::window(&mut stage, 4);
        page.attaches();
        page.settles(&mut stage);
        stage.desk.there.0.borrow_mut().screens_wait = true;
        for (n, bytes) in [(1, 20), (2, 40), (3, 30), (4, 10)] {
            stage.prints(n, &vec![b'.'; bytes]);
            is_due(&mut stage, n);
        }
        stage.prints(5, b"little");
        stage
    };
    let keys = |stage: &Stage, all: &[u64]| all.iter().map(|n| stage.key(*n).get().to_string()).collect::<Vec<_>>();
    for how in [Ending::Quit, Ending::Signal, Ending::Successor] {
        let mut stage = begins();
        assert_eq!(ends(&mut stage, how, 0), keys(&stage, &[4, 2, 3, 1]), "{how:?}");
        stage.desk.there.0.borrow_mut().screens_wait = false;
        begins_again(&mut stage);
        assert!((1..=4).all(|n| stage.desk.model()[Terminals].children.get(&stage.key(n)).unwrap().kept.offset > 0));
    }
    let mut stage = begins();
    assert_eq!(ends(&mut stage, Ending::Quit, 700), keys(&stage, &[4, 2, 3]), "the third is on its way when the time is over");
    assert_eq!((file(&stage, 2, "").is_some(), file(&stage, 3, "").is_some()), (true, false));
    // (all are tried once)
    let mut stage = begins();
    stage.desk.there.0.borrow().files.has_room(Some(0));
    assert_eq!(ends(&mut stage, Ending::Quit, 0).len(), 4);
    // Nobody needs them where nothing goes on.
    let mut stage = begins();
    assert_eq!(ends(&mut stage, Ending::StopAll, 0), keys(&stage, &[]));
    let mut stage = begins();
    stage.desk.does(|cx| _ = SettingSet { setting: Setting::KeepSessions(false) }.run(cx).unwrap());
    assert_eq!(ends(&mut stage, Ending::Quit, 0), keys(&stage, &[]));
    stage.desk.turn(Event::Deadline);
}
/// Other work is in every place, and more waits. Of all that only the pictures are begun once the core has had its last turn, and nothing is
/// stored any more, whatever ends or changes: the holder has had its goodbye.
#[test]
fn after_the_last_turn_only_pictures_are_begun() {
    let mut stage = Stage::new();
    stage.starts(2, SIZE);
    stage.desk.there.0.borrow_mut().screens_wait = true;
    let places = deckhand_engine::limits::workers(Pool::Files).0;
    stage.desk.does(|cx| {
        (0..places + 3).for_each(|n| probe::begin_to_look(cx, &format!("busy{n}."), &format!("set done{n} 1; begin more{n}")).unwrap());
    });
    for n in 1..=2 {
        stage.prints(n, b"a screen");
        is_due(&mut stage, n);
    }
    stage.desk.core.end(Ending::Quit);
    let before = stage.desk.there.0.borrow().trail.len();
    assert!(stage.desk.core.keeps_screens().is_some() && !stage.desk.is_at_work("AtDrive("), "there is no place");
    for n in 0..places {
        stage.desk.works(&format!("busy{n}."));
        stage.desk.turn(Event::OnDisk(Where::Anywhere));
        stage.desk.turn(Event::Deadline);
        assert!(stage.desk.core.keeps_screens().is_some());
        // (one after the other)
        assert!(stage.desk.is_at_work("AtDrive(") && stage.desk.there.0.borrow().jobs.len() == places - n);
    }
    while stage.desk.core.keeps_screens().is_some() {
        stage.desk.works("AtDrive(");
    }
    let there = stage.desk.there.0.borrow();
    let left: Vec<_> = there.trail[before..].iter().filter(|it| !it.starts_with("start AtDrive(")).collect();
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(there.trail.len() - before, 2);
    drop(there);
    assert!([1, 2].iter().all(|n| file(&stage, *n, "").is_some()));
}
