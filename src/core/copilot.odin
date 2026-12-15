package core

// GitHub Copilot CLI tabs (`copilot`, github/copilot-cli; docs/GUIDE.md "Copilot tabs").
// A Copilot tab is a Claude tab record (Claude_Tab) with harness `.Copilot`, as Codex and
// Antigravity tabs are (codex.odin, agy.odin): it shares the tab, its OSC 7501 status, the
// session holder's adoption, the dead-tab bar and Restart, and the session's place in the left
// column.
//
//   - Single version floor: COPILOT_MIN_VERSION (1.0.119) for native OSC 7501 status and
//     non-mutating `--plugin-dir` hooks even in untrusted folders. Older versions are refused
//     with a clear update hint (no plain fallback).
//   - Non-mutating per-run integration: `--plugin-dir <bundled integrations/copilot>`,
//     `--additional-mcp-config` for `deckhand-cli mcp` (using `${VAR}` env expansion so zero
//     secret values ever appear in argv), and `--session-id <uuid>` (minted by Deckhand if
//     empty, validated by `copilot_id_ok`). Zero writes to `~/.copilot/`.
//   - Safe readiness gate: `claude_wait_of` returns `.Starting` until hooks report
//     `claude.session` (never auto-sending Enter into trust/login dialogs).
//   - Fail-closed credential allowlist (`copilot_credential` + `copilot_credential_files`):
//     only `COPILOT_CONFIG_FILES` and `COPILOT_CONFIG_FOLDERS` inside `$COPILOT_HOME` /
//     `~/.copilot` are readable/editable; everything else (including `mcp-config.json`,
//     `config.json`, `providers.json`, `session-state/`, etc.) is denied by default.

import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"

COPILOT_MIN_VERSION :: "1.0.119"
COPILOT_GET :: "https://github.com/github/copilot-cli"
COPILOT_MISSING :: "GitHub Copilot CLI (copilot) is not installed: install it (" + COPILOT_GET + "), then use Refresh shell environment or restart Deckhand"
COPILOT_MISSING_NOTE :: " — Copilot not installed"
COPILOT_MISSING_HINT :: "GitHub Copilot CLI (copilot) is still not installed (or not on your login PATH): install it (" + COPILOT_GET + "), or add its folder to PATH in your shell's login profile, then press Restart"
COPILOT_REMOTE :: "Copilot tabs are not supported on remote machines yet"
COPILOT_HOOKS_SILENT :: "Deckhand's hooks aren't running in this Copilot tab (or a startup dialog is still open: answer it first): status still shows, but this conversation gets no row yet and held messages wait"

COPILOT_WAIT_WHY := [Claude_Wait]string {
	.None        = "",
	.Not_Running = "Copilot is not running in this tab",
	.Sending     = "sending",
	.Starting    = "Copilot is starting (or a dialog is still open)",
	.Working     = "Copilot is working",
	.Waiting     = "Copilot is waiting for you",
	.Typing      = "you are typing in the Copilot tab",
	.No_Paste    = "Copilot's input does not take pasted text now",
}

// copilot, or why there is none: the login shell's PATH, then ~/.local/bin.
COPILOT_TAB_CMD :: HARNESS_FOUND_COPILOT_SH + `command -v copilot >/dev/null 2>&1 || { case "${HOME:-}" in /*) if [ -f "$HOME/.local/bin/copilot" ] && [ -x "$HOME/.local/bin/copilot" ]; then printf '%s\n' "Deckhand: Copilot CLI is installed at $HOME/.local/bin/copilot but is not on your login shell's PATH; starting it from there. Add ~/.local/bin to PATH in your shell's login profile (~/.zprofile for zsh) so other tools find it too."; PATH="$HOME/.local/bin:$PATH"; export PATH; fi;; esac; }; command -v copilot >/dev/null 2>&1 || { printf '%s\n' "GitHub Copilot CLI (copilot) was not found on your login shell's PATH:" "  $PATH" "nor in ~/.local/bin." "Install it (` + COPILOT_GET + `), then open a Copilot tab again."; exit 127; }; exec copilot "$@"`

// What a Copilot tab runs: DECKHAND_COPILOT_CMD (tests: a fake copilot), else copilot
// (COPILOT_TAB_CMD); in test mode never the real copilot.
copilot_tab_cmd :: proc(bin := "") -> string {
	if c := hook_env(.Copilot_Cmd); c != "" do return c
	when TEST_HOOKS {
		if test_mode() {
			test_mode_refused("copilot")
			return TEST_NO_COPILOT_CMD
		}
	}
	return strings.concatenate({harness_found_sh(bin), COPILOT_TAB_CMD}, context.temp_allocator)
}

