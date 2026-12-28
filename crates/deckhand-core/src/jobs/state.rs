//! What stays of a job beside its note: a row for each job, one for each time that it runs, one for what that cost, and what holds for
//! all of them. Which of them waits, how many run and what a month has cost is worked out from these, and is written nowhere else.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use deckhand_files::acts::Id;
use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{
    activity::Exit,
    command::automation::{BlockedAction, HandoffStatus, JobSetLimits, RunStatus, StepKind},
    id::{AgentId, ConversationId, JobId, MailId, ProjectId, RunId, SessionId, TabId},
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
pub(super) const RECENT_MAX: usize = 10;
/// Maximum `Needs you` items retained per run (deduped).
pub const NEEDS_YOU_MAX: usize = 20;
/// Maximum handoff items allowed per run.
pub const HANDOFF_ITEMS_MAX: usize = 100;
/// Default max sessions opened by a handoff step.
pub const HANDOFF_SESSIONS_DEFAULT: usize = 5;
/// Hard cap on sessions opened by a handoff step.
pub const HANDOFF_SESSIONS_MAX: usize = 20;
/// Maximum length of `CurrentRun.output` in bytes.
pub const LIVE_OUTPUT_BYTES_MAX: usize = 600;
/// Retention bounds for ended runs per job.
pub const RETENTION_RUNS_MAX: usize = 100;
pub const RETENTION_DAYS_MAX: i64 = 30;

fn default_true() -> bool {
    true
}
fn is_true(v: &bool) -> bool {
    *v
}
fn is_zero_usize(v: &usize) -> bool {
    *v == 0
}
fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}
fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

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
    /// Last opened project/session links, preserved across runs that open nothing new.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub last_opened: Vec<OpenedRecord>,
    /// First-script baselines keyed by step key (name or index), updated only after clean delivery.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub script_baselines: BTreeMap<String, ScriptBaseline>,
    /// Active handoff reservations keyed by folded (trimmed lowercase) handoff key.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub handoff_open: BTreeMap<String, HandoffReservation>,
    /// Pruned rows leave only the identity of directories still to be removed.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub removing: BTreeMap<RunId, Id>,
    /// Private siblings owned until git publishes them or a fresh worker removes them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub removing_clones: BTreeMap<Place, Id>,
}
/// A project or session opened by a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenedRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<Place>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<ConversationId>,
}
/// Baseline for first-script unchanged suppression.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptBaseline {
    pub hash: Sha256,
    /// Order-insensitive canonical signature (sorted normalized items/lines) to detect reorder/repeat-only changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multiset_hash: Option<Sha256>,
    /// Redacted preview text (bounded <= 4 KiB) for computing diffs on the next run.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<RunId>,
}
/// Reservation preventing duplicate handoff sessions for `(job, folded_key, conversation)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoffReservation {
    pub key: Line,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<ConversationId>,
    pub run: RunId,
    pub at: Wall,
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
    /// Obtained only by exclusive creation, never by looking up the name later.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<Active>,
    /// The program that it is at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child: Option<ChildKey>,
    /// It is to end, and as what.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<RunStatus>,
    /// What this row says is to be done, and nobody has done yet.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub owes: BTreeSet<Owed>,
    /// Per-step job agent identity for fresh Deckhand control tokens (revoked between steps).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentId>,
    /// Current step index within `note.steps`.
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub step: usize,
    /// Durable per-step execution records.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<StepRecord>,
    /// Cumulative milliseconds spent in Pi (Prompt/FollowUp) steps only (excludes scripts).
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub pi_ms: u64,
    /// Total Pi `turn_end` events counted across this run.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub turns: u32,
    /// Total tokens reported across assistant `message_end` events.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub tokens: u64,
    /// Exit status of the last/failing step program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<Exit>,
    /// Short redacted headline for the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headline: Option<Line>,
    /// Latest redacted Pi answer text (fallback for missing step output except handoff JSON).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    /// Redacted markdown report text for inline reading and writing `summary.md`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_text: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub report_truncated: bool,
    /// Deduped items requiring user attention (at most `NEEDS_YOU_MAX`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs_you: Vec<Line>,
    /// Commands refused/blocked during this run (redacted).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked: Vec<BlockedAction>,
    /// Projects or sessions opened during this run.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opened: Vec<OpenedRecord>,
    /// Per-item durable handoff receipts and provisional session tracking.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub handoff: Vec<HandoffItemState>,
    /// Whether the user has read this run's outcome. Defaults true for legacy rows without this field.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub read: bool,
    /// Whether open points / needs_you were dismissed separately from reading.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub handled: bool,
    /// Whether `job.finished` / bell notification was already emitted (prevents double-notify on report retry).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub notified: bool,
    /// Whether the job note's `## Recent runs` section was already updated for this run.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub note_updated: bool,
    /// Pending first-script baseline to commit only if final delivery succeeds cleanly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_pending: Option<(String, ScriptBaseline)>,
    /// Wall clock when the current step started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_started_at: Option<Wall>,
    /// Progress line shown in `CurrentRun`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<Line>,
    /// Redacted tail of live output (<= 600 bytes) shown in `CurrentRun`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_output: Option<String>,
    /// Last canonical `tool + sorted-args` call key and consecutive streak count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_call: Option<(String, u32)>,
    /// Count of failed clone attempts during handoff (separate budget from opened sessions).
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub clone_failures: u32,
}
/// What the launched step means, independent of subsequent scans. Only the names of environment
/// variables may go to disk. Monotonic moments survive a core restart on the same boot as the holder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Active {
    pub limits: Limits,
    pub script_env: Vec<String>,
    pub runs_unchanged: bool,
    pub plain: bool,
    pub next: Option<StepKind>,
    pub started: Moment,
    pub activity: Moment,
    pub deadline: Option<Moment>,
    /// Absolute byte position in the original stream, not the length after redaction.
    pub offset: u64,
    /// Redacted script output, or the unfinished JSONL line only.
    pub pending: String,
    pub errors: String,
    pub error_offset: u64,
}

