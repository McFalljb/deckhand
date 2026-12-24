//! Who is the core, and what one link can do to another.

use std::time::Duration;

use deckhand_holder::Bounds;
use deckhand_holder_wire::Versions;
use deckhand_holder_wire::frame::Type;
use deckhand_holder_wire::io::{Source, Started};
use deckhand_holder_wire::launch::Kind;
use deckhand_holder_wire::limits::*;
use deckhand_holder_wire::message::{Code, Leave, Needs, Supervise, ToHolder, Whom};
use deckhand_holder_wire::record::{After, Process};

use crate::world::*;
use crate::{after, count, refusals};

fn hello(wire: Versions) -> ToHolder<'static> {
    ToHolder::Hello { wire, secret: None }
}

/// U10: *a dead core's unread frames*, *two cores alive*, *an older core after the newer one has left*.
#[test]
fn the_newest_core_counts_and_what_an_older_one_said_is_done_first() {
    let mut t = Run::new(bounds());
    let (old, _) = t.attach();
    t.spawn(old, 1, Kind::Stdio);
    // it says this, and the next one is there before the holder reads it
    t.say(old, &input(1, 0, b"one"));
    let new = t.connect();
    t.say(new, &hello(SPOKEN));
    // the holder hears of the newer one first
    t.turn_on(Source::Listener);
    assert_eq!(t.kid(1).got, b"");
    t.turn_on(Source::Link(new));
    assert_eq!(t.kid(1).got, b"one", "what the older one said is done");
    let news = t.hear(new);
    let accepted = news.iter().find_map(|n| if let News::Child(_, _, r) = n { Some(r.input.accepted) } else { None });
    assert_eq!(accepted, Some(3), "and the newer one is told so");
    assert_eq!(after(&news), After::Crash);

    assert!(!t.is_open(old));
    t.say(old, &input(1, 3, b"two"));
    t.settle();
    assert_eq!(t.kid(1).got, b"one", "nothing it says later is heard");
    t.hang_up(new);
    t.settle();
    t.say(old, &input(1, 3, b"two"));
    t.settle();
    assert_eq!(t.kid(1).got, b"one", "not even when the newer one has left");
}

/// U10: *a stranger's frames, closed unread*.
#[test]
fn who_never_said_hello_is_closed_unread() {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    t.spawn(core, 1, Kind::Stdio);
    let stranger = t.connect();
    t.settle();
    t.raw(stranger, &frame(&hello(SPOKEN))[..10], None);
    t.settle();
    let new = t.connect();
    t.say(new, &hello(SPOKEN));
    // all of its words are there now, but the newer one is heard first
    let mut rest = frame(&hello(SPOKEN)).split_off(10);
    rest.extend(frame(&input(1, 0, b"stranger")));
    t.raw(stranger, &rest, None);
    t.turn_on(Source::Listener);
    t.turn_on(Source::Link(new));
    assert!(!t.is_open(stranger));
    t.settle();
    assert_eq!(t.kid(1).got, b"");
    assert!(t.hear(stranger).is_empty(), "nor is it answered");
    assert!(t.is_open(new));
}

/// U10: *half a frame*.
#[test]
fn half_a_frame_is_nothing() {
    let mut t = Run::new(bounds());
    let (old, _) = t.attach();
    t.spawn(old, 1, Kind::Stdio);
    t.say(old, &input(1, 0, b"one"));
    t.raw(old, &frame(&input(1, 3, b"two"))[..23], None);
    t.hang_up(old);
    let (_, records) = t.records();
    assert_eq!((t.kid(1).got.clone(), records[&key(1)].input.accepted), (b"one".to_vec(), 3));
}

#[test]
fn frames_come_in_any_pieces() {
    for piece in [1, 2, 7, 20, 21, 22, 1000] {
        let mut t = Run::new(bounds());
        t.world.piece = piece;
        let (core, _) = t.attach();
        t.spawn(core, 1, Kind::Stdio);
        let text: Vec<u8> = (0..500).map(|i| i as u8).collect();
        t.say(core, &input(1, 0, &text));
        assert_eq!(count(&t.ask(core, &ToHolder::Ping { ask: 7 }), |n| matches!(n, News::Pong(7))), 1);
        assert_eq!(t.kid(1).got, text);
        t.kid(1).print(&text);
        t.settle();
        let out: Vec<u8> = t.hear(core).into_iter().flat_map(|n| if let News::Output(_, _, bytes) = n { bytes } else { vec![] }).collect();
        assert_eq!(out, text);
    }
}

