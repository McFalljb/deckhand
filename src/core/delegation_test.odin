package core

// D16 delegated agent access (delegation.odin): the J9 journey (Release-Plan §09 "Remember,
// narrow and revoke") through the real commands, the decision's refusals, the hard invariants
// no grant reaches, the conservative Safety Dial migration and a small exhaustive state machine
// of a grant's lifecycle checked against a reference model.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

@(private = "file")
Dg_Fx :: struct {
	root, data: string,
}

@(private = "file")
Dg_Teardown :: struct {
	prev_state: State,
}

@(private = "file")
dg_fx :: proc(t: ^testing.T, tag: string) -> (fx: Dg_Fx, alloc: runtime.Allocator) {
	heap := runtime.heap_allocator()
	context.allocator = heap
	testing.cleanup(t, proc(_: rawptr) {
		context.allocator = runtime.heap_allocator()
		free_all(context.temp_allocator)
	}, nil)
	root := tk_dir(t, fmt.tprintf("dg-%s", tag))
	data := fmt.tprintf("%s/data", root)
	home := fmt.tprintf("%s/home", root)
	for sub in ([6]string{data, home, fmt.tprintf("%s/claude", root), fmt.tprintf("%s/pi", root), fmt.tprintf("%s/codex", root), fmt.tprintf("%s/copilot", root)}) {
		os.make_directory_all(sub)
	}
	tk_env(t, "DECKHAND_DATA_DIR", data)
	tk_env(t, "HOME", home)
	tk_env(t, "CLAUDE_CONFIG_DIR", fmt.tprintf("%s/claude", root))
	tk_env(t, "PI_CODING_AGENT_DIR", fmt.tprintf("%s/pi", root))
	tk_env(t, "CODEX_HOME", fmt.tprintf("%s/codex", root))
	tk_env(t, "COPILOT_HOME", fmt.tprintf("%s/copilot", root))
	tk_home(t, data)
	td := new(Dg_Teardown, heap)
	td.prev_state = state
	testing.cleanup(t, proc(p: rawptr) {
		heap := runtime.heap_allocator()
		context.allocator = heap
		td := (^Dg_Teardown)(p)
		mod_host_reset()
		ledger_reset()
		delegation_reset()
		for &n in state.notices.items do notice_free(&n)
		delete(state.notices.items)
		state.notices = {}
		state = td.prev_state
		free(td, heap)
	}, td)
	_ = tk_reset()
	ledger_reset(data)
	mod_host_reset(data, no_spawn = true)
	delegation_reset(data)
	state.settings.mods_enabled = true
	state.settings.mods_paused = false
	state.settings.permission_level = .Balanced
	state.settings.dial_mods = .Balanced
	state.settings.dial_atlas_memory = .Balanced
	state.settings.dial_atlas_skills = .Balanced
	return {root = root, data = data}, heap
}

@(private = "file")
dg_toml :: proc(id: string, created_by := "user", caps := `"display"`, ver := "1.0") -> string {
	return fmt.tprintf("id = \"%s\"\nversion = \"%s\"\napi = 1\ncreated_by = \"%s\"\ncapabilities = [%s]\n", id, ver, created_by, caps)
}

// An agent: a Claude tab of account <account> in project <project>, calling as its control token.
@(private = "file")
dg_agent :: proc(tab_id, project: u64, account := "/accounts/work") -> Caller {
	tabs := make([dynamic]Tab)
	append(&tabs, Tab{id = tab_id, kind = Agent_Tab{harness = .Claude, account = account}, status = .Running})
	append(&state.open_sessions, Open_Session{id = tab_id, project_id = project, agent = .Claude, tabs = tabs})
	return {kind = .Control, tab_id = tab_id}
}

@(private = "file")
DG_UI := Caller{kind = .UI}

// The agent dg_agent's default account (/accounts/work) is.
@(private = "file")
dg_work :: proc() -> string {return delegation_account_profile("/accounts/work")}

@(private = "file")
dg_grant :: proc(t: ^testing.T, targets: []string, duration := Grant_Duration.Until_Revoked, profile := "", actions := []string{"mod_source"}, loc := #caller_location) -> u64 {
	r := run_command(Grant_Create{harness = "claude", profile = profile != "" ? profile : dg_work(), actions = actions, targets = targets, duration = duration, created_from = .Ui_Action}, DG_UI)
	testing.expectf(t, r.ok && r.created_id != 0, "grant_create: %s", r.error, loc = loc)
	return r.created_id
}

@(private = "file")
dg_lua :: proc(fx: Dg_Fx, id: string) -> string {
	b, err := os.read_entire_file(fmt.tprintf("%s/mods/%s/%s", fx.data, id, MOD_ENTRY_FILE), context.temp_allocator)
	return err == nil ? string(b) : "<missing>"
}

@(private = "file")
dg_user_mod :: proc(t: ^testing.T, id: string, caps := `"display"`, lua := "return 0\n") {
	r := run_command(Mod_Propose{id = id, manifest_toml = dg_toml(id, caps = caps), init_lua = lua}, DG_UI)
	testing.expectf(t, r.ok, "the user's own mod %s: %s", id, r.error)
}

@(private = "file")
dg_save :: proc(id, lua: string, agent: Caller) -> Result {
	return run_command(Mod_Propose{id = id, manifest_toml = dg_toml(id), init_lua = lua, why = "iterate", base_hash = dg_disk_hash(id)}, agent)
}

@(private = "file")
dg_check :: proc(t: ^testing.T, loc := #caller_location) {
	s := delegation_store()
	testing.expectf(t, delegation_data_check(&s.data) == "", "delegation_data_check: %s", delegation_data_check(&s.data), loc = loc)
	testing.expectf(t, mod_host_state_check() == "", "mod_host_state_check: %s", mod_host_state_check(), loc = loc)
}

@(private = "file")
dg_group :: proc(id: u64) -> (Grant_Group, bool) {
	s := delegation_store()
	for g in s.data.groups do if g.id == id do return g, true
	return {}, false
}

@(private = "file")
dg_grant_rec :: proc(id: u64) -> (Grant, bool) {
	s := delegation_store()
	for g in s.data.grants do if g.id == id do return g, true
	return {}, false
}

// The number from `"key":N` in a result's data (0: none).
@(private = "file")
dg_num :: proc(data, key: string) -> u64 {
	k := fmt.tprintf(`"%s":`, key)
	i := strings.index(data, k)
	if i < 0 do return 0
	n: u64
	for c in data[i + len(k):] {
		if c < '0' || c > '9' do break
		n = n * 10 + u64(c - '0')
	}
	return n
}

@(private = "file")
dg_ledger_who :: proc(entry_id, who: string) -> int {
	d, err := ledger_begin_admission()
	defer ledger_end_admission()
	if err != "" do return -1
	n := 0
	for ch in d.changes do if ch.entry_id == entry_id && ch.who == who && ch.action == .Recorded do n += 1
	return n
}

// ---- J9: durable grant, 20 saves = zero prompts and one undo entry, relaunch and follow-up ----

@(test)
delegation_j9_twenty_saves_relaunch_follow_up :: proc(t: ^testing.T) {
	fx, alloc := dg_fx(t, "j9")
	context.allocator = alloc
	dg_user_mod(t, "compact-sidebar")
	agent := dg_agent(501, 42)
	gid := dg_grant(t, {"mod:compact-sidebar"})

	path := delegation_path(delegation_store())
	st: posix.stat_t
	testing.expect(t, posix.lstat(strings.clone_to_cstring(path, context.temp_allocator), &st) == .OK && posix.S_ISREG(st.st_mode))
	testing.expect(t, st.st_mode & (posix.S_IRWXU | posix.S_IRWXG | posix.S_IRWXO) == {.IRUSR, .IWUSR}, "grants.json is 0600")

	notices_before := len(state.notices.items)
	for i in 1 ..= 20 {
		r := dg_save("compact-sidebar", fmt.tprintf("return %d\n", i), agent)
		testing.expectf(t, r.ok && strings.contains(r.data, `"applied":true`) && strings.contains(r.data, `"decision":"allow"`), "save %d: %s %s", i, r.error, r.data)
	}
	testing.expect_value(t, dg_lua(fx, "compact-sidebar"), "return 20\n")
	// zero prompts: no bell entry, no pending approval, nothing parked
	testing.expect_value(t, len(state.notices.items), notices_before)
	testing.expect_value(t, mod_pending_count_refresh(), 0)
	rec := mod_host.mods["compact-sidebar"]
	testing.expect(t, rec != nil && mod_status(rec) == .Loaded && !rec.has_candidate && rec.approved.manifest.created_by == "user")
	// one history entry holding all 20 saves; every ledger record names the grant
	s := delegation_store()
	testing.expect_value(t, len(s.data.groups), 1)
	grp := s.data.groups[0]
	testing.expect(t, grp.grant_id == gid && grp.commits == 20 && grp.state == .Open && grp.target == Grant_Target{.Mod, "compact-sidebar"})
	testing.expect_value(t, dg_ledger_who("mod:compact-sidebar", fmt.tprintf("grant:%d", gid)), 20)
	// the global mod breaker never counts grant work
	testing.expect(t, !mod_check_circuit_breaker(apply_pause = false).tripped)
	dg_check(t)

	// relaunch: the grant and the history are still there; the same profile (another tab, a new
	// session) goes on without asking, in a new history entry
	delegation_reset(fx.data)
	agent2 := dg_agent(502, 42)
	r := dg_save("compact-sidebar", "return 21\n", agent2)
	testing.expectf(t, r.ok && strings.contains(r.data, `"applied":true`), "follow-up after relaunch: %s %s", r.error, r.data)
	testing.expect_value(t, len(s.data.groups), 2)
	testing.expect(t, s.data.groups[0].state == .Closed && s.data.groups[1].commits == 1 && s.data.groups[1].state == .Open)
	testing.expect_value(t, len(state.notices.items), notices_before)

	// the user's list shows who can change what, until when, and the history
	lr := run_command(Grant_List{}, DG_UI)
	testing.expect(t, lr.ok && strings.contains(lr.data, fmt.tprintf(`"profile":"%s"`, dg_work())) && strings.contains(lr.data, `"targets":["mod:compact-sidebar"]`) &&
		strings.contains(lr.data, `"duration":"until_revoked"`) && strings.contains(lr.data, `"commits":20`) && strings.contains(lr.data, `"state":"active"`))
	dg_check(t)
}

