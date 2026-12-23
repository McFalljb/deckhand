// Made by deckhand-gen from crates/deckhand-protocol. Don't edit:
// cargo run -p deckhand-protocol --features export --bin deckhand-gen

export const PROTOCOL = { speaks: 2, accepts: 2 } as const;
export const HEADER_BYTES = 9;
export const FRAME_BYTES_MAX = 16777216;
export const HELLO_BYTES_MAX = 16384;
export const LINE_BYTES_MAX = 1048576;
export const TERMINAL_CHUNK_MAX = 65536;

/** Every command, with what it takes and what it answers. */
export interface Commands {
  /** Show what is on the desk: a summary, or one project, session or agent in detail. */
  "state.get": { arguments: StateGet; reply: StateGetReply };
  /** List the commands you may use, or show one with its arguments. */
  "help": { arguments: Help; reply: HelpReply };
  /** Add a folder as a project and select it. */
  "project.add": { arguments: ProjectAdd; reply: ProjectReply };
  /** Select a project. */
  "project.select": { arguments: ProjectSelect; reply: Done };
  /** Give a project another name in Deckhand. */
  "project.rename": { arguments: ProjectRename; reply: Done };
  /** Drop projects whose folder is gone. */
  "project.forget_missing": { arguments: ProjectForgetMissing; reply: CountReply };
  /** Look for projects and conversations again. */
  "project.rescan": { arguments: ProjectRescan; reply: Done };
  /** Open a folder or file without adding a project. */
  "workspace.open": { arguments: WorkspaceOpen; reply: SessionReply };
  /** Drop a folder from the recent ones. */
  "workspace.forget": { arguments: WorkspaceForget; reply: Done };
  /** Choose where Deckhand keeps notes, chats, jobs or memory. */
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
  /** Mark a session as finished and not seen, or as seen. */
  "session.mark_unread": { arguments: SessionMarkUnread; reply: Done };
  /** Mark everything that finished as seen, on every machine. */
  "session.mark_all_read": { arguments: SessionMarkAllRead; reply: CountReply };
  /** Show where a conversation is kept, its model and its dates. */
  "session.info": { arguments: SessionInfo; reply: SessionInfoReply };
  /** Search the user's old chats while they type. */
  "session.search": { arguments: SessionSearch; reply: SessionSearchReply };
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
  /** Split a pane, and move a tab into the new one if you name it. */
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
  /** Show another page of the Files tree. */
  "view.page": { arguments: ViewPage; reply: Done };
  /** Show one plugin or service in detail on its page. */
  "view.page_detail": { arguments: ViewPageDetail; reply: Done };
  /** Show or hide Atlas. */
  "home.show": { arguments: HomeShow; reply: Done };
  /** Start Atlas without showing it. */
  "home.start": { arguments: HomeStart; reply: Done };
  /** Open the model chooser of Atlas. */
  "home.pick_model": { arguments: HomePickModel; reply: Done };
  /** Choose the model Atlas starts with. */
  "home.set_model": { arguments: HomeSetModel; reply: Done };
  /** Give Atlas another name. */
  "home.set_name": { arguments: HomeSetName; reply: Done };
  /** Count what waits for the user's decision. */
  "home.overview": { arguments: HomeOverview; reply: HomeOverviewReply };
  /** List the bell's notices, newest first. */
  "notice.list": { arguments: NoticeList; reply: NoticeListReply };
  /** Mark notices as read: one, a session's, or all. */
  "notice.mark_read": { arguments: NoticeMarkRead; reply: Done };
  /** Remove every notice. */
  "notice.clear": { arguments: NoticeClear; reply: Done };
  /** Put a notice into the bell. */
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
  /** Change what agents may do and how far they reach. */
  "policy.set": { arguments: PolicySet; reply: Done };
  /** Open or close the setup page. */
  "setup.open": { arguments: SetupOpen; reply: Done };
  /** Read the login shell's environment again, for new tabs. */
  "setup.refresh_shell_env": { arguments: SetupRefreshShellEnv; reply: Done };
  /** Quit Deckhand. */
  "app.quit": { arguments: AppQuit; reply: Done };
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
  /** Choose how Claude Code's use is read. */
  "usage.set": { arguments: UsageSet; reply: Done };
  /** Let paired browsers reach this machine, or stop that. */
  "web.set_access": { arguments: WebSetAccess; reply: Done };
  /** Choose the address browsers connect to. */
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
  /** Go on with an old conversation. */
  "agent.resume": { arguments: AgentResume; reply: AgentStarted };
  /** End an agent. */
  "agent.stop": { arguments: AgentStop; reply: Done };
  /** Start agents again on the same conversation. */
  "agent.restart": { arguments: AgentRestart; reply: AgentSetReply };
  /** Have agents read their changed settings, once they are idle. */
  "agent.reload": { arguments: AgentReload; reply: AgentSetReply };
  /** Hide the reload bar until the next change. */
  "agent.reload_later": { arguments: AgentReloadLater; reply: Done };
  /** Give a conversation another title. */
  "agent.rename": { arguments: AgentRename; reply: Done };
  /** Go on with a copy of a conversation on another machine. */
  "agent.move": { arguments: AgentMove; reply: SessionReply };
  /** Close the banner on an agent's tab until there is something new. */
  "agent.dismiss_banner": { arguments: AgentDismissBanner; reply: Done };
  /** Send a message to an agent. */
  "agent.send": { arguments: AgentSend; reply: AgentSendReply };
  /** Answer a message that expects a reply. */
  "agent.reply": { arguments: AgentReply; reply: Done };
  /** Show what an agent is doing, and its result once it is done. */
  "agent.status": { arguments: AgentStatus; reply: AgentStatusReply };
  /** List the agents you can reach. */
  "agent.list": { arguments: AgentList; reply: AgentListReply };
  /** Read the messages sent to you. */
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
  "agent.install": { arguments: AgentInstall; reply: Done };
  /** Choose a harness's model, flags or account, everywhere or in one project. */
  "agent.configure": { arguments: AgentConfigure; reply: ChangeReply };
  /** Take back every project's own choices. */
  "agent.configure_reset": { arguments: AgentConfigureReset; reply: ChangeReply };
  /** Switch a part of a harness's Deckhand integration on or off. */
  "agent.extension": { arguments: AgentExtension; reply: Done };
  /** Show what each harness can do. */
  "agent.capabilities": { arguments: AgentCapabilities; reply: AgentCapabilitiesReply };
  /** List the rules plugins brought for harnesses. */
  "agent.rule_list": { arguments: AgentRuleList; reply: AgentRuleListReply };
  /** Propose a rule for a harness. */
  "agent.rule_set": { arguments: AgentRuleSet; reply: AgentRuleListReply };
  /** Approve or reject a proposed rule. */
  "agent.rule_approve": { arguments: AgentRuleApprove; reply: Done };
  /** Remove a rule for a harness. */
  "agent.rule_remove": { arguments: AgentRuleRemove; reply: Done };
  /** Tell Deckhand what happened in this agent. For integrations. */
  "agent.report": { arguments: AgentReport; reply: Done };
  /** Show a panel of this agent beside its tab. For integrations. */
  "panel.set": { arguments: PanelSet; reply: Done };
  /** Take a panel of this agent away. For integrations. */
  "panel.remove": { arguments: PanelRemove; reply: Done };
  /** Use an action of a panel's row. */
  "panel.action": { arguments: PanelAction; reply: Done };
  /** Leave the user questions without waiting for them. */
  "action_item.set": { arguments: ActionItemSet; reply: Done };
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
  /** Send a session's comments to its agent now. */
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
  "file.reveal": { arguments: FileReveal; reply: Done };
  /** Copy a path to the clipboard. */
  "file.copy_path": { arguments: FileCopyPath; reply: Done };
  /** Open a file in an editor tab. */
  "file.open": { arguments: FileOpen; reply: TabReply };
  /** Show the user a file, beside what they are looking at. */
  "file.show": { arguments: FileShow; reply: FileShowReply };
  /** Open or close a folder in the Files tree. */
  "files.expand": { arguments: FilesExpand; reply: Done };
  /** Close every folder in the Files tree. */
  "files.collapse_all": { arguments: FilesCollapseAll; reply: Done };
  /** Show a file in the Files tree. */
  "files.reveal": { arguments: FilesReveal; reply: Done };
  /** Show another checkout in the Files tree. */
  "files.set_root": { arguments: FilesSetRoot; reply: Done };
  /** Filter the Files tree. */
  "files.filter": { arguments: FilesFilter; reply: Done };
  /** Hide or show ignored files in the Files tree. */
  "files.hide_ignored": { arguments: FilesHideIgnored; reply: Done };
  /** Open a file as a document that every client edits together. */
  "doc.open": { arguments: DocOpen; reply: DocOpenReply };
  /** Change an open document. */
  "doc.edit": { arguments: DocEdit; reply: DocEditReply };
  /** Save a document. */
  "doc.save": { arguments: DocSave; reply: DocRevReply };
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
  /** Let go of a document. Unsaved text is kept unless you say otherwise. */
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
  "doc.follow_link": { arguments: DocFollowLink; reply: Done };
  /** Open the changes of a checkout in a tab. */
  "changes.open": { arguments: ChangesOpen; reply: TabReply };
  /** List a checkout's changed files. Paths and counts, no contents. */
  "changes.list": { arguments: ChangesList; reply: ChangesListReply };
  /** Show a changed file's diff in a Changes tab. */
  "changes.select": { arguments: ChangesSelect; reply: Done };
  /** Stage a changed file. */
  "changes.stage": { arguments: ChangesStage; reply: Done };
  /** Take a file out of what is staged. */
  "changes.unstage": { arguments: ChangesUnstage; reply: Done };
  /** Stage or unstage one part of a changed file. */
  "changes.stage_hunk": { arguments: ChangesStageHunk; reply: Done };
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
  "browser.wait": { arguments: BrowserWait; reply: Done };
  /** Read what a page wrote to its console. */
  "browser.console": { arguments: BrowserConsole; reply: PageLogReply };
  /** Read which requests a page made. */
  "browser.network": { arguments: BrowserNetwork; reply: PageNetworkReply };
  /** Click in a page. */
  "browser.click": { arguments: BrowserClick; reply: PageActionReply };
  /** Move the pointer over something in a page. */
  "browser.hover": { arguments: BrowserHover; reply: PageActionReply };
  /** Type text into a field of a page. */
  "browser.type": { arguments: BrowserType; reply: PageActionReply };
  /** Press keys in a page. */
  "browser.press": { arguments: BrowserPress; reply: PageActionReply };
  /** Scroll a page. */
  "browser.scroll": { arguments: BrowserScroll; reply: PageActionReply };
  /** Choose an option of a list in a page. */
  "browser.select": { arguments: BrowserSelect; reply: PageActionReply };
  /** Give files to a page, once the user agrees. */
  "browser.upload": { arguments: BrowserUpload; reply: PageActionReply };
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
  "browser.answer_popup": { arguments: BrowserAnswerPopup; reply: Done };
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
  "app.screenshot": { arguments: AppScreenshot; reply: ScreenshotReply };
  /** Draw an app's boxes over its tab, or not. */
  "app.inspect": { arguments: AppInspect; reply: Done };
  /** Search notes, old chats and skills. */
  "memory.search": { arguments: MemorySearch; reply: MemorySearchReply };
  /** Read a note, a skill or a part of an old chat. */
  "memory.open": { arguments: MemoryOpen; reply: MemoryOpenReply };
  /** Save a note for later agents, or replace one. */
  "memory.note": { arguments: MemoryNote; reply: NoteReply };
  /** Remove a note for good. */
  "memory.forget": { arguments: MemoryForget; reply: ForgetReply };
  /** Have a note read at every start, or not any more. */
  "memory.pin": { arguments: MemoryPin; reply: NoteReply };
  /** Keep agents from changing a note, or allow it again. */
  "memory.lock": { arguments: MemoryLock; reply: NoteReply };
  /** Give a note to another project, a folder or everyone. */
  "memory.move": { arguments: MemoryMove; reply: NoteReply };
  /** Ask the memory index with one SQL query that changes nothing. */
  "memory.sql": { arguments: MemorySql; reply: SqlReply };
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
  /** Trust the files beside a skill as they are now. */
  "skill.trust": { arguments: SkillTrust; reply: Done };
  /** Run the checks a skill names. */
  "skill.verify": { arguments: SkillVerify; reply: SkillVerifyReply };
  /** Remove a skill. It can be restored. */
  "skill.remove": { arguments: SkillRemove; reply: AdoptReply };
  /** Delete an archived skill for good. */
  "skill.purge": { arguments: SkillPurge; reply: Done };
  /** Count that a skill was used. */
  "skill.record_use": { arguments: SkillRecordUse; reply: Done };
  /** Take a harness's own skill over into Deckhand. */
  "skill.adopt": { arguments: SkillAdopt; reply: AdoptReply };
  /** List the subagents. */
  "subagent.list": { arguments: SubagentList; reply: SubagentListReply };
  /** Change a subagent. */
  "subagent.set": { arguments: SubagentSet; reply: ProfileReply };
  /** Create a subagent. */
  "subagent.create": { arguments: SubagentCreate; reply: ProfileReply };
  /** Create a subagent from another one. */
  "subagent.clone": { arguments: SubagentClone; reply: ProfileReply };
  /** Delete a subagent, or set a built-in one back. */
  "subagent.delete": { arguments: SubagentDelete; reply: ProfileReply };
  /** Archive a subagent, or bring it back. */
  "subagent.archive": { arguments: SubagentArchive; reply: ProfileReply };
  /** Delete an archived subagent for good. */
  "subagent.purge": { arguments: SubagentPurge; reply: Done };
  /** Take a harness's own subagent over into Deckhand. */
  "subagent.adopt": { arguments: SubagentAdopt; reply: AdoptReply };
  /** Show the instructions every harness gets. */
  "library.instructions": { arguments: LibraryInstructions; reply: InstructionsReply };
  /** Change the shared instructions, or a harness's own. */
  "library.instructions_set": { arguments: LibraryInstructionsSet; reply: InstructionReply };
  /** Take a harness's own instruction file over into Deckhand. */
  "library.instructions_adopt": { arguments: LibraryInstructionsAdopt; reply: AdoptReply };
  /** Show what each harness is told in a project, and write it if you say so. */
  "library.instruction_plan": { arguments: LibraryInstructionPlan; reply: InstructionPlanReply };
  /** List the tools a project's agents have, and why. */
  "library.tools": { arguments: LibraryTools; reply: ToolsReply };
  /** Switch tools on or off, everywhere or in one project. */
  "library.tool_activate": { arguments: LibraryToolActivate; reply: ChangeReply };
  /** Offer only the tools Deckhand assigns, or all. */
  "library.tool_policy": { arguments: LibraryToolPolicy; reply: ChangeReply };
  /** Create a prompt or slash command. */
  "library.prompt_create": { arguments: LibraryPromptCreate; reply: PathReply };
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
  /** Stop a running job, or all of them. */
  "job.stop": { arguments: JobStop; reply: CountReply };
  /** Pause a job, or all of them. */
  "job.pause": { arguments: JobPause; reply: Done };
  /** Go on with a paused job, or all of them. */
  "job.resume": { arguments: JobResume; reply: Done };
  /** Open or close the form for a job. */
  "job.edit": { arguments: JobEdit; reply: Done };
  /** Save the text of a job's note. */
  "job.save": { arguments: JobSave; reply: JobReply };
  /** Create a job. */
  "job.create": { arguments: JobCreate; reply: JobReply };
  /** Mark a job's runs as read, or its open points as handled. */
  "job.mark_read": { arguments: JobMarkRead; reply: Done };
  /** Switch a job on or off. */
  "job.enable": { arguments: JobEnable; reply: Done };
  /** Move a job's note to the Trash. */
  "job.delete": { arguments: JobDelete; reply: Done };
  /** Give a job to a project, Atlas or the chats. */
  "job.set_owner": { arguments: JobSetOwner; reply: Done };
  /** Open a job's note, last report or run folder. */
  "job.open": { arguments: JobOpen; reply: Done };
  /** Choose the Pi that jobs start. */
  "job.set_pi_path": { arguments: JobSetPiPath; reply: Done };
  /** Set what a job may cost and how long it may run. */
  "job.set_limits": { arguments: JobSetLimits; reply: Done };
  /** List the services and how they are. */
  "service.list": { arguments: ServiceList; reply: ServiceListReply };
  /** Read a service's log. */
  "service.logs": { arguments: ServiceLogs; reply: ServiceLogsReply };
  /** Start a service. */
  "service.start": { arguments: ServiceStart; reply: Done };
  /** Stop a service, and keep it stopped. */
  "service.stop": { arguments: ServiceStop; reply: Done };
  /** Stop a service and start it again. */
  "service.restart": { arguments: ServiceRestart; reply: Done };
  /** Create or change a service. Saving approves it. */
  "service.save": { arguments: ServiceSave; reply: ServiceReply };
  /** Stop a service and delete it with its logs. */
  "service.delete": { arguments: ServiceDelete; reply: Done };
  /** List the plugins. */
  "plugin.list": { arguments: PluginList; reply: PluginListReply };
  /** Compare the plugins with what was approved. */
  "plugin.check": { arguments: PluginCheck; reply: PluginListReply };
  /** Read a plugin's files again. */
  "plugin.reload": { arguments: PluginReload; reply: PluginListReply };
  /** Propose a plugin or a new version. It waits for the user's review. */
  "plugin.propose": { arguments: PluginPropose; reply: PluginReply };
  /** Approve this version of a plugin, or switch it on again. */
  "plugin.approve": { arguments: PluginApprove; reply: PluginReply };
  /** Stop a plugin, or all of them. */
  "plugin.disable": { arguments: PluginDisable; reply: Done };
  /** Go back to a plugin's previous version. */
  "plugin.revert": { arguments: PluginRevert; reply: PluginReply };
  /** Do what a click on a plugin does. */
  "plugin.open": { arguments: PluginOpen; reply: PluginOpenReply };
  /** Switch plugins on or off. */
  "plugin.set_enabled": { arguments: PluginSetEnabled; reply: Done };
  /** Pause every plugin, or go on. */
  "plugin.pause_all": { arguments: PluginPauseAll; reply: Done };
  /** Let plugins hide rows, or not. */
  "plugin.allow_hide_rows": { arguments: PluginAllowHideRows; reply: Done };
  /** Run an action of a plugin, as that plugin. */
  "plugin.action": { arguments: PluginCall; reply: Done };
  /** Add an action to the palette. For plugins. */
  "plugin.register_action": { arguments: PluginRegisterAction; reply: Done };
  /** Report an error of a plugin. For plugins. */
  "plugin.report_error": { arguments: PluginReportError; reply: Done };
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
  /** Show a line of text beside a session. For plugins. */
  "plugin.bar_set": { arguments: PluginBarSet; reply: Done };
  /** Take a plugin's line of text away. */
  "plugin.bar_remove": { arguments: PluginBarRemove; reply: Done };
  /** Give a session or file row a colour, icon or place. For plugins. */
  "plugin.style_set": { arguments: PluginStyleSet; reply: Done };
  /** Take a plugin's styles away. */
  "plugin.style_clear": { arguments: PluginStyleClear; reply: Done };
  /** Read or write the plugin's own data. Its panels see a change at once. */
  "plugin.store": { arguments: PluginStore; reply: StoreReply };
}

