package core

// Dry Docks (dry_dock.odin), on real folders and git repositories in the test's TMPDIR.
// Requirements (Release-Plan D12/J7, Dry-Dock-and-Tools.md): exactly four methods; clone and copy
// are isolated from their source, worktree and symlink are live and say so; a duplicate alias (in
// any case or spacing), a path or .. is refused before anything is written; a failed create
// leaves nothing behind (no dock folder, worktree, branch or file entry); removing a symlink never
// touches its target, removing a worktree never touches the repository and refuses one with
// changes; recipes make docks again and the list finds them; dry_docks.json is 0600 and comes back
// as it was; dry_dock_check holds after every command and catches each planted fault.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strconv"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import cw "../corewire"
import jg "../jsonguard"

@(private = "file")
DD_UI :: Caller{kind = .UI}

@(private = "file")
Dd_Env :: struct {
	dir, data, repo, folder, other: string,
}

// A data dir, a git repository with one commit (repo: a.txt), a plain folder (folder: f.txt) and
// another (other: o.txt); State reset.
@(private = "file")
dd_env :: proc(t: ^testing.T) -> (e: Dd_Env, a: runtime.Allocator) {
	a = tk_state(t)
	context.allocator = a
	testing.cleanup(t, proc(_: rawptr) {workspace_ids_reset()}, nil)
	e.dir = tk_dir(t, "dd")
	e.data = fmt.aprintf("%s/data", e.dir)
	tk_env(t, "DECKHAND_DATA_DIR", e.data)
	os.make_directory_all(e.data)
	workspace_ids_reset()
	e.repo = fmt.aprintf("%s/repo", e.dir)
	e.folder = fmt.aprintf("%s/folder", e.dir)
	e.other = fmt.aprintf("%s/other", e.dir)
	for d in ([]string{e.repo, e.folder, e.other}) do os.make_directory_all(d)
	testing.expect(t, tk_write(fmt.tprintf("%s/a.txt", e.repo), "one\n"))
	testing.expect(t, tk_write(fmt.tprintf("%s/f.txt", e.folder), "folder\n"))
	testing.expect(t, tk_write(fmt.tprintf("%s/o.txt", e.other), "other\n"))
	dd_git(t, e.repo, "init", "-q", "-b", "main")
	dd_git(t, e.repo, "add", "a.txt")
	dd_git(t, e.repo, "commit", "-q", "-m", "one")
	return
}

@(private = "file")
dd_git :: proc(t: ^testing.T, dir: string, args: ..string) -> string {
	cmd := make([dynamic]string, context.temp_allocator)
	append(&cmd, "git", "-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", "-C", dir)
	append(&cmd, ..args)
	out, code, ran := run_bounded_exit("", cmd[:], 120 * time.Second, merge_stderr = true)
	testing.expectf(t, ran && code == 0, "git %v: %s", args, out)
	return strings.trim_space(out)
}

