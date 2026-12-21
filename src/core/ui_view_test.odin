package core

// deck.view projections (ui_view.odin) and the UI host supervisor's pure parts
// (ui_supervisor.odin). Requirements (W01 DR-09, §3.2): every selector is a JSON object; an
// unknown one is "" and 0; no projection carries a confirmation's token, command or key, a
// harness's default flags, or (for a browser or a hub) a path; what a terminal printing changes
// re-renders nothing (no selector's hash moves); a change a selector names moves its hash and
// only the selectors that name it. Pure: a local State, never the global one; files: a temp folder.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:log"
import "core:mem"
import "core:mem/virtual"
import "core:os"
import "core:slice"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"
import sq "../sqlite"

// A project's label is its folder as production makes it (short_label: `~/…` in the home folder,
// else the whole path, e.g. /Volumes/…); no rename.
@(private = "file")
uvt_state :: proc() -> State {
	context.allocator = context.temp_allocator // short_label allocates when it abbreviates a home path
	s: State
	s.projects = make([dynamic]Project, context.temp_allocator)
	append(&s.projects, Project{id = 1, label = short_label("/Users/someone/secret-path/repo"), cwd = "/Users/someone/secret-path/repo"})
	home := strings.trim_right(os.get_env("HOME", context.temp_allocator), "/")
	acme := strings.concatenate({home, "/secret-path/acme"}, context.temp_allocator)
	append(&s.projects, Project{id = 2, group = .Projects, label = short_label(acme), cwd = acme})
	s.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	os_ := Open_Session{id = 10, project_id = 1, title = "work", cwd = "/Users/someone/secret-path/repo"}
	os_.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&os_.tabs, Tab{id = 100, kind = Pi_Tab{}, title = "pi", status = .Running, agent = .Working})
	append(&os_.tabs, Tab{id = 101, kind = Shell_Tab{}, title = "zsh", status = .Running})
	append(&os_.tabs, Tab{id = 102, kind = Editor_Tab{path = "/Users/someone/secret-path/repo/main.odin", preview = true}, title = "main.odin", status = .Running})
	append(&os_.tabs, Tab{id = 104, kind = Agent_Tab{harness = .Codex, model = "gpt-5", permission_mode = "plan", account = "/Users/someone/secret-path/.codex"}, title = "codex", status = .Running, waiting = true})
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
	skills := make([]string, 1, context.temp_allocator)
	skills[0] = "tdd"
	append(&rows, Panel_Row{id = "w1", text = "Reviewer in /Users/someone/secret-path/repo", badge = "running", tone = .Accent, actions = acts, worktree_cwd = "/Users/someone/secret-path/wt",
		clickable = true, cost_text = "$0.42", task = "Fix /Users/someone/secret-path/repo/a.go\nthen test", output = "wrote /Users/someone/secret-path/repo/out.txt\ndone",
		cwd = "/Users/someone/secret-path/repo", exit_code = 1, started_ms = 1_800_000_000_000, skills = skills, tokens_in = 120000, tokens_out = 9000, context_tokens = 84000, context_limit = 200000, thinking = "high"})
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
	ws[0] = {key = "/Users/someone/secret-path/repo", project = 1, label = "~/secret-path/repo"} // a label that is a folder
	ws[1] = {key = "/Users/someone/secret-path/other"}
	cp.workspaces = ws
	cells := make([]Ui_Cp_Cell, 2, a)
	cells[0] = {true, .Workspace}
	cp.compare = uvt_slice([]Ui_Cp_Compare{{id = "skill:review", global_on = true, differs = true, cells = cells}})
	tpl := Setup_Template{id = "base", rev = 2, name = "Base", harness = "pi", provenance = {source = "user_direct", created_from = "/Users/someone/secret-path/repo"}}
	tpl.selections = make([dynamic]Template_Selection, a)
	append(&tpl.selections, Template_Selection{"skill:review", "on"})
	cp.templates = uvt_slice([]Setup_Template{tpl})
	link := Ui_Cp_Link{link = {project_id = "/Users/someone/secret-path/other", template_id = "base", mode = "live", applied_rev = 2}, label = "/Volumes/ext-secret/other"}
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
	uvt_atlas(&cp)
	return cp
}

// W11: Atlas's lists and the jobs' extras, with a path or a secret wherever one could be: an
// Inbox card's target, scope and preview, a retired card's body,
// a ledger entry, an adoption's folders, a memory note's project and text, a job's
// prompt, run folder and log tail (temp).
GH_SEKRIT :: "ghp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"

@(private = "file")
uvt_atlas :: proc(cp: ^Ui_Control_Plane) {
	a := &cp.atlas
	a.proposals = {count = 2, proposals = uvt_slice([]Atlas_Wire_Proposal{
		{id = "p1", kind = "customization", summary = "Update /Users/someone/secret-path/repo", target_file = "/Users/someone/secret-path/data/pi.md",
		 preview = "token: " + GH_SEKRIT, scope_projects = "/Users/someone/secret-path/repo", custom_cmd_type = "instructions_set"},
		{id = "p4", kind = "customization", summary = "Use the Warm look", custom_cmd_type = "set_theme"},
	})}
	a.ledger = {entries = uvt_slice([]Atlas_Wire_Ledger_Entry{{id = "memory:USER.md", path = "/Users/someone/secret-path/notes/memory/USER.md", hash = "HASH-sekrit", prev_snapshot_path = "snap-sekrit"}}),
		changes = uvt_slice([]Atlas_Wire_Ledger_Change{
			{change_id = 41, entry_id = "memory:USER.md", kind = "memory", action = "recorded", who = "atlas", why = "remembered /Users/someone/secret-path/x", ts = 100, undoable = true},
			{change_id = 40, entry_id = "skill:p0", kind = "skill", action = "approved", who = "user", ts = 90},
		})}
	a.adoptions = {adoptions = uvt_slice([]Atlas_Wire_Adoption{{id = "a1", kind = "skill", harness = "claude", source_path = "/Users/someone/secret-path/.claude/skills/review", dest_path = "/Users/someone/secret-path/notes/skills/review", ts = 5}})}
	a.mods = {enabled = true, mods = uvt_slice([]Atlas_Wire_Mod{{id = "compact", name = "Compact", status = "pending_approval", hash = "abc123", pending_caps = uvt_slice([]string{"display"}), last_error = "/Users/someone/secret-path/mods/compact/init.lua:3: boom"}})}
	a.memory = {total = 1, items = uvt_slice([]Atlas_Wire_Memory_Item{{id = "mem_1", tier = "loaded", kind = "fact", file = "memory/USER.md", project = "/Users/someone/secret-path/repo", preview = "api_key = " + GH_SEKRIT}})}
	cp.jobs = uvt_slice([]Job_View{{id = "nightly", owner_project = 1, running = true, run = "2026-12-14-0100", started = 100, duration = 30, log_tail = "ran in /Users/someone/secret-path/repo"}})
}

// A job of this Mac's, owned by project 1, with its folder and history lines naming paths (temp).
@(private = "file")
uvt_jobs :: proc(s: ^State) {
	r := Job_Row{id = "nightly", name = "Nightly", path = "/Users/someone/secret-path/notes/jobs/nightly.md", project = "~/secret-path/repo", folder = "/Users/someone/secret-path/repo",
		model = "anthropic/x", preview = "Check /Users/someone/secret-path/repo", timeout = 600, steps = 1,
		schedule = "daily 09:00", enabled = true, running = true, owner = .Project, owner_name = "~/secret-path/repo", last_status = "ok", last_run = "2026-12-13-0900"} // two projects named repo: its label
	r.recent = make([dynamic]string, context.temp_allocator)
	append(&r.recent, "ok: built /Users/someone/secret-path/repo")
	s.jobs = make([dynamic]Job_Row, context.temp_allocator)
	append(&s.jobs, r)
	s.settings.jobs_paused = true
	s.projects[0].group = .Projects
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

// The published list is also the hosts' delivery order. Compare both ways,
// so a stale selector in the Lua stub fails just like an undocumented one.
@(test)
ui_view_selector_manifest :: proc(t: ^testing.T) {
	check :: proc(t: ^testing.T, field: string, want: []string) {
		api :: #load("../../ui/api.lua", string)
		_, _, rest := strings.partition(api, fmt.tprintf("\t%s = {{", field))
		list, _, _ := strings.partition(rest, "}")
		names := make([dynamic]string, context.temp_allocator)
		for entry in strings.split(list, ",", context.temp_allocator) {
			name := strings.trim(strings.trim_space(entry), `"`)
			if name != "" do append(&names, name)
		}
		testing.expectf(t, rest != "" && slice.equal(names[:], want), "ui/api.lua %s: %v, expected %v", field, names[:], want)
	}
	bundled := make([dynamic]string, context.temp_allocator)
	for decl in UI_VIEW_SELECTOR_DECLS do if decl.bundled_only do append(&bundled, decl.name)
	check(t, "selectors", UI_VIEW_SELECTORS[:])
	check(t, "bundled_selectors", bundled[:])
}

@(private = "file")
UVT_MIRROR :: `{"type":"user","entrypoint":"cli","version":"2.1.83","gitBranch":"HEAD","slug":"calm-blue-river","message":{"role":"user"}}`+"\n"+
	`{"type":"assistant","requestId":"req_syn_abcdef012345456789abcdef","message":{"role":"assistant","id":"msg_syn_0123456789ab4def81234567"}}`+"\n"

@(private = "file")
uvt_mirror :: proc(t: ^testing.T, base: string, cp: ^Ui_Control_Plane) -> (account, mirror: string) {
	account = fmt.tprintf("%s/.claude", base)
	cp.harnesses[1].chosen_dir = account
	cp.harnesses[1].account_dirs = uvt_slice([]string{account})
	mirror = fmt.tprintf("%s/projects/example/legacy-mirror.jsonl", account)
	testing.expect(t, tk_write(mirror, UVT_MIRROR))
	return
}

// Optional fields need not appear in every scope. Nothing outside the declaration
// may appear, and every declared field must be reachable in at least one view.
@(test)
ui_view_selector_keys :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	home, root := tk_dir(t, "home"), tk_dir(t, "project")
	tk_env(t, "HOME", home)
	tk_env(t, "DECKHAND_DATA_DIR", home)
	state = uvt_state()
	uvt_jobs(&state)
	cp := uvt_cp()
	cp.assignments = true
	cp.applied = uv_applied_evidence(&cp)
	state.live.machine = "Mac"
	state.home_open = true
	state.layout.left_tab = .Docks
	state.focus_widget = "picker:add_project"
	state.page_detail.page = "mods"
	state.projects[0].cwd, state.projects[1].missing = root, true
	o := &state.open_sessions[0]
	o.cwd, o.active_tab = root, 100
	// Both the update and the reload bars are local to the live host.
	o.tabs[0].reload.queued, o.tabs[0].reload.stale = .Restart, true
	o.tabs[3].kind = Agent_Tab{harness = .Claude}
	o.tabs[3].reload.version, o.tabs[3].reload.stale = "old", true
	state.reload.claude.ident = "new"

	Keys :: map[[2]string]bool
	seen := make(Keys, context.temp_allocator)
	observe :: proc(t: ^testing.T, seen: ^Keys, cp: ^Ui_Control_Plane, scope: Ui_View_Scope, names: []string) {
		for name in names {
			text, _ := ui_view_json(&state, name, scope, cp)
			v, err := json.parse_string(text, allocator = context.temp_allocator)
			obj, ok := v.(json.Object)
			testing.expectf(t, err == nil && ok, "%s: %v: %s", name, err, text)
			for key in obj do seen[{name, string(key)}] = true
		}
	}
	for scope in ([]Ui_View_Scope{{}, {web = true}, {hub = true}}) do observe(t, &seen, &cp, scope, UI_VIEW_SELECTORS[:])

	// Observe the worker before and after publishing its snapshot.
	state.claude_disk = make([dynamic]Claude_Disk, context.temp_allocator)
	_, mirror := uvt_mirror(t, home, &cp)
	append(&state.claude_disk, Claude_Disk{listed = true, harness = .Claude, path = mirror})
	cache: Ui_Library
	defer ui_library_free(&cache)
	ui_library_request(&cache, &state, &cp, false)
	observe(t, &seen, &cp, {library = &cache}, {"library"})
	ui_library_poll(&cache, wait = true)
	observe(t, &seen, &cp, {library = &cache}, {"library"})

	// A web Explorer with a pending listing and filter, undo, and a known branch.
	old_viewer, repos := viewer, wt_repos
	defer viewer, wt_repos = old_viewer, repos
	rt: Viewer_Runtime
	viewer = &rt
	viewer.files.filter.root, viewer.files.filter.query = root, "x"
	viewer.undo.root = root
	viewer.undo.ops = make([dynamic]Files_Undo, 1, context.temp_allocator)
	fs_project_files(root)
	dir := files_dir(root, false)
	dir.loading = true
	defer dir.loading = false
	repo := Wt_Repo{ok = true, checkouts = make([dynamic]Wt_Checkout, context.temp_allocator)}
	append(&repo.checkouts, Wt_Checkout{path = root, branch = "main"})
	wt_repos = make([dynamic]^Wt_Repo, context.temp_allocator)
	append(&wt_repos, &repo)
	cp.explorer, cp.worktrees = true, &repo
	state.layout.left_tab, state.focus_widget, state.files.filter = .Files, "palette", "x"
	observe(t, &seen, &cp, {web = true}, {"files", "actions"})

	state.focus_widget, state.usage_subagents.subagent_month.turns = "usage", 1
	observe(t, &seen, &cp, {}, {"usage"})
	o.agent, o.project_id, state.files.back_session = .Files, 0, o.id
	state.focus_widget = "files"
	observe(t, &seen, &cp, {}, {"status", "desk", "tabs"})
	state.focus_widget = "atlas"
	observe(t, &seen, &cp, {web = true}, {"status", "desk"})

	for decl, id in UI_VIEW_SELECTOR_DECLS {
		testing.expectf(t, !slice.contains(UI_VIEW_SELECTORS[:int(id)], decl.name), "duplicate selector %s", decl.name)
		for key in decl.keys {
			pair := [2]string{decl.name, key}
			testing.expectf(t, pair in seen, "%s.%s never emitted or declared twice", decl.name, key)
			delete_key(&seen, pair)
		}
	}
	for pair in seen do testing.expectf(t, false, "undeclared %s.%s", pair[0], pair[1])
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
	uvt_jobs(&s)
	cp := uvt_cp()
	hits := 0
	for scope in ([]Ui_View_Scope{{}, {web = true}, {hub = true}}) do for with_cp in ([]bool{false, true}) {
		texts, _ := uvt_all(&s, scope, with_cp ? &cp : nil)
		for sel, text in texts {
			for secret in ([]string{`"token"`, `"token":`, `"confirm":`, `"confirm_key":`, `"confirm_cmd":`, `"command":{`, `"harness_flags"`, `"default_flags"`, `"last_result"`, `"pairing_code"`, `"account_hash":`, `"secret":`, `"base_hash"`, `"last_hash"`,
				"TOKEN-sekrit", "KEY-sekrit", "FLAG-sekrit", "ACCT-sekrit", "HASH-sekrit", "0123456789abcdef", GH_SEKRIT, "SKILL-BODY-sekrit", "SKILL-PREVIEW-sekrit", "snap-sekrit"}) {
				testing.expectf(t, !strings.contains(text, secret), "%s (%v) leaks %q: %s", sel, scope, secret, text)
			}
			if (scope.web || scope.hub) do for p in ([]string{"secret-path", "ext-secret", "a-secret"}) do testing.expectf(t, !strings.contains(text, p), "%s: no path for a browser or a hub (%s): %s", sel, p, text)
			if strings.contains(text, "secret-path") do hits += 1
		}
	}
	// sometimes: the window's own scope does carry the paths, and attention the confirmation
	testing.expect(t, hits > 0, "the window's scope carries paths")
	cp.atlas.proposals.proposals = uvt_slice([]Atlas_Wire_Proposal{{id = "RETIRED-id", kind = "policy", why = "RETIRED-why"}})
	for scope in ([]Ui_View_Scope{{}, {web = true}, {hub = true}}) {
		at, _ := ui_view_json(&s, "atlas", scope, &cp)
		testing.expectf(t, !strings.contains(at, "RETIRED-"), "%v: retired card in Inbox", scope)
	}
	// a project's label is its folder: a browser or a hub sees its shown name only (never ~/… or /Volumes/…)
	for scope in ([]Ui_View_Scope{{web = true}, {hub = true}}) {
		texts, _ := uvt_all(&s, scope, &cp)
		for sel, text in texts do testing.expectf(t, !strings.contains(text, `"~/`) && !strings.contains(text, `"/Volumes/`), "%s (%v): a label that is a folder: %s", sel, scope, text)
		testing.expectf(t, strings.contains(texts["workspaces"], `"label":"repo"`) && strings.contains(texts["workspaces"], `"label":"acme"`), "the shown names: %s", texts["workspaces"])
	}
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
	// a control plane snapshot as a view send leaves it (its per-part arena holds the gather's copies)
	testing.expect(t, virtual.arena_init_growing(&ui_sup.cp_cache.harnesses.arenas.a[ui_sup.cp_cache.harnesses.arenas.cur]) == nil, "an arena")
	_ = strings.clone("scratch", virtual.arena_allocator(&ui_sup.cp_cache.harnesses.arenas.a[ui_sup.cp_cache.harnesses.arenas.cur]))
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
	for a in ui_sup.cp_cache.harnesses.arenas.a do testing.expect(t, !ui_sup.cp.gathered && a.curr_block == nil && a.total_reserved == 0, "the snapshot and its arenas are freed")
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
		testing.expect_value(t, len(SETTINGS), 71)
		testing.expect_value(t, int(so["count"].(json.Float)), 71)
		for &r, i in SETTINGS {
			it := items[i].(json.Object)
			if r.id == "atlas_learns" {
				testing.expect(t, r.label == "Agent memory" && r.command == "set_atlas_learns" && setting_this_mac_only(&r))
			}
			if r.id == "permission_level" {
				testing.expect(t, r.command == "set_permission_level" && setting_this_mac_only(&r) && it["value"].(json.String) == "balanced")
			}
			testing.expectf(t, it["id"].(json.String) == r.id && it["label"].(json.String) == r.label && it["kind"].(json.String) == enum_wire_name(r.kind) && it["section"].(json.String) == enum_wire_name(r.section),
				"row %d is %s as the registry has it", i, r.id)
			testing.expectf(t, it["this_mac_only"].(json.Boolean) == setting_this_mac_only(&r), "%s: this Mac only", r.id)
		}
		testing.expect_value(t, len(so["sections"].(json.Array)), len(Setting_Section))
		testing.expect_value(t, len(so["looks"].(json.Array)), len(Theme_Id))
		testing.expect_value(t, len(so["harnesses"].(json.Array)), 2)
		for k in ([]string{"machines", "web", "safety", "updates", "shortcuts"}) do testing.expectf(t, k in so, "settings has %s", k)
		safety := so["safety"].(json.Object)
		testing.expect_value(t, safety["permission_level"].(json.String), "balanced")
		testing.expect_value(t, safety["permission_summary"].(json.String), PERMISSION_LEVEL_DESCRIPTIONS[.Balanced])
		testing.expect_value(t, safety["trust_root_note"].(json.String), PERMISSION_TRUST_ROOT_NOTE)
		levels := safety["permission_levels"].(json.Object)
		testing.expect_value(t, levels["strict"].(json.String), PERMISSION_LEVEL_DESCRIPTIONS[.Strict])
		testing.expect_value(t, levels["balanced"].(json.String), PERMISSION_LEVEL_DESCRIPTIONS[.Balanced])
		testing.expect_value(t, levels["free"].(json.String), PERMISSION_LEVEL_DESCRIPTIONS[.Free])
		if !scope.web {
			found_lib_write := false
			for entry in so["confirm_policy"].(json.Array) {
				eo := entry.(json.Object)
				if eo["caller"].(json.String) == "control" && eo["class"].(json.String) == "library_write" {
					found_lib_write = true
					testing.expect_value(t, eo["mode"].(json.String), enum_wire_name(s.settings.confirm[.Control][.Library_Write]))
				}
			}
			testing.expect(t, found_lib_write, "settings confirm_policy exposes library_write")
		}

		tv, terr := json.parse_string(texts["tools"], allocator = context.temp_allocator)
		testing.expect(t, terr == nil, "tools parses")
		to := tv.(json.Object)
		testing.expect(t, "actions" in to, "tools keeps its actions")
		testing.expect_value(t, len(to["kinds"].(json.Array)), len(Cap_Kind))
		cat := to["catalog"].(json.Object)["items"].(json.Array)
		testing.expect_value(t, len(cat), 2)
		assign := cat[0].(json.Object)["assign"].(json.Object)
		testing.expect(t, "all" in assign && "on" in assign && "of" in assign)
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
	for web in ([]bool{false, true}) do for profile in ([]string{"desktop", "compact"}) {
		text, _ := ui_view_json(&s, "client", {web = web, platform = "macos", profile = profile, width = 1024})
		testing.expect(t, strings.contains(text, profile == "desktop" ? `"width_class":"medium"` : `"width_class":"narrow"`))
		testing.expectf(t, strings.contains(text, fmt.tprintf(`"local_window":%t`, !web)), "%s", text)
	}
	// the width classes at their edges (ui_view_width_class: the Lua hosts' rule), and Windows
	for x in ([]struct {width: int, class: string}{{0, "wide"}, {-5, "wide"}, {959, "narrow"}, {960, "medium"}, {1199, "medium"}, {1200, "wide"}}) {
		text, _ := ui_view_json(&s, "client", {platform = "windows", width = x.width})
		testing.expectf(t, strings.contains(text, fmt.tprintf(`"width_class":"%s"`, x.class)) && strings.contains(text, `"platform":"windows"`), "%d: %s", x.width, text)
		testing.expect(t, strings.contains(text, `"local_window":false`), "a Windows window is not this Mac's")
	}
	// a hub's view of another Mac is never this Mac's window, whatever platform it names
	hub, _ := ui_view_json(&s, "client", {hub = true, platform = "macos"})
	testing.expectf(t, strings.contains(hub, `"local_window":false`), "a hub's: %s", hub)
}

// Every look is in Settings' looks with its palette action (ui_palette.odin), and a placeholder
// look (Standard, Deckhand) has the terminal colours of the look it copies until W2-A's palettes.
@(test)
ui_view_looks_and_theme_ids :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	cp := Ui_Control_Plane{}
	for look in Theme_Id {
		state.settings.theme = look
		text, _ := ui_view_json(&state, "settings", {}, &cp)
		name := enum_wire_name(look)
		testing.expectf(t, strings.contains(text, fmt.tprintf(`{{"id":"%s","name":`, name)), "%s is a look: %s", name, text)
		testing.expectf(t, strings.contains(text, fmt.tprintf(`"theme":"deckhand.%s","action":"look_%s","current":true`, name, name)), "%s is current with its action", name)
		found := false
		for a in UI_ACTIONS do if a.id == fmt.tprintf("look_%s", name) {
			cmd, ok := a.make(&Ui_Action_Context{s = &state})
			found = ok && cmd.(Set_Theme).name == look
		}
		testing.expectf(t, found, "look_%s sets %v", name, look)
	}
	for x in ([][2]Theme_Id{{.Standard, .Graphite}, {.Deckhand, .Study06}}) do for light in ([]bool{false, true}) {
		testing.expect(t, term_colors_of(x[0], light)^ == term_colors_of(x[1], light)^, "a placeholder's terminal colours are its source's")
	}
	testing.expect_value(t, enum_wire_name(Theme_Id.Standard), "standard")
	testing.expect_value(t, enum_wire_name(Theme_Id.Deckhand), "deckhand")
}

// Deckhand 2.0 has no in-process core: a saved separate_core false (an opt-out from before) loads
// as the separate core, and the next save leaves the key out (the default); true stays true.
@(test)
persist_separate_core_false_migrates :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	for saved in ([]string{"false", "true"}) {
		_ = tk_reset()
		text := fmt.tprintf(`{{"v":1,"projects":[],"open_sessions":[],"home":{{"pi_session_id":""}},"layout":{{"left_width":0,"right_width":0,"left_open":false,"right_open":false,"panels":[],"collapsed":[]}},"sidebar":{{}},"settings":{{"confirm":{{}},"confirm_close":{{}},"separate_core":%s,"remote_machines":false}}}}`, saved)
		testing.expect_value(t, workspace_restore(text), "")
		testing.expectf(t, state.settings.separate_core, "saved %s: the separate core", saved)
		testing.expectf(t, !strings.contains(workspace_json(), `"separate_core"`), "saved %s: the next save is the default", saved)
		v, _ := ui_view_json(&state, "settings", {}, &Ui_Control_Plane{})
		testing.expect(t, strings.contains(v, `"id":"separate_core"`), "the setting is still listed")
	}
}

