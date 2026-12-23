package core

// The authority matrix (tests/authority/matrix.golden): every command by every kind of caller,
// through run_command with authority_probing on, so its gate (job_caller_refusal, caller_may)
// answers and nothing runs. A row is one Command variant as cg_sample's zero sample has it, its
// ids the fixtures' (tab 101 in session 5 of project 1); a variant row sets the fields the gate
// reads too (another mod's namespace, a memory query's scope). A cell:
//   Y  the gate let it through (the probe's answer)
//   .  the gate refused it: "not allowed for this caller" (service_logs: SERVICE_LOGS_MAC_ONLY)
// Anything else answered is the test's failure: the probe or the gate moved. The mod column is
// the one Mod_Cap that lets a mod holding only it send the command (. none). A memory or atlas
// query's row names its project (project 1 is tab 101's: `.` for panel2 is "another project's");
// the scope section after the matrix runs those queries by the callers their scope reads, with
// two projects unlinked and linked.
// am_invariants holds what no golden update may loosen (it fails while one is written too).
// The run's text is in build/authority/matrix.out; DECKHAND_GOLDEN_UPDATE=1 writes it over the
// golden: read the diff, and say in the pull request why it changed.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:reflect"
import "core:strconv"
import "core:strings"
import "core:testing"

// A release build (-define:DECKHAND_TEST_HOOKS=false) compiles _test files too, and the probe
// exists only with the test hooks: the whole file is behind them.
when TEST_HOOKS {

@(private = "file")
Am_Col :: struct {
	name:     string,
	caller:   Caller,
	link_hub: bool, // the window attached is another machine's (window_link_hub), the caller plain
}

@(private = "file")
AM_COLS := [?]Am_Col {
	{name = "ui", caller = {kind = .UI}},
	{name = "hub", caller = {kind = .UI, hub = true}}, // the user at another machine's window
	{name = "web", caller = {kind = .UI, web = true}}, // a paired browser
	{name = "ctl", caller = {kind = .Control}},
	{name = "ctlhub", caller = {kind = .Control, hub = true}}, // Atlas at another machine
	{name = "script", caller = {kind = .Script}},
	{name = "int", caller = {kind = .Internal}},
	{name = "none", caller = {}},
	{name = "panel", caller = {kind = .Panel, tab_id = 101}}, // a pi tab's bridge, the row's tab its own
	{name = "panel2", caller = {kind = .Panel, tab_id = 201}}, // a pi tab's bridge, another tab's
	{name = "claude", caller = {kind = .Panel, tab_id = 101, claude = true}},
	{name = "claude2", caller = {kind = .Panel, tab_id = 201, claude = true}},
	{name = "atlas", caller = {kind = .Panel, tab_id = 901}}, // a tab of the Home session
	{name = "app", caller = {kind = .App, tab_id = 101}},
	{name = "host", caller = {kind = .Tab_Host, tab_id = 101}},
	{name = "modall", caller = {kind = .Mod, mod_id = "sample", mod_caps = MOD_CAPS_ALL}},
	{name = "lhub", caller = {kind = .UI}, link_hub = true}, // the user at another machine, by the link alone
}

// The callers a memory query's scope reads (memory_caller_may_scoped_query).
@(private = "file")
AM_SCOPE_COLS := [?]Am_Col {
	{name = "panel", caller = {kind = .Panel, tab_id = 101}},
	{name = "panel2", caller = {kind = .Panel, tab_id = 201}}, // project 2's
	{name = "panel0", caller = {kind = .Panel}},
	{name = "panelx", caller = {kind = .Panel, tab_id = 999}}, // no such tab
	{name = "atlas", caller = {kind = .Panel, tab_id = 901}}, // Home's first tab
	{name = "clhome", caller = {kind = .Panel, tab_id = 902, claude = true}}, // a Claude tab in Home
	{name = "ctl", caller = {kind = .Control}},
	{name = "ctl101", caller = {kind = .Control, tab_id = 101}}, // control bound to a project tab
	{name = "ctlhome", caller = {kind = .Control, tab_id = 901}}, // ...to Home's
	{name = "mod101", caller = {kind = .Mod, mod_id = "sample", mod_caps = MOD_CAPS_ALL, tab_id = 101}}, // deckhand do in a tab
	{name = "script", caller = {kind = .Script}},
}

// The services section's extra column: a job run's connection, a control caller whose job run
// is live (docs/plans/mods-and-services.md §4.6).
@(private = "file")
AM_JOB_REF :: 7_301

// The scope rows: each query by project (0: the default), every project and another account.
@(private = "file")
AM_SCOPE := [?]Am_Variant {
	{"", "project_id", "0"},
	{"", "project_id", "1"},
	{"", "project_id", "2"},
	{"", "all_projects", "true"},
	{"", "account", "other"},
}

// Fields the gate reads, set on rows of these types: TYPE{FIELD=VALUE}.
@(private = "file")
Am_Variant :: struct {
	type, field, value: string,
}

@(private = "file")
AM_VARIANTS := [?]Am_Variant {
	{"mod.command", "cmd_type", "mod.other.ping"},
	{"mod.command", "cmd_type", "mod.sample"}, // no action: not a mod command's type
	{"memory_search", "all_accounts", "true"},
	{"memory_search", "all_projects", "true"},
	{"memory_search", "account", "other"},
	{"memory_search", "project_id", "2"},
	{"memory_sessions", "all_accounts", "true"},
	{"memory_sessions", "all_projects", "true"},
	{"memory_sessions", "account", "other"},
	{"memory_sessions", "project_id", "2"},
	{"memory_query", "all_accounts", "true"},
	{"memory_query", "all_projects", "true"},
	{"memory_query", "account", "other"},
	{"memory_query", "project_id", "2"},
	{"memory_describe", "all_accounts", "true"},
	{"memory_describe", "account", "other"},
	{"memory_describe", "project_id", "2"},
	{"instruction_plan", "apply", "true"},
}

// Sets the top-level field of cmd's variant by its name, from text; false if it has none.
@(private = "file")
am_set :: proc(cmd: ^Command, field, value: string) -> bool {
	v := reflect.get_union_variant(cmd^)
	st, ok := runtime.type_info_base(type_info_of(v.id)).variant.(runtime.Type_Info_Struct)
	if !ok do return false
	for k in 0 ..< int(st.field_count) do if st.names[k] == field {
		p := rawptr(uintptr(v.data) + st.offsets[k])
		switch st.types[k].id {
		case u64:    (^u64)(p)^, _ = strconv.parse_u64(value)
		case bool:   (^bool)(p)^ = value == "true"
		case string: (^string)(p)^ = value
		case:        return false
		}
		return true
	}
	return false
}

// The cell: Y, ., or what else answered (the test fails). A refusal changes nothing.
@(private = "file")
am_cell :: proc(t: ^testing.T, row: string, cmd: Command, caller: Caller, link_hub := false) -> string {
	v := state.version
	@(static) hub_link: Window_Link
	hub_link = {hub = true}
	old := window_link_swap_for_test(link_hub ? &hub_link : nil)
	r := run_command(cmd, caller)
	window_link_swap_for_test(old)
	testing.expectf(t, state.version == v, "%s as %v: State changed", row, caller.kind)
	if r.ok && r.data == AUTHORITY_PROBED do return "Y"
	if !r.ok && (r.error == "not allowed for this caller" || (r.error == SERVICE_LOGS_MAC_ONLY && command_type(cmd) == "service_logs")) do return "."
	testing.expectf(t, false, "%s as %v: not the gate's answer: ok=%v error=%q", row, caller.kind, r.ok, r.error)
	return "?"
}

@(private = "file")
am_row :: proc(t: ^testing.T, b: ^strings.Builder, row: string, cmd: Command, cols: []Am_Col, mods := true) {
	spec := command_spec(command_type(cmd))
	fmt.sbprintf(b, "%-44s %-13s", row, spec != nil ? enum_wire_name(spec.who) : "(no spec)")
	cells := make(map[string]string, context.temp_allocator)
	for c in cols {
		cell := am_cell(t, row, cmd, c.caller, c.link_hub)
		cells[c.name] = cell
		fmt.sbprintf(b, " %s%s", cell, strings.repeat(" ", max(len(c.name) - len(cell), 0), context.temp_allocator))
	}
	if !mods {
		trimmed := strings.trim_right(strings.to_string(b^), " ")
		resize(&b.buf, len(trimmed))
		strings.write_byte(b, '\n')
		return
	}
	caps := make([dynamic]string, context.temp_allocator)
	for cap in Mod_Cap {
		if am_cell(t, row, cmd, {kind = .Mod, mod_id = "sample", mod_caps = {cap}}) == "Y" do append(&caps, enum_wire_name(cap))
	}
	cells["mod"] = len(caps) == 0 ? "." : "Y"
	fmt.sbprintf(b, " %s\n", len(caps) == 0 ? "." : strings.join(caps[:], "+", context.temp_allocator))
	if testing.expectf(t, spec != nil, "%s has no authority spec", row) do am_invariants(t, row, cmd, spec.who, cells)
}

// What no golden update may loosen: nobody's caller and an app's program send nothing; another
// machine never sends this Mac's user's commands; agents, scripts, tabs, apps, pages and mods never
// send the user's or Deckhand's own (the tab host its reports, TAB_HOST_COMMANDS, and those only);
// every machine_* command is this Mac's user's, and so are copy_control_token and AM_USER_HERE; a
// browser or another machine never sends a pi tab's reports (pi.session, pi.status).
@(private = "file")
am_invariants :: proc(t: ^testing.T, row: string, cmd: Command, who: Command_Who, cells: map[string]string) {
	refused :: proc(t: ^testing.T, row: string, cells: map[string]string, why: string, cols: ..string) {
		for c in cols do testing.expectf(t, cells[c] == ".", "%s: %s let through (%s)", row, c, why)
	}
	refused(t, row, cells, "nobody's, an app's program", "none", "app")
	switch row { // listed for whoever may send it: never a hub
	case "action_item_answer", "changes_select", "explorer_page", "search_project":
		testing.expectf(t, who == .User && cells["ui"] == "Y" && cells["web"] == "Y", "%s: local and paired users", row)
		refused(t, row, cells, "only the local or paired UI", "hub", "lhub", "int")
		for caller in ([]Caller{{kind = .UI}, {kind = .UI, web = true}, {kind = .UI, hub = true}}) {
			testing.expect_value(t, caller_may_list(caller, command_spec(row)^), !caller.hub)
			testing.expect_value(t, hello_method(caller, command_spec(row)^), !caller.hub)
		}
	}
	if who == .User_Here {
		refused(t, row, cells, "this Mac's user's", "hub", "ctlhub", "lhub")
		spec := command_spec(command_type(cmd))^
		testing.expectf(t, !hello_method({kind = .UI, hub = true}, spec), "%s: User_Here must not be advertised to hub UI", row)
		testing.expectf(t, hello_method({kind = .UI}, spec), "%s: User_Here must be advertised to local UI", row)
		// The browser's only exceptions are view state, Take back and panel actions.
		if row == "panel.action" {
			testing.expect(t, cells["web"] == "Y", "the paired user may act on Inspector rows")
		} else if row != "show_no_session" && row != "set_sidebar_view" && row != "set_files_hide_ignored" && row != "machine_connect" {
			refused(t, row, cells, "not a browser view command", "web")
		}
	}
	if who == .User_Control {
		hub_ui_ok := hub_ui_user_control_ok({kind = .UI}, command_type(cmd))
		if hub_ui_ok {
			testing.expectf(t, cells["hub"] == "Y" && cells["lhub"] == "Y", "%s: hub UI fan-out must be admitted", row)
			refused(t, row, cells, "user and local control only", "ctlhub", "script", "panel", "panel2", "claude", "claude2", "atlas", "host", "modall", "mod")
		} else {
			refused(t, row, cells, "user and local control only", "hub", "lhub", "ctlhub", "script", "panel", "panel2", "claude", "claude2", "atlas", "host", "modall", "mod")
		}
		spec := command_spec(command_type(cmd))^
		testing.expectf(t, hello_method({kind = .UI, hub = true}, spec) == hub_ui_ok, "%s: User_Control hub UI hello mismatch", row)
		testing.expectf(t, !hello_method({kind = .Control, hub = true}, spec), "%s: User_Control must not be in hub Control hello", row)
		testing.expectf(t, !hello_method({kind = .Control, job_run = AM_JOB_REF}, spec), "%s: User_Control must not be in job Control hello", row)
		testing.expectf(t, caller_may_list({kind = .UI, hub = true}, spec) == hub_ui_ok, "%s: User_Control hub UI list mismatch", row)
		testing.expectf(t, !caller_may_list({kind = .Control, hub = true}, spec), "%s: User_Control must not list for hub Control", row)
		testing.expectf(t, !caller_may_list({kind = .Control, job_run = AM_JOB_REF}, spec), "%s: User_Control must not list for job Control", row)
		testing.expectf(t, hello_method({kind = .UI}, spec) && hello_method({kind = .Control}, spec), "%s: User_Control must be in local UI/Control hello", row)
		testing.expectf(t, caller_may_list({kind = .UI}, spec) && caller_may_list({kind = .Control}, spec), "%s: User_Control must list for local UI/Control", row)
	}
	for name in WEB_REFUSED do if name == command_type(cmd) do refused(t, row, cells, "denied to browsers", "web")
	// Keep these owner gates even if a spec and its golden change together:
	// permanent purges are .User_Control (local Mac user + local non-job Atlas only, never web)
	// and always carry confirm = .Delete.
	switch row {
	case "skill_purge", "adoption_purge", "subagent_profile_purge":
		spec := command_spec(row)
		testing.expectf(t, who == .User_Control, "%s requires local user or local non-job control", row)
		testing.expectf(t, spec != nil && spec.confirm == .Delete, "%s must require .Delete confirmation", row)
		refused(t, row, cells, "permanent purges are Mac-only", "web")
	}
	// D16 agent access: the user's here, never another machine's, never an agent's (delegation.odin)
	if strings.has_prefix(row, "grant_") {
		testing.expectf(t, who == .User || who == .User_Here, "%s: agent access is the user's (who %v)", row, who)
		refused(t, row, cells, "agent access is this machine's user's", "hub", "ctlhub", "lhub")
	}
	if who == .User || who == .User_Here || who == .Internal {
		refused(t, row, cells, "the user's or Deckhand's", "ctl", "ctlhub", "script", "panel", "panel2", "claude", "claude2", "atlas", "modall", "mod")
	}
	if who == .User || who == .User_Here do refused(t, row, cells, "the user's", "host")
	if who == .Internal do refused(t, row, cells, "Deckhand's", "ui", "hub", "web", "lhub")
	listed := false
	for id in TAB_HOST_COMMANDS do if id == reflect.union_variant_typeid(cmd) do listed = true
	testing.expectf(t, (cells["host"] == "Y") == listed, "%s: the tab host sends TAB_HOST_COMMANDS and nothing else (host %s)", row, cells["host"])
	if strings.has_prefix(command_type(cmd), "machine_") do testing.expectf(t, who == .User_Here, "%s: a machine_* command is this Mac's user's (who %v)", row, who)
	if row == "copy_control_token" do testing.expectf(t, who == .User_Here, "%s: a control token is this Mac's user's (who %v)", row, who)
	for x in AM_USER_HERE do if row == x do testing.expectf(t, who == .User_Here, "%s: this Mac's user's, never a hub's or a browser's (who %v)", row, who)
	if who == .Report do refused(t, row, cells, "a pi tab's report", "hub", "lhub", "web")
	// a mod, whatever its caps: nothing above its ceiling, nothing denied to mods (mod_caller.odin)
	if who != .Query && who != .Anyone && who != .Own_Session do refused(t, row, cells, "above a mod's ceiling", "modall", "mod")
	for d in MOD_DENIED_COMMANDS do if d == command_type(cmd) do refused(t, row, cells, "denied to mods", "modall", "mod")
	// services (§4.6, P3): this Mac's, never another machine's; no tab agent, app or mod in P3;
	// saving, deleting, or reading logs of a service are local user + local non-job Atlas only
	// (the services section adds job runs)
	if strings.has_prefix(row, "service_") {
		refused(t, row, cells, "this Mac's services", "hub", "ctlhub", "lhub", "panel", "panel2", "claude", "claude2", "atlas", "app", "host", "modall", "mod", "none")
		ctl_only := row == "service_save" || row == "service_delete" || row == "service_logs"
		if ctl_only {
			testing.expectf(t, who == .User_Control, "%s: local user and local non-job Atlas only (who %v)", row, who)
			refused(t, row, cells, "local user and local non-job Atlas only", "web", "script")
			if v, ok := cells["scrlh"]; ok do testing.expectf(t, v == ".", "%s: scrlh let through", row)
			if v, ok := cells["ui"]; ok do testing.expectf(t, v == "Y", "%s: the user at this Mac refused", row)
			if v, ok := cells["ctl"]; ok do testing.expectf(t, v == "Y", "%s: local Atlas refused", row)
			if v, ok := cells["ctllh"]; ok do testing.expectf(t, v == "Y", "%s: local Atlas refused while a hub is attached", row)
		} else do testing.expectf(t, who == .Anyone, "%s: .Anyone plus refusals (who %v)", row, who)
		if job, ok := cells["job"]; ok do testing.expectf(t, job == ".", "%s: a job run let through", row)
		// a local script or Atlas is this Mac's while a hub is attached (Script: all)
		if !ctl_only do for col in ([]string{"ctllh", "scrlh"}) {
			if v, ok := cells[col]; ok do testing.expectf(t, v == "Y", "%s: %s refused while a hub is attached", row, col)
		}
	}
}

// What bounds what other machines and agents may do here (the confirmation policy, the pi jobs
// run, the folders, a job's sheet, the accounts new tabs start with, the session holder, update
// checks, notifications), a mod's prompt and the browser bars: this Mac's user's.
@(private = "file")
AM_USER_HERE := [?]string {
	"set_permission_level", "set_confirm_policy", "set_pi_path", "set_home_dir", "set_folder", "open_workspace", "forget_workspace",
	"add_claude_account", "set_claude_account_default", "add_antigravity_account", "set_antigravity_account_default",
	"holder_replace", "set_update_check", "set_notify", "mod_ui_prompt_reply",
	"browser_permission", "browser_dialog", "browser_upload_answer", "browser_popup", "browser_download", "browser_external", "browser_agent_take_over",
}

// AM_USER_HERE run for real (no probe) by a hub's caller, by this Mac's ui while a hub holds the
// link, and by a browser: each refused at the gate, and nothing changes (no setting, no file).
@(test)
user_here_refused_changes_nothing :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	settings_defaults()
	dir := tk_dir(t, "dh-uh")
	cmds := []Command {
		Set_Permission_Level{level = .Free},
		Set_Confirm_Policy{caller = .Control, class = .Delete, mode = .Auto},
		Set_Pi_Path{path = "/tmp/planted-pi"},
		Set_Home_Dir{path = dir},
		Set_Folder{kind = .Jobs, path = dir},
		Open_Workspace{path = dir},
		Forget_Workspace{path = dir},
		Add_Claude_Account{dir = dir, harness = .Claude},
		Set_Claude_Account_Default{account = dir, harness = .Claude},
		Add_Antigravity_Account{dir = dir},
		Set_Antigravity_Account_Default{account = dir},
		Holder_Replace{stop = true},
		Set_Update_Check{on = false},
		Set_Notify{on = false},
		Mod_UI_Prompt_Reply{request_id = 1, accepted = true},
		Browser_Permission{tab_id = 101, allow = true},
		Browser_Dialog{tab_id = 101, ok = true},
		Browser_Upload_Answer{tab_id = 101, allow = true},
		Browser_Popup{tab_id = 101, open = true},
		Browser_Download{download_id = 1, op = .Allow},
		Browser_External{tab_id = 101},
		Browser_Agent_Take_Over{tab_id = 101, on = true},
	}
	testing.expect_value(t, len(cmds), len(AM_USER_HERE))
	@(static) hub_link: Window_Link
	hub_link = {hub = true}
	Case :: struct {
		caller:   Caller,
		link_hub: bool,
	}
	for c in ([]Case{{{kind = .UI, hub = true}, false}, {{kind = .UI}, true}, {{kind = .UI, web = true}, false}}) {
		for cmd in cmds {
			v := state.version
			old := window_link_swap_for_test(c.link_hub ? &hub_link : nil)
			r := run_command(cmd, c.caller)
			window_link_swap_for_test(old)
			testing.expectf(t, !r.ok && (r.error == "not allowed for this caller" || (r.error == SERVICE_LOGS_MAC_ONLY && command_type(cmd) == "service_logs")), "%s as %v (link a hub's %v): %v", command_type(cmd), c.caller, c.link_hub, r)
			testing.expectf(t, state.version == v, "%s: State changed", command_type(cmd))
		}
	}
	testing.expect_value(t, state.settings.permission_level, Permission_Level.Balanced)
	testing.expect_value(t, state.settings.confirm[.Control][.Delete], Confirm_Mode.Ask)
	testing.expect_value(t, state.settings.pi_path, "")
	testing.expect(t, state.settings.home_dir != dir && state.settings.folders[.Jobs] != dir, "no folder moved")
	testing.expect(t, !state.settings.notify_off, "notifications still on")
	entries, _ := os.read_all_directory_by_path(dir, context.temp_allocator)
	testing.expectf(t, len(entries) == 0, "nothing written: %v", entries)
}

