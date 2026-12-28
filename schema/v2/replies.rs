// Made by deckhand-gen from crates/deckhand-protocol. Don't edit. (`catalogue::replies` says what it means.)

/// In the order of the commands.
pub static REPLIES: &[&Is] = &[
    &StateGetReply, // state.get
    &HelpReply, // help
    &ProjectReply, // project.add
    &Done, // project.select
    &Done, // project.rename
    &CountReply, // project.forget_missing
    &Done, // project.rescan
    &SessionReply, // workspace.open
    &Done, // workspace.forget
    &Done, // folder.set
    &WorktreeListReply, // worktree.list
    &Done, // worktree.remove
    &SessionReply, // worktree.session
    &SessionReply, // session.open
    &Done, // session.focus
    &Done, // session.show_none
    &NeedingYouReply, // session.next_needing_you
    &Done, // session.close
    &Done, // session.hide
    &Done, // session.pin
    &Done, // session.mark_unread
    &CountReply, // session.mark_all_read
    &ConversationSearchReply, // conversation.search
    &ConversationInfoReply, // conversation.info
    &Done, // conversation.rename
    &SessionReply, // conversation.resume_copy
    &ConversationReceiveCopyReply, // conversation.receive_copy
    &TabReply, // shell.open
    &Done, // tab.close
    &Done, // tab.focus
    &Done, // tab.keep
    &Done, // tab.move
    &PaneReply, // pane.split
    &Done, // pane.close
    &Done, // pane.focus
    &Done, // pane.resize
    &Done, // pane.equalize
    &Done, // pane.zoom
    &Done, // terminal.copy_selection
    &Done, // terminal.open_link
    &Done, // terminal.send_text
    &Done, // view.focus
    &Done, // view.layout
    &Done, // view.panel
    &Done, // view.panel_collapse
    &Done, // view.sidebar
    &Done, // view.fold
    &Done, // view.expand_row
    &Done, // view.sort
    &Done, // view.filter
    &Done, // view.left_tab
    &Done, // view.page_detail
    &Done, // view.job_form
    &Done, // atlas.show
    &SessionReply, // atlas.start
    &Done, // atlas.pick_model
    &Done, // atlas.set_model
    &Done, // atlas.set_name
    &AtlasOverviewReply, // atlas.overview
    &AtlasDraftReply, // atlas.draft
    &NoticeListReply, // notice.list
    &Done, // notice.mark_read
    &Done, // notice.clear
    &Done, // notice.post
    &Done, // confirm.accept
    &Done, // confirm.cancel
    &Done, // ask.answer
    &Done, // request.cancel
    &RequestOutcomeReply, // request.outcome
    &Done, // setting.set
    &Done, // ui.look.set
    &Done, // policy.set
    &Done, // standing_approval.add
    &Done, // standing_approval.revoke
    &Done, // setup.open
    &Done, // setup.refresh_shell_env
    &Done, // quit
    &Done, // token.copy_control
    &Done, // update.check
    &Done, // update.skip
    &Done, // update.later
    &Done, // update.download
    &Done, // update.install
    &Done, // update.set_check
    &Done, // holder.replace
    &Done, // holder.recover
    &Done, // holder.restart
    &UsageReply, // usage.refresh
    &Done, // usage.set_sources
    &Done, // web.set_access
    &Done, // web.set_listen
    &WebPairReply, // web.pair
    &WebDevicesReply, // web.devices
    &Done, // web.revoke
    &Done, // machine.set_enabled
    &Done, // machine.set_reachable
    &MachineReply, // machine.pair
    &Done, // machine.update
    &Done, // machine.repair
    &Done, // machine.remove
    &Done, // machine.rename
    &Done, // machine.connect
    &TabReply, // machine.open_page
    &AgentStarted, // agent.start
    &AgentStarted, // agent.resume
    &Done, // agent.stop
    &Done, // agent.interrupt
    &AgentSetReply, // agent.restart
    &AgentSetReply, // agent.reload
    &Done, // agent.reload_later
    &Done, // agent.dismiss_banner
    &AgentSendReply, // agent.send
    &Done, // agent.reply
    &AgentStatusReply, // agent.status
    &AgentListReply, // agent.list
    &WatchReply, // agent.watch
    &WatchReply, // agent.unwatch
    &AgentInboxReply, // agent.inbox
    &Done, // agent.mail_approve
    &Done, // agent.mail_cancel
    &Done, // agent.mail_drop
    &Done, // agent.mute
    &Done, // agent.held
    &WaitReply, // wait
    &AskUserReply, // ask_user
    &AccountReply, // agent.account.add
    &Done, // agent.account.remove
    &Done, // agent.account.rename
    &Done, // agent.account.set_default
    &OpenedReply, // agent.install
    &ChangeReply, // agent.configure
    &ChangeReply, // agent.configure_reset
    &Done, // agent.extension
    &AgentCapabilitiesReply, // agent.capabilities
    &AgentRuleListReply, // agent.rule.list
    &AgentRuleReply, // agent.rule.set
    &Done, // agent.rule.approve
    &Done, // agent.rule.reject
    &Done, // agent.rule.remove
    &ReportReply, // agent.report
    &Done, // panel.set
    &Done, // panel.remove
    &PanelActionReply, // panel.action
    &Done, // action_item.set
    &Done, // action_item.withdraw
    &ActionItemListReply, // action_item.list
    &Done, // action_item.answer
    &CommentReply, // comment.add
    &Done, // comment.edit
    &Done, // comment.delete
    &Done, // comment.resolve
    &Done, // comment.clear
    &Done, // comment.send
    &Done, // comment.keep
    &CommentListReply, // comment.list
    &CommentTakeReply, // comment.take
    &FileListReply, // file.list
    &FileFindReply, // file.find
    &Done, // file.search
    &PathReply, // file.create
    &PathReply, // file.create_folder
    &PathReply, // file.move
    &FileCopyReply, // file.copy
    &FileTrashReply, // file.trash
    &PathReply, // file.restore
    &Done, // file.reveal_outside
    &TextReply, // file.copy_path
    &TabReply, // file.open
    &FileShowReply, // file.show
    &Done, // file_tree.expand
    &Done, // file_tree.collapse_all
    &Done, // file_tree.reveal
    &Done, // file_tree.set_root
    &Done, // file_tree.filter
    &Done, // file_tree.hide_ignored
    &Done, // file_tree.page
    &DocOpenReply, // doc.open
    &DocEditReply, // doc.edit
    &DocSaveReply, // doc.save
    &DocRevReply, // doc.reload
    &Done, // doc.keep
    &DocCompareReply, // doc.compare
    &DocRevReply, // doc.undo
    &DocRevReply, // doc.redo
    &DocCloseReply, // doc.close
    &DocRecoverReply, // doc.recover
    &DocImageReply, // doc.image
    &DocStateReply, // doc.state
    &Done, // doc.goto
    &Done, // doc.wrap
    &TabReply, // doc.open_markdown
    &Done, // doc.view_source
    &Done, // doc.scroll
    &OpenedReply, // doc.follow_link
    &TabReply, // changes.open
    &ChangesListReply, // changes.list
    &Done, // changes.select
    &Done, // changes.stage
    &Done, // changes.unstage
    &Done, // changes.discard
    &Done, // changes.commit
    &TabReply, // changes.diff_file
    &DockReply, // dock.create
    &DockListReply, // dock.list
    &DockReply, // dock.add_resource
    &DockReply, // dock.remove_resource
    &RecipeReply, // dock.recipe_save
    &Done, // dock.recipe_delete
    &TabReply, // browser.open
    &Done, // browser.navigate
    &Done, // browser.back
    &Done, // browser.forward
    &Done, // browser.reload
    &Done, // browser.stop
    &BrowserTabsReply, // browser.tabs
    &BrowserReadReply, // browser.read
    &ScreenshotReply, // browser.screenshot
    &BrowserWaitReply, // browser.wait
    &PageLogReply, // browser.console
    &PageNetworkReply, // browser.network
    &PointerReply, // browser.click
    &PointerReply, // browser.hover
    &TypeReply, // browser.type
    &PressReply, // browser.press
    &ScrollReply, // browser.scroll
    &SelectReply, // browser.select
    &UploadReply, // browser.upload
    &Done, // browser.zoom
    &Done, // browser.find
    &Done, // browser.find_close
    &Done, // browser.edit
    &Done, // browser.devtools
    &Done, // browser.open_outside
    &Done, // browser.download
    &Done, // browser.answer_dialog
    &Done, // browser.answer_permission
    &PopupReply, // browser.answer_popup
    &Done, // browser.answer_upload
    &Done, // browser.stop_agent
    &Done, // browser.take_over
    &TabReply, // app.open
    &AppListReply, // app.list
    &Done, // app.restart
    &CountReply, // app.input
    &AppEventsReply, // app.events
    &AppCallReply, // app.call
    &AppScreenshotReply, // app.screenshot
    &Done, // app.inspect
    &MemorySearchReply, // memory.search
    &MemoryOpenReply, // memory.open
    &NoteReply, // memory.note
    &ForgetReply, // memory.forget
    &LogReply, // memory.log
    &TimelineReply, // memory.timeline
    &NapReply, // memory.nap
    &ForgetBlockReply, // memory.forget_block
    &NoteReply, // memory.pin
    &NoteReply, // memory.lock
    &NoteReply, // memory.move
    &Done, // memory.undo
    &SqlReply, // memory.sql
    &MemoryExportReply, // memory.export
    &Done, // memory.rebuild
    &Done, // memory.set_enabled
    &Done, // memory.set_retention
    &Done, // memory.link_projects
    &SkillListReply, // skill.list
    &SkillReply, // skill.write
    &LintReply, // skill.lint
    &SkillReply, // skill.graduate
    &SkillReply, // skill.scope
    &SkillsTrusted, // skill.trust
    &SkillVerifyReply, // skill.verify
    &AdoptReply, // skill.remove
    &Done, // skill.purge
    &Done, // skill.record_use
    &AdoptReply, // skill.adopt
    &AgentProfileListReply, // agent.profile.list
    &ProfileReply, // agent.profile.set
    &ProfileReply, // agent.profile.create
    &ProfileReply, // agent.profile.clone
    &ProfileReply, // agent.profile.remove
    &ProfileReply, // agent.profile.archive
    &Done, // agent.profile.purge
    &AdoptReply, // agent.profile.adopt
    &InstructionsReply, // library.instructions
    &InstructionReply, // library.instructions_set
    &AdoptReply, // library.instructions_adopt
    &InstructionPlanReply, // library.instruction_plan
    &InstructionPlanReply, // library.instruction_apply
    &ToolsReply, // library.tools
    &ChangeReply, // library.tool_activate
    &ChangeReply, // library.tool_policy
    &PromptReply, // library.prompt_create
    &TemplateReply, // library.template_save
    &TemplateReply, // library.template_apply
    &TemplateReply, // library.template_sync
    &ChangeReply, // library.template_unlink
    &AdoptionsReply, // library.adoptions
    &Done, // library.adoption_restore
    &Done, // library.adoption_purge
    &LedgerReply, // ledger.list
    &LedgerCheckReply, // ledger.check
    &ChangeReply, // ledger.record
    &UndoReply, // ledger.undo
    &ProposalsReply, // proposal.list
    &ProposalReply, // proposal.approve
    &ProposalReply, // proposal.dismiss
    &RejectedReply, // proposal.rejected
    &Done, // proposal.restore
    &GrantReply, // grant.create
    &GrantsReply, // grant.list
    &Done, // grant.pause
    &Done, // grant.resume
    &Done, // grant.revoke
    &Done, // grant.narrow
    &UndoReply, // grant.undo_group
    &JobListReply, // job.list
    &JobRunsReply, // job.runs
    &JobReportReply, // job.report
    &Done, // job.follow_up
    &JobReply, // job.run
    &CountReply, // job.stop
    &Done, // job.pause
    &Done, // job.resume
    &JobReply, // job.save
    &JobReply, // job.create
    &Done, // job.mark_read
    &Done, // job.set_enabled
    &Done, // job.trash
    &Done, // job.set_owner
    &OpenedReply, // job.open
    &Done, // job.set_pi_path
    &Done, // job.set_limits
    &ServiceListReply, // service.list
    &ServiceLogsReply, // service.logs
    &ServiceStateReply, // service.start
    &ServiceStateReply, // service.stop
    &ServiceStateReply, // service.restart
    &ServiceReply, // service.save
    &Done, // service.delete
    &PluginListReply, // plugin.list
    &PluginListReply, // plugin.check
    &PluginListReply, // plugin.reload
    &PluginReply, // plugin.propose
    &PluginReply, // plugin.approve
    &Done, // plugin.approve_remote_panel
    &Done, // plugin.revoke_remote_panel
    &PluginDisableReply, // plugin.disable
    &PluginRevertReply, // plugin.revert
    &PluginOpenReply, // plugin.open
    &Done, // plugin.set_enabled
    &Done, // plugin.pause_all
    &Done, // plugin.allow_hide_rows
    &Done, // plugin.action
    &Done, // plugin.register_action
    &Done, // plugin.report
    &PluginPromptAnswer, // plugin.prompt
    &Done, // plugin.prompt_reply
    &ExecReply, // plugin.exec
    &ExecStatusReply, // plugin.exec_status
    &Done, // plugin.exec_cancel
    &Done, // plugin.bar_set
    &Done, // plugin.bar_remove
    &Done, // plugin.style_set
    &Done, // plugin.style_clear
    &StoreReply, // plugin.store
];

