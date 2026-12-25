//! From one core to the next, from one holder to the next, and the end.

use std::time::Duration;

use deckhand_holder::{Bounds, Over};
use deckhand_holder_wire::Versions;
use deckhand_holder_wire::io::{Exit, LinkId, Source, Started};
use deckhand_holder_wire::launch::Kind;
use deckhand_holder_wire::limits::*;
use deckhand_holder_wire::message::{Code, Leave, Supervise, ToHolder, Whom};
use deckhand_holder_wire::record::{After, InputState, Process, Step};

use crate::world::*;
use crate::{after, count, refusals};

const NEW: ToHolder<'static> = ToHolder::Upgrade { wire: SPOKEN, program: "/new" };

fn secret(news: &[News]) -> Option<[u8; 32]> {
    let [.., News::Bye(secret)] = news else { panic!("BYE is the last word: {news:?}") };
    *secret
}
fn mark(news: &[News]) -> Vec<u8> {
    news.iter().find_map(|n| if let News::Welcome { mark, .. } = n { Some(mark.clone()) } else { None }).unwrap()
}

// ---- cores

/// v1: `handover_tail_and_successor_protocol`, parts A and C.
#[test]
fn only_the_successor_that_was_named_is_welcome() {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    t.spawn(core, 1, Kind::Terminal);
    let first = secret(&t.ask(core, &ToHolder::Goodbye(Leave::Successor))).expect("a secret for it");
    assert!(t.is_open(core), "the holder doesn't close first");
    t.say(core, &input(1, 0, b"after goodbye"));
    t.settle();
    assert!(t.kid(1).got.is_empty() && t.hear(core).is_empty(), "nothing is heard after the last word");
    t.hang_up(core);
    t.settle();
    assert!(!t.is_open(core));

    let hello = |secret| ToHolder::Hello { wire: SPOKEN, secret };
    let mut other = first;
    other[31] ^= 1;
    for wrong in [None, Some(&other)] {
        let core = t.connect();
        assert_eq!(refusals(&t.ask(core, &hello(wrong))), [(None, Code::Reserved)]);
        assert!(t.is_open(core), "it can read why");
    }
    let core = t.connect();
    let news = t.ask(core, &hello(Some(&first)));
    assert_eq!((after(&news), count(&news, |n| matches!(n, News::Child(..)))), (After::Goodbye, 1));
    // it was good for one, and the next secret is another one
    let second = secret(&t.ask(core, &ToHolder::Goodbye(Leave::Successor))).unwrap();
    assert_ne!(first, second);
    let core = t.connect();
    assert_eq!(refusals(&t.ask(core, &hello(Some(&first)))), [(None, Code::Reserved)]);
    // it isn't awaited for ever
    t.pass(SUCCESSOR_WAIT - Duration::from_secs(1));
    let core = t.connect();
    assert_eq!(refusals(&t.ask(core, &hello(None))), [(None, Code::Reserved)]);
    t.pass(Duration::from_secs(1));
    let (core, _) = t.attach();
    assert_eq!(secret(&t.ask(core, &ToHolder::Goodbye(Leave::Stay))), None);
    let (_, news) = t.attach();
    assert_eq!(after(&news), After::Goodbye);
    assert!(t.kid(1).runs());
    let shown = |secret: [u8; 32]| t.world.log.0.iter().any(|l| l.contains(&format!("{secret:?}")));
    assert!(!shown(first) && !shown(second));
}

/// It is named in the older core's last words, and the holder reads them only when another one says `HELLO`.
#[test]
fn a_successor_named_in_the_last_words_is_the_only_one_that_is_welcome() {
    for leave in [Leave::Successor, Leave::Stay] {
        let mut t = Run::new(bounds());
        let (old, _) = t.attach();
        let (stranger, other) = (t.connect(), t.connect());
        t.turn_on(Source::Listener);
        t.say(old, &ToHolder::Goodbye(leave));
        t.say(other, &ToHolder::Hello { wire: SPOKEN, secret: None });
        t.turn_on(Source::Link(other));
        let news = t.hear(other);
        if leave == Leave::Stay {
            assert_eq!(after(&news), After::Goodbye);
            continue;
        }
        let said = secret(&t.hear(old)); // the one that named it still hears the secret
        assert_eq!(refusals(&news), [(None, Code::Reserved)]);
        assert!(t.is_open(stranger), "a refused one ends nobody's link");
        t.hang_up(old);
        t.settle();
        assert_eq!(after(&t.ask(stranger, &ToHolder::Hello { wire: SPOKEN, secret: Some(&said.unwrap()) })), After::Goodbye);
    }
}