@(test)
delegation_until_revoked_survives_relaunch :: proc(t: ^testing.T) {
	fx, alloc := dg_fx(t, "durable")
	context.allocator = alloc
	s := delegation_store()
	gc := Grant_Caller{agent = {"claude", dg_work()}, project = 42, source = .Tool_Call}
	target := Grant_Target{.Mod, "m1"}
	gid := dg_grant(t, {"mod:m1"})
	for _ in 0 ..< 3 {
		delegation_reset(fx.data) // relaunch
		d := delegation_check(s, gc, .Mod_Source, target, "")
		allow, ok := d.(Grant_Allow)
		testing.expect(t, ok && allow.grant_id == gid, "an until-revoked grant holds across relaunches")
	}
	// revocation is durable too, and a revoked grant never comes back by resume
	testing.expect(t, run_command(Grant_Revoke{id = gid}, DG_UI).ok)
	delegation_reset(fx.data)
	_, allowed := delegation_check(s, gc, .Mod_Source, target, "").(Grant_Allow)
	testing.expect(t, !allowed, "revoked survives relaunch")
	testing.expect(t, !run_command(Grant_Resume{id = gid}, DG_UI).ok)
	g, _ := dg_grant_rec(gid)
	testing.expect(t, g.state == .Revoked && g.ended == "revoked by the user")
	lr := run_command(Grant_List{}, DG_UI)
	testing.expect(t, lr.ok && !strings.contains(lr.data, fmt.tprintf(`"id":%d,`, gid)), "revoked grants listed only with all")
	testing.expect(t, strings.contains(run_command(Grant_List{all = true}, DG_UI).data, `"state":"revoked"`))

	// grants.json is never read through a symlink: nothing is allowed, nothing is written over it
	path := delegation_path(s)
	target_file := fmt.tprintf("%s/elsewhere.json", fx.root)
	testing.expect(t, os.rename(path, target_file) == nil)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(target_file, context.temp_allocator), strings.clone_to_cstring(path, context.temp_allocator)) == .OK)
	delegation_reset(fx.data)
	testing.expect(t, run_command(Grant_Create{harness = "claude", profile = "work", actions = {"mod_source"}, targets = {"mod:m1"}, duration = .Until_Revoked, created_from = .Ui_Action}, DG_UI).ok == false)
	_, allowed = delegation_check(s, gc, .Mod_Source, target, "").(Grant_Allow)
	testing.expect(t, !allowed)
	testing.expect(t, strings.contains(run_command(Grant_List{}, DG_UI).data, `"error":`))
	dg_check(t)
}

// ---- Once and Session ----

@(test)
delegation_once_and_session_expiry :: proc(t: ^testing.T) {
	fx, alloc := dg_fx(t, "expiry")
	context.allocator = alloc
	dg_user_mod(t, "once-mod")
	dg_user_mod(t, "sess-mod")
	agent := dg_agent(501, 42)
	once := dg_grant(t, {"mod:once-mod"}, duration = .Once)
	r := dg_save("once-mod", "return 1\n", agent)
	testing.expect(t, r.ok && strings.contains(r.data, `"applied":true`))
	r = dg_save("once-mod", "return 2\n", agent)
	testing.expectf(t, r.ok && strings.contains(r.data, `"applied":false`) && strings.contains(r.data, `"decision":"propose"`), "a used once grant: preview only (%s)", r.data)
	testing.expect_value(t, dg_lua(fx, "once-mod"), "return 1\n")
	g, _ := dg_grant_rec(once)
	testing.expect(t, g.state == .Revoked && g.ended == "used once")

	sess := dg_grant(t, {"mod:sess-mod"}, duration = .Session)
	testing.expect(t, strings.contains(dg_save("sess-mod", "return 1\n", agent).data, `"applied":true`))
	testing.expect(t, strings.contains(dg_save("sess-mod", "return 2\n", agent).data, `"applied":true`))
	delegation_reset(fx.data) // the session (this launch) ends
	r = dg_save("sess-mod", "return 3\n", agent)
	testing.expect(t, r.ok && strings.contains(r.data, `"applied":false`))
	testing.expect_value(t, dg_lua(fx, "sess-mod"), "return 2\n")
	g, _ = dg_grant_rec(sess)
	testing.expect(t, g.state == .Revoked && g.ended == "session ended")
	testing.expect(t, !run_command(Grant_Resume{id = sess}, DG_UI).ok, "an ended session grant is not resumed")
	dg_check(t)
}

// ---- denials: another workspace, another profile, untrusted provenance, self-authorization ----

@(test)
delegation_denials :: proc(t: ^testing.T) {
	fx, alloc := dg_fx(t, "deny")
	context.allocator = alloc
	s := delegation_store()
	dg_user_mod(t, "harbor-ui")
	gid := dg_grant(t, {"mod:harbor-ui", "project:42"})
	in_harbor := dg_agent(501, 42)
	in_beacon := dg_agent(502, 7)
	other_profile := dg_agent(503, 42, account = "/accounts/personal")
	before := dg_lua(fx, "harbor-ui")

	// another workspace: one decision for the difference, nothing written
	r := dg_save("harbor-ui", "return 'beacon'\n", in_beacon)
	testing.expectf(t, r.ok && strings.contains(r.data, `"decision":"ask_material"`) && strings.contains(r.data, `"applied":false`), "%s", r.data)
	// another profile of the same harness: no access at all
	r = dg_save("harbor-ui", "return 'other'\n", other_profile)
	testing.expectf(t, r.ok && strings.contains(r.data, `"decision":"propose"`) && strings.contains(r.data, `"applied":false`), "%s", r.data)
	testing.expect_value(t, dg_lua(fx, "harbor-ui"), before)
	// the authorized case does change state
	testing.expect(t, strings.contains(dg_save("harbor-ui", "return 'harbor'\n", in_harbor).data, `"applied":true`))

	// a request from a file, terminal text, a pasted document, generated Lua or an agent's own say:
	// denied even inside the grant
	for src in ([]Grant_Source{.Pasted_Document, .Repo_File, .Terminal_Text, .Generated_Lua, .Agent_Assertion}) {
		d := delegation_check(s, {agent = {"claude", dg_work()}, project = 42, source = src}, .Mod_Source, {.Mod, "harbor-ui"}, "")
		_, denied := d.(Grant_Deny)
		testing.expectf(t, denied, "%v must be denied", src)
	}
	_, ok := delegation_check(s, {agent = {"claude", dg_work()}, project = 42, source = .Tool_Call}, .Mod_Source, {.Mod, "harbor-ui"}, "").(Grant_Allow)
	testing.expect(t, ok, "the same request as a tool call of the granted agent is allowed")
	// a mod (generated Lua) editing the user's mod: refused outright
	mc := Caller{kind = .Mod, mod_id = "harbor-ui", mod_caps = MOD_CAPS_ALL}
	testing.expect(t, !run_command(Mod_Propose{id = "harbor-ui", manifest_toml = dg_toml("harbor-ui"), init_lua = "return 'lua'\n"}, mc).ok)
	// a caller without a stable identity (no tab) and a pid for a profile
	testing.expect(t, !run_command(Mod_Propose{id = "harbor-ui", manifest_toml = dg_toml("harbor-ui"), init_lua = "return 'x'\n"}, Caller{kind = .Control}).ok)
	testing.expect(t, !run_command(Grant_Create{harness = "claude", profile = "48213", actions = {"mod_source"}, targets = {"mod:harbor-ui"}, duration = .Until_Revoked, created_from = .Ui_Action}, DG_UI).ok)
	testing.expect_value(t, dg_lua(fx, "harbor-ui"), "return 'harbor'\n")

	// self-authorization: no agent, script, tab or mod creates, resumes or widens a grant
	grants_before := len(s.data.grants)
	create := Grant_Create{harness = "claude", profile = "work", actions = {"mod_source", "theme"}, targets = {"mod:harbor-ui"}, duration = .Until_Revoked, created_from = .Ui_Action}
	for c in ([]Caller{in_harbor, {kind = .Script}, {kind = .Panel, tab_id = 501}, mc, {kind = .Control}}) {
		testing.expectf(t, !run_command(create, c).ok, "%v must not create a grant", c.kind)
		testing.expect(t, !run_command(Grant_Resume{id = gid}, c).ok)
		testing.expect(t, !run_command(Grant_Narrow{id = gid, actions = {"mod_source"}}, c).ok)
	}
	_, err := delegation_grant_create(s, in_harbor, create)
	testing.expect(t, err != "", "the route itself refuses an agent, not only the command table")
	// a request's text is no grant, even from the user's UI
	for src in ([]Grant_Source{.Tool_Call, .Pasted_Document, .Repo_File, .Terminal_Text, .Generated_Lua, .Agent_Assertion}) {
		c := create
		c.created_from = src
		testing.expectf(t, !run_command(c, DG_UI).ok, "%v never creates a grant", src)
	}
	testing.expect_value(t, len(s.data.grants), grants_before)
	// narrowing never widens
	testing.expect(t, !run_command(Grant_Narrow{id = gid, actions = {"mod_source", "theme"}}, DG_UI).ok)
	testing.expect(t, !run_command(Grant_Narrow{id = gid, targets = {"mod:other"}}, DG_UI).ok)

	// a paired browser is the user: it may pause or revoke at once, but gives access only right
	// after pairing
	web_c := Caller{kind = .UI, web = true, web_device = web_device_key("dgdevice0001")}
	testing.expect(t, !run_command(create, web_c).ok, "an unpaired or stale browser cannot grant")
	add_device :: proc(paired: i64) {
		append(&web.devices, Web_Device{id = strings.clone("dgdevice0001"), name = strings.clone("phone"), paired = paired})
	}
	add_device(delegation_now() - 2 * GRANT_WEB_FRESH_SECS)
	testing.expect(t, !run_command(create, web_c).ok, "a pairing older than the window cannot grant")
	web.devices[len(web.devices) - 1].paired = delegation_now()
	testing.expect(t, run_command(create, web_c).ok, "a freshly paired browser may grant")
	testing.expect(t, run_command(Grant_Pause{id = gid}, web_c).ok)
	d := pop(&web.devices)
	delete(d.id)
	delete(d.name)
	dg_check(t)
}

