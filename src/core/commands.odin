package core

// The one way to change app state. Clicks, shortcuts, the test script (and
// later a control socket) build a Command and submit it to the inbox
// (inbox.odin); the main thread runs it through run_command. Commands name
// their targets by id (project, open session, tab), never by list position or
// "whatever is current". Each run returns a Result and emits an event
// (events.odin); state.version is bumped only when State changed.
//
// Not commands: raw keyboard/mouse/paste bytes forwarded to the focused
// terminal, and keystrokes inside a text field. They change a child's screen
// or an edit buffer, not app state. Agents get Send_Text for terminals.
//
// No window or OS-UI calls here: clipboard and quit go through `platform`
// (platform.odin), which the window layer implements.

import "base:runtime"
import "core:crypto"
import "core:encoding/uuid"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:thread"
import "core:time"

// Overridable in tests (same pattern as reload_send and comments_prompt).
@(private = "package")
pi_prompt_send := socket_bridge_send

Add_Project :: struct {
	cwd:     string `cmd:"opt"`, // added at the top if not listed yet (and shown again if hidden), then selected
	machine: u64 `cmd:"omit"`, // another machine's number (0 = this Mac): added there, by its core (machine_route.odin)
	folder_id: string `cmd:"omit"`, // an existing Dry Dock, instead of cwd
}
Select_Project :: struct {
	project_id: u64,
}
Rename_Project :: struct {
	project_id: u64,
	name:       string, // "" = back to the path label
}
Open_Session_Cmd :: struct {
	project_id:    u64,
	pi_session_id: string, // resume this pi session; focuses it if already open
}
New_Chat :: struct {
	project_id: u64,
	args:       []string `cmd:"omit,red=len:argc"`, // pi's extra flags (pi_args_check); the user's (and scripts') only
	launch_revision: string `cmd:"omit,log=bytes,full"`, // the remote picker's core run and folder, checked before routing
	use_default_for_now: bool `cmd:"omit"`,
}
Focus_Session :: struct {
	session: u64, // open session id
	reopen:  bool `cmd:"ui,omit"`, // the user opened it (its row, the palette): its pi starts again if it exited (UI only)
}
// No session in the centre: the open sessions stay open and run on, none is current (the window's
// Deck view shows them all there; ui_deck.odin), and the one that was is remembered (shown_before:
// saved as the current one, so a relaunch shows it). focus_session shows one again.
Show_No_Session :: struct {}
// The next open session that needs the user, on any online machine, and its tab that does
// (needing_you.odin: the order), focused as a click on that tab would. back: the previous one.
Next_Needing_You :: struct {
	back: bool `cmd:"omit"`,
}
// Stops an open session's tabs and forgets it (open sessions, saved
// workspace); pi's session file stays. Confirms (class tab_close) while any
// of its tabs would ask to close.
Close_Session :: struct {
	session:  u64,
	confirm:  string `cmd:"omit,red=token"`,
	ask:      bool `cmd:"ui,omit"`, // always confirm, even with nothing running (the pi tab's × and ⌘W: UI only, not on the wire)
	comments: Comments_Choice `cmd:"omit,names=comments,codec=comments"`, // its pending comments (comments.odin): ask (the user's close prompt), drop; send is refused
}
// Stops an open session's agent process (pi, Claude Code, Codex or Antigravity),
// waits for it to exit, and starts a fresh process in the same tab on the same
// conversation while keeping the session's other tabs and split panes intact.
Restart_Session :: struct {
	session: u64 `cmd:"omit"`, // 0 = the current session
	tab_id:  u64 `cmd:"omit"`, // 0 = resolve active/primary agent tab; set when parked for confirmation
	confirm: string `cmd:"omit,red=token"`, // class session_restart
}
New_Shell_Tab :: struct {
	session: u64,
	cwd:     string `cmd:"omit"`, // where the shell starts: a folder inside a project ("" = the session's folder)
	pane:    u64 `cmd:"omit"`, // the pane of the session it opens in (0 = the focused one; panes.odin)
}
Close_Tab :: struct {
	tab_id:   u64, // a session's pi tab cannot be closed
	confirm:  string `cmd:"omit,red=token"`, // token from a needs_confirmation result
	comments: Comments_Choice `cmd:"omit,names=comments,codec=comments"`, // the comments made on it (comments.odin): ask (the user's close prompt), send, drop
}
Focus_Tab :: struct {
	tab_id: u64, // also makes its session current
}
// Panes (panes_commands.odin; docs/plans/split-panes.md).
Split_Pane :: struct {
	pane:      u64 `cmd:"omit"`, // 0 = the current session's focused pane
	direction: Pane_Dir `cmd:"first,names=pane_dir,codec=pane_dir"`, // where the new pane goes
	tab_id:    u64 `cmd:"omit"`, // moved into the new pane (0: a new shell tab there)
	no_focus:  bool `cmd:"key=focus,omit,codec=inverse"`, // the wire's focus: false (the new pane gets the keyboard by default)
}
Close_Pane :: struct {
	pane: u64, // its tabs join the neighbouring pane
}
Focus_Pane :: struct {
	pane:      u64 `cmd:"omit"`, // a pane, or 0 with a direction from the current session's focused pane
	direction: string `cmd:"omit"`, // left, right, up, down, next, prev ("" with a pane)
}
Move_Tab :: struct {
	tab_id: u64,
	pane:   u64, // a pane of the tab's session (its own: a reorder)
	index:  int `cmd:"opt,def=-1,max=1073741824,nonneg"`, // strip position there (-1 = the end)
}
Set_Split :: struct {
	split: u64, // a divider: a split node's id (the snapshot's layout)
	ratio: f32 `cmd:"log=f3,full,opt,def=-1"`, // its first child's share
}
Equalize_Panes :: struct {
	session: u64 `cmd:"omit"`, // 0 = the current session
}
Zoom_Pane :: struct {
	pane: u64 `cmd:"omit"`, // 0 = the current session's focused pane
	zoom: Maybe(bool), // true: it fills the panes' area; false: the layout comes back; unset: toggle
}
Copy_Selection :: struct {
	tab_id: u64,
}
Send_Text :: struct {
	tab_id:    u64,
	text:      string `cmd:"red=bytes"`, // pasted into the tab (bracketed if the app asked)
	generated: bool `cmd:"omit"`, // Deckhand's text, not the user's (the window's file drop): a Codex composer's rule applies (codex.odin)
}
Set_Focus :: struct {
	widget: string `cmd:"opt"`, // "" = the current tab's terminal; else a widget id (FOCUS_WIDGETS)
}
// Deckhand itself moves the keyboard (a sheet it opened, a new tab's URL field, an install's
// setup sheet), without set_focus's caller rules: the window's former direct writes.
Focus_Take :: struct {
	widget: string,
}
// A widget that closed lets go of the keyboard (back to the terminal); nothing when the keyboard
// is elsewhere.
Focus_Release :: struct {
	widget: string,
}
// The harness the New session picker lists first (harness.odin).
Set_Last_Harness :: struct {
	harness: Harness `cmd:"names=harness"`,
}
Set_Layout :: struct {
	left_width:    Maybe(f32), // unset fields keep their value
	right_width:   Maybe(f32),
	left_open:     Maybe(bool),
	right_open:    Maybe(bool),
	drawer_width:  Maybe(f32),
	drawer_pinned: Maybe(bool),
}
Set_Panel :: struct {
	panel: string,
	open:  bool,
}
Cancel_Confirmation :: struct {
	token: string `cmd:"omit,red=token"`,
	id:    u64 `cmd:"omit"`, // cancellation only: no approval token leaves the host
}
Rescan :: struct {} // long-running: returns pending, finishes with an event
Refresh_Shell_Env :: struct {} // long-running: asks the login shell again (login_env.odin); new tabs get it
Quit :: struct {
	confirm:       string `cmd:"omit,red=token"`,
	stop_sessions: bool `cmd:"omit"`, // "Quit Deckhand and Stop All Sessions…": the session holder hangs up everything too
}
Get_State :: struct {} // query: Result.data is the state JSON
List_Commands :: struct {} // query: the commands this caller may send (command_table.odin)
Describe :: struct {
	command: string, // wire command name (command_schema.odin)
}
// Shows or hides the agent's chat drawer; the first open makes and starts
// the agent's pi (Home), an open after it exited starts it again.
Set_Home :: struct {
	open: bool,
}
// Starts the agent's pi (Home, as set_home's open does) without showing its drawer or moving the
// keyboard: a phone's Start Atlas leaves the Mac's window as it is.
Start_Home :: struct {}

// The left column (sidebar.odin). A target is a project (project_id) or a
// session (pi_session_id: a project's or a chat), not both.
Set_Pinned :: struct {
	cwd:           string `cmd:"omit"`, // a project by its folder (unpinning one that is not listed any more)
	project_id:    u64 `cmd:"omit"`,
	pi_session_id: string `cmd:"omit"`,
	pinned:        bool,
	index:         Maybe(int) `cmd:"max=1073741824,pos"`, // place among the pinned (also moves a pinned one); unset = last, or where it is
}
Set_Hidden :: struct {
	cwd:           string `cmd:"omit"`, // a project by its folder (showing one that is not listed any more)
	project_id:    u64 `cmd:"omit"`,
	pi_session_id: string `cmd:"omit"`,
	hidden:        bool, // hidden items are left out of the list unless show_hidden; nothing is deleted
}
Set_Sort :: struct {
	section: Sort_Section `cmd:"names=sort_section"`,
	by:      Sort_By `cmd:"names=sort_by"`,
}
Set_Sidebar_Folded :: struct {
	section: Sidebar_Fold `cmd:"names=fold"`,
	folded:  bool,
}
// The Sessions column's view: By project (the tree) or Attention (one list by what needs you).
// The user's at this Mac only (a layout setting); saved.
Set_Sidebar_View :: struct {
	view: Sidebar_View `cmd:"names=sidebar_view"`,
}
// Opens or collapses a parent or group row of the Projects tree (its folder
// path; project_tidy.odin). Saved; collapsed by default.
Set_Row_Expanded :: struct {
	path:     string,
	expanded: bool,
}
// Unset fields keep their value.
Set_Filter :: struct {
	text:        Maybe(string),
	running:     Maybe(bool),
	waiting:     Maybe(bool),
	pinned:      Maybe(bool),
	show_hidden: Maybe(bool),
}
// Shows a project's folder, or a session's file, in the file manager.
Reveal_Path :: struct {
	project_id:    u64,
	pi_session_id: string `cmd:"omit"`, // "" = the project's folder
}
// Copies the same path to the clipboard.
Copy_Path :: struct {
	project_id:    u64,
	pi_session_id: string `cmd:"omit"`,
}

// The default Claude Code flags for the tabs the user starts (user-only; claude_with_defaults), or
// with harness .Codex (wire: harness "codex") Codex's (codex_with_defaults).
Set_Claude_Default_Flags :: struct {
	skip_permissions: bool, // --dangerously-skip-permissions; Codex: --dangerously-bypass-approvals-and-sandbox
	harness:          Harness `cmd:"codec=harness_ct"`, // .Claude or .Codex (wire: harness "codex")
	confirm:          string `cmd:"omit,red=token"`, // turning it on: the user's confirmation (confirm_gate)
}
Set_Agent_Name :: struct {
	name:    string, // "" = the default
	confirm: string `cmd:"omit,red=token"`,
}
// The agent's model (agent.odin): "provider/id", optionally ":thinking";
// "" = pi's default. Passed as --model when Atlas starts.
Set_Agent_Model :: struct {
	model:   string `cmd:"opt"`,
	confirm: string `cmd:"omit,red=token"`,
}
// Shows the drawer and opens pi's model selector in Atlas's terminal.
Agent_Model_Picker :: struct {}
Set_Notify :: struct {
	on: bool,
}
// The tidy project list (project_tidy.odin): temp folders and missing ones
// hidden, subfolders folded into their project. On by default.
Set_Tidy_Projects :: struct {
	on: bool,
}
// Settings › Folders › Remove missing projects (project_tidy.odin): local projects whose folder is
// gone leave the list (Settings.forgotten_projects) until their folder is back. Nothing on disk is
// deleted. cwds omitted: every one that may go.
Projects_Forget_Missing :: struct {
	cwds:    []string `cmd:"omit,red=len:cwds"`,
	confirm: string `cmd:"omit,red=token"`,
}
// Keep sessions running in the session holder when Deckhand quits and while it updates
// (docs/plans/background-core.md). On by default (keep_sessions_default). User-only.
Set_Keep_Sessions :: struct {
	on: bool,
}
// keep_sessions' default (keep_sessions_default_on), except in test mode, where a scene turns it
// on when it tests it (every other scene would leave a session holder running after it quits).
// Saved only once the user chose (Settings.keep_sessions_chosen): turning the default back off
// turns it off for everyone who never chose.
keep_sessions_default_on := true // on by default: this line alone turns it off again (revert its commit)

// Settings › Run sessions in a background core (docs/plans/background-core.md §10.3): the window
// and the core as two processes (`deckhand-core serve` over core.sock). Read by the window at
// launch (main.odin separate_core_wanted), so a change takes effect at the next launch. User-only.
// On by default; saved only when it differs from the default (an opt-out), so this line alone
// turns it off again for everyone who never chose.
Set_Separate_Core :: struct {
	on: bool,
}
separate_core_default_on := true

// The answer to state.holder_ask (a session holder from another build runs, holder_client.odin):
// stop true stops it (SIGTERM, then SIGKILL), removes its socket and starts a new holder; its
// sessions end. false: run on without a holder, as before. User-only.
Holder_Replace :: struct {
	stop: bool,
}

// A separate core hands its sessions over to another core process (docs/plans/background-core.md
// §7.2, core_handover.odin): to "current" (the installed core this app's install pointed
// current at: an update, or Use this app's core) or "previous" (Use previous core). Job runs
// get up to 2 min to end, then stop. The window's connection ends; it dials the new core.
// User-only; only a separate core does it.
Core_Handover :: struct {
	to: string,
}

// A window in another process: the user typed in a Claude tab's prompt (claude_note_typed), so
// held texts wait (internal; window.command only).
Claude_Typed :: struct {
	tab_id: u64,
}
// A window in another process: the user closed a Claude tab's status banner (claude_status_dismiss;
// internal; window.command only).
Claude_Status_Dismiss :: struct {
	tab_id: u64,
}
// How a replica process tells its core (client.odin sets it; nil in a core).
claude_typed_send: proc(tab_id: u64)
claude_status_dismiss_send: proc(tab_id: u64)
files_root_reset_send: proc(base: string) // the Files tree back to base's own folder (worktrees_done)

// The commands a window process runs itself with a separate core (replica_process): its own
// workers' results, for its own caches (the Files tree, the worktree switcher, the Changes tab).
// Anything else run there acts on the replica, not the core: test builds count and log it
// (run_command; autotest fails the scene), as is one of these that changed State.
window_local_command :: proc(cmd: Command) -> bool {
	#partial switch _ in cmd {
	case File_List_Done, Git_Status_Done, Worktrees_Done, Changes_Scan_Done, Changes_Diff_Done: return true
	}
	return false
}

replica_core_runs: int // test builds: the core commands a window process ran (window_local_command)

// Copy a control token's clipboard entry: cleared at deadline if it still holds the token.
CONTROL_TOKEN_CLIP_TTL :: 60 * time.Second
control_token_clip: struct {
	count:    int,
	deadline: time.Tick, // zero: nothing to clear
}

// Main thread, every frame (control_token_clip).
control_token_clip_tick :: proc() {
	if control_token_clip.deadline == {} || time.tick_diff(control_token_clip.deadline, time.tick_now()) < 0 do return
	window_clipboard_clear_if(control_token_clip.count)
	control_token_clip = {}
}
keep_sessions_default :: proc() -> bool {
	return keep_sessions_default_on && !autotest_active
}

// The settings with a default that can change between builds, until the saved workspace says
// otherwise (main.odin and serve.odin at start, persist.odin's load).
settings_defaults :: proc() {
	state.settings.theme, state.settings.appearance = .Study06, .Dark
	window_set_appearance(state.settings.appearance)
	state.settings.keep_sessions, state.settings.keep_sessions_chosen = keep_sessions_default(), false
	state.settings.separate_core = separate_core_default_on
	state.settings.remote_machines = remote_machines_default_on
	state.settings.machines_reachable = machines_reachable_default_on
	state.settings.memory_fts_retention_days, state.settings.memory_fts_retention_chosen = MEMORY_TRANSCRIPT_FTS_RETENTION_DAYS, false
	_ = apply_permission_level_confirm_defaults(state.settings.permission_level)
}

// Settings › Copy a control token: a new control token, as the shell exports `deckhand --ctl` reads,
// onto the clipboard (docs/PROTOCOL.md §2). The user's only: the one way a release build mints a
// control token (test_hooks.odin: no --print-token there). The token is never logged or returned.
Copy_Control_Token :: struct {}

// User-only (caller ui or internal): settings that bound what agents may do.
Set_Confirm_Policy :: struct {
	caller: Caller_Kind `cmd:"names=caller"`, // script, control or panel
	class:  Command_Class `cmd:"names=class"`,
	mode:   Confirm_Mode `cmd:"names=mode"`,
}
Set_Close_Confirm :: struct {
	tab_kind: Tab_Kind_Id `cmd:"names=tab_kind"`,
	rule:     Close_Confirm `cmd:"names=close"`,
}

// Appearance (any caller but panels).
Set_Theme :: struct {
	name: Theme_Id `cmd:"names=theme"`,
}
Set_Reduce_Motion :: struct {
	on: bool,
}
// Split panes: the ones without the keyboard dim slightly (default on).
Set_Dim_Panes :: struct {
	on: bool,
}
// The terminal and editor text size in points (0 = the look's own).
Set_Terminal_Text_Size :: struct {
	pt: int `cmd:"max=1000"`,
}
Set_Appearance :: struct {
	mode: Appearance `cmd:"names=appearance"`,
}
Set_Text_Size :: struct {
	size: Text_Size `cmd:"names=text_size"`,
}

// From a pi tab's bridge (docs/PROTOCOL.md §4). Over the socket the tab is
// the caller's own (tab_id 0 = the token's tab); a pi tab may only report
// for itself.
Pi_Session_Update :: struct {
	tab_id:        u64 `cmd:"opt"`,
	pi_session_id: string,
	session_file:  string `cmd:"opt"`,
	cwd:           string `cmd:"opt"`,
}
Pi_Status_Update :: struct {
	tab_id:   u64 `cmd:"opt"`,
	agent:    Agent_State `cmd:"names=agent"`,
	waiting:  bool,
	question: bool `cmd:"opt"`,
	blockers: []string `cmd:"red=blockers,last"`,
	// pi's model (a newer bridge; absent = not said: shown as none): its id, provider, thinking level
	model:        string `cmd:"omit,codec=model_word"`,
	provider:     string `cmd:"omit,codec=model_word"`,
	thinking:     string `cmd:"omit,codec=model_word"`,
	prompt_title: string `cmd:"omit,log=bytes,full"`, // optional first-line preview when a turn starts; redacted in prompt.submitted, never logged raw
}

// A pi tab's panels (docs/PROTOCOL.md §5). Only the tab's own bridge may
// publish them (tab_id 0 over the socket = the token's tab).
Panel_Set :: struct {
	tab_id: u64 `cmd:"opt"`,
	panel:  string,
	title:  string `cmd:"opt"`,
	rows:   []Panel_Row `cmd:"red=items:rows,codec=rows"`,
}
Panel_Remove :: struct {
	tab_id: u64 `cmd:"opt"`,
	panel:  string,
}
// Folds or unfolds a panel's section in the right column (any tab's).
Set_Panel_Collapsed :: struct {
	panel:     string,
	collapsed: bool,
}

// To a pi tab's bridge: routed to the tab's socket connection. Long-running:
// `pending`, then a `finished` event with the bridge's result.
Pi_Prompt :: struct {
	tab_id: u64,
	text:   string `cmd:"red=bytes"`, // submitted as a user message; refused while pi is waiting
	images: []Prompt_Image `cmd:"omit,red=items:images,codec=images"`, // sent with it (comments.odin; Send now); at most COMMENT_IMAGES_MAX
}
Pi_Reload :: struct {
	tab_id:  u64,
	confirm: string `cmd:"omit,red=token"`, // class session_restart
}
// A pi tab whose process exited: pi starts again in it, on its session
// (dead_tab.odin). pick_model: pi's model selector opens once it is up.
Pi_Restart :: struct {
	tab_id:     u64,
	pick_model: bool `cmd:"omit"`,
}
Pi_Wait_Idle :: struct {
	tab_id:     u64,
	timeout_ms: u64 `cmd:"opt"`,
}

// Internal only (never parsed from JSON): posted by the app itself.
System_Appearance :: struct {
	light: bool, // the OS appearance is light (the platform layer saw it change)
}
Tab_Exited :: struct {
	tab_id: u64,
	exit:   Exit_Info `cmd:"codec=exit"`, // how it ended (waitpid), if reaped
}
Rescan_Done :: struct {
	request_id: u64,
	scan:       ^Scan_Result `cmd:"-,borrow"`, // handed over: apply_scan takes it
}
Refresh_Shell_Env_Done :: struct {
	request_id: u64,
	ok:         bool,
	env:        []string `cmd:"-,borrow"`, // the merged environment (heap, handed over; never logged)
}
// Internal only: one saved session back into State (persist.odin) with its
// tabs not started. Focusing the session starts them (lazy restore).
Restore_Tab :: struct {
	kind:  Tab_Kind_Id,
	title: string,
	cwd:   string, // shells: where to start; editors: the file; browser tabs: the URL; Claude tabs: where it runs
	active: bool, // the session's active tab (none: the pi tab)
	claude_id: string, // Claude tabs: the Claude session to resume ("" = a new one)
	args:  []string, // Claude tabs: the user's extra flags
	account: string, // Claude tabs: its account's config folder (claude_accounts.odin; "" = the default)
	harness: Harness, // Claude tabs: .Claude, or .Codex: a Codex tab (codex.odin; saved as kind "codex")
	pane:       Maybe(int), // with a layout: its saved pane, an index into the layout's panes (nil, unset = not known: the focused pane)
	pane_active: bool, // with a layout: the tab its pane showed
	held:       u32, // its process runs in the session holder's terminal `held` (adopted at launch)
	atlas_view: Atlas_View, // Atlas_View tabs: which pinned Atlas view (persist.odin)
	ide:        bool, // Markdown tabs: the user opened it in the IDE (Markdown_Tab.ide; persist.odin)
	origin_mod, origin_name: string, // browser tabs: the mod whose card opened it, and its name then (Browser_Tab.opened_by_mod)
}
// A restored session's saved panes (persist.odin panes_parse; restored by restore_panes in
// panes_restore.odin). nodes[0] is the tree's root; no nodes: one pane holding every tab.
Restore_Layout :: struct {
	nodes:   []Restore_Node,
	panes:   int, // how many panes (the tree's leaves, numbered 0..panes-1)
	focused: int, // the pane with the keyboard
}
Restore_Node :: struct {
	leaf:  bool,
	pane:  int, // leaf: its pane's index
	dir:   Split_Dir, // split
	ratio: f32, // split: child a's share, in [RATIO_MIN, 1 - RATIO_MIN]
	a, b:  int, // split: indices into nodes
}
Restore_Session :: struct {
	project_id:    u64,
	pi_session_id: string,
	session_dir:   string, // "" = pi's default store
	cwd:           string, // where pi runs: a checkout of the project's repository ("" = the project's folder)
	tabs:          []Restore_Tab, // the tabs after the pi tab (agent claude: all of them, the main Claude tab first)
	home:          bool, // the Home session (no project, no other tabs; session dir and cwd are Deckhand's)
	agent:         Session_Agent, // claude: a Claude-only session; pi_session_id is its Claude session id
	layout:        Restore_Layout, // Session panes ({}: one pane)
	ide_layout:    Restore_Layout, // IDE panes
	pi_pane:       Maybe(int), // with a layout: the pi tab's saved pane (nil, unset = not known: the focused pane); a Claude-only session's main tab is tabs[0]
	pi_active:     bool, // with a layout: the pi tab was its pane's shown tab
	pi_held:       u32, // the pi tab's (Home's) session holder terminal (Restore_Tab.held)
	no_file:       bool, // saved before pi wrote its session file (persist.odin "no_file"): not gone for that
}
Bridge_Done :: struct { 	// a bridge answered (or dropped) a Pi_Prompt/Pi_Reload/Pi_Wait_Idle/Panel_Action
	request_id:   u64,
	ok:           bool,
	error:        string `cmd:"omit"`,
	focus_tab_id: u64 `cmd:"omit"`,
}

// Internal only: the saved pins and hidden items back into State.
Restore_Sidebar :: struct {
	pinned_projects: []string,
	pinned_sessions: []string,
	hidden_projects: []string,
	hidden_sessions: []string,
}

