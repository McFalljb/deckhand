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

/// One child that prints without an end, by itself; and 200 of them, each on two streams, ahead of one byte of a terminal.
/// `cargo test --release -p deckhand-holder --test logic -- --ignored --nocapture what_a_flood_costs`
#[test]
#[ignore = "it measures, and says nothing in a debug build"]
fn what_a_flood_costs() {
    let turn = |t: &mut Run| {
        let ready = t.ready();
        let mut holder = t.holder.take().unwrap();
        let start = Instant::now();
        holder.turn(&mut t.world, &ready);
        let took = start.elapsed();
        t.holder = Some(holder);
        took
    };
    let mut rates: Vec<_> = (0..9)
        .map(|_| {
            let mut t = Run::new(bounds());
            let (core, _) = t.attach();
            t.spawn(core, 1, Kind::Stdio);
            let (mut took, mut stored) = (Duration::ZERO, 0);
            while stored < 256 << 20 {
                let more = (1 << 20) - t.kid(1).out.len();
                t.kid(1).print(&vec![7; more]);
                took += turn(&mut t);
                stored += t.hear(core).iter().map(|n| if let News::Output(_, _, bytes) = n { bytes.len() as u64 } else { 0 }).sum::<u64>();
                t.say(core, &ToHolder::Confirm { key: key(1), offset: stored });
            }
            (stored as f64 / took.as_secs_f64() / 1e6) as u64
        })
        .collect();
    rates.sort_unstable();
    println!("one child that floods: {} MB/s of the holder's own time (of 9 runs: {} to {})", rates[4], rates[0], rates[8]);

    let mut t = Run::new(bounds());
    let (core, _) = t.attach();
    for n in 1..=200 {
        t.spawn(core, n, Kind::Stdio);
    }
    t.spawn(core, 201, Kind::Terminal);
    let mut all = vec![];
    for _ in 0..20 {
        // every one has more than its share, and all it had before is stored
        for n in 1..=200 {
            let (out, err) = ((256 << 10) - t.kid(n).out.len(), (64 << 10) - t.kid(n).err.len());
            t.kid(n).print(&vec![7; out]);
            t.kid(n).complain(&vec![7; err]);
        }
        turn(&mut t);
        t.kid(201).print(b"x");
        let (mut ahead, mut turns, mut took) = (0, 0, Duration::ZERO);
        loop {
            (took, turns) = (took + turn(&mut t), turns + 1);
            ahead += t.world.links[&core].down.bytes.len();
            let news = t.hear(core);
            for n in &news {
                if let News::Output(k, at, bytes) = n {
                    t.say(core, &ToHolder::Confirm { key: *k, offset: at + bytes.len() as u64 });
                }
            }
            if news.iter().any(|n| matches!(n, News::Output(k, ..) if *k == key(201))) {
                break;
            }
        }
        all.push((ahead, turns, took));
    }
    all.sort_unstable();
    let (ahead, turns, took) = all[10];
    println!("200 children that flood: {ahead} bytes, {turns} turns and {took:?} of the holder's own time ahead of a terminal's byte (at most {} bytes)", all[19].0);
}
