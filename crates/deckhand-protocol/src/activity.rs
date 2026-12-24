//! What an agent is doing, as everybody is told it (`docs/plans/rust-core-rewrite.md` §3.14 A).
//!
//! [`Activity`] takes what is reported of an agent ([`Report`]) and answers what it is doing: [`Activity::state`]. That is
//! worked out from the facts each time. Nobody can store or set one, no integration sends one, and no reader works one out.
//!
//! | Who reports | What | How |
//! |---|---|---|
//! | an integration | turns, tasks, dialogs, the end of a quota | [`Report::Saw`] |
//! | the core | that the program runs or ended, a lost link, a prompt it gave, its own questions, the agents this one started | the others |

use std::collections::VecDeque;

use crate::{
    agent::{DialogOpenedFact, Fact, SubagentAskedFact, TaskBeganFact, TaskEndedFact, TaskKind, TaskRow, TurnEnd, WaitsFor},
    caller::{AgentRole, Caller},
    error::ErrorCode,
    id::{AgentId, AskId, HasIds, SeeId, TaskId},
    macros::{one_of, union, wire},
    number::Serial,
    text::{HarnessId, Line, Text, Wall},
};

/// At least one.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "Vec<T>", into = "Vec<T>", bound(serialize = "T: Clone + serde::Serialize"))]
pub struct NonEmpty<T>(Vec<T>);

impl<T> NonEmpty<T> {
    pub fn new(items: Vec<T>) -> Option<Self> {
        (!items.is_empty()).then_some(Self(items))
    }
    pub fn as_slice(&self) -> &[T] {
        &self.0
    }
}
impl<T> TryFrom<Vec<T>> for NonEmpty<T> {
    type Error = &'static str;
    fn try_from(items: Vec<T>) -> Result<Self, Self::Error> {
        Self::new(items).ok_or("at least one is needed")
    }
}
impl<T> From<NonEmpty<T>> for Vec<T> {
    fn from(items: NonEmpty<T>) -> Self {
        items.0
    }
}
impl<T: HasIds> HasIds for NonEmpty<T> {
    fn each_id(&mut self, see: SeeId<'_>) {
        self.0.each_id(see);
    }
}
#[cfg(feature = "export")]
impl<T: ts_rs::TS + 'static> ts_rs::TS for NonEmpty<T> {
    type WithoutGenerics = Self;
    type OptionInnerType = Self;
    fn name(cfg: &ts_rs::Config) -> String {
        let one = T::name(cfg);
        format!("[{one}, ...Array<{one}>]")
    }
    fn inline(cfg: &ts_rs::Config) -> String {
        Self::name(cfg)
    }
    fn visit_dependencies(visitor: &mut impl ts_rs::TypeVisitor) {
        Self::visit_generics(visitor);
    }
    fn visit_generics(visitor: &mut impl ts_rs::TypeVisitor) {
        visitor.visit::<T>();
        T::visit_generics(visitor);
    }
}
#[cfg(feature = "export")]
impl<T: schemars::JsonSchema> schemars::JsonSchema for NonEmpty<T> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        format!("NonEmpty_{}", T::schema_name()).into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({ "type": "array", "items": generator.subschema_for::<T>(), "minItems": 1 })
    }
}
#[cfg(test)]
impl<T: crate::sample::Sample> crate::sample::Sample for NonEmpty<T> {
    fn sample(from: &mut crate::sample::Source) -> Self {
        Self(vec![T::sample(from)])
    }
}

wire! {
    /// Its tab is there again after a restart, and it starts when it is shown.
    pub struct NotStarted {}
    pub struct Working {}
    /// Its turn is over, and work it will be woken by still runs.
    pub struct WaitingOnBackground { what: NonEmpty<TaskId> }
    /// `waits_for`: what the user has to do, if it is known.
    pub struct NeedsUser { ask: AskId ; waits_for: WaitsFor }
    pub struct Parked { why: Quota ; until: Wall }
    pub struct Idle {}
    /// Who reports for it is gone or silent, so nothing is claimed.
    pub struct Unknown { since: Wall }
    pub struct Exited { outcome: Outcome }

    pub struct Quota { harness: HarnessId ; account: Line }
    pub struct Succeeded { warnings: Vec<Line> }
    pub struct Failed { code: ErrorCode ; message: Line }
    pub struct Stopped { by: Caller }
    pub struct Lost {}
}