#[test]
fn the_mark_and_the_name_of_the_holder_stay() {
    let mut t = Run::new(bounds());
    let (core, news) = t.attach();
    assert_eq!(mark(&news), b"");
    let News::Welcome { instance, .. } = news[0].clone() else { panic!() };
    t.say(core, &ToHolder::Stored { mark: b"epoch 1, revision 7" });
    let (core, news) = t.attach();
    assert_eq!(mark(&news), b"epoch 1, revision 7");
    t.say(core, &ToHolder::Stored { mark: b"8" });
    t.ask(core, &NEW);
    let (_, news) = t.attach();
    assert!(matches!(&news[0], News::Welcome { instance: i, mark, .. } if *i == instance && mark == b"8"));
}

/// The lock of the older version's data: whoever holds a copy of the descriptor holds the lock.
#[test]
fn the_lock_is_kept_through_restarts_and_upgrades() {
    let locks = |news: &[News]| count(news, |n| matches!(n, News::LockHeld(_)));
    let mut t = Run::new(bounds());
    let (core, news) = t.attach();
    assert_eq!(locks(&news), 0);
    let first = t.say_lock(core, 1);
    let news = t.ask(core, &ToHolder::Ping { ask: 0 });
    assert_eq!(news.len(), 1);
    assert_eq!(first.copies(), 1, "the holder has it");
    for upgrade in [false, true, false] {
        if upgrade {
            t.ask(core, &NEW);
        }
        for piece in [1, usize::MAX] {
            t.world.piece = piece;
            let (_, news) = t.attach();
            assert_eq!((locks(&news), first.copies()), (1, 2), "the core has one too");
            assert!(matches!(news[..], [.., News::LockHeld(_), News::Listed]));
            drop(news);
            assert_eq!(first.copies(), 1);
        }
    }
    let (core, _) = t.attach();
    let wrong = t.say_lock(core, NO_FILE);
    t.settle();
    assert_eq!(refusals(&t.hear(core)), [(None, Code::Lock)]);
    assert_eq!((first.copies(), wrong.copies()), (1, 0));
    let second = t.say_lock(core, 2);
    t.settle();
    assert_eq!((first.copies(), second.copies()), (0, 1), "the last one counts");
    t.ask(core, &ToHolder::Goodbye(Leave::EndAll));
    t.hang_up(core);
    t.pass(Duration::from_secs(2));
    assert_eq!(t.over, Some(Over::EndedAll));
}

/// It goes with the first byte that is taken, however often none is.
#[test]
fn the_lock_waits_until_a_byte_is_taken() {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    let lock = t.say_lock(core, 1);
    t.settle();
    let hello = ToHolder::Hello { wire: SPOKEN, secret: None };
    let probe = t.connect();
    t.say(probe, &hello);
    t.settle();
    let before = t.world.links[&probe].down.bytes.len() - 2 * HEADER_BYTES; // the lock's frame and LISTED
    t.hear(probe);
    let core = t.connect();
    t.world.links.get_mut(&core).unwrap().room = before;
    t.say(core, &hello);
    t.settle();
    assert_eq!((t.world.links[&core].down.bytes.len(), lock.copies()), (before, 1));
    t.world.links.get_mut(&core).unwrap().room = usize::MAX;
    t.settle();
    let news = t.hear(core);
    assert!(matches!(news[..], [.., News::LockHeld(_), News::Listed]));
    assert_eq!(lock.copies(), 2);
}

// ---- holders

