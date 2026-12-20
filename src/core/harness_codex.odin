package core

import "core:fmt"
import "core:strings"

@(private = "package")
CODEX_LIFECYCLE := Harness_Lifecycle {
	tools = {
		read = {"read"}, search = {"search"}, edit = {"edit", "write"},
		execute = {"shell"}, web = {"web_search"},
	},
	skill_root = "codex", skill_ready = skills_dir_has_exported_skills,
	disk = {sessions = codex_sessions_dir, files = codex_disk_files, first_line = codex_first_line, resume = codex_disk_resume},
	guard_enter = true, silent_notice = CODEX_HOOKS_SILENT, reload_bar = true,
	mode_of_args = codex_launch_mode,
	export_subagent = subagent_render_codex_agent_toml,
	reload = &state.reload.codex, reload_sources = codex_sources,
	permission_default = &state.settings.codex_full_access, permission_notice = CODEX_FULL_ACCESS_CONFIRM,
	started = codex_launched,
	stage_subdir = "codex-deckhand",
}

codex_materialize :: proc(ctx: Launch_Ctx) -> (launch: Launch_Spec, why: string) {
	s, t, tab_id, ct, cwd, user := ctx.s, ctx.t, ctx.tab_id, ctx.ct, ctx.cwd, ctx.args
	// the codex this start runs, decided once: its version is checked and the tab is told its
	// folder (codex_tab_cmd), so the tab never starts another copy than the one checked
	bin := harness_path(.Codex) // by stat, else what the login shell named
	if hook_env(.Codex_Cmd) == "" {
		if why = codex_start_path_why(bin); why != "" {
			term_note(t, why)
			return {}, why
		}
	}
	codex_plain_forget(tab_id)
	plain := ""
	codex_ver := codex_version_of(bin)
	if harness_version_below(codex_ver, CODEX_MIN_VERSION) {
		hint := codex_update_hint(bin)
		if harness_version_below(codex_ver, CODEX_PLAIN_MIN_VERSION) { 	// no --no-daemon: not at all
			term_note(t, codex_old_text(codex_ver, hint))
			return {}, fmt.tprintf("Codex %s is older than %s: update it %s", codex_ver, CODEX_PLAIN_MIN_VERSION, hint) // the refusal: short (a hub cuts it)
		}
		plain = codex_ver // no OSC 7501: a plain tab
	}
	// its account (claude_accounts.odin): only a configured one starts
	if ct.account != "" && !claude_account_known(ct.account, harness = .Codex) {
		why = fmt.tprintf("This Codex tab's account (%s) is no longer in Settings → Codex accounts: add it again, then Restart.", path_tilde(ct.account))
		term_note(t, why)
		return {}, why
	}
	cli := harness_cli_path()
	if e := codex_args_check(user); e != "" { // a saved tab or entry: checked again at every start
		why = fmt.tprintf("Codex can't start with this tab's flags: %s.", e)
		term_note(t, why)
		return {}, why
	}
	tools := catalog_launch("codex", cwd, s)
	args: []string
	awhy: string
	if plain != "" {
		args, awhy = codex_plain_args(cwd, ct.session_id, user)
	} else {
		agent_overrides: []string
		if codex_agents_allowed(codex_ver, user) {
			agent_overrides, _ = codex_staged_agent_overrides(tab_id, cwd, context.temp_allocator, &tools)
		}
		args, awhy = codex_args(cli, cwd, ct.session_id, user, agent_overrides)
	}
	if awhy != "" {
		subagent_staged_forget(.Codex, tab_id)
		why = fmt.tprintf("Codex can't start: %s.", awhy)
		term_note(t, why)
		return {}, why
	}
	cmd := strings.concatenate({CODEX_ACCOUNT_SH, NOTES_DIR_SH, codex_tab_cmd(bin)}, context.temp_allocator) // the account and the notes root again after the login profile
	argv := shell_script_argv(login_shell(), cmd, "codex")
	append(&argv, ..args)
	env := make([dynamic]string, context.temp_allocator)
	// a plain tab gets no token: nothing of it may reach Deckhand (no hooks, no MCP server)
	if plain == "" do append(&env, ..pi_extra_env(socket_claude_env(tab_id, cli)))
	else {
		socket_forget_tab(tab_id) // a token of an earlier run of this tab dies too
		append(&env, ..pi_extra_env({}))
	}
	append(&env, ..claude_account_env(ct.account, harness = .Codex)) // its account: CODEX_HOME (none for the default)
	start: Held_Start
	if plain != "" do start.plain, _ = version_triple(plain) // and adopted plain again (holder_adopt)
	return {argv = argv[:], env = env_with_legacy(env[:]), tools = tools, applied = plain == "", held = start, plain = plain}, ""
}

codex_launched :: proc(ctx: Launch_Ctx, launch: ^Launch_Spec) {
	codex_login_check(ctx.ct.account)
	if launch.plain != "" do codex_plain_set(ctx.tab_id, launch.plain)
}

codex_launch_mode :: proc(args: []string) -> string {
	// the strongest, whatever the order: bypass, full access, never asks, approves for you
	rank := 0
	for c in codex_access_choices(args) {
		r := 0
		switch c.what {
		case "bypass":                          r = 4
		case "sandbox", "sandbox_mode":         if c.value == "danger-full-access" do r = 3
		case "approval", "approval_policy":     if c.value == "never" do r = 2
		case "approve-for-me":                  r = 1
		}
		rank = max(rank, r)
	}
	switch rank {
	case 4: return CODEX_MODE_BYPASS
	case 3: return CODEX_MODE_FULL_ACCESS
	case 2: return CODEX_MODE_NEVER_ASKS
	case 1: return CODEX_MODE_APPROVES
	}
	return ""
}