export type AccountName = string;
export type AccountReply = { account: AccountName, tab?: TabId, };
export type AccountRow = { harness: HarnessId, account: AccountName, is_default: boolean, signed_in?: boolean, problem?: Line, };
export type AccountSetting = { account?: AccountName, };
/**
 * A kind of change that can need a yes of its own, whatever the area. The first eight are v1's.
 */
export type Act = "close_tab" | "restart_agent" | "change_settings" | "quit" | "delete" | "write_files" | "open_link" | "write_library" | "write_note" | "curate_notes" | "write_skill" | "customise" | "message_agent";
export type ActSetting = { role: AgentRole, act: Act, needed: Decision, };
export type ActionItem = { id: Line, rev: number, title: Line, options: Array<AskOption>, free_text: boolean, several: boolean, context?: Text, answered?: Text, };
/**
 * `rev`: of the item the user saw, so an answer to an older one is refused.
 */
export type ActionItemAnswer = { agent: AgentRef, item: Line, rev?: number, chosen?: Array<Line>, text?: Text, };
export type ActionItemSet = { items: Array<ActionItem>, };
export type ActionsView = { can: Array<CommandName>, };
/**
 * When several fit an agent, the first of `Exited`, `Unknown`, `NeedsUser`, `Parked`, `Working`,
 * `WaitingOnBackground`, `Idle` is the one told.
 */
export type ActivityState = { "state": "working" } & Working | { "state": "waiting_on_background" } & WaitingOnBackground | { "state": "needs_user" } & NeedsUser | { "state": "parked" } & Parked | { "state": "idle" } & Idle | { "state": "unknown" } & Unknown | { "state": "exited" } & Exited;
export type AdoptReply = { items: Array<AdoptRow>, digest: Sha256, done: boolean, change?: ChangeId, proposal?: ProposalId, };
export type AdoptRow = { name: Line, source: HostPath, to: HostPath, skipped?: Line, backup?: AdoptionId, links_removed?: Array<HostPath>, };
export type AdoptionId = `adopt_${string}` | `adopt_${string}@${string}`;
export type AdoptionRow = { backup: AdoptionId, kind: Line, source: HostPath, to: HostPath, at: Wall, restored: boolean, archived: boolean, harness?: HarnessId, };
export type AdoptionsReply = { backups: Array<AdoptionRow>, };
export type AgentAccountAdd = { harness: HarnessId, folder?: HostPath, label?: AccountName, sign_in?: SignIn, };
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
 * Without a value the setting is the default again. `project`: only there.
 */
export type AgentConfigure = { harness: HarnessId, set: HarnessSetting, project?: ProjectId, };
/**
 * Every project's own choices go back to the defaults.
 */
export type AgentConfigureReset = Record<symbol, never>;
export type AgentDismissBanner = { agent: AgentRef, };
export type AgentExtension = { harness: HarnessId, extension: Line, on: boolean, };
/**
 * Texts that wait in a tab until its agent is idle.
 */
export type AgentHeld = { agent: AgentRef, action: HeldAction, };
export type AgentId = `agt_${number}` | `agt_${number}@${string}`;
/**
 * What was sent to the caller. With `mail`: that one, and it counts as read.
 */
export type AgentInbox = { mail?: MailId, };
export type AgentInboxReply = { mail: Array<MailRow>, };
/**
 * `command`: the one the user was shown, so nothing else runs.
 */
export type AgentInstall = { harness: HarnessId, action: InstallAction, command?: Line, };
export type AgentList = { project?: ProjectId, };
export type AgentListReply = { agents: Array<AgentRow>, };
export type AgentMailApprove = { mail: MailId, };
export type AgentMailCancel = { mail: MailId, };
export type AgentMailDrop = { mail: MailId, };
/**
 * A copy of the conversation goes on in a project of another machine, as its row was shown.
 */
export type AgentMove = { conversation: ConversationId, to: MachineId, project: ProjectId, core?: Line, folder?: HostPath, };
export type AgentMute = { agent: AgentRef, muted: boolean, };
export type AgentNews = { agent: AgentId, title: Line, activity: ActivityState, result?: Text, };
export type AgentPanel = { panel: Line, title: Line, rows: Array<PanelRow>, };
export type AgentPlace = { "kind": "child" } & AsChild | { "kind": "tab" } & AsTab | { "kind": "session" } & AsSession;
export type AgentRef = `agt_${string}` | `tab_${string}` | "parent" | "atlas";
/**
 * Reads its changed settings and extensions, once it is idle.
 */
export type AgentReload = { which: AgentSet, };
/**
 * Hides the bar until the next change.
 */
export type AgentReloadLater = { harness: HarnessId, update?: boolean, };
export type AgentRename = { conversation: ConversationId, title: Line, };
export type AgentReply = { mail: MailId, text: Text, };
export type AgentReport = { facts: Array<Fact>, };
/**
 * An agent's command on its way to another machine: as the agent's, never as the user's. A message of
 * its own, so that nobody who overlooks a field takes it for the user's. `rights`: as the agent's own
 * machine worked them out. The other applies its own rules on top.
 */
export type AgentRequest = { id: RequestId, agent: AgentId, rights: AgentRights, command: Command, };
/**
 * `pick_model`: its model chooser opens once it is up. `losing_work`: it was seen to be at work.
 */
export type AgentRestart = { which: AgentSet, pick_model?: boolean, losing_work?: boolean, };
export type AgentResume = { conversation: ConversationId, session?: SessionId, account?: AccountName, size?: StartSize, };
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
export type AgentRow = { agent: AgentId, harness: HarnessId, role: AgentRole, activity: ActivityState, placement: Placement, confinement: Confinement, tab?: TabId, session?: SessionId, conversation?: ConversationId, parent?: AgentId, title?: Line, folder?: HostPath, model?: Line, thinking?: Line, account?: Line, muted?: boolean, context?: ContextUse, tasks?: Array<TaskRow>, last_message?: Line, };
export type AgentRuleApprove = { rule: Line, approve: boolean, };
export type AgentRuleList = Record<symbol, never>;
export type AgentRuleListReply = { rules: Array<AgentRuleRow>, };
export type AgentRuleRemove = { rule: Line, };
export type AgentRuleRow = { rule: Line, harness: HarnessId, pending: boolean, status: Array<StatusRule>, plugin?: PluginId, min_version?: Line, install?: Line, update?: Line, why?: Line, created?: Wall, };
export type AgentRuleSet = { harness: HarnessId, rule: Line, min_version?: Line, install?: Line, update?: Line, status?: Array<StatusRule>, why?: Line, };
/**
 * `wake`: it starts a turn if it is idle. `expects_reply`: the reply can be waited for.
 */
export type AgentSend = { to: AgentRef, text: Text, wake?: boolean, expects_reply?: boolean, expires_ms?: number, images?: Array<ImageData>, conversation?: ConversationId, };
export type AgentSendReply = { mail: MailId, state: MailState, ahead?: number, expires?: Wall, };
export type AgentSet = { "kind": "one" } & OneAgent | { "kind": "changed" } & ChangedAgents | { "kind": "all" } & AllAgents;
/**
 * `now` are at it, `once_idle` follow, and `cant` have no way to.
 */
export type AgentSetReply = { now: Array<AgentId>, once_idle: Array<AgentId>, cant: Array<AgentId>, };
/**
 * `key`: the caller's own name for this agent. The same key again gives the one already running.
 */
export type AgentStart = { harness: HarnessId, place: AgentPlace, key?: Line, title?: Line, prompt?: Text, profile?: Line, model?: Line, thinking?: Line, account?: AccountName, folder?: FileArg, flags?: Array<string>, rights?: Bounds, placement?: Placement, required_tools?: Array<Line>, launch_revision?: Line, use_default_for_now?: boolean, size?: StartSize, };
export type AgentStarted = { agent: AgentId, tab?: TabId, session?: SessionId, conversation?: ConversationId, already_running?: boolean, warnings?: Array<Line>, };
export type AgentStatus = { agent: AgentRef, };
export type AgentStatusReply = { agent: AgentRow, result?: Text, };
export type AgentStop = { agent: AgentRef, };
export type AgentTab = { agent: AgentId, held?: Array<HeldText>, panels?: Array<AgentPanel>, action_items?: Array<ActionItem>, todos?: Array<Todo>, banner?: Banner, waiting_mail?: Array<MailRow>, };
export type AllAgents = { harness: HarnessId, };
/**
 * The answer to a `call`.
 */
export type Answer = { call: number, answer: Final, };
export type AnswerNews = { ask: AskId, answer: Text, };
export type AnsweredDetail = { mail: MailId, text: Text, };
export type AnsweredRequest = { answer: Final, };
/**
 * The methods are the app's own: `tab.describe` lists them.
 */
export type AppCall = { tab: TabId, method: Line, params?: JsonValue, timeout_ms?: number, };
export type AppCallReply = { result: JsonValue, };
export type AppChoice = { "kind": "listed" } & ListedApp | { "kind": "one_off" } & OneOffApp;
export type AppEventRow = { seq: number, event: JsonValue, };
export type AppEvents = { tab: TabId, topic: Line, after?: number, limit?: number, };
export type AppEventsReply = { events: Array<AppEventRow>, next: number, };
/**
 * The program of an app tab. After the answer it speaks the app protocol (`docs/TAB-PROTOCOL.md`).
 */
export type AppHello = { token: Secret, };
/**
 * Events as the app protocol has them.
 */
export type AppInput = { tab: TabId, events: Array<JsonValue>, };
export type AppInspect = { tab: TabId, on: boolean, };
export type AppList = { session?: SessionId, };
export type AppListReply = { session: SessionId, apps: Array<AppRow>, };
export type AppNews = { tab: TabId, state: AppState, message?: Line, };
/**
 * One of the project's apps by `name`, or a program by `argv` that nobody saves.
 */
export type AppOpen = { app: AppChoice, session?: SessionId, title?: Line, };
export type AppQuit = { stop_sessions?: boolean, unsaved?: Array<DocDecision>, };
export type AppRestart = { tab: TabId, };
/**
 * `folder`: of the list that declares it, where it runs.
 */
export type AppRow = { name: Line, argv: Array<string>, folder: HostPath, };
export type AppScreenshot = { tab: TabId, rect?: Rect, };
export type AppState = "starting" | "running" | "not_responding" | "exited" | "failed_to_start";
export type AppTab = { state: AppState, argv: Array<string>, message?: Line, inspected?: boolean, exit_code?: number, };
export type Appearance = "system" | "light" | "dark";
/**
 * A subagent of the caller.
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
 * What the user says to an agent's `ask_user`.
 */
export type AskAnswer = { ask: AskId, chosen?: Array<Line>, text?: Text, };
export type AskId = `ask_${number}` | `ask_${number}@${string}`;
export type AskOption = { label: Line, about?: Line, };
export type AskRow = { ask: AskId, by: Caller, at: Wall, asked: Asked, until?: Wall, project?: ProjectId, session?: SessionId, tab?: TabId, };
export type AskUser = { question: Text, options?: Array<AskOption>, several?: boolean, free_text?: boolean, timeout_ms?: number, };
export type AskUserReply = { ask: AskId, chosen: Array<Line>, text?: Text, };
export type Asked = { "kind": "confirm" } & AskedToConfirm | { "kind": "question" } & AskedByAgent | { "kind": "terminal" } & AskedInTerminal | { "kind": "plugin" } & AskedByPlugin;
export type AskedByAgent = { question: Text, options: Array<AskOption>, several: boolean, free_text: boolean, };
export type AskedByPlugin = { plugin: PluginId, question: Line, placeholder?: Line, items?: Array<Line>, };
/**
 * It stands in the agent's own terminal, and is answered there.
 */
export type AskedInTerminal = { question: Line, };
/**
 * Whoever has the token may accept. It is there only for a client that may.
 */
export type AskedToConfirm = { command: CommandName, summary: Text, token?: Secret, detail?: Text, };
export type AtSelector = { selector: Line, };
export type AtlasView = { name: Line, open: boolean, mark: Mark, proposals: Array<ProposalRow>, memory_indexing: boolean, agent?: AgentId, session?: SessionId, tab?: TabId, model?: Line, thinking?: Line, warning?: Line, };
export type AttachmentId = `att_${number}` | `att_${number}@${string}`;
export type AttentionRow = { mark: Mark, title: Line, at: Wall, ask?: AskId, session?: SessionId, tab?: TabId, job?: JobId, service?: ServiceId, };
export type AttentionView = { rows: Array<AttentionRow>, proposals: number, mail: number, };
/**
 * A bar over an agent's tab: its settings changed, a newer version is there, its account is at its limit.
 */
export type Banner = { kind: BannerKind, text: Line, until?: Wall, };
export type BannerKind = "reload" | "restart" | "update" | "quota" | "signed_out";
/**
 * The most an agent gets, whatever is set. A capability or act that isn't there is denied. `shell`: it has one.
 */
export type Bounds = { level: Level, control: Control, reach: Reach, capabilities: { [key in Capability]?: Decision }, acts: { [key in Act]?: Decision }, confinement: Confinement, shell: boolean, };
export type BranchRow = { name: Line, current: boolean, subject?: Line, committed?: Wall, };
export type BrowserAnswerDialog = { tab: TabId, accept: boolean, text?: Text, };
export type BrowserAnswerPermission = { tab: TabId, allow: boolean, };
export type BrowserAnswerPopup = { tab: TabId, open: boolean, };
export type BrowserAnswerUpload = { tab: TabId, allow: boolean, };
export type BrowserBack = { tab: TabId, };
export type BrowserClick = { tab: TabId, at: Target, button?: MouseButton, double?: boolean, modifiers?: Array<Modifier>, };
export type BrowserConsole = { tab: TabId, after?: number, limit?: number, };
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
export type BrowserNavigate = { tab: TabId, url: Line, };
export type BrowserNetwork = { tab: TabId, after?: number, limit?: number, };
export type BrowserOpen = { url: Line, session?: SessionId, };
export type BrowserOpenOutside = { tab: TabId, };
/**
 * Chords with a space between them: `Shift+Tab Enter`.
 */
export type BrowserPress = { tab: TabId, keys: Line, selector?: Line, };
export type BrowserRead = { tab: TabId, mode?: ReadMode, selector?: Line, max_chars?: number, };
export type BrowserReadReply = { mode: ReadMode, url: string, title: string, text: string, chars: number, truncated: boolean, frames: number, };
export type BrowserReload = { tab: TabId, };
export type BrowserRow = { device: DeviceId, name: Line, paired: Wall, seen?: Wall, this_one?: boolean, };
export type BrowserScreenshot = { tab: TabId, rect?: Rect, };
export type BrowserScroll = { tab: TabId, at?: Target, dx?: number, dy?: number, };
export type BrowserSelect = { tab: TabId, selector: Line, option: Line, };
export type BrowserStop = { tab: TabId, };
/**
 * Ends everything agents do in the tab.
 */
export type BrowserStopAgent = { tab: TabId, };
export type BrowserTab = { url: string, loading: boolean, private_page: boolean, per_cent_zoom: number, error?: Line, can_go_back?: boolean, can_go_forward?: boolean, downloads?: Array<DownloadRow>, agent?: AgentId, taken_over?: boolean, asks?: Line, blocked_popup?: string, };
export type BrowserTabRow = { tab: TabId, session: SessionId, title: string, url: string, loading: boolean, on_screen: boolean, comments: number, };
export type BrowserTabs = { session?: SessionId, };
export type BrowserTabsReply = { tabs: Array<BrowserTabRow>, };
/**
 * `on`: the user has the tab, and agents wait. Off: they may go on.
 */
export type BrowserTakeOver = { tab: TabId, on: boolean, };
export type BrowserType = { tab: TabId, text: Text, selector?: Line, clear?: boolean, submit?: boolean, };
export type BrowserUpload = { tab: TabId, selector: Line, paths: Array<FileArg>, };
export type BrowserWait = { tab: TabId, until: PageEvent, timeout_ms?: number, };
export type BrowserZoom = { tab: TabId, step: ZoomStep, };
export type BundleFile = { path: string, sha256: Sha256, text: string, };
/**
 * Something only this client can do. It answers once, with `answer`, however late.
 */
export type Call = { call: number, what: CallWhat, };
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
 * `needed`, here and below: the least that would do.
 */
export type CapabilitySetting = { role: AgentRole, capability: Capability, needed: Decision, };
export type ChangeId = `chg_${number}` | `chg_${number}@${string}`;
export type ChangeReply = { change: ChangeId, };
export type ChangeRow = { path: string, scope: ChangeScope, state: GitState, staged: Staged, binary: boolean, credential: boolean, added?: number, removed?: number, from?: string, };
export type ChangeScope = "uncommitted" | "committed";
/**
 * Those that something changed for since they started.
 */
export type ChangedAgents = { harness?: HarnessId, updates_only?: boolean, };
export type ChangedFile = { path: string, scope: ChangeScope, staged: boolean, };
export type ChangesCommit = { tab: TabId, message: Text, };
export type ChangesDiffFile = { tab: TabId, with: CompareWith, };
/**
 * `trash`: agreed for a file git doesn't have.
 */
export type ChangesDiscard = { tab: TabId, path: string, trash?: boolean, };
export type ChangesList = { tab?: TabId, path?: FileArg, };
export type ChangesListReply = { root: HostPath, loading: boolean, files: Array<ChangeRow>, branch?: Line, default_branch?: Line, ahead?: number, };
export type ChangesOpen = { session?: SessionId, path?: FileArg, };
export type ChangesSelect = { tab: TabId, file: ChangedFile, };
export type ChangesStage = { tab: TabId, path: string, };
/**
 * By its `@@` line, so a file that changed meanwhile is refused.
 */
