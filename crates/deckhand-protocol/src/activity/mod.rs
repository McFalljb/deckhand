//! What an agent is doing, as everybody is told it (`docs/plans/rust-core-rewrite.md` §3.14 A).
//!
//! [`Activity`] takes what is reported of an agent ([`Report`]) and answers what it is doing: [`Activity::state`]. That is
//! worked out from the facts each time. Nobody can store or set one, no integration sends one, and no reader works one out.
//!
//! | Who reports | What | How |
//! |---|---|---|
//! | an integration | turns, tasks, dialogs, the end of a quota | [`Report::Saw`] |
//! | the core | that the program runs or ended, a lost link, a prompt it gave, its own questions | the others |
//!
//! The agents that it started aren't known here: the core has a record of each, and says which run when it asks what this one does.
//!
//! **Of each thing the newest word counts,** by when its hook began, and so whatever comes late or twice makes no difference to what
//! runs and what the agent does. A turn, a dialog and a quota have one word each. A task has more, and **it runs if**
//!
//! `!(ended >= began && ended + 20 s > listed) && max(began, listed) >= full && (max(began, listed) >= any || subagent && began >= listed)`
//!
//! in words: no end that says how is its last word (for 20 s not even a list that has it counts against that), no list of all that runs
//! was made since without it, and none of the background, either, unless it is a subagent that no list had since it began: that is in
//! front of the turn. (`ended`: the newest such end. `listed`: the newest list that has it. `full`, `any`: the newest list of all, and of
//! any kind.)
//!
//! **An end that was told stays.** Whoever began under that name after that is another task, with a row and an id of its own. What a
//! reader sees of what comes late (`tests/it/order.rs` holds that there is nothing else):
//!
//! | What comes late | What is told |
//! |---|---|
//! | the beginning of a task, after its end or a list without it | nothing: it is never shown. Its harness has the result |
//! | the end of a task, after its name was used again | nothing: it is one row that goes on, and whoever waits for that id waits for the next end |
//! | one of two different ends of one task | the one that came first |
//! | the first of two that say a task ended: a list without it, or its end | when it ended by the one that came first, until its end says how and when |
//! | the beginning of a task that a list had, after its end | that it began when the list was made |
//! | the beginning of a task, after its output | that it has been quiet for a moment longer |
//! | the title a subagent was asked for with, after its end, or beside another of its type | its type, or the title of the other |
//! | one of two changes of the model, beside a spent quota | that it is parked, or not, until its next turn |
//! | the first of two words on a turn, after the second | nothing. So how a turn ended isn't known, if a later hook says only that none runs |
//! | what was seen before another conversation began, or before its program ended, after that | nothing |
//! | that an agent went to another conversation and at once back, if only a hook's name for it says so | the other one, until the next hook |
//!
//! **A complete list ends what it doesn't have** (`Fact::Tasks`). A cut list never proves absence. An end of a turn without a list
//! from a harness with a screen ends only unconfirmed command launches, never a job seen in a later list.
//! One that has only what runs in the background says so (`background`), as
//! Claude's does when a subagent stops: a subagent that no list had goes on in front of the turn.
//!
//! **A stretch of its life is one run of its program, and one conversation in that.** Of which one a report is, is decided once, for all
//! of it: what an older hook says after another one began counts for nothing ([`Odd::Before`]). What comes of a report, [`Came`]
//! says, each thing once: nobody else has to compare moments.

mod kept;
mod tasks;

use serde::{Deserialize, Serialize};
pub use tasks::{ENDED_MAX, RUNNING_MAX};
use tasks::{End, Tasks};

use crate::{
    agent::{ContextUse, ConversationFact, DialogOpenedFact, Fact, ModelFact, NowFact, TaskEndedFact, TaskRow, TurnEnd, TurnEndedFact, WaitsFor},
    caller::{AgentRole, Caller},
    error::ErrorCode,
    id::{AgentId, AskId, ConversationId, HasIds, SeeId, TaskId},
    limits::WARNINGS_MAX,
    macros::{one_of, union, wire},
    number::{Count, Serial},
    text::{HarnessId, HostPath, Line, Text, Wall},
};

/// At least one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    pub struct Failed { code: ErrorCode ; message: Line }
    /// Without `by` it was somebody whom the caller may not see. `why`: if that isn't simply that they wanted it.
    pub struct Stopped { ; by: Caller, why: Line }
    pub struct Lost {}
}

crate::macros::a_struct! {
    [open check]
    /// At most 32 `warnings`.
    Succeeded { warnings: Vec<Line> }
}
impl Succeeded {
    pub fn check(&self) -> Result<(), &'static str> {
        if self.warnings.len() <= WARNINGS_MAX { Ok(()) } else { Err(TOO_MANY_WARNINGS) }
    }
    /// With as many as there may be. The last two stay in any case: they say how it ended.
    fn with(mut warnings: Vec<Line>) -> Self {
        if warnings.len() > WARNINGS_MAX {
            warnings.drain(WARNINGS_MAX - 2..warnings.len() - 2);
        }
        Self { warnings }
    }
}
pub(crate) const TOO_MANY_WARNINGS: &str = "there are more than 32 warnings";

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
/// The harness's own dialogs, warnings, subagents that were asked for.
const WAITING_MAX: usize = 32;

/// By both clocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Now {
    pub wall: Wall,
    /// The clock of this machine that hooks take `began` from (`agent.report`): nanoseconds, never set back, and it
    /// stands still while the machine sleeps.
    pub clock: Serial,
}

