//! Who may send what: one row for each command, by its name alone. The `match` has no catch-all, so a new
//! command doesn't compile without a row, and a row that says nothing of agents, scripts, plugins or
//! sandboxes refuses them.
//!
//! Read a row like this: whose it is, what it is about, and then what differs from the usual.
//!
//! | Starts with | Who may, besides the user |
//! |---|---|
//! | `trust_root` | Nobody, whatever the settings say |
//! | `user` | Nobody. It is about what the user looks at or decides |
//! | `itself` | Every agent, about itself. No setting takes it away |
//! | `own` | Agents, in their own session and with those they reach. Scripts |
//! | `workspace` | Agents that may work in the user's whole workspace. Scripts |
//! | `deckhand` | Agents that look after Deckhand itself, on their own machine |
//! | `plugins` | Plugins, about themselves |
//! | `shows` | Agents, scripts and plugins, each something of its own beside the user's things |

use super::{About, Agents, Asks, Effect, InBrowser, Plugins, Row, Users};
use crate::{
    command::CommandName,
    plugin::PluginCapability,
    policy::{Act, Capability, Control},
};

const ALL: Users = Users { here: true, browser: InBrowser::May, elsewhere: true };
const HERE: Users = Users { here: true, browser: InBrowser::Never, elsewhere: false };
/// At this machine's window, where a browser's wish for it is asked about.
const AGREED_HERE: Users = Users { here: true, browser: InBrowser::AsksHere, elsewhere: false };
/// At this machine, or from its own browsers.
const OWNER: Users = Users { here: true, browser: InBrowser::May, elsewhere: false };
/// In the window of this machine, or of one it is paired with (D10).
const WINDOWS: Users = Users { here: true, browser: InBrowser::Never, elsewhere: true };
/// For the core of the machine whose window the user is at: it sends this for them.
const THROUGH_A_MACHINE: Users = Users { here: false, browser: InBrowser::Never, elsewhere: true };
pub(super) const NOBODY: Users = Users { here: false, browser: InBrowser::Never, elsewhere: false };

const fn row(users: Users, about: About, agents: Agents) -> Row {
    Row {
        users,
        trust_root: false,
        about,
        agents,
        act: None,
        effect: Effect::None,
        asks: Asks::ByAct,
        atlas_only: false,
        not_on_strict: false,
        scripts: false,
        as_in_do: false,
        plugins: Plugins::Never,
    }
}
const fn trust_root(users: Users) -> Row {
    Row { trust_root: true, ..row(users, About::Deckhand, Agents::Never) }
}
const fn user(users: Users) -> Row {
    row(users, About::Itself, Agents::Never)
}
const fn itself(users: Users) -> Row {
    row(users, About::Itself, Agents::Itself)
}
const fn plugins(capability: PluginCapability) -> Row {
    Row { plugins: Plugins::With(capability), ..row(NOBODY, About::Itself, Agents::Never) }
}
/// What it shows in the window is its own, and nobody changes another's. `about`: where it shows it.
const fn shows(about: About) -> Row {
    at(Control::OwnWork, NOBODY, Capability::Workspace, about).as_in_do(PluginCapability::Display)
}
const fn at(control: Control, users: Users, capability: Capability, about: About) -> Row {
    row(users, about, Agents::May { capability, control, started: control })
}
const fn own(capability: Capability, about: About) -> Row {
    Row { scripts: true, ..at(Control::OwnWork, ALL, capability, about) }
}
const fn workspace(capability: Capability, about: About) -> Row {
    Row { scripts: true, ..at(Control::Workspace, ALL, capability, about) }
}
const fn deckhand(users: Users, capability: Capability, about: About) -> Row {
    at(Control::Deckhand, users, capability, about)
}

