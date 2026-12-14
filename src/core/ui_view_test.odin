package core

// deck.view projections (ui_view.odin) and the UI host supervisor's pure parts
// (ui_supervisor.odin). Requirements (W01 DR-09, §3.2): every selector is a JSON object; an
// unknown one is "" and 0; no projection carries a confirmation's token, command or key, a
// harness's default flags, or (for a browser or a hub) a path; what a terminal printing changes
// re-renders nothing (no selector's hash moves); a change a selector names moves its hash and
// only the selectors that name it. Pure: a local State, never the global one; files: a temp folder.

import "core:encoding/json"
import "core:fmt"
import "core:mem/virtual"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

@(private = "file")
uvt_state :: proc() -> State {
	s: State
	s.projects = make([dynamic]Project, context.temp_allocator)
	append(&s.projects, Project{id = 1, label = "repo", name = "repo", cwd = "/Users/someone/secret-path/repo"})
	s.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	os_ := Open_Session{id = 10, project_id = 1, title = "work", cwd = "/Users/someone/secret-path/repo"}
	os_.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&os_.tabs, Tab{id = 100, kind = Pi_Tab{}, title = "pi", status = .Running, agent = .Working})
	append(&os_.tabs, Tab{id = 101, kind = Shell_Tab{}, title = "zsh", status = .Running})
	append(&os_.tabs, Tab{id = 102, kind = Editor_Tab{path = "/Users/someone/secret-path/repo/main.odin", preview = true}, title = "main.odin", status = .Running})
	append(&os_.tabs, Tab{id = 104, kind = Claude_Tab{harness = .Codex, model = "gpt-5", permission_mode = "plan", account = "/Users/someone/secret-path/.codex"}, title = "codex", status = .Running, waiting = true})
	// the Inspector's side channel (W09 D04): a question and a Crew panel, paths in their texts
	pi := &os_.tabs[0]
	pi.kind = Pi_Tab{model = "anthropic/opus"}
	pi.action_items = make([dynamic]Action_Item, context.temp_allocator)
	opts := make([dynamic]Action_Item_Option, context.temp_allocator)
	append(&opts, Action_Item_Option{label = "Ship", description = "see /Users/someone/secret-path/repo/PLAN.md"})
	append(&pi.action_items, Action_Item{id = "q1", rev = 2, title = "Ship it?", body = "read /Users/someone/secret-path/repo/NOTES.md", mode = .Single, options = opts, allow_free_text = true})
	pi.panels = make([dynamic]Panel, context.temp_allocator)
	rows := make([dynamic]Panel_Row, context.temp_allocator)
	acts := make([]Panel_Row_Action, 2, context.temp_allocator)
	acts[0] = {id = "stop", label = "Stop", confirm = true}
	// an extension's row: a path in its badge, an action's id, label and prompt, and the row's id
	acts[1] = {id = "open /Users/someone/secret-path/repo/a.log", label = "Open /Users/someone/secret-path/repo/a.log", prompt = "Reply about /Users/someone/secret-path/repo"}
	append(&rows, Panel_Row{id = "w1", text = "Reviewer in /Users/someone/secret-path/repo", badge = "running", tone = .Accent, actions = acts, worktree_cwd = "/Users/someone/secret-path/wt"})
	append(&rows, Panel_Row{id = "/Users/someone/secret-path/repo/b.log", text = "a log", badge = "in /Users/someone/secret-path/repo"})
	append(&pi.panels, Panel{id = "subagents", title = "Crew", rows = rows})
	append(&s.open_sessions, os_)
	s.docs = make([dynamic]Doc_Row, context.temp_allocator)
	append(&s.docs, Doc_Row{id = 4, path = "/Users/someone/secret-path/repo/main.odin", dirty = true})
	s.sidebar.pinned_projects = make([dynamic]string, context.temp_allocator)
	append(&s.sidebar.pinned_projects, "/Users/someone/secret-path/repo")
	s.files.checkouts = make([dynamic]Files_Checkout, context.temp_allocator)
	append(&s.files.checkouts, Files_Checkout{base = "/Users/someone/secret-path/repo", path = "/Users/someone/secret-path/repo-wt"})
	ms := make([]Machine_View, 1, context.temp_allocator)
	ms[0] = {no = 2, name = "buildbox", target = "someone@secret-path.example", status = .Online, os = "linux"}
	s.machines = ms
	s.current_session = 10
	s.pending_confirmations = make([dynamic]Pending_Confirmation, context.temp_allocator)
	append(&s.pending_confirmations, Pending_Confirmation{token = "TOKEN-sekrit-1234", summary = "Close tab", key = "KEY-sekrit", command = Close_Tab{tab_id = 101, confirm = "TOKEN-sekrit-1234"}, class = .Tab_Close, id = 7})
	s.settings.harness_flags[.Claude] = "--api-key FLAG-sekrit"
	s.settings.harness_flags[.Pi] = "--token FLAG-sekrit-pi"
	u := make([]Usage_Account, 1, context.temp_allocator)
	wins := make([]Usage_Window, 2, context.temp_allocator)
	wins[0] = {used_percent = 42.4, window_mins = 300, resets_at = 1_800_000_000}
	wins[1] = {name = "opus", used_percent = -1}
	u[0] = Usage_Account{key = "claude:/Users/someone/secret-path/.claude", source = .Claude, home = "/Users/someone/secret-path/.claude", label = "~/secret-path/.claude-work", plan = "max", account_hash = "ACCT-sekrit", error = "/Users/someone/secret-path failed", windows = wins}
	s.usage = u
	return s
}

