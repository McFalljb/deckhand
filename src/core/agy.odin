package core

// Antigravity CLI tabs (Google's `agy`; docs/GUIDE.md "Antigravity tabs"). An Antigravity tab is a
// Claude tab record (Claude_Tab) with harness `.Agy`, as a Codex tab is (codex.odin): it shares
// the tab, its OSC 7501 status, the session holder's adoption, the dead-tab bar and Restart, and
// the session's place in the left column. This first step is a plain tab on agy's own sign-in:
//
//   - The command: `$SHELL -l -c '<AGY_TAB_CMD>' agy [--conversation <id>] <user flags>`. The
//     script runs agy with `--app_data_dir antigravity-acp` (agy's hidden flag; the folder pi's
//     Antigravity extension uses, so sign-in and conversations are shared with it) when this agy
//     takes it (`agy --app_data_dir antigravity-acp help` exits 0), else without it, after a line
//     saying so (a future agy that drops the flag still starts, on its default folder).
//   - Deckhand adds no permission flags, settings overrides, or MCP servers: agy's own prompts
//     are the only approvals, and its self-update is left on. For managed account profiles (never
//     ~/.gemini/), Deckhand links its managed `deckhand-skills` plugin (`config/plugins/deckhand-skills`)
//     carrying shared skills and `SessionStart`/`PostToolUse` hooks (guarded to fail open outside
//     Deckhand and under pi ACP), and passes DECKHAND_CLI/DECKHAND_SOCKET/DECKHAND_CLAUDE_TOKEN
//     for those hooks.
//   - Deckhand types nothing into it on its own (no held prompts, no comments, no one's send_text):
//     there are no hooks to say its composer is empty yet. A file the user drops on it is typed
//     into its prompt, never sent, as on Claude and Codex tabs (agy_drop_refusal).
//   - No conversation id is known yet (agy reports it to hooks and its status line only), so a
//     Restart, a restore and a relaunch start a new conversation. --conversation is passed only
//     for a tab that has one (later steps).
//   - Status is agy's own OSC 7501 (`app=antigravity`). agy reports `blocked:kind=auth` ("Sign
//     in required") for a moment at every start, before its idle: that block is held back for
//     AGY_AUTH_DEBOUNCE after the start (agy_status_hold): a later report in that time replaces
//     it, so a start never rings or marks the tab; a block still the latest then shows (agy
//     really is signed out).

import "base:runtime"
import "core:crypto"
import "core:encoding/hex"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"

AGY_APP_DATA_DIR :: "antigravity-acp" // pi's Antigravity extension's agy folder (decision: tabs share it)
AGY_GET :: "https://antigravity.google/docs/getting-started"
AGY_MISSING :: "Antigravity (agy) is not installed: install it with Google's installer (" + AGY_GET + "), then use Refresh shell environment or restart Deckhand"
AGY_MISSING_NOTE :: " — Antigravity not installed"
AGY_MISSING_HINT :: "Antigravity (agy) is still not installed (or not on your login PATH): install it (" + AGY_GET + "), or add its folder (~/.local/bin) to PATH in your shell's login profile, then press Restart"
AGY_NO_TYPING :: "Deckhand types nothing into an Antigravity tab yet: type it in the tab yourself"
AGY_REMOTE :: "its Deckhand is too old to start Antigravity tabs: update Deckhand there (Update in its row's menu in the sidebar), then try again" // after "on <machine>: " (machine_route.odin)

