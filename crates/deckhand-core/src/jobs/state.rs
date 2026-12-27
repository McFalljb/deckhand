//! What stays of a job beside its note: a row for each job, one for each time that it runs, one for what that cost, and what holds for
//! all of them. Which of them waits, how many run and what a month has cost is worked out from these, and is written nowhere else.

use std::{collections::BTreeSet, sync::Arc, time::Duration};

use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{
    command::automation::{JobSetLimits, RunStatus, StepKind},
    id::{JobId, RunId},
    text::{Line, Sha256, Wall},
};
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use super::{Jobs, clock, hash_of, note::Note};
use crate::{
    engine::UnitNo,
    model::{Model, place::Place},
};

/// Lines of what a job did last.
const RECENT_MAX: usize = 10;

// ---- in the store

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Job {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<Next>,
    /// When its last run ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<Wall>,
    /// The minute of its `at` that is used up, as its note has it: whether it ran then or was skipped. It has no other time before the
    /// note says a later one, whatever becomes of `enabled` there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used: Option<String>,
    /// It is paused, and why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<Pause>,
    /// Runs that failed since one didn't.
    #[serde(default)]
    pub failures: u32,
    /// The last run that ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<RunId>,
    /// What it did last, the newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent: Vec<Recent>,
}
/// When it is due, by the schedule that said so: with another one it is worked out anew.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Next {
    pub at: Wall,
    pub of: Sha256,
    /// When that was worked out. A clock that is far behind it now was wrong then, and so is this.
    pub from: Wall,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pause {
    pub why: Line,
    /// Nobody paused it: it went wrong.
    #[serde(default)]
    pub by_itself: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recent {
    pub line: Line,
    /// It didn't run, and why. The same again is the same line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<Skip>,
    pub times: u32,
}
/// Why a time that was due passed without a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Skip {
    Paused,
    /// Deckhand didn't run then.
    Closed,
    /// It did, and the machine slept.
    Asleep,
    OutsideHours,
    LimitReached,
    /// There is a limit, and nobody can tell whether it is reached.
    CostUnknown,
    StillGoing,
}
impl Skip {
    pub fn words(self) -> &'static str {
        match self {
            Self::Paused => "paused",
            Self::Closed => "closed",
            Self::Asleep => "asleep",
            Self::OutsideHours => "outside hours",
            Self::LimitReached => "limit reached",
            Self::CostUnknown => "spending unknown",
            Self::StillGoing => "previous run still going",
        }
    }
}
impl Job {
    /// The newest line. Skips of the same reason in a row are one, with their number.
    pub fn did(&mut self, line: Line, skipped: Option<Skip>) {
        match self.recent.first_mut() {
            Some(last) if skipped.is_some() && last.skipped == skipped => (last.line, last.times) = (line, last.times.saturating_add(1)),
            _ => self.recent.insert(0, Recent { line, skipped, times: 1 }),
        }
        self.recent.truncate(RECENT_MAX);
    }
}