// What a hub's or a browser's caller is listed (list_commands, describe, the hellos' methods) is
// what the gate lets it send: never a pi tab's reports. This Mac's ui: listed.
@(test)
pi_reports_listed_as_allowed :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	@(static) hub_link: Window_Link
	hub_link = {hub = true}
	web := web_hello_data("Phone")
	for type in ([]string{"changes_select", "explorer_page", "search_project"}) {
		spec := command_spec(type)^
		testing.expectf(t, strings.contains(web, fmt.tprintf(`"%s"`, type)), "%s: in a browser's hello", type)
		old := window_link_swap_for_test(&hub_link)
		by_link := caller_may_list({kind = .UI}, spec)
		window_link_swap_for_test(old)
		testing.expectf(t, !by_link, "%s: listed for a hub by the link", type)
	}
	for type in ([]string{"pi.session", "pi.status", "memory_note", "memory_timeline", "memory_nap"}) {
		spec := command_spec(type)^
		testing.expectf(t, caller_may_list({kind = .UI}, spec) && hello_method({kind = .UI}, spec), "%s: this Mac's ui", type)
		testing.expectf(t, !caller_may_list({kind = .UI, hub = true}, spec), "%s: listed for a hub", type)
		testing.expectf(t, !caller_may_list({kind = .UI, web = true}, spec), "%s: listed for a browser", type)
		old := window_link_swap_for_test(&hub_link)
		by_link := caller_may_list({kind = .UI}, spec)
		window_link_swap_for_test(old)
		testing.expectf(t, !by_link, "%s: listed for a hub by the link", type)
		testing.expectf(t, !hello_method({kind = .UI, hub = true}, spec), "%s: in a hub's hello", type)
		testing.expectf(t, !strings.contains(web, fmt.tprintf(`"%s"`, type)), "%s: in a browser's hello: %s", type, web)
	}

	// set_permission_level (.User_Here): local UI only, never hub UI or web.
	perm_spec := command_spec("set_permission_level")^
	testing.expect(t, caller_may_list({kind = .UI}, perm_spec) && hello_method({kind = .UI}, perm_spec), "set_permission_level: local UI")
	testing.expect(t, !caller_may_list({kind = .UI, hub = true}, perm_spec) && !hello_method({kind = .UI, hub = true}, perm_spec), "set_permission_level: refused for hub UI")
	testing.expect(t, !caller_may_list({kind = .UI, web = true}, perm_spec) && !hello_method({kind = .UI, web = true}, perm_spec), "set_permission_level: refused for web UI")
	testing.expect(t, !strings.contains(web, `"set_permission_level"`), "set_permission_level absent from web hello")

	// .User_Control commands: admitted for local UI and local non-job Control (including ctllh),
	// excluded from hub UI, hub Control, lhub, and job runs in both caller_may_list and hello_method.
	for type in ([]string{"atlas_overview", "memory_list", "proposal_list", "rejection_list", "instruction_plan", "dry_dock_list", "service_logs", "reveal"}) {
		spec := command_spec(type)^
		testing.expectf(t, caller_may_list({kind = .UI}, spec) && hello_method({kind = .UI}, spec), "%s: local UI", type)
		testing.expectf(t, caller_may_list({kind = .Control}, spec) && hello_method({kind = .Control}, spec), "%s: local Control", type)
		testing.expectf(t, !caller_may_list({kind = .UI, hub = true}, spec) && !hello_method({kind = .UI, hub = true}, spec), "%s: hub UI refused", type)
		testing.expectf(t, !caller_may_list({kind = .Control, hub = true}, spec) && !hello_method({kind = .Control, hub = true}, spec), "%s: hub Control refused", type)
		testing.expectf(t, !caller_may_list({kind = .Control, job_run = AM_JOB_REF}, spec) && !hello_method({kind = .Control, job_run = AM_JOB_REF}, spec), "%s: job Control refused", type)
		old := window_link_swap_for_test(&hub_link)
		ui_lhub := caller_may_list({kind = .UI}, spec)
		ctl_lhub := caller_may_list({kind = .Control}, spec)
		window_link_swap_for_test(old)
		testing.expectf(t, !ui_lhub, "%s: lhub UI refused", type)
		testing.expectf(t, ctl_lhub, "%s: ctllh local Control preserved while hub attached", type)
	}
}

