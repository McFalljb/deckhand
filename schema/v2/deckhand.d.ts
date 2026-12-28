// Made by deckhand-gen from crates/deckhand-protocol. Don't edit:
// cargo run -p deckhand-protocol --features export --bin deckhand-gen

declare module "deckhand" {
  export type DeckhandState = {
    readonly views: {
      readonly plugins?: Readonly<Partial<Record<PluginId, { readonly data: Readonly<Record<string, StoredValue>> }>>>;
    };
  };
  export const store: import("../../window/defaults/lib/store.js").Store<DeckhandState>;
  export function watch<T>(selector: (state: DeckhandState) => T, equality?: (a: T, b: T) => boolean): { readonly value: T };
  /** One of this plugin's actions, in a click, key or submit handler before the first await. */
  export function action(id: string): Promise<import("../../window/defaults/lib/store.js").Ended<"plugin.action">>;

  /** Protocol view types for reference. A pane gets only its own store, even with `read_state`. */
  export interface PluginViews {
    /** The projects. */
    readonly projects?: { readonly [key in ProjectId]?: ProjectRow };
    /** The open sessions. */
    readonly sessions?: { readonly [key in SessionId]?: SessionRow };
    /** Their tabs. */
    readonly tabs?: { readonly [key in TabId]?: TabRow };
    /** How each session's tabs are laid out. */
    readonly panes?: { readonly [key in SessionId]?: SessionPanes };
    /** Every agent, in a tab or not. */
    readonly agents?: { readonly [key in AgentId]?: AgentRow };
    /** Open documents. Their text comes with `doc.open`. */
    readonly docs?: { readonly [key in DocId]?: DocRow };
    /** What can be started, and with which account and model it would be. */
    readonly start?: StartView;
    /** What needs the user, in the order to look at it. */
    readonly attention?: AttentionView;
    /** The bell. */
    readonly notifications?: NotificationsView;
    /** The machines, the Dry Docks and the folders opened last. */
    readonly workspaces?: WorkspacesView;
    /** The checkout this client looks at: its files, changes and what was searched. */
    readonly file_tree?: FileTreeView;
    /** The jobs. */
    readonly jobs?: JobsView;
    /** The services. */
    readonly services?: { readonly [key in ServiceId]?: ServiceRow };
    /** Atlas, and the changes that agents propose. */
    readonly atlas?: AtlasView;
    /** The harnesses and the tools their agents have. */
    readonly tools?: ToolsView;
    /** What the accounts used, and how much is left. */
    readonly usage?: UsageView;
    /** The settings. */
    readonly settings?: SettingsView;
    /** How Deckhand itself is, and what changed for the harnesses since their agents started. */
    readonly status?: StatusView;
    /** What this client has selected. */
    readonly desk?: DeskView;
    /** How this client's window is arranged. */
    readonly navigation?: NavigationView;
    /** Who this client is to the core. */
    readonly client?: ClientView;
    /** What this client may do now. */
    readonly actions?: ActionsView;
  }

