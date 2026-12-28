//! Everything a client can ask of the core. This list is the only one: a command's name, its arguments and
//! its answer stand in one line here, and every surface is made from it. What is keyed by a command
//! elsewhere (who may, what an agent is shown) is a `match` on `CommandName` without a catch-all, so a new
//! command doesn't compile until each of them has an answer for it.

pub mod agents;
pub mod automation;
pub mod desk;
pub mod files;
pub mod library;
pub mod pages;

use self::{agents::*, automation::*, desk::*, files::*, library::*, pages::*};
use crate::{
    id::{HasIds, SeeId},
    json::{BadJson, Fields, Object, Typed},
    macros::{by_fields, names, union},
    version::OrNew,
};

/// A command's arguments: its name, and what a caller gets back.
pub trait CommandArgs: Into<Command> + Wire {
    const NAME: CommandName;
    type Reply: Wire;
}

macro_rules! commands {
    ($( #[doc = $about:literal] $name:tt $v:ident -> $reply:ident; )*) => {
        names! {
            /// The name of every command.
            pub enum CommandName { $( #[doc = $about] $v = $name ),* }
        }
        union! {
            "type"
            /// A command with its arguments.
            #[allow(clippy::large_enum_variant, reason = "one at a time, on its way from the reader to its handler")]
            pub enum Command { $( #[doc = $about] $v($v) = $name ),* }
        }
        impl Command {
            pub fn name(&self) -> CommandName {
                match self { $( Self::$v(_) => CommandName::$v ),* }
            }
        }
        impl CommandName {
            /// What it does, in one sentence.
            pub const fn about(self) -> &'static str {
                match self { $( Self::$v => $about ),* }
            }
            /// Shows `see` the ids in a reply to this command, for one that comes from another machine.
            pub fn ids_in_reply(self, reply: &mut Typed, see: SeeId<'_>) -> Result<(), BadJson> {
                fn each<R: Wire>(reply: &mut Typed, see: SeeId<'_>) -> Result<(), BadJson> {
                    let mut typed: R = reply.read()?;
                    typed.each_id(see);
                    *reply = Typed::of(&typed);
                    Ok(())
                }
                match self { $( Self::$v => each::<<$v as CommandArgs>::Reply>(reply, see) ),* }
            }
        }
        /// A reply with the name of its command, for one that travels inside something else: so it is read as
        /// what it is, and its ids are seen like those of any other answer.
        #[derive(Debug, Clone, PartialEq)]
        #[cfg_attr(feature = "export", derive(ts_rs::TS), ts(tag = "command", content = "reply"))]
        #[allow(clippy::large_enum_variant, reason = "one at a time")]
        pub enum Replied {
            $( #[cfg_attr(feature = "export", ts(rename = $name))] $v($reply), )*
            /// It was done, and what it answered can't be said here: only the command's name. So does a build pass
            /// on the answer to a command it doesn't know, since it can't tell what that says, or whose ids are in
            /// it. The next one may know the command, and still reads that it was done.
            #[cfg_attr(feature = "export", ts(untagged, type = "{ \"command\": string, \"reply\"?: undefined }"))]
            Untold(String),
        }
        impl Replied {
            pub fn new(command: CommandName, reply: &Typed) -> Result<Self, BadJson> {
                match command { $( CommandName::$v => reply.read().map(Self::$v) ),* }
            }
            fn parts(&self) -> (&str, Option<Typed>) {
                match self {
                    $( Self::$v(reply) => ($name, Some(Typed::of(reply))), )*
                    Self::Untold(name) => (name, None),
                }
            }
        }
        impl HasIds for Replied {
            fn each_id(&mut self, see: SeeId<'_>) {
                match self { $( Self::$v(reply) => reply.each_id(see), )* Self::Untold(_) => {} }
            }
        }
        #[cfg(test)]
        impl crate::sample::Sample for Replied {
            fn sample(from: &mut crate::sample::Source) -> Self {
                let command = OrNew::<CommandName>::sample(from);
                match command {
                    OrNew::New(name) => Self::Untold(name),
                    OrNew::Known(name) if from.byte() > 250 => Self::Untold(name.as_str().into()),
                    $( OrNew::Known(CommandName::$v) => Self::$v(crate::sample::Sample::sample(from)), )*
                }
            }
        }
        $( impl From<$v> for Command {
            fn from(args: $v) -> Self { Self::$v(args) }
        }
        impl CommandArgs for $v {
            const NAME: CommandName = CommandName::$v;
            type Reply = $reply;
        } )*

        /// Does the same thing for every command, with its types.
        pub trait EachCommand {
            fn visit<C: CommandArgs>(&mut self);
        }
        pub fn each_command(visitor: &mut impl EachCommand) {
            $( visitor.visit::<$v>(); )*
        }
    };
}

impl Object for Replied {
    fn from_fields(mut fields: Fields) -> Result<Self, serde_json::Error> {
        let reply = fields.optional::<Typed>("reply")?;
        match (fields.needed("command")?, reply) {
            (OrNew::Known(command), Some(reply)) => Self::new(command, &reply).map_err(serde::de::Error::custom),
            (OrNew::Known(command), None) => Ok(Self::Untold(command.as_str().into())),
            (OrNew::New(name), _) => Ok(Self::Untold(name)),
        }
    }
    fn put_fields<M: serde::ser::SerializeMap>(&self, to: &mut M) -> Result<(), M::Error> {
        let (command, reply) = self.parts();
        to.serialize_entry("command", command)?;
        reply.iter().try_for_each(|reply| to.serialize_entry("reply", reply))
    }
}
by_fields!(Replied);
/// (The derived one is as much code as all commands' others together.)
#[cfg(feature = "export")]
impl schemars::JsonSchema for Replied {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Replied".into()
    }
    fn json_schema(types: &mut schemars::SchemaGenerator) -> schemars::Schema {
        struct Kinds<'g>(&'g mut schemars::SchemaGenerator, Vec<serde_json::Value>);
        impl EachCommand for Kinds<'_> {
            fn visit<C: CommandArgs>(&mut self) {
                let reply = self.0.subschema_for::<C::Reply>().to_value();
                self.1.push(replied(C::NAME, reply));
            }
        }
        fn replied(command: CommandName, reply: serde_json::Value) -> serde_json::Value {
            serde_json::json!({
                "type": "object",
                "properties": { "command": { "type": "string", "const": command }, "reply": reply },
                "required": ["command", "reply"],
            })
        }
        let mut kinds = Kinds(types, vec![]);
        each_command(&mut kinds);
        kinds.1.push(serde_json::json!({
            "description": "It was done, and what it answered can't be said here.",
            "type": "object", "properties": { "command": { "type": "string" } }, "required": ["command"], "additionalProperties": false,
        }));
        kinds.1.push(serde_json::json!({ "type": "object", "properties": { "command": { "type": "string", "not": kinds.0.subschema_for::<CommandName>() } }, "required": ["command"] }));
        schemars::json_schema!({ "anyOf": kinds.1 })
    }
}

/// What every type on the wire can do.
pub trait Wire: HasIds + Clone + PartialEq + std::fmt::Debug + serde::Serialize + serde::de::DeserializeOwned + Exported + Sampled {}
impl<T: HasIds + Clone + PartialEq + std::fmt::Debug + serde::Serialize + serde::de::DeserializeOwned + Exported + Sampled> Wire for T {}

/// For the generator: it has a schema and a TypeScript type.
#[cfg(feature = "export")]
pub trait Exported: ts_rs::TS + schemars::JsonSchema + 'static {}
#[cfg(feature = "export")]
impl<T: ts_rs::TS + schemars::JsonSchema + 'static> Exported for T {}
#[cfg(not(feature = "export"))]
pub trait Exported {}
#[cfg(not(feature = "export"))]
impl<T> Exported for T {}

/// For this crate's own tests: one can be made up.
#[cfg(test)]
pub trait Sampled: crate::sample::Sample {}
#[cfg(test)]
impl<T: crate::sample::Sample> Sampled for T {}
#[cfg(not(test))]
pub trait Sampled {}
#[cfg(not(test))]
impl<T> Sampled for T {}

commands! {
    // The desk
    #[doc = "Show what is on the desk: a summary, or one project, session or agent in detail."]
    "state.get" StateGet -> StateGetReply;
    #[doc = "List the commands you may use, or show one with its arguments."]
    "help" Help -> HelpReply;
    #[doc = "Add a folder or a Dry Dock as a project and select it."]
    "project.add" ProjectAdd -> ProjectReply;
    #[doc = "Select a project."]
    "project.select" ProjectSelect -> Done;
    #[doc = "Give a project another name in Deckhand."]
    "project.rename" ProjectRename -> Done;
    #[doc = "Drop projects whose folder is gone: those you name, or all of them."]
    "project.forget_missing" ProjectForgetMissing -> CountReply;
    #[doc = "Look for projects and conversations again."]
    "project.rescan" ProjectRescan -> Done;
    #[doc = "Open a folder or file without adding a project."]
    "workspace.open" WorkspaceOpen -> SessionReply;
    #[doc = "Drop a folder from the recent ones."]
    "workspace.forget" WorkspaceForget -> Done;
    #[doc = "Choose where Deckhand keeps notes, chats, jobs, memory or Atlas's instructions."]
    "folder.set" FolderSet -> Done;
    #[doc = "List a repository's checkouts and branches."]
    "worktree.list" WorktreeList -> WorktreeListReply;
    #[doc = "Remove a clean checkout whose branch is merged, and that branch."]
    "worktree.remove" WorktreeRemove -> Done;
    #[doc = "Start a session of a project in one of its checkouts."]
    "worktree.session" WorktreeSession -> SessionReply;

    #[doc = "Open a conversation from the history, or show it if it is open."]
    "session.open" SessionOpen -> SessionReply;
    #[doc = "Show an open session."]
    "session.focus" SessionFocus -> Done;
    #[doc = "Show no session. All of them stay open."]
    "session.show_none" SessionShowNone -> Done;
    #[doc = "Go to the next session that needs the user."]
    "session.next_needing_you" SessionNextNeedingYou -> NeedingYouReply;
    #[doc = "Stop a session's tabs and close it. Its conversation stays in the history."]
    "session.close" SessionClose -> Done;
    #[doc = "Hide a project, session or conversation from the left column, or show it again."]
    "session.hide" SessionHide -> Done;
    #[doc = "Pin a project, session or conversation to the top, or take it off."]
    "session.pin" SessionPin -> Done;
    #[doc = "Mark a session as seen with all its tabs, or its active tab as finished and not seen."]
    "session.mark_unread" SessionMarkUnread -> Done;
    #[doc = "Mark everything that finished as seen, on every machine."]
    "session.mark_all_read" SessionMarkAllRead -> CountReply;

    #[doc = "Search the user's old chats while they type."]
    "conversation.search" ConversationSearch -> ConversationSearchReply;
    #[doc = "Show where a conversation is kept, its model and its dates."]
    "conversation.info" ConversationInfo -> ConversationInfoReply;
    #[doc = "Give a conversation another title."]
    "conversation.rename" ConversationRename -> Done;
    #[doc = "Go on with a copy of a conversation on another machine."]
    "conversation.resume_copy" ConversationResumeCopy -> SessionReply;
    #[doc = "Take in the copy of a conversation that another machine sends, piece by piece."]
    "conversation.receive_copy" ConversationReceiveCopy -> ConversationReceiveCopyReply;

    #[doc = "Open a shell in a session."]
    "shell.open" ShellOpen -> TabReply;
    #[doc = "Close a tab."]
    "tab.close" TabClose -> Done;
    #[doc = "Show a tab and give it the keyboard."]
    "tab.focus" TabFocus -> Done;
    #[doc = "Turn a preview into a tab that stays."]
    "tab.keep" TabKeep -> Done;
    #[doc = "Move a tab to another place or pane of its session."]
    "tab.move" TabMove -> Done;
    #[doc = "Split a pane, and move a tab into the new one or start a shell there."]
    "pane.split" PaneSplit -> PaneReply;
    #[doc = "Close a pane. Its tabs join the one beside it."]
    "pane.close" PaneClose -> Done;
    #[doc = "Give a pane the keyboard."]
    "pane.focus" PaneFocus -> Done;
    #[doc = "Move the divider between two panes."]
    "pane.resize" PaneResize -> Done;
    #[doc = "Give all panes of a session the same room."]
    "pane.equalize" PaneEqualize -> Done;
    #[doc = "Let one pane fill its session, or end that."]
    "pane.zoom" PaneZoom -> Done;
    #[doc = "Copy what is selected in a terminal."]
    "terminal.copy_selection" TerminalCopySelection -> Done;
    #[doc = "Open a link from a terminal, as a click on it does."]
    "terminal.open_link" TerminalOpenLink -> Done;
    #[doc = "Type text into a shell, once it is at its prompt."]
    "terminal.send_text" TerminalSendText -> Done;

    // What this client shows
    #[doc = "Move the keyboard to a part of the window."]
    "view.focus" ViewFocus -> Done;
    #[doc = "Set the columns' widths, and which of them show."]
    "view.layout" ViewLayout -> Done;
    #[doc = "Open or close a panel in the right column."]
    "view.panel" ViewPanel -> Done;
    #[doc = "Fold or unfold a panel."]
    "view.panel_collapse" ViewPanelCollapse -> Done;
    #[doc = "Show the sessions by project, or by what needs the user."]
    "view.sidebar" ViewSidebar -> Done;
    #[doc = "Fold or unfold a section of the left column."]
    "view.fold" ViewFold -> Done;
    #[doc = "Open or close a row of the projects tree."]
    "view.expand_row" ViewExpandRow -> Done;
    #[doc = "Sort a section of the left column."]
    "view.sort" ViewSort -> Done;
    #[doc = "Filter the left column."]
    "view.filter" ViewFilter -> Done;
    #[doc = "Choose what the left column shows."]
    "view.left_tab" ViewLeftTab -> Done;
    #[doc = "Show one plugin or service in detail on its page."]
    "view.page_detail" ViewPageDetail -> Done;
    #[doc = "Open or close the form for a job."]
    "view.job_form" ViewJobForm -> Done;

    #[doc = "Show or hide Atlas."]
    "atlas.show" AtlasShow -> Done;
    #[doc = "Start Atlas without showing it."]
    "atlas.start" AtlasStart -> SessionReply;
    #[doc = "Open the model chooser of Atlas."]
    "atlas.pick_model" AtlasPickModel -> Done;
    #[doc = "Choose the model Atlas starts with."]
    "atlas.set_model" AtlasSetModel -> Done;
    #[doc = "Give Atlas another name."]
    "atlas.set_name" AtlasSetName -> Done;
    #[doc = "Count what waits for the user's decision."]
    "atlas.overview" AtlasOverview -> AtlasOverviewReply;
    #[doc = "Put what is known of a conversation into Atlas's prompt, without sending it."]
    "atlas.draft" AtlasDraft -> AtlasDraftReply;

    #[doc = "List the bell's notices, newest first."]
    "notice.list" NoticeList -> NoticeListReply;
    #[doc = "Mark notices as read: one, a session's, or all."]
    "notice.mark_read" NoticeMarkRead -> Done;
    #[doc = "Remove every notice."]
    "notice.clear" NoticeClear -> Done;
    #[doc = "Put a notice into the bell: one every 5 seconds at most."]
    "notice.post" NoticePost -> Done;
    #[doc = "Agree to what a question asks, and have it done."]
    "confirm.accept" ConfirmAccept -> Done;
    #[doc = "Drop a question that waits for the user's yes."]
    "confirm.cancel" ConfirmCancel -> Done;
    #[doc = "Answer a question an agent asks the user."]
    "ask.answer" AskAnswer -> Done;
    #[doc = "End one of your own requests that is still running."]
    "request.cancel" RequestCancel -> Done;
    #[doc = "Ask what became of a request whose answer never came."]
    "request.outcome" RequestOutcome -> RequestOutcomeReply;

    // Settings and Deckhand itself
    #[doc = "Change a setting."]
    "setting.set" SettingSet -> Done;
    #[doc = "Choose a local theme, layout or panel, or reset them to shipped defaults."]
    "ui.look.set" UiLookSet -> Done;
    #[doc = "Change what agents may do and how far they reach."]
    "policy.set" PolicySet -> Done;
    #[doc = "Tells agents what you approve. Doesn't change their permissions."]
    "standing_approval.add" StandingApprovalAdd -> Done;
    #[doc = "Take back a standing approval, so that agents aren't told it any more."]
    "standing_approval.revoke" StandingApprovalRevoke -> Done;
    #[doc = "Open or close the setup page."]
    "setup.open" SetupOpen -> Done;
    #[doc = "Read the login shell's environment again, for new tabs."]
    "setup.refresh_shell_env" SetupRefreshShellEnv -> Done;
    #[doc = "Quit Deckhand."]
    "quit" Quit -> Done;
    #[doc = "Copy a new control token for scripts to the clipboard."]
    "token.copy_control" TokenCopyControl -> Done;
    #[doc = "Look for a newer Deckhand."]
    "update.check" UpdateCheck -> Done;
    #[doc = "Don't offer this version again."]
    "update.skip" UpdateSkip -> Done;
    #[doc = "Hide the update until the next offer."]
    "update.later" UpdateLater -> Done;
    #[doc = "Download the new version and check it. Nothing is installed."]
    "update.download" UpdateDownload -> Done;
    #[doc = "Install the checked version and start Deckhand again."]
    "update.install" UpdateInstall -> Done;
    #[doc = "Look for a new version every day, or not."]
    "update.set_check" UpdateSetCheck -> Done;
    #[doc = "Decide what becomes of a session holder from another build."]
    "holder.replace" HolderReplace -> Done;
    #[doc = "Find the lost session holder again, or start a new one."]
    "holder.recover" HolderRecover -> Done;
    #[doc = "Start the session holder again. Its sessions end."]
    "holder.restart" HolderRestart -> Done;
    #[doc = "Read every account's limits and use now."]
    "usage.refresh" UsageRefresh -> UsageReply;
    #[doc = "Choose where a harness's use is read from."]
    "usage.set_sources" UsageSetSources -> Done;

    // Browsers and other machines
    #[doc = "Let paired browsers reach this machine, or stop that."]
    "web.set_access" WebSetAccess -> Done;
    #[doc = "Choose the address browsers connect to, or every interface."]
    "web.set_listen" WebSetListen -> Done;
    #[doc = "Show a code to pair a browser with."]
    "web.pair" WebPair -> WebPairReply;
    #[doc = "List the paired browsers."]
    "web.devices" WebDevices -> WebDevicesReply;
    #[doc = "Forget a paired browser."]
    "web.revoke" WebRevoke -> Done;
    #[doc = "Connect to other machines, or to none."]
    "machine.set_enabled" MachineSetEnabled -> Done;
    #[doc = "Let other machines connect to this one, or stop that."]
    "machine.set_reachable" MachineSetReachable -> Done;
    #[doc = "Pair another machine over SSH, and install Deckhand there."]
    "machine.pair" MachinePair -> MachineReply;
    #[doc = "Update Deckhand on a paired machine."]
    "machine.update" MachineUpdate -> Done;
    #[doc = "Repair a paired machine over SSH."]
    "machine.repair" MachineRepair -> Done;
    #[doc = "Forget a paired machine. Nothing changes there."]
    "machine.remove" MachineRemove -> Done;
    #[doc = "Give a paired machine another name."]
    "machine.rename" MachineRename -> Done;
    #[doc = "Connect to a paired machine now."]
    "machine.connect" MachineConnect -> Done;
    #[doc = "Open a page that a paired machine serves to itself."]
    "machine.open_page" MachineOpenPage -> TabReply;

    // Agents
    #[doc = "Start an agent: a child of yours, a tab, or a session of its own."]
    "agent.start" AgentStart -> AgentStarted;
    #[doc = "Go on with an agent that has ended, or with an old conversation."]
    "agent.resume" AgentResume -> AgentStarted;
    #[doc = "End an agent."]
    "agent.stop" AgentStop -> Done;
    #[doc = "End an agent's current turn without stopping the agent."]
    "agent.interrupt" AgentInterrupt -> Done;
    #[doc = "Start agents again on the same conversation."]
    "agent.restart" AgentRestart -> AgentSetReply;
    #[doc = "Have agents read their changed settings, once they are idle."]
    "agent.reload" AgentReload -> AgentSetReply;
    #[doc = "Hide the reload bar until the next change, and drop the reloads and restarts that wait."]
    "agent.reload_later" AgentReloadLater -> Done;
    #[doc = "Close the banner on an agent's tab until there is something new."]
    "agent.dismiss_banner" AgentDismissBanner -> Done;
    #[doc = "Send a message to an agent."]
    "agent.send" AgentSend -> AgentSendReply;
    #[doc = "Answer a message that expects a reply."]
    "agent.reply" AgentReply -> Done;
    #[doc = "Show what an agent is doing, and its result once it is done."]
    "agent.status" AgentStatus -> AgentStatusReply;
    #[doc = "List the agents you can reach, and what you watch."]
    "agent.list" AgentList -> AgentListReply;
    #[doc = "Be told once when another agent finishes, needs the user or ends, or when the program of a tab ends."]
    "agent.watch" AgentWatch -> WatchReply;
    #[doc = "Stop watching an agent or a tab, or all of them."]
    "agent.unwatch" AgentUnwatch -> WatchReply;
    #[doc = "Read the messages sent to you. One that you read whole counts as read."]
    "agent.inbox" AgentInbox -> AgentInboxReply;
    #[doc = "Let a message through that waits for the user."]
    "agent.mail_approve" AgentMailApprove -> Done;
    #[doc = "Take back a message you sent."]
    "agent.mail_cancel" AgentMailCancel -> Done;
    #[doc = "Throw away a message between agents."]
    "agent.mail_drop" AgentMailDrop -> Done;
    #[doc = "Keep other agents from writing to this one, or allow it again."]
    "agent.mute" AgentMute -> Done;
    #[doc = "Send or drop the texts that wait for an agent to be idle."]
    "agent.held" AgentHeld -> Done;
    #[doc = "Wait until something you started ends, or a reply comes."]
    "wait" Wait -> WaitReply;
    #[doc = "Ask the user, and wait for the answer."]
    "ask_user" AskUser -> AskUserReply;

    #[doc = "Add an account of a harness."]
    "agent.account.add" AgentAccountAdd -> AccountReply;
    #[doc = "Take an account off the list. Its folder stays."]
    "agent.account.remove" AgentAccountRemove -> Done;
    #[doc = "Give an account another name."]
    "agent.account.rename" AgentAccountRename -> Done;
    #[doc = "Choose the account new agents start with."]
    "agent.account.set_default" AgentAccountSetDefault -> Done;
    #[doc = "Install or update a harness."]
    "agent.install" AgentInstall -> OpenedReply;
    #[doc = "Choose a harness's model, flags or account, everywhere or in one project."]
    "agent.configure" AgentConfigure -> ChangeReply;
    #[doc = "Take back every project's own choices."]
    "agent.configure_reset" AgentConfigureReset -> ChangeReply;
    #[doc = "Switch a part of a harness's Deckhand integration on or off."]
    "agent.extension" AgentExtension -> Done;
    #[doc = "Show what each harness can do."]
    "agent.capabilities" AgentCapabilities -> AgentCapabilitiesReply;
    #[doc = "List the rules for harnesses, and whose each is."]
    "agent.rule.list" AgentRuleList -> AgentRuleListReply;
    #[doc = "Save one more rule for a harness. Below Free it waits for the user's approval, if it isn't theirs."]
    "agent.rule.set" AgentRuleSet -> AgentRuleReply;
    #[doc = "Approve a rule that a plugin, an agent or a script proposes."]
    "agent.rule.approve" AgentRuleApprove -> Done;
    #[doc = "Turn down a rule that a plugin, an agent or a script proposes."]
    "agent.rule.reject" AgentRuleReject -> Done;
    #[doc = "Remove a rule for a harness. Others for the same part stay, and only the user removes one that isn't theirs."]
    "agent.rule.remove" AgentRuleRemove -> Done;

    #[doc = "Tell Deckhand what happened in this agent. For integrations."]
    "agent.report" AgentReport -> ReportReply;
    #[doc = "Show a panel of this agent beside its tab. For integrations."]
    "panel.set" PanelSet -> Done;
    #[doc = "Take a panel of this agent away. For integrations."]
    "panel.remove" PanelRemove -> Done;
    #[doc = "Use an action of a panel's row."]
    "panel.action" PanelAction -> PanelActionReply;
    #[doc = "Leave the user a question and go on, or change one that you left."]
    "action_item.set" ActionItemSet -> Done;
    #[doc = "Take back a question you left."]
    "action_item.withdraw" ActionItemWithdraw -> Done;
    #[doc = "List the questions you left: open, answered and withdrawn."]
    "action_item.list" ActionItemList -> ActionItemListReply;
    #[doc = "Answer a question an agent left."]
    "action_item.answer" ActionItemAnswer -> Done;

    #[doc = "Comment on a page, an app, code or Deckhand's window, for the session's agent."]
    "comment.add" CommentAdd -> CommentReply;
    #[doc = "Change a comment that wasn't sent yet."]
    "comment.edit" CommentEdit -> Done;
    #[doc = "Delete a comment that wasn't sent yet."]
    "comment.delete" CommentDelete -> Done;
    #[doc = "Mark a comment as settled, or open again."]
    "comment.resolve" CommentResolve -> Done;
    #[doc = "Delete all of a session's comments that weren't sent."]
    "comment.clear" CommentClear -> Done;
    #[doc = "Send a session's comments to its agent now: those of one tab, or all."]
    "comment.send" CommentSend -> Done;
    #[doc = "Keep what was about to close, and its comments."]
    "comment.keep" CommentKeep -> Done;
    #[doc = "List a session's comments that weren't sent yet."]
    "comment.list" CommentList -> CommentListReply;
    #[doc = "Take the comments along with the user's prompt. For integrations."]
    "comment.take" CommentTake -> CommentTakeReply;

    // Files, documents and git
    #[doc = "List a folder of a project."]
    "file.list" FileList -> FileListReply;
    #[doc = "Find files by parts of their path."]
    "file.find" FileFind -> FileFindReply;
    #[doc = "Search for text in the files the window shows."]
    "file.search" FileSearch -> Done;
    #[doc = "Create an empty file."]
    "file.create" FileCreate -> PathReply;
    #[doc = "Create a folder."]
    "file.create_folder" FileCreateFolder -> PathReply;
    #[doc = "Move or rename a file or folder."]
    "file.move" FileMove -> PathReply;
    #[doc = "Copy a file or folder."]
    "file.copy" FileCopy -> FileCopyReply;
    #[doc = "Move files or folders to the Trash."]
    "file.trash" FileTrash -> FileTrashReply;
    #[doc = "Put something from the Trash back."]
    "file.restore" FileRestore -> PathReply;
    #[doc = "Show a file or folder in the file manager."]
    "file.reveal_outside" FileRevealOutside -> Done;
    #[doc = "Copy a path to the clipboard."]
    "file.copy_path" FileCopyPath -> TextReply;
    #[doc = "Open a file in an editor tab."]
    "file.open" FileOpen -> TabReply;
    #[doc = "Show the user a file, beside what they are looking at."]
    "file.show" FileShow -> FileShowReply;
    #[doc = "Open or close a folder in the Files tree."]
    "file_tree.expand" FileTreeExpand -> Done;
    #[doc = "Close every folder in the Files tree."]
    "file_tree.collapse_all" FileTreeCollapseAll -> Done;
    #[doc = "Show a file in the Files tree."]
    "file_tree.reveal" FileTreeReveal -> Done;
    #[doc = "Show another checkout in the Files tree."]
    "file_tree.set_root" FileTreeSetRoot -> Done;
    #[doc = "Filter the Files tree."]
    "file_tree.filter" FileTreeFilter -> Done;
    #[doc = "Hide or show ignored files in the Files tree."]
    "file_tree.hide_ignored" FileTreeHideIgnored -> Done;
    #[doc = "Show another page of the Files tree."]
    "file_tree.page" FileTreePage -> Done;

    #[doc = "Open a file as a document that every client edits together."]
    "doc.open" DocOpen -> DocOpenReply;
    #[doc = "Change an open document."]
    "doc.edit" DocEdit -> DocEditReply;
    #[doc = "Save a document."]
    "doc.save" DocSave -> DocSaveReply;
    #[doc = "Take the file's text from the disk again."]
    "doc.reload" DocReload -> DocRevReply;
    #[doc = "Keep the document's text although the file changed on disk."]
    "doc.keep" DocKeep -> Done;
    #[doc = "Get the text on disk, in the recovery copy or in git, to compare with."]
    "doc.compare" DocCompare -> DocCompareReply;
    #[doc = "Undo your last change of a document."]
    "doc.undo" DocUndo -> DocRevReply;
    #[doc = "Redo what you undid last."]
    "doc.redo" DocRedo -> DocRevReply;
    #[doc = "Let go of a document in one tab or everywhere. Unsaved text is kept unless you say otherwise."]
    "doc.close" DocClose -> DocCloseReply;
    #[doc = "Restore, compare or discard text that wasn't saved before Deckhand ended."]
    "doc.recover" DocRecover -> DocRecoverReply;
    #[doc = "Get an image that an open document shows."]
    "doc.image" DocImage -> DocImageReply;
    #[doc = "Show an open document's file, revision and cursor."]
    "doc.state" DocState -> DocStateReply;
    #[doc = "Move an editor to a line."]
    "doc.goto" DocGoto -> Done;
    #[doc = "Wrap long lines in an editor, or not."]
    "doc.wrap" DocWrap -> Done;
    #[doc = "Open a Markdown file, or Deckhand's guide, as a page."]
    "doc.open_markdown" DocOpenMarkdown -> TabReply;
    #[doc = "Show a Markdown tab's source or its page."]
    "doc.view_source" DocViewSource -> Done;
    #[doc = "Scroll a Markdown tab to a heading or line."]
    "doc.scroll" DocScroll -> Done;
    #[doc = "Follow a link of a Markdown tab."]
    "doc.follow_link" DocFollowLink -> OpenedReply;

    #[doc = "Open the changes of a checkout in a tab."]
    "changes.open" ChangesOpen -> TabReply;
    #[doc = "List a checkout's changed files. Paths and counts, no contents."]
    "changes.list" ChangesList -> ChangesListReply;
    #[doc = "Show a changed file's diff in a Changes tab."]
    "changes.select" ChangesSelect -> Done;
    #[doc = "Stage a changed file, or one part of it."]
    "changes.stage" ChangesStage -> Done;
    #[doc = "Take a file, or one part of it, out of what is staged."]
    "changes.unstage" ChangesUnstage -> Done;
    #[doc = "Throw away a file's uncommitted changes."]
    "changes.discard" ChangesDiscard -> Done;
    #[doc = "Commit what is staged."]
    "changes.commit" ChangesCommit -> Done;
    #[doc = "Compare an editor's text with git or the disk in a tab."]
    "changes.diff_file" ChangesDiffFile -> TabReply;

    #[doc = "Make a Dry Dock: a folder that brings files of several places together."]
    "dock.create" DockCreate -> DockReply;
    #[doc = "List the Dry Docks and their recipes."]
    "dock.list" DockList -> DockListReply;
    #[doc = "Add a resource to a Dry Dock."]
    "dock.add_resource" DockAddResource -> DockReply;
    #[doc = "Take a resource out of a Dry Dock."]
    "dock.remove_resource" DockRemoveResource -> DockReply;
    #[doc = "Save a recipe for Dry Docks."]
    "dock.recipe_save" DockRecipeSave -> RecipeReply;
    #[doc = "Delete a recipe. Docks made from it stay."]
    "dock.recipe_delete" DockRecipeDelete -> Done;

    // Pages and apps
    #[doc = "Open a web page in a tab."]
    "browser.open" BrowserOpen -> TabReply;
    #[doc = "Go to another address in a browser tab."]
    "browser.navigate" BrowserNavigate -> Done;
    #[doc = "Go back in a browser tab."]
    "browser.back" BrowserBack -> Done;
    #[doc = "Go forward in a browser tab."]
    "browser.forward" BrowserForward -> Done;
    #[doc = "Load a browser tab's page again."]
    "browser.reload" BrowserReload -> Done;
    #[doc = "Stop loading a page."]
    "browser.stop" BrowserStop -> Done;
    #[doc = "List the browser tabs."]
    "browser.tabs" BrowserTabs -> BrowserTabsReply;
    #[doc = "Read a page as text, outline or HTML."]
    "browser.read" BrowserRead -> BrowserReadReply;
    #[doc = "Take a picture of a page."]
    "browser.screenshot" BrowserScreenshot -> ScreenshotReply;
    #[doc = "Wait until a page has loaded or shows something."]
    "browser.wait" BrowserWait -> BrowserWaitReply;
    #[doc = "Read what a page wrote to its console."]
    "browser.console" BrowserConsole -> PageLogReply;
    #[doc = "Read which requests a page made."]
    "browser.network" BrowserNetwork -> PageNetworkReply;
    #[doc = "Click in a page."]
    "browser.click" BrowserClick -> PointerReply;
    #[doc = "Move the pointer over something in a page."]
    "browser.hover" BrowserHover -> PointerReply;
    #[doc = "Type text into a field of a page."]
    "browser.type" BrowserType -> TypeReply;
    #[doc = "Press keys in a page."]
    "browser.press" BrowserPress -> PressReply;
    #[doc = "Scroll a page."]
    "browser.scroll" BrowserScroll -> ScrollReply;
    #[doc = "Choose an option of a list in a page."]
    "browser.select" BrowserSelect -> SelectReply;
    #[doc = "Give files to a page, once the user agrees."]
    "browser.upload" BrowserUpload -> UploadReply;
    #[doc = "Make a page larger or smaller."]
    "browser.zoom" BrowserZoom -> Done;
    #[doc = "Find text in a page."]
    "browser.find" BrowserFind -> Done;
    #[doc = "Close a page's find bar."]
    "browser.find_close" BrowserFindClose -> Done;
    #[doc = "Cut, copy, paste or undo in a page."]
    "browser.edit" BrowserEdit -> Done;
    #[doc = "Open or close the developer tools of a page."]
    "browser.devtools" BrowserDevtools -> Done;
    #[doc = "Open a page in the default browser."]
    "browser.open_outside" BrowserOpenOutside -> Done;
    #[doc = "Accept, refuse, cancel or open a download."]
    "browser.download" BrowserDownload -> Done;
    #[doc = "Answer a page's dialog."]
    "browser.answer_dialog" BrowserAnswerDialog -> Done;
    #[doc = "Allow or block what a page asks for, this once."]
    "browser.answer_permission" BrowserAnswerPermission -> Done;
    #[doc = "Open a blocked popup, or leave it."]
    "browser.answer_popup" BrowserAnswerPopup -> PopupReply;
    #[doc = "Allow or block an agent's upload."]
    "browser.answer_upload" BrowserAnswerUpload -> Done;
    #[doc = "Stop what agents do in a browser tab."]
    "browser.stop_agent" BrowserStopAgent -> Done;
    #[doc = "Take a browser tab over from its agents, or hand it back."]
    "browser.take_over" BrowserTakeOver -> Done;

    #[doc = "Open an app of the project, or a program that draws into a tab."]
    "app.open" AppOpen -> TabReply;
    #[doc = "List the project's apps."]
    "app.list" AppList -> AppListReply;
    #[doc = "Start an app tab's program again."]
    "app.restart" AppRestart -> Done;
    #[doc = "Send input to an app tab."]
    "app.input" AppInput -> CountReply;
    #[doc = "Read an app tab's last events."]
    "app.events" AppEvents -> AppEventsReply;
    #[doc = "Call a method of the program in an app tab."]
    "app.call" AppCall -> AppCallReply;
    #[doc = "Take a picture of an app tab."]
    "app.screenshot" AppScreenshot -> AppScreenshotReply;
    #[doc = "Draw an app's boxes over its tab, or not."]
    "app.inspect" AppInspect -> Done;

    // Memory and the library
    #[doc = "Search notes, old chats, skills and timelines."]
    "memory.search" MemorySearch -> MemorySearchReply;
    #[doc = "Read a note, a skill, an entry of a timeline or a part of an old chat."]
    "memory.open" MemoryOpen -> MemoryOpenReply;
    #[doc = "Save a note for later agents, or replace one."]
    "memory.note" MemoryNote -> NoteReply;
    #[doc = "Remove a note, or an entry of a timeline, for good."]
    "memory.forget" MemoryForget -> ForgetReply;
    #[doc = "Add a line to the project's timeline: what happened."]
    "memory.log" MemoryLog -> LogReply;
    #[doc = "Read a timeline: what happened, with older things summed up."]
    "memory.timeline" MemoryTimeline -> TimelineReply;
    #[doc = "Sum up a block of a timeline in one line."]
    "memory.nap" MemoryNap -> NapReply;
    #[doc = "Have a block of a timeline summed up anew."]
    "memory.forget_block" MemoryForgetBlock -> ForgetBlockReply;
    #[doc = "Have a note read at every start, or not any more."]
    "memory.pin" MemoryPin -> NoteReply;
    #[doc = "Keep agents from changing a note, or allow it again."]
    "memory.lock" MemoryLock -> NoteReply;
    #[doc = "Give a note to another project, a folder or everyone."]
    "memory.move" MemoryMove -> NoteReply;
    #[doc = "Put a note back as it was before a change."]
    "memory.undo" MemoryUndo -> Done;
    #[doc = "Ask the memory index with one SQL query that changes nothing."]
    "memory.sql" MemorySql -> SqlReply;
    #[doc = "Write all notes and timelines down as Markdown, for a person to read."]
    "memory.export" MemoryExport -> MemoryExportReply;
    #[doc = "Build the memory index again."]
    "memory.rebuild" MemoryRebuild -> Done;
    #[doc = "Switch agent memory on or off."]
    "memory.set_enabled" MemorySetEnabled -> Done;
    #[doc = "Choose how long old chats can be searched."]
    "memory.set_retention" MemorySetRetention -> Done;
    #[doc = "Let two projects find each other's chats and notes, or stop that."]
    "memory.link_projects" MemoryLinkProjects -> Done;

    #[doc = "List the skills."]
    "skill.list" SkillList -> SkillListReply;
    #[doc = "Add, change or archive a skill."]
    "skill.write" SkillWrite -> SkillReply;
    #[doc = "Check a skill's text for problems."]
    "skill.lint" SkillLint -> LintReply;
    #[doc = "Make a draft an active skill."]
    "skill.graduate" SkillGraduate -> SkillReply;
    #[doc = "Choose where a skill is offered."]
    "skill.scope" SkillScope -> SkillReply;
    #[doc = "Trust the files beside a skill, or beside all of them, as they are now."]
    "skill.trust" SkillTrust -> SkillsTrusted;
    #[doc = "Run the checks a skill names."]
    "skill.verify" SkillVerify -> SkillVerifyReply;
    #[doc = "Remove a skill. It can be restored."]
    "skill.remove" SkillRemove -> AdoptReply;
    #[doc = "Delete an archived skill for good."]
    "skill.purge" SkillPurge -> Done;
    #[doc = "Count that a skill was used."]
    "skill.record_use" SkillRecordUse -> Done;
    #[doc = "Take a harness's own skills over into Deckhand: one, or all."]
    "skill.adopt" SkillAdopt -> AdoptReply;
    #[doc = "List the agent profiles: what a subagent can be started as."]
    "agent.profile.list" AgentProfileList -> AgentProfileListReply;
    #[doc = "Change an agent profile."]
    "agent.profile.set" AgentProfileSet -> ProfileReply;
    #[doc = "Create an agent profile."]
    "agent.profile.create" AgentProfileCreate -> ProfileReply;
    #[doc = "Create an agent profile from another one."]
    "agent.profile.clone" AgentProfileClone -> ProfileReply;
    #[doc = "Remove an agent profile, or set a built-in one back. This can be undone."]
    "agent.profile.remove" AgentProfileRemove -> ProfileReply;
    #[doc = "Archive an agent profile, or bring it back."]
    "agent.profile.archive" AgentProfileArchive -> ProfileReply;
    #[doc = "Delete an archived agent profile for good."]
    "agent.profile.purge" AgentProfilePurge -> Done;
    #[doc = "Take a harness's own agent profiles over into Deckhand: one, or all."]
    "agent.profile.adopt" AgentProfileAdopt -> AdoptReply;

    #[doc = "Show the instructions every harness gets."]
    "library.instructions" LibraryInstructions -> InstructionsReply;
    #[doc = "Change the shared instructions, or a harness's own."]
    "library.instructions_set" LibraryInstructionsSet -> InstructionReply;
    #[doc = "Take a harness's own instruction file over into Deckhand."]
    "library.instructions_adopt" LibraryInstructionsAdopt -> AdoptReply;
    #[doc = "Show what each harness would be told in a project."]
    "library.instruction_plan" LibraryInstructionPlan -> InstructionPlanReply;
    #[doc = "Write what a harness, or every one, is told in a project where it reads it."]
    "library.instruction_apply" LibraryInstructionApply -> InstructionPlanReply;
    #[doc = "List the tools a project's agents have, and why."]
    "library.tools" LibraryTools -> ToolsReply;
    #[doc = "Switch tools on or off, everywhere or in one project."]
    "library.tool_activate" LibraryToolActivate -> ChangeReply;
    #[doc = "Offer only the tools Deckhand assigns, or all."]
    "library.tool_policy" LibraryToolPolicy -> ChangeReply;
    #[doc = "Create a prompt or slash command."]
    "library.prompt_create" LibraryPromptCreate -> PromptReply;
    #[doc = "Save a setup template."]
    "library.template_save" LibraryTemplateSave -> TemplateReply;
    #[doc = "Use a setup template in a project."]
    "library.template_apply" LibraryTemplateApply -> TemplateReply;
    #[doc = "Bring a template's changes to the projects that use it."]
    "library.template_sync" LibraryTemplateSync -> TemplateReply;
    #[doc = "Take a project off its template. Its choices stay."]
    "library.template_unlink" LibraryTemplateUnlink -> ChangeReply;
    #[doc = "List what was put away when something was taken over."]
    "library.adoptions" LibraryAdoptions -> AdoptionsReply;
    #[doc = "Put back what was put away."]
    "library.adoption_restore" LibraryAdoptionRestore -> Done;
    #[doc = "Delete a backup for good."]
    "library.adoption_purge" LibraryAdoptionPurge -> Done;

    #[doc = "List what was changed, by whom and why."]
    "ledger.list" LedgerList -> LedgerReply;
    #[doc = "Find files that were changed outside Deckhand."]
    "ledger.check" LedgerCheck -> LedgerCheckReply;
    #[doc = "Write down a change that was made outside Deckhand."]
    "ledger.record" LedgerRecord -> ChangeReply;
    #[doc = "Undo a change, or all since a time."]
    "ledger.undo" LedgerUndo -> UndoReply;
    #[doc = "List the changes agents propose."]
    "proposal.list" ProposalList -> ProposalsReply;
    #[doc = "Accept a proposal."]
    "proposal.approve" ProposalApprove -> ProposalReply;
    #[doc = "Turn a proposal down."]
    "proposal.dismiss" ProposalDismiss -> ProposalReply;
    #[doc = "List the proposals that were turned down for good."]
    "proposal.rejected" ProposalRejected -> RejectedReply;
    #[doc = "Allow a proposal again that was turned down for good."]
    "proposal.restore" ProposalRestore -> Done;
    #[doc = "Let one agent change named things without asking."]
    "grant.create" GrantCreate -> GrantReply;
    #[doc = "List what agents may change without asking."]
    "grant.list" GrantList -> GrantsReply;
    #[doc = "Pause a grant."]
    "grant.pause" GrantPause -> Done;
    #[doc = "Go on with a paused grant."]
    "grant.resume" GrantResume -> Done;
    #[doc = "End a grant."]
    "grant.revoke" GrantRevoke -> Done;
    #[doc = "Make a grant narrower."]
    "grant.narrow" GrantNarrow -> Done;
    #[doc = "Undo a group of changes made under a grant."]
    "grant.undo_group" GrantUndoGroup -> UndoReply;

    // Jobs, services and plugins
    #[doc = "List the jobs."]
    "job.list" JobList -> JobListReply;
    #[doc = "List a job's last runs."]
    "job.runs" JobRuns -> JobRunsReply;
    #[doc = "Read the report of a job's run."]
    "job.report" JobReport -> JobReportReply;
    #[doc = "Go on with a run's open points in Atlas."]
    "job.follow_up" JobFollowUp -> Done;
    #[doc = "Run a job now."]
    "job.run" JobRun -> JobReply;
    #[doc = "Stop a job that runs, or all of them."]
    "job.stop" JobStop -> CountReply;
    #[doc = "Pause a job, or all of them. Running jobs finish; no new ones start."]
    "job.pause" JobPause -> Done;
    #[doc = "Go on with a paused job, or with all of them."]
    "job.resume" JobResume -> Done;
    #[doc = "Save the text of a job's note."]
    "job.save" JobSave -> JobReply;
    #[doc = "Create a job."]
    "job.create" JobCreate -> JobReply;
    #[doc = "Mark runs as read, or their open points as handled: of one job, or of all."]
    "job.mark_read" JobMarkRead -> Done;
    #[doc = "Switch a job on or off."]
    "job.set_enabled" JobSetEnabled -> Done;
    #[doc = "Move a job's note to the Trash. What is known of its runs stays."]
    "job.trash" JobTrash -> Done;
    #[doc = "Give a job to a project, Atlas or the chats."]
    "job.set_owner" JobSetOwner -> Done;
    #[doc = "Open a job's note, last report or run folder."]
    "job.open" JobOpen -> OpenedReply;
    #[doc = "Choose the Pi that jobs start."]
    "job.set_pi_path" JobSetPiPath -> Done;
    #[doc = "Set what a job may cost and how long it may run."]
    "job.set_limits" JobSetLimits -> Done;

    #[doc = "List the services and how they are."]
    "service.list" ServiceList -> ServiceListReply;
    #[doc = "Read a service's log."]
    "service.logs" ServiceLogs -> ServiceLogsReply;
    #[doc = "Start a service."]
    "service.start" ServiceStart -> ServiceStateReply;
    #[doc = "Stop a service, and keep it stopped."]
    "service.stop" ServiceStop -> ServiceStateReply;
    #[doc = "Stop a service and start it again."]
    "service.restart" ServiceRestart -> ServiceStateReply;
    #[doc = "Create or change a service. Saving approves it."]
    "service.save" ServiceSave -> ServiceReply;
    #[doc = "Stop a service and delete it with its logs."]
    "service.delete" ServiceDelete -> Done;

    #[doc = "List the plugins."]
    "plugin.list" PluginList -> PluginListReply;
    #[doc = "Compare the plugins with what was approved."]
    "plugin.check" PluginCheck -> PluginListReply;
    #[doc = "Read the files of a plugin, or of all, again."]
    "plugin.reload" PluginReload -> PluginListReply;
    #[doc = "Propose a plugin or a new version. It waits for the user's review."]
    "plugin.propose" PluginPropose -> PluginReply;
    #[doc = "Approve this version of a plugin, or switch it on again."]
    "plugin.approve" PluginApprove -> PluginReply;
    #[doc = "Let this version of another machine's plugin draw its panel here. Nothing of it runs here."]
    "plugin.approve_remote_panel" PluginApproveRemotePanel -> Done;
    #[doc = "Take back that another machine's plugin may draw its panel here."]
    "plugin.revoke_remote_panel" PluginRevokeRemotePanel -> Done;
    #[doc = "Stop a plugin, or every one, until you approve it again."]
    "plugin.disable" PluginDisable -> PluginDisableReply;
    #[doc = "Go back to a plugin's previous version."]
    "plugin.revert" PluginRevert -> PluginRevertReply;
    #[doc = "Do what a click on a plugin does."]
    "plugin.open" PluginOpen -> PluginOpenReply;
    #[doc = "Switch plugins on or off altogether. This is the switch in Settings."]
    "plugin.set_enabled" PluginSetEnabled -> Done;
    #[doc = "Stop every plugin until you go on, also after a restart. Each stays approved."]
    "plugin.pause_all" PluginPauseAll -> Done;
    #[doc = "Let plugins hide rows, or not."]
    "plugin.allow_hide_rows" PluginAllowHideRows -> Done;
    #[doc = "Run an action of a plugin, as that plugin."]
    "plugin.action" PluginAction -> Done;
    #[doc = "Add an action to the palette. For plugins."]
    "plugin.register_action" PluginRegisterAction -> Done;
    #[doc = "Say how a run of a plugin's code ended. For plugins."]
    "plugin.report" PluginReport -> Done;
    #[doc = "Ask the user for a word or a choice. For plugins."]
    "plugin.prompt" PluginPrompt -> PluginPromptAnswer;
    #[doc = "Answer a plugin's question."]
    "plugin.prompt_reply" PluginPromptReply -> Done;
    #[doc = "Run a command. For plugins that may."]
    "plugin.exec" PluginExec -> ExecReply;
    #[doc = "Show how a plugin's command is going."]
    "plugin.exec_status" PluginExecStatus -> ExecStatusReply;
    #[doc = "End a plugin's command."]
    "plugin.exec_cancel" PluginExecCancel -> Done;
    #[doc = "Show a line of your own beside a session, or change it."]
    "plugin.bar_set" PluginBarSet -> Done;
    #[doc = "Take a line of your own away."]
    "plugin.bar_remove" PluginBarRemove -> Done;
    #[doc = "Give a session's or file's row a colour, an icon or a place."]
    "plugin.style_set" PluginStyleSet -> Done;
    #[doc = "Take your own styles away: those that match, or all."]
    "plugin.style_clear" PluginStyleClear -> Done;
    #[doc = "Read or write the plugin's own data. Its panels see a change at once."]
    "plugin.store" PluginStore -> StoreReply;
}
