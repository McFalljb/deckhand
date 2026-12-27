//! What all domains share: who may use whom, which view is whose, and which command is whose. A lane finds its names here
//! already, each leading into its own folder.

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::{Command, CommandName},
    id::ClientId,
    view::{ViewName, Views},
};

use crate::{
    activity, comments, docs,
    engine::{Cx, Now, command::AnyCommand},
    harness,
    model::{
        Domain,
        rows::{State, Table},
    },
    sessions,
    views::See,
    workspace,
};

macro_rules! domains {
    ($( $(#[$m:meta])* $name:ident: $state:ident [$($uses:ident)*]; )*) => {
        /// Every domain's state. Its tables are the domain's own: others use what its `mod.rs` offers.
        #[derive(Default)]
        pub struct Model { pub(crate) engine: crate::engine::Own, $( $(#[$m])* pub(crate) $name: crate::$name::$state ),* }

        /// What a domain tells those that use it.
        #[derive(Debug)]
        pub enum News {
            /// Everybody hears of these.
            Links(crate::engine::links::News),
            $( $(#[$m])* $state(crate::$name::News) ),*
        }
        $( $(#[$m])* impl From<crate::$name::News> for News {
            fn from(news: crate::$name::News) -> Self { Self::$state(news) }
        } )*

        impl From<crate::engine::links::News> for News {
            fn from(news: crate::engine::links::News) -> Self { Self::Links(news) }
        }

        /// Where each stands. Who names one that doesn't stand above it doesn't compile, so there are no circles.
        const _: () = {
            #[allow(dead_code)]
            enum At { $( $(#[$m])* $state ),* }
            $( $(#[$m])* { $( assert!((At::$uses as usize) < At::$state as usize, concat!(stringify!($name), " uses one that stands below it")); )* } )*
        };

        impl Model {
            pub(crate) fn tables(&self) -> Vec<&dyn Table> {
                let mut all = self.engine.tables();
                $( $(#[$m])* all.extend(self.$name.tables()); )*
                all
            }
            pub(crate) fn tables_mut(&mut self) -> Vec<&mut dyn Table> {
                let mut all = self.engine.tables_mut();
                $( $(#[$m])* all.extend(self.$name.tables_mut()); )*
                all
            }
            pub(crate) fn next(&self, now: Now) -> Option<Moment> {
                DUES.iter().filter_map(|(next, _)| next(self, now)).min()
            }
            pub(crate) fn keeps_awake(&self, now: Now) -> bool {
                $( $(#[$m])* if <crate::$name::$state as Domain>::keeps_awake(self, now) { return true; } )*
                <crate::engine::Own as Domain>::keeps_awake(self, now)
            }
            pub(crate) fn keeps_for(&self, client: ClientId) -> bool {
                $( $(#[$m])* if self.$name.keeps_for(client) { return true; } )*
                false
            }
            pub(crate) fn check(&self) {
                $( $(#[$m])* <crate::$name::$state as Domain>::check(self); )*
            }
        }
        pub(crate) const STARTS: &[fn(&mut Cx<'_>)] = &[$( $(#[$m])* <crate::$name::$state as Domain>::start ),*];
        type Next = fn(&Model, Now) -> Option<Moment>;
        pub(crate) const DUES: &[(Next, fn(&mut Cx<'_>))] = &[
            (<crate::engine::Own as Domain>::next, <crate::engine::Own as Domain>::due),
            $( $(#[$m])* (<crate::$name::$state as Domain>::next, <crate::$name::$state as Domain>::due) ),*
        ];
        pub(crate) fn hear(cx: &mut Cx<'_>, news: &News) {
            $( $(#[$m])* if matches!(news, News::Links(_) $(| News::$uses(_))*) { <crate::$name::$state as Domain>::hear(cx, news) } )*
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
    memory: Memory [Settings Policy Workspace Ledger];
    library: Library [Workspace Ledger];
    services: Services [Workspace Terminals Launches Activity Ledger];
    harness: Harnesses [Settings Policy Terminals Launches Workspace Ledger Activity Usage Memory Library];
    acp: Acp [Terminals Launches Activity Harnesses];
    claude: Claude [Terminals Activity Usage Memory Harnesses];
    agents: Agents [Terminals Activity Usage Memory Harnesses Acp];
    pi: Pi [Terminals Activity Usage Memory Harnesses];
    acp_harness: AcpHarness [Activity Harnesses Acp];
    sessions: Sessions [Settings Policy Workspace Docs Terminals Launches Activity Library Harnesses];
    mail: Mail [Workspace Activity Harnesses Sessions];
    viewer: Viewer [Workspace Docs Sessions];
    tabhost: TabHost [Workspace Terminals Activity Sessions];
    comments: Comments [Docs Activity Harnesses Sessions TabHost];
    web: Web [Docs Activity Sessions TabHost];
    atlas: Atlas [Settings Memory Ledger Harnesses Activity Sessions];
    jobs: Jobs [Settings Workspace Terminals Launches Activity Ledger Harnesses Sessions Viewer Atlas];
    plugins: Plugins [Settings Launches Ledger Services Activity Harnesses Sessions TabHost Jobs];
    updates: Updates [Terminals Docs Activity Services Sessions Jobs];
    machines: Machines [Settings Terminals Activity Harnesses Sessions TabHost Services Plugins Updates];
    toolset: Toolset [Settings Policy Terminals Workspace Ledger Docs Activity Usage Memory Library Services Harnesses Sessions Mail Viewer TabHost Comments Web Atlas Jobs Plugins Updates Machines];
    #[cfg(any(test, feature = "sim"))]
    probe: Probe [Settings Terminals Launches Ledger Activity Memory Harnesses];
}

macro_rules! views {
    ($( $field:ident $view:ident $($shown:ident)?: $($make:ident)::* $($(#[$m:meta])* + $($fill:ident)::*)*; )*) => {
        /// Builds one view. What a domain has no view of yet is left out.
        pub(crate) fn build(view: ViewName, see: &See<'_>, into: &mut Views) {
            match view { $( ViewName::$view => {
                into.$field = crate::$($make)::*(see).into();
                $( $(#[$m])* if let Some(view) = &mut into.$field { crate::$($fill)::*(see, view) } )*
            } )* }
            #[cfg(any(test, feature = "sim"))]
            crate::probe::comes_or_goes(view, see, into);
        }
        /// Whether it can name an agent, or a tab that one is in.
        pub(crate) fn names_agents(view: ViewName) -> bool {
            match view { $( $( ViewName::$view => stringify!($shown) == "shown", )? )* _ => false }
        }
        /// Which there are.
        pub(crate) fn there(views: &Views) -> Vec<ViewName> {
            [$( views.$field.is_some().then_some(ViewName::$view) ),*].into_iter().flatten().collect()
        }
        /// Moves one view, if it is there.
        pub(crate) fn take(view: ViewName, from: &mut Views, to: &mut Views) {
            match view { $( ViewName::$view => to.$field = from.$field.take().or_else(|| to.$field.take()), )* }
        }
    };
}
views! {
    // The first makes it. Where several domains know something of it, the others then fill in what is their own.
    //
    // **`shown` stands at each that names an agent, or a tab that one is in:** whoever makes it asks `activity::is_shown` of every one.
    // `Shown::check` holds that, after each turn of every test, and that one without this word names none to anybody. So whoever
    // puts the first agent into a view writes it here. Still to come are `chat`, `attention`, `jobs` and `atlas`,
    // and what names those tabs.
    projects Projects: workspace::projects + sessions::in_projects + memory::in_projects;
    sessions Sessions: sessions::sessions + comments::in_sessions;
    tabs Tabs shown: sessions::tabs + mail::in_tabs + tabhost::in_tabs;
    panes Panes shown: sessions::panes;
    agents Agents shown: activity::agents;
    history History: sessions::history;
    docs Docs: docs::docs;
    recoverable Recoverable: docs::recoverable;
    chat Chat: acp::chat;
    start Start: harness::in_start + machines::in_start;
    confirmations Confirmations shown: engine::questions + activity::in_confirmations + plugins::in_confirmations #[cfg(any(test, feature = "sim"))] + probe::in_confirmations;
    attention Attention: sessions::attention + ledger::in_attention + mail::in_attention + services::in_attention + jobs::in_attention;
    notifications Notifications shown: toolset::bell;
    workspaces Workspaces: machines::workspaces + workspace::in_workspaces;
    file_tree FileTree: workspace::file_tree + workspace::changes_in_file_tree;
    jobs Jobs: jobs::jobs;
    services Services: services::services;
    plugins Plugins: plugins::plugins;
    atlas Atlas: atlas::atlas;
    library Library: library::library;
    tools Tools: harness::tools;
    usage Usage: usage::usage;
    settings Settings: settings::settings + policy::in_settings + harness::in_settings + usage::in_settings + memory::in_settings + web::in_settings + jobs::in_settings
        + plugins::in_settings + machines::in_settings;
    status Status: updates::status + engine::in_status + harness::in_status;
    desk Desk: sessions::desk;
    navigation Navigation: sessions::navigation;
    client Client shown: views::client;
    actions Actions: views::actions;
}

/// Whose each command is: the highest domain's that it touches. So one that names a tab or a session stands in `sessions` or
/// above it. News that comes from above lifts none: `wait` stands where they are kept, and `mail` puts its own there. (The
/// compiler looks that each is here once, and `scripts/check-rust-domains.py` that its handler is in that domain's folder.)
macro_rules! commands {
    ($( $domain:ident: $($command:ident)*; )*) => {
        pub(crate) fn handlers(command: &Command) -> &dyn AnyCommand {
            match command { $( $( Command::$command(command) => command, )* )* }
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
    memory: MemorySearch MemoryOpen MemoryNote MemoryForget MemoryPin MemoryLock MemoryMove MemoryUndo MemorySql MemoryRebuild MemorySetEnabled MemorySetRetention
        MemoryLinkProjects ConversationSearch;
    library: SkillList SkillWrite SkillLint SkillGraduate SkillScope SkillTrust SkillVerify SkillRemove SkillPurge SkillRecordUse SkillAdopt AgentProfileList
        AgentProfileSet AgentProfileCreate AgentProfileClone AgentProfileRemove AgentProfileArchive AgentProfilePurge AgentProfileAdopt LibraryInstructions
        LibraryInstructionsSet LibraryInstructionsAdopt LibraryInstructionPlan LibraryInstructionApply LibraryTools LibraryToolActivate LibraryToolPolicy
        LibraryPromptCreate LibraryTemplateSave LibraryTemplateApply LibraryTemplateSync LibraryTemplateUnlink LibraryAdoptions LibraryAdoptionRestore
        LibraryAdoptionPurge;
    services: ServiceList ServiceLogs ServiceStart ServiceStop ServiceRestart ServiceSave ServiceDelete;
    harness: AgentInstall AgentConfigure AgentConfigureReset AgentExtension AgentCapabilities AgentRuleList AgentRuleSet AgentRuleApprove AgentRuleReject
        AgentRuleRemove AgentAccountAdd AgentAccountRemove AgentAccountRename AgentAccountSetDefault AgentReloadLater AgentDismissBanner SetupOpen
        SetupRefreshShellEnv FolderSet;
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
    plugins: PluginList PluginCheck PluginReload PluginPropose PluginApprove PluginApproveRemotePanel PluginRevokeRemotePanel PluginDisable PluginRevert
        PluginOpen PluginSetEnabled PluginPauseAll PluginAllowHideRows PluginAction PluginRegisterAction PluginReport PluginPrompt PluginPromptReply
        PluginExec PluginExecStatus PluginExecCancel PluginBarSet PluginBarRemove PluginStyleSet PluginStyleClear PluginStore GrantUndoGroup;
    updates: UpdateCheck UpdateSkip UpdateLater UpdateDownload UpdateInstall UpdateSetCheck Quit;
    machines: MachineSetEnabled MachineSetReachable MachinePair MachineUpdate MachineRepair MachineRemove MachineRename MachineConnect MachineOpenPage
        SessionMarkAllRead ConversationResumeCopy;
    toolset: StateGet Help NoticeList NoticeMarkRead NoticeClear NoticePost AtlasOverview;
}

/// What names another machine's things is done there (`machines::pass_on`), but for these: they are about what is shown at
/// this one, or copied and opened here, or go from this one to the other. Each looks itself whether what it names fits
/// together. (W4-G completes the list.)
pub(crate) const fn stays_here(command: CommandName) -> bool {
    use CommandName::*;
    matches!(command, ProjectSelect | SessionFocus | TerminalCopySelection | TerminalOpenLink | ConversationResumeCopy)
}

/// Whoever stands above `workspace` and knows something of its folders: what is kept for a project, and which conversations there are.
pub(crate) const ABOVE_FOLDERS: &[&dyn workspace::Above] = &[
    &docs::InFolders,
    #[cfg(test)]
    &workspace::proofs::FirstReader,
];

/// Whoever has rules for what a file may say, and stands above `docs`. Each is asked before a document is saved.
pub(crate) const RULES_FOR_FILES: &[&dyn docs::Rules] = &[
    #[cfg(test)]
    &docs::proofs::NoTabs,
];

/// Whoever has something in a tab that would go with it, and stands above `sessions`. Each is asked before one closes.
pub(crate) const IN_TABS: &[&dyn sessions::InTabs] = &[&comments::InClosing];

/// Whoever stands above `activity` and has something to tell an agent at its start, in the order in which it is told it: first the
/// instructions of a harness that reads them from no file (`library`, W4-C; `harness`, W3-C), then what is remembered (`memory`, W3-D).
pub(crate) const TOLD_AT_START: &[&dyn activity::AtItsStart] = &[];

/// Whoever stands above `activity` and keeps what an agent asked somebody else, so that it can wait for the answer: `mail` (W4-E).
pub(crate) const ANSWERED_ABOVE: &[&dyn activity::Answered] = &[
    #[cfg(any(test, feature = "sim"))]
    &crate::probe::Above,
];

/// Whoever stands above `activity` and has the tabs, so that it can watch one without an agent: `sessions`.
pub(crate) const TABS: &[&dyn activity::Tabs] = &[
    #[cfg(any(test, feature = "sim"))]
    &crate::probe::Above,
];

/// Whom Deckhand can start: each adapter of a coding agent's program. They stand above `harness`, which asks here for the one that a
/// wish names.
pub(crate) const ADAPTERS: &[&dyn harness::Harness] = &[
    #[cfg(test)]
    &harness::scripted::NAMES,
    #[cfg(test)]
    &harness::scripted::SILENT,
];
