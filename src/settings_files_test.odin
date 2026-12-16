package main

// Settings files (settings_files.odin, claude_lists.odin, codex_plugins.odin, settings_registry.odin):
// JSON save validation, pi/Claude/Codex credential boundaries, tree CRUD & umask, lists/flags/plugins,
// and registry-to-action contracts under an isolated temp HOME.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"

@(private = "file")
SECRET :: "sk-" + "DUMMY-SECRET-123"
@(private = "file")
ui :: core.Caller{kind = .UI}

@(private = "file")
sf_setup :: proc(t: ^testing.T) -> (home, proj: string) {
	testing.cleanup(t, proc(_: rawptr) { free_all(context.temp_allocator) }, nil)
	// LIFO: registered before tk_dir/tk_env/home_root so it clears harness probes & checklist
	// after HOME, PATH, and core.home_root are restored.
	testing.cleanup(t, proc(_: rawptr) {
		core.harness_installed_probe[.Pi] = nil
		core.harness_installed_probe[.Claude] = nil
		core.harness_installed_probe[.Codex] = nil
		core.harness_checklist_forget()
	}, nil)
	context.allocator = runtime.heap_allocator()
	ids := make([dynamic]u64, context.temp_allocator)
	for id, _ in editors do append(&ids, id)
	for id in ids do editor_drop(id)
	context.allocator = tk_window_reset()
	core.reload_watch_reset()
	base := core.tk_dir(t, "deckhand-settings-test")
	ad := fmt.tprintf("%s/home/.pi/agent", base)
	for d in ([]string{fmt.tprintf("%s/extensions/subagent", ad), fmt.tprintf("%s/intercom", ad), fmt.tprintf("%s/prompts", ad), fmt.tprintf("%s/home/proj", base)}) do os.make_directory_all(d)
	home = core.fs_real(fmt.tprintf("%s/home", base), context.temp_allocator)
	proj = core.fs_real(fmt.tprintf("%s/home/proj", base), context.temp_allocator)
	ensure(strings.contains(home, "/deckhand-settings-test"), "settings tests: no temp HOME")
	core.tk_env(t, "HOME", home)
	core.tk_env(t, "PATH", "/usr/bin:/bin")
	core.tk_env(t, "DECKHAND_PI_PACKAGE", "/nonexistent")
	for v in ([]string{"PI_CODING_AGENT_DIR", "XDG_CONFIG_HOME", "CLAUDE_CONFIG_DIR", "CODEX_HOME", "DECKHAND_CLAUDE_BIN", "DECKHAND_CODEX_BIN", "DECKHAND_AGY_BIN", "DECKHAND_COPILOT_BIN"}) {
		core.tk_env_unset(t, v)
	}
	core.harness_checklist_forget()
	old_root := new(string, runtime.heap_allocator())
	old_root^ = core.home_root
	core.home_root = fmt.aprintf("%s/data", base)
	core.harness_installed_probe[.Pi] = stand_in_installed
	core.harness_installed_probe[.Claude] = stand_in_installed
	testing.cleanup(t, proc(p: rawptr) {
		ids := make([dynamic]u64, context.temp_allocator)
		for id, _ in editors do append(&ids, id)
		for id in ids do editor_drop(id)
		core.reload_watch_reset()
		core.claude_lists_reset()
		core.codex_plugins_forget()
		core.settings_watch = false
		core.harness_installed_probe[.Pi] = nil
		core.harness_installed_probe[.Claude] = nil
		core.harness_installed_probe[.Codex] = nil
		delete(core.home_root, runtime.heap_allocator())
		old := (^string)(p)
		core.home_root = old^
		free(old, runtime.heap_allocator())
	}, old_root)

	ad = fmt.tprintf("%s/.pi/agent", home)
	write_mode(fmt.tprintf("%s/settings.json", ad), `{"defaultModel": "x", "packages": ["npm:pi-subagents@1.2.3", {"source": "../../pkgs/pi-kit"}]}`, 0o644)
	write_mode(fmt.tprintf("%s/models.json", ad), `{"providers": {}}`, 0o600)
	write_mode(fmt.tprintf("%s/auth.json", ad), fmt.tprintf(`{{"anthropic":{{"key":"%s"}}}}`, SECRET), 0o600)
	write_mode(fmt.tprintf("%s/models-store.json", ad), "{}", 0o600)
	write_mode(fmt.tprintf("%s/cursor-sdk-x.json", ad), "{}", 0o644)
	write_mode(fmt.tprintf("%s/private-thing.json", ad), "{}", 0o600)
	write_mode(fmt.tprintf("%s/intercom/inbox.json", ad), "{}", 0o644)
	write_mode(fmt.tprintf("%s/extensions/subagent/config.json", ad), `{"compact": true}`, 0o644)
	append(&state.projects, core.Project{id = core.new_id(), cwd = proj, label = "proj"})
	state.selected_project = state.projects[0].id
	s := core.Open_Session{id = core.new_id(), pi_session_id = strings.clone("s-1"), project_id = state.projects[0].id, cwd = proj}
	append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Exited})
	s.active_tab = s.tabs[0].id
	append(&state.open_sessions, s)
	state.current_session = s.id
	return
}

@(private = "file")
write_mode :: proc(path, text: string, mode: int) {
	os.make_directory_all(filepath.dir(path))
	_ = os.write_entire_file(path, transmute([]u8)text)
	os.change_mode(path, os.perm_number(mode))
}

@(private = "file")
read_file_s :: proc(path: string) -> string {
	data, _ := os.read_entire_file(path, context.temp_allocator)
	return string(data)
}

@(private = "file")
sf_text :: proc() -> string {
	b := strings.builder_make(context.temp_allocator)
	cwd := core.settings_project_cwd()
	group := ""
	for r in core.settings_file_rows() {
		if r.group != group {
			group = r.group
			fmt.sbprintf(&b, "[%s]\n", core.settings_group_label(group, cwd))
		}
		strings.write_string(&b, r.label)
		if !r.exists do strings.write_string(&b, " (create)")
		if r.button != "" do fmt.sbprintf(&b, ": %s [%s]", r.detail, r.button)
		strings.write_byte(&b, '\n')
	}
	return strings.to_string(b)
}

@(private = "file")
claude_setup :: proc(t: ^testing.T, home, proj: string) -> string {
	cfg := fmt.tprintf("%s/claude-cfg", home)
	for d in ([]string{"projects/-proj", "sessions", "backups", "file-history/s1", "todos", "shell-snapshots", "plugins/cache", "agents", "skills/s1", "commands", "output-styles", "rules"}) do os.make_directory_all(fmt.tprintf("%s/%s", cfg, d))
	write_mode(fmt.tprintf("%s/settings.json", cfg), `{"model": "opus"}`, 0o644)
	write_mode(fmt.tprintf("%s/CLAUDE.md", cfg), "# mine\n", 0o644)
	write_mode(fmt.tprintf("%s/keybindings.json", cfg), `{"bindings": []}`, 0o644)
	write_mode(fmt.tprintf("%s/skills/s1/SKILL.md", cfg), "---\nname: s1\n---\n", 0o644)
	write_mode(fmt.tprintf("%s/agents/a.md", cfg), "---\nname: a\n---\n", 0o600)
	write_mode(fmt.tprintf("%s/.credentials.json", cfg), fmt.tprintf(`{{"token":"%s"}}`, SECRET), 0o600)
	write_mode(fmt.tprintf("%s/.claude.json", cfg), `{"oauthAccount": {}}`, 0o600)
	write_mode(fmt.tprintf("%s/.claude.json", home), `{"oauthAccount": {}}`, 0o600)
	write_mode(fmt.tprintf("%s/projects/-proj/abc.jsonl", cfg), "{}\n", 0o600)
	write_mode(fmt.tprintf("%s/history.jsonl", cfg), "{}\n", 0o600)
	write_mode(fmt.tprintf("%s/sessions/123.json", cfg), "{}", 0o644)
	write_mode(fmt.tprintf("%s/backups/.claude.json.backup.1", cfg), "{}", 0o600)
	write_mode(fmt.tprintf("%s/file-history/s1/x", cfg), "x", 0o644)
	write_mode(fmt.tprintf("%s/stats-cache.json", cfg), "{}", 0o644)
	write_mode(fmt.tprintf("%s/remote-settings.json", cfg), "{}", 0o644)
	write_mode(fmt.tprintf("%s/plugins/installed_plugins.json", cfg), "{}", 0o644)
	write_mode(fmt.tprintf("%s/.claude/settings.local.json", proj), `{"permissions": {}}`, 0o644)
	write_mode(fmt.tprintf("%s/CLAUDE.md", proj), "# proj\n", 0o644)
	core.tk_env(t, "CLAUDE_CONFIG_DIR", cfg)
	return cfg
}