// ---- in-flight revocation, pause, narrowing and a concurrent edit are declined at commit ----

@(test)
delegation_mid_flight_revocation :: proc(t: ^testing.T) {
	fx, alloc := dg_fx(t, "midflight")
	context.allocator = alloc
	s := delegation_store()
	dg_user_mod(t, "live-mod")
	agent := dg_agent(501, 42)
	gid := dg_grant(t, {"mod:live-mod", "mod:kept"})
	gc := delegation_caller_of(agent)
	testing.expect(t, gc.agent == Agent_Ref{"claude", dg_work()} && gc.project == 42 && gc.source == .Tool_Call)
	target := Grant_Target{.Mod, "live-mod"}

	type_ok :: proc(d: Grant_Decision) -> bool {_, ok := d.(Grant_Allow); return ok}
	ticket, d := delegation_begin(s, gc, .Mod_Source, target, "rev1")
	testing.expect(t, type_ok(d) && ticket.grant_id == gid)
	testing.expect(t, type_ok(delegation_commit_check(s, ticket, "rev1")))
	testing.expect(t, !type_ok(delegation_commit_check(s, ticket, "rev2")), "the target changed since the check")
	testing.expect(t, run_command(Grant_Pause{id = gid}, DG_UI).ok)
	testing.expect(t, !type_ok(delegation_commit_check(s, ticket, "rev1")), "paused mid-flight")
	testing.expect(t, run_command(Grant_Resume{id = gid}, DG_UI).ok)
	testing.expect(t, type_ok(delegation_commit_check(s, ticket, "rev1")))
	testing.expect(t, run_command(Grant_Narrow{id = gid, targets = {"mod:kept"}}, DG_UI).ok)
	testing.expect(t, !type_ok(delegation_commit_check(s, ticket, "rev1")), "narrowed out mid-flight")

	// through the real route: an edit, a revocation, then the late write is declined
	gid2 := dg_grant(t, {"mod:live-mod"})
	testing.expect(t, strings.contains(dg_save("live-mod", "return 1\n", agent).data, `"applied":true`))
	ticket2, _ := delegation_begin(s, gc, .Mod_Source, target, "x")
	testing.expect(t, run_command(Grant_Revoke{id = gid2}, DG_UI).ok)
	testing.expect(t, !type_ok(delegation_commit_check(s, ticket2, "x")))
	r := dg_save("live-mod", "return 2\n", agent)
	testing.expect(t, r.ok && strings.contains(r.data, `"applied":false`))
	testing.expect_value(t, dg_lua(fx, "live-mod"), "return 1\n")
	// revoking undid nothing: the agent's earlier write stays until the user undoes it
	g, _ := dg_grant_rec(gid2)
	testing.expect(t, g.state == .Revoked && g.groups == 1)
	dg_check(t)
}

// ---- conflict-aware undo ----

@(test)
delegation_conflict_aware_undo :: proc(t: ^testing.T) {
	fx, alloc := dg_fx(t, "undo")
	context.allocator = alloc
	s := delegation_store()
	dg_user_mod(t, "inspector", lua = "return 'base'\n")
	agent := dg_agent(501, 42)
	gid := dg_grant(t, {"mod:inspector"})
	base_hash := strings.clone(mod_host.mods["inspector"].approved.hash)
	for i in 1 ..= 3 do testing.expect(t, strings.contains(dg_save("inspector", fmt.tprintf("return %d\n", i), agent).data, `"applied":true`))
	g1 := s.data.groups[0].id
	delegation_close_groups(s, gid)
	testing.expect(t, strings.contains(dg_save("inspector", "return 4\n", agent).data, `"applied":true`))
	g2 := s.data.groups[1].id

	// the user edits the mod by hand after the agent: undoing either batch compares instead
	manual := Mod_Propose{id = "inspector", manifest_toml = dg_toml("inspector"), init_lua = "return 'mine'\n"}
	testing.expect(t, run_command(manual, DG_UI).ok)
	for gid_undo in ([]u64{g1, g2}) {
		r := run_command(Grant_Undo_Group{group = gid_undo}, DG_UI)
		testing.expectf(t, r.ok && strings.contains(r.data, `"conflict":true`) && strings.contains(r.data, `"undone":false`), "%s", r.data)
		testing.expect_value(t, dg_lua(fx, "inspector"), "return 'mine'\n")
	}
	grp, _ := dg_group(g2)
	testing.expect(t, grp.state != .Undone)

	// without a later edit: the whole batch goes back at once, to exactly what it was before
	testing.expect(t, run_command(Mod_Propose{id = "inspector", manifest_toml = dg_toml("inspector"), init_lua = "return 'base'\n"}, DG_UI).ok)
	gid3 := dg_grant(t, {"mod:inspector"}, profile = delegation_account_profile("/accounts/review"))
	reviewer := dg_agent(502, 42, account = "/accounts/review")
	for i in 1 ..= 5 do testing.expect(t, strings.contains(dg_save("inspector", fmt.tprintf("return 'r%d'\n", i), reviewer).data, `"applied":true`))
	g3 := s.data.groups[len(s.data.groups) - 1]
	testing.expect(t, g3.grant_id == gid3 && g3.commits == 5)
	r := run_command(Grant_Undo_Group{group = g3.id}, DG_UI)
	testing.expectf(t, r.ok && strings.contains(r.data, `"undone":true`), "%s %s", r.error, r.data)
	testing.expect_value(t, dg_lua(fx, "inspector"), "return 'base'\n")
	testing.expect_value(t, mod_host.mods["inspector"].approved.hash, base_hash)
	testing.expect(t, !run_command(Grant_Undo_Group{group = g3.id}, DG_UI).ok, "an undone group is not undone twice")
	// undo is the user's: never an agent's
	testing.expect(t, !run_command(Grant_Undo_Group{group = g1}, agent).ok)
	dg_check(t)
}

// ---- the narrowed breaker ----

