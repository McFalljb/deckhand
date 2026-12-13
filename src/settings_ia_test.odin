package main

// PR 5 unit tests: 4-Group / 12-Page Settings IA, Global Settings Search,
// Complete Authoring Pages (Instructions, Subagents 15 YAML keys + lint + 5-harness preview,
// Skills +New/Lock/Pin/allow_atlas_patches/scope_models/Stale/Verify/Lint, Policies CRUD,
// Safety Prompts, Automation custom Job Limits + pi_path, Antigravity extended Add + agy_default_flags,
// Harness Overlays, Machine_Add name+via, Agents_Md_Propose, Mod_Check, and separate-core async polling).

import "base:runtime"
import "core:fmt"
import "core:math"
import "core:mem/virtual"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"
import cw "corewire"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

// Picks val in the open picker, as a click on its row would.
@(private = "file")
sp_ia_pick :: proc(val: string) {
	cb := picker.cb
	picker_close()
	if cb.on_pick != nil do cb.on_pick(val, true, {}, cb.user_data)
}

// Shared by Settings IA, Skills and Polish. Drop editors before tab ids can be reused,
// and clear pending loads while the test's HOME and data directory are still installed.
@(private = "file")
sp_test_clear :: proc() {
	context.allocator = runtime.heap_allocator()
	core.inbox_drain()
	ids := make([dynamic]u64, context.temp_allocator)
	for id, _ in editors do append(&ids, id)
	for id in ids do editor_drop(id)
	if picker_open() do picker_close(cancelled = true)
	atlas_page_cleanup()
	settings_page_async_clear(abandon = false)
	sp_edit_end()
	sp_clear_active_field()
	when ODIN_TEST do sp_md_reset() // the window files are in the app build too: the hook is test-only
	toast_clear()

	// Release owned storage before resetting whole sections, including drawers and
	// selection flags that a failed test might leave open. Async ops are gone above.
	sp_inst_propose_clear()
	sp_sections_set_str(&sp_inst_propose.selected_project, "")
	for field in ([]^Text_Field{
		&spage.search, &spage.edit.field, &spage.edit.name_field,
		&sp_skill.search_field, &sp_skill.new_name_field, &sp_skill.new_desc_field,
		&sp_sub.search_field, &sp_sub.new_slug_field, &sp_sub.clone_field,
		&sp_pol.search, &sp_pol.id_field, &sp_pol.threshold_field, &sp_pol.max_trig_field,
		&sp_pol.shadow_days_field, &sp_pol.projects_field, &sp_pol.models_field, &sp_pol.why_field,
		&sp_mods.search, &sp_atlas_budget.field, &sp_job_limit_edit.field,
		&sp_agy_add.dir_field, &sp_agy_add.name_field, &sp_agy_add.project_field, &sp_agy_add.location_field,
	}) {
		delete(field.buf)
	}
	for s in ([]^string{
		&spage.query, &sp_skill.sel_key, &sp_skill.pending_name, &sp_skill.file_path, &sp_skill.file_text,
		&sp_skill.new_projects_csv, &sp_skill.new_err, &sp_skill.verify_for_skill,
		&sp_skill.verify_summary, &sp_skill.verify_digest, &sp_sub.sel_key, &sp_sub.pending_key, &sp_sub.new_err,
		&sp_pol.selected_id, &sp_pol.err, &sp_pol.form_sig, &sp_pol.mod_check_summary, &sp_mods.selected_id,
		&sp_overlays.err, &sp_agy_add.err, &sp_atlas_budget.err, &sp_job_limit_edit.err,
	}) {
		sp_sections_set_str(s, "")
	}
	for issue in sp_skill.verify_issues do delete(issue)
	delete(sp_skill.verify_issues)
	delete(sp_pol.mod_check_oob_mod_ids) // settings_page_async_clear freed the entries
	if sp_overlays.arena_init do virtual.arena_destroy(&sp_overlays.arena)
	for key in spage.more do delete(key)
	delete(spage.more)
	delete(spage.items)
	delete(spage.detached_edits)
	virtual.arena_destroy(&spage.arena)
	virtual.arena_destroy(&sp_rows.arena)
	sp_rows = {}
	spage = {sel = -1, section = .Appearance}
	sp_skill = {filter = .All, view_mode = .Summary}
	sp_sub = {filter = .All, view_mode = .Summary}
	sp_pol = {}
	sp_mods = {}
	sp_overlays = {}
	sp_agy_add = {}
	sp_atlas_budget = {}
	sp_job_limit_edit = {}
	sp_confirm_ui = {}
}

@(private = "package")
sp_test_fresh :: proc(t: ^testing.T) -> (base, notes, proj: string) {
	sp_test_clear()
	context.allocator = tk_window_reset()
	state.layout.left_open = true
	core.platform.notify = proc(title, body: string) {}
	app.window_active = true
	ui_hover = nil
	deck = {cards = deck.cards}
	state.settings.reduce_motion = true

	base = core.tk_dir(t, "dh-settings")
	home := fmt.tprintf("%s/home", base)
	notes = fmt.aprintf("%s/notes", base)
	proj = fmt.aprintf("%s/code/proj", base)
	os.make_directory_all(fmt.tprintf("%s/.pi/agent", home))
	os.make_directory_all(fmt.tprintf("%s/.git", proj))
	core.tk_env(t, "HOME", home)
	for name in ([]string{"PI_CODING_AGENT_DIR", "XDG_CONFIG_HOME", "CLAUDE_CONFIG_DIR", "CODEX_HOME", "COPILOT_HOME"}) {
		core.tk_env_unset(t, name)
	}
	core.tk_home(t, fmt.aprintf("%s/data", base))
	os.make_directory_all(core.home_root)
	state.settings.home_dir = strings.clone(notes)
	testing.cleanup(t, proc(p: rawptr) {
		sp_test_clear()
		_ = tk_window_reset()
		probes := (^type_of(core.harness_installed_probe))(p)
		core.harness_installed_probe = probes^
		free(probes, runtime.heap_allocator())
		core.harness_checklist_forget()
	}, new_clone(core.harness_installed_probe))
	core.harness_installed_probe[.Pi] = stand_in_installed
	core.harness_installed_probe[.Claude] = stand_in_installed
	core.harness_checklist_forget()
	core.tk_shell_session(proj)
	return
}

@(private = "file")
sp_ia_test_setup :: proc(t: ^testing.T) -> (base, notes, proj: string) {
	base, notes, proj = sp_test_fresh(t)
	os.make_directory_all(fmt.tprintf("%s/skills", notes))
	os.make_directory_all(fmt.tprintf("%s/memory", notes))
	state.layout.right_open = true
	os.make_directory_all(fmt.tprintf("%s/instructions/agents", notes))
	return
}

// 1. All 12 Settings sections + Project render cleanly with zero layout overflow (narrow & standard)
//    and legacy scene aliases Folders -> Sessions, Deckhand -> Appearance resolve cleanly.
@(test)
settings_ia_all_12_sections_layout_and_legacy_aliases :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	sp_ia_test_setup(t)
	frames0 := core.app_frames_called
	core.app_frames_called = max(frames0, 1) // layout only: the page's rows built once, as between frames
	defer core.app_frames_called = frames0

	testing.expect_value(t, len(core.Setting_Section), 13) // 12 pages + .Project
	settings_page_open(.Appearance)
	core.inbox_drain()
	_ = ui_layout(1280, AUDIT_H)

	// Legacy scene aliases
	fk := settings_page_slot("Folders")
	dk := settings_page_slot("Deckhand")
	testing.expect(t, fk >= 0 && spage.items[fk].section == .Sessions, "Folders alias maps to .Sessions")
	testing.expect(t, dk >= 0 && spage.items[dk].section == .Appearance, "Deckhand alias maps to .Appearance")

	// Sweep all 13 sections at narrow (WINDOW_MIN_W) and standard (1280) widths
	problems := 0
	for w in ([2]f32{WINDOW_MIN_W, 1280}) {
		for sec in core.Setting_Section {
			spage.section = sec
			_ = ui_layout(w, AUDIT_H)
			cmds := ui_layout(w, AUDIT_H)
			for b in audit(cmds, fmt.tprintf("ia w=%v sec=%v", w, sec), w) {
				problems += 1
				if problems <= 20 do testing.expectf(t, false, "%s", b)
			}
		}
	}
	// Also audit with open editors at narrow & standard widths:
	// a subagent's detail (its Model and Thinking quick controls), Skills + New Skill, Policies
	// editor, Agents Antigravity Add, Machines Add.
	atlas_subprof_refresh(force = true)
	if len(atlas_page.subagent_profiles.profiles) > 0 do sp_sub_select_profile_idx(0)
	sp_skill_new_open()
	sp_pol_start_new()
	sp_agy_add_open()
	for w in ([2]f32{WINDOW_MIN_W, 1280}) {
		spage.section = .Subagents
		_ = ui_layout(w, AUDIT_H)
		for b in audit(ui_layout(w, AUDIT_H), fmt.tprintf("ia open-editor w=%v Subagents", w), w) {
			problems += 1
			if problems <= 20 do testing.expectf(t, false, "%s", b)
		}
		spage.section = .Skills
		_ = ui_layout(w, AUDIT_H)
		for b in audit(ui_layout(w, AUDIT_H), fmt.tprintf("ia open-editor w=%v Skills+New", w), w) {
			problems += 1
			if problems <= 20 do testing.expectf(t, false, "%s", b)
		}
		spage.section = .Policies
		_ = ui_layout(w, AUDIT_H)
		for b in audit(ui_layout(w, AUDIT_H), fmt.tprintf("ia open-editor w=%v Policies+Edit", w), w) {
			problems += 1
			if problems <= 20 do testing.expectf(t, false, "%s", b)
		}
		spage.section = .Agents
		_ = ui_layout(w, AUDIT_H)
		for b in audit(ui_layout(w, AUDIT_H), fmt.tprintf("ia open-editor w=%v Agents+AgyAdd", w), w) {
			problems += 1
			if problems <= 20 do testing.expectf(t, false, "%s", b)
		}
		state.settings.remote_machines = true
		spage.section = .Machines
		sp_edit_begin(.Add_Machine, "", "dev@box")
		_ = ui_layout(w, AUDIT_H)
		for b in audit(ui_layout(w, AUDIT_H), fmt.tprintf("ia open-editor w=%v Machines+Add", w), w) {
			problems += 1
			if problems <= 20 do testing.expectf(t, false, "%s", b)
		}
		sp_edit_end()
	}
	testing.expect_value(t, problems, 0)
}

