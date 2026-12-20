package core

import "core:fmt"
import "core:strings"

@(private = "package")
CLAUDE_LIFECYCLE := Harness_Lifecycle {
	tools = {
		read = {"Read"}, search = {"Grep", "Glob"}, edit = {"Edit", "Write", "NotebookEdit"},
		execute = {"Bash"}, web = {"WebSearch", "WebFetch"},
	},
	skill_root = "claude-plugin", skill_ready = skills_claude_plugin_ready, skill_projects = true,
	disk = {resume = claude_transcript_resume},
	reload_bar = true, update_bar = true,
	mode_of_args = claude_launch_mode,
	export_subagent = subagent_render_claude_entry_md,
	reload = &state.reload.claude, reload_sources = claude_sources,
	permission_default = &state.settings.claude_skip_permissions, permission_notice = CLAUDE_SKIP_CONFIRM,
	stage_subdir = "claude-deckhand",
}

claude_materialize :: proc(ctx: Launch_Ctx) -> (launch: Launch_Spec, why: string) {
	s, t, tab_id, ct, cwd, args := ctx.s, ctx.t, ctx.tab_id, ctx.ct, ctx.cwd, ctx.args
	plugin := claude_plugin_dir()
	if plugin == "" {
		why = "Deckhand's Claude Code plugin is missing from this build (integrations/claude-code): rebuild Deckhand."
		term_note(t, why)
		return {}, why
	}
	tools := catalog_launch("claude", cwd, s)
	staged_plugin := claude_staged_plugin_dir(plugin, tab_id, context.temp_allocator, cwd, &tools)
	if staged_plugin == "" do staged_plugin = plugin
	cli := harness_cli_path()
	// its account (claude_accounts.odin): only a configured one starts
	if ct.account != "" && !claude_account_known(ct.account, .Claude) {
		why = fmt.tprintf("This Claude tab's account (%s) is no longer in Settings → Claude accounts: add it again, then Restart.", path_tilde(ct.account))
		term_note(t, why)
		return {}, why
	}
	// the claude found now (harness_path, as the version bar reads it) is the one the tab starts;
	// the account and the notes root again after the login profile
	cmd := strings.concatenate({CLAUDE_ACCOUNT_SH, NOTES_DIR_SH, claude_tab_cmd(harness_path(.Claude))}, context.temp_allocator)
	fallback := ""
	argv := shell_script_argv(login_shell(), cmd, "claude") // fish and co.: /bin/sh (commands.odin)
	append(&argv, "--plugin-dir", staged_plugin)
	for sdir in skills_launch_dirs_for("claude", cwd, tools = &tools, tab_id = tab_id) {
		append(&argv, "--plugin-dir", sdir)
	}
	if agents_json := claude_agents_arg_for_launch(args, cwd, context.temp_allocator, &tools); agents_json != "" {
		append(&argv, "--agents", agents_json)
	}
	if tools.managed_only {
		if iso := claude_managed_only_args(args); len(iso) > 0 {
			combined := make([dynamic]string, 0, len(iso) + len(args), context.temp_allocator)
			append(&combined, ..iso)
			append(&combined, ..args)
			args = combined[:]
		}
	}
	// Deckhand's status line (usage_claude.odin): --settings naming `deckhand statusline` here, or
	// merged into the user's own --settings; never saved into the tab's flags
	{
		dir := claude_account_dir(ct.account, .Claude)
		insert, wrapped, wrap := usage_claude_inject(args, cli, dir, cwd)
		append(&argv, ..insert)
		sources, _ := usage_claude_sources(args)
		usage_claude_tab_started(tab_id, dir, cwd, wrap, sources)
		fallback = usage_claude_fallback_env(dir, cwd, sources, wrap) // its own status line when Deckhand does not answer
		args = wrapped
	}
	if ct.session_id != "" {
		// a transcript found on disk resumes by its path while it is still that conversation's file
		// under its account's projects/ (claude_disk.odin); else by id
		rp := ct.resume_path != "" ? claude_transcript_ok(ct.resume_path) : ""
		if rp != "" && strings.has_suffix(rp, strings.concatenate({"/", ct.session_id, ".jsonl"}, context.temp_allocator)) && path_kind(rp) == .File do append(&argv, "--resume", rp)
		else do append(&argv, "--resume", ct.session_id)
	}
	append(&argv, ..args)
	env := make([dynamic]string, context.temp_allocator)
	append(&env, ..pi_extra_env(socket_claude_env(tab_id, cli))) // + PI_KIT_NOTES_DIR, as pi tabs get it (folders.odin)
	append(&env, ..claude_account_env(ct.account, .Claude)) // its account: CLAUDE_CONFIG_DIR (none for the default)
	if tools.managed_only do append(&env, "ENABLE_CLAUDEAI_MCP_SERVERS=false")
	if fallback != "" do append(&env, fallback)
	claude_shots_tidy()
	// every DECKHAND_ name with its PI_DESK_ twin (env_names.odin)
	return {argv = argv[:], env = env_with_legacy(env[:]), tools = tools, applied = true}, ""
}

claude_launch_mode :: proc(args: []string) -> string {
	mode := ""
	for a, i in args {
		if a == "--dangerously-skip-permissions" do return "bypassPermissions"
		v := ""
		if a == "--permission-mode" do v = i + 1 < len(args) ? args[i + 1] : ""
		else if strings.has_prefix(a, "--permission-mode=") do v = a[len("--permission-mode="):]
		else do continue
		if w := claude_mode_word(v); w != "" do mode = w
	}
	return mode == "default" ? "" : mode
}

// Per-run isolation flags for Claude Code when "Only what Deckhand assigns" is active:
// omits user setting sources unless the user explicitly passed --setting-sources, and adds
// --strict-mcp-config --mcp-config '{"mcpServers":{}}' unless enterprise managed-mcp.json
// exists (where Claude Code exits at startup) or the user explicitly passed MCP flags.
claude_managed_only_args :: proc(user_args: []string) -> []string {
	has_flag :: proc(args: []string, name: string) -> bool {
		prefix := strings.concatenate({name, "="}, context.temp_allocator)
		for a in args do if a == name || strings.has_prefix(a, prefix) do return true
		return false
	}
	out := make([dynamic]string, 0, 5, context.temp_allocator)
	if !has_flag(user_args, "--setting-sources") {
		append(&out, "--setting-sources", "project,local")
	}
	if !claude_managed_mcp_exists() && !has_flag(user_args, "--strict-mcp-config") && !has_flag(user_args, "--mcp-config") {
		append(&out, "--strict-mcp-config", "--mcp-config", `{"mcpServers":{}}`)
	}
	return out[:]
}