@(private = "file")
claude_secret_paths :: proc(home, cfg: string) -> []string {
	out := make([dynamic]string, context.temp_allocator)
	append(&out,
		fmt.tprintf("%s/.credentials.json", cfg), fmt.tprintf("%s/.claude.json", cfg), fmt.tprintf("%s/.claude.json", home),
		fmt.tprintf("%s/projects/-proj/abc.jsonl", cfg), fmt.tprintf("%s/history.jsonl", cfg), fmt.tprintf("%s/sessions/123.json", cfg),
		fmt.tprintf("%s/backups/.claude.json.backup.1", cfg), fmt.tprintf("%s/file-history/s1/x", cfg),
		fmt.tprintf("%s/stats-cache.json", cfg), fmt.tprintf("%s/remote-settings.json", cfg), fmt.tprintf("%s/plugins/installed_plugins.json", cfg),
	)
	return out[:]
}

// 2. Pi credential boundary: protected names & secret dirs (0600/0644), visible code/docs/0600 ordinary files,
//    symlinks, hard links, editor_load/TOCTOU disk swap, credential_fd, and non-leaking search.
@(test)
settings_files_pi_credential_boundary :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	home, proj := sf_setup(t)
	ad := fmt.tprintf("%s/.pi/agent", home)

	protected_both_modes := []string{
		"auth.json", "AUTH.JSON", "models-store.json", "mcp-auth.json", "oauth.json", "cursor-sdk-x.json", "intercom/inbox.json",
		".env", "extensions/x/.env", "extensions/x/.env.local", "prompts/.npmrc", "extensions/x/api-token.json",
		"skills/s/my-secret.txt", "themes/Credentials.json", "other/server.key", "prompts/cert.pem",
		"extensions/x/client.p12", "other/id_ed25519", "id_rsa", "extensions/foo/token.json",
	}
	protected_name_paths := []string{
		"credentials/github.json", ".secrets/openai", "extensions/x/.secrets/key", "extensions/x/secrets/a.ts",
		"extensions/x/.git/config", "skills/s/.ssh/config", "tokens/x.md", "extensions/x/Credentials/notes.md",
		"extensions/x/session-token.json", "extensions/x/my-secret", "prompts/credential.yaml", "extensions/x/.env.production",
		"extensions/x/.pypirc", "extensions/x/.git-credentials", "extensions/x/.netrc",
	}
	check_refused :: proc(t: ^testing.T, ad, name: string, mode: int) {
		p := fmt.tprintf("%s/%s", ad, name)
		write_mode(p, "K=v", mode)
		testing.expectf(t, core.settings_credential(p), "%s (%o) protected", name, mode)
		for c in ([]core.Caller{ui, {kind = .Control}, {kind = .Script}}) {
			r := core.run_command(core.Open_File{path = p}, c)
			testing.expectf(t, !r.ok && r.error == core.CREDENTIAL_REFUSED, "%s opened for %v: %v", name, c.kind, r)
		}
		_, _, refused := disk_read(p, context.temp_allocator)
		testing.expectf(t, refused != "", "%s (%o) disk_read refused", name, mode)
	}
	for mode in ([]int{0o600, 0o644}) {
		for name in protected_both_modes do check_refused(t, ad, name, mode)
	}
	for name in protected_name_paths do check_refused(t, ad, name, 0o644)
	// Restore auth.json with SECRET for link/TOCTOU checks
	auth := fmt.tprintf("%s/auth.json", ad)
	write_mode(auth, fmt.tprintf(`{{"anthropic":{{"key":"%s"}}}}`, SECRET), 0o600)

	// Ordinary 0600 files & code/docs/dotfiles remain visible, readable, editable
	visible := []string{
		"settings.json", "models.json", "extensions/subagent/config.json", "extensions/x/index.ts", "prompts/p.md", "notes.json",
		"extensions/pi-subagents/src/shared/session-tokens.js", "extensions/pi-web-access/credential-source.ts",
		"extensions/x/secret-sauce.md", "extensions/x/token_count.py", "extensions/x/.gitignore", "extensions/x/.prettierrc",
		"extensions/x/.editorconfig", "extensions/x/.github/workflows/ci.yml", "extensions/token-meter/index.ts",
	}
	for name in visible {
		p := fmt.tprintf("%s/%s", ad, name)
		if name != "settings.json" && name != "models.json" && name != "extensions/subagent/config.json" {
			write_mode(p, "x", strings.has_suffix(name, ".ts") || strings.has_suffix(name, ".md") || name == "notes.json" ? 0o600 : 0o644)
		}
		testing.expectf(t, !core.settings_credential(p), "%s allowed", name)
		_, _, refused := disk_read(p, context.temp_allocator)
		testing.expectf(t, refused == "", "%s reads: %s", name, refused)
		if strings.has_prefix(name, "extensions/") && !strings.has_suffix(name, "config.json") {
			_, ed := core.settings_editable(p)
			testing.expectf(t, ed, "%s editable", name)
		}
	}
	settings_p := fmt.tprintf("%s/settings.json", ad)
	os.change_mode(settings_p, os.perm_number(0o600))
	testing.expect(t, !core.settings_credential(settings_p) && core.run_command(core.Open_File{path = settings_p}, ui).ok, "0600 settings.json opens")
	for q in ([]string{"env", "token", "secret", "credential", "key", "pem", "p12", "id_", "npmrc"}) {
		for h in core.settings_search(q, deep = true) do if h.kind == .File {
			for name in protected_both_modes do testing.expectf(t, !strings.has_suffix(h.row.path, fmt.tprintf("/%s", name)), "search leaked %s", name)
			for name in protected_name_paths do testing.expectf(t, !strings.has_suffix(h.row.path, fmt.tprintf("/%s", name)), "search leaked %s", name)
		}
	}
	for q in ([]string{"index", "p.md"}) {
		found := false
		for h in core.settings_search(q, deep = true) do if h.kind == .File && (strings.has_suffix(h.row.path, "extensions/x/index.ts") || strings.has_suffix(h.row.path, "prompts/p.md")) do found = true
		testing.expectf(t, found, "0600 ordinary file found by %q", q)
	}

	// Project .env & .env.example are ordinary project files
	for pf in ([]string{".env", ".env.example"}) {
		p := fmt.tprintf("%s/%s", proj, pf)
		write_mode(p, "TOKEN=x", 0o644)
		testing.expect(t, core.run_command(core.Open_File{path = p}, ui).ok, pf)
	}

	// Symlink, hard links, editor_load, TOCTOU swap, and credential_fd
	sl, hl1, hl2 := fmt.tprintf("%s/creds.json", proj), fmt.tprintf("%s/innocent.json", proj), fmt.tprintf("%s/extensions/x/data.json", ad)
	os.symlink(auth, sl); os.link(auth, hl1); os.link(auth, hl2)
	for alias in ([]string{sl, hl1, hl2}) {
		_, _, ref := disk_read(alias, context.temp_allocator)
		testing.expectf(t, core.settings_credential(alias) && !core.run_command(core.Open_File{path = alias}, ui).ok && ref != "", "alias %s refused", alias)
	}
	ed := new(Editor)
	defer editor_free(ed)
	testing.expect(t, !editor_load(ed, auth) && tb_len(&ed.buf) == 0 && !strings.contains(tb_text(&ed.buf, context.temp_allocator), SECRET), "editor_load refuses auth.json")

	notes := fmt.tprintf("%s/notes.txt", proj)
	write_mode(notes, "hello\n", 0o644)
	en := editor_of(core.run_command(core.Open_File{path = notes}, ui).created_id)
	os.remove(notes); os.symlink(auth, notes)
	editor_check_disk(en)
	_ = core.run_command(core.Reload_File{tab_id = en.tab_id}, ui)
	_ = core.run_command(core.Diff_File{en.tab_id, .Diff_Disk}, ui)
	for _, x in editors do testing.expect(t, !strings.contains(tb_text(&x.buf, context.temp_allocator), SECRET) && !strings.contains(x.disk_text, SECRET), "no secret leaked on swap")

	check_fd :: proc(p: string) -> bool {
		fd := posix.open(strings.clone_to_cstring(p, context.temp_allocator), {})
		if fd < 0 do return false
		defer posix.close(fd)
		st: posix.stat_t
		posix.fstat(fd, &st)
		return core.credential_fd(fd, u64(st.st_dev), u64(st.st_ino))
	}
	cred := fmt.tprintf("%s/credentials/github.json", ad)
	fd_link := fmt.tprintf("%s/innocent-fd.json", home)
	os.symlink(cred, fd_link)
	testing.expect(t, check_fd(cred) && check_fd(fd_link) && !check_fd(fmt.tprintf("%s/settings.json", ad)), "credential_fd real-path check")
}

