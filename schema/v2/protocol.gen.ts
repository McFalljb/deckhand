// Made by deckhand-gen from crates/deckhand-protocol. Don't edit:
// cargo run -p deckhand-protocol --features export --bin deckhand-gen

export const PROTOCOL = { speaks: 2, accepts: 2 } as const;
export const HEADER_BYTES = 9;
export const FRAME_BYTES_MAX = 16777216;
export const HELLO_BYTES_MAX = 16384;
export const CLIENT_BYTES_MAX = 16711680;
export const CHUNK_BYTES_MAX = 65536;
export const VIEWS_BYTES_MAX = 268435456;
export const DOC_BYTES_MAX = 20971520;
export const IMAGE_BYTES_MAX = 20971520;
export const COLUMNS_MAX = 2000;
export const ROWS_MAX = 1000;
export const DOC_EDIT_BYTES_MAX = 1048576;
export const DOC_OPS_MAX = 1000;

/** Whether a document has text that is only in Deckhand: its file has another one, or none of its revisions. */
export const unsaved = (doc: { rev: Count, saved?: Count }): boolean => doc.saved !== doc.rev;

/** Every command, with what it takes and what it answers. */
export interface Commands {
  /** Show what is on the desk: a summary, or one project, session or agent in detail. */
  "state.get": { arguments: StateGet; reply: StateGetReply };
  /** List the commands you may use, or show one with its arguments. */
  "help": { arguments: Help; reply: HelpReply };
  /** Add a folder or a Dry Dock as a project and select it. */
  "project.add": { arguments: ProjectAdd; reply: ProjectReply };
  /** Select a project. */
  "project.select": { arguments: ProjectSelect; reply: Done };
  /** Give a project another name in Deckhand. */
  "project.rename": { arguments: ProjectRename; reply: Done };
  /** Drop projects whose folder is gone: those you name, or all of them. */
  "project.forget_missing": { arguments: ProjectForgetMissing; reply: CountReply };
  /** Look for projects and conversations again. */
  "project.rescan": { arguments: ProjectRescan; reply: Done };
  /** Open a folder or file without adding a project. */
  "workspace.open": { arguments: WorkspaceOpen; reply: SessionReply };
  /** Drop a folder from the recent ones. */
  "workspace.forget": { arguments: WorkspaceForget; reply: Done };
  /** Choose where Deckhand keeps notes, chats, jobs, memory or Atlas's instructions. */
  "folder.set": { arguments: FolderSet; reply: Done };
  /** List a repository's checkouts and branches. */
  "worktree.list": { arguments: WorktreeList; reply: WorktreeListReply };
  /** Remove a clean checkout whose branch is merged, and that branch. */
  "worktree.remove": { arguments: WorktreeRemove; reply: Done };
  /** Start a session of a project in one of its checkouts. */
  "worktree.session": { arguments: WorktreeSession; reply: SessionReply };
  /** Open a conversation from the history, or show it if it is open. */
  "session.open": { arguments: SessionOpen; reply: SessionReply };
  /** Show an open session. */
  "session.focus": { arguments: SessionFocus; reply: Done };
  /** Show no session. All of them stay open. */
  "session.show_none": { arguments: SessionShowNone; reply: Done };
  /** Go to the next session that needs the user. */
  "session.next_needing_you": { arguments: SessionNextNeedingYou; reply: NeedingYouReply };
  /** Stop a session's tabs and close it. Its conversation stays in the history. */
  "session.close": { arguments: SessionClose; reply: Done };
  /** Hide a project, session or conversation from the left column, or show it again. */
  "session.hide": { arguments: SessionHide; reply: Done };
  /** Pin a project, session or conversation to the top, or take it off. */
  "session.pin": { arguments: SessionPin; reply: Done };
  /** Mark a session as seen with all its tabs, or its active tab as finished and not seen. */
  "session.mark_unread": { arguments: SessionMarkUnread; reply: Done };
  /** Mark everything that finished as seen, on every machine. */
  "session.mark_all_read": { arguments: SessionMarkAllRead; reply: CountReply };
  /** Search the user's old chats while they type. */
  "conversation.search": { arguments: ConversationSearch; reply: ConversationSearchReply };
  /** Show where a conversation is kept, its model and its dates. */
  "conversation.info": { arguments: ConversationInfo; reply: ConversationInfoReply };
  /** Give a conversation another title. */
  "conversation.rename": { arguments: ConversationRename; reply: Done };
  /** Go on with a copy of a conversation on another machine. */
  "conversation.resume_copy": { arguments: ConversationResumeCopy; reply: SessionReply };
  /** Take in the copy of a conversation that another machine sends, piece by piece. */
  "conversation.receive_copy": { arguments: ConversationReceiveCopy; reply: ConversationReceiveCopyReply };
  /** Open a shell in a session. */
  "shell.open": { arguments: ShellOpen; reply: TabReply };
  /** Close a tab. */
  "tab.close": { arguments: TabClose; reply: Done };
  /** Show a tab and give it the keyboard. */
  "tab.focus": { arguments: TabFocus; reply: Done };
  /** Turn a preview into a tab that stays. */
  "tab.keep": { arguments: TabKeep; reply: Done };
  /** Move a tab to another place or pane of its session. */
  "tab.move": { arguments: TabMove; reply: Done };
  /** Split a pane, and move a tab into the new one or start a shell there. */
  "pane.split": { arguments: PaneSplit; reply: PaneReply };
  /** Close a pane. Its tabs join the one beside it. */
  "pane.close": { arguments: PaneClose; reply: Done };
  /** Give a pane the keyboard. */
  "pane.focus": { arguments: PaneFocus; reply: Done };
  /** Move the divider between two panes. */
  "pane.resize": { arguments: PaneResize; reply: Done };
  /** Give all panes of a session the same room. */
  "pane.equalize": { arguments: PaneEqualize; reply: Done };
  /** Let one pane fill its session, or end that. */
  "pane.zoom": { arguments: PaneZoom; reply: Done };
  /** Copy what is selected in a terminal. */
  "terminal.copy_selection": { arguments: TerminalCopySelection; reply: Done };
  /** Open a link from a terminal, as a click on it does. */
  "terminal.open_link": { arguments: TerminalOpenLink; reply: Done };
  /** Type text into a shell, once it is at its prompt. */
  "terminal.send_text": { arguments: TerminalSendText; reply: Done };
  /** Move the keyboard to a part of the window. */
  "view.focus": { arguments: ViewFocus; reply: Done };
  /** Set the columns' widths, and which of them show. */
  "view.layout": { arguments: ViewLayout; reply: Done };
  /** Open or close a panel in the right column. */
  "view.panel": { arguments: ViewPanel; reply: Done };
  /** Fold or unfold a panel. */
  "view.panel_collapse": { arguments: ViewPanelCollapse; reply: Done };
  /** Show the sessions by project, or by what needs the user. */
  "view.sidebar": { arguments: ViewSidebar; reply: Done };
  /** Fold or unfold a section of the left column. */
  "view.fold": { arguments: ViewFold; reply: Done };
  /** Open or close a row of the projects tree. */
  "view.expand_row": { arguments: ViewExpandRow; reply: Done };
  /** Sort a section of the left column. */
  "view.sort": { arguments: ViewSort; reply: Done };
  /** Filter the left column. */
  "view.filter": { arguments: ViewFilter; reply: Done };
  /** Choose what the left column shows. */
  "view.left_tab": { arguments: ViewLeftTab; reply: Done };
  /** Show one plugin or service in detail on its page. */
  "view.page_detail": { arguments: ViewPageDetail; reply: Done };
  /** Open or close the form for a job. */
  "view.job_form": { arguments: ViewJobForm; reply: Done };
  /** Show or hide Atlas. */
  "atlas.show": { arguments: AtlasShow; reply: Done };
  /** Start Atlas without showing it. */
  "atlas.start": { arguments: AtlasStart; reply: SessionReply };
  /** Open the model chooser of Atlas. */
  "atlas.pick_model": { arguments: AtlasPickModel; reply: Done };
  /** Choose the model Atlas starts with. */
  "atlas.set_model": { arguments: AtlasSetModel; reply: Done };
  /** Give Atlas another name. */
  "atlas.set_name": { arguments: AtlasSetName; reply: Done };
  /** Count what waits for the user's decision. */
  "atlas.overview": { arguments: AtlasOverview; reply: AtlasOverviewReply };
  /** Put what is known of a conversation into Atlas's prompt, without sending it. */
  "atlas.draft": { arguments: AtlasDraft; reply: AtlasDraftReply };
  /** List the bell's notices, newest first. */
  "notice.list": { arguments: NoticeList; reply: NoticeListReply };
  /** Mark notices as read: one, a session's, or all. */
  "notice.mark_read": { arguments: NoticeMarkRead; reply: Done };
  /** Remove every notice. */
  "notice.clear": { arguments: NoticeClear; reply: Done };
  /** Put a notice into the bell: one every 5 seconds at most. */
  "notice.post": { arguments: NoticePost; reply: Done };
  /** Agree to what a question asks, and have it done. */
  "confirm.accept": { arguments: ConfirmAccept; reply: Done };
  /** Drop a question that waits for the user's yes. */
  "confirm.cancel": { arguments: ConfirmCancel; reply: Done };
  /** Answer a question an agent asks the user. */
  "ask.answer": { arguments: AskAnswer; reply: Done };
  /** End one of your own requests that is still running. */
  "request.cancel": { arguments: RequestCancel; reply: Done };
  /** Ask what became of a request whose answer never came. */
  "request.outcome": { arguments: RequestOutcome; reply: RequestOutcomeReply };
  /** Change a setting. */
  "setting.set": { arguments: SettingSet; reply: Done };
  /** Choose a local theme, layout or panel, or reset them to shipped defaults. */
  "ui.look.set": { arguments: UiLookSet; reply: Done };
  /** Change what agents may do and how far they reach. */
  "policy.set": { arguments: PolicySet; reply: Done };
  /** Tells agents what you approve. Doesn't change their permissions. */
  "standing_approval.add": { arguments: StandingApprovalAdd; reply: Done };
  /** Take back a standing approval, so that agents aren't told it any more. */
  "standing_approval.revoke": { arguments: StandingApprovalRevoke; reply: Done };
  /** Open or close the setup page. */
  "setup.open": { arguments: SetupOpen; reply: Done };
  /** Read the login shell's environment again, for new tabs. */
  "setup.refresh_shell_env": { arguments: SetupRefreshShellEnv; reply: Done };
  /** Quit Deckhand. */
  "quit": { arguments: Quit; reply: Done };
  /** Copy a new control token for scripts to the clipboard. */
  "token.copy_control": { arguments: TokenCopyControl; reply: Done };
  /** Look for a newer Deckhand. */
  "update.check": { arguments: UpdateCheck; reply: Done };
  /** Don't offer this version again. */
  "update.skip": { arguments: UpdateSkip; reply: Done };
  /** Hide the update until the next offer. */
  "update.later": { arguments: UpdateLater; reply: Done };
  /** Download the new version and check it. Nothing is installed. */
  "update.download": { arguments: UpdateDownload; reply: Done };
  /** Install the checked version and start Deckhand again. */
  "update.install": { arguments: UpdateInstall; reply: Done };
  /** Look for a new version every day, or not. */
  "update.set_check": { arguments: UpdateSetCheck; reply: Done };
  /** Decide what becomes of a session holder from another build. */
  "holder.replace": { arguments: HolderReplace; reply: Done };
  /** Find the lost session holder again, or start a new one. */
  "holder.recover": { arguments: HolderRecover; reply: Done };
  /** Start the session holder again. Its sessions end. */
  "holder.restart": { arguments: HolderRestart; reply: Done };
  /** Read every account's limits and use now. */
  "usage.refresh": { arguments: UsageRefresh; reply: UsageReply };
  /** Choose where a harness's use is read from. */
  "usage.set_sources": { arguments: UsageSetSources; reply: Done };
  /** Let paired browsers reach this machine, or stop that. */
  "web.set_access": { arguments: WebSetAccess; reply: Done };
  /** Choose the address browsers connect to, or every interface. */
  "web.set_listen": { arguments: WebSetListen; reply: Done };
  /** Show a code to pair a browser with. */
  "web.pair": { arguments: WebPair; reply: WebPairReply };
  /** List the paired browsers. */
  "web.devices": { arguments: WebDevices; reply: WebDevicesReply };
  /** Forget a paired browser. */
  "web.revoke": { arguments: WebRevoke; reply: Done };
  /** Connect to other machines, or to none. */
  "machine.set_enabled": { arguments: MachineSetEnabled; reply: Done };
  /** Let other machines connect to this one, or stop that. */
  "machine.set_reachable": { arguments: MachineSetReachable; reply: Done };
  /** Pair another machine over SSH, and install Deckhand there. */
  "machine.pair": { arguments: MachinePair; reply: MachineReply };
  /** Update Deckhand on a paired machine. */
  "machine.update": { arguments: MachineUpdate; reply: Done };
  /** Repair a paired machine over SSH. */
  "machine.repair": { arguments: MachineRepair; reply: Done };
  /** Forget a paired machine. Nothing changes there. */
  "machine.remove": { arguments: MachineRemove; reply: Done };
  /** Give a paired machine another name. */
  "machine.rename": { arguments: MachineRename; reply: Done };
  /** Connect to a paired machine now. */
  "machine.connect": { arguments: MachineConnect; reply: Done };
  /** Open a page that a paired machine serves to itself. */
  "machine.open_page": { arguments: MachineOpenPage; reply: TabReply };
  /** Start an agent: a child of yours, a tab, or a session of its own. */
  "agent.start": { arguments: AgentStart; reply: AgentStarted };
  /** Go on with an agent that has ended, or with an old conversation. */
  "agent.resume": { arguments: AgentResume; reply: AgentStarted };
  /** End an agent. */
  "agent.stop": { arguments: AgentStop; reply: Done };
  /** End an agent's current turn without stopping the agent. */
  "agent.interrupt": { arguments: AgentInterrupt; reply: Done };
  /** Start agents again on the same conversation. */
  "agent.restart": { arguments: AgentRestart; reply: AgentSetReply };
  /** Have agents read their changed settings, once they are idle. */
  "agent.reload": { arguments: AgentReload; reply: AgentSetReply };
  /** Hide the reload bar until the next change, and drop the reloads and restarts that wait. */
  "agent.reload_later": { arguments: AgentReloadLater; reply: Done };
  /** Close the banner on an agent's tab until there is something new. */
  "agent.dismiss_banner": { arguments: AgentDismissBanner; reply: Done };
  /** Send a message to an agent. */
  "agent.send": { arguments: AgentSend; reply: AgentSendReply };
  /** Answer a message that expects a reply. */
  "agent.reply": { arguments: AgentReply; reply: Done };
  /** Show what an agent is doing, and its result once it is done. */
  "agent.status": { arguments: AgentStatus; reply: AgentStatusReply };
  /** List the agents you can reach, and what you watch. */
  "agent.list": { arguments: AgentList; reply: AgentListReply };
  /** Be told once when another agent finishes, needs the user or ends, or when the program of a tab ends. */
  "agent.watch": { arguments: AgentWatch; reply: WatchReply };
  /** Stop watching an agent or a tab, or all of them. */
  "agent.unwatch": { arguments: AgentUnwatch; reply: WatchReply };
  /** Read the messages sent to you. One that you read whole counts as read. */
  "agent.inbox": { arguments: AgentInbox; reply: AgentInboxReply };
  /** Let a message through that waits for the user. */
  "agent.mail_approve": { arguments: AgentMailApprove; reply: Done };
  /** Take back a message you sent. */
  "agent.mail_cancel": { arguments: AgentMailCancel; reply: Done };
  /** Throw away a message between agents. */
  "agent.mail_drop": { arguments: AgentMailDrop; reply: Done };
  /** Keep other agents from writing to this one, or allow it again. */
  "agent.mute": { arguments: AgentMute; reply: Done };
  /** Send or drop the texts that wait for an agent to be idle. */
  "agent.held": { arguments: AgentHeld; reply: Done };
  /** Wait until something you started ends, or a reply comes. */
  "wait": { arguments: Wait; reply: WaitReply };
  /** Ask the user, and wait for the answer. */
  "ask_user": { arguments: AskUser; reply: AskUserReply };
  /** Add an account of a harness. */
  "agent.account.add": { arguments: AgentAccountAdd; reply: AccountReply };
  /** Take an account off the list. Its folder stays. */
  "agent.account.remove": { arguments: AgentAccountRemove; reply: Done };
  /** Give an account another name. */
  "agent.account.rename": { arguments: AgentAccountRename; reply: Done };
  /** Choose the account new agents start with. */
  "agent.account.set_default": { arguments: AgentAccountSetDefault; reply: Done };
  /** Install or update a harness. */
  "agent.install": { arguments: AgentInstall; reply: OpenedReply };
  /** Choose a harness's model, flags or account, everywhere or in one project. */
  "agent.configure": { arguments: AgentConfigure; reply: ChangeReply };
  /** Take back every project's own choices. */
  "agent.configure_reset": { arguments: AgentConfigureReset; reply: ChangeReply };
  /** Switch a part of a harness's Deckhand integration on or off. */
  "agent.extension": { arguments: AgentExtension; reply: Done };
  /** Show what each harness can do. */
  "agent.capabilities": { arguments: AgentCapabilities; reply: AgentCapabilitiesReply };
  /** List the rules for harnesses, and whose each is. */
  "agent.rule.list": { arguments: AgentRuleList; reply: AgentRuleListReply };
  /** Save one more rule for a harness. Below Free it waits for the user's approval, if it isn't theirs. */
  "agent.rule.set": { arguments: AgentRuleSet; reply: AgentRuleReply };
  /** Approve a rule that a plugin, an agent or a script proposes. */
  "agent.rule.approve": { arguments: AgentRuleApprove; reply: Done };
  /** Turn down a rule that a plugin, an agent or a script proposes. */
  "agent.rule.reject": { arguments: AgentRuleReject; reply: Done };
  /** Remove a rule for a harness. Others for the same part stay, and only the user removes one that isn't theirs. */
  "agent.rule.remove": { arguments: AgentRuleRemove; reply: Done };
  /** Tell Deckhand what happened in this agent. For integrations. */
  "agent.report": { arguments: AgentReport; reply: ReportReply };
  /** Show a panel of this agent beside its tab. For integrations. */
  "panel.set": { arguments: PanelSet; reply: Done };
  /** Take a panel of this agent away. For integrations. */
  "panel.remove": { arguments: PanelRemove; reply: Done };
  /** Use an action of a panel's row. */
  "panel.action": { arguments: PanelAction; reply: PanelActionReply };
  /** Leave the user a question and go on, or change one that you left. */
  "action_item.set": { arguments: ActionItemSet; reply: Done };
  /** Take back a question you left. */
  "action_item.withdraw": { arguments: ActionItemWithdraw; reply: Done };
  /** List the questions you left: open, answered and withdrawn. */
  "action_item.list": { arguments: ActionItemList; reply: ActionItemListReply };
  /** Answer a question an agent left. */
  "action_item.answer": { arguments: ActionItemAnswer; reply: Done };
  /** Comment on a page, an app, code or Deckhand's window, for the session's agent. */
  "comment.add": { arguments: CommentAdd; reply: CommentReply };
  /** Change a comment that wasn't sent yet. */
  "comment.edit": { arguments: CommentEdit; reply: Done };
  /** Delete a comment that wasn't sent yet. */
  "comment.delete": { arguments: CommentDelete; reply: Done };
  /** Mark a comment as settled, or open again. */
  "comment.resolve": { arguments: CommentResolve; reply: Done };
  /** Delete all of a session's comments that weren't sent. */
  "comment.clear": { arguments: CommentClear; reply: Done };
  /** Send a session's comments to its agent now: those of one tab, or all. */
  "comment.send": { arguments: CommentSend; reply: Done };
  /** Keep what was about to close, and its comments. */
  "comment.keep": { arguments: CommentKeep; reply: Done };
  /** List a session's comments that weren't sent yet. */
  "comment.list": { arguments: CommentList; reply: CommentListReply };
  /** Take the comments along with the user's prompt. For integrations. */
  "comment.take": { arguments: CommentTake; reply: CommentTakeReply };
  /** List a folder of a project. */
  "file.list": { arguments: FileList; reply: FileListReply };
  /** Find files by parts of their path. */
  "file.find": { arguments: FileFind; reply: FileFindReply };
  /** Search for text in the files the window shows. */
  "file.search": { arguments: FileSearch; reply: Done };
  /** Create an empty file. */
  "file.create": { arguments: FileCreate; reply: PathReply };
  /** Create a folder. */
  "file.create_folder": { arguments: FileCreateFolder; reply: PathReply };
  /** Move or rename a file or folder. */
  "file.move": { arguments: FileMove; reply: PathReply };
  /** Copy a file or folder. */
  "file.copy": { arguments: FileCopy; reply: FileCopyReply };
  /** Move files or folders to the Trash. */
  "file.trash": { arguments: FileTrash; reply: FileTrashReply };
  /** Put something from the Trash back. */
  "file.restore": { arguments: FileRestore; reply: PathReply };
  /** Show a file or folder in the file manager. */
  "file.reveal_outside": { arguments: FileRevealOutside; reply: Done };
  /** Copy a path to the clipboard. */
  "file.copy_path": { arguments: FileCopyPath; reply: TextReply };
  /** Open a file in an editor tab. */
  "file.open": { arguments: FileOpen; reply: TabReply };
  /** Show the user a file, beside what they are looking at. */
  "file.show": { arguments: FileShow; reply: FileShowReply };
  /** Open or close a folder in the Files tree. */
  "file_tree.expand": { arguments: FileTreeExpand; reply: Done };
  /** Close every folder in the Files tree. */
  "file_tree.collapse_all": { arguments: FileTreeCollapseAll; reply: Done };
  /** Show a file in the Files tree. */
  "file_tree.reveal": { arguments: FileTreeReveal; reply: Done };
  /** Show another checkout in the Files tree. */
  "file_tree.set_root": { arguments: FileTreeSetRoot; reply: Done };
  /** Filter the Files tree. */
  "file_tree.filter": { arguments: FileTreeFilter; reply: Done };
  /** Hide or show ignored files in the Files tree. */
  "file_tree.hide_ignored": { arguments: FileTreeHideIgnored; reply: Done };
  /** Show another page of the Files tree. */
  "file_tree.page": { arguments: FileTreePage; reply: Done };
  /** Open a file as a document that every client edits together. */
  "doc.open": { arguments: DocOpen; reply: DocOpenReply };
  /** Change an open document. */
  "doc.edit": { arguments: DocEdit; reply: DocEditReply };
  /** Save a document. */
  "doc.save": { arguments: DocSave; reply: DocSaveReply };
  /** Take the file's text from the disk again. */
  "doc.reload": { arguments: DocReload; reply: DocRevReply };
  /** Keep the document's text although the file changed on disk. */
  "doc.keep": { arguments: DocKeep; reply: Done };
  /** Get the text on disk, in the recovery copy or in git, to compare with. */
  "doc.compare": { arguments: DocCompare; reply: DocCompareReply };
  /** Undo your last change of a document. */
  "doc.undo": { arguments: DocUndo; reply: DocRevReply };
  /** Redo what you undid last. */
  "doc.redo": { arguments: DocRedo; reply: DocRevReply };
  /** Let go of a document in one tab or everywhere. Unsaved text is kept unless you say otherwise. */
  "doc.close": { arguments: DocClose; reply: DocCloseReply };
  /** Restore, compare or discard text that wasn't saved before Deckhand ended. */
  "doc.recover": { arguments: DocRecover; reply: DocRecoverReply };
  /** Get an image that an open document shows. */
  "doc.image": { arguments: DocImage; reply: DocImageReply };
  /** Show an open document's file, revision and cursor. */
  "doc.state": { arguments: DocState; reply: DocStateReply };
  /** Move an editor to a line. */
  "doc.goto": { arguments: DocGoto; reply: Done };
  /** Wrap long lines in an editor, or not. */
  "doc.wrap": { arguments: DocWrap; reply: Done };
  /** Open a Markdown file, or Deckhand's guide, as a page. */
  "doc.open_markdown": { arguments: DocOpenMarkdown; reply: TabReply };
  /** Show a Markdown tab's source or its page. */
  "doc.view_source": { arguments: DocViewSource; reply: Done };
  /** Scroll a Markdown tab to a heading or line. */
  "doc.scroll": { arguments: DocScroll; reply: Done };
  /** Follow a link of a Markdown tab. */
  "doc.follow_link": { arguments: DocFollowLink; reply: OpenedReply };
  /** Open the changes of a checkout in a tab. */
  "changes.open": { arguments: ChangesOpen; reply: TabReply };
  /** List a checkout's changed files. Paths and counts, no contents. */
  "changes.list": { arguments: ChangesList; reply: ChangesListReply };
  /** Show a changed file's diff in a Changes tab. */
  "changes.select": { arguments: ChangesSelect; reply: Done };
  /** Stage a changed file, or one part of it. */
  "changes.stage": { arguments: ChangesStage; reply: Done };
  /** Take a file, or one part of it, out of what is staged. */
  "changes.unstage": { arguments: ChangesUnstage; reply: Done };
  /** Throw away a file's uncommitted changes. */
  "changes.discard": { arguments: ChangesDiscard; reply: Done };
  /** Commit what is staged. */
  "changes.commit": { arguments: ChangesCommit; reply: Done };
  /** Compare an editor's text with git or the disk in a tab. */
  "changes.diff_file": { arguments: ChangesDiffFile; reply: TabReply };
  /** Make a Dry Dock: a folder that brings files of several places together. */
  "dock.create": { arguments: DockCreate; reply: DockReply };
  /** List the Dry Docks and their recipes. */
  "dock.list": { arguments: DockList; reply: DockListReply };
  /** Add a resource to a Dry Dock. */
  "dock.add_resource": { arguments: DockAddResource; reply: DockReply };
  /** Take a resource out of a Dry Dock. */
  "dock.remove_resource": { arguments: DockRemoveResource; reply: DockReply };
  /** Save a recipe for Dry Docks. */
  "dock.recipe_save": { arguments: DockRecipeSave; reply: RecipeReply };
  /** Delete a recipe. Docks made from it stay. */
  "dock.recipe_delete": { arguments: DockRecipeDelete; reply: Done };
  /** Open a web page in a tab. */
  "browser.open": { arguments: BrowserOpen; reply: TabReply };
  /** Go to another address in a browser tab. */
  "browser.navigate": { arguments: BrowserNavigate; reply: Done };
  /** Go back in a browser tab. */
  "browser.back": { arguments: BrowserBack; reply: Done };
  /** Go forward in a browser tab. */
  "browser.forward": { arguments: BrowserForward; reply: Done };
  /** Load a browser tab's page again. */
  "browser.reload": { arguments: BrowserReload; reply: Done };
  /** Stop loading a page. */
  "browser.stop": { arguments: BrowserStop; reply: Done };
  /** List the browser tabs. */
  "browser.tabs": { arguments: BrowserTabs; reply: BrowserTabsReply };
  /** Read a page as text, outline or HTML. */
  "browser.read": { arguments: BrowserRead; reply: BrowserReadReply };
  /** Take a picture of a page. */
  "browser.screenshot": { arguments: BrowserScreenshot; reply: ScreenshotReply };
  /** Wait until a page has loaded or shows something. */
  "browser.wait": { arguments: BrowserWait; reply: BrowserWaitReply };
  /** Read what a page wrote to its console. */
  "browser.console": { arguments: BrowserConsole; reply: PageLogReply };
  /** Read which requests a page made. */
  "browser.network": { arguments: BrowserNetwork; reply: PageNetworkReply };
  /** Click in a page. */
  "browser.click": { arguments: BrowserClick; reply: PointerReply };
  /** Move the pointer over something in a page. */
  "browser.hover": { arguments: BrowserHover; reply: PointerReply };
  /** Type text into a field of a page. */
  "browser.type": { arguments: BrowserType; reply: TypeReply };
  /** Press keys in a page. */
  "browser.press": { arguments: BrowserPress; reply: PressReply };
  /** Scroll a page. */
  "browser.scroll": { arguments: BrowserScroll; reply: ScrollReply };
  /** Choose an option of a list in a page. */
  "browser.select": { arguments: BrowserSelect; reply: SelectReply };
  /** Give files to a page, once the user agrees. */
  "browser.upload": { arguments: BrowserUpload; reply: UploadReply };
  /** Make a page larger or smaller. */
  "browser.zoom": { arguments: BrowserZoom; reply: Done };
  /** Find text in a page. */
  "browser.find": { arguments: BrowserFind; reply: Done };
  /** Close a page's find bar. */
  "browser.find_close": { arguments: BrowserFindClose; reply: Done };
  /** Cut, copy, paste or undo in a page. */
  "browser.edit": { arguments: BrowserEdit; reply: Done };
  /** Open or close the developer tools of a page. */
  "browser.devtools": { arguments: BrowserDevtools; reply: Done };
  /** Open a page in the default browser. */
  "browser.open_outside": { arguments: BrowserOpenOutside; reply: Done };
  /** Accept, refuse, cancel or open a download. */
  "browser.download": { arguments: BrowserDownload; reply: Done };
  /** Answer a page's dialog. */
  "browser.answer_dialog": { arguments: BrowserAnswerDialog; reply: Done };
  /** Allow or block what a page asks for, this once. */
  "browser.answer_permission": { arguments: BrowserAnswerPermission; reply: Done };
  /** Open a blocked popup, or leave it. */
  "browser.answer_popup": { arguments: BrowserAnswerPopup; reply: PopupReply };
  /** Allow or block an agent's upload. */
  "browser.answer_upload": { arguments: BrowserAnswerUpload; reply: Done };
  /** Stop what agents do in a browser tab. */
  "browser.stop_agent": { arguments: BrowserStopAgent; reply: Done };
  /** Take a browser tab over from its agents, or hand it back. */
  "browser.take_over": { arguments: BrowserTakeOver; reply: Done };
  /** Open an app of the project, or a program that draws into a tab. */
  "app.open": { arguments: AppOpen; reply: TabReply };
  /** List the project's apps. */
  "app.list": { arguments: AppList; reply: AppListReply };
  /** Start an app tab's program again. */
  "app.restart": { arguments: AppRestart; reply: Done };
  /** Send input to an app tab. */
  "app.input": { arguments: AppInput; reply: CountReply };
  /** Read an app tab's last events. */
  "app.events": { arguments: AppEvents; reply: AppEventsReply };
  /** Call a method of the program in an app tab. */
  "app.call": { arguments: AppCall; reply: AppCallReply };
  /** Take a picture of an app tab. */
  "app.screenshot": { arguments: AppScreenshot; reply: AppScreenshotReply };
  /** Draw an app's boxes over its tab, or not. */
  "app.inspect": { arguments: AppInspect; reply: Done };
  /** Search notes, old chats, skills and timelines. */
  "memory.search": { arguments: MemorySearch; reply: MemorySearchReply };
  /** Read a note, a skill, an entry of a timeline or a part of an old chat. */
  "memory.open": { arguments: MemoryOpen; reply: MemoryOpenReply };
  /** Save a note for later agents, or replace one. */
  "memory.note": { arguments: MemoryNote; reply: NoteReply };
  /** Remove a note, or an entry of a timeline, for good. */
  "memory.forget": { arguments: MemoryForget; reply: ForgetReply };
  /** Add a line to the project's timeline: what happened. */
  "memory.log": { arguments: MemoryLog; reply: LogReply };
  /** Read a timeline: what happened, with older things summed up. */
  "memory.timeline": { arguments: MemoryTimeline; reply: TimelineReply };
  /** Sum up a block of a timeline in one line. */
  "memory.nap": { arguments: MemoryNap; reply: NapReply };
  /** Have a block of a timeline summed up anew. */
  "memory.forget_block": { arguments: MemoryForgetBlock; reply: ForgetBlockReply };
  /** Have a note read at every start, or not any more. */
  "memory.pin": { arguments: MemoryPin; reply: NoteReply };
  /** Keep agents from changing a note, or allow it again. */
  "memory.lock": { arguments: MemoryLock; reply: NoteReply };
  /** Give a note to another project, a folder or everyone. */
  "memory.move": { arguments: MemoryMove; reply: NoteReply };
  /** Put a note back as it was before a change. */
  "memory.undo": { arguments: MemoryUndo; reply: Done };
  /** Ask the memory index with one SQL query that changes nothing. */
  "memory.sql": { arguments: MemorySql; reply: SqlReply };
  /** Write all notes and timelines down as Markdown, for a person to read. */
  "memory.export": { arguments: MemoryExport; reply: MemoryExportReply };
  /** Build the memory index again. */
  "memory.rebuild": { arguments: MemoryRebuild; reply: Done };
  /** Switch agent memory on or off. */
  "memory.set_enabled": { arguments: MemorySetEnabled; reply: Done };
  /** Choose how long old chats can be searched. */
  "memory.set_retention": { arguments: MemorySetRetention; reply: Done };
  /** Let two projects find each other's chats and notes, or stop that. */
  "memory.link_projects": { arguments: MemoryLinkProjects; reply: Done };
  /** List the skills. */
  "skill.list": { arguments: SkillList; reply: SkillListReply };
  /** Add, change or archive a skill. */
  "skill.write": { arguments: SkillWrite; reply: SkillReply };
  /** Check a skill's text for problems. */
  "skill.lint": { arguments: SkillLint; reply: LintReply };
  /** Make a draft an active skill. */
  "skill.graduate": { arguments: SkillGraduate; reply: SkillReply };
  /** Choose where a skill is offered. */
  "skill.scope": { arguments: SkillScope; reply: SkillReply };
  /** Trust the files beside a skill, or beside all of them, as they are now. */
  "skill.trust": { arguments: SkillTrust; reply: SkillsTrusted };
  /** Run the checks a skill names. */
  "skill.verify": { arguments: SkillVerify; reply: SkillVerifyReply };
  /** Remove a skill. It can be restored. */
  "skill.remove": { arguments: SkillRemove; reply: AdoptReply };
  /** Delete an archived skill for good. */
  "skill.purge": { arguments: SkillPurge; reply: Done };
  /** Count that a skill was used. */
  "skill.record_use": { arguments: SkillRecordUse; reply: Done };
  /** Take a harness's own skills over into Deckhand: one, or all. */
  "skill.adopt": { arguments: SkillAdopt; reply: AdoptReply };
  /** List the agent profiles: what a subagent can be started as. */
  "agent.profile.list": { arguments: AgentProfileList; reply: AgentProfileListReply };
  /** Change an agent profile. */
  "agent.profile.set": { arguments: AgentProfileSet; reply: ProfileReply };
  /** Create an agent profile. */
  "agent.profile.create": { arguments: AgentProfileCreate; reply: ProfileReply };
  /** Create an agent profile from another one. */
  "agent.profile.clone": { arguments: AgentProfileClone; reply: ProfileReply };
  /** Remove an agent profile, or set a built-in one back. This can be undone. */
  "agent.profile.remove": { arguments: AgentProfileRemove; reply: ProfileReply };
  /** Archive an agent profile, or bring it back. */
  "agent.profile.archive": { arguments: AgentProfileArchive; reply: ProfileReply };
  /** Delete an archived agent profile for good. */
  "agent.profile.purge": { arguments: AgentProfilePurge; reply: Done };
  /** Take a harness's own agent profiles over into Deckhand: one, or all. */
  "agent.profile.adopt": { arguments: AgentProfileAdopt; reply: AdoptReply };
  /** Show the instructions every harness gets. */
  "library.instructions": { arguments: LibraryInstructions; reply: InstructionsReply };
  /** Change the shared instructions, or a harness's own. */
  "library.instructions_set": { arguments: LibraryInstructionsSet; reply: InstructionReply };
  /** Take a harness's own instruction file over into Deckhand. */
  "library.instructions_adopt": { arguments: LibraryInstructionsAdopt; reply: AdoptReply };
  /** Show what each harness would be told in a project. */
  "library.instruction_plan": { arguments: LibraryInstructionPlan; reply: InstructionPlanReply };
  /** Write what a harness, or every one, is told in a project where it reads it. */
  "library.instruction_apply": { arguments: LibraryInstructionApply; reply: InstructionPlanReply };
  /** List the tools a project's agents have, and why. */
  "library.tools": { arguments: LibraryTools; reply: ToolsReply };
  /** Switch tools on or off, everywhere or in one project. */
  "library.tool_activate": { arguments: LibraryToolActivate; reply: ChangeReply };
  /** Offer only the tools Deckhand assigns, or all. */
  "library.tool_policy": { arguments: LibraryToolPolicy; reply: ChangeReply };
  /** Create a prompt or slash command. */
  "library.prompt_create": { arguments: LibraryPromptCreate; reply: PromptReply };
  /** Save a setup template. */
  "library.template_save": { arguments: LibraryTemplateSave; reply: TemplateReply };
  /** Use a setup template in a project. */
  "library.template_apply": { arguments: LibraryTemplateApply; reply: TemplateReply };
  /** Bring a template's changes to the projects that use it. */
  "library.template_sync": { arguments: LibraryTemplateSync; reply: TemplateReply };
  /** Take a project off its template. Its choices stay. */
  "library.template_unlink": { arguments: LibraryTemplateUnlink; reply: ChangeReply };
  /** List what was put away when something was taken over. */
  "library.adoptions": { arguments: LibraryAdoptions; reply: AdoptionsReply };
  /** Put back what was put away. */
  "library.adoption_restore": { arguments: LibraryAdoptionRestore; reply: Done };
  /** Delete a backup for good. */
  "library.adoption_purge": { arguments: LibraryAdoptionPurge; reply: Done };
  /** List what was changed, by whom and why. */
  "ledger.list": { arguments: LedgerList; reply: LedgerReply };
  /** Find files that were changed outside Deckhand. */
  "ledger.check": { arguments: LedgerCheck; reply: LedgerCheckReply };
  /** Write down a change that was made outside Deckhand. */
  "ledger.record": { arguments: LedgerRecord; reply: ChangeReply };
  /** Undo a change, or all since a time. */
  "ledger.undo": { arguments: LedgerUndo; reply: UndoReply };
  /** List the changes agents propose. */
  "proposal.list": { arguments: ProposalList; reply: ProposalsReply };
  /** Accept a proposal. */
  "proposal.approve": { arguments: ProposalApprove; reply: ProposalReply };
  /** Turn a proposal down. */
  "proposal.dismiss": { arguments: ProposalDismiss; reply: ProposalReply };
  /** List the proposals that were turned down for good. */
  "proposal.rejected": { arguments: ProposalRejected; reply: RejectedReply };
  /** Allow a proposal again that was turned down for good. */
  "proposal.restore": { arguments: ProposalRestore; reply: Done };
  /** Let one agent change named things without asking. */
  "grant.create": { arguments: GrantCreate; reply: GrantReply };
  /** List what agents may change without asking. */
  "grant.list": { arguments: GrantList; reply: GrantsReply };
  /** Pause a grant. */
  "grant.pause": { arguments: GrantPause; reply: Done };
  /** Go on with a paused grant. */
  "grant.resume": { arguments: GrantResume; reply: Done };
  /** End a grant. */
  "grant.revoke": { arguments: GrantRevoke; reply: Done };
  /** Make a grant narrower. */
  "grant.narrow": { arguments: GrantNarrow; reply: Done };
  /** Undo a group of changes made under a grant. */
  "grant.undo_group": { arguments: GrantUndoGroup; reply: UndoReply };
  /** List the jobs. */
  "job.list": { arguments: JobList; reply: JobListReply };
  /** List a job's last runs. */
  "job.runs": { arguments: JobRuns; reply: JobRunsReply };
  /** Read the report of a job's run. */
  "job.report": { arguments: JobReport; reply: JobReportReply };
  /** Go on with a run's open points in Atlas. */
  "job.follow_up": { arguments: JobFollowUp; reply: Done };
  /** Run a job now. */
  "job.run": { arguments: JobRun; reply: JobReply };
  /** Stop a job that runs, or all of them. */
  "job.stop": { arguments: JobStop; reply: CountReply };
  /** Pause a job, or all of them. Running jobs finish; no new ones start. */
  "job.pause": { arguments: JobPause; reply: Done };
  /** Go on with a paused job, or with all of them. */
  "job.resume": { arguments: JobResume; reply: Done };
  /** Save the text of a job's note. */
  "job.save": { arguments: JobSave; reply: JobReply };
  /** Create a job. */
  "job.create": { arguments: JobCreate; reply: JobReply };
  /** Mark runs as read, or their open points as handled: of one job, or of all. */
  "job.mark_read": { arguments: JobMarkRead; reply: Done };
  /** Switch a job on or off. */
  "job.set_enabled": { arguments: JobSetEnabled; reply: Done };
  /** Move a job's note to the Trash. What is known of its runs stays. */
  "job.trash": { arguments: JobTrash; reply: Done };
  /** Give a job to a project, Atlas or the chats. */
  "job.set_owner": { arguments: JobSetOwner; reply: Done };
  /** Open a job's note, last report or run folder. */
  "job.open": { arguments: JobOpen; reply: OpenedReply };
  /** Choose the Pi that jobs start. */
  "job.set_pi_path": { arguments: JobSetPiPath; reply: Done };
  /** Set what a job may cost and how long it may run. */
  "job.set_limits": { arguments: JobSetLimits; reply: Done };
  /** List the services and how they are. */
  "service.list": { arguments: ServiceList; reply: ServiceListReply };
  /** Read a service's log. */
  "service.logs": { arguments: ServiceLogs; reply: ServiceLogsReply };
  /** Start a service. */
  "service.start": { arguments: ServiceStart; reply: ServiceStateReply };
  /** Stop a service, and keep it stopped. */
  "service.stop": { arguments: ServiceStop; reply: ServiceStateReply };
  /** Stop a service and start it again. */
  "service.restart": { arguments: ServiceRestart; reply: ServiceStateReply };
  /** Create or change a service. Saving approves it. */
  "service.save": { arguments: ServiceSave; reply: ServiceReply };
  /** Stop a service and delete it with its logs. */
  "service.delete": { arguments: ServiceDelete; reply: Done };
  /** List the plugins. */
  "plugin.list": { arguments: PluginList; reply: PluginListReply };
  /** Compare the plugins with what was approved. */
  "plugin.check": { arguments: PluginCheck; reply: PluginListReply };
  /** Read the files of a plugin, or of all, again. */
  "plugin.reload": { arguments: PluginReload; reply: PluginListReply };
  /** Propose a plugin or a new version. It waits for the user's review. */
  "plugin.propose": { arguments: PluginPropose; reply: PluginReply };
  /** Approve this version of a plugin, or switch it on again. */
  "plugin.approve": { arguments: PluginApprove; reply: PluginReply };
  /** Let this version of another machine's plugin draw its panel here. Nothing of it runs here. */
  "plugin.approve_remote_panel": { arguments: PluginApproveRemotePanel; reply: Done };
  /** Take back that another machine's plugin may draw its panel here. */
  "plugin.revoke_remote_panel": { arguments: PluginRevokeRemotePanel; reply: Done };
  /** Stop a plugin, or every one, until you approve it again. */
  "plugin.disable": { arguments: PluginDisable; reply: PluginDisableReply };
  /** Go back to a plugin's previous version. */
  "plugin.revert": { arguments: PluginRevert; reply: PluginRevertReply };
  /** Do what a click on a plugin does. */
  "plugin.open": { arguments: PluginOpen; reply: PluginOpenReply };
  /** Switch plugins on or off altogether. This is the switch in Settings. */
  "plugin.set_enabled": { arguments: PluginSetEnabled; reply: Done };
  /** Stop every plugin until you go on, also after a restart. Each stays approved. */
  "plugin.pause_all": { arguments: PluginPauseAll; reply: Done };
  /** Let plugins hide rows, or not. */
  "plugin.allow_hide_rows": { arguments: PluginAllowHideRows; reply: Done };
  /** Run an action of a plugin, as that plugin. */
  "plugin.action": { arguments: PluginCall; reply: Done };
  /** Add an action to the palette. For plugins. */
  "plugin.register_action": { arguments: PluginRegisterAction; reply: Done };
  /** Say how a run of a plugin's code ended. For plugins. */
  "plugin.report": { arguments: PluginReport; reply: Done };
  /** Ask the user for a word or a choice. For plugins. */
  "plugin.prompt": { arguments: PluginPrompt; reply: PluginPromptAnswer };
  /** Answer a plugin's question. */
  "plugin.prompt_reply": { arguments: PluginPromptReply; reply: Done };
  /** Run a command. For plugins that may. */
  "plugin.exec": { arguments: PluginExec; reply: ExecReply };
  /** Show how a plugin's command is going. */
  "plugin.exec_status": { arguments: PluginExecStatus; reply: ExecStatusReply };
  /** End a plugin's command. */
  "plugin.exec_cancel": { arguments: PluginExecCancel; reply: Done };
  /** Show a line of your own beside a session, or change it. */
  "plugin.bar_set": { arguments: PluginBarSet; reply: Done };
  /** Take a line of your own away. */
  "plugin.bar_remove": { arguments: PluginBarRemove; reply: Done };
  /** Give a session's or file's row a colour, an icon or a place. */
  "plugin.style_set": { arguments: PluginStyleSet; reply: Done };
  /** Take your own styles away: those that match, or all. */
  "plugin.style_clear": { arguments: PluginStyleClear; reply: Done };
  /** Read or write the plugin's own data. Its panels see a change at once. */
  "plugin.store": { arguments: PluginStore; reply: StoreReply };
}