export type ChangesStageHunk = { tab: TabId, path: string, hunk: Line, unstage?: boolean, };
export type ChangesTab = { root: FileArg, };
export type ChangesUnstage = { tab: TabId, path: string, };
export type ChatItem = { at: Wall, said: ChatSaid, };
export type ChatPlan = { todos: Array<Todo>, };
export type ChatSaid = { "kind": "user" } & ChatText | { "kind": "agent" } & ChatText | { "kind": "thinking" } & ChatText | { "kind": "tool" } & ChatTool | { "kind": "plan" } & ChatPlan | { "kind": "note" } & ChatText;
export type ChatText = { text: string, unfinished?: boolean, };
export type ChatTool = { name: Line, title: Line, running: boolean, failed?: boolean, input?: string, output?: string, };
export type CheckState = "not_run" | "running" | "passed" | "failed";
export type CheckoutRow = { path: FileArg, main: boolean, dirty: boolean, branch?: Line, ahead?: number, behind?: number, };
/**
 * What a project chose and doesn't have.
 */
export type ChoiceDetail = { project: ProjectId, harness: HarnessId, account?: Line, };
export type Client = { "kind": "window" } & WindowHello | { "kind": "browser" } & BrowserHello | { "kind": "machine" } & MachineHello | { "kind": "program" } & ProgramHello | { "kind": "integration" } & IntegrationHello | { "kind": "plugin" } & PluginHello | { "kind": "app" } & AppHello;
/**
 * What a client sends once its hello was accepted.
 */
export type ClientMessage = { "type": "command" } & Request | { "type": "agent_command" } & AgentRequest | { "type": "view.subscribe" } & ViewSubscribe | { "type": "view.unsubscribe" } & ViewUnsubscribe | { "type": "events.subscribe" } & EventsSubscribe | { "type": "events.unsubscribe" } & EventsUnsubscribe | { "type": "panes" } & Panes | { "type": "facts" } & Facts | { "type": "terminal.attach" } & TerminalAttach | { "type": "terminal.detach" } & TerminalDetach | { "type": "received" } & Received | { "type": "news.seen" } & NewsSeen | { "type": "tab.report" } & TabReportMessage | { "type": "answer" } & Answer | { "type": "ping" } & Ping;
export type ClientView = { caller: Caller, };
export type CloseConfirm = { kind: TabKind, rule: CloseRule, };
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
export type Command = { "type": "state.get" } & StateGet | { "type": "help" } & Help | { "type": "project.add" } & ProjectAdd | { "type": "project.select" } & ProjectSelect | { "type": "project.rename" } & ProjectRename | { "type": "project.forget_missing" } & ProjectForgetMissing | { "type": "project.rescan" } & ProjectRescan | { "type": "workspace.open" } & WorkspaceOpen | { "type": "workspace.forget" } & WorkspaceForget | { "type": "folder.set" } & FolderSet | { "type": "worktree.list" } & WorktreeList | { "type": "worktree.remove" } & WorktreeRemove | { "type": "worktree.session" } & WorktreeSession | { "type": "session.open" } & SessionOpen | { "type": "session.focus" } & SessionFocus | { "type": "session.show_none" } & SessionShowNone | { "type": "session.next_needing_you" } & SessionNextNeedingYou | { "type": "session.close" } & SessionClose | { "type": "session.hide" } & SessionHide | { "type": "session.pin" } & SessionPin | { "type": "session.mark_unread" } & SessionMarkUnread | { "type": "session.mark_all_read" } & SessionMarkAllRead | { "type": "session.info" } & SessionInfo | { "type": "session.search" } & SessionSearch | { "type": "shell.open" } & ShellOpen | { "type": "tab.close" } & TabClose | { "type": "tab.focus" } & TabFocus | { "type": "tab.keep" } & TabKeep | { "type": "tab.move" } & TabMove | { "type": "pane.split" } & PaneSplit | { "type": "pane.close" } & PaneClose | { "type": "pane.focus" } & PaneFocus | { "type": "pane.resize" } & PaneResize | { "type": "pane.equalize" } & PaneEqualize | { "type": "pane.zoom" } & PaneZoom | { "type": "terminal.copy_selection" } & TerminalCopySelection | { "type": "terminal.open_link" } & TerminalOpenLink | { "type": "terminal.send_text" } & TerminalSendText | { "type": "view.focus" } & ViewFocus | { "type": "view.layout" } & ViewLayout | { "type": "view.panel" } & ViewPanel | { "type": "view.panel_collapse" } & ViewPanelCollapse | { "type": "view.sidebar" } & ViewSidebar | { "type": "view.fold" } & ViewFold | { "type": "view.expand_row" } & ViewExpandRow | { "type": "view.sort" } & ViewSort | { "type": "view.filter" } & ViewFilter | { "type": "view.left_tab" } & ViewLeftTab | { "type": "view.page" } & ViewPage | { "type": "view.page_detail" } & ViewPageDetail | { "type": "home.show" } & HomeShow | { "type": "home.start" } & HomeStart | { "type": "home.pick_model" } & HomePickModel | { "type": "home.set_model" } & HomeSetModel | { "type": "home.set_name" } & HomeSetName | { "type": "home.overview" } & HomeOverview | { "type": "notice.list" } & NoticeList | { "type": "notice.mark_read" } & NoticeMarkRead | { "type": "notice.clear" } & NoticeClear | { "type": "notice.post" } & NoticePost | { "type": "confirm.accept" } & ConfirmAccept | { "type": "confirm.cancel" } & ConfirmCancel | { "type": "ask.answer" } & AskAnswer | { "type": "request.cancel" } & RequestCancel | { "type": "request.outcome" } & RequestOutcome | { "type": "setting.set" } & SettingSet | { "type": "policy.set" } & PolicySet | { "type": "setup.open" } & SetupOpen | { "type": "setup.refresh_shell_env" } & SetupRefreshShellEnv | { "type": "app.quit" } & AppQuit | { "type": "token.copy_control" } & TokenCopyControl | { "type": "update.check" } & UpdateCheck | { "type": "update.skip" } & UpdateSkip | { "type": "update.later" } & UpdateLater | { "type": "update.download" } & UpdateDownload | { "type": "update.install" } & UpdateInstall | { "type": "update.set_check" } & UpdateSetCheck | { "type": "holder.replace" } & HolderReplace | { "type": "holder.recover" } & HolderRecover | { "type": "holder.restart" } & HolderRestart | { "type": "usage.refresh" } & UsageRefresh | { "type": "usage.set" } & UsageSet | { "type": "web.set_access" } & WebSetAccess | { "type": "web.set_listen" } & WebSetListen | { "type": "web.pair" } & WebPair | { "type": "web.devices" } & WebDevices | { "type": "web.revoke" } & WebRevoke | { "type": "machine.set_enabled" } & MachineSetEnabled | { "type": "machine.set_reachable" } & MachineSetReachable | { "type": "machine.pair" } & MachinePair | { "type": "machine.update" } & MachineUpdate | { "type": "machine.repair" } & MachineRepair | { "type": "machine.remove" } & MachineRemove | { "type": "machine.rename" } & MachineRename | { "type": "machine.connect" } & MachineConnect | { "type": "machine.open_page" } & MachineOpenPage | { "type": "agent.start" } & AgentStart | { "type": "agent.resume" } & AgentResume | { "type": "agent.stop" } & AgentStop | { "type": "agent.restart" } & AgentRestart | { "type": "agent.reload" } & AgentReload | { "type": "agent.reload_later" } & AgentReloadLater | { "type": "agent.rename" } & AgentRename | { "type": "agent.move" } & AgentMove | { "type": "agent.dismiss_banner" } & AgentDismissBanner | { "type": "agent.send" } & AgentSend | { "type": "agent.reply" } & AgentReply | { "type": "agent.status" } & AgentStatus | { "type": "agent.list" } & AgentList | { "type": "agent.inbox" } & AgentInbox | { "type": "agent.mail_approve" } & AgentMailApprove | { "type": "agent.mail_cancel" } & AgentMailCancel | { "type": "agent.mail_drop" } & AgentMailDrop | { "type": "agent.mute" } & AgentMute | { "type": "agent.held" } & AgentHeld | { "type": "wait" } & Wait | { "type": "ask_user" } & AskUser | { "type": "agent.account.add" } & AgentAccountAdd | { "type": "agent.account.remove" } & AgentAccountRemove | { "type": "agent.account.rename" } & AgentAccountRename | { "type": "agent.account.set_default" } & AgentAccountSetDefault | { "type": "agent.install" } & AgentInstall | { "type": "agent.configure" } & AgentConfigure | { "type": "agent.configure_reset" } & AgentConfigureReset | { "type": "agent.extension" } & AgentExtension | { "type": "agent.capabilities" } & AgentCapabilities | { "type": "agent.rule_list" } & AgentRuleList | { "type": "agent.rule_set" } & AgentRuleSet | { "type": "agent.rule_approve" } & AgentRuleApprove | { "type": "agent.rule_remove" } & AgentRuleRemove | { "type": "agent.report" } & AgentReport | { "type": "panel.set" } & PanelSet | { "type": "panel.remove" } & PanelRemove | { "type": "panel.action" } & PanelAction | { "type": "action_item.set" } & ActionItemSet | { "type": "action_item.answer" } & ActionItemAnswer | { "type": "comment.add" } & CommentAdd | { "type": "comment.edit" } & CommentEdit | { "type": "comment.delete" } & CommentDelete | { "type": "comment.resolve" } & CommentResolve | { "type": "comment.clear" } & CommentClear | { "type": "comment.send" } & CommentSend | { "type": "comment.keep" } & CommentKeep | { "type": "comment.list" } & CommentList | { "type": "comment.take" } & CommentTake | { "type": "file.list" } & FileList | { "type": "file.find" } & FileFind | { "type": "file.search" } & FileSearch | { "type": "file.create" } & FileCreate | { "type": "file.create_folder" } & FileCreateFolder | { "type": "file.move" } & FileMove | { "type": "file.copy" } & FileCopy | { "type": "file.trash" } & FileTrash | { "type": "file.restore" } & FileRestore | { "type": "file.reveal" } & FileReveal | { "type": "file.copy_path" } & FileCopyPath | { "type": "file.open" } & FileOpen | { "type": "file.show" } & FileShow | { "type": "files.expand" } & FilesExpand | { "type": "files.collapse_all" } & FilesCollapseAll | { "type": "files.reveal" } & FilesReveal | { "type": "files.set_root" } & FilesSetRoot | { "type": "files.filter" } & FilesFilter | { "type": "files.hide_ignored" } & FilesHideIgnored | { "type": "doc.open" } & DocOpen | { "type": "doc.edit" } & DocEdit | { "type": "doc.save" } & DocSave | { "type": "doc.reload" } & DocReload | { "type": "doc.keep" } & DocKeep | { "type": "doc.compare" } & DocCompare | { "type": "doc.undo" } & DocUndo | { "type": "doc.redo" } & DocRedo | { "type": "doc.close" } & DocClose | { "type": "doc.recover" } & DocRecover | { "type": "doc.image" } & DocImage | { "type": "doc.state" } & DocState | { "type": "doc.goto" } & DocGoto | { "type": "doc.wrap" } & DocWrap | { "type": "doc.open_markdown" } & DocOpenMarkdown | { "type": "doc.view_source" } & DocViewSource | { "type": "doc.scroll" } & DocScroll | { "type": "doc.follow_link" } & DocFollowLink | { "type": "changes.open" } & ChangesOpen | { "type": "changes.list" } & ChangesList | { "type": "changes.select" } & ChangesSelect | { "type": "changes.stage" } & ChangesStage | { "type": "changes.unstage" } & ChangesUnstage | { "type": "changes.stage_hunk" } & ChangesStageHunk | { "type": "changes.discard" } & ChangesDiscard | { "type": "changes.commit" } & ChangesCommit | { "type": "changes.diff_file" } & ChangesDiffFile | { "type": "dock.create" } & DockCreate | { "type": "dock.list" } & DockList | { "type": "dock.add_resource" } & DockAddResource | { "type": "dock.remove_resource" } & DockRemoveResource | { "type": "dock.recipe_save" } & DockRecipeSave | { "type": "dock.recipe_delete" } & DockRecipeDelete | { "type": "browser.open" } & BrowserOpen | { "type": "browser.navigate" } & BrowserNavigate | { "type": "browser.back" } & BrowserBack | { "type": "browser.forward" } & BrowserForward | { "type": "browser.reload" } & BrowserReload | { "type": "browser.stop" } & BrowserStop | { "type": "browser.tabs" } & BrowserTabs | { "type": "browser.read" } & BrowserRead | { "type": "browser.screenshot" } & BrowserScreenshot | { "type": "browser.wait" } & BrowserWait | { "type": "browser.console" } & BrowserConsole | { "type": "browser.network" } & BrowserNetwork | { "type": "browser.click" } & BrowserClick | { "type": "browser.hover" } & BrowserHover | { "type": "browser.type" } & BrowserType | { "type": "browser.press" } & BrowserPress | { "type": "browser.scroll" } & BrowserScroll | { "type": "browser.select" } & BrowserSelect | { "type": "browser.upload" } & BrowserUpload | { "type": "browser.zoom" } & BrowserZoom | { "type": "browser.find" } & BrowserFind | { "type": "browser.find_close" } & BrowserFindClose | { "type": "browser.edit" } & BrowserEdit | { "type": "browser.devtools" } & BrowserDevtools | { "type": "browser.open_outside" } & BrowserOpenOutside | { "type": "browser.download" } & BrowserDownload | { "type": "browser.answer_dialog" } & BrowserAnswerDialog | { "type": "browser.answer_permission" } & BrowserAnswerPermission | { "type": "browser.answer_popup" } & BrowserAnswerPopup | { "type": "browser.answer_upload" } & BrowserAnswerUpload | { "type": "browser.stop_agent" } & BrowserStopAgent | { "type": "browser.take_over" } & BrowserTakeOver | { "type": "app.open" } & AppOpen | { "type": "app.list" } & AppList | { "type": "app.restart" } & AppRestart | { "type": "app.input" } & AppInput | { "type": "app.events" } & AppEvents | { "type": "app.call" } & AppCall | { "type": "app.screenshot" } & AppScreenshot | { "type": "app.inspect" } & AppInspect | { "type": "memory.search" } & MemorySearch | { "type": "memory.open" } & MemoryOpen | { "type": "memory.note" } & MemoryNote | { "type": "memory.forget" } & MemoryForget | { "type": "memory.pin" } & MemoryPin | { "type": "memory.lock" } & MemoryLock | { "type": "memory.move" } & MemoryMove | { "type": "memory.sql" } & MemorySql | { "type": "memory.rebuild" } & MemoryRebuild | { "type": "memory.set_enabled" } & MemorySetEnabled | { "type": "memory.set_retention" } & MemorySetRetention | { "type": "memory.link_projects" } & MemoryLinkProjects | { "type": "skill.list" } & SkillList | { "type": "skill.write" } & SkillWrite | { "type": "skill.lint" } & SkillLint | { "type": "skill.graduate" } & SkillGraduate | { "type": "skill.scope" } & SkillScope | { "type": "skill.trust" } & SkillTrust | { "type": "skill.verify" } & SkillVerify | { "type": "skill.remove" } & SkillRemove | { "type": "skill.purge" } & SkillPurge | { "type": "skill.record_use" } & SkillRecordUse | { "type": "skill.adopt" } & SkillAdopt | { "type": "subagent.list" } & SubagentList | { "type": "subagent.set" } & SubagentSet | { "type": "subagent.create" } & SubagentCreate | { "type": "subagent.clone" } & SubagentClone | { "type": "subagent.delete" } & SubagentDelete | { "type": "subagent.archive" } & SubagentArchive | { "type": "subagent.purge" } & SubagentPurge | { "type": "subagent.adopt" } & SubagentAdopt | { "type": "library.instructions" } & LibraryInstructions | { "type": "library.instructions_set" } & LibraryInstructionsSet | { "type": "library.instructions_adopt" } & LibraryInstructionsAdopt | { "type": "library.instruction_plan" } & LibraryInstructionPlan | { "type": "library.tools" } & LibraryTools | { "type": "library.tool_activate" } & LibraryToolActivate | { "type": "library.tool_policy" } & LibraryToolPolicy | { "type": "library.prompt_create" } & LibraryPromptCreate | { "type": "library.template_save" } & LibraryTemplateSave | { "type": "library.template_apply" } & LibraryTemplateApply | { "type": "library.template_sync" } & LibraryTemplateSync | { "type": "library.template_unlink" } & LibraryTemplateUnlink | { "type": "library.adoptions" } & LibraryAdoptions | { "type": "library.adoption_restore" } & LibraryAdoptionRestore | { "type": "library.adoption_purge" } & LibraryAdoptionPurge | { "type": "ledger.list" } & LedgerList | { "type": "ledger.check" } & LedgerCheck | { "type": "ledger.record" } & LedgerRecord | { "type": "ledger.undo" } & LedgerUndo | { "type": "proposal.list" } & ProposalList | { "type": "proposal.approve" } & ProposalApprove | { "type": "proposal.dismiss" } & ProposalDismiss | { "type": "proposal.rejected" } & ProposalRejected | { "type": "proposal.restore" } & ProposalRestore | { "type": "grant.create" } & GrantCreate | { "type": "grant.list" } & GrantList | { "type": "grant.pause" } & GrantPause | { "type": "grant.resume" } & GrantResume | { "type": "grant.revoke" } & GrantRevoke | { "type": "grant.narrow" } & GrantNarrow | { "type": "grant.undo_group" } & GrantUndoGroup | { "type": "job.list" } & JobList | { "type": "job.runs" } & JobRuns | { "type": "job.report" } & JobReport | { "type": "job.follow_up" } & JobFollowUp | { "type": "job.run" } & JobRun | { "type": "job.stop" } & JobStop | { "type": "job.pause" } & JobPause | { "type": "job.resume" } & JobResume | { "type": "job.edit" } & JobEdit | { "type": "job.save" } & JobSave | { "type": "job.create" } & JobCreate | { "type": "job.mark_read" } & JobMarkRead | { "type": "job.enable" } & JobEnable | { "type": "job.delete" } & JobDelete | { "type": "job.set_owner" } & JobSetOwner | { "type": "job.open" } & JobOpen | { "type": "job.set_pi_path" } & JobSetPiPath | { "type": "job.set_limits" } & JobSetLimits | { "type": "service.list" } & ServiceList | { "type": "service.logs" } & ServiceLogs | { "type": "service.start" } & ServiceStart | { "type": "service.stop" } & ServiceStop | { "type": "service.restart" } & ServiceRestart | { "type": "service.save" } & ServiceSave | { "type": "service.delete" } & ServiceDelete | { "type": "plugin.list" } & PluginList | { "type": "plugin.check" } & PluginCheck | { "type": "plugin.reload" } & PluginReload | { "type": "plugin.propose" } & PluginPropose | { "type": "plugin.approve" } & PluginApprove | { "type": "plugin.disable" } & PluginDisable | { "type": "plugin.revert" } & PluginRevert | { "type": "plugin.open" } & PluginOpen | { "type": "plugin.set_enabled" } & PluginSetEnabled | { "type": "plugin.pause_all" } & PluginPauseAll | { "type": "plugin.allow_hide_rows" } & PluginAllowHideRows | { "type": "plugin.action" } & PluginCall | { "type": "plugin.register_action" } & PluginRegisterAction | { "type": "plugin.report_error" } & PluginReportError | { "type": "plugin.prompt" } & PluginPrompt | { "type": "plugin.prompt_reply" } & PluginPromptReply | { "type": "plugin.exec" } & PluginExec | { "type": "plugin.exec_status" } & PluginExecStatus | { "type": "plugin.exec_cancel" } & PluginExecCancel | { "type": "plugin.bar_set" } & PluginBarSet | { "type": "plugin.bar_remove" } & PluginBarRemove | { "type": "plugin.style_set" } & PluginStyleSet | { "type": "plugin.style_clear" } & PluginStyleClear | { "type": "plugin.store" } & PluginStore;
/**
 * `arguments` without texts and secrets. A private reply isn't in it either.
 */