// agy, or why there is none: the login shell's PATH, then ~/.local/bin (Google's installer's
// folder); its hidden --gemini_dir (when an account profile is set in _dh_agy_dir) and
// --app_data_dir when this agy takes them, else its default folder with a note.
AGY_TAB_CMD :: HARNESS_FOUND_AGY_SH + `command -v agy >/dev/null 2>&1 || { case "${HOME:-}" in /*) if [ -f "$HOME/.local/bin/agy" ] && [ -x "$HOME/.local/bin/agy" ]; then printf '%s\n' "Deckhand: Antigravity is installed at $HOME/.local/bin/agy but is not on your login shell's PATH; starting it from there. Add ~/.local/bin to PATH in your shell's login profile (~/.zprofile for zsh) so other tools find it too."; PATH="$HOME/.local/bin:$PATH"; export PATH; fi;; esac; }; command -v agy >/dev/null 2>&1 || { printf '%s\n' "Antigravity (agy) was not found on your login shell's PATH:" "  $PATH" "nor in ~/.local/bin." "Install it with Google's installer (` + AGY_GET + `), then open an Antigravity tab again."; exit 127; }; if [ -n "${_dh_agy_note:-}" ]; then printf '%s\n' "$_dh_agy_note"; fi; if [ -n "${_dh_agy_dir:-}" ]; then if agy --gemini_dir "$_dh_agy_dir" --app_data_dir ` + AGY_APP_DATA_DIR + ` help >/dev/null 2>&1; then exec agy --gemini_dir "$_dh_agy_dir" --app_data_dir ` + AGY_APP_DATA_DIR + ` "$@"; fi; if agy --app_data_dir ` + AGY_APP_DATA_DIR + ` help >/dev/null 2>&1; then printf '%s\n' "Deckhand: this agy does not take --gemini_dir, so this tab runs on agy's default folder: its sign-in and conversations are not the account's."; exec agy --app_data_dir ` + AGY_APP_DATA_DIR + ` "$@"; fi; printf '%s\n' "Deckhand: this agy does not take --gemini_dir or --app_data_dir, so this tab runs on agy's default folder: its sign-in and conversations are not the account's."; exec agy "$@"; fi; if agy --app_data_dir ` + AGY_APP_DATA_DIR + ` help >/dev/null 2>&1; then exec agy --app_data_dir ` + AGY_APP_DATA_DIR + ` "$@"; fi; printf '%s\n' "Deckhand: this agy does not take --app_data_dir, so this tab runs on agy's default folder: its sign-in and conversations are not the ones pi's Antigravity uses."; exec agy "$@"`

// Unexported shell variables for AGY_TAB_CMD (never in agy's environment). Temp.
@(private = "file")
agy_account_sh :: proc(dir, note: string) -> string {
	b := strings.builder_make(context.temp_allocator)
	if filepath.is_abs(dir) {
		strings.write_string(&b, "_dh_agy_dir=")
		strings.write_string(&b, sh_quote(dir))
		strings.write_string(&b, "; ")
	}
	if note != "" {
		strings.write_string(&b, "_dh_agy_note=")
		strings.write_string(&b, sh_quote(note))
		strings.write_string(&b, "; ")
	}
	return strings.to_string(b)
}

// What an Antigravity tab runs: DECKHAND_AGY_CMD (tests: a fake agy, given the same "$@" with
// --gemini_dir and --app_data_dir when account_dir is set), else agy (AGY_TAB_CMD); in test mode
// never the real agy.
agy_tab_cmd :: proc(bin := "", account_dir := "", note := "") -> string {
	if c := hook_env(.Agy_Cmd); c != "" {
		if filepath.is_abs(account_dir) {
			return fmt.tprintf("set -- --gemini_dir %s --app_data_dir %s \"$@\"; %s", sh_quote(account_dir), AGY_APP_DATA_DIR, c)
		}
		return c
	}
	when TEST_HOOKS {
		if test_mode() {
			test_mode_refused("agy")
			return TEST_NO_AGY_CMD
		}
	}
	return strings.concatenate({harness_found_sh(bin), agy_account_sh(account_dir, note), AGY_TAB_CMD}, context.temp_allocator)
}

when TEST_HOOKS {
	TEST_NO_AGY_CMD :: `printf '%s\n' "Deckhand test mode: no DECKHAND_AGY_CMD; refusing to run the real agy"; exit 127`
}

// An agy conversation id as agy makes them: a UUID (its conversation_summaries' conversation_id).
agy_id_ok :: proc(id: string) -> bool {return codex_id_ok(id)}

// ---- the user's flags ----