/// A terminal's independent evidence for a harness that reports through hooks. Even a prompt on its screen alone
/// is not evidence that its hooks work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Unsaid,
    Working,
    Waiting,
    Idle,
    Behind,
}

/// What is reported of an agent.
#[derive(Debug, Clone, PartialEq)]
pub enum Report {
    /// It ended, and is to go on: its tab is there again, or somebody resumes it. Nothing of its last run counts any more, but for
    /// the conversation that was in it. `anew`: it begins another one, and it is still whose it was.
    GoesOn {
        anew: bool,
    },
    /// Its program was started. If another one still runs, this one takes its place: it has begun a while ago, and what its hooks
    /// have seen since counts. (So see to it that the other one can't say anything more.)
    Started,
    /// It was to be started, and it is certain that it never ran.
    NeverRan(Failed),
    /// Its integration saw something: `agent.report`. **All of it counts, or nothing.** What stands in it later happened later.
    Saw(Seen),
    /// Its terminal changed independently of its hooks.
    Screen(Screen),
    /// The link to its integration is gone. A new one begins with `Fact::Now`.
    LinkLost,
    /// Deckhand gave it a prompt that begins a turn.
    Prompted,
    /// The user is asked something for it: its `ask_user`, or whether one of its commands may be done. That stays until
    /// `AskEnded`, whatever else becomes of it.
    Asked(NeedsUser),
    AskEnded(AskId),
    /// It has to do without something, like a tool that isn't there.
    Warned(Line),
    /// Somebody ends it, and its program will follow.
    Stopping {
        by: Caller,
        why: Option<Line>,
    },
    /// Its program ended. `None`: nobody knows how, as after a restart of the machine.
    Ended {
        exit: Option<Exit>,
    },
}

/// What one hook saw, or what one message over a link says.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    /// When the hook was started, as in `agent.report`.
    pub began: Option<Serial>,
    /// The one that all of it is of. A harness waits for the hook that says that one begins before it goes on in it.
    pub conversation: Option<ConversationFact>,
    pub facts: Vec<Fact>,
}

/// What came of a report, for whoever has to be told: each thing once, however often and in whichever order it is said.
#[derive(Debug, Clone, PartialEq)]
pub enum Came {
    /// Another conversation runs in it since then. What was the one before's is gone, its tasks, too. This comes first. (So whatever
    /// it started before that moment isn't its own any more: `Activity::moment`.)
    Anew { since: u64 },
    /// A task ended, as it is to be told, and with all that it gave: also one of which it only now became known how.
    Task(TaskRow),
    /// One that runs has printed what its agent watches for. `more`: so many other lines did, too.
    Matched { task: TaskRow, lines: Vec<Line>, more: Option<Count> },
    /// A turn began. (It can have ended by now, if its end came first.)
    Began { prompt: Option<Line> },
    /// A turn ended, or gave its result. (Its beginning may still come.)
    Ended { how: Option<TurnEnd>, message: Option<Line>, result: Option<Text> },
}

/// Why what was reported counts for nothing. (A single fact that contradicts what is known changes nothing, and the rest of its report
/// counts.) The core's own reports never contradict it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Odd {
    /// It is of a conversation that is over.
    Before,
    /// Its program never ran.
    NotStarted,
    /// It runs already.
    Started,
    /// Its program has ended.
    Over,
    /// No such question is known.
    Unknown,
}

/// Where the ids of new tasks and questions come from. It never gives one twice. (After a restart, whoever remembers the
/// harness's own names can give what still runs the id of before, once.)
pub trait NewIds {
    fn task(&mut self, name: &Line) -> TaskId;
    fn ask(&mut self, dialog: &Line) -> AskId;
}

/// How an agent reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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
/// What a hook says is as old as the hook, which may have been overtaken. Everything else is newer than all before it.
#[derive(Debug, Clone, PartialEq)]
pub struct Activity {
    kept: Kept,
    /// The newest moment that anything was said of.
    clock: u64,
    /// Nobody has said anything that counts since then.
    silent: Option<Wall>,
    screen: Option<Screen>,
    /// The screen and the turn hook can arrive in either order. Neither alone confirms an end.
    crossing: Option<Crossing>,
    /// A question seen only on the screen ends with that screen, never stored as a hook's dialog.
    terminal: Option<(NeedsUser, Line, Wall)>,
    /// What Deckhand itself asks the user for it, each since then. That ends with the core that asked.
    asks: Vec<(u64, NeedsUser)>,
    /// (Some harnesses say these with each line they draw. So when that was isn't stored.)
    folder_at: u64,
    model_at: u64,
    context: Newest<Option<ContextUse>>,
}

#[derive(Debug, Clone, PartialEq)]
struct Crossing {
    since: Wall,
    /// None if the screen was idle first. Otherwise keep the hook's own time and whether it included a list.
    stop: Option<(At, TurnEndedFact, bool)>,
}

