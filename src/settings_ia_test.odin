package main

// PR 5 unit tests: 4-Group / 12-Page Settings IA, Global Settings Search,
// Complete Authoring Pages (Instructions, Subagents 15 YAML keys + lint + 5-harness preview,
// Skills +New/Lock/Pin/allow_atlas_patches/scope_models/Stale/Verify/Lint, Policies CRUD,
// Safety Prompts, Automation custom Job Limits + pi_path, Antigravity extended Add + agy_default_flags,
// Harness Overlays, Machine_Add name+via, Agents_Md_Propose, Mod_Check, and separate-core async polling).

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"
import cw "corewire"
import clay "../build/clay-odin"

@(private = "file")
sp_ia_test_setup :: proc() -> (base, home, notes, proj: string) {
	context.allocator = runtime.heap_allocator()
	core.inbox_drain()
	atlas_page_cleanup()
	settings_page_async_clear(abandon = false)
	sp_edit_end()
	sp_clear_active_field()
	sp_agy_add.open = false
	sp_atlas_budget.editing = false
	sp_job_limit_edit.open = false
	sp_inst_propose_clear()
	sp_pol.editing = false
	sp_sub.new_open = false
	sp_sub.clone_open = false
	sp_sub.reset_confirm = false
	sp_skill.new_open = false
	sp_overlays.loaded = false
	sp_sections_set_str(&sp_overlays.err, "")

	state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true, right_open = true}}
	core.platform = {quit = proc() {}, notify = proc(title, body: string) {}}
	app.window_active = true
	ui_hover = nil
	deck = {cards = deck.cards}
	spage.on, spage.sel, spage.section = false, -1, .Appearance
	tf_set(&spage.search, "")
	state.settings.reduce_motion = true

	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	base = fmt.aprintf("%s/dh-sp-ia-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
	home = fmt.aprintf("%s/home", base)
	notes = fmt.aprintf("%s/notes", base)
	proj = fmt.aprintf("%s/proj", base)
	os.make_directory_all(fmt.tprintf("%s/.pi/agent", home))
	os.make_directory_all(fmt.tprintf("%s/skills", notes))
	os.make_directory_all(fmt.tprintf("%s/instructions/agents", notes))
	os.make_directory_all(fmt.tprintf("%s/memory", notes))
	os.make_directory_all(fmt.tprintf("%s/.git", proj))
	os.set_env("HOME", home)
	os.unset_env("PI_CODING_AGENT_DIR")
	os.unset_env("XDG_CONFIG_HOME")
	os.unset_env("PI_KIT_NOTES_DIR")
	os.unset_env("CLAUDE_CONFIG_DIR")
	core.home_root = fmt.aprintf("%s/data", base)
	os.make_directory_all(core.home_root)
	state.settings.home_dir = strings.clone(notes)
	core.harness_installed_probe[.Pi] = stand_in_installed
	core.harness_installed_probe[.Claude] = stand_in_installed
	core.harness_checklist_forget()
	p := core.Project{id = 1, group = .Projects, cwd = strings.clone(proj), label = strings.clone("proj")}
	append(&state.projects, p)
	state.selected_project = p.id
	s := core.Open_Session{id = 10, project_id = 1, pi_session_id = strings.clone("s10"), cwd = strings.clone(proj), title = strings.clone("Work")}
	append(&s.tabs, core.Tab{id = 11, kind = core.Shell_Tab{}, title = strings.clone("sh"), status = .Exited})
	s.active_tab = 11
	core.session_panes_init(&s)
	append(&state.open_sessions, s)
	state.current_session = 10
	sp_rows.built = false
	return
}

// 1. All 12 Settings sections + Project render cleanly with zero layout overflow (narrow & standard)
//    and legacy scene aliases Folders -> Sessions, Deckhand -> Appearance resolve cleanly.
@(test)
settings_ia_all_12_sections_layout_and_legacy_aliases :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	sp_ia_test_setup()
	defer sp_ia_test_setup()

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
	testing.expect_value(t, problems, 0)
}

