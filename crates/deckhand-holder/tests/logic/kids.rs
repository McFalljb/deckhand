//! What becomes of a child and its streams.

use std::time::Duration;

use deckhand_holder::Bounds;
use deckhand_holder_wire::io::{Exit, Source, Started};
use deckhand_holder_wire::launch::{Kind, Size};
use deckhand_holder_wire::limits::*;
use deckhand_holder_wire::message::{Code, InputResult, Needs, ToHolder, Whom};
use deckhand_holder_wire::record::{After, Front, InputState, Process, Step};

use crate::world::*;
use crate::{after, count, refusals};

fn small() -> Bounds {
    Bounds { output: 10, errors: 6, input: 12, ..bounds() }
}
fn records(news: &[News]) -> Vec<Process> {
    news.iter().filter_map(|n| if let News::Child(_, _, r) = n { Some(r.process.clone()) } else { None }).collect()
}
/// The bytes, with where they begin. Where one message ends and the next begins says nothing.
fn output(news: &[News]) -> Vec<(u64, Vec<u8>)> {
    let mut all: Vec<(u64, Vec<u8>)> = vec![];
    for n in news {
        let News::Output(_, at, bytes) = n else { continue };
        match all.last_mut().filter(|last| last.0 + last.1.len() as u64 == *at) {
            Some(last) => last.1.extend(bytes),
            None => all.push((*at, bytes.clone())),
        }
    }
    all
}
fn errors(news: &[News]) -> Vec<(u64, Vec<u8>)> {
    news.iter().filter_map(|n| if let News::Errors(_, at, bytes) = n { Some((*at, bytes.clone())) } else { None }).collect()
}

/// U10: *the same key twice, past the end*.
#[test]
fn a_known_key_starts_nothing() {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    let spawn = ToHolder::Spawn { key: key(1), launch: launch(Kind::Stdio) };
    let news = t.ask(core, &spawn);
    assert_eq!(records(&news), [Process::Starting]);
    assert!(t.ask(core, &spawn).is_empty(), "while it starts");
    t.kid(1).start = Some(Started::Running(program(key(1))));
    t.settle();
    assert_eq!(records(&t.hear(core)), [Process::Running]);
    let (core, _) = t.attach();
    assert!(t.ask(core, &spawn).is_empty(), "for the next core");
    t.kid(1).exits(exit(0), true);
    t.settle();
    t.hear(core);
    assert!(t.ask(core, &spawn).is_empty(), "after its end");
    assert_eq!(t.world.started.0, [key(1)]);
    t.ask(core, &ToHolder::Release { key: key(1) });
    assert!(t.world.kids.is_empty());
}

/// U10: *a failed SPAWN, then a crash*. v1: `spawn_refusal_matrix_and_exec_gate`.
#[test]
fn a_failed_start_is_kept_until_it_is_released() {
    for kind in Kind::ALL {
        let mut t = Run::new(bounds());
        let (core, _) = t.attach();
        t.say(core, &ToHolder::Spawn { key: key(1), launch: launch(kind) });
        if kind != Kind::Service {
            t.say(core, &input(1, 0, b"early"));
        }
        t.settle();
        t.kid(1).start = Some(Started::Failed { step: Step::Folder, errno: 20 });
        t.hang_up(core);
        t.settle();
        assert!(t.world.kids.is_empty());
        for _ in 0..2 {
            let (_, records) = t.records();
            assert_eq!(records[&key(1)].process, Process::Failed { step: Step::Folder, errno: 20 });
            assert_eq!(records[&key(1)].input.state, InputState::Broken);
        }
        let (core, _) = t.attach();
        assert!(t.ask(core, &ToHolder::Release { key: key(1) }).is_empty());
        assert_eq!(refusals(&t.ask(core, &ToHolder::Release { key: key(1) })), [(Some(key(1)), Code::NoChild)]);
        assert!(t.records().1.is_empty());
    }
}

/// v1: the first part of `spawn_refusal_matrix_and_exec_gate`.
#[test]
fn a_slow_start_holds_up_nobody_and_loses_no_input() {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    t.say(core, &ToHolder::Spawn { key: key(1), launch: launch(Kind::Terminal) });
    t.say(core, &input(1, 0, b"early\n"));
    t.say(core, &ToHolder::Resize { key: key(1), size: Size { columns: 100, rows: 30, width: 900, height: 65535 } });
    let news = t.ask(core, &ToHolder::Ping { ask: 1 });
    assert_eq!((records(&news), count(&news, |n| matches!(n, News::Pong(1)))), (vec![Process::Starting], 1));
    assert_eq!(t.kid(1).size.map(|s| s.columns), Some(100));
    t.kid(1).start = Some(Started::Running(program(key(1))));
    t.settle();
    assert_eq!(t.kid(1).got, b"early\n");
    let news = t.hear(core);
    assert!(matches!(&news[..], [News::Child(_, _, r)] if r.input.written == 6 && r.program == Some(program(key(1)))), "{news:?}");
}

