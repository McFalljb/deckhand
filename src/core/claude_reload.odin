package core

// Hot reload and version drift for Claude tabs: reload.odin's parity for Claude Code.
//
// Claude Code applies most of its configuration to a running session by itself (its docs,
// "When edits take effect"): settings files (user, project, local; permissions, hooks, env),
// keybindings.json, skills and subagents in folders that existed when it started. Those are
// never watched here: no bar for them. What a running session reads only when it starts:
//
//   instructions  CLAUDE.md and CLAUDE.local.md in the cwd and every folder above it (and
//                 .claude/CLAUDE.md), and the config folder's CLAUDE.md
//   rules, output styles, commands   <config>/{rules,output-styles,commands}/ and the cwd's
//                 .claude/{rules,output-styles,commands}/
//   MCP servers   the cwd's .mcp.json
//   new folders   <config>/{agents,skills}/ and the cwd's .claude/{agents,skills}/ when they
//                 appear (Claude Code watches only folders that existed at its start)
//   plugins       `enabledPlugins` in <config>/settings.json and the cwd's
//                 .claude/settings{,.local}.json (CLAUDE_RESTART_KEYS): the rest of those files
//                 is live, so only that key's value is compared (restart_keys_digest)
//   the plugin    Deckhand's own plugin (--plugin-dir): its manifest, hooks, skill, bin
//
// There is no /reload for those: the bar offers Restart (claude_restart_changed), the same
// conversation again with --resume <its session id> in the same tab, as the dead tab's
// Restart does (dead_tab.odin). A tab restarts only when idle: its turn idle per the hooks and
// per OSC 7501, nothing typed or held, no subagent running; busy ones wait; a tab that never
// reported its session id (no --resume possible) is left alone. Restarting stops what Claude
// runs in the background (background shells, monitors), which Deckhand sees only as of Claude's
// last turn (claude_panels.odin): the user always confirms, and the confirmation names them. Only the user's own restart replays the tab's saved flags (CLAUDE-TABS.md §3).
//
// Claude Code's version: `claude` is found as the tab's command finds it (the children's
// PATH, ~/.local/bin, ~/.claude/local; DECKHAND_CLAUDE_BIN in tests; none while
// DECKHAND_CLAUDE_CMD replaces claude) and its version read from where it links to, by stat and
// readlink only: never run (native install: .../versions/<v>; Homebrew: Caskroom/claude-code/<v>;
// npm: the package's package.json). An unknown layout: the file's identity (inode, time,
// size). Each Claude tab records it when first seen running (Tab.reload.version); another one
// on disk shows "Claude Code updated to X — Restart N idle Claude tabs".
//
// Never read, watched or listed here: credentials, account state, transcripts, caches
// (claude_credential: .credentials.json, .claude.json, everything in the config folder but its
// config files). Only file times and sizes are looked at, never contents (an npm install's
// package.json excepted, for its version; and a settings file's CLAUDE_RESTART_KEYS, only once
// its stamp changed). Transcripts are read elsewhere, for rows only: claude_disk.odin (sessions
// found on disk; never credentials).

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:hash"
import jg "../jsonguard"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:sync"
import "core:time"

// Set atomically when skills_sync_harnesses_locked creates/updates harness-skills/ so
// cold-start Codex/Agy/Copilot watchers pick up newly created harness-skills dirs on the next poll.
@(private = "package")
codex_skills_watcher_dirty: bool
@(private = "package")
agy_skills_watcher_dirty: bool
@(private = "package")
copilot_skills_watcher_dirty: bool

@(private = "package")
claude_reload_mark_skills_dirty :: proc() {
	sync.atomic_store(&codex_skills_watcher_dirty, true)
	sync.atomic_store(&agy_skills_watcher_dirty, true)
	sync.atomic_store(&copilot_skills_watcher_dirty, true)
}

CLAUDE_RELOAD_FOLDER_MAX :: 256 // entries a watched folder's digest looks at
CLAUDE_FIND_EVERY :: 10 * time.Second // claude looked for again (PATH may change)

Claude_File_Class :: enum u8 {
	Ignored, // not Claude Code's, or never looked at (credentials, state)
	Live, // Claude Code applies it to a running session itself
	Restart, // a running session reads it only at start
}

// The Claude bars' model (State.reload.claude). Changed by commands only.
Claude_Reload_Info :: struct {
	gen:              u64, // bumped by every reported change
	changed:          [dynamic]string, // files changed (Details), at most RELOAD_CHANGED_MAX
	changed_more:     int,
	from_save:        bool, // an editor save: the bar shows even with nothing to restart
	dismissed:        bool, // Later: the settings bar hides until the next change
	version:          string, // claude's version on disk ("" = unknown; may be "a new build")
	ident:            string, // what identifies it (the version, or "build:…"); "" = unknown
	update_dismissed: bool, // Later on the update bar: until the next version
}

// claude_restart_changed: restart the running Claude tabs a changed file needs it for (update:
// those on an older claude; all: every one, changed or not); idle ones now, busy ones once idle.
Claude_Restart_Changed :: struct {
	update:  bool `cmd:"omit"`,
	all:     bool `cmd:"omit"`,
	confirm: string `cmd:"omit,log=token,full,last"`, // class session_restart
	harness: Harness `cmd:"codec=harness_ct"`, // .Codex: the Codex tabs (codex_file_class; no update bar); else Claude's
}
// claude_reload_later: hide the bar (update: the update bar), drop waiting restarts.
Claude_Reload_Later :: struct {
	update:  bool `cmd:"omit"`,
	harness: Harness `cmd:"codec=harness_ct"`, // .Codex: the Codex bar; else Claude's
}
// Internal: watched Claude files changed (after the debounce), or claude's version on disk is
// known or changed. Scopes as Reload_Watch's ("" every Claude tab, else a folder).
Claude_Reload_Watch :: struct {
	paths:     []string `cmd:"key=files,codec=files"`,
	more:      int `cmd:"-"`,
	scopes:    []string `cmd:"-"`,
	version:   string `cmd:"omit,last"`, // "" = unchanged
	ident:     string `cmd:"-"`,
	from_save: bool `cmd:"-"`,
	harness:   Harness `cmd:"codec=harness_ct"`, // .Codex: Codex's files (no version); else Claude's
}
// Internal: a Claude tab whose restart waited for idle restarts now, if still idle.
Claude_Reload_Kick :: struct {
	tab_id: u64,
}
// claude_restart_anyway: a Claude tab whose restart waits only for subagents silent for
// CLAUDE_AGENT_STALE (claude_subagents_silent; they may still work) restarts now; the user's, who
// confirms. Nothing restarts such a tab automatically.
Claude_Restart_Anyway :: struct {
	tab_id:  u64,
	confirm: string `cmd:"omit,log=token,full"`, // class session_restart
}

// What a waiting restart's note says of a tab whose subagents are all silent (busy_why): the
// window's bar finds the tab by it and offers Restart anyway.
CLAUDE_SILENT_NOTE :: "a subagent silent for "

// ---- where Claude Code keeps things ----

// CLAUDE_CONFIG_DIR as Claude tabs get it (the children's environment), else this process's.
@(private = "file")
config_env :: proc() -> string {
	if login_env.children != nil {
		v, _ := env_lookup(login_env.children, "CLAUDE_CONFIG_DIR")
		return v
	}
	return os.get_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
}

// Claude Code's config folder: CLAUDE_CONFIG_DIR when absolute, else ~/.claude. Temp-allocated.
claude_config_dir :: proc() -> string {
	if v := config_env(); filepath.is_abs(v) {
		c, _ := filepath.clean(v, context.temp_allocator)
		return c
	}
	h := strings.trim_right(os.get_env("HOME", context.temp_allocator), "/")
	if h == "" do return ""
	return strings.concatenate({h, "/.claude"}, context.temp_allocator)
}

// The config folder's files a user edits (anything else at its top is Claude Code's state).
@(private = "file")
CONFIG_FILES :: [?]string{"settings.json", "settings.local.json", "CLAUDE.md", "keybindings.json"}
// Its folders of the user's own config (skills, subagents, commands…); open in the editor.
CLAUDE_CONFIG_FOLDERS :: [?]string{"agents", "skills", "commands", "output-styles", "rules", "hooks", "themes", "workflows"}

@(private = "file")
under :: proc(p, dir: string) -> bool {return dir != "" && len(p) > len(dir) && strings.has_prefix(p, dir) && p[len(dir)] == '/'}

// A Claude Code file Deckhand never lists, reads, watches or opens: its credentials
// (.credentials.json), its account and MCP state (.claude.json and its backups, wherever they
// are), and everything in a Claude config folder but the user's config (CONFIG_FILES and
// CLAUDE_CONFIG_FOLDERS): transcripts (projects/), history, sessions, file history, caches,
// plugins' data, and whatever a newer Claude Code adds there. Config folders: every one of
// claude_config_dirs (~/.claude and CLAUDE_CONFIG_DIR, each also where it links to), and any
// folder that directly holds a .credentials.json or .claude.json (another profile's). A folder
// that is HOME or above it (by any name) is never one: the names only (never all of HOME).
// One reader looks into the account file on purpose: claude_lists.odin keeps the names (and
// transport) of its top-level mcpServers for Settings, nothing else of it.
// p: clean and absolute (settings_credential also checks where it links to, and hard links by
// inode).
claude_credential :: proc(p: string) -> bool {
	base := strings.to_lower(filepath.base(p), context.temp_allocator) // any case: .CLAUDE.JSON is .claude.json on a volume that ignores it
	if base == ".credentials.json" || base == ".claude.json" || strings.has_prefix(base, ".claude.json.") do return true
	home := strings.trim_right(os.get_env("HOME", context.temp_allocator), "/")
	homes := [2]string{home, fs_real(home)}
	home_or_above :: proc(d: string, homes: [2]string) -> bool {
		if d == "" || d == "/" do return true
		for h in homes do if h != "" && (d == h || under(h, d)) do return true
		return false
	}
	for cfg in claude_config_dirs() {
		for c in ([2]string{cfg, fs_real(cfg)}) {
			if home_or_above(c, homes) || !under(p, c) do continue
			return !claude_config_entry(p, c)
		}
	}
	// any other folder holding Claude's sign-in or account file is a config folder too (not a
	// user's home folder: ~/.claude.json lives there without CLAUDE_CONFIG_DIR)
	for d := filepath.dir(p); !home_or_above(d, homes); d = filepath.dir(d) {
		if user_home(d) do continue
		if claude_marked(d) do return !claude_config_entry(p, d)
	}
	return false
}

