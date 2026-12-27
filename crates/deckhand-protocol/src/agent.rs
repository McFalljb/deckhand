//! Agents as clients speak of them: how one is named, what is reported about it, and what can be waited for.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _, ser::SerializeMap};

use crate::{
    activity::{ActivityState, Exit, Outcome, TOO_MANY_WARNINGS},
    caller::{AgentRole, Placement},
    command::agents::ActionItem,
    id::{AgentId, AskId, AttachmentId, BadId, ConversationId, HasIds, MailId, SeeId, SessionId, TabId, TaskId},
    json::{Fields, Object},
    limits::{MATCHED_MAX, WARNINGS_MAX},
    macros::{args, by_fields, checked, choice, one_of, union, wire},
    number::{Count, Positive, TimerMs},
    text::{HarnessId, HostPath, Line, Text, Wall},
};

/// The agent a command is about: by its own id, by its tab, or by what it is to the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentRef {
    Agent(AgentId),
    Tab(TabId),
    /// Who started the caller.
    Parent,
    Atlas,
}

impl fmt::Display for AgentRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Agent(id) => id.fmt(f),
            Self::Tab(id) => id.fmt(f),
            Self::Parent => f.write_str("parent"),
            Self::Atlas => f.write_str("atlas"),
        }
    }
}
impl FromStr for AgentRef {
    type Err = BadId;
    fn from_str(text: &str) -> Result<Self, BadId> {
        match text {
            "parent" => Ok(Self::Parent),
            "atlas" => Ok(Self::Atlas),
            _ if text.starts_with("tab_") => text.parse().map(Self::Tab),
            _ => text.parse().map(Self::Agent),
        }
    }
}
impl HasIds for AgentRef {
    fn each_id(&mut self, see: SeeId<'_>) {
        match self {
            Self::Agent(id) => id.each_id(see),
            Self::Tab(id) => id.each_id(see),
            Self::Parent | Self::Atlas => {}
        }
    }
}
#[cfg(test)]
impl crate::sample::Sample for AgentRef {
    fn sample(from: &mut crate::sample::Source) -> Self {
        match from.byte() % 4 {
            0 => Self::Agent(crate::sample::Sample::sample(from)),
            1 => Self::Tab(crate::sample::Sample::sample(from)),
            2 => Self::Parent,
            _ => Self::Atlas,
        }
    }
}
// (it has ids of its own, so only the text half of `as_text!`)
impl Serialize for AgentRef {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.collect_str(self)
    }
}
impl<'de> Deserialize<'de> for AgentRef {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        String::deserialize(from)?.parse().map_err(D::Error::custom)
    }
}
crate::id::export_text!(AgentRef, "AgentRef", "`agt_${string}` | `tab_${string}` | \"parent\" | \"atlas\"", "^((agt|tab)_[1-9][0-9]{0,18}(@[0-9a-f]{16})?|parent|atlas)$");

choice! {
    /// What confines an agent, as its adapter knows from how it was started. Not known counts as
    /// `ReadOnly` wherever that matters.
    pub enum Confinement { None, Sandboxed, ReadOnly, NotKnown }
    pub enum TaskKind {
        Command, Watch, Subagent,
        /// It only starts a turn later.
        Timer,
        /// A server that is to go on: declared so when it is started.
        Detached,
    }
    pub enum TodoState { Pending, Working, Done }
    /// What somebody has to do before it goes on.
    pub enum WaitsFor { Permission, Question, SignIn }
    pub enum TurnEnd { Finished, Question, Failed, Interrupted }
    /// What an integration can do for Deckhand beyond reporting. `Steer`: it puts what it is sent into the turn that runs.
    pub enum IntegrationAbility { Prompt, Notices, Steer, Reload, Rename, Panels, Images, Interrupt }
}
impl TaskKind {
    /// Whether it wakes its agent when it ends or matches, so that the agent isn't idle while it runs.
    pub const fn holds(self) -> bool {
        match self {
            Self::Command | Self::Watch | Self::Subagent => true,
            Self::Timer | Self::Detached => false,
        }
    }
}

