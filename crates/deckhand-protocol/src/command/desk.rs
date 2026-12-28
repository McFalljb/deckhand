//! Projects, sessions, tabs and panes, what one client shows of them, and Deckhand itself.

use std::num::NonZeroU16;

use super::automation::JobOwner;
use crate::{
    agent::AgentRow,
    authority::AcceptToken,
    error::Refusal,
    frame::Grid,
    id::{AskId, ConversationId, DeviceId, DocId, DockId, JobId, MachineId, NoticeId, PaneId, PluginId, ProjectId, RequestId, ServiceId, SessionId, SplitId, StoreEpoch, TabId},
    json::Typed,
    macros::{args, choice, one_of, union, wire},
    number::{Count, Positive},
    policy::PolicyChange,
    settings::{LayoutSource, PanelSource, Setting, ThemeSource},
    text::{FileArg, HarnessId, HostPath, Line, Secret, SocketAddress, Text, Wall, WebAddress},
    version::OrNew,
    view::{AskRow, MachineRow, ProjectRow, SessionPanes, SessionRow, TabRow, UsageRow},
    which::{NoticesOf, OneRole, OrAll, Place, TheseProjects, Yes},
};

wire! {
    /// It was done, and there is nothing to add.
    pub struct Done {}
    pub struct ProjectReply { project: ProjectId }
    pub struct SessionReply { session: SessionId ; tab: TabId }
    pub struct TabReply { tab: TabId, session: SessionId }
    pub struct PaneReply { pane: PaneId ; tab: TabId }
    /// `tab`: the one it opened, if it opened one.
    pub struct OpenedReply { ; tab: TabId }
    pub struct CountReply { count: Count ; failures: Vec<Line> }
    pub struct PathReply { path: FileArg }
    pub struct TextReply { text: Text }
}

choice! {
    pub enum Direction { Left, Right, Up, Down }
    pub enum PaneStep { Left, Right, Up, Down, Next, Previous }
    /// What becomes of unsent comments on something that closes.
    pub enum CommentsFate { Send, Drop }
    /// What becomes of a document's unsaved text.
    pub enum UnsavedFate { Save, Discard }
}

args! {
    /// The user's decision about one unsaved document, for the revision they saw. If the text changed since,
    /// it doesn't count, and they are asked again.
    pub struct DocDecision { doc: DocId, rev: Count, then: UnsavedFate }
}

/// The size of the pane a new terminal will fill, from a client that shows it. Left out by a caller that
/// shows nothing: then the terminal starts at the last known size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum StartSize {
    /// The pane as it is on the screen.
    Pane(Grid),
    /// The pane comes with this tab: the start waits a moment for its first `panes` message.
    NotLaidOut,
}
crate::id::no_ids!(StartSize);

#[cfg(test)]
impl crate::sample::Sample for StartSize {
    fn sample(from: &mut crate::sample::Source) -> Self {
        if bool::sample(from) { Self::Pane(crate::sample::Sample::sample(from)) } else { Self::NotLaidOut }
    }
}

// ---- projects and folders
args! {
    pub struct ProjectAdd { what: NewProject }
    pub struct FolderProject { folder: FileArg ; machine: MachineId }
    pub struct DockProject { dock: DockId }
    pub struct ProjectSelect { project: ProjectId }
    pub struct ProjectRename { project: ProjectId, name: Line }
    /// Of these, or of all, those whose folder is gone.
    pub struct ProjectForgetMissing { which: OrAll<TheseProjects> }
    pub struct ProjectRescan {}
    pub struct WorkspaceOpen { path: FileArg }
    pub struct WorkspaceForget { path: FileArg }
    /// Without `path`: where it is by itself again, in the main folder. There is no main folder then, if it was that.
    /// `also` changes other folders in the same transaction. `finish` completes Setup with Main and Chats together.
    pub struct FolderSet { folder: FolderKind ; path: HostPath, create: bool, also: Vec<FolderChoice>, finish: bool }
    pub struct FolderChoice { folder: FolderKind ; path: HostPath, create: bool }
    pub struct WorktreeList { ; path: FileArg }
    pub struct WorktreeRemove { path: FileArg ; unsaved: Vec<DocDecision> }
    pub struct WorktreeSession { project: ProjectId, path: FileArg ; harness: HarnessId, use_default_for_now: bool, size: StartSize }
}
union! {
    "kind"
    /// What becomes a project.
    pub enum NewProject {
        Folder(FolderProject) = "folder",
        Dock(DockProject) = "dock",
    }
}
choice! {
    /// The folders Deckhand keeps the user's things in. `Atlas`: its instructions.
    pub enum FolderKind { Main, Chats, Jobs, Memory, Atlas }
}
wire! {
    /// `root`: what the Files tree shows. Branches are those without a checkout.
    pub struct WorktreeListReply { root: FileArg, loading: bool, worktrees: Vec<WorktreeRow>, branches: Vec<BranchRow> ; base: FileArg, default_branch: Line, problem: Line }
    /// `git` and `work` are left out as long as nobody knows them yet. What is left out in them, there is none of.
    pub struct WorktreeRow { path: FileArg, main: bool, can_remove: bool ; git: WorktreeGit, work: WorktreeWork, removing: Removing, not_removed: Line }
    /// What git has on record of a checkout. `branch`: a detached one has none. `commit`: a bare one has none, nor one in which
    /// nothing was committed yet. `forgettable`: git would drop its record.
    pub struct WorktreeGit { bare: bool, detached: bool, locked: bool, missing: bool, forgettable: bool ; branch: Line, commit: Line }
    /// What git says of the files and commits in it. `changed`: how many files are changed or new. `ahead` and `behind`: of its
    /// upstream, or of the default branch.
    pub struct WorktreeWork { changed: Count, merged: bool ; upstream: Line, ahead: Count, behind: Count }
    pub struct BranchRow { name: Line, current: bool ; upstream: Line, ahead: Count, behind: Count, merged: bool, subject: Line, committed: Wall }
}

