//! Every order of events in a small world, and random long runs in a larger one. Both step [`crate::sim`].

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashSet};
use std::hash::{DefaultHasher, Hasher};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use deckhand_holder::Bounds;
use deckhand_holder_wire::launch::Kind;
use deckhand_holder_wire::message::Leave;
use proptest::prelude::*;
use proptest::test_runner::{TestError, TestRunner};

use crate::sim::{Act, Scope, Sim, Sometimes, With};
use crate::world::bounds;

// ---- every order

/// Which act was taken at each step, by its place in the list of them.
type Path = Vec<u8>;

/// A small world, how it begins, and how far it is searched.
struct Search {
    scope: Scope,
    opening: &'static [Act],
    /// By day with everything else, and for long.
    quick: usize,
    deep: usize,
    /// In every so many states: whether all still comes to its end from there.
    sample: u64,
    sees: Vec<Sometimes>,
    /// Those of them that no order of `quick` acts leads to: only the search for long has to see them.
    later: &'static [Sometimes],
}
impl Search {
    /// The same on macOS, where nothing counts that a dead core left unread.
    fn on_macos(mut self) -> Self {
        self.scope.names_the_dead = false;
        for what in &mut self.sees {
            if *what == Sometimes::WordsOfADeadCoreDone {
                *what = Sometimes::WordsOfADeadCoreLost;
            }
        }
        self
    }
}

fn begin(Search { scope, opening, .. }: &Search) -> Sim {
    let mut sim = Sim::new(scope);
    for act in *opening {
        assert!(sim.acts().contains(act), "the opening goes another way: {act:?} is none of {:?}", sim.acts());
        sim.act(*act);
    }
    sim
}
fn replay(search: &Search, path: &[u8]) -> Sim {
    let mut sim = begin(search);
    for step in path {
        let act = sim.acts()[usize::from(*step)];
        sim.act(act);
    }
    sim
}

struct Hash(DefaultHasher);
impl std::fmt::Write for Hash {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.0.write(s.as_bytes());
        Ok(())
    }
}

/// Tries every order of up to `depth` acts, each state once.
fn search(search: &Search, depth: usize) {
    let (seen, sometimes) = (Mutex::new(HashSet::new()), Mutex::new(BTreeSet::new()));
    let (steps, finished) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let mut level = vec![Path::new()];
    let begun = std::time::Instant::now();
    for _ in 0..depth {
        let (next, at) = (Mutex::new(vec![]), AtomicUsize::new(0));
        let work = || {
            let (mut mine, mut saw) = (vec![], BTreeSet::new());
            loop {
                let from = at.fetch_add(16, Ordering::Relaxed);
                let Some(paths) = level.get(from..level.len().min(from + 16)).filter(|p| !p.is_empty()) else { break };
                for path in paths {
                    let acts = replay(search, path).acts();
                    for (i, act) in acts.iter().enumerate() {
                        let mut sim = replay(search, path);
                        let all = [&path[..], &[i as u8]].concat();
                        let step = catch_unwind(AssertUnwindSafe(|| {
                            sim.act(*act);
                            let mut hash = Hash(DefaultHasher::new());
                            sim.state(&mut hash);
                            let state = hash.0.finish();
                            saw.extend(sim.sometimes.iter().copied());
                            if !seen.lock().unwrap().insert(state) {
                                return false;
                            }
                            if state.is_multiple_of(search.sample) {
                                finished.fetch_add(1, Ordering::Relaxed);
                                saw.extend(sim.finish());
                            }
                            true
                        }));
                        steps.fetch_add(1, Ordering::Relaxed);
                        match step {
                            Ok(true) => mine.push(all),
                            Ok(false) => {}
                            Err(why) => {
                                eprintln!("after:\n{}", story(search, &all));
                                resume_unwind(why);
                            }
                        }
                    }
                }
            }
            next.lock().unwrap().extend(mine);
            sometimes.lock().unwrap().extend(saw);
        };
        std::thread::scope(|s| (0..threads).for_each(|_| drop(s.spawn(work))));
        level = next.into_inner().unwrap();
        level.sort_unstable(); // the same work in the same order, however the threads ran
    }
    let sometimes = sometimes.into_inner().unwrap();
    let states = seen.into_inner().unwrap().len();
    println!("{depth} acts: {states} states in {} steps and {:?}, {} of them brought to their end; seen: {sometimes:?}", steps.into_inner(), begun.elapsed(), finished.into_inner());
    for what in &search.sees {
        let is_later = depth <= search.quick && search.later.contains(what);
        assert!(sometimes.contains(what) != is_later, "{}: {what:?}", if is_later { "seen by day too, so it isn't one for `later`" } else { "never seen" });
    }
}

