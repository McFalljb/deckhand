//! Agents: starting them, talking to them, what they report, and what they show.

use std::collections::BTreeMap;

use super::desk::StartSize;
use crate::{
    agent::{AgentRef, AgentRow, Fact, News, TaskRow, WaitFor},
    caller::Placement,
    id::{AgentId, AskId, AttachmentId, CommentId, ConversationId, MachineId, MailId, PluginId, ProjectId, SessionId, TabId},
    macros::{args, choice, union, wire},
    policy::AgentRights,
    text::{AccountName, FileArg, HarnessId, HostPath, Line, Text, Wall},
};

// ---- starting and ending
args! {
    /// `key`: the caller's own name for this agent. The same key again gives the one already running.
    pub struct AgentStart {
        harness: HarnessId, place: AgentPlace
        ; key: Line, title: Line, prompt: Text, profile: Line, model: Line, thinking: Line, account: AccountName, folder: FileArg,
          flags: Vec<String>, rights: AgentRights, placement: Placement, required_tools: Vec<Line>, launch_revision: Line,
          use_default_for_now: bool, size: StartSize
    }
    /// A subagent of the caller.
    pub struct AsChild {}
    /// A tab beside others in a session.
    pub struct AsTab { ; session: SessionId, reason: Line }
    /// A session of its own in a project. Without one: a chat.
    pub struct AsSession { ; project: ProjectId }

    pub struct AgentResume { conversation: ConversationId ; session: SessionId, account: AccountName, size: StartSize }
    pub struct AgentStop { agent: AgentRef }
    /// `pick_model`: its model chooser opens once it is up. `losing_work`: it was seen to be at work.
    pub struct AgentRestart { which: AgentSet ; pick_model: bool, losing_work: bool }
    /// Reads its changed settings and extensions, once it is idle.
    pub struct AgentReload { which: AgentSet }
    /// Hides the bar until the next change.
    pub struct AgentReloadLater { harness: HarnessId ; update: bool }
    pub struct AgentRename { conversation: ConversationId, title: Line }
    /// A copy of the conversation goes on in a project of another machine, as its row was shown.
    pub struct AgentMove { conversation: ConversationId, to: MachineId, project: ProjectId ; core: Line, folder: HostPath }
    pub struct AgentDismissBanner { agent: AgentRef }

    pub struct OneAgent { agent: AgentRef }
    /// Those that something changed for since they started.
    pub struct ChangedAgents { ; harness: HarnessId, updates_only: bool }
    pub struct AllAgents { harness: HarnessId }
}
union! {
    "kind"
    pub enum AgentPlace {
        Child(AsChild) = "child",
        Tab(AsTab) = "tab",
        Session(AsSession) = "session",
    }
    "kind"
    pub enum AgentSet {
        One(OneAgent) = "one",
        Changed(ChangedAgents) = "changed",
        All(AllAgents) = "all",
    }
}
wire! {
    pub struct AgentStarted { agent: AgentId ; tab: TabId, session: SessionId, conversation: ConversationId, already_running: bool, warnings: Vec<Line> }
    /// `now` are at it, `once_idle` follow, and `cant` have no way to.
    pub struct AgentSetReply { now: Vec<AgentId>, once_idle: Vec<AgentId>, cant: Vec<AgentId> }
}

