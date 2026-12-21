package core

// Mod caller identity, capabilities, and mod.* command namespace (#191 item 3).
//
// Security boundaries:
// - Caller_Kind.Mod carries mod_id and mod_caps bound strictly at token mint/lookup time
//   in socket.odin (never supplied by the caller in JSON).
// - Hard ceiling: .User, .User_Here, .Internal, .Bridge, .Claude, .Report, and .User_Control
//   commands are NEVER grantable to .Mod, even with every Mod_Cap bit set.
// - Fail-closed capability mapping: every .Query, .Anyone, and .Own_Session command must be
//   explicitly mapped in mod_cap_for_command; unmapped commands are refused for .Mod.
// - "A mod acts as itself": UI clicks on mod items send mod.action{mod_id, action_id}, which
//   emits a mod.action event and NEVER executes an arbitrary core command under .UI authority.
// - Default redaction: Mod_Command (mod.<id>.*) logs ONLY its type and args_bytes in
//   command_json and event_json, never raw args.

import "core:fmt"
import "core:strings"
import "core:time"

MOD_ID_MAX :: 48
MOD_ARGS_MAX :: 64 * 1024 // 64 KiB cap on Mod_Command.args

// Capabilities grantable to a Caller_Kind.Mod token.
Mod_Cap :: enum u8 {
	Display,         // styling, layout, display-only mod.<id>.* commands
	Read_State,      // read-only queries (get_state, list_commands, describe, memory_search, memory_open, ...)
	Focus,           // focus/navigation actions (focus_session, focus_tab, focus_pane, zoom_pane, ...)
	Send_Text,       // sending text/prompts into tabs (send_text, pi_prompt, claude_prompt, ...)
	Run_Process,     // opening/closing sessions/tabs/panes, running/stopping jobs
	File_Write,      // file & project mutations (create_file, create_dir, rename_path, delete_path, fs_copy, ...)
	Network,         // browser navigation / read / act commands
	Harness_Overlay, // future harness-rule overlay commands
	Exec,            // running any command on this Mac (mod_exec.odin): always needs the user's approval
}

Mod_Caps :: bit_set[Mod_Cap]

MOD_CAPS_ALL :: Mod_Caps{.Display, .Read_State, .Focus, .Send_Text, .Run_Process, .File_Write, .Network, .Harness_Overlay, .Exec}

mod_cap_from_name :: proc(name: string) -> (Mod_Cap, bool) {
	for cap in Mod_Cap {
		if enum_wire_name(cap) == name do return cap, true
	}
	return .Display, false
}

// Generic command in the mod.<mod_id>.<action> namespace.
// cmd_type is written as the top-level JSON "type" (never a duplicate field).
// args is raw JSON (object), capped at MOD_ARGS_MAX, and ALWAYS redacted to args_bytes
// in command_json and event_json (preserved only in command_wire_json).
Mod_Command :: struct {
	cmd_type: string `cmd:"-"`,
	args:     string `cmd:"omit,codec=raw"`,
}

// UI-clickable mod action dispatch (type = "mod.action", who = .Anyone).
// Never executes a core command under .UI authority; validates mod_id/action_id and emits
// a Mod_Action_Event so the mod host acts under its own .Mod token and mod_caps.
Mod_Action :: struct {
	mod_id:      string,
	action_id:   string,
	payload_len: int `cmd:"omit,max=65536,nonneg"`,
}

// Event emitted when mod.action or mod_panel_action runs: routed to subscribers / mod host.
Mod_Action_Event :: struct {
	seq:         u64,
	mod_id:      string,
	action_id:   string,
	panel_id:    string,
	session_id:  u64,
	payload_len: int,
	caller:      Caller_Kind,
	ts:          time.Time,
}