/// v1: `connection_admission_ping_and_rejoin`.
#[test]
fn who_doesnt_say_hello_in_time_or_at_first_is_closed() {
    let mut t = Run::new(bounds());
    // one byte at a time doesn't make it longer
    let slow = t.connect();
    let words = frame(&hello(SPOKEN));
    let start = t.world.now;
    for byte in &words[..15] {
        t.raw(slow, &[*byte], None);
        t.pass(Duration::from_millis(400));
    }
    assert!(!t.is_open(slow) && t.world.now >= start.after(HELLO_WAIT));

    // another message than HELLO is judged by its header, and so is one that is too long
    let early = t.connect();
    t.raw(early, &frame(&input(1, 0, &[0; 1000]))[..HEADER_BYTES], None);
    t.settle();
    assert_eq!(refusals(&t.hear(early)), [(None, Code::NotAttached)]);
    // nor is there a second try after one that can't be read
    let wrong = t.connect();
    for _ in 0..1000 {
        t.raw(wrong, &crate::world::wrong(Type::Hello, 0, 0, b""), None);
    }
    t.say(wrong, &hello(SPOKEN));
    t.settle();
    assert_eq!(refusals(&t.hear(wrong)), [(None, Code::Message)]);
    let long = t.connect();
    t.raw(long, &[&(18 + GREETING_MAX as u32).to_le_bytes()[..], &[Type::Hello as u8], &[0; 16]].concat(), None);
    t.settle();
    assert!(!t.is_open(long) && t.hear(long).is_empty());
}

/// U10: *a core whose wire version is too old*. And one that is too new for the holder may ask for an upgrade, and nothing else.
#[test]
fn two_versions() {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    let kid = t.spawn(core, 1, Kind::Stdio);
    kid.print(b"x");
    let old = t.connect();
    let news = t.ask(old, &hello(Versions { oldest: 1, newest: 1 }));
    assert_eq!(refusals(&news), [(None, Code::Wire)]);
    assert!(t.is_open(core), "nobody else is touched");
    assert!(t.is_open(old), "it has time to read why");
    t.pass(Duration::from_secs(6));
    assert!(!t.is_open(old));

    for (theirs, wire) in [((1, 2), 2), ((2, 9), 3), ((3, 3), 3)] {
        let core = t.connect();
        let news = t.ask(core, &hello(Versions { oldest: theirs.0, newest: theirs.1 }));
        assert!(matches!(news[..], [News::Welcome { wire: w, .. }, .., News::Listed] if w == wire), "{theirs:?}: {news:?}");
    }

    let new = t.connect();
    let ahead = Versions { oldest: 4, newest: 9 };
    let news = t.ask(new, &hello(ahead));
    assert!(matches!(news[..], [News::Welcome { wire: 3, .. }]), "nothing it might not understand: {news:?}");
    t.kid(1).print(b"y");
    t.settle();
    t.kid(1).exits(exit(0), true);
    t.settle();
    assert!(t.hear(new).is_empty());
    assert_eq!(refusals(&t.ask(new, &ToHolder::Release { key: key(1) })), [(Some(key(1)), Code::Wire)]);
    t.world.upgrades = false;
    assert_eq!(refusals(&t.ask(new, &ToHolder::Upgrade { wire: ahead, program: "/new" })), [(None, Code::Upgrade)]);
    t.world.upgrades = true;
    t.ask(new, &ToHolder::Upgrade { wire: ahead, program: "/new" });
    assert!(!t.is_open(new));
    let (_, records) = t.records();
    assert!(matches!(records[&key(1)].process, Process::Ended { out_end: 2, .. }));
}

