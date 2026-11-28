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
//   - Deckhand adds no permission flag, setting, hook, plugin or MCP server: agy's own prompts
//     are the only approvals, and its self-update is left on. No token goes into its environment:
//     nothing it runs can reach Deckhand's socket.
//   - Deckhand types nothing into it (no held prompts, no comments, no dropped paths but the
//     user's own): there are no hooks to say its composer is empty yet.
//   - No conversation id is known yet (agy reports it to hooks and its status line only), so a
//     Restart, a restore and a relaunch start a new conversation. --conversation is passed only
//     for a tab that has one (later steps).
//   - Status is agy's own OSC 7501 (`app=antigravity`). agy reports `blocked:kind=auth` ("Sign
//     in required") for a moment at every start, before its idle: that block is not shown until
//     agy reports anything else in that run (agy_status_hold), so a start never rings or marks
//     the tab.

import "base:runtime"
import "core:fmt"
import "core:strings"

AGY_APP_DATA_DIR :: "antigravity-acp" // pi's Antigravity extension's agy folder (decision: tabs share it)
AGY_GET :: "https://antigravity.google/docs/getting-started"
AGY_MISSING :: "Antigravity (agy) is not installed: install it with Google's installer (" + AGY_GET + "), then use Refresh shell environment or restart Deckhand"
AGY_MISSING_NOTE :: " — Antigravity not installed"
AGY_MISSING_HINT :: "Antigravity (agy) is still not installed (or not on your login PATH): install it (" + AGY_GET + "), or add its folder (~/.local/bin) to PATH in your shell's login profile, then press Restart"
AGY_NO_TYPING :: "Deckhand types nothing into an Antigravity tab yet: type it in the tab yourself"
AGY_REMOTE :: "its Deckhand is too old to start Antigravity tabs: update Deckhand there (Update in its row's menu in the sidebar), then try again" // after "on <machine>: " (machine_route.odin)

// agy, or why there is none: the login shell's PATH, then ~/.local/bin (Google's installer's
// folder); its hidden --app_data_dir when this agy takes it, else its default folder with a note.
AGY_TAB_CMD :: HARNESS_FOUND_AGY_SH + `command -v agy >/dev/null 2>&1 || { case "${HOME:-}" in /*) if [ -f "$HOME/.local/bin/agy" ] && [ -x "$HOME/.local/bin/agy" ]; then printf '%s\n' "Deckhand: Antigravity is installed at $HOME/.local/bin/agy but is not on your login shell's PATH; starting it from there. Add ~/.local/bin to PATH in your shell's login profile (~/.zprofile for zsh) so other tools find it too."; PATH="$HOME/.local/bin:$PATH"; export PATH; fi;; esac; }; command -v agy >/dev/null 2>&1 || { printf '%s\n' "Antigravity (agy) was not found on your login shell's PATH:" "  $PATH" "nor in ~/.local/bin." "Install it with Google's installer (` + AGY_GET + `), then open an Antigravity tab again."; exit 127; }; if agy --app_data_dir ` + AGY_APP_DATA_DIR + ` help >/dev/null 2>&1; then exec agy --app_data_dir ` + AGY_APP_DATA_DIR + ` "$@"; fi; printf '%s\n' "Deckhand: this agy does not take --app_data_dir, so this tab runs on agy's default folder: its sign-in and conversations are not the ones pi's Antigravity uses."; exec agy "$@"`

// What an Antigravity tab runs: DECKHAND_AGY_CMD (tests: a fake agy, given the same "$@"), else
// agy (AGY_TAB_CMD); in test mode never the real agy.
agy_tab_cmd :: proc(bin := "") -> string {
	if c := hook_env(.Agy_Cmd); c != "" do return c
	when TEST_HOOKS {
		if test_mode() {
			test_mode_refused("agy")
			return TEST_NO_AGY_CMD
		}
	}
	return strings.concatenate({harness_found_sh(bin), AGY_TAB_CMD}, context.temp_allocator)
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
	{"--app_data_dir", "Deckhand picks agy's folder"},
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

// Starts agy in the tab's terminal (claude_start's .Agy). No token, no account (agy's own
// sign-in), Deckhand's nothing but the folder it shares with pi.
agy_start :: proc(s: ^Open_Session, t: ^Term, tab_id: u64, ct: ^Claude_Tab, cwd: string, flags := true, defaults := false) -> (ok: bool, why: string) {
	if ct.account != "" {
		why = "Antigravity tabs have no accounts yet: this tab names one. Open a new Antigravity tab."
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
	argv := shell_script_argv(login_shell(), agy_tab_cmd(harness_path(.Agy)), "agy")
	append(&argv, ..args)
	socket_forget_tab(tab_id) // no token: nothing agy runs reaches Deckhand (an earlier run's dies too)
	env := pi_extra_env({})
	agy_heard_forget(tab_id)
	if !term_start(t, argv[:], cwd, env_with_legacy(env), {kind = .Agy}) do return false, ""
	claude_run_started(tab_id, t, ct) // its pid in tokens.json, as a plain Codex tab's: never a token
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

// The Antigravity tabs whose agy reported something other than its start's sign-in block in this
// run (agy_status_hold).
@(private = "file")
agy_heard: map[u64]bool

agy_heard_forget :: proc(tab_id: u64) {delete_key(&agy_heard, tab_id)}

// Whether an Antigravity tab's OSC 7501 summary waits (status_pump): agy says `blocked:kind=auth`
// for a moment at every start, before its first idle; until it says anything else in this run, a
// sign-in block is not news (it would ring and mark the tab at each start).
agy_status_hold :: proc(tab: ^Tab, sum: Prog_Summary) -> bool {
	if tab == nil do return false
	ct, is := tab.kind.(Claude_Tab)
	if !is || ct.harness != .Agy do return false
	if agy_heard[tab.id] do return false
	if sum.state == .Blocked && sum.kind == .Auth do return true
	if sum.state != .None {
		if agy_heard == nil do agy_heard = make(map[u64]bool, runtime.heap_allocator())
		agy_heard[tab.id] = true
	}
	return false
}

AGY_NO_ACCOUNTS :: "Antigravity tabs have no accounts yet: they run on agy's own sign-in"