/**
 * What `confirm.accept` takes: whoever has it may say yes. Only somebody who `may_answer` is told it.
 */
export type AcceptToken = Secret;
export type AccountName = string;
export type AccountReply = { account: AccountName, tab?: TabId, };
/**
 * `can_remove`: it isn't the one the user's own shell has, which stays. `method`: how it signs in. `models`: how many it offers. `problem`: why it can't be used, like a folder that is gone.
 */
export type AccountRow = { harness: HarnessId, account: AccountName, is_default: boolean, can_remove: boolean, signed_in?: boolean, method?: Line, models?: number, folder?: OnlyHere<HostPath>, problem?: Line, };
export type AccountSetting = { account?: AccountName, };
/**
 * A kind of change that can need a yes of its own, whatever the area.
 */
export type Act = "close_tab" | "restart_agent" | "change_settings" | "quit" | "delete" | "write_files" | "open_link" | "write_library" | "write_note" | "curate_notes" | "write_skill" | "customise" | "message_agent";
/**
 * `rev`: of what is `asked`. The core gives each question of an agent one that none has had before, and a changed one is another
 * question. `free_text`: the user may write an answer of their own.
 */
export type ActionItem = { asked: ActionItemSet, rev: Count, state: ActionItemState, free_text: boolean, };
/**
 * `rev`: of the item the user saw, so an answer to an older one is refused. `chosen`: as in `ask.answer`. `changes`: the revision of
 * the answer that this one takes the place of (`ItemAnswered`). Without it only an item that has none is answered.
 */
export type ActionItemAnswer = { agent: AgentRef, item: Line, rev: Count, changes?: Count, chosen?: Array<number>, text?: Text, };
/**
 * The caller's own.
 */
export type ActionItemList = Record<symbol, never>;
/**
 * All that are open, and the last 50 of the others. The oldest first.
 */
export type ActionItemListReply = { items: Array<ActionItem>, };
/**
 * One question that doesn't wait: a new one, or all of the one that has this name already. The others stay as they
 * are. `item`: the agent's own name for it. `only_options`: as in `ask_user`. `otherwise`: what the agent does until there is an answer. If anything
 * is different from before, an answer that was there doesn't count any more, and the user is asked anew.
 */
export type ActionItemSet = { item: Line, question: Line, context?: Text, options?: Array<AskOption>, several?: boolean, only_options?: boolean, otherwise?: Text, };
export type ActionItemState = { "state": "open" } & ItemOpen | { "state": "answered" } & ItemAnswered | { "state": "withdrawn" } & ItemWithdrawn;
/**
 * The user needn't answer it any more. It stays in the list as withdrawn.
 */
export type ActionItemWithdraw = { item: Line, };
export type ActionsView = { can: Array<(CommandName | (string & {}))>, };
/**
 * When several fit an agent, the first of `NotStarted`, `Exited`, `Unknown`, `NeedsUser`, `Parked`, `Working`,
 * `WaitingOnBackground`, `Idle` is the one told.
 */
export type ActivityState = { "state": "not_started" } & NotStarted | { "state": "working" } & Working | { "state": "waiting_on_background" } & WaitingOnBackground | { "state": "needs_user" } & NeedsUser | { "state": "parked" } & Parked | { "state": "idle" } & Idle | { "state": "unknown" } & Unknown | { "state": "exited" } & Exited;
export type AdoptReply = { items: Array<AdoptRow>, digest: Sha256, done: boolean, change?: ChangeId, proposal?: ProposalId, };
/**
 * `skipped`, `failed`: why. `links_kept`: they lead there and weren't ours to remove.
 */
export type AdoptRow = { name: Line, source: HostPath, to: HostPath, can_archive: boolean, archived: boolean, harness?: HarnessId, account?: Line, description?: Line, bytes?: Count, files?: Array<string>, files_trusted?: boolean, under_link?: boolean, skipped?: Line, failed?: Line, backup?: AdoptionId, links_removed?: Array<HostPath>, links_kept?: Array<HostPath>, };
export type AdoptionId = `adopt_${string}` | `adopt_${string}@${string}`;
/**
 * `name`: the last part of `source`. `source`, `to`, `links`: only at this machine.
 */
export type AdoptionRow = { backup: AdoptionId, name: Line, kind: Line, at: Wall, archived: boolean, source?: HostPath, to?: HostPath, harness?: HarnessId, account?: Line, restored?: Wall, links?: Array<LinkRow>, };
export type AdoptionsReply = { backups: Array<AdoptionRow>, };
/**
 * The answers that come again, right after the welcome: those with a serial above `after`, up to `up_to`. (The same
 * number twice: none.) The client takes `after` as its own, whatever it is. If it is more than the `received` of its
 * hello, the ones between are gone: it asks what became of those requests. If it is less, the core counts anew, and all
 * that comes now is new. What comes again names its streams, and they don't come a second time. Every answer after `up_to`
 * is a new one, and brings them. (All of it: `message`, 4.)
 */
export type Again = { after: Count, up_to: Count, };
/**
 * `name`: only for Antigravity, and needed there without a `folder`, for a new profile: the name that stays whatever it is
 * called. Its folder and Pi's provider go by it, so it is short, in lower case, of letters, digits and `-`.
 */
export type AgentAccountAdd = { harness: HarnessId, folder?: HostPath, label?: AccountName, name?: AccountName, sign_in?: SignIn, };
export type AgentAccountRemove = { harness: HarnessId, account: AccountName, };
export type AgentAccountRename = { harness: HarnessId, account: AccountName, label: AccountName, };
/**
 * Without `account`: the harness's own default again.
 */
export type AgentAccountSetDefault = { harness: HarnessId, account?: AccountName, };
export type AgentCapabilities = { harness?: HarnessId, };
export type AgentCapabilitiesReply = { harnesses: Array<HarnessRow>, };
export type AgentChanged = { agent: AgentId, harness: HarnessId, from: ActivityState, to: ActivityState, tab?: TabId, session?: SessionId, };
/**
 * One agent's chat, instead of every chat in `ViewName::Chat`.
 */
export type AgentChat = { agent: AgentId, };
/**
 * Without a value the setting is the default again.
 */
export type AgentConfigure = { harness: HarnessId, set: HarnessSetting, place: Place, };
/**
 * Every project's own choices go back to the defaults. With `change`: instead, what that change of `agent.configure`, or of this,
 * had set is as it was before. `ledger.undo` has it done.
 */
export type AgentConfigureReset = { change?: ChangeId, };
/**
 * Only the banner the user saw, in the run in which they saw it.
 */
export type AgentDismissBanner = { agent: AgentRef, kind: BannerKind, revision: Serial, };
export type AgentExtension = { harness: HarnessId, extension: Line, on: boolean, };
/**
 * Texts that wait in a tab until its agent is idle. `revision`: of the list that the user saw (`AgentTab`). If it is another one by
 * now, this is refused as `stale`.
 */
export type AgentHeld = { agent: AgentRef, action: HeldAction, revision: Count, };
export type AgentId = `agt_${number}` | `agt_${number}@${string}`;
/**
 * What was sent to the caller. With `mail`: that one, and it counts as read.
 */
export type AgentInbox = { mail?: MailId, };
export type AgentInboxReply = { mail: Array<MailRow>, };
/**
 * Echo the exact `item`, `target` and `command` offered. To dismiss the output give its `tab` instead.
 */
export type AgentInstall = { harness: HarnessId, action: InstallAction, item?: Line, target?: Line, command?: Line, tab?: TabId, };
/**
 * Ends the agent's current turn and leaves the agent running.
 */
export type AgentInterrupt = { agent: AgentRef, };
export type AgentList = { project?: ProjectId, };
/**
 * `watching`: what the caller watches. `level`: how much an agent like the caller may do where it is.
 */
export type AgentListReply = { agents: Array<AgentRow>, watching?: Array<WatchRow>, level?: Level, };
export type AgentMailApprove = { mail: MailId, };
export type AgentMailCancel = { mail: MailId, };
export type AgentMailDrop = { mail: MailId, };
export type AgentMute = { agent: AgentRef, muted: boolean, };
/**
 * `restart`: only `agent.restart` helps, else `agent.reload` is enough. That is each agent's own: after an update of
 * Deckhand one can read its new part, and another was started with the old one's folder. `runs`: the version of the
 * harness it is.
 */
export type AgentNeed = { restart: boolean, state: NeedState, offer?: OfferKind, runs?: Line, };
/**
 * `run`: the run this news is about, as in `agent.status`.
 * `result_file`: all of a result that is too long for `agent.status`.
 * `unheard`: which messages of the reader's came too late, since it has ended, and what to do about it.
 * `stalled`: it stands still in its turn, since then.
 */
export type AgentNews = { agent: AgentId, run: Positive, title: Line, activity: ActivityState, result?: Text, result_file?: HostPath, unheard?: Line, stalled?: Wall, };
/**
 * `rev`: goes up with each change of it. `panel.action` says which one the user saw.
 */
export type AgentPanel = { panel: Line, title: Line, rev: Count, rows: Array<PanelRow>, };
export type AgentPlace = { "kind": "child" } & AsChild | { "kind": "tab" } & AsTab | { "kind": "session" } & AsSession;
/**
 * `all`: every one that isn't in Deckhand yet.
 */
export type AgentProfileAdopt = { which: OrAll<FromSource>, scope: ProfileScope, role?: Line, archive_source?: boolean, digest?: Sha256, };
export type AgentProfileArchive = { role: Line, scope: ProfileScope, archived: boolean, hash?: Sha256, };
export type AgentProfileClone = { from: Line, from_scope: ProfileScope, role: Line, scope: ProfileScope, };
/**
 * `fields` has to say the `harnesses`. What else it doesn't say is as in `template`. Without `projects` there either,
 * it is wherever `scope` says, and without `tools` it has what its harness gives it.
 */
export type AgentProfileCreate = { role: Line, scope: ProfileScope, template?: Line, fields?: ProfileFields, body?: Text, };
export type AgentProfileList = { edit?: Line, };
/**
 * `as_of`, `problem`: as in `SkillListReply`.
 */
export type AgentProfileListReply = { profiles: Array<ProfileRow>, native: Array<NativeRow>, templates: Array<ProfileTemplate>, as_of?: Wall, problem?: Line, };
export type AgentProfilePurge = { role: Line, scope: ProfileScope, };
export type AgentProfileRemove = { role: Line, scope: ProfileScope, hash?: Sha256, };
/**
 * Without a field, it stays as it is. `text` replaces the whole file.
 */
export type AgentProfileSet = { role: Line, scope: ProfileScope, text?: Text, fields?: ProfileFields, reset?: boolean, hash?: Sha256, };
export type AgentRef = `agt_${string}` | `tab_${string}` | "parent" | "atlas";
/**
 * Reads its changed settings and extensions, once it is idle. Of those that need an offer, the ones for whom that is
 * enough (`AgentNeed.restart`): the others are in `cant`. `wrong_kind` if it is enough for none, and `unsupported` for a
 * harness that can't. The user is asked as their settings say, and each time before an agent has several others do it.
 */
export type AgentReload = { which: AgentSet, };
/**
 * Puts an offer (`HarnessOffer`) off until the next change of that kind. What waits for an agent to be idle because
 * of it is dropped, and the other offers stay.
 */
export type AgentReloadLater = { harness: HarnessId, offer: OfferKind, };
export type AgentReply = { mail: MailId, text: SomeText, };
/**
 * `began`: when the hook that saw it was started, in nanoseconds. A harness runs hooks side by side, so one
 * can come after a later one. Of each thing the newest word counts, and a task whose end comes before its
 * beginning is never shown (`activity`).
 * `takes_news`: this hook can show its agent a text. Then what the agent has to be told comes with the answer, for a harness
 * that can't be sent anything. An integration with a link is sent notices, and says it only when a turn begins into which it can
 * put a text: what is `quiet` begins no turn itself, and goes along with that one.
 * **Over links only the one speaks for an agent that said last how everything is:** its first report begins with `now`. One over
 * another link is refused with `not_now`, and nothing of it counts.
 * **A result counts once its report was answered.** So whoever reports waits for that, 2 s at most, before it lets its program
 * end. What isn't answered by then is gone with the program.
 *
 * **For whoever writes an integration:**
 *
 * 1. One hook is one report, and what it saw stands in it in the order in which it happened.
 * 2. A report is of one conversation, and names it in `conversation` if the harness does. A link that changes it sends first what is
 *    left of the one before, in a report of its own. What is of a conversation that is over by then counts for nothing, all of it.
 * 3. Whoever sees that a conversation begins or goes on says `resumed`, and again in each report until one with it was answered.
 *    Its agent starts nobody in it before that.
 * 4. Say `tasks` only when there is a list, even if empty. A background-only list (Claude's `Stop` or `SubagentStop`)
 *    says `background`. If any running entries could not be included, say `cut`: absence does not mean an end.
 * 5. `turn_ended` without `how` if all that is known is that no turn runs, as after Esc.
 * `delivery_digest`: only after this child verified and loaded that exact managed library delivery.
 */
export type AgentReport = { facts: Array<Fact>, conversation?: ConversationFact, began?: Serial, takes_news?: boolean, delivery_digest?: Sha256, };
/**
 * An agent's command on its way to another machine: as the agent's, never as the user's. A message of
 * its own, so that nobody who overlooks a field takes it for the user's. `rights`: as the agent's own
 * machine worked them out. The other applies its own rules on top.
 */
export type AgentRequest = { id: RequestId, agent: AgentId, rights: AgentRights, command: Command, };
/**
 * Ends one that runs, and starts it anew where it was. One that has ended goes on with `agent.resume`.
 * `losing_work`: it was seen to be at work. Scripts and plugins restart several at once and no certain one, and the user
 * is asked each time.
 */
export type AgentRestart = { which: AgentSet, losing_work?: boolean, };
/**
 * `prompt`: what it is to do now. Without one it waits for a message. `model`: another one than it had. `pick_model`: its
 * model chooser opens once it is up. `anew`: a subagent does what it was started for once more, from the beginning: with its first
 * prompt, model and folder, in a new conversation. Without a prompt it is told to go on where it stopped.
 */
export type AgentResume = { what: Ended, prompt?: Text, model?: Line, pick_model?: boolean, size?: StartSize, anew?: boolean, };
/**
 * What one running agent may do, as the machine it runs on worked it out: the least of all of these.
 * `bounds`: what no setting of this machine changes, since whoever started it chose so, or its own machine says
 * so. `set`: the settings here, for its own role and for those of the agents it was started by.
 * `opens_tabs`: it wasn't itself opened by an agent.
 */
export type AgentRights = { role: AgentRole, opens_tabs: boolean, bounds: Bounds, set: Array<RoleRights>, };
/**
 * What an agent is here for. Each has a policy of its own.
 */
export type AgentRole = "atlas" | "tab_agent" | "job";
/**
 * `run`: which run of this agent, from one on.
 * `stalled`: one that an agent started stands still in its turn, since then.
 */
export type AgentRow = { agent: AgentId, run: Positive, harness: HarnessId, role: AgentRole, activity: ActivityState, placement: Placement, confinement: Confinement, tab?: TabId, session?: SessionId, conversation?: ConversationId, parent?: AgentId, title?: Line, folder?: HostPath, model?: Line, thinking?: Line, account?: Line, muted?: boolean, context?: ContextUse, tasks?: Array<TaskRow>, last_message?: Line, stalled?: Wall, };
export type AgentRuleApprove = { rule: RuleId, };
export type AgentRuleList = Record<symbol, never>;
export type AgentRuleListReply = { rules: Array<AgentRuleRow>, };
export type AgentRuleReject = { rule: RuleId, };
export type AgentRuleRemove = { rule: RuleId, };
/**
 * `pending`: it waits for the user's approval.
 */
export type AgentRuleReply = { rule: RuleId, pending: boolean, };
/**
 * `row`: what it is for. `by`: whose it is. It outlasts an agent. All scripts together count as one. `runs_install`, `runs_update`: the
 * commands with everything filled in, as they would run.
 */
export type AgentRuleRow = { rule: RuleId, harness: HarnessId, row: Line, pending: boolean, status: Array<StatusRule>, by: Caller, min_version?: Line, install?: Line, update?: Line, runs_install?: Line, runs_update?: Line, why?: Line, created?: Wall, };
/**
 * One more rule, also if there is one for this row already. `row`: which part of the harness's setup it changes, like
 * `pi-subagents`.
 */
export type AgentRuleSet = { harness: HarnessId, row: Line, min_version?: Line, install?: Line, update?: Line, status?: Array<StatusRule>, why?: Line, };
/**
 * `wake`: it starts a turn if it is idle. `expects_reply`: the reply can be waited for. `conversation` and
 * `folder`: what the sender takes it to be at; if it isn't any more, nothing is sent. Without `expires_ms`, one that
 * expects a reply waits two minutes for it, and any other until it is read.
 */
export type AgentSend = { to: AgentRef, text: SomeText, wake?: boolean, expects_reply?: boolean, expires_ms?: Positive, images?: Array<ImageData>, conversation?: ConversationId, folder?: FileArg, };
/**
 * `ahead`: how many wait before it, and `waits`: for what.
 */
export type AgentSendReply = { mail: MailId, state: MailState, ahead?: number, waits?: Line, expires?: Wall, };
export type AgentSet = { "kind": "one" } & OneAgent | { "kind": "changed" } & ChangedAgents | { "kind": "all" } & AllAgents;
/**
 * `now` are at it, `once_idle` follow, and `cant` have no way to.
 */
export type AgentSetReply = { now: Array<AgentId>, once_idle: Array<AgentId>, cant: Array<AgentId>, };
/**
 * `key`: the caller's own name for this agent. The same key again gives the one already running, and of the caller's own
 * subagents also one that has ended, as long as `agent.status` knows it (`already_running` is false then). `flags`: from the user
 * and their scripts. An agent that gives any is refused (`user_only`): with them a harness starts other programs, and
 * asks less. `use_default_for_now`: if what the project chose can't be read (`choices_unreadable`), this one start does
 * without it. Nothing else is passed by that: not an account that is gone (`project_choice_gone`).
 */
export type AgentStart = { harness: HarnessId, place: AgentPlace, key?: Line, title?: Line, prompt?: Text, profile?: Line, model?: Line, thinking?: Line, account?: AccountName, folder?: FileArg, flags?: Array<string>, rights?: Bounds, placement?: Placement, required_tools?: Array<Line>, launch_revision?: Line, use_default_for_now?: boolean, size?: StartSize, };
/**
 * `already_running`: there was one with this `key`. If it is false, that one has ended: `agent.status` has its result.
 */
export type AgentStarted = { agent: AgentId, tab?: TabId, session?: SessionId, conversation?: ConversationId, already_running?: boolean, warnings?: Array<Line>, };
/**
 * `tail`: how many of the last entries of its conversation to add, for whoever wants to see what it did.
 */
export type AgentStatus = { agent: AgentRef, tail?: number, };
/**
 * `tail`: the oldest first. `result_file`: all of a `result` that is too long to stand here.
 */
export type AgentStatusReply = { agent: AgentRow, result?: Text, tail?: Array<SaidRow>, result_file?: HostPath, };
export type AgentStop = { agent: AgentRef, };
/**
 * `held_why`: what the texts in `held` wait for, and one that came now would. `held_revision`: of that list, for `agent.held`.
 * `needs`: which of its harness's offers (`HarnessOffer`) are for it, and one without `offer` that waits until it is idle because
 * somebody said so. An `agent` that isn't in `view.agents` yet is starting. `action_items`: those that are open, and the answers
 * that it doesn't have yet.
 */
export type AgentTab = { agent: AgentId, needs?: Array<AgentNeed>, held?: Array<HeldText>, held_why?: HeldWhy, held_revision?: Count, panels?: Array<AgentPanel>, action_items?: Array<ActionItem>, todos?: Array<Todo>, banner?: Banner, waiting_mail?: Array<MailRow>, };
export type AgentUnwatch = { which: OrAll<OneAgent>, };
export type AgentUpload = { ask: AskId, files: Array<FileArg>, by: Line, origin: Line, };
/**
 * Until one of `on` happens, which the caller is told as a notice (`WatchNews`): once, and then it isn't watched
 * any more. For the same agent again, what it is watched for is replaced. Only one whose status the caller may
 * ask for. `agent` can be a tab in which there is none, like a shell's: then it goes by its dot. Without `on`: all of it.
 */
export type AgentWatch = { agent: AgentRef, on?: [WatchedFor, ...Array<WatchedFor>], };
export type AllAgents = { harness: HarnessId, };
/**
 * The answer to a `call`.
 */
export type Answer = { call: Count, answer: Final, };
/**
 * The user's answer to an `ask_user` that nobody waits for any more, as its link went. Without `chosen` and `text` they didn't want
 * to answer. A text longer than one piece of news comes whole, in so many `parts`, and this is one of them, counted from 1. In each
 * stands what was `chosen`. `text_gone`: they had written something, and Deckhand doesn't keep it once the agent was shown it.
 */
export type AnswerNews = { ask: AskId, question: Text, chosen: Array<Line>, text?: Text, part?: number, parts?: number, text_gone?: boolean, };
export type AnsweredDetail = { mail: MailId, text: Text, };
export type AnsweredRequest = { answer: Replied, };
/**
 * The methods are the app's own: `tab.describe` lists them. `params`: an object, which reaches the app
 * exactly as it is written here.
 */
export type AppCall = { tab: TabId, method: string, params?: Json, timeout_ms?: Positive, };
/**
 * What the app answered, as it wrote it. Its error is a refusal: `app_error`, with the same in its detail.
 */
export type AppCallReply = { result: Json, };
export type AppChoice = { "kind": "listed" } & ListedApp | { "kind": "one_off" } & OneOffApp;
/**
 * What an app's program needs to draw in its tab: the port its pictures go to and the key for this tab
 * (`docs/ENGINE-BRIDGE.md`), the graphics device to make them on, and how often and how finely the screen shows them.
 */
export type AppDoor = { service: Line, key: Secret, device: Count, fps: number, scale: number, };
/**
 * What its program gets in its environment, the token of this start among it. `attempt`: the one of the `app.starts` that it
 * answers. The window starts nothing with that of another: it can come late, and that token is no longer good.
 */
export type AppEnv = { tab: TabId, attempt: Count, env: { [key in string]: Secret }, };
/**
 * The `data` of an app's error, as the app wrote it: its own code, a traceback.
 */
export type AppErrorDetail = { data: Json, };
export type AppEventRow = { seq: Count, event: Json, };
export type AppEvents = { tab: TabId, topic: SomeLine, after?: Count, limit?: Positive, };
export type AppEventsReply = { events: Array<AppEventRow>, next: Count, after?: Count, };
/**
 * Events as the app protocol has them: each an object that says which `event` it is.
 */
export type AppInput = { tab: TabId, events: [Json, ...Array<Json>], };
export type AppInspect = { tab: TabId, on: boolean, };
export type AppLine = string;
/**
 * The app is connected, or isn't any more. `app`: what it calls itself.
 */
export type AppLink = { tab: TabId, up: boolean, app?: Line, };
export type AppList = { session?: SessionId, };
export type AppListReply = { session: SessionId, apps: Array<AppRow>, };
/**
 * `pid`: of the program that the window has started, which alone may use the token of that start. `door`: when it is
 * ready, and when it moved to another screen. The app's hello is answered once both are known.
 */
export type AppNews = { tab: TabId, attempt: Count, state: AppState, message?: Line, pid?: number, door?: AppDoor, exit?: Exit, };
/**
 * One of the project's apps by `name`, or a program by `argv` that nobody saves.
 */
export type AppOpen = { app: AppChoice, session?: SessionId, title?: Line, };
export type AppRestart = { tab: TabId, };
/**
 * `folder`: of the list that declares it, where it runs.
 */
export type AppRow = { name: Line, argv: Array<string>, folder: FileArg, };
export type AppScreenshot = { tab: TabId, rect?: Rect, };
/**
 * `seq` and `tick`: the frame, as the app counts them.
 */
export type AppScreenshotReply = { picture: ScreenshotReply, seq: Count, tick: Count, };
/**
 * The window is about to start the program of an app tab, and waits for what that needs: `app.env`. What it then
 * knows of the program, it says in `tab.report`. `attempt`: which start of this tab's it is, by the window's own count.
 */
export type AppStarts = { tab: TabId, attempt: Count, };
export type AppState = "starting" | "running" | "stalled" | "not_responding" | "exited" | "failed_to_start";
/**
 * `folder`: where it was started, since the window starts it there again.
 */
export type AppTab = { state: AppState, argv: Array<string>, folder?: FileArg, message?: Line, inspected?: boolean, exit?: Exit, };
export type Appearance = "system" | "light" | "dark";
export type Applies = "never" | "live" | "on_reload" | "on_restart" | "next_start";
/**
 * A subagent of the caller: it works for its result, and ends with that. It ends with the caller, too, but not with only the
 * caller's program. At most 16 run at once, and of those that may write one in each checkout.
 */
export type AsChild = Record<symbol, never>;
/**
 * A session of its own in a project. Without one: a chat.
 */
export type AsSession = { project?: ProjectId, };
/**
 * A tab beside others in a session.
 */
export type AsTab = { session?: SessionId, reason?: Line, };
/**
 * What the user says to an agent's `ask_user`. `chosen`: the options by their places in the question, the first is 0. What they are
 * called can be cut for whoever reads it here. With nothing of both they let the question go, and the agent is told so (`declined`).
 */
export type AskAnswer = { ask: AskId, chosen?: Array<number>, text?: Text, };
export type AskId = `ask_${number}` | `ask_${number}@${string}`;
export type AskOption = { label: Line, about?: Line, };
export type AskRow = { ask: AskId, by: Caller, at: Wall, asked: Asked, until?: Wall, project?: ProjectId, session?: SessionId, tab?: TabId, };
/**
 * The user may always write an answer of their own, unless there are `options` and it is `only_options`.
 */
export type AskUser = { question: Text, options?: Array<AskOption>, several?: boolean, only_options?: boolean, timeout_ms?: Positive, };
export type AskUserReply = { ask: AskId, chosen: Array<Line>, text?: Text, };
export type Asked = { "kind": "confirm" } & AskedToConfirm | { "kind": "question" } & AskedByAgent | { "kind": "terminal" } & AskedInTerminal | { "kind": "plugin" } & AskedByPlugin;
export type AskedByAgent = { question: Text, options: Array<AskOption>, several: boolean, free_text: boolean, };
export type AskedByPlugin = { plugin: PluginId, question: Line, wants: PromptKind, placeholder?: Line, items?: Array<Line>, };
/**
 * It stands in the agent's own terminal, and is answered there.
 */
export type AskedInTerminal = { question: Line, };
/**
 * What its reader may answer: whoever has the token may say yes, and it is there only for them. `may_cancel`: they may
 * say no. Neither: it is the user's to answer, somewhere else.
 */
export type AskedToConfirm = { command: (CommandName | (string & {})), summary: Text, may_cancel: boolean, token?: AcceptToken, detail?: Text, };
export type AsksFirst = "never" | "sometimes" | "always";
export type AtSelector = { selector: SomeLine, };
/**
 * Opens Atlas's drawer, starts Atlas if need be, and waits until it takes text.
 */
export type AtlasDraft = { conversation: ConversationId, };
/**
 * `copied`: it couldn't go into the prompt, for `why`, so it is in the clipboard.
 */
export type AtlasDraftReply = { copied: boolean, why?: Line, };
export type AtlasOverview = Record<symbol, never>;
/**
 * `asks_again`: the user undid so many changes of agents that each new one is asked about. The folders only at this
 * machine.
 */
export type AtlasOverviewReply = { proposals: Count, drafts: Count, plugins_waiting: Count, jobs_unread: Count, memory_indexing: boolean, memory_texts: Count, memory_bytes: Count, asks_again: boolean, plugins_folder?: HostPath, main_folder?: HostPath, };
/**
 * Atlas's chat is a tab of its agent.
 */
export type AtlasPage = "inbox" | "memory" | "log";
export type AtlasPickModel = Record<symbol, never>;
/**
 * Without a model: the harness's own.
 */
export type AtlasSetModel = { model?: Line, thinking?: Line, };
export type AtlasSetName = { name: Line, };
export type AtlasShow = { open: boolean, };
export type AtlasStart = Record<symbol, never>;
/**
 * One of Atlas's own pages. Each has a tab in Atlas's session that stays.
 */
export type AtlasTab = { page: AtlasPage, };
/**
 * `unread`: turns of its chat that ended while nobody looked. `last_change`: the newest in the ledger, also one of a
 * note or a backup. When it moves, `ledger.list`, `memory.search` and `library.adoptions` have something new. `notes_problem`:
 * what is wrong with its notes, and `proposals_problem`: why the proposals can't be read.
 */
export type AtlasView = { name: Line, open: boolean, mark: Mark, unread: Count, proposals: Array<ProposalRow>, memory_indexing: boolean, agent?: AgentId, session?: SessionId, tab?: TabId, model?: Line, thinking?: Line, last_change?: ChangeId, notes_problem?: Line, proposals_problem?: Line, };
export type AttachmentId = `att_${number}` | `att_${number}@${string}`;
export type AttentionRow = { mark: Mark, unseen: boolean, title: Line, at: Wall, ask?: AskId, session?: SessionId, tab?: TabId, job?: JobId, service?: ServiceId, };
/**
 * `proposals`: everything that waits in Atlas's inbox: proposals, skills that are drafts or whose files aren't trusted
 * yet, changes to a harness's own files, and plugins to look through.
 */