choice! {
    pub enum Removing { Checking, Removing }
}

// ---- sessions
args! {
    pub struct SessionOpen { conversation: ConversationId ; project: ProjectId, size: StartSize }
    pub struct SessionFocus { session: SessionId }
    pub struct SessionShowNone {}
    pub struct SessionNextNeedingYou { ; back: bool }
    pub struct SessionClose { session: SessionId ; comments: CommentsFate, unsaved: Vec<DocDecision> }
    pub struct SessionHide { what: Pinnable, hidden: bool }
    pub struct SessionPin { what: Pinnable, pinned: bool ; index: u32 }
    /// Without `tab`: as seen with all its tabs, as unread its active one.
    pub struct SessionMarkUnread { session: SessionId, unread: bool ; tab: TabId }
    pub struct SessionMarkAllRead {}

    pub struct PinProject { project: ProjectId }
    pub struct PinSession { session: SessionId }
    pub struct PinConversation { conversation: ConversationId }
}
union! {
    "kind"
    /// What can be pinned to the top of the left column, or hidden from it.
    pub enum Pinnable {
        Project(PinProject) = "project",
        Session(PinSession) = "session",
        Conversation(PinConversation) = "conversation",
    }
}
wire! {
    pub struct NeedingYouReply { ; session: SessionId, tab: TabId }
}

// ---- conversations: each may outlive its session and its agent
args! {
    /// What is typed into the search of old chats. `serial` counts up, so that a late answer is known.
    pub struct ConversationSearch { query: Line, serial: Count ; project: ProjectId }
    pub struct ConversationInfo { conversation: ConversationId ; copy: bool }
    pub struct ConversationRename { conversation: ConversationId, title: Line }
    /// The copy goes on in a project of another machine, as its row was shown. The original stays here.
    pub struct ConversationResumeCopy { conversation: ConversationId, to: MachineId, project: ProjectId ; core: Line, folder: FileArg }
    /// The conversation itself, from the machine it is on to the one its copy goes to. A piece in base64 at a time,
    /// in order: the same one again is no mistake. The answer to the last has the session.
    pub struct ConversationReceiveCopy { project: ProjectId, harness: HarnessId, conversation: Line, offset: Count, data: String ; last: bool }
}
wire! {
    /// `file`: the harness's own, only at this machine. `changed`: that file, and `used`: when it was opened here last.
    pub struct ConversationInfoReply { conversation: ConversationId, harness: HarnessId, title: Line, folder: FileArg, text: Text ; file: HostPath, project: ProjectId, created: Wall, changed: Wall, used: Wall, model: Line }
    pub struct ConversationSearchReply { serial: Count, hits: Vec<ConversationId> }
    pub struct ConversationReceiveCopyReply { ; session: SessionId }
}