Command :: union {
	New_Claude_Session,
	Add_Claude_Account,
	Rename_Claude_Account,
	Remove_Claude_Account,
	Set_Claude_Account_Default,
	Add_Antigravity_Account,
	Rename_Antigravity_Account,
	Remove_Antigravity_Account,
	Set_Antigravity_Account_Default,
	Claude_Rename,
	Add_Project,
	Select_Project,
	Rename_Project,
	Open_Session_Cmd,
	New_Chat,
	Focus_Session,
	Show_No_Session,
	Next_Needing_You,
	Close_Session,
	New_Shell_Tab,
	Close_Tab,
	Focus_Tab,
	Split_Pane,
	Close_Pane,
	Focus_Pane,
	Move_Tab,
	Set_Split,
	Equalize_Panes,
	Zoom_Pane,
	Copy_Selection,
	Terminal_Link, // a link in a terminal tab (term_links.odin)
	Send_Text,
	Set_Focus,
	Focus_Take,
	Focus_Release,
	Set_Last_Harness,
	Set_Layout,
	Set_Panel,
	Cancel_Confirmation,
	Rescan,
	Refresh_Shell_Env,
	Quit,
	Get_State,
	List_Commands,
	Set_Home,
	Start_Home,
	Set_Pinned,
	Set_Hidden,
	Set_Sort,
	Set_Sidebar_Folded,
	Set_Sidebar_View,
	Set_Row_Expanded,
	Set_Filter,
	Reveal_Path,
	Copy_Path,
	Session_Info, // a session's info for Atlas (session_info.odin)
	// the main folder (folders.odin)
	Set_Home_Dir,
	Set_Folder,
	Setup_Sheet,
	Set_Claude_Default_Flags,
	Set_Harness_Flags, // harness_flags.odin
	Set_Pi_Extension, // pi_integration.odin
	Set_Agent_Name,
	Set_Agent_Model,
	Agent_Model_Picker,
	Set_Notify,
	Set_Tidy_Projects,
	Set_Keep_Sessions,
	Set_Separate_Core,
	Set_Remote_Machines,
	Set_Machines_Reachable,
	Set_Web_Access, // web access (web.odin)
	Set_Web_Listen,
	Web_Pair,
	Web_Devices,
	Web_Revoke,
	Machine_Add,
	Machine_Remove,
	Machine_Rename,
	Machine_Connect,
	Machine_Login,
	Machine_Open_Page, // a machine's web page in a local browser tab (machine_page.odin)
	Machine_Install, // Install… and Update of another machine's core (machine_install.odin)
	Machine_Linger, // Linux: linger on there (machine_install.odin)
	Pi_Handoff, // Continue this conversation on <machine>: a copy of a pi transcript to another machine (pi_handoff.odin)
	Pi_Handoff_Part, // and one part of it, as that machine takes it
	Holder_Replace,
	Holder_Restart, // a separate core's window: the palette's Restart session holder (holder_restart.odin)
	Holder_Recover, // the bar over a lost session holder: attach again, or start a new one (holder_recover.odin)
	Core_Handover,
	Claude_Typed,
	Claude_Status_Dismiss,
	App_Socket, // a separate core: the window's app tabs' connections (app_tab_core.odin)
	Harness_Install, // and the setup sheet's install runs (harness_install.odin)
	Fs_Changed, // and what its file watcher saw (fs_model.odin)
	Copy_Control_Token,
	Set_Confirm_Policy,
	Set_Close_Confirm,
	Set_Theme,
	Set_Reduce_Motion,
	Set_Dim_Panes,
	Set_Terminal_Text_Size,
	Set_Appearance,
	Set_Text_Size,
	System_Appearance,
	Pi_Session_Update,
	Pi_Status_Update,
	Pi_Prompt,
	Pi_Reload,
	Pi_Restart,
	Pi_Wait_Idle,
	Pi_Rename, // pi_rename.odin
	Panel_Set,
	Panel_Remove,
	Set_Panel_Collapsed,
	Tab_Exited,
	Program_Status, // internal: a tab's OSC 7501 status (agent_status.odin)
	Set_Unread, // "Mark as unread" (agent_status.odin)
	Mark_All_Read, // ⌥⇧⌘U (mark_read.odin)
	Refresh_Usage, // the USAGE section's accounts read now (usage.odin)
	Usage_Done,
	Usage_Pi_Done, // local pi/Antigravity transcript scan finished (usage_pi.odin)
	Claude_Usage_Report, // a Claude tab's status line numbers (usage_claude.odin)
	Set_Claude_Usage, // Settings' two Claude usage switches (usage_claude.odin)
	Rescan_Done,
	Refresh_Shell_Env_Done,
	Bridge_Done,
	Restore_Session,
	Restore_Sidebar,
	// editor and files (editor_commands.odin)
	Open_File,
	Editor_State,
	Save_File,
	Goto_Line,
	Reload_File,
	Keep_Buffer,
	Diff_File,
	Set_Wrap,
	List_Dir,
	Create_File,
	Create_Dir,
	Rename_Path,
	Delete_Path,
	Reveal_In_Finder,
	Keep_Tab,
	Fs_Copy,
	Fs_Copy_Done,
	Restore_Path,
	Find_Files,
	// the core's documents (doc_service.odin, doc_journal.odin)
	Doc_Open,
	Doc_Edit,
	Doc_Save,
	Doc_Reload,
	Doc_Keep,
	Doc_Compare,
	Doc_Undo,
	Doc_Redo,
	Doc_Close,
	Doc_Recover,
	// the Files tab (files.odin)
	Set_Left_Tab,
	Files_Expand,
	Files_Collapse_All,
	Files_Reveal,
	Set_Files_Filter,
	Set_Files_Hide_Ignored,
	// worktrees and branches (worktrees.odin)
	List_Worktrees,
	Files_Set_Root,
	Worktree_Cleanup,
	Worktree_Session,
	Worktree_Cleanup_Done,
	Worktrees_Done,
	Git_Head_Done,
	Git_Status_Done,
	File_List_Done,
	// the bell (notify.odin)
	Notifications_List,
	Notifications_Mark_Read,
	Notifications_Clear,
	Notify_Post,
	Set_Bell,
	// updates (update.odin)
	Update_Check,
	Update_Skip,
	Update_Later,
	Update_Download,
	Update_Install,
	Set_Update_Check,
	Update_Env,
	Update_Tick,
	Update_Checked,
	Update_Prepared,
	// jobs (jobs.odin)
	Job_List,
	Job_Runs,
	Job_Run_Report,
	Job_Follow_Up,
	Job_Run_Now,
	Job_Stop,
	Jobs_Pause,
	Jobs_Resume,
	Job_Create,
	Job_Save,
	Job_Sheet, // the job sheet (ui_job_sheet.odin)
	Job_Mark_Read,
	Job_Set_Enabled,
	Job_Delete,
	Job_Open,
	Set_Pi_Path,
	Set_Job_Limits,
	Jobs_Sync,
	Jobs_Tick,
	Job_Run_Done,
	Jobs_Env,
	// the Changes tab (changes.odin)
	Changes_Open,
	Changes_List,
	Changes_Stage,
	Changes_Unstage,
	Changes_Stage_Hunk,
	Changes_Discard,
	Changes_Commit,
	Changes_Scan_Done,
	Changes_Diff_Done,
	Changes_Op_Done,
	// the Markdown tab (markdown_view.odin)
	Markdown_Open,
	// an agent shows the user a file (show_file.odin)
	Show_File,
	Markdown_Set_View,
	Markdown_Scroll,
	Markdown_Follow,
	// app tabs (app_tab.odin)
	New_App_Tab,
	App_Restart,
	App_Close,
	App_Declared,
	App_Input,
	App_Events,
	App_Call,
	App_Call_Done,
	App_Screenshot,
	App_Inspect,
	App_Update,
	// hot reload (reload.odin)
	Pi_Reload_All,
	Pi_Restart_Updated,
	Pi_Reload_Later,
	Reload_Watch,
	Reload_Kick,
	// pending comments (comments.odin)
	Comment_Add,
	Comment_Edit,
	Comment_Delete,
	Comment_Resolve,
	Comments_Clear,
	Comments_Send_Now,
	Comments_Ask_Cancel,
	Pi_Attached,
	// browser tabs' navigation (browser_nav.odin)
	Browser_Open,
	Browser_Navigate,
	Browser_Back,
	Browser_Forward,
	Browser_Reload,
	Browser_Stop,
	Browser_Update,
	Browser_Popup_Open,
	// browser tabs' polish (browser_polish.odin)
	Browser_Zoom,
	Browser_Find,
	Browser_Find_Close,
	Browser_Dialog,
	Browser_Permission,
	Browser_Popup,
	Browser_Edit,
	Browser_Devtools,
	Browser_External,
	Browser_Download,
	// agents read pages (browser_agent.odin)
	Browser_Tabs,
	Browser_Read,
	Browser_Screenshot,
	Browser_Page_Wait,
	Browser_Console,
	Browser_Network,
	Browser_Comments,
	Browser_Agent_Stop,
	// agents act on pages (browser_act.odin)
	Browser_Click,
	Browser_Type,
	Browser_Press,
	Browser_Scroll,
	Browser_Select,
	Browser_Hover,
	Browser_Upload,
	Browser_Upload_Answer,
	Browser_Agent_Take_Over,
	Request_Cancel,
	// Claude Code tabs (claude.odin)
	New_Claude_Tab,
	Claude_Resume,
	Claude_Session_Report,
	Claude_Turn_Report,
	Claude_Comments,
	Claude_Attached,
	Claude_Prompt,
	Claude_Wait_Idle,
	Claude_Wait_Tick,
	Claude_Held_Op,
	Claude_Deliver,
	Claude_Restore_History,
	// Claude tabs, part two (claude_panels.odin, dead_tab.odin)
	Claude_Restart,
	Claude_Todos,
	Claude_Task,
	Claude_Subagent,
	Claude_Background,
	Claude_Model_Report, // claude_rows.odin
	// Claude Code's hot reload and version (claude_reload.odin)
	Claude_Restart_Changed,
	Claude_Reload_Later,
	Claude_Reload_Watch,
	Claude_Reload_Kick,
	Claude_Restart_Anyway,
	// Install agy… (agy_install.odin)
	Install_Agy,
	Agy_Install_Step,
	Agy_Install_Done,
	// Self-describing API (command_schema.odin)
	Describe,
	// Atlas A1 read-only SQLite FTS5 search (memory_index.odin)
	Memory_Search,
	Memory_Open,
	Memory_Sessions,
	Memory_Read_Session,
	Memory_Query,
	Memory_Describe,
	Memory_Rebuild,
	Set_Memory_Fts_Retention,
	// Atlas A2 typed memory store, write scans & Loaded snapshot (memory_write.odin, memory_snapshot.odin, memory_curate.odin)
	Memory_Write,
	Remember,
	Memory_Loaded,
	Memory_List,
	Memory_Curate,
	// Atlas A4 shared skills, linter, graduation, usage events & prompt-time recall (skills.odin)
	Skill_List,
	Skill_Write,
	Skill_Lint,
	Skill_Graduate,
	Skill_Record_Use,
	Memory_Recall,
	Set_Prompt_Recall,
	Set_Project_Memory_Link,
	// Mod caller & mod.<id>.* namespace (mod_caller.odin, #191 item 3)
	Mod_Command,
	Mod_Action,
	// Shared MAC'd ledger & Safety Dial / master switches (ledger.odin, safety_dial.odin)
	Ledger_List,
	Ledger_Check,
	Ledger_Record,
	Ledger_Undo,
	Set_Safety_Dial,
	Set_Atlas_Learns,
	Set_Mods_Enabled,
	Set_Mods_Paused,
	Atlas_Overview,
	// Unified Instructions Core & Reversible Adoption (customization.odin)
	Instructions_Get,
	Instructions_Set,
	Instructions_Adopt,
	Adoption_List,
	Adoption_Restore,
	// Unified Skills Inventory, Scope/Trust & Multi-File Adoption (customization_skills.odin)
	Skills_Inventory,
	Skill_Set_Scope,
	Skill_Trust_Assets,
	Skill_Adopt,
	Skills_Adopt_All,
	Skills_Trust_All,
	Skill_Remove,
	Rejection_List,
	Rejection_Restore,
	Proposal_List,
	Proposal_Approve,
	Proposal_Dismiss,
	// Supervised mod host, manifest, proposals, actions, and UI prompt bridge (mod_host.odin; #191 items 5, 7, 8)
	Mod_List,
	Mod_Check,
	Mod_Reload,
	Mod_Propose,
	Mod_Approve,
	Mod_Disable,
	Mod_Revert,
	Mod_Register_Action,
	Mod_Report_Error,
	Mod_UI_Prompt,
	Mod_UI_Prompt_Reply,
	Restart_Without_Mods,
	// The Mods page: its details drawer and a card's click (mod_open.odin)
	Set_Page_Detail,
	Mod_Open,
	// Services (services.odin, services_run.odin; docs/plans/mods-and-services.md §4, P3)
	Service_List,
	Service_Logs,
	Service_Start_Cmd,
	Service_Stop,
	Service_Restart_Cmd,
	Service_Save,
	Service_Delete,
	// Harness-rule overlays with 3 mandatory guards (harness_overlay.odin; #191 item 13)
	Harness_Overlay_List,
	Harness_Overlay_Set,
	Harness_Overlay_Approve,
	Harness_Overlay_Remove,
	// Mod UI surfaces & safety levers (mod_surfaces.odin; #191 item 10)
	Mod_Panel_Set,
	Mod_Panel_Remove,
	Mod_Panel_Action,
	Bar_Set,
	Bar_Remove,
	Mod_Style_Set,
	Mod_Style_Clear,
	Set_Mod_Allow_Hide_Rows,
	Restart_Session,
	// Atlas Phase 3.1b: Skill verification (skill_verify.odin)
	Skill_Verify,
	// Peer Pi tab controls (peer_pi.odin)
	Pi_Tab_Open,
	Pi_Tab_Status,
	Pi_Tab_Send,
	Pi_Tab_Close,
	// Action items (action_items.odin)
	Action_Items_Set,
	Action_Item_Answer,
	Panel_Action,
	// 1-File Subagent Profiles Core (subagent_profiles.odin)
	Subagent_Profiles_Get,
	Subagent_Profile_Set,
	Subagent_Profile_Create,
	Subagent_Profile_Clone,
	Subagent_Profile_Delete,
	Subagent_Adopt,
	Subagents_Adopt_All,
	// Settings polish v0.23.1: Archived › Delete permanently, Remove missing projects
	Skill_Purge,
	Adoption_Purge,
	Subagent_Profile_Archive,
	Subagent_Profile_Purge,
	Projects_Forget_Missing,
	// Mod exec: approved mods with the exec capability run commands (mod_exec.odin)
	Mod_Exec,
	Mod_Exec_Status,
	Mod_Exec_Cancel,
	// W08 harness services: capability matrix, tool catalog, instruction plans, setup templates (harness_caps.odin, tool_catalog.odin, setup_templates.odin)
	Harness_Capabilities,
	Catalog_List,
	Catalog_Set_Activation,
	Instruction_Plan,
	Setup_Template_Save,
	Setup_Template_Apply,
	Setup_Template_Sync,
	Setup_Template_Unlink,
	// W12 Dry Docks: folders from several places for one ordinary session (dry_dock.odin)
	Dry_Dock_Create,
	Dry_Dock_List,
	Dry_Dock_Add_Resource,
	Dry_Dock_Remove_Resource,
	Dry_Dock_Recipe_Save,
	Dry_Dock_Recipe_Delete,
	// D16 delegated agent access: the user's grants (delegation.odin)
	Grant_Create,
	Grant_List,
	Grant_Pause,
	Grant_Resume,
	Grant_Revoke,
	Grant_Narrow,
	Grant_Undo_Group,
	// W11: a job's owner only (jobs.odin)
	Job_Owner_Reassign,
	Open_Workspace, // a local IDE folder or file (files_session.odin)
	Search_Chats,
	Inspect_Comment, // session-addressed UI picks (comments.odin)
	Forget_Workspace,
	Catalog_Set_Activations,
	Prompt_Create,
	Set_Harness_Model,
	Set_Project_Harness,
	Reset_Project_Harnesses,
	Catalog_Set_Policy,
	// Per-project memory timelines (memory_tree.odin)
	Memory_Note,
	Memory_Timeline,
	Memory_Nap,
	Memory_Forget_Block,
	// Unified permission level (safety_dial.odin)
	Set_Permission_Level,
	// Native cross-harness peer messaging (peer_mail.odin)
	Peer_List,
	Peer_Send,
	Peer_Ask,
	Peer_Wait,
	Peer_Reply,
	Peer_Cancel,
	Peer_Pending,
	Peer_Read,
	Peer_Approve,
	Peer_Drop,
	Peer_Set_Mute,
	// What one window or browser looks at (view_stream.odin)
	Changes_Select,
	Explorer_Page,
	Search_Project,
}

// Widgets that can take keyboard focus (editor_*: the editor's find,
// replace and go-to-line fields).
// A qualified focus has the same authority as its base overlay. Only the exact
// entries in FOCUS_WIDGETS are accepted, never arbitrary page names or arguments.
ui_focus_widget :: proc(id: string) -> string {
	widget, _, _ := strings.partition(id, ":")
	return widget
}

settings_focus :: proc(widget: string) -> bool {
	return ui_focus_widget(widget) == "settings" || widget == "settings_tools" || widget == "settings_crew" || widget == "settings_mods" || widget == "settings_instructions"
}

FOCUS_WIDGETS :: [?]string{"rename_project", "rename_session", "palette", "sidebar_filter", "agent_input", "atlas_input", "atlas_memory_search", "atlas_sr_search", "atlas_skill_proj_filter", "atlas_subprof_slug", "atlas_subprof_clone_slug", "atlas_subprof_meta_input", "panel_prompt", "settings", "settings_tools", "settings_crew", "settings_mods", "settings_instructions", "settings_page", "project_search", "shortcuts", "editor_find", "editor_replace", "editor_goto", "term_find", "files", "files_filter", "files_name", "notifications", "changes_message", "setup", "job_sheet", "comment_edit", "comment_new", "browser_url", "browser_find", "browser_prompt", "atlas", "edit_ui", "picker", "fleet", "usage", "dry_dock", "inspector",
	"palette:open_file", "palette:goto_symbol",
	"settings:project_files", "settings:claude_default_flags", "settings:codex_default_flags", "settings:agy_default_flags", "settings:copilot_default_flags", "settings:pi_default_flags", "settings:machine_add", "settings:machines", "settings:chats_dir", "settings:main_folder", "settings:claude_accounts", "settings:codex_accounts", "settings:agy_accounts", "settings:claude_status",
	"settings:skills", "settings:overlays", "settings:safety",
	"atlas:chat", "atlas:inbox", "atlas:memory", "atlas:log",
	"picker:new", "picker:choose", "picker:new_session", "picker:projects", "picker:chats", "picker:open_folder",
	"picker:new_chat", "picker:new_session_flags", "picker:new_claude_tab_flags", "picker:new_codex_tab_flags", "picker:new_agy_tab_flags", "picker:new_copilot_tab_flags", "picker:add_project", "picker:rename_project",
	"jobs:new",
}

Result :: struct {
	ok:              bool,
	error:           string,
	created_id:      u64, // what the command created or focused (project, open session, tab)
	pending:         bool, // accepted; finishes later with a "finished" event for this request id
	confirm_token:   string, // set with error "needs_confirmation" if this caller may confirm: resend with it
	confirm_summary: string,
	confirm_by_user: bool, // needs_confirmation: only the user can confirm (in the UI)
	confirm_id:      u64, // needs_confirmation: the pending confirmation's id (Pending_Confirmation.id)
	data:            string, // query results (JSON)
	remote:          u64, // the machine that answered (machine_route.odin's route_result only; 0 = this one): "machine" beside data, never in it, so no local command's data can claim it
}

// Who sent a command. tab_id is the caller's own tab for pi-tab callers.
Caller_Kind :: enum {
	None, // the zero value: a Caller nobody set. Every caller rule refuses it (caller_may); the core's own is .Internal, spelled out
	Internal,
	UI,
	Script,
	Control,
	Panel,
	App, // an app tab's program (app_tab.odin): answers tab.* requests, sends no commands
	Tab_Host, // what a tab's page or app reports through the window (tabhost_route.odin): TAB_HOST_COMMANDS only, never ui
	Mod, // a sandboxed mod or `deckhand do` run (mod_caller.odin): per-mod token & Mod_Caps bitset
}
Caller :: struct {
	kind:       Caller_Kind,
	tab_id:     u64,
	claude:     bool, // kind panel: a Claude tab's plugin and CLI (claude.odin), not a pi tab's bridge
	hub:        bool, // it came over a hub link (another machine's core, on_behalf): kept with a queued command, so a hub that is gone by the time it runs still counts (caller_from_hub)
	web:        bool, // kind ui: a paired browser's (web access, web.odin): the user, with a hub's caps and limited User_Here (web_may_run)
	web_device: u64, // with web: which paired browser (web_device_key of its device id), kept with a queued command: its own viewport
	mod_id:       string, // kind .Mod: validated mod id bound at token mint/lookup time (never supplied by caller JSON)
	mod_caps:     Mod_Caps, // kind .Mod: capability bitset bound at token mint/lookup time (never supplied by caller JSON)
	mod_token_id: u64, // kind .Mod: live token id from socket_mint_mod_token (0 for synthetic unit-test callers)
	job_run:      u64, // kind .Control: the job run whose connection it is (Job_Run.ref, jobs_control.odin; 0 = none): its commands are that job's, never ask, never touch jobs
}

// The command came from another machine's core: its own link said so (kept with it in the inbox),
// or this core's attached link is a hub now. A User_Here command (every machine_*) is refused
// then (caller_may).
caller_from_hub :: proc(c: Caller) -> bool {return c.hub || window_link_hub()}

// The command came from a paired browser: its link said so, or the user's link is a browser's now.
caller_from_web :: proc(c: Caller) -> bool {return c.web || (c.kind == .UI && window_link_web())}

// The User_Here commands a paired browser may send: view state, a machine's Take back
// and the Inspector's declared row actions (still subject to the confirmation bar).
WEB_USER_HERE_OK := [?]string{"show_no_session", "set_sidebar_view", "machine_connect", "set_files_hide_ignored", "panel.action"}
// The user's commands a browser may not send (they launch Finder or widen authority; copy_control_token
// is User_Here, refused already).
WEB_REFUSED := [?]string{
	"reveal",
	"reveal_in_finder",
	"instructions_set",
	"instructions_adopt",
	"skill_set_scope",
	"skill_trust_assets",
	"skill_adopt",
	"skills_adopt_all",
	"skills_trust_all",
	"memory_note",
	"memory_timeline",
	"memory_nap",
	"service_logs",
	"peer_list",
	"peer_send",
	"peer_ask",
	"peer_wait",
	"peer_reply",
	"peer_cancel",
	"peer_pending",
	"peer_read",
}

// The User_Control commands a paired browser may send: read-only views and previously-.User
// workspace commands already supported from paired browsers. Previously-.User_Here commands moved
// to .User_Control are NEVER admitted to web.
WEB_USER_CONTROL_OK := [?]string{
	"memory_list",
	"atlas_overview",
	"rejection_list",
	"proposal_list",
	"instruction_plan",
	"dry_dock_list",
	"ledger_undo",
	"catalog_set_activation",
	"catalog_set_activations",
	"catalog_set_policy",
	"setup_template_save",
	"setup_template_apply",
	"setup_template_sync",
	"setup_template_unlink",
	"dry_dock_create",
	"dry_dock_add_resource",
	"dry_dock_remove_resource",
	"dry_dock_recipe_save",
	"dry_dock_recipe_delete",
	"job_set_enabled",
	"job_owner_reassign",
	"jobs_resume",
	"worktree_cleanup",
	"restart_session",
	"pi_restart_updated",
	"claude_restart_anyway",
	"projects_forget_missing",
	"refresh_usage",
	"refresh_shell_env",
	"set_agent_name",
	"set_agent_model",
	"notifications_mark_read",
	"notifications_clear",
	"mark_all_read",
	"restore_path",
}

// User_Control commands that a connected hub's user (`.UI` over a hub link) may invoke when
// their Mac fans out an explicit user action (e.g. Mark all read); hub `.Control` and jobs
// remain refused.
HUB_UI_USER_CONTROL_OK := [?]string{"mark_all_read"}

hub_ui_user_control_ok :: proc(caller: Caller, type: string) -> bool {
	if caller.kind != .UI do return false
	for x in HUB_UI_USER_CONTROL_OK do if x == type do return true
	return false
}

// Whether a paired browser may send a command of this type and who (caller_may; web.hello's methods).
web_may_run :: proc(type: string, who: Command_Who) -> bool {
	for x in WEB_REFUSED do if x == type do return false
	if who == .User_Here {
		for x in WEB_USER_HERE_OK do if x == type do return true
		return false
	}
	if who == .User_Control {
		for x in WEB_USER_CONTROL_OK do if x == type do return true
		return false
	}
	return true
}

fail :: proc(msg: string) -> Result {return {error = msg}}

// The authority matrix (authority_matrix_test.odin) sets authority_probing: run_command answers
// AUTHORITY_PROBED once its gate lets a command through, and runs nothing after it. Test builds
// only: a release build holding the name fails scripts/check-release-build.sh (a DECKHAND_ name).
when TEST_HOOKS {
	authority_probing: bool
	AUTHORITY_PROBED :: "DECKHAND_AUTHORITY_PROBE"
}

// Run after every command by the unit tests (panes_test.odin sets it: every session's panes stay
// whole); nil in the app.
after_command_check: proc(cmd: Command)

// Runs one command on the main thread. request_id ties it to its events.
run_command :: proc(cmd: Command, caller := Caller{kind = .Internal}, request_id: u64 = 0) -> Result {
	defer when TEST_HOOKS && ODIN_TEST {viewport_check()}
	if window.test_facts != nil do window.test_facts() // unit tests only (window_hooks.odin)
	r: Result
	changed := false
	defer when TEST_HOOKS {
		// a window process runs only its own caches' commands, and they change no State
		if replica_process && (!window_local_command(cmd) || changed) {
			replica_core_runs += 1
			log_fln("Deckhand: BUG: the window process ran %s on its replica (it is the core's to run)", command_type(cmd))
		}
	}
	outer_consumed := confirmation_consumed // a command run inside another's: its own
	confirmation_consumed = 0
	defer confirmation_consumed = outer_consumed
	// the gate: a job run's connection, not for jobs nor after its run (jobs_control.odin); then who may
	private_data: string
	why := job_caller_refusal(caller, cmd)
	if why == "" && !caller_may(caller, cmd) {
		_, logs := cmd.(Service_Logs)
		why = logs ? SERVICE_LOGS_MAC_ONLY : "not allowed for this caller"
	}
	if why == "" && viewport_stale(cmd, caller) do why = "the view changed"
	when TEST_HOOKS {
		if authority_probing && why == "" do return {ok = true, data = AUTHORITY_PROBED}
	}
	if why != "" {
		r = fail(why)
	} else if refused, posted := project_launch_refusal(cmd, caller, &private_data); refused.error != "" {
		r, changed = refused, posted
	} else if mr, routed := machine_route(cmd, caller, request_id); routed {
		r = mr // another machine's session, tab or project: run there, or refused (machine_route.odin)
	} else {
		mod_start := caller.kind == .Mod ? time.tick_now() : time.Tick{}
		opened_before := job_caller_before(caller) // a job run's: what it opens is the job's (jobs_control.odin)
		gr, go_on, gch := bucket_b_confirm_gate(cmd, caller)
		if !go_on {
			r, changed = gr, gch
		} else {
			r, changed = apply(cmd, caller, request_id)
			changed ||= gch
		}
		if r.ok {
			ui_control_plane_note(cmd, r, caller.kind)
			#partial switch _ in cmd {
			case Catalog_Set_Activation, Catalog_Set_Activations, Catalog_Set_Policy, Setup_Template_Save, Setup_Template_Apply, Setup_Template_Sync, Setup_Template_Unlink, Ledger_Undo:
				changed = reload_tools_changed() || changed
			}
		}
		job_caller_after(caller, opened_before, r)
		if caller.kind == .Mod && mod_id_ok(caller.mod_id) {
			is_housekeeping := false
			#partial switch _ in cmd {
			case Mod_Report_Error, Mod_Register_Action:
				is_housekeeping = true
			}
			if !is_housekeeping {
				elapsed_ms := i64(time.duration_milliseconds(time.tick_since(mod_start)))
				mod_host_record_use(caller.mod_id, elapsed_ms, !r.ok)
			}
		}
	}
	if changed do after_change(cmd)
	when TEST_HOOKS do services_check_or_say(command_type(cmd)) // tests and scenes: after every command (services_run.odin)
	when TEST_HOOKS && ODIN_TEST {
		if after_command_check != nil do after_command_check(cmd) // check the derived state, also after refusals
		#partial switch _ in cmd {
		case Open_Workspace, Forget_Workspace, Add_Project, Files_Set_Root, Rescan_Done, Set_Home, Set_Left_Tab, Focus_Session, Show_No_Session: files_workspace_check()
		}
	}
	if !command_sends_no_event(cmd, changed) do emit_event(Command_Event{request_id = request_id, caller = caller, version = state.version, changed = changed, command = cmd, result = r, confirmation = confirmation_consumed})
	if private_data != "" do r.data = private_data // launch retry: only in the caller's reply
	return r
}

// What follows a command that changed State: what is derived from it, the version, the window
// told. Also the transcripts' `set` (transcript_test.odin), after a poke that changed State.
after_change :: proc(cmd: Command) {
	// what the tidy project list depends on (project_tidy.odin)
	#partial switch _ in cmd {
	case Add_Project, Rename_Project, Set_Pinned, Set_Hidden, Restore_Sidebar, Set_Tidy_Projects, Projects_Forget_Missing:
		projects_tidy()
	case:
		// a project shown or hidden by an opened or closed session: nesting skips hidden rows
		if tidy_shown_sig() != tidy_shown do projects_tidy()
	}
	if !replica_process do status_since_sweep() // a tab's status changed: since when (agent_status.odin)
	jobs_owners_refresh() // a project renamed, added or hidden: whose a job is (jobs_owner.odin)
	state.version += 1
	window_state_changed()
	tab_term_facts_tick(time.tick_now()) // a terminal it made or dropped: its tab's record says so (core_loop.odin)
}

