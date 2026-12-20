package core

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:time"

AGY_NO_RESUME :: "an Antigravity conversation is not resumed from its row yet"

@(private = "package")
AGY_LIFECYCLE := Harness_Lifecycle {
	tools = {
		read = {"read_file"}, search = {"read_file"}, edit = {"edit_file", "write_file"},
		execute = {"run_command"}, web = {"search_web"}, allowed = subagent_agy_tool_allowed,
	},
	disk = {refusal = AGY_NO_RESUME}, history_refusal = AGY_NO_RESUME,
	mode_of_args = agy_launch_mode,
	export_subagent = subagent_render_agy_agent_md,
	reload = &state.reload.agy, reload_sources = agy_sources,
	permission_default = nil, permission_notice = "Antigravity tabs have no such default: agy's own prompts are its approvals (give --dangerously-skip-permissions as a tab's flag)",
	started = agy_launched,
	stage_subdir = "agy-subagents",
}

agy_materialize :: proc(ctx: Launch_Ctx) -> (launch: Launch_Spec, why: string) {
	s, t, tab_id, ct, cwd, user := ctx.s, ctx.t, ctx.tab_id, ctx.ct, ctx.cwd, ctx.args
	acct_dir := claude_account_dir(ct.account, .Agy)
	acct, has_acct := agy_account_by_dir(acct_dir)
	if ct.account != "" && !has_acct {
		why = fmt.tprintf("This Antigravity tab's account (%s) is no longer in Settings → Antigravity accounts: add it again, then Restart.", path_tilde(ct.account))
		term_note(t, why)
		return {}, why
	}
	if has_acct && acct.missing {
		why = fmt.tprintf("This Antigravity tab's account folder (%s) is gone.", path_tilde(acct.dir))
		term_note(t, why)
		return {}, why
	}
	if e := agy_args_check(user); e != "" { // a saved tab: checked again at every start
		why = fmt.tprintf("Antigravity can't start with this tab's flags: %s.", e)
		term_note(t, why)
		return {}, why
	}
	args, awhy := agy_args(ct.session_id, user)
	if awhy != "" {
		why = fmt.tprintf("Antigravity can't start: %s.", awhy)
		term_note(t, why)
		return {}, why
	}
	tools := catalog_launch("agy", cwd, s)
	run_dir, note := "", ""
	if has_acct {
		run_dir = acct.dir
		if acct.source == .Default || acct.source == .Profile {
			os.make_directory_all(acct.dir, {.Read_User, .Write_User, .Execute_User})
			if !agy_sync_profile_plugin_link(acct.dir) {
				// Do not launch through a previous managed link if unlink failed.
				link := fmt.tprintf("%s/config/plugins/deckhand-skills", acct.dir)
				st: posix.stat_t
				if posix.lstat(strings.clone_to_cstring(link, context.temp_allocator), &st) == .OK ? posix.S_ISLNK(st.st_mode) : posix.errno() != .ENOENT {
					why = "Antigravity cannot start until the managed skill link can be checked."
					term_note(t, why)
					return {}, why
				}
			}
			if tools.managed_only do agy_unlink_user_config(acct.dir)
			_ = agy_sync_subagents_plugin_link(acct.dir, tab_id, &tools)
		}
		if acct.method == "oauth-personal" && !acct.keyring && !agy_signed_in_file(acct.dir) && agy_keychain_exists() {
			note = fmt.tprintf("Deckhand: %s has no sign-in file of its own yet; agy may use the system keychain's sign-in until you sign in here (/login) or with /antigravity login %s.", acct.label, acct.name)
		}
	}
	argv := shell_script_argv(login_shell(), strings.concatenate({NOTES_DIR_SH, agy_tab_cmd(harness_path(.Agy), run_dir, note)}, context.temp_allocator), "agy") // the notes root again after the profile (folders.odin)
	append(&argv, ..args)
	extra := make([dynamic]string, context.temp_allocator)
	if cli := harness_cli_path(); cli != "" {
		for e in socket_claude_env(tab_id, cli) do append(&extra, e)
	} else {
		socket_forget_tab(tab_id)
	}
	if has_acct {
		// Keyring vs file token storage (agy_accounts.odin): at most one Google account holds the
		// OS keychain; every other account runs in file mode so a sign-in never overwrites it.
		if acct.keyring do append(&extra, "!AGY_CLI_FORCE_FILE_TOKEN_STORAGE")
		else do append(&extra, "AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1")
	}
	if tools.managed_only do append(&extra, "DECKHAND_AGY_MANAGED_ONLY=1")
	env := pi_extra_env(extra[:])
	agy_started_forget(tab_id)
	return {argv = argv[:], env = env_with_legacy(env), tools = tools, applied = true}, ""
}

agy_launched :: proc(ctx: Launch_Ctx, launch: ^Launch_Spec) {
	if agy_started == nil do agy_started = make(map[u64]time.Tick, runtime.heap_allocator())
	agy_started[ctx.tab_id] = time.tick_now()
}

agy_launch_mode :: proc(args: []string) -> string {
	// skipping permissions first, else the last --mode (agy 1.5.18: accept-edits, auto, plan)
	mode := ""
	for a, i in args {
		if a == "--dangerously-skip-permissions" || a == "--dangerously-skip-permissions=true" do return "bypassPermissions"
		v := ""
		if a == "--mode" do v = i + 1 < len(args) ? args[i + 1] : ""
		else if strings.has_prefix(a, "--mode=") do v = a[len("--mode="):]
		else do continue
		switch v {
		case "accept-edits": mode = "acceptEdits"
		case "plan":         mode = "plan"
		case "auto":         mode = "auto"
		case:                mode = "" // agy warns and runs its default
		}
	}
	return mode
}