/// The holder finds out that it runs only when it looks once more before it kills it. Nothing else would tell it then that
/// there is an input to close.
#[test]
fn a_start_that_is_noticed_at_the_last_moment_gets_its_input_and_the_end_of_it() {
    for text in [&b""[..], b"early"] {
        let mut t = Run::new(bounds());
        let (core, _) = t.attach();
        t.ask(core, &ToHolder::Spawn { key: key(1), launch: launch(Kind::Stdio) });
        t.ask(core, &input(1, 0, text));
        t.ask(core, &ToHolder::CloseInput { key: key(1), offset: text.len() as u64 });
        t.kid(1).start = Some(Started::Running(program(key(1))));
        t.world.now = t.world.now.after(Duration::from_secs(10));
        t.turn_with(&[]);
        t.settle();
        let kid = t.kid(1);
        assert_eq!((&kid.got[..], kid.got_end, kid.signals.len()), (text, true, 0));
    }
}

/// Nothing is said of a start that takes too long before it is certain what became of it.
#[test]
fn a_start_that_takes_too_long_is_killed() {
    // it never ran, or it ran just before it was killed; and it dies at once or a little later
    for (ran, lingers) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut t = Run::new(bounds());
        let (core, _) = t.attach();
        t.ask(core, &ToHolder::Spawn { key: key(1), launch: launch(Kind::Stdio) });
        (t.kid(1).ran_just_before, t.kid(1).stuck) = (ran, lingers);
        t.pass(Duration::from_millis(9_999));
        t.say(core, &ToHolder::Ping { ask: 0 });
        assert!(records(&t.hear(core)).is_empty());
        t.pass(Duration::from_millis(1));
        if lingers {
            assert_eq!(t.kid(1).signals, [(KILL, Whom::Group)]);
            assert!(records(&t.hear(core)).is_empty(), "nobody knows yet");
            t.pass(Duration::from_secs(1));
            assert_eq!(records(&t.records().1.into_iter().map(|(k, r)| News::Child(k, Kind::Stdio, r)).collect::<Vec<_>>()), [Process::Starting]);
            let core = t.attach().0;
            // an upgrade would leave nobody to reap it
            assert_eq!(refusals(&t.ask(core, &ToHolder::Upgrade { wire: SPOKEN, program: "/new" })), [(None, Code::Busy)]);
            t.kid(1).stuck = false;
            t.kid(1).start = Some(if ran { Started::Running(program(key(1))) } else { Started::Failed { step: Step::Program, errno: 0 } });
            t.settle();
            if ran {
                t.kid(1).exits(Exit { code: None, signal: Some(9) }, true);
                t.settle();
            }
        }
        let became = if ran { Process::Ended { code: None, signal: Some(9), out_end: 0 } } else { Process::Failed { step: Step::Time, errno: 0 } };
        let (core, news) = t.attach();
        assert_eq!(records(&news), [became]);
        assert!(t.ask(core, &ToHolder::Release { key: key(1) }).is_empty());
        assert!(t.world.kids.is_empty(), "nothing of it is left");
    }
}

/// The limit runs out, and nobody has looked yet how the start went. Whoever is said to have failed never ran, so it is
/// started again, and what it had done would be done twice.
#[test]
fn one_that_ran_is_never_said_to_have_failed() {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    t.ask(core, &ToHolder::Spawn { key: key(1), launch: launch(Kind::Stdio) });
    t.ask(core, &ToHolder::Spawn { key: key(2), launch: launch(Kind::Stdio) });
    t.kid(1).start = Some(Started::Running(program(key(1))));
    t.kid(1).print(b"work done");
    t.kid(2).start = Some(Started::Failed { step: Step::Folder, errno: 2 });
    t.world.now = t.world.now.after(Duration::from_secs(10));
    // something else is heard first
    t.say(core, &ToHolder::Ping { ask: 1 });
    t.turn_on(Source::Link(core));
    assert!(t.kid(1).signals.is_empty());
    t.settle();
    let news = t.hear(core);
    assert_eq!(records(&news), [Process::Running, Process::Failed { step: Step::Folder, errno: 2 }]);
    assert_eq!(output(&news), [(0, b"work done".to_vec())]);
    // and a failure is said, whatever it was
    t.ask(core, &ToHolder::Spawn { key: key(3), launch: launch(Kind::Stdio) });
    t.kid(3).start = Some(Started::Failed { step: Step::Time, errno: 0 });
    t.settle();
    assert_eq!(records(&t.hear(core)), [Process::Failed { step: Step::Time, errno: 0 }]);
}

