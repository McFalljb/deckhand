package main

// Settings IA (4-Group / 12-Page + Project), Global Settings Search, Authoring Pages
// (Instructions, Subagents 15 YAML keys + lint + 5-harness preview + quick controls + editor flow,
// Skills +New/Lock/Pin/allow_atlas_patches/Verify/Lint, Policies state machine + CRUD + shadow
// preservation, Safety Prompts, Automation Job Limits + pi_path, Antigravity extended Add,
// Harness Overlays, Machine_Add, Agents_Md_Propose, Mod_Check drift/dedup, active_field hygiene,
// and separate-core async lifecycle).
//
// Preserves package-visible `sp_test_fresh` used by `settings_skills_test.odin` and
// `settings_polish_test.odin`.

import "base:runtime"
import "core:fmt"
import "core:math"
import "core:mem/virtual"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
sp_ia_pick :: proc(val: string) {
	cb := picker.cb
	picker_close()
	if cb.on_pick != nil do cb.on_pick(val, true, {}, cb.user_data)
}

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
	when ODIN_TEST do sp_md_reset()
	toast_clear()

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
	delete(sp_pol.mod_check_oob_mod_ids)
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

// Package-visible shared fixture used by settings_ia_test, settings_skills_test, settings_polish_test.
@(private = "package")
sp_test_fresh :: proc(t: ^testing.T) -> (base, notes, proj: string) {
	// Register temp_allocator cleanup FIRST so it runs LAST in LIFO teardown.
	testing.cleanup(t, proc(_: rawptr) {free_all(context.temp_allocator)}, nil)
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
sp_ia_setup :: proc(t: ^testing.T) -> (base, notes, proj: string) {
	base, notes, proj = sp_test_fresh(t)
	os.make_directory_all(fmt.tprintf("%s/skills", notes))
	os.make_directory_all(fmt.tprintf("%s/memory", notes))
	os.make_directory_all(fmt.tprintf("%s/instructions/agents", notes))
	state.layout.right_open = true
	return
}

// Read-only structural invariants for Settings IA state.
@(private = "file")
sp_ia_check_invariants :: proc(t: ^testing.T, where_: string, loc := #caller_location) {
	testing.expectf(t, len(core.Setting_Section) == 13, "%s: expected 13 sections", where_, loc = loc)
	if spage.on && spage.section == .Policies && !sp_pol.editing {
		testing.expectf(t, !sp_md_confirm_shown("discard"), "%s: discard confirm shown while not editing policy", where_, loc = loc)
	}
	for op in atlas_page.ops {
		if op.async.active {
			testing.expectf(t, op.async.req_id != "", "%s: active op %v missing req_id", where_, op.kind, loc = loc)
		}
	}
}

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

@(private = "file")
ia_find_pol :: proc(id: string) -> int {
	for p, i in atlas_page.policies do if p.id == id do return i
	return -1
}

// 1. All 13 sections + legacy aliases + 5 open-editor views layout cleanly at narrow & standard
//    widths; Global Settings Search indexes registry + 4 live entity kinds with wide & narrow jumps.
@(test)
settings_ia_sections_layout_search_and_navigation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	sp_ia_setup(t)
	frames0 := core.app_frames_called
	core.app_frames_called = max(frames0, 1)
	defer core.app_frames_called = frames0

	settings_page_open(.Appearance); core.inbox_drain()
	_ = ui_layout(1280, AUDIT_H)
	sp_ia_check_invariants(t, "open-appearance")

	// Legacy scene aliases
	fk, dk := settings_page_slot("Folders"), settings_page_slot("Deckhand")
	testing.expect(t, fk >= 0 && spage.items[fk].section == .Sessions, "Folders -> .Sessions")
	testing.expect(t, dk >= 0 && spage.items[dk].section == .Appearance, "Deckhand -> .Appearance")

	// Sweep all 13 sections + 5 open-editor views at WINDOW_MIN_W and 1280.
	problems := 0
	check :: proc(t: ^testing.T, label: string, w: f32, problems: ^int) {
		_ = ui_layout(w, AUDIT_H)
		for b in audit(ui_layout(w, AUDIT_H), label, w) {
			problems^ += 1
			if problems^ <= 20 do testing.expectf(t, false, "%s", b)
		}
	}
	for w in ([2]f32{WINDOW_MIN_W, 1280}) {
		for sec in core.Setting_Section {
			spage.section = sec
			check(t, fmt.tprintf("ia w=%.0f %v", w, sec), w, &problems)
		}
	}
	atlas_subprof_refresh(force = true)
	if len(atlas_page.subagent_profiles.profiles) > 0 do sp_sub_select_profile_idx(0)
	sp_skill_new_open(); sp_pol_start_new(); sp_agy_add_open()
	for w in ([2]f32{WINDOW_MIN_W, 1280}) {
		for sec in ([4]core.Setting_Section{.Subagents, .Skills, .Policies, .Agents}) {
			spage.section = sec
			check(t, fmt.tprintf("ia editor w=%.0f %v", w, sec), w, &problems)
		}
		state.settings.remote_machines = true
		spage.section = .Machines
		sp_edit_begin(.Add_Machine, "", "dev@box")
		check(t, fmt.tprintf("ia editor w=%.0f Machines+Add", w), w, &problems)
		sp_edit_end()
	}
	testing.expect_value(t, problems, 0)
	sp_skill.new_open, sp_pol.editing, sp_agy_add.open = false, false, false

	// Registry search table (11 newly registered Atlas/Automation/Harness/Safety settings).
	for tc in ([?]struct{ q, want_id: string }{
		{"retention", "memory_fts_retention_days"}, {"review token budget", "review_daily_token_budget"},
		{"dial mods", "dial_mods"}, {"atlas skills dial", "dial_atlas_skills"},
		{"antigravity flags", "agy_default_flags"}, {"pi binary path", "pi_path"},
		{"pause all jobs", "jobs_paused"}, {"caller confirmation", "confirm_policy"},
		{"close tab confirmation", "confirm_close"}, {"lua mods enabled", "mods_enabled"},
		{"atlas name", "agent_name"},
	}) {
		found := false
		for h in core.settings_search(tc.q) do if h.kind == .Setting && h.setting != nil && h.setting.id == tc.want_id do found = true
		testing.expectf(t, found, "settings_search(%q) -> %q", tc.q, tc.want_id)
	}

	// Seed 2 items per live entity so non-zero idx=1 jump-and-select & narrow detail are verified.
	seed_live :: proc() {
		atlas_subprof_apply({ok = true, data = `{"agents_dir":"/tmp","profiles":[{"role":"first-agent","slug":"first-agent","scope_kind":"global","mode":"writer","path":"/tmp/first.md","exists":true,"customized":true,"hash":"h0"},{"role":"sec-auditor","slug":"sec-auditor","scope_kind":"global","title":"Security Auditor","description":"Checks auth invariants","read_only":true,"mode":"read-only","model":"anthropic/claude-sonnet-4","thinking":"high","tools":["read"],"path":"/tmp/sec-auditor.md","exists":true,"customized":true,"hash":"h1"}],"custom_files":[],"templates":[]}`})
		atlas_skills_apply({ok = true, data = `{"deckhand_skills":[{"name":"alpha-skill","description":"Active skill","status":"active","created_by":"user","version":1,"allow_atlas_patches":true,"path":"/tmp/alpha/SKILL.md","assets":{"trusted":true}},{"name":"deploy-verify","description":"Verify deploy checklist","status":"stale","created_by":"agent","version":2,"allow_atlas_patches":true,"evidence":"Failed twice in CI","path":"/tmp/SKILL.md","assets":{"trusted":true}}],"native_skills":[]}`})
		atlas_policies_apply({ok = true, data = `{"count":2,"policies":[{"id":"err-first","kind":"error_streak_redirect","enabled":true,"threshold":3,"max_triggers_per_session":3,"why":"First"},{"id":"rg-guard","kind":"command_guard","rule":"prefer_rg_over_grep","enabled":true,"threshold":1,"max_triggers_per_session":3,"scope_harnesses":"pi","why":"Faster search"}]}`})
		atlas_mods_apply({ok = true, data = `{"enabled":true,"dial":"balanced","mods":[{"id":"first-mod","name":"First Mod","version":"1.0.0","status":"loaded","hash":"abc0"},{"id":"focus-timer","name":"Focus Timer","version":"1.0.0","description":"Tracks focus intervals","status":"loaded","hash":"abc"}]}`})
	}
	seed_live()

	Live_Case :: struct {
		query:    string,
		hit_kind: Sp_Live_Search_Kind,
		jump:     Hit_Spage_Ex,
		sec:      core.Setting_Section,
	}
	for lc in ([?]Live_Case{
		{"sec-auditor", .Subagent, {kind = .Search_Jump_Subagent, idx = 1}, .Subagents},
		{"deploy-verify", .Skill, {kind = .Search_Jump_Skill, idx = 1}, .Skills},
		{"rg-guard", .Policy, {kind = .Search_Jump_Policy, idx = 1}, .Policies},
		{"Focus Timer", .Mod, {kind = .Search_Jump_Mod, idx = 1}, .Mods},
	}) {
		seed_live()
		hits := sp_live_search_matches(lc.query)
		testing.expectf(t, len(hits) == 1 && hits[0].kind == lc.hit_kind && hits[0].idx == 1, "live search %q", lc.query)
		settings_ex_click(lc.jump)
		testing.expect_value(t, spage.section, lc.sec)
	}
	seed_live()
	testing.expect(t, !sp_skill_matches_filter(atlas_page.skills[0], .Stale, "") && sp_skill_matches_filter(atlas_page.skills[1], .Stale, ""), "Stale filter")
	testing.expect(t, sp_sub.sel_key == "sec-auditor" && sp_skill.sel_key == "deploy-verify" && sp_pol.selected_id == "rg-guard" && sp_mods_find_selected() == 1, "wide jumps selected idx=1")

	// Render real sp_results live search layout + narrow-window jump-to-detail.
	settings_page_open(.Appearance); core.inbox_drain()
	tf_set(&spage.search, "sec-auditor")
	testing.expect_value(t, len(audit(ui_layout(1280, AUDIT_H), "sp_results live search", 1280)), 0)
	tf_set(&spage.search, "")
	for jump in ([?]Hit_Spage_Ex{{kind = .Search_Jump_Subagent, idx = 1}, {kind = .Search_Jump_Skill, idx = 1}, {kind = .Search_Jump_Policy, idx = 1}, {kind = .Search_Jump_Mod, idx = 1}}) {
		spage.section = .Appearance; _ = ui_layout(800, 600); sp_md_back()
		seed_live()
		settings_ex_click(jump)
		seed_live()
		frame := ui_settle(800, 600, 3)
		if jump.kind == .Search_Jump_Skill do testing.expect(t, strings.contains(ia_texts(frame), "Verify deploy checklist"), "skill detail rendered")
		back_d := clay.GetElementData(clay.ID("sp_md_back"))
		testing.expectf(t, sp_md_showing_detail() && back_d.found && back_d.boundingBox.height > 0, "%v: narrow detail & back", jump.kind)
	}
	sp_ia_check_invariants(t, "search-nav-end")
}