// A job's schedule in plain words (uv_schedule_words, the Jobs page's rules): a cron phrase names
// exactly the core's own fire times (cron_parse), an "every" or "at" phrase the core's interval or
// moment (schedule_parse), anything else is the note's text as written. The jobs view carries the
// words and the next run as a local clock time, never an age.
@(test)
ui_view_job_schedule_words :: proc(t: ^testing.T) {
	Fires :: struct {
		minute: bit_set[0 ..< 60;u64],
		hour:   bit_set[0 ..< 24;u32],
		dow:    bit_set[0 ..< 7;u8],
		dom:    int, // 0: every day of the month
	}
	DAYS := [7]string{"Sundays", "Mondays", "Tuesdays", "Wednesdays", "Thursdays", "Fridays", "Saturdays"}
	// what a cron phrase claims (ok false: not a cron phrase)
	meaning :: proc(phrase: string, days_names: [7]string) -> (f: Fires, ok: bool) {
		for m in 0 ..< 60 do f.minute += {m}
		for x in 0 ..< 24 do f.hour += {x}
		f.dow = {0, 1, 2, 3, 4, 5, 6}
		all_hours := f.hour
		num :: proc(s: string) -> int {
			n := 0
			for c in transmute([]u8)s do if c >= '0' && c <= '9' do n = n * 10 + int(c - '0')
			return n
		}
		switch {
		case phrase == "Every minute":
			return f, true
		case strings.has_prefix(phrase, "Every ") && strings.has_suffix(phrase, " minutes"):
			n := num(phrase[6:len(phrase) - 8])
			if n <= 1 || 60 % n != 0 do return
			f.minute = {}
			for m := 0; m < 60; m += n do f.minute += {m}
			return f, true
		case strings.has_prefix(phrase, "Every hour") || strings.has_prefix(phrase, "Every ") && strings.contains(phrase, " hours"):
			rest := phrase[6:]
			n := 1
			if !strings.has_prefix(rest, "hour") {
				sp := strings.index_byte(rest, ' ')
				n = num(rest[:sp])
				rest = rest[sp + 1:]
			}
			if n < 1 || 24 % n != 0 do return
			mm := 0
			if i := strings.index(rest, " at :"); i >= 0 do mm = num(rest[i + 5:])
			f.minute, f.hour = {mm}, {}
			for x := 0; x < 24; x += n do f.hour += {x}
			_ = all_hours
			return f, true
		}
		at := strings.last_index(phrase, " at ")
		if at < 0 || len(phrase) - at - 4 != 5 || phrase[at + 6] != ':' do return
		f.minute, f.hour = {num(phrase[at + 7:])}, {num(phrase[at + 4:at + 6])}
		days := phrase[:at]
		switch {
		case days == "Daily":
		case days == "Weekdays": f.dow = {1, 2, 3, 4, 5}
		case days == "Weekends": f.dow = {0, 6}
		case strings.has_prefix(days, "Monthly on day "): f.dom = num(days[15:])
		case:
			f.dow = {}
			list, _ := strings.replace_all(days, " and ", ", ", context.temp_allocator)
			for d in strings.split(list, ", ", context.temp_allocator) {
				found := false
				for name, i in days_names do if name == d {f.dow += {i}; found = true}
				if !found do return
			}
		}
		return f, true
	}
	cases := make([dynamic]string, context.temp_allocator)
	for n in 0 ..= 90 do append(&cases, fmt.tprintf("*/%d * * * *", n))
	for n in 0 ..= 30 do append(&cases, fmt.tprintf("0 */%d * * *", n), fmt.tprintf("15 */%d * * *", n))
	for m in ([]int{0, 5, 30, 59, 60}) do for x in ([]int{0, 9, 23, 24}) do append(&cases, fmt.tprintf("%d %d * * *", m, x))
	for d in 0 ..= 8 do append(&cases, fmt.tprintf("30 8 * * %d", d))
	append(&cases, "0 9 * * 1-5", "0 9 * * 0,6", "0 9 * * 6,0", "0 9 * * 6-7", "0 9 * * 0-6", "0 9 * * 1,4", "0 9 * * 0,7",
		"0 9 * * 5-7", "0 9 * * 1-5/2", "0 9 * * 1,3,5", "0 9 1 * *", "0 9 31 * *", "0 9 1 * 1", "0 9 * 1 *", "* * * * *",
		"15 * * * *", "*/15 9 * * *", "0 9-17 * * *", "00 09 * * *", "  0 9 * * *  ", "0 9 * * mon", "0 9 32 * *", "*/00 * * * *", "0 */00 * * *",
		"0 9 * * 1,,2", "0 9 * * 3-1", "0 9 * * 1-2-3")
	phrased, raw := 0, 0
	for expr in cases {
		words := uv_schedule_words(expr)
		f, ok := meaning(words, DAYS)
		if !ok {
			testing.expectf(t, words == strings.trim_space(expr), "%q: %q is neither a schedule's meaning nor the text as written", expr, words)
			raw += 1
			continue
		}
		phrased += 1
		c, cerr := cron_parse(strings.trim_space(expr))
		if !testing.expectf(t, cerr == "", "%q reads %q, but the core refuses it: %s", expr, words, cerr) do continue
		all_months := true
		for mo in 1 ..= 12 do if mo not_in c.month do all_months = false
		days_ok := f.dom == 0 ? c.dom_any && c.dow == f.dow : !c.dom_any && c.dow_any && card(c.dom) == 1 && f.dom in c.dom
		testing.expectf(t, c.minute == f.minute && c.hour == f.hour && days_ok && all_months, "%q reads %q: minutes %v hours %v (core %v %v), days %v dom %d", expr, words, f.minute, f.hour, c.minute, c.hour, f.dow, f.dom)
	}
	testing.expectf(t, phrased > 40 && raw > 40, "sometimes both: phrased %d, raw %d", phrased, raw)
	// every N, at, manual, and the exact words (the Lua page's own examples)
	for x in ([][2]string{{"every 6h", "Every 6 hours"}, {"every 1h", "Every hour"}, {"every 30m", "Every 30 minutes"}, {"every 90m", "Every 90 minutes"},
		{"every 1d", "Every day"}, {"every 2d", "Every 2 days"}, {"every 90s", "every 90s"}, {"every 0h", "every 0h"}, {"manual", "Manual"}, {"", ""},
		{"at 2026-12-20 09:00", "Once, Dec 20, 2026 at 09:00"}, {"at 2028-02-29 23:59", "Once, Feb 29, 2028 at 23:59"},
		{"at 2026-02-29 09:00", "at 2026-02-29 09:00"}, {"at 2026-13-01 09:00", "at 2026-13-01 09:00"}, {"at 2026-12-20 24:00", "at 2026-12-20 24:00"},
		{"daily 09:00", "daily 09:00"}, {"weekly", "weekly"}, {"0 9 * * 1-5", "Weekdays at 09:00"}, {"0 9 * * 0,6", "Weekends at 09:00"},
		{"30 8 * * 1,3,5", "Mondays, Wednesdays and Fridays at 08:30"}, {"0 9 * * 0", "Sundays at 09:00"}, {"5 */6 * * *", "Every 6 hours at :05"},
		{"0 9 1 * *", "Monthly on day 1 at 09:00"}, {"45 * * * *", "Every hour at :45"}, {"0 9 * * 0-7", "Daily at 09:00"}}) {
		words := uv_schedule_words(x[0])
		testing.expectf(t, words == x[1], "%q reads %q, want %q", x[0], words, x[1])
		sc, err := schedule_parse(x[0])
		if strings.has_prefix(words, "Once, ") do testing.expectf(t, err == "" && sc.kind == .At, "%q: the core reads a moment (%s)", x[0], err)
	}
	// the jobs view carries them
	s := uvt_state()
	s.jobs = make([dynamic]Job_Row, context.temp_allocator)
	append(&s.jobs, Job_Row{id = "j", name = "J", schedule = "0 9 * * 1-5", enabled = true, next_due = 1_800_000_000})
	append(&s.jobs, Job_Row{id = "k", name = "K", schedule = "manual"})
	text, _ := ui_view_json(&s, "jobs", {}, &Ui_Control_Plane{})
	c, _ := unix_to_local(1_800_000_000)
	MONTHS := [12]string{"Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"}
	want := fmt.tprintf(`"schedule_text":"Weekdays at 09:00","next_text":"%s %d, %02d:%02d"`, MONTHS[c.month - 1], c.day, c.hour, c.minute)
	testing.expectf(t, strings.contains(text, want), "%s in %s", want, text)
	testing.expectf(t, strings.contains(text, `"schedule_text":"Manual","enabled"`), "no next run, no next_text: %s", text)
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
		Rescan{}, Catalog_Set_Activation{}, Catalog_Set_Policy{}, Grant_Pause{},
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
	s.selected_project = 2
	p4, _ := ui_control_plane_focus(&s)
	testing.expect_value(t, p4, u64(2))
}

@(test)
ui_view_queued_answers :: proc(t: ^testing.T) {
	s := uvt_state()
	q := &s.open_sessions[0].tabs[0].action_items[0]
	q.status = .Answered_Pending
	for text in ([]string{"plain", "See /Users/someone/secret-path/repo/PLAN.md", "API_KEY=abcdef1234567890xyz"}) {
		q.answer_text = text
		for paths in ([]bool{false, true}) {
			b := strings.builder_make(context.temp_allocator)
			ui_queued_answers(&b, &s, paths)
			got := strings.to_string(b)
			changed := !paths && text != "plain"
			testing.expect_value(t, strings.contains(got, `"redacted":true`), changed)
			testing.expect_value(t, strings.contains(got, text), !changed)
			testing.expect(t, strings.contains(got, `"100:q1:2"`))
		}
	}
}