// The config folders Deckhand guards, whichever CLAUDE_CONFIG_DIR names now: ~/.claude and
// CLAUDE_CONFIG_DIR (claude_config_dir; a relative one is not Claude's and is ignored).
// Temp-allocated.
claude_config_dirs :: proc() -> []string {
	// and every account's folder, found or added, also removed ones (claude_accounts.odin)
	return claude_account_dirs(.Claude)
}

// Whether p (under the config folder c) is the user's config: a CONFIG_FILES file at its top,
// or anything in a CLAUDE_CONFIG_FOLDERS folder.
claude_config_entry :: proc(p, c: string) -> bool {
	first, _, rest := strings.partition(p[len(c) + 1:], "/")
	for f in CLAUDE_CONFIG_FOLDERS do if first == f do return true
	if rest == "" do for f in CONFIG_FILES do if first == f do return true
	return false
}

// Whether d is a user's home folder (another user's, or this one's when HOME is elsewhere).
@(private = "file")
user_home :: proc(d: string) -> bool {
	parent := filepath.dir(d)
	return parent == "/Users" || parent == "/home" || d == "/root" || d == "/var/root"
}

// Uncached stat-only check whether folder d directly holds Claude's sign-in or account file.
// Thread-safe: touches no globals.
claude_dir_marked :: proc(d: string) -> bool {
	if d == "" do return false
	for f in ([2]string{".credentials.json", ".claude.json"}) {
		if k, _ := path_stat(strings.concatenate({d, "/", f}, context.temp_allocator)); k == .File do return true
	}
	return false
}

// Whether folder d directly holds Claude's sign-in or account file (stat only, never read);
// remembered for a second (a tree or a changes list asks for many paths at once).
@(private = "file")
marks: map[string]bool
@(private = "file")
marks_at: time.Tick
@(private = "file")
claude_marked :: proc(d: string) -> bool {
	if fsnap_reading do return claude_dir_marked(d) // a snapshot's miss is no answer to keep (fsnap.odin)
	if marks_at == {} || time.tick_since(marks_at) > time.Second {
		for k in marks do delete(k, runtime.heap_allocator())
		clear(&marks)
		marks_at = time.tick_now()
	}
	if v, ok := marks[d]; ok do return v
	v := claude_dir_marked(d)
	if marks == nil do marks = make(map[string]bool, runtime.heap_allocator())
	if len(marks) < 4096 do marks[strings.clone(d, runtime.heap_allocator())] = v
	return v
}

// Tests: the next claude_marked (and live_cred_marks) looks again, as it does once its second is up.
when ODIN_TEST {
	claude_marks_forget :: proc() {
		marks_at = {}
		live_cred_marks_forget()
	}
}

// The files of Claude Code's whose other names (hard links) are refused too (credential_ids).
claude_credential_files :: proc() -> []string {
	out := make([dynamic]string, context.temp_allocator)
	for cfg in claude_config_dirs() do append(&out, strings.concatenate({cfg, "/.credentials.json"}, context.temp_allocator), strings.concatenate({cfg, "/.claude.json"}, context.temp_allocator))
	if h := strings.trim_right(os.get_env("HOME", context.temp_allocator), "/"); h != "" do append(&out, strings.concatenate({h, "/.claude.json"}, context.temp_allocator))
	return out[:]
}

// Whether a running Claude session picks up a change of path by itself, needs a restart, or
// Deckhand ignores it (see the top of the file).
claude_file_class :: proc(path: string) -> Claude_File_Class {
	if path == "" || !filepath.is_abs(path) do return .Ignored
	p, _ := filepath.clean(path, context.temp_allocator)
	if settings_credential(p) do return .Ignored // Claude's state and credentials too (claude_credential)
	if plugin := claude_plugin_dir(); plugin != "" && (under(p, plugin) || under(p, fs_real(plugin))) do return .Restart
	if adir := subagent_profiles_dir(context.temp_allocator); adir != "" && strings.has_suffix(p, ".md") {
		real_adir := fs_real(adir)
		if under(p, adir) || (real_adir != "" && under(p, real_adir)) do return .Restart
	}
	if pdir := prompt_library_dir(context.temp_allocator); pdir != "" && strings.has_suffix(p, ".md") {
		real_pdir := fs_real(pdir)
		if under(p, pdir) || (real_pdir != "" && under(p, real_pdir)) do return .Restart
	}
	if strings.has_suffix(p, ".md") && strings.contains(p, "/.deckhand/prompts/") do return .Restart
	switch filepath.base(p) {
	case "CLAUDE.md", "CLAUDE.local.md", ".mcp.json": return .Restart
	}
	rel := ""
	for cfg in claude_account_dirs(.Claude) do if under(p, cfg) {
		rel = p[len(cfg) + 1:]
		break
	}
	if rel == "" do if i := strings.last_index(p, "/.claude/"); i >= 0 do rel = p[i + len("/.claude/"):]
	if rel == "" do return .Ignored
	first, _, rest := strings.partition(rel, "/")
	switch first {
	case "settings.json", "settings.local.json", "keybindings.json":
		if rest == "" do return .Live
	case "skills", "agents":
		if rest != "" do return .Live
	case "rules", "output-styles", "commands":
		if rest != "" do return .Restart
	}
	return .Ignored
}

// What a running Codex reads only when it starts, in a Codex home (each account's; docs/CODEX.md
// §6b): its config, its instructions, its hooks (Codex loads and trusts them at start), custom
// prompts and execution rules. Not here: skills/ (Codex watches its skill files itself: the
// app-server's skills/changed), hooks/ (scripts run anew each time), and everything else in a
// home, Codex's state (codex_credential: never watched).
CODEX_RESTART_FILES := [?]string{"config.toml", "AGENTS.md", "AGENTS.override.md", "hooks.json"}
CODEX_RESTART_FOLDERS := [?]string{"prompts", "rules"}
// Of those, the ones polled: rules/ only on the user's save (Codex appends to rules/default.rules
// itself on "always allow"); config.toml by its content less what Codex writes itself
// (codex_config_digest), never by its stamp.
CODEX_POLLED_FOLDERS := [?]string{"prompts"}
// The project's instructions Codex reads at start, in the cwd and each folder up to the
// repository's root.
CODEX_PROJECT_FILES := [?]string{"AGENTS.md", "AGENTS.override.md"}

// Whether a running Codex session picks up a change of path by itself (.Live), needs a restart,
// or Deckhand ignores it (Codex's state and anything not Codex's). p: absolute.
codex_file_class :: proc(path: string) -> Claude_File_Class {
	if path == "" || !filepath.is_abs(path) do return .Ignored
	p, _ := filepath.clean(path, context.temp_allocator)
	if settings_credential(p) do return .Ignored // Codex's sign-in and state too (codex_credential)
	for home in claude_account_dirs(.Codex) do for c in ([2]string{home, fs_real(home)}) {
		if c == "" || !under(p, c) do continue
		first, _, rest := strings.partition(p[len(c) + 1:], "/")
		if rest == "" && slice.contains(CODEX_RESTART_FILES[:], first) do return .Restart
		if rest != "" && slice.contains(CODEX_RESTART_FOLDERS[:], first) do return .Restart
		if rest != "" && first == "skills" do return .Live
		return .Ignored
	}
	if slice.contains(CODEX_PROJECT_FILES[:], filepath.base(p)) do return .Restart
	return .Ignored
}

// ---- claude's version, by looking only ----

// The `claude` a Claude tab would start ("" = none found, or tests replace claude): harness_path
// (harness.odin: the children's PATH, ~/.local/bin and ~/.claude/local, as CLAUDE_TAB_CMD looks,
// else what the login shell named). Tests: DECKHAND_CLAUDE_BIN, the binary to look at. Stat only.
claude_binary_path :: proc() -> string {
	if b := hook_env(.Claude_Bin); filepath.is_abs(b) do return b
	if hook_env(.Claude_Cmd) != "" do return ""
	return harness_path(.Claude)
}