wire! {
    /// `run`: which run of this agent, from one on.
    /// `stalled`: one that an agent started stands still in its turn, since then.
    pub struct AgentRow {
        agent: AgentId, run: Positive, harness: HarnessId, role: AgentRole, activity: ActivityState, placement: Placement, confinement: Confinement
        ; tab: TabId, session: SessionId, conversation: ConversationId, parent: AgentId, title: Line, folder: HostPath, model: Line, thinking: Line,
          account: Line, muted: bool, context: ContextUse, tasks: Vec<TaskRow>, last_message: Line, stalled: Wall
    }
    /// `agent`: the one that this is, if it is one that Deckhand started, and the caller may see it. `stalled`: since then nothing
    /// happens in it.
    pub struct TaskRow { task: TaskId, kind: TaskKind, title: Line, started: Wall ; ended: Wall, exit: Exit, outcome: Outcome, last_output: Text, agent: AgentId, stalled: Wall }
    /// `estimated`: Deckhand counted, the harness didn't say.
    pub struct ContextUse { used: Count, window: Count, estimated: bool, at: Wall }
}

args! {
    /// What an integration says of itself when it connects: which it is, and the tools its agent really has, by the
    /// names they were registered with. `failed`: those that couldn't be registered. The core compares it with what
    /// Deckhand counts on (`Integration::fit`).
    pub struct Integration { harness: HarnessId, version: Line, tools: Vec<Line>, abilities: Vec<IntegrationAbility> ; failed: Vec<Line> }

    /// Which conversation a report is of (`AgentReport`). `resumed`: said when one begins or goes on, and whether it had been there
    /// before. **Then it is another stretch for its agent, also with the id it had:** a `/clear` can keep that.
    ///
    /// `position`: for a harness whose conversation is a tree, where in it its agent is: one word of the integration's own, another one
    /// for each branch, and the earlier one again once the user goes back there. The core only looks whether two are the same. Whoever has
    /// a tree says it in each report that names the conversation, and at once when the user goes elsewhere. Left out, it is as before.
    pub struct ConversationFact { conversation: ConversationId ; file: HostPath, folder: HostPath, resumed: bool, permission_mode: Line, position: Line }
    pub struct ModelFact { model: Line ; provider: Line, thinking: Line }
    pub struct TurnBeganFact { ; prompt: Line }
    /// `result`: what a run that was started for one gave, once it is known to be valid. With one it is done, whatever
    /// happens to its program afterwards. Without `how` it says that no turn runs, and nobody knows how the last one ended.
    pub struct TurnEndedFact { ; how: TurnEnd, message: Line, result: Text }
    /// The harness's own id, since it knows no other. A timer has a `schedule`, and its prompt is its `command`.
    /// `elsewhere`: another program does the work, like Docker or a build on a server, so it may be quiet here for long.
    /// `pid`: the process that it is here, if it has a process group of its own. Without one nobody can say that it stands still, nor
    /// end it if its agent's program is killed.
    pub struct TaskBeganFact { task: Line, kind: TaskKind, title: Line ; command: Text, agent_type: Line, model: Line, conversation: ConversationId, timeout_ms: Count, schedule: Line, recurring: bool, elsewhere: bool, pid: Count }
    /// A subagent is asked for and has no id yet: what is said here is of the next task of this type to begin, or
    /// of the one that just did.
    pub struct SubagentAskedFact { agent_type: Line, title: Line ; model: Line }
    /// Every task that runs now, for a harness that tells only the sum. What isn't there has ended.
    /// `background`: it has only what runs in the background. A subagent that isn't in it, nor was in a list before, can still
    /// run in front of the turn.
    /// `cut`: some entries were left out. Nothing ends by absence from this list.
    pub struct TasksFact { running: Vec<TaskBeganFact> ; background: bool, cut: bool }
    /// Everything as it is now. An integration with a link says it first, each time the link is made: until then
    /// nothing is claimed of its agent, since nobody knows what happened meanwhile.
    pub struct NowFact { turn: bool, running: Vec<TaskBeganFact>, dialogs: Vec<DialogOpenedFact> }
    pub struct DialogOpenedFact { dialog: Line, question: Line ; waits_for: WaitsFor }
    pub struct DialogClosedFact { dialog: Line }
    pub struct TodosFact { todos: Vec<Todo> ; subagent: Line }
    /// One of them, by the harness's own id, for a harness that tells no more than what changed. `removed`: it is
    /// taken off the list.
    pub struct TodoFact { todo: Line ; text: Line, doing: Line, state: TodoState, removed: bool }
    /// `doing`: the same as something under way, "Fixing the build".
    pub struct Todo { text: Line, state: TodoState ; doing: Line }
    pub struct ContextFact { used: Count, window: Count }
    /// `automatic`: left out if nobody said whether the user wanted it.
    pub struct CompactionFact { ; automatic: bool }
    pub struct UsageFact { ; five_hour: LimitUse, seven_day: LimitUse, spend: LimitUse, spent_usd: f64, limit_usd: f64 }
    pub struct LimitUse { percent: f64 ; resets: Wall }
    pub struct QuotaFact { ; resets: Wall, account: Line }
    pub struct CommentsTakenFact { attachment: AttachmentId }
}
checked! {
    /// It did something. `tool`: what a subagent is using. `matched`: the lines that its agent watches for, which it is told of
    /// (`MatchedNews`), at most 20 in one report. `more_matched`: so many others did, too.
    pub struct TaskOutputFact { task: Line ; tool: Line, matched: Vec<Line>, more_matched: Count }
    /// `file`: a subagent's own conversation. `result`: what it was started for. With one it is done, whatever `exit` and
    /// `failed` say, and `warnings` has what went wrong besides, in at most 32 lines: a tool that wasn't there. `stopped`: its own
    /// agent did. `output`: the end of what a command printed, which says nothing of how it went. The core keeps its last lines.
    pub struct TaskEndedFact { task: Line ; exit: Exit, failed: bool, stopped: bool, message: Line, result: Text, output: Text, warnings: Vec<Line>, file: HostPath }
}
impl TurnBeganFact {
    /// The first line that says something says which prompt it is, and no more of it goes anywhere. **Whoever compares two makes both of
    /// them here.**
    pub fn of(prompt: &str) -> Self {
        Self { prompt: prompt.split(['\r', '\n']).find_map(Line::of_words) }
    }
}
impl TaskOutputFact {
    pub fn check(&self) -> Result<(), &'static str> {
        if self.matched.as_ref().is_none_or(|all| all.len() <= MATCHED_MAX) { Ok(()) } else { Err("there are more than 20 lines in `matched`") }
    }
}
impl TaskEndedFact {
    pub fn check(&self) -> Result<(), &'static str> {
        if self.warnings.as_ref().is_none_or(|all| all.len() <= WARNINGS_MAX) { Ok(()) } else { Err(TOO_MANY_WARNINGS) }
    }
}