/// U10: *repeat, overlap and gap*, *input after the end*.
#[test]
fn input_has_offsets() {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    t.spawn(core, 1, Kind::Stdio);
    let say = |t: &mut Run, at, bytes: &[u8]| refusals(&t.ask(core, &input(1, at, bytes)));
    assert_eq!(say(&mut t, 0, b"abc"), []);
    assert_eq!(say(&mut t, 0, b"abc"), [], "a repetition is skipped");
    assert_eq!(say(&mut t, 1, b"bcde"), [], "and so is the part that was accepted");
    assert_eq!(say(&mut t, 6, b"g"), [(Some(key(1)), Code::Gap)]);
    assert_eq!(say(&mut t, 5, b""), []);
    assert_eq!(t.kid(1).got, b"abcde");
    assert_eq!(refusals(&t.ask(core, &ToHolder::CloseInput { key: key(1), offset: 4 })), [(Some(key(1)), Code::InputEnd)]);
    assert!(!t.kid(1).got_end);
    let news = t.ask(core, &ToHolder::CloseInput { key: key(1), offset: 5 });
    assert!(matches!(&news[..], [News::Child(_, _, r)] if (r.input.state, r.input.written) == (InputState::Closed, 5)));
    assert!(t.kid(1).got_end);
    for words in [ToHolder::CloseInput { key: key(1), offset: 5 }, input(1, 5, b"late"), input(1, 900, b"later")] {
        assert!(t.ask(core, &words).is_empty(), "once it is over, nothing is said about it");
    }
    assert_eq!(t.kid(1).got, b"abcde");
}

/// U10: *a full buffer, then a crash*, *CLOSE_INPUT, then a crash*. v1: `flow_control_backpressure_and_input_cap`.
#[test]
fn what_was_accepted_is_written_with_no_core_there() {
    for kind in [Kind::Stdio, Kind::Terminal] {
        let mut t = Run::new(small());
        let (core, _) = t.attach();
        t.spawn(core, 1, kind);
        t.kid(1).room = 4;
        assert_eq!(refusals(&t.ask(core, &input(1, 0, b"0123456789ab"))), []);
        assert_eq!(refusals(&t.ask(core, &input(1, 12, b"cdefg"))), [(Some(key(1)), Code::InputFull)], "all of it or nothing");
        assert_eq!(refusals(&t.ask(core, &input(1, 12, b"cdef"))), []);
        let ends = kind == Kind::Stdio;
        if ends {
            t.ask(core, &ToHolder::CloseInput { key: key(1), offset: 16 });
        }
        t.hang_up(core);
        t.pass(Duration::from_secs(60)); // however long nobody reads it
        assert_eq!((t.kid(1).got.len(), t.kid(1).got_end), (4, false));
        while t.kid(1).got.len() < 16 || t.kid(1).got_end != ends {
            assert!(std::mem::take(&mut t.kid(1).unread) > 0);
            t.settle();
        }
        assert_eq!(t.kid(1).got, b"0123456789abcdef");
        let (_, records) = t.records();
        let state = if ends { InputState::Closed } else { InputState::Open };
        assert_eq!((records[&key(1)].input.accepted, records[&key(1)].input.written, records[&key(1)].input.state), (16, 16, state));
    }
}

/// U10: *a child that closes stdin and lives on*, *one that closes stdout, which is no news*.
#[test]
fn a_closed_stream_is_not_the_end_of_the_child() {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    t.spawn(core, 1, Kind::Stdio);
    t.kid(1).room = 2;
    t.ask(core, &input(1, 0, b"abcd"));
    t.kid(1).deaf = true;
    t.settle();
    let news = t.hear(core);
    assert!(matches!(&news[..], [News::Child(_, _, r)] if r.process == Process::Running && (r.input.state, r.input.accepted, r.input.written) == (InputState::Broken, 4, 2)));
    t.kid(1).print(b"alive");
    t.kid(1).out_closed = true;
    t.settle();
    let news = t.hear(core);
    assert!(output(&news) == [(0, b"alive".to_vec())] && records(&news).is_empty(), "{news:?}");
    t.kid(1).exits(exit(3), true);
    t.settle();
    assert_eq!(records(&t.hear(core)), [Process::Ended { code: Some(3), signal: None, out_end: 5 }]);
}