/// U10: *an upgrade with news unread*.
#[test]
fn an_upgrade_keeps_everything_but_the_links() {
    for next in [Next::Upgraded, Next::Adopts] {
        let mut t = Run::new(bounds());
        t.next = next;
        let (core, _) = t.attach();
        t.spawn(core, 1, Kind::Stdio);
        t.spawn(core, 2, Kind::Terminal);
        t.spawn(core, 3, Kind::Service);
        t.spawn(core, 4, Kind::Stdio);
        t.kid(1).room = 3;
        t.kid(1).print(b"unread");
        t.kid(1).complain(b"oops");
        t.kid(2).print(b"$ ");
        t.kid(4).print(b"last words");
        t.kid(4).exits(exit(4), true);
        t.say(core, &input(1, 0, b"abcdef"));
        t.say(core, &ToHolder::CloseInput { key: key(1), offset: 6 });
        t.pass(Duration::from_secs(3));
        // it reads nothing of this
        t.say(core, &NEW);
        t.settle();
        assert!(!t.is_open(core));
        assert_eq!(t.kid(1).got, b"abc");

        t.kid(1).unread = 0;
        let (core, news) = t.attach();
        assert_eq!(after(&news), After::Upgrade);
        let adopted = next == Next::Adopts;
        let News::Holder(holder) = &news[1] else { panic!() };
        assert_eq!((holder.pid, holder.upgrade_failed.is_some()), (PID, adopted));
        let records: Vec<_> = news.iter().filter_map(|n| if let News::Child(key, kind, r) = n { Some((key.get(), *kind, r.clone())) } else { None }).collect();
        assert_eq!(records.iter().map(|r| (r.0, r.1)).collect::<Vec<_>>(), [(1, Kind::Stdio), (2, Kind::Terminal), (3, Kind::Service), (4, Kind::Stdio)]);
        assert!(records.iter().all(|r| r.2.age_ms == 3000 && r.2.adopted == (adopted && r.0 != 4)), "{records:?}");
        assert_eq!(records[3].2.process, Process::Ended { code: Some(4), signal: None, out_end: 10 });
        assert_eq!(t.kid(1).got, b"abcdef");
        assert!(t.kid(1).got_end && records[0].2.input.accepted == 6);
        for n in [1, 2, 4] {
            t.say(core, &ToHolder::Confirm { key: key(n), offset: 0 });
        }
        t.settle();
        let news = t.hear(core);
        let out = |n| news.iter().find_map(|m| if let News::Output(k, 0, bytes) = m { (*k == key(n)).then(|| bytes.clone()) } else { None }).unwrap();
        assert_eq!((out(1), out(2), out(4)), (b"unread".to_vec(), b"$ ".to_vec(), b"last words".to_vec()));
        assert_eq!(count(&news, |n| matches!(n, News::Errors(_, 0, bytes) if bytes == b"oops")), 1);
        // they still end
        t.kid(1).exits(exit(1), true);
        t.kid(3).exits(exit(3), true);
        t.settle();
        let ended = count(&t.hear(core), |n| matches!(n, News::Child(_, _, r) if matches!(r.process, Process::Ended { .. })));
        assert_eq!(ended, 2);
    }
}

/// The search takes two holders for the same that keep the same bytes. So nothing may follow from where in its memory a buffer
/// is split, and a refused upgrade moves that.
#[test]
fn what_is_kept_comes_in_the_same_pieces_wherever_its_memory_is_split() {
    let [as_it_was, moved] = [false, true].map(|moved| {
        let mut t = Run::new(Bounds { output: 8, ..bounds() });
        let (core, _) = t.attach();
        t.spawn(core, 1, Kind::Stdio).print(b"abcdefgh");
        t.settle();
        t.ask(core, &ToHolder::Confirm { key: key(1), offset: 6 });
        t.kid(1).print(b"ijklmn");
        t.settle();
        if moved {
            t.world.upgrades = false;
            t.ask(core, &NEW);
        }
        let (core, _) = t.attach();
        let news = t.ask(core, &ToHolder::Confirm { key: key(1), offset: 6 });
        news.into_iter().filter_map(|n| if let News::Output(_, at, bytes) = n { Some((at, bytes)) } else { None }).collect::<Vec<_>>()
    });
    assert_eq!(as_it_was, [(6, b"ghijklmn".to_vec())]);
    assert_eq!(moved, as_it_was);
}

/// U10: *an upgrade refused with its code*. The link goes on with all that was sent on it.
#[test]
fn a_refused_upgrade_changes_nothing() {
    let mut t = Run::new(bounds());
    t.world.upgrades = false;
    let (core, _) = t.attach();
    t.spawn(core, 1, Kind::Stdio);
    t.kid(1).room = 3;
    t.ask(core, &input(1, 0, b"abcdef"));
    t.kid(1).print(b"0123");
    t.kid(1).complain(b"err");
    t.settle();
    t.say(core, &NEW);
    t.say(core, &input(1, 6, b"g"));
    t.kid(1).print(b"456");
    t.settle();
    let news = t.hear(core);
    assert_eq!(refusals(&news), [(None, Code::Upgrade)]);
    let out: Vec<_> = news.iter().filter_map(|n| if let News::Output(_, at, b) = n { Some((*at, b.clone())) } else { None }).collect();
    assert_eq!(out, [(0, b"0123".to_vec()), (4, b"456".to_vec())]);
    assert_eq!(count(&news, |n| matches!(n, News::Errors(..))), 1);
    while std::mem::take(&mut t.kid(1).unread) > 0 {
        t.settle();
    }
    assert_eq!(t.kid(1).got, b"abcdefg");
    let (core, records) = t.records();
    assert_eq!(records[&key(1)].input.state, InputState::Open);
    let news = t.ask(core, &ToHolder::Confirm { key: key(1), offset: 0 });
    assert!(matches!(&news[..], [News::Output(_, 0, bytes), News::Errors(_, 0, err)] if bytes == b"0123456" && err == b"err"), "{news:?}");
    t.world.upgrades = true;
    t.ask(core, &NEW);
    assert_eq!(after(&t.attach().1), After::Upgrade);
}