// The Desk's fields (W09 D01–D05): the Bridge's pins, recency, needs-you marks and machine
// headers; the tab strip's harness, dirty dot, preview and permission mode; the Inspector's
// questions and Crew rows; the IDE's documents and checkouts by name; usage bars; who holds the
// view. A browser or a hub gets them all without a path: every text by its last part, never a
// row's worktree folder, a machine's ssh target or an account's folder.
@(test)
ui_view_w09_desk_fields :: proc(t: ^testing.T) {
	s := uvt_state()
	s.open_sessions[0].tabs[0].prog.msg = "Reviewed /Users/someone/secret-path/repo/PLAN.md"
	s.open_sessions[0].tabs[3].prog.msg = "API_KEY=abcdef1234567890xyz"
	s.machines[0].hub_add_project, s.machines[0].update = true, .Button
	s.sidebar.filter, s.sidebar.only_waiting, s.sidebar.only_pinned = "local filter", true, true
	s.sidebar.sort[.Chats] = .Name
	s.open_sessions[0].pi_session_id = "pi-10"
	s.sidebar.pinned_sessions = make([dynamic]string, context.temp_allocator)
	append(&s.sidebar.pinned_sessions, "old", "pi-10")
	for scope in ([]Ui_View_Scope{{}, {web = true}, {hub = true}}) {
		texts, _ := uvt_all(&s, scope)
		for want in ([]string{fmt.tprintf(`"action_item_answer":%v`, !scope.hub), `"mod_check":true`, `"restart_without_mods":true`, fmt.tprintf(`"panel.action":%v`, !scope.hub), fmt.tprintf(`"set_atlas_learns":%v`, !scope.web && !scope.hub)}) {
			testing.expectf(t, strings.contains(texts["status"], want), "settings capability: %s", want)
		}
		if scope.web {
			for want in ([]string{`"host_name":`, `"proposal_approve":false`, `"set_home_dir":false`, `"job_save":false`}) {
				testing.expectf(t, strings.contains(texts["status"], want), "web caller capability: %s", want)
			}
		}
		// The attached browser owns its sidebar; a hub still has no local filters.
		testing.expect_value(t, strings.contains(texts["sessions"], `"filter":"local filter"`), !scope.hub)
		testing.expect_value(t, strings.contains(texts["sessions"], `"only_waiting":true`), !scope.hub)
		want := [?][2]string{
			{"sessions", `"chat_sort":"name"`}, {"sessions", `"pin_index":1`}, {"workspaces", `"pin_index":0`}, {"sessions", `"pi_rename":true`},
			{"workspaces", `"pinned":true`}, {"workspaces", `"machines":[{"no":2,"name":"buildbox","status":"online","os":"linux","hub_add_project":true,"action":`},
			{"settings", `"update":"button"`},
			{"sessions", `"waiting":true`}, {"sessions", `"question":true`}, {"sessions", `"working":true`}, {"sessions", `"shown_at":0`},
			{"tabs", `"harness":"codex"`}, {"tabs", `"permission_mode":"plan"`}, {"tabs", `"model":"gpt-5"`},
			{"tabs", `"preview":true,"source":false,"loading":false,"doc":4,"dirty":true`},
			{"agents", `"last_message":"Reviewed `}, {"agents", `"model":"anthropic/opus"`}, {"agents", `"action_items":[{"id":"q1","rev":2,"title":"Ship it?"`},
			{"agents", `"free_text":true`}, {"agents", `"panels":[{"id":"subagents","title":"Crew","rows":[{"id":"w1"`},
			{"agents", `"actions":[{"id":"stop","label":"Stop","asks":true,"prompt":""},`},
			{"docs", `"name":"main.odin"`}, {"docs", `"open":[{"id":4,"name":"main.odin","dirty":true`},
			{"files", `"checkout_names":["repo-wt"]`}, {"files", `"left_tab":`},
			{"usage", `"bars":[{"name":"","known":true,"used":42,"window_mins":300,"resets_at":1800000000,"label":"5h"},{"name":"opus","known":false,"used":0`},
			{"notifications", `"web":{"listening":false,"devices":0,"viewer":"","push":"per_browser"}`},
			{"attention", `"questions":1,"errors":0`}, {"status", `"machine":0`},
		}
		for w in want do testing.expectf(t, strings.contains(texts[w[0]], w[1]), "%s (%v) has %s: %s", w[0], scope, w[1], texts[w[0]])
		for sel, text in texts {
			for leak in ([]string{"worktree_cwd", "/wt\""}) do testing.expectf(t, !strings.contains(text, leak), "%s (%v) leaks %q", sel, scope, leak)
			if scope.web || scope.hub do for leak in ([]string{"someone@", `"target"`, ".codex\""}) do testing.expectf(t, !strings.contains(text, leak), "%s (%v) leaks %q", sel, scope, leak)
			if sel != "settings" do testing.expectf(t, !strings.contains(text, "someone@"), "%s (%v): no machine's ssh target", sel, scope)
		}
		// a row's details (docs/PROTOCOL.md §5): every client (their secrets were masked as they
		// arrived: panel_row_details_secrets_masked_at_ingest)
		for w in ([]string{`"clickable":true`, `"cost":"$0.42"`, `"exit_code":1`, `"skills":["tdd"]`, `"tokens_in":120000`, `"tokens_out":9000`, `"context_tokens":84000`, `"context_limit":200000`, `"thinking":"high"`}) {
			testing.expectf(t, strings.contains(texts["agents"], w), "agents (%v) has %s", scope, w)
		}
		testing.expectf(t, !strings.contains(texts["agents"], "tokens_cache"), "agents (%v): an unreported count left out", scope)
		// a start time in this Mac's zone is for this Mac's window; another device has the raw time
		testing.expectf(t, strings.contains(texts["agents"], `"started_ms":1800000000000`), "agents (%v): its start", scope)
		testing.expectf(t, strings.contains(texts["agents"], `"started_at":`) == !(scope.web || scope.hub), "agents (%v): this Mac's clock time only in its window", scope)
		if scope.web || scope.hub {
			testing.expect(t, !strings.contains(texts["agents"], "secret-path") && strings.contains(texts["agents"], `"last_message":"Reviewed PLAN.md"`))
			testing.expect(t, !strings.contains(texts["agents"], "abcdef1234567890xyz") && strings.contains(texts["agents"], `"last_message":"API_KEY=[REDACTED]"`))
			for w in ([]string{`"task":"Fix a.go\nthen test"`, `"cwd":"repo"`, `"output":"wrote out.txt\n`}) do testing.expectf(t, strings.contains(texts["agents"], w), "agents (%v): details by their last part: %s", scope, w)
		} else {
			testing.expect(t, strings.contains(texts["agents"], `"cwd":"/Users/someone/secret-path/repo"`) && strings.contains(texts["agents"], `"task":"Fix /Users/someone/secret-path/repo/a.go\nthen test"`), "this Mac's window sees them as they are")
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
		testing.expectf(t, strings.contains(text, `"layout":{"split":50,"dir":"right","per_mille":500,"per_100k":50000,"a":{"pane":1},"b":{"split":51,"dir":"down","per_mille":300,"per_100k":30000,"a":{"pane":2},"b":{"pane":3}}}`), "the tree (%v): %s", scope, text)
		testing.expectf(t, strings.contains(text, `"active_kind":"pi","panes":[{"id":1,"active":100,"kind":"pi","slot":0,"right":3},{"id":2,"active":101,"kind":"shell","slot":1,"left":1,"down":3},{"id":3,"active":102,"kind":"editor","slot":2,"left":1,"up":2}]`), "each pane's tab kind: %s", text)
		_, err := json.parse_string(text, allocator = context.temp_allocator)
		testing.expect(t, err == nil, "JSON")
	}
}

// W11: Atlas (D10, the Ship's Log) and Jobs (D11). Additive (the fields that were there still
// are); the Inbox acts on customization requests; the ledger's changes with their undo; a job's
// owner project, limits, run going now; its folders for this Mac's window only.
@(test)
ui_view_atlas_and_jobs :: proc(t: ^testing.T) {
	s := uvt_state()
	uvt_jobs(&s)
	s.open_sessions[0].home = true
	cp := uvt_cp()
	obj :: proc(v: json.Value, key: string) -> json.Object {return v.(json.Object)[key].(json.Object)}
	arr :: proc(v: json.Value, key: string) -> json.Array {return v.(json.Object)[key].(json.Array)}
	str :: proc(v: json.Value, key: string) -> string {return string(v.(json.Object)[key].(json.String))}
	num :: proc(v: json.Value, key: string) -> int {return int(v.(json.Object)[key].(json.Float))}
	flag :: proc(v: json.Value, key: string) -> bool {return bool(v.(json.Object)[key].(json.Boolean))}
	for scope in ([]Ui_View_Scope{{}, {web = true}, {hub = true}}) {
		local := scope == (Ui_View_Scope{})
		at, _ := ui_view_json(&s, "atlas", scope, &cp)
		av, err := json.parse_string(at, allocator = context.temp_allocator)
		testing.expectf(t, err == nil, "atlas parses: %s", at)
		if err != nil do continue
		for k in ([]string{"pending", "memory_indexing", "unread", "open"}) do testing.expectf(t, k in av.(json.Object), "atlas keeps %s", k)
		testing.expect_value(t, num(av, "tab"), 100)
		testing.expect_value(t, num(av, "session"), 10)
		inbox := arr(obj(av, "inbox"), "items")
		testing.expect_value(t, len(inbox), 2)
		testing.expect(t, str(inbox[1], "custom") == "set_theme", "a customization's command type")
		lg := obj(av, "log")
		items := arr(lg, "items")
		testing.expect(t, len(items) == 2 && num(items[0], "change_id") == 41 && flag(items[0], "undoable") && !flag(items[1], "undoable"), "the Ship's Log: changes newest first, with their undo")
		testing.expect(t, str(items[0], "actor") == "atlas", "with their actor")
		ad := arr(lg, "adoptions")
		testing.expect(t, len(ad) == 1 && str(ad[0], "name") == "review" && ("source" in ad[0].(json.Object)) == local, "an adoption, its folders for this Mac only")
		mods := arr(obj(av, "mods"), "items")
		testing.expect(t, len(mods) == 1 && str(mods[0], "status") == "pending_approval" && str(mods[0], "hash") == "abc123", "a pending mod with the hash its approve names")
		mem := obj(av, "memory")
		testing.expect(t, len(arr(mem, "recent")) == 1 && str(arr(mem, "recent")[0], "file") == (local ? "memory/USER.md" : "USER.md"), "a memory note")
		for k in ([]string{"prompt_recall", "fts_retention_days", "atlas_learns"}) do testing.expectf(t, k in mem, "memory has %s", k)

		jt, _ := ui_view_json(&s, "jobs", scope, &cp)
		jv, jerr := json.parse_string(jt, allocator = context.temp_allocator)
		testing.expectf(t, jerr == nil, "jobs parses: %s", jt)
		if jerr != nil do continue
		testing.expect(t, flag(jv, "paused"), "the kill switch")
		for k in ([]string{"unread", "limit_reached", "other_machines", "limits"}) do testing.expectf(t, k in jv.(json.Object), "jobs has %s", k)
		testing.expect(t, "workspaces" not_in jv.(json.Object), "job owners use the desk's single workspaces list")
		job := arr(jv, "items")[0]
		testing.expect(t, str(job, "id") == "nightly" && str(job, "schedule") == "daily 09:00" && flag(job, "enabled"), "the job's row as it was")
		testing.expect(t, num(job, "owner_project") == 1 && str(job, "owner_kind") == "project" && str(job, "owner") == (local ? "~/secret-path/repo" : "repo"), "its owner (a label that is a folder: its name for a browser)")
		testing.expect(t, num(job, "timeout") == 600 && str(job, "model") == "anthropic/x" && str(job, "harness") == "pi", "its note")
		testing.expect_value(t, str(job, "prompt"), local ? "Check /Users/someone/secret-path/repo" : "Check repo")
		testing.expect(t, "run_dir" not_in job.(json.Object), "never a run folder, in any scope")
		testing.expect_value(t, "folder" in job.(json.Object), local)
		testing.expect_value(t, len(arr(job, "history")), 1)
		runs := arr(jv, "runs")
		testing.expect(t, len(runs) == 1 && str(runs[0], "job_id") == "nightly" && num(runs[0], "duration") == 30, "the run going now")
		testing.expect_value(t, str(runs[0], "log_tail"), local ? "ran in /Users/someone/secret-path/repo" : "ran in repo")
		wt, _ := ui_view_json(&s, "workspaces", scope, &cp)
		wv, _ := json.parse_string(wt, allocator = context.temp_allocator)
		ws := arr(wv, "items")
		testing.expectf(t, len(ws) == 2 && num(ws[0], "id") == 1 && str(ws[0], "label") == "repo" && str(ws[1], "label") == "acme", "the workspaces a job may belong to, by their shown names: %v", ws)
	}
	// A replica from an older core has no definition. Never infer permissions
	// or notification settings from zero-initialized enums.
	s.jobs[0] = Job_Row{id = "older"}
	legacy, _ := ui_view_json(&s, "jobs", {})
	for key in ([]string{"model", "access", "notify"}) do testing.expect_value(t, json_path(legacy, fmt.tprintf("items.0.%s", key)), "<missing>")
	// nil: the same keys, the lists empty
	at, _ := ui_view_json(&s, "atlas", {web = true})
	testing.expect(t, strings.contains(at, `"inbox":{"error":"","count":0,"items":[]}`) && strings.contains(at, `"gathered":false`), "no snapshot: empty lists")
}

// Approving an Inbox card is the Inbox's Undo (its ledger change; a fix brief has none); every
// Atlas and job command the views read moves the revision, and each command bumps ONLY its own
// control-plane part(s).
@(test)
ui_control_plane_atlas_jobs_rev :: proc(t: ^testing.T) {
	saved, saved_undo, saved_parts := ui_control_plane_rev, ui_control_plane_undo, ui_control_plane_part_rev
	defer {
		ui_control_plane_part_rev = saved_parts
		ui_control_plane_rev = saved
		ui_control_plane_undo = saved_undo
	}
	moving := [?]Command{
		Proposal_Approve{id = "p"}, Proposal_Dismiss{id = "p"},
		Ledger_Undo{}, Remember{}, Memory_Rebuild{}, Job_Run_Now{}, Job_Stop{}, Jobs_Pause{}, Jobs_Resume{}, Job_Set_Enabled{},
		Job_Delete{}, Job_Owner_Reassign{}, Job_Save{}, Job_Create{},
	}
	for c in moving {
		before := ui_control_plane_rev
		ui_control_plane_note(c, {ok = true})
		testing.expectf(t, ui_control_plane_rev == before + 1, "%v moves the revision", c)
	}
	// the master switch changes every mod's status: Atlas_Mods is read again at once
	mods_rev := ui_control_plane_part_rev[.Atlas_Mods]
	ui_control_plane_note(Set_Mods_Enabled{on = true}, {ok = true})
	testing.expect_value(t, ui_control_plane_part_rev[.Atlas_Mods], mods_rev + 1)
	ui_control_plane_note(Proposal_Approve{id = "p"}, {ok = true, data = `{"approved":true,"id":"p","kind":"customization","detail":"{\"change_id\":77}"}`})
	testing.expect(t, ui_control_plane_undo.change_id == 77 && ui_control_plane_undo.area == "atlas", "the approved change is the Inbox's undo")
	// a fix brief approved after it changes nothing: no Undo (never 77's, which it did not do)
	ui_control_plane_note(Proposal_Approve{id = "q"}, {ok = true, data = `{"approved":true,"id":"q","kind":"customization"}`})
	testing.expect(t, ui_control_plane_undo == {}, "a fix brief clears the Inbox's undo")
	// another area's Undo (Tools, Templates) is not the Inbox's to clear
	ui_control_plane_undo = {12, 0, "tools"}
	ui_control_plane_note(Proposal_Approve{id = "q"}, {ok = true, data = `{"approved":true,"id":"q","kind":"customization"}`})
	testing.expect(t, ui_control_plane_undo.change_id == 12 && ui_control_plane_undo.area == "tools", "the Tools' undo stays")
	// Each command bumps ONLY the exact control-plane part(s) it affects (never unrelated parts)
	// and pokes the file snapshot once when parts != {}.
	parts := [?]struct {
		cmd:   Command,
		parts: Ui_Cp_Parts,
	}{
		{Proposal_Dismiss{id = "p"}, {.Atlas_Proposals}},
		{Memory_Rebuild{}, {.Atlas_Memory}},
		{Job_Run_Now{}, {}},
		{Job_Owner_Reassign{}, {}},
		{Catalog_Set_Activation{}, {.Catalog}},
		{Catalog_Set_Policy{}, {.Catalog}},
		{Grant_Pause{}, {.Grants}},
		{Ledger_Undo{}, UI_CP_ALL_PARTS},
		{Mod_Approve{id = "m"}, {.Catalog, .Settings_Overlays, .Atlas_Mods, .Atlas_Proposals}},
		{Proposal_Approve{id = "p"}, UI_CP_ALL_PARTS},
		{Instructions_Set{}, {.Instructions}},
		{Set_Harness_Flags{}, {.Harnesses}},
		{Set_Harness_Model{}, {.Harnesses}},
		{Set_Project_Harness{}, {.Harnesses}},
		{Reset_Project_Harnesses{}, {.Harnesses}},
		{Mod_Check{}, {.Atlas_Mods}},
		{Skill_Write{}, {.Catalog, .Settings_Skills, .Atlas_Proposals}},
		{Subagent_Profile_Set{}, {.Catalog, .Settings_Profiles, .Atlas_Proposals}},
		{Harness_Overlay_Set{}, {.Harnesses, .Settings_Overlays, .Atlas_Proposals}},
	}
	before_query := ui_control_plane_rev
	ui_control_plane_note(Mod_Check{}, {ok = true}, .Control)
	testing.expect(t, ui_control_plane_rev == before_query, "a background drift query never re-reads the control plane")
	for c in parts {
		before, revs, moved := ui_control_plane_rev, ui_control_plane_part_rev, fsnap_moved()
		ui_control_plane_note(c.cmd, {ok = true})
		testing.expectf(t, ui_control_plane_rev == before + 1, "%v moves the revision once", c.cmd)
		for p in Ui_Cp_Part do testing.expectf(t, ui_control_plane_part_rev[p] == revs[p] + (p in c.parts ? 1 : 0), "%v: %v's part", c.cmd, p)
		testing.expectf(t, fsnap_moved() == moved + (c.parts != {} ? 1 : 0), "%v: a part's bump pokes the snapshot", c.cmd)
	}
}

@(private = "file")
uvt_cp_mark_all_fresh :: proc(c: ^Ui_Cp_Cache, k: Ui_Cp_Keys) {
	c.harnesses.valid, c.harnesses.key, c.harnesses.gen = true, k.harnesses, 1
	c.catalog.valid, c.catalog.key, c.catalog.gen = true, k.catalog, 1
	c.instructions.valid, c.instructions.key, c.instructions.gen = true, k.instructions, 1
	c.grants.valid, c.grants.key, c.grants.gen = true, k.grants, 1
	c.settings_models.valid, c.settings_models.key, c.settings_models.gen = true, k.settings_models, 1
	c.settings_skills.valid, c.settings_skills.key, c.settings_skills.gen = true, k.settings_skills, 1
	c.settings_profiles.valid, c.settings_profiles.key, c.settings_profiles.gen = true, k.settings_profiles, 1
	c.settings_overlays.valid, c.settings_overlays.key, c.settings_overlays.gen = true, k.settings_overlays, 1
	c.settings_plugins.valid, c.settings_plugins.key, c.settings_plugins.gen = true, k.settings_plugins, 1
	c.atlas_ledger.valid, c.atlas_ledger.key, c.atlas_ledger.gen = true, k.atlas_ledger, 1
	c.atlas_mods.valid, c.atlas_mods.key, c.atlas_mods.gen = true, k.atlas_mods, 1
	c.atlas_proposals.valid, c.atlas_proposals.key, c.atlas_proposals.gen = true, k.atlas_proposals, 1
	c.atlas_memory.valid, c.atlas_memory.key, c.atlas_memory.gen = true, k.atlas_memory, 1
}

// Per-part staleness contract:
// - sometimes (own input moves -> stale): moving each part's own rev, input, fsnap, or shared
//   dependency invalidates THAT part.
// - always (unrelated input moves -> fresh): moving an unrelated part's input keeps every other
//   part fresh with zero spurious invalidations.
@(test)
ui_supervisor_cp_reads_atlas_when_it_moved :: proc(t: ^testing.T) {
	saved := ui_sup
	saved_rev := ui_control_plane_rev
	saved_parts := ui_control_plane_part_rev
	saved_sg := settings_gen
	defer {
		ui_sup = saved
		ui_control_plane_rev = saved_rev
		ui_control_plane_part_rev = saved_parts
		settings_gen = saved_sg
	}
	ui_sup = {}
	k := ui_cp_keys(1, "pi", false)
	// Cold cache: every non-settings part stale (and every part stale when wants_settings = true).
	testing.expect_value(t, ui_supervisor_cp_stale(k, wants_settings = false), UI_CP_ALL_PARTS - UI_CP_SETTINGS_PARTS)
	testing.expect_value(t, ui_supervisor_cp_stale(k, wants_settings = true), UI_CP_ALL_PARTS)

	uvt_cp_mark_all_fresh(&ui_sup.cp_cache, k)
	testing.expect_value(t, ui_supervisor_cp_stale(k, wants_settings = true), Ui_Cp_Parts{})

	// 1. Per-part command bump: ONLY the bumped part becomes stale; all other 12 stay fresh.
	for p in Ui_Cp_Part {
		uvt_cp_mark_all_fresh(&ui_sup.cp_cache, ui_cp_keys(1, "pi", false))
		ui_control_plane_bump({p})
		stale := ui_supervisor_cp_stale(ui_cp_keys(1, "pi", false), wants_settings = true)
		testing.expectf(t, stale == {p}, "bump %v: want only {%v}, got %v", p, p, stale)
	}

	// 2. Per-part in-memory input move: ONLY the targeted part becomes stale; all other 12 stay fresh.
	for p in Ui_Cp_Part {
		uvt_cp_mark_all_fresh(&ui_sup.cp_cache, ui_cp_keys(1, "pi", false))
		ui_control_plane_input_moved({p})
		stale := ui_supervisor_cp_stale(ui_cp_keys(1, "pi", false), wants_settings = true)
		testing.expectf(t, stale == {p}, "input_moved %v: want only {%v}, got %v", p, p, stale)
	}

	// 3. Job bump ({}): ZERO parts stale.
	uvt_cp_mark_all_fresh(&ui_sup.cp_cache, ui_cp_keys(1, "pi", false))
	ui_control_plane_bump({})
	testing.expect_value(t, ui_supervisor_cp_stale(ui_cp_keys(1, "pi", false), wants_settings = true), Ui_Cp_Parts{})

	// 4. Ledger generation alone: ONLY Atlas_Ledger stale.
	k = ui_cp_keys(1, "pi", false)
	uvt_cp_mark_all_fresh(&ui_sup.cp_cache, k)
	k_ledger := k
	k_ledger.atlas_ledger.ledger += 1
	testing.expect_value(t, ui_supervisor_cp_stale(k_ledger, wants_settings = true), Ui_Cp_Parts{.Atlas_Ledger})

	// 5. Mods flags alone: ONLY Atlas_Mods stale.
	k_mods := k
	k_mods.atlas_mods.mods_flags += 1
	testing.expect_value(t, ui_supervisor_cp_stale(k_mods, wants_settings = true), Ui_Cp_Parts{.Atlas_Mods})

	// 6. settings_gen alone: ONLY Harnesses and Settings_Plugins stale.
	uvt_cp_mark_all_fresh(&ui_sup.cp_cache, ui_cp_keys(1, "pi", false))
	settings_gen += 1
	testing.expect_value(t, ui_supervisor_cp_stale(ui_cp_keys(1, "pi", false), wants_settings = true), Ui_Cp_Parts{.Harnesses, .Settings_Plugins})

	// 7. Harness switch on same project: ONLY Catalog stale (Harnesses, Instructions, Grants, Settings, Atlas all fresh).
	uvt_cp_mark_all_fresh(&ui_sup.cp_cache, ui_cp_keys(1, "pi", false))
	testing.expect_value(t, ui_supervisor_cp_stale(ui_cp_keys(1, "claude", false), wants_settings = true), Ui_Cp_Parts{.Catalog})

	// 8. Assignments toggle: ONLY Catalog stale.
	testing.expect_value(t, ui_supervisor_cp_stale(ui_cp_keys(1, "pi", true), wants_settings = true), Ui_Cp_Parts{.Catalog})

	// 9. Project switch: ONLY Harnesses, Catalog, Instructions, Settings_Skills stale (Grants, Atlas, other Settings fresh).
	testing.expect_value(t, ui_supervisor_cp_stale(ui_cp_keys(2, "pi", false), wants_settings = true), Ui_Cp_Parts{.Harnesses, .Catalog, .Instructions, .Settings_Skills})

	// 10. Project added: ONLY project-reading parts stale (Grants, Atlas, Settings_{Models,Overlays,Plugins} stay fresh).
	saved_projects := state.projects
	defer state.projects = saved_projects
	state.projects = make([dynamic]Project, context.temp_allocator)
	append(&state.projects, ..saved_projects[:])
	append(&state.projects, Project{id = 777, cwd = "/a/new/project"})
	testing.expect_value(t, ui_supervisor_cp_stale(ui_cp_keys(1, "pi", false), wants_settings = true), Ui_Cp_Parts{.Harnesses, .Catalog, .Instructions, .Settings_Skills, .Settings_Profiles})
}

// Heavy Settings / Tool Library disk inventory (models, skills, profiles, overlays, plugins) stays
// off while no view shows it, gathers on demand when Settings or Tools is opened, and refreshes
// ONLY the specific sub-part(s) whose own inputs moved (also while closed).
@(test)
ui_supervisor_settings_gathers_on_demand :: proc(t: ^testing.T) {
	saved := ui_sup
	saved_focus, saved_tab := state.focus_widget, state.layout.left_tab
	saved_rev, saved_parts, saved_sg := ui_control_plane_rev, ui_control_plane_part_rev, settings_gen
	defer {
		ui_sup = saved
		state.focus_widget, state.layout.left_tab = saved_focus, saved_tab
		ui_control_plane_rev, ui_control_plane_part_rev, settings_gen = saved_rev, saved_parts, saved_sg
	}
	ui_sup = {}
	k := ui_cp_keys(1, "pi", false)
	state.focus_widget = ""
	state.layout.left_tab = .Sessions
	saved_home := state.home_open
	defer state.home_open = saved_home
	state.home_open = false
	testing.expect_value(t, ui_supervisor_settings_stale(k), Ui_Cp_Parts{})
	// Both the Home tab and the menu deep link need the badge, not the whole library.
	inbox := Ui_Cp_Parts{.Settings_Skills, .Settings_Overlays}
	for focus in ([]string{"atlas", "atlas:inbox"}) {
		state.focus_widget = focus
		testing.expect_value(t, ui_supervisor_settings_stale(k), inbox)
	}
	state.focus_widget, state.home_open = "", true
	testing.expect_value(t, ui_supervisor_settings_stale(k), inbox)
	state.layout.left_tab = .Files // Home behind a different canvas
	testing.expect_value(t, ui_supervisor_settings_stale(k), Ui_Cp_Parts{})
	state.home_open, state.layout.left_tab = false, .Sessions
	// Compact home renders Unified Inbox on cold start without opening Settings or full Atlas.
	ui_sup.compact_subscribers[strings.clone("w-compact")] = true
	defer {
		for ck in ui_sup.compact_subscribers do delete(ck)
		delete(ui_sup.compact_subscribers)
	}
	testing.expect_value(t, ui_supervisor_settings_stale(k), inbox)
	state.layout.left_tab = .Files
	testing.expect_value(t, ui_supervisor_settings_stale(k), Ui_Cp_Parts{})
	state.layout.left_tab = .Sessions
	if ck, had := delete_key(&ui_sup.compact_subscribers, "w-compact"); had do delete(ck)
	testing.expect_value(t, ui_supervisor_settings_stale(k), Ui_Cp_Parts{})
	for widget in ([]string{"settings:skills", "settings:overlays", "settings:safety", "settings_mods"}) {
		testing.expect(t, is_widget(widget) && settings_focus(widget), widget)
	}
	state.focus_widget = "settings"
	testing.expect_value(t, ui_supervisor_settings_stale(k), UI_CP_SETTINGS_PARTS)
	uvt_cp_mark_all_fresh(&ui_sup.cp_cache, k)
	testing.expect_value(t, ui_supervisor_settings_stale(k), Ui_Cp_Parts{})
	// Project switch refreshes ONLY Settings_Skills (models/profiles/overlays/plugins are project-independent).
	testing.expect_value(t, ui_supervisor_settings_stale(ui_cp_keys(2, "pi", false)), Ui_Cp_Parts{.Settings_Skills})
	state.focus_widget = "" // closed
	ui_control_plane_bump({.Catalog, .Settings_Skills, .Atlas_Proposals}) // an agent's Skill_Write while closed
	state.focus_widget = "settings" // reopened
	testing.expect_value(t, ui_supervisor_settings_stale(ui_cp_keys(1, "pi", false)), Ui_Cp_Parts{.Settings_Skills})
	uvt_cp_mark_all_fresh(&ui_sup.cp_cache, ui_cp_keys(1, "pi", false))
	settings_gen += 1 // Claude Code's lists / accounts moved: ONLY Settings_Plugins stale
	testing.expect_value(t, ui_supervisor_settings_stale(ui_cp_keys(1, "pi", false)), Ui_Cp_Parts{.Settings_Plugins})
	uvt_cp_mark_all_fresh(&ui_sup.cp_cache, ui_cp_keys(1, "pi", false))
	state.focus_widget = ""
	state.layout.left_tab = .Tools
	ui_sup.cp_cache.settings_skills.valid = false
	testing.expect_value(t, ui_supervisor_settings_stale(ui_cp_keys(1, "pi", false)), Ui_Cp_Parts{.Settings_Skills})
	state.layout.left_tab = .Project_Settings
	testing.expect_value(t, ui_supervisor_settings_stale(ui_cp_keys(1, "pi", false)), Ui_Cp_Parts{.Settings_Skills})
}

// A new proposal or a finished memory sync (atlas_live_state_sync, every tick) moves ONLY the
// corresponding Atlas sub-part, never unrelated parts; nothing new moves nothing.
@(test)
atlas_live_state_sync_moves_the_inbox :: proc(t: ^testing.T) {
	saved_rev, saved_parts := ui_control_plane_rev, ui_control_plane_part_rev
	saved_pending, saved_gen, saved_idx := state.atlas_pending, state.memory_sync_gen, state.memory_indexing
	defer {
		ui_control_plane_rev, ui_control_plane_part_rev = saved_rev, saved_parts
		state.atlas_pending, state.memory_sync_gen, state.memory_indexing = saved_pending, saved_gen, saved_idx
	}
	atlas_live_state_sync() // as things are
	rev, parts := ui_control_plane_rev, ui_control_plane_part_rev
	atlas_live_state_sync()
	testing.expect(t, ui_control_plane_rev == rev && ui_control_plane_part_rev == parts, "nothing new: nothing moves")
	state.atlas_pending += 7 // the count it will find again differs: a proposal or mod came or went
	atlas_live_state_sync()
	testing.expect_value(t, ui_control_plane_rev, rev + 1)
	testing.expect_value(t, ui_control_plane_part_rev[.Atlas_Proposals], parts[.Atlas_Proposals] + 1)
	testing.expect_value(t, ui_control_plane_part_rev[.Atlas_Mods], parts[.Atlas_Mods] + 1)
	testing.expect_value(t, ui_control_plane_part_rev[.Atlas_Memory], parts[.Atlas_Memory])
	testing.expect_value(t, ui_control_plane_part_rev[.Atlas_Ledger], parts[.Atlas_Ledger])
	state.memory_sync_gen += 1
	atlas_live_state_sync()
	testing.expect_value(t, ui_control_plane_part_rev[.Atlas_Memory], parts[.Atlas_Memory] + 1)
	testing.expect_value(t, ui_control_plane_part_rev[.Atlas_Proposals], parts[.Atlas_Proposals] + 1)
	testing.expect_value(t, ui_control_plane_part_rev[.Atlas_Mods], parts[.Atlas_Mods] + 1)
	testing.expect_value(t, ui_control_plane_part_rev[.Atlas_Ledger], parts[.Atlas_Ledger])
}

// End-to-end per-part control-plane verification:
// 1. Reference-oracle parity: wire_write(ui_supervisor_cp()) == wire_write(ui_control_plane_gather())
//    byte-for-byte on initial load and after every single-part change.
// 2. Per-part rebuild isolation: moving one part's input rebuilds ONLY that part (plus derived
//    Applied for Catalog/Instructions) while keeping all other parts' generations, rebuild counts,
//    and arena pointers untouched (0 rebuilds).
// 3. Invariant check + fault detection: ui_cp_cache_check() passes on every step and catches
//    deliberate cross-part mutation and arena/slice aliasing faults.
// 4. Rebuild-avoidance timing measurement (full gather vs single-part incremental gathers).
@(test)
ui_cp_per_part_invalidation_oracle_and_check :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	root := fmt.tprintf("/tmp/deckhand-cp-parts-%d", posix.getpid())
	os.remove_all(root)
	defer os.remove_all(root)
	data_d := fmt.tprintf("%s/data", root)
	home_d := fmt.tprintf("%s/home", root)
	notes_d := fmt.tprintf("%s/notes", root)
	proj_a := fmt.tprintf("%s/proj-a", root)
	proj_b := fmt.tprintf("%s/proj-b", root)
	for d in ([]string{data_d, home_d, notes_d, proj_a, proj_b}) do testing.expect(t, os.make_directory_all(d) == nil)
	testing.expect(t, tk_write(fmt.tprintf("%s/AGENTS.md", proj_a), "# proj a rules\n"))
	testing.expect(t, tk_write(fmt.tprintf("%s/AGENTS.md", proj_b), "# proj b rules\n"))

	tk_env(t, "HOME", home_d)
	tk_env(t, "DECKHAND_DATA_DIR", data_d)
	tk_env(t, "DECKHAND_NOTES_DIR", notes_d)
	saved_home_override := customization_home_override
	customization_home_override = home_d
	defer customization_home_override = saved_home_override

	saved_sup := ui_sup
	saved_state := state
	saved_rev, saved_parts, saved_sg := ui_control_plane_rev, ui_control_plane_part_rev, settings_gen
	ui_sup = {}
	state = {}
	state.settings.home_dir = notes_d
	state.settings.atlas_learns = true
	state.focus_widget = "settings" // enable all Settings sub-parts too
	state.layout.left_tab = .Tools
	state.projects = make([dynamic]Project, context.temp_allocator)
	append(&state.projects, Project{id = 42, group = .Projects, name = "proj-a", cwd = proj_a})
	append(&state.projects, Project{id = 43, group = .Projects, name = "proj-b", cwd = proj_b})
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	tabs := make([dynamic]Tab, context.temp_allocator)
	append(&tabs, Tab{id = 1, kind = Pi_Tab{}})
	append(&state.open_sessions, Open_Session{id = 10, project_id = 42, cwd = proj_a, active_tab = 1, tabs = tabs})
	state.current_session = 10
	defer {
		discovery_reset()
		ui_supervisor_cp_free()
		ui_sup = saved_sup
		state = saved_state
		ui_control_plane_rev, ui_control_plane_part_rev, settings_gen = saved_rev, saved_parts, saved_sg
	}

	// Seed stores so multiple parts have non-empty arena-allocated slices.
	ui := Caller{kind = .UI}
	testing.expect(t, run_command(Instructions_Set{target = "global", text = "- shared rule\n"}, ui).ok)
	testing.expect(t, run_command(Skill_Write{
		op = "add", name = "cp-part-skill", description = "Per-part test skill",
		body = "1. Run `git status`.\n2. Verify clean tree.\n\n## Error Recovery\n\n- Run `git init`.\n",
	}, ui).ok)
	testing.expect(t, run_command(Catalog_Set_Activation{project_id = 42, tool_id = "skill:cp-part-skill", mode = "on"}, ui).ok)
	testing.expect(t, run_command(Memory_Write{op = "add", target = "user", kind = "fact", text = "initial fact for per-part cache test"}, ui).ok)
	gr_res := run_command(Grant_Create{harness = "claude", profile = delegation_account_profile("/accounts/work"), actions = {"mod_source"}, targets = {"mod:harbor-ui"}, duration = .Until_Revoked, created_from = .Ui_Action}, ui)
	testing.expectf(t, gr_res.ok, "grant_create: %s", gr_res.error)

	wire_of :: proc(cp: Ui_Control_Plane) -> string {
		c := cp
		c.tools_generation, c.worktrees, c.changes, c.changes_view, c.jobs = 0, nil, nil, nil, nil
		b := strings.builder_make(context.temp_allocator)
		wire_write(&b, &c, type_info_of(Ui_Control_Plane))
		return strings.to_string(b)
	}

	assert_oracle :: proc(t: ^testing.T, label: string) {
		got := wire_of(ui_supervisor_cp()^)
		want := wire_of(ui_control_plane_gather(atlas = true, settings = true))
		testing.expectf(t, got == want, "%s: assembled cache wire disagrees with uncached gather oracle", label)
		testing.expect_value(t, ui_cp_cache_check(&ui_sup.cp_cache, &ui_sup.cp), "")
	}

	Slot_Snap :: struct {
		rebuilds: [14]int,
		gens:     [14]u64,
		ptrs:     [6]rawptr, // harnesses base, tools, plans, grants, ledger, memory
	}
	snap_cache :: proc(c: ^Ui_Cp_Cache) -> Slot_Snap {
		return {
			rebuilds = {
				c.harnesses.rebuilds, c.catalog.rebuilds, c.instructions.rebuilds, c.applied.rebuilds, c.grants.rebuilds,
				c.settings_models.rebuilds, c.settings_skills.rebuilds, c.settings_profiles.rebuilds, c.settings_overlays.rebuilds, c.settings_plugins.rebuilds,
				c.atlas_ledger.rebuilds, c.atlas_mods.rebuilds, c.atlas_proposals.rebuilds, c.atlas_memory.rebuilds,
			},
			gens = {
				c.harnesses.gen, c.catalog.gen, c.instructions.gen, c.applied.gen, c.grants.gen,
				c.settings_models.gen, c.settings_skills.gen, c.settings_profiles.gen, c.settings_overlays.gen, c.settings_plugins.gen,
				c.atlas_ledger.gen, c.atlas_mods.gen, c.atlas_proposals.gen, c.atlas_memory.gen,
			},
			ptrs = {
				raw_data(c.harnesses.data.harnesses),
				raw_data(c.catalog.data.tools),
				raw_data(c.instructions.data.plans),
				raw_data(c.grants.data.grants),
				raw_data(c.atlas_ledger.data.ledger.changes),
				raw_data(c.atlas_memory.data.memory.items),
			},
		}
	}
	assert_only_rebuilt :: proc(t: ^testing.T, label: string, before, after: Slot_Snap, want_indices: []int) {
		SLOT_NAMES := [14]string{
			"harnesses", "catalog", "instructions", "applied", "grants",
			"settings_models", "settings_skills", "settings_profiles", "settings_overlays", "settings_plugins",
			"atlas_ledger", "atlas_mods", "atlas_proposals", "atlas_memory",
		}
		for i in 0 ..< 14 {
			expected := false
			for w in want_indices do if w == i do expected = true
			if expected {
				testing.expectf(t, after.rebuilds[i] == before.rebuilds[i] + 1 && after.gens[i] == before.gens[i] + 1,
					"%s: expected %s to rebuild once (rebuilds %d->%d, gen %d->%d)", label, SLOT_NAMES[i], before.rebuilds[i], after.rebuilds[i], before.gens[i], after.gens[i])
			} else {
				testing.expectf(t, after.rebuilds[i] == before.rebuilds[i] && after.gens[i] == before.gens[i],
					"%s: expected %s NOT to rebuild (rebuilds %d->%d, gen %d->%d)", label, SLOT_NAMES[i], before.rebuilds[i], after.rebuilds[i], before.gens[i], after.gens[i])
			}
		}
		// Cached slice pointers stay identical for untouched parts (0=harnesses, 1=catalog, 2=instructions, 4=grants, 10=ledger, 13=memory).
		ptr_slot := [6]int{0, 1, 2, 4, 10, 13}
		for s, pi in ptr_slot {
			expected := false
			for w in want_indices do if w == s do expected = true
			if !expected && before.ptrs[pi] != nil {
				testing.expectf(t, after.ptrs[pi] == before.ptrs[pi], "%s: cached pointer for %s moved despite 0 rebuilds", label, SLOT_NAMES[s])
			}
		}
	}

	// Pre-warm discovery for proj_a so the async discovery worker does not publish mid-test
	// and perturb single-part rebuild assertions while Tools/Settings are open.
	discovery_reset()
	discovery_run_sync_for_test(proj_a)

	// Initial cold gather populates all 14 slots and matches the uncached oracle byte-for-byte.
	assert_oracle(t, "cold initial gather")
	s0 := snap_cache(&ui_sup.cp_cache)
	for i in 0 ..< 14 do testing.expect_value(t, s0.rebuilds[i], 1)

	// Measure full uncached gather (baseline before PR 5a.2: all 14 parts rebuilt on any change).
	full_t0 := time.tick_now()
	_ = ui_control_plane_gather(atlas = true, settings = true)
	full_us := time.duration_microseconds(time.tick_since(full_t0))

	// Steady state: calling ui_supervisor_cp() again rebuilds 0 parts.
	_ = ui_supervisor_cp()
	assert_only_rebuilt(t, "steady state no-op", s0, snap_cache(&ui_sup.cp_cache), {})

	// Single-part change 1a: Real Memory_Write command (writes memory + ledger -> ONLY slots 10 & 13 rebuild; all other 12 stay fresh!).
	b := snap_cache(&ui_sup.cp_cache)
	testing.expect(t, run_command(Memory_Write{op = "add", target = "user", kind = "fact", text = "updated fact for per-part cache test"}, ui).ok)
	assert_oracle(t, "after Memory_Write")
	assert_only_rebuilt(t, "Memory_Write", b, snap_cache(&ui_sup.cp_cache), {10, 13})

	// Single-part change 1b: Pure Atlas Memory bump (only slot 13 rebuilds; all other 13 stay fresh!).
	b = snap_cache(&ui_sup.cp_cache)
	ui_control_plane_bump({.Atlas_Memory})
	t_mem0 := time.tick_now()
	_ = ui_supervisor_cp()
	mem_us := time.duration_microseconds(time.tick_since(t_mem0))
	assert_oracle(t, "after Atlas_Memory bump")
	assert_only_rebuilt(t, "Atlas_Memory bump", b, snap_cache(&ui_sup.cp_cache), {13})

	// Single-part change 2: Grants change (only slot 4 rebuilds).
	b = snap_cache(&ui_sup.cp_cache)
	ui_control_plane_bump({.Grants})
	t_gr0 := time.tick_now()
	_ = ui_supervisor_cp()
	gr_us := time.duration_microseconds(time.tick_since(t_gr0))
	assert_oracle(t, "after Grants bump")
	assert_only_rebuilt(t, "Grants bump", b, snap_cache(&ui_sup.cp_cache), {4})

	// Single-part change 3: Catalog change (slot 1 + pure derived slot 3 Applied rebuild; Harnesses stays cached & merged!).
	b = snap_cache(&ui_sup.cp_cache)
	ui_control_plane_bump({.Catalog})
	t_cat0 := time.tick_now()
	_ = ui_supervisor_cp()
	cat_us := time.duration_microseconds(time.tick_since(t_cat0))
	assert_oracle(t, "after Catalog bump")
	assert_only_rebuilt(t, "Catalog bump", b, snap_cache(&ui_sup.cp_cache), {1, 3})

	// Single-part change 4: Instructions change (slot 2 + pure derived slot 3 Applied rebuild; Harnesses & Catalog stay cached!).
	b = snap_cache(&ui_sup.cp_cache)
	ui_control_plane_bump({.Instructions})
	assert_oracle(t, "after Instructions bump")
	assert_only_rebuilt(t, "Instructions bump", b, snap_cache(&ui_sup.cp_cache), {2, 3})

	// Single-part change 5: Harnesses input move (only slot 0 rebuilds; merged tool counts & instruction modes preserved!).
	b = snap_cache(&ui_sup.cp_cache)
	ui_control_plane_input_moved({.Harnesses})
	assert_oracle(t, "after Harnesses input_moved")
	assert_only_rebuilt(t, "Harnesses input_moved", b, snap_cache(&ui_sup.cp_cache), {0})

	// Single-part change 6: Settings sub-parts (each rebuilds ONLY itself).
	b = snap_cache(&ui_sup.cp_cache)
	ui_control_plane_input_moved({.Settings_Models})
	t_mod0 := time.tick_now()
	_ = ui_supervisor_cp()
	models_us := time.duration_microseconds(time.tick_since(t_mod0))
	assert_oracle(t, "after Settings_Models input_moved")
	assert_only_rebuilt(t, "Settings_Models", b, snap_cache(&ui_sup.cp_cache), {5})

	b = snap_cache(&ui_sup.cp_cache)
	ui_control_plane_bump({.Settings_Skills})
	assert_oracle(t, "after Settings_Skills bump")
	assert_only_rebuilt(t, "Settings_Skills", b, snap_cache(&ui_sup.cp_cache), {6})

	b = snap_cache(&ui_sup.cp_cache)
	ui_control_plane_bump({.Settings_Profiles})
	assert_oracle(t, "after Settings_Profiles bump")
	assert_only_rebuilt(t, "Settings_Profiles", b, snap_cache(&ui_sup.cp_cache), {7})

	b = snap_cache(&ui_sup.cp_cache)
	ui_control_plane_bump({.Settings_Overlays})
	assert_oracle(t, "after Settings_Overlays bump")
	assert_only_rebuilt(t, "Settings_Overlays", b, snap_cache(&ui_sup.cp_cache), {8})

	b = snap_cache(&ui_sup.cp_cache)
	ui_control_plane_input_moved({.Settings_Plugins})
	assert_oracle(t, "after Settings_Plugins input_moved")
	assert_only_rebuilt(t, "Settings_Plugins", b, snap_cache(&ui_sup.cp_cache), {9})

	// Single-part change 7: Atlas sub-parts (Ledger, Mods, Proposals each rebuild ONLY themselves).
	b = snap_cache(&ui_sup.cp_cache)
	ui_control_plane_bump({.Atlas_Ledger})
	t_led0 := time.tick_now()
	_ = ui_supervisor_cp()
	led_us := time.duration_microseconds(time.tick_since(t_led0))
	assert_oracle(t, "after Atlas_Ledger bump")
	assert_only_rebuilt(t, "Atlas_Ledger", b, snap_cache(&ui_sup.cp_cache), {10})

	b = snap_cache(&ui_sup.cp_cache)
	ui_control_plane_input_moved({.Atlas_Mods})
	assert_oracle(t, "after Atlas_Mods input_moved")
	assert_only_rebuilt(t, "Atlas_Mods", b, snap_cache(&ui_sup.cp_cache), {11})

	b = snap_cache(&ui_sup.cp_cache)
	ui_control_plane_bump({.Atlas_Proposals})
	assert_oracle(t, "after Atlas_Proposals bump")
	assert_only_rebuilt(t, "Atlas_Proposals", b, snap_cache(&ui_sup.cp_cache), {12})

	// Single-part change 8: Tab harness switch (pi -> claude on same project): ONLY Catalog + Applied rebuild.
	b = snap_cache(&ui_sup.cp_cache)
	state.open_sessions[0].tabs[0].kind = Agent_Tab{harness = .Claude}
	assert_oracle(t, "after harness tab switch pi->claude")
	assert_only_rebuilt(t, "harness switch pi->claude", b, snap_cache(&ui_sup.cp_cache), {1, 3})

	// Fault detection for ui_cp_cache_check(): prove it fails on deliberate corruption!
	{
		c := &ui_sup.cp_cache
		// Mutant 1: cross-part mutation of immutable base harnesses row.
		c.harnesses.data.harnesses[0].instruction_mode = "mutated"
		testing.expect(t, ui_cp_cache_check(c, &ui_sup.cp) != "", "cache check catches mutated base harnesses row")
		c.harnesses.data.harnesses[0].instruction_mode = ""
		testing.expect_value(t, ui_cp_cache_check(c, &ui_sup.cp), "")

		// Mutant 2: assembled cp.harnesses aliases base harnesses slice.
		saved_hs := ui_sup.cp.harnesses
		ui_sup.cp.harnesses = c.harnesses.data.harnesses
		testing.expect(t, ui_cp_cache_check(c, &ui_sup.cp) != "", "cache check catches base harnesses aliasing")
		ui_sup.cp.harnesses = saved_hs
		testing.expect_value(t, ui_cp_cache_check(c, &ui_sup.cp), "")

		// Mutant 3: two slots alias the same arena block.
		saved_blk := c.grants.arenas.a[c.grants.arenas.cur].curr_block
		c.grants.arenas.a[c.grants.arenas.cur].curr_block = c.harnesses.arenas.a[c.harnesses.arenas.cur].curr_block
		testing.expect(t, ui_cp_cache_check(c, &ui_sup.cp) != "", "cache check catches cross-part arena aliasing")
		c.grants.arenas.a[c.grants.arenas.cur].curr_block = saved_blk
		testing.expect_value(t, ui_cp_cache_check(c, &ui_sup.cp), "")
	}

	fmt.eprintfln("cp per-part rebuild perf (14 parts total): full=%.0fus | memory(1/14)=%.0fus | grants(1/14)=%.0fus | ledger(1/14)=%.0fus | models(1/14)=%.0fus | catalog+applied(2/14)=%.0fus",
		full_us, mem_us, gr_us, led_us, models_us, cat_us)
}