#[test]
fn a_terminal_that_goes_silent_before_exit_gets_time_then_a_hangup() {
    for ends in [true, false] {
        let mut t = Run::new(bounds());
        let (core, _) = t.attach();
        t.spawn(core, 1, Kind::Terminal);
        t.kid(1).print(b"last");
        t.kid(1).out_closed = true;
        t.kid(1).stubborn = true;
        t.settle();
        assert_eq!(output(&t.hear(core)), [(0, b"last".to_vec())]);
        t.pass(bounds().waits.reap - Duration::from_millis(1));
        assert!(t.kid(1).signals.is_empty());
        if ends {
            t.kid(1).exits(exit(127), true);
            t.settle();
        }
        t.pass(Duration::from_millis(1));
        if !ends {
            assert_eq!(t.kid(1).signals, [(1, Whom::Process)]);
            t.pass(bounds().waits.hang_up);
        }
        assert_eq!(records(&t.hear(core)), [Process::Ended { code: ends.then_some(127), signal: None, out_end: 4 }]);
    }
}

/// U10: *a grandchild that holds stdout open*, *one that writes a result in the dead agent's name*, with a core and without.
/// v1: `exited_while_grandchild_holds_pty`.
#[test]
fn nothing_is_passed_on_past_the_childs_own_end() {
    for kind in [Kind::Stdio, Kind::Terminal] {
        for away in [false, true] {
            let mut t = Run::new(bounds());
            let (core, _) = t.attach();
            t.spawn(core, 1, kind);
            if away {
                t.hang_up(core);
                t.settle();
            }
            t.kid(1).print(b"mine");
            t.kid(1).exits(exit(2), false);
            // its end is seen first, then somebody else writes, then its output is read
            t.turn_on(Source::Ends);
            t.kid(1).print(b"forged");
            t.settle();
            let (core, news) = if away { t.attach() } else { (core, t.hear(core)) };
            assert_eq!(records(&news), [Process::Ended { code: Some(2), signal: None, out_end: 4 }]);
            let news = if away { t.ask(core, &ToHolder::Confirm { key: key(1), offset: 0 }) } else { news };
            assert_eq!(output(&news), [(0, b"mine".to_vec())]);
            assert_eq!(t.kid(1).out.len(), 6, "what somebody else wrote stays where it is");
            t.ask(core, &ToHolder::Release { key: key(1) });
            assert!(t.world.kids.is_empty());
        }
    }
}

/// v1: the last part of `mod_exec_times_out_and_kills_the_group`. Also if no core is there, and if it was let go of.
#[test]
fn what_a_child_leaves_in_its_group_goes_with_it_unless_it_has_a_rule_of_its_own() {
    for (kind, away) in Kind::ALL.into_iter().flat_map(|kind| [false, true].map(|away| (kind, away))) {
        let mut t = Run::new(bounds());
        let (core, _) = t.attach();
        t.spawn(core, 1, kind);
        if away {
            t.hang_up(core);
        }
        t.kid(1).exits(exit(0), false);
        t.settle();
        assert_eq!((t.kid(1).named, t.kid(1).left), (true, kind != Kind::Stdio), "{kind:?}");
    }
}

/// Nobody can say how much a terminal holds, so it is read until there is nothing more. What is kept may be more than
/// otherwise, once, and nothing that the core there wasn't sent is thrown away for it.
#[test]
fn all_that_a_terminal_holds_is_read_at_its_programs_end() {
    let held = 12_288;
    for (away, piece, endless, upgraded) in
        [false, true].into_iter().flat_map(|a| [usize::MAX, 4095].map(|p| (a, p))).flat_map(|(a, p)| [(a, p, false, false), (a, p, true, false), (a, p, false, true)])
    {
        let mut t = Run::new(bounds());
        let (core, _) = t.attach();
        t.spawn(core, 1, Kind::Terminal);
        if away {
            t.hang_up(core);
        } else {
            t.world.links.get_mut(&core).unwrap().room = 0; // it waits then, with much that wasn't sent
        }
        t.kid(1).print(&(0..3 << 20).map(|i| (i / 1000) as u8).collect::<Vec<_>>());
        t.settle();
        if away {
            t.kid(1).print(&vec![9; held]);
        } else {
            t.kid(1).out.truncate(held);
        }
        let own = t.kid(1).taken + held as u64;
        t.world.piece = piece;
        t.kid(1).endless = endless;
        t.kid(1).exits(exit(3), !endless);
        t.turn_on(Source::Ends);
        t.world.piece = usize::MAX;
        assert!(endless || t.kid(1).out.is_empty());

        let (core, mut news) = if upgraded {
            let core = if away { t.attach().0 } else { core };
            t.say(core, &ToHolder::Upgrade { wire: SPOKEN, program: "/new" });
            t.world.links.get_mut(&core).unwrap().room = 300 << 10; // for what is queued, and for no more
            t.settle();
            let (core, news) = t.attach();
            assert_eq!(after(&news), After::Upgrade);
            (core, news)
        } else if away {
            t.attach()
        } else {
            t.world.links.get_mut(&core).unwrap().room = usize::MAX;
            t.settle();
            (core, t.hear(core))
        };
        let [Process::Ended { code: Some(3), signal: None, out_end }] = records(&news)[..] else { panic!("{:?}", records(&news)) };
        if upgraded || away {
            news = t.ask(core, &ToHolder::Confirm { key: key(1), offset: 0 });
        }
        let [(from, all)] = &output(&news)[..] else { panic!("it isn't in one piece") };
        assert_eq!(from + all.len() as u64, out_end);
        if endless {
            assert!((own..=own - held as u64 + TERMINAL_LAST_MAX as u64).contains(&out_end), "it is cut off");
        } else {
            assert_eq!(out_end, own);
        }
        let kept = 1 << 20; // as v1's
        match (away, upgraded) {
            (true, _) => assert_eq!(*from, out_end - kept, "the last that is kept"),
            (false, false) => assert_eq!(*from, 0, "it gets every byte"),
            (false, true) => assert_eq!(*from, own - held as u64 - kept, "and so does the next one, of what the first wasn't sent"),
        }
        assert!(t.ask(core, &ToHolder::Release { key: key(1) }).is_empty() && t.world.kids.is_empty());
    }
}