export type CommandEvent = { command: CommandName, by: Caller, ok: boolean, arguments?: JsonValue, code?: ErrorCode, };
/**
 * The name of every command.
 */
export type CommandName = "state.get" | "help" | "project.add" | "project.select" | "project.rename" | "project.forget_missing" | "project.rescan" | "workspace.open" | "workspace.forget" | "folder.set" | "worktree.list" | "worktree.remove" | "worktree.session" | "session.open" | "session.focus" | "session.show_none" | "session.next_needing_you" | "session.close" | "session.hide" | "session.pin" | "session.mark_unread" | "session.mark_all_read" | "session.info" | "session.search" | "shell.open" | "tab.close" | "tab.focus" | "tab.keep" | "tab.move" | "pane.split" | "pane.close" | "pane.focus" | "pane.resize" | "pane.equalize" | "pane.zoom" | "terminal.copy_selection" | "terminal.open_link" | "terminal.send_text" | "view.focus" | "view.layout" | "view.panel" | "view.panel_collapse" | "view.sidebar" | "view.fold" | "view.expand_row" | "view.sort" | "view.filter" | "view.left_tab" | "view.page" | "view.page_detail" | "home.show" | "home.start" | "home.pick_model" | "home.set_model" | "home.set_name" | "home.overview" | "notice.list" | "notice.mark_read" | "notice.clear" | "notice.post" | "confirm.accept" | "confirm.cancel" | "ask.answer" | "request.cancel" | "request.outcome" | "setting.set" | "policy.set" | "setup.open" | "setup.refresh_shell_env" | "app.quit" | "token.copy_control" | "update.check" | "update.skip" | "update.later" | "update.download" | "update.install" | "update.set_check" | "holder.replace" | "holder.recover" | "holder.restart" | "usage.refresh" | "usage.set" | "web.set_access" | "web.set_listen" | "web.pair" | "web.devices" | "web.revoke" | "machine.set_enabled" | "machine.set_reachable" | "machine.pair" | "machine.update" | "machine.repair" | "machine.remove" | "machine.rename" | "machine.connect" | "machine.open_page" | "agent.start" | "agent.resume" | "agent.stop" | "agent.restart" | "agent.reload" | "agent.reload_later" | "agent.rename" | "agent.move" | "agent.dismiss_banner" | "agent.send" | "agent.reply" | "agent.status" | "agent.list" | "agent.inbox" | "agent.mail_approve" | "agent.mail_cancel" | "agent.mail_drop" | "agent.mute" | "agent.held" | "wait" | "ask_user" | "agent.account.add" | "agent.account.remove" | "agent.account.rename" | "agent.account.set_default" | "agent.install" | "agent.configure" | "agent.configure_reset" | "agent.extension" | "agent.capabilities" | "agent.rule_list" | "agent.rule_set" | "agent.rule_approve" | "agent.rule_remove" | "agent.report" | "panel.set" | "panel.remove" | "panel.action" | "action_item.set" | "action_item.answer" | "comment.add" | "comment.edit" | "comment.delete" | "comment.resolve" | "comment.clear" | "comment.send" | "comment.keep" | "comment.list" | "comment.take" | "file.list" | "file.find" | "file.search" | "file.create" | "file.create_folder" | "file.move" | "file.copy" | "file.trash" | "file.restore" | "file.reveal" | "file.copy_path" | "file.open" | "file.show" | "files.expand" | "files.collapse_all" | "files.reveal" | "files.set_root" | "files.filter" | "files.hide_ignored" | "doc.open" | "doc.edit" | "doc.save" | "doc.reload" | "doc.keep" | "doc.compare" | "doc.undo" | "doc.redo" | "doc.close" | "doc.recover" | "doc.image" | "doc.state" | "doc.goto" | "doc.wrap" | "doc.open_markdown" | "doc.view_source" | "doc.scroll" | "doc.follow_link" | "changes.open" | "changes.list" | "changes.select" | "changes.stage" | "changes.unstage" | "changes.stage_hunk" | "changes.discard" | "changes.commit" | "changes.diff_file" | "dock.create" | "dock.list" | "dock.add_resource" | "dock.remove_resource" | "dock.recipe_save" | "dock.recipe_delete" | "browser.open" | "browser.navigate" | "browser.back" | "browser.forward" | "browser.reload" | "browser.stop" | "browser.tabs" | "browser.read" | "browser.screenshot" | "browser.wait" | "browser.console" | "browser.network" | "browser.click" | "browser.hover" | "browser.type" | "browser.press" | "browser.scroll" | "browser.select" | "browser.upload" | "browser.zoom" | "browser.find" | "browser.find_close" | "browser.edit" | "browser.devtools" | "browser.open_outside" | "browser.download" | "browser.answer_dialog" | "browser.answer_permission" | "browser.answer_popup" | "browser.answer_upload" | "browser.stop_agent" | "browser.take_over" | "app.open" | "app.list" | "app.restart" | "app.input" | "app.events" | "app.call" | "app.screenshot" | "app.inspect" | "memory.search" | "memory.open" | "memory.note" | "memory.forget" | "memory.pin" | "memory.lock" | "memory.move" | "memory.sql" | "memory.rebuild" | "memory.set_enabled" | "memory.set_retention" | "memory.link_projects" | "skill.list" | "skill.write" | "skill.lint" | "skill.graduate" | "skill.scope" | "skill.trust" | "skill.verify" | "skill.remove" | "skill.purge" | "skill.record_use" | "skill.adopt" | "subagent.list" | "subagent.set" | "subagent.create" | "subagent.clone" | "subagent.delete" | "subagent.archive" | "subagent.purge" | "subagent.adopt" | "library.instructions" | "library.instructions_set" | "library.instructions_adopt" | "library.instruction_plan" | "library.tools" | "library.tool_activate" | "library.tool_policy" | "library.prompt_create" | "library.template_save" | "library.template_apply" | "library.template_sync" | "library.template_unlink" | "library.adoptions" | "library.adoption_restore" | "library.adoption_purge" | "ledger.list" | "ledger.check" | "ledger.record" | "ledger.undo" | "proposal.list" | "proposal.approve" | "proposal.dismiss" | "proposal.rejected" | "proposal.restore" | "grant.create" | "grant.list" | "grant.pause" | "grant.resume" | "grant.revoke" | "grant.narrow" | "grant.undo_group" | "job.list" | "job.runs" | "job.report" | "job.follow_up" | "job.run" | "job.stop" | "job.pause" | "job.resume" | "job.edit" | "job.save" | "job.create" | "job.mark_read" | "job.enable" | "job.delete" | "job.set_owner" | "job.open" | "job.set_pi_path" | "job.set_limits" | "service.list" | "service.logs" | "service.start" | "service.stop" | "service.restart" | "service.save" | "service.delete" | "plugin.list" | "plugin.check" | "plugin.reload" | "plugin.propose" | "plugin.approve" | "plugin.disable" | "plugin.revert" | "plugin.open" | "plugin.set_enabled" | "plugin.pause_all" | "plugin.allow_hide_rows" | "plugin.action" | "plugin.register_action" | "plugin.report_error" | "plugin.prompt" | "plugin.prompt_reply" | "plugin.exec" | "plugin.exec_status" | "plugin.exec_cancel" | "plugin.bar_set" | "plugin.bar_remove" | "plugin.style_set" | "plugin.style_clear" | "plugin.store";
export type CommentAdd = { on: CommentOn, text: Text, session?: SessionId, };
export type CommentClear = { session: SessionId, };
export type CommentDelete = { comment: CommentId, };
export type CommentEdit = { comment: CommentId, text: Text, };
export type CommentId = `com_${number}` | `com_${number}@${string}`;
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
 * A part of Deckhand's own window.
 */
export type CommentOnWindow = { component: Line, file?: Line, role?: Line, label?: Line, details?: { [key in string]: JsonValue }, };
export type CommentReply = { comment: CommentId, };
export type CommentResolve = { comment: CommentId, resolved: boolean, };
export type CommentRow = { comment: CommentId, session: SessionId, what: Line, text: Text, resolved: boolean, has_crop: boolean, tab?: TabId, path?: string, line?: number, };
export type CommentSend = { session: SessionId, tab?: TabId, };
/**
 * For the prompt that is being sent. They are gone once the agent says it took them.
 */
export type CommentTake = { max?: number, };
export type CommentTakeReply = { count: number, more: number, attachment?: AttachmentId, text?: Text, images?: Array<HostPath>, };
/**
 * What becomes of unsent comments on something that closes.
 */
export type CommentsFate = "send" | "drop";
export type CommentsTakenFact = { attachment: AttachmentId, };
export type CompactionFact = { automatic: boolean, };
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
export type ConfirmAccept = { ask: AskId, token: Secret, };
export type ConfirmCancel = { ask: AskId, };
export type ContextFact = { used: number, window: number, };
/**
 * `estimated`: Deckhand counted, the harness didn't say.
 */
export type ContextUse = { used: number, window: number, estimated: boolean, at: Wall, };
/**
 * What an agent may handle. In order: each includes those before it.
 */
export type Control = "own_work" | "workspace" | "deckhand";
export type ControlSetting = { role: AgentRole, needed: Control, };
export type ConversationFact = { conversation: ConversationId, file?: HostPath, folder?: HostPath, resumed?: boolean, permission_mode?: Line, };
export type ConversationId = `conv_${string}` | `conv_${string}@${string}`;
export type ConversationRow = { conversation: ConversationId, harness: HarnessId, title: Line, changed: Wall, pinned: boolean, hidden: boolean, project?: ProjectId, folder?: FileArg, account?: AccountName, model?: Line, };
/**
 * Marked as hidden. The window clears it again after `clear_ms`, if it is still what it put there.
 */
export type CopySecret = { secret: Secret, clear_ms: number, };
export type CopySelection = { tab: TabId, };
export type CopyText = { text: Text, };
/**
 * What this core can do that another build of the same protocol can't. None yet.
 */
export type CoreAbility = "none";
/**
 * `epoch`: of this run, as in every `ViewRev`. `managed`: installed by Deckhand, so it can be updated.
 */
export type CoreInfo = { machine: MachineId, name: Line, epoch: number, os: Line, arch: Line, managed: boolean, version?: Line, runs_without_login?: boolean, };
/**
 * What the core sends.
 */
export type CoreMessage = { "type": "welcome" } & Welcome | { "type": "refused" } & Refused | { "type": "result" } & ResultMessage | { "type": "finished" } & Finished | { "type": "view.full" } & ViewFull | { "type": "view.delta" } & ViewDelta | { "type": "terminal.attached" } & TerminalAttached | { "type": "terminal.gone" } & TerminalGone | { "type": "event" } & Event | { "type": "missed" } & Missed | { "type": "news" } & NewsMessage | { "type": "plugin.bundles" } & PluginBundles | { "type": "call" } & Call | { "type": "toast" } & Toast | { "type": "pong" } & Pong;
export type CountReply = { count: number, };
/**
 * What happens when an agent uses a capability. In order: a later one allows more.
 */
export type Decision = "deny" | "ask" | "allow";
export type DeskView = { home_open: boolean, left_tab: LeftTab, project?: ProjectId, session?: SessionId, tab?: TabId, back_to?: SessionId, };
/**
 * What a client needs besides the sentence, to offer a way on.
 */
export type Detail = { "kind": "quota" } & QuotaDetail | { "kind": "room" } & RoomDetail | { "kind": "present" } & PresentDetail | { "kind": "choice" } & ChoiceDetail | { "kind": "answered" } & AnsweredDetail;
export type DetailPage = "plugins" | "services";
export type DeviceId = `dev_${string}` | `dev_${string}@${string}`;
export type DialogClosedFact = { dialog: Line, };
export type DialogOpenedFact = { dialog: Line, question: Line, };
/**
 * `note`: why it isn't all of it.
 */
export type DiffView = { text: string, loading: boolean, note?: Line, };
export type Direction = "left" | "right" | "up" | "down";
export type DiskHas = { hash: Sha256, };
export type DiskHasNothing = Record<symbol, never>;
export type DiskState = "same" | "changed" | "missing";
export type DocAtPath = { path: FileArg, };
export type DocChange = { at: number, delete: number, insert: string, };
export type DocClose = { doc: DocId, tab?: TabId, losing?: number, };
export type DocCloseReply = { closed: boolean, };
export type DocCompare = { doc: DocId, with: CompareWith, };
export type DocCompareReply = { with: CompareWith, text: string, };
/**
 * The user's decision about one unsaved document, for the revision they saw. If the text changed since,
 * it doesn't count, and they are asked again.
 */
export type DocDecision = { doc: DocId, rev: number, then: UnsavedFate, };
/**
 * Against the text at `base_rev`: places in bytes, in order, not overlapping.
 */
export type DocEdit = { doc: DocId, base_rev: number, changes: Array<DocChange>, group?: number, };
export type DocEditReply = { rev: number, rebased: boolean, };
export type DocFollowLink = { tab: TabId, url: Line, };
export type DocGoto = { tab: TabId, line: number, column?: number, };
export type DocId = `doc_${number}` | `doc_${number}@${string}`;
/**
 * An image the document shows, by the text that names it there. See `image`.
 */
export type DocImage = { doc: DocId, source: string, };
/**
 * The image's bytes follow as data on `channel`, then its close.
 */
export type DocImageReply = { channel: number, kind: ImageKind, bytes: number, hash: Sha256, };
export type DocInTab = { tab: TabId, };
export type DocKeep = { doc: DocId, };
export type DocOpen = { target: DocTarget, attach?: boolean, interactive?: boolean, };
/**
 * Without `path`: Deckhand's own guide.
 */
export type DocOpenMarkdown = { path?: FileArg, session?: SessionId, anchor?: Line, };
/**
 * The whole text at `rev`. `serial` is this client's own, for the order of edits at one place;
 * `mine` the last revision made of an edit of this client, so it knows whether a lost one was taken.
 */
export type DocOpenReply = { doc: DocId, rev: number, saved_rev: number, line_end: LineEnd, readonly: boolean, text: string, serial: number, oldest_base: number, mine?: number, };
export type DocRecover = { copy: Line, action: RecoverAction, };
export type DocRecoverReply = { doc?: DocId, text?: string, disk?: string, diverged?: boolean, };
export type DocRedo = { doc: DocId, };
/**
 * `losing`: the unsaved revision the user agreed to lose.
 */
export type DocReload = { doc: DocId, losing?: number, };
export type DocRevReply = { rev: number, };
/**
 * It has unsaved text exactly when `rev` isn't `saved_rev`.
 */
export type DocRow = { doc: DocId, path: FileArg, rev: number, saved_rev: number, disk: DiskState, line_end: LineEnd, readonly: boolean, language?: Line, recovered?: Line, };
/**
 * `replacing`: what is on disk, as the user saw it when they chose to write over it.
 */
export type DocSave = { doc: DocId, rev: number, replacing?: OnDisk, };
export type DocScroll = { tab: TabId, anchor?: Line, line?: number, };
export type DocState = { doc: DocId, };
export type DocStateReply = { doc: DocId, path: HostPath, rev: number, saved_rev: number, line_end: LineEnd, readonly: boolean, disk: DiskState, language?: Line, line?: number, column?: number, };
export type DocTab = { view: DocView, path: FileArg, doc?: DocId, };
export type DocTarget = { "kind": "path" } & DocAtPath | { "kind": "tab" } & DocInTab;
export type DocUndo = { doc: DocId, };
export type DocView = "editor" | "page" | "image" | "diff";
export type DocViewSource = { tab: TabId, source: boolean, };
export type DocWrap = { tab: TabId, on: boolean, };
export type DockAddResource = { dock: DockId, resource: DockResource, };
export type DockCreate = { name?: Line, resources?: Array<DockResource>, recipe?: RecipeId, open?: boolean, };
export type DockId = `dock_${string}` | `dock_${string}@${string}`;
export type DockList = { query?: Line, };
export type DockListReply = { docks: Array<DockRow>, recipes: Array<RecipeRow>, };
export type DockMethod = "worktree" | "copy" | "symlink";
export type DockRecipeDelete = { recipe: RecipeId, };
export type DockRecipeSave = { name: Line, resources: Array<DockResource>, recipe?: RecipeId, description?: Line, tools?: Array<ToolChoice>, };
export type DockRemoveResource = { dock: DockId, alias: Line, };
export type DockReply = { dock: DockId, project?: ProjectId, session?: SessionId, };
export type DockResource = { alias: Line, method: DockMethod, source: FileArg, branch?: Line, };
export type DockRow = { dock: DockId, name: Line, created: Wall, resources: Array<DockResource>, project?: ProjectId, recipe?: RecipeId, folder?: HostPath, };
/**
 * It was done, and there is nothing to add.
 */
export type Done = Record<symbol, never>;
export type DownloadAction = "accept" | "refuse" | "cancel" | "open" | "reveal" | "clear";
export type DownloadId = `dl_${number}` | `dl_${number}@${string}`;
export type DownloadRow = { download: DownloadId, name: Line, received: number, done: boolean, total?: number, failed?: Line, asks_first?: boolean, };
export type EditAction = "undo" | "redo" | "cut" | "copy" | "paste" | "select_all";
export type EntryKind = "file" | "folder" | "link";
/**
 * Why something was refused.
 */