@(test)
authority_matrix :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	settings_defaults()
	append(&state.projects, Project{id = 1, cwd = strings.clone("/tmp/proj"), label = strings.clone("proj")})
	append(&state.projects, Project{id = 2, cwd = strings.clone("/tmp/other"), label = strings.clone("other")})
	tr_session(5, "five", "101:pi.idle", project = 1)
	tr_session(6, "six", "201:pi.idle", project = 2)
	home := tr_session(9, "home", "901:pi.idle", project = 1)
	home.home = true
	append(&home.tabs, Tab{id = 902, kind = Agent_Tab{harness = .Claude}, title = strings.clone("claude"), status = .Running})
	authority_probing = true
	defer authority_probing = false

	b := strings.builder_make()
	defer strings.builder_destroy(&b)
	strings.write_string(&b, "# tests/authority/matrix.golden: src/core/authority_matrix_test.odin says how it is made\n")
	covered: bit_set[Caller_Kind]
	for c, i in AM_COLS {
		x := c.caller
		covered += {x.kind}
		for prev in AM_COLS[:i] do testing.expectf(t, prev.name != c.name, "duplicate column %s", c.name)
		fmt.sbprintf(&b, "# %-8s %v", c.name, x.kind)
		if x.tab_id != 0 do fmt.sbprintf(&b, " tab %d", x.tab_id)
		if x.claude do strings.write_string(&b, " claude")
		if x.hub do strings.write_string(&b, " hub")
		if c.link_hub do strings.write_string(&b, ", its window's link a hub's")
		if x.web do strings.write_string(&b, " web")
		if x.kind == .Mod do strings.write_string(&b, " every cap")
		strings.write_byte(&b, '\n')
	}
	testing.expect_value(t, covered, ~bit_set[Caller_Kind]{})
	testing.expect_value(t, MOD_CAPS_ALL, ~Mod_Caps{})
	strings.write_string(&b, "# mod      Mod (mod_id sample) holding only this cap\n")
	fmt.sbprintf(&b, "%-44s %-13s", "# command", "who")
	for c in AM_COLS do fmt.sbprintf(&b, " %s", c.name)
	strings.write_string(&b, " mod\n")
	u := runtime.type_info_base(type_info_of(Command)).variant.(runtime.Type_Info_Union)
	scoped := make([dynamic]Command, context.temp_allocator)
	rows := make(map[string]bool, context.temp_allocator)
	for variant, i in u.variants {
		cmd := cg_sample(i, 0)
		testing.expect_value(t, reflect.union_variant_typeid(cmd), variant.id)
		am_set(&cmd, "tab_id", "101")
		am_set(&cmd, "session", "5")
		am_set(&cmd, "project_id", "1")
		am_set(&cmd, "cmd_type", "mod.sample.ping")
		name := command_type(cmd)
		testing.expectf(t, name not_in rows, "duplicate command row %s", name)
		rows[name] = true
		scope := false
		for v in AM_VARIANTS do scope ||= v.type == name && v.field == "project_id"
		if scope do append(&scoped, cmd)
		am_row(t, &b, scope ? fmt.tprintf("%s{{project_id=1}}", name) : name, cmd, AM_COLS[:])
		for v in AM_VARIANTS do if v.type == name {
			x := cmd
			testing.expectf(t, am_set(&x, v.field, v.value), "%s has no field %s", name, v.field)
			am_row(t, &b, fmt.tprintf("%s{{%s=%s}}", name, v.field, v.value), x, AM_COLS[:])
		}
	}
	testing.expect_value(t, len(rows), len(COMMAND_SPECS))
	for spec in COMMAND_SPECS do testing.expectf(t, spec.type in rows, "%s has no command row", spec.type)
	for v in AM_VARIANTS do testing.expectf(t, v.type in rows, "untested variant %s.%s", v.type, v.field)
	// the scope section: each memory or atlas query by the callers its scope reads
	for cross in ([]bool{false, true}) {
		if cross do memory_set_link(scope_canonical_project(state.projects[0].cwd), scope_canonical_project(state.projects[1].cwd), true)
		fmt.sbprintf(&b, "\n# scope: projects linked %v\n%-44s %-13s", cross, "# command", "who")
		for c in AM_SCOPE_COLS do fmt.sbprintf(&b, " %s", c.name)
		strings.write_byte(&b, '\n')
		for cmd in scoped do for v in AM_SCOPE {
			x := cmd
			if !am_set(&x, v.field, v.value) do continue
			am_row(t, &b, fmt.tprintf("%s{{%s=%s}}", command_type(cmd), v.field, v.value), x, AM_SCOPE_COLS[:], mods = false)
		}
	}
	memory_set_link(scope_canonical_project(state.projects[0].cwd), scope_canonical_project(state.projects[1].cwd), false)
	// the services section: each service_* command by the callers §4.6 names, a job run's too
	{
		jobs_test_push_run(AM_JOB_REF)
		defer jobs_test_pop_run()
		cols := make([dynamic]Am_Col, context.temp_allocator)
		append(&cols, ..AM_COLS[:])
		append(&cols, Am_Col{name = "job", caller = {kind = .Control, job_run = AM_JOB_REF}})
		append(&cols, Am_Col{name = "ctllh", caller = {kind = .Control}, link_hub = true})
		append(&cols, Am_Col{name = "scrlh", caller = {kind = .Script}, link_hub = true})
		strings.write_string(&b, "\n# services (docs/plans/mods-and-services.md §4.6): the columns above, then job: Control with a live job run; ctllh, scrlh: Control and Script on this Mac while its window shows a hub's\n")
		fmt.sbprintf(&b, "%-44s %-13s", "# command", "who")
		for c in cols do fmt.sbprintf(&b, " %s", c.name)
		strings.write_string(&b, " mod\n")
		n := 0
		for _, i in u.variants {
			cmd := cg_sample(i, 0)
			if !strings.has_prefix(command_type(cmd), "service_") do continue
			am_row(t, &b, command_type(cmd), cmd, cols[:])
			n += 1
		}
		testing.expect_value(t, n, 7)
	}
	got := strings.to_string(b)
	root := tr_root()
	os.make_directory_all(fmt.tprintf("%s/build/authority", root))
	_ = os.write_entire_file(fmt.tprintf("%s/build/authority/matrix.out", root), transmute([]u8)got)
	golden := fmt.tprintf("%s/tests/authority/matrix.golden", root)
	if os.get_env("DECKHAND_GOLDEN_UPDATE", context.temp_allocator) == "1" {
		_ = os.write_entire_file(golden, transmute([]u8)got)
		return
	}
	want, _ := os.read_entire_file(golden, context.temp_allocator)
	if string(want) == got do return
	wl := strings.split_lines(string(want), context.temp_allocator)
	gl := strings.split_lines(got, context.temp_allocator)
	shown := 0
	for i in 0 ..< max(len(wl), len(gl)) {
		w := i < len(wl) ? wl[i] : "<none>"
		g := i < len(gl) ? gl[i] : "<none>"
		if w == g do continue
		testing.expectf(t, false, "line %d\n  golden: %s\n  now:    %s", i + 1, w, g)
		shown += 1
		if shown >= 20 do break
	}
	testing.expect(t, false, "tests/authority/matrix.golden differs from build/authority/matrix.out; DECKHAND_GOLDEN_UPDATE=1 takes a change you meant")
}