union! {
    "fact"
    /// What happened, as an integration saw it. Never a state: that is worked out in the core.
    pub enum Fact {
        Now(NowFact) = "now",
        Model(ModelFact) = "model",
        TurnBegan(TurnBeganFact) = "turn_began",
        TurnEnded(TurnEndedFact) = "turn_ended",
        SubagentAsked(SubagentAskedFact) = "subagent_asked",
        TaskBegan(TaskBeganFact) = "task_began",
        TaskOutput(TaskOutputFact) = "task_output",
        TaskEnded(TaskEndedFact) = "task_ended",
        Tasks(TasksFact) = "tasks",
        /// It stands at a question of its own, like a permission.
        DialogOpened(DialogOpenedFact) = "dialog_opened",
        DialogClosed(DialogClosedFact) = "dialog_closed",
        Todos(TodosFact) = "todos",
        Todo(TodoFact) = "todo",
        Context(ContextFact) = "context",
        Compacted(CompactionFact) = "compacted",
        Usage(UsageFact) = "usage",
        QuotaExhausted(QuotaFact) = "quota_exhausted",
        CommentsTaken(CommentsTakenFact) = "comments_taken",
    }
}

args! {
    pub struct WaitTask { task: TaskId }
    pub struct WaitAgent { agent: AgentRef }
    pub struct WaitMail { mail: MailId }
    pub struct WaitTime { ms: TimerMs }
}
union! {
    "kind"
    /// Something that ends a `wait`. Without any, everything the caller started does. `Task`: one of the caller's own, or the
    /// agent that this line of theirs is (`TaskRow::agent`).
    pub enum WaitFor {
        Task(WaitTask) = "task",
        Agent(WaitAgent) = "agent",
        Reply(WaitMail) = "reply",
        Time(WaitTime) = "time",
    }
}