union! {
    "state"
    /// When several fit an agent, the first of `NotStarted`, `Exited`, `Unknown`, `NeedsUser`, `Parked`, `Working`,
    /// `WaitingOnBackground`, `Idle` is the one told.
    pub enum ActivityState {
        NotStarted(NotStarted) = "not_started",
        Working(Working) = "working",
        WaitingOnBackground(WaitingOnBackground) = "waiting_on_background",
        NeedsUser(NeedsUser) = "needs_user",
        Parked(Parked) = "parked",
        Idle(Idle) = "idle",
        Unknown(Unknown) = "unknown",
        Exited(Exited) = "exited",
    }
    "result"
    /// How work ended. Done with warnings is done.
    pub enum Outcome {
        Done(Succeeded) = "done",
        Failed(Failed) = "failed",
        Stopped(Stopped) = "stopped",
        /// Nobody knows: whoever held it went away with it.
        Lost(Lost) = "lost",
    }
}

one_of! {
    /// How a program ended, by what the system says of it: whether that was good or bad is for an `Outcome`.
    #[derive(Copy, Eq)]
    pub enum Exit {
        Code(i32) = "code",
        /// It was killed by this signal, and has no code.
        Signal(i32) = "signal",
    }
}

impl Exit {
    pub fn is_good(self) -> bool {
        self == Self::Code(0)
    }
}
impl std::fmt::Display for Exit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Code(code) => write!(f, "ended with code {code}"),
            Self::Signal(signal) => write!(f, "was killed by signal {signal}"),
        }
    }
}

/// What becomes of an agent whose account has no room left.
#[derive(Debug, Clone, PartialEq)]
pub enum OutOfRoom {
    /// It goes on with this model: the one that the user chose for it.
    GoOnWith(Line),
    /// It is parked, and continues once when there is room again. Without a time for that it waits for the user.
    Park(Parked),
}
impl Parked {
    /// `using`: the model it had when there was no room. `fallback`: the user's choice for this harness. `can_switch`:
    /// whether the harness can change the model of a conversation. Deckhand chooses no model by itself.
    pub fn or_fallback(self, using: Option<&Line>, fallback: Option<&Line>, can_switch: bool) -> OutOfRoom {
        match fallback.filter(|fallback| can_switch && using != Some(*fallback)) {
            Some(fallback) => OutOfRoom::GoOnWith(fallback.clone()),
            None => OutOfRoom::Park(self),
        }
    }
}

/// After a prompt that Deckhand gave, its turn has so long to begin. Until then the agent counts as working. Afterwards
/// nothing is known of one that reports through hooks, since its hook should have come, and one with a link is idle.
pub const TURN_WAIT_MS: i64 = 20_000;
/// So many ended tasks are remembered. One that runs is never forgotten.
pub const ENDED_MAX: usize = 32;
/// No agent runs more at once. What an integration says beyond that isn't believed.
pub const RUNNING_MAX: usize = 512;
/// So many later reports can overtake a hook, and it still counts as if it had come in time.
pub const OVERTAKEN_MAX: usize = 256;
/// Questions, warnings, subagents that were asked for.
const WAITING_MAX: usize = 32;

/// By both clocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Now {
    pub wall: Wall,
    /// The clock of this machine that hooks take `began` from (`agent.report`): nanoseconds, and never set back.
    pub clock: Serial,
}

/// What is reported of an agent.
#[derive(Debug, Clone, PartialEq)]
pub enum Report {
    /// Its program was started.
    Started,
    /// Its integration saw something. `began`: when the hook that saw it was started, as in `agent.report`.
    Saw {
        fact: Fact,
        began: Option<Serial>,
    },
    /// The link to its integration is gone. A new one begins with `Fact::Now`.
    LinkLost,
    /// Deckhand gave it a prompt that begins a turn.
    Prompted,
    /// The user is asked something for it: its `ask_user`, or whether one of its commands may be done.
    Asked(AskId),
    AskEnded(AskId),
    /// It started another agent, which wakes it when it ends.
    ChildStarted {
        agent: AgentId,
        title: Line,
    },
    /// Its end can be known before its start is. It stays ended, whatever is still said of its start.
    ChildEnded {
        agent: AgentId,
        outcome: Outcome,
    },
    /// One that ended goes on, as the same agent (`agent.resume`). To be said before its program is started.
    ChildGoesOn {
        agent: AgentId,
        title: Line,
    },
    /// It has to do without something, like a tool that isn't there.
    Warned(Line),
    /// Somebody ends it, and its program will follow.
    Stopping {
        by: Caller,
    },
    /// Its program ended. `None`: nobody knows how, as after a restart of the machine.
    Ended {
        exit: Option<Exit>,
    },
}