/// The acts of a path, for whoever reads why a search failed.
fn story(search: &Search, path: &[u8]) -> String {
    let mut sim = begin(search);
    let mut story = "  (the opening)\n".to_owned();
    for (i, step) in path.iter().enumerate() {
        let act = sim.acts()[usize::from(*step)];
        story += &format!("  {act:?}\n");
        if i + 1 < path.len() {
            sim.act(act);
        }
    }
    story
}

/// Small enough that a few steps fill every buffer.
fn small() -> Scope {
    Scope {
        names_the_dead: true,
        bounds: Bounds { output: 2, errors: 2, input: 4, queue: 400, ..bounds() },
        link_room: 1000,
        input_room: 1,
        cores: 2,
        kids: &[Kind::Stdio],
        starts: 1,
        sizes: &[1],
        output: 3,
        input: 2,
        upgrades: 0,
        waits: 0,
        with: &[],
    }
}
/// A core is attached.
const ATTACHED: &[Act] = &[Act::Connect, Act::Turn, Act::Turn, Act::Hear(0)];
/// And a child runs.
const RUNNING: &[Act] = &[Act::Connect, Act::Turn, Act::Turn, Act::Hear(0), Act::Spawn(1), Act::Turn, Act::Starts(1, true), Act::Turn, Act::Hear(0)];

/// And another one, a terminal that ends only when it is killed. Nothing is to be kept.
const UNKEPT: &[Act] = &[
    Act::Connect,
    Act::Turn,
    Act::Turn,
    Act::Hear(0),
    Act::Spawn(1),
    Act::Spawn(2),
    Act::Turn,
    Act::Turn,
    Act::Starts(1, true),
    Act::Starts(2, true),
    Act::Turn,
    Act::Hear(0),
    Act::Keep(false),
    Act::Turn,
];
/// Nothing is to be kept, and a successor is awaited.
const AWAITED: &[Act] = &[
    Act::Connect,
    Act::Turn,
    Act::Turn,
    Act::Hear(0),
    Act::Spawn(1),
    Act::Turn,
    Act::Starts(1, true),
    Act::Turn,
    Act::Keep(false),
    Act::Leave(Leave::Successor),
    Act::Turn,
    Act::Hear(0),
    Act::Die(0),
    Act::Turn,
];

/// Cores that come, talk at the same time, leave and die, and holders that replace one another.
fn owners() -> Search {
    use {Sometimes::*, With::*};
    Search {
        scope: Scope { cores: 4, upgrades: 2, waits: 2, output: 2, input: 1, with: &[OneByOne, Deaths, Goodbyes, OldTalk, Lock], ..small() },
        opening: RUNNING,
        quick: 4,
        deep: 8,
        sample: 8,
        sees: vec![
            TwoCoresAtOnce,
            WordsOfADeadCoreDone,
            OlderCoreHeardOut,
            Refused(2),
            Refused(3),
            UpgradeWithNewsUnread,
            RefusedUpgradeWithNewsUnread,
            Successor,
            SuccessorNeverCame,
            LockCameBack,
            SilentCoreDropped,
        ],
        later: &[],
    }
}
/// One child and all its streams, from its start to its end.
fn streams() -> Search {
    use {Sometimes::*, With::*};
    Search {
        scope: Scope { bounds: Bounds { input: 2, ..small().bounds }, upgrades: 1, input: 6, with: &[OneByOne, Exits, Foreign, Errors, Deaf, Deaths], ..small() },
        opening: RUNNING,
        quick: 4,
        deep: 7,
        sample: 8,
        sees: vec![WordsOfADeadCoreDone, Refused(23), OutputFull, InputFull, UpgradeWithNewsUnread, RefusedUpgradeWithNewsUnread, EndedWithOutputUnread, ForeignOutputLeft],
        later: &[Refused(23), InputFull],
    }
}
/// Two children of different kinds: how they start, end, and are released, and the end of everything.
fn lives() -> Search {
    use {Sometimes::*, With::*};
    Search {
        scope: Scope { kids: &[Kind::Terminal, Kind::Service], starts: 2, output: 1, input: 1, waits: 3, upgrades: 1, with: &[Failures, Exits, Release, Deaths, Goodbyes, EndAll], ..small() },
        opening: ATTACHED,
        quick: 6,
        deep: 9,
        sample: 8,
        sees: vec![Refused(4), StartFailed, KilledForBeingLate, RanJustBefore, ReleasedWhileItRan, EndedAll, Idle],
        later: &[],
    }
}

