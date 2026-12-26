use super::*;
use crate::engine::io::OnChannel;
use crate::terminal::viewers::tests::{Page, Stage, TAB, assert_same, settle};
use deckhand_protocol::{limits::CHUNK_BYTES_MAX, message::CoreMessage};

fn open(accepted: u64, written: u64) -> Input {
    Input { state: InputState::Open, accepted, written }
}

/// How often its user was warned.
fn told(page: &Page) -> usize {
    page.heard.iter().filter(|it| matches!(it, CoreMessage::Toast(_))).count()
}
fn typed_by_users(stage: &Stage) -> usize {
    stage.desk.model().probe.live("holder").map_or(0, |all| all.lines().filter(|line| line.starts_with("Typed")).count())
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
    assert!(taken < paste.len() && taken > INPUT_WAITS_MAX - CHUNK_BYTES_MAX as usize, "{taken} of {}", paste.len());
    assert_eq!(pages[0].typed.len(), taken, "it knows where it ended");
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
    let mut it = Typing::new(open(0, 0), false);
    it.comes("a".into());
    assert_eq!(it.typed("a", 0, b"before", true), Typed::Took(6));
    it.stands(Input { state: InputState::Broken, accepted: 3, written: 3 }, false);
    assert_eq!((it.reads(), it.typed("a", 6, b"after", true), it.next()), (Reads::NoMore, Typed::Refused { again: false }, None));
    assert!(it.waits.is_empty() && it.puts(b"an answer that nobody waits for") && it.waits.is_empty());
    it.check();
    it.stands(Input { state: InputState::Broken, accepted: 3, written: 3 }, true);
    assert_eq!(it.reads(), Reads::HasEnded);
}
/// A key for a program that reads no more isn't one that was taken: nobody gets the size by it, and nobody hears that the user
/// is there. Its viewer hears it once. The mouse is no reason to say it.
#[test]
fn a_key_that_nobody_reads_is_not_taken_and_its_viewer_hears_that_once() {
    for has_ended in [false, true] {
        let mut stage = Stage::new();
        let mut pages = [Page::window(&mut stage, TAB), Page::browser(&mut stage, TAB)];
        pages.iter_mut().for_each(Page::attaches);
        settle(&mut stage, &mut pages.each_mut());
        pages[0].has_room_for(30, 10);
        pages[1].has_room_for(60, 20);
        settle(&mut stage, &mut pages.each_mut());
        let (child, before) = (stage.key(1), typed_by_users(&stage));
        stage.desk.holder(|holder| vec![if has_ended { holder.ends(child, Some(0)) } else { holder.reads_no_more(child) }]);
        let page = &mut pages[1];
        page.reports(b"\x1b[<65;3;4M");
        page.settles(&mut stage);
        assert_eq!((page.takes, told(page)), (true, 0), "only the mouse moved");
        for _ in 0..3 {
            page.types(b"k");
            page.settles(&mut stage);
        }
        assert_eq!((page.taken, page.takes, told(page)), (0, false, usize::from(!has_ended)), "it has ended: {has_ended}");
        assert_eq!((page.pictures, typed_by_users(&stage), stage.screen(1).vt.size().columns), (1, before, 30));
        // It isn't told that over again on the next link, and it hears of the end of its program as before.
        page.loses_its_link(&mut stage);
        page.comes_back(&mut stage);
        page.attaches();
        page.settles(&mut stage);
        assert_eq!((page.takes, told(page), page.typed.len()), (false, usize::from(!has_ended), 0));
        stage.prints(1, b"its last words");
        page.settles(&mut stage);
        assert_same(&stage.screen(1).vt, page, "at the end");
        assert!(stage.got(1).is_empty());
    }
}
/// Its link was lost before it heard of it. The end of a paste is never typed later by itself, and its user is told.
#[test]
fn a_lost_refusal_does_not_replay_the_end_of_a_paste() {
    for reads_again in [false, true] {
        let mut stage = Stage::new();
        let mut page = Page::browser(&mut stage, TAB);
        page.attaches();
        page.settles(&mut stage);
        for _ in 0..INPUT_WAITS_MAX / CHUNK_BYTES_MAX as usize {
            page.types(&vec![b'x'; CHUNK_BYTES_MAX as usize]);
            page.settles(&mut stage);
        }
        assert_eq!(page.taken, INPUT_WAITS_MAX);
        page.types(b"must not run\r");
        page.arrives(&mut stage, usize::MAX);
        for _ in 0..2 {
            page.loses_its_link(&mut stage);
            if reads_again {
                while stage.got(1).len() < INPUT_WAITS_MAX {
                    stage.reads_input(1, usize::MAX);
                }
            }
            page.comes_back(&mut stage);
            page.attaches();
            page.arrives(&mut stage, usize::MAX);
        }
        assert_eq!(told(&page), 0);
        page.settles(&mut stage);
        assert_eq!((page.taken, page.typed.len(), told(&page)), (INPUT_WAITS_MAX, INPUT_WAITS_MAX, 1), "it reads again: {reads_again}");
        // It has heard of it now, so what it types next and nobody hears is something else, and goes again.
        page.types(b"next");
        page.loses_its_link(&mut stage);
        if !reads_again {
            stage.reads_input(1, usize::MAX);
        }
        page.comes_back(&mut stage);
        page.attaches();
        page.settles(&mut stage);
        assert_eq!((page.taken, told(&page)), (INPUT_WAITS_MAX + 4, 1));
        while !stage.got(1).ends_with(b"xnext") {
            let before = stage.got(1).len();
            stage.reads_input(1, usize::MAX);
            assert!(stage.got(1).len() > before);
        }
    }
}
/// What is sent again is sent as what it was, and only what is new of it counts.
#[test]
fn an_old_key_beside_a_new_mouse_report_does_not_take_over() {
    let mut stage = Stage::new();
    let mut pages = [Page::window(&mut stage, TAB), Page::browser(&mut stage, TAB)];
    pages.iter_mut().for_each(Page::attaches);
    settle(&mut stage, &mut pages.each_mut());
    for (page, cols) in [(0, 30), (1, 60)] {
        pages[page].has_room_for(cols, 10);
        pages[page].types(b"k");
        settle(&mut stage, &mut pages.each_mut());
    }
    let before = typed_by_users(&stage);
    let typed = |by_user, offset, bytes: &[u8]| OnChannel::Typed { by_user, offset, bytes: bytes.into() };
    // (the window's wheel turns into arrow keys on a program's own screen)
    let mouse = b"\x1b[<65;3;4M\x1b[B";
    pages[0].typed.extend_from_slice(mouse);
    pages[0].says(typed(true, 0, b"k"));
    pages[0].says(typed(false, 1, mouse));
    settle(&mut stage, &mut pages.each_mut());
    assert_eq!((stage.screen(1).vt.size().columns, typed_by_users(&stage)), (60, before));
    stage.reads_input(1, usize::MAX);
    assert_eq!(stage.got(1), [&b"kk"[..], mouse].concat());
}
/// The mouse moves, and there is no room for it: that is no reason to warn anybody, nor to refuse the key that follows.
#[test]
fn what_a_terminal_says_by_itself_is_thrown_away_where_there_is_no_room() {
    let mut it = Typing::new(open(0, 0), false);
    it.comes("a".into());
    assert_eq!(it.typed("a", 0, &vec![b'x'; INPUT_WAITS_MAX], true), Typed::Took(INPUT_WAITS_MAX));
    let at = INPUT_WAITS_MAX as u64;
    assert_eq!(it.typed("a", at, b"mouse", false), Typed::Took(5));
    assert_eq!(it.waits.len(), INPUT_WAITS_MAX);
    it.stands(open(100, 100), false);
    assert_eq!((it.typed("a", at + 5, b"key", true), it.stands_for("a")), (Typed::Took(3), (at + 8, 0)));
    it.check();
}
/// More of them are there than are remembered. Whoever leaves then is one of those that have to go.
#[test]
fn one_of_many_active_viewers_can_leave() {
    let mut stage = Stage::new();
    let mut pages: Vec<_> = (0..=TYPISTS_MAX).map(|_| Page::browser(&mut stage, TAB)).collect();
    for page in &mut pages {
        page.attaches();
        page.settles(&mut stage);
    }
    pages[0].loses_its_link(&mut stage);
    assert_eq!(stage.screen(1).typing.typists.len(), TYPISTS_MAX);
    pages[1].types(b"still here");
    pages[1].settles(&mut stage);
    stage.reads_input(1, usize::MAX);
    assert_eq!(stage.got(1), b"still here");
}
#[test]
fn whoever_types_counts_and_a_piece_counts_once() {
    let mut it = Typing::new(open(100, 90), false);
    it.comes("a".into());
    it.comes("b".into());
    assert_eq!(it.typed("a", 0, b"abc", true), Typed::Took(3));
    assert_eq!(it.typed("b", 0, b"12", true), Typed::Took(2));
    assert_eq!(it.typed("a", 0, b"abcde", true), Typed::Took(2), "after a lost link it says more than it has to");
    assert_eq!(it.typed("a", 1, b"bc", true), Typed::Took(0));
    assert_eq!(it.typed("a", 6, b"g", true), Typed::Refused { again: false });
    assert_eq!((it.stands_for("a"), it.stands_for("b")), ((5, 1), (2, 0)));
    assert_eq!(it.next(), Some((100, b"abc12de".to_vec())));
    assert_eq!(it.next(), None);
    // The link was lost on the way, and the holder had read four of them.
    it.is_alone();
    assert!(it.puts(b"!"));
    assert_eq!(it.next(), None);
    it.stands(open(104, 104), false);
    assert_eq!(it.next(), Some((104, b"2de!".to_vec())));
    it.check();
}
#[test]
pub(crate) fn of_too_many_typists_the_one_that_has_been_away_for_longest_is_forgotten() {
    let mut it = Typing::new(open(0, 0), false);
    let name = |n: usize| format!("run {n}");
    (0..TYPISTS_MAX).for_each(|n| it.comes(name(n)));
    let picture = Some(Lacks::default());
    [3, 1, 2].iter().for_each(|n| it.leaves(&name(*n), picture));
    assert_eq!(it.comes_back(&name(3)), Some(picture));
    it.leaves(&name(3), None);
    it.comes(name(100));
    assert_eq!(it.comes_back(&name(1)), None, "it left first");
    it.comes(name(101));
    it.comes(name(102));
    it.check();
    // Nobody is away any more: one that is there stays.
    it.comes(name(103));
    assert!(it.typists.len() == TYPISTS_MAX + 1 && it.stands_for(&name(0)) == (0, 0));
    it.check();
}
/// So a user who only scrolls in an agent's tab isn't one who has taken it over.
#[test]
fn others_hear_that_the_user_typed_and_not_that_the_mouse_moved() {
    let mut stage = Stage::new();
    let mut page = Page::browser(&mut stage, TAB);
    page.attaches();
    page.settles(&mut stage);
    let mut heard = |stage: &mut Stage, says: &dyn Fn(&mut Page)| {
        let before = typed_by_users(stage);
        says(&mut page);
        page.settles(stage);
        typed_by_users(stage) - before
    };
    assert_eq!(heard(&mut stage, &|page| page.reports(b"\x1b[<35;1;1M\x1b[<65;1;1M")), 0);
    assert_eq!(heard(&mut stage, &|page| page.reports(b"\x1b[A")), 0, "a wheel, in a program with a screen of its own");
    assert_eq!(heard(&mut stage, &|page| page.types(b"\x1b[A")), 1);
    assert_eq!(heard(&mut stage, &|page| [Page::reports, Page::types].iter().for_each(|says| says(page, b"k"))), 1, "both in a row");
}