wire! {
    pub struct TaskNews { task: TaskRow }
    /// `run`: the run this news is about, as in `agent.status`.
    /// `result_file`: all of a result that is too long for `agent.status`.
    /// `unheard`: which messages of the reader's came too late, since it has ended, and what to do about it.
    /// `stalled`: it stands still in its turn, since then.
    pub struct AgentNews { agent: AgentId, run: Positive, title: Line, activity: ActivityState ; result: Text, result_file: HostPath, unheard: Line, stalled: Wall }
    /// Lines of a task that runs, which its agent watches for. `more`: so many others there were.
    pub struct MatchedNews { task: TaskRow, lines: Vec<Line> ; more: Count }
    /// `images`: how many pictures there are. `agent.inbox` has them.
    pub struct MailNews { mail: MailId, from: Sender, text: Text, expects_reply: bool ; images: Count }
    /// Whoever sent a message, as they were then: they can be gone by now, or be somewhere else.
    pub struct Sender { agent: AgentId, harness: HarnessId, title: Line ; tab: TabId, conversation: ConversationId }
    /// The user's answer to an `ask_user` that nobody waits for any more, as its link went. Without `chosen` and `text` they didn't want
    /// to answer. A text longer than one piece of news comes whole, in so many `parts`, and this is one of them, counted from 1. In each
    /// stands what was `chosen`. `text_gone`: they had written something, and Deckhand doesn't keep it once the agent was shown it.
    pub struct AnswerNews { ask: AskId, question: Text, chosen: Vec<Line> ; text: Text, part: u32, parts: u32, text_gone: bool }
    /// The user answered a question that didn't wait (`action_item.set`).
    pub struct ItemNews { item: ActionItem }
    pub struct TimeNews {}
    /// Too much waited for this agent, so the oldest of it went: so many pieces of news. No answer and no message that expects one was
    /// among them.
    pub struct LeftOutNews { count: Count }
    /// Since then nothing was seen of a task that runs: it printed nothing and used no computing time.
    pub struct StalledNews { task: TaskRow, since: Wall }
    /// Of what the caller watched. Without `happened` nothing of it did: the watch ended, since nobody can follow
    /// that any more. A new run of the core goes on with every watch, or says this of it.
    ///
    /// Of an agent that the caller started and may not see any more, this is all that they hear: that it ended. Without a title.
    pub struct WatchNews { what: Watched ; title: Line, happened: WatchedFor, result: Text }
    /// `seq` counts up for each agent. It confirms what it was shown by the last one, and sees one twice
    /// only with the same number. `quiet`: it begins no turn and ends no `wait` for something else. It goes along with the next one
    /// that isn't, with the agent's next prompt, or with the answer to its next `wait`.
    pub struct News { seq: Count, at: Wall, news: NewsItem ; quiet: bool }
}
choice! {
    /// Why nobody answers a question to another agent.
    pub enum NoReply {
        /// Not in the time that it had.
        Expired,
        /// Whoever was asked won't, or the user keeps it from them.
        Declined,
        /// They have ended, or are in another conversation.
        Gone,
        /// Whoever asked took it back.
        Cancelled,
    }
}
one_of! {
    pub enum Reply {
        Text(Text) = "text",
        /// None comes, and why.
        Without(NoReply) = "without",
    }
}
/// What became of a question to another agent. **Each comes to an end:** there is either a `text`, or in `without` why none comes.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema))]
pub struct ReplyNews {
    pub mail: MailId,
    pub from: AgentId,
    #[cfg_attr(feature = "export", serde(flatten))]
    pub reply: Reply,
}
impl Object for ReplyNews {
    fn from_fields(mut fields: Fields) -> Result<Self, serde_json::Error> {
        Ok(Self { mail: fields.needed("mail")?, from: fields.needed("from")?, reply: Reply::from_fields(fields)? })
    }
    fn put_fields<M: SerializeMap>(&self, to: &mut M) -> Result<(), M::Error> {
        to.serialize_entry("mail", &self.mail)?;
        to.serialize_entry("from", &self.from)?;
        self.reply.put_fields(to)
    }
}
by_fields!(ReplyNews);
impl HasIds for ReplyNews {
    fn each_id(&mut self, see: SeeId<'_>) {
        self.mail.each_id(see);
        self.from.each_id(see);
    }
}
#[cfg(test)]
impl crate::sample::Sample for ReplyNews {
    fn sample(from: &mut crate::sample::Source) -> Self {
        use crate::sample::Sample;
        Self { mail: Sample::sample(from), from: Sample::sample(from), reply: Sample::sample(from) }
    }
}
union! {
    "kind"
    /// Something an agent is told, by `wait` or as a notice, never both.
    pub enum NewsItem {
        Task(TaskNews) = "task",
        Matched(MatchedNews) = "matched",
        Agent(AgentNews) = "agent",
        Reply(ReplyNews) = "reply",
        Mail(MailNews) = "mail",
        Answer(AnswerNews) = "answer",
        Item(ItemNews) = "action_item",
        Time(TimeNews) = "time",
        Stalled(StalledNews) = "stalled",
        Watch(WatchNews) = "watch",
        LeftOut(LeftOutNews) = "left_out",
    }
}
impl WaitFor {
    /// Whether this is what was waited for. `who`: which agent it means, by the name that it has, or as the line of a task.
    pub fn is_ended_by(&self, news: &NewsItem, who: impl Fn(&Self) -> Option<AgentId>) -> bool {
        match (self, news) {
            (Self::Task(wait), NewsItem::Task(TaskNews { task }) | NewsItem::Stalled(StalledNews { task, .. }) | NewsItem::Matched(MatchedNews { task, .. })) => wait.task == task.task,
            (Self::Task(_) | Self::Agent(_), NewsItem::Agent(AgentNews { agent, .. }) | NewsItem::Watch(WatchNews { what: Watched::Agent(agent), .. })) => who(self) == Some(*agent),
            (Self::Agent(wait), NewsItem::Watch(WatchNews { what: Watched::Tab(tab), .. })) => wait.agent == AgentRef::Tab(*tab),
            (Self::Reply(wait), NewsItem::Reply(news)) => wait.mail == news.mail,
            (Self::Time(_), NewsItem::Time(_)) => true,
            _ => false,
        }
    }
}