// 2. Global Settings Search finds newly registered Atlas dials/budget/retention/flags AND live
//    Subagents, Skills, Policies, and Mods, jumping to the section & selecting the item on click.
@(test)
settings_ia_global_search_indexes_registry_and_live_entities :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	sp_ia_test_setup(t)

	// Registry hits for newly registered Atlas, Automation, Harnesses, Safety settings
	for tc in ([]struct{ q, want_id: string }{
		{"retention", "memory_fts_retention_days"},
		{"review token budget", "review_daily_token_budget"},
		{"dial mods", "dial_mods"},
		{"atlas skills dial", "dial_atlas_skills"},
		{"antigravity flags", "agy_default_flags"},
		{"pi binary path", "pi_path"},
		{"pause all jobs", "jobs_paused"},
		{"caller confirmation", "confirm_policy"},
		{"close tab confirmation", "confirm_close"},
		{"lua mods enabled", "mods_enabled"},
		{"atlas name", "agent_name"},
	}) {
		hits := core.settings_search(tc.q)
		found := false
		for h in hits do if h.kind == .Setting && h.setting != nil && h.setting.id == tc.want_id do found = true
		testing.expectf(t, found, "settings_search(%q) must find %q", tc.q, tc.want_id)
	}

	// Seed 2 items per live entity so non-zero index (idx = 1) jump-and-select & sp_results real layout are verified!
	atlas_subprof_apply(core.Result{ok = true, data = `{"agents_dir":"/tmp","profiles":[{"role":"first-agent","slug":"first-agent","is_builtin":false,"scope_kind":"global","project_path":"","title":"First","description":"First profile","read_only":false,"mode":"writer","model":"","thinking":"","fallback_models":[],"cross_provider":false,"tools":[],"exclude_tools":[],"skills":[],"mcp_servers":[],"harnesses":[],"projects":[],"async":false,"timeout_ms":0,"path":"/tmp/first.md","exists":true,"customized":true,"text":"","default_text":"","hash":"h0","bytes":10,"lines":1,"estimated_tokens":2,"shadowed_by":[]},{"role":"sec-auditor","slug":"sec-auditor","is_builtin":false,"scope_kind":"global","project_path":"","title":"Security Auditor","description":"Checks auth invariants","read_only":true,"mode":"read-only","model":"anthropic/claude-sonnet-4","thinking":"high","fallback_models":[],"cross_provider":false,"tools":["read"],"exclude_tools":[],"skills":[],"mcp_servers":[],"harnesses":[],"projects":[],"async":false,"timeout_ms":0,"path":"/tmp/sec-auditor.md","exists":true,"customized":true,"text":"","default_text":"","hash":"h1","bytes":10,"lines":1,"estimated_tokens":2,"shadowed_by":[]}],"custom_files":[],"templates":[]}`})
	atlas_skills_apply(core.Result{ok = true, data = `{"deckhand_skills":[{"name":"alpha-skill","description":"Active skill","status":"active","created_by":"user","version":1,"usage_count":2,"last_used_ts":1700000000,"locked":false,"pinned":false,"allow_atlas_patches":true,"evidence":"","scope_harnesses":[],"scope_projects":[],"scope_models":[],"scope_invalid":false,"path":"/tmp/alpha/SKILL.md","assets":{"file_count":0,"total_bytes":0,"has_assets":false,"trusted":true,"dirty":false},"shadowed_by":[]},{"name":"deploy-verify","description":"Verify deploy checklist","status":"stale","created_by":"agent","version":2,"usage_count":4,"last_used_ts":1700000000,"locked":false,"pinned":false,"allow_atlas_patches":true,"evidence":"Failed twice in CI","scope_harnesses":[],"scope_projects":[],"scope_models":[],"scope_invalid":false,"path":"/tmp/SKILL.md","assets":{"file_count":0,"total_bytes":0,"has_assets":false,"trusted":true,"dirty":false},"shadowed_by":[]}],"native_skills":[]}`})
	atlas_policies_apply(core.Result{ok = true, data = `{"count":2,"policies":[{"id":"err-first","kind":"error_streak_redirect","rule":"","enabled":true,"threshold":3,"max_triggers_per_session":3,"scope_projects":"","scope_harnesses":"","scope_models":"","shadow_mode":false,"shadow_until_ts":0,"why":"First","created_by":"user","created_ts":1,"updated_ts":1,"nudge_text":"","shadow_active":false,"shadow_hits_7d":0,"shadow_summary":""},{"id":"rg-guard","kind":"command_guard","rule":"prefer_rg_over_grep","enabled":true,"threshold":1,"max_triggers_per_session":3,"scope_projects":"","scope_harnesses":"pi","scope_models":"","shadow_mode":false,"shadow_until_ts":0,"why":"Faster search","created_by":"user","created_ts":1,"updated_ts":1,"nudge_text":"","shadow_active":false,"shadow_hits_7d":0,"shadow_summary":""}]}`})
	atlas_mods_apply(core.Result{ok = true, data = `{"enabled":true,"paused":false,"dial":"balanced","mods":[{"id":"first-mod","name":"First Mod","version":"1.0.0","description":"First","created_by":"user","claim":"","metric":"","status":"loaded","hold":"","hash":"abc0","caps":[],"pending_caps":[],"errors":0,"use_count":0,"error_count_total":0,"total_ms":0,"last_used_ts":0,"first_seen_ts":0,"baseline_metric":0,"current_metric":0,"archived":false,"last_error":"","host_mode":"","actions":[]},{"id":"focus-timer","name":"Focus Timer","version":"1.0.0","description":"Tracks focus intervals","created_by":"user","claim":"Reduces context switches","metric":"","status":"loaded","hold":"","hash":"abc","caps":[],"pending_caps":[],"errors":0,"use_count":0,"error_count_total":0,"total_ms":0,"last_used_ts":0,"first_seen_ts":0,"baseline_metric":0,"current_metric":0,"archived":false,"last_error":"","host_mode":"","actions":[]}]}`})

	sub_hits := sp_live_search_matches("sec-auditor")
	testing.expect(t, len(sub_hits) == 1 && sub_hits[0].kind == .Subagent && sub_hits[0].idx == 1, "live search finds subagent at idx=1")
	sk_hits := sp_live_search_matches("deploy-verify")
	testing.expect(t, len(sk_hits) == 1 && sk_hits[0].kind == .Skill && sk_hits[0].idx == 1, "live search finds skill at idx=1")
	pol_hits := sp_live_search_matches("rg-guard")
	testing.expect(t, len(pol_hits) == 1 && pol_hits[0].kind == .Policy && pol_hits[0].idx == 1, "live search finds policy at idx=1")
	mod_hits := sp_live_search_matches("Focus Timer")
	testing.expect(t, len(mod_hits) == 1 && mod_hits[0].kind == .Mod && mod_hits[0].idx == 1, "live search finds mod at idx=1")

	// Render real sp_results layout for live search and verify Stale filter matches only deploy-verify
	settings_page_open(.Appearance)
	core.inbox_drain()
	tf_set(&spage.search, "sec-auditor")
	cmds := ui_layout(1280, AUDIT_H)
	testing.expect_value(t, len(audit(cmds, "sp_results live search", 1280)), 0)

	// Jumping from a search hit at idx=1 switches section and selects the exact non-zero item
	settings_ex_click({kind = .Search_Jump_Subagent, idx = 1})
	testing.expect_value(t, spage.section, core.Setting_Section.Subagents)
	testing.expect_value(t, sp_sub.sel_key, "sec-auditor")

	settings_ex_click({kind = .Search_Jump_Skill, idx = 1})
	testing.expect_value(t, spage.section, core.Setting_Section.Skills)
	testing.expect_value(t, sp_skill.sel_key, "deploy-verify")
	testing.expect(t, !sp_skill_matches_filter(atlas_page.skills[0], .Stale, ""), "active skill excluded by Stale filter")
	testing.expect(t, sp_skill_matches_filter(atlas_page.skills[1], .Stale, ""), "stale skill matched by Stale filter")

	settings_ex_click({kind = .Search_Jump_Policy, idx = 1})
	testing.expect_value(t, spage.section, core.Setting_Section.Policies)
	testing.expect_value(t, sp_pol.selected_id, "rg-guard")

	settings_ex_click({kind = .Search_Jump_Mod, idx = 1})
	testing.expect_value(t, spage.section, core.Setting_Section.Mods)
	testing.expect_value(t, sp_mods_find_selected(), 1) // the mod, not the list's first

	// a narrow window: each jump shows its item's detail (the section switch starts the pane over)
	for jump in ([]Hit_Spage_Ex{{kind = .Search_Jump_Subagent, idx = 1}, {kind = .Search_Jump_Skill, idx = 1}, {kind = .Search_Jump_Policy, idx = 1}, {kind = .Search_Jump_Mod, idx = 1}}) {
		spage.section = .Appearance // from another section, its list shown
		_ = ui_layout(800, 600)
		sp_md_back()
		settings_ex_click(jump)
		frame := ui_settle(800, 600, 3)
		if jump.kind == .Search_Jump_Skill {
			testing.expect(t, strings.contains(ia_texts(frame), "Verify deploy checklist"), "deploy-verify detail rendered")
		}
		testing.expectf(t, sp_md_showing_detail(), "%v: narrow, the detail", jump.kind)
		_, back := sk_box_ia("sp_md_back")
		testing.expectf(t, back, "%v: ← Back shown", jump.kind)
	}
	testing.expect_value(t, sp_sub.sel_key, "sec-auditor")
	testing.expect_value(t, sp_skill.sel_key, "deploy-verify")
	testing.expect_value(t, sp_pol.selected_id, "rg-guard")
	testing.expect_value(t, sp_mods_find_selected(), 1)
}

@(private = "file")
sk_box_ia :: proc(name: string) -> (clay.BoundingBox, bool) {
	d := clay.GetElementData(clay.ID(name))
	return d.boundingBox, d.found && d.boundingBox.height > 0
}

