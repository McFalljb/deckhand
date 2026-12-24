//! What a turn costs with many children of which few have anything to say.

use std::time::{Duration, Instant};

use deckhand_holder::Holder;
use deckhand_holder_wire::io::{LinkId, Source};
use deckhand_holder_wire::launch::Kind;
use deckhand_holder_wire::message::ToHolder;

use crate::world::*;

/// So many children that run, all quiet, and a core that gets their output.
fn many(children: u64) -> (Run, LinkId) {
    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    for n in 1..=children {
        t.spawn(core, n, [Kind::Terminal, Kind::Stdio, Kind::Service][n as usize % 3]);
    }
    t.settle();
    t.hear(core);
    (t, core)
}

/// With 200 children, a turn in which one of them speaks touches that one and no other.
#[test]
fn quiet_children_cost_a_turn_nothing() {
    let (mut t, core) = many(200);
    t.world.touched.0.clear();
    t.kid(7).print(b"x");
    t.say(core, &ToHolder::Ping { ask: 1 });
    let ready = t.ready();
    assert_eq!(ready.iter().map(|r| r.source).collect::<Vec<_>>(), [Source::Link(core), Source::Output(key(7))], "nothing else is ready");
    t.turn_with(&ready);
    assert!(matches!(&t.hear(core)[..], [News::Pong(1), News::Output(_, 0, bytes)] if bytes == b"x"));
    assert_eq!(t.world.touched.0, [key(7)]);
    assert!(t.ready().is_empty(), "and then it rests");
    assert_eq!(t.holder.as_ref().unwrap().next_deadline(), Some(t.world.now.after(Duration::from_secs(30))), "until the core would be silent for too long");
}

/// `cargo test --release -p deckhand-holder --test logic -- --ignored --nocapture what_a_turn_costs`
#[test]
#[ignore = "it measures, and says nothing in a debug build"]
fn what_a_turn_costs() {
    for children in [1, 200, 2000] {
        let (mut t, core) = many(children + 1);
        let (mut holder, mut wants) = (t.holder.take().unwrap(), vec![]);
        let (mut at, mut turns, mut interests, mut idle) = (0, vec![], vec![], vec![]);
        let piece = vec![7; 64 << 10];
        for ask in 0..2000 {
            // the busy link: a full piece of one child, its confirmation and a ping in each turn
            t.kid(1).print(&piece);
            t.say(core, &ToHolder::Ping { ask });
            t.say(core, &ToHolder::Confirm { key: key(1), offset: at });
            let start = Instant::now();
            holder.interest(&mut wants);
            interests.push(start.elapsed());
            let ready: Vec<_> = wants.iter().filter(|w| t.world.is_ready(w)).copied().collect();
            let start = Instant::now();
            holder.turn(&mut t.world, &ready);
            turns.push(start.elapsed());
            let start = Instant::now();
            holder.turn(&mut t.world, &[]);
            idle.push(start.elapsed());
            at += t.hear(core).iter().map(|n| if let News::Output(_, _, bytes) = n { bytes.len() as u64 } else { 0 }).sum::<u64>();
        }
        let median = |mut all: Vec<Duration>| {
            all.sort();
            all[all.len() / 2]
        };
        println!("{children} quiet children: a busy turn {:?}, one with nothing {:?}, what it wants to hear of {:?}", median(turns), median(idle), median(interests));
    }
    let resident = || std::fs::read_to_string("/proc/self/statm").map_or(0, |s| s.split(' ').nth(1).unwrap().parse::<usize>().unwrap() * 4096);
    let before = resident();
    let holders: Vec<_> = (0..20).map(|_| Run::with_failed(Kind::Stdio, 1000)).collect();
    println!("a quiet child: {} bytes, a holder: {} bytes on the stack", (resident() - before) / 20_000, size_of::<Holder<World>>());
    drop(holders);
}