#[test]
fn output_is_kept_until_it_is_confirmed_and_a_full_buffer_makes_the_child_wait() {
    let mut t = Run::new(small());
    let (core, _) = t.attach();
    t.spawn(core, 1, Kind::Stdio);
    t.kid(1).print(b"0123456789abcdef");
    t.settle();
    assert_eq!(output(&t.hear(core)), [(0, b"0123456789".to_vec())]);
    assert_eq!(t.kid(1).out.len(), 6);
    assert_eq!(refusals(&t.ask(core, &ToHolder::Confirm { key: key(1), offset: 11 })), [(Some(key(1)), Code::Confirm)], "later than what was sent");
    t.say(core, &ToHolder::Confirm { key: key(1), offset: 4 });
    t.settle();
    assert_eq!(output(&t.hear(core)), [(10, b"abcd".to_vec())]);
    assert_eq!(refusals(&t.ask(core, &ToHolder::Confirm { key: key(1), offset: 3 })), [(Some(key(1)), Code::Confirm)], "it is gone");

    // the next core goes on from what it has stored, which may be more than was confirmed, and never less
    let (core, news) = t.attach();
    assert!(output(&news).is_empty(), "nothing comes before it has said from where");
    assert_eq!(refusals(&t.ask(core, &ToHolder::Confirm { key: key(1), offset: 3 })), [(Some(key(1)), Code::Confirm)]);
    assert_eq!(output(&t.ask(core, &ToHolder::Confirm { key: key(1), offset: 7 })), [(7, b"789abcdef".to_vec())]);
    let (_, records) = t.records();
    assert_eq!(records[&key(1)].output_base, 7);
}

/// v1: `ring_model_differential` and parts B of `handover_tail_and_successor_protocol`.
#[test]
fn a_terminal_never_waits_for_a_core_that_isnt_there_and_its_last_output_is_kept() {
    let mut t = Run::new(small());
    let (core, _) = t.attach();
    t.spawn(core, 1, Kind::Terminal);
    t.kid(1).print(b"0123456789");
    t.settle();
    assert_eq!(output(&t.hear(core)), [(0, b"0123456789".to_vec())]);
    t.kid(1).print(b"ab");
    t.settle();
    assert_eq!(output(&t.hear(core)), [(10, b"ab".to_vec())], "nobody has to confirm it");
    t.say(core, &ToHolder::Confirm { key: key(1), offset: 12 });
    t.hang_up(core);
    let mut all = b"0123456789ab".to_vec();
    for length in [1, 0, 9, 10, 11, 25, 3] {
        let more: Vec<u8> = (0..length).map(|i| (all.len() + i) as u8).collect();
        all.extend(&more);
        t.kid(1).print(&more);
        t.settle();
        assert!(t.kid(1).out.is_empty(), "it goes on");
        let core = t.attach().0;
        // it asks for what is gone by now, and gets the oldest that is there
        let news = t.ask(core, &ToHolder::Confirm { key: key(1), offset: 0 });
        let sent: Vec<_> = output(&news);
        assert_eq!(sent, [((all.len() - 10) as u64, all[all.len() - 10..].to_vec())]);
        assert_eq!(refusals(&t.ask(core, &ToHolder::Confirm { key: key(1), offset: all.len() as u64 + 1 })), [(Some(key(1)), Code::Confirm)]);
        t.hang_up(core);
        t.settle();
    }
    t.kid(1).exits(exit(5), true);
    t.settle();
    let (_, records) = t.records();
    assert_eq!(records[&key(1)].process, Process::Ended { code: Some(5), signal: None, out_end: all.len() as u64 });
}