// 3. Subagents: every key the old form edited (all 15 front-matter keys and the body) is edited
//    in the profile's file, saved from an editor tab, + live frontmatter lint + 5-harness export
//    preview (pi, claude, codex, agy, copilot).
@(test)
settings_ia_subagent_15_keys_lint_and_export_preview :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	_, _, proj := sp_ia_test_setup(t)

	// Create a custom subagent profile and load profiles into atlas_page
	rc := core.run_command(core.Subagent_Profile_Create{slug = "full-spec", template = "blank", scope = "global"}, {kind = .UI})
	testing.expectf(t, rc.ok, "create subagent: %s", rc.error)
	atlas_subprof_refresh(force = true)

	idx := -1
	for p, i in atlas_page.subagent_profiles.profiles do if p.slug == "full-spec" do idx = i
	if !testing.expect(t, idx >= 0, "full-spec profile loaded") do return

	// the whole file, as a hand edit in its editor tab
	text := fmt.tprintf(
		"---\nname: full-spec\ndescription: Audits every YAML field cleanly\nmode: read-only\nmodel: anthropic/claude-sonnet-4\n" +
		"thinking: high\nfallbackModels: [openai/gpt-5]\ncrossProvider: true\ntools: [read, search]\nexcludeTools: [bash, write]\n" +
		"skills: [deploy-check]\nmcpServers: [blender]\nharnesses: [pi, claude]\nprojects: [%s]\nasync: true\ntimeoutMs: 45000\n---\n" +
		"Audit the patch line by line.\n",
		core.scope_canonical_project(proj, context.temp_allocator))
	r := core.run_command(core.Open_File{path = atlas_page.subagent_profiles.profiles[idx].path}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	e := editor_of(r.created_id)
	if !testing.expect(t, e != nil, "editor tab") do return
	ed_select_all(e)
	ed_insert(e, text)
	r = core.run_command(core.Save_File{e.tab_id}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	atlas_subprof_refresh(force = true)

	saved_idx := -1
	for p, i in atlas_page.subagent_profiles.profiles do if p.slug == "full-spec" do saved_idx = i
	if !testing.expect(t, saved_idx >= 0, "full-spec reloaded") do return
	p := atlas_page.subagent_profiles.profiles[saved_idx]
	testing.expect_value(t, p.description, "Audits every YAML field cleanly")
	testing.expect_value(t, p.mode, "read-only")
	testing.expect_value(t, p.model, "anthropic/claude-sonnet-4")
	testing.expect_value(t, p.thinking, "high")
	testing.expect_value(t, p.cross_provider, true)
	testing.expect(t, len(p.fallback_models) == 1 && p.fallback_models[0] == "openai/gpt-5", "fallbackModels saved")
	testing.expect(t, len(p.tools) == 2 && p.tools[0] == "read", "tools saved")
	testing.expect(t, len(p.exclude_tools) == 2 && p.exclude_tools[0] == "bash", "excludeTools saved")
	testing.expect(t, len(p.skills) == 1 && p.skills[0] == "deploy-check", "skills saved")
	testing.expect(t, len(p.mcp_servers) == 1 && p.mcp_servers[0] == "blender", "mcpServers saved")
	testing.expect(t, len(p.harnesses) == 2, "harnesses saved")
	testing.expect(t, len(p.projects) == 1, "projects saved")
	testing.expect_value(t, p.async, true)
	testing.expect_value(t, p.timeout_ms, 45000)
	testing.expect(t, strings.contains(p.text, "Audit the patch line by line."), "the body saved")


	// Live frontmatter lint catches malformed YAML
	bad_issues := core.subagent_lint_raw_frontmatter("---\nname: bad\nmode: invalid_mode\n---\nbody\n", context.temp_allocator)
	testing.expect(t, len(bad_issues) >= 1, "subagent_lint_raw_frontmatter detects invalid mode")

	// 5-harness export preview respects fm.harnesses filter (harnesses=[pi, claude] excludes codex/agy/copilot)
	for hk in ATLAS_HARNESS_KEYS {
		out := core.subagent_preview_harness_export(hk, p.slug, p.text, false, "global", context.temp_allocator)
		testing.expectf(t, len(out) > 10, "export preview non-empty for %s", hk)
		if hk == "codex" || hk == "agy" || hk == "copilot" {
			testing.expectf(t, strings.contains(out, "Not exported for"), "harnesses filter excludes %s preview (got %q)", hk, out)
		}
	}
	// Without harnesses restriction, Codex emits TOML name and custom fallback desc uses "Custom subagent: <slug>"
	unrestricted_md := "---\nname: open-spec\n---\nReview the patch carefully.\n"
	codex_out := core.subagent_preview_harness_export("codex", "open-spec", unrestricted_md, false, "global", context.temp_allocator)
	testing.expect(t, strings.contains(codex_out, "deckhand_open-spec"), "codex preview emits TOML name when allowed")
	testing.expect(t, strings.contains(codex_out, "Custom subagent: open-spec"), "custom fallback desc matches real export")
	empty_custom := core.subagent_preview_harness_export("claude", "empty-spec", "---\nname: empty-spec\n---\n   \n", false, "global", context.temp_allocator)
	testing.expect(t, strings.contains(empty_custom, "empty prompt body"), "empty custom body preview reports skip")

	core.run_command(core.Close_Tab{tab_id = e.tab_id}, {kind = .UI})
}

// 4. Skills: + New Skill, Lock/Unlock, Pin, allow_atlas_patches, scope_models, Stale filter, Verify & Lint.
@(test)
settings_ia_skills_new_governance_scopes_and_verify :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sp_ia_test_setup(t)

	settings_page_open(.Skills)
	core.inbox_drain()

	// + New Skill via sp_skill_new_submit
	sp_skill_new_open()
	tf_set(&sp_skill.new_name_field, "ci-smoke")
	tf_set(&sp_skill.new_desc_field, "Run fast CI smoke checks before push")
	sp_skill_new_submit()

	testing.expect(t, !sp_skill.new_open, "new skill drawer closed on success")
	testing.expect_value(t, sp_skill.new_err, "")
	testing.expect(t, len(atlas_page.skills) >= 1, "skills inventory refreshed")

	idx := -1
	for sk, i in atlas_page.skills do if sk.name == "ci-smoke" do idx = i
	if !testing.expect(t, idx >= 0, "ci-smoke present in skills inventory") do return

	// Lock -> Unlock
	settings_ex_click({kind = .Skill_Lock_Toggle, idx = idx})
	testing.expect(t, atlas_page.skills[idx].locked, "skill locked")
	settings_ex_click({kind = .Skill_Lock_Toggle, idx = idx})
	testing.expect(t, !atlas_page.skills[idx].locked, "skill unlocked")

	// Pin via Skill_Graduate{pinned = true}
	settings_ex_click({kind = .Skill_Pin_Click, idx = idx})
	testing.expect(t, atlas_page.skills[idx].pinned, "skill pinned")

	// allow_atlas_patches toggle via Skill_Set_Scope
	before_ap := atlas_page.skills[idx].allow_atlas_patches
	settings_ex_click({kind = .Skill_Allow_Patches_Toggle, idx = idx})
	testing.expect_value(t, atlas_page.skills[idx].allow_atlas_patches, !before_ap)

	// Lint SKILL.md, Static Verify, Execute Verify (confirm-gated), and parse error feedback
	settings_ex_click({kind = .Skill_Lint_Run, idx = idx})
	testing.expect(t, sp_skill.verify_has_result && sp_skill.verify_ok, "Skill_Lint passed")
	settings_ex_click({kind = .Skill_Verify_Run, idx = idx})
	testing.expect(t, sp_skill.verify_has_result && sp_skill.verify_digest != "", "Skill_Verify static returned digest")
	settings_ex_click({kind = .Skill_Verify_Exec, idx = idx})
	testing.expect(t, sp_skill.verify_has_result, "Skill_Verify_Exec ran cleanly")

	fc: Tk_Fake_Client
	tk_fake_client(t, &fc)
	defer tk_fake_client_done(&fc)
	settings_ex_click({kind = .Skill_Lint_Run, idx = idx})
	settings_ex_click({kind = .Skill_Verify_Run, idx = idx}) // shares Lint's guard
	if !testing.expect_value(t, len(atlas_page.ops), 1) do return
	client.results[strings.clone(atlas_page.ops[0].async.req_id)] = {ok = true, data = strings.clone("not-json")}
	settings_page_tick()
	testing.expect(t, sp_skill.verify_has_result && !sp_skill.verify_ok && strings.contains(sp_skill.verify_summary, "parse"), "Skill_Lint parse failure sets inline error")
	settings_ex_click({kind = .Skill_Lock_Toggle, idx = idx})
	settings_ex_click({kind = .Skill_Lock_Toggle, idx = idx})
	if !testing.expect_value(t, len(atlas_page.ops), 1) do return
	client.lost = true
	settings_page_tick()
	testing.expect(t, toast.err && toast.text == LOST_NOTE && !sp_skill_busy("ci-smoke"), "link loss releases the write guard")
}

