package core

import "core:time"

// All app state that matters to a user (or a controlling agent) lives in one
// plain struct: no pointers, ids instead of references, so it can be
// serialised and queried as-is (see `state_json`, json_write.odin). Runtime
// resources (PTYs, libghostty-vt terminals, GPU objects) live outside it,
// keyed by tab id.
//
// State only changes inside run_command (commands.odin). Readers may look at
// it anywhere on the main thread.
//
// Model: Project -> Session -> Tabs. An open session has one main tab (the
// first): its pi tab, or for a Claude-only session (agent .Claude,
// claude.odin) its Claude tab and no pi tab; plus any number of other tabs. A tab belongs to exactly one
// session for its whole life: it is created in a named session (a user's
// action in the session on screen, a command or agent in its own), never moves
// to another (no command or drag moves tabs between sessions), and what it
// makes (pending comments, comments.odin) goes to that session's pi.
//
// Ids: projects, open sessions and tabs get a runtime id (u64) that never
// changes or gets reused while the app runs; commands address them by it,
// never by list position. Identity that outlives a run (docs/PERSISTENCE.md):
// a project is its cwd, a session is pi's session id + cwd (+ session dir).

Pi_Tab :: struct {
	readonly: bool, // the removed read-only chats': kept on the grow-only wire (schema/released-v1.json), always false
	// pi's model as its bridge last reported it (pi.status): "provider/id" and the thinking level;
	// "" = not reported (an older bridge, or none connected). Not saved.
	model:    string,
	thinking: string,
}
Shell_Tab :: struct {}
Atlas_View :: enum u8 {
	Inbox,
	Memory,
	Skills_Rules,
	Mods,
	Jobs,
	History_Safety,
	Insights,
}
Atlas_View_Tab :: struct {
	view: Atlas_View,
}
Tab_Kind :: union {
	Pi_Tab,
	Shell_Tab,
	Editor_Tab, // a file (editor_commands.odin); its buffer lives in `editors`
	Changes_Tab, // a checkout's changes (changes.odin); its diff is a read-only editor in `editors`
	Markdown_Tab, // a .md file drawn as a document (markdown_view.odin); its source is a read-only editor in `editors`
	Browser_Tab, // a web page (browser.odin; CEF, docs/BROWSER.md)
	App_Tab, // a program rendering into the tab (app_tab.odin; docs/ENGINE-BRIDGE.md)
	Claude_Tab, // Claude Code in a terminal, with Deckhand's plugin (claude.odin; docs/CLAUDE-TABS.md)
	Atlas_View_Tab, // a pinned Atlas management view (home.odin)
}

Tab_Status :: enum {
	Running,
	Exited,
	Not_Started, // restored from the saved workspace; starts when its session is focused
}

// How a tab's process ended (its waitpid status), once Deckhand reaped it.
// Unknown when it could not be reaped (it kept running after closing its
// terminal, and was hung up on).
Exit_Info :: struct {
	known:  bool,
	code:   int, // exited: its status
	signal: int, // killed by this signal (0 = it exited)
}

// What a pi tab's bridge last reported (pi.status, docs/PROTOCOL.md §4).
// Unknown until the bridge connects; then it drives the close rule.
Agent_State :: enum {
	Unknown,
	Idle,
	Working,
	Error,
}

Tab :: struct {
	id:       u64,
	machine:  u64, // another machine's (machine_mirror.odin: its number; 0 = this Mac's)
	kind:     Tab_Kind,
	title:    string,
	status:   Tab_Status,
	pinned:   bool, // leading pinned tabs stay at the front of s.tabs, in order, and cannot be closed
	exit:     Exit_Info, // status Exited: how its process ended (dead_tab.odin)
	cwd:      string, // shell tabs: where the shell starts ("" = the session's cwd)
	// pi tabs only, from the bridge
	agent:    Agent_State,
	waiting:  bool, // a pi dialog is open (question tool, permission): prompts are refused
	question: bool, // pi's last answer ended with a question (shown; does not block prompts)
	blockers:     [dynamic]string,
	panels:       [dynamic]Panel, // published by the bridge (panel.set), in arrival order
	action_items: [dynamic]Action_Item, // published by the bridge (action_items.set), open & answered_pending
	reload:   Tab_Reload, // pi tabs: hot reload's bookkeeping (reload.odin)
	bridge_at: time.Time, // pi tabs: when the bridge last reported (the status tooltip)
	nudge_notice: string, // transient runtime policy nudge notice (cleared on next prompt or tab close; not saved)
	// any terminal tab: what its program reports over OSC 7501 (agent_status.odin)
	prog:     Prog_Summary,
	unseen:   bool, // its agent finished while the user was not looking, or "Mark as unread"; not saved
	// when its status mark last changed (status_since_sweep; another machine's: mirror_merge), and
	// what it was then (status_key): the rows' "4m". {} = not known (restored); not saved
	status_since: time.Time,
	status_key:   u16,
	pane:     u64, // the pane of its session it sits in (panes.odin); not saved
	held:     u32, // restored with a session holder terminal id (workspace.json "held"): adopted at launch, then 0
	// its process still runs in a session holder this run could not attach to (it answered but
	// gave no WELCOME): never started here (that would be a second pi or Claude on one session),
	// saved as "held" again so the launch that reaches the holder adopts it (holder_adopt_all)
	held_away: u32,
	// what the window shows of its terminal, from the core's (tab_term_facts_tick; not saved): the
	// core has one (the window streams a copy), and it printed in the last TAB_OUTPUT_RECENT
	has_term:      bool,
	output_recent: bool,
	// what only the core's runtime knows of it, for a window in another process (tab_live_tick;
	// not saved; zero in process, where the window's core reads its runtime itself)
	live:          Tab_Live,
}