/// **All of it that outlives the core:** who it is, and what nobody would say again. It is stored whenever it is another one than
/// before: with the beginning and the end of a turn, a task or a dialog, and not with what happens in one.
///
/// **Never what it does:** after a restart it is `Unknown` until somebody reports.
///
/// Its fields only grow: an older core can have written it, and a newer one may have to be read by an older.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    who: Who,
    run: Run,
    #[serde(default)]
    stretch: Stretch,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder: Option<HostPath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<Model>,
    #[serde(default)]
    turn: Newest<Turn>,
    /// Deckhand gave it a prompt then. It counts until a turn began or ended after it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    prompted: Option<At>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    dialogs: Vec<Dialog>,
    /// That a turn began, or that it goes on with another model, is the word that it has room.
    #[serde(default)]
    quota: Newest<Option<Parked>>,
    /// When it gave what it was started for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    result: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stopped: Option<Caller>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    why_stopped: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    never_ran: Option<Failed>,
    #[serde(default)]
    tasks: Tasks,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Who {
    agent: AgentId,
    role: AgentRole,
    harness: HarnessId,
    reporter: Reporter,
    /// It was started to give a result, and without one it failed.
    answers: bool,
}

/// Which conversation runs in it, and since when.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
struct Stretch {
    /// Until its program names one, the one of before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    conversation: Option<ConversationId>,
    /// The first moment of which this program has named it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    first: Option<u64>,
    /// That was its beginning. Without it, that can have been earlier.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    said: bool,
}
impl Stretch {
    /// What is reported of that moment. Whether another one began by it, or that it is of one that is over.
    fn hears(&mut self, at: u64, names: Option<&ConversationFact>) -> Result<bool, Odd> {
        let is_before = |first: u64| at < first;
        let Some(names) = names else { return if self.said && self.first.is_some_and(is_before) { Err(Odd::Before) } else { Ok(false) } };
        let is_same = self.conversation.as_ref() == Some(&names.conversation);
        if self.first.is_some_and(is_before) && (self.said || !is_same) {
            return Err(Odd::Before);
        }
        // (the first that a program names is the one it was started with. After that one can begin under the same id, too)
        let is_another = if is_same { names.resumed.is_some() && self.first.is_some_and(|first| at > first) } else { self.conversation.is_some() };
        if is_another || !is_same {
            *self = Self { conversation: Some(names.conversation.clone()), first: Some(at), said: names.resumed.is_some() };
        } else {
            self.first = Some(self.first.map_or(at, |first| first.min(at)));
            self.said |= names.resumed.is_some();
        }
        Ok(is_another)
    }
}

/// What was said last of something, and what moment that is of.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
struct Newest<T> {
    is: T,
    at: u64,
}
impl<T: Default> Newest<T> {
    /// Whether this is newer than what was known.
    fn hears(&mut self, at: u64, is: T) -> bool {
        let newer = at > self.at;
        if newer {
            *self = Self { is, at };
        }
        newer
    }
    fn anew(&mut self, since: u64) {
        if self.at < since {
            *self = Self::default();
        }
    }
}
/// `Over`: how the last one ended, if somebody said so and none began since, and what was said of that.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Turn {
    Runs,
    Over(Option<(TurnEnd, Option<Line>)>),
}
impl Default for Turn {
    fn default() -> Self {
        Self::Over(None)
    }
}
/// Said in one word, so that the thinking of one is never told of another.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Model {
    model: Line,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    thinking: Option<Line>,
}

/// When something was so.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct At {
    /// By this alone is anything older or newer.
    clock: u64,
    wall: Wall,
    hook: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Run {
    NotYet,
    Now,
    Over(Option<Exit>),
}
/// One of the harness itself, by its own name, and the last word about it. If that isn't `open`, it closed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Dialog {
    name: Line,
    said: u64,
    open: Option<NeedsUser>,
    /// While it is open: what it asks, and since when.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    asked: Option<(Line, Wall)>,
}

impl Activity {
    /// `answers`: it is started to give a result. A tab isn't, a subagent and a job are.
    pub fn new(agent: AgentId, role: AgentRole, harness: HarnessId, reporter: Reporter, answers: bool) -> Self {
        Self::of(Who { agent, role, harness, reporter, answers })
    }
    fn of(who: Who) -> Self {
        let kept = Kept {
            who,
            run: Run::NotYet,
            stretch: Stretch::default(),
            folder: None,
            model: None,
            turn: Newest::default(),
            prompted: None,
            dialogs: vec![],
            quota: Newest::default(),
            result: None,
            warnings: vec![],
            stopped: None,
            why_stopped: None,
            never_ran: None,
            tasks: Tasks::default(),
        };
        Self { kept, clock: 0, silent: None, screen: None, crossing: None, terminal: None, asks: vec![], folder_at: 0, model_at: 0, context: Newest::default() }
    }
    /// To be stored beside what else is known of the agent, whenever it is another one than before.
    pub fn kept(&self) -> &Kept {
        &self.kept
    }