// ---- talking
args! {
    /// `wake`: it starts a turn if it is idle. `expects_reply`: the reply can be waited for.
    pub struct AgentSend { to: AgentRef, text: Text ; wake: bool, expects_reply: bool, expires_ms: u64, images: Vec<ImageData>, conversation: ConversationId }
    pub struct AgentReply { mail: MailId, text: Text }
    pub struct AgentStatus { agent: AgentRef }
    pub struct AgentList { ; project: ProjectId }
    /// What was sent to the caller. With `mail`: that one, and it counts as read.
    pub struct AgentInbox { ; mail: MailId }
    pub struct AgentMailApprove { mail: MailId }
    pub struct AgentMailCancel { mail: MailId }
    pub struct AgentMailDrop { mail: MailId }
    pub struct AgentMute { agent: AgentRef, muted: bool }
    /// Texts that wait in a tab until its agent is idle.
    pub struct AgentHeld { agent: AgentRef, action: HeldAction }
    /// Ends when something in `any` did, and gives everything that finished since the caller's last wait.
    /// `seen`: the last news the caller was shown.
    pub struct Wait { ; any: Vec<WaitFor>, timeout_ms: u64, seen: u64 }
    pub struct AskUser { question: Text ; options: Vec<AskOption>, several: bool, free_text: bool, timeout_ms: u64 }
    pub struct AskOption { label: Line ; about: Line }
    /// The picture's bytes in base64.
    pub struct ImageData { mime: Line, data: String }
}
choice! {
    pub enum HeldAction { SendFirst, DropAll }
    pub enum MailState { Queued, AwaitingApproval, Delivered, Read, Answered, Expired, Cancelled, Dropped }
}
wire! {
    pub struct AgentSendReply { mail: MailId, state: MailState ; ahead: u32, expires: Wall }
    pub struct AgentStatusReply { agent: AgentRow ; result: Text }
    pub struct AgentListReply { agents: Vec<AgentRow> }
    pub struct AgentInboxReply { mail: Vec<MailRow> }
    pub struct MailRow { mail: MailId, from: AgentId, title: Line, bytes: u64, state: MailState, expects_reply: bool ; text: Text, expires: Wall }
    /// With no news: what still runs, or the last results if nothing does.
    pub struct WaitReply { news: Vec<News>, running: Vec<TaskRow> ; last: Vec<News>, timed_out: bool }
    pub struct AskUserReply { ask: AskId, chosen: Vec<Line> ; text: Text }
}

// ---- accounts, installing and configuring
args! {
    pub struct AgentAccountAdd { harness: HarnessId ; folder: HostPath, label: AccountName, sign_in: SignIn }
    pub struct AgentAccountRemove { harness: HarnessId, account: AccountName }
    pub struct AgentAccountRename { harness: HarnessId, account: AccountName, label: AccountName }
    /// Without `account`: the harness's own default again.
    pub struct AgentAccountSetDefault { harness: HarnessId ; account: AccountName }
    /// `command`: the one the user was shown, so nothing else runs.
    pub struct AgentInstall { harness: HarnessId, action: InstallAction ; command: Line }
    /// Without a value the setting is the default again. `project`: only there.
    pub struct AgentConfigure { harness: HarnessId, set: HarnessSetting ; project: ProjectId }
    /// Every project's own choices go back to the defaults.
    pub struct AgentConfigureReset {}
    pub struct AgentExtension { harness: HarnessId, extension: Line, on: bool }
    pub struct AgentCapabilities { ; harness: HarnessId }

    pub struct SignIn { method: Line ; cloud_project: Line, cloud_location: Line }
    pub struct ModelSetting { ; model: Line, thinking: Line }
    pub struct FlagsSetting { ; flags: Line }
    pub struct AccountSetting { ; account: AccountName }
    pub struct FallbackSetting { ; model: Line }
    /// Starts without the harness's own permission questions.
    pub struct SkipPermissionsSetting { ; on: bool }
    /// Whether the project uses this harness for new sessions.
    pub struct UseSetting { ; on: bool }
}
choice! {
    pub enum InstallAction { Install, Update, Dismiss }
    pub enum Support { Yes, No, Partly }
}
union! {
    "kind"
    pub enum HarnessSetting {
        Model(ModelSetting) = "model",
        Flags(FlagsSetting) = "flags",
        Account(AccountSetting) = "account",
        /// What to go on with when the account's limit is reached.
        Fallback(FallbackSetting) = "fallback",
        SkipPermissions(SkipPermissionsSetting) = "skip_permissions",
        Use(UseSetting) = "use",
    }
}
wire! {
    pub struct AccountReply { account: AccountName ; tab: TabId }
    pub struct AgentCapabilitiesReply { harnesses: Vec<HarnessRow> }
    /// `can`: what its adapter says it can do, by the operation's name.
    pub struct HarnessRow { harness: HarnessId, name: Line, installed: bool, can: BTreeMap<String, Support> ; version: Line, notes: Vec<Line> }
}

