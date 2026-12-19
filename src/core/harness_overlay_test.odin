package core

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

@(private = "file")
ho_tmp_dir :: proc(tag: string) -> string {
	base := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
	if base == "" do base = "/tmp"
	dir := fmt.tprintf("%s/dh-ho-%s-%d-%d", base, tag, posix.getpid(), time.now()._nsec % 1_000_000_000)
	_ = os.make_directory_all(dir, {.Read_User, .Write_User, .Execute_User})
	return dir
}

@(private = "file")
ho_setup :: proc(tag: string) -> string {
	dir := ho_tmp_dir(tag)
	ledger_reset(dir)
	mod_host_reset(dir, no_spawn = true)
	harness_overlays_reset(dir)
	state.settings.mods_enabled = true
	state.settings.mods_paused = false
	state.settings.dial_mods = .Balanced
	return dir
}

@(private = "file")
ho_teardown :: proc() {
	harness_overlays_reset()
	mod_host_reset()
	for &n in state.notices.items do notice_free(&n)
	delete(state.notices.items)
	state.notices = {}
}

@(test)
harness_overlay_guard1_literal_expanded_command_in_ledger :: proc(t: ^testing.T) {
	_ = ho_setup("guard1")
	defer ho_teardown()

	// Use deterministic probe so expansion is host-independent.
	prev_probe := harness_facts_probe
	harness_facts_probe = proc() -> Harness_Facts {
		f: Harness_Facts
		f.bin[.Claude] = "/opt/homebrew/bin/claude"
		f.real[.Claude] = "/opt/homebrew/Caskroom/claude-code@latest/2.1.0/claude"
		return f
	}
	defer harness_facts_probe = prev_probe

	// Local user sets an overlay with template placeholders {pi} / {bin}.
	res := run_command(Harness_Overlay_Set{
		harness     = .Pi,
		row_id      = "pi-subagents",
		install_cmd = "{pi} install npm:pi-subagents@0.90.0",
		update_cmd  = "{pi} install npm:pi-subagents@0.90.0 --force",
		why         = "pin newer subagents",
	}, {kind = .UI})
	testing.expectf(t, res.ok, "valid overlay set should succeed: %s", res.error)
	testing.expect(t, strings.contains(res.data, `"expanded_install_cmd":"pi install npm:pi-subagents@0.90.0"`), res.data)
	testing.expect(t, strings.contains(res.data, `"expanded_update_cmd":"pi install npm:pi-subagents@0.90.0 --force"`), res.data)

	// Ledger diff_summary MUST contain the verbatim expanded commands!
	lres := run_command(Ledger_List{kind = "mod", limit = 20}, {kind = .UI})
	testing.expect(t, lres.ok)
	testing.expect(t, strings.contains(lres.data, "install=pi install npm:pi-subagents@0.90.0"), lres.data)
	testing.expect(t, strings.contains(lres.data, "update=pi install npm:pi-subagents@0.90.0 --force"), lres.data)

	// Guard 1 literal consistency: claude overlay expands using real detected bin/layout and
	// harness_plan returns it literally byte-for-byte without rewriting claude-code -> claude-code@latest.
	r_cl := run_command(Harness_Overlay_Set{
		harness    = .Claude,
		row_id     = "claude",
		update_cmd = "{bin} update --custom claude-code",
		why        = "literal check",
	}, {kind = .UI})
	testing.expectf(t, r_cl.ok, "claude overlay set should succeed: %s", r_cl.error)
	want_cmd := "/opt/homebrew/bin/claude update --custom claude-code"
	testing.expect(t, strings.contains(r_cl.data, fmt.tprintf(`"expanded_update_cmd":"%s"`, want_cmd)), r_cl.data)
	cl_row, _ := harness_row("claude")
	eff_cl := harness_effective_row(cl_row)
	plan := harness_plan(eff_cl, .Update, .Brew, "/opt/homebrew/bin/claude", "/opt/homebrew/Caskroom/claude-code@latest/2.1.0/claude")
	testing.expect_value(t, plan.command, want_cmd)

	// Control chars / NUL / >512 bytes must be refused.
	bad_ctrl := run_command(Harness_Overlay_Set{
		harness     = .Pi,
		row_id      = "pi-subagents",
		install_cmd = "pi install foo\nrm -rf /",
	}, {kind = .UI})
	testing.expect(t, !bad_ctrl.ok, "control chars in install_cmd must be refused")

	too_long := run_command(Harness_Overlay_Set{
		harness     = .Pi,
		row_id      = "pi-subagents",
		install_cmd = strings.repeat("a", 513, context.temp_allocator),
	}, {kind = .UI})
	testing.expect(t, !too_long.ok, ">512 byte install_cmd must be refused")
}