// A tab's runtime facts as the core sees them (deckhand-core serve, §10.3 M4-C): the helpers the
// window calls read these in a replica process (replica_process) instead of the core's runtime,
// which that process does not have. Set by the core's tick, changed only when one flips.
Tab_Live :: struct {
	away:         u32, // tab_held_away: its process runs in a session holder this core is not attached to
	dead:         bool, // tab_is_dead: Restart is offered
	restart_wait: bool, // restart_waiting: a restart waits for the old process
	held:         bool, // its process runs in the session holder (a quit keeps it: quit_would_stop)
	// its terminal as get_state shows it (json_write.odin): the holder's terminal id and pid,
	// adopted inexactly, the holder lost, an upgrade's keeper serving it
	held_term:    u32,
	pid:          i32,
	inexact:      bool,
	holder_lost:  bool,
	holder_degraded: bool,
	claude_wait:  Claude_Wait, // a Claude tab: why a message can't go in now (claude_ready)
	claude_typed: bool, // claude_typed: the user typed in its prompt since the last message
	claude_quiet: bool, // claude_hooks_silent, and its banner not dismissed (claude_status_message)
	codex_signed_out: bool, // codex_signed_out_due: a Codex tab behind its login screen
	claude_restart: Reload_Class, // claude_restart_class
	claude_status:  string, // claude_status_message: the bar over it (heap)
	claude_background: int, // claude_background_running
	app_connected:  bool, // an app tab: its program's connection is open (socket_app_connected)
	changes_busy:   string, // a Changes tab: the action running ("Staging…"; Changes_View.busy; heap)
	changes_notice: string, // and the last one's outcome (Changes_View.notice; heap)
	changes_notice_err: bool,
}

// This process is a window whose core is another process (main.odin, a separate core): `state`
// is the replica the core streams, and the few helpers that read the core's runtime (its
// terminals, Claude's per-tab state, the holder) read each tab's Tab_Live instead.
replica_process: bool

// A panel's content from a pi tab's bridge (docs/PROTOCOL.md §5): rows only,
// no layout. Deckhand picks fonts and colours from the tone.
Panel_Tone :: enum {
	Normal,
	Accent,
	Muted,
	Dim,
	Warning,
	Success,
	Error,
}
Panel_Chip :: struct {
	label: string,
	tone:  Panel_Tone,
}
Panel_Row_Action :: struct {
	id:      string,
	label:   string,
	tone:    Panel_Tone,
	confirm: bool,
	prompt:  string, // optional inline prompt placeholder (non-empty: prompt user before sending panel.action with text)
}
Panel_Row :: struct {
	text:          string,
	tone:          Panel_Tone,
	head:          bool, // a section title
	id:            string,
	copy_id:       string, // optional id for "Copy id" (falls back to id when empty)
	title:         string, // optional card header (falls back to text when empty)
	subtitle:      string,
	badge:         string,
	chips:         []Panel_Chip,
	started_ms:    i64,
	ended_ms:      i64,
	clickable:     bool,
	actions:       []Panel_Row_Action,
	progress:      f32, // 0..1 optional context occupancy fill ratio (0 = hidden)
	progress_tone: Panel_Tone, // color tone for the context progress bar
	cost_text:     string, // optional formatted USD cost, e.g. "$0.14"
	indent:        int, // optional nesting level 0..2 for visual parent -> child hierarchy
	collapsed:     bool, // optional collapsed state for grouped workflow/multi-step headers
	group_id:      string, // optional group id for collapsible tree grouping
	worktree_cwd:  string, // optional worktree directory for one-click "Open Changes / Diff"
}
Panel :: struct {
	id:    string, // "subagents", "shells", "todos", ...
	title: string,
	rows:  [dynamic]Panel_Row,
}

