package core

import "core:encoding/json"
import "core:fmt"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:unicode"
import jg "../jsonguard"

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
	managed_flags: []string
	if tools.managed_only {
		managed_flags = copilot_managed_only_args(copilot_home())
	}
	args, awhy := copilot_args(cli, plugin, sid, user, extra_plugins[:], managed_flags)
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

@(private = "file")
copilot_mcp_name_ok :: proc(name: string) -> bool {
	if len(name) == 0 || len(name) > 128 || name[0] == '-' do return false
	for ch in transmute([]u8)name {
		if ch <= 0x20 || ch == 0x7f || ch == '=' do return false
	}
	for r in name {
		if unicode.is_white_space(r) || (r >= 0x80 && r <= 0x9f) do return false
	}
	return true
}

// Extracts only safe, sorted, unique MCP server names from Copilot's mcp-config.json
// (excluding Deckhand's own "deckhand" server). Never retains commands, URLs, headers or env values.
copilot_mcp_server_names :: proc(raw: string, allocator := context.temp_allocator) -> []string {
	v, err := jg.parse_string(raw, allocator = context.temp_allocator)
	if err != nil do return nil
	root, ok := v.(json.Object)
	if !ok do return nil
	servers, sok := root["mcpServers"].(json.Object)
	if !sok do return nil
	out := make([dynamic]string, allocator)
	seen := make(map[string]bool, context.temp_allocator)
	for name in servers {
		if name == "deckhand" || !copilot_mcp_name_ok(name) || seen[name] do continue
		seen[name] = true
		append(&out, allocator == context.temp_allocator ? name : strings.clone(name, allocator))
	}
	slice.sort(out[:])
	return out[:]
}

// Per-run isolation flags for Copilot CLI when "Only what Deckhand assigns" is active.
// Leaves COPILOT_HOME intact (preserving session-state/ and session-store.db), disables
// built-in MCPs and disables user servers listed in <dir>/mcp-config.json (reading only server names).
copilot_managed_only_args :: proc(dir: string) -> []string {
	out := make([dynamic]string, context.temp_allocator)
	append(&out, "--disable-builtin-mcps")
	if dir != "" {
		path, _ := filepath.join({dir, "mcp-config.json"}, context.temp_allocator)
		// mcp-config.json is denied by copilot_credential to editor/Files/uploads/agents;
		// here we read it bounded with O_NOFOLLOW strictly to extract server keys (never values).
		if r := fsio_read(path, {max_bytes = 1 << 20, nofollow = true, allow_cut = false, refuse_agy = true}); r.err == .None && r.text != "" {
			for name in copilot_mcp_server_names(r.text) {
				append(&out, fmt.tprintf("--disable-mcp-server=%s", name))
			}
		}
	}
	return out[:]
}
