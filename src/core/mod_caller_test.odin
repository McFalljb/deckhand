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
	testing.expect(t, strings.contains(back.(Mod_Command).args, `"token":"SUPER_SECRET_12345"`) && strings.contains(back.(Mod_Command).args, `"n":7`), "parsed wire args preserve all fields")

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

	// Only .UI (and .Internal) may dispatch mod.action: .Script, .Control, .Panel, and .Mod are refused
	for non_ui in ([]Caller{
		{kind = .Script},
		{kind = .Control},
		{kind = .Panel, tab_id = 1},
		{kind = .Mod, mod_id = "attacker", mod_caps = MOD_CAPS_ALL},
	}) {
		rn := run_command(Mod_Action{mod_id = "other", action_id = "click"}, non_ui)
		testing.expectf(t, !rn.ok && rn.error == "not allowed for this caller", "caller %v should be refused mod.action, got %v", non_ui.kind, rn)
	}

	// Event JSON shape check
	ev_json := event_json(Mod_Action_Event{seq = 7, mod_id = "my_mod", action_id = "refresh", payload_len = 5, caller = .UI})
	testing.expect(t, strings.contains(ev_json, `"event":"mod.action"`))
	testing.expect(t, strings.contains(ev_json, `"mod_id":"my_mod"`))
	testing.expect(t, strings.contains(ev_json, `"action_id":"refresh"`))
	testing.expect(t, strings.contains(ev_json, `"payload_len":5`))
	testing.expect(t, strings.contains(ev_json, `"caller":"ui"`))
}

// Fix 1: mod.<id>.* namespace is isolated to caller.mod_id for .Mod callers.
@(test)
mod_command_namespace_isolation :: proc(t: ^testing.T) {
	mod_a := Caller{kind = .Mod, mod_id = "mod-a", mod_caps = {.Display}}
	own := Mod_Command{cmd_type = "mod.mod-a.ping", args = `{"x":1}`}
	other := Mod_Command{cmd_type = "mod.mod-b.ping", args = `{"x":1}`}

	testing.expect(t, caller_may(mod_a, own), "mod-a may call mod.mod-a.ping")
	testing.expect(t, !caller_may(mod_a, other), "mod-a must be refused mod.mod-b.ping")

	r_own := run_command(own, mod_a)
	testing.expect(t, r_own.ok, r_own.error)
	r_other := run_command(other, mod_a)
	testing.expect(t, !r_other.ok && r_other.error == "not allowed for this caller", "run_command must refuse cross-mod command")

	// Defense-in-depth: direct mod_command_apply also refuses cross-mod call
	r_direct, _ := mod_command_apply(other, mod_a)
	testing.expect(t, !r_direct.ok, "mod_command_apply must refuse cross-mod call directly")
}