// Bounds per pi tab: a bridge cannot grow State without limit.
PANELS_MAX :: 16 // panels per tab
// Rows kept per tab across all its panels; a panel's rows past it become one
// "+N more" row. Keeps the worst case (16 full panels) inside the text
// layer's run cache, so a pulsing dot does not reshape every row each frame.
PANEL_ROWS_MAX :: 200
PANEL_TEXT_MAX :: 160 // bytes per row text (cut at a character boundary); rows show ~40 characters
PANEL_ID_MAX :: 64
PANEL_TITLE_MAX :: 128
PANEL_ROW_ID_MAX :: 64
PANEL_COPY_ID_MAX :: 160
PANEL_SUBTITLE_MAX :: 240
PANEL_BADGE_MAX :: 32
PANEL_CHIPS_MAX :: 6
PANEL_CHIP_MAX :: 48
PANEL_ACTIONS_MAX :: 6
PANEL_ACTION_ID_MAX :: 32
PANEL_ACTION_LABEL_MAX :: 48
PANEL_ACTION_PROMPT_MAX :: 80
PANEL_ACTION_TEXT_MAX :: 4096
PANEL_COST_MAX :: 24
PANEL_GROUP_ID_MAX :: 64
PANEL_WORKTREE_CWD_MAX :: 512
PANEL_INDENT_MAX :: 2
COLLAPSED_MAX :: 64

// What runs in an open session's main tab (its first): pi, or Claude Code (a Claude-only session).
// Files: no agent and no main tab, only the project's file tabs (files_session.odin).
Session_Agent :: enum u8 {
	Pi,
	Claude,
	Files,
}

Open_Session :: struct {
	id:            u64,
	machine:       u64, // another machine's, mirrored (machine_mirror.odin: its number; 0 = this Mac's)
	agent:         Session_Agent,
	pi_session_id: string, // pi's session id (a UUID; Deckhand picks it for new chats); agent .Claude: its main tab's Claude session id ("" until reported)
	session_dir:   string, // "" = pi's default store
	session_file:  string, // as the bridge last reported it (pi.session); "" = unknown
	project_id:    u64,
	cwd:           string,
	tabs:          [dynamic]Tab, // the main tab (pi, or Claude's) is always tabs[0]
	session_tab, editor_tab: u64, // last focused tabs in Session and IDE (runtime only)
	active_tab:    u64, // tab id: always the focused pane's active tab (a mirror kept by panes.odin)
	missing:       bool, // restored, but its session file or cwd is gone: shown "gone", never started
	restored:      bool, // came from the saved workspace: kept in it even while gone
	home:          bool, // the Home session (state.home): no project, only its pi tab, not listed
	title:         string, // cached title from session_file (open_session_title)
	title_size:    i64, // session_file's size when title was read (read again when it grows)
	shown_at:      i64, // when it was last made current (ns; the Open group's order), 0 = never
	checked:       time.Tick, // session_file last looked at (title, mtime): at most once a second
	mtime:         time.Time, // session_file's modification time then
	comments:      [dynamic]Pending_Comment, // made on this session's tabs, for its pi (comments.odin); at most COMMENTS_MAX
	attach:        Comments_Attach, // their delivery to the pi tab's bridge (not in the snapshot)
	// its panes (panes.odin; docs/plans/split-panes.md): a binary layout tree whose leaves are
	// the panes, each showing one of its tabs. One pane for now. Not saved, not in the snapshot.
	panes:         [dynamic]Pane,
	nodes:         [dynamic]Layout_Node, // the tree, nodes[root]
	root:          int,
	focused_pane:  u64, // the pane that gets the keyboard
	pane_mru:             [dynamic]u64, // panes most recently focused last: where focus goes when one closes
	zoomed_pane:          u64, // the pane filling the panes' area (zoom_pane; 0 = none): follows the session, never saved; cleared by a split, a close or focus moving to another pane (panes.odin)
	agent_text_delivered:       bool, // core-only taint: true once any non-local caller delivers text/prompts to this session
	opened_existing_transcript: bool, // core-only: true when opened from an existing, resumed, or forked/handed-off transcript
	origin_job:                 string, // a job run opened it: the job's id ("" = none; jobs_control.odin)
	origin_run:                 string, // ...and that run (its folder's name)
}

// Left column and right panel sizes in logical px.
Layout :: struct {
	left_width:    f32,
	right_width:   f32,
	left_open:     bool, // the left column shows (⌘B)
	right_open:    bool,
	drawer_width:  f32, // the agent's chat drawer (⌘J)
	drawer_pinned: bool, // pinned: the drawer takes layout space instead of sliding over
	panels:      [dynamic]string, // open panels in the right column, in order
	collapsed:   [dynamic]string, // panel ids whose section is folded (any tab); at most COLLAPSED_MAX, oldest dropped
	left_tab:    Left_Tab, // what the left column shows (⇧⌘E switches)
}

// The left column's tabs.
Left_Tab :: enum {
	Sessions, // projects, sessions, chats (ui_sidebar.odin)
	Files, // the file tree of the project on screen (ui_files.odin)
	Settings, // pi's settings files as a tree (settings_files.odin, drawn by ui_files.odin)
	Jobs, // Atlas's jobs (jobs.odin, ui_jobs.odin)
	Tools, // workspace tools
	Docks, // Dry Docks yard
	Inventory, // tools across workspaces
	All_Jobs, // jobs across workspaces
	Project_Settings, // project-specific settings, not the global Settings sheet
}