impl Row {
    const fn act(self, act: Act) -> Self {
        Self { act: Some(act), ..self }
    }
    const fn users(self, users: Users) -> Self {
        Self { users, ..self }
    }
    const fn plugin(self, capability: PluginCapability) -> Self {
        Self { plugins: Plugins::With(capability), ..self }
    }
    /// Agents, scripts and plugins with this capability: whoever could in v1, with `deckhand do` or as a mod.
    const fn as_in_do(self, capability: PluginCapability) -> Self {
        Self { scripts: true, as_in_do: true, ..self }.plugin(capability)
    }
    const fn no_scripts(self) -> Self {
        Self { scripts: false, ..self }
    }
    const fn starts_programs(self) -> Self {
        Self { effect: Effect::Programs, ..self }
    }
    const fn may_start_programs(self) -> Self {
        Self { effect: Effect::MayStartPrograms, ..self }
    }
    const fn runs_again(self) -> Self {
        Self { effect: Effect::RunsAgain, ..self }
    }
    const fn writes_files(self) -> Self {
        Self { effect: Effect::Files, ..self }
    }
    const fn about(self, about: About) -> Self {
        Self { about, ..self }
    }
    const fn lasting(self) -> Self {
        Self { effect: Effect::Lasts, ..self }
    }
    const fn asks(self, asks: Asks) -> Self {
        Self { asks, ..self }
    }
    const fn atlas_only(self) -> Self {
        Self { atlas_only: true, ..self }
    }
    const fn not_on_strict(self) -> Self {
        Self { not_on_strict: true, ..self }
    }
    /// What the agent started itself is its own work.
    const fn or_what_it_started(self) -> Self {
        match self.agents {
            Agents::May { capability, control, .. } => Self { agents: Agents::May { capability, control, started: Control::OwnWork }, ..self },
            _ => panic!("no agent may anyway"),
        }
    }
}