// 2. Subagents authoring: 15 YAML keys round-trip via editor + 5-harness export preview,
//    hand-edit lint error matrix & refusal recovery, quick controls/reset/archive/separate-core
//    toast, and +New/Clone/Open-in-editor keeping Settings & detail scroll across Show/⌘,.
@(test)
settings_ia_subagent_authoring_lint_quick_controls_and_editor :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	_, _, proj := sp_ia_setup(t)
	ui := core.Caller{kind = .UI}

	// (a) 15 frontmatter keys + body saved via editor tab & 5-harness export preview.
	testing.expect(t, core.run_command(core.Subagent_Profile_Create{slug = "full-spec", template = "blank", scope = "global"}, ui).ok)
	atlas_subprof_refresh(force = true)
	idx := ia_find_sub("full-spec")
	if !testing.expect(t, idx >= 0, "full-spec loaded") do return
	text := fmt.tprintf(
		"---\nname: full-spec\ndescription: Audits every YAML field cleanly\nmode: read-only\nmodel: anthropic/claude-sonnet-4\n" +
		"thinking: high\nfallbackModels: [openai/gpt-5]\ncrossProvider: true\ntools: [read, search]\nexcludeTools: [bash, write]\n" +
		"skills: [deploy-check]\nmcpServers: [blender]\nharnesses: [pi, claude]\nprojects: [%s]\nasync: true\ntimeoutMs: 45000\n---\n" +
		"Audit the patch line by line.\n", core.scope_canonical_project(proj, context.temp_allocator))
	r := core.run_command(core.Open_File{path = atlas_page.subagent_profiles.profiles[idx].path}, ui)
	testing.expect(t, r.ok, r.error)
	e := editor_of(r.created_id)
	if !testing.expect(t, e != nil, "editor tab") do return
	ed_select_all(e); ed_insert(e, text)
	testing.expect(t, core.run_command(core.Save_File{e.tab_id}, ui).ok)
	atlas_subprof_refresh(force = true)
	idx = ia_find_sub("full-spec")
	if !testing.expect(t, idx >= 0, "full-spec reloaded") do return
	p := atlas_page.subagent_profiles.profiles[idx]
	testing.expect(t, p.description == "Audits every YAML field cleanly" && p.mode == "read-only" && p.model == "anthropic/claude-sonnet-4" && p.thinking == "high" && p.cross_provider && p.async && p.timeout_ms == 45000, "scalar fields")
	testing.expect(t, len(p.fallback_models) == 1 && p.fallback_models[0] == "openai/gpt-5" && len(p.tools) == 2 && len(p.exclude_tools) == 2 && len(p.skills) == 1 && len(p.mcp_servers) == 1 && len(p.harnesses) == 2 && len(p.projects) == 1 && strings.contains(p.text, "Audit the patch line by line."), "list fields & body")
	testing.expect(t, len(core.subagent_lint_raw_frontmatter("---\nname: bad\nmode: invalid_mode\n---\nbody\n", context.temp_allocator)) >= 1, "raw lint catches invalid mode")
	for hk in ATLAS_HARNESS_KEYS {
		out := core.subagent_preview_harness_export(hk, p.slug, p.text, false, "global", context.temp_allocator)
		testing.expectf(t, len(out) > 10 && ((hk != "codex" && hk != "agy" && hk != "copilot") || strings.contains(out, "Not exported for")), "preview %s: %q", hk, out)
	}
	codex_out := core.subagent_preview_harness_export("codex", "open-spec", "---\nname: open-spec\n---\nReview carefully.\n", false, "global", context.temp_allocator)
	testing.expect(t, strings.contains(codex_out, "deckhand_open-spec") && strings.contains(codex_out, "Custom subagent: open-spec"), "unrestricted codex TOML")
	testing.expect(t, strings.contains(core.subagent_preview_harness_export("claude", "empty-spec", "---\nname: empty-spec\n---\n   \n", false, "global", context.temp_allocator), "empty prompt body"), "empty body skip")
	core.run_command(core.Close_Tab{tab_id = e.tab_id}, ui)

	// (b) Hand-edit lint error matrix (4 cases) + quick-control & core refusal + fix recovery.
	testing.expect(t, core.run_command(core.Subagent_Profile_Create{slug = "hand", template = "blank", scope = "global"}, ui).ok)
	settings_page_open(.Subagents); core.inbox_drain(); atlas_subprof_refresh(force = true)
	idx = ia_find_sub("hand")
	if !testing.expect(t, idx >= 0, "hand listed") do return
	hpath := strings.clone(atlas_page.subagent_profiles.profiles[idx].path, context.temp_allocator)
	save_hand :: proc(path, body: string) {
		_ = os.write_entire_file(path, transmute([]u8)body)
		toast_clear(); core.settings_after_save(0, path); core.inbox_drain(); atlas_subprof_refresh(force = true)
	}
	hand_exported :: proc() -> bool {
		for x in core.subagent_collect_for_harness("claude", "", context.temp_allocator) do if x.slug == "hand" do return true
		return false
	}
	head := "---\ndescription: Hand-edited\n"
	for c in ([?]struct{ line, msg: string }{
		{"this is not yaml", `malformed YAML frontmatter line: "this is not yaml"`},
		{"mode: read_only", `invalid mode "read_only" (expected writer or read-only)`},
		{"thinking: hot", `invalid thinking "hot" (expected off, minimal, low, medium, high, xhigh, or max)`},
		{"harnesses: [claude, emacs]", `invalid harness "emacs" (expected pi, claude, agy, copilot, or codex)`},
	}) {
		save_hand(hpath, fmt.tprintf("%s%s\n---\nBody.\n", head, c.line))
		want := fmt.tprintf("hand.md: %s. Not exported to Claude, Codex, Copilot or agy until it's fixed (a built-in role uses its default there); pi reads the file itself and ignores what it can't read", c.msg)
		testing.expectf(t, toast.err && toast.text == want && !hand_exported(), "%s: %q", c.line, toast.text)
		settings_ex_click({kind = .Sub_Select_Profile, idx = ia_find_sub("hand")})
		texts := ia_texts(ui_settle(2560, 1410, 4))
		testing.expectf(t, strings.contains(texts, "\nError\n") && strings.contains(texts, "problem in the frontmatter") && strings.contains(texts, "\nNot exported to Claude"), "%s badge/detail", c.line)
	}
	save_hand(hpath, fmt.tprintf("%smode: read_only\n---\nBody.\n", head))
	idx = ia_find_sub("hand"); sp_sub_select_profile_idx(idx)
	before, _ := os.read_entire_file(hpath, context.temp_allocator)
	settings_ex_click({kind = .Sub_Thinking_Pick, idx = idx}); sp_ia_pick("high")
	testing.expect(t, toast.err && toast.text == `Fix hand.md first: invalid mode "read_only" (expected writer or read-only)` && toast.action == "Open in editor", toast.text)
	after, _ := os.read_entire_file(hpath, context.temp_allocator)
	testing.expect_value(t, string(after), string(before))
	if run, arg := toast.on_action, toast.arg; testing.expect(t, run != nil, "Open in editor") {
		run(arg); core.inbox_drain()
		testing.expect(t, settings_page_shown() && strings.has_prefix(toast.text, "Opened hand.md in "), toast.text)
		core.run_command(core.Close_Tab{tab_id = toast.arg}, ui)
	}
	hp := atlas_page.subagent_profiles.profiles[idx]
	rc_bad := core.run_command(core.Subagent_Profile_Set{role = hp.role, scope = hp.scope_kind, expected_hash = hp.hash, thinking = "high"}, ui)
	testing.expect(t, !rc_bad.ok && strings.has_prefix(rc_bad.error, `Fix hand.md first: invalid mode "read_only"`), rc_bad.error)
	save_hand(hpath, fmt.tprintf("%smode: read-only\n---\nBody.\n", head))
	testing.expect(t, toast.text == "" && hand_exported(), "fixed: exported")
	idx = ia_find_sub("hand"); sp_sub_select_profile_idx(idx)
	settings_ex_click({kind = .Sub_Thinking_Pick, idx = idx}); sp_ia_pick("high")
	testing.expect_value(t, toast.text, "Saved subagent hand")
	after, _ = os.read_entire_file(hpath, context.temp_allocator)
	testing.expect(t, strings.contains(string(after), "mode: read-only") && strings.contains(string(after), "thinking: high"), string(after))

	// (c) Quick controls (untouched keys omitted, Inherit clear), built-in Reset, custom Archive.
	testing.expect(t, core.run_command(core.Subagent_Profile_Create{slug = "diff-only", template = "blank", scope = "global"}, ui).ok)
	atlas_subprof_refresh(force = true)
	idx = ia_find_sub("diff-only"); sp_sub_select_profile_idx(idx)
	desc0 := strings.clone(atlas_page.subagent_profiles.profiles[idx].description, context.temp_allocator)
	settings_ex_click({kind = .Sub_Model_Pick, idx = idx}); testing.expect(t, picker_open() && picker.kind == .Subprof_Model); sp_ia_pick("anthropic/claude-sonnet-4")
	atlas_subprof_refresh(force = true); idx = ia_find_sub("diff-only")
	dp := atlas_page.subagent_profiles.profiles[idx]
	testing.expect(t, dp.model == "anthropic/claude-sonnet-4" && dp.description == desc0 && strings.contains(dp.text, "model: anthropic/claude-sonnet-4\n"), "model patched")
	for key in ([?]string{"thinking", "mcpServers", "skills", "crossProvider", "async"}) do testing.expectf(t, !strings.contains(dp.text, key), "omitted %s", key)
	settings_ex_click({kind = .Sub_Thinking_Pick, idx = idx}); testing.expect(t, picker_open() && picker.kind == .Subprof_Thinking); sp_ia_pick("high")
	atlas_subprof_refresh(force = true); idx = ia_find_sub("diff-only")
	testing.expect(t, atlas_page.subagent_profiles.profiles[idx].thinking == "high" && atlas_page.subagent_profiles.profiles[idx].model == "anthropic/claude-sonnet-4", "thinking patched, model kept")
	settings_ex_click({kind = .Sub_Model_Pick, idx = idx}); sp_ia_pick("")
	atlas_subprof_refresh(force = true); idx = ia_find_sub("diff-only")
	testing.expect_value(t, atlas_page.subagent_profiles.profiles[idx].model, "")

	bi_idx := -1
	for prof, i in atlas_page.subagent_profiles.profiles do if prof.is_builtin { bi_idx = i; break }
	if testing.expect(t, bi_idx >= 0, "built-in present") {
		bi_role := strings.clone(atlas_page.subagent_profiles.profiles[bi_idx].role, context.temp_allocator)
		sp_sub_select_profile_idx(bi_idx); settings_ex_click({kind = .Sub_Thinking_Pick, idx = bi_idx}); sp_ia_pick("low")
		atlas_subprof_refresh(force = true)
		for prof, i in atlas_page.subagent_profiles.profiles do if prof.role == bi_role { bi_idx = i; break }
		testing.expect(t, atlas_page.subagent_profiles.profiles[bi_idx].customized && atlas_page.subagent_profiles.profiles[bi_idx].hash != "", "built-in customized")
		settings_ex_click({kind = .Sub_Reset_Confirm, idx = bi_idx}); atlas_subprof_refresh(force = true)
		for prof, i in atlas_page.subagent_profiles.profiles do if prof.role == bi_role { bi_idx = i; break }
		testing.expect(t, !atlas_page.subagent_profiles.profiles[bi_idx].customized, "built-in reset restored default")
	}
	idx = ia_find_sub("diff-only"); sp_sub_select_profile_idx(idx)
	settings_ex_click({kind = .Sub_Reset_Confirm, idx = idx}); atlas_subprof_refresh(force = true)
	archived := false
	for prof in atlas_page.subagent_profiles.archived do if prof.slug == "diff-only" do archived = true
	testing.expect(t, ia_find_sub("diff-only") < 0 && archived, "custom archived")

	// (d) +New, Clone, and Open-in-editor keep Settings, selection & detail scroll through Show/⌘,.
	lay :: proc() {_ = ui_settle(1440, 900, 4)}
	lay()
	ses := core.find_session(10)
	title := strings.clone(core.open_session_title(ses), context.temp_allocator)
	newest_ed :: proc() -> ^Editor { s := core.find_session(10); return editor_of(s.tabs[len(s.tabs) - 1].id) }
	ntabs := len(ses.tabs)
	settings_ex_click({kind = .Sub_New_Toggle}); tf_set(&sp_sub.new_slug_field, "sec-new"); toast_clear()
	settings_ex_click({kind = .Sub_New_Confirm}); core.inbox_drain()
	ed1 := newest_ed()
	testing.expect(t, settings_page_shown() && state.current_session == 0 && len(core.find_session(10).tabs) == ntabs + 1 && ed1 != nil && strings.has_suffix(ed1.path, "/instructions/agents/sec-new.md") && toast.text == fmt.tprintf("Opened sec-new.md in %s", title) && toast.action == "Show", "new subagent editor")
	atlas_subprof_refresh(force = true); lay()
	testing.expect(t, sp_sub.sel_key == "sec-new" && sp_sub.pending_key == "", "new selected")

	idx = ia_find_sub("sec-new")
	settings_ex_click({kind = .Sub_Clone_Toggle}); tf_set(&sp_sub.clone_field, "sec-copy"); toast_clear()
	settings_ex_click({kind = .Sub_Clone_Confirm, idx = idx}); core.inbox_drain()
	ed2 := newest_ed()
	testing.expect(t, settings_page_shown() && ed2 != nil && strings.has_suffix(ed2.path, "/instructions/agents/sec-copy.md") && toast.text == fmt.tprintf("Opened sec-copy.md in %s", title), "clone editor")
	atlas_subprof_refresh(force = true); lay(); testing.expect_value(t, sp_sub.sel_key, "sec-copy")
	if ed2 != nil do core.run_command(core.Close_Tab{tab_id = ed2.tab_id}, ui)

	long := strings.builder_make(context.temp_allocator)
	strings.write_string(&long, "---\ndescription: Long\n---\n")
	for i in 0 ..< 400 do fmt.sbprintf(&long, "%d. Run ./scripts/step-%d.sh --check and read what it says.\n\n", i + 1, i)
	idx = ia_find_sub("sec-copy")
	_ = os.write_entire_file(atlas_page.subagent_profiles.profiles[idx].path, transmute([]u8)strings.to_string(long))
	atlas_subprof_refresh(force = true); idx = ia_find_sub("sec-copy")
	settings_ex_click({kind = .Sub_Select_Profile, idx = idx}); sp_sub.view_mode = .Raw; lay()
	dsc := clay.GetScrollContainerData(sp_md_scroll_id(.Detail))
	if !testing.expect(t, dsc.found, "detail scrolls") do return
	dsc.scrollPosition.y = -600; lay()
	detail_y := clay.GetScrollContainerData(sp_md_scroll_id(.Detail)).scrollPosition.y
	testing.expect(t, detail_y < 0, "scrolled")
	toast_clear(); settings_ex_click({kind = .Sub_Open_Editor, idx = idx}); core.inbox_drain()
	ed3 := newest_ed()
	testing.expect(t, settings_page_shown() && state.current_session == 0 && state.shown_before == 10 && ed3 != nil && core.find_session(10).active_tab == ed3.tab_id && toast.action == "Show", "open in editor behind Settings")
	lay(); testing.expect_value(t, clay.GetScrollContainerData(sp_md_scroll_id(.Detail)).scrollPosition.y, detail_y)
	if run, arg := toast.on_action, toast.arg; testing.expect(t, run != nil, "Show") {
		run(arg); core.inbox_drain()
		testing.expect(t, state.current_session == 10 && !settings_page_shown(), "Show left Settings")
		lay(); settings_page_open(); core.inbox_drain(); lay()
		testing.expect(t, settings_page_shown() && spage.section == .Subagents && sp_sub.sel_key == "sec-copy" && clay.GetScrollContainerData(sp_md_scroll_id(.Detail)).scrollPosition.y == detail_y, "⌘, restored section/selection/scroll")
	}
	if ed3 != nil do core.run_command(core.Close_Tab{tab_id = ed3.tab_id}, ui)

	// (e) Separate-core quick-control patch: no optimistic Saved toast before reply.
	fc: Tk_Fake_Client
	tk_fake_client(t, &fc)
	defer { atlas_page_cleanup(); tk_fake_client_done(&fc) }
	atlas_subprof_apply({ok = true, data = `{"agents_dir":"/tmp","profiles":[{"role":"async-agent","slug":"async-agent","scope_kind":"global","mode":"writer","path":"/tmp/async-agent.md","exists":true,"customized":true,"hash":"h0"}],"custom_files":[],"templates":[]}`})
	sp_sub_select_profile_idx(0); toast_clear()
	settings_ex_click({kind = .Sub_Model_Pick, idx = 0}); sp_ia_pick("openai/gpt-5")
	if !testing.expect(t, len(atlas_page.ops) > 0, "async patch queued") do return
	testing.expect(t, !strings.contains(toast.text, "Saved subagent"), "no optimistic toast")
	client.results[strings.clone(atlas_page.ops[0].async.req_id)] = {ok = true, data = strings.clone(`{"hash":"h1"}`)}
	_ = settings_page_tick()
	testing.expect(t, strings.contains(toast.text, "Saved subagent async-agent"), toast.text)
}