// The control plane's stores (ui_control_plane.odin) with a secret or a path wherever one could
// be: a workspace (a folder), a template link (its project's folder), a tool's origin, a grant's
// file target and its profile's account digest, the instruction layers and plans (temp).
// A temp copy of a slice literal (which lives on the caller's stack).
@(private = "file")
uvt_slice :: proc(x: []$T) -> []T {
	out := make([]T, len(x), context.temp_allocator)
	copy(out, x)
	return out
}

@(private = "file")
uvt_cp :: proc() -> Ui_Control_Plane {
	a := context.temp_allocator
	cp := Ui_Control_Plane{gathered = true, project = 1, workspace = "/Users/someone/secret-path/repo", harness = "pi", has_project = true}
	cp.shared_path = "/Users/someone/secret-path/notes/instructions/AGENTS.md"
	hs := make([]Ui_Cp_Harness, 2, a)
	hs[0] = {id = "pi", name = "pi", installed = true, state = "ok", version = "0.70.0"}
	// two accounts of one name: the later is labelled by its folder (accounts_make's path_tilde)
	hs[1] = {id = "claude", name = "Claude Code", installed = true, accounts = uvt_slice([]string{"default", "work", "/Volumes/ext-secret/.claude-work", "~/a-secret/.claude-work"}), chosen = "/Volumes/ext-secret/.claude-work"}
	cp.harnesses = hs
	steps := make([dynamic]Resolve_Step, a)
	append(&steps, Resolve_Step{"definition", "global"})
	tools := make([]Ui_Cp_Tool, 2, a)
	tools[0] = {name = "review", owner = "user", origin = "/Users/someone/secret-path/skills/review/SKILL.md", version = "3",
		global = {id = "skill:review", kind = "skills", on = true, source = .Global, steps = steps},
		project = {id = "skill:review", kind = "skills", on = true, source = .Workspace, runtime = .Pending_Reload, reason = "the same text as /Users/someone/secret-path/repo/AGENTS.md", steps = steps}}
	tools[1] = {name = "compact", owner = "user", origin = "mods", locked = true, global = {id = "mod:compact", kind = "mods", on = true, source = .Lock}, project = {id = "mod:compact", kind = "mods", on = true, source = .Lock}}
	cp.tools = tools
	ws := make([]Ui_Cp_Workspace, 2, a)
	ws[0] = {key = "/Users/someone/secret-path/repo", project = 1, label = "repo"}
	ws[1] = {key = "/Users/someone/secret-path/other"}
	cp.workspaces = ws
	cells := make([]Ui_Cp_Cell, 2, a)
	cells[0] = {true, .Workspace}
	cp.compare = uvt_slice([]Ui_Cp_Compare{{id = "skill:review", global_on = true, differs = true, cells = cells}})
	tpl := Setup_Template{id = "base", rev = 2, name = "Base", harness = "pi", provenance = {source = "user_direct", created_from = "/Users/someone/secret-path/repo"}}
	tpl.selections = make([dynamic]Template_Selection, a)
	append(&tpl.selections, Template_Selection{"skill:review", "on"})
	cp.templates = uvt_slice([]Setup_Template{tpl})
	link := Ui_Cp_Link{link = {project_id = "/Users/someone/secret-path/other", template_id = "base", mode = "live", applied_rev = 2}}
	link.preview.items = make([dynamic]Template_Preview_Item, a)
	append(&link.preview.items, Template_Preview_Item{id = "skill:review", mode = "on", status = .Overridden_Locally, reason = "a local choice in /Users/someone/secret-path/other"})
	cp.links = uvt_slice([]Ui_Cp_Link{link})
	plan := Ui_Cp_Plan{evidence = "stale", reason = "/Users/someone/secret-path/repo/AGENTS.md changed on disk", destination = "/Users/someone/secret-path/data/plans/pi/x.md"}
	plan.plan = {harness = "pi", apply = .Reload}
	plan.plan.layers = make([dynamic]Instruction_Layer, a)
	append(&plan.plan.layers, Instruction_Layer{kind = .Project, path = "/Users/someone/secret-path/repo/AGENTS.md", digest = "d", delivery = .Native, reason = "the harness reads it itself"})
	plan.plan.conflicts = make([dynamic]string, a)
	append(&plan.plan.conflicts, "duplicate: /Users/someone/secret-path/repo/AGENTS.md and /Users/someone/secret-path/repo/CLAUDE.md")
	cp.plans = uvt_slice([]Ui_Cp_Plan{plan})
	g := Grant{id = 5, agent = {"claude", "work-0123456789abcdef"}, actions = {.Skill, .Mod_Source}, duration = .Until_Revoked, state = .Active, user = "someone"}
	g.targets = make([dynamic]Grant_Target, a)
	append(&g.targets, Grant_Target{.Mod, "compact"}, Grant_Target{.File, "/Users/someone/secret-path/notes.md"})
	cp.grants = uvt_slice([]Ui_Cp_Grant{{g, "active"}, {Grant{id = 6, agent = {"pi", "default"}, state = .Suspended_Breaker}, "suspended_breaker"}})
	cp.groups = uvt_slice([]Grant_Group{{id = 9, grant_id = 5, target = {.File, "/Users/someone/secret-path/notes.md"}, commits = 2, state = .Closed, base_hash = "HASH-sekrit", last_hash = "HASH-sekrit"}})
	cp.propose_only = uvt_slice([]string{"mods"})
	return cp
}