// The agy flags a tab may take (agy 1.5.18's `agy --help`): value is whether it takes one. agy
// parses flags as Go's flag package does: `--name value` or `--name=value`; a switch only as
// `--name` or `--name=true|false`.
@(private = "file")
AGY_FLAGS_OK := [?]struct {
	name:  string,
	value: bool,
} {
	{"--model", true},
	{"--effort", true},
	{"--mode", true},
	{"--add-dir", true},
	{"--agent", true},
	{"--dangerously-skip-permissions", false},
	{"--sandbox", false},
}

// Why a flag is refused, by its name (each with its reason); anything else not in AGY_FLAGS_OK is
// refused as not looked at yet.
@(private = "file")
AGY_FLAGS_REFUSED := [?][2]string {
	{"--print", "print mode is not a tab"},
	{"-p", "print mode is not a tab"},
	{"--prompt", "print mode is not a tab"},
	{"--output-format", "print mode is not a tab"},
	{"--input-format", "print mode is not a tab"},
	{"--json-schema", "print mode is not a tab"},
	{"--print-timeout", "print mode is not a tab"},
	{"--disable-slash-commands", "print mode is not a tab"},
	{"--remote-agent", "a remote agent runs elsewhere, not in this tab"},
	{"--remote-control", "a remote connection is not the tab's"},
	{"--conversation", "Deckhand resumes the tab's own conversation"},
	{"--resume", "Deckhand resumes the tab's own conversation"},
	{"-r", "Deckhand resumes the tab's own conversation"},
	{"--continue", "it would pick another conversation than the tab's"},
	{"-c", "it would pick another conversation than the tab's"},
	{"--settings", "per-run settings are Deckhand's to set"},
	{"--project", "projects are agy's own, not per tab"},
	{"--new-project", "projects are agy's own, not per tab"},
	{"--gemini_dir", "Deckhand picks agy's folder"},
	{"--gemini-dir", "Deckhand picks agy's folder"},
	{"--app_data_dir", "Deckhand picks agy's folder"},
	{"--app-data-dir", "Deckhand picks agy's folder"},
}

// Why these flags cannot go to an Antigravity tab ("" = they can).
agy_args_check :: proc(args: []string) -> string {
	if len(args) > CLAUDE_ARGS_MAX do return fmt.tprintf("at most %d extra flags", CLAUDE_ARGS_MAX)
	for i := 0; i < len(args); i += 1 {
		a := args[i]
		if a == "" || len(a) > 1024 || strings.contains_any(a, "\x00\r\n") do return "an extra flag is empty, too long or has a line break"
		if !strings.has_prefix(a, "-") do return fmt.tprintf("%q is not a flag (agy would take a word for a subcommand or a prompt)", a)
		name, _, val := strings.partition(a, "=")
		has_val := strings.contains(a, "=")
		for r in AGY_FLAGS_REFUSED do if name == r[0] do return fmt.tprintf("%s is refused: %s", r[0], r[1])
		known := false
		for f in AGY_FLAGS_OK {
			if name != f.name do continue
			known = true
			if f.value {
				if has_val {
					if val == "" do return fmt.tprintf("%s needs a value", name)
				} else {
					if i + 1 >= len(args) || strings.has_prefix(args[i + 1], "-") || args[i + 1] == "" do return fmt.tprintf("%s needs a value", name)
					i += 1
				}
			} else if has_val && val != "true" && val != "false" {
				return fmt.tprintf("%s is a switch: give it alone (or =true, =false)", name)
			}
		}
		if !known do return fmt.tprintf("%s is not a flag Deckhand passes to agy (allowed: --model, --effort, --mode, --add-dir, --agent, --dangerously-skip-permissions, --sandbox)", name)
	}
	return ""
}

// The user's default flags before the tab's own (Settings' Default flags; temp; never saved).
agy_with_defaults :: proc(args: []string) -> []string {return harness_with_defaults(.Agy, args)}

// The arguments after `agy` (temp; AGY_TAB_CMD adds --app_data_dir before them): the tab's
// conversation to resume, then the user's flags.
agy_args :: proc(resume: string, user: []string) -> (args: []string, why: string) {
	if resume != "" && !agy_id_ok(resume) do return nil, "not an Antigravity conversation id"
	if e := agy_args_check(user); e != "" do return nil, e
	out := make([dynamic]string, context.temp_allocator)
	if resume != "" do append(&out, "--conversation", resume)
	append(&out, ..user)
	return out[:], ""
}