// claude's version from where bin links to (never run): the native installer, Homebrew's cask, npm
// (bun and mise's npm backend too), nix's store, mise's installs, a pnpm or nix wrapper script's
// target; label "" when the layout does not say;
// ident is the version, or for an unknown layout its file's identity ("build:…"); both "" when
// bin is missing.
claude_version_of :: proc(bin: string) -> (label, ident: string) {
	bin := volta_target(.Claude, bin) // a Volta shim: the package it runs (harness_node.odin)
	real := fs_real(bin)
	k, st := path_stat(real != "" ? real : bin)
	if k != .File do return "", ""
	if real == "" do real = bin
	ok_version :: proc(v: string) -> bool {
		if v == "" || len(v) > 40 || v[0] < '0' || v[0] > '9' do return false
		for c in v do if !(c >= '0' && c <= '9' || c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c == '.' || c == '-' || c == '+' || c == '_') do return false
		return true
	}
	// native installer: .../claude/versions/<version>
	if i := strings.last_index(real, "/versions/"); i >= 0 {
		v, _, _ := strings.partition(real[i + len("/versions/"):], "/")
		if ok_version(v) do return v, v
	}
	// Homebrew cask: .../Caskroom/claude-code/<version>/claude (or the claude-code@latest cask's)
	for cask in ([]string{"/Caskroom/claude-code/", "/Caskroom/claude-code@latest/"}) {
		if i := strings.last_index(real, cask); i >= 0 {
			v, _, _ := strings.partition(real[i + len(cask):], "/")
			if ok_version(v) do return v, v
		}
	}
	// npm, bun, mise's npm backend: .../node_modules/@anthropic-ai/claude-code/<entry>: its package.json
	if i := strings.last_index(real, "/@anthropic-ai/claude-code/"); i >= 0 {
		pj := fmt.tprintf("%s/package.json", real[:i + len("/@anthropic-ai/claude-code")])
		if v := pkg_version(pj); ok_version(v) do return v, v
	}
	// nix: /nix/store/<hash>-claude-code-<version>/… (a profile's bin/claude links there)
	if i := strings.last_index(real, "/nix/store/"); i >= 0 {
		seg, _, _ := strings.partition(real[i + len("/nix/store/"):], "/")
		if _, dash, rest := strings.partition(seg, "-"); dash != "" && strings.has_prefix(rest, "claude-code-") {
			if v := rest[len("claude-code-"):]; ok_version(v) do return v, v
		}
	}
	// mise: …/mise/installs/<tool with claude-code in its name>/<version>/…
	if i := strings.last_index(real, "/mise/installs/"); i >= 0 {
		tool, _, rest := strings.partition(real[i + len("/mise/installs/"):], "/")
		v, _, _ := strings.partition(rest, "/")
		if strings.contains(tool, "claude-code") && ok_version(v) do return v, v
	}
	// a wrapper or shim script (pnpm's, nix's makeWrapper) naming the npm package: its package.json
	if pkg := script_target(real, "node_modules/@anthropic-ai/claude-code"); pkg != "" {
		if v := pkg_version(fmt.tprintf("%s/package.json", pkg)); ok_version(v) do return v, v
	}
	return "", fmt.tprintf("build:%d:%d:%d", st.inode, st.mtime, st.size)
}

// The bar's word for a version: "2.1.301", or "a new build" for an unknown layout.
claude_version_label :: proc(v: string) -> string {
	if v == "" || strings.has_prefix(v, "build:") do return "a new build"
	return v
}

// Whether a Claude tab started with another claude than the one on disk.
claude_reload_outdated :: proc(t: ^Tab) -> bool {
	v := state.reload.claude.ident
	if !harness_is_claude(tab_harness(t^)) do return false // claude's version is not Codex's or agy's
	return v != "" && t.reload.version != "" && t.reload.version != v
}

// ---- which tabs can restart now ----

// How a Claude tab can take a restart now: Idle (turn idle per the hooks and OSC 7501, nothing
// typed or held, no subagent running), Busy, Blocked (a subagent runs), No_Bridge (it never
// reported its session id: --resume is not possible).
claude_restart_class :: proc(t: ^Tab) -> Reload_Class {
	if replica_process do return t.live.claude_restart // the core's (Tab_Live)
	ct, is := &t.kind.(Agent_Tab)
	if !is do return .No_Bridge
	if ct.session_id == "" do return .No_Bridge
	if ct.turn != .Idle do return .Busy // starting, working, or a dialog
	if v := tab_status_view(t^); v.source == .Osc7501 && (v.state == .Working || v.state == .Blocked) do return .Busy
	if claude_typed(t.id) || len(ct.held) > 0 do return .Busy
	if claude_subagents_running(t.id) > 0 do return .Blocked
	return .Idle
}

// Why a busy Claude tab waits, for Details, notes and Restart session confirmations.
claude_busy_why :: proc(t: ^Tab) -> string {
	return busy_why(t)
}

// Why a busy Claude tab waits, for Details and notes.
@(private = "file")
busy_why :: proc(t: ^Tab) -> string {
	ct, _ := t.kind.(Agent_Tab)
	switch {
	case ct.turn == .Waiting:                      return "waiting for you"
	case ct.turn == .Unknown:                      return "starting"
	case claude_typed(t.id):                       return "you are typing"
	case len(ct.held) > 0:                         return "a message waits for it"
	case claude_subagents_running(t.id) > 0:
		if d := claude_subagents_silent(t.id); d > 0 do return strings.concatenate({CLAUDE_SILENT_NOTE, silent_span(d)}, context.temp_allocator)
		return "a subagent runs"
	}
	return "working"
}

// "2h 05m", "45m" (whole minutes: the note changes at most once a minute).
@(private = "file")
silent_span :: proc(d: time.Duration) -> string {
	m := int(d / time.Minute)
	if m < 60 do return fmt.tprintf("%dm", m)
	return fmt.tprintf("%dh %02dm", m / 60, m % 60)
}

@(private = "file")
tab_cwd :: proc(s: ^Open_Session, t: ^Tab) -> string {return t.cwd != "" ? t.cwd : s.cwd}

// A scope for one account's config folder: only its tabs read those files. "" (every tab) while
// the running tabs (of that harness) all have one account, as before accounts.
@(private = "file")
ACCOUNT_SCOPE :: "account:"
@(private = "file")
account_scope :: proc(cfg: string, h: Harness) -> string {
	if len(accounts_now(h)) <= 1 do return ""
	return strings.concatenate({ACCOUNT_SCOPE, cfg}, context.temp_allocator)
}

// The account folders of the running Claude (Codex) tabs, sorted (temp).
@(private = "file")
accounts_now :: proc(h: Harness) -> []string {
	out := make([dynamic]string, context.temp_allocator)
	for x in running_harness(h) {
		ct := x.t.kind.(Agent_Tab)
		d := claude_account_dir(ct.account, agent_tab_harness(h))
		if d != "" && !slice.contains(out[:], d) do append(&out, d)
	}
	slice.sort(out[:])
	return out[:]
}

// Whether a Claude (Codex) tab at cwd reads files of scope ("" every tab, an account's scope: its
// tabs, else a folder: at or below).
@(private = "file")
in_scope_tab :: proc(s: ^Open_Session, t: ^Tab, cwd, scope: string) -> bool {
	if strings.has_prefix(scope, ACCOUNT_SCOPE) {
		ct, _ := t.kind.(Agent_Tab)
		return claude_account_dir(ct.account, agent_tab_harness(ct.harness)) == scope[len(ACCOUNT_SCOPE):]
	}
	if strings.has_prefix(scope, PROMPT_WORKSPACE_SCOPE) {
		target := scope[len(PROMPT_WORKSPACE_SCOPE):]
		ws := session_prompt_workspace(s, cwd)
		return ws != "" && (ws == target || fs_real(ws) == target || (fs_real(ws) != "" && fs_real(ws) == fs_real(target)))
	}
	return in_scope(cwd, scope)
}

@(private = "file")
in_scope :: proc(cwd, scope: string) -> bool {
	if scope == "" do return true
	at :: proc(p, d: string) -> bool {
		if p == "" do return false
		return p == d || d == "/" || under(p, d)
	}
	return at(cwd, scope) || at(fs_real(cwd), scope)
}

@(private = "file")
set_version :: proc(t: ^Tab, v: string) {
	if t.reload.version == v do return
	window_state_changed() // also from ticks, outside commands
	delete(t.reload.version)
	t.reload.version = strings.clone(v)
}

@(private = "file")
set_note :: proc(t: ^Tab, note: string) {
	if t.reload.note != note do window_state_changed() // also from ticks, outside commands
	delete(t.reload.note)
	t.reload.note = strings.clone(cut_utf8(one_line(note, context.temp_allocator), RELOAD_NOTE_MAX))
}

// The running Claude tabs (not Home's: it has none), with their sessions (also the palette's
// restart actions: actions.odin).
Claude_Running :: struct {
	s: ^Open_Session,
	t: ^Tab,
}
// not Codex tabs (codex.odin): Claude Code's files and version are not theirs
running_claude :: proc() -> []Claude_Running {return running_harness(.Claude)}

// The running Claude tabs of a harness: Claude Code's (.Claude, or the zero .Pi) or Codex's.
running_harness :: proc(harness: Harness) -> []Claude_Running {
	h := agent_tab_harness(harness)
	out := make([dynamic]Claude_Running, context.temp_allocator)
	for &s in state.open_sessions {
		if s.machine != 0 do continue // another machine's tabs are its core's (machine_mirror.odin)
		for &t in s.tabs {
			if ct, is := t.kind.(Agent_Tab); is && t.machine == 0 && agent_tab_harness(ct.harness) == h && t.status == .Running do append(&out, Claude_Running{&s, &t})
		}
	}
	return out[:]
}

// Stops a running Claude tab and starts it again on its conversation once the old process is
// gone (dead_tab.odin's restart wait: --resume <its session id>, a new token; flags: the
// user's saved flags). The caller checked it is idle.
@(private = "file")
restart_now :: proc(t: ^Tab, flags: bool) {
	pid := stop_claude_tab(t)
	append(&restart_waits, Restart_Wait{tab = t.id, pid = pid, since = time.tick_now(), claude = true, flags = flags})
}

