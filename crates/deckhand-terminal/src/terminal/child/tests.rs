//! A program that prints, a holder that can lose its link, and cores that come and go: what a terminal shows then, what its
//! program is answered, and who has to wait.

use deckhand_holder_wire::{message::Code, record::Step};
use deckhand_protocol::{
    command::desk::SettingSet,
    error::ErrorCode,
    message::CoreMessage,
    settings::{Appearance, Setting},
    text::Line,
};

use super::*;
use crate::{
    engine::{
        Handle,
        io::Event,
        testing::{Ends, holder::Asked},
    },
    terminal::{
        holder_has_room,
        viewers::tests::{Page, SIZE, Stage, TAB, assert_same, settle},
    },
};

mod model;

/// Its rows, from the top, without what is empty at their ends.
pub(in crate::terminal) fn rows(vt: &Vt) -> Vec<String> {
    String::from_utf8(vt.terminal().plain_text().unwrap()).unwrap().trim_end().lines().map(|row| row.trim_end().to_string()).collect()
}
pub(in crate::terminal) fn waits(stage: &Stage, n: u64) -> usize {
    stage.desk.model()[Terminals].waits.get(&stage.key(n)).map_or(0, VecDeque::len)
}
/// So much time goes by at each look at the clock.
pub(in crate::terminal) fn takes(stage: &Stage, ms: u64) {
    stage.desk.there.0.borrow_mut().ticks = ms;
}
/// One turn in which nothing else happens.
pub(in crate::terminal) fn turn(stage: &mut Stage) {
    assert!(stage.desk.model()[Terminals].work_at().is_some(), "something is left to do");
    stage.desk.turn(Event::Deadline);
}
/// A new core, that has a link and reads what the holder has.
pub(in crate::terminal) fn begins_again(stage: &mut Stage) {
    stage.desk.restart(Ends::Killed);
    stage.desk.attaches();
    stage.desk.holder(|holder| holder.reads_all());
}

// ---- what is missing