/// Whether an integration is the one that Deckhand counts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fit {
    Fits,
    /// Deckhand has another version by now. Restarting its session brings it. `missing`: what texts for its agent name
    /// and it doesn't have.
    Restart {
        missing: Vec<Line>,
    },
    /// It is the right one and lacks these all the same, so a restart brings nothing: they have to be shown by name.
    Lacks {
        missing: Vec<Line>,
    },
}
impl Integration {
    /// `version`: of the integration that Deckhand has for this harness now. `tools`: every tool that this agent is
    /// offered, and that its profile and its prompts name.
    pub fn fit<'a>(&self, version: &Line, tools: impl IntoIterator<Item = &'a Line>) -> Fit {
        let mut missing = vec![];
        for tool in tools {
            if !self.tools.contains(tool) && !missing.contains(tool) {
                missing.push(tool.clone());
            }
        }
        match (self.version == *version, missing.is_empty()) {
            (false, _) => Fit::Restart { missing },
            (true, false) => Fit::Lacks { missing },
            (true, true) => Fit::Fits,
        }
    }
}

choice! {
    /// What an agent is watched for.
    pub enum WatchedFor { Finished, NeedsUser, Exited }
}
one_of! {
    /// An agent, or a tab in which there is none.
    #[derive(Copy)]
    pub enum Watched {
        Agent(AgentId) = "agent",
        Tab(TabId) = "tab",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_goes_by_its_id_its_tab_or_its_part() {
        for text in ["agt_5", "tab_12", "tab_12@3f9a0c11d2e4b5a6", "parent", "atlas"] {
            assert_eq!(text.parse::<AgentRef>().unwrap().to_string(), text);
        }
        assert_eq!("ses_3".parse::<AgentRef>().unwrap_err().0, "\"ses_3\" is a session, and an agent is wanted");
    }

    #[test]
    fn waiting_on_nothing_cant_be_said() {
        assert!(serde_json::from_str::<ActivityState>(r#"{"state":"waiting_on_background","what":[]}"#).is_err());
        assert!(serde_json::from_str::<ActivityState>(r#"{"state":"waiting_on_background","what":["task_1"]}"#).is_ok());
    }
}