@(test)
harness_overlay_guard2_version_pins_only_tighten :: proc(t: ^testing.T) {
	_ = ho_setup("guard2")
	defer ho_teardown()

	// Strict semver parsing checks (aligned with version_triple: no leading 'v', <= 999999).
	v1, ok1 := harness_semver_parse("1.2.3")
	testing.expect(t, ok1 && v1 == {1, 2, 3})
	v2, ok2 := harness_semver_parse("1.10.0")
	testing.expect(t, ok2 && harness_semver_cmp(v1, v2) < 0)
	for bad in ([]string{"", "1.2", "1.2.3.4", "abc", "v", "v1.2.3", "1000000.0.0", "-1.0.0", "1.2.x"}) {
		_, okb := harness_semver_parse(bad)
		testing.expectf(t, !okb, "malformed semver %q must be rejected", bad)
	}

	// pi-subagents built-in min_version is "0.84.0".
	// Loosening below built-in (0.83.9) MUST be refused even under Free dial and local user!
	state.settings.dial_mods = .Free
	r_loosen_builtin := run_command(Harness_Overlay_Set{
		harness     = .Pi,
		row_id      = "pi-subagents",
		min_version = "0.83.9",
	}, {kind = .UI})
	testing.expect(t, !r_loosen_builtin.ok, "loosening below built-in min_version must be refused")
	testing.expect(t, strings.contains(r_loosen_builtin.error, "version pin may only tighten"), r_loosen_builtin.error)

	// Tightening to 0.90.0 succeeds and updates harness_effective_row!
	r_tight := run_command(Harness_Overlay_Set{
		harness     = .Pi,
		row_id      = "pi-subagents",
		min_version = "0.90.0",
	}, {kind = .UI})
	testing.expectf(t, r_tight.ok, "tightening to 0.90.0 must succeed: %s", r_tight.error)
	base_row, _ := harness_row("pi-subagents")
	eff := harness_effective_row(base_row)
	testing.expect_value(t, eff.min_version, "0.90.0")

	// Loosening below active overlay pin (0.88.0 < 0.90.0) MUST be refused!
	r_loosen_active := run_command(Harness_Overlay_Set{
		harness     = .Pi,
		row_id      = "pi-subagents",
		min_version = "0.88.0",
	}, {kind = .UI})
	testing.expect(t, !r_loosen_active.ok, "loosening below active overlay pin must be refused")
	testing.expect(t, strings.contains(r_loosen_active.error, "version pin may only tighten"), r_loosen_active.error)

	// Malformed semver is refused.
	r_bad := run_command(Harness_Overlay_Set{
		harness     = .Pi,
		row_id      = "pi-subagents",
		min_version = "latest",
	}, {kind = .UI})
	testing.expect(t, !r_bad.ok, "malformed semver must be refused")
}