/// As good as v1: the last 1 MiB is there again, and a line says how much isn't. What a program had switched on before that is lost.
#[test]
fn a_new_core_shows_the_last_mebibyte_again_and_says_what_is_missing() {
    let mut stage = Stage::new();
    stage.prints(1, b"\x1b[?2004hshort\r\n");
    begins_again(&mut stage);
    assert_eq!((rows(&stage.screen(1).vt), stage.screen(1).vt.terminal().dec_mode(2004)), (vec!["short".to_string()], Some(true)), "all of it is there");

    let lines: String = (0..30_000).map(|n| format!("line {n:06}{}\r\n", " long".repeat(5))).collect();
    stage.prints(1, lines.as_bytes());
    begins_again(&mut stage);
    let (vt, printed) = (&stage.screen(1).vt, 15 + 38 * 30_000);
    let missing = printed - (1 << 20);
    let rows = rows(vt);
    assert!(rows[0].is_empty() && rows[1].starts_with(&format!("[Deckhand: {} KB of the output", missing / 1000)), "{:?}", &rows[..3]);
    let line = |n: usize| rows.iter().filter(|row| row.starts_with(&format!("line {n:06}"))).count();
    let first = (missing - 15) / 38 + 1;
    assert_eq!([first - 1, first, first + 1, 29_999].map(line), [0, 1, 1, 1], "each from the first whole one that is kept");
    assert_eq!(vt.terminal().dec_mode(2004), Some(false));
}
/// Half a sequence that was cut off there doesn't eat the line, nor what comes after it, and whoever looks sees the same. What isn't
/// missing is shown once, also if it came twice.
#[test]
fn a_line_stands_where_something_is_missing_and_nothing_is_shown_twice() {
    let mut stage = Stage::new();
    let child = stage.key(1);
    stage.desk.there.0.borrow_mut().holder.output_held = Some(10);
    let mut page = Page::window(&mut stage, TAB);
    page.attaches();
    page.settles(&mut stage);
    stage.prints(1, b"red: \x1b[31m\x1b]2;a title that isn't over");
    // Of the same 20 bytes the holder keeps 10.
    stage.desk.cuts(0);
    stage.desk.there.0.borrow_mut().holder.prints(child, b"the rest\x07 1234567890");
    stage.desk.attaches();
    stage.desk.holder(|holder| holder.reads_all());
    page.settles(&mut stage);
    assert_eq!(rows(&stage.screen(1).vt), ["red:", "[Deckhand: 10 B of the output are missin", "g here]", "1234567890"]);
    assert_eq!(stage.screen(1).vt.title().as_str(), "");
    assert_same(&stage.screen(1).vt, &page, "with a line in it");
    let offset = stage.desk.there.0.borrow().holder.printed(child).len() as u64 - 4;
    stage.desk.happens(|cx| printed(cx, child, Piece { offset, bytes: b"7890. And more" }));
    assert_eq!(rows(&stage.screen(1).vt).last().unwrap(), "1234567890. And more");
}
/// What had come before the link was lost is still read, also if much is missing behind it: a question in it has its answer, and
/// the line stands where something is missing.
#[test]
fn what_waits_is_read_before_the_line_that_stands_behind_it() {
    let mut stage = Stage::new();
    let child = stage.key(1);
    stage.desk.there.0.borrow_mut().holder.output_held = Some(10);
    takes(&stage, 4);
    stage.prints(1, &[b'.'; 2 * SLICE]);
    stage.prints(1, b"\r\nwaits\x1b[?3001$p");
    stage.desk.cuts(0);
    stage.desk.there.0.borrow_mut().holder.prints(child, b"nobody ever reads this\r\n1234567890");
    stage.desk.attaches();
    takes(&stage, 0);
    turn(&mut stage);
    stage.desk.holder(|holder| holder.reads_all());
    assert_eq!(rows(&stage.screen(1).vt)[13..], ["waits", "[Deckhand: 24 B of the output are missin", "g here]", "1234567890"]);
    assert_eq!(stage.got(1), b"\x1b[?3001;0$y");
}
#[test]
fn an_unread_prompt_and_old_foreground_reply_do_not_cover_enter() {
    let mut stage = Stage::new();
    let key = stage.key(1);
    takes(&stage, 4);
    let mut text = vec![b'.'; SLICE * 2];
    text.extend_from_slice(b"\x1b]133;A\x07");
    stage.prints(1, &text);
    assert!(waits(&stage, 1) > 0);
    stage.desk.does(|cx| {
        super::super::ask_front(cx, key).unwrap();
        super::super::submitted(cx, key);
    });
    takes(&stage, 0);
    stage.desk.later(Duration::ZERO);
    stage.desk.holder(|h| h.reads_all());
    let terminal = &stage.desk.model()[Terminals];
    assert_eq!(terminal.front(key), None);
    assert_eq!(terminal.prompt(key), Some(super::super::Prompt::Shown));
    assert!(terminal.submitted(key));
    stage.prints(1, b"\x1b]133;A\x07");
    assert!(!stage.desk.model()[Terminals].submitted(key));
}

/// Exactly at the limit nothing is missing.
#[test]
pub(crate) fn of_what_a_slow_terminal_hasnt_read_the_oldest_goes_and_it_says_so() {
    for more in [0, 1] {
        let mut stage = Stage::new();
        takes(&stage, 4);
        let all: Vec<u8> = b"0123456789abcde\n".iter().copied().cycle().take(SLICE + OUTPUT_WAITS_MAX + more).collect();
        stage.prints(1, &all);
        assert_eq!(waits(&stage, 1), if more == 0 { OUTPUT_WAITS_MAX } else { OUTPUT_WAITS_MAX / 2 });
        takes(&stage, 0);
        stage.desk.later(Duration::ZERO);
        stage.prints(1, b"\r\nlast");
        assert_eq!(waits(&stage, 1), 0);
        let rows = rows(&stage.screen(1).vt);
        assert_eq!(rows.iter().filter(|row| row.starts_with("[Deckhand: 524 KB of the output")).count(), more);
        assert_eq!(rows.last().unwrap(), "last");
    }
}