/// Why what was reported counts for nothing: it contradicts what is known. (That somebody spoke still counts.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Odd {
    /// Its program never ran.
    NotStarted,
    /// It runs already.
    Started,
    /// Its program has ended. Only a result still counts, and how a task ended: both can be on their way when it does.
    Over,
    /// No such task or question is known. If a hook said it, its beginning may still come, and then it has ended.
    Unknown,
    /// That one ended before. The first end counts.
    Ended,
    /// There can't be so many.
    TooMany,
    /// More than `OVERTAKEN_MAX` reports overtook it.
    Older,
}

/// Where the ids of new tasks and questions come from. It never gives one twice, except for the same thing: whoever
/// remembers the harness's own names over a restart can give the ids of before. Not every one it gives is used.
pub trait NewIds {
    fn task(&mut self, name: &Line) -> TaskId;
    fn ask(&mut self, dialog: &Line) -> AskId;
}

/// How an agent reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reporter {
    /// Over a link that is there as long as the agent.
    Link,
    /// Through hooks: short programs, and no link that could be lost. **Nothing is known of such an agent until its first
    /// hook came, and again when Deckhand gave it a prompt and no hook says in time that a turn began.**
    Hooks,
}

/// One agent: what it started, and what is known of it.
///
/// **What hooks say counts in the order in which they began,** whatever order they come in, and what comes twice counts
/// once. So the last reports are kept in that order. One that was overtaken is put in its place, and everything after it
/// is read again.
#[derive(Debug, Clone, PartialEq)]
pub struct Activity {
    who: Who,
    facts: Facts,
    /// With hooks: the last reports, and what was known before the first of them.
    recent: VecDeque<Said>,
    before: Facts,
}

#[derive(Debug, Clone, PartialEq)]
struct Who {
    agent: AgentId,
    role: AgentRole,
    harness: HarnessId,
    parent: Option<AgentId>,
    reporter: Reporter,
    /// It was started to give a result, and without one it failed.
    answers: bool,
}

/// A report, and when what it says began.
#[derive(Debug, Clone, PartialEq)]
struct Said {
    clock: Serial,
    at: Wall,
    report: Report,
}

#[derive(Debug, Clone, PartialEq)]
struct Task {
    name: Name,
    /// By the clock. With the name it says which one this is, when reports are read again.
    began: Serial,
    row: TaskRow,
    /// A subagent's, by which what was asked for finds it.
    agent_type: Option<Line>,
    /// Its own limit, and whether it may be quiet: another program does its work.
    until: Option<Wall>,
    elsewhere: bool,
    seen: Seen,
}
/// When a task last showed that something happens in it, and since when it was said to be quiet.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Seen {
    active: Wall,
    told: Option<Wall>,
}
/// The harness's own names and the core's agents can't be taken for each other.
#[derive(Debug, Clone, PartialEq)]
enum Name {
    Own(Line),
    Agent(AgentId),
}

#[derive(Debug, Clone, PartialEq, Default)]
struct Facts {
    tasks: Vec<Task>,
    run: Run,
    /// Nobody has said anything that counts since then.
    silent: Option<Wall>,
    turn: bool,
    /// Deckhand gave it a prompt then, and no turn began since.
    prompted: Option<Wall>,
    /// The oldest first. With `dialog`: one of the harness itself, by its own name.
    asks: Vec<Ask>,
    quota: Option<Parked>,
    model: Option<Line>,
    result: bool,
    warnings: Vec<Line>,
    /// What its last turn failed with.
    failed: Option<Line>,
    stopped: Option<Caller>,
    asked_for: Vec<SubagentAskedFact>,
}
#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Run {
    #[default]
    NotYet,
    Now,
    Over(Option<Exit>),
}
#[derive(Debug, Clone, PartialEq)]
struct Ask {
    ask: AskId,
    dialog: Option<Line>,
}

impl Activity {
    /// `answers`: it is started to give a result. A tab isn't, a subagent and a job are.
    pub fn new(agent: AgentId, role: AgentRole, harness: HarnessId, parent: Option<AgentId>, reporter: Reporter, answers: bool) -> Self {
        let who = Who { agent, role, harness, parent, reporter, answers };
        Self { who, facts: Facts::default(), recent: VecDeque::new(), before: Facts::default() }
    }

    pub fn agent(&self) -> AgentId {
        self.who.agent
    }
    pub fn harness(&self) -> &HarnessId {
        &self.who.harness
    }
    pub fn parent(&self) -> Option<AgentId> {
        self.who.parent
    }
    /// What it started, the oldest first: all that runs, and the last that ended.
    pub fn tasks(&self) -> impl Iterator<Item = &TaskRow> {
        self.facts.tasks.iter().map(|task| &task.row)
    }

