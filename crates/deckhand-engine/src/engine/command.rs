//! What a command is to the engine: what it is about, what would be lost with it, and what it does.

use deckhand_protocol::{
    authority::{About, Is, Target, row},
    command::{Command, CommandArgs, CommandName, Wire},
    error::{ErrorCode, Refusal},
    id::{AskId, MachineId},
    json::Typed,
    message::{Final, WithReply},
    policy::Reach,
};
use serde::Serialize;
use std::{marker::PhantomData, rc::Rc};

use super::cx::Cx;

/// What a command, or a step of one, comes to. **Refused, it has changed nothing:** the engine takes back what it did.
pub type Outcome<R> = Result<Answer<R>, Refusal>;
#[must_use = "what waits is returned: `return cx.wait(…)`"]
pub enum Answer<R> {
    Now(R),
    /// It waits for something, and its next step answers. Only `Cx` makes one.
    Later(Later),
}
pub struct Later(pub(super) Option<AskId>);

impl<R> From<R> for Answer<R> {
    fn from(reply: R) -> Self {
        Self::Now(reply)
    }
}

/// What would be lost. The user agrees to it by its value, whatever the words are by then: a title may move on, and the
/// program that would end stays the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    pub(super) what: Vec<String>,
    pub(super) words: String,
}
impl Warning {
    /// `what`: for example the child and its program. A sentence follows, for the user.
    pub fn new(what: &impl Serialize, words: impl Into<String>) -> Self {
        Self { what: vec![serde_json::to_string(what).expect("ids, names and numbers")], words: words.into() }
    }
    /// Several of a kind in one sentence, as in *3 programs end: …*. Whoever agrees to it agrees to each of them.
    pub fn of<T: Serialize>(what: impl IntoIterator<Item = T>, words: impl Into<String>) -> Self {
        let one = |it: T| serde_json::to_string(&it).expect("ids, names and numbers");
        Self { what: what.into_iter().map(one).collect(), words: words.into() }
    }
    /// All of them in one question. Whoever agrees to it agrees to each, also if by then another has gone.
    pub fn all(them: impl IntoIterator<Item = Self>) -> Option<Self> {
        them.into_iter().reduce(|all, it| Self { what: [all.what, it.what].concat(), words: format!("{} {}", all.words, it.words) })
    }
    /// Losses that have gone away need no new decision. Titles and other display words may change.
    pub fn covers(&self, now: &Self) -> bool {
        Self::covers_keys(&self.what, &now.what)
    }
    pub(super) fn covers_keys(agreed: &[String], now: &[String]) -> bool {
        now.iter().all(|key| agreed.contains(key))
    }
    /// Binds an additional value (e.g. exact session membership or composer revision) to this warning
    /// without altering the user-facing text. If the bound value changes, prior approval no longer covers it.
    pub fn bind(mut self, value: &impl Serialize) -> Self {
        self.what.push(serde_json::to_string(value).expect("ids, names and numbers"));
        self
    }
}

/// Whether a command changes nothing at all: not the model, a file, a page or what somebody sees. The table of authority
/// says it of some, and doesn't of others that look like these. When in doubt, no: such a command counts as acting, and others
/// are told of it.
pub(crate) const fn only_looks(command: CommandName) -> bool {
    use CommandName::*;
    matches!(
        command,
        // the desk, agents and comments
        StateGet | Help | RequestOutcome | NoticeList | ConversationSearch | ConversationInfo | WorktreeList | WebDevices | AtlasOverview
            | AgentStatus | AgentList | ActionItemList | AgentCapabilities | AgentRuleList | Wait | CommentList
            // files, pages and apps
            | FileList | FileFind | FileSearch | DocCompare | DocImage | DocState | ChangesList | DockList
            | BrowserTabs | BrowserRead | BrowserScreenshot | BrowserWait | BrowserConsole | BrowserNetwork | AppList | AppEvents | AppScreenshot
            // memory, the library, jobs and plugins
            | MemorySearch | MemoryOpen | MemoryTimeline | MemorySql | SkillList | SkillLint | AgentProfileList | LibraryTools | LibraryInstructions | LibraryInstructionPlan | LibraryAdoptions
            | LedgerList | ProposalList | ProposalRejected | GrantList
            | JobList | JobRuns | JobReport | ServiceList | ServiceLogs | PluginList | PluginCheck | PluginExecStatus
    )
}
/// What the table says of a command and what this list says of it fit together.
const _: () = {
    let mut i = 0;
    while i < CommandName::ALL.len() {
        let command = CommandName::ALL[i];
        assert!(!only_looks(command) || row(command).act.is_none() && !row(command).lasts(), "a command that changes something only looks");
        i += 1;
    }
};