@(test)
harness_overlay_guard3_no_idle_downgrade_while_working_or_waiting :: proc(t: ^testing.T) {
	_ = ho_setup("guard3")
	defer ho_teardown()

	// Register an overlay with rules mapping "READY" -> .Idle and "APPROVE?" -> .Permission.
	res := run_command(Harness_Overlay_Set{
		harness = .Claude,
		row_id  = "claude",
		status_rules = {
			{match_text = "READY", target_status = .Idle},
			{match_text = "APPROVE?", target_status = .Permission},
		},
	}, {kind = .UI})
	testing.expectf(t, res.ok, "valid status_rules must register: %s", res.error)

	// Guard 3: When core says .Working, .Waiting, or .Question, mapping to .Idle MUST BE BLOCKED!
	for core_st in ([]Status_Mark{.Working, .Progress, .Waiting, .Permission, .Question, .Auth}) {
		got, matched := harness_overlay_eval_status(.Claude, core_st, "READY")
		testing.expectf(t, !matched && got == core_st, "Guard 3 violated for core_st=%v: got=%v matched=%v", core_st, got, matched)
	}

	// Non-downgrading rule (e.g. .Idle -> .Permission or .Working -> .Permission) IS allowed!
	got_p, ok_p := harness_overlay_eval_status(.Claude, .Idle, "APPROVE?")
	testing.expect(t, ok_p && got_p == .Permission)
	got_p2, ok_p2 := harness_overlay_eval_status(.Claude, .Working, "APPROVE?")
	testing.expect(t, ok_p2 && got_p2 == .Permission)

	// Empty match_text or .None target_status must be refused at registration time.
	bad_empty := run_command(Harness_Overlay_Set{
		harness      = .Claude,
		row_id       = "claude",
		status_rules = {{match_text = "   ", target_status = .Working}},
	}, {kind = .UI})
	testing.expect(t, !bad_empty.ok, "empty match_text must be refused")

	bad_none := run_command(Harness_Overlay_Set{
		harness      = .Claude,
		row_id       = "claude",
		status_rules = {{match_text = "foo", target_status = .None}},
	}, {kind = .UI})
	testing.expect(t, !bad_none.ok, "target_status .None must be refused")
}