/// **One time that a job runs, from when it is wanted to its end.** It is stored before anything of it is started, so whatever comes
/// after a crash can be told from it, and nothing starts twice.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub job: JobId,
    /// When it was due. `None`: somebody ran it by hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<Wall>,
    /// What didn't hold for it when it began, since the user ran it by hand. It holds for its later steps no more than for the first.
    #[serde(default)]
    pub despite: Despite,
    /// The text of its note: every byte that was approved.
    pub note: Sha256,
    /// What of that can't be another one while it runs: `shape`.
    pub shape: Sha256,
    pub phase: Phase,
    /// The program that it is at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child: Option<ChildKey>,
    /// It is to end, and as what.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<RunStatus>,
    /// What this row says is to be done, and nobody has done yet.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub owes: BTreeSet<Owed>,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Despite {
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub off: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Phase {
    /// All places are taken. Its time isn't used up by that: the job's `next` still says it.
    Waits,
    /// It has a place, and used up its time.
    Runs {
        since: Wall,
    },
    Ended(End),
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct End {
    pub at: Wall,
    pub since: Wall,
    pub status: RunStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<Line>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Owed {
    /// Its first step. Nobody has been told to start it: as long as it is here, nothing of this run has ever begun.
    Start,
    /// Its report, and telling somebody of it.
    Report,
}
impl Run {
    pub fn runs(&self) -> bool {
        matches!(self.phase, Phase::Runs { .. })
    }
    pub fn waits(&self) -> bool {
        self.phase == Phase::Waits
    }
}
/// What of a note a run can't go on without: where it runs, what it may, and which steps it has in which order. What a step says can be
/// put right meanwhile, and then it runs as it is written by then.
pub fn shape(note: &Note) -> Sha256 {
    let kind = |kind| match kind {
        StepKind::Script => "script",
        StepKind::Prompt => "prompt",
        StepKind::FollowUp => "follow_up",
        StepKind::Handoff => "handoff",
    };
    let steps: Vec<_> = note.steps.iter().map(|step| (kind(step.kind), &step.name)).collect();
    hash_of(&serde_json::to_string(&(&note.folder, note.access, note.is_plain, steps)).expect("words"))
}

/// What a run cost. It stays when the run, its job or its note is gone, until no period that somebody limits has that day in it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Spent {
    /// When it was charged last.
    pub at: Wall,
    /// `None`: nobody can tell.
    pub usd: Option<f64>,
}

/// What holds for all jobs. 0 is no limit.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    pub paused: bool,
    pub pi: Option<Place>,
    pub limits: Limits,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    pub run_usd: f64,
    pub run_seconds: u32,
    pub run_turns: u32,
    pub day_usd: f64,
    pub week_usd: f64,
    pub month_usd: f64,
    pub at_once: u32,
    /// The same call so often in a row is a loop, so long without a word is a stall, and so many failures in a row pause a job. None of
    /// the three can be switched off.
    pub same_call: u32,
    pub silent_seconds: u32,
    pub failures: u32,
}
impl Default for Limits {
    fn default() -> Self {
        let (run_usd, day_usd, week_usd, month_usd) = (0., 0., 0., 0.);
        Self { run_usd, run_seconds: 0, run_turns: 0, day_usd, week_usd, month_usd, at_once: 0, same_call: 5, silent_seconds: 600, failures: 3 }
    }
}
impl Limits {
    /// With what somebody chose. `None`: an amount of money that is none, and nothing is chosen.
    pub fn with(&self, set: &JobSetLimits) -> Option<Self> {
        let money = [set.run_usd, set.day_usd, set.week_usd, set.month_usd];
        let least = |set: Option<u32>, was: u32, least: u32| set.map_or(was, |set| set.max(least));
        money.iter().flatten().all(|usd| usd.is_finite() && *usd >= 0.).then(|| Self {
            run_usd: set.run_usd.unwrap_or(self.run_usd),
            run_seconds: set.run_seconds.unwrap_or(self.run_seconds),
            run_turns: set.run_turns.unwrap_or(self.run_turns),
            day_usd: set.day_usd.unwrap_or(self.day_usd),
            week_usd: set.week_usd.unwrap_or(self.week_usd),
            month_usd: set.month_usd.unwrap_or(self.month_usd),
            at_once: set.at_once.unwrap_or(self.at_once),
            same_call: least(set.same_call, self.same_call, 2),
            silent_seconds: least(set.silent_seconds, self.silent_seconds, 1),
            failures: least(set.failures, self.failures, 1),
        })
    }
    pub fn told(&self) -> JobSetLimits {
        JobSetLimits {
            run_usd: Some(self.run_usd),
            run_seconds: Some(self.run_seconds),
            run_turns: Some(self.run_turns),
            day_usd: Some(self.day_usd),
            week_usd: Some(self.week_usd),
            month_usd: Some(self.month_usd),
            at_once: Some(self.at_once),
            same_call: Some(self.same_call),
            silent_seconds: Some(self.silent_seconds),
            failures: Some(self.failures),
        }
    }
}

// ---- seen, and not stored

/// A note, as it was read last.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    pub text: Arc<str>,
    pub note: Arc<Note>,
    /// Why no command can name its job: it can't be read, or another note has its id.
    pub nameless: Option<String>,
    /// The real folder where it runs, if there is one.
    pub execution: Option<Place>,
}
impl Seen {
    pub fn id(&self) -> Option<&JobId> {
        self.note.id.as_ref().filter(|_| self.nameless.is_none())
    }
    pub fn hash(&self) -> Sha256 {
        hash_of(&self.text)
    }
}
/// The folder of the notes, and the looks at it.
#[derive(Debug, Clone, PartialEq)]
pub struct Folder {
    /// As somebody named it, and where that really is.
    pub named: Place,
    pub real: Option<Place>,
    /// Local time here. `None`: nobody has looked yet, and nothing is due.
    pub zone: Option<TimeZone>,
    /// When this core began with these notes: whatever was due before that, it missed.
    pub since: (Moment, Wall),
    pub is_looking: bool,
    /// Waiting runs from before this folder was configured have been reconciled.
    pub settled: bool,
    /// The next look, if nothing is due before that.
    pub next: Moment,
    /// Nor for anything that is due: the last one didn't settle it.
    pub not_before: Moment,
    /// When a note was written here last. A look that began before that has seen an older one.
    pub written: UnitNo,
    /// Whether a limit is reached, as of the last look.
    pub limit: Option<Skip>,
}