// Comprehensive Bucket A Trust-Root preservation, Bucket B .User_Control authority,
// permission_level confirmation defaults + overrides, unattended job Delete safety,
// and end-to-end confirmation-bar execution tests.
@(test)
bucket_a_trust_root_and_bucket_b_user_control_invariants :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	settings_defaults()
	jobs_test_push_run(AM_JOB_REF)
	defer jobs_test_pop_run()
	@(static) hub_link: Window_Link
	hub_link = {hub = true}

	// 1. Every Bucket A Trust-Root command remains strictly .User_Here (or .User where already so)
	// and is REFUSED for .Control.
	bucket_a_user_here := []string{
		"set_permission_level", "set_confirm_policy", "set_safety_dial", "copy_control_token",
		"set_machines_reachable", "set_remote_machines", "set_web_access", "set_web_listen",
		"web_pair", "web_devices", "web_revoke",
		"machine_add", "machine_remove", "machine_rename", "machine_connect",
		"machine_install", "machine_linger", "machine_login", "machine_open_page", "pi_handoff",
		"add_claude_account", "set_claude_account_default",
		"add_antigravity_account", "set_antigravity_account_default",
		"set_pi_path", "set_claude_default_flags", "set_harness_flags", "set_pi_extension",
		"install_agy", "holder_replace", "holder_recover",
		"set_mods_enabled", "mod_approve", "mod_reload", "set_mod_allow_hide_rows",
		"harness_overlay_approve", "proposal_approve", "proposal_dismiss", "set_atlas_learns",
		"browser_upload_answer", "browser_permission", "browser_dialog", "browser_popup",
		"browser_agent_take_over",
	}
	bucket_a_user := []string{
		"grant_create", "grant_list", "grant_pause", "grant_resume", "grant_revoke", "grant_narrow", "grant_undo_group",
		"pi_handoff_part", "rename_claude_account", "remove_claude_account",
		"rename_antigravity_account", "remove_antigravity_account",
		"update_check", "update_download", "update_install", "core_handover",
		"set_mods_paused", "mod_disable", "mod_revert", "restart_without_mods", "browser_agent_stop",
	}
	for name in bucket_a_user_here {
		spec := command_spec(name)
		if testing.expectf(t, spec != nil, "missing Bucket A spec %s", name) {
			testing.expectf(t, spec.who == .User_Here, "Bucket A %s must remain .User_Here (got %v)", name, spec.who)
			testing.expectf(t, !who_allows(.Control, spec.who), "Bucket A %s must refuse .Control", name)
		}
	}
	for name in bucket_a_user {
		spec := command_spec(name)
		if testing.expectf(t, spec != nil, "missing Bucket A spec %s", name) {
			testing.expectf(t, spec.who == .User, "Bucket A %s must remain .User (got %v)", name, spec.who)
			testing.expectf(t, !who_allows(.Control, spec.who), "Bucket A %s must refuse .Control", name)
		}
	}

	// 2. Every Bucket B command is .User_Control, with web access strictly preserved
	// (previously-.User_Here commands NEVER admitted to paired web browsers).
	bucket_b_mac_only_web_refused := []string{
		"set_project_memory_link", "memory_curate", "memory_forget_block",
		"set_memory_fts_retention", "set_prompt_recall", "rejection_restore",
		"skill_graduate", "skill_remove", "skill_verify", "adoption_restore", "skill_purge", "adoption_purge",
		"subagent_profile_create", "subagent_profile_set", "subagent_profile_clone",
		"subagent_profile_archive", "subagent_profile_delete", "subagent_profile_purge",
		"subagent_adopt", "subagents_adopt_all",
		"prompt_create", "job_save", "service_save", "service_delete",
		"set_project_harness", "set_harness_model",
	}
	bucket_b_web_ok := []string{
		"ledger_undo",
		"catalog_set_activation", "catalog_set_activations", "catalog_set_policy",
		"setup_template_save", "setup_template_apply", "setup_template_sync", "setup_template_unlink",
		"dry_dock_create", "dry_dock_add_resource", "dry_dock_remove_resource",
		"dry_dock_recipe_save", "dry_dock_recipe_delete", "instruction_plan",
		"job_set_enabled", "job_owner_reassign", "jobs_resume",
		"worktree_cleanup", "restart_session", "pi_restart_updated", "claude_restart_anyway",
		"projects_forget_missing", "refresh_usage", "refresh_shell_env",
		"set_agent_name", "set_agent_model",
		"notifications_mark_read", "notifications_clear", "mark_all_read", "restore_path",
	}
	for name in bucket_b_mac_only_web_refused {
		spec := command_spec(name)
		if testing.expectf(t, spec != nil, "missing Bucket B spec %s", name) {
			testing.expectf(t, spec.who == .User_Control, "Bucket B %s must be .User_Control (got %v)", name, spec.who)
			testing.expectf(t, !web_may_run(name, spec.who), "previously .User_Here %s must NOT open to web", name)
			testing.expectf(t, !caller_may_list({kind = .UI, web = true}, spec^), "web must not list %s", name)
		}
	}
	for name in bucket_b_web_ok {
		spec := command_spec(name)
		if testing.expectf(t, spec != nil, "missing Bucket B spec %s", name) {
			testing.expectf(t, spec.who == .User_Control, "Bucket B %s must be .User_Control (got %v)", name, spec.who)
			testing.expectf(t, web_may_run(name, spec.who), "previously .User %s keeps web_may_run", name)
		}
	}

	// 3. Every .User_Control command strictly admits local UI + local non-job Control,
	// and strictly refuses Panel, Mod, Script, hub UI, hub Control, lhub, and job runs.
	u := runtime.type_info_base(type_info_of(Command)).variant.(runtime.Type_Info_Union)
	authority_probing = true
	defer authority_probing = false
	denied := []Caller{
		{kind = .Panel, tab_id = 101},
		{kind = .Panel, tab_id = 101, claude = true},
		{kind = .Mod, mod_id = "sample", mod_caps = MOD_CAPS_ALL},
		{kind = .Script},
		{kind = .UI, hub = true},
		{kind = .Control, hub = true},
		{kind = .Control, job_run = AM_JOB_REF},
	}
	uc_count := 0
	for _, i in u.variants {
		cmd := cg_sample(i, 0)
		spec := command_spec(command_type(cmd))
		if spec == nil || spec.who != .User_Control do continue
		uc_count += 1
		testing.expectf(t, run_command(cmd, {kind = .UI}).data == AUTHORITY_PROBED, "%s: local UI admitted", spec.type)
		testing.expectf(t, run_command(cmd, {kind = .Control}).data == AUTHORITY_PROBED, "%s: local non-job Control admitted", spec.type)
		hub_ui_ok := hub_ui_user_control_ok({kind = .UI}, spec.type)
		for bad in denied {
			r := run_command(cmd, bad)
			if hub_ui_ok && bad.kind == .UI && bad.hub {
				testing.expectf(t, r.data == AUTHORITY_PROBED, "%s: hub UI fan-out admitted", spec.type)
			} else {
				testing.expectf(t, !r.ok, "%s: caller %v must be refused", spec.type, bad)
			}
		}
		old := window_link_swap_for_test(&hub_link)
		r_lhub := run_command(cmd, {kind = .UI})
		window_link_swap_for_test(old)
		if hub_ui_ok {
			testing.expectf(t, r_lhub.data == AUTHORITY_PROBED, "%s: lhub UI fan-out admitted", spec.type)
		} else {
			testing.expectf(t, !r_lhub.ok, "%s: lhub must be refused", spec.type)
		}
	}
	testing.expectf(t, uc_count >= 56, "expected >= 56 .User_Control commands, got %d", uc_count)
}

