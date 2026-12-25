//! What an agent is doing, as everybody is told it (`docs/plans/rust-core-rewrite.md` §3.14 A).
//!
//! [`Activity`] takes what is reported of an agent ([`Report`]) and answers what it is doing: [`Activity::state`]. That is
//! worked out from the facts each time. Nobody can store or set one, no integration sends one, and no reader works one out.
//!
//! | Who reports | What | How |
//! |---|---|---|
//! | an integration | turns, tasks, dialogs, the end of a quota | [`Report::Saw`] |
//! | the core | that the program runs or ended, a lost link, a prompt it gave, its own questions, the agents this one started | the others |
//!
//! **Over hooks, whatever an adapter reports can come late or twice.** Once all of it is there, everybody knows the same as if
//! each had come at once, but for this (`tests/order.rs` holds that there is nothing else):
//!
//! | What comes late | What is told |
//! |---|---|
//! | one of two different ends of one task | the one that came first |
//! | what is said of a task whose name is used again at once, or that lists contradict each other about | two that ran can look like one, or one like two |
//! | the title a subagent was asked for with, after its end, or beside another of its type | its type, or the title of the other |
//! | one of two changes of the model, beside a spent quota | that it is parked, or not, until its next turn |
//! | the start of a task, after a list that has it and its end | that it began when the list was made |
//! | the first of two that say a task ended: a list without it, another one, or its end | when it ended by the other |
//! | the start of a task, after its output | that it has been quiet for a moment longer |

mod kept;
mod tasks;

pub use kept::Kept;
pub use tasks::{ENDED_MAX, RUNNING_MAX};
use tasks::{End, Name, Tasks};

use crate::{
    agent::{Fact, TaskEndedFact, TaskRow, TurnEnd, WaitsFor},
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
    /// `after`: how its last turn ended, if somebody said so. With a question or an error the user has to look, though nothing
    /// waits for them.
    pub struct Idle { ; after: TurnEnd }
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
/// The longest that a hook lives: whoever writes it into a harness's settings lets the harness end it by then. So for this
/// long one can still speak of what is over.
pub const HOOK_MAX_MS: u64 = 20_000;
const HOOK_MAX: u64 = HOOK_MAX_MS * 1_000_000;
/// Questions, warnings, subagents that were asked for, ends that came before what they end.
const WAITING_MAX: usize = 32;

/// By both clocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Now {
    pub wall: Wall,
    /// The clock of this machine that hooks take `began` from (`agent.report`): nanoseconds, never set back, and it
    /// stands still while the machine sleeps.
    pub clock: Serial,
}

/// What is reported of an agent.
#[derive(Debug, Clone, PartialEq)]
pub enum Report {
    /// Its program was started.
    Started,
    /// It was to be started, and it is certain that it never ran.
    NeverRan(Failed),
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
    Asked(NeedsUser),
    AskEnded(AskId),
    /// An agent that wakes this one when it ends runs from now on: it was started, or one that had ended goes on
    /// (`agent.resume`). To be said when it gets its id, before its program is started. So its end always comes after.
    ChildRuns {
        agent: AgentId,
        title: Line,
    },
    ChildEnded {
        agent: AgentId,
        outcome: Outcome,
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
    /// It runs already, or that child does.
    Started,
    /// Its program has ended. Only a result still counts, how a task ended, and what a hook saw before that.
    Over,
    /// No such task or question is known. If a hook said it, its beginning may still come, and then it has ended.
    Unknown,
    /// That one ended before. The first end that is told counts.
    Ended,
    /// There can't be so many.
    TooMany,
}

/// Where the ids of new tasks and questions come from. It never gives one twice. (After a restart, whoever remembers the
/// harness's own names can give what still runs the id of before, once.)
pub trait NewIds {
    fn task(&mut self, name: &Line) -> TaskId;
    fn ask(&mut self, dialog: &Line) -> AskId;
}

/// How an agent reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reporter {
    /// Over a link that is there as long as the agent.
    Link,
    /// Through hooks: short programs, and no link that could be lost. **Nothing is known of such an agent until its first
    /// hook came, and again when Deckhand gave it a prompt and no hook says in time that a turn began.**
    Hooks,
}