// ---- worked out

/// The job of this id, and the file of its note.
pub fn seen<'a>(model: &'a Model, job: &JobId) -> Option<(&'a Place, &'a Seen)> {
    model[Jobs].notes.iter().find(|(_, seen)| seen.id() == Some(job))
}
pub fn runs<'a>(model: &'a Model, job: &'a JobId) -> impl Iterator<Item = (&'a RunId, &'a Run)> {
    model[Jobs].runs.iter().filter(move |(_, run)| run.job == *job)
}
pub fn current<'a>(model: &'a Model, job: &'a JobId) -> Option<(&'a RunId, &'a Run)> {
    runs(model, job).find(|(_, run)| run.runs())
}
/// Whether a job is running, or an unreadable run row from a newer Deckhand might belong to it.
pub fn may_be_running(model: &Model, job: &JobId) -> bool {
    model[Jobs].runs.has_unread() || current(model, job).is_some()
}
pub fn waiting<'a>(model: &'a Model, job: &'a JobId) -> Option<(&'a RunId, &'a Run)> {
    runs(model, job).find(|(_, run)| run.waits())
}
/// `None`: a newer Deckhand wrote them, so nobody knows whether anything may run.
pub fn rules(model: &Model) -> Option<Rules> {
    let rules = &model[Jobs].rules;
    if rules.has_unread() { None } else { Some(rules.get(&()).cloned().unwrap_or_default()) }
}
pub fn has_place(model: &Model, limits: &Limits) -> bool {
    !model[Jobs].runs.has_unread() && (limits.at_once == 0 || model[Jobs].runs.iter().filter(|(_, run)| run.runs()).count() < limits.at_once as usize)
}
/// Whether all jobs together have spent what they may, or nobody can tell. Without a limit nobody asks.
pub fn limit(model: &Model, limits: &Limits, zone: &TimeZone, now: Wall) -> Option<Skip> {
    let spending = &model[Jobs].spending;
    let of_period = [limits.day_usd, limits.week_usd, limits.month_usd].into_iter().zip(clock::periods(zone, now)).filter(|(most, _)| *most > 0.);
    let sums: Vec<_> = of_period.map(|(most, began)| (most, spending.iter().filter(|(_, spent)| spent.at >= began).map(|(_, spent)| spent.usd).sum::<Option<f64>>())).collect();
    if sums.iter().any(|(most, sum)| sum.is_some_and(|sum| sum >= *most)) {
        return Some(Skip::LimitReached);
    }
    let is_unknown = !sums.is_empty() && spending.has_unread() || sums.iter().any(|(_, sum)| sum.is_none());
    is_unknown.then_some(Skip::CostUnknown)
}

/// What always holds.
pub fn check(model: &Model) {
    let jobs = &model[Jobs];
    let mut at_work = BTreeSet::new();
    for (id, run) in jobs.runs.iter() {
        assert!(run.runs() == (run.owes.contains(&Owed::Start) || run.child.is_some()), "{id} runs, and nothing of it is to begin or has: {run:?}");
        assert!(run.child.is_none() || !run.owes.contains(&Owed::Start), "{id} has begun, and is to begin");
        match &run.phase {
            Phase::Ended(_) => continue,
            Phase::Waits => {
                assert!(run.due.is_some(), "{id} waits without a time");
                if let Ok(job) = jobs.jobs.find(&run.job).transpose() {
                    let next = job.and_then(|job| job.next.as_ref()).map(|next| next.at);
                    assert_eq!(run.due, next, "{id} waits for a time that its job doesn't have: {run:?}");
                }
            }
            Phase::Runs { .. } => assert!(jobs.spending.find(id).is_some(), "nobody counts what {id} costs"),
        }
        assert!(at_work.insert((&run.job, run.waits())), "{} has two runs at once", run.job);
    }
    assert!(jobs.spending.iter().all(|(_, spent)| spent.usd.is_none_or(|usd| usd.is_finite() && usd >= 0.)), "money that isn't any");
    assert!(jobs.jobs.iter().all(|(_, job)| job.recent.len() <= RECENT_MAX), "a job's lines have no end");
}

/// `2026-11-01 07:00`, in local time.
pub fn stamp(zone: &TimeZone, at: Wall) -> String {
    clock::local(zone, at).strftime("%Y-%m-%d %H:%M").to_string()
}
/// For the moment that a clock on the wall shows.
pub fn when(now: crate::engine::Now, at: Wall) -> Moment {
    now.mono.after(clock::between(now.wall, at).min(Duration::from_secs(366 * 86_400)))
}