@(private = "file")
uvt_all :: proc(s: ^State, scope: Ui_View_Scope, cp: ^Ui_Control_Plane = nil) -> (texts: map[string]string, hashes: map[string]u64) {
	texts = make(map[string]string, context.temp_allocator)
	hashes = make(map[string]u64, context.temp_allocator)
	for sel in UI_VIEW_SELECTORS {
		t, h := ui_view_json(s, sel, scope, cp)
		texts[sel], hashes[sel] = t, h
	}
	return
}

@(test)
ui_view_selectors_are_objects :: proc(t: ^testing.T) {
	s := uvt_state()
	for scope in ([]Ui_View_Scope{{}, {web = true}, {hub = true}, {profile = "compact", platform = "web"}}) {
		for sel in UI_VIEW_SELECTORS {
			text, hash := ui_view_json(&s, sel, scope)
			v, err := json.parse_string(text, allocator = context.temp_allocator)
			_, isobj := v.(json.Object)
			testing.expectf(t, err == nil && isobj, "%s: a JSON object (%v): %s", sel, err, text)
			testing.expect(t, hash != 0 && hash == ui_view_hash(text), "its hash")
			again, h2 := ui_view_json(&s, sel, scope)
			testing.expect(t, again == text && h2 == hash, "deterministic")
		}
	}
	text, hash := ui_view_json(&s, "no_such_selector", {})
	testing.expect(t, text == "" && hash == 0, "an unknown selector")
	// the empty State too
	empty: State
	for sel in UI_VIEW_SELECTORS {
		text, _ := ui_view_json(&empty, sel, {})
		_, err := json.parse_string(text, allocator = context.temp_allocator)
		testing.expectf(t, err == nil, "%s of an empty State", sel)
	}
}

// Never a secret: no secret key (a confirmation's token, command or key, the harness flags, an
// account hash) and none of the secret values (sentinels), in any scope, with or without the
// control plane; no path for a browser or a hub. The registry's own words ("Copy a control
// token") are no secret and are projected as they are.
@(test)
ui_view_redacts :: proc(t: ^testing.T) {
	s := uvt_state()
	cp := uvt_cp()
	hits := 0
	for scope in ([]Ui_View_Scope{{}, {web = true}, {hub = true}}) do for with_cp in ([]bool{false, true}) {
		texts, _ := uvt_all(&s, scope, with_cp ? &cp : nil)
		for sel, text in texts {
			for secret in ([]string{`"token"`, `"token":`, `"confirm":`, `"confirm_key":`, `"confirm_cmd":`, `"command":{`, `"harness_flags"`, `"account_hash":`, `"secret":`, `"base_hash"`, `"last_hash"`,
				"TOKEN-sekrit", "KEY-sekrit", "FLAG-sekrit", "ACCT-sekrit", "HASH-sekrit", "0123456789abcdef"}) {
				testing.expectf(t, !strings.contains(text, secret), "%s (%v) leaks %q: %s", sel, scope, secret, text)
			}
			if (scope.web || scope.hub) do for p in ([]string{"secret-path", "ext-secret", "a-secret"}) do testing.expectf(t, !strings.contains(text, p), "%s: no path for a browser or a hub (%s): %s", sel, p, text)
			if strings.contains(text, "secret-path") do hits += 1
		}
	}
	// sometimes: the window's own scope does carry the paths, and attention the confirmation
	testing.expect(t, hits > 0, "the window's scope carries paths")
	for scope in ([]Ui_View_Scope{{}, {web = true}}) {
		texts, _ := uvt_all(&s, scope, &cp)
		testing.expect(t, strings.contains(texts["agents"], `"profile":"work"`), "a profile without its account digest")
		testing.expect(t, strings.contains(texts["settings"], `"label":"Copy a control token"`), "the registry's words as they are")
		if scope.web {
			testing.expectf(t, strings.contains(texts["settings"], `"accounts":["default","work",".claude-work",".claude-work"],"chosen":".claude-work"`), "an account labelled by its folder: the folder's name only: %s", texts["settings"])
			testing.expect(t, strings.contains(texts["usage"], `"label":".claude-work"`), "a usage account by its folder's name only")
			testing.expect(t, strings.contains(texts["agents"], `"label":"a file on this Mac"`), "a file target, without its path")
			testing.expect(t, strings.contains(texts["tools"], `"name":"AGENTS.md"`) && strings.contains(texts["tools"], "duplicate: AGENTS.md and CLAUDE.md"), "a layer and a conflict by file name")
		} else {
			testing.expect(t, strings.contains(texts["agents"], `"label":"notes.md"`) && strings.contains(texts["tools"], `"path":"/Users/someone/secret-path/repo/AGENTS.md"`), "this Mac's window sees the files")
		}
	}
	att, _ := ui_view_json(&s, "attention", {web = true})
	testing.expect(t, strings.contains(att, `"summary":"Close tab"`) && strings.contains(att, `"id":7`), "the confirmation's summary and id are there")
}