/// One agent: what it started, and what is known of it.
///
/// **Of each thing the newest word counts:** of its turn, a dialog, its quota, its model, the list of what runs. What a
/// hook says is as old as the hook, which may have been overtaken. Everything else is newer than all before it.
///
/// **A task has a beginning and an end,** and a hook can bring either first. An end that was told stays: only a beginning
/// after it is another task of that name. So nothing that comes late has to be told differently.
#[derive(Debug, Clone, PartialEq)]
pub struct Activity {
    who: Who,
    run: Run,
    /// The newest moment that anything was said of.
    clock: u64,
    /// Nobody has said anything that counts since then.
    silent: Option<Wall>,
    turn: Newest<bool>,
    /// Deckhand gave it a prompt then. It counts until a turn began or ended after it.
    prompted: Option<At>,
    /// How its last turn ended, if somebody said so and none began since, and what was said of that.
    last: Option<(TurnEnd, Option<Line>)>,
    asks: Vec<Ask>,
    quota: Newest<Option<Parked>>,
    model: Newest<Option<Line>>,
    /// The last moment that speaks for room: a turn began, or it went on with another model.
    room: u64,
    result: bool,
    warnings: Vec<Line>,
    stopped: Option<Caller>,
    never_ran: Option<Failed>,
    tasks: Tasks,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct Who {
    agent: AgentId,
    role: AgentRole,
    harness: HarnessId,
    parent: Option<AgentId>,
    reporter: Reporter,
    /// It was started to give a result, and without one it failed.
    answers: bool,
}

/// What was said last of something, and what moment that is of.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
struct Newest<T> {
    is: T,
    at: u64,
}
impl<T> Newest<T> {
    /// Whether this is newer than what was known.
    fn hears(&mut self, at: u64, is: T) -> bool {
        let newer = at >= self.at;
        if newer {
            *self = Self { is, at };
        }
        newer
    }
}

/// When something was so.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
struct At {
    /// By this alone is anything older or newer.
    clock: u64,
    wall: Wall,
    hook: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum Run {
    NotYet,
    Now,
    Over(Option<Exit>, At),
}
/// With `dialog`: one of the harness itself, by its own name, and the last word about it. If that isn't `open`, it closed.
#[derive(Debug, Clone, PartialEq)]
struct Ask {
    open: Option<NeedsUser>,
    dialog: Option<Line>,
    said: u64,
}

impl Activity {
    /// `answers`: it is started to give a result. A tab isn't, a subagent and a job are.
    pub fn new(agent: AgentId, role: AgentRole, harness: HarnessId, parent: Option<AgentId>, reporter: Reporter, answers: bool) -> Self {
        Self {
            who: Who { agent, role, harness, parent, reporter, answers },
            run: Run::NotYet,
            clock: 0,
            silent: None,
            turn: Newest::default(),
            prompted: None,
            last: None,
            asks: vec![],
            quota: Newest::default(),
            model: Newest::default(),
            room: 0,
            result: false,
            warnings: vec![],
            stopped: None,
            never_ran: None,
            tasks: Tasks::default(),
        }
    }

