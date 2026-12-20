package core

import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"

@(test)
harness_specs_invariants_and_round_trip :: proc(t: ^testing.T) {
	testing.expect_value(t, harness_specs_check(), "")
	testing.expect_value(t, harness_caps_check(), "")

	seen_ids := make(map[string]Harness, context.temp_allocator)
	for h in Harness {
		spec := HARNESS_SPECS[h]
		id := harness_id(h)
		// The startup check must actually reject an absent launch hook on
		// every row, not merely validate the derived identity tables.
		HARNESS_SPECS[h].materialize = nil
		problem := harness_specs_check()
		HARNESS_SPECS[h] = spec
		testing.expectf(t, problem != "" && spec.materialize != nil, "%v: missing materializer not detected", h)
		testing.expect_value(t, HELD_KIND_NAMES[spec.held_kind], id)
		if h != .Pi {
			testing.expect(t, spec.export_subagent != nil && spec.mode_of_args != nil && spec.reload_sources != nil)
			testing.expect_value(t, spec.started != nil, h != .Claude)
		}
		testing.expectf(t, id != "" && id == spec.id, "%v: id mismatch", h)
		testing.expect_value(t, id, enum_wire_name(h))
		testing.expectf(t, spec.name != "" && spec.title != "" && spec.short_name != "", "%v: empty names", h)

		back, ok := harness_from_id(id)
		testing.expectf(t, ok && back == h, "%v: harness_from_id(%q) -> (%v, %v)", h, id, back, ok)
		testing.expectf(t, id not_in seen_ids, "duplicate id %q", id)
		seen_ids[id] = h

		// Derived tables stay identical to HARNESS_SPECS.
		mark := HARNESSES[h]
		testing.expect_value(t, mark.name, spec.title)
		testing.expect_value(t, mark.logo, spec.logo)
		testing.expect_value(t, mark.glyph, spec.glyph)

		builtin := HARNESS_ADAPTERS_BUILTIN[h]
		testing.expect_value(t, builtin.id, spec.id)
		testing.expect_value(t, builtin.name, spec.name)
		testing.expect_value(t, builtin.builtin, true)
		testing.expect_value(t, builtin.global_only, spec.global_only)

		found, found_ok := harness_adapter_find(id)
		testing.expect(t, found_ok && found.id == builtin.id && found.name == builtin.name && found.global_only == builtin.global_only)
	}

	// Preserve existing UI display label distinctions.
	testing.expect_value(t, HARNESSES[.Copilot].name, "Copilot")
	testing.expect_value(t, HARNESS_ADAPTERS_BUILTIN[.Copilot].name, "GitHub Copilot")
	testing.expect_value(t, HARNESS_SPECS[.Claude].short_name, "Claude")
	testing.expect_value(t, HARNESS_SPECS[.Claude].title, "Claude Code")
	testing.expect_value(t, HARNESS_SPECS[.Agy].global_only, true)
	for h in Harness do if h != .Agy do testing.expectf(t, !HARNESS_SPECS[h].global_only, "%v should apply per project", h)

	// Unknown ids fail closed.
	for bad in ([]string{"", "nosuch", "PI", "Claude", "copilot "}) {
		_, ok := harness_from_id(bad)
		testing.expectf(t, !ok, "harness_from_id(%q) should fail", bad)
	}

	// tab_harness.odin lookups match HARNESS_SPECS[claude_kind_harness(h)] for every enum value.
	for h in Harness {
		kh := claude_kind_harness(h)
		spec := HARNESS_SPECS[kh]
		testing.expect_value(t, harness_short(h), spec.short_name)
		testing.expect_value(t, harness_title(h), spec.title)
		testing.expect_value(t, harness_word(h), spec.id)
		testing.expect_value(t, claude_account_noun(h), spec.account_noun)
		testing.expect_value(t, harness_untitled(h), spec.untitled)
		testing.expect_value(t, harness_tab_missing_text(h), spec.missing_text)
		testing.expect_value(t, harness_tab_missing_hint(h), spec.missing_hint)
		b := strings.builder_make(context.temp_allocator)
		claude_harness_json(&b, h)
		testing.expect_value(t, strings.to_string(b), spec.wire_harness_json)
		for w in Claude_Wait {
			want_wait := spec.no_typing_text != "" ? spec.no_typing_text : spec.wait_why[w]
			testing.expect_value(t, harness_tab_wait_why(h, w), want_wait)
		}
		if spec.no_typing_text != "" {
			testing.expect_value(t, harness_tab_command_text(h, "hello"), spec.no_typing_text)
		} else {
			testing.expect_value(t, harness_tab_command_text(h, "hello"), "")
		}
		testing.expect_value(t, harness_tab_id_ok(h, "01a1d0d6-5353-7ff3-9308-ff91070ad5fd"), true)
		testing.expect_value(t, harness_tab_id_ok(h, "--bad"), false)
		testing.expect_value(t, harness_tab_args_check(h, nil), "")
	}
}