    pub fn agent(&self) -> AgentId {
        self.kept.who.agent
    }
    pub fn harness(&self) -> &HarnessId {
        &self.kept.who.harness
    }
    pub fn role(&self) -> AgentRole {
        self.kept.who.role
    }
    pub fn reporter(&self) -> Reporter {
        self.kept.who.reporter
    }
    /// Whether it was started to give a result.
    pub fn answers(&self) -> bool {
        self.kept.who.answers
    }
    pub fn has_result(&self) -> bool {
        self.kept.result.is_some()
    }
    /// Whether a turn runs, as far as anybody said. That isn't what it is doing: a question can hide it, and a lost link.
    pub fn in_turn(&self) -> bool {
        self.kept.turn.is == Turn::Runs
    }
    /// How its last turn ended, if none runs and somebody said so.
    fn last(&self) -> Option<&(TurnEnd, Option<Line>)> {
        if let Turn::Over(last) = &self.kept.turn.is { last.as_ref() } else { None }
    }
    pub fn conversation(&self) -> Option<&ConversationId> {
        self.kept.stretch.conversation.as_ref()
    }
    /// The folder that its conversation is in, as far as this program has said.
    pub fn folder(&self) -> Option<&HostPath> {
        self.kept.folder.as_ref()
    }
    /// The model that it has.
    pub fn model(&self) -> Option<&Line> {
        self.kept.model.as_ref().map(|it| &it.model)
    }
    pub fn thinking(&self) -> Option<&Line> {
        self.kept.model.as_ref()?.thinking.as_ref()
    }
    /// How full its context is.
    pub fn context(&self) -> Option<&ContextUse> {
        self.context.is.as_ref()
    }
    /// What was said with the end of its last turn: of one that failed, why.
    pub fn last_words(&self) -> Option<&Line> {
        self.last().and_then(|(_, message)| message.as_ref())
    }
    /// What its harness runs, as it became known: all that runs, and the last that ended. (What those gave, `Came::Task` has said.)
    pub fn tasks(&self) -> impl Iterator<Item = &TaskRow> {
        self.kept.tasks.rows()
    }
    /// Its own names (at launch and, if confirmed, in lists) beside what everybody is told of each task.
    pub fn named_tasks(&self) -> impl Iterator<Item = (&Line, Option<&Line>, &TaskRow)> {
        self.kept.tasks.named_rows()
    }
    /// The adapter recognised a launch under another name in a list. Its row and task id stay the same.
    pub fn listed_as(&mut self, launch: &Line, alias: &Line) {
        self.kept.tasks.bind(launch, alias);
    }
    /// The one that runs under this name of its harness's.
    pub fn task(&self, name: &Line) -> Option<TaskId> {
        self.kept.tasks.id(name)
    }
    /// The moment of whatever happens to it now: later than all before it.
    pub fn moment(&self, now: Now) -> u64 {
        now.clock.get().max(self.clock + 1)
    }

    /// Whether to say now that nothing happens in a task, and since when: once, until something does. `computed`: when its
    /// own processes last used computing time. Where nobody knows that, nothing is claimed, so don't ask.
    ///
    /// **An open command is work, not a stall.** It takes both, no output and no computing time for `quiet_ms`, and the
    /// task's own limit has to be over if it has one. A timer and a server are never asked about.
    pub fn stalled(&mut self, task: TaskId, computed: Wall, now: Wall, quiet_ms: u32) -> Option<Wall> {
        self.kept.tasks.stalled(task, computed, now, quiet_ms)
    }
    /// Since when nothing was heard of a task of which that can be asked at all.
    pub fn quiet_since(&self, task: TaskId) -> Option<Wall> {
        self.kept.tasks.quiet_since(task)
    }
    /// Until when its tasks alone can be why nothing is heard of it. `None`: nobody knows, for another program does the work.
    pub fn held_up_until(&self) -> Option<Wall> {
        self.kept.tasks.held_up_until()
    }

    /// What it is doing. If several fit, the first of the order at [`ActivityState`]. `children`: the agents that it started, that still
    /// run, and whose end will wake it, each by its line among its tasks.
    pub fn state(&self, now: Wall, children: &[TaskId]) -> ActivityState {
        let is = self.state_behind(now, children);
        let hides = matches!(is, ActivityState::Working(_) | ActivityState::WaitingOnBackground(_) | ActivityState::Idle(_));
        self.kept.quota.is.clone().filter(|_| hides).map_or(is, ActivityState::Parked)
    }
    /// The same but for a quota: what it does behind that.
    pub fn state_behind(&self, now: Wall, children: &[TaskId]) -> ActivityState {
        match self.kept.run {
            Run::NotYet => return ActivityState::NotStarted(NotStarted {}),
            Run::Over(exit) => return ActivityState::Exited(Exited { outcome: self.outcome(exit) }),
            Run::Now => {}
        }
        if let Some((ask, ..)) = &self.terminal {
            return ActivityState::NeedsUser(ask.clone());
        }
        let waiting = self.waiting_since().map(|since| (since, (0..TURN_WAIT_MS).contains(&now.ms().saturating_sub(since.ms()))));
        let overdue = waiting.filter(|(_, soon)| !soon && (self.crossing.is_some() || self.kept.who.reporter == Reporter::Hooks)).map(|(since, _)| since);
        if let Some(since) = self.silent.or(overdue) {
            return ActivityState::Unknown(Unknown { since });
        }
        if let Some((_, first)) = self.questions().min_by_key(|(since, _)| *since) {
            return ActivityState::NeedsUser(first.clone());
        }
        if self.in_turn() || waiting.is_some_and(|(_, soon)| soon) {
            return ActivityState::Working(Working {});
        }
        NonEmpty::new(self.held().chain(children.iter().copied()).collect())
            .map_or_else(|| ActivityState::Idle(Idle { after: self.last().map(|(how, _)| *how) }), |what| ActivityState::WaitingOnBackground(WaitingOnBackground { what }))
    }
    /// When to look again if nothing is reported until then: only time changes what it does then.
    pub fn changes_at(&self) -> Option<Wall> {
        self.waiting_since().filter(|_| self.kept.run == Run::Now).map(|since| Wall::at(since.ms().saturating_add(TURN_WAIT_MS)))
    }
    /// Waiting for the other half of an end, or for a turn to begin after a prompt.
    fn waiting_since(&self) -> Option<Wall> {
        self.crossing.as_ref().map(|it| it.since).or_else(|| self.kept.prompted.filter(|_| !self.in_turn()).map(|at| at.wall))
    }
    /// What the user is asked, by Deckhand and by its harness, each since when.
    fn questions(&self) -> impl Iterator<Item = (u64, &NeedsUser)> {
        let dialogs = self.kept.dialogs.iter().filter_map(|dialog| Some((dialog.said, dialog.open.as_ref()?)));
        self.asks.iter().map(|(since, ask)| (*since, ask)).chain(dialogs)
    }
    /// The questions of its harness that stand in its own terminal, each since when.
    pub fn dialogs(&self) -> impl Iterator<Item = (AskId, &Line, Wall)> {
        let hooks = self.kept.dialogs.iter().filter_map(|dialog| dialog.open.as_ref().zip(dialog.asked.as_ref()).map(|(open, (question, since))| (open.ask, question, *since)));
        hooks.chain(self.terminal.iter().map(|(ask, question, since)| (ask.ask, question, *since)))
    }
    /// What its harness runs that it will be woken by.
    pub fn held(&self) -> impl Iterator<Item = TaskId> {
        self.tasks().filter(|row| row.kind.holds() && row.ended.is_none()).map(|row| row.task)
    }