// ---- the start ----

// Creates/maintains `<profile_dir>/config/plugins/<link_name>` -> `target_dir`
// strictly inside Deckhand-managed profiles under `agy_profiles_root()` (NEVER inside `~/.gemini/`
// or user `.Found`/`.Added` folders). Never clobbers an existing non-symlink file/dir.
@(private = "file")
agy_sync_managed_plugin_link :: proc(profile_dir, link_name, target_dir: string) -> bool {
	if profile_dir == "" || !filepath.is_abs(profile_dir) || strings.index_byte(profile_dir, 0) >= 0 {
		return false
	}
	if link_name == "" || target_dir == "" do return false
	clean_prof, _ := filepath.clean(profile_dir, context.temp_allocator)
	clean_prof = strings.trim_right(clean_prof, "/")
	if clean_prof == "" || memory_is_symlink_path(clean_prof) do return false

	// Defense-in-depth: strictly allow only direct/nested dirs inside agy_profiles_root().
	proot := strings.trim_right(agy_profiles_root(), "/")
	if proot == "" do return false
	real_proot := strings.trim_right(fs_real(proot), "/")
	real_prof := strings.trim_right(fs_real(clean_prof), "/")
	in_managed := strings.has_prefix(clean_prof, fmt.tprintf("%s/", proot))
	if !in_managed && real_proot != "" && real_prof != "" {
		in_managed = strings.has_prefix(real_prof, fmt.tprintf("%s/", real_proot))
	}
	if !in_managed do return false

	if !os.is_dir(target_dir) || memory_is_symlink_path(target_dir) do return false
	real_target := strings.trim_right(fs_real(target_dir), "/")
	if real_target == "" do real_target = target_dir

	cfg_dir := fmt.tprintf("%s/config", clean_prof)
	if memory_is_symlink_path(cfg_dir) do return false
	plugins_dir := fmt.tprintf("%s/plugins", cfg_dir)
	if memory_is_symlink_path(plugins_dir) do return false
	if os.make_directory_all(plugins_dir, {.Read_User, .Write_User, .Execute_User}) != nil && !os.is_dir(plugins_dir) {
		return false
	}
	if memory_is_symlink_path(cfg_dir) || memory_is_symlink_path(plugins_dir) do return false

	link_path := fmt.tprintf("%s/%s", plugins_dir, link_name)
	clink := strings.clone_to_cstring(link_path, context.temp_allocator)
	sb: posix.stat_t
	if posix.lstat(clink, &sb) == .OK {
		if !posix.S_ISLNK(sb.st_mode) do return false // never clobber a real file or directory
		buf: [4096]u8
		n := posix.readlink(clink, raw_data(buf[:]), len(buf))
		if n > 0 && string(buf[:n]) == real_target {
			return true
		}
	}
	rnd: [6]u8
	crypto.rand_bytes(rnd[:])
	tmp_link := fmt.tprintf("%s/.tmp-%s-%d-%s", plugins_dir, link_name, int(posix.getpid()), string(hex.encode(rnd[:], context.temp_allocator)))
	ctmp := strings.clone_to_cstring(tmp_link, context.temp_allocator)
	ctgt := strings.clone_to_cstring(real_target, context.temp_allocator)
	if posix.symlink(ctgt, ctmp) != .OK {
		return false
	}
	if posix.rename(ctmp, clink) != 0 {
		_ = posix.unlink(ctmp)
		return false
	}
	return true
}

