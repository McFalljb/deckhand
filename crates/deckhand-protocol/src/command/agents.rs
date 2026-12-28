//! Agents: starting them, talking to them, what they report, and what they show.

use std::collections::BTreeMap;

use super::{desk::StartSize, library::Speaker};
use crate::{
    activity::{Exit, NonEmpty},
    agent::{AgentRef, AgentRow, ConversationFact, Fact, News, Sender, TaskRow, WaitFor, Watched, WatchedFor},
    caller::{Caller, Placement},
    id::{AgentId, AskId, AttachmentId, ChangeId, CommentId, ConversationId, MailId, ProjectId, RuleId, SessionId, TabId, TaskId},
    json::Json,
    macros::{args, choice, union, wire},
    number::{Count, Positive, Serial},
    policy::{Bounds, Level},
    text::{AccountName, FileArg, HarnessId, HostPath, Line, Sha256, SomeText, Text, Wall},
    view::BannerKind,
    which::{OneTab, OrAll, Place},
};

// ---- starting and ending
args! {
    /// `key`: the caller's own name for this agent. The same key again gives the one already running, and of the caller's own
    /// subagents also one that has ended, as long as `agent.status` knows it (`already_running` is false then). `flags`: from the user
    /// and their scripts. An agent that gives any is refused (`user_only`): with them a harness starts other programs, and
    /// asks less. `use_default_for_now`: if what the project chose can't be read (`choices_unreadable`), this one start does
    /// without it. Nothing else is passed by that: not an account that is gone (`project_choice_gone`).
    pub struct AgentStart {
        harness: HarnessId, place: AgentPlace
        ; key: Line, title: Line, prompt: Text, profile: Line, model: Line, thinking: Line, account: AccountName, folder: FileArg,
          flags: Vec<String>, rights: Bounds, placement: Placement, required_tools: Vec<Line>, launch_revision: Line,
          use_default_for_now: bool, size: StartSize
    }
    /// A subagent of the caller: it works for its result, and ends with that. It ends with the caller, too, but not with only the
    /// caller's program. At most 16 run at once, and of those that may write one in each checkout.
    pub struct AsChild {}
    /// A tab beside others in a session.
    pub struct AsTab { ; session: SessionId, reason: Line }
    /// A session of its own in a project. Without one: a chat.
    pub struct AsSession { ; project: ProjectId }

    /// `prompt`: what it is to do now. Without one it waits for a message. `model`: another one than it had. `pick_model`: its
    /// model chooser opens once it is up. `anew`: a subagent does what it was started for once more, from the beginning: with its first
    /// prompt, model and folder, in a new conversation. Without a prompt it is told to go on where it stopped.
    pub struct AgentResume { what: Ended ; prompt: Text, model: Line, pick_model: bool, size: StartSize, anew: bool }
    pub struct AgentStop { agent: AgentRef }
    /// Ends the agent's current turn and leaves the agent running.
    pub struct AgentInterrupt { agent: AgentRef }
    /// Ends one that runs, and starts it anew where it was. One that has ended goes on with `agent.resume`.
    /// `losing_work`: it was seen to be at work. Scripts and plugins restart several at once and no certain one, and the user
    /// is asked each time.
    pub struct AgentRestart { which: AgentSet ; losing_work: bool }
    /// Reads its changed settings and extensions, once it is idle. Of those that need an offer, the ones for whom that is
    /// enough (`AgentNeed.restart`): the others are in `cant`. `wrong_kind` if it is enough for none, and `unsupported` for a
    /// harness that can't. The user is asked as their settings say, and each time before an agent has several others do it.
    pub struct AgentReload { which: AgentSet }
    /// Puts an offer (`HarnessOffer`) off until the next change of that kind. What waits for an agent to be idle because
    /// of it is dropped, and the other offers stay.
    pub struct AgentReloadLater { harness: HarnessId, offer: OfferKind }
    /// Only the banner the user saw, in the run in which they saw it.
    pub struct AgentDismissBanner { agent: AgentRef, kind: BannerKind, revision: Serial }

    /// An old conversation, in a tab of `session`, or in a session of its own.
    pub struct EndedConversation { conversation: ConversationId ; session: SessionId, account: AccountName }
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
    /// What goes on.
    pub enum Ended {
        /// It stays what it was: in its tab, its parent's child if it was one, on its account, with its flags and its model,
        /// and with the rights it had, never more. Flags with which it asks less only the user
        /// gives it again. Without a conversation to go on with it begins anew. One that still runs is refused
        /// (`still_running`).
        Agent(OneAgent) = "agent",
        Conversation(EndedConversation) = "conversation",
    }
    "kind"
    pub enum AgentSet {
        One(OneAgent) = "one",
        Changed(ChangedAgents) = "changed",
        All(AllAgents) = "all",
    }
}
wire! {
    /// `already_running`: there was one with this `key`. If it is false, that one has ended: `agent.status` has its result.
    pub struct AgentStarted { agent: AgentId ; tab: TabId, session: SessionId, conversation: ConversationId, already_running: bool, warnings: Vec<Line> }
    /// `now` are at it, `once_idle` follow, and `cant` have no way to.
    pub struct AgentSetReply { now: Vec<AgentId>, once_idle: Vec<AgentId>, cant: Vec<AgentId> }
}