when TEST_HOOKS {
	TEST_NO_COPILOT_CMD :: `printf '%s\n' "Deckhand test mode: no DECKHAND_COPILOT_CMD; refusing to run the real copilot"; exit 127`
}

// A Copilot session id: a UUID (--session-id <uuid>).
copilot_id_ok :: proc(id: string) -> bool {return codex_id_ok(id)}

// The bundled Copilot plugin folder (integrations/copilot): DECKHAND_COPILOT_PLUGIN in tests,
// else next to Deckhand's binary (Deckhand.app, Deckhand Core.app, or a bare build). "" = missing.
copilot_plugin_dir :: proc() -> string {
	if p := hook_env(.Copilot_Plugin); p != "" && filepath.is_abs(p) && os.is_dir(p) do return p
	exe := executable_path()
	if exe == "" do return ""
	dir := filepath.dir(exe)
	for c in ([]string{"../Resources/copilot", "../Resources/integrations/copilot", "copilot"}) {
		p, _ := filepath.join({dir, c}, context.temp_allocator)
		if os.exists(strings.concatenate({p, "/plugin.json"}, context.temp_allocator)) do return p
	}
	return ""
}

// ---- the user's flags ----

// The copilot flags a tab may take: value is whether it takes one.
@(private = "file")
COPILOT_FLAGS_OK := [?]struct {
	name:  string,
	value: bool,
} {
	{"--model", true},
	{"--effort", true},
	{"--reasoning-effort", true},
	{"--agent", true},
	{"--add-dir", true},
	{"--allow-all", false},
	{"--yolo", false},
	{"--allow-tool", true},
	{"--deny-tool", true},
	{"--allow-url", true},
	{"--deny-url", true},
	{"--sandbox", false},
	{"--no-sandbox", false},
	{"--no-auto-update", false},
}

// Why a flag is refused, by its name (each with its reason); anything else not in COPILOT_FLAGS_OK
// is refused as not allowed.
@(private = "file")
COPILOT_FLAGS_REFUSED := [?][2]string {
	{"--resume", "Deckhand resumes the tab's own session"},
	{"-r", "Deckhand resumes the tab's own session"},
	{"--continue", "it would pick another session than the tab's"},
	{"--session-id", "Deckhand sets the tab's own session id"},
	{"--plugin-dir", "Deckhand mounts its own Copilot plugin"},
	{"--additional-mcp-config", "Deckhand configures its own MCP server"},
	{"--config-dir", "Deckhand manages Copilot's config folder"},
	{"-p", "print mode is not a tab"},
	{"--prompt", "print mode is not a tab"},
	{"--acp", "ACP mode is not an interactive tab"},
	{"--server", "server mode is not an interactive tab"},
	{"--port", "server mode is not an interactive tab"},
	{"--remote", "remote mode is not a local tab"},
	{"--connect", "remote mode is not a local tab"},
	{"--worktree", "worktrees are Deckhand's to manage"},
	{"--help", "help exits without starting a tab"},
	{"-h", "help exits without starting a tab"},
	{"--version", "version exits without starting a tab"},
	{"-v", "version exits without starting a tab"},
}

// Why these flags cannot go to a Copilot tab ("" = they can).
copilot_args_check :: proc(args: []string) -> string {
	if len(args) > CLAUDE_ARGS_MAX do return fmt.tprintf("at most %d extra flags", CLAUDE_ARGS_MAX)
	for a in args {
		if a == "" || len(a) > 1024 || strings.contains_any(a, "\x00\r\n") do return "an extra flag is empty, too long or has a line break"
	}
	for i := 0; i < len(args); i += 1 {
		a := args[i]
		if !strings.has_prefix(a, "-") do return fmt.tprintf("%q is not a flag (copilot would take a word for a subcommand or a prompt)", a)
		name, _, val := strings.partition(a, "=")
		has_val := strings.contains(a, "=")
		for r in COPILOT_FLAGS_REFUSED do if name == r[0] do return fmt.tprintf("%s is refused: %s", r[0], r[1])
		known := false
		for f in COPILOT_FLAGS_OK {
			if name != f.name do continue
			known = true
			if f.value {
				if has_val {
					if val == "" do return fmt.tprintf("%s needs a value", name)
				} else {
					if i + 1 >= len(args) || strings.has_prefix(args[i + 1], "-") || args[i + 1] == "" do return fmt.tprintf("%s needs a value", name)
					i += 1
				}
			} else if has_val {
				return fmt.tprintf("%s is a switch: give it alone", name)
			}
		}
		if !known do return fmt.tprintf("%s is not a flag Deckhand passes to copilot (allowed: --model, --effort, --reasoning-effort, --agent, --add-dir, --allow-all, --yolo, --allow-tool, --deny-tool, --allow-url, --deny-url, --sandbox, --no-sandbox, --no-auto-update)", name)
	}
	return ""
}