// 2. Global Settings Search finds newly registered Atlas dials/budget/retention/flags AND live
//    Subagents, Skills, Policies, and Mods, jumping to the section & selecting the item on click.
@(test)
settings_ia_global_search_indexes_registry_and_live_entities :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	sp_ia_test_setup()
	defer sp_ia_test_setup()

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

	// Seed live Subagents, Skills, Policies, Mods into atlas_page cache
	atlas_subprof_apply(core.Result{ok = true, data = `{"agents_dir":"/tmp","profiles":[{"role":"sec-auditor","slug":"sec-auditor","is_builtin":false,"scope_kind":"global","project_path":"","title":"Security Auditor","description":"Checks auth invariants","read_only":true,"mode":"read-only","model":"anthropic/claude-sonnet-4","thinking":"high","fallback_models":[],"cross_provider":false,"tools":["read"],"exclude_tools":[],"skills":[],"mcp_servers":[],"harnesses":[],"projects":[],"async":false,"timeout_ms":0,"path":"/tmp/sec-auditor.md","exists":true,"customized":true,"text":"","default_text":"","hash":"h1","bytes":10,"lines":1,"estimated_tokens":2,"shadowed_by":[]}],"custom_files":[],"templates":[]}`})
	atlas_skills_apply(core.Result{ok = true, data = `{"deckhand_skills":[{"name":"deploy-verify","description":"Verify deploy checklist","status":"stale","created_by":"agent","version":2,"usage_count":4,"last_used_ts":1700000000,"locked":false,"pinned":false,"allow_atlas_patches":true,"evidence":"Failed twice in CI","scope_harnesses":[],"scope_projects":[],"scope_models":[],"scope_invalid":false,"path":"/tmp/SKILL.md","assets":{"file_count":0,"total_bytes":0,"has_assets":false,"trusted":true,"dirty":false},"shadowed_by":[]}],"native_skills":[]}`})
	atlas_policies_apply(core.Result{ok = true, data = `{"count":1,"policies":[{"id":"rg-guard","kind":"command_guard","rule":"prefer_rg_over_grep","enabled":true,"threshold":1,"max_triggers_per_session":3,"scope_projects":"","scope_harnesses":"pi","scope_models":"","shadow_mode":false,"shadow_until_ts":0,"why":"Faster search","created_by":"user","created_ts":1,"updated_ts":1,"nudge_text":"","shadow_active":false,"shadow_hits_7d":0,"shadow_summary":""}]}`})
	atlas_mods_apply(core.Result{ok = true, data = `{"enabled":true,"paused":false,"dial":"balanced","mods":[{"id":"focus-timer","name":"Focus Timer","version":"1.0.0","description":"Tracks focus intervals","created_by":"user","claim":"Reduces context switches","metric":"","status":"loaded","hold":"","hash":"abc","caps":[],"pending_caps":[],"errors":0,"use_count":0,"error_count_total":0,"total_ms":0,"last_used_ts":0,"first_seen_ts":0,"baseline_metric":0,"current_metric":0,"archived":false,"last_error":"","host_mode":"","actions":[]}]}`})

	sub_hits := sp_live_search_matches("sec-auditor")
	testing.expect(t, len(sub_hits) == 1 && sub_hits[0].kind == .Subagent, "live search finds subagent")
	sk_hits := sp_live_search_matches("deploy-verify")
	testing.expect(t, len(sk_hits) == 1 && sk_hits[0].kind == .Skill, "live search finds skill")
	pol_hits := sp_live_search_matches("rg-guard")
	testing.expect(t, len(pol_hits) == 1 && pol_hits[0].kind == .Policy, "live search finds policy")
	mod_hits := sp_live_search_matches("Focus Timer")
	testing.expect(t, len(mod_hits) == 1 && mod_hits[0].kind == .Mod, "live search finds mod")

	// Jumping from a search hit switches section and selects the item
	settings_page_open(.Appearance)
	core.inbox_drain()
	settings_ex_click({kind = .Search_Jump_Subagent, idx = 0})
	testing.expect_value(t, spage.section, core.Setting_Section.Subagents)
	testing.expect_value(t, sp_sub.sel_key, "sec-auditor")

	settings_ex_click({kind = .Search_Jump_Skill, idx = 0})
	testing.expect_value(t, spage.section, core.Setting_Section.Skills)
	testing.expect_value(t, sp_skill.sel_key, "deploy-verify")

	settings_ex_click({kind = .Search_Jump_Policy, idx = 0})
	testing.expect_value(t, spage.section, core.Setting_Section.Policies)
	testing.expect_value(t, sp_pol.selected_id, "rg-guard")

	settings_ex_click({kind = .Search_Jump_Mod, idx = 0})
	testing.expect_value(t, spage.section, core.Setting_Section.Mods)
}

