//! Which steps a seed takes, the same again, and as few of them as still fail.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    fmt,
    panic::{AssertUnwindSafe, catch_unwind},
    str::FromStr,
};

use crate::{domains, lane::Dice, run::Run};

/// `bell.is_read:3f`: whose step, which, and the number that all its choices come from.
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
        Ok(Self { lane: lane.into(), name: name.into(), dice })
    }
}

pub fn of_seed(seed: u64) -> Vec<Step> {
    let mut dice = Dice(seed);
    let all: Vec<_> = domains::lanes().iter().flat_map(|lane| lane.steps().into_iter().map(|(name, often)| (lane.name(), name, often))).collect();
    let mut chosen = vec![];
    for (lane, name, often) in all {
        // (a run without most faults gets far, and one with all of them gets everywhere)
        let often = if dice.below(3) == 0 { 0 } else { often };
        chosen.extend(std::iter::repeat_n((lane, name), often as usize));
    }
    let steps = 50 + dice.below(300);
    (0..steps).filter_map(|_| dice.one_of(chosen.iter().copied()).map(|(lane, name)| Step { lane: lane.into(), name: name.into(), dice: dice.roll() & 0xffff })).collect()
}

/// Where it broke, and what was said there.
#[derive(Debug, Clone)]
pub struct Broke {
    pub at: String,
    pub why: String,
}
pub struct Ran {
    pub reached: BTreeMap<String, u64>,
    /// Everything that left the core, in its order, and every byte.
    pub trail: Vec<String>,
    pub said: Vec<u8>,
}

thread_local!(static BROKE: RefCell<Option<Broke>> = const { RefCell::new(None) });
/// Remembers where each panic was, and prints nothing.
pub fn listen() {
    std::panic::set_hook(Box::new(|it| {
        let at = it.location().map_or("?".into(), |at| format!("{}:{}", at.file(), at.line()));
        let why = it.payload_as_str().unwrap_or("?").to_string();
        BROKE.set(Some(Broke { at, why }));
    }));
}

pub fn runs(steps: &[Step]) -> Result<Ran, Broke> {
    catch_unwind(AssertUnwindSafe(|| {
        let (mut run, mut lanes, mut reached) = (Run::new(), domains::lanes(), BTreeMap::new());
        for step in steps {
            let lane = lanes.iter_mut().find(|lane| lane.name() == step.lane).unwrap_or_else(|| panic!("nobody has the step {step}"));
            if lane.step(&step.name, &mut run, &mut Dice(step.dice)).is_some() {
                *reached.entry(format!("{}.{}", step.lane, step.name)).or_default() += 1;
            }
            run.look();
            lanes.iter_mut().for_each(|lane| lane.always(&run));
        }
        run.heals();
        lanes.iter_mut().for_each(|lane| lane.at_rest(&run));
        reached.extend(run.reached.iter().map(|(what, times)| (what.to_string(), *times)));
        let mut world = run.desk.there.0.borrow_mut();
        Ran { reached, trail: std::mem::take(&mut world.trail), said: std::mem::take(&mut world.said) }
    }))
    .map_err(|_| BROKE.take().expect("somebody listens"))
}

/// As few steps as still break in the same place.
pub fn shorter(mut steps: Vec<Step>, broke: &Broke) -> Vec<Step> {
    let mut many = steps.len().div_ceil(2);
    while many > 0 {
        let mut at = 0;
        while at < steps.len() {
            let mut fewer = steps.clone();
            fewer.drain(at..(at + many).min(steps.len()));
            if runs(&fewer).is_err_and(|it| it.at == broke.at) { steps = fewer } else { at += many }
        }
        many /= 2;
    }
    steps
}