// ---- tabs, panes and terminals
args! {
    pub struct ShellOpen { session: SessionId ; folder: FileArg, pane: PaneId, size: StartSize }
    pub struct TabClose { tab: TabId ; comments: CommentsFate, unsaved: Vec<DocDecision> }
    pub struct TabFocus { tab: TabId }
    /// A preview becomes a tab that stays.
    pub struct TabKeep { tab: TabId }
    pub struct TabMove { tab: TabId, pane: PaneId ; index: u32 }
    pub struct PaneSplit { direction: Direction, content: PaneContent ; pane: PaneId, focus: bool }
    pub struct NewShell { ; size: StartSize }
    pub struct PaneClose { pane: PaneId }
    pub struct PaneFocus { ; pane: PaneId, step: PaneStep }
    /// The first side's share, in thousandths.
    pub struct PaneResize { split: SplitId, per_mille: u16 }
    pub struct PaneEqualize { ; session: SessionId }
    pub struct PaneZoom { ; pane: PaneId, zoom: bool }
    pub struct TerminalCopySelection { tab: TabId }
    /// `outside`: in the default browser instead of a tab.
    pub struct TerminalOpenLink { tab: TabId, url: WebAddress ; outside: bool }
    /// `generated`: by the client, like the path of a dropped file, not typed or pasted by the user. An agent's
    /// input takes it only while nothing else could be meant by it.
    pub struct TerminalSendText { tab: TabId, text: Text ; submit: bool, generated: bool }
}

one_of! {
    /// What the new pane begins with.
    pub enum PaneContent {
        /// A tab that is there. If it is the only one of its pane, that pane goes, and the new one has its room, too. But a pane's
        /// only tab can't split that very pane.
        Move(TabId) = "move",
        Shell(NewShell) = "shell",
    }
}

// ---- what one client shows
args! {
    pub struct ViewFocus { widget: Line }
    pub struct ViewLayout { ; left_width: u32, right_width: u32, left_open: bool, right_open: bool, drawer_width: u32, drawer_pinned: bool }
    pub struct ViewPanel { panel: Line, open: bool }
    pub struct ViewPanelCollapse { panel: Line, collapsed: bool }
    pub struct ViewSidebar { view: SidebarView }
    pub struct ViewFold { section: SidebarSection, folded: bool }
    pub struct ViewExpandRow { path: FileArg, expanded: bool }
    pub struct ViewSort { section: SidebarSection, by: SortBy }
    pub struct ViewFilter { ; text: Line, running: bool, waiting: bool, pinned: bool, show_hidden: bool }
    pub struct ViewLeftTab { tab: LeftTab ; keep_layout: bool }
    pub struct ViewPageDetail { page: DetailPage ; plugin: PluginId, service: ServiceId }
    /// The form for this job, or for a new one, which `owner` is chosen for.
    pub struct ViewJobForm { open: bool ; job: JobId, owner: JobOwner }
}
choice! {
    pub enum SidebarView { Projects, Attention }
    pub enum SidebarSection { Open, Projects, Sessions, Chats, ThisMac }
    pub enum SortBy { Recent, Name, Created, Attention }
    pub enum LeftTab { Sessions, Files, Jobs, Tools, ProjectSettings, Docks, AllJobs, Inventory, Plugins, Services }
    pub enum DetailPage { Plugins, Services }
}

// ---- Atlas
args! {
    pub struct AtlasShow { open: bool }
    pub struct AtlasStart {}
    pub struct AtlasPickModel {}
    /// Without a model: the harness's own.
    pub struct AtlasSetModel { ; model: Line, thinking: Line }
    pub struct AtlasSetName { name: Line }
    pub struct AtlasOverview {}
    /// Opens Atlas's drawer, starts Atlas if need be, and waits until it takes text.
    pub struct AtlasDraft { conversation: ConversationId }
}
wire! {
    /// `copied`: it couldn't go into the prompt, for `why`, so it is in the clipboard.
    pub struct AtlasDraftReply { copied: bool ; why: Line }
    /// `asks_again`: the user undid so many changes of agents that each new one is asked about. The folders only at this
    /// machine.
    pub struct AtlasOverviewReply { proposals: Count, drafts: Count, plugins_waiting: Count, jobs_unread: Count, memory_indexing: bool, memory_texts: Count, memory_bytes: Count, asks_again: bool ; plugins_folder: HostPath, main_folder: HostPath }
}

