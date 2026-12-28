//! What one file says of its domain: what people do with it, what goes wrong, and what must stay true. All else of a run
//! is there for it: the core and the world around it, kills, a judge, the count of what was reached, and shorter runs.
//!
//! A step does something through `Run`: somebody asks for a real command of the domain (`Run::asks`, with what that does), or
//! the world changes something (`Run::does`). Who there is: `run::WINDOW` and the four after it. Only the engine's own lanes ask
//! for scripts (`deckhand_core::probe`).

use deckhand_core::engine::testing::What as Left;
use serde::Serialize;
use serde_json::Value;

use crate::{judge::Rows, run::Run};

/// `None`: nothing was there to do it to. Then it doesn't count as reached.
pub type Did = Option<()>;
/// Its name, how often it comes beside all others, and what it does.
pub type Step<L> = (&'static str, u32, fn(&mut L, &mut Run, &mut Dice) -> Did);

/// The value is what the lane itself knows of a run, from what it did and heard. It begins empty with each run.
pub trait Lane: Default + 'static {
    /// Each has to be reached in the lane's own runs, or they fail.
    const STEPS: &'static [Step<Self>];
    /// What else has to be: `run.reached("…")`.
    const SOMETIMES: &'static [&'static str] = &[];
    /// The lanes without which nothing happens in its own runs. (What goes wrong with everything alike is always there.)
    const WITH: &'static [&'static str] = &[];
    /// Whether the core does this of itself, for something that the lane knows of. It is asked of whatever does something and that
    /// no request wants, once for each time. If no lane claims it, the run fails.
    fn claims(&mut self, _: &Run, _: &Left) -> bool {
        false
    }
    /// Last chance to observe live evidence, checked against the store the next core will read.
    fn before_restart(&mut self, _: &Run, _: &Rows) {}
    /// What holds after every step, by a plain `assert!`. What people heard in it: `Run::heard`.
    fn always(&mut self, _: &mut Run) {}
    /// It takes back whatever it did that keeps others from going on.
    fn heals(&mut self, _: &mut Run) {}
    /// What holds once everything has healed and nothing is left to do.
    fn at_rest(&mut self, _: &mut Run) {}
}

/// One thing that a request does. The judge looks for it in the world, and never asks the core.
#[derive(Debug, Clone)]
pub struct Does {
    pub what: What,
    /// Whoever hears *done* finds it. Else it is only one of the things that may come of it.
    pub must: bool,
    /// It is done also if what comes before it failed, or nobody wanted that any more: the command says so itself.
    pub anyway: bool,
    /// Nobody waits for it: it leaves at any time after what comes before it, also when the request is over. It counts as done
    /// by the request all the same.
    pub beside: bool,
    /// What the store has in this row would be lost with it: the user has agreed to just that.
    pub loses: Option<(&'static str, String)>,
}
#[derive(Debug, Clone)]
pub enum What {
    /// It leaves and does something, once.
    Acts(Left),
    /// It leaves and changes nothing.
    Looks(Left),
    /// The holder starts a program, and this is among its arguments.
    Runs(String),
    /// The store has this row, with this in it. `shared`: others change it, too.
    Row {
        table: &'static str,
        key: String,
        has: Value,
        shared: bool,
    },
    File {
        at: String,
        text: String,
    },
    Nothing,
}
impl Does {
    fn of(what: What) -> Self {
        Self { what, must: true, anyway: false, beside: false, loses: None }
    }
    pub fn acts(what: Left) -> Self {
        Self::of(What::Acts(what))
    }
    pub fn looks(what: Left) -> Self {
        Self::of(What::Looks(what))
    }
    pub fn runs(whose: impl Into<String>) -> Self {
        Self::of(What::Runs(whose.into()))
    }
    /// `has`: these fields of it, or all of it if it has none. Nobody else makes that so.
    pub fn row(table: &'static str, key: &impl Serialize, has: Value) -> Self {
        Self::of(What::Row { table, key: json(key), has, shared: false })
    }
    /// The same of one that others change, too: if the request was refused, it says nothing.
    pub fn shared(table: &'static str, key: &impl Serialize, has: Value) -> Self {
        Self::of(What::Row { table, key: json(key), has, shared: true })
    }
    pub fn saves(at: impl Into<String>, text: impl Into<String>) -> Self {
        Self::of(What::File { at: at.into(), text: text.into() })
    }
    /// For a request that changes nothing and starts nothing: why.
    pub fn nothing(why: &str) -> Vec<Self> {
        assert!(!why.is_empty(), "why?");
        vec![Self::of(What::Nothing).perhaps()]
    }
    /// Somebody else can have done the same.
    pub fn with_others(mut self) -> Self {
        if let What::Row { shared, .. } = &mut self.what {
            *shared = true;
        }
        self
    }
    pub fn perhaps(self) -> Self {
        Self { must: false, ..self }
    }
    pub fn beside(self) -> Self {
        Self { beside: true, ..self.perhaps() }
    }
    pub fn anyway(self) -> Self {
        Self { anyway: true, ..self }
    }
    pub fn loses(self, table: &'static str, key: &impl Serialize) -> Self {
        Self { loses: Some((table, json(key))), ..self }
    }
}
/// A key or a message, as the store and the wire have it.
pub fn json(what: &impl Serialize) -> String {
    serde_json::to_value(what).expect("it has a form").to_string()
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
    /// The names of its steps, and how often each comes. By their names: in which order the lane has them changes no run.
    fn steps(&self) -> Vec<(&'static str, u32)>;
    fn sometimes(&self) -> &'static [&'static str];
    fn with(&self) -> &'static [&'static str];
    fn step(&mut self, name: &str, run: &mut Run, dice: &mut Dice) -> Did;
    fn claims(&mut self, run: &Run, left: &Left) -> bool;
    fn before_restart(&mut self, run: &Run, next: &Rows);
    fn always(&mut self, run: &mut Run);
    fn heals(&mut self, run: &mut Run);
    fn at_rest(&mut self, run: &mut Run);
}
impl<L: Lane> AnyLane for L {
    fn steps(&self) -> Vec<(&'static str, u32)> {
        let mut all: Vec<_> = L::STEPS.iter().map(|(name, often, _)| (*name, *often)).collect();
        all.sort_unstable();
        all
    }
    fn sometimes(&self) -> &'static [&'static str] {
        L::SOMETIMES
    }
    fn with(&self) -> &'static [&'static str] {
        L::WITH
    }
    fn step(&mut self, name: &str, run: &mut Run, dice: &mut Dice) -> Did {
        let (_, _, does) = L::STEPS.iter().find(|(its, ..)| *its == name).expect("the plan has only steps that there are");
        does(self, run, dice)
    }
    fn claims(&mut self, run: &Run, left: &Left) -> bool {
        Lane::claims(self, run, left)
    }
    fn before_restart(&mut self, run: &Run, next: &Rows) {
        Lane::before_restart(self, run, next);
    }
    fn always(&mut self, run: &mut Run) {
        Lane::always(self, run);
    }
    fn heals(&mut self, run: &mut Run) {
        Lane::heals(self, run);
    }
    fn at_rest(&mut self, run: &mut Run) {
        Lane::at_rest(self, run);
    }
}