    /// Whether to say now that nothing happens in a task, and since when: once, until something does. `computed`: when its
    /// own processes last used computing time. Where nobody knows that, nothing is claimed, so don't ask.
    ///
    /// **An open command is work, not a stall.** It takes both, no output and no computing time for `quiet_ms`, and the
    /// task's own limit has to be over if it has one. A timer and a server are never asked about.
    pub fn stalled(&mut self, task: TaskId, computed: Wall, now: Wall, quiet_ms: u32) -> Option<Wall> {
        let task = self.facts.tasks.iter_mut().find(|there| there.row.task == task && there.row.ended.is_none())?;
        let since = task.seen.active.max(computed);
        let quiet = now.ms().saturating_sub(since.ms()) >= quiet_ms.into() && task.until.is_none_or(|until| now >= until);
        let stalled = quiet && task.row.kind.holds() && !task.elsewhere && task.seen.told.is_none_or(|told| told < since);
        stalled.then(|| *task.seen.told.insert(since))
    }

    /// What it is doing. If several fit, the first of the order at [`ActivityState`].
    pub fn state(&self, now: Wall) -> ActivityState {
        let facts = &self.facts;
        match facts.run {
            Run::NotYet => return ActivityState::NotStarted(NotStarted {}),
            Run::Over(exit) => return ActivityState::Exited(Exited { outcome: self.outcome(exit) }),
            Run::Now => {}
        }
        let begins = facts.prompted.map(|since| (since, (0..TURN_WAIT_MS).contains(&now.ms().saturating_sub(since.ms()))));
        let overdue = begins.filter(|(_, soon)| !soon && self.who.reporter == Reporter::Hooks).map(|(since, _)| since);
        if let Some(since) = facts.silent.or(overdue) {
            return ActivityState::Unknown(Unknown { since });
        }
        if let Some(Ask { ask, .. }) = facts.asks.first() {
            return ActivityState::NeedsUser(NeedsUser { ask: *ask, waits_for: None });
        }
        if let Some(parked) = &facts.quota {
            return ActivityState::Parked(parked.clone());
        }
        if facts.turn || begins.is_some_and(|(_, soon)| soon) {
            return ActivityState::Working(Working {});
        }
        NonEmpty::new(self.held().collect()).map_or(ActivityState::Idle(Idle {}), |what| ActivityState::WaitingOnBackground(WaitingOnBackground { what }))
    }
    /// When to look again if nothing is reported until then: only time changes what it does then.
    pub fn changes_at(&self) -> Option<Wall> {
        (self.facts.run == Run::Now).then_some(self.facts.prompted).flatten().map(|since| Wall::at(since.ms() + TURN_WAIT_MS))
    }
    /// The work it will be woken by.
    pub fn held(&self) -> impl Iterator<Item = TaskId> {
        self.tasks().filter(|row| row.kind.holds() && row.ended.is_none()).map(|row| row.task)
    }

    /// **One with a result is done,** with warnings for what went wrong besides. Only one without can have failed.
    fn outcome(&self, exit: Option<Exit>) -> Outcome {
        let facts = &self.facts;
        let failed = |code| Outcome::Failed(Failed { code, message: facts.failed.clone() });
        let done = || Outcome::Done(Succeeded { warnings: self.warnings(exit) });
        match (exit, &facts.stopped) {
            _ if facts.result => done(),
            (_, Some(by)) => Outcome::Stopped(Stopped { by: by.clone() }),
            (None, None) => Outcome::Lost(Lost {}),
            (Some(_), None) if facts.quota.is_some() => failed(ErrorCode::QuotaExhausted),
            (Some(exit), None) if !exit.is_good() => failed(ErrorCode::ProgramFailed),
            (Some(_), None) if self.who.answers => failed(ErrorCode::NoResult),
            (Some(_), None) => done(),
        }
    }
    fn warnings(&self, exit: Option<Exit>) -> Vec<Line> {
        let lost = self
            .tasks()
            .filter(|row| row.kind.holds() && matches!(row.outcome, Some(Outcome::Lost(_))))
            .map(|row| Line::cleaned(&format!("“{}” was still running and ended with it.", row.title.as_str())));
        let badly = exit.filter(|exit| !exit.is_good() && self.facts.stopped.is_none()).map(|exit| Line::cleaned(&format!("Its program {exit} after that.")));
        self.facts.warnings.iter().cloned().chain(lost).chain(badly).collect()
    }