@(test)
ui_view_invalidation :: proc(t: ^testing.T) {
	s := uvt_state()
	_, before := uvt_all(&s, {web = true})
	// a terminal printing: no selector moves (terminal output re-renders nothing)
	s.open_sessions[0].tabs[1].output_recent = true
	s.open_sessions[0].tabs[1].has_term = true
	_, after := uvt_all(&s, {web = true})
	for sel in UI_VIEW_SELECTORS do testing.expectf(t, before[sel] == after[sel], "%s moved on terminal output", sel)
	// a tab renamed: tabs moves, settings and jobs do not
	s.open_sessions[0].tabs[1].title = "renamed"
	_, renamed := uvt_all(&s, {web = true})
	testing.expect(t, renamed["tabs"] != after["tabs"], "tabs moves on a rename")
	for sel in ([]string{"settings", "jobs", "usage", "workspaces", "client"}) do testing.expectf(t, renamed[sel] == after[sel], "%s did not move", sel)
	// a harness flag changed: nothing moves (it is never projected)
	s.settings.harness_flags[.Codex] = "--other"
	_, flags := uvt_all(&s, {web = true})
	for sel in UI_VIEW_SELECTORS do testing.expectf(t, flags[sel] == renamed[sel], "%s moved on a harness flag", sel)
	// the control plane: a grant paused moves agents, not tools; a template edit moves tools, not agents
	cp := uvt_cp()
	_, c0 := uvt_all(&s, {web = true}, &cp)
	cp.grants[0].state = "paused"
	_, c1 := uvt_all(&s, {web = true}, &cp)
	testing.expect(t, c1["agents"] != c0["agents"] && c1["tools"] == c0["tools"] && c1["settings"] == c0["settings"], "a grant: agents only")
	cp.templates[0].name = "Renamed"
	_, c2 := uvt_all(&s, {web = true}, &cp)
	testing.expect(t, c2["tools"] != c1["tools"] && c2["agents"] == c1["agents"], "a template: tools only")
	cp.grants[0].state = "active"
	cp.templates[0].name = "Base"
	_, c3 := uvt_all(&s, {web = true}, &cp)
	for sel in UI_VIEW_SELECTORS do testing.expectf(t, c3[sel] == c0[sel], "%s: back to the same hash", sel)
	// the theme: settings moves
	s.settings.reduce_motion = true
	_, motion := uvt_all(&s, {web = true})
	testing.expect(t, motion["settings"] != flags["settings"], "settings moves")
	// toggle-off identity: back to the start, the hashes are the start's
	s.settings.reduce_motion = false
	_, back := uvt_all(&s, {web = true})
	testing.expect(t, back["settings"] == flags["settings"], "back to the same hash")
}

@(test)
ui_supervisor_lines :: proc(t: ^testing.T) {
	c, m, ok := ui_supervisor_split("w3\t{\"type\":\"ui.full\"}")
	testing.expect(t, ok && c == "w3" && m == `{"type":"ui.full"}`, "a client's line")
	for bad in ([]string{"", "w3", "\t{}", "w3\t", "w3\tnot json", "w3 {}"}) {
		_, _, ok2 := ui_supervisor_split(bad)
		testing.expectf(t, !ok2, "%q refused", bad)
	}
	found := false
	for f in CORE_FEATURES do if f == FEATURE_UI_TREE do found = true
	testing.expect(t, found, "ui_tree_v1 in the hello's features")
}

@(test)
ui_supervisor_package_reads :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/deckhand-uiview-%d", "/tmp", posix.getpid())
	defer os.remove_all(root)
	os.make_directory(root)
	os.make_directory(fmt.tprintf("%s/deckhand", root))
	_ = os.write_entire_file(fmt.tprintf("%s/api.lua", root), transmute([]u8)string("return {API_REVISION = 1}\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/deckhand/root.lua", root), transmute([]u8)string("return \"x\\n\"\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/deckhand/notes.txt", root), transmute([]u8)string("skipped"))
	text, err := ui_host_package_json(root)
	testing.expectf(t, err == "", "reads: %s", err)
	v, perr := json.parse_string(text, allocator = context.temp_allocator)
	testing.expect(t, perr == nil, "JSON")
	files := v.(json.Object)["files"].(json.Array)
	testing.expect_value(t, len(files), 2)
	testing.expect(t, files[0].(json.Object)["path"].(json.String) == "api.lua", "sorted")
	testing.expect(t, files[1].(json.Object)["provider"].(json.String) == "deckhand", "the first folder is the provider")
	testing.expect(t, files[1].(json.Object)["source"].(json.String) == "return \"x\\n\"\n", "the bytes, escaped and back")
	// a link is refused, not followed
	posix.symlink("/etc/hosts", strings.clone_to_cstring(fmt.tprintf("%s/deckhand/link.lua", root), context.temp_allocator))
	_, lerr := ui_host_package_json(root)
	testing.expect(t, strings.contains(lerr, "link"), "a link refused")
	os.remove(fmt.tprintf("%s/deckhand/link.lua", root))
	// a file over the limit
	big := make([]u8, UI_HOST_FILE_MAX + 1, context.temp_allocator)
	for &c in big do c = '-'
	_ = os.write_entire_file(fmt.tprintf("%s/deckhand/big.lua", root), big)
	_, berr := ui_host_package_json(root)
	testing.expect(t, strings.contains(berr, "size"), "a file over the limit refused")
}