/// Nothing is to be kept, or it is again: cores that die, leave, are awaited or replaced, and a holder that is.
fn unkept() -> Search {
    use {Sometimes::*, With::*};
    Search {
        scope: Scope {
            cores: 3,
            kids: &[Kind::Stdio, Kind::Terminal],
            starts: 2,
            output: 1,
            input: 0,
            waits: 3,
            upgrades: 1,
            with: &[Exits, Release, Deaths, Goodbyes, Keep, Stubborn, Stalls],
            ..small()
        },
        opening: UNKEPT,
        quick: 3,
        deep: 6,
        sample: 4,
        sees: vec![EndedWithTheirCore, KilledAfterTheirCore, FoundUnkept, FoundEnded, Successor, SuccessorNeverCame, TwoCoresAtOnce],
        later: &[],
    }
}

/// Whoever is awaited comes at the last moment, and nobody looks before it is over.
fn late() -> Search {
    use {Sometimes::*, With::*};
    Search {
        scope: Scope { cores: 3, output: 0, input: 0, waits: 3, with: &[Deaths, Goodbyes, Keep, Stalls, Late], ..small() },
        opening: AWAITED,
        quick: 5,
        deep: 8,
        sample: 4,
        sees: vec![HeardInTheLastTurn, LetInInTheLastTurn, Successor, SuccessorNeverCame, FoundUnkept, TwoCoresAtOnce],
        later: &[],
    }
}

/// A core that makes mistakes, and guests who are none, in the middle of everything else.
fn rude() -> Search {
    use {Sometimes::*, With::*};
    Search {
        scope: Scope { cores: 3, upgrades: 1, waits: 1, output: 1, input: 0, with: &[OneByOne, Deaths, Mistakes], ..small() },
        opening: RUNNING,
        quick: 3,
        deep: 5,
        sample: 4,
        // with the others: every code but NO_ROOM, which takes more children than fit in here
        sees: vec![Refused(1), Refused(5), Refused(6), Refused(16), Refused(17), Refused(18), Refused(19), Refused(20), Refused(22), Refused(24), Refused(25)],
        later: &[],
    }
}

#[test]
fn every_order_of_owners() {
    for s in [owners(), owners().on_macos()] {
        search(&s, s.quick);
    }
}
#[test]
fn every_order_of_one_childs_streams() {
    let s = streams();
    search(&s, s.quick);
}
#[test]
fn every_order_of_starts_and_ends() {
    let s = lives();
    search(&s, s.quick);
}
#[test]
fn every_order_with_nothing_to_be_kept() {
    let s = unkept();
    search(&s, s.quick);
}
#[test]
fn every_order_at_the_last_moment() {
    let s = late();
    search(&s, s.quick);
}
#[test]
fn every_order_with_mistakes() {
    let s = rude();
    search(&s, s.quick);
}
/// The same, further. In a release build, and by itself:
/// `cargo test --release -p deckhand-holder --test logic -- --ignored --nocapture deep`
fn deeply(s: fn() -> Search) {
    for s in [s(), s().on_macos()] {
        search(&s, s.deep);
    }
}
#[test]
#[ignore = "the same for long: up to a minute or two in a release build"]
fn deep_owners() {
    deeply(owners);
}
#[test]
#[ignore = "the same for long: up to a minute or two in a release build"]
fn deep_streams() {
    deeply(streams);
}
#[test]
#[ignore = "the same for long: up to a minute or two in a release build"]
fn deep_lives() {
    deeply(lives);
}
#[test]
#[ignore = "the same for long: up to a minute or two in a release build"]
fn deep_unkept() {
    deeply(unkept);
}
#[test]
#[ignore = "the same for long: up to a minute or two in a release build"]
fn deep_late() {
    deeply(late);
}
#[test]
#[ignore = "the same for long: up to a minute or two in a release build"]
fn deep_mistakes() {
    deeply(rude);
}