// ---- the bell, questions and requests
args! {
    pub struct NoticeList { ; limit: Positive, after: NoticeId }
    pub struct NoticeMarkRead { which: OrAll<NoticesOf> }
    pub struct NoticeClear {}
    /// Everybody posts one of their own at most every 5 seconds: each plugin, each agent, and all scripts together. Without `kind`:
    /// `finished`.
    pub struct NoticePost { title: Line ; summary: Line, kind: PostedKind, session: SessionId }
    /// The user agrees, with the token that only a client gets which may ask them. What runs is the command as
    /// it was asked about, for whoever sent it.
    pub struct ConfirmAccept { ask: AskId, token: AcceptToken }
    pub struct ConfirmCancel { ask: AskId }
    /// What the user says to an agent's `ask_user`. `chosen`: the options by their places in the question, the first is 0. What they are
    /// called can be cut for whoever reads it here. With nothing of both they let the question go, and the agent is told so (`declined`).
    pub struct AskAnswer { ask: AskId ; chosen: Vec<u32>, text: Text }
    pub struct RequestCancel { request: RequestId }
    pub struct RequestOutcome { request: RequestId }
}
choice! {
    pub enum NoticeKind { Finished, Waiting, Error, Exited, Job, Service, Plugin, Agent }
    /// Those that a plugin, an agent or a script can post. The others say what Deckhand itself has seen.
    pub enum PostedKind { Finished, Waiting, Error }
}
impl From<PostedKind> for NoticeKind {
    fn from(kind: PostedKind) -> Self {
        match kind {
            PostedKind::Finished => Self::Finished,
            PostedKind::Waiting => Self::Waiting,
            PostedKind::Error => Self::Error,
        }
    }
}
wire! {
    /// Newest first, those that the caller is shown, and `unread` counts no others. `after`: there are older ones.
    pub struct NoticeListReply { unread: Count, notices: Vec<crate::view::NoticeRow> ; after: NoticeId }
    pub struct AnsweredRequest { answer: Box<super::Replied> }
    pub struct RefusedRequest { command: OrNew<super::CommandName>, refusal: Refusal }
    pub struct NoAnswer {}
}
union! {
    "state"
    /// What became of a request. Nobody repeats one on a guess: only `not_run` is safe to send again.
    pub enum RequestOutcomeReply {
        /// It was taken on and isn't over.
        Running(NoAnswer) = "running",
        /// It is done, with this answer, as far as it can be said here.
        Done(AnsweredRequest) = "done",
        Refused(RefusedRequest) = "refused",
        /// It never did anything, and never will.
        NotRun(NoAnswer) = "not_run",
        /// It may have been done: the core stopped at the wrong moment, or it is too long ago.
        Unknown(NoAnswer) = "unknown",
    }
}
impl RequestOutcomeReply {
    /// Of a request that a store of epoch `now` has nothing of.
    pub fn of_missing(request: RequestId, now: StoreEpoch) -> Self {
        if request.never_ran(now) { Self::NotRun(NoAnswer {}) } else { Self::Unknown(NoAnswer {}) }
    }
}

// ---- asking about the desk
args! {
    /// Without `select`: all of the desk in short, so of an agent not its last words, nor what its tasks printed or which are over,
    /// and of its tab not its panels, lists and texts that wait, nor what a page asks there or gave to download. A long question
    /// only begins (`shortened`). A long answer ends with a cursor for the rest, which goes on only with the same `select`. What fits
    /// that all the time is told exactly once. What began or ceased to fit meanwhile is told or not, and what has a newer number than
    /// there was at first is never told.
    pub struct StateGet { ; select: StateSelect, after: Line }
    pub struct Help { ; command: Line }

    pub struct SelectAll {}
    pub struct SelectProject { project: ProjectId }
    pub struct SelectSession { session: SessionId }
    pub struct SelectAgent { agent: crate::agent::AgentRef }
}
union! {
    "kind"
    /// What of the desk is asked for. There is no "everything".
    pub enum StateSelect {
        /// What waits for the user.
        NeedsMe(SelectAll) = "needs_me",
        Project(SelectProject) = "project",
        Session(SelectSession) = "session",
        Agent(SelectAgent) = "agent",
    }
}
wire! {
    /// The rows of the views, as this caller may see them. `asks`: what waits for the user; a plugin gets none.
    /// `machines`: the other ones. `project` and `session`: those the user has in front. `panes`: only if one session is
    /// asked for. `shortened`: a question that is only asked for with everything else is longer than it is here, and ends with
    /// `…`. Whoever asks for `needs_me`, or for its session, project or agent, gets it whole. A row that is
    /// larger than half a message comes as with everything else, too, and `shortened` says that; if it is too large even so, the
    /// command is refused (`too_large`).
    pub struct StateGetReply {
        projects: Vec<ProjectRow>, sessions: Vec<SessionRow>, tabs: Vec<TabRow>, agents: Vec<AgentRow>, asks: Vec<AskRow>, machines: Vec<MachineRow>
        ; project: ProjectId, session: SessionId, panes: SessionPanes, after: Line, shortened: bool
    }
    /// `text`: what `deckhand help` prints. `commands`: those of what was asked for that this caller may use. One command alone
    /// comes with the schemas of its arguments and its reply, and an example.
    pub struct HelpReply { text: String, commands: Vec<HelpRow> }
    /// `asks_first`: whether the user is asked before it is done. (Where work would be lost by it they are asked besides.)
    pub struct HelpRow { command: OrNew<super::CommandName>, about: String, asks_first: AsksFirst ; arguments: Typed, reply: Typed, example: Typed }
}