// Fix 4: Set_Confirm_Policy refuses .Mod (fixed .Ask policy), and revoked/downgraded mod
// tokens cannot have parked confirmations executed.
@(test)
mod_confirm_policy_fixed_and_revoked_confirmation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	// Set_Confirm_Policy refuses .Mod
	r_pol := run_command(Set_Confirm_Policy{caller = .Mod, class = .Tab_Close, mode = .Auto}, {kind = .UI})
	testing.expect(t, !r_pol.ok, "Set_Confirm_Policy must refuse .Mod")

	// Revoked/downgraded mod token cannot execute a parked confirmation
	tok, ok := socket_mint_mod_token("confirm-mod", {.Run_Process}, context.temp_allocator)
	testing.expect(t, ok && tok != "")
	defer socket_revoke_mod_token("confirm-mod")

	// Find the minted token's Caller (with non-zero mod_token_id) via a live lookup helper
	// Park a Close_Tab confirmation for this mod token, then revoke and attempt UI confirm.
	mod_caller := Caller{kind = .Mod, mod_id = "confirm-mod", mod_caps = {.Run_Process}}
	// Use socket_mod_token_id_for_test or mint -> inspect via confirm_gate
	// Here we mint a second token and revoke it, testing confirm_gate directly:
	tok2, ok2 := socket_mint_mod_token("confirm-mod-2", {.Run_Process}, context.temp_allocator)
	testing.expect(t, ok2 && tok2 != "")
	_ = mod_caller
	// Verify live token lookup works for a valid token and fails after revoke
	cid, has_id := socket_mod_token_id_for_test("confirm-mod-2")
	testing.expect(t, has_id && cid != 0)
	live_caps, alive := socket_mod_token_live(cid)
	testing.expect(t, alive && .Run_Process in live_caps)

	// Park confirmation with that live mod_token_id
	mc := Caller{kind = .Mod, mod_id = "confirm-mod-2", mod_caps = {.Run_Process}, mod_token_id = cid}
	pr, proceed, _ := confirm_gate(Close_Tab{tab_id = 999}, .Tab_Close, mc, "", "close tab 999")
	testing.expect(t, !proceed && pr.error == "needs_confirmation")
	testing.expect(t, len(state.pending_confirmations) > 0)
	parked_tok := strings.clone(state.pending_confirmations[len(state.pending_confirmations) - 1].token, context.temp_allocator)

	// Downgrade caps (remove .Run_Process): confirming must now fail and drop the stale confirmation
	testing.expect(t, socket_update_mod_caps("confirm-mod-2", {.Display}))
	_, alive2 := socket_mod_token_live(cid)
	testing.expect(t, alive2)
	cr, proceed2, _ := confirm_gate(Close_Tab{tab_id = 999}, .Tab_Close, {kind = .UI}, parked_tok, "close tab 999")
	testing.expect(t, !proceed2 && cr.error != "", "downgraded mod confirmation must be refused")

	// Re-park with .Run_Process, then revoke token: confirming must fail
	testing.expect(t, socket_update_mod_caps("confirm-mod-2", {.Run_Process}))
	pr2, proceed3, _ := confirm_gate(Close_Tab{tab_id = 999}, .Tab_Close, mc, "", "close tab 999")
	testing.expect(t, !proceed3 && pr2.error == "needs_confirmation")
	parked_tok2 := strings.clone(state.pending_confirmations[len(state.pending_confirmations) - 1].token, context.temp_allocator)

	socket_revoke_mod_token("confirm-mod-2")
	_, alive3 := socket_mod_token_live(cid)
	testing.expect(t, !alive3)
	cr2, proceed4, _ := confirm_gate(Close_Tab{tab_id = 999}, .Tab_Close, {kind = .UI}, parked_tok2, "close tab 999")
	testing.expect(t, !proceed4 && cr2.error != "", "revoked mod confirmation must be refused")
	// Queued command with stale snapshot Caller must also be refused by caller_may
	testing.expect(t, !caller_may(mc, Close_Tab{tab_id = 999}), "revoked mod Caller must fail caller_may")
}

// Round 2 Fix 1: UI confirming a parked Close_Tab for a revoked mod MUST still run confirm_gate
// and refuse, even if the tab no longer needs confirmation in the meantime.
@(test)
mod_close_tab_confirm_validates_when_tab_becomes_clean :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	old_close_rule := state.settings.confirm_close[.Shell]
	defer state.settings.confirm_close[.Shell] = old_close_rule
	state.settings.confirm_close[.Shell] = .Always

	// Create a project, session, and shell tab
	p := Project{id = new_id(), cwd = "/tmp", label = "tmp"}
	append(&state.projects, p)
	defer {
		for i := len(state.projects) - 1; i >= 0; i -= 1 {
			if state.projects[i].id == p.id do ordered_remove(&state.projects, i)
		}
	}
	s := Open_Session{id = new_id(), project_id = p.id, cwd = "/tmp"}
	pi_tab := Tab{id = new_id(), kind = Pi_Tab{}, title = "pi", status = .Running}
	sh_tab := Tab{id = new_id(), kind = Shell_Tab{}, title = "shell", status = .Running}
	append(&s.tabs, pi_tab, sh_tab)
	session_panes_init(&s)
	append(&state.open_sessions, s)
	defer {
		for i := len(state.open_sessions) - 1; i >= 0; i -= 1 {
			if state.open_sessions[i].id == s.id {
				delete(state.open_sessions[i].tabs)
				session_panes_free(&state.open_sessions[i])
				ordered_remove(&state.open_sessions, i)
			}
		}
	}

	tok, ok := socket_mint_mod_token("close-mod", {.Run_Process}, context.temp_allocator)
	testing.expect(t, ok && tok != "")
	defer socket_revoke_mod_token("close-mod")
	cid, has_id := socket_mod_token_id_for_test("close-mod")
	testing.expect(t, has_id && cid != 0)
	mc := Caller{kind = .Mod, mod_id = "close-mod", mod_caps = {.Run_Process}, mod_token_id = cid}

	// 1. Tab requires confirmation: mod's Close_Tab parks a confirmation
	r1 := run_command(Close_Tab{tab_id = sh_tab.id}, mc)
	testing.expect(t, !r1.ok && r1.error == "needs_confirmation", r1.error)
	parked_tok := ""
	for pc in state.pending_confirmations {
		if pc.id == r1.confirm_id do parked_tok = strings.clone(pc.token, context.temp_allocator)
	}
	testing.expect(t, parked_tok != "")

	// 2. Tab no longer needs confirmation AND mod token is revoked
	state.settings.confirm_close[.Shell] = .Never
	socket_revoke_mod_token("close-mod")

	// 3. UI resends Close_Tab with confirm = parked_tok -> MUST fail and NOT close sh_tab!
	r2 := run_command(Close_Tab{tab_id = sh_tab.id, confirm = parked_tok}, {kind = .UI})
	testing.expect(t, !r2.ok, "revoked mod confirmation must fail even after tab becomes clean")
	_, still_there, _ := find_tab(sh_tab.id)
	testing.expect(t, still_there != nil, "tab must NOT be closed when revoked mod confirmation is refused")
}