// The real deckhand-ui-host, started as the supervisor starts it (the package over the config
// fd, the keepalive pipe): a subscriber gets a ui.full under its client id, and a stop reaps it.
@(test)
ui_supervisor_runs_the_host :: proc(t: ^testing.T) {
	bin := #directory + "/../../build/deckhand-ui-host"
	if !os.exists(bin) {
		testing.expectf(t, false, "%s is not built: odin build tools/deckhand-ui-host -out:build/deckhand-ui-host", bin)
		return
	}
	saved := ui_sup
	defer ui_sup = saved
	ui_sup = Ui_Supervisor{stdin_fd = -1, stdout_fd = -1, keepalive_fd = -1, bin_override = bin, dir_override = #directory + "/../../ui"}
	err := ui_supervisor_start()
	testing.expectf(t, err == "", "starts: %s", err)
	if err != "" do return
	defer ui_supervisor_stop()
	pid := ui_sup.pid
	// a control plane snapshot as a view send leaves it (its arena holds the gather's copies)
	testing.expect(t, virtual.arena_init_growing(&ui_sup.cp_arena) == nil, "an arena")
	_ = strings.clone("scratch", virtual.arena_allocator(&ui_sup.cp_arena))
	ui_sup.cp.gathered = true
	in_ := "{\"type\":\"view.full\",\"rev\":1,\"views\":{}}\n{\"type\":\"ui.subscribe\",\"client\":\"w9\",\"profile\":\"desktop\",\"have\":0,\"api\":1}\n"
	testing.expect(t, posix.write(ui_sup.stdin_fd, raw_data(in_), uint(len(in_))) == len(in_), "written")
	got := make([dynamic]u8, context.temp_allocator)
	for i := 0; i < 500 && strings.index_byte(string(got[:]), '\n') < 0; i += 1 {
		pfd := [1]posix.pollfd{{fd = ui_sup.stdout_fd, events = {.IN}}}
		if posix.poll(&pfd[0], 1, 20) <= 0 do continue
		chunk: [65536]u8
		n := posix.read(ui_sup.stdout_fd, raw_data(chunk[:]), len(chunk))
		if n > 0 do append(&got, ..chunk[:n])
		else if n == 0 do break
	}
	line := string(got[:])
	if nl := strings.index_byte(line, '\n'); nl >= 0 do line = line[:nl]
	client, msg, ok := ui_supervisor_split(line)
	testing.expectf(t, ok && client == "w9" && strings.has_prefix(msg, `{"v":1,"type":"ui.full"`), "a ui.full for w9: %.200s", line)
	ui_supervisor_stop()
	testing.expect(t, ui_sup.pid == 0 && ui_sup.stdin_fd < 0 && ui_sup.stops == 1, "stopped")
	testing.expect(t, !ui_sup.cp.gathered && ui_sup.cp_arena.curr_block == nil && ui_sup.cp_arena.total_reserved == 0, "the snapshot and its arena are freed")
	for i := 0; i < 300 && len(ui_sup.stopping) > 0; i += 1 {
		ui_supervisor_reap() // never a wait in stop: the tick reaps it
		time.sleep(10 * time.Millisecond)
	}
	st: i32
	testing.expect(t, posix.waitpid(posix.pid_t(pid), &st, {.NOHANG}) < 0, "reaped")
	delete(ui_sup.stopping)
	delete(ui_sup.sent_look)
}

// The control plane's projections (W10): every registry row once with its exact label, kind and
// section; the looks; the harnesses; the catalog in the global view and here; templates and their
// links; instruction plans; grants. Additive: the fields that were there still are.
@(test)
ui_view_control_plane :: proc(t: ^testing.T) {
	s := uvt_state()
	cp := uvt_cp()
	for scope in ([]Ui_View_Scope{{}, {web = true}}) {
		texts, _ := uvt_all(&s, scope, &cp)
		sv, err := json.parse_string(texts["settings"], allocator = context.temp_allocator)
		testing.expect(t, err == nil, "settings parses")
		so := sv.(json.Object)
		for k in ([]string{"theme", "appearance", "text_size", "term_text_pt", "reduce_motion", "dim_panes_off"}) do testing.expectf(t, k in so, "settings keeps %s", k)
		items := so["items"].(json.Array)
		testing.expect_value(t, len(items), len(SETTINGS))
		testing.expect_value(t, len(SETTINGS), 77)
		testing.expect_value(t, int(so["count"].(json.Float)), 77)
		for &r, i in SETTINGS {
			it := items[i].(json.Object)
			testing.expectf(t, it["id"].(json.String) == r.id && it["label"].(json.String) == r.label && it["kind"].(json.String) == enum_wire_name(r.kind) && it["section"].(json.String) == enum_wire_name(r.section),
				"row %d is %s as the registry has it", i, r.id)
			testing.expectf(t, it["this_mac_only"].(json.Boolean) == setting_this_mac_only(&r), "%s: this Mac only", r.id)
		}
		testing.expect_value(t, len(so["sections"].(json.Array)), len(Setting_Section))
		testing.expect_value(t, len(so["looks"].(json.Array)), 4)
		testing.expect_value(t, len(so["harnesses"].(json.Array)), 2)
		for k in ([]string{"machines", "web", "safety", "updates", "shortcuts"}) do testing.expectf(t, k in so, "settings has %s", k)

		tv, terr := json.parse_string(texts["tools"], allocator = context.temp_allocator)
		testing.expect(t, terr == nil, "tools parses")
		to := tv.(json.Object)
		testing.expect(t, "actions" in to, "tools keeps its actions")
		testing.expect_value(t, len(to["kinds"].(json.Array)), len(Cap_Kind))
		cat := to["catalog"].(json.Object)["items"].(json.Array)
		testing.expect_value(t, len(cat), 2)
		here := cat[0].(json.Object)["here"].(json.Object)
		testing.expect(t, here["runtime"].(json.String) == "pending_reload" && here["source"].(json.String) == "workspace", "the project's resolution")
		testing.expect_value(t, len(to["templates"].(json.Object)["links"].(json.Array)), 1)
		testing.expect_value(t, len(to["instructions"].(json.Object)["plans"].(json.Array)), 1)
		testing.expect(t, len(to["caps"].(json.Array)) >= len(HARNESS_CAPS_BUILTIN), "the capability matrix")

		av, aerr := json.parse_string(texts["agents"], allocator = context.temp_allocator)
		testing.expect(t, aerr == nil, "agents parses")
		ao := av.(json.Object)
		testing.expect(t, "items" in ao, "agents keeps its items")
		grants := ao["access"].(json.Object)["grants"].(json.Array)
		testing.expect_value(t, len(grants), 2)
		testing.expect(t, grants[1].(json.Object)["state"].(json.String) == "suspended_breaker", "the breaker's state")
		testing.expect(t, strings.contains(texts["mods"], `"id":"mod:compact"`), "mods lists the catalog's mods")
	}
	// nil: the same selectors, the lists empty
	texts, _ := uvt_all(&s, {web = true})
	testing.expect(t, strings.contains(texts["agents"], `"grants":[]`) && strings.contains(texts["tools"], `"plans":[]`), "no control plane: empty lists")
}

// A text that names a file, for a browser or a hub: each path is its last part, wherever it
// stands (after a quote, a paren, file://, project:, ~), whatever it holds (spaces); text that
// is no path stays as it is. This Mac's window sees the text unchanged.
@(test)
ui_view_redacts_paths_in_text :: proc(t: ^testing.T) {
	s := uvt_state()
	cp := uvt_cp()
	CASES := [?][2]string {
		{"duplicate: /Users/jane doe/My Repo/AGENTS.md and /Users/jane doe/My Repo/CLAUDE.md", "duplicate: AGENTS.md and CLAUDE.md"},
		{`read "/Users/jane doe/notes.md" twice`, `read "notes.md" twice`},
		{"(/Users/jane/x/y.md)", "(y.md)"},
		{"from file:///Users/jane/proj/z.md, then", "from file:z.md, then"},
		{"project:/Users/jane/proj", "project:proj"},
		{"~/jane-stuff/a.md changed", "a.md changed"},
		{`C:\Users\jane\b.md`, "b.md"},
		{"/Users/jane/repo/", "repo/"},
		{"and/or 1/2 stays", "and/or 1/2 stays"},
		{"no path at all", "no path at all"},
	}
	for c in CASES {
		cp.templates[0].provenance.created_from = c[0]
		for scope in ([]Ui_View_Scope{{}, {web = true}, {hub = true}}) {
			text, _ := ui_view_json(&s, "tools", scope, &cp)
			v, err := json.parse_string(text, allocator = context.temp_allocator)
			testing.expect(t, err == nil, "tools parses")
			if err != nil do continue
			got := string(v.(json.Object)["templates"].(json.Object)["items"].(json.Array)[0].(json.Object)["created_from"].(json.String))
			want := scope == (Ui_View_Scope{}) ? c[0] : c[1]
			testing.expectf(t, got == want, "%v: %q -> %q, want %q", scope, c[0], got, want)
			if scope != (Ui_View_Scope{}) do testing.expectf(t, !strings.contains(got, "jane"), "%q leaks a folder: %q", c[0], got)
		}
	}
}

// Agent access is this machine's: never in another machine's (a hub's) view, as grant_list
// refuses it ("never another machine"); a browser on this Mac sees it.
@(test)
ui_view_access_not_for_a_hub :: proc(t: ^testing.T) {
	s := uvt_state()
	cp := uvt_cp()
	for scope in ([]Ui_View_Scope{{}, {web = true}, {hub = true}}) {
		text, _ := ui_view_json(&s, "agents", scope, &cp)
		_, err := json.parse_string(text, allocator = context.temp_allocator)
		testing.expect(t, err == nil, "agents parses")
		testing.expectf(t, strings.contains(text, `"access":`) == !scope.hub, "%v: access %s", scope, scope.hub ? "left out" : "there")
		testing.expect(t, strings.contains(text, `"items":[`), "the agents themselves are there")
	}
}

// The client selector names the browser a browser: settings and agent access read
// platform == "web" for their this-Mac-only and fresh-pairing rules.
@(test)
ui_view_client_platform :: proc(t: ^testing.T) {
	s := uvt_state()
	web, _ := ui_view_json(&s, "client", {web = true})
	testing.expectf(t, strings.contains(web, `"platform":"web"`), "a browser's: %s", web)
	mac, _ := ui_view_json(&s, "client", {})
	testing.expectf(t, !strings.contains(mac, `"platform":"web"`), "this Mac's window: %s", mac)
	given, _ := ui_view_json(&s, "client", {platform = "linux"})
	testing.expect(t, strings.contains(given, `"platform":"linux"`), "a platform given is kept")
}

// The views are sent again after every command that changes a store the control plane snapshot
// reads (pi extensions, mods, accounts), not only the catalog's; a command that changes none
// leaves the revision.
@(test)
ui_control_plane_rev_moves :: proc(t: ^testing.T) {
	saved := ui_control_plane_rev
	defer ui_control_plane_rev = saved
	moving := [?]Command{
		Set_Pi_Extension{name = "guardrails", on = true}, Mod_Approve{id = "m"}, Mod_Disable{id = "m"}, Mod_Revert{id = "m"}, Mod_Reload{}, Mod_Propose{id = "m"},
		Add_Claude_Account{dir = "/x"}, Rename_Claude_Account{account = "x"}, Remove_Claude_Account{account = "x"}, Set_Claude_Account_Default{},
		Add_Antigravity_Account{}, Rename_Antigravity_Account{account = "x"}, Remove_Antigravity_Account{account = "x"}, Set_Antigravity_Account_Default{},
		Catalog_Set_Activation{}, Grant_Pause{},
	}
	for c in moving {
		before := ui_control_plane_rev
		ui_control_plane_note(c, {ok = true})
		testing.expectf(t, ui_control_plane_rev == before + 1, "%v moves the revision", c)
	}
	before := ui_control_plane_rev
	ui_control_plane_note(Set_Reduce_Motion{on = true}, {ok = true})
	testing.expect(t, ui_control_plane_rev == before, "a command outside the control plane does not")
}

// The snapshot's focus is what the gather reads (the focused project and its agent's harness):
// another tab of the same harness in the same project is the same focus; another project is not.
@(test)
ui_control_plane_focus_is_the_project :: proc(t: ^testing.T) {
	s := uvt_state()
	append(&s.open_sessions[0].tabs, Tab{id = 103, kind = Pi_Tab{}, title = "pi 2", status = .Running})
	s.open_sessions[0].active_tab = 100
	p0, h0 := ui_control_plane_focus(&s)
	testing.expect(t, p0 == 1 && h0 == "pi", "project 1, pi")
	s.open_sessions[0].active_tab = 103
	p1, h1 := ui_control_plane_focus(&s)
	testing.expect(t, p1 == p0 && h1 == h0, "another pi tab: the same focus")
	other := Open_Session{id = 11, project_id = 2, title = "other"}
	other.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&other.tabs, Tab{id = 200, kind = Pi_Tab{}, title = "pi", status = .Running})
	other.active_tab = 200
	append(&s.open_sessions, other)
	s.current_session = 11
	p2, _ := ui_control_plane_focus(&s)
	testing.expect(t, p2 == 2, "another project: another focus")
	s.current_session = 0
	p3, h3 := ui_control_plane_focus(&s)
	testing.expect(t, p3 == 0 && h3 == "", "no session: no focus")
}

