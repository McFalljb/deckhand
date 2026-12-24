//! Agents as clients speak of them: how one is named, what is reported about it, and what can be waited for.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};

use crate::{
    activity::{ActivityState, Exit, Outcome},
    caller::{AgentRole, Placement},
    id::{AgentId, AskId, AttachmentId, BadId, ConversationId, HasIds, MailId, SeeId, SessionId, TabId, TaskId},
    macros::{args, choice, union, wire},
    number::Count,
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
    pub enum TaskKind { Command, Watch, Timer, Subagent, Detached }
    pub enum TodoState { Pending, Working, Done }
    /// What somebody has to do before it goes on.
    pub enum WaitsFor { Permission, Question, SignIn }
    pub enum TurnEnd { Finished, Question, Failed, Interrupted }
    /// What an integration can do for Deckhand beyond reporting.
    pub enum IntegrationAbility { Prompt, Notices, Reload, Rename, Panels, Images }
}

wire! {
    pub struct AgentRow {
        agent: AgentId, harness: HarnessId, role: AgentRole, activity: ActivityState, placement: Placement, confinement: Confinement
        ; tab: TabId, session: SessionId, conversation: ConversationId, parent: AgentId, title: Line, folder: HostPath, model: Line, thinking: Line,
          account: Line, muted: bool, context: ContextUse, tasks: Vec<TaskRow>, last_message: Line
    }
    pub struct TaskRow { task: TaskId, kind: TaskKind, title: Line, started: Wall ; ended: Wall, exit: Exit, outcome: Outcome, last_output: Text }
    /// `estimated`: Deckhand counted, the harness didn't say.
    pub struct ContextUse { used: Count, window: Count, estimated: bool, at: Wall }
}

args! {
    /// What an integration says of itself when it connects: which it is, and the tools it really
    /// registered. The core compares them with what it ships, and shows a session that needs a restart.
    pub struct Integration { harness: HarnessId, version: Line, tools: Vec<Line>, abilities: Vec<IntegrationAbility> }

    pub struct ConversationFact { conversation: ConversationId ; file: HostPath, folder: HostPath, resumed: bool, permission_mode: Line }
    pub struct ModelFact { model: Line ; provider: Line, thinking: Line }
    pub struct TurnBeganFact { ; prompt: Line }
    pub struct TurnEndedFact { how: TurnEnd ; message: Line }
    /// The harness's own id, since it knows no other. A timer has a `schedule`, and its prompt is its `command`.
    pub struct TaskBeganFact { task: Line, kind: TaskKind, title: Line ; command: Text, agent_type: Line, model: Line, conversation: ConversationId, timeout_ms: Count, schedule: Line, recurring: bool }
    /// A subagent is asked for and has no id yet: what is said here is of the next task of this type to begin, or
    /// of the one that just did.
    pub struct SubagentAskedFact { agent_type: Line, title: Line ; model: Line }
    /// It did something. `tool`: what a subagent is using.
    pub struct TaskOutputFact { task: Line ; tool: Line }
    /// `file`: a subagent's own conversation.
    pub struct TaskEndedFact { task: Line ; exit: Exit, failed: bool, message: Line, file: HostPath }
    /// Every task that runs now, for a harness that tells only the sum. What isn't there has ended.
    pub struct TasksFact { running: Vec<TaskBeganFact> }
    pub struct DialogOpenedFact { dialog: Line, question: Line }
    pub struct DialogClosedFact { dialog: Line }
    pub struct TodosFact { todos: Vec<Todo> ; subagent: Line }
    /// One of them, by the harness's own id, for a harness that tells no more than what changed. `removed`: it is
    /// taken off the list.
    pub struct TodoFact { todo: Line ; text: Line, doing: Line, state: TodoState, removed: bool }
    /// `doing`: the same as something under way, "Fixing the build".
    pub struct Todo { text: Line, state: TodoState ; doing: Line }
    pub struct ContextFact { used: Count, window: Count }
    pub struct CompactionFact { automatic: bool }
    pub struct UsageFact { ; five_hour: LimitUse, seven_day: LimitUse, spend: LimitUse, spent_usd: f64, limit_usd: f64 }
    pub struct LimitUse { percent: f64 ; resets: Wall }
    pub struct QuotaFact { ; resets: Wall, account: Line }
    pub struct CommentsTakenFact { attachment: AttachmentId }
}

union! {
    "fact"
    /// What happened, as an integration saw it. Never a state: that is worked out in the core.
    pub enum Fact {
        /// Which conversation runs in it now.
        Conversation(ConversationFact) = "conversation",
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
    pub struct WaitTime { ms: Count }
}
union! {
    "kind"
    /// Something that ends a `wait`. Without any, everything the caller started does.
    pub enum WaitFor {
        Task(WaitTask) = "task",
        Agent(WaitAgent) = "agent",
        Reply(WaitMail) = "reply",
        Time(WaitTime) = "time",
    }
}

wire! {
    pub struct TaskNews { task: TaskRow }
    pub struct AgentNews { agent: AgentId, title: Line, activity: ActivityState ; result: Text }
    pub struct ReplyNews { mail: MailId, from: AgentId, text: Text }
    pub struct MailNews { mail: MailId, from: AgentId, title: Line, text: Text, expects_reply: bool }
    pub struct AnswerNews { ask: AskId, answer: Text }
    pub struct TimeNews {}
    /// Of an agent the caller watched. Without `happened` nothing of it did: the watch ended, since nobody can follow
    /// that agent any more. A new run of the core goes on with every watch, or says this of it.
    pub struct WatchNews { agent: AgentId, title: Line ; happened: WatchedFor, result: Text }
    /// `seq` counts up for each agent. It confirms what it was shown by the last one, and sees one twice
    /// only with the same number.
    pub struct News { seq: Count, at: Wall, news: NewsItem }
}
union! {
    "kind"
    /// Something an agent is told, by `wait` or as a notice, never both.
    pub enum NewsItem {
        Task(TaskNews) = "task",
        Agent(AgentNews) = "agent",
        Reply(ReplyNews) = "reply",
        Mail(MailNews) = "mail",
        Answer(AnswerNews) = "answer",
        Time(TimeNews) = "time",
        Watch(WatchNews) = "watch",
    }
}
choice! {
    /// What an agent is watched for.
    pub enum WatchedFor { Finished, NeedsUser, Exited }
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