/// U10: *an upgrade asked by a stranger*.
#[test]
fn only_the_attached_core_asks_for_an_upgrade_and_not_while_a_child_starts() {
    let mut t = Run::new(bounds());
    let stranger = t.connect();
    assert_eq!(refusals(&t.ask(stranger, &NEW)), [(None, Code::NotAttached)]);
    let (old, _) = t.attach();
    let (core, _) = t.attach();
    t.say(old, &NEW);
    t.ask(core, &ToHolder::Spawn { key: key(1), launch: launch(Kind::Service) });
    assert_eq!(refusals(&t.ask(core, &NEW)), [(None, Code::Busy)]);
    t.kid(1).start = Some(Started::Running(program(key(1))));
    t.settle();
    t.ask(core, &NEW);
    let (_, news) = t.attach();
    assert_eq!((after(&news), count(&news, |n| matches!(n, News::Child(..)))), (After::Upgrade, 1));
}

/// U10: *an upgrade slower than the core waits*. A core that attaches meanwhile finds the old holder or the new one.
#[test]
fn what_is_queued_is_sent_before_an_upgrade() {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    t.world.links.get_mut(&core).unwrap().room = 30;
    for ask in 0..3 {
        t.say(core, &ToHolder::Ping { ask });
    }
    t.say(core, &NEW);
    t.settle();
    assert!(t.is_open(core), "the answers aren't sent yet");
    let mut pongs = 0;
    while t.is_open(core) {
        pongs += t.hear(core).len();
        t.settle();
    }
    pongs += t.hear(core).len();
    assert_eq!((pongs, after(&t.attach().1)), (3, After::Upgrade));

    // the core gave up waiting, and another one takes its place first
    let (core, _) = t.attach();
    t.world.links.get_mut(&core).unwrap().room = 0;
    t.say(core, &ToHolder::Ping { ask: 1 });
    t.say(core, &NEW);
    t.settle();
    let (core, news) = t.attach();
    assert_eq!(after(&news), After::Crash);
    t.pass(FLUSH_WAIT);
    assert!(t.is_open(core), "what the older one asked for is over");
}

/// v1: `upgrade.odin:95`. What was queued for a core and has left the tail since is nowhere else.
#[test]
fn an_upgrade_is_refused_if_the_core_doesnt_read_and_it_loses_nothing() {
    let mut t = Run::new(Bounds { output: 10, ..bounds() });
    let (core, _) = t.attach();
    t.spawn(core, 1, Kind::Terminal);
    t.world.links.get_mut(&core).unwrap().room = 0;
    let all: Vec<u8> = (0..60).collect();
    t.kid(1).print(&all[..30]);
    t.settle();
    assert!(t.kid(1).out.is_empty(), "three times what is kept of it is on its way");
    t.say(core, &NEW);
    t.pass(FLUSH_WAIT - Duration::from_millis(1));
    t.kid(1).print(&all[30..]);
    t.pass(Duration::from_millis(1));
    assert!(t.is_open(core));
    assert!(t.hear(core).is_empty());
    t.world.links.get_mut(&core).unwrap().room = usize::MAX;
    t.settle();
    let news = t.hear(core);
    assert_eq!(refusals(&news), [(None, Code::Busy)]);
    let printed: Vec<u8> = news.iter().filter_map(|n| if let News::Output(_, _, bytes) = n { Some(bytes.clone()) } else { None }).flatten().collect();
    assert_eq!(printed, all);
    // it reads now, so it can ask again
    t.ask(core, &NEW);
    assert_eq!(after(&t.attach().1), After::Upgrade);
}

/// *Prove first* 3: such a one may have the only copies.
#[test]
fn a_holder_that_adopted_does_no_upgrade_and_starts_no_core() {
    let mut t = Run::new(bounds());
    t.next = Next::Adopts;
    let (core, _) = t.attach();
    t.spawn(core, 1, Kind::Terminal);
    t.ask(core, &ToHolder::Supervise(Supervise::Watch { program: "/core" }));
    t.ask(core, &NEW);
    // nor the one that was watched before
    t.pass(Duration::from_secs(120));
    let (core, _) = t.attach();
    assert_eq!(refusals(&t.ask(core, &NEW)), [(None, Code::Upgrade)]);
    let news = t.ask(core, &ToHolder::Supervise(Supervise::Watch { program: "/core" }));
    assert!(matches!(&news[..], [News::Supervision(s)] if s.attached && s.gave_up), "and says so");
    t.hang_up(core);
    let window = t.connect();
    t.world.windows.insert(window);
    let news = t.ask(window, &ToHolder::Supervise(Supervise::UsePrevious));
    assert!(matches!(&news[..], [News::Supervision(s)] if s.gave_up));
    t.pass(Duration::from_secs(600));
    assert!(t.world.cores_started.0.is_empty());
    // it ends with its sessions
    assert_eq!(t.over, None);
    let (core, _) = t.attach();
    t.ask(core, &ToHolder::Release { key: key(1) });
    t.ask(core, &ToHolder::Goodbye(Leave::Stay));
    t.hang_up(core);
    t.pass(Duration::from_secs(11));
    assert_eq!(t.over, Some(Over::Idle));
}