@(private = "file")
ids_json :: proc(b: ^strings.Builder, name: string, tabs: []^Tab, first := false) {
	if !first do strings.write_byte(b, ',')
	fmt.sbprintf(b, `"%s":[`, name)
	for t, i in tabs {
		if i > 0 do strings.write_byte(b, ',')
		fmt.sbprintf(b, "%d", t.id)
	}
	strings.write_byte(b, ']')
}

// ---- commands ----

claude_reload_apply :: proc(cmd: Command, caller: Caller, request_id: u64) -> (r: Result, changed: bool) {
	info := &state.reload.claude
	#partial switch c in cmd {
	case Claude_Restart_Changed:
		kh := agent_tab_harness(c.harness)
		if kh == .Agy do return fail("Antigravity tabs have no reload bar yet"), false
		codex := kh == .Codex
		copilot := kh == .Copilot
		if codex {
			info = &state.reload.codex
			if c.update do return fail("Codex tabs have no update bar"), false
		} else if copilot {
			info = &state.reload.copilot
			if c.update do return fail("Copilot tabs have no update bar"), false
		}
		name := codex ? "Codex" : copilot ? "Copilot" : "Claude"
		now := make([dynamic]^Tab, context.temp_allocator)
		later := make([dynamic]^Tab, context.temp_allocator)
		cut := make([dynamic]^Tab, context.temp_allocator)
		// confirmed (the user's Confirm resends it as the user's): still the asker's restart
		asker := caller
		if c.confirm != "" do for p in state.pending_confirmations {
			if _, is := p.command.(Claude_Restart_Changed); is && p.token == c.confirm do asker = p.caller
		}
		for x in running_harness(c.harness) {
			t := x.t
			if owns_tab(asker, t.id) || restart_waiting(t.id) do continue
			if !c.all && (c.update ? !claude_reload_outdated(t) : !t.reload.stale) do continue
			switch claude_restart_class(t) {
			case .Idle:           append(&now, t)
			case .Busy, .Blocked: append(&later, t)
			case .No_Bridge:      append(&cut, t)
			}
		}
		if len(now) + len(later) == 0 {
			if len(cut) > 0 do return fail(codex ? "no Codex tab here has a conversation yet (or Deckhand's hooks did not run there): new settings apply when you restart it" : copilot ? "no Copilot tab here has a conversation yet (or Deckhand's hooks did not run there): new settings apply when you restart it" : "no Claude tab here has reported its conversation (its plugin's hooks did not run): restart it by hand"), false
			if c.all do return fail(fmt.tprintf("no %s tab is running", name)), false
			return fail(c.update ? "no Claude tab runs an older Claude Code" : fmt.tprintf("no %s tab needs a restart", name)), false
		}
		n := len(now) + len(later)
		what := fmt.tprintf("restart %d Claude tab%s%s? Each resumes its conversation; background work Claude started there (background shells, monitors) stops.", n, n == 1 ? "" : "s", c.update && !c.all ? fmt.tprintf(" on Claude Code %s", claude_version_label(info.version)) : "")
		if codex do what = fmt.tprintf("restart %d Codex tab%s? Each resumes its conversation; what Codex runs there now (its commands, background terminals) stops.", n, n == 1 ? "" : "s")
		if copilot do what = fmt.tprintf("restart %d Copilot tab%s? Each resumes its conversation; what Copilot runs there now (its commands, background terminals) stops.", n, n == 1 ? "" : "s")
		if len(later) > 0 do what = fmt.tprintf("%s %d busy tab%s wait%s until idle.", what, len(later), len(later) == 1 ? "" : "s", len(later) == 1 ? "s" : "")
		// what runs there now, as Claude's last turn reported it (claude_panels.odin)
		for x in ([][dynamic]^Tab{now, later}) do for t in x do if bg := claude_background_names(t.id); bg != "" do what = fmt.tprintf("%s Running in %s: %s.", what, cut_utf8(one_line(t.title, context.temp_allocator), 40), bg)
		// always asked, by the user: Deckhand sees Claude's background work only as of its last turn
		gr, go_on, ch := confirm_gate(cmd, .Session_Restart, caller, c.confirm, what, force_ask = caller.kind != .Internal)
		if !go_on do return gr, ch
		flags := asker.kind == .UI // the saved flags are the user's to replay, on the user's restart (CLAUDE-TABS.md §3)
		for t in now do restart_now(t, flags)
		for t in later {
			t.reload.queued, t.reload.flags, t.reload.all = .Restart, flags, c.all
			set_note(t, fmt.tprintf("restarts when idle (%s)", busy_why(t)))
		}
		if c.all {
			// every tab: the bars' own restarts are done too, or wait with the rest
		} else if c.update do info.update_dismissed = false
		else {
			info.dismissed = false
			info.from_save = false
		}
		b := strings.builder_make(context.temp_allocator)
		strings.write_byte(&b, '{')
		ids_json(&b, "restarting", now[:], first = true)
		ids_json(&b, "queued", later[:])
		ids_json(&b, "no_session", cut[:])
		strings.write_byte(&b, '}')
		return {ok = true, data = strings.to_string(b)}, true
	case Claude_Reload_Later:
		info = claude_reload_info(c.harness)
		if c.update && agent_tab_harness(c.harness) == .Claude do info.update_dismissed = true
		else {
			info.dismissed = true
			info.from_save = false
		}
		for x in running_harness(c.harness) do if x.t.reload.queued == .Restart {
			x.t.reload.queued, x.t.reload.flags, x.t.reload.all = .None, false, false
			set_note(x.t, "")
		}
		return {ok = true}, true
	case Claude_Reload_Watch:
		info = claude_reload_info(c.harness)
		if len(c.paths) > 0 || c.more > 0 {
			// a new round: Details lists only what changed since nothing was pending
			pending := false
			for x in running_harness(c.harness) do if x.t.reload.stale || x.t.reload.queued != .None do pending = true
			if !pending {
				for p in info.changed do delete(p)
				clear(&info.changed)
				info.changed_more = 0
			}
			info.gen += 1
			for p in c.paths {
				if slice.contains(info.changed[:], p) do continue
				if len(info.changed) < RELOAD_CHANGED_MAX do append(&info.changed, strings.clone(p))
				else do info.changed_more += 1
			}
			info.changed_more += c.more
			for x in running_harness(c.harness) {
				cwd := tab_cwd(x.s, x.t)
				for scope in c.scopes do if in_scope_tab(x.s, x.t, cwd, scope) {
					x.t.reload.stale = true
					x.t.reload.stale_gen = info.gen
					break
				}
			}
			info.dismissed = false
			if c.from_save do info.from_save = true
		}
		if agent_tab_harness(c.harness) == .Claude && c.ident != "" && c.ident != info.ident {
			first := info.ident == ""
			delete(info.ident)
			delete(info.version)
			info.ident = strings.clone(c.ident)
			info.version = strings.clone(c.version)
			info.update_dismissed = false
			// tabs seen before the version was known started with this one
			if first do for x in running_claude() do if x.t.reload.version == "" do set_version(x.t, c.ident)
		}
		return {ok = true}, true
	case Claude_Reload_Kick:
		_, t, ct := agent_tab_of(c.tab_id)
		if ct == nil do return fail("no such Claude tab"), false
		if t.reload.queued != .Restart do return {ok = true}, false // dropped meanwhile (Later)
		if t.status != .Running {
			t.reload.queued = .None
			return fail("Claude is not running in this tab"), true
		}
		if !t.reload.all && !t.reload.stale && !claude_reload_outdated(t) {
			t.reload.queued = .None // restarted some other way meanwhile
			set_note(t, "")
			return {ok = true}, true
		}
		if claude_restart_class(t) != .Idle do return {ok = true}, false // again when idle
		restart_now(t, t.reload.flags)
		return {ok = true}, true
	case Claude_Restart_Anyway:
		_, t, ct := agent_tab_of(c.tab_id)
		if ct == nil || !harness_is_claude(ct.harness) do return fail("no such Claude tab"), false
		if t.status != .Running do return fail("Claude is not running in this tab"), false
		if t.reload.queued != .Restart do return fail("no restart waits in this tab"), false
		class := claude_restart_class(t)
		silent := claude_subagents_silent(t.id)
		if class != .Idle && (class != .Blocked || silent == 0) do return fail(fmt.tprintf("this tab's restart waits until it is idle (%s)", busy_why(t))), false
		what := fmt.tprintf("restart %s anyway? It resumes its conversation; background work Claude started there stops.", cut_utf8(one_line(t.title, context.temp_allocator), 40))
		if silent > 0 do what = fmt.tprintf("restart %s anyway? Its subagent has reported nothing for %s, but may still be working (one long step): it stops, with the background work Claude started there.", cut_utf8(one_line(t.title, context.temp_allocator), 40), silent_span(silent))
		gr, go_on, ch := confirm_gate(cmd, .Session_Restart, caller, c.confirm, what, force_ask = true)
		if !go_on do return gr, ch
		restart_now(t, t.reload.flags)
		return {ok = true}, true
	}
	return fail("not a Claude reload command"), false
}

// The snapshot's "claude" object of "reload".
write_claude_reload :: proc(b: ^strings.Builder, r: Claude_Reload_Info) {
	fmt.sbprintf(b, `{{"gen":%d,"changed":`, r.gen)
	write_strings(b, r.changed[:])
	fmt.sbprintf(b, `,"changed_more":%d,"from_save":%v,"dismissed":%v,"version":`, r.changed_more, r.from_save, r.dismissed)
	json_quote(b, r.version)
	fmt.sbprintf(b, `,"update_dismissed":%v}}`, r.update_dismissed)
}

