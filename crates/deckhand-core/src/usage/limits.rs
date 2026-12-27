//! What is known of one account's plan: what each source said last, and when. **This is its one home.** The page, the launch check and
//! the time of the next read are worked out from it.
//!
//! Unknown isn't nothing: a limit without a number says so. And red isn't used up: only the harness itself says that a limit is reached.

use deckhand_protocol::{
    agent::{LimitUse, UsageFact},
    error::Refusal,
    text::{Line, Wall},
    view::{UsageLimit, UsageState},
};
use serde::{Deserialize, Serialize};

use crate::model::place::{Place, Words};

/// Windows of one account.
pub const LIMITS_MAX: usize = 8;
/// Of any text that a harness says, in bytes.
const SAID_MAX: usize = 80;
/// How long a limit counts as reached if nobody said when it ends, in milliseconds. A client fades what is older, too.
const HOUR: i64 = 60 * 60 * 1000;
/// The status line and the background read round the same reset apart, in milliseconds.
const SAME_RESET: i64 = 60 * 1000;
pub const FIVE_HOURS: u32 = 5 * 60;
pub const WEEK: u32 = 7 * 24 * 60;

/// What a harness said when it was asked.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    /// Never `NotRead`.
    pub is: UsageState,
    pub plan: Option<Line>,
    pub credits: Option<Line>,
    pub limits: Vec<Limit>,
    pub is_reached: bool,
    /// Which account that is, in the harness's own words. It is hashed at once, and neither kept nor told.
    pub account: Option<Words>,
}
impl Answer {
    pub fn is(is: UsageState) -> Self {
        Self { is, plan: None, credits: None, limits: vec![], is_reached: false, account: None }
    }
}
/// What whoever speaks with a harness's program does after a line of its output.
#[derive(Debug, PartialEq)]
pub enum Next {
    Waits,
    /// Writes these lines to it.
    Says(Vec<String>),
    /// Closes its input, and lets it end.
    Is(Result<Answer, Refusal>),
}
/// The whole conversation with a harness's program, whose output is lines. Whoever starts it writes `begins` to it, and stops it after
/// `super::ANSWER_WAIT` or `super::OUTPUT_MAX` bytes.
pub trait Talk {
    fn begins(&self) -> String;
    fn hears(&mut self, line: &[u8]) -> Next;
    /// Why there is no answer, if its output ended.
    fn ended(&self) -> Refusal;
}

/// One window of a plan. Without `name` it is of the whole account, else of one model or of another part.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Limit {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<Line>,
    /// `None`: the harness didn't say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets: Option<Wall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u32>,
}
impl Limit {
    fn is_full(&self) -> bool {
        self.percent >= Some(100.0)
    }
    /// It has begun anew since it was read, so nobody knows how much of it is used. (A reset that was over when it was read says nothing.)
    fn is_over(&self, read: Wall, now: Wall) -> bool {
        self.resets.is_some_and(|resets| read < resets && resets <= now)
    }
    fn is_same_window(&self, other: &Self) -> bool {
        let near = |(one, other): (Wall, Wall)| (one.ms() - other.ms()).abs() <= SAME_RESET;
        self.minutes == other.minutes && self.resets.zip(other.resets).is_some_and(near)
    }
}
/// A share, as it can be: what is no number, or less than nothing, isn't known.
pub fn percent(said: f64) -> Option<f64> {
    (said >= 0.0).then(|| said.min(100.0))
}
/// A reset, from seconds since 1970, which it is said in. **Nobody else makes a moment of them.** From the year 3000 on it isn't one.
pub fn from_seconds(seconds: f64) -> Option<Wall> {
    (1.0..32_503_680_000.0).contains(&seconds).then(|| Wall::at(seconds as i64 * 1000))
}
/// At most so many bytes of it.
pub fn cut(text: &str, most: usize) -> &str {
    &text[..text.floor_char_boundary(most)]
}
/// `None`: it is empty.
pub fn said(text: &str) -> Option<Line> {
    Some(Line::cleaned(text).cut(SAID_MAX)).filter(|line| !line.as_str().is_empty())
}
pub fn is_main_full(limits: &[Limit]) -> bool {
    limits.iter().any(|limit| limit.name.is_none() && limit.is_full())
}

