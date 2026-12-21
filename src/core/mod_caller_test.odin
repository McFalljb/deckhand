package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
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

// A .Mod caller with no mod_id is refused everything, fail closed (a script cannot be one). Which
// mod may run which command is the authority matrix's (tests/authority/matrix.golden); what a mod
// lists and describes, its namespace and mod.action are tests/cmd/mod_caller.cmd.
@(test)
mod_without_id_fails_closed :: proc(t: ^testing.T) {
	bad_mod := Caller{kind = .Mod, mod_id = "", mod_caps = MOD_CAPS_ALL}
	testing.expect(t, !caller_may(bad_mod, Get_State{}), "empty mod_id must be refused even get_state")
	testing.expect(t, !caller_may_list(bad_mod, command_spec("get_state")^), "empty mod_id must not list get_state")
}

// mod.<id>.* args never in a log line or an event (unredacted encodings too), kept on the wire;
// core commands never shadowed. Names and the size cap: tests/cmd/mod_caller.cmd.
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

	// Anti-shadowing: core commands and mod.action / mod.command cannot be parsed as mod.<id>.*
	_, _, shadow_action := mod_command_parse_type("mod.action")
	testing.expect(t, !shadow_action)
	_, _, shadow_cmd := mod_command_parse_type("mod.command")
	testing.expect(t, !shadow_cmd)
	_, _, shadow_core := mod_command_parse_type("get_state")
	testing.expect(t, !shadow_core)
}

// Critical #191 invariant ("A mod acts as itself"):
// .UI sending mod.action NEVER executes an embedded core command (e.g. set_web_access)
// under .UI privileges; it only validates mod_id/action_id and emits Mod_Action_Event.
@(test)
mod_action_emits_its_event :: proc(t: ^testing.T) {
	seq_before := event_current_seq()
	r := run_command(Mod_Action{mod_id = "untrusted-mod", action_id = "set_web_access", payload_len = 12}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect(t, event_current_seq() > seq_before, "mod.action emits a mod.action event")
	ev_json := event_json(Mod_Action_Event{seq = 7, mod_id = "my_mod", action_id = "refresh", payload_len = 5, caller = .UI})
	testing.expect(t, strings.contains(ev_json, `"event":"mod.action"`))
	testing.expect(t, strings.contains(ev_json, `"mod_id":"my_mod"`))
	testing.expect(t, strings.contains(ev_json, `"action_id":"refresh"`))
	testing.expect(t, strings.contains(ev_json, `"payload_len":5`))
	testing.expect(t, strings.contains(ev_json, `"caller":"ui"`))
}

// Defense in depth: mod_command_apply itself refuses another mod's namespace (run_command's gate
// refuses it first: tests/cmd/mod_caller.cmd).
@(test)
mod_command_apply_refuses_another_namespace :: proc(t: ^testing.T) {
	mod_a := Caller{kind = .Mod, mod_id = "mod-a", mod_caps = {.Display}}
	r_direct, _ := mod_command_apply(Mod_Command{cmd_type = "mod.mod-b.ping", args = `{"x":1}`}, mod_a)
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

// Every mod reports its own errors, whatever it holds: a read_state mod's third in a row disables it
// in core. A report naming another mod is refused and counts for neither.
@(test)
mod_reports_its_own_errors_without_display :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	root := tk_dir(t, "mod-report")
	data, home := fmt.tprintf("%s/data", root), fmt.tprintf("%s/home", root)
	for d in ([]string{data, home}) do os.make_directory_all(d)
	tk_env(t, "DECKHAND_DATA_DIR", data)
	tk_env(t, "HOME", home)
	tk_home(t, data)
	ledger_reset(data)
	mod_host_reset(data, no_spawn = true)
	defer {
		mod_host_reset()
		ledger_reset()
	}
	state.settings.mods_enabled = true
	state.settings.dial_mods = .Free
	for id in ([]string{"reader", "other"}) {
		toml := fmt.tprintf("id = %q\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"read_state\"]\n", id)
		r := run_command(Mod_Propose{id = id, manifest_toml = toml, init_lua = "return 1\n"}, {kind = .UI})
		if !testing.expect(t, r.ok, r.error) do return
	}
	me := Caller{kind = .Mod, mod_id = "reader", mod_caps = {.Read_State}}
	spec := command_spec("mod_report_error")^
	testing.expect(t, caller_may_list(me, spec), "listed for it")
	// the exemption is this command alone, and only for a live mod
	testing.expect(t, !caller_may(me, Mod_Register_Action{action_id = "a", title = "A"}), "the rest still asks for display")
	testing.expect(t, !caller_may({kind = .Mod, mod_caps = MOD_CAPS_ALL}, Mod_Report_Error{error = "x"}), "no mod id: nothing")

	// on the wire: an empty mod_id is a wrong one, not one left out
	wire :: proc(raw: string, me: Caller) -> Result {
		cmd, err := parse_command(raw, context.temp_allocator)
		return err != "" ? fail(err) : run_command(cmd, me)
	}
	for raw in ([]string{`{"type":"mod_report_error","mod_id":"","error":"boom"}`, `{"type":"mod_report_error","mod_id":"","kind":"ok","error":""}`, `{"type":"mod_report_error","mod_id":"other","error":"boom"}`, `{"type":"mod_report_error","mod_id":null,"error":"boom"}`}) {
		testing.expectf(t, !wire(raw, me).ok, "refused: %s", raw)
		testing.expect_value(t, mod_host.mods["reader"].error_count, 0)
	}
	for raw in ([]string{`{"type":"mod_report_error","error":"boom"}`, `{"type":"mod_report_error","mod_id":"reader","error":"boom"}`}) {
		r := wire(raw, me)
		testing.expectf(t, r.ok && strings.contains(r.data, `"mod_id":"reader"`), "its own: %s: %s", raw, r.error)
		testing.expect_value(t, mod_host.mods["reader"].error_count, 1)
		testing.expect(t, wire(`{"type":"mod_report_error","kind":"ok","error":""}`, me).ok && mod_host.mods["reader"].error_count == 0, "and resets it")
	}

	for i in 1 ..= MOD_BLAME_LIMIT {
		r := run_command(Mod_Report_Error{error = "theirs", mod_id = "other"}, me)
		testing.expect(t, !r.ok, "another mod's: refused")
		testing.expect_value(t, mod_host.mods["other"].error_count, 0)
		testing.expect_value(t, mod_host.mods["reader"].error_count, i - 1)
		r = run_command(Mod_Report_Error{error = "mine", kind = "handler", mod_id = i % 2 == 0 ? "reader" : ""}, me)
		testing.expectf(t, r.ok && strings.contains(r.data, `"mod_id":"reader"`), "its own: %s %s", r.error, r.data)
	}
	testing.expect_value(t, mod_status(mod_host.mods["reader"]), Mod_Status.Disabled_Blame)
	testing.expect_value(t, mod_status(mod_host.mods["other"]), Mod_Status.Loaded)
}
