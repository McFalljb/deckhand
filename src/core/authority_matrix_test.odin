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
	if row == "action_item_answer" {
		testing.expect(t, who == .User && cells["ui"] == "Y" && cells["web"] == "Y", "local and paired users can answer")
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
		refused(t, row, cells, "user and local control only", "hub", "lhub", "ctlhub", "script", "panel", "panel2", "claude", "claude2", "atlas", "host", "modall", "mod")
		spec := command_spec(command_type(cmd))^
		testing.expectf(t, !hello_method({kind = .UI, hub = true}, spec), "%s: User_Control must not be in hub UI hello", row)
		testing.expectf(t, !hello_method({kind = .Control, hub = true}, spec), "%s: User_Control must not be in hub Control hello", row)
		testing.expectf(t, !hello_method({kind = .Control, job_run = AM_JOB_REF}, spec), "%s: User_Control must not be in job Control hello", row)
		testing.expectf(t, !caller_may_list({kind = .UI, hub = true}, spec), "%s: User_Control must not list for hub UI", row)
		testing.expectf(t, !caller_may_list({kind = .Control, hub = true}, spec), "%s: User_Control must not list for hub Control", row)
		testing.expectf(t, !caller_may_list({kind = .Control, job_run = AM_JOB_REF}, spec), "%s: User_Control must not list for job Control", row)
		testing.expectf(t, hello_method({kind = .UI}, spec) && hello_method({kind = .Control}, spec), "%s: User_Control must be in local UI/Control hello", row)
		testing.expectf(t, caller_may_list({kind = .UI}, spec) && caller_may_list({kind = .Control}, spec), "%s: User_Control must list for local UI/Control", row)
	}
	for name in WEB_REFUSED do if name == command_type(cmd) do refused(t, row, cells, "denied to browsers", "web")
	// Keep these owner gates even if a spec and its golden change together.
	switch row {
	case "skill_purge", "adoption_purge", "subagent_profile_purge":
		testing.expectf(t, who == .User_Here, "%s requires the local user", row)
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
	// saving or deleting a spec are the user's at this Mac; reading a log is local user + local non-job Atlas
	// (the services section adds job runs)
	if strings.has_prefix(row, "service_") {
		refused(t, row, cells, "this Mac's services", "hub", "ctlhub", "lhub", "panel", "panel2", "claude", "claude2", "atlas", "app", "host", "modall", "mod", "none")
		here := row == "service_save" || row == "service_delete"
		if here {
			testing.expectf(t, who == .User_Here, "%s: the user's at this Mac (who %v)", row, who)
			refused(t, row, cells, "the user's at this Mac", "web", "ctl", "script")
			for col in ([]string{"ctllh", "scrlh"}) do if v, ok := cells[col]; ok do testing.expectf(t, v == ".", "%s: %s let through (the user's at this Mac)", row, col)
			if v, ok := cells["ui"]; ok do testing.expectf(t, v == "Y", "%s: the user at this Mac refused", row)
		} else if row == "service_logs" {
			testing.expectf(t, who == .User_Control, "%s: local user and local non-job Atlas only (who %v)", row, who)
			refused(t, row, cells, "local user and local non-job Atlas only", "web", "script")
			if v, ok := cells["scrlh"]; ok do testing.expectf(t, v == ".", "%s: scrlh let through", row)
			if v, ok := cells["ui"]; ok do testing.expectf(t, v == "Y", "%s: the user at this Mac refused", row)
			if v, ok := cells["ctl"]; ok do testing.expectf(t, v == "Y", "%s: local Atlas refused", row)
			if v, ok := cells["ctllh"]; ok do testing.expectf(t, v == "Y", "%s: local Atlas refused while a hub is attached", row)
		} else do testing.expectf(t, who == .Anyone, "%s: .Anyone plus refusals (who %v)", row, who)
		if job, ok := cells["job"]; ok do testing.expectf(t, job == ".", "%s: a job run let through", row)
		// a local script or Atlas is this Mac's while a hub is attached (Script: all)
		if !here && row != "service_logs" do for col in ([]string{"ctllh", "scrlh"}) {
			if v, ok := cells[col]; ok do testing.expectf(t, v == "Y", "%s: %s refused while a hub is attached", row, col)
		}
	}
}

// What bounds what other machines and agents may do here (the confirmation policy, the pi jobs
// run, the folders, a job's sheet, the accounts new tabs start with, the session holder, update
// checks, notifications), a mod's prompt and the browser bars: this Mac's user's.
@(private = "file")
AM_USER_HERE := [?]string {
	"set_permission_level", "set_confirm_policy", "set_pi_path", "set_home_dir", "set_folder", "job_save", "open_workspace", "forget_workspace",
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
		Job_Save{path = fmt.tprintf("%s/job.md", dir), text = "---\nname: x\n---\n"},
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

} // when TEST_HOOKS