// Projection must never scan. Activation must recheck even if a project
// file was redirected between opening the palette and pressing Enter.
@(test)
palette_rechecks_settings_file :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	home, proj := sf_setup(t)
	path := fmt.tprintf("%s/.pi/settings.json", proj)
	write_mode(path, "{}", 0o600)
	state.focus_widget = "palette"
	defer state.focus_widget = ""
	when core.TEST_HOOKS do before := core.settings_file_row_scans
	rows := ui_bridge_actions_json(state)
	when core.TEST_HOOKS do testing.expect_value(t, core.settings_file_row_scans - before, 0)
	at := strings.index(rows, `"id":"edit_project_settings"`)
	if !testing.expect(t, at >= 0 && strings.contains(strings.split(rows[at:], "}", context.temp_allocator)[0], `"enabled":true`), "file offered before redirect") do return
	os.remove(path)
	os.symlink(fmt.tprintf("%s/.pi/agent/settings.json", home), path)
	defer toast_clear()
	run_action(action_by_id("edit_project_settings"))
	testing.expect(t, strings.contains(toast.text, ".pi/settings.json") && strings.contains(toast.text, "symlink"), "the click rejects the symlink with a reason")
	when core.TEST_HOOKS do testing.expect_value(t, core.settings_file_row_scans, before + 1)
	_, enabled := action_by_id("edit_project_settings").make()
	testing.expect(t, !enabled, "the click rechecks and rejects the symlink")
}

// 3. Pi settings tree contents, context file override precedence, exclusive create, themes,
//    deep search & poll, CRUD/symlink/caller menu restrictions, and strict 077 umask.
@(test)
settings_files_pi_tree_crud_and_umask :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	home, proj := sf_setup(t)
	ad := fmt.tprintf("%s/.pi/agent", home)
	for d in ([]string{"sessions/--x--", "npm/node_modules", "git", "bin", "logs", "skills/review", "extensions/subagent/lib"}) do os.make_directory_all(fmt.tprintf("%s/%s", ad, d))
	write_mode(fmt.tprintf("%s/bin/pi", ad), "#!/bin/sh\nexit 1\n", 0o755)
	write_mode(fmt.tprintf("%s/prompts/fix.md", ad), "fix", 0o644)
	write_mode(fmt.tprintf("%s/prompts/token.json", ad), `{"t":"x"}`, 0o600)
	write_mode(fmt.tprintf("%s/prompts/.env", ad), "K=v", 0o644)
	write_mode(fmt.tprintf("%s/skills/review/SKILL.md", ad), "# review", 0o644)
	write_mode(fmt.tprintf("%s/extensions/subagent/index.ts", ad), "x", 0o644)
	write_mode(fmt.tprintf("%s/extensions/subagent/lib/secret.json", ad), "{}", 0o600)
	os.link(fmt.tprintf("%s/auth.json", ad), fmt.tprintf("%s/skills/review/notes.json", ad))
	write_mode(fmt.tprintf("%s/.pi/prompts/p.md", proj), "p", 0o644)
	write_mode(fmt.tprintf("%s/.pi/.env", proj), "K=v", 0o644)

	core.settings_watch = true

	want := "[pi (global)]\nsettings.json\nmodels.json\nprompts\nskills\nextensions\n[This project · proj]\n.pi/settings.json (create)\nAGENTS.md (create)\n[Extensions]\npi-subagents config\nsubagent\n[Atlas]\nATLAS.md (create)\nModel: pi's default [Change…]\n[Chats]\nChat instructions (AGENTS.md) (create)\n[Folders]\nMain folder: not set [Set up…]\nsessions/: no main folder [Change…]\njobs/: no main folder [Change…]\nmemory/: no main folder [Change…]\natlas/: no main folder [Change…]\nchats/: default · ~/Chats [Change…]\n[Harnesses & Accounts]\npi\n  Deckhand integration\n  pi-subagents\n  rpiv-todo: Not installed [Install…]\n  pi-ask-user: Not installed [Install…]\n  pi-web-access: Not installed [Install…]\n  rpiv-btw: Not installed [Install…]\n  Antigravity (through pi)\nClaude Code\n  Deckhand integration\nCodex: Not installed [Install…]\nAntigravity tabs\nCopilot: Not installed [Install…]\n[Machines]\nMachines over SSH is off: turn it on to add a machine [Turn on]\nAllow other machines to connect: off [Turn on…]\nWeb access: off · a browser you pair acts as you on this machine [Turn on…]\nListen address: 0.0.0.0:7433 · Plain HTTP: use it over Tailscale, a VPN or an HTTPS proxy [Change…]\n"
	got := sf_text()
	testing.expect_value(t, got, want)
	pis := got[:max(strings.index(got, "[Chats]"), 0)]
	for never in ([]string{"auth", "sessions", "npm", "git", "bin", "logs", "intercom", "private-thing", "cursor-sdk", "models-store", ".env", "SYSTEM.md"}) {
		testing.expectf(t, !strings.contains(pis, never), "unexpected %s in tree", never)
	}
	testing.expect(t, !core.run_command(core.Files_Expand{path = fmt.tprintf("%s/sessions", ad), expanded = true}, ui).ok, "sessions/ refused")

	// Deep search + settings_poll_now
	searched :: proc(q, name: string) -> bool {
		for h in core.settings_search(q, deep = true) do if h.kind == .File && filepath.base(h.row.path) == name do return true
		return false
	}
	for ok_pair in ([][2]string{{"skill", "SKILL.md"}, {"fix", "fix.md"}, {"index", "index.ts"}, {"p.md", "p.md"}}) {
		testing.expectf(t, searched(ok_pair[0], ok_pair[1]), "search finds %s", ok_pair[1])
	}
	for bad_pair in ([][2]string{{"notes", "notes.json"}, {"token", "token.json"}, {"secret", "secret.json"}, {"json", "auth.json"}}) {
		testing.expectf(t, !searched(bad_pair[0], bad_pair[1]), "search hides %s", bad_pair[1])
	}
	testing.expect(t, !searched("new.md", "new.md"))
	core.settings_poll_now()
	write_mode(fmt.tprintf("%s/prompts/new.md", ad), "n", 0o644)
	core.settings_poll_now()
	testing.expect(t, searched("new.md", "new.md"), "poll notices new.md")

	// settings_create (makes missing, refuses unoffered SYSTEM.md, never overwrites existing)
	ps := fmt.tprintf("%s/.pi/settings.json", proj)
	core.settings_create(ps)
	testing.expect(t, read_file_s(ps) == "{}\n" && len(state.open_sessions[0].tabs) == 2, "create makes & opens")
	write_mode(ps, `{"theirs": 1}`, 0o644)
	core.settings_create(ps)
	testing.expect(t, read_file_s(ps) == `{"theirs": 1}` && strings.has_suffix(core.active_tab().kind.(core.Editor_Tab).path, ".pi/settings.json"), "create is exclusive")
	core.settings_create(fmt.tprintf("%s/SYSTEM.md", ad))
	testing.expect(t, !os.exists(fmt.tprintf("%s/SYSTEM.md", ad)), "SYSTEM.md not offered")

	// Context file precedence & themes/ folder
	write_mode(fmt.tprintf("%s/CLAUDE.md", proj), "# mine", 0o644)
	write_mode(fmt.tprintf("%s/AGENTS.md", ad), "# all", 0o644)
	write_mode(fmt.tprintf("%s/AGENTS.override.md", ad), "# over", 0o644)
	write_mode(fmt.tprintf("%s/themes/dusk.json", ad), `{"name":"dusk"}`, 0o644)
	rb := strings.builder_make(context.temp_allocator)
	for r in core.settings_file_rows() do fmt.sbprintf(&rb, "%s|%s|%s|%v|%v\n", r.group, r.label, core.fs_display(r.path), r.exists, r.kind)
	rows_s := strings.to_string(rb)
	testing.expect(t, strings.contains(rows_s, "pi|AGENTS.override.md|~/.pi/agent/AGENTS.override.md|true|") && !strings.contains(rows_s, "pi|AGENTS.md|"), "global override shadows")
	testing.expect(t, strings.contains(rows_s, "project|CLAUDE.md|~/proj/CLAUDE.md|true|") && !strings.contains(rows_s, "~/proj/AGENTS.md"), "project CLAUDE.md suppresses Create")
	_, theme_ed := core.settings_editable(fmt.tprintf("%s/themes/dusk.json", ad))
	testing.expect(t, strings.contains(rows_s, "pi|themes|~/.pi/agent/themes|true|Folder") && core.settings_tree_root(fmt.tprintf("%s/themes/dusk.json", ad)) == ad && theme_ed, "themes listed & editable")

	// Menu/CRUD restrictions + symlinked skill + strict 077 umask
	testing.expect(t, core.run_command(core.Create_File{path = fmt.tprintf("%s/prompts/a.md", ad)}, ui).ok)
	testing.expect(t, core.run_command(core.Rename_Path{from = fmt.tprintf("%s/prompts/a.md", ad), to = fmt.tprintf("%s/prompts/b.md", ad)}, ui).ok && os.exists(fmt.tprintf("%s/prompts/b.md", ad)))
	testing.expect(t, !core.run_command(core.Rename_Path{from = fmt.tprintf("%s/settings.json", ad), to = fmt.tprintf("%s/prompts/s.json", ad)}, ui).ok, "config rename refused")
	testing.expect(t, !core.run_command(core.Rename_Path{from = fmt.tprintf("%s/prompts/b.md", ad), to = fmt.tprintf("%s/b.md", ad)}, ui).ok, "escape refused")
	testing.expect(t, !core.run_command(core.Delete_Path{path = fmt.tprintf("%s/prompts", ad)}, ui).ok && !core.run_command(core.Delete_Path{path = fmt.tprintf("%s/auth.json", ad)}, ui).ok, "dir & auth delete refused")
	testing.expect(t, !core.run_command(core.Create_File{path = fmt.tprintf("%s/prompts/c.md", ad)}, {kind = .Control}).ok && !core.run_command(core.Create_File{path = fmt.tprintf("%s/prompts/c.md", ad)}, {kind = .Script}).ok, "non-UI create refused")
	out := fmt.tprintf("%s/elsewhere", home)
	os.make_directory_all(out)
	os.symlink(out, fmt.tprintf("%s/prompts/link", ad))
	os.symlink(out, fmt.tprintf("%s/skills/skill-x", ad))
	testing.expect(t, !core.run_command(core.Create_File{path = fmt.tprintf("%s/prompts/link/x.md", ad)}, ui).ok, "symlink escape refused")
	testing.expect(t, core.settings_new_ok(fmt.tprintf("%s/skills", ad)) && !core.settings_new_ok(fmt.tprintf("%s/skills/skill-x", ad)) && !core.run_command(core.Create_File{path = fmt.tprintf("%s/skills/skill-x/a.md", ad)}, ui).ok, "symlinked skill refused")
	testing.expect(t, core.run_command(core.Reveal_In_Finder{path = fmt.tprintf("%s/settings.json", ad)}, ui).ok && !core.run_command(core.Reveal_In_Finder{path = fmt.tprintf("%s/settings.json", ad)}, {kind = .Control}).ok, "reveal caller check")

	old_umask := posix.umask(posix.S_IRWXG | posix.S_IRWXO)
	defer posix.umask(old_umask)
	for sub in ([]string{"prompts", "skills", "themes", "extensions"}) {
		p := fmt.tprintf("%s/%s/new-%s.md", ad, sub, sub)
		testing.expect(t, core.run_command(core.Create_File{path = p}, ui).ok, sub)
		_, st := core.path_stat(p)
		_, ed := core.settings_editable(p)
		testing.expectf(t, st.mode & 0o777 == 0o600 && !core.settings_credential(p) && ed && core.run_command(core.Open_File{path = p}, ui).ok, "0600 %s editable", sub)
	}
	os.remove(fmt.tprintf("%s/prompts/.env", ad))
	testing.expect(t, !core.run_command(core.Create_File{path = fmt.tprintf("%s/prompts/.env", ad)}, ui).ok && !os.exists(fmt.tprintf("%s/prompts/.env", ad)), ".env refused under umask")
	os.make_directory_all(fmt.tprintf("%s/notes", proj))
	pf := fmt.tprintf("%s/notes/x.md", proj)
	if core.run_command(core.Create_File{path = pf}, ui).ok {
		_, st := core.path_stat(pf)
		testing.expect_value(t, st.mode & 0o077, u32(0))
	}
}