@(test)
harness_overlay_capabilities_dial_gating_and_mod_deactivation :: proc(t: ^testing.T) {
	dir := ho_setup("caps_dial")
	defer ho_teardown()

	// 1. Mod WITHOUT .Harness_Overlay capability is refused harness_overlay_set.
	no_cap_mod := Caller{kind = .Mod, mod_id = "plain_mod", mod_caps = {.Display, .Read_State}}
	r_denied := run_command(Harness_Overlay_Set{
		harness     = .Pi,
		row_id      = "pi-subagents",
		min_version = "0.91.0",
	}, no_cap_mod)
	testing.expect(t, !r_denied.ok, "mod without Harness_Overlay cap must be refused")

	// harness_overlay_list is denied to .Mod even with all caps.
	cap_mod := Caller{kind = .Mod, mod_id = "ov_mod", mod_caps = {.Display, .Harness_Overlay}}
	r_list_denied := run_command(Harness_Overlay_List{}, cap_mod)
	testing.expect(t, !r_list_denied.ok, "harness_overlay_list must be denied to .Mod")

	// Propose and approve ov_mod so we can test disabling/blaming it later.
	toml := "id = \"ov_mod\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\", \"harness_overlay\"]\n"
	testing.expect(t, run_command(Mod_Propose{id = "ov_mod", manifest_toml = toml, init_lua = "return 1"}, {kind = .Control}).ok)
	testing.expect(t, run_command(Mod_Approve{id = "ov_mod"}, {kind = .UI}).ok)

	// 2. Under Balanced dial, mod's harness_overlay_set parks as PENDING (not active yet!).
	state.settings.dial_mods = .Balanced
	r_set := run_command(Harness_Overlay_Set{
		harness     = .Pi,
		row_id      = "pi-subagents",
		min_version = "0.92.0",
		why         = "bump pin",
	}, cap_mod)
	testing.expectf(t, r_set.ok, "mod with Harness_Overlay cap should park pending: %s", r_set.error)
	testing.expect(t, strings.contains(r_set.data, `"status":"pending"`), r_set.data)
	testing.expect(t, strings.contains(r_set.data, `"mod_id":"ov_mod"`), r_set.data)

	oid := json_path(r_set.data, "overlay_id")
	testing.expect(t, oid != "", "overlay_id must be returned")

	// Pending overlay is NOT applied to harness_effective_row yet.
	base_row, _ := harness_row("pi-subagents")
	testing.expect_value(t, harness_effective_row(base_row).min_version, "0.84.0")

	// Mod cannot approve its own overlay (.User_Here only).
	r_mod_app := run_command(Harness_Overlay_Approve{overlay_id = oid}, cap_mod)
	testing.expect(t, !r_mod_app.ok, "mod must not be able to approve harness overlay")

	// Local user approves -> becomes active and takes effect in harness_effective_row!
	r_app := run_command(Harness_Overlay_Approve{overlay_id = oid}, {kind = .UI})
	testing.expectf(t, r_app.ok, "local user approve must succeed: %s", r_app.error)
	testing.expect_value(t, harness_effective_row(base_row).min_version, "0.92.0")

	// Persistence across reload:
	harness_overlays_reset(dir)
	testing.expect_value(t, harness_effective_row(base_row).min_version, "0.92.0")

	// Another mod cannot remove ov_mod's overlay.
	other_mod := Caller{kind = .Mod, mod_id = "other_mod", mod_caps = {.Harness_Overlay}}
	r_rem_other := run_command(Harness_Overlay_Remove{overlay_id = oid}, other_mod)
	testing.expect(t, !r_rem_other.ok, "mod must not remove another mod's overlay")

	// 3. Disabling ov_mod automatically deactivates/removes its overlay!
	testing.expect(t, run_command(Mod_Disable{id = "ov_mod"}, {kind = .UI}).ok)
	testing.expect_value(t, harness_effective_row(base_row).min_version, "0.84.0")

	// 4. Under Free dial, mod's overlay applies immediately and emits a highlight notification.
	testing.expect(t, run_command(Mod_Approve{id = "ov_mod"}, {kind = .UI}).ok)
	state.settings.dial_mods = .Free
	r_free := run_command(Harness_Overlay_Set{
		harness     = .Pi,
		row_id      = "pi-subagents",
		min_version = "0.93.0",
	}, cap_mod)
	testing.expectf(t, r_free.ok, "free dial overlay set must succeed: %s", r_free.error)
	testing.expect(t, strings.contains(r_free.data, `"status":"active"`), r_free.data)
	testing.expect_value(t, harness_effective_row(base_row).min_version, "0.93.0")

	// Blaming ov_mod (3 consecutive errors) also automatically deactivates its overlay!
	_ = mod_record_error("ov_mod", "err 1")
	_ = mod_record_error("ov_mod", "err 2")
	disabled := mod_record_error("ov_mod", "err 3")
	testing.expect(t, disabled, "3 errors must blame ov_mod")
	testing.expect_value(t, harness_effective_row(base_row).min_version, "0.84.0")
}

@(test)
harness_overlay_guard2_semver_matches_version_triple :: proc(t: ^testing.T) {
	_ = ho_setup("guard2_vt")
	defer ho_teardown()

	// Leading 'v' and numbers > 999999 must be rejected to align with version_triple.
	_, ok_v := harness_semver_parse("v9.0.0")
	testing.expect(t, !ok_v, "leading v must be rejected")
	_, ok_big := harness_semver_parse("1000000.0.0")
	testing.expect(t, !ok_big, "component > 999999 must be rejected")

	r_v := run_command(Harness_Overlay_Set{
		harness     = .Pi,
		row_id      = "pi-subagents",
		min_version = "v9.0.0",
	}, {kind = .UI})
	testing.expect(t, !r_v.ok, "overlay set with v9.0.0 must be rejected")

	r_big := run_command(Harness_Overlay_Set{
		harness     = .Pi,
		row_id      = "pi-subagents",
		min_version = "1000000.0.0",
	}, {kind = .UI})
	testing.expect(t, !r_big.ok, "overlay set with 1000000.0.0 must be rejected")

	// Valid tighter pin "2.0.0" must work seamlessly with harness_version_below.
	r_ok := run_command(Harness_Overlay_Set{
		harness     = .Pi,
		row_id      = "pi-subagents",
		min_version = "2.0.0",
	}, {kind = .UI})
	testing.expectf(t, r_ok.ok, "valid pin 2.0.0 must succeed: %s", r_ok.error)
	base_row, _ := harness_row("pi-subagents")
	eff := harness_effective_row(base_row)
	testing.expect_value(t, eff.min_version, "2.0.0")
	testing.expect(t, harness_version_below("1.9.0", eff.min_version), "1.9.0 must be below effective pin 2.0.0")
}