/// A terminal is drawn anew by each core. What it asked before this offset was answered then, and nothing after it was.
#[test]
fn the_next_core_hears_how_far_any_was_sent_its_output() {
    let mut t = Run::new(bounds());
    let told = |t: &mut Run| t.records().1[&key(1)].told;
    let (core, _) = t.attach();
    t.spawn(core, 1, Kind::Terminal).print(b"0123456789");
    t.settle();
    t.hang_up(core);
    t.kid(1).print(b"with nobody there");
    t.settle();
    assert_eq!(told(&mut t), 10);
    // one that asks for none of it was sent none, and one that asks for it again and hangs up in the middle doesn't take it back
    let (core, _) = t.attach();
    t.world.links.get_mut(&core).unwrap().room = 0;
    t.say(core, &ToHolder::Confirm { key: key(1), offset: 27 });
    t.settle();
    assert_eq!(told(&mut t), 10);
    let core = t.attach().0;
    assert_eq!(output(&t.ask(core, &ToHolder::Confirm { key: key(1), offset: 0 })).len(), 1);
    let core = t.attach().0;
    t.ask(core, &ToHolder::Upgrade { wire: SPOKEN, program: "/new" });
    let (core, news) = t.attach();
    assert_eq!(after(&news), After::Upgrade);
    assert!(matches!(&news[..], [.., News::Child(_, _, r), _] if r.told == 27), "nor does another program of the holder's: {news:?}");
    t.hang_up(core);
}

/// With a core that gets it but doesn't read, a terminal waits as before: what it hasn't been sent is never thrown away.
#[test]
fn a_terminal_waits_for_a_core_that_is_there() {
    let mut t = Run::new(Bounds { queue: 50, ..small() });
    let (core, _) = t.attach();
    t.spawn(core, 1, Kind::Terminal);
    t.world.links.get_mut(&core).unwrap().room = 0;
    t.kid(1).print(&[7; 200]);
    t.pass(Duration::from_secs(1));
    assert!(t.kid(1).out.len() > 100);
    t.world.links.get_mut(&core).unwrap().room = usize::MAX;
    t.settle();
    let sent = output(&t.hear(core)).iter().fold(0, |at, (offset, bytes)| {
        assert_eq!(*offset, at);
        at + bytes.len() as u64
    });
    assert_eq!(sent, 200);
}

#[test]
fn error_output_may_lose_its_oldest_bytes_and_says_so() {
    let mut t = Run::new(small());
    let (core, _) = t.attach();
    t.spawn(core, 1, Kind::Stdio);
    t.kid(1).complain(b"abc");
    t.settle();
    assert_eq!(errors(&t.hear(core)), [(0, b"abc".to_vec())]);
    t.hang_up(core);
    t.settle();
    t.kid(1).complain(b"defghijk");
    t.kid(1).exits(exit(1), true);
    t.settle();
    let (core, _) = t.attach();
    assert_eq!(errors(&t.ask(core, &ToHolder::Confirm { key: key(1), offset: 0 })), [(5, b"fghijk".to_vec())], "its last words too, although nobody confirms them");
}

/// v1: `terminal_lifecycle_io_resize_signals`.
#[test]
fn a_terminals_size_front_and_signals() {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    t.spawn(core, 7, Kind::Terminal);
    t.spawn(core, 8, Kind::Stdio);
    let size = Size { columns: 100, rows: 30, width: 900, height: 65535 };
    t.ask(core, &ToHolder::Resize { key: key(7), size });
    assert_eq!(t.kid(7).size, Some(size));
    assert_eq!(refusals(&t.ask(core, &ToHolder::Resize { key: key(8), size })), [(Some(key(8)), Code::Kind)]);
    let front = Front { group: 77, own: true, same_program: true, line_editing: true };
    t.kid(7).front = front;
    assert!(matches!(t.ask(core, &ToHolder::Front { key: key(7), ask: 3 })[..], [News::Front(3, f)] if f == front));
    assert!(matches!(t.ask(core, &ToHolder::Front { key: key(8), ask: 4 })[..], [News::Front(4, f)] if f == Front::default()));
    t.kid(7).stubborn = true;
    t.ask(core, &ToHolder::Signal { key: key(7), signal: 15, whom: Whom::Process });
    t.ask(core, &ToHolder::Signal { key: key(7), signal: 2, whom: Whom::Group });
    assert_eq!(refusals(&t.ask(core, &ToHolder::Signal { key: key(7), signal: 64, whom: Whom::Group })), [(Some(key(7)), Code::Message)], "one this system lacks");
    assert_eq!(t.kid(7).signals, [(15, Whom::Process), (2, Whom::Group)]);
    t.kid(7).stubborn = false;
    t.ask(core, &ToHolder::Signal { key: key(7), signal: 15, whom: Whom::Group });
    let (core, records) = t.records();
    assert_eq!(records[&key(7)].process, Process::Ended { code: None, signal: Some(15), out_end: 0 });
    assert_eq!(records[&key(7)].size, Some(size));
    // its number may be somebody else's by now: the world stops at a signal for it
    for words in [ToHolder::Signal { key: key(7), signal: 9, whom: Whom::Process }, ToHolder::Resize { key: key(7), size }] {
        assert!(t.ask(core, &words).is_empty());
    }
}