// ---- watching (runtime, main thread) ----

@(private = "file")
Src_Kind :: enum u8 {
	File, // its stamp
	Folder, // the stamps of its files (a digest), and whether it is there
	Exists, // only whether the folder is there
	Keys, // a settings file: its stamp, then the digest of its CLAUDE_RESTART_KEYS' values
	Toml, // Codex's config.toml: its stamp, then codex_config_digest
	Subagent_Profiles, // <notes_root>/instructions/agents/: digest of effective Claude subagent payloads
}

@(private = "file")
Src :: struct {
	path:   string, // owned
	scope:  string, // owned
	kind:   Src_Kind,
	pk:     Path_Kind,
	stamp:   Disk_Stamp,
	digest:  u64,
	keys_ok: bool, // .Keys, .Toml: digest is of a file that parsed (one that does not keeps the last)
}

@(private = "file")
Watcher :: struct {
	srcs:      [dynamic]Src,
	key:       string, // the running tabs' folders the sources were built for (owned)
	last_poll: time.Tick,
	pending:   [dynamic]string, // owned, at most RELOAD_CHANGED_MAX
	more:      int,
	scopes:    [dynamic]string, // owned
	due:       time.Tick,
	has_due:   bool,
	from_save: bool,
	version:   string, // to report (owned; Claude's only)
	ident:     string, // to report (owned; Claude's only)
	bin:       string, // claude's path (owned; "" = none; Claude's only)
	last_find: time.Tick,
}

// One watcher per harness: .Claude (Claude Code's files and version), .Codex (Codex's files:
// codex_file_class; no version). .Pi is reload.odin's, never here.
@(private = "file")
cws: [Harness]Watcher

// The bars' model of a harness (State.reload.claude, State.reload.codex, State.reload.agy, State.reload.copilot).
claude_reload_info :: proc(h: Harness) -> ^Claude_Reload_Info {
	switch agent_tab_harness(h) {
	case .Codex:   return &state.reload.codex
	case .Agy:     return &state.reload.agy
	case .Copilot: return &state.reload.copilot
	case .Claude, .Pi:
	}
	return &state.reload.claude
}

// Forgets the watchers' state (tests).
claude_reload_watch_reset :: proc() {
	for &w in cws {
		for s in w.srcs {
			delete(s.path)
			delete(s.scope)
		}
		for p in w.pending do delete(p)
		for p in w.scopes do delete(p)
		delete(w.srcs)
		delete(w.pending)
		delete(w.scopes)
		delete(w.key)
		delete(w.version)
		delete(w.ident)
		delete(w.bin)
		w = {}
	}
}

// Notes a changed path; reported once nothing changed for RELOAD_DEBOUNCE.
@(private = "file")
pending_add :: proc(w: ^Watcher, path, scope: string, at := time.Tick{}) {
	now := at == {} ? time.tick_now() : at
	if !slice.contains(w.scopes[:], scope) do append(&w.scopes, strings.clone(scope))
	if len(w.pending) >= RELOAD_CHANGED_MAX do w.more += 1
	else if !slice.contains(w.pending[:], path) do append(&w.pending, strings.clone(path))
	w.due = time.tick_add(now, RELOAD_DEBOUNCE)
	w.has_due = true
}

// Reports what changed if the debounce passed (true when it did).
claude_reload_flush :: proc(at := time.Tick{}, harness := Harness.Claude) -> bool {
	h := agent_tab_harness(harness)
	w := &cws[h]
	now := at == {} ? time.tick_now() : at
	if !w.has_due || time.tick_diff(w.due, now) < 0 do return false
	w.has_due = false
	run_command(Claude_Reload_Watch{paths = w.pending[:], more = w.more, scopes = w.scopes[:], version = w.version, ident = w.ident, from_save = w.from_save, harness = h})
	for p in w.pending do delete(p)
	for p in w.scopes do delete(p)
	clear(&w.pending)
	clear(&w.scopes)
	w.more = 0
	delete(w.version)
	delete(w.ident)
	w.version, w.ident = "", ""
	w.from_save = false
	return true
}

// Paths waiting for the debounce (tests).
claude_reload_pending_count :: proc(harness := Harness.Claude) -> int {return len(cws[agent_tab_harness(harness)].pending)}

// The editor saved a file (settings_after_save): one a running Claude session reads only at
// start shows the bar at once; one it applies live, nothing. Codex's: codex_reload_note_save.
claude_reload_note_save :: proc(path: string) {
	codex_reload_note_save(path)
	w := &cws[.Claude]
	if claude_file_class(path) != .Restart {
		// a live settings file: only a change of its CLAUDE_RESTART_KEYS (a watched one)
		p, _ := filepath.clean(path, context.temp_allocator)
		for &s in w.srcs do if s.kind == .Keys && s.path == p {
			if !keys_changed(&s) do return
			pending_add(w, s.path, s.scope)
			w.due = time.tick_now()
			w.from_save = true
			window_state_changed()
			return
		}
		return
	}
	p, _ := filepath.clean(path, context.temp_allocator)
	scope := ""
	plugin := claude_plugin_dir()
	in_config := false
	for cfg in claude_account_dirs(.Claude) do if under(p, cfg) {
		// only a running account's tabs read it (none running: the default's, for new tabs)
		running := accounts_now(.Claude)
		if len(running) > 0 ? !slice.contains(running, cfg) : cfg != claude_config_dir() do return
		in_config = true
		scope = account_scope(cfg, .Claude) // only that account's tabs read it ("" while one account runs)
	}
	in_profiles := false
	if adir := subagent_profiles_dir(context.temp_allocator); adir != "" {
		real_adir := fs_real(adir)
		if under(p, adir) || (real_adir != "" && under(p, real_adir)) do in_profiles = true
	}
	if in_profiles {
		for &s in w.srcs do if s.kind == .Subagent_Profiles {
			d := subagent_profiles_claude_effective_digest()
			if d == s.digest do return
			s.digest = d
			break
		}
	}
	in_plugin := plugin != "" && (under(p, plugin) || (fs_real(plugin) != "" && under(p, fs_real(plugin))))
	in_lib_prompts := false
	if pdir := prompt_library_dir(context.temp_allocator); pdir != "" {
		real_pdir := fs_real(pdir)
		if under(p, pdir) || (real_pdir != "" && under(p, real_pdir)) do in_lib_prompts = true
	}
	if !in_config && !in_plugin && !in_profiles && !in_lib_prompts {
		// a project's file: .deckhand/prompts/ belongs to the owning project workspace;
		// .claude/ belongs to the folder that holds it, else the file's own folder
		if i := strings.last_index(p, "/.deckhand/prompts/"); i > 0 do scope = fmt.tprintf("%s%s", PROMPT_WORKSPACE_SCOPE, p[:i])
		else if i := strings.last_index(p, "/.claude/"); i > 0 do scope = p[:i]
		else do scope = filepath.dir(p)
	}
	pending_add(w, p, scope)
	w.due = time.tick_now()
	w.from_save = true
	window_state_changed()
}

// A save of a file a running Codex reads only at start (codex_file_class), while a Codex tab
// runs: its account's tabs (a home's file; config.toml only when more than Codex's own parts
// changed), or the tabs that read that AGENTS.md (codex_project_dirs).
@(private = "file")
codex_reload_note_save :: proc(path: string) {
	if codex_file_class(path) != .Restart do return
	running := running_harness(.Codex)
	if len(running) == 0 do return
	w := &cws[.Codex]
	p, _ := filepath.clean(path, context.temp_allocator)
	scope := ""
	in_home := false
	for home in claude_account_dirs(.Codex) do for c in ([2]string{home, fs_real(home)}) do if under(p, c) {
		if !slice.contains(accounts_now(.Codex), home) do return // no running tab of that home reads it
		in_home = true
		scope = account_scope(home, .Codex)
	}
	if in_home {
		for &s in w.srcs do if s.kind == .Toml && s.path == p && !keys_changed(&s) do return // only Codex's own parts
	} else {
		// a project's AGENTS.md: only one a running tab reads
		dir := filepath.dir(p)
		reads := false
		for x in running {
			cwd := tab_cwd(x.s, x.t)
			for c in ([2]string{cwd, fs_real(cwd)}) do if c != "" do for d in codex_project_dirs(c) do if d == dir || d == fs_real(dir) do reads = true
		}
		if !reads do return
		scope = dir
	}
	pending_add(w, p, scope)
	w.due = time.tick_now()
	w.from_save = true
	window_state_changed()
}

// Every frame (editor_tick): records each Claude tab's version when it starts, restarts the
// queued ones that are idle now, polls while a Claude (Codex) tab runs, reports after the
// debounce. Claude's and Codex's watchers each.
claude_reload_tick :: proc() {
	for h in ([4]Harness{.Claude, .Codex, .Agy, .Copilot}) do reload_tick_of(h)
}