// ---- long runs

fn large(names_the_dead: bool) -> Scope {
    use With::*;
    Scope {
        names_the_dead,
        bounds: Bounds { output: 500, errors: 90, input: 300, queue: 3000, ..bounds() },
        link_room: 5000,
        input_room: 100,
        cores: 40,
        kids: &[Kind::Stdio, Kind::Terminal, Kind::Service, Kind::Stdio, Kind::Terminal],
        starts: 40,
        sizes: &[1, 7, 260, 2000],
        output: 50_000,
        input: 20_000,
        upgrades: 20,
        waits: 200,
        with: &[Failures, Exits, Foreign, Errors, Deaf, Release, Deaths, Goodbyes, OldTalk, Lock, Keep, Stubborn, Typing, OneByOne, Stalls, Late],
    }
}

/// One step of a long run, chosen by a number. Its last bits say how rare it may be, unless there is nothing else to do.
fn choose(sim: &mut Sim, choice: u16) -> Option<Act> {
    let mut acts = sim.acts();
    let least = acts.iter().map(|a| a.is_rare()).min()?;
    let rare = if choice.is_multiple_of(128) { 2 } else { u8::from(choice.is_multiple_of(16)) };
    acts.retain(|a| a.is_rare() <= least.max(rare));
    Some(acts[usize::from(choice / 128) % acts.len()])
}

/// Whatever the cores do: no byte of any child is lost, repeated or out of its place.
#[test]
fn long_runs() {
    use Sometimes::*;
    run_long(10, &[InputFull, OutputFull, OutputLost, RefusedUpgradeWithNewsUnread]);
}
/// `cargo test --release -p deckhand-holder --test logic -- --ignored --nocapture many`
#[test]
#[ignore = "the same for long: up to a minute or two in a release build"]
fn many_long_runs() {
    use Sometimes::*;
    run_long(1500, &[WordsOfADeadCoreDone, WordsOfADeadCoreLost, OlderCoreHeardOut, InputFull, OutputFull, OutputLost, RefusedUpgradeWithNewsUnread, RanJustBefore]);
}
fn run_long(cases: u32, sees: &[Sometimes]) {
    let (saw, steps) = (RefCell::new(BTreeSet::new()), Cell::new(0));
    let mut runner = TestRunner::new(ProptestConfig { cases, failure_persistence: None, max_shrink_iters: 3000, ..ProptestConfig::default() });
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {})); // of every run that is tried while the shortest is looked for
    let ran = runner.run(&(any::<bool>(), prop::collection::vec(any::<u16>(), 1..3000)), |(linux, tape)| {
        let mut sim = Sim::new(&large(linux));
        for choice in tape {
            let Some(act) = choose(&mut sim, choice) else { break };
            sim.act(act);
            steps.set(steps.get() + 1);
        }
        saw.borrow_mut().extend(sim.finish());
        Ok(())
    });
    std::panic::set_hook(hook);
    println!("{cases} runs, {} steps; seen: {:?}", steps.get(), saw.borrow());
    if let Err(TestError::Fail(why, (linux, tape))) = &ran {
        let (mut sim, mut story) = (Sim::new(&large(*linux)), format!("  (Linux: {linux})\n"));
        for choice in tape {
            let act = choose(&mut sim, *choice).unwrap();
            story += &format!("  {act:?}\n");
            if catch_unwind(AssertUnwindSafe(|| sim.act(act))).is_err() {
                break;
            }
        }
        panic!("{why}, after:\n{story}");
    }
    ran.unwrap();
    for what in sees {
        assert!(saw.borrow().contains(what), "never seen: {what:?}");
    }
}