// Regression (P0): workspace resolved in outer_temp must be cloned into each owning slot arena
// (Harnesses, Catalog, Instructions). Poisoning outer_temp and rebuilding only an Atlas slot must
// leave plan.workspace, cp.workspace, and wire serialization intact, and ui_cp_cache_check() must
// catch any plan.workspace pointing outside the Instructions arena.
@(test)
ui_cp_workspace_survives_temp_poison_and_atlas_rebuild :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	root := fmt.tprintf("/tmp/deckhand-cp-poison-%d", posix.getpid())
	os.remove_all(root)
	defer os.remove_all(root)
	data_d := fmt.tprintf("%s/data", root)
	home_d := fmt.tprintf("%s/home", root)
	notes_d := fmt.tprintf("%s/notes", root)
	proj_a := fmt.tprintf("%s/proj-a", root)
	for d in ([]string{data_d, home_d, notes_d, proj_a}) do testing.expect(t, os.make_directory_all(d) == nil)
	testing.expect(t, tk_write(fmt.tprintf("%s/AGENTS.md", proj_a), "# poison test rules\n"))

	tk_env(t, "HOME", home_d)
	tk_env(t, "DECKHAND_DATA_DIR", data_d)
	tk_env(t, "DECKHAND_NOTES_DIR", notes_d)
	saved_home_override := customization_home_override
	customization_home_override = home_d
	defer customization_home_override = saved_home_override

	saved_sup, saved_state := ui_sup, state
	saved_rev, saved_parts, saved_sg := ui_control_plane_rev, ui_control_plane_part_rev, settings_gen
	ui_sup = {}
	state = {}
	state.settings.home_dir = notes_d
	state.settings.atlas_learns = true
	state.projects = make([dynamic]Project, context.temp_allocator)
	append(&state.projects, Project{id = 42, group = .Projects, name = "proj-a", cwd = proj_a})
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	tabs := make([dynamic]Tab, context.temp_allocator)
	append(&tabs, Tab{id = 1, kind = Pi_Tab{}})
	append(&state.open_sessions, Open_Session{id = 10, project_id = 42, cwd = proj_a, active_tab = 1, tabs = tabs})
	state.current_session = 10
	defer {
		discovery_reset()
		ui_supervisor_cp_free()
		ui_sup = saved_sup
		state = saved_state
		ui_control_plane_rev, ui_control_plane_part_rev, settings_gen = saved_rev, saved_parts, saved_sg
	}

	want_ws := strings.clone(proj_a, context.temp_allocator)

	// Run the initial cold gather with a dedicated scratch buffer as context.temp_allocator (outer_temp).
	scratch_buf := make([]u8, 64 * 1024)
	defer delete(scratch_buf)
	scratch: mem.Arena
	mem.arena_init(&scratch, scratch_buf)
	{
		prev_temp := context.temp_allocator
		context.temp_allocator = mem.arena_allocator(&scratch)
		defer context.temp_allocator = prev_temp
		_ = ui_supervisor_cp()
	}

	// Poison EVERY byte of outer_temp: any retained string pointing to outer_temp becomes 0xDD garbage.
	mem.set(raw_data(scratch_buf), 0xDD, len(scratch_buf))

	// Rebuild ONLY Atlas_Memory so Instructions/Harnesses/Catalog stay cached from the first gather.
	ins_rebuilds_before := ui_sup.cp_cache.instructions.rebuilds
	ui_control_plane_bump({.Atlas_Memory})
	cp := ui_supervisor_cp()
	testing.expect_value(t, ui_sup.cp_cache.instructions.rebuilds, ins_rebuilds_before)
	testing.expect_value(t, ui_cp_cache_check(&ui_sup.cp_cache, cp), "")
	testing.expect_value(t, cp.workspace, want_ws)
	testing.expect(t, len(cp.plans) > 0, "plans gathered for focused project")
	for p in cp.plans {
		testing.expect_value(t, p.plan.workspace, want_ws)
	}
	wire := ui_cp_section()
	testing.expect(t, strings.contains(wire, want_ws), "serialized section keeps intact workspace")
	testing.expect(t, !strings.contains(wire, "\xdd\xdd"), "serialized section contains no poisoned bytes")

	// Mutant check: ui_cp_cache_check() must reject a plan.workspace pointing outside the Instructions arena.
	if len(ui_sup.cp_cache.instructions.data.plans) > 0 {
		saved_ws := ui_sup.cp_cache.instructions.data.plans[0].plan.workspace
		ui_sup.cp_cache.instructions.data.plans[0].plan.workspace = want_ws
		testing.expect(t, ui_cp_cache_check(&ui_sup.cp_cache, cp) != "", "cache check rejects plan.workspace outside instructions arena")
		ui_sup.cp_cache.instructions.data.plans[0].plan.workspace = saved_ws
		testing.expect_value(t, ui_cp_cache_check(&ui_sup.cp_cache, cp), "")
	}
}

// Regression (P1): Claude Code user MCP discovery moves both .Settings_Plugins and .Catalog
// (catalog_native_defs reads claude_lists_of), while plugins-only changes move only .Settings_Plugins.
@(test)
ui_cp_claude_mcp_discovery_invalidates_catalog :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	root := fmt.tprintf("/tmp/deckhand-cp-mcp-%d", posix.getpid())
	os.remove_all(root)
	defer os.remove_all(root)
	home_d := fmt.tprintf("%s/home", root)
	data_d := fmt.tprintf("%s/data", root)
	claude_d := fmt.tprintf("%s/claude-cfg", root)
	for d in ([]string{home_d, data_d, claude_d}) do testing.expect(t, os.make_directory_all(d) == nil)
	tk_env(t, "HOME", home_d)
	tk_env(t, "DECKHAND_DATA_DIR", data_d)
	tk_env(t, "CLAUDE_CONFIG_DIR", claude_d)
	tk_env(t, "PATH", "/usr/bin:/bin")

	saved_sup, saved_state := ui_sup, state
	saved_rev, saved_parts, saved_sg := ui_control_plane_rev, ui_control_plane_part_rev, settings_gen
	ui_sup = {}
	state = {}
	state.focus_widget = "settings"
	claude_lists_reset()
	claude_accounts_refresh()
	defer {
		discovery_reset()
		claude_lists_reset()
		ui_supervisor_cp_free()
		ui_sup = saved_sup
		state = saved_state
		ui_control_plane_rev, ui_control_plane_part_rev, settings_gen = saved_rev, saved_parts, saved_sg
	}

	// Prime discovery + cache before .claude.json has any MCP server.
	discovery_reset()
	discovery_run_sync_for_test()
	claude_lists_refresh_now()
	_ = ui_supervisor_cp()
	k0 := ui_cp_keys(0, "", ui_supervisor_wants_assignments())
	testing.expect_value(t, ui_supervisor_cp_stale(k0, wants_settings = true), Ui_Cp_Parts{})

	// Add a user MCP server to <CLAUDE_CONFIG_DIR>/.claude.json and refresh.
	acct_file := fmt.tprintf("%s/.claude.json", claude_d)
	testing.expect(t, tk_write(acct_file, `{"mcpServers":{"cp_demo_srv":{"type":"stdio","command":"echo"}}}`))
	claude_lists_refresh_now()

	k1 := ui_cp_keys(0, "", ui_supervisor_wants_assignments())
	testing.expect(t, k1.catalog.input > k0.catalog.input, "MCP discovery moves .Catalog input rev")
	testing.expect(t, k1.settings_plugins.input > k0.settings_plugins.input, "MCP discovery moves .Settings_Plugins input rev")
	testing.expect_value(t, ui_supervisor_cp_stale(k1, wants_settings = true), Ui_Cp_Parts{.Catalog, .Settings_Plugins})

	cp := ui_supervisor_cp()
	found_mcp := false
	for tool in cp.tools do if tool.global.id == "mcp:claude:cp_demo_srv" do found_mcp = true
	testing.expect(t, found_mcp, "Catalog rebuild includes discovered Claude MCP server")

	// Plugins-only edit (settings.json) moves .Settings_Plugins without spuriously moving .Catalog.
	k2 := ui_cp_keys(0, "", ui_supervisor_wants_assignments())
	testing.expect(t, tk_write(fmt.tprintf("%s/settings.json", claude_d), `{"enabledPlugins":{"demo-plugin":true}}`))
	claude_lists_refresh_now()
	k3 := ui_cp_keys(0, "", ui_supervisor_wants_assignments())
	testing.expect_value(t, ui_supervisor_cp_stale(k3, wants_settings = true), Ui_Cp_Parts{.Settings_Plugins})
	testing.expect_value(t, k3.catalog.input, k2.catalog.input)
}

// Regression (P1): Auto-disabling a mod via MOD_BLAME_LIMIT (r.hold = .Blamed) moves .Catalog
// (catalog_native_defs derives default_on from r.hold == .None) and updates the tool's state.
@(test)
ui_cp_mod_blame_invalidates_catalog :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	root := fmt.tprintf("/tmp/deckhand-cp-blame-%d", posix.getpid())
	os.remove_all(root)
	defer os.remove_all(root)
	home_d := fmt.tprintf("%s/home", root)
	data_d := fmt.tprintf("%s/data", root)
	mods_d := fmt.tprintf("%s/mods", root)
	for d in ([]string{home_d, data_d, mods_d}) do testing.expect(t, os.make_directory_all(d) == nil)
	tk_env(t, "HOME", home_d)
	tk_env(t, "DECKHAND_DATA_DIR", data_d)

	saved_sup, saved_state := ui_sup, state
	saved_rev, saved_parts, saved_sg := ui_control_plane_rev, ui_control_plane_part_rev, settings_gen
	ui_sup = {}
	state = {}
	mod_host_reset(mods_d, no_spawn = true)
	defer {
		discovery_reset()
		mod_host_reset(no_spawn = true)
		ui_supervisor_cp_free()
		ui_sup = saved_sup
		state = saved_state
		ui_control_plane_rev, ui_control_plane_part_rev, settings_gen = saved_rev, saved_parts, saved_sg
	}

	ui := Caller{kind = .UI}
	toml := "id = \"cp_blame_mod\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"
	r := run_command(Mod_Propose{id = "cp_blame_mod", manifest_toml = toml, init_lua = "return 1\n"}, ui)
	testing.expectf(t, r.ok, "mod_propose: %s", r.error)
	r = run_command(Mod_Approve{id = "cp_blame_mod"}, ui)
	testing.expectf(t, r.ok, "mod_approve: %s", r.error)

	mod_on :: proc(cp: ^Ui_Control_Plane) -> (found, on: bool) {
		for tool in cp.tools do if tool.global.id == "mod:cp_blame_mod" do return true, tool.global.on
		return false, false
	}

	cp := ui_supervisor_cp()
	found, on := mod_on(cp)
	testing.expect(t, found && on, "approved mod starts enabled in catalog")

	// Errors below MOD_BLAME_LIMIT move Atlas_Mods without moving Catalog.
	for _ in 0 ..< MOD_BLAME_LIMIT - 1 {
		testing.expect(t, !mod_record_error("cp_blame_mod", "transient"))
	}
	testing.expect_value(t, ui_supervisor_cp_stale(ui_cp_keys(0, "", false), wants_settings = false), Ui_Cp_Parts{.Atlas_Mods})
	_ = ui_supervisor_cp()

	// Final error hits MOD_BLAME_LIMIT -> r.hold = .Blamed -> Catalog & Settings_Overlays also move.
	k_before := ui_cp_keys(0, "", false)
	testing.expect(t, mod_record_error("cp_blame_mod", "fatal"))
	k_after := ui_cp_keys(0, "", false)
	testing.expect(t, k_after.catalog.input > k_before.catalog.input, "mod blame moves .Catalog input rev")
	stale := ui_supervisor_cp_stale(k_after, wants_settings = true)
	testing.expect(t, .Catalog in stale && .Atlas_Mods in stale && .Settings_Overlays in stale, "mod blame invalidates Catalog, Atlas_Mods, and Settings_Overlays")

	cp = ui_supervisor_cp()
	found, on = mod_on(cp)
	testing.expect(t, found && !on, "blamed mod becomes disabled in rebuilt catalog")
}

// Regression (P1): Settings_Models key tracks Atlas model (Set_Agent_Model) and live Pi tab models,
// and focusing Settings after an unfocused warm gather still triggers pi_models_refresh().
@(test)
ui_cp_settings_models_key_and_focus_refresh :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	root := fmt.tprintf("/tmp/deckhand-cp-models-%d", posix.getpid())
	os.remove_all(root)
	defer os.remove_all(root)
	home_d := fmt.tprintf("%s/home", root)
	data_d := fmt.tprintf("%s/data", root)
	for d in ([]string{home_d, data_d}) do testing.expect(t, os.make_directory_all(d) == nil)
	tk_env(t, "HOME", home_d)
	tk_env(t, "DECKHAND_DATA_DIR", data_d)

	saved_sup, saved_state := ui_sup, state
	saved_rev, saved_parts, saved_sg := ui_control_plane_rev, ui_control_plane_part_rev, settings_gen
	ui_sup = {}
	state = {}
	state.layout.left_tab = .Tools // wants_settings = true while Settings is NOT focused
	state.focus_widget = ""
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	tabs := make([dynamic]Tab, context.temp_allocator)
	append(&tabs, Tab{id = 1, kind = Pi_Tab{}})
	append(&state.open_sessions, Open_Session{id = 10, active_tab = 1, tabs = tabs})
	state.current_session = 10
	defer {
		discovery_reset()
		delete(state.settings.agent_model)
		ui_supervisor_cp_free()
		ui_sup = saved_sup
		state = saved_state
		ui_control_plane_rev, ui_control_plane_part_rev, settings_gen = saved_rev, saved_parts, saved_sg
	}

	// 1. Warm Settings_Models while unfocused on Settings: refresh must NOT fire yet.
	discovery_reset()
	discovery_run_sync_for_test()
	when TEST_HOOKS && ODIN_TEST do sync.atomic_store(&pi_models_refresh_calls, 0)
	_ = ui_supervisor_cp()
	testing.expect(t, ui_sup.cp_cache.settings_models.valid, "Settings_Models warmed while Tools open")
	when TEST_HOOKS && ODIN_TEST do testing.expect_value(t, sync.atomic_load(&pi_models_refresh_calls), 0)

	// 2. Focus Settings with warm Settings_Models: pi_models_refresh() must still run without rebuilding slot.
	rebuilds_before := ui_sup.cp_cache.settings_models.rebuilds
	state.focus_widget = "settings"
	_ = ui_supervisor_cp()
	testing.expect_value(t, ui_sup.cp_cache.settings_models.rebuilds, rebuilds_before)
	when TEST_HOOKS && ODIN_TEST do testing.expect_value(t, sync.atomic_load(&pi_models_refresh_calls), 1)

	has_model :: proc(cp: ^Ui_Control_Plane, id: string) -> bool {
		for m in cp.models do if m.id == id do return true
		return false
	}

	// 3. Set_Agent_Model must invalidate ONLY Settings_Models and surface the new Atlas model.
	r := run_command(Set_Agent_Model{model = "anthropic/claude-opus-4:high"}, Caller{kind = .UI})
	testing.expectf(t, r.ok, "set_agent_model: %s", r.error)
	testing.expect_value(t, ui_supervisor_cp_stale(ui_cp_keys(0, "pi", true), wants_settings = true), Ui_Cp_Parts{.Settings_Models})
	cp := ui_supervisor_cp()
	testing.expect(t, has_model(cp, "anthropic/claude-opus-4"), "Set_Agent_Model surfaced in cp.models")

	// 4. Changing an open Pi tab's model must invalidate ONLY Settings_Models and surface the tab's model.
	state.open_sessions[0].tabs[0].kind = Pi_Tab{model = "openai/gpt-5.4", thinking = "high"}
	testing.expect_value(t, ui_supervisor_cp_stale(ui_cp_keys(0, "pi", true), wants_settings = true), Ui_Cp_Parts{.Settings_Models})
	cp = ui_supervisor_cp()
	testing.expect(t, has_model(cp, "openai/gpt-5.4"), "live Pi tab model surfaced in cp.models")
}

// Regression (P1): Harnesses key tracks last-used account and project session-account history so
// recording a session under another account moves .Harnesses and updates the displayed launch account.
@(test)
ui_cp_harnesses_key_tracks_account_last_and_history :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	root := fmt.tprintf("/tmp/deckhand-cp-acct-%d", posix.getpid())
	os.remove_all(root)
	defer os.remove_all(root)
	home := fmt.tprintf("%s/home", root)
	data_d := fmt.tprintf("%s/data", root)
	work_dir := fmt.tprintf("%s/acct-work", root)
	other_dir := fmt.tprintf("%s/acct-other", root)
	proj_dir := fmt.tprintf("%s/proj", root)
	for d in ([]string{home, data_d, work_dir, other_dir, proj_dir}) do testing.expect(t, os.make_directory_all(d) == nil)
	tk_env(t, "HOME", home)
	tk_env(t, "DECKHAND_DATA_DIR", data_d)
	tk_env(t, "CLAUDE_CONFIG_DIR", fmt.tprintf("%s/default", root))
	tk_env(t, "PATH", "/usr/bin:/bin")

	saved_sup, saved_state := ui_sup, state
	saved_rev, saved_parts, saved_sg := ui_control_plane_rev, ui_control_plane_part_rev, settings_gen
	ui_sup = {}
	state = {}
	state.settings.claude_accounts = make([dynamic]Claude_Account_Setting, context.temp_allocator)
	append(&state.settings.claude_accounts,
		Claude_Account_Setting{dir = work_dir, label = "Work", added = true},
		Claude_Account_Setting{dir = other_dir, label = "Other", added = true},
	)
	state.projects = make([dynamic]Project, context.temp_allocator)
	append(&state.projects, Project{id = 1, group = .Projects, cwd = proj_dir})
	state.claude_history = make([dynamic]Agent_Record, context.temp_allocator)
	state.selected_project = 1
	claude_accounts_refresh()
	defer {
		discovery_reset()
		ui_supervisor_cp_free()
		ui_sup = saved_sup
		state = saved_state
		ui_control_plane_rev, ui_control_plane_part_rev, settings_gen = saved_rev, saved_parts, saved_sg
	}

	claude_row :: proc(cp: ^Ui_Control_Plane) -> (launch, proj: string) {
		for h in cp.harnesses do if h.id == "claude" do return h.launch_account, h.project_account
		return "", ""
	}

	// Warm cache before any last-used account or history.
	_ = ui_supervisor_cp()
	testing.expect_value(t, ui_supervisor_cp_stale(ui_cp_keys(1, "", false), wants_settings = false), Ui_Cp_Parts{})

	// 1. Last-used account changes (as claude_open does): ONLY .Harnesses becomes stale.
	state.settings.claude_account_last = work_dir
	testing.expect_value(t, ui_supervisor_cp_stale(ui_cp_keys(1, "", false), wants_settings = false), Ui_Cp_Parts{.Harnesses})
	cp := ui_supervisor_cp()
	launch, proj_acct := claude_row(cp)
	testing.expect_value(t, launch, "Work")

	// 2. Recording a session in claude_history under Other account: ONLY .Harnesses becomes stale.
	append(&state.claude_history, Agent_Record{id = "sess-other", harness = .Claude, project = proj_dir, account = other_dir})
	testing.expect_value(t, ui_supervisor_cp_stale(ui_cp_keys(1, "", false), wants_settings = false), Ui_Cp_Parts{.Harnesses})
	cp = ui_supervisor_cp()
	launch, proj_acct = claude_row(cp)
	testing.expect_value(t, launch, "Other")
	testing.expect_value(t, proj_acct, "Other")

	// 3. Recording a newer session at the front of claude_history under Work account: ONLY .Harnesses becomes stale.
	inject_at(&state.claude_history, 0, Agent_Record{id = "sess-work", harness = .Claude, project = proj_dir, account = work_dir})
	testing.expect_value(t, ui_supervisor_cp_stale(ui_cp_keys(1, "", false), wants_settings = false), Ui_Cp_Parts{.Harnesses})
	cp = ui_supervisor_cp()
	launch, proj_acct = claude_row(cp)
	testing.expect_value(t, launch, "Work")
	testing.expect_value(t, proj_acct, "Work")
}