// The Files tab (files.odin): which folders are expanded, per tree root
// (a project or session folder, real path; for the Settings tab also pi's
// agent folder as written), most recently used first. The
// tree's listings and the selected row are UI state, not here.
Files_Root :: struct {
	root: string, // real path
	dirs: [dynamic]string, // expanded folders, relative to root; at most FILES_EXPANDED_MAX, oldest dropped
}
// The checkout a project's Files tree shows instead of its own folder: a
// worktree (or the main checkout) of the same repository (worktrees.odin).
Files_Checkout :: struct {
	base: string, // the project or session folder (real path)
	path: string, // the checkout's top folder (real path)
}
Files_State :: struct {
	recent_folders: [dynamic]string, // local ad-hoc roots, newest first; never a filesystem grant
	standalone: bool, // no session yet: show recent_folders[0] in the IDE
	back_session: u64, // the session before Open folder (not persisted)
	expanded:  [dynamic]Files_Root, // at most FILES_ROOTS_MAX, least recently used dropped
	filter:    string, // fuzzy words matched against paths (not saved)
	checkouts: [dynamic]Files_Checkout, // at most FILES_ROOTS_MAX, most recent first
	hide_ignored: bool, // gitignored rows left out of the tree (default: shown, dimmed); saved
}
FILES_ROOTS_MAX :: 32
FILES_EXPANDED_MAX :: 256

// A destructive command waiting for a resend with its token.
Pending_Confirmation :: struct {
	token:   string,
	summary: string,
	key:     string, // optional invariant key (e.g. panel.action label + confirm flag); heap-allocated if non-empty
	command: Command,
	class:   Command_Class,
	caller:  Caller,
	id:      u64, // stable, unlike its redacted command: needs_confirmation's id, get_state's, the confirmed run's event's "confirmation"
}

// Destructive commands, grouped so confirmation policies are per class.
Command_Class :: enum {
	Tab_Close,
	Session_Restart, // reload or restart pi tabs (pi_reload, pi_reload_all, pi_restart_updated)
	Settings_Write, // later: edit pi settings
	App_Quit,
	Delete, // delete_path (to the Trash); later: remove projects, sessions
	Fs_Write, // a bound control caller creating or renaming outside its own project
	Open_Link, // a Markdown tab's web or mail link followed by a caller other than the user
	Panel_Action, // a structured panel row's confirmed action (panel.action)
}

// How a caller's destructive commands of one class are confirmed.
Confirm_Mode :: enum {
	Ask, // the user confirms in Deckhand's UI; the caller's own token is refused
	Trusted, // the caller may confirm its own tokens
	Auto, // no confirmation
}

// When closing a running tab asks first, per tab kind.
Close_Confirm :: enum {
	Auto, // shell: a program other than the shell runs in it; pi: always, until the bridge reports busy/idle
	Always,
	Never,
}

Tab_Kind_Id :: enum {
	Pi,
	Shell,
	Editor,
	Changes,
	Markdown,
	Browser,
	App,
	Claude,
	Atlas_View,
}

