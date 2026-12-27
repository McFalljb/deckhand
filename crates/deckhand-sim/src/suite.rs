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
    judge::LET_GO,
    plan::{self, Broke, Ran, Step},
};

/// How many runs each lane has of its own: these, and more as long as there is something that it hasn't reached.
pub const OWN: std::ops::RangeInclusive<u64> = 1..=16;
/// How many there are of all lanes together.
pub const MIXED: u64 = 4;
/// At night one run of so many is played twice.
const TWICE: u64 = 8;
/// The mixed ones are played in so many parts, side by side.
pub const PARTS: u64 = 4;

type Reached = BTreeMap<String, u64>;

/// If it is played `twice`, every byte is the same. An error says what broke, and the line that repeats it.
fn play(steps: &[Step], named: &str, twice: bool) -> Result<Ran, String> {
    let first = plan::runs(steps, false, |_| ()).map_err(|broke| told(steps, broke, named))?;
    if twice {
        is_the_same_again(steps, &first, named)?;
    }
    Ok(first)
}
fn told(steps: &[Step], broke: Broke, named: &str) -> String {
    let first = broke.why.clone();
    let (short, broke) = plan::shorter(steps.to_vec(), broke);
    let line: Vec<_> = short.iter().map(Step::to_string).collect();
    format!("{named}: {first}\n  In {} steps of {}, at {}: {}\n  Again:\n  cargo run -p deckhand-sim -- --steps '{}'", short.len(), steps.len(), broke.at, broke.why, line.join(" "))
}
fn is_the_same_again(steps: &[Step], first: &Ran, named: &str) -> Result<(), String> {
    let second = plan::runs(steps, false, |_| ()).map_err(|broke| format!("{named}: only the second time: {}", broke.why))?;
    let lines = |ran: &Ran| ran.all.split(|byte| *byte == b'\n').map(|line| String::from_utf8_lossy(line).into_owned()).collect::<Vec<_>>();
    if first.all == second.all {
        return Ok(());
    }
    let (one, other) = (lines(first), lines(&second));
    let at = one.iter().zip(&other).position(|(one, other)| one != other).unwrap_or(one.len().min(other.len()));
    Err(format!("{named}: the same steps differ at {at}: {:?}, and then {:?}", one.get(at), other.get(at)))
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
        add(&mut reached, play(&plan::of_lane(name, nth), &format!("{name}, run {nth}"), nth == 0)?.reached);
        *reached.entry("runs".into()).or_default() += 1;
        never.retain(|what| !reached.contains_key(what));
    }
    if never.is_empty() { Ok(reached) } else { Err(format!("{name}: in its {} runs it never reached: {}", OWN.end(), never.join(", "))) }
}
/// Some of those with all lanes together. What they reach isn't counted, for it changes with every lane.
pub fn mixed(part: u64) -> Result<Reached, String> {
    let mut reached = Reached::new();
    for seed in (0..MIXED).filter(|seed| seed % PARTS == part) {
        add(&mut reached, play(&plan::mixed(seed), &format!("seed {seed}"), true)?.reached);
    }
    Ok(reached)
}
/// Each with its line, and what it was.
pub fn pins() -> impl Iterator<Item = (String, Result<Vec<Step>, String>)> {
    let lines = include_str!("../scenarios/pinned.txt").lines().enumerate().filter(|(_, line)| !line.is_empty() && !line.starts_with('#'));
    lines.map(|(at, line)| {
        let (what, steps) = line.split_once('|').unwrap_or((line, "no `|`"));
        (format!("scenarios/pinned.txt:{}, {}", at + 1, what.trim()), plan::read(steps))
    })
}
/// Runs that broke once. Each line: what it was, and its steps after a `|`. In them the core uses everything that lets it
/// forget an answer: else nobody would see that one of those rules allows too much.
pub fn pinned() -> Result<Reached, String> {
    let mut reached = Reached::new();
    for (named, steps) in pins() {
        add(&mut reached, play(&steps.map_err(|why| format!("{named}: {why}"))?, &named, false)?.reached);
    }
    let never: Vec<_> = LET_GO.into_iter().filter(|why| !reached.contains_key(*why)).collect();
    if never.is_empty() { Ok(reached) } else { Err(format!("in no run of scenarios/pinned.txt: {}", never.join(", "))) }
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
    if threads == 0 {
        return Err("no thread, no run".into());
    }
    let until = Instant::now() + Duration::from_secs(60 * minutes);
    let (next, turns, steps) = (AtomicU64::new(from), AtomicU64::new(0), AtomicU64::new(0));
    let (reached, failed) = (Mutex::new(Reached::new()), Mutex::new(BTreeMap::<(String, &str), (u64, String)>::new()));
    let seen = Seen::default();
    side_by_side(threads, || {
        while Instant::now() < until {
            let seed = next.fetch_add(1, Ordering::Relaxed);
            let plan = plan::mixed(seed);
            let ran = plan::runs(&plan, false, |shape| seen.add(shape));
            let (what, why): (_, Box<dyn Fn() -> String>) = match ran {
                Ok(ran) => {
                    let again = if seed % TWICE == 0 { is_the_same_again(&plan, &ran, &format!("seed {seed}")) } else { Ok(()) };
                    turns.fetch_add(ran.turns, Ordering::Relaxed);
                    steps.fetch_add(plan.len() as u64, Ordering::Relaxed);
                    add(&mut reached.lock().expect("nobody panics"), ran.reached);
                    let Err(why) = again else { continue };
                    (("the same steps do the same".into(), ""), Box::new(move || why.clone()))
                }
                Err(broke) => (broke.what.clone(), Box::new(move || told(&plan, broke.clone(), &format!("seed {seed}")))),
            };
            let is_new = {
                let mut failed = failed.lock().expect("nobody panics");
                let kind = failed.entry(what.clone()).or_default();
                kind.0 += 1;
                kind.0 == 1
            };
            if is_new {
                let why = why();
                failed.lock().expect("nobody panics").get_mut(&what).expect("just put there").1 = why;
            }
        }
    });
    let (many, turns) = (next.into_inner() - from, turns.into_inner());
    reached.into_inner().expect("nobody panics").iter().for_each(|(what, times)| println!("{times:>10}  {what}"));
    println!("{many} runs from seed {from}, {} steps, {turns} turns, {} a second, about {} different situations", steps.into_inner(), turns / (60 * minutes).max(1), seen.many());
    let failed = failed.into_inner().expect("nobody panics");
    if many == 0 {
        return Err("there was no time for a single run".into());
    }
    if failed.is_empty() { Ok(()) } else { Err(failed.values().map(|(times, why)| format!("{times} times, first {why}")).collect::<Vec<_>>().join("\n\n")) }
}
pub fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, usize::from).min(8)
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