pub static AccountReply: Is = Record(&[must("account", &Text(Others)), may("tab", &Ident("tab"))]);
pub static ActionItem: Is = Record(&[must("asked", &ActionItemSet), must("free_text", &Truth), must("rev", &Number), must("state", &ActionItemState)]);
pub static ActionItemListReply: Is = Record(&[must("items", &List(&ActionItem))]);
pub static ActionItemSet: Is = Record(&[may("context", &Text(Others)), must("item", &Text(Others)), may("only_options", &Truth), may("options", &List(&AskOption)), may("otherwise", &Text(Others)), must("question", &Text(Others)), may("several", &Truth)]);
pub static ActionItemState: Is = Kinds("state", &[("open", &ItemOpen), ("answered", &ItemAnswered), ("withdrawn", &ItemWithdrawn)]);
pub static ActivityState: Is = Kinds("state", &[("not_started", &NotStarted), ("working", &Working), ("waiting_on_background", &WaitingOnBackground), ("needs_user", &NeedsUser), ("parked", &Parked), ("idle", &Idle), ("unknown", &Unknown), ("exited", &Exited)]);
pub static AdoptReply: Is = Record(&[may("change", &Ident("change")), must("digest", &Ident("")), must("done", &Truth), must("items", &List(&AdoptRow)), may("proposal", &Ident("proposal"))]);
pub static AdoptRow: Is = Record(&[may("account", &Text(Others)), must("archived", &Truth), may("backup", &Ident("adoption")), may("bytes", &Number), must("can_archive", &Truth), may("description", &Text(Others)), may("failed", &Text(Others)), may("files", &List(&Text(Others))), may("files_trusted", &Truth), may("harness", &Ident("")), may("links_kept", &List(&Text(Others))), may("links_removed", &List(&Text(Others))), must("name", &Text(Others)), may("skipped", &Text(Others)), must("source", &Text(Others)), must("to", &Text(Others)), may("under_link", &Truth)]);
pub static AdoptionRow: Is = Record(&[may("account", &Text(Others)), must("archived", &Truth), must("at", &Moment), must("backup", &Ident("adoption")), may("harness", &Ident("")), must("kind", &Text(Others)), may("links", &List(&LinkRow)), must("name", &Text(Others)), may("restored", &Moment), may("source", &Text(Others)), may("to", &Text(Others))]);
pub static AdoptionsReply: Is = Record(&[must("backups", &List(&AdoptionRow))]);
pub static AgentCapabilitiesReply: Is = Record(&[must("harnesses", &List(&HarnessRow))]);
pub static AgentInboxReply: Is = Record(&[must("mail", &List(&MailRow))]);
pub static AgentListReply: Is = Record(&[must("agents", &List(&AgentRow)), may("level", &Choice), may("watching", &List(&WatchRow))]);
pub static AgentNeed: Is = Record(&[may("offer", &Choice), must("restart", &Truth), may("runs", &Text(Others)), must("state", &Choice)]);
pub static AgentNews: Is = Record(&[must("activity", &ActivityState), must("agent", &Ident("agent")), may("result", &Text(Others)), may("result_file", &Text(Others)), must("run", &Number), may("stalled", &Moment), must("title", &Text(Others)), may("unheard", &Text(Others))]);
pub static AgentPanel: Is = Record(&[must("panel", &Text(Others)), must("rev", &Number), must("rows", &List(&PanelRow)), must("title", &Text(Others))]);
pub static AgentProfileListReply: Is = Record(&[may("as_of", &Moment), must("native", &List(&NativeRow)), may("problem", &Text(Others)), must("profiles", &List(&ProfileRow)), must("templates", &List(&ProfileTemplate))]);
pub static AgentRow: Is = Record(&[may("account", &Text(Others)), must("activity", &ActivityState), must("agent", &Ident("agent")), must("confinement", &Choice), may("context", &ContextUse), may("conversation", &Ident("conversation")), may("folder", &Text(Others)), must("harness", &Ident("")), may("last_message", &Text(Others)), may("model", &Text(Others)), may("muted", &Truth), may("parent", &Ident("agent")), must("placement", &Placement), must("role", &Choice), must("run", &Number), may("session", &Ident("session")), may("stalled", &Moment), may("tab", &Ident("tab")), may("tasks", &List(&TaskRow)), may("thinking", &Text(Others)), may("title", &Text(Others))]);
pub static AgentRuleListReply: Is = Record(&[must("rules", &List(&AgentRuleRow))]);
pub static AgentRuleReply: Is = Record(&[must("pending", &Truth), must("rule", &Ident("rule"))]);
pub static AgentRuleRow: Is = Record(&[must("by", &Caller), may("created", &Moment), must("harness", &Ident("")), may("install", &Text(Others)), may("min_version", &Text(Others)), must("pending", &Truth), must("row", &Text(Others)), must("rule", &Ident("rule")), may("runs_install", &Text(Others)), may("runs_update", &Text(Others)), must("status", &List(&StatusRule)), may("update", &Text(Others)), may("why", &Text(Others))]);
pub static AgentSendReply: Is = Record(&[may("ahead", &Number), may("expires", &Moment), must("mail", &Ident("mail")), must("state", &Choice), may("waits", &Text(Deckhand))]);
pub static AgentSetReply: Is = Record(&[must("cant", &List(&Ident("agent"))), must("now", &List(&Ident("agent"))), must("once_idle", &List(&Ident("agent")))]);
pub static AgentStarted: Is = Record(&[must("agent", &Ident("agent")), may("already_running", &Truth), may("conversation", &Ident("conversation")), may("session", &Ident("session")), may("tab", &Ident("tab")), may("warnings", &List(&Text(Others)))]);
pub static AgentStatusReply: Is = Record(&[must("agent", &AgentRow), may("result", &Text(Others)), may("result_file", &Text(Others)), may("tail", &List(&SaidRow))]);
pub static AgentTab: Is = Record(&[may("action_items", &List(&ActionItem)), must("agent", &Ident("agent")), may("banner", &Banner), may("held", &List(&HeldText)), may("held_revision", &Number), may("held_why", &Choice), may("needs", &List(&AgentNeed)), may("panels", &List(&AgentPanel)), may("todos", &List(&Todo)), may("waiting_mail", &List(&MailRow))]);
pub static AnswerNews: Is = Record(&[must("ask", &Ident("ask")), must("chosen", &List(&Text(Others))), may("part", &Number), may("parts", &Number), must("question", &Text(Others)), may("text", &Text(User)), may("text_gone", &Truth)]);
pub static AnsweredDetail: Is = Record(&[must("mail", &Ident("mail")), must("text", &Text(Others))]);
pub static AnsweredRequest: Is = Record(&[must("answer", &Replied)]);
pub static AppCallReply: Is = Record(&[must("result", &Json(Others))]);
pub static AppErrorDetail: Is = Record(&[must("data", &Json(Others))]);
pub static AppEventRow: Is = Record(&[must("event", &Json(Others)), must("seq", &Number)]);
pub static AppEventsReply: Is = Record(&[may("after", &Number), must("events", &List(&AppEventRow)), must("next", &Number)]);
pub static AppListReply: Is = Record(&[must("apps", &List(&AppRow)), must("session", &Ident("session"))]);
pub static AppRow: Is = Record(&[must("argv", &List(&Text(Others))), must("folder", &Text(Others)), must("name", &Text(Others))]);
pub static AppScreenshotReply: Is = Record(&[must("picture", &ScreenshotReply), must("seq", &Number), must("tick", &Number)]);
pub static AppTab: Is = Record(&[must("argv", &List(&Text(Others))), may("exit", &Exit), may("folder", &Text(Others)), may("inspected", &Truth), may("message", &Text(Others)), must("state", &Choice)]);
pub static AskOption: Is = Record(&[may("about", &Text(Others)), must("label", &Text(Others))]);
pub static AskRow: Is = Record(&[must("ask", &Ident("ask")), must("asked", &Asked), must("at", &Moment), must("by", &Caller), may("project", &Ident("project")), may("session", &Ident("session")), may("tab", &Ident("tab")), may("until", &Moment)]);
pub static AskUserReply: Is = Record(&[must("ask", &Ident("ask")), must("chosen", &List(&Text(Others))), may("text", &Text(User))]);
pub static Asked: Is = Kinds("kind", &[("confirm", &AskedToConfirm), ("question", &AskedByAgent), ("terminal", &AskedInTerminal), ("plugin", &AskedByPlugin)]);
pub static AskedByAgent: Is = Record(&[must("free_text", &Truth), must("options", &List(&AskOption)), must("question", &Text(Others)), must("several", &Truth)]);
pub static AskedByPlugin: Is = Record(&[may("items", &List(&Text(Others))), may("placeholder", &Text(Others)), must("plugin", &Ident("")), must("question", &Text(Others)), must("wants", &Choice)]);
pub static AskedInTerminal: Is = Record(&[must("question", &Text(Others))]);
pub static AskedToConfirm: Is = Record(&[must("command", &OrNew), may("detail", &Text(Others)), must("may_cancel", &Truth), must("summary", &Text(Others)), may("token", &Secret)]);
pub static AtlasDraftReply: Is = Record(&[must("copied", &Truth), may("why", &Text(Others))]);
pub static AtlasOverviewReply: Is = Record(&[must("asks_again", &Truth), must("drafts", &Number), must("jobs_unread", &Number), may("main_folder", &Text(Others)), must("memory_bytes", &Number), must("memory_indexing", &Truth), must("memory_texts", &Number), may("plugins_folder", &Text(Others)), must("plugins_waiting", &Number), must("proposals", &Number)]);
pub static AtlasTab: Is = Record(&[must("page", &Choice)]);
pub static Banner: Is = Record(&[must("kind", &Choice), may("revision", &Ident("")), must("text", &Text(Others)), may("until", &Moment)]);
pub static BlockedAction: Is = Record(&[must("command", &Text(Others)), may("folder", &Text(Others)), must("sha256", &Ident("")), must("tool", &Text(Others))]);
pub static BlockedPopup: Is = Record(&[must("ask", &Ident("ask")), must("url", &Text(Others))]);
pub static BranchRow: Is = Record(&[may("ahead", &Number), may("behind", &Number), may("committed", &Moment), must("current", &Truth), may("merged", &Truth), must("name", &Text(Others)), may("subject", &Text(Others)), may("upstream", &Text(Others))]);
pub static BrokenNote: Is = Record(&[must("name", &Text(Others)), must("note", &Text(Others)), must("why", &Text(Others))]);
pub static BrowserReadReply: Is = Record(&[must("chars", &Number), must("frames", &Number), must("mode", &Choice), must("text", &Text(Others)), must("title", &Text(Others)), must("truncated", &Truth), must("url", &Text(Others))]);
pub static BrowserRow: Is = Record(&[may("connected", &Truth), must("device", &Ident("device")), must("name", &Text(Others)), must("paired", &Moment), may("seen", &Moment), may("this_one", &Truth)]);
pub static BrowserTabRow: Is = Record(&[must("comments", &Number), must("loading", &Truth), must("on_screen", &Truth), must("page", &Choice), must("recording", &List(&Choice)), must("session", &Ident("session")), must("tab", &Ident("tab")), must("title", &Text(Others)), must("url", &Text(Others))]);
pub static BrowserTabsReply: Is = Record(&[must("tabs", &List(&BrowserTabRow))]);
pub static BrowserWaitReply: Is = Record(&[must("waited_ms", &Number)]);
pub static Caller: Is = Kinds("kind", &[("user_here", &Record(&[])), ("user_in_browser", &Record(&[must("device", &Ident("device"))])), ("user_elsewhere", &Record(&[must("machine", &Ident(""))])), ("agent", &Record(&[must("agent", &Ident("agent")), must("role", &Choice)])), ("sandboxed", &Record(&[must("sandbox", &Ident("sandbox")), must("session", &Ident("session"))])), ("script", &Record(&[])), ("plugin", &Record(&[must("plugin", &Ident(""))])), ("app", &Record(&[must("tab", &Ident("tab"))])), ("tab_host", &Record(&[must("tab", &Ident("tab"))])), ("core", &Record(&[]))]);
pub static Cell: Is = Either(&[&Number, &Text(Others), &Nothing]);
pub static ChangeReply: Is = Record(&[may("change", &Ident("change")), may("proposal", &Ident("proposal"))]);
pub static ChangeRow: Is = Record(&[may("added", &Number), must("binary", &Truth), must("credential", &Truth), must("file", &ChangedFile), may("from", &Text(Others)), may("removed", &Number), must("scope", &Choice), must("staged", &Choice)]);
pub static ChangedFile: Is = Record(&[must("path", &Text(Others)), must("state", &Choice)]);
pub static ChangedOutside: Is = Record(&[may("change", &Ident("change")), must("expected", &Ident("")), must("kind", &Choice), may("now", &Ident("")), must("path", &Text(Others))]);
pub static ChangesListReply: Is = Record(&[may("ahead", &Number), may("branch", &Text(Others)), may("default_branch", &Text(Others)), must("files", &List(&ChangeRow)), must("loading", &Truth), may("problem", &Text(Others)), must("root", &Text(Others)), must("truncated", &Truth)]);
pub static ChangesTab: Is = Record(&[must("root", &Text(Others))]);
pub static CheckResult: Is = Record(&[must("command", &Text(Others)), must("output", &Text(Others)), must("state", &Choice), must("truncated", &Truth)]);
pub static CheckRun: Is = Record(&[must("at", &Moment), may("head", &Text(Others)), must("results", &List(&CheckResult)), must("state", &Choice), may("summary", &Text(Others))]);
pub static ChoiceDetail: Is = Record(&[may("account", &Text(Others)), must("harness", &Ident("")), must("project", &Ident("project"))]);
pub static CommentImage: Is = Record(&[must("number", &Number), must("path", &Text(Others))]);
pub static CommentListReply: Is = Record(&[must("comments", &List(&CommentRow))]);
pub static CommentReply: Is = Record(&[must("comment", &Ident("comment"))]);
pub static CommentRow: Is = Record(&[must("comment", &Ident("comment")), may("end_line", &Number), must("has_crop", &Truth), may("hunk", &Text(Others)), may("line", &Number), must("number", &Number), may("path", &Text(Others)), must("resolved", &Truth), must("session", &Ident("session")), may("shortened", &Truth), must("source", &Choice), may("tab", &Ident("tab")), must("text", &Text(User)), must("what", &Text(Others))]);
pub static CommentTakeReply: Is = Record(&[may("attachment", &Ident("attachment")), must("count", &Number), may("images", &List(&CommentImage)), must("more", &Number), may("text", &Text(Others))]);
pub static ContextUse: Is = Record(&[must("at", &Moment), must("estimated", &Truth), must("used", &Number), must("window", &Number)]);
pub static ConversationInfoReply: Is = Record(&[may("changed", &Moment), must("conversation", &Ident("conversation")), may("created", &Moment), may("file", &Text(Others)), must("folder", &Text(Others)), must("harness", &Ident("")), may("model", &Text(Others)), may("project", &Ident("project")), must("text", &Text(Others)), must("title", &Text(Others)), may("used", &Moment)]);
pub static ConversationReceiveCopyReply: Is = Record(&[may("session", &Ident("session"))]);
pub static ConversationSearchReply: Is = Record(&[must("hits", &List(&Ident("conversation"))), must("serial", &Number)]);
pub static CountReply: Is = Record(&[must("count", &Number), may("failures", &List(&Text(Others)))]);
pub static CurrentRun: Is = Record(&[may("agent", &Ident("agent")), may("output", &Text(Others)), may("progress", &Text(Others)), must("run", &Ident("run")), may("scheduled", &Moment), must("started", &Moment), must("turns", &Number)]);
pub static Detail: Is = Kinds("kind", &[("quota", &QuotaDetail), ("room", &RoomDetail), ("present", &PresentDetail), ("choice", &ChoiceDetail), ("answered", &AnsweredDetail), ("held", &HeldDetail), ("app", &AppErrorDetail)]);
pub static DocCloseReply: Is = Record(&[must("closed", &Truth), may("why", &Text(Others))]);
pub static DocCompareReply: Is = Record(&[must("rev", &Number), must("text", &Streamed), must("with", &Choice)]);
pub static DocEditReply: Is = Record(&[must("rebased", &Truth), must("rev", &Number)]);
pub static DocGit: Is = Record(&[must("added", &Number), must("modified", &Number), must("removed", &Number), must("tracked", &Truth)]);
pub static DocImageReply: Is = Record(&[must("image", &Streamed), must("kind", &Choice)]);
pub static DocOpenReply: Is = Record(&[must("doc", &Ident("doc")), must("line_end", &Choice), may("mine", &Number), must("oldest_base", &Number), must("readonly", &Truth), must("rev", &Number), may("saved", &Number), must("serial", &Ident("")), must("text", &Streamed)]);
pub static DocPlace: Is = Record(&[must("column", &Number), must("line", &Number)]);
pub static DocRecoverReply: Is = Record(&[may("disk", &Streamed), may("diverged", &Truth), may("doc", &Ident("doc")), may("missing", &Truth), may("text", &Streamed)]);
pub static DocRevReply: Is = Record(&[must("rev", &Number)]);
pub static DocSaveReply: Is = Record(&[must("disk", &Ident("")), must("saved", &Number)]);
pub static DocSelection: Is = Record(&[must("bytes", &Number), must("from", &DocPlace), must("text", &Text(Others)), must("to", &DocPlace)]);
pub static DocStateReply: Is = Record(&[must("bytes", &Number), may("column", &Number), must("disk", &Choice), must("doc", &Ident("doc")), may("git", &DocGit), may("indent", &Text(Deckhand)), may("language", &Text(Others)), may("line", &Number), must("line_end", &Choice), must("lines", &Number), must("path", &Text(Others)), must("readonly", &Truth), must("rev", &Number), may("saved", &Number), may("selection", &DocSelection), may("shown_as", &Choice), may("tab", &Ident("tab")), may("visible", &LineRange), may("wrap", &Truth)]);
pub static DocTab: Is = Record(&[may("compared_with", &Choice), may("doc", &Ident("doc")), must("path", &Text(Others)), must("view", &Choice)]);
pub static DockListReply: Is = Record(&[must("docks", &List(&DockRow)), must("recipes", &List(&RecipeRow))]);
pub static DockReply: Is = Record(&[must("dock", &Ident("dock")), may("folder", &Text(Others)), may("missing", &List(&Text(Others))), may("project", &Ident("project")), may("session", &Ident("session")), may("tools", &List(&Text(Others))), may("tools_problem", &Text(Others))]);
pub static DockResource: Is = Record(&[must("alias", &Text(Others)), may("branch", &Text(Others)), must("method", &Choice), must("source", &Text(Others))]);
pub static DockRow: Is = Record(&[must("created", &Moment), must("dock", &Ident("dock")), may("folder", &Text(Others)), must("name", &Text(Others)), may("opened", &Moment), may("project", &Ident("project")), may("recipe", &Ident("recipe")), must("resources", &List(&DockedResource)), may("unfinished", &Text(Others))]);
pub static DockedResource: Is = Record(&[may("at", &Text(Others)), must("live", &Truth), must("resource", &DockResource), may("warning", &Text(Others))]);
pub static Done: Is = Record(&[]);
pub static DownloadRow: Is = Record(&[may("asks_first", &Truth), must("done", &Truth), must("download", &Ident("download")), may("failed", &Text(Others)), must("name", &Text(Others)), may("path", &Text(Others)), must("received", &Number), may("total", &Number)]);
pub static ExecReply: Is = Record(&[must("exec", &Ident("exec")), must("state", &Choice)]);
pub static ExecStatusReply: Is = Record(&[may("cancelled", &Truth), may("duration_ms", &Number), must("exec", &Ident("exec")), may("exit", &Exit), may("refusal", &Refusal), must("state", &Choice), may("stderr", &Text(Others)), may("stdout", &Text(Others)), may("timed_out", &Truth), may("truncated", &Truth)]);
pub static Exit: Is = Record(&[may("code", &Number), may("signal", &Number)]);
pub static Exited: Is = Record(&[must("outcome", &Outcome)]);
pub static Failed: Is = Record(&[must("code", &Choice), may("message", &Text(Others))]);
pub static FileCopyReply: Is = Record(&[must("copied", &Number), must("failed", &List(&PathProblem)), must("path", &Text(Others)), must("skipped", &List(&PathProblem)), may("stopped", &Text(Others))]);
pub static FileEntry: Is = Record(&[may("git", &Choice), must("kind", &Choice), must("name", &Text(Others))]);
pub static FileFindReply: Is = Record(&[must("loading", &Truth), must("more", &Number), must("paths", &List(&Text(Others))), may("problem", &Text(Others)), must("root", &Text(Others))]);
pub static FileListReply: Is = Record(&[must("entries", &List(&FileEntry)), must("git_pending", &Truth), may("more", &Number), must("path", &Text(Others)), may("problem", &Text(Others))]);
pub static FileShowReply: Is = Record(&[must("already_open", &Truth), must("path", &Text(Others)), must("session", &Ident("session")), must("shown_as", &Choice), must("tab", &Ident("tab"))]);
pub static FileTrashReply: Is = Record(&[must("failed", &List(&PathProblem)), must("trashed", &List(&TrashedFile))]);
pub static ForgetBlockReply: Is = Record(&[must("block", &Text(Others)), must("change", &Ident("change")), must("waiting", &Number)]);
pub static ForgetReply: Is = Record(&[may("also", &List(&Ident(""))), must("change", &Ident("change")), may("entries", &Text(Others)), may("note", &Ident("note")), may("still_in", &List(&Ident("conversation")))]);
pub static GrantGroupRow: Is = Record(&[must("changes", &Number), must("grant", &Ident("grant")), must("group", &Ident("change")), must("last", &Moment), must("opened", &Moment), must("state", &Choice), must("target", &Text(Others))]);
pub static GrantReply: Is = Record(&[must("grant", &Ident("grant"))]);
pub static GrantRow: Is = Record(&[must("actions", &List(&Choice)), must("created", &Moment), may("ended", &Moment), must("grant", &Ident("grant")), must("harness", &Ident("")), may("last_used", &Moment), must("lasts", &Choice), must("profile", &Text(Others)), must("state", &Choice), must("targets", &List(&Text(Others)))]);
pub static GrantsReply: Is = Record(&[must("grants", &List(&GrantRow)), must("groups", &List(&GrantGroupRow)), may("problem", &Text(Others)), may("propose_only", &Text(Others))]);
pub static HandedOff: Is = Record(&[may("conversation", &Ident("conversation")), may("detail", &Text(Others)), must("folder", &Text(Others)), must("key", &Text(Others)), may("reason", &Text(Others)), may("session", &Ident("session")), must("status", &Choice)]);
pub static HarnessRow: Is = Record(&[must("can", &Names(Deckhand, &Choice)), must("harness", &Ident("")), must("installed", &Truth), may("instructions", &List(&Text(Others))), must("isolation", &Choice), may("isolation_note", &Text(Deckhand)), may("library", &List(&LibrarySupport)), may("models", &List(&Text(Others))), must("name", &Text(Others)), may("notes", &List(&Text(Others))), must("terminals", &Truth), may("version", &Text(Others))]);
pub static HeldDetail: Is = Record(&[must("agent", &Ident("agent")), may("tab", &Ident("tab"))]);
pub static HeldText: Is = Record(&[must("at", &Moment), must("from", &Caller), must("maybe_there", &Truth), must("text", &Text(Others))]);
pub static HelpReply: Is = Record(&[must("commands", &List(&HelpRow)), must("text", &Text(Others))]);
pub static HelpRow: Is = Record(&[must("about", &Text(Deckhand)), may("arguments", &Json(Deckhand)), must("asks_first", &Choice), must("command", &OrNew), may("example", &Json(Deckhand)), may("reply", &Json(Deckhand))]);
pub static Idle: Is = Record(&[may("after", &Choice)]);
pub static ImageData: Is = Record(&[must("data", &Text(Others)), must("mime", &Text(Others))]);
pub static InstructionLayer: Is = Record(&[must("bytes", &Number), must("delivery", &Choice), may("hash", &Ident("")), must("kind", &Choice), may("path", &Text(Others)), may("reason", &Text(Others))]);
pub static InstructionPlanReply: Is = Record(&[must("plans", &List(&InstructionPlanRow))]);
pub static InstructionPlanRow: Is = Record(&[must("applies", &Choice), may("change", &Ident("change")), must("conflicts", &List(&Text(Others))), must("digest", &Ident("")), may("failed", &Text(Others)), must("harness", &Ident("")), must("layers", &List(&InstructionLayer)), may("stale", &Text(Others)), must("text", &Text(Others)), may("to", &Text(Others)), must("up_to_date", &Truth), may("written", &Moment)]);
pub static InstructionReply: Is = Record(&[may("backup", &Ident("adoption")), must("bytes", &Number), may("change", &Ident("change")), may("hash", &Ident("")), may("mode", &Choice), must("path", &Text(Others)), may("proposal", &Ident("proposal"))]);
pub static InstructionRow: Is = Record(&[may("hash", &Ident("")), must("mode", &Choice), may("note", &Text(Others)), may("path", &Text(Others)), must("read_only", &Truth), must("target", &InstructionTarget), must("text", &Text(Others)), must("tokens", &Number), must("warnings", &List(&Choice))]);
pub static InstructionTarget: Is = Kinds("kind", &[("everyone", &Record(&[])), ("harness", &Record(&[must("harness", &Ident(""))]))]);
pub static InstructionsReply: Is = Record(&[must("files", &List(&InstructionRow)), must("native", &List(&NativeRow))]);
pub static ItemAnswered: Is = Record(&[must("chosen", &List(&Text(Others))), may("held", &Truth), must("rev", &Number), may("shortened", &Truth), may("text", &Text(User))]);
pub static ItemNews: Is = Record(&[must("item", &ActionItem)]);
pub static ItemOpen: Is = Record(&[]);
pub static ItemWithdrawn: Is = Record(&[]);
pub static JobListReply: Is = Record(&[must("broken", &List(&BrokenNote)), may("folder", &Text(Others)), must("jobs", &List(&JobRow)), may("note", &JobText), must("paused", &Truth), must("unread", &Number)]);
pub static JobNote: Is = Record(&[must("access", &Choice), may("model", &Text(Others)), must("notify", &Choice), may("prompt", &Text(Others)), may("run_seconds", &Number), may("run_turns", &Number), must("steps", &Number)]);
pub static JobOwner: Is = Kinds("kind", &[("project", &Record(&[must("project", &Ident("project"))])), ("atlas", &Record(&[])), ("chats", &Record(&[])), ("nobody", &Record(&[]))]);
pub static JobReply: Is = Record(&[must("job", &Ident("")), may("path", &Text(Others)), may("run", &Ident("run"))]);
pub static JobReportReply: Is = Record(&[must("run", &RunRow), must("text", &Text(Others)), must("truncated", &Truth)]);
pub static JobRow: Is = Record(&[may("broken", &Text(Others)), may("current", &CurrentRun), must("enabled", &Truth), may("folder", &Text(Others)), must("job", &Ident("")), may("last", &RunRow), must("name", &Text(Others)), may("next", &Moment), may("note", &JobNote), may("owner", &JobOwner), may("owner_folder", &Text(Others)), may("owner_name", &Text(Others)), may("owner_unknown", &Truth), may("path", &Text(Others)), must("paused", &Truth), may("paused_why", &Text(Others)), must("placement", &Placement), may("project", &Ident("project")), must("queued", &Truth), may("recent", &List(&Text(Others))), must("schedule", &Text(Others)), must("schedule_words", &Text(Others)), must("unread", &Number), may("warnings", &List(&Text(Others)))]);
pub static JobRunsReply: Is = Record(&[must("runs", &List(&RunRow))]);
pub static JobText: Is = Record(&[must("hash", &Ident("")), must("text", &Text(Others))]);
pub static LedgerCheckReply: Is = Record(&[must("changed_outside", &List(&ChangedOutside)), must("checked", &Number), may("unreadable", &List(&Text(Others)))]);
pub static LedgerReply: Is = Record(&[may("after", &Ident("change")), must("changes", &List(&LedgerRow)), may("recovered", &Text(Others)), may("unreadable", &Text(Others))]);
pub static LedgerRow: Is = Record(&[must("action", &Text(Others)), must("at", &Moment), may("before", &Ident("")), may("by", &Caller), must("change", &Ident("change")), may("group", &Ident("change")), may("hash", &Ident("")), must("kind", &Choice), must("path", &Text(Others)), may("paths", &List(&Text(Others))), must("state", &Choice), may("summary", &Text(Others)), must("undoable", &Truth), may("undone_with", &List(&Ident("change"))), may("why", &Text(Others))]);
pub static LeftOutNews: Is = Record(&[must("count", &Number)]);
pub static LibrarySupport: Is = Record(&[must("applies", &Choice), must("can", &List(&Text(Others))), must("kind", &Text(Others)), must("managed_elsewhere", &Truth), may("note", &Text(Others))]);
pub static Lift: Is = Record(&[must("also", &List(&SettingRef)), may("capability", &Choice), must("setting", &SettingRef)]);
pub static LineRange: Is = Record(&[must("from", &Number), must("to", &Number)]);
pub static LinkRow: Is = Record(&[must("link", &Text(Others)), must("to", &Text(Others))]);
pub static LintReply: Is = Record(&[must("problems", &List(&Text(Others)))]);
pub static LogReply: Is = Record(&[must("entry", &Text(Others)), may("nap", &NapTask)]);
pub static Lost: Is = Record(&[]);
pub static MachineReply: Is = Record(&[must("machine", &Ident("")), may("tab", &Ident("tab"))]);
pub static MachineRow: Is = Record(&[may("address", &Text(Others)), must("arch", &Text(Others)), may("can_update", &Truth), may("core", &Text(Others)), may("doing", &Text(Others)), must("machine", &Ident("")), must("name", &Text(Others)), must("os", &Text(Others)), may("problem", &Text(Others)), may("said", &Text(Others)), may("seen", &Moment), may("starts_at_login", &Truth), must("state", &Choice), may("version", &Text(Others))]);
pub static MailNews: Is = Record(&[must("expects_reply", &Truth), must("from", &Sender), may("images", &Number), must("mail", &Ident("mail")), must("text", &Text(Others))]);
pub static MailRow: Is = Record(&[must("bytes", &Number), must("expects_reply", &Truth), may("expires", &Moment), must("from", &Sender), may("images", &List(&ImageData)), must("mail", &Ident("mail")), must("state", &Choice), may("text", &Text(Others))]);
pub static ManagedOnly: Is = Record(&[must("everywhere", &Truth), must("here", &Choice), must("on", &Truth)]);
pub static ManifestAction: Is = Record(&[may("handler", &Text(Others)), must("id", &Text(Others)), may("shortcut", &Text(Others)), may("subtitle", &Text(Others)), must("title", &Text(Others))]);
pub static ManifestEvent: Is = Record(&[must("event", &Text(Others))]);
pub static ManifestLayout: Is = Record(&[must("file", &Text(Others)), must("id", &Text(Others)), must("title", &Text(Others))]);
pub static ManifestLinkHandler: Is = Record(&[may("action", &Text(Others)), must("id", &Text(Others)), may("pane", &Text(Others)), must("pattern", &Text(Others))]);
pub static ManifestPane: Is = Record(&[may("argv", &List(&Text(Others))), may("entry", &Text(Others)), may("folder", &Text(Others)), must("id", &Text(Others)), must("kind", &Choice), may("placement", &Text(Others)), must("title", &Text(Others))]);
pub static ManifestPanelOverride: Is = Record(&[may("description", &Text(Others)), must("pane", &Text(Others)), must("panel", &Text(Others)), must("title", &Text(Others))]);
pub static ManifestTheme: Is = Record(&[must("file", &Text(Others)), must("id", &Text(Others)), must("title", &Text(Others))]);
pub static MatchedNews: Is = Record(&[must("lines", &List(&Text(Others))), may("more", &Number), must("task", &TaskRow)]);
pub static MemoryExportReply: Is = Record(&[must("files", &Number)]);
pub static MemoryHit: Is = Record(&[must("date", &Moment), may("failed_calls", &Number), may("harness", &Ident("")), must("kind", &Choice), may("locked", &Truth), must("open", &Ident("")), may("owner", &NoteOwner), may("owner_name", &Text(Others)), may("pinned", &Truth), may("project", &Ident("project")), must("snippet", &Text(Others)), must("title", &Text(Others)), may("turns", &Number)]);
pub static MemoryOpenReply: Is = Record(&[may("after", &Text(Deckhand)), must("date", &Moment), may("note", &NoteRow), must("text", &Text(Others)), must("title", &Text(Others)), may("turns", &List(&TurnRow)), must("what", &Ident(""))]);
pub static MemorySearchReply: Is = Record(&[may("after", &Text(Deckhand)), must("hits", &List(&MemoryHit)), may("indexed", &Number), may("nowhere", &List(&Text(Others))), may("so_far", &Text(Deckhand))]);
pub static ModelSum: Is = Record(&[must("tokens", &Number), must("usd", &Number)]);
pub static ModelUsage: Is = Record(&[must("model", &Text(Others)), must("month", &ModelSum), must("today", &ModelSum), must("week", &ModelSum)]);
pub static NapReply: Is = Record(&[may("nap", &NapTask)]);
pub static NapTask: Is = Record(&[must("block", &Text(Others)), must("halves", &List(&TimelineLine))]);
pub static NativeRow: Is = Record(&[may("account", &Text(Others)), may("also", &List(&Ident(""))), must("can_archive", &Truth), may("can_remove", &Truth), may("description", &Text(Others)), may("files", &List(&Text(Others))), may("format", &Text(Others)), must("harness", &Ident("")), must("in_deckhand", &Truth), may("is_link", &Truth), must("kind", &Choice), may("links", &List(&Text(Others))), must("name", &Text(Others)), may("on", &Truth), may("path", &Text(Others)), may("project", &Ident("project")), may("shadows", &Truth), may("tokens", &Number), may("transport", &Text(Others)), may("under_link", &Truth)]);
pub static NeedingYouReply: Is = Record(&[may("session", &Ident("session")), may("tab", &Ident("tab"))]);
pub static NeedsUser: Is = Record(&[must("ask", &Ident("ask")), may("waits_for", &Choice)]);
pub static News: Is = Record(&[must("at", &Moment), must("news", &NewsItem), may("quiet", &Truth), must("seq", &Number)]);
pub static NewsItem: Is = Kinds("kind", &[("task", &TaskNews), ("matched", &MatchedNews), ("agent", &AgentNews), ("reply", &ReplyNews), ("mail", &MailNews), ("answer", &AnswerNews), ("action_item", &ItemNews), ("time", &TimeNews), ("stalled", &StalledNews), ("watch", &WatchNews), ("left_out", &LeftOutNews)]);
pub static NoAnswer: Is = Record(&[]);
pub static NoPlanLimits: Is = Record(&[must("paid_by", &Choice)]);
pub static NotStarted: Is = Record(&[]);
pub static NoteOwner: Is = Kinds("kind", &[("everyone", &Record(&[])), ("project", &Record(&[must("project", &Ident("project"))])), ("folder", &Record(&[must("folder", &Text(Others))])), ("unknown", &Record(&[]))]);
pub static NoteReply: Is = Record(&[may("change", &Ident("change")), must("note", &Ident("")), must("owner", &NoteOwner)]);
pub static NoteRow: Is = Record(&[must("author", &Caller), may("chats", &List(&Ident("conversation"))), must("date", &Moment), may("error", &Text(Others)), must("locked", &Truth), must("note", &Ident("")), must("owner", &NoteOwner), may("owner_name", &Text(Others)), must("pinned", &Truth), must("text", &Text(Others))]);
pub static NothingMore: Is = Record(&[]);
pub static NoticeListReply: Is = Record(&[may("after", &Ident("notice")), must("notices", &List(&NoticeRow)), must("unread", &Number)]);
pub static NoticeRow: Is = Record(&[must("at", &Moment), may("by", &Caller), may("conversation", &Ident("conversation")), may("ended", &Choice), may("harness", &Ident("")), may("job", &Ident("")), must("kind", &Choice), must("notice", &Ident("notice")), may("plugin", &Ident("")), may("project", &Ident("project")), must("read", &Truth), may("service", &Ident("")), may("session", &Ident("session")), may("summary", &Text(Others)), may("tab", &Ident("tab")), must("title", &Text(Others))]);
pub static OpenedByRun: Is = Record(&[may("conversation", &Ident("conversation")), may("folder", &Text(Others)), may("project", &Ident("project")), may("session", &Ident("session"))]);
pub static OpenedReply: Is = Record(&[may("tab", &Ident("tab"))]);
pub static OrAll3: Is = Record(&[may("folders", &List(&Text(Others))), may("harnesses", &List(&Ident(""))), may("models", &List(&Text(Others))), may("projects", &List(&Ident("project"))), may("all", &Truth)]);
pub static OrAll4: Is = Record(&[may("tools", &List(&Text(Others))), may("all", &Truth)]);
pub static OrAll5: Is = Record(&[may("harnesses", &List(&Ident(""))), may("all", &Truth)]);
pub static OrAll6: Is = Record(&[may("folders", &List(&Text(Others))), may("projects", &List(&Ident("project"))), may("all", &Truth)]);
pub static OrNew: Is = Choice;
pub static Outcome: Is = Kinds("result", &[("done", &Succeeded), ("failed", &Failed), ("stopped", &Stopped), ("lost", &Lost)]);
pub static PageAfter: Is = Record(&[may("clipboard_changed", &Truth), may("dialog", &Text(Others)), may("download", &Ident("download")), may("hit", &PageHit), must("loading", &Truth), must("navigated", &Truth), may("popup", &Ident("tab")), must("url", &Text(Others))]);
pub static PageAsks: Is = Kinds("asks", &[("dialog", &Record(&[must("ask", &Ident("ask")), must("kind", &Choice), must("message", &Text(Others)), must("origin", &Text(Others))])), ("permission", &Record(&[must("ask", &Ident("ask")), must("origin", &Text(Others)), must("what", &List(&Text(Others)))])), ("upload", &Record(&[must("ask", &Ident("ask")), must("by", &Text(Others)), must("files", &List(&Text(Others))), must("origin", &Text(Others))]))]);
pub static PageFind: Is = Record(&[must("active", &Number), must("matches", &Number), must("text", &Text(Others))]);
pub static PageHit: Is = Record(&[must("name", &Text(Others)), may("reference", &Text(Others)), must("role", &Text(Others)), must("tag", &Text(Others))]);
pub static PageLogReply: Is = Record(&[may("after", &Number), must("entries", &List(&PageLogRow)), must("next", &Number), must("recording", &PageRecording)]);
pub static PageLogRow: Is = Record(&[must("level", &Choice), must("seq", &Number), may("source", &Text(Others)), must("text", &Text(Others))]);
pub static PageNetworkReply: Is = Record(&[may("after", &Number), must("entries", &List(&PageRequestRow)), must("next", &Number), must("recording", &PageRecording)]);
pub static PageRecording: Is = Record(&[must("began_now", &Truth), must("on", &Truth), must("seconds", &Number)]);
pub static PageRequestRow: Is = Record(&[must("done", &Truth), may("failed", &Text(Others)), must("kind", &Text(Others)), must("method", &Text(Others)), may("mime", &Text(Others)), must("seq", &Number), may("status", &Number), must("url", &Text(Others))]);
pub static PaneLayout: Is = Record(&[must("focused", &Ident("pane")), must("nodes", &List(&PaneNode)), may("zoomed", &Ident("pane"))]);
pub static PaneLeaf: Is = Record(&[may("active", &Ident("tab")), must("pane", &Ident("pane")), must("tabs", &List(&Ident("tab"))), may("within", &Ident("split"))]);
pub static PaneNode: Is = Kinds("kind", &[("pane", &PaneLeaf), ("split", &PaneSplitNode)]);
pub static PaneReply: Is = Record(&[must("pane", &Ident("pane")), may("tab", &Ident("tab"))]);
pub static PaneSplitNode: Is = Record(&[must("per_mille", &Number), must("side_by_side", &Truth), must("split", &Ident("split")), may("within", &Ident("split"))]);
pub static PanelActionReply: Is = Record(&[may("tab", &Ident("tab"))]);
pub static PanelChip: Is = Record(&[must("label", &Text(Others)), may("tone", &Choice)]);
pub static PanelDetails: Is = Record(&[may("context_used", &Number), may("context_window", &Number), may("exit", &Exit), may("folder", &Text(Others)), may("output", &Text(Others)), may("skills", &List(&Text(Others))), may("task", &Text(Others)), may("thinking", &Text(Others)), may("tokens_cached", &Number), may("tokens_in", &Number), may("tokens_out", &Number), may("worktree", &Text(Others))]);
pub static PanelRow: Is = Record(&[may("actions", &List(&PanelRowAction)), may("badge", &Text(Others)), may("chips", &List(&PanelChip)), may("collapsed", &Truth), may("copy", &Text(Others)), may("cost", &Text(Others)), may("details", &PanelDetails), may("ended", &Moment), may("group", &Text(Others)), may("heading", &Truth), must("id", &Text(Others)), may("indent", &Number), may("opens", &Truth), may("progress", &Number), may("progress_tone", &Choice), may("started", &Moment), may("subtitle", &Text(Others)), must("text", &Text(Others)), may("title", &Text(Others)), may("tone", &Choice)]);
pub static PanelRowAction: Is = Record(&[may("asks_first", &Truth), must("id", &Text(Others)), must("label", &Text(Others)), may("prompt", &Text(Others)), may("tone", &Choice)]);
pub static Parked: Is = Record(&[may("until", &Moment), must("why", &Quota)]);
pub static PathProblem: Is = Record(&[must("path", &Text(Others)), must("why", &Text(Others))]);
pub static PathReply: Is = Record(&[must("path", &Text(Others))]);
pub static Place: Is = Record(&[may("default", &Truth), may("project", &Ident("project"))]);
pub static Placement: Is = Either(&[&Choice, &Record(&[must("sandbox", &Ident("sandbox"))])]);
pub static PluginAdds: Is = Record(&[must("actions", &List(&ManifestAction)), must("events", &List(&ManifestEvent)), may("layouts", &List(&ManifestLayout)), must("link_handlers", &List(&ManifestLinkHandler)), may("panel_overrides", &List(&ManifestPanelOverride)), must("panes", &List(&ManifestPane)), must("services", &List(&ServiceSpec)), may("themes", &List(&ManifestTheme))]);
pub static PluginDisableReply: Is = Record(&[must("warnings", &List(&Text(Others)))]);
pub static PluginListReply: Is = Record(&[must("enabled", &Truth), must("paused", &Truth), must("plugins", &List(&PluginRow))]);
pub static PluginOpenReply: Is = Record(&[may("note", &Text(Others)), must("opened", &Choice), may("tab", &Ident("tab"))]);
pub static PluginPromise: Is = Record(&[may("before", &Number), must("claim", &Text(Others)), must("metric", &Text(Others)), may("now", &Number)]);
pub static PluginPromptAnswer: Is = Record(&[must("accepted", &Truth), may("value", &Text(Others))]);
pub static PluginReply: Is = Record(&[may("current", &Ident("")), may("grant", &Ident("grant")), may("group", &Ident("change")), must("package", &Ident("")), must("plugin", &Ident("")), must("state", &Choice), may("why", &Text(Others))]);
pub static PluginRevertReply: Is = Record(&[must("package", &Ident("")), must("plugin", &Ident("")), must("state", &Choice), must("went_back", &Truth)]);
pub static PluginRow: Is = Record(&[may("actions", &List(&ManifestAction)), may("adds", &PluginAdds), may("approved", &Ident("")), may("archived", &Truth), may("asks_for", &List(&Choice)), may("by_agent", &Truth), may("can_revert", &Truth), must("capabilities", &List(&Choice)), may("description", &Text(Others)), must("errors", &Number), may("generation", &Number), may("icon", &Text(Others)), may("last_error", &Text(Others)), must("name", &Text(Others)), may("open", &Text(Others)), must("package", &Ident("")), must("plugin", &Ident("")), may("promise", &PluginPromise), must("state", &Choice), may("used", &PluginUse), must("version", &Text(Others)), may("would_add", &PluginAdds)]);
pub static PluginUse: Is = Record(&[must("errors", &Number), must("first", &Moment), may("last", &Moment), must("ms", &Number), must("runs", &Number)]);
pub static Point: Is = Record(&[must("x", &Number), must("y", &Number)]);
pub static PointerReply: Is = Record(&[must("at", &Point), must("page", &PageAfter)]);
pub static PolicyChange: Is = Kinds("kind", &[("preset", &Record(&[must("preset", &Choice), may("role", &Choice)])), ("capability", &Record(&[must("capability", &Choice), must("decision", &Choice), must("role", &Choice)])), ("act", &Record(&[must("act", &Choice), must("decision", &Choice), must("role", &Choice)])), ("control", &Record(&[must("control", &Choice), must("role", &Choice)])), ("reach", &Record(&[must("reach", &Choice), must("role", &Choice)])), ("script", &Record(&[must("act", &Choice), must("decision", &Choice)])), ("follow", &Record(&[]))]);
pub static PopupReply: Is = Record(&[may("tab", &Ident("tab"))]);
pub static PresentDetail: Is = Record(&[must("text", &Text(Others))]);
pub static PressReply: Is = Record(&[must("page", &PageAfter), must("pressed", &Number)]);
pub static ProfileFields: Is = Record(&[may("background", &Truth), may("description", &Text(Others)), may("fallback_models", &List(&Text(Others))), may("harnesses", &OrAll5), may("may_start_agents", &Truth), may("mcp_servers", &List(&Text(Others))), may("mode", &Text(Others)), may("model", &Text(Others)), may("other_provider", &Truth), may("projects", &OrAll6), may("skills", &List(&Ident(""))), may("thinking", &Text(Others)), may("timeout_ms", &Number), may("tools", &OrAll4), may("without_tools", &List(&Text(Others)))]);
pub static ProfileReply: Is = Record(&[may("change", &Ident("change")), may("hash", &Ident("")), must("path", &Text(Others)), must("role", &Text(Others))]);
pub static ProfileRow: Is = Record(&[may("archived", &Moment), must("builtin", &Truth), must("customized", &Truth), may("default_text", &Text(Others)), must("fields", &ProfileFields), may("hash", &Ident("")), may("path", &Text(Others)), must("problems", &List(&Text(Others))), must("read_only", &Truth), must("role", &Text(Others)), must("scope", &ProfileScope), may("shadowed_by", &List(&Shadow)), may("text", &Text(Others)), may("title", &Text(Others)), must("tokens", &Number)]);
pub static ProfileScope: Is = Kinds("kind", &[("everywhere", &Record(&[])), ("project", &Record(&[must("project", &Ident("project"))]))]);
pub static ProfileTemplate: Is = Record(&[must("fields", &ProfileFields), must("template", &Text(Others)), must("title", &Text(Others))]);
pub static ProjectReply: Is = Record(&[must("project", &Ident("project"))]);
pub static ProjectRow: Is = Record(&[may("branch", &Text(Others)), may("created", &Moment), may("dock", &Ident("dock")), may("elsewhere", &List(&Ident("project"))), must("folder", &Text(Others)), may("group", &Text(Others)), must("hidden", &Truth), may("launch_revision", &Text(Others)), may("linked", &List(&Ident("project"))), must("mark", &Choice), must("missing", &Truth), must("name", &Text(Others)), may("parent", &Ident("project")), may("pinned", &Number), must("project", &Ident("project")), must("repository", &Truth), must("temporary", &Truth), must("unseen", &Truth), may("used", &Moment)]);
pub static PromptReply: Is = Record(&[may("change", &Ident("change")), must("path", &Text(Others)), may("proposal", &Ident("proposal"))]);
pub static ProposalReply: Is = Record(&[may("change", &Ident("change")), must("proposal", &Ident("proposal")), may("rejection", &Ident("rejection")), may("warning", &Text(Others))]);
pub static ProposalRow: Is = Record(&[may("agent", &Ident("agent")), must("at", &Moment), may("command", &OrNew), may("conflict", &Text(Others)), may("conversation", &Ident("conversation")), must("kind", &Text(Others)), may("locked", &Truth), may("plugin", &Ident("")), may("preview", &Text(Others)), must("proposal", &Ident("proposal")), may("room", &Text(Others)), must("scope", &OrAll3), may("sessions", &Number), may("similar_to", &Ident("proposal")), must("summary", &Text(Others)), may("target", &Text(Others)), may("why", &Text(Others))]);
pub static ProposalsReply: Is = Record(&[must("proposals", &List(&ProposalRow))]);
pub static Quota: Is = Record(&[may("account", &Text(Others)), must("harness", &Ident(""))]);
pub static QuotaDetail: Is = Record(&[may("account", &Text(Others)), must("harness", &Ident("")), may("resets_at", &Moment)]);
pub static RecipeReply: Is = Record(&[must("recipe", &Ident("recipe"))]);
pub static RecipeRow: Is = Record(&[may("description", &Text(Others)), must("name", &Text(Others)), must("recipe", &Ident("recipe")), must("resources", &List(&DockResource)), may("tools", &List(&ToolChoice))]);
pub static Rect: Is = Record(&[must("h", &Number), must("w", &Number), must("x", &Number), must("y", &Number)]);
pub static Refusal: Is = Record(&[must("code", &Choice), may("detail", &Detail), may("lift", &Lift), must("message", &Text(Others))]);
pub static RefusedRequest: Is = Record(&[must("command", &OrNew), must("refusal", &Refusal)]);
pub static RejectedReply: Is = Record(&[must("rejected", &List(&RejectedRow))]);
pub static RejectedRow: Is = Record(&[must("at", &Moment), may("reason", &Text(Others)), must("rejection", &Ident("rejection")), must("summary", &Text(Others)), must("target", &Text(Others))]);
pub static ReplyNews: Is = Record(&[must("from", &Ident("agent")), must("mail", &Ident("mail")), may("text", &Text(Others)), may("without", &Choice)]);
pub static ReportReply: Is = Record(&[may("context", &Text(Others)), may("news", &List(&News)), may("status_line", &Text(Others)), may("tasks", &List(&TaskNamed)), may("title", &Text(Others))]);
pub static RequestOutcomeReply: Is = Kinds("state", &[("running", &NoAnswer), ("done", &AnsweredRequest), ("refused", &RefusedRequest), ("not_run", &NoAnswer), ("unknown", &NoAnswer)]);
pub static RoomDetail: Is = Record(&[must("limit", &Number), must("used", &Number), must("would_be", &Number)]);
pub static RunRow: Is = Record(&[may("agent", &Ident("agent")), may("blocked", &List(&BlockedAction)), may("cost_usd", &Number), may("ended", &Moment), may("exit", &Exit), may("handled", &Truth), may("handoff", &List(&HandedOff)), may("headline", &Text(Others)), may("needs_you", &List(&Text(Others))), may("opened", &List(&OpenedByRun)), must("read", &Truth), must("run", &Ident("run")), may("scheduled", &Moment), must("started", &Moment), must("status", &Choice), may("steps", &List(&RunStep)), may("tokens", &Number), may("turns", &Number)]);
pub static RunStep: Is = Record(&[must("kind", &Choice), must("name", &Text(Others)), must("seconds", &Number), may("status", &Choice)]);
pub static SaidRow: Is = Record(&[must("speaker", &Choice), must("text", &Text(Others)), must("turn", &Number)]);
pub static ScreenshotReply: Is = Record(&[must("bytes", &Number), must("height", &Number), must("on_screen", &Truth), must("path", &Text(Others)), must("rect", &Rect), must("scale", &Number), must("width", &Number)]);
pub static ScrollReply: Is = Record(&[must("moved", &Truth), must("page", &PageAfter), must("scrolled_to", &ScrolledTo)]);
pub static ScrolledTo: Is = Record(&[must("x", &Number), must("y", &Number)]);
pub static SelectReply: Is = Record(&[must("chosen", &Text(Others)), must("page", &PageAfter)]);
pub static Sender: Is = Record(&[must("agent", &Ident("agent")), may("conversation", &Ident("conversation")), must("harness", &Ident("")), may("tab", &Ident("tab")), must("title", &Text(Others))]);
pub static ServiceListReply: Is = Record(&[must("services", &List(&ServiceRow)), may("text", &ServiceText)]);
pub static ServiceLogsReply: Is = Record(&[may("after", &StreamPlace), must("bytes", &Number), must("from", &StreamPlace), must("gap", &Truth), must("next", &StreamPlace), may("path", &Text(Others)), must("text", &Text(Others))]);
pub static ServiceReply: Is = Record(&[must("hash", &Ident("")), may("note", &Text(Others)), may("program", &Text(Others)), must("service", &Ident(""))]);
pub static ServiceRow: Is = Record(&[must("changed", &Truth), may("description", &Text(Others)), may("every_interface", &Truth), may("exit", &Exit), must("hash", &Ident("")), must("health", &Choice), may("last_exit", &Outcome), must("name", &Text(Others)), may("note", &Text(Others)), may("open", &Text(Others)), may("pid", &Number), must("placement", &Placement), may("plugin", &Ident("")), may("ports", &List(&Number)), must("restart", &Choice), must("restarts", &Number), must("service", &Ident("")), may("since", &Moment), must("start", &Choice), must("status", &Choice), must("stopped_by_user", &Truth)]);
pub static ServiceSpec: Is = Record(&[may("argv", &List(&Text(Others))), may("cmd", &Text(Others)), may("cwd", &Text(Others)), may("description", &Text(Others)), may("health", &Text(Others)), must("name", &Text(Others)), may("open", &Text(Others)), may("pass_env", &List(&Text(Others))), may("ports", &List(&Number)), may("restart", &Choice), may("start", &Choice)]);
pub static ServiceStateReply: Is = Record(&[must("service", &Ident("")), must("status", &Choice)]);
pub static ServiceText: Is = Record(&[must("approved", &Text(Others)), may("file", &Text(Others)), may("program", &Text(Others))]);
pub static SessionPanes: Is = Record(&[may("files", &PaneLayout), must("main", &PaneLayout)]);
pub static SessionReply: Is = Record(&[must("session", &Ident("session")), may("tab", &Ident("tab"))]);
pub static SessionRow: Is = Record(&[may("active", &Ident("tab")), may("conversation", &Ident("conversation")), must("created", &Moment), may("folder", &Text(Others)), must("hidden", &Truth), may("main", &Ident("tab")), must("mark", &Choice), must("missing", &Truth), may("on_disk", &Truth), may("pinned", &Number), must("placement", &Placement), may("project", &Ident("project")), must("session", &Ident("session")), must("tabs", &List(&Ident("tab"))), must("title", &Text(Others)), must("unseen", &Truth), must("unsent_comments", &Number), may("used", &Moment)]);
pub static SettingRef: Is = Kinds("kind", &[("policy", &Record(&[must("change", &PolicyChange), must("place", &Place)])), ("setting", &Record(&[must("name", &Choice)])), ("switch", &Record(&[must("command", &Choice)]))]);
pub static Shadow: Is = Record(&[may("account", &Text(Others)), must("harness", &Ident("")), may("path", &Text(Others)), must("wins", &Truth)]);
pub static ShellTab: Is = Record(&[may("exit", &Exit), may("folder", &Text(Others)), may("program", &Text(Others)), must("state", &Choice)]);
pub static SkillFiles: Is = Record(&[must("bytes", &Number), must("changed", &Truth), must("count", &Number), may("hash", &Ident("")), must("trusted", &Truth)]);
pub static SkillListReply: Is = Record(&[may("as_of", &Moment), must("native", &List(&NativeRow)), may("problem", &Text(Others)), must("skills", &List(&SkillRow))]);
pub static SkillProblem: Is = Record(&[must("skill", &Ident("")), must("why", &Text(Others))]);
pub static SkillReply: Is = Record(&[may("change", &Ident("change")), may("proposal", &Ident("proposal")), must("skill", &Ident("")), must("status", &Choice), must("version", &Number)]);
pub static SkillRow: Is = Record(&[must("atlas_may_change", &Truth), must("by_agent", &Truth), must("description", &Text(Others)), may("evidence", &Text(Others)), must("files", &SkillFiles), may("for_this_project", &Truth), may("hash", &Ident("")), may("last_used", &Moment), must("locked", &Truth), must("origin", &Choice), may("other_projects", &Number), may("path", &Text(Others)), must("pinned", &Truth), may("scope", &OrAll3), may("shadowed_by", &List(&Shadow)), must("skill", &Ident("")), must("status", &Choice), may("text", &Text(Others)), must("uses", &Number), must("version", &Number)]);
pub static SkillVerifyReply: Is = Record(&[must("checks", &List(&List(&Text(Others)))), must("digest", &Ident("")), may("found", &List(&Text(Others))), may("last", &CheckRun), may("missing", &List(&Text(Others))), must("problems", &List(&Text(Others))), must("state", &Choice)]);
pub static SkillsTrusted: Is = Record(&[must("failed", &List(&SkillProblem)), may("proposal", &Ident("proposal")), must("trusted", &List(&Ident("")))]);
pub static SqlReply: Is = Record(&[must("chats_left_out", &Truth), must("columns", &List(&Text(Others))), must("rows", &List(&List(&Cell))), may("tables", &Names(Others, &List(&Text(Others)))), must("truncated", &Truth)]);
pub static StalledNews: Is = Record(&[must("since", &Moment), must("task", &TaskRow)]);
pub static StateGetReply: Is = Record(&[may("after", &Text(Deckhand)), must("agents", &List(&AgentRow)), must("asks", &List(&AskRow)), must("machines", &List(&MachineRow)), may("panes", &SessionPanes), may("project", &Ident("project")), must("projects", &List(&ProjectRow)), may("session", &Ident("session")), must("sessions", &List(&SessionRow)), may("shortened", &Truth), must("tabs", &List(&TabRow))]);
pub static StatusRule: Is = Record(&[must("means", &Text(Others)), must("pattern", &Text(Others))]);
pub static Stopped: Is = Record(&[may("by", &Caller), may("why", &Text(Others))]);
pub static StoreReply: Is = Record(&[must("values", &Names(Others, &Json(Others)))]);
pub static StreamPlace: Is = Record(&[must("offset", &Number), must("run", &Text(Others))]);
pub static Streamed: Is = Record(&[must("bytes", &Number), must("channel", &Number), must("hash", &Ident(""))]);
pub static Succeeded: Is = Record(&[must("warnings", &List(&Text(Others)))]);
pub static TabReply: Is = Record(&[must("session", &Ident("session")), must("tab", &Ident("tab"))]);
pub static TabReport: Is = Record(&[must("at", &Moment), must("by", &Text(Others)), may("message", &Text(Others)), may("per_cent", &Number), must("state", &Choice), may("waits_for", &Choice)]);
pub static TabRow: Is = Record(&[must("mark", &Choice), may("opened_by", &Ident("agent")), may("opened_by_plugin", &Ident("")), must("pinned", &Truth), must("placement", &Placement), must("preview", &Truth), may("report", &TabReport), must("session", &Ident("session")), must("shows", &TabShows), must("tab", &Ident("tab")), must("title", &Text(Others)), must("unseen", &Truth)]);
pub static TabShows: Is = Kinds("kind", &[("shell", &ShellTab), ("agent", &AgentTab), ("doc", &DocTab), ("changes", &ChangesTab), ("browser", &Record(&[may("agent", &Ident("agent")), may("asks", &PageAsks), may("can_go_back", &Truth), may("can_go_forward", &Truth), may("devtools", &Truth), may("doing", &Text(Others)), may("downloads", &List(&DownloadRow)), may("error", &Text(Others)), may("find", &PageFind), must("loading", &Truth), must("page", &Choice), must("per_cent_zoom", &Number), may("popup", &BlockedPopup), may("popups_blocked", &Number), must("private_page", &Truth), may("recording", &List(&Choice)), may("taken_over", &Truth), must("url", &Text(Others))])), ("app", &AppTab), ("atlas", &AtlasTab)]);
pub static TaskNamed: Is = Record(&[must("name", &Text(Others)), must("task", &Ident("task"))]);
pub static TaskNews: Is = Record(&[must("task", &TaskRow)]);
pub static TaskRow: Is = Record(&[may("agent", &Ident("agent")), may("ended", &Moment), may("exit", &Exit), must("kind", &Choice), may("last_output", &Text(Others)), may("outcome", &Outcome), may("stalled", &Moment), must("started", &Moment), must("task", &Ident("task")), must("title", &Text(Others))]);
pub static TemplateChange: Is = Record(&[must("set", &Choice), must("tool", &Text(Others)), may("why_not", &Text(Others))]);
pub static TemplateLink: Is = Record(&[must("applied", &List(&Text(Others))), must("applied_rev", &Number), must("blocked", &List(&Text(Others))), must("changes", &List(&TemplateChange)), must("overridden", &List(&Text(Others))), may("pinned_rev", &Number), must("place", &TemplatePlace), must("template", &Ident("template"))]);
pub static TemplatePlace: Is = Record(&[may("chats", &Truth), may("project", &Ident("project"))]);
pub static TemplateReply: Is = Record(&[may("change", &Ident("change")), may("links", &List(&TemplateLink)), may("proposal", &Ident("proposal")), must("rev", &Number), must("template", &Ident("template"))]);
pub static TextReply: Is = Record(&[must("text", &Text(Others))]);
pub static TimeNews: Is = Record(&[]);
pub static TimelineLine: Is = Record(&[may("at", &Moment), may("block", &Text(Others)), may("entry", &Text(Others)), must("kind", &Choice), must("text", &Text(Others))]);
pub static TimelineReply: Is = Record(&[must("lines", &List(&TimelineLine)), may("nap", &NapTask), may("older", &List(&Ident("timeline"))), may("owner", &NoteOwner), may("timeline", &Ident("timeline")), may("waiting", &List(&TimelineWaiting))]);
pub static TimelineWaiting: Is = Record(&[must("blocks", &Number), may("nap", &NapTask), may("owner", &NoteOwner), must("timeline", &Ident("timeline"))]);
pub static Todo: Is = Record(&[may("doing", &Text(Others)), must("state", &Choice), must("text", &Text(Others))]);
pub static ToolChoice: Is = Record(&[must("set", &Choice), must("tool", &Text(Others))]);
pub static ToolElsewhere: Is = Record(&[must("on", &Truth), must("place", &ToolPlace), may("reason", &Text(Others)), must("tool", &Text(Others)), must("why", &Choice)]);
pub static ToolPlace: Is = Record(&[may("default", &Truth), may("chats", &Truth), may("project", &Ident("project"))]);
pub static ToolRow: Is = Record(&[must("applies", &Choice), must("everywhere", &Choice), may("harnesses", &List(&Ident(""))), must("here", &Choice), must("kind", &Text(Others)), must("locked", &Truth), must("managed", &Truth), must("name", &Text(Others)), may("next_step", &Text(Deckhand)), must("on", &Truth), may("origin", &Text(Others)), may("owner", &Text(Others)), may("project", &Ident("project")), may("reason", &Text(Others)), must("state", &Choice), may("steps", &List(&ToolStep)), must("tool", &Text(Others)), may("version", &Text(Others)), may("why", &Choice)]);
pub static ToolStep: Is = Record(&[must("outcome", &Text(Others)), must("step", &Text(Others))]);
pub static ToolsReply: Is = Record(&[may("compare", &List(&ToolElsewhere)), must("managed_only", &ManagedOnly), must("tools", &List(&ToolRow)), may("trace", &List(&ToolElsewhere))]);
pub static TrashedFile: Is = Record(&[must("path", &Text(Others)), may("trash", &Ident("trash"))]);
pub static TurnRow: Is = Record(&[must("first_line", &Text(Others)), must("speaker", &Choice), must("turn", &Number)]);
pub static TypeReply: Is = Record(&[must("chars", &Number), must("page", &PageAfter), must("submitted", &Truth)]);
pub static UndoConflict: Is = Record(&[must("before", &Ident("")), must("by_agent", &Ident("")), must("now", &Ident("")), must("target", &Text(Others)), must("why", &Text(Others))]);
pub static UndoReply: Is = Record(&[may("conflict", &UndoConflict), must("skipped", &List(&Text(Others))), may("suspended", &Ident("grant")), must("undone", &List(&Ident("change")))]);
pub static Unknown: Is = Record(&[must("since", &Moment)]);
pub static UploadReply: Is = Record(&[must("files", &List(&Text(Others))), must("page", &PageAfter)]);
pub static UsageLimit: Is = Record(&[may("minutes", &Number), must("name", &Text(Others)), may("percent", &Number), may("resets", &Moment)]);
pub static UsageReply: Is = Record(&[must("items", &List(&UsageRow))]);
pub static UsageRow: Is = Record(&[may("account", &Text(Others)), may("at", &Moment), may("context", &ContextUse), may("credits", &Text(Others)), must("harness", &Ident("")), must("limit_reached", &Truth), may("limits", &List(&UsageLimit)), may("models", &List(&ModelUsage)), may("month", &UsageSum), may("plan", &Text(Others)), may("problem", &Text(Others)), may("provider", &Text(Others)), must("refreshing", &Truth), must("state", &UsageState), may("today", &UsageSum), may("week", &UsageSum)]);
pub static UsageState: Is = Kinds("kind", &[("not_read", &NothingMore), ("read", &NothingMore), ("signed_out", &NothingMore), ("no_limits", &NoPlanLimits)]);
pub static UsageSum: Is = Record(&[must("tokens", &Number), must("turns", &Number), must("usd", &Number)]);
pub static WaitReply: Is = Record(&[may("last", &List(&News)), may("more", &Truth), may("more_running", &Number), must("news", &List(&News)), must("running", &List(&TaskRow)), may("timed_out", &Truth)]);
pub static WaitingOnBackground: Is = Record(&[must("what", &List(&Ident("task")))]);
pub static WatchNews: Is = Record(&[may("happened", &Choice), may("result", &Text(Others)), may("title", &Text(Others)), must("what", &Watched)]);
pub static WatchReply: Is = Record(&[may("already", &List(&Choice)), must("watching", &List(&WatchRow))]);
pub static WatchRow: Is = Record(&[must("on", &List(&Choice)), must("what", &Watched)]);
pub static Watched: Is = Record(&[may("agent", &Ident("agent")), may("tab", &Ident("tab"))]);
pub static WebDevicesReply: Is = Record(&[must("devices", &List(&BrowserRow))]);
pub static WebPairReply: Is = Record(&[must("address", &Text(Others)), must("code", &Secret), must("until", &Moment)]);
pub static Working: Is = Record(&[]);
pub static WorktreeGit: Is = Record(&[must("bare", &Truth), may("branch", &Text(Others)), may("commit", &Text(Others)), must("detached", &Truth), must("forgettable", &Truth), must("locked", &Truth), must("missing", &Truth)]);
pub static WorktreeListReply: Is = Record(&[may("base", &Text(Others)), must("branches", &List(&BranchRow)), may("default_branch", &Text(Others)), must("loading", &Truth), may("problem", &Text(Others)), must("root", &Text(Others)), must("worktrees", &List(&WorktreeRow))]);
pub static WorktreeRow: Is = Record(&[must("can_remove", &Truth), may("git", &WorktreeGit), must("main", &Truth), may("not_removed", &Text(Others)), must("path", &Text(Others)), may("removing", &Choice), may("work", &WorktreeWork)]);
pub static WorktreeWork: Is = Record(&[may("ahead", &Number), may("behind", &Number), must("changed", &Number), must("merged", &Truth), may("upstream", &Text(Others))]);