    /// **One with a result is done,** with warnings for what went wrong besides. Only one without can have failed.
    fn outcome(&self, exit: Option<Exit>) -> Outcome {
        let why = self.last().and_then(|(how, message)| message.clone().filter(|_| *how == TurnEnd::Failed));
        let failed = |code| Outcome::Failed(Failed { code, message: why.clone() });
        let done = || Outcome::Done(Succeeded::with(self.warnings(exit)));
        match (exit, &self.kept.stopped) {
            _ if self.has_result() => done(),
            (_, Some(by)) => Outcome::Stopped(Stopped { by: Some(by.clone()), why: self.kept.why_stopped.clone() }),
            (None, None) => self.kept.never_ran.clone().map_or(Outcome::Lost(Lost {}), Outcome::Failed),
            (Some(Exit::Code(127)), None) => failed(ErrorCode::NotInstalled),
            (Some(_), None) if self.kept.quota.is.is_some() => failed(ErrorCode::QuotaExhausted),
            (Some(exit), None) if !exit.is_good() => failed(ErrorCode::ProgramFailed),
            (Some(_), None) if self.kept.who.answers => failed(ErrorCode::NoResult),
            (Some(_), None) => done(),
        }
    }
    /// What it had to do without, and what ended with its program.
    fn warnings(&self, exit: Option<Exit>) -> Vec<Line> {
        let lost = self.tasks().filter(|row| row.kind.holds() && matches!(row.outcome, Some(Outcome::Lost(_))));
        let lost = lost.map(|row| Line::cleaned(&format!("“{}” was still running and ended with it.", row.title.as_str())));
        let badly = exit.filter(|exit| !exit.is_good() && self.kept.stopped.is_none()).map(|exit| Line::cleaned(&format!("Its program {exit} after that.")));
        self.kept.warnings.iter().cloned().chain(lost).chain(badly).collect()
    }

    /// Takes in what is reported, and gives back what came of it. Nothing that anybody reports, in whatever order, makes it
    /// panic, and what contradicts itself changes nothing.
    pub fn report(&mut self, now: Now, report: Report, ids: &mut impl NewIds) -> Result<Vec<Came>, Odd> {
        let began = if let Report::Saw(seen) = &report { seen.began } else { None };
        let clock = began.map_or(self.moment(now), |began| began.get().min(now.clock.get()));
        let ago = (now.clock.get().saturating_sub(clock) / 1_000_000) as i64;
        let at = At { clock, wall: Wall::at(now.wall.ms().saturating_sub(ago)), hook: began.is_some() };
        let came = match report {
            Report::Saw(seen) => self.saw(at, now.wall, seen, ids),
            Report::Screen(screen) if self.kept.run == Run::Now => Ok(self.on_screen(at, screen, ids)),
            report => self.take(at, report),
        };
        self.clock = self.clock.max(clock);
        self.kept.fits(At { clock: self.clock, ..at });
        debug_assert_eq!(self.check(), Ok(()));
        came
    }