// Whether a command's outcome stays its caller's: no Command_Event (not in the event log, not to
// subscribers). A command_table entry that says "Never broadcast" is one of these
// (command_no_event_test.odin checks every one).
command_sends_no_event :: proc(cmd: Command, changed: bool) -> bool {
	_, q1 := cmd.(Get_State)
	_, q2 := cmd.(List_Commands)
	// the scheduler's own bookkeeping and the job queries: no event unless State moved
	q3 := false
	#partial switch _ in cmd {
	case Describe:             q3 = true
	case Notifications_List:   q3 = true
	case Jobs_Sync, Jobs_Tick: q3 = !changed
	case Claude_Wait_Tick:     q3 = true // the timer's: what it does says itself
	case Job_List, Job_Runs, Job_Run_Report: q3 = true
	case Job_Owner_Reassign:   q3 = true // a note's owner line: the job rows say it
	case Job_Run_Done:         q3 = true // job.finished says it (the run is freed by now)
	case Pi_Handoff_Part:      q3 = true // a conversation's bytes: never in an event (pi_handoff.odin)
	case Search_Chats, Memory_Note, Memory_Timeline, Memory_Nap, Memory_Forget_Block, Memory_Search, Memory_Open, Memory_Sessions, Memory_Read_Session, Memory_Query, Memory_Describe, Memory_Loaded, Memory_List, Skill_List, Skill_Lint, Skill_Verify, Memory_Recall, Atlas_Overview, Instructions_Get, Instructions_Set, Instructions_Adopt, Adoption_List, Adoption_Restore, Subagent_Profiles_Get, Subagent_Profile_Set, Subagent_Profile_Create, Subagent_Profile_Clone, Subagent_Profile_Delete, Subagent_Adopt, Subagents_Adopt_All, Skills_Inventory, Skill_Set_Scope, Skill_Trust_Assets, Skill_Adopt, Skills_Adopt_All, Skills_Trust_All, Skill_Remove, Skill_Purge, Adoption_Purge, Subagent_Profile_Archive, Subagent_Profile_Purge, Harness_Overlay_List, Rejection_List, Proposal_List: q3 = true // caller-only data: never broadcast in an event
	case Harness_Capabilities, Catalog_List, Catalog_Set_Activation, Catalog_Set_Activations, Catalog_Set_Policy, Prompt_Create, Instruction_Plan, Setup_Template_Save, Setup_Template_Apply, Setup_Template_Sync, Setup_Template_Unlink: q3 = true // the capability matrix, catalog resolutions, instruction plans (their text) and setup templates: caller's only, never broadcast in an event (harness_caps.odin, tool_catalog.odin, setup_templates.odin)
	case Dry_Dock_Create, Dry_Dock_List, Dry_Dock_Add_Resource, Dry_Dock_Remove_Resource, Dry_Dock_Recipe_Save, Dry_Dock_Recipe_Delete: q3 = true // folders and their paths: the caller's only, never broadcast in an event; State.dry_docks says what changed (dry_dock.odin)
	case Grant_List:           q3 = true // who may change what: the user's view only (delegation.odin)
	case Service_List, Service_Logs, Service_Save: q3 = true // a service's spec and its log: the caller's only (services_run.odin); service.changed says what changed
	case Ledger_List:          q3 = true // ledger query: caller's only, never broadcast in an event (ledger.odin)
	case Mod_Exec, Mod_Exec_Status: q3 = true // a command line and its output: the mod's only; mod.exec.done is its one log line (mod_exec.odin)
	case Web_Pair, Web_Devices: q3 = true // a pairing code: its caller's only, never in an event or the log (web.odin)
	case Claude_Usage_Report:  q3 = true // the tab's own status line command: its caller's only (usage_claude.odin); and it comes at every footer redraw
	case Focus_Release:        q3 = !changed // nothing had the keyboard (test mode's barrier: client_barrier)
	}
	// app tabs: answers and queries (App_Call_Done finishes its request itself)
	#partial switch _ in cmd {
	case App_Call_Done, App_Events, App_Declared: q3 = true
	case App_Socket, Fs_Changed: q3 = true // a separate core's window: an app's lines and tokens, the watcher's paths
	// browser tabs' queries: their answers hold page content (the requester's only)
	case Browser_Tabs, Browser_Console, Browser_Network, Browser_Comments: q3 = true
	// peer pi tab status query: caller's only
	case Pi_Tab_Status: q3 = true
	// Native cross-harness peer messaging: never broadcast in public events (peer_mail.odin)
	case Peer_List, Peer_Send, Peer_Ask, Peer_Wait, Peer_Reply, Peer_Cancel, Peer_Pending, Peer_Read, Peer_Approve, Peer_Drop, Peer_Set_Mute: q3 = true
	}
	_, q4 := cmd.(Editor_State)
	_, q5 := cmd.(List_Dir)
	_, q6 := cmd.(Find_Files) // a project's paths: its caller's only, as list_dir
	#partial switch _ in cmd {
	case Doc_Open, Doc_Edit, Doc_Save, Doc_Reload, Doc_Keep, Doc_Compare, Doc_Undo, Doc_Redo, Doc_Close, Doc_Recover:
		q3 = true // a document's text and edits: the caller's only (doc_service.odin); State.docs says what changed
	}
	return q1 || q2 || q3 || q4 || q5 || q6
}

// The focus_widget string focus_take made (heap). Other writers set literals or clones nobody
// frees, so only this one is freed when the keyboard moves on (as browser_nav did).
@(private = "file")
focus_taken: string

// Frees the current focus_widget when focus_take made it; anything else is left alone.
@(private = "file")
focus_taken_free :: proc() {
	if focus_taken != "" && raw_data(state.focus_widget) == raw_data(focus_taken) do delete(state.focus_widget)
	focus_taken = ""
}

// A pi tab's reports (pi.session, pi.status) are its bridge's (and Deckhand's, a script's): never a
// browser's or another machine's, which could fire its bell or let a pending paste or handoff go
// early. A hub's by the link alone only for the ui caller: this Mac's bridges report on while a hub
// is attached (caller_may, caller_may_list).
pi_report_refused :: proc(caller: Caller) -> bool {
	return caller.hub || caller_from_web(caller) || (caller.kind == .UI && caller_from_hub(caller))
}

// Capabilities, from the command table (command_table.odin): panel callers
// (pi tabs) may query, report their own tab's pi session and status, and
// publish their own tab's panels (nobody else may: not control, not
// scripts). Settings that bound agents are user-only. The control caller
// drives pi tabs through pi_prompt/pi_reload/pi_wait_idle, never reports.
caller_may :: proc(caller: Caller, cmd: Command) -> bool {
	if caller.kind == .None do return false // never set: nobody's
	if caller.kind == .Tab_Host do return tab_host_may(cmd) // a page's or an app's reports only (tabhost_route.odin)
	spec := command_spec(command_type(cmd))
	if spec == nil || !who_allows(caller.kind, spec.who) do return false
	if caller.kind == .Mod {
		if !mod_caller_allows_spec(caller, spec^) do return false
		if mc, is_mc := cmd.(Mod_Command); is_mc {
			mid, _, ok := mod_command_parse_type(mc.cmd_type)
			if !ok || mid != caller.mod_id do return false
		}
		if re, is_re := cmd.(Mod_Report_Error); is_re && (re.has_mod_id || re.mod_id != "") && re.mod_id != caller.mod_id do return false
	}
	if caller.job_run != 0 && job_command(cmd) do return false // a job run never creates, edits, deletes or runs jobs (jobs_control.odin)
	if spec.who == .User_Here && caller_from_hub(caller) do return false // the one gate: this machine's own user only
	if spec.who == .User_Control && (((caller.hub || (caller.kind == .UI && window_link_hub())) && !hub_ui_user_control_ok(caller, spec.type)) || caller.job_run != 0) do return false // .User_Control: local user, paired web, and local interactive non-job control only (never remote hubs or jobs; explicit hub-UI fan-out exceptions in HUB_UI_USER_CONTROL_OK)
	if caller_from_web(caller) && !web_may_run(spec.type, spec.who) do return false
	if peer_agent_rpc_type(spec.type) do return peer_caller_may(caller)
	#partial switch _ in cmd {
	case Search_Chats, Reset_Project_Harnesses, Action_Item_Answer, Changes_Select, Explorer_Page, Search_Project:
		return caller.kind == .UI && !caller_from_hub(caller)
	case Open_Workspace, Forget_Workspace:
		return fs_user_here(caller)
	case Pi_Session_Update, Pi_Status_Update:
		if pi_report_refused(caller) do return false
	case Grant_Create, Grant_List, Grant_Pause, Grant_Resume, Grant_Revoke, Grant_Narrow, Grant_Undo_Group:
		if caller_from_hub(caller) do return false // agent access is this machine's user's (delegation.odin)
	case Service_List, Service_Logs, Service_Start_Cmd, Service_Stop, Service_Restart_Cmd, Service_Save, Service_Delete:
		// this Mac's services: never another machine's core (a command over a hub link, or the
		// window when it is a hub's view), never a job run (a control caller .Anyone would admit).
		// A local script or Atlas while a hub is attached is this Mac's (§4.6: Script: all)
		if caller.hub || (caller.kind == .UI && window_link_hub()) || caller.job_run != 0 do return false
	}
	// a Claude tab (panel + claude): its own claude.* reports, never a pi bridge's; and only
	// a Claude tab sends those (scripts too, for tests)
	if spec.who == .Claude do return caller.kind != .Panel || (caller.claude && caller.tab_id == claude_command_tab(cmd))
	if caller.kind == .Panel && caller.claude && (spec.who == .Report || spec.who == .Bridge || strings.has_prefix(spec.type, "pi_tab_")) do return false
	// a pi tab reports and publishes only for itself
	if caller.kind == .Panel {
		#partial switch c in cmd {
		case Pi_Session_Update: return caller.tab_id == c.tab_id
		case Pi_Status_Update:  return caller.tab_id == c.tab_id
		case Panel_Set:         return caller.tab_id == c.tab_id
		case Panel_Remove:      return caller.tab_id == c.tab_id
		case Action_Items_Set:  return caller.tab_id == c.tab_id
		case Pi_Attached:       return caller.tab_id == c.tab_id
		}
	}
	#partial switch c in cmd {
	case Memory_Note:
		_, _, err := memory_tree_scope(caller, c.project_id, "", true)
		return err == ""
	case Memory_Nap:
		_, _, err := memory_tree_scope(caller, c.project_id, c.scope, true)
		return err == ""
	case Memory_Timeline:
		_, _, err := memory_tree_scope(caller, c.project_id, c.scope, false)
		return err == ""
	case Memory_Forget_Block:
		return caller_is_local_user_or_control(caller)
	}
	if ms, is_ms := cmd.(Memory_Search); is_ms {
		return memory_caller_may_search(caller, ms)
	}
	if msess, is_msess := cmd.(Memory_Sessions); is_msess {
		return memory_caller_may_sessions(caller, msess)
	}
	if mq, is_mq := cmd.(Memory_Query); is_mq {
		return memory_caller_may_query(caller, mq)
	}
	if md, is_md := cmd.(Memory_Describe); is_md {
		return memory_caller_may_describe(caller, md)
	}
	if _, is_np := cmd.(Notify_Post); is_np {
		return caller.kind == .Internal || caller.kind == .Mod
	}
	return true
}

// Whether `tab_id` is the caller's own tab or in its own session: a caller
// bound to a tab (a pi tab's bridge, Home's control token) never closes,
// reloads, prompts or types into itself.
owns_tab :: proc(caller: Caller, tab_id: u64) -> bool {
	if caller.tab_id == 0 do return false
	if tab_id == caller.tab_id do return true
	own, _, _ := find_tab(caller.tab_id)
	s, _, _ := find_tab(tab_id)
	return own != nil && own == s
}

owns_session :: proc(caller: Caller, session: u64) -> bool {
	if caller.tab_id == 0 do return false
	own, _, _ := find_tab(caller.tab_id)
	return own != nil && own.id == session
}

// How `caller` confirms commands of `class`: the app itself never asks; the
// user (ui) confirms in the UI; agents and scripts follow the user's settings.
confirm_mode :: proc(caller: Caller, class: Command_Class) -> Confirm_Mode {
	switch caller.kind {
	case .Internal: return .Auto
	case .UI:       return .Ask
	case .Script, .Control, .Panel:
		if caller.job_run != 0 && class == .Delete do return .Ask // unattended jobs never auto-run deletes
		return state.settings.confirm[caller.kind][class]
	case .App, .Tab_Host, .Mod, .None:
		return .Ask
	}
	return .Ask
}

// Whether closing this running tab should ask (Settings.confirm_close).
close_needs_confirm :: proc(tab: Tab) -> bool {return tabs_need_confirm({tab})}

// Whether closing these tabs (a session's) should ask: the first that does decides; held shell
// tabs are asked about together, under one deadline (holder_foreground_check).
tabs_need_confirm :: proc(tabs: []Tab) -> bool {
	ids, pids := make([dynamic]u32, context.temp_allocator), make([dynamic]i32, context.temp_allocator)
	for tab in tabs do if tab_close_asks(tab, &ids, &pids) do return true
	return len(ids) > 0 && holder_foreground_check(ids[:], pids[:]) != .Idle
}

// A held shell tab under auto goes in ids/pids (answered by its holder) instead.
@(private = "file")
tab_close_asks :: proc(tab: Tab, ids: ^[dynamic]u32, pids: ^[dynamic]i32) -> bool {
	_, is_shell := tab.kind.(Shell_Tab)
	rule := state.settings.confirm_close[tab_kind_id(tab.kind)]
	if tab.status != .Running {
		// its process still runs in a holder that stopped answering: it is not over
		t := tab
		return is_shell && rule != .Never && tab_held_away(&t) != 0
	}
	switch rule {
	case .Always: return true
	case .Never:  return false
	case .Auto:
		switch _ in tab.kind {
		case Pi_Tab:
			// unknown until the bridge reports pi.status: ask to be safe
			return tab.agent == .Unknown || tab.agent == .Working || tab.waiting
		case Shell_Tab:
			t := term_of(tab.id)
			if t == nil do return false
			if t.pty.held != 0 && t.pty.pid > 0 && !t.pty.command {
				append(ids, t.pty.held)
				append(pids, t.pty.pid)
				return false
			}
			return pty_foreground(&t.pty) != .Idle
		case Editor_Tab:
			dirty, known := window_tab_dirty(tab.id)
			return dirty || !known // unsaved changes (not known with no window: ask)
		case Changes_Tab, Browser_Tab:
			return false // nothing of its own to lose
		case Markdown_Tab:
			return false // read-only: nothing to lose
		case App_Tab:
			return false // closing asks the app to quit (tab.quit) first
		case Agent_Tab:
			// unknown until its plugin's hooks report: ask to be safe (as pi); a held text is lost
			ct := tab.kind.(Agent_Tab)
			return ct.turn != .Idle || len(ct.held) > 0
		case Atlas_View_Tab:
			return false // pinned management view: nothing to lose
		}
	}
	return true
}

// close_tab's close for app_close (app_tab.odin), which checked the caller and the tab first.
close_tab_apply :: proc(c: Close_Tab, caller: Caller, request_id: u64) -> (r: Result, changed: bool) {
	return apply(c, caller, request_id)
}