export type AttentionView = { rows: Array<AttentionRow>, proposals: number, mail: number, };
export type AutoLayout = Record<symbol, never>;
/**
 * What is wrong with this agent alone, one at a time: what keeps it from working comes first.
 * `revision`: present when the user can dismiss this banner.
 */
export type Banner = { kind: BannerKind, text: Line, until?: Wall, revision?: Serial, };
export type BannerKind = "not_started" | "too_old" | "quota" | "signed_out" | "silent";
export type BlockRef = `tl_${string}.${number}-${number}#${number}`;
/**
 * What it wanted to do and wasn't allowed. `sha256`: of the command, by which its note can allow it. `folder`, here and
 * below: only at this machine.
 */
export type BlockedAction = { tool: Line, command: Text, sha256: Sha256, folder?: HostPath, };
/**
 * The last one, which can still be opened.
 */
export type BlockedPopup = { ask: AskId, url: string, };
/**
 * The most an agent gets, whatever is set. A capability or act that isn't there is denied. `shell`: it has one.
 */
export type Bounds = { level: Level, control: Control, reach: Reach, capabilities: { [key in Capability]?: Decision }, acts: { [key in Act]?: Decision }, confinement: Confinement, shell: boolean, };
export type BranchRow = { name: Line, current: boolean, upstream?: Line, ahead?: Count, behind?: Count, merged?: boolean, subject?: Line, committed?: Wall, };
/**
 * A note whose job no command can name, since it has no id, none that is one, or that of another note. So it doesn't
 * run either, until the note is mended. `name`: that of the job, or of the file. `why`: what is wrong with it.
 */
export type BrokenNote = { note: FileArg, name: Line, why: Line, };
/**
 * The answers to what a page asks: which question, as the view has it. An earlier one is `gone`.
 */
export type BrowserAnswerDialog = { tab: TabId, ask: AskId, accept: boolean, text?: Text, };
export type BrowserAnswerPermission = { tab: TabId, ask: AskId, allow: boolean, };
export type BrowserAnswerPopup = { tab: TabId, ask: AskId, open: boolean, };
export type BrowserAnswerUpload = { tab: TabId, ask: AskId, allow: boolean, };
export type BrowserBack = { tab: TabId, };
export type BrowserClick = { tab: TabId, at: Target, button?: MouseButton, double?: boolean, modifiers?: Array<Modifier>, };
export type BrowserConsole = { tab: TabId, after?: Count, limit?: Positive, };
export type BrowserDevtools = { tab: TabId, at?: Point, close?: boolean, };
export type BrowserDownload = { download: DownloadId, action: DownloadAction, };
export type BrowserEdit = { tab: TabId, action: EditAction, };
export type BrowserFind = { tab: TabId, text: Line, back?: boolean, };
export type BrowserFindClose = { tab: TabId, };
export type BrowserForward = { tab: TabId, };
/**
 * A paired browser. Its cookie was seen before the link was made; this is the other half.
 */
export type BrowserHello = { key: Secret, };
export type BrowserHover = { tab: TabId, at: Target, };
export type BrowserNavigate = { tab: TabId, url: WebAddress, };
export type BrowserNetwork = { tab: TabId, after?: Count, limit?: Positive, };
export type BrowserOpen = { url: WebAddress, session?: SessionId, };
export type BrowserOpenOutside = { tab: TabId, };
/**
 * Chords with a space between them: `Shift+Tab Enter`.
 */
export type BrowserPress = { tab: TabId, keys: SomeLine, selector?: SomeLine, };
export type BrowserRead = { tab: TabId, mode?: ReadMode, selector?: SomeLine, max_chars?: Positive, };
export type BrowserReadReply = { mode: ReadMode, url: string, title: string, text: string, chars: Count, truncated: boolean, frames: number, };
export type BrowserReload = { tab: TabId, };
export type BrowserRow = { device: DeviceId, name: Line, paired: Wall, seen?: Wall, connected?: boolean, this_one?: boolean, };
export type BrowserScreenshot = { tab: TabId, rect?: Rect, };
/**
 * By so much, or until `at` is in sight, or both: what is at `at` is what scrolls.
 */
export type BrowserScroll = { tab: TabId, at?: Target, dx?: number, dy?: number, };
export type BrowserSelect = { tab: TabId, selector: SomeLine, option: PageOption, };
export type BrowserStop = { tab: TabId, };
/**
 * Ends everything agents do in the tab.
 */
export type BrowserStopAgent = { tab: TabId, };
/**
 * The window says it of a page in `tab.report`, and the core everybody else. `doing`: what the agent does there,
 * while it does it. `recording`: which of its logs are kept now.
 */
export type BrowserTab = { url: string, loading: boolean, page: PageState, private_page: boolean, per_cent_zoom: number, error?: Line, can_go_back?: boolean, can_go_forward?: boolean, downloads?: Array<DownloadRow>, agent?: AgentId, doing?: Line, taken_over?: boolean, asks?: PageAsks, popup?: BlockedPopup, popups_blocked?: number, find?: PageFind, devtools?: boolean, recording?: Array<PageLog>, };
/**
 * `recording`: which of its logs are kept now.
 */
export type BrowserTabRow = { tab: TabId, session: SessionId, title: string, url: string, loading: boolean, page: PageState, on_screen: boolean, comments: number, recording: Array<PageLog>, };
/**
 * Without `which`: those of the caller's own session.
 */
export type BrowserTabs = { which?: OrAll<OneSession>, };
export type BrowserTabsReply = { tabs: Array<BrowserTabRow>, };
/**
 * `on`: the user has the tab, and agents wait. Off: they may go on.
 */
export type BrowserTakeOver = { tab: TabId, on: boolean, };
/**
 * An empty text only empties the field (`clear`). Whoever does it never says the text again, in no refusal of it and in no
 * detail: what came of a request can be asked for by another program than the one that typed it, and that one can't know
 * what to leave out.
 */
export type BrowserType = { tab: TabId, text: Text, selector?: SomeLine, clear?: boolean, submit?: boolean, };
export type BrowserUpload = { tab: TabId, selector: SomeLine, paths: [FileArg, ...Array<FileArg>], };
export type BrowserWait = { tab: TabId, until: PageEvent, timeout_ms?: Positive, };
export type BrowserWaitReply = { waited_ms: Count, };
export type BrowserZoom = { tab: TabId, step: ZoomStep, };
export type BundleFile = { path: string, code: Streamed, };
/**
 * Something only this client can do. It answers once, with `answer`, however late.
 */
export type Call = { call: Count, what: CallWhat, };
export type CallWhat = { "do": "tab" } & TabCall | { "do": "copy_text" } & CopyText | { "do": "copy_secret" } & CopySecret | { "do": "copy_selection" } & CopySelection | { "do": "open_outside" } & OpenOutside | { "do": "reveal" } & RevealPath | { "do": "go_to" } & GoTo | { "do": "notify" } & Notify | { "do": "look_again" } & LookAgain | { "do": "show_setup" } & ShowSetup | { "do": "show_job_form" } & ShowJobForm | { "do": "close_window" } & CloseWindow | { "do": "prompt" } & GivePrompt | { "do": "set_title" } & SetTitle | { "do": "reload" } & ReloadSettings | { "do": "interrupt" } & InterruptTurn | { "do": "panel" } & UsePanel;
/**
 * Who asks. There is no "nobody yet" and no default: a link has no caller until its hello was accepted,
 * and until then nothing can be asked.
 */
export type Caller = { "kind": "user_here", } | { "kind": "user_in_browser", device: DeviceId, } | { "kind": "user_elsewhere", machine: MachineId, } | { "kind": "agent", agent: AgentId, role: AgentRole, } | { "kind": "sandboxed", sandbox: SandboxId, session: SessionId, } | { "kind": "script", } | { "kind": "plugin", plugin: PluginId, } | { "kind": "app", tab: TabId, } | { "kind": "tab_host", tab: TabId, } | { "kind": "core", };
/**
 * A group of things an agent can be allowed.
 */
export type Capability = "app_tabs" | "workspace" | "browser" | "agents" | "files" | "git" | "memory" | "library" | "jobs" | "services";
/**
 * A value of `memory.sql`.
 */
export type Cell = number | string | null;
export type ChangeId = `chg_${number}` | `chg_${number}@${string}`;
export type ChangeReply = { change?: ChangeId, proposal?: ProposalId, };
export type ChangeRow = { file: ChangedFile, scope: ChangeScope, staged: Staged, binary: boolean, credential: boolean, added?: Count, removed?: Count, from?: string, };
export type ChangeScope = "uncommitted" | "committed";
/**
 * Those that need what is offered (`AgentTab`).
 */
export type ChangedAgents = { harness: HarnessId, offer: OfferKind, };
/**
 * A change goes by its path and what it is: one deleted in the index and there again is two.
 */
export type ChangedFile = { path: string, state: GitState, };
/**
 * `count`: how many. `names`: the first of them, as a person writes them: `~/.pi/agent/settings.json`.
 */
export type ChangedFiles = { count: number, names?: OnlyHere<Array<Line>>, };
/**
 * Without `now` it is gone: the file, or the line in it that a change had written. `change`: undoing that puts back what was expected.
 */
export type ChangedOutside = { path: Line, kind: LedgerKind, expected: Sha256, now?: Sha256, change?: ChangeId, };
export type ChangesCommit = { tab: TabId, message: Text, };
export type ChangesDiffFile = { tab: TabId, with: CompareWith, };
/**
 * `trash`: agreed for a file git doesn't have.
 */
export type ChangesDiscard = { tab: TabId, file: ChangedFile, trash?: boolean, };
export type ChangesList = { tab?: TabId, path?: FileArg, };
export type ChangesListReply = { root: FileArg, loading: boolean, files: Array<ChangeRow>, truncated: boolean, branch?: Line, default_branch?: Line, ahead?: Count, problem?: Line, };
export type ChangesOpen = { session?: SessionId, path?: FileArg, };
export type ChangesSelect = { tab: TabId, change: SelectedChange, };
/**
 * `hunk`: only that part, by its `@@` line, so a file that changed meanwhile is refused.
 */
export type ChangesStage = { tab: TabId, file: ChangedFile, hunk?: Line, };
export type ChangesTab = { root: FileArg, };
export type ChangesUnstage = { tab: TabId, file: ChangedFile, hunk?: Line, };
export type ChatItem = { at: Wall, said: ChatSaid, };
export type ChatPlan = { todos: Array<Todo>, };
export type ChatSaid = { "kind": "user" } & ChatText | { "kind": "agent" } & ChatText | { "kind": "thinking" } & ChatText | { "kind": "tool" } & ChatTool | { "kind": "plan" } & ChatPlan | { "kind": "note" } & ChatText;
export type ChatText = { text: string, unfinished?: boolean, };
export type ChatTool = { name: Line, title: Line, running: boolean, failed?: boolean, input?: string, output?: string, };
export type CheckResult = { command: Line, state: CheckState, output: Text, truncated: boolean, };
/**
 * `head`: the commit it ran on.
 */
export type CheckRun = { state: CheckState, at: Wall, results: Array<CheckResult>, head?: Line, summary?: Line, };
export type CheckState = "not_run" | "running" | "passed" | "failed";
/**
 * What a project chose and doesn't have.
 */
export type ChoiceDetail = { project: ProjectId, harness: HarnessId, account?: Line, };
export type Client = { "kind": "window" } & WindowHello | { "kind": "browser" } & BrowserHello | { "kind": "machine" } & MachineHello | { "kind": "program" } & ProgramHello | { "kind": "integration" } & IntegrationHello | { "kind": "plugin" } & PluginHello;
export type ClientId = string;
/**
 * What a client sends once its hello was accepted.
 */
export type ClientMessage = { "type": "command" } & Request | { "type": "agent_command" } & AgentRequest | { "type": "visitor" } & Visitor | { "type": "plugin_command" } & PluginRequest | { "type": "view.subscribe" } & ViewSubscribe | { "type": "view.unsubscribe" } & ViewUnsubscribe | { "type": "events.subscribe" } & EventsSubscribe | { "type": "events.unsubscribe" } & EventsUnsubscribe | { "type": "panes" } & Panes | { "type": "facts" } & Facts | { "type": "terminal.attach" } & TerminalAttach | { "type": "terminal.detach" } & TerminalDetach | { "type": "received" } & Received | { "type": "news.seen" } & NewsSeen | { "type": "tab.report" } & TabReportMessage | { "type": "app.starts" } & AppStarts | { "type": "app.line" } & ToApp | { "type": "answer" } & Answer | { "type": "ping" } & Ping;
/**
 * Which run of the client this link is of. `received`: the serial up to which it has every answer, 0 at first.
 */
export type ClientRun = { id: ClientId, received: Count, };
export type ClientView = { caller: Caller, };
/**
 * `harness`: only for its agents, and then this goes before the rule for all of them. (v1 had two for agents. Its
 * `claude` was the one for every harness but pi, so it is the one for all here, and its `pi` the one for `pi`.)
 */
export type CloseConfirm = { kind: TabKind, rule: CloseRule, harness?: HarnessId, };
/**
 * When closing a running tab asks.
 */
export type CloseRule = "auto" | "always" | "never";
/**
 * The core ends on purpose. The window ends, too, and doesn't try again.
 */
export type CloseWindow = { why: Line, };
/**
 * A command with its arguments.
 */
export type Command = { "type": "state.get" } & StateGet | { "type": "help" } & Help | { "type": "project.add" } & ProjectAdd | { "type": "project.select" } & ProjectSelect | { "type": "project.rename" } & ProjectRename | { "type": "project.forget_missing" } & ProjectForgetMissing | { "type": "project.rescan" } & ProjectRescan | { "type": "workspace.open" } & WorkspaceOpen | { "type": "workspace.forget" } & WorkspaceForget | { "type": "folder.set" } & FolderSet | { "type": "worktree.list" } & WorktreeList | { "type": "worktree.remove" } & WorktreeRemove | { "type": "worktree.session" } & WorktreeSession | { "type": "session.open" } & SessionOpen | { "type": "session.focus" } & SessionFocus | { "type": "session.show_none" } & SessionShowNone | { "type": "session.next_needing_you" } & SessionNextNeedingYou | { "type": "session.close" } & SessionClose | { "type": "session.hide" } & SessionHide | { "type": "session.pin" } & SessionPin | { "type": "session.mark_unread" } & SessionMarkUnread | { "type": "session.mark_all_read" } & SessionMarkAllRead | { "type": "conversation.search" } & ConversationSearch | { "type": "conversation.info" } & ConversationInfo | { "type": "conversation.rename" } & ConversationRename | { "type": "conversation.resume_copy" } & ConversationResumeCopy | { "type": "conversation.receive_copy" } & ConversationReceiveCopy | { "type": "shell.open" } & ShellOpen | { "type": "tab.close" } & TabClose | { "type": "tab.focus" } & TabFocus | { "type": "tab.keep" } & TabKeep | { "type": "tab.move" } & TabMove | { "type": "pane.split" } & PaneSplit | { "type": "pane.close" } & PaneClose | { "type": "pane.focus" } & PaneFocus | { "type": "pane.resize" } & PaneResize | { "type": "pane.equalize" } & PaneEqualize | { "type": "pane.zoom" } & PaneZoom | { "type": "terminal.copy_selection" } & TerminalCopySelection | { "type": "terminal.open_link" } & TerminalOpenLink | { "type": "terminal.send_text" } & TerminalSendText | { "type": "view.focus" } & ViewFocus | { "type": "view.layout" } & ViewLayout | { "type": "view.panel" } & ViewPanel | { "type": "view.panel_collapse" } & ViewPanelCollapse | { "type": "view.sidebar" } & ViewSidebar | { "type": "view.fold" } & ViewFold | { "type": "view.expand_row" } & ViewExpandRow | { "type": "view.sort" } & ViewSort | { "type": "view.filter" } & ViewFilter | { "type": "view.left_tab" } & ViewLeftTab | { "type": "view.page_detail" } & ViewPageDetail | { "type": "view.job_form" } & ViewJobForm | { "type": "atlas.show" } & AtlasShow | { "type": "atlas.start" } & AtlasStart | { "type": "atlas.pick_model" } & AtlasPickModel | { "type": "atlas.set_model" } & AtlasSetModel | { "type": "atlas.set_name" } & AtlasSetName | { "type": "atlas.overview" } & AtlasOverview | { "type": "atlas.draft" } & AtlasDraft | { "type": "notice.list" } & NoticeList | { "type": "notice.mark_read" } & NoticeMarkRead | { "type": "notice.clear" } & NoticeClear | { "type": "notice.post" } & NoticePost | { "type": "confirm.accept" } & ConfirmAccept | { "type": "confirm.cancel" } & ConfirmCancel | { "type": "ask.answer" } & AskAnswer | { "type": "request.cancel" } & RequestCancel | { "type": "request.outcome" } & RequestOutcome | { "type": "setting.set" } & SettingSet | { "type": "ui.look.set" } & UiLookSet | { "type": "policy.set" } & PolicySet | { "type": "standing_approval.add" } & StandingApprovalAdd | { "type": "standing_approval.revoke" } & StandingApprovalRevoke | { "type": "setup.open" } & SetupOpen | { "type": "setup.refresh_shell_env" } & SetupRefreshShellEnv | { "type": "quit" } & Quit | { "type": "token.copy_control" } & TokenCopyControl | { "type": "update.check" } & UpdateCheck | { "type": "update.skip" } & UpdateSkip | { "type": "update.later" } & UpdateLater | { "type": "update.download" } & UpdateDownload | { "type": "update.install" } & UpdateInstall | { "type": "update.set_check" } & UpdateSetCheck | { "type": "holder.replace" } & HolderReplace | { "type": "holder.recover" } & HolderRecover | { "type": "holder.restart" } & HolderRestart | { "type": "usage.refresh" } & UsageRefresh | { "type": "usage.set_sources" } & UsageSetSources | { "type": "web.set_access" } & WebSetAccess | { "type": "web.set_listen" } & WebSetListen | { "type": "web.pair" } & WebPair | { "type": "web.devices" } & WebDevices | { "type": "web.revoke" } & WebRevoke | { "type": "machine.set_enabled" } & MachineSetEnabled | { "type": "machine.set_reachable" } & MachineSetReachable | { "type": "machine.pair" } & MachinePair | { "type": "machine.update" } & MachineUpdate | { "type": "machine.repair" } & MachineRepair | { "type": "machine.remove" } & MachineRemove | { "type": "machine.rename" } & MachineRename | { "type": "machine.connect" } & MachineConnect | { "type": "machine.open_page" } & MachineOpenPage | { "type": "agent.start" } & AgentStart | { "type": "agent.resume" } & AgentResume | { "type": "agent.stop" } & AgentStop | { "type": "agent.interrupt" } & AgentInterrupt | { "type": "agent.restart" } & AgentRestart | { "type": "agent.reload" } & AgentReload | { "type": "agent.reload_later" } & AgentReloadLater | { "type": "agent.dismiss_banner" } & AgentDismissBanner | { "type": "agent.send" } & AgentSend | { "type": "agent.reply" } & AgentReply | { "type": "agent.status" } & AgentStatus | { "type": "agent.list" } & AgentList | { "type": "agent.watch" } & AgentWatch | { "type": "agent.unwatch" } & AgentUnwatch | { "type": "agent.inbox" } & AgentInbox | { "type": "agent.mail_approve" } & AgentMailApprove | { "type": "agent.mail_cancel" } & AgentMailCancel | { "type": "agent.mail_drop" } & AgentMailDrop | { "type": "agent.mute" } & AgentMute | { "type": "agent.held" } & AgentHeld | { "type": "wait" } & Wait | { "type": "ask_user" } & AskUser | { "type": "agent.account.add" } & AgentAccountAdd | { "type": "agent.account.remove" } & AgentAccountRemove | { "type": "agent.account.rename" } & AgentAccountRename | { "type": "agent.account.set_default" } & AgentAccountSetDefault | { "type": "agent.install" } & AgentInstall | { "type": "agent.configure" } & AgentConfigure | { "type": "agent.configure_reset" } & AgentConfigureReset | { "type": "agent.extension" } & AgentExtension | { "type": "agent.capabilities" } & AgentCapabilities | { "type": "agent.rule.list" } & AgentRuleList | { "type": "agent.rule.set" } & AgentRuleSet | { "type": "agent.rule.approve" } & AgentRuleApprove | { "type": "agent.rule.reject" } & AgentRuleReject | { "type": "agent.rule.remove" } & AgentRuleRemove | { "type": "agent.report" } & AgentReport | { "type": "panel.set" } & PanelSet | { "type": "panel.remove" } & PanelRemove | { "type": "panel.action" } & PanelAction | { "type": "action_item.set" } & ActionItemSet | { "type": "action_item.withdraw" } & ActionItemWithdraw | { "type": "action_item.list" } & ActionItemList | { "type": "action_item.answer" } & ActionItemAnswer | { "type": "comment.add" } & CommentAdd | { "type": "comment.edit" } & CommentEdit | { "type": "comment.delete" } & CommentDelete | { "type": "comment.resolve" } & CommentResolve | { "type": "comment.clear" } & CommentClear | { "type": "comment.send" } & CommentSend | { "type": "comment.keep" } & CommentKeep | { "type": "comment.list" } & CommentList | { "type": "comment.take" } & CommentTake | { "type": "file.list" } & FileList | { "type": "file.find" } & FileFind | { "type": "file.search" } & FileSearch | { "type": "file.create" } & FileCreate | { "type": "file.create_folder" } & FileCreateFolder | { "type": "file.move" } & FileMove | { "type": "file.copy" } & FileCopy | { "type": "file.trash" } & FileTrash | { "type": "file.restore" } & FileRestore | { "type": "file.reveal_outside" } & FileRevealOutside | { "type": "file.copy_path" } & FileCopyPath | { "type": "file.open" } & FileOpen | { "type": "file.show" } & FileShow | { "type": "file_tree.expand" } & FileTreeExpand | { "type": "file_tree.collapse_all" } & FileTreeCollapseAll | { "type": "file_tree.reveal" } & FileTreeReveal | { "type": "file_tree.set_root" } & FileTreeSetRoot | { "type": "file_tree.filter" } & FileTreeFilter | { "type": "file_tree.hide_ignored" } & FileTreeHideIgnored | { "type": "file_tree.page" } & FileTreePage | { "type": "doc.open" } & DocOpen | { "type": "doc.edit" } & DocEdit | { "type": "doc.save" } & DocSave | { "type": "doc.reload" } & DocReload | { "type": "doc.keep" } & DocKeep | { "type": "doc.compare" } & DocCompare | { "type": "doc.undo" } & DocUndo | { "type": "doc.redo" } & DocRedo | { "type": "doc.close" } & DocClose | { "type": "doc.recover" } & DocRecover | { "type": "doc.image" } & DocImage | { "type": "doc.state" } & DocState | { "type": "doc.goto" } & DocGoto | { "type": "doc.wrap" } & DocWrap | { "type": "doc.open_markdown" } & DocOpenMarkdown | { "type": "doc.view_source" } & DocViewSource | { "type": "doc.scroll" } & DocScroll | { "type": "doc.follow_link" } & DocFollowLink | { "type": "changes.open" } & ChangesOpen | { "type": "changes.list" } & ChangesList | { "type": "changes.select" } & ChangesSelect | { "type": "changes.stage" } & ChangesStage | { "type": "changes.unstage" } & ChangesUnstage | { "type": "changes.discard" } & ChangesDiscard | { "type": "changes.commit" } & ChangesCommit | { "type": "changes.diff_file" } & ChangesDiffFile | { "type": "dock.create" } & DockCreate | { "type": "dock.list" } & DockList | { "type": "dock.add_resource" } & DockAddResource | { "type": "dock.remove_resource" } & DockRemoveResource | { "type": "dock.recipe_save" } & DockRecipeSave | { "type": "dock.recipe_delete" } & DockRecipeDelete | { "type": "browser.open" } & BrowserOpen | { "type": "browser.navigate" } & BrowserNavigate | { "type": "browser.back" } & BrowserBack | { "type": "browser.forward" } & BrowserForward | { "type": "browser.reload" } & BrowserReload | { "type": "browser.stop" } & BrowserStop | { "type": "browser.tabs" } & BrowserTabs | { "type": "browser.read" } & BrowserRead | { "type": "browser.screenshot" } & BrowserScreenshot | { "type": "browser.wait" } & BrowserWait | { "type": "browser.console" } & BrowserConsole | { "type": "browser.network" } & BrowserNetwork | { "type": "browser.click" } & BrowserClick | { "type": "browser.hover" } & BrowserHover | { "type": "browser.type" } & BrowserType | { "type": "browser.press" } & BrowserPress | { "type": "browser.scroll" } & BrowserScroll | { "type": "browser.select" } & BrowserSelect | { "type": "browser.upload" } & BrowserUpload | { "type": "browser.zoom" } & BrowserZoom | { "type": "browser.find" } & BrowserFind | { "type": "browser.find_close" } & BrowserFindClose | { "type": "browser.edit" } & BrowserEdit | { "type": "browser.devtools" } & BrowserDevtools | { "type": "browser.open_outside" } & BrowserOpenOutside | { "type": "browser.download" } & BrowserDownload | { "type": "browser.answer_dialog" } & BrowserAnswerDialog | { "type": "browser.answer_permission" } & BrowserAnswerPermission | { "type": "browser.answer_popup" } & BrowserAnswerPopup | { "type": "browser.answer_upload" } & BrowserAnswerUpload | { "type": "browser.stop_agent" } & BrowserStopAgent | { "type": "browser.take_over" } & BrowserTakeOver | { "type": "app.open" } & AppOpen | { "type": "app.list" } & AppList | { "type": "app.restart" } & AppRestart | { "type": "app.input" } & AppInput | { "type": "app.events" } & AppEvents | { "type": "app.call" } & AppCall | { "type": "app.screenshot" } & AppScreenshot | { "type": "app.inspect" } & AppInspect | { "type": "memory.search" } & MemorySearch | { "type": "memory.open" } & MemoryOpen | { "type": "memory.note" } & MemoryNote | { "type": "memory.forget" } & MemoryForget | { "type": "memory.log" } & MemoryLog | { "type": "memory.timeline" } & MemoryTimeline | { "type": "memory.nap" } & MemoryNap | { "type": "memory.forget_block" } & MemoryForgetBlock | { "type": "memory.pin" } & MemoryPin | { "type": "memory.lock" } & MemoryLock | { "type": "memory.move" } & MemoryMove | { "type": "memory.undo" } & MemoryUndo | { "type": "memory.sql" } & MemorySql | { "type": "memory.export" } & MemoryExport | { "type": "memory.rebuild" } & MemoryRebuild | { "type": "memory.set_enabled" } & MemorySetEnabled | { "type": "memory.set_retention" } & MemorySetRetention | { "type": "memory.link_projects" } & MemoryLinkProjects | { "type": "skill.list" } & SkillList | { "type": "skill.write" } & SkillWrite | { "type": "skill.lint" } & SkillLint | { "type": "skill.graduate" } & SkillGraduate | { "type": "skill.scope" } & SkillScope | { "type": "skill.trust" } & SkillTrust | { "type": "skill.verify" } & SkillVerify | { "type": "skill.remove" } & SkillRemove | { "type": "skill.purge" } & SkillPurge | { "type": "skill.record_use" } & SkillRecordUse | { "type": "skill.adopt" } & SkillAdopt | { "type": "agent.profile.list" } & AgentProfileList | { "type": "agent.profile.set" } & AgentProfileSet | { "type": "agent.profile.create" } & AgentProfileCreate | { "type": "agent.profile.clone" } & AgentProfileClone | { "type": "agent.profile.remove" } & AgentProfileRemove | { "type": "agent.profile.archive" } & AgentProfileArchive | { "type": "agent.profile.purge" } & AgentProfilePurge | { "type": "agent.profile.adopt" } & AgentProfileAdopt | { "type": "library.instructions" } & LibraryInstructions | { "type": "library.instructions_set" } & LibraryInstructionsSet | { "type": "library.instructions_adopt" } & LibraryInstructionsAdopt | { "type": "library.instruction_plan" } & LibraryInstructionPlan | { "type": "library.instruction_apply" } & LibraryInstructionApply | { "type": "library.tools" } & LibraryTools | { "type": "library.tool_activate" } & LibraryToolActivate | { "type": "library.tool_policy" } & LibraryToolPolicy | { "type": "library.prompt_create" } & LibraryPromptCreate | { "type": "library.template_save" } & LibraryTemplateSave | { "type": "library.template_apply" } & LibraryTemplateApply | { "type": "library.template_sync" } & LibraryTemplateSync | { "type": "library.template_unlink" } & LibraryTemplateUnlink | { "type": "library.adoptions" } & LibraryAdoptions | { "type": "library.adoption_restore" } & LibraryAdoptionRestore | { "type": "library.adoption_purge" } & LibraryAdoptionPurge | { "type": "ledger.list" } & LedgerList | { "type": "ledger.check" } & LedgerCheck | { "type": "ledger.record" } & LedgerRecord | { "type": "ledger.undo" } & LedgerUndo | { "type": "proposal.list" } & ProposalList | { "type": "proposal.approve" } & ProposalApprove | { "type": "proposal.dismiss" } & ProposalDismiss | { "type": "proposal.rejected" } & ProposalRejected | { "type": "proposal.restore" } & ProposalRestore | { "type": "grant.create" } & GrantCreate | { "type": "grant.list" } & GrantList | { "type": "grant.pause" } & GrantPause | { "type": "grant.resume" } & GrantResume | { "type": "grant.revoke" } & GrantRevoke | { "type": "grant.narrow" } & GrantNarrow | { "type": "grant.undo_group" } & GrantUndoGroup | { "type": "job.list" } & JobList | { "type": "job.runs" } & JobRuns | { "type": "job.report" } & JobReport | { "type": "job.follow_up" } & JobFollowUp | { "type": "job.run" } & JobRun | { "type": "job.stop" } & JobStop | { "type": "job.pause" } & JobPause | { "type": "job.resume" } & JobResume | { "type": "job.save" } & JobSave | { "type": "job.create" } & JobCreate | { "type": "job.mark_read" } & JobMarkRead | { "type": "job.set_enabled" } & JobSetEnabled | { "type": "job.trash" } & JobTrash | { "type": "job.set_owner" } & JobSetOwner | { "type": "job.open" } & JobOpen | { "type": "job.set_pi_path" } & JobSetPiPath | { "type": "job.set_limits" } & JobSetLimits | { "type": "service.list" } & ServiceList | { "type": "service.logs" } & ServiceLogs | { "type": "service.start" } & ServiceStart | { "type": "service.stop" } & ServiceStop | { "type": "service.restart" } & ServiceRestart | { "type": "service.save" } & ServiceSave | { "type": "service.delete" } & ServiceDelete | { "type": "plugin.list" } & PluginList | { "type": "plugin.check" } & PluginCheck | { "type": "plugin.reload" } & PluginReload | { "type": "plugin.propose" } & PluginPropose | { "type": "plugin.approve" } & PluginApprove | { "type": "plugin.approve_remote_panel" } & PluginApproveRemotePanel | { "type": "plugin.revoke_remote_panel" } & PluginRevokeRemotePanel | { "type": "plugin.disable" } & PluginDisable | { "type": "plugin.revert" } & PluginRevert | { "type": "plugin.open" } & PluginOpen | { "type": "plugin.set_enabled" } & PluginSetEnabled | { "type": "plugin.pause_all" } & PluginPauseAll | { "type": "plugin.allow_hide_rows" } & PluginAllowHideRows | { "type": "plugin.action" } & PluginCall | { "type": "plugin.register_action" } & PluginRegisterAction | { "type": "plugin.report" } & PluginReport | { "type": "plugin.prompt" } & PluginPrompt | { "type": "plugin.prompt_reply" } & PluginPromptReply | { "type": "plugin.exec" } & PluginExec | { "type": "plugin.exec_status" } & PluginExecStatus | { "type": "plugin.exec_cancel" } & PluginExecCancel | { "type": "plugin.bar_set" } & PluginBarSet | { "type": "plugin.bar_remove" } & PluginBarRemove | { "type": "plugin.style_set" } & PluginStyleSet | { "type": "plugin.style_clear" } & PluginStyleClear | { "type": "plugin.store" } & PluginStore;
/**
 * `arguments` without texts and secrets, and only for a listener on this machine: nobody else could tell
 * whose ids they are. A private reply isn't in it either.
 */
export type CommandEvent = { command: (CommandName | (string & {})), by: Caller, ok: boolean, arguments?: Typed, code?: ErrorCode, };
/**
 * The name of every command.
 */
export type CommandName = "state.get" | "help" | "project.add" | "project.select" | "project.rename" | "project.forget_missing" | "project.rescan" | "workspace.open" | "workspace.forget" | "folder.set" | "worktree.list" | "worktree.remove" | "worktree.session" | "session.open" | "session.focus" | "session.show_none" | "session.next_needing_you" | "session.close" | "session.hide" | "session.pin" | "session.mark_unread" | "session.mark_all_read" | "conversation.search" | "conversation.info" | "conversation.rename" | "conversation.resume_copy" | "conversation.receive_copy" | "shell.open" | "tab.close" | "tab.focus" | "tab.keep" | "tab.move" | "pane.split" | "pane.close" | "pane.focus" | "pane.resize" | "pane.equalize" | "pane.zoom" | "terminal.copy_selection" | "terminal.open_link" | "terminal.send_text" | "view.focus" | "view.layout" | "view.panel" | "view.panel_collapse" | "view.sidebar" | "view.fold" | "view.expand_row" | "view.sort" | "view.filter" | "view.left_tab" | "view.page_detail" | "view.job_form" | "atlas.show" | "atlas.start" | "atlas.pick_model" | "atlas.set_model" | "atlas.set_name" | "atlas.overview" | "atlas.draft" | "notice.list" | "notice.mark_read" | "notice.clear" | "notice.post" | "confirm.accept" | "confirm.cancel" | "ask.answer" | "request.cancel" | "request.outcome" | "setting.set" | "ui.look.set" | "policy.set" | "standing_approval.add" | "standing_approval.revoke" | "setup.open" | "setup.refresh_shell_env" | "quit" | "token.copy_control" | "update.check" | "update.skip" | "update.later" | "update.download" | "update.install" | "update.set_check" | "holder.replace" | "holder.recover" | "holder.restart" | "usage.refresh" | "usage.set_sources" | "web.set_access" | "web.set_listen" | "web.pair" | "web.devices" | "web.revoke" | "machine.set_enabled" | "machine.set_reachable" | "machine.pair" | "machine.update" | "machine.repair" | "machine.remove" | "machine.rename" | "machine.connect" | "machine.open_page" | "agent.start" | "agent.resume" | "agent.stop" | "agent.interrupt" | "agent.restart" | "agent.reload" | "agent.reload_later" | "agent.dismiss_banner" | "agent.send" | "agent.reply" | "agent.status" | "agent.list" | "agent.watch" | "agent.unwatch" | "agent.inbox" | "agent.mail_approve" | "agent.mail_cancel" | "agent.mail_drop" | "agent.mute" | "agent.held" | "wait" | "ask_user" | "agent.account.add" | "agent.account.remove" | "agent.account.rename" | "agent.account.set_default" | "agent.install" | "agent.configure" | "agent.configure_reset" | "agent.extension" | "agent.capabilities" | "agent.rule.list" | "agent.rule.set" | "agent.rule.approve" | "agent.rule.reject" | "agent.rule.remove" | "agent.report" | "panel.set" | "panel.remove" | "panel.action" | "action_item.set" | "action_item.withdraw" | "action_item.list" | "action_item.answer" | "comment.add" | "comment.edit" | "comment.delete" | "comment.resolve" | "comment.clear" | "comment.send" | "comment.keep" | "comment.list" | "comment.take" | "file.list" | "file.find" | "file.search" | "file.create" | "file.create_folder" | "file.move" | "file.copy" | "file.trash" | "file.restore" | "file.reveal_outside" | "file.copy_path" | "file.open" | "file.show" | "file_tree.expand" | "file_tree.collapse_all" | "file_tree.reveal" | "file_tree.set_root" | "file_tree.filter" | "file_tree.hide_ignored" | "file_tree.page" | "doc.open" | "doc.edit" | "doc.save" | "doc.reload" | "doc.keep" | "doc.compare" | "doc.undo" | "doc.redo" | "doc.close" | "doc.recover" | "doc.image" | "doc.state" | "doc.goto" | "doc.wrap" | "doc.open_markdown" | "doc.view_source" | "doc.scroll" | "doc.follow_link" | "changes.open" | "changes.list" | "changes.select" | "changes.stage" | "changes.unstage" | "changes.discard" | "changes.commit" | "changes.diff_file" | "dock.create" | "dock.list" | "dock.add_resource" | "dock.remove_resource" | "dock.recipe_save" | "dock.recipe_delete" | "browser.open" | "browser.navigate" | "browser.back" | "browser.forward" | "browser.reload" | "browser.stop" | "browser.tabs" | "browser.read" | "browser.screenshot" | "browser.wait" | "browser.console" | "browser.network" | "browser.click" | "browser.hover" | "browser.type" | "browser.press" | "browser.scroll" | "browser.select" | "browser.upload" | "browser.zoom" | "browser.find" | "browser.find_close" | "browser.edit" | "browser.devtools" | "browser.open_outside" | "browser.download" | "browser.answer_dialog" | "browser.answer_permission" | "browser.answer_popup" | "browser.answer_upload" | "browser.stop_agent" | "browser.take_over" | "app.open" | "app.list" | "app.restart" | "app.input" | "app.events" | "app.call" | "app.screenshot" | "app.inspect" | "memory.search" | "memory.open" | "memory.note" | "memory.forget" | "memory.log" | "memory.timeline" | "memory.nap" | "memory.forget_block" | "memory.pin" | "memory.lock" | "memory.move" | "memory.undo" | "memory.sql" | "memory.export" | "memory.rebuild" | "memory.set_enabled" | "memory.set_retention" | "memory.link_projects" | "skill.list" | "skill.write" | "skill.lint" | "skill.graduate" | "skill.scope" | "skill.trust" | "skill.verify" | "skill.remove" | "skill.purge" | "skill.record_use" | "skill.adopt" | "agent.profile.list" | "agent.profile.set" | "agent.profile.create" | "agent.profile.clone" | "agent.profile.remove" | "agent.profile.archive" | "agent.profile.purge" | "agent.profile.adopt" | "library.instructions" | "library.instructions_set" | "library.instructions_adopt" | "library.instruction_plan" | "library.instruction_apply" | "library.tools" | "library.tool_activate" | "library.tool_policy" | "library.prompt_create" | "library.template_save" | "library.template_apply" | "library.template_sync" | "library.template_unlink" | "library.adoptions" | "library.adoption_restore" | "library.adoption_purge" | "ledger.list" | "ledger.check" | "ledger.record" | "ledger.undo" | "proposal.list" | "proposal.approve" | "proposal.dismiss" | "proposal.rejected" | "proposal.restore" | "grant.create" | "grant.list" | "grant.pause" | "grant.resume" | "grant.revoke" | "grant.narrow" | "grant.undo_group" | "job.list" | "job.runs" | "job.report" | "job.follow_up" | "job.run" | "job.stop" | "job.pause" | "job.resume" | "job.save" | "job.create" | "job.mark_read" | "job.set_enabled" | "job.trash" | "job.set_owner" | "job.open" | "job.set_pi_path" | "job.set_limits" | "service.list" | "service.logs" | "service.start" | "service.stop" | "service.restart" | "service.save" | "service.delete" | "plugin.list" | "plugin.check" | "plugin.reload" | "plugin.propose" | "plugin.approve" | "plugin.approve_remote_panel" | "plugin.revoke_remote_panel" | "plugin.disable" | "plugin.revert" | "plugin.open" | "plugin.set_enabled" | "plugin.pause_all" | "plugin.allow_hide_rows" | "plugin.action" | "plugin.register_action" | "plugin.report" | "plugin.prompt" | "plugin.prompt_reply" | "plugin.exec" | "plugin.exec_status" | "plugin.exec_cancel" | "plugin.bar_set" | "plugin.bar_remove" | "plugin.style_set" | "plugin.style_clear" | "plugin.store";
export type CommentAdd = { on: CommentOn, text: Text, session?: SessionId, };
export type CommentClear = { session: SessionId, };
export type CommentDelete = { comment: CommentId, };
export type CommentEdit = { comment: CommentId, text: Text, };
export type CommentId = `com_${number}` | `com_${number}@${string}`;
/**
 * `number`: by which the text names it.
 */