// Validates a mod_id or mod action name: [a-z0-9][a-z0-9_-]{0,47} (no dots, slashes, spaces).
mod_id_ok :: proc(s: string) -> bool {
	if len(s) == 0 || len(s) > MOD_ID_MAX do return false
	for i in 0 ..< len(s) {
		c := s[i]
		is_alnum := (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9')
		if i == 0 {
			if !is_alnum do return false
		} else {
			if !is_alnum && c != '_' && c != '-' do return false
		}
	}
	return true
}

// Parses and validates a mod.<mod_id>.<action> command type.
// Anti-shadowing: refuses any name that matches a core command in COMMAND_SPECS.
mod_command_parse_type :: proc(t: string) -> (mod_id, action: string, ok: bool) {
	if !strings.has_prefix(t, "mod.") do return "", "", false
	if command_spec(t) != nil do return "", "", false // never shadow a core command
	rest := t[4:]
	dot := strings.index_byte(rest, '.')
	if dot <= 0 || dot >= len(rest) - 1 do return "", "", false
	m := rest[:dot]
	a := rest[dot + 1:]
	if strings.index_byte(a, '.') >= 0 do return "", "", false
	if !mod_id_ok(m) || !mod_id_ok(a) do return "", "", false
	return m, a, true
}

// Commands with who in {.Anyone, .Own_Session, .Query} that are explicitly DENIED to .Mod
// even when all Mod_Caps are set.
MOD_DENIED_COMMANDS := [?]string {
	"quit",
	// services (services_run.odin): a mod's own come with the service cap in P5
	// (docs/plans/mods-and-services.md §4.6); service_save, service_delete and service_logs are User_Here
	"service_list", "service_start", "service_stop", "service_restart",
	// the core's documents (doc_service.odin): a file's text and its edits, not a mod's (W07)
	"doc_open", "doc_edit", "doc_save", "doc_reload", "doc_keep", "doc_compare", "doc_undo", "doc_redo", "doc_close",
	"set_home",
	"start_home",
	"copy_selection",
	"copy_path",
	"reveal_in_finder",
	"cancel_confirmation",
	"ledger_list",
	"ledger_check",
	"memory_note", "memory_timeline", "memory_nap",
	"memory_write",
	"remember",
	"memory_loaded",
	"skill_list",
	"skill_write",
	"skill_lint",
	"skill_record_use",
	"memory_recall",
	"mod_list",
	"mod_check",
	"mod_propose",
	"harness_overlay_list",
	"memory_sessions",
	"memory_read_session",
	"memory_query",
	"memory_describe",
	"pi_tab_open",
	"pi_tab_status",
	"pi_tab_send",
	"pi_tab_close",
	// Native cross-harness peer messaging (peer_mail.odin): strictly refused to .Mod.
	"peer_list",
	"peer_send",
	"peer_ask",
	"peer_wait",
	"peer_reply",
	"peer_cancel",
	"peer_pending",
	"peer_read",
	"instructions_get",
	"instructions_set",
	"instructions_adopt",
	"adoption_list",
	"subagent_profiles_get",
	"skills_inventory",
	"skill_set_scope",
	"skill_trust_assets",
	"skill_adopt",
	"skills_adopt_all",
	"skills_trust_all",
	"catalog_list",
	// the Mods page (mod_open.odin): a mod neither opens a card's details nor clicks one (mod_open
	// is the user's, above a mod's ceiling already)
	"set_page_detail",
	"mod_open",
}

// Returns whether `who` is within the hard ceiling for Caller_Kind.Mod.
// .User, .User_Here, .Internal, .Bridge, .Claude, .Report, .User_Control are ALWAYS refused.
mod_who_allowed :: proc(who: Command_Who) -> bool {
	#partial switch who {
	case .Query, .Anyone, .Own_Session:
		return true
	}
	return false
}

