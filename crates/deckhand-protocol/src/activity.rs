//! What an agent is doing, as everybody is told it (`docs/plans/rust-core-rewrite.md` §3.14 A).
//!
//! [`Activity`] takes what is reported of an agent ([`Report`]) and answers what it is doing: [`Activity::state`]. That is
//! worked out from the facts each time. Nobody can store or set one, no integration sends one, and no reader works one out.
//!
//! | Who reports | What | How |
//! |---|---|---|
//! | an integration | turns, tasks, dialogs, the end of a quota | [`Report::Saw`] |
//! | the core | that the program runs or ended, a lost link, a prompt it gave, its own questions, the agents this one started | the others |

use crate::{
    agent::{DialogOpenedFact, Fact, SubagentAskedFact, TaskBeganFact, TaskEndedFact, TaskKind, TaskRow, TurnEnd},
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
    pub struct NeedsUser { ask: AskId }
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
/// Ends whose beginning may still come, questions, warnings, subagents that were asked for.
const WAITING_MAX: usize = 32;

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
    /// A hook that started later said something else of it.
    Older,
}

/// Where the ids of new tasks and questions come from. It never gives one twice, except for the same thing: whoever
/// remembers the harness's own names over a restart can give the ids of before.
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
#[derive(Debug, Clone, PartialEq)]
pub struct Activity {
    agent: AgentId,
    role: AgentRole,
    harness: HarnessId,
    parent: Option<AgentId>,
    tasks: Vec<Task>,
    facts: Facts,
}

#[derive(Debug, Clone, PartialEq)]
struct Task {
    name: Name,
    row: TaskRow,
    /// A subagent's, by which what was asked for finds it.
    agent_type: Option<Line>,
    /// When the hook began that last said something of it.
    as_of: Option<Serial>,
    active: Wall,
    /// Its own limit, and whether it may be quiet: another program does its work.
    until: Option<Wall>,
    elsewhere: bool,
    /// It was said that nothing happens in it, and nothing has since.
    told: bool,
}
/// The harness's own names and the core's agents can't be taken for each other.
#[derive(Debug, Clone, PartialEq)]
enum Name {
    Own(Line),
    Agent(AgentId),
}

#[derive(Debug, Clone, PartialEq)]
struct Facts {
    reporter: Reporter,
    /// It was started to give a result, and without one it failed.
    answers: bool,
    run: Run,
    /// Nobody has said anything that counts since then.
    silent: Option<Wall>,
    turn: bool,
    turn_as_of: Option<Serial>,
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
    /// Ends of tasks and dialogs that nobody has heard of yet: one hook can overtake another.
    early: Vec<(Line, Serial)>,
    /// The newest list of everything that runs.
    list_as_of: Option<Serial>,
    asked_for: Vec<SubagentAskedFact>,
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum Run {
    NotYet,
    Now,
    Over(Option<Exit>),
}
#[derive(Debug, Clone, PartialEq)]
struct Ask {
    ask: AskId,
    dialog: Option<Line>,
    as_of: Option<Serial>,
}

/// Whether what a hook said is older than what is known. Over a link everything comes in its order.
fn older(this: Option<Serial>, known: Option<Serial>) -> bool {
    matches!((this, known), (Some(this), Some(known)) if this < known)
}

impl Activity {
    /// `answers`: it is started to give a result. A tab isn't, a subagent and a job are.
    pub fn new(agent: AgentId, role: AgentRole, harness: HarnessId, parent: Option<AgentId>, reporter: Reporter, answers: bool) -> Self {
        let facts = Facts {
            reporter,
            answers,
            run: Run::NotYet,
            silent: None,
            turn: false,
            turn_as_of: None,
            prompted: None,
            asks: vec![],
            quota: None,
            model: None,
            result: false,
            warnings: vec![],
            failed: None,
            stopped: None,
            early: vec![],
            list_as_of: None,
            asked_for: vec![],
        };
        Self { agent, role, harness, parent, tasks: vec![], facts }
    }

    pub fn agent(&self) -> AgentId {
        self.agent
    }
    pub fn harness(&self) -> &HarnessId {
        &self.harness
    }
    pub fn parent(&self) -> Option<AgentId> {
        self.parent
    }
    /// What it started, the oldest first: all that runs, and the last that ended.
    pub fn tasks(&self) -> impl Iterator<Item = &TaskRow> {
        self.tasks.iter().map(|task| &task.row)
    }
    /// When a task last showed that something happens in it.
    pub fn last_active(&self, task: TaskId) -> Option<Wall> {
        self.tasks.iter().find(|there| there.row.task == task).map(|task| task.active)
    }