@(test)
harness_overlay_deactivation_loads_unloaded_store :: proc(t: ^testing.T) {
	dir := ho_setup("deact_unload")
	defer ho_teardown()

	toml := "id = \"ov_lazy\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\", \"harness_overlay\"]\n"
	testing.expect(t, run_command(Mod_Propose{id = "ov_lazy", manifest_toml = toml, init_lua = "return 1"}, {kind = .Control}).ok)
	testing.expect(t, run_command(Mod_Approve{id = "ov_lazy"}, {kind = .UI}).ok)

	state.settings.dial_mods = .Free
	cap_mod := Caller{kind = .Mod, mod_id = "ov_lazy", mod_caps = {.Display, .Harness_Overlay}}
	r_set := run_command(Harness_Overlay_Set{
		harness     = .Pi,
		row_id      = "pi-subagents",
		min_version = "0.95.0",
	}, cap_mod)
	testing.expectf(t, r_set.ok, "overlay set must succeed: %s", r_set.error)

	// Simulate fresh core start where overlay_store has NOT been loaded into memory yet!
	harness_overlays_reset(dir)

	// Disabling the mod must load the store and deactivate the persisted overlay on disk.
	testing.expect(t, run_command(Mod_Disable{id = "ov_lazy"}, {kind = .UI}).ok)
	base_row, _ := harness_row("pi-subagents")
	testing.expect_value(t, harness_effective_row(base_row).min_version, "0.84.0")

	// Also verify it was persisted as removed on disk across another reload.
	harness_overlays_reset(dir)
	testing.expect_value(t, harness_effective_row(base_row).min_version, "0.84.0")

	// Same test for Restart_Without_Mods when overlay_store is unloaded.
	testing.expect(t, run_command(Mod_Approve{id = "ov_lazy"}, {kind = .UI}).ok)
	r_set2 := run_command(Harness_Overlay_Set{
		harness     = .Pi,
		row_id      = "pi-subagents",
		min_version = "0.96.0",
	}, cap_mod)
	testing.expectf(t, r_set2.ok, "second overlay set must succeed: %s", r_set2.error)
	harness_overlays_reset(dir)

	testing.expect(t, run_command(Restart_Without_Mods{}, {kind = .UI}).ok)
	state.settings.mods_paused = false // unpause so we prove the overlay itself was removed, not merely gated
	testing.expect_value(t, harness_effective_row(base_row).min_version, "0.84.0")
	harness_overlays_reset(dir)
	testing.expect_value(t, harness_effective_row(base_row).min_version, "0.84.0")
}