// ---- rules other packages bring for a harness
args! {
    pub struct AgentRuleList {}
    pub struct AgentRuleSet { harness: HarnessId, rule: Line ; min_version: Line, install: Line, update: Line, status: Vec<StatusRule>, why: Line }
    pub struct AgentRuleApprove { rule: Line, approve: bool }
    pub struct AgentRuleRemove { rule: Line }
    /// What a harness prints, and what it means.
    pub struct StatusRule { pattern: Line, means: Line }
}
wire! {
    pub struct AgentRuleListReply { rules: Vec<AgentRuleRow> }
    pub struct AgentRuleRow { rule: Line, harness: HarnessId, pending: bool, status: Vec<StatusRule> ; plugin: PluginId, min_version: Line, install: Line, update: Line, why: Line, created: Wall }
}

// ---- what an integration says and shows
args! {
    pub struct AgentReport { facts: Vec<Fact> }
    pub struct PanelSet { panel: Line, rows: Vec<PanelRow> ; title: Line }
    pub struct PanelRemove { panel: Line }
    /// `row` and `action`: by the ids the panel gave them.
    pub struct PanelAction { agent: AgentRef, panel: Line, row: Line ; action: Line, text: Text }
    pub struct PanelRow {
        id: Line, text: Line
        ; subtitle: Line, badge: Line, tone: Tone, indent: u8, heading: bool, chips: Vec<Line>, actions: Vec<PanelRowAction>, details: BTreeMap<String, serde_json::Value>
    }
    pub struct PanelRowAction { id: Line, label: Line ; asks_first: bool, prompt: Line }
    pub struct ActionItemSet { items: Vec<ActionItem> }
    /// `rev`: of the item the user saw, so an answer to an older one is refused.
    pub struct ActionItemAnswer { agent: AgentRef, item: Line ; rev: u64, chosen: Vec<Line>, text: Text }
    pub struct ActionItem { id: Line, rev: u64, title: Line, options: Vec<AskOption>, free_text: bool, several: bool ; context: Text, answered: Text }
}
choice! {
    pub enum Tone { Neutral, Accent, Success, Warning, Danger, Info }
}

// ---- comments
args! {
    pub struct CommentAdd { on: CommentOn, text: Text ; session: SessionId }
    pub struct CommentEdit { comment: CommentId, text: Text }
    pub struct CommentDelete { comment: CommentId }
    pub struct CommentResolve { comment: CommentId, resolved: bool }
    pub struct CommentClear { session: SessionId }
    pub struct CommentSend { session: SessionId ; tab: TabId }
    /// The user keeps what was about to close, and its comments.
    pub struct CommentKeep {}
    pub struct CommentList { ; session: SessionId, tab: TabId }
    /// For the prompt that is being sent. They are gone once the agent says it took them.
    pub struct CommentTake { ; max: u32 }

    /// An element of a page or a box of an app, with its picture.
    pub struct CommentOnTab { tab: TabId, what: Line ; crop: ImageData }
    pub struct CommentOnCode { tab: TabId, path: String, line: u32 ; end_line: u32, hunk: Text }
    /// A part of Deckhand's own window.
    pub struct CommentOnWindow { component: Line ; file: Line, role: Line, label: Line, details: BTreeMap<String, serde_json::Value> }
}
union! {
    "kind"
    pub enum CommentOn {
        Tab(CommentOnTab) = "tab",
        Code(CommentOnCode) = "code",
        Window(CommentOnWindow) = "window",
    }
}
wire! {
    pub struct CommentReply { comment: CommentId }
    pub struct CommentListReply { comments: Vec<CommentRow> }
    pub struct CommentRow { comment: CommentId, session: SessionId, what: Line, text: Text, resolved: bool, has_crop: bool ; tab: TabId, path: String, line: u32 }
    pub struct CommentTakeReply { count: u32, more: u32 ; attachment: AttachmentId, text: Text, images: Vec<HostPath> }
}