/// Decision for an explicit remote target. An omitted target never means a paired machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Remote {
    Here,
    Pass,
    Refuse,
}

pub const fn remote(command: CommandName) -> Remote {
    use CommandName::*;
    match command {
        ProjectSelect | SessionFocus | TerminalCopySelection | TerminalOpenLink | ConversationResumeCopy | PluginApproveRemotePanel => Remote::Here,
        ConfirmAccept
        | ConfirmCancel
        | RequestCancel
        | RequestOutcome
        | SettingSet
        | UiLookSet
        | TokenCopyControl
        | PolicySet
        | StandingApprovalAdd
        | StandingApprovalRevoke
        | HolderReplace
        | HolderRecover
        | HolderRestart
        | WorkspaceOpen
        | WorkspaceForget
        | FolderSet
        | ProjectForgetMissing
        | ProjectRescan
        | ConversationReceiveCopy
        | SessionShowNone
        | SessionNextNeedingYou
        | SessionMarkAllRead
        | AgentReport
        | AskUser
        | FileRevealOutside
        | FileCopyPath
        | DockList
        | DockAddResource
        | DockRemoveResource
        | DockRecipeSave
        | DockRecipeDelete
        | GrantCreate
        | GrantPause
        | GrantResume
        | GrantRevoke
        | GrantNarrow
        | GrantUndoGroup
        | WebSetAccess
        | WebSetListen
        | WebPair
        | WebDevices
        | WebRevoke
        | AtlasShow
        | AtlasStart
        | AtlasPickModel
        | AtlasSetModel
        | AtlasSetName
        | AtlasDraft
        | PluginRevokeRemotePanel
        | PluginRegisterAction
        | PluginReport
        | PluginExec
        | PluginExecStatus
        | PluginExecCancel
        | PluginBarSet
        | PluginBarRemove
        | PluginStyleSet
        | PluginStyleClear
        | PluginPrompt
        | PluginPromptReply
        | PluginStore
        | PluginReload
        | PluginSetEnabled
        | PluginPauseAll
        | PluginAllowHideRows
        | UpdateCheck
        | UpdateSkip
        | UpdateLater
        | UpdateDownload
        | UpdateInstall
        | UpdateSetCheck
        | Quit
        | MachineSetEnabled
        | MachineSetReachable
        | MachinePair
        | MachineUpdate
        | MachineRepair
        | MachineRemove
        | MachineRename
        | MachineConnect
        | MachineOpenPage
        | NoticePost => Remote::Refuse,
        ProjectAdd
        | ProjectRename
        | WorktreeList
        | FileList
        | FileFind
        | FileSearch
        | FileCreate
        | FileCreateFolder
        | FileMove
        | FileCopy
        | FileTrash
        | FileRestore
        | FileTreeExpand
        | FileTreeCollapseAll
        | FileTreeSetRoot
        | FileTreeFilter
        | FileTreeHideIgnored
        | FileTreePage
        | LedgerList
        | LedgerCheck
        | LedgerRecord
        | LedgerUndo
        | ProposalList
        | ProposalApprove
        | ProposalDismiss
        | ProposalRejected
        | ProposalRestore
        | GrantList
        | DocOpen
        | DocEdit
        | DocSave
        | DocReload
        | DocKeep
        | DocCompare
        | DocUndo
        | DocRedo
        | DocClose
        | DocRecover
        | DocImage
        | DocState
        | AgentStatus
        | AgentList
        | AgentWatch
        | AgentUnwatch
        | AskAnswer
        | Wait
        | UsageRefresh
        | UsageSetSources
        | MemorySearch
        | MemoryOpen
        | MemoryNote
        | MemoryLog
        | MemoryTimeline
        | MemoryNap
        | MemoryForget
        | MemoryForgetBlock
        | MemoryPin
        | MemoryLock
        | MemoryMove
        | MemoryUndo
        | MemorySql
        | MemoryExport
        | MemoryRebuild
        | MemorySetEnabled
        | MemorySetRetention
        | MemoryLinkProjects
        | ConversationSearch
        | SkillList
        | SkillWrite
        | SkillLint
        | SkillGraduate
        | SkillScope
        | SkillTrust
        | SkillVerify
        | SkillRemove
        | SkillPurge
        | SkillRecordUse
        | SkillAdopt
        | AgentProfileList
        | AgentProfileSet
        | AgentProfileCreate
        | AgentProfileClone
        | AgentProfileRemove
        | AgentProfileArchive
        | AgentProfilePurge
        | AgentProfileAdopt
        | LibraryInstructions
        | LibraryInstructionsSet
        | LibraryInstructionsAdopt
        | LibraryInstructionPlan
        | LibraryInstructionApply
        | LibraryTools
        | LibraryToolActivate
        | LibraryToolPolicy
        | LibraryPromptCreate
        | LibraryTemplateSave
        | LibraryTemplateApply
        | LibraryTemplateSync
        | LibraryTemplateUnlink
        | LibraryAdoptions
        | LibraryAdoptionRestore
        | LibraryAdoptionPurge
        | ServiceList
        | ServiceLogs
        | ServiceStart
        | ServiceStop
        | ServiceRestart
        | ServiceSave
        | ServiceDelete
        | AgentInstall
        | AgentConfigure
        | AgentConfigureReset
        | AgentExtension
        | AgentCapabilities
        | AgentRuleList
        | AgentRuleSet
        | AgentRuleApprove
        | AgentRuleReject
        | AgentRuleRemove
        | AgentAccountAdd
        | AgentAccountRemove
        | AgentAccountRename
        | AgentAccountSetDefault
        | AgentReloadLater
        | SetupOpen
        | SetupRefreshShellEnv
        | AgentDismissBanner
        | SessionOpen
        | SessionClose
        | SessionHide
        | SessionPin
        | SessionMarkUnread
        | ConversationInfo
        | ConversationRename
        | ShellOpen
        | TabClose
        | TabFocus
        | TabKeep
        | TabMove
        | PaneSplit
        | PaneClose
        | PaneFocus
        | PaneResize
        | PaneEqualize
        | PaneZoom
        | ViewFocus
        | ViewLayout
        | ViewPanel
        | ViewPanelCollapse
        | ViewSidebar
        | ViewFold
        | ViewSort
        | ViewFilter
        | ViewLeftTab
        | ViewPageDetail
        | AgentStart
        | AgentResume
        | AgentInterrupt
        | AgentStop
        | AgentRestart
        | AgentReload
        | WorktreeRemove
        | WorktreeSession
        | ViewExpandRow
        | TerminalSendText
        | DockCreate
        | AgentSend
        | AgentReply
        | AgentInbox
        | AgentMailApprove
        | AgentMailCancel
        | AgentMailDrop
        | AgentMute
        | AgentHeld
        | ActionItemSet
        | ActionItemWithdraw
        | ActionItemList
        | ActionItemAnswer
        | PanelSet
        | PanelRemove
        | PanelAction
        | FileOpen
        | FileShow
        | ChangesOpen
        | DocOpenMarkdown
        | DocFollowLink
        | ChangesList
        | ChangesSelect
        | ChangesStage
        | ChangesUnstage
        | ChangesDiscard
        | ChangesCommit
        | ChangesDiffFile
        | FileTreeReveal
        | DocGoto
        | DocWrap
        | DocViewSource
        | DocScroll
        | BrowserOpen
        | BrowserNavigate
        | BrowserBack
        | BrowserForward
        | BrowserReload
        | BrowserStop
        | BrowserTabs
        | BrowserRead
        | BrowserScreenshot
        | BrowserWait
        | BrowserConsole
        | BrowserNetwork
        | BrowserClick
        | BrowserHover
        | BrowserType
        | BrowserPress
        | BrowserScroll
        | BrowserSelect
        | BrowserUpload
        | BrowserZoom
        | BrowserFind
        | BrowserFindClose
        | BrowserEdit
        | BrowserDevtools
        | BrowserOpenOutside
        | BrowserDownload
        | BrowserAnswerDialog
        | BrowserAnswerPermission
        | BrowserAnswerPopup
        | BrowserAnswerUpload
        | BrowserStopAgent
        | BrowserTakeOver
        | AppOpen
        | AppList
        | AppRestart
        | AppInput
        | AppEvents
        | AppCall
        | AppScreenshot
        | AppInspect
        | CommentAdd
        | CommentEdit
        | CommentDelete
        | CommentResolve
        | CommentClear
        | CommentSend
        | CommentKeep
        | CommentList
        | CommentTake
        | JobList
        | JobRuns
        | JobReport
        | JobFollowUp
        | JobRun
        | JobStop
        | JobPause
        | JobResume
        | JobSave
        | JobCreate
        | JobMarkRead
        | JobSetEnabled
        | JobTrash
        | JobSetOwner
        | JobOpen
        | JobSetPiPath
        | JobSetLimits
        | ViewJobForm
        | PluginList
        | PluginCheck
        | PluginPropose
        | PluginApprove
        | PluginDisable
        | PluginRevert
        | PluginOpen
        | PluginAction
        | StateGet
        | Help
        | NoticeList
        | NoticeMarkRead
        | NoticeClear
        | AtlasOverview => Remote::Pass,
    }
}