// R1/R2: files.entries is the project's files and folders for the window's own scope (listed
// depth first, folders then names; never .git, node_modules or build; at most UI_VIEW_FILES_MAX,
// filled breadth first so the root's files always make it) while the IDE's Project Files (left
// tab files) or the palette shows them, else empty (no walk); never for "/" or the home folder;
// and for a browser or a hub always empty: no local path ever leaves this Mac through it.
@(test)
ui_view_files_entries_local_only :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator() // the file list cache outlives a test (fs_model)
	mk :: proc(name: string, files: []string) -> string {
		dir := fmt.tprintf("/tmp/deckhand-uvfiles-%s-%d", name, posix.getpid())
		os.remove_all(dir)
		os.make_directory(dir)
		for f in files {
			path := fmt.tprintf("%s/%s", dir, f)
			os.make_directory_all(path[:strings.last_index_byte(path, '/')])
			_ = os.write_entire_file(path, transmute([]u8)string("x"))
		}
		return dir
	}
	view :: proc(dir: string, scope: Ui_View_Scope, tab := Left_Tab.Files, focus := "") -> (text: string, rels: []string) {
		s: State
		s.projects = make([dynamic]Project, context.temp_allocator)
		append(&s.projects, Project{id = 1, cwd = dir, label = dir})
		s.selected_project = 1
		s.layout.left_tab = tab
		s.focus_widget = focus
		text, _ = ui_view_json(&s, "files", scope)
		v, _ := json.parse_string(text, allocator = context.temp_allocator)
		out := make([dynamic]string, context.temp_allocator)
		if o, ok := v.(json.Object); ok do for e in o["entries"].(json.Array) {
			x := e.(json.Object)
			if string(x["path"].(json.String)) != fmt.tprintf("%s/%s", fs_real(dir), string(x["rel"].(json.String))) do append(&out, "BAD PATH")
			append(&out, string(x["rel"].(json.String)))
		}
		return text, out[:]
	}
	small := mk("small", {"README.md", "src/main.odin", "src/deep/x.odin", "node_modules/pkg.js", "build/out.o", "a.txt"})
	defer os.remove_all(small)
	// the first projection never lists on the main thread (a frame waits on it: ⌘K took a
	// second in a large repository): none yet, a worker lists them, then the views follow
	listed :: proc(dir: string) {
		for _ in 0 ..< 1000 {
			inbox_drain()
			if !fs_list_loading(fs_real(dir)) do return
			time.sleep(5 * time.Millisecond)
		}
	}
	sync, version := fs_stats.list_runs_sync, state.version
	_, rels := view(small, {})
	testing.expectf(t, len(rels) == 0 && fs_stats.list_runs_sync == sync, "not listed on the frame: %v", rels)
	testing.expect(t, fs_list_loading(fs_real(small)), "a worker lists them")
	listed(small)
	testing.expect(t, state.version > version, "the listing's arrival projects the views again")
	_, rels = view(small, {})
	testing.expectf(t, slice_eq(rels, []string{"src", "src/deep", "src/deep/x.odin", "src/main.odin", "a.txt", "README.md"}), "folders first, then names, depth first; no node_modules or build: %v", rels)
	// the palette shows them too; nothing that shows them: none (no walk on a terminal's output)
	_, rels = view(small, {}, .Sessions, "palette")
	testing.expect_value(t, len(rels), 6)
	for c in ([]struct {tab: Left_Tab, focus: string}{{.Sessions, ""}, {.Jobs, ""}, {.Sessions, "settings"}, {.Jobs, "atlas"}}) {
		text, r := view(small, {}, c.tab, c.focus)
		testing.expectf(t, len(r) == 0 && strings.contains(text, `"entries":[]`), "%v/%q: no entries: %s", c.tab, c.focus, text)
	}
	// a browser or a hub: no entry, no path
	for scope in ([]Ui_View_Scope{{web = true}, {hub = true}}) {
		text, r := view(small, scope)
		testing.expectf(t, len(r) == 0 && strings.contains(text, `"entries":[]`) && !strings.contains(text, small) && !strings.contains(text, "README"), "%v: no paths: %s", scope, text)
	}
	// a large project: capped, filled breadth first: the root's files are listed, nested ones last
	many := make([dynamic]string, context.temp_allocator)
	for i in 0 ..< UI_VIEW_FILES_MAX + 20 do append(&many, fmt.tprintf("a/f%03d.txt", i))
	for i in 0 ..< 10 do append(&many, fmt.tprintf("a/b/g%02d.txt", i))
	append(&many, "README.md", "AGENTS.md", "z/y.txt", "z/SecretsPanel.tsx", "z/credential-paths.ts")
	big := mk("big", many[:])
	defer os.remove_all(big)
	q: Quick_Open
	defer quick_open_clear(&q)
	root := fs_real(big)
	quick_open_step(&q, root, "g00")
	testing.expect(t, !q.done && len(q.hits) == 0 && fs_list_loading(root), "a cold Quick Open waits for the worker")
	view(big, {})
	listed(big)
	text, brels := view(big, {})
	testing.expect_value(t, len(brels), UI_VIEW_FILES_MAX)
	testing.expectf(t, slice.contains(brels, "README.md") && slice.contains(brels, "AGENTS.md") && slice.contains(brels, "z") && slice.contains(brels, "a/b"), "the root's entries and a's folder: %v", brels[max(0, len(brels) - 5):])
	testing.expectf(t, !slice.contains(brels, "z/y.txt") && !slice.contains(brels, "a/b/g00.txt"), "depth 2 waits for depth 1")
	// Quick Open searches beyond the breadth-first preview without a synchronous list.
	// A one-file slice leaves an unfinished search; replacing it drops every old hit.
	quick_open_step(&q, root, "AGENTS", 0)
	testing.expect(t, q.next == 1 && len(q.hits) == 1 && !q.done)
	quick_open_step(&q, root, "g00", time.Second)
	testing.expect(t, q.done && len(q.hits) == 1 && q.hits[0].rel == "a/b/g00.txt")
	quick_open_step(&q, root, "txt", time.Second)
	testing.expect_value(t, len(q.hits), FIND_FILES_DEFAULT)
	quick_open_step(&q, fs_real(small), "txt", time.Second)
	testing.expect(t, q.done && len(q.hits) == 1 && q.hits[0].rel == "a.txt")
	testing.expect_value(t, fs_stats.list_runs_sync, sync)
	// Quick Open and the Files filter agree on membership, tie order and cutoff,
	// even for normal source files with security-related names.
	files, ready := fs_project_files_cached(root)
	testing.expect(t, ready)
	for query in ([]string{"txt", "g0", "z cred", "SecretsPanel", "f0 txt", "missing"}) {
		want := files_filter_match(files, query)
		for _ in 0 ..= len(files) {
			quick_open_step(&q, root, query, 50 * time.Microsecond)
			if q.done do break
		}
		testing.expect(t, q.done)
		testing.expectf(t, len(q.hits) == min(len(want), FIND_FILES_DEFAULT), "%s: %d of %d", query, len(q.hits), len(want))
		for h, i in q.hits do testing.expect_value(t, h.rel, files[want[i]])
		explorer: Quick_Open
		defer quick_open_clear(&explorer)
		for _ in 0 ..= len(files) {
			quick_open_step(&explorer, root, query, 50 * time.Microsecond, explorer = true)
			if explorer.done do break
		}
		testing.expect(t, explorer.done && explorer.total == len(want))
		testing.expect_value(t, len(explorer.hits), min(len(want), FILES_FILTER_MAX))
		for h, i in explorer.hits do testing.expect_value(t, h.rel, files[want[i]])
	}
	// A file command drops the whole cache entry. Re-creating it synchronously
	// twice used to leave the same revision (0) and stale Quick Open hits.
	for name in ([]string{"before", "after"}) {
		path := fmt.tprintf("%s/%s-change.ts", root, name)
		_ = os.write_entire_file(path, transmute([]u8)string("x"))
		fs_model_changed(path)
		fs_project_files(root)
		quick_open_step(&q, root, "change", time.Second)
		testing.expect(t, len(q.hits) == 1 && q.hits[0].rel == fmt.tprintf("%s-change.ts", name), "recreated list replaces old hits")
		os.remove(path)
	}
	// still a tree: every entry's folder listed before it (depth first, folders first)
	seen := make(map[string]bool, allocator = context.temp_allocator)
	seen[""] = true
	for r in brels {
		slash := strings.last_index_byte(r, '/')
		testing.expectf(t, seen[slash < 0 ? "" : r[:slash]], "%s: its folder came first", r)
		seen[r] = true
	}
	testing.expectf(t, brels[0] == "a" && brels[1] == "a/b", "folders first: %v", brels[:min(3, len(brels))])
	testing.expect(t, strings.contains(text, "README.md"), "README.md in the text")
	// "/" and the home folder: no walk, nothing listed
	_, r := view("/", {})
	testing.expect_value(t, len(r), 0)
	saved_home := os.get_env("HOME", context.temp_allocator)
	defer os.set_env("HOME", saved_home)
	os.set_env("HOME", small)
	_, r = view(small, {})
	testing.expectf(t, len(r) == 0, "$HOME: nothing listed: %v", r)
	_, r = view(small, {}, .Sessions, "palette")
	testing.expect_value(t, len(r), 0)
	os.set_env("HOME", big)
	_, r = view(small, {})
	testing.expect_value(t, len(r), 6)
}

@(private = "file")
slice_eq :: proc(a, b: []string) -> bool {
	if len(a) != len(b) do return false
	for x, i in a do if x != b[i] do return false
	return true
}

// W15 parity projections: what the Lua desk's restored controls send must be in the view, and
// nothing new leaks. sessions: a row's pi session id, hidden, the Bridge's view and sort; tabs: an
// agent tab's reload ("update": an older pi than the one on disk; "" for a shell), its pending
// comments (texts redacted for a browser) and, in the window's scope only, Continue elsewhere's
// pi_handoff arguments (to a machine that takes one, never one that does not); settings.updates:
// dismissed and why it failed (redacted); files.root: the window's only.
@(test)
ui_view_w15_parity :: proc(t: ^testing.T) {
	s := uvt_state()
	os_ := &s.open_sessions[0]
	os_.pi_session_id = "pi-abc"
	s.sidebar.hidden_sessions = make([dynamic]string, context.temp_allocator)
	append(&s.sidebar.hidden_sessions, "pi-abc")
	s.sidebar.view = .Attention
	s.sidebar.sort[.Sessions] = .Name
	s.reload.pi_version = "2.0"
	os_.tabs[0].reload.version = "1.0"
	os_.comments = make([dynamic]Pending_Comment, context.temp_allocator)
	append(&os_.comments, Pending_Comment{id = 9, tab_id = 104, text = "look at /Users/someone/secret-path/repo/x.ts", file = "/Users/someone/secret-path/repo/x.ts", line = 5},
	       Pending_Comment{id = 10, source = .UI, text = "Review /Users/someone/secret-path/repo/layout"})
	// buildbox (online) takes a pi conversation and has a project of the same folder name; nuc does not take one
	s.settings.remote_machines = true
	ms := make([]Machine_View, 2, context.temp_allocator)
	ms[0] = {no = 2, name = "buildbox", status = .Online, pi_handoff = true, core_run = "run-1", target = "build-alias", job = .Copying}
	ms[1] = {no = 3, name = "nuc", status = .Online, pi_handoff = false, core_run = "run-2"}
	s.machines = ms
	s.machine_jobs = make([dynamic]Job_Row, context.temp_allocator)
	append(&s.machine_jobs, Job_Row{id = "remote", name = "Backup", machine = 2, owner_name = "Repo", running = true})
	append(&s.projects, Project{id = 2 << MACHINE_ID_SHIFT | 5, machine = 2, cwd = "/home/me/repo", label = "repo"})
	append(&s.projects, Project{id = 3 << MACHINE_ID_SHIFT | 6, machine = 3, cwd = "/home/me/repo", label = "repo"})
	s.live.update = {offered = true, dismissed = true, phase = .Failed, message = "could not write /Users/someone/secret-path/Deckhand.app"}
	s.layout.left_tab = .Files
	win, _ := uvt_all(&s, {}, nil)
	web, _ := uvt_all(&s, {web = true}, nil)
	// the palette matches a machine's ssh target from Settings' view, on this Mac only; workspaces never carries it
	testing.expect(t, strings.contains(win["settings"], `"target":"build-alias"`) && !strings.contains(web["settings"], "build-alias"), "match SSH target only on this Mac")
	testing.expect(t, !strings.contains(win["workspaces"], "build-alias") && !strings.contains(web["workspaces"], "build-alias"), "no ssh target in workspaces")
	for texts in ([]map[string]string{win, web}) {
		for sel, text in texts {
			_, err := json.parse_string(text, allocator = context.temp_allocator)
			testing.expectf(t, err == nil, "%s parses: %v", sel, err)
		}
		testing.expect(t, strings.contains(texts["workspaces"], `"action":"Cancel"`), "install jobs offer Cancel, never Connect")
		testing.expect(t, strings.contains(texts["workspaces"], `"launch_revision":`) && strings.contains(texts["workspaces"], `"machines_enabled":true`))
		testing.expect(t, strings.contains(texts["jobs"], `"remote":[{"id":"remote","machine":2,"name":"Backup"`))
		ss := texts["sessions"]
		testing.expectf(t, strings.contains(ss, `"view":"attention","sort":"name","show_hidden":false`), "the Bridge's view and sort: %s", ss)
		testing.expectf(t, strings.contains(ss, `"pi_session_id":"pi-abc","hidden":true`), "the row's id and hidden: %s", ss)
		tabs := texts["tabs"]
		testing.expectf(t, strings.contains(tabs, `"reload":"update"`), "the pi tab on an older pi: %s", tabs)
		testing.expectf(t, strings.contains(tabs, `"comment_list":[{"id":9,`), "the codex tab's comment: %s", tabs)
		testing.expect(t, strings.count(tabs, `"reload":""`) == 3, "the other tabs: no reload")
		testing.expectf(t, strings.contains(texts["settings"], `"offered":true,"dismissed":true,"message":"could not write `), "updates: %s", texts["settings"])
	}
	testing.expect(t, strings.contains(win["workspaces"], `"targets":[{"project_id":2199023255557,"label":"New session on buildbox in repo"`))
	testing.expect(t, strings.contains(win["sessions"], `"handoff":[{"project_id":1,"pi_session_id":"pi-abc","to_project_id":2199023255557`))
	for id in ([]string{"machine_add", "machine_login", "machine_install", "machine_linger", "machine_connect", "pi_handoff", "new_chat"}) {
		want := fmt.tprintf(`"%s":%v`, id, web_may_run(id, command_spec(id).who))
		for sel in ([]string{"workspaces", "status"}) do testing.expectf(t, strings.contains(web[sel], want), "%s: %s", sel, want)
	}
	for pair in ([][3]string{{"workspaces", "targets", "new_chat"}, {"sessions", "handoff", "pi_handoff"}, {"tabs", "handoff", "pi_handoff"}}) {
		sel, field, cmd := pair[0], pair[1], pair[2]
		key := fmt.tprintf(`"%s":[`, field)
		start := strings.index(win[sel], key)
		if !testing.expect(t, start >= 0, key) do continue
		array := win[sel][start:][:strings.index_byte(win[sel][start:], ']')+1]
		allowed := web_may_run(cmd, command_spec(cmd).who)
		testing.expectf(t, strings.contains(web[sel], key) == allowed && (!allowed || strings.contains(web[sel], array)), "%s: same %s iff allowed", sel, field)
	}
	testing.expectf(t, strings.contains(win["tabs"], `"handoff":[{"project_id":1,"pi_session_id":"pi-abc","to_project_id":2199023255557,"run":"run-1","folder":"/home/me/repo","machine":2,"label":"buildbox in repo"}]`), "Continue elsewhere: buildbox only: %s", win["tabs"])
	testing.expect(t, strings.count(win["tabs"], `"handoff":`) == 1, "only the pi tab")
	testing.expect(t, strings.contains(win["files"], `"root":`) && !strings.contains(web["files"], `"root":`), "files.root: the window's only")
	for sel in ([]string{"tabs", "settings", "sessions", "files"}) do testing.expectf(t, !strings.contains(web[sel], "secret-path"), "%s: no path for a browser: %s", sel, web[sel])
	testing.expect(t, strings.contains(win["tabs"], "secret-path/repo/x.ts") && strings.contains(win["settings"], "secret-path/Deckhand.app"), "the window's own scope keeps them")
	// the machine that takes it goes offline: no row (sometimes / always: the row came and went)
	ms[0].status, ms[0].job, ms[0].error = .Offline, .None, "ssh: Connection refused"
	again, _ := uvt_all(&s, {}, nil)
	browser, _ := uvt_all(&s, {web = true}, nil)
	testing.expect(t, strings.contains(again["settings"], `"raw":"ssh: Connection refused"`) && !strings.contains(browser["settings"], "ssh: Connection refused"))
	testing.expect(t, strings.contains(browser["settings"], `"why":"It refused the connection"`))
	testing.expectf(t, strings.contains(again["tabs"], `"handoff":[]`), "offline: no target: %s", again["tabs"])
	// remote machines off: none at all
	s.settings.remote_machines = false
	off, _ := uvt_all(&s, {}, nil)
	testing.expect(t, !strings.contains(off["tabs"], `"handoff"`), "Machines over SSH off: no handoff")
	// a comment whose text the browser sees shortened is marked redacted (the desk offers no Edit:
	// saving it would clobber its paths); one with no path, and the window's own, are not
	testing.expect(t, strings.contains(web["tabs"], `"file":"x.ts","line":5`))
	testing.expect(t, strings.contains(web["tabs"], `"session_comments":[{"id":10,"text":"Review layout"`))
	testing.expectf(t, strings.count(web["tabs"], `"redacted":true`) == 2, "the browser's shortened comment: %s", web["tabs"])
	testing.expect(t, !strings.contains(win["tabs"], `"redacted"`), "the window keeps the paths: nothing redacted")
	os_.comments[0].text, os_.comments[1].text = "make it blue", "center it"
	plain, _ := uvt_all(&s, {web = true}, nil)
	testing.expectf(t, !strings.contains(plain["tabs"], `"redacted"`), "no path: editable: %s", plain["tabs"])
	// a stale agent tab's Reload: Codex and Copilot "changed"; Antigravity never (the core refuses it)
	ct := &os_.tabs[3]
	ct.reload.stale = true
	for c in ([]struct {
		h:    Harness,
		want: string,
	}{{.Codex, `"reload":"changed"`}, {.Copilot, `"reload":"changed"`}, {.Agy, ""}}) {
		k := ct.kind.(Agent_Tab)
		k.harness = c.h
		ct.kind = k
		got, _ := uvt_all(&s, {}, nil)
		if c.want != "" {
			testing.expectf(t, strings.contains(got["tabs"], c.want), "%v stale: %s", c.h, got["tabs"])
		} else {
			testing.expectf(t, !strings.contains(got["tabs"], `"reload":"changed"`) && strings.count(got["tabs"], `"reload":""`) == 3, "%v: no reload bar: %s", c.h, got["tabs"])
		}
	}
}

@(test)
ui_view_history_and_usage :: proc(t: ^testing.T) {
	s := uvt_state()
	s.selected_project = 1
	s.sessions = make([dynamic]Session, context.temp_allocator)
	append(&s.sessions, Session{id = "saved", title = "Resume /secret-path/demo", harness = .Codex, path = "/secret-path/session"}, Session{id = "live"})
	s.open_sessions[0].pi_session_id = "live"
	s.chats = make([dynamic]Session, context.temp_allocator)
	append(&s.projects, Project{id = 3, group = .Chats})
	append(&s.chats, Session{id = "chat", path = "/secret-path/chat"})
	s.usage[0].today = {input = 4, output = 5, cache_read = 6, cache_write = 7, cost = 1.25}
	s.usage[0].models = uvt_slice([]Usage_Model_Totals{{model = "tiny", today = s.usage[0].today}})
	s.sidebar.folded[.Usage] = true
	s.usage[0].read_at = 1_799_996_400
	s.usage[0].via = .Status_Line
	s.usage[0].also = uvt_slice([]string{"/private/other-home"})
	local, _ := ui_view_json(&s, "usage", {usage_as_of = 1_800_000_000})
	for fact in ([]string{`"folded":true`, `"via":"status_line"`, `"also_count":1`, `"age":"1h ago"`, `"stale":true`, `"passed":true`}) do testing.expect(t, strings.contains(local, fact), fact)
	for hidden in ([]string{"other-home", "/Users/someone/secret-path", "ACCT-sekrit"}) do testing.expect(t, !strings.contains(local, hidden), hidden)
	for scope in ([]Ui_View_Scope{{}, {web = true}, {hub = true}}) {
		h, _ := ui_view_json(&s, "sessions", scope)
		testing.expect(t, strings.contains(h, `"history":[{"id":"saved"`) && strings.contains(h, `"chat_history":[{"id":"chat"`))
		testing.expect(t, !strings.contains(h, `"resume_id":"live"`))
		testing.expect(t, strings.contains(h, "/secret-path/") == (!scope.web && !scope.hub))
		u, _ := ui_view_json(&s, "usage", scope)
		testing.expect(t, strings.contains(u, `"totals":{"today":{"tokens":22`) && strings.contains(u, `"model":"tiny"`) && strings.contains(u, `"cost":1.25`))
	}
}

@(test)
ui_view_controls_and_ide :: proc(t: ^testing.T) {
	s := uvt_state()
	cp := uvt_cp()
	secret := "/Users/example/secret-path/fixture"
	cp.atlas.memory.items[0].text = secret
	cp.atlas.dismissed.entries = uvt_slice([]Atlas_Wire_Rejection{{id = "d1", summary = secret}})
	cp.atlas.notes_warning = secret
	cp.models = uvt_slice([]Pi_Model_Entry{{id = "example:model"}})
	cp.skills.native_skills = uvt_slice([]Atlas_Wire_Native_Skill{{name = "docs", source_path = secret}})
	cp.skills.deckhand_skills = uvt_slice([]Atlas_Wire_Deckhand_Skill{{name = "review", path = secret, status = "active"}})
	// Crew authoring gets only local inventory metadata, never prompts or account identities.
	shadow := uvt_slice([]Atlas_Wire_Subagent_Shadow{{pi_native_wins = true, account = "private-account"}})
	cp.profiles.profiles = uvt_slice([]Atlas_Wire_Subagent_Profile{{slug = "writer", project_path = secret, text = "private-prompt", default_text = "private-default", shadowed_by = shadow}})
	cp.profiles.custom_files = uvt_slice([]Atlas_Wire_Subagent_Custom_File{
		{name = "native-writer", path = secret, harness = "pi", account = "private-account", shadows = shadow, can_archive = true},
		{name = "read-only", harness = "copilot", can_archive = false},
	})
	cp.profiles.templates = uvt_slice([]Atlas_Wire_Subagent_Template{{id = "docs-writer", title = "Docs Writer"}})
	cp.profiles.archived = uvt_slice([]Atlas_Wire_Subagent_Profile{{slug = "former"}})
	cp.overlays.overlays = uvt_slice([]Ui_Cp_Overlay{{overlay_id = "o1", install_cmd = secret}})
	cp.plugins = make([dynamic]Ui_Cp_Plugin, context.temp_allocator)
	cp.mcp = make([dynamic]Ui_Cp_Mcp, context.temp_allocator)
	append(&cp.plugins, Ui_Cp_Plugin{"codex", secret, "checker", true})
	append(&cp.mcp, Ui_Cp_Mcp{"claude", secret, "tools", "stdio", secret})
	ui_cp_codex_mcp(&cp, "work", "[mcp_servers.demo]\ncommand = \"no_values\"\n[mcp_servers.demo.env]\n")
	s.settings.confirm[.Control][.Delete] = .Trusted
	s.settings.confirm_close[.Shell] = .Always
	s.settings.job_limits = {max_cost = 0.25, fail_pause = 4}
	s.settings.bell_off = {.Waiting}
	s.settings.pi_path = secret
	cp.harnesses = uvt_slice([]Ui_Cp_Harness{{}, cp.harnesses[1], {
		id = "codex", installed = true, shell_account = "Shell", accounts = uvt_slice([]string{"Shell", "Studio", "~/secret-path/config", "codex@example.test"}),
		launch_account = "codex@example.test", project_account = "codex@example.test",
		account_dirs = uvt_slice([]string{"/private/codex", "/private/studio", "", ""}),
	}})
	cp.harnesses[1].account_dirs = uvt_slice([]string{"/private/claude", "/private/work", "", ""})
	cp.harnesses[0] = {id = "agy", state = "too_old", agy_accounts = uvt_slice([]Agy_Account{
		{name = "default", label = "Personal", source = .Default, dir = "/private/profile-folder"},
		{name = "locked", label = "Shared", source = .Added, keyring = true, chosen = true},
		{name = "team", label = "Work", source = .Profile, models = 3},
		{name = "hidden", label = "user@example.test", source = .Added, dir = "~/private/home"},
	})}
	cp.outline = uvt_slice([]Ui_Outline_Symbol{{"entry", "fn", 3, 9, 0}})
	cp.search = uvt_slice([]Ui_Search_Match{{secret, "found", 17}})
	repo := Wt_Repo{default_branch = "main", checkouts = make([dynamic]Wt_Checkout, context.temp_allocator)}
	append(&repo.checkouts, Wt_Checkout{path = secret, branch = "feat", dirty = 2, merged = true, ahead = 4, behind = 3, locked = true, prunable = true, missing = true})
	append(&repo.checkouts, Wt_Checkout{path = "/merged", branch = "merged", merged = true})
	append(&repo.checkouts, Wt_Checkout{path = "/default", branch = "main", merged = true})
	repo.branches = make([dynamic]Wt_Branch, context.temp_allocator)
	append(&repo.branches, Wt_Branch{name = "parked", subject = "Last commit", ahead = 2, behind = 1}, Wt_Branch{name = "not-parked", checkout = true})
	cp.worktrees = &repo
	s.live.cleanups = uvt_slice([]Wt_Cleanup_Live{{path = "/merged", phase = "checking"}})
	r := Changes_Repo{root = secret, files = make([dynamic]Change_File, context.temp_allocator)}
	append(&r.files, Change_File{path = "code", status = 'M', staged = .Partly, unstaged = true, added = 7, removed = 2})
	cp.changes = &r
	o := &s.open_sessions[0]
	o.active_tab = 105
	append(&o.tabs, Tab{id = 105, kind = Changes_Tab{root = secret}})
	ct := &o.tabs[3].kind.(Agent_Tab)
	ct.held = make([dynamic]Claude_Held, context.temp_allocator)
	append(&ct.held, Claude_Held{1, secret, "Atlas"})
	o.tabs[3].live = {holder_lost = true, claude_status = "Hooks missing"}
	for scope in ([]Ui_View_Scope{{}, {web = true}, {hub = true}}) {
		local := !scope.web && !scope.hub
		// The worktree location cache survives this test and is read by later views.
		context.allocator = runtime.heap_allocator()
		views, _ := uvt_all(&s, scope, &cp)
		for sel, text in views {
			_, err := json.parse_string(text, allocator = context.temp_allocator)
			testing.expectf(t, err == nil && (local || !strings.contains(text, "secret-path")), "%s: valid and scoped", sel)
		}
		for want in ([]string{`"update_available":true`, `"model":""`, `"id":"writer"`, `"id":"former"`, `"name":"docs"`, `"id":"review"`, `"id":"o1"`, `"name":"checker"`, `"transport":"stdio"`, `"name":"demo"`, `"kind":"waiting","bell":false`, `"tab_kind":"shell","rule":"always"`, `"fail_pause":4`, `"max_cost":0.25`, `"id":"example:model"`}) {
			testing.expectf(t, strings.contains(views["settings"], want), "settings: %s", want)
		}
		testing.expect_value(t, strings.contains(views["settings"], `"class":"delete","mode":"trusted"`), local)
		for want in ([]string{`"subagent_project":"/Users/someone/secret-path/repo"`, `"id":"docs-writer"`, `"name":"native-writer"`, `"pi_native_wins":true`}) {
			testing.expect_value(t, strings.contains(views["settings"], want), local)
		}
		for hidden in ([]string{"profile-folder", "/private/claude", "/private/work", "/private/codex", "/private/studio", "private-account", "private-prompt", "private-default"}) do testing.expect(t, !strings.contains(views["settings"], hidden))
		for want in ([]string{`"id":"default","name":"Personal","is_default":false,"can_remove":false`, `"id":"locked","name":"Shared","is_default":true,"can_remove":false`, `"id":"team","name":"Work","is_default":false,"can_remove":true`}) {
			testing.expect_value(t, strings.contains(views["settings"], want), local)
		}
		if !local {
			for field in ([]string{`"claude_accounts":[{"id":"default","name":"default","is_default":false,"can_remove":true`,
				`"codex_accounts":[{"id":"Shell","name":"Shell","is_default":false,"can_remove":false`,
				`"id":"Studio","name":"Studio","is_default":false,"can_remove":true`,
				`"agy_accounts":[{"id":"Personal","name":"Personal","is_default":false,"can_remove":false`,
				`"id":"Work","name":"Work","is_default":false,"can_remove":true`}) {
				testing.expectf(t, strings.contains(views["settings"], field), "remote account metadata: %s", field)
			}
			testing.expect(t, !strings.contains(views["settings"], "@example.test"))
			testing.expect(t, strings.contains(views["settings"], `"account_hidden":true`))
		}
		settings, _ := json.parse_string(views["settings"], allocator = context.temp_allocator)
		native, present := settings.(json.Object)["subagent_native"].(json.Array)
		testing.expect_value(t, present, local)
		if local && testing.expect(t, len(native) == len(cp.profiles.custom_files)) {
			for row, i in native {
				can_archive, ok := row.(json.Object)["can_archive"].(json.Boolean)
				testing.expect(t, ok && can_archive == cp.profiles.custom_files[i].can_archive, "Crew archive eligibility follows the native file")
			}
		}
		for key in ([]string{"claude_accounts", "codex_accounts", "agy_accounts"}) {
			rows := settings.(json.Object)[key].(json.Array)
			testing.expect(t, len(rows) > 0)
			for row in rows {
				account := row.(json.Object)
				testing.expectf(t, "path" not_in account, "%s omits account paths even locally", key)
				if local do continue
				encoded, err := json.marshal(row, allocator = context.temp_allocator)
				testing.expect(t, err == nil)
				for hidden in ([]string{"@", "/", "~", "profile-folder", `"method":`, `"models":`}) {
					testing.expectf(t, !strings.contains(string(encoded), hidden), "%s omits %s", key, hidden)
				}
				for hidden in ([]string{"method", "models"}) do testing.expectf(t, hidden not_in account, "%s omits %s", key, hidden)
				for field in ([]string{"id", "name"}) do testing.expect(t, strings.index_any(account[field].(json.String), "@/~") < 0)
			}
		}
		for want in ([]string{`"status":{"model":`, `"dismissed_log":[{"id":"d1"`, `"body":`, `"archived":false`, `"notes_warning":`}) do testing.expectf(t, strings.contains(views["atlas"], want), "atlas: %s", want)
		for want in ([]string{`"held_texts":{"count":1`, `"holder_lost":true`, `"harness_warnings":["Hooks missing"]`}) do testing.expect(t, strings.contains(views["tabs"], want))
		testing.expect(t, strings.contains(views["files"], `"show_ignored":true`))
		if scope.web do for id in ([]string{"new_shell_tab", "new_claude_session", "changes_open", "worktree_session"}) {
			testing.expect_value(t, json_path(views["status"], fmt.tprintf("allowed.%s", id)), fmt.tprint(web_may_run(id, command_spec(id).who)))
		}
		for want in ([]string{`"ahead":4`, `"behind":3`, `"merged":true`, `"locked":true`, `"prunable":true`, `"missing":true`, `"worktree_switchable":false`, `"name":"parked"`, `"subject":"Last commit"`}) do testing.expectf(t, strings.contains(views["files"], want) == local, "worktree details: %s", want)
		testing.expect(t, !strings.contains(views["files"], "not-parked"))
		testing.expect_value(t, strings.count(views["files"], `"cleanable":true`), local ? 1 : 0)
		testing.expect_value(t, strings.contains(views["files"], `"cleanup":"checking"`), local)
		for want in ([]string{`"branch":"feat"`, `"name":"entry"`, `"line":17`, `"selected":105`, `"staged":true,"unstaged":true`, `"additions":7,"deletions":2`}) do testing.expectf(t, strings.contains(views["files"], want) == local, "files: %s", want)
	}
	cp.harnesses[2].accounts = cp.harnesses[2].accounts[:1]
	settings_one, _ := ui_view_json(&s, "settings", {}, &cp)
	testing.expect_value(t, json_path(settings_one, "codex_accounts.0.id"), "Shell")
	for p in ([]Project{{id = 1, temp = true}, {id = 1, machine = 1}, {id = 1, missing = true}, {id = 1, group = .Chats}}) {
		s.projects[0] = p
		s.projects[0].cwd = cp.workspace
		settings, _ := ui_view_json(&s, "settings", {}, &cp)
		testing.expect(t, !strings.contains(settings, `"subagent_project"`))
	}
}