export type ErrorCode = "bad_message" | "unknown_command" | "bad_arguments" | "too_large" | "mixed_machines" | "request_reused" | "hello_first" | "unknown_token" | "not_deckhand" | "client_outdated" | "core_outdated" | "window_too_old" | "not_accepting" | "too_many_links" | "not_found" | "wrong_kind" | "stale" | "already_exists" | "already_done" | "not_now" | "busy" | "queue_full" | "rate_limited" | "not_permitted" | "out_of_reach" | "user_only" | "given_less" | "unattended" | "switched_off" | "declined" | "confirmation_expired" | "no_sandbox" | "timeout" | "cancelled" | "gone" | "already_answered" | "expired" | "no_window" | "browser_not_here" | "machine_offline" | "machine_outdated" | "not_installed" | "signed_out" | "unsupported" | "quota_exhausted" | "cant_narrow" | "missing_tools" | "project_choice_gone" | "wait_cycle" | "muted" | "taken_over" | "no_access" | "credentials_file" | "outside_project" | "not_readable" | "conflict" | "unsaved_changes" | "disk_full" | "not_in_document" | "not_an_image" | "holds_secret" | "hostile_text" | "forgotten" | "similar_exists" | "no_room" | "locked" | "covered" | "disabled" | "sensitive_field" | "user_has_control" | "page_changed" | "page_not_allowed" | "app_not_responding" | "interrupted" | "internal" | "unrecognised";
/**
 * `seq` goes up by one with every event of this run of the core, those that this client doesn't get included.
 */
export type Event = { seq: number, at: Wall, what: Happened, };
export type EventName = "command" | "session.opened" | "session.closed" | "session.focused" | "tab.exited" | "agent.changed" | "turn.finished" | "prompt.submitted" | "service.changed" | "job.finished" | "notice.posted" | "plugin.action" | "plugin.exec_done" | "core.tick";
/**
 * `since`: the last event the client has, to be sent those it missed.
 */
export type EventsSubscribe = { only?: Array<EventName>, session?: SessionId, project?: ProjectId, harness?: HarnessId, since?: number, };
export type EventsUnsubscribe = Record<symbol, never>;
export type ExecArgv = { argv: Array<string>, };
export type ExecCommand = { "kind": "argv" } & ExecArgv | { "kind": "shell" } & ExecShell;
export type ExecId = `exec_${number}` | `exec_${number}@${string}`;
export type ExecReply = { exec: ExecId, state: ExecState, };
export type ExecShell = { line: Text, };
export type ExecState = "queued" | "running" | "done";
export type ExecStatusReply = { exec: ExecId, state: ExecState, code?: number, signal?: number, timed_out?: boolean, cancelled?: boolean, truncated?: boolean, duration_ms?: number, stdout?: string, stderr?: string, };
export type Exited = { outcome: Outcome, };
/**
 * What happened, as an integration saw it. Never a state: that is worked out in the core.
 */
export type Fact = { "fact": "conversation" } & ConversationFact | { "fact": "model" } & ModelFact | { "fact": "turn_began" } & TurnBeganFact | { "fact": "turn_ended" } & TurnEndedFact | { "fact": "task_began" } & TaskBeganFact | { "fact": "task_output" } & TaskOutputFact | { "fact": "task_ended" } & TaskEndedFact | { "fact": "tasks" } & TasksFact | { "fact": "dialog_opened" } & DialogOpenedFact | { "fact": "dialog_closed" } & DialogClosedFact | { "fact": "todos" } & TodosFact | { "fact": "context" } & ContextFact | { "fact": "compacted" } & CompactionFact | { "fact": "usage" } & UsageFact | { "fact": "quota_exhausted" } & QuotaFact | { "fact": "comments_taken" } & CommentsTakenFact;
/**
 * What only this client knows of itself, whenever it changes. A hint, too.
 */
export type Facts = { focused: boolean, hidden: boolean, usage_visible?: boolean, light?: boolean, scale?: number, fps?: number, };
export type Failed = { code: ErrorCode, message?: Line, };
export type FallbackSetting = { model?: Line, };
export type FileArg = string;
export type FileCopy = { from: FileArg, to: FileArg, unique?: boolean, };
export type FileCopyPath = { path: FileArg, };
export type FileCopyReply = { path: HostPath, copied: number, skipped: number, };
export type FileCreate = { path: FileArg, };
export type FileCreateFolder = { path: FileArg, };
export type FileEntry = { name: string, kind: EntryKind, git?: GitState, };
export type FileFind = { query: Line, root?: FileArg, limit?: number, };
export type FileFindReply = { root: HostPath, paths: Array<string>, more: number, loading: boolean, };
export type FileList = { path: FileArg, ignored?: boolean, unless?: Sha256, };
/**
 * `entries` is left out if the folder is as `unless` said.
 */
export type FileListReply = { path: HostPath, hash: Sha256, entries?: Array<FileEntry>, };
export type FileMove = { from: FileArg, to: FileArg, };
export type FileOpen = { path: FileArg, line?: number, column?: number, session?: SessionId, preview?: boolean, background?: boolean, };
export type FileRestore = { trash: TrashId, };
export type FileReveal = { path: FileArg, };
/**
 * In the checkout this client shows. An empty text clears the results.
 */
export type FileSearch = { text: Line, };
/**
 * Beside the user's view, for an agent that wants to show something.
 */
export type FileShow = { path: FileArg, line?: number, anchor?: Line, session?: SessionId, };
export type FileShowReply = { tab: TabId, session: SessionId, path: HostPath, already_open: boolean, };
export type FileTrash = { paths: Array<FileArg>, };
export type FileTrashReply = { trashed: Array<TrashId>, };
export type FilesCollapseAll = { root: FileArg, };
export type FilesExpand = { path: FileArg, expanded: boolean, };
export type FilesFilter = { text: Line, };
export type FilesHideIgnored = { hide: boolean, };
/**
 * The window's watcher saw these change.
 */
export type FilesNews = { paths: Array<FileArg>, };
export type FilesReveal = { path?: FileArg, tab?: TabId, };
/**
 * Without `path`: the project's own folder again.
 */
export type FilesSetRoot = { path?: FileArg, base?: FileArg, };
export type FilesView = { root: FileArg, checkouts: Array<CheckoutRow>, expanded: Array<FileArg>, hide_ignored: boolean, filter: Line, page: number, changes: Array<ChangeRow>, loading: boolean, default_branch?: Line, selected?: ChangedFile, diff?: DiffView, search?: SearchView, };
/**
 * How a command ended. Exactly one of these for each request, whatever happens meanwhile.
 */
export type Final = { "end": "ok", reply: JsonValue, } | { "end": "refused", refusal: Refusal, };
export type Finally = { answer: Final, };
export type Finished = { id: RequestId, serial: number, needs: ViewRev, answer: Final, };
export type FlagsSetting = { flags?: Line, };
/**
 * The folders Deckhand keeps the user's things in.
 */
export type FolderKind = "main" | "chats" | "jobs" | "memory";
export type FolderSet = { folder: FolderKind, path: HostPath, create?: boolean, };
export type ForEveryHarness = Record<symbol, never>;
export type ForOneHarness = { harness: HarnessId, };
/**
 * The chat where it was said stays, and this says which.
 */
export type ForgetReply = { note: NoteId, change: ChangeId, still_in?: Array<ConversationId>, };
export type GitState = "clean" | "modified" | "added" | "deleted" | "renamed" | "untracked" | "ignored" | "conflicted";
/**
 * `steer`: into the turn that runs, instead of after it.
 */
export type GivePrompt = { text: Text, wake: boolean, steer: boolean, images?: Array<ImageData>, from?: MailId, };
export type GoTo = { tab: TabId, line?: number, column?: number, anchor?: Line, };
export type GrantAction = "layout" | "theme" | "keybinding" | "plugin_source" | "skill" | "subagent" | "instructions" | "memory";
export type GrantCreate = { harness: HarnessId, profile: Line, actions: Array<GrantAction>, targets: Array<Line>, lasts: GrantLasts, };
export type GrantGroupRow = { group: ChangeId, grant: GrantId, target: Line, opened: Wall, changes: number, undone: boolean, };
export type GrantId = `grant_${string}` | `grant_${string}@${string}`;
export type GrantLasts = "once" | "session" | "until_revoked";
export type GrantList = { ended_too?: boolean, };
export type GrantNarrow = { grant: GrantId, actions?: Array<GrantAction>, targets?: Array<Line>, };
export type GrantPause = { grant: GrantId, };
export type GrantReply = { grant: GrantId, };
export type GrantResume = { grant: GrantId, };
export type GrantRevoke = { grant: GrantId, };
export type GrantRow = { grant: GrantId, harness: HarnessId, profile: Line, actions: Array<GrantAction>, targets: Array<Line>, lasts: GrantLasts, state: GrantState, created: Wall, last_used?: Wall, ended?: Wall, };
export type GrantState = "active" | "paused" | "suspended" | "ended";
export type GrantUndoGroup = { group: ChangeId, };
export type GrantsReply = { grants: Array<GrantRow>, groups: Array<GrantGroupRow>, };
/**
 * A terminal's size: columns and rows, and a cell in pixels of the screen.
 */
export type Grid = { cols: number, rows: number, cell_w: number, cell_h: number, };
/**
 * Something that happened, for whoever listens. What is so now is in the views.
 */
export type Happened = { "event": "command" } & CommandEvent | { "event": "session.opened" } & SessionOpened | { "event": "session.closed" } & SessionClosed | { "event": "session.focused" } & SessionFocused | { "event": "tab.exited" } & TabExited | { "event": "agent.changed" } & AgentChanged | { "event": "turn.finished" } & TurnFinished | { "event": "prompt.submitted" } & PromptSubmitted | { "event": "service.changed" } & ServiceChanged | { "event": "job.finished" } & JobFinished | { "event": "notice.posted" } & NoticePosted | { "event": "plugin.action" } & PluginActionEvent | { "event": "plugin.exec_done" } & PluginExecDone | { "event": "core.tick" } & Tick;
export type HarnessId = "pi" | "claude" | "codex" | "antigravity" | "copilot" | (string & {});
/**
 * `can`: what its adapter says it can do, by the operation's name.
 */
export type HarnessRow = { harness: HarnessId, name: Line, installed: boolean, can: { [key in string]: Support }, version?: Line, notes?: Array<Line>, };
export type HarnessSetting = { "kind": "model" } & ModelSetting | { "kind": "flags" } & FlagsSetting | { "kind": "account" } & AccountSetting | { "kind": "fallback" } & FallbackSetting | { "kind": "skip_permissions" } & SkipPermissionsSetting | { "kind": "use" } & UseSetting;
export type HeldAction = "send_first" | "drop_all";
export type HeldText = { text: Text, at: Wall, from?: AgentId, };
/**
 * `version`: of the client's own program; a development build has none.
 */
export type Hello = { protocol: Protocol, client: Client, version?: Line, resume?: Resume, };
export type Help = { command?: Line, };
export type HelpReply = { commands: Array<HelpRow>, };
/**
 * A command this caller may use.
 */
export type HelpRow = { command: CommandName, about: string, arguments?: JsonValue, };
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
export type HomeOverview = Record<symbol, never>;
export type HomeOverviewReply = { proposals: number, drafts: number, plugins_waiting: number, jobs_unread: number, memory_indexing: boolean, main_folder?: HostPath, };
export type HomePickModel = Record<symbol, never>;
/**
 * Without a model: the harness's own.
 */
export type HomeSetModel = { model?: Line, thinking?: Line, };
export type HomeSetName = { name: Line, };
export type HomeShow = { open: boolean, };
export type HomeStart = Record<symbol, never>;
export type HostPath = string;
export type Idle = Record<symbol, never>;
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
export type InstructionMode = "inherit" | "append" | "replace";
export type InstructionPlanReply = { plans: Array<InstructionPlanRow>, };
export type InstructionPlanRow = { harness: HarnessId, layers: Array<Line>, text: Text, digest: Sha256, up_to_date: boolean, to?: HostPath, failed?: Line, };
export type InstructionReply = { path: HostPath, hash: Sha256, change?: ChangeId, proposal?: ProposalId, backup?: AdoptionId, };
export type InstructionRow = { target: InstructionTarget, mode: InstructionMode, path: HostPath, text: Text, hash: Sha256, tokens: number, };
export type InstructionTarget = { "kind": "everyone" } & ForEveryHarness | { "kind": "harness" } & ForOneHarness;
export type InstructionsReply = { files: Array<InstructionRow>, native: Array<NativeRow>, };
/**
 * What an integration says of itself when it connects: which it is, and the tools it really
 * registered. The core compares them with what it ships, and shows a session that needs a restart.
 */
export type Integration = { harness: HarnessId, version: Line, tools: Array<Line>, abilities: Array<IntegrationAbility>, };
/**
 * What an integration can do for Deckhand beyond reporting.
 */
export type IntegrationAbility = "prompt" | "notices" | "reload" | "rename" | "panels" | "images";
/**
 * Deckhand's part inside an agent.
 */
export type IntegrationHello = { token: Secret, integration: Integration, };
export type InterruptTurn = Record<symbol, never>;
export type JobCreate = { name?: Line, schedule?: Line, prompt?: Text, folder?: FileArg, owner?: JobOwner, };
export type JobDelete = { job: JobId, };
/**
 * The form, for this job or a new one.
 */
export type JobEdit = { open: boolean, job?: JobId, owner?: JobOwner, };
export type JobEnable = { job: JobId, on: boolean, };
export type JobFinished = { job: JobId, name: Line, run: RunRow, };
export type JobFollowUp = { job: JobId, run?: RunId, };
export type JobId = string;
export type JobList = { unread_only?: boolean, };
export type JobListReply = { jobs: Array<JobRow>, paused: boolean, unread: number, folder?: HostPath, };
export type JobMarkRead = { job?: JobId, run?: RunId, handled?: boolean, };
export type JobOfProject = { project: ProjectId, };
export type JobOpen = { job: JobId, what: JobPart, };
export type JobOwner = { "kind": "project" } & JobOfProject | { "kind": "atlas" } & OwnedByAtlas | { "kind": "chats" } & OwnedByChats;
export type JobPart = "note" | "report" | "run_folder";
export type JobPause = { job?: JobId, };
export type JobReply = { job: JobId, path?: HostPath, run?: RunId, };
/**
 * Without `run`: the last one.
 */
export type JobReport = { job: JobId, run?: RunId, };
export type JobReportReply = { run: RunRow, text: Text, };
export type JobResume = { job?: JobId, };
export type JobRow = { job: JobId, name: Line, schedule: Line, enabled: boolean, paused: boolean, running: boolean, queued: boolean, unread: boolean, owner?: JobOwner, owner_name?: Line, next?: Wall, last?: RunRow, paused_why?: Line, broken?: Line, warnings?: Array<Line>, path?: HostPath, project?: ProjectId, };
export type JobRun = { job: JobId, };
export type JobRuns = { job: JobId, limit?: number, };
export type JobRunsReply = { runs: Array<RunRow>, };
/**
 * `hash`: of the text it was made from.
 */
export type JobSave = { text: Text, job?: JobId, hash?: Sha256, };
/**
 * 0 switches one off. The last three stop a job that went wrong, and can't be switched off.
 */
export type JobSetLimits = { run_usd?: number, run_seconds?: number, run_turns?: number, day_usd?: number, week_usd?: number, month_usd?: number, at_once?: number, same_call?: number, silent_seconds?: number, failures?: number, };
export type JobSetOwner = { job: JobId, owner?: JobOwner, };
export type JobSetPiPath = { path?: HostPath, };
/**
 * Without `job`: every job that runs.
 */
export type JobStop = { job?: JobId, };
export type JobsView = { jobs: Array<JobRow>, paused: boolean, unread: number, limits: JobSetLimits, no_folder?: boolean, limit_reached?: boolean, };
export type JsonValue = number | string | boolean | Array<JsonValue> | { [key in string]: JsonValue } | null;
export type LedgerCheck = { kind?: LedgerKind, };
export type LedgerCheckReply = { checked: number, changed_outside: Array<Line>, };
export type LedgerKind = "plugin" | "skill" | "memory" | "prompt" | "tools" | "grant" | "settings";
export type LedgerList = { kind?: LedgerKind, limit?: number, after?: ChangeId, };
export type LedgerRecord = { kind: LedgerKind, path: FileArg, why?: Line, summary?: Line, };
export type LedgerReply = { changes: Array<LedgerRow>, recovered?: Line, };
export type LedgerRow = { change: ChangeId, kind: LedgerKind, state: LedgerState, path: Line, by: Caller, at: Wall, undoable: boolean, why?: Line, summary?: Line, };
export type LedgerState = "active" | "pending" | "reverted" | "changed_outside";
export type LedgerUndo = { what: UndoWhat, };
export type LeftTab = "sessions" | "files" | "jobs" | "tools" | "project_settings" | "docks" | "all_jobs" | "inventory" | "plugins" | "services";
/**
 * How careful Deckhand is. In order: a later one allows more. It holds beside a matrix that was changed
 * by hand, for the rules that no matrix loosens.
 */
export type Level = "strict" | "balanced" | "free";
export type LevelSetting = { needed: Level, };
export type LibraryAdoptionPurge = { backup: AdoptionId, };
export type LibraryAdoptionRestore = { backup: AdoptionId, remove_copy?: boolean, overwrite?: boolean, };
export type LibraryAdoptions = Record<symbol, never>;
/**
 * What each harness is told, and with `apply` writes it where they read it.
 */
export type LibraryInstructionPlan = { project?: ProjectId, harness?: HarnessId, apply?: boolean, };
export type LibraryInstructions = Record<symbol, never>;
export type LibraryInstructionsAdopt = { source: FileArg, harness: InstructionTarget, mode?: InstructionMode, archive_source?: boolean, digest?: Sha256, links_too?: boolean, };
export type LibraryInstructionsSet = { harness: InstructionTarget, text?: Text, mode?: InstructionMode, hash?: Sha256, };
export type LibraryPromptCreate = { harness: HarnessId, name: Line, scope: ProfileScope, from?: Line, };
export type LibraryTemplateApply = { template: TemplateId, project: ProjectId, pinned?: boolean, preview?: boolean, };
export type LibraryTemplateSave = { name: Line, harness: HarnessId, template?: TemplateId, model?: Line, choices?: Array<ToolChoice>, created_from?: ProjectId, sync?: boolean, };
export type LibraryTemplateSync = { template: TemplateId, preview?: boolean, };
export type LibraryTemplateUnlink = { project: ProjectId, };
export type LibraryToolActivate = { choices: Array<ToolChoice>, project?: ProjectId, };
export type LibraryToolPolicy = { managed_only: Inherited, project?: ProjectId, };
export type LibraryTools = { project?: ProjectId, harness?: HarnessId, model?: Line, kind?: Line, trace?: Line, compare?: boolean, };
export type LibraryView = { skills: Array<SkillRow>, subagents: Array<ProfileRow>, native: Array<NativeRow>, loading: boolean, };
/**
 * What it would take to allow what was refused: `setting` and every one in `also`, in this order, since a
 * preset sets the others anew.
 */