choice! {
    pub enum AsksFirst {
        Never,
        /// It goes by what it is about, or by a grant of the user's.
        Sometimes,
        Always,
    }
}

// ---- settings
args! {
    pub struct SettingSet { setting: Setting }
    /// From a local window gesture. The epoch of the displayed look must still be current.
    pub struct UiLookSet { reset_epoch: Count, change: LookChange }
    pub struct PanelChoice { panel: Line, source: PanelSource }
    pub struct PolicySet { change: PolicyChange, place: Place }
    /// `which`: the agents that are told, by their role.
    pub struct StandingApprovalAdd { project: ProjectId, text: Line, which: OrAll<OneRole> }
    pub struct StandingApprovalRevoke { approval: Count }
    pub struct SetupOpen { open: bool }
    pub struct SetupRefreshShellEnv {}
}

// ---- Deckhand itself
args! {
    pub struct Quit { ; stop_sessions: bool, unsaved: Vec<DocDecision> }
    pub struct TokenCopyControl {}
    pub struct UpdateCheck {}
    pub struct UpdateSkip {}
    pub struct UpdateLater {}
    pub struct UpdateDownload {}
    pub struct UpdateInstall { ; unsaved: Vec<DocDecision> }
    pub struct UpdateSetCheck { on: bool }
    /// A session holder of another build answered: stop it and its sessions, or go on without one.
    pub struct HolderReplace { stop: bool }
    /// The holder was lost: find it again, or stop what is left and start a new one.
    pub struct HolderRecover { ; stop: bool }
    pub struct HolderRestart {}
    pub struct UsageRefresh {}
    /// `status_line`: from what the harness tells its status line, for tabs that are started from now on.
    /// `background`: Deckhand asks for it now and then. What the harness has no way for is refused. What is left out
    /// stays as it is.
    pub struct UsageSetSources { harness: HarnessId ; status_line: bool, background: bool }
}
wire! {
    pub struct UsageReply { items: Vec<UsageRow> }
}

// ---- browsers and other machines
args! {
    pub struct WebSetAccess { on: bool }
    pub struct WebSetListen { at: ListenAt }
    pub struct WebPair {}
    pub struct WebDevices {}
    pub struct WebRevoke { device: DeviceId }
    pub struct MachineSetEnabled { on: bool }
    pub struct MachineSetReachable { on: bool }
    /// `target`: a name from `~/.ssh/config`, or `user@host`.
    pub struct MachinePair { target: Line ; name: Line }
    pub struct MachineUpdate { machine: MachineId ; cancel: bool }
    /// Over SSH again, when nothing else reaches it.
    pub struct MachineRepair { machine: MachineId ; cancel: bool }
    pub struct MachineRemove { machine: MachineId }
    pub struct MachineRename { machine: MachineId, name: Line }
    pub struct MachineConnect { machine: MachineId }
    /// A page that machine serves on its own 127.0.0.1.
    pub struct MachineOpenPage { machine: MachineId, port: NonZeroU16 ; path: Line }
}
one_of! {
    pub enum ListenAt {
        Address(SocketAddress) = "address",
        /// Whoever reaches this machine can ask, on the usual port.
        AllInterfaces(Yes) = "all_interfaces",
    }
}
wire! {
    pub struct WebPairReply { code: Secret, until: Wall, address: Line }
    pub struct WebDevicesReply { devices: Vec<crate::view::BrowserRow> }
    /// `tab`: where SSH asks for a password, or something else that only the user can say.
    pub struct MachineReply { machine: MachineId ; tab: TabId }
}

one_of! {
    pub enum LookChange { Theme(ThemeSource) = "theme", Layout(LayoutSource) = "layout", Panel(PanelChoice) = "panel", EmergencyReset(Yes) = "emergency_reset" }
}