// ---- talking
args! {
    /// `wake`: it starts a turn if it is idle. `expects_reply`: the reply can be waited for. `conversation` and
    /// `folder`: what the sender takes it to be at; if it isn't any more, nothing is sent. Without `expires_ms`, one that
    /// expects a reply waits two minutes for it, and any other until it is read.
    pub struct AgentSend { to: AgentRef, text: SomeText ; wake: bool, expects_reply: bool, expires_ms: Positive, images: Vec<ImageData>, conversation: ConversationId, folder: FileArg }
    pub struct AgentReply { mail: MailId, text: SomeText }
    /// `tail`: how many of the last entries of its conversation to add, for whoever wants to see what it did.
    pub struct AgentStatus { agent: AgentRef ; tail: u32 }
    pub struct AgentList { ; project: ProjectId }
    /// Until one of `on` happens, which the caller is told as a notice (`WatchNews`): once, and then it isn't watched
    /// any more. For the same agent again, what it is watched for is replaced. Only one whose status the caller may
    /// ask for. `agent` can be a tab in which there is none, like a shell's: then it goes by its dot. Without `on`: all of it.
    pub struct AgentWatch { agent: AgentRef ; on: NonEmpty<WatchedFor> }
    pub struct AgentUnwatch { which: OrAll<OneAgent> }
    /// What was sent to the caller. With `mail`: that one, and it counts as read.
    pub struct AgentInbox { ; mail: MailId }
    pub struct AgentMailApprove { mail: MailId }
    pub struct AgentMailCancel { mail: MailId }
    pub struct AgentMailDrop { mail: MailId }
    pub struct AgentMute { agent: AgentRef, muted: bool }
    /// Texts that wait in a tab until its agent is idle. `revision`: of the list that the user saw (`AgentTab`). If it is another one by
    /// now, this is refused as `stale`.
    pub struct AgentHeld { agent: AgentRef, action: HeldAction, revision: Count }
    /// Ends when something in `any` did, and gives everything that finished since the caller's last wait.
    /// `seen`: the last news the caller was shown. One that it was never given is refused (`bad_arguments`). Another `wait`
    /// of the same caller takes its place, and it ends with `cancelled`.
    pub struct Wait { ; any: Vec<WaitFor>, timeout_ms: Positive, seen: Count }
    /// The user may always write an answer of their own, unless there are `options` and it is `only_options`.
    pub struct AskUser { question: Text ; options: Vec<AskOption>, several: bool, only_options: bool, timeout_ms: Positive }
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
    /// `tail`: the oldest first. `result_file`: all of a `result` that is too long to stand here.
    pub struct AgentStatusReply { agent: AgentRow ; result: Text, tail: Vec<SaidRow>, result_file: HostPath }
    /// `turn`: as `memory.open` counts them, which has the rest. Of a tool: its call, and how what it gave back begins.
    pub struct SaidRow { turn: u32, speaker: Speaker, text: Text }
    /// `watching`: what the caller watches. `level`: how much an agent like the caller may do where it is.
    pub struct AgentListReply { agents: Vec<AgentRow> ; watching: Vec<WatchRow>, level: Level }
    /// What the caller watches now. `already`: what it asked for and is so at this moment, said here so that nothing happens
    /// unseen between a look and the watch. It isn't watched.
    pub struct WatchReply { watching: Vec<WatchRow> ; already: Vec<WatchedFor> }
    pub struct WatchRow { what: Watched, on: Vec<WatchedFor> }
    pub struct AgentInboxReply { mail: Vec<MailRow> }
    /// `text` and `images`: only of the one that was asked for.
    pub struct MailRow { mail: MailId, from: Sender, bytes: Count, state: MailState, expects_reply: bool ; text: Text, images: Vec<ImageData>, expires: Wall }
    /// With no news: what still runs, or the last results if nothing does that could be waited for. `more`: there wasn't room for all the
    /// news, and the next `wait` has the rest at once. `more_running`: nor for so many of what runs, which `agent.status` has.
    pub struct WaitReply { news: Vec<News>, running: Vec<TaskRow> ; last: Vec<News>, timed_out: bool, more: bool, more_running: u32 }
    pub struct AskUserReply { ask: AskId, chosen: Vec<Line> ; text: Text }
}