// 4. Claude rows, palette actions, default skip-permissions flags, and read-only plugin/MCP lists
//    (sanitization, secret redaction, stamp caching, hostile JSON safety).
@(test)
settings_files_claude_rows_flags_and_lists :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	home, proj := sf_setup(t)
	cfg := claude_setup(t, home, proj)
	core.claude_lists_reset()

	// Rows, exclusions, AGENTS.md disambiguation, palette edit_claude_* actions, Create, strict JSON, tree root
	rb := strings.builder_make(context.temp_allocator)
	for r in core.settings_file_rows() do fmt.sbprintf(&rb, "%s|%s|%s|%v\n", r.group, r.label, r.path, r.exists)
	got := strings.to_string(rb)
	for w in ([]string{
		fmt.tprintf("claude|settings.json|%s/settings.json|true", cfg), fmt.tprintf("claude|CLAUDE.md|%s/CLAUDE.md|true", cfg),
		fmt.tprintf("claude|keybindings.json|%s/keybindings.json|true", cfg), fmt.tprintf("claude|agents|%s/agents|true", cfg),
		fmt.tprintf("claude|skills|%s/skills|true", cfg), fmt.tprintf("claude|commands|%s/commands|true", cfg),
		fmt.tprintf("claude|output-styles|%s/output-styles|true", cfg), fmt.tprintf("claude|rules|%s/rules|true", cfg),
		fmt.tprintf("claude-project|.claude/settings.json|%s/.claude/settings.json|false", proj),
		fmt.tprintf("claude-project|.claude/settings.local.json|%s/.claude/settings.local.json|true", proj),
		fmt.tprintf("|CLAUDE.md|%s/CLAUDE.md|true", proj),
	}) {
		testing.expectf(t, strings.contains(got, w), "missing %q", w)
	}
	for p in claude_secret_paths(home, cfg) do testing.expectf(t, !strings.contains(got, p), "listed secret %s", p)
	for never in ([]string{".credentials", ".claude.json", "/projects", "history.jsonl", "/sessions", "backups", "file-history", "todos", "shell-snapshots", "plugins", "stats-cache"}) {
		testing.expectf(t, !strings.contains(got, never), "listed %s", never)
	}
	write_mode(fmt.tprintf("%s/AGENTS.md", proj), "# pi\n", 0o644)
	rb2 := strings.builder_make(context.temp_allocator)
	for r in core.settings_file_rows() do fmt.sbprintf(&rb2, "%s|%s|%s|%v\n", r.group, r.label, r.path, r.exists)
	testing.expect(t, strings.contains(strings.to_string(rb2), fmt.tprintf("claude-project|CLAUDE.md|%s/CLAUDE.md|true", proj)), "CLAUDE.md under claude-project")
	testing.expect(t, core.settings_group_label("claude", proj) == "Claude Code (global)" && core.settings_group_label("claude-project", proj) == "Claude Code · proj", "group labels")
	edit_path :: proc(id: string) -> string {
		a := action_by_id(id)
		if a == nil do return "MISSING"
		c, ok := a.make()
		return ok ? c.(core.Open_File).path : ""
	}
	testing.expect(t, edit_path("edit_claude_settings") == fmt.tprintf("%s/settings.json", cfg) && edit_path("edit_claude_md") == fmt.tprintf("%s/CLAUDE.md", cfg) && edit_path("edit_claude_project_settings") == "", "palette edit actions")
	core.settings_create(fmt.tprintf("%s/.claude/settings.json", proj))
	testing.expect(t, read_file_s(fmt.tprintf("%s/.claude/settings.json", proj)) == "{}\n" && edit_path("edit_claude_project_settings") == fmt.tprintf("%s/.claude/settings.json", proj), "created project settings")
	for p in ([]string{fmt.tprintf("%s/settings.json", cfg), fmt.tprintf("%s/keybindings.json", cfg), fmt.tprintf("%s/.claude/settings.local.json", proj), fmt.tprintf("%s/.claude/settings.json", proj)}) {
		testing.expect_value(t, core.settings_json_kind(p), core.Json_Kind.Strict)
	}
	testing.expect(t, core.settings_tree_root(fmt.tprintf("%s/skills/s1", cfg)) == cfg && core.settings_tree_root(fmt.tprintf("%s/projects/-proj", cfg)) == "" && core.settings_tree_root(cfg) == "", "tree root")

	// Default flags row (Turn on confirmed -> ON -> Turn off)
	warn_str :: proc() -> string {
		b := strings.builder_make(context.temp_allocator)
		for r in core.settings_file_rows() do if r.path == core.CLAUDE_FLAGS_HEAD_ROW || r.path == core.CLAUDE_FLAGS_WARN_ROW do fmt.sbprintf(&b, "%s %s|", r.label, r.detail)
		return strings.to_string(b)
	}
	testing.expect(t, strings.contains(sf_text(), "rules\nDefault flags for new tabs\nSkip permissions: off [Turn on]\nWarning:\n"), "flags row off")
	testing.expect_value(t, warn_str(), "Default flags for new tabs none|Warning: on, Claude acts without asking|")
	testing.expect(t, core.settings_setting_row(core.CLAUDE_FLAGS_HEAD_ROW) && core.settings_setting_row(core.CLAUDE_FLAGS_ROW) && core.settings_setting_row(core.CLAUDE_FLAGS_WARN_ROW), "setting rows")
	action_run("claude_skip_permissions"); core.inbox_drain()
	testing.expect(t, !state.settings.claude_skip_permissions && len(state.pending_confirmations) == 1 && state.pending_confirmations[0].summary == core.CLAUDE_SKIP_CONFIRM, "skip-perms confirms")
	testing.expect(t, core.run_command(core.Set_Claude_Default_Flags{skip_permissions = true, confirm = state.pending_confirmations[0].token, harness = .Claude}, ui).ok)
	testing.expect(t, state.settings.claude_skip_permissions && strings.contains(sf_text(), "Skip permissions: ON [Turn off]") && warn_str() == "Default flags for new tabs --dangerously-skip-permissions|Warning: Claude acts without asking|", "flags row ON")
	action_run("claude_skip_permissions"); core.inbox_drain()
	testing.expect(t, !state.settings.claude_skip_permissions && strings.contains(sf_text(), "[Turn on]"), "flags toggled off")

	// Claude plugin & MCP lists: sorting, sanitization, secret redaction, stamp cache, hostile JSON
	write_mode(fmt.tprintf("%s/settings.json", cfg), fmt.tprintf(`{{"env": {{"API_KEY": "%s"}}, "enabledPlugins": {{"zed@mk": true, "able@mk": false, "odd@mk": "x", "li\u2028ne@mk": true}}}}`, SECRET), 0o644)
	write_mode(fmt.tprintf("%s/.claude.json", cfg), fmt.tprintf(`{{"oauthAccount": {{"emailAddress": "who@example.com"}}, "mcpServers": {{"github": {{"type": "http", "url": "https://mcp.example.com/?token=%s", "headers": {{"Authorization": "Bearer %s"}}}}, "local": {{"command": "npx", "args": ["srv"], "env": {{"KEY": "%s"}}}}, "odd": {{"type": "stdio; rm -rf"}}, "bi\u202edi\u2066": {{"command": "x"}}, "notone": 3}}, "projects": {{"/p": {{"mcpServers": {{"projsrv": {{"command": "x"}}}}}}}}}}`, SECRET, SECRET, SECRET), 0o600)
	testing.expect(t, core.claude_account_file(cfg) == fmt.tprintf("%s/.claude.json", cfg) && core.claude_account_file(fmt.tprintf("%s/.claude", home)) == fmt.tprintf("%s/.claude.json", home), "account file path")
	core.claude_lists_refresh_now()
	testing.expect(t, core.claude_lists_tick(), "tick notices refresh")
	lb := strings.builder_make(context.temp_allocator)
	for r in core.settings_file_rows() do fmt.sbprintf(&lb, "%s|%s|%s|%v\n", r.group, r.label, r.detail, r.button)
	lgot := strings.to_string(lb)
	for w in ([]string{"claude-plugin|able@mk|disabled|", "claude-plugin|zed@mk|enabled|", "claude-mcp|github|http|", "claude-mcp|local|stdio|", "claude-mcp|odd|server|", "claude-plugin|line@mk|enabled|", "claude-mcp|bidi|stdio|"}) {
		testing.expectf(t, strings.contains(lgot, w), "missing %q", w)
	}
	testing.expect(t, strings.index(lgot, "able@mk") < strings.index(lgot, "zed@mk"), "sorted")
	for ch in lgot do testing.expect(t, ch == '\n' || core.text_rune_ok(ch), "no bidi/control rune")
	for never in ([]string{SECRET, "odd@mk", "projsrv", "notone", "who@example", "token", "Bearer", "npx", "mcp.example", "rm -rf", ".claude.json", "API_KEY"}) {
		testing.expectf(t, !strings.contains(lgot, never), "leaked %s", never)
	}
	for r in core.settings_file_rows() do if r.group == "claude-plugin" || r.group == "claude-mcp" {
		s := core.setting_for_row(r.path)
		sec, card, ok := core.settings_group_section(r.group)
		testing.expect(t, s != nil && s.read_only && s.command == "" && r.button == "" && ok && sec == .Agents && card == "Claude Code", r.label)
	}
	// Cache hit when unchanged; settings_poll bumps settings_gen on change; hostile 100k '[' fails safe
	testing.expect(t, !core.claude_lists_tick())
	core.claude_lists_refresh_now()
	testing.expect(t, !core.claude_lists_tick(), "unchanged stamp skipped")
	write_mode(fmt.tprintf("%s/settings.json", cfg), `{"enabledPlugins": {"zed@mk": false}}`, 0o644)
	core.claude_lists_refresh_now()
	gen := core.settings_gen
	core.settings_poll()
	plugins, mcp, ok := core.claude_lists_of(cfg)
	testing.expect(t, core.settings_gen != gen && ok && len(plugins) == 1 && !plugins[0].enabled && len(mcp) == 4, "changed settings only")
	write_mode(fmt.tprintf("%s/.claude.json", cfg), strings.repeat("[", 100_000, context.temp_allocator), 0o600)
	core.claude_lists_refresh_now()
	_, mcp, _ = core.claude_lists_of(cfg)
	testing.expect_value(t, len(mcp), 0)
}