pub const fn stays_here(command: CommandName) -> bool {
    matches!(remote(command), Remote::Here)
}

/// Whether an agent's `Ask` about this command becomes a proposal instead of a question.
/// Every command about a library item does (except `skill.verify`, which stays a question),
/// and `agent.send` holds the message awaiting approval as its own proposal.
pub const fn proposes(command: CommandName) -> bool {
    (matches!(row(command).about, About::LibraryItem) && !matches!(command, CommandName::SkillVerify)) || matches!(command, CommandName::AgentSend)
}

/// What a domain writes for each of its commands. **`Of` is that domain, by its state:** `impl Handle<Settings> for SettingSet`. (Both the
/// command and this are of another package, so without it no domain could.)
pub trait Handle<Of>: CommandArgs {
    /// Before asking for approval, this command needs a read-only look. It must call `Cx::confirm` with what it found.
    const PREFLIGHT: bool = false;
    /// What it is about, as the core knows it. The policy decides by it, before the first step and before each later one.
    /// Left out where there is nothing to look up; elsewhere it doesn't build without.
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        const { assert!(matches!(row(Self::NAME).about, About::Itself | About::Deckhand), "this command is about something: look it up") };
        Ok(if row(Self::NAME).about == About::Itself { Target::ITSELF } else { Target::new(Reach::OwnSession, Is::Deckhand) })
    }
    /// What would be lost, whoever asks. Then the user is asked first.
    fn warns(&self, _: &Cx<'_>) -> Option<Warning> {
        None
    }
    /// What it does, for a question to the user. **Their yes is to these very words,** and the command is refused once they are others.
    /// So where a request names something by another name, like the agent of a tab, say here by its own id what that is now; and say
    /// nothing that can change without being something else: no title, no count, no time, nor what the command itself changes between two
    /// of its steps. (What would be lost, `warns` says.)
    fn asks(&self, _: &Cx<'_>) -> String {
        Self::NAME.about().into()
    }
    /// An agent wasn't allowed to do this at once, and it is about a library item: record a proposal in the user's Inbox
    /// instead of running or asking a question. Left out where the command never proposes; elsewhere it doesn't build without.
    fn propose(self, _: &mut Cx<'_>) -> Outcome<Self::Reply> {
        const { assert!(!proposes(Self::NAME), "this command is about a library item: write `propose`") };
        Err(Refusal::new(ErrorCode::Internal, "This command doesn't propose."))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Self::Reply>;
}