@(test)
harness_adapter_data_driven_catalog_rules :: proc(t: ^testing.T) {
	// 1. Built-in required_extension rules come from the capability matrix.
	sub_user := Tool_Def{id = "subagent:custom", kind = "subagents", owner = "user"}
	sub_deck := Tool_Def{id = "subagent:worker", kind = "subagents", owner = "deckhand"}
	pr_deck := Tool_Def{id = "prompt:pi:review", kind = "prompts", owner = "deckhand"}
	pr_native := Tool_Def{id = "prompt:pi:review", kind = "prompts", owner = "pi"}
	sk := Tool_Def{id = "skill:a", kind = "skills", owner = "user"}
	testing.expect_value(t, catalog_required_extension(&sub_user, "pi"), "extension:agents")
	testing.expect_value(t, catalog_required_extension(&sub_deck, "pi"), "extension:agents")
	testing.expect_value(t, catalog_required_extension(&pr_deck, "pi"), "extension:agents")
	testing.expect_value(t, catalog_required_extension(&pr_native, "pi"), "")
	testing.expect_value(t, catalog_required_extension(&sk, "pi"), "")
	for h in ([]string{"claude", "codex", "agy", "copilot"}) {
		testing.expect_value(t, catalog_required_extension(&sub_deck, h), "")
		testing.expect_value(t, catalog_required_extension(&pr_deck, h), "")
	}

	// Row invariant rejects required_extension_owner without required_extension.
	bad_row := Harness_Capability_Row{harness = "x", kind = .Prompts, ops = {.Inspect}, required_extension_owner = "deckhand"}
	testing.expect(t, harness_caps_row_problem(bad_row) != "")

	// 2. Custom adapter exercises global_only, required_extension, and found_by_harness with zero hardcoded branches.
	CUSTOM :: "sharedfx"
	err := harness_adapter_register(
		{id = CUSTOM, name = "Shared Fixture", terminals = true, global_only = true, instruction_order = []Instruction_Layer_Kind{.Shared, .Project}},
		[]Harness_Capability_Row{
			{harness = CUSTOM, kind = .Skills, ops = {.Inspect, .Local_Activate, .Restart}, apply = .Restart},
			{harness = CUSTOM, kind = .Prompts, ops = {.Inspect, .Local_Activate, .Restart}, apply = .Restart, required_extension = "extension:custom", required_extension_owner = "deckhand"},
			{harness = CUSTOM, kind = .Subagents, ops = {.Inspect, .Local_Activate, .Restart}, apply = .Restart, required_extension = "extension:custom"},
		},
	)
	testing.expect_value(t, err, "")
	defer harness_adapter_unregister(CUSTOM)
	testing.expect_value(t, harness_caps_check(), "")

	testing.expect_value(t, catalog_required_extension(&sub_user, CUSTOM), "extension:custom")
	testing.expect_value(t, catalog_required_extension(&pr_deck, CUSTOM), "extension:custom")
	testing.expect_value(t, catalog_required_extension(&pr_native, CUSTOM), "")

	// global_only adapter follows global default and ignores workspace overrides in catalog_skill_on & catalog_launch.
	e := ir_env_begin(t, "hadapt")
	proj_b := fmt.tprintf("%s/proj-b", e.root)
	home_dir := fmt.tprintf("%s/home", e.root)
	os.make_directory_all(proj_b)
	os.make_directory_all(home_dir)
	append(&state.projects, Project{id = 43, name = "b", cwd = proj_b})
	w08_reset(e.data_root)
	catalog_skill_source = false
	catalog_native_sources = false
	customization_home_override = home_dir
	defer {
		customization_home_override = ""
		catalog_skill_source = true
		catalog_native_sources = true
		w08_reset()
	}

	cf := Catalog_File{v = CATALOG_VERSION}
	cf.defs = make([dynamic]Tool_Def, context.temp_allocator)
	append(&cf.defs, Tool_Def{id = "tool:shared", name = "shared", kind = "skills", owner = "user", review = "approved", default_on = true, shadows_bundled = true})
	append(&cf.defs, Tool_Def{id = "prompt:sharedfx:mine", name = "mine", kind = "prompts", owner = CUSTOM, review = "approved", default_on = true})
	append(&cf.defs, Tool_Def{id = "prompt:sharedfx:bundled", name = "bundled", kind = "prompts", owner = "deckhand", review = "approved", default_on = true})
	encoded := w08_encode(cf)
	testing.expect(t, !strings.contains(encoded, "shadows_bundled"), "shadows_bundled is runtime-only and must not serialize")
	testing.expect(t, tk_write(catalog_file_path(), encoded))

	// Turn tool:shared off in project 42 only; global stays on.
	ui := Caller{kind = .UI}
	testing.expect(t, run_command(Catalog_Set_Activation{project_id = 42, tool_id = "tool:shared", mode = "off"}, ui).ok)
	testing.expect(t, catalog_launch("pi", e.proj_dir).off["tool:shared"])
	testing.expect(t, !catalog_launch(CUSTOM, e.proj_dir).off["tool:shared"])
	// Turning global off disables it for global_only adapter too.
	testing.expect(t, run_command(Catalog_Set_Activation{project_id = 0, tool_id = "tool:shared", mode = "off"}, ui).ok)
	testing.expect(t, catalog_launch(CUSTOM, e.proj_dir).off["tool:shared"])

	// catalog_skill_on respects global_only on the custom adapter.
	f_skill := Catalog_File{v = CATALOG_VERSION}
	f_skill.workspaces = make([dynamic]Catalog_Workspace, context.temp_allocator)
	ws_entry := catalog_workspace(&f_skill, e.proj_dir, create = true)
	catalog_put(&ws_entry.tools, "skill:alpha", .Off, "user")
	meta := Skill_Meta{name = "alpha"}
	testing.expect(t, !catalog_skill_on(&f_skill, meta, e.proj_dir, "pi"))
	testing.expect(t, catalog_skill_on(&f_skill, meta, e.proj_dir, CUSTOM))

	// ui_cp_catalog detects found_by_harness via adapter lookup for custom adapters too.
	cp := Ui_Control_Plane{has_project = true, workspace = e.proj_dir, harness = CUSTOM, project = 42}
	ui_cp_catalog(&cp)
	saw_mine, saw_bundled := false, false
	for x in cp.tools {
		if x.global.id == "prompt:sharedfx:mine" {
			saw_mine = true
			testing.expect(t, x.found_by_harness)
		}
		if x.global.id == "prompt:sharedfx:bundled" {
			saw_bundled = true
			testing.expect(t, !x.found_by_harness)
		}
	}
	testing.expect(t, saw_mine && saw_bundled)

	// 3. Bundled prompt shadowing works for both project-local and global native prompts without extra stat in catalog_launch.
	pi_dir := fmt.tprintf("%s/pi-int", e.root)
	old_pi := pi_integration_override
	pi_integration_override = pi_dir
	defer pi_integration_override = old_pi
	defer pi_integration_forget()
	testing.expect(t, tk_write(fmt.tprintf("%s/extensions.json", pi_dir), `{}`))
	testing.expect(t, tk_write(fmt.tprintf("%s/prompts/review.md", pi_dir), "bundled review\n"))
	testing.expect(t, tk_write(catalog_file_path(), w08_encode(Catalog_File{v = CATALOG_VERSION})))
	catalog_native_sources = true

	// Neither project nor global shadows review yet -> bundled copy active.
	testing.expect(t, !catalog_launch("pi", e.proj_dir).off["prompt:pi:review"])
	testing.expect(t, !catalog_launch("pi", proj_b).off["prompt:pi:review"])
	// Project-local shadow in e.proj_dir only.
	testing.expect(t, tk_write(fmt.tprintf("%s/.pi/prompts/review.md", e.proj_dir), "local review\n"))
	testing.expect(t, tk_write(fmt.tprintf("%s/.pi/prompts/custom.md", e.proj_dir), "non-bundled\n"))
	testing.expect(t, catalog_launch("pi", e.proj_dir).off["prompt:pi:review"])
	testing.expect(t, !catalog_launch("pi", e.proj_dir).off["prompt:pi:custom"])
	testing.expect(t, !catalog_launch("pi", proj_b).off["prompt:pi:review"])
	// Global shadow in ~/.pi/agent/prompts/review.md shadows bundled copy in proj_b too.
	testing.expect(t, tk_write(fmt.tprintf("%s/.pi/agent/prompts/review.md", home_dir), "global review\n"))
	testing.expect(t, catalog_launch("pi", proj_b).off["prompt:pi:review"])
}

