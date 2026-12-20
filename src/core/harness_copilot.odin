package core

import "core:fmt"
import "core:strings"

@(private = "package")
COPILOT_LIFECYCLE := Harness_Lifecycle {
	tools = {
		read = {"read", "ls"}, search = {"grep", "glob"}, edit = {"edit", "write"},
		execute = {"bash"}, web = {"web_search", "web_fetch"},
	},
	skill_root = "copilot-plugin", skill_ready = skills_copilot_plugin_ready, skill_projects = true,
	disk = {refusal = "a Copilot conversation is resumed from Deckhand's history, not disk scan"},
	guard_enter = true, silent_notice = COPILOT_HOOKS_SILENT, reload_bar = true,
	mode_of_args = copilot_launch_mode,
	export_subagent = subagent_render_copilot_agent_md,
	reload = &state.reload.copilot, reload_sources = copilot_sources,
	permission_default = nil, permission_notice = "Copilot tabs have no such default: give --allow-all or --yolo in Copilot default flags or as a tab's flag",
	started = copilot_launched,
	stage_subdir = "copilot-deckhand",
}

copilot_materialize :: proc(ctx: Launch_Ctx) -> (launch: Launch_Spec, why: string) {
	s, t, tab_id, ct, cwd, user := ctx.s, ctx.t, ctx.tab_id, ctx.ct, ctx.cwd, ctx.args
	bin := harness_path(.Copilot)
	if hook_env(.Copilot_Cmd) == "" {
		if why = copilot_start_path_why(bin); why != "" {
			term_note(t, why)
			return {}, why
		}
	}
	if v := copilot_version_of(bin); harness_version_below(v, COPILOT_MIN_VERSION) {
		hint := copilot_update_hint(bin)
		why = fmt.tprintf("Copilot CLI %s is older than %s: update it %s, then Restart the tab.", v, COPILOT_MIN_VERSION, hint)
		term_note(t, why)
		return {}, why
	}
	cli := harness_cli_path()
	plugin := copilot_plugin_dir()
	if e := copilot_args_check(user); e != "" {
		why = fmt.tprintf("Copilot can't start with this tab's flags: %s.", e)
		term_note(t, why)
		return {}, why
	}
	// Mint a UUID if the tab has no session id yet (exact resume via --session-id <uuid>).
	// Keep it local until copilot_args and term_start succeed so failures never mutate ct.session_id.
	sid := ct.session_id
	minted := false
	if sid == "" {
		sid = new_uuid()
		minted = true
	}
	tools := catalog_launch("copilot", cwd, s)
	extra_plugins := make([dynamic]string, 0, 3, context.temp_allocator)
	for d in skills_launch_dirs_for("copilot", cwd, tools = &tools, tab_id = tab_id) {
		append(&extra_plugins, d)
	}
	if agents_plugin := copilot_staged_agents_plugin_dir(tab_id, cwd, context.temp_allocator, &tools); agents_plugin != "" {
		append(&extra_plugins, agents_plugin)
	}
	args, awhy := copilot_args(cli, plugin, sid, user, extra_plugins[:])
	if awhy != "" {
		skills_assignment_forget(tab_id)
		subagent_staged_forget(.Copilot, tab_id)
		if minted do delete(sid)
		why = fmt.tprintf("Copilot can't start: %s.", awhy)
		term_note(t, why)
		return {}, why
	}
	argv := shell_script_argv(login_shell(), strings.concatenate({NOTES_DIR_SH, copilot_tab_cmd(bin)}, context.temp_allocator), "copilot") // the notes root again after the profile (folders.odin)
	append(&argv, ..args)
	env := make([dynamic]string, context.temp_allocator)
	append(&env, ..pi_extra_env(socket_claude_env(tab_id, cli)))
	append(&env, fmt.tprintf("DECKHAND_COPILOT_SESSION=%s", sid))
	return {argv = argv[:], env = env_with_legacy(env[:]), tools = tools, applied = true, minted = minted ? sid : ""}, ""
}

copilot_launched :: proc(ctx: Launch_Ctx, launch: ^Launch_Spec) {
	s := ctx.s
	if s != nil && s.agent == .Claude && s.pi_session_id == "" && (len(s.tabs) == 0 || s.tabs[0].id == ctx.tab_id) {
		s.pi_session_id = strings.clone(ctx.ct.session_id)
	}
}

copilot_launch_mode :: proc(args: []string) -> string {
	for a in args {
		if a == "--allow-all" || a == "--yolo" do return "bypassPermissions"
	}
	return ""
}