// ---- turns

/// By turns, and not by a clock: whoever prints what takes long to read holds up nobody but themselves.
#[test]
fn a_flood_lets_an_echo_through_and_floods_take_turns() {
    let mut stage = Stage::new();
    let mut page = Page::window(&mut stage, 4);
    (2..=4).for_each(|n| stage.starts(n, SIZE));
    stage.shows(4, Some(4), false);
    page.attaches();
    page.settles(&mut stage);
    takes(&stage, 1);
    let flood = [b'x'; 100 << 10];
    (1..=3).for_each(|n| stage.prints(n, &flood));
    let read = |stage: &Stage| [1, 2, 3].map(|n| flood.len() - waits(stage, n));
    let a_turn = 4 * SLICE;
    assert_eq!(read(&stage), [a_turn; 3], "each read for one turn's time, and then only gathers what comes");
    for n in 0..12 {
        let before = read(&stage);
        stage.prints(4, format!("{n}.").as_bytes());
        assert_eq!((waits(&stage, 4), read(&stage)), (0, before), "the echo is read as it comes, and nobody else in its turn");
        while page.reads_one(&mut stage) {}
        assert_same(&stage.screen(4).vt, &page, "the echo is shown");
        turn(&mut stage);
        let went = [0, 1, 2].map(|it| read(&stage)[it] - before[it]);
        assert_eq!((went.iter().sum::<usize>(), went.iter().filter(|went| **went > 0).count()), (a_turn, 1));
    }
    assert_eq!(read(&stage), [a_turn * 5; 3], "each had every third one");
}

/// The clock is looked at behind each sequence that can take long.
#[test]
fn two_slow_sequences_are_never_read_in_one_go() {
    for slow in ["\x1b[65535b", "\x1b[?3h", "\x1b[?3l"] {
        let mut stage = Stage::new();
        takes(&stage, 4);
        stage.prints(1, format!("x{slow}{slow}and more").as_bytes());
        assert_eq!(waits(&stage, 1), slow.len() + "and more".len());
    }
}

// ---- its end

