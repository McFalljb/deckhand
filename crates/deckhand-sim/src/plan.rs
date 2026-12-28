//! Which steps a run takes: chosen by a number, the same again each time, and as few of them as still fail.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fmt,
    panic::{AssertUnwindSafe, catch_unwind},
    str::FromStr,
    sync::Once,
    time::{Duration, Instant},
};

use crate::{
    domains::{ALWAYS, lanes},
    judge::{Breach, breaks},
    lane::{AnyLane, Dice},
    run::Run,
};

/// `activity.is_read:3f`: whose step, which, and the number that all its choices come from.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub lane: String,
    pub name: String,
    pub dice: u64,
}
impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}:{:x}", self.lane, self.name, self.dice)
    }
}
impl FromStr for Step {
    type Err = String;
    fn from_str(text: &str) -> Result<Self, String> {
        let parts = text.split_once(':').and_then(|(step, dice)| Some((step.split_once('.')?, u64::from_str_radix(dice, 16).ok()?)));
        let ((lane, name), dice) = parts.ok_or(format!("{text} isn't a step"))?;
        let is_there = lanes().iter().any(|(its, it)| *its == lane && it.steps().iter().any(|(step, _)| *step == name));
        if is_there { Ok(Self { lane: lane.into(), name: name.into(), dice }) } else { Err(format!("there is no step {lane}.{name} any more")) }
    }
}
pub fn read(steps: &str) -> Result<Vec<Step>, String> {
    steps.split_whitespace().map(str::parse).collect()
}

/// All lanes together.
pub fn mixed(seed: u64) -> Vec<Step> {
    chosen(Dice(seed), None)
}
/// One lane's own: its steps, what goes wrong with everything, and the lanes that it can't do without. No other lane changes
/// what is in it.
pub fn of_lane(name: &str, nth: u64) -> Vec<Step> {
    let seed = name.bytes().fold(nth, |seed, byte| Dice(seed ^ u64::from(byte)).roll());
    chosen(Dice(seed), Some(name))
}
fn chosen(mut dice: Dice, own: Option<&str>) -> Vec<Step> {
    let all = lanes();
    let with = own.map(|own| all.iter().find(|(name, _)| *name == own).expect("a lane").1.with());
    let is_in = |name: &str| with.is_none_or(|with| Some(name) == own || ALWAYS.contains(&name) || with.contains(&name));
    let mut steps = vec![];
    for (lane, it) in all.iter().filter(|(name, _)| is_in(name)) {
        for (name, often) in it.steps() {
            // (a run without most faults gets far, and one with all of them gets everywhere. A lane's own runs have to: none of
            // its steps is rare there, and none of the others is left out.)
            let often = match own {
                Some(own) if own == *lane => (often * 2).max(6),
                Some(_) => often,
                None => {
                    if dice.below(3) == 0 {
                        0
                    } else {
                        often
                    }
                }
            };
            steps.extend(std::iter::repeat_n((*lane, name), often as usize));
        }
    }
    let many = if own.is_some() { 250 } else { 50 + dice.below(250) };
    (0..many).filter_map(|_| dice.one_of(steps.iter().copied()).map(|(lane, name)| Step { lane: lane.into(), name: name.into(), dice: dice.roll() & 0xffff })).collect()
}

/// What broke, and what was said there.
#[derive(Debug, Clone)]
pub struct Broke {
    pub at: String,
    /// The rule of the judge, or the line that says it; and what kind of thing it was about. The same two are the same mistake.
    pub what: (String, &'static str),
    pub why: String,
}
#[derive(Default)]
pub struct Ran {
    pub reached: BTreeMap<String, u64>,
    /// Everything that left the core, in its order, and every byte.
    pub all: Vec<u8>,
    pub turns: u64,
}

thread_local! {
    static PLAYS: Cell<bool> = const { Cell::new(false) };
    static BROKE: RefCell<Option<Broke>> = const { RefCell::new(None) };
}
/// On a thread that plays a run, a panic is what it found: it is kept, and nothing is printed. Elsewhere all is as before.
fn listen() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |it| {
            if !PLAYS.get() {
                return before(it);
            }
            let at = it.location().map_or("?".into(), |at| format!("{}:{}", at.file(), at.line()));
            let broke = match it.payload().downcast_ref::<Breach>() {
                Some(it) => Broke { at, what: (it.rule.into(), it.about), why: it.why.clone() },
                None => Broke { what: (at.clone(), ""), at, why: it.payload_as_str().unwrap_or("?").into() },
            };
            // (the first is the cause of the others)
            BROKE.with_borrow_mut(|before| _ = before.get_or_insert(broke));
        }));
    });
}