/// So many options has a question at most. More of them nobody reads.
pub const OPTIONS_MAX: usize = 12;
/// Whether the user may write an answer of their own to a question: always, unless an agent wants one of its options.
pub fn may_write(options: Option<&[AskOption]>, only_options: Option<bool>) -> bool {
    only_options != Some(true) || options.is_none_or(<[_]>::is_empty)
}

// ---- accounts, installing and configuring
args! {
    /// `name`: only for Antigravity, and needed there without a `folder`, for a new profile: the name that stays whatever it is
    /// called. Its folder and Pi's provider go by it, so it is short, in lower case, of letters, digits and `-`.
    pub struct AgentAccountAdd { harness: HarnessId ; folder: HostPath, label: AccountName, name: AccountName, sign_in: SignIn }
    pub struct AgentAccountRemove { harness: HarnessId, account: AccountName }
    pub struct AgentAccountRename { harness: HarnessId, account: AccountName, label: AccountName }
    /// Without `account`: the harness's own default again.
    pub struct AgentAccountSetDefault { harness: HarnessId ; account: AccountName }
    /// Echo the exact `item`, `target` and `command` offered. To dismiss the output give its `tab` instead.
    pub struct AgentInstall { harness: HarnessId, action: InstallAction ; item: Line, target: Line, command: Line, tab: TabId }
    /// Without a value the setting is the default again.
    pub struct AgentConfigure { harness: HarnessId, set: HarnessSetting, place: Place }
    /// Every project's own choices go back to the defaults. With `change`: instead, what that change of `agent.configure`, or of this,
    /// had set is as it was before. `ledger.undo` has it done.
    pub struct AgentConfigureReset { ; change: ChangeId }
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

// ---- rules for a harness: the user's own, and those that a plugin, an agent or a script proposes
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
    /// `row`: what it is for. `by`: whose it is. It outlasts an agent. All scripts together count as one. `runs_install`, `runs_update`: the
    /// commands with everything filled in, as they would run.
    pub struct AgentRuleRow { rule: RuleId, harness: HarnessId, row: Line, pending: bool, status: Vec<StatusRule>, by: Caller ; min_version: Line, install: Line, update: Line, runs_install: Line, runs_update: Line, why: Line, created: Wall }
}

