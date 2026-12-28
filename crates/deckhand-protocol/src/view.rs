//! What a client is shown: one stream of views, the same for a window, a browser, another machine and an
//! agent's chat. A client says which views it wants, gets each whole once (`view.full`), and then what moved
//! (`view.delta`).
//!
//! A view is for the client it is sent to: what that one may not see isn't there, and no field says
//! otherwise. Two types ask who they are for, so that nobody else can be sent what they hold: `AcceptToken`, the token of a
//! question, and `OnlyHere`, what only this machine's own window is told: the folder of an account, the flags of a harness,
//! which can hold a password, what that window watches, and which of those files changed.
//!
//! **Paths**, here and in every answer. One that a client sends back is a `FileArg`: at this machine the path, for a browser
//! and another machine a handle, to be sent back as it is. A `HostPath` is only for whoever is at this machine, and is left
//! out for those two. So is a path inside a text (a `problem`, a `description`, a note, what an agent said last): whoever
//! fills one for them leaves only its last part, `main.rs` of `~/app/src/main.rs`, as v1 did. A plugin runs here and is told.
//!
//! **What the user is at** is no plugin's, though it may see the rest of the view: the change they selected and its diff, what
//! they searched for, and their answer to an agent before it has it.

use std::collections::BTreeMap;

use crate::{
    activity::Exit,
    agent::{AgentRow, ContextUse, Todo, WaitsFor},
    authority::AcceptToken,
    caller::{AgentRole, Caller, Placement},
    command::{
        Command, CommandName, Wire,
        agents::{ActionItem, AskOption, HarnessRow, MailRow, OfferKind, PanelRow},
        automation::{BrokenNote, JobRow, JobSetLimits, PluginRow, PromptKind, ServiceRow},
        desk::{DetailPage, FolderKind, LeftTab, ListenAt, NoticeKind, SidebarSection, SidebarView, SortBy, WorktreeRow},
        files::{ChangeRow, CompareWith, DiskState, DockRow, EntryKind, GitState, LineEnd, RecipeRow, SelectedChange},
        library::{ManagedOnly, NativeRow, ProfileRow, ProposalRow, SkillRow, TemplateLink, TemplateRow, ToolRow},
        pages::{PageLog, PageState},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, AskId, ChangeId, ConversationId, DeviceId, DocId, DockId, DownloadId, HasIds, JobId, MachineId, NoticeId, PaneId, PluginId, ProjectId, SeeId, ServiceId, SessionId, SplitId, TabId},
    json::{self, BadJson},
    limits::{CORE_JSON, VIEWS_BYTES_MAX},
    macros::{args, choice, delta, names, union, wire},
    number::{Count, Serial},
    plugin::{PluginShown, RemoteUiApproved, StoredValue},
    policy::{Level, Policies, Policy, Preset},
    settings::{Settings, TabKind},
    stream::Streamed,
    table::{OutOfStep, Part, Table, whole},
    text::{AccountName, FileArg, HarnessId, HostPath, Line, Text, Wall},
    version::OrNew,
    which::{Place, ToolPlace},
};

wire! {
    /// Which state a view shows: the core's run, and a number that goes up with each change sent on this link.
    /// A result names the one it needs, and nobody is given the result before they have it.
    /// `epoch` goes up with every start of the core, but for one case: `message`, 9. (It is first, since it counts first.)
    #[derive(Copy, Eq, PartialOrd, Ord, Hash)]
    pub struct ViewRev { epoch: Serial, rev: Count }
}

impl ViewRev {
    /// Whether somebody who has this has seen what a result that needs `needed` speaks of, both of one link. (With the first
    /// whole view of a new link nothing has to be compared: `message`, 9.)
    pub fn covers(self, needed: Self) -> bool {
        self >= needed
    }
}

