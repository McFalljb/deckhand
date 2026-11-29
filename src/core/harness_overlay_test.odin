package core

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

	// Strict semver parsing checks.
	v1, ok1 := harness_semver_parse("v1.2.3")
	testing.expect(t, ok1 && v1 == {1, 2, 3})
	v2, ok2 := harness_semver_parse("1.10.0")
	testing.expect(t, ok2 && harness_semver_cmp(v1, v2) < 0)
	for bad in ([]string{"", "1.2", "1.2.3.4", "abc", "v", "-1.0.0", "1.2.x"}) {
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
