package core

import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"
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

@(test)
harness_adapters_managed_only_materialization :: proc(t: ^testing.T) {
	fx, alloc := cs_fixture_begin(t, "managed-only-mat", with_fake_home = false)
	context.allocator = alloc
	home := fmt.tprintf("%s/home", fx.real_root)
	os.make_directory_all(home)
	tk_env(t, "HOME", home)
	login_env.children = nil
	for key in ([]string{"PI_CODING_AGENT_DIR", "CLAUDE_CONFIG_DIR", "CODEX_HOME", "COPILOT_HOME", "XDG_CONFIG_HOME"}) do tk_env_unset(t, key)
	w08_reset(fx.ir.data_root)
	catalog_skill_source = false
	catalog_native_sources = false
	defer {
		catalog_skill_source = true
		catalog_native_sources = true
		w08_reset()
		agy_accounts_refresh()
	}

	// Setup fake CLIs / plugins so all 5 materializers succeed cleanly with zero subprocess spawns.
	fake_cli := fmt.tprintf("%s/bin/deckhand-cli", fx.real_root)
	claude_plugin := fmt.tprintf("%s/claude-plugin", fx.real_root)
	copilot_plugin := fmt.tprintf("%s/copilot-plugin", fx.real_root)
	pi_int := fmt.tprintf("%s/pi-int", fx.real_root)
	testing.expect(t, tk_write(fake_cli, "#!/bin/sh\nexit 0\n"))
	testing.expect(t, tk_write(fmt.tprintf("%s/.claude-plugin/plugin.json", claude_plugin), `{"name":"deckhand"}`))
	testing.expect(t, tk_write(fmt.tprintf("%s/plugin.json", copilot_plugin), `{"name":"deckhand"}`))
	testing.expect(t, tk_write(fmt.tprintf("%s/extensions.json", pi_int), `{"extensions":[{"name":"bridge","required":true}]}`))
	testing.expect(t, tk_write(fmt.tprintf("%s/extensions/bridge/index.ts", pi_int), "// fixture\n"))
	testing.expect(t, tk_write(fmt.tprintf("%s/skills/deckhand-desk/SKILL.md", pi_int), "---\nname: deckhand-desk\n---\n"))

	old_cli := harness_cli_override
	harness_cli_override = fake_cli
	defer harness_cli_override = old_cli
	tk_env(t, "DECKHAND_CLAUDE_PLUGIN", claude_plugin)
	tk_env(t, "DECKHAND_COPILOT_PLUGIN", copilot_plugin)
	tk_env(t, "DECKHAND_CMD", "true")
	tk_env(t, "DECKHAND_CLAUDE_CMD", "true")
	tk_env(t, "DECKHAND_CODEX_CMD", "true")
	tk_env(t, "DECKHAND_COPILOT_CMD", "true")
	tk_env(t, "DECKHAND_AGY_CMD", "true")
	old_pi := pi_integration_override
	pi_integration_override = pi_int
	defer {
		pi_integration_override = old_pi
		pi_integration_forget()
	}

	// Seed Codex config.toml and Copilot mcp-config.json user servers.
	COPILOT_SECRET_CANARY :: "copilot-mcp-secret-canary-42"
	testing.expect(t, tk_write(fmt.tprintf("%s/.codex/config.toml", home), "[mcp_servers.alpha]\ncommand = \"a\"\n\n[mcp_servers.beta]\ncommand = \"b\"\n\n[mcp_servers.deckhand]\ncommand = \"d\"\n\n[mcp_servers.\"bad.id\"]\ncommand = \"x\"\n"))
	copilot_cfg_path := fmt.tprintf("%s/.copilot/mcp-config.json", home)
	copilot_cfg_json := fmt.tprintf(
		`{{"mcpServers":{{"zeta":{{"command":"z","env":{{"API_KEY":%q}}}},"alpha":{{"command":"a"}},"deckhand":{{"command":"d"}},"-bad":{{"command":"x"}},"-x":{{"command":"x"}},"bad name":{{"command":"x"}}," --foo":{{"command":"x"}},"a\tb":{{"command":"x"}},"a\nb":{{"command":"x"}}}}}}`,
		COPILOT_SECRET_CANARY,
	)
	testing.expect(t, tk_write(copilot_cfg_path, copilot_cfg_json))

	// Seed Antigravity managed default profile with a ~/.gemini symlink + a real file, plus an inPlace user folder.
	agy_accounts_refresh()
	user_gemini := fmt.tprintf("%s/.gemini", home)
	testing.expect(t, tk_write(fmt.tprintf("%s/AGENTS.md", user_gemini), "# user agents\n"))
	testing.expect(t, tk_write(fmt.tprintf("%s/config/skills/one/SKILL.md", user_gemini), "one\n"))
	agy_def := agy_default_profile()
	os.make_directory_all(fmt.tprintf("%s/config", agy_def))
	testing.expect(t, tk_write(fmt.tprintf("%s/GEMINI.md", agy_def), "# real profile file\n"))
	_ = posix.symlink(strings.clone_to_cstring(fmt.tprintf("%s/AGENTS.md", user_gemini), context.temp_allocator), strings.clone_to_cstring(fmt.tprintf("%s/AGENTS.md", agy_def), context.temp_allocator))
	_ = posix.symlink(strings.clone_to_cstring(fmt.tprintf("%s/config/skills", user_gemini), context.temp_allocator), strings.clone_to_cstring(fmt.tprintf("%s/config/skills", agy_def), context.temp_allocator))

	has_arg :: proc(args: []string, want: string) -> bool {
		for a in args do if a == want do return true
		return false
	}
	has_pair :: proc(args: []string, k, v: string) -> bool {
		for i := 0; i + 1 < len(args); i += 1 do if args[i] == k && args[i + 1] == v do return true
		return false
	}
	has_env :: proc(env: []string, want: string) -> bool {
		for e in env do if e == want do return true
		return false
	}

	proj := fx.ir.proj_dir
	ui := Caller{kind = .UI}
	sess := Open_Session{id = 1, project_id = 42, cwd = proj}
	term: Term
	tab := Tab{id = 101}
	ct := Agent_Tab{}

	// --- Phase A: managed_only = false (default) -> zero isolation flags or env ---
	{
		pi_ctx := Pi_Launch_Ctx{tab = &tab, pi_session_id = "s1", project_id = 42}
		sp, why := pi_materialize({s = &sess, t = &term, tab_id = 101, cwd = proj, pi = &pi_ctx})
		testing.expect_value(t, why, "")
		testing.expect(t, !sp.tools.managed_only)
		testing.expect(t, !has_arg(sp.argv, "--no-skills") && !has_arg(sp.argv, "--no-prompt-templates") && !has_arg(sp.argv, "--no-mcp") && !has_arg(sp.argv, "--no-extensions"))
		testing.expect(t, !has_env(sp.env, "DECKHAND_AGY_MANAGED_ONLY=1"))
	}
	{
		sp, why := claude_materialize({s = &sess, t = &term, tab_id = 102, ct = &ct, cwd = proj})
		testing.expect_value(t, why, "")
		testing.expect(t, !has_arg(sp.argv, "--setting-sources") && !has_arg(sp.argv, "--strict-mcp-config") && !has_arg(sp.argv, "--mcp-config"))
		testing.expect(t, !has_env(sp.env, "ENABLE_CLAUDEAI_MCP_SERVERS=false"))
	}
	{
		sp, why := codex_materialize({s = &sess, t = &term, tab_id = 103, ct = &ct, cwd = proj})
		testing.expect_value(t, why, "")
		testing.expect(t, !has_arg(sp.argv, "skills.bundled.enabled=false") && !has_arg(sp.argv, "mcp_servers.alpha.enabled=false"))
	}
	{
		sp, why := copilot_materialize({s = &sess, t = &term, tab_id = 104, ct = &ct, cwd = proj})
		testing.expect_value(t, why, "")
		testing.expect(t, !has_arg(sp.argv, "--disable-builtin-mcps") && !has_arg(sp.argv, "--disable-mcp-server=alpha"))
	}
	{
		sp, why := agy_materialize({s = &sess, t = &term, tab_id = 105, ct = &ct, cwd = proj})
		testing.expect_value(t, why, "")
		testing.expect(t, !has_env(sp.env, "DECKHAND_AGY_MANAGED_ONLY=1"))
		testing.expect(t, memory_is_symlink_path(fmt.tprintf("%s/AGENTS.md", agy_def)), "default off keeps ~/.gemini symlink")
	}

	// --- Phase B: project 42 managed_only = "on" (library default still off) ---
	testing.expect(t, run_command(Catalog_Set_Policy{project_id = 42, managed_only = "on"}, ui).ok)

	// 1. pi: passes --no-skills --no-prompt-templates --no-mcp (never --no-extensions); Atlas unaffected; no DECKHAND_AGY_MANAGED_ONLY while library default is off.
	{
		pi_ctx := Pi_Launch_Ctx{tab = &tab, pi_session_id = "s1", project_id = 42}
		sp, why := pi_materialize({s = &sess, t = &term, tab_id = 101, cwd = proj, pi = &pi_ctx})
		testing.expect_value(t, why, "")
		testing.expect(t, sp.tools.managed_only && !sp.tools.managed_only_default)
		testing.expect(t, has_arg(sp.argv, "--no-skills") && has_arg(sp.argv, "--no-prompt-templates") && has_arg(sp.argv, "--no-mcp"))
		testing.expect(t, !has_arg(sp.argv, "--no-extensions") && !has_arg(sp.argv, "-ne"))
		testing.expect(t, !has_env(sp.env, "DECKHAND_AGY_MANAGED_ONLY=1"))

		// Atlas stays unaffected.
		atlas_ctx := Pi_Launch_Ctx{tab = &tab, pi_session_id = "atlas", project_id = 42, atlas = true}
		sa, awhy := pi_materialize({s = &sess, t = &term, tab_id = 101, cwd = proj, pi = &atlas_ctx})
		testing.expect_value(t, awhy, "")
		testing.expect(t, !has_arg(sa.argv, "--no-skills") && !has_arg(sa.argv, "--no-prompt-templates") && !has_arg(sa.argv, "--no-mcp"))
	}

	// 2. Claude Code: --setting-sources project,local + --strict-mcp-config + --mcp-config + ENABLE_CLAUDEAI_MCP_SERVERS=false;
	//    managed-mcp.json guard skips strict MCP flags; explicit user flags preserved.
	{
		missing_mmcp := fmt.tprintf("%s/no-managed-mcp.json", fx.real_root)
		claude_managed_mcp_override = missing_mmcp
		defer { claude_managed_mcp_override = "" }

		sp, why := claude_materialize({s = &sess, t = &term, tab_id = 102, ct = &ct, cwd = proj})
		testing.expect_value(t, why, "")
		testing.expect(t, has_pair(sp.argv, "--setting-sources", "project,local"))
		testing.expect(t, has_arg(sp.argv, "--strict-mcp-config") && has_pair(sp.argv, "--mcp-config", `{"mcpServers":{}}`))
		testing.expect(t, has_env(sp.env, "ENABLE_CLAUDEAI_MCP_SERVERS=false"))

		// Enterprise managed-mcp.json present -> omit --strict-mcp-config and --mcp-config.
		present_mmcp := fmt.tprintf("%s/managed-mcp.json", fx.real_root)
		testing.expect(t, tk_write(present_mmcp, `{"mcpServers":{}}`))
		claude_managed_mcp_override = present_mmcp
		sp_ent, why_ent := claude_materialize({s = &sess, t = &term, tab_id = 102, ct = &ct, cwd = proj})
		testing.expect_value(t, why_ent, "")
		testing.expect(t, has_pair(sp_ent.argv, "--setting-sources", "project,local"))
		testing.expect(t, !has_arg(sp_ent.argv, "--strict-mcp-config") && !has_arg(sp_ent.argv, "--mcp-config"))
		testing.expect(t, has_env(sp_ent.env, "ENABLE_CLAUDEAI_MCP_SERVERS=false"))

		// Explicit user --setting-sources and --mcp-config are preserved without overriding.
		claude_managed_mcp_override = missing_mmcp
		sp_usr, why_usr := claude_materialize({s = &sess, t = &term, tab_id = 102, ct = &ct, cwd = proj, args = {"--setting-sources", "user", "--mcp-config", "/tmp/u.json"}})
		testing.expect_value(t, why_usr, "")
		testing.expect(t, !has_pair(sp_usr.argv, "--setting-sources", "project,local") && has_pair(sp_usr.argv, "--setting-sources", "user"))
		testing.expect(t, !has_arg(sp_usr.argv, "--strict-mcp-config") && has_pair(sp_usr.argv, "--mcp-config", "/tmp/u.json"))
	}

	// 3. Codex: -c skills.bundled.enabled=false + per-server -c mcp_servers.<id>.enabled=false, skipping deckhand, bad ids, and user overrides.
	{
		sp, why := codex_materialize({s = &sess, t = &term, tab_id = 103, ct = &ct, cwd = proj})
		testing.expect_value(t, why, "")
		testing.expect(t, has_pair(sp.argv, "-c", "skills.bundled.enabled=false"))
		testing.expect(t, has_pair(sp.argv, "-c", "mcp_servers.alpha.enabled=false"))
		testing.expect(t, has_pair(sp.argv, "-c", "mcp_servers.beta.enabled=false"))
		testing.expect(t, !has_pair(sp.argv, "-c", "mcp_servers.deckhand.enabled=false"))
		for a in sp.argv do testing.expect(t, !strings.contains(a, "bad.id"), "invalid dotted id skipped")
		for e in sp.env do testing.expect(t, !strings.has_prefix(e, "CODEX_HOME="), "CODEX_HOME not swapped")

		// User explicit -c flags are never overridden.
		sp_u, why_u := codex_materialize({s = &sess, t = &term, tab_id = 103, ct = &ct, cwd = proj, args = {"-c", "skills.bundled.enabled=true", "-c", "mcp_servers.alpha.enabled=true"}})
		testing.expect_value(t, why_u, "")
		testing.expect(t, !has_pair(sp_u.argv, "-c", "skills.bundled.enabled=false"))
		testing.expect(t, !has_pair(sp_u.argv, "-c", "mcp_servers.alpha.enabled=false"))
		testing.expect(t, has_pair(sp_u.argv, "-c", "mcp_servers.beta.enabled=false"))

		// Plain Codex tabs (0.157.0..0.162.x) also receive managed-only overrides and honor explicit user -c flags.
		plain_bin := fmt.tprintf("%s/Caskroom/codex/0.160.0/codex", fx.real_root)
		testing.expect(t, tk_write(plain_bin, "#!/bin/sh\n"))
		prev_cbin, had_cbin := os.lookup_env("DECKHAND_CODEX_BIN", context.temp_allocator)
		os.set_env("DECKHAND_CODEX_BIN", plain_bin)
		defer {
			if had_cbin do os.set_env("DECKHAND_CODEX_BIN", prev_cbin)
			else do os.unset_env("DECKHAND_CODEX_BIN")
		}
		sp_p, why_p := codex_materialize({s = &sess, t = &term, tab_id = 103, ct = &ct, cwd = proj})
		testing.expect_value(t, why_p, "")
		testing.expect_value(t, sp_p.plain, "0.160.0")
		testing.expect(t, has_pair(sp_p.argv, "-c", "skills.bundled.enabled=false"))
		testing.expect(t, has_pair(sp_p.argv, "-c", "mcp_servers.alpha.enabled=false"))
		testing.expect(t, has_pair(sp_p.argv, "-c", "mcp_servers.beta.enabled=false"))
		testing.expect(t, !has_pair(sp_p.argv, "-c", "mcp_servers.deckhand.enabled=false"))
		sp_pu, why_pu := codex_materialize({s = &sess, t = &term, tab_id = 103, ct = &ct, cwd = proj, args = {"-c", "skills.bundled.enabled=true", "-c", "mcp_servers.alpha.enabled=true"}})
		testing.expect_value(t, why_pu, "")
		testing.expect_value(t, sp_pu.plain, "0.160.0")
		testing.expect(t, !has_pair(sp_pu.argv, "-c", "skills.bundled.enabled=false"))
		testing.expect(t, !has_pair(sp_pu.argv, "-c", "mcp_servers.alpha.enabled=false"))
		testing.expect(t, has_pair(sp_pu.argv, "-c", "mcp_servers.beta.enabled=false"))
	}

	// 4. Copilot: --disable-builtin-mcps + --disable-mcp-server=<name>, skipping deckhand/unsafe names, zero secret leak, COPILOT_HOME intact.
	{
		// Prove the seeded fixture actually contains the canary string before asserting argv/env omit it.
		cfg_raw, cfg_err := os.read_entire_file(copilot_cfg_path, context.temp_allocator)
		testing.expect(t, cfg_err == nil && strings.contains(string(cfg_raw), COPILOT_SECRET_CANARY), "fixture must contain secret canary")
		sp, why := copilot_materialize({s = &sess, t = &term, tab_id = 104, ct = &ct, cwd = proj})
		testing.expect_value(t, why, "")
		testing.expect(t, has_arg(sp.argv, "--disable-builtin-mcps"))
		testing.expect(t, has_arg(sp.argv, "--disable-mcp-server=alpha"))
		testing.expect(t, has_arg(sp.argv, "--disable-mcp-server=zeta"))
		for rejected in ([]string{"deckhand", "-bad", "-x", "bad name", " --foo", "a\tb", "a\nb"}) {
			testing.expectf(t, !has_arg(sp.argv, fmt.tprintf("--disable-mcp-server=%s", rejected)), "rejected copilot server name %q must not appear", rejected)
		}
		for a in sp.argv do testing.expect(t, !strings.contains(a, COPILOT_SECRET_CANARY), "no secret in argv")
		for e in sp.env do testing.expect(t, !strings.has_prefix(e, "COPILOT_HOME=") && !strings.contains(e, COPILOT_SECRET_CANARY), "COPILOT_HOME not swapped & no secret in env")
	}

	// 5. Antigravity: follows library default only (global_only), unlinks ~/.gemini symlinks on managed profiles, never touches real files or ~/.gemini.
	{
		// Library default is still off -> Antigravity stays off even though project 42 is on.
		sp_off, why_off := agy_materialize({s = &sess, t = &term, tab_id = 105, ct = &ct, cwd = proj})
		testing.expect_value(t, why_off, "")
		testing.expect(t, !sp_off.tools.managed_only && !has_env(sp_off.env, "DECKHAND_AGY_MANAGED_ONLY=1"))
		testing.expect(t, memory_is_symlink_path(fmt.tprintf("%s/AGENTS.md", agy_def)))

		// Turn library default ON -> Antigravity & pi get DECKHAND_AGY_MANAGED_ONLY=1, managed profile ~/.gemini symlinks unlinked, real files preserved.
		testing.expect(t, run_command(Catalog_Set_Policy{project_id = 0, managed_only = "on"}, ui).ok)
		sp_on, why_on := agy_materialize({s = &sess, t = &term, tab_id = 105, ct = &ct, cwd = proj})
		testing.expect_value(t, why_on, "")
		testing.expect(t, sp_on.tools.managed_only && has_env(sp_on.env, "DECKHAND_AGY_MANAGED_ONLY=1"))
		testing.expect(t, !os.exists(fmt.tprintf("%s/AGENTS.md", agy_def)), "managed profile ~/.gemini/AGENTS.md symlink unlinked")
		testing.expect(t, !os.exists(fmt.tprintf("%s/config/skills", agy_def)), "managed profile ~/.gemini/config/skills symlink unlinked")
		testing.expect(t, os.is_file(fmt.tprintf("%s/GEMINI.md", agy_def)), "real file inside profile preserved")
		testing.expect(t, os.is_file(fmt.tprintf("%s/AGENTS.md", user_gemini)), "user ~/.gemini untouched")

		// Calling agy_unlink_user_config directly on ~/.gemini (outside agy_profiles_root) is a strict no-op.
		agy_unlink_user_config(user_gemini)
		testing.expect(t, os.is_file(fmt.tprintf("%s/AGENTS.md", user_gemini)))

		// pi tab now also carries DECKHAND_AGY_MANAGED_ONLY=1 for its ACP provider (non-Atlas only).
		pi_ctx := Pi_Launch_Ctx{tab = &tab, pi_session_id = "s1", project_id = 42}
		sp_pi, why_pi := pi_materialize({s = &sess, t = &term, tab_id = 101, cwd = proj, pi = &pi_ctx})
		testing.expect_value(t, why_pi, "")
		testing.expect(t, has_env(sp_pi.env, "DECKHAND_AGY_MANAGED_ONLY=1"))
	}
	_ = filepath.base(proj)
}
