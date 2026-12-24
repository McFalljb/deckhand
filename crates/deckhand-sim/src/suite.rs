//! What is run together: for a pull request the same few runs each time, at night others for as long as there is time.

use std::{
    collections::BTreeMap,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use crate::{
    domains::{self, NAMES},
    plan::{self, Ran, Step},
};

/// How many runs each lane has of its own: these, and more as long as there is something that it hasn't reached.
pub const OWN: std::ops::RangeInclusive<u64> = 4..=16;
/// How many there are of all lanes together.
pub const MIXED: u64 = 20;
/// The mixed ones are played in so many parts, side by side.
pub const PARTS: u64 = 4;

type Reached = BTreeMap<String, u64>;

/// Twice, and every byte is the same. An error says what broke, and the line that repeats it.
fn play(steps: &[Step], named: &str) -> Result<Ran, String> {
    let broke = |broke: plan::Broke| {
        let short: Vec<_> = plan::shorter(steps.to_vec(), &broke).iter().map(Step::to_string).collect();
        format!("{named}: {}\n  at {}, {} steps of {}. Again:\n  cargo run -p deckhand-sim -- --steps '{}'", broke.why, broke.at, short.len(), steps.len(), short.join(" "))
    };
    let first = plan::runs(steps, false, |_| ()).map_err(broke)?;
    let second = plan::runs(steps, false, |_| ()).map_err(broke)?;
    if let Some((at, (one, other))) = first.trail.iter().zip(&second.trail).enumerate().find(|(_, (one, other))| one != other) {
        return Err(format!("{named}: the same steps differ at {at}: {one}, and then {other}"));
    }
    if first.said != second.said || first.trail.len() != second.trail.len() {
        return Err(format!("{named}: the same steps say something else the second time"));
    }
    Ok(first)
}
fn add(all: &mut Reached, more: Reached) {
    more.into_iter().for_each(|(what, times)| *all.entry(what).or_default() += times);
}

/// A lane's own runs: in them everything that it says has to be reached.
pub fn of_lane(name: &str) -> Result<Reached, String> {
    let lanes = domains::lanes();
    let (_, lane) = lanes.iter().find(|(its, _)| *its == name).ok_or(format!("there is no lane {name}"))?;
    let mut never: Vec<_> = lane.steps().into_iter().map(|(step, _)| format!("{name}.{step}")).chain(lane.sometimes().iter().map(|it| it.to_string())).collect();
    let mut reached = Reached::new();
    for nth in 0..*OWN.end() {
        if nth >= *OWN.start() && never.is_empty() {
            break;
        }
        add(&mut reached, play(&plan::of_lane(name, nth), &format!("{name}, run {nth}"))?.reached);
        *reached.entry("runs".into()).or_default() += 1;
        never.retain(|what| !reached.contains_key(what));
    }
    if never.is_empty() { Ok(reached) } else { Err(format!("{name}: in its {} runs it never reached: {}", OWN.end(), never.join(", "))) }
}
/// Some of those with all lanes together. What they reach isn't counted, for it changes with every lane.
pub fn mixed(part: u64) -> Result<Reached, String> {
    let mut reached = Reached::new();
    for seed in (0..MIXED).filter(|seed| seed % PARTS == part) {
        add(&mut reached, play(&plan::mixed(seed), &format!("seed {seed}"))?.reached);
    }
    Ok(reached)
}
/// Runs that broke once. Each line: what it was, and its steps after a `|`.
pub fn pinned() -> Result<Reached, String> {
    let mut reached = Reached::new();
    let lines = include_str!("../scenarios/pinned.txt").lines().enumerate();
    for (at, line) in lines.filter(|(_, line)| !line.is_empty() && !line.starts_with('#')) {
        let named = format!("scenarios/pinned.txt:{}", at + 1);
        let (what, steps) = line.split_once('|').ok_or(format!("{named} has no `|`"))?;
        let steps = plan::read(steps).map_err(|why| format!("{named}, {}: {why}", what.trim()))?;
        add(&mut reached, play(&steps, &format!("{named}, {}", what.trim()))?.reached);
    }
    Ok(reached)
}

/// Everything of a pull request, as the tests do it: how often what was reached.
pub fn pr() -> Result<(), String> {
    type Part = Box<dyn Fn() -> Result<Reached, String> + Send + Sync>;
    let own = NAMES.iter().map(|name| (*name, Box::new(|| of_lane(name)) as Part));
    let mixed = (0..PARTS).map(|part| ("all together", Box::new(move || mixed(part)) as Part));
    let parts: Vec<_> = own.chain(mixed).chain([("pinned", Box::new(pinned) as Part)]).collect();
    let next = AtomicU64::new(0);
    let done = Mutex::new(BTreeMap::<&str, Reached>::new());
    let failed = Mutex::new(vec![]);
    side_by_side(threads(), || {
        while let Some((name, part)) = parts.get(next.fetch_add(1, Ordering::Relaxed) as usize) {
            match part() {
                Ok(reached) => add(done.lock().expect("nobody panics").entry(name).or_default(), reached),
                Err(why) => failed.lock().expect("nobody panics").push(why),
            }
        }
    });
    for (name, reached) in done.into_inner().expect("nobody panics") {
        println!("{name}");
        reached.iter().for_each(|(what, times)| println!("{times:>8}  {what}"));
    }
    let failed = failed.into_inner().expect("nobody panics");
    if failed.is_empty() { Ok(()) } else { Err(failed.join("\n\n")) }
}

/// Mixed runs from this seed on, until the time is over. It goes on after a failure: each kind is said once.
pub fn nightly(from: u64, minutes: u64, threads: usize) -> Result<(), String> {
    let until = Instant::now() + Duration::from_secs(60 * minutes);
    let (next, turns, steps) = (AtomicU64::new(from), AtomicU64::new(0), AtomicU64::new(0));
    let (reached, failed) = (Mutex::new(Reached::new()), Mutex::new(BTreeMap::<String, (u64, String)>::new()));
    let seen = Seen::default();
    side_by_side(threads, || {
        while Instant::now() < until {
            let seed = next.fetch_add(1, Ordering::Relaxed);
            let plan = plan::mixed(seed);
            match plan::runs(&plan, false, |shape| seen.add(shape)) {
                Ok(ran) => {
                    turns.fetch_add(ran.turns, Ordering::Relaxed);
                    steps.fetch_add(plan.len() as u64, Ordering::Relaxed);
                    add(&mut reached.lock().expect("nobody panics"), ran.reached);
                }
                Err(broke) => {
                    let is_new = {
                        let mut failed = failed.lock().expect("nobody panics");
                        let kind = failed.entry(broke.at.clone()).or_default();
                        kind.0 += 1;
                        kind.0 == 1
                    };
                    if is_new {
                        let why = play(&plan, &format!("seed {seed}")).err().unwrap_or(format!("seed {seed}: {}, and not the second time", broke.why));
                        failed.lock().expect("nobody panics").get_mut(&broke.at).expect("just put there").1 = why;
                    }
                }
            }
        }
    });
    let (many, turns) = (next.into_inner() - from, turns.into_inner());
    reached.into_inner().expect("nobody panics").iter().for_each(|(what, times)| println!("{times:>10}  {what}"));
    println!("{many} runs from seed {from}, {} steps, {turns} turns, {} a second, about {} different situations", steps.into_inner(), turns / (60 * minutes).max(1), seen.many());
    let failed = failed.into_inner().expect("nobody panics");
    if failed.is_empty() { Ok(()) } else { Err(failed.values().map(|(times, why)| format!("{times} times, first {why}")).collect::<Vec<_>>().join("\n\n")) }
}
pub fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, usize::from).min(16)
}
fn side_by_side(threads: usize, does: impl Fn() + Sync) {
    std::thread::scope(|scope| (0..threads).for_each(|_| _ = scope.spawn(&does)));
}

/// How many different things there were, in a memory that doesn't grow: by how much of it is still empty.
struct Seen(Vec<AtomicU64>);
impl Default for Seen {
    fn default() -> Self {
        Self((0..1 << 22).map(|_| AtomicU64::new(0)).collect())
    }
}
impl Seen {
    fn add(&self, one: u64) {
        let at = one.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 36;
        self.0[(at >> 6) as usize].fetch_or(1 << (at & 63), Ordering::Relaxed);
    }
    fn many(&self) -> u64 {
        let all = 64.0 * self.0.len() as f64;
        let empty: u64 = self.0.iter().map(|word| u64::from(word.load(Ordering::Relaxed).count_zeros())).sum();
        (all * (all / empty.max(1) as f64).ln()) as u64
    }
}