export type Lift = { setting: SettingRef, also: Array<SettingRef>, capability?: Capability, };
export type LimitUse = { percent: number, resets?: Wall, };
export type Line = string;
export type LineEnd = "lf" | "crlf";
export type LintReply = { problems: Array<Line>, };
export type ListedApp = { name: Line, };
export type LoadedEvent = Record<symbol, never>;
export type LogLevel = "debug" | "info" | "warning" | "error";
export type LogStream = "current" | "previous";
/**
 * Deckhand's own commands changed something in these folders: look again now.
 */
export type LookAgain = { paths: Array<HostPath>, };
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
export type MachineReply = { machine: MachineId, };
/**
 * Of another machine's words only what was cleaned.
 */
export type MachineRow = { machine: MachineId, name: Line, state: MachineState, os: Line, arch: Line, version?: Line, problem?: Line, doing?: Line, can_update?: boolean, starts_at_login?: boolean, seen?: Wall, };
export type MachineSetEnabled = { on: boolean, };
export type MachineSetReachable = { on: boolean, };
export type MachineStart = { machine: MachineId, rows: Array<StartRow>, };
export type MachineState = "here" | "connecting" | "online" | "stale" | "reconnecting" | "offline" | "needs_login" | "needs_update" | "not_installed" | "refused" | "unsupported" | "updating";
export type MachineUpdate = { machine: MachineId, cancel?: boolean, };
export type MailId = `mail_${number}` | `mail_${number}@${string}`;
export type MailNews = { mail: MailId, from: AgentId, title: Line, text: Text, expects_reply: boolean, };
export type MailRow = { mail: MailId, from: AgentId, title: Line, bytes: number, state: MailState, expects_reply: boolean, text?: Text, expires?: Wall, };
export type MailState = "queued" | "awaiting_approval" | "delivered" | "read" | "answered" | "expired" | "cancelled" | "dropped";
export type ManifestAction = { id: Line, title: Line, subtitle?: Line, shortcut?: Line, };
/**
 * Which events its worker hears. Without any: every one it may read.
 */
export type ManifestEvent = { event: Line, };
export type ManifestLinkHandler = { id: Line, pattern: Line, action?: Line, pane?: Line, };
export type ManifestPane = { id: Line, title: Line, kind: PaneKind, entry?: Line, argv?: Array<string>, folder?: Line, placement?: Line, };
/**
 * The dot of a tab, session or project: the strongest of what is inside. In order, strongest first.
 */
export type Mark = "waiting" | "error" | "unseen" | "question" | "working" | "exited" | "quiet";
export type MemoryForget = { note: NoteRef, };
/**
 * `open`: what `memory.open` takes.
 */
export type MemoryHit = { open: MemoryRef, kind: MemoryKind, title: Line, snippet: string, date: Wall, owner?: NoteOwner, owner_name?: Line, harness?: HarnessId, project?: ProjectId, turns?: number, failed_calls?: number, };
export type MemoryKind = "notes" | "chats" | "skills";
/**
 * Each project's agents see the other's chats and notes.
 */
export type MemoryLinkProjects = { project: ProjectId, other: ProjectId, linked: boolean, };
export type MemoryLock = { note: NoteRef, locked: boolean, };
export type MemoryMove = { note: NoteRef, owner: NoteOwner, };
/**
 * `error`: the exact error this answers. `pin`: at every start. `keep_both`: a similar one stays.
 */
export type MemoryNote = { text: Text, replace?: NoteRef, keep_both?: boolean, error?: Text, pin?: boolean, owner?: NoteOwner, };
export type MemoryOpen = { what: MemoryRef, tools?: boolean, after?: Line, };
export type MemoryOpenReply = { what: MemoryRef, title: Line, text: string, date: Wall, note?: NoteRow, after?: Line, turns?: Array<TurnRow>, };
export type MemoryPin = { note: NoteRef, pinned: boolean, };
export type MemoryRebuild = { from_scratch?: boolean, };
export type MemoryRef = `note_${string}` | `skill_${string}` | `conv_${string}` | `sess_${string}`;
/**
 * Without words: chats, newest first.
 */
export type MemorySearch = { words?: Line, only?: MemoryKind, project?: ProjectId, since?: Wall, until?: Wall, harness?: HarnessId, model?: Line, errors?: boolean, after?: Line, limit?: number, };
/**
 * `nowhere`: words that matched nothing at all. `indexed`: how much of everything was searched, in
 * thousandths, while the index is being built.
 */
export type MemorySearchReply = { hits: Array<MemoryHit>, nowhere?: Array<Line>, after?: Line, indexed?: number, };
export type MemorySetEnabled = { on: boolean, };
/**
 * How long chats stay in the index; 0 for no limit.
 */
export type MemorySetRetention = { days: number, };
/**
 * Without a query: the tables there are.
 */
export type MemorySql = { query?: Text, limit?: number, };
/**
 * These events are gone. The views say how everything is.
 */
export type Missed = { from: number, to: number, };
export type ModelFact = { model: Line, provider?: Line, thinking?: Line, };
export type ModelSetting = { model?: Line, thinking?: Line, };
export type Modifier = "alt" | "control" | "meta" | "shift";
export type MouseButton = "left" | "middle" | "right";
export type NamedSetting = { name: SettingName, };
/**
 * A skill, subagent or instruction file that a harness keeps itself.
 */
export type NativeRow = { name: Line, harness: HarnessId, path: HostPath, in_deckhand: boolean, can_archive: boolean, description?: Line, account?: Line, is_link?: boolean, };
export type NavigationView = { left_open: boolean, right_open: boolean, left_width: number, right_width: number, sidebar: SidebarView, folded: Array<SidebarSection>, sort: { [key in SidebarSection]?: SortBy }, focus?: Line, filter?: SidebarFilter, panels?: Array<Line>, collapsed_panels?: Array<Line>, expanded?: Array<FileArg>, page?: DetailPage, plugin?: PluginId, service?: ServiceId, };
export type NeedingYouReply = { session?: SessionId, tab?: TabId, };
/**
 * The user has to agree first. A client that may ask them has the token, and sends `confirm.accept`
 * with it. Then, or when they don't, `finished` follows.
 */
export type NeedsConfirmation = { ask: AskId, summary: Text, token?: Secret, detail?: Text, };
export type NeedsUser = { ask: AskId, };
/**
 * `seq` counts up for each agent. It confirms what it was shown by the last one, and sees one twice
 * only with the same number.
 */
export type News = { seq: number, at: Wall, news: NewsItem, };
/**
 * Something an agent is told, by `wait` or as a notice, never both.
 */
export type NewsItem = { "kind": "task" } & TaskNews | { "kind": "agent" } & AgentNews | { "kind": "reply" } & ReplyNews | { "kind": "mail" } & MailNews | { "kind": "answer" } & AnswerNews | { "kind": "time" } & TimeNews;
export type NewsMessage = { news: Array<News>, };
/**
 * The agent was shown all news up to this one.
 */
export type NewsSeen = { seq: number, };
export type NoAnswer = Record<symbol, never>;
export type NoteId = `note_${string}` | `note_${string}@${string}`;
/**
 * Whose a note is, and so who finds it.
 */
export type NoteOwner = { "kind": "everyone" } & OwnedByEveryone | { "kind": "project" } & OwnedByProject | { "kind": "folder" } & OwnedByFolder | { "kind": "unknown" } & OwnerUnknown;
export type NoteRef = `note_${string}#${string}`;
export type NoteReply = { note: NoteRef, owner: NoteOwner, change?: ChangeId, };
export type NoteRow = { note: NoteRef, text: Text, date: Wall, owner: NoteOwner, author: Caller, pinned: boolean, locked: boolean, owner_name?: Line, chats?: Array<ConversationId>, error?: Text, };
export type NoticeClear = Record<symbol, never>;
export type NoticeId = `ntc_${number}` | `ntc_${number}@${string}`;
export type NoticeKind = "finished" | "waiting" | "error" | "exited" | "job" | "service" | "plugin" | "agent";
export type NoticeList = { limit?: number, after?: NoticeId, };
export type NoticeListReply = { unread: number, notices: Array<NoticeRow>, next?: NoticeId, };
export type NoticeMarkRead = { notice?: NoticeId, session?: SessionId, };
export type NoticePost = { title: Line, summary?: Line, kind?: NoticeKind, session?: SessionId, };
export type NoticePosted = { kind: NoticeKind, title: Line, summary?: Line, session?: SessionId, tab?: TabId, };
export type NoticeRow = { notice: NoticeId, kind: NoticeKind, title: Line, at: Wall, read: boolean, summary?: Line, session?: SessionId, tab?: TabId, job?: JobId, service?: ServiceId, plugin?: PluginId, };
export type NotificationSettings = { finished?: NotifyBy, waiting?: NotifyBy, errors?: NotifyBy, jobs?: NotifyBy, dock_badge?: boolean, };
export type NotificationsView = { unread: number, rows: Array<NoticeRow>, };
/**
 * The system's notification, with its sound.
 */
export type Notify = { title: Line, body: Line, sound: boolean, session?: SessionId, tab?: TabId, };
/**
 * How one kind of notice reaches the user besides the bell.
 */
export type NotifyBy = { bell: boolean, system: boolean, sound: boolean, };
/**
 * What is where the document's file should be.
 */
export type OnDisk = { "kind": "file" } & DiskHas | { "kind": "nothing" } & DiskHasNothing;
export type OneAgent = { agent: AgentRef, };
export type OneOffApp = { argv: Array<string>, folder?: FileArg, };
export type OneView = { view: ViewName, };
export type OpenOutside = { url: Line, };
/**
 * How work ended. Done with warnings is done.
 */
export type Outcome = { "result": "done" } & Succeeded | { "result": "failed" } & Failed | { "result": "stopped" } & Stopped | { "result": "lost" } & Lost;
export type OwnedByAtlas = Record<symbol, never>;
export type OwnedByChats = Record<symbol, never>;
export type OwnedByEveryone = Record<symbol, never>;
export type OwnedByFolder = { folder: HostPath, };
export type OwnedByProject = { project: ProjectId, };
export type OwnerUnknown = Record<symbol, never>;
/**
 * What an action hit, and what the page did.
 */
export type PageActionReply = { url: string, navigated: boolean, loading: boolean, hit?: PageHit, download?: DownloadId, popup?: TabId, dialog?: string, };
export type PageEvent = { "kind": "loaded" } & LoadedEvent | { "kind": "selector" } & SelectorEvent | { "kind": "text" } & TextEvent | { "kind": "url" } & UrlEvent;
export type PageHit = { role: string, name: string, tag: string, reference?: string, };
export type PageLogReply = { entries: Array<PageLogRow>, next: number, };
export type PageLogRow = { seq: number, level: LogLevel, text: string, source?: string, };
export type PageNetworkReply = { entries: Array<PageRequestRow>, next: number, };
export type PageNews = { tab: TabId, title: string, page: BrowserTab, };
export type PageRequestRow = { seq: number, method: string, url: string, kind: string, done: boolean, failed: boolean, status?: number, mime?: string, };
export type PaneClose = { pane: PaneId, };
export type PaneEqualize = { session?: SessionId, };
export type PaneFocus = { pane?: PaneId, step?: PaneStep, };
export type PaneId = `pane_${number}` | `pane_${number}@${string}`;
export type PaneKind = "panel" | "terminal";
export type PaneLayout = { root: PaneNode, focused: PaneId, zoomed?: PaneId, };
export type PaneLeaf = { pane: PaneId, tabs: Array<TabId>, active?: TabId, };
export type PaneNode = { "kind": "pane" } & PaneLeaf | { "kind": "split" } & PaneSplitNode;
export type PaneReply = { pane: PaneId, };
/**
 * The first side's share, in thousandths.
 */
export type PaneResize = { split: SplitId, per_mille: number, };
export type PaneSize = { pane: PaneId, grid: Grid, };
export type PaneSplit = { direction: Direction, pane?: PaneId, tab?: TabId, focus?: boolean, };
/**
 * `per_mille`: the first one's share.
 */
export type PaneSplitNode = { split: SplitId, side_by_side: boolean, per_mille: number, first: PaneNode, second: PaneNode, };
export type PaneStep = "left" | "right" | "up" | "down" | "next" | "previous";
export type PaneZoom = { pane?: PaneId, zoom?: boolean, };
/**
 * `row` and `action`: by the ids the panel gave them.
 */
export type PanelAction = { agent: AgentRef, panel: Line, row: Line, action?: Line, text?: Text, };
export type PanelRemove = { panel: Line, };
export type PanelRow = { id: Line, text: Line, subtitle?: Line, badge?: Line, tone?: Tone, indent?: number, heading?: boolean, chips?: Array<Line>, actions?: Array<PanelRowAction>, details?: { [key in string]: JsonValue }, };
export type PanelRowAction = { id: Line, label: Line, asks_first?: boolean, prompt?: Line, };
export type PanelSet = { panel: Line, rows: Array<PanelRow>, title?: Line, };
/**
 * The size of every pane on this client's screen, when it attaches and whenever one changes: by the
 * layout, the font or the screen's scale. All of them each time. It is a hint, never a permission.
 */
export type Panes = { panes: Array<PaneSize>, };
export type Parked = { why: Quota, until?: Wall, };
export type PathReply = { path: HostPath, };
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
export type Ping = { n: number, };
/**
 * What can be pinned to the top of the left column, or hidden from it.
 */
export type Pinnable = { "kind": "project" } & PinProject | { "kind": "session" } & PinSession | { "kind": "conversation" } & PinConversation;
export type Place = string;
/**
 * Where something runs. Always said, never assumed.
 */
export type Placement = "host" | { "sandbox": SandboxId };
export type PluginActionEvent = { plugin: PluginId, action: Line, args?: JsonValue, session?: SessionId, project?: ProjectId, };
export type PluginAllowHideRows = { on: boolean, };
export type PluginApprove = { plugin: PluginId, package: Sha256, };
export type PluginBar = { id: Line, text: Line, tone?: Tone, action?: Line, session?: SessionId, };
export type PluginBarRemove = { bar: Line, session?: SessionId, };
export type PluginBarSet = { bar: PluginBar, };
/**
 * A plugin's window code, as the core approved it.
 */
export type PluginBundle = { plugin: PluginId, package: Sha256, local: boolean, capabilities: Array<PluginCapability>, files: Array<BundleFile>, manifest: PluginManifest, };
export type PluginBundles = { plugins: Array<PluginBundle>, };
/**
 * A plugin's action, with who asks: the machine it is on is in `plugin`, and the package that asks is
 * named by its hash. A window fills in both; the plugin's own code has no say in them. The core runs
 * it as that plugin, never as the user.
 */
export type PluginCall = { plugin: PluginId, package: Sha256, action: Line, args?: JsonValue, session?: SessionId, };
/**
 * What a plugin may do, once the user approved it.
 */
export type PluginCapability = "display" | "read_state" | "focus" | "send_text" | "run_process" | "file_write" | "network" | "harness_rules" | "exec" | "service";
/**
 * Compares every plugin with what was approved.
 */
export type PluginCheck = Record<symbol, never>;
export type PluginDisable = { plugin?: PluginId, };
export type PluginExec = { command: ExecCommand, folder?: HostPath, stdin?: Text, env?: { [key in string]: string }, timeout_ms?: number, };
export type PluginExecCancel = { exec: ExecId, };
export type PluginExecDone = { plugin: PluginId, status: ExecStatusReply, };
export type PluginExecStatus = { exec: ExecId, };
/**
 * A plugin's worker, over the pipe its host gave it.
 */
export type PluginHello = { token: Secret, package: Sha256, };
export type PluginId = string;
export type PluginList = Record<symbol, never>;
export type PluginListReply = { plugins: Array<PluginRow>, enabled: boolean, paused: boolean, };
/**
 * `plugin.toml`. A key that isn't here is refused.
 */
export type PluginManifest = { id: PluginId, version: Line, api: number, name: Line, capabilities: Array<PluginCapability>, description?: Line, icon?: Line, open?: Line, background?: boolean, actions?: Array<ManifestAction>, events?: Array<ManifestEvent>, panes?: Array<ManifestPane>, link_handlers?: Array<ManifestLinkHandler>, services?: Array<ServiceSpec>, };
export type PluginOpen = { plugin: PluginId, };
export type PluginOpenReply = { tab?: TabId, note?: Line, };
/**
 * Every plugin stops, and keeps its data.
 */
export type PluginPauseAll = { paused: boolean, };
export type PluginPrompt = { question: Line, placeholder?: Line, items?: Array<Line>, timeout_ms?: number, };
export type PluginPromptAnswer = { accepted: boolean, value?: Line, };
export type PluginPromptReply = { prompt: AskId, accepted: boolean, value?: Line, };
/**
 * Files by their path in the package. It waits for the user's review.
 */
export type PluginPropose = { plugin: PluginId, files: { [key in string]: string }, why?: Line, instead_of?: Sha256, };
export type PluginRegisterAction = { action: Line, title: Line, subtitle?: Line, };
export type PluginReload = { plugin?: PluginId, };
export type PluginReply = { plugin: PluginId, package: Sha256, state: PluginState, };
export type PluginReportError = { error: Text, kind?: Line, plugin?: PluginId, };
export type PluginRevert = { plugin: PluginId, restore_data?: boolean, };
export type PluginRow = { plugin: PluginId, name: Line, version: Line, state: PluginState, package: Sha256, capabilities: Array<PluginCapability>, errors: number, description?: Line, icon?: Line, open?: Line, approved?: Sha256, asks_for?: Array<PluginCapability>, last_error?: Line, actions?: Array<Line>, can_revert?: boolean, by_agent?: boolean, };
export type PluginSetEnabled = { on: boolean, };
/**
 * What a plugin shows outside its own panel. Deckhand draws it.
 */
export type PluginShown = { bars: Array<PluginBar>, styles: Array<PluginStyle>, actions: Array<ManifestAction>, };
export type PluginState = "running" | "approved" | "waiting_for_review" | "changed" | "disabled" | "quarantined" | "paused";
/**
 * The caller's own store. What `set` maps to `null` is removed.
 */
export type PluginStore = { set?: { [key in string]: JsonValue }, get?: Array<string>, };
export type PluginStyle = { on: StyledRow, color?: Line, icon?: Line, order?: number, hidden?: boolean, };
/**
 * Without `on`: all of the plugin's.
 */