@(test)
bucket_b_confirmation_matrix_and_lifecycle :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	settings_defaults()
	ui := Caller{kind = .UI}
	ctl := Caller{kind = .Control}

	// 1. Default (.Balanced) confirm matrix for .Control.
	testing.expect_value(t, state.settings.permission_level, Permission_Level.Balanced)
	testing.expect_value(t, confirm_mode(ctl, .Library_Write), Confirm_Mode.Auto)
	testing.expect_value(t, confirm_mode(ctl, .Settings_Write), Confirm_Mode.Ask)
	testing.expect_value(t, confirm_mode(ctl, .Fs_Write), Confirm_Mode.Ask)
	testing.expect_value(t, confirm_mode(ctl, .Session_Restart), Confirm_Mode.Ask)
	testing.expect_value(t, confirm_mode(ctl, .Delete), Confirm_Mode.Ask)

	// 2. Switching to .Strict sets all 5 classes to .Ask.
	testing.expect(t, run_command(Set_Permission_Level{level = .Strict}, ui).ok)
	for cl in PERMISSION_LEVEL_CONFIRM_CLASSES {
		testing.expect_value(t, confirm_mode(ctl, cl), Confirm_Mode.Ask)
	}

	// Under .Strict: Library_Write (projects_forget_missing) asks for .Control, executes on UI confirm;
	// direct UI call executes immediately without confirmation.
	r_strict := run_command(Projects_Forget_Missing{}, ctl)
	testing.expect(t, !r_strict.ok && r_strict.error == "needs_confirmation" && r_strict.confirm_by_user && r_strict.confirm_token == "", "Strict parks Library_Write")
	if testing.expect_value(t, len(state.pending_confirmations), 1) {
		tok := state.pending_confirmations[0].token
		// .Control cannot self-confirm in Ask mode.
		r_self := run_command(Projects_Forget_Missing{confirm = tok}, ctl)
		testing.expect(t, !r_self.ok && r_self.error == "only the user can confirm this, in Deckhand", "Control cannot self-confirm")
		// .UI confirming via command_with_confirm runs it cleanly and consumes the confirmation.
		confirmed_cmd, ok := command_with_confirm(state.pending_confirmations[0].command, tok, context.temp_allocator)
		testing.expect(t, ok)
		r_go := run_command(confirmed_cmd, ui)
		testing.expectf(t, r_go.ok, "UI confirm succeeds: %s", r_go.error)
		testing.expect_value(t, len(state.pending_confirmations), 0)
	}
	// Direct .UI invocation skips Bucket B confirmation bar.
	r_ui_direct := run_command(Set_Prompt_Recall{on = true}, ui)
	testing.expectf(t, r_ui_direct.ok && state.settings.prompt_recall_enabled, "UI direct Set_Prompt_Recall skips bar: %s", r_ui_direct.error)

	// 3. Under .Balanced: Library_Write auto-runs for .Control; Settings_Write, Fs_Write, Delete park.
	testing.expect(t, run_command(Set_Permission_Level{level = .Balanced}, ui).ok)
	testing.expect_value(t, confirm_mode(ctl, .Library_Write), Confirm_Mode.Auto)
	testing.expect(t, run_command(Projects_Forget_Missing{}, ctl).ok, "Balanced auto-runs Library_Write")

	r_sw := run_command(Set_Agent_Name{name = "Navigator"}, ctl)
	testing.expect(t, !r_sw.ok && r_sw.error == "needs_confirmation" && r_sw.confirm_by_user, "Balanced parks Settings_Write")
	testing.expect_value(t, state.settings.agent_name, "")
	if testing.expect_value(t, len(state.pending_confirmations), 1) {
		tok := state.pending_confirmations[0].token
		// Swapping the name with the same token must fail target match.
		testing.expect(t, !run_command(Set_Agent_Name{name = "Tampered", confirm = tok}, ui).ok, "target mismatch rejected")
		testing.expect(t, run_command(Set_Agent_Name{name = "Navigator", confirm = tok}, ui).ok, "matching UI confirm applies")
		testing.expect_value(t, state.settings.agent_name, "Navigator")
		testing.expect_value(t, len(state.pending_confirmations), 0)
	}

	// Read-only / notification commands require zero confirmation even under Strict.
	testing.expect(t, run_command(Set_Permission_Level{level = .Strict}, ui).ok)
	testing.expect(t, run_command(Notifications_Clear{}, ctl).ok, "notifications_clear needs no confirm")
	testing.expect(t, run_command(Mark_All_Read{}, ctl).ok, "mark_all_read needs no confirm")
	testing.expect(t, run_command(Instruction_Plan{apply = false}, ctl).ok, "instruction_plan read-only needs no confirm")

	// instruction_plan apply=true asks under Balanced (Fs_Write) and auto-runs under Free.
	testing.expect(t, run_command(Set_Permission_Level{level = .Balanced}, ui).ok)
	r_ip := run_command(Instruction_Plan{apply = true}, ctl)
	testing.expect(t, !r_ip.ok && r_ip.error == "needs_confirmation" && r_ip.confirm_by_user, "Balanced parks instruction_plan apply")
	for len(state.pending_confirmations) > 0 do pending_confirmation_remove(0)

	// 4. Switching to .Free sets all 5 classes to .Auto; explicit set_confirm_policy override sticks afterwards.
	testing.expect(t, run_command(Set_Permission_Level{level = .Free}, ui).ok)
	for cl in PERMISSION_LEVEL_CONFIRM_CLASSES {
		testing.expect_value(t, confirm_mode(ctl, cl), Confirm_Mode.Auto)
	}
	testing.expect(t, run_command(Set_Agent_Name{name = "FreeAtlas"}, ctl).ok, "Free auto-runs Settings_Write")
	testing.expect_value(t, state.settings.agent_name, "FreeAtlas")
	testing.expect(t, run_command(Set_Prompt_Recall{on = false}, ctl).ok, "Free auto-runs Set_Prompt_Recall")
	testing.expect(t, !state.settings.prompt_recall_enabled)

	// Explicit override after Set_Permission_Level{.Free} takes effect.
	testing.expect(t, run_command(Set_Confirm_Policy{caller = .Control, class = .Settings_Write, mode = .Ask}, ui).ok)
	testing.expect_value(t, confirm_mode(ctl, .Settings_Write), Confirm_Mode.Ask)
	r_over := run_command(Set_Agent_Name{name = "BlockedByOverride"}, ctl)
	testing.expect(t, !r_over.ok && r_over.error == "needs_confirmation", "explicit override respected under Free")
	for len(state.pending_confirmations) > 0 do pending_confirmation_remove(0)

	// 5. Unattended job runs NEVER auto-run .Delete even when permission_level == .Free.
	jobs_test_push_run(AM_JOB_REF)
	defer jobs_test_pop_run()
	job_ctl := Caller{kind = .Control, job_run = AM_JOB_REF}
	testing.expect_value(t, state.settings.confirm[.Control][.Delete], Confirm_Mode.Auto)
	testing.expect_value(t, confirm_mode(job_ctl, .Delete), Confirm_Mode.Ask)
	r_jdel, proceed_jdel, _ := confirm_gate(Delete_Path{path = "/tmp/x"}, .Delete, job_ctl, "", "move /tmp/x to the Trash?")
	testing.expect(t, !proceed_jdel && !r_jdel.ok, "unattended job never auto-runs Delete under Free")
	testing.expect_value(t, len(state.pending_confirmations), 0)
}

} // when TEST_HOOKS
