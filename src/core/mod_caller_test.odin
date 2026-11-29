package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:reflect"
import "core:strings"
import "core:testing"
import jg "../jsonguard"

@(test)
mod_id_validation :: proc(t: ^testing.T) {
	valid := []string{"a", "0", "my-mod", "my_mod_1", "mod-01_test", strings.repeat("a", MOD_ID_MAX, context.temp_allocator)}
	for s in valid {
		testing.expectf(t, mod_id_ok(s), "expected valid mod_id: %q", s)
	}
	invalid := []string{
		"",
		"-leading",
		"_leading",
		"Upper",
		"has.dot",
		"has/slash",
		"has space",
		"bad!char",
		strings.repeat("a", MOD_ID_MAX + 1, context.temp_allocator),
	}
	for s in invalid {
		testing.expectf(t, !mod_id_ok(s), "expected invalid mod_id: %q", s)
	}
}

// Every non-Internal command in COMMAND_SPECS must have an intentional disposition for .Mod:
// either blocked by the hard ceiling (who), explicitly mapped to a Mod_Cap, or explicitly in
// MOD_DENIED_COMMANDS. No accidental defaults!
@(test)
mod_command_matrix_exhaustive :: proc(t: ^testing.T) {
	denied_set := make(map[string]bool, context.temp_allocator)
	for d in MOD_DENIED_COMMANDS do denied_set[d] = true

	for s in COMMAND_SPECS {
		if s.who == .Internal do continue
		_, mapped := mod_cap_for_command(s.type, s.who)
		if !mod_who_allowed(s.who) {
			testing.expectf(t, !mapped, "hard-ceiling command %q (who=%v) must never be mapped to a Mod_Cap", s.type, s.who)
			continue
		}
		is_denied := denied_set[s.type]
		testing.expectf(t, mapped != is_denied, "command %q (who=%v) must be EITHER mapped in mod_cap_for_command OR listed in MOD_DENIED_COMMANDS (mapped=%v, denied=%v)", s.type, s.who, mapped, is_denied)
	}
}

// Hard ceiling: even with ALL Mod_Caps set, .Mod is ALWAYS refused every .User, .User_Here,
// .Internal, .Bridge, .Claude, .Report, and .User_Control command (and every MOD_DENIED_COMMANDS).
@(test)
mod_hard_ceiling_enforced :: proc(t: ^testing.T) {
	all_mod := Caller{kind = .Mod, mod_id = "super-mod", mod_caps = MOD_CAPS_ALL}
	u := runtime.type_info_base(type_info_of(Command)).variant.(runtime.Type_Info_Union)

	for vt in u.variants {
		cmd: Command
		reflect.set_union_variant_typeid(any{&cmd, typeid_of(Command)}, vt.id)
		name := command_type(cmd)
		spec := command_spec(name)
		if !testing.expectf(t, spec != nil, "%v has no COMMAND_SPECS row", vt.id) do continue
		if !mod_who_allowed(spec.who) {
			testing.expectf(t, !caller_may(all_mod, cmd), "hard ceiling breached: .Mod with ALL caps allowed %q (who=%v)", name, spec.who)
			testing.expectf(t, !caller_may_list(all_mod, spec^), "hard ceiling breached in list: .Mod with ALL caps sees %q (who=%v)", name, spec.who)
		}
	}

	// Explicit spot-checks on high-privilege commands
	high_priv := []Command {
		Set_Web_Access{on = true},
		Web_Pair{},
		Copy_Control_Token{},
		Machine_Add{target = "box"},
		Pi_Handoff{},
		Set_Agent_Model{model = "x/y"},
		Set_Confirm_Policy{caller = .Mod, class = .Delete, mode = .Auto},
		Set_Claude_Default_Flags{skip_permissions = true},
		Panel_Set{tab_id = 1, panel = "p"},
		Panel_Remove{tab_id = 1, panel = "p"},
		Pi_Status_Update{tab_id = 1},
		Claude_Session_Report{tab_id = 1, session_id = "s"},
		Restore_Path{id = "1"},
		Quit{},
		Set_Home{open = true},
		Start_Home{},
		Mod_Action{mod_id = "other", action_id = "click"},
	}
	for cmd in high_priv {
		testing.expectf(t, !caller_may(all_mod, cmd), "expected .Mod with ALL caps refused %s", command_type(cmd))
	}

	// .Mod with empty/invalid mod_id is refused everything (fail closed)
	bad_mod := Caller{kind = .Mod, mod_id = "", mod_caps = MOD_CAPS_ALL}
	testing.expect(t, !caller_may(bad_mod, Get_State{}), "empty mod_id must be refused even get_state")
	testing.expect(t, !caller_may_list(bad_mod, command_spec("get_state")^), "empty mod_id must not list get_state")
}