// ---- the end

/// v1: `shutdown_and_idle_exit`.
#[test]
fn it_ends_when_nobody_needs_it() {
    let ten = Duration::from_secs(10);
    let mut t = Run::new(bounds());
    t.pass(ten - Duration::from_millis(1));
    assert_eq!(t.over, None);
    t.pass(Duration::from_millis(1));
    assert_eq!(t.over, Some(Over::Idle));

    let mut t = Run::new(bounds());
    t.pass(ten / 2);
    let (core, _) = t.attach();
    t.pass(ten);
    t.ask(core, &ToHolder::Ping { ask: 1 });
    t.spawn(core, 1, Kind::Service);
    t.ask(core, &ToHolder::Goodbye(Leave::Stay));
    t.hang_up(core);
    t.pass(100 * ten);
    assert_eq!(t.over, None, "a child runs");
    t.kid(1).exits(exit(0), true);
    t.pass(100 * ten);
    assert_eq!(t.over, None, "nobody knows yet how it ended");
    let (core, _) = t.attach();
    t.ask(core, &ToHolder::Release { key: key(1) });
    t.pass(ten);
    assert_eq!(t.over, None, "a core is there");
    t.ask(core, &ToHolder::Goodbye(Leave::Stay));
    t.hang_up(core);
    t.pass(ten);
    assert_eq!(t.over, Some(Over::Idle));

    // a core that connects at the last moment
    let mut t = Run::new(bounds());
    t.pass(ten - Duration::from_millis(1));
    let core = t.connect();
    t.say(core, &ToHolder::Hello { wire: SPOKEN, secret: None });
    t.world.now = t.world.now.after(Duration::from_millis(1));
    t.turn_with(&[]);
    assert_eq!(t.over, None);
    t.settle();
    assert!(matches!(t.hear(core)[..], [News::Welcome { .. }, ..]));
}

#[test]
fn everything_ends_within_a_limit_when_a_core_asks() {
    // (they end by themselves, they have to be killed, one can't even be killed)
    for (stubborn, stuck, longest) in [(false, false, 0), (true, false, 1), (true, true, 2)] {
        let mut t = Run::new(bounds());
        let (core, _) = t.attach();
        for (n, kind) in [(1, Kind::Terminal), (2, Kind::Service), (3, Kind::Stdio)] {
            t.spawn(core, n, kind);
            t.kid(n).stubborn = stubborn;
        }
        t.kid(3).stuck = stuck;
        t.spawn(core, 4, Kind::Stdio);
        t.kid(4).exits(exit(0), true);
        t.ask(core, &ToHolder::Spawn { key: key(5), launch: launch(Kind::Stdio) });
        let other = t.connect();
        t.settle();
        let start = t.world.now;
        t.say(core, &ToHolder::Goodbye(Leave::EndAll));
        // who comes now isn't let in any more
        t.turn_with(&[]);
        t.settle();
        let late = t.connect();
        assert!(!t.world.listening && !t.is_open(other) && !t.is_open(late));
        assert!(matches!(t.hear(core)[..], [.., News::Bye(None)]), "it hears that it is done");
        t.hang_up(core);
        if stubborn {
            assert_eq!(t.kid(1).signals, [(1, Whom::Process)]);
            assert_eq!((t.kid(2).signals.clone(), t.kid(3).signals.clone()), (vec![(15, Whom::Group)], vec![(15, Whom::Group)]));
        }
        t.settle();
        while t.over.is_none() {
            t.world.now = t.holder.as_ref().unwrap().next_deadline().unwrap();
            t.turn_with(&[]);
            t.settle();
        }
        assert_eq!(t.over, Some(Over::EndedAll));
        assert_eq!(t.world.now, start.after(Duration::from_secs(longest)));
        assert_eq!(t.world.kids.len(), usize::from(stuck));
        assert!(t.world.cores_started.0.is_empty());
    }
}