@(test)
harness_overlay_owner_kind_mod_named_user :: proc(t: ^testing.T) {
	_ = ho_setup("owner_kind")
	defer ho_teardown()

	// 1. Local user sets an overlay on pi-subagents.
	r_user := run_command(Harness_Overlay_Set{
		harness     = .Pi,
		row_id      = "pi-subagents",
		min_version = "0.90.0",
		why         = "user pin",
	}, {kind = .UI})
	testing.expectf(t, r_user.ok, "user overlay set must succeed: %s", r_user.error)
	user_oid := json_path(r_user.data, "overlay_id")
	testing.expect(t, user_oid != "")

	// 2. A mod whose mod_id is literally "user" (with .Harness_Overlay).
	toml := "id = \"user\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\", \"harness_overlay\"]\n"
	testing.expect(t, run_command(Mod_Propose{id = "user", manifest_toml = toml, init_lua = "return 1"}, {kind = .Control}).ok)
	testing.expect(t, run_command(Mod_Approve{id = "user"}, {kind = .UI}).ok)

	state.settings.dial_mods = .Free
	mod_user := Caller{kind = .Mod, mod_id = "user", mod_caps = {.Display, .Harness_Overlay}}

	// Mod "user" MUST NOT be able to remove the local user's overlay!
	r_rem := run_command(Harness_Overlay_Remove{overlay_id = user_oid}, mod_user)
	testing.expect(t, !r_rem.ok, "mod named 'user' must NOT remove local user's overlay")

	// Mod "user" sets its own overlay; ledger must record who = "mod:user".
	r_mod := run_command(Harness_Overlay_Set{
		harness     = .Pi,
		row_id      = "pi-subagents",
		min_version = "0.95.0",
		why         = "mod pin",
	}, mod_user)
	testing.expectf(t, r_mod.ok, "mod named 'user' overlay set must succeed: %s", r_mod.error)

	lres := run_command(Ledger_List{kind = "mod", limit = 20}, {kind = .UI})
	testing.expect(t, lres.ok)
	testing.expect(t, strings.contains(lres.data, `"who":"mod:user"`), lres.data)

	base_row, _ := harness_row("pi-subagents")
	testing.expect_value(t, harness_effective_row(base_row).min_version, "0.95.0")

	// Mod_Disable("user") MUST deactivate mod "user"'s overlay while keeping local user's overlay!
	testing.expect(t, run_command(Mod_Disable{id = "user"}, {kind = .UI}).ok)
	testing.expect_value(t, harness_effective_row(base_row).min_version, "0.90.0")

	// Re-enable mod "user", add another overlay, and test Restart_Without_Mods.
	testing.expect(t, run_command(Mod_Approve{id = "user"}, {kind = .UI}).ok)
	r_mod2 := run_command(Harness_Overlay_Set{
		harness     = .Pi,
		row_id      = "pi-subagents",
		min_version = "0.97.0",
	}, mod_user)
	testing.expectf(t, r_mod2.ok, "second mod overlay set must succeed: %s", r_mod2.error)
	testing.expect_value(t, harness_effective_row(base_row).min_version, "0.97.0")

	testing.expect(t, run_command(Restart_Without_Mods{}, {kind = .UI}).ok)
	state.settings.mods_paused = false
	testing.expect_value(t, harness_effective_row(base_row).min_version, "0.90.0")
}

