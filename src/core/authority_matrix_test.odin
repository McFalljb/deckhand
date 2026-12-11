package core

// The authority matrix (tests/authority/matrix.golden): every command by every kind of caller,
// through run_command with authority_probing on, so its gate (job_caller_refusal, caller_may)
// answers and nothing runs. A row is one Command variant as cg_sample's zero sample has it, its
// ids the fixtures' (tab 101 in session 5 of project 1); a variant row sets the fields the gate
// reads too (another mod's namespace, a memory query's scope). A cell:
//   Y  the gate let it through (the probe's answer)
//   .  the gate refused it: "not allowed for this caller"
// Anything else answered is the test's failure: the probe or the gate moved. The mod column is
// the one Mod_Cap that lets a mod holding only it send the command (. none).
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
	name:   string,
	caller: Caller,
}

@(private = "file")
AM_COLS := [?]Am_Col {
	{"ui", {kind = .UI}},
	{"hub", {kind = .UI, hub = true}}, // the user at another machine's window
	{"web", {kind = .UI, web = true}}, // a paired browser
	{"ctl", {kind = .Control}},
	{"ctlhub", {kind = .Control, hub = true}}, // Atlas at another machine
	{"script", {kind = .Script}},
	{"int", {kind = .Internal}},
	{"none", {}},
	{"panel", {kind = .Panel, tab_id = 101}}, // a pi tab's bridge, the row's tab its own
	{"panel2", {kind = .Panel, tab_id = 201}}, // a pi tab's bridge, another tab's
	{"claude", {kind = .Panel, tab_id = 101, claude = true}},
	{"claude2", {kind = .Panel, tab_id = 201, claude = true}},
	{"atlas", {kind = .Panel, tab_id = 901}}, // a tab of the Home session
	{"app", {kind = .App, tab_id = 101}},
	{"host", {kind = .Tab_Host, tab_id = 101}},
	{"modall", {kind = .Mod, mod_id = "sample", mod_caps = MOD_CAPS_ALL}},
}

// Fields the gate reads, set on rows of these types: TYPE{FIELD=VALUE}.
@(private = "file")
Am_Variant :: struct {
	type, field, value: string,
}

@(private = "file")
AM_VARIANTS := [?]Am_Variant {
	{"mod.command", "cmd_type", "mod.other.ping"},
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
	{"atlas_problems", "all_accounts", "true"},
	{"atlas_problems", "account", "other"},
	{"atlas_problems", "project_id", "2"},
	{"atlas_problem_occurrences", "all_accounts", "true"},
	{"atlas_problem_occurrences", "account", "other"},
	{"atlas_problem_occurrences", "project_id", "2"},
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
am_cell :: proc(t: ^testing.T, row: string, cmd: Command, caller: Caller) -> string {
	v := state.version
	r := run_command(cmd, caller)
	testing.expectf(t, state.version == v, "%s as %v: State changed", row, caller.kind)
	if r.ok && r.data == AUTHORITY_PROBED do return "Y"
	if !r.ok && r.error == "not allowed for this caller" do return "."
	testing.expectf(t, false, "%s as %v: not the gate's answer: ok=%v error=%q", row, caller.kind, r.ok, r.error)
	return "?"
}

@(private = "file")
am_row :: proc(t: ^testing.T, b: ^strings.Builder, row: string, cmd: Command) {
	spec := command_spec(command_type(cmd))
	fmt.sbprintf(b, "%-44s %-13s", row, spec != nil ? enum_wire_name(spec.who) : "(no spec)")
	for c in AM_COLS {
		cell := am_cell(t, row, cmd, c.caller)
		fmt.sbprintf(b, " %s%s", cell, strings.repeat(" ", max(len(c.name) - len(cell), 0), context.temp_allocator))
	}
	caps := make([dynamic]string, context.temp_allocator)
	for cap in Mod_Cap {
		if am_cell(t, row, cmd, {kind = .Mod, mod_id = "sample", mod_caps = {cap}}) == "Y" do append(&caps, enum_wire_name(cap))
	}
	fmt.sbprintf(b, " %s\n", len(caps) == 0 ? "." : strings.join(caps[:], "+", context.temp_allocator))
}

@(test)
authority_matrix :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	settings_defaults()
	append(&state.projects, Project{id = 1, cwd = strings.clone("/tmp/proj"), label = strings.clone("proj")})
	append(&state.projects, Project{id = 2, cwd = strings.clone("/tmp/other"), label = strings.clone("other")})
	tr_session(5, "five", "101:pi.idle", project = 1)
	tr_session(6, "six", "201:pi.idle", project = 2)
	tr_session(9, "home", "901:pi.idle", project = 1).home = true
	authority_probing = true
	defer authority_probing = false

	b := strings.builder_make()
	defer strings.builder_destroy(&b)
	strings.write_string(&b, "# tests/authority/matrix.golden: src/core/authority_matrix_test.odin says how it is made\n")
	for c in AM_COLS {
		x := c.caller
		fmt.sbprintf(&b, "# %-8s %v", c.name, x.kind)
		if x.tab_id != 0 do fmt.sbprintf(&b, " tab %d", x.tab_id)
		if x.claude do strings.write_string(&b, " claude")
		if x.hub do strings.write_string(&b, " hub")
		if x.web do strings.write_string(&b, " web")
		if x.kind == .Mod do strings.write_string(&b, " every cap")
		strings.write_byte(&b, '\n')
	}
	strings.write_string(&b, "# mod      Mod (mod_id sample) holding only this cap\n")
	fmt.sbprintf(&b, "%-44s %-13s", "# command", "who")
	for c in AM_COLS do fmt.sbprintf(&b, " %s", c.name)
	strings.write_string(&b, " mod\n")
	u := runtime.type_info_base(type_info_of(Command)).variant.(runtime.Type_Info_Union)
	for _, i in u.variants {
		cmd := cg_sample(i, 0)
		am_set(&cmd, "tab_id", "101")
		am_set(&cmd, "session", "5")
		am_set(&cmd, "project_id", "1")
		am_set(&cmd, "cmd_type", "mod.sample.ping")
		name := command_type(cmd)
		am_row(t, &b, name, cmd)
		for v in AM_VARIANTS do if v.type == name {
			x := cmd
			testing.expectf(t, am_set(&x, v.field, v.value), "%s has no field %s", name, v.field)
			am_row(t, &b, fmt.tprintf("%s{{%s=%s}}", name, v.field, v.value), x)
		}
		free_all(context.temp_allocator)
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