macro_rules! views {
    ($( #[doc = $about:literal] $field:ident $v:ident $name:tt: $t:ty; )*) => {
        names! {
            pub enum ViewName { $( #[doc = $about] $v = $name ),* }
        }
        impl ViewName {
            /// What it shows, in one sentence.
            pub const fn about(self) -> &'static str {
                match self { $( Self::$v => $about ),* }
            }
        }
        /// Does the same thing for every view, with its type.
        pub trait EachView {
            fn visit<T: Wire>(&mut self, view: ViewName);
        }
        pub fn each_view(visitor: &mut impl EachView) {
            $( visitor.visit::<$t>(ViewName::$v); )*
        }
        wire! {
            /// The views a client has. One it didn't ask for, or may not see, is left out.
            #[derive(Default)]
            pub struct Views { ; $( #[doc = $about] $field: $t ),* }
        }
        delta! {
            /// What moved in them.
            #[derive(Default)]
            pub struct ViewsDelta { $( #[doc = $about] $field: <$t as Part>::Delta ),* }
        }

        impl Views {
            /// Which there are.
            pub fn there(&self) -> Vec<ViewName> {
                [$( self.$field.is_some().then_some(ViewName::$v) ),*].into_iter().flatten().collect()
            }
            /// Moves one view to others, if it is there.
            pub fn take(&mut self, view: ViewName, to: &mut Self) {
                match view { $( ViewName::$v => to.$field = self.$field.take().or_else(|| to.$field.take()), )* }
            }
            /// What turns these into `new`. `None` if nothing moved.
            ///
            /// Which views there are is settled when a client subscribes, and `new` has the same ones.
            pub fn diff(&self, new: &Self) -> Option<ViewsDelta> {
                let delta = ViewsDelta { $(
                    $field: match (&self.$field, &new.$field) {
                        (Some(old), Some(new)) => old.diff(new),
                        (None, None) => None,
                        _ => panic!(concat!("the view ", $name, " came or went without a new subscription")),
                    },
                )* };
                (delta != ViewsDelta::default()).then_some(delta)
            }
            fn apply(&mut self, delta: ViewsDelta) -> Result<(), OutOfStep> {
                $( if delta.$field.is_some() && self.$field.is_none() { return Err(OutOfStep) } )*
                $( if let (Some(view), Some(delta)) = (&mut self.$field, delta.$field) { view.apply(delta)?; } )*
                Ok(())
            }
        }
        #[cfg(test)]
        impl Views {
            /// Other values for the views these have.
            pub(crate) fn another(&self, from: &mut crate::sample::Source) -> Self {
                Self { $( $field: self.$field.as_ref().map(|_| crate::sample::Sample::sample(from)), )* }
            }
            /// Made-up ones of these views.
            pub(crate) fn of(views: &[ViewName], from: &mut crate::sample::Source) -> Self {
                Self { $( $field: views.contains(&ViewName::$v).then(|| crate::sample::Sample::sample(from)), )* }
            }
        }
    };
}

views! {
    // What is on the desk
    #[doc = "The projects."]
    projects Projects "projects": Table<ProjectId, ProjectRow>;
    #[doc = "The open sessions."]
    sessions Sessions "sessions": Table<SessionId, SessionRow>;
    #[doc = "Their tabs."]
    tabs Tabs "tabs": Table<TabId, TabRow>;
    #[doc = "How each session's tabs are laid out."]
    panes Panes "panes": Table<SessionId, SessionPanes>;
    #[doc = "Every agent, in a tab or not."]
    agents Agents "agents": Table<AgentId, AgentRow>;
    #[doc = "Conversations that aren't open, of every account. No plugin gets this."]
    history History "history": Table<ConversationId, ConversationRow>;
    #[doc = "Open documents. Their text comes with `doc.open`."]
    docs Docs "docs": Table<DocId, DocRow>;
    #[doc = "Texts that weren't saved when Deckhand ended, for `doc.recover`."]
    recoverable Recoverable "recoverable": Table<String, RecoverableRow>;
    #[doc = "The conversations of agents without a terminal, each by the items' places in it."]
    chat Chat "chat": Table<AgentId, Table<Serial, ChatItem>>;
    #[doc = "What can be started, and with which account and model it would be."]
    start Start "start": StartView;

    // What waits for the user
    #[doc = "What the user is asked."]
    confirmations Confirmations "confirmations": Table<AskId, AskRow>;
    #[doc = "What needs the user, in the order to look at it."]
    attention Attention "attention": AttentionView;
    #[doc = "The bell."]
    notifications Notifications "notifications": NotificationsView;

    // The parts of Deckhand
    #[doc = "The machines, the Dry Docks and the folders opened last."]
    workspaces Workspaces "workspaces": WorkspacesView;
    #[doc = "The checkout this client looks at: its files, changes and what was searched."]
    file_tree FileTree "file_tree": FileTreeView;
    #[doc = "The jobs."]
    jobs Jobs "jobs": JobsView;
    #[doc = "The services."]
    services Services "services": Table<ServiceId, ServiceRow>;
    #[doc = "The plugins, with what each shows and stores. No agent gets this."]
    plugins Plugins "plugins": Table<PluginId, PluginView>;
    #[doc = "Atlas, and the changes that agents propose."]
    atlas Atlas "atlas": AtlasView;
    #[doc = "Skills, agent profiles and what harnesses keep themselves. No plugin gets this."]
    library Library "library": LibraryView;
    #[doc = "The harnesses and the tools their agents have."]
    tools Tools "tools": ToolsView;
    #[doc = "What the accounts used, and how much is left."]
    usage Usage "usage": UsageView;
    #[doc = "The settings."]
    settings Settings "settings": SettingsView;
    #[doc = "How Deckhand itself is, and what changed for the harnesses since their agents started."]
    status Status "status": StatusView;

    // This client's own
    #[doc = "What this client has selected."]
    desk Desk "desk": DeskView;
    #[doc = "How this client's window is arranged."]
    navigation Navigation "navigation": NavigationView;
    #[doc = "Who this client is to the core."]
    client Client "client": ClientView;
    #[doc = "What this client may do now."]
    actions Actions "actions": ActionsView;
}

/// What another machine is sent of this one, by the one selector `mirror`.
pub const MIRROR: &[ViewName] = &[
    ViewName::Projects,
    ViewName::Sessions,
    ViewName::Tabs,
    ViewName::Panes,
    ViewName::Agents,
    ViewName::History,
    ViewName::Start,
    ViewName::Confirmations,
    ViewName::Notifications,
    ViewName::Jobs,
    ViewName::Services,
    ViewName::Plugins,
];

impl ViewName {
    /// Whether a plugin may see it, if it may read what the desk shows at all. Not what other plugins store, nor questions
    /// to the user, nor the conversations there were or what is said in one, nor the texts agents are instructed by.
    pub fn is_for_plugins(self) -> bool {
        match self {
            Self::Projects | Self::Sessions | Self::Tabs | Self::Panes | Self::Agents | Self::Docs | Self::Start => true,
            Self::Attention | Self::Notifications | Self::Workspaces | Self::FileTree | Self::Jobs | Self::Services | Self::Atlas | Self::Tools => true,
            Self::Usage | Self::Settings | Self::Status | Self::Desk | Self::Navigation | Self::Client | Self::Actions => true,
            Self::History | Self::Chat | Self::Recoverable | Self::Confirmations | Self::Plugins | Self::Library => false,
        }
    }
}

args! {
    pub struct OneView { view: ViewName }
    pub struct TheMirror {}
    /// One agent's chat, instead of every chat in `ViewName::Chat`.
    pub struct AgentChat { agent: AgentId }
}
union! {
    "kind"
    /// What a client subscribes to.
    pub enum Selector {
        View(OneView) = "view",
        /// Everything one machine shows another: `MIRROR`.
        Mirror(TheMirror) = "mirror",
        /// One agent's entry in the `chat` view.
        Chat(AgentChat) = "chat",
    }
}

wire! {
    /// Everything that was asked for, whole. It takes the place of all the client had.
    pub struct ViewFull { at: ViewRev, views: Views }
    /// The same, when it is too large for one message: the JSON of `Views` comes in pieces (`stream`), and counts
    /// only when all of it is there (`Replica::large`). No other view is sent in between. Instead of a delta
    /// that is too large, too.
    pub struct ViewLarge { at: ViewRev, views: Streamed }
    /// What moved since `after`, which is the last revision sent on this link.
    pub struct ViewDelta { after: Count, at: ViewRev, moved: ViewsDelta }
}

/// A client's copy of the views, kept up to date from what the core sends.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Replica {
    at: Option<ViewRev>,
    views: Views,
}

impl Replica {
    pub fn views(&self) -> &Views {
        &self.views
    }
    /// Whether a result that needs `needed` may be shown now. This compares, and so it is about results of the same link. One
    /// that was held back on an earlier link is shown with the first whole view of the next, whatever this says
    /// (`message`, 9).
    pub fn covers(&self, needed: ViewRev) -> bool {
        self.at.is_some_and(|at| at.covers(needed))
    }
    pub fn full(&mut self, full: ViewFull) {
        *self = Self { at: Some(full.at), views: full.views };
    }
    /// Everything, from the bytes that came for a `view.large`.
    pub fn large(&mut self, at: ViewRev, views: &[u8]) -> Result<(), BadJson> {
        if views.len() as u64 > VIEWS_BYTES_MAX {
            return Err(BadJson(format!("the views are {} bytes, and may have {VIEWS_BYTES_MAX}", views.len())));
        }
        self.full(ViewFull { at, views: json::read(views, CORE_JSON)? });
        Ok(())
    }
    /// After an error it holds nothing, and covers nothing, until the next `view.full`: half a change is
    /// never shown.
    pub fn delta(&mut self, delta: ViewDelta) -> Result<(), OutOfStep> {
        let next = self.at.is_some_and(|at| at.epoch == delta.at.epoch && at.rev == delta.after && delta.at.rev > at.rev);
        let taken = if next { self.views.apply(delta.moved) } else { Err(OutOfStep) };
        match taken {
            Ok(()) => self.at = Some(delta.at),
            Err(OutOfStep) => *self = Self::default(),
        }
        taken
    }
}

whole! {
    ProjectRow, SessionRow, TabRow, SessionPanes, AgentRow, ConversationRow, DocRow, RecoverableRow, ChatItem, StartView, AskRow, AttentionView, NotificationsView, WorkspacesView, FileTreeView,
    JobsView, ServiceRow, PluginRow, PluginShown, StoredValue, AtlasView, LibraryView, ToolsView, UsageView, SettingsView, StatusView, DeskView, NavigationView, ClientView, ActionsView,
}

choice! {
    /// What a name in a file's outline is.
    pub enum SymbolKind { Function, Method, Struct, Type, Class, Interface, Enum, Constant, Module, Heading, Key }
    /// The dot of a tab, as it is drawn. One function in the core decides it. That of a session or a project is the strongest
    /// of its tabs', in this order. (For what needs the user first, `view.attention` has the order.)
    ///
    /// `unseen` stays beside it, since an error or a question can be unseen, too.
    pub enum Mark {
        /// Waits for the user's yes, or at a question of its own.
        Waiting,
        /// It stopped with an error.
        Error,
        /// It has ended what it did, or the user marked it as unread, and nobody has looked yet.
        Unseen,
        /// It ended its turn with a question, or has an action item open.
        Question,
        Working,
        Exited,
        /// Nothing of all that. So is one that said it is done (`TabReport.state`), once it was seen.
        Quiet,
    }
    /// What a program in a tab says it is at.
    pub enum ReportedState {
        Idle, Working, Waiting, Done,
        /// It stopped with an error.
        Error,
    }
    /// What a shell is at. One function in the core decides it.
    pub enum ShellState {
        /// Its tab is there again after a restart, and it starts when it is shown.
        NotStarted,
        Starting,
        /// Only on evidence.
        AtPrompt,
        Running,
        Unknown,
        Exited,
    }
    /// Why a text for an agent isn't given to it now.
    pub enum HeldWhy {
        NotRunning, Starting,
        /// Another one is on its way.
        Sending,
        Working,
        /// Its own screen asks the user something.
        WaitingForUser,
        /// The user has begun to type there.
        UserTyping,
        /// Its program takes no pasted text now.
        NoPaste,
        /// Nobody can tell what it does.
        Unknown,
        /// Its account has nothing left until later.
        Parked,
        /// Something that was sent there may stand in its line still. That is the first of them (`HeldText.maybe_there`), or no turn has
        /// begun since the last one was sent off, by the user or by Deckhand.
        MaybeThere,
    }
    /// How far an agent is with something it needs.
    pub enum NeedState {
        Open,
        /// The user chose it, and it comes when the agent is idle.
        Queued,
        Doing,
        /// Deckhand can't do it, since this agent never told it of itself, so the user does.
        ByHand,
    }
}

wire! {
    /// `repository`: its folder is one of git's. `group`: the folders between the one it is listed under and its own,
    /// with `/`. `pinned`: its place among the pinned ones, from 0. `elsewhere`: projects of the same folder name on machines
    /// that are online, for a new session or a copy of a conversation. `launch_revision`: of one on another machine, for
    /// `agent.start`: which run of its core and which folder it was shown for.
    pub struct ProjectRow {
        project: ProjectId, name: Line, folder: FileArg, repository: bool, mark: Mark, unseen: bool, missing: bool, temporary: bool, hidden: bool
        ; pinned: u32, parent: ProjectId, group: Line, branch: Line, used: Wall, created: Wall, dock: DockId, linked: Vec<ProjectId>, elsewhere: Vec<ProjectId>, launch_revision: Line
    }
    /// Without a project: a chat, or a folder that was opened by itself, if there are only files in it. `missing`: its conversation or its folder was there and is gone, so nothing can be
    /// opened in it. One whose conversation was never written isn't missing: `on_disk` says whether it was, so that its file
    /// can be shown. `pinned`: its place among the pinned ones, from 0, those of `history` counted, too. `main`: the
    /// tab that stays first and closes only with the session; there is none where only files are.
    pub struct SessionRow {
        session: SessionId, title: Line, mark: Mark, unseen: bool, placement: Placement, missing: bool, hidden: bool, tabs: Vec<TabId>, created: Wall, unsent_comments: u32
        ; pinned: u32, project: ProjectId, main: TabId, active: TabId, conversation: ConversationId, on_disk: bool, folder: FileArg, used: Wall
    }
    /// `gone`: its file isn't there any more. `pinned`: as in `SessionRow`.
    pub struct ConversationRow { conversation: ConversationId, harness: HarnessId, title: Line, changed: Wall, hidden: bool, gone: bool ; pinned: u32, created: Wall, project: ProjectId, folder: FileArg, account: AccountName, model: Line }
    /// `pinned`: one of Atlas's own, which can't be closed.
    pub struct TabRow { tab: TabId, session: SessionId, title: Line, mark: Mark, unseen: bool, placement: Placement, preview: bool, pinned: bool, shows: TabShows ; opened_by: AgentId, opened_by_plugin: PluginId, report: TabReport }
    /// What the program in a tab said of itself, by OSC 7501. It is gone with the program. `waits_for`: if it is `waiting`
    /// and said for what.
    pub struct TabReport { state: ReportedState, by: Line, at: Wall ; waits_for: WaitsFor, message: Line, per_cent: u8 }

    pub struct ShellTab { state: ShellState ; folder: FileArg, program: Line, exit: Exit }
    /// `held_why`: what the texts in `held` wait for, and one that came now would. `held_revision`: of that list, for `agent.held`.
    /// `needs`: which of its harness's offers (`HarnessOffer`) are for it, and one without `offer` that waits until it is idle because
    /// somebody said so. An `agent` that isn't in `view.agents` yet is starting. `action_items`: those that are open, and the answers
    /// that it doesn't have yet.
    pub struct AgentTab { agent: AgentId ; needs: Vec<AgentNeed>, held: Vec<HeldText>, held_why: HeldWhy, held_revision: Count, panels: Vec<AgentPanel>, action_items: Vec<ActionItem>, todos: Vec<Todo>, banner: Banner, waiting_mail: Vec<MailRow> }
    /// `compared_with`: what a `diff` compares the text with.
    pub struct DocTab { view: DocView, path: FileArg ; doc: DocId, compared_with: CompareWith }
    pub struct ChangesTab { root: FileArg }
    /// `folder`: where it was started, since the window starts it there again.
    pub struct AppTab { state: AppState, argv: Vec<String> ; folder: FileArg, message: Line, inspected: bool, exit: Exit }
    /// One of Atlas's own pages. Each has a tab in Atlas's session that stays.
    pub struct AtlasTab { page: AtlasPage }
    /// `maybe_there`: it was typed there, and nobody knows whether its agent has it: it can still stand in the line. It isn't sent
    /// again unless the user says so.
    pub struct HeldText { text: Text, at: Wall, from: Caller, maybe_there: bool }
    /// `rev`: goes up with each change of it. `panel.action` says which one the user saw.
    pub struct AgentPanel { panel: Line, title: Line, rev: Count, rows: Vec<PanelRow> }
    /// What is wrong with this agent alone, one at a time: what keeps it from working comes first.
    /// `revision`: present when the user can dismiss this banner.
    pub struct Banner { kind: BannerKind, text: Line ; until: Wall, revision: Serial }
    /// `restart`: only `agent.restart` helps, else `agent.reload` is enough. That is each agent's own: after an update of
    /// Deckhand one can read its new part, and another was started with the old one's folder. `runs`: the version of the
    /// harness it is.
    pub struct AgentNeed { restart: bool, state: NeedState ; offer: OfferKind, runs: Line }
}
args! {
    /// The window says it of a page in `tab.report`, and the core everybody else. `doing`: what the agent does there,
    /// while it does it. `recording`: which of its logs are kept now.
    pub struct BrowserTab {
        url: String, loading: bool, page: PageState, private_page: bool, per_cent_zoom: u16
        ; error: Line, can_go_back: bool, can_go_forward: bool, downloads: Vec<DownloadRow>, agent: AgentId, doing: Line, taken_over: bool, asks: PageAsks, popup: BlockedPopup, popups_blocked: u32, find: PageFind, devtools: bool, recording: Vec<PageLog>
    }
    /// `path`: where it is saved. The core says it to the user here, and to an agent that may use the tab.
    pub struct DownloadRow { download: DownloadId, name: Line, received: Count, done: bool ; path: HostPath, total: Count, failed: Line, asks_first: bool }
    pub struct PageFind { text: Line, matches: u32, active: u32 }
    /// `ask`: each question gets one of its own, at random, from the window that has the page. The answer names it, so
    /// that it never goes to a question that came after. `origin`: whose page asks.
    pub struct PageDialog { ask: AskId, kind: DialogKind, message: Text, origin: Line }
    pub struct PagePermission { ask: AskId, what: Vec<Line>, origin: Line }
    pub struct AgentUpload { ask: AskId, files: Vec<FileArg>, by: Line, origin: Line }
    /// The last one, which can still be opened.
    pub struct BlockedPopup { ask: AskId, url: String }
}
impl BrowserTab {
    /// Whether the page still waits for this `browser.answer_…`. One for an earlier question is refused as gone.
    pub fn awaits(&self, answer: &Command) -> Result<(), Refusal> {
        let waits = match (answer, &self.asks) {
            (Command::BrowserAnswerDialog(answer), Some(PageAsks::Dialog(asked))) => answer.ask == asked.ask,
            (Command::BrowserAnswerPermission(answer), Some(PageAsks::Permission(asked))) => answer.ask == asked.ask,
            (Command::BrowserAnswerUpload(answer), Some(PageAsks::Upload(asked))) => answer.ask == asked.ask,
            (Command::BrowserAnswerPopup(answer), _) => self.popup.as_ref().is_some_and(|asked| answer.ask == asked.ask),
            _ => false,
        };
        if waits { Ok(()) } else { Err(Refusal::new(ErrorCode::Gone, "The page doesn't ask that any more.")) }
    }
}
choice! {
    pub enum DialogKind { Alert, Confirm, Prompt, BeforeUnload }
    pub enum DocView { Editor, Page, Image, Diff }
    /// Atlas's chat is a tab of its agent.
    pub enum AtlasPage { Inbox, Memory, Log }
    pub enum AppState {
        Starting,
        Running,
        /// No new picture for a while, but it still answers.
        Stalled,
        NotResponding,
        Exited,
        FailedToStart,
    }
    pub enum BannerKind {
        /// It couldn't be started, and isn't tried again by itself. The text says why.
        NotStarted,
        /// Its version is too old for Deckhand. `view.start` has what installs a newer one.
        TooOld,
        /// Its account is at its limit, `until` then.
        Quota,
        SignedOut,
        /// Its hooks don't run, so nothing is heard of it: the settings can turn them off.
        Silent,
    }
}
union! {
    "asks"
    /// What a page waits for the user to answer.
    pub enum PageAsks {
        Dialog(PageDialog) = "dialog",
        Permission(PagePermission) = "permission",
        Upload(AgentUpload) = "upload",
    }
    "kind"
    /// What is in a tab.
    pub enum TabShows {
        Shell(ShellTab) = "shell",
        Agent(AgentTab) = "agent",
        Doc(DocTab) = "doc",
        Changes(ChangesTab) = "changes",
        Browser(BrowserTab) = "browser",
        App(AppTab) = "app",
        Atlas(AtlasTab) = "atlas",
    }
}

impl TabShows {
    /// Its kind, as the settings name it. Those of Atlas have none: they can't be closed.
    pub fn kind(&self) -> Option<TabKind> {
        Some(match self {
            Self::Shell(_) => TabKind::Shell,
            Self::Agent(_) => TabKind::Agent,
            Self::Doc(doc) => match doc.view {
                DocView::Editor => TabKind::Editor,
                DocView::Page => TabKind::Markdown,
                DocView::Image => TabKind::Image,
                DocView::Diff => TabKind::Diff,
            },
            Self::Changes(_) => TabKind::Changes,
            Self::Browser(_) => TabKind::Browser,
            Self::App(_) => TabKind::App,
            Self::Atlas(_) => return None,
        })
    }
}

wire! {
    /// Where its tabs are. `files`: those that show files and changes have panes of their own, once there are any.
    /// The user sees the ones that the session's active tab is in.
    pub struct SessionPanes { main: PaneLayout ; files: PaneLayout }
    /// A tree as a list, however deep it is: each node names the split it is in, and comes after it. Of the two in
    /// a split the first comes first. `check` says whether it is one.
    pub struct PaneLayout { nodes: Vec<PaneNode>, focused: PaneId ; zoomed: PaneId }
    pub struct PaneLeaf { pane: PaneId, tabs: Vec<TabId> ; within: SplitId, active: TabId }
    /// `per_mille`: the first one's share.
    pub struct PaneSplitNode { split: SplitId, side_by_side: bool, per_mille: u16 ; within: SplitId }
}
union! {
    "kind"
    pub enum PaneNode {
        Pane(PaneLeaf) = "pane",
        Split(PaneSplitNode) = "split",
    }
}

impl SessionPanes {
    /// Both are trees, and nothing is in both.
    pub fn check(&self) -> Result<(), &'static str> {
        self.main.check()?;
        let Some(files) = &self.files else { return Ok(()) };
        files.check()?;
        let main = &self.main.nodes;
        let twice = files.nodes.iter().any(|node| match node {
            PaneNode::Pane(leaf) => main.iter().any(|other| matches!(other, PaneNode::Pane(other) if other.pane == leaf.pane || other.tabs.iter().any(|tab| leaf.tabs.contains(tab)))),
            PaneNode::Split(split) => main.iter().any(|other| matches!(other, PaneNode::Split(other) if other.split == split.split)),
        });
        if twice { Err("a pane, tab or split is among the files and the others") } else { Ok(()) }
    }
}

impl PaneLayout {
    /// One node is in nothing, every split has its two, and what is focused or zoomed is there.
    pub fn check(&self) -> Result<(), &'static str> {
        let mut room = BTreeMap::new();
        let mut panes = vec![];
        for (i, node) in self.nodes.iter().enumerate() {
            let within = match node {
                PaneNode::Pane(leaf) => leaf.within,
                PaneNode::Split(split) => split.within,
            };
            match within.map(|split| room.get_mut(&split)) {
                None if i == 0 => {}
                Some(Some(free)) if *free > 0 => *free -= 1,
                _ => return Err("a node is in no split before it that has room"),
            }
            match node {
                PaneNode::Pane(leaf) if panes.contains(&leaf.pane) => return Err("a pane is there twice"),
                PaneNode::Pane(leaf) => panes.push(leaf.pane),
                PaneNode::Split(split) if room.insert(split.split, 2).is_some() => return Err("a split is there twice"),
                PaneNode::Split(_) => {}
            }
        }
        if panes.is_empty() || room.values().any(|free| *free > 0) {
            return Err("a split lacks one of its two");
        }
        if self.zoomed.iter().chain([&self.focused]).all(|pane| panes.contains(pane)) { Ok(()) } else { Err("a pane that isn't there is focused or zoomed") }
    }
}

wire! {
    /// `saved`: `command::files::unsaved` says whether it has unsaved text. `recovery`: whether that would survive a crash.
    /// `checkout`: where its file is, if not in the project's own.
    pub struct DocRow { doc: DocId, path: FileArg, rev: Count, disk: DiskState, line_end: LineEnd, readonly: bool, tabs: Vec<TabId>, recovery: Recovery ; saved: Count, language: Line, checkout: FileArg }
    /// `diverged`: the file isn't what the text was made from any more. `drawn`: it is one of the window's own
    /// panels, which isn't used before it is saved.
    pub struct RecoverableRow { path: FileArg, rev: Count, at: Wall, bytes: Count, diverged: bool, missing: bool, drawn: bool }

    pub struct ChatItem { at: Wall, said: ChatSaid }
    pub struct ChatText { text: String ; unfinished: bool }
    pub struct ChatTool { name: Line, title: Line, running: bool ; failed: bool, input: String, output: String }
    pub struct ChatPlan { todos: Vec<Todo> }
}
choice! {
    pub enum Recovery {
        Kept,
        /// It may hold a password or key.
        Sensitive,
        TooLarge, ReadOnly,
        /// The room for all such texts is used up.
        NoRoom,
    }
}
union! {
    "kind"
    pub enum ChatSaid {
        User(ChatText) = "user",
        Agent(ChatText) = "agent",
        Thinking(ChatText) = "thinking",
        Tool(ChatTool) = "tool",
        Plan(ChatPlan) = "plan",
        /// From Deckhand: a compaction, another model, why it stopped.
        Note(ChatText) = "note",
    }
}

// ---- what can be started
wire! {
    /// `last`: what the user started last, to be offered first.
    pub struct StartView { everywhere: Vec<StartRow>, projects: Vec<ProjectStart> ; machines: Vec<MachineStart>, last: HarnessId, installer: OnlyHere<Installer> }
    /// The terminal of the last install, including its output until dismissed.
    pub struct Installer { harness: HarnessId, tab: TabId }
    /// Where a project chose otherwise.
    pub struct ProjectStart { project: ProjectId, rows: Vec<StartRow> }
    pub struct MachineStart { machine: MachineId, rows: Vec<StartRow> }
    /// `needs`: what is missing before it can start. `install`: what `agent.install` would do.
    pub struct StartRow { harness: HarnessId, name: Line, state: StartState ; account: AccountName, accounts: Vec<AccountName>, model: Line, needs: Line, skips_permissions: bool, install: InstallOffer }
    /// `update`: it is there, and gets a newer version. `runs_here`: otherwise the user runs the command.
    /// `item` names the checklist entry; `target` identifies the exact copy and installer the window was shown.
    pub struct InstallOffer { item: Line, target: Line, command: Line, update: bool, runs_here: bool ; copy: OnlyHere<HostPath> }
}
choice! {
    pub enum StartState {
        Ready,
        /// Deckhand still looks for it.
        Looking,
        Missing,
        TooOld,
    }
}

// ---- what waits for the user
wire! {
    pub struct AskRow { ask: AskId, by: Caller, at: Wall, asked: Asked ; until: Wall, project: ProjectId, session: SessionId, tab: TabId }
    /// What its reader may answer: whoever has the token may say yes, and it is there only for them. `may_cancel`: they may
    /// say no. Neither: it is the user's to answer, somewhere else.
    pub struct AskedToConfirm { command: OrNew<CommandName>, summary: Text, may_cancel: bool ; token: AcceptToken, detail: Text }
    pub struct AskedByAgent { question: Text, options: Vec<AskOption>, several: bool, free_text: bool }
    /// It stands in the agent's own terminal, and is answered there.
    pub struct AskedInTerminal { question: Line }
    pub struct AskedByPlugin { plugin: PluginId, question: Line, wants: PromptKind ; placeholder: Line, items: Vec<Line> }

    /// `proposals`: everything that waits in Atlas's inbox: proposals, skills that are drafts or whose files aren't trusted
    /// yet, changes to a harness's own files, and plugins to look through.
    pub struct AttentionView { rows: Vec<AttentionRow>, proposals: u32, mail: u32 }
    pub struct AttentionRow { mark: Mark, unseen: bool, title: Line, at: Wall ; ask: AskId, session: SessionId, tab: TabId, job: JobId, service: ServiceId }
    pub struct NotificationsView { unread: Count, rows: Vec<NoticeRow> }
    /// `ended`: how the job did that it is about. `conversation`: to open it when its session isn't. `project`: where it
    /// was, also when that session is gone; without one it was a chat. `harness`: of an agent that couldn't be started, so
    /// that its settings can be opened. `by`: the plugin, agent or script that posted it. Without one it is Deckhand's own.
    pub struct NoticeRow { notice: NoticeId, kind: NoticeKind, title: Line, at: Wall, read: bool ; by: Caller, summary: Line, session: SessionId, conversation: ConversationId, tab: TabId, job: JobId, ended: JobEnd, service: ServiceId, plugin: PluginId, project: ProjectId, harness: HarnessId }
}
union! {
    "kind"
    pub enum Asked {
        /// May it? `confirm.accept` or `confirm.cancel`.
        Confirm(AskedToConfirm) = "confirm",
        /// An agent's `ask_user`: `ask.answer`.
        Question(AskedByAgent) = "question",
        Terminal(AskedInTerminal) = "terminal",
        /// `plugin.prompt_reply`.
        Plugin(AskedByPlugin) = "plugin",
    }
}
choice! {
    pub enum JobEnd { Finished, NeedsUser, Failed }
}

// ---- the parts of Deckhand
wire! {
    /// `order`: how the projects are sorted, those of every machine.
    pub struct WorkspacesView { here: MachineRow, machines: Vec<MachineRow>, order: Vec<ProjectId>, recent: Vec<RecentFolder>, docks: Vec<DockRow>, recipes: Vec<RecipeRow> }
    /// `name`: what to call it, since a browser is given no path.
    pub struct RecentFolder { folder: FileArg, name: Line, missing: bool }
    /// Of another machine's words only what was cleaned. `core`: which run of its core is linked, for `conversation.resume_copy`.
    /// `address`: as the user added it, and `said`: what `ssh` said when `problem` came up. Both only at this machine.
    /// `can_update`: there is a newer Deckhand for it. `false`: this one didn't install the one there, so its user has to.
    pub struct MachineRow {
        machine: MachineId, name: Line, state: MachineState, os: Line, arch: Line
        ; version: Line, problem: Line, said: Text, address: Line, doing: Line, core: Line, can_update: bool, starts_at_login: bool, seen: Wall
    }
    /// `selected`, `diff`, `search`: not for a plugin. `root` is one of `checkouts`, or a folder in one, which can't be
    /// changed for another. A checkout that is missing, bare or a place of secrets isn't there for a browser. `problem`: why
    /// git doesn't say what changed, and `loading`: it is being asked. `outline`: of the file in the active tab, if it is one of this machine's.
    pub struct FileTreeView {
        root: FileArg, checkouts: Vec<WorktreeRow>, expanded: Vec<FileArg>, hide_ignored: bool, filter: Line, page: u32, tree: FileRows, changes: Vec<ChangeRow>, loading: bool, outline: Vec<Symbol>
        ; default_branch: Line, problem: Line, selected: SelectedChange, diff: DiffView, search: SearchView
    }
    /// What this client's tree shows: the rows of `page`, 200 of them, from the first of `pages`. With a `filter` those are the files that
    /// fit it, the best first, each at depth 0 and with its way from `root` as its name. `loading`: more is being read. `more` and `problem`: of the folder at `root`, or what the filter found besides.
    pub struct FileRows { rows: Vec<FileRow>, pages: u32, loading: bool ; more: Count, problem: Line }
    /// `depth`: 0 is in `root`. `more`: so many in this open folder aren't shown. `problem`: why it can't be read. Without a `path` its
    /// name isn't text, so nobody can name it: it is only shown.
    pub struct FileRow { name: String, kind: EntryKind, depth: u32, expanded: bool ; path: FileArg, git: GitState, more: Count, problem: Line }
    /// `line`: where it begins, from 1. `depth`: how deep it is inside others; 0 is the top.
    pub struct Symbol { name: Line, kind: SymbolKind, line: u32, depth: u32 }
    /// `note`: why it isn't all of it.
    pub struct DiffView { text: String, loading: bool ; note: Line }
    /// The lines that have this text as it is written. It ends at 200 of them. `more`: at least so many others.
    /// `loading`: it goes on, and more can come. `problem`: why there can be some that nobody saw.
    pub struct SearchView { text: Text, loading: bool, hits: Vec<SearchHit>, more: Count ; problem: Line }
    pub struct SearchHit { path: String, line: u32, text: String }

    pub struct JobsView { jobs: Vec<JobRow>, broken: Vec<BrokenNote>, paused: bool, unread: Count, limits: JobSetLimits ; no_folder: bool, limit_reached: bool }
    /// `unread`: turns of its chat that ended while nobody looked. `last_change`: the newest in the ledger, also one of a
    /// note or a backup. When it moves, `ledger.list`, `memory.search` and `library.adoptions` have something new. `notes_problem`:
    /// what is wrong with its notes, and `proposals_problem`: why the proposals can't be read.
    pub struct AtlasView {
        name: Line, open: bool, mark: Mark, unread: Count, proposals: Vec<ProposalRow>, memory_indexing: bool
        ; agent: AgentId, session: SessionId, tab: TabId, model: Line, thinking: Line, last_change: ChangeId, notes_problem: Line, proposals_problem: Line
    }
    /// `as_of`: when the files were last read. There is none until they were once. `refreshing`: they are being read again, and this is how it
    /// was before. `problem`: why not all of them could be read.
    pub struct LibraryView { skills: Vec<SkillRow>, profiles: Vec<ProfileRow>, native: Vec<NativeRow>, refreshing: bool ; as_of: Wall, problem: Line }
    /// `tools`, `managed_only`, `instruction_files`: as they are in `place`, that of the session this client looks at, or
    /// the default without one. How a tool is in every place, `library.tools` says. `problem`: why the tools can't be read,
    /// and `templates_problem` the same of the templates.
    pub struct ToolsView {
        place: ToolPlace, harnesses: Vec<HarnessRow>, tools: Vec<ToolRow>, managed_only: ManagedOnly, instruction_files: Vec<InstructionFile>, templates: Vec<TemplateRow>, links: Vec<TemplateLink>
        ; problem: Line, templates_problem: Line
    }
    /// The project's own `AGENTS.md` or `CLAUDE.md`. `path`: where it is, or would be if it isn't there yet. `why_not`: this
    /// client can't open or make it.
    pub struct InstructionFile { name: Line, there: bool ; path: FileArg, why_not: Line }

    /// `roles`: what subagents and the others used, on every account.
    pub struct UsageView { rows: Vec<UsageRow>, roles: Vec<RoleUsage> }
    /// One account. `refreshing`: it is being read now. `limit_reached`: the harness says so, whatever `limits` are.
    /// `at`: when it was last read. `problem`: why the last try failed; what was read before is still here.
    /// `provider`: which one, for a harness that has several. `credits`: what is left of them, or what was spent
    /// besides the plan, in the harness's words.
    pub struct UsageRow {
        harness: HarnessId, state: UsageState, refreshing: bool, limit_reached: bool
        ; at: Wall, account: AccountName, provider: Line, plan: Line, limits: Vec<UsageLimit>, credits: Line, today: UsageSum, week: UsageSum, month: UsageSum, models: Vec<ModelUsage>, context: ContextUse, problem: Line
    }
    pub struct NothingMore {}
    pub struct NoPlanLimits { paid_by: PaidBy }
    /// Without `percent` the harness didn't say how much of it is used. `minutes`: how long it runs, like five hours or a
    /// week. Once `resets` has passed and `at` is older, nobody knows any more, and a client says so.
    pub struct UsageLimit { name: Line ; percent: f64, resets: Wall, minutes: u32 }
    pub struct UsageSum { tokens: Count, turns: Count, usd: f64 }
    pub struct ModelUsage { model: Line, today: ModelSum, week: ModelSum, month: ModelSum }
    pub struct ModelSum { tokens: Count, usd: f64 }
    /// Without `role`: the agents that aren't subagents. `average_ms`: how long one run takes, if there was one.
    pub struct RoleUsage { today: RoleSum, week: RoleSum, month: RoleSum ; role: Line, average_ms: Count }
    pub struct RoleSum { runs: Count, tokens: Count, usd: f64 }

    /// `setup_done`: the user has seen Setup, so it doesn't open by itself. `choices_problem`: why the projects' choices
    /// can't be read. The defaults hold for them then, and `agent.configure_reset` starts over.
    pub struct SettingsView {
        settings: Settings, policy: PolicyView, accounts: Vec<AccountRow>, choices: Vec<HarnessChoice>, folders: Vec<FolderRow>, extensions: Vec<ExtensionRow>, usage_sources: Vec<UsageSourceRow>, web: WebView, reachable: bool, machines_on: bool,
        memory_on: bool, memory_days: u32, memory_links: Vec<MemoryLink>, plugins_on: bool, plugins_paused: bool, plugins_hide_rows: bool, remote_panels: Vec<RemoteUiApproved>, setup_done: bool
        ; ui_look: OnlyHere<crate::settings::UiLook>, job_pi: FileArg, choices_problem: Line, setup: OnlyHere<SetupSheet>
    }
    /// Present while Setup is open. `suggestion` is a possible main folder, not a choice.
    pub struct SetupSheet { ; suggestion: HostPath }
    /// What `agent.configure` chose for a harness: in `project`, or without one everywhere. What is left out wasn't chosen
    /// there: then the choice for everywhere holds, and without one the harness's own. `last_account`: the one that was used
    /// there last, whichever was chosen. (What a session would start with now, `view.start` says.) `flag_count`: how many
    /// flags, and `flags`: which, in one line as in a shell, to change them.
    pub struct HarnessChoice { harness: HarnessId ; project: ProjectId, account: AccountName, last_account: AccountName, model: Line, thinking: Line, fallback: Line, skips_permissions: bool, used_here: bool, flag_count: u32, flags: OnlyHere<Line> }
    /// Agents of each see the chats and notes of the other. One row for the two, in either order.
    pub struct MemoryLink { project: ProjectId, other: ProjectId }
    /// Where Deckhand keeps the user's things, for `folder.set`. `chosen`: by the user. (There is no main one until then.)
    pub struct FolderRow { folder: FolderKind, path: FileArg, chosen: bool }
    /// One of Deckhand's own for a harness, for `agent.extension`.
    pub struct ExtensionRow { harness: HarnessId, extension: Line, on: bool }
    /// Where a harness's usage is read, for `usage.set_sources`: from its status line, and in the background.
    pub struct UsageSourceRow { harness: HarnessId, status_line: bool, background: bool }
    /// What holds where no project chose otherwise. `names`: what to call what each role has. The level holds beside that,
    /// and can be another. `unread`: where this Deckhand can't read what the user chose, since a newer one wrote it. Until
    /// they choose anew there, every agent asks before everything. `set`: each single choice.
    pub struct PolicyView { level: Level, names: BTreeMap<AgentRole, Preset>, within: Vec<PolicyWithin>, unread: Vec<Place> ; set: OnlyHere<Policies> }
    /// What it comes to in a project that chose otherwise.
    pub struct PolicyWithin { project: ProjectId, level: Level, names: BTreeMap<AgentRole, Preset> ; policy: OnlyHere<Policy> }
    /// `can_remove`: it isn't the one the user's own shell has, which stays. `method`: how it signs in. `models`: how many it offers. `problem`: why it can't be used, like a folder that is gone.
    pub struct AccountRow { harness: HarnessId, account: AccountName, is_default: bool, can_remove: bool ; signed_in: bool, method: Line, models: u32, folder: OnlyHere<HostPath>, problem: Line }
    /// `listen`: what the user chose, if they did, and `address`: where that is. Both only at this machine. `pairing`: until
    /// when a code is good. Never the code.
    pub struct WebView { on: bool, listening: bool, browsers: Vec<BrowserRow> ; listen: ListenAt, address: Line, pairing: Wall, problem: Line }
    pub struct BrowserRow { device: DeviceId, name: Line, paired: Wall ; seen: Wall, connected: bool, this_one: bool }

    /// `not_saved`: why the last change didn't reach the disk. What is shown is what is there. `holder_sessions`: how many
    /// sessions run in a holder that is lost or from another build, since they end if it is stopped. `watch`: files and
    /// folders outside of what is open, like the harnesses' own settings, whose changes the window tells (`tab.report` with
    /// `files`). `failed_version`: the one of Deckhand that was chosen last. It didn't work here, so `version`, the one before
    /// it, serves again, until the user tries that one once more or another one is installed.
    pub struct StatusView { version: Line, holder: HolderState, update: UpdateView, offers: Vec<HarnessOffer> ; holder_sessions: Count, not_saved: Line, failed_version: Line, shell_env_problem: Line, watch: OnlyHere<Vec<HostPath>> }
    /// Something of a harness changed since its agents started: at most one of each kind. It is there also when none of its
    /// agents runs, since new ones have it. Which agents need it, and whether they have to start again for it, each
    /// `AgentTab` says. `later`: the user put it off (`agent.reload_later`), until the next change. `files`: those
    /// that changed, and `version`: the newer one, each with the offer that is about it.
    pub struct HarnessOffer { harness: HarnessId, offer: OfferKind, later: bool ; files: ChangedFiles, version: Line }
    /// `count`: how many. `names`: the first of them, as a person writes them: `~/.pi/agent/settings.json`.
    pub struct ChangedFiles { count: u32 ; names: OnlyHere<Vec<Line>> }
    /// `checks`: Deckhand looks for one by itself. `later`: the user said so, so no bar offers it, and its page still does.
    /// `signed`: that release is, else it can't be installed. `problem`: why the last try didn't work, and `cannot`: why
    /// this copy can't be replaced at all. `effects`: what the restart stops, once it is ready.
    pub struct UpdateView { state: UpdateState, checks: bool, later: bool, signed: bool ; version: Line, notes: Text, per_cent: u8, problem: Line, cannot: Line, effects: Text, checked: Wall }
}
union! {
    "kind"
    /// How an account is, as it was last read.
    pub enum UsageState {
        /// No try has worked yet.
        NotRead(NothingMore) = "not_read",
        Read(NothingMore) = "read",
        SignedOut(NothingMore) = "signed_out",
        /// It is used without a plan, so there are no limits to show.
        NoLimits(NoPlanLimits) = "no_limits",
    }
}
choice! {
    /// What an account without a plan goes through.
    pub enum PaidBy { ApiKey, Bedrock, Vertex, Foundry, Gateway, Other }
    pub enum MachineState { Here, Connecting, Online, Stale, Reconnecting, Offline, NeedsLogin, NeedsUpdate, NotInstalled, Refused, Unsupported, Updating }
    pub enum HolderState { Connected, Connecting, Lost, FromAnotherBuild }
    pub enum UpdateState { UpToDate, Checking, Available, Downloading, Ready, Installing, Failed }
}

// ---- one client's own
wire! {
    pub struct DeskView { atlas_open: bool, left_tab: LeftTab ; project: ProjectId, session: SessionId, tab: TabId, back_to: SessionId, surfaces: Vec<DeskSurface>, styles: Vec<crate::plugin::PluginStyle> }
    /// Agent and script contributions, for the user only. `DeskView.styles` merges all callers' styles at display time.
    pub struct DeskSurface { by: Caller, shown: PluginShown }
    /// `drawer`: Atlas's.
    pub struct NavigationView {
        left_open: bool, right_open: bool, left_width: u32, right_width: u32, drawer_width: u32, drawer_pinned: bool, sidebar: SidebarView, folded: Vec<SidebarSection>, sort: BTreeMap<SidebarSection, SortBy>
        ; focus: Line, filter: SidebarFilter, panels: Vec<Line>, collapsed_panels: Vec<Line>, expanded: Vec<FileArg>, page: DetailPage, plugin: PluginId, service: ServiceId, open: Vec<SessionId>, projects: Vec<ProjectId>, attention: Vec<SessionId>, waiting_filtered: u32
    }
    pub struct SidebarFilter { text: Line, running: bool, waiting: bool, pinned: bool, show_hidden: bool }
    pub struct ClientView { caller: Caller }
    pub struct ActionsView { can: Vec<OrNew<CommandName>> }
}

wire! {
    /// A plugin as clients are shown it. Of its data only the keys that changed are sent. `shown`: outside its own
    /// panel. `data`: what it stored.
    pub struct PluginView { about: PluginRow, shown: PluginShown, data: Table<String, StoredValue> }
}
delta! {
    pub struct PluginViewDelta { about: PluginRow, shown: PluginShown, data: <Table<String, StoredValue> as Part>::Delta }
}

/// Only for the user at this machine's own window. A browser, another machine, an agent and a plugin are never told it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema), schemars(rename = "OnlyHere_{T}"))]
#[serde(transparent)]
pub struct OnlyHere<T>(T);

impl<T> OnlyHere<T> {
    pub fn told_to(reader: &Caller, what: T) -> Option<Self> {
        matches!(reader, Caller::UserHere {}).then_some(Self(what))
    }
    pub fn get(&self) -> &T {
        &self.0
    }
}
impl<T: HasIds> HasIds for OnlyHere<T> {
    fn each_id(&mut self, see: SeeId<'_>) {
        self.0.each_id(see);
    }
}
#[cfg(test)]
impl<T: crate::sample::Sample> crate::sample::Sample for OnlyHere<T> {
    fn sample(from: &mut crate::sample::Source) -> Self {
        Self(T::sample(from))
    }
}

impl Part for PluginView {
    type Delta = PluginViewDelta;
    fn diff(&self, new: &Self) -> Option<PluginViewDelta> {
        let delta = PluginViewDelta { about: self.about.diff(&new.about), shown: self.shown.diff(&new.shown), data: self.data.diff(&new.data) };
        (delta.about.is_some() || delta.shown.is_some() || delta.data.is_some()).then_some(delta)
    }
    fn apply(&mut self, delta: PluginViewDelta) -> Result<(), OutOfStep> {
        delta.about.map_or(Ok(()), |about| self.about.apply(about))?;
        delta.shown.map_or(Ok(()), |shown| self.shown.apply(shown))?;
        delta.data.map_or(Ok(()), |data| self.data.apply(data))
    }
    fn whole(&self) -> PluginViewDelta {
        PluginViewDelta { about: Some(self.about.whole()), shown: Some(self.shown.whole()), data: Some(self.data.whole()) }
    }
    fn begin(delta: PluginViewDelta) -> Result<Self, OutOfStep> {
        let PluginViewDelta { about: Some(about), shown: Some(shown), data: Some(data) } = delta else { return Err(OutOfStep) };
        Ok(Self { about, shown, data: Part::begin(data)? })
    }
}
#[cfg(test)]
impl crate::sample::Sample for ViewsDelta {
    fn sample(from: &mut crate::sample::Source) -> Self {
        let views = Views::sample(from);
        let next = views.another(from);
        views.diff(&next).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        command::pages::{BrowserAnswerDialog, BrowserAnswerPermission, BrowserAnswerPopup, BrowserAnswerUpload},
        frame::Channel,
        json::Json,
        limits::{FRAME_BYTES_MAX, VIEWS_BYTES_MAX},
        message::{CoreMessage, FromCore, read_core, write},
        sample::{Sample, Source},
        stream::{Incoming, pieces},
    };
    use proptest::prelude::*;

    fn count(n: u64) -> Count {
        Count::new(n).unwrap()
    }
    fn rev(epoch: u64, rev: u64) -> ViewRev {
        ViewRev { epoch: Serial::random(epoch), rev: count(rev) }
    }

    proptest! {
        /// What a client builds up from changes, over the wire, is what it would be sent afresh.
        #[test]
        fn changes_add_up_to_the_whole(bytes in proptest::collection::vec(any::<u8>(), 0..6000), turns in 1usize..5) {
            let mut from = Source::new(bytes);
            let mut core = Views::sample(&mut from);
            let mut client = Replica::default();
            client.full(ViewFull { at: rev(1, 1), views: core.clone() });
            for turn in 1..=turns as u64 {
                let next = core.another(&mut from);
                if let Some(moved) = core.diff(&next) {
                    let sent = serde_json::to_vec(&ViewDelta { after: count(turn), at: rev(1, turn + 1), moved }).unwrap();
                    client.delta(serde_json::from_slice(&sent).unwrap()).unwrap();
                } else {
                    client.at = Some(rev(1, turn + 1));
                }
                core = next;
                prop_assert_eq!(client.views(), &core);
                prop_assert!(core.diff(&core.clone()).is_none(), "nothing moved, so nothing is sent");
            }
        }
    }

    fn sessions(titles: &[(u64, &str)]) -> Views {
        let row = |id: &u64, title: &str| {
            let mut row = SessionRow::sample(&mut Source::new(vec![]));
            row.session = SessionId::here(*id);
            row.title = Line::new(title).unwrap();
            (row.session, row)
        };
        Views { sessions: Some(Table(titles.iter().map(|(id, title)| row(id, title)).collect())), ..Views::default() }
    }

    #[test]
    fn only_the_rows_that_moved_are_sent() {
        let old = sessions(&[(1, "one"), (2, "two"), (3, "three")]);
        let new = sessions(&[(1, "one"), (2, "zwei"), (4, "four")]);
        let json = serde_json::to_value(old.diff(&new)).unwrap();
        let rows = json["sessions"].as_object().unwrap();
        assert_eq!(rows.keys().collect::<Vec<_>>(), ["ses_2", "ses_3", "ses_4"]);
        assert!(rows["ses_3"].is_null() && rows["ses_2"]["title"] == "zwei");
        assert_eq!(json.as_object().unwrap().len(), 1, "and only the views that did");
    }

    #[test]
    fn a_gap_is_never_papered_over() {
        let (one, two) = (sessions(&[(1, "one")]), sessions(&[(1, "eins")]));
        let step = |after, at| ViewDelta { after: count(after), at, moved: one.diff(&two).unwrap() };
        for wrong in [step(6, rev(2, 7)), step(4, rev(2, 6)), step(5, rev(3, 6)), step(5, rev(2, 5))] {
            let mut client = Replica::default();
            client.full(ViewFull { at: rev(2, 5), views: one.clone() });
            assert_eq!(client.delta(wrong), Err(OutOfStep));
            assert_eq!(client, Replica::default());
            assert!(!client.covers(rev(0, 0)));
        }
        let mut client = Replica::default();
        assert_eq!(client.delta(step(0, rev(2, 1))), Err(OutOfStep), "nothing came first");
        client.full(ViewFull { at: rev(2, 5), views: Views::default() });
        assert_eq!(client.delta(step(5, rev(2, 6))), Err(OutOfStep), "a view it didn't ask for");
    }

    /// However many splits are inside of each other.
    #[test]
    fn a_deep_layout_is_read() {
        const SPLITS: u64 = 500;
        let pane = |n, within| PaneNode::Pane(PaneLeaf { pane: PaneId::here(n), tabs: vec![], within, active: None });
        let mut nodes = vec![];
        for n in 1..=SPLITS {
            let within = (n > 1).then(|| SplitId::here(n - 1));
            nodes.push(PaneNode::Split(PaneSplitNode { split: SplitId::here(n), side_by_side: true, per_mille: 500, within }));
            nodes.push(pane(n, Some(SplitId::here(n))));
        }
        nodes.push(pane(SPLITS + 1, Some(SplitId::here(SPLITS))));
        let layout = PaneLayout { nodes, focused: PaneId::here(3), zoomed: None };
        assert_eq!(layout.check(), Ok(()));
        let views = Views { panes: Some(Table([(SessionId::here(1), SessionPanes { main: layout.clone(), files: None })].into())), ..Views::default() };
        let sent = CoreMessage::ViewFull(ViewFull { at: rev(1, 1), views });
        assert_eq!(read_core(&write(&sent)), Ok(FromCore::Message(sent)));

        let wrong = |change: &dyn Fn(&mut PaneLayout)| {
            let mut layout = layout.clone();
            change(&mut layout);
            layout.check()
        };
        for (what, broken) in [
            ("one of the two is missing", wrong(&|layout| drop(layout.nodes.pop()))),
            ("three in a split", wrong(&|layout| layout.nodes.push(pane(9000, Some(SplitId::here(7)))))),
            ("two trees", wrong(&|layout| layout.nodes.push(pane(9000, None)))),
            ("a pane twice", wrong(&|layout| layout.nodes[1] = pane(2, Some(SplitId::here(1))))),
            ("a split before the one it is in", wrong(&|layout| layout.nodes.swap(0, 2))),
            ("no such pane", wrong(&|layout| layout.zoomed = Some(PaneId::here(9000)))),
            ("nothing", wrong(&|layout| layout.nodes.clear())),
        ] {
            assert!(broken.is_err(), "{what}");
        }

        let beside = |files| SessionPanes { main: layout.clone(), files: Some(files) }.check();
        let one = |node| PaneLayout { nodes: vec![node], focused: PaneId::here(9000), zoomed: None };
        let tab = |leaf| PaneLeaf { tabs: vec![TabId::here(1)], ..leaf };
        let leaf = PaneLeaf { pane: PaneId::here(9000), tabs: vec![], within: None, active: None };
        assert_eq!(beside(one(PaneNode::Pane(leaf.clone()))), Ok(()));
        assert!(beside(PaneLayout { nodes: vec![], ..one(PaneNode::Pane(leaf.clone())) }).is_err(), "the files are no tree");
        assert!(beside(layout.clone()).is_err(), "the same panes and splits");
        assert!(beside(PaneLayout { nodes: vec![pane(3, None)], focused: PaneId::here(3), zoomed: None }).is_err(), "the same pane");
        let main = one(PaneNode::Pane(PaneLeaf { pane: PaneId::here(1), ..tab(leaf.clone()) }));
        let main = PaneLayout { focused: PaneId::here(1), ..main };
        assert!(SessionPanes { main, files: Some(one(PaneNode::Pane(tab(leaf)))) }.check().is_err(), "the same tab");
    }

    /// What only this machine's own window is told, nobody else can be sent.
    #[test]
    fn what_is_for_this_window_stays_here() {
        let told = |reader: &Caller| OnlyHere::told_to(reader, ()).is_some();
        assert!(told(&Caller::UserHere {}));
        let _the_folder_has_that_type: fn(AccountRow) -> Option<OnlyHere<HostPath>> = |row| row.folder;
        let _so_have_the_flags: fn(HarnessChoice) -> Option<OnlyHere<Line>> = |row| row.flags;
        // A file that is watched is no less private once it changed.
        let status = |reader: &Caller| {
            let mut status = StatusView::sample(&mut Source::new(vec![]));
            let files = ChangedFiles { count: 1, names: OnlyHere::told_to(reader, vec![Line::new("~/secret/settings.json").unwrap()]) };
            status.offers = vec![HarnessOffer { harness: HarnessId::sample(&mut Source::new(vec![])), offer: OfferKind::Files, later: false, files: Some(files), version: None }];
            status.watch = OnlyHere::told_to(reader, vec![HostPath::new("/home/me/secret/settings.json").unwrap()]);
            serde_json::to_string(&status).unwrap()
        };
        assert_eq!(status(&Caller::UserHere {}).matches("secret").count(), 2);
        let mut others = BTreeMap::new();
        for byte in 0..=255u8 {
            for next in 0..=9 {
                let reader = Caller::sample(&mut Source::new(vec![byte, next, 0]));
                if reader != (Caller::UserHere {}) {
                    assert!(!told(&reader), "{reader:?}");
                    let status = status(&reader);
                    assert!(!status.contains("secret") && status.contains(r#""files":{"count":1}"#), "{reader:?}: {status}");
                    others.insert(serde_json::to_value(&reader).unwrap()["kind"].to_string(), ());
                }
            }
        }
        assert_eq!(others.len(), 9, "every other kind of caller: {others:?}");
    }

    /// Views of more than a frame holds come in pieces, and count when the last is there.
    #[test]
    fn everything_can_be_larger_than_a_message() {
        let title = "x".repeat(500);
        let rows: Vec<_> = (1..=30_000).map(|id| (id, title.as_str())).collect();
        let views = sessions(&rows);
        let bytes = write(&views);
        assert!(bytes.len() > FRAME_BYTES_MAX as usize, "{}", bytes.len());
        let large = ViewLarge { at: rev(2, 5), views: Streamed::new(Channel::MIN, &bytes) };
        let sent = CoreMessage::ViewLarge(large.clone());
        assert_eq!(read_core(&write(&sent)), Ok(FromCore::Message(sent)));
        let (mut client, mut incoming) = (Replica::default(), Incoming::new(large.views, VIEWS_BYTES_MAX).unwrap());
        for (offset, piece) in pieces(&bytes) {
            assert!(!client.covers(large.at));
            incoming.piece(offset, piece).unwrap();
        }
        client.large(large.at, &incoming.done().unwrap()).unwrap();
        assert!(client.covers(large.at) && client.views() == &views);
        assert!(client.large(large.at, &bytes[1..]).is_err());

        let most = [b"{}".as_slice(), &vec![b' '; VIEWS_BYTES_MAX as usize - 1]].concat();
        assert!(client.large(rev(2, 6), &most).is_err() && !client.covers(rev(2, 6)), "one byte too many");
    }
    #[test]
    #[ignore = "the same for long: with as much as there may be"]
    fn everything_can_be_as_large_as_its_limit() {
        let mut client = Replica::default();
        let most = [b"{}".as_slice(), &vec![b' '; VIEWS_BYTES_MAX as usize - 2]].concat();
        client.large(rev(2, 6), &most).unwrap();
        assert!(client.covers(rev(2, 6)));
    }

    #[test]
    fn an_answer_goes_to_the_question_it_was_given_to() {
        let id = |n: u64| AskId::here(n);
        let tab = TabId::here(1);
        let answers = |ask: AskId| -> [Command; 4] {
            [
                BrowserAnswerDialog { tab, ask, accept: true, text: None }.into(),
                BrowserAnswerPermission { tab, ask, allow: true }.into(),
                BrowserAnswerUpload { tab, ask, allow: true }.into(),
                BrowserAnswerPopup { tab, ask, open: true }.into(),
            ]
        };
        let origin = || Line::new("https://example.com").unwrap();
        let asked: [&dyn Fn(AskId) -> PageAsks; 3] = [
            &|ask| PageAsks::Dialog(PageDialog { ask, kind: DialogKind::Confirm, message: Text::new("Delete it?").unwrap(), origin: origin() }),
            &|ask| PageAsks::Permission(PagePermission { ask, what: vec![], origin: origin() }),
            &|ask| PageAsks::Upload(AgentUpload { ask, files: vec![], by: origin(), origin: origin() }),
        ];
        let page = |asks: Option<PageAsks>, popup: Option<BlockedPopup>| BrowserTab { asks, popup, ..Sample::sample(&mut Source::new(vec![])) };
        let taken = |page: &BrowserTab, ask: u64| answers(id(ask)).map(|answer| page.awaits(&answer).map_err(|refusal| refusal.code()).is_ok());
        for (at, asked) in asked.iter().enumerate() {
            // the same question again is another one, and so is one of another kind
            let now = page(Some(asked(id(7))), Some(BlockedPopup { ask: id(8), url: String::new() }));
            assert_eq!(taken(&now, 7), [0, 1, 2, 3].map(|answer| answer == at));
            assert_eq!((taken(&now, 6), taken(&now, 8)), ([false; 4], [false, false, false, true]));
        }
        let refusal = page(None, None).awaits(&answers(id(7))[0]).unwrap_err();
        assert_eq!(refusal.code(), ErrorCode::Gone);
    }

    #[test]
    fn a_result_waits_for_its_view() {
        let mut client = Replica::default();
        assert!(!client.covers(rev(1, 0)));
        client.full(ViewFull { at: rev(4, 10), views: Views::default() });
        assert!(client.covers(rev(4, 10)) && client.covers(rev(4, 3)));
        assert!(!client.covers(rev(4, 11)) && !client.covers(rev(5, 1)));
        assert!(client.covers(rev(3, 900)), "a new run of the core has sent everything again");
    }

    #[test]
    fn a_plugin_sends_the_keys_that_changed() {
        let mut from = Source::new(vec![7; 200]);
        let mut old = PluginView::sample(&mut from);
        let value = |n: u32| StoredValue::new(Json::of(&n).unwrap()).unwrap();
        old.data = Table([("a".into(), value(1)), ("b".into(), value(2))].into());
        let mut new = old.clone();
        new.data = Table([("a".into(), value(1)), ("c".into(), value(3))].into());
        assert_eq!(serde_json::to_value(old.diff(&new)).unwrap(), serde_json::json!({ "data": { "b": null, "c": 3 } }));
        assert!(StoredValue::new(Json::of(&()).unwrap()).is_none(), "null means gone");
        assert_eq!(PluginView::begin(old.diff(&new).unwrap()), Err(OutOfStep));
    }

    #[test]
    fn what_another_machine_shows_is_named_as_its_own() {
        let there = MachineId([9; 8]);
        let mut views = sessions(&[(1, "one")]);
        crate::id::told_by(there, &mut views).unwrap();
        let (key, row) = views.sessions.as_ref().unwrap().0.first_key_value().unwrap();
        assert_eq!((key.machine, row.session.machine), (Some(there), Some(there)), "the keys, too");
    }
}