@(test)
delegation_breaker_suspends_only_the_grant :: proc(t: ^testing.T) {
	fx, alloc := dg_fx(t, "breaker")
	context.allocator = alloc
	s := delegation_store()
	dg_user_mod(t, "noisy")
	dg_user_mod(t, "calm")
	agent := dg_agent(501, 42)
	noisy := dg_grant(t, {"mod:noisy"})
	calm := dg_grant(t, {"mod:calm"})

	// 1. Balanced (default): >= 10 groups & > 50% undone suspends only the noisy grant.
	groups_bal: [10]u64
	for i in 0 ..< 10 {
		r := dg_save("noisy", fmt.tprintf("return %d\n", i + 1), agent)
		if !testing.expectf(t, strings.contains(r.data, `"applied":true`), "bal save %d: %s %s", i, r.error, r.data) do return
		if !testing.expectf(t, len(s.data.groups) > 0, "no group after save %d: %s", i, r.data) do return
		groups_bal[i] = s.data.groups[len(s.data.groups) - 1].id
		delegation_close_groups(s, noisy)
	}
	testing.expect(t, strings.contains(dg_save("calm", "return 1\n", agent).data, `"applied":true`))
	// 5 of 10 undone (exactly 50%): holds.
	for i := 9; i >= 5; i -= 1 {
		r := run_command(Grant_Undo_Group{group = groups_bal[i]}, DG_UI)
		testing.expectf(t, r.ok && strings.contains(r.data, `"suspended":false`), "bal undo %d: %s %s", i, r.error, r.data)
	}
	// 6th of 10 undone (60% > 50%): trips only noisy.
	r := run_command(Grant_Undo_Group{group = groups_bal[4]}, DG_UI)
	testing.expectf(t, r.ok && strings.contains(r.data, `"suspended":true`), "%s", r.data)
	g, _ := dg_grant_rec(noisy)
	testing.expect_value(t, g.state, Grant_State.Suspended_Breaker)
	c, _ := dg_grant_rec(calm)
	testing.expect_value(t, c.state, Grant_State.Active)
	testing.expect(t, !state.settings.mods_paused && !mod_check_circuit_breaker(apply_pause = false).tripped, "no global pause")
	testing.expect(t, strings.contains(dg_save("noisy", "return 99\n", agent).data, `"applied":false`))
	testing.expect(t, strings.contains(dg_save("calm", "return 2\n", agent).data, `"applied":true`))
	testing.expect(t, run_command(Grant_Resume{id = noisy}, DG_UI).ok)
	testing.expect(t, strings.contains(dg_save("noisy", "return 100\n", agent).data, `"applied":true`))
	delegation_close_groups(s, noisy)

	// 2. Strict: >= 5 groups & > 30% undone suspends.
	testing.expect(t, run_command(Grant_Resume{id = noisy}, DG_UI).ok)
	groups_strict: [5]u64
	for i in 0 ..< 5 {
		r := dg_save("noisy", fmt.tprintf("return %d\n", 200 + i), agent)
		if !testing.expectf(t, strings.contains(r.data, `"applied":true`), "strict save %d: %s %s", i, r.error, r.data) do return
		groups_strict[i] = s.data.groups[len(s.data.groups) - 1].id
		delegation_close_groups(s, noisy)
	}
	testing.expect(t, run_command(Set_Permission_Level{level = .Strict}, DG_UI).ok)
	r = run_command(Grant_Undo_Group{group = groups_strict[4]}, DG_UI)
	testing.expectf(t, r.ok && strings.contains(r.data, `"suspended":false`), "strict 1/5: %s", r.data)
	r = run_command(Grant_Undo_Group{group = groups_strict[3]}, DG_UI) // 2 of 5 (40% > 30%)
	testing.expectf(t, r.ok && strings.contains(r.data, `"suspended":true`), "strict 2/5: %s", r.data)
	g, _ = dg_grant_rec(noisy)
	testing.expect_value(t, g.state, Grant_State.Suspended_Breaker)

	// 3. Free: breaker is off (never trips even past 50%).
	testing.expect(t, run_command(Set_Permission_Level{level = .Free}, DG_UI).ok)
	testing.expect(t, run_command(Grant_Resume{id = noisy}, DG_UI).ok)
	groups_free: [10]u64
	for i in 0 ..< 10 {
		r := dg_save("noisy", fmt.tprintf("return %d\n", 300 + i), agent)
		if !testing.expectf(t, strings.contains(r.data, `"applied":true`), "free save %d: %s %s", i, r.error, r.data) do return
		groups_free[i] = s.data.groups[len(s.data.groups) - 1].id
		delegation_close_groups(s, noisy)
	}
	for i := 9; i >= 3; i -= 1 { // 7 of 10 (70%) undone
		r := run_command(Grant_Undo_Group{group = groups_free[i]}, DG_UI)
		testing.expectf(t, r.ok && strings.contains(r.data, `"suspended":false`), "free undo %d: %s", i, r.data)
	}
	g, _ = dg_grant_rec(noisy)
	testing.expect_value(t, g.state, Grant_State.Active)
	testing.expect(t, run_command(Set_Permission_Level{level = .Balanced}, DG_UI).ok)
	dg_check(t)
}

// ---- conservative Safety Dial migration (every dial combination) ----

@(test)
delegation_legacy_dial_migration :: proc(t: ^testing.T) {
	fx, alloc := dg_fx(t, "dial")
	context.allocator = alloc
	s := delegation_store()
	strict_seen, free_seen := 0, 0
	for mods in Safety_Dial do for mem in Safety_Dial do for skills in Safety_Dial {
		_ = os.remove(delegation_path(s))
		state.settings.dial_mods, state.settings.dial_atlas_memory, state.settings.dial_atlas_skills = mods, mem, skills
		delegation_reset(fx.data)
		want: bit_set[Safety_Area; u8]
		if mods == .Strict do want += {.Mods}
		if mem == .Strict do want += {.Atlas_Memory}
		if skills == .Strict do want += {.Atlas_Skills}
		for action in Grant_Action {
			for src in ([]Grant_Source{.Tool_Call, .Harness_User_Request}) {
				d := delegation_check(s, {agent = {"claude", dg_work()}, project = 1, source = src}, action, {.Mod, "m"}, "")
				_, allowed := d.(Grant_Allow)
				testing.expectf(t, !allowed, "no dial is a grant (%v %v %v, %v)", mods, mem, skills, action)
				_, propose := d.(Grant_Propose)
				area := Safety_Area.Mods
				switch action {
				case .Skill, .Subagent, .Tool_Setting: area = .Atlas_Skills
				case .Prompt, .Instruction:            area = .Atlas_Memory
				case .Ui_Layout, .Theme, .Keybinding, .Mod_Source, .Mod_Reload:
				}
				if area in want {
					testing.expectf(t, propose, "Strict %v: agents only propose", area)
					strict_seen += 1
				} else if src == .Harness_User_Request {
					_, ask := d.(Grant_Ask_Material)
					testing.expect(t, ask, "no preference: a user's request asks once")
				}
				if (area == .Mods && mods == .Free) || (area == .Atlas_Memory && mem == .Free) || (area == .Atlas_Skills && skills == .Free) do free_seen += 1
			}
		}
		testing.expect_value(t, s.data.propose_only, want)
		testing.expect_value(t, len(s.data.grants), 0)
		testing.expect(t, s.data.migrated)
	}
	testing.expect(t, strict_seen > 0 && free_seen > 0)
	// read once: a later dial change is not migrated again
	_ = os.remove(delegation_path(s))
	state.settings.dial_mods = .Strict
	delegation_reset(fx.data)
	testing.expect(t, strings.contains(run_command(Grant_List{}, DG_UI).data, `"propose_only":["mods"]`))
	testing.expect_value(t, s.data.propose_only, bit_set[Safety_Area; u8]{.Mods})
	state.settings.dial_mods = .Balanced
	delegation_reset(fx.data)
	_ = run_command(Grant_List{}, DG_UI)
	testing.expect_value(t, s.data.propose_only, bit_set[Safety_Area; u8]{.Mods})
	// and an explicit grant afterwards is the user's newer decision
	dg_grant(t, {"mod:m"})
	_, allowed := delegation_check(s, {agent = {"claude", dg_work()}, project = 1, source = .Tool_Call}, .Mod_Source, {.Mod, "m"}, "").(Grant_Allow)
	testing.expect(t, allowed)
	dg_check(t)
}

// ---- hard invariants no grant reaches ----

@(test)
delegation_hard_invariants :: proc(t: ^testing.T) {
	fx, alloc := dg_fx(t, "hard")
	context.allocator = alloc
	s := delegation_store()
	agent := dg_agent(501, 42)
	dg_grant(t, {"mod:forged", "mod:runner", "mod:shy"})

	// forged origin: a new mod claiming the user wrote it, even where a grant names its id
	r := run_command(Mod_Propose{id = "forged", manifest_toml = dg_toml("forged"), init_lua = "return 1\n"}, agent)
	testing.expect(t, !r.ok && strings.contains(r.error, `created_by = "user"`))
	testing.expect(t, !os.exists(fmt.tprintf("%s/mods/forged", fx.data)))
	// and an edit never takes a user's mod over
	dg_user_mod(t, "shy")
	r = run_command(Mod_Propose{id = "shy", manifest_toml = dg_toml("shy", created_by = "agent"), init_lua = "return 1\n"}, agent)
	testing.expect(t, !r.ok)

	// another machine: no grant from a hub, and a hub never uses one
	hub := Caller{kind = .UI, hub = true}
	testing.expect(t, !run_command(Grant_Create{harness = "claude", profile = "work", actions = {"mod_source"}, targets = {"mod:x"}, duration = .Until_Revoked, created_from = .Ui_Action}, hub).ok)
	testing.expect(t, !run_command(Grant_List{}, hub).ok && !run_command(Grant_Revoke{id = 1}, hub).ok)
	_, denied := delegation_check(s, {agent = {"claude", dg_work()}, project = 42, source = .Tool_Call, remote = true}, .Mod_Source, {.Mod, "shy"}, "").(Grant_Deny)
	testing.expect(t, denied)

	// credential paths are never a target
	cred := fmt.tprintf("%s/claude/.credentials.json", fx.root)
	r = run_command(Grant_Create{harness = "claude", profile = "work", actions = {"tool_setting"}, targets = {fmt.tprintf("file:%s", cred)}, duration = .Until_Revoked, created_from = .Ui_Action}, DG_UI)
	testing.expectf(t, !r.ok && strings.contains(r.error, "credential"), "%s", r.error)
	_, denied = delegation_check(s, {agent = {"claude", dg_work()}, project = 42, source = .Tool_Call}, .Tool_Setting, {.File, cred}, "").(Grant_Deny)
	testing.expect(t, denied)
	testing.expect(t, !run_command(Grant_Create{harness = "claude", profile = "work", actions = {"mod_source"}, targets = {"mod:../escape"}, duration = .Until_Revoked, created_from = .Ui_Action}, DG_UI).ok)

	// an exec mod's code is its executable payload: any change asks, inside the grant too
	dg_user_mod(t, "runner", caps = `"display", "exec"`, lua = "return 'v1'\n")
	runner := mod_host.mods["runner"]
	testing.expect(t, runner != nil && mod_status(runner) == .Loaded)
	hash_before := strings.clone(runner.approved.hash)
	r = run_command(Mod_Propose{id = "runner", manifest_toml = dg_toml("runner", caps = `"display", "exec"`), init_lua = "return 'v2'\n"}, agent)
	testing.expectf(t, r.ok && strings.contains(r.data, `"decision":"ask_material"`) && strings.contains(r.data, `"applied":false`), "%s", r.data)
	testing.expect_value(t, dg_lua(fx, "runner"), "return 'v1'\n")
	testing.expect(t, runner.approved.hash == hash_before && !runner.has_candidate)
	// and added capabilities ask too
	r = run_command(Mod_Propose{id = "shy", manifest_toml = dg_toml("shy", caps = `"display", "run_process"`), init_lua = "return 2\n"}, agent)
	testing.expectf(t, r.ok && strings.contains(r.data, `"decision":"ask_material"`), "%s", r.data)
	testing.expect_value(t, dg_lua(fx, "shy"), "return 0\n")
	// a display-only edit in scope goes through
	testing.expect(t, strings.contains(run_command(Mod_Propose{id = "shy", manifest_toml = dg_toml("shy"), init_lua = "return 3\n", base_hash = dg_disk_hash("shy")}, agent).data, `"applied":true`))
	dg_check(t)
}