    /// Takes in what is reported, and says which tasks ended by it: also one of which it only now became known how. Nothing
    /// that anybody reports, in whatever order, makes it panic, and what contradicts itself changes nothing.
    pub fn report(&mut self, now: Now, report: Report, ids: &mut impl NewIds) -> Result<Vec<TaskId>, Odd> {
        let began = if let Report::Saw { began, .. } = &report { *began } else { None };
        let clock = began.unwrap_or(now.clock);
        let ago = (now.clock.get().saturating_sub(clock.get()) / 1_000_000) as i64;
        let said = Said { clock, at: Wall::at(now.wall.ms().saturating_sub(ago)), report };
        let done = self.takes(said, began.is_some(), ids);
        debug_assert_eq!(self.check(), Ok(()));
        done
    }

    fn takes(&mut self, said: Said, hook: bool, ids: &mut impl NewIds) -> Result<Vec<TaskId>, Odd> {
        // Over a link everything comes in its order.
        if self.who.reporter == Reporter::Link || said.report.is_passing() {
            return self.facts.take(&self.who, &said, None, ids);
        }
        if hook && self.recent.iter().any(|there| there.report == said.report) {
            return Ok(vec![]);
        }
        let place = self.recent.partition_point(|there| there.clock <= said.clock);
        if place == 0 && self.recent.len() >= OVERTAKEN_MAX {
            return Err(Odd::Older);
        }
        self.recent.insert(place, said);
        let done = if place + 1 == self.recent.len() { self.facts.take(&self.who, &self.recent[place], None, ids) } else { self.read_again(place, ids) };
        if self.recent.len() > OVERTAKEN_MAX
            && let Some(oldest) = self.recent.pop_front()
        {
            _ = self.before.take(&self.who, &oldest, Some(&self.facts), ids);
        }
        done
    }
    /// Reads all recent reports again, because the one at `place` is new. Every task and question keeps its id.
    fn read_again(&mut self, place: usize, ids: &mut impl NewIds) -> Result<Vec<TaskId>, Odd> {
        let was = std::mem::replace(&mut self.facts, self.before.clone());
        let mut done = Ok(vec![]);
        for (i, said) in self.recent.iter().enumerate() {
            let took = self.facts.take(&self.who, said, Some(&was), ids);
            done = if i == place { took } else { done };
        }
        let told = |row: &TaskRow| was.tasks.iter().any(|there| there.row.task == row.task && there.row.ended.is_some() && there.row.outcome == row.outcome);
        done.map(|_| self.tasks().filter(|row| row.ended.is_some() && !told(row)).map(|row| row.task).collect())
    }

    /// What holds after every report.
    pub fn check(&self) -> Result<(), &'static str> {
        let twice = |n: usize, same: &dyn Fn(usize, usize) -> bool| (0..n).any(|i| (0..i).any(|j| same(i, j)));
        let Facts { tasks, asks, run, .. } = &self.facts;
        let running = |i: usize| tasks[i].row.ended.is_none();
        let rules = [
            (matches!(run, Run::Over(_)) && (0..tasks.len()).any(running), "its program has ended, and a task still runs"),
            (twice(tasks.len(), &|i, j| tasks[i].row.task == tasks[j].row.task), "two tasks have the same id"),
            (twice(tasks.len(), &|i, j| running(i) && running(j) && tasks[i].name == tasks[j].name), "one task runs twice"),
            (twice(asks.len(), &|i, j| asks[i].ask == asks[j].ask), "the same question is asked twice"),
            (tasks.iter().any(|task| task.row.outcome.is_some() && task.row.ended.is_none()), "a task has an outcome and runs"),
            (!self.recent.iter().is_sorted_by_key(|said| said.clock), "a report isn't at its place"),
        ];
        rules.iter().find(|(broken, _)| *broken).map_or(Ok(()), |(_, rule)| Err(*rule))
    }
}

impl Report {
    /// Whether it says nothing that later reports build on. Then it needs no place among them.
    fn is_passing(&self) -> bool {
        let Self::Saw { fact, .. } = self else { return false };
        match fact {
            Fact::Now(_) | Fact::Model(_) | Fact::TurnBegan(_) | Fact::TurnEnded(_) | Fact::SubagentAsked(_) | Fact::TaskBegan(_) => false,
            Fact::TaskEnded(_) | Fact::Tasks(_) | Fact::DialogOpened(_) | Fact::DialogClosed(_) | Fact::QuotaExhausted(_) => false,
            Fact::TaskOutput(_) | Fact::Conversation(_) | Fact::Todos(_) | Fact::Todo(_) | Fact::Context(_) => true,
            Fact::Compacted(_) | Fact::Usage(_) | Fact::CommentsTaken(_) => true,
        }
    }
}