// 5. Claude credential boundary across every config profile (~/.claude, CLAUDE_CONFIG_DIR,
//    third profile, acct-only), symlinks/hard-links, HOME-alias safety, and relative env fallback.
@(test)
settings_files_claude_credential_boundary :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	home, proj := sf_setup(t)
	third := claude_setup(t, home, proj)

	// Active profile secrets refused for all callers; config allowed; unknown refused; aliases refused
	for p in claude_secret_paths(home, third) {
		testing.expectf(t, core.settings_credential(p), "refused %s", p)
		for c in ([]core.Caller{ui, {kind = .Control}, {kind = .Script}}) {
			r := core.run_command(core.Open_File{path = p}, c)
			testing.expectf(t, !r.ok && r.error == core.CREDENTIAL_REFUSED, "%s opened for %v", p, c.kind)
		}
	}
	for p in ([]string{fmt.tprintf("%s/settings.json", third), fmt.tprintf("%s/CLAUDE.md", third), fmt.tprintf("%s/keybindings.json", third), fmt.tprintf("%s/skills/s1/SKILL.md", third), fmt.tprintf("%s/agents/a.md", third), fmt.tprintf("%s/.claude/settings.local.json", proj), fmt.tprintf("%s/CLAUDE.md", proj)}) {
		testing.expectf(t, !core.settings_credential(p), "config allowed %s", p)
	}
	testing.expect(t, core.settings_credential(fmt.tprintf("%s/some-new-state.json", third)) && core.settings_hidden(fmt.tprintf("%s/.credentials.json", third)), "unknown & hidden")
	os.symlink(fmt.tprintf("%s/.credentials.json", third), fmt.tprintf("%s/in1.json", proj))
	os.link(fmt.tprintf("%s/.credentials.json", third), fmt.tprintf("%s/in2.json", proj))
	os.link(fmt.tprintf("%s/.claude.json", home), fmt.tprintf("%s/in3.json", proj))
	for n in ([]string{"in1.json", "in2.json", "in3.json"}) do testing.expect(t, core.settings_credential(fmt.tprintf("%s/%s", proj, n)), n)

	// Multi-profile coverage (~/.claude, work, third, acct-only) + HOME/symlink-to-HOME safety + relative fallback
	work, dflt, only := fmt.tprintf("%s/.claude-work", home), fmt.tprintf("%s/.claude", home), fmt.tprintf("%s/acct-only", home)
	os.make_directory_all(fmt.tprintf("%s/projects/-w", work))
	write_mode(fmt.tprintf("%s/projects/-p/s.jsonl", dflt), "{}\n", 0o600)
	write_mode(fmt.tprintf("%s/history.jsonl", dflt), "{}\n", 0o600)
	write_mode(fmt.tprintf("%s/.credentials.json", dflt), "{}", 0o600)
	write_mode(fmt.tprintf("%s/settings.json", dflt), "{}", 0o644)
	write_mode(fmt.tprintf("%s/.claude.json", only), "{}", 0o600)
	write_mode(fmt.tprintf("%s/projects/-q/s.jsonl", only), "{}\n", 0o600)
	os.set_env("CLAUDE_CONFIG_DIR", work)
	for p in ([]string{fmt.tprintf("%s/projects/-p/s.jsonl", dflt), fmt.tprintf("%s/history.jsonl", dflt), fmt.tprintf("%s/.credentials.json", dflt), fmt.tprintf("%s/projects/-w/s.jsonl", work), fmt.tprintf("%s/projects/-proj/abc.jsonl", third), fmt.tprintf("%s/history.jsonl", third), fmt.tprintf("%s/projects/-q/s.jsonl", only)}) {
		r := core.run_command(core.Open_File{path = p}, ui)
		testing.expectf(t, core.settings_credential(p) && !r.ok && r.error == core.CREDENTIAL_REFUSED, "multi-profile refused %s", p)
	}
	for p in ([]string{fmt.tprintf("%s/settings.json", dflt), fmt.tprintf("%s/settings.json", third), fmt.tprintf("%s/skills/s1/SKILL.md", third), fmt.tprintf("%s/notes.md", proj), fmt.tprintf("%s/notes.md", home)}) {
		testing.expectf(t, !core.settings_credential(p), "allowed %s", p)
	}
	link := fmt.tprintf("%s-link", home)
	os.symlink(home, link)
	for env_v in ([]string{home, link}) {
		os.set_env("CLAUDE_CONFIG_DIR", env_v)
		testing.expect(t, !core.settings_credential(fmt.tprintf("%s/notes.md", proj)) && core.settings_credential(fmt.tprintf("%s/.credentials.json", home)) && core.settings_credential(fmt.tprintf("%s/projects/-p/s.jsonl", dflt)), "HOME alias safe")
	}
	os.set_env("CLAUDE_CONFIG_DIR", "relative/dir")
	testing.expect_value(t, core.claude_config_dir(), dflt)
}