    pub fn agent(&self) -> AgentId {
        self.who.agent
    }
    pub fn harness(&self) -> &HarnessId {
        &self.who.harness
    }
    pub fn role(&self) -> AgentRole {
        self.who.role
    }
    pub fn reporter(&self) -> Reporter {
        self.who.reporter
    }
    /// Whether it was started to give a result.
    pub fn answers(&self) -> bool {
        self.who.answers
    }
    pub fn has_result(&self) -> bool {
        self.result
    }
    pub fn parent(&self) -> Option<AgentId> {
        self.who.parent
    }
    /// Whether a turn runs, as far as anybody said. That isn't what it is doing: a question can hide it, and a lost link.
    pub fn in_turn(&self) -> bool {
        self.turn.is
    }
    /// The moment that the last word about its turn is of. What comes late doesn't change it.
    pub fn turn_at(&self) -> u64 {
        self.turn.at
    }
    /// The model that it has.
    pub fn model(&self) -> Option<&Line> {
        self.model.is.as_ref()
    }
    /// What was said with the end of its last turn: of one that failed, why.
    pub fn last_words(&self) -> Option<&Line> {
        self.last.as_ref().and_then(|(_, message)| message.as_ref())
    }
    /// The task as which it has this agent that it started, while that runs for it.
    pub fn child(&self, agent: AgentId) -> Option<TaskId> {
        self.tasks.child(agent)
    }
    /// What it started, as it became known: all that runs, and the last that ended.
    pub fn tasks(&self) -> impl Iterator<Item = &TaskRow> {
        self.tasks.rows()
    }

    /// Whether to say now that nothing happens in a task, and since when: once, until something does. `computed`: when its
    /// own processes last used computing time. Where nobody knows that, nothing is claimed, so don't ask.
    ///
    /// **An open command is work, not a stall.** It takes both, no output and no computing time for `quiet_ms`, and the
    /// task's own limit has to be over if it has one. A timer and a server are never asked about.
    pub fn stalled(&mut self, task: TaskId, computed: Wall, now: Wall, quiet_ms: u32) -> Option<Wall> {
        self.tasks.stalled(task, computed, now, quiet_ms)
    }

    /// What it is doing. If several fit, the first of the order at [`ActivityState`].
    pub fn state(&self, now: Wall) -> ActivityState {
        match self.run {
            Run::NotYet => return ActivityState::NotStarted(NotStarted {}),
            Run::Over(exit, _) => return ActivityState::Exited(Exited { outcome: self.outcome(exit) }),
            Run::Now => {}
        }
        let begins = self.begins().map(|since| (since, (0..TURN_WAIT_MS).contains(&now.ms().saturating_sub(since.ms()))));
        let overdue = begins.filter(|(_, soon)| !soon && self.who.reporter == Reporter::Hooks).map(|(since, _)| since);
        if let Some(since) = self.silent.or(overdue) {
            return ActivityState::Unknown(Unknown { since });
        }
        if let Some((_, open)) = self.asks.iter().filter_map(|ask| Some((ask.said, ask.open.as_ref()?))).min_by_key(|(said, _)| *said) {
            return ActivityState::NeedsUser(open.clone());
        }
        if let Some(parked) = self.parked() {
            return ActivityState::Parked(parked.clone());
        }
        if self.turn.is || begins.is_some_and(|(_, soon)| soon) {
            return ActivityState::Working(Working {});
        }
        NonEmpty::new(self.held().collect())
            .map_or_else(|| ActivityState::Idle(Idle { after: self.last.as_ref().map(|(how, _)| *how) }), |what| ActivityState::WaitingOnBackground(WaitingOnBackground { what }))
    }
    /// When to look again if nothing is reported until then: only time changes what it does then.
    pub fn changes_at(&self) -> Option<Wall> {
        self.begins().filter(|_| self.run == Run::Now).map(|since| Wall::at(since.ms() + TURN_WAIT_MS))
    }
    /// It has a prompt since then, and its turn hasn't begun.
    fn begins(&self) -> Option<Wall> {
        self.prompted.filter(|_| !self.turn.is).map(|at| at.wall)
    }
    /// It had no room left, and nothing has spoken for some since.
    fn parked(&self) -> Option<&Parked> {
        self.quota.is.as_ref().filter(|_| self.quota.at >= self.room)
    }
    /// The work it will be woken by.
    pub fn held(&self) -> impl Iterator<Item = TaskId> {
        self.tasks().filter(|row| row.kind.holds() && row.ended.is_none()).map(|row| row.task)
    }