/// U10: *RELEASE of a running child*.
#[test]
fn released_it_is_ended_and_nobody_hears_of_it_again() {
    for kind in Kind::ALL {
        for stubborn in [false, true] {
            let mut t = Run::new(bounds());
            let (core, _) = t.attach();
            t.spawn(core, 1, kind);
            let kid = t.kid(1);
            (kid.stubborn, kid.stuck) = (stubborn, true);
            if kind != Kind::Service {
                kid.print(b"unread");
            }
            t.say(core, &ToHolder::Release { key: key(1) });
            if kind == Kind::Terminal {
                assert!(t.hear(core).is_empty());
            }
            t.settle();
            t.hear(core);
            assert!(t.kid(1).closed);
            let first = if kind == Kind::Terminal { (1, Whom::Process) } else { (KILL, Whom::Group) };
            assert_eq!(t.kid(1).signals, [first]);
            // it is still there, but not for a core, and its key isn't free
            assert!(t.records().1.is_empty());
            let (core, _) = t.attach();
            assert_eq!(refusals(&t.ask(core, &ToHolder::Spawn { key: key(1), launch: launch(kind) })), [(Some(key(1)), Code::NoChild)]);
            t.kid(1).stuck = false;
            t.pass(Duration::from_secs(5));
            if kind == Kind::Terminal {
                assert!(t.world.kids.is_empty(), "a shell that ignores the hang-up is killed");
            } else {
                t.kid(1).exits(Exit { code: None, signal: Some(9) }, true);
                t.settle();
                assert!(t.world.kids.is_empty());
            }
            assert!(t.hear(core).is_empty());
        }
    }
}

#[test]
fn one_can_be_released_while_it_starts() {
    for ran in [false, true] {
        let mut t = Run::new(bounds());
        let (core, _) = t.attach();
        t.ask(core, &ToHolder::Spawn { key: key(1), launch: launch(Kind::Terminal) });
        t.kid(1).ran_just_before = ran;
        assert!(t.ask(core, &ToHolder::Release { key: key(1) }).is_empty());
        assert!(t.world.kids.is_empty());
        t.pass(Duration::from_secs(20));
    }
}

/// v1: `input_if_idle`.
#[test]
fn text_for_an_idle_shell_is_written_whole_or_not_at_all() {
    let idle = Front { group: 9, own: true, same_program: true, line_editing: true };
    let ask = |t: &mut Run, core, needs, text: &[u8]| {
        let news = t.ask(core, &ToHolder::InputIfIdle { key: key(1), ask: 41, needs, text });
        news.iter().find_map(|n| if let News::InputResult(_, 41, result) = n { Some(*result) } else { None }).expect("an answer")
    };
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    t.ask(core, &ToHolder::Spawn { key: key(1), launch: launch(Kind::Terminal) });
    assert_eq!(ask(&mut t, core, Needs::InFront, b"x"), InputResult::Gone, "it doesn't run yet");
    t.kid(1).start = Some(Started::Running(program(key(1))));
    t.settle();
    for (front, in_front, editing) in [
        (idle, InputResult::Written, InputResult::Written),
        (Front { line_editing: false, ..idle }, InputResult::Written, InputResult::Busy),
        (Front { same_program: false, ..idle }, InputResult::Written, InputResult::Busy),
        (Front { own: false, ..idle }, InputResult::Busy, InputResult::Busy),
        (Front::default(), InputResult::Busy, InputResult::Busy),
    ] {
        t.kid(1).front = front;
        for (needs, result) in [(Needs::InFront, in_front), (Needs::LineEditing, editing)] {
            t.kid(1).got.clear();
            assert_eq!(ask(&mut t, core, needs, b"ls\n"), result, "{front:?}");
            assert_eq!(t.kid(1).got, if result == InputResult::Written { &b"ls\n"[..] } else { b"" });
        }
    }
    // it goes in whole although only a part is taken now, and then nothing gets in between
    let kid = t.kid(1);
    kid.got.clear();
    (kid.front, kid.unread, kid.room) = (idle, 0, 2);
    assert_eq!(ask(&mut t, core, Needs::InFront, b"make\n"), InputResult::Written);
    assert_eq!(ask(&mut t, core, Needs::InFront, b"nope"), InputResult::Busy, "earlier input still waits");
    t.ask(core, &input(1, 0, b"typed"));
    let (core, records) = t.records();
    assert_eq!((records[&key(1)].input.accepted, records[&key(1)].input.written), (5, 0), "it has no offsets");
    while t.kid(1).unread > 0 {
        t.kid(1).unread = 0;
        t.settle();
    }
    assert_eq!(t.kid(1).got, b"make\ntyped");
    t.kid(1).room = 0;
    assert_eq!(ask(&mut t, core, Needs::InFront, b"x"), InputResult::Busy, "it takes nothing");
    t.kid(1).deaf = true;
    assert_eq!(ask(&mut t, core, Needs::InFront, b"x"), InputResult::Gone);
    let (_, records) = t.records();
    assert_eq!(records[&key(1)].input.state, InputState::Broken);
}