@(private = "file")
apply :: proc(cmd: Command, caller: Caller, request_id: u64) -> (r: Result, changed: bool) {
	switch c in cmd {
	case Add_Project:
		if c.machine != 0 do return fail("no such machine"), false // machine_route.odin sends (or refuses) every other machine's
		want := c.cwd
		if c.folder_id != "" {
			// Only the UI's projected docks, never a Mac recent or an ad-hoc folder.
			if caller.kind != .UI || caller_from_hub(caller) || want != "" do return fail("expected a local dock id instead of cwd"), false
			for &d in state.dry_docks do if d.id == c.folder_id {want = d.root_dir; break}
			if want == "" do return fail("unknown folder id"), false
		}
		if want == "" do return fail("cwd is empty"), false
		if caller.hub || caller.kind == .UI && project_by_cwd(want) == nil {
			// what the user typed, here or at another machine's window (machine_route.odin): it must be a
			// folder (a project without one is not listed, so a typo would seem to do nothing), and nothing
			// here is relative to this core's own working directory
			at, why := hub_folder(want)
			if why != "" do return fail(why), false
			want = at
		} else if !filepath.is_abs(want) {
			wd, err := os.get_working_directory(context.temp_allocator)
			if err != nil do return fail("cwd must be an absolute path"), false
			want, _ = filepath.join({wd, want}, context.temp_allocator)
		}
		want, _ = filepath.clean(want, context.temp_allocator)
		// pi runs in the real folder (its cwd, and so its store dir, has no
		// symlinks): the project, its pins and hidden entry use that path too
		want = real_path(want)
		if c := chats_project(); c != nil && c.cwd == want do return fail("that folder is where chats run: they are in the Chats section"), false
		if why := account_holding_why(want); why != "" do return fail(why), false
		p := project_by_cwd(want)
		if p == nil {
			cwd := strings.clone(want)
			inject_at(&state.projects, 0, Project{id = new_id(), cwd = cwd, label = short_label(cwd), added = time.now(), missing = !os.exists(cwd), repo = is_repo_root(cwd)}) // label may be cwd itself
			p = &state.projects[0]
		}
		workspace_reconcile(p)
		p.by_hand = true // a top-level row (project_tidy.odin)
		list_remove(&state.sidebar.hidden_projects, p.cwd) // adding it again shows it
		if i := forgotten_index(p.cwd); i >= 0 { 	// and lists it while its folder is missing (project_tidy.odin)
			forgotten_project_free(state.settings.forgotten_projects[i])
			ordered_remove(&state.settings.forgotten_projects, i)
		}
		if !caller.hub do select_project(p^) // a hub's: its window selects its mirror; this machine's own window keeps its selection
		return {ok = true, created_id = p.id}, true
	case Select_Project:
		p := find_project(c.project_id)
		if p == nil do return fail("no such project"), false
		if p.group == .Chats do return fail(CHATS_NOT_A_PROJECT), false
		if p.machine != 0 { 	// another machine's: its core lists its sessions (machines.odin)
			machine_select_project(p^)
			return {ok = true}, true
		}
		select_project(p^)
		return {ok = true}, true
	case Rename_Project:
		p := find_project(c.project_id)
		if p == nil do return fail("no such project"), false
		if p.group == .Chats do return fail(CHATS_NOT_A_PROJECT), false
		p.name = strings.clone(strings.trim_space(c.name))
		return {ok = true}, true
	case Open_Session_Cmd:
		p := find_project(c.project_id)
		if p == nil do return fail("no such project"), false
		if c.pi_session_id == "" do return fail("pi_session_id is empty"), false
		for &s in state.open_sessions {
			if s.home do continue
			if s.pi_session_id == c.pi_session_id && (s.cwd == p.cwd || s.project_id == p.id) {
				focus_session(s.id, caller, reveal = true)
				restart_if_dead(&s, caller.kind == .UI) // its pi (or the Claude tab it shows) exited: starts again, same tab and session (dead_tab.odin)
				return {ok = true, created_id = s.id}, true
			}
		}
		// a pi session's file first: a Claude id never stands for a pi session
		path := find_session_file(p^, c.pi_session_id)
		if path != "" do return open_new_session(p^, c.pi_session_id, path, caller = caller)
		// a Claude session of this project's (its row in the left column; claude.odin): resumed in a
		// Claude-only session, or its tab focused (a dead one starts again in place)
		if rec, _ := agent_record(c.pi_session_id); rec != nil && rec.project == p.cwd {
			rr, ch := claude_apply(Claude_Resume{claude_session_id = c.pi_session_id}, caller, request_id)
			if rr.ok do if s, _, _ := find_tab(rr.created_id); s != nil do rr.created_id = s.id
			return rr, ch
		}
		// a Claude Code transcript found on disk for this project (claude_disk.odin): resumed under
		// its account, by its path; created_id = the session
		if f, ok := claude_disk_lookup(p, c.pi_session_id); ok do return claude_disk_resume(p, f, caller)
		return fail("no such session in this project"), false
	case New_Chat:
		p := find_project(c.project_id)
		if p == nil do return fail("no such project"), false
		// pi's flags (harness_flags.odin): the user's own, then the defaults at the user's start
		if len(c.args) > 0 && caller.kind != .UI && caller.kind != .Script && caller.kind != .Internal do return fail("only the user sets pi's flags"), false
		if e := pi_args_check(c.args); e != "" do return fail(e), false
		return open_new_session(p^, new_uuid(), "", extra = c.args, caller = caller)
	case Worktree_Session:
		p := find_project(c.project_id)
		at, err := wt_session_check(p, c.path, listed = true)
		if err != "" do return fail(err), false
		if at == fs_real(p.cwd) do return open_new_session(p^, new_uuid(), "", caller = caller)
		// kept with the project's sessions (its store), running in the checkout
		return open_new_session(p^, new_uuid(), "", cwd = at, session_dir = p.dir != "" ? p.dir : pi_store_dir(p.cwd), caller = caller)
	case Focus_Session:
		if c.session == 0 do return fail("no such session"), false
		s, err := caller_target_session(caller, c.session)
		if s == nil do return fail(err), false
		focus_session(c.session, caller, reveal = true)
		if c.reopen do restart_if_dead(s, caller.kind == .UI)
		return {ok = true}, true
	case Show_No_Session:
		if state.home != 0 && state.current_session == state.home && !caller_is_user(caller) do return fail(HOME_CALLER_REFUSED), false
		revealed := caller.kind == .UI && (viewport_mac_files().standalone || ui_focus_widget(state.focus_widget) == "atlas" || state.layout.left_tab != .Sessions)
		if revealed {
			viewport_mac_files().standalone = false
			if ui_focus_widget(state.focus_widget) == "atlas" do state.focus_widget = ""
			state.layout.left_tab = .Sessions
		}
		if state.current_session == 0 do return {ok = true}, revealed
		state.shown_before, state.current_session = state.current_session, 0
		mirror_sync(find_session(state.shown_before))
		sync_home_open()
		return {ok = true}, true
	case Next_Needing_You:
		s, tab := next_needing_target(c.back, hub = caller_from_hub(caller), allow_home = home_caller_allowed(caller))
		if s == nil || tab == nil {
			if caller.kind == .UI do window_toast("Nothing needs you")
			return {ok = true}, false
		}
		data := fmt.tprintf(`{{"session":%d,"tab_id":%d}}`, s.id, tab.id)
		if s.machine == 0 { 	// as focus_tab
			session_show_tab(s, tab.id)
			focus_session(s.id, caller, reveal = true)
			return {ok = true, data = data}, true
		}
		// another machine's: as a click on its row, then on its tab (machine_route.odin: the
		// session is focused here and there; the tab, on that machine, and its answer is this one's)
		if r := run_command(Focus_Session{session = s.id}, caller); !r.ok do return r, false
		if session_focused_id(s) == tab.id do return {ok = true, data = data}, false
		r := run_command(Focus_Tab{tab_id = tab.id}, caller, request_id) // pending: its finished has this request's id
		if r.ok do r.data = data
		return r, false
	case Close_Session:
		s := find_session(c.session)
		if s == nil do return fail("no such session"), false
		if s.home do return fail("Home cannot be closed"), false
		if owns_session(caller, s.id) do return fail("a caller cannot close its own session"), false
		// comments not sent to its pi yet: the user picks (close prompt), others say what to do
		if cr, go_on, cch := comments_close_check(s, 0, c.comments, caller); !go_on do return cr, cch
		busy := tabs_need_confirm(s.tabs[:])
		if busy || c.ask || c.confirm != "" {
			what := busy ? "close session %q in %s? Its processes are still running." : "close session %q in %s?"
			gr, go_on, ch := confirm_gate(cmd, .Tab_Close, caller, c.confirm, fmt.tprintf(what, summary_title(s), session_project_name(s)))
			if !go_on do return gr, ch
		}
		close_session(s.id, caller, caller.kind == .UI ? "user" : "closed")
		return {ok = true}, true
	case Restart_Session:
		return restart_session_apply(cmd, c, caller)
	case New_Shell_Tab:
		if c.session == 0 do return fail("no such session"), false
		s, serr := caller_target_session(caller, c.session)
		if s == nil do return fail(serr), false
		cwd := s.cwd
		if c.cwd != "" {
			p, _, err := fs_check(c.cwd, caller, allow_root = true)
			if err != "" && wt_known_checkout(fs_abs(c.cwd, caller)) do p, err = fs_real(fs_abs(c.cwd, caller)), "" // a worktree of a project
			if err != "" do return fail(err), false
			if path_kind(p) != .Dir do return fail("not a folder"), false
			cwd = p
		}
		if c.pane != 0 && tree_pane(&s.session_tree, c.pane) == nil do return fail("no such pane in this session"), false
		id, err := shell_tab_start(s, cwd, c.pane)
		if err != "" do return fail(err), false
		session_show_tab(s, id)
		if focus_session(s.id, caller) do reveal_tab_set(s, false, caller)
		return {ok = true, created_id = id}, true
	case Close_Tab:
		s, tab, i := find_tab(c.tab_id)
		if tab == nil do return fail("no such tab"), false
		if i == 0 && s.agent != .Files do return fail(s.agent == .Claude ? "a Claude session's main tab cannot be closed: close the session" : "a session's pi tab cannot be closed"), false
		if tab.pinned do return fail("a pinned tab cannot be closed"), false
		// (an app tab in its own session: app_close, a session's agents closing what they opened)
		_, is_app := tab.kind.(App_Tab)
		if owns_tab(caller, c.tab_id) && !(is_app && c.tab_id != caller.tab_id) do return fail("a caller cannot close its own tab"), false
		// comments made on it, not sent yet: the user picks send or drop in the close prompt, others say
		if cr, go_on, cch := comments_close_check(s, tab.id, c.comments, caller); !go_on do return cr, cch
		if close_needs_confirm(tab^) || c.confirm != "" {
			why := "Its process is still running."
			if _, is_ed := tab.kind.(Editor_Tab); is_ed do why = "Its unsaved changes will be lost."
			gr, go_on, ch := confirm_gate(cmd, .Tab_Close, caller, c.confirm, fmt.tprintf("close %q in %s? %s", tab.title, session_where(s), why))
			if !go_on do return gr, ch
		}
		comments_close_act(s, tab.id, c.comments) // send or drop them (the close is going ahead)
		peer_mail_on_tab_gone(tab.id)
		tab_free_peer_notices(tab)
		delete(tab.peer_notices)
		agent_tab_gone(tab) // a Claude tab's held texts; its history entry is used now
		// (no Open Fix Session text to drop: a Fix Session's tab is its session's main pi tab, refused above)
		tab_free_kind(tab)
		drop_term(tab.id)
		forget_confirmations_for(tab.id)
		socket_forget_tab(tab.id)
		events_forget_tab(tab.id)
		tab_clear_panels(tab)
		delete(tab.panels)
		tab_clear_action_items(tab)
		delete(tab.action_items)
		prog_summary_free(&tab.prog)
		shown := session_tab_shown(s, c.tab_id)
		pane_tab_gone(s, c.tab_id) // its pane's next tab takes over (panes.odin)
		ordered_remove(&s.tabs, i)
		if files_session_close_if_empty(s.id, caller) do return {ok = true}, true // a Files session's last tab: the session goes (files_session.odin)
		if shown && s.id == state.current_session do status_seen(s) // the tab that shows now is seen (agent_status.odin)
		return {ok = true}, true
	case Focus_Tab:
		s, tab, _, terr := caller_target_tab(caller, c.tab_id)
		if tab == nil do return fail(terr), false
		ide := ide_tab(s, tab.kind)
		session_show_tab(s, tab.id) // and its pane gets the keyboard
		if focus_session(s.id, caller) && caller.kind != .Internal do reveal_tab_set(s, ide, caller)
		return {ok = true}, true
	case Copy_Selection:
		_, tab, _ := find_tab(c.tab_id)
		// another machine's terminal: the window's copy too (relayed, machine_route.odin)
		if tab == nil || (term_of(tab.id) == nil && !(tab.machine != 0 && tab.has_term)) do return fail("no such terminal tab"), false
		// the selection is the window's copy's (term_view.odin): it copies it (no window: none)
		if !window_copy_selection(tab.id) do return fail("nothing selected"), false
		return {ok = true}, false // side effect only
	case Send_Text:
		s, tab, _ := find_tab(c.tab_id)
		if owns_tab(caller, c.tab_id) do return fail("a caller cannot act on its own tab"), false
		t := tab != nil ? term_of(tab.id) : nil
		if t == nil do return fail("no such terminal tab"), false
		FG_BUSY :: "a program is running in this tab; control callers type only at a shell prompt"
		FG_UNKNOWN :: "this tab's state is not known yet (the session holder has not answered); try again in a moment"
		// a held terminal whose holder checks input itself: the check is the write (below)
		guarded := false
		if caller.kind == .Control {
			// keystrokes into pi bypass its prompt handling; and a session
			// whose pi waits for the user is the user's to answer
			if _, is_pi := tab.kind.(Pi_Tab); is_pi do return fail("send prompts to a pi tab with pi_prompt, not send_text"), false
			if _, is_cl := tab.kind.(Agent_Tab); is_cl do return fail("send prompts to a Claude tab with claude_prompt, not send_text"), false
			if pt := session_pi_tab(s); pt != nil && pt.waiting do return fail("pi in this session is waiting for the user"), false
			// only at a shell prompt: never into whatever runs there (ssh, sudo, rm -i, a pi)
			guarded = t.pty.held != 0 && t.pty.pid > 0 && !t.pty.command && holder_guards_input()
			if !guarded do switch pty_foreground(&t.pty) {
			case .Idle:
			case .Busy:    return fail(FG_BUSY), false
			case .Unknown: return fail(FG_UNKNOWN), false
			}
		}
		if tab.status != .Running do return fail("the tab's process has exited"), false
		// a Codex composer: only the user's own paste goes in as it is (codex.odin), decided here on
		// the core's own state right before writing. generated only ever adds the check (anyone
		// may set it; leaving it out exempts only the user's own UI paste): claiming it gains nothing
		// (an Antigravity tab: only the user's own drop, codex_paste_refusal's drop)
		if c.generated || caller.kind != .UI || caller.hub do if why := codex_paste_refusal(tab, c.text, drop = c.generated && caller.kind == .UI && !caller.hub); why != "" do return fail(why), false
		// into a shell from anyone but the user's own paste: a trailing newline runs the line
		_, is_shell := tab.kind.(Shell_Tab)
		submit := is_shell && caller.kind != .UI
		if !guarded {
			if s != nil && len(c.text) > 0 && memory_is_local_user(caller) {
				peer_pi_on_ui_input(s, caller)
			}
			term_paste(t, c.text, submit)
			return {ok = true}, false // the child's screen changes, not State
		}
		if !t.running || len(c.text) == 0 do return {ok = true}, false // as term_paste
		// a bound on the one frame: it is written from the main thread, which a large one could
		// block for the socket's timeout on a holder that does not read
		data := term_paste_bytes(t, c.text, submit)
		if len(data) > HOLDER_GUARD_MAX do return fail("text too long for a shell prompt: a control caller sends at most 64 KB"), false
		switch holder_input_if_idle(t.pty.held, data) {
		case .Written:
			term_scroll_to_bottom(t)
		case .Busy:    return fail(FG_BUSY), false
		case .Gone:    return fail("the tab's process has exited"), false
		case .Unknown: return fail(FG_UNKNOWN), false
		}
		return {ok = true}, false
	case Set_Focus:
		if c.widget != "" && !is_widget(c.widget) do return fail("no such widget"), false
		if state.focus_widget == "agent_input" && caller.kind == .Control do return fail("the agent's terminal has the keyboard"), false
		if c.widget == "agent_input" && caller.kind != .UI && caller.kind != .Internal do return fail("only the user moves the keyboard into the agent's terminal"), false
		if c.widget == "agent_input" && !state.home_open do return fail("the agent's drawer is shut"), false
		// the overlays that take the user's keys (Space/Enter run settings) open for the user only
		if (ui_focus_widget(c.widget) != c.widget || c.widget == "palette" || settings_focus(c.widget) || c.widget == "settings_page" || c.widget == "project_search" || c.widget == "shortcuts" || c.widget == "notifications" || c.widget == "setup" || c.widget == "job_sheet" || c.widget == "edit_ui" || c.widget == "picker" || c.widget == "inspector" || c.widget == "fleet" || c.widget == "usage" || c.widget == "atlas" || c.widget == "dry_dock") && caller.kind != .UI && caller.kind != .Internal do return fail("only the user opens the palette, settings, shortcuts, notifications and setup"), false
		// the Settings page (ui_settings_page.odin) is this window's: never another machine's core viewing this one
		if c.widget == "settings_page" && caller_from_hub(caller) do return fail("only the user at this Mac opens Settings"), false
		if c.widget == "project_search" && caller_from_hub(caller) do return fail("only the user at this Mac opens project search"), false
		// the job sheet is modal: it closes by its own Save / Cancel (job_sheet)
		if caller.kind == .UI && !caller_from_web(caller) && !caller_from_hub(caller) && window_job_sheet_open() && c.widget != "job_sheet" {
			// Save / Cancel releases the palette target before the next window.facts.
			if state.focus_widget != "jobs:new" || c.widget != "" do return fail("the job sheet is open (save or cancel it first)"), false
		}
		if c.widget == "job_sheet" && !window_job_sheet_open() do return fail("the job sheet opens with job_sheet"), false
		// an install or update runs on the setup sheet: only the user moves away from it (harness_install.odin)
		// an install or update runs on the setup sheet: modal until it ends, for every caller (its terminal and ⌃C stay reachable)
		if harness_run_holds_sheet() && c.widget != "setup" do return fail("an install is running on the setup sheet: wait for it, or ⌃C in its terminal"), false
		if c.widget == state.focus_widget do return {ok = true}, false
		if c.widget == "setup" do setup_begin() // the first-run sheet (folders.odin)
		state.focus_widget = strings.clone(c.widget)
		if c.widget == "sidebar_filter" || c.widget == "rename_project" || c.widget == "rename_session" do state.layout.left_open = true // its field must show
		if c.widget == "jobs:new" do state.layout.left_tab = .Jobs
		if ui_focus_widget(c.widget) == "atlas" || c.widget == "sidebar_filter" || c.widget == "rename_project" || c.widget == "rename_session" do state.layout.left_tab = .Sessions
		if strings.has_prefix(c.widget, "files") {
			state.layout.left_open = true
			if state.layout.left_tab == .Sessions do state.layout.left_tab = .Files // the Settings tab is a tree too
		}
		mirror_sync(cur())
		return {ok = true}, true
	case Focus_Take:
		if c.widget == state.focus_widget do return {ok = true}, false
		focus_taken_free()
		state.focus_widget = strings.clone(c.widget)
		focus_taken = state.focus_widget
		return {ok = true}, true
	case Focus_Release:
		if c.widget == "" || state.focus_widget != c.widget do return {ok = true}, false
		focus_taken_free()
		state.focus_widget = ""
		return {ok = true}, true
	case Set_Last_Harness:
		if state.settings.last_harness == c.harness do return {ok = true}, false
		state.settings.last_harness = c.harness
		return {ok = true}, true
	case Set_Layout:
		l := &state.layout
		if w, ok := c.left_width.?; ok do l.left_width = clamp(w, LEFT_MIN, LEFT_MAX)
		if w, ok := c.right_width.?; ok do l.right_width = clamp(w, RIGHT_MIN, RIGHT_MAX)
		if o, ok := c.left_open.?; ok do l.left_open = o
		if o, ok := c.right_open.?; ok do l.right_open = o
		if w, ok := c.drawer_width.?; ok do l.drawer_width = clamp(w, DRAWER_WIDTH_MIN, DRAWER_WIDTH_MAX)
		if p, ok := c.drawer_pinned.?; ok do l.drawer_pinned = p
		return {ok = true}, true
	case Set_Panel:
		if c.panel == "" do return fail("panel is empty"), false
		l := &state.layout
		at := -1
		for p, i in l.panels do if p == c.panel do at = i
		if c.open && at < 0 do append(&l.panels, strings.clone(c.panel))
		if !c.open && at >= 0 do ordered_remove(&l.panels, at)
		if c.open do l.right_open = true
		return {ok = true}, true
	case Cancel_Confirmation:
		if c.id != 0 && (c.token != "" || caller.kind != .UI || caller_from_hub(caller)) do return fail("only the user cancels by id"), false
		for p, i in state.pending_confirmations {
			if c.id != 0 && p.id == c.id || c.token != "" && p.token == c.token {
				if caller_from_web(caller) && confirmation_mac_only(p.command) do break
				if caller.hub && confirmation_mac_only(p.command, hub = true) do break
				pending_confirmation_remove(i)
				return {ok = true}, true
			}
		}
		return fail("unknown confirmation token"), false
	case Rescan:
		if scan_thread != nil do return fail("a rescan is already running"), false
		claude_accounts_refresh() // Claude Code's config folders again, then each one's projects/ (claude_disk.odin)
		agy_accounts_refresh() // and agy's profiles (agy_accounts.odin)
		claude_scan_prepare()
		scan_thread = thread.create_and_start_with_poly_data(request_id, scan_worker)
		rescan_at = time.tick_now()
		return {ok = true, pending = true}, false
	case Refresh_Shell_Env:
		if !login_env.gui {
			msg := "Deckhand was started from a terminal: its tabs use that terminal's environment (start it again there to pick up profile changes)"
			window_toast(msg, err = true)
			return fail(msg), false
		}
		if !login_env_refresh_start(request_id, timeout = login_env_refresh_timeout) do return fail("a refresh is already running"), false
		window_toast("Reading your shell environment…")
		return {ok = true, pending = true}, false
	case Refresh_Shell_Env_Done:
		login_env_refresh_done(c.ok, c.env)
		claude_recheck() // Claude Code may be on the new PATH (claude.odin)
		codex_recheck() // and Codex (codex.odin)
		pi_recheck() // and pi (harness.odin)
		claude_accounts_refresh() // and CLAUDE_CONFIG_DIR may name another default (claude_accounts.odin)
		agy_accounts_refresh() // and ~/.gemini, agy's default profile (agy_accounts.odin)
		harness_checklist_forget() // the coding agents checklist looks again when it next shows (harness_manifest.odin)
		ui_control_plane_input_moved({.Harnesses}) // the control plane's harness rows, now (even with no checklist yet)
		err := ""
		if c.ok {
			window_toast("Shell environment refreshed: new tabs use it; open tabs keep theirs")
		} else {
			err = "your login shell gave no environment in time (4 s): new tabs keep the current one"
			window_toast(fmt.tprintf("Refresh shell environment: %s", err), err = true)
		}
		emit_event(Finished_Event{request_id = c.request_id, result = {ok = c.ok, error = err}})
		return {ok = true}, false
	case Rescan_Done:
		thread.join(scan_thread)
		thread.destroy(scan_thread)
		scan_thread = nil
		apply_scan(c.scan)
		emit_event(Finished_Event{request_id = c.request_id, result = {ok = true}})
		if claude_rescan_again {
			claude_rescan_again = false
			run_command(Rescan{}, {kind = .Internal})
		}
		return {ok = true}, true
	case Quit:
		if window_job_sheet_holds_quit() do return fail("the job sheet has changes: discard them first (Cancel or Esc), then quit"), true
		// keep_sessions: what the session holder keeps running is not stopped, so not asked about
		keeps := !c.stop_sessions && holder_keeps_sessions()
		unsaved, known := window_unsaved_files() // not known (no window to ask): asked, never taken as none
		// the services this quit stops (services_at_quit): named, and asked about even with no session running
		services := c.stop_sessions || !state.settings.keep_sessions ? quit_services_note() : ""
		if quit_would_stop(keeps) || !known || (keeps && unsaved > 0) || services != "" {
			what := "quit Deckhand? Running sessions will be stopped."
			if unsaved > 0 do what = fmt.tprintf("quit Deckhand? Running sessions will be stopped, and %d file%s with unsaved changes will be lost.", unsaved, unsaved == 1 ? "" : "s")
			else if !known do what = fmt.tprintf("%s %s", what, unsaved_files_note(unsaved, known))
			if keeps || c.stop_sessions {
				what = keeps ? "quit Deckhand? Sessions the session holder keeps run on; others will be stopped." : "quit Deckhand and stop all sessions? Every session, including those kept running, will be stopped."
				if note := unsaved_files_note(unsaved, known); note != "" do what = fmt.tprintf("%s %s", what, note)
			}
			if services != "" do what = fmt.tprintf("%s %s", what, services)
			gr, go_on, ch := confirm_gate(cmd, .App_Quit, caller, c.confirm, what)
			if !go_on do return gr, ch
		}
		app_stop_sessions = c.stop_sessions
		if platform.quit != nil do platform.quit()
		return {ok = true}, false
	case Get_State:
		// a pi tab sees only its own session (PROTOCOL.md §2)
		if caller.kind == .Panel do return {ok = true, data = session_state_json(caller.tab_id)}, false
		return {ok = true, data = state_json(hub = caller.hub)}, false
	case List_Commands:
		return {ok = true, data = list_commands_json(caller)}, false
	case Describe:
		spec := command_spec(c.command)
		if spec == nil || !caller_may_list(caller, spec^) do return fail(fmt.tprintf("unknown command %q", c.command)), false
		return {ok = true, data = describe_command_json(spec^)}, false
	case Set_Home:
		// the drawer and the keyboard are the user's: the agent cannot hide
		// itself, other agents cannot hide it either
		if !home_caller_allowed(caller, allow_control_open = c.open) do return fail("only the user shows or hides the agent's drawer"), false
		if !c.open do return {ok = true}, home_leave(caller)
		ht, sr := home_start(caller)
		if ht == nil do return sr, false
		focus_session(state.home, caller, reveal = true)
		if hs := home_session(); hs != nil && session_tab_shown(hs, ht.id) do state.agent.unread = 0
		if state.focus_widget == "agent_input" do state.focus_widget = ""
		if ht.status != .Running do return {ok = false, error = "could not start the agent's pi", created_id = ht.id}, true
		return {ok = true, created_id = ht.id}, true
	case Start_Home:
		// the drawer and the keyboard stay as they are (a phone starts Atlas for itself)
		running := home_tab() != nil && home_tab().status == .Running
		ht, sr := home_start(caller)
		if ht == nil do return sr, false
		if ht.status != .Running do return {ok = false, error = "could not start the agent's pi", created_id = ht.id}, true
		return {ok = true, created_id = ht.id}, !running
	case Set_Pinned:
		key, is_project, err := sidebar_target(c.cwd, c.project_id, c.pi_session_id, !c.pinned)
		if err != "" do return fail(err), false
		list := is_project ? &state.sidebar.pinned_projects : &state.sidebar.pinned_sessions
		at := list_index(list[:], key)
		if !c.pinned do return {ok = true}, list_remove(list, key)
		to, has := c.index.?
		if at >= 0 {
			if !has do return {ok = true}, false
			to = clamp(to, 0, len(list) - 1)
			if to == at do return {ok = true}, false
			k := list[at]
			ordered_remove(list, at)
			inject_at(list, to, k)
			return {ok = true}, true
		}
		if !sidebar_make_room(list, is_project) do return fail(fmt.tprintf("too many pinned items (max %d)", SIDEBAR_LIST_MAX)), false
		inject_at(list, has ? clamp(to, 0, len(list)) : len(list), strings.clone(key))
		return {ok = true}, true
	case Set_Hidden:
		key, is_project, err := sidebar_target(c.cwd, c.project_id, c.pi_session_id, !c.hidden)
		if err != "" do return fail(err), false
		list := is_project ? &state.sidebar.hidden_projects : &state.sidebar.hidden_sessions
		if !c.hidden do return {ok = true}, list_remove(list, key)
		if list_index(list[:], key) >= 0 do return {ok = true}, false
		if !sidebar_make_room(list, is_project) do return fail(fmt.tprintf("too many hidden items (max %d)", SIDEBAR_LIST_MAX)), false
		append(list, strings.clone(key))
		return {ok = true}, true
	case Set_Sort:
		if state.sidebar.sort[c.section] == c.by do return {ok = true}, false
		state.sidebar.sort[c.section] = c.by
		return {ok = true}, true
	case Set_Sidebar_Folded:
		if state.sidebar.folded[c.section] == c.folded do return {ok = true}, false
		state.sidebar.folded[c.section] = c.folded
		return {ok = true}, true
	case Set_Sidebar_View:
		if state.sidebar.view == c.view do return {ok = true}, false
		state.sidebar.view = c.view
		return {ok = true}, true
	case Set_Row_Expanded:
		if !strings.has_prefix(c.path, "/") do return fail("path must be absolute"), false
		list := &state.sidebar.expanded
		if !c.expanded do return {ok = true}, list_remove(list, c.path)
		if list_index(list[:], c.path) >= 0 do return {ok = true}, false
		if len(list) >= SIDEBAR_LIST_MAX {
			delete(list[0])
			ordered_remove(list, 0)
		}
		append(list, strings.clone(c.path))
		return {ok = true}, true
	case Set_Filter:
		sb := &state.sidebar
		ch := false
		if text, ok := c.text.?; ok {
			text = cut_utf8(one_line(text, context.temp_allocator), FILTER_MAX)
			if text != sb.filter {
				delete(sb.filter)
				sb.filter = strings.clone(text)
				ch = true
			}
		}
		set :: proc(field: ^bool, v: Maybe(bool), ch: ^bool) {
			if b, ok := v.?; ok && b != field^ {
				field^ = b
				ch^ = true
			}
		}
		set(&sb.only_running, c.running, &ch)
		set(&sb.only_waiting, c.waiting, &ch)
		set(&sb.only_pinned, c.pinned, &ch)
		set(&sb.show_hidden, c.show_hidden, &ch)
		return {ok = true}, ch
	case Reveal_Path:
		path, err := sidebar_path(c.project_id, c.pi_session_id)
		if err != "" do return fail(err), false
		window_reveal(path)
		return {ok = true}, false // side effect only
	case Session_Info:
		return session_info_apply(c, caller)
	case Search_Chats:
		return search_chats_apply(c, caller, request_id), false
	case Memory_Note:
		return memory_note_apply(c, caller)
	case Memory_Timeline:
		return memory_timeline_apply(c, caller)
	case Memory_Nap:
		return memory_nap_apply(c, caller)
	case Memory_Forget_Block:
		return memory_forget_block_apply(c, caller)
	case Memory_Search:
		return memory_search_apply(c, caller)
	case Memory_Open:
		return memory_open_apply(c, caller)
	case Memory_Sessions:
		return memory_sessions_apply(c, caller)
	case Memory_Read_Session:
		return memory_read_session_apply(c, caller, request_id)
	case Memory_Query:
		return memory_query_apply(c, caller, request_id)
	case Memory_Describe:
		return memory_describe_apply(c, caller)
	case Memory_Rebuild:
		return memory_rebuild_apply(c, caller, request_id)
	case Set_Memory_Fts_Retention:
		return apply_set_memory_fts_retention(c)
	case Memory_Write:
		return memory_write_apply(c, caller)
	case Remember:
		return remember_apply(c, caller)
	case Memory_Loaded:
		return memory_loaded_apply(c, caller)
	case Memory_List:
		return memory_list_apply(c, caller)
	case Memory_Curate:
		return memory_curate_apply(c, caller)
	case Skill_List:
		return skill_list_apply(c, caller)
	case Skill_Write:
		return skill_write_apply(c, caller)
	case Skill_Lint:
		return skill_lint_apply(c, caller)
	case Skill_Graduate:
		return skill_graduate_apply(c, caller)
	case Skill_Verify:
		return skill_verify_apply(c, caller)
	case Skill_Record_Use:
		return skill_record_use_apply(c, caller)
	case Memory_Recall:
		return memory_recall_apply(c, caller)
	case Set_Atlas_Learns:
		if state.settings.atlas_learns == c.on do return {ok = true}, false
		state.settings.atlas_learns = c.on
		return {ok = true}, true
	case Set_Prompt_Recall:
		return apply_set_prompt_recall(c)
	case Set_Project_Memory_Link:
		return apply_set_project_memory_link(c)
	case Ledger_List:
		return apply_ledger_list(c, caller)
	case Ledger_Check:
		return apply_ledger_check(c)
	case Ledger_Record:
		return apply_ledger_record(c)
	case Ledger_Undo:
		return apply_ledger_undo(c, caller)
	case Set_Permission_Level:
		return apply_set_permission_level(c)
	case Set_Safety_Dial:
		return apply_set_safety_dial(c)
	case Set_Mods_Enabled:
		return apply_set_mods_enabled(c)
	case Set_Mods_Paused:
		return apply_set_mods_paused(c, caller)
	case Atlas_Overview:
		return atlas_overview_apply(c, caller)
	case Instructions_Get:
		return instructions_get_apply(c, caller)
	case Instructions_Set:
		return instructions_set_apply(c, caller)
	case Instructions_Adopt:
		return instructions_adopt_apply(c, caller)
	case Adoption_List:
		return adoption_list_apply(c, caller)
	case Adoption_Restore:
		return adoption_restore_apply(c, caller)
	case Subagent_Profiles_Get:
		return subagent_profiles_get_apply(c, caller)
	case Subagent_Profile_Set:
		return subagent_profile_set_apply(c, caller)
	case Subagent_Profile_Create:
		return subagent_profile_create_apply(c, caller)
	case Subagent_Profile_Clone:
		return subagent_profile_clone_apply(c, caller)
	case Subagent_Profile_Delete:
		return subagent_profile_delete_apply(c, caller)
	case Subagent_Adopt:
		return subagent_adopt_apply(c, caller)
	case Subagents_Adopt_All:
		return subagents_adopt_all_apply(c, caller)
	case Skills_Inventory:
		return skills_inventory_apply(c, caller)
	case Skill_Set_Scope:
		return skill_set_scope_apply(c, caller)
	case Skill_Trust_Assets:
		return skill_trust_assets_apply(c, caller)
	case Skill_Adopt:
		return skill_adopt_apply(c, caller)
	case Skills_Adopt_All:
		return skills_adopt_all_apply(c, caller)
	case Skills_Trust_All:
		return skills_trust_all_apply(c, caller)
	case Skill_Remove:
		return skill_remove_apply(c, caller)
	case Skill_Purge:
		return skill_purge_apply(c, caller)
	case Adoption_Purge:
		return adoption_purge_apply(c, caller)
	case Subagent_Profile_Archive:
		return subagent_profile_archive_apply(c, caller)
	case Subagent_Profile_Purge:
		return subagent_profile_purge_apply(c, caller)
	case Harness_Capabilities:
		return harness_capabilities_apply(c)
	case Catalog_List:
		return catalog_list_apply(c, caller)
	case Catalog_Set_Activation:
		return catalog_change_apply([]Catalog_Set_Activation{c}, caller, false)
	case Catalog_Set_Activations:
		return catalog_set_activations_apply(c, caller)
	case Catalog_Set_Policy:
		return catalog_set_policy_apply(c, caller)
	case Prompt_Create:
		return prompt_create_apply(c, caller)
	case Instruction_Plan:
		return instruction_plan_apply_cmd(c, caller)
	case Setup_Template_Save:
		return setup_template_save_apply(c, caller)
	case Setup_Template_Apply:
		return setup_template_apply_apply(c, caller)
	case Setup_Template_Sync:
		return setup_template_sync_apply(c, caller)
	case Setup_Template_Unlink:
		return setup_template_unlink_apply(c, caller)
	case Dry_Dock_Create, Dry_Dock_List, Dry_Dock_Add_Resource, Dry_Dock_Remove_Resource, Dry_Dock_Recipe_Save, Dry_Dock_Recipe_Delete:
		return dry_dock_apply(cmd, caller)
	case Grant_Create:
		return apply_grant_create(c, caller)
	case Grant_List:
		return apply_grant_list(c, caller)
	case Grant_Pause:
		return apply_grant_set(c.id, .Pause, caller)
	case Grant_Resume:
		return apply_grant_set(c.id, .Resume, caller)
	case Grant_Revoke:
		return apply_grant_set(c.id, .Revoke, caller)
	case Grant_Narrow:
		return apply_grant_narrow(c, caller)
	case Grant_Undo_Group:
		return apply_grant_undo_group(c, caller)
	case Rejection_List:
		return rejection_list_apply(c, caller)
	case Rejection_Restore:
		return rejection_restore_apply(c, caller)
	case Proposal_List:
		return proposal_list_apply(c, caller)
	case Proposal_Approve:
		return proposal_approve_apply(c, caller)
	case Proposal_Dismiss:
		return proposal_dismiss_apply(c, caller)
	case Mod_List:
		return apply_mod_list(c)
	case Mod_Check:
		return apply_mod_check(c)
	case Mod_Reload:
		return apply_mod_reload(c)
	case Mod_Propose:
		return apply_mod_propose(c, caller)
	case Mod_Approve:
		return apply_mod_approve(c)
	case Mod_Disable:
		return apply_mod_disable(c)
	case Mod_Revert:
		return apply_mod_revert(c)
	case Mod_Register_Action:
		return apply_mod_register_action(c, caller)
	case Mod_Report_Error:
		return apply_mod_report_error(c, caller)
	case Mod_UI_Prompt:
		return apply_mod_ui_prompt(c, caller, request_id)
	case Mod_UI_Prompt_Reply:
		return apply_mod_ui_prompt_reply(c)
	case Restart_Without_Mods:
		return apply_restart_without_mods()
	case Set_Page_Detail:
		return apply_set_page_detail(c)
	case Mod_Open:
		return apply_mod_open(c, caller, request_id)
	case Service_List:
		return apply_service_list(c)
	case Service_Logs:
		return apply_service_logs(c)
	case Service_Start_Cmd:
		return apply_service_run(c.id, .Start)
	case Service_Stop:
		return apply_service_run(c.id, .Stop)
	case Service_Restart_Cmd:
		return apply_service_run(c.id, .Restart)
	case Service_Save:
		return apply_service_save(c, caller)
	case Service_Delete:
		return apply_service_delete(c)
	case Mod_Exec:
		return apply_mod_exec(c, caller)
	case Mod_Exec_Status:
		return apply_mod_exec_status(c, caller)
	case Mod_Exec_Cancel:
		return apply_mod_exec_cancel(c, caller)
	case Harness_Overlay_List:
		return apply_harness_overlay_list(c)
	case Harness_Overlay_Set:
		return apply_harness_overlay_set(c, caller)
	case Harness_Overlay_Approve:
		return apply_harness_overlay_approve(c)
	case Harness_Overlay_Remove:
		return apply_harness_overlay_remove(c, caller)
	case Job_Sheet:
		if caller_from_web(caller) || caller_from_hub(caller) do return fail("no local job sheet"), false
		res, opened := window_job_sheet(c, caller)
		if res.ok && c.open && state.layout.left_tab != .All_Jobs do files_apply(Set_Left_Tab{tab = .Jobs}, caller)
		return res, opened
	case Copy_Path:
		path, err := sidebar_path(c.project_id, c.pi_session_id)
		if err != "" do return fail(err), false
		window_clipboard_set(path)
		return {ok = true}, false
	case Restore_Sidebar:
		sb := &state.sidebar
		lists := [4]^[dynamic]string{&sb.pinned_projects, &sb.pinned_sessions, &sb.hidden_projects, &sb.hidden_sessions}
		from := [4][]string{c.pinned_projects, c.pinned_sessions, c.hidden_projects, c.hidden_sessions}
		for l, i in lists {
			for x in l do delete(x)
			clear(l)
			for v in from[i] {
				if v == "" || len(l) >= SIDEBAR_LIST_MAX || list_index(l[:], v) >= 0 do continue
				if i % 2 == 0 && !strings.has_prefix(v, "/") do continue // project cwds are absolute
				append(l, strings.clone(v))
			}
		}
		return {ok = true}, true
	case Set_Claude_Default_Flags:
		agent_tab_harness_check(c.harness)
		spec := harness_spec(agent_tab_harness(c.harness))
		on, warning := spec.permission_default, spec.permission_notice
		if on == nil do return fail(warning), false
		if on^ == c.skip_permissions do return {ok = true}, false
		// on: the user confirms first, with the warning (a saved setting coming back does not ask)
		if c.skip_permissions && caller.kind != .Internal {
			gr, go_on, ch := confirm_gate(cmd, .Settings_Write, caller, c.confirm, warning, force_ask = true)
			if !go_on do return gr, ch
		}
		on^ = c.skip_permissions
		settings_gen += 1 // the Settings tab's row
		return {ok = true}, true
	case Set_Harness_Model:
		return harness_model_apply(c)
	case Set_Project_Harness:
		return project_harness_apply(c, caller)
	case Reset_Project_Harnesses:
		return project_harness_reset()
	case Set_Harness_Flags:
		return harness_flags_apply(c) // harness_flags.odin
	case Set_Agent_Name:
		name := strings.clone(cut_utf8(strings.trim_space(one_line(c.name, context.temp_allocator)), AGENT_NAME_MAX))
		if name == state.settings.agent_name {
			delete(name)
			return {ok = true}, false
		}
		delete(state.settings.agent_name)
		state.settings.agent_name = name
		return {ok = true}, true
	case Set_Agent_Model:
		model := strings.trim_space(c.model)
		if model != "" && !agent_model_valid(model) do return fail(`model must be "provider/id" (optionally ":thinking")`), false
		if model == state.settings.agent_model do return {ok = true}, false
		delete(state.settings.agent_model)
		state.settings.agent_model = strings.clone(model)
		return {ok = true}, true // Atlas uses it from its next start
	case Agent_Model_Picker:
		// Atlas shows with Chat active and keyboard focus on its terminal, then pi's
		// model selector opens there (once pi is up, if it is just starting)
		if harness_run_holds_sheet() do return fail("an install is running on the setup sheet: wait for it, or ⌃C in its terminal"), false
		r := run_command(Set_Home{open = true}, caller)
		if !r.ok do return r, true
		hs := home_session()
		ht := home_tab()
		if hs != nil && ht != nil {
			session_show_tab(hs, ht.id)
			state.agent.unread = 0
			status_seen(hs)
		}
		if (caller.kind == .UI || caller.kind == .Internal) && !harness_run_holds_sheet() do state.focus_widget = ""
		if ht == nil || ht.status != .Running do return fail("the agent's pi is not running"), true
		// Ctrl+L would land in pi's open dialog
		if ht.waiting do return fail(fmt.tprintf("%s is waiting for you", agent_name())), true
		if ht.agent != .Unknown {
			if !agent_open_model_picker() do return fail("the agent's pi is not running"), true
			return {ok = true}, true
		}
		// pi is starting: the selector opens at its first status, if it comes
		// soon (no desk-bridge: it never does)
		if time.tick_since(agent_started) > PICKER_WAIT {
			agent_picker = {}
			return fail(fmt.tprintf("%s's pi reports no status (Deckhand's pi integration did not connect): press Ctrl+L in its terminal", agent_name())), true
		}
		agent_picker = {tab = ht.id, deadline = time.tick_add(agent_started, PICKER_WAIT)}
		return {ok = true}, true
	case Set_Notify:
		if state.settings.notify_off == !c.on do return {ok = true}, false
		state.settings.notify_off = !c.on
		return {ok = true}, true
	case Set_Tidy_Projects:
		if state.settings.tidy_off == !c.on do return {ok = true}, false
		state.settings.tidy_off = !c.on
		return {ok = true}, true // projects_tidy runs after (run_command)
	case Projects_Forget_Missing:
		return projects_forget_missing(c.cwds) // projects_tidy runs after (run_command)
	case Copy_Control_Token:
		if !socket_running() do return fail("Deckhand's control socket is not running"), false
		// onto this Mac's own window's clipboard only: no token minted for a hub, a browser or no window
		if !window_link_is_window() do return fail("only Deckhand's window on this Mac copies a control token"), false
		// multi-use (each `deckhand --ctl` says hello with it anew), so the clipboard is the risk:
		// marked concealed and transient, and cleared after CONTROL_TOKEN_CLIP_TTL if still there
		tok := socket_mint_token({kind = .Control}, context.temp_allocator)
		// with the old names too, for scripts that read them (env_names.odin)
		exports := fmt.tprintf("export DECKHAND_SOCKET='%s' DECKHAND_TOKEN='%s' PI_DESK_SOCKET='%s' PI_DESK_TOKEN='%s'\n", socket_path(), tok, socket_path(), tok)
		// the window marks it (or, with no concealed pasteboard, puts it there plainly: nothing to clear)
		if count, ok := window_clipboard_secret(exports); ok {
			control_token_clip = {count = count, deadline = time.tick_add(time.tick_now(), CONTROL_TOKEN_CLIP_TTL)}
		}
		window_toast("Control token copied: paste it into a terminal within a minute (then it leaves the clipboard), then use deckhand --ctl (it works until you quit Deckhand)")
		return {ok = true}, false // side effect only: the token is on the clipboard, nowhere else
	case Set_Keep_Sessions:
		// the user's choice (only the user may run it; the restore runs it for a saved choice)
		if state.settings.keep_sessions == c.on && state.settings.keep_sessions_chosen do return {ok = true}, false
		state.settings.keep_sessions, state.settings.keep_sessions_chosen = c.on, true
		return {ok = true}, true
	case Set_Web_Access, Set_Web_Listen, Web_Pair, Web_Devices, Web_Revoke: return web_apply(cmd, caller) // web.odin
	case Set_Remote_Machines: // Settings › Machines over SSH (machines.odin)
		if state.settings.remote_machines == c.on do return {ok = true}, false
		state.settings.remote_machines = c.on
		return {ok = true}, true
	case Set_Machines_Reachable: // Settings › Machines › Allow other machines to connect (the hub door, window_sock.odin)
		if state.settings.machines_reachable == c.on do return {ok = true}, false
		// on: the user confirms first, with the warning (a saved setting coming back does not ask)
		if c.on && caller.kind != .Internal {
			gr, go_on, ch := confirm_gate(cmd, .Settings_Write, caller, c.confirm, MACHINES_REACH_QUESTION, force_ask = true)
			if !go_on do return gr, ch
		}
		state.settings.machines_reachable = c.on
		return {ok = true}, true
	case Machine_Add:     return machine_add_apply(c), false // the machines section changes itself (machines_publish)
	case Machine_Remove:  return machine_remove_apply(c, caller)
	case Machine_Rename:  return machine_rename_apply(c), false
	case Machine_Connect: return machine_connect_apply(c), false
	case Machine_Login:   return machine_login_apply(c, caller)
	case Machine_Open_Page: return machine_open_page_apply(c, caller, request_id)
	case Machine_Install: return machine_install_apply(c, caller), false // its job changes the machines section itself
	case Machine_Linger:  return machine_linger_apply(c, caller), false
	case Pi_Handoff:      return pi_handoff_apply(c, caller, request_id), false
	case Pi_Handoff_Part: return pi_handoff_part_apply(c, caller)
	case Holder_Replace:
		return holder_replace(c.stop), true
	case Holder_Restart:
		holder_restart_start()
		return {ok = true}, false
	case Holder_Recover:
		r := holder_recover(c.stop)
		if !r.ok {
			log_ln("Deckhand: session holder: Restart session holder:", r.error)
			window_toast(fmt.tprintf("Restart session holder: %s", r.error), err = true) // the bar's click has no other answer
		}
		return r, true
	case Core_Handover:
		// never a browser's; another machine's only to current (its Update's): previous sticks, a
		// quiet downgrade (core_handover.odin)
		if caller_from_web(caller) || (caller_from_hub(caller) && c.to != CORE_CURRENT) do return fail("not allowed for this caller"), false
		return core_handover_start(c.to), false
	case Claude_Typed:
		_, tab, _ := find_tab(c.tab_id)
		claude_note_typed(tab)
		return {ok = true}, false
	case Claude_Status_Dismiss:
		_, tab, _ := find_tab(c.tab_id)
		if tab == nil do return {ok = true}, false
		claude_status_dismiss(tab)
		return {ok = true}, true
	case App_Socket:
		return app_socket_apply(c), false
	case Harness_Install:
		return harness_install_apply(c), false
	case Fs_Changed:
		core_note_fs_events(c.paths, c.flags)
		return {ok = true}, false
	case Set_Separate_Core:
		if state.settings.separate_core == c.on do return {ok = true}, false
		state.settings.separate_core = c.on
		window_toast(c.on ? "Sessions run in a background core from the next launch: quit Deckhand and open it again" : "Sessions run in Deckhand itself from the next launch: Quit Deckhand and Stop All Sessions, then open it again")
		return {ok = true}, true
	case Set_Confirm_Policy:
		if c.caller == .None || c.caller == .UI || c.caller == .Internal || c.caller == .Tab_Host || c.caller == .Mod do return fail("ui, internal, tab_host and mod callers have fixed policies"), false
		state.settings.confirm[c.caller][c.class] = c.mode
		return {ok = true}, true
	case Set_Close_Confirm:
		state.settings.confirm_close[c.tab_kind] = c.rule
		return {ok = true}, true
	case Set_Terminal_Text_Size:
		if c.pt != 0 && (c.pt < TERM_TEXT_MIN || c.pt > TERM_TEXT_MAX) do return fail(fmt.tprintf("pt must be 0 (the look's) or %d-%d", TERM_TEXT_MIN, TERM_TEXT_MAX)), false
		pt := c.pt == TYPE_CODE_PX ? 0 : c.pt
		if state.settings.term_text_pt == pt do return {ok = true}, false
		state.settings.term_text_pt = pt // the frame loop opens the fonts again (main.odin)
		return {ok = true}, true
	case Set_Theme:
		if state.settings.theme == c.name do return {ok = true}, false
		state.settings.theme = c.name
		for _, t in terms do term_apply_theme(t)
		return {ok = true}, true
	case Set_Appearance:
		if state.settings.appearance == c.mode do return {ok = true}, false
		was := theme_is_light()
		state.settings.appearance = c.mode
		window_set_appearance(c.mode)
		if theme_is_light() != was do for _, t in terms do term_apply_theme(t)
		return {ok = true}, true
	case System_Appearance:
		if state.system_light == c.light do return {ok = true}, false
		was := theme_is_light()
		state.system_light = c.light
		if theme_is_light() != was do for _, t in terms do term_apply_theme(t)
		return {ok = true}, true
	case Set_Reduce_Motion:
		if state.settings.reduce_motion == c.on do return {ok = true}, false
		state.settings.reduce_motion = c.on
		return {ok = true}, true
	case Set_Dim_Panes:
		if state.settings.dim_panes_off == !c.on do return {ok = true}, false
		state.settings.dim_panes_off = !c.on
		return {ok = true}, true
	case Set_Text_Size:
		// the frame applies it (main.odin: fonts_apply when it changed)
		if state.settings.text_size == c.size do return {ok = true}, false
		state.settings.text_size = c.size
		return {ok = true}, true
	case Tab_Exited:
		ts, tab, _ := find_tab(c.tab_id)
		if tab == nil || tab.status == .Exited do return {ok = true}, false
		notify_tab_exited(ts, tab, c.exit) // the bell (notify.odin)
		if ts.home {
			if _, is_pi := tab.kind.(Pi_Tab); is_pi do home_fork_exited(ts, tab) // a fork pi did not write: back to the old session (home.odin)
		}
		tab.status = .Exited
		catalog_note_applied("", "", "", tab.id)
		tab.exit = c.exit // shown by its bar and tooltips (dead_tab.odin); logged with this command
		if agent_picker.tab == tab.id do agent_picker = {}
		agent_pending_drop(tab.id) // Send to Atlas text waiting for it (session_info.odin)
		tab_clear_panels(tab) // nobody publishes them any more
		tab_clear_action_items(tab)
		forget_confirmations_for(tab.id) // nothing left to confirm
		// its token dies with the process; one that runs on in a lost holder keeps it (and what it
		// was started as) for when that holder is back (holder_recover)
		if tab_held_away(tab) == 0 do socket_forget_tab(tab.id)
		if _, is_pi := tab.kind.(Pi_Tab); is_pi do comments_pi_exited(ts) // pending comments wait for the next pi
		agent_tab_gone(tab) // a Claude tab: what it held goes
		// claude (or codex) not found (the tab's command exits 127): look for it again before the next start
		if ct, is_cl := tab.kind.(Agent_Tab); is_cl && c.exit.known && c.exit.code == 127 {
			if harness_is_codex(ct.harness) do codex_recheck()
			else do claude_recheck()
		}
		if _, is_pi := tab.kind.(Pi_Tab); is_pi && c.exit.known && c.exit.code == 127 do pi_recheck()
		peer_mail_on_tab_gone(tab.id)
		peer_pi_on_tab_exited(ts, tab, c.exit)
		job_handoff_on_tab_exited(tab.id) // a job's prompt waiting for this pi fails (jobs_handoff.odin)
		emit_event(Tab_Exited_Event{
			session_id    = ts.id,
			tab_id        = tab.id,
			kind          = tab_kind_name(tab.kind),
			harness       = event_tab_harness(tab^),
			has_exit_code = c.exit.known && c.exit.signal == 0,
			exit_code     = c.exit.code,
			signal        = c.exit.known ? c.exit.signal : 0,
			ts            = time.now(),
		})
		return {ok = true}, true
	case Pi_Restart:
		s, tab := pi_tab(c.tab_id)
		if tab == nil do return fail("no such pi tab"), false
		if tab.status == .Running do return fail("pi is running in this tab (pi_reload restarts a running one)"), false
		if tab_held_away(tab) != 0 do return fail("this session still runs in the session holder, which isn't answering: quit and reopen Deckhand to get it back"), false
		if tab.status == .Not_Started do return fail("pi has not started in this tab yet: it starts when its session is shown"), false
		if reload_step_is(tab, true) || restart_waiting(tab.id) do return fail("this tab is restarting"), false
		if s.missing do return fail("its session file or folder no longer exists"), false
		return pi_tab_restart(s, tab, c.pick_model), true
	case Pi_Session_Update:
		s, tab := pi_tab(c.tab_id)
		if tab == nil do return fail("no such pi tab"), false
		if c.pi_session_id == "" do return fail("pi_session_id is empty"), false
		for o in state.open_sessions do if o.id != s.id && o.pi_session_id == c.pi_session_id do return fail("this pi session is open in another tab"), false
		prev_sid := strings.clone(s.pi_session_id, context.temp_allocator)
		delete(s.pi_session_id)
		delete(s.session_file)
		s.pi_session_id = strings.clone(c.pi_session_id)
		s.session_file = strings.clone(c.session_file)
		delete(s.title)
		s.title, s.title_size = "", -1
		s.checked = {} // read the new file at once
		refresh_listing(s)
		comments_bridge_hello(s) // a new connection holds no comments: send them again
		if prev_sid != "" && prev_sid != c.pi_session_id {
			peer_mail_on_session_changed(tab.id, c.pi_session_id)
		} else {
			peer_mail_bind_session(tab.id, c.pi_session_id)
			peer_mail_on_pi_reconnect(tab.id)
		}
		peer_pi_on_owner_session_update(s, tab)
		return {ok = true}, true
	case Pi_Status_Update:
		ps, tab := pi_tab(c.tab_id)
		if tab == nil do return fail("no such pi tab"), false
		// unknown: only Deckhand itself, when the tab's last bridge connection is gone
		if c.agent == .Unknown && caller.kind != .Internal do return fail("agent must be idle, working or error"), false
		// a turn ended: a new chat's file exists now, list it
		if c.agent == .Idle && tab.agent != .Idle {
			refresh_listing(ps)
			persist_file_appeared(ps) // saved without its file: saved again now that it is there
		}
		if ps.home {
			agent_status_changed(tab.agent, tab.waiting, c.agent, c.waiting)
			if c.agent != .Unknown {
				// pi is up: a model selector asked for while it started opens
				// now, unless a dialog would take the key or it waited too long
				picker := false
				if agent_picker.tab == tab.id {
					in_time := time.tick_diff(time.tick_now(), agent_picker.deadline) > 0
					agent_picker = {}
					if in_time && !c.waiting {
						agent_open_model_picker()
						picker = true
					}
				}
				agent_pending_status(tab.id, c.waiting, picker) // Send to Atlas while it started (session_info.odin)
				// it runs: the model it started with took (pi exits at once on
				// an unknown one, so a failed --model is passed again next start)
				if agent_model_starting != state.home_model {
					delete(state.home_model)
					state.home_model = strings.clone(agent_model_starting)
				}
			}
		}
		notify_pi_status(ps, tab, c.agent, c.waiting, c.question) // the bell (notify.odin)
		status_bridge_report(ps, tab, c.agent) // unseen, and when (agent_status.odin)
		was := tab.agent
		was_waiting := tab.waiting
		tab.agent = c.agent
		tab.waiting = c.waiting
		tab.question = c.question
		for b in tab.blockers do delete(b)
		clear(&tab.blockers)
		for b in c.blockers do append(&tab.blockers, strings.clone(b))
		reload_status_changed(tab) // a reload or restart waiting for idle goes now (reload.odin)
		pi_tab_model_set(tab, c) // its model, for the tab's tooltip
		// unknown = the last bridge connection is gone: its panels go too
		// (the bridge publishes them again after it reconnects)
		if c.agent == .Unknown {
			tab_clear_panels(tab)
			tab_clear_action_items(tab)
		}
		comments_bridge_status(ps, was, c.agent) // pending comments: the bridge went away, or is back
		// Semantic events: prompt.submitted when a turn starts from idle (or carries an explicit
		// prompt_title), never on bridge reconnect (.Unknown -> .Working) or error retry alone;
		// turn.finished when a working turn ends or pauses for input.
		if (was == .Idle && c.agent == .Working) || (c.agent == .Working && c.prompt_title != "") {
			emit_event(Prompt_Submitted_Event{
				session_id = ps.id,
				tab_id     = tab.id,
				harness    = "pi",
				title      = prompt_preview(c.prompt_title),
				ts         = time.now(),
			})
		} else if was == .Working && c.agent == .Idle {
			emit_event(Turn_Finished_Event{
				session_id = ps.id,
				tab_id     = tab.id,
				harness    = "pi",
				status     = "idle",
				question   = c.question,
				ts         = time.now(),
			})
		} else if was == .Working && c.agent == .Error {
			emit_event(Turn_Finished_Event{
				session_id = ps.id,
				tab_id     = tab.id,
				harness    = "pi",
				status     = "error",
				question   = c.question,
				ts         = time.now(),
			})
		} else if was == .Working && !was_waiting && c.waiting {
			emit_event(Turn_Finished_Event{
				session_id = ps.id,
				tab_id     = tab.id,
				harness    = "pi",
				status     = "waiting",
				question   = c.question,
				ts         = time.now(),
			})
		}
		peer_pi_on_status(ps, tab, was, was_waiting)
		peer_mail_on_pi_status(ps, tab)
		job_handoff_on_status(ps, tab) // a job handed this session off: its prompt, once pi is up (jobs_handoff.odin)
		return {ok = true}, true
	case Panel_Set:
		_, tab := pi_tab(c.tab_id)
		if tab == nil do return fail("no such pi tab"), false
		if tab.status != .Running do return fail("the tab's process has exited"), false
		id := one_line(c.panel, context.temp_allocator)
		if r, bad := check_panel_id(id); bad do return r, false
		at := -1
		used := 0 // rows of the tab's other panels
		for p, i in tab.panels {
			if p.id == id do at = i
			else do used += len(p.rows)
		}
		if at < 0 && len(tab.panels) >= PANELS_MAX do return fail(fmt.tprintf("too many panels (max %d)", PANELS_MAX)), false
		p := Panel{id = strings.clone(id), title = strings.clone(cut_utf8(one_line(c.title, context.temp_allocator), PANEL_TITLE_MAX))}
		base := c.rows
		prior_more := 0
		if len(base) > 0 {
			if m, ok := panel_more_count(base[len(base) - 1]); ok {
				prior_more = m
				base = base[:len(base) - 1]
			}
		}
		n := clamp(PANEL_ROWS_MAX - used, 0, len(base))
		panel_rows_sanitize(base[:n], &p.rows)
		if more := prior_more + (len(base) - n); more > 0 do append(&p.rows, Panel_Row{text = fmt.aprintf("+%d more", more), tone = .Muted})
		if at >= 0 {
			panel_free(&tab.panels[at])
			tab.panels[at] = p
		} else do append(&tab.panels, p)
		panel_action_prune_panel(tab.id, id, p.rows[:])
		return {ok = true}, true
	case Panel_Remove:
		_, tab := pi_tab(c.tab_id)
		if tab == nil do return fail("no such pi tab"), false
		id := one_line(c.panel, context.temp_allocator)
		if r, bad := check_panel_id(id); bad do return r, false
		for &p, i in tab.panels {
			if p.id != id do continue
			panel_free(&p)
			ordered_remove(&tab.panels, i)
			panel_action_prune_panel(tab.id, id, nil)
			return {ok = true}, true
		}
		panel_action_prune_panel(tab.id, id, nil)
		return {ok = true}, false // already gone
	case Action_Items_Set:
		return action_items_set_apply(c, caller)
	case Action_Item_Answer:
		return action_item_answer_apply(c, caller, request_id)
	case Panel_Action:
		return panel_action_apply(c, caller, request_id)
	case Set_Panel_Collapsed:
		id := one_line(c.panel, context.temp_allocator)
		if r, bad := check_panel_id(id); bad do return r, false
		l := &state.layout
		at := -1
		for p, i in l.collapsed do if p == id do at = i
		if c.collapsed == (at >= 0) do return {ok = true}, false
		if c.collapsed {
			if len(l.collapsed) >= COLLAPSED_MAX { 	// forget the oldest
				delete(l.collapsed[0])
				ordered_remove(&l.collapsed, 0)
			}
			append(&l.collapsed, strings.clone(id))
		} else {
			delete(l.collapsed[at])
			ordered_remove(&l.collapsed, at)
		}
		return {ok = true}, true
	case Pi_Prompt:
		s, tab := pi_tab(c.tab_id)
		if r, bad := bridge_target(tab, caller); bad do return r, false
		if tab.waiting do return fail("pi is waiting for the user"), false
		if err := prompt_images_check(c.images); err != "" do return fail(err), false
		if !pi_prompt_send(c.tab_id, request_id, cmd) do return fail("no bridge connected for this tab"), false
		if s != nil && memory_is_local_user(caller) {
			peer_pi_on_ui_input(s, caller)
		}
		return {ok = true, pending = true}, false
	case Pi_Reload:
		rs, tab := pi_tab(c.tab_id)
		if rs != nil && rs.home && agent_picker.tab == c.tab_id do agent_picker = {} // pi starts over
		if r, bad := bridge_target(tab, caller); bad do return r, false
		what := rs != nil && rs.home ? fmt.tprintf("restart %s? Its pi reloads (prompt, settings, extensions); the session stays.", agent_name()) : fmt.tprintf("reload pi in %s?", session_where(rs))
		what = strings.concatenate({what, reload_blockers_note(tab)}, context.temp_allocator)
		gr, go_on, ch := confirm_gate(cmd, .Session_Restart, caller, c.confirm, what)
		if !go_on do return gr, ch
		if !socket_bridge_send(c.tab_id, request_id, cmd) do return fail("no bridge connected for this tab"), ch
		reload_sent(tab, request_id) // hot reload's bookkeeping (reload.odin)
		return {ok = true, pending = true}, true
	case Pi_Rename:
		return pi_rename_apply(c, caller, request_id) // through the tab's bridge (pi_rename.odin)
	case Pi_Wait_Idle:
		_, tab := pi_tab(c.tab_id)
		if r, bad := bridge_target(tab, caller); bad do return r, false
		if !socket_bridge_send(c.tab_id, request_id, cmd) do return fail("no bridge connected for this tab"), false
		return {ok = true, pending = true}, false
	case Bridge_Done:
		if peer_mail_on_bridge_done(c) do return {ok = true}, false
		if peer_pi_on_bridge_done(c) do return {ok = true}, false
		reload_bridge_done(c) // a reload of the hot-reload bar finished (reload.odin)
		sent := comments_bridge_done(c.request_id, c.ok) // Send now's pi.prompt (comments.odin)
		renamed := pi_rename_bridge_done(c.request_id, c.ok) // pi_rename.odin: update title cache & lists now
		result := Result{ok = c.ok, error = c.error}
		panel_focused := panel_action_bridge_done(c, &result) // panel_action.odin: focus show_file tab opened for this request
		emit_event(Finished_Event{request_id = c.request_id, result = result})
		return {ok = true}, sent || renamed || panel_focused
	case Open_File, Editor_State, Save_File, Goto_Line, Reload_File, Keep_Buffer, Diff_File, Set_Wrap, List_Dir, Create_File, Create_Dir, Rename_Path, Delete_Path, Reveal_In_Finder, Keep_Tab, Git_Head_Done, Git_Status_Done, File_List_Done, Fs_Copy, Fs_Copy_Done, Restore_Path, Find_Files:
		return tab_host_apply(cmd, caller, request_id) // editor: the window hosts it (tabhost_route.odin)
	case Doc_Open, Doc_Edit, Doc_Save, Doc_Reload, Doc_Keep, Doc_Compare, Doc_Undo, Doc_Redo, Doc_Close, Doc_Recover:
		return doc_apply(cmd, caller) // the core's documents (doc_service.odin)
	case Forget_Workspace:
		f := viewport_mac_files()
		if list_index(f.recent_folders[:], c.path) < 0 do return fail("Not a recent folder"), false
		if f.standalone && f.recent_folders[0] == c.path do f.standalone = false
		forget_workspace(c.path, clear_tree = true)
		return {ok = true}, true
	case Open_Workspace:
		return open_workspace(c, caller, request_id)
	case Set_Left_Tab, Files_Expand, Files_Collapse_All, Files_Reveal, Set_Files_Filter, Set_Files_Hide_Ignored:
		return files_apply(cmd, caller)
	case List_Worktrees, Files_Set_Root, Worktree_Cleanup, Worktree_Cleanup_Done, Worktrees_Done:
		return worktrees_apply(cmd, caller, request_id)
	case Changes_Select, Explorer_Page, Search_Project:
		return viewer_apply(cmd, caller), false // what this viewer looks at: never saved, no version (view_stream.odin)
	case Changes_Open, Changes_List, Changes_Stage, Changes_Unstage, Changes_Stage_Hunk, Changes_Discard, Changes_Commit, Changes_Scan_Done, Changes_Diff_Done, Changes_Op_Done:
		return changes_apply(cmd, caller, request_id)
	case Markdown_Open, Markdown_Set_View, Markdown_Scroll, Markdown_Follow:
		return tab_host_apply(cmd, caller, request_id) // Markdown
	case Show_File:
		return show_file_apply(c, caller)
	case Split_Pane, Close_Pane, Focus_Pane, Move_Tab, Set_Split, Equalize_Panes, Zoom_Pane:
		return panes_apply(cmd, caller) // panes_commands.odin
	case Terminal_Link:
		return tab_host_apply(cmd, caller, request_id) // a browser tab or the default browser (term_links.odin)
	case New_App_Tab, App_Restart, App_Close, App_Declared, App_Input, App_Events, App_Call, App_Call_Done, App_Update, App_Screenshot, App_Inspect:
		return tab_host_apply(cmd, caller, request_id) // app tabs
	case New_Claude_Tab, New_Claude_Session, Claude_Rename, Claude_Resume, Claude_Session_Report, Claude_Turn_Report, Claude_Comments, Claude_Attached, Claude_Prompt, Claude_Held_Op, Claude_Deliver, Claude_Restore_History:
		return claude_apply(cmd, caller, request_id) // claude.odin
	case Add_Claude_Account, Rename_Claude_Account, Remove_Claude_Account, Set_Claude_Account_Default:
		r, ch := claude_account_apply(cmd, caller) // claude_accounts.odin
		if ch {
			claude_accounts_refresh()
			claude_disk_rescan()
			// an added account's projects (scan_projects: on the Rescan worker)
			// (one running: once more after it, so every account added at once is scanned)
			if a, is := cmd.(Add_Claude_Account); is && harness_is_claude(a.harness) && caller.kind == .UI { // a Codex home holds no projects
				if scan_thread == nil do run_command(Rescan{}, {kind = .Internal})
				else do claude_rescan_again = true
			}
		}
		return r, ch
	case Add_Antigravity_Account, Rename_Antigravity_Account, Remove_Antigravity_Account, Set_Antigravity_Account_Default:
		return agy_account_apply(cmd, caller) // agy_accounts.odin: accounts.json, under its lock
	case Claude_Restart, Claude_Todos, Claude_Task, Claude_Subagent, Claude_Background:
		return claude_extra_apply(cmd, caller, request_id) // claude_panels.odin
	case Claude_Model_Report:
		return claude_rows_apply(cmd, caller) // claude_rows.odin
	case Claude_Wait_Idle:
		return claude_wait_apply(c, caller, request_id) // claude_wait.odin
	case Claude_Wait_Tick:
		return claude_wait_tick_apply()
	case Comment_Add, Inspect_Comment, Comment_Edit, Comment_Delete, Comment_Resolve, Comments_Clear, Comments_Send_Now, Comments_Ask_Cancel, Pi_Attached:
		return comments_apply(cmd, caller, request_id)
	case Browser_Open, Browser_Navigate, Browser_Back, Browser_Forward, Browser_Reload, Browser_Stop, Browser_Update, Browser_Popup_Open:
		return tab_host_apply(cmd, caller, request_id) // browser tabs
	case Browser_Zoom, Browser_Find, Browser_Find_Close, Browser_Dialog, Browser_Permission, Browser_Popup, Browser_Edit, Browser_Devtools, Browser_External, Browser_Download:
		return tab_host_apply(cmd, caller, request_id)
	case Browser_Tabs, Browser_Read, Browser_Screenshot, Browser_Page_Wait, Browser_Console, Browser_Network, Browser_Comments, Browser_Agent_Stop:
		return tab_host_apply(cmd, caller, request_id)
	case Browser_Click, Browser_Type, Browser_Press, Browser_Scroll, Browser_Select, Browser_Hover, Browser_Upload, Browser_Upload_Answer, Browser_Agent_Take_Over:
		return tab_host_apply(cmd, caller, request_id)
	case Request_Cancel:
		if peer_mail_on_cancel(c.request_id) do return {ok = true}, false
		if peer_pi_on_cancel(c.request_id) do return {ok = true}, false
		return tab_host_apply(cmd, caller, request_id)
	case Pi_Tab_Open:
		return peer_pi_open_apply(c, caller)
	case Pi_Tab_Status:
		return peer_pi_status_apply(c, caller)
	case Pi_Tab_Send:
		return peer_pi_send_apply(c, caller, request_id)
	case Pi_Tab_Close:
		return peer_pi_close_apply(c, caller)
	case Peer_List, Peer_Send, Peer_Ask, Peer_Wait, Peer_Reply, Peer_Cancel, Peer_Pending, Peer_Read, Peer_Approve, Peer_Drop, Peer_Set_Mute:
		return peer_mail_apply(cmd, caller, request_id)
	case Notifications_List, Notifications_Mark_Read, Notifications_Clear, Notify_Post, Set_Bell:
		return notify_apply(cmd, caller)
	case Program_Status, Set_Unread:
		return status_apply(cmd, caller)
	case Refresh_Usage, Usage_Done, Usage_Pi_Done:
		return usage_apply(cmd, caller)
	case Claude_Usage_Report:
		return usage_claude_report_apply(c)
	case Set_Claude_Usage:
		return usage_claude_set(c)
	case Mark_All_Read:
		return mark_all_read_apply(caller, request_id)
	case Update_Check, Update_Skip, Update_Later, Update_Download, Update_Install, Set_Update_Check, Update_Env, Update_Tick, Update_Checked, Update_Prepared:
		return update_apply(cmd, caller)
	case Install_Agy, Agy_Install_Step, Agy_Install_Done:
		return agy_install_apply(cmd, caller) // agy_install.odin
	case Set_Home_Dir, Set_Folder, Setup_Sheet:
		return folders_apply(cmd, caller)
	case Mod_Command:
		return mod_command_apply(c, caller)
	case Mod_Action:
		return mod_action_apply(c, caller)
	case Mod_Panel_Set:
		return mod_panel_set_apply(c, caller)
	case Mod_Panel_Remove:
		return mod_panel_remove_apply(c, caller)
	case Mod_Panel_Action:
		return mod_panel_action_apply(c, caller)
	case Bar_Set:
		return bar_set_apply(c, caller)
	case Bar_Remove:
		return bar_remove_apply(c, caller)
	case Mod_Style_Set:
		return mod_style_set_apply(c, caller)
	case Mod_Style_Clear:
		return mod_style_clear_apply(c, caller)
	case Set_Mod_Allow_Hide_Rows:
		return set_mod_allow_hide_rows_apply(c)
	case Job_List, Job_Runs, Job_Run_Report, Job_Follow_Up, Job_Run_Now, Job_Stop, Jobs_Pause, Jobs_Resume, Job_Create, Job_Save, Job_Mark_Read, Job_Set_Enabled, Job_Delete, Job_Owner_Reassign, Job_Open, Set_Pi_Path, Set_Job_Limits, Jobs_Sync, Jobs_Tick, Job_Run_Done, Jobs_Env:
		return jobs_apply(cmd, caller)
	case Pi_Reload_All, Pi_Restart_Updated, Pi_Reload_Later, Reload_Watch, Reload_Kick:
		return reload_apply(cmd, caller, request_id)
	case Set_Pi_Extension:
		return pi_integration_apply(cmd, caller)
	case Claude_Restart_Changed, Claude_Reload_Later, Claude_Reload_Watch, Claude_Reload_Kick, Claude_Restart_Anyway:
		return claude_reload_apply(cmd, caller, request_id)
	case Restore_Session:
		if c.home {
			if state.home != 0 do return fail("Home is already there"), false
			if c.pi_session_id == "" do return fail("pi_session_id is empty"), false
			if home_root == "" do return fail("Home is not available (no data dir)"), false
			s := Open_Session{id = new_id(), pi_session_id = strings.clone(c.pi_session_id), session_dir = home_dir(), cwd = home_cwd(), home = true, restored = true}
			append(&s.tabs, Tab{id = new_id(), kind = Pi_Tab{}, title = "Chat", status = .Not_Started, held = c.pi_held, pinned = true})
			home_ensure_pinned_tabs(&s)
			s.active_tab = s.tabs[0].id
			restore_tabs(&s, c.tabs, c.layout, c.pi_pane, c.pi_active, c.ide_layout)
			if tree_active(&s.session_tree) == 0 do session_show_tab(&s, s.tabs[0].id)
			append(&state.open_sessions, s)
			state.home = s.id
			sync_home_open()
			emit_session_opened(&state.open_sessions[len(state.open_sessions) - 1])
			return {ok = true, created_id = s.id}, true
		}
		p := find_project(c.project_id)
		if p == nil do return fail("no such project"), false
		if c.pi_session_id == "" do return fail("pi_session_id is empty"), false
		for s in state.open_sessions do if !s.home && s.pi_session_id == c.pi_session_id do return fail("this session is already open"), false
		if c.agent == .Claude do return claude_restore_session(p, c)
		path := find_session_file(p^, c.pi_session_id, c.session_dir)
		cwd := p.cwd
		if c.cwd != "" && c.cwd != p.cwd {
			// a session in a worktree: there again while it is a checkout of the project's repository
			if at, err := wt_session_check(p, c.cwd, listed = false); err == "" do cwd = at
		}
		// saved before pi wrote its file (no pi there, persist.odin): not gone for that, and saved
		// again only as one opened this run is (while it has a live tab, or once pi writes it)
		unwritten := c.no_file && path == ""
		s := Open_Session {
			pi_session_id = strings.clone(c.pi_session_id),
			session_dir   = strings.clone(c.session_dir),
			session_file  = strings.clone(path),
			project_id    = p.id,
			cwd           = strings.clone(cwd),
			missing       = (path == "" && !unwritten) || !os.exists(cwd),
			restored      = !unwritten,
		}
		append(&s.tabs, Tab{id = new_id(), kind = Pi_Tab{}, title = "pi", status = .Not_Started, held = c.pi_held})
		s.id = new_id()
		restore_tabs(&s, c.tabs, c.layout, c.pi_pane, c.pi_active, c.ide_layout)
		if tree_active(&s.session_tree) == 0 do session_show_tab(&s, s.tabs[0].id)
		append(&state.open_sessions, s)
		emit_session_opened(&state.open_sessions[len(state.open_sessions) - 1])
		return {ok = true, created_id = s.id}, true
	}
	return fail("unknown command"), false
}