@(private = "file")
reload_tick_of :: proc(h: Harness) {
	w := &cws[h]
	tabs := running_harness(h)
	kicks := make([dynamic]u64, context.temp_allocator)
	for &s in state.open_sessions do for &t in s.tabs {
		if ct, is := t.kind.(Agent_Tab); is && agent_tab_harness(ct.harness) == h && t.status != .Running && t.reload.started {
			t.reload.started = false
			window_state_changed() // a tick, not a command: the window's replica follows
		}
	}
	for x in tabs {
		t := x.t
		if !t.reload.started {
			// a new process reads every file anew
			t.reload.started = true
			t.reload.stale = false
			window_state_changed()
			if h == .Claude do set_version(t, state.reload.claude.ident)
			if strings.has_prefix(t.reload.note, "restarting") do set_note(t, "restarted")
		}
		if t.reload.queued == .Restart {
			switch claude_restart_class(t) {
			case .Idle:    append(&kicks, t.id)
			case .Blocked: set_note(t, fmt.tprintf("restarts when idle (%s)", busy_why(t))) // a subagent's silence, as it grows (the bar's Restart anyway)
			case .Busy, .No_Bridge:
			}
		}
	}
	for id in kicks do run_command(Claude_Reload_Kick{tab_id = id})
	if len(tabs) == 0 {
		if len(w.srcs) > 0 { 	// stop watching
			claude_reload_build({}, h)
			delete(w.key)
			w.key = ""
		}
		claude_reload_flush(harness = h)
		return
	}
	if w.last_poll == {} || time.tick_since(w.last_poll) > RELOAD_POLL {
		w.last_poll = time.tick_now()
		claude_reload_poll(h)
	}
	if claude_reload_flush(harness = h) do window_state_changed()
}

// Tests: a poll now, and its report as if the debounce passed.
claude_reload_poll_now :: proc(harness := Harness.Claude) {
	claude_reload_poll(agent_tab_harness(harness))
	claude_reload_flush(time.tick_add(time.tick_now(), 2 * RELOAD_DEBOUNCE), harness)
}

// The running tabs' folders (Claude's, or Codex's), sorted.
@(private = "file")
cwds_now :: proc(h: Harness) -> []string {
	out := make([dynamic]string, context.temp_allocator)
	for x in running_harness(h) {
		c := tab_cwd(x.s, x.t)
		if c != "" && !slice.contains(out[:], c) do append(&out, c)
	}
	slice.sort(out[:])
	return out[:]
}

// A folder's digest: the names, times and sizes of what is in it (stat only, never a file's
// contents; at most CLAUDE_RELOAD_FOLDER_MAX entries, 3 levels; hidden names and node_modules
// left out). Only config folders are digested: add never takes a credential or state path.
@(private = "file")
folder_digest :: proc(dir: string) -> u64 {
	h: u64 = 0xcbf29ce484222325
	n := 0
	walk :: proc(d: string, depth: int, h: ^u64, n: ^int) {
		entries, err := os.read_all_directory_by_path(fio(d), context.temp_allocator)
		if err != nil do return
		slice.sort_by(entries, proc(a, b: os.File_Info) -> bool {return a.name < b.name})
		for e in entries {
			if n^ >= CLAUDE_RELOAD_FOLDER_MAX do return
			if strings.has_prefix(e.name, ".") || e.name == "node_modules" do continue
			n^ += 1
			_, st := path_stat(e.fullpath)
			line := fmt.tprintf("%s|%d|%d|%v\n", e.fullpath, st.mtime, st.size, e.type == .Directory)
			h^ = hash.fnv64a(transmute([]u8)line, h^)
			if e.type == .Directory && depth < 3 do walk(e.fullpath, depth + 1, h, n)
		}
	}
	walk(dir, 1, &h, &n)
	return h
}

// The keys of a settings file a running Claude Code reads only at its start (the rest of the
// file it applies live): plugins load when it starts.
CLAUDE_RESTART_KEYS :: [?]string{"enabledPlugins"}
@(private = "file")
SETTINGS_READ_MAX :: 4 << 20 // a settings file larger than this is not looked into

// The digest of a settings file's CLAUDE_RESTART_KEYS values (key order inside them not
// counting); ok false: unreadable, too large or not a JSON object (the caller keeps the last).
// Only those keys are kept; nothing of the file is stored or shown.
@(private = "file")
restart_keys_digest :: proc(path: string) -> (digest: u64, ok: bool) {
	obj: json.Object // a missing file: none of the keys, as a file without them
	if k, st := path_stat(path); k == .File {
		if st.size > SETTINGS_READ_MAX do return 0, false
		data, err := fsio_read_bytes(path, {max_bytes = SETTINGS_READ_MAX})
		if err != .None do return 0, false
		v, jerr := jg.parse(data, .JSON, true, context.temp_allocator)
		if jerr != nil do return 0, false
		is: bool
		if obj, is = v.(json.Object); !is do return 0, false
	} else if k != .Missing do return 0, false
	h: u64 = 0xcbf29ce484222325
	for key in CLAUDE_RESTART_KEYS {
		val, has := obj[key]
		out, merr := json.marshal(val, {sort_maps_by_key = true}, context.temp_allocator)
		if merr != nil do return 0, false
		line := fmt.tprintf("%s=%v:%s\n", key, has, string(out))
		h = hash.fnv64a(transmute([]u8)line, h)
	}
	return h, true
}

// A .Keys source looked at again: true when its restart keys changed since the last look that
// parsed (a missing file has none).
@(private = "file")
keys_changed :: proc(s: ^Src) -> bool {
	k, st := path_stat(s.path)
	if k == s.pk && (k == .Missing || (st.mtime == s.stamp.mtime && st.size == s.stamp.size && st.inode == s.stamp.inode)) do return false
	s.pk, s.stamp = k, st
	d: u64
	ok: bool
	if s.kind == .Toml do d, ok = codex_config_digest(s.path)
	else do d, ok = restart_keys_digest(s.path)
	if !ok do return false // mid-edit or broken: Claude Code keeps what it had too
	if !s.keys_ok {
		// the first readable look (made while it did not parse): the baseline
		s.digest, s.keys_ok = d, true
		return false
	}
	if d == s.digest do return false
	s.digest = d
	return true
}

// The running Claude tabs' owning project workspace roots (matching catalog_launch), sorted.
@(private = "file")
prompt_workspaces_now :: proc(h: Harness) -> []string {
	out := make([dynamic]string, context.temp_allocator)
	for x in running_harness(h) {
		ws := session_prompt_workspace(x.s, tab_cwd(x.s, x.t))
		if ws != "" && !slice.contains(out[:], ws) do append(&out, ws)
	}
	slice.sort(out[:])
	return out[:]
}

// One poll: the sources again if the tabs' folders changed, every source, claude's version.
@(private = "file")
claude_reload_poll :: proc(h: Harness) {
	w := &cws[h]
	now := time.tick_now()
	cwds := cwds_now(h)
	pws := h == .Claude ? prompt_workspaces_now(h) : nil
	key := strings.concatenate({
		strings.join(cwds, "\x00", context.temp_allocator), "\x01",
		strings.join(accounts_now(h), "\x00", context.temp_allocator), "\x02",
		strings.join(pws, "\x00", context.temp_allocator),
	}, context.temp_allocator)
	dirty := (h == .Codex && sync.atomic_exchange(&codex_skills_watcher_dirty, false)) ||
		(h == .Agy && sync.atomic_exchange(&agy_skills_watcher_dirty, false)) ||
		(h == .Copilot && sync.atomic_exchange(&copilot_skills_watcher_dirty, false))
	if key != w.key || dirty {
		delete(w.key)
		w.key = strings.clone(key)
		claude_reload_build(cwds, h)
	}
	for &s in w.srcs {
		switch s.kind {
		case .File:
			k, st := path_stat(s.path)
			if k == s.pk && (k == .Missing || (st.mtime == s.stamp.mtime && st.size == s.stamp.size && st.inode == s.stamp.inode)) do continue
			s.pk, s.stamp = k, st
			pending_add(w, s.path, s.scope, now)
		case .Exists:
			k := path_kind(s.path)
			if (k == .Dir) == (s.pk == .Dir) do continue
			s.pk = k
			pending_add(w, s.path, s.scope, now)
		case .Folder:
			k := path_kind(s.path)
			d := k == .Dir ? folder_digest(s.path) : 0
			if k == s.pk && d == s.digest do continue
			s.pk, s.digest = k, d
			pending_add(w, s.path, s.scope, now)
		case .Keys, .Toml:
			if keys_changed(&s) do pending_add(w, s.path, s.scope, now)
		case .Subagent_Profiles:
			d := subagent_profiles_claude_effective_digest()
			if d == s.digest do continue
			s.digest = d
			pending_add(w, s.path, s.scope, now)
		}
	}
	if h != .Claude do return // only Claude has a version bar
	// claude's version on disk: found again now and then (PATH may change), looked at each poll
	if w.last_find == {} || time.tick_since(w.last_find) > CLAUDE_FIND_EVERY || hook_env(.Claude_Bin) != "" {
		w.last_find = now
		b := claude_binary_path()
		if b != w.bin {
			delete(w.bin)
			w.bin = strings.clone(b)
		}
	}
	if w.bin != "" {
		label, ident := claude_version_of(w.bin)
		if ident != "" && ident != state.reload.claude.ident && ident != w.ident {
			delete(w.version)
			delete(w.ident)
			w.version, w.ident = strings.clone(label), strings.clone(ident)
			w.due = state.reload.claude.ident == "" ? now : time.tick_add(now, RELOAD_DEBOUNCE)
			w.has_due = true
		}
	}
}

// The plugin's files a running Claude read at start (Deckhand's own, --plugin-dir).
@(private = "file")
PLUGIN_FILES :: [?]string{".claude-plugin/plugin.json", "hooks/hooks.json", "skills/deckhand/SKILL.md", "bin/deckhand", "bin/pi-desk"}
@(private = "file")
RESTART_FOLDERS :: [?]string{"rules", "output-styles", "commands"}
@(private = "file")
NEW_FOLDERS :: [?]string{"agents", "skills"} // watched only for appearing (Claude watches them once there)