// 5. Policies CRUD, Safety Prompts, Automation custom Job Limits & pi_path, Antigravity extended add,
//    agy_default_flags, Harness Overlays, Machine_Add name+via, Agents_Md_Propose, and Mod_Check.
@(test)
settings_ia_policies_safety_jobs_agy_overlays_machines_propose_mods :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	base, notes, _ := sp_ia_test_setup(t)

	settings_page_open(.Sessions)
	core.inbox_drain()

	// Safety Prompts: Set_Confirm_Policy direct 3-way choice + Auto confirmation gate & Set_Close_Confirm
	settings_ex_click({kind = .Confirm_Policy_Caller, idx = 0}) // Script
	settings_ex_click({kind = .Confirm_Policy_Set, idx = 0, idx2 = int(core.Confirm_Mode.Trusted)})
	core.inbox_drain()
	testing.expect_value(t, state.settings.confirm[.Script][.Tab_Close], core.Confirm_Mode.Trusted)
	// Clicking Auto must NOT apply immediately; opens confirmation prompt first
	settings_ex_click({kind = .Confirm_Policy_Set, idx = 0, idx2 = int(core.Confirm_Mode.Auto)})
	core.inbox_drain()
	testing.expect(t, sp_confirm_ui.auto_confirm_open, "Auto confirmation prompt opened")
	testing.expect_value(t, state.settings.confirm[.Script][.Tab_Close], core.Confirm_Mode.Trusted)
	settings_ex_click({kind = .Confirm_Policy_Auto_Cancel})
	testing.expect(t, !sp_confirm_ui.auto_confirm_open, "Auto confirmation cancelled")
	testing.expect_value(t, state.settings.confirm[.Script][.Tab_Close], core.Confirm_Mode.Trusted)
	// Confirming Auto applies .Auto
	settings_ex_click({kind = .Confirm_Policy_Set, idx = 0, idx2 = int(core.Confirm_Mode.Auto)})
	settings_ex_click({kind = .Confirm_Policy_Auto_Confirm})
	core.inbox_drain()
	testing.expect_value(t, state.settings.confirm[.Script][.Tab_Close], core.Confirm_Mode.Auto)

	settings_ex_click({kind = .Close_Confirm_Cycle, idx = 0, idx2 = int(core.Close_Confirm.Always)})
	core.inbox_drain()
	testing.expect_value(t, state.settings.confirm_close[.Pi], core.Close_Confirm.Always)

	// Automation & Jobs: custom Job Limits + pi_path + Pause all
	settings_ex_click({kind = .Job_Limit_Edit_Toggle, idx = int(Job_Limit_Row.Max_Turns)})
	tf_set(&sp_job_limit_edit.field, "77")
	settings_ex_click({kind = .Job_Limit_Save})
	core.inbox_drain()
	testing.expect_value(t, state.settings.job_limits.max_turns, 77)

	sp_edit_begin(.Pi_Path, "", "/opt/homebrew/bin/pi")
	sp_edit_commit()
	core.inbox_drain()
	testing.expect_value(t, state.settings.pi_path, "/opt/homebrew/bin/pi")

	// Atlas & Learning: agent_name, review budget custom, FTS retention, safety dial
	sp_edit_begin(.Agent_Name, "", "Nova")
	sp_edit_commit()
	core.inbox_drain()
	testing.expect_value(t, state.settings.agent_name, "Nova")

	settings_ex_click({kind = .Atlas_Dial_Set, idx = int(core.Safety_Area.Mods), idx2 = int(core.Safety_Dial.Strict)})
	settings_ex_click({kind = .Atlas_Budget_Preset, idx = 100_000})
	settings_ex_click({kind = .Atlas_Retention_Set, idx = 90})
	core.inbox_drain()
	testing.expect_value(t, state.settings.dial_mods, core.Safety_Dial.Strict)
	testing.expect_value(t, state.settings.review_daily_token_budget, 100_000)
	testing.expect_value(t, state.settings.memory_fts_retention_days, 90)

	// Harnesses: agy_default_flags + upgraded Add Antigravity Account (name + method + gcp_project + gcp_location)
	sp_edit_begin(.Harness_Flags, "agy", "--model gemini-2.5-pro")
	sp_edit_commit()
	core.inbox_drain()
	testing.expect_value(t, state.settings.harness_flags[.Agy], "--model gemini-2.5-pro")

	sp_agy_add_open()
	sp_agy_add.method_idx = 1 // oauth-business (Gemini Enterprise)
	tf_set(&sp_agy_add.name_field, "corp-agy")
	tf_set(&sp_agy_add.project_field, "my-gcp-proj")
	tf_set(&sp_agy_add.location_field, "us-central1")
	sp_agy_add_submit()
	testing.expectf(t, !sp_agy_add.open && sp_agy_add.err == "", "Add_Antigravity_Account succeeded: %s", sp_agy_add.err)

	// Harness Overlays: list + approve + remove
	r_ov := core.run_command(core.Harness_Overlay_Set{harness = .Claude, row_id = "claude", min_version = "9.9.9", why = "test overlay"}, {kind = .UI})
	testing.expectf(t, r_ov.ok, "Harness_Overlay_Set: %s", r_ov.error)
	sp_overlays_refresh()
	testing.expect(t, sp_overlays.loaded && len(sp_overlays.list.overlays) >= 1, "overlays loaded")
	if len(sp_overlays.list.overlays) > 0 {
		settings_ex_click({kind = .Overlay_Remove, idx = 0}) // asks first (inline under its row)
		settings_ex_click({kind = .Overlay_Confirm, idx = 0, idx2 = 1})
		testing.expect_value(t, len(sp_overlays.list.overlays), 0)
	}

	// Policies CRUD via Policy_Set
	sp_pol_start_new()
	tf_set(&sp_pol.id_field, "prefer-rg-ui")
	sp_pol.kind_idx = 2 // command_guard
	sp_pol.rule_idx = 0 // prefer_rg_over_grep
	tf_set(&sp_pol.threshold_field, "1")
	tf_set(&sp_pol.max_trig_field, "3")
	sp_pol.shadow_mode = true
	tf_set(&sp_pol.shadow_days_field, "7")
	sp_pol.harnesses[0] = true // pi
	tf_set(&sp_pol.why_field, "Always prefer ripgrep")
	sp_pol_submit()
	testing.expectf(t, !sp_pol.editing && sp_pol.err == "", "Policy_Set succeeded: %s", sp_pol.err)
	found_pol := false
	for pol in atlas_page.policies do if pol.id == "prefer-rg-ui" && pol.rule == core.POLICY_RULE_PREFER_RG && pol.shadow_mode do found_pol = true
	testing.expect(t, found_pol, "created policy appears in Policies list")

	// Machine_Add with target + display name (no via in user UI) reaches state.machines
	saved_sep := core.core_separate
	defer core.core_separate = saved_sep
	core.core_separate = true
	state.settings.separate_core = true
	state.settings.remote_machines = true
	core.machines_load()
	sp_edit_begin(.Add_Machine, "", "dev@box.example.com")
	tf_set(&spage.edit.name_field, "devbox")
	sp_edit_commit()
	core.inbox_drain()
	testing.expectf(t, spage.edit.kind == .None && spage.edit.err == "", "Machine_Add with name: %s", spage.edit.err)
	found_mach := false
	for m in state.machines do if m.name == "devbox" && m.target == "dev@box.example.com" do found_mach = true
	testing.expect(t, found_mach, "Machine_Add display name reached state.machines")

	// Agents_Md_Propose 2-step preview + digest CAS apply
	git_repo := fmt.tprintf("%s/gitproj", base)
	os.make_directory_all(git_repo)
	_, _, _, _ = os.process_exec({working_dir = git_repo, command = {"git", "init", "-q"}}, context.temp_allocator)
	canon_proj := core.scope_canonical_project(git_repo, context.temp_allocator)
	if canon_proj == "" do canon_proj = git_repo
	mem_line := fmt.tprintf("- [kind:lesson v:1 src:user_approved] Run scripts/check-core-boundary.sh after editing core packages. [scope: projects=%s] <!-- ^mem_aaaa1111 -->\n", canon_proj)
	werr := os.write_entire_file(fmt.tprintf("%s/memory/MEMORY.md", notes), transmute([]u8)mem_line)
	testing.expectf(t, werr == nil, "write MEMORY.md: %v", werr)
	sp_sections_set_str(&sp_inst_propose.selected_project, git_repo)
	sp_inst_propose_start(apply = false)
	testing.expectf(t, sp_inst_propose.has_preview && sp_inst_propose.err == "", "Agents_Md_Propose preview: %s", sp_inst_propose.err)
	testing.expectf(t, sp_inst_propose.added_count == 1 && sp_inst_propose.preview_digest != "", "preview found 1 convention with digest (got added=%d covered=%d digest=%q proj=%q canon=%q)", sp_inst_propose.added_count, sp_inst_propose.already_covered, sp_inst_propose.preview_digest, sp_inst_propose.project_root, canon_proj)
	sp_inst_propose_start(apply = true)
	testing.expectf(t, !sp_inst_propose.has_preview && sp_inst_propose.err == "", "Agents_Md_Propose apply: %s", sp_inst_propose.err)
	testing.expect(t, os.exists(fmt.tprintf("%s/AGENTS.md", git_repo)), "repo AGENTS.md written")

	// Mod_Check
	sp_mod_check_run()
	testing.expect(t, sp_pol.mod_check_done, "Mod_Check completed")
}

// 6. Async polling while Settings is open on separate core: settings_page_tick polls atlas_page_tick
//    so Atlas resources loaded from Settings (.Policies / .Mods / .Subagents / .Skills) arrive!
@(test)
settings_ia_separate_core_async_polling_while_settings_open :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sp_ia_test_setup(t)
	heap := runtime.heap_allocator()

	saved_client := client
	defer {
		atlas_page_cleanup()
		settings_page_async_clear(abandon = false)
		client = saved_client
	}

	fc: Tk_Fake_Client
	tk_fake_client(t, &fc)
	defer tk_fake_client_done(&fc, restore = false)

	state.current_session = 0
	spage.on = true
	spage.section = .Policies

	// Register an in-flight Atlas_Resource.Policies load
	slot := &atlas_page.res[.Policies]
	slot.load.async = Client_Async{
		active  = true,
		req_id  = strings.clone("sp_pol_req_1", heap),
		sock    = rawptr(client.sock),
		sent_at = time.tick_now(),
	}
	client.results[strings.clone("sp_pol_req_1", heap)] = core.Result{
		ok   = true,
		data = strings.clone(`{"count":1,"policies":[{"id":"async-pol","kind":"error_streak_redirect","enabled":true,"threshold":3,"max_triggers_per_session":3,"scope_projects":"","scope_harnesses":"","scope_models":"","shadow_mode":false,"shadow_until_ts":0,"why":"async test","created_by":"user","created_ts":1,"updated_ts":1,"nudge_text":"","shadow_active":false,"shadow_hits_7d":0,"shadow_summary":""}]}`, heap),
	}

	ticked := settings_page_tick()
	testing.expect(t, ticked, "settings_page_tick polled atlas_page_tick while Settings is open")
	testing.expect(t, slot.loaded && len(atlas_page.policies) == 1 && atlas_page.policies[0].id == "async-pol", "Policies reply applied while Settings is open")
}

// Section requests finish even off-page. Their timeout and teardown must not touch Atlas mutations.
@(test)
settings_ia_section_async_lifecycle :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	_, _, proj := sp_ia_test_setup(t)
	fc: Tk_Fake_Client
	tk_fake_client(t, &fc)
	defer tk_fake_client_done(&fc)
	defer atlas_ops_clear()
	sp_inst_set_project(proj)
	sp_agy_add.open = true
	sp_skill_new_open()
	tf_set(&sp_skill.new_name_field, "smoke")
	tf_set(&sp_skill.new_desc_field, "Check changes")
	for _ in 0 ..< 2 {
		sp_agy_add_submit()
		sp_overlays_refresh()
		sp_inst_propose_start(apply = false)
		sp_skill_new_submit()
		sp_mod_check_run()
	}
	testing.expect(t, !settings_page_shown() && settings_page_tick(0), "off-page timeout")
	testing.expect_value(t, len(client.abandoned), 5)
	testing.expect(t, sp_agy_add.open && sp_agy_add.err == "Timed out waiting for background core", "add form stays open")
	testing.expect_value(t, sp_inst_propose.err, sp_agy_add.err)
	testing.expect_value(t, sp_overlays.err, "Timed out loading overlays")
	testing.expect(t, sp_skill.new_open && sp_skill.new_err == "Timed out creating skill", "skill form stays open")
	testing.expect(t, toast.err && toast.text == "Timed out checking mods", "check uses a toast")

	state.current_session = 0
	spage.on, spage.section = true, .Agents
	sp_overlays_refresh()
	if !testing.expect_value(t, len(atlas_page.ops), 1) do return
	client.results[strings.clone(atlas_page.ops[0].async.req_id)] = {ok = true, data = strings.clone(`{"overlays":[{"overlay_id":"row"}]}`)}
	settings_page_tick()
	for _ in 0 ..< 2 do sp_sections_click({kind = .Overlay_Approve, idx = 0})
	if !testing.expect_value(t, len(atlas_page.ops), 1) do return
	client.results[strings.clone(atlas_page.ops[0].async.req_id)] = {ok = true}
	settings_page_tick(0)
	testing.expect(t, toast.text == "Harness overlay updated" && atlas_op_in_flight(.Overlay_Load), "one fresh reload, not timed out in the same tick")
	_ = atlas_op_start(.Mod_Disable, core.Mod_Disable{id = "m"}, key = "m")
	settings_page_async_clear(abandon = true)
	testing.expect_value(t, len(client.abandoned), 6)
	testing.expect(t, atlas_mod_mutating("m") && !atlas_op_in_flight(.Overlay_Load), "only the reload was abandoned")
	sp_overlays_refresh()
	settings_page_async_clear(abandon = false)
	testing.expect_value(t, len(client.abandoned), 6)
	testing.expect(t, atlas_mod_mutating("m") && !atlas_op_in_flight(.Overlay_Load), "disconnected: free without abandoning")
}