// 3. Subagents Master-Detail form patches all 15 YAML frontmatter keys + live frontmatter lint
//    + 5-harness export preview (pi, claude, codex, agy, copilot).
@(test)
settings_ia_subagent_15_keys_lint_and_export_preview :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	_, _, _, proj := sp_ia_test_setup()
	defer sp_ia_test_setup()

	// Create a custom subagent profile and load profiles into atlas_page
	rc := core.run_command(core.Subagent_Profile_Create{slug = "full-spec", template = "blank", scope = "global"}, {kind = .UI})
	testing.expectf(t, rc.ok, "create subagent: %s", rc.error)
	atlas_subprof_refresh(force = true)

	idx := -1
	for p, i in atlas_page.subagent_profiles.profiles do if p.slug == "full-spec" do idx = i
	if !testing.expect(t, idx >= 0, "full-spec profile loaded") do return

	sp_sub_select_profile_idx(idx)
	tf_set(&sp_sub.draft.desc_field, "Audits every YAML field cleanly")
	sp_sections_set_str(&sp_sub.draft.mode, "read-only")
	sp_sections_set_str(&sp_sub.draft.model, "anthropic/claude-sonnet-4")
	sp_sections_set_str(&sp_sub.draft.thinking, "high")
	sp_sub.draft.cross_provider = true
	append(&sp_sub.draft.fallback_models, strings.clone("openai/gpt-5", runtime.heap_allocator()))
	append(&sp_sub.draft.tools, strings.clone("read", runtime.heap_allocator()))
	append(&sp_sub.draft.tools, strings.clone("search", runtime.heap_allocator()))
	tf_set(&sp_sub.draft.exclude_field, "bash, write")
	append(&sp_sub.draft.skills, strings.clone("deploy-check", runtime.heap_allocator()))
	append(&sp_sub.draft.mcp_servers, strings.clone("blender", runtime.heap_allocator()))
	append(&sp_sub.draft.harnesses, strings.clone("pi", runtime.heap_allocator()))
	append(&sp_sub.draft.harnesses, strings.clone("claude", runtime.heap_allocator()))
	append(&sp_sub.draft.projects, strings.clone(core.scope_canonical_project(proj, context.temp_allocator), runtime.heap_allocator()))
	sp_sub.draft.async = true
	tf_set(&sp_sub.draft.timeout_field, "45000")

	testing.expect(t, sp_sub_save_draft(), "save draft succeeded")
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

	// Live frontmatter lint catches malformed YAML
	bad_issues := core.subagent_lint_raw_frontmatter("---\nname: bad\nmode: invalid_mode\n---\nbody\n", context.temp_allocator)
	testing.expect(t, len(bad_issues) >= 1, "subagent_lint_raw_frontmatter detects invalid mode")

	// 5-harness export preview renders for pi, claude, codex, agy, copilot
	for hk in ATLAS_HARNESS_KEYS {
		out := core.subagent_preview_harness_export(hk, p.slug, p.text, false, "global", context.temp_allocator)
		testing.expectf(t, len(out) > 10, "export preview non-empty for %s", hk)
		if hk == "codex" {
			testing.expect(t, strings.contains(out, "deckhand_full-spec"), "codex preview emits TOML name")
		}
	}
}

