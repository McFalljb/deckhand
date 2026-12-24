//! Agents: starting them, talking to them, what they report, and what they show.

use std::collections::BTreeMap;

use super::desk::StartSize;
use crate::{
    activity::{Exit, NonEmpty},
    agent::{AgentRef, AgentRow, Fact, News, TaskRow, WaitFor, WatchedFor},
    caller::Placement,
    id::{AgentId, AskId, AttachmentId, CommentId, ConversationId, MailId, PluginId, ProjectId, RuleId, SessionId, TabId},
    json::Json,
    macros::{args, choice, union, wire},
    number::{Count, Serial},
    policy::Bounds,
    text::{AccountName, FileArg, HarnessId, HostPath, Line, Text, Wall},
    which::{OneTab, OrAll, Place},
};

// ---- starting and ending
args! {
    /// `key`: the caller's own name for this agent. The same key again gives the one already running.
    pub struct AgentStart {
        harness: HarnessId, place: AgentPlace
        ; key: Line, title: Line, prompt: Text, profile: Line, model: Line, thinking: Line, account: AccountName, folder: FileArg,
          flags: Vec<String>, rights: Bounds, placement: Placement, required_tools: Vec<Line>, launch_revision: Line,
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
    /// Reads its changed settings and extensions, once it is idle. Of those that need an offer, the ones for whom that is
    /// enough (`AgentNeed.restart`): the others are in `cant`. `wrong_kind` if it is enough for none, and `unsupported` for a
    /// harness that can't.
    pub struct AgentReload { which: AgentSet }
    /// Puts an offer (`HarnessOffer`) off until the next change of that kind. What waits for an agent to be idle because
    /// of it is dropped, and the other offers stay.
    pub struct AgentReloadLater { harness: HarnessId, offer: OfferKind }
    pub struct AgentDismissBanner { agent: AgentRef }

    pub struct OneAgent { agent: AgentRef }
    /// Those that need what is offered (`AgentTab`).
    pub struct ChangedAgents { harness: HarnessId, offer: OfferKind }
    pub struct AllAgents { harness: HarnessId }
}
choice! {
    /// What of a harness changed since its agents started. Each is an offer of its own, and this is its name.
    pub enum OfferKind {
        /// Files that it reads at its start.
        Files,
        /// There is a newer one than they run.
        Version,
        /// Deckhand's own part in it, with an update of Deckhand.
        Integration,
        /// Which of Deckhand's extensions it has.
        Extensions,
        /// Which tools it has.
        Tools,
    }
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
    /// `wake`: it starts a turn if it is idle. `expects_reply`: the reply can be waited for. `conversation` and
    /// `folder`: what the sender takes it to be at; if it isn't any more, nothing is sent. Without `expires_ms`, one that
    /// expects a reply waits two minutes for it, and any other until it is read.
    pub struct AgentSend { to: AgentRef, text: Text ; wake: bool, expects_reply: bool, expires_ms: Count, images: Vec<ImageData>, conversation: ConversationId, folder: FileArg }
    pub struct AgentReply { mail: MailId, text: Text }
    pub struct AgentStatus { agent: AgentRef }
    pub struct AgentList { ; project: ProjectId }
    /// Until one of `on` happens, which the caller is told as a notice (`WatchNews`): once, and then it isn't watched
    /// any more. For the same agent again, what it is watched for is replaced. Only one whose status the caller may
    /// ask for.
    pub struct AgentWatch { agent: AgentRef, on: NonEmpty<WatchedFor> }
    pub struct AgentUnwatch { which: OrAll<OneAgent> }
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
    pub struct Wait { ; any: Vec<WaitFor>, timeout_ms: Count, seen: Count }
    pub struct AskUser { question: Text ; options: Vec<AskOption>, several: bool, free_text: bool, timeout_ms: Count }
    pub struct AskOption { label: Line ; about: Line }
    /// The picture's bytes in base64.
    pub struct ImageData { mime: Line, data: String }
}
choice! {
    pub enum HeldAction { SendFirst, DropAll }
    pub enum MailState { Queued, AwaitingApproval, Delivered, Read, Answered, Expired, Cancelled, Dropped }
}
wire! {
    /// `ahead`: how many wait before it, and `waits`: for what.
    pub struct AgentSendReply { mail: MailId, state: MailState ; ahead: u32, waits: Line, expires: Wall }
    pub struct AgentStatusReply { agent: AgentRow ; result: Text }
    /// `watching`: what the caller watches.
    pub struct AgentListReply { agents: Vec<AgentRow> ; watching: Vec<WatchRow> }
    /// What the caller watches now.
    pub struct WatchReply { watching: Vec<WatchRow> }
    pub struct WatchRow { agent: AgentId, on: Vec<WatchedFor> }
    pub struct AgentInboxReply { mail: Vec<MailRow> }
    pub struct MailRow { mail: MailId, from: AgentId, title: Line, bytes: Count, state: MailState, expects_reply: bool ; text: Text, expires: Wall }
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
    /// Without a value the setting is the default again.
    pub struct AgentConfigure { harness: HarnessId, set: HarnessSetting, place: Place }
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
    pub enum Applies { Never, Live, OnReload, OnRestart, NextStart }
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
    /// `can`: what its adapter says it can do, by the operation's name. `instructions`: which it reads, in order.
    /// `models`: the names of those it offers, if it can say so.
    pub struct HarnessRow {
        harness: HarnessId, name: Line, installed: bool, can: BTreeMap<String, Support>, isolation: Support, terminals: bool
        ; version: Line, notes: Vec<Line>, isolation_note: Line, instructions: Vec<Line>, library: Vec<LibrarySupport>, models: Vec<Line>
    }
    /// What Deckhand can do with a harness's skills, hooks, MCP servers and so on, and when a change counts.
    pub struct LibrarySupport { kind: Line, can: Vec<Line>, applies: Applies, managed_elsewhere: bool ; note: Line }
}

// ---- rules for a harness: the user's own, and those that plugins bring
args! {
    pub struct AgentRuleList {}
    /// One more rule, also if there is one for this row already. `row`: which part of the harness's setup it changes, like
    /// `pi-subagents`.
    pub struct AgentRuleSet { harness: HarnessId, row: Line ; min_version: Line, install: Line, update: Line, status: Vec<StatusRule>, why: Line }
    pub struct AgentRuleApprove { rule: RuleId }
    pub struct AgentRuleReject { rule: RuleId }
    pub struct AgentRuleRemove { rule: RuleId }
    /// What a harness prints, and what it means.
    pub struct StatusRule { pattern: Line, means: Line }
}
wire! {
    pub struct AgentRuleListReply { rules: Vec<AgentRuleRow> }
    /// `pending`: it waits for the user's approval.
    pub struct AgentRuleReply { rule: RuleId, pending: bool }
    /// `row`: what it is for. `plugin`: whose it is, if it isn't the user's own. `runs_install`, `runs_update`: the
    /// commands with everything filled in, as they would run.
    pub struct AgentRuleRow { rule: RuleId, harness: HarnessId, row: Line, pending: bool, status: Vec<StatusRule> ; plugin: PluginId, min_version: Line, install: Line, update: Line, runs_install: Line, runs_update: Line, why: Line, created: Wall }
}

// ---- what an integration says and shows
args! {
    /// `began`: when the hook that saw it was started, in nanoseconds. A harness runs hooks side by side, so one
    /// can come after a later one, and then what it says of the same thing doesn't count.
    pub struct AgentReport { facts: Vec<Fact> ; began: Serial }
    pub struct PanelSet { panel: Line, rows: Vec<PanelRow> ; title: Line }
    pub struct PanelRemove { panel: Line }
    /// `row` and `action`: by the ids the panel gave them.
    pub struct PanelAction { agent: AgentRef, panel: Line, row: Line ; action: Line, text: Text }
    /// `copy`: what a click copies. `opens`: a click on it is an action, too. `group`: the row it folds away with.
    /// `progress`: per cent. From `started` on a clock runs until `ended`.
    pub struct PanelRow {
        id: Line, text: Line
        ; title: Line, subtitle: Line, badge: Line, tone: Tone, indent: u8, heading: bool, collapsed: bool, group: Line, copy: Line, opens: bool, chips: Vec<PanelChip>, actions: Vec<PanelRowAction>,
          started: Wall, ended: Wall, progress: u8, progress_tone: Tone, cost: Line, details: PanelDetails
    }
    pub struct PanelChip { label: Line ; tone: Tone }
    pub struct PanelRowAction { id: Line, label: Line ; tone: Tone, asks_first: bool, prompt: Line }
    /// What a subagent's card shows when it is opened. The folders only at this machine.
    pub struct PanelDetails {
        ; task: Text, output: Text, folder: HostPath, worktree: HostPath, exit: Exit, skills: Vec<Line>, thinking: Line,
          tokens_in: Count, tokens_out: Count, tokens_cached: Count, context_used: Count, context_window: Count
    }
    pub struct ActionItemSet { items: Vec<ActionItem> }
    /// `rev`: of the item the user saw, so an answer to an older one is refused.
    pub struct ActionItemAnswer { agent: AgentRef, item: Line ; rev: Count, chosen: Vec<Line>, text: Text }
    /// `otherwise`: what the agent does until there is an answer. `chosen` and `text`: the answer, until the agent
    /// has it. Not for a plugin. `shortened`: paths in `text` were cut for whoever reads it here, so it is nothing to edit.
    pub struct ActionItem { id: Line, rev: Count, title: Line, options: Vec<AskOption>, free_text: bool, several: bool ; context: Text, otherwise: Text, chosen: Vec<Line>, text: Text, shortened: bool }
}
wire! {
    /// For the integration that told it: the title the user gave the conversation, and the status line of their
    /// own that Deckhand's stands in for.
    pub struct ReportReply { ; title: Line, status_line: Text }
    /// `tab`: which one to show now.
    pub struct PanelActionReply { ; tab: TabId }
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
    pub struct CommentSend { session: SessionId, which: OrAll<OneTab> }
    /// The user keeps what was about to close, and its comments.
    pub struct CommentKeep {}
    pub struct CommentList { ; session: SessionId, tab: TabId }
    /// For the prompt that is being sent. They are gone once the agent says it took them.
    pub struct CommentTake { ; max: u32 }

    /// An element of a page or a box of an app, with its picture.
    pub struct CommentOnTab { tab: TabId, what: Line ; crop: ImageData }
    pub struct CommentOnCode { tab: TabId, path: String, line: u32 ; end_line: u32, hunk: Text }
    /// A part of Deckhand's own window: what drew it, from which file, and where in the tree of components.
    pub struct CommentOnWindow { component: Line ; drawn_by: Line, file: Line, path: Line, role: Line, label: Line, visible: bool, props: Json, client: Line, width: u32, height: u32 }
}
choice! {
    pub enum CommentSource { Page, App, Code, Window }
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
    /// `number`: as the user sees it. `source`: what it is on. `end_line`: the last of several lines. `hunk`: of the
    /// change it is on. `shortened`: paths in `text` were cut for whoever reads it here, so it can be deleted but not edited.
    pub struct CommentRow { comment: CommentId, number: u32, source: CommentSource, session: SessionId, what: Line, text: Text, resolved: bool, has_crop: bool ; tab: TabId, path: String, line: u32, end_line: u32, hunk: Text, shortened: bool }
    pub struct CommentTakeReply { count: u32, more: u32 ; attachment: AttachmentId, text: Text, images: Vec<CommentImage> }
    /// `number`: by which the text names it.
    pub struct CommentImage { number: u32, path: HostPath }
}