/// Everything here is one report after the other, in the order in which they began.
impl Facts {
    /// `was`: what was known when the same reports were read before, so that ids stay what they were.
    fn take(&mut self, who: &Who, said: &Said, was: Option<&Self>, ids: &mut impl NewIds) -> Result<Vec<TaskId>, Odd> {
        self.forget();
        match (&said.report, self.run) {
            (Report::Started, Run::NotYet) => {
                (self.run, self.silent) = (Run::Now, Some(said.at));
                return Ok(vec![]);
            }
            (Report::Started, Run::Now) => return Err(Odd::Started),
            (Report::Warned(_), Run::NotYet) | (_, Run::Now) => {}
            (_, Run::NotYet) => return Err(Odd::NotStarted),
            (Report::Saw { fact: Fact::TurnEnded(turn), .. }, Run::Over(_)) if turn.result.is_some() => {
                self.result = true;
                return Ok(vec![]);
            }
            (Report::Saw { fact: Fact::TaskEnded(_), .. } | Report::ChildEnded { .. }, Run::Over(_)) => {}
            (_, Run::Over(_)) => return Err(Odd::Over),
        }
        match &said.report {
            Report::Started => unreachable!("answered above"),
            Report::Saw { fact, .. } => return self.saw(who, said, fact, was, ids),
            Report::LinkLost => _ = self.silent.get_or_insert(said.at),
            Report::Prompted => self.prompted = if self.turn { None } else { Some(said.at) },
            Report::Asked(ask) => return self.asks(Ask { ask: *ask, dialog: None }),
            Report::AskEnded(ask) => {
                let there = self.asks.iter().position(|there| there.ask == *ask && there.dialog.is_none());
                self.asks.remove(there.ok_or(Odd::Unknown)?);
            }
            Report::ChildStarted { agent, title } => match self.find(&Name::Agent(*agent)) {
                Some(there) => there.row.title = title.clone(),
                None => _ = self.begin(said, Name::Agent(*agent), TaskKind::Subagent, title.clone(), was, ids)?,
            },
            Report::ChildGoesOn { agent, title } => {
                let name = Name::Agent(*agent);
                if self.find(&name).is_some_and(|there| there.row.ended.is_none()) {
                    return Err(Odd::Started);
                }
                self.begin(said, name, TaskKind::Subagent, title.clone(), was, ids)?;
            }
            Report::ChildEnded { agent, outcome } => {
                let name = Name::Agent(*agent);
                if self.find(&name).is_none() {
                    self.begin(said, name.clone(), TaskKind::Subagent, Line::cleaned(&agent.to_string()), was, ids)?;
                }
                return self.end(said.at, &name, None, outcome.clone(), None);
            }
            Report::Warned(warning) => {
                if self.warnings.len() < WAITING_MAX && !self.warnings.contains(warning) {
                    self.warnings.push(warning.clone());
                }
            }
            // (whoever was first ended it)
            Report::Stopping { by } => _ = self.stopped.get_or_insert_with(|| by.clone()),
            Report::Ended { exit } => {
                self.run = Run::Over(*exit);
                return Ok(self.end_all(said.at, Some(&Outcome::Lost(Lost {})), |_| true));
            }
        }
        Ok(vec![])
    }