// The main tab is the session's first, not its focused tab or the first tab in a pane.
@(test)
ui_view_main_tab :: proc(t: ^testing.T) {
	s := uvt_state()
	o := &s.open_sessions[0]
	o.active_tab = 101
	for scope in ([]Ui_View_Scope{{}, {web = true}}) {
		for kind in ([]string{"pi", "claude", "codex", "home", "files"}) {
			o.home = kind == "home"
			switch kind {
			case "pi", "home": o.agent, o.tabs[0].kind = .Pi, Pi_Tab{}
			case "claude", "codex": o.agent, o.tabs[0].kind = .Claude, Agent_Tab{harness = kind == "codex" ? .Codex : .Claude}
			case "files": o.agent, o.tabs[0].kind = .Files, Editor_Tab{}
			}
			tabs, _ := ui_view_json(&s, "tabs", scope)
			testing.expect_value(t, json_path(tabs, "main_tab"), kind == "files" ? "0" : "100")
			testing.expect_value(t, json_path(tabs, "home"), fmt.tprint(o.home))
		}
	}
}

// Counts come from the active project, never the selected project behind it.
// Switching work tabs leaves unrelated selectors byte-identical.
@(test)
ui_view_project_tabs :: proc(t: ^testing.T) {
	context.allocator = context.temp_allocator
	s, cp := uvt_state(), uvt_cp()
	s.selected_project = 2
	cp.jobs = uvt_slice([]Job_View{{id = "one", owner_project = 1}, {id = "other", owner_project = 2}})
	cp.harnesses[1].project_account = "work"
	cp.memory_projects = []Ui_Cp_Memory_Project{{id = 2, linked = true}}
	for web in ([]bool{false, true}) {
		scope := Ui_View_Scope{web = web}
		s.layout.left_tab = .Sessions
		before, _ := uvt_all(&s, scope, &cp)
		for part in ([]string{`"project_sessions":1`, `"project_jobs":1`, `"project_tools":2`}) do testing.expect(t, strings.contains(before["tabs"], part), part)
		testing.expect(t, strings.contains(before["settings"], `"project_account":"work"`))
		testing.expect_value(t, strings.contains(before["settings"], `"memory_projects":[{"id":2,`), !web)
		testing.expect_value(t, strings.contains(before["status"], `"set_project_memory_link":true`), !web)
		testing.expect_value(t, strings.contains(before["status"], `"memory_timeline":true`), !web)
		testing.expect_value(t, strings.contains(before["status"], `"memory_forget_block":true`), !web)
		if !web {
			hub_status, _ := ui_view_json(&s, "status", Ui_View_Scope{hub = true}, &cp)
			testing.expect(t, strings.contains(hub_status, `"memory_timeline":false`), "hub status refuses memory_timeline")
			testing.expect(t, strings.contains(hub_status, `"memory_forget_block":false`), "hub status refuses memory_forget_block")
		}
		testing.expect_value(t, strings.contains(before["tools"], "/repo/CLAUDE.md"), !web)
		s.layout.left_tab = .Project_Settings
		for sel in ([]string{"workspaces", "sessions", "tabs", "settings", "tools", "jobs"}) {
			x, _ := ui_view_json(&s, sel, scope, &cp)
			testing.expectf(t, x == before[sel], "%s changed on mode switch", sel)
		}
	}
	// Report, don't gate, time per projection of the fixed in-memory fixture.
	for sel in ([]string{"workspaces", "sessions", "tabs", "status", "files", "settings", "tools"}) {
		start := time.tick_now()
		for _ in 0 ..< 100 do ui_view_json(&s, sel, {}, &cp)
		fmt.printf("project tabs: %s %.2f us\n", sel, time.duration_microseconds(time.tick_since(start)) / 100)
	}
}

@(test)
ui_navigation_focus :: proc(t: ^testing.T) {
	s := uvt_state()
	s.focus_widget = "picker:new"
	s.live.machine = "Studio"
	s.machines[0].checklist = []Machine_Check{{id = "pi", state = .Missing}, {id = "codex", state = .Ok}}
	view, hash := ui_view_json(&s, "navigation", {web = true})
	testing.expect(t, strings.contains(view, `"focus_target":"new"`) && strings.contains(view, `"focus_widget":"picker"`))
	s.layout.right_width += 10
	_, after := ui_view_json(&s, "navigation", {web = true})
	testing.expect(t, after == hash && hash != 0)
	ws, _ := ui_view_json(&s, "workspaces", {web = true})
	testing.expect(t, strings.contains(ws, `"host":"Studio"`))
	testing.expect(t, strings.contains(ws, `"harnesses":{"pi":false,"claude":false,"codex":false}`))
	s.machines[0].codex = true
	ws, _ = ui_view_json(&s, "workspaces", {web = true})
	testing.expect(t, strings.contains(ws, `"harnesses":{"pi":false,"claude":false,"codex":true}`))
}

// The Dry Dock yard resumes a dock's indexed sessions from the shared library snapshot,
// so the yard (not only the finder or palette) starts and reads it; other pages do not.
@(test)
ui_library_dock_yard :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	base := tk_dir(t, "yard")
	tk_env(t, "HOME", base)
	tk_env(t, "DECKHAND_DATA_DIR", base)
	s := uvt_state()
	s.focus_widget = ""
	cp := uvt_cp()
	for web in ([]bool{false, true}) {
		cache: Ui_Library
		scope := Ui_View_Scope{web = web, library = &cache}
		s.layout.left_tab = .Jobs
		ui_library_request(&cache, &s, &cp, web)
		testing.expect(t, cache.worker == nil, "no scan away from the yard")
		idle, _ := ui_view_json(&s, "library", scope)
		testing.expect_value(t, idle, "{}")
		s.layout.left_tab = .Docks
		ui_library_request(&cache, &s, &cp, web)
		testing.expect(t, cache.worker != nil, "the yard starts a scan")
		loading, _ := ui_view_json(&s, "library", scope)
		testing.expect_value(t, loading, `{"loading":true}`)
		testing.expect(t, ui_library_poll(&cache, wait = true))
		ready, _ := ui_view_json(&s, "library", scope)
		testing.expect(t, strings.contains(ready, `"history"`), ready)
		hub, _ := ui_view_json(&s, "library", {web = web, library = &cache, hub = true})
		testing.expect_value(t, hub, "{}")
		ui_library_free(&cache)
	}
}

when TEST_HOOKS && ODIN_TEST {
	@(private = "file")
	library_temp_frees: int

	// Only arena destruction frees the first temp block. Observe its real
	// deallocation, not a rewind or the worker returning. The scan outlives join.
	@(private)
	library_watch_temp_free :: proc(x: ^Library_Scan) {
		block := runtime.global_default_temp_allocator_data.arena.curr_block
		if block == nil do return
		for block.prev != nil do block = block.prev
		original := new(runtime.Allocator, virtual.arena_allocator(&x.arena))
		original^ = block.allocator
		block.allocator = {proc(raw: rawptr, mode: runtime.Allocator_Mode, size, align: int, old: rawptr, n: int, loc := #caller_location) -> ([]byte, runtime.Allocator_Error) {
			a := (^runtime.Allocator)(raw)
			data, err := a.procedure(a.data, mode, size, align, old, n, loc)
			if mode == .Free && err == nil do sync.atomic_add(&library_temp_frees, 1)
			return data, err
		}, original}
	}
}

// A launch catalog is immutable between scans. Private paths never enter a
// browser or hub selector, and an old scan cannot cross account scopes.
@(test)
ui_library_worker :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	base := tk_dir(t, "launch")
	tk_env(t, "HOME", base)
	tk_env(t, "DECKHAND_DATA_DIR", base)
	for dir in ([]string{"main/added", "main/projects/new", "Code/sample", "Code/.skip"}) do testing.expect(t, tk_write(fmt.tprintf("%s/%s/.git/HEAD", base, dir), "ref: refs/heads/feature/billing\n"))
	project := fmt.tprintf("%s/main/added", base)
	s := uvt_state()
	s.settings.home_dir = fmt.tprintf("%s/main", base)
	s.projects[0].cwd = project
	s.focus_widget = "picker:add_project"
	cache: Ui_Library
	defer ui_library_free(&cache)
	cp := uvt_cp()
	account, mirror := uvt_mirror(t, base, &cp)
	imported :: UVT_MIRROR
	db, why := sq.open_readwrite(memory_db_path())
	if !testing.expect(t, why == "", why) do return
	defer sq.close(db)
	why = sq.exec(db, fmt.tprintf(`CREATE TABLE sources (path,project_path,harness,title,session_id,mtime_ns,kind,is_subagent,account_id);
		INSERT INTO sources VALUES ('/transcripts/2026_saved.jsonl','%s','pi','Rebuild','sess_1234567890abcdef',1000000000,'transcript',0,''),
		('/transcripts/aaaaaaaa.jsonl','%s','claude','Other account','sess_fedcba9876543210',0,'transcript',0,'other'),
		('/transcripts/2026_side.jsonl','%s','pi','Sidechain','sess_1234567890000000',0,'transcript',1,''),
		('%s','%s','claude','Import','sess_1234567890000001',0,'transcript',0,'%s');`, project, project, project, mirror, project, account))
	if !testing.expect(t, why == "", why) do return
	for web in ([]bool{false, true}) {
		ui_library_request(&cache, &s, &cp, web)
		scope := Ui_View_Scope{web = web, library = &cache}
		loading, _ := ui_view_json(&s, "library", scope)
		testing.expect_value(t, loading, `{"loading":true}`)
		testing.expect(t, ui_library_poll(&cache, wait = true))
		text, hash := ui_view_json(&s, "library", scope)
		text = strings.clone(text, context.temp_allocator)
		testing.expectf(t, strings.contains(text, `"1":"feature/billing"`) && strings.contains(text, `"id":"saved"`) && strings.contains(text, `"title":"Rebuild"`), "%s", text)
		testing.expect(t, !strings.contains(text, "Sidechain") && !strings.contains(text, "transcripts") && !strings.contains(text, ".skip"))
		testing.expect(t, strings.contains(text, "Other account") == !web)
		testing.expect(t, strings.contains(text, `"bridge_mirrors":{"legacy-mirror":true}`) && strings.contains(text, `"title":"Import"`) && !strings.contains(text, "req_syn_") && !strings.contains(text, account), "only Quick switch filters legacy mirrors")
		for folder in ([]string{"Code/sample", "projects/new", base}) do testing.expect(t, strings.contains(text, folder) == !web, folder)
		testing.expect(t, !strings.contains(text, "main/added"))
		ui_library_request(&cache, &s, &cp, web)
		testing.expect(t, cache.worker == nil, "warm cache")
		again, h := ui_view_json(&s, "library", scope)
		testing.expect(t, hash == h && again == text && hash == ui_view_hash(text))
		refused, _ := ui_view_json(&s, "library", {library = &cache, hub = true})
		testing.expect_value(t, refused, "{}")
		// Even an indexed-only row (another project or outside MAX_SESSIONS)
		// must follow live visibility and pin changes without a disk scan.
		append(&s.sidebar.hidden_sessions, "saved")
		append(&s.sidebar.pinned_sessions, "first", "saved")
		s.focus_widget = "picker:projects"
		ui_library_request(&cache, &s, &cp, web)
		marked, _ := ui_view_json(&s, "library", scope)
		testing.expect(t, cache.worker == nil && strings.contains(marked, `"id":"saved"`) && strings.contains(marked, `"hidden":true`) && strings.contains(marked, `"pin_index":1`), marked)
		testing.expect(t, !strings.contains(marked, "Code/sample"), "repository paths stay on Add project")
		clear(&s.sidebar.hidden_sessions)
		clear(&s.sidebar.pinned_sessions)
		s.focus_widget = "picker:add_project"
		ui_library_request(&cache, &s, &cp, web)
		unmarked, _ := ui_view_json(&s, "library", scope)
		testing.expect(t, cache.worker == nil && cache.repos.worker == nil && unmarked == text, "both caches stay warm after switching pages")
		// Exercise repeated cold refreshes, including both independent native
		// workers. Each must retire its pending snapshot and leave identical JSON.
		when TEST_HOOKS && ODIN_TEST do sync.atomic_store(&library_temp_frees, 0)
		for _ in 0..<32 {
			runtime.DEFAULT_TEMP_ALLOCATOR_TEMP_GUARD()
			cache.at, cache.repos.at = {}, {}
			ui_library_request(&cache, &s, &cp, web)
			testing.expect(t, ui_library_poll(&cache, wait = true))
			testing.expect(t, cache.pending == nil && cache.repos.pending == nil)
			cold, _ := ui_view_json(&s, "library", scope)
			testing.expect_value(t, cold, text)
		}
		when TEST_HOOKS && ODIN_TEST do testing.expect_value(t, sync.atomic_load(&library_temp_frees), web ? 32 : 64)
		for sel in ([]string{"library", "navigation", "workspaces", "sessions", "actions"}) {
			if sel == "actions" && !web do continue // the native action table has its own window benchmark
			if sel == "actions" do s.focus_widget = "palette"
			start := time.tick_now()
			for _ in 0..<100 {
				runtime.DEFAULT_TEMP_ALLOCATOR_TEMP_GUARD()
				ui_view_json(&s, sel, scope, &cp)
			}
			fmt.printfln("PERF launch %s web=%v %.3f us/view", sel, web, time.duration_microseconds(time.tick_since(start))/100)
			s.focus_widget = "picker:add_project"
		}
	}
	// Switching to a project with an unindexed disk row must refresh the warm
	// cache. The account itself can be an alias; never follow a transcript link.
	alias := fmt.tprintf("%s/alias", base)
	testing.expect(t, os.symlink(account, alias) == nil)
	cp.harnesses[1].chosen_dir = alias
	cp.harnesses[1].account_dirs = uvt_slice([]string{alias})
	s.focus_widget = "palette"
	ui_library_request(&cache, &s, &cp, false)
	testing.expect(t, ui_library_poll(&cache, wait = true))
	path := fmt.tprintf("%s/projects/another/disk-copy.jsonl", alias)
	testing.expect(t, tk_write(path, imported))
	s.claude_disk = make([dynamic]Claude_Disk, context.temp_allocator)
	append(&s.claude_disk, Claude_Disk{id = "disk-copy", path = path, harness = .Claude, listed = true})
	ui_library_request(&cache, &s, &cp, false)
	testing.expect(t, ui_library_poll(&cache, wait = true))
	result, _ := ui_view_json(&s, "library", {library = &cache})
	testing.expect(t, strings.contains(result, `"disk-copy":true`), "new disk mirror under an account alias")
	// Records beyond the head still need to be complete, including the last one.
	long := strings.concatenate({imported, strings.repeat(`{"type":"attachment"}`+"\n", 4000, context.temp_allocator)}, context.temp_allocator)
	// Only a known SDK prompt can still be a mirror, in the head or a later chunk.
	prompt :: `"promptId":"prompt","message":{"role":"user"}}`+"\n"
	sdk :: `{"type":"user","entrypoint":"sdk-ts",` + prompt
	for tail in ([]string{
		sdk, `{"type":"user"`, "{\n" + sdk,
		`{"type":"user",` + prompt,
		`{"type":"user","entrypoint":"",` + prompt,
		`{"type":"user","entrypoint":false,` + prompt,
		`{"type":"user","entrypoint":"unknown",` + prompt,
		`{"type":"user","entrypoint":"cli",` + prompt,
	}) {
		short := strings.concatenate({imported, tail}, context.temp_allocator)
		testing.expect(t, claude_bridge_mirror(short) == (tail == sdk), tail)
		testing.expect(t, tk_write(path, strings.concatenate({long, tail}, context.temp_allocator)))
		s.claude_disk[0].modified = time.now()
		ui_library_request(&cache, &s, &cp, false)
		testing.expect(t, ui_library_poll(&cache, wait = true))
		view, _ := ui_view_json(&s, "library", {library = &cache})
		testing.expect(t, strings.contains(view, `"disk-copy":true`) == (tail == sdk), tail)
	}
	// An interactive prompt after the bounded head makes a real session. A
	// second, untouched copy with the same ID must not hide it either.
	later := strings.concatenate({long,
		`{"type":"user","entrypoint":"cli","promptId":"real","message":{"role":"user"}}`+"\n"}, context.temp_allocator)
	testing.expect(t, tk_write(path, later))
	s.claude_disk[0].modified = time.now()
	second := fmt.tprintf("%s/projects/another/legacy-mirror.jsonl", account)
	testing.expect(t, tk_write(second, later))
	append(&s.claude_disk, Claude_Disk{id = "legacy-mirror", path = second, harness = .Claude, listed = true})
	ui_library_request(&cache, &s, &cp, false)
	testing.expect(t, ui_library_poll(&cache, wait = true))
	visible, _ := ui_view_json(&s, "library", {library = &cache})
	testing.expect(t, !strings.contains(visible, `"bridge_mirrors"`), "keep resumed sessions even with duplicate IDs")
	// The index still says mtime=0. Resume its copy outside Deckhand and leave
	// the project: the duplicate can no longer rescue it from a stale verdict.
	clear(&s.claude_disk)
	ui_library_request(&cache, &s, &cp, false)
	testing.expect(t, ui_library_poll(&cache, wait = true))
	before, _ := ui_view_json(&s, "library", {library = &cache})
	testing.expect(t, strings.contains(before, `"legacy-mirror":true`))
	testing.expect(t, tk_write(mirror, later))
	s.selected_project += 1
	ui_library_request(&cache, &s, &cp, false)
	testing.expect(t, ui_library_poll(&cache, wait = true))
	after, _ := ui_view_json(&s, "library", {library = &cache})
	testing.expect(t, !strings.contains(after, `"bridge_mirrors"`), "a stale index cannot hide an externally resumed session")
}

// No default chosen: the configured last-used account precedes the shell
// default. An explicit global default outranks history. Without it, project history wins.
@(test)
project_launch_account :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	home := tk_dir(t, "launch-account")
	tk_env(t, "HOME", home)
	tk_env(t, "DECKHAND_DATA_DIR", fmt.tprintf("%s/data", home))
	tk_env(t, "CLAUDE_CONFIG_DIR", fmt.tprintf("%s/default", home))
	tk_env(t, "PATH", "/usr/bin:/bin")
	for label in ([]string{"Work", "Other"}) {
		dir := fmt.aprintf("%s/private-%s", home, label)
		os.make_directory_all(dir)
		append(&state.settings.claude_accounts, Claude_Account_Setting{dir = dir, label = label, added = true})
	}
	state.settings.claude_account_last = state.settings.claude_accounts[0].dir
	append(&state.projects, Project{id = 1, cwd = "/project"})
	state.selected_project = 1
	for label, step in ([]string{"Work", "Other", "Other", "Work"}) {
		if step == 1 do state.settings.claude_account_default = state.settings.claude_accounts[1].dir
		if step == 3 do state.settings.claude_account_default, state.settings.claude_account_last = "", state.settings.claude_accounts[1].dir
		if step == 2 do append(&state.claude_history, Agent_Record{harness = .Claude, project = "/project", account = state.settings.claude_accounts[0].dir})
		testing.expect_value(t, claude_account_pick(&state.projects[0], .Claude), fmt.tprintf("%s/private-%s", home, label))
		cp := ui_control_plane_gather(atlas = false, settings = false)
		for web in ([]bool{false, true}) {
			text, _ := ui_view_json(&state, "settings", {web = web}, &cp)
			testing.expectf(t, strings.contains(text, fmt.tprintf(`"launch_account":%q`, label)), "expected %s launch account", label)
			testing.expect(t, !strings.contains(text, "private-"), "no account directory")
		}
	}
}

// A long conversation cannot crowd other matching chats out of the first
// fifty, and only the local and paired UIs may ask, in their own scope.
@(test)
search_chats_scope :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	base := tk_dir(t, "search-chats")
	tk_env(t, "HOME", base)
	tk_env(t, "DECKHAND_DATA_DIR", base)
	cmd, why := parse_command_ui(`{"type":"search_chats","project_id":42,"query":"windmill","serial":7}`, context.temp_allocator)
	if !testing.expect(t, why == "", why) do return
	for caller in ([]Caller{{kind = .UI, hub = true}, {kind = .Script}, {kind = .Control}, {kind = .Internal}, {kind = .Mod, mod_caps = MOD_CAPS_ALL}}) {
		testing.expect_value(t, run_command(cmd, caller).error, "not allowed for this caller")
	}
	append(&state.projects, Project{id = 42, cwd = strings.clone(base)})
	testing.expect(t, !run_command(cmd, {kind = .UI}).ok, "not a Chats folder")
	state.projects[len(state.projects)-1].group = .Chats
	db, err := sq.open_readwrite(memory_db_path())
	if !testing.expect(t, err == "", err) do return
	defer sq.close(db)
	err = sq.exec(db, fmt.tprintf(`CREATE TABLE sources (path,project_path,harness,title,session_id,mtime_ns,kind,is_subagent,account_id);
		CREATE TABLE chunks (source_path,role);
		CREATE VIRTUAL TABLE transcript_fts USING fts5(title,body);
		WITH RECURSIVE ids(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM ids WHERE n < 53)
		INSERT INTO sources SELECT n, CASE WHEN n=53 THEN '/other' ELSE '%s' END,
		CASE WHEN n=52 THEN 'claude' ELSE 'pi' END,'Chat','sess_'||printf('%%016x',n),n,'transcript',0,CASE WHEN n=52 THEN 'other' ELSE '' END FROM ids;
		WITH RECURSIVE ids(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM ids WHERE n < 80)
		INSERT INTO chunks SELECT 1,'user' FROM ids;
		INSERT INTO chunks SELECT path,'assistant' FROM sources;
		INSERT INTO transcript_fts(rowid,title,body) SELECT rowid,'Chat','private windmill' FROM chunks;`, base))
	if !testing.expect(t, err == "", err) do return
	for web in ([]bool{false, true}) {
		r := run_command(cmd, {kind = .UI, web = web})
		if !testing.expect(t, r.ok, r.error) do continue
		data: struct {serial: int, hits: []struct {session_id: string}}
		decoded, _ := atlas_wire_decode(r.data, &data)
		testing.expect(t, decoded && data.serial == 7 && len(data.hits) == 50, r.data)
		seen := make(map[string]bool, context.temp_allocator)
		for hit in data.hits do seen[hit.session_id] = true
		testing.expect(t, len(seen) == 50 && !seen["sess_0000000000000035"] && seen["sess_0000000000000034"] == !web)
		testing.expect(t, !strings.contains(r.data, "private") && !strings.contains(r.data, base))
	}
	// Real UI requests get a pending reply and precisely one private result.
	@(static) completed: int
	completed = 0
	old := window.test_event
	defer window.test_event = old
	window.test_event = proc(ev: Event) {
		if f, ok := ev.(Finished_Event); ok && f.request_id == 7007 && f.private && f.result.ok && strings.contains(f.result.data, `"serial":7`) do completed += 1
	}
	defer async_job_pool_shutdown(&chat_search_pool)
	r := run_command(cmd, {kind = .UI}, request_id = 7007)
	testing.expect(t, r.ok && r.pending && completed == 0)
	if !testing.expect(t, async_job_pool_wait(&chat_search_pool)) do return
	memory_sync_tick()
	testing.expect_value(t, completed, 1)
}