// 6. Codex rows, read-only hooks, TOCTOU save guard, plugin cache listing (symlink/secret refusal),
//    and token-name filter + scan cap + stamp cache invalidation.
@(test)
settings_files_codex_rows_and_plugins :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	home, proj := sf_setup(t)
	cx := fmt.tprintf("%s/.codex", home)
	cache := fmt.tprintf("%s/plugins/cache", cx)
	for d in ([]string{"sessions/2026/11/16", "prompts", "skills/s1"}) do os.make_directory_all(fmt.tprintf("%s/%s", cx, d))
	write_mode(fmt.tprintf("%s/config.toml", cx), "model = \"x\"\n", 0o644)
	write_mode(fmt.tprintf("%s/AGENTS.md", cx), "# mine\n", 0o644)
	write_mode(fmt.tprintf("%s/hooks.json", cx), "{}\n", 0o644)
	write_mode(fmt.tprintf("%s/skills/s1/SKILL.md", cx), "# s1\n", 0o644)
	write_mode(fmt.tprintf("%s/auth.json", cx), fmt.tprintf(`{{"key":"%s"}}`, SECRET), 0o600)
	write_mode(fmt.tprintf("%s/history.jsonl", cx), "{}\n", 0o600)
	write_mode(fmt.tprintf("%s/sessions/2026/11/16/rollout-x.jsonl", cx), "{}\n", 0o600)

	// Plugin fixtures (valid + hidden/odd/file/symlink/secret)
	os.make_directory_all(fmt.tprintf("%s/openai-curated/github/1a2b3c4/.codex-plugin", cache))
	write_mode(fmt.tprintf("%s/openai-curated/github/1a2b3c4/.mcp.json", cache), fmt.tprintf(`{{"token":"%s"}}`, SECRET), 0o600)
	os.make_directory_all(fmt.tprintf("%s/openai-curated/linear/0.2.0", cache))
	os.make_directory_all(fmt.tprintf("%s/openai-curated/linear/0.3.0", cache))
	os.make_directory_all(fmt.tprintf("%s/mine/notes/local", cache))
	os.make_directory_all(fmt.tprintf("%s/mine/.hidden/1", cache))
	os.make_directory_all(fmt.tprintf("%s/mine/bad name/1", cache))
	write_mode(fmt.tprintf("%s/mine/file-not-folder", cache), SECRET, 0o644)
	out := fmt.tprintf("%s/outside", home)
	os.make_directory_all(fmt.tprintf("%s/evilplug/9.9.9", out))
	os.symlink(out, fmt.tprintf("%s/linkedmk", cache))
	os.symlink(fmt.tprintf("%s/evilplug", out), fmt.tprintf("%s/mine/linkedplug", cache))
	os.symlink(fmt.tprintf("%s/evilplug/9.9.9", out), fmt.tprintf("%s/mine/notes/6.6.6", cache))

	codex_rows :: proc(only_plugins: bool) -> string {
		b := strings.builder_make(context.temp_allocator)
		for r in core.settings_file_rows() {
			if only_plugins {
				if r.group == "codex-plugin" do fmt.sbprintf(&b, "%s|%s|%v\n", r.label, r.detail, r.button)
			} else if strings.has_prefix(r.group, "codex") && r.group != "codex-accounts" && r.group != "codex-plugin" {
				fmt.sbprintf(&b, "%s|%s|%s|%v|%v\n", r.group, r.label, core.fs_display(r.path), r.exists, r.create)
			}
		}
		return strings.to_string(b)
	}

	core.harness_installed_probe[.Codex] = proc() -> bool { return false }
	testing.expect(t, codex_rows(false) == "" && codex_rows(true) == "", "hidden when not installed")
	core.harness_installed_probe[.Codex] = proc() -> bool { return true }
	testing.expect_value(t, codex_rows(false), "codex|config.toml|~/.codex/config.toml|true|false\ncodex|AGENTS.md|~/.codex/AGENTS.md|true|false\ncodex|prompts|~/.codex/prompts|true|false\ncodex|skills|~/.codex/skills|true|false\ncodex|hooks.json|~/.codex/hooks.json|true|false\n")
	pgot := codex_rows(true)
	testing.expect_value(t, pgot, "github@openai-curated|version 1a2b3c4|\nlinear@openai-curated|versions 0.2.0, 0.3.0|\nnotes@mine|version local|\n")
	for never in ([]string{SECRET, "evilplug", "9.9.9", "6.6.6", "linkedmk", "hidden", "bad name", "file-not-folder", "token"}) do testing.expectf(t, !strings.contains(pgot, never), "plugin leaked %s", never)
	testing.expect(t, core.settings_group_label("codex", "") == "Codex (global)" && core.settings_group_label("codex:work", "") == "Codex · work (global)" && core.settings_group_label("codex-plugin", "") == "Codex plugins", "codex labels")
	for g in ([]string{"codex", "codex:work", "codex-plugin"}) {
		_, card, ok := core.settings_group_section(g)
		testing.expect(t, ok && card == "Codex", g)
	}
	for r in core.settings_file_rows() do if r.group == "codex-plugin" {
		s := core.setting_for_row(r.path)
		testing.expect(t, s != nil && s.id == "codex_plugins" && s.read_only && s.command == "" && r.button == "", r.label)
	}

	// Tree root, no create/rename/delete, credentials/plugins refused, config editable, hooks read-only, TOCTOU save guard
	testing.expect(t, core.settings_tree_root(fmt.tprintf("%s/skills/s1", cx)) == cx && core.settings_tree_root(fmt.tprintf("%s/hooks", cx)) == cx && core.settings_tree_root(fmt.tprintf("%s/sessions", cx)) == "", "codex tree_root")
	testing.expect(t, !core.settings_new_ok(fmt.tprintf("%s/prompts", cx)) && !core.settings_row_editable(fmt.tprintf("%s/skills/s1/SKILL.md", cx)), "codex no CRUD")
	core.settings_create(fmt.tprintf("%s/AGENTS.override.md", cx))
	testing.expect(t, !os.exists(fmt.tprintf("%s/AGENTS.override.md", cx)), "no create in codex")
	for p in ([]string{"auth.json", "history.jsonl", "sessions/2026/11/16/rollout-x.jsonl", "plugins/cache/openai-curated/github/1a2b3c4/.mcp.json"}) {
		for c in ([]core.Caller{ui, {kind = .Control}}) {
			r := core.run_command(core.Open_File{path = fmt.tprintf("%s/%s", cx, p)}, c)
			testing.expectf(t, !r.ok && r.error == core.CREDENTIAL_REFUSED, "codex %s refused", p)
		}
	}
	for p in ([]string{fmt.tprintf("%s/config.toml", cx), fmt.tprintf("%s/skills/s1/SKILL.md", cx)}) {
		e := editor_of(core.run_command(core.Open_File{path = p}, ui).created_id)
		if !testing.expect(t, e != nil && !e.readonly && !e.codex_view_only, p) do continue
		ed_goto(e, 1, 1); ed_insert(e, "# edited\n")
		testing.expect(t, core.run_command(core.Save_File{e.tab_id}, ui).ok && strings.has_prefix(read_file_s(p), "# edited\n"), p)
	}
	eh := editor_of(core.run_command(core.Open_File{path = fmt.tprintf("%s/hooks.json", cx)}, ui).created_id)
	if testing.expect(t, eh != nil && eh.readonly && eh.codex_view_only, "hooks read-only") {
		ed_insert(eh, "x")
		testing.expect(t, !core.run_command(core.Save_File{eh.tab_id}, ui).ok && read_file_s(fmt.tprintf("%s/hooks.json", cx)) == "{}\n", "hooks save refused")
	}
	for target in ([]string{"history.jsonl", "hooks.json"}) {
		f := fmt.tprintf("%s/notes-%s.txt", proj, target)
		write_mode(f, "mine\n", 0o644)
		e := editor_of(core.run_command(core.Open_File{path = f}, ui).created_id)
		ed_insert(e, "x")
		real := fmt.tprintf("%s/%s", cx, target)
		before := read_file_s(real)
		os.remove(f); os.symlink(real, f)
		testing.expect(t, editor_save(e) != "" && read_file_s(real) == before, "TOCTOU save refused")
	}
	testing.expect(t, core.codex_view_only(fmt.tprintf("%s/hooks/pre.sh", cx)) && !core.codex_view_only(fmt.tprintf("%s/config.toml", cx)) && !core.codex_view_only(fmt.tprintf("%s/hooks.json", proj)), "codex_view_only")

	// plugins/ as symlink -> empty
	core.codex_plugins_forget()
	os.rename(fmt.tprintf("%s/plugins", cx), fmt.tprintf("%s/plugins-real", home))
	os.symlink(fmt.tprintf("%s/plugins-real", home), fmt.tprintf("%s/plugins", cx))
	testing.expect_value(t, codex_rows(true), "")

	// Token-shaped folder filter + 300-entry scan cap + stamp cache + mtime invalidation
	os.remove(fmt.tprintf("%s/plugins", cx))
	core.codex_plugins_forget()
	for name in ([]string{"ghp_abcdefghijklmnopqrstuvwxyz0123456789", "sk-proj-abc", "xoxb-123-456", "0123456789abcdef0123456789abcdef", "aB3dE5gH7jK9mN1pQ3sT5vW7yZ9bC1dF3h", "okplugin"}) do os.make_directory_all(fmt.tprintf("%s/mk/%s/1.0.0", cache, name))
	os.make_directory_all(fmt.tprintf("%s/mk/okplugin/0123456789abcdef0123456789abcdef01234567", cache))
	got_p := core.codex_plugins_of(cx)
	pb := strings.builder_make(context.temp_allocator)
	for e in got_p do fmt.sbprintf(&pb, "%s|%s\n", e.name, core.codex_plugin_detail(e))
	testing.expect_value(t, strings.to_string(pb), "okplugin@mk|version 1.0.0\n")
	when core.TEST_HOOKS {
		core.codex_plugins_forget()
		for i in 0 ..< 300 do os.make_directory_all(fmt.tprintf("%s/zbig/p%03d", cache, i))
		n0 := core.codex_plugins_walks
		got_p = core.codex_plugins_of(cx)
		testing.expect(t, len(got_p) <= 200 && core.codex_plugins_walks == n0 + 1 && core.codex_plugins_entries_read <= 3 * core.CODEX_PLUGINS_SCAN, "scan capped")
		core.codex_plugins_expire()
		_ = core.codex_plugins_of(cx)
		testing.expect_value(t, core.codex_plugins_walks, n0 + 1)
		time.sleep(20 * time.Millisecond)
		os.make_directory_all(fmt.tprintf("%s/mk/newone/2.0.0", cache))
		core.codex_plugins_expire()
		got_p = core.codex_plugins_of(cx)
		found := false
		for e in got_p do if e.name == "newone@mk" do found = true
		testing.expect(t, core.codex_plugins_walks == n0 + 2 && found, "new plugin invalidates cache")
	} else {
		_ = time.Millisecond
	}
}