    fn saw(&mut self, who: &Who, said: &Said, fact: &Fact, was: Option<&Self>, ids: &mut impl NewIds) -> Result<Vec<TaskId>, Odd> {
        // A hook that comes at all says that the hooks work. A link is good again once it said how everything is.
        if who.reporter == Reporter::Hooks || matches!(fact, Fact::Now(_)) {
            self.silent = None;
        }
        match fact {
            Fact::Now(now) => {
                self.turn(now.turn);
                now.dialogs.iter().take(WAITING_MAX).for_each(|dialog| _ = self.dialog(dialog, was, ids));
                return Ok(self.list(said, &now.running, was, ids));
            }
            Fact::TurnBegan(_) => {
                self.turn(true);
                (self.quota, self.failed) = (None, None);
            }
            Fact::TurnEnded(turn) => {
                self.turn(false);
                self.result |= turn.result.is_some();
                self.failed = turn.message.clone().filter(|_| turn.how == TurnEnd::Failed);
            }
            Fact::SubagentAsked(asked) => {
                let unnamed = |task: &&mut Task| task.row.kind == TaskKind::Subagent && task.row.ended.is_none() && task.agent_type.as_ref() == Some(&asked.agent_type);
                // (one is named only once: then its type has done its work)
                if let Some(task) = self.tasks.iter_mut().rev().find(unnamed) {
                    (task.row.title, task.agent_type) = (asked.title.clone(), None);
                } else if self.asked_for.len() < WAITING_MAX {
                    self.asked_for.push(asked.clone());
                }
            }
            Fact::TaskBegan(task) => self.began(said, task, was, ids)?,
            Fact::TaskOutput(output) => {
                let task = self.find(&Name::Own(output.task.clone())).ok_or(Odd::Unknown)?;
                if task.row.ended.is_some() {
                    return Err(Odd::Ended);
                }
                task.seen.active = task.seen.active.max(said.at);
            }
            Fact::TaskEnded(end) => {
                let (outcome, output) = who.outcome_of(end);
                return self.end(said.at, &Name::Own(end.task.clone()), end.exit, outcome, output);
            }
            Fact::Tasks(list) => return Ok(self.list(said, &list.running, was, ids)),
            Fact::DialogOpened(dialog) => self.dialog(dialog, was, ids)?,
            Fact::DialogClosed(closed) => {
                let there = self.asks.iter().position(|ask| ask.dialog.as_ref() == Some(&closed.dialog));
                self.asks.remove(there.ok_or(Odd::Unknown)?);
            }
            Fact::QuotaExhausted(quota) => {
                self.quota = Some(Parked { why: Quota { harness: who.harness.clone(), account: quota.account.clone() }, until: quota.resets });
            }
            Fact::Model(now) => {
                // It goes on with another one: what the user chose for this.
                if self.model.replace(now.model.clone()).is_some_and(|before| before != now.model) {
                    self.quota = None;
                }
            }
            // These don't change what it does.
            Fact::Conversation(_) | Fact::Todos(_) | Fact::Todo(_) | Fact::Context(_) | Fact::Compacted(_) | Fact::Usage(_) | Fact::CommentsTaken(_) => {}
        }
        Ok(vec![])
    }

    /// A turn began or ended. Either way it doesn't stand at a question of its harness any more.
    fn turn(&mut self, turn: bool) {
        (self.turn, self.prompted) = (turn, None);
        self.asks.retain(|ask| ask.dialog.is_none());
    }

    fn dialog(&mut self, dialog: &DialogOpenedFact, was: Option<&Self>, ids: &mut impl NewIds) -> Result<(), Odd> {
        let there = |facts: &Self| facts.asks.iter().find(|ask| ask.dialog.as_ref() == Some(&dialog.dialog)).map(|ask| ask.ask);
        // (told again, it is still the same question)
        if there(self).is_some() {
            return Ok(());
        }
        let ask = was.and_then(there).unwrap_or_else(|| ids.ask(&dialog.dialog));
        self.asks(Ask { ask, dialog: Some(dialog.dialog.clone()) }).map(|_| ())
    }

    fn asks(&mut self, ask: Ask) -> Result<Vec<TaskId>, Odd> {
        if self.asks.iter().any(|there| there.ask == ask.ask) {
            return Ok(vec![]);
        }
        if self.asks.len() >= WAITING_MAX {
            return Err(Odd::TooMany);
        }
        self.asks.push(ask);
        Ok(vec![])
    }

    /// Everything of the harness's own that runs. What isn't there has ended, and nobody said how.
    fn list(&mut self, said: &Said, running: &[TaskBeganFact], was: Option<&Self>, ids: &mut impl NewIds) -> Vec<TaskId> {
        let gone = |task: &Task| matches!(&task.name, Name::Own(name) if !running.iter().any(|there| there.task == *name));
        let ended = self.end_all(said.at, None, gone);
        // (too many are no reason to keep back what ended)
        running.iter().for_each(|task| _ = self.began(said, task, was, ids));
        ended
    }

    fn began(&mut self, said: &Said, task: &TaskBeganFact, was: Option<&Self>, ids: &mut impl NewIds) -> Result<(), Odd> {
        let name = Name::Own(task.task.clone());
        if let Some(there) = self.find(&name).filter(|there| there.row.ended.is_none()) {
            // It was known by this report first. Now one is there that began earlier, and it is the same task.
            if let Some(known) = was.and_then(|was| was.known(&name, said.clock)) {
                (there.row.task, there.seen) = (known.row.task, known.seen);
            }
            return Ok(());
        }
        let asked = self.asked_for.iter().position(|asked| task.kind == TaskKind::Subagent && task.agent_type.as_ref() == Some(&asked.agent_type));
        let title = asked.map_or(&task.title, |asked| &self.asked_for[asked].title).clone();
        let there = self.begin(said, name, task.kind, title, was, ids)?;
        there.agent_type = task.agent_type.clone().filter(|_| asked.is_none());
        there.elsewhere = task.elsewhere == Some(true);
        there.until = task.timeout_ms.map(|ms| Wall::at(said.at.ms().saturating_add_unsigned(ms.get())));
        asked.map(|asked| self.asked_for.remove(asked));
        Ok(())
    }