// The launch matrix counts resolved tools, not installed definitions. Tab evidence is
// distinct from configured defaults; even a local shared view never receives flags.
@(test)
ui_settings_harness_matrix :: proc(t: ^testing.T) {
	context.allocator = tk_detached(t)
	home := tk_dir(t, "settings-matrix")
	tk_env(t, "HOME", home)
	tk_env(t, "DECKHAND_DATA_DIR", fmt.tprintf("%s/data", home))
	tk_env(t, "PATH", "/usr/bin:/bin")
	saved_flags := state.settings.harness_flags
	defer state.settings.harness_flags = saved_flags
	state.settings.harness_flags[.Pi] = strings.clone("--model PRIVATE_DEFAULT --offline --thinking high", context.temp_allocator)
	state.settings.harness_flags[.Codex] = strings.clone("--model obsolete --no-such-flag", context.temp_allocator)
	for tc in ([][3]string{{"ollama/qwen2.5:7b", "ollama/qwen2.5:7b", ""}, {"ollama/qwen2.5:7b:high", "ollama/qwen2.5:7b", "high"}}) {
		_, model, thinking := harness_flag_summary(.Pi, {"--model", tc[0]})
		testing.expect_value(t, model, tc[1])
		testing.expect_value(t, thinking, tc[2])
	}
	for tc in ([]struct {h: Harness, flags: string}{
		{.Pi, "--model demo:high --offline"}, {.Claude, "--model=demo --effort high"},
		{.Codex, `-mdemo -c 'model_reasoning_effort="high"'`}, {.Agy, "--model demo --effort high"}, {.Copilot, "--model demo --reasoning-effort high"},
	}) {
		args, _ := flags_split(tc.flags)
		count, model, thinking := harness_flag_summary(tc.h, args)
		testing.expectf(t, count == 2 && model == "demo" && thinking == "high", "%v: model and thinking", tc.h)
	}
	cp := ui_control_plane_gather(atlas = false, settings = false)
	s := uvt_state()
	s.open_sessions[0].active_tab = 100
	for &h in cp.harnesses {
		for kind in Cap_Kind {
			row, _ := harness_caps_row(h.id, kind)
			if row.ops & {.Local_Activate, .Session_Select} == {} do testing.expect_value(t, h.global_tools[kind], 0)
		}
		if h.id == "codex" do testing.expect(t, h.flag_count == 0, "a rejected saved line does not launch")
		if h.id == "pi" || h.id == "claude" do testing.expect_value(t, h.global_tools[.Subagents], len(SUBAGENT_ROLES))
	}
	for web in ([]bool{false, true}) {
		text, _ := ui_view_json(&state, "settings", {web = web}, &cp)
		for field in ([]string{`"flag_count":3`, `"instruction_mode":"inherit"`, `"global_tools":{"skills":`, `"subagents":`, `"extensions":`, `"mcp":`}) do testing.expect(t, strings.contains(text, field), field)
		testing.expect(t, !strings.contains(text, "PRIVATE_DEFAULT"))
		testing.expect(t, strings.contains(text, fmt.tprintf(`"can_manage_tools":%v`, !web)))
		for h in Harness do testing.expect(t, strings.contains(text, fmt.tprintf(`"id":"%s"`, enum_wire_name(h))))
	}
	for web in ([]bool{false, true}) {
		c := uvt_cp()
		c.applied = uv_applied_evidence(&c)
		s.open_sessions[0].active_tab = 100
		for sel, i in ([]string{"settings", "tabs", "tools"}) {
			start := thread_cpu_now()
			for _ in 0..<100 {
				runtime.DEFAULT_TEMP_ALLOCATOR_TEMP_GUARD()
				ui_view_json(&s, sel, {web = web}, &c)
			}
			budgets := [3]time.Duration{120 * time.Millisecond, 4 * time.Millisecond, 30 * time.Millisecond}
			perf_expect(t, fmt.tprintf("settings %s web=%v (100 views)", sel, web), thread_cpu_since(start), budgets[i])
		}
		tabs, _ := ui_view_json(&s, "tabs", {web = web}, &c)
		for field in ([]string{`"applied":{"tab":100`, `"model":"anthropic/opus"`, `"evidence":"stale"`, `"name":"AGENTS.md","source":"project"`, `"name":"review","source":"project"`}) do testing.expect(t, strings.contains(tabs, field), field)
		// Another tab reported a digest in this workspace. It changes the catalog,
		// but is not evidence that the focused tab loaded this skill.
		c.tools[0].project.runtime = .Confirmed_Loaded
		testing.expect_value(t, uv_applied_evidence(&c), c.applied)
		testing.expect(t, !strings.contains(c.applied, `"runtime"`))
		s.open_sessions[0].active_tab = 101
		other, _ := ui_view_json(&s, "tabs", {web = web}, &c)
		testing.expect(t, !strings.contains(other, `"applied"`), "a shell never inherits another tab's evidence")
		c.harness, c.harnesses[1].id = "codex", "codex"
		c.harnesses[1].account_dirs = uvt_slice([]string{"", "/Users/someone/secret-path/.codex"})
		c.applied = uv_applied_evidence(&c)
		s.open_sessions[0].active_tab = 104
		k := &s.open_sessions[0].tabs[3].kind.(Agent_Tab)
		k.args = uvt_slice([]string{"--model", "private-override"})
		codex, _ := ui_view_json(&s, "tabs", {web = web}, &c)
		testing.expect(t, strings.contains(codex, `"overrides":1,"account":"work"`) && !strings.contains(codex, "private-override"))
		if web do testing.expect(t, !strings.contains(codex, "secret-path"))
		c.harnesses[1].accounts[1] = "work@example.test"
		account, _ := ui_view_json(&s, "tabs", {web = web}, &c)
		testing.expect_value(t, strings.contains(account, `"account":"work@example.test"`), !web)
	}
}

// Next includes optional questions after the urgent tiers, without presenting
// a working agent as blocked. Visiting a row never changes the cycle.
@(test)
ui_attention_cycle :: proc(t: ^testing.T) {
	old := state
	defer state = old
	state = {}
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	for id in u64(1) ..= 6 {
		s := Open_Session{id = id, active_tab = id, tabs = make([dynamic]Tab, context.temp_allocator)}
		x := Tab{id = id, kind = Pi_Tab{}, status = .Running, agent = .Working, status_since = time.unix(i64(10-id), 0)}
		switch id {
		case 1, 5:
			x.action_items = make([dynamic]Action_Item, context.temp_allocator)
			append(&x.action_items, Action_Item{id = "q"})
		case 2: x.agent, x.unseen = .Idle, true
		case 3: x.agent = .Error
		case 4: x.waiting = true
		}
		append(&s.tabs, x)
		append(&state.open_sessions, s)
	}
	state.current_session = 6
	attention, _ := ui_view_json(&state, "attention", {web = true})
	testing.expect(t, strings.contains(attention, `"needing_you":5`) && strings.contains(attention, `"session_keys":[6,4,1,2,3,5]`), attention)
	optional := &state.open_sessions[0]
	testing.expect(t, open_row_shown(optional, nil), "a working question shows by default")
	for i in 0 ..< 3 {
		state.sidebar.only_waiting, state.sidebar.only_pinned = i == 1, i == 2
		state.sidebar.filter = i == 0 ? "no match" : ""
		testing.expect(t, !open_row_shown(optional, filter_words()), "an optional question respects an explicit filter")
		testing.expect(t, open_row_shown(&state.open_sessions[3], filter_words()), "a blocked session stays visible")
	}
	state.sidebar = {}
	order := [?]u64{4, 3, 2, 5, 1}
	for id, i in order {
		state.current_session = id
		for back in ([]bool{false, true}) {
			_, tab := next_needing_target(back)
			want := order[(i + len(order) + (back ? -1 : 1)) % len(order)]
			testing.expectf(t, tab != nil && tab.id == want, "from %d back=%v want %d", id, back, want)
		}
	}
	counts := fleet_tally()
	testing.expect_value(t, counts, Fleet{waiting = 1, errors = 1, unseen = 1, working = 3})
	for &s in state.open_sessions do if len(s.tabs[0].action_items) > 0 do s.tabs[0].action_items[0].status = .Answered_Pending
	testing.expect_value(t, fleet_tally(), counts)
	state.current_session = 2
	_, tab := next_needing_target()
	testing.expect(t, tab != nil && tab.id == 4, "queued answers are no longer destinations")
	for scope in ([]Ui_View_Scope{{}, {web = true}}) {
		text, _ := ui_view_json(&state, "sessions", scope)
		testing.expect(t, !strings.contains(text, `"question":true`), "queued answers clear the row")
	}
	state.open_sessions[0].tabs[0] = {kind = Shell_Tab{}, prog = {state = .Done}}
	state.open_sessions[5].tabs[0] = {kind = Shell_Tab{}, prog = {state = .Blocked}}
	for selector in ([]string{"tabs", "sessions"}) {
		text, _ := ui_view_json(&state, selector, {web = true})
		testing.expect(t, strings.contains(text, `"done":true`) && strings.count(text, `"waiting":true`) == 2, selector)
	}
	state.open_sessions[0] = state.open_sessions[1]
	resize(&state.open_sessions, 1)
	state.open_sessions[0].machine = 3
	state.machines = []Machine_View{{no = 3, status = .Offline}}
	for online in ([]bool{false, true}) {
		if online do state.machines[0].status = .Online
		for web in ([]bool{true, false}) {
			text, _ := ui_view_json(&state, "attention", {web = web})
			testing.expect(t, strings.contains(text, `"unseen":1`) && strings.contains(text, online ? `"needing_you":1` : `"needing_you":0`), text)
		}
	}
}

// A revision alone is not a selector input. Exercise in-place edits (including
// same-size strings and lists), both directions across the path boundary, and
// the transition from an eligible snapshot to a volatile one and back.
@(test)
ui_view_cache_twin :: proc(t: ^testing.T) {
	a := context.temp_allocator
	old, old_replica := state, replica_process
	defer state, replica_process = old, old_replica
	state = uvt_state()
	s := &state
	replica_process = true // a deterministic cached host name while live.machine is empty
	s.machines = nil
	s.selected_project = 1
	o := &s.open_sessions[0]
	o.tabs[0].panels, o.tabs[0].action_items = {}, {}
	o.active_tab = 100
	o.panes = make([dynamic]Pane, a)
	append(&o.panes, Pane{id = 1, active = 100})
	o.nodes = make([dynamic]Layout_Node, a)
	append(&o.nodes, Layout_Node{ratio = 0.5, a = 1, b = 2}, Layout_Node{leaf = true, pane = 1}, Layout_Node{leaf = true, pane = 2})
	s.notices.items = make([dynamic]Notice, a)
	append(&s.notices.items, Notice{id = 1, title = "a"})
	s.live.web.devices = uvt_slice([]Web_Device_Live{{name = "phone"}})
	append(&s.projects, Project{id = 3, group = .Chats, cwd = "/chat"})
	s.chats = make([dynamic]Session, a)
	for i in 0 ..< 300 do append(&s.chats, Session{id = fmt.tprintf("chat-%d", i), title = fmt.tprintf("Conversation %d", i)})
	s.sessions = make([dynamic]Session, a)
	append(&s.sessions, Session{id = "one", title = "left"})
	s.claude_disk = make([dynamic]Claude_Disk, a)
	append(&s.claude_disk, Claude_Disk{listed = true, id = "two"})
	s.claude_history = make([dynamic]Agent_Record, a)
	append(&s.claude_history, Agent_Record{id = "three", project = s.projects[0].cwd})
	s.sidebar.pinned_sessions, s.sidebar.hidden_sessions = make([dynamic]string, a), make([dynamic]string, a)
	c: Ui_View_Cache
	defer ui_view_cache_free(&c)
	cp: Ui_Control_Plane
	scope := Ui_View_Scope{cache = &c}
	selectors := []string{"sessions", "workspaces", "agents", "panes", "notifications", "navigation"}
	prior := make(map[string]u64, a)
	for sel in selectors {
		_, prior[sel] = ui_view_json(s, sel, scope, &cp)
	}
	when TEST_HOOKS && ODIN_TEST {before := ui_view_checked_hits}
	timed := scope
	timed.timed = true
	start := thread_cpu_now()
	for _ in 0 ..< 100 {
		s.version += 1
		for sel in selectors do ui_view_json(s, sel, timed, &cp)
	}
	perf_expect(t, "100 unrelated revisions of 300 chats", thread_cpu_since(start), 12*time.Millisecond)
	// The Mac and browser keep distinct sidebar filters and navigation even
	// when the same host cache is used for consecutive snapshots.
	device := web_device_key("cache-twin")
	defer viewport_drop(device)
	defer viewport_switch(0)
	when TEST_HOOKS && ODIN_TEST do testing.expect_value(t, ui_view_checked_hits, before)
	for step in 0 ..= 51 {
		target := "sessions"
		switch step {
		case 0: s.chats[299].title = "Conversation 999"
		case 1: s.chats[0].path = "/chat/first"
		case 2: s.sessions[0].title = "east"
		case 3: s.selected_project = 2
		case 4: s.claude_disk[0].listed = false
		case 5: s.claude_history[0].title = "renamed"
		case 6: append(&s.sidebar.pinned_sessions, "chat-0")
		case 7: append(&s.sidebar.hidden_sessions, "chat-0")
		case 8: o.pi_session_id = "chat-0"
		case 9: o.tabs[3].kind = Agent_Tab{session_id = "chat-1"}
		case 10: s.sidebar.filter = "term"
		case 11: s.sidebar.only_running = true
		case 12: s.settings.agent_name = "Guide"
		case 13: o.shown_at = 1_000_000_000
		case 14: o.active_tab = 101
		case 15: o.tabs[0].unseen = true
		case 16: s.current_session = 0
		case 17: s.home_open = true
		case 18: target = "workspaces"; s.projects[0].name = "name"
		case 19: target = "workspaces"; s.projects[0].missing = true
		case 20: target = "workspaces"; s.live.machine = "host"
		case 21: target = "workspaces"; s.sidebar.pinned_projects[0] = s.projects[1].cwd
		case 22: target = "panes"; o.focused_pane = 1
		case 23: target = "panes"; o.panes[0].active = 102
		case 24: target = "panes"; o.nodes[0].ratio = 0.6
		case 25: target = "agents"; o.tabs[0].kind = Pi_Tab{model = "other"}
		case 26: target = "agents"; o.tabs[0].waiting = true
		case 27: target = "agents"; cp.grants_error = "unavailable"
		case 28: target = "agents"; cp = uvt_cp()
		case 29: target = "agents"; cp = {}
		case 30: target = "notifications"; s.notices.items[0].read = true
		case 31: target = "notifications"; s.live.web.devices[0].linked = true
		case 32: target = "navigation"; s.focus_widget = "palette:open_file"
		case 33: target = "navigation"; s.layout.left_open = true
		case 34: target = "navigation"; s.layout.left_tab = .Docks
		case 35: scope.web = true
		case 36: scope.web, scope.hub = false, true
		case 37: scope.hub = false
		case 38: o.agent, o.pi_session_id = .Claude, "three"
		case 39: s.claude_history[0].title = "Live Claude title"
		case 40: s.claude_history[0].transcript = "/history/open.jsonl"
		case 41: s.sessions[0].harness = .Claude
		case 42: append(&s.claude_history, Agent_Record{id = "one", project = s.projects[1].cwd, harness = .Claude})
		case 43: s.claude_history[1].transcript = "/history/closed.jsonl"
		case 44: target = "workspaces"; s.live.machine = ""
		case 45: target = "navigation"; s.focus_widget = ""
		case 46: viewport_switch(device); s.layout.left_open = false
		case 47: viewport_switch(0)
		case 48: target = "agents"; o.tabs[0].waiting = false
		case 49: target = "agents"; o.tabs[0].prog.msg = "Build passed"
		case 50:
			target = "agents"
			o.tabs[0].action_items = make([dynamic]Action_Item, a)
			append(&o.tabs[0].action_items, Action_Item{status = .Open})
		case 51: target = "workspaces"; s.projects[1].group = .Chats
		}
		s.version += 1
		for sel in selectors {
			ref := scope
			ref.cache = nil
			want, wh := ui_view_json(s, sel, ref, &cp)
			got, gh := ui_view_json(s, sel, scope, &cp)
			testing.expectf(t, got == want && gh == wh, "edit %d (%s): %s differs from uncached", step, target, sel)
			if sel == target do testing.expectf(t, prior[sel] != gh, "edit %d must change %s", step, sel)
			prior[sel] = gh
			if sel == "sessions" {
				switch step {
				case 39: testing.expect(t, strings.contains(got, `"title":"Live Claude title"`))
				case 40: testing.expect(t, strings.contains(got, `"transcript":true,"title":"Live Claude title"`))
				case 42: testing.expect(t, strings.contains(got, `"resume_id":"one","record":true,"transcript":false`))
				case 43: testing.expect(t, strings.contains(got, `"resume_id":"one","record":true,"transcript":true`))
				case 46, 47: testing.expect_value(t, strings.contains(got, `"filter":"term"`), step == 47)
				}
			}
			if step == 44 && sel == "workspaces" do testing.expect(t, strings.contains(got, `"host":"mac"`))
		}
	}
	when TEST_HOOKS && ODIN_TEST {
		testing.expect(t, ui_view_checked_hits > before, "hit and checked the cache")
		fmt.printfln("view cache twin: %d checked hits", ui_view_checked_hits - before)
	}
}

// Occupy all eight fresh-session slots before the only machine that can
// accept a transcript. Continue still gets its own three choices and overflow.
@(test)
ui_view_continue_budget :: proc(t: ^testing.T) {
	s := uvt_state()
	s.settings.remote_machines = true
	s.open_sessions[0].pi_session_id = "local"
	s.machines = make([]Machine_View, 4, context.temp_allocator)
	for &m, i in s.machines {
		m = {no = u64(i + 1), name = fmt.tprintf("host%d", i + 1), status = .Online, pi_handoff = i == 3}
		for j in 1 ..= 4 {
			id, _ := id_pack(m.no, u64(j))
			append(&s.projects, Project{id = id, machine = m.no, cwd = fmt.tprintf("/work%d/repo", j)})
		}
	}
	for sel in ([]string{"sessions", "tabs"}) {
		view, _ := ui_view_json(&s, sel, {})
		testing.expectf(t, strings.count(view, `"label":"host4 in repo`) == 3, "%s: the eligible machine has its own budget", sel)
		testing.expectf(t, strings.contains(view, `"label":"and 1 more on host4"`), "%s: Continue overflow", sel)
	}
	for web in ([]bool{false, true}) {
		ws, _ := ui_view_json(&s, "workspaces", {web = web})
		testing.expect_value(t, strings.count(ws, `"can_continue":true`), 3)
		testing.expect(t, strings.contains(ws, `"label":"and 1 more on host4"`) && strings.contains(ws, `"label":"and 4 more on host4"`))
	}
}

// New session / Choose project / flags pickers discard library.history and must not kick off
// the memory.db scan; Projects and Add project still start it.
@(test)
ui_library_skips_new_session_picker :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	base := tk_dir(t, "libskip")
	tk_env(t, "HOME", base)
	tk_env(t, "DECKHAND_DATA_DIR", base)
	s := uvt_state()
	cp := uvt_cp()
	for focus in ([]string{"picker:new_session", "picker:choose", "picker:new_session_flags", "picker:new_claude_tab_flags"}) {
		s.focus_widget = focus
		cache: Ui_Library
		ui_library_request(&cache, &s, &cp, false)
		testing.expectf(t, cache.worker == nil, "%s must not start memory.db scan", focus)
		ui_library_free(&cache)
	}
	s.focus_widget = "picker:projects"
	cache: Ui_Library
	ui_library_request(&cache, &s, &cp, false)
	testing.expect(t, cache.worker != nil, "picker:projects still starts the scan")
	testing.expect(t, ui_library_poll(&cache, wait = true))
	ui_library_free(&cache)
}

// Select_Project in async mode (production) must not block the frame thread on scan_sessions or
// claude_disk_rescan, must keep the previously shown sessions until the worker completes, and must
// swap in the new project's sessions on select_project_scan_tick.
@(test)
select_project_async_keeps_last_sessions_and_populates_on_tick :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	base := tk_dir(t, "selasync")
	tk_env(t, "HOME", base)
	tk_env(t, "DECKHAND_DATA_DIR", base)
	p1_cwd := fmt.tprintf("%s/p1", base)
	p2_cwd := fmt.tprintf("%s/p2", base)
	p1_dir := fmt.tprintf("%s/s1", base)
	p2_dir := fmt.tprintf("%s/s2", base)
	for d in ([]string{p1_cwd, p2_cwd, p1_dir, p2_dir}) do os.make_directory(d)
	testing.expect(t, tk_write(fmt.tprintf("%s/2026-12-15T10-00-00-000Z_11111111-1111-1111-1111-111111111111.jsonl", p1_dir),
		fmt.tprintf("{{\"type\":\"session\",\"cwd\":\"%s\"}}\n", p1_cwd)))
	testing.expect(t, tk_write(fmt.tprintf("%s/2026-12-15T11-00-00-000Z_22222222-2222-2222-2222-222222222222.jsonl", p2_dir),
		fmt.tprintf("{{\"type\":\"session\",\"cwd\":\"%s\"}}\n", p2_cwd)))

	state = {}
	append(&state.projects, Project{id = 1, group = .Projects, cwd = p1_cwd, dir = p1_dir, name = "p1"})
	append(&state.projects, Project{id = 2, group = .Projects, cwd = p2_cwd, dir = p2_dir, name = "p2"})
	// Seed project 1 synchronously so state.sessions holds p1's session.
	select_project(state.projects[0])
	testing.expect_value(t, len(state.sessions), 1)
	testing.expect_value(t, state.sessions[0].id, "11111111-1111-1111-1111-111111111111")

	prev_async := select_project_async_in_tests
	select_project_async_in_tests = true
	defer {
		select_project_scan_wait()
		select_project_async_in_tests = prev_async
	}
	rescans_before := claude_disk_rescans
	r := run_command(Select_Project{project_id = 2})
	testing.expectf(t, r.ok, "Select_Project ok: %s", r.error)
	testing.expect_value(t, state.selected_project, u64(2))
	testing.expect_value(t, claude_disk_rescans, rescans_before)
	// Before the worker result is applied, the previously shown list is still intact.
	testing.expect_value(t, len(state.sessions), 1)
	testing.expect_value(t, state.sessions[0].id, "11111111-1111-1111-1111-111111111111")

	select_project_scan_wait()
	testing.expect_value(t, len(state.sessions), 1)
	testing.expect_value(t, state.sessions[0].id, "22222222-2222-2222-2222-222222222222")
}

// codex_version_run must not block the frame thread in async (production) mode; it returns ""
// immediately while the worker runs `codex --version` and caches the version once done.
@(test)
codex_version_async_does_not_block_frame_thread :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	base := tk_dir(t, "codexver")
	bin := fmt.tprintf("%s/codex", base)
	testing.expect(t, tk_write(bin, "#!/bin/sh\nsleep 0.15\necho \"codex-cli 0.199.0\"\n"))
	os.chmod(bin, {.Read_User, .Write_User, .Execute_User, .Read_Group, .Execute_Group, .Read_Other, .Execute_Other})
	prev_async := codex_version_async_in_tests
	codex_version_async_in_tests = true
	defer {
		for _ in 0 ..< 200 {
			if !codex_version_busy() do break
			time.sleep(10 * time.Millisecond)
		}
		codex_version_async_in_tests = prev_async
	}
	t0 := time.tick_now()
	v0 := codex_version_of(bin)
	dt := time.tick_since(t0)
	testing.expect_value(t, v0, "")
	testing.expectf(t, dt < 100 * time.Millisecond, "codex_version_of must not block (took %v)", dt)
	for _ in 0 ..< 200 {
		if !codex_version_busy() do break
		time.sleep(10 * time.Millisecond)
	}
	testing.expect_value(t, codex_version_of(bin), "0.199.0")
}

@(test)
harness_account_sign_in_projection :: proc(t: ^testing.T) {
	s: State
	cp := Ui_Control_Plane{gathered = true, has_project = true, harnesses = {
		{id = "codex", installed = true, accounts = {"Work"}, codex_login = {.Signed_Out}},
		{id = "agy", agy_accounts = {{name = "one", label = "One", sign_in = .Keychain}}},
	}}
	cp.harnesses[0].global_tools[.Prompts] = 3
	cp.harnesses[1].project_tools[.Prompts] = 2
	for web in ([]bool{false, true}) {
		text, _ := ui_view_json(&s, "settings", {web = web}, &cp)
		for field in ([]string{`"sign_in":"signed_out"`, `"sign_in":"keychain"`}) do testing.expect_value(t, strings.contains(text, field), !web)
		for count in ([]string{`"prompts":3`, `"prompts":2`}) do testing.expect(t, strings.contains(text, count))
	}
}