    /// **One with a result is done,** with warnings for what went wrong besides. Only one without can have failed.
    fn outcome(&self, exit: Option<Exit>) -> Outcome {
        let why = self.last.as_ref().and_then(|(how, message)| message.clone().filter(|_| *how == TurnEnd::Failed));
        let failed = |code| Outcome::Failed(Failed { code, message: why.clone() });
        let done = || Outcome::Done(Succeeded { warnings: self.warnings(exit) });
        match (exit, &self.stopped) {
            _ if self.result => done(),
            (_, Some(by)) => Outcome::Stopped(Stopped { by: by.clone() }),
            (None, None) => self.never_ran.clone().map_or(Outcome::Lost(Lost {}), Outcome::Failed),
            (Some(_), None) if self.parked().is_some() => failed(ErrorCode::QuotaExhausted),
            (Some(exit), None) if !exit.is_good() => failed(ErrorCode::ProgramFailed),
            (Some(_), None) if self.who.answers => failed(ErrorCode::NoResult),
            (Some(_), None) => done(),
        }
    }
    /// What still ran when its program ended, and nobody has said since how that went. What it started as an agent is a program
    /// of its own, and goes on.
    fn lost(&self) -> impl Iterator<Item = Line> {
        let over = if let Run::Over(_, at) = self.run { Some(at.clock) } else { None };
        let lost = over.into_iter().flat_map(|at| self.tasks.lost(at)).filter(|(row, _)| row.kind.holds());
        lost.map(|(row, goes_on)| Line::cleaned(&format!("“{}” was still running{}.", row.title.as_str(), if goes_on { "" } else { " and ended with it" })))
    }
    fn warnings(&self, exit: Option<Exit>) -> Vec<Line> {
        let badly = exit.filter(|exit| !exit.is_good() && self.stopped.is_none()).map(|exit| Line::cleaned(&format!("Its program {exit} after that.")));
        self.warnings.iter().cloned().chain(self.lost()).chain(badly).collect()
    }

    /// Takes in what is reported, and gives back every task that ended by it, as it is to be told: also one of which it
    /// only now became known how. Nothing that anybody reports, in whatever order, makes it panic, and what contradicts
    /// itself changes nothing.
    pub fn report(&mut self, now: Now, report: Report, ids: &mut impl NewIds) -> Result<Vec<TaskRow>, Odd> {
        let began = if let Report::Saw { began, .. } = &report { *began } else { None };
        let clock = began.map_or(now.clock.get().max(self.clock + 1), |began| began.get().min(now.clock.get()));
        self.clock = self.clock.max(clock);
        let ago = (now.clock.get().saturating_sub(clock) / 1_000_000) as i64;
        let at = At { clock, wall: Wall::at(now.wall.ms().saturating_sub(ago)), hook: began.is_some() };
        let mut done = self.take(at, report, ids);
        if let (Run::Over(_, over), Ok(done)) = (self.run, &mut done) {
            done.extend(self.tasks.lose(over));
        }
        self.tasks.forget(self.clock);
        debug_assert_eq!(self.check(), Ok(()));
        done
    }

    /// What holds after every report.
    pub fn check(&self) -> Result<(), &'static str> {
        let open: Vec<_> = self.asks.iter().filter_map(|ask| ask.open.as_ref()).map(|open| open.ask).collect();
        if matches!(self.run, Run::Over(..)) && self.tasks().any(|row| row.ended.is_none()) {
            return Err("its program has ended, and a task still runs");
        }
        if (0..open.len()).any(|i| open[..i].contains(&open[i])) {
            return Err("the same question is asked twice");
        }
        if self.asks.len() > WAITING_MAX {
            return Err("it grew too large");
        }
        self.tasks.check()
    }