    fn begin(&mut self, said: &Said, name: Name, kind: TaskKind, title: Line, was: Option<&Self>, ids: &mut impl NewIds) -> Result<&mut Task, Odd> {
        if self.tasks.iter().filter(|task| task.row.ended.is_none()).count() >= RUNNING_MAX {
            return Err(Odd::TooMany);
        }
        let known = was.and_then(|was| was.known(&name, said.clock)).map(|known| (known.row.task, known.seen));
        let (task, seen) = known.unwrap_or_else(|| {
            let new = match &name {
                Name::Own(name) => ids.task(name),
                Name::Agent(agent) => ids.task(&Line::cleaned(&agent.to_string())),
            };
            (new, Seen { active: said.at, told: None })
        });
        let row = TaskRow { task, kind, title, started: said.at, ended: None, exit: None, outcome: None, last_output: None };
        Ok(self.tasks.push_mut(Task { name, began: said.clock, row, agent_type: None, until: None, elsewhere: false, seen }))
    }

    /// The last one of this name. A harness can use a name again.
    fn find(&mut self, name: &Name) -> Option<&mut Task> {
        self.tasks.iter_mut().rev().find(|task| task.name == *name)
    }
    fn known(&self, name: &Name, began: Serial) -> Option<&Task> {
        self.tasks.iter().find(|task| task.began == began && task.name == *name)
    }

    fn end(&mut self, at: Wall, name: &Name, exit: Option<Exit>, outcome: Outcome, output: Option<Text>) -> Result<Vec<TaskId>, Odd> {
        let row = &mut self.find(name).ok_or(Odd::Unknown)?.row;
        // What was only lost, or only missing from a list, can still say how it ended.
        if row.ended.is_some() && !matches!(row.outcome, None | Some(Outcome::Lost(_))) || row.ended.is_some() && matches!(outcome, Outcome::Lost(_)) {
            return Err(Odd::Ended);
        }
        row.ended.get_or_insert(at);
        (row.exit, row.outcome, row.last_output) = (exit, Some(outcome), output);
        Ok(vec![row.task])
    }

    fn end_all(&mut self, at: Wall, outcome: Option<&Outcome>, which: impl Fn(&Task) -> bool) -> Vec<TaskId> {
        let these = self.tasks.iter_mut().filter(|task| task.row.ended.is_none() && which(task));
        these
            .map(|task| {
                (task.row.ended, task.row.outcome) = (Some(at), outcome.cloned());
                task.row.task
            })
            .collect()
    }

    /// Lets go of what ended long ago. Not of what ended just now: whoever reported it wants to read it.
    fn forget(&mut self) {
        let mut over = self.tasks.iter().filter(|task| task.row.ended.is_some()).count().saturating_sub(ENDED_MAX);
        self.tasks.retain(|task| {
            let goes = task.row.ended.is_some() && over > 0;
            over -= usize::from(goes);
            !goes
        });
    }
}

impl Who {
    /// The same rule as for the agent itself: with a result it is done.
    fn outcome_of(&self, end: &TaskEndedFact) -> (Outcome, Option<Text>) {
        let failed = end.failed == Some(true);
        let badly = end.exit.filter(|exit| !exit.is_good());
        let mut warnings = end.warnings.clone().unwrap_or_default();
        let output = end.result.clone().or_else(|| end.message.as_ref().map(|message| Text::new(message.as_str()).expect("a line is a short text")));
        let outcome = if end.result.is_some() {
            warnings.extend(end.message.clone().filter(|_| failed));
            warnings.extend(badly.map(|exit| Line::cleaned(&format!("Its program {exit} after that."))));
            Outcome::Done(Succeeded { warnings })
        } else if end.stopped == Some(true) {
            // (its agent did: what others stop is said by the core)
            Outcome::Stopped(Stopped { by: Caller::Agent { agent: self.agent, role: self.role } })
        } else if failed || badly.is_some() {
            Outcome::Failed(Failed { code: ErrorCode::ProgramFailed, message: end.message.clone() })
        } else {
            Outcome::Done(Succeeded { warnings })
        };
        (outcome, output)
    }
}