// 3. Policies editor state machine (unsaved discard/cancel/new/select + saving Esc/+New/timeout/
//    failed-save-after-close), Policy validation & shadow-deadline preservation, and Skills
//    governance (+New absolute SKILL.md over decoy, Lock/Pin/Patches/Lint/Verify/separate-core err).
@(test)
settings_ia_policies_state_machine_and_skills_governance :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	_, notes, proj := sp_ia_setup(t)

	// ---- Part A: Policies CRUD, validation table & shadow-deadline preservation ----
	settings_page_open(.Policies); core.inbox_drain()
	sp_pol_start_new(); tf_set(&sp_pol.id_field, "shadow-keep"); sp_pol.kind_idx = 2; sp_pol.rule_idx = 0
	tf_set(&sp_pol.threshold_field, "1"); tf_set(&sp_pol.max_trig_field, "3")
	sp_pol.shadow_mode = true; tf_set(&sp_pol.shadow_days_field, "14"); tf_set(&sp_pol.why_field, "Initial shadow")
	sp_pol_submit()
	testing.expectf(t, !sp_pol.editing && sp_pol.err == "", "create shadow-keep: %s", sp_pol.err)
	pidx := ia_find_pol("shadow-keep")
	if !testing.expect(t, pidx >= 0, "shadow-keep listed") do return
	orig_until := atlas_page.policies[pidx].shadow_until_ts
	testing.expect(t, orig_until > 0, "14d shadow_until_ts set")

	// Table-driven invalid policy submission checks (dup ID + bad numeric fields).
	Pol_Bad :: struct { id, thr, max_t, sh_d, want: string, sh: bool }
	for bc in ([?]Pol_Bad{
		{"shadow-keep", "1", "3", "", "already exists", false},
		{"bad-nums", "abc", "3", "", "", false},
		{"bad-nums", "3", "99", "", "", false},
		{"bad-nums", "3", "3", "99", "", true},
	}) {
		sp_pol_start_new()
		tf_set(&sp_pol.id_field, bc.id); tf_set(&sp_pol.threshold_field, bc.thr); tf_set(&sp_pol.max_trig_field, bc.max_t)
		sp_pol.shadow_mode = bc.sh; if bc.sh do tf_set(&sp_pol.shadow_days_field, bc.sh_d)
		sp_pol_submit()
		testing.expectf(t, sp_pol.editing && sp_pol.err != "" && (bc.want == "" || strings.contains(sp_pol.err, bc.want)), "bad policy %v: err=%q", bc, sp_pol.err)
		sp_pol_cancel()
	}

	// Editing shadow-keep leaves shadow_days_field == "" and preserves shadow_until_ts!
	sp_pol_start_edit(atlas_page.policies[pidx])
	testing.expect_value(t, tf_text(&sp_pol.shadow_days_field), "")
	tf_set(&sp_pol.why_field, "Updated why only"); sp_pol_submit()
	pidx = ia_find_pol("shadow-keep")
	testing.expect(t, pidx >= 0 && atlas_page.policies[pidx].why == "Updated why only" && atlas_page.policies[pidx].shadow_until_ts == orig_until, "shadow_until_ts preserved")

	// ---- Part B: Policies editor dirty/discard/+New/saving state machine with witness tracking ----
	for id in ([2]string{"pa", "pb"}) {
		sp_pol_start_new(); tf_set(&sp_pol.id_field, id); tf_set(&sp_pol.why_field, "Use rg"); sp_pol_submit()
		testing.expectf(t, !sp_pol.editing && sp_pol.err == "", "%s saved", id)
	}
	a, b := ia_find_pol("pa"), ia_find_pol("pb")
	if !testing.expect(t, a >= 0 && b >= 0, "pa & pb listed") do return
	W, H :: 1280, 800
	new_hit :: proc() -> bool {
		for e in ui_hits do if e.hit == Hit(Hit_Spage_Ex{kind = .Pol_New_Start}) do return true
		return false
	}

	Pol_Witness :: enum {
		Unchanged_Select, Dirty_Select_Asked, Discard_To_Row, Dirty_New_Asked,
		Discard_To_New, Dirty_New_Cancelled, Unchanged_New, Saving_Blocked_Esc_And_New,
		Timeout_Kept_Editing, Failed_After_Close_Toast,
	}
	pw: bit_set[Pol_Witness]

	// 1. Unchanged editor -> Select other gives way without asking.
	settings_ex_click({kind = .Pol_Select, idx = a}); settings_ex_click({kind = .Pol_Edit_Start, idx = a}); _ = ui_layout(W, H)
	settings_ex_click({kind = .Pol_Select, idx = b})
	testing.expect(t, !sp_md_confirm_any() && !sp_pol.editing && sp_pol.selected_id == "pb", "unchanged select")
	pw += {.Unchanged_Select}; sp_ia_check_invariants(t, "pol-unchanged-select")

	// 2. Dirty editor -> Select other asks "Discard your changes to pa?", Discard switches to pb.
	settings_ex_click({kind = .Pol_Edit_Start, idx = a}); tf_set(&sp_pol.why_field, "Use rg, always"); sp_clear_active_field(); _ = ui_layout(W, H)
	settings_ex_click({kind = .Pol_Select, idx = b})
	testing.expect(t, sp_md_confirm_shown("discard") && sp_pol.editing && sp_pol.selected_id == "pa", "dirty select asked")
	testing.expect(t, strings.contains(ia_texts(ui_layout(W, H)), "Discard your changes to pa?"), "header question")
	pw += {.Dirty_Select_Asked}
	settings_ex_click({kind = .Pol_Discard})
	testing.expect(t, !sp_pol.editing && sp_pol.selected_id == "pb" && !sp_md_confirm_any(), "discard to pb")
	pw += {.Discard_To_Row}; sp_ia_check_invariants(t, "pol-discard-row")

	// 3. Dirty editor -> +New asks -> Discard opens new form -> dirty new form +New asks -> Cancel keeps edits -> unchanged +New gives way.
	settings_ex_click({kind = .Pol_Select, idx = a}); settings_ex_click({kind = .Pol_Edit_Start, idx = a}); tf_set(&sp_pol.why_field, "Use rg, always"); sp_clear_active_field(); _ = ui_layout(W, H)
	settings_ex_click({kind = .Pol_New_Start})
	testing.expect(t, sp_md_confirm_shown("discard") && sp_pol.editing && !sp_pol.is_new, "dirty +New asked")
	pw += {.Dirty_New_Asked}
	_ = ui_layout(W, H); settings_ex_click({kind = .Pol_Discard}); _ = ui_layout(W, H)
	testing.expect(t, sp_pol.editing && sp_pol.is_new && tf_text(&sp_pol.id_field) == "" && !sp_md_confirm_any(), "discard to new")
	pw += {.Discard_To_New}
	tf_set(&sp_pol.id_field, "pz"); sp_clear_active_field(); _ = ui_layout(W, H)
	settings_ex_click({kind = .Pol_New_Start}); testing.expect(t, sp_md_confirm_shown("discard"))
	settings_ex_click({kind = .Md_Confirm_Cancel}); _ = ui_layout(W, H)
	testing.expect(t, sp_pol.editing && sp_pol.is_new && tf_text(&sp_pol.id_field) == "pz" && !sp_md_confirm_any(), "cancel kept new form")
	pw += {.Dirty_New_Cancelled}
	sp_pol_cancel(); settings_ex_click({kind = .Pol_Edit_Start, idx = a}); sp_clear_active_field(); _ = ui_layout(W, H)
	settings_ex_click({kind = .Pol_New_Start})
	testing.expect(t, !sp_md_confirm_any() && sp_pol.editing && sp_pol.is_new, "unchanged +New gave way")
	pw += {.Unchanged_New}; sp_pol_cancel()

	// 4. Separate-core saving: Esc taken, +New disabled & ignored, timeout keeps editor & re-enables +New,
	//    and failed save after editor closed toasts error.
	{
		fc: Tk_Fake_Client
		tk_fake_client(t, &fc)
		defer { settings_page_async_clear(abandon = false); tk_fake_client_done(&fc) }
		settings_ex_click({kind = .Pol_Edit_Start, idx = a}); tf_set(&sp_pol.why_field, "Use rg, please"); sp_clear_active_field()
		sp_pol_submit()
		if !testing.expect_value(t, len(atlas_page.ops), 1) do return
		esc := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}
		_ = ui_layout(W, H)
		testing.expect(t, settings_page_key(&esc) && settings_page_shown() && sp_pol.editing && !new_hit(), "Esc taken & +New off while saving")
		settings_ex_click({kind = .Pol_New_Start})
		testing.expect(t, sp_pol.editing && !sp_pol.is_new && !sp_md_confirm_any() && tf_text(&sp_pol.why_field) == "Use rg, please", "+New ignored while saving")
		pw += {.Saving_Blocked_Esc_And_New}
		settings_page_tick(0)
		_ = ui_layout(W, H)
		testing.expect(t, sp_pol.editing && sp_pol.err == "Timed out saving policy" && new_hit(), "timeout keeps editor & re-enables +New")
		pw += {.Timeout_Kept_Editing}

		sp_pol_submit()
		if !testing.expect_value(t, len(atlas_page.ops), 1) do return
		sp_pol_select_idx(b); toast_clear()
		client.results[strings.clone(atlas_page.ops[0].async.req_id)] = {error = strings.clone("Could not write policies.json")}
		settings_page_tick()
		testing.expect(t, toast.err && toast.text == "Could not write policies.json", "failed save after close toasts")
		pw += {.Failed_After_Close_Toast}; toast_clear()
	}
	for w in Pol_Witness do testing.expectf(t, w in pw, "policy witness %v reached", w)

	// ---- Part C: Skills +New (absolute path over project decoy + relative refusal), Lock/Pin/Patches/Verify/Lint ----
	os.make_directory_all(fmt.tprintf("%s/skills/ci-smoke", proj))
	_ = os.write_entire_file(fmt.tprintf("%s/skills/ci-smoke/SKILL.md", proj), transmute([]u8)string("decoy\n"))
	settings_page_open(.Skills); core.inbox_drain()
	ntabs := len(core.find_session(10).tabs)
	sp_skill_new_open(); tf_set(&sp_skill.new_name_field, "ci-smoke"); tf_set(&sp_skill.new_desc_field, "Run fast CI smoke checks before push")
	toast_clear(); sp_skill_new_submit(); core.inbox_drain()
	want_sk := fmt.tprintf("%s/skills/ci-smoke/SKILL.md", notes)
	s10 := core.find_session(10)
	ed_sk := editor_of(s10.tabs[len(s10.tabs) - 1].id)
	testing.expect(t, !sp_skill.new_open && sp_skill.new_err == "" && core.skill_file_path("ci-smoke") == want_sk && settings_page_shown() && len(s10.tabs) == ntabs + 1 && ed_sk != nil && core.fs_real(ed_sk.path) == core.fs_real(want_sk) && toast.action == "Show", "new skill opened notes SKILL.md")
	if ed_sk != nil do core.run_command(core.Close_Tab{tab_id = ed_sk.tab_id}, {kind = .UI})

	// Relative path refused outright.
	n_before := len(core.find_session(10).tabs); toast_clear()
	settings_open_file("skills/ci-smoke/SKILL.md"); core.inbox_drain()
	testing.expect(t, toast.err && toast.text == "Could not open skills/ci-smoke/SKILL.md: not a full path" && len(core.find_session(10).tabs) == n_before, "relative path refused")

	sk_idx := -1
	for sk, i in atlas_page.skills do if sk.name == "ci-smoke" do sk_idx = i
	if !testing.expect(t, sk_idx >= 0, "ci-smoke listed") do return
	settings_ex_click({kind = .Skill_Lock_Toggle, idx = sk_idx}); testing.expect(t, atlas_page.skills[sk_idx].locked)
	settings_ex_click({kind = .Skill_Lock_Toggle, idx = sk_idx}); testing.expect(t, !atlas_page.skills[sk_idx].locked)
	settings_ex_click({kind = .Skill_Pin_Click, idx = sk_idx}); testing.expect(t, atlas_page.skills[sk_idx].pinned)
	ap0 := atlas_page.skills[sk_idx].allow_atlas_patches
	settings_ex_click({kind = .Skill_Allow_Patches_Toggle, idx = sk_idx}); testing.expect_value(t, atlas_page.skills[sk_idx].allow_atlas_patches, !ap0)
	settings_ex_click({kind = .Skill_Lint_Run, idx = sk_idx}); testing.expect(t, sp_skill.verify_has_result && sp_skill.verify_ok)
	settings_ex_click({kind = .Skill_Verify_Run, idx = sk_idx}); testing.expect(t, sp_skill.verify_has_result && sp_skill.verify_digest != "")
	settings_ex_click({kind = .Skill_Verify_Exec, idx = sk_idx}); testing.expect(t, sp_skill.verify_has_result)

	fc2: Tk_Fake_Client
	tk_fake_client(t, &fc2)
	defer { settings_page_async_clear(abandon = false); tk_fake_client_done(&fc2) }
	settings_ex_click({kind = .Skill_Lint_Run, idx = sk_idx}); settings_ex_click({kind = .Skill_Verify_Run, idx = sk_idx})
	if !testing.expect_value(t, len(atlas_page.ops), 1) do return
	client.results[strings.clone(atlas_page.ops[0].async.req_id)] = {ok = true, data = strings.clone("not-json")}
	settings_page_tick()
	testing.expect(t, sp_skill.verify_has_result && !sp_skill.verify_ok && strings.contains(sp_skill.verify_summary, "parse"), "lint parse err")
	settings_ex_click({kind = .Skill_Lock_Toggle, idx = sk_idx}); settings_ex_click({kind = .Skill_Lock_Toggle, idx = sk_idx})
	if !testing.expect_value(t, len(atlas_page.ops), 1) do return
	client.lost = true; settings_page_tick()
	testing.expect(t, toast.err && toast.text == LOST_NOTE && !sp_skill_busy("ci-smoke"), "link loss released guard")
}