// Capability scoping: .Read_State mod sees and can run only .Read_State commands;
// memory_search all_accounts is strictly refused for .Mod.
@(test)
mod_capability_scoping_and_discovery :: proc(t: ^testing.T) {
	reader := Caller{kind = .Mod, mod_id = "reader", mod_caps = {.Read_State}}

	// Allowed with .Read_State
	testing.expect(t, caller_may(reader, Get_State{}))
	testing.expect(t, caller_may(reader, List_Commands{}))
	testing.expect(t, caller_may(reader, Describe{command = "get_state"}))
	testing.expect(t, caller_may(reader, Memory_Search{query = "hello"}))
	testing.expect(t, caller_may(reader, Memory_Open{id = "mem_0123456789abcdef"}))

	// Memory search all_accounts is strictly local-user only: refused even with ALL caps
	testing.expect(t, !caller_may(reader, Memory_Search{query = "hello", all_accounts = true}))
	testing.expect(t, !caller_may(Caller{kind = .Mod, mod_id = "reader", mod_caps = MOD_CAPS_ALL}, Memory_Search{query = "hello", all_accounts = true}))

	// Refused without corresponding caps
	testing.expect(t, !caller_may(reader, Focus_Tab{tab_id = 1}))
	testing.expect(t, !caller_may(reader, Send_Text{tab_id = 1, text = "hi"}))
	testing.expect(t, !caller_may(reader, Close_Tab{tab_id = 1}))
	testing.expect(t, !caller_may(reader, Create_File{path = "/tmp/x"}))
	testing.expect(t, !caller_may(reader, Browser_Open{session = 1, url = "https://example.com"}))
	testing.expect(t, !caller_may(reader, Mod_Command{cmd_type = "mod.reader.ping"}))

	// list_commands and describe expose ONLY .Read_State commands for `reader`
	lr := run_command(List_Commands{}, reader)
	testing.expect(t, lr.ok, lr.error)
	v, jerr := jg.parse_string(lr.data, .JSON, true, context.temp_allocator)
	testing.expect(t, jerr == nil)
	cmds := v.(json.Object)["commands"].(json.Array)
	testing.expect(t, len(cmds) > 0)
	for item in cmds {
		cname := item.(json.Object)["type"].(json.String)
		spec := command_spec(cname)
		testing.expectf(t, spec != nil, "listed unknown command %q", cname)
		cap, ok := mod_cap_for_command(cname, spec.who)
		testing.expectf(t, ok && cap == .Read_State, "reader list_commands exposed non-Read_State command %q (cap=%v, ok=%v)", cname, cap, ok)
	}

	// describe allows get_state, refuses focus_tab and set_web_access
	dr_ok := run_command(Describe{command = "get_state"}, reader)
	testing.expect(t, dr_ok.ok, dr_ok.error)
	dr_focus := run_command(Describe{command = "focus_tab"}, reader)
	testing.expect(t, !dr_focus.ok, "reader describe must refuse focus_tab")
	dr_web := run_command(Describe{command = "set_web_access"}, reader)
	testing.expect(t, !dr_web.ok, "reader describe must refuse set_web_access")
}