/// Durable record of one executed (or active) step within a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepRecord {
    pub kind: StepKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default)]
    pub seconds: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<RunStatus>,
    /// Path where this step wrote its output file (`{out}` / `{prev}` / `{<name>}`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_file: Option<Place>,
    /// Redacted output text cached for downstream steps (bounded).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_text: Option<String>,
    /// Saved Pi conversation file produced by a `Prompt` step (required by subsequent `FollowUp`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<Place>,
}
/// Durable per-item state for a handoff step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoffItemState {
    pub key: Line,
    /// Trimmed ASCII-lowercased key used for `(job, folded_key, conversation)` deduplication.
    pub folded_key: String,
    pub status: HandoffStatus,
    pub folder: Line,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub real_folder: Option<Place>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clone_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab: Option<TabId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<ConversationId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_file: Option<Place>,
    /// Mail id queued with `activity::tell`, used to withdraw on timeout/stop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mail: Option<MailId>,
    /// Session was opened by this handoff and not yet delivered or taken over.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub provisional: bool,
    /// Prompt was accepted/delivered to the tab.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub delivered: bool,
    /// Whether this item failed with a transient/retryable error (blocks baseline advancement).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub retryable: bool,
    /// Private sibling temporary directory during an in-flight clone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clone_tmp: Option<Place>,
    /// Pending clone or open waiting for worker/bridge.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pending: bool,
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
#[cfg(test)]
impl Phase {
    pub fn status(&self) -> Option<RunStatus> {
        match self {
            Self::Ended(end) => Some(end.status),
            _ => None,
        }
    }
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
    /// Ready to launch the next step (`run.step`) in `due`.
    NextStep,
    /// A file worker must finish before the next step becomes runnable.
    Files,
    /// Handoff preparation, cloning, opening, or prompt delivery is active.
    Handoff,
    /// Its report, and telling somebody of it.
    Report,
}
/// Raw streaming data and worker timers. Only Active's redacted checkpoint goes to the store.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LiveStep {
    pub secrets: super::Secrets,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdout_bytes: u64,
    pub stderr_bytes: u64,
    pub stdout_overflow: bool,
    pub stderr_overflow: bool,
    /// Unparsed partial JSONL line from Pi stdout.
    pub jsonl_buf: Vec<u8>,
    /// Cumulative USD charged across Pi `message_end` events in this run.
    pub cost_usd: f64,
    /// Whether any assistant message reported unknown cost.
    pub cost_unknown: bool,
    /// Whether this run has any in-flight report write or retry backoff.
    pub report_not_before: Option<Moment>,
    /// Handoff delivery deadline per item index.
    pub handoff_deadlines: BTreeMap<usize, Moment>,
    /// Active clone worker deadline.
    pub clone_deadline: Option<Moment>,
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
    /// Suppress these exact retired definitions when scanning a shared folder.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub retired: BTreeMap<JobId, Sha256>,
    /// An automatic job already offered or retired must not be seeded again.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub offered: BTreeSet<JobId>,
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
        let active = run.owes.contains(&Owed::Start) || run.owes.contains(&Owed::NextStep) || run.owes.contains(&Owed::Handoff) || run.owes.contains(&Owed::Files) || run.child.is_some();
        assert!(run.runs() == active, "{id} runs, and nothing of it is to begin or has: {run:?}");
        if let Some(active) = &run.active {
            assert!(run.child.is_some() && run.step + 1 == run.steps.len(), "{id} checkpoint without a launched step");
            assert!(active.activity >= active.started, "{id} activity before launch");
            if let Some(live) = jobs.live_steps.get(id) {
                assert!(active.offset <= live.stdout_bytes && active.error_offset <= live.stderr_bytes, "{id} acknowledged unread data");
            }
        }
        assert!(run.child.is_none() || !run.owes.contains(&Owed::Start), "{id} has begun, and is to begin");
        assert!(run.needs_you.len() <= NEEDS_YOU_MAX, "{id} has more than {NEEDS_YOU_MAX} needs_you items");
        assert!(run.handoff.len() <= HANDOFF_ITEMS_MAX, "{id} has more than {HANDOFF_ITEMS_MAX} handoff items");
        for item in &run.handoff {
            assert_eq!(item.folded_key, item.key.as_str().trim().to_ascii_lowercase(), "{id} handoff folded_key mismatch");
            assert!(!item.delivered || !item.provisional, "{id} delivered item still provisional");
            assert!(!item.provisional || item.session.is_some(), "{id} provisional handoff item lacks a session");
        }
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
    for (id, _) in jobs.live_steps.iter() {
        assert!(jobs.runs.get(id).is_some_and(|r| r.runs() || r.owes.contains(&Owed::Report)), "orphan live_steps entry for {id}");
    }
    for (job_id, job) in jobs.jobs.iter() {
        assert!(job.recent.len() <= RECENT_MAX, "a job's lines have no end");
        for (folded, res) in &job.handoff_open {
            assert_eq!(folded, &res.key.as_str().trim().to_ascii_lowercase(), "{job_id} handoff_open key not folded");
        }
    }
    assert!(jobs.spending.iter().all(|(_, spent)| spent.usd.is_none_or(|usd| usd.is_finite() && usd >= 0.)), "money that isn't any");
}

/// Directory on disk for a run's artifacts (`<data>/v2/jobs/runs/<job>/<run>`).
pub fn run_dir(model: &Model, job: &JobId, run: &RunId) -> Place {
    model.engine.setup().data.inside(&format!("v2/jobs/runs/{job}/{run}")).expect("valid run dir")
}
/// Path to a run's redacted markdown summary (`summary.md`).
pub fn report_path(model: &Model, job: &JobId, run: &RunId) -> Place {
    run_dir(model, job, run).inside("summary.md").expect("valid report path")
}
/// Path to a run's steps output directory (`steps/`).
pub fn steps_dir(model: &Model, job: &JobId, run: &RunId) -> Place {
    run_dir(model, job, run).inside("steps").expect("valid steps dir")
}

/// `2026-11-01 07:00`, in local time.
pub fn stamp(zone: &TimeZone, at: Wall) -> String {
    clock::local(zone, at).strftime("%Y-%m-%d %H:%M").to_string()
}
/// For the moment that a clock on the wall shows.
pub fn when(now: crate::engine::Now, at: Wall) -> Moment {
    now.mono.after(clock::between(now.wall, at).min(Duration::from_secs(366 * 86_400)))
}