// User settings. confirm and confirm_close are user-only (an agent can never
// raise its own confirmation mode); the look and motion are anyone's.
Settings :: struct {
	confirm:       [Caller_Kind][Command_Class]Confirm_Mode, // ui and internal entries are ignored
	confirm_close: [Tab_Kind_Id]Close_Confirm,
	theme:         Theme_Id, // the look (theme.odin)
	term_text_pt:  int, // terminals' and the editor's text size in points (0 = the look's, TYPE_CODE_PX)
	appearance:    Appearance, // light or dark: system (follows the OS), light, dark
	reduce_motion: bool, // no fades, no pulse
	dim_panes_off: bool, // split panes: the ones without the keyboard are not dimmed (default: dimmed; set_dim_panes)
	text_size:     Text_Size, // the chrome's text (theme.odin); terminals keep their size
	chats_readonly: bool, // the removed Start chats read-only: kept on the grow-only wire, always false (a saved value is ignored)
	claude_skip_permissions: bool, // the user's default flag for Claude tabs THEY start (claude_with_defaults); user-only, off by default
	codex_full_access: bool, // the same for Codex tabs: --dangerously-bypass-approvals-and-sandbox (codex_with_defaults)
	claude_usage_statusline_off: bool, // Claude tabs start without Deckhand's status line wrapper (usage_claude.odin; default: on); user-only
	claude_usage_background_off: bool, // no background get_usage reads of Claude Code accounts (usage_claude.odin; default: on); user-only
	agent_name:    string, // the built-in agent's name ("" = AGENT_NAME_DEFAULT)
	agent_model:   string, // the agent's model, "provider/id[:thinking]" ("" = pi's default); user-only
	atlas_model:        string, // consolidated model for Atlas background runs & investigations, any pi "provider/id[:thinking]" ("" = unset, zero silent fallback); local user only
	review_model:       string, // legacy alias kept for grow-only wire & downgrade safety (mirrored with atlas_model); local user only
	investigator_model: string, // optional explicit override for Atlas problem investigations, any pi "provider/id[:thinking]" ("" = uses atlas_model, zero fallback to agent_model); local user only
	notify_off:    bool, // no OS notifications from the agent while the window is in the background
	bell_off:      bit_set[Bell_Group], // kinds the bell does not collect (notify.odin); default: all on
	// the one switch older builds know: true while every group's macOS is never (Set_Bell keeps
	// it so), streamed for an older window attached through an update; from an older core's
	// stream it means every group never
	bell_os_off:   bool,
	bell_os:       [Bell_Group]Os_When, // per group: a macOS notification never, in the background or always (Default: BELL_OS_DEFAULT; notify.odin)
	bell_sound:    [Bell_Group]Bell_Sound, // per group: its sound (Default: BELL_SOUND_DEFAULT; notify.odin)
	bell_dock_off: bool, // no badge on the Dock icon (the sessions waiting for you: win_os.odin)
	// jobs (jobs.odin; user-only)
	// the main folder and its subfolders (folders.odin; user-only)
	home_dir:      string, // the main folder: sessions/, jobs/, memory/, atlas/, chats/ ("" = not set)
	folders:       [Folder_Kind]string, // overrides ("" = <home_dir>/<name>; chats without a main folder: ~/Chats)
	setup_seen:    bool, // the first-run sheet was done or skipped
	notes_env_offered: bool, // MIGRATION (folders.odin notes_env_migrate): the sheet was shown again for an inherited PI_KIT_NOTES_DIR
	pi_path:       string, // the pi the jobs run ("" = pi on jobs_path)
	jobs_path:     string, // PATH for job runs: the login shell's, read once
	jobs_paused:   bool, // the kill switch: no new runs
	job_limits:    Job_Limits,
	tidy_off:      bool, // the project list as found: no temp or missing folders hidden, no subfolders folded (project_tidy.odin)
	keep_sessions: bool, // sessions keep running in the session holder when Deckhand quits or updates (on by default: keep_sessions_default)
	keep_sessions_chosen: bool, // the user set keep_sessions (saved only then: keep_sessions_default)
	separate_core: bool, // the window and the core run as two processes from the next launch (Set_Separate_Core; on by default)
	remote_machines: bool, // Settings › Machines over SSH (machines.odin; on by default: remote_machines_default_on)
	machines_reachable: bool, // Settings › Machines › Allow other machines to connect to this one (the hub door, window_sock.odin; off by default)
	web_access:    bool, // Settings › Machines › Web access (web.odin; off by default)
	web_listen:    string, // its listen address ("" = WEB_LISTEN_DEFAULT)
	// Claude Code accounts (claude_accounts.odin; user-only): what the user changed (labels,
	// added, removed folders) and the account a new Claude session last started with
	claude_accounts:     [dynamic]Claude_Account_Setting,
	claude_account_last: string,
	last_harness: Harness, // the harness the user last started a session with from "New session" (harness.odin): the picker's first row
	claude_account_default: string, // the user's default account ("" = the environment's: CLAUDE_CONFIG_DIR, else ~/.claude)
	pi_extensions: [dynamic]Pi_Extension_Choice, // the user's on/off for the pi integration's optional extensions (pi_integration.odin; user-only); one not listed has the manifest's default
	// Codex accounts (claude_accounts.odin with harness .Codex; user-only): Codex homes (CODEX_HOME) the
	// user added, renamed or removed, the last used and the user's default ("" = the environment's)
	codex_accounts:        [dynamic]Claude_Account_Setting,
	codex_account_last:    string,
	codex_account_default: string,
	agy_account_last:      string, // the Antigravity profile folder a new Antigravity tab last started with (agy_accounts.odin)
	harness_flags: [Harness]string, // the user's default flags per harness, one line as typed (harness_flags.odin; user-only, this Mac's)
	// Shared safety dial, master switches, and emergency pause controls (safety_dial.odin; #191/#192)
	dial_mods:         Safety_Dial, // default .Balanced
	dial_atlas_memory: Safety_Dial, // default .Balanced
	dial_atlas_skills: Safety_Dial, // default .Balanced
	atlas_learns:          bool, // master switch for Atlas learning loop (default false)
	mods_enabled:          bool, // master switch for Lua mods (default false)
	learning_paused:       bool, // emergency pause for learning writers (default false)
	learning_resumed_ts:   i64,  // Unix ts when user last resumed learning (watermark for circuit breaker)
	mods_paused:           bool, // emergency pause for Lua mods (default false)
	mods_resumed_ts:       i64,  // Unix ts when user last resumed mods (watermark for mod undo circuit breaker)
	// Legacy persisted review/auto-investigate compatibility settings (retired in Loop v4)
	review_disabled:           bool, // legacy persisted compatibility field (no active review loop reads it)
	review_daily_token_budget: int,  // legacy persisted compatibility field (no active review loop reads it)
	atlas_auto_investigate:    bool, // legacy persisted compatibility field (background auto-investigation retired)
	// Atlas A4 prompt-time no-model recall switch (skills.odin; #192 A4)
	prompt_recall_enabled:     bool, // prompt-time no-model recall switch (default false)
	// Opt-in cross-project memory search for local project tabs (memory_index.odin; default false)
	memory_cross_project:      bool,
	// Transcript FTS retention (memory_index.odin): default 365 days; 0 = unlimited when chosen
	memory_fts_retention_days:   int,
	memory_fts_retention_chosen: bool,
	// Mod surfaces safety lever (mod_surfaces.odin; #191 item 10)
	mod_allow_hide_rows:       bool, // allow mods to hide non-urgent sidebar/file rows (default false)
	// Remove missing projects (projects_forget_missing, project_tidy.odin): local projects left out
	// of the project list while their folder is missing; one whose folder is back is listed again, as
	// it was, and leaves this list. Nothing on disk is deleted.
	forgotten_projects: [dynamic]Forgotten_Project,
}