export type CommentImage = { number: number, path: HostPath, };
/**
 * The user keeps what was about to close, and its comments.
 */
export type CommentKeep = Record<symbol, never>;
export type CommentList = { session?: SessionId, tab?: TabId, };
export type CommentListReply = { comments: Array<CommentRow>, };
export type CommentOn = { "kind": "tab" } & CommentOnTab | { "kind": "code" } & CommentOnCode | { "kind": "window" } & CommentOnWindow;
export type CommentOnCode = { tab: TabId, path: string, line: number, end_line?: number, hunk?: Text, };
/**
 * An element of a page or a box of an app, with its picture.
 */
export type CommentOnTab = { tab: TabId, what: Line, crop?: ImageData, };
/**
 * A part of Deckhand's own window: what drew it, from which file, and where in the tree of components.
 */
export type CommentOnWindow = { component: Line, drawn_by?: Line, file?: Line, path?: Line, role?: Line, label?: Line, visible?: Text, props?: Json, client?: Line, width?: number, height?: number, };
export type CommentReply = { comment: CommentId, };
export type CommentResolve = { comment: CommentId, resolved: boolean, };
/**
 * `number`: as the user sees it. `source`: what it is on. `end_line`: the last of several lines. `hunk`: of the
 * change it is on. `shortened`: paths in `text` were cut for whoever reads it here, so it can be deleted but not edited.
 */
export type CommentRow = { comment: CommentId, number: number, source: CommentSource, session: SessionId, what: Line, text: Text, resolved: boolean, has_crop: boolean, tab?: TabId, path?: string, line?: number, end_line?: number, hunk?: Text, shortened?: boolean, };
export type CommentSend = { session: SessionId, which: OrAll<OneTab>, };
export type CommentSource = "page" | "app" | "code" | "window";
/**
 * For the prompt that is being sent. They are gone once the agent says it took them.
 */
export type CommentTake = { max?: number, };
export type CommentTakeReply = { count: number, more: number, attachment?: AttachmentId, text?: Text, images?: Array<CommentImage>, };
/**
 * What becomes of unsent comments on something that closes.
 */
export type CommentsFate = "send" | "drop";
export type CommentsTakenFact = { attachment: AttachmentId, };
/**
 * `automatic`: left out if nobody said whether the user wanted it.
 */
export type CompactionFact = { automatic?: boolean, };
export type CompareWith = "disk" | "recovery" | "head";
/**
 * What confines an agent, as its adapter knows from how it was started. Not known counts as
 * `ReadOnly` wherever that matters.
 */
export type Confinement = "none" | "sandboxed" | "read_only" | "not_known";
/**
 * The user agrees, with the token that only a client gets which may ask them. What runs is the command as
 * it was asked about, for whoever sent it.
 */
export type ConfirmAccept = { ask: AskId, token: AcceptToken, };
export type ConfirmCancel = { ask: AskId, };
export type ContextFact = { used: Count, window: Count, };
/**
 * `estimated`: Deckhand counted, the harness didn't say.
 */
export type ContextUse = { used: Count, window: Count, estimated: boolean, at: Wall, };
/**
 * What an agent may handle. In order: each includes those before it.
 */
export type Control = "own_work" | "workspace" | "deckhand";
/**
 * Which conversation a report is of (`AgentReport`). `resumed`: said when one begins or goes on, and whether it had been there
 * before. **Then it is another stretch for its agent, also with the id it had:** a `/clear` can keep that.
 *
 * `position`: for a harness whose conversation is a tree, where in it its agent is: one word of the integration's own, another one
 * for each branch, and the earlier one again once the user goes back there. The core only looks whether two are the same. Whoever has
 * a tree says it in each report that names the conversation, and at once when the user goes elsewhere. Left out, it is as before.
 */
export type ConversationFact = { conversation: ConversationId, file?: HostPath, folder?: HostPath, resumed?: boolean, permission_mode?: Line, position?: Line, };
export type ConversationId = `conv_${string}` | `conv_${string}@${string}`;
export type ConversationInfo = { conversation: ConversationId, copy?: boolean, };
/**
 * `file`: the harness's own, only at this machine. `changed`: that file, and `used`: when it was opened here last.
 */
export type ConversationInfoReply = { conversation: ConversationId, harness: HarnessId, title: Line, folder: FileArg, text: Text, file?: HostPath, project?: ProjectId, created?: Wall, changed?: Wall, used?: Wall, model?: Line, };
/**
 * The conversation itself, from the machine it is on to the one its copy goes to. A piece in base64 at a time,
 * in order: the same one again is no mistake. The answer to the last has the session.
 */
export type ConversationReceiveCopy = { project: ProjectId, harness: HarnessId, conversation: Line, offset: Count, data: string, last?: boolean, };
export type ConversationReceiveCopyReply = { session?: SessionId, };
export type ConversationRename = { conversation: ConversationId, title: Line, };
/**
 * The copy goes on in a project of another machine, as its row was shown. The original stays here.
 */
export type ConversationResumeCopy = { conversation: ConversationId, to: MachineId, project: ProjectId, core?: Line, folder?: FileArg, };
/**
 * `gone`: its file isn't there any more. `pinned`: as in `SessionRow`.
 */
export type ConversationRow = { conversation: ConversationId, harness: HarnessId, title: Line, changed: Wall, hidden: boolean, gone: boolean, pinned?: number, created?: Wall, project?: ProjectId, folder?: FileArg, account?: AccountName, model?: Line, };
/**
 * What is typed into the search of old chats. `serial` counts up, so that a late answer is known.
 */
export type ConversationSearch = { query: Line, serial: Count, project?: ProjectId, };
export type ConversationSearchReply = { serial: Count, hits: Array<ConversationId>, };
/**
 * Marked as hidden. The window clears it again after `clear_ms`, if it is still what it put there.
 */
export type CopySecret = { secret: Secret, clear_ms: Count, };
export type CopySelection = { tab: TabId, };
export type CopyText = { text: Text, };
/**
 * `epoch`: of this run, as in every `ViewRev`. `managed`: installed by Deckhand, so it can be updated.
 */
export type CoreInfo = { machine: MachineId, name: Line, epoch: Serial, os: Line, arch: Line, managed: boolean, version?: Line, runs_without_login?: boolean, };
/**
 * What the core sends.
 */
export type CoreMessage = { "type": "welcome" } & Welcome | { "type": "refused" } & Refused | { "type": "result" } & ResultMessage | { "type": "finished" } & Finished | { "type": "view.full" } & ViewFull | { "type": "view.delta" } & ViewDelta | { "type": "view.large" } & ViewLarge | { "type": "doc.patch" } & DocPatch | { "type": "doc.anew" } & DocAnew | { "type": "doc.syntax" } & DocSyntax | { "type": "terminal.attached" } & TerminalAttached | { "type": "terminal.gone" } & TerminalGone | { "type": "event" } & Event | { "type": "missed" } & Missed | { "type": "news" } & NewsMessage | { "type": "app.env" } & AppEnv | { "type": "app.said" } & FromApp | { "type": "app.link" } & AppLink | { "type": "plugin.bundles" } & PluginBundles | { "type": "call" } & Call | { "type": "toast" } & Toast | { "type": "pong" } & Pong;
export type Count = number;
export type CountReply = { count: Count, failures?: Array<Line>, };
/**
 * `progress`: the step it is at. `output`: the end of what it said, or of its error; at most 600 bytes, without
 * secrets. `agent`: as in `RunRow`.
 */
export type CurrentRun = { run: RunId, started: Wall, turns: number, scheduled?: Wall, progress?: Line, output?: Text, agent?: AgentId, };
/**
 * What happens when an agent uses a capability. In order: a later one allows more.
 */
export type Decision = "deny" | "ask" | "allow";
/**
 * How a harness gets it: from Deckhand, by itself, or not at all.
 */
export type Delivery = "managed" | "native" | "excluded";
/**
 * Agent and script contributions, for the user only. `DeskView.styles` merges all callers' styles at display time.
 */
export type DeskSurface = { by: Caller, shown: PluginShown, };
export type DeskView = { atlas_open: boolean, left_tab: LeftTab, project?: ProjectId, session?: SessionId, tab?: TabId, back_to?: SessionId, surfaces?: Array<DeskSurface>, styles?: Array<PluginStyle>, };
/**
 * What a client needs besides the sentence, to offer a way on.
 */
export type Detail = { "kind": "quota" } & QuotaDetail | { "kind": "room" } & RoomDetail | { "kind": "present" } & PresentDetail | { "kind": "choice" } & ChoiceDetail | { "kind": "answered" } & AnsweredDetail | { "kind": "held" } & HeldDetail | { "kind": "app" } & AppErrorDetail;
export type DetailPage = "plugins" | "services";
export type DeviceId = `dev_${string}` | `dev_${string}@${string}`;
export type DialogClosedFact = { dialog: Line, };
export type DialogKind = "alert" | "confirm" | "prompt" | "before_unload";
export type DialogOpenedFact = { dialog: Line, question: Line, waits_for?: WaitsFor, };
/**
 * `note`: why it isn't all of it.
 */
export type DiffView = { text: string, loading: boolean, note?: Line, };
export type Direction = "left" | "right" | "up" | "down";
export type DiskHas = { hash: Sha256, };
export type DiskHasNothing = Record<symbol, never>;
export type DiskState = "same" | "changed" | "missing";
/**
 * The batch that made `rev` can't be sent: open the document again, and send the unsent edits on that text.
 */
export type DocAnew = { doc: DocId, rev: Count, };
export type DocAtPath = { path: FileArg, };
export type DocChange = { at: Count, delete: Count, insert: string, };
/**
 * `all`: every view of it that this client has. Nobody else's, and a tab that shows it still does. `losing`: the unsaved
 * revision that may go if nobody has it open then. Only the user may say so, and whoever wrote all that is unsaved.
 */
export type DocClose = { doc: DocId, which: OrAll<OneTab>, losing?: Count, };
/**
 * `closed`: the core doesn't have it any more. `why` it does although its text is saved and nobody else has it open.
 */
export type DocCloseReply = { closed: boolean, why?: Line, };
export type DocCompare = { doc: DocId, with: CompareWith, };
/**
 * `rev`: the document's, when the other text was read.
 */
export type DocCompareReply = { with: CompareWith, rev: Count, text: Streamed, };
/**
 * The user's decision about one unsaved document, for the revision they saw. If the text changed since,
 * it doesn't count, and they are asked again.
 */
export type DocDecision = { doc: DocId, rev: Count, then: UnsavedFate, };
/**
 * Against the text at `base_rev`: places in bytes, in order, not overlapping. `group`: edits of one are
 * undone together. `changes` can be none if it has one: others took away all that this step did, and an undo
 * behind it is of this step. If its answer never came, `mine` and `oldest_base` of a new `doc.open` say whether it
 * was taken.
 */
export type DocEdit = { doc: DocId, base_rev: Count, changes: Array<DocChange>, group?: Serial, };
export type DocEditReply = { rev: Count, rebased: boolean, };
export type DocFollowLink = { tab: TabId, url: WebAddress, };
/**
 * Lines that differ from the last commit.
 */
export type DocGit = { tracked: boolean, added: Count, modified: Count, removed: Count, };
export type DocGoto = { tab: TabId, line: Positive, column?: Positive, };
export type DocId = `doc_${number}` | `doc_${number}@${string}`;
/**
 * An image the document shows, by the text that names it there. See `image`.
 */
export type DocImage = { doc: DocId, source: string, };
export type DocImageReply = { kind: ImageKind, image: Streamed, };
export type DocInTab = { tab: TabId, };
export type DocKeep = { doc: DocId, };
/**
 * `for_tab`: the client's view of it is this tab's, if that still shows it.
 */
export type DocOfId = { doc: DocId, for_tab?: TabId, };
/**
 * `attach`: this client keeps a view of it, and gets every batch of the others as `doc.patch` until it lets
 * go with `doc.close`. `interactive`: the one of its views that the user types in. **`doc.patch` and `doc.anew` of a document can
 * come before its text is there: keep them. Apply the patches after its `rev`, and after a `doc.anew` with a later one open it again.**
 */
export type DocOpen = { target: DocTarget, attach?: boolean, interactive?: boolean, };
/**
 * Without `path`: Deckhand's own guide.
 */
export type DocOpenMarkdown = { path?: FileArg, session?: SessionId, anchor?: Heading, };
/**
 * The whole text at `rev`. `serial` is this client's own, for the order of edits at one place;
 * `mine` the last revision made of an edit of this client, and `oldest_base` how far back that is known, so
 * it can tell whether one whose answer never came was taken.
 */
export type DocOpenReply = { doc: DocId, rev: Count, line_end: LineEnd, readonly: boolean, text: Streamed, serial: Serial, oldest_base: Count, saved?: Count, mine?: Count, };
/**
 * A batch as the document took it, for a client with a view of it (`doc.open` with `attach`): `changes` of
 * the text at `rev - 1`. `by`: whose it was, as `serial` in that client's `doc.open`; a client moves its own
 * unsent edits over the batch, and at one place the text of the lower serial comes first. **With the same serial what
 * is in the text already comes first:** one's own undo, before what one typed until it came back. Nobody gets their
 * own `doc.edit` back, whose reply says the revision, but does get their undo and what the core did itself.
 * `saved`: `command::files::unsaved`.
 */
export type DocPatch = { doc: DocId, rev: Count, by: Serial, changes: Array<DocChange>, saved?: Count, };
export type DocPlace = { line: number, column: number, };
/**
 * `copy`: a key of the view `recoverable`.
 */
export type DocRecover = { copy: string, action: RecoverAction, };
/**
 * `text`: the copy's, `disk`: the file's. `diverged`: that isn't what the copy was made from.
 */
export type DocRecoverReply = { doc?: DocId, text?: Streamed, disk?: Streamed, diverged?: boolean, missing?: boolean, };
export type DocRedo = { doc: DocId, };
/**
 * `losing`: the unsaved revision the user agreed to lose.
 */
export type DocReload = { doc: DocId, losing?: Count, };
export type DocRevReply = { rev: Count, };
/**
 * `saved`: `command::files::unsaved` says whether it has unsaved text. `recovery`: whether that would survive a crash.
 * `checkout`: where its file is, if not in the project's own.
 */
export type DocRow = { doc: DocId, path: FileArg, rev: Count, disk: DiskState, line_end: LineEnd, readonly: boolean, tabs: Array<TabId>, recovery: Recovery, saved?: Count, language?: Line, checkout?: FileArg, };
/**
 * `replacing`: what is on disk, as the user saw it when they chose to write over it.
 */
export type DocSave = { doc: DocId, rev: Count, replacing?: OnDisk, };
/**
 * `disk`: what is in the file now.
 */
export type DocSaveReply = { saved: Count, disk: Sha256, };
export type DocScroll = { tab: TabId, anchor?: Heading, line?: Positive, };
/**
 * `text` is cut when it is long.
 */
export type DocSelection = { from: DocPlace, to: DocPlace, bytes: Count, text: string, };
/**
 * The core has the window answer this (`message::TabCall`). **It answers only after it has sent everything that was
 * typed in the document:** closing, saving and quitting rely on it.
 */
export type DocState = { target: DocTarget, };
/**
 * From `tab` on: of the editor that was asked about, or that the user looked at last.
 */
export type DocStateReply = { doc: DocId, path: FileArg, rev: Count, line_end: LineEnd, readonly: boolean, disk: DiskState, lines: Count, bytes: Count, saved?: Count, language?: Line, indent?: Line, git?: DocGit, tab?: TabId, shown_as?: DocView, line?: number, column?: number, selection?: DocSelection, visible?: LineRange, wrap?: boolean, };
/**
 * The colours of the text at `rev`, for a browser that types in it. Each run is 16 times its length plus its
 * token, in UTF-16 units with a line end as one. With `splice` they replace a part; without `runs` the
 * document has none any more.
 */
export type DocSyntax = { doc: DocId, rev: Count, runs?: Array<number>, splice?: SyntaxSplice, };
/**
 * `compared_with`: what a `diff` compares the text with.
 */
export type DocTab = { view: DocView, path: FileArg, doc?: DocId, compared_with?: CompareWith, };
/**
 * `path` and `tab`: whichever document that is now. `doc`: this very one, or `not_found`. No other ever has its id, not after a
 * restart either. So whoever has something of a document that isn't sent asks by that.
 */
export type DocTarget = { "kind": "path" } & DocAtPath | { "kind": "tab" } & DocInTab | { "kind": "doc" } & DocOfId;
export type DocUndo = { doc: DocId, };
export type DocView = "editor" | "page" | "image" | "diff";
export type DocViewSource = { tab: TabId, source: boolean, };
export type DocWrap = { tab: TabId, on: boolean, };
export type DockAddResource = { dock: DockId, resource: DockResource, };
export type DockCreate = { name?: Line, resources?: Array<DockResource>, recipe?: RecipeId, open?: boolean, };
export type DockId = `dock_${string}` | `dock_${string}@${string}`;
export type DockList = { query?: Line, };
export type DockListReply = { docks: Array<DockRow>, recipes: Array<RecipeRow>, };
export type DockMethod = "clone" | "worktree" | "copy" | "symlink";
export type DockProject = { dock: DockId, };
export type DockRecipeDelete = { recipe: RecipeId, };
export type DockRecipeSave = { name: Line, resources: Array<DockResource>, recipe?: RecipeId, description?: Line, tools?: Array<ToolChoice>, };
export type DockRemoveResource = { dock: DockId, alias: Line, };
/**
 * `folder`: of a new one. `missing`: tools of its recipe that aren't here.
 */
export type DockReply = { dock: DockId, folder?: HostPath, project?: ProjectId, session?: SessionId, tools?: Array<Line>, missing?: Array<Line>, tools_problem?: Line, };
export type DockResource = { alias: Line, method: DockMethod, source: FileArg, branch?: Line, };
export type DockRow = { dock: DockId, name: Line, created: Wall, resources: Array<DockedResource>, unfinished?: Line, opened?: Wall, project?: ProjectId, recipe?: RecipeId, folder?: HostPath, };
/**
 * `live`: an edit in the dock changes the original, and `warning` says so. `at`: only at this machine.
 */
export type DockedResource = { resource: DockResource, live: boolean, at?: HostPath, warning?: Line, };
/**
 * It was done, and there is nothing to add.
 */
export type Done = Record<symbol, never>;
export type DownloadAction = "accept" | "refuse" | "cancel" | "open" | "reveal" | "clear";
export type DownloadId = `dl_${number}` | `dl_${number}@${string}`;
/**
 * `path`: where it is saved. The core says it to the user here, and to an agent that may use the tab.
 */
export type DownloadRow = { download: DownloadId, name: Line, received: Count, done: boolean, path?: HostPath, total?: Count, failed?: Line, asks_first?: boolean, };
export type EditAction = "undo" | "redo" | "cut" | "copy" | "paste" | "select_all";
/**
 * What goes on.
 */
export type Ended = { "kind": "agent" } & OneAgent | { "kind": "conversation" } & EndedConversation;
/**
 * An old conversation, in a tab of `session`, or in a session of its own.
 */
export type EndedConversation = { conversation: ConversationId, session?: SessionId, account?: AccountName, };
export type EntryKind = "file" | "folder" | "link";
export type EntryRef = `tl_${string}.${number}#${string}`;
/**
 * Why something was refused.
 */
export type ErrorCode = "bad_message" | "unknown_command" | "bad_arguments" | "too_large" | "mixed_machines" | "request_reused" | "hello_first" | "unknown_token" | "not_deckhand" | "client_outdated" | "core_outdated" | "window_too_old" | "not_accepting" | "too_many_links" | "not_found" | "wrong_kind" | "stale" | "already_exists" | "already_done" | "not_now" | "busy" | "queue_full" | "rate_limited" | "not_permitted" | "out_of_reach" | "user_only" | "given_less" | "unattended" | "switched_off" | "declined" | "confirmation_expired" | "no_sandbox" | "timeout" | "cancelled" | "gone" | "already_answered" | "expired" | "no_window" | "browser_not_here" | "machine_offline" | "machine_outdated" | "not_installed" | "signed_out" | "still_running" | "unsupported" | "quota_exhausted" | "cant_narrow" | "missing_tools" | "project_choice_gone" | "choices_unreadable" | "no_result" | "program_failed" | "wait_cycle" | "muted" | "taken_over" | "no_access" | "credentials_file" | "outside_project" | "not_readable" | "not_downloaded" | "slow_place" | "too_many_tabs" | "conflict" | "unsaved_changes" | "unsent_comments" | "disk_full" | "not_in_document" | "not_an_image" | "holds_secret" | "hostile_text" | "forgotten" | "similar_exists" | "no_room" | "locked" | "no_page" | "not_on_page" | "page_error" | "no_frame" | "sensitive_visible" | "not_a_field" | "use_upload" | "covered" | "disabled" | "sensitive_field" | "user_has_control" | "stopped" | "page_changed" | "page_not_allowed" | "app_error" | "app_not_responding" | "interrupted" | "internal" | "unrecognised";
export type Event = { place: EventPlace, at: Wall, what: Happened, };
export type EventName = "command" | "session.opened" | "session.closed" | "session.focused" | "tab.exited" | "tab.changed" | "agent.changed" | "turn.finished" | "prompt.submitted" | "service.changed" | "job.finished" | "notice.posted" | "plugin.action" | "plugin.exec_done" | "core.tick";
/**
 * Which event of which run of the core. `epoch`: as in every `ViewRev`. `seq` begins at 1 in each run, and goes up
 * by one with every event, those that this client doesn't get included.
 */
export type EventPlace = { epoch: Serial, seq: Count, };
/**
 * `since`: the last event the client has, to be sent those it missed.
 */
export type EventsSubscribe = { only?: Array<EventName>, session?: SessionId, project?: ProjectId, harness?: HarnessId, since?: EventPlace, };
export type EventsUnsubscribe = Record<symbol, never>;
export type Everything = { all: Yes, };
export type ExecArgv = { argv: Array<string>, };
export type ExecCommand = { "kind": "argv" } & ExecArgv | { "kind": "shell" } & ExecShell;
export type ExecId = `exec_${number}` | `exec_${number}@${string}`;
export type ExecReply = { exec: ExecId, state: ExecState, };
export type ExecShell = { line: Text, };
export type ExecState = "queued" | "running" | "done";
/**
 * `refusal`: why the program couldn't be started.
 */
export type ExecStatusReply = { exec: ExecId, state: ExecState, refusal?: Refusal, exit?: Exit, timed_out?: boolean, cancelled?: boolean, truncated?: boolean, duration_ms?: Count, stdout?: string, stderr?: string, };
/**
 * How a program ended, by what the system says of it: whether that was good or bad is for an `Outcome`.
 */
export type Exit = { "code": number } | { "signal": number };
export type Exited = { outcome: Outcome, };
/**
 * One of Deckhand's own for a harness, for `agent.extension`.
 */
export type ExtensionRow = { harness: HarnessId, extension: Line, on: boolean, };
/**
 * What happened, as an integration saw it. Never a state: that is worked out in the core.
 */
export type Fact = { "fact": "now" } & NowFact | { "fact": "model" } & ModelFact | { "fact": "turn_began" } & TurnBeganFact | { "fact": "turn_ended" } & TurnEndedFact | { "fact": "subagent_asked" } & SubagentAskedFact | { "fact": "task_began" } & TaskBeganFact | { "fact": "task_output" } & TaskOutputFact | { "fact": "task_ended" } & TaskEndedFact | { "fact": "tasks" } & TasksFact | { "fact": "dialog_opened" } & DialogOpenedFact | { "fact": "dialog_closed" } & DialogClosedFact | { "fact": "todos" } & TodosFact | { "fact": "todo" } & TodoFact | { "fact": "context" } & ContextFact | { "fact": "compacted" } & CompactionFact | { "fact": "usage" } & UsageFact | { "fact": "quota_exhausted" } & QuotaFact | { "fact": "comments_taken" } & CommentsTakenFact;
/**
 * What only this client knows of itself, whenever it changes. A hint, too.
 */
export type Facts = { focused: boolean, hidden: boolean, usage_visible?: boolean, light?: boolean, scale?: number, fps?: number, };
export type Failed = { code: ErrorCode, message?: Line, };
export type FallbackSetting = { model?: Line, };
export type FileArg = string;
export type FileCopy = { from: FileArg, to: FileArg, unique?: boolean, };
export type FileCopyPath = { path: FileArg, };
/**
 * `skipped`: what is never copied, like a socket. `failed`: what should have been.
 */
export type FileCopyReply = { path: FileArg, copied: Count, skipped: Array<PathProblem>, failed: Array<PathProblem>, stopped?: Line, };
export type FileCreate = { path: FileArg, };
export type FileCreateFolder = { path: FileArg, };
export type FileEntry = { name: string, kind: EntryKind, git?: GitState, };
export type FileFind = { query: Line, root?: FileArg, limit?: Positive, };
/**
 * `paths`: from `root`, the best first. `more`: so many others fit, as far as somebody looked: they
 * stop at 1,000. `problem`: why there can be some that nobody saw.
 */
export type FileFindReply = { root: FileArg, paths: Array<string>, more: Count, loading: boolean, problem?: Line, };
export type FileList = { path: FileArg, ignored?: boolean, };
/**
 * `git_pending`: git hasn't said yet what was changed, so ask again. What is ignored it has. `more`: so many aren't here.
 * `problem`: why there can be others besides.
 */
export type FileListReply = { path: FileArg, git_pending: boolean, entries: Array<FileEntry>, more?: Count, problem?: Line, };
export type FileMove = { from: FileArg, to: FileArg, };
/**
 * `unsaved`: about the document in the preview that this one takes the place of.
 */
export type FileOpen = { path: FileArg, line?: Positive, column?: Positive, session?: SessionId, preview?: boolean, background?: boolean, unsaved?: Array<DocDecision>, };
export type FileRestore = { trash: TrashId, };
export type FileRevealOutside = { path: FileArg, };
/**
 * `depth`: 0 is in `root`. `more`: so many in this open folder aren't shown. `problem`: why it can't be read. Without a `path` its
 * name isn't text, so nobody can name it: it is only shown.
 */
export type FileRow = { name: string, kind: EntryKind, depth: number, expanded: boolean, path?: FileArg, git?: GitState, more?: Count, problem?: Line, };
/**
 * What this client's tree shows: the rows of `page`, 200 of them, from the first of `pages`. With a `filter` those are the files that
 * fit it, the best first, each at depth 0 and with its way from `root` as its name. `loading`: more is being read. `more` and `problem`: of the folder at `root`, or what the filter found besides.
 */
export type FileRows = { rows: Array<FileRow>, pages: number, loading: boolean, more?: Count, problem?: Line, };
/**
 * In the checkout this client shows. An empty text clears the results.
 */
export type FileSearch = { text: Text, };
/**
 * Beside the user's view, for an agent that wants to show something. `press`: the press of a row in its panel (`UsePanel`) that this
 * file is for, so whoever pressed is taken to it. That is good for one file, and until that call is answered: then it is `stale`.
 */
export type FileShow = { path: FileArg, line?: Positive, anchor?: Heading, session?: SessionId, press?: Count, };
export type FileShowReply = { tab: TabId, session: SessionId, path: FileArg, shown_as: DocView, already_open: boolean, };
export type FileTrash = { paths: Array<FileArg>, undoable?: boolean, };
export type FileTrashReply = { trashed: Array<TrashedFile>, failed: Array<PathProblem>, };
export type FileTreeCollapseAll = { root: FileArg, };
export type FileTreeExpand = { path: FileArg, expanded: boolean, };
export type FileTreeFilter = { text: Line, };
export type FileTreeHideIgnored = { hide: boolean, };
export type FileTreePage = { page: number, };
export type FileTreeReveal = { path?: FileArg, tab?: TabId, };
/**
 * Without `path`: the project's own folder again.
 */
export type FileTreeSetRoot = { path?: FileArg, base?: FileArg, };
/**
 * `selected`, `diff`, `search`: not for a plugin. `root` is one of `checkouts`, or a folder in one, which can't be
 * changed for another. A checkout that is missing, bare or a place of secrets isn't there for a browser. `problem`: why
 * git doesn't say what changed, and `loading`: it is being asked. `outline`: of the file in the active tab, if it is one of this machine's.
 */
export type FileTreeView = { root: FileArg, checkouts: Array<WorktreeRow>, expanded: Array<FileArg>, hide_ignored: boolean, filter: Line, page: number, tree: FileRows, changes: Array<ChangeRow>, loading: boolean, outline: Array<Symbol>, default_branch?: Line, problem?: Line, selected?: SelectedChange, diff?: DiffView, search?: SearchView, };
/**
 * The window's watcher saw these change.
 */
export type FilesNews = { paths: Array<FileArg>, };
/**
 * How a command ended. Exactly one of these for each request, whatever happens meanwhile.
 */
export type Final = { "end": "ok" } & WithReply | { "end": "refused" } & WithRefusal;
export type Finally = { answer: Final, };
export type Finished = { id: RequestId, serial: Count, needs: ViewRev, answer: Final, };
/**
 * The first message, as it is sent.
 */
export type FirstWords = { "type": "hello" } & Hello;
export type FlagsSetting = { flags?: Line, };
export type FolderChoice = { folder: FolderKind, path?: HostPath, create?: boolean, };
/**
 * The folders Deckhand keeps the user's things in. `Atlas`: its instructions.
 */
export type FolderKind = "main" | "chats" | "jobs" | "memory" | "atlas";
export type FolderProject = { folder: FileArg, machine?: MachineId, };
/**
 * Where Deckhand keeps the user's things, for `folder.set`. `chosen`: by the user. (There is no main one until then.)
 */
export type FolderRow = { folder: FolderKind, path: FileArg, chosen: boolean, };
/**
 * Without `path`: where it is by itself again, in the main folder. There is no main folder then, if it was that.
 * `also` changes other folders in the same transaction. `finish` completes Setup with Main and Chats together.
 */
export type FolderSet = { folder: FolderKind, path?: HostPath, create?: boolean, also?: Array<FolderChoice>, finish?: boolean, };
export type ForEveryHarness = Record<symbol, never>;
export type ForOneHarness = { harness: HarnessId, };
/**
 * `block`: as it is named from now on. `waiting`: so many were taken back, with those above it.
 */
export type ForgetBlockReply = { block: BlockRef, waiting: number, change: ChangeId, };
/**
 * The chat where it was said stays, and this says which. `also`: other notes that say the same to some of the same agents. They stay.
 * `note`: that it was, if it wasn't an entry of a timeline. `entries`: what becomes of entries that say the same.
 */
export type ForgetReply = { change: ChangeId, note?: NoteId, still_in?: Array<ConversationId>, also?: Array<NoteRef>, entries?: Line, };
/**
 * A line of the app's, as it is: the answer to one that the window gave it, or the boxes for Inspect.
 */
export type FromApp = { tab: TabId, line: AppLine, };
export type FromSource = { source: FileArg, };
export type GitState = "clean" | "modified" | "added" | "deleted" | "renamed" | "untracked" | "ignored" | "conflicted";
/**
 * `steer`: into the turn that runs, instead of after it. `expands`: a slash command at its beginning is run, as if the user had
 * typed it. Otherwise it is text like any other.
 *
 * `delivery` counts up from 1 for each agent, and is this prompt's own, whatever link it goes over. Whoever lost the answer asks again
 * with the same one. **An integration types each once:** the second is refused with `already_done`, or with `interrupted` if nobody
 * can tell whether the first was typed. It knows that for as long as its program runs.
 */
export type GivePrompt = { delivery: Positive, text: Text, wake: boolean, steer: boolean, expands: boolean, images?: Array<ImageData>, from?: MailId, };
export type GoTo = { tab: TabId, line?: Positive, column?: Positive, anchor?: Heading, };
export type GrantAction = "layout" | "theme" | "keybinding" | "plugin_source" | "skill" | "agent_profile" | "instructions" | "memory";
export type GrantCreate = { harness: HarnessId, profile: Line, actions: [GrantAction, ...Array<GrantAction>], targets: [Line, ...Array<Line>], lasts: GrantLasts, };
export type GrantGroupRow = { group: ChangeId, grant: GrantId, target: Line, opened: Wall, last: Wall, changes: number, state: GrantGroupState, };
export type GrantGroupState = "open" | "closed" | "undone" | "conflict";
export type GrantId = `grant_${string}` | `grant_${string}@${string}`;
export type GrantLasts = "once" | "session" | "until_revoked";
export type GrantList = { ended_too?: boolean, };
/**
 * What is kept, out of what there is. Of what is left out, everything.
 */
export type GrantNarrow = { grant: GrantId, actions?: [GrantAction, ...Array<GrantAction>], targets?: [Line, ...Array<Line>], };
export type GrantPause = { grant: GrantId, };
export type GrantReply = { grant: GrantId, };
export type GrantResume = { grant: GrantId, };
export type GrantRevoke = { grant: GrantId, };
export type GrantRow = { grant: GrantId, harness: HarnessId, profile: Line, actions: Array<GrantAction>, targets: Array<Line>, lasts: GrantLasts, state: GrantState, created: Wall, last_used?: Wall, ended?: Wall, };
/**
 * `suspended`: too many of its changes were undone. The last three say why it ended: it was for one time, for as long
 * as Deckhand ran, or the user took it back.
 */
export type GrantState = "active" | "paused" | "suspended" | "used" | "expired" | "revoked";
export type GrantUndoGroup = { group: ChangeId, };
/**
 * `propose_only`: agents can't change anything by themselves now, and why.
 */
export type GrantsReply = { grants: Array<GrantRow>, groups: Array<GrantGroupRow>, propose_only?: Line, problem?: Line, };
/**
 * A terminal's size: columns and rows, 1 to `COLUMNS_MAX` and `ROWS_MAX`, and the pixels of the screen that all of
 * them together take: a cell needn't be whole pixels. 0 pixels: nobody knows.
 */
export type Grid = { cols: number, rows: number, width: number, height: number, };
/**
 * One item handed to a session of its own. `key`: the job's own name for it.
 */
export type HandedOff = { key: Line, status: HandoffStatus, folder: Line, reason?: Line, detail?: Text, session?: SessionId, conversation?: ConversationId, };
export type HandoffStatus = "opened" | "still_open" | "over_limit" | "failed";
/**
 * Something that happened, for whoever listens. What is so now is in the views.
 */
