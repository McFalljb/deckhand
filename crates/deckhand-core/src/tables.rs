//! What all domains share: who may use whom, which view is whose, and which command is whose. A lane finds its names here
//! already, each leading into its own folder.

use deckhand_protocol::{
    command::Command,
    view::{ViewName, Views},
};

use crate::{
    activity, comments, docs,
    engine::{
        above::Above,
        command::{AnyCommand, by},
    },
    harness, launch, ledger, machines, mail,
    model::{Domains, Part},
    policy, sessions, settings, tabhost, toolset, usage,
    views::See,
    web, workspace,
};

macro_rules! domains {
    ($( $(#[$m:meta])* $name:ident: $state:ident [$($uses:ident)*]; )*) => {
        /// Where each stands. Who names one that doesn't stand above it doesn't compile, so there are no circles.
        const _: () = {
            #[allow(dead_code)]
            enum At { $( $(#[$m])* $state ),* }
            $( $(#[$m])* { $( assert!((At::$uses as usize) < At::$state as usize, concat!(stringify!($name), " uses one that stands below it")); )* } )*
        };
        /// Each by its name, as `commands!` has it.
        #[allow(non_camel_case_types, unused_imports, reason = "names of domains, and some have no commands")]
        mod of {
            pub use crate::engine::Own as engine;
            $( $(#[$m])* pub use crate::$name::$state as $name; )*
        }
        /// All of them, in this order.
        const PARTS: &[Part] = &[$( $(#[$m])* Part::of::<crate::$name::$state>() ),*];
        /// Everybody who has a state is in the core, or `cx.model[...]` panics with the name of the one that isn't.
        #[test]
        fn each_domain_has_its_place() {
            let mut model = crate::model::Model::new(&ALL);
            $( $(#[$m])* {
                let _: &crate::$name::$state = &model[crate::$name::$state];
                let _: &mut crate::$name::$state = &mut model[crate::$name::$state];
            } )*
        }
    };
}
domains! {
    // Each may call those on its line, and hears their news. They stand above it. Whoever uses another, or doesn't use one of
    // them, is refused by `scripts/check-rust-domains.py`.
    settings: Settings [];
    policy: Policy [];
    terminal: Terminals [Settings];
    launch: Launches [Policy Terminals];
    workspace: Workspace [Settings Policy Launches];
    ledger: Ledger [Policy Workspace];
    docs: Docs [Workspace];
    activity: Activity [Settings Policy Terminals Launches];
    usage: Usage [Settings Activity];
    memory: Memory [Policy Workspace Ledger];
    library: Library [Policy Launches Workspace Ledger Activity Memory];
    services: Services [Workspace Terminals Launches Activity Ledger];
    harness: Harnesses [Settings Policy Terminals Launches Workspace Ledger Activity Usage Memory Library];
    acp: Acp [Terminals Launches Activity Harnesses];
    claude: Claude [Terminals Launches Activity Usage Memory Harnesses];
    agents: Agents [Terminals Launches Activity Usage Memory Harnesses Acp];
    pi: Pi [Policy Launches Workspace Activity Harnesses];
    acp_harness: AcpHarness [Activity Harnesses Acp];
    sessions: Sessions [Settings Policy Workspace Docs Terminals Launches Activity Library Harnesses];
    mail: Mail [Policy Activity Harnesses Sessions];
    viewer: Viewer [Workspace Docs Sessions Mail];
    tabhost: TabHost [Workspace Activity Sessions];
    comments: Comments [Activity Harnesses Sessions];
    web: Web [Settings Activity];
    atlas: Atlas [Settings Policy Terminals Launches Workspace Memory Ledger Harnesses Activity Sessions];
    jobs: Jobs [Settings Policy Workspace Docs Terminals Launches Activity Ledger Library Harnesses Pi Sessions Viewer Atlas];
    plugins: Plugins [Settings Policy Launches Ledger Services Activity Harnesses Sessions TabHost Jobs];
    updates: Updates [Settings Terminals Launches Docs Activity Services Sessions Jobs];
    machines: Machines [Workspace Policy Settings Terminals Activity Harnesses Sessions TabHost Services Plugins Updates];
    toolset: Toolset [Policy Activity Memory Library Harnesses Atlas Jobs Plugins];
    #[cfg(any(test, feature = "sim"))]
    script: Probe [];
    #[cfg(test)]
    scripted: Script [];
    #[cfg(any(test, feature = "sim"))]
    probe: Owners [Terminals Launches Ledger Activity];
}

macro_rules! views {
    ($( $field:ident $view:ident $($shown:ident)?: $($make:ident)::* $($(#[$m:meta])* + $($fill:ident)::*)*; )*) => {
        fn build(view: ViewName, see: &See<'_>, into: &mut Views) {
            match view { $( ViewName::$view => {
                into.$field = crate::$($make)::*(see).into();
                $( $(#[$m])* if let Some(view) = &mut into.$field { crate::$($fill)::*(see, view) } )*
            } )* }
            #[cfg(any(test, feature = "sim"))]
            crate::probe::comes_or_goes(view, see, into);
            machines::fill(view,see,into);
        }
        fn names_agents(view: ViewName) -> bool {
            match view { $( $( ViewName::$view => stringify!($shown) == "shown", )? )* _ => false }
        }
    };
}
views! {
    // The first makes it. Where several domains know something of it, the others then fill in what is their own.
    //
    // **`shown` stands at each that names an agent, or a tab that one is in:** whoever makes it asks `activity::is_shown` of every one.
    // `Shown::check` holds that, after each turn of every test, and that one without this word names none to anybody. So whoever
    // puts the first agent into a view writes it here. Still to come are `chat`, `jobs` and `atlas`, and what names those tabs.
    projects Projects: workspace::projects + sessions::in_projects + memory::in_projects;
    sessions Sessions shown: sessions::sessions + comments::in_sessions + plugins::in_sessions;
    tabs Tabs shown: sessions::tabs + mail::in_tabs + claude::in_tabs + viewer::in_tabs + tabhost::in_tabs;
    panes Panes shown: sessions::panes;
    agents Agents shown: activity::agents;
    history History: sessions::history;
    docs Docs: docs::docs;
    recoverable Recoverable: docs::recoverable;
    chat Chat shown: acp::chat;
    start Start: harness::in_start + machines::in_start;
    confirmations Confirmations shown: engine::questions + activity::in_confirmations + acp::in_confirmations + plugins::in_confirmations + machines::in_confirmations #[cfg(any(test, feature = "sim"))] + probe::in_confirmations;
    attention Attention shown: sessions::attention + ledger::in_attention + mail::in_attention + services::in_attention + jobs::in_attention;
    notifications Notifications shown: toolset::bell;
    workspaces Workspaces: machines::workspaces + workspace::in_workspaces;
    file_tree FileTree: workspace::file_tree + workspace::changes_in_file_tree + plugins::in_file_tree;
    jobs Jobs: jobs::jobs;
    services Services: services::services;
    plugins Plugins: plugins::plugins;
    atlas Atlas shown: atlas::atlas;
    library Library: library::library;
    tools Tools: harness::tools;
    usage Usage: usage::usage;
    settings Settings: settings::settings + policy::in_settings + harness::in_settings + usage::in_settings + memory::in_settings + web::in_settings + jobs::in_settings
        + plugins::in_settings + machines::in_settings;
    status Status: updates::status + engine::in_status + harness::in_status + claude::in_status;
    desk Desk shown: sessions::desk + plugins::in_desk;
    navigation Navigation: sessions::navigation;
    client Client shown: views::client;
    actions Actions: views::actions;
}

/// Whose each command is: the highest domain's that it touches. So one that names a tab or a session stands in `sessions` or
/// above it. News that comes from above lifts none: `wait` stands where they are kept, and `mail` puts its own there. (The
/// compiler looks that each is here once, and that this domain has its handler.)
macro_rules! commands {
    ($( $domain:ident: $($command:ident)*; )*) => {
        pub(crate) fn handlers(command: &Command) -> Box<dyn AnyCommand + '_> {
            match command { $( $( Command::$command(command) => by::<of::$domain, _>(command), )* )* }
        }
    };
}
commands! {
    engine: ConfirmAccept ConfirmCancel RequestCancel RequestOutcome;
    settings: SettingSet TokenCopyControl;
    policy: PolicySet StandingApprovalAdd StandingApprovalRevoke;
    terminal: HolderReplace HolderRecover HolderRestart;
    workspace: ProjectAdd ProjectSelect ProjectRename ProjectRescan WorkspaceForget WorktreeList FileList FileFind FileSearch FileCreate FileCreateFolder
        FileMove FileCopy FileTrash FileRestore FileRevealOutside FileCopyPath FileTreeExpand FileTreeCollapseAll FileTreeSetRoot FileTreeFilter
        FileTreeHideIgnored FileTreePage DockList DockAddResource DockRemoveResource DockRecipeSave DockRecipeDelete;
    ledger: LedgerList LedgerCheck LedgerRecord LedgerUndo ProposalList ProposalApprove ProposalDismiss ProposalRejected ProposalRestore GrantCreate GrantList
        GrantPause GrantResume GrantRevoke GrantNarrow;
    docs: DocOpen DocEdit DocSave DocReload DocKeep DocCompare DocUndo DocRedo DocClose DocRecover DocImage DocState;
    activity: AgentReport AgentStatus AgentList AgentWatch AgentUnwatch AskAnswer AskUser Wait;
    usage: UsageRefresh UsageSetSources;
    memory: MemorySearch MemoryOpen MemoryNote MemoryLog MemoryTimeline MemoryNap MemoryForget MemoryForgetBlock MemoryPin MemoryLock MemoryMove MemoryUndo MemorySql MemoryExport MemoryRebuild MemorySetEnabled MemorySetRetention
        MemoryLinkProjects ConversationSearch;
    library: SkillList SkillWrite SkillLint SkillGraduate SkillScope SkillTrust SkillVerify SkillRemove SkillPurge SkillRecordUse SkillAdopt AgentProfileList
        AgentProfileSet AgentProfileCreate AgentProfileClone AgentProfileRemove AgentProfileArchive AgentProfilePurge AgentProfileAdopt LibraryInstructions
        LibraryInstructionsSet LibraryInstructionsAdopt LibraryInstructionPlan LibraryInstructionApply LibraryTools LibraryToolActivate LibraryToolPolicy
        LibraryPromptCreate LibraryTemplateSave LibraryTemplateApply LibraryTemplateSync LibraryTemplateUnlink LibraryAdoptions LibraryAdoptionRestore
        LibraryAdoptionPurge;
    services: ServiceList ServiceLogs ServiceStart ServiceStop ServiceRestart ServiceSave ServiceDelete;
    harness: AgentInstall AgentConfigure AgentConfigureReset AgentExtension AgentCapabilities AgentRuleList AgentRuleSet AgentRuleApprove AgentRuleReject
        AgentRuleRemove AgentAccountAdd AgentAccountRemove AgentAccountRename AgentAccountSetDefault AgentReloadLater SetupOpen
        SetupRefreshShellEnv FolderSet;
    claude: AgentDismissBanner;
    acp: AgentInterrupt;
    sessions: SessionOpen SessionFocus SessionShowNone SessionNextNeedingYou SessionClose SessionHide SessionPin SessionMarkUnread ConversationInfo
        ConversationRename ConversationReceiveCopy ShellOpen TabClose TabFocus TabKeep TabMove PaneSplit PaneClose PaneFocus PaneResize PaneEqualize PaneZoom
        ViewFocus ViewLayout ViewPanel ViewPanelCollapse ViewSidebar ViewFold ViewSort ViewFilter ViewLeftTab ViewPageDetail AgentStart AgentResume AgentStop
        AgentRestart AgentReload ProjectForgetMissing WorktreeRemove WorktreeSession ViewExpandRow TerminalSendText TerminalCopySelection DockCreate;
    mail: AgentSend AgentReply AgentInbox AgentMailApprove AgentMailCancel AgentMailDrop AgentMute AgentHeld ActionItemSet ActionItemWithdraw ActionItemList ActionItemAnswer PanelSet
        PanelRemove PanelAction;
    viewer: FileOpen FileShow ChangesOpen DocOpenMarkdown DocFollowLink ChangesList ChangesSelect ChangesStage ChangesUnstage ChangesDiscard ChangesCommit
        ChangesDiffFile FileTreeReveal DocGoto DocWrap DocViewSource DocScroll WorkspaceOpen;
    tabhost: BrowserOpen BrowserNavigate BrowserBack BrowserForward BrowserReload BrowserStop BrowserTabs BrowserRead BrowserScreenshot BrowserWait
        BrowserConsole BrowserNetwork BrowserClick BrowserHover BrowserType BrowserPress BrowserScroll BrowserSelect BrowserUpload BrowserZoom BrowserFind
        BrowserFindClose BrowserEdit BrowserDevtools BrowserOpenOutside BrowserDownload BrowserAnswerDialog BrowserAnswerPermission BrowserAnswerPopup
        BrowserAnswerUpload BrowserStopAgent BrowserTakeOver AppOpen AppList AppRestart AppInput AppEvents AppCall AppScreenshot AppInspect TerminalOpenLink;
    comments: CommentAdd CommentEdit CommentDelete CommentResolve CommentClear CommentSend CommentKeep CommentList CommentTake;
    web: WebSetAccess WebSetListen WebPair WebDevices WebRevoke;
    atlas: AtlasShow AtlasStart AtlasPickModel AtlasSetModel AtlasSetName AtlasDraft;
    jobs: JobList JobRuns JobReport JobFollowUp JobRun JobStop JobPause JobResume JobSave JobCreate JobMarkRead JobSetEnabled JobTrash JobSetOwner JobOpen
        JobSetPiPath JobSetLimits ViewJobForm;
    plugins: UiLookSet PluginList PluginCheck PluginReload PluginPropose PluginApprove PluginApproveRemotePanel PluginRevokeRemotePanel PluginDisable PluginRevert
        PluginOpen PluginSetEnabled PluginPauseAll PluginAllowHideRows PluginAction PluginRegisterAction PluginReport PluginPrompt PluginPromptReply
        PluginExec PluginExecStatus PluginExecCancel PluginBarSet PluginBarRemove PluginStyleSet PluginStyleClear PluginStore GrantUndoGroup;
    updates: UpdateCheck UpdateSkip UpdateLater UpdateDownload UpdateInstall UpdateSetCheck Quit;
    machines: MachineSetEnabled MachineSetReachable MachinePair MachineUpdate MachineRepair MachineRemove MachineRename MachineConnect MachineOpenPage
        SessionMarkAllRead ConversationResumeCopy;
    toolset: StateGet Help NoticeList NoticeMarkRead NoticeClear NoticePost AtlasOverview;
}

/// The program's core: every domain, and which of them does what for the engine.
pub static ALL: Domains = OF_ALL;
/// The same, and it does what a script says: `probe`.
#[cfg(any(test, feature = "sim"))]
pub static WITH_SCRIPTS: Domains = Domains {
    commands: crate::probe::handlers,
    #[cfg(test)]
    above: Above { others: &[&ABOVE_FOLDERS, &ABOVE_LEDGER, &RULES_FOR_FILES, &ABOVE_AGENTS, &ABOVE_USAGE, &TEST_HARNESS, &harness::InstallTabs(sessions::install_tab)], ..OF_ALL.above },
    ..OF_ALL
};
pub(crate) const OF_ALL: Domains = Domains {
    parts: PARTS,
    commands: handlers,
    views: build,
    names_agents,
    above: Above {
        keeping: settings::FOR_ENGINE,
        rights: policy::FOR_ENGINE,
        terminals: machines::TERMINALS,
        programs: launch::FOR_ENGINE,
        folders: workspace::FOR_ENGINE,
        texts: docs::FOR_ENGINE,
        agents: activity::FOR_ENGINE,
        tabs: sessions::FOR_ENGINE,
        apps: tabhost::FOR_ENGINE,
        browsers: web::FOR_ENGINE,
        machines: machines::FOR_ENGINE,
        bell: toolset::FOR_ENGINE,
        others: &[&ABOVE_FOLDERS, &ABOVE_LEDGER, &RULES_FOR_FILES, &ABOVE_AGENTS, &ABOVE_USAGE, &ABOVE_HARNESS, &crate::agents::DIALECT, &harness::InstallTabs(sessions::install_tab)],
    },
};

#[cfg(test)]
pub(crate) static WITH_PI: Domains = Domains {
    commands: crate::probe::handlers,
    above: Above {
        others: &[&ABOVE_FOLDERS, &ABOVE_LEDGER, &RULES_FOR_FILES, &ABOVE_AGENTS, &ABOVE_USAGE, &harness::AllAbove::new(&[&harness::scripted::PI]), &harness::InstallTabs(sessions::install_tab)],
        ..OF_ALL.above
    },
    ..OF_ALL
};

#[cfg(test)]
pub(crate) static WITH_COPILOT: Domains = Domains {
    commands: crate::probe::handlers,
    above: Above {
        others: &[
            &ABOVE_FOLDERS,
            &ABOVE_LEDGER,
            &RULES_FOR_FILES,
            &ABOVE_AGENTS,
            &ABOVE_USAGE,
            &crate::agents::DIALECT,
            &harness::AllAbove::new(&[&crate::agents::Codex, &crate::agents::Antigravity, &crate::agents::Copilot, &harness::scripted::NAMES, &harness::scripted::SILENT]),
            &harness::InstallTabs(sessions::install_tab),
        ],
        ..OF_ALL.above
    },
    ..OF_ALL
};

#[cfg(test)]
pub(crate) static WITH_CLAUDE: Domains = Domains {
    commands: crate::probe::handlers,
    above: Above {
        others: &[
            &ABOVE_FOLDERS,
            &ABOVE_LEDGER,
            &RULES_FOR_FILES,
            &ABOVE_AGENTS,
            &ABOVE_USAGE,
            &harness::AllAbove::new(&[&crate::claude::StandIn, &harness::scripted::NAMES, &harness::scripted::SILENT]),
            &harness::InstallTabs(sessions::install_tab),
        ],
        ..OF_ALL.above
    },
    ..OF_ALL
};

/// Every table that a domain asks for by its type is there, or the core stops where that one first asks.
#[test]
fn each_who_looks_up_is_given_its_table() {
    let model = crate::model::Model::new(&ALL);
    let _: &workspace::AllAbove = model.given();
    let _: &ledger::Above = model.given();
    let _: &docs::AllRules = model.given();
    let _: &activity::AllAbove = model.given();
    let _: &usage::AllAbove = model.given();
    let _: &harness::AllAbove = model.given();
    let _: &harness::InstallTabs = model.given();
}

/// Whoever stands above `workspace` and knows something of its folders: what is kept for a project, and which conversations there are.
const ABOVE_FOLDERS: workspace::AllAbove = workspace::AllAbove::new(&[&docs::InFolders, &sessions::InFolders, &sessions::Conversations]);

/// Whoever stands above `ledger`, for the user's grants. Whose an agent is, `activity` knows. The user's accounts will be `harness`' (H3), and
/// when a browser was paired `web` knows (W4-G). Until then there is no account to name, and no browser gives an agent more.
const ABOVE_LEDGER: ledger::Above =
    ledger::Above { whose: |model, agent| activity::account_of(model, *agent).map(|(harness, account)| (harness.clone(), account.cloned())), account: |_, _, _| None, paired: web::paired_at };

/// Whoever stands above `activity`. What an agent is told at its start: first the instructions of a harness that reads them from no file
/// (`library`, W4-C; `harness`, W3-C), then what is remembered (`memory`, W3-D). Who goes by where in its conversation it is: `mail`. Who
/// keeps what it asked somebody else: `mail` (W4-E). Who has the tabs: `sessions`.
const ABOVE_AGENTS: activity::AllAbove = activity::AllAbove::new(&[], &[&mail::WhereItAsked], &[&mail::Questions], &[&sessions::Tabs])
    .with_hooks(&[&crate::claude::Hooks, &crate::agents::AuthAtStart])
    .with_asks(&[&crate::acp::Asks])
    .with_library(crate::library::note_loaded);

/// How each harness is asked how much of its plan is used: its adapter knows (`claude`, W4-A; `agents`, W4-B). They stand above `usage`,
/// which says when.
const ABOVE_USAGE: usage::AllAbove = usage::AllAbove::new(&[
    #[cfg(test)]
    &usage::testing::CLAUDE,
    #[cfg(test)]
    &usage::testing::CODEX,
]);

/// Whoever has rules for what a file may say, and stands above `docs`. Each is asked before a document is saved.
const RULES_FOR_FILES: docs::AllRules = docs::AllRules::new(&[&crate::jobs::InNotes]);

/// Whoever has something in a tab that would go with it, and stands above `sessions`. Each is asked before one closes.
pub(crate) const IN_TABS: &[&dyn sessions::InTabs] = &[&comments::InClosing];

/// Whom Deckhand can start: each adapter of a coding agent's program. They stand above `harness`.
const ADAPTERS: &[&dyn harness::Harness] = &[&crate::agents::Codex, &crate::agents::Antigravity, &crate::agents::Copilot, &crate::pi::PI, &crate::claude::Code];
const ABOVE_HARNESS: harness::AllAbove = harness::AllAbove::new(ADAPTERS).with_roots(|cx| {
    let main = harness::folder(cx.model, deckhand_protocol::command::desk::FolderKind::Main);
    crate::library::publish_roots(cx, main.as_ref(), harness::account_roots(cx.model));
});
#[cfg(test)]
const TEST_ADAPTERS: &[&dyn harness::Harness] = &[&harness::scripted::NAMES, &harness::scripted::SILENT];
#[cfg(test)]
const TEST_HARNESS: harness::AllAbove = harness::AllAbove::new(TEST_ADAPTERS);

/// Dispatch by structured target, never by spelling or an implicit current item.
#[test]
fn remote_target_exceptions_are_closed() {
    use crate::engine::command::{Remote, remote, stays_here};
    use deckhand_protocol::command::CommandName::{self, *};
    for &name in CommandName::ALL {
        assert_eq!(stays_here(name), matches!(name, ProjectSelect | SessionFocus | TerminalCopySelection | TerminalOpenLink | ConversationResumeCopy | PluginApproveRemotePanel), "{name:?}");
    }
    for name in [SessionOpen, SessionMarkUnread, TabClose, PaneSplit, AgentStart, AgentResume, AgentSend, AgentInterrupt, ProjectAdd, ServiceSave, ServiceLogs, PluginApprove, PluginAction] {
        assert_eq!(remote(name), Remote::Pass);
    }
    for name in [ConfirmAccept, ConfirmCancel, ProjectForgetMissing, SessionMarkAllRead, MachinePair, MachineRemove, MachineOpenPage, MachineUpdate] {
        assert_eq!(remote(name), Remote::Refuse);
    }
}