/// One that ended with no core there, and of whose output nothing is left, is over at once.
#[test]
fn of_what_nobody_ever_read_the_line_still_says_how_much_it_was() {
    let mut stage = Stage::new();
    let child = stage.key(1);
    stage.desk.restart(Ends::Killed);
    {
        let holder = &mut stage.desk.there.0.borrow_mut().holder;
        holder.output_held = Some(0);
        holder.prints(child, b"nobody ever reads this");
        holder.ends(child, None);
    }
    stage.desk.attaches();
    let news = stage.desk.model()[crate::probe::Probe].live("holder").unwrap();
    assert!(news.contains("Exited {") && rows(&stage.screen(1).vt)[1] == "[Deckhand: 22 B of the output are missin", "{news}");
}
/// How it ended is the last that its terminal shows, once: for whoever looks, on the next link, and with the next core, which has it
/// from nowhere but the holder's word on the end. That it was at work is over then, and that it was done isn't.
#[test]
fn how_it_ended_stands_there_once() {
    let (bus, usr1, usr2) = if cfg!(target_os = "macos") { (10, 30, 31) } else { (7, 10, 12) };
    for (code, signal, says) in [
        (Some(4), None, ": code 4"),
        (None, Some(9), ": signal 9 (SIGKILL)"),
        (None, Some(bus), &format!(": signal {bus} (SIGBUS)")),
        (None, Some(usr1), &format!(": signal {usr1} (SIGUSR1)")),
        (None, Some(usr2), &format!(": signal {usr2} (SIGUSR2)")),
        (None, Some(40), ": signal 40"),
        (None, None, ""),
    ] {
        let mut stage = Stage::new();
        let child = stage.key(1);
        let mut page = Page::window(&mut stage, TAB);
        page.attaches();
        page.settles(&mut stage);
        stage.prints(1, b"its last words\x1b]7501;state=done:id=a\x07\x1b]7501;state=working:id=b\x07\x1b]2;and half a title");
        stage.desk.holder(|holder| {
            holder.stops_by(child, code, signal);
            vec![holder.says(child), holder.says(child)]
        });
        page.settles(&mut stage);
        let all = ["its last words".to_string(), format!("[process exited{says}]")];
        let is_so = |stage: &Stage, who| {
            let (vt, marks) = (&stage.screen(1).vt, stage.screen(1).vt.marks());
            assert_eq!((rows(vt), marks.count(), marks.loudest().unwrap().id.as_str()), (all.to_vec(), 1, "a"), "{who}");
        };
        is_so(&stage, "this core");
        assert_same(&stage.screen(1).vt, &page, "whoever looks sees it");
        stage.desk.cuts(0);
        stage.desk.attaches();
        stage.desk.holder(|holder| holder.reads_all());
        is_so(&stage, "the same core, on another link");
        begins_again(&mut stage);
        is_so(&stage, "another core");
    }
}
/// Its tab closes, with a link to the holder or without one. Nothing that is typed from that moment on is taken, and its program hears
/// nothing more, not even that nobody has the keyboard. What is on its way of it, or on the next list, begins nothing anew.
#[test]
fn a_terminal_that_was_let_go_of_stays_away() {
    for is_linked in [true, false] {
        let mut stage = Stage::new();
        let child = stage.key(1);
        let mut pages = [Page::window(&mut stage, TAB), Page::browser(&mut stage, TAB)];
        pages.iter_mut().for_each(Page::attaches);
        settle(&mut stage, &mut pages.each_mut());
        stage.prints(1, b"\x1b[?1004h");
        pages[0].gets_keyboard(true);
        settle(&mut stage, &mut pages.each_mut());
        stage.reads_input(1, usize::MAX);
        takes(&stage, 4);
        stage.prints(1, &[b'.'; 3 * SLICE]);
        takes(&stage, 0);
        if !is_linked {
            stage.desk.cuts(0);
        }
        stage.closes(1);
        let mut late = Page::browser(&mut stage, TAB);
        late.attaches();
        pages[0].types(b"late\r");
        pages[0].arrives(&mut stage, 1);
        stage.desk.happens(holder_has_room);
        settle(&mut stage, &mut pages.each_mut());
        late.settles(&mut stage);
        for (page, code) in [(&pages[0], ErrorCode::Gone), (&pages[1], ErrorCode::Gone), (&late, ErrorCode::NotFound)] {
            assert!(page.taken == 0 && matches!(&page.heard[..], [CoreMessage::TerminalGone(it)] if it.refusal.code() == code), "{:?}", page.heard);
        }
        let is_only_let_go_of = |stage: &Stage| {
            let (it, there) = (&stage.desk.model()[Terminals], stage.desk.there.0.borrow());
            assert_eq!((there.holder.on_its_way(), &there.holder.confirms[..]), (vec![Asked::Release(child)], &[][..]));
            assert!(it.screens.is_empty() && it.waits.is_empty() && it.children.is_empty() && it.viewers.iter().next().is_none() && it.work_at().is_none());
        };
        if is_linked {
            is_only_let_go_of(&stage);
            stage.desk.there.0.borrow_mut().holder.prints(child, b"more");
            stage.desk.holder(|holder| [vec![holder.says(child)], holder.sends(child)].concat());
            is_only_let_go_of(&stage);
            stage.desk.cuts(0);
        }
        stage.desk.attaches();
        is_only_let_go_of(&stage);
        stage.desk.holder(|holder| holder.reads_all());
        assert_eq!(stage.desk.there.0.borrow().holder.forgot, [child]);
    }
}
/// Nor is there one before its program runs. If its start is refused, or fails, whoever waits for it hears that, also if their tab
/// showed another one before.
#[test]
fn a_terminal_begins_when_its_program_runs() {
    for is_refused in [true, false] {
        let mut stage = Stage::new();
        let mut page = Page::window(&mut stage, TAB);
        page.attaches();
        page.settles(&mut stage);
        stage.launches(2, SIZE);
        let child = stage.key(2);
        stage.shows(TAB, Some(2), false);
        stage.closes(1);
        if !is_refused {
            stage.desk.holder(|holder| holder.reads().unwrap());
        }
        page.settles(&mut stage);
        let is_none = |stage: &Stage| stage.desk.model()[Terminals].screens.is_empty() && stage.desk.there.0.borrow().holder.confirms.is_empty();
        assert!(is_none(&stage) && page.heard.is_empty(), "it only starts");
        stage.desk.holder(|holder| vec![if is_refused { holder.turns_away(Code::NoRoom) } else { holder.fails(child, Step::Program, 2) }]);
        page.settles(&mut stage);
        assert!(is_none(&stage) && matches!(&page.heard[..], [CoreMessage::TerminalGone(_)]), "{:?}", page.heard);
        assert!(stage.desk.model()[Terminals].starts.get(&child).is_none());
    }
}
/// Whoever finds it while it only starts can answer it first, and so can a core whose link was lost before it heard a word of it.
#[test]
fn nobody_has_answered_what_only_starts() {
    for is_found in [true, false] {
        let mut stage = Stage::new();
        stage.launches(2, SIZE);
        let child = stage.key(2);
        if is_found {
            stage.desk.holder(|holder| holder.reads().unwrap());
            begins_again(&mut stage);
            assert!(!stage.desk.model()[Terminals].screens.contains_key(&child) && stage.desk.there.0.borrow().holder.confirms.is_empty());
        }
        stage.desk.holder(|holder| {
            holder.reads();
            holder.starts(child);
            holder.prints(child, b"\x1b[?3001$p");
            holder.sends(child);
            vec![] // (none of that arrives)
        });
        stage.desk.cuts(0);
        stage.desk.attaches();
        stage.desk.holder(|holder| holder.reads_confirms());
        stage.reads_input(2, usize::MAX);
        assert_eq!(stage.got(2), b"\x1b[?3001;0$y", "found: {is_found}");
    }
}