// The Desk's fields (W09 D01–D05): the Bridge's pins, recency, needs-you marks and machine
// headers; the tab strip's harness, dirty dot, preview and permission mode; the Inspector's
// questions and Crew rows; the IDE's documents and checkouts by name; usage bars; who holds the
// view. A browser or a hub gets them all without a path: every text by its last part, never a
// row's worktree folder, a machine's ssh target or an account's folder.
@(test)
ui_view_w09_desk_fields :: proc(t: ^testing.T) {
	s := uvt_state()
	for scope in ([]Ui_View_Scope{{}, {web = true}, {hub = true}}) {
		texts, _ := uvt_all(&s, scope)
		want := [?][2]string{
			{"workspaces", `"pinned":true`}, {"workspaces", `"machines":[{"no":2,"name":"buildbox","status":"online","os":"linux"}]`},
			{"sessions", `"waiting":true`}, {"sessions", `"question":true`}, {"sessions", `"working":true`}, {"sessions", `"shown_at":0`},
			{"tabs", `"harness":"codex"`}, {"tabs", `"permission_mode":"plan"`}, {"tabs", `"model":"gpt-5"`},
			{"tabs", `"preview":true,"source":false,"loading":false,"doc":4,"dirty":true`},
			{"agents", `"model":"anthropic/opus"`}, {"agents", `"action_items":[{"id":"q1","rev":2,"title":"Ship it?"`},
			{"agents", `"free_text":true`}, {"agents", `"panels":[{"id":"subagents","title":"Crew","rows":[{"id":"w1"`},
			{"agents", `"actions":[{"id":"stop","label":"Stop","asks":true,"prompt":""},`},
			{"docs", `"name":"main.odin"`}, {"docs", `"open":[{"id":4,"name":"main.odin","dirty":true`},
			{"files", `"checkout_names":["repo-wt"]`}, {"files", `"left_tab":`},
			{"usage", `"bars":[{"name":"","known":true,"used":42,"window_mins":300,"resets_at":1800000000},{"name":"opus","known":false,"used":0`},
			{"notifications", `"web":{"listening":false,"devices":0,"viewer":"","push":"per_browser"}`},
			{"attention", `"questions":1,"errors":0`}, {"status", `"machine":0`},
		}
		for w in want do testing.expectf(t, strings.contains(texts[w[0]], w[1]), "%s (%v) has %s: %s", w[0], scope, w[1], texts[w[0]])
		for sel, text in texts {
			for leak in ([]string{"worktree_cwd", "/wt\""}) do testing.expectf(t, !strings.contains(text, leak), "%s (%v) leaks %q", sel, scope, leak)
			if scope.web || scope.hub do for leak in ([]string{"someone@", `"target"`, ".codex\""}) do testing.expectf(t, !strings.contains(text, leak), "%s (%v) leaks %q", sel, scope, leak)
			if sel != "settings" do testing.expectf(t, !strings.contains(text, "someone@"), "%s (%v): no machine's ssh target", sel, scope)
		}
		if scope.web || scope.hub {
			testing.expect(t, strings.contains(texts["agents"], `"context":"read NOTES.md"`) && strings.contains(texts["agents"], `"text":"Reviewer in repo"`) && strings.contains(texts["agents"], `"description":"see PLAN.md"`), "texts by their last part")
			for w in ([]string{`"badge":"in repo"`, `"id":"b.log"`, `{"id":"open a.log","label":"Open a.log","asks":false,"prompt":"Reply about repo"}`}) {
				testing.expectf(t, strings.contains(texts["agents"], w), "a row's badge, id and action by their last part (%v): %s", scope, w)
			}
		} else {
			testing.expect(t, strings.contains(texts["agents"], `"context":"read /Users/someone/secret-path/repo/NOTES.md"`), "this Mac's window sees the text as it is")
		}
	}
	// toggle-off identity: an answered question and a closed panel leave agents as it was without them
	base, _ := ui_view_json(&s, "agents", {web = true})
	saved_items, saved_panels := s.open_sessions[0].tabs[0].action_items, s.open_sessions[0].tabs[0].panels
	s.open_sessions[0].tabs[0].action_items, s.open_sessions[0].tabs[0].panels = nil, nil
	without, _ := ui_view_json(&s, "agents", {web = true})
	testing.expect(t, without != base && strings.contains(without, `"action_items":[],"panels":[]`), "none: empty lists")
	att, _ := ui_view_json(&s, "attention", {web = true})
	testing.expect(t, strings.contains(att, `"questions":0`), "no question counted")
	s.open_sessions[0].tabs[0].action_items, s.open_sessions[0].tabs[0].panels = saved_items, saved_panels
	again, _ := ui_view_json(&s, "agents", {web = true})
	testing.expect_value(t, again, base)
}