// 4. Settings controls & persistence: Safety Prompts (Auto confirm gate), Job Limits (valid +
//    NaN/Inf/oversized UI & core rejection), Pi_Path, Agent_Name, Atlas dials/budget/retention,
//    Agy flags & extended Add, Harness Overlays, Machine_Add, Agents_Md_Propose CAS, Mod_Check drift/dedup.
@(test)
settings_ia_controls_safety_jobs_harnesses_propose_and_drift :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	base, notes, _ := sp_ia_setup(t)
	ui := core.Caller{kind = .UI}
	settings_page_open(.Sessions); core.inbox_drain()

	// Safety Prompts: 3-way direct + Auto confirmation gate (cancel vs confirm) + Close Confirm.
	settings_ex_click({kind = .Confirm_Policy_Caller, idx = 0})
	settings_ex_click({kind = .Confirm_Policy_Set, idx = 0, idx2 = int(core.Confirm_Mode.Trusted)}); core.inbox_drain()
	testing.expect_value(t, state.settings.confirm[.Script][.Tab_Close], core.Confirm_Mode.Trusted)
	settings_ex_click({kind = .Confirm_Policy_Set, idx = 0, idx2 = int(core.Confirm_Mode.Auto)}); core.inbox_drain()
	testing.expect(t, sp_confirm_ui.auto_confirm_open && state.settings.confirm[.Script][.Tab_Close] == .Trusted, "Auto gated")
	settings_ex_click({kind = .Confirm_Policy_Auto_Cancel})
	testing.expect(t, !sp_confirm_ui.auto_confirm_open && state.settings.confirm[.Script][.Tab_Close] == .Trusted, "Auto cancelled")
	settings_ex_click({kind = .Confirm_Policy_Set, idx = 0, idx2 = int(core.Confirm_Mode.Auto)})
	settings_ex_click({kind = .Confirm_Policy_Auto_Confirm}); core.inbox_drain()
	testing.expect_value(t, state.settings.confirm[.Script][.Tab_Close], core.Confirm_Mode.Auto)
	settings_ex_click({kind = .Close_Confirm_Cycle, idx = 0, idx2 = int(core.Close_Confirm.Always)}); core.inbox_drain()
	testing.expect_value(t, state.settings.confirm_close[.Pi], core.Close_Confirm.Always)

	// Job Limits valid + NaN/Inf/oversized rejection (UI & core) + Pi_Path + Agent_Name + Atlas dials.
	settings_ex_click({kind = .Job_Limit_Edit_Toggle, idx = int(Job_Limit_Row.Max_Turns)})
	tf_set(&sp_job_limit_edit.field, "77"); settings_ex_click({kind = .Job_Limit_Save}); core.inbox_drain()
	testing.expect_value(t, state.settings.job_limits.max_turns, 77)
	settings_ex_click({kind = .Job_Limit_Edit_Toggle, idx = int(Job_Limit_Row.Max_Cost)})
	for bad_val in ([3]string{"nan", "inf", "999999"}) {
		tf_set(&sp_job_limit_edit.field, bad_val); settings_ex_click({kind = .Job_Limit_Save})
		testing.expectf(t, sp_job_limit_edit.open && sp_job_limit_edit.err != "", "UI rejected %q", bad_val)
	}
	testing.expect(t, !core.run_command(core.Set_Job_Limits{max_cost = math.nan_f64()}, ui).ok && !core.run_command(core.Set_Job_Limits{max_cost = math.inf_f64(1)}, ui).ok, "core rejected NaN/Inf")

	sp_edit_begin(.Pi_Path, "", "/opt/homebrew/bin/pi"); sp_edit_commit(); core.inbox_drain()
	testing.expect_value(t, state.settings.pi_path, "/opt/homebrew/bin/pi")
	sp_edit_begin(.Agent_Name, "", "Nova"); sp_edit_commit(); core.inbox_drain()
	testing.expect_value(t, state.settings.agent_name, "Nova")
	settings_ex_click({kind = .Atlas_Dial_Set, idx = int(core.Safety_Area.Mods), idx2 = int(core.Safety_Dial.Strict)})
	settings_ex_click({kind = .Atlas_Budget_Preset, idx = 100_000})
	settings_ex_click({kind = .Atlas_Retention_Set, idx = 90}); core.inbox_drain()
	testing.expect(t, state.settings.dial_mods == .Strict && state.settings.review_daily_token_budget == 100_000 && state.settings.memory_fts_retention_days == 90, "Atlas dials/budget/retention")

	// Harnesses: agy_default_flags + extended Antigravity Add + Harness Overlays set/confirm-remove.
	sp_edit_begin(.Harness_Flags, "agy", "--model gemini-2.5-pro"); sp_edit_commit(); core.inbox_drain()
	testing.expect_value(t, state.settings.harness_flags[.Agy], "--model gemini-2.5-pro")
	sp_agy_add_open(); sp_agy_add.method_idx = 1
	tf_set(&sp_agy_add.name_field, "corp-agy"); tf_set(&sp_agy_add.project_field, "my-gcp-proj"); tf_set(&sp_agy_add.location_field, "us-central1")
	sp_agy_add_submit()
	testing.expectf(t, !sp_agy_add.open && sp_agy_add.err == "", "Add_Antigravity_Account: %s", sp_agy_add.err)

	testing.expect(t, core.run_command(core.Harness_Overlay_Set{harness = .Claude, row_id = "claude", min_version = "9.9.9", why = "test overlay"}, ui).ok)
	sp_overlays_refresh()
	testing.expect(t, sp_overlays.loaded && len(sp_overlays.list.overlays) >= 1, "overlays loaded")
	if len(sp_overlays.list.overlays) > 0 {
		settings_ex_click({kind = .Overlay_Remove, idx = 0})
		settings_ex_click({kind = .Overlay_Confirm, idx = 0, idx2 = 1})
		testing.expect_value(t, len(sp_overlays.list.overlays), 0)
	}

	// Machine_Add with display name reaches state.machines.
	saved_sep := core.core_separate; defer core.core_separate = saved_sep
	core.core_separate, state.settings.separate_core, state.settings.remote_machines = true, true, true
	core.machines_load()
	sp_edit_begin(.Add_Machine, "", "dev@box.example.com"); tf_set(&spage.edit.name_field, "devbox"); sp_edit_commit(); core.inbox_drain()
	found_mach := false
	for m in state.machines do if m.name == "devbox" && m.target == "dev@box.example.com" do found_mach = true
	testing.expect(t, spage.edit.kind == .None && spage.edit.err == "" && found_mach, "Machine_Add")

	// Agents_Md_Propose 2-step preview + digest CAS apply.
	git_repo := fmt.tprintf("%s/gitproj", base); os.make_directory_all(git_repo)
	_, _, _, _ = os.process_exec({working_dir = git_repo, command = {"git", "init", "-q"}}, context.temp_allocator)
	canon := core.scope_canonical_project(git_repo, context.temp_allocator); if canon == "" do canon = git_repo
	_ = os.write_entire_file(fmt.tprintf("%s/memory/MEMORY.md", notes), transmute([]u8)fmt.tprintf("- [kind:lesson v:1 src:user_approved] Run scripts/check-core-boundary.sh after editing core packages. [scope: projects=%s] <!-- ^mem_aaaa1111 -->\n", canon))
	sp_sections_set_str(&sp_inst_propose.selected_project, git_repo)
	sp_inst_propose_start(apply = false)
	testing.expectf(t, sp_inst_propose.has_preview && sp_inst_propose.err == "" && sp_inst_propose.added_count == 1 && sp_inst_propose.preview_digest != "", "propose preview: %s", sp_inst_propose.err)
	sp_inst_propose_start(apply = true)
	testing.expectf(t, !sp_inst_propose.has_preview && sp_inst_propose.err == "" && os.exists(fmt.tprintf("%s/AGENTS.md", git_repo)), "propose apply: %s", sp_inst_propose.err)

	// Mod_Check live + 3-case drift/dedup/clean table.
	sp_mod_check_run(); testing.expect(t, sp_pol.mod_check_done, "Mod_Check ran")
	settings_page_async_clear(abandon = false)
	drifted_mods := `{"enabled":true,"dial":"balanced","mods":[{"id":"drifted-mod","name":"Drifted","version":"1.0.0","status":"out_of_band","hash":"abc"}]}`
	atlas_mods_apply({ok = true, data = drifted_mods})
	sp_pol.mod_check_ledger_oob, sp_pol.mod_check_checked = 0, 1
	sp_mod_check_finalize()
	testing.expect(t, sp_pol.mod_check_oob == 1 && !strings.contains(sp_pol.mod_check_summary, "clean"), "out_of_band mod reported")
	atlas_op_apply(.Mod_Check, {ok = true, data = `{"ok":false,"checked":2,"clean":1,"out_of_band":[{"id":"mod:drifted-mod","kind":"mod","expected_hash":"a","actual_hash":"b","missing":false}]}`}, "", "", "", 0, false)
	atlas_mods_apply({ok = true, data = drifted_mods}); sp_mod_check_finalize()
	testing.expect(t, sp_pol.mod_check_oob == 1 && strings.contains(sp_pol.mod_check_summary, "1 approved mod(s) drifted"), "deduped drift")
	atlas_op_apply(.Mod_Check, {ok = true, data = `{"ok":true,"checked":3,"clean":2,"out_of_band":[]}`}, "", "", "", 0, false)
	atlas_mods_apply({ok = true, data = `{"enabled":true,"dial":"balanced","mods":[]}`}); sp_mod_check_finalize()
	testing.expect(t, sp_pol.mod_check_oob == 0 && strings.contains(sp_pol.mod_check_summary, "Mods clean"), "empty out_of_band clean")
}