export type Happened = { "event": "command" } & CommandEvent | { "event": "session.opened" } & SessionOpened | { "event": "session.closed" } & SessionClosed | { "event": "session.focused" } & SessionFocused | { "event": "tab.exited" } & TabExited | { "event": "tab.changed" } & TabChanged | { "event": "agent.changed" } & AgentChanged | { "event": "turn.finished" } & TurnFinished | { "event": "prompt.submitted" } & PromptSubmitted | { "event": "service.changed" } & ServiceChanged | { "event": "job.finished" } & JobFinished | { "event": "notice.posted" } & NoticePosted | { "event": "plugin.action" } & PluginActionEvent | { "event": "plugin.exec_done" } & PluginExecDone | { "event": "core.tick" } & Tick;
/**
 * What `agent.configure` chose for a harness: in `project`, or without one everywhere. What is left out wasn't chosen
 * there: then the choice for everywhere holds, and without one the harness's own. `last_account`: the one that was used
 * there last, whichever was chosen. (What a session would start with now, `view.start` says.) `flag_count`: how many
 * flags, and `flags`: which, in one line as in a shell, to change them.
 */
export type HarnessChoice = { harness: HarnessId, project?: ProjectId, account?: AccountName, last_account?: AccountName, model?: Line, thinking?: Line, fallback?: Line, skips_permissions?: boolean, used_here?: boolean, flag_count?: number, flags?: OnlyHere<Line>, };
export type HarnessId = "pi" | "claude" | "codex" | "antigravity" | "copilot" | (string & {});
/**
 * Something of a harness changed since its agents started: at most one of each kind. It is there also when none of its
 * agents runs, since new ones have it. Which agents need it, and whether they have to start again for it, each
 * `AgentTab` says. `later`: the user put it off (`agent.reload_later`), until the next change. `files`: those
 * that changed, and `version`: the newer one, each with the offer that is about it.
 */
export type HarnessOffer = { harness: HarnessId, offer: OfferKind, later: boolean, files?: ChangedFiles, version?: Line, };
/**
 * `can`: what its adapter says it can do, by the operation's name. `instructions`: which it reads, in order.
 * `models`: the names of those it offers, if it can say so.
 */
export type HarnessRow = { harness: HarnessId, name: Line, installed: boolean, can: { [key in string]: Support }, isolation: Support, terminals: boolean, version?: Line, notes?: Array<Line>, isolation_note?: Line, instructions?: Array<Line>, library?: Array<LibrarySupport>, models?: Array<Line>, };
export type HarnessSetting = { "kind": "model" } & ModelSetting | { "kind": "flags" } & FlagsSetting | { "kind": "account" } & AccountSetting | { "kind": "fallback" } & FallbackSetting | { "kind": "skip_permissions" } & SkipPermissionsSetting | { "kind": "use" } & UseSetting;
export type Heading = string;
export type HeldAction = "send_first" | "drop_all";
/**
 * The agent that has what was asked for, like a conversation. A window shows its tab.
 */
export type HeldDetail = { agent: AgentId, tab?: TabId, };
/**
 * `maybe_there`: it was typed there, and nobody knows whether its agent has it: it can still stand in the line. It isn't sent
 * again unless the user says so.
 */
export type HeldText = { text: Text, at: Wall, from: Caller, maybe_there: boolean, };
/**
 * Why a text for an agent isn't given to it now.
 */
export type HeldWhy = "not_running" | "starting" | "sending" | "working" | "waiting_for_user" | "user_typing" | "no_paste" | "unknown" | "parked" | "maybe_there";
/**
 * `version`: of the client's own program; a development build has none. `run`: from everybody who sends commands, on
 * the first link and on each later one. A link without it can send none.
 */
export type Hello = { protocol: Protocol, client: Client, version?: Line, run?: ClientRun, };
export type Help = { command?: Line, };
/**
 * `text`: what `deckhand help` prints. `commands`: those of what was asked for that this caller may use. One command alone
 * comes with the schemas of its arguments and its reply, and an example.
 */
export type HelpReply = { text: string, commands: Array<HelpRow>, };
/**
 * `asks_first`: whether the user is asked before it is done. (Where work would be lost by it they are asked besides.)
 */
export type HelpRow = { command: (CommandName | (string & {})), about: string, asks_first: AsksFirst, arguments?: Typed, reply?: Typed, example?: Typed, };
/**
 * The holder was lost: find it again, or stop what is left and start a new one.
 */
export type HolderRecover = { stop?: boolean, };
/**
 * A session holder of another build answered: stop it and its sessions, or go on without one.
 */
export type HolderReplace = { stop: boolean, };
export type HolderRestart = Record<symbol, never>;
export type HolderState = "connected" | "connecting" | "lost" | "from_another_build";
export type HostPath = string;
/**
 * `after`: how its last turn ended, if somebody said so. With a question or an error the user has to look, though nothing
 * waits for them.
 */
export type Idle = { after?: TurnEnd, };
/**
 * The picture's bytes in base64.
 */
export type ImageData = { mime: Line, data: string, };
/**
 * The pictures that are shown. Not SVG: that is a program.
 */
export type ImageKind = "png" | "jpeg" | "gif" | "bmp" | "webp";
export type Inherited = "inherit" | "on" | "off";
export type InstallAction = "install" | "update" | "dismiss";
/**
 * `update`: it is there, and gets a newer version. `runs_here`: otherwise the user runs the command.
 * `item` names the checklist entry; `target` identifies the exact copy and installer the window was shown.
 */
export type InstallOffer = { item: Line, target: Line, command: Line, update: boolean, runs_here: boolean, copy?: OnlyHere<HostPath>, };
/**
 * The terminal of the last install, including its output until dismissed.
 */
export type Installer = { harness: HarnessId, tab: TabId, };
/**
 * The project's own `AGENTS.md` or `CLAUDE.md`. `path`: where it is, or would be if it isn't there yet. `why_not`: this
 * client can't open or make it.
 */
export type InstructionFile = { name: Line, there: boolean, path?: FileArg, why_not?: Line, };
/**
 * There is no `hash` if the file isn't there. `path`: only at this machine.
 */
export type InstructionLayer = { kind: LayerKind, delivery: Delivery, bytes: Count, path?: HostPath, hash?: Sha256, reason?: Line, };
export type InstructionMode = "inherit" | "append" | "replace";
export type InstructionPlanReply = { plans: Array<InstructionPlanRow>, };
/**
 * `to`: where it was written, and `written`, `change`: when and by which change. `stale`: why that isn't what it
 * would be now.
 */
export type InstructionPlanRow = { harness: HarnessId, layers: Array<InstructionLayer>, conflicts: Array<Line>, applies: Applies, text: Text, digest: Sha256, up_to_date: boolean, to?: HostPath, written?: Wall, change?: ChangeId, stale?: Line, failed?: Line, };
/**
 * What is in force now: `bytes` and `hash` of the file, which has none of the two if there is no such file, and
 * `mode` of a harness's own, also when only the other one was changed.
 */
export type InstructionReply = { path: HostPath, bytes: Count, hash?: Sha256, mode?: InstructionMode, change?: ChangeId, proposal?: ProposalId, backup?: AdoptionId, };
/**
 * `path`: where the file is, or would be. Only at this machine. There is no `hash` if it isn't there. An empty one has one.
 * `warnings`: about what a harness gets in the end, the shared text included.
 */
export type InstructionRow = { target: InstructionTarget, mode: InstructionMode, text: Text, tokens: Count, read_only: boolean, warnings: Array<InstructionWarning>, path?: HostPath, hash?: Sha256, note?: Line, };
export type InstructionTarget = { "kind": "everyone" } & ForEveryHarness | { "kind": "harness" } & ForOneHarness;
export type InstructionWarning = "cut_off" | "too_long" | "said_twice";
export type InstructionsReply = { files: Array<InstructionRow>, native: Array<NativeRow>, };
/**
 * What an integration says of itself when it connects: which it is, and the tools its agent really has, by the
 * names they were registered with. `failed`: those that couldn't be registered. The core compares it with what
 * Deckhand counts on (`Integration::fit`).
 */
export type Integration = { harness: HarnessId, version: Line, tools: Array<Line>, abilities: Array<IntegrationAbility>, failed?: Array<Line>, };
/**
 * What an integration can do for Deckhand beyond reporting. `Steer`: it puts what it is sent into the turn that runs.
 */
export type IntegrationAbility = "prompt" | "notices" | "steer" | "reload" | "rename" | "panels" | "images" | "interrupt";
/**
 * Deckhand's part inside an agent.
 */
export type IntegrationHello = { token: Secret, integration: Integration, };
export type InterruptTurn = Record<symbol, never>;
/**
 * Only the user and the agent itself are told what the answer is: for everybody else `chosen` is empty, and there is no `text`.
 * `rev`: of the answer, from 1 on for each question. `shortened`: paths in `text` were cut for whoever reads it here, so it is nothing
 * to edit. `held`: the agent is elsewhere in the tree of its conversation, and gets it once it is back where it asked.
 */
export type ItemAnswered = { chosen: Array<Line>, rev: Count, text?: Text, shortened?: boolean, held?: boolean, };
/**
 * The user answered a question that didn't wait (`action_item.set`).
 */
export type ItemNews = { item: ActionItem, };
export type ItemOpen = Record<symbol, never>;
export type ItemWithdrawn = Record<symbol, never>;
export type JobAccess = "read" | "workspace" | "full";
/**
 * Without `owner`: its folder decides whose it is.
 */
export type JobCreate = { name?: Line, schedule?: Line, prompt?: Text, folder?: FileArg, owner?: JobOwner, };
export type JobEnd = "finished" | "needs_user" | "failed";
export type JobFinished = { job: JobId, name: Line, run: RunRow, };
export type JobFollowUp = { job: JobId, run?: RunId, };
export type JobId = string;
/**
 * With `job`: only that one, with the text of its note.
 */
export type JobList = { unread_only?: boolean, job?: JobId, };
/**
 * `note`: of the one that was asked for. Only for the user at this machine's window.
 */
export type JobListReply = { jobs: Array<JobRow>, broken: Array<BrokenNote>, paused: boolean, unread: Count, folder?: HostPath, note?: JobText, };
/**
 * `run`: only that one. `handled`: the open points, too.
 */
export type JobMarkRead = { which: OrAll<OneJob>, run?: RunId, handled?: boolean, };
/**
 * What its note says of a run, if it can be read. `run_seconds` and `run_turns`: the most it may take, if that isn't
 * what `job.set_limits` says. `prompt`: of its first step that has one, on one line, at most 240 bytes and without
 * secrets. The steps themselves are in the note.
 */
export type JobNote = { access: JobAccess, notify: JobNotify, steps: number, model?: Line, run_seconds?: number, run_turns?: number, prompt?: Line, };
/**
 * When a run is told of outside the list of jobs.
 */
export type JobNotify = "always" | "attention" | "never";
export type JobOfProject = { project: ProjectId, };
export type JobOpen = { job: JobId, what: JobPart, };
export type JobOwner = { "kind": "project" } & JobOfProject | { "kind": "atlas" } & OwnedByAtlas | { "kind": "chats" } & OwnedByChats | { "kind": "nobody" } & OwnedByNobody;
export type JobPart = "note" | "report" | "run_folder";
export type JobPause = { which: OrAll<OneJob>, };
export type JobReply = { job: JobId, path?: HostPath, run?: RunId, };
/**
 * Without `run`: the last one.
 */
export type JobReport = { job: JobId, run?: RunId, };
export type JobReportReply = { run: RunRow, text: Text, truncated: boolean, };
export type JobResume = { which: OrAll<OneJob>, };
/**
 * Without `owner`: neither its note nor its folder says whose it is. `owner_unknown`: its note names a project that
 * isn't listed. `folder`: where it runs, as its note says it.
 * `schedule_words`: `schedule` as one reads it, *Weekdays at 9:00*. `last`: the last run that ended, and `current`: the
 * one that goes on. `recent`: its last runs, a line each. `broken`: what is wrong with its note, though it has an id.
 */
export type JobRow = { job: JobId, name: Line, schedule: Line, schedule_words: Line, enabled: boolean, paused: boolean, queued: boolean, unread: Count, placement: Placement, owner?: JobOwner, owner_name?: Line, owner_folder?: HostPath, owner_unknown?: boolean, next?: Wall, last?: RunRow, current?: CurrentRun, recent?: Array<Line>, paused_why?: Line, broken?: Line, warnings?: Array<Line>, path?: HostPath, folder?: Line, project?: ProjectId, note?: JobNote, };
export type JobRun = { job: JobId, };
export type JobRuns = { job: JobId, limit?: Positive, };
export type JobRunsReply = { runs: Array<RunRow>, };
/**
 * `hash`: of the text it was made from.
 */
export type JobSave = { text: Text, job?: JobId, hash?: Sha256, };
export type JobSetEnabled = { job: JobId, on: boolean, };
/**
 * 0 switches one off, and what is left out stays as it is. The last three stop a job that went wrong, and can't be
 * switched off.
 */
export type JobSetLimits = { run_usd?: number, run_seconds?: number, run_turns?: number, day_usd?: number, week_usd?: number, month_usd?: number, at_once?: number, same_call?: number, silent_seconds?: number, failures?: number, };
/**
 * Without `owner`: from then on its folder decides.
 */
export type JobSetOwner = { job: JobId, owner?: JobOwner, };
export type JobSetPiPath = { path?: HostPath, };
export type JobStop = { which: OrAll<OneJob>, };
/**
 * A job's note, byte for byte, with the line ends that it has. `hash`: of those bytes, as `JobSave` wants it.
 */
export type JobText = { text: Text, hash: Sha256, };
export type JobTrash = { job: JobId, };
export type JobsView = { jobs: Array<JobRow>, broken: Array<BrokenNote>, paused: boolean, unread: Count, limits: JobSetLimits, no_folder?: boolean, limit_reached?: boolean, };
export type Json = unknown;
export type LayerKind = "shared" | "project" | "harness" | "native";
export type LayoutSource = { "kind": "auto" } & AutoLayout | { "kind": "shipped" } & ShippedLook | { "kind": "user" } & UserLook | { "kind": "plugin" } & PluginLook;
export type LedgerCheck = { kind?: LedgerKind, path?: FileArg, };
/**
 * `unreadable`: what nobody can say anything of, and why. It isn't among those that were checked.
 */
export type LedgerCheckReply = { checked: Count, changed_outside: Array<ChangedOutside>, unreadable?: Array<Line>, };
export type LedgerKind = "plugin" | "skill" | "memory" | "prompt" | "tools" | "grant" | "settings";
export type LedgerList = { kind?: LedgerKind, limit?: Positive, after?: ChangeId, };
export type LedgerRecord = { kind: LedgerKind, path: FileArg, why?: Line, summary?: Line, };
/**
 * `unreadable`: why the record on the disk wasn't taken, and `recovered`: what was taken instead.
 * `after`: the last of these, if there are more.
 */
export type LedgerReply = { changes: Array<LedgerRow>, after?: ChangeId, unreadable?: Line, recovered?: Line, };
/**
 * `group`: with others that were made under the same grant, for `grant.undo_group`. `undone_with`: the others that
 * `ledger.undo` takes back with it. `paths`: all of its places, if there are several. `path` says how many, also if there is no
 * room for all. Without `by` somebody changed it past Deckhand, and `at` is when that was seen.
 */
export type LedgerRow = { change: ChangeId, kind: LedgerKind, action: Line, state: LedgerState, path: Line, at: Wall, undoable: boolean, by?: Caller, paths?: Array<Line>, hash?: Sha256, before?: Sha256, why?: Line, summary?: Line, group?: ChangeId, undone_with?: Array<ChangeId>, };
export type LedgerState = "active" | "pending" | "reverted" | "changed_outside";
export type LedgerUndo = { what: UndoWhat, };
/**
 * Too much waited for this agent, so the oldest of it went: so many pieces of news. No answer and no message that expects one was
 * among them.
 */
export type LeftOutNews = { count: Count, };
export type LeftTab = "sessions" | "files" | "jobs" | "tools" | "project_settings" | "docks" | "all_jobs" | "inventory" | "plugins" | "services";
/**
 * How careful Deckhand is. In order: a later one allows more. It holds beside a matrix that was changed
 * by hand, for the rules that no matrix loosens.
 */
export type Level = "strict" | "balanced" | "free";
export type LibraryAdoptionPurge = { backup: AdoptionId, };
export type LibraryAdoptionRestore = { backup: AdoptionId, remove_copy?: boolean, overwrite?: boolean, };
export type LibraryAdoptions = Record<symbol, never>;
export type LibraryInstructionApply = { which: OrAll<ForOneHarness>, place: Place, };
/**
 * Without `harness`: each one's. Without `project`: what is told where there is none.
 */
export type LibraryInstructionPlan = { project?: ProjectId, harness?: HarnessId, };
export type LibraryInstructions = Record<symbol, never>;
export type LibraryInstructionsAdopt = { source: FileArg, harness: InstructionTarget, mode?: InstructionMode, archive_source?: boolean, digest?: Sha256, links_too?: boolean, };
export type LibraryInstructionsSet = { harness: InstructionTarget, text?: Text, mode?: InstructionMode, hash?: Sha256, };
export type LibraryPromptCreate = { harness: HarnessId, name: Line, scope: ProfileScope, from?: Line, };
/**
 * What Deckhand can do with a harness's skills, hooks, MCP servers and so on, and when a change counts.
 */
export type LibrarySupport = { kind: Line, can: Array<Line>, applies: Applies, managed_elsewhere: boolean, note?: Line, };
/**
 * `pinned`: the place keeps what the template is now. If not, it follows every later edit of it.
 */
export type LibraryTemplateApply = { template: TemplateId, place: TemplatePlace, pinned: boolean, preview?: boolean, };
/**
 * Whatever follows it keeps what it has, until `library.template_sync`: that writes into projects, and takes another
 * permission.
 */
export type LibraryTemplateSave = { name: Line, harness: HarnessId, template?: TemplateId, model?: Line, choices?: Array<ToolChoice>, created_from?: ProjectId, };
export type LibraryTemplateSync = { template: TemplateId, preview?: boolean, };
export type LibraryTemplateUnlink = { place: TemplatePlace, };
/**
 * One change with one undo: if one of the choices can't be made, none is. The defaults are made first, whatever
 * their place in the list, so that another place's choice is measured by the new one.
 */
export type LibraryToolActivate = { choices: [PlacedChoice, ...Array<PlacedChoice>], };
export type LibraryToolPolicy = { managed_only: Inherited, place: Place, };
/**
 * Without `place`: the default.
 */
export type LibraryTools = { place?: ToolPlace, harness?: HarnessId, model?: Line, kind?: Line, trace?: Line, compare?: boolean, };
/**
 * `as_of`: when the files were last read. There is none until they were once. `refreshing`: they are being read again, and this is how it
 * was before. `problem`: why not all of them could be read.
 */
export type LibraryView = { skills: Array<SkillRow>, profiles: Array<ProfileRow>, native: Array<NativeRow>, refreshing: boolean, as_of?: Wall, problem?: Line, };
/**
 * What it would take to allow what was refused: `setting` and every one in `also`, in this order, since a
 * preset sets the others anew.
 */
export type Lift = { setting: SettingRef, also: Array<SettingRef>, capability?: Capability, };
export type LimitUse = { percent: number, resets?: Wall, };
export type Line = string;
export type LineEnd = "lf" | "crlf";
export type LineKind = "entry" | "summary" | "preview" | "forgotten";
export type LineRange = { from: number, to: number, };
export type LinkRow = { link: HostPath, to: HostPath, };
export type LintReply = { problems: Array<Line>, };
export type ListedApp = { name: SomeLine, };
export type ListenAt = { "address": SocketAddress } | { "all_interfaces": Yes };
export type LoadedEvent = Record<symbol, never>;
export type LogLevel = "debug" | "info" | "warning" | "error";
/**
 * `nap`: the block that is summed up next, if one waits and the caller may do that.
 */
export type LogReply = { entry: EntryRef, nap?: NapTask, };
export type LogStream = "current" | "previous";
/**
 * Deckhand's own commands changed something in these folders: look again now.
 */
export type LookAgain = { paths: Array<HostPath>, };
export type LookChange = { "theme": ThemeSource } | { "layout": LayoutSource } | { "panel": PanelChoice } | { "emergency_reset": Yes };
export type Lost = Record<symbol, never>;
export type MachineConnect = { machine: MachineId, };
/**
 * The Deckhand of another machine, through the edge, which has checked its key.
 */
export type MachineHello = { machine: MachineId, name: Line, };
export type MachineId = string;
/**
 * A page that machine serves on its own 127.0.0.1.
 */
export type MachineOpenPage = { machine: MachineId, port: number, path?: Line, };
/**
 * `target`: a name from `~/.ssh/config`, or `user@host`.
 */
export type MachinePair = { target: Line, name?: Line, };
export type MachineRemove = { machine: MachineId, };
export type MachineRename = { machine: MachineId, name: Line, };
/**
 * Over SSH again, when nothing else reaches it.
 */
export type MachineRepair = { machine: MachineId, cancel?: boolean, };
/**
 * `tab`: where SSH asks for a password, or something else that only the user can say.
 */
export type MachineReply = { machine: MachineId, tab?: TabId, };
/**
 * Of another machine's words only what was cleaned. `core`: which run of its core is linked, for `conversation.resume_copy`.
 * `address`: as the user added it, and `said`: what `ssh` said when `problem` came up. Both only at this machine.
 * `can_update`: there is a newer Deckhand for it. `false`: this one didn't install the one there, so its user has to.
 */
export type MachineRow = { machine: MachineId, name: Line, state: MachineState, os: Line, arch: Line, version?: Line, problem?: Line, said?: Text, address?: Line, doing?: Line, core?: Line, can_update?: boolean, starts_at_login?: boolean, seen?: Wall, };
export type MachineSetEnabled = { on: boolean, };
export type MachineSetReachable = { on: boolean, };
export type MachineStart = { machine: MachineId, rows: Array<StartRow>, };
export type MachineState = "here" | "connecting" | "online" | "stale" | "reconnecting" | "offline" | "needs_login" | "needs_update" | "not_installed" | "refused" | "unsupported" | "updating";
export type MachineUpdate = { machine: MachineId, cancel?: boolean, };
export type MailId = `mail_${number}` | `mail_${number}@${string}`;
/**
 * `images`: how many pictures there are. `agent.inbox` has them.
 */
export type MailNews = { mail: MailId, from: Sender, text: Text, expects_reply: boolean, images?: Count, };
/**
 * `text` and `images`: only of the one that was asked for.
 */
export type MailRow = { mail: MailId, from: Sender, bytes: Count, state: MailState, expects_reply: boolean, text?: Text, images?: Array<ImageData>, expires?: Wall, };
export type MailState = "queued" | "awaiting_approval" | "delivered" | "read" | "answered" | "expired" | "cancelled" | "dropped";
export type ManagedOnly = { everywhere: boolean, here: Inherited, on: boolean, };
/**
 * `handler`: the name under which its worker has what this one does, so that several can share it. Without it, that is
 * its `id`.
 */
export type ManifestAction = { id: Line, title: Line, subtitle?: Line, shortcut?: Line, handler?: Line, };
/**
 * Which events its worker hears: one by its name, or each that begins like it if it ends with `*`. Without a list: every one
 * that it may read. What is the plugin's own (its actions, and the ends of what it ran) it hears in any case.
 */
export type ManifestEvent = { event: Line, };
export type ManifestLayout = { id: Line, title: Line, file: Line, };
export type ManifestLinkHandler = { id: Line, pattern: Line, action?: Line, pane?: Line, };
export type ManifestPane = { id: Line, title: Line, kind: PaneKind, entry?: Line, argv?: Array<string>, folder?: Line, placement?: Line, };
export type ManifestPanelOverride = { panel: Line, pane: Line, title: Line, description?: Line, };
export type ManifestTheme = { id: Line, title: Line, file: Line, };
/**
 * The dot of a tab, as it is drawn. One function in the core decides it. That of a session or a project is the strongest
 * of its tabs', in this order. (For what needs the user first, `view.attention` has the order.)
 *
 * `unseen` stays beside it, since an error or a question can be unseen, too.
 */
export type Mark = "waiting" | "error" | "unseen" | "question" | "working" | "exited" | "quiet";
/**
 * Lines of a task that runs, which its agent watches for. `more`: so many others there were.
 */
export type MatchedNews = { task: TaskRow, lines: Array<Line>, more?: Count, };
/**
 * Writes all notes and timelines down as Markdown, for a person to read: a file for each owner, in a folder where none of them is yet.
 * Nothing ever reads them again.
 */
export type MemoryExport = { folder: HostPath, };
/**
 * `files`: so many were written.
 */
export type MemoryExportReply = { files: Count, };
export type MemoryForget = { what: NoteOrEntry, };
/**
 * That block and all above it are summed up anew. No entry changes.
 */
export type MemoryForgetBlock = { block: BlockRef, };
/**
 * `open`: what `memory.open` takes.
 */
export type MemoryHit = { open: MemoryRef, kind: MemoryKind, title: Line, snippet: string, date: Wall, owner?: NoteOwner, owner_name?: Line, harness?: HarnessId, project?: ProjectId, turns?: number, failed_calls?: number, pinned?: boolean, locked?: boolean, };
/**
 * `Timelines`: their entries. A summary is never found, since the entries under it are.
 */
export type MemoryKind = "notes" | "chats" | "skills" | "timelines";
/**
 * Agents of each see the chats and notes of the other. One row for the two, in either order.
 */
export type MemoryLink = { project: ProjectId, other: ProjectId, };
/**
 * Each project's agents see the other's chats and notes.
 */
export type MemoryLinkProjects = { project: ProjectId, other: ProjectId, linked: boolean, };
export type MemoryLock = { note: NoteRef, locked: boolean, };
/**
 * One line of at most 280 bytes. Without `project`: the caller's own, and of the user and Atlas it is Atlas's.
 */
export type MemoryLog = { text: SomeText, project?: ProjectId, };
export type MemoryMove = { note: NoteRef, owner: NoteOwner, };
/**
 * `summary`: one line of at most 280 bytes, made from the two halves that the block was told with.
 */
export type MemoryNap = { block: BlockRef, summary: SomeText, };
/**
 * `error`: the exact error this answers. `pin`: at every start. `keep_both`: a similar one stays. Without `owner` it
 * is the caller's own project's, and never everyone's.
 */
export type MemoryNote = { text: SomeText, replace?: NoteRef, keep_both?: boolean, error?: Text, pin?: boolean, owner?: NoteOwner, };
export type MemoryOpen = { what: MemoryRef, tools?: boolean, after?: Line, };
/**
 * `what`: what this is. Of a chat, the turns that were really read, which can be fewer than were asked for: it says
 * them also when there was nothing in them.
 */
export type MemoryOpenReply = { what: MemoryRef, title: Line, text: string, date: Wall, note?: NoteRow, after?: Line, turns?: Array<TurnRow>, };
export type MemoryPin = { note: NoteRef, pinned: boolean, };
export type MemoryRebuild = { from_scratch?: boolean, };
export type MemoryRef = `note_${string}` | `skill_${string}` | `conv_${string}` | `tl_${string}.${number}#${string}`;
/**
 * Without words: what is newest first, and only chats unless `only` says otherwise. `errors`: only chats in which a call failed.
 */
export type MemorySearch = { words?: SomeLine, only?: MemoryKind, project?: ProjectId, since?: Wall, harness?: HarnessId, model?: Line, errors?: boolean, after?: Line, limit?: Positive, };
/**
 * `nowhere`: words that are in nothing that whoever asks may see. `indexed`: how much of everything was searched, in
 * thousandths, while the index is being built. `so_far`: the same in words. It has numbers only for who sees everything.
 */
export type MemorySearchReply = { hits: Array<MemoryHit>, nowhere?: Array<Line>, after?: Line, indexed?: number, so_far?: Line, };
export type MemorySetEnabled = { on: boolean, };
/**
 * How long chats stay in the index; 0 for no limit.
 */
export type MemorySetRetention = { days: number, };
/**
 * Without a query: the tables there are. `conversation`: only that one is looked at, however many newer ones there are.
 */
export type MemorySql = { query?: SomeText, conversation?: ConversationId, limit?: Positive, };
/**
 * At most one of these. `block`: its two halves, as they are now. `timeline`: that very one, like an older one of a project. `pending`:
 * which ones wait for a summary, of all that the caller may write to. Without any: as with `memory.log`.
 */
export type MemoryTimeline = { block?: BlockRef, timeline?: TimelineId, project?: ProjectId, pending?: boolean, };
/**
 * What `ledger.undo` does with a change of a note: it is as it was before that. What was forgotten comes back only so.
 */
export type MemoryUndo = { change: ChangeId, };
/**
 * What came after `since`, the last event that the client has, up to `to`: that is gone. They can be of two runs, and
 * then nobody knows how many it was. The views say how everything is.
 */
export type Missed = { since: EventPlace, to: EventPlace, };
export type ModelFact = { model: Line, provider?: Line, thinking?: Line, };
export type ModelSetting = { model?: Line, thinking?: Line, };
export type ModelSum = { tokens: Count, usd: number, };
export type ModelUsage = { model: Line, today: ModelSum, week: ModelSum, month: ModelSum, };
export type Modifier = "alt" | "control" | "meta" | "shift";
export type MouseButton = "left" | "middle" | "right";
export type NamedSetting = { name: SettingName, };
export type NapReply = { nap?: NapTask, };
export type NapTask = { block: BlockRef, halves: Array<TimelineLine>, };
export type NativeKind = "skill" | "agent_profile" | "instructions" | "mcp_server" | "plugin";
/**
 * What a harness keeps itself. `also`: harnesses that read the same one. `path`, and `links`, the other paths that lead
 * to it: only at this machine. `under_link`: so it can't be archived. `on`: of a plugin. `transport`: of an MCP server.
 */
export type NativeRow = { kind: NativeKind, name: Line, harness: HarnessId, in_deckhand: boolean, can_archive: boolean, path?: HostPath, description?: Line, account?: Line, is_link?: boolean, under_link?: boolean, can_remove?: boolean, also?: Array<HarnessId>, files?: Array<string>, links?: Array<HostPath>, format?: Line, project?: ProjectId, shadows?: boolean, tokens?: Count, on?: boolean, transport?: Line, };
/**
 * `drawer`: Atlas's.
 */
export type NavigationView = { left_open: boolean, right_open: boolean, left_width: number, right_width: number, drawer_width: number, drawer_pinned: boolean, sidebar: SidebarView, folded: Array<SidebarSection>, sort: { [key in SidebarSection]?: SortBy }, focus?: Line, filter?: SidebarFilter, panels?: Array<Line>, collapsed_panels?: Array<Line>, expanded?: Array<FileArg>, page?: DetailPage, plugin?: PluginId, service?: ServiceId, open?: Array<SessionId>, projects?: Array<ProjectId>, attention?: Array<SessionId>, waiting_filtered?: number, };
/**
 * How far an agent is with something it needs.
 */
export type NeedState = "open" | "queued" | "doing" | "by_hand";
export type NeedingYouReply = { session?: SessionId, tab?: TabId, };
/**
 * The user has to agree first. A client that may ask them has the token, and sends `confirm.accept`
 * with it. Then, or when they don't, `finished` follows. `may_cancel`: whether this client may say no, as in
 * `view::AskedToConfirm`.
 */
export type NeedsConfirmation = { ask: AskId, summary: Text, may_cancel: boolean, token?: AcceptToken, detail?: Text, };
/**
 * `waits_for`: what the user has to do, if it is known.
 */
export type NeedsUser = { ask: AskId, waits_for?: WaitsFor, };
/**
 * What becomes a project.
 */
export type NewProject = { "kind": "folder" } & FolderProject | { "kind": "dock" } & DockProject;
export type NewShell = { size?: StartSize, };
/**
 * `seq` counts up for each agent. It confirms what it was shown by the last one, and sees one twice
 * only with the same number. `quiet`: it begins no turn and ends no `wait` for something else. It goes along with the next one
 * that isn't, with the agent's next prompt, or with the answer to its next `wait`.
 */
export type News = { seq: Count, at: Wall, news: NewsItem, quiet?: boolean, };
/**
 * Something an agent is told, by `wait` or as a notice, never both.
 */
export type NewsItem = { "kind": "task" } & TaskNews | { "kind": "matched" } & MatchedNews | { "kind": "agent" } & AgentNews | { "kind": "reply" } & ReplyNews | { "kind": "mail" } & MailNews | { "kind": "answer" } & AnswerNews | { "kind": "action_item" } & ItemNews | { "kind": "time" } & TimeNews | { "kind": "stalled" } & StalledNews | { "kind": "watch" } & WatchNews | { "kind": "left_out" } & LeftOutNews;
export type NewsMessage = { news: Array<News>, };
/**
 * The agent was shown all news up to this one.
 */
export type NewsSeen = { seq: Count, };
export type NoAnswer = Record<symbol, never>;
export type NoPlanLimits = { paid_by: PaidBy, };
/**
 * Why nobody answers a question to another agent.
 */
export type NoReply = "expired" | "declined" | "gone" | "cancelled";
/**
 * Its tab is there again after a restart, and it starts when it is shown.
 */
export type NotStarted = Record<symbol, never>;
export type NoteId = `note_${string}` | `note_${string}@${string}`;
export type NoteOrEntry = `note_${string}#${string}` | `tl_${string}.${number}#${string}`;
/**
 * Whose a note is, and so who finds it.
 */
export type NoteOwner = { "kind": "everyone" } & OwnedByEveryone | { "kind": "project" } & OwnedByProject | { "kind": "folder" } & OwnedByFolder | { "kind": "unknown" } & OwnerUnknown;
export type NoteRef = `note_${string}#${string}`;
export type NoteReply = { note: NoteRef, owner: NoteOwner, change?: ChangeId, };
export type NoteRow = { note: NoteRef, text: Text, date: Wall, owner: NoteOwner, author: Caller, pinned: boolean, locked: boolean, owner_name?: Line, chats?: Array<ConversationId>, error?: Text, };
export type NothingMore = Record<symbol, never>;
export type NoticeClear = Record<symbol, never>;
export type NoticeId = `ntc_${number}` | `ntc_${number}@${string}`;
export type NoticeKind = "finished" | "waiting" | "error" | "exited" | "job" | "service" | "plugin" | "agent";
export type NoticeList = { limit?: Positive, after?: NoticeId, };
/**
 * Newest first, those that the caller is shown, and `unread` counts no others. `after`: there are older ones.
 */
export type NoticeListReply = { unread: Count, notices: Array<NoticeRow>, after?: NoticeId, };
export type NoticeMarkRead = { which: OrAll<NoticesOf>, };
/**
 * Everybody posts one of their own at most every 5 seconds: each plugin, each agent, and all scripts together. Without `kind`:
 * `finished`.
 */
export type NoticePost = { title: Line, summary?: Line, kind?: PostedKind, session?: SessionId, };
export type NoticePosted = { kind: NoticeKind, title: Line, summary?: Line, session?: SessionId, tab?: TabId, };
/**
 * `ended`: how the job did that it is about. `conversation`: to open it when its session isn't. `project`: where it
 * was, also when that session is gone; without one it was a chat. `harness`: of an agent that couldn't be started, so
 * that its settings can be opened. `by`: the plugin, agent or script that posted it. Without one it is Deckhand's own.
 */
export type NoticeRow = { notice: NoticeId, kind: NoticeKind, title: Line, at: Wall, read: boolean, by?: Caller, summary?: Line, session?: SessionId, conversation?: ConversationId, tab?: TabId, job?: JobId, ended?: JobEnd, service?: ServiceId, plugin?: PluginId, project?: ProjectId, harness?: HarnessId, };
/**
 * One of macOS's own, by its name.
 */
export type NoticeSound = "none" | "tink" | "glass" | "pop" | "ping" | "purr" | "hero" | "bottle" | "basso";
export type NoticesOf = { "notice": NoticeId } | { "session": SessionId };
/**
 * What is left out stays as it is.
 */
export type NotificationSettings = { finished?: NotifyBy, waiting?: NotifyBy, errors?: NotifyBy, jobs?: NotifyBy, dock_badge?: boolean, };
export type NotificationsView = { unread: Count, rows: Array<NoticeRow>, };
/**
 * A notice for a user who may look elsewhere, by the settings for its kind. `shown`: as a notification of the
 * system, `in_front` also while Deckhand is in front. Otherwise only its sound is played. A click leads to the tab, the
 * session or the job. `ask`, or `item` of `agent` with its `rev`: the only question that is open there, if it takes a
 * text, so that the user can reply in the notification itself (`ask.answer`, `action_item.answer`). A plugin's
 * notice never has one.
 */
export type Notify = { kind: NoticeKind, title: Line, body: Line, shown: boolean, in_front: boolean, sound: NoticeSound, session?: SessionId, tab?: TabId, job?: JobId, agent?: AgentId, ask?: AskId, item?: Line, rev?: Count, };
/**
 * How one kind of notice reaches the user. `sound`: while Deckhand isn't in front, and with `system` as `always`
 * also when it is. (Of a job that finished only the bell tells: the rest is up to the job's own `notify`.)
 */
export type NotifyBy = { bell: boolean, system: NotifyWhen, sound: NoticeSound, };
/**
 * When a notice is one of the system's, too.
 */