/// Plays these steps. `sees`: is given every situation. `is_loud`: it says what happens.
pub fn runs(steps: &[Step], is_loud: bool, sees: impl FnMut(u64)) -> Result<Ran, Broke> {
    runs_with(|| Run::new(is_loud), steps, sees)
}
pub fn runs_with(run: impl FnOnce() -> Run, steps: &[Step], mut sees: impl FnMut(u64)) -> Result<Ran, Broke> {
    listen();
    BROKE.set(None);
    PLAYS.set(true);
    let ran = catch_unwind(AssertUnwindSafe(|| {
        let (mut run, mut lanes, mut reached) = (run(), lanes(), BTreeMap::new());
        let is_loud = run.is_loud;
        for step in steps {
            if is_loud {
                println!("{step}");
            }
            run.begins_step();
            let (_, lane) = lanes.iter_mut().find(|(name, _)| *name == step.lane).expect("`Step` knows its lane");
            if lane.step(&step.name, &mut run, &mut Dice(step.dice)).is_some() {
                *reached.entry(format!("{}.{}", step.lane, step.name)).or_default() += 1;
            }
            run.look_with(|run, next| lanes.iter_mut().for_each(|(_, lane)| lane.before_restart(run, next)));
            are_claimed(&mut run, &mut lanes);
            lanes.iter_mut().for_each(|(_, lane)| lane.always(&mut run));
            sees(run.shape());
        }
        if is_loud {
            println!("all heals");
        }
        run.mends();
        lanes.iter_mut().for_each(|(_, lane)| lane.heals(&mut run));
        run.heals();
        run.at_rest();
        lanes.iter_mut().for_each(|(_, lane)| lane.at_rest(&mut run));
        are_claimed(&mut run, &mut lanes);
        reached.append(&mut run.judge.reached);
        let seen = run.desk.there.0.borrow_mut().seen.take();
        Ran { reached, all: seen.expect("`Run::new` wants it").all, turns: run.desk.turns }
    }));
    PLAYS.set(false);
    ran.map_err(|_| BROKE.take().expect("somebody listens"))
}

/// Whatever does something is wanted by a request, or a lane knows why it is done.
fn are_claimed(run: &mut Run, lanes: &mut [(&'static str, Box<dyn AnyLane>)]) {
    for left in std::mem::take(&mut run.unclaimed) {
        if !lanes.iter_mut().any(|(_, lane)| lane.claims(run, &left)) {
            breaks("whatever acts is somebody's", "job", format!("{left:?} leaves, and nobody wants it"));
        }
    }
}

/// As few steps as still break the same rule for the same kind of thing, or as few as there was time for. And how they do.
pub fn shorter(mut steps: Vec<Step>, mut broke: Broke) -> (Vec<Step>, Broke) {
    let until = Instant::now() + Duration::from_secs(15);
    let mut many = steps.len().div_ceil(2);
    while many > 0 {
        let mut at = 0;
        while at < steps.len() {
            if Instant::now() > until {
                return (steps, broke);
            }
            let mut fewer = steps.clone();
            fewer.drain(at..(at + many).min(steps.len()));
            match runs(&fewer, false, |_| ()) {
                Err(it) if it.what == broke.what => (steps, broke) = (fewer, it),
                _ => at += many,
            }
        }
        many /= 2;
    }
    (steps, broke)
}