export type PluginStyleClear = { on?: StyledRow, };
export type PluginStyleSet = { style: PluginStyle, };
/**
 * A plugin as clients are shown it. Of its data only the keys that changed are sent.
 */
export type PluginView = { about: PluginRow,
/**
 * Outside its own panel.
 */
shown: PluginShown,
/**
 * What it stored.
 */
data: { readonly [key in string]?: StoredValue }, };
export type PluginViewDelta = { about?: PluginRow, shown?: PluginShown, data?: { readonly [key in string]?: StoredValue | null }, };
export type Point = { x: number, y: number, };
/**
 * Everything the user set. What holds in a project: `within`.
 */
export type Policies = { everywhere: Policy, projects: Array<ProjectPolicy>, approvals: Array<StandingApproval>, next_approval: number, };
/**
 * A role that isn't there may nothing.
 */
export type Policy = { level: Level, roles: { [key in AgentRole]?: RolePolicy }, scripts: ScriptPolicy, };
export type PolicyAct = { role: AgentRole, act: Act, decision: Decision, };
/**
 * `role`: only for agents of that role.
 */
export type PolicyApprove = { text: Line, role?: AgentRole, };
export type PolicyCapability = { role: AgentRole, capability: Capability, decision: Decision, };
/**
 * One change of what agents may do: everywhere, or in the project the command names.
 */
export type PolicyChange = { "kind": "preset" } & PolicyPreset | { "kind": "capability" } & PolicyCapability | { "kind": "act" } & PolicyAct | { "kind": "control" } & PolicyControl | { "kind": "reach" } & PolicyReach | { "kind": "script" } & PolicyScript | { "kind": "follow" } & PolicyFollow | { "kind": "approve" } & PolicyApprove | { "kind": "revoke" } & PolicyRevoke;
export type PolicyControl = { role: AgentRole, control: Control, };
/**
 * The project follows what holds everywhere again.
 */
export type PolicyFollow = Record<symbol, never>;
export type PolicyPreset = { preset: Level, };
export type PolicyReach = { role: AgentRole, reach: Reach, };
export type PolicyRevoke = { approval: number, };
/**
 * Scripts belong to no project.
 */
export type PolicyScript = { act: Act, decision: Decision, };
export type PolicySet = { change: PolicyChange, project?: ProjectId, };
/**
 * `name`: what to call `set.everywhere`.
 */
export type PolicyView = { name: Preset, set: Policies, within: Array<PolicyWithin>, };
/**
 * What it comes to in a project that chose otherwise.
 */
export type PolicyWithin = { project: ProjectId, name: Preset, policy: Policy, };
export type Pong = { n: number, };
export type PopupNews = { opener: TabId, url: string, };
/**
 * What is there now, for a caller that saw something older.
 */
export type PresentDetail = { text: Text, };
/**
 * The name of a policy as it is now. `Custom` is what a level is called once something was changed.
 */
export type Preset = "strict" | "balanced" | "free" | "custom";
export type ProfileEverywhere = Record<symbol, never>;
export type ProfileFields = { description?: Line, mode?: Line, model?: Line, thinking?: Line, fallback_models?: Array<Line>, other_provider?: boolean, tools?: Array<Line>, without_tools?: Array<Line>, skills?: Array<SkillId>, mcp_servers?: Array<Line>, harnesses?: Array<HarnessId>, projects?: Array<ProjectId>, background?: boolean, timeout_ms?: number, };
export type ProfileInProject = { project: ProjectId, };
export type ProfileReply = { role: Line, path: HostPath, hash?: Sha256, change?: ChangeId, };
export type ProfileRow = { role: Line, scope: ProfileScope, builtin: boolean, customized: boolean, archived: boolean, read_only: boolean, fields: ProfileFields, path: HostPath, hash?: Sha256, text?: Text, default_text?: Text, shadowed_by?: Array<Line>, };
export type ProfileScope = { "kind": "everywhere" } & ProfileEverywhere | { "kind": "project" } & ProfileInProject;
/**
 * The CLI and scripts, for whoever the token was made for: an agent, a job, or the user's own scripts.
 */
export type ProgramHello = { token: Secret, };
export type ProjectAdd = { folder: FileArg, machine?: MachineId, };
/**
 * Without `projects`: every one whose folder is gone.
 */
export type ProjectForgetMissing = { projects?: Array<ProjectId>, };
export type ProjectId = `prj_${number}` | `prj_${number}@${string}`;
/**
 * Where a project chose otherwise: the changes, in order, on top of what holds everywhere.
 */
export type ProjectPolicy = { project: ProjectId, changes: Array<PolicyChange>, };
export type ProjectRename = { project: ProjectId, name: Line, };
export type ProjectReply = { project: ProjectId, };
export type ProjectRescan = Record<symbol, never>;
export type ProjectRow = { project: ProjectId, name: Line, folder: FileArg, mark: Mark, missing: boolean, temporary: boolean, pinned: boolean, hidden: boolean, parent?: ProjectId, group?: Line, branch?: Line, used?: Wall, created?: Wall, dock?: DockId, linked?: Array<ProjectId>, };
export type ProjectSelect = { project: ProjectId, };
/**
 * Where a project chose otherwise.
 */
export type ProjectStart = { project: ProjectId, rows: Array<StartRow>, };
export type PromptSubmitted = { agent: AgentId, harness: HarnessId, tab?: TabId, session?: SessionId, title?: Line, };
export type ProposalApprove = { proposal: ProposalId, scope?: ToolScope, };
export type ProposalDismiss = { proposal: ProposalId, remember?: boolean, reason?: Line, };
export type ProposalId = `prop_${string}` | `prop_${string}@${string}`;
export type ProposalList = { limit?: number, };
export type ProposalRejected = Record<symbol, never>;
export type ProposalReply = { proposal: ProposalId, change?: ChangeId, rejection?: RejectionId, warning?: Line, };
export type ProposalRestore = { rejection: RejectionId, };
export type ProposalRow = { proposal: ProposalId, kind: Line, summary: Line, at: Wall, scope: ToolScope, why?: Line, preview?: Text, target?: Line, sessions?: number, similar_to?: ProposalId, conflict?: Line, agent?: AgentId, plugin?: PluginId, };
export type ProposalsReply = { proposals: Array<ProposalRow>, };
/**
 * The newest protocol a side speaks and the oldest it still understands.
 */
export type Protocol = { speaks: number, accepts: number, };
export type Quota = { harness: HarnessId, account?: Line, };
export type QuotaDetail = { harness: HarnessId, account?: Line, resets_at?: Wall, };
export type QuotaFact = { resets?: Wall, account?: Line, };
/**
 * How far an agent reaches. In order: each includes those before it.
 */
export type Reach = "own_session" | "same_project" | "linked_projects" | "all_local" | "paired_machines";
export type ReachSetting = { role: AgentRole, needed: Reach, };
export type ReadMode = "text" | "outline" | "html";
/**
 * Every answer up to this serial arrived, and needn't be kept.
 */
export type Received = { serial: number, };
export type RecipeId = `recipe_${string}` | `recipe_${string}@${string}`;
export type RecipeReply = { recipe: RecipeId, };
export type RecipeRow = { recipe: RecipeId, name: Line, resources: Array<DockResource>, description?: Line, };
export type RecoverAction = "restore" | "discard" | "compare";
export type Rect = { x: number, y: number, w: number, h: number, };
/**
 * A refusal: the code, a sentence, and the setting that would lift it. A code that a setting can lift
 * can't be made without naming it, and no other can name one.
 */
export type Refusal = { code: ErrorCode, message: string, lift?: Lift, detail?: Detail, };
/**
 * Why not. The link closes after it.
 */
export type Refused = { protocol: Protocol, refusal: Refusal, };
export type RejectedReply = { rejected: Array<RejectedRow>, };
export type RejectedRow = { rejection: RejectionId, summary: Line, at: Wall, reason?: Line, };
export type RejectionId = `rej_${string}` | `rej_${string}@${string}`;
export type ReloadSettings = Record<symbol, never>;
export type ReplyNews = { mail: MailId, from: AgentId, text: Text, };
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
export type RequestOutcomeReply = { "state": "running" } & NoAnswer | { "state": "done" } & AnsweredRequest | { "state": "not_run" } & NoAnswer | { "state": "unknown" } & NoAnswer;
export type RestartPolicy = "always" | "on_failure" | "never";
/**
 * `needs`: the view this speaks of. Whoever reads both a view stream and results that can overtake it
 * waits until `Replica::covers` says so. It may name something that is gone again by then.
 * `serial` counts a link's answers, for `received`.
 */
export type ResultMessage = { id: RequestId, serial: number, needs: ViewRev, result: Said, };
/**
 * A link that was lost, taken up again. `run`: the client's part of its request ids. `received`: the
 * serial of the last answer it has.
 */
export type Resume = { run: string, received: number, };
export type RevealPath = { path: HostPath, };
/**
 * What agents of one role may do. A capability or act that isn't there is denied.
 */
export type RolePolicy = { control: Control, reach: Reach, capabilities: { [key in Capability]?: Decision }, acts: { [key in Act]?: Decision }, };
/**
 * What the settings say for agents of one role. `over_link`: they are those of an agent in a linked project,
 * so they reach less far from here (`Reach::carried_to`).
 */
export type RoleRights = { role: AgentRole, level: Level, allows: RolePolicy, over_link: boolean, };
/**
 * How much there is, how much this would make it, and how much there may be.
 */
export type RoomDetail = { used: number, would_be: number, limit: number, };
export type RunId = `run_${string}` | `run_${string}@${string}`;
export type RunRow = { run: RunId, status: RunStatus, started: Wall, ended?: Wall, headline?: Line, needs_you?: Array<Line>, handled?: boolean, cost_usd?: number, turns?: number, exit_code?: number, };
export type RunStatus = "running" | "ok" | "needs_you" | "failed" | "stopped" | "over_limit" | "timeout" | "looping" | "stalled" | "folder_missing" | "unknown";
/**
 * What is said to a command at once.
 */
export type Said = { "state": "final" } & Finally | { "state": "pending" } & Pending | { "state": "needs_confirmation" } & NeedsConfirmation;
/**
 * A sandbox. No launch makes one yet.
 */
export type SandboxId = number;
export type ScreenshotReply = { path: HostPath, width: number, height: number, bytes: number, scale: number, on_screen: boolean, };
/**
 * What a script with a control token may do besides the commands for scripts. An act that isn't there is denied.
 */
export type ScriptPolicy = { acts: { [key in Act]?: Decision }, };
export type ScriptSetting = { act: Act, needed: Decision, };
export type SearchHit = { path: string, line: number, text: string, };
export type SearchView = { text: Line, loading: boolean, hits: Array<SearchHit>, more: number, };
/**
 * A token or key. It travels, and is never printed.
 */
export type Secret = string;
export type SelectAgent = { agent: AgentRef, };
export type SelectAll = Record<symbol, never>;
export type SelectProject = { project: ProjectId, };
export type SelectSession = { session: SessionId, };
/**
 * What a client subscribes to.
 */
export type Selector = { "kind": "view" } & OneView | { "kind": "mirror" } & TheMirror;
export type SelectorEvent = { selector: Line, };
export type ServiceChanged = { service: ServiceId, status: ServiceStatus, restarts: number, last_exit?: Outcome, };
export type ServiceDelete = { service: ServiceId, };
export type ServiceId = string;
export type ServiceList = { service?: ServiceId, };
export type ServiceListReply = { services: Array<ServiceRow>, };
/**
 * From this byte of the log on, whole lines.
 */
export type ServiceLogs = { service: ServiceId, from?: number, max_bytes?: number, log?: LogStream, };
export type ServiceLogsReply = { text: string, next: number, from_start: boolean, };
export type ServiceReply = { service: ServiceId, hash: Sha256, note?: Line, };
export type ServiceRestart = { service: ServiceId, };
export type ServiceRow = { service: ServiceId, name: Line, status: ServiceStatus, restarts: number, stopped_by_user: boolean, spec: ServiceSpec, since?: Wall, pid?: number, last_exit?: Outcome, note?: Line, open?: Line, plugin?: PluginId, changed?: ServiceSpec, every_interface?: boolean, };
/**
 * Saving is approving. Without `service`: a new one.
 */
export type ServiceSave = { toml: Text, service?: ServiceId, hash?: Sha256, };
/**
 * `service.toml`, and a plugin's `[[services]]`. A key that isn't here is refused.
 */
export type ServiceSpec = { name: Line, argv: Array<string>, description?: Line, folder?: Line, pass_env?: Array<string>, ports?: Array<number>, open?: Line, health?: Line, restart?: RestartPolicy, start?: StartPolicy, };
export type ServiceStart = { service: ServiceId, };
export type ServiceStatus = "stopped" | "waiting" | "starting" | "running" | "unhealthy" | "stopping" | "backoff" | "away" | "failed" | "waiting_for_review";
export type ServiceStop = { service: ServiceId, };
export type SessionClose = { session: SessionId, comments?: CommentsFate, unsaved?: Array<DocDecision>, };
export type SessionClosed = { session: SessionId, by: Caller, project?: ProjectId, };
export type SessionFocus = { session: SessionId, };
export type SessionFocused = { session: SessionId, title: Line, };
export type SessionHide = { what: Pinnable, hidden: boolean, };
export type SessionId = `ses_${number}` | `ses_${number}@${string}`;
export type SessionInfo = { conversation: ConversationId, copy?: boolean, };
export type SessionInfoReply = { conversation: ConversationId, title: Line, folder: HostPath, text: Text, file?: HostPath, project?: ProjectId, created?: Wall, changed?: Wall, model?: Line, };
export type SessionMarkAllRead = Record<symbol, never>;
export type SessionMarkUnread = { session: SessionId, unread: boolean, tab?: TabId, };
export type SessionNextNeedingYou = { back?: boolean, };
export type SessionOpen = { conversation: ConversationId, project?: ProjectId, size?: StartSize, };
export type SessionOpened = { session: SessionId, project?: ProjectId, harness?: HarnessId, conversation?: ConversationId, };
export type SessionPin = { what: Pinnable, pinned: boolean, index?: number, };
export type SessionReply = { session: SessionId, tab?: TabId, };
/**
 * Without a project: a chat.
 */
export type SessionRow = { session: SessionId, title: Line, mark: Mark, placement: Placement, pinned: boolean, hidden: boolean, tabs: Array<TabId>, created: Wall, unsent_comments: number, project?: ProjectId, active?: TabId, conversation?: ConversationId, folder?: FileArg, used?: Wall, };
/**
 * What is typed into the search of old chats. `serial` counts up, so that a late answer is known.
 */
export type SessionSearch = { query: Line, serial: number, project?: ProjectId, };
export type SessionSearchReply = { serial: number, hits: Array<ConversationId>, };
export type SessionShowNone = Record<symbol, never>;
export type SetTitle = { title: Line, };
/**
 * A setting and its new value.
 */
export type Setting = { "name": "theme", "value": Line } | { "name": "appearance", "value": Appearance } | { "name": "text_size", "value": TextSize } | { "name": "terminal_text_size", "value": number } | { "name": "reduce_motion", "value": boolean } | { "name": "dim_panes", "value": boolean } | { "name": "keep_sessions", "value": boolean } | { "name": "tidy_projects", "value": boolean } | { "name": "atlas_notifications", "value": boolean } | { "name": "notifications", "value": NotificationSettings } | { "name": "close_confirm", "value": CloseConfirm };
/**
 * The settings that `setting.set` changes.
 */
export type SettingName = "theme" | "appearance" | "text_size" | "terminal_text_size" | "reduce_motion" | "dim_panes" | "keep_sessions" | "tidy_projects" | "atlas_notifications" | "notifications" | "close_confirm";
/**
 * A setting that can lift a refusal. Each names something that exists, so a client can offer it as a
 * button. All but the last two are changed by `policy.set`.
 */
export type SettingRef = { "kind": "capability" } & CapabilitySetting | { "kind": "act" } & ActSetting | { "kind": "control" } & ControlSetting | { "kind": "reach" } & ReachSetting | { "kind": "level" } & LevelSetting | { "kind": "script" } & ScriptSetting | { "kind": "setting" } & NamedSetting | { "kind": "switch" } & SwitchSetting;
export type SettingSet = { setting: Setting, };
export type SettingsView = { settings: Array<Setting>, policy: PolicyView, accounts: Array<AccountRow>, web: WebView, reachable: boolean, machines_on: boolean, memory_on: boolean, memory_days: number, plugins_on: boolean, job_pi?: FileArg, };
export type SetupOpen = { open: boolean, };
export type SetupRefreshShellEnv = Record<symbol, never>;
export type Sha256 = string;
export type ShellOpen = { session: SessionId, folder?: FileArg, pane?: PaneId, size?: StartSize, };
/**
 * What a shell is at. One function in the core decides it.
 */
export type ShellState = "starting" | "at_prompt" | "running" | "unknown" | "exited";
export type ShellTab = { state: ShellState, folder?: FileArg, program?: Line, exit_code?: number, };
/**
 * The form for a job, filled in.
 */
export type ShowJobForm = { open: boolean, job?: JobId, text?: Text, };
export type ShowSetup = { open: boolean, };
export type SidebarFilter = { text: Line, running: boolean, waiting: boolean, pinned: boolean, show_hidden: boolean, };
export type SidebarSection = "open" | "projects" | "sessions" | "chats" | "this_mac";
export type SidebarView = "projects" | "attention";
export type SignIn = { method: Line, cloud_project?: Line, cloud_location?: Line, };
/**
 * Without `digest`: what it would do. Without `source`: every one that isn't in Deckhand yet.
 */
export type SkillAdopt = { source?: FileArg, digest?: Sha256, name?: SkillId, scope?: ToolScope, archive_source?: boolean, links_too?: boolean, except?: Array<SkillId>, };
export type SkillGraduate = { skill: SkillId, version?: number, pinned?: boolean, };
export type SkillId = string;
export type SkillLint = { text: Text, };
export type SkillList = { status?: SkillStatus, project?: ProjectId, native?: boolean, edit?: SkillId, };
export type SkillListReply = { skills: Array<SkillRow>, native: Array<NativeRow>, };
export type SkillOp = "add" | "update" | "archive" | "unarchive";
export type SkillPurge = { skill: SkillId, version?: number, };
export type SkillRecordUse = { skill: SkillId, version?: number, asked_by_user?: boolean, };
export type SkillRemove = { skill: SkillId, native?: FileArg, version?: number, links_too?: boolean, };
export type SkillReply = { skill: SkillId, version: number, status: SkillStatus, change?: ChangeId, proposal?: ProposalId, };
export type SkillRow = { skill: SkillId, description: Line, version: number, status: SkillStatus, by_agent: boolean, locked: boolean, pinned: boolean, uses: number, scope: ToolScope, files_trusted: boolean, last_used?: Wall, path?: HostPath, hash?: Sha256, text?: Text, shadowed_by?: Array<Line>, };
export type SkillScope = { skill: SkillId, scope: ToolScope, version?: number, atlas_may_change?: boolean, };
export type SkillStatus = "draft" | "active" | "stale" | "archived";
/**
 * `files`: the hash of its other files, as the user saw them. Without `skill`: all of them.
 */