    fn take(&mut self, at: At, report: Report, ids: &mut impl NewIds) -> Result<Vec<TaskRow>, Odd> {
        match (&report, self.run) {
            (Report::Started, Run::NotYet) => (self.run, self.silent) = (Run::Now, Some(at.wall)),
            (Report::Started, Run::Now) => return Err(Odd::Started),
            (Report::Warned(_), Run::NotYet) | (_, Run::Now) => {}
            (_, Run::NotYet) => return Err(Odd::NotStarted),
            (_, Run::Over(_, over)) if at.clock < over.clock || report.may_come_after() => {}
            (_, Run::Over(..)) => return Err(Odd::Over),
        }
        match report {
            Report::Started => {}
            Report::Saw { fact, .. } => return self.saw(at, fact, ids),
            Report::LinkLost => _ = self.silent.get_or_insert(at.wall),
            Report::Prompted => self.prompted = Some(at),
            Report::Asked(ask) => {
                if !self.asks.iter().any(|there| there.is(ask.ask)) {
                    self.asks(Ask { open: Some(ask), dialog: None, said: at.clock })?;
                }
            }
            Report::AskEnded(ask) => {
                let there = self.asks.iter().position(|there| there.is(ask) && there.dialog.is_none());
                self.asks.remove(there.ok_or(Odd::Unknown)?);
            }
            Report::ChildRuns { agent, title } => return self.tasks.runs(at, Name::Agent(agent), &title, None, ids),
            Report::ChildEnded { agent, outcome } => return self.tasks.end(End { name: Name::Agent(agent), at, exit: None, outcome, output: None }, ids),
            Report::Warned(warning) => {
                if self.warnings.len() < WAITING_MAX && !self.warnings.contains(&warning) {
                    self.warnings.push(warning);
                }
            }
            // (whoever was first ended it)
            Report::Stopping { by } => _ = self.stopped.get_or_insert(by),
            // (and nothing of it runs any more: `report`)
            Report::Ended { exit } => self.run = Run::Over(exit, at),
            Report::NeverRan(why) => (self.run, self.never_ran) = (Run::Over(None, at), Some(why)),
        }
        Ok(vec![])
    }

    fn saw(&mut self, at: At, fact: Fact, ids: &mut impl NewIds) -> Result<Vec<TaskRow>, Odd> {
        // A hook that comes at all says that the hooks work. A link is good again once it said how everything is.
        if self.who.reporter == Reporter::Hooks || matches!(fact, Fact::Now(_)) {
            self.silent = None;
        }
        match fact {
            Fact::Now(now) => {
                self.turn(at, now.turn);
                now.dialogs.iter().for_each(|dialog| _ = self.dialog(at, &dialog.dialog, Some(dialog.waits_for), ids));
                return Ok(self.tasks.list(at, &now.running, ids));
            }
            Fact::TurnBegan(_) => {
                self.room = self.room.max(at.clock);
                self.turn(at, true);
            }
            Fact::TurnEnded(turn) => {
                self.result |= turn.result.is_some();
                if self.turn(at, false) {
                    self.last = Some((turn.how, turn.message));
                }
            }
            Fact::SubagentAsked(fact) => self.tasks.asked(at, fact),
            Fact::TaskBegan(task) => return self.tasks.runs(at, Name::Own(task.task.clone()), &task.title, Some((&task, false)), ids),
            Fact::TaskOutput(output) => self.tasks.output(at, &Name::Own(output.task))?,
            Fact::TaskEnded(end) => {
                let (outcome, output) = self.who.outcome_of(&end);
                return self.tasks.end(End { name: Name::Own(end.task), at, exit: end.exit, outcome, output }, ids);
            }
            Fact::Tasks(list) => return Ok(self.tasks.list(at, &list.running, ids)),
            Fact::DialogOpened(dialog) => self.dialog(at, &dialog.dialog, Some(dialog.waits_for), ids)?,
            Fact::DialogClosed(closed) => self.dialog(at, &closed.dialog, None, ids)?,
            Fact::QuotaExhausted(quota) => {
                let why = Quota { harness: self.who.harness.clone(), account: quota.account };
                self.quota.hears(at.clock, Some(Parked { why, until: quota.resets }));
            }
            Fact::Model(now) => {
                // It goes on with another one: what the user chose for this.
                if self.model.is.as_ref().is_some_and(|before| *before != now.model) {
                    self.room = self.room.max(self.model.at).max(at.clock);
                }
                self.model.hears(at.clock, Some(now.model));
            }
            // These don't change what it does.
            Fact::Conversation(_) | Fact::Todos(_) | Fact::Todo(_) | Fact::Context(_) | Fact::Compacted(_) | Fact::Usage(_) | Fact::CommentsTaken(_) => {}
        }
        Ok(vec![])
    }