/// An answer, whatever command it is of.
pub enum Told {
    Reply(Final),
    Later,
    /// The user is asked first.
    Asks(AskId),
}
pub trait AnyCommand {
    fn preflight(&self) -> bool {
        false
    }
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal>;
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning>;
    fn asks(&self, cx: &Cx<'_>) -> String;
    fn propose(&self, cx: &mut Cx<'_>) -> Result<Told, Refusal>;
    fn run(&self, cx: &mut Cx<'_>) -> Result<Told, Refusal>;
}
/// This command, as its domain has it.
struct By<'a, C, Of>(&'a C, PhantomData<fn() -> Of>);
pub fn by<Of: 'static, C: Handle<Of>>(command: &C) -> Box<dyn AnyCommand + '_> {
    Box::new(By::<C, Of>(command, PhantomData))
}
impl<C: Handle<Of>, Of> AnyCommand for By<'_, C, Of> {
    fn preflight(&self) -> bool {
        C::PREFLIGHT
    }
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        Handle::about(self.0, cx)
    }
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        Handle::warns(self.0, cx)
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        Handle::asks(self.0, cx)
    }
    fn propose(&self, cx: &mut Cx<'_>) -> Result<Told, Refusal> {
        Handle::propose(self.0.clone(), cx).map(told)
    }
    fn run(&self, cx: &mut Cx<'_>) -> Result<Told, Refusal> {
        Handle::run(self.0.clone(), cx).map(told)
    }
}
pub fn told<R: Wire>(answer: Answer<R>) -> Told {
    match answer {
        Answer::Now(reply) => Told::Reply(Final::Ok(WithReply { reply: Typed::of(&reply) })),
        Answer::Later(Later(ask)) => ask.map_or(Told::Later, Told::Asks),
    }
}