/// One that says something while it cleans up would be ended by that if nobody had its pipes any more. They are closed when
/// it has ended, or when its time is over.
#[test]
fn who_is_told_to_end_can_still_speak() {
    for in_time in [true, false] {
        let mut t = Run::new(bounds());
        let (core, _) = t.attach();
        for (n, kind) in [(1, Kind::Terminal), (2, Kind::Service), (3, Kind::Stdio)] {
            t.spawn(core, n, kind);
            t.kid(n).stubborn = true;
        }
        t.kid(3).stuck = true;
        t.ask(core, &ToHolder::Goodbye(Leave::EndAll));
        t.hang_up(core);
        t.settle();
        assert_eq!(t.kid(3).signals, [(15, Whom::Group)]);
        assert!(t.kid(1).closed && !t.kid(2).closed && !t.kid(3).closed, "a terminal is hung up by that");
        // more than is kept of it, and nobody wants it
        t.kid(3).print(&vec![b'x'; 3 << 20]);
        t.kid(3).complain(&vec![b'x'; 3 << 20]);
        t.settle();
        assert!(t.kid(3).out.is_empty() && t.kid(3).err.is_empty(), "it is never kept waiting");
        if in_time {
            t.kid(3).exits(exit(0), true);
            t.settle();
            assert!(!t.world.kids.contains_key(&key(3)), "it was closed and forgotten");
        } else {
            t.pass(Duration::from_secs(1));
            assert_eq!((t.kid(3).signals.last().copied(), t.kid(3).closed), (Some((9, Whom::Group)), true));
        }
    }
}

/// It was the older core's last word, and a newer one is there already.
#[test]
fn the_end_of_everything_isnt_undone_by_a_newer_core() {
    let mut t = Run::new(bounds());
    let (old, _) = t.attach();
    t.spawn(old, 1, Kind::Terminal);
    let new = t.connect();
    t.turn_on(Source::Listener);
    t.say(old, &ToHolder::Goodbye(Leave::EndAll));
    t.say(new, &ToHolder::Hello { wire: SPOKEN, secret: None });
    t.turn_on(Source::Link(new));
    t.settle();
    assert!(!t.is_open(new) && t.hear(new).is_empty());
    assert_eq!(secret(&t.hear(old)), None, "and who asked for it hears that it is done");
    t.hang_up(old);
    t.settle();
    assert_eq!((t.over, t.world.kids.len()), (Some(Over::EndedAll), 0));
}

/// Another `GOODBYE` than the last word of the attached core can't be: here from one that has said it already.
#[test]
fn a_core_that_left_and_doesnt_close_is_closed() {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    t.spawn(core, 1, Kind::Service);
    t.ask(core, &ToHolder::Goodbye(Leave::Stay));
    t.say(core, &ToHolder::Goodbye(Leave::EndAll));
    t.pass(Duration::from_secs(4));
    assert!(t.is_open(core));
    t.pass(Duration::from_secs(1));
    assert!(!t.is_open(core) && t.kid(1).runs() && t.over.is_none());
    let old = Versions { oldest: 1, newest: 1 };
    let core = t.connect();
    t.ask(core, &ToHolder::Hello { wire: old, secret: None });
    t.say(core, &ToHolder::Hello { wire: SPOKEN, secret: None });
    t.settle();
    assert!(t.hear(core).is_empty(), "a refused HELLO was the only one");
}

// ---- nothing is to be kept

const DONT_KEEP: ToHolder<'static> = ToHolder::Keep { sessions: false };

/// One of each kind, and none of them ends by itself.
fn with_three() -> (Run, LinkId) {
    let mut t = Run::new(bounds());
    let (core, news) = t.attach();
    assert!(keeps(&news), "that is how a holder begins");
    for (n, kind) in [(1, Kind::Terminal), (2, Kind::Service), (3, Kind::Stdio)] {
        t.spawn(core, n, kind).stubborn = true;
    }
    (t, core)
}
fn keeps(news: &[News]) -> bool {
    news.iter().find_map(|n| if let News::Holder(record) = n { Some(record.keeps_sessions) } else { None }).expect("the holder says what it is")
}
fn children(news: &[News]) -> usize {
    count(news, |n| matches!(n, News::Child(..)))
}

/// How each child stands, in a core's list.
fn stands(news: &[News]) -> Vec<Process> {
    news.iter().take_while(|n| !matches!(n, News::Listed)).filter_map(|n| if let News::Child(_, _, record) = n { Some(record.process.clone()) } else { None }).collect()
}
fn by_signal(signal: i32, out_end: u64) -> Process {
    Process::Ended { code: None, signal: Some(signal), out_end }
}