// The saved tabs of a restored session, after what it has (Restore_Session), not started; then
// its saved panes (layout: restore_panes, panes_restore.odin), the tabs it had already (the pi
// tab) in pane `pi_pane`. Tabs that do not come back (restore_tab) leave their panes' places.
restore_tabs :: proc(s: ^Open_Session, tabs: []Restore_Tab, layout: Restore_Layout = {}, pi_pane: Maybe(int) = nil, pi_active := false, ide_layout: Restore_Layout = {}) {
	session_panes_init(s) // one pane (a Claude-only session's: empty until its main tab)
	places := make([dynamic]Restore_Place, context.temp_allocator)
	for t, i in s.tabs {
		if i == 0 {
			append(&places, Restore_Place{tab = t.id, pane = pi_pane.? or_else -1, active = pi_active})
		} else {
			append(&places, Restore_Place{tab = t.id, pane = -1, active = false})
		}
	}
	for rt in tabs {
		if rt.kind == .Atlas_View {
			for t in s.tabs {
				if av, ok := t.kind.(Atlas_View_Tab); ok && av.view == rt.atlas_view {
					for &pl in places do if pl.tab == t.id {
						pl.pane = rt.pane.? or_else -1
						pl.active = rt.pane_active
						break
					}
					if rt.active do session_show_tab(s, t.id)
					break
				}
			}
			continue
		}
		added := restore_tab(s, rt)
		if added == 0 do continue
		if rt.held != 0 do for &t in s.tabs do if t.id == added do t.held = rt.held // terminal tabs only (holder_adopt_all)
		append(&places, Restore_Place{tab = added, pane = rt.pane.? or_else -1, active = rt.pane_active})
		if rt.active do session_show_tab(s, added)
	}
	restore_panes(s, &s.session_tree, layout, places[:])
	restore_panes(s, &s.ide, ide_layout, places[:])
}