export type NotifyWhen = "never" | "background" | "always";
/**
 * Everything as it is now. An integration with a link says it first, each time the link is made: until then
 * nothing is claimed of its agent, since nobody knows what happened meanwhile.
 */
export type NowFact = { turn: boolean, running: Array<TaskBeganFact>, dialogs: Array<DialogOpenedFact>, };
/**
 * What of a harness changed since its agents started. Each is an offer of its own, and this is its name.
 */
export type OfferKind = "files" | "version" | "integration" | "extensions" | "tools";
/**
 * What is where the document's file should be.
 */
export type OnDisk = { "kind": "file" } & DiskHas | { "kind": "nothing" } & DiskHasNothing;
export type OneAgent = { agent: AgentRef, };
export type OneJob = { job: JobId, };
/**
 * `argv`: a program and what it is started with.
 */
export type OneOffApp = { argv: Array<string>, folder?: FileArg, };
export type OnePlugin = { plugin: PluginId, };
export type OneRole = { role: AgentRole, };
export type OneSession = { session: SessionId, };
export type OneSkill = { skill: SkillId, };
export type OneTab = { tab: TabId, };
export type OneView = { view: ViewName, };
/**
 * Only for the user at this machine's own window. A browser, another machine, an agent and a plugin are never told it.
 */
export type OnlyHere<T> = T;
export type OpenOutside = { url: WebAddress, };
/**
 * A project or a session that a run opened.
 */
export type OpenedByRun = { folder?: HostPath, project?: ProjectId, session?: SessionId, conversation?: ConversationId, };
/**
 * `tab`: the one it opened, if it opened one.
 */
export type OpenedReply = { tab?: TabId, };
/**
 * By the text a person reads, or by the value the page gives it.
 */
export type OptionLabel = { label: SomeText, };
export type OptionValue = { value: string, };
/**
 * This one, or all there are.
 */
export type OrAll<T> = T | Everything;
/**
 * How work ended. Done with warnings is done.
 */
export type Outcome = { "result": "done" } & Succeeded | { "result": "failed" } & Failed | { "result": "stopped" } & Stopped | { "result": "lost" } & Lost;
export type OwnedByAtlas = Record<symbol, never>;
export type OwnedByChats = Record<symbol, never>;
export type OwnedByEveryone = Record<symbol, never>;
export type OwnedByFolder = { folder: FileArg, };
export type OwnedByNobody = Record<symbol, never>;
export type OwnedByProject = { project: ProjectId, };
export type OwnerUnknown = Record<symbol, never>;
/**
 * What an action hit, and what the page did. `download` and `dialog` wait for the user.
 */
export type PageAfter = { url: string, navigated: boolean, loading: boolean, hit?: PageHit, download?: DownloadId, popup?: TabId, dialog?: string, clipboard_changed?: boolean, };
/**
 * What a page waits for the user to answer.
 */
export type PageAsks = { "asks": "dialog" } & PageDialog | { "asks": "permission" } & PagePermission | { "asks": "upload" } & AgentUpload;
/**
 * `ask`: each question gets one of its own, at random, from the window that has the page. The answer names it, so
 * that it never goes to a question that came after. `origin`: whose page asks.
 */
export type PageDialog = { ask: AskId, kind: DialogKind, message: Text, origin: Line, };
export type PageEvent = { "kind": "loaded" } & LoadedEvent | { "kind": "selector" } & SelectorEvent | { "kind": "text" } & TextEvent | { "kind": "url" } & UrlEvent;
export type PageFind = { text: Line, matches: number, active: number, };
export type PageHit = { role: string, name: string, tag: string, reference?: string, };
/**
 * What Deckhand keeps of what a page does.
 */
export type PageLog = "console" | "network";
/**
 * `after`: only if there is more now. `next`: from where to ask again later (`catalogue::GoesOn`).
 */
export type PageLogReply = { entries: Array<PageLogRow>, next: Count, recording: PageRecording, after?: Count, };
export type PageLogRow = { seq: Count, level: LogLevel, text: string, source?: string, };
export type PageNetworkReply = { entries: Array<PageRequestRow>, next: Count, recording: PageRecording, after?: Count, };
/**
 * `number`: of this report, for every tab of this window together: a later one has a higher one, and the core passes over
 * whatever isn't newer than what it has. After each welcome the window says all its open pages again, and may count anew.
 * `document`: which one is in the tab. Each that is loaded there has another number, and the same one keeps its own.
 */
export type PageNews = { tab: TabId, number: Count, document: Count, title: string, page: BrowserTab, };
export type PageOption = { "by": "label" } & OptionLabel | { "by": "value" } & OptionValue;
export type PagePermission = { ask: AskId, what: Array<Line>, origin: Line, };
/**
 * What a page says and asks for is only kept once somebody wants it, and for `seconds` after the last time.
 * `began_now`: so nothing from before is here.
 */
export type PageRecording = { on: boolean, began_now: boolean, seconds: number, };
/**
 * `failed`: why, and only if it did. What the server answered, `404` too, is a `status`.
 */
export type PageRequestRow = { seq: Count, method: string, url: string, kind: string, done: boolean, failed?: string, status?: number, mime?: string, };
export type PageState = "open" | "opening" | "waiting" | "unloaded" | "closed" | "crashed";
/**
 * What an account without a plan goes through.
 */
export type PaidBy = "api_key" | "bedrock" | "vertex" | "foundry" | "gateway" | "other";
export type PaneClose = { pane: PaneId, };
/**
 * What the new pane begins with.
 */
export type PaneContent = { "move": TabId } | { "shell": NewShell };
export type PaneEqualize = { session?: SessionId, };
export type PaneFocus = { pane?: PaneId, step?: PaneStep, };
export type PaneId = `pane_${number}` | `pane_${number}@${string}`;
export type PaneKind = "panel" | "terminal";
/**
 * A tree as a list, however deep it is: each node names the split it is in, and comes after it. Of the two in
 * a split the first comes first. `check` says whether it is one.
 */
export type PaneLayout = { nodes: Array<PaneNode>, focused: PaneId, zoomed?: PaneId, };
export type PaneLeaf = { pane: PaneId, tabs: Array<TabId>, within?: SplitId, active?: TabId, };
export type PaneNode = { "kind": "pane" } & PaneLeaf | { "kind": "split" } & PaneSplitNode;
export type PaneReply = { pane: PaneId, tab?: TabId, };
/**
 * The first side's share, in thousandths.
 */
export type PaneResize = { split: SplitId, per_mille: number, };
/**
 * The room of all panes of a session together, the lines between them too, as if none were zoomed: in points, not in
 * pixels of the screen. By it the core knows whether a pane can be split, and how large a new one will be.
 * `cell_w` and `cell_h`: a letter in a terminal. `around_w` and `around_h`: what a pane with a shell has beside its
 * terminal, like its tabs.
 */
export type PaneRoom = { width: number, height: number, cell_w: number, cell_h: number, around_w: number, around_h: number, };
export type PaneSize = { pane: PaneId, grid: Grid, };
export type PaneSplit = { direction: Direction, content: PaneContent, pane?: PaneId, focus?: boolean, };
/**
 * `per_mille`: the first one's share.
 */
export type PaneSplitNode = { split: SplitId, side_by_side: boolean, per_mille: number, within?: SplitId, };
export type PaneStep = "left" | "right" | "up" | "down" | "next" | "previous";
export type PaneZoom = { pane?: PaneId, zoom?: boolean, };
/**
 * `row` and `action`: by the ids the panel gave them. `rev`: of the panel that the user saw (`AgentPanel`). If what they pressed is
 * another by now, or isn't there any more, this is refused as `stale`. Without `action`: a click on a row that `opens`.
 */
export type PanelAction = { agent: AgentRef, panel: Line, rev: Count, row: Line, action?: Line, text?: Text, };
/**
 * `tab`: which one to show now.
 */
export type PanelActionReply = { tab?: TabId, };
export type PanelChip = { label: Line, tone?: Tone, };
export type PanelChoice = { panel: Line, source: PanelSource, };
/**
 * What a subagent's card shows when it is opened. The folders only at this machine.
 */
export type PanelDetails = { task?: Text, output?: Text, folder?: HostPath, worktree?: HostPath, exit?: Exit, skills?: Array<Line>, thinking?: Line, tokens_in?: Count, tokens_out?: Count, tokens_cached?: Count, context_used?: Count, context_window?: Count, };
export type PanelRemove = { panel: Line, };
/**
 * `copy`: what a click copies. `opens`: a click on it is an action, too. `group`: the row it folds away with.
 * `progress`: per cent. From `started` on a clock runs until `ended`.
 */
export type PanelRow = { id: Line, text: Line, title?: Line, subtitle?: Line, badge?: Line, tone?: Tone, indent?: number, heading?: boolean, collapsed?: boolean, group?: Line, copy?: Line, opens?: boolean, chips?: Array<PanelChip>, actions?: Array<PanelRowAction>, started?: Wall, ended?: Wall, progress?: number, progress_tone?: Tone, cost?: Line, details?: PanelDetails, };
export type PanelRowAction = { id: Line, label: Line, tone?: Tone, asks_first?: boolean, prompt?: Line, };
export type PanelRun = { plugin: PluginId, package: Sha256, generation: Count, pane: Line, };
export type PanelSet = { panel: Line, rows: Array<PanelRow>, title?: Line, };
export type PanelSource = { "kind": "shipped" } & ShippedLook | { "kind": "user" } & UserPanel | { "kind": "plugin" } & PluginPanel;
/**
 * The size of every pane on this client's screen, when it attaches and whenever one changes: by the
 * layout, the font or the screen's scale. All of them each time. It is a hint, never a permission. `room`: what they
 * share, on a client that lays panes out.
 */
export type Panes = { panes: Array<PaneSize>, room?: PaneRoom, };
export type Parked = { why: Quota, until?: Wall, };
export type PathProblem = { path: FileArg, why: Line, };
export type PathReply = { path: FileArg, };
/**
 * The one `finished` is on its way.
 */
export type Pending = Record<symbol, never>;
/**
 * `frame::SnapshotFormat`, in words.
 */
export type PictureFormat = "vt" | "ghostty";
export type PinConversation = { conversation: ConversationId, };
export type PinProject = { project: ProjectId, };
export type PinSession = { session: SessionId, };
export type Ping = { n: Count, };
/**
 * What can be pinned to the top of the left column, or hidden from it.
 */
export type Pinnable = { "kind": "project" } & PinProject | { "kind": "session" } & PinSession | { "kind": "conversation" } & PinConversation;
/**
 * Where a choice counts.
 */
export type Place = { "default": Yes } | { "project": ProjectId };
export type PlacedChoice = { tool: Line, set: Inherited, place: ToolPlace, };
/**
 * Where something runs. Always said, never assumed.
 */
export type Placement = "host" | { "sandbox": SandboxId };
export type PluginActionEvent = { plugin: PluginId, action: Line, args?: Json, session?: SessionId, project?: ProjectId, };
/**
 * What of Deckhand's a version adds to, as its manifest has it.
 */
export type PluginAdds = { actions: Array<ManifestAction>, events: Array<ManifestEvent>, panes: Array<ManifestPane>, link_handlers: Array<ManifestLinkHandler>, services: Array<ServiceSpec>, themes?: Array<ManifestTheme>, layouts?: Array<ManifestLayout>, panel_overrides?: Array<ManifestPanelOverride>, };
export type PluginAllowHideRows = { on: boolean, };
export type PluginApprove = { plugin: PluginId, package: Sha256, };
/**
 * As the user saw it: the plugin by its id on that machine, and the hash of its package. Another version needs
 * another yes.
 */
export type PluginApproveRemotePanel = { machine: MachineId, plugin: PluginId, package: Sha256, };
/**
 * `on`: the sessions it is shown in. The same `id` in one session and in all of them is two bars. `action`: the plugin's own
 * that a click runs; the bar of anybody else has none.
 */
export type PluginBar = { id: Line, text: Line, on: OrAll<OneSession>, tone?: Tone, action?: Line, };
/**
 * `on`: as it was set.
 */
export type PluginBarRemove = { bar: Line, on: OrAll<OneSession>, };
/**
 * **Whose a bar or a style is: the caller's.** Each plugin has its own, each agent has its own, and all scripts together have
 * theirs. Nobody changes or removes another's, whatever its `id`. An agent's go when the agent does.
 */
export type PluginBarSet = { bar: PluginBar, };
/**
 * A plugin's window code and declared resources, as the core approved them.
 */
export type PluginBundle = { plugin: PluginId, package: Sha256, generation: Count, local: boolean, capabilities: Array<PluginCapability>, files: Array<BundleFile>, manifest: PluginManifest, };
/**
 * Changes for this window link, starting from empty. Forget removals before accepting new generations.
 */
export type PluginBundles = { plugins: Array<PluginBundle>, removed: Array<PluginId>, };
/**
 * A plugin's action, with who asks: the machine it is on is in `plugin`, and the package that asks is
 * named by its hash. A window fills in both; the plugin's own code has no say in them. The core runs
 * it as that plugin, never as the user.
 * `generation` is mandatory from a local window. Other clients are ordinary callers, never a pane.
 */
export type PluginCall = { plugin: PluginId, package: Sha256, action: Line, args?: Json, session?: SessionId, generation?: Count, };
/**
 * What a plugin may do, once the user approved it.
 */
export type PluginCapability = "display" | "read_state" | "focus" | "send_text" | "run_process" | "file_write" | "network" | "harness_rules" | "exec" | "service" | "ui_override";
/**
 * Compares every plugin with what was approved.
 */
export type PluginCheck = Record<symbol, never>;
export type PluginDisable = { which: OrAll<OnePlugin>, };
/**
 * `warnings`: what of it couldn't be put away or written down. It is off either way.
 */
export type PluginDisableReply = { warnings: Array<Line>, };
/**
 * Without `timeout_ms`: ten minutes. The longest is a day.
 */
export type PluginExec = { command: ExecCommand, folder?: HostPath, stdin?: Text, env?: { [key in string]: string }, timeout_ms?: Count, };
export type PluginExecCancel = { exec: ExecId, };
export type PluginExecDone = { plugin: PluginId, status: ExecStatusReply, };
export type PluginExecStatus = { exec: ExecId, };
/**
 * A plugin's worker, over a link of its own. `package`: the hash of what the user approved. The core gave it both, through
 * its host (`plugin::HostSettings`).
 */
export type PluginHello = { token: Secret, package: Sha256, };
export type PluginId = string;
export type PluginList = Record<symbol, never>;
export type PluginListReply = { plugins: Array<PluginRow>, enabled: boolean, paused: boolean, };
export type PluginLook = { plugin: PluginId, package: Sha256, id: Line, };
/**
 * `plugin.toml`. A key that isn't here is refused.
 */
export type PluginManifest = { id: PluginId, version: Line, api: number, name: Line, capabilities: Array<PluginCapability>, description?: Line, icon?: Line, open?: Line, background?: boolean, actions?: Array<ManifestAction>, events?: Array<ManifestEvent>, panes?: Array<ManifestPane>, link_handlers?: Array<ManifestLinkHandler>, services?: Array<ServiceSpec>, themes?: Array<ManifestTheme>, layouts?: Array<ManifestLayout>, panel_overrides?: Array<ManifestPanelOverride>, };
export type PluginOpen = { plugin: PluginId, };
export type PluginOpenReply = { opened: PluginOpened, tab?: TabId, note?: Line, };
/**
 * What a click on a plugin did.
 */
export type PluginOpened = "details" | "action" | "page";
export type PluginPanel = { plugin: PluginId, package: Sha256, pane: Line, };
/**
 * Every plugin stops, and keeps its data.
 */
export type PluginPauseAll = { paused: boolean, };
/**
 * What it is meant to make better, by which number, and that number before it and now.
 */
export type PluginPromise = { claim: Line, metric: Line, before?: number, now?: number, };
/**
 * Without `timeout_ms`: half a minute. The longest is a minute.
 */
export type PluginPrompt = { question: Line, kind: PromptKind, placeholder?: Line, items?: Array<Line>, timeout_ms?: number, };
/**
 * `accepted`: otherwise the user closed it. Whoever couldn't be asked is a refusal: `no_window`, `busy`, `timeout`.
 */
export type PluginPromptAnswer = { accepted: boolean, value?: PromptLine, };
export type PluginPromptReply = { prompt: AskId, accepted: boolean, value?: PromptLine, };
/**
 * Files by their path in the package. It waits for the user's review.
 */
export type PluginPropose = { plugin: PluginId, files: { [key in string]: string }, why?: Line, instead_of?: Sha256, };
/**
 * An action that its manifest doesn't have. It is there for as long as its worker runs.
 */
export type PluginRegisterAction = { action: Line, title: Line, subtitle?: Line, };
export type PluginReload = { which: OrAll<OnePlugin>, };
/**
 * `why`: it waits for the user. `current`: the version there is, for `instead_of`. `group`: with others
 * changed under the same grant.
 */
export type PluginReply = { plugin: PluginId, package: Sha256, state: PluginState, why?: Line, current?: Sha256, grant?: GrantId, group?: ChangeId, };
/**
 * How a run of a plugin's own code ended. Whoever fails too often in a row is switched off: its token is gone then, and
 * its links end. The core counts, and nobody else. A run that went well begins that count anew. So a worker's host says it
 * of the first one after a load or a failure, and not of each.
 * Only the window supplies `panel`; a worker reports under its credential.
 */
export type PluginReport = { ended: PluginRunEnd, panel?: PanelRun, };
/**
 * Only a named action of the exact approved package travels as a plugin.
 */
export type PluginRequest = { id: RequestId, call: PluginCall, };
export type PluginRevert = { plugin: PluginId, restore_data?: boolean, };
/**
 * `went_back`: the version before is there again, and waits to be approved. Without one the plugin was only
 * switched off.
 */
export type PluginRevertReply = { plugin: PluginId, package: Sha256, state: PluginState, went_back: boolean, };
export type PluginRevokeRemotePanel = { package: Sha256, };
/**
 * `capabilities` and `adds`: of the approved version. `asks_for` and `would_add`: of the one that waits for the
 * user's review. `actions`: those that were registered while it ran.
 */
export type PluginRow = { plugin: PluginId, name: Line, version: Line, state: PluginState, package: Sha256, capabilities: Array<PluginCapability>, errors: number, generation?: Count, description?: Line, icon?: Line, open?: Line, approved?: Sha256, asks_for?: Array<PluginCapability>, adds?: PluginAdds, would_add?: PluginAdds, last_error?: Line, actions?: Array<ManifestAction>, can_revert?: boolean, by_agent?: boolean, archived?: boolean, promise?: PluginPromise, used?: PluginUse, };
export type PluginRun = "load" | "handler" | "panel";
export type PluginRunEnd = { "how": "well" } & WentWell | { "how": "failed" } & RunFailed;
export type PluginSetEnabled = { on: boolean, };
/**
 * What a plugin shows outside its own panel. Deckhand draws it.
 */
export type PluginShown = { bars: Array<PluginBar>, styles: Array<PluginStyle>, actions: Array<ManifestAction>, };
export type PluginState = "running" | "approved" | "waiting_for_review" | "changed" | "broken" | "disabled" | "quarantined" | "paused";
/**
 * The caller's own store. What `set` maps to `null` is removed. The answer has the values as they are after that: of the
 * keys in `get` and `set`, or of all if neither is there. A key without a value isn't in it.
 */
export type PluginStore = { set?: { [key in string]: StoredValue | null }, get?: Array<string>, };
export type PluginStyle = { on: StyledRow, color?: Line, icon?: Line, order?: number, hidden?: boolean, };
export type PluginStyleClear = { which: OrAll<TheseStyles>, };
export type PluginStyleSet = { style: PluginStyle, };
export type PluginUse = { runs: Count, errors: Count, ms: Count, first: Wall, last?: Wall, };
/**
 * A plugin as clients are shown it. Of its data only the keys that changed are sent. `shown`: outside its own
 * panel. `data`: what it stored.
 */
export type PluginView = { about: PluginRow, shown: PluginShown, data: { readonly [key in string]?: StoredValue }, };
export type PluginViewDelta = { about?: PluginRow, shown?: PluginShown, data?: { readonly [key in string]?: StoredValue | null }, };
/**
 * In pixels, from the left and the top of what is shown.
 */
export type Point = { x: number, y: number, };
/**
 * `at`: where the pointer was, in the page as it is on the screen.
 */
export type PointerReply = { page: PageAfter, at: Point, };
/**
 * Everything the user set. What holds in a project: `within`. `unread`: where nobody can read what they chose. `everywhere`
 * is `Policy::unread` then, and such a project isn't among `projects`.
 */
export type Policies = { everywhere: Policy, projects: Array<ProjectPolicy>, unread: Array<Place>, approvals: Array<StandingApproval>, next_approval: Count, };
/**
 * A role that isn't there may nothing.
 */
export type Policy = { level: Level, roles: { [key in AgentRole]?: RolePolicy }, scripts: ScriptPolicy, };
export type PolicyAct = { role: AgentRole, act: Act, decision: Decision, };
export type PolicyCapability = { role: AgentRole, capability: Capability, decision: Decision, };
/**
 * One change of what agents may do, at the place the command names.
 */
export type PolicyChange = { "kind": "preset" } & PolicyPreset | { "kind": "capability" } & PolicyCapability | { "kind": "act" } & PolicyAct | { "kind": "control" } & PolicyControl | { "kind": "reach" } & PolicyReach | { "kind": "script" } & PolicyScript | { "kind": "follow" } & PolicyFollow;
export type PolicyControl = { role: AgentRole, control: Control, };
/**
 * The project follows what holds everywhere again.
 */
export type PolicyFollow = Record<symbol, never>;
/**
 * Everything that it covers is as the preset has it, whatever was set before. `role`: only what this role has. The
 * level is one for the place, and stays. Without it: every role, the scripts and the level.
 */
export type PolicyPreset = { preset: Level, role?: AgentRole, };
export type PolicyReach = { role: AgentRole, reach: Reach, };
/**
 * Scripts belong to no project.
 */
export type PolicyScript = { act: Act, decision: Decision, };
export type PolicySet = { change: PolicyChange, place: Place, };
/**
 * What holds where no project chose otherwise. `names`: what to call what each role has. The level holds beside that,
 * and can be another. `unread`: where this Deckhand can't read what the user chose, since a newer one wrote it. Until
 * they choose anew there, every agent asks before everything. `set`: each single choice.
 */
export type PolicyView = { level: Level, names: { [key in AgentRole]?: Preset }, within: Array<PolicyWithin>, unread: Array<Place>, set?: OnlyHere<Policies>, };
/**
 * What it comes to in a project that chose otherwise.
 */
export type PolicyWithin = { project: ProjectId, level: Level, names: { [key in AgentRole]?: Preset }, policy?: OnlyHere<Policy>, };
export type Pong = { n: Count, };
/**
 * `background`: it was asked to open behind, with ⌘. `pane`: where the link was dropped.
 */
export type PopupNews = { opener: TabId, url: string, background?: boolean, pane?: PaneId, };
export type PopupReply = { tab?: TabId, };
export type Positive = number;
/**
 * Those that a plugin, an agent or a script can post. The others say what Deckhand itself has seen.
 */
export type PostedKind = "finished" | "waiting" | "error";
/**
 * What is there now, for a caller that saw something older.
 */
export type PresentDetail = { text: Text, };
/**
 * What to call what a role has now: `Custom`, once something of it was changed.
 */
export type Preset = "strict" | "balanced" | "free" | "custom";
/**
 * `pressed`: how many of the chords.
 */
export type PressReply = { page: PageAfter, pressed: number, };
export type ProfileEverywhere = Record<symbol, never>;
/**
 * `harnesses`, `projects`: whose agents can start it, and where. `tools`: `all` is whatever its harness gives it. In
 * what the core sends, one of these three that isn't there is `all`. An empty list of the others is none. `may_start_agents`: one that
 * an agent starts may start others itself. Without it, it can't.
 */
export type ProfileFields = { description?: Line, mode?: Line, model?: Line, thinking?: Line, fallback_models?: Array<Line>, other_provider?: boolean, tools?: OrAll<TheseTools>, without_tools?: Array<Line>, skills?: Array<SkillId>, mcp_servers?: Array<Line>, harnesses?: OrAll<TheseHarnesses>, projects?: OrAll<ThesePlaces>, background?: boolean, timeout_ms?: Count, may_start_agents?: boolean, };
export type ProfileInProject = { project: ProjectId, };
export type ProfileReply = { role: Line, path: HostPath, hash?: Sha256, change?: ChangeId, };
/**
 * `text`: of the whole file, so with the lines of its head that aren't among `fields`. `path`: only at this machine.
 * `problems`: what in it can't be read. If that is where it is offered, it is offered to nobody; if it is its mode, it only reads.
 */
export type ProfileRow = { role: Line, scope: ProfileScope, builtin: boolean, customized: boolean, read_only: boolean, fields: ProfileFields, tokens: Count, problems: Array<Line>, path?: HostPath, title?: Line, archived?: Wall, hash?: Sha256, text?: Text, default_text?: Text, shadowed_by?: Array<Shadow>, };
export type ProfileScope = { "kind": "everywhere" } & ProfileEverywhere | { "kind": "project" } & ProfileInProject;
export type ProfileTemplate = { template: Line, title: Line, fields: ProfileFields, };
/**
 * The CLI and scripts, for whoever the token was made for: an agent, a job, or the user's own scripts.
 */
export type ProgramHello = { token: Secret, };
export type ProjectAdd = { what: NewProject, };
/**
 * Of these, or of all, those whose folder is gone.
 */
export type ProjectForgetMissing = { which: OrAll<TheseProjects>, };
export type ProjectId = `prj_${number}` | `prj_${number}@${string}`;
/**
 * Where a project chose otherwise: the changes, in order, on top of what holds everywhere.
 */
export type ProjectPolicy = { project: ProjectId, changes: Array<PolicyChange>, };
export type ProjectRename = { project: ProjectId, name: Line, };
export type ProjectReply = { project: ProjectId, };
export type ProjectRescan = Record<symbol, never>;
/**
 * `repository`: its folder is one of git's. `group`: the folders between the one it is listed under and its own,
 * with `/`. `pinned`: its place among the pinned ones, from 0. `elsewhere`: projects of the same folder name on machines
 * that are online, for a new session or a copy of a conversation. `launch_revision`: of one on another machine, for
 * `agent.start`: which run of its core and which folder it was shown for.
 */
export type ProjectRow = { project: ProjectId, name: Line, folder: FileArg, repository: boolean, mark: Mark, unseen: boolean, missing: boolean, temporary: boolean, hidden: boolean, pinned?: number, parent?: ProjectId, group?: Line, branch?: Line, used?: Wall, created?: Wall, dock?: DockId, linked?: Array<ProjectId>, elsewhere?: Array<ProjectId>, launch_revision?: Line, };
export type ProjectSelect = { project: ProjectId, };
/**
 * Where a project chose otherwise.
 */
export type ProjectStart = { project: ProjectId, rows: Array<StartRow>, };
export type PromptKind = "text" | "confirm" | "choice";
export type PromptLine = string;
export type PromptReply = { path: HostPath, change?: ChangeId, proposal?: ProposalId, };
/**
 * `title`: how the prompt begins, at most 64 bytes and without what is secret in it.
 */
export type PromptSubmitted = { agent: AgentId, harness: HarnessId, tab?: TabId, session?: SessionId, title?: Line, };
/**
 * `scope`: all of it, instead of the one it was proposed with. Without it, that one.
 */
export type ProposalApprove = { proposal: ProposalId, scope?: OrAll<ToolScope>, };
export type ProposalDismiss = { proposal: ProposalId, remember?: boolean, reason?: Line, };
export type ProposalId = `prop_${string}` | `prop_${string}@${string}`;
export type ProposalList = { limit?: Positive, };
export type ProposalRejected = Record<symbol, never>;
export type ProposalReply = { proposal: ProposalId, change?: ChangeId, rejection?: RejectionId, warning?: Line, };
export type ProposalRestore = { rejection: RejectionId, };
/**
 * `target`: what it changes, a file by its name. `command`: what approving it runs, if that is a command.
 */
export type ProposalRow = { proposal: ProposalId, kind: Line, summary: Line, at: Wall, scope: OrAll<ToolScope>, why?: Line, preview?: Text, target?: Line, command?: (CommandName | (string & {})), sessions?: number, similar_to?: ProposalId, conflict?: Line, room?: Line, locked?: boolean, conversation?: ConversationId, agent?: AgentId, plugin?: PluginId, };
export type ProposalsReply = { proposals: Array<ProposalRow>, };
/**
 * The newest protocol a side speaks and the oldest it still understands.
 */
export type Protocol = { speaks: number, accepts: number, };
export type Quit = { stop_sessions?: boolean, unsaved?: Array<DocDecision>, };
export type Quota = { harness: HarnessId, account?: Line, };
export type QuotaDetail = { harness: HarnessId, account?: Line, resets_at?: Wall, };
export type QuotaFact = { resets?: Wall, account?: Line, };
/**
 * How far an agent reaches. In order: each includes those before it.
 */
export type Reach = "own_session" | "same_project" | "linked_projects" | "all_local" | "paired_machines";
export type ReadMode = "text" | "outline" | "html";
/**
 * Every answer up to this serial arrived, none is missing, and they needn't be kept.
 */
export type Received = { serial: Count, };
/**
 * `name`: what to call it, since a browser is given no path.
 */
export type RecentFolder = { folder: FileArg, name: Line, missing: boolean, };
export type RecipeId = `recipe_${string}` | `recipe_${string}@${string}`;
export type RecipeReply = { recipe: RecipeId, };
export type RecipeRow = { recipe: RecipeId, name: Line, resources: Array<DockResource>, description?: Line, tools?: Array<ToolChoice>, };
export type RecoverAction = "restore" | "discard" | "compare";
/**
 * `diverged`: the file isn't what the text was made from any more. `drawn`: it is one of the window's own
 * panels, which isn't used before it is saved.
 */
export type RecoverableRow = { path: FileArg, rev: Count, at: Wall, bytes: Count, diverged: boolean, missing: boolean, drawn: boolean, };
export type Recovery = "kept" | "sensitive" | "too_large" | "read_only" | "no_room";
export type Rect = { x: number, y: number, w: number, h: number, };
/**
 * A refusal: the code, a sentence, and the setting that would lift it. A code that a setting can lift can't be made without
 * naming it, and no other can name one. Only somebody who may not hear more is told such a code by itself (`only_code`).
 * Whoever reads one always gets the code and the sentence: a setting or a detail of a later build is left out. It is never
 * large: a longer sentence or detail is cut (`limits::REFUSAL_BYTES_MAX`), whoever makes it and whoever sent it.
 */
export type Refusal = { code: ErrorCode, message: string, lift?: Lift, detail?: Detail, };
/**
 * Why the core ends this link: the last message on it, instead of a welcome or at any time later.
 */
export type Refused = { protocol: Protocol, refusal: Refusal, };
export type RefusedRequest = { command: (CommandName | (string & {})), refusal: Refusal, };
export type RejectedReply = { rejected: Array<RejectedRow>, };
export type RejectedRow = { rejection: RejectionId, target: Line, summary: Line, at: Wall, reason?: Line, };
export type RejectionId = `rej_${string}` | `rej_${string}@${string}`;
export type ReloadSettings = Record<symbol, never>;
/**
 * The user reviewed a plugin of another machine: its panel may be drawn here, for that machine's
 * plugin. Nothing of it runs here, and the same package installed here still needs its own approval.
 */
export type RemoteUiApproved = { package: Sha256, machine: MachineId, plugin: PluginId, at: Wall, };
export type Removing = "checking" | "removing";
/**
 * A reply with the name of its command, for one that travels inside something else: so it is read as
 * what it is, and its ids are seen like those of any other answer.
 */
