//! What was used, from the turns in Pi's chats: by provider, by model and by what a helper is for, today, in 7 days and in 30.
//!
//! *Today* begins at midnight where the user is; the other two go back so many days from now. So everything is summed up anew each time,
//! also of chats in which nothing has changed.

use std::{cmp::Reverse, collections::BTreeMap, sync::Arc};

use deckhand_protocol::{
    number::Count,
    text::{Line, Wall},
    view::{ModelSum, ModelUsage, RoleSum, RoleUsage, UsageSum},
};

/// In milliseconds.
const DAY: i64 = 24 * 60 * 60 * 1000;
/// What is older is nowhere.
pub const LONGEST: i64 = 30 * DAY;
const PROVIDERS_MAX: usize = 32;
const MODELS_MAX: usize = 8;
/// Of the helpers. The last one stands for all that there are more.
const ROLES_MAX: usize = 16;
const OTHER: &str = "other";

/// One call of a model.
#[derive(Debug, Clone, PartialEq)]
pub struct Turn {
    /// In milliseconds since 1970.
    pub at: i64,
    pub provider: Arc<str>,
    pub model: Arc<str>,
    /// All of them: what came from the cache and went into it, too.
    pub tokens: u64,
    pub usd: f64,
}
/// What one file with a chat gives: one run, if it is a helper's.
#[derive(Debug, Clone, Copy)]
pub struct Run<'a> {
    pub turns: &'a [Turn],
    /// `None`: the user's own chat.
    pub role: Option<&'a str>,
    /// From its first line to its last, in milliseconds.
    pub took: u64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sums {
    pub providers: Vec<Provider>,
    /// First that of the user's own chats, without a name.
    pub roles: Vec<RoleUsage>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Provider {
    pub name: Line,
    pub used: [UsageSum; 3],
    pub models: Vec<ModelUsage>,
}

/// `n`: turns, or runs of a role.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Sum {
    n: u64,
    tokens: u64,
    usd: f64,
}
impl Sum {
    fn add(&mut self, more: Self) {
        self.n += more.n;
        self.tokens = self.tokens.saturating_add(more.tokens);
        self.usd += more.usd;
    }
}
/// Today, in 7 days, in 30.
type Periods = [Sum; 3];
fn add(all: &mut Periods, more: Sum, is_in: [bool; 3]) {
    all.iter_mut().zip(is_in).filter(|(_, is_in)| *is_in).for_each(|(sum, _)| sum.add(more));
}
/// The most expensive first, then the one with the most tokens.
fn by_worth(sum: &Sum) -> impl Ord + use<> {
    // (what is money is never negative, and so its bits are in its order)
    Reverse((sum.usd.max(0.0).to_bits(), sum.tokens, sum.n))
}

#[derive(Default)]
struct Role {
    used: Periods,
    took: u64,
    timed: u64,
}
impl Role {
    fn add(&mut self, more: &Self) {
        self.used.iter_mut().zip(more.used).for_each(|(sum, more)| sum.add(more));
        self.took += more.took;
        self.timed += more.timed;
    }
    fn told(self, role: Option<&str>) -> RoleUsage {
        let [today, week, month] = self.used.map(|sum| RoleSum { runs: count(sum.n), tokens: count(sum.tokens), usd: sum.usd });
        // (how long a chat of the user's own stays open says nothing)
        let average_ms = role.and(self.took.checked_div(self.timed)).map(count);
        RoleUsage { today, week, month, role: role.map(Line::cleaned), average_ms }
    }
}

pub fn sums<'a>(runs: impl Iterator<Item = Run<'a>>, now: Wall, midnight: Wall) -> Sums {
    assert!(midnight <= now && now.ms() - midnight.ms() < 2 * DAY, "today began at another time");
    let since = [midnight.ms(), now.ms() - 7 * DAY, now.ms() - LONGEST];
    let mut providers: BTreeMap<&str, (Periods, BTreeMap<&str, Periods>)> = BTreeMap::new();
    let mut roles: BTreeMap<Option<&str>, Role> = BTreeMap::new();
    for run in runs {
        let mut was_in = [false; 3];
        for turn in run.turns.iter().filter(|turn| turn.at >= since[2]) {
            let is_in = since.map(|since| turn.at >= since);
            let one = Sum { n: 1, tokens: turn.tokens, usd: turn.usd };
            let (all, models) = providers.entry(&turn.provider).or_default();
            add(all, one, is_in);
            if !turn.model.is_empty() {
                add(models.entry(&turn.model).or_default(), one, is_in);
            }
            add(&mut roles.entry(run.role).or_default().used, Sum { n: 0, ..one }, is_in);
            was_in = [0, 1, 2].map(|at| was_in[at] || is_in[at]);
        }
        if was_in[2] {
            let role = roles.entry(run.role).or_default();
            add(&mut role.used, Sum { n: 1, ..Sum::default() }, was_in);
            role.took += run.took;
            role.timed += u64::from(run.took > 0);
        }
    }
    Sums { providers: in_order(providers), roles: told(roles) }
}
fn in_order(all: BTreeMap<&str, (Periods, BTreeMap<&str, Periods>)>) -> Vec<Provider> {
    let mut all: Vec<_> = all.into_iter().collect();
    // (Antigravity's have no price, so by that nobody would find them)
    all.sort_by_cached_key(|(name, (used, _))| (!name.starts_with("antigravity"), by_worth(&used[1]), by_worth(&used[2])));
    all.truncate(PROVIDERS_MAX);
    let told = |(name, (used, models)): (&str, (Periods, BTreeMap<&str, Periods>))| {
        let mut models: Vec<_> = models.into_iter().collect();
        models.sort_by_cached_key(|(_, used)| by_worth(&used[2]));
        models.truncate(MODELS_MAX);
        let used = used.map(|sum| UsageSum { tokens: count(sum.tokens), turns: count(sum.n), usd: sum.usd });
        Provider { name: Line::cleaned(name), used, models: models.into_iter().map(|(name, used)| model(name, used)).collect() }
    };
    all.into_iter().map(told).collect()
}
fn model(name: &str, used: Periods) -> ModelUsage {
    let [today, week, month] = used.map(|sum| ModelSum { tokens: count(sum.tokens), usd: sum.usd });
    ModelUsage { model: Line::cleaned(name), today, week, month }
}
/// Whatever is left out of the list is in its `other`, so that it always comes to the whole.
fn told(mut roles: BTreeMap<Option<&str>, Role>) -> Vec<RoleUsage> {
    let own = roles.remove(&None).map(|role| role.told(None));
    let has_too_many = roles.len() > ROLES_MAX;
    let other = if has_too_many { roles.remove(&Some(OTHER)) } else { None };
    let mut helpers: Vec<_> = roles.into_iter().collect();
    helpers.sort_by_cached_key(|(_, role)| by_worth(&role.used[2]));
    if has_too_many {
        let mut other = other.unwrap_or_default();
        helpers.drain(ROLES_MAX - 1..).for_each(|(_, role)| other.add(&role));
        helpers.push((Some(OTHER), other));
    }
    own.into_iter().chain(helpers.into_iter().map(|(name, role)| role.told(name))).collect()
}
fn count(n: u64) -> Count {
    Count::from(0).plus(n)
}