// 7. Settings registry <-> window ACTIONS parity, search reachability for every row,
//    and left-tab filter/legacy-tab/command-spec invariants.
@(test)
settings_registry_and_tab_contracts :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sf_setup(t)
	for a in ACTIONS do testing.expectf(t, a.label != "", "action %s has no label", a.id)
	check_act :: proc(t: ^testing.T, s: ^core.Setting, id: string, own_label: bool) {
		a := action_by_id(id)
		if !testing.expectf(t, a != nil, "setting %s: missing action %s", s.id, id) do return
		if own_label do testing.expectf(t, a.label == core.setting_action_label(id), "action %s label mismatch", id)
		if a.ui != nil || a.pick_folder do return
		cmd, ok := a.make()
		if ok && cmd != nil do testing.expectf(t, core.command_type(cmd) == s.command || !own_label, "action %s sends %s != %s", id, core.command_type(cmd), s.command)
	}
	for &s in core.SETTINGS {
		if s.action != "" do check_act(t, &s, s.action, true)
		for c in s.choices do check_act(t, &s, c.action, true)
		for x in s.also do check_act(t, &s, x, false)
	}
	testing.expect_value(t, action_label(action_by_id("agent_notify")), "Atlas's notifications")

	state.settings.remote_machines = true
	rows := core.settings_file_rows()
	testing.expect(t, len(rows) > 10, "rows listed")
	for r in rows {
		_, _, ok := core.settings_group_section(r.group)
		found := false
		for h in core.settings_search(r.label, rows) do if (h.kind == .File || h.kind == .Row) && h.row.path == r.path do found = true
		testing.expectf(t, ok && found, "row %s (%s) sectioned & searchable", r.label, r.group)
	}

	// Filter preserved across Files <-> Sessions; legacy .Settings maps to .Sessions; command spec mentions settings
	core.run_command(core.Set_Left_Tab{tab = .Files}, ui)
	core.run_command(core.Set_Files_Filter{text = "main"}, ui)
	core.run_command(core.Set_Left_Tab{tab = .Sessions}, ui)
	testing.expect_value(t, state.files.filter, "main")
	core.run_command(core.Set_Left_Tab{tab = .Files}, ui)
	testing.expect_value(t, state.files.filter, "main")
	core.run_command(core.Set_Left_Tab{tab = .Settings}, ui)
	testing.expect_value(t, state.layout.left_tab, core.Left_Tab.Sessions)
	spec_ok := false
	for c in core.COMMAND_SPECS do if c.type == "set_left_tab" && strings.contains(c.does, "settings") do spec_ok = true
	testing.expect(t, spec_ok, "set_left_tab spec mentions settings")
}