    /// A turn began or ended. Either way it doesn't stand at a question of its harness any more. Whether that is news.
    fn turn(&mut self, at: At, runs: bool) -> bool {
        let ran = self.turn.is;
        let newer = self.turn.hears(at.clock, runs);
        if newer {
            // (somebody who only says that none runs knows nothing of how it ended)
            self.last = self.last.take().filter(|_| !runs && !ran);
            self.prompted = self.prompted.filter(|prompt| prompt.clock > at.clock);
            self.asks.retain(|ask| ask.dialog.is_none() || ask.said > at.clock);
        }
        newer
    }

    /// The last word about a dialog: whether it is open, and then what for. One that is told again is still the same
    /// question.
    fn dialog(&mut self, at: At, name: &Line, opens: Option<Option<WaitsFor>>, ids: &mut impl NewIds) -> Result<(), Odd> {
        let there = self.asks.iter_mut().find(|ask| ask.dialog.as_ref() == Some(name));
        if at.clock < there.as_ref().map_or(self.turn.at, |there| there.said) {
            return Ok(());
        }
        let before = there.as_ref().and_then(|there| there.open.as_ref()).map(|open| open.ask);
        let open = opens.map(|waits_for| NeedsUser { ask: before.unwrap_or_else(|| ids.ask(name)), waits_for });
        let known = open.is_some() || before.is_some();
        let ask = Ask { open, dialog: Some(name.clone()), said: at.clock };
        match there {
            Some(there) => *there = ask,
            None => self.asks(ask)?,
        }
        if known { Ok(()) } else { Err(Odd::Unknown) }
    }
    fn asks(&mut self, ask: Ask) -> Result<(), Odd> {
        if self.asks.len() >= WAITING_MAX {
            // (one that closed is kept only for a hook that comes late)
            self.asks.remove(self.asks.iter().position(|there| there.open.is_none()).ok_or(Odd::TooMany)?);
        }
        self.asks.push(ask);
        Ok(())
    }
}

impl Who {
    /// The same rule as for the agent itself: with a result it is done.
    fn outcome_of(&self, end: &TaskEndedFact) -> (Outcome, Option<Text>) {
        let failed = end.failed == Some(true);
        let badly = end.exit.filter(|exit| !exit.is_good());
        let mut warnings = end.warnings.clone().unwrap_or_default();
        let output = end.result.clone().or_else(|| end.output.clone()).or_else(|| end.message.as_ref().map(|message| Text::new(message.as_str()).expect("a line is a short text")));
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

impl Ask {
    fn is(&self, ask: AskId) -> bool {
        self.open.as_ref().is_some_and(|open| open.ask == ask)
    }
}
impl Report {
    /// A result, and how something ended, can be on its way when the program ends.
    fn may_come_after(&self) -> bool {
        match self {
            Self::Saw { fact: Fact::TurnEnded(turn), .. } => turn.result.is_some(),
            Self::Saw { fact: Fact::TaskEnded(_), .. } | Self::ChildEnded { .. } => true,
            _ => false,
        }
    }
}