// A project Remove missing projects took out of the list: what lists it again as it was once its
// folder is back (projects_drop_forgotten). Its pins and hidden entry are kept by cwd.
Forgotten_Project :: struct {
	cwd:     string,
	name:    string, // the user's name for it ("" = none)
	by_hand: bool, // added by hand (saved as "added", as a project's)
	added:   time.Time, // when it was added by hand in this run (Project.added; not saved, as a project's is not)
}

// Left column sections, each sorted on its own.
Sort_Section :: enum {
	Projects,
	Sessions, // the selected project's
	Chats,
}

Sort_By :: enum {
	Recent, // last activity first (newest session file)
	Name, // A to Z
	Created, // newest first
	Attention, // needs you, then finished and not seen, then working, then the rest (agent_status.odin: attention_tier); ties by recent activity
}

// How the left column shows projects and sessions (sidebar.odin). Pins and
// hidden items are kept by identity (project cwd, pi session id), so they
// outlive rescans and restarts. The filter and quick filters are not saved.
Sidebar :: struct {
	pinned_projects: [dynamic]string, // cwds, in pinned order
	pinned_sessions: [dynamic]string, // pi session ids (projects' and chats'), in pinned order
	hidden_projects: [dynamic]string, // cwds
	hidden_sessions: [dynamic]string, // pi session ids
	sort:            [Sort_Section]Sort_By,
	folded:          [Sidebar_Fold]bool, // a section's rows are folded under its header
	view:            Sidebar_View, // the Sessions column: the tree, or one list by what needs you
	show_hidden:     bool,
	filter:          string, // words matched fuzzily against names, paths and titles
	only_running:    bool, // quick filters: running or waiting (either), pinned (also)
	only_waiting:    bool,
	only_pinned:     bool,
	expanded:        [dynamic]string, // parent and group rows shown open, by folder path (project_tidy.odin); others are collapsed
}

// How the Sessions column shows: the tree (machine › project › session), or one flat list of the
// open sessions on every machine, by what needs you (the Attention view: needing_you.odin
// attention_rows, ui_sidebar.odin attention_list). Saved.
Sidebar_View :: enum {
	Projects, // "By project"
	Attention,
}

// Left column sections that fold.
Sidebar_Fold :: enum {
	Open, // the open sessions of every project, on top
	Projects,
	Chats,
	This_Mac, // this Mac's header over the three, while Machines over SSH is on (waiting open sessions still show)
	Usage, // the USAGE section at the foot of the Sessions tab (folded: one line per account; usage.odin)
}

SIDEBAR_LIST_MAX :: 500 // pinned or hidden items per list
FILTER_MAX :: 200 // bytes