// Pi's Antigravity ACP can reuse any managed profile, including one
// previously linked by a standalone tab. With no authority, leave the
// exports alone; remove only Deckhand's symlinks. Called under skills_mu.
@(private = "package")
agy_withdraw_pi_plugins_locked :: proc(held: []string, ready: bool) -> bool {
	if ready && len(held) == 0 do return true
	clean := true
	if ready {
		base := skills_harness_export_root()
		root := fs_real_resolve(base)
		clean = root != "" && !memory_is_symlink_path(base) && skills_mount_ready_locked(root, fmt.tprintf("%s/agy-plugin/skills", root), held)
	}
	profiles := agy_profiles_root()
	if profiles == "" do return clean
	if memory_is_symlink_path(agy_root()) do return false
	fd := posix.open(strings.clone_to_cstring(profiles, context.temp_allocator), {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if fd < 0 do return posix.errno() == .ENOENT && clean
	d := posix.fdopendir(fd)
	if d == nil {
		posix.close(fd)
		return false
	}
	defer posix.closedir(d)
	for {
		posix.set_errno(nil)
		ent := posix.readdir(d)
		if ent == nil do return posix.errno() == nil && clean
		name := string(cstring(&ent.d_name[0]))
		if name == "." || name == ".." do continue
		profile := fmt.tprintf("%s/%s", profiles, name)
		link := fmt.tprintf("%s/config/plugins/deckhand-skills", profile)
		st: posix.stat_t
		if posix.lstat(strings.clone_to_cstring(link, context.temp_allocator), &st) != .OK {
			if posix.errno() != .ENOENT && posix.errno() != .ENOTDIR do clean = false
			continue
		}
		if posix.S_ISLNK(st.st_mode) && !agy_remove_managed_plugin_link(profile, "deckhand-skills") do clean = false
	}
}

// Creates/maintains `<profile_dir>/config/plugins/deckhand-skills` -> `<data_dir>/harness-skills/agy-plugin`
// strictly inside Deckhand-managed profiles under `agy_profiles_root()` (NEVER inside `~/.gemini/`
// or user `.Found`/`.Added` folders). Never clobbers an existing non-symlink file/dir.
@(private = "package")
agy_sync_profile_plugin_link :: proc(profile_dir: string) -> bool {
	exp_root := skills_harness_export_root(context.temp_allocator)
	if exp_root == "" do return false
	sync.lock(&skills_mu)
	defer sync.unlock(&skills_mu)
	held, ready := ledger_held_skills()
	root := fs_real_resolve(exp_root)
	plugin_dir := fmt.tprintf("%s/agy-plugin", root)
	if !ready || memory_is_symlink_path(exp_root) || !skills_mount_ready_locked(root, fmt.tprintf("%s/skills", plugin_dir), held[:]) {
		_ = agy_remove_managed_plugin_link(profile_dir, "deckhand-skills")
		return false
	}
	// A changed library default affects this shared profile, never one project's choice.
	if !skills_agy_current_locked(root) do _, _ = skills_sync_harnesses_locked()
	return agy_sync_managed_plugin_link(profile_dir, "deckhand-skills", plugin_dir)
}

// Unlinks `<profile_dir>/config/plugins/<link_name>` strictly inside Deckhand-managed profiles
// under `agy_profiles_root()` and ONLY when the entry is a symlink (never removes a real file/dir).
@(private = "file")
agy_remove_managed_plugin_link :: proc(profile_dir, link_name: string) -> bool {
	if profile_dir == "" || !filepath.is_abs(profile_dir) || strings.index_byte(profile_dir, 0) >= 0 || link_name == "" {
		return false
	}
	clean_prof, _ := filepath.clean(profile_dir, context.temp_allocator)
	clean_prof = strings.trim_right(clean_prof, "/")
	if clean_prof == "" || memory_is_symlink_path(clean_prof) do return false
	proot := strings.trim_right(agy_profiles_root(), "/")
	if proot == "" do return false
	real_proot := strings.trim_right(fs_real(proot), "/")
	real_prof := strings.trim_right(fs_real(clean_prof), "/")
	in_managed := strings.has_prefix(clean_prof, fmt.tprintf("%s/", proot))
	if !in_managed && real_proot != "" && real_prof != "" {
		in_managed = strings.has_prefix(real_prof, fmt.tprintf("%s/", real_proot))
	}
	if !in_managed do return false
	cfg_dir := fmt.tprintf("%s/config", clean_prof)
	plugins_dir := fmt.tprintf("%s/plugins", cfg_dir)
	if memory_is_symlink_path(cfg_dir) || memory_is_symlink_path(plugins_dir) do return false
	link_path := fmt.tprintf("%s/%s", plugins_dir, link_name)
	clink := strings.clone_to_cstring(link_path, context.temp_allocator)
	sb: posix.stat_t
	if posix.lstat(clink, &sb) != .OK do return false
	if !posix.S_ISLNK(sb.st_mode) do return false
	return posix.unlink(clink) == .OK
}

// Stages an immutable `<export_root>/agy-subagents/<sha16>/` (global agents only) and atomically
// maintains `<profile_dir>/config/plugins/deckhand-subagents` strictly inside Deckhand-managed
// profiles under `agy_profiles_root()` (NEVER inside `~/.gemini/`).
@(private = "package")
agy_sync_subagents_plugin_link :: proc(profile_dir: string, tab_id: u64 = 0, tools: ^Catalog_Launch = nil) -> bool {
	plugin_dir := subagent_stage_agy_plugin(tab_id, context.temp_allocator, tools)
	if plugin_dir == "" {
		_ = agy_remove_managed_plugin_link(profile_dir, "deckhand-subagents")
		return false
	}
	return agy_sync_managed_plugin_link(profile_dir, "deckhand-subagents", plugin_dir)
}

// Starts agy in the tab's terminal (claude_start's .Agy). Passes the account's profile
// (--gemini_dir, --app_data_dir antigravity-acp), maintains the Deckhand skills/hooks plugin
// symlink for managed profiles, and passes the scoped hook token when deckhand-cli is available.
agy_start :: proc(s: ^Open_Session, t: ^Term, tab_id: u64, ct: ^Claude_Tab, cwd: string, flags := true, defaults := false) -> (ok: bool, why: string) {
	acct_dir := claude_account_dir(ct.account, .Agy)
	acct, has_acct := agy_account_by_dir(acct_dir)
	if ct.account != "" && !has_acct {
		why = fmt.tprintf("This Antigravity tab's account (%s) is no longer in Settings → Antigravity accounts: add it again, then Restart.", path_tilde(ct.account))
		term_note(t, why)
		return false, why
	}
	if has_acct && acct.missing {
		why = fmt.tprintf("This Antigravity tab's account folder (%s) is gone.", path_tilde(acct.dir))
		term_note(t, why)
		return false, why
	}
	user := flags ? ct.args : nil
	if e := agy_args_check(user); e != "" { // a saved tab: checked again at every start
		why = fmt.tprintf("Antigravity can't start with this tab's flags: %s.", e)
		term_note(t, why)
		return false, why
	}
	if defaults do user = agy_with_defaults(user)
	args, awhy := agy_args(ct.session_id, user)
	if awhy != "" {
		why = fmt.tprintf("Antigravity can't start: %s.", awhy)
		term_note(t, why)
		return false, why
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
					return false, why
				}
			}
			_ = agy_sync_subagents_plugin_link(acct.dir, tab_id, &tools)
		}
		if acct.method == "oauth-personal" && !acct.keyring && !agy_signed_in_file(acct.dir) && agy_keychain_exists() {
			note = fmt.tprintf("Deckhand: %s has no sign-in file of its own yet; agy may use the system keychain's sign-in until you sign in here (/login) or with /antigravity login %s.", acct.label, acct.name)
		}
	}
	argv := shell_script_argv(login_shell(), strings.concatenate({NOTES_DIR_SH, agy_tab_cmd(harness_path(.Agy), run_dir, note)}, context.temp_allocator), "agy") // the notes root again after the profile (folders.odin)
	append(&argv, ..args)
	extra := make([dynamic]string, context.temp_allocator)
	if cli := claude_cli_path(); cli != "" {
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
	env := pi_extra_env(extra[:])
	agy_started_forget(tab_id)
	if !term_start(t, argv[:], cwd, env_with_legacy(env), {kind = .Agy}) {
		agy_staged_forget(tab_id)
		socket_forget_tab(tab_id)
		return false, ""
	}
	claude_run_started(tab_id, t, ct) // its pid in tokens.json
	catalog_note_applied(tools.workspace, tools.harness, tools.digest, tab_id)
	if agy_started == nil do agy_started = make(map[u64]time.Tick, runtime.heap_allocator())
	agy_started[tab_id] = time.tick_now()
	return true, ""
}