@(private = "file")
dd_res :: proc(alias, method, source: string, branch := "") -> string {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"alias":`); json_quote(&b, alias)
	strings.write_string(&b, `,"method":`); json_quote(&b, method)
	strings.write_string(&b, `,"source_path":`); json_quote(&b, source)
	if branch != "" {strings.write_string(&b, `,"branch":`); json_quote(&b, branch)}
	strings.write_byte(&b, '}')
	return strings.to_string(b)
}

@(private = "file")
dd_list :: proc(xs: ..string) -> []string {
	out := make([]string, len(xs), context.temp_allocator)
	copy(out, xs)
	return out
}

// Runs a command as the user, answering a needs_confirmation with its token once.
@(private = "file")
dd_run :: proc(t: ^testing.T, cmd: Command) -> Result {
	r := run_command(cmd, DD_UI)
	if r.error == "needs_confirmation" && r.confirm_token != "" {
		c := cmd
		#partial switch &x in c {
		case Dry_Dock_Create:          x.confirm = r.confirm_token
		case Dry_Dock_Add_Resource:    x.confirm = r.confirm_token
		case Dry_Dock_Remove_Resource: x.confirm = r.confirm_token
		}
		r = run_command(c, DD_UI)
	}
	f, err := dry_docks_load()
	testing.expectf(t, err == "", "the file reads: %s", err)
	testing.expectf(t, dry_dock_check(&f) == "", "dry_dock_check after %s: %s", command_type(cmd), dry_dock_check(&f))
	return r
}

@(private = "file")
dd_names :: proc(dir: string) -> []string {
	fd, err := os.open(dir)
	if err != nil do return nil
	defer os.close(fd)
	infos, _ := os.read_dir(fd, -1, context.temp_allocator)
	out := make([dynamic]string, context.temp_allocator)
	for fi in infos do append(&out, fi.name)
	return out[:]
}

@(private = "file")
dd_read :: proc(p: string) -> string {
	data, err := os.read_entire_file_from_path(p, context.temp_allocator)
	return err == nil ? string(data) : ""
}

@(private = "file")
dd_is_link :: proc(p: string) -> bool {
	st: posix.stat_t
	return posix.lstat(strings.clone_to_cstring(p, context.temp_allocator), &st) == .OK && posix.S_ISLNK(st.st_mode)
}

// Nothing on disk or in State: no dock folder, no file, no State rows.
@(private = "file")
dd_nothing :: proc(t: ^testing.T, e: Dd_Env, what: string, loc := #caller_location) {
	testing.expectf(t, len(dd_names(fmt.tprintf("%s/%s", e.data, DRY_DOCKS_DIR))) == 0, "%s: no dock folder (%v)", what, dd_names(fmt.tprintf("%s/%s", e.data, DRY_DOCKS_DIR)), loc = loc)
	testing.expectf(t, !os.exists(fmt.tprintf("%s/%s", e.data, DRY_DOCKS_FILE)), "%s: no dry_docks.json", what, loc = loc)
	testing.expectf(t, len(state.dry_docks) == 0, "%s: State has no dock", what, loc = loc)
}

// The alias rule against a reference twin over every short string from a small alphabet that
// holds each kind of character the rule cares about.
@(test)
dry_dock_alias_rule_matches_its_reference :: proc(t: ^testing.T) {
	ALPHA := "aZ9._-/ \x00"
	reference :: proc(s: string) -> bool {
		x := strings.trim_space(s)
		if x == "" || x[0] == '.' || x[0] == '-' || strings.contains(x, "..") do return false
		for c in transmute([]u8)x do if strings.index_byte("aZ9._-", c) < 0 do return false
		return true
	}
	n, accepted := 0, 0
	buf: [3]u8
	for length in 1 ..= 3 {
		total := 1
		for _ in 0 ..< length do total *= len(ALPHA)
		for k in 0 ..< total {
			v := k
			for i in 0 ..< length {buf[i] = ALPHA[v % len(ALPHA)]; v /= len(ALPHA)}
			s := string(buf[:length])
			_, key, err := dry_dock_alias_norm(s)
			n += 1
			testing.expectf(t, (err == "") == reference(s), "%q: rule %v, reference %v", s, err == "", reference(s))
			if err == "" {
				accepted += 1
				testing.expectf(t, key == strings.to_lower(strings.trim_space(s), context.temp_allocator), "%q: its key", s)
			}
		}
	}
	// sometimes: both sides were hit
	testing.expectf(t, accepted > 0 && accepted < n, "accepted %d of %d", accepted, n)
}

// Every refusal leaves the disk, the file and State as they were.
@(test)
dry_dock_refusals_write_nothing :: proc(t: ^testing.T) {
	e, a := dd_env(t)
	context.allocator = a
	cases := [?]struct {
		res:  []string,
		want: string,
	} {
		{dd_list(dd_res("api", "copy", e.folder), dd_res(" API ", "copy", e.other)), "duplicate alias"},
		{dd_list(dd_res("Web", "symlink", e.folder), dd_res("web", "copy", e.other)), "duplicate alias"},
		{dd_list(dd_res("../escape", "copy", e.folder)), "no . or .."},
		{dd_list(dd_res("..", "copy", e.folder)), "no . or .."},
		{dd_list(dd_res("a/b", "copy", e.folder)), "no '/'"},
		{dd_list(dd_res("", "copy", e.folder)), "empty"},
		{dd_list(`{"alias":"nul\u0000x","method":"copy","source_path":"/tmp"}`), ""}, // NUL: refused (by the JSON reader or the alias rule)
		{dd_list(dd_res("x", "hardlink", e.folder)), "method must be"},
		{dd_list(dd_res("x", "copy", "relative/path")), "absolute path"},
		{dd_list(dd_res("x", "copy", fmt.tprintf("%s/missing", e.dir))), "missing"},
		{dd_list(dd_res("x", "clone", e.folder)), "not in a git repository"},
		{dd_list(dd_res("x", "copy", e.folder, "main")), "branch is for clone or worktree"},
		{dd_list(dd_res("x", "worktree", e.repo, "-delete")), "not a branch name"},
		{dd_list(dd_res("x", "symlink", e.data)), "Deckhand's own data"},
		{dd_list(dd_res("ok", "copy", e.folder), dd_res("x", "copy", fmt.tprintf("%s/.git", e.repo))), ".git"},
	}
	for c in cases {
		r := dd_run(t, Dry_Dock_Create{name = "Dock", resources = c.res})
		testing.expectf(t, !r.ok && strings.contains(r.error, c.want), "%v: want %q, got %q", c.res, c.want, r.error)
		dd_nothing(t, e, c.want)
	}
	r := dd_run(t, Dry_Dock_Create{name = "  ", resources = dd_list(dd_res("x", "copy", e.folder))})
	testing.expect(t, !r.ok && strings.contains(r.error, "name"), "a name is needed")
	r = dd_run(t, Dry_Dock_Create{name = "Dock"})
	testing.expect(t, !r.ok && strings.contains(r.error, "at least one resource"), r.error)
	dd_nothing(t, e, "no name, no resources")
	// a browser or another machine makes none (the paths are this Mac's)
	r = run_command(Dry_Dock_Create{name = "Dock", resources = dd_list(dd_res("x", "copy", e.folder))}, Caller{kind = .UI, web = true})
	testing.expect(t, !r.ok, "a browser's create is refused")
	dd_nothing(t, e, "browser")
	// the source repository is untouched by all of it
	testing.expect_value(t, dd_git(t, e.repo, "worktree", "list", "--porcelain") != "", true)
	testing.expect_value(t, strings.count(dd_git(t, e.repo, "worktree", "list", "--porcelain"), "worktree "), 1)
}

// A live mount's source belongs in the Mac's question, never a hub's notice.
@(test)
dry_dock_hub_confirmations :: proc(t: ^testing.T) {
	e, a := dd_env(t)
	context.allocator = a
	core_detach_window()
	cmd := Dry_Dock_Create{name = "Harbor", resources = dd_list(dd_res("live", "symlink", e.other), dd_res("wt", "worktree", e.repo, "dock/wt"))}
	ask := run_command(cmd, DD_UI)
	if !testing.expect(t, ask.error == "needs_confirmation" && ask.confirm_token != "") do return
	for source in ([]string{e.other, e.repo}) do testing.expect(t, strings.contains(ask.confirm_summary, source), "the Mac reviews each source")
	control := Caller{kind = .Control}
	local := run_command(Get_State{}, control)
	testing.expect_value(t, json_path(local.data, "pending_confirmations.0.summary"), ask.confirm_summary)
	end, attached := core_attach_window(proc() {})
	assert(attached)
	defer core_detach_window()
	window_link_for_test().hub = true
	hub := Caller{kind = .UI, hub = true}
	testing.expect_value(t, json_path(run_command(Get_State{}, control).data, "pending_confirmations.0.summary"), ask.confirm_summary)
	sent: State_Sent
	defer state_sent_free(&sent)
	full := state_full_json(&state, &sent)
	// Exercise the immediate notification as well as the next state delta.
	// Call the parking gate directly: the hub cannot initiate a Dry Dock create.
	cmd.name = "Second"
	confirm_gate(cmd, .Fs_Write, DD_UI, "", ask.confirm_summary, force_ask = true)
	f, err := cw.mem_recv(end, context.temp_allocator)
	testing.expect(t, err == .None && json_path(string(f.payload), "type") == "confirmation.parked")
	delta, changed := state_delta_json(&state, &sent)
	testing.expect(t, changed && strings.contains(delta, "Second"))
	attention, _ := ui_view_json(&state, "attention", {hub = true})
	for wire, i in ([]string{full, delta, run_command(Get_State{}, hub).data, attention, string(f.payload)}) {
		testing.expectf(t, strings.contains(wire, "dry_dock_create") && strings.contains(wire, i == 4 ? "Second" : "Harbor"), "hub notice %d identifies the dock", i)
		for hidden in ([]string{e.other, e.repo, ask.confirm_token, "Live writes"}) do testing.expectf(t, !strings.contains(wire, hidden), "hub notice %d excludes the local question and token", i)
	}
	cancel := Cancel_Confirmation{token = ask.confirm_token}
	testing.expect(t, !run_command(cancel, hub).ok, "the hub cannot cancel a host-only prompt")
	testing.expect(t, run_command(cancel, control).ok, "a local caller can still cancel by token while the hub is attached")
}

// The four methods on real folders: what is isolated, what is live, and that removing each takes
// only the dock's own part.
@(test)
dry_dock_four_methods :: proc(t: ^testing.T) {
	e, a := dd_env(t)
	context.allocator = a
	res := dd_list(dd_res("api", "clone", e.repo), dd_res("wt", "worktree", e.repo, "dock/wt"), dd_res("snap", "copy", e.folder), dd_res("live", "symlink", e.other))
	// a live resource asks the user first, and nothing is made before the answer
	first := run_command(Dry_Dock_Create{name = "Harbor fix", resources = res}, DD_UI)
	testing.expectf(t, first.error == "needs_confirmation" && first.confirm_token != "", "asks first: %v", first.error)
	testing.expect(t, strings.contains(first.confirm_summary, "live") && strings.contains(first.confirm_summary, "wt") && strings.contains(first.confirm_summary, "Live writes"), first.confirm_summary)
	dd_nothing(t, e, "before the answer")
	r := dd_run(t, Dry_Dock_Create{name = "Harbor fix", resources = res, confirm = first.confirm_token})
	if !testing.expectf(t, r.ok, "created: %s", r.error) do return
	testing.expect_value(t, len(state.dry_docks), 1)
	d := state.dry_docks[0]
	d.id, d.root_dir = strings.clone(d.id, context.temp_allocator), strings.clone(d.root_dir, context.temp_allocator) // State's copy is replaced by every command
	testing.expect_value(t, d.id, "harbor-fix")
	testing.expect(t, d.workspace_id != 0, "a Workspace_Id")
	testing.expect_value(t, len(d.resources), 4)
	root := d.root_dir
	for x in d.resources {
		testing.expectf(t, (x.live_write_warning != "") == (x.alias == "wt" || x.alias == "live"), "%s: live-write warning %q", x.alias, x.live_write_warning)
		testing.expect_value(t, x.mount_path, fmt.tprintf("%s/%s", root, x.alias))
	}
	// clone: isolated (an edit and a commit there leave the source as it was)
	testing.expect_value(t, dd_read(fmt.tprintf("%s/api/a.txt", root)), "one\n")
	tk_write(fmt.tprintf("%s/api/a.txt", root), "changed in the clone\n")
	dd_git(t, fmt.tprintf("%s/api", root), "commit", "-q", "-am", "clone")
	testing.expect_value(t, dd_read(fmt.tprintf("%s/a.txt", e.repo)), "one\n")
	testing.expect_value(t, dd_git(t, e.repo, "rev-list", "--count", "--all"), "1")
	// worktree: live (its commits are in the source repository, which shares its git data)
	wt := fmt.tprintf("%s/wt", root)
	testing.expect_value(t, fs_real(dd_git(t, wt, "rev-parse", "--path-format=absolute", "--git-common-dir")), fs_real(fmt.tprintf("%s/.git", e.repo)))
	tk_write(fmt.tprintf("%s/b.txt", wt), "two\n")
	dd_git(t, wt, "add", "b.txt")
	dd_git(t, wt, "commit", "-q", "-m", "from the dock")
	testing.expect_value(t, dd_git(t, e.repo, "log", "-1", "--format=%s", "dock/wt"), "from the dock")
	// copy: a snapshot (the source changing later does not reach it)
	snap := fmt.tprintf("%s/snap", root)
	testing.expect(t, !dd_is_link(snap) && dd_read(fmt.tprintf("%s/f.txt", snap)) == "folder\n", "copied")
	tk_write(fmt.tprintf("%s/f.txt", e.folder), "source moved on\n")
	testing.expect_value(t, dd_read(fmt.tprintf("%s/f.txt", snap)), "folder\n")
	// symlink: live (a write through it is a write to the original)
	lnk := fmt.tprintf("%s/live", root)
	testing.expect(t, dd_is_link(lnk), "a link")
	tk_write(fmt.tprintf("%s/o.txt", lnk), "written in the dock\n")
	testing.expect_value(t, dd_read(fmt.tprintf("%s/o.txt", e.other)), "written in the dock\n")
	// the file: 0600, and its invariants
	st: posix.stat_t
	testing.expect(t, posix.stat(strings.clone_to_cstring(fmt.tprintf("%s/%s", e.data, DRY_DOCKS_FILE), context.temp_allocator), &st) == .OK, "saved")
	testing.expect_value(t, u32(transmute(posix._mode_t)st.st_mode) & 0o777, 0o600)

	// remove the symlink: the link goes, its target and the file in it stay; no question asked
	r = run_command(Dry_Dock_Remove_Resource{dock_id = d.id, alias = "LIVE"}, DD_UI)
	testing.expectf(t, r.ok, "symlink removed: %s", r.error)
	testing.expect(t, !os.exists(lnk) && !dd_is_link(lnk), "the link is gone")
	testing.expect_value(t, dd_read(fmt.tprintf("%s/o.txt", e.other)), "written in the dock\n")
	// remove the worktree with a change in it: refused, everything stays
	tk_write(fmt.tprintf("%s/b.txt", wt), "uncommitted\n")
	r = dd_run(t, Dry_Dock_Remove_Resource{dock_id = d.id, alias = "wt"})
	testing.expectf(t, !r.ok && strings.contains(r.error, "has changes"), "a worktree with changes: %s", r.error)
	testing.expect(t, os.exists(fmt.tprintf("%s/b.txt", wt)), "its files stay")
	testing.expect_value(t, len(state.dry_docks[0].resources), 3)
	// clean again: removed; the repository, its branch and its commit stay
	dd_git(t, wt, "checkout", "--", "b.txt")
	r = dd_run(t, Dry_Dock_Remove_Resource{dock_id = d.id, alias = "wt"})
	testing.expectf(t, r.ok, "the clean worktree goes: %s", r.error)
	testing.expect(t, !os.exists(wt), "its folder is gone")
	testing.expect_value(t, dd_git(t, e.repo, "log", "-1", "--format=%s", "dock/wt"), "from the dock")
	testing.expect_value(t, dd_read(fmt.tprintf("%s/a.txt", e.repo)), "one\n")
	// the copy: asks first (the dock's own files go), the source stays
	ask := run_command(Dry_Dock_Remove_Resource{dock_id = d.id, alias = "snap"}, DD_UI)
	testing.expect(t, ask.error == "needs_confirmation", "a copy's removal asks")
	testing.expect(t, os.exists(snap), "not before the answer")
	r = dd_run(t, Dry_Dock_Remove_Resource{dock_id = d.id, alias = "snap", confirm = ask.confirm_token})
	testing.expectf(t, r.ok, "copy removed: %s", r.error)
	testing.expect(t, !os.exists(snap) && os.exists(fmt.tprintf("%s/f.txt", e.folder)), "the copy goes, its source stays")
	testing.expect_value(t, len(state.dry_docks[0].resources), 1)
	// add one back: the same alias rules against the dock's own
	r = dd_run(t, Dry_Dock_Add_Resource{dock_id = d.id, alias = " API ", method = "copy", source_path = e.folder})
	testing.expect(t, !r.ok && strings.contains(r.error, "duplicate alias"), r.error)
	r = dd_run(t, Dry_Dock_Add_Resource{dock_id = d.id, alias = "docs", method = "symlink", source_path = e.folder})
	testing.expectf(t, r.ok, "added: %s", r.error)
	testing.expect(t, dd_is_link(fmt.tprintf("%s/docs", root)) && state.dry_docks[0].resources[1].live_write_warning == DRY_DOCK_LIVE_SYMLINK, "a live link")
}

// A resource that fails undoes those made before it: no worktree, no branch the create made, no
// copy, no dock folder, no file entry.
@(test)
dry_dock_failed_create_rolls_back :: proc(t: ^testing.T) {
	e, a := dd_env(t)
	context.allocator = a
	res := dd_list(dd_res("wt", "worktree", e.repo, "dock/new"), dd_res("snap", "copy", e.folder), dd_res("bad", "clone", e.repo, "no-such-branch"))
	r := dd_run(t, Dry_Dock_Create{name = "Broken", resources = res})
	testing.expectf(t, !r.ok && strings.contains(r.error, "bad") && strings.contains(r.error, "nothing was kept"), "the third fails: %s", r.error)
	dd_nothing(t, e, "after the rollback")
	testing.expect_value(t, strings.count(dd_git(t, e.repo, "worktree", "list", "--porcelain"), "worktree "), 1)
	testing.expect_value(t, dd_git(t, e.repo, "branch", "--list", "dock/new"), "")
	testing.expect_value(t, dd_read(fmt.tprintf("%s/f.txt", e.folder)), "folder\n")
	testing.expect_value(t, dd_read(fmt.tprintf("%s/a.txt", e.repo)), "one\n")
	// a branch that was there before is never deleted by a rollback
	dd_git(t, e.repo, "branch", "keep-me")
	res2 := dd_list(dd_res("wt", "worktree", e.repo, "keep-me"), dd_res("bad", "clone", e.repo, "no-such-branch"))
	r = dd_run(t, Dry_Dock_Create{name = "Broken", resources = res2})
	testing.expect(t, !r.ok, "fails again")
	dd_nothing(t, e, "second rollback")
	testing.expect_value(t, dd_git(t, e.repo, "branch", "--list", "keep-me"), "keep-me")
	// the same create, fixed, works and keeps the earlier state of the source
	r = dd_run(t, Dry_Dock_Create{name = "Fixed", resources = dd_list(dd_res("snap", "copy", e.folder))})
	testing.expectf(t, r.ok, "works: %s", r.error)
}

// Recipe save → create from it → the searchable list; a recipe's tool choices go to the dock's
// own workspace (the catalog's key is its folder), never a source project's.
@(test)
dry_dock_recipes_and_list :: proc(t: ^testing.T) {
	e, a := dd_env(t)
	context.allocator = a
	r := dd_run(t, Dry_Dock_Recipe_Save{name = "Harbor review", description = "api snapshot", resources = dd_list(dd_res("api", "clone", e.repo), dd_res("API", "copy", e.folder))})
	testing.expect(t, !r.ok && strings.contains(r.error, "duplicate alias"), r.error)
	r = dd_run(t, Dry_Dock_Recipe_Save{name = "Harbor review", description = "api snapshot", resources = dd_list(dd_res("api", "clone", e.repo), dd_res("notes", "copy", e.folder)), tool_overrides = dd_list("bad")})
	testing.expect(t, !r.ok && strings.contains(r.error, "tool_id=on"), r.error)
	r = dd_run(t, Dry_Dock_Recipe_Save{name = "Harbor review", description = "api snapshot", resources = dd_list(dd_res("api", "clone", e.repo), dd_res("notes", "copy", e.folder)), tool_overrides = dd_list("skill:nope=on")})
	testing.expectf(t, r.ok, "saved: %s", r.error)
	testing.expect_value(t, len(state.dock_recipes), 1)
	rid := strings.clone(state.dock_recipes[0].id, context.temp_allocator)
	testing.expect_value(t, rid, "harbor-review")
	r = dd_run(t, Dry_Dock_Create{recipe_id = rid, open = true})
	testing.expectf(t, r.ok, "made from the recipe: %s", r.error)
	testing.expect_value(t, state.dry_docks[0].name, "Harbor review")
	testing.expect_value(t, state.dry_docks[0].recipe_id, rid)
	testing.expect(t, strings.contains(r.data, `"missing":["skill:nope"]`), r.data)
	// open: the dock's folder is an ordinary project now, selected
	testing.expect(t, r.created_id != 0 && find_project(r.created_id) != nil && find_project(r.created_id).cwd == state.dry_docks[0].root_dir, "its project")
	testing.expect_value(t, state.selected_project, r.created_id)
	// the list: every word must match (names, descriptions, aliases, methods)
	count :: proc(t: ^testing.T, q: string) -> (docks, recipes: int) {
		r := run_command(Dry_Dock_List{query = q}, DD_UI)
		testing.expectf(t, r.ok, "list %q: %s", q, r.error)
		v, err := jg.parse_string(r.data, allocator = context.temp_allocator)
		testing.expect(t, err == nil, "JSON")
		o, _ := v.(json.Object)
		da, _ := o["docks"].(json.Array)
		ra, _ := o["recipes"].(json.Array)
		return len(da), len(ra)
	}
	d, rc := count(t, "")
	testing.expect(t, d == 1 && rc == 1, "all")
	d, rc = count(t, "HARBOR notes")
	testing.expect(t, d == 1 && rc == 1, "by name and alias")
	d, rc = count(t, "snapshot")
	testing.expect(t, d == 0 && rc == 1, "the description is the recipe's")
	d, rc = count(t, "harbor zebra")
	testing.expect(t, d == 0 && rc == 0, "every word must match")
	// a browser's list leaves the paths out
	wr := run_command(Dry_Dock_List{}, Caller{kind = .UI, web = true})
	testing.expect(t, wr.ok && !strings.contains(wr.data, e.dir) && strings.contains(wr.data, "harbor-review"), wr.data)
	r = run_command(Dry_Dock_List{}, DD_UI)
	testing.expect(t, strings.contains(r.data, e.dir), "the window's list has them")
	// a second dock from the same recipe gets its own folder and id
	r = dd_run(t, Dry_Dock_Create{recipe_id = rid})
	testing.expectf(t, r.ok && state.dry_docks[1].id == "harbor-review-2" && state.dry_docks[1].root_dir != state.dry_docks[0].root_dir, "a second: %s", r.error)
	// delete the recipe: its docks stay
	r = dd_run(t, Dry_Dock_Recipe_Delete{id = rid})
	testing.expect(t, r.ok && len(state.dock_recipes) == 0 && len(state.dry_docks) == 2, "deleted, docks stay")
	r = dd_run(t, Dry_Dock_Create{recipe_id = rid})
	testing.expect(t, !r.ok && strings.contains(r.error, "unknown recipe"), r.error)
}

// dry_docks.json round-trips into State as it was; an unreadable one is never overwritten and
// every command refuses.
@(test)
dry_dock_persistence_round_trip :: proc(t: ^testing.T) {
	e, a := dd_env(t)
	context.allocator = a
	r := dd_run(t, Dry_Dock_Create{name = "Keep", resources = dd_list(dd_res("snap", "copy", e.folder), dd_res("api", "clone", e.repo))})
	testing.expectf(t, r.ok, "%s", r.error)
	r = dd_run(t, Dry_Dock_Recipe_Save{name = "R", resources = dd_list(dd_res("x", "symlink", e.other))})
	testing.expect(t, r.ok, r.error)
	Both :: struct {
		docks:   [dynamic]Dry_Dock,
		recipes: [dynamic]Dry_Dock_Recipe,
	}
	before, berr := json.marshal(Both{state.dry_docks, state.dock_recipes}, {}, context.temp_allocator)
	state.dry_docks, state.dock_recipes = nil, nil
	dry_docks_load_state()
	after, aerr := json.marshal(Both{state.dry_docks, state.dock_recipes}, {}, context.temp_allocator)
	testing.expect(t, berr == nil && aerr == nil && len(state.dry_docks) == 1 && len(state.dock_recipes) == 1, "read back")
	testing.expectf(t, string(before) == string(after), "the same docks and recipes back:\n%s\n%s", before, after)
	// unreadable: refused, left as it is
	path := fmt.tprintf("%s/%s", e.data, DRY_DOCKS_FILE)
	testing.expect(t, tk_write(path, "{not json"))
	r = run_command(Dry_Dock_Recipe_Delete{id = "r"}, DD_UI)
	testing.expect(t, !r.ok && strings.contains(r.error, "unreadable"), r.error)
	r = run_command(Dry_Dock_List{}, DD_UI)
	testing.expect(t, !r.ok, "the list refuses too")
	testing.expect_value(t, dd_read(path), "{not json")
	// a file whose invariants are broken (an edited alias twice) is refused the same way
	f := Dry_Docks_File{v = DRY_DOCKS_VERSION}
	f.recipes = make([dynamic]Dry_Dock_Recipe, context.temp_allocator)
	rr := Dry_Dock_Recipe{id = "x"}
	rr.resources = make([dynamic]Dry_Dock_Recipe_Resource, context.temp_allocator)
	append(&rr.resources, Dry_Dock_Recipe_Resource{alias = "a", method = "copy", source_path = "/x"}, Dry_Dock_Recipe_Resource{alias = "A", method = "copy", source_path = "/y"})
	append(&f.recipes, rr)
	data, _ := json.marshal(f, {}, context.temp_allocator)
	testing.expect(t, tk_write(path, string(data)))
	_, lerr := dry_docks_load()
	testing.expect(t, strings.contains(lerr, "twice"), lerr)
}

// dry_dock_check catches each planted fault in a good file (and passes the good one).
@(test)
dry_dock_check_catches_faults :: proc(t: ^testing.T) {
	_, a := dd_env(t)
	context.allocator = a
	// a dock's folder is <data_dir>/docks/<id> (by its real path)
	good :: proc() -> Dry_Docks_File {
		f := Dry_Docks_File{v = DRY_DOCKS_VERSION}
		f.docks = make([dynamic]Dry_Dock, context.temp_allocator)
		root := fmt.tprintf("%s/%s/d", fs_real(data_dir(context.temp_allocator)), DRY_DOCKS_DIR)
		d := Dry_Dock{id = "d", name = "D", root_dir = root}
		d.resources = make([dynamic]Dry_Dock_Resource, context.temp_allocator)
		append(&d.resources, Dry_Dock_Resource{alias = "a", method = "copy", source_path = "/s", mount_path = fmt.tprintf("%s/a", root)})
		append(&d.resources, Dry_Dock_Resource{alias = "b", method = "symlink", source_path = "/s", mount_path = fmt.tprintf("%s/b", root), live_write_warning = DRY_DOCK_LIVE_SYMLINK})
		append(&f.docks, d)
		return f
	}
	// the dock's folder moved, its resources still mounted at their aliases in it
	move :: proc(f: ^Dry_Docks_File, root: string) {
		f.docks[0].root_dir = root
		for &r in f.docks[0].resources do r.mount_path = fmt.tprintf("%s/%s", root, r.alias)
	}
	g := good()
	testing.expect_value(t, dry_dock_check(&g), "")
	faults := [?]proc(f: ^Dry_Docks_File) {
		proc(f: ^Dry_Docks_File) {move(f, "/Users/x")}, // outside the docks' folder
		proc(f: ^Dry_Docks_File) {move(f, fmt.tprintf("%s/%s/other", fs_real(data_dir(context.temp_allocator)), DRY_DOCKS_DIR))}, // another dock's folder
		proc(f: ^Dry_Docks_File) {move(f, fmt.tprintf("%s/%s", fs_real(data_dir(context.temp_allocator)), DRY_DOCKS_DIR))}, // the docks' folder itself
		proc(f: ^Dry_Docks_File) {move(f, fmt.tprintf("%s/%s/d/../../x", fs_real(data_dir(context.temp_allocator)), DRY_DOCKS_DIR))},
		proc(f: ^Dry_Docks_File) {f.docks[0].resources[1].alias = "A"}, // a duplicate by case
		proc(f: ^Dry_Docks_File) {f.docks[0].resources[1].live_write_warning = ""}, // a live one unmarked
		proc(f: ^Dry_Docks_File) {f.docks[0].resources[0].live_write_warning = "x"}, // an isolated one marked
		proc(f: ^Dry_Docks_File) {f.docks[0].resources[0].mount_path = "/elsewhere"},
		proc(f: ^Dry_Docks_File) {f.docks[0].resources[0].method = "hardlink"},
		proc(f: ^Dry_Docks_File) {f.docks[0].resources[0].alias = "../x"; f.docks[0].resources[0].mount_path = "/docks/d/../x"},
		proc(f: ^Dry_Docks_File) {f.docks[0].resources[0].made_branch = true},
		proc(f: ^Dry_Docks_File) {f.docks[0].id = "Bad Id"},
		proc(f: ^Dry_Docks_File) {f.docks[0].root_dir = "relative"},
		proc(f: ^Dry_Docks_File) {append(&f.docks, f.docks[0])}, // an id twice
	}
	for fault, i in faults {
		f := good()
		fault(&f)
		testing.expectf(t, dry_dock_check(&f) != "", "fault %d is caught", i)
	}
}

// The workspaces view carries the docks and recipes, their live-write marks, and paths only for
// this Mac's window.
@(test)
dry_dock_in_the_workspaces_view :: proc(t: ^testing.T) {
	e, a := dd_env(t)
	context.allocator = a
	r := dd_run(t, Dry_Dock_Create{name = "View", resources = dd_list(dd_res("snap", "copy", e.folder), dd_res("live", "symlink", e.other)), open = true})
	testing.expectf(t, r.ok, "%s", r.error)
	project := r.created_id
	r = dd_run(t, Dry_Dock_Recipe_Save{name = "Again", resources = dd_list(dd_res("wt", "worktree", e.repo))})
	testing.expect(t, r.ok, r.error)
	state.live.machine = "harbor-mac"
	state.layout.left_tab = .Docks
	win, _ := ui_view_json(&state, "workspaces", {})
	web, _ := ui_view_json(&state, "workspaces", {web = true})
	hub, _ := ui_view_json(&state, "workspaces", {hub = true})
	testing.expect(t, strings.contains(web, `"host":"harbor-mac"`) && !strings.contains(hub, `"host":"harbor-mac"`), "name the host on the browser's local-only controls, not on a hub")
	for text in ([]string{win, web, hub}) {
		testing.expect(t, strings.contains(text, `"docks_active":true`), "the Bridge needs only workspaces to mark the active yard")
		v, err := jg.parse_string(text, allocator = context.temp_allocator)
		testing.expect(t, err == nil, text)
		o, _ := v.(json.Object)
		docks, _ := o["docks"].(json.Array)
		recipes, _ := o["dock_recipes"].(json.Array)
		if !testing.expect(t, len(docks) == 1 && len(recipes) == 1, text) do continue
		dk, _ := docks[0].(json.Object)
		pid, _ := dk["project"].(json.Float)
		testing.expectf(t, project != 0 && u64(pid) == project, "the dock's project: %v", dk["project"])
		rs, _ := dk["resources"].(json.Array)
		for x in rs {
			xo, _ := x.(json.Object)
			lw, _ := xo["live_write"].(json.Boolean)
			testing.expect_value(t, bool(lw), xo["method"].(json.String) == "symlink")
		}
		rr, _ := recipes[0].(json.Object)["resources"].(json.Array)
		testing.expect(t, len(rr) == 1 && rr[0].(json.Object)["live_write"].(json.Boolean) == true, "a worktree recipe is live")
		testing.expect(t, strings.contains(text, DRY_DOCK_LIVE_WORKTREE) && strings.contains(text, DRY_DOCK_LIVE_SYMLINK), "recipes and docks project their mode-specific warnings")
	}
	result := dd_run(t, Set_Focus{widget = "picker:new_session"})
	testing.expect(t, result.ok && state.selected_project == project, "the idle dock goes straight to New session in that project")
	// The dock's own folder is the launch workspace, not a mounted resource.
	ledger_reset(e.data)
	defer ledger_reset()
	tk_env(t, "DECKHAND_CMD", `printf '%s\n' "$@" > dock-argv`)
	tk_env(t, "SHELL", "/bin/sh")
	testing.expect(t, dd_run(t, Set_Project_Harness{project, .Pi, "model", "dock-model", ""}).ok)
	started := dd_run(t, New_Chat{project_id = project})
	if testing.expect(t, started.ok, started.error) {
		testing.expect(t, tk_wait_exited(find_session(started.created_id).tabs[0].id))
		args := hx_read(fmt.tprintf("%s/dock-argv", find_project(project).cwd))
		testing.expect(t, strings.contains(args, "--model\ndock-model\n"))
	}
	// the docks' part (a project's own label is the projects list's, as before)
	docks_of :: proc(text: string) -> string {return text[strings.index(text, `"docks":`):]}
	testing.expect(t, strings.contains(docks_of(win), e.dir), "the window's docks have their paths")
	testing.expectf(t, !strings.contains(docks_of(web), e.dir) && !strings.contains(docks_of(hub), e.dir), "a browser's and a hub's docks do not: %s", docks_of(web))
}

// Reveal is not a filesystem grant: only the desktop UI may reveal an
// unregistered dock, and only the exact root, never a resource or its parent.
@(test)
dry_dock_reveal_unregistered :: proc(t: ^testing.T) {
	e, a := dd_env(t)
	context.allocator = a
	r := dd_run(t, Dry_Dock_Create{name = "Detached", resources = dd_list(dd_res("snap", "copy", e.folder))})
	if !testing.expect(t, r.ok && len(state.dry_docks) == 1, r.error) do return
	root := state.dry_docks[0].root_dir
	_, _, why := fs_check(root, DD_UI, allow_root = true)
	testing.expect(t, why == FS_NOT_IN_PROJECT, "the dock is not a general project root")
	for caller in ([]Caller{{kind = .UI, web = true}, {kind = .UI, hub = true}, {kind = .Script}, {kind = .Control}}) {
		testing.expect(t, !run_command(Reveal_In_Finder{path = root}, caller).ok, "no remote or non-UI reveal")
	}
	for path in ([]string{fmt.tprintf("%s/snap", root), fmt.tprintf("%s/..", root)}) {
		testing.expect(t, !run_command(Reveal_In_Finder{path = path}, DD_UI).ok, "not a dock root")
	}
	reveal := run_command(Reveal_In_Finder{path = root}, DD_UI)
	testing.expect(t, reveal.ok && fs_model.revealed == root, reveal.error)
}

// A copy leaves out every credential the ordinary copy leaves out (fs_copy_plan's rules: Claude's
// and Codex's sign-in files, a folder that is a credential place by what it holds, secrets), and
// no source may hold Deckhand's own data folder (a copy or link of it would carry dry_docks.json and
// the rest of Deckhand's data into the dock).
@(test)
dry_dock_copy_leaves_credentials_out :: proc(t: ^testing.T) {
	e, a := dd_env(t)
	context.allocator = a
	// a source that holds Deckhand's data folder: refused for every method, nothing made
	for m in ([]string{"copy", "symlink"}) {
		r := dd_run(t, Dry_Dock_Create{name = "Data", resources = dd_list(dd_res("all", m, e.dir))})
		testing.expectf(t, !r.ok && strings.contains(r.error, "Deckhand's own data"), "%s of a folder holding the data folder: %s", m, r.error)
		dd_nothing(t, e, "a source holding the data folder")
	}
	src := fmt.tprintf("%s/dotfiles", e.dir)
	for d in ([]string{".codex", ".claude", "cfg", "sub"}) do os.make_directory_all(fmt.tprintf("%s/%s", src, d))
	files := [?]string{".codex/auth.json", ".claude/.credentials.json", "cfg/.claude.json", "cfg/.claude.json.backup", "cfg/notes.txt", ".netrc", "keep.txt", "sub/keep.txt"}
	for f in files do testing.expect(t, tk_write(fmt.tprintf("%s/%s", src, f), "x\n"))
	r := dd_run(t, Dry_Dock_Create{name = "Creds", resources = dd_list(dd_res("dots", "copy", src))})
	if !testing.expectf(t, r.ok, "created: %s", r.error) do return
	snap := fmt.tprintf("%s/dots", state.dry_docks[0].root_dir)
	for f in files {
		kept := f == "keep.txt" || f == "sub/keep.txt" // cfg holds Claude's account file: a credential place, all of it left out
		testing.expectf(t, os.exists(fmt.tprintf("%s/%s", snap, f)) == kept, "%s: copied %v", f, kept)
	}
}

// A worktree on no branch (detached: the Add form's default) whose HEAD has commits no branch, tag
// or remote reaches is never removed (removing it would orphan them); with no such commits, or
// once a branch holds them, it goes.
@(test)
dry_dock_detached_worktree_keeps_its_commits :: proc(t: ^testing.T) {
	e, a := dd_env(t)
	context.allocator = a
	r := dd_run(t, Dry_Dock_Create{name = "Det", resources = dd_list(dd_res("snap", "copy", e.folder))})
	if !testing.expectf(t, r.ok, "created: %s", r.error) do return
	id := strings.clone(state.dry_docks[0].id, context.temp_allocator)
	root := strings.clone(state.dry_docks[0].root_dir, context.temp_allocator)
	// detached, nothing new: removed
	r = dd_run(t, Dry_Dock_Add_Resource{dock_id = id, alias = "clean", method = "worktree", source_path = e.repo})
	testing.expectf(t, r.ok, "added: %s", r.error)
	r = dd_run(t, Dry_Dock_Remove_Resource{dock_id = id, alias = "clean"})
	testing.expectf(t, r.ok && !os.exists(fmt.tprintf("%s/clean", root)), "a detached worktree with nothing new goes: %s", r.error)
	// detached with a new commit: refused, everything stays
	r = dd_run(t, Dry_Dock_Add_Resource{dock_id = id, alias = "wt", method = "worktree", source_path = e.repo})
	testing.expectf(t, r.ok, "added: %s", r.error)
	wt := fmt.tprintf("%s/wt", root)
	tk_write(fmt.tprintf("%s/n.txt", wt), "new\n")
	dd_git(t, wt, "add", "n.txt")
	dd_git(t, wt, "commit", "-q", "-m", "detached work")
	head := dd_git(t, wt, "rev-parse", "HEAD")
	r = dd_run(t, Dry_Dock_Remove_Resource{dock_id = id, alias = "wt"})
	testing.expectf(t, !r.ok && strings.contains(r.error, "no branch"), "refused: %s", r.error)
	testing.expect(t, os.exists(fmt.tprintf("%s/n.txt", wt)), "its folder stays")
	testing.expect_value(t, len(state.dry_docks[0].resources), 2)
	testing.expect_value(t, dd_git(t, wt, "rev-parse", "HEAD"), head)
	// a branch holds the commit now: removed, and the commit stays on the branch
	dd_git(t, wt, "branch", "saved")
	r = dd_run(t, Dry_Dock_Remove_Resource{dock_id = id, alias = "wt"})
	testing.expectf(t, r.ok && !os.exists(wt), "goes once a branch holds it: %s", r.error)
	testing.expect_value(t, dd_git(t, e.repo, "rev-parse", "saved"), head)
}

// An lstat error other than "no such file" (here: the data folder cannot be searched) is never
// taken for "no file yet": the load fails closed, so a save can never write over the docks.
@(test)
dry_dock_load_fails_closed_on_lstat_errors :: proc(t: ^testing.T) {
	e, a := dd_env(t)
	context.allocator = a
	r := dd_run(t, Dry_Dock_Recipe_Save{name = "Keep me", resources = dd_list(dd_res("x", "symlink", e.other))})
	testing.expect(t, r.ok, r.error)
	path := fmt.tprintf("%s/%s", e.data, DRY_DOCKS_FILE)
	before := dd_read(path)
	cdata := strings.clone_to_cstring(e.data, context.temp_allocator)
	testing.expect(t, posix.chmod(cdata, {.IRUSR, .IWUSR}) == .OK, "chmod")
	_, err := dry_docks_load()
	r = run_command(Dry_Dock_Recipe_Save{name = "Other", resources = dd_list(dd_res("y", "symlink", e.other))}, DD_UI)
	posix.chmod(cdata, {.IRUSR, .IWUSR, .IXUSR})
	testing.expectf(t, err != "", "an unsearchable data folder fails closed: %q", err)
	testing.expect(t, !r.ok, "a command refuses")
	testing.expect_value(t, dd_read(path), before)
}

// A parked confirmation is for the resources the user was shown: a recipe or a resource that
// changes before the answer makes the old token refuse, and nothing is made or removed.
@(test)
dry_dock_confirmation_bound_to_resources :: proc(t: ^testing.T) {
	e, a := dd_env(t)
	context.allocator = a
	r := dd_run(t, Dry_Dock_Recipe_Save{name = "R", resources = dd_list(dd_res("live", "symlink", e.other))})
	testing.expect(t, r.ok, r.error)
	rid := strings.clone(state.dock_recipes[0].id, context.temp_allocator)
	ask := run_command(Dry_Dock_Create{recipe_id = rid}, DD_UI)
	testing.expect(t, ask.error == "needs_confirmation" && strings.contains(ask.confirm_summary, "live"), ask.confirm_summary)
	// the recipe changes before the answer: a worktree the user never saw
	r = dd_run(t, Dry_Dock_Recipe_Save{id = rid, name = "R", resources = dd_list(dd_res("wt", "worktree", e.repo, "dock/r"))})
	testing.expect(t, r.ok, r.error)
	r = run_command(Dry_Dock_Create{recipe_id = rid, confirm = ask.confirm_token}, DD_UI)
	testing.expectf(t, !r.ok, "the old token refuses: %v", r.error)
	testing.expectf(t, len(state.dry_docks) == 0 && len(dd_names(fmt.tprintf("%s/%s", e.data, DRY_DOCKS_DIR))) == 0, "a stale recipe token: nothing made")
	testing.expect_value(t, dd_git(t, e.repo, "branch", "--list", "dock/r"), "")
	// asked again: the question names the worktree now, and its token works
	ask = run_command(Dry_Dock_Create{recipe_id = rid}, DD_UI)
	testing.expect(t, ask.error == "needs_confirmation" && strings.contains(ask.confirm_summary, "wt is a worktree"), ask.confirm_summary)
	r = dd_run(t, Dry_Dock_Create{recipe_id = rid, confirm = ask.confirm_token})
	testing.expectf(t, r.ok, "made: %s", r.error)
	// a resource that changes before a remove is answered: the old token refuses
	id := strings.clone(state.dry_docks[0].id, context.temp_allocator)
	r = dd_run(t, Dry_Dock_Add_Resource{dock_id = id, alias = "snap", method = "copy", source_path = e.folder})
	testing.expect(t, r.ok, r.error)
	ask = run_command(Dry_Dock_Remove_Resource{dock_id = id, alias = "snap"}, DD_UI)
	testing.expect(t, ask.error == "needs_confirmation", ask.error)
	f, lerr := dry_docks_load()
	testing.expect_value(t, lerr, "")
	for &x in f.docks[0].resources do if x.alias == "snap" do x.source_path = e.other
	testing.expect_value(t, dry_docks_save(&f), "")
	r = run_command(Dry_Dock_Remove_Resource{dock_id = id, alias = "snap", confirm = ask.confirm_token}, DD_UI)
	testing.expectf(t, !r.ok, "the old token refuses: %v", r.error)
	testing.expect(t, os.exists(fmt.tprintf("%s/snap/f.txt", state.dry_docks[0].root_dir)), "the copy stays")
}

// One command's git work shares one budget, and a git over it is killed with its whole process
// group (a helper it started, as index-pack, too) before the rollback removes its folder: nothing
// keeps writing into the dock, and nothing is kept. A fake git (first on PATH) starts a child,
// makes the clone's folder and hangs.
@(test)
dry_dock_git_budget_kills_its_process_group :: proc(t: ^testing.T) {
	e, a := dd_env(t)
	context.allocator = a
	bin := fmt.tprintf("%s/bin", e.dir)
	os.make_directory_all(bin)
	pidfile := fmt.tprintf("%s/child.pid", e.dir)
	git := fmt.tprintf(`#!/bin/sh
for a; do last="$a"; done
mkdir -p "$last"
sleep 60 &
echo $! > %s
wait
`, pidfile)
	testing.expect(t, tk_write(fmt.tprintf("%s/git", bin), git))
	os.chmod(fmt.tprintf("%s/git", bin), {.Read_User, .Write_User, .Execute_User})
	tk_env(t, "PATH", fmt.tprintf("%s:%s", bin, os.get_env("PATH", context.temp_allocator)))
	saved := DRY_DOCK_BUDGET
	defer DRY_DOCK_BUDGET = saved
	DRY_DOCK_BUDGET = 700 * time.Millisecond
	started := time.tick_now()
	r := run_command(Dry_Dock_Create{name = "Slow", resources = dd_list(dd_res("a", "clone", e.repo), dd_res("b", "clone", e.repo))}, DD_UI)
	took := time.tick_since(started)
	testing.expectf(t, !r.ok && strings.contains(r.error, "out of time"), "over its budget: %s", r.error)
	testing.expectf(t, took < 5 * time.Second, "the budget is for the whole command (took %v)", took)
	dd_nothing(t, e, "a git over its budget")
	pid, perr := strconv.parse_int(strings.trim_space(dd_read(pidfile)))
	if !testing.expectf(t, perr && pid > 1, "the child's pid: %q", dd_read(pidfile)) do return
	alive := true
	for _ in 0 ..< 100 {
		if posix.kill(posix.pid_t(pid), posix.Signal(0)) != .OK && posix.errno() == .ESRCH {alive = false; break}
		time.sleep(20 * time.Millisecond)
	}
	if alive do posix.kill(posix.pid_t(pid), .SIGKILL) // never left behind by the test
	testing.expect(t, !alive, "git's child was killed with it")
}

@(test)
dry_dock_nonlive_control_confirmation_bound_to_target :: proc(t: ^testing.T) {
	e, a := dd_env(t)
	context.allocator = a
	ctl := Caller{kind = .Control}

	// Non-live recipe (copy): parked by .Control under Balanced; mutating the recipe before UI confirms
	// MUST invalidate the parked confirmation (both non-live -> non-live and non-live -> live).
	testing.expect(t, run_command(Set_Permission_Level{level = .Balanced}, DD_UI).ok)
	r := dd_run(t, Dry_Dock_Recipe_Save{name = "Snap", resources = dd_list(dd_res("snap", "copy", e.folder))})
	testing.expect(t, r.ok, r.error)
	rid := strings.clone(state.dock_recipes[0].id, context.temp_allocator)

	// Case 1: non-live recipe source_path mutated before confirm.
	ask := run_command(Dry_Dock_Create{recipe_id = rid}, ctl)
	testing.expectf(t, !ask.ok && ask.error == "needs_confirmation" && ask.confirm_by_user, "Balanced parks non-live create: %s", ask.error)
	if testing.expect_value(t, len(state.pending_confirmations), 1) {
		tok := state.pending_confirmations[0].token
		testing.expect(t, dd_run(t, Dry_Dock_Recipe_Save{id = rid, name = "Snap", resources = dd_list(dd_res("snap", "copy", e.other))}).ok)
		r_stale := run_command(Dry_Dock_Create{recipe_id = rid, confirm = tok}, DD_UI)
		testing.expectf(t, !r_stale.ok && strings.contains(r_stale.error, "changed since you were asked"), "stale non-live recipe rejected: %s", r_stale.error)
		testing.expect_value(t, len(state.dry_docks), 0)
	}

	// Case 2: non-live recipe mutated into a live symlink before confirm.
	ask = run_command(Dry_Dock_Create{recipe_id = rid}, ctl)
	testing.expect(t, !ask.ok && ask.error == "needs_confirmation")
	if testing.expect_value(t, len(state.pending_confirmations), 1) {
		tok := state.pending_confirmations[0].token
		testing.expect(t, dd_run(t, Dry_Dock_Recipe_Save{id = rid, name = "Snap", resources = dd_list(dd_res("snap", "symlink", e.other))}).ok)
		r_stale := run_command(Dry_Dock_Create{recipe_id = rid, confirm = tok}, DD_UI)
		testing.expectf(t, !r_stale.ok && strings.contains(r_stale.error, "changed since you were asked"), "stale recipe escalated to live rejected: %s", r_stale.error)
		testing.expect_value(t, len(state.dry_docks), 0)
	}

	// Case 3: symlink Dry_Dock_Remove_Resource parked by .Control, then target resource mutated before confirm.
	r = dd_run(t, Dry_Dock_Create{name = "Sym", resources = dd_list(dd_res("link", "symlink", e.other))})
	testing.expect(t, r.ok, r.error)
	did := strings.clone(state.dry_docks[0].id, context.temp_allocator)
	ask = run_command(Dry_Dock_Remove_Resource{dock_id = did, alias = "link"}, ctl)
	testing.expectf(t, !ask.ok && ask.error == "needs_confirmation" && ask.confirm_by_user, "Balanced parks symlink remove: %s", ask.error)
	if testing.expect_value(t, len(state.pending_confirmations), 1) {
		tok := state.pending_confirmations[0].token
		f, lerr := dry_docks_load()
		testing.expect_value(t, lerr, "")
		for &x in f.docks[0].resources do if x.alias == "link" do x.source_path = e.folder
		testing.expect_value(t, dry_docks_save(&f), "")
		r_stale := run_command(Dry_Dock_Remove_Resource{dock_id = did, alias = "link", confirm = tok}, DD_UI)
		testing.expectf(t, !r_stale.ok && strings.contains(r_stale.error, "changed since you were asked"), "stale symlink remove rejected: %s", r_stale.error)
		testing.expect_value(t, len(state.dry_docks[0].resources), 1)
	}
}