#[test]
fn a_silent_core_is_dropped_and_one_that_says_ping_isnt() {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    t.spawn(core, 1, Kind::Stdio);
    for ask in 0..20 {
        t.pass(PING_EVERY);
        assert!(matches!(t.ask(core, &ToHolder::Ping { ask })[..], [News::Pong(n)] if n == ask));
    }
    t.pass(SILENCE_MAX - Duration::from_millis(1));
    assert!(t.is_open(core));
    t.pass(Duration::from_millis(1));
    assert!(!t.is_open(core));
    let (_, news) = t.attach();
    assert_eq!(after(&news), After::Crash);
    assert_eq!(count(&news, |n| matches!(n, News::Child(..))), 1);
}

/// While the machine sleeps the clock stands still, so nothing runs out.
#[test]
fn time_asleep_doesnt_count() {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    t.pass(Duration::from_secs(29));
    // hours later, by any other clock
    t.turn_with(&[]);
    assert!(t.is_open(core));
    assert_eq!(t.holder.as_ref().unwrap().next_deadline(), Some(t.world.now.after(Duration::from_secs(1))));
}

#[test]
fn nonsense_costs_its_link_and_a_bad_message_only_itself() {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    t.spawn(core, 1, Kind::Terminal);
    let plain = written("/x", NO_LIMITS);
    let mut unknown = wrong(Type::Release, 1, 0, b"");
    unknown[4] = 99;
    // of each code that is about one message: what brings it
    for (words, code) in [
        (unknown, Code::Message),
        (wrong(Type::Welcome, 0, 1, &[0; 16]), Code::Message),
        (wrong(Type::Signal, 1, 15, &[3]), Code::Message),
        (wrong(Type::Signal, 1, 64, &[1]), Code::Message),
        (wrong(Type::Resize, 1, 0, &[0; 8]), Code::Message),
        (wrong(Type::Hello, 0, 1 << 32 | 1, b""), Code::Message),
        (wrong(Type::Supervise, 0, 2, b""), Code::Message),
        (wrong(Type::Release, 2, 0, b""), Code::NoChild),
        (wrong(Type::Spawn, 7, 4, &plain), Code::Kind),
        (wrong(Type::Spawn, 7, 9, &plain), Code::Kind),
        (wrong(Type::Spawn, 7, 3, &written("/x", "")), Code::Confinement),
        (wrong(Type::Spawn, 7, 3, &written("/x", r#","confinement":{"net":false}"#)), Code::Confinement),
        (wrong(Type::Spawn, 7, 1, &plain), Code::Launch),
        (wrong(Type::KeepLock, 0, 0, b""), Code::Lock),
        (wrong(Type::CloseInput, 1, 0, b""), Code::Kind),
    ] {
        t.raw(core, &words, None);
        t.settle();
        let news = t.hear(core);
        assert!(matches!(news[..], [News::Refused(_, c)] if c == code), "{code:?}: {news:?}");
    }
    assert_eq!(t.world.started.0, [key(1)], "a kind or a limit it doesn't know starts nothing");
    assert!(t.is_open(core) && t.kid(1).runs());

    t.raw(core, &[0; 21], None);
    t.settle();
    assert!(!t.is_open(core) && t.kid(1).runs());
    // a descriptor that belongs to nothing
    let (core, _) = t.attach();
    let token = token(1);
    t.raw(core, &frame(&ToHolder::Ping { ask: 1 }), Some(token));
    t.settle();
    assert!(!t.is_open(core));
    // another process writes to it
    let (core, _) = t.attach();
    t.say(core, &ToHolder::Signal { key: key(1), signal: 15, whom: Whom::Process });
    t.world.links.get_mut(&core).unwrap().stranger = true;
    t.settle();
    assert!(!t.is_open(core) && t.kid(1).runs() && t.kid(1).signals.is_empty());
}

/// One that writes on and on can't keep a new core waiting: 4 MiB or a second.
#[test]
fn an_older_link_is_read_only_so_long() {
    let mut t = Run::new(bounds());
    let (old, _) = t.attach();
    t.spawn(old, 1, Kind::Stdio);
    let piece = vec![7; PIECE_MAX];
    let pieces = 2 * DRAIN_BYTES_MAX / PIECE_MAX;
    for i in 0..pieces {
        t.say(old, &input(1, (i * PIECE_MAX) as u64, &piece));
    }
    let new = t.connect();
    t.say(new, &hello(SPOKEN));
    t.turn_on(Source::Listener);
    t.turn_on(Source::Link(new)); // all in one turn
    assert!(!t.is_open(old));
    let news = t.hear(new);
    let accepted = news.iter().find_map(|n| if let News::Child(_, _, r) = n { Some(r.input.accepted as usize) } else { None }).unwrap();
    assert!((DRAIN_BYTES_MAX - 2 * PIECE_MAX..=DRAIN_BYTES_MAX).contains(&accepted), "{accepted}");
}

/// Its answers have no room any more. That is no reason not to do what it said before it went, however that is noticed.
#[test]
fn a_full_queue_doesnt_cost_a_core_its_last_words() {
    for way in ["a newer one comes", "it dies", "it takes nothing for too long"] {
        let mut t = Run::new(bounds());
        let (old, _) = t.attach();
        t.spawn(old, 1, Kind::Stdio).print(&vec![8; bounds().queue]);
        t.world.links.get_mut(&old).unwrap().room = 0;
        t.settle();
        t.say(old, &ToHolder::Stored { mark: b"durable" });
        t.say(old, &input(1, 0, b"last"));
        t.say(old, &ToHolder::Upgrade { wire: SPOKEN, program: "/new" });
        t.say(old, &ToHolder::Stored { mark: b"after the last one" });
        match way {
            "it dies" => t.hang_up(old),
            "it takes nothing for too long" => t.pass(SILENCE_MAX),
            _ => {}
        }
        let (_, news) = t.attach();
        assert!(matches!(&news[0], News::Welcome { mark, .. } if mark == b"durable"), "{way}: {:?}", news[0]);
        assert_eq!((t.kid(1).got.as_slice(), after(&news)), (&b"last"[..], After::Crash), "{way}");
    }
}

/// A flood of one can't keep the other waiting for more than what is queued, what one hearing brings, and one turn of each
/// child. The core reads slowly, and is no silent one for that.
#[test]
fn questions_and_news_both_go_forward() {
    let bound = Bounds { queue: 20_000, ..bounds() };
    let limit = bound.queue + 2 * (2 * TURN + 64 * 21);
    for questions_flood in [true, false] {
        let mut t = Run::new(bound);
        let (core, _) = t.attach();
        t.spawn(core, 1, Kind::Terminal);
        t.spawn(core, 2, Kind::Terminal);
        let (mut waits, mut got, mut asked) = (None, 0, 0);
        for second in 0..2000 {
            t.world.links.get_mut(&core).unwrap().room = 700;
            if questions_flood {
                for _ in 0..64 {
                    t.say(core, &ToHolder::Ping { ask: 0 });
                }
            } else if t.kid(1).out.len() < 1 << 20 {
                t.kid(1).print(&vec![1; 1 << 20]);
            }
            if second > 100 && waits.is_none() {
                asked += 1;
                waits = Some(got);
                if questions_flood { t.kid(2).print(b"x") } else { t.say(core, &ToHolder::Ping { ask: 7 }) }
            }
            t.world.now = t.world.now.after(Duration::from_secs(1));
            let ready = t.ready();
            t.turn_with(&ready);
            assert!(t.is_open(core), "it is there, and reads");
            got += t.world.links[&core].down.bytes.len();
            for n in t.hear(core) {
                if matches!(&n, News::Pong(7)) || matches!(&n, News::Output(k, ..) if *k == key(2)) {
                    let ahead = got - waits.take().unwrap();
                    assert!(ahead <= limit, "{ahead} bytes ahead of it");
                }
            }
            assert!(waits.is_none_or(|since| got - since <= limit), "it waits, and {} bytes went before it", got - waits.unwrap());
        }
        assert!(asked > 10, "{asked}");
    }
}
/// One message may be larger than a link's share of a turn. Then it is read in several.
#[test]
fn a_turn_hears_no_more_of_a_link_than_its_share() {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    t.spawn(core, 1, Kind::Terminal);
    t.say(core, &ToHolder::InputIfIdle { key: key(1), ask: 1, needs: Needs::InFront, text: &vec![b'x'; DATA_MAX - 1] });
    let mut waits = t.world.links[&core].up.bytes.len();
    while waits > 0 {
        t.turn_on(Source::Link(core));
        let now = t.world.links[&core].up.bytes.len();
        assert!((1..=256 << 10).contains(&(waits - now)), "{} in one turn", waits - now);
        waits = now;
    }
    t.settle();
    assert!(matches!(t.hear(core)[..], [News::InputResult(_, 1, _)]));
}

/// macOS says of nothing who wrote it once that process is gone. So nothing counts there that a process left unread, and
/// the next core says it again. On Linux it counts.
#[test]
fn whose_words_count_when_a_process_is_gone() {
    for names_the_dead in [true, false] {
        let mut t = Run::new(bounds());
        t.world.names_the_dead = names_the_dead;
        let (core, _) = t.attach();
        t.spawn(core, 1, Kind::Stdio);
        t.say(core, &input(1, 0, b"heard"));
        t.settle();
        t.say(core, &input(1, 5, b", unheard"));
        t.say(core, &ToHolder::Goodbye(Leave::Stay));
        t.hang_up(core);
        t.settle();
        assert!(!t.is_open(core));
        let (core, news) = t.attach();
        assert_eq!(after(&news), if names_the_dead { After::Goodbye } else { After::Crash });
        let accepted = news.iter().find_map(|n| if let News::Child(_, _, r) = n { Some(r.input.accepted) } else { None }).unwrap();
        assert_eq!(accepted, if names_the_dead { 14 } else { 5 });
        t.ask(core, &input(1, accepted, &b"heard, unheard"[accepted as usize..]));
        assert_eq!(t.kid(1).got, b"heard, unheard");
        // whoever waits for BYE is gone in peace on either
        assert!(matches!(t.ask(core, &ToHolder::Goodbye(Leave::Stay))[..], [News::Bye(None)]));
        t.hang_up(core);
        assert_eq!(after(&t.attach().1), After::Goodbye);
    }
}

/// While a window or a program is checked, the holder hears nobody. What came meanwhile was in time.
#[test]
fn time_in_which_the_holder_didnt_listen_costs_nobody_anything() {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    t.ask(core, &ToHolder::Supervise(Supervise::Watch { program: "/core" }));
    // a turn in which nothing but a window is heard, and that takes two seconds
    let check = |t: &mut Run| {
        t.world.pause = Duration::ZERO;
        let window = t.connect();
        t.world.windows.insert(window);
        t.say(window, &ToHolder::Supervise(Supervise::Status));
        t.turn_on(Source::Listener);
        t.world.pause = CHECK_WAIT;
        t.turn_on(Source::Link(window));
        t.world.pause = Duration::ZERO;
        t.hang_up(window);
        let [News::Supervision(s)] = t.hear(window)[..] else { panic!() };
        s
    };
    // a core that says PING just in time
    t.pass(SILENCE_MAX - Duration::from_secs(1));
    t.say(core, &ToHolder::Ping { ask: 1 });
    check(&mut t);
    t.settle();
    assert!(t.is_open(core) && matches!(t.hear(core)[..], [News::Pong(1)]));
    // one that is there and says HELLO just in time
    let next = t.connect();
    t.settle();
    t.pass(HELLO_WAIT - Duration::from_secs(1));
    t.say(next, &hello(SPOKEN));
    check(&mut t);
    t.settle();
    assert!(matches!(t.hear(next)[..], [News::Welcome { .. }, ..]));
    // a successor that comes to the door just in time
    t.ask(next, &ToHolder::Supervise(Supervise::Watch { program: "/core" }));
    let [News::Bye(Some(secret))] = t.ask(next, &ToHolder::Goodbye(Leave::Successor))[..] else { panic!() };
    t.hang_up(next);
    t.pass(Duration::from_secs(19));
    t.world.pause = Duration::ZERO;
    let window = t.connect();
    t.world.windows.insert(window);
    t.turn_on(Source::Listener);
    let successor = t.connect();
    t.say(successor, &ToHolder::Hello { wire: SPOKEN, secret: Some(&secret) });
    t.say(window, &ToHolder::Supervise(Supervise::Status));
    t.world.pause = CHECK_WAIT;
    t.turn_on(Source::Link(window));
    t.world.pause = Duration::ZERO;
    t.settle();
    assert_eq!(after(&t.hear(successor)), After::Goodbye);
    assert!(t.world.cores_started.0.is_empty() && check(&mut t).failures == 0);
}

#[test]
fn a_holder_without_room_for_anything_isnt_made() {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let none = [Bounds { output: 0, ..bounds() }, Bounds { errors: 0, ..bounds() }, Bounds { input: 0, ..bounds() }, Bounds { queue: 0, ..bounds() }];
    let made: Vec<_> = none.into_iter().map(|b| std::panic::catch_unwind(|| drop(Run::new(b))).is_ok()).collect();
    std::panic::set_hook(hook);
    assert_eq!(made, [false; 4]);
}

/// The greeting of a successor has its secret, also when half of it has come.
#[test]
fn a_secret_that_is_still_coming_isnt_shown() {
    let mut t = Run::new(bounds());
    let link = t.connect();
    let words = frame(&ToHolder::Hello { wire: SPOKEN, secret: Some(&[0xA7; 32]) });
    t.raw(link, &words[..words.len() - 1], None);
    t.settle();
    let shown = format!("{:?}", t.holder.as_ref().unwrap());
    assert!(!shown.contains("167, 167") && !shown.to_lowercase().contains("a7a7"));
}

/// Strangers wait at the door, the core doesn't lose its link, and the holder rests meanwhile.
#[test]
fn only_so_many_are_let_in() {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    let crowd: Vec<_> = (0..50).map(|_| t.connect()).collect();
    t.settle();
    assert_eq!((t.world.door.len(), t.is_open(core)), (42, true));
    t.pass(HELLO_WAIT);
    assert_eq!(t.world.door.len(), 34);
    assert!(crowd[..8].iter().all(|l| !t.is_open(*l)) && crowd[8..].iter().all(|l| t.is_open(*l)));

    t.world.door.push_back((t.world.door.back().unwrap().0, Some("another user")));
    t.pass(5 * HELLO_WAIT);
    assert!(t.world.door.is_empty());
}

/// v1: `start_checks_and_accept_emfile`, the second half.
#[test]
fn without_descriptors_the_door_is_left_alone_for_a_moment() {
    let mut t = Run::new(bounds());
    let core = t.connect();
    t.say(core, &hello(SPOKEN));
    t.world.no_descriptors = true;
    let mut turns = 0;
    let end = t.world.now.after(Duration::from_millis(250));
    while t.world.now < end {
        let ready = t.ready();
        if ready.is_empty() {
            t.world.now = t.holder.as_ref().unwrap().next_deadline().unwrap();
        }
        t.turn_with(&ready);
        turns += 1;
    }
    assert!(turns < 10 && t.world.log.0.iter().filter(|l| l.contains("let in")).count() == 1);
    t.world.no_descriptors = false;
    t.pass(Duration::from_millis(100));
    assert!(matches!(t.hear(core)[..], [News::Welcome { .. }, ..]));
}

/// A link that takes nothing holds up nobody, and what waits for it stays within its limit.
#[test]
fn a_core_that_doesnt_read_costs_only_a_bounded_queue() {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    t.spawn(core, 1, Kind::Stdio);
    t.world.links.get_mut(&core).unwrap().room = 10_000;
    let kid = t.kid(1);
    kid.print(&vec![1; 5 << 20]);
    t.settle();
    assert_eq!(t.kid(1).out.len(), 4 << 20, "one buffer is taken, and the child waits");
    // it isn't heard either, so its answers can't pile up
    for ask in 0..100_000 {
        t.say(core, &ToHolder::Ping { ask });
    }
    t.settle();
    let up = |t: &Run| t.world.links[&core].up.bytes.len();
    assert!(up(&t) > 0);
    let before = up(&t);
    t.settle();
    assert_eq!(up(&t), before);
    // it reads again, and gets all of it in order
    let (mut out, mut pongs) = (0, 0);
    while pongs < 100_000 {
        for n in t.hear(core) {
            match n {
                News::Output(_, offset, bytes) => {
                    assert_eq!(offset, out);
                    out += bytes.len() as u64;
                }
                News::Pong(ask) => {
                    assert_eq!(ask, pongs);
                    pongs += 1;
                }
                other => panic!("{other:?}"),
            }
        }
        t.say(core, &ToHolder::Confirm { key: key(1), offset: out });
        t.settle();
    }
    while out < 5 << 20 {
        t.say(core, &ToHolder::Confirm { key: key(1), offset: out });
        t.settle();
        out += t.hear(core).iter().map(|n| if let News::Output(_, _, bytes) = n { bytes.len() as u64 } else { 0 }).sum::<u64>();
    }
}

/// The world breaks a promise while the core's words are done. That costs the link, and nothing else.
#[test]
fn a_mistake_while_a_link_is_served_costs_only_that_link() {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    t.spawn(core, 1, Kind::Terminal);
    // the world stops at this: a shell that is asked for although it isn't the one that was started
    t.kid(1).start = Some(Started::Running(program(key(9))));
    t.say(core, &ToHolder::Front { key: key(1), ask: 1 });
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let ready = t.ready();
    t.holder.as_mut().unwrap().turn(&mut t.world, &ready);
    std::panic::set_hook(hook);
    assert!(t.world.log.0.pop().is_some_and(|l| l.contains("mistake")));
    assert!(!t.is_open(core) && t.kid(1).runs());
    let (core, _) = t.attach();
    assert!(matches!(t.ask(core, &ToHolder::Ping { ask: 1 })[..], [News::Pong(1)]));
}

/// v1: `supervise_needs_a_window`.
#[test]
fn a_window_asks_with_its_first_frame_and_gets_one_answer() {
    let mut t = Run::new(bounds());
    let other = t.connect();
    t.say(other, &ToHolder::Supervise(Supervise::Status));
    t.settle();
    assert!(!t.is_open(other) && t.hear(other).is_empty(), "nobody else is told anything");
    let window = t.connect();
    t.world.windows.insert(window);
    t.world.previous_core = true;
    t.say(window, &ToHolder::Supervise(Supervise::Status));
    t.say(window, &hello(SPOKEN));
    t.settle();
    let news = t.hear(window);
    assert!(matches!(&news[..], [News::Supervision(s)] if !s.attached && s.previous && s.failures == 0 && !s.gave_up), "{news:?}");
    t.hang_up(window);
    t.settle();
    assert!(!t.is_open(window));
    // what the core is, only the core says
    let window = t.connect();
    t.world.windows.insert(window);
    assert_eq!(refusals(&t.ask(window, &ToHolder::Supervise(Supervise::Watch { program: "/x" }))), [(None, Code::NotAttached)]);
}

/// Every message for a child that isn't there: an answer with the asker's number, or a refusal that names the child.
#[test]
fn a_child_that_isnt_there() {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    let key = key(9);
    let size = deckhand_holder_wire::launch::Size { columns: 1, rows: 1, width: 0, height: 0 };
    for words in [
        ToHolder::Confirm { key, offset: 0 },
        input(9, 0, b"x"),
        ToHolder::CloseInput { key, offset: 0 },
        ToHolder::Resize { key, size },
        ToHolder::Signal { key, signal: 1, whom: Whom::Group },
        ToHolder::Release { key },
    ] {
        assert_eq!(refusals(&t.ask(core, &words)), [(Some(key), Code::NoChild)], "{words:?}");
    }
    let news = t.ask(core, &ToHolder::InputIfIdle { key, ask: 43, needs: Needs::InFront, text: b"x" });
    assert!(matches!(news[..], [News::InputResult(_, 43, deckhand_holder_wire::message::InputResult::Gone)]));
    assert!(matches!(t.ask(core, &ToHolder::Front { key, ask: 5 })[..], [News::Front(5, front)] if front.group == 0));
}

/// The last words of a core that writes and dies: the holder may notice first that nobody reads there.
#[test]
fn what_a_core_said_before_it_went_still_counts() {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    t.spawn(core, 1, Kind::Stdio);
    t.kid(1).print(b"news");
    t.say(core, &input(1, 0, b"last"));
    t.say(core, &ToHolder::Goodbye(Leave::Stay));
    t.hang_up(core);
    t.turn_on(Source::Output(key(1)));
    assert!(!t.is_open(core));
    assert_eq!(t.kid(1).got, b"last");
    let (_, news) = t.attach();
    assert_eq!(after(&news), After::Goodbye);
}