export type Replied = { "command": "state.get", "reply": StateGetReply } | { "command": "help", "reply": HelpReply } | { "command": "project.add", "reply": ProjectReply } | { "command": "project.select", "reply": Done } | { "command": "project.rename", "reply": Done } | { "command": "project.forget_missing", "reply": CountReply } | { "command": "project.rescan", "reply": Done } | { "command": "workspace.open", "reply": SessionReply } | { "command": "workspace.forget", "reply": Done } | { "command": "folder.set", "reply": Done } | { "command": "worktree.list", "reply": WorktreeListReply } | { "command": "worktree.remove", "reply": Done } | { "command": "worktree.session", "reply": SessionReply } | { "command": "session.open", "reply": SessionReply } | { "command": "session.focus", "reply": Done } | { "command": "session.show_none", "reply": Done } | { "command": "session.next_needing_you", "reply": NeedingYouReply } | { "command": "session.close", "reply": Done } | { "command": "session.hide", "reply": Done } | { "command": "session.pin", "reply": Done } | { "command": "session.mark_unread", "reply": Done } | { "command": "session.mark_all_read", "reply": CountReply } | { "command": "conversation.search", "reply": ConversationSearchReply } | { "command": "conversation.info", "reply": ConversationInfoReply } | { "command": "conversation.rename", "reply": Done } | { "command": "conversation.resume_copy", "reply": SessionReply } | { "command": "conversation.receive_copy", "reply": ConversationReceiveCopyReply } | { "command": "shell.open", "reply": TabReply } | { "command": "tab.close", "reply": Done } | { "command": "tab.focus", "reply": Done } | { "command": "tab.keep", "reply": Done } | { "command": "tab.move", "reply": Done } | { "command": "pane.split", "reply": PaneReply } | { "command": "pane.close", "reply": Done } | { "command": "pane.focus", "reply": Done } | { "command": "pane.resize", "reply": Done } | { "command": "pane.equalize", "reply": Done } | { "command": "pane.zoom", "reply": Done } | { "command": "terminal.copy_selection", "reply": Done } | { "command": "terminal.open_link", "reply": Done } | { "command": "terminal.send_text", "reply": Done } | { "command": "view.focus", "reply": Done } | { "command": "view.layout", "reply": Done } | { "command": "view.panel", "reply": Done } | { "command": "view.panel_collapse", "reply": Done } | { "command": "view.sidebar", "reply": Done } | { "command": "view.fold", "reply": Done } | { "command": "view.expand_row", "reply": Done } | { "command": "view.sort", "reply": Done } | { "command": "view.filter", "reply": Done } | { "command": "view.left_tab", "reply": Done } | { "command": "view.page_detail", "reply": Done } | { "command": "view.job_form", "reply": Done } | { "command": "atlas.show", "reply": Done } | { "command": "atlas.start", "reply": SessionReply } | { "command": "atlas.pick_model", "reply": Done } | { "command": "atlas.set_model", "reply": Done } | { "command": "atlas.set_name", "reply": Done } | { "command": "atlas.overview", "reply": AtlasOverviewReply } | { "command": "atlas.draft", "reply": AtlasDraftReply } | { "command": "notice.list", "reply": NoticeListReply } | { "command": "notice.mark_read", "reply": Done } | { "command": "notice.clear", "reply": Done } | { "command": "notice.post", "reply": Done } | { "command": "confirm.accept", "reply": Done } | { "command": "confirm.cancel", "reply": Done } | { "command": "ask.answer", "reply": Done } | { "command": "request.cancel", "reply": Done } | { "command": "request.outcome", "reply": RequestOutcomeReply } | { "command": "setting.set", "reply": Done } | { "command": "ui.look.set", "reply": Done } | { "command": "policy.set", "reply": Done } | { "command": "standing_approval.add", "reply": Done } | { "command": "standing_approval.revoke", "reply": Done } | { "command": "setup.open", "reply": Done } | { "command": "setup.refresh_shell_env", "reply": Done } | { "command": "quit", "reply": Done } | { "command": "token.copy_control", "reply": Done } | { "command": "update.check", "reply": Done } | { "command": "update.skip", "reply": Done } | { "command": "update.later", "reply": Done } | { "command": "update.download", "reply": Done } | { "command": "update.install", "reply": Done } | { "command": "update.set_check", "reply": Done } | { "command": "holder.replace", "reply": Done } | { "command": "holder.recover", "reply": Done } | { "command": "holder.restart", "reply": Done } | { "command": "usage.refresh", "reply": UsageReply } | { "command": "usage.set_sources", "reply": Done } | { "command": "web.set_access", "reply": Done } | { "command": "web.set_listen", "reply": Done } | { "command": "web.pair", "reply": WebPairReply } | { "command": "web.devices", "reply": WebDevicesReply } | { "command": "web.revoke", "reply": Done } | { "command": "machine.set_enabled", "reply": Done } | { "command": "machine.set_reachable", "reply": Done } | { "command": "machine.pair", "reply": MachineReply } | { "command": "machine.update", "reply": Done } | { "command": "machine.repair", "reply": Done } | { "command": "machine.remove", "reply": Done } | { "command": "machine.rename", "reply": Done } | { "command": "machine.connect", "reply": Done } | { "command": "machine.open_page", "reply": TabReply } | { "command": "agent.start", "reply": AgentStarted } | { "command": "agent.resume", "reply": AgentStarted } | { "command": "agent.stop", "reply": Done } | { "command": "agent.interrupt", "reply": Done } | { "command": "agent.restart", "reply": AgentSetReply } | { "command": "agent.reload", "reply": AgentSetReply } | { "command": "agent.reload_later", "reply": Done } | { "command": "agent.dismiss_banner", "reply": Done } | { "command": "agent.send", "reply": AgentSendReply } | { "command": "agent.reply", "reply": Done } | { "command": "agent.status", "reply": AgentStatusReply } | { "command": "agent.list", "reply": AgentListReply } | { "command": "agent.watch", "reply": WatchReply } | { "command": "agent.unwatch", "reply": WatchReply } | { "command": "agent.inbox", "reply": AgentInboxReply } | { "command": "agent.mail_approve", "reply": Done } | { "command": "agent.mail_cancel", "reply": Done } | { "command": "agent.mail_drop", "reply": Done } | { "command": "agent.mute", "reply": Done } | { "command": "agent.held", "reply": Done } | { "command": "wait", "reply": WaitReply } | { "command": "ask_user", "reply": AskUserReply } | { "command": "agent.account.add", "reply": AccountReply } | { "command": "agent.account.remove", "reply": Done } | { "command": "agent.account.rename", "reply": Done } | { "command": "agent.account.set_default", "reply": Done } | { "command": "agent.install", "reply": OpenedReply } | { "command": "agent.configure", "reply": ChangeReply } | { "command": "agent.configure_reset", "reply": ChangeReply } | { "command": "agent.extension", "reply": Done } | { "command": "agent.capabilities", "reply": AgentCapabilitiesReply } | { "command": "agent.rule.list", "reply": AgentRuleListReply } | { "command": "agent.rule.set", "reply": AgentRuleReply } | { "command": "agent.rule.approve", "reply": Done } | { "command": "agent.rule.reject", "reply": Done } | { "command": "agent.rule.remove", "reply": Done } | { "command": "agent.report", "reply": ReportReply } | { "command": "panel.set", "reply": Done } | { "command": "panel.remove", "reply": Done } | { "command": "panel.action", "reply": PanelActionReply } | { "command": "action_item.set", "reply": Done } | { "command": "action_item.withdraw", "reply": Done } | { "command": "action_item.list", "reply": ActionItemListReply } | { "command": "action_item.answer", "reply": Done } | { "command": "comment.add", "reply": CommentReply } | { "command": "comment.edit", "reply": Done } | { "command": "comment.delete", "reply": Done } | { "command": "comment.resolve", "reply": Done } | { "command": "comment.clear", "reply": Done } | { "command": "comment.send", "reply": Done } | { "command": "comment.keep", "reply": Done } | { "command": "comment.list", "reply": CommentListReply } | { "command": "comment.take", "reply": CommentTakeReply } | { "command": "file.list", "reply": FileListReply } | { "command": "file.find", "reply": FileFindReply } | { "command": "file.search", "reply": Done } | { "command": "file.create", "reply": PathReply } | { "command": "file.create_folder", "reply": PathReply } | { "command": "file.move", "reply": PathReply } | { "command": "file.copy", "reply": FileCopyReply } | { "command": "file.trash", "reply": FileTrashReply } | { "command": "file.restore", "reply": PathReply } | { "command": "file.reveal_outside", "reply": Done } | { "command": "file.copy_path", "reply": TextReply } | { "command": "file.open", "reply": TabReply } | { "command": "file.show", "reply": FileShowReply } | { "command": "file_tree.expand", "reply": Done } | { "command": "file_tree.collapse_all", "reply": Done } | { "command": "file_tree.reveal", "reply": Done } | { "command": "file_tree.set_root", "reply": Done } | { "command": "file_tree.filter", "reply": Done } | { "command": "file_tree.hide_ignored", "reply": Done } | { "command": "file_tree.page", "reply": Done } | { "command": "doc.open", "reply": DocOpenReply } | { "command": "doc.edit", "reply": DocEditReply } | { "command": "doc.save", "reply": DocSaveReply } | { "command": "doc.reload", "reply": DocRevReply } | { "command": "doc.keep", "reply": Done } | { "command": "doc.compare", "reply": DocCompareReply } | { "command": "doc.undo", "reply": DocRevReply } | { "command": "doc.redo", "reply": DocRevReply } | { "command": "doc.close", "reply": DocCloseReply } | { "command": "doc.recover", "reply": DocRecoverReply } | { "command": "doc.image", "reply": DocImageReply } | { "command": "doc.state", "reply": DocStateReply } | { "command": "doc.goto", "reply": Done } | { "command": "doc.wrap", "reply": Done } | { "command": "doc.open_markdown", "reply": TabReply } | { "command": "doc.view_source", "reply": Done } | { "command": "doc.scroll", "reply": Done } | { "command": "doc.follow_link", "reply": OpenedReply } | { "command": "changes.open", "reply": TabReply } | { "command": "changes.list", "reply": ChangesListReply } | { "command": "changes.select", "reply": Done } | { "command": "changes.stage", "reply": Done } | { "command": "changes.unstage", "reply": Done } | { "command": "changes.discard", "reply": Done } | { "command": "changes.commit", "reply": Done } | { "command": "changes.diff_file", "reply": TabReply } | { "command": "dock.create", "reply": DockReply } | { "command": "dock.list", "reply": DockListReply } | { "command": "dock.add_resource", "reply": DockReply } | { "command": "dock.remove_resource", "reply": DockReply } | { "command": "dock.recipe_save", "reply": RecipeReply } | { "command": "dock.recipe_delete", "reply": Done } | { "command": "browser.open", "reply": TabReply } | { "command": "browser.navigate", "reply": Done } | { "command": "browser.back", "reply": Done } | { "command": "browser.forward", "reply": Done } | { "command": "browser.reload", "reply": Done } | { "command": "browser.stop", "reply": Done } | { "command": "browser.tabs", "reply": BrowserTabsReply } | { "command": "browser.read", "reply": BrowserReadReply } | { "command": "browser.screenshot", "reply": ScreenshotReply } | { "command": "browser.wait", "reply": BrowserWaitReply } | { "command": "browser.console", "reply": PageLogReply } | { "command": "browser.network", "reply": PageNetworkReply } | { "command": "browser.click", "reply": PointerReply } | { "command": "browser.hover", "reply": PointerReply } | { "command": "browser.type", "reply": TypeReply } | { "command": "browser.press", "reply": PressReply } | { "command": "browser.scroll", "reply": ScrollReply } | { "command": "browser.select", "reply": SelectReply } | { "command": "browser.upload", "reply": UploadReply } | { "command": "browser.zoom", "reply": Done } | { "command": "browser.find", "reply": Done } | { "command": "browser.find_close", "reply": Done } | { "command": "browser.edit", "reply": Done } | { "command": "browser.devtools", "reply": Done } | { "command": "browser.open_outside", "reply": Done } | { "command": "browser.download", "reply": Done } | { "command": "browser.answer_dialog", "reply": Done } | { "command": "browser.answer_permission", "reply": Done } | { "command": "browser.answer_popup", "reply": PopupReply } | { "command": "browser.answer_upload", "reply": Done } | { "command": "browser.stop_agent", "reply": Done } | { "command": "browser.take_over", "reply": Done } | { "command": "app.open", "reply": TabReply } | { "command": "app.list", "reply": AppListReply } | { "command": "app.restart", "reply": Done } | { "command": "app.input", "reply": CountReply } | { "command": "app.events", "reply": AppEventsReply } | { "command": "app.call", "reply": AppCallReply } | { "command": "app.screenshot", "reply": AppScreenshotReply } | { "command": "app.inspect", "reply": Done } | { "command": "memory.search", "reply": MemorySearchReply } | { "command": "memory.open", "reply": MemoryOpenReply } | { "command": "memory.note", "reply": NoteReply } | { "command": "memory.forget", "reply": ForgetReply } | { "command": "memory.log", "reply": LogReply } | { "command": "memory.timeline", "reply": TimelineReply } | { "command": "memory.nap", "reply": NapReply } | { "command": "memory.forget_block", "reply": ForgetBlockReply } | { "command": "memory.pin", "reply": NoteReply } | { "command": "memory.lock", "reply": NoteReply } | { "command": "memory.move", "reply": NoteReply } | { "command": "memory.undo", "reply": Done } | { "command": "memory.sql", "reply": SqlReply } | { "command": "memory.export", "reply": MemoryExportReply } | { "command": "memory.rebuild", "reply": Done } | { "command": "memory.set_enabled", "reply": Done } | { "command": "memory.set_retention", "reply": Done } | { "command": "memory.link_projects", "reply": Done } | { "command": "skill.list", "reply": SkillListReply } | { "command": "skill.write", "reply": SkillReply } | { "command": "skill.lint", "reply": LintReply } | { "command": "skill.graduate", "reply": SkillReply } | { "command": "skill.scope", "reply": SkillReply } | { "command": "skill.trust", "reply": SkillsTrusted } | { "command": "skill.verify", "reply": SkillVerifyReply } | { "command": "skill.remove", "reply": AdoptReply } | { "command": "skill.purge", "reply": Done } | { "command": "skill.record_use", "reply": Done } | { "command": "skill.adopt", "reply": AdoptReply } | { "command": "agent.profile.list", "reply": AgentProfileListReply } | { "command": "agent.profile.set", "reply": ProfileReply } | { "command": "agent.profile.create", "reply": ProfileReply } | { "command": "agent.profile.clone", "reply": ProfileReply } | { "command": "agent.profile.remove", "reply": ProfileReply } | { "command": "agent.profile.archive", "reply": ProfileReply } | { "command": "agent.profile.purge", "reply": Done } | { "command": "agent.profile.adopt", "reply": AdoptReply } | { "command": "library.instructions", "reply": InstructionsReply } | { "command": "library.instructions_set", "reply": InstructionReply } | { "command": "library.instructions_adopt", "reply": AdoptReply } | { "command": "library.instruction_plan", "reply": InstructionPlanReply } | { "command": "library.instruction_apply", "reply": InstructionPlanReply } | { "command": "library.tools", "reply": ToolsReply } | { "command": "library.tool_activate", "reply": ChangeReply } | { "command": "library.tool_policy", "reply": ChangeReply } | { "command": "library.prompt_create", "reply": PromptReply } | { "command": "library.template_save", "reply": TemplateReply } | { "command": "library.template_apply", "reply": TemplateReply } | { "command": "library.template_sync", "reply": TemplateReply } | { "command": "library.template_unlink", "reply": ChangeReply } | { "command": "library.adoptions", "reply": AdoptionsReply } | { "command": "library.adoption_restore", "reply": Done } | { "command": "library.adoption_purge", "reply": Done } | { "command": "ledger.list", "reply": LedgerReply } | { "command": "ledger.check", "reply": LedgerCheckReply } | { "command": "ledger.record", "reply": ChangeReply } | { "command": "ledger.undo", "reply": UndoReply } | { "command": "proposal.list", "reply": ProposalsReply } | { "command": "proposal.approve", "reply": ProposalReply } | { "command": "proposal.dismiss", "reply": ProposalReply } | { "command": "proposal.rejected", "reply": RejectedReply } | { "command": "proposal.restore", "reply": Done } | { "command": "grant.create", "reply": GrantReply } | { "command": "grant.list", "reply": GrantsReply } | { "command": "grant.pause", "reply": Done } | { "command": "grant.resume", "reply": Done } | { "command": "grant.revoke", "reply": Done } | { "command": "grant.narrow", "reply": Done } | { "command": "grant.undo_group", "reply": UndoReply } | { "command": "job.list", "reply": JobListReply } | { "command": "job.runs", "reply": JobRunsReply } | { "command": "job.report", "reply": JobReportReply } | { "command": "job.follow_up", "reply": Done } | { "command": "job.run", "reply": JobReply } | { "command": "job.stop", "reply": CountReply } | { "command": "job.pause", "reply": Done } | { "command": "job.resume", "reply": Done } | { "command": "job.save", "reply": JobReply } | { "command": "job.create", "reply": JobReply } | { "command": "job.mark_read", "reply": Done } | { "command": "job.set_enabled", "reply": Done } | { "command": "job.trash", "reply": Done } | { "command": "job.set_owner", "reply": Done } | { "command": "job.open", "reply": OpenedReply } | { "command": "job.set_pi_path", "reply": Done } | { "command": "job.set_limits", "reply": Done } | { "command": "service.list", "reply": ServiceListReply } | { "command": "service.logs", "reply": ServiceLogsReply } | { "command": "service.start", "reply": ServiceStateReply } | { "command": "service.stop", "reply": ServiceStateReply } | { "command": "service.restart", "reply": ServiceStateReply } | { "command": "service.save", "reply": ServiceReply } | { "command": "service.delete", "reply": Done } | { "command": "plugin.list", "reply": PluginListReply } | { "command": "plugin.check", "reply": PluginListReply } | { "command": "plugin.reload", "reply": PluginListReply } | { "command": "plugin.propose", "reply": PluginReply } | { "command": "plugin.approve", "reply": PluginReply } | { "command": "plugin.approve_remote_panel", "reply": Done } | { "command": "plugin.revoke_remote_panel", "reply": Done } | { "command": "plugin.disable", "reply": PluginDisableReply } | { "command": "plugin.revert", "reply": PluginRevertReply } | { "command": "plugin.open", "reply": PluginOpenReply } | { "command": "plugin.set_enabled", "reply": Done } | { "command": "plugin.pause_all", "reply": Done } | { "command": "plugin.allow_hide_rows", "reply": Done } | { "command": "plugin.action", "reply": Done } | { "command": "plugin.register_action", "reply": Done } | { "command": "plugin.report", "reply": Done } | { "command": "plugin.prompt", "reply": PluginPromptAnswer } | { "command": "plugin.prompt_reply", "reply": Done } | { "command": "plugin.exec", "reply": ExecReply } | { "command": "plugin.exec_status", "reply": ExecStatusReply } | { "command": "plugin.exec_cancel", "reply": Done } | { "command": "plugin.bar_set", "reply": Done } | { "command": "plugin.bar_remove", "reply": Done } | { "command": "plugin.style_set", "reply": Done } | { "command": "plugin.style_clear", "reply": Done } | { "command": "plugin.store", "reply": StoreReply } | { "command": string, "reply"?: undefined };
/**
 * What became of a question to another agent. **Each comes to an end:** there is either a `text`, or in `without` why none comes.
 */
export type ReplyNews = { mail: MailId, from: AgentId, } & ({ "text": Text } | { "without": NoReply });
/**
 * For the integration that told it: the title the user gave the conversation, and the status line of their
 * own that Deckhand's stands in for. `news`: what the agent hasn't been shown, for a hook that `takes_news`. Once the hook
 * has printed it, it says so on the same link (`news.seen`), or all of it comes again. `context`: what an agent is told
 * when its conversation begins or goes on and after each compaction, in the answer to the report that says so. `tasks`: each that
 * this report began, and with `now` each that runs: an agent that knows only `sh1` can say `wait` with `task_7`.
 */
export type ReportReply = { title?: Line, status_line?: Text, news?: Array<News>, context?: Text, tasks?: Array<TaskNamed>, };
/**
 * What a program in a tab says it is at.
 */
export type ReportedState = "idle" | "working" | "waiting" | "done" | "error";
/**
 * A command, as its sender's own.
 */
export type Request = { id: RequestId, command: Command, };
export type RequestCancel = { request: RequestId, };
export type RequestId = string;
export type RequestOutcome = { request: RequestId, };
/**
 * What became of a request. Nobody repeats one on a guess: only `not_run` is safe to send again.
 */
export type RequestOutcomeReply = { "state": "running" } & NoAnswer | { "state": "done" } & AnsweredRequest | { "state": "refused" } & RefusedRequest | { "state": "not_run" } & NoAnswer | { "state": "unknown" } & NoAnswer;
export type RestartPolicy = "always" | "on-failure" | "never";
/**
 * `needs`: the view this speaks of. Whoever reads both a view stream and results that can overtake it
 * waits until `Replica::covers` says so. It may name something that is gone again by then.
 * `serial` counts a link's answers, for `received`.
 */
export type ResultMessage = { id: RequestId, serial: Count, needs: ViewRev, result: Said, };
export type RevealPath = { path: HostPath, };
/**
 * What agents of one role may do. A capability or act that isn't there is denied.
 */
export type RolePolicy = { control: Control, reach: Reach, capabilities: { [key in Capability]?: Decision }, acts: { [key in Act]?: Decision }, };
/**
 * What the settings say for agents of one role. `over_link`: they are those of an agent in a linked project,
 * so they reach less far from here (`Reach::carried_to`). `placed`: the least reach with which the agent can be where
 * it is, since whoever started it reached there. `own`: what of it the project set itself. The rest holds everywhere.
 * `unread`: where nobody can read what the user chose. While that counts, this is the least, and only a new choice there
 * makes it more.
 */
export type RoleRights = { role: AgentRole, level: Level, allows: RolePolicy, over_link: boolean, placed: Reach, own?: ProjectPolicy, unread?: Place, };
export type RoleSum = { runs: Count, tokens: Count, usd: number, };
/**
 * Without `role`: the agents that aren't subagents. `average_ms`: how long one run takes, if there was one.
 */
export type RoleUsage = { today: RoleSum, week: RoleSum, month: RoleSum, role?: Line, average_ms?: Count, };
/**
 * How much there is, how much this would make it, and how much there may be.
 */
export type RoomDetail = { used: Count, would_be: Count, limit: Count, };
export type RuleId = `rule_${string}` | `rule_${string}@${string}`;
/**
 * `error`: what it threw, with the lines of its own file, or which limit it passed.
 */
export type RunFailed = { during: PluginRun, error: Text, };
export type RunId = `run_${string}` | `run_${string}@${string}`;
/**
 * `scheduled`: when it was due. `agent`: its agent, by which a question or an event names who is behind it.
 */
export type RunRow = { run: RunId, status: RunStatus, started: Wall, read: boolean, scheduled?: Wall, ended?: Wall, headline?: Line, needs_you?: Array<Line>, handled?: boolean, cost_usd?: number, turns?: number, tokens?: Count, exit?: Exit, blocked?: Array<BlockedAction>, opened?: Array<OpenedByRun>, handoff?: Array<HandedOff>, steps?: Array<RunStep>, agent?: AgentId, };
export type RunStatus = "running" | "ok" | "needs_you" | "failed" | "stopped" | "over_limit" | "timeout" | "looping" | "stalled" | "folder_missing" | "unknown" | "quiet" | "unchanged" | "check_failed" | "stopped_by_pause" | "stopped_by_quit" | "stopped_by_update";
/**
 * Without `status` the run ended before it.
 */
export type RunStep = { kind: StepKind, name: Line, seconds: number, status?: RunStatus, };
/**
 * What is said to a command at once.
 */
export type Said = { "state": "final" } & Finally | { "state": "pending" } & Pending | { "state": "needs_confirmation" } & NeedsConfirmation;
/**
 * `turn`: as `memory.open` counts them, which has the rest. Of a tool: its call, and how what it gave back begins.
 */
export type SaidRow = { turn: number, speaker: Speaker, text: Text, };
export type SandboxId = string;
/**
 * `rect`: what of the page or app it shows, which can be less than was asked for.
 */
export type ScreenshotReply = { path: FileArg, width: number, height: number, bytes: Count, scale: number, rect: Rect, on_screen: boolean, };
/**
 * What a script with a control token may do besides the commands for scripts. An act that isn't there is denied.
 */
export type ScriptPolicy = { acts: { [key in Act]?: Decision }, };
/**
 * `moved`: or it was at its end already.
 */
export type ScrollReply = { page: PageAfter, scrolled_to: ScrolledTo, moved: boolean, };
/**
 * (a page that is read from right to left has its beginning at 0, and the rest below it)
 */
export type ScrolledTo = { x: number, y: number, };
export type SearchHit = { path: string, line: number, text: string, };
/**
 * The lines that have this text as it is written. It ends at 200 of them. `more`: at least so many others.
 * `loading`: it goes on, and more can come. `problem`: why there can be some that nobody saw.
 */
export type SearchView = { text: Text, loading: boolean, hits: Array<SearchHit>, more: Count, problem?: Line, };
/**
 * A token or key. It travels, and is never printed.
 */
export type Secret = string;
export type SelectAgent = { agent: AgentRef, };
export type SelectAll = Record<symbol, never>;
export type SelectProject = { project: ProjectId, };
export type SelectReply = { page: PageAfter, chosen: string, };
export type SelectSession = { session: SessionId, };
export type SelectedChange = { file: ChangedFile, scope: ChangeScope, staged: boolean, };
/**
 * What a client subscribes to.
 */
export type Selector = { "kind": "view" } & OneView | { "kind": "mirror" } & TheMirror | { "kind": "chat" } & AgentChat;
export type SelectorEvent = { selector: SomeLine, };
/**
 * Whoever sent a message, as they were then: they can be gone by now, or be somewhere else.
 */
export type Sender = { agent: AgentId, harness: HarnessId, title: Line, tab?: TabId, conversation?: ConversationId, };
export type Serial = string;
export type ServiceChanged = { service: ServiceId, status: ServiceStatus, health: ServiceHealth, restarts: number, last_exit?: Outcome, exit?: Exit, };
export type ServiceDelete = { service: ServiceId, };
export type ServiceHealth = "none" | "unknown" | "ok" | "failing";
export type ServiceId = string;
/**
 * With `service`: only that one, looked at anew, and with its text.
 */
export type ServiceList = { service?: ServiceId, };
/**
 * `text`: of the one that was asked for. Not for a browser, which can't save one either.
 */
export type ServiceListReply = { services: Array<ServiceRow>, text?: ServiceText, };
/**
 * Whole lines, from where the last answer ended (`after`: its `next`), or the newest of `log`. A log that got
 * too long is put aside and another begun, so a place names its log, and the rest of the old one comes first.
 */
export type ServiceLogs = { service: ServiceId, after?: StreamPlace, max_bytes?: number, log?: LogStream, };
/**
 * `from`: where `text` begins. `gap`: what came between the place that was asked for and there is gone.
 * `path` and `bytes`: of the log's file, and the path only at this machine.
 * `after`: only if there is more now. `next`: from where to ask again later.
 */
export type ServiceLogsReply = { text: string, from: StreamPlace, next: StreamPlace, gap: boolean, bytes: Count, after?: StreamPlace, path?: HostPath, };
/**
 * `program`: what its first word was found to be, and what was approved with it. Only at this machine.
 */
export type ServiceReply = { service: ServiceId, hash: Sha256, program?: HostPath, note?: Line, };
export type ServiceRestart = { service: ServiceId, };
/**
 * For everybody who sees services, so it doesn't say what one runs, where, and with what of the environment:
 * `ServiceText` does. `changed`: the file isn't what was approved. What runs is what was.
 */
export type ServiceRow = { service: ServiceId, name: Line, status: ServiceStatus, health: ServiceHealth, restarts: number, stopped_by_user: boolean, changed: boolean, start: StartPolicy, restart: RestartPolicy, hash: Sha256, placement: Placement, description?: Line, ports?: Array<number>, since?: Wall, pid?: number, last_exit?: Outcome, exit?: Exit, note?: Line, open?: Line, plugin?: PluginId, every_interface?: boolean, };
/**
 * Saving is approving. Without `service`: a new one.
 */
export type ServiceSave = { toml: Text, service?: ServiceId, hash?: Sha256, };
/**
 * `service.toml`, and a plugin's `[[services]]`. A key that isn't here is refused. `argv`, or `cmd` for the
 * login shell. Left out, `cwd` is the home folder, `restart` is `on-failure` and `start` is
 * `deckhand`. `health` is `tcp:` and one of `ports`. All of it as the file has it: `label` is what is shown of
 * a name or a description.
 */
export type ServiceSpec = { name: string, argv?: Array<string>, cmd?: string, description?: string, cwd?: string, pass_env?: Array<string>, ports?: Array<number>, open?: string, health?: string, restart?: RestartPolicy, start?: StartPolicy, };
export type ServiceStart = { service: ServiceId, };
export type ServiceStateReply = { service: ServiceId, status: ServiceStatus, };
export type ServiceStatus = "stopped" | "waiting" | "starting" | "running" | "unhealthy" | "stopping" | "backoff" | "away" | "failed" | "waiting_for_review";
export type ServiceStop = { service: ServiceId, };
/**
 * Its `service.toml` as it was approved, and as the file is now if that is another text. Both as they are
 * written, comments included, and the file's also when no spec can be read from it. `program`: what its first word was
 * found to be, only at this machine.
 */
export type ServiceText = { approved: Text, program?: HostPath, file?: Text, };
export type SessionClose = { session: SessionId, comments?: CommentsFate, unsaved?: Array<DocDecision>, };
/**
 * `emptied`: its last tab was closed, and it went with that.
 */
export type SessionClosed = { session: SessionId, by: Caller, emptied: boolean, project?: ProjectId, harness?: HarnessId, conversation?: ConversationId, };
export type SessionFocus = { session: SessionId, };
export type SessionFocused = { session: SessionId, title: Line, };
export type SessionHide = { what: Pinnable, hidden: boolean, };
export type SessionId = `ses_${number}` | `ses_${number}@${string}`;
export type SessionMarkAllRead = Record<symbol, never>;
/**
 * Without `tab`: as seen with all its tabs, as unread its active one.
 */
export type SessionMarkUnread = { session: SessionId, unread: boolean, tab?: TabId, };
export type SessionNextNeedingYou = { back?: boolean, };
export type SessionOpen = { conversation: ConversationId, project?: ProjectId, size?: StartSize, };
export type SessionOpened = { session: SessionId, project?: ProjectId, harness?: HarnessId, conversation?: ConversationId, };
/**
 * Where its tabs are. `files`: those that show files and changes have panes of their own, once there are any.
 * The user sees the ones that the session's active tab is in.
 */
export type SessionPanes = { main: PaneLayout, files?: PaneLayout, };
export type SessionPin = { what: Pinnable, pinned: boolean, index?: number, };
export type SessionReply = { session: SessionId, tab?: TabId, };
/**
 * Without a project: a chat, or a folder that was opened by itself, if there are only files in it. `missing`: its conversation or its folder was there and is gone, so nothing can be
 * opened in it. One whose conversation was never written isn't missing: `on_disk` says whether it was, so that its file
 * can be shown. `pinned`: its place among the pinned ones, from 0, those of `history` counted, too. `main`: the
 * tab that stays first and closes only with the session; there is none where only files are.
 */
export type SessionRow = { session: SessionId, title: Line, mark: Mark, unseen: boolean, placement: Placement, missing: boolean, hidden: boolean, tabs: Array<TabId>, created: Wall, unsent_comments: number, pinned?: number, project?: ProjectId, main?: TabId, active?: TabId, conversation?: ConversationId, on_disk?: boolean, folder?: FileArg, used?: Wall, };
export type SessionShowNone = Record<symbol, never>;
export type SetTitle = { title: Line, };
/**
 * A setting and its new value.
 */
export type Setting = { "name": "theme", "value": Line } | { "name": "appearance", "value": Appearance } | { "name": "text_size", "value": TextSize } | { "name": "terminal_text_size", "value": number } | { "name": "reduce_motion", "value": boolean } | { "name": "dim_panes", "value": boolean } | { "name": "keep_sessions", "value": boolean } | { "name": "tidy_projects", "value": boolean } | { "name": "atlas_notifications", "value": boolean } | { "name": "notifications", "value": NotificationSettings } | { "name": "close_confirm", "value": CloseConfirm } | { "name": "stall_minutes", "value": number } | { "name": "subagent_hours", "value": number };
/**
 * The settings that `setting.set` changes.
 */
export type SettingName = "theme" | "appearance" | "text_size" | "terminal_text_size" | "reduce_motion" | "dim_panes" | "keep_sessions" | "tidy_projects" | "atlas_notifications" | "notifications" | "close_confirm" | "stall_minutes" | "subagent_hours";
/**
 * A setting that can lift a refusal. Each names something that exists, so a client can offer it as a
 * button.
 */
export type SettingRef = { "kind": "policy" } & PolicySet | { "kind": "setting" } & NamedSetting | { "kind": "switch" } & SwitchSetting;
export type SettingSet = { setting: Setting, };
/**
 * All of them, as they are. One of a later build is left out.
 */
export type Settings = Array<Setting>;
/**
 * `setup_done`: the user has seen Setup, so it doesn't open by itself. `choices_problem`: why the projects' choices
 * can't be read. The defaults hold for them then, and `agent.configure_reset` starts over.
 */
export type SettingsView = { settings: Settings, policy: PolicyView, accounts: Array<AccountRow>, choices: Array<HarnessChoice>, folders: Array<FolderRow>, extensions: Array<ExtensionRow>, usage_sources: Array<UsageSourceRow>, web: WebView, reachable: boolean, machines_on: boolean, memory_on: boolean, memory_days: number, memory_links: Array<MemoryLink>, plugins_on: boolean, plugins_paused: boolean, plugins_hide_rows: boolean, remote_panels: Array<RemoteUiApproved>, setup_done: boolean, ui_look?: OnlyHere<UiLook>, job_pi?: FileArg, choices_problem?: Line, setup?: OnlyHere<SetupSheet>, };
export type SetupOpen = { open: boolean, };
export type SetupRefreshShellEnv = Record<symbol, never>;
/**
 * Present while Setup is open. `suggestion` is a possible main folder, not a choice.
 */
export type SetupSheet = { suggestion?: HostPath, };
export type Sha256 = string;
/**
 * A harness's own of the same name. `wins`: it is the one an agent gets. `path`: only at this machine.
 */
export type Shadow = { harness: HarnessId, wins: boolean, path?: HostPath, account?: Line, };
export type ShellOpen = { session: SessionId, folder?: FileArg, pane?: PaneId, size?: StartSize, };
/**
 * What a shell is at. One function in the core decides it.
 */
export type ShellState = "not_started" | "starting" | "at_prompt" | "running" | "unknown" | "exited";
export type ShellTab = { state: ShellState, folder?: FileArg, program?: Line, exit?: Exit, };
export type ShippedLook = Record<symbol, never>;
/**
 * The form for a job, filled in.
 */
export type ShowJobForm = { open: boolean, job?: JobId, text?: Text, };
/**
 * `main_folder`: what it offers as the main folder while there is none. `found`: where Deckhand read of it. No view has
 * them, since they come from the user's own instructions for agents.
 */
export type ShowSetup = { open: boolean, main_folder?: HostPath, found?: Line, };
export type SidebarFilter = { text: Line, running: boolean, waiting: boolean, pinned: boolean, show_hidden: boolean, };
export type SidebarSection = "open" | "projects" | "sessions" | "chats" | "this_mac";
export type SidebarView = "projects" | "attention";
export type SignIn = { method: Line, cloud_project?: Line, cloud_location?: Line, };
/**
 * Without `digest`: what it would do. `all`: every one that isn't in Deckhand yet, but for those in `except`.
 * `scope`: where it is offered from then on.
 */
export type SkillAdopt = { which: OrAll<FromSource>, scope: OrAll<ToolScope>, digest?: Sha256, name?: SkillId, archive_source?: boolean, links_too?: boolean, except?: Array<SkillId>, };
/**
 * The files beside a skill. `changed`: since they were trusted.
 */
export type SkillFiles = { count: number, bytes: Count, trusted: boolean, changed: boolean, hash?: Sha256, };
/**
 * `version`, `hash`: of the draft that was read, and one of them is there.
 */
export type SkillGraduate = { skill: SkillId, version?: Positive, hash?: Sha256, pinned?: boolean, why?: Line, };
export type SkillId = string;
export type SkillLint = { text: SomeText, };
export type SkillList = { status?: SkillStatus, project?: ProjectId, native?: boolean, edit?: SkillId, };
/**
 * `as_of`: when the files were last read. `problem`: why not all of them could be: something can be missing here, or be as it was before.
 */
export type SkillListReply = { skills: Array<SkillRow>, native: Array<NativeRow>, as_of?: Wall, problem?: Line, };
export type SkillOp = "add" | "update" | "archive" | "unarchive";
/**
 * Whose a skill is.
 */
export type SkillOrigin = "deckhand" | "starting_point" | "user";
export type SkillProblem = { skill: SkillId, why: Line, };
export type SkillPurge = { skill: SkillId, version?: Positive, };
export type SkillRecordUse = { skill: SkillId, version?: Positive, asked_by_user?: boolean, };
export type SkillRemove = { skill: SkillId, native?: FileArg, version?: Positive, links_too?: boolean, };
export type SkillReply = { skill: SkillId, version: number, status: SkillStatus, change?: ChangeId, proposal?: ProposalId, };
/**
 * Without `scope`: what its file says of that can't be read, so it is offered to nobody. `other_projects`: how many
 * more projects and folders there are in it.
 */
export type SkillRow = { skill: SkillId, origin: SkillOrigin, description: Line, version: number, status: SkillStatus, by_agent: boolean, locked: boolean, pinned: boolean, uses: Count, files: SkillFiles, atlas_may_change: boolean, scope?: OrAll<ToolScope>, last_used?: Wall, path?: HostPath, hash?: Sha256, text?: Text, evidence?: Text, other_projects?: number, for_this_project?: boolean, shadowed_by?: Array<Shadow>, };
/**
 * What isn't said stays as it is, and one of the two is. `scope`: all of it, instead of the one there is.
 */
export type SkillScope = { skill: SkillId, scope?: OrAll<ToolScope>, atlas_may_change?: boolean, version?: Positive, hash?: Sha256, };
export type SkillStatus = "draft" | "active" | "stale" | "archived";
/**
 * `files`: the hash of the other files as the user saw them, of that skill or of all of them.
 */
export type SkillTrust = { which: OrAll<OneSkill>, files?: Sha256, };
export type SkillVerify = { skill: SkillId, project?: ProjectId, run?: boolean, checks?: Sha256, };
export type SkillVerifyReply = { problems: Array<Line>, checks: Array<Array<string>>, digest: Sha256, state: CheckState, found?: Array<Line>, missing?: Array<Line>, last?: CheckRun, };
/**
 * `version`, `hash`: of the text it was made from. One of them has to be there for what changes one that there is, so
 * that nobody's edit is lost. `evidence`: what showed that it is needed. `scope`: where it is
 * offered. A new one has to say it. Otherwise it stays as it is without one, and is all of it with one.
 */
export type SkillWrite = { skill: SkillId, op: SkillOp, description?: Line, body?: Text, version?: Positive, hash?: Sha256, scope?: OrAll<ToolScope>, locked?: boolean, evidence?: Text, why?: Line, };
export type SkillsTrusted = { trusted: Array<SkillId>, failed: Array<SkillProblem>, proposal?: ProposalId, };
/**
 * Starts without the harness's own permission questions.
 */
export type SkipPermissionsSetting = { on?: boolean, };
export type SocketAddress = string;
export type SomeLine = string;
export type SomeText = string;
export type SortBy = "recent" | "name" | "created" | "attention";
export type Speaker = "user" | "agent" | "tool";
export type SplitId = `split_${number}` | `split_${number}@${string}`;
/**
 * `truncated`: there are more rows than these. `chats_left_out`: there are more chats, or entries of timelines, than one query looks
 * at, so a count can be too low.
 */
export type SqlReply = { columns: Array<string>, rows: Array<Array<Cell>>, truncated: boolean, chats_left_out: boolean, tables?: { [key in string]: Array<string> }, };
export type Staged = "none" | "partly" | "all";
/**
 * Since then nothing was seen of a task that runs: it printed nothing and used no computing time.
 */
export type StalledNews = { task: TaskRow, since: Wall, };
/**
 * Tells agents what the user approves, in their own words: "merge and push without asking". It doesn't change
 * their permissions. Every session of the project is told when it starts and after a compaction. It is an
 * instruction to agents and no permission: nothing that decides about a command ever reads it. Without `role` every
 * agent of the project is told.
 */
export type StandingApproval = { id: Count, project: ProjectId, text: Line, granted_at: Wall, role?: AgentRole, };
/**
 * `which`: the agents that are told, by their role.
 */
export type StandingApprovalAdd = { project: ProjectId, text: Line, which: OrAll<OneRole>, };
export type StandingApprovalRevoke = { approval: Count, };
export type StartPolicy = "login" | "deckhand" | "manual";
/**
 * `needs`: what is missing before it can start. `install`: what `agent.install` would do.
 */
export type StartRow = { harness: HarnessId, name: Line, state: StartState, account?: AccountName, accounts?: Array<AccountName>, model?: Line, needs?: Line, skips_permissions?: boolean, install?: InstallOffer, };
/**
 * The size of the pane a new terminal will fill, from a client that shows it. Left out by a caller that
 * shows nothing: then the terminal starts at the last known size.
 */
export type StartSize = { "pane": Grid } | "not_laid_out";
export type StartState = "ready" | "looking" | "missing" | "too_old";
/**
 * `last`: what the user started last, to be offered first.
 */
export type StartView = { everywhere: Array<StartRow>, projects: Array<ProjectStart>, machines?: Array<MachineStart>, last?: HarnessId, installer?: OnlyHere<Installer>, };
/**
 * Without `select`: all of the desk in short, so of an agent not its last words, nor what its tasks printed or which are over,
 * and of its tab not its panels, lists and texts that wait, nor what a page asks there or gave to download. A long question
 * only begins (`shortened`). A long answer ends with a cursor for the rest, which goes on only with the same `select`. What fits
 * that all the time is told exactly once. What began or ceased to fit meanwhile is told or not, and what has a newer number than
 * there was at first is never told.
 */
export type StateGet = { select?: StateSelect, after?: Line, };
/**
 * The rows of the views, as this caller may see them. `asks`: what waits for the user; a plugin gets none.
 * `machines`: the other ones. `project` and `session`: those the user has in front. `panes`: only if one session is
 * asked for. `shortened`: a question that is only asked for with everything else is longer than it is here, and ends with
 * `…`. Whoever asks for `needs_me`, or for its session, project or agent, gets it whole. A row that is
 * larger than half a message comes as with everything else, too, and `shortened` says that; if it is too large even so, the
 * command is refused (`too_large`).
 */