// Round 2 Fix 2: socket_mint_token also assigns a non-zero mod_token_id for .Mod callers.
@(test)
mod_mint_token_assigns_token_id :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	tok := socket_mint_token({kind = .Mod, mod_id = "mint-direct", mod_caps = {.Run_Process}}, context.temp_allocator)
	testing.expect(t, len(tok) == 64)
	defer socket_revoke_mod_token("mint-direct")

	cid, has_id := socket_mod_token_id_for_test("mint-direct")
	testing.expect(t, has_id && cid != 0, "socket_mint_token must assign non-zero mod_token_id for .Mod")
	mc := Caller{kind = .Mod, mod_id = "mint-direct", mod_caps = {.Run_Process}, mod_token_id = cid}
	pr, proceed, _ := confirm_gate(Close_Tab{tab_id = 888}, .Tab_Close, mc, "", "close tab 888")
	testing.expect(t, !proceed && pr.error == "needs_confirmation")
	parked_tok := strings.clone(state.pending_confirmations[len(state.pending_confirmations) - 1].token, context.temp_allocator)

	socket_revoke_mod_token("mint-direct")
	cr, proceed2, _ := confirm_gate(Close_Tab{tab_id = 888}, .Tab_Close, {kind = .UI}, parked_tok, "close tab 888")
	testing.expect(t, !proceed2 && cr.error != "", "revoked socket_mint_token(.Mod) confirmation must fail")
}

// Round 2 Fix 3: confirm_gate dedupes .Mod callers by (kind, mod_id) even when mod_caps or
// mod_token_id change, and enforces PENDING_PER_CALLER across cap updates.
@(test)
mod_confirm_gate_dedupe_and_limit_across_cap_changes :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	mc1 := Caller{kind = .Mod, mod_id = "dedupe-mod", mod_caps = {.Run_Process}, mod_token_id = 0}
	mc2 := Caller{kind = .Mod, mod_id = "dedupe-mod", mod_caps = {.Run_Process, .Display}, mod_token_id = 0}

	r1, p1, _ := confirm_gate(Close_Tab{tab_id = 777}, .Tab_Close, mc1, "", "close 777")
	testing.expect(t, !p1 && r1.error == "needs_confirmation")
	defer {
		for i := len(state.pending_confirmations) - 1; i >= 0; i -= 1 {
			if state.pending_confirmations[i].caller.mod_id == "dedupe-mod" do pending_confirmation_remove(i)
		}
	}

	// Same mod_id with different mod_caps repeats the same request -> returns existing confirm_id, no duplicate
	r2, p2, _ := confirm_gate(Close_Tab{tab_id = 777}, .Tab_Close, mc2, "", "close 777")
	testing.expect(t, !p2 && r2.error == "needs_confirmation")
	testing.expect_value(t, r2.confirm_id, r1.confirm_id)

	// Fill up to PENDING_PER_CALLER across cap changes -> next distinct target is refused
	for k in 1 ..< PENDING_PER_CALLER {
		rk, pk, _ := confirm_gate(Close_Tab{tab_id = u64(777 + k)}, .Tab_Close, mc2, "", "close tab")
		testing.expect(t, !pk && rk.error == "needs_confirmation")
	}
	rover, pover, _ := confirm_gate(Close_Tab{tab_id = 9999}, .Tab_Close, mc1, "", "close 9999")
	testing.expect(t, !pover && strings.contains(rover.error, "too many confirmations"), rover.error)
}