// ---- colours

/// The user chooses another look: whoever asks for its background gets the new one, and whoever wanted to hear of it does.
#[test]
fn a_program_that_asks_for_its_background_gets_that_of_now() {
    let mut stage = Stage::new();
    let ask = |stage: &mut Stage| {
        stage.prints(1, b"\x1b]11;?\x1b\\");
        stage.reads_input(1, usize::MAX);
        let bg = Look::now(stage.desk.model()).bg;
        (String::from_utf8(stage.got(1)).unwrap(), format!("\x1b]11;rgb:{0:02x}{0:02x}/{1:02x}{1:02x}/{2:02x}{2:02x}\x1b\\", bg.r, bg.g, bg.b))
    };
    let (first, is) = ask(&mut stage);
    assert_eq!(first, is);
    let sets = |stage: &mut Stage, setting| {
        stage.desk.does(|cx| _ = SettingSet { setting }.run(cx).unwrap());
        stage.desk.later(Duration::ZERO);
        stage.reads_input(1, usize::MAX);
        String::from_utf8(stage.got(1)).unwrap()
    };
    assert_eq!(sets(&mut stage, Setting::Appearance(Appearance::Light)), first, "it didn't ask to be told");
    stage.prints(1, b"\x1b[?2031h\x1b[?996n");
    let all = sets(&mut stage, Setting::Appearance(Appearance::Dark));
    assert_eq!(all, format!("{first}\x1b[?997;2n\x1b[?997;1n"), "what it is, and what it is now");
    let all = sets(&mut stage, Setting::Theme(Line::cleaned("warm")));
    assert!(all.ends_with("\x1b[?997;1n\x1b[?997;1n"), "as dark, and with other colours");
    // (also if it asks before the core had a turn of its own since then)
    stage.desk.does(|cx| _ = SettingSet { setting: Setting::Theme(Line::cleaned("deckhand")) }.run(cx).unwrap());
    let (last, now) = ask(&mut stage);
    assert_eq!((last, now), (format!("{all}\x1b[?997;1n{is}"), is));
}