// The user's default flags before the tab's own (Settings' Default flags; temp; never saved).
copilot_with_defaults :: proc(args: []string) -> []string {return harness_with_defaults(.Copilot, args)}

// Inline JSON for --additional-mcp-config (temp): Deckhand's local stdio MCP server.
// Copilot CLI local stdio MCP servers only inherit PATH and minimal platform vars, so Deckhand's
// transport vars are passed via `${VAR}` env expansion — zero secret values ever appear in argv.
copilot_mcp_config :: proc(cli: string) -> string {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"mcpServers":{"deckhand":{"type":"local","command":`)
	json_quote(&b, cli)
	strings.write_string(&b, `,"args":["mcp"],"tools":["*"],"env":{"DECKHAND_SOCKET":"${DECKHAND_SOCKET}","DECKHAND_CLAUDE_TOKEN":"${DECKHAND_CLAUDE_TOKEN}","DECKHAND_CLAUDE_TAB":"${DECKHAND_CLAUDE_TAB}","DECKHAND_SHOTS_DIR":"${DECKHAND_SHOTS_DIR}"}}}}`)
	return strings.to_string(b)
}

// What follows `copilot` in a Copilot tab's argv (temp): Deckhand's plugin, optional Deckhand
// skills plugin dirs, MCP server, session id, then the user's flags. Fails loudly if deckhand-cli
// or integrations/copilot is missing.
copilot_args :: proc(cli, plugin, session_id: string, user: []string = nil, extra_plugin_dirs: []string = nil) -> (args: []string, why: string) {
	if cli == "" || !filepath.is_abs(cli) do return nil, "Deckhand's command (deckhand-cli) is missing from this build: rebuild Deckhand"
	for i in 0 ..< len(cli) do if cli[i] < 0x20 || cli[i] == 0x7f do return nil, "the path of Deckhand's command has control characters"
	if plugin == "" || !filepath.is_abs(plugin) do return nil, "Deckhand's Copilot plugin (integrations/copilot) is missing from this build: rebuild Deckhand"
	for i in 0 ..< len(plugin) do if plugin[i] < 0x20 || plugin[i] == 0x7f do return nil, "the path of Deckhand's Copilot plugin has control characters"
	for ep in extra_plugin_dirs {
		if ep == "" || !filepath.is_abs(ep) do return nil, "an extra Copilot plugin directory is not an absolute path"
		for i in 0 ..< len(ep) do if ep[i] < 0x20 || ep[i] == 0x7f do return nil, "an extra Copilot plugin directory has control characters"
	}
	if !copilot_id_ok(session_id) do return nil, "not a Copilot session id"
	if e := copilot_args_check(user); e != "" do return nil, e
	out := make([dynamic]string, context.temp_allocator)
	append(&out, "--plugin-dir", plugin)
	for ep in extra_plugin_dirs {
		append(&out, "--plugin-dir", ep)
	}
	append(&out, "--additional-mcp-config", copilot_mcp_config(cli))
	append(&out, "--session-id", session_id)
	append(&out, ..user)
	return out[:], ""
}

// ---- version ----

// Static version probe from copilot's install layout (Homebrew Caskroom/Cellar, or npm
// package.json); never executes the binary. Unknown static install layouts (e.g.
// ~/.local/bin/copilot) return "" and are intentionally allowed through so we never execute the
// binary just to probe its version.
copilot_version_of :: proc(bin: string) -> string {
	if bin == "" do return ""
	bin := volta_target(.Copilot, bin)
	real := fs_real(bin)
	if real == "" do real = bin
	for marker in ([]string{"/Caskroom/copilot-cli/", "/Cellar/copilot-cli/"}) {
		if i := strings.index(real, marker); i >= 0 {
			rest := real[i + len(marker):]
			v, _, _ := strings.partition(rest, "/")
			if _, ok := version_triple(v); ok do return v
		}
	}
	// npm global layout: <...>/node_modules/@github/copilot/.../package.json
	if i := strings.index(real, "/node_modules/@github/copilot/"); i >= 0 {
		pkg := strings.concatenate({real[:i], "/node_modules/@github/copilot/package.json"}, context.temp_allocator)
		if v := pkg_version(pkg); v != "" {
			if _, tok := version_triple(v); tok do return v
		}
	}
	return ""
}

copilot_update_hint :: proc(bin: string) -> string {
	r, _ := harness_row("copilot")
	real := bin != "" ? fs_real(bin) : ""
	if real == "" do real = bin
	if cmd := harness_update_bare(r, install_layout(.Copilot, real, ""), real); cmd != "" {
		return fmt.tprintf("(%s)", cmd)
	}
	return fmt.tprintf("(%s)", COPILOT_GET)
}

copilot_start_path_why :: proc(bin: string) -> string {
	if bin != "" do return ""
	if harness_lookup_state(.Copilot) == .Asking do return "Deckhand is still looking for Copilot CLI in your login shell: open the tab again in a moment."
	return "Deckhand can't find the Copilot CLI your login shell starts: install it, or add its folder to PATH in your shell's login profile, then Restart."
}

// ---- the start ----

copilot_start :: proc(s: ^Open_Session, t: ^Term, tab_id: u64, ct: ^Claude_Tab, cwd: string, flags := true, defaults := false) -> (ok: bool, why: string) {
	bin := harness_path(.Copilot)
	if hook_env(.Copilot_Cmd) == "" {
		if why = copilot_start_path_why(bin); why != "" {
			term_note(t, why)
			return false, why
		}
	}
	if v := copilot_version_of(bin); claude_version_below(v, COPILOT_MIN_VERSION) {
		hint := copilot_update_hint(bin)
		why = fmt.tprintf("Copilot CLI %s is older than %s: update it %s, then Restart the tab.", v, COPILOT_MIN_VERSION, hint)
		term_note(t, why)
		return false, why
	}
	cli := claude_cli_path()
	plugin := copilot_plugin_dir()
	user := flags ? ct.args : nil
	if e := copilot_args_check(user); e != "" {
		why = fmt.tprintf("Copilot can't start with this tab's flags: %s.", e)
		term_note(t, why)
		return false, why
	}
	if defaults do user = copilot_with_defaults(user)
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
		copilot_staged_forget(tab_id)
		if minted do delete(sid)
		why = fmt.tprintf("Copilot can't start: %s.", awhy)
		term_note(t, why)
		return false, why
	}
	argv := shell_script_argv(login_shell(), strings.concatenate({NOTES_DIR_SH, copilot_tab_cmd(bin)}, context.temp_allocator), "copilot") // the notes root again after the profile (folders.odin)
	append(&argv, ..args)
	env := make([dynamic]string, context.temp_allocator)
	append(&env, ..pi_extra_env(socket_claude_env(tab_id, cli)))
	append(&env, fmt.tprintf("DECKHAND_COPILOT_SESSION=%s", sid))
	if !term_start(t, argv[:], cwd, env_with_legacy(env[:]), {kind = .Copilot}) {
		skills_assignment_forget(tab_id)
		copilot_staged_forget(tab_id)
		if minted do delete(sid)
		socket_forget_tab(tab_id)
		return false, ""
	}
	if minted {
		ct.session_id = sid
	}
	if s != nil && s.agent == .Claude && s.pi_session_id == "" && (len(s.tabs) == 0 || s.tabs[0].id == tab_id) {
		s.pi_session_id = strings.clone(sid)
	}
	claude_run_started(tab_id, t, ct)
	catalog_note_applied(tools.workspace, tools.harness, tools.digest, tab_id)
	return true, ""
}

// ---- installed ----

copilot_installed :: proc() -> bool {
	_, found := harness_installed(.Copilot)
	return found
}

copilot_installed_now :: proc() -> bool {return harness_installed_now(.Copilot)}

copilot_recheck :: proc() {harness_recheck(.Copilot)}

copilot_missing :: proc(caller: Caller) -> (r: Result, missing: bool) {
	if caller.kind == .UI ? copilot_installed_now() : copilot_installed() do return {}, false
	if caller.kind == .UI do window_toast(COPILOT_MISSING, err = true)
	return fail(COPILOT_MISSING), true
}

copilot_label :: proc(label: string) -> string {
	if copilot_installed() do return label
	return strings.concatenate({label, COPILOT_MISSING_NOTE}, context.temp_allocator)
}

// ---- text Deckhand types into Copilot's composer ----

// Why text cannot go into Copilot's composer as a message ("" = it can): refuses control
// characters (other than tab and newline), leading / ! or @, and @mention triggers.
copilot_command_text :: proc(text: string) -> string {
	for i in 0 ..< len(text) {
		c := text[i]
		if (c < 0x20 && c != '\t' && c != '\n') || c == 0x7f do return "text has control characters (only tab and newline may go)"
	}
	lead := strings.trim_left(text, " \t\n")
	if lead != "" && strings.index_byte("/!@", lead[0]) >= 0 do return fmt.tprintf("text starting with %c would be a Copilot command (/ slash command, ! shell, @ mention): Deckhand sends only messages", lead[0])
	for i in 0 ..< len(text) {
		if text[i] != '@' do continue
		if i > 0 && !(text[i - 1] == ' ' || text[i - 1] == '\t' || text[i - 1] == '\n') do continue
		if i + 1 >= len(text) do continue
		n := text[i + 1]
		if !(n == ' ' || n == '\t' || n == '\n') do return "an @mention would open Copilot's file or agent picker; send the name without @"
	}
	return ""
}

// ---- home & fail-closed credential allowlist ----

// Whether a COPILOT_HOME path would be HOME or above it (refused, matching codex_home_too_high).
copilot_home_too_high :: proc(d: string) -> bool {
	return codex_home_too_high(d)
}

// Copilot's home folder: $COPILOT_HOME (when absolute and below HOME), else ~/.copilot. "" = none.
copilot_home :: proc() -> (dir: string) {
	if h, ok := child_home_setting(.Copilot); ok && filepath.is_abs(h) {
		c, _ := filepath.clean(h, context.temp_allocator)
		if !copilot_home_too_high(c) do return c
	}
	home := strings.trim_right(os.get_env("HOME", context.temp_allocator), "/")
	if home == "" do return ""
	return strings.concatenate({home, "/.copilot"}, context.temp_allocator)
}

// The ONLY files and folders inside COPILOT_HOME that Deckhand allows reading/editing.
// Everything else (including mcp-config.json, config.json, providers.json, mcp-oauth-config/,
// mcp-secrets/, permissions-config.json, session-state/, session-store.db, logs/,
// installed-plugins/) is denied by default!
COPILOT_CONFIG_FILES := [?]string{"settings.json", "copilot-instructions.md", "lsp-config.json"}
COPILOT_CONFIG_FOLDERS := [?]string{"instructions", "skills", "agents"}

// Well-known sensitive files and folders inside COPILOT_HOME (protected even when COPILOT_HOME
// is set to HOME or above).
COPILOT_SENSITIVE_FILES := [?]string{"config.json", "providers.json", "mcp-config.json", "permissions-config.json", "session-store.db"}
COPILOT_SENSITIVE_FOLDERS := [?]string{"mcp-oauth-config", "mcp-secrets"}

@(private = "package")
copilot_dirs :: proc() -> []string {
	out := make([dynamic]string, context.temp_allocator)
	add :: proc(out: ^[dynamic]string, d: string) {
		if d == "" || !filepath.is_abs(d) do return
		c, _ := filepath.clean(d, context.temp_allocator)
		if copilot_home_too_high(c) do return
		for x in out do if x == c do return
		append(out, c)
	}
	add(&out, copilot_home())
	if xdg, ok := child_home_setting(.XDG); ok && filepath.is_abs(xdg) {
		add(&out, strings.concatenate({strings.trim_right(xdg, "/"), "/.copilot"}, context.temp_allocator))
	}
	if home := strings.trim_right(os.get_env("HOME", context.temp_allocator), "/"); home != "" {
		add(&out, strings.concatenate({home, "/.copilot"}, context.temp_allocator))
	}
	return out[:]
}

// Whether p (or its resolved realpath) is inside a Copilot home directory ($COPILOT_HOME,
// $XDG_CONFIG_HOME/.copilot, or ~/.copilot; case-insensitive for APFS).
copilot_path_in_home :: proc(p: string) -> bool {
	if p == "" do return false
	clean, _ := filepath.clean(p, context.temp_allocator)
	lp := strings.to_lower(strings.trim_right(clean, "/"), context.temp_allocator)
	rp := fs_real(clean)
	lrp := rp != "" ? strings.to_lower(strings.trim_right(rp, "/"), context.temp_allocator) : ""
	match :: proc(cand, base: string) -> bool {
		if cand == "" || base == "" do return false
		if cand == base do return true
		return len(cand) > len(base) && strings.has_prefix(cand, base) && cand[len(base)] == '/'
	}
	for home in copilot_dirs() {
		for c in ([2]string{home, fs_real(home)}) {
			if c == "" do continue
			lc := strings.to_lower(strings.trim_right(c, "/"), context.temp_allocator)
			if match(lp, lc) || match(lrp, lc) do return true
		}
	}
	return false
}

// Whether p (clean, absolute) is Copilot's credentials, secrets, or state rather than allowed
// user config. Fail-closed allowlist mirroring codex_credential (case-insensitive for APFS).
copilot_credential :: proc(p: string) -> bool {
	lp := strings.to_lower(p, context.temp_allocator)
	// Even if COPILOT_HOME is set to HOME or above, protect its sensitive top-level files and folders directly.
	if h, ok := child_home_setting(.Copilot); ok && filepath.is_abs(h) {
		rp := fs_real(p)
		lrp := rp != "" ? strings.to_lower(rp, context.temp_allocator) : ""
		ch, _ := filepath.clean(h, context.temp_allocator)
		base := strings.trim_right(ch, "/")
		for f in COPILOT_SENSITIVE_FILES {
			a := strings.concatenate({base, "/", f}, context.temp_allocator)
			la := strings.to_lower(a, context.temp_allocator)
			ra := fs_real(a)
			lra := ra != "" ? strings.to_lower(ra, context.temp_allocator) : ""
			if lp == la || (lra != "" && (lp == lra || lrp == lra)) do return true
		}
		for d in COPILOT_SENSITIVE_FOLDERS {
			a := strings.concatenate({base, "/", d}, context.temp_allocator)
			la := strings.to_lower(a, context.temp_allocator)
			la_pfx := strings.concatenate({la, "/"}, context.temp_allocator)
			if lp == la || strings.has_prefix(lp, la_pfx) do return true
			if ra := fs_real(a); ra != "" {
				lra := strings.to_lower(ra, context.temp_allocator)
				lra_pfx := strings.concatenate({lra, "/"}, context.temp_allocator)
				if lp == lra || strings.has_prefix(lp, lra_pfx) || (lrp != "" && (lrp == lra || strings.has_prefix(lrp, lra_pfx))) do return true
			}
		}
	}
	// Any path inside a Copilot home directory (case-insensitive) outside the allowlist.
	for home in copilot_dirs() {
		for c in ([2]string{home, fs_real(home)}) {
			if c == "" do continue
			lc := strings.to_lower(c, context.temp_allocator)
			if len(lp) <= len(lc) || !strings.has_prefix(lp, lc) || lp[len(lc)] != '/' do continue
			first, _, rest := strings.partition(lp[len(lc) + 1:], "/")
			allowed := false
			for f in COPILOT_CONFIG_FOLDERS do if first == f do allowed = true
			if rest == "" do for f in COPILOT_CONFIG_FILES do if first == f do allowed = true
			if !allowed do return true
		}
	}
	return false
}

// Copilot's sensitive files, protected by device+inode in credential_ids() (settings_files.odin).
copilot_credential_files :: proc() -> []string {
	out := make([dynamic]string, context.temp_allocator)
	add :: proc(out: ^[dynamic]string, p: string) {
		for x in out do if x == p do return
		append(out, p)
	}
	for dir in copilot_dirs() {
		for f in COPILOT_SENSITIVE_FILES {
			add(&out, strings.concatenate({dir, "/", f}, context.temp_allocator))
		}
	}
	if h, ok := child_home_setting(.Copilot); ok && filepath.is_abs(h) {
		ch, _ := filepath.clean(h, context.temp_allocator)
		base := strings.trim_right(ch, "/")
		for f in COPILOT_SENSITIVE_FILES {
			add(&out, strings.concatenate({base, "/", f}, context.temp_allocator))
		}
	}
	return out[:]
}