// 4. Skills: + New Skill, Lock/Unlock, Pin, allow_atlas_patches, scope_models, Stale filter, Verify & Lint.
@(test)
settings_ia_skills_new_governance_scopes_and_verify :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sp_ia_test_setup()
	defer sp_ia_test_setup()

	settings_page_open(.Skills)
	core.inbox_drain()

	// + New Skill via sp_skill_new_submit
	sp_skill_new_open()
	tf_set(&sp_skill.new_name_field, "ci-smoke")
	tf_set(&sp_skill.new_desc_field, "Run fast CI smoke checks before push")
	tf_set(&sp_skill.new_body_field, SP_NEW_SKILL_STARTER_BODY)
	tf_set(&sp_skill.new_models_field, "sonnet")
	sp_skill_new_submit()

	testing.expect(t, !sp_skill.new_open, "new skill drawer closed on success")
	testing.expect_value(t, sp_skill.new_err, "")
	testing.expect(t, len(atlas_page.skills) >= 1, "skills inventory refreshed")

	idx := -1
	for sk, i in atlas_page.skills do if sk.name == "ci-smoke" do idx = i
	if !testing.expect(t, idx >= 0, "ci-smoke present in skills inventory") do return
	testing.expect(t, len(atlas_page.skills[idx].scope_models) == 1 && atlas_page.skills[idx].scope_models[0] == "sonnet", "scope_models saved on add")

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

	// scope_models update
	tf_set(&sp_skill.models_field, "opus, qwen")
	settings_ex_click({kind = .Skill_Models_Save, idx = idx})
	testing.expect_value(t, len(atlas_page.skills[idx].scope_models), 2)

	// Lint SKILL.md & Static Verify
	settings_ex_click({kind = .Skill_Lint_Run, idx = idx})
	testing.expect(t, sp_skill.verify_has_result && sp_skill.verify_ok, "Skill_Lint passed")
	settings_ex_click({kind = .Skill_Verify_Run, idx = idx})
	testing.expect(t, sp_skill.verify_has_result && sp_skill.verify_digest != "", "Skill_Verify static returned digest")
}

// 5. Policies CRUD, Safety Prompts, Automation custom Job Limits & pi_path, Antigravity extended add,
//    agy_default_flags, Harness Overlays, Machine_Add name+via, Agents_Md_Propose, and Mod_Check.
@(test)
settings_ia_policies_safety_jobs_agy_overlays_machines_propose_mods :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	base, _, notes, _ := sp_ia_test_setup()
	defer sp_ia_test_setup()

	settings_page_open(.Sessions)
	core.inbox_drain()

	// Safety Prompts: Set_Confirm_Policy & Set_Close_Confirm
	before_mode := state.settings.confirm[.Script][.Tab_Close]
	settings_ex_click({kind = .Confirm_Policy_Cycle, idx = 0, idx2 = 0})
	core.inbox_drain()
	testing.expect(t, state.settings.confirm[.Script][.Tab_Close] != before_mode, "confirm policy cycled")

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
		settings_ex_click({kind = .Overlay_Remove, idx = 0})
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

	// Machine_Add with name + via
	saved_sep := core.core_separate
	defer core.core_separate = saved_sep
	core.core_separate = true
	state.settings.separate_core = true
	state.settings.remote_machines = true
	core.machines_load()
	sp_edit_begin(.Add_Machine, "", "dev@box.example.com")
	tf_set(&spage.edit.name_field, "devbox")
	tf_set(&spage.edit.via_field, "bastion.example.com")
	sp_edit_commit()
	core.inbox_drain()
	testing.expectf(t, spage.edit.kind == .None && spage.edit.err == "", "Machine_Add with name+via: %s", spage.edit.err)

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
	sp_ia_test_setup()
	heap := runtime.heap_allocator()
	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)

	saved_client := client
	defer {
		atlas_page_cleanup()
		settings_page_async_clear(abandon = false)
		client = saved_client
		sp_ia_test_setup()
	}

	client = {}
	client.attached = true
	client.main = sync.current_thread_id()
	client.results = make(map[string]core.Result, heap)
	client.abandoned = make(map[string]bool, heap)
	client.tab_facts_sent = make(map[u64]string, heap)
	defer {
		for k, r in client.results {
			core.result_free(r)
			delete(k, heap)
		}
		delete(client.results)
		for k in client.abandoned do delete(k, heap)
		delete(client.abandoned)
		for _, v in client.tab_facts_sent do delete(v, heap)
		delete(client.tab_facts_sent)
		delete(client.facts_sent, heap)
		delete(client.focus_wait, heap)
	}

	sock_win: cw.Sock_Transport
	sock_core: cw.Sock_Transport
	cw.sock_open(&sock_win, fds[0])
	cw.sock_open(&sock_core, fds[1])
	defer cw.sock_destroy(&sock_win)
	defer cw.sock_destroy(&sock_core)
	client.sock = &sock_win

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
