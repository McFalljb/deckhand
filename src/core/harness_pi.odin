package core

import "core:fmt"
import "core:slice"
import "core:strings"

@(private = "package")
PI_LIFECYCLE := Harness_Lifecycle {
	tools = {
		read = {"read", "ls"}, search = {"grep", "find"}, edit = {"edit", "write"},
		execute = {"bash"}, web = {"web_search", "source_check", "fetch_content", "get_search_content"},
	},
	skill_root = "pi", skill_ready = skills_dir_has_exported_skills, skill_projects = true,
}

Pi_Launch_Ctx :: struct {
	tab: ^Tab,
	pi_session_id, path, session_dir, fork: string,
	env: []string,
	atlas, defaults, restarting, no_fallback: bool,
	expect_dev, expect_ino, project_id: u64,
}

pi_materialize :: proc(ctx: Launch_Ctx) -> (Launch_Spec, string) {
	p := ctx.pi
	tab, pi_session_id, path, session_dir, fork := p.tab, p.pi_session_id, p.path, p.session_dir, p.fork
	atlas, defaults, restarting := p.atlas, p.defaults, p.restarting
	expect_dev, expect_ino, project_id := p.expect_dev, p.expect_ino, p.project_id
	t, cwd, extra := ctx.t, ctx.cwd, ctx.args
	argv: [dynamic]string
	// A login shell finds pi on the user's PATH (from Finder or the Dock, PATH
	// is the interactive shell's: login_env.odin). DECKHAND_CMD replaces pi (benchmarks: e.g.
	// "cat big.log"); it sees the pi arguments as "$@". Test mode fails closed (pi_tab_cmd).
	// the pi this start runs, decided once: its version decides `-e` and the tab starts it
	bin := hook_env(.Cmd) != "" ? "" : harness_path(.Pi) // DECKHAND_CMD replaces pi: none
	pi_start_bin = bin
	defer pi_start_bin = ""
	verify_cwd := expect_dev != 0 || expect_ino != 0
	script := verify_cwd ? strings.concatenate({NOTES_DIR_SH, EXPECT_CWD_SH, pi_tab_cmd(bin)}, context.temp_allocator) : strings.concatenate({NOTES_DIR_SH, pi_tab_cmd(bin)}, context.temp_allocator)
	argv = shell_script_argv(login_shell(), script, "pi") // fish and co.: /bin/sh; the notes root again after the profile (folders.odin)
	// the integration's folder, read once: its -e, Atlas's --skill, DECKHAND_PI_DIR and the tab's
	// record agree (through core/current when that is this core's: pi_integration.odin)
	launch := pi_launch_now()
	tools := catalog_launch("pi", cwd, project_id = project_id)
	if tools.failed do term_note(t, "Project tool choices could not be read. Using Settings extensions without managed skills, Crew or prompts.")
	integration, _, names := integration_load_list(launch.dir, launch.given, &tools)
	append(&argv, ..integration) // first: Deckhand's pi integration, `-e` per extension (pi_integration.odin)
	profile_dirs := make([dynamic]string, context.temp_allocator)
	blocked := false
	for sdir in skills_launch_dirs_for("pi", cwd, context.temp_allocator, &profile_dirs, &blocked, &tools) {
		append(&argv, "--skill", sdir)
	}
	if blocked {
		why := "Pi cannot start until managed Antigravity skill links can be checked."
		term_note(t, why)
		return {}, why
	}
	for pf in prompts_launch_files_for("pi", cwd, &tools) {
		append(&argv, "--prompt-template", pf.path)
	}
	pi_reload_record_start(tab, launch) // its extensions, stamp and folder: a later change offers a reload or restart
	// extras is the Settings baseline reload_outdated compares; names records the actual argv.
	tab.reload.names = names
	tab.reload.tools_digest, tab.reload.tools_stale = ui_view_hash(tools.digest), false
	env := ctx.pi.env
	need_agy_iso := !atlas && tools.managed_only_default
	if len(integration) > 0 || verify_cwd || need_agy_iso {
		// what the integration hands its subagents and reads later (lib/integration-dir.ts)
		more := make([dynamic]string, 0, len(env) + 5, context.temp_allocator)
		append(&more, ..env)
		if len(integration) > 0 {
			append(&more, fmt.tprintf("%s=%s", PI_DIR_ENV, launch.given))
			checked := strings.builder_make(context.temp_allocator)
			strings.write_string(&checked, "DECKHAND_PI_SKILL_DIRS=[")
			for dir, i in profile_dirs {
				if i > 0 do strings.write_byte(&checked, ',')
				json_quote(&checked, dir)
			}
			strings.write_byte(&checked, ']')
			append(&more, strings.to_string(checked))
			off := make([dynamic]string, context.temp_allocator)
			if tools.failed do append(&off, "*")
			for id in tools.off {
				// Only runtime ids, never arbitrary catalog keys, origins or paths.
				if !catalog_id_ok(id) || strings.contains(id, "/") do continue
				if strings.has_prefix(id, "subagent:") || strings.has_prefix(id, "profile:project:") ||
				   strings.has_prefix(id, "skill:") || strings.has_prefix(id, "prompt:pi:") {append(&off, id)}
			}
			if len(off) > 0 {
				slice.sort(off[:])
				append(&more, fmt.tprintf("DECKHAND_TOOLS_OFF=%s", strings.trim_space(w08_encode(off))))
			}
		}
		if need_agy_iso do append(&more, "DECKHAND_AGY_MANAGED_ONLY=1")
		if verify_cwd {
			append(&more, fmt.tprintf("DECKHAND_EXPECT_CWD=%s", fs_real(cwd)))
			append(&more, fmt.tprintf("DECKHAND_EXPECT_DEV_INO=%d:%d", expect_dev, expect_ino))
		}
		env = more[:]
	}
	if session_dir != "" do append(&argv, "--session-dir", session_dir)
	if fork != "" do append(&argv, "--fork", fork) // Atlas (home_session_start) and a conversation from another machine (pi_handoff.odin): copied into session pi_session_id, here
	if path != "" do append(&argv, "--session", path)
	else do append(&argv, "--session-id", pi_session_id)
	if atlas {
		append(&argv, ..extra) // agent_extra_args
		append(&argv, ..pi_integration_atlas_args_for(launch)) // last: its desk skill
	} else {
		choice := project_harness_for(tools.workspace, .Pi, t)
		if restarting do choice.model, choice.thinking = "", ""
		user_args := harness_with_defaults(.Pi, extra, choice, defaults)
		if tools.managed_only do append(&argv, ..pi_managed_only_args(user_args))
		append(&argv, ..user_args)
	}
	held := Held_Start{extras = tab.reload.extras, integration = tab.reload.integration, names = tab.reload.names, origin = tab.reload.origin, build = tab.reload.build}
	return {argv = argv[:], env = pi_extra_env(env), held = held, tools = tools, applied = len(integration) != 0}, ""
}

// Per-run isolation flags for pi when "Only what Deckhand assigns" is active: hides
// auto-discovered skills, prompt templates and built-in MCP while keeping -e extensions,
// --skill paths, --prompt-template paths, resources_discover, auth.json and sessions/ intact.
// Never passes --no-extensions (which would drop user-installed recommended packages).
pi_managed_only_args :: proc(user_args: []string) -> []string {
	has :: proc(args: []string, names: ..string) -> bool {
		for a in args do for n in names do if a == n do return true
		return false
	}
	out := make([dynamic]string, 0, 3, context.temp_allocator)
	if !has(user_args, "--no-skills", "-ns") do append(&out, "--no-skills")
	if !has(user_args, "--no-prompt-templates", "-np") do append(&out, "--no-prompt-templates")
	if !has(user_args, "--no-mcp") do append(&out, "--no-mcp")
	return out[:]
}