State :: struct {
	projects:              [dynamic]Project, // left column (sessions.odin); the Chats entry is last
	selected_project:      u64, // project id, 0 = none
	sessions:              [dynamic]Session, // sessions of the selected project
	chats:                 [dynamic]Session, // project-less sessions (the Chats entry's)
	sidebar:               Sidebar,
	files:                 Files_State,
	open_sessions:         [dynamic]Open_Session,
	current_session:       u64, // open session id, 0 = none
	shown_before:          u64, // the session show_no_session took off screen (the window's Deck view; 0: none): saved as current_session, cleared once any session shows or it closes
	focus_widget:          string, // "" = the current tab's terminal has the keyboard
	layout:                Layout,
	pending_confirmations: [dynamic]Pending_Confirmation,
	settings:              Settings,
	home:                  u64, // the Home session (open session id; 0 = not made yet): Deckhand's own agent
	home_open:             bool, // derived mirror: state.home != 0 && state.current_session == state.home
	last_non_home_session: u64, // core-only: non-Home session remembered when entering Atlas so Set_Home{open=false} returns there
	atlas_pending:         int, // live count of pending mod approvals/drift + pending instruction rule proposals (zero disk I/O in core_tick)
	memory_indexing:       bool, // true while background FTS5 memory_sync worker is running
	memory_sync_gen:       u64, // monotonic counter incremented each time background memory_sync completes
	review_provider_error: string, // live pause reason when Atlas model provider cannot be resolved or Harness Health paused (not saved)
	auth_paused_model:     string, // live model currently paused by Harness Health auth/failure circuit breaker ("" = healthy; not saved)
	agent:                 Agent_Info, // the agent's unread count (agent.odin), from its bridge status
	home_model:            string, // agent_model when Atlas last started (agent.odin: --model again only when it changed)
	home_fork_from:        string, // Atlas's old session file while its fork into home_cwd() is not on disk yet (home.odin; "" = none)
	notices:               Notices, // the bell's entries (notify.odin; not saved)
	reload:                Reload_Info, // the hot-reload bar (reload.odin; not saved)
	next_id:               u64,
	version:               u64, // bumped by every command that changed state
	system_light:          bool, // the OS appearance is light (platform layer; not saved). Settings.appearance = system follows it
	jobs:                  [dynamic]Job_Row, // Atlas's jobs as the Jobs tab shows them (jobs.odin; from the notes and the data dir)
	jobs_unread:           int, // unread job runs
	jobs_notified:         int, // OS notifications sent for jobs (tests)
	jobs_limit_reached:    bool, // a spending limit (day, week or month) is reached (jobs.odin)
	machine_jobs:          [dynamic]Job_Row, // other machines' jobs, read-only (machine_mirror.odin; its arena's, never saved)
	home_dir_prev:         string, // the main folder before the user changed it (offered in Finder; not saved)
	comments_ask:          Comments_Ask, // the close prompt: a tab or session closed with comments not sent (comments.odin)
	holder_ask:            Holder_Ask, // a session holder from another build runs: the window asks once whether to replace it (holder_client.odin)
	claude_history:        [dynamic]Claude_Record, // Claude Code sessions Deckhand ran, most recent first (claude.odin; saved)
	claude_readonly_ids:   [dynamic]string, // the removed read-only chats': kept on the grow-only wire, always empty
	claude_disk:          [dynamic]Claude_Disk, // the selected project's Claude transcripts found on disk (claude_disk.odin; not saved)
	claude_disk_chats:    [dynamic]Claude_Disk, // the chats folder's
	live:                  Core_Live, // the core's runtime a window in another process shows (core_live.odin; not saved)
	machines:              []Machine_View, // Settings › Machines: each machine and its link's status (machines.odin; not saved)
	usage:                 []Usage_Account, // quota and usage per coding-agent account (usage.odin; saved there)
	usage_subagents:       Usage_Subagent_Summary, // parent vs subagent spend & per-role breakdown (usage_pi.odin)
	mod_actions:           [dynamic]Mod_Registered_Action, // registered mod palette actions (mod_host.odin; data-only, not saved)
	mod_prompt:            Mod_UI_Prompt_State, // active mod_ui_prompt input/pick dialog (mod_host.odin; not saved)
	mod_panels:            [dynamic]Mod_Panel, // mod UI panels (mod_surfaces.odin; UI stream only, never in get_state)
	mod_bars:              [dynamic]Mod_Bar, // mod hint bars (mod_surfaces.odin; UI stream only, never in get_state)
	mod_styles:            [dynamic]Mod_Style, // mod sidebar/file styles (mod_surfaces.odin; UI stream only, never in get_state)
	docs:                  [dynamic]Doc_Row, // the core's open documents, no content (doc_service.odin; not saved)
	docs_recoverable:      [dynamic]Doc_Recoverable, // recovery copies found at start (doc_journal.odin; not saved)
	dry_docks:             [dynamic]Dry_Dock, // Dry Docks (dry_dock.odin; <data_dir>/dry_docks.json, not workspace.json)
	dock_recipes:          [dynamic]Dry_Dock_Recipe, // saved Dry Dock recipes (dry_dock.odin)
}

// A session holder whose code is not ours answered (holder_client.odin Refused_Code): the window
// asks "Stop it and start a new one?" once; Holder_Replace answers. pid 0 = nothing to ask.
Holder_Ask :: struct {
	pid:      i32,
	sessions: int, // its child processes when it was found
}

LEFT_WIDTH_DEFAULT :: 300
RIGHT_WIDTH_DEFAULT :: 320
DRAWER_WIDTH_DEFAULT :: 420
DRAWER_WIDTH_MIN :: 320
DRAWER_WIDTH_MAX :: 1600 // the room there is limits it first (drawer_w)

state := State {
	layout = {left_width = LEFT_WIDTH_DEFAULT, right_width = RIGHT_WIDTH_DEFAULT, left_open = true, right_open = true, drawer_width = DRAWER_WIDTH_DEFAULT},
}

// Runtime side: one terminal per terminal-backed tab.
terms: map[u64]^Term

new_id :: proc() -> u64 {
	state.next_id += 1
	return state.next_id
}

find_project :: proc(id: u64) -> ^Project {
	for &p in state.projects do if p.id == id do return &p
	return nil
}

find_session :: proc(id: u64) -> ^Open_Session {
	for &s in state.open_sessions do if s.id == id do return &s
	return nil
}

// The open session holding tab `id`, the tab, and its position in the session.
find_tab :: proc(id: u64) -> (s: ^Open_Session, t: ^Tab, index: int) {
	for &os in state.open_sessions {
		for &tab, i in os.tabs do if tab.id == id do return &os, &tab, i
	}
	return nil, nil, -1
}

// The Home session and its pi tab, or nil.
home_session :: proc() -> ^Open_Session {return find_session(state.home)}
home_tab :: proc() -> ^Tab {return session_pi_tab(home_session())}