// Exercise the adapter boundary with five different on-disk layouts. The files
// are inert fixtures: version detection must not need a working CLI or login.
@(test)
harness_adapter_methods :: proc(t: ^testing.T) {
	fx, alloc := cs_fixture_begin(t, "adapter-methods", with_fake_home = false)
	context.allocator = alloc
	home := fmt.tprintf("%s/home", fx.real_root)
	os.make_directory_all(home)
	tk_env(t, "HOME", home)
	login_env.children = nil
	for key in ([]string{"PI_CODING_AGENT_DIR", "CLAUDE_CONFIG_DIR", "CODEX_HOME", "COPILOT_HOME", "XDG_CONFIG_HOME"}) do tk_env_unset(t, key)
	agy_accounts_refresh()
	defer agy_accounts_refresh()

	cases := [Harness]struct {
		config, instruction, agent, sign_in: string,
		binary, folders, safe, bypass: string,
	} {
		.Pi      = {".pi/agent", "AGENTS.md", "agents/a.md", "auth.json", "pi/bin/pi", "/pi/bin:/home/.pi/agent/bin", "--offline", ""},
		.Claude  = {".claude", "CLAUDE.md", "agents/a.md", ".credentials.json", "claude/versions/2.3.4", "/home/.local/bin:/home/.claude/local", "--verbose", "--permission-mode=bypassPermissions"},
		.Codex   = {".codex", "AGENTS.override.md", "agents/a.toml", "auth.json", "Caskroom/codex/2.3.4/codex", "", "--strict-config", "--dangerously-bypass-approvals-and-sandbox"},
		.Agy     = {".gemini", "GEMINI.md", "config/agents/a.md", "antigravity-acp/acp_token.json", "bin/agy", "/home/.local/bin", "--sandbox", "--dangerously-skip-permissions"},
		.Copilot = {".copilot", "copilot-instructions.md", "agents/a.agent.md", "config.json", "Caskroom/copilot-cli/2.3.4/copilot", "/home/.local/bin", "--no-auto-update", "--yolo"},
	}
	testing.expect(t, tk_write(fmt.tprintf("%s/pi/package.json", home), `{"version":"2.3.4"}`))
	for c, h in cases {
		args := harness_with_defaults(h, nil, {flags = c.safe, model = "demo", thinking = "high"}, user = false)
		testing.expect_value(t, harness_args_check(h, args), "")
		_, model, thinking := harness_flag_summary(h, args)
		testing.expect(t, model == "demo" && thinking == "high" && flags_join(harness_options(h, args)) == c.safe)
		testing.expect_value(t, project_harness_warning(h, c.safe), "")
		testing.expect_value(t, project_harness_warning(h, c.bypass) != "", c.bypass != "")
		testing.expect_value(t, strings.join(harness_folders(h, "/home/", "/pi/"), ":", context.temp_allocator), c.folders)
		bin := fmt.tprintf("%s/%s", home, c.binary)
		testing.expect(t, tk_write(bin, "fixture"))
		if h == .Agy {
			_, stat := path_stat(bin)
			seen := fmt.tprintf(`{{"path":%q,"version":"2.3.4","size":%d,"mtime":%d}}`, bin, stat.size, stat.mtime/1_000_000_000)
			testing.expect(t, tk_write(fmt.tprintf("%s/agy-seen.json", agy_root()), seen))
		}
		testing.expectf(t, harness_version_of(h, bin) == "2.3.4", "%v: version from fixture", h)

		dir := fmt.tprintf("%s/%s", home, c.config)
		account := h == .Agy ? fmt.tprintf("%s/profiles/default", agy_root()) : dir
		testing.expect_value(t, harness_spec(h).accounts.default_home(), account)
		testing.expect(t, tk_write(fmt.tprintf("%s/%s", dir, c.instruction), "instructions"))
		// ~/.codex/agents is guarded state. Its project root is discoverable.
		agent_dir := h == .Codex ? fmt.tprintf("%s/.codex", fx.ir.proj_dir) : dir
		testing.expect(t, tk_write(fmt.tprintf("%s/%s", agent_dir, c.agent), "agent"))
		sign_in := fmt.tprintf("%s/%s", account, c.sign_in)
		testing.expect(t, tk_write(sign_in, "fixture"))
		_, st := path_stat(sign_in)
		snap := credential_snapshot()
		testing.expectf(t, credential_path_snap(sign_in, &snap) && fsio_cred_inode_match(st.dev, st.inode, snap.ids[:]), "%v: protect sign-in by path and inode", h)
		credential_snapshot_free(&snap)

		multi := h == .Claude || h == .Codex || h == .Agy
		testing.expect_value(t, harness_spec(h).accounts.supports_accounts, multi)
		if !multi do continue
		rows := claude_accounts(h)
		if !testing.expect(t, len(rows) > 0 && rows[0].dir == account) do continue
		resolved, err := claude_account_resolve(rows[0].label, h)
		testing.expect(t, err == "" && resolved == account && project_account_available(account, h))
		testing.expect(t, cs_has(claude_account_dirs(h), account))
		testing.expect_value(t, len(claude_account_env(account, h)), 0)
		testing.expect_value(t, len(claude_account_env("/other", h)), h == .Agy ? 0 : 2)
		testing.expect_value(t, harness_spec(h).accounts.holding_dir(sign_in, h) != "", h == .Agy)
	}
	instructions := customization_discover_native_instructions()
	agents := subagent_discover_custom_files()
	for h in Harness {
		found_instruction, found_agent := false, false
		for item in instructions do if item.harness == harness_id(h) do found_instruction = item.read_only == (h == .Copilot)
		for item in agents do if item.harness == harness_id(h) do found_agent = item.can_archive == (h != .Copilot)
		testing.expectf(t, found_instruction && found_agent, "%v: instruction %v, agent %v", h, found_instruction, found_agent)
		testing.expect_value(t, prompt_native_dir(harness_id(h), fx.ir.proj_dir) != "", h == .Pi || h == .Claude)
	}
}