// One saved tab back into s (its focused pane), not started; its id, 0 when it does not come
// back (a file that is not a regular one, a bad URL or Claude session, an unknown kind).
@(private = "file")
restore_tab :: proc(s: ^Open_Session, rt: Restore_Tab) -> u64 {
	if rt.kind == .Editor {
		// rt.cwd is the file's path; it opens when the session starts.
		// Not a regular file now (a FIFO, a device): left out
		if !regular_or_missing(rt.cwd) do return 0
		return pane_add_tab(s, Tab{id = new_id(), kind = Editor_Tab{path = strings.clone(rt.cwd)}, title = strings.clone(filepath.base(rt.cwd)), status = .Not_Started}).id
	}
	if rt.kind == .Markdown {
		if !regular_or_missing(rt.cwd) do return 0
		return pane_add_tab(s, Tab{id = new_id(), kind = Markdown_Tab{path = strings.clone(rt.cwd), ide = rt.ide && session_has_ide(s)}, title = strings.clone(filepath.base(rt.cwd)), status = .Not_Started}).id
	}
	if rt.kind == .Browser {
		// rt.cwd is its URL; the page loads once the session is focused
		url, err := browser_url_normalize(rt.cwd)
		if err != "" do return 0
		bt := Browser_Tab{url = strings.clone(url)}
		if mod_id_ok(rt.origin_mod) do bt.opened_by_mod, bt.opened_by_name = strings.clone(rt.origin_mod), strings.clone(cut_utf8(one_line(rt.origin_name != "" ? rt.origin_name : rt.origin_mod, context.temp_allocator), 128))
		return pane_add_tab(s, Tab{id = new_id(), kind = bt, title = strings.clone(rt.title != "" ? rt.title : "Browser"), status = .Not_Started}).id
	}
	if rt.kind == .Claude {
		agent_tab_harness_check(rt.harness)
		if rt.claude_id != "" && !harness_tab_id_ok(rt.harness, rt.claude_id) do return 0
		if harness_tab_args_check(rt.harness, rt.args) != "" do return 0
		args := make([]string, len(rt.args))
		for a, i in rt.args do args[i] = strings.clone(a)
		// its account: an absolute folder; checked again at its start (claude_start: configured only)
		acct := filepath.is_abs(rt.account) ? rt.account : ""
		return pane_add_tab(s, Tab{id = new_id(), kind = Agent_Tab{session_id = strings.clone(rt.claude_id), args = args, account = strings.clone(acct), harness = rt.harness}, title = strings.clone(harness_short(rt.harness)), status = .Not_Started, cwd = strings.clone(rt.cwd)}).id
	}
	if rt.kind != .Shell do return 0
	title := rt.title != "" ? strings.clone(rt.title) : fmt.aprintf("shell %d", max(1, len(s.tabs) - session_pinned_count(s) + 1))
	return pane_add_tab(s, Tab{id = new_id(), kind = Shell_Tab{}, title = title, status = .Not_Started, cwd = strings.clone(rt.cwd)}).id
}

// The pending confirmation the command now running consumed (confirm_gate), for its event.
confirmation_consumed: u64

// Keep the protected bar, Attention, cancellation and the parked notification in sync.
// A hub can confirm cleanup, but not commands its caller cannot run. Dry Dock
// mutations enforce locality in their handler, after the command gate.
@(private)
confirmation_mac_only :: proc(cmd: Command, hub := false) -> bool {
	#partial switch _ in cmd {
	case Worktree_Cleanup: if !hub do return true
	case Dry_Dock_Create, Dry_Dock_Add_Resource, Dry_Dock_Remove_Resource, Dry_Dock_Recipe_Save, Dry_Dock_Recipe_Delete: return true
	}
	if hub do return !caller_may({kind = .UI, hub = true}, cmd)
	name := command_type(cmd)
	spec := command_spec(name)
	return spec == nil || !web_may_run(name, spec.who)
}

// Compares two callers for confirmation dedupe & per-caller limits.
// For .Mod, compares (kind, mod_id) so cap updates or token rotations don't create duplicates or bypass limits.
@(private) // dry_dock.odin's dry_dock_gate too
same_confirm_caller :: proc(a, b: Caller) -> bool {
	if a.kind == .Mod || b.kind == .Mod do return a.kind == b.kind && a.mod_id == b.mod_id
	return a == b
}

// A new question and an already parked one give the same caller the same answer.
@(private = "file")
confirmation_result :: proc(p: Pending_Confirmation, mode: Confirm_Mode) -> (r: Result) {
	r = {error = "needs_confirmation", confirm_summary = p.summary, confirm_id = p.id}
	if caller_from_web(p.caller) && confirmation_mac_only(p.command) {
		// A browser can request a cleanup check but cannot answer the question.
		r.confirm_summary = fmt.tprintf("Confirm at your Mac · %s: %s", machine_here_name(), p.summary)
		r.confirm_by_user = true
	} else if p.caller.kind == .UI || mode == .Trusted do r.confirm_token = p.token
	else do r.confirm_by_user = true
	return
}

// Policy check for a destructive command of `class`. Auto: go ahead.
// Without a token: park it and ask; the token goes only to a caller that may
// use it (the user, or a caller trusted for this class). With a token: it must
// match a parked command with the same target, and the resending caller must
// be the user or that same trusted caller.
confirm_gate :: proc(cmd: Command, class: Command_Class, caller: Caller, token, what: string, force_ask := false, skip := false) -> (r: Result, proceed: bool, changed: bool) {
	if skip && token == "" && !force_ask do return {}, true, false // the command's own rule says no confirmation (files_delete_unasked)
	mode := force_ask ? Confirm_Mode.Ask : confirm_mode(caller, class) // force_ask: the user confirms, whatever the policy
	if mode == .Auto do return {}, true, false
	summary := asked_by(caller, what)
	// a job run's connection never parks (nobody is there to answer): where its kind may confirm
	// its own token it goes on, else it is refused at once and the run lists it under Needs you
	if caller.job_run != 0 && token == "" {
		if mode == .Trusted && !force_ask do return {}, true, false
		return job_caller_unattended(caller, summary), false, false
	}
	if token == "" {
		// Prune dead .Mod confirmations so disconnected `deckhand do` runs never poison
		// future dedupe or PENDING_PER_CALLER quota; then check dedupe / count.
		pruned := false
		mine := 0
		for i := len(state.pending_confirmations) - 1; i >= 0; i -= 1 {
			p := state.pending_confirmations[i]
			if p.caller.kind == .Mod && p.caller.mod_token_id != 0 {
				if _, alive := socket_mod_token_live(p.caller.mod_token_id); !alive {
					pending_confirmation_remove(i)
					pruned = true
					continue
				}
			}
			if !same_confirm_caller(p.caller, caller) do continue
			mine += 1
			if !same_target(p.command, cmd) do continue
			if pruned do window_state_changed()
			return confirmation_result(p, mode), false, pruned
		}
		if pruned do window_state_changed()
		if caller.kind != .UI && mine >= PENDING_PER_CALLER do return fail(fmt.tprintf("too many confirmations waiting for this caller (max %d)", PENDING_PER_CALLER)), false, pruned
		pc_caller := caller
		if pc_caller.mod_id != "" do pc_caller.mod_id = strings.clone(pc_caller.mod_id, runtime.heap_allocator())
		p := Pending_Confirmation {
			token   = new_uuid(),
			summary = strings.clone(summary),
			command = command_clone(cmd, context.allocator),
			class   = class,
			caller  = pc_caller,
			id      = new_id(),
		}
		append(&state.pending_confirmations, p)
		r = confirmation_result(p, mode)
		window_confirmation_parked(p.summary, r.confirm_by_user, cmd) // the bar shows it (window_link.odin)
		return r, false, true
	}
	for p, i in state.pending_confirmations {
		if p.token != token || !same_target(p.command, cmd) do continue
		// If the requester was a .Mod token, verify it is still alive and still has the required cap.
		if p.caller.kind == .Mod {
			spec := command_spec(command_type(p.command))
			if spec == nil || !mod_caller_allows_spec(p.caller, spec^) {
				pending_confirmation_remove(i)
				window_state_changed()
				return fail("mod token was revoked or no longer has permission"), false, true
			}
		}
		by_user := caller.kind == .UI
		by_trusted := !force_ask && caller == p.caller && confirm_mode(p.caller, p.class) == .Trusted
		if !by_user && !by_trusted do return fail("only the user can confirm this, in Deckhand"), false, false
		confirmation_consumed = p.id // the run's command event says which (run_command)
		pending_confirmation_remove(i)
		window_state_changed() // consumed: callers that go on (Quit) may answer "not changed"
		return {}, true, true
	}
	return fail("unknown or expired confirmation token"), false, false
}

// Uniform confirmation summaries and classes for Bucket B .User_Control commands that do not carry
// specialized per-handler confirmation logic. Local .UI and .Internal bypass this gate unless a
// confirmation token is supplied (preserving existing direct-click UI UX while letting the UI confirm
// parked .Control requests).
@(private = "file")
bucket_b_confirm_summary :: proc(cmd: Command, caller: Caller) -> (summary: string, class: Command_Class, gated: bool) {
	#partial switch c in cmd {
	case Set_Project_Memory_Link:
		return fmt.tprintf("%s project memory link?", c.linked ? "create" : "remove"), .Settings_Write, true
	case Memory_Curate:
		return fmt.tprintf("curate memory entry %s (%s)?", c.id, c.op), .Library_Write, true
	case Memory_Forget_Block:
		return fmt.tprintf("invalidate timeline summary block %d (width %d)?", c.lo, c.width), .Library_Write, true
	case Set_Memory_Fts_Retention:
		return fmt.tprintf("set transcript search retention to %d days?", c.days), .Settings_Write, true
	case Set_Prompt_Recall:
		return fmt.tprintf("turn prompt-time recall %s?", c.on ? "on" : "off"), .Settings_Write, true
	case Rejection_Restore:
		return fmt.tprintf("restore rejected proposal pattern %s?", c.id), .Library_Write, true
	case Skill_Graduate:
		return fmt.tprintf("graduate skill %q to active?", c.name), .Library_Write, true
	case Skill_Remove:
		return fmt.tprintf("remove skill %q to adoption backup?", c.name != "" ? c.name : c.kind), .Library_Write, true
	case Skill_Verify:
		if !c.run_checks do return "", {}, false
		return fmt.tprintf("run verification checks for skill %q?", c.name), .Library_Write, true
	case Adoption_Restore:
		return fmt.tprintf("restore adoption backup %s?", c.id), .Library_Write, true
	case Skill_Purge:
		return fmt.tprintf("permanently delete archived skill %q?", c.name), .Delete, true
	case Adoption_Purge:
		return fmt.tprintf("permanently delete adoption backup %s?", c.id), .Delete, true
	case Subagent_Profile_Create:
		return fmt.tprintf("create subagent profile %q?", c.slug), .Library_Write, true
	case Subagent_Profile_Set:
		return fmt.tprintf("update subagent profile %q?", c.role), .Library_Write, true
	case Subagent_Profile_Clone:
		return fmt.tprintf("clone subagent profile %q to %q?", c.source_role, c.target_slug), .Library_Write, true
	case Subagent_Profile_Archive:
		return fmt.tprintf("%s subagent profile %q?", c.archived ? "archive" : "restore", c.role), .Library_Write, true
	case Subagent_Profile_Delete:
		return fmt.tprintf("remove subagent profile %q?", c.role), .Library_Write, true
	case Subagent_Profile_Purge:
		return fmt.tprintf("permanently delete archived subagent profile %q?", c.role), .Delete, true
	case Subagent_Adopt:
		return fmt.tprintf("adopt native subagent %q?", c.slug != "" ? c.slug : c.source_path), .Library_Write, true
	case Subagents_Adopt_All:
		return "adopt all discovered native subagents?", .Library_Write, true
	case Catalog_Set_Activation:
		return fmt.tprintf("set tool %s activation to %s?", c.tool_id, c.mode), .Library_Write, true
	case Catalog_Set_Activations:
		return fmt.tprintf("apply %d tool activation change(s)?", len(c.changes)), .Library_Write, true
	case Catalog_Set_Policy:
		return fmt.tprintf("set managed-only tool policy to %s?", c.managed_only), .Settings_Write, true
	case Setup_Template_Save:
		if c.sync {
			cl := Command_Class.Fs_Write
			if confirm_mode(caller, .Library_Write) < confirm_mode(caller, .Fs_Write) do cl = .Library_Write
			return fmt.tprintf("save setup template %q and sync linked projects?", c.name), cl, true
		}
		return fmt.tprintf("save setup template %q?", c.name), .Library_Write, true
	case Setup_Template_Apply:
		if c.preview do return "", {}, false
		return fmt.tprintf("apply setup template %s?", c.template_id), .Fs_Write, true
	case Setup_Template_Sync:
		if c.preview do return "", {}, false
		return fmt.tprintf("sync setup template %s to linked projects?", c.template_id), .Fs_Write, true
	case Setup_Template_Unlink:
		return "unlink project from its setup template?", .Library_Write, true
	case Prompt_Create:
		return fmt.tprintf("create %s prompt %q?", c.harness, c.name), .Library_Write, true
	case Dry_Dock_Recipe_Save:
		return fmt.tprintf("save Dry Dock recipe %q?", c.name), .Library_Write, true
	case Dry_Dock_Recipe_Delete:
		return fmt.tprintf("permanently delete Dry Dock recipe %s?", c.id), .Delete, true
	case Job_Save:
		return c.path != "" ? "save job note?" : "create job note?", .Library_Write, true
	case Job_Set_Enabled:
		return fmt.tprintf("%s job %q?", c.on ? "enable" : "disable", c.job), .Library_Write, true
	case Job_Owner_Reassign:
		return fmt.tprintf("reassign owner of job %q?", c.job), .Library_Write, true
	case Jobs_Resume:
		return c.job != "" ? fmt.tprintf("resume job %q?", c.job) : "resume all jobs?", .Library_Write, true
	case Service_Delete:
		return fmt.tprintf("stop and permanently delete service %q?", c.id), .Delete, true
	case Projects_Forget_Missing:
		return "forget missing projects from the list?", .Library_Write, true
	case Set_Harness_Model:
		return fmt.tprintf("set %s default model?", enum_wire_name(c.harness)), .Settings_Write, true
	case Set_Agent_Name:
		return fmt.tprintf("set agent name to %q?", c.name), .Settings_Write, true
	case Set_Agent_Model:
		return fmt.tprintf("set agent model to %q?", c.model), .Settings_Write, true
	case Restore_Path:
		return "restore deleted item from Trash?", .Fs_Write, true
	}
	return "", {}, false
}

