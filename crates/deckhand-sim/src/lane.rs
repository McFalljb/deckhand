//! What one file says of its domain: what people do with it, what goes wrong, and what must stay true. All else of a run
//! is there for it: the core and the world around it, kills, a judge, the count of what was reached, and shorter runs.

use crate::run::Run;

/// `None`: nothing was there to do it to. Then it doesn't count as reached.
pub type Did = Option<()>;
/// Its name, how often it comes beside all others, and what it does.
pub type Step<L> = (&'static str, u32, fn(&mut L, &mut Run, &mut Dice) -> Did);

/// The value is what the lane itself knows of a run, from what it did and heard. It begins empty with each run.
pub trait Lane: Default + 'static {
    const NAME: &'static str;
    /// Each has to be reached in the 20 seeds of `pr`, or they fail.
    const STEPS: &'static [Step<Self>] = &[];
    /// What else has to be: `run.reached("…")`.
    const SOMETIMES: &'static [&'static str] = &[];
    /// What holds after every step, by a plain `assert!`.
    fn always(&mut self, _: &Run) {}
    /// What holds once everything has healed and nothing is left to do.
    fn at_rest(&mut self, _: &Run) {}
}

/// What a request has done once it is done, in this order. The judge looks for it in the world, and never asks the core.
#[derive(Debug, Clone)]
pub enum Does {
    /// This leaves and acts: a job or a call, by its text in the world's list.
    Leaves(String),
    /// The store has this row, with this in it. Nobody else makes that so.
    Row {
        table: &'static str,
        key: String,
        has: String,
    },
    /// The same of one that others change, too: if the request was refused, it says nothing.
    Shared {
        table: &'static str,
        key: String,
        has: String,
    },
    File {
        at: String,
        text: String,
    },
}

/// Each step has its own, made from its number. So a step does the same when others before it are taken out.
pub struct Dice(pub u64);
impl Dice {
    pub fn roll(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: u64) -> u64 {
        self.roll() % n
    }
    pub fn one_of<T>(&mut self, all: impl IntoIterator<Item = T>) -> Option<T> {
        let mut all: Vec<_> = all.into_iter().collect();
        (!all.is_empty()).then(|| all.swap_remove(self.below(all.len() as u64) as usize))
    }
}

/// Any `Lane`.
pub trait AnyLane {
    fn name(&self) -> &'static str;
    /// The names of its steps, and how often each comes.
    fn steps(&self) -> Vec<(&'static str, u32)>;
    fn sometimes(&self) -> &'static [&'static str];
    fn step(&mut self, name: &str, run: &mut Run, dice: &mut Dice) -> Did;
    fn always(&mut self, run: &Run);
    fn at_rest(&mut self, run: &Run);
}
impl<L: Lane> AnyLane for L {
    fn name(&self) -> &'static str {
        L::NAME
    }
    fn steps(&self) -> Vec<(&'static str, u32)> {
        L::STEPS.iter().map(|(name, often, _)| (*name, *often)).collect()
    }
    fn sometimes(&self) -> &'static [&'static str] {
        L::SOMETIMES
    }
    fn step(&mut self, name: &str, run: &mut Run, dice: &mut Dice) -> Did {
        let (_, _, does) = L::STEPS.iter().find(|(its, ..)| *its == name)?;
        does(self, run, dice)
    }
    fn always(&mut self, run: &Run) {
        Lane::always(self, run);
    }
    fn at_rest(&mut self, run: &Run) {
        Lane::at_rest(self, run);
    }
}