@(test)
harness_overlay_guard3_broadened_and_real_status_path :: proc(t: ^testing.T) {
	_ = ho_setup("guard3_real")
	defer ho_teardown()

	// Register overlay rules testing broadened Guard 3 and real status path.
	res := run_command(Harness_Overlay_Set{
		harness = .Claude,
		row_id  = "claude",
		status_rules = {
			{match_text = "DONE_TXT", target_status = .Done},
			{match_text = "EXIT_TXT", target_status = .Exited},
			{match_text = "IDLE_TXT", target_status = .Idle},
			{match_text = "APPROVE?", target_status = .Permission},
		},
	}, {kind = .UI})
	testing.expectf(t, res.ok, "overlay set must succeed: %s", res.error)

	// (a) Broadened Guard 3 blocks .Permission -> .Done, .Working -> .Exited, .Error -> .Idle.
	g1, m1 := harness_overlay_eval_status(.Claude, .Permission, "DONE_TXT")
	testing.expectf(t, !m1 && g1 == .Permission, "Guard 3 must block .Permission -> .Done (got %v, %v)", g1, m1)
	g2, m2 := harness_overlay_eval_status(.Claude, .Working, "EXIT_TXT")
	testing.expectf(t, !m2 && g2 == .Working, "Guard 3 must block .Working -> .Exited (got %v, %v)", g2, m2)
	g3, m3 := harness_overlay_eval_status(.Claude, .Error, "IDLE_TXT")
	testing.expectf(t, !m3 && g3 == .Error, "Guard 3 must block .Error -> .Idle (got %v, %v)", g3, m3)

	// (b) Wire into real Program_Status path on a Claude tab.
	// Program_Status updates package-global events.odin tab_last_status map on first insert.
	prev_alloc := context.allocator
	context.allocator = runtime.heap_allocator()
	defer context.allocator = prev_alloc
	events_reset()
	tab_id: u64 = 9901
	tab := Tab{
		id     = tab_id,
		status = .Running,
		kind   = Agent_Tab{harness = .Claude},
		prog   = {progress = -1},
	}
	sess := Open_Session{id = 9900, tabs = make([dynamic]Tab, runtime.heap_allocator())}
	append(&sess.tabs, tab)
	append(&state.open_sessions, sess)
	defer {
		for &s in state.open_sessions {
			if s.id == 9900 {
				for &tb in s.tabs do prog_summary_free(&tb.prog)
				delete(s.tabs)
			}
		}
		delete(state.open_sessions)
		state.open_sessions = {}
		for &n in state.notices.items do notice_free(&n)
		delete(state.notices.items)
		state.notices = {}
		events_reset()
	}

	// Idle + matching text "APPROVE?" -> upgraded to .Permission!
	r1 := run_command(Program_Status{tab_id = tab_id, summary = {state = .Idle, app = "claude", msg = "APPROVE?", progress = -1}}, {kind = .Internal})
	testing.expectf(t, r1.ok, "Program_Status must succeed: %s", r1.error)
	_, tb1, _ := find_tab(tab_id)
	testing.expect(t, tb1 != nil)
	if tb1 != nil {
		testing.expect_value(t, status_mark(tab_status_view(tb1^)), Status_Mark.Permission)
	}

	// Working + "IDLE_TXT" -> Guard 3 refuses downgrade, stays .Working!
	r2 := run_command(Program_Status{tab_id = tab_id, summary = {state = .Working, app = "claude", msg = "IDLE_TXT", progress = -1}}, {kind = .Internal})
	testing.expect(t, r2.ok)
	_, tb2, _ := find_tab(tab_id)
	if tb2 != nil {
		testing.expect_value(t, status_mark(tab_status_view(tb2^)), Status_Mark.Working)
	}

	// Permission + "DONE_TXT" -> Guard 3 refuses downgrade, stays .Permission!
	r3 := run_command(Program_Status{tab_id = tab_id, summary = {state = .Blocked, kind = .Permission, app = "claude", msg = "DONE_TXT", progress = -1}}, {kind = .Internal})
	testing.expect(t, r3.ok)
	_, tb3, _ := find_tab(tab_id)
	if tb3 != nil {
		testing.expect_value(t, status_mark(tab_status_view(tb3^)), Status_Mark.Permission)
	}
}

@(test)
harness_overlay_gated_by_mods_active :: proc(t: ^testing.T) {
	_ = ho_setup("mods_gate")
	defer ho_teardown()

	toml := "id = \"gate_mod\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\", \"harness_overlay\"]\n"
	testing.expect(t, run_command(Mod_Propose{id = "gate_mod", manifest_toml = toml, init_lua = "return 1"}, {kind = .Control}).ok)
	testing.expect(t, run_command(Mod_Approve{id = "gate_mod"}, {kind = .UI}).ok)

	state.settings.dial_mods = .Free
	cap_mod := Caller{kind = .Mod, mod_id = "gate_mod", mod_caps = {.Display, .Harness_Overlay}}
	r_m := run_command(Harness_Overlay_Set{
		harness      = .Pi,
		row_id       = "pi-subagents",
		min_version  = "0.94.0",
		status_rules = {{match_text = "ASK_OK", target_status = .Permission}},
	}, cap_mod)
	testing.expectf(t, r_m.ok, "mod overlay set must succeed: %s", r_m.error)

	// User-owned overlay on codex should NOT be suspended when mods are paused.
	r_u := run_command(Harness_Overlay_Set{
		harness     = .Codex,
		row_id      = "codex",
		min_version = "9.0.0",
	}, {kind = .UI})
	testing.expectf(t, r_u.ok, "user overlay set must succeed: %s", r_u.error)

	pi_row, _ := harness_row("pi-subagents")
	cx_row, _ := harness_row("codex")

	testing.expect_value(t, harness_effective_row(pi_row).min_version, "0.94.0")
	st1, ok1 := harness_overlay_eval_status(.Pi, .Idle, "ASK_OK")
	testing.expect(t, ok1 && st1 == .Permission)

	// Pausing mods immediately suspends mod-owned overlays in BOTH effective_row and eval_status.
	testing.expect(t, run_command(Set_Mods_Paused{paused = true}, {kind = .UI}).ok)
	testing.expect_value(t, harness_effective_row(pi_row).min_version, "0.84.0")
	st2, ok2 := harness_overlay_eval_status(.Pi, .Idle, "ASK_OK")
	testing.expect(t, !ok2 && st2 == .Idle)
	// User-owned overlay still applies!
	testing.expect_value(t, harness_effective_row(cx_row).min_version, "9.0.0")

	// Unpausing restores mod-owned overlays.
	testing.expect(t, run_command(Set_Mods_Paused{paused = false}, {kind = .UI}).ok)
	testing.expect_value(t, harness_effective_row(pi_row).min_version, "0.94.0")
}