@(private = "file")
bucket_b_confirm_gate :: proc(cmd: Command, caller: Caller) -> (r: Result, proceed: bool, changed: bool) {
	summary, class, gated := bucket_b_confirm_summary(cmd, caller)
	if !gated do return {}, true, false
	token, _ := command_confirm_token(cmd)
	if (caller.kind == .UI || caller.kind == .Internal) && token == "" {
		return {}, true, false
	}
	return confirm_gate(cmd, class, caller, token, summary)
}

pending_confirmation_remove :: proc(i: int) {
	p := state.pending_confirmations[i]
	if p.caller.mod_id != "" do delete(p.caller.mod_id, runtime.heap_allocator())
	if p.key != "" do delete(p.key, runtime.heap_allocator())
	ordered_remove(&state.pending_confirmations, i)
}

check_panel_id :: proc(id: string) -> (r: Result, bad: bool) {
	if id == "" do return fail("panel is empty"), true
	if len(id) > PANEL_ID_MAX do return fail(fmt.tprintf("panel id too long (max %d bytes)", PANEL_ID_MAX)), true
	return {}, false
}

// Control characters and line or paragraph separators (one_line makes them spaces).
rune_breaks_line :: proc(r: rune) -> bool {
	return r < 0x20 || (r >= 0x7f && r < 0xa0) || r == 0x2028 || r == 0x2029
}

// Characters that do not show or that reorder text: direction overrides and isolates,
// zero-width and direction marks, word joiners, deprecated format controls, BOM, interlinear
// annotation, tag characters, the Arabic letter mark, soft hyphen, Mongolian vowel separator,
// Hangul fillers, variation selectors (one_line drops them; so does download_safe_name).
rune_hidden :: proc(r: rune) -> bool {
	switch r {
	case 0x202a ..= 0x202e, 0x2066 ..= 0x2069:
		return true
	case 0x200b ..= 0x200f, 0x2060 ..= 0x2064, 0x206a ..= 0x206f, 0xfeff, 0xfff9 ..= 0xfffb, 0xe0000 ..= 0xe007f:
		return true
	case 0x061c, 0x00ad, 0x180e, 0x115f, 0x1160, 0x3164, 0xffa0, 0xfe00 ..= 0xfe0f, 0xe0100 ..= 0xe01ef:
		return true
	}
	return false
}

// The services a quit that stops them would end (Stop All, or any quit while Keep sessions running
// is off: services_at_quit), in words for its confirmation (docs/plans/mods-and-services.md Q1):
// "2 services will stop: Docs site and API." ("" none). Those with a process: starting, running,
// unhealthy, stopping or away; at most five by name.
quit_services_note :: proc() -> string {
	names := make([dynamic]string, context.temp_allocator)
	for &r in state.services {
		#partial switch r.status {
		case .Starting, .Running, .Unhealthy, .Stopping, .Away: append(&names, one_line(r.name, context.temp_allocator))
		}
	}
	n := len(names)
	if n == 0 do return ""
	shown := names[:min(n, 5)]
	list := shown[0]
	if n > 5 do list = fmt.tprintf("%s and %d more", strings.join(shown, ", ", context.temp_allocator), n - 5)
	else if n > 1 do list = fmt.tprintf("%s and %s", strings.join(shown[:n - 1], ", ", context.temp_allocator), shown[n - 1])
	return fmt.tprintf("%d service%s will stop: %s.", n, n == 1 ? "" : "s", list)
}

// s as one line for the chrome: control characters (C0, DEL, C1) become
// spaces (views break lines at \n even without wrapping) and bidi
// embeddings, overrides and isolates (U+202A–202E, U+2066–2069) are dropped,
// as are invisible characters (format controls, zero-width marks, BOM, tag
// characters, soft hyphen, Hangul fillers, variation selectors: rune_hidden),
// so a bridge or a page cannot reorder, spill or hide text. Returns s itself when clean.
one_line :: proc(s: string, allocator := context.allocator) -> string {
	clean := true
	for r in s do if rune_breaks_line(r) || rune_hidden(r) {
		clean = false
		break
	}
	if clean do return s
	b := strings.builder_make(0, len(s), allocator)
	for r in s {
		switch {
		case rune_breaks_line(r): strings.write_byte(&b, ' ') // line and paragraph separators end a line too
		case rune_hidden(r):
		case:                                                strings.write_rune(&b, r)
		}
	}
	return strings.to_string(b)
}

// s cut to at most max bytes, at a UTF-8 character boundary (no copy).
cut_utf8 :: proc(s: string, max: int) -> string {
	if len(s) <= max do return s
	i := max
	for i > 0 && s[i] & 0xC0 == 0x80 do i -= 1
	return s[:i]
}

// A confirmation's summary: who asks (when it is not the user) and what
// (`what` starts lower case: "close \"shell 1\" in app · Fix the build?").
asked_by :: proc(caller: Caller, what: string) -> string {
	who: string
	switch caller.kind {
	case .UI, .Internal, .None:
	case .Script:  who = "A script asks"
	case .App:     who = "An app asks"
	case .Tab_Host: who = "A page asks"
	case .Mod:     who = caller.mod_id != "" ? fmt.tprintf("Mod %s asks", caller.mod_id) : "A mod asks"
	case .Control:
		switch {
		case caller.job_run != 0: who = fmt.tprintf("Job %s asks", job_caller_label(caller))
		case home_bound(caller):  who = fmt.tprintf("%s asks", agent_name())
		case:                     who = "A script asks"
		}
	case .Panel:
		s, _, _ := find_tab(caller.tab_id)
		who = fmt.tprintf("pi in %s asks", s != nil ? session_project_name(s) : "a session")
	}
	if who != "" do return fmt.tprintf("%s: %s", who, what)
	if what == "" || what[0] < 'a' || what[0] > 'z' do return what
	return fmt.tprintf("%c%s", what[0] - 32, what[1:])
}

session_project_name :: proc(s: ^Open_Session) -> string {
	if s.home do return agent_name()
	if p := find_project(s.project_id); p != nil do return project_name(p^)
	return s.cwd
}

// "project · session title", where a tab or session is.
session_where :: proc(s: ^Open_Session) -> string {
	if s == nil do return "?"
	if s.home do return agent_name()
	return fmt.tprintf("%s · %s", session_project_name(s), summary_title(s))
}

// A session title for a confirmation summary: at most SUMMARY_TITLE_MAX
// bytes, so a long one cannot push the bar's buttons out.
SUMMARY_TITLE_MAX :: 60
summary_title :: proc(s: ^Open_Session) -> string {
	t := open_session_title(s)
	if len(t) <= SUMMARY_TITLE_MAX do return t
	return fmt.tprintf("%s…", cut_utf8(t, SUMMARY_TITLE_MAX))
}

// The open session and pi tab with this id, or nil.
@(private = "package")
pi_tab :: proc(id: u64) -> (^Open_Session, ^Tab) {
	s, tab, _ := find_tab(id)
	if tab == nil do return nil, nil
	if _, is := tab.kind.(Pi_Tab); !is do return nil, nil
	return s, tab
}

// Checks shared by the commands that go to a pi tab's bridge.
@(private = "file")
bridge_target :: proc(tab: ^Tab, caller: Caller) -> (r: Result, bad: bool) {
	if tab == nil do return fail("no such pi tab"), true
	if owns_tab(caller, tab.id) do return fail("a caller cannot act on its own tab"), true
	if tab.status != .Running do return fail("the tab's process has exited"), true
	return {}, false
}

@(private) // dry_dock.odin's dry_dock_gate too
same_target :: proc(a, b: Command) -> bool {
	#partial switch x in a {
	case Close_Tab:
		y, ok := b.(Close_Tab)
		return ok && x.tab_id == y.tab_id
	case Panel_Action:
		y, ok := b.(Panel_Action)
		return ok && x.tab_id == y.tab_id && x.panel == y.panel && x.row == y.row && x.action == y.action
	case Pi_Reload:
		y, ok := b.(Pi_Reload)
		return ok && x.tab_id == y.tab_id
	case Close_Session:
		y, ok := b.(Close_Session)
		return ok && x.session == y.session
	case Restart_Session:
		y, ok := b.(Restart_Session)
		return ok && x.session == y.session && x.tab_id == y.tab_id
	case Quit:
		y, ok := b.(Quit)
		ok = ok && x.stop_sessions == y.stop_sessions
		return ok
	case Set_Project_Harness:
		y, ok := b.(Set_Project_Harness)
		return ok && x.project_id == y.project_id && x.harness == y.harness && x.field == y.field && x.value == y.value
	case Set_Claude_Default_Flags:
		y, ok := b.(Set_Claude_Default_Flags)
		return ok && x.skip_permissions == y.skip_permissions && x.harness == y.harness
	case Update_Install:
		_, ok := b.(Update_Install)
		return ok
	case Install_Agy:
		_, ok := b.(Install_Agy)
		return ok
	case Reload_File:
		y, ok := b.(Reload_File)
		return ok && x.tab_id == y.tab_id
	case Pi_Reload_All:
		y, ok := b.(Pi_Reload_All)
		return ok && x.only_changed == y.only_changed
	case Pi_Restart_Updated:
		_, ok := b.(Pi_Restart_Updated)
		return ok
	case Claude_Restart_Changed:
		y, ok := b.(Claude_Restart_Changed)
		return ok && x.update == y.update && x.all == y.all && agent_tab_harness(x.harness) == agent_tab_harness(y.harness)
	case Claude_Restart_Anyway:
		y, ok := b.(Claude_Restart_Anyway)
		return ok && x.tab_id == y.tab_id
	// file commands are parked with absolute paths (editor_apply resolves them first)
	case Machine_Remove:
		y, ok := b.(Machine_Remove)
		return ok && x.no == y.no
	case Remove_Claude_Account:
		y, ok := b.(Remove_Claude_Account)
		return ok && x.account == y.account && agent_tab_harness(x.harness) == agent_tab_harness(y.harness)
	case Remove_Antigravity_Account:
		y, ok := b.(Remove_Antigravity_Account)
		return ok && x.account == y.account
	case Set_Machines_Reachable:
		y, ok := b.(Set_Machines_Reachable)
		return ok && x.on == y.on
	case Set_Web_Access:
		y, ok := b.(Set_Web_Access)
		return ok && x.on == y.on
	case Delete_Path:
		y, ok := b.(Delete_Path)
		if !ok || x.path != y.path || len(x.paths) != len(y.paths) do return false
		for p, i in x.paths do if p != y.paths[i] do return false
		return true
	case Create_File:
		y, ok := b.(Create_File)
		return ok && x.path == y.path
	case Create_Dir:
		y, ok := b.(Create_Dir)
		return ok && x.path == y.path
	case Rename_Path:
		y, ok := b.(Rename_Path)
		return ok && x.from == y.from && x.to == y.to
	case Fs_Copy:
		y, ok := b.(Fs_Copy)
		return ok && x.from == y.from && x.to == y.to && x.unique == y.unique
	case Worktree_Cleanup:
		y, ok := b.(Worktree_Cleanup)
		return ok && x.path == y.path
	case Job_Delete:
		y, ok := b.(Job_Delete)
		return ok && x.job == y.job
	case Markdown_Follow:
		y, ok := b.(Markdown_Follow)
		return ok && x.tab_id == y.tab_id && x.url == y.url
	case Doc_Reload:
		y, ok := b.(Doc_Reload)
		return ok && x.doc_id == y.doc_id
	case Dry_Dock_Create: // the same dock: name, recipe, open and every resource
		y, ok := b.(Dry_Dock_Create)
		if !ok || x.name != y.name || x.recipe_id != y.recipe_id || x.open != y.open || len(x.resources) != len(y.resources) do return false
		for r, i in x.resources do if r != y.resources[i] do return false
		return true
	case Dry_Dock_Add_Resource:
		y, ok := b.(Dry_Dock_Add_Resource)
		return ok && x.dock_id == y.dock_id && x.alias == y.alias && x.method == y.method && x.source_path == y.source_path && x.branch == y.branch
	case Dry_Dock_Remove_Resource:
		y, ok := b.(Dry_Dock_Remove_Resource)
		return ok && x.dock_id == y.dock_id && x.alias == y.alias
	case Doc_Save:
		y, ok := b.(Doc_Save)
		return ok && x.doc_id == y.doc_id && x.rev == y.rev && x.overwrite_disk == y.overwrite_disk
	case Changes_Discard: // parked with the listed path; the second question is its own entry
		y, ok := b.(Changes_Discard)
		return ok && x.tab_id == y.tab_id && x.path == y.path && x.status == y.status && x.second == y.second
	}
	if command_type(a) != command_type(b) do return false
	ac, bc := a, b
	command_clear_confirm(&ac)
	command_clear_confirm(&bc)
	return command_wire_json(ac) == command_wire_json(bc)
}

HOME_NOT_A_SESSION :: "the agent is not a session tab: show it with set_home"
HOME_CALLER_REFUSED :: "only the user shows or acts on Atlas"
CHATS_NOT_A_PROJECT :: "Chats is not a project: its sessions are in state.chats (new_chat with its project_id starts one)"

// Allow-list of user-privileged callers: local/web UI, Deckhand internal, and test scripts.
caller_is_user :: proc(caller: Caller) -> bool {
	return caller.kind == .UI || caller.kind == .Internal || caller.kind == .Script
}

// Whether caller is bound to a tab inside Atlas's session (Atlas's own control token, or a
// dynamic agent tab's bridge inside Atlas).
caller_in_home :: proc(caller: Caller) -> bool {
	if caller.tab_id == 0 || state.home == 0 do return false
	s, _, _ := find_tab(caller.tab_id)
	return s != nil && s.home
}

// Whether caller may open content/display tabs in Atlas (show_file, open_file, markdown_open,
// browser_open, new_app_tab, changes): user callers or a caller bound to a tab inside Atlas.
home_target_allowed :: proc(caller: Caller) -> bool {
	return caller_is_user(caller) || caller_in_home(caller)
}

// Whether caller may show, focus, or manage Atlas's session (focus, shell/claude tabs, panes).
// User callers are allowed; unbound .Control is allowed ONLY when allow_control_open is true
// (Set_Home{open=true} / Start_Home). home_bound, .Mod, .Panel, .App, .Tab_Host are refused.
home_caller_allowed :: proc(caller: Caller, allow_control_open := false) -> bool {
	if caller_is_user(caller) do return true
	return caller.kind == .Control && allow_control_open && !home_bound(caller)
}

// Makes Home's session on first use and starts its pi when it is not running (set_home's open,
// start_home). nil: it cannot start (the Result says why).
home_start :: proc(caller: Caller) -> (^Tab, Result) {
	// Atlas runs on pi (harness.odin): without it nothing starts and the user is told how to install it
	if !agent_running() && !(caller.kind == .UI ? pi_installed_now() : pi_installed()) {
		if caller.kind == .UI && !caller_from_web(caller) do window_toast(ATLAS_NEEDS_PI, err = true) // a browser shows the result's error itself
		return nil, fail(ATLAS_NEEDS_PI)
	}
	if state.home == 0 {
		if home_root == "" do return nil, fail("the agent is not available (no data dir)")
		s := Open_Session {
			id            = new_id(),
			pi_session_id = new_uuid(),
			session_dir   = home_dir(),
			cwd           = home_cwd(),
			home          = true,
		}
		append(&s.tabs, Tab{id = new_id(), kind = Pi_Tab{}, title = "Chat", status = .Not_Started, pinned = true})
		home_ensure_pinned_tabs(&s)
		s.active_tab = s.tabs[0].id
		session_panes_init(&s)
		append(&state.open_sessions, s)
		state.home = s.id
		emit_session_opened(&state.open_sessions[len(state.open_sessions) - 1])
	}
	hs := home_session()
	home_ensure_pinned_tabs(hs)
	ht := session_pi_tab(hs)
	if reload_step_is(ht, true) || restart_waiting(ht.id) do return nil, fail("Atlas is restarting")
	if ht.status == .Exited {
		drop_term(ht.id) // starts again, resuming its session
		forget_confirmations_for(ht.id) // the old agent's requests die with it
		agent_picker = {} // the selector asked of the old pi
		ht.status = .Not_Started
		ht.agent, ht.waiting = .Unknown, false
	}
	start_restored_tabs(hs, allow_home_pi = home_caller_allowed(caller, allow_control_open = true))
	return ht, {ok = true}
}

// The caller is the agent itself (its control token is bound to Home's tab).
home_bound :: proc(caller: Caller) -> bool {
	ht := home_tab()
	return caller.tab_id != 0 && ht != nil && caller.tab_id == ht.id
}

// Whether caller is bound to Atlas's main tab (tabs[0] of Home), as opposed to a dynamic
// Claude/Codex/Shell tab opened inside Atlas.
caller_is_home_main :: proc(caller: Caller) -> bool {
	if caller.tab_id == 0 do return false
	if home_bound(caller) do return true
	s, tab, idx := find_tab(caller.tab_id)
	if s == nil || !s.home || idx != 0 || tab == nil do return false
	if _, is_cl := tab.kind.(Agent_Tab); is_cl do return false
	return true
}

// Back and a switch to another global page both leave Atlas running and
// restore the session named by Back (or the Deck if it is no longer open).
home_leave :: proc(caller: Caller) -> bool {
	link := caller.kind == .UI && ui_focus_widget(state.focus_widget) == "atlas"
	if link do state.focus_widget = ""
	if !state.home_open do return link
	if state.focus_widget == "agent_input" || strings.has_prefix(state.focus_widget, "atlas_") {
		state.focus_widget = ""
	}
	prev := state.last_non_home_session
	state.last_non_home_session = 0
	if prev != 0 && prev != state.home && find_session(prev) != nil {
		focus_session(prev, caller)
		if state.home_over_ide == prev do reveal_tab_set(cur(), true, caller)
	} else {
		state.current_session = 0
		sync_home_open()
	}
	return true
}

// Keeps state.home_open synchronized as a derived mirror of (state.home != 0 && state.current_session == state.home).
sync_home_open :: proc() {
	state.home_open = state.home != 0 && state.current_session == state.home
}

PENDING_PER_CALLER :: 12 // confirmations one caller (not the user) may have waiting at once

// A Files session left without tabs (its last one closed, or the file it was made for did not
// open) closes (files_session.odin). True: it did.
files_session_close_if_empty :: proc(id: u64, caller: Caller) -> bool {
	s := find_session(id)
	if s == nil || s.agent != .Files || len(s.tabs) > 0 do return false
	if files_open_pending(id) { 	// an open on its way: its tab comes; no pane meanwhile (whole without one)
		session_panes_free(s)
		s.active_tab = 0
		return false
	}
	close_session(id, caller, "empty")
	return true
}

// Stops an open session's tabs and removes it (and its pending
// confirmations); the current session moves to the last other open one.
@(private = "package")
close_session :: proc(id: u64, caller: Caller, reason := "") {
	s := find_session(id)
	if s == nil do return
	peer_pi_on_session_closed(s, caller)
	closed_project := s.project_id
	closed_harness := event_session_harness(s)
	closed_is_chat := open_session_is_chat(s)
	for &tab in s.tabs {
		peer_mail_on_tab_gone(tab.id)
		tab_free_peer_notices(&tab)
		delete(tab.peer_notices)
		agent_tab_gone(&tab)
		tab_free_kind(&tab)
		drop_term(tab.id)
		forget_confirmations_for(tab.id)
		socket_forget_tab(tab.id)
		events_forget_tab(tab.id)
		tab_clear_panels(&tab)
		delete(tab.panels)
		tab_clear_action_items(&tab)
		delete(tab.action_items)
		prog_summary_free(&tab.prog)
	}
	for i := len(state.pending_confirmations) - 1; i >= 0; i -= 1 {
		#partial switch c in state.pending_confirmations[i].command {
		case Close_Session:   if c.session == id do pending_confirmation_remove(i)
		case Restart_Session: if c.session == id do pending_confirmation_remove(i)
		}
	}
	delete(s.tabs)
	session_panes_free(s)
	comments_free(s) // its pending comments go with it (their crops too)
	for o, i in state.open_sessions do if o.id == id {
		ordered_remove(&state.open_sessions, i)
		break
	}
	if state.shown_before == id do state.shown_before = 0
	if state.last_non_home_session == id do state.last_non_home_session = 0
	if state.current_session == id {
		state.current_session = 0
		sync_home_open()
		// Prefer focusing a non-peer open session first so closing a regular session doesn't dump
		// the user into a background peer; if only peer sessions remain, focus one without changing ownership.
		focused_next := false
		#reverse for &o in state.open_sessions {
			if o.home || (o.agent == .Files && len(o.tabs) == 0) do continue
			pt := session_pi_tab(&o)
			if pt != nil && peer_pi_is_owned(pt.id) do continue
			focus_session(o.id, caller)
			focused_next = true
			break
		}
		if !focused_next {
			#reverse for o in state.open_sessions do if !o.home && !(o.agent == .Files && len(o.tabs) == 0) {
				focus_session(o.id, caller) // an agent's close never starts the next one's Claude tabs
				break
			}
		}
	}
	emit_session_closed(id, closed_project, closed_harness, closed_is_chat, reason)
}

forget_confirmations_for :: proc(tab_id: u64) {
	for i := len(state.pending_confirmations) - 1; i >= 0; i -= 1 {
		target: u64
		p := state.pending_confirmations[i]
		#partial switch c in p.command {
		case Close_Tab: target = c.tab_id
		case Pi_Reload: target = c.tab_id
		case Restart_Session: target = c.tab_id
		case Reload_File: target = c.tab_id
		case Markdown_Follow: target = c.tab_id
		case Panel_Action: target = c.tab_id
		}
		// its target, or its requester (a pi tab, Home) is gone
		if target == tab_id || p.caller.tab_id == tab_id do pending_confirmation_remove(i)
	}
}

is_widget :: proc(id: string) -> bool {
	for w in FOCUS_WIDGETS do if w == id do return true
	return false
}

// Random v4 UUID: new pi session ids and confirmation tokens (unguessable).
new_uuid :: proc() -> string {
	context.random_generator = crypto.random_generator()
	return uuid.to_string(uuid.generate_v4(), context.allocator)
}

// ---- helpers (only called from run_command) ----

@(private = "package")
select_project :: proc(p: Project) {
	viewport_mac_files().standalone = false
	state.selected_project = p.id
	if !select_project_async() {
		if p.dir != "" do scan_sessions(p)
		else do clear(&state.sessions)
		claude_disk_rescan() // its Claude Code transcripts (claude_disk.odin)
		return
	}
	select_project_scan_start(p)
}

project_by_cwd :: proc(cwd: string) -> ^Project {
	for &p in state.projects do if p.group == .Projects && p.machine == 0 && p.cwd == cwd do return &p
	return nil
}

// A session pi just wrote (or reported) that its list does not show yet:
// list it. A project added by hand learns its folder in pi's store. Lists
// only once the file exists, so a busy pi costs nothing.
@(private = "file")
refresh_listing :: proc(s: ^Open_Session) {
	if s == nil || s.home || s.session_file == "" || !os.exists(s.session_file) do return
	p := find_project(s.project_id)
	if p == nil do return
	if p.group == .Chats {
		if !session_listed(state.chats[:], s.pi_session_id) do scan_chats()
		return
	}
	if p.dir == "" && s.session_dir == "" do p.dir = project_string(filepath.dir(s.session_file))
	if p.id == state.selected_project && p.dir != "" && !session_listed(state.sessions[:], s.pi_session_id) do scan_sessions(p^)
}

// caller: who brings it up. An agent's (control) never starts restored Claude tabs: they would
// run with the user's saved flags (docs/CLAUDE-TABS.md §3, §4); they stay not started until the user
// (or Deckhand itself, or a test script) shows the session. Returns false when focus did not move
// (symmetric Atlas gating: non-user callers neither pull the user into Atlas nor steal the user away).
focus_session :: proc(id: u64, caller: Caller, reveal := false) -> bool {
	prev := state.current_session
	// Entering Atlas: require home_caller_allowed(allow_control_open = true). Refuses .Mod,
	// .Panel, .App, .Tab_Host, and home_bound(caller) so neither a mod nor Atlas's own background
	// file/app opens hijack current_session away from the user's active project.
	if state.home != 0 && id == state.home && prev != state.home {
		if !home_caller_allowed(caller, allow_control_open = true) do return false
	}
	// Leaving Atlas: when the user is viewing Atlas, non-user callers leave Atlas on screen,
	// remember the target as last_non_home_session, update shown_at, and start its restored tabs
	// quietly in the background.
	if state.home != 0 && prev == state.home && id != state.home && !caller_is_user(caller) {
		if id != 0 do state.last_non_home_session = id
		if s := find_session(id); s != nil {
			s.shown_at = time.now()._nsec
			start_restored_tabs(s, claude = false, allow_home_pi = false)
		}
		return false
	}
	if state.home != 0 && id == state.home && prev != state.home {
		state.last_non_home_session = prev
		state.home_over_ide = state.layout.left_tab == .Files ? prev : 0
	}
	if prev == state.home && id != state.home {
		if state.focus_widget == "agent_input" || strings.has_prefix(state.focus_widget, "atlas_") {
			state.focus_widget = ""
		}
	}
	// Every user focus pick leaves a global page, even on the same session.
	// Only explicit session picks and entering Atlas replace a project mode.
	// Refocusing Atlas after opening its document must leave the IDE visible.
	if caller.kind == .UI {
		if ui_focus_widget(state.focus_widget) == "atlas" do state.focus_widget = ""
		if reveal || (id == state.home && prev != id) || left_tab_is_global(state.layout.left_tab) do state.layout.left_tab = .Sessions
	}
	// a session made current is laid out again; until then its panes' rects come from its tree
	// inside the window's last centre (tab_rect, panes.odin)
	if id != state.current_session do if s := find_session(id); s != nil do for tree in ([]^Pane_Tree{&s.session_tree, &s.ide}) do for &p in tree.panes do p.rect, p.frame = {}, {}
	state.current_session = id
	// An empty IDE has no active tab to carry into the background.
	if prev != id do mirror_sync(find_session(prev))
	mirror_sync(cur())
	viewport_mac_files().standalone = false
	sync_home_open()
	state.shown_before = 0 // a session on screen: the Deck view's is over (Show_No_Session)
	if s := find_session(id); s != nil {
		s.shown_at = time.now()._nsec
	}
	notify_seen(id) // its bell entries are read (notify.odin)
	status_seen(find_session(id)) // its tab on screen is seen (agent_status.odin)
	if s := find_session(id); s != nil do start_restored_tabs(s, claude = caller_is_user(caller), allow_home_pi = home_caller_allowed(caller, allow_control_open = true))
	if s := find_session(id); s != nil do for tab in s.tabs do if session_tab_shown(s, tab.id) {
		if t := term_of(tab.id); t != nil do t.changed = true // drawn again (every pane's)
	}
	if id != prev do if s := find_session(id); s != nil && !replica_process && s.machine == 0 {
		emit_event(Session_Focused_Event{
			session_id = s.id,
			title      = open_session_title(s),
			ts         = time.now(),
		})
	}
	return true
}