// 7. The subagent detail header's quick controls (Model, Thinking) patch only that front-matter key
//    through Subagent_Profile_Set (untouched keys stay omitted), with the file's hash; built-in Reset
//    with expected_hash, and custom Delete.
@(test)
settings_ia_subagent_quick_controls_reset_and_delete :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sp_ia_test_setup(t)

	rc := core.run_command(core.Subagent_Profile_Create{slug = "diff-only", template = "blank", scope = "global"}, {kind = .UI})
	testing.expectf(t, rc.ok, "create diff-only: %s", rc.error)
	atlas_subprof_refresh(force = true)
	settings_page_open(.Subagents)
	core.inbox_drain()

	find :: proc(slug: string) -> int {
		for p, i in atlas_page.subagent_profiles.profiles do if p.slug == slug do return i
		return -1
	}
	idx := find("diff-only")
	if !testing.expect(t, idx >= 0, "diff-only loaded") do return
	sp_sub_select_profile_idx(idx)
	desc_before := strings.clone(atlas_page.subagent_profiles.profiles[idx].description, context.temp_allocator)

	// Model: the picker the old form had (pi's models, Inherit first), its pick written at once
	settings_ex_click({kind = .Sub_Model_Pick, idx = idx})
	testing.expect(t, picker_open() && picker.kind == .Subprof_Model, "the model picker opens")
	sp_ia_pick("anthropic/claude-sonnet-4")
	atlas_subprof_refresh(force = true)
	idx = find("diff-only")
	if !testing.expect(t, idx >= 0, "diff-only reloaded") do return
	p := atlas_page.subagent_profiles.profiles[idx]
	testing.expect_value(t, p.model, "anthropic/claude-sonnet-4")
	testing.expect_value(t, p.description, desc_before)
	testing.expect(t, strings.contains(p.text, "model: anthropic/claude-sonnet-4\n"), "model: in its file")
	for key in ([?]string{"thinking", "mcpServers", "skills", "crossProvider", "async"}) {
		testing.expectf(t, !strings.contains(p.text, key), "untouched %s stays omitted from frontmatter", key)
	}

	// Thinking: the level, the model kept
	settings_ex_click({kind = .Sub_Thinking_Pick, idx = idx})
	testing.expect(t, picker_open() && picker.kind == .Subprof_Thinking, "the thinking picker opens")
	sp_ia_pick("high")
	atlas_subprof_refresh(force = true)
	idx = find("diff-only")
	if !testing.expect(t, idx >= 0, "diff-only reloaded") do return
	p = atlas_page.subagent_profiles.profiles[idx]
	testing.expect_value(t, p.thinking, "high")
	testing.expect_value(t, p.model, "anthropic/claude-sonnet-4")
	// Inherit: the model key cleared
	settings_ex_click({kind = .Sub_Model_Pick, idx = idx})
	sp_ia_pick("")
	atlas_subprof_refresh(force = true)
	idx = find("diff-only")
	if idx >= 0 do testing.expect_value(t, atlas_page.subagent_profiles.profiles[idx].model, "")

	// Built-in Reset via .Sub_Reset_Confirm passes expected_hash = p.hash and restores built-in default
	bi_idx := -1
	for prof, i in atlas_page.subagent_profiles.profiles do if prof.is_builtin { bi_idx = i; break }
	if testing.expect(t, bi_idx >= 0, "built-in profile present") {
		bi_role := strings.clone(atlas_page.subagent_profiles.profiles[bi_idx].role, context.temp_allocator)
		sp_sub_select_profile_idx(bi_idx)
		settings_ex_click({kind = .Sub_Thinking_Pick, idx = bi_idx})
		sp_ia_pick("low")
		atlas_subprof_refresh(force = true)
		bi_idx = -1
		for prof, i in atlas_page.subagent_profiles.profiles do if prof.role == bi_role { bi_idx = i; break }
		if testing.expect(t, bi_idx >= 0, "customized built-in reloaded") {
			testing.expect(t, atlas_page.subagent_profiles.profiles[bi_idx].customized && atlas_page.subagent_profiles.profiles[bi_idx].hash != "", "built-in marked customized with hash")
			settings_ex_click({kind = .Sub_Reset_Confirm, idx = bi_idx})
			atlas_subprof_refresh(force = true)
			bi_idx = -1
			for prof, i in atlas_page.subagent_profiles.profiles do if prof.role == bi_role { bi_idx = i; break }
			testing.expect(t, bi_idx >= 0 && !atlas_page.subagent_profiles.profiles[bi_idx].customized, "built-in reset with expected_hash restored default")
		}
	}

	// Custom Delete via .Sub_Reset_Confirm sends Subagent_Profile_Archive with expected_hash: to Archived
	idx = -1
	for prof, i in atlas_page.subagent_profiles.profiles do if prof.slug == "diff-only" do idx = i
	if testing.expect(t, idx >= 0, "diff-only still present before delete") {
		sp_sub_select_profile_idx(idx)
		settings_ex_click({kind = .Sub_Reset_Confirm, idx = idx})
		atlas_subprof_refresh(force = true)
		still_there, archived := false, false
		for prof in atlas_page.subagent_profiles.profiles do if prof.slug == "diff-only" do still_there = true
		for prof in atlas_page.subagent_profiles.archived do if prof.slug == "diff-only" do archived = true
		testing.expect(t, !still_there && archived, "custom profile archived via Subagent_Profile_Archive")
	}

	// Separate core: a quick control's patch shows no optimistic toast; "Saved" only on the reply
	heap := runtime.heap_allocator()
	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	saved_client := client
	defer {
		atlas_page_cleanup()
		client = saved_client
	}
	client = {}
	client.attached = true
	client.main = sync.current_thread_id()
	client.results = make(map[string]core.Result, heap)
	client.abandoned = make(map[string]bool, heap)
	client.tab_facts_sent = make(map[u64]string, heap)
	defer {
		for k, r in client.results { core.result_free(r); delete(k, heap) }
		delete(client.results)
		for k in client.abandoned do delete(k, heap)
		delete(client.abandoned)
		for _, v in client.tab_facts_sent do delete(v, heap)
		delete(client.tab_facts_sent)
		delete(client.facts_sent, heap)
		delete(client.focus_wait, heap)
	}
	sock_win, sock_core: cw.Sock_Transport
	cw.sock_open(&sock_win, fds[0])
	cw.sock_open(&sock_core, fds[1])
	defer cw.sock_destroy(&sock_win)
	defer cw.sock_destroy(&sock_core)
	client.sock = &sock_win

	seed_async_profiles :: proc(desc, hash: string) {
		payload := fmt.tprintf(`{{"agents_dir":"/tmp","profiles":[{{"role":"async-agent","slug":"async-agent","is_builtin":false,"scope_kind":"global","project_path":"","title":"Async","description":%q,"read_only":false,"mode":"writer","model":"","thinking":"","fallback_models":[],"cross_provider":false,"tools":[],"exclude_tools":[],"skills":[],"mcp_servers":[],"harnesses":[],"projects":[],"async":false,"timeout_ms":0,"path":"/tmp/async-agent.md","exists":true,"customized":true,"text":"","default_text":"","hash":%q,"bytes":10,"lines":1,"estimated_tokens":2,"shadowed_by":[]}},{{"role":"peer-agent","slug":"peer-agent","is_builtin":false,"scope_kind":"global","project_path":"","title":"Peer","description":"Peer","read_only":false,"mode":"writer","model":"","thinking":"","fallback_models":[],"cross_provider":false,"tools":[],"exclude_tools":[],"skills":[],"mcp_servers":[],"harnesses":[],"projects":[],"async":false,"timeout_ms":0,"path":"/tmp/peer-agent.md","exists":true,"customized":true,"text":"","default_text":"","hash":"hp","bytes":10,"lines":1,"estimated_tokens":2,"shadowed_by":[]}}],"custom_files":[],"templates":[]}}`, desc, hash)
		atlas_subprof_apply(core.Result{ok = true, data = payload})
	}


	seed_async_profiles("Orig desc", "h0")
	sp_sub_select_profile_idx(0)
	toast.text = ""
	settings_ex_click({kind = .Sub_Model_Pick, idx = 0})
	sp_ia_pick("openai/gpt-5")
	if !testing.expect(t, len(atlas_page.ops) > 0, "async patch op queued") do return
	testing.expect(t, !strings.contains(toast.text, "Saved subagent"), "no optimistic Saved toast before core reply")
	req_id := strings.clone(atlas_page.ops[0].async.req_id, heap)
	client.results[req_id] = core.Result{ok = true, data = strings.clone(`{"hash":"h1"}`, heap)}
	_ = settings_page_tick()
	testing.expect(t, strings.contains(toast.text, "Saved subagent async-agent"), toast.text)
}

// 8. Regression: Policy edit preserves existing shadow deadline (shadow_days=0), duplicate ID on
//    + New Policy refused, and invalid numeric fields show inline error instead of defaulting.
@(test)
settings_ia_policy_shadow_preserve_dup_id_and_validation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sp_ia_test_setup(t)

	settings_page_open(.Policies)
	core.inbox_drain()

	// Create a shadow-mode policy with shadow_days = 14
	sp_pol_start_new()
	tf_set(&sp_pol.id_field, "shadow-keep")
	sp_pol.kind_idx = 2 // command_guard
	sp_pol.rule_idx = 0 // prefer_rg_over_grep
	tf_set(&sp_pol.threshold_field, "1")
	tf_set(&sp_pol.max_trig_field, "3")
	sp_pol.shadow_mode = true
	tf_set(&sp_pol.shadow_days_field, "14")
	tf_set(&sp_pol.why_field, "Initial shadow")
	sp_pol_submit()
	testing.expectf(t, !sp_pol.editing && sp_pol.err == "", "initial shadow policy created: %s", sp_pol.err)

	pol_idx := -1
	for pol, i in atlas_page.policies do if pol.id == "shadow-keep" do pol_idx = i
	if !testing.expect(t, pol_idx >= 0, "shadow-keep present") do return
	orig_until := atlas_page.policies[pol_idx].shadow_until_ts
	testing.expect(t, orig_until > 0, "14d shadow_until_ts set")

	// Duplicate ID on + New Policy MUST be refused with inline error
	sp_pol_start_new()
	tf_set(&sp_pol.id_field, "shadow-keep")
	sp_pol_submit()
	testing.expect(t, sp_pol.editing && strings.contains(sp_pol.err, "already exists"), "duplicate ID refused on + New Policy")
	sp_pol_cancel()

	// Invalid numeric fields MUST show inline error instead of silently defaulting
	sp_pol_start_new()
	tf_set(&sp_pol.id_field, "bad-nums")
	tf_set(&sp_pol.threshold_field, "abc")
	sp_pol_submit()
	testing.expect(t, sp_pol.editing && sp_pol.err != "", "non-numeric threshold rejected with inline error")
	tf_set(&sp_pol.threshold_field, "3")
	tf_set(&sp_pol.max_trig_field, "99")
	sp_pol_submit()
	testing.expect(t, sp_pol.editing && sp_pol.err != "", "out-of-range max_triggers rejected with inline error")
	tf_set(&sp_pol.max_trig_field, "3")
	sp_pol.shadow_mode = true
	tf_set(&sp_pol.shadow_days_field, "99")
	sp_pol_submit()
	testing.expect(t, sp_pol.editing && sp_pol.err != "", "out-of-range shadow_days rejected with inline error")
	sp_pol_cancel()

	// Editing the existing shadow-mode policy leaves shadow_days_field == "" and preserves shadow_until_ts (does NOT reset to 7d!)
	sp_pol_start_edit(atlas_page.policies[pol_idx])
	testing.expect_value(t, tf_text(&sp_pol.shadow_days_field), "")
	tf_set(&sp_pol.why_field, "Updated why only")
	sp_pol_submit()
	testing.expectf(t, !sp_pol.editing && sp_pol.err == "", "edit shadow policy succeeded: %s", sp_pol.err)
	pol_idx = -1
	for pol, i in atlas_page.policies do if pol.id == "shadow-keep" do pol_idx = i
	if !testing.expect(t, pol_idx >= 0, "shadow-keep reloaded") do return
	testing.expect_value(t, atlas_page.policies[pol_idx].why, "Updated why only")
	testing.expect_value(t, atlas_page.policies[pol_idx].shadow_until_ts, orig_until)
}