// The sources for these folders (cwds_now; none = stop). What was known of sources still
// watched is kept, so a change between polls still shows.
claude_reload_build :: proc(cwds: []string, harness := Harness.Claude) {
	h := agent_tab_harness(harness)
	w := &cws[h]
	old := w.srcs
	w.srcs = {}
	if len(cwds) > 0 && h == .Codex do codex_sources(w, cwds)
	else if len(cwds) > 0 && h == .Agy do agy_sources(w, cwds)
	else if len(cwds) > 0 && h == .Copilot do copilot_sources(w, cwds)
	else if len(cwds) > 0 {
		ids := credential_ids() // the sign-in files' ids, once for every source
		// each running tab's account's config folder (claude_accounts.odin), for its tabs only
		accts := accounts_now(.Claude)
		if len(accts) == 0 do accts = []string{claude_config_dir()} // none running: the default's
		for cfg in accts {
			sc := account_scope(cfg, .Claude)
			add(w, fmt.tprintf("%s/CLAUDE.md", cfg), sc, .File, ids)
			for d in RESTART_FOLDERS do add(w, fmt.tprintf("%s/%s", cfg, d), sc, .Folder, ids)
			for d in NEW_FOLDERS do add(w, fmt.tprintf("%s/%s", cfg, d), sc, .Exists, ids)
			add(w, fmt.tprintf("%s/settings.json", cfg), sc, .Keys, ids)
		}
		if plugin := claude_plugin_dir(); plugin != "" {
			for f in PLUGIN_FILES do add(w, fmt.tprintf("%s/%s", plugin, f), "", .File, ids)
			add(w, fmt.tprintf("%s/agents", plugin), "", .Folder, ids)
		}
		// Deckhand unified instructions (Claude-relevant files only; cold-start safe), managed prompts & exported Claude skill plugin dirs.
		if idir := rule_instructions_dir(context.temp_allocator); idir != "" {
			add(w, fmt.tprintf("%s/AGENTS.md", idir), "", .File, ids)
			add(w, fmt.tprintf("%s/CLAUDE.md", idir), "", .File, ids)
			add(w, fmt.tprintf("%s/overrides.json", idir), "", .File, ids)
			add(w, fmt.tprintf("%s/agents", idir), "", .Subagent_Profiles, ids)
			add(w, fmt.tprintf("%s/prompts", idir), "", .Folder, ids)
		}
		if exp_root := skills_harness_export_root(context.temp_allocator); exp_root != "" {
			add(w, fmt.tprintf("%s/claude-plugin/skills", exp_root), "", .Folder, ids)
			for c in cwds {
				if canon := skills_canonical_cwd(c, context.temp_allocator); canon != "" {
					if h := skill_project_hash(canon, context.temp_allocator); h != "" {
						add(w, fmt.tprintf("%s/claude-projects/%s/skills", exp_root, h), c, .Folder, ids)
					}
				}
			}
		}
		for c in cwds {
			// instructions: the cwd (watched for being made) and every folder above it
			d, _ := filepath.clean(c, context.temp_allocator)
			for i := 0; i < 32; i += 1 {
				for name in ([]string{"CLAUDE.md", "CLAUDE.local.md", ".claude/CLAUDE.md"}) {
					p := fmt.tprintf("%s/%s", d == "/" ? "" : d, name)
					if d == c || path_kind(p) == .File do add(w, p, d, .File, ids)
				}
				if d == "/" || d == "" || d == "." do break
				d = filepath.dir(d)
			}
			add(w, fmt.tprintf("%s/.mcp.json", c), c, .File, ids)
			for f in RESTART_FOLDERS do add(w, fmt.tprintf("%s/.claude/%s", c, f), c, .Folder, ids)
			for f in NEW_FOLDERS do add(w, fmt.tprintf("%s/.claude/%s", c, f), c, .Exists, ids)
			for f in ([]string{"settings.json", "settings.local.json"}) do add(w, fmt.tprintf("%s/.claude/%s", c, f), c, .Keys, ids)
		}
		// Watch owning project workspace roots (matching catalog_launch), never checkout CWDs of worktrees.
		prompt_ws := prompt_workspaces_now(.Claude)
		if len(prompt_ws) > 0 {
			for ws in prompt_ws {
				add(w, fmt.tprintf("%s/.deckhand/prompts", ws), fmt.tprintf("%s%s", PROMPT_WORKSPACE_SCOPE, ws), .Folder, ids)
			}
		} else {
			for c in cwds {
				add(w, fmt.tprintf("%s/.deckhand/prompts", c), fmt.tprintf("%s%s", PROMPT_WORKSPACE_SCOPE, c), .Folder, ids)
			}
		}
	}
	for &s in w.srcs {
		for &o in old do if o.path == s.path && o.kind == s.kind {
			s.pk, s.stamp, s.digest, s.keys_ok = o.pk, o.stamp, o.digest, o.keys_ok
			break
		}
	}
	for o in old {
		delete(o.path)
		delete(o.scope)
	}
	delete(old)
}

// What a running Codex reads only when it starts (codex_file_class), as sources: each running
// tab's home's CODEX_RESTART_FILES (config.toml by codex_config_digest) and CODEX_POLLED_FOLDERS
// (stamps and folder digests; nothing else in a home, which add refuses anyway: codex_credential),
// and the project's instructions in every folder codex_project_dirs names, there or not yet.
@(private = "file")
codex_sources :: proc(w: ^Watcher, cwds: []string) {
	ids := credential_ids()
	accts := accounts_now(.Codex)
	if len(accts) == 0 do accts = []string{codex_home()}
	for home in accts {
		if home == "" do continue
		sc := account_scope(home, .Codex)
		for f in CODEX_RESTART_FILES do add(w, fmt.tprintf("%s/%s", home, f), sc, f == "config.toml" ? .Toml : .File, ids)
		for d in CODEX_POLLED_FOLDERS do add(w, fmt.tprintf("%s/%s", home, d), sc, .Folder, ids)
	}
	for c in cwds do for d in codex_project_dirs(c) do for name in CODEX_PROJECT_FILES do add(w, fmt.tprintf("%s/%s", d == "/" ? "" : d, name), d, .File, ids)
	// Deckhand unified instructions (Codex-relevant files only; cold-start safe) & exported Codex skills.
	if idir := rule_instructions_dir(context.temp_allocator); idir != "" {
		add(w, fmt.tprintf("%s/AGENTS.md", idir), "", .File, ids)
		add(w, fmt.tprintf("%s/codex.md", idir), "", .File, ids)
		add(w, fmt.tprintf("%s/overrides.json", idir), "", .File, ids)
	}
	if exp_root := skills_harness_export_root(context.temp_allocator); exp_root != "" {
		cx_skills := fmt.tprintf("%s/codex", exp_root)
		if path_kind(cx_skills) == .Dir do add(w, cx_skills, "", .Folder, ids)
	}
}

// What a running Antigravity tab reads at SessionStart / plugin load: Deckhand unified instructions
// (AGENTS.md, agy.md, overrides.json) and exported agy-plugin / agy-projects skills.
@(private = "file")
agy_sources :: proc(w: ^Watcher, cwds: []string) {
	ids := credential_ids()
	if idir := rule_instructions_dir(context.temp_allocator); idir != "" {
		add(w, fmt.tprintf("%s/AGENTS.md", idir), "", .File, ids)
		add(w, fmt.tprintf("%s/agy.md", idir), "", .File, ids)
		add(w, fmt.tprintf("%s/overrides.json", idir), "", .File, ids)
	}
	if exp_root := skills_harness_export_root(context.temp_allocator); exp_root != "" {
		add(w, fmt.tprintf("%s/agy-plugin/skills", exp_root), "", .Folder, ids)
		add(w, fmt.tprintf("%s/agy-plugin/hooks.json", exp_root), "", .File, ids)
		for c in cwds {
			if canon := skills_canonical_cwd(c, context.temp_allocator); canon != "" {
				if h := skill_project_hash(canon, context.temp_allocator); h != "" {
					add(w, fmt.tprintf("%s/agy-projects/%s/skills", exp_root, h), c, .Folder, ids)
				}
			}
		}
	}
}