// Fail-closed mapping from a core wire command to the Mod_Cap required for Caller_Kind.Mod.
// Returns (cap, true) only for explicitly allowed commands; returns ({}, false) for every
// hard-ceiling, explicitly denied, or unknown command.
mod_cap_for_command :: proc(type: string, who: Command_Who) -> (cap: Mod_Cap, allowed: bool) {
	if !mod_who_allowed(who) do return {}, false
	switch type {
	// .Read_State: read-only queries
	case "get_state", "list_commands", "describe", "list_worktrees", "job_list", "job_runs", "job_run_report",
	     "memory_search", "memory_open",
	     "editor_state", "list_dir", "find_files", "changes_list", "notifications_list",
	     "session_info", "app_declared", "app_events", "app_screenshot",
	     "pi_wait_idle", "claude_wait_idle", "harness_capabilities":
		return .Read_State, true

	// .Focus: opening/focusing views, sessions, tabs, panes
	case "select_project", "focus_session", "focus_tab", "focus_pane", "zoom_pane",
	     "next_needing_you", "set_panel", "set_panel_collapsed", "set_focus",
	     "open_file", "show_file", "markdown_open", "changes_open", "diff_file",
	     "goto", "keep_tab", "job_open":
		return .Focus, true

	// .Display: visual appearance, layout, sidebar presentation, mod.<id>.* commands, mod surfaces
	case "mod.command", "mod_register_action", "mod_report_error", "mod_ui_prompt",
	     "mod_panel_set", "mod_panel_remove", "bar.set", "bar.remove",
	     "mod_style_set", "mod_style_clear", "notify_post",
	     "set_layout", "set_theme", "set_appearance", "set_reduce_motion", "set_dim_panes",
	     "set_text_size", "set_terminal_text_size", "set_pinned", "set_hidden", "set_sort",
	     "set_unread", "set_sidebar_folded", "set_row_expanded", "set_filter", "set_left_tab",
	     "set_wrap", "files_expand", "files_collapse_all", "files_reveal", "files_set_root",
	     "set_files_filter", "markdown_view", "markdown_scroll", "app_inspect", "job_mark_read":
		return .Display, true

	// .Send_Text: typing/sending prompts or input into tabs
	case "send_text", "pi_prompt", "claude_prompt", "comments_send_now", "app_input":
		return .Send_Text, true

	// .Run_Process: creating/closing/restarting sessions, tabs, panes, jobs, apps
	case "new_chat", "new_shell_tab", "open_session", "close_tab", "close_session",
	     "split_pane", "close_pane", "move_tab", "set_split", "equalize_panes",
	     "job_run_now", "job_stop", "jobs_pause",
	     "new_claude_tab", "new_claude_session", "claude_resume", "claude_restart",
	     "claude_restart_changed", "pi_restart", "pi_reload", "pi_reload_all",
	     "worktree_session", "new_app_tab", "app_restart", "app_close", "app_call",
	     "rescan", "memory_rebuild":
		return .Run_Process, true

	// .File_Write: file and project mutations
	case "create_file", "create_dir", "rename_path", "delete_path", "fs_copy",
	     "save_file", "reload_file", "keep_buffer", "job_create", "job_delete",
	     "add_project", "rename_project", "pi_rename", "claude_rename",
	     "comment_edit", "comment_delete", "comment_resolve", "comments_clear":
		return .File_Write, true

	// .Network: browser navigation, reading, and interaction
	case "browser_open", "browser_navigate", "browser_back", "browser_forward",
	     "browser_reload", "browser_stop", "browser_tabs", "browser_read",
	     "browser_screenshot", "browser_wait", "browser_console", "browser_network",
	     "browser_comments", "browser_click", "browser_type", "browser_press",
	     "browser_scroll", "browser_select", "browser_hover", "browser_upload",
	     "markdown_link":
		return .Network, true

	// .Harness_Overlay: harness-rule overlay mutations
	case "harness_overlay_set", "harness_overlay_remove":
		return .Harness_Overlay, true

	// .Exec: running any command on this Mac (mod_exec.odin)
	case "mod_exec", "mod_exec_status", "mod_exec_cancel":
		return .Exec, true
	}
	return {}, false
}