// Lazy restore: starts the tabs of a restored session that have not started
// yet. A gone session (missing) starts nothing. pi resumes its session
// file; shells are new shells in their saved cwd (or the session's, if that
// is gone), with a note that the old history is not kept. claude: Claude tabs too (the user
// shows the session; they run with its saved flags); else they stay not started.
@(private = "file")
start_restored_tabs :: proc(s: ^Open_Session, claude := false, allow_home_pi := false) {
	if s.missing || s.machine != 0 do return // gone, or another machine's: nothing of it runs here (machine_mirror.odin)
	if s.home && !allow_home_pi do return // non-user caller never starts ANY restored tab in Atlas
	for &tab in s.tabs {
		if tab.status != .Not_Started do continue
		if tab_held_away(&tab) != 0 do continue // it runs on in the session holder (holder_client.odin)
		if _, is_pi := tab.kind.(Pi_Tab); is_pi && s.home {
			if quiet_home_focus || !allow_home_pi || reload_step_is(&tab, true) || restart_waiting(tab.id) || !(agent_running() || pi_installed()) do continue
		}
		window_state_changed() // statuses change here, also from ticks (hot reload) that say nothing
		if _, is_cl := tab.kind.(Agent_Tab); is_cl && !claude do continue // an agent's: never (§3)
		if et, is_ed := tab.kind.(Editor_Tab); is_ed {
			// no process: the file opens again (a gone file says so in its tab)
			window_view_open(tab.id, et)
			tab.status = .Running
			continue
		}
		if mt, is_md := tab.kind.(Markdown_Tab); is_md {
			window_view_open(tab.id, mt)
			tab.status = .Running
			continue
		}
		if bt, is_web := tab.kind.(Browser_Tab); is_web {
			// its page loads now (browser_tick), at the URL it was saved with
			window_view_open(tab.id, bt)
			tab.status = .Running
			continue
		}
		if _, is_av := tab.kind.(Atlas_View_Tab); is_av {
			tab.status = .Running
			continue
		}
		t := new_term(tab.id)
		ok: bool
		switch _ in tab.kind {
		case Pi_Tab:
			if s.home {
				// the agent (agent.odin): its bridge and control tokens, its
				// prompt file and model; it resumes its session file. Its cwd is
				// looked up again at each start (home_cwd): the main folder as it is now
				if cwd := home_cwd(); cwd != s.cwd {
					delete(s.cwd)
					s.cwd = cwd
				} else do delete(cwd)
				path, fork := home_session_start(s)
				ok = start_pi(t, &tab, s.pi_session_id, path, s.session_dir, s.cwd, agent_env(tab.id), agent_extra_args(path == "" && fork == ""), fork, atlas = true)
				if ok {
					// applied (home_model) at its first status (Pi_Status_Update)
					delete(agent_model_starting)
					agent_model_starting = strings.clone(state.settings.agent_model)
					agent_started = time.tick_now()
				}
			} else {
				ok = start_pi(t, &tab, s.pi_session_id, s.session_file, s.session_dir, s.cwd, socket_pi_env({kind = .Panel, tab_id = tab.id}), tab.kind.(Pi_Tab).extra, project_id = s.project_id, restarting = true)
			}
			if !ok do socket_forget_tab(tab.id)
		case Shell_Tab:
			cwd := tab.cwd != "" && os.is_dir(tab.cwd) ? tab.cwd : s.cwd
			ok = term_start(t, {login_shell(), "-l"}, cwd, start = {kind = .Shell}) // a fresh terminal: the note goes after
			if ok do term_note(t, "Restored tab: a new shell (the previous one's history is not kept).")
		case Agent_Tab:
			if !agent_tab_installed_now(&tab) { // installed since it was restored: looked up again (its harness's: codex.odin)
				// not installed (any more): nothing starts, the tab says why and shows as exited; no
				// bell entry, no retry (Restart, once it is installed)
				term_note(t, harness_tab_missing_text(tab.kind.(Agent_Tab).harness))
				tab.status, tab.exit = .Exited, {known = true, code = 127}
				continue
			}
			// a Codex Desktop chat whose folder is gone: nothing starts (never in the chats folder)
			if codex_chat_cwd(find_project(s.project_id), tab.kind.(Agent_Tab).harness, tab.cwd) && !os.is_dir(tab.cwd) {
				term_note(t, "Not restarted: the chat's folder is gone.")
				tab.status, tab.exit = .Exited, {known = true, code = 1}
				continue
			}
			// Claude Code again, resuming its session (--resume) when its plugin reported one
			cwd := tab.cwd != "" && os.is_dir(tab.cwd) ? tab.cwd : s.cwd
			ok, _ = claude_start(s, t, tab.id, &tab.kind.(Agent_Tab), cwd, defaults = true) // shown by the user (an agent's focus leaves it not started): the default flags as set now
		case Editor_Tab, Changes_Tab, Markdown_Tab, Browser_Tab, App_Tab, Atlas_View_Tab: // handled above; Changes and app tabs are not kept
		}
		if ok do tab.status = .Running
		else do drop_term(tab.id)
	}
}

// Restarting a pi tab on the same session (hot reload after a pi update,
// reload.odin), in two steps so two pi never share a session file. Stop:
// the process is hung up on (returns its pid), its tokens, panels and
// confirmations go; the tab shows as exited (nothing starts it). The caller
// checked with the bridge that pi is idle.
stop_pi_tab :: proc(tab: ^Tab) -> (pid: i32) {
	if t := term_of(tab.id); t != nil do pid = t.pty.pid
	drop_term(tab.id)
	forget_confirmations_for(tab.id)
	socket_forget_tab(tab.id)
	tab_clear_panels(tab)
	tab_clear_action_items(tab)
	if agent_picker.tab == tab.id do agent_picker = {}
	agent_pending_drop(tab.id)
	tab.status, tab.agent, tab.waiting, tab.question = .Exited, .Unknown, false, false
	window_state_changed() // from reload ticks too
	for b in tab.blockers do delete(b)
	clear(&tab.blockers)
	prog_summary_free(&tab.prog) // its terminal (and records) went with drop_term
	return
}

// Start, once the old process exited: pi starts as a restored tab does
// (Atlas with its own tokens and prompt).
start_pi_tab_again :: proc(s: ^Open_Session, tab: ^Tab) -> bool {
	tab.status = .Not_Started
	start_restored_tabs(s, allow_home_pi = s.home)
	return tab.status == .Running
}

// The session file for a pi session id: from the listed sessions if this is
// the selected project, else from the session dir (`session_dir`, or the
// project's dir in pi's store). Temp-allocated; "" = not found.
find_session_file :: proc(p: Project, pi_session_id: string, session_dir := "") -> string {
	dir := session_dir != "" ? session_dir : p.dir
	if session_dir == "" && p.id == state.selected_project do for s in state.sessions do if s.id == pi_session_id do return strings.clone(s.path, context.temp_allocator) // (the list may go while the window is waited for)
	if dir == "" do dir = pi_store_dir(p.cwd)
	files, err := os.read_all_directory_by_path(dir, context.temp_allocator)
	if err != nil do return ""
	return strings.clone(session_file_among(files, pi_session_id), context.temp_allocator)
}

// path = "" starts a new chat with `pi --session-id <id>`, so Deckhand knows
// which file it will be; otherwise resumes the file.
// extra: pi's flags for this start (the user's, harness_flags.odin), after Deckhand's.
open_new_session :: proc(p: Project, pi_session_id: string, path: string, cwd := "", session_dir := "", fork := "", extra: []string = nil, focus := true, caller := Caller{kind = .Internal}, expect_dev: u64 = 0, expect_ino: u64 = 0, no_fallback := false) -> (Result, bool) {
	tab := Tab{id = new_id(), kind = Pi_Tab{}, title = "pi"}
	// the bridge in this pi finds Deckhand with these (token = this tab, panel)
	env := socket_pi_env({kind = .Panel, tab_id = tab.id})
	// session_dir "": pi's own store, also for chats (`cd ~/Chats && pi --resume`)
	at := cwd != "" ? cwd : p.cwd // cwd: a worktree of the project
	if p.group == .Chats && !os.is_dir(p.cwd) {
		os.make_directory_all(p.cwd) // made on the first chat, with its instructions (folders.odin)
		chats_instructions_ensure(date_stamp())
	}
	if !start_pi(new_term(tab.id), &tab, pi_session_id, path, session_dir, at, env, extra, project_id = p.id, defaults = caller.kind == .UI && path == "" && fork == "", fork = fork, expect_dev = expect_dev, expect_ino = expect_ino, no_fallback = no_fallback) {
		socket_forget_tab(tab.id)
		drop_term(tab.id)
		return fail("could not start pi"), false
	}
	if len(extra) > 0 do tab.kind = Pi_Tab{extra = clone_strings(extra)}
	s := Open_Session {
		id                         = new_id(),
		pi_session_id              = strings.clone(pi_session_id),
		session_dir                = strings.clone(session_dir),
		session_file               = strings.clone(path), // "" for a new chat until its bridge reports it
		project_id                 = p.id,
		cwd                        = strings.clone(at),
		active_tab                 = tab.id,
	}
	append(&s.tabs, tab)
	session_panes_init(&s)
	append(&state.open_sessions, s)
	emit_session_opened(&state.open_sessions[len(state.open_sessions) - 1])
	if focus do focus_session(s.id, caller, reveal = true) // a new session: nothing restored in it to start
	return {ok = true, created_id = s.id}, true
}

// pi's flags for a read-only job (a job's `access: read`). What they
// limit is the model's tools: `--tools` with plain names allowlists built-in,
// extension and custom tools by name (one it does not name is never
// registered, so neither an extension's setActiveTools nor a transcript turns
// it on), so the model has no bash, edit or write. A plain allowlist keeps
// `mcp__*` tools, whatever registers them: `--exclude-tools 'mcp__*'` drops
// those and `--no-mcp` pi's built-in MCP. What they do not limit: installed
// extensions still load and run their own code (hooks such as agent_end,
// slash commands), and an extension tool named read, grep, find or ls replaces
// the built-in one. pi keeps the last `--tools`, so these go last in argv
// (job_argv). Needs pi PI_READONLY_MIN_PI (pi_readonly_too_old).
PI_READONLY_ARGS :: [?]string{"--tools", "read,grep,find,ls", "--exclude-tools", "mcp__*", "--no-mcp"}

// The oldest pi whose flags mean the above: `--no-mcp` and `*` patterns came in
// 1.0.4 (and `--tools` allowlists extension tools since 0.68.0).
PI_READONLY_MIN_PI :: "1.0.4"
PI_READONLY_JOB_TOO_OLD :: "Read-only jobs need pi " + PI_READONLY_MIN_PI + " or newer; update pi or give the job full access"

// pi's version on disk (hot reload's look at its package.json) is known and
// older than PI_READONLY_MIN_PI. Unknown or unparsable: false (allowed).
pi_readonly_too_old :: proc() -> bool {
	v, ok := semver_parse(state.reload.pi_version)
	if !ok do return false
	min, _ := semver_parse(PI_READONLY_MIN_PI)
	return semver_less(v, min)
}

// A new shell tab of s in pane `pane` (0: the focused one), started in cwd, not shown yet: its id,
// or why not.
// argv: what runs in place of the login shell (machine_login), title its tab's.
shell_tab_start :: proc(s: ^Open_Session, cwd: string, pane: u64 = 0, argv: []string = nil, title := "") -> (u64, string) {
	if s.machine != 0 do return 0, "this session runs on another machine" // never a local shell in it (machine_mirror.odin)
	if why := files_only_refusal(s, "a terminal"); why != "" do return 0, why // a Files session runs nothing (files_session.odin)
	tab := Tab{id = new_id(), kind = Shell_Tab{}, title = title != "" ? strings.clone(title) : fmt.aprintf("shell %d", max(1, len(s.tabs) - session_pinned_count(s) + 1))}
	if cwd != s.cwd do tab.cwd = strings.clone(cwd)
	id := pane_add_tab(s, tab, pane = pane).id // first: its terminal is sized to its pane (tab_rect)
	t := new_term(id)
	// a command (Log in…'s ssh) is never a shell at its prompt: busy (Held_Start.command, kept in tokens.json)
	if !term_start(t, argv != nil ? argv : {login_shell(), "-l"}, cwd, start = {kind = .Shell, command = argv != nil}) {
		drop_term(id)
		pane_tab_gone(s, id)
		for x, i in s.tabs do if x.id == id {
			delete(x.title)
			delete(x.cwd)
			ordered_remove(&s.tabs, i)
			break
		}
		return 0, "could not start the shell"
	}
	return id, ""
}

new_term :: proc(tab_id: u64) -> ^Term {
	t := new(Term)
	term_init(t, 80, 24)
	// size it to its pane before the child starts, so it sees the right grid (the window's
	// tab_rect; a tab not added yet: the focused pane's)
	window_term_fit(t, tab_id)
	terms[tab_id] = t
	return t
}

drop_term :: proc(tab_id: u64) {
	window_view_drop(tab_id) // its buffer, Markdown view, page or app (tab_views.odin)
	window_tab_facts_drop(tab_id) // what the window said of it (window.tab_facts)
	changes_drop(tab_id) // a Changes tab's view (changes.odin)
	if t := term_of(tab_id); t != nil {
		term_free(t)
		free(t)
		delete_key(&terms, tab_id)
	}
}

login_shell :: proc() -> string {
	shell := os.get_env("SHELL", context.temp_allocator)
	return shell != "" ? shell : "/bin/zsh"
}

// Login shells that do not take POSIX sh syntax (`fish -l -c 'for d in …; do'` fails), by name
// (a version suffix allowed: fish-3.7). Any other shell (zsh, bash, sh, dash, ksh…, and one
// Deckhand does not know) runs Deckhand's sh scripts itself, as it always has.
NON_POSIX_SHELLS :: [?]string{"fish", "nu", "nushell", "xonsh", "elvish", "tcsh", "csh", "pwsh", "pwsh-preview", "powershell", "ysh", "ion", "murex", "rc", "es"}

shell_is_posix :: proc(shell: string) -> bool {
	name := strings.trim_right(filepath.base(shell), "0123456789.-")
	for n in NON_POSIX_SHELLS do if name == n do return false
	return true
}

// argv that runs Deckhand's own sh script (PI_TAB_CMD, CLAUDE_TAB_CMD, a stand-in) with $0 = name;
// the caller appends the script's arguments ("$@"). A POSIX login shell runs it itself (`-l -c`:
// the login profile's PATH, as in a terminal); any other (fish, nushell, xonsh) would refuse sh
// syntax, so /bin/sh runs it, in the environment Deckhand took from the login shell at startup or
// at Refresh shell environment (login_env.odin), or the terminal's it was started from. Temp.
shell_script_argv :: proc(shell, script, name: string) -> [dynamic]string {
	argv := make([dynamic]string, context.temp_allocator)
	if shell_is_posix(shell) do append(&argv, shell, "-l", "-c", script, name)
	else do append(&argv, "/bin/sh", "-c", script, name)
	return argv
}

// pi, or why there is none (the shell's own "command not found" says too little).
// Not on PATH: pi's managed install ($PI_CODING_AGENT_DIR/bin, then
// ~/.pi/agent/bin; absolute folders only, never one relative to the project;
// pi_managed_path) runs, after a line saying where it was
// found and that PATH lacks it. Neither: what to do, exit 127 (dead_tab.odin).
PI_TAB_CMD :: `_pa=${PI_CODING_AGENT_DIR:-}; case "$_pa" in "~") _pa=$HOME;; "~/"*) _pa=$HOME/${_pa#"~/"};; esac; command -v pi >/dev/null 2>&1 || for d in "${_pa:+$_pa/bin}" "$HOME/.pi/agent/bin"; do case "$d" in /*) ;; *) continue;; esac; if [ -f "$d/pi" ] && [ -x "$d/pi" ]; then printf '%s\n' "Deckhand: pi is installed at $d/pi but is not on your login shell's PATH; starting it from there. Add $d to PATH in your shell's login profile (~/.zprofile for zsh) so other tools find it too."; PATH="$d:$PATH"; export PATH; break; fi; done; ` + HARNESS_FOUND_PI_SH + `command -v pi >/dev/null 2>&1 || { printf '%s\n' "pi was not found: it is not on your login shell's PATH:" "  $PATH" "nor in ~/.pi/agent/bin (pi's managed install)." "Install pi, or add its folder to PATH in your shell's login profile (~/.zprofile for zsh; for bash ~/.bash_profile if you have one, else ~/.profile), then open this tab again."; exit 127; }; exec pi "$@"`

// Test mode (DECKHAND_SCRIPT) fails closed: without a stand-in a tab runs this instead of the real
// pi or claude (docs/DEVELOPING.md "Test mode"). Deckhand's own log says so too (test_mode_refused).
// (Test builds only: a release build has no test mode, test_hooks.odin.)
when TEST_HOOKS {
	TEST_NO_PI_CMD :: `printf '%s\n' "Deckhand test mode: no DECKHAND_CMD; refusing to run the real pi (DECKHAND_REAL_PI=1 allows it)"; exit 127`
	TEST_NO_CLAUDE_CMD :: `printf '%s\n' "Deckhand test mode: no DECKHAND_CLAUDE_CMD; refusing to run the real claude"; exit 127`
}

// Deckhand runs a test script (autotest.odin): scenes, never the user's own session.
test_mode :: proc() -> bool {return hook_env(.Script) != ""}

// Said on Deckhand's stderr (the scene's log) whenever test mode refuses a real binary.
test_mode_refused :: proc(what: string) {
	log_f("Deckhand: test mode: refusing to run the real %s (no stand-in command set)\n", what)
}

// What a pi tab runs: DECKHAND_CMD (tests, benchmarks), else pi (PI_TAB_CMD); in test mode the
// real pi only with DECKHAND_REAL_PI=1 (real-pi scenes), else TEST_NO_PI_CMD.
pi_tab_cmd :: proc(bin := "") -> string {
	if c := hook_env(.Cmd); c != "" do return c
	when TEST_HOOKS {
		if test_mode() && hook_env(.Real_Pi) != "1" {
			test_mode_refused("pi")
			return TEST_NO_PI_CMD
		}
	}
	return strings.concatenate({harness_found_sh(bin), PI_TAB_CMD}, context.temp_allocator)
}

// Post-login-profile working directory & (dev, ino) verification guard for isolated worktree launches:
// runs after login profiles finish sourcing and immediately before `exec pi`, refusing mismatch with exit 78
// across both direct PTY and holder spawns (without bumping holder_rev).
when ODIN_OS == .Darwin {
	@(private = "package")
	EXPECT_CWD_STAT_SH :: `/usr/bin/stat -f '%d:%i' .`
} else {
	@(private = "package")
	EXPECT_CWD_STAT_SH :: `stat -c '%d:%i' .`
}
@(private = "package")
EXPECT_CWD_SH :: `if [ -n "${DECKHAND_EXPECT_CWD:-}" ] || [ -n "${DECKHAND_EXPECT_DEV_INO:-}" ]; then _dh_pwd=$(pwd -P 2>/dev/null) || _dh_pwd=""; _dh_di=$(` + EXPECT_CWD_STAT_SH + ` 2>/dev/null) || _dh_di=""; if [ "$_dh_pwd" != "$DECKHAND_EXPECT_CWD" ] || [ "$_dh_di" != "$DECKHAND_EXPECT_DEV_INO" ]; then printf '%s\n' "Deckhand: refusing to start pi: working directory mismatch (expected $DECKHAND_EXPECT_CWD [$DECKHAND_EXPECT_DEV_INO], got $_dh_pwd [$_dh_di])"; exit 78; fi; unset DECKHAND_EXPECT_CWD DECKHAND_EXPECT_DEV_INO _dh_pwd _dh_di; fi; `

// atlas: Atlas's start (its desk skill, through the same folder as its -e).
@(private = "file")
start_pi :: proc(t: ^Term, tab: ^Tab, pi_session_id, path, session_dir, cwd: string, env: []string, extra: []string = nil, fork := "", atlas := false, expect_dev: u64 = 0, expect_ino: u64 = 0, no_fallback := false, project_id: u64 = 0, defaults := false, restarting := false) -> bool {
	pi := Pi_Launch_Ctx{
		tab = tab, pi_session_id = pi_session_id, path = path, session_dir = session_dir, fork = fork, env = env,
		atlas = atlas, defaults = defaults, restarting = restarting, no_fallback = no_fallback,
		expect_dev = expect_dev, expect_ino = expect_ino, project_id = project_id,
	}
	ok, _ := harness_launch(.Pi, {t = t, tab_id = tab.id, cwd = cwd, args = extra, pi = &pi})
	return ok
}

// Runtime upkeep, not state changes: read every terminal (background tabs
// and sessions included), report exits as commands, shut down on exit.
pump_all :: proc() {
	for id, t in terms {
		term_pump(t)
		status_pump(id, t) // OSC 7501: the tab's new status, live records gone at exit (agent_status.odin)
		if !t.running {
			if id == harness_run.term_id do harness_run_exited(t.exit) // the checklist's install (harness_install.odin)
			else if _, tab, _ := find_tab(id); tab != nil && tab.status == .Running do run_command(Tab_Exited{tab_id = id, exit = t.exit})
		}
	}
}

close_all :: proc() {
	for _, t in terms do reader_stop_and_close(t)
}

// ---- Rescan on a worker thread ----

scan_thread: ^thread.Thread

// Sessions started outside Deckhand (pi or Claude Code in a terminal) show without a manual
// Rescan: the window coming to the front (window.facts active) or a paired browser attaching
// runs one, at most once every RESCAN_ON_ACTIVE since the last scan began, never while one runs.
// Test mode and unit tests: only when a test asks (rescan_on_active_tests).
RESCAN_ON_ACTIVE :: 3 * time.Minute
rescan_at: time.Tick // the last scan's start: the launch's (main.odin, serve.odin), each Rescan
when TEST_HOOKS {
	rescan_on_active_tests: bool
}

// True: a Rescan started.
rescan_when_active :: proc() -> bool {
	when TEST_HOOKS {
		if (ODIN_TEST || test_mode()) && !rescan_on_active_tests do return false
	}
	if scan_thread != nil do return false
	if rescan_at != {} && time.tick_since(rescan_at) < RESCAN_ON_ACTIVE do return false
	run_command(Rescan{}, {kind = .Internal})
	return scan_thread != nil
}

@(private = "file")
scan_worker :: proc(request_id: u64) {
	claude_scan_on_worker = true // a Codex pass may run here (claude_disk.odin)
	scan := new(Scan_Result)
	scan_projects(scan)
	inbox_submit(Rescan_Done{request_id = request_id, scan = scan}, {kind = .Internal})
}

// What the URL field's text becomes: a URL with a scheme Deckhand opens
// (http, https, file, about, deckhand-test: test fixtures) as is; a bare host
// ("example.com", "example.com/path", "example.com:8080") gets https://, a local
// one http://: localhost, 127.x, [::1], a private or tailnet IPv4 (10.x, 172.16-31.x,
// 192.168.x, 169.254.x, 100.64-127.x), and a one-word machine name with a port or a
// path ("nuc:3001", "nuc/": a LAN or tailnet host; a dev server rarely has TLS). A
// bare word alone, or anything with spaces, is not a web address: search is not
// built in yet (BROWSER.md §2.2). Pure.
browser_url_normalize :: proc(text: string, allocator := context.temp_allocator) -> (url: string, err: string) {
	t := strings.trim_space(text)
	if t == "" do return "", "type a web address"
	if strings.contains_any(t, " \t\n\r") do return "", "not a web address (search is not built in yet)"
	lower := strings.to_lower(t, context.temp_allocator)
	if lower == BROWSER_BLANK do return strings.clone(BROWSER_BLANK, allocator), ""
	if i := strings.index(lower, "://"); i > 0 {
		scheme := lower[:i]
		switch scheme {
		case "http", "https", "file", "deckhand-test":
			if len(t) == i + 3 do return "", "the address has nothing after ://"
			return strings.clone(t, allocator), ""
		}
		return "", fmt.tprintf("Deckhand does not open %s: addresses (http, https and file only)", scheme)
	}
	if strings.has_prefix(lower, "about:") || strings.has_prefix(lower, "javascript:") || strings.has_prefix(lower, "data:") || strings.has_prefix(lower, "mailto:") || strings.has_prefix(lower, "chrome:") {
		return "", fmt.tprintf("Deckhand does not open %s: addresses (http, https and file only)", lower[:strings.index_byte(lower, ':')])
	}
	// a bare host, maybe with a port and a path
	end := len(t)
	if k := strings.index_any(t, "/?#"); k >= 0 do end = k
	hostport := lower[:end]
	// user@host: never typed as a bare host here (127.0.0.1@evil.com is evil.com)
	if strings.contains_rune(hostport, '@') do return "", "not a web address (a user name before @ is not opened from here)"
	host := hostport
	if strings.has_prefix(host, "[") {
		// [::1]:8080
		k := strings.index_byte(host, ']')
		if k < 0 do return "", "not a web address"
		rest := host[k + 1:]
		host = host[:k + 1]
		if rest != "" && !port_ok(rest) do return "", "not a web address"
	} else if k := strings.index_byte(host, ':'); k >= 0 {
		if !port_ok(host[k:]) do return "", "not a web address (search is not built in yet)"
		host = host[:k]
	}
	if host == "" do return "", "not a web address"
	local := host == "localhost" || strings.has_suffix(host, ".localhost") || host == "[::1]" || strings.has_prefix(host, "127.") || private_ipv4(host)
	// a one-word machine name (LAN, tailnet) counts only with a port or a path: "nuc" alone could be a search
	if !local && !strings.contains_rune(host, '.') && len(host) <= 63 && (len(hostport) > len(host) || end < len(t)) {
		local = host[0] != '-' && host[len(host) - 1] != '-'
		for r in host do if !(r >= 'a' && r <= 'z' || r >= '0' && r <= '9' || r == '-') do local = false
	}
	if !local {
		// letters, digits, - and . with a dot inside and a top-level part of letters (or an IPv4 address)
		if !strings.contains_rune(host, '.') || strings.has_prefix(host, ".") || strings.has_suffix(host, ".") do return "", "not a web address (search is not built in yet)"
		for r in host do if !(r >= 'a' && r <= 'z' || r >= '0' && r <= '9' || r == '-' || r == '.' || r > 0x7f) do return "", "not a web address (search is not built in yet)"
		tld := host[strings.last_index_byte(host, '.') + 1:]
		ipv4 := true
		for r in host do if !(r >= '0' && r <= '9' || r == '.') do ipv4 = false
		if !ipv4 {
			for r in tld do if r >= '0' && r <= '9' do return "", "not a web address (search is not built in yet)"
			if len(tld) < 2 do return "", "not a web address (search is not built in yet)"
		}
	}
	return strings.concatenate({local ? "http://" : "https://", t}, allocator), ""

	// 10.x, 172.16-31.x, 192.168.x, 169.254.x and 100.64-127.x (CGNAT: a tailnet's), four numbers 0-255
	private_ipv4 :: proc(h: string) -> bool {
		n: [4]int
		parts := strings.split(h, ".", context.temp_allocator)
		if len(parts) != 4 do return false
		for p, i in parts {
			if len(p) == 0 || len(p) > 3 do return false
			for r in p {
				if r < '0' || r > '9' do return false
				n[i] = n[i] * 10 + int(r - '0')
			}
			if n[i] > 255 do return false
		}
		return n[0] == 10 || n[0] == 172 && n[1] >= 16 && n[1] <= 31 || n[0] == 192 && n[1] == 168 || n[0] == 169 && n[1] == 254 || n[0] == 100 && n[1] >= 64 && n[1] <= 127
	}

	port_ok :: proc(s: string) -> bool {
		// ":" then 1-5 digits
		if len(s) < 2 || len(s) > 6 || s[0] != ':' do return false
		for r in s[1:] do if r < '0' || r > '9' do return false
		return true
	}
}