// 5. Separate-core async polling, off-page section timeouts & Atlas-op teardown isolation,
//    and active_field / Inst_Propose project-switch hygiene.
@(test)
settings_ia_async_lifecycle_and_active_field_hygiene :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	_, _, proj := sp_ia_setup(t)

	// (a) active_field cleanup on view switch, stale drawer auto-clear, and search-result Add Machine preservation.
	settings_page_open(.Subagents); core.inbox_drain(); state.focus_widget = "settings_page"
	sp_sub.clone_open = true
	sp_focus_field(&sp_sub.clone_field, clay.ID("sp_sub_clone_text"), clay.ID("sp_sub_clone_box"))
	settings_ex_click({kind = .Sub_View_Mode, idx = int(Sp_Sub_View_Mode.Raw)})
	testing.expect(t, spage.active_field == nil, "Subagents Raw cleared active_field")

	settings_page_open(.Skills); core.inbox_drain(); state.focus_widget = "settings_page"
	sp_focus_field(&sp_skill.search_field, clay.ID("sp_sk_search_text"), clay.ID("sp_sk_search_box"))
	settings_ex_click({kind = .Skill_View_Mode, idx = int(Sp_Skill_View_Mode.Raw)})
	testing.expect(t, spage.active_field == nil, "Skills Raw cleared active_field")

	sp_skill.new_open = false; spage.active_field = &sp_skill.new_name_field
	f, _, _ := settings_page_field()
	testing.expect(t, f == &spage.search && spage.active_field == nil, "stale drawer field auto-cleared")

	// Policy conditional fields: shadow_days_field stale when !shadow_mode, id_field stale when !is_new.
	settings_page_open(.Policies); core.inbox_drain(); sp_pol.editing, sp_pol.is_new, sp_pol.shadow_mode = true, false, false
	for pf in ([2]^Text_Field{&sp_pol.shadow_days_field, &sp_pol.id_field}) {
		spage.active_field = pf
		testing.expect(t, sp_active_field_stale(), "hidden policy field detected as stale")
		f2, _, _ := settings_page_field()
		testing.expect(t, f2 == &spage.search && spage.active_field == nil, "stale policy field auto-cleared")
	}
	sp_pol.editing = false

	state.settings.remote_machines = true; settings_page_open(.Machines); core.inbox_drain()
	tf_set(&spage.search, "machine"); sp_edit_begin(.Add_Machine, "", "dev@box")
	sp_focus_field(&spage.edit.name_field, clay.ID("sp_mach_name_text"), clay.ID("sp_mach_name_box"))
	_ = ui_layout(1280, AUDIT_H); _ = ui_layout(1280, AUDIT_H)
	af, _, _ := settings_page_field()
	testing.expect(t, !sp_active_field_stale() && af == &spage.edit.name_field, "Add Machine name_field kept in search results")
	sp_edit_end(); tf_set(&spage.search, "")

	// (b) Separate-core polling, off-page timeouts, overlay reload chaining, teardown isolation, & Propose project switch.
	fc: Tk_Fake_Client
	tk_fake_client(t, &fc)
	defer { atlas_page_cleanup(); settings_page_async_clear(abandon = false); tk_fake_client_done(&fc) }

	// Propose project switch abandons in-flight op & clears stale preview; Cancel ignored while in flight.
	sp_inst_propose_clear(); sp_inst_propose.has_preview = true
	sp_sections_set_str(&sp_inst_propose.project_root, "/tmp/proj-a")
	sp_sections_set_str(&sp_inst_propose.preview_digest, "digest-a")
	settings_page_open(.Instructions); core.inbox_drain()
	sp_inst_propose_start(apply = true)
	if !testing.expect_value(t, len(atlas_page.ops), 1) do return
	prop_req := strings.clone(atlas_page.ops[0].async.req_id, context.temp_allocator)
	_ = sp_inst_click({kind = .Inst_Propose_Cancel})
	testing.expect(t, sp_inst_propose.has_preview, "Dismiss ignored while Propose in flight")
	append(&state.projects, core.Project{id = 2, group = .Projects, cwd = strings.clone("/tmp/proj-b"), label = strings.clone("proj-b")})
	settings_ex_click({kind = .Inst_Propose_Project_Pick})
	testing.expect(t, picker_open(), "Propose picker opened")
	ent := sapp.Event{type = .KEY_DOWN, key_code = .ENTER}; _ = picker_event(&ent)
	testing.expect(t, (prop_req in client.abandoned) && !atlas_op_in_flight(.Inst_Propose) && !sp_inst_propose.has_preview && sp_inst_propose.preview_digest == "" && sp_inst_propose.selected_project != "", "project switch abandoned Propose & cleared preview")
	for k in client.abandoned do delete(k, runtime.heap_allocator())
	clear(&client.abandoned)

	// settings_page_tick polls atlas_page_tick while Settings is open.
	state.current_session = 0; spage.on, spage.section = true, .Policies
	slot := &atlas_page.res[.Policies]
	slot.load.async = {active = true, req_id = strings.clone("sp_pol_req_1"), sock = rawptr(client.sock), sent_at = time.tick_now()}
	client.results[strings.clone("sp_pol_req_1")] = {ok = true, data = strings.clone(`{"count":1,"policies":[{"id":"async-pol","kind":"error_streak_redirect","enabled":true,"threshold":3,"max_triggers_per_session":3,"why":"async test"}]}`)}
	testing.expect(t, settings_page_tick() && slot.loaded && len(atlas_page.policies) == 1 && atlas_page.policies[0].id == "async-pol", "Policies polled while Settings open")

	// Off-page section timeouts (5 deduped ops) + Overlay approve fresh reload + Atlas op isolation.
	spage.on = false
	sp_inst_set_project(proj); sp_agy_add.open = true; sp_skill_new_open()
	tf_set(&sp_skill.new_name_field, "smoke"); tf_set(&sp_skill.new_desc_field, "Check changes")
	for _ in 0 ..< 2 {
		sp_agy_add_submit(); sp_overlays_refresh(); sp_inst_propose_start(apply = false); sp_skill_new_submit(); sp_mod_check_run()
	}
	testing.expect(t, !settings_page_shown() && settings_page_tick(0) && len(client.abandoned) == 5, "5 off-page ops timed out & abandoned")
	testing.expect(t, sp_agy_add.open && sp_agy_add.err == "Timed out waiting for background core" && sp_inst_propose.err == sp_agy_add.err && sp_overlays.err == "Timed out loading overlays" && sp_skill.new_open && sp_skill.new_err == "Timed out creating skill" && toast.err && toast.text == "Timed out checking mods", "timeout messages")

	state.current_session = 0; spage.on, spage.section = true, .Agents
	sp_overlays_refresh()
	if !testing.expect_value(t, len(atlas_page.ops), 1) do return
	client.results[strings.clone(atlas_page.ops[0].async.req_id)] = {ok = true, data = strings.clone(`{"overlays":[{"overlay_id":"row"}]}`)}
	settings_page_tick()
	for _ in 0 ..< 2 do sp_sections_click({kind = .Overlay_Approve, idx = 0})
	if !testing.expect_value(t, len(atlas_page.ops), 1) do return
	client.results[strings.clone(atlas_page.ops[0].async.req_id)] = {ok = true}
	settings_page_tick(0)
	testing.expect(t, toast.text == "Harness overlay updated" && atlas_op_in_flight(.Overlay_Load), "fresh reload not timed out same tick")

	_ = atlas_op_start(.Mod_Disable, core.Mod_Disable{id = "m"}, key = "m")
	settings_page_async_clear(abandon = true)
	testing.expect(t, len(client.abandoned) == 6 && atlas_mod_mutating("m") && !atlas_op_in_flight(.Overlay_Load), "abandon=true only abandoned Settings reload")
	sp_overlays_refresh(); settings_page_async_clear(abandon = false)
	testing.expect(t, len(client.abandoned) == 6 && atlas_mod_mutating("m") && !atlas_op_in_flight(.Overlay_Load), "abandon=false freed without abandoning")
	sp_ia_check_invariants(t, "async-end")
}