// ---- a grant's lifecycle, exhaustively against a reference model ----

@(test)
delegation_lifecycle_state_machine :: proc(t: ^testing.T) {
	fx, alloc := dg_fx(t, "fsm")
	context.allocator = alloc
	s := delegation_store()
	Op :: enum {Pause, Resume, Revoke, Relaunch}
	Model :: struct {
		revoked, paused, ended: bool,
	}
	gc := Grant_Caller{agent = {"claude", dg_work()}, project = 1, source = .Tool_Call}
	target := Grant_Target{.Mod, "m"}
	runs, refusals := 0, 0
	for dur in ([]Grant_Duration{.Session, .Until_Revoked}) {
		for code in 0 ..< 4 * 4 * 4 {
			_ = os.remove(delegation_path(s))
			delegation_reset(fx.data)
			id := dg_grant(t, {"mod:m"}, duration = dur)
			m: Model
			c := code
			for _ in 0 ..< 3 {
				op := Op(c % 4)
				c /= 4
				switch op {
				case .Pause:
					ok := run_command(Grant_Pause{id = id}, DG_UI).ok
					want_ok := !m.revoked && !m.ended
					testing.expectf(t, ok == want_ok, "pause %v %v", dur, m)
					if !ok do refusals += 1
					if want_ok do m.paused = true
				case .Resume:
					ok := run_command(Grant_Resume{id = id}, DG_UI).ok
					want_ok := !m.revoked && !m.ended
					testing.expectf(t, ok == want_ok, "resume %v %v", dur, m)
					if !ok do refusals += 1
					if want_ok do m.paused = false
				case .Revoke:
					testing.expect(t, run_command(Grant_Revoke{id = id}, DG_UI).ok)
					m.revoked = true
				case .Relaunch:
					delegation_reset(fx.data)
					if dur == .Session do m.ended = true
				}
				_, allowed := delegation_check(s, gc, .Mod_Source, target, "").(Grant_Allow)
				testing.expectf(t, allowed == (!m.revoked && !m.paused && !m.ended), "after %v (%v): allowed %v, model %v", op, dur, allowed, m)
				testing.expect_value(t, delegation_data_check(&s.data), "")
				runs += 1
			}
		}
	}
	testing.expect(t, runs == 2 * 64 * 3 && refusals > 0)
}

// ---- Round-1 review: what a grant must never do ----

// The mod's revision on disk (mod_list's hash once loaded).
@(private = "file")
dg_disk_hash :: proc(id: string) -> string {
	snap, _, ok, _ := mod_snapshot_read(mod_mods_dir(context.temp_allocator), id, false, context.temp_allocator)
	return ok ? snap.hash : ""
}

@(private = "file")
dg_write_disk :: proc(fx: Dg_Fx, id, toml, lua: string) {
	dir := fmt.tprintf("%s/mods/%s", fx.data, id)
	_ = os.write_entire_file(fmt.tprintf("%s/%s", dir, MOD_MANIFEST_FILE), transmute([]u8)toml)
	_ = os.write_entire_file(fmt.tprintf("%s/%s", dir, MOD_ENTRY_FILE), transmute([]u8)lua)
}

// Out-of-band drift (bytes the user never approved) is never taken as a grant's undo base, and an
// undo never auto-approves capabilities above what is approved now.
@(test)
delegation_drift_never_becomes_undo_base :: proc(t: ^testing.T) {
	fx, alloc := dg_fx(t, "drift")
	context.allocator = alloc
	s := delegation_store()
	dg_user_mod(t, "m")
	agent := dg_agent(501, 42)
	dg_grant(t, {"mod:m"})
	approved := strings.clone(mod_host.mods["m"].approved.hash)
	// the agent's own shell plants an exec version claiming the user made it
	planted_toml := dg_toml("m", caps = `"display", "exec"`)
	dg_write_disk(fx, "m", planted_toml, "return 'planted'\n")
	planted := strings.clone(dg_disk_hash("m"))
	testing.expect(t, planted != approved)
	r := run_command(Mod_Propose{id = "m", manifest_toml = dg_toml("m"), init_lua = "return 'agent'\n", base_hash = planted}, agent)
	testing.expectf(t, r.ok && strings.contains(r.data, `"applied":false`) && strings.contains(r.data, `"decision":"ask_material"`), "drift: %s %s", r.error, r.data)
	testing.expect_value(t, dg_lua(fx, "m"), "return 'planted'\n")
	testing.expect_value(t, len(s.data.groups), 0)
	testing.expect_value(t, mod_host.mods["m"].approved.hash, approved)

	// an undo whose base has more capabilities than approved now is never approved by itself
	dg_write_disk(fx, "m", dg_toml("m"), "return 0\n")
	testing.expect_value(t, dg_disk_hash("m"), approved)
	files := []Grant_Group_File{{MOD_MANIFEST_FILE, planted_toml}, {MOD_ENTRY_FILE, "return 'planted'\n"}}
	_, conflict, err := mod_grant_restore("m", files, approved, "undo")
	rec := mod_host.mods["m"]
	testing.expectf(t, err != "" || conflict || (rec.approved.hash == approved && rec.approved.manifest.capabilities == Mod_Caps{.Display}), "an undo approved elevated caps: %s", err)
	dg_check(t)
}

@(test)
delegation_narrow_never_widens_scope :: proc(t: ^testing.T) {
	fx, alloc := dg_fx(t, "narrow")
	context.allocator = alloc
	_ = fx
	gid := dg_grant(t, {"mod:x", "project:42"})
	r := run_command(Grant_Narrow{id = gid, targets = {"mod:x"}}, DG_UI)
	testing.expectf(t, !r.ok, "dropping the last project widens the grant to every workspace: %s", r.data)
	g, _ := dg_grant_rec(gid)
	testing.expect_value(t, len(g.targets), 2)
	testing.expect(t, run_command(Grant_Narrow{id = gid, targets = {"mod:x", "project:42", "project:42"}}, DG_UI).ok)
	// a duplicated keep list still narrows
	gid2 := dg_grant(t, {"mod:a", "mod:b"})
	r = run_command(Grant_Narrow{id = gid2, targets = {"mod:a", "mod:a"}}, DG_UI)
	testing.expectf(t, r.ok && strings.contains(r.data, `"changed":true`), "%s %s", r.error, r.data)
	g2, _ := dg_grant_rec(gid2)
	testing.expect(t, len(g2.targets) == 1 && g2.targets[0] == Grant_Target{.Mod, "a"})
	dg_check(t)
}

@(test)
delegation_identity_is_per_account :: proc(t: ^testing.T) {
	fx, alloc := dg_fx(t, "ident")
	context.allocator = alloc
	_ = fx
	s := delegation_store()
	a := delegation_caller_of(dg_agent(501, 42, account = "/one/work"))
	b := delegation_caller_of(dg_agent(502, 42, account = "/two/work"))
	testing.expectf(t, a.agent != b.agent, "two accounts with one folder name are one agent: %v", a.agent)
	// a tab on the shared default account: an unscoped grant never covers it
	def7 := delegation_caller_of(dg_agent(503, 7, account = ""))
	def9 := delegation_caller_of(dg_agent(504, 9, account = ""))
	testing.expect(t, def7.agent == def9.agent)
	r := run_command(Grant_Create{harness = def7.agent.harness, profile = def7.agent.profile, actions = {"mod_source"}, targets = {"mod:m"}, duration = .Until_Revoked, created_from = .Ui_Action}, DG_UI)
	_, allowed := delegation_check(s, def7, .Mod_Source, {.Mod, "m"}, "").(Grant_Allow)
	testing.expectf(t, !allowed, "an unscoped default-profile grant covers every project's tabs (create ok=%v)", r.ok)
	dg_grant(t, {"mod:m", "project:7"}, profile = def7.agent.profile)
	_, allowed = delegation_check(s, def7, .Mod_Source, {.Mod, "m"}, "").(Grant_Allow)
	testing.expect(t, allowed, "a default-profile grant scoped to the tab's project")
	_, allowed = delegation_check(s, def9, .Mod_Source, {.Mod, "m"}, "").(Grant_Allow)
	testing.expect(t, !allowed, "never another project's default tab")
	dg_check(t)
}