// 9. Regression: active_field cleanup on view switch/close,
//    Job Limits nan/inf rejection (UI & core), Mod_Check drift detection, Propose project switch,
//    and Web Settings empty notes for Mac-only authoring sections.
@(test)
settings_ia_active_field_cleanup_limits_drift_and_web_empty :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sp_ia_test_setup(t)

	// 1. View-mode switch clears active_field so Enter does NOT commit hidden form field
	settings_page_open(.Subagents)
	core.inbox_drain()
	state.focus_widget = "settings_page"
	sp_sub.clone_open = true
	sp_focus_field(&sp_sub.clone_field, clay.ID("sp_sub_clone_text"), clay.ID("sp_sub_clone_box"))
	testing.expect(t, spage.active_field == &sp_sub.clone_field, "clone_field focused")
	settings_ex_click({kind = .Sub_View_Mode, idx = int(Sp_Sub_View_Mode.Raw)})
	testing.expect(t, spage.active_field == nil, "switching Subagents to Raw .md cleared active_field")

	settings_page_open(.Skills)
	core.inbox_drain()
	state.focus_widget = "settings_page"
	sp_focus_field(&sp_skill.search_field, clay.ID("sp_sk_search_text"), clay.ID("sp_sk_search_box"))
	settings_ex_click({kind = .Skill_View_Mode, idx = int(Sp_Skill_View_Mode.Raw)})
	testing.expect(t, spage.active_field == nil, "switching Skills to Raw SKILL.md cleared active_field")

	// Stale active_field guard: if active_field belongs to closed drawer, settings_page_field clears it
	sp_skill.new_open = false
	spage.active_field = &sp_skill.new_name_field
	f, _, _ := settings_page_field()
	testing.expect(t, f == &spage.search && spage.active_field == nil, "stale active_field auto-cleared by settings_page_field")

	// sp_active_field_stale() preserves spage.edit.name_field when Add Machine renders inside search results
	if testing.expect(t, audit_ui(), "fonts for search Add Machine layout") {
		state.settings.remote_machines = true
		settings_page_open(.Machines)
		core.inbox_drain()
		tf_set(&spage.search, "machine")
		sp_edit_begin(.Add_Machine, "", "dev@box")
		sp_focus_field(&spage.edit.name_field, clay.ID("sp_mach_name_text"), clay.ID("sp_mach_name_box"))
		_ = ui_layout(1280, AUDIT_H)
		_ = ui_layout(1280, AUDIT_H)
		testing.expect(t, !sp_active_field_stale(), "Add Machine name_field stays active inside search results")
		af, _, _ := settings_page_field()
		testing.expect(t, af == &spage.edit.name_field, "settings_page_field keeps Add Machine name_field while search is non-empty")
		sp_edit_end()
		tf_set(&spage.search, "")
	}

	// sp_inst_* Propose project switch guard: switching project drops in-flight op & clears stale preview
	{
		sp_inst_propose_clear()
		sp_inst_propose.has_preview = true
		sp_sections_set_str(&sp_inst_propose.project_root, "/tmp/proj-a")
		sp_sections_set_str(&sp_inst_propose.preview_digest, "digest-a")
		settings_page_open(.Instructions)
		core.inbox_drain()
		fc: Tk_Fake_Client
		tk_fake_client(t, &fc)
		defer tk_fake_client_done(&fc)
		sp_inst_propose_start(apply = true)
		if !testing.expect_value(t, len(atlas_page.ops), 1) do return
		req := strings.clone(atlas_page.ops[0].async.req_id, context.temp_allocator)
		// Cancel button is ignored while op is in flight
		_ = sp_inst_click({kind = .Inst_Propose_Cancel})
		testing.expect(t, sp_inst_propose.has_preview, "Dismiss ignored while Propose op is in flight")
		// Picking a project via the picker invokes on_pick: abandons op, clears preview, updates selected_project
		p2 := core.Project{id = 2, group = .Projects, cwd = strings.clone("/tmp/proj-b"), label = strings.clone("proj-b")}
		append(&state.projects, p2)
		settings_ex_click({kind = .Inst_Propose_Project_Pick})
		testing.expect(t, picker_open(), "Propose project picker opened")
		ent := sapp.Event{type = .KEY_DOWN, key_code = .ENTER}
		_ = picker_event(&ent)
		testing.expect(t, req in client.abandoned && !atlas_op_in_flight(.Inst_Propose) && !sp_inst_propose.has_preview && sp_inst_propose.preview_digest == "", "switching project abandoned in-flight Propose op and cleared preview")
		testing.expect(t, sp_inst_propose.selected_project != "", "selected_project updated by picker")
	}

	// 3. Job Limits rejects nan/inf in both UI and core money()
	settings_page_open(.Jobs)
	core.inbox_drain()
	settings_ex_click({kind = .Job_Limit_Edit_Toggle, idx = int(Job_Limit_Row.Max_Cost)})
	tf_set(&sp_job_limit_edit.field, "nan")
	settings_ex_click({kind = .Job_Limit_Save})
	testing.expect(t, sp_job_limit_edit.open && sp_job_limit_edit.err != "", "UI rejected nan cost")
	tf_set(&sp_job_limit_edit.field, "inf")
	settings_ex_click({kind = .Job_Limit_Save})
	testing.expect(t, sp_job_limit_edit.open && sp_job_limit_edit.err != "", "UI rejected inf cost")
	tf_set(&sp_job_limit_edit.field, "999999")
	settings_ex_click({kind = .Job_Limit_Save})
	testing.expect(t, sp_job_limit_edit.open && sp_job_limit_edit.err != "", "UI rejected oversized cost")
	r_nan := core.run_command(core.Set_Job_Limits{max_cost = math.nan_f64()}, {kind = .UI})
	r_inf := core.run_command(core.Set_Job_Limits{max_cost = math.inf_f64(1)}, {kind = .UI})
	testing.expect(t, !r_nan.ok && !r_inf.ok, "core Set_Job_Limits money() rejects NaN and Inf")

	// 4. Mod_Check drift reporting & deduplication:
	//    - an out_of_band mod prevents reporting "Mods clean"
	//    - a mod reported in BOTH ledger wire.out_of_band (kind="mod", id="mod:<id>") AND atlas_page.mods
	//      is counted once (not double-counted), and checked != clean with empty out_of_band stays 0.
	settings_page_async_clear(abandon = false)
	atlas_mods_apply(core.Result{ok = true, data = `{"enabled":true,"paused":false,"dial":"balanced","mods":[{"id":"drifted-mod","name":"Drifted","version":"1.0.0","description":"","created_by":"user","claim":"","metric":"","status":"out_of_band","hold":"","hash":"abc","caps":[],"pending_caps":[],"errors":0,"use_count":0,"error_count_total":0,"total_ms":0,"last_used_ts":0,"first_seen_ts":0,"baseline_metric":0,"current_metric":0,"archived":false,"last_error":"","host_mode":"","actions":[]}]}`})
	sp_pol.mod_check_ledger_oob = 0
	sp_pol.mod_check_checked = 1
	sp_mod_check_finalize()
	testing.expect(t, sp_pol.mod_check_oob == 1 && !strings.contains(sp_pol.mod_check_summary, "clean"), "drifted mod reported as issue, never clean")

	// Deduplication when ledger out_of_band already lists mod:drifted-mod
	atlas_op_apply(.Mod_Check, {ok = true, data = `{"ok":false,"checked":2,"clean":1,"out_of_band":[{"id":"mod:drifted-mod","kind":"mod","expected_hash":"a","actual_hash":"b","missing":false}]}`}, "", "", "", 0, false)
	atlas_mods_apply(core.Result{ok = true, data = `{"enabled":true,"paused":false,"dial":"balanced","mods":[{"id":"drifted-mod","name":"Drifted","version":"1.0.0","description":"","created_by":"user","claim":"","metric":"","status":"out_of_band","hold":"","hash":"abc","caps":[],"pending_caps":[],"errors":0,"use_count":0,"error_count_total":0,"total_ms":0,"last_used_ts":0,"first_seen_ts":0,"baseline_metric":0,"current_metric":0,"archived":false,"last_error":"","host_mode":"","actions":[]}]}`})
	sp_mod_check_finalize()
	testing.expect_value(t, sp_pol.mod_check_oob, 1)
	testing.expect(t, strings.contains(sp_pol.mod_check_summary, "1 approved mod(s) drifted"), "deduped mod drift summary")

	// Empty out_of_band with checked > clean reports 0 issues (uses len(out_of_band), not checked - clean)
	atlas_op_apply(.Mod_Check, {ok = true, data = `{"ok":true,"checked":3,"clean":2,"out_of_band":[]}`}, "", "", "", 0, false)
	atlas_mods_apply(core.Result{ok = true, data = `{"enabled":true,"paused":false,"dial":"balanced","mods":[]}`})
	sp_mod_check_finalize()
	testing.expect_value(t, sp_pol.mod_check_oob, 0)
	testing.expect(t, strings.contains(sp_pol.mod_check_summary, "Mods clean"), "empty out_of_band reports clean")
}