export type SkillTrust = { skill?: SkillId, files?: Sha256, };
export type SkillVerify = { skill: SkillId, project?: ProjectId, run?: boolean, checks?: Sha256, };
export type SkillVerifyReply = { problems: Array<Line>, checks: Array<Array<string>>, digest: Sha256, state: CheckState, output?: Text, };
export type SkillWrite = { skill: SkillId, op: SkillOp, description?: Line, body?: Text, version?: number, scope?: ToolScope, locked?: boolean, why?: Line, };
/**
 * Starts without the harness's own permission questions.
 */
export type SkipPermissionsSetting = { on?: boolean, };
export type SortBy = "recent" | "name" | "created" | "attention";
export type Speaker = "user" | "agent" | "tool";
export type SplitId = `split_${number}` | `split_${number}@${string}`;
export type SqlReply = { columns: Array<string>, rows: Array<Array<JsonValue>>, truncated: boolean, tables?: { [key in string]: Array<string> }, };
export type Staged = "none" | "partly" | "all";
/**
 * Something the user allowed once and for all in a project, in their own words: "merge and push without
 * asking". Every session of the project is told when it starts and after a compaction. It is an
 * instruction to agents and no permission: nothing that decides about a command ever reads it.
 */
export type StandingApproval = { id: number, project: ProjectId, text: Line, granted_at: Wall, role?: AgentRole, };
export type StartPolicy = "login" | "deckhand" | "manual";
/**
 * `needs`: what is missing before it can start.
 */
export type StartRow = { harness: HarnessId, name: Line, ready: boolean, account?: AccountName, accounts?: Array<AccountName>, model?: Line, needs?: Line, skips_permissions?: boolean, };
/**
 * The size of the pane a new terminal will fill, from a client that shows it. Left out by a caller that
 * shows nothing: then the terminal starts at the last known size.
 */
export type StartSize = { "pane": Grid } | "not_laid_out";
export type StartView = { everywhere: Array<StartRow>, projects: Array<ProjectStart>, machines?: Array<MachineStart>, };
/**
 * Without `select`: a summary of the desk. A long answer ends with a cursor for the rest.
 */
export type StateGet = { select?: StateSelect, after?: Line, };
export type StateGetReply = { projects: Array<ProjectRow>, sessions: Array<SessionRow>, tabs: Array<TabRow>, agents: Array<AgentRow>, after?: Line, };
/**
 * What of the desk is asked for. There is no "everything".
 */
export type StateSelect = { "kind": "needs_me" } & SelectAll | { "kind": "project" } & SelectProject | { "kind": "session" } & SelectSession | { "kind": "agent" } & SelectAgent;
/**
 * What a harness prints, and what it means.
 */
export type StatusRule = { pattern: Line, means: Line, };
/**
 * `not_saved`: why the last change didn't reach the disk. What is shown is what is there.
 */
export type StatusView = { version: Line, holder: HolderState, update: UpdateView, not_saved?: Line, shell_env_problem?: Line, };
export type Stopped = { by: Caller, };
export type StoreReply = { values: { [key in string]: StoredValue }, };
/**
 * A value in a plugin's store: any JSON but `null`, which is how one is taken out.
 */
export type StoredValue = unknown;
/**
 * Where somebody is in a stream. `run`: which program it is of, since a restarted one begins at 0.
 */
export type StreamPlace = { run: string, offset: number, };
export type StyledFile = { path: string, };
export type StyledRow = { "kind": "session" } & StyledSession | { "kind": "file" } & StyledFile;
export type StyledSession = { session: SessionId, };
/**
 * Without `source`: every one that isn't in Deckhand yet.
 */
export type SubagentAdopt = { scope: ProfileScope, source?: FileArg, role?: Line, archive_source?: boolean, };
export type SubagentArchive = { role: Line, scope: ProfileScope, archived: boolean, hash?: Sha256, };
export type SubagentClone = { from: Line, from_scope: ProfileScope, role: Line, scope: ProfileScope, };
export type SubagentCreate = { role: Line, scope: ProfileScope, template?: Line, fields?: ProfileFields, body?: Text, };
export type SubagentDelete = { role: Line, scope: ProfileScope, hash?: Sha256, };
export type SubagentList = { edit?: Line, };
export type SubagentListReply = { profiles: Array<ProfileRow>, native: Array<NativeRow>, templates: Array<Line>, };
export type SubagentPurge = { role: Line, scope: ProfileScope, };
/**
 * Without a field, it stays as it is. `text` replaces the whole file.
 */
export type SubagentSet = { role: Line, scope: ProfileScope, text?: Text, fields?: ProfileFields, reset?: boolean, hash?: Sha256, };
export type Succeeded = { warnings: Array<Line>, };
export type Support = "yes" | "no" | "partly";
export type SwitchSetting = { command: CommandName, };
/**
 * A command for a page, an app or an editor that lives in the window. The core has checked who asks and
 * has had it confirmed.
 */
export type TabCall = { tab: TabId, by: Caller, command: Command, };
export type TabClose = { tab: TabId, comments?: CommentsFate, unsaved?: Array<DocDecision>, };
export type TabExited = { tab: TabId, session: SessionId, outcome: Outcome, exit_code?: number, };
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
 * What the program in a tab said of itself, by OSC 7501.
 */
export type TabReport = { by: Line, at: Wall, message?: Line, per_cent?: number, };
/**
 * What a page, an app or the files of a tab did by themselves. It is somebody else's word: it changes
 * what is shown of that tab, and nothing else.
 */
export type TabReportMessage = { what: TabNews, };
export type TabRow = { tab: TabId, session: SessionId, title: Line, mark: Mark, placement: Placement, preview: boolean, shows: TabShows, opened_by?: AgentId, report?: TabReport, };
/**
 * What is in a tab.
 */
export type TabShows = { "kind": "shell" } & ShellTab | { "kind": "agent" } & AgentTab | { "kind": "doc" } & DocTab | { "kind": "changes" } & ChangesTab | { "kind": "browser" } & BrowserTab | { "kind": "app" } & AppTab;
/**
 * Where in a page. A selector can be a reference from an outline: `ref=e12`.
 */
export type Target = { "kind": "selector" } & AtSelector | { "kind": "point" } & Point;
/**
 * The harness's own id, since it knows no other.
 */
export type TaskBeganFact = { task: Line, kind: TaskKind, title: Line, command?: Text, agent_type?: Line, model?: Line, conversation?: ConversationId, timeout_ms?: number, };
export type TaskEndedFact = { task: Line, exit_code?: number, failed?: boolean, message?: Line, };
export type TaskId = `task_${number}` | `task_${number}@${string}`;
export type TaskKind = "command" | "watch" | "timer" | "subagent" | "detached";
export type TaskNews = { task: TaskRow, };
export type TaskOutputFact = { task: Line, };
export type TaskRow = { task: TaskId, kind: TaskKind, title: Line, started: Wall, ended?: Wall, exit_code?: number, outcome?: Outcome, last_output?: Text, };
/**
 * Every task that runs now, for a harness that tells only the sum. What isn't there has ended.
 */
export type TasksFact = { running: Array<TaskBeganFact>, };
export type TemplateId = `tpl_${string}` | `tpl_${string}@${string}`;
export type TemplateProjectRow = { project: ProjectId, applied: Array<Line>, blocked: Array<Line>, overridden: Array<Line>, };
export type TemplateReply = { template: TemplateId, change?: ChangeId, projects?: Array<TemplateProjectRow>, };
/**
 * Shows a terminal on this client. `have`: what it still has of it.
 */
export type TerminalAttach = { tab: TabId, formats: Array<PictureFormat>, have?: StreamPlace, };
/**
 * The terminal is on `channel` now. Its bytes go on at `output` or a snapshot comes first; what the user
 * types goes on at `input`, so nothing that had arrived is typed again.
 */
export type TerminalAttached = { tab: TabId, channel: number, run: string, output: number, input: number, grid: Grid, };
export type TerminalCopySelection = { tab: TabId, };
export type TerminalDetach = { tab: TabId, };
/**
 * It can't be shown, or not any more.
 */
export type TerminalGone = { tab: TabId, refusal: Refusal, };
/**
 * `outside`: in the default browser instead of a tab.
 */
export type TerminalOpenLink = { tab: TabId, url: Line, outside?: boolean, };
export type TerminalSendText = { tab: TabId, text: Text, submit?: boolean, };
export type Text = string;
export type TextEvent = { text: Line, };
export type TextSize = "small" | "medium" | "default" | "large";
export type TheMirror = Record<symbol, never>;
export type Tick = Record<symbol, never>;
export type TimeNews = Record<symbol, never>;
export type Toast = { text: Line, tone: Tone, };
export type Todo = { text: Line, state: TodoState, };
export type TodoState = "pending" | "working" | "done";
export type TodosFact = { todos: Array<Todo>, subagent?: Line, };
export type TokenCopyControl = Record<symbol, never>;
export type Tone = "neutral" | "accent" | "success" | "warning" | "danger" | "info";
export type ToolChoice = { tool: Line, set: Inherited, };
export type ToolRow = { tool: Line, name: Line, kind: Line, on: boolean, managed: boolean, locked: boolean, state: ToolState, harnesses?: Array<HarnessId>, reason?: Line, next_step?: Line, project?: ProjectId, };
/**
 * Everywhere, if nothing is named.
 */
export type ToolScope = { projects?: Array<ProjectId>, harnesses?: Array<HarnessId>, models?: Array<Line>, };
export type ToolState = "configured" | "loaded" | "pending_reload" | "restart_required" | "managed_elsewhere" | "unavailable" | "not_known";
export type ToolsReply = { tools: Array<ToolRow>, };
export type ToolsView = { harnesses: Array<HarnessRow>, tools: Array<ToolRow>, project?: ProjectId, };
export type TrashId = `trash_${number}` | `trash_${number}@${string}`;
export type TurnBeganFact = { prompt?: Line, };
export type TurnEnd = "finished" | "question" | "failed" | "interrupted";
export type TurnEndedFact = { how: TurnEnd, message?: Line, };
export type TurnFinished = { agent: AgentId, harness: HarnessId, how: TurnEnd, tab?: TabId, session?: SessionId, message?: Line, };
export type TurnRow = { turn: number, speaker: Speaker, first_line: string, };
export type UndoChange = { change: ChangeId, };
export type UndoReply = { undone: Array<ChangeId>, skipped: Array<Line>, };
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
export type UpdateState = "up_to_date" | "available" | "downloading" | "ready" | "installing" | "failed";
export type UpdateView = { state: UpdateState, version?: Line, notes?: Text, per_cent?: number, problem?: Line, checked?: Wall, };
export type UrlEvent = { url: Line, };
export type UsageFact = { five_hour?: LimitUse, seven_day?: LimitUse, spend?: LimitUse, spent_usd?: number, limit_usd?: number, };
export type UsageLimit = { name: Line, used: LimitUse, };
export type UsageRefresh = Record<symbol, never>;
export type UsageReply = { items: Array<UsageRow>, };
export type UsageRow = { harness: HarnessId, at: Wall, account?: AccountName, plan?: Line, limits?: Array<UsageLimit>, today?: UsageSum, week?: UsageSum, month?: UsageSum, context?: ContextUse, problem?: Line, };
export type UsageSet = { status_line?: boolean, background?: boolean, };
export type UsageSum = { tokens: number, turns: number, usd: number, };
export type UsageView = { rows: Array<UsageRow>, refreshing: boolean, };
export type UsePanel = { panel: Line, row: Line, action?: Line, text?: Text, };
/**
 * Whether the project uses this harness for new sessions.
 */
export type UseSetting = { on?: boolean, };
/**
 * What moved since `after`, which is the last revision sent on this link.
 */
export type ViewDelta = { after: number, at: ViewRev, moved: ViewsDelta, };
export type ViewExpandRow = { path: FileArg, expanded: boolean, };
export type ViewFilter = { text?: Line, running?: boolean, waiting?: boolean, pinned?: boolean, show_hidden?: boolean, };
export type ViewFocus = { widget: Line, };
export type ViewFold = { section: SidebarSection, folded: boolean, };
/**
 * Everything that was asked for, whole. It takes the place of all the client had.
 */
export type ViewFull = { at: ViewRev, views: Views, };
export type ViewLayout = { left_width?: number, right_width?: number, left_open?: boolean, right_open?: boolean, drawer_width?: number, drawer_pinned?: boolean, };
export type ViewLeftTab = { tab: LeftTab, keep_layout?: boolean, };
export type ViewName = "projects" | "sessions" | "tabs" | "panes" | "agents" | "history" | "docs" | "chat" | "start" | "confirmations" | "attention" | "notifications" | "workspaces" | "files" | "jobs" | "services" | "plugins" | "atlas" | "library" | "tools" | "usage" | "settings" | "status" | "desk" | "navigation" | "client" | "actions";
/**
 * Another page of the Files tree.
 */
export type ViewPage = { page: number, };
export type ViewPageDetail = { page: DetailPage, plugin?: PluginId, service?: ServiceId, };
export type ViewPanel = { panel: Line, open: boolean, };
export type ViewPanelCollapse = { panel: Line, collapsed: boolean, };
/**
 * Which state a view shows: the core's run, and a number that goes up with each change sent on this link.
 * A result names the one it needs, and nobody is given the result before they have it.
 */
export type ViewRev = {
/**
 * Goes up with every start of the core. (It is first, since it counts first.)
 */
epoch: number, rev: number, };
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
panes?: { readonly [key in SessionId]?: PaneLayout },
/**
 *Every agent, in a tab or not.
 */
agents?: { readonly [key in AgentId]?: AgentRow },
/**
 *Conversations that aren't open.
 */
history?: { readonly [key in ConversationId]?: ConversationRow },
/**
 *Open documents. Their text comes with `doc.open`.
 */
docs?: { readonly [key in DocId]?: DocRow },
/**
 *The conversations of agents without a terminal, each by the items' places in it.
 */
chat?: { readonly [key in AgentId]?: { readonly [key in Place]?: ChatItem } },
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
files?: FilesView,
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
 *Skills, subagents and what harnesses keep themselves. No plugin gets this.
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
 *How Deckhand itself is.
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
panes?: { readonly [key in SessionId]?: PaneLayout | null },
/**
 *Every agent, in a tab or not.
 */
agents?: { readonly [key in AgentId]?: AgentRow | null },
/**
 *Conversations that aren't open.
 */
history?: { readonly [key in ConversationId]?: ConversationRow | null },
/**
 *Open documents. Their text comes with `doc.open`.
 */
docs?: { readonly [key in DocId]?: DocRow | null },
/**
 *The conversations of agents without a terminal, each by the items' places in it.
 */
chat?: { readonly [key in AgentId]?: { readonly [key in Place]?: ChatItem | null } | null },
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
files?: FilesView,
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
 *Skills, subagents and what harnesses keep themselves. No plugin gets this.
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
 *How Deckhand itself is.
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
 * Ends when something in `any` did, and gives everything that finished since the caller's last wait.
 * `seen`: the last news the caller was shown.
 */
export type Wait = { any?: Array<WaitFor>, timeout_ms?: number, seen?: number, };
export type WaitAgent = { agent: AgentRef, };
/**
 * Something that ends a `wait`. Without any, everything the caller started does.
 */
export type WaitFor = { "kind": "task" } & WaitTask | { "kind": "agent" } & WaitAgent | { "kind": "reply" } & WaitMail | { "kind": "time" } & WaitTime;
export type WaitMail = { mail: MailId, };
/**
 * With no news: what still runs, or the last results if nothing does.
 */
export type WaitReply = { news: Array<News>, running: Array<TaskRow>, last?: Array<News>, timed_out?: boolean, };
export type WaitTask = { task: TaskId, };
export type WaitTime = { ms: number, };
/**
 * Its turn is over, and work it will be woken by still runs.
 */
export type WaitingOnBackground = { what: [TaskId, ...Array<TaskId>], };
/**
 * A moment, in milliseconds since 1970.
 */
export type Wall = number;
export type WebDevices = Record<symbol, never>;
export type WebDevicesReply = { devices: Array<BrowserRow>, };
export type WebPair = Record<symbol, never>;
export type WebPairReply = { code: Secret, until: Wall, address: Line, };
export type WebRevoke = { device: DeviceId, };
export type WebSetAccess = { on: boolean, };
/**
 * `host:port`; empty for every interface.
 */
export type WebSetListen = { address: Line, };
/**
 * `pairing`: until when a code is good. Never the code.
 */
export type WebView = { on: boolean, listening: boolean, address: Line, browsers: Array<BrowserRow>, pairing?: Wall, problem?: Line, };
/**
 * The core knows who this is. `answers_from`: a resumed link gets again what came after that serial.
 */
export type Welcome = { protocol: number, core: CoreInfo, caller: Caller, commands: Array<CommandName>, answers_from?: number, abilities?: Array<CoreAbility>, };
/**
 * Deckhand's window on this machine.
 */
export type WindowHello = { token: Secret, };
export type Working = Record<symbol, never>;
export type WorkspaceForget = { path: FileArg, };
export type WorkspaceOpen = { path: FileArg, };
/**
 * `order`: how the projects are sorted, those of every machine.
 */
export type WorkspacesView = { here: MachineRow, machines: Array<MachineRow>, order: Array<ProjectId>, recent: Array<FileArg>, docks: Array<DockRow>, recipes: Array<RecipeRow>, };
export type WorktreeList = { path?: FileArg, };
export type WorktreeListReply = { root: HostPath, loading: boolean, worktrees: Array<WorktreeRow>, branches: Array<BranchRow>, };
export type WorktreeRemove = { path: FileArg, };
export type WorktreeRow = { path: HostPath, branch: Line, main: boolean, dirty: boolean, locked: boolean, missing: boolean, merged: boolean, ahead?: number, behind?: number, cleanup_refused?: Line, };
export type WorktreeSession = { project: ProjectId, path: FileArg, harness?: HarnessId, use_default_for_now?: boolean, size?: StartSize, };
export type ZoomStep = "in" | "out" | "reset";