// 1. JSON validation matrix (strict, comments, BOM), settings_json_kind classification,
//    and live editor save refusal/undo/reload-bar contract.
@(test)
settings_files_json_and_save_contract :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	home, proj := sf_setup(t)
	ad := fmt.tprintf("%s/.pi/agent", home)
	BOM :: "\xef\xbb\xbf"

	for c in ([]struct{ src: string, comments: bool, want: string }{
		{`{"a": [1, 2.5e3, -0, true, null, "x\n"]}`, false, ""},
		{BOM + `{"a": 1}`, false, ""},
		{"{\n  \"a\": 1,\n}", false, "line 3, column 1: a comma before }"},
		{"{\n  // note\n  \"a\": 1\n}", false, "line 2, column 3: expected a key in double quotes"},
		{`{"a": 01}`, false, "line 1, column 7: a bad number"},
		{`{"a": 1} x`, false, "line 1, column 10: more after the end of the JSON value"},
		{`["a",]`, false, "line 1, column 6: a comma before ]"},
		{`{"a": "b}`, false, "line 1, column 10: a string that never ends"},
		{"", false, "line 1, column 1: unexpected end of the file"},
		{BOM + "{\n  // a note\n  \"u\": \"http://x\", \"l\": [1, 2,],\n}\n", true, ""},
		{"/* no */ {}", true, "line 1, column 1: a comment (JSON has none)"},
		{"{\"a\": 1,, }", true, "line 1, column 11: a comma before }"},
	}) {
		testing.expect_value(t, core.json_check(c.src, comments = c.comments), c.want)
	}

	for c in ([]struct{ path: string, want: core.Json_Kind }{
		{fmt.tprintf("%s/settings.json", ad), .Strict},
		{fmt.tprintf("%s/keybindings.json", ad), .Strict},
		{fmt.tprintf("%s/mcp.json", ad), .Strict},
		{fmt.tprintf("%s/models.json", ad), .Comments},
		{fmt.tprintf("%s/.pi/settings.json", proj), .Strict},
		{fmt.tprintf("%s/extensions/subagent/tsconfig.json", ad), .None},
		{fmt.tprintf("%s/extensions/subagent/config.json", ad), .None},
		{fmt.tprintf("%s/modes.json", ad), .None},
		{fmt.tprintf("%s/.pi/other.json", proj), .None},
	}) {
		testing.expect_value(t, core.settings_json_kind(c.path), c.want)
	}

	// Strict settings.json: broken edit refused without touching disk or offering reload; valid saves & triggers reload bar
	sp := fmt.tprintf("%s/settings.json", ad)
	before := read_file_s(sp)
	r := core.run_command(core.Open_File{path = sp}, ui)
	if !testing.expect(t, r.ok, r.error) do return
	e := editor_of(r.created_id)
	ed_goto(e, 1, 2); ed_insert(e, `"broken": ,`)
	rs := core.run_command(core.Save_File{e.tab_id}, ui)
	testing.expect(t, !rs.ok && strings.has_prefix(rs.error, "not saved: invalid JSON at line 1, column 12") && read_file_s(sp) == before && strings.contains(e.notice, "invalid JSON") && !core.reload_flush(), rs.error)
	ed_undo(e); ed_insert(e, `"hideThinkingBlock": true, `)
	testing.expect(t, core.run_command(core.Save_File{e.tab_id}, ui).ok && strings.has_prefix(read_file_s(sp), `{"hideThinkingBlock": true, "defaultModel"`), "saved valid JSON")
	testing.expect(t, core.reload_flush() && state.reload.from_save && len(state.reload.changed) == 1 && state.reload.changed[0] == sp && core.reload_bar_shows(), "save offers reload")

	// models.json allows // comments & trailing commas; project & extension tsconfig.json unchecked; .pi/settings.json checked
	mp := fmt.tprintf("%s/models.json", ad)
	em := editor_of(core.run_command(core.Open_File{path = mp}, ui).created_id)
	ed_goto(em, 1, 1); ed_insert(em, "// mine\n"); ed_goto(em, 2, 17); ed_insert(em, ",")
	testing.expect(t, core.run_command(core.Save_File{em.tab_id}, ui).ok && read_file_s(mp) == "// mine\n{\"providers\": {},}", "models.json comments saved")
	for ts in ([]string{fmt.tprintf("%s/tsconfig.json", proj), fmt.tprintf("%s/extensions/subagent/tsconfig.json", ad)}) {
		write_mode(ts, "{\n  // ok\n}\n", 0o644)
		et := editor_of(core.run_command(core.Open_File{path = ts}, ui).created_id)
		ed_insert(et, " ")
		testing.expect(t, core.run_command(core.Save_File{et.tab_id}, ui).ok, "tsconfig unchecked")
	}
	ps := fmt.tprintf("%s/.pi/settings.json", proj)
	write_mode(ps, "{}", 0o644)
	ep := editor_of(core.run_command(core.Open_File{path = ps}, ui).created_id)
	ed_insert(ep, "x")
	testing.expect(t, !core.run_command(core.Save_File{ep.tab_id}, ui).ok, "project .pi/settings.json checked")
}

@(test)
settings_project_options_confirmation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	_, project := sf_setup(t)
	data := core.tk_dir(t, "project-options")
	core.w08_reset(data)
	defer core.w08_reset()
	core.ledger_reset(data)
	defer core.ledger_reset()
	path := fmt.tprintf("%s/project-harnesses.json", data)
	cmd := core.Set_Project_Harness{project_id = state.selected_project, harness = .Claude, field = "flags", value = "--verbose --permission-mode bypassPermissions"}
	for cancel in ([]bool{true, false}) {
		r := core.run_command(cmd, ui)
		if !testing.expect(t, r.error == "needs_confirmation" && !os.exists(path), r.error) do return
		if cancel {
			testing.expect(t, core.run_command(core.Cancel_Confirmation{token = r.confirm_token}, ui).ok && !os.exists(path))
			continue
		}
		// The Mac window confirms the command it got from its core, not the redacted log copy.
		replica: core.State
		testing.expect_value(t, core.replica_apply(&replica, core.state_full_json(&core.state), context.temp_allocator), "")
		if !testing.expect(t, len(replica.pending_confirmations) == 1) do return
		p := replica.pending_confirmations[0]
		testing.expect(t, p.command.(core.Set_Project_Harness) == cmd)
		confirm_pending(p.token)
		core.inbox_drain()
		testing.expect(t, len(state.pending_confirmations) == 0 && core.project_harness_for(project, .Claude).flags == cmd.value)
	}
}