    /// What holds after every report.
    pub fn check(&self) -> Result<(), &'static str> {
        let open: Vec<_> = self.questions().map(|(_, question)| question.ask).collect();
        if matches!(self.kept.run, Run::Over(..)) && self.tasks().any(|row| row.ended.is_none()) {
            return Err("its program has ended, and a task still runs");
        }
        if (0..open.len()).any(|i| open[..i].contains(&open[i])) {
            return Err("the same question is asked twice");
        }
        if self.terminal.is_some() && self.screen != Some(Screen::Waiting) {
            return Err("a terminal question outlived its screen");
        }
        if self.pending_end().is_some_and(|at| at <= self.kept.turn.at) {
            return Err("an older end still awaits the screen");
        }
        if self.kept.dialogs.len() > WAITING_MAX {
            return Err("it grew too large");
        }
        self.kept.tasks.check()
    }

    fn take(&mut self, at: At, report: Report) -> Result<Vec<Came>, Odd> {
        match (&report, self.kept.run) {
            (Report::GoesOn { .. }, Run::Now) => return Err(Odd::Started),
            (Report::GoesOn { .. } | Report::Started | Report::Asked(_) | Report::AskEnded(_), _) | (Report::Warned(_), Run::NotYet) | (_, Run::Now) => {}
            (_, Run::NotYet) => return Err(Odd::NotStarted),
            (_, Run::Over(..)) => return Err(Odd::Over),
        }
        match report {
            Report::GoesOn { anew } => {
                let came = self.another_run(at, Run::NotYet);
                self.kept.stretch.conversation = self.kept.stretch.conversation.take().filter(|_| !anew);
                return Ok(came);
            }
            Report::Started => return Ok(self.another_run(at, Run::Now)),
            Report::Saw(_) | Report::Screen(_) => unreachable!("`report` takes it apart"),
            Report::LinkLost => _ = self.silent.get_or_insert(at.wall),
            Report::Prompted => self.kept.prompted = Some(at),
            Report::Asked(ask) => {
                if !self.asks.iter().any(|(_, there)| there.ask == ask.ask) {
                    self.asks.push((at.clock, ask));
                }
            }
            Report::AskEnded(ask) => {
                let there = self.asks.iter().position(|(_, there)| there.ask == ask);
                self.asks.remove(there.ok_or(Odd::Unknown)?);
            }
            Report::Warned(warning) => {
                if self.kept.warnings.len() < WAITING_MAX && !self.kept.warnings.contains(&warning) {
                    self.kept.warnings.push(warning);
                }
            }
            // (whoever was first ended it)
            Report::Stopping { by, why } if self.kept.stopped.is_none() => (self.kept.stopped, self.kept.why_stopped) = (Some(by), why),
            Report::Stopping { .. } => {}
            Report::Ended { exit } => self.kept.run = Run::Over(exit),
            Report::NeverRan(why) => (self.kept.run, self.kept.never_ran) = (Run::Over(None), Some(why)),
        }
        // (nothing goes on in a program that is gone)
        Ok(if matches!(self.kept.run, Run::Over(_)) { told(self.kept.tasks.lose(at)) } else { vec![] })
    }

    /// Everything begins anew, but for its conversation, what it has to do without in the run that is to come, and what the user is asked
    /// for it: they are asked until its requests end.
    fn another_run(&mut self, at: At, run: Run) -> Vec<Came> {
        let mut before = std::mem::replace(self, Self::of(self.kept.who.clone()));
        let warnings = if matches!(before.kept.run, Run::Over(..)) { vec![] } else { before.kept.warnings };
        (self.clock, self.asks, self.silent) = (before.clock, before.asks, (run == Run::Now).then_some(at.wall));
        (self.kept.run, self.kept.stretch.conversation, self.kept.warnings) = (run, before.kept.stretch.conversation, warnings);
        told(before.kept.tasks.lose(at))
    }
    /// Another conversation runs in it since then. What is of an earlier moment was the one before's, but for what is the program's:
    /// its model, its quota, what it has to do without, and what Deckhand itself asks the user for it.
    fn anew(&mut self, since: u64) {
        self.kept.turn.anew(since);
        self.crossing = None;
        self.kept.prompted = self.kept.prompted.filter(|prompt| prompt.clock >= since);
        self.kept.dialogs.retain(|dialog| dialog.said >= since);
        self.context.anew(since);
        self.kept.result = self.kept.result.filter(|result| *result >= since);
        self.kept.tasks.anew(since);
    }
    fn on_screen(&mut self, at: At, screen: Screen, ids: &mut impl NewIds) -> Vec<Came> {
        let was = self.screen.replace(screen);
        if was == Some(screen) {
            return vec![];
        }
        let answered = self.terminal.take().is_some() || self.dialogs().next().is_some();
        match screen {
            Screen::Waiting if self.dialogs().next().is_none() => {
                let ask = NeedsUser { ask: ids.ask(&Line::cleaned("terminal")), waits_for: None };
                self.terminal = Some((ask, Line::cleaned("It needs your answer in its terminal."), at.wall));
            }
            Screen::Working => {
                // A permission notification has no matching hook when answered. Close it without
                // stamping the turn with the screen's clock: a real hook can be in flight.
                if answered {
                    for dialog in &mut self.kept.dialogs {
                        dialog.open = None;
                        dialog.asked = None;
                    }
                    if self.silent.is_none() {
                        self.kept.turn.is = Turn::Runs;
                    }
                } else if !self.in_turn() {
                    self.silent = Some(at.wall);
                }
                if was != Some(Screen::Behind)
                    && let Some(Crossing { since, stop }) = self.crossing.take()
                    && at.wall.ms().saturating_sub(since.ms()) >= TURN_WAIT_MS
                {
                    if let Some((hook, ..)) = stop {
                        self.kept.turn.at = self.kept.turn.at.max(hook.clock);
                    }
                    self.silent.get_or_insert(since);
                }
            }
            Screen::Idle => {
                if let Some(Crossing { since, stop }) = self.crossing.take() {
                    let overdue = at.wall.ms().saturating_sub(since.ms()) >= TURN_WAIT_MS;
                    if let Some((hook, end, listed)) = stop {
                        if !overdue {
                            return self.finish(hook, end, listed);
                        }
                        // After a sustained contradiction only a fresh hook can settle the turn.
                        self.kept.turn.at = self.kept.turn.at.max(hook.clock);
                        self.silent.get_or_insert(since);
                    } else if overdue {
                        self.silent.get_or_insert(since);
                    } else if self.in_turn() {
                        self.crossing = Some(Crossing { since, stop: None });
                    }
                } else if self.in_turn() {
                    self.crossing = Some(Crossing { since: at.wall, stop: None });
                }
            }
            _ => {}
        }
        vec![]
    }
    /// A pending Stop already orders hooks, even though it cannot yet end the turn.
    fn pending_end(&self) -> Option<u64> {
        self.crossing.as_ref()?.stop.as_ref().map(|(at, ..)| at.clock)
    }
    fn finish(&mut self, at: At, end: TurnEndedFact, listed: bool) -> Vec<Came> {
        self.silent = None;
        let mut came = vec![];
        if !listed && matches!(end.how, Some(TurnEnd::Question | TurnEnd::Finished)) {
            came.extend(told(self.kept.tasks.unconfirmed(at)));
        }
        came.extend(self.turn_ended(at, end));
        came
    }
    /// All that one report says, each thing of a moment of its own: so what stands in it later is newer, also if it comes again.
    fn saw(&mut self, at: At, now: Wall, seen: Seen, ids: &mut impl NewIds) -> Result<Vec<Came>, Odd> {
        match self.kept.run {
            Run::NotYet => return Err(Odd::NotStarted),
            Run::Over(..) => return Err(Odd::Over),
            Run::Now => {}
        }
        let mut came = vec![];
        if self.kept.stretch.hears(at.clock, seen.conversation.as_ref())? {
            self.anew(at.clock);
            if self.screen.is_some() && self.kept.turn.at == 0 {
                self.silent = Some(at.wall);
            }
            came.push(Came::Anew { since: at.clock });
        }
        if let Some(folder) = seen.conversation.and_then(|it| it.folder).filter(|_| self.folder_at < at.clock) {
            (self.folder_at, self.kept.folder) = (at.clock, Some(folder));
        }
        // An adapter with a screen needs a hook about the turn itself, not a model, usage or list after adoption.
        let has_list = seen.facts.iter().any(|fact| matches!(fact, Fact::Tasks(_)));
        if self.kept.who.reporter == Reporter::Hooks && self.screen.is_none() || seen.facts.iter().any(|fact| matches!(fact, Fact::Now(_))) {
            self.silent = None;
        }
        for (i, fact) in (0..).zip(seen.facts) {
            let at = At { clock: at.clock + i, ..at };
            self.clock = self.clock.max(at.clock);
            if let Some(screen) = self.screen
                && matches!(fact, Fact::TurnBegan(_) | Fact::TurnEnded(_))
            {
                let pending = self.pending_end();
                if at.clock <= pending.unwrap_or(self.kept.turn.at) {
                    continue;
                }
                if let Fact::TurnEnded(end) = fact {
                    if matches!(screen, Screen::Working | Screen::Waiting | Screen::Behind) {
                        // An idle_prompt has no answer of its own. Don't let it replace the Stop.
                        if pending.is_none() || end.how.is_some() || end.result.is_some() {
                            self.crossing = Some(Crossing { since: now, stop: Some((at, end, has_list)) });
                        }
                    } else {
                        came.extend(self.finish(at, end, has_list));
                    }
                    continue;
                }
                self.silent = None;
            }
            came.extend(self.learns(at, fact, ids));
        }
        Ok(came)
    }
    /// (One that contradicts what is known changes nothing.)
    fn learns(&mut self, at: At, fact: Fact, ids: &mut impl NewIds) -> Vec<Came> {
        match fact {
            Fact::Now(now) => return self.is_so(at, &now, ids),
            Fact::TurnBegan(turn) => return self.turn_began(at, turn.prompt).into_iter().collect(),
            Fact::TurnEnded(turn) => return self.turn_ended(at, turn).into_iter().collect(),
            Fact::SubagentAsked(fact) => self.kept.tasks.asked(at, fact),
            Fact::TaskBegan(task) => self.kept.tasks.begins(at, &task, self.screen.is_some(), ids),
            Fact::TaskOutput(output) => {
                let lines = output.matched.filter(|lines| !lines.is_empty());
                let task = self.kept.tasks.output(at, &output.task, lines.is_some());
                return task.zip(lines).map(|(task, lines)| Came::Matched { task: task.clone(), lines, more: output.more_matched }).into_iter().collect();
            }
            Fact::TaskEnded(end) => {
                let (outcome, output) = self.kept.who.outcome_of(&end);
                return told(self.kept.tasks.end(&end.task, End { at, exit: end.exit, outcome, output }));
            }
            Fact::Tasks(list) => return told(self.kept.tasks.list(at, &list.running, list.background == Some(true), list.cut == Some(true), ids)),
            Fact::DialogOpened(dialog) => self.dialog(at, &dialog.dialog, Some(&dialog), ids),
            Fact::DialogClosed(closed) => self.dialog(at, &closed.dialog, None, ids),
            Fact::QuotaExhausted(quota) => {
                let why = Quota { harness: self.kept.who.harness.clone(), account: quota.account };
                self.kept.quota.hears(at.clock, Some(Parked { why, until: quota.resets }));
            }
            Fact::Model(ModelFact { model, thinking, .. }) => {
                // It goes on with another one: what the user chose for this.
                if self.model().is_some_and(|before| *before != model) {
                    self.kept.quota.hears(self.model_at.max(at.clock), None);
                }
                if self.model_at < at.clock {
                    (self.model_at, self.kept.model) = (at.clock, Some(Model { model, thinking }));
                }
            }
            Fact::Context(it) => _ = self.context.hears(at.clock, Some(ContextUse { used: it.used, window: it.window, estimated: false, at: at.wall })),
            // These don't change what it does.
            Fact::Todos(_) | Fact::Todo(_) | Fact::Compacted(_) | Fact::Usage(_) | Fact::CommentsTaken(_) => {}
        }
        vec![]
    }

    /// Everything as it is now. That a turn runs of which nobody knew is told like its beginning.
    fn is_so(&mut self, at: At, now: &NowFact, ids: &mut impl NewIds) -> Vec<Came> {
        let (mut before, newer): (Vec<_>, _) = std::mem::take(&mut self.kept.dialogs).into_iter().partition(|dialog| dialog.said <= at.clock);
        self.kept.dialogs = newer;
        let mut came = None;
        if now.turn && !self.in_turn() {
            came = self.turn_began(at, None);
        } else {
            self.turns(at, if now.turn { Turn::Runs } else { Turn::Over(self.last().cloned()) });
        }
        for dialog in &now.dialogs {
            // (one that was open is the same question)
            let there = before.iter().position(|there| there.name == dialog.dialog);
            self.kept.dialogs.extend(there.map(|there| before.swap_remove(there)));
            self.dialog(at, &dialog.dialog, Some(dialog), ids);
        }
        came.into_iter().chain(told(self.kept.tasks.list(at, &now.running, false, false, ids))).collect()
    }
    fn turn_began(&mut self, at: At, prompt: Option<Line>) -> Option<Came> {
        self.kept.quota.hears(at.clock, None);
        self.turns(at, Turn::Runs).then_some(Came::Began { prompt })
    }
    fn turn_ended(&mut self, at: At, turn: TurnEndedFact) -> Option<Came> {
        let ran = self.in_turn();
        // (somebody who only says that none runs knows nothing of how it ended: what was said of that stays)
        let last = turn.how.map(|how| (how, turn.message.clone())).or_else(|| self.last().cloned());
        let is_newer = self.turns(at, Turn::Over(last));
        let result = turn.result.filter(|_| self.kept.result < Some(at.clock));
        if result.is_some() {
            self.kept.result = Some(at.clock);
        }
        // (Over a link everything comes in its order. So there one that didn't begin is none. Nor is one of which nobody knows more.)
        (is_newer && (ran || at.hook && turn.how.is_some()) || result.is_some()).then_some(Came::Ended { how: turn.how, message: turn.message, result })
    }
    /// The last word on its turn, if it is that. Either way it doesn't stand at a question of its harness any more.
    fn turns(&mut self, at: At, turn: Turn) -> bool {
        let is_last = self.kept.turn.hears(at.clock, turn);
        if is_last {
            self.crossing = None;
            self.kept.prompted = self.kept.prompted.filter(|prompt| prompt.clock > at.clock);
            self.kept.dialogs.retain(|dialog| dialog.said > at.clock);
        }
        is_last
    }

    /// The last word about a dialog, if it is that: whether it is open, and then what for. One that is told again is still the same
    /// question.
    fn dialog(&mut self, at: At, name: &Line, opens: Option<&DialogOpenedFact>, ids: &mut impl NewIds) {
        let there = self.kept.dialogs.iter().position(|dialog| dialog.name == *name);
        let before = there.map(|there| &self.kept.dialogs[there]);
        if at.clock < self.pending_end().unwrap_or(self.kept.turn.at) || before.is_some_and(|before| at.clock <= before.said) {
            return;
        }
        if opens.is_some() && self.screen.is_some() {
            self.terminal = None;
            self.silent = None;
            self.crossing = None;
            if !self.in_turn() {
                self.kept.turn.is = Turn::Over(None);
            }
        }
        let was_open = before.filter(|before| before.open.is_some());
        let ask = was_open.and_then(|before| before.open.as_ref()).map(|open| open.ask);
        let since = was_open.and_then(|before| before.asked.as_ref()).map_or(at.wall, |(_, since)| *since);
        let open = opens.map(|dialog| NeedsUser { ask: ask.unwrap_or_else(|| ids.ask(name)), waits_for: dialog.waits_for });
        let dialog = Dialog { name: name.clone(), said: at.clock, open, asked: opens.map(|dialog| (dialog.question.clone(), since)) };
        if let Some(there) = there {
            self.kept.dialogs[there] = dialog;
            return;
        }
        if self.kept.dialogs.len() >= WAITING_MAX {
            // (one that closed is kept only for a hook that comes late)
            let Some(closed) = self.kept.dialogs.iter().position(|dialog| dialog.open.is_none()) else { return };
            self.kept.dialogs.remove(closed);
        }
        self.kept.dialogs.push(dialog);
    }
}
fn told(ended: impl IntoIterator<Item = TaskRow>) -> Vec<Came> {
    ended.into_iter().map(Came::Task).collect()
}
/// Whether a hook from before that can still come.
fn may_still_come(at: u64, now: u64) -> bool {
    now <= at + HOOK_MAX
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
            Outcome::Done(Succeeded::with(warnings))
        } else if end.stopped == Some(true) {
            // (its agent did: what others stop is said by the core)
            Outcome::Stopped(Stopped { by: Some(Caller::Agent { agent: self.agent, role: self.role }), why: None })
        } else if failed || badly.is_some() {
            Outcome::Failed(Failed { code: ErrorCode::ProgramFailed, message: end.message.clone() })
        } else {
            Outcome::Done(Succeeded { warnings })
        };
        (outcome, output)
    }
}