// Requirement (W09 round 1, D03): panes projects the session's layout tree as it is (each
// split's set_split id, its direction and child a's share; each leaf's pane), so the Desk lays
// out "right" and "down" splits and nested mixes as the core does; a session with no layout has
// none (the flat list stays).
@(test)
ui_view_panes_layout :: proc(t: ^testing.T) {
	s := uvt_state()
	os := &s.open_sessions[0]
	none, _ := ui_view_json(&s, "panes", {web = true})
	testing.expect(t, !strings.contains(none, `"layout"`), "no layout: none projected")
	os.panes = make([dynamic]Pane, context.temp_allocator)
	append(&os.panes, Pane{id = 1, active = 100, slot = 0}, Pane{id = 2, active = 101, slot = 1}, Pane{id = 3, active = 102, slot = 2})
	os.nodes = make([dynamic]Layout_Node, context.temp_allocator)
	append(&os.nodes, Layout_Node{id = 50, dir = .Right, ratio = 0.5, a = 1, b = 2, parent = -1}, Layout_Node{id = 1, leaf = true, pane = 1, parent = 0},
		Layout_Node{id = 51, dir = .Down, ratio = 0.3, a = 3, b = 4, parent = 0}, Layout_Node{id = 2, leaf = true, pane = 2, parent = 2}, Layout_Node{id = 3, leaf = true, pane = 3, parent = 2})
	os.root = 0
	os.active_tab = 100
	for scope in ([]Ui_View_Scope{{}, {web = true}, {hub = true}}) {
		text, _ := ui_view_json(&s, "panes", scope)
		testing.expectf(t, strings.contains(text, `"layout":{"split":50,"dir":"right","per_mille":500,"a":{"pane":1},"b":{"split":51,"dir":"down","per_mille":300,"a":{"pane":2},"b":{"pane":3}}}`), "the tree (%v): %s", scope, text)
		testing.expectf(t, strings.contains(text, `"active_kind":"pi","panes":[{"id":1,"active":100,"kind":"pi","slot":0},{"id":2,"active":101,"kind":"shell","slot":1},{"id":3,"active":102,"kind":"editor","slot":2}]`), "each pane's tab kind: %s", text)
		_, err := json.parse_string(text, allocator = context.temp_allocator)
		testing.expect(t, err == nil, "JSON")
	}
}
