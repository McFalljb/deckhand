//! What all domains share: who may use whom, which view is whose, and which command is whose. A lane finds its names here
//! already, each leading into its own folder.

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::Command,
    view::{ViewName, Views},
};

use crate::{
    engine::{Cx, Now, command::AnyCommand},
    model::{
        Domain,
        rows::{State, Table},
    },
    views::See,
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
            pub(crate) fn check(&self) {
                $( $(#[$m])* <crate::$name::$state as Domain>::check(self); )*
            }
        }
        pub(crate) const STARTS: &[fn(&mut Cx<'_>)] = &[$( $(#[$m])* <crate::$name::$state as Domain>::start ),*];
        type Next = fn(&Model, Now) -> Option<Moment>;
        pub(crate) const DUES: &[(Next, fn(&mut Cx<'_>))] = &[
            (|model, now| model.engine.next(now), <crate::engine::Own as Domain>::due),
            $( $(#[$m])* (|model, now| model.$name.next(now), <crate::$name::$state as Domain>::due) ),*
        ];
        pub(crate) fn hear(cx: &mut Cx<'_>, news: &News) {
            $( $(#[$m])* if matches!(news, News::Links(_) $(| News::$uses(_))*) { <crate::$name::$state as Domain>::hear(cx, news) } )*
        }
    };
}
domains! {
    // Each may call those on its line, and hears their news. They stand above it.
    settings: Settings [];
    policy: Policy [];
    terminal: Terminals [];
    workspace: Workspace [Settings Policy];
    ledger: Ledger [Policy Workspace];
    docs: Docs [Workspace];
    activity: Activity [Settings Terminals];
    usage: Usage [Settings Activity];
    memory: Memory [Settings Workspace Ledger];
    library: Library [Workspace Ledger];
    services: Services [Workspace Terminals Activity Ledger];
    harness: Harness [Settings Policy Terminals Workspace Ledger Activity Usage Memory Library];
    acp: Acp [Terminals Activity Harness];
    claude: Claude [Terminals Activity Usage Memory Harness];
    agents: Agents [Terminals Activity Usage Memory Harness Acp];
    pi: Pi [Terminals Activity Usage Memory Harness];
    acp_harness: AcpHarness [Activity Harness Acp];
    sessions: Sessions [Settings Workspace Docs Terminals Activity Harness];
    mail: Mail [Workspace Activity Harness Sessions];
    viewer: Viewer [Workspace Docs Sessions];
    tabhost: TabHost [Workspace Terminals Activity Sessions];
    comments: Comments [Docs Activity Harness Sessions TabHost];
    web: Web [Docs Activity Sessions TabHost];
    atlas: Atlas [Memory Ledger Harness Activity Sessions];
    jobs: Jobs [Workspace Terminals Activity Ledger Harness Sessions];
    plugins: Plugins [Settings Ledger Services Activity Harness Sessions TabHost Jobs];
    updates: Updates [Terminals Docs Activity Sessions Jobs];
    machines: Machines [Settings Terminals Activity Harness Sessions TabHost Services Plugins Updates];
    toolset: Toolset [Settings Policy Terminals Workspace Ledger Docs Activity Usage Memory Library Services Harness Sessions Mail Viewer TabHost Comments Web Atlas Jobs Plugins Updates Machines];
    #[cfg(test)]
    probe: Probe [Activity];
}

macro_rules! views {
    ($( $field:ident $view:ident: $($build:ident)::*; )*) => {
        /// Builds one view. What a domain has no view of yet is left out.
        pub(crate) fn build(view: ViewName, see: &See<'_>, into: &mut Views) {
            match view { $( ViewName::$view => into.$field = crate::$($build)::*(see).into(), )* }
        }
        /// Moves one view, if it is there.
        pub(crate) fn take(view: ViewName, from: &mut Views, to: &mut Views) {
            match view { $( ViewName::$view => to.$field = from.$field.take().or_else(|| to.$field.take()), )* }
        }
    };
}
views! {
    projects Projects: workspace::projects;
    sessions Sessions: sessions::sessions;
    tabs Tabs: sessions::tabs;
    panes Panes: sessions::panes;
    agents Agents: activity::agents;
    history History: sessions::history;
    docs Docs: docs::docs;
    recoverable Recoverable: docs::recoverable;
    chat Chat: acp::chat;
    start Start: harness::start;
    confirmations Confirmations: engine::questions;
    attention Attention: sessions::attention;
    notifications Notifications: activity::bell;
    workspaces Workspaces: machines::workspaces;
    file_tree FileTree: workspace::file_tree;
    jobs Jobs: jobs::jobs;
    services Services: services::services;
    plugins Plugins: plugins::plugins;
    atlas Atlas: atlas::atlas;
    library Library: library::library;
    tools Tools: harness::tools;
    usage Usage: usage::usage;
    settings Settings: settings::settings;
    status Status: updates::status;
    desk Desk: sessions::desk;
    navigation Navigation: sessions::navigation;
    client Client: views::client;
    actions Actions: sessions::actions;
}

macro_rules! commands {
    ($( $domain:ident: $($command:ident)*; )*) => {
        pub(crate) fn handlers(command: &Command) -> &dyn AnyCommand {
            match command { $( $( Command::$command(command) => command, )* )* }
        }
        /// Which domain has which command, for the check against the parity list.
        #[cfg(test)]
        pub(crate) const COMMANDS: &[(&str, &[deckhand_protocol::command::CommandName])] = &[$( (stringify!($domain), &[$( deckhand_protocol::command::CommandName::$command ),*]) ),*];
    };
}
commands! {
    engine: ConfirmAccept ConfirmCancel RequestCancel RequestOutcome Help StateGet;
    settings: SettingSet SetupOpen FolderSet;
    policy: PolicySet StandingApprovalAdd StandingApprovalRevoke;
    terminal: TerminalSendText TerminalCopySelection TerminalOpenLink HolderReplace HolderRecover HolderRestart SetupRefreshShellEnv;
    workspace: ProjectAdd ProjectSelect ProjectRename ProjectForgetMissing ProjectRescan WorkspaceOpen WorkspaceForget WorktreeList WorktreeRemove WorktreeSession
        ViewExpandRow FileList FileFind FileSearch FileCreate FileCreateFolder FileMove FileCopy FileTrash FileRestore FileRevealOutside FileCopyPath FileTreeExpand
        FileTreeCollapseAll FileTreeReveal FileTreeSetRoot FileTreeFilter FileTreeHideIgnored FileTreePage ChangesList ChangesSelect ChangesStage ChangesUnstage
        ChangesDiscard ChangesCommit ChangesDiffFile DockCreate DockList DockAddResource DockRemoveResource DockRecipeSave DockRecipeDelete;
    ledger: LedgerList LedgerCheck LedgerRecord LedgerUndo ProposalList ProposalApprove ProposalDismiss ProposalRejected ProposalRestore GrantCreate GrantList GrantPause
        GrantResume GrantRevoke GrantNarrow GrantUndoGroup;
    docs: DocOpen DocEdit DocSave DocReload DocKeep DocCompare DocUndo DocRedo DocClose DocRecover DocImage DocState DocGoto DocWrap DocViewSource DocScroll;
    activity: NoticeList NoticeMarkRead NoticeClear NoticePost AgentReport AgentStatus AgentList AgentWatch AgentUnwatch AskAnswer Wait AskUser;
    usage: UsageRefresh UsageSetSources;
    memory: MemorySearch MemoryOpen MemoryNote MemoryForget MemoryPin MemoryLock MemoryMove MemorySql MemoryRebuild MemorySetEnabled MemorySetRetention MemoryLinkProjects
        ConversationSearch;
    library: SkillList SkillWrite SkillLint SkillGraduate SkillScope SkillTrust SkillVerify SkillRemove SkillPurge SkillRecordUse SkillAdopt AgentProfileList
        AgentProfileSet AgentProfileCreate AgentProfileClone AgentProfileRemove AgentProfileArchive AgentProfilePurge AgentProfileAdopt LibraryInstructions
        LibraryInstructionsSet LibraryInstructionsAdopt LibraryInstructionPlan LibraryInstructionApply LibraryTools LibraryToolActivate LibraryToolPolicy
        LibraryPromptCreate LibraryTemplateSave LibraryTemplateApply LibraryTemplateSync LibraryTemplateUnlink LibraryAdoptions LibraryAdoptionRestore
        LibraryAdoptionPurge;
    services: ServiceList ServiceLogs ServiceStart ServiceStop ServiceRestart ServiceSave ServiceDelete;
    harness: AgentInstall AgentConfigure AgentConfigureReset AgentExtension AgentCapabilities AgentRuleList AgentRuleSet AgentRuleApprove AgentRuleReject AgentRuleRemove
        AgentAccountAdd AgentAccountRemove AgentAccountRename AgentAccountSetDefault PanelSet PanelRemove PanelAction AgentReloadLater AgentDismissBanner;
    sessions: SessionOpen SessionFocus SessionShowNone SessionNextNeedingYou SessionClose SessionHide SessionPin SessionMarkUnread SessionMarkAllRead ConversationInfo
        ConversationRename ConversationResumeCopy ConversationReceiveCopy ShellOpen TabClose TabFocus TabKeep TabMove PaneSplit PaneClose PaneFocus PaneResize
        PaneEqualize PaneZoom ViewFocus ViewLayout ViewPanel ViewPanelCollapse ViewSidebar ViewFold ViewSort ViewFilter ViewLeftTab ViewPageDetail AgentStart AgentResume
        AgentStop AgentRestart AgentReload;
    mail: AgentSend AgentReply AgentInbox AgentMailApprove AgentMailCancel AgentMailDrop AgentMute AgentHeld ActionItemSet ActionItemAnswer;
    viewer: FileOpen FileShow ChangesOpen DocOpenMarkdown DocFollowLink;
    tabhost: BrowserOpen BrowserNavigate BrowserBack BrowserForward BrowserReload BrowserStop BrowserTabs BrowserRead BrowserScreenshot BrowserWait BrowserConsole
        BrowserNetwork BrowserClick BrowserHover BrowserType BrowserPress BrowserScroll BrowserSelect BrowserUpload BrowserZoom BrowserFind BrowserFindClose BrowserEdit
        BrowserDevtools BrowserOpenOutside BrowserDownload BrowserAnswerDialog BrowserAnswerPermission BrowserAnswerPopup BrowserAnswerUpload BrowserStopAgent
        BrowserTakeOver AppOpen AppList AppRestart AppInput AppEvents AppCall AppScreenshot AppInspect;
    comments: CommentAdd CommentEdit CommentDelete CommentResolve CommentClear CommentSend CommentKeep CommentList CommentTake;
    web: WebSetAccess WebSetListen WebPair WebDevices WebRevoke;
    atlas: AtlasShow AtlasStart AtlasPickModel AtlasSetModel AtlasSetName AtlasOverview AtlasDraft;
    jobs: JobList JobRuns JobReport JobFollowUp JobRun JobStop JobPause JobResume JobSave JobCreate JobMarkRead JobSetEnabled JobTrash JobSetOwner JobOpen JobSetPiPath
        JobSetLimits ViewJobForm;
    plugins: PluginList PluginCheck PluginReload PluginPropose PluginApprove PluginApproveRemotePanel PluginRevokeRemotePanel PluginDisable PluginRevert PluginOpen
        PluginSetEnabled PluginPauseAll PluginAllowHideRows PluginAction PluginRegisterAction PluginReportError PluginPrompt PluginPromptReply PluginExec PluginExecStatus
        PluginExecCancel PluginBarSet PluginBarRemove PluginStyleSet PluginStyleClear PluginStore;
    updates: UpdateCheck UpdateSkip UpdateLater UpdateDownload UpdateInstall UpdateSetCheck Quit TokenCopyControl;
    machines: MachineSetEnabled MachineSetReachable MachinePair MachineUpdate MachineRepair MachineRemove MachineRename MachineConnect MachineOpenPage;
}