@(test)
harness_overlay_per_mod_cap_separate_from_user :: proc(t: ^testing.T) {
	_ = ho_setup("per_mod_cap")
	defer ho_teardown()

	state.settings.dial_mods = .Balanced
	cap_mod := Caller{kind = .Mod, mod_id = "spam_mod", mod_caps = {.Display, .Harness_Overlay}}
	for i in 0 ..< HARNESS_OVERLAY_MAX_PER_MOD {
		r := run_command(Harness_Overlay_Set{
			harness     = .Pi,
			row_id      = "pi-subagents",
			min_version = fmt.tprintf("1.0.%d", i),
		}, cap_mod)
		testing.expectf(t, r.ok, "overlay %d within per-mod cap should succeed: %s", i, r.error)
	}
	// 17th overlay from the same mod must fail.
	r_over := run_command(Harness_Overlay_Set{
		harness     = .Pi,
		row_id      = "pi-subagents",
		min_version = "1.0.99",
	}, cap_mod)
	testing.expect(t, !r_over.ok, "17th overlay from same mod must be rejected")

	// Local user capacity is unaffected.
	r_user := run_command(Harness_Overlay_Set{
		harness     = .Pi,
		row_id      = "pi-subagents",
		min_version = "2.0.0",
	}, {kind = .UI})
	testing.expectf(t, r_user.ok, "local user overlay must succeed independently of mod cap: %s", r_user.error)
}

@(test)
harness_overlay_undo_keeps_approval_pending :: proc(t: ^testing.T) {
	dir := ho_setup("undo")
	defer ho_teardown()
	defer ledger_reset()
	ui := Caller{kind = .UI}
	mod := Caller{kind = .Mod, mod_id = "example", mod_caps = {.Harness_Overlay}}
	row, _ := harness_row("pi-subagents")
	r := run_command(Harness_Overlay_Set{harness = .Pi, row_id = row.id, min_version = "0.92.0"}, mod)
	oid := json_path(r.data, "overlay_id")
	if !testing.expect(t, r.ok && run_command(Harness_Overlay_Approve{overlay_id = oid}, ui).ok) do return
	testing.expect_value(t, harness_effective_row(row).min_version, "0.92.0")
	u := run_command(Ledger_Undo{id = fmt.tprintf("mod:overlay:%s", oid)}, ui)
	testing.expect(t, u.ok, u.error)
	testing.expect_value(t, harness_effective_row(row).min_version, row.min_version)
	other := Harness_Overlay_Set{harness = .Pi, row_id = row.id, min_version = "0.94.0"}
	testing.expect(t, run_command(other, ui).ok)
	path := fmt.tprintf("%s/%s", dir, HARNESS_OVERLAYS_FILE)
	body, _ := os.read_entire_file(path, context.temp_allocator)
	testing.expect(t, strings.contains(string(body), `"status":"pending"`))
	for invalid in ([]string{"not JSON", `{"v":9,"overlays":[]}`, `{"v":1,"overlays":[{"overlay_id":"o","owner_kind":"unknown","mod_id":"example","harness":"pi","row_id":"pi-subagents","status":"active"}]}`}) {
		testing.expect(t, tk_write(path, invalid))
		testing.expect(t, !run_command(other, ui).ok)
		body, _ = os.read_entire_file(path, context.temp_allocator)
		testing.expect_value(t, string(body), invalid)
	}
}