    /// Whether to say now that nothing happens in a task: once, until something does. `computed`: when its own processes
    /// last used computing time. Where nobody knows that, nothing is claimed, so don't ask.
    ///
    /// **An open command is work, not a stall.** It takes both, no output and no computing time for `quiet_ms`, and the
    /// task's own limit has to be over if it has one. A timer and a server are never asked about.
    pub fn stalled(&mut self, task: TaskId, computed: Wall, now: Wall, quiet_ms: u32) -> bool {
        let Some(task) = self.tasks.iter_mut().find(|there| there.row.task == task) else { return false };
        let last = task.active.max(computed);
        if last > task.active {
            (task.active, task.told) = (last, false);
        }
        let quiet = now.ms().saturating_sub(last.ms()) >= quiet_ms.into() && task.until.is_none_or(|until| now >= until);
        let stalled = quiet && task.row.ended.is_none() && task.row.kind.holds() && !task.elsewhere && !task.told;
        task.told |= stalled;
        stalled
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
        let overdue = begins.filter(|(_, soon)| !soon && facts.reporter == Reporter::Hooks).map(|(since, _)| since);
        if let Some(since) = facts.silent.or(overdue) {
            return ActivityState::Unknown(Unknown { since });
        }
        if let Some(Ask { ask, .. }) = facts.asks.first() {
            return ActivityState::NeedsUser(NeedsUser { ask: *ask });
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
            (Some(_), None) if facts.answers => failed(ErrorCode::NoResult),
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

    /// Takes in what is reported, and says which tasks ended by it. Nothing that anybody reports, in whatever order, makes
    /// it panic, and what contradicts itself changes nothing.
    pub fn report(&mut self, at: Wall, report: Report, ids: &mut impl NewIds) -> Result<Vec<TaskId>, Odd> {
        self.forget();
        match (&report, self.facts.run) {
            (Report::Started, Run::NotYet) => {
                self.facts.run = Run::Now;
                self.facts.silent = Some(at);
                return Ok(vec![]);
            }
            (Report::Started, Run::Now) => return Err(Odd::Started),
            (Report::Warned(_), Run::NotYet) | (_, Run::Now) => {}
            (_, Run::NotYet) => return Err(Odd::NotStarted),
            (Report::Saw { fact: Fact::TurnEnded(turn), .. }, Run::Over(_)) if turn.result.is_some() => {
                self.facts.result = true;
                return Ok(vec![]);
            }
            (Report::Saw { fact: Fact::TaskEnded(_), .. } | Report::ChildEnded { .. }, Run::Over(_)) => {}
            (_, Run::Over(_)) => return Err(Odd::Over),
        }
        let done = match report {
            Report::Started => unreachable!("answered above"),
            Report::Saw { fact, began } => self.saw(at, fact, began, ids),
            Report::LinkLost => {
                self.facts.silent.get_or_insert(at);
                Ok(vec![])
            }
            Report::Prompted => {
                if !self.facts.turn {
                    self.facts.prompted = Some(at);
                }
                Ok(vec![])
            }
            Report::Asked(ask) => self.asks(Ask { ask, dialog: None, as_of: None }),
            Report::AskEnded(ask) => {
                let before = self.facts.asks.len();
                self.facts.asks.retain(|there| there.ask != ask || there.dialog.is_some());
                if self.facts.asks.len() < before { Ok(vec![]) } else { Err(Odd::Unknown) }
            }
            Report::ChildStarted { agent, title } => {
                let id = |ids: &mut _| NewIds::task(ids, &Line::cleaned(&agent.to_string()));
                self.begin(at, Name::Agent(agent), TaskKind::Subagent, title, None, |_| id(ids)).map(|_| vec![])
            }
            Report::ChildEnded { agent, outcome } => self.end(at, &Name::Agent(agent), None, None, Some(outcome), None),
            Report::Warned(warning) => {
                if self.facts.warnings.len() < WAITING_MAX && !self.facts.warnings.contains(&warning) {
                    self.facts.warnings.push(warning);
                }
                Ok(vec![])
            }
            // (whoever was first ended it)
            Report::Stopping { by } => {
                self.facts.stopped.get_or_insert(by);
                Ok(vec![])
            }
            Report::Ended { exit } => {
                self.facts.run = Run::Over(exit);
                Ok(self.end_all(at, Some(&Outcome::Lost(Lost {})), |_| true))
            }
        };
        debug_assert_eq!(self.check(), Ok(()));
        done
    }

    fn saw(&mut self, at: Wall, fact: Fact, began: Option<Serial>, ids: &mut impl NewIds) -> Result<Vec<TaskId>, Odd> {
        // A hook that comes at all says that the hooks work. A link is good again once it said how everything is.
        if self.facts.reporter == Reporter::Hooks || matches!(fact, Fact::Now(_)) {
            self.facts.silent = None;
        }
        match fact {
            Fact::Now(now) => {
                self.turn(now.turn, began)?;
                self.facts.asks.retain(|ask| ask.dialog.is_none());
                now.dialogs.into_iter().take(WAITING_MAX).for_each(|dialog| _ = self.dialog(dialog, began, ids));
                self.list(at, now.running, began, ids)
            }
            Fact::TurnBegan(_) => {
                self.turn(true, began)?;
                (self.facts.quota, self.facts.failed) = (None, None);
                Ok(vec![])
            }
            Fact::TurnEnded(turn) => {
                self.facts.result |= turn.result.is_some();
                self.turn(false, began)?;
                self.facts.failed = (turn.how == TurnEnd::Failed).then_some(turn.message).flatten();
                Ok(vec![])
            }
            Fact::SubagentAsked(asked) => {
                let unnamed = |task: &&mut Task| task.row.kind == TaskKind::Subagent && task.row.ended.is_none() && task.agent_type.as_ref() == Some(&asked.agent_type);
                // (one is named only once: then its type has done its work)
                if let Some(task) = self.tasks.iter_mut().rev().find(unnamed) {
                    (task.row.title, task.agent_type) = (asked.title, None);
                } else if self.facts.asked_for.len() < WAITING_MAX {
                    self.facts.asked_for.push(asked);
                }
                Ok(vec![])
            }
            Fact::TaskBegan(task) => self.began(at, task, began, ids),
            Fact::TaskOutput(output) => {
                let task = self.find(&Name::Own(output.task)).ok_or(Odd::Unknown)?;
                if task.row.ended.is_some() {
                    return Err(Odd::Ended);
                }
                (task.active, task.told) = (at, false);
                Ok(vec![])
            }
            Fact::TaskEnded(end) => {
                let (name, exit) = (end.task.clone(), end.exit);
                let (outcome, output) = self.outcome_of(end);
                let ended = self.end(at, &Name::Own(name.clone()), began, exit, Some(outcome), output);
                if let (Err(Odd::Unknown), Some(began)) = (&ended, began) {
                    self.early(name, began);
                }
                ended
            }
            Fact::Tasks(list) => self.list(at, list.running, began, ids),
            Fact::DialogOpened(dialog) => self.dialog(dialog, began, ids),
            Fact::DialogClosed(closed) => {
                let there = self.facts.asks.iter().position(|ask| ask.dialog.as_ref() == Some(&closed.dialog));
                match (there, began) {
                    (Some(at), _) if older(began, self.facts.asks[at].as_of) => return Err(Odd::Older),
                    (Some(at), _) => _ = self.facts.asks.remove(at),
                    (None, Some(began)) => {
                        self.early(closed.dialog, began);
                        return Err(Odd::Unknown);
                    }
                    (None, None) => return Err(Odd::Unknown),
                }
                Ok(vec![])
            }
            Fact::QuotaExhausted(quota) => {
                self.facts.quota = Some(Parked { why: Quota { harness: self.harness.clone(), account: quota.account }, until: quota.resets });
                Ok(vec![])
            }
            Fact::Model(now) => {
                // It goes on with another one: what the user chose for this.
                if self.facts.model.replace(now.model.clone()).is_some_and(|before| before != now.model) {
                    self.facts.quota = None;
                }
                Ok(vec![])
            }
            // These don't change what it does.
            Fact::Conversation(_) | Fact::Todos(_) | Fact::Todo(_) | Fact::Context(_) | Fact::Compacted(_) | Fact::Usage(_) | Fact::CommentsTaken(_) => Ok(vec![]),
        }
    }

    /// A turn began or ended. Either way it doesn't stand at an earlier question of its harness any more.
    fn turn(&mut self, turn: bool, began: Option<Serial>) -> Result<(), Odd> {
        if older(began, self.facts.turn_as_of) {
            return Err(Odd::Older);
        }
        (self.facts.turn, self.facts.turn_as_of, self.facts.prompted) = (turn, began, None);
        self.facts.asks.retain(|ask| ask.dialog.is_none() || older(began, ask.as_of));
        Ok(())
    }

    fn dialog(&mut self, dialog: DialogOpenedFact, began: Option<Serial>, ids: &mut impl NewIds) -> Result<Vec<TaskId>, Odd> {
        if older(began, self.facts.turn_as_of) || self.ended_early(&dialog.dialog, began) {
            return Err(Odd::Older);
        }
        // (told again, it is still the same question)
        if self.facts.asks.iter().any(|ask| ask.dialog.as_ref() == Some(&dialog.dialog)) {
            return Ok(vec![]);
        }
        self.asks(Ask { ask: ids.ask(&dialog.dialog), dialog: Some(dialog.dialog), as_of: began })
    }

    fn asks(&mut self, ask: Ask) -> Result<Vec<TaskId>, Odd> {
        if self.facts.asks.iter().any(|there| there.ask == ask.ask) {
            return Ok(vec![]);
        }
        if self.facts.asks.len() >= WAITING_MAX {
            return Err(Odd::TooMany);
        }
        self.facts.asks.push(ask);
        Ok(vec![])
    }

    /// Everything of the harness's own that runs. What isn't there has ended, and nobody said how.
    fn list(&mut self, at: Wall, running: Vec<TaskBeganFact>, began: Option<Serial>, ids: &mut impl NewIds) -> Result<Vec<TaskId>, Odd> {
        if older(began, self.facts.list_as_of) {
            return Err(Odd::Older);
        }
        self.facts.list_as_of = began;
        let gone = |task: &Task| matches!(&task.name, Name::Own(name) if !older(began, task.as_of) && !running.iter().any(|there| there.task == *name));
        let ended = self.end_all(at, None, gone);
        for task in running {
            // (one that is known, or that ended meanwhile, is no contradiction in a list)
            if self.began(at, task, began, ids) == Err(Odd::TooMany) {
                return Err(Odd::TooMany);
            }
        }
        Ok(ended)
    }

    fn began(&mut self, at: Wall, task: TaskBeganFact, began: Option<Serial>, ids: &mut impl NewIds) -> Result<Vec<TaskId>, Odd> {
        let name = Name::Own(task.task.clone());
        if self.find(&name).is_some_and(|there| there.row.ended.is_none()) {
            return Ok(vec![]);
        }
        let over = self.ended_early(&task.task, began) || older(began, self.facts.list_as_of);
        let asked = self.facts.asked_for.iter().position(|asked| task.kind == TaskKind::Subagent && task.agent_type.as_ref() == Some(&asked.agent_type));
        let (title, agent_type) = match asked {
            Some(asked) => (self.facts.asked_for.remove(asked).title, None),
            None => (task.title, task.agent_type),
        };
        let there = self.begin(at, name.clone(), task.kind, title, began, |_| ids.task(&task.task))?;
        if let Some(there) = there {
            there.agent_type = agent_type;
            there.elsewhere = task.elsewhere == Some(true);
            there.until = task.timeout_ms.map(|ms| Wall::at(at.ms().saturating_add_unsigned(ms.get())));
        }
        if over { self.end(at, &name, None, None, None, None) } else { Ok(vec![]) }
    }

    /// `None`: it runs already.
    fn begin(&mut self, at: Wall, name: Name, kind: TaskKind, title: Line, began: Option<Serial>, id: impl FnOnce(&Name) -> TaskId) -> Result<Option<&mut Task>, Odd> {
        match self.find(&name) {
            Some(there) if there.row.ended.is_none() => return Ok(None),
            Some(there) if older(began, there.as_of) => return Err(Odd::Ended),
            _ => {}
        }
        if self.tasks.iter().filter(|task| task.row.ended.is_none()).count() >= RUNNING_MAX {
            return Err(Odd::TooMany);
        }
        let row = TaskRow { task: id(&name), kind, title, started: at, ended: None, exit: None, outcome: None, last_output: None };
        self.tasks.push(Task { name, row, agent_type: None, as_of: began, active: at, until: None, elsewhere: false, told: false });
        Ok(self.tasks.last_mut())
    }

    /// The last one of this name. A harness can use a name again.
    fn find(&mut self, name: &Name) -> Option<&mut Task> {
        self.tasks.iter_mut().rev().find(|task| task.name == *name)
    }

    fn end(&mut self, at: Wall, name: &Name, began: Option<Serial>, exit: Option<Exit>, outcome: Option<Outcome>, output: Option<Text>) -> Result<Vec<TaskId>, Odd> {
        let task = self.find(name).ok_or(Odd::Unknown)?;
        // What was only lost, or only missing from a list, can still say how it ended.
        let known = task.row.ended.is_some() && !matches!(task.row.outcome, None | Some(Outcome::Lost(_)));
        if known || task.row.ended.is_some() && matches!(outcome, None | Some(Outcome::Lost(_))) {
            return Err(Odd::Ended);
        }
        if older(began, task.as_of) {
            return Err(Odd::Older);
        }
        task.row.ended.get_or_insert(at);
        (task.row.exit, task.row.outcome, task.row.last_output, task.as_of) = (exit, outcome, output, began.or(task.as_of));
        Ok(vec![task.row.task])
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

    /// The same rule as for the agent itself: with a result it is done.
    fn outcome_of(&self, end: TaskEndedFact) -> (Outcome, Option<Text>) {
        let failed = end.failed == Some(true);
        let badly = end.exit.filter(|exit| !exit.is_good());
        let mut warnings = end.warnings.unwrap_or_default();
        let output = end.result.clone().or_else(|| end.message.as_ref().map(|message| Text::new(message.as_str()).expect("a line is a short text")));
        let outcome = if end.result.is_some() {
            warnings.extend(failed.then_some(end.message).flatten());
            warnings.extend(badly.map(|exit| Line::cleaned(&format!("Its program {exit} after that."))));
            Outcome::Done(Succeeded { warnings })
        } else if end.stopped == Some(true) {
            // (its agent did: what others stop is said by the core)
            Outcome::Stopped(Stopped { by: Caller::Agent { agent: self.agent, role: self.role } })
        } else if failed || badly.is_some() {
            Outcome::Failed(Failed { code: ErrorCode::ProgramFailed, message: end.message })
        } else {
            Outcome::Done(Succeeded { warnings })
        };
        (outcome, output)
    }

    fn early(&mut self, name: Line, began: Serial) {
        if self.facts.early.len() >= WAITING_MAX {
            self.facts.early.remove(0);
        }
        self.facts.early.push((name, began));
    }
    /// Whether its end came before this, its beginning.
    fn ended_early(&mut self, name: &Line, began: Option<Serial>) -> bool {
        let there = self.facts.early.iter().position(|(ended, _)| ended == name);
        there.is_some_and(|at| older(began, Some(self.facts.early.remove(at).1)))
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

    /// What holds after every report.
    pub fn check(&self) -> Result<(), &'static str> {
        let twice = |n: usize, same: &dyn Fn(usize, usize) -> bool| (0..n).any(|i| (0..i).any(|j| same(i, j)));
        let running = |i: usize| self.tasks[i].row.ended.is_none();
        let rules = [
            (matches!(self.facts.run, Run::Over(_)) && self.tasks.iter().any(|task| task.row.ended.is_none()), "its program has ended, and a task still runs"),
            (twice(self.tasks.len(), &|i, j| self.tasks[i].row.task == self.tasks[j].row.task), "two tasks have the same id"),
            (twice(self.tasks.len(), &|i, j| running(i) && running(j) && self.tasks[i].name == self.tasks[j].name), "one task runs twice"),
            (twice(self.facts.asks.len(), &|i, j| self.facts.asks[i].ask == self.facts.asks[j].ask), "the same question is asked twice"),
            (self.tasks.iter().any(|task| task.row.outcome.is_some() && task.row.ended.is_none()), "a task has an outcome and runs"),
        ];
        rules.iter().find(|(broken, _)| *broken).map_or(Ok(()), |(_, rule)| Err(*rule))
    }
}