// ---- installed ----

agy_installed :: proc() -> bool {
	_, found := harness_installed(.Agy)
	return found
}
agy_installed_now :: proc() -> bool {return harness_installed_now(.Agy)}

// A command that would start agy when it is not installed: how to install it.
agy_missing :: proc(caller: Caller) -> (r: Result, missing: bool) {
	if caller.kind == .UI ? agy_installed_now() : agy_installed() do return {}, false
	if caller.kind == .UI do window_toast(AGY_MISSING, err = true)
	return fail(AGY_MISSING), true
}

// A menu or palette label, with the note while agy is not installed (temp).
agy_label :: proc(label: string) -> string {
	if agy_installed() do return label
	return strings.concatenate({label, AGY_MISSING_NOTE}, context.temp_allocator)
}

// ---- status ----

// How long agy's start-up `blocked:kind=auth` waits before it shows (agy_status_hold); a variable
// for tests.
AGY_AUTH_DEBOUNCE := 3 * time.Second

// When each Antigravity tab's agy last started in this core (agy_start; gone with the tab). A tab
// adopted from the session holder has none: its reports show as they come.
agy_started: map[u64]time.Tick

agy_started_forget :: proc(tab_id: u64) {delete_key(&agy_started, tab_id)}

// Whether an Antigravity tab's OSC 7501 summary waits (status_pump: it stays dirty and is looked at
// again on the next pump): a `blocked:kind=auth` within AGY_AUTH_DEBOUNCE of agy's start. agy says
// it for a moment at every start, before its first idle; the idle replaces it unseen. Still the
// latest after that, it shows (waiting, the bell): agy wants a sign-in.
agy_status_hold :: proc(tab: ^Tab, sum: Prog_Summary, now := time.Tick{}) -> bool {
	if tab == nil do return false
	ct, is := tab.kind.(Claude_Tab)
	if !is || ct.harness != .Agy do return false
	if sum.state != .Blocked || sum.kind != .Auth do return false
	start, ok := agy_started[tab.id]
	if !ok do return false
	at := now == {} ? time.tick_now() : now
	return time.tick_diff(start, at) < AGY_AUTH_DEBOUNCE
}