// The terminal that gets the keyboard: the current tab's.
key_term :: proc() -> ^Term {
	return active_term()
}

// The tab whose terminal gets the keyboard (as key_term).
key_tab :: proc() -> ^Tab {
	return active_tab()
}

// The session on screen as commands and actions see it: nil when it is another machine's
// (machine_mirror.odin), so nothing that defaults to "the session on screen" (a split, a shown
// file, quick-open, the Files tab's folder) acts on it here. The window draws cur_view().
cur :: proc() -> ^Open_Session {
	s := find_session(state.current_session)
	return s != nil && s.machine == 0 ? s : nil
}

// The session on screen, whichever machine's: for drawing it (its tab bar, "Connecting…").
cur_view :: proc() -> ^Open_Session {
	return find_session(state.current_session)
}

// The focused tab: the current session's focused pane's active tab (panes.odin), or nil.
active_tab :: proc() -> ^Tab {
	return session_focused_tab(cur())
}

// The focused tab of the session on screen, whichever machine's (cur_view): for the window's
// terminal copies, whose input goes to their stream (another machine's, relayed: machine_route.odin),
// and for the user's commands that name it (another machine's run there).
active_tab_view :: proc() -> ^Tab {
	return session_focused_tab(cur_view())
}

// key_tab, whichever machine's (as active_tab_view).
key_tab_view :: proc() -> ^Tab {
	return active_tab_view()
}

term_of :: proc(tab_id: u64) -> ^Term {
	return terms[tab_id] or_else nil
}

active_term :: proc() -> ^Term {
	if tab := active_tab(); tab != nil do return term_of(tab.id)
	return nil
}

project_name :: proc(p: Project) -> string {
	return p.name != "" ? p.name : p.label
}

tab_kind_id :: proc(k: Tab_Kind) -> Tab_Kind_Id {
	switch _ in k {
	case Pi_Tab:         return .Pi
	case Shell_Tab:      return .Shell
	case Editor_Tab:     return .Editor
	case Changes_Tab:    return .Changes
	case Markdown_Tab:   return .Markdown
	case Browser_Tab:    return .Browser
	case App_Tab:        return .App
	case Claude_Tab:     return .Claude
	case Atlas_View_Tab: return .Atlas_View
	}
	return .Shell
}

any_running :: proc() -> bool {
	for s in state.open_sessions do for t in s.tabs {
		if _, is_av := t.kind.(Atlas_View_Tab); is_av do continue
		if t.status == .Running && t.machine == 0 do return true // another machine's runs there
	}
	return false
}

// Whether quitting stops something running: any running tab (as any_running), except, when
// keeps (the session holder keeps sessions at this quit), terminal tabs whose process runs in
// the holder and tabs that come back by themselves (editors, Markdown, browser pages, Changes,
// Atlas views: unsaved edits are asked about apart).
quit_would_stop :: proc(keeps: bool) -> bool {
	if !keeps do return any_running()
	for s in state.open_sessions do for t in s.tabs {
		if t.status != .Running || t.machine != 0 do continue
		switch _ in t.kind {
		case Editor_Tab, Markdown_Tab, Browser_Tab, Changes_Tab, Atlas_View_Tab:
			continue
		case Shell_Tab, Pi_Tab, Claude_Tab, App_Tab:
		}
		if replica_process && t.live.held do continue // the core's (Tab_Live)
		if x := term_of(t.id); x != nil && x.pty.held != 0 do continue
		return true
	}
	return false
}

// The pi tab of an open session (its first tab), or nil.
session_pi_tab :: proc(s: ^Open_Session) -> ^Tab {
	if s == nil || len(s.tabs) == 0 do return nil
	if _, is := s.tabs[0].kind.(Pi_Tab); !is do return nil
	return &s.tabs[0]
}

panel_collapsed :: proc(id: string) -> bool {
	for c in state.layout.collapsed do if c == id do return true
	return false
}

panel_row_free :: proc(r: ^Panel_Row) {
	delete(r.text)
	delete(r.id)
	delete(r.copy_id)
	delete(r.title)
	delete(r.subtitle)
	delete(r.badge)
	delete(r.cost_text)
	delete(r.group_id)
	delete(r.worktree_cwd)
	for c in r.chips do delete(c.label)
	delete(r.chips)
	for a in r.actions {
		delete(a.id)
		delete(a.label)
		delete(a.prompt)
	}
	delete(r.actions)
	r^ = {}
}

panel_free :: proc(p: ^Panel) {
	delete(p.id)
	delete(p.title)
	for &r in p.rows do panel_row_free(&r)
	delete(p.rows)
}

tab_free_panels :: proc(t: ^Tab) {
	for &p in t.panels do panel_free(&p)
	clear(&t.panels)
}

tab_clear_panels :: proc(t: ^Tab) {
	tab_free_panels(t)
	panel_action_clear_tab(t.id)
}

// The names settings.json, commands and get_state use for editor tabs' views.
EDITOR_VIEW_NAMES := [Editor_View]string {
	.File      = "file",
	.Diff_Disk = "disk",
	.Diff_Head = "head",
	.Changes   = "changes",
}