// What a running Copilot tab reads at start: allowed config files/folders in $COPILOT_HOME,
// Deckhand's bundled Copilot plugin, unified instructions (AGENTS.md, copilot.md, overrides.json),
// exported copilot-plugin / copilot-projects skills, and repo .github/copilot-instructions.md / AGENTS.md.
@(private = "file")
copilot_sources :: proc(w: ^Watcher, cwds: []string) {
	ids := credential_ids()
	if ch := strings.trim_right(copilot_home(), "/"); ch != "" {
		for f in COPILOT_CONFIG_FILES do add(w, fmt.tprintf("%s/%s", ch, f), "", .File, ids)
		for d in COPILOT_CONFIG_FOLDERS do add(w, fmt.tprintf("%s/%s", ch, d), "", .Folder, ids)
	}
	if plugin := copilot_plugin_dir(); plugin != "" {
		add(w, fmt.tprintf("%s/plugin.json", plugin), "", .File, ids)
		add(w, fmt.tprintf("%s/hooks/hooks.json", plugin), "", .File, ids)
	}
	if idir := rule_instructions_dir(context.temp_allocator); idir != "" {
		add(w, fmt.tprintf("%s/AGENTS.md", idir), "", .File, ids)
		add(w, fmt.tprintf("%s/copilot.md", idir), "", .File, ids)
		add(w, fmt.tprintf("%s/overrides.json", idir), "", .File, ids)
	}
	if exp_root := skills_harness_export_root(context.temp_allocator); exp_root != "" {
		add(w, fmt.tprintf("%s/copilot-plugin/skills", exp_root), "", .Folder, ids)
		for c in cwds {
			if canon := skills_canonical_cwd(c, context.temp_allocator); canon != "" {
				if h := skill_project_hash(canon, context.temp_allocator); h != "" {
					add(w, fmt.tprintf("%s/copilot-projects/%s/skills", exp_root, h), c, .Folder, ids)
				}
			}
		}
	}
	for c in cwds {
		for d in codex_project_dirs(c) {
			p := d == "/" ? "" : d
			add(w, fmt.tprintf("%s/.github/copilot-instructions.md", p), d, .File, ids)
			add(w, fmt.tprintf("%s/.github/instructions", p), d, .Folder, ids)
			add(w, fmt.tprintf("%s/.github/skills", p), d, .Folder, ids)
			add(w, fmt.tprintf("%s/.copilot/skills", p), d, .Folder, ids)
			add(w, fmt.tprintf("%s/AGENTS.md", p), d, .File, ids)
		}
	}
}

// The folders whose AGENTS.md (AGENTS.override.md) a Codex at cwd reads: the cwd and each folder
// above it up to the repository's root (the first with a .git; none: the cwd only), at most 32.
// Temp.
@(private = "file")
codex_project_dirs :: proc(cwd: string) -> []string {
	out := make([dynamic]string, context.temp_allocator)
	top, _ := filepath.clean(cwd, context.temp_allocator)
	if !filepath.is_abs(top) do return out[:]
	walk := make([dynamic]string, context.temp_allocator)
	for d, i := top, 0; i < 32; i += 1 {
		append(&walk, d)
		if path_kind(fmt.tprintf("%s/.git", d == "/" ? "" : d)) != .Missing {
			append(&out, ..walk[:])
			return out[:]
		}
		if d == "/" || d == "" || d == "." do break
		d = filepath.dir(d)
	}
	append(&out, top)
	return out[:]
}

// What Codex writes in its config.toml itself, in normal use: a project's trust ([projects."…"]),
// notices ([notice…]), hook review state ([hooks.state…]), the TUI's one-time checks, and /model's
// choice (top level and a profile's). Seen in a 0.167.2 home: [projects."…"] trust_level, [tui]
// screen_reader_detection_done, [tui.model_availability_nux].
@(private = "file")
CODEX_SELF_TABLES := [?]string{"projects", "notice", "hooks.state", "tui.model_availability_nux"}
@(private = "file")
CODEX_SELF_KEYS := [?]string{"model", "model_reasoning_effort"}
@(private = "file")
CODEX_SELF_TUI_KEYS := [?]string{"screen_reader_detection_done"}
CODEX_CONFIG_READ_MAX :: 1 << 20 // a larger config.toml is not looked into: any change of it is one

// The digest of a Codex config.toml less what Codex writes there itself (CODEX_SELF_*), comments
// and blank lines. A line filter, not a TOML parser: [table] and [[array]] headers, `key = value`
// lines, multi-line arrays, inline tables and strings are followed; what it does not take apart (an
// inline table or a dotted key holding Codex's own keys, `projects = {…}`, `notice.x = …`, a quoted
// header) stays in the digest, so a change there shows the bar. Nothing of the file is kept, logged
// or shown: only the hash. ok false: unreadable (the caller keeps the last). A missing file: empty.
codex_config_digest :: proc(path: string) -> (digest: u64, ok: bool) {
	h: u64 = 0xcbf29ce484222325
	k, st := path_stat(path)
	if k == .Missing do return h, true
	if k != .File do return 0, false
	big :: proc(h: u64, st: Disk_Stamp) -> u64 {
		line := fmt.tprintf("big|%d|%d|%d", st.size, st.mtime, st.inode)
		return hash.fnv64a(transmute([]u8)line, h)
	}
	if st.size > CODEX_CONFIG_READ_MAX do return big(h, st), true
	data, err := fsio_read_bytes(path, {max_bytes = CODEX_CONFIG_READ_MAX})
	if err == .Too_Large do return big(h, st), true
	if err != .None do return 0, false
	text := string(data)
	table := ""
	self_table := false
	dropping := false // the statement these continuation lines belong to is Codex's own
	depth := 0 // [ and { open across lines
	ml := "" // the multi-line string open across lines (`"""` or `'''`)
	header := "" // the last header, counted with the first kept line under it (a table of Codex's keys only: none)
	for raw in strings.split_lines_iterator(&text) {
		line := strings.trim_space(raw)
		if ml == "" && depth == 0 {
			if line == "" || line[0] == '#' do continue
			if line[0] == '[' {
				// a header: [a.b] or [[a.b]], a comment after it
				name := line
				if i := strings.index_byte(name, '#'); i > 0 do name = strings.trim_space(name[:i])
				name = strings.trim(name, "[]")
				parts := strings.split(name, ".", context.temp_allocator)
				for &p in parts do p = strings.trim_space(p)
				table = strings.join(parts, ".", context.temp_allocator)
				self_table = false
				for t in CODEX_SELF_TABLES do if table == t || strings.has_prefix(table, strings.concatenate({t, "."}, context.temp_allocator)) do self_table = true
				header = self_table ? "" : line
				continue
			}
			key, _, _ := strings.partition(line, "=")
			key = strings.trim_space(key)
			dropping = self_table
			if table == "" || strings.has_prefix(table, "profiles.") do for x in CODEX_SELF_KEYS do if key == x do dropping = true
			if table == "tui" do for x in CODEX_SELF_TUI_KEYS do if key == x do dropping = true
		}
		depth, ml = toml_scan(line, depth, ml)
		if dropping do continue
		if header != "" {
			h = hash.fnv64a(transmute([]u8)strings.concatenate({header, "\n"}, context.temp_allocator), h)
			header = ""
		}
		h = hash.fnv64a(transmute([]u8)strings.concatenate({line, "\n"}, context.temp_allocator), h)
	}
	return h, true
}

// One line's effect on what is open: brackets and braces outside strings, a multi-line string.
@(private = "file")
toml_scan :: proc(line: string, depth_in: int, ml_in: string) -> (depth: int, ml: string) {
	depth, ml = depth_in, ml_in
	i := 0
	for i < len(line) {
		if ml != "" {
			j := strings.index(line[i:], ml)
			if j < 0 do return
			i += j + 3
			ml = ""
			continue
		}
		c := line[i]
		switch {
		case strings.has_prefix(line[i:], `"""`), strings.has_prefix(line[i:], "'''"):
			ml = line[i:i + 3]
			i += 3
			continue
		case c == '"' || c == '\'':
			// a one-line string: to its closing quote (a basic string's \" escaped)
			j := i + 1
			for j < len(line) && line[j] != c {
				if c == '"' && line[j] == '\\' do j += 1
				j += 1
			}
			i = j + 1
			continue
		case c == '#':
			return
		case c == '[' || c == '{':
			depth += 1
		case c == ']' || c == '}':
			depth = max(depth - 1, 0)
		}
		i += 1
	}
	return
}

// A source; one per path (a scope of every tab wins); never a credential or state file.
@(private = "file")
add :: proc(w: ^Watcher, path, scope: string, kind: Src_Kind, ids: []Cred_Id) {
	p, _ := filepath.clean(path, context.temp_allocator)
	if settings_credential(p, ids) do return
	for &s in w.srcs {
		if s.path != p do continue
		if scope == "" && s.scope != "" {
			delete(s.scope)
			s.scope = strings.clone(scope)
		}
		return
	}
	if len(w.srcs) >= RELOAD_FILES_MAX do return
	src := Src{path = strings.clone(p), scope = strings.clone(scope), kind = kind}
	switch kind {
	case .File:   src.pk, src.stamp = path_stat(p)
	case .Exists: src.pk = path_kind(p)
	case .Folder:
		src.pk = path_kind(p)
		if src.pk == .Dir do src.digest = folder_digest(p)
	case .Keys:
		src.pk, src.stamp = path_stat(p)
		src.digest, src.keys_ok = restart_keys_digest(p)
	case .Toml:
		src.pk, src.stamp = path_stat(p)
		src.digest, src.keys_ok = codex_config_digest(p)
	case .Subagent_Profiles:
		src.pk = path_kind(p)
		src.digest = subagent_profiles_claude_effective_digest()
	}
	append(&w.srcs, src)
}

// For tests: the sources now (path → scope; folders end in "/").
claude_reload_sources_for_test :: proc(harness := Harness.Claude) -> map[string]string {
	m := make(map[string]string, context.temp_allocator)
	for s in cws[agent_tab_harness(harness)].srcs {
		k := s.kind == .File || s.kind == .Toml ? s.path : s.kind == .Keys ? strings.concatenate({s.path, "#keys"}, context.temp_allocator) : strings.concatenate({s.path, "/"}, context.temp_allocator)
		m[k] = s.scope
	}
	return m
}

// Whether folder d is a Claude config folder by what it holds (.credentials.json or .claude.json,
// as claude_credential finds another profile's); never a user's home folder.
claude_marked_folder :: proc(d: string) -> bool {return !user_home(d) && claude_marked(d)}

// Whether d is a user's home folder (user_home, for other files).
user_home_dir :: proc(d: string) -> bool {return user_home(d)}