AGY_DROP_WHY := [Claude_Wait]string {
	.None        = "",
	.Not_Running = "Antigravity is not running in this tab",
	.Sending     = "sending",
	.Starting    = "Antigravity is starting (or a screen of its own is open)",
	.Working     = "Antigravity is working",
	.Waiting     = "Antigravity is waiting for you",
	.Typing      = "",
	.No_Paste    = "agy's input does not take pasted text now",
}

// Why a file the user dropped on an Antigravity tab cannot be typed into its prompt now ("" = it
// can), as for a Codex tab (codex_paste_refusal): the composer rule (no leading / ! $ or @ word:
// pane_drop_text quotes paths) and agy's own OSC 7501 saying it is idle or done, with bracketed
// paste on (the text is pasted, never sent). Without hooks, OSC 7501 is all there is: before agy's
// first report it is starting.
agy_drop_refusal :: proc(tab: ^Tab, text: string) -> string {
	if why := codex_command_text(text); why != "" do return why
	if tab.status != .Running do return AGY_DROP_WHY[.Not_Running]
	v := tab_status_view(tab^)
	if v.source != .Osc7501 do return AGY_DROP_WHY[.Starting]
	#partial switch v.state {
	case .Blocked: return AGY_DROP_WHY[.Waiting]
	case .Working: return AGY_DROP_WHY[.Working]
	}
	if replica_process do return "" // a window's replica: the core decides again before writing
	t := term_of(tab.id)
	if t == nil || !t.running do return AGY_DROP_WHY[.Not_Running]
	if !mode_on(t, 2004) do return AGY_DROP_WHY[.No_Paste]
	return ""
}

AGY_NO_ACCOUNTS :: "Antigravity accounts use Settings → Antigravity accounts (add_antigravity_account)"