#[test]
fn there_is_room_for_so_many_of_each_kind() {
    for (kind, most) in [(Kind::Terminal, TERMINALS_MAX), (Kind::Service, SERVICES_MAX), (Kind::Stdio, STDIO_MAX)] {
        let mut t = Run::with_failed(kind, most - 1);
        let (core, _) = t.attach();
        assert!(refusals(&t.ask(core, &ToHolder::Spawn { key: key(most as u64), launch: launch(kind) })).is_empty());
        let full = [(Some(key(9999)), Code::NoRoom)];
        assert_eq!(refusals(&t.ask(core, &ToHolder::Spawn { key: key(9999), launch: launch(kind) })), full);
        assert!(t.ask(core, &ToHolder::Spawn { key: key(1), launch: launch(kind) }).is_empty(), "one it has is no new one");
        let other = if kind == Kind::Stdio { Kind::Service } else { Kind::Stdio };
        assert!(refusals(&t.ask(core, &ToHolder::Spawn { key: key(9998), launch: launch(other) })).is_empty());
        t.ask(core, &ToHolder::Release { key: key(1) });
        assert!(refusals(&t.ask(core, &ToHolder::Spawn { key: key(9999), launch: launch(kind) })).is_empty());
    }
}

/// U10: *a full buffer*, and: one child that floods. Another's byte waits for what is queued already and for one record and
/// piece of each stream of every other child, and no longer.
#[test]
fn one_that_floods_keeps_nobody_waiting_without_a_limit() {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    for n in 1..=4 {
        t.spawn(core, n, Kind::Stdio);
    }
    let bound = bounds();
    // three always have something to say
    let mut stored = [0_u64; 5];
    for round in 0..200_u64 {
        for n in 1..=3 {
            let kid = t.kid(n);
            if kid.out.len() < 1 << 20 {
                kid.print(&vec![n as u8; 1 << 20]);
                kid.complain(&vec![n as u8; 1 << 16]);
            }
        }
        if round % 10 == 5 {
            t.kid(4).print(b"x");
        }
        let ready = t.ready();
        t.turn_with(&ready);
        let waits = t.kid(4).out.len();
        assert_eq!(waits, 0, "every child is read in each turn");
        let news = t.hear(core);
        let ahead: usize = output(&news).iter().chain(&errors(&news)).map(|(_, b)| b.len()).sum();
        assert!(ahead <= bound.queue + 2 * TURN, "{ahead} in one turn");
        let pieces: Vec<_> = news.iter().filter_map(|n| if let News::Output(k, _, bytes) = n { Some((k, bytes.len())) } else { None }).collect();
        assert!(pieces.iter().all(|p| p.1 <= TURN) && pieces.windows(2).all(|two| two[0].0 != two[1].0), "a small share, and then it is another one's turn");
        for n in &news {
            if let News::Output(k, at, bytes) = n {
                assert_eq!(stored[k.get() as usize], *at);
                stored[k.get() as usize] += bytes.len() as u64;
                t.say(core, &ToHolder::Confirm { key: *k, offset: at + bytes.len() as u64 });
            }
        }
        if round % 10 == 5 {
            assert_eq!(stored[4], round / 10 + 1, "in the turn after it was written, although the others have more than a queue full");
        }
    }
    let least = stored[1..4].iter().min().unwrap();
    let most = stored[1..4].iter().max().unwrap();
    assert!(most - least <= 4 * PIECE_MAX as u64, "{stored:?}");
}