// Policies: a row clicked while the editor holds changes asks "Discard your changes?" in the
// editor's header (Discard picks the row); an unchanged editor just gives way. Esc while a save is
// in flight is taken (Settings stays, the editor too). A save that fails once the editor has closed
// says so in a toast.
@(test)
settings_ia_policies_unsaved_and_saving :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	sp_ia_test_setup(t)
	settings_page_open(.Policies)
	core.inbox_drain()
	for id in ([]string{"pa", "pb"}) {
		sp_pol_start_new()
		tf_set(&sp_pol.id_field, id)
		tf_set(&sp_pol.why_field, "Use rg")
		sp_pol_submit()
		testing.expectf(t, !sp_pol.editing && sp_pol.err == "", "%s saved: %s", id, sp_pol.err)
	}
	find :: proc(id: string) -> int {
		for p, i in atlas_page.policies do if p.id == id do return i
		return -1
	}
	a, b := find("pa"), find("pb")
	if !testing.expect(t, a >= 0 && b >= 0, "both listed") do return
	W, H :: 1280, 800
	settings_ex_click({kind = .Pol_Select, idx = a})
	settings_ex_click({kind = .Pol_Edit_Start, idx = a})
	_ = ui_layout(W, H)
	settings_ex_click({kind = .Pol_Select, idx = b})
	testing.expect(t, !sp_md_confirm_any() && !sp_pol.editing && sp_pol.selected_id == "pb", "unchanged: the row, no question")

	settings_ex_click({kind = .Pol_Edit_Start, idx = a})
	tf_set(&sp_pol.why_field, "Use rg, always")
	sp_clear_active_field()
	_ = ui_layout(W, H)
	settings_ex_click({kind = .Pol_Select, idx = b})
	testing.expect(t, sp_md_confirm_shown("discard"), "changes: asked")
	testing.expect(t, sp_pol.editing && sp_pol.selected_id == "pa", "the editor stays")
	cmds := ui_layout(W, H)
	texts := strings.builder_make(context.temp_allocator)
	for i in 0 ..< cmds.length {
		rc := clay.RenderCommandArray_Get(&cmds, i)
		if rc.commandType == .Text do fmt.sbprintf(&texts, "%s\n", string(rc.renderData.text.stringContents.chars[:rc.renderData.text.stringContents.length]))
	}
	testing.expect(t, strings.contains(strings.to_string(texts), "Discard your changes to pa?"), "the question in the header")
	settings_ex_click({kind = .Pol_Discard})
	testing.expect(t, !sp_pol.editing && sp_pol.selected_id == "pb" && !sp_md_confirm_any(), "Discard: the row picked")

	// saving: Esc is taken and changes nothing
	settings_ex_click({kind = .Pol_Edit_Start, idx = a})
	sp_clear_active_field()
	_ = ui_layout(W, H)
	fc: Tk_Fake_Client
	tk_fake_client(t, &fc)
	defer tk_fake_client_done(&fc)
	sp_pol_submit()
	if !testing.expect_value(t, len(atlas_page.ops), 1) do return
	esc := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}
	testing.expect(t, settings_page_key(&esc), "Esc taken while saving")
	testing.expect(t, settings_page_shown() && sp_pol.editing, "Settings and the editor stay")

	// a failed save once the editor closed: a toast
	sp_pol_select_idx(b)
	toast_clear()
	client.results[strings.clone(atlas_page.ops[0].async.req_id)] = {error = strings.clone("Could not write policies.json")}
	settings_page_tick()
	testing.expect(t, toast.err && toast.text == "Could not write policies.json", "a toast")
	toast_clear()
}

// Policies' + New policy goes through the same question as a row: an editor with changes asks
// "Discard…?" first (Discard opens the new form; Cancel keeps the edits), an unchanged one gives
// way. While a save is in flight + New is off and a click on it changes nothing, so the reply
// can't close a new form typed in meanwhile.
@(test)
settings_ia_policies_new_asks_and_waits :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	sp_ia_test_setup(t)
	settings_page_open(.Policies)
	core.inbox_drain()
	sp_pol_start_new()
	tf_set(&sp_pol.id_field, "pa")
	tf_set(&sp_pol.why_field, "Use rg")
	sp_pol_submit()
	testing.expectf(t, !sp_pol.editing && sp_pol.err == "", "pa saved: %s", sp_pol.err)
	a := -1
	for p, i in atlas_page.policies do if p.id == "pa" do a = i
	if !testing.expect(t, a >= 0, "pa listed") do return
	W, H :: 1280, 800
	new_hit :: proc() -> bool {
		for e in ui_hits do if e.hit == Hit(Hit_Spage_Ex{kind = .Pol_New_Start}) do return true
		return false
	}

	// changes in pa's editor: + New asks; Discard opens the new form
	settings_ex_click({kind = .Pol_Select, idx = a})
	settings_ex_click({kind = .Pol_Edit_Start, idx = a})
	tf_set(&sp_pol.why_field, "Use rg, always")
	sp_clear_active_field()
	_ = ui_layout(W, H)
	settings_ex_click({kind = .Pol_New_Start})
	testing.expect(t, sp_md_confirm_shown("discard"), "changes: + New asks")
	testing.expect(t, sp_pol.editing && !sp_pol.is_new && tf_text(&sp_pol.why_field) == "Use rg, always", "the edits stay")
	_ = ui_layout(W, H)
	settings_ex_click({kind = .Pol_Discard})
	_ = ui_layout(W, H)
	testing.expect(t, sp_pol.editing && sp_pol.is_new && tf_text(&sp_pol.id_field) == "" && !sp_md_confirm_any(), "Discard: the new form")

	// changes in the new form: + New asks again; Cancel keeps them
	tf_set(&sp_pol.id_field, "pz")
	sp_clear_active_field()
	_ = ui_layout(W, H)
	settings_ex_click({kind = .Pol_New_Start})
	testing.expect(t, sp_md_confirm_shown("discard"), "a new form with changes: asked")
	settings_ex_click({kind = .Md_Confirm_Cancel})
	_ = ui_layout(W, H)
	testing.expect(t, sp_pol.editing && sp_pol.is_new && tf_text(&sp_pol.id_field) == "pz" && !sp_md_confirm_any(), "Cancel: the form as typed")

	// an unchanged editor gives way
	sp_pol_cancel()
	settings_ex_click({kind = .Pol_Edit_Start, idx = a})
	sp_clear_active_field()
	_ = ui_layout(W, H)
	settings_ex_click({kind = .Pol_New_Start})
	testing.expect(t, !sp_md_confirm_any() && sp_pol.editing && sp_pol.is_new, "unchanged: the new form, no question")

	// a save in flight: + New is off, and its click waits (the reply would close a new form)
	sp_pol_cancel()
	settings_ex_click({kind = .Pol_Edit_Start, idx = a})
	tf_set(&sp_pol.why_field, "Use rg, please")
	sp_clear_active_field()
	fc: Tk_Fake_Client
	tk_fake_client(t, &fc)
	defer tk_fake_client_done(&fc)
	sp_pol_submit()
	if !testing.expect_value(t, len(atlas_page.ops), 1) do return
	_ = ui_layout(W, H)
	testing.expect(t, !new_hit(), "saving: + New is off")
	settings_ex_click({kind = .Pol_New_Start})
	testing.expect(t, sp_pol.editing && !sp_pol.is_new && !sp_md_confirm_any() && tf_text(&sp_pol.why_field) == "Use rg, please", "saving: + New waits")
	settings_page_tick(0)
	testing.expect(t, sp_pol.editing && sp_pol.err == "Timed out saving policy", "timeout stays in the editor")
	_ = ui_layout(W, H)
	testing.expect(t, new_hit(), "no longer saving: + New is on again")
	sp_pol_cancel()
}

// Every text the last layout drew, one per line.
@(private = "file")
ia_texts :: proc(frame: clay.ClayArray(clay.RenderCommand)) -> string {
	cmds := frame
	b := strings.builder_make(context.temp_allocator)
	for i in 0 ..< int(cmds.length) {
		c := clay.RenderCommandArray_Get(&cmds, i32(i))
		if c.commandType != .Text do continue
		strings.write_string(&b, string(c.renderData.text.stringContents.chars[:c.renderData.text.stringContents.length]))
		strings.write_byte(&b, '\n')
	}
	return strings.to_string(b)
}

@(private = "file")
ia_find_sub :: proc(slug: string) -> int {
	for p, i in atlas_page.subagent_profiles.profiles do if p.slug == slug do return i
	return -1
}

// A subagent profile saved by hand from an editor tab (subagents_after_editor_save): each error
// the lint gates on (bad YAML, mode, thinking, harness) toasts what is wrong and where it isn't
// exported (pi reads the file itself); the row says Error and the detail why; it is not exported.
// The header's Model and Thinking on such a file: the core refuses ("Fix … first", with Open in
// editor), so a rewrite never drops the bad key (a read-only reviewer turned writer). Fixed: the
// quick controls write again, and it is exported.
@(test)
settings_ia_subagent_hand_edit_errors_and_quick_controls :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	sp_ia_test_setup(t)
	rc := core.run_command(core.Subagent_Profile_Create{slug = "hand", template = "blank", scope = "global"}, {kind = .UI})
	testing.expectf(t, rc.ok, "create: %s", rc.error)
	settings_page_open(.Subagents)
	core.inbox_drain()
	atlas_subprof_refresh(force = true)
	idx := ia_find_sub("hand")
	if !testing.expect(t, idx >= 0, "hand listed") do return
	path := strings.clone(atlas_page.subagent_profiles.profiles[idx].path, context.temp_allocator)
	save :: proc(path, text: string) {
		_ = os.write_entire_file(path, transmute([]u8)text)
		toast_clear()
		core.settings_after_save(0, path)
		core.inbox_drain()
		atlas_subprof_refresh(force = true)
	}
	exported :: proc() -> bool {
		for x in core.subagent_collect_for_harness("claude", "", context.temp_allocator) do if x.slug == "hand" do return true
		return false
	}
	head := "---\ndescription: Hand-edited\n"

	cases := []struct {
		line, msg: string,
	}{
		{"this is not yaml", `malformed YAML frontmatter line: "this is not yaml"`},
		{"mode: read_only", `invalid mode "read_only" (expected writer or read-only)`},
		{"thinking: hot", `invalid thinking "hot" (expected off, minimal, low, medium, high, xhigh, or max)`},
		{"harnesses: [claude, emacs]", `invalid harness "emacs" (expected pi, claude, agy, copilot, or codex)`},
	}
	for c in cases {
		save(path, fmt.tprintf("%s%s\n---\nBody.\n", head, c.line))
		want := fmt.tprintf("hand.md: %s. Not exported to Claude, Codex, Copilot or agy until it's fixed (a built-in role uses its default there); pi reads the file itself and ignores what it can't read", c.msg)
		testing.expectf(t, toast.err && toast.text == want, "%s: %q", c.line, toast.text)
		testing.expectf(t, !exported(), "%s: not exported", c.line)
		idx = ia_find_sub("hand")
		settings_ex_click({kind = .Sub_Select_Profile, idx = idx}) // its detail, as a click shows it
		texts := ia_texts(ui_settle(2560, 1410, 4))
		testing.expectf(t, strings.contains(texts, "\nError\n"), "%s: the row's Error badge", c.line)
		testing.expectf(t, strings.contains(texts, "problem in the frontmatter") && strings.contains(texts, "\nNot exported to Claude"), "%s: the detail says so", c.line)
	}

	// the quick controls on a file with an error: refused, the file a click away; the core too
	save(path, fmt.tprintf("%smode: read_only\n---\nBody.\n", head))
	idx = ia_find_sub("hand")
	sp_sub_select_profile_idx(idx)
	before, _ := os.read_entire_file(path, context.temp_allocator)
	settings_ex_click({kind = .Sub_Thinking_Pick, idx = idx})
	sp_ia_pick("high")
	testing.expect(t, toast.err && toast.text == `Fix hand.md first: invalid mode "read_only" (expected writer or read-only)`, toast.text)
	testing.expect_value(t, toast.action, "Open in editor")
	after, _ := os.read_entire_file(path, context.temp_allocator)
	testing.expect_value(t, string(after), string(before))
	run, arg := toast.on_action, toast.arg
	if testing.expect(t, run != nil, "Open in editor") {
		run(arg)
		core.inbox_drain()
		testing.expect(t, settings_page_shown(), "Settings stays")
		testing.expect(t, strings.has_prefix(toast.text, "Opened hand.md in "), toast.text)
		core.run_command(core.Close_Tab{tab_id = toast.arg}, {kind = .UI}) // its editor goes with it (the next test's tab ids)
	}
	p := atlas_page.subagent_profiles.profiles[idx]
	r := core.run_command(core.Subagent_Profile_Set{role = p.role, scope = p.scope_kind, expected_hash = p.hash, thinking = "high"}, {kind = .UI})
	testing.expect(t, !r.ok && strings.has_prefix(r.error, `Fix hand.md first: invalid mode "read_only"`), r.error)
	after, _ = os.read_entire_file(path, context.temp_allocator)
	testing.expect_value(t, string(after), string(before))

	// fixed: Thinking writes again, and the profile is exported
	save(path, fmt.tprintf("%smode: read-only\n---\nBody.\n", head))
	testing.expect_value(t, toast.text, "")
	testing.expect(t, exported(), "fixed: exported")
	idx = ia_find_sub("hand")
	sp_sub_select_profile_idx(idx)
	settings_ex_click({kind = .Sub_Thinking_Pick, idx = idx})
	sp_ia_pick("high")
	testing.expect_value(t, toast.text, "Saved subagent hand")
	after, _ = os.read_entire_file(path, context.temp_allocator)
	testing.expect(t, strings.contains(string(after), "mode: read-only") && strings.contains(string(after), "thinking: high"), string(after))
}