export type StateGetReply = { projects: Array<ProjectRow>, sessions: Array<SessionRow>, tabs: Array<TabRow>, agents: Array<AgentRow>, asks: Array<AskRow>, machines: Array<MachineRow>, project?: ProjectId, session?: SessionId, panes?: SessionPanes, after?: Line, shortened?: boolean, };
/**
 * What of the desk is asked for. There is no "everything".
 */
export type StateSelect = { "kind": "needs_me" } & SelectAll | { "kind": "project" } & SelectProject | { "kind": "session" } & SelectSession | { "kind": "agent" } & SelectAgent;
/**
 * What a harness prints, and what it means.
 */
export type StatusRule = { pattern: Line, means: Line, };
/**
 * `not_saved`: why the last change didn't reach the disk. What is shown is what is there. `holder_sessions`: how many
 * sessions run in a holder that is lost or from another build, since they end if it is stopped. `watch`: files and
 * folders outside of what is open, like the harnesses' own settings, whose changes the window tells (`tab.report` with
 * `files`). `failed_version`: the one of Deckhand that was chosen last. It didn't work here, so `version`, the one before
 * it, serves again, until the user tries that one once more or another one is installed.
 */
export type StatusView = { version: Line, holder: HolderState, update: UpdateView, offers: Array<HarnessOffer>, holder_sessions?: Count, not_saved?: Line, failed_version?: Line, shell_env_problem?: Line, watch?: OnlyHere<Array<HostPath>>, };
export type StepKind = "script" | "prompt" | "follow_up" | "handoff";
/**
 * Without `by` it was somebody whom the caller may not see. `why`: if that isn't simply that they wanted it.
 */
export type Stopped = { by?: Caller, why?: Line, };
export type StoreEpoch = string;
export type StoreReply = { values: { [key in string]: StoredValue }, };
/**
 * A value in a plugin's store: any JSON but `null`, which is how one is taken out.
 */
export type StoredValue = unknown;
/**
 * Where somebody is in a stream. `run`: which program it is of, since a restarted one begins at 0.
 */
export type StreamPlace = { run: string, offset: Count, };
/**
 * The bytes come on `channel`.
 */
export type Streamed = { channel: number, bytes: Count, hash: Sha256, };
/**
 * Of these rows, of the row with this id (a session's id, or a file's path), or both.
 */
export type StyleMatch = { kind?: StyledKind, id?: string, };
export type StyledConversation = { conversation: ConversationId, };
export type StyledFile = { path: string, };
export type StyledKind = "session" | "conversation" | "file";
export type StyledRow = { "kind": "session" } & StyledSession | { "kind": "conversation" } & StyledConversation | { "kind": "file" } & StyledFile;
export type StyledSession = { session: SessionId, };
/**
 * A subagent is asked for and has no id yet: what is said here is of the next task of this type to begin, or
 * of the one that just did.
 */
export type SubagentAskedFact = { agent_type: Line, title: Line, model?: Line, };
/**
 * At most 32 `warnings`.
 */
export type Succeeded = { warnings: Array<Line>, };
export type Support = "yes" | "no" | "partly";
export type SwitchSetting = { command: CommandName, };
/**
 * `line`: where it begins, from 1. `depth`: how deep it is inside others; 0 is the top.
 */
export type Symbol = { name: Line, kind: SymbolKind, line: number, depth: number, };
/**
 * What a name in a file's outline is.
 */
export type SymbolKind = "function" | "method" | "struct" | "type" | "class" | "interface" | "enum" | "constant" | "module" | "heading" | "key";
/**
 * Of the colours at revision `base`: from `at` on, `delete` units go.
 */
export type SyntaxSplice = { base: Count, at: number, delete: number, };
/**
 * A command for a page, an app or an editor that lives in the window. The core has checked who asks and
 * has had it confirmed. `doc.state` is answered only after everything that was typed in the document was sent.
 */
export type TabCall = { tab: TabId, by: Caller, command: Command, };
/**
 * `waits_for`: what the user has to do, if `to` is `waiting` or `question` and it is known.
 */
export type TabChanged = { tab: TabId, session: SessionId, from: Mark, to: Mark, agent?: AgentId, harness?: HarnessId, waits_for?: WaitsFor, };
export type TabClose = { tab: TabId, comments?: CommentsFate, unsaved?: Array<DocDecision>, };
export type TabExited = { tab: TabId, session: SessionId, outcome: Outcome, exit?: Exit, };
export type TabFocus = { tab: TabId, };
export type TabId = `tab_${number}` | `tab_${number}@${string}`;
/**
 * A preview becomes a tab that stays.
 */
export type TabKeep = { tab: TabId, };
export type TabKind = "agent" | "shell" | "editor" | "diff" | "markdown" | "image" | "browser" | "app" | "changes";
export type TabMove = { tab: TabId, pane: PaneId, index?: number, };
export type TabNews = { "kind": "page" } & PageNews | { "kind": "app" } & AppNews | { "kind": "popup" } & PopupNews | { "kind": "files" } & FilesNews;
export type TabReply = { tab: TabId, session: SessionId, };
/**
 * What the program in a tab said of itself, by OSC 7501. It is gone with the program. `waits_for`: if it is `waiting`
 * and said for what.
 */
export type TabReport = { state: ReportedState, by: Line, at: Wall, waits_for?: WaitsFor, message?: Line, per_cent?: number, };
/**
 * What a page, an app or the files of a tab did by themselves. It is somebody else's word: it changes
 * what is shown of that tab, and nothing else.
 */
export type TabReportMessage = { what: TabNews, };
/**
 * `pinned`: one of Atlas's own, which can't be closed.
 */
export type TabRow = { tab: TabId, session: SessionId, title: Line, mark: Mark, unseen: boolean, placement: Placement, preview: boolean, pinned: boolean, shows: TabShows, opened_by?: AgentId, opened_by_plugin?: PluginId, report?: TabReport, };
/**
 * What is in a tab.
 */
export type TabShows = { "kind": "shell" } & ShellTab | { "kind": "agent" } & AgentTab | { "kind": "doc" } & DocTab | { "kind": "changes" } & ChangesTab | { "kind": "browser" } & BrowserTab | { "kind": "app" } & AppTab | { "kind": "atlas" } & AtlasTab;
/**
 * Where in a page. A selector can be a reference from an outline: `ref=e12`.
 */
export type Target = { "kind": "selector" } & AtSelector | { "kind": "point" } & Point;
/**
 * The harness's own id, since it knows no other. A timer has a `schedule`, and its prompt is its `command`.
 * `elsewhere`: another program does the work, like Docker or a build on a server, so it may be quiet here for long.
 * `pid`: the process that it is here, if it has a process group of its own. Without one nobody can say that it stands still, nor
 * end it if its agent's program is killed.
 */
export type TaskBeganFact = { task: Line, kind: TaskKind, title: Line, command?: Text, agent_type?: Line, model?: Line, conversation?: ConversationId, timeout_ms?: Count, schedule?: Line, recurring?: boolean, elsewhere?: boolean, pid?: Count, };
/**
 * `file`: a subagent's own conversation. `result`: what it was started for. With one it is done, whatever `exit` and
 * `failed` say, and `warnings` has what went wrong besides, in at most 32 lines: a tool that wasn't there. `stopped`: its own
 * agent did. `output`: the end of what a command printed, which says nothing of how it went. The core keeps its last lines.
 */
export type TaskEndedFact = { task: Line, exit?: Exit, failed?: boolean, stopped?: boolean, message?: Line, result?: Text, output?: Text, warnings?: Array<Line>, file?: HostPath, };
export type TaskId = `task_${number}` | `task_${number}@${string}`;
export type TaskKind = "command" | "watch" | "subagent" | "timer" | "detached";
/**
 * `name`: the harness's own.
 */
export type TaskNamed = { name: Line, task: TaskId, };
export type TaskNews = { task: TaskRow, };
/**
 * It did something. `tool`: what a subagent is using. `matched`: the lines that its agent watches for, which it is told of
 * (`MatchedNews`), at most 20 in one report. `more_matched`: so many others did, too.
 */
export type TaskOutputFact = { task: Line, tool?: Line, matched?: Array<Line>, more_matched?: Count, };
/**
 * `agent`: the one that this is, if it is one that Deckhand started, and the caller may see it. `stalled`: since then nothing
 * happens in it.
 */
export type TaskRow = { task: TaskId, kind: TaskKind, title: Line, started: Wall, ended?: Wall, exit?: Exit, outcome?: Outcome, last_output?: Text, agent?: AgentId, stalled?: Wall, };
/**
 * Every task that runs now, for a harness that tells only the sum. What isn't there has ended.
 * `background`: it has only what runs in the background. A subagent that isn't in it, nor was in a list before, can still
 * run in front of the turn.
 * `cut`: some entries were left out. Nothing ends by absence from this list.
 */
export type TasksFact = { running: Array<TaskBeganFact>, background?: boolean, cut?: boolean, };
/**
 * `set`: to what, and `inherit` for a tool that the template doesn't set any more. `why_not`: it isn't changed.
 */
export type TemplateChange = { tool: Line, set: Inherited, why_not?: Line, };
export type TemplateId = `tpl_${string}` | `tpl_${string}@${string}`;
/**
 * A place that follows a template. `pinned_rev`: it keeps that revision. Without it, later edits reach it.
 * `applied_rev`: the one its tools were set to last. `overridden`: tools that were set otherwise there.
 * `changes`: what isn't there as the template has it, or wasn't before this was done.
 */
export type TemplateLink = { place: TemplatePlace, template: TemplateId, applied_rev: number, applied: Array<Line>, blocked: Array<Line>, overridden: Array<Line>, changes: Array<TemplateChange>, pinned_rev?: number, };
/**
 * What can follow a template: everything but the default, which no template sets.
 */
export type TemplatePlace = { "chats": Yes } | { "project": ProjectId };
/**
 * `links`: the places that follow it, or the one it is used in.
 */
export type TemplateReply = { template: TemplateId, rev: number, change?: ChangeId, proposal?: ProposalId, links?: Array<TemplateLink>, };
/**
 * `rev` counts up with every edit. `model`: the harness's own without one.
 */
export type TemplateRow = { template: TemplateId, rev: number, name: Line, harness: HarnessId, choices: Array<ToolChoice>, model?: Line, };
/**
 * Shows a terminal on this client. `attach`: a number of the client's own, another one each time on a link. The answer
 * names it. `have`: what it still has of it.
 */
export type TerminalAttach = { tab: TabId, attach: Count, formats: Array<PictureFormat>, have?: TerminalPlace, };
/**
 * The terminal is on `channel` now. Its bytes go on at `output`, or a snapshot comes first. What was typed there was taken
 * up to `input`, and something was refused so many times. `takes`: whether anything typed is taken from now on. If not, the
 * program reads no more, or only the window of its own machine may type.
 */
export type TerminalAttached = { tab: TabId, to: TerminalTo, channel: number, run: string, output: Count, input: Count, refused: Count, takes: boolean, grid: Grid, };
export type TerminalCopySelection = { tab: TabId, };
export type TerminalDetach = { tab: TabId, };
/**
 * It can't be shown, or not any more.
 */
export type TerminalGone = { tab: TabId, to: TerminalTo, refusal: Refusal, };
/**
 * `outside`: in the default browser instead of a tab.
 */
export type TerminalOpenLink = { tab: TabId, url: WebAddress, outside?: boolean, };
/**
 * The `run` that `terminal.attached` named, how far the client has read, and how often it has heard that something typed
 * was refused.
 */
export type TerminalPlace = { run: string, offset: Count, refused: Count, };
/**
 * `generated`: by the client, like the path of a dropped file, not typed or pasted by the user. An agent's
 * input takes it only while nothing else could be meant by it.
 */
export type TerminalSendText = { tab: TabId, text: Text, submit?: boolean, generated?: boolean, };
/**
 * Whom this is for: whoever sent that `terminal.attach`, or, if nobody asked, whoever has the terminal on that channel,
 * which is over with it.
 */
export type TerminalTo = { "attach": Count } | { "channel": number };
export type Text = string;
export type TextEvent = { text: SomeLine, };
export type TextReply = { text: Text, };
export type TextSize = "small" | "medium" | "default" | "large";
export type TheMirror = Record<symbol, never>;
export type ThemeSource = { "kind": "shipped" } & ShippedLook | { "kind": "user" } & UserLook | { "kind": "plugin" } & PluginLook;
export type TheseHarnesses = { harnesses: [HarnessId, ...Array<HarnessId>], };
/**
 * `folders`: those that are no project here. Being in any of the two lists is enough.
 */
export type ThesePlaces = { projects?: [ProjectId, ...Array<ProjectId>], folders?: [FileArg, ...Array<FileArg>], };
export type TheseProjects = { projects: [ProjectId, ...Array<ProjectId>], };
export type TheseStyles = { "match": StyleMatch };
export type TheseTools = { tools: [Line, ...Array<Line>], };
export type Tick = Record<symbol, never>;
export type TimeNews = Record<symbol, never>;
export type TimelineId = `tl_${string}` | `tl_${string}@${string}`;
/**
 * An `entry`, or a `block`. `at`: of an entry.
 */
export type TimelineLine = { kind: LineKind, text: string, entry?: EntryRef, block?: BlockRef, at?: Wall, };
/**
 * `lines`: the oldest first. Without `timeline` there is none yet. Without `owner` it is Atlas's. `older`: others of the same project, from before
 * two folders became one. They can be read, and nobody adds to them. `waiting`: for `pending`.
 */
export type TimelineReply = { lines: Array<TimelineLine>, timeline?: TimelineId, owner?: NoteOwner, nap?: NapTask, older?: Array<TimelineId>, waiting?: Array<TimelineWaiting>, };
/**
 * `blocks`: so many wait. Of the first twenty timelines with their `nap`.
 */
export type TimelineWaiting = { timeline: TimelineId, blocks: number, owner?: NoteOwner, nap?: NapTask, };
export type TimerMs = number;
/**
 * A line for the app, as it is: it is shown or not, what the user typed in it, what an agent asks it.
 */
export type ToApp = { tab: TabId, attempt: Count, line: AppLine, };
export type Toast = { text: Line, tone: Tone, };
/**
 * `doing`: the same as something under way, "Fixing the build".
 */
export type Todo = { text: Line, state: TodoState, doing?: Line, };
/**
 * One of them, by the harness's own id, for a harness that tells no more than what changed. `removed`: it is
 * taken off the list.
 */
export type TodoFact = { todo: Line, text?: Line, doing?: Line, state?: TodoState, removed?: boolean, };
export type TodoState = "pending" | "working" | "done";
export type TodosFact = { todos: Array<Todo>, subagent?: Line, };
export type TokenCopyControl = Record<symbol, never>;
export type Tone = "neutral" | "accent" | "success" | "warning" | "danger" | "info";
/**
 * Of a template or a recipe, which says elsewhere what it is used in.
 */
export type ToolChoice = { tool: Line, set: Inherited, };
/**
 * How a tool is in one place.
 */
export type ToolElsewhere = { tool: Line, place: ToolPlace, on: boolean, why: ToolRule, reason?: Line, };
/**
 * Where a tool is on or off. Chats have tools of their own, and are in no project.
 */
export type ToolPlace = { "default": Yes } | { "chats": Yes } | { "project": ProjectId };
/**
 * `why`: the first rule that decided it, and `steps`: every one that was asked.
 */
export type ToolRow = { tool: Line, name: Line, kind: Line, on: boolean, managed: boolean, locked: boolean, state: ToolState, everywhere: Inherited, here: Inherited, applies: Applies, owner?: Line, origin?: Line, version?: Line, harnesses?: Array<HarnessId>, why?: ToolRule, reason?: Line, next_step?: Line, project?: ProjectId, steps?: Array<ToolStep>, };
export type ToolRule = "missing" | "unsupported" | "external" | "restricted" | "lock" | "project" | "template" | "global";
/**
 * Only in these projects and folders, with these harnesses, for these models. `folders`: those that are no project here.
 * Together they are one list: being in any of the two is enough. What isn't named doesn't matter, so at least one of all
 * these is. Everywhere is `{"all": true}`.
 */
export type ToolScope = { projects?: [ProjectId, ...Array<ProjectId>], folders?: [FileArg, ...Array<FileArg>], harnesses?: [HarnessId, ...Array<HarnessId>], models?: [Line, ...Array<Line>], };
export type ToolState = "configured" | "loaded" | "pending_reload" | "restart_required" | "managed_elsewhere" | "unavailable" | "not_known";
export type ToolStep = { step: Line, outcome: Line, };
export type ToolsReply = { tools: Array<ToolRow>, managed_only: ManagedOnly, trace?: Array<ToolElsewhere>, compare?: Array<ToolElsewhere>, };
/**
 * `tools`, `managed_only`, `instruction_files`: as they are in `place`, that of the session this client looks at, or
 * the default without one. How a tool is in every place, `library.tools` says. `problem`: why the tools can't be read,
 * and `templates_problem` the same of the templates.
 */
export type ToolsView = { place: ToolPlace, harnesses: Array<HarnessRow>, tools: Array<ToolRow>, managed_only: ManagedOnly, instruction_files: Array<InstructionFile>, templates: Array<TemplateRow>, links: Array<TemplateLink>, problem?: Line, templates_problem?: Line, };
export type TrashId = `trash_${number}` | `trash_${number}@${string}`;
export type TrashedFile = { path: FileArg, trash?: TrashId, };
export type TurnBeganFact = { prompt?: Line, };
export type TurnEnd = "finished" | "question" | "failed" | "interrupted";
/**
 * `result`: what a run that was started for one gave, once it is known to be valid. With one it is done, whatever
 * happens to its program afterwards. Without `how` it says that no turn runs, and nobody knows how the last one ended.
 */
export type TurnEndedFact = { how?: TurnEnd, message?: Line, result?: Text, };
/**
 * Without `how` nobody knows how.
 */
export type TurnFinished = { agent: AgentId, harness: HarnessId, how?: TurnEnd, tab?: TabId, session?: SessionId, message?: Line, };
export type TurnRow = { turn: number, speaker: Speaker, first_line: string, };
export type TypeReply = { page: PageAfter, chars: Count, submitted: boolean, };
export type Typed = unknown;
export type UiLook = { theme: ThemeSource, layout: LayoutSource, panels: { [key in Line]: PanelSource }, reset_epoch: Count, };
/**
 * From a local window gesture. The epoch of the displayed look must still be current.
 */
export type UiLookSet = { reset_epoch: Count, change: LookChange, };
export type UndoChange = { change: ChangeId, };
export type UndoConflict = { target: Line, why: Line, before: Sha256, by_agent: Sha256, now: Sha256, };
/**
 * `conflict`: somebody changed it since, so nothing was undone. `suspended`: the grant it was made under.
 */
export type UndoReply = { undone: Array<ChangeId>, skipped: Array<Line>, conflict?: UndoConflict, suspended?: GrantId, };
export type UndoSince = { since: Wall, };
export type UndoWhat = { "kind": "change" } & UndoChange | { "kind": "since" } & UndoSince;
/**
 * Who reports for it is gone or silent, so nothing is claimed.
 */
export type Unknown = { since: Wall, };
/**
 * What becomes of a document's unsaved text.
 */
export type UnsavedFate = "save" | "discard";
export type UpdateCheck = Record<symbol, never>;
export type UpdateDownload = Record<symbol, never>;
export type UpdateInstall = { unsaved?: Array<DocDecision>, };
export type UpdateLater = Record<symbol, never>;
export type UpdateSetCheck = { on: boolean, };
export type UpdateSkip = Record<symbol, never>;
export type UpdateState = "up_to_date" | "checking" | "available" | "downloading" | "ready" | "installing" | "failed";
/**
 * `checks`: Deckhand looks for one by itself. `later`: the user said so, so no bar offers it, and its page still does.
 * `signed`: that release is, else it can't be installed. `problem`: why the last try didn't work, and `cannot`: why
 * this copy can't be replaced at all. `effects`: what the restart stops, once it is ready.
 */
export type UpdateView = { state: UpdateState, checks: boolean, later: boolean, signed: boolean, version?: Line, notes?: Text, per_cent?: number, problem?: Line, cannot?: Line, effects?: Text, checked?: Wall, };
/**
 * `files`: by their names.
 */
export type UploadReply = { page: PageAfter, files: Array<string>, };
export type UrlEvent = { url: WebAddress, };
export type UsageFact = { five_hour?: LimitUse, seven_day?: LimitUse, spend?: LimitUse, spent_usd?: number, limit_usd?: number, };
/**
 * Without `percent` the harness didn't say how much of it is used. `minutes`: how long it runs, like five hours or a
 * week. Once `resets` has passed and `at` is older, nobody knows any more, and a client says so.
 */
export type UsageLimit = { name: Line, percent?: number, resets?: Wall, minutes?: number, };
export type UsageRefresh = Record<symbol, never>;
export type UsageReply = { items: Array<UsageRow>, };
/**
 * One account. `refreshing`: it is being read now. `limit_reached`: the harness says so, whatever `limits` are.
 * `at`: when it was last read. `problem`: why the last try failed; what was read before is still here.
 * `provider`: which one, for a harness that has several. `credits`: what is left of them, or what was spent
 * besides the plan, in the harness's words.
 */
export type UsageRow = { harness: HarnessId, state: UsageState, refreshing: boolean, limit_reached: boolean, at?: Wall, account?: AccountName, provider?: Line, plan?: Line, limits?: Array<UsageLimit>, credits?: Line, today?: UsageSum, week?: UsageSum, month?: UsageSum, models?: Array<ModelUsage>, context?: ContextUse, problem?: Line, };
/**
 * `status_line`: from what the harness tells its status line, for tabs that are started from now on.
 * `background`: Deckhand asks for it now and then. What the harness has no way for is refused. What is left out
 * stays as it is.
 */
export type UsageSetSources = { harness: HarnessId, status_line?: boolean, background?: boolean, };
/**
 * Where a harness's usage is read, for `usage.set_sources`: from its status line, and in the background.
 */
export type UsageSourceRow = { harness: HarnessId, status_line: boolean, background: boolean, };
/**
 * How an account is, as it was last read.
 */
export type UsageState = { "kind": "not_read" } & NothingMore | { "kind": "read" } & NothingMore | { "kind": "signed_out" } & NothingMore | { "kind": "no_limits" } & NoPlanLimits;
export type UsageSum = { tokens: Count, turns: Count, usd: number, };
/**
 * `roles`: what subagents and the others used, on every account.
 */
export type UsageView = { rows: Array<UsageRow>, roles: Array<RoleUsage>, };
/**
 * `press`: a number that no other has. An integration that opens a file for it says it in `file.show`, before it answers this.
 */
export type UsePanel = { panel: Line, row: Line, press: Count, action?: Line, text?: Text, };
/**
 * Whether the project uses this harness for new sessions.
 */
export type UseSetting = { on?: boolean, };
export type UserLook = { name: Line, };
export type UserPanel = Record<symbol, never>;
/**
 * What moved since `after`, which is the last revision sent on this link.
 */
export type ViewDelta = { after: Count, at: ViewRev, moved: ViewsDelta, };
export type ViewExpandRow = { path: FileArg, expanded: boolean, };
export type ViewFilter = { text?: Line, running?: boolean, waiting?: boolean, pinned?: boolean, show_hidden?: boolean, };
export type ViewFocus = { widget: Line, };
export type ViewFold = { section: SidebarSection, folded: boolean, };
/**
 * Everything that was asked for, whole. It takes the place of all the client had.
 */
export type ViewFull = { at: ViewRev, views: Views, };
/**
 * The form for this job, or for a new one, which `owner` is chosen for.
 */
export type ViewJobForm = { open: boolean, job?: JobId, owner?: JobOwner, };
/**
 * The same, when it is too large for one message: the JSON of `Views` comes in pieces (`stream`), and counts
 * only when all of it is there (`Replica::large`). No other view is sent in between. Instead of a delta
 * that is too large, too.
 */
export type ViewLarge = { at: ViewRev, views: Streamed, };
export type ViewLayout = { left_width?: number, right_width?: number, left_open?: boolean, right_open?: boolean, drawer_width?: number, drawer_pinned?: boolean, };
export type ViewLeftTab = { tab: LeftTab, keep_layout?: boolean, };
export type ViewName = "projects" | "sessions" | "tabs" | "panes" | "agents" | "history" | "docs" | "recoverable" | "chat" | "start" | "confirmations" | "attention" | "notifications" | "workspaces" | "file_tree" | "jobs" | "services" | "plugins" | "atlas" | "library" | "tools" | "usage" | "settings" | "status" | "desk" | "navigation" | "client" | "actions";
export type ViewPageDetail = { page: DetailPage, plugin?: PluginId, service?: ServiceId, };
export type ViewPanel = { panel: Line, open: boolean, };
export type ViewPanelCollapse = { panel: Line, collapsed: boolean, };
/**
 * Which state a view shows: the core's run, and a number that goes up with each change sent on this link.
 * A result names the one it needs, and nobody is given the result before they have it.
 * `epoch` goes up with every start of the core, but for one case: `message`, 9. (It is first, since it counts first.)
 */
export type ViewRev = { epoch: Serial, rev: Count, };
export type ViewSidebar = { view: SidebarView, };
export type ViewSort = { section: SidebarSection, by: SortBy, };
/**
 * Again, or for other views: everything comes whole once more.
 */
export type ViewSubscribe = { views: Array<Selector>, };
export type ViewUnsubscribe = Record<symbol, never>;
/**
 * The views a client has. One it didn't ask for, or may not see, is left out.
 */
export type Views = {
/**
 *The projects.
 */
projects?: { readonly [key in ProjectId]?: ProjectRow },
/**
 *The open sessions.
 */
sessions?: { readonly [key in SessionId]?: SessionRow },
/**
 *Their tabs.
 */
tabs?: { readonly [key in TabId]?: TabRow },
/**
 *How each session's tabs are laid out.
 */
panes?: { readonly [key in SessionId]?: SessionPanes },
/**
 *Every agent, in a tab or not.
 */
agents?: { readonly [key in AgentId]?: AgentRow },
/**
 *Conversations that aren't open, of every account. No plugin gets this.
 */
history?: { readonly [key in ConversationId]?: ConversationRow },
/**
 *Open documents. Their text comes with `doc.open`.
 */
docs?: { readonly [key in DocId]?: DocRow },
/**
 *Texts that weren't saved when Deckhand ended, for `doc.recover`.
 */
recoverable?: { readonly [key in string]?: RecoverableRow },
/**
 *The conversations of agents without a terminal, each by the items' places in it.
 */
chat?: { readonly [key in AgentId]?: { readonly [key in Serial]?: ChatItem } },
/**
 *What can be started, and with which account and model it would be.
 */
start?: StartView,
/**
 *What the user is asked.
 */
confirmations?: { readonly [key in AskId]?: AskRow },
/**
 *What needs the user, in the order to look at it.
 */
attention?: AttentionView,
/**
 *The bell.
 */
notifications?: NotificationsView,
/**
 *The machines, the Dry Docks and the folders opened last.
 */
workspaces?: WorkspacesView,
/**
 *The checkout this client looks at: its files, changes and what was searched.
 */
file_tree?: FileTreeView,
/**
 *The jobs.
 */
jobs?: JobsView,
/**
 *The services.
 */
services?: { readonly [key in ServiceId]?: ServiceRow },
/**
 *The plugins, with what each shows and stores. No agent gets this.
 */
plugins?: { readonly [key in PluginId]?: PluginView },
/**
 *Atlas, and the changes that agents propose.
 */
atlas?: AtlasView,
/**
 *Skills, agent profiles and what harnesses keep themselves. No plugin gets this.
 */
library?: LibraryView,
/**
 *The harnesses and the tools their agents have.
 */
tools?: ToolsView,
/**
 *What the accounts used, and how much is left.
 */
usage?: UsageView,
/**
 *The settings.
 */
settings?: SettingsView,
/**
 *How Deckhand itself is, and what changed for the harnesses since their agents started.
 */
status?: StatusView,
/**
 *What this client has selected.
 */
desk?: DeskView,
/**
 *How this client's window is arranged.
 */
navigation?: NavigationView,
/**
 *Who this client is to the core.
 */
client?: ClientView,
/**
 *What this client may do now.
 */
actions?: ActionsView, };
/**
 * What moved in them.
 */
export type ViewsDelta = {
/**
 *The projects.
 */
projects?: { readonly [key in ProjectId]?: ProjectRow | null },
/**
 *The open sessions.
 */
sessions?: { readonly [key in SessionId]?: SessionRow | null },
/**
 *Their tabs.
 */
tabs?: { readonly [key in TabId]?: TabRow | null },
/**
 *How each session's tabs are laid out.
 */
panes?: { readonly [key in SessionId]?: SessionPanes | null },
/**
 *Every agent, in a tab or not.
 */
agents?: { readonly [key in AgentId]?: AgentRow | null },
/**
 *Conversations that aren't open, of every account. No plugin gets this.
 */
history?: { readonly [key in ConversationId]?: ConversationRow | null },
/**
 *Open documents. Their text comes with `doc.open`.
 */
docs?: { readonly [key in DocId]?: DocRow | null },
/**
 *Texts that weren't saved when Deckhand ended, for `doc.recover`.
 */
recoverable?: { readonly [key in string]?: RecoverableRow | null },
/**
 *The conversations of agents without a terminal, each by the items' places in it.
 */
chat?: { readonly [key in AgentId]?: { readonly [key in Serial]?: ChatItem | null } | null },
/**
 *What can be started, and with which account and model it would be.
 */
start?: StartView,
/**
 *What the user is asked.
 */
confirmations?: { readonly [key in AskId]?: AskRow | null },
/**
 *What needs the user, in the order to look at it.
 */
attention?: AttentionView,
/**
 *The bell.
 */
notifications?: NotificationsView,
/**
 *The machines, the Dry Docks and the folders opened last.
 */
workspaces?: WorkspacesView,
/**
 *The checkout this client looks at: its files, changes and what was searched.
 */
file_tree?: FileTreeView,
/**
 *The jobs.
 */
jobs?: JobsView,
/**
 *The services.
 */
services?: { readonly [key in ServiceId]?: ServiceRow | null },
/**
 *The plugins, with what each shows and stores. No agent gets this.
 */
plugins?: { readonly [key in PluginId]?: PluginViewDelta | null },
/**
 *Atlas, and the changes that agents propose.
 */
atlas?: AtlasView,
/**
 *Skills, agent profiles and what harnesses keep themselves. No plugin gets this.
 */
library?: LibraryView,
/**
 *The harnesses and the tools their agents have.
 */
tools?: ToolsView,
/**
 *What the accounts used, and how much is left.
 */
usage?: UsageView,
/**
 *The settings.
 */
settings?: SettingsView,
/**
 *How Deckhand itself is, and what changed for the harnesses since their agents started.
 */
status?: StatusView,
/**
 *What this client has selected.
 */
desk?: DeskView,
/**
 *How this client's window is arranged.
 */
navigation?: NavigationView,
/**
 *Who this client is to the core.
 */
client?: ClientView,
/**
 *What this client may do now.
 */
actions?: ActionsView, };
/**
 * Latest home policy for an agent that has visited this peer. No rights means withdrawal.
 */
export type Visitor = { agent: AgentId, rights?: AgentRights, };
/**
 * Ends when something in `any` did, and gives everything that finished since the caller's last wait.
 * `seen`: the last news the caller was shown. One that it was never given is refused (`bad_arguments`). Another `wait`
 * of the same caller takes its place, and it ends with `cancelled`.
 */
export type Wait = { any?: Array<WaitFor>, timeout_ms?: Positive, seen?: Count, };
export type WaitAgent = { agent: AgentRef, };
/**
 * Something that ends a `wait`. Without any, everything the caller started does. `Task`: one of the caller's own, or the
 * agent that this line of theirs is (`TaskRow::agent`).
 */
export type WaitFor = { "kind": "task" } & WaitTask | { "kind": "agent" } & WaitAgent | { "kind": "reply" } & WaitMail | { "kind": "time" } & WaitTime;
export type WaitMail = { mail: MailId, };
/**
 * With no news: what still runs, or the last results if nothing does that could be waited for. `more`: there wasn't room for all the
 * news, and the next `wait` has the rest at once. `more_running`: nor for so many of what runs, which `agent.status` has.
 */
export type WaitReply = { news: Array<News>, running: Array<TaskRow>, last?: Array<News>, timed_out?: boolean, more?: boolean, more_running?: number, };
export type WaitTask = { task: TaskId, };
export type WaitTime = { ms: TimerMs, };
/**
 * Its turn is over, and work it will be woken by still runs.
 */
export type WaitingOnBackground = { what: [TaskId, ...Array<TaskId>], };
/**
 * What somebody has to do before it goes on.
 */
export type WaitsFor = "permission" | "question" | "sign_in";
export type Wall = number;
/**
 * Of what the caller watched. Without `happened` nothing of it did: the watch ended, since nobody can follow
 * that any more. A new run of the core goes on with every watch, or says this of it.
 *
 * Of an agent that the caller started and may not see any more, this is all that they hear: that it ended. Without a title.
 */
export type WatchNews = { what: Watched, title?: Line, happened?: WatchedFor, result?: Text, };
/**
 * What the caller watches now. `already`: what it asked for and is so at this moment, said here so that nothing happens
 * unseen between a look and the watch. It isn't watched.
 */
export type WatchReply = { watching: Array<WatchRow>, already?: Array<WatchedFor>, };
export type WatchRow = { what: Watched, on: Array<WatchedFor>, };
/**
 * An agent, or a tab in which there is none.
 */
export type Watched = { "agent": AgentId } | { "tab": TabId };
/**
 * What an agent is watched for.
 */
export type WatchedFor = "finished" | "needs_user" | "exited";
export type WebAddress = string;
export type WebDevices = Record<symbol, never>;
export type WebDevicesReply = { devices: Array<BrowserRow>, };
export type WebPair = Record<symbol, never>;
export type WebPairReply = { code: Secret, until: Wall, address: Line, };
export type WebRevoke = { device: DeviceId, };
export type WebSetAccess = { on: boolean, };
export type WebSetListen = { at: ListenAt, };
/**
 * `listen`: what the user chose, if they did, and `address`: where that is. Both only at this machine. `pairing`: until
 * when a code is good. Never the code.
 */
export type WebView = { on: boolean, listening: boolean, browsers: Array<BrowserRow>, listen?: ListenAt, address?: Line, pairing?: Wall, problem?: Line, };
/**
 * The core knows who this is. `store_epoch`: what every request id of this link begins with. `commands`: those that
 * this caller can do something with, as of now. `again`: the core knows this run, and has answers for it. Without it,
 * it has none, and the next answer has the serial 1.
 */
export type Welcome = { protocol: number, core: CoreInfo, store_epoch: StoreEpoch, caller: Caller, commands: Array<(CommandName | (string & {}))>, again?: Again, };
export type WentWell = Record<symbol, never>;
/**
 * Deckhand's window on this machine.
 */
export type WindowHello = { token: Secret, };
export type WithRefusal = { refusal: Refusal, };
/**
 * `reply` is of the command's own type: `CommandArgs::Reply`. Its ids are seen only by who knows the
 * command: `CommandName::ids_in_reply`. Where that isn't clear from the request, `Replied` says it.
 */
export type WithReply = { reply: Typed, };
export type Working = Record<symbol, never>;
export type WorkspaceForget = { path: FileArg, };
export type WorkspaceOpen = { path: FileArg, };
/**
 * `order`: how the projects are sorted, those of every machine.
 */
export type WorkspacesView = { here: MachineRow, machines: Array<MachineRow>, order: Array<ProjectId>, recent: Array<RecentFolder>, docks: Array<DockRow>, recipes: Array<RecipeRow>, };
/**
 * What git has on record of a checkout. `branch`: a detached one has none. `commit`: a bare one has none, nor one in which
 * nothing was committed yet. `forgettable`: git would drop its record.
 */
export type WorktreeGit = { bare: boolean, detached: boolean, locked: boolean, missing: boolean, forgettable: boolean, branch?: Line, commit?: Line, };
export type WorktreeList = { path?: FileArg, };
/**
 * `root`: what the Files tree shows. Branches are those without a checkout.
 */
export type WorktreeListReply = { root: FileArg, loading: boolean, worktrees: Array<WorktreeRow>, branches: Array<BranchRow>, base?: FileArg, default_branch?: Line, problem?: Line, };
export type WorktreeRemove = { path: FileArg, unsaved?: Array<DocDecision>, };
/**
 * `git` and `work` are left out as long as nobody knows them yet. What is left out in them, there is none of.
 */
export type WorktreeRow = { path: FileArg, main: boolean, can_remove: boolean, git?: WorktreeGit, work?: WorktreeWork, removing?: Removing, not_removed?: Line, };
export type WorktreeSession = { project: ProjectId, path: FileArg, harness?: HarnessId, use_default_for_now?: boolean, size?: StartSize, };
/**
 * What git says of the files and commits in it. `changed`: how many files are changed or new. `ahead` and `behind`: of its
 * upstream, or of the default branch.
 */
export type WorktreeWork = { changed: Count, merged: boolean, upstream?: Line, ahead?: Count, behind?: Count, };
/**
 * `true`, for what is said by saying it. There is no `false` of it: that would be to say nothing.
 */
export type Yes = true;
export type ZoomStep = "in" | "out" | "reset";
