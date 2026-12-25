use super::*;
use crate::terminal::viewers::tests::{Page, Stage, TAB, settle};

fn open(accepted: u64, written: u64) -> Input {
    Input { state: InputState::Open, accepted, written }
}

/// A paste that is too long ends somewhere, without a hole, and whoever pasted is told once. What another one types goes in once
/// there is room again.
#[test]
pub(crate) fn a_program_that_doesnt_read_gets_no_paste_with_a_hole_in_it() {
    let mut stage = Stage::new();
    let mut pages = [Page::browser(&mut stage, TAB), Page::browser(&mut stage, TAB)];
    pages.iter_mut().for_each(Page::attaches);
    settle(&mut stage, &mut pages.each_mut());
    let paste: Vec<u8> = (0..INPUT_WAITS_MAX as u32 / 4 + 100_000).flat_map(|n| format!("{n:03x},").into_bytes()[..4].to_vec()).collect();
    pages[0].types(&paste);
    settle(&mut stage, &mut pages.each_mut());
    let taken = pages[0].taken;
    assert!(taken < paste.len() && taken > INPUT_WAITS_MAX - deckhand_protocol::limits::CHUNK_BYTES_MAX as usize, "{taken} of {}", paste.len());
    assert_eq!(pages[0].typed.len(), taken, "it knows where it ended");
    let told = |page: &Page| page.heard.iter().filter(|it| matches!(it, deckhand_protocol::message::CoreMessage::Toast(_))).count();
    assert_eq!((told(&pages[0]), told(&pages[1])), (1, 0));
    // It types on: each piece for which there is no room is dropped, and nobody is told that again.
    pages[0].types(&vec![b'z'; 60 << 10]);
    settle(&mut stage, &mut pages.each_mut());
    assert_eq!((pages[0].taken, told(&pages[0])), (taken, 1));
    // The program reads again.
    while stage.got(1).len() < taken {
        let before = stage.got(1).len();
        stage.reads_input(1, 100 << 10);
        assert!(stage.got(1).len() > before, "it goes on by itself");
    }
    pages[1].types(b"second");
    pages[1].settles(&mut stage);
    pages[0].types(b"first");
    pages[0].settles(&mut stage);
    stage.reads_input(1, usize::MAX);
    let got = stage.got(1);
    assert!(got[..taken] == paste[..taken] && got[taken..] == *b"secondfirst", "{:?}", String::from_utf8_lossy(&got[taken..]));
}
#[test]
pub(crate) fn the_holder_is_told_no_more_than_the_program_is_about_to_read() {
    let mut stage = Stage::new();
    let mut page = Page::window(&mut stage, TAB);
    page.attaches();
    page.settles(&mut stage);
    page.types(&vec![b'x'; 2 * INPUT_AHEAD_MAX]);
    page.settles(&mut stage);
    stage.reads_input(1, 0);
    assert_eq!((page.taken, stage.got(1).len()), (2 * INPUT_AHEAD_MAX, INPUT_AHEAD_MAX));
    stage.reads_input(1, 1000);
    stage.reads_input(1, 0);
    assert_eq!(stage.got(1).len(), INPUT_AHEAD_MAX + 1000);
}
/// One with less room than we know of: what it refuses goes again, once it has written some.
#[test]
fn what_the_holder_refused_goes_again() {
    let mut stage = Stage::new();
    stage.desk.there.0.borrow_mut().holder.input_held = Some(100_000);
    let mut page = Page::window(&mut stage, TAB);
    page.attaches();
    page.settles(&mut stage);
    let text: Vec<u8> = (0..60_000u32).flat_map(|n| format!("{n:04x}").into_bytes()[..4].to_vec()).collect();
    page.types(&text);
    page.settles(&mut stage);
    for _ in 0..20 {
        stage.reads_input(1, 30_000);
    }
    assert!(stage.got(1) == text);
}
#[test]
fn nothing_is_kept_for_a_program_that_reads_no_more() {
    let mut it = Typing::new(open(0, 0));
    it.comes("a".into());
    assert_eq!(it.typed("a", 0, b"before", true), Typed::Took(6));
    it.stands(Input { state: InputState::Broken, accepted: 3, written: 3 });
    assert_eq!((it.typed("a", 6, b"after", true), it.next()), (Typed::Took(5), None));
    assert!(it.waits.is_empty());
    it.check();
}
#[test]
fn whoever_types_counts_and_a_piece_counts_once() {
    let mut it = Typing::new(open(100, 90));
    it.comes("a".into());
    it.comes("b".into());
    assert_eq!(it.typed("a", 0, b"abc", true), Typed::Took(3));
    assert_eq!(it.typed("b", 0, b"12", true), Typed::Took(2));
    assert_eq!(it.typed("a", 0, b"abcde", true), Typed::Took(2), "after a lost link it says more than it has to");
    assert_eq!(it.typed("a", 1, b"bc", true), Typed::Took(0));
    assert_eq!(it.typed("a", 6, b"g", true), Typed::Gap);
    assert_eq!(it.typed("b", 2, b"only looks", false), Typed::Took(10));
    assert_eq!((it.taken("a"), it.taken("b")), (5, 12));
    assert_eq!(it.next(), Some((100, b"abc12de".to_vec())));
    assert_eq!(it.next(), None);
    // The link was lost on the way, and the holder had read four of them.
    it.is_alone();
    assert!(it.puts(b"!"));
    assert_eq!(it.next(), None);
    it.stands(open(104, 104));
    assert_eq!(it.next(), Some((104, b"2de!".to_vec())));
    it.check();
}
#[test]
pub(crate) fn of_too_many_typists_the_one_that_has_been_away_for_longest_is_forgotten() {
    let mut it = Typing::new(open(0, 0));
    let name = |n: usize| format!("run {n}");
    (0..TYPISTS_MAX).for_each(|n| it.comes(name(n)));
    [3, 1, 2].iter().for_each(|n| it.leaves(&name(*n), false));
    assert_eq!(it.comes_back(&name(3)), Some(false));
    it.leaves(&name(3), true);
    it.comes(name(100));
    assert_eq!(it.comes_back(&name(1)), None, "it left first");
    it.comes(name(101));
    it.comes(name(102));
    it.check();
    // Nobody is away any more: one that is there stays.
    it.comes(name(103));
    assert!(it.typists.len() == TYPISTS_MAX + 1 && it.comes_back(&name(0)).is_some());
    it.check();
}
#[test]
fn what_a_terminal_says_of_itself_isnt_typing() {
    let reports: [&[u8]; 6] = [b"\x1b[I", b"\x1b[O", b"\x1b[<0;10;5M", b"\x1b[<35;1;1m", b"\x1b[M !!", b"\x1b[32;10;5M"];
    for one in reports {
        for other in reports {
            assert!(!is_typing(&[one, other].concat()));
        }
        for key in [&b"a"[..], b"\r", b"\x1b", b"\x1b[A", b"\x1b[200~x\x1b[201~", b"\x1b[1;5C", b"\x1b[97;5u"] {
            assert!(is_typing(key) && is_typing(&[one, key].concat()) && is_typing(&[key, one].concat()), "{key:?} beside {one:?}");
        }
    }
    assert!(!is_typing(b"") && is_typing(b"\x1b[M") && is_typing(b"\x1b[3M"));
}
/// So a user who only scrolls in an agent's tab isn't one who has taken it over.
#[test]
fn others_hear_that_the_user_typed_and_not_that_the_mouse_moved() {
    let mut stage = Stage::new();
    let mut page = Page::browser(&mut stage, TAB);
    page.attaches();
    page.settles(&mut stage);
    let mut heard = |stage: &mut Stage, text: &[u8]| {
        let news = |stage: &Stage| stage.desk.model().probe.live("holder").map_or(0, |all| all.lines().filter(|line| line.starts_with("Typed") && line.contains("UserInBrowser")).count());
        let before = news(stage);
        page.types(text);
        page.settles(stage);
        news(stage) - before
    };
    assert_eq!((heard(&mut stage, b"\x1b[<35;1;1M\x1b[<65;1;1M"), heard(&mut stage, b"\x1b[I")), (0, 0));
    assert_eq!((heard(&mut stage, b"k"), heard(&mut stage, b"\x1b[<35;1;1Mk")), (1, 1));
}