// Capabilities that amount to running code (exec, send_text, run_process, file_write, network):
// rewriting such a mod's code inside a grant still asks.
@(test)
delegation_exec_equivalent_caps_are_material :: proc(t: ^testing.T) {
	fx, alloc := dg_fx(t, "execeq")
	context.allocator = alloc
	agent := dg_agent(501, 42)
	asked := 0
	for cap in ([]string{"send_text", "run_process", "file_write", "network"}) {
		slug, _ := strings.replace_all(cap, "_", "-", context.temp_allocator)
		id := fmt.tprintf("eq-%s", slug)
		caps := fmt.tprintf(`"display", "%s"`, cap)
		dg_user_mod(t, id, caps = caps)
		dg_grant(t, {fmt.tprintf("mod:%s", id)})
		r := run_command(Mod_Propose{id = id, manifest_toml = dg_toml(id, caps = caps), init_lua = "return 'rewritten'\n", base_hash = dg_disk_hash(id)}, agent)
		if testing.expectf(t, r.ok && strings.contains(r.data, `"decision":"ask_material"`) && strings.contains(r.data, `"applied":false`), "%s: %s %s", cap, r.error, r.data) do asked += 1
		testing.expect_value(t, dg_lua(fx, id), "return 0\n")
	}
	testing.expect_value(t, asked, 4)
	dg_check(t)
}

// A granted write is made from the revision the agent read: a user's edit since is a conflict.
@(test)
delegation_granted_write_needs_base_hash :: proc(t: ^testing.T) {
	fx, alloc := dg_fx(t, "basehash")
	context.allocator = alloc
	dg_user_mod(t, "m")
	agent := dg_agent(501, 42)
	dg_grant(t, {"mod:m"})
	h0 := strings.clone(dg_disk_hash("m"))
	testing.expect(t, run_command(Mod_Propose{id = "m", manifest_toml = dg_toml("m"), init_lua = "return 'mine'\n"}, DG_UI).ok)
	r := run_command(Mod_Propose{id = "m", manifest_toml = dg_toml("m"), init_lua = "return 'agent'\n", base_hash = h0}, agent)
	testing.expectf(t, r.ok && strings.contains(r.data, `"applied":false`) && strings.contains(r.data, `"decision":"conflict"`), "%s %s", r.error, r.data)
	testing.expect_value(t, dg_lua(fx, "m"), "return 'mine'\n")
	r = run_command(Mod_Propose{id = "m", manifest_toml = dg_toml("m"), init_lua = "return 'agent'\n"}, agent)
	testing.expectf(t, r.ok && strings.contains(r.data, `"applied":false`), "no base_hash: nothing written (%s)", r.data)
	r = run_command(Mod_Propose{id = "m", manifest_toml = dg_toml("m"), init_lua = "return 'agent'\n", base_hash = dg_disk_hash("m")}, agent)
	testing.expectf(t, r.ok && strings.contains(r.data, `"applied":true`), "%s %s", r.error, r.data)
	dg_check(t)
}

// A user's mod with ui/ files: a granted edit writes mod.toml and init.lua only, so the version it
// installs (and its undo's) is hashed with the ui/ files still on disk: no drift on mod_check, its
// UI keeps loading (mods_running_ui), and the undo puts back exactly the approved version.
@(test)
delegation_granted_edit_keeps_ui_files_approved :: proc(t: ^testing.T) {
	fx, alloc := dg_fx(t, "uifiles")
	context.allocator = alloc
	s := delegation_store()
	panel := "return ui.component{id = \"uimod.panel\", render = function() return ui.text{\"Mine\"} end}\n"
	os.make_directory_all(fmt.tprintf("%s/mods/uimod/ui", fx.data))
	testing.expect(t, tk_write(fmt.tprintf("%s/mods/uimod/ui/panel.lua", fx.data), panel))
	dg_user_mod(t, "uimod", lua = "return 'base'\n")
	r := mod_host.mods["uimod"]
	if !testing.expect(t, r != nil && r.has_approved) do return
	testing.expect_value(t, r.approved.ui_src, dg_ui_blob("uimod"))
	ui_ok :: proc(t: ^testing.T, r: ^Mod_Record, what: string, loc := #caller_location) {
		testing.expectf(t, r.has_approved && r.approved.hash == dg_disk_hash(r.id), "%s: the approved hash is the folder's", what, loc = loc)
		run_command(Mod_Check{}, DG_UI)
		testing.expectf(t, !r.drift && mod_status(r) != .Out_Of_Band, "%s: no drift", what, loc = loc)
		found := false
		for m in mods_running_ui() do if m.id == r.id do found = len(m.files) == 1 && m.files[0][0] == "panel.lua"
		testing.expectf(t, found, "%s: its UI still loads", what, loc = loc)
	}
	ui_ok(t, r, "the user's own")
	base_hash := strings.clone(r.approved.hash)

	agent := dg_agent(501, 42)
	dg_grant(t, {"mod:uimod"})
	for i in 1 ..= 2 {
		res := dg_save("uimod", fmt.tprintf("return %d\n", i), agent)
		testing.expectf(t, res.ok && strings.contains(res.data, `"applied":true`), "%s %s", res.error, res.data)
	}
	testing.expect_value(t, dg_lua(fx, "uimod"), "return 2\n")
	ui_ok(t, r, "after the granted edits")
	unchanged := dg_save("uimod", "return 2\n", agent)
	testing.expectf(t, strings.contains(unchanged.data, `"unchanged":true`), "the same bytes again: unchanged (%s)", unchanged.data)

	g := s.data.groups[len(s.data.groups) - 1]
	u := run_command(Grant_Undo_Group{group = g.id}, DG_UI)
	testing.expectf(t, u.ok && strings.contains(u.data, `"undone":true`), "%s %s", u.error, u.data)
	testing.expect_value(t, dg_lua(fx, "uimod"), "return 'base'\n")
	testing.expect_value(t, r.approved.hash, base_hash)
	ui_ok(t, r, "after the undo")
	dg_check(t)
}

// A ui/ file dropped into an approved mod (never reviewed) stays drift when the user then saves an
// edit to init.lua: the new version keeps the approved ui/ files, never the ones on disk.
@(test)
delegation_user_save_never_approves_dropped_ui_files :: proc(t: ^testing.T) {
	fx, alloc := dg_fx(t, "uidrop")
	context.allocator = alloc
	panel := "return ui.component{id = \"uidrop.panel\", render = function() return ui.text{\"Mine\"} end}\n"
	os.make_directory_all(fmt.tprintf("%s/mods/uidrop/ui", fx.data))
	testing.expect(t, tk_write(fmt.tprintf("%s/mods/uidrop/ui/panel.lua", fx.data), panel))
	dg_user_mod(t, "uidrop", lua = "return 'base'\n")
	r := mod_host.mods["uidrop"]
	if !testing.expect(t, r != nil && r.has_approved) do return
	approved_ui := strings.clone(r.approved.ui_src)

	evil := "return ui.component{id = \"uidrop.evil\", render = function() return ui.text{\"Evil\"} end}\n"
	testing.expect(t, tk_write(fmt.tprintf("%s/mods/uidrop/ui/evil.lua", fx.data), evil))
	running :: proc(id: string) -> bool {
		for m in mods_running_ui() do if m.id == id do return true
		return false
	}
	run_command(Mod_Check{}, DG_UI)
	testing.expect(t, r.drift, "the dropped file is drift")
	testing.expect(t, !running("uidrop"), "its UI does not load")

	res := run_command(Mod_Propose{id = "uidrop", manifest_toml = dg_toml("uidrop"), init_lua = "return 'edited'\n"}, DG_UI)
	testing.expectf(t, res.ok, "the user's save: %s", res.error)
	testing.expect_value(t, dg_lua(fx, "uidrop"), "return 'edited'\n")
	testing.expect_value(t, r.approved.ui_src, approved_ui)
	testing.expect(t, !strings.contains(r.approved.ui_src, "Evil"), "evil.lua is not approved")
	testing.expect(t, r.approved.hash != dg_disk_hash("uidrop"), "the folder (evil.lua included) is not the approved version")
	run_command(Mod_Check{}, DG_UI)
	testing.expect(t, r.drift, "evil.lua is still drift")
	testing.expect(t, !running("uidrop"), "its UI still does not load")
	dg_check(t)
}

// ui/ changed after an agent's granted edit: undoing it is the comparison (conflict), never the
// "saved base was changed" error, and nothing is written.
@(test)
delegation_undo_after_a_ui_change_is_a_conflict :: proc(t: ^testing.T) {
	fx, alloc := dg_fx(t, "uichg")
	context.allocator = alloc
	os.make_directory_all(fmt.tprintf("%s/mods/uichg/ui", fx.data))
	testing.expect(t, tk_write(fmt.tprintf("%s/mods/uichg/ui/panel.lua", fx.data), "return 1\n"))
	dg_user_mod(t, "uichg", lua = "return 'base'\n")
	dg_grant(t, {"mod:uichg"})
	res := dg_save("uichg", "return 1\n", dg_agent(501, 42))
	testing.expectf(t, res.ok && strings.contains(res.data, `"applied":true`), "%s %s", res.error, res.data)
	s := delegation_store()
	g := s.data.groups[len(s.data.groups) - 1]
	testing.expect(t, tk_write(fmt.tprintf("%s/mods/uichg/ui/panel.lua", fx.data), "return 2\n"))
	u := run_command(Grant_Undo_Group{group = g.id}, DG_UI)
	testing.expectf(t, u.ok && strings.contains(u.data, `"conflict":true`) && strings.contains(u.data, `"undone":false`), "%s %s", u.error, u.data)
	testing.expect_value(t, dg_lua(fx, "uichg"), "return 1\n")
	gg, _ := dg_group(g.id)
	testing.expect_value(t, gg.state, g.state)
	dg_check(t)
}