/// What a tab's status line said.
#[derive(Debug, PartialEq)]
pub struct Live {
    limits: Vec<Limit>,
    spend: Option<Line>,
}
impl Live {
    /// `None`: it says nothing yet.
    pub fn of(fact: &UsageFact) -> Option<Self> {
        let limit = |of: &Option<LimitUse>, minutes| {
            let of = of.as_ref()?;
            let it = Limit { name: None, percent: percent(of.percent), resets: of.resets.filter(|at| at.ms() > 0), minutes: Some(minutes) };
            (it.percent.is_some() || it.resets.is_some()).then_some(it)
        };
        let limits: Vec<_> = [limit(&fact.five_hour, FIVE_HOURS), limit(&fact.seven_day, WEEK)].into_iter().flatten().collect();
        let money = |usd: Option<f64>| usd.filter(|usd| (0.0..1e9).contains(usd));
        let share = fact.spend.as_ref().and_then(|spend| percent(spend.percent));
        let spend = match (money(fact.spent_usd), money(fact.limit_usd).filter(|usd| *usd > 0.0)) {
            (Some(spent), Some(limit)) => Some(format!("spend ${spent:.2} of ${limit:.2}")),
            _ => share.map(|share| format!("spend {share:.0}%")),
        };
        (!limits.is_empty() || spend.is_some()).then(|| Self { limits, spend: spend.map(|it| Line::cleaned(&it)) })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Known {
    /// The folder that it was read in. Another one there is another account.
    pub home: Place,
    /// `NotRead` only while `reached` is remembered from a refused agent.
    pub is: UsageState,
    /// When all here was said but the named limits.
    pub read: Wall,
    /// A tab's status line said it.
    #[serde(default)]
    pub is_live: bool,
    /// Those of the whole account first.
    #[serde(default)]
    pub limits: Vec<Limit>,
    /// The same of the named ones, which only a read in the background has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub named: Option<Wall>,
    /// The harness says that no more can be used, and until when at most.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reached: Option<Wall>,
    /// When `reached` was recorded from an agent's exhaustion report, so an earlier poll cannot erase it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reached_at: Option<Wall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credits: Option<Line>,
    /// Which account it is, as a keyed hash that no view has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}
impl Known {
    /// A read that `began` then has answered now. What a status line said since is newer than its answer, so of that only the rest counts.
    pub fn answered(before: Option<Self>, home: Place, answer: Answer, account: Option<String>, began: Wall, now: Wall) -> Self {
        let Answer { is, plan, credits, limits, is_reached, account: _ } = answer;
        assert!(!matches!(is, UsageState::NotRead(_)), "an answer says how it is");
        let has_limits = matches!(is, UsageState::Read(_));
        let (named, main): (Vec<_>, Vec<_>) = limits.into_iter().filter(|_| has_limits).partition(|limit| limit.name.is_some());
        let newer_reached =
            before.as_ref().filter(|it| has_limits && it.reached_at.is_some_and(|at| at >= began) && it.reached.is_some_and(|until| until > now)).and_then(|it| it.reached.zip(it.reached_at));
        let live = before.filter(|it| has_limits && it.is_live && it.read >= began);
        let mut known = match live {
            Some(mut live) => {
                if let Some((until, at)) = newer_reached {
                    live.reached = live.reached.max(Some(until));
                    live.reached_at = live.reached_at.max(Some(at));
                }
                Self { credits: live.credits.or(credits), limits: main_of(live.limits), ..live }
            }
            None => {
                let reached = is_reached.then(|| reached_until(&main, now)).max(newer_reached.map(|(until, _)| until));
                let reached_at = newer_reached.map(|(_, at)| at).filter(|_| reached.is_some());
                Self { home, is, read: now, is_live: false, limits: main, named: None, reached, reached_at, plan: None, credits, account: None }
            }
        };
        known.limits.extend(named);
        known.limits.truncate(LIMITS_MAX);
        let named = known.limits.iter().any(|limit| limit.name.is_some()).then_some(now);
        Self { named, plan, account, ..known }
    }
    /// A tab's status line said this now. Within one window its share never goes down: another tab can still show an older one.
    pub fn live(before: Option<Self>, home: Place, live: Live, now: Wall) -> Self {
        let before = before.filter(|it| matches!(it.is, UsageState::Read(_)));
        let old = before.as_ref().map_or(&[][..], |it| &it.limits);
        let mut limits = live.limits;
        for limit in &mut limits {
            let old = old.iter().filter(|old| old.name.is_none() && old.is_same_window(limit)).filter_map(|old| old.percent);
            limit.percent = old.chain(limit.percent).reduce(f64::max);
        }
        // (Claude Code says it in no other way)
        let reached = is_main_full(&limits).then(|| reached_until(&limits, now));
        limits.extend(old.iter().filter(|old| old.name.is_some()).cloned());
        limits.truncate(LIMITS_MAX);
        let (named, plan, credits, account) = before.map_or((None, None, None, None), |it| (it.named, it.plan, it.credits, it.account));
        let read = UsageState::Read(deckhand_protocol::view::NothingMore {});
        Self { home, is: read, read: now, is_live: true, limits, named, reached, reached_at: None, plan, credits: live.spend.or(credits), account }
    }
    /// Only that a running agent was refused for its quota: nothing else has been read yet.
    pub fn spent(home: Place, now: Wall, until: Wall) -> Self {
        Self {
            home,
            is: UsageState::NotRead(deckhand_protocol::view::NothingMore {}),
            read: now,
            is_live: false,
            limits: vec![],
            named: None,
            reached: Some(until),
            reached_at: Some(now),
            plan: None,
            credits: None,
            account: None,
        }
    }
    /// Its limits, as a client is told them. It knows only one time for all of them: so one that has begun anew between its own and that
    /// one says no share here.
    pub fn shown(&self) -> Vec<UsageLimit> {
        let shown = |limit: &Limit| {
            let read = if limit.name.is_some() { self.named.unwrap_or(self.read) } else { self.read };
            let name = limit.name.clone().unwrap_or_else(|| Line::cleaned(&named_by_length(limit.minutes)));
            UsageLimit { name, percent: limit.percent.filter(|_| !limit.is_over(read, self.read)), resets: limit.resets, minutes: limit.minutes }
        };
        self.limits.iter().map(shown).collect()
    }
    pub fn check(&self) {
        assert!(!matches!(self.is, UsageState::NotRead(_)) || self.reached.is_some(), "a NotRead row exists only to remember a reached limit");
        assert!(self.limits.len() <= LIMITS_MAX, "{} limits of one account", self.limits.len());
        assert!(self.limits.is_sorted_by_key(|limit| limit.name.is_some()), "those of the whole account come first");
        assert!(self.limits.iter().all(|limit| limit.percent.is_none_or(|it| (0.0..=100.0).contains(&it))), "a share is 0 to 100: {:?}", self.limits);
        assert!(matches!(self.is, UsageState::Read(_)) || self.limits.is_empty(), "limits of an account without a plan");
        assert!(matches!(self.is, UsageState::Read(_) | UsageState::NotRead(_)) || self.reached.is_none(), "reached limit of an account without a plan");
        assert!(self.reached.is_some() || self.reached_at.is_none(), "reached_at without reached");
        assert_eq!(self.named.is_some(), self.limits.iter().any(|limit| limit.name.is_some()), "the named ones have a time of their own");
        assert!(self.account.as_ref().is_none_or(|hash| !hash.is_empty()), "no hash is none");
    }
}
fn main_of(limits: Vec<Limit>) -> Vec<Limit> {
    limits.into_iter().filter(|limit| limit.name.is_none()).collect()
}
/// Until the last of the full ones begins anew. Is none full, or nobody says when, then until the first of any does, or for an hour.
fn reached_until(main: &[Limit], now: Wall) -> Wall {
    let ends = |only_full: bool| main.iter().filter(move |limit| !only_full || limit.is_full()).filter_map(|limit| limit.resets).filter(|at| *at > now);
    ends(true).max().or(ends(false).min()).unwrap_or(Wall::at(now.ms() + HOUR))
}
/// Somebody who runs with this account was told that its quota is used up.
pub fn spent_until(resets: Option<Wall>, now: Wall) -> Wall {
    resets.filter(|at| *at > now).unwrap_or(Wall::at(now.ms() + HOUR))
}
/// `5h`, `wk`, `2d`: a client can say it otherwise by the `minutes`.
fn named_by_length(minutes: Option<u32>) -> String {
    const DAY: u32 = 24 * 60;
    match minutes.unwrap_or(0) {
        0 => "limit".into(),
        WEEK => "wk".into(),
        it if it % WEEK == 0 => format!("{}wk", it / WEEK),
        it if it % DAY == 0 => format!("{}d", it / DAY),
        it if it % 60 == 0 => format!("{}h", it / 60),
        it => format!("{it}m"),
    }
}