/// However the core goes, and also if it said so with its last breath. They have a second to end by themselves, and the holder
/// stays: it still brings back a core that crashed. It forgets none of them, for only a core knows what one was for: the next one
/// hears of each that it ran, what it said last, and how it ended.
#[test]
fn with_nothing_to_keep_the_children_end_with_their_core() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum End {
        Crash,
        Stay,
        Replaced,
        NoSuccessor,
    }
    for end in [End::Crash, End::Stay, End::Replaced, End::NoSuccessor] {
        let (mut t, core) = with_three();
        // (one that is starting, one that ends when it is told to, and one that ended by itself)
        t.ask(core, &ToHolder::Spawn { key: key(4), launch: launch(Kind::Stdio) });
        t.spawn(core, 5, Kind::Terminal);
        t.spawn(core, 6, Kind::Stdio).exits(exit(6), true);
        t.settle();
        t.ask(core, &ToHolder::Supervise(Supervise::Watch { program: "/core" }));
        t.say(core, &DONT_KEEP);
        let mut last = None;
        match end {
            End::Crash => t.hang_up(core),
            End::Stay | End::NoSuccessor => {
                t.say(core, &ToHolder::Goodbye(if end == End::Stay { Leave::Stay } else { Leave::Successor }));
                t.settle();
                t.hang_up(core);
            }
            End::Replaced => {
                let (next, news) = t.attach();
                assert_eq!((keeps(&news), stands(&news).len()), (false, 6), "the next one is told of all that end");
                last = Some(next);
            }
        }
        t.settle();
        if end == End::NoSuccessor {
            t.pass(Duration::from_millis(9_999));
            t.kid(4).start = Some(Started::Running(program(key(4))));
            t.pass(Duration::from_millis(10_000));
            assert!((1..=5).all(|n| t.kid(n).signals.is_empty()), "it is awaited");
            t.pass(Duration::from_millis(1));
        }
        let told = [1, 2, 3].map(|n| t.kid(n).signals.clone());
        assert_eq!(told, [vec![(1, Whom::Process)], vec![(15, Whom::Group)], vec![(15, Whom::Group)]], "{end:?}");
        t.kid(3).print(b"still cleaning up");
        t.kid(1).print(b"hangup");
        t.pass(Duration::from_millis(999));
        assert!((1..=3).all(|n| t.kid(n).runs()));
        t.pass(Duration::from_millis(1));
        assert!((1..=3).all(|n| !t.kid(n).runs()), "{end:?}: {:?}", t.world.kids);
        assert_eq!((t.over, t.world.listening), (None, true));
        t.pass(Duration::from_secs(5));
        assert_eq!(t.world.cores_started.0.len(), usize::from(matches!(end, End::Crash | End::NoSuccessor)), "{end:?}");

        last.into_iter().for_each(|last| t.hang_up(last));
        let (core, news) = t.attach();
        let fourth = if end == End::NoSuccessor { by_signal(15, 0) } else { Process::Failed { step: Step::Program, errno: 0 } };
        let wanted = [by_signal(9, 6), by_signal(9, 0), by_signal(9, 17), fourth, by_signal(1, 0), Process::Ended { code: Some(6), signal: None, out_end: 0 }];
        assert_eq!(stands(&news), wanted, "{end:?}");
        let said = t.ask(core, &ToHolder::Confirm { key: key(3), offset: 0 });
        assert!(matches!(&said[..], [News::Output(_, 0, bytes)] if bytes == b"still cleaning up"), "{said:?}");
        // and that is the end of it
        (1..=6).for_each(|n| t.say(core, &ToHolder::Release { key: key(n) }));
        assert!(refusals(&t.ask(core, &ToHolder::Ping { ask: 1 })).is_empty());
        assert!(t.world.kids.is_empty(), "{:?}", t.world.kids);
    }
}

/// Whichever comes first: that its core is gone, or that a core lets go of it.
#[test]
fn whoever_is_ended_gets_no_more_time_when_a_core_lets_go_of_it() {
    for is_let_go_first in [false, true] {
        let (mut t, mut core) = with_three();
        t.ask(core, &DONT_KEEP);
        if !is_let_go_first {
            t.hang_up(core);
            (core, _) = t.attach();
        }
        t.ask(core, &ToHolder::Release { key: key(1) });
        t.hang_up(core);
        t.pass(Duration::from_secs(1));
        assert!(!t.world.kids.contains_key(&key(1)), "let go of first: {is_let_go_first}");
    }
}

/// Nobody comes any more: what is known of those that ended keeps the holder for no longer than nothing would. The next one has
/// another name, so nobody takes what it doesn't know for something that never was.
#[test]
fn what_ended_with_its_core_keeps_no_holder() {
    for keeps in [false, true] {
        let mut t = Run::new(bounds());
        let (core, _) = t.attach();
        t.spawn(core, 1, Kind::Stdio);
        t.spawn(core, 2, Kind::Terminal).stubborn = true;
        t.kid(1).exits(exit(0), true);
        t.settle();
        if !keeps {
            t.ask(core, &DONT_KEEP);
        }
        t.ask(core, &ToHolder::Goodbye(Leave::Stay));
        t.hang_up(core);
        t.pass(Duration::from_millis(10_999));
        assert_eq!(t.over, None, "one ran for a second more");
        t.pass(Duration::from_millis(1));
        assert_eq!(t.over, (!keeps).then_some(Over::Idle));
    }
}