// 6. Issue #552 end-to-end: CAS version conflict (expected v2, current is v3) in Settings -> Skills
//    preserves the error toast AND refreshes .Skills so the detail view immediately updates to v3 /
//    Draft with Activate visible; reopening Settings after an external update also refreshes to v4.
@(test)
settings_skills_cas_conflict_and_reopen_refresh :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	sp_ia_setup(t)
	state.settings.atlas_learns = true
	state.settings.dial_atlas_skills = .Balanced
	ui := core.Caller{kind = .UI}
	agent := core.Caller{kind = .Control}

	// Seed agent-owned skill at v1 (draft), then graduate to v2 (active).
	r_add := core.run_command(core.Skill_Write{
		op          = "add",
		name        = "cas-demo",
		description = "Initial skill v1",
		body        = SP_NEW_SKILL_STARTER_BODY,
	}, agent)
	if !testing.expectf(t, r_add.ok, "agent add: %s", r_add.error) do return
	r_grad := core.run_command(core.Skill_Graduate{name = "cas-demo", expected_version = 1}, ui)
	if !testing.expectf(t, r_grad.ok, "graduate to v2: %s", r_grad.error) do return

	// Open Settings -> Skills so UI caches v2 / Active (Activate button not shown).
	state.layout.right_open = false
	settings_page_open(.Skills); core.inbox_drain()
	sk_idx := -1
	for sk, i in atlas_page.skills do if sk.name == "cas-demo" do sk_idx = i
	if !testing.expect(t, sk_idx >= 0, "cas-demo listed") do return
	testing.expect(t, atlas_page.skills[sk_idx].version == 2 && atlas_page.skills[sk_idx].status == "active", "cached v2 active")
	_ = ui_settle(1440, 900, 2)
	settings_ex_click({kind = .Skill_Select_Deckhand, idx = sk_idx})
	t_v2 := ia_texts(ui_settle(1440, 900, 3))
	testing.expectf(t, strings.contains(t_v2, "\nv2\n") && !strings.contains(t_v2, "\nActivate\n"), "v2 active has no Activate button")

	// External agent updates cas-demo from v2 -> v3 (resets status to draft).
	r_ext := core.run_command(core.Skill_Write{
		op               = "update",
		name             = "cas-demo",
		expected_version = 2,
		description      = "Updated externally to v3 draft",
	}, agent)
	if !testing.expectf(t, r_ext.ok, "agent update to v3: %s", r_ext.error) do return

	// Clicking Lock sends expected_version=2 -> Core returns version conflict (v2 vs v3).
	// sp_skill_write_apply must preserve the error toast AND refresh .Skills so UI updates to v3 / Draft + Activate.
	toast_clear()
	settings_ex_click({kind = .Skill_Lock_Toggle, idx = sk_idx}); core.inbox_drain()
	testing.expectf(t, toast.err && strings.contains(toast.text, "v2") && strings.contains(toast.text, "v3"), "conflict error preserved: %q", toast.text)
	sk_idx = -1
	for sk, i in atlas_page.skills do if sk.name == "cas-demo" do sk_idx = i
	if !testing.expect(t, sk_idx >= 0, "cas-demo still listed after refresh") do return
	testing.expectf(t, atlas_page.skills[sk_idx].version == 3 && atlas_page.skills[sk_idx].status == "draft", "refreshed to v3 draft, got v%d %s", atlas_page.skills[sk_idx].version, atlas_page.skills[sk_idx].status)
	t_v3 := ia_texts(ui_settle(1440, 900, 3))
	testing.expect(t, strings.contains(t_v3, "\nv3\n") && strings.contains(t_v3, "\nDraft\n") && strings.contains(t_v3, "\nActivate\n"), "detail updated to v3 Draft with Activate visible")

	// Close Settings, mutate externally v3 -> v4, reopen Settings -> Skills: must show v4 automatically.
	settings_page_off()
	r_ext4 := core.run_command(core.Skill_Write{
		op               = "update",
		name             = "cas-demo",
		expected_version = 3,
		description      = "Updated externally to v4 draft",
	}, agent)
	if !testing.expectf(t, r_ext4.ok, "agent update to v4: %s", r_ext4.error) do return
	settings_page_open(); core.inbox_drain()
	sk_idx = -1
	for sk, i in atlas_page.skills do if sk.name == "cas-demo" do sk_idx = i
	testing.expectf(t, sk_idx >= 0 && atlas_page.skills[sk_idx].version == 4, "reopen Settings refreshed to v4, got idx=%d v=%d", sk_idx, sk_idx >= 0 ? atlas_page.skills[sk_idx].version : 0)

	// Active Global Settings Search with unchanged spage.query: invalidating .Skills (stale=true)
	// must refresh on the next settings_page_layout() without requiring query != spage.query.
	tf_set(&spage.search, "cas-demo")
	_ = ui_settle(1440, 900, 2)
	testing.expect_value(t, spage.query, "cas-demo")
	r_ext5 := core.run_command(core.Skill_Write{
		op               = "update",
		name             = "cas-demo",
		expected_version = 4,
		description      = "Updated externally to v5 draft",
	}, agent)
	if !testing.expectf(t, r_ext5.ok, "agent update to v5: %s", r_ext5.error) do return
	atlas_res_invalidate({.Skills}, refresh = false)
	testing.expect(t, atlas_page.res[.Skills].stale, ".Skills marked stale while search active")
	_ = ui_settle(1440, 900, 2)
	sk_idx = -1
	for sk, i in atlas_page.skills do if sk.name == "cas-demo" do sk_idx = i
	testing.expectf(t, sk_idx >= 0 && atlas_page.skills[sk_idx].version == 5, "layout refreshed stale search resource to v5, got v%d", sk_idx >= 0 ? atlas_page.skills[sk_idx].version : 0)

	// .Search_Jump_Skill selects cas-demo and refreshes to latest v6.
	r_ext6 := core.run_command(core.Skill_Write{
		op               = "update",
		name             = "cas-demo",
		expected_version = 5,
		description      = "Updated externally to v6 draft",
	}, agent)
	if !testing.expectf(t, r_ext6.ok, "agent update to v6: %s", r_ext6.error) do return
	settings_ex_click({kind = .Search_Jump_Skill, idx = sk_idx}); core.inbox_drain()
	testing.expect_value(t, sp_skill.sel_key, "cas-demo")
	sk_idx = -1
	for sk, i in atlas_page.skills do if sk.name == "cas-demo" do sk_idx = i
	testing.expectf(t, sk_idx >= 0 && atlas_page.skills[sk_idx].version == 6, "Search_Jump_Skill refreshed to v6, got v%d", sk_idx >= 0 ? atlas_page.skills[sk_idx].version : 0)

	// .Search_Jump_Mod must store sp_mods.selected_id from the displayed search snapshot BEFORE
	// refreshing .Mods synchronously (so an updated/empty live list never clobbers h.idx selection).
	atlas_mods_apply({ok = true, data = `{"enabled":true,"dial":"balanced","mods":[{"id":"mod-a","name":"Mod A","version":"1.0.0","status":"approved","hash":"ha"},{"id":"mod-b","name":"Mod B","version":"1.0.0","status":"approved","hash":"hb"}]}`})
	atlas_res_invalidate({.Mods}, refresh = false)
	tf_set(&spage.search, "mod-b")
	sp_sections_set_str(&sp_mods.selected_id, "")
	settings_ex_click({kind = .Search_Jump_Mod, idx = 1}); core.inbox_drain()
	testing.expect_value(t, sp_mods.selected_id, "mod-b")
	testing.expect_value(t, spage.section, core.Setting_Section.Mods)
}