  export type AccountName = string;
  /**
   * `can_remove`: it isn't the one the user's own shell has, which stays. `method`: how it signs in. `models`: how many it offers. `problem`: why it can't be used, like a folder that is gone.
   */
  export type AccountRow = { harness: HarnessId, account: AccountName, is_default: boolean, can_remove: boolean, signed_in?: boolean, method?: Line, models?: number, folder?: OnlyHere<HostPath>, problem?: Line, };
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
   * One question that doesn't wait: a new one, or all of the one that has this name already. The others stay as they
   * are. `item`: the agent's own name for it. `only_options`: as in `ask_user`. `otherwise`: what the agent does until there is an answer. If anything
   * is different from before, an answer that was there doesn't count any more, and the user is asked anew.
   */
  export type ActionItemSet = { item: Line, question: Line, context?: Text, options?: Array<AskOption>, several?: boolean, only_options?: boolean, otherwise?: Text, };
  export type ActionItemState = { "state": "open" } & ItemOpen | { "state": "answered" } & ItemAnswered | { "state": "withdrawn" } & ItemWithdrawn;
  export type ActionsView = { can: Array<(CommandName | (string & {}))>, };
  /**
   * When several fit an agent, the first of `NotStarted`, `Exited`, `Unknown`, `NeedsUser`, `Parked`, `Working`,
   * `WaitingOnBackground`, `Idle` is the one told.
   */
  export type ActivityState = { "state": "not_started" } & NotStarted | { "state": "working" } & Working | { "state": "waiting_on_background" } & WaitingOnBackground | { "state": "needs_user" } & NeedsUser | { "state": "parked" } & Parked | { "state": "idle" } & Idle | { "state": "unknown" } & Unknown | { "state": "exited" } & Exited;
  export type AgentChanged = { agent: AgentId, harness: HarnessId, from: ActivityState, to: ActivityState, tab?: TabId, session?: SessionId, };
  export type AgentId = `agt_${number}` | `agt_${number}@${string}`;
  /**
   * `restart`: only `agent.restart` helps, else `agent.reload` is enough. That is each agent's own: after an update of
   * Deckhand one can read its new part, and another was started with the old one's folder. `runs`: the version of the
   * harness it is.
   */
  export type AgentNeed = { restart: boolean, state: NeedState, offer?: OfferKind, runs?: Line, };
  /**
   * `rev`: goes up with each change of it. `panel.action` says which one the user saw.
   */
  export type AgentPanel = { panel: Line, title: Line, rev: Count, rows: Array<PanelRow>, };
  /**
   * What an agent is here for. Each has a policy of its own.
   */
  export type AgentRole = "atlas" | "tab_agent" | "job";
  /**
   * `run`: which run of this agent, from one on.
   * `stalled`: one that an agent started stands still in its turn, since then.
   */
  export type AgentRow = { agent: AgentId, run: Positive, harness: HarnessId, role: AgentRole, activity: ActivityState, placement: Placement, confinement: Confinement, tab?: TabId, session?: SessionId, conversation?: ConversationId, parent?: AgentId, title?: Line, folder?: HostPath, model?: Line, thinking?: Line, account?: Line, muted?: boolean, context?: ContextUse, tasks?: Array<TaskRow>, last_message?: Line, stalled?: Wall, };
  /**
   * `held_why`: what the texts in `held` wait for, and one that came now would. `held_revision`: of that list, for `agent.held`.
   * `needs`: which of its harness's offers (`HarnessOffer`) are for it, and one without `offer` that waits until it is idle because
   * somebody said so. An `agent` that isn't in `view.agents` yet is starting. `action_items`: those that are open, and the answers
   * that it doesn't have yet.
   */
  export type AgentTab = { agent: AgentId, needs?: Array<AgentNeed>, held?: Array<HeldText>, held_why?: HeldWhy, held_revision?: Count, panels?: Array<AgentPanel>, action_items?: Array<ActionItem>, todos?: Array<Todo>, banner?: Banner, waiting_mail?: Array<MailRow>, };
  export type AgentUpload = { ask: AskId, files: Array<FileArg>, by: Line, origin: Line, };
  export type AnsweredDetail = { mail: MailId, text: Text, };
  /**
   * The `data` of an app's error, as the app wrote it: its own code, a traceback.
   */
  export type AppErrorDetail = { data: Json, };
  export type AppState = "starting" | "running" | "stalled" | "not_responding" | "exited" | "failed_to_start";
  /**
   * `folder`: where it was started, since the window starts it there again.
   */
  export type AppTab = { state: AppState, argv: Array<string>, folder?: FileArg, message?: Line, inspected?: boolean, exit?: Exit, };
  export type Appearance = "system" | "light" | "dark";
  export type Applies = "never" | "live" | "on_reload" | "on_restart" | "next_start";
  export type AskId = `ask_${number}` | `ask_${number}@${string}`;
  export type AskOption = { label: Line, about?: Line, };
  /**
   * Atlas's chat is a tab of its agent.
   */
  export type AtlasPage = "inbox" | "memory" | "log";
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
   * A note whose job no command can name, since it has no id, none that is one, or that of another note. So it doesn't
   * run either, until the note is mended. `name`: that of the job, or of the file. `why`: what is wrong with it.
   */
  export type BrokenNote = { note: FileArg, name: Line, why: Line, };
  export type BrowserRow = { device: DeviceId, name: Line, paired: Wall, seen?: Wall, connected?: boolean, this_one?: boolean, };
  /**
   * The window says it of a page in `tab.report`, and the core everybody else. `doing`: what the agent does there,
   * while it does it. `recording`: which of its logs are kept now.
   */
  export type BrowserTab = { url: string, loading: boolean, page: PageState, private_page: boolean, per_cent_zoom: number, error?: Line, can_go_back?: boolean, can_go_forward?: boolean, downloads?: Array<DownloadRow>, agent?: AgentId, doing?: Line, taken_over?: boolean, asks?: PageAsks, popup?: BlockedPopup, popups_blocked?: number, find?: PageFind, devtools?: boolean, recording?: Array<PageLog>, };
  /**
   * Who asks. There is no "nobody yet" and no default: a link has no caller until its hello was accepted,
   * and until then nothing can be asked.
   */
  export type Caller = { "kind": "user_here", } | { "kind": "user_in_browser", device: DeviceId, } | { "kind": "user_elsewhere", machine: MachineId, } | { "kind": "agent", agent: AgentId, role: AgentRole, } | { "kind": "sandboxed", sandbox: SandboxId, session: SessionId, } | { "kind": "script", } | { "kind": "plugin", plugin: PluginId, } | { "kind": "app", tab: TabId, } | { "kind": "tab_host", tab: TabId, } | { "kind": "core", };
  /**
   * A group of things an agent can be allowed.
   */
  export type Capability = "app_tabs" | "workspace" | "browser" | "agents" | "files" | "git" | "memory" | "library" | "jobs" | "services";
  export type ChangeId = `chg_${number}` | `chg_${number}@${string}`;
  export type ChangeRow = { file: ChangedFile, scope: ChangeScope, staged: Staged, binary: boolean, credential: boolean, added?: Count, removed?: Count, from?: string, };
  export type ChangeScope = "uncommitted" | "committed";
  /**
   * A change goes by its path and what it is: one deleted in the index and there again is two.
   */
  export type ChangedFile = { path: string, state: GitState, };
  /**
   * `count`: how many. `names`: the first of them, as a person writes them: `~/.pi/agent/settings.json`.
   */
  export type ChangedFiles = { count: number, names?: OnlyHere<Array<Line>>, };
  export type ChangesTab = { root: FileArg, };
  /**
   * What a project chose and doesn't have.
   */
  export type ChoiceDetail = { project: ProjectId, harness: HarnessId, account?: Line, };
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
   * `arguments` without texts and secrets, and only for a listener on this machine: nobody else could tell
   * whose ids they are. A private reply isn't in it either.
   */
  export type CommandEvent = { command: (CommandName | (string & {})), by: Caller, ok: boolean, arguments?: Typed, code?: ErrorCode, };
  /**
   * The name of every command.
   */
  export type CommandName = "state.get" | "help" | "project.add" | "project.select" | "project.rename" | "project.forget_missing" | "project.rescan" | "workspace.open" | "workspace.forget" | "folder.set" | "worktree.list" | "worktree.remove" | "worktree.session" | "session.open" | "session.focus" | "session.show_none" | "session.next_needing_you" | "session.close" | "session.hide" | "session.pin" | "session.mark_unread" | "session.mark_all_read" | "conversation.search" | "conversation.info" | "conversation.rename" | "conversation.resume_copy" | "conversation.receive_copy" | "shell.open" | "tab.close" | "tab.focus" | "tab.keep" | "tab.move" | "pane.split" | "pane.close" | "pane.focus" | "pane.resize" | "pane.equalize" | "pane.zoom" | "terminal.copy_selection" | "terminal.open_link" | "terminal.send_text" | "view.focus" | "view.layout" | "view.panel" | "view.panel_collapse" | "view.sidebar" | "view.fold" | "view.expand_row" | "view.sort" | "view.filter" | "view.left_tab" | "view.page_detail" | "view.job_form" | "atlas.show" | "atlas.start" | "atlas.pick_model" | "atlas.set_model" | "atlas.set_name" | "atlas.overview" | "atlas.draft" | "notice.list" | "notice.mark_read" | "notice.clear" | "notice.post" | "confirm.accept" | "confirm.cancel" | "ask.answer" | "request.cancel" | "request.outcome" | "setting.set" | "ui.look.set" | "policy.set" | "standing_approval.add" | "standing_approval.revoke" | "setup.open" | "setup.refresh_shell_env" | "quit" | "token.copy_control" | "update.check" | "update.skip" | "update.later" | "update.download" | "update.install" | "update.set_check" | "holder.replace" | "holder.recover" | "holder.restart" | "usage.refresh" | "usage.set_sources" | "web.set_access" | "web.set_listen" | "web.pair" | "web.devices" | "web.revoke" | "machine.set_enabled" | "machine.set_reachable" | "machine.pair" | "machine.update" | "machine.repair" | "machine.remove" | "machine.rename" | "machine.connect" | "machine.open_page" | "agent.start" | "agent.resume" | "agent.stop" | "agent.interrupt" | "agent.restart" | "agent.reload" | "agent.reload_later" | "agent.dismiss_banner" | "agent.send" | "agent.reply" | "agent.status" | "agent.list" | "agent.watch" | "agent.unwatch" | "agent.inbox" | "agent.mail_approve" | "agent.mail_cancel" | "agent.mail_drop" | "agent.mute" | "agent.held" | "wait" | "ask_user" | "agent.account.add" | "agent.account.remove" | "agent.account.rename" | "agent.account.set_default" | "agent.install" | "agent.configure" | "agent.configure_reset" | "agent.extension" | "agent.capabilities" | "agent.rule.list" | "agent.rule.set" | "agent.rule.approve" | "agent.rule.reject" | "agent.rule.remove" | "agent.report" | "panel.set" | "panel.remove" | "panel.action" | "action_item.set" | "action_item.withdraw" | "action_item.list" | "action_item.answer" | "comment.add" | "comment.edit" | "comment.delete" | "comment.resolve" | "comment.clear" | "comment.send" | "comment.keep" | "comment.list" | "comment.take" | "file.list" | "file.find" | "file.search" | "file.create" | "file.create_folder" | "file.move" | "file.copy" | "file.trash" | "file.restore" | "file.reveal_outside" | "file.copy_path" | "file.open" | "file.show" | "file_tree.expand" | "file_tree.collapse_all" | "file_tree.reveal" | "file_tree.set_root" | "file_tree.filter" | "file_tree.hide_ignored" | "file_tree.page" | "doc.open" | "doc.edit" | "doc.save" | "doc.reload" | "doc.keep" | "doc.compare" | "doc.undo" | "doc.redo" | "doc.close" | "doc.recover" | "doc.image" | "doc.state" | "doc.goto" | "doc.wrap" | "doc.open_markdown" | "doc.view_source" | "doc.scroll" | "doc.follow_link" | "changes.open" | "changes.list" | "changes.select" | "changes.stage" | "changes.unstage" | "changes.discard" | "changes.commit" | "changes.diff_file" | "dock.create" | "dock.list" | "dock.add_resource" | "dock.remove_resource" | "dock.recipe_save" | "dock.recipe_delete" | "browser.open" | "browser.navigate" | "browser.back" | "browser.forward" | "browser.reload" | "browser.stop" | "browser.tabs" | "browser.read" | "browser.screenshot" | "browser.wait" | "browser.console" | "browser.network" | "browser.click" | "browser.hover" | "browser.type" | "browser.press" | "browser.scroll" | "browser.select" | "browser.upload" | "browser.zoom" | "browser.find" | "browser.find_close" | "browser.edit" | "browser.devtools" | "browser.open_outside" | "browser.download" | "browser.answer_dialog" | "browser.answer_permission" | "browser.answer_popup" | "browser.answer_upload" | "browser.stop_agent" | "browser.take_over" | "app.open" | "app.list" | "app.restart" | "app.input" | "app.events" | "app.call" | "app.screenshot" | "app.inspect" | "memory.search" | "memory.open" | "memory.note" | "memory.forget" | "memory.log" | "memory.timeline" | "memory.nap" | "memory.forget_block" | "memory.pin" | "memory.lock" | "memory.move" | "memory.undo" | "memory.sql" | "memory.export" | "memory.rebuild" | "memory.set_enabled" | "memory.set_retention" | "memory.link_projects" | "skill.list" | "skill.write" | "skill.lint" | "skill.graduate" | "skill.scope" | "skill.trust" | "skill.verify" | "skill.remove" | "skill.purge" | "skill.record_use" | "skill.adopt" | "agent.profile.list" | "agent.profile.set" | "agent.profile.create" | "agent.profile.clone" | "agent.profile.remove" | "agent.profile.archive" | "agent.profile.purge" | "agent.profile.adopt" | "library.instructions" | "library.instructions_set" | "library.instructions_adopt" | "library.instruction_plan" | "library.instruction_apply" | "library.tools" | "library.tool_activate" | "library.tool_policy" | "library.prompt_create" | "library.template_save" | "library.template_apply" | "library.template_sync" | "library.template_unlink" | "library.adoptions" | "library.adoption_restore" | "library.adoption_purge" | "ledger.list" | "ledger.check" | "ledger.record" | "ledger.undo" | "proposal.list" | "proposal.approve" | "proposal.dismiss" | "proposal.rejected" | "proposal.restore" | "grant.create" | "grant.list" | "grant.pause" | "grant.resume" | "grant.revoke" | "grant.narrow" | "grant.undo_group" | "job.list" | "job.runs" | "job.report" | "job.follow_up" | "job.run" | "job.stop" | "job.pause" | "job.resume" | "job.save" | "job.create" | "job.mark_read" | "job.set_enabled" | "job.trash" | "job.set_owner" | "job.open" | "job.set_pi_path" | "job.set_limits" | "service.list" | "service.logs" | "service.start" | "service.stop" | "service.restart" | "service.save" | "service.delete" | "plugin.list" | "plugin.check" | "plugin.reload" | "plugin.propose" | "plugin.approve" | "plugin.approve_remote_panel" | "plugin.revoke_remote_panel" | "plugin.disable" | "plugin.revert" | "plugin.open" | "plugin.set_enabled" | "plugin.pause_all" | "plugin.allow_hide_rows" | "plugin.action" | "plugin.register_action" | "plugin.report" | "plugin.prompt" | "plugin.prompt_reply" | "plugin.exec" | "plugin.exec_status" | "plugin.exec_cancel" | "plugin.bar_set" | "plugin.bar_remove" | "plugin.style_set" | "plugin.style_clear" | "plugin.store";
  export type CompareWith = "disk" | "recovery" | "head";
  /**
   * What confines an agent, as its adapter knows from how it was started. Not known counts as
   * `ReadOnly` wherever that matters.
   */
  export type Confinement = "none" | "sandboxed" | "read_only" | "not_known";
  /**
   * `estimated`: Deckhand counted, the harness didn't say.
   */
  export type ContextUse = { used: Count, window: Count, estimated: boolean, at: Wall, };
  /**
   * What an agent may handle. In order: each includes those before it.
   */
  export type Control = "own_work" | "workspace" | "deckhand";
  export type ConversationId = `conv_${string}` | `conv_${string}@${string}`;
  export type Count = number;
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
  export type DialogKind = "alert" | "confirm" | "prompt" | "before_unload";
  /**
   * `note`: why it isn't all of it.
   */
  export type DiffView = { text: string, loading: boolean, note?: Line, };
  export type DiskState = "same" | "changed" | "missing";
  export type DocId = `doc_${number}` | `doc_${number}@${string}`;
  /**
   * `saved`: `command::files::unsaved` says whether it has unsaved text. `recovery`: whether that would survive a crash.
   * `checkout`: where its file is, if not in the project's own.
   */
  export type DocRow = { doc: DocId, path: FileArg, rev: Count, disk: DiskState, line_end: LineEnd, readonly: boolean, tabs: Array<TabId>, recovery: Recovery, saved?: Count, language?: Line, checkout?: FileArg, };
  /**
   * `compared_with`: what a `diff` compares the text with.
   */
  export type DocTab = { view: DocView, path: FileArg, doc?: DocId, compared_with?: CompareWith, };
  export type DocView = "editor" | "page" | "image" | "diff";
  export type DockId = `dock_${string}` | `dock_${string}@${string}`;
  export type DockMethod = "clone" | "worktree" | "copy" | "symlink";
  export type DockResource = { alias: Line, method: DockMethod, source: FileArg, branch?: Line, };
  export type DockRow = { dock: DockId, name: Line, created: Wall, resources: Array<DockedResource>, unfinished?: Line, opened?: Wall, project?: ProjectId, recipe?: RecipeId, folder?: HostPath, };
  /**
   * `live`: an edit in the dock changes the original, and `warning` says so. `at`: only at this machine.
   */
  export type DockedResource = { resource: DockResource, live: boolean, at?: HostPath, warning?: Line, };
  export type DownloadId = `dl_${number}` | `dl_${number}@${string}`;
  /**
   * `path`: where it is saved. The core says it to the user here, and to an agent that may use the tab.
   */
  export type DownloadRow = { download: DownloadId, name: Line, received: Count, done: boolean, path?: HostPath, total?: Count, failed?: Line, asks_first?: boolean, };
  export type EntryKind = "file" | "folder" | "link";
  /**
   * Why something was refused.
   */
  export type ErrorCode = "bad_message" | "unknown_command" | "bad_arguments" | "too_large" | "mixed_machines" | "request_reused" | "hello_first" | "unknown_token" | "not_deckhand" | "client_outdated" | "core_outdated" | "window_too_old" | "not_accepting" | "too_many_links" | "not_found" | "wrong_kind" | "stale" | "already_exists" | "already_done" | "not_now" | "busy" | "queue_full" | "rate_limited" | "not_permitted" | "out_of_reach" | "user_only" | "given_less" | "unattended" | "switched_off" | "declined" | "confirmation_expired" | "no_sandbox" | "timeout" | "cancelled" | "gone" | "already_answered" | "expired" | "no_window" | "browser_not_here" | "machine_offline" | "machine_outdated" | "not_installed" | "signed_out" | "still_running" | "unsupported" | "quota_exhausted" | "cant_narrow" | "missing_tools" | "project_choice_gone" | "choices_unreadable" | "no_result" | "program_failed" | "wait_cycle" | "muted" | "taken_over" | "no_access" | "credentials_file" | "outside_project" | "not_readable" | "not_downloaded" | "slow_place" | "too_many_tabs" | "conflict" | "unsaved_changes" | "unsent_comments" | "disk_full" | "not_in_document" | "not_an_image" | "holds_secret" | "hostile_text" | "forgotten" | "similar_exists" | "no_room" | "locked" | "no_page" | "not_on_page" | "page_error" | "no_frame" | "sensitive_visible" | "not_a_field" | "use_upload" | "covered" | "disabled" | "sensitive_field" | "user_has_control" | "stopped" | "page_changed" | "page_not_allowed" | "app_error" | "app_not_responding" | "interrupted" | "internal" | "unrecognised";
  export type Event = { place: EventPlace, at: Wall, what: Happened, };
  /**
   * Which event of which run of the core. `epoch`: as in every `ViewRev`. `seq` begins at 1 in each run, and goes up
   * by one with every event, those that this client doesn't get included.
   */
  export type EventPlace = { epoch: Serial, seq: Count, };
  export type Everything = { all: Yes, };
  export type ExecId = `exec_${number}` | `exec_${number}@${string}`;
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
  export type Failed = { code: ErrorCode, message?: Line, };
  export type FileArg = string;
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
   * `selected`, `diff`, `search`: not for a plugin. `root` is one of `checkouts`, or a folder in one, which can't be
   * changed for another. A checkout that is missing, bare or a place of secrets isn't there for a browser. `problem`: why
   * git doesn't say what changed, and `loading`: it is being asked. `outline`: of the file in the active tab, if it is one of this machine's.
   */
  export type FileTreeView = { root: FileArg, checkouts: Array<WorktreeRow>, expanded: Array<FileArg>, hide_ignored: boolean, filter: Line, page: number, tree: FileRows, changes: Array<ChangeRow>, loading: boolean, outline: Array<Symbol>, default_branch?: Line, problem?: Line, selected?: SelectedChange, diff?: DiffView, search?: SearchView, };
  /**
   * The folders Deckhand keeps the user's things in. `Atlas`: its instructions.
   */
  export type FolderKind = "main" | "chats" | "jobs" | "memory" | "atlas";
  /**
   * Where Deckhand keeps the user's things, for `folder.set`. `chosen`: by the user. (There is no main one until then.)
   */
  export type FolderRow = { folder: FolderKind, path: FileArg, chosen: boolean, };
  export type GitState = "clean" | "modified" | "added" | "deleted" | "renamed" | "untracked" | "ignored" | "conflicted";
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
  export type Inherited = "inherit" | "on" | "off";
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
   * Only the user and the agent itself are told what the answer is: for everybody else `chosen` is empty, and there is no `text`.
   * `rev`: of the answer, from 1 on for each question. `shortened`: paths in `text` were cut for whoever reads it here, so it is nothing
   * to edit. `held`: the agent is elsewhere in the tree of its conversation, and gets it once it is back where it asked.
   */
  export type ItemAnswered = { chosen: Array<Line>, rev: Count, text?: Text, shortened?: boolean, held?: boolean, };
  export type ItemOpen = Record<symbol, never>;
  export type ItemWithdrawn = Record<symbol, never>;
  export type JobAccess = "read" | "workspace" | "full";
  export type JobEnd = "finished" | "needs_user" | "failed";
  export type JobFinished = { job: JobId, name: Line, run: RunRow, };
  export type JobId = string;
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
  export type JobOwner = { "kind": "project" } & JobOfProject | { "kind": "atlas" } & OwnedByAtlas | { "kind": "chats" } & OwnedByChats | { "kind": "nobody" } & OwnedByNobody;
  /**
   * Without `owner`: neither its note nor its folder says whose it is. `owner_unknown`: its note names a project that
   * isn't listed. `folder`: where it runs, as its note says it.
   * `schedule_words`: `schedule` as one reads it, *Weekdays at 9:00*. `last`: the last run that ended, and `current`: the
   * one that goes on. `recent`: its last runs, a line each. `broken`: what is wrong with its note, though it has an id.
   */
  export type JobRow = { job: JobId, name: Line, schedule: Line, schedule_words: Line, enabled: boolean, paused: boolean, queued: boolean, unread: Count, placement: Placement, owner?: JobOwner, owner_name?: Line, owner_folder?: HostPath, owner_unknown?: boolean, next?: Wall, last?: RunRow, current?: CurrentRun, recent?: Array<Line>, paused_why?: Line, broken?: Line, warnings?: Array<Line>, path?: HostPath, folder?: Line, project?: ProjectId, note?: JobNote, };
  /**
   * 0 switches one off, and what is left out stays as it is. The last three stop a job that went wrong, and can't be
   * switched off.
   */
  export type JobSetLimits = { run_usd?: number, run_seconds?: number, run_turns?: number, day_usd?: number, week_usd?: number, month_usd?: number, at_once?: number, same_call?: number, silent_seconds?: number, failures?: number, };
  export type JobsView = { jobs: Array<JobRow>, broken: Array<BrokenNote>, paused: boolean, unread: Count, limits: JobSetLimits, no_folder?: boolean, limit_reached?: boolean, };
  export type Json = unknown;
  export type LayoutSource = { "kind": "auto" } & AutoLayout | { "kind": "shipped" } & ShippedLook | { "kind": "user" } & UserLook | { "kind": "plugin" } & PluginLook;
  export type LeftTab = "sessions" | "files" | "jobs" | "tools" | "project_settings" | "docks" | "all_jobs" | "inventory" | "plugins" | "services";
  /**
   * How careful Deckhand is. In order: a later one allows more. It holds beside a matrix that was changed
   * by hand, for the rules that no matrix loosens.
   */
  export type Level = "strict" | "balanced" | "free";
  /**
   * What Deckhand can do with a harness's skills, hooks, MCP servers and so on, and when a change counts.
   */
  export type LibrarySupport = { kind: Line, can: Array<Line>, applies: Applies, managed_elsewhere: boolean, note?: Line, };
  /**
   * What it would take to allow what was refused: `setting` and every one in `also`, in this order, since a
   * preset sets the others anew.
   */
  export type Lift = { setting: SettingRef, also: Array<SettingRef>, capability?: Capability, };
  export type Line = string;
  export type LineEnd = "lf" | "crlf";
  export type ListenAt = { "address": SocketAddress } | { "all_interfaces": Yes };
  /**
   * The user reviewed a plugin installed here: it may run here, with these capabilities.
   */
  export type LocalApproved = { plugin: PluginId, package: Sha256, capabilities: Array<PluginCapability>, at: Wall, };
  export type LookChange = { "theme": ThemeSource } | { "layout": LayoutSource } | { "panel": PanelChoice } | { "emergency_reset": Yes };
  export type Lost = Record<symbol, never>;
  export type MachineId = string;
  /**
   * Of another machine's words only what was cleaned. `core`: which run of its core is linked, for `conversation.resume_copy`.
   * `address`: as the user added it, and `said`: what `ssh` said when `problem` came up. Both only at this machine.
   * `can_update`: there is a newer Deckhand for it. `false`: this one didn't install the one there, so its user has to.
   */
  export type MachineRow = { machine: MachineId, name: Line, state: MachineState, os: Line, arch: Line, version?: Line, problem?: Line, said?: Text, address?: Line, doing?: Line, core?: Line, can_update?: boolean, starts_at_login?: boolean, seen?: Wall, };
  export type MachineStart = { machine: MachineId, rows: Array<StartRow>, };
  export type MachineState = "here" | "connecting" | "online" | "stale" | "reconnecting" | "offline" | "needs_login" | "needs_update" | "not_installed" | "refused" | "unsupported" | "updating";
  export type MailId = `mail_${number}` | `mail_${number}@${string}`;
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
   * Agents of each see the chats and notes of the other. One row for the two, in either order.
   */
  export type MemoryLink = { project: ProjectId, other: ProjectId, };
  export type ModelSum = { tokens: Count, usd: number, };
  export type ModelUsage = { model: Line, today: ModelSum, week: ModelSum, month: ModelSum, };
  export type NamedSetting = { name: SettingName, };
  /**
   * `drawer`: Atlas's.
   */
  export type NavigationView = { left_open: boolean, right_open: boolean, left_width: number, right_width: number, drawer_width: number, drawer_pinned: boolean, sidebar: SidebarView, folded: Array<SidebarSection>, sort: { [key in SidebarSection]?: SortBy }, focus?: Line, filter?: SidebarFilter, panels?: Array<Line>, collapsed_panels?: Array<Line>, expanded?: Array<FileArg>, page?: DetailPage, plugin?: PluginId, service?: ServiceId, open?: Array<SessionId>, projects?: Array<ProjectId>, attention?: Array<SessionId>, waiting_filtered?: number, };
  /**
   * How far an agent is with something it needs.
   */
  export type NeedState = "open" | "queued" | "doing" | "by_hand";
  /**
   * `waits_for`: what the user has to do, if it is known.
   */
  export type NeedsUser = { ask: AskId, waits_for?: WaitsFor, };
  export type NoPlanLimits = { paid_by: PaidBy, };
  /**
   * Its tab is there again after a restart, and it starts when it is shown.
   */
  export type NotStarted = Record<symbol, never>;
  export type NothingMore = Record<symbol, never>;
  export type NoticeId = `ntc_${number}` | `ntc_${number}@${string}`;
  export type NoticeKind = "finished" | "waiting" | "error" | "exited" | "job" | "service" | "plugin" | "agent";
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
  /**
   * What is left out stays as it is.
   */
  export type NotificationSettings = { finished?: NotifyBy, waiting?: NotifyBy, errors?: NotifyBy, jobs?: NotifyBy, dock_badge?: boolean, };
  export type NotificationsView = { unread: Count, rows: Array<NoticeRow>, };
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
   * What of a harness changed since its agents started. Each is an offer of its own, and this is its name.
   */
  export type OfferKind = "files" | "version" | "integration" | "extensions" | "tools";
  export type OneSession = { session: SessionId, };
  /**
   * Only for the user at this machine's own window. A browser, another machine, an agent and a plugin are never told it.
   */
  export type OnlyHere<T> = T;
  /**
   * A project or a session that a run opened.
   */
  export type OpenedByRun = { folder?: HostPath, project?: ProjectId, session?: SessionId, conversation?: ConversationId, };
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
  export type OwnedByNobody = Record<symbol, never>;
  /**
   * What a page waits for the user to answer.
   */
  export type PageAsks = { "asks": "dialog" } & PageDialog | { "asks": "permission" } & PagePermission | { "asks": "upload" } & AgentUpload;
  /**
   * `ask`: each question gets one of its own, at random, from the window that has the page. The answer names it, so
   * that it never goes to a question that came after. `origin`: whose page asks.
   */
  export type PageDialog = { ask: AskId, kind: DialogKind, message: Text, origin: Line, };
  export type PageFind = { text: Line, matches: number, active: number, };
  /**
   * What Deckhand keeps of what a page does.
   */
  export type PageLog = "console" | "network";
  export type PagePermission = { ask: AskId, what: Array<Line>, origin: Line, };
  export type PageState = "open" | "opening" | "waiting" | "unloaded" | "closed" | "crashed";
  /**
   * What an account without a plan goes through.
   */
  export type PaidBy = "api_key" | "bedrock" | "vertex" | "foundry" | "gateway" | "other";
  export type PaneId = `pane_${number}` | `pane_${number}@${string}`;
  export type PaneKind = "panel" | "terminal";
  /**
   * A tree as a list, however deep it is: each node names the split it is in, and comes after it. Of the two in
   * a split the first comes first. `check` says whether it is one.
   */
  export type PaneLayout = { nodes: Array<PaneNode>, focused: PaneId, zoomed?: PaneId, };
  export type PaneLeaf = { pane: PaneId, tabs: Array<TabId>, within?: SplitId, active?: TabId, };
  export type PaneNode = { "kind": "pane" } & PaneLeaf | { "kind": "split" } & PaneSplitNode;
  /**
   * `per_mille`: the first one's share.
   */
  export type PaneSplitNode = { split: SplitId, side_by_side: boolean, per_mille: number, within?: SplitId, };
  export type PanelChip = { label: Line, tone?: Tone, };
  export type PanelChoice = { panel: Line, source: PanelSource, };
  /**
   * What a subagent's card shows when it is opened. The folders only at this machine.
   */
  export type PanelDetails = { task?: Text, output?: Text, folder?: HostPath, worktree?: HostPath, exit?: Exit, skills?: Array<Line>, thinking?: Line, tokens_in?: Count, tokens_out?: Count, tokens_cached?: Count, context_used?: Count, context_window?: Count, };
  /**
   * `copy`: what a click copies. `opens`: a click on it is an action, too. `group`: the row it folds away with.
   * `progress`: per cent. From `started` on a clock runs until `ended`.
   */
  export type PanelRow = { id: Line, text: Line, title?: Line, subtitle?: Line, badge?: Line, tone?: Tone, indent?: number, heading?: boolean, collapsed?: boolean, group?: Line, copy?: Line, opens?: boolean, chips?: Array<PanelChip>, actions?: Array<PanelRowAction>, started?: Wall, ended?: Wall, progress?: number, progress_tone?: Tone, cost?: Line, details?: PanelDetails, };
  export type PanelRowAction = { id: Line, label: Line, tone?: Tone, asks_first?: boolean, prompt?: Line, };
  export type PanelSource = { "kind": "shipped" } & ShippedLook | { "kind": "user" } & UserPanel | { "kind": "plugin" } & PluginPanel;
  export type Parked = { why: Quota, until?: Wall, };
  /**
   * Where a choice counts.
   */
  export type Place = { "default": Yes } | { "project": ProjectId };
  /**
   * Where something runs. Always said, never assumed.
   */
  export type Placement = "host" | { "sandbox": SandboxId };
  export type PluginActionEvent = { plugin: PluginId, action: Line, args?: Json, session?: SessionId, project?: ProjectId, };
  /**
   * What of Deckhand's a version adds to, as its manifest has it.
   */
  export type PluginAdds = { actions: Array<ManifestAction>, events: Array<ManifestEvent>, panes: Array<ManifestPane>, link_handlers: Array<ManifestLinkHandler>, services: Array<ServiceSpec>, themes?: Array<ManifestTheme>, layouts?: Array<ManifestLayout>, panel_overrides?: Array<ManifestPanelOverride>, };
  /**
   * `on`: the sessions it is shown in. The same `id` in one session and in all of them is two bars. `action`: the plugin's own
   * that a click runs; the bar of anybody else has none.
   */
  export type PluginBar = { id: Line, text: Line, on: OrAll<OneSession>, tone?: Tone, action?: Line, };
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
  export type PluginExecDone = { plugin: PluginId, status: ExecStatusReply, };
  export type PluginId = string;
  export type PluginLook = { plugin: PluginId, package: Sha256, id: Line, };
  /**
   * `plugin.toml`. A key that isn't here is refused.
   */
  export type PluginManifest = { id: PluginId, version: Line, api: number, name: Line, capabilities: Array<PluginCapability>, description?: Line, icon?: Line, open?: Line, background?: boolean, actions?: Array<ManifestAction>, events?: Array<ManifestEvent>, panes?: Array<ManifestPane>, link_handlers?: Array<ManifestLinkHandler>, services?: Array<ServiceSpec>, themes?: Array<ManifestTheme>, layouts?: Array<ManifestLayout>, panel_overrides?: Array<ManifestPanelOverride>, };
  export type PluginPanel = { plugin: PluginId, package: Sha256, pane: Line, };
  /**
   * What a plugin shows outside its own panel. Deckhand draws it.
   */
  export type PluginShown = { bars: Array<PluginBar>, styles: Array<PluginStyle>, actions: Array<ManifestAction>, };
  export type PluginStyle = { on: StyledRow, color?: Line, icon?: Line, order?: number, hidden?: boolean, };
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
  export type Positive = number;
  /**
   * What is there now, for a caller that saw something older.
   */
  export type PresentDetail = { text: Text, };
  /**
   * What to call what a role has now: `Custom`, once something of it was changed.
   */
  export type Preset = "strict" | "balanced" | "free" | "custom";
  export type ProjectId = `prj_${number}` | `prj_${number}@${string}`;
  /**
   * Where a project chose otherwise: the changes, in order, on top of what holds everywhere.
   */
  export type ProjectPolicy = { project: ProjectId, changes: Array<PolicyChange>, };
  /**
   * `repository`: its folder is one of git's. `group`: the folders between the one it is listed under and its own,
   * with `/`. `pinned`: its place among the pinned ones, from 0. `elsewhere`: projects of the same folder name on machines
   * that are online, for a new session or a copy of a conversation. `launch_revision`: of one on another machine, for
   * `agent.start`: which run of its core and which folder it was shown for.
   */
  export type ProjectRow = { project: ProjectId, name: Line, folder: FileArg, repository: boolean, mark: Mark, unseen: boolean, missing: boolean, temporary: boolean, hidden: boolean, pinned?: number, parent?: ProjectId, group?: Line, branch?: Line, used?: Wall, created?: Wall, dock?: DockId, linked?: Array<ProjectId>, elsewhere?: Array<ProjectId>, launch_revision?: Line, };
  /**
   * Where a project chose otherwise.
   */
  export type ProjectStart = { project: ProjectId, rows: Array<StartRow>, };
  /**
   * `title`: how the prompt begins, at most 64 bytes and without what is secret in it.
   */
  export type PromptSubmitted = { agent: AgentId, harness: HarnessId, tab?: TabId, session?: SessionId, title?: Line, };
  export type ProposalId = `prop_${string}` | `prop_${string}@${string}`;
  /**
   * `target`: what it changes, a file by its name. `command`: what approving it runs, if that is a command.
   */
  export type ProposalRow = { proposal: ProposalId, kind: Line, summary: Line, at: Wall, scope: OrAll<ToolScope>, why?: Line, preview?: Text, target?: Line, command?: (CommandName | (string & {})), sessions?: number, similar_to?: ProposalId, conflict?: Line, room?: Line, locked?: boolean, conversation?: ConversationId, agent?: AgentId, plugin?: PluginId, };
  export type Quota = { harness: HarnessId, account?: Line, };
  export type QuotaDetail = { harness: HarnessId, account?: Line, resets_at?: Wall, };
  /**
   * How far an agent reaches. In order: each includes those before it.
   */
  export type Reach = "own_session" | "same_project" | "linked_projects" | "all_local" | "paired_machines";
  /**
   * `name`: what to call it, since a browser is given no path.
   */
  export type RecentFolder = { folder: FileArg, name: Line, missing: boolean, };
  export type RecipeId = `recipe_${string}` | `recipe_${string}@${string}`;
  export type RecipeRow = { recipe: RecipeId, name: Line, resources: Array<DockResource>, description?: Line, tools?: Array<ToolChoice>, };
  export type Recovery = "kept" | "sensitive" | "too_large" | "read_only" | "no_room";
  /**
   * A refusal: the code, a sentence, and the setting that would lift it. A code that a setting can lift can't be made without
   * naming it, and no other can name one. Only somebody who may not hear more is told such a code by itself (`only_code`).
   * Whoever reads one always gets the code and the sentence: a setting or a detail of a later build is left out. It is never
   * large: a longer sentence or detail is cut (`limits::REFUSAL_BYTES_MAX`), whoever makes it and whoever sent it.
   */
  export type Refusal = { code: ErrorCode, message: string, lift?: Lift, detail?: Detail, };
  /**
   * The user reviewed a plugin of another machine: its panel may be drawn here, for that machine's
   * plugin. Nothing of it runs here, and the same package installed here still needs its own approval.
   */
  export type RemoteUiApproved = { package: Sha256, machine: MachineId, plugin: PluginId, at: Wall, };
  export type Removing = "checking" | "removing";
  /**
   * What a program in a tab says it is at.
   */
  export type ReportedState = "idle" | "working" | "waiting" | "done" | "error";
  export type RestartPolicy = "always" | "on-failure" | "never";
  /**
   * What agents of one role may do. A capability or act that isn't there is denied.
   */
  export type RolePolicy = { control: Control, reach: Reach, capabilities: { [key in Capability]?: Decision }, acts: { [key in Act]?: Decision }, };
  export type RoleSum = { runs: Count, tokens: Count, usd: number, };
  /**
   * Without `role`: the agents that aren't subagents. `average_ms`: how long one run takes, if there was one.
   */
  export type RoleUsage = { today: RoleSum, week: RoleSum, month: RoleSum, role?: Line, average_ms?: Count, };
  /**
   * How much there is, how much this would make it, and how much there may be.
   */
  export type RoomDetail = { used: Count, would_be: Count, limit: Count, };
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
  export type SandboxId = string;
  /**
   * What a script with a control token may do besides the commands for scripts. An act that isn't there is denied.
   */
  export type ScriptPolicy = { acts: { [key in Act]?: Decision }, };
  export type SearchHit = { path: string, line: number, text: string, };
  /**
   * The lines that have this text as it is written. It ends at 200 of them. `more`: at least so many others.
   * `loading`: it goes on, and more can come. `problem`: why there can be some that nobody saw.
   */
  export type SearchView = { text: Text, loading: boolean, hits: Array<SearchHit>, more: Count, problem?: Line, };
  export type SelectedChange = { file: ChangedFile, scope: ChangeScope, staged: boolean, };
  /**
   * Whoever sent a message, as they were then: they can be gone by now, or be somewhere else.
   */
  export type Sender = { agent: AgentId, harness: HarnessId, title: Line, tab?: TabId, conversation?: ConversationId, };
  export type Serial = string;
  export type ServiceChanged = { service: ServiceId, status: ServiceStatus, health: ServiceHealth, restarts: number, last_exit?: Outcome, exit?: Exit, };
  export type ServiceHealth = "none" | "unknown" | "ok" | "failing";
  export type ServiceId = string;
  /**
   * For everybody who sees services, so it doesn't say what one runs, where, and with what of the environment:
   * `ServiceText` does. `changed`: the file isn't what was approved. What runs is what was.
   */
  export type ServiceRow = { service: ServiceId, name: Line, status: ServiceStatus, health: ServiceHealth, restarts: number, stopped_by_user: boolean, changed: boolean, start: StartPolicy, restart: RestartPolicy, hash: Sha256, placement: Placement, description?: Line, ports?: Array<number>, since?: Wall, pid?: number, last_exit?: Outcome, exit?: Exit, note?: Line, open?: Line, plugin?: PluginId, every_interface?: boolean, };
  /**
   * `service.toml`, and a plugin's `[[services]]`. A key that isn't here is refused. `argv`, or `cmd` for the
   * login shell. Left out, `cwd` is the home folder, `restart` is `on-failure` and `start` is
   * `deckhand`. `health` is `tcp:` and one of `ports`. All of it as the file has it: `label` is what is shown of
   * a name or a description.
   */
  export type ServiceSpec = { name: string, argv?: Array<string>, cmd?: string, description?: string, cwd?: string, pass_env?: Array<string>, ports?: Array<number>, open?: string, health?: string, restart?: RestartPolicy, start?: StartPolicy, };
  export type ServiceStatus = "stopped" | "waiting" | "starting" | "running" | "unhealthy" | "stopping" | "backoff" | "away" | "failed" | "waiting_for_review";
  /**
   * `emptied`: its last tab was closed, and it went with that.
   */
  export type SessionClosed = { session: SessionId, by: Caller, emptied: boolean, project?: ProjectId, harness?: HarnessId, conversation?: ConversationId, };
  export type SessionFocused = { session: SessionId, title: Line, };
  export type SessionId = `ses_${number}` | `ses_${number}@${string}`;
  export type SessionOpened = { session: SessionId, project?: ProjectId, harness?: HarnessId, conversation?: ConversationId, };
  /**
   * Where its tabs are. `files`: those that show files and changes have panes of their own, once there are any.
   * The user sees the ones that the session's active tab is in.
   */
  export type SessionPanes = { main: PaneLayout, files?: PaneLayout, };
  /**
   * Without a project: a chat, or a folder that was opened by itself, if there are only files in it. `missing`: its conversation or its folder was there and is gone, so nothing can be
   * opened in it. One whose conversation was never written isn't missing: `on_disk` says whether it was, so that its file
   * can be shown. `pinned`: its place among the pinned ones, from 0, those of `history` counted, too. `main`: the
   * tab that stays first and closes only with the session; there is none where only files are.
   */
  export type SessionRow = { session: SessionId, title: Line, mark: Mark, unseen: boolean, placement: Placement, missing: boolean, hidden: boolean, tabs: Array<TabId>, created: Wall, unsent_comments: number, pinned?: number, project?: ProjectId, main?: TabId, active?: TabId, conversation?: ConversationId, on_disk?: boolean, folder?: FileArg, used?: Wall, };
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
  /**
   * All of them, as they are. One of a later build is left out.
   */
  export type Settings = Array<Setting>;
  /**
   * `setup_done`: the user has seen Setup, so it doesn't open by itself. `choices_problem`: why the projects' choices
   * can't be read. The defaults hold for them then, and `agent.configure_reset` starts over.
   */
  export type SettingsView = { settings: Settings, policy: PolicyView, accounts: Array<AccountRow>, choices: Array<HarnessChoice>, folders: Array<FolderRow>, extensions: Array<ExtensionRow>, usage_sources: Array<UsageSourceRow>, web: WebView, reachable: boolean, machines_on: boolean, memory_on: boolean, memory_days: number, memory_links: Array<MemoryLink>, plugins_on: boolean, plugins_paused: boolean, plugins_hide_rows: boolean, remote_panels: Array<RemoteUiApproved>, setup_done: boolean, ui_look?: OnlyHere<UiLook>, job_pi?: FileArg, choices_problem?: Line, setup?: OnlyHere<SetupSheet>, };
  /**
   * Present while Setup is open. `suggestion` is a possible main folder, not a choice.
   */
  export type SetupSheet = { suggestion?: HostPath, };
  export type Sha256 = string;
  /**
   * What a shell is at. One function in the core decides it.
   */
  export type ShellState = "not_started" | "starting" | "at_prompt" | "running" | "unknown" | "exited";
  export type ShellTab = { state: ShellState, folder?: FileArg, program?: Line, exit?: Exit, };
  export type ShippedLook = Record<symbol, never>;
  export type SidebarFilter = { text: Line, running: boolean, waiting: boolean, pinned: boolean, show_hidden: boolean, };
  export type SidebarSection = "open" | "projects" | "sessions" | "chats" | "this_mac";
  export type SidebarView = "projects" | "attention";
  export type SocketAddress = string;
  export type SortBy = "recent" | "name" | "created" | "attention";
  export type SplitId = `split_${number}` | `split_${number}@${string}`;
  export type Staged = "none" | "partly" | "all";
  /**
   * Tells agents what the user approves, in their own words: "merge and push without asking". It doesn't change
   * their permissions. Every session of the project is told when it starts and after a compaction. It is an
   * instruction to agents and no permission: nothing that decides about a command ever reads it. Without `role` every
   * agent of the project is told.
   */
  export type StandingApproval = { id: Count, project: ProjectId, text: Line, granted_at: Wall, role?: AgentRole, };
  export type StartPolicy = "login" | "deckhand" | "manual";
  /**
   * `needs`: what is missing before it can start. `install`: what `agent.install` would do.
   */
  export type StartRow = { harness: HarnessId, name: Line, state: StartState, account?: AccountName, accounts?: Array<AccountName>, model?: Line, needs?: Line, skips_permissions?: boolean, install?: InstallOffer, };
  export type StartState = "ready" | "looking" | "missing" | "too_old";
  /**
   * `last`: what the user started last, to be offered first.
   */
  export type StartView = { everywhere: Array<StartRow>, projects: Array<ProjectStart>, machines?: Array<MachineStart>, last?: HarnessId, installer?: OnlyHere<Installer>, };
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
  /**
   * A value in a plugin's store: any JSON but `null`, which is how one is taken out.
   */
  export type StoredValue = unknown;
  export type StyledConversation = { conversation: ConversationId, };
  export type StyledFile = { path: string, };
  export type StyledRow = { "kind": "session" } & StyledSession | { "kind": "conversation" } & StyledConversation | { "kind": "file" } & StyledFile;
  export type StyledSession = { session: SessionId, };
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
   * `waits_for`: what the user has to do, if `to` is `waiting` or `question` and it is known.
   */
  export type TabChanged = { tab: TabId, session: SessionId, from: Mark, to: Mark, agent?: AgentId, harness?: HarnessId, waits_for?: WaitsFor, };
  export type TabExited = { tab: TabId, session: SessionId, outcome: Outcome, exit?: Exit, };
  export type TabId = `tab_${number}` | `tab_${number}@${string}`;
  export type TabKind = "agent" | "shell" | "editor" | "diff" | "markdown" | "image" | "browser" | "app" | "changes";
  /**
   * What the program in a tab said of itself, by OSC 7501. It is gone with the program. `waits_for`: if it is `waiting`
   * and said for what.
   */
  export type TabReport = { state: ReportedState, by: Line, at: Wall, waits_for?: WaitsFor, message?: Line, per_cent?: number, };
  /**
   * `pinned`: one of Atlas's own, which can't be closed.
   */
  export type TabRow = { tab: TabId, session: SessionId, title: Line, mark: Mark, unseen: boolean, placement: Placement, preview: boolean, pinned: boolean, shows: TabShows, opened_by?: AgentId, opened_by_plugin?: PluginId, report?: TabReport, };
  /**
   * What is in a tab.
   */
  export type TabShows = { "kind": "shell" } & ShellTab | { "kind": "agent" } & AgentTab | { "kind": "doc" } & DocTab | { "kind": "changes" } & ChangesTab | { "kind": "browser" } & BrowserTab | { "kind": "app" } & AppTab | { "kind": "atlas" } & AtlasTab;
  export type TaskId = `task_${number}` | `task_${number}@${string}`;
  export type TaskKind = "command" | "watch" | "subagent" | "timer" | "detached";
  /**
   * `agent`: the one that this is, if it is one that Deckhand started, and the caller may see it. `stalled`: since then nothing
   * happens in it.
   */
  export type TaskRow = { task: TaskId, kind: TaskKind, title: Line, started: Wall, ended?: Wall, exit?: Exit, outcome?: Outcome, last_output?: Text, agent?: AgentId, stalled?: Wall, };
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
   * `rev` counts up with every edit. `model`: the harness's own without one.
   */
  export type TemplateRow = { template: TemplateId, rev: number, name: Line, harness: HarnessId, choices: Array<ToolChoice>, model?: Line, };
  export type Text = string;
  export type TextSize = "small" | "medium" | "default" | "large";
  export type ThemeSource = { "kind": "shipped" } & ShippedLook | { "kind": "user" } & UserLook | { "kind": "plugin" } & PluginLook;
  export type Tick = Record<symbol, never>;
  /**
   * `doing`: the same as something under way, "Fixing the build".
   */
  export type Todo = { text: Line, state: TodoState, doing?: Line, };
  export type TodoState = "pending" | "working" | "done";
  export type Tone = "neutral" | "accent" | "success" | "warning" | "danger" | "info";
  /**
   * Of a template or a recipe, which says elsewhere what it is used in.
   */
  export type ToolChoice = { tool: Line, set: Inherited, };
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
  /**
   * `tools`, `managed_only`, `instruction_files`: as they are in `place`, that of the session this client looks at, or
   * the default without one. How a tool is in every place, `library.tools` says. `problem`: why the tools can't be read,
   * and `templates_problem` the same of the templates.
   */
  export type ToolsView = { place: ToolPlace, harnesses: Array<HarnessRow>, tools: Array<ToolRow>, managed_only: ManagedOnly, instruction_files: Array<InstructionFile>, templates: Array<TemplateRow>, links: Array<TemplateLink>, problem?: Line, templates_problem?: Line, };
  export type TurnEnd = "finished" | "question" | "failed" | "interrupted";
  /**
   * Without `how` nobody knows how.
   */
  export type TurnFinished = { agent: AgentId, harness: HarnessId, how?: TurnEnd, tab?: TabId, session?: SessionId, message?: Line, };
  export type Typed = unknown;
  export type UiLook = { theme: ThemeSource, layout: LayoutSource, panels: { [key in Line]: PanelSource }, reset_epoch: Count, };
  /**
   * From a local window gesture. The epoch of the displayed look must still be current.
   */
  export type UiLookSet = { reset_epoch: Count, change: LookChange, };
  /**
   * Who reports for it is gone or silent, so nothing is claimed.
   */
  export type Unknown = { since: Wall, };
  export type UpdateState = "up_to_date" | "checking" | "available" | "downloading" | "ready" | "installing" | "failed";
  /**
   * `checks`: Deckhand looks for one by itself. `later`: the user said so, so no bar offers it, and its page still does.
   * `signed`: that release is, else it can't be installed. `problem`: why the last try didn't work, and `cannot`: why
   * this copy can't be replaced at all. `effects`: what the restart stops, once it is ready.
   */
  export type UpdateView = { state: UpdateState, checks: boolean, later: boolean, signed: boolean, version?: Line, notes?: Text, per_cent?: number, problem?: Line, cannot?: Line, effects?: Text, checked?: Wall, };
  /**
   * Without `percent` the harness didn't say how much of it is used. `minutes`: how long it runs, like five hours or a
   * week. Once `resets` has passed and `at` is older, nobody knows any more, and a client says so.
   */
  export type UsageLimit = { name: Line, percent?: number, resets?: Wall, minutes?: number, };
  /**
   * One account. `refreshing`: it is being read now. `limit_reached`: the harness says so, whatever `limits` are.
   * `at`: when it was last read. `problem`: why the last try failed; what was read before is still here.
   * `provider`: which one, for a harness that has several. `credits`: what is left of them, or what was spent
   * besides the plan, in the harness's words.
   */
  export type UsageRow = { harness: HarnessId, state: UsageState, refreshing: boolean, limit_reached: boolean, at?: Wall, account?: AccountName, provider?: Line, plan?: Line, limits?: Array<UsageLimit>, credits?: Line, today?: UsageSum, week?: UsageSum, month?: UsageSum, models?: Array<ModelUsage>, context?: ContextUse, problem?: Line, };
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
  export type UserLook = { name: Line, };
  export type UserPanel = Record<symbol, never>;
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
   * `listen`: what the user chose, if they did, and `address`: where that is. Both only at this machine. `pairing`: until
   * when a code is good. Never the code.
   */
  export type WebView = { on: boolean, listening: boolean, browsers: Array<BrowserRow>, listen?: ListenAt, address?: Line, pairing?: Wall, problem?: Line, };
  export type Working = Record<symbol, never>;
  /**
   * `order`: how the projects are sorted, those of every machine.
   */
  export type WorkspacesView = { here: MachineRow, machines: Array<MachineRow>, order: Array<ProjectId>, recent: Array<RecentFolder>, docks: Array<DockRow>, recipes: Array<RecipeRow>, };
  /**
   * What git has on record of a checkout. `branch`: a detached one has none. `commit`: a bare one has none, nor one in which
   * nothing was committed yet. `forgettable`: git would drop its record.
   */
  export type WorktreeGit = { bare: boolean, detached: boolean, locked: boolean, missing: boolean, forgettable: boolean, branch?: Line, commit?: Line, };
  /**
   * `git` and `work` are left out as long as nobody knows them yet. What is left out in them, there is none of.
   */
  export type WorktreeRow = { path: FileArg, main: boolean, can_remove: boolean, git?: WorktreeGit, work?: WorktreeWork, removing?: Removing, not_removed?: Line, };
  /**
   * What git says of the files and commits in it. `changed`: how many files are changed or new. `ahead` and `behind`: of its
   * upstream, or of the default branch.
   */
  export type WorktreeWork = { changed: Count, merged: boolean, upstream?: Line, ahead?: Count, behind?: Count, };
  /**
   * `true`, for what is said by saying it. There is no `false` of it: that would be to say nothing.
   */
  export type Yes = true;
}