/// Only for a core that is awaited: a successor that was named, or whoever comes to a holder that has just replaced itself. That
/// one hears how it is, and with it they end, unless it says otherwise.
#[test]
fn with_nothing_to_keep_the_children_wait_for_a_core_that_is_awaited() {
    for upgrade in [false, true] {
        let (mut t, core) = with_three();
        t.ask(core, &DONT_KEEP);
        let next = if upgrade {
            t.ask(core, &NEW);
            None
        } else {
            let next = secret(&t.ask(core, &ToHolder::Goodbye(Leave::Successor)));
            t.hang_up(core);
            next
        };
        t.pass(Duration::from_secs(19));
        let core = t.connect();
        let news = t.ask(core, &ToHolder::Hello { wire: SPOKEN, secret: next.as_ref() });
        assert_eq!((keeps(&news), children(&news)), (false, 3));
        t.pass(Duration::from_secs(2));
        assert!((1..=3).all(|n| t.kid(n).signals.is_empty()), "it came, so nobody ends when the time is over");
        t.hang_up(core);
        t.pass(Duration::from_secs(1));
        assert!((1..=3).all(|n| !t.kid(n).runs()));
    }
    // the one that was awaited doesn't come to the new holder
    let (mut t, core) = with_three();
    t.ask(core, &DONT_KEEP);
    t.ask(core, &NEW);
    t.pass(Duration::from_secs(21));
    assert!((1..=3).all(|n| !t.kid(n).runs()));
}

/// It said `HELLO` in time, and the holder looks only when the time is over. (Without a core to watch over there is no other
/// deadline.) It stands at the door then, or was let in just now, or so long ago that it had to say it by the same moment. Or eight
/// others who only knocked have all the places.
#[test]
fn whoever_came_in_time_finds_its_children() {
    for how in ["at the door", "let in just now", "let in before", "behind others"] {
        let (mut t, core) = with_three();
        t.ask(core, &DONT_KEEP);
        let next = secret(&t.ask(core, &ToHolder::Goodbye(Leave::Successor)));
        t.hang_up(core);
        t.pass(Duration::from_secs(15));
        let others: Vec<_> = (0..if how == "behind others" { 8 } else { 0 }).map(|_| t.connect()).collect();
        t.settle();
        let before = (how == "let in before").then(|| t.connect());
        t.settle();
        t.pass(Duration::from_millis(4_999));
        others.into_iter().for_each(|other| t.hang_up(other));
        let core = before.unwrap_or_else(|| t.connect());
        if how == "let in just now" {
            t.turn_on(Source::Listener);
        }
        t.say(core, &ToHolder::Hello { wire: SPOKEN, secret: next.as_ref() });
        t.world.now = t.world.now.after(Duration::from_millis(1));
        t.turn_with(&[]);
        t.settle();
        assert!((1..=3).all(|n| t.kid(n).signals.is_empty()), "{how}: it was there in time");
        assert_eq!(children(&t.hear(core)), 3, "{how}");
    }
}

#[test]
fn what_was_said_last_of_keeping_counts() {
    let (mut t, core) = with_three();
    t.ask(core, &DONT_KEEP);
    t.say(core, &ToHolder::Keep { sessions: true });
    t.hang_up(core);
    t.pass(Duration::from_secs(60));
    let (_, news) = t.attach();
    assert_eq!((keeps(&news), children(&news)), (true, 3));
}

/// Whoever ends has a time for it, and a next holder wouldn't know of that. It doesn't matter who let go of it, nor how.
#[test]
fn there_is_no_upgrade_while_a_child_is_ended() {
    let busy = |t: &mut Run, core| assert_eq!(refusals(&t.ask(core, &NEW)), [(None, Code::Busy)]);
    // with its core
    let (mut t, core) = with_three();
    t.ask(core, &DONT_KEEP);
    t.hang_up(core);
    let (core, _) = t.attach();
    busy(&mut t, core);
    t.pass(Duration::from_secs(1));
    t.ask(core, &NEW);
    let (_, news) = t.attach();
    assert_eq!((after(&news), keeps(&news), children(&news)), (After::Upgrade, false, 3), "what became of them goes along");
    // a terminal that was closed and stays, and one of another kind that can't even be killed
    for n in [1, 3] {
        let (mut t, core) = with_three();
        t.kid(n).stuck = n == 3;
        t.ask(core, &ToHolder::Release { key: key(n) });
        busy(&mut t, core);
        t.pass(Duration::from_secs(4));
        busy(&mut t, core);
        if n == 3 {
            t.kid(n).stuck = false;
            t.kid(n).exits(Exit { code: None, signal: Some(9) }, true);
        }
        t.pass(Duration::from_secs(1));
        t.ask(core, &NEW);
        assert_eq!(after(&t.attach().1), After::Upgrade);
    }
}