pub const fn of(command: CommandName) -> Row {
    use About::*;
    use Act::*;
    use Capability::*;
    use CommandName::*;
    use PluginCapability::{Display, Exec, FileWrite, Focus, HarnessRules, Network, ReadState, RunProcess, SendText};
    match command {
        // The workspace
        StateGet => own(Workspace, Thing).plugin(ReadState),
        Help => Row { scripts: true, ..itself(ALL) }.plugin(ReadState),
        ProjectAdd | ProjectRename => workspace(Workspace, Thing).lasting().plugin(FileWrite),
        ProjectSelect => workspace(Workspace, Thing).plugin(Focus),
        ProjectForgetMissing => deckhand(OWNER, Workspace, Deckhand).act(WriteLibrary),
        ProjectRescan => workspace(Workspace, Deckhand).plugin(RunProcess),
        WorkspaceOpen | WorkspaceForget | FolderSet => user(HERE),
        WorktreeList => own(Git, Shared).plugin(ReadState),
        WorktreeRemove => deckhand(AGREED_HERE, Git, Thing).act(Delete).writes_files(),
        WorktreeSession => workspace(Workspace, NewAgent).plugin(RunProcess),

        SessionOpen => workspace(Workspace, NewAgent).plugin(RunProcess),
        SessionFocus | SessionNextNeedingYou => workspace(Workspace, Thing).plugin(Focus),
        SessionShowNone => user(OWNER),
        SessionClose => workspace(Workspace, Thing).act(CloseTab).plugin(RunProcess),
        SessionHide | SessionPin | SessionMarkUnread => workspace(Workspace, Thing).plugin(Display),
        SessionMarkAllRead => deckhand(ALL, Workspace, Deckhand),

        ConversationSearch => user(OWNER),
        ConversationInfo => workspace(Workspace, Thing).plugin(ReadState),
        ConversationRename => workspace(Agents, Agent).plugin(FileWrite),
        ConversationResumeCopy => user(HERE),
        ConversationReceiveCopy => user(THROUGH_A_MACHINE),

        ShellOpen => workspace(Workspace, Thing).starts_programs().plugin(RunProcess),
        TabClose => workspace(Workspace, Thing).act(CloseTab).or_what_it_started().plugin(RunProcess),
        TabFocus | TabKeep | PaneFocus | PaneZoom => workspace(Workspace, Thing).plugin(Focus),
        // (what it begins with may be a shell)
        PaneSplit => workspace(Workspace, Thing).may_start_programs().plugin(RunProcess),
        TabMove | PaneClose | PaneResize | PaneEqualize => workspace(Workspace, Thing).plugin(RunProcess),
        TerminalCopySelection => workspace(Workspace, Thing),
        TerminalOpenLink => user(OWNER),
        TerminalSendText => workspace(Workspace, Thing).starts_programs().plugin(SendText),

        // What a client shows
        ViewFocus => workspace(Workspace, Setting).plugin(Focus),
        ViewPanel | ViewPanelCollapse => workspace(Workspace, Itself).plugin(Focus),
        ViewExpandRow => workspace(Workspace, Thing).plugin(Display),
        ViewLayout | ViewFold | ViewSort | ViewFilter | ViewLeftTab => workspace(Workspace, Itself).plugin(Display),
        ViewSidebar => user(OWNER),
        ViewPageDetail => workspace(Workspace, Itself),
        ViewJobForm => user(HERE),

        AtlasShow => workspace(Workspace, Setting),
        AtlasStart => workspace(Workspace, Itself),
        AtlasPickModel | AtlasDraft => user(ALL),
        AtlasSetModel | AtlasSetName => deckhand(OWNER, Workspace, Deckhand).act(ChangeSettings),
        AtlasOverview => deckhand(OWNER, Workspace, Deckhand),

        NoticeList => workspace(Workspace, Itself).plugin(ReadState),
        NoticeMarkRead | NoticeClear => deckhand(OWNER, Workspace, Deckhand),
        // (a click on it leads to the session that it names)
        NoticePost => shows(Thing),
        // (whoever answers a question must be allowed what it asks for: `may_answer`)
        ConfirmAccept | AskAnswer => user(ALL),
        // (each about what it asked for itself)
        ConfirmCancel | RequestCancel | RequestOutcome => Row { scripts: true, plugins: Plugins::Itself, ..itself(ALL) },

        // Settings and Deckhand itself
        SettingSet => workspace(Workspace, Setting).lasting().plugin(Display),
        PolicySet | StandingApprovalAdd | StandingApprovalRevoke | TokenCopyControl => trust_root(HERE),
        SetupOpen | UiLookSet => user(HERE),
        SetupRefreshShellEnv => deckhand(OWNER, Workspace, Deckhand),
        CommandName::Quit => workspace(Workspace, Deckhand).act(Act::Quit),
        UpdateCheck | UpdateSkip | UpdateLater | UpdateDownload => user(ALL),
        UpdateInstall | UpdateSetCheck => trust_root(HERE),
        HolderReplace | HolderRecover | HolderRestart => user(HERE),
        UsageRefresh => deckhand(OWNER, Agents, Deckhand),
        UsageSetSources => user(HERE),

        // Browsers and other machines
        WebSetAccess | WebSetListen | WebPair | WebRevoke => trust_root(HERE),
        WebDevices => user(HERE),
        MachineSetEnabled | MachineSetReachable | MachinePair | MachineUpdate | MachineRepair => trust_root(HERE),
        MachineRemove | MachineRename | MachineOpenPage => user(HERE),
        MachineConnect => user(OWNER),

        // Agents
        AgentStart => own(Agents, NewAgent).plugin(RunProcess),
        // (a message only with a prompt: without one it is `harmless`)
        AgentResume => workspace(Agents, NewAgent).act(MessageAgent).plugin(RunProcess).or_what_it_started(),
        AgentStop => workspace(Agents, Agent).act(CloseTab).or_what_it_started(),
        AgentInterrupt => own(Agents, Agent).act(MessageAgent).plugin(SendText),
        // (those that run: they are ended first. One that has ended goes on with `agent.resume`. Scripts, plugins and the user
        // elsewhere: only several at once)
        AgentRestart => Row { scripts: true, ..deckhand(ALL, Workspace, Restart).act(RestartAgent).plugin(RunProcess) },
        AgentReload => workspace(Agents, Reload).act(RestartAgent).plugin(RunProcess),
        AgentReloadLater | AgentDismissBanner | AgentHeld => user(ALL),
        AgentSend => own(Agents, Agent).act(MessageAgent).plugin(SendText),
        AgentReply | AgentMailCancel => itself(NOBODY),
        // (what it reads doesn't wait any more, for whoever sent it either)
        AgentInbox => itself(NOBODY).lasting(),
        AgentStatus => own(Agents, Agent),
        AgentList => own(Agents, Shared).no_scripts(),
        AgentWatch => own(Agents, Agent).users(NOBODY).no_scripts(),
        AgentUnwatch => itself(NOBODY),
        AgentMailApprove | AgentMailDrop | AgentMute => user(HERE),
        // (it tells what the agents it names came to. Without any, it is about what the caller started)
        Wait => own(Agents, Agent).plugin(ReadState),
        AskUser => itself(NOBODY),

        AgentAccountAdd | AgentAccountSetDefault => trust_root(HERE),
        AgentAccountRemove | AgentAccountRename => user(ALL),
        AgentInstall => trust_root(HERE),
        AgentConfigure => deckhand(HERE, Agents, HarnessSetting).act(ChangeSettings),
        AgentConfigureReset => user(HERE),
        AgentExtension => trust_root(HERE),
        AgentCapabilities => own(Agents, Itself).plugin(ReadState),
        AgentRuleList => own(Agents, Itself),
        // (below Free one waits for the user, whoever else proposed it. Each removes only its own, and it outlasts its agent)
        AgentRuleSet | AgentRuleRemove => at(Control::OwnWork, HERE, Agents, Itself).lasting().as_in_do(HarnessRules),
        AgentRuleApprove | AgentRuleReject => trust_root(HERE),

        AgentReport | PanelSet | PanelRemove | CommentTake => itself(NOBODY),
        ActionItemSet | ActionItemWithdraw | ActionItemList => itself(NOBODY),
        PanelAction | ActionItemAnswer => user(OWNER),

        CommentAdd | CommentKeep => user(ALL),
        CommentEdit | CommentDelete | CommentResolve | CommentClear => workspace(Browser, Thing).plugin(FileWrite),
        CommentSend => workspace(Browser, Thing).plugin(SendText),
        CommentList => own(Browser, Thing).plugin(Network),

        // Files, documents and git
        FileList | FileFind => workspace(Files, Thing).plugin(ReadState),
        FileSearch => user(OWNER),
        FileCreate | FileCreateFolder | FileMove | FileCopy => workspace(Files, Thing).act(WriteFiles).writes_files().plugin(FileWrite),
        FileTrash => workspace(Files, Thing).act(Delete).writes_files().plugin(FileWrite),
        FileRestore => deckhand(OWNER, Files, Thing).act(WriteFiles).writes_files(),
        FileRevealOutside => workspace(Files, Thing).users(WINDOWS),
        FileCopyPath => workspace(Files, Thing),
        FileOpen => workspace(Files, Thing).plugin(Focus),
        FileShow => own(Workspace, Thing).plugin(Focus),
        FileTreeExpand | FileTreeCollapseAll | FileTreeReveal | FileTreeSetRoot | FileTreeFilter => workspace(Files, Thing).plugin(Display),
        FileTreeHideIgnored | FileTreePage => user(OWNER),

        DocOpen | DocCompare | DocClose => workspace(Files, Thing),
        DocEdit | DocUndo | DocRedo => workspace(Files, Thing).writes_files(),
        // (no act of its own: who may change the text may save it)
        DocSave => workspace(Files, Thing).writes_files().plugin(FileWrite),
        DocReload => workspace(Files, Thing).act(CloseTab).plugin(FileWrite),
        DocKeep => workspace(Files, Thing).plugin(FileWrite),
        DocRecover | DocImage => user(ALL),
        DocState => workspace(Files, Thing).plugin(ReadState),
        DocGoto | DocOpenMarkdown => workspace(Files, Thing).plugin(Focus),
        DocWrap | DocViewSource | DocScroll => workspace(Files, Thing).plugin(Display),
        DocFollowLink => workspace(Files, Thing).act(OpenLink).plugin(Network),

        ChangesOpen => own(Git, Thing).plugin(Focus),
        ChangesList => workspace(Git, Thing).plugin(ReadState),
        ChangesSelect => user(OWNER),
        ChangesStage | ChangesUnstage | ChangesDiscard | ChangesCommit => user(ALL),
        ChangesDiffFile => workspace(Git, Thing).plugin(Focus),

        DockCreate | DockAddResource => deckhand(HERE, Files, Thing).act(WriteFiles).writes_files(),
        DockList => deckhand(OWNER, Files, Deckhand),
        DockRemoveResource => deckhand(HERE, Files, Thing).act(Delete).writes_files(),
        DockRecipeSave => deckhand(HERE, Files, Deckhand).act(WriteLibrary),
        DockRecipeDelete => deckhand(HERE, Files, Deckhand).act(Delete),

        // Pages and apps
        BrowserOpen | BrowserNavigate | BrowserBack | BrowserForward | BrowserReload | BrowserStop | BrowserTabs | BrowserRead | BrowserScreenshot | BrowserWait | BrowserConsole | BrowserNetwork
        | BrowserClick | BrowserHover | BrowserType | BrowserPress | BrowserScroll | BrowserSelect | BrowserUpload => own(Browser, Thing).plugin(Network),
        BrowserZoom | BrowserFind | BrowserFindClose | BrowserEdit | BrowserDevtools | BrowserStopAgent => user(ALL),
        BrowserOpenOutside | BrowserDownload | BrowserAnswerDialog | BrowserAnswerPermission | BrowserAnswerPopup | BrowserAnswerUpload | BrowserTakeOver => user(HERE),

        AppOpen => own(AppTabs, App).starts_programs().plugin(RunProcess),
        AppList | AppEvents | AppScreenshot => own(AppTabs, Thing).plugin(ReadState),
        AppRestart => own(AppTabs, App).runs_again().plugin(RunProcess),
        AppInput => own(AppTabs, Thing).plugin(SendText),
        AppCall => own(AppTabs, Thing).plugin(RunProcess),
        AppInspect => workspace(AppTabs, Thing).plugin(Display),

        // Memory and the library
        MemorySearch | MemoryOpen => own(Memory, Shared).plugin(ReadState),
        MemoryNote => own(Memory, NewNote).act(WriteNote).no_scripts(),
        MemoryForget => own(Memory, Shared).act(CurateNotes).no_scripts().users(HERE),
        // (at this machine: §3.16 C gives a browser no timelines, as in v1)
        MemoryLog => own(Memory, Shared).act(WriteNote).no_scripts().users(HERE),
        MemoryNap => own(Memory, Shared).act(WriteNote).not_on_strict().no_scripts().users(HERE),
        MemoryTimeline => own(Memory, Shared).no_scripts().users(HERE),
        MemoryForgetBlock => deckhand(HERE, Memory, Shared).act(CurateNotes).atlas_only(),
        MemoryPin => own(Memory, Shared).act(CurateNotes).asks(Asks::UnlessFree).no_scripts().users(HERE),
        MemoryUndo => own(Memory, Shared).act(CurateNotes).no_scripts().users(HERE),
        MemoryLock | MemorySetEnabled => user(HERE),
        MemoryExport => user(HERE).writes_files(),
        MemoryMove => deckhand(HERE, Memory, Shared).act(CurateNotes),
        MemorySql => deckhand(ALL, Memory, Deckhand),
        MemoryRebuild => workspace(Memory, Deckhand).plugin(RunProcess),
        MemorySetRetention | MemoryLinkProjects => deckhand(HERE, Memory, Deckhand).act(ChangeSettings),

        SkillList => own(Library, Shared),
        SkillLint | SkillRecordUse => own(Library, Itself),
        SkillWrite => own(Library, LibraryItem).act(WriteSkill),
        SkillScope | SkillTrust | SkillAdopt => own(Library, LibraryItem).act(Customise).users(HERE),
        SkillGraduate | SkillRemove => deckhand(HERE, Library, LibraryItem).act(WriteLibrary),
        SkillVerify => deckhand(HERE, Library, LibraryItem).act(WriteLibrary).starts_programs(),
        SkillPurge | AgentProfilePurge => deckhand(HERE, Library, LibraryItem).act(Delete),
        AgentProfileList => own(Library, Itself),
        AgentProfileSet | AgentProfileCreate | AgentProfileClone | AgentProfileRemove | AgentProfileArchive | AgentProfileAdopt => deckhand(HERE, Library, LibraryItem).act(WriteLibrary),

        LibraryTools => own(Library, Shared),
        LibraryInstructions | LibraryAdoptions => own(Library, Itself),
        LibraryInstructionsSet | LibraryInstructionsAdopt => own(Library, LibraryItem).act(Customise).users(HERE),
        LibraryInstructionPlan => deckhand(OWNER, Library, Deckhand),
        LibraryInstructionApply => deckhand(HERE, Library, Deckhand).act(WriteFiles).writes_files(),
        LibraryTemplateApply | LibraryTemplateSync => deckhand(OWNER, Library, Extent).act(WriteFiles).writes_files(),
        LibraryToolActivate | LibraryTemplateSave | LibraryTemplateUnlink => deckhand(HERE, Library, LibraryItem).act(WriteLibrary),
        LibraryToolPolicy => deckhand(HERE, Library, Deckhand).act(ChangeSettings),
        LibraryPromptCreate | LibraryAdoptionRestore => deckhand(HERE, Library, LibraryItem).act(WriteLibrary),
        LibraryAdoptionPurge => deckhand(HERE, Library, LibraryItem).act(Delete),

        LedgerList | LedgerCheck => workspace(Library, Itself),
        LedgerRecord => user(HERE),
        LedgerUndo => deckhand(OWNER, Library, Extent).act(WriteLibrary),
        ProposalList | ProposalRejected => deckhand(OWNER, Library, Deckhand),
        ProposalApprove | ProposalDismiss => user(HERE),
        ProposalRestore => deckhand(HERE, Library, Deckhand).act(WriteLibrary),
        GrantCreate | GrantResume => user(OWNER).about(Extent),
        GrantList | GrantPause | GrantRevoke | GrantNarrow | GrantUndoGroup => user(OWNER),

        // Jobs, services and plugins
        JobList | JobRuns | JobReport => own(Jobs, Itself).plugin(ReadState),
        JobFollowUp | JobSetLimits => user(ALL),
        JobRun => workspace(Jobs, Job).starts_programs().plugin(RunProcess),
        JobStop => workspace(Jobs, Job).plugin(RunProcess),
        JobPause => workspace(Jobs, Job).lasting().plugin(RunProcess),
        // (the job runs again by itself, with whatever its note says)
        JobResume => deckhand(OWNER, Jobs, Job).act(WriteLibrary).starts_programs(),
        // (both write the note, and what is switched on runs with whatever it says: D19)
        JobSetEnabled => deckhand(OWNER, Jobs, JobText).act(WriteLibrary).may_start_programs(),
        JobSetOwner => deckhand(OWNER, Jobs, JobText).act(WriteLibrary),
        JobSave => deckhand(HERE, Jobs, JobText).act(WriteLibrary).starts_programs(),
        JobCreate => workspace(Jobs, JobText).starts_programs().plugin(FileWrite),
        JobMarkRead => workspace(Jobs, Job).plugin(Display),
        JobTrash => workspace(Jobs, Job).act(Delete).plugin(FileWrite),
        JobOpen => workspace(Jobs, Thing).plugin(Focus),
        JobSetPiPath => user(HERE),

        ServiceList | ServiceStop => workspace(Services, Deckhand),
        ServiceStart | ServiceRestart => workspace(Services, Deckhand).starts_programs(),
        // (D10: raw logs are for this machine's window or a paired Mac's window only; browsers, agents, plugins and jobs stay refused)
        ServiceLogs => user(WINDOWS).about(Deckhand),
        ServiceSave => trust_root(WINDOWS),
        ServiceDelete => deckhand(HERE, Services, Deckhand).act(Delete),

        PluginList | PluginCheck => own(Library, Itself),
        PluginReload | PluginSetEnabled | PluginAllowHideRows => user(HERE),
        PluginPropose => workspace(Library, Itself).lasting(),
        PluginApprove => trust_root(WINDOWS),
        // (what this window draws is decided at this window, whoever's plugin it is)
        PluginApproveRemotePanel | PluginRevokeRemotePanel => trust_root(HERE),
        PluginDisable | PluginRevert => user(ALL),
        PluginPauseAll | PluginOpen => user(ALL).about(Extent),
        PluginAction => workspace(Workspace, Itself).users(OWNER).plugin(Display),
        PluginPromptReply => user(HERE),
        PluginBarSet | PluginStyleSet => shows(Thing),
        // (its own, also where it doesn't reach any more)
        PluginBarRemove | PluginStyleClear => shows(Itself),
        // (an action takes a worker that goes on, and the user answers only whom they know)
        PluginRegisterAction | PluginPrompt => plugins(Display),
        // (its own store, and no capability: a plugin without a panel keeps its data, too)
        PluginStore => Row { plugins: Plugins::Itself, ..user(NOBODY) },
        // (a panel's code runs in the window, and reports as it)
        PluginReport => Row { plugins: Plugins::Itself, ..user(HERE) },
        PluginExec | PluginExecStatus | PluginExecCancel => plugins(Exec),
    }
}

/// What the trust root is: nobody who isn't the user, and no browser. Checked when this is compiled.
const _: () = {
    let mut i = 0;
    while i < CommandName::ALL.len() {
        let row = of(CommandName::ALL[i]);
        assert!(!row.trust_root || matches!(row, Row { users: Users { here: true, browser: InBrowser::Never, .. }, agents: Agents::Never, scripts: false, plugins: Plugins::Never, .. }));
        i += 1;
    }
};