/// The commands of a domain, in its `impl Domain`: `commands! { SettingSet TokenCopyControl }`.
#[macro_export]
macro_rules! commands {
    ($($command:ident)*) => {
        fn command(command: &deckhand_protocol::command::Command) -> Option<Box<dyn $crate::engine::command::AnyCommand + '_>> {
            match command {
                $( deckhand_protocol::command::Command::$command(it) => Some($crate::engine::command::by::<Self, _>(it)), )*
                _ => None,
            }
        }
    };
}
pub use commands;

/// Commands that a domain doesn't have yet, by the protocol's modules. Whoever builds one takes its name out of the list
/// and writes its `Handle`.
///
/// A domain that has a `stubs!`, an empty one too, is half built: its line in `domains!` can name some that it doesn't use yet.
/// Without one, `scripts/check-rust-domains.py` wants each of them used.
#[macro_export]
macro_rules! stubs {
    () => {};
    ($of:ident; $( $module:ident: $($command:ident)*; )*) => { $crate::engine::command::stubs! { @each $of; $( $( $module $command )* )* } };
    (@each $of:ident; $( $module:ident $command:ident )*) => { $(
        impl $crate::engine::Handle<$of> for deckhand_protocol::command::$module::$command {
            fn about(&self, _: &$crate::engine::Cx<'_>) -> Result<deckhand_protocol::authority::Target, deckhand_protocol::error::Refusal> {
                Err($crate::engine::command::not_built(<Self as deckhand_protocol::command::CommandArgs>::NAME))
            }
            fn propose(self, _: &mut $crate::engine::Cx<'_>) -> $crate::engine::Outcome<Self::Reply> {
                Err($crate::engine::command::not_built(<Self as deckhand_protocol::command::CommandArgs>::NAME))
            }
            fn run(self, _: &mut $crate::engine::Cx<'_>) -> $crate::engine::Outcome<Self::Reply> {
                Err($crate::engine::command::not_built(<Self as deckhand_protocol::command::CommandArgs>::NAME))
            }
        }
    )* };
}
pub use stubs;
#[cfg(test)]
stubs! {} // (one that has none of its own left, and another lane still builds a part)
/// What a command is about when nobody here knows more of it: whatever asks for the most.
pub const fn unknown(command: CommandName) -> Is {
    match row(command).about {
        About::Itself => Is::Itself,
        About::Deckhand => Is::Deckhand,
        About::Thing => Is::Thing { started: false, taken_over: true },
        About::Shared => Is::Shared,
        About::NewNote => Is::NewNote { pinned: true },
        About::LibraryItem => Is::LibraryItem { granted: false },
        About::Agent => Is::Agent { started: false, taken_over: true, muted: false, other_account: true, atlas: false },
        // (only one that goes on has an account already)
        About::NewAgent => Is::NewAgent { beside: true, started: false, other_account: matches!(command, CommandName::AgentResume) },
        About::Reload => Is::Reload { several: true, other_account: true },
        // (more may restart several than one)
        About::Restart => Is::Restart { several: false, other_account: true },
        About::Job => Is::Job,
        About::JobText => Is::JobText { beyond_author: true },
        About::App => Is::App { listed: false },
        About::Setting => Is::Setting { guarded: true, window: true },
        About::HarnessSetting => Is::HarnessSetting { guarded: true, weakens: true },
        About::Extent => Is::Extent { wide: true },
    }
}

/// A command that names things of another machine. This side's gate decides about it like about any other, and only then
/// is it passed on.
pub(super) struct Elsewhere {
    pub machine: MachineId,
    pub command: Rc<Command>,
}
impl AnyCommand for Elsewhere {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        Ok((cx.model.above().machines.about)(cx.model, self.machine, &self.command))
    }
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        (cx.model.above().machines.warning)(cx.model, self.machine, &self.command)
    }
    fn asks(&self, _: &Cx<'_>) -> String {
        self.command.name().about().into()
    }
    fn propose(&self, _: &mut Cx<'_>) -> Result<Told, Refusal> {
        Err(Refusal::new(ErrorCode::Internal, "A command for another machine doesn't propose here."))
    }
    fn run(&self, cx: &mut Cx<'_>) -> Result<Told, Refusal> {
        (cx.model.above().machines.pass_on)(cx, self.machine, &self.command).map(told)
    }
}

pub fn not_built(command: CommandName) -> Refusal {
    Refusal::new(ErrorCode::Unsupported, format!("This Deckhand has no {command} yet."))
}