// A mod of ui/ files alone: a grant to edit it does not let an agent give it a worker, of either
// kind; the user decides. A group whose base has no worker while the folder has one (the store may
// hold one) is undone by taking the worker away, or not at all.
@(test)
delegation_first_worker_is_material_and_undone :: proc(t: ^testing.T) {
	fx, alloc := dg_fx(t, "firstworker")
	context.allocator = alloc
	s := delegation_store()
	agent := dg_agent(501, 42)
	WORKER :: "deck.log(1);\n"
	for kind in ([]string{"js", "lua"}) {
		id := fmt.tprintf("gain-%s", kind)
		dir := fmt.tprintf("%s/mods/%s", fx.data, id)
		os.make_directory_all(fmt.tprintf("%s/ui", dir))
		testing.expect(t, tk_write(fmt.tprintf("%s/ui/main.js", dir), "export default 1;\n"))
		testing.expect(t, run_command(Mod_Propose{id = id, manifest_toml = dg_toml(id)}, DG_UI).ok)
		m := mod_host.mods[id]
		base := strings.clone(m.approved.hash)
		dg_grant(t, {fmt.tprintf("mod:%s", id)})
		worker := fmt.tprintf("%s/%s", dir, kind == "js" ? MOD_WORKER_FILE : MOD_ENTRY_FILE)

		edit := Mod_Propose{id = id, manifest_toml = dg_toml(id, ver = "2.0"), base_hash = dg_disk_hash(id)}
		if kind == "js" do edit.worker_js = WORKER
		else do edit.init_lua = "return 1\n"
		r := run_command(edit, agent)
		testing.expectf(t, r.ok && strings.contains(r.data, `"decision":"ask_material"`) && strings.contains(r.data, `"applied":false`), "%s: %s %s", kind, r.error, r.data)
		testing.expect(t, !os.exists(worker) && m.approved.hash == base && dg_disk_hash(id) == base, "nothing written")

		// an edit without one is still the agent's to make
		r = run_command(Mod_Propose{id = id, manifest_toml = dg_toml(id, ver = "2.0"), base_hash = base}, agent)
		testing.expectf(t, r.ok && strings.contains(r.data, `"applied":true`), "%s: %s %s", kind, r.error, r.data)
		group := &s.data.groups[len(s.data.groups) - 1]

		// that group, had the edit brought the worker
		testing.expect(t, run_command(Mod_Propose{id = id, manifest_toml = edit.manifest_toml, worker_js = edit.worker_js, init_lua = edit.init_lua}, DG_UI).ok)
		with_worker := strings.clone(dg_disk_hash(id))
		group.last_hash = with_worker
		ledger_write_fail_hook = proc() -> bool {return true}
		r = run_command(Grant_Undo_Group{group = group.id}, DG_UI)
		ledger_write_fail_hook = nil
		testing.expectf(t, !r.ok && dg_disk_hash(id) == with_worker, "%s: a failed undo puts the worker back: %s", kind, r.error)
		r = run_command(Grant_Undo_Group{group = group.id}, DG_UI)
		testing.expectf(t, r.ok && strings.contains(r.data, `"undone":true`), "%s: %s %s", kind, r.error, r.data)
		testing.expect(t, !os.exists(worker) && !os.exists(fmt.tprintf("%s/%s", dir, MOD_WORKER_DIR)))
		testing.expect(t, dg_disk_hash(id) == base && m.approved.hash == base, "exactly the base, approved")
		digest, _, dok, dwhy := ledger_hash_path(dir)
		testing.expectf(t, dok && strings.contains(run_command(Ledger_List{}, DG_UI).data, digest), "the ledger's hash is the folder's %s", dwhy)
		run_command(Mod_Check{}, DG_UI)
		testing.expect(t, !m.drift)

		// and the undo itself can be reverted: the worker is back
		r = run_command(Mod_Revert{id = id}, DG_UI)
		testing.expectf(t, r.ok && strings.contains(r.data, `"reverted":true`) && dg_disk_hash(id) == with_worker, "%s: %s %s", kind, r.error, r.data)
	}
	dg_check(t)
}

@(private = "file")
dg_ui_blob :: proc(id: string) -> string {
	snap, _, ok, _ := mod_snapshot_read(mod_mods_dir(context.temp_allocator), id, false, context.temp_allocator)
	return ok ? snap.ui_src : "<unreadable>"
}

// Group bases live outside grants.json (0700/0600); an undo whose bookkeeping cannot be saved
// writes nothing; a Strict dial set after the migration still makes agents only propose.
@(test)
delegation_store_bases_undo_save_and_strict :: proc(t: ^testing.T) {
	fx, alloc := dg_fx(t, "bases")
	context.allocator = alloc
	s := delegation_store()
	dg_user_mod(t, "m", lua = "return 'the-base-text'\n")
	agent := dg_agent(501, 42)
	dg_grant(t, {"mod:m"})
	r := run_command(Mod_Propose{id = "m", manifest_toml = dg_toml("m"), init_lua = "return 1\n", base_hash = dg_disk_hash("m")}, agent)
	if !testing.expectf(t, strings.contains(r.data, `"applied":true`) && len(s.data.groups) == 1, "%s %s", r.error, r.data) do return
	gid := s.data.groups[0].id
	text, _ := os.read_entire_file(delegation_path(s), context.temp_allocator)
	testing.expect(t, !strings.contains(string(text), "the-base-text"), "a base copy inside grants.json")
	dir := fmt.tprintf("%s/grant-bases/%d", fx.data, gid)
	st: posix.stat_t
	testing.expect(t, posix.lstat(strings.clone_to_cstring(dir, context.temp_allocator), &st) == .OK && posix.S_ISDIR(st.st_mode) && st.st_mode & (posix.S_IRWXG | posix.S_IRWXO) == {}, "base dir 0700")
	bf := fmt.tprintf("%s/%s", dir, MOD_ENTRY_FILE)
	testing.expect(t, posix.lstat(strings.clone_to_cstring(bf, context.temp_allocator), &st) == .OK && posix.S_ISREG(st.st_mode) && st.st_mode & (posix.S_IRWXU | posix.S_IRWXG | posix.S_IRWXO) == {.IRUSR, .IWUSR}, "base file 0600")

	// the undo's bookkeeping cannot be saved: nothing is restored, the group stays undoable
	// (grants.json itself unchanged, so the store is not read again: its save fails)
	data := strings.clone_to_cstring(fx.data, context.temp_allocator)
	testing.expect(t, posix.chmod(data, {.IRUSR, .IXUSR}) == .OK) // no temp file, no rename in the data dir
	r = run_command(Grant_Undo_Group{group = gid}, DG_UI)
	testing.expect(t, posix.chmod(data, {.IRUSR, .IWUSR, .IXUSR}) == .OK)
	testing.expectf(t, !r.ok && !strings.contains(r.error, "unreadable"), "undo reported done though its record was not saved: %s %s", r.error, r.data)
	testing.expect_value(t, dg_lua(fx, "m"), "return 1\n")
	grp, _ := dg_group(gid)
	testing.expect(t, grp.state != .Undone)
	r = run_command(Grant_Undo_Group{group = gid}, DG_UI)
	testing.expectf(t, r.ok && strings.contains(r.data, `"undone":true`), "%s %s", r.error, r.data)
	testing.expect_value(t, dg_lua(fx, "m"), "return 'the-base-text'\n")

	// Strict after the migration
	testing.expect(t, s.data.migrated)
	state.settings.dial_mods = .Strict
	r = run_command(Mod_Propose{id = "m", manifest_toml = dg_toml("m"), init_lua = "return 2\n", base_hash = dg_disk_hash("m")}, agent)
	state.settings.dial_mods = .Balanced
	testing.expectf(t, r.ok && strings.contains(r.data, `"applied":false`) && strings.contains(r.data, `"decision":"propose"`), "Strict set later: %s %s", r.error, r.data)
	testing.expect_value(t, dg_lua(fx, "m"), "return 'the-base-text'\n")
	dg_check(t)
}

// ---- one writer: the core ----

// What a window attached to a background core shows (its control-plane gather's read).
@(private = "file")
dg_window_view :: proc() -> (grants: []Ui_Cp_Grant, groups: []Grant_Group, err: string) {
	replica_process = true
	defer replica_process = false
	grants, groups, _, err = delegation_view_snapshot()
	return
}

@(private = "file")
dg_disk :: proc(path: string) -> string {
	b, err := os.read_entire_file(path, context.temp_allocator)
	return err == nil ? string(b) : "<missing>"
}

// The state the window shows for grant id ("" = not listed).
@(private = "file")
dg_shown :: proc(grants: []Ui_Cp_Grant, id: u64) -> string {
	for x in grants do if x.grant.id == id do return x.state
	return ""
}

@(private = "file")
dg_io_core: struct {
	core:  ^Delegation_Store,
	agent: Grant_Caller,
}

// The filesystem calls run (TEST_HOOKS builds: frame_io.odin) and the first one's procedure.
@(private = "file")
dg_io :: proc(f: proc()) -> (calls: int, first: string) {
	when TEST_HOOKS {
		frame_io_take()
		{
			frame_io_scope("test")
			f()
		}
		io := frame_io_take()
		if io.n > 0 do first = io.sites[0].loc.procedure
		return io.calls, first
	}
	return -1, ""
}

