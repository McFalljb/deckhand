//! A core that is gone is started again.

use std::time::Duration;

use deckhand_holder_wire::Moment;
use deckhand_holder_wire::io::LinkId;
use deckhand_holder_wire::launch::Kind;
use deckhand_holder_wire::limits::CHECK_WAIT;
use deckhand_holder_wire::message::{Leave, Supervise, ToHolder};
use deckhand_holder_wire::record::Supervision;

use crate::world::*;

fn s(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}
/// A core that is watched, with a child so that the holder has a reason to stay.
fn watched() -> (Run, LinkId) {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    t.spawn(core, 1, Kind::Service);
    t.ask(core, &ToHolder::Supervise(Supervise::Watch { program: "/core" }));
    (t, core)
}
fn attach(t: &mut Run) -> LinkId {
    let (core, _) = t.attach();
    t.ask(core, &ToHolder::Supervise(Supervise::Watch { program: "/core" }));
    core
}
fn starts(t: &Run, since: Moment) -> Vec<u64> {
    t.world.cores_started.0.iter().filter(|(at, _)| *at >= since).map(|(at, _)| at.since(since).as_secs()).collect()
}
fn window(t: &mut Run, wish: Supervise<'_>) -> Supervision {
    let window = t.connect();
    t.world.windows.insert(window);
    let news = t.ask(window, &ToHolder::Supervise(wish));
    t.hang_up(window);
    let [News::Supervision(s)] = &news[..] else { panic!("{news:?}") };
    *s
}

/// v1: `supervisor_crashes_backoff_health`. And v1's flaw: it left the planned start out of how long it waits, so a core
/// that crashed came back after a minute, and not after a second.
#[test]
fn a_crashed_core_is_started_after_a_second_with_nothing_else_going_on() {
    let (mut t, core) = watched();
    t.hang_up(core);
    let gone = t.world.now;
    t.settle();
    assert_eq!(t.holder.as_ref().unwrap().next_deadline(), Some(gone.after(s(1))));
    t.pass(s(1));
    assert_eq!(starts(&t, gone), [1]);
    assert_eq!(t.world.cores_started.0[0].1, "/core");
}

#[test]
fn it_waits_longer_each_time_and_gives_up_at_the_sixth_failure() {
    let (mut t, core) = watched();
    t.hang_up(core);
    let gone = t.world.now;
    t.pass(s(3600));
    // each one that is started has 20 seconds to attach
    assert_eq!(starts(&t, gone), [1, 1 + 20 + 2, 23 + 20 + 4, 47 + 20 + 8, 75 + 20 + 16]);
    assert_eq!(window(&mut t, Supervise::Status), Supervision { attached: false, failures: 6, gave_up: true, previous: false });

    // the user asks for the one before: at once, whatever failed
    t.world.previous_core = true;
    let asked = t.world.now;
    assert_eq!(window(&mut t, Supervise::UsePrevious), Supervision { attached: false, failures: 0, gave_up: false, previous: true });
    assert_eq!(starts(&t, asked), [0]);
    let core = attach(&mut t);
    assert!(window(&mut t, Supervise::UsePrevious).attached);
    t.pass(s(25));
    assert!(t.is_open(core) && starts(&t, asked) == [0], "one that is there isn't disturbed");
}

/// A core that keeps crashing gives its place to a newer version, which somebody has chosen because of that. So that one has all its
/// tries, also with a holder that has given up. The same one again doesn't get them by saying its name.
#[test]
fn a_core_that_names_another_program_begins_with_no_failures() {
    let (mut t, core) = watched();
    t.hang_up(core);
    t.pass(s(3600));
    let core = attach(&mut t);
    let status = |t: &mut Run| window(t, Supervise::Status);
    assert_eq!(status(&mut t), Supervision { attached: true, failures: 6, gave_up: true, previous: false });
    let said = t.ask(core, &ToHolder::Supervise(Supervise::Watch { program: "/newer" }));
    let none = Supervision { attached: true, failures: 0, gave_up: false, previous: false };
    assert!(matches!(said[..], [News::Supervision(said)] if said == none), "{said:?}");
    let gone = t.world.now;
    t.hang_up(core);
    t.pass(s(3600));
    assert_eq!((starts(&t, gone).len(), status(&mut t).failures), (5, 6));
}

#[test]
fn one_that_couldnt_be_started_has_failed_at_once() {
    let (mut t, core) = watched();
    t.world.cores_start = false;
    t.hang_up(core);
    let gone = t.world.now;
    t.pass(s(3600));
    assert_eq!(starts(&t, gone), [1, 3, 7, 15, 31]);
}