// + New subagent and Clone select the new row and open its file behind the page, as + New skill
// does (settings_open_file, from the reply's path: absolute for a profile). Open in editor keeps Settings: the tab opens
// behind the page, in front in its session, a toast with Show; the page keeps its section,
// selection and the detail's scroll, through Show and back with ⌘,.
@(test)
settings_ia_subagent_new_clone_and_open_in_editor_keep_settings :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	sp_ia_test_setup(t)
	settings_page_open(.Subagents)
	core.inbox_drain()
	atlas_subprof_refresh(force = true)
	W, H :: 1440, 900
	lay :: proc(loc := #caller_location) {_ = ui_settle(W, H, 4, loc)}
	lay()
	ses := core.find_session(10)
	ntabs := len(ses.tabs)
	title := strings.clone(core.open_session_title(ses), context.temp_allocator)
	newest_editor :: proc() -> ^Editor {
		s := core.find_session(10)
		return editor_of(s.tabs[len(s.tabs) - 1].id)
	}

	// + New subagent
	settings_ex_click({kind = .Sub_New_Toggle})
	tf_set(&sp_sub.new_slug_field, "sec-new")
	toast_clear()
	settings_ex_click({kind = .Sub_New_Confirm})
	core.inbox_drain()
	testing.expect(t, settings_page_shown() && state.current_session == 0, "Settings stays")
	testing.expect_value(t, len(core.find_session(10).tabs), ntabs + 1)
	e := newest_editor()
	testing.expectf(t, e != nil && strings.has_suffix(e.path, "/instructions/agents/sec-new.md"), "its file in an editor tab: %v", e != nil ? e.path : "")
	testing.expect_value(t, toast.text, fmt.tprintf("Opened sec-new.md in %s", title))
	testing.expect_value(t, toast.action, "Show")
	atlas_subprof_refresh(force = true)
	lay()
	testing.expect_value(t, sp_sub.sel_key, "sec-new")
	testing.expect_value(t, sp_sub.pending_key, "")

	// Clone (of the new one)
	idx := ia_find_sub("sec-new")
	if !testing.expect(t, idx >= 0, "sec-new listed") do return
	settings_ex_click({kind = .Sub_Clone_Toggle})
	tf_set(&sp_sub.clone_field, "sec-copy")
	toast_clear()
	settings_ex_click({kind = .Sub_Clone_Confirm, idx = idx})
	core.inbox_drain()
	testing.expect(t, settings_page_shown(), "Settings stays")
	e = newest_editor()
	testing.expect(t, e != nil && strings.has_suffix(e.path, "/instructions/agents/sec-copy.md"), "the copy's file in an editor tab")
	testing.expect_value(t, toast.text, fmt.tprintf("Opened sec-copy.md in %s", title))
	atlas_subprof_refresh(force = true)
	lay()
	testing.expect_value(t, sp_sub.sel_key, "sec-copy")
	copy_tab := e.tab_id
	core.run_command(core.Close_Tab{tab_id = copy_tab}, {kind = .UI})

	// a long profile, its detail scrolled; Open in editor: behind the page, the scroll kept
	long := strings.builder_make(context.temp_allocator)
	strings.write_string(&long, "---\ndescription: Long\n---\n")
	for i in 0 ..< 400 do fmt.sbprintf(&long, "%d. Run ./scripts/step-%d.sh --check and read what it says.\n\n", i + 1, i)
	idx = ia_find_sub("sec-copy")
	_ = os.write_entire_file(atlas_page.subagent_profiles.profiles[idx].path, transmute([]u8)strings.to_string(long))
	atlas_subprof_refresh(force = true)
	idx = ia_find_sub("sec-copy")
	settings_ex_click({kind = .Sub_Select_Profile, idx = idx}) // its detail, as a click shows it
	sp_sub.view_mode = .Raw
	lay()
	dsc := clay.GetScrollContainerData(sp_md_scroll_id(.Detail))
	if !testing.expect(t, dsc.found, "the detail scrolls") do return
	dsc.scrollPosition.y = -600
	lay()
	detail_y := clay.GetScrollContainerData(sp_md_scroll_id(.Detail)).scrollPosition.y
	testing.expect(t, detail_y < 0, "the detail scrolled")
	ntabs = len(core.find_session(10).tabs)
	toast_clear()
	settings_ex_click({kind = .Sub_Open_Editor, idx = idx})
	core.inbox_drain()
	testing.expect(t, settings_page_shown() && state.current_session == 0 && state.shown_before == 10, "Settings stays over the session")
	testing.expect_value(t, len(core.find_session(10).tabs), ntabs + 1)
	e = newest_editor()
	testing.expect(t, e != nil && strings.has_suffix(e.path, "/sec-copy.md"), "an editor tab on its file")
	if e != nil do testing.expect_value(t, core.find_session(10).active_tab, e.tab_id) // in front in its pane, behind the page
	testing.expect_value(t, toast.text, fmt.tprintf("Opened sec-copy.md in %s", title))
	testing.expect_value(t, toast.action, "Show")
	lay()
	testing.expect_value(t, spage.section, core.Setting_Section.Subagents)
	testing.expect_value(t, sp_sub.sel_key, "sec-copy")
	testing.expect_value(t, clay.GetScrollContainerData(sp_md_scroll_id(.Detail)).scrollPosition.y, detail_y)

	// Show: the tab, the page ends; ⌘,: the same section, selection and detail scroll
	run, arg := toast.on_action, toast.arg
	if !testing.expect(t, run != nil, "Show") do return
	run(arg)
	core.inbox_drain()
	testing.expect_value(t, state.current_session, 10)
	testing.expect(t, !settings_page_shown(), "Show left Settings")
	lay()
	settings_page_open()
	core.inbox_drain()
	lay()
	testing.expect(t, settings_page_shown(), "⌘,: Settings")
	testing.expect_value(t, spage.section, core.Setting_Section.Subagents)
	testing.expect_value(t, sp_sub.sel_key, "sec-copy")
	testing.expect_value(t, clay.GetScrollContainerData(sp_md_scroll_id(.Detail)).scrollPosition.y, detail_y)
	if e != nil do core.run_command(core.Close_Tab{tab_id = e.tab_id}, {kind = .UI})
}

// + New skill with Settings over a project session: its SKILL.md opens behind the page, in that
// session, by its absolute path (core.skill_file_path), never the reply's relative
// skills/<name>/SKILL.md read from the project's folder. settings_open_file refuses a relative
// path outright: a toast, nothing opened.
@(test)
settings_ia_new_skill_over_a_project_opens_the_absolute_skill_md :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	_, notes, proj := sp_ia_test_setup(t)
	// a decoy where the relative path would land (the project's folder)
	os.make_directory_all(fmt.tprintf("%s/skills/ci-smoke", proj))
	_ = os.write_entire_file(fmt.tprintf("%s/skills/ci-smoke/SKILL.md", proj), transmute([]u8)string("decoy\n"))
	settings_page_open(.Skills)
	core.inbox_drain()
	testing.expect(t, settings_page_shown() && state.shown_before == 10, "Settings over the project session")
	ntabs := len(core.find_session(10).tabs)

	sp_skill_new_open()
	tf_set(&sp_skill.new_name_field, "ci-smoke")
	tf_set(&sp_skill.new_desc_field, "Run fast CI smoke checks before push")
	toast_clear()
	sp_skill_new_submit()
	core.inbox_drain()
	want := fmt.tprintf("%s/skills/ci-smoke/SKILL.md", notes)
	testing.expect_value(t, core.skill_file_path("ci-smoke"), want)
	testing.expect(t, settings_page_shown() && state.current_session == 0, "Settings stays")
	s := core.find_session(10)
	testing.expect_value(t, len(s.tabs), ntabs + 1)
	e := editor_of(s.tabs[len(s.tabs) - 1].id)
	testing.expectf(t, e != nil && core.fs_real(e.path) == core.fs_real(want), "the notes' SKILL.md in an editor tab: %v", e != nil ? e.path : "")
	testing.expect_value(t, toast.text, fmt.tprintf("Opened SKILL.md in %s", core.open_session_title(s)))
	testing.expect_value(t, toast.action, "Show")
	if e != nil do core.run_command(core.Close_Tab{tab_id = e.tab_id}, {kind = .UI})

	// a relative path: refused, nothing opened
	n := len(core.find_session(10).tabs)
	toast_clear()
	settings_open_file("skills/ci-smoke/SKILL.md")
	core.inbox_drain()
	testing.expect(t, toast.err && toast.text == "Could not open skills/ci-smoke/SKILL.md: not a full path", toast.text)
	testing.expect_value(t, len(core.find_session(10).tabs), n)
}