// mod.<id>.* namespace parsing, anti-shadowing, size cap, and default log/event redaction.
@(test)
mod_command_namespace_and_redaction :: proc(t: ^testing.T) {
	// Valid mod.<id>.<action> parses cleanly
	cmd, err := parse_command(`{"type":"mod.my_mod.ping","args":{"token":"SUPER_SECRET_12345","n":7}}`, context.temp_allocator)
	testing.expect_value(t, err, "")
	mc, is_mc := cmd.(Mod_Command)
	testing.expect(t, is_mc)
	testing.expect_value(t, mc.cmd_type, "mod.my_mod.ping")
	testing.expect(t, strings.contains(mc.args, "SUPER_SECRET_12345"))

	// Default redaction: NEVER log raw args in command_json(false), command_json(true), or event_json!
	log_unred := command_json(cmd, redact = false)
	log_red := command_json(cmd, redact = true)
	ev_line := event_json(Command_Event{
		seq        = 42,
		request_id = 1,
		caller     = Caller{kind = .Mod, mod_id = "my_mod", mod_caps = {.Display}},
		command    = cmd,
		result     = {ok = true},
	})
	checks := [][2]string{
		{"command_json(false)", log_unred},
		{"command_json(true)", log_red},
		{"event_json", ev_line},
	}
	for pair in checks {
		label, text := pair[0], pair[1]
		testing.expectf(t, !strings.contains(text, "SUPER_SECRET_12345"), "%s leaked secret from Mod_Command.args: %s", label, text)
		testing.expectf(t, strings.contains(text, `"mod.my_mod.ping"`), "%s missing mod command type: %s", label, text)
		testing.expectf(t, strings.contains(text, fmt.tprintf(`"args_bytes":%d`, len(mc.args))), "%s missing args_bytes: %s", label, text)
	}
	testing.expect(t, strings.contains(ev_line, `"caller":"mod"`))
	testing.expect(t, strings.contains(ev_line, `"caller_mod_id":"my_mod"`))

	// Wire encoding preserves args and round-trips cleanly
	wire := command_wire_json(cmd)
	testing.expect(t, strings.contains(wire, "SUPER_SECRET_12345"), "command_wire_json must preserve args")
	back, berr := parse_command_ui(wire, context.temp_allocator)
	testing.expect_value(t, berr, "")
	testing.expect_value(t, back.(Mod_Command).cmd_type, "mod.my_mod.ping")
	testing.expect_value(t, back.(Mod_Command).args, mc.args)

	// Invalid mod.<id>.* names rejected
	for bad in ([]string{
		`{"type":"mod."}`,
		`{"type":"mod.onlyone"}`,
		`{"type":"mod.a.b.c"}`,
		`{"type":"mod.BadCase.act"}`,
		`{"type":"mod.a.-bad"}`,
		`{"type":"mod.a/b.act"}`,
		`{"type":"mod.a.act","args":"not_an_object"}`,
	}) {
		_, e := parse_command(bad, context.temp_allocator)
		testing.expectf(t, e != "", "expected parse error for %s", bad)
	}

	// Anti-shadowing: core commands and mod.action / mod.command cannot be parsed as mod.<id>.*
	_, _, shadow_action := mod_command_parse_type("mod.action")
	testing.expect(t, !shadow_action)
	_, _, shadow_cmd := mod_command_parse_type("mod.command")
	testing.expect(t, !shadow_cmd)
	_, _, shadow_core := mod_command_parse_type("get_state")
	testing.expect(t, !shadow_core)

	// Size cap (>64 KiB args refused)
	big := fmt.tprintf(`{{"type":"mod.my_mod.big","args":{{"blob":"%s"}}}}`, strings.repeat("x", MOD_ARGS_MAX + 10, context.temp_allocator))
	_, big_err := parse_command(big, context.temp_allocator)
	testing.expectf(t, big_err != "", "expected 64 KiB cap error, got none")
}

// Critical #191 invariant ("A mod acts as itself"):
// .UI sending mod.action NEVER executes an embedded core command (e.g. set_web_access)
// under .UI privileges; it only validates mod_id/action_id and emits Mod_Action_Event.
@(test)
mod_action_ui_isolation :: proc(t: ^testing.T) {
	before_web := state.settings.web_access
	defer state.settings.web_access = before_web
	state.settings.web_access = false
	seq_before := event_current_seq()

	// .UI clicks a mod button whose action_id happens to match a privileged core command name
	r := run_command(Mod_Action{mod_id = "untrusted-mod", action_id = "set_web_access", payload_len = 12}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect(t, !state.settings.web_access, "mod.action from .UI must NEVER execute set_web_access")
	testing.expect(t, event_current_seq() > seq_before, "mod.action emits a mod.action event")
	testing.expect(t, strings.contains(r.data, `"mod_id":"untrusted-mod"`))
	testing.expect(t, strings.contains(r.data, `"action_id":"set_web_access"`))

	// Invalid mod_id / action_id refused
	r_bad := run_command(Mod_Action{mod_id = "../evil", action_id = "click"}, {kind = .UI})
	testing.expect(t, !r_bad.ok)

	// .Mod caller cannot spoof mod.action
	r_mod := run_command(Mod_Action{mod_id = "other", action_id = "click"}, {kind = .Mod, mod_id = "attacker", mod_caps = MOD_CAPS_ALL})
	testing.expect(t, !r_mod.ok)
	testing.expect_value(t, r_mod.error, "not allowed for this caller")

	// Event JSON shape check
	ev_json := event_json(Mod_Action_Event{seq = 7, mod_id = "my_mod", action_id = "refresh", payload_len = 5, caller = .UI})
	testing.expect(t, strings.contains(ev_json, `"event":"mod.action"`))
	testing.expect(t, strings.contains(ev_json, `"mod_id":"my_mod"`))
	testing.expect(t, strings.contains(ev_json, `"action_id":"refresh"`))
	testing.expect(t, strings.contains(ev_json, `"payload_len":5`))
	testing.expect(t, strings.contains(ev_json, `"caller":"ui"`))
}