/// Looking at the program can take a while, and the pause begins after that.
#[test]
fn the_pause_begins_when_the_start_has_failed() {
    let (mut t, core) = watched();
    (t.world.cores_start, t.world.pause) = (false, CHECK_WAIT);
    t.hang_up(core);
    let gone = t.world.now;
    t.pass(s(3600));
    let took = CHECK_WAIT.as_secs();
    assert_eq!(starts(&t, gone), [1, 1 + took + 2, 3 + 2 * took + 4, 7 + 3 * took + 8, 15 + 4 * took + 16]);
}

#[test]
fn a_minute_attached_and_the_count_starts_over() {
    let (mut t, mut core) = watched();
    for failures in 1..=3 {
        t.pass(s(5));
        t.hang_up(core);
        t.settle();
        assert_eq!(window(&mut t, Supervise::Status).failures, failures);
        core = attach(&mut t);
    }
    for ask in 0..12 {
        t.pass(s(5));
        t.ask(core, &ToHolder::Ping { ask });
    }
    assert_eq!(window(&mut t, Supervise::Status).failures, 0, "and whoever asks hears that at once");
    let gone = t.world.now;
    t.hang_up(core);
    t.pass(s(1));
    assert_eq!((starts(&t, gone), window(&mut t, Supervise::Status).failures), (vec![1], 1));
}

#[test]
fn a_core_that_said_goodbye_is_not_started_again() {
    let (mut t, core) = watched();
    t.ask(core, &ToHolder::Goodbye(Leave::Stay));
    t.hang_up(core);
    t.pass(s(3600));
    assert!(t.world.cores_started.0.is_empty());
    // nor one that never said what it is
    let (core, _) = t.attach();
    t.hang_up(core);
    t.pass(s(3600));
    assert!(t.world.cores_started.0.is_empty() && t.over.is_none());
}

/// v1: `supervisor_successor_dies`, `supervisor_successor_secret_goes`.
#[test]
fn a_successor_that_never_comes_counts_as_a_crash_and_its_secret_goes() {
    let (mut t, core) = watched();
    t.ask(core, &ToHolder::Goodbye(Leave::Successor));
    t.hang_up(core);
    let gone = t.world.now;
    t.pass(s(21));
    assert_eq!(starts(&t, gone), [21]);
    t.attach(); // without the secret
    // nobody is watched here, so the successor has its full time
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    t.ask(core, &ToHolder::Goodbye(Leave::Successor));
    t.hang_up(core);
    t.pass(s(59));
    assert!(t.over.is_none() && t.world.cores_started.0.is_empty(), "it is kept for it");
    t.pass(s(12));
    assert!(t.over.is_some());
}

/// It is started now, and has no secret.
#[test]
fn the_previous_core_is_welcome_although_a_successor_was_awaited() {
    let (mut t, core) = watched();
    t.ask(core, &ToHolder::Goodbye(Leave::Successor));
    t.hang_up(core);
    t.pass(s(5));
    t.world.previous_core = true;
    let asked = t.world.now;
    window(&mut t, Supervise::UsePrevious);
    assert_eq!(starts(&t, asked), [0]);
    attach(&mut t);
}

/// The holder that takes over awaits the core that asked for that, and the count goes on.
#[test]
fn an_upgrade_doesnt_lose_the_watch() {
    let (mut t, core) = watched();
    t.hang_up(core);
    t.pass(s(1));
    let core = attach(&mut t);
    t.pass(s(1));
    t.ask(core, &ToHolder::Upgrade { wire: SPOKEN, program: "/new" });
    let upgraded = t.world.now;
    t.pass(s(22));
    assert_eq!(starts(&t, upgraded), [22], "20 to come back, then the second failure's 2");
    attach(&mut t);
    assert_eq!(window(&mut t, Supervise::Status), Supervision { attached: true, failures: 2, gave_up: false, previous: false });
}

/// While a core is being awaited the holder doesn't end, although nothing else keeps it.
#[test]
fn it_stays_for_the_core_it_started() {
    let mut t = Run::new(bounds());
    let core = attach(&mut t);
    t.hang_up(core);
    let gone = t.world.now;
    t.pass(s(120));
    assert!(t.over.is_none() && starts(&t, gone).len() == 5);
    t.pass(s(30));
    assert_eq!(t.over, Some(deckhand_holder::Over::Idle), "it gave up, and nobody needs it");
}