// ---- what an integration says and shows
args! {
    /// `began`: when the hook that saw it was started, in nanoseconds. A harness runs hooks side by side, so one
    /// can come after a later one. Of each thing the newest word counts, and a task whose end comes before its
    /// beginning is never shown (`activity`).
    /// `takes_news`: this hook can show its agent a text. Then what the agent has to be told comes with the answer, for a harness
    /// that can't be sent anything. An integration with a link is sent notices, and says it only when a turn begins into which it can
    /// put a text: what is `quiet` begins no turn itself, and goes along with that one.
    /// **Over links only the one speaks for an agent that said last how everything is:** its first report begins with `now`. One over
    /// another link is refused with `not_now`, and nothing of it counts.
    /// **A result counts once its report was answered.** So whoever reports waits for that, 2 s at most, before it lets its program
    /// end. What isn't answered by then is gone with the program.
    ///
    /// **For whoever writes an integration:**
    ///
    /// 1. One hook is one report, and what it saw stands in it in the order in which it happened.
    /// 2. A report is of one conversation, and names it in `conversation` if the harness does. A link that changes it sends first what is
    ///    left of the one before, in a report of its own. What is of a conversation that is over by then counts for nothing, all of it.
    /// 3. Whoever sees that a conversation begins or goes on says `resumed`, and again in each report until one with it was answered.
    ///    Its agent starts nobody in it before that.
    /// 4. Say `tasks` only when there is a list, even if empty. A background-only list (Claude's `Stop` or `SubagentStop`)
    ///    says `background`. If any running entries could not be included, say `cut`: absence does not mean an end.
    /// 5. `turn_ended` without `how` if all that is known is that no turn runs, as after Esc.
    /// `delivery_digest`: only after this child verified and loaded that exact managed library delivery.
    pub struct AgentReport { facts: Vec<Fact> ; conversation: ConversationFact, began: Serial, takes_news: bool, delivery_digest: Sha256 }
    pub struct PanelSet { panel: Line, rows: Vec<PanelRow> ; title: Line }
    pub struct PanelRemove { panel: Line }
    /// `row` and `action`: by the ids the panel gave them. `rev`: of the panel that the user saw (`AgentPanel`). If what they pressed is
    /// another by now, or isn't there any more, this is refused as `stale`. Without `action`: a click on a row that `opens`.
    pub struct PanelAction { agent: AgentRef, panel: Line, rev: Count, row: Line ; action: Line, text: Text }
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
    /// One question that doesn't wait: a new one, or all of the one that has this name already. The others stay as they
    /// are. `item`: the agent's own name for it. `only_options`: as in `ask_user`. `otherwise`: what the agent does until there is an answer. If anything
    /// is different from before, an answer that was there doesn't count any more, and the user is asked anew.
    pub struct ActionItemSet { item: Line, question: Line ; context: Text, options: Vec<AskOption>, several: bool, only_options: bool, otherwise: Text }
    /// The user needn't answer it any more. It stays in the list as withdrawn.
    pub struct ActionItemWithdraw { item: Line }
    /// The caller's own.
    pub struct ActionItemList {}
    /// `rev`: of the item the user saw, so an answer to an older one is refused. `chosen`: as in `ask.answer`. `changes`: the revision of
    /// the answer that this one takes the place of (`ItemAnswered`). Without it only an item that has none is answered.
    pub struct ActionItemAnswer { agent: AgentRef, item: Line, rev: Count ; changes: Count, chosen: Vec<u32>, text: Text }
}
union! {
    "state"
    pub enum ActionItemState {
        Open(ItemOpen) = "open",
        Answered(ItemAnswered) = "answered",
        Withdrawn(ItemWithdrawn) = "withdrawn",
    }
}
wire! {
    /// `rev`: of what is `asked`. The core gives each question of an agent one that none has had before, and a changed one is another
    /// question. `free_text`: the user may write an answer of their own.
    pub struct ActionItem { asked: ActionItemSet, rev: Count, state: ActionItemState, free_text: bool }
    pub struct ItemOpen {}
    /// Only the user and the agent itself are told what the answer is: for everybody else `chosen` is empty, and there is no `text`.
    /// `rev`: of the answer, from 1 on for each question. `shortened`: paths in `text` were cut for whoever reads it here, so it is nothing
    /// to edit. `held`: the agent is elsewhere in the tree of its conversation, and gets it once it is back where it asked.
    pub struct ItemAnswered { chosen: Vec<Line>, rev: Count ; text: Text, shortened: bool, held: bool }
    pub struct ItemWithdrawn {}
    /// All that are open, and the last 50 of the others. The oldest first.
    pub struct ActionItemListReply { items: Vec<ActionItem> }
    /// For the integration that told it: the title the user gave the conversation, and the status line of their
    /// own that Deckhand's stands in for. `news`: what the agent hasn't been shown, for a hook that `takes_news`. Once the hook
    /// has printed it, it says so on the same link (`news.seen`), or all of it comes again. `context`: what an agent is told
    /// when its conversation begins or goes on and after each compaction, in the answer to the report that says so. `tasks`: each that
    /// this report began, and with `now` each that runs: an agent that knows only `sh1` can say `wait` with `task_7`.
    pub struct ReportReply { ; title: Line, status_line: Text, news: Vec<News>, context: Text, tasks: Vec<TaskNamed> }
    /// `name`: the harness's own.
    pub struct TaskNamed { name: Line, task: TaskId }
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
    pub struct CommentOnWindow { component: Line ; drawn_by: Line, file: Line, path: Line, role: Line, label: Line, visible: Text, props: Json, client: Line, width: u32, height: u32 }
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