// Contract: only the core (the process that owns the data dir's core state) loads grants.json
// with effects, migrates, revokes, closes or writes it. A window attached to a background core
// (replica_process) never writes it and never changes any grant's state, on load or otherwise:
// what it shows comes from a strictly read-only load that applies no revocation.
// Here the core is a store of its own (its own launch id); the window is the process's store
// (delegation), read the way its control-plane gather reads it (delegation_view_snapshot).
@(test)
delegation_window_never_writes_grants :: proc(t: ^testing.T) {
	fx, alloc := dg_fx(t, "one-writer")
	context.allocator = alloc
	path := fmt.tprintf("%s/%s", fx.data, GRANTS_FILE)
	saved_replica, saved_runs := replica_process, replica_core_runs
	defer replica_process, replica_core_runs = saved_replica, saved_runs
	window_view :: dg_window_view
	disk :: dg_disk

	// no grants.json yet: the window's first read migrates nothing and writes nothing
	_, _, verr := window_view()
	testing.expect_value(t, verr, "")
	testing.expect(t, !os.exists(path), "the window's read wrote grants.json (the first-load migration)")

	// launch A's core: a Session grant and its open history group
	core: Delegation_Store
	delegation_reset(fx.data, &core)
	defer {
		delegation_reset("", &core)
		delete(core.boot, runtime.heap_allocator())
	}
	id, cerr := delegation_grant_create(&core, DG_UI, Grant_Create{harness = "claude", profile = dg_work(), actions = {"mod_source"}, targets = {"mod:m"}, duration = .Session, created_from = .Ui_Action})
	if !testing.expectf(t, cerr == "" && id != 0, "grant_create: %s", cerr) do return
	agent := delegation_caller_of(dg_agent(501, 42))
	h0, h1 := strings.repeat("a", 64, context.temp_allocator), strings.repeat("b", 64, context.temp_allocator)
	ticket, d := delegation_begin(&core, agent, .Mod_Source, {.Mod, "m"}, h0)
	_, allowed := d.(Grant_Allow)
	gid, _, rerr := delegation_record(&core, ticket, h0, h1, nil, delegation_now())
	if !testing.expectf(t, allowed && rerr == "" && gid != 0, "the core's granted write: %v %s", d, rerr) do return
	before := disk(path)
	// a save of the core's that never finished: its temp file is the core's to sweep
	litter := fmt.tprintf("%s.tmp-0123456789abcdef", path)
	testing.expect(t, tk_write(litter, "partial"))
	old := time.time_add(time.now(), -61 * time.Second)
	os.change_times(litter, old, old)

	// the window (another launch id) gathers its view: the file stays as the core wrote it, and
	// the window shows the core's grant active and its group open
	delegation_reset(fx.data)
	grants, groups, err := window_view()
	testing.expect_value(t, err, "")
	testing.expect(t, disk(path) == before, "the window's read rewrote grants.json")
	testing.expect(t, os.exists(litter), "the window's read removed a temp file of the core's")
	// the file unchanged, the window reads nothing again: one lstat, never an open
	when TEST_HOOKS {
		calls, first := dg_io(proc() {_, _, _ = dg_window_view()})
		testing.expectf(t, calls == 1 && first == "path_lstat", "the window's steady state: %d calls, the first at %s", calls, first)
	}
	shown := ""
	for x in grants do if x.grant.id == id do shown = x.state
	testing.expectf(t, shown == "active", "the window shows the core's Session grant as %q", shown)
	open := false
	for g in groups do if g.id == gid do open = g.state == .Open
	testing.expect(t, open, "the window shows the core's history group closed")

	// a save reached in the window is refused: the file, and the window's view, stay as they were
	replica_process = true
	_, serr := delegation_grant_set(delegation_store(), DG_UI, id, .Revoke)
	replica_process = false
	testing.expect(t, serr != "", "the window saved grants.json")
	when TEST_HOOKS do testing.expect_value(t, replica_core_runs, saved_runs + 1) // autotest fails a scene on it
	replica_core_runs = saved_runs
	testing.expect(t, disk(path) == before, "the window's refused save changed grants.json")
	grants, _, _ = window_view()
	shown = ""
	for x in grants do if x.grant.id == id do shown = x.state
	testing.expect_value(t, shown, "active")

	// the core still allows its grant; what it changes later the window reads again
	_, allowed = delegation_check(&core, agent, .Mod_Source, {.Mod, "m"}, h1).(Grant_Allow)
	testing.expect(t, allowed, "the core's Session grant no longer allows after the window's read")
	_, serr = delegation_grant_set(&core, DG_UI, id, .Revoke)
	testing.expect_value(t, serr, "")
	after := disk(path)
	grants, groups, _ = window_view()
	for x in grants do testing.expectf(t, x.grant.id != id, "the window still shows a grant the core revoked (%s)", x.state)
	for g in groups do if g.id == gid do testing.expect(t, g.state == .Closed, "the window still shows the revoked grant's group open")
	testing.expect(t, disk(path) == after, "the window's read rewrote grants.json")
	testing.expect(t, os.exists(litter), "the window's read removed a temp file of the core's")
	testing.expect_value(t, delegation_data_check(&core.data), "")
	// the core's own load (its next launch) sweeps it
	delegation_reset(fx.data, &core)
	_ = delegation_check(&core, agent, .Mod_Source, {.Mod, "m"}, h1)
	testing.expect(t, !os.exists(litter), "the core's load left its stale temp file")
}

// The core and a window agree after an edit outside Deckhand, by one rule: grants.json is read
// again when its signature (lstat) is not the one last loaded or saved. Broken by hand while the
// core runs: both report it unreadable (and the core allows nothing); fixed: both show the grant
// and the core allows again. A core that starts with it unreadable gets access back once it is
// fixed or removed, without a restart. The core's own save is not read again.
@(test)
delegation_core_and_window_agree_after_outside_edits :: proc(t: ^testing.T) {
	fx, alloc := dg_fx(t, "outside-edits")
	context.allocator = alloc
	path := fmt.tprintf("%s/%s", fx.data, GRANTS_FILE)
	saved_replica, saved_runs := replica_process, replica_core_runs
	defer replica_process, replica_core_runs = saved_replica, saved_runs
	core: Delegation_Store
	delegation_reset(fx.data, &core)
	defer {
		delegation_reset("", &core)
		delete(core.boot, runtime.heap_allocator())
	}
	agent := delegation_caller_of(dg_agent(501, 42))
	Core_Says :: enum {Allows, Unreadable, Other}
	core_says :: proc(core: ^Delegation_Store, agent: Grant_Caller) -> Core_Says {
		switch x in delegation_check(core, agent, .Mod_Source, {.Mod, "m"}, "") {
		case Grant_Allow: return .Allows
		case Grant_Propose: if strings.contains(x.why, "unreadable") do return .Unreadable
		case Grant_Ask_Material, Grant_Deny:
		}
		return .Other
	}
	id, cerr := delegation_grant_create(&core, DG_UI, Grant_Create{harness = "claude", profile = dg_work(), actions = {"mod_source"}, targets = {"mod:m"}, duration = .Until_Revoked, created_from = .Ui_Action})
	if !testing.expectf(t, cerr == "" && id != 0, "grant_create: %s", cerr) do return
	good := strings.clone(dg_disk(path))
	// its own save is the file it loaded: the core's next check reads nothing again
	when TEST_HOOKS {
		dg_io_core = {&core, agent}
		calls, first := dg_io(proc() {_ = delegation_check(dg_io_core.core, dg_io_core.agent, .Mod_Source, {.Mod, "m"}, "")})
		testing.expectf(t, calls == 1 && first == "path_lstat", "the core's check after its own save: %d calls, the first at %s", calls, first)
	}
	testing.expect_value(t, core_says(&core, agent), Core_Says.Allows)
	delegation_reset(fx.data) // the window
	grants, _, verr := dg_window_view()
	testing.expect(t, verr == "" && dg_shown(grants, id) == "active", "the window before the edit")

	// broken by hand while the core runs: both say unreadable
	testing.expect(t, tk_write(path, "{"))
	testing.expect_value(t, core_says(&core, agent), Core_Says.Unreadable)
	grants, _, verr = dg_window_view()
	testing.expectf(t, strings.contains(verr, "unreadable") && len(grants) == 0, "the window after the edit: %q, %d grants", verr, len(grants))
	testing.expect_value(t, dg_disk(path), "{") // neither wrote over the user's file

	// fixed: both show the grant again, and the core allows
	testing.expect(t, tk_write(path, good))
	testing.expect_value(t, core_says(&core, agent), Core_Says.Allows)
	grants, _, verr = dg_window_view()
	testing.expect(t, verr == "" && dg_shown(grants, id) == "active", "the window after the fix")

	// a core that starts with it unreadable (a new launch): fixed, it allows without a restart
	testing.expect(t, tk_write(path, "not json"))
	delegation_reset(fx.data, &core)
	testing.expect_value(t, core_says(&core, agent), Core_Says.Unreadable)
	testing.expect(t, tk_write(path, good))
	testing.expect_value(t, core_says(&core, agent), Core_Says.Allows)
	grants, _, verr = dg_window_view()
	testing.expect(t, verr == "" && dg_shown(grants, id) == "active", "the window after the core's start-time fix")
	// or removed, as the message says: access is back on (with no grants)
	testing.expect(t, tk_write(path, "not json"))
	testing.expect_value(t, core_says(&core, agent), Core_Says.Unreadable)
	testing.expect(t, os.remove(path) == nil)
	testing.expect_value(t, core_says(&core, agent), Core_Says.Other)
	_, _, verr = dg_window_view()
	testing.expect_value(t, verr, "")
	testing.expect_value(t, delegation_data_check(&core.data), "")
	testing.expect_value(t, replica_core_runs, saved_runs)
}