// Resource counter (review P2): the agents selector's bytes with N rows carrying a whole task and
// output, reported as a trend; it stays within what its rows may carry (PANEL_TASK_MAX and
// PANEL_OUTPUT_MAX each, plus the row's own fields), and a row's new output moves only it.
// Recorded: 155307 bytes with 24 rows, 6471 a row (output 15 lines / 2 KiB; it was 8663 at 4 KiB).
@(test)
ui_view_agents_bytes_with_row_details :: proc(t: ^testing.T) {
	s := uvt_state()
	pi := &s.open_sessions[0].tabs[0]
	pi.kind = Pi_Tab{}
	N :: 24
	rows := make([dynamic]Panel_Row, context.temp_allocator)
	task := strings.repeat("word ", PANEL_TASK_MAX / 5, context.temp_allocator)
	output := strings.repeat("line of output\n", PANEL_OUTPUT_MAX / 15, context.temp_allocator)
	for i in 0 ..< N do append(&rows, Panel_Row{id = fmt.tprintf("w%d", i), text = "● worker 12s", badge = "Running", clickable = true, task = task, output = output})
	pi.panels = make([dynamic]Panel, context.temp_allocator)
	append(&pi.panels, Panel{id = "subagents", title = "Subagents", rows = rows})
	_, base := uvt_all(&s, {web = true})
	text, _ := ui_view_json(&s, "agents", {web = true})
	per_row := len(text) / N
	log.infof("agents selector: %d bytes with %d rows (%d a row)", len(text), N, per_row)
	testing.expectf(t, len(text) <= N * (PANEL_TASK_MAX + PANEL_OUTPUT_MAX + 1024) + 64 * 1024, "agents %d bytes with %d rows", len(text), N)
	// one row's output changes: agents moves, nothing else does
	rows[3].output = "new line"
	_, moved := uvt_all(&s, {web = true})
	for sel in UI_VIEW_SELECTORS do testing.expectf(t, (moved[sel] != base[sel]) == (sel == "agents"), "%s moved: %v", sel, moved[sel] != base[sel])
}

// A window that gathers its own control plane (its core is older: no FEATURE_CONTROL_PLANE) runs no
// mods in its process: Atlas's Mods says so, never an empty list as if none were installed.
@(test)
ui_view_atlas_mods_in_an_older_cores_window :: proc(t: ^testing.T) {
	saved := replica_process
	defer replica_process = saved
	replica_process = true
	cp: Ui_Control_Plane
	cp.atlas = ui_control_plane_gather_atlas()
	text, _ := ui_view_json(&state, "atlas", {}, &cp)
	testing.expectf(t, json_path(text, "mods.error") != "" && json_path(text, "mods.items.#") == "0", "%s", text)
}

@(test)
ui_view_derived_rules :: proc(t: ^testing.T) {
	context.allocator = context.temp_allocator
	s: State
	cp: Ui_Control_Plane
	cache: Ui_View_Cache
	defer ui_view_cache_free(&cache)
	rows :: proc(t: ^testing.T, s: ^State, cp: ^Ui_Control_Plane, cache: ^Ui_View_Cache, selector: string, count: int) -> json.Array {
		text, _ := ui_view_json(s, selector, {web = true, cache = cache}, cp)
		ref, _ := ui_view_json(s, selector, {web = true}, cp)
		testing.expect_value(t, text, ref)
		v, err := json.parse_string(text, allocator = context.temp_allocator)
		assert(err == nil)
		if selector == "atlas" do v = v.(json.Object)["mods"]
		out := v.(json.Object)[selector == "sessions" ? "open" : "items"].(json.Array)
		testing.expect_value(t, len(out), count)
		return out
	}
	titles := []string{"alpha", "ALPHA", "", "Zulu", "Beta"}
	tiers := []string{"working", "done", "done", "needs_you", "needs_you"}
	ranks := []int{3, 2, 4, 1, 1}
	fleet := []int{3, 4, 9, 1, 2}
	names := []string{"repo · #1", "repo · #2", "repo", "Chats", "Chats", "org/repo"}
	for id, i in ([]u64{4, 2, 3, 1, 5}) {
		o := Open_Session{id = id, title = titles[i], shown_at = i < 2 ? 2_000_000_000 : 0}
		append(&o.tabs, Tab{id = id, kind = Pi_Tab{}, status = .Running, unseen = i == 1, waiting = i == 3})
		if i == 0 {
			o.tabs[0].agent = .Working
			append(&o.tabs[0].action_items, Action_Item{status = .Open})
		}
		if i == 4 do o.tabs[0].agent = .Error
		append(&s.open_sessions, o)
	}
	for v, i in rows(t, &s, &cp, &cache, "sessions", 5) {
		x := v.(json.Object)
		testing.expect_value(t, x["attention_tier"].(json.String), json.String(tiers[i]))
		testing.expect_value(t, x["attention_rank"].(json.Float), json.Float(ranks[i]))
		order, ok := x["sort_order"].(json.Object)
		testing.expect(t, ok)
		want := [5][4]int{{2, 2, 2, 4}, {1, 1, 4, 3}, {4, 4, 3, 5}, {3, 5, 5, 1}, {5, 3, 1, 2}}
		for key, j in ([]string{"recent", "name", "created", "attention"}) do testing.expect_value(t, order[key].(json.Float), json.Float(want[i][j]))
	}
	for v, i in rows(t, &s, &cp, &cache, "agents", 5) do testing.expect_value(t, v.(json.Object)["fleet_rank"].(json.Float), json.Float(fleet[i]))
	append(&s.projects, Project{id = 1, cwd = "/a/repo", label = "/a/repo"}, Project{id = 2, cwd = "/b/repo", label = "/b/repo"},
		Project{id = 3, machine = 2, cwd = "/a/repo", label = "/a/repo"}, Project{id = 4, group = .Chats, label = "Chats", cwd = "/x/Chats"},
		Project{id = 5, cwd = "/work/Chats", label = "/work/Chats"}, Project{id = 6, name = "org/repo", cwd = "/work/app", label = "/work/app"})
	append(&s.sidebar.hidden_projects, "/b/repo")
	for step in 0 ..< 2 {
		if step == 1 do append(&s.dry_docks, Dry_Dock{root_dir = "/a/repo"})
		for v, i in rows(t, &s, &cp, &cache, "workspaces", 6) {
			x := v.(json.Object)
			kind := i == 3 ? "chat" : i == 0 && step == 1 ? "dry_dock" : "project"
			testing.expect_value(t, x["kind"].(json.String), json.String(kind))
			testing.expect_value(t, x["listed"].(json.Boolean), json.Boolean(i != 1 && i != 3))
			testing.expect_value(t, x["display"].(json.String), json.String(names[i]))
		}
	}
	cp.atlas.mods.mods = []Atlas_Wire_Mod{{status = "disabled", hash = "new", approved_hash = "old"}, {status = "error"}, {status = "loaded", hash = "ok", approved_hash = "ok"}, {status = "disabled_blame"}, {status = "pending_approval"}, {status = "out_of_band"}}
	for v, i in rows(t, &s, &cp, &cache, "atlas", 6) {
		testing.expect_value(t, v.(json.Object)["waiting_approval"].(json.Boolean), json.Boolean(i == 0))
		testing.expect_value(t, v.(json.Object)["needs_you"].(json.Boolean), json.Boolean(i != 2))
	}
}

@(test)
ui_view_permission_level_and_confirm_sync :: proc(t: ^testing.T) {
	prev_settings := state.settings
	defer state.settings = prev_settings
	state.settings = {}
	_ = apply_permission_level_confirm_defaults(.Balanced)
	ui := Caller{kind = .UI}
	cp: Ui_Control_Plane

	confirm_mode :: proc(so: json.Object, caller, class: string) -> string {
		for entry in so["confirm_policy"].(json.Array) {
			eo := entry.(json.Object)
			if eo["caller"].(json.String) == caller && eo["class"].(json.String) == class {
				return eo["mode"].(json.String)
			}
		}
		return ""
	}
	item_value :: proc(so: json.Object, id: string) -> (string, bool) {
		for entry in so["items"].(json.Array) {
			eo := entry.(json.Object)
			if eo["id"].(json.String) == id {
				v, ok := eo["value"].(json.String)
				return v, ok
			}
		}
		return "", false
	}

	Case :: struct {
		level:        Permission_Level,
		wire:         string,
		lib_write:    string,
		settings_wr:  string,
		del_mode:     string,
	}
	CASES := [?]Case {
		{.Strict, "strict", "ask", "ask", "ask"},
		{.Balanced, "balanced", "auto", "ask", "ask"},
		{.Free, "free", "auto", "auto", "auto"},
	}
	for tc in CASES {
		testing.expect(t, run_command(Set_Permission_Level{level = tc.level}, ui).ok)
		text, _ := ui_view_json(&state, "settings", {}, &cp)
		v, err := json.parse_string(text, allocator = context.temp_allocator)
		testing.expect(t, err == nil, "settings JSON parses")
		so := v.(json.Object)
		safety := so["safety"].(json.Object)
		testing.expect_value(t, safety["permission_level"].(json.String), tc.wire)
		testing.expect_value(t, safety["permission_summary"].(json.String), PERMISSION_LEVEL_DESCRIPTIONS[tc.level])
		testing.expect(t, strings.has_prefix(safety["permission_summary"].(json.String), "Default behavior:"), "summary frames preset defaults")
		testing.expect_value(t, safety["trust_root_note"].(json.String), PERMISSION_TRUST_ROOT_NOTE)
		testing.expect_value(t, safety["dials_mixed"].(json.Boolean), json.Boolean(false))
		testing.expect_value(t, safety["confirm_overrides_custom"].(json.Boolean), json.Boolean(false))
		testing.expect_value(t, int(safety["confirm_overrides_count"].(json.Float)), 0)
		val, ok := item_value(so, "permission_level")
		testing.expect(t, ok && val == tc.wire, "permission_level item mirrors active level")
		for legacy in ([]string{"dial_mods", "dial_atlas_memory", "dial_atlas_skills"}) {
			_, has_legacy := item_value(so, legacy)
			testing.expectf(t, !has_legacy, "legacy %s absent from settings items", legacy)
		}
		testing.expect_value(t, confirm_mode(so, "control", "library_write"), tc.lib_write)
		testing.expect_value(t, confirm_mode(so, "control", "settings_write"), tc.settings_wr)
		testing.expect_value(t, confirm_mode(so, "control", "delete"), tc.del_mode)
	}

	// Free description honestly warns about permanent deletions and peer concurrency caps.
	free_desc := PERMISSION_LEVEL_DESCRIPTIONS[.Free]
	for needle in ([]string{"skill_purge", "adoption_purge", "subagent_profile_purge", "service_delete", "cannot be undone", "16 per owner / 32 global"}) {
		testing.expectf(t, strings.contains(free_desc, needle), "Free description includes %q", needle)
	}
	testing.expect(t, !strings.contains(strings.to_lower(free_desc, context.temp_allocator), "uncapped") || !strings.contains(strings.to_lower(free_desc, context.temp_allocator), "uncapped peers"), "Free description does not claim uncapped peers")

	// Mixed legacy dials: set_safety_dial leaves other dials at Free while permission_level becomes Strict.
	testing.expect(t, run_command(Set_Safety_Dial{area = .Mods, level = .Strict}, ui).ok)
	for scope in ([]Ui_View_Scope{{}, {web = true}}) {
		text, _ := ui_view_json(&state, "settings", scope, &cp)
		v, err := json.parse_string(text, allocator = context.temp_allocator)
		testing.expect(t, err == nil)
		so := v.(json.Object)
		safety := so["safety"].(json.Object)
		testing.expect_value(t, safety["permission_level"].(json.String), "strict")
		testing.expect_value(t, safety["dial_mods"].(json.String), "strict")
		testing.expect_value(t, safety["dial_atlas_memory"].(json.String), "free")
		testing.expect_value(t, safety["dial_atlas_skills"].(json.String), "free")
		testing.expect_value(t, safety["dials_mixed"].(json.Boolean), json.Boolean(true))
		if !scope.web {
			testing.expect_value(t, confirm_mode(so, "control", "library_write"), "ask")
		}
	}

	// Normalizing mixed dials with Set_Permission_Level to the ALREADY-active level returns changed=true and syncs all 3 dials.
	res, changed := apply_set_permission_level(Set_Permission_Level{level = .Strict})
	testing.expect(t, res.ok && changed, "apply_set_permission_level normalizes mixed dials even when permission_level matches")
	testing.expect(t, state.settings.dial_mods == .Strict && state.settings.dial_atlas_memory == .Strict && state.settings.dial_atlas_skills == .Strict)
	{
		text, _ := ui_view_json(&state, "settings", {}, &cp)
		v, err := json.parse_string(text, allocator = context.temp_allocator)
		testing.expect(t, err == nil)
		safety := v.(json.Object)["safety"].(json.Object)
		testing.expect_value(t, safety["dials_mixed"].(json.Boolean), json.Boolean(false))
		testing.expect_value(t, safety["confirm_overrides_custom"].(json.Boolean), json.Boolean(false))
	}

	// Custom confirmation override (Strict + Control Delete = Auto) sets confirm_overrides_custom=true on both macOS and web.
	testing.expect(t, run_command(Set_Confirm_Policy{caller = .Control, class = .Delete, mode = .Auto}, ui).ok)
	for scope in ([]Ui_View_Scope{{}, {web = true}}) {
		text, _ := ui_view_json(&state, "settings", scope, &cp)
		v, err := json.parse_string(text, allocator = context.temp_allocator)
		testing.expect(t, err == nil)
		safety := v.(json.Object)["safety"].(json.Object)
		testing.expect_value(t, safety["confirm_overrides_custom"].(json.Boolean), json.Boolean(true))
		testing.expect_value(t, int(safety["confirm_overrides_count"].(json.Float)), 1)
	}
	// Additional non-Control override also increments count.
	testing.expect(t, run_command(Set_Confirm_Policy{caller = .Script, class = .Fs_Write, mode = .Auto}, ui).ok)
	{
		text, _ := ui_view_json(&state, "settings", {web = true}, &cp)
		v, err := json.parse_string(text, allocator = context.temp_allocator)
		testing.expect(t, err == nil)
		safety := v.(json.Object)["safety"].(json.Object)
		testing.expect_value(t, safety["confirm_overrides_custom"].(json.Boolean), json.Boolean(true))
		testing.expect_value(t, int(safety["confirm_overrides_count"].(json.Float)), 2)
	}
}

// Wave 2 PR 6: tabs projection exposes peer_muted, peer_supported (strictly matching
// peer_endpoint_of eligibility), and peer_notices safe headers with zero untrusted body bytes.
@(test)
ui_view_peer_notices_and_mute :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	peer_mail_reset()
	defer peer_mail_reset()
	peer_mail_bridge_connected = proc(tab_id: u64) -> bool {return false}
	peer_mail_agent_nudge_hook = proc(tab: ^Tab, nudge: string) -> string {return ""}

	root := tk_dir(t, "peer-ui-proj")
	chats_dir := tk_dir(t, "peer-ui-chats")
	append(&state.projects, Project{id = 1, group = .Projects, label = "repo", cwd = root})
	append(&state.projects, Project{id = 2, group = .Chats, label = "Chats", cwd = chats_dir})

	s1 := Open_Session{id = 10, project_id = 1, title = "Review /Users/someone/secret-path/repo", cwd = root, pi_session_id = "pi-sess-10"}
	append(&s1.tabs, Tab{id = 100, kind = Pi_Tab{}, title = "pi", status = .Running, agent = .Idle})
	append(&s1.tabs, Tab{id = 101, kind = Agent_Tab{harness = .Claude, session_id = "cl-sess-101"}, title = "Claude", status = .Running})
	append(&s1.tabs, Tab{id = 102, kind = Agent_Tab{harness = .Codex, session_id = "cx-sess-102"}, title = "Codex", status = .Running})
	append(&s1.tabs, Tab{id = 103, kind = Agent_Tab{harness = .Codex, session_id = "cx-plain-103"}, title = "Old Codex", status = .Running})
	append(&s1.tabs, Tab{id = 104, kind = Agent_Tab{harness = .Copilot, session_id = "cp-sess-104"}, title = "Copilot", status = .Running})
	append(&s1.tabs, Tab{id = 105, kind = Agent_Tab{harness = .Agy, session_id = "agy-105"}, title = "Agy", status = .Running})
	append(&s1.tabs, Tab{id = 106, kind = Shell_Tab{}, title = "zsh", status = .Running})
	append(&s1.tabs, Tab{id = 107, kind = Editor_Tab{path = fmt.tprintf("%s/a.odin", root)}, title = "a.odin", status = .Running})
	append(&s1.tabs, Tab{id = 108, kind = Browser_Tab{}, title = "Browser", status = .Running})
	append(&s1.tabs, Tab{id = 109, kind = Pi_Tab{}, title = "pi-exited", status = .Exited})
	append(&s1.tabs, Tab{id = 110, machine = 2, kind = Pi_Tab{}, title = "remote-pi", status = .Running})
	s1.active_tab = 101
	append(&state.open_sessions, s1)

	s2 := Open_Session{id = 20, project_id = 2, title = "Chat", cwd = chats_dir, pi_session_id = "chat-20"}
	append(&s2.tabs, Tab{id = 200, kind = Pi_Tab{}, title = "pi-chat", status = .Running})
	append(&state.open_sessions, s2)

	s3 := Open_Session{id = 30, home = true, title = "Atlas", cwd = root, pi_session_id = "atlas-30"}
	append(&s3.tabs, Tab{id = 300, kind = Pi_Tab{}, title = "Atlas", status = .Running})
	append(&state.open_sessions, s3)
	state.current_session = 10

	codex_plain_set(103, "0.158.0")
	defer codex_plain_forget(103)

	find_item :: proc(tabs_json: string, tab_id: u64) -> (json.Object, bool) {
		v, err := json.parse_string(tabs_json, allocator = context.temp_allocator)
		if err != nil do return nil, false
		for item in v.(json.Object)["items"].(json.Array) {
			o := item.(json.Object)
			if u64(o["id"].(json.Float)) == tab_id do return o, true
		}
		return nil, false
	}

	// 1. peer_supported matches live local Pi, Claude, Codex-hooks, Copilot, and Atlas Home only.
	tabs_initial, hash_initial := ui_view_json(&state, "tabs", {})
	want_supported := [?]struct {
		id:        u64,
		supported: bool,
	}{
		{100, true},  // running local Pi
		{101, true},  // running local Claude
		{102, true},  // running local Codex (hooks)
		{103, false}, // plain Codex (no hooks/MCP)
		{104, true},  // running local Copilot
		{105, false}, // Agy
		{106, false}, // Shell
		{107, false}, // Editor
		{108, false}, // Browser
		{109, false}, // Exited Pi
		{110, false}, // Remote machine Pi
		{200, false}, // .Chats Pi
		{300, true},  // Atlas Home Pi
	}
	for w in want_supported {
		item, ok := find_item(tabs_initial, w.id)
		testing.expectf(t, ok, "tab %d present in tabs view", w.id)
		if ok {
			testing.expectf(t, bool(item["peer_supported"].(json.Boolean)) == w.supported, "tab %d peer_supported=%v want %v", w.id, item["peer_supported"], w.supported)
			testing.expect_value(t, bool(item["peer_muted"].(json.Boolean)), false)
			testing.expect_value(t, len(item["peer_notices"].(json.Array)), 0)
		}
	}

	// 2. Strict peer_send creates an awaiting notice + Balanced peer_ask creates a queued ask notice;
	//    neither leaks untrusted body bytes in any scope (local, web, hub), and web/hub redact paths in from_title.
	ui_local := Caller{kind = .UI}
	sender_pi := Caller{kind = .Panel, tab_id = 100}
	secret_body_1 := "PEER-BODY-SEKRIT-STRICT-9999 do not leak"
	secret_body_2 := "PEER-BODY-SEKRIT-ASK-8888 do not leak"

	testing.expect(t, run_command(Set_Permission_Level{level = .Strict}, ui_local).ok)
	r1 := run_command(Peer_Send{to_tab = 101, message = secret_body_1}, sender_pi)
	testing.expectf(t, r1.ok, "strict peer_send: %s", r1.error)

	testing.expect(t, run_command(Set_Permission_Level{level = .Balanced}, ui_local).ok)
	r2 := run_command(Peer_Ask{to_tab = 101, message = secret_body_2}, sender_pi)
	testing.expectf(t, r2.ok, "balanced peer_ask: %s", r2.error)

	for scope in ([]Ui_View_Scope{{}, {web = true}, {hub = true}}) {
		texts, _ := uvt_all(&state, scope)
		for sel, text in texts {
			testing.expectf(t, !strings.contains(text, "PEER-BODY-SEKRIT"), "%s (%v) must never leak peer body: %s", sel, scope, text)
		}
		item, ok := find_item(texts["tabs"], 101)
		if testing.expect(t, ok, "target tab 101 present") {
			notices := item["peer_notices"].(json.Array)
			testing.expect_value(t, len(notices), 2)
			if len(notices) == 2 {
				n0 := notices[0].(json.Object)
				n1 := notices[1].(json.Object)
				testing.expect(t, string(n0["mail_id"].(json.String)) != "", "notice 0 mail_id")
				testing.expect_value(t, string(n0["ask_id"].(json.String)), "")
				testing.expect_value(t, u64(n0["from_tab"].(json.Float)), u64(100))
				testing.expect_value(t, string(n0["from_harness"].(json.String)), "pi")
				testing.expect_value(t, bool(n0["awaiting"].(json.Boolean)), true)
				testing.expect_value(t, int(n0["bytes"].(json.Float)), len(secret_body_1))
				testing.expect(t, string(n1["ask_id"].(json.String)) != "", "notice 1 ask_id")
				testing.expect_value(t, bool(n1["awaiting"].(json.Boolean)), false)
				testing.expect_value(t, int(n1["bytes"].(json.Float)), len(secret_body_2))
				if scope.web || scope.hub {
					testing.expectf(t, !strings.contains(string(n0["from_title"].(json.String)), "secret-path"), "web/hub redacts path in from_title: %s", n0["from_title"])
				}
			}
		}
	}

	// 3. peer_set_mute projects peer_muted=true and invalidates tabs without moving unrelated selectors.
	_, before_mute := uvt_all(&state, {})
	testing.expect(t, before_mute["tabs"] != hash_initial, "peer_notices changed tabs hash")
	rm := run_command(Peer_Set_Mute{tab_id = 101, muted = true}, ui_local)
	testing.expectf(t, rm.ok, "peer_set_mute: %s", rm.error)
	after_texts, after_mute := uvt_all(&state, {})
	testing.expect(t, after_mute["tabs"] != before_mute["tabs"], "peer_set_mute invalidates tabs")
	for sel in ([]string{"settings", "jobs", "usage", "workspaces", "client"}) {
		testing.expectf(t, after_mute[sel] == before_mute[sel], "%s unaffected by peer_set_mute", sel)
	}
	item_muted, ok_m := find_item(after_texts["tabs"], 101)
	testing.expect(t, ok_m && bool(item_muted["peer_muted"].(json.Boolean)), "tab 101 peer_muted projected true")
}

// Regression: plain-mode Codex peer_supported stays false even after dismissing its status banner,
// both directly in core and after state_full_json -> replica_apply round-trip under replica_process.
@(test)
ui_view_peer_codex_plain_persists_after_status_dismiss :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	claude_status_reset()
	defer claude_status_reset()

	root := tk_dir(t, "peer-codex-plain")
	append(&state.projects, Project{id = 1, group = .Projects, label = "repo", cwd = root})
	s1 := Open_Session{id = 10, project_id = 1, title = "Codex", cwd = root}
	append(&s1.tabs, Tab{id = 102, kind = Agent_Tab{harness = .Codex, session_id = "cx-hooks"}, title = "Codex", status = .Running})
	append(&s1.tabs, Tab{id = 103, kind = Agent_Tab{harness = .Codex, session_id = "cx-plain"}, title = "Old Codex", status = .Running})
	s1.active_tab = 103
	append(&state.open_sessions, s1)
	state.current_session = 10

	codex_plain_set(103, "0.158.0")
	defer codex_plain_forget(103)

	find_supported :: proc(tabs_json: string, tab_id: u64) -> (bool, bool) {
		v, err := json.parse_string(tabs_json, allocator = context.temp_allocator)
		if err != nil do return false, false
		for item in v.(json.Object)["items"].(json.Array) {
			o := item.(json.Object)
			if u64(o["id"].(json.Float)) == tab_id do return bool(o["peer_supported"].(json.Boolean)), true
		}
		return false, false
	}

	tab_hooks := &state.open_sessions[0].tabs[0]
	tab_plain := &state.open_sessions[0].tabs[1]

	// Before dismissal: plain-Codex warning banner is shown and Tab_Live captures codex_plain=true.
	testing.expect(t, strings.contains(claude_status_message(tab_plain), "without Deckhand's hooks"), "plain Codex shows warning before dismiss")
	tab_live_refresh()
	testing.expect(t, tab_plain.live.codex_plain && !tab_hooks.live.codex_plain, "tab_live_refresh replicates codex_plain")
	testing.expect(t, tab_plain.live.claude_status != "", "tab_live_refresh captures status banner before dismiss")

	// Dismiss the plain-Codex warning banner and refresh Tab_Live.
	claude_status_dismiss(tab_plain)
	testing.expect_value(t, claude_status_message(tab_plain), "")
	tab_live_refresh()
	testing.expect_value(t, tab_plain.live.claude_status, "")
	testing.expect(t, tab_plain.live.codex_plain, "codex_plain stays true after status banner dismissal")
	testing.expect(t, !tab_hooks.live.codex_plain, "hooks Codex stays codex_plain=false")

	// Direct core projection after dismissal: plain Codex is still unsupported, hooks Codex supported.
	direct_json, _ := ui_view_json(&state, "tabs", {})
	sup_plain, ok_p := find_supported(direct_json, 103)
	sup_hooks, ok_h := find_supported(direct_json, 102)
	testing.expect(t, ok_p && !sup_plain, "direct: plain Codex remains peer_supported=false after dismiss")
	testing.expect(t, ok_h && sup_hooks, "direct: hooks Codex remains peer_supported=true")

	// Replica round-trip through state.full wire encoding under replica_process=true.
	wire := state_full_json(&state)
	replica: State
	testing.expect_value(t, replica_apply(&replica, wire, context.temp_allocator), "")

	saved_replica := replica_process
	replica_process = true
	defer replica_process = saved_replica

	testing.expect_value(t, replica.open_sessions[0].tabs[1].live.claude_status, "")
	testing.expect(t, replica.open_sessions[0].tabs[1].live.codex_plain, "replica carries non-dismissible codex_plain=true")

	rep_json, _ := ui_view_json(&replica, "tabs", {})
	rep_plain, ok_rp := find_supported(rep_json, 103)
	rep_hooks, ok_rh := find_supported(rep_json, 102)
	testing.expect(t, ok_rp && !rep_plain, "replica: plain Codex remains peer_supported=false after dismiss")
	testing.expect(t, ok_rh && rep_hooks, "replica: hooks Codex remains peer_supported=true")
}