// Resolves effective capabilities for a .Mod caller.
// For socket-minted tokens (mod_token_id != 0), consults live token state so revocation
// and capability downgrades take effect immediately even for queued commands or parked confirmations.
mod_caller_effective_caps :: proc(caller: Caller) -> (caps: Mod_Caps, alive: bool) {
	if caller.kind != .Mod || !mod_id_ok(caller.mod_id) do return {}, false
	if caller.mod_token_id != 0 {
		live, ok := socket_mod_token_live(caller.mod_token_id)
		if !ok do return {}, false
		return live & caller.mod_caps, true
	}
	return caller.mod_caps, true
}

// Whether a .Mod caller is permitted to run a command with the given spec.
mod_caller_allows_spec :: proc(caller: Caller, spec: Command_Spec) -> bool {
	caps, alive := mod_caller_effective_caps(caller)
	if !alive do return false
	// every mod reports its own errors, whatever it holds: core's 3 strikes count them all
	// (caller_may refuses a report naming another mod)
	if spec.type == "mod_report_error" do return true
	cap, ok := mod_cap_for_command(spec.type, spec.who)
	if !ok do return false
	return cap in caps
}

// What a mod's card says its capabilities (pending or approved, by name) allow beyond the list
// itself ("" = nothing more): exec can run any command, so the card says so in words.
mod_cap_warning :: proc(lists: ..[]string) -> string {
	for caps in lists do for c in caps do if c == enum_wire_name(Mod_Cap.Exec) do return "Can run any command on this Mac"
	return ""
}

// Formats a Mod_Caps bitset as a JSON array of capability names (temp allocator).
mod_caps_json :: proc(caps: Mod_Caps, allocator := context.temp_allocator) -> string {
	b := strings.builder_make(allocator)
	strings.write_byte(&b, '[')
	n := 0
	for c in Mod_Cap {
		if c not_in caps do continue
		if n > 0 do strings.write_byte(&b, ',')
		json_quote(&b, enum_wire_name(c))
		n += 1
	}
	strings.write_byte(&b, ']')
	return strings.to_string(b)
}

// Handler for Mod_Command (mod.<mod_id>.<action>).
mod_command_apply :: proc(c: Mod_Command, caller: Caller) -> (Result, bool) {
	mod_id, action, ok := mod_command_parse_type(c.cmd_type)
	if !ok do return fail("invalid mod command type"), false
	if caller.kind == .Mod && mod_id != caller.mod_id do return fail("not allowed for this caller"), false
	if len(c.args) > MOD_ARGS_MAX do return fail("mod command args exceed 64 KiB limit"), false
	return {
		ok   = true,
		data = fmt.tprintf(`{{"mod_id":"%s","action":"%s","args_bytes":%d}}`, mod_id, action, len(c.args)),
	}, false
}

// Handler for Mod_Action (mod.action).
// Never executes an embedded core command; validates mod_id and action_id and emits Mod_Action_Event.
mod_action_apply :: proc(c: Mod_Action, caller: Caller) -> (Result, bool) {
	if !mod_id_ok(c.mod_id) do return fail("invalid mod_id"), false
	if !mod_id_ok(c.action_id) do return fail("invalid action_id"), false
	if c.payload_len < 0 || c.payload_len > MOD_ARGS_MAX do return fail("invalid payload_len"), false
	mod_host_note_user_action(c.mod_id)
	mod_host_record_use(c.mod_id, 0, false)
	emit_event(Mod_Action_Event{
		mod_id      = c.mod_id,
		action_id   = c.action_id,
		payload_len = c.payload_len,
		caller      = caller.kind,
		ts          = time.now(),
	})
	return {
		ok   = true,
		data = fmt.tprintf(`{{"mod_id":"%s","action_id":"%s","payload_len":%d}}`, c.mod_id, c.action_id, c.payload_len),
	}, false
}
