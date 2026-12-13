package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import jg "../jsonguard"

// ---- shared composable LIFO testing.cleanup fixture kit (used by customization_*_test.odin) ----

@(private = "package")
CS_Fixture :: struct {
	ir:        IR_Env,
	real_root: string,
	fake_home: string,
	ui:        Caller,
}

@(private = "file")
CS_Saved :: struct {
	ir:             IR_Env,
	home_override:  string,
	login_children: type_of(login_env.children),
}

@(private = "file")
CS_Dial_Saved :: struct {
	area:  Safety_Area,
	level: Safety_Dial,
}

@(private = "file")
CS_Claude_Accounts_Saved :: struct {
	prev: [dynamic]Claude_Account_Setting,
	cur:  [dynamic]Claude_Account_Setting,
}

@(private = "file")
CS_Sessions_Saved :: struct {
	prev_sessions: [dynamic]Open_Session,
	prev_home:     u64,
	cur_sessions:  [dynamic]Open_Session,
}

@(private = "package")
cs_fixture_begin :: proc(t: ^testing.T, label: string, with_fake_home := true) -> (fx: CS_Fixture, alloc: runtime.Allocator) {
	alloc = tk_atlas_lock(t)
	heap := runtime.heap_allocator()
	context.allocator = heap
	fx.ir = ir_env_begin(t, label)
	fx.real_root = strings.trim_right(fs_real(fx.ir.root), "/")
	if fx.real_root == "" do fx.real_root = strings.trim_right(fx.ir.root, "/")
	fx.ui = Caller{kind = .UI}

	saved := new_clone(CS_Saved{
		ir             = fx.ir,
		home_override  = customization_home_override,
		login_children = login_env.children,
	}, heap)
	testing.cleanup(t, proc(p: rawptr) {
		context.allocator = runtime.heap_allocator()
		s := (^CS_Saved)(p)
		ledger_write_fail_hook = nil
		memory_write_set_fail_hook(nil)
		subagent_test_before_bulk_admission = nil
		customization_home_override = s.home_override
		login_env.children = s.login_children
		scope_canonical_project_cache_reset()
		skills_snapshot_reset_for_test()
		ir_env_end(&s.ir)
		free(s, runtime.heap_allocator())
	}, saved)

	if with_fake_home {
		fx.fake_home = fmt.tprintf("%s/home", fx.real_root)
		os.make_directory_all(fx.fake_home)
		customization_home_override = fx.fake_home
	} else {
		customization_home_override = ""
	}
	return fx, alloc
}

@(private = "package")
cs_with_dial :: proc(t: ^testing.T, area: Safety_Area, level: Safety_Dial) {
	heap := runtime.heap_allocator()
	saved := new_clone(CS_Dial_Saved{area = area, level = safety_dial_of(area)}, heap)
	testing.cleanup(t, proc(p: rawptr) {
		context.allocator = runtime.heap_allocator()
		s := (^CS_Dial_Saved)(p)
		_ = run_command(Set_Safety_Dial{area = s.area, level = s.level}, Caller{kind = .Internal})
		free(s, runtime.heap_allocator())
	}, saved)
	_ = run_command(Set_Safety_Dial{area = area, level = level}, Caller{kind = .Internal})
}

@(private = "package")
cs_with_claude_accounts :: proc(t: ^testing.T, accounts: []Claude_Account_Setting) {
	heap := runtime.heap_allocator()
	cur := make([dynamic]Claude_Account_Setting, 0, len(accounts), heap)
	for a in accounts do append(&cur, a)
	saved := new_clone(CS_Claude_Accounts_Saved{prev = state.settings.claude_accounts, cur = cur}, heap)
	state.settings.claude_accounts = cur
	claude_accounts_gen += 1
	testing.cleanup(t, proc(p: rawptr) {
		context.allocator = runtime.heap_allocator()
		s := (^CS_Claude_Accounts_Saved)(p)
		state.settings.claude_accounts = s.prev
		delete(s.cur)
		claude_accounts_gen += 1
		free(s, runtime.heap_allocator())
	}, saved)
}

@(private = "package")
cs_with_sessions :: proc(t: ^testing.T, home_id: u64, sessions: []Open_Session) {
	heap := runtime.heap_allocator()
	cur := make([dynamic]Open_Session, 0, len(sessions), heap)
	for s in sessions {
		copy_s := s
		tabs := make([dynamic]Tab, 0, len(s.tabs), heap)
		for tab in s.tabs do append(&tabs, tab)
		copy_s.tabs = tabs
		append(&cur, copy_s)
	}
	saved := new_clone(CS_Sessions_Saved{
		prev_sessions = state.open_sessions,
		prev_home     = state.home,
		cur_sessions  = cur,
	}, heap)
	state.open_sessions = cur
	if home_id != 0 do state.home = home_id
	testing.cleanup(t, proc(p: rawptr) {
		context.allocator = runtime.heap_allocator()
		s := (^CS_Sessions_Saved)(p)
		state.open_sessions = s.prev_sessions
		state.home = s.prev_home
		for sess in s.cur_sessions do delete(sess.tabs)
		delete(s.cur_sessions)
		free(s, runtime.heap_allocator())
	}, saved)
}

@(private = "file")
CS_Chmod_Saved :: struct {
	cpath:     cstring,
	prev_mode: posix.mode_t,
}

@(private = "package")
cs_with_chmod :: proc(t: ^testing.T, path: string, mode: posix.mode_t) -> bool {
	heap := runtime.heap_allocator()
	cpath := strings.clone_to_cstring(path, heap)
	st: posix.stat_t
	prev_mode := posix.mode_t{.IRUSR, .IWUSR}
	if posix.lstat(cpath, &st) == .OK {
		perm := st.st_mode & (posix.S_IRWXU | posix.S_IRWXG | posix.S_IRWXO)
		if perm != {} {
			prev_mode = perm
		} else if posix.S_ISDIR(st.st_mode) {
			prev_mode = {.IRUSR, .IWUSR, .IXUSR}
		}
	}
	if posix.chmod(cpath, mode) != .OK {
		delete(cpath, heap)
		return false
	}
	testing.cleanup(t, proc(p: rawptr) {
		s := (^CS_Chmod_Saved)(p)
		_ = posix.chmod(s.cpath, s.prev_mode)
		delete(s.cpath, runtime.heap_allocator())
		free(s, runtime.heap_allocator())
	}, new_clone(CS_Chmod_Saved{cpath = cpath, prev_mode = prev_mode}, heap))
	return true
}

@(private = "package")
cs_json_obj :: proc(t: ^testing.T, r: Result) -> (json.Object, bool) {
	if !testing.expectf(t, r.ok, "expected ok result, got err=%q", r.error) do return nil, false
	val, err := jg.parse_string(r.data, allocator = context.temp_allocator)
	if !testing.expectf(t, err == nil, "invalid JSON data: %v (%s)", err, r.data) do return nil, false
	o, ok := val.(json.Object)
	if !testing.expect(t, ok, "expected JSON object data") do return nil, false
	return o, true
}

@(private = "package")
cs_str :: proc(o: json.Object, key: string) -> string {
	if s, ok := o[key].(json.String); ok do return string(s)
	return ""
}

@(private = "package")
cs_bool :: proc(o: json.Object, key: string) -> bool {
	if b, ok := o[key].(json.Boolean); ok do return bool(b)
	return false
}

@(private = "package")
cs_int :: proc(o: json.Object, key: string) -> int {
	if v, ok := o[key].(json.Integer); ok do return int(v)
	if v, ok := o[key].(json.Float); ok do return int(v)
	return 0
}

@(private = "package")
cs_arr :: proc(o: json.Object, key: string) -> json.Array {
	if a, ok := o[key].(json.Array); ok do return a
	return nil
}

@(private = "package")
cs_names :: proc(arr: json.Array) -> [dynamic]string {
	out := make([dynamic]string, 0, len(arr), context.temp_allocator)
	for it in arr {
		if o, ok := it.(json.Object); ok do append(&out, cs_str(o, "name"))
	}
	return out
}

@(private = "package")
cs_has :: proc(list: []string, want: string) -> bool {
	for s in list do if s == want do return true
	return false
}

@(private = "package")
cs_find_by_name :: proc(arr: json.Array, name: string) -> (json.Object, bool) {
	for it in arr {
		if o, ok := it.(json.Object); ok && cs_str(o, "name") == name do return o, true
	}
	return nil, false
}

@(private = "package")
cs_write_skill :: proc(dir, name, desc: string, fm_extra := "", body := "Body\n") -> string {
	raw := fmt.tprintf("---\nname: %s\ndescription: %s\n%s---\n%s", name, desc, fm_extra, body)
	_ = tk_write(fmt.tprintf("%s/SKILL.md", dir), raw)
	return dir
}

@(private = "package")
cs_write_file :: proc(path, content: string, executable := false) -> bool {
	if !tk_write(path, content) do return false
	if executable {
		return posix.chmod(strings.clone_to_cstring(path, context.temp_allocator), {.IRUSR, .IWUSR, .IXUSR}) == .OK
	}
	return true
}

@(private = "package")
cs_symlink :: proc(t: ^testing.T, target, link: string, msg := "symlink created") -> bool {
	if i := strings.last_index_byte(link, '/'); i > 0 do os.make_directory_all(link[:i])
	ok := posix.symlink(
		strings.clone_to_cstring(target, context.temp_allocator),
		strings.clone_to_cstring(link, context.temp_allocator),
	) == .OK
	return testing.expect(t, ok, msg)
}

@(private = "package")
cs_manifest_has :: proc(slug: string) -> bool {
	sync.lock(&skills_mu)
	manifests := skills_asset_manifests_load_locked(context.temp_allocator)
	sync.unlock(&skills_mu)
	_, ok := manifests[slug]
	return ok
}

@(private = "package")
cs_check_ledger_clean :: proc(t: ^testing.T, id: string, ui: Caller) {
	chk := run_command(Ledger_Check{id = id}, ui)
	testing.expectf(t, chk.ok && strings.contains(chk.data, `"out_of_band":[]`), "ledger clean for %s: %s", id, chk.data)
}

@(private = "package")
cs_adopt_skill_exec :: proc(t: ^testing.T, cmd: Skill_Adopt, caller: Caller) -> (json.Object, bool) {
	dry_cmd := cmd
	dry_cmd.expected_digest = ""
	dry, ok := cs_json_obj(t, run_command(dry_cmd, caller))
	if !ok do return nil, false
	exec_cmd := cmd
	exec_cmd.expected_digest = cs_str(dry, "digest")
	return cs_json_obj(t, run_command(exec_cmd, caller))
}

@(private = "package")
cs_adopt_inst_exec :: proc(t: ^testing.T, cmd: Instructions_Adopt, caller: Caller) -> (json.Object, bool) {
	dry_cmd := cmd
	dry_cmd.expected_digest = ""
	dry, ok := cs_json_obj(t, run_command(dry_cmd, caller))
	if !ok do return nil, false
	exec_cmd := cmd
	exec_cmd.expected_digest = cs_str(dry, "digest")
	return cs_json_obj(t, run_command(exec_cmd, caller))
}

// ---- Test 1: Pure invariants (Rule 1), hardlink/manifest guards, and exported layout extraction ----

@(test)
customization_skills_invariants_and_asset_guards :: proc(t: ^testing.T) {
	fx, alloc := cs_fixture_begin(t, "cs-invariants")
	context.allocator = alloc

	// 1. Structural invariant positive & negative controls (Rule 1).
	testing.expect(t, customization_native_skills_check(nil, true), "empty native list is valid")
	testing.expect(t, skills_inventory_check(nil, nil, nil, {}), "empty inventory is valid")

	valid_ns := Native_Skill_Item{
		name        = "alpha",
		harness     = "pi",
		account     = "default",
		source_path = fmt.tprintf("%s/.agents/skills/alpha", fx.fake_home),
		can_archive = true,
	}
	testing.expect(t, customization_native_skills_check([]Native_Skill_Item{valid_ns}, true), "valid native skill passes check")

	bad_cases := []struct{ label: string, mutate: proc(ns: ^Native_Skill_Item, data_root: string) }{
		{"invalid_harness", proc(ns: ^Native_Skill_Item, _: string) { ns.harness = "bogus" }},
		{"dotdot_path", proc(ns: ^Native_Skill_Item, _: string) { ns.source_path = "/tmp/../escape" }},
		{"agy_profile_path", proc(ns: ^Native_Skill_Item, dr: string) { ns.source_path = fmt.tprintf("%s/antigravity/profiles/p1/skills/x", dr) }},
		{"credential_name", proc(ns: ^Native_Skill_Item, _: string) { ns.source_path = "/tmp/.claude.json" }},
		{"symlink_without_ancestor_flag", proc(ns: ^Native_Skill_Item, _: string) { ns.is_symlink = true; ns.has_symlink_ancestor = false }},
		{"can_archive_on_read_only", proc(ns: ^Native_Skill_Item, _: string) { ns.read_only = true; ns.can_archive = true }},
		{"copilot_writable", proc(ns: ^Native_Skill_Item, _: string) { ns.harness = "copilot"; ns.read_only = false; ns.can_archive = false }},
		{"file_count_mismatch", proc(ns: ^Native_Skill_Item, _: string) { ns.file_count = 2 }},
	}
	caught_native := 0
	for bc in bad_cases {
		copy_ns := valid_ns
		bc.mutate(&copy_ns, fx.ir.data_root)
		if !customization_native_skills_check([]Native_Skill_Item{copy_ns}, true) {
			caught_native += 1
		} else {
			testing.expectf(t, false, "native invariant failed to reject %s", bc.label)
		}
	}
	// Duplicate realpath in deduplicated list + unsorted asset_files must fail.
	dup_pair := [2]Native_Skill_Item{valid_ns, valid_ns}
	if !customization_native_skills_check(dup_pair[:], deduplicated = true) do caught_native += 1
	unsorted_ns := valid_ns
	unsorted_ns.asset_files = make([dynamic]string, 0, 2, context.temp_allocator)
	append(&unsorted_ns.asset_files, "z.sh", "a.sh")
	unsorted_ns.file_count = 2
	if !customization_native_skills_check([]Native_Skill_Item{unsorted_ns}, true) do caught_native += 1
	testing.expect_value(t, caught_native, len(bad_cases) + 2)

	// Scoped inventory check rejects cross-harness native leak & out-of-order Deckhand records.
	scoped_claude := Skill_Session_Scope{scoped = true, project_root = fx.ir.proj_dir, harness = "claude"}
	pi_raw := [1]Native_Skill_Item{valid_ns}
	testing.expect(t, !skills_inventory_check(nil, pi_raw[:], pi_raw[:], scoped_claude), "scoped claude inventory must reject pi native item")
	bad_order := [2]Skill_Record{
		{meta = {name = "zeta", version = 1, created_by = "user", status = "active"}, effective_status = "active", always_listed = true, abs_path = "/tmp/skills/zeta/SKILL.md"},
		{meta = {name = "alpha", version = 1, created_by = "user", status = "active"}, effective_status = "active", always_listed = true, abs_path = "/tmp/skills/alpha/SKILL.md"},
	}
	testing.expect(t, !skills_inventory_check(bad_order[:], nil, nil, {}), "unsorted deckhand records must fail skills_inventory_check")

	// 2. Hardlink rejection & manifest preservation on mid-edit broken SKILL.md vs deletion prune.
	skill_dir := fmt.tprintf("%s/skills/hl-skill", fx.ir.notes)
	valid_md := "---\nname: hl-skill\ndescription: Hardlink and manifest test\nversion: 1\ncreated_by: user\nstatus: active\n---\n\n# Hardlink test\n"
	skill_md := fmt.tprintf("%s/SKILL.md", skill_dir)
	_ = cs_write_file(skill_md, valid_md)
	_ = cs_write_file(fmt.tprintf("%s/scripts/ok.sh", skill_dir), "#!/bin/sh\necho ok\n")

	msha, fcount, terr := skill_assets_trust_slug("hl-skill")
	testing.expectf(t, terr == "" && fcount == 1 && msha != "", "trust failed: err=%q count=%d", terr, fcount)

	// Mid-edit parse failure must NEVER prune trusted manifest; deleting SKILL.md DOES prune it.
	_ = cs_write_file(skill_md, "---\nname: [broken mid-edit\n")
	skills_snapshot_reset_for_test()
	_, _ = skills_sync_harnesses()
	testing.expect(t, cs_manifest_has("hl-skill"), "mid-edit parse failure must NEVER prune trusted manifest")

	_ = os.remove(skill_md)
	skills_snapshot_reset_for_test()
	_, _ = skills_sync_harnesses()
	testing.expect(t, !cs_manifest_has("hl-skill"), "absent SKILL.md on disk should prune orphan manifest")

	// Hard-linked file inside skill folder rejected by both scan and nofollow copy.
	outside_secret := fmt.tprintf("%s/outside.txt", fx.real_root)
	_ = cs_write_file(outside_secret, "sensitive data\n")
	hl_path := fmt.tprintf("%s/scripts/linked.txt", skill_dir)
	lrc := posix.link(
		strings.clone_to_cstring(outside_secret, context.temp_allocator),
		strings.clone_to_cstring(hl_path, context.temp_allocator),
	)
	if !testing.expect_value(t, lrc, posix.result.OK) do return

	_, serr := skill_scan_assets(skill_dir)
	testing.expectf(t, strings.contains(serr, "hard-linked"), "expected hard-linked scan error, got: %q", serr)
	cok, cerr := skill_copy_verified_asset_nofollow(hl_path, fmt.tprintf("%s/copy-out.txt", fx.real_root), customization_sha256_hex("sensitive data\n"), false)
	testing.expectf(t, !cok && strings.contains(cerr, "hard-linked"), "expected hard-linked copy rejection, got: %q", cerr)

	// 3. review_extract_skill_read_path extracts slugs from all 7 exported layouts.
	layouts := [7]struct{ path, slug: string }{
		{"/data/harness-skills/pi/global-pi/SKILL.md", "global-pi"},
		{"/data/harness-skills/pi-explicit/explicit-pi/SKILL.md", "explicit-pi"},
		{"/data/harness-skills/pi-explicit-projects/0123456789abcdef/explicit-local/SKILL.md", "explicit-local"},
		{"/data/harness-skills/codex/global-codex/SKILL.md", "global-codex"},
		{"/data/harness-skills/pi-projects/0123456789abcdef/proj-pi/SKILL.md", "proj-pi"},
		{"/data/harness-skills/claude-plugin/skills/global-claude/SKILL.md", "global-claude"},
		{"/data/harness-skills/claude-projects/fedcba9876543210/skills/proj-claude/SKILL.md", "proj-claude"},
	}
	paths := make([]string, len(layouts), context.temp_allocator)
	for l, i in layouts do paths[i] = l.path
	extracted := make([dynamic]string, 0, len(layouts), context.temp_allocator)
	review_extract_skill_read_path(strings.join(paths, "\n", context.temp_allocator), &extracted, context.temp_allocator)
	for l in layouts {
		testing.expectf(t, cs_has(extracted[:], l.slug), "missing extracted slug %s", l.slug)
	}
}

// ---- Test 2: Discovery, pinned dedup JSON, security-adjacent names, refusal matrix & scope flags ----

@(test)
skills_inventory_discovery_dedup_and_security_matrix :: proc(t: ^testing.T) {
	fx, alloc := cs_fixture_begin(t, "cs-inv-sec")
	context.allocator = alloc

	ag_root := fmt.tprintf("%s/.agents/skills", fx.fake_home)
	pi_root := fmt.tprintf("%s/.pi/agent/skills", fx.fake_home)
	cl_root := fmt.tprintf("%s/.claude/skills", fx.fake_home)

	// Phase A: Pinned wire JSON for multi-file dedup across 3 roots + credential & symlink asset refusal.
	ag_dir := cs_write_skill(fmt.tprintf("%s/multi-tool", ag_root), "multi-tool", "Multi-file native skill")
	_ = cs_write_file(fmt.tprintf("%s/scripts/run.sh", ag_dir), "#!/bin/sh\necho ok\n")
	_ = cs_write_file(fmt.tprintf("%s/templates/prompt.md", ag_dir), "Template content\n")
	_ = cs_write_file(fmt.tprintf("%s/references/notes.txt", ag_dir), "Reference notes\n")
	if !cs_symlink(t, ag_dir, fmt.tprintf("%s/multi-tool", pi_root), "pi symlink") do return
	if !cs_symlink(t, ag_dir, fmt.tprintf("%s/multi-tool", cl_root), "claude symlink") do return

	cred_dir := cs_write_skill(fmt.tprintf("%s/bad-cred-sk", pi_root), "bad-cred-sk", "Has secret")
	_ = cs_write_file(fmt.tprintf("%s/.env", cred_dir), "API_KEY=nope\n")
	sym_dir := cs_write_skill(fmt.tprintf("%s/bad-sym-sk", pi_root), "bad-sym-sk", "Has symlink asset")
	if !cs_symlink(t, fmt.tprintf("%s/scripts/run.sh", ag_dir), fmt.tprintf("%s/scripts/link.sh", sym_dir), "asset symlink") do return

	skills_snapshot_reset_for_test()
	r_pin, _ := skills_inventory_apply(Skills_Inventory{}, fx.ui)
	if !testing.expectf(t, r_pin.ok, "pinned inventory failed: %s", r_pin.error) do return
	expected_json := `{"deckhand_skills":[],"native_skills":[{"name":"bad-cred-sk","description":"Has secret","harness":"pi","also_codex":false,"account":"default","source_path":"<HOME>/.pi/agent/skills/bad-cred-sk","is_symlink":false,"has_symlink_ancestor":false,"can_archive":true,"can_remove":true,"file_count":0,"asset_files":[],"linked_paths":[],"already_in_deckhand":false},{"name":"bad-sym-sk","description":"Has symlink asset","harness":"pi","also_codex":false,"account":"default","source_path":"<HOME>/.pi/agent/skills/bad-sym-sk","is_symlink":false,"has_symlink_ancestor":false,"can_archive":true,"can_remove":true,"file_count":0,"asset_files":[],"linked_paths":[],"already_in_deckhand":false},{"name":"multi-tool","description":"Multi-file native skill","harness":"pi","also_codex":true,"account":"default","source_path":"<HOME>/.agents/skills/multi-tool","is_symlink":false,"has_symlink_ancestor":false,"can_archive":true,"can_remove":true,"file_count":3,"asset_files":["references/notes.txt","scripts/run.sh","templates/prompt.md"],"linked_paths":["<HOME>/.pi/agent/skills/multi-tool","<HOME>/.claude/skills/multi-tool"],"already_in_deckhand":false}]}`
	norm, _ := strings.replace_all(r_pin.data, fx.fake_home, "<HOME>", context.temp_allocator)
	testing.expect_value(t, norm, expected_json)

	// Phase B: Deckhand scope_models / scope_invalid + security-adjacent names not over-refused.
	_ = cs_write_skill(fmt.tprintf("%s/skills/model-scoped", fx.ir.notes), "model-scoped", "Qwen helper", "version: 1\ncreated_by: user\nstatus: active\nscope_models: qwen\n")
	_ = cs_write_skill(fmt.tprintf("%s/skills/bad-scope", fx.ir.notes), "bad-scope", "Invalid scope", "version: 1\ncreated_by: user\nstatus: active\nscope_harnesses: bogus_harness\n")

	safe_names := [4]string{"token-counter", "secret-scanner", "credential-rotation", "id_tools"}
	safe_roots := [3]struct{ dir, harness, account: string }{
		{ag_root, "pi", "default"},
		{cl_root, "claude", "default"},
		{fmt.tprintf("%s/.github/skills", fx.ir.proj_dir), "copilot", "demo"},
	}
	for rt in safe_roots {
		for nm in safe_names {
			_ = cs_write_skill(fmt.tprintf("%s/%s", rt.dir, nm), nm, fmt.tprintf("Skill %s", nm))
		}
	}

	// Phase C: All 7 security-refused native layouts + mode-000 asset fail-closed + clean control.
	// 2(a): .claude.json inside skill dir
	dir_2a := cs_write_skill(fmt.tprintf("%s/refuse-2a", ag_root), "refuse-2a", "2a")
	_ = cs_write_file(fmt.tprintf("%s/.claude.json", dir_2a), `{"oauthAccount":{}}`)
	_ = cs_write_file(fmt.tprintf("%s/leak_2a.txt", dir_2a), "secret\n")
	// 2(b): antigravity-cli state inside skill dir
	dir_2b := cs_write_skill(fmt.tprintf("%s/refuse-2b", ag_root), "refuse-2b", "2b")
	_ = cs_write_file(fmt.tprintf("%s/antigravity-cli/installation_id", dir_2b), "id-123\n")
	_ = cs_write_file(fmt.tprintf("%s/antigravity-cli/conversations/x.pb", dir_2b), "conv\n")
	// 2(c): symlink to skill inside skills dir holding .claude.json
	ext_skills := fmt.tprintf("%s/r/skills", fx.real_root)
	ext_2c := cs_write_skill(fmt.tprintf("%s/refuse-2c", ext_skills), "refuse-2c", "2c")
	_ = cs_write_file(fmt.tprintf("%s/.claude.json", ext_skills), `{"oauthAccount":{}}`)
	_ = cs_write_file(fmt.tprintf("%s/leak_2c.txt", ext_2c), "secret\n")
	if !cs_symlink(t, ext_2c, fmt.tprintf("%s/refuse-2c", ag_root), "2c symlink") do return
	// 2(d): registered Claude account dir is itself a skill dir
	dir_2d := cs_write_skill(fmt.tprintf("%s/refuse-2d", ag_root), "refuse-2d", "2d")
	_ = cs_write_file(fmt.tprintf("%s/leak_2d.txt", dir_2d), "secret\n")
	cs_with_claude_accounts(t, []Claude_Account_Setting{{label = "work", dir = dir_2d}})
	// Symlink SKILL.md -> credential file
	cred_file := fmt.tprintf("%s/secret-box/.claude.json", fx.real_root)
	_ = cs_write_file(cred_file, "---\nname: refuse-sym-md\ndescription: leaked\n---\nBody\n")
	dir_sym_md := fmt.tprintf("%s/refuse-sym-md", ag_root)
	_ = cs_write_file(fmt.tprintf("%s/leak_sym_md.txt", dir_sym_md), "secret\n")
	if !cs_symlink(t, cred_file, fmt.tprintf("%s/SKILL.md", dir_sym_md), "sym-md symlink") do return
	// Symlink skill dir -> inside credential folder
	cred_acct := fmt.tprintf("%s/cred-acct", fx.real_root)
	_ = cs_write_file(fmt.tprintf("%s/.claude.json", cred_acct), `{"oauthAccount":{}}`)
	cred_nested := cs_write_skill(fmt.tprintf("%s/nested-skill", cred_acct), "refuse-sym-cred", "cred")
	_ = cs_write_file(fmt.tprintf("%s/leak_sym_cred.txt", cred_nested), "secret\n")
	if !cs_symlink(t, cred_nested, fmt.tprintf("%s/refuse-sym-cred", ag_root), "sym-cred symlink") do return
	// Symlink skill dir -> inside agy profile
	agy_nested := cs_write_skill(fmt.tprintf("%s/antigravity/profiles/p1/nested-skill", fx.ir.data_root), "refuse-sym-agy", "agy")
	_ = cs_write_file(fmt.tprintf("%s/leak_sym_agy.txt", agy_nested), "secret\n")
	if !cs_symlink(t, agy_nested, fmt.tprintf("%s/refuse-sym-agy", ag_root), "sym-agy symlink") do return
	// Mode-000 asset fail-closed + clean control
	dir_unreadable := cs_write_skill(fmt.tprintf("%s/unreadable-asset", ag_root), "unreadable-asset", "Unreadable asset")
	_ = cs_write_file(fmt.tprintf("%s/scripts/ok.sh", dir_unreadable), "#!/bin/sh\necho ok\n")
	locked_asset := fmt.tprintf("%s/scripts/locked.txt", dir_unreadable)
	_ = cs_write_file(locked_asset, "cannot read\n")
	if !testing.expect(t, cs_with_chmod(t, locked_asset, {}), "chmod 0000 on asset") do return
	dir_ok := cs_write_skill(fmt.tprintf("%s/clean-control", ag_root), "clean-control", "Clean")
	_ = cs_write_file(fmt.tprintf("%s/scripts/ok.sh", dir_ok), "#!/bin/sh\necho ok\n")

	skills_snapshot_reset_for_test()
	r_all, _ := skills_inventory_apply(Skills_Inventory{}, fx.ui)
	obj, ok := cs_json_obj(t, r_all)
	if !ok do return

	for bad in ([?]string{
		"refuse-2a", "leak_2a.txt", "refuse-2b", "installation_id", "x.pb",
		"refuse-2c", "leak_2c.txt", "refuse-2d", "leak_2d.txt",
		"refuse-sym-md", "leak_sym_md.txt", "refuse-sym-cred", "leak_sym_cred.txt",
		"refuse-sym-agy", "leak_sym_agy.txt",
	}) {
		testing.expectf(t, !strings.contains(r_all.data, bad), "refused item/file %q leaked into inventory reply", bad)
	}

	// Sometimes witnesses across Deckhand scope fields & native discovery flags.
	witnesses := struct{ model_scoped, bad_scope, safe_hits, also_codex_t, also_codex_f, clean_ctrl, unreadable_zero: int }{}
	dh_arr := cs_arr(obj, "deckhand_skills")
	if m_obj, found := cs_find_by_name(dh_arr, "model-scoped"); found {
		ms := cs_arr(m_obj, "scope_models")
		if len(ms) == 1 && string(ms[0].(json.String)) == "qwen" && !cs_bool(m_obj, "scope_invalid") {
			witnesses.model_scoped += 1
		}
	}
	if b_obj, found := cs_find_by_name(dh_arr, "bad-scope"); found && cs_bool(b_obj, "scope_invalid") {
		witnesses.bad_scope += 1
	}

	found_keys := make(map[string]bool, 32, context.temp_allocator)
	for it in cs_arr(obj, "native_skills") {
		no, ook := it.(json.Object)
		if !ook do continue
		nm := cs_str(no, "name")
		found_keys[fmt.tprintf("%s|%s|%s|%s", cs_str(no, "harness"), cs_str(no, "account"), nm, cs_str(no, "source_path"))] = true
		if cs_bool(no, "also_codex") do witnesses.also_codex_t += 1
		else do witnesses.also_codex_f += 1
		if nm == "clean-control" && cs_int(no, "file_count") == 1 do witnesses.clean_ctrl += 1
		if nm == "unreadable-asset" {
			if posix.geteuid() != 0 {
				if cs_int(no, "file_count") == 0 && len(cs_arr(no, "asset_files")) == 0 do witnesses.unreadable_zero += 1
			} else {
				witnesses.unreadable_zero += 1
			}
		}
	}
	for rt in safe_roots {
		for nm in safe_names {
			want := fmt.tprintf("%s|%s|%s|%s/%s", rt.harness, rt.account, nm, rt.dir, nm)
			if testing.expectf(t, found_keys[want], "expected normal skill %s to be listed", want) do witnesses.safe_hits += 1
		}
	}
	testing.expect_value(t, witnesses.model_scoped, 1)
	testing.expect_value(t, witnesses.bad_scope, 1)
	testing.expect_value(t, witnesses.safe_hits, len(safe_roots) * len(safe_names))
	testing.expect(t, witnesses.also_codex_t > 0 && witnesses.also_codex_f > 0, "both also_codex=true and also_codex=false witnessed")
	testing.expect_value(t, witnesses.clean_ctrl, 1)
	testing.expect_value(t, witnesses.unreadable_zero, 1)
}

// ---- Test 3a: Session-scoping isolation matrix ----

@(test)
skills_inventory_and_list_session_scope_matrix :: proc(t: ^testing.T) {
	fx, alloc := cs_fixture_begin(t, "cs-sess-scope")
	context.allocator = alloc

	repo_a := fmt.tprintf("%s/proj-a", fx.real_root)
	wt_a := fmt.tprintf("%s/proj-a-worktrees/feat-x", fx.real_root)
	wt_a_gitdir := fmt.tprintf("%s/.git/worktrees/feat-x", repo_a)
	repo_b := fmt.tprintf("%s/proj-b-secret", fx.real_root)
	os.make_directory_all(wt_a_gitdir)
	os.make_directory_all(wt_a)
	os.make_directory_all(fmt.tprintf("%s/.git", repo_b))
	_ = cs_write_file(fmt.tprintf("%s/.git", wt_a), fmt.tprintf("gitdir: %s\n", wt_a_gitdir))
	_ = cs_write_file(fmt.tprintf("%s/commondir", wt_a_gitdir), "../..\n")
	_ = cs_write_file(fmt.tprintf("%s/gitdir", wt_a_gitdir), fmt.tprintf("%s/.git\n", wt_a))
	canon_a := skills_canonical_cwd(repo_a, context.temp_allocator)

	clear(&state.projects)
	append(&state.projects,
		Project{id = 101, name = "proj-a", cwd = repo_a},
		Project{id = 102, name = "proj-b", cwd = repo_b},
		Project{id = 103, name = "proj-a-wt", cwd = wt_a},
	)

	dh_specs := []struct{ slug, extra: string }{
		{"global-active", "created_by: user\nstatus: active\n"},
		{"a-only-active", fmt.tprintf("created_by: user\nstatus: active\nscope_projects: %s\n", repo_a)},
		{"b-only-active", fmt.tprintf("created_by: user\nstatus: active\nscope_projects: %s\n", repo_b)},
		{"ab-shared-active", fmt.tprintf("created_by: user\nstatus: active\nscope_projects: %s, %s\n", repo_a, repo_b)},
		{"a-only-draft", fmt.tprintf("created_by: agent\nstatus: draft\nscope_projects: %s\n", repo_a)},
		{"b-only-draft", fmt.tprintf("created_by: agent\nstatus: draft\nscope_projects: %s\n", repo_b)},
		{"a-only-stale", fmt.tprintf("created_by: agent\nstatus: stale\nscope_projects: %s\n", repo_a)},
		{"global-archived", "created_by: user\nstatus: archived\n"},
		{"claude-only-active", "created_by: user\nstatus: active\nscope_harnesses: claude\n"},
		{"agy-only-active", "created_by: user\nstatus: active\nscope_harnesses: agy\n"},
		{"invalid-scope-active", "created_by: user\nstatus: active\nscope_harnesses: bogus_harness\n"},
		{"haiku-only-active", "created_by: user\nstatus: active\nscope_models: haiku\n"},
	}
	for s in dh_specs {
		_ = cs_write_skill(fmt.tprintf("%s/skills/%s", fx.ir.notes, s.slug), s.slug, fmt.tprintf("Skill %s", s.slug), s.extra, "\n1. Run `true` and verify exit 0.\n")
	}

	pi_skills := fmt.tprintf("%s/.pi/agent/skills", fx.fake_home)
	agents_skills := fmt.tprintf("%s/.agents/skills", fx.fake_home)
	claude_skills := fmt.tprintf("%s/.claude/skills", fx.fake_home)
	agy_skills := fmt.tprintf("%s/.gemini/antigravity/skills", fx.fake_home)
	_ = cs_write_skill(fmt.tprintf("%s/pi-native", pi_skills), "pi-native", "Native pi")
	_ = cs_write_skill(fmt.tprintf("%s/b-only-active", pi_skills), "b-only-active", "Native b-only")
	shared_dir := cs_write_skill(fmt.tprintf("%s/agents-shared", agents_skills), "agents-shared", "Native shared")
	if !cs_symlink(t, shared_dir, fmt.tprintf("%s/agents-shared", pi_skills)) do return
	if !cs_symlink(t, shared_dir, fmt.tprintf("%s/agents-shared", claude_skills)) do return
	_ = cs_write_skill(fmt.tprintf("%s/global-active", agents_skills), "global-active", "Native global")
	_ = cs_write_skill(fmt.tprintf("%s/global-active", claude_skills), "global-active", "Native global cl")
	_ = cs_write_skill(fmt.tprintf("%s/a-only-draft", pi_skills), "a-only-draft", "Native draft")
	_ = cs_write_skill(fmt.tprintf("%s/agy-native", agy_skills), "agy-native", "Native agy")
	_ = cs_write_skill(fmt.tprintf("%s/antigravity/profiles/default/skills/agy-profile-secret", fx.ir.data_root), "agy-profile-secret", "Profile secret")
	_ = cs_write_skill(fmt.tprintf("%s/claude-native", claude_skills), "claude-native", "Native claude")
	_ = cs_write_skill(fmt.tprintf("%s/.github/skills/b-copilot-native", repo_b), "b-copilot-native", "B copilot")
	_ = cs_write_skill(fmt.tprintf("%s/.github/skills/a-copilot-native", repo_a), "a-copilot-native", "A copilot")

	cs_with_sessions(t, 90, []Open_Session{
		{id = 90, home = true, agent = .Pi, tabs = make_test_tabs({{id = 900, kind = Pi_Tab{}}})},
		{id = 201, project_id = 101, cwd = repo_a, agent = .Pi, tabs = make_test_tabs({
			{id = 701, kind = Pi_Tab{model = "anthropic/claude-sonnet-4-5"}},
			{id = 702, kind = Pi_Tab{model = "anthropic/claude-haiku-4-5:medium"}},
			{id = 703, kind = Pi_Tab{model = ""}},
			{id = 707, kind = Pi_Tab{model = "antigravity/gemini-2.5-pro"}},
			{id = 708, kind = Pi_Tab{model = "antigravity-work/gemini-2.5-pro:high"}},
			{id = 709, kind = Pi_Tab{model = "claude-bridge/claude-sonnet-4-5"}},
		})},
		{id = 202, project_id = 103, cwd = wt_a, agent = .Pi, tabs = make_test_tabs({{id = 704, kind = Pi_Tab{model = "anthropic/claude-sonnet-4-5"}}})},
		{id = 203, project_id = 101, cwd = repo_a, agent = .Claude, tabs = make_test_tabs({
			{id = 705, kind = Claude_Tab{harness = .Claude}},
			{id = 706, kind = Claude_Tab{harness = .Copilot}},
		})},
	})
	skills_snapshot_reset_for_test()

	tab_a_sonnet := Caller{kind = .Panel, tab_id = 701}
	tab_a_haiku := Caller{kind = .Panel, tab_id = 702}
	tab_a_nomodel := Caller{kind = .Panel, tab_id = 703}
	tab_wt_a := Caller{kind = .Panel, tab_id = 704}
	tab_a_claude := Caller{kind = .Panel, tab_id = 705, claude = true}
	tab_a_copilot := Caller{kind = .Panel, tab_id = 706, claude = true}
	tab_a_agy := Caller{kind = .Panel, tab_id = 707}
	tab_a_agy_work := Caller{kind = .Panel, tab_id = 708}
	tab_a_bridge := Caller{kind = .Panel, tab_id = 709}
	ctl := Caller{kind = .Control, tab_id = 900}
	home_panel := Caller{kind = .Panel, tab_id = 900}

	// Table-driven scoped inventory isolation checks.
	Scope_Case :: struct {
		label:        string,
		caller:       Caller,
		want_harness: string,
		want_via:     string,
		want_dh_n:    int,
		must_dh:      []string,
		must_nat:     []string,
		forbid:       []string,
	}
	cases := []Scope_Case{
		{
			label = "pi-sonnet", caller = tab_a_sonnet, want_harness = "pi", want_dh_n = 5,
			must_dh = {"global-active", "a-only-active", "ab-shared-active", "a-only-draft", "a-only-stale"},
			must_nat = {"a-only-draft", "agents-shared", "b-only-active", "global-active", "pi-native"},
			forbid = {repo_b, ".claude", "claude-native", "claude-only-active", ".gemini", "agy-native", "agy-only-active", "agy-profile-secret", "b-only-draft", "global-archived", "invalid-scope-active", "haiku-only-active", "b-copilot-native", "a-copilot-native"},
		},
		{
			label = "pi-haiku", caller = tab_a_haiku, want_harness = "pi", want_dh_n = 6,
			must_dh = {"haiku-only-active"},
			forbid = {repo_b, ".claude", "agy-only-active"},
		},
		{
			label = "pi-nomodel", caller = tab_a_nomodel, want_harness = "pi", want_dh_n = 5,
			forbid = {"haiku-only-active", "agy-only-active", repo_b},
		},
		{
			label = "pi-claude-bridge", caller = tab_a_bridge, want_harness = "pi", want_dh_n = 5,
			forbid = {"claude-native", "claude-only-active", repo_b},
		},
		{
			label = "pi-agy-default", caller = tab_a_agy, want_harness = "pi", want_via = "agy", want_dh_n = 6,
			must_dh = {"agy-only-active", "a-only-active"},
			must_nat = {"agy-native", "pi-native", "agents-shared"},
			forbid = {repo_b, ".claude", "claude-native", "claude-only-active", "agy-profile-secret", "b-copilot-native", "a-copilot-native"},
		},
		{
			label = "pi-agy-work", caller = tab_a_agy_work, want_harness = "pi", want_via = "agy", want_dh_n = 6,
			must_dh = {"agy-only-active", "a-only-active"},
			must_nat = {"agy-native", "pi-native", "agents-shared"},
			forbid = {repo_b, ".claude", "claude-native", "claude-only-active", "agy-profile-secret", "b-copilot-native", "a-copilot-native"},
		},
		{
			label = "pi-worktree-a", caller = tab_wt_a, want_harness = "pi", want_dh_n = 5,
			must_dh = {"a-only-active", "ab-shared-active"},
			forbid = {repo_b, "b-only-draft", "claude-native"},
		},
		{
			label = "claude-a", caller = tab_a_claude, want_harness = "claude", want_dh_n = 6,
			must_dh = {"claude-only-active"},
			must_nat = {"claude-native"},
			forbid = {repo_b, ".pi/agent", ".agents/skills", ".gemini", "pi-native", "agy-native", "agy-only-active", "b-only-active", "b-only-draft", "global-archived", "invalid-scope-active", "haiku-only-active", "b-copilot-native", "a-copilot-native"},
		},
		{
			label = "copilot-a", caller = tab_a_copilot, want_harness = "copilot", want_dh_n = 5,
			must_nat = {"a-copilot-native"},
			forbid = {repo_b, ".pi/agent", ".claude", ".gemini", "pi-native", "claude-native", "claude-only-active", "agy-native", "agy-only-active", "b-only-active", "b-only-draft", "global-archived", "invalid-scope-active", "haiku-only-active", "b-copilot-native"},
		},
	}

	saw_via_agy := 0
	r_a_data := ""
	for sc in cases {
		r, _ := skills_inventory_apply(Skills_Inventory{}, sc.caller)
		o, ok := cs_json_obj(t, r)
		if !ok do return
		if sc.label == "pi-sonnet" do r_a_data = r.data
		testing.expectf(t, cs_str(o, "scope") == "session" && cs_str(o, "project") == canon_a && cs_str(o, "harness") == sc.want_harness,
			"%s: scope=%q project=%q harness=%q", sc.label, cs_str(o, "scope"), cs_str(o, "project"), cs_str(o, "harness"))
		_, has_via := o["via"]
		if sc.want_via == "" {
			testing.expectf(t, !has_via, "%s must omit via", sc.label)
		} else {
			testing.expectf(t, cs_str(o, "via") == sc.want_via, "%s expected via=%q", sc.label, sc.want_via)
			saw_via_agy += 1
		}
		dh_names := cs_names(cs_arr(o, "deckhand_skills"))
		nat_names := cs_names(cs_arr(o, "native_skills"))
		testing.expectf(t, len(dh_names) == sc.want_dh_n, "%s: dh count=%d want=%d", sc.label, len(dh_names), sc.want_dh_n)
		for w in sc.must_dh do testing.expectf(t, cs_has(dh_names[:], w), "%s missing dh %q", sc.label, w)
		for w in sc.must_nat do testing.expectf(t, cs_has(nat_names[:], w), "%s missing nat %q", sc.label, w)
		for b in sc.forbid do testing.expectf(t, !strings.contains(r.data, b), "%s leaked %q", sc.label, b)
	}
	testing.expect_value(t, saw_via_agy, 2)

	// Deep field checks on project A pi-sonnet reply: matches_project, shadows, scope_projects_other, linked_paths, already_in_deckhand.
	o_a, _ := cs_json_obj(t, Result{ok = true, data = r_a_data})
	for dv in cs_arr(o_a, "deckhand_skills") {
		do_obj := dv.(json.Object)
		testing.expect(t, cs_bool(do_obj, "matches_project"), "matches_project true")
		switch cs_str(do_obj, "name") {
		case "global-active":
			shs := cs_arr(do_obj, "shadowed_by")
			testing.expect_value(t, len(shs), 1)
			if len(shs) == 1 {
				sh0 := shs[0].(json.Object)
				testing.expect(t, cs_str(sh0, "harness") == "pi" && cs_bool(sh0, "pi_native_wins") && !strings.contains(cs_str(sh0, "source_path"), ".claude"), "pi shadow isolated")
			}
		case "a-only-draft":
			testing.expect(t, cs_str(do_obj, "status") == "draft" && len(cs_arr(do_obj, "shadowed_by")) == 0, "draft status & zero shadows")
		case "a-only-stale":
			testing.expect_value(t, cs_str(do_obj, "status"), "stale")
		case "ab-shared-active":
			sps := cs_arr(do_obj, "scope_projects")
			testing.expect(t, len(sps) == 1 && string(sps[0].(json.String)) == repo_a && cs_int(do_obj, "scope_projects_other") == 1, "shared scope_projects redacted")
		case "a-only-active":
			_, has_other := do_obj["scope_projects_other"]
			testing.expect(t, !has_other, "omit scope_projects_other when 0 withheld")
		}
	}
	for nv in cs_arr(o_a, "native_skills") {
		no := nv.(json.Object)
		switch cs_str(no, "name") {
		case "agents-shared":
			lps := cs_arr(no, "linked_paths")
			testing.expect(t, len(lps) == 1 && strings.contains(string(lps[0].(json.String)), ".pi/agent/skills/agents-shared") && !strings.contains(string(lps[0].(json.String)), ".claude"), "linked_paths scoped")
		case "b-only-active":
			testing.expect(t, !cs_bool(no, "already_in_deckhand"), "no cross-project already_in_deckhand leak")
		case "a-only-draft":
			testing.expect(t, cs_bool(no, "already_in_deckhand"), "in-scope draft marks already_in_deckhand=true")
		}
	}

	// Prompt recall parity for project A (pi & via=agy).
	state.settings.prompt_recall_enabled = true
	r_rec_a, _ := memory_recall_apply(Memory_Recall{prompt = "Skill a-only-draft", limit = 5}, tab_a_sonnet)
	r_rec_b, _ := memory_recall_apply(Memory_Recall{prompt = "Skill b-only-draft", limit = 5}, tab_a_sonnet)
	r_rec_arch, _ := memory_recall_apply(Memory_Recall{prompt = "Skill global-archived", limit = 5}, tab_a_sonnet)
	o_rec_a, _ := cs_json_obj(t, r_rec_a); o_rec_b, _ := cs_json_obj(t, r_rec_b); o_rec_arch, _ := cs_json_obj(t, r_rec_arch)
	testing.expect(t, strings.contains(cs_str(o_rec_a, "context"), "a-only-draft"), "recall delivers in-scope draft")
	testing.expect(t, !strings.contains(cs_str(o_rec_b, "context"), "b-only-draft"), "recall excludes B draft")
	testing.expect(t, !strings.contains(cs_str(o_rec_arch, "context"), "global-archived"), "recall excludes archived")
	for agy_caller in ([2]Caller{tab_a_agy, tab_a_agy_work}) {
		r_ls_ag, _ := skill_list_apply(Skill_List{}, agy_caller)
		o_ls_ag, _ := cs_json_obj(t, r_ls_ag)
		testing.expect(t, cs_str(o_ls_ag, "harness") == "pi" && cs_str(o_ls_ag, "via") == "agy" && cs_has(cs_names(cs_arr(o_ls_ag, "skills"))[:], "agy-only-active") && !strings.contains(r_ls_ag.data, repo_b), "agy skill_list")
		r_ra, _ := memory_recall_apply(Memory_Recall{prompt = "Skill agy-only-active", limit = 5}, agy_caller)
		r_rp, _ := memory_recall_apply(Memory_Recall{prompt = "Skill a-only-active", limit = 5}, agy_caller)
		o_ra, _ := cs_json_obj(t, r_ra); o_rp, _ := cs_json_obj(t, r_rp)
		testing.expect(t, !strings.contains(cs_str(o_ra, "context"), "agy-only-active") && strings.contains(cs_str(o_rp, "context"), "a-only-active"), "agy prompt recall gating")
	}

	// Own vs foreign project_id check.
	r_own, _ := skills_inventory_apply(Skills_Inventory{project_id = 101}, tab_a_sonnet)
	testing.expect(t, r_own.ok && r_own.data == r_a_data, "own project_id matches")
	r_other, _ := skills_inventory_apply(Skills_Inventory{project_id = 102}, tab_a_sonnet)
	testing.expect(t, !r_other.ok && strings.contains(r_other.error, "own project"), "foreign project_id refused")

	// Unscoped .UI, .Control, Home .Panel parity.
	r_ui, _ := skills_inventory_apply(Skills_Inventory{}, fx.ui)
	r_ctl, _ := skills_inventory_apply(Skills_Inventory{}, ctl)
	r_home, _ := skills_inventory_apply(Skills_Inventory{}, home_panel)
	testing.expect(t, r_ctl.data == r_ui.data && r_home.data == r_ui.data, "UI/Control/Home Panel identical")
	o_ui, _ := cs_json_obj(t, r_ui)
	_, has_scope_ui := o_ui["scope"]
	testing.expect(t, !has_scope_ui && len(cs_arr(o_ui, "deckhand_skills")) == 12, "unscoped sees all 12 without scope field")
	if ab, found := cs_find_by_name(cs_arr(o_ui, "deckhand_skills"), "ab-shared-active"); testing.expect(t, found, "ab-shared-active missing in unscoped inventory") {
		_, has_o := ab["scope_projects_other"]
		testing.expect(t, len(cs_arr(ab, "scope_projects")) == 2 && !has_o, "unscoped ab-shared shows both projects")
	}
	for present in ([3]string{"b-only-active", "claude-native", "b-copilot-native"}) {
		testing.expectf(t, strings.contains(r_ui.data, present), "UI sees %s", present)
	}

	// skill_list session-scoped, draft filter, worktree, and unscoped.
	r_ls_a, _ := skill_list_apply(Skill_List{}, tab_a_sonnet)
	o_ls_a, _ := cs_json_obj(t, r_ls_a)
	_, ls_via := o_ls_a["via"]
	ls_a_names := cs_names(cs_arr(o_ls_a, "skills"))
	testing.expect(t, cs_str(o_ls_a, "scope") == "session" && cs_str(o_ls_a, "project") == canon_a && cs_str(o_ls_a, "harness") == "pi" && !ls_via, "skill_list header")
	testing.expect(t, len(ls_a_names) == 6 && cs_int(o_ls_a, "active_count") == 3 && cs_int(o_ls_a, "draft_count") == 1 && cs_int(o_ls_a, "total") == 6, "skill_list counts")
	for want in ([6]string{"global-active", "a-only-active", "ab-shared-active", "a-only-draft", "a-only-stale", "global-archived"}) {
		testing.expectf(t, cs_has(ls_a_names[:], want), "skill_list missing %q", want)
	}
	for forbid in ([6]string{"b-only-active", "b-only-draft", "claude-only-active", "agy-only-active", "invalid-scope-active", "haiku-only-active"}) {
		testing.expectf(t, !cs_has(ls_a_names[:], forbid), "skill_list leaked %q", forbid)
	}
	testing.expect(t, !strings.contains(r_ls_a.data, repo_b), "skill_list redacts repo_b")
	if ab, found := cs_find_by_name(cs_arr(o_ls_a, "skills"), "ab-shared-active"); testing.expect(t, found, "ab-shared-active missing in skill_list") {
		testing.expect(t, len(cs_arr(ab, "scope_projects")) == 1 && cs_int(ab, "scope_projects_other") == 1, "skill_list ab-shared redacted")
	}
	r_ls_d, _ := skill_list_apply(Skill_List{status = "draft"}, tab_a_sonnet)
	o_ls_d, _ := cs_json_obj(t, r_ls_d)
	testing.expect(t, len(cs_arr(o_ls_d, "skills")) == 1 && cs_has(cs_names(cs_arr(o_ls_d, "skills"))[:], "a-only-draft"), "skill_list draft filter")
	r_ls_wt, _ := skill_list_apply(Skill_List{}, tab_wt_a)
	o_ls_wt, _ := cs_json_obj(t, r_ls_wt)
	ls_wt_names := cs_names(cs_arr(o_ls_wt, "skills"))
	testing.expect(t, cs_str(o_ls_wt, "project") == canon_a && len(ls_wt_names) == 6 && cs_has(ls_wt_names[:], "a-only-draft") && !strings.contains(r_ls_wt.data, repo_b), "skill_list worktree")
	r_ls_ctl, _ := skill_list_apply(Skill_List{}, ctl)
	r_ls_ui, _ := skill_list_apply(Skill_List{}, fx.ui)
	o_ls_ctl, _ := cs_json_obj(t, r_ls_ctl)
	_, ls_has_scope := o_ls_ctl["scope"]
	testing.expect(t, r_ls_ctl.data == r_ls_ui.data && !ls_has_scope && cs_int(o_ls_ctl, "total") == 12, "unscoped skill_list")
}

// ---- Test 3b: Real production root resolution ----

@(test)
skills_inventory_session_scope_production_roots :: proc(t: ^testing.T) {
	fx, alloc := cs_fixture_begin(t, "cs-prod-roots", with_fake_home = false)
	context.allocator = alloc
	login_env.children = nil

	fake_home := fmt.tprintf("%s/home", fx.real_root)
	custom_pi := fmt.tprintf("%s/custom-pi-agent", fake_home)
	custom_cop := fmt.tprintf("%s/custom-copilot-home", fake_home)
	acct1_dir := fmt.tprintf("%s/claude-acct-one", fake_home)
	acct2_dir := fmt.tprintf("%s/claude-acct-two", fake_home)
	repo_a := fmt.tprintf("%s/proj-a", fx.real_root)
	repo_b := fmt.tprintf("%s/proj-b-other", fx.real_root)
	for d in ([7]string{fake_home, custom_pi, custom_cop, acct1_dir, acct2_dir, repo_a, repo_b}) do os.make_directory_all(d)

	tk_env(t, "HOME", fake_home)
	tk_env(t, "PI_CODING_AGENT_DIR", custom_pi)
	tk_env(t, "COPILOT_HOME", custom_cop)
	tk_env_unset(t, "CLAUDE_CONFIG_DIR")

	cs_with_claude_accounts(t, []Claude_Account_Setting{
		{label = "WorkAlpha", dir = acct1_dir, added = true},
		{label = "WorkBeta", dir = acct2_dir, added = true},
	})
	_ = cs_write_skill(fmt.tprintf("%s/skills/acct1-only-skill", acct1_dir), "acct1-only-skill", "A1")
	_ = cs_write_skill(fmt.tprintf("%s/skills/acct2-only-skill", acct2_dir), "acct2-only-skill", "A2")
	_ = cs_write_skill(fmt.tprintf("%s/.claude/skills/default-claude-skill", fake_home), "default-claude-skill", "DefCl")
	_ = cs_write_skill(fmt.tprintf("%s/skills/custom-pi-skill", custom_pi), "custom-pi-skill", "CustomPi")
	_ = cs_write_skill(fmt.tprintf("%s/.agents/skills/shared-agents-skill", fake_home), "shared-agents-skill", "SharedAg")
	_ = cs_write_skill(fmt.tprintf("%s/skills/custom-cop-skill", custom_cop), "custom-cop-skill", "CustomCop")
	_ = cs_write_skill(fmt.tprintf("%s/.github/skills/proj-a-cop-skill", repo_a), "proj-a-cop-skill", "ProjACop")
	_ = cs_write_skill(fmt.tprintf("%s/.github/skills/proj-b-cop-skill", repo_b), "proj-b-cop-skill", "ProjBCop")

	clear(&state.projects)
	append(&state.projects,
		Project{id = 301, name = "proj-a", cwd = repo_a},
		Project{id = 302, name = "proj-b", cwd = repo_b},
		Project{id = 303, name = "proj-a-remote", cwd = repo_a, machine = 7},
	)
	cs_with_sessions(t, 0, []Open_Session{
		{id = 401, project_id = 301, cwd = repo_a, agent = .Claude, tabs = make_test_tabs({{id = 801, kind = Claude_Tab{harness = .Claude, account = acct2_dir}}})},
		{id = 402, project_id = 301, cwd = repo_a, agent = .Pi, tabs = make_test_tabs({{id = 802, kind = Pi_Tab{}}})},
		{id = 403, project_id = 301, cwd = repo_a, agent = .Claude, tabs = make_test_tabs({{id = 803, kind = Claude_Tab{harness = .Copilot}}})},
		{id = 404, project_id = 303, cwd = repo_a, machine = 7, agent = .Claude, tabs = make_test_tabs({{id = 804, kind = Claude_Tab{harness = .Copilot}}})},
	})
	skills_snapshot_reset_for_test()

	r_cl, _ := skills_inventory_apply(Skills_Inventory{}, Caller{kind = .Panel, tab_id = 801, claude = true})
	o_cl, ok := cs_json_obj(t, r_cl)
	if !ok do return
	nat_cl := cs_arr(o_cl, "native_skills")
	testing.expect(t, len(nat_cl) == 1 && cs_str(nat_cl[0].(json.Object), "name") == "acct2-only-skill" && cs_str(nat_cl[0].(json.Object), "account") == "WorkBeta", "WorkBeta isolated")
	for bad in ([?]string{acct1_dir, "WorkAlpha", "acct1-only-skill", "default-claude-skill", custom_pi, "custom-pi-skill", "shared-agents-skill", custom_cop, "custom-cop-skill", "proj-a-cop-skill", "proj-b-cop-skill", repo_b}) {
		testing.expectf(t, !strings.contains(r_cl.data, bad), "WorkBeta leaked %q", bad)
	}

	r_pi, _ := skills_inventory_apply(Skills_Inventory{}, Caller{kind = .Panel, tab_id = 802})
	testing.expect(t, r_pi.ok && strings.contains(r_pi.data, "custom-pi-skill") && strings.contains(r_pi.data, "shared-agents-skill"), "pi uses PI_CODING_AGENT_DIR + .agents")
	for bad in ([?]string{acct1_dir, acct2_dir, "WorkAlpha", "WorkBeta", "acct1-only-skill", "acct2-only-skill", custom_cop, "custom-cop-skill", "proj-a-cop-skill", repo_b}) {
		testing.expectf(t, !strings.contains(r_pi.data, bad), "pi leaked %q", bad)
	}

	r_cop, _ := skills_inventory_apply(Skills_Inventory{}, Caller{kind = .Panel, tab_id = 803, claude = true})
	testing.expect(t, r_cop.ok && strings.contains(r_cop.data, "custom-cop-skill") && strings.contains(r_cop.data, "proj-a-cop-skill"), "copilot uses COPILOT_HOME + proj-a .github")
	for bad in ([?]string{acct1_dir, acct2_dir, custom_pi, "custom-pi-skill", "proj-b-cop-skill", repo_b}) {
		testing.expectf(t, !strings.contains(r_cop.data, bad), "copilot leaked %q", bad)
	}

	r_rem, _ := skills_inventory_apply(Skills_Inventory{}, Caller{kind = .Panel, tab_id = 804, claude = true})
	testing.expect(t, r_rem.ok && !strings.contains(r_rem.data, "proj-a-cop-skill"), "remote Copilot (machine!=0) never scans local .github/skills")
}

@(private = "file")
make_test_tabs :: proc(items: []Tab) -> [dynamic]Tab {
	out := make([dynamic]Tab, 0, len(items), context.temp_allocator)
	for it in items do append(&out, it)
	return out
}

// ---- Test 4: Full adopt -> scope -> trust -> export -> restore lifecycle + #574 staging + regressions ----

@(test)
skill_adopt_scope_trust_restore_lifecycle :: proc(t: ^testing.T) {
	fx, alloc := cs_fixture_begin(t, "cs-adopt-life")
	context.allocator = alloc

	witnesses := struct{ conflict_refused, owned_link_refused, scope_refused, scope_updated, adopted, trusted, restored, agy_archived, claude_staged_rollback: int }{}

	// Multi-file native skill in ~/.agents/skills/my-tool with extra_frontmatter + 0700 bin/run.sh + 0600 templates/out.txt.
	native_dir := fmt.tprintf("%s/.agents/skills/my-tool", fx.fake_home)
	_ = cs_write_file(fmt.tprintf("%s/SKILL.md", native_dir), "---\nname: my-tool\ndescription: >-\n  Multi-file helper\n  for deploys\ndisable-model-invocation: true\nallowed-tools: Bash, Read\n---\n\n# My Tool\nUse bin/run.sh\n")
	_ = cs_write_file(fmt.tprintf("%s/templates/out.txt", native_dir), "hello template\n")
	if !testing.expect(t, cs_write_file(fmt.tprintf("%s/bin/run.sh", native_dir), "#!/bin/sh\necho hi\n", executable = true), "bin/run.sh") do return

	agy_dir := cs_write_skill(fmt.tprintf("%s/.gemini/antigravity/skills/agy-skill", fx.fake_home), "agy-skill", "Agy skill")
	dh_shadowed := cs_write_skill(fmt.tprintf("%s/skills/shadowed-one", fx.ir.notes), "shadowed-one", "Existing DH", "version: 1\ncreated_by: user\nstatus: active\ndisable-model-invocation: true\n")
	_ = cs_write_skill(fmt.tprintf("%s/.pi/agent/skills/shadowed-one", fx.fake_home), "shadowed-one", "Native pi shadow")

	// Existing locked slug for collision refusal + invalid scope skill + codex-only & draft shadow checks.
	dup_md := "---\nname: dup-slug\ndescription: Pre-existing locked skill\nversion: 3\ncreated_by: user\nstatus: active\nlocked: true\n---\nOriginal body\n"
	dup_dir := fmt.tprintf("%s/skills/dup-slug", fx.ir.notes)
	_ = cs_write_file(fmt.tprintf("%s/SKILL.md", dup_dir), dup_md)
	nat_dup := cs_write_skill(fmt.tprintf("%s/.agents/skills/dup-slug", fx.fake_home), "dup-slug", "Native dup")
	_ = cs_write_skill(fmt.tprintf("%s/skills/invalid-scope-skill", fx.ir.notes), "invalid-scope-skill", "Bad scope", "version: 1\ncreated_by: user\nstatus: active\nscope_projects: not-an-abs-path\n")

	proj_dir := fmt.tprintf("%s/my-proj", fx.real_root)
	os.make_directory_all(proj_dir)
	clear(&state.projects)
	append(&state.projects, Project{id = 9991, cwd = proj_dir})
	_ = cs_write_skill(fmt.tprintf("%s/skills/agents-shared", fx.ir.notes), "agents-shared", "Codex only", fmt.tprintf("version: 1\ncreated_by: user\nstatus: active\nscope_harnesses: codex\nscope_projects: %s\n", proj_dir))
	_ = cs_write_skill(fmt.tprintf("%s/skills/draft-shadow", fx.ir.notes), "draft-shadow", "Draft", "version: 1\ncreated_by: agent\nstatus: draft\n")
	for nm in ([2]string{"agents-shared", "draft-shadow"}) {
		_ = cs_write_skill(fmt.tprintf("%s/.agents/skills/%s", fx.fake_home, nm), nm, "Native")
	}

	// #574 symlinked SKILL.md pointing into env.data_root refused in single and skipped in bulk.
	owned_link := fmt.tprintf("%s/.agents/skills/owned-link", fx.fake_home)
	owned_target := fmt.tprintf("%s/owned.md", fx.ir.data_root)
	_ = cs_write_file(owned_target, "---\nname: owned-link\ndescription: owned\n---\nExample\n")
	if !cs_symlink(t, owned_target, fmt.tprintf("%s/SKILL.md", owned_link)) do return
	one_owned, _ := skill_adopt_apply({source_path = owned_link}, fx.ui)
	bulk_owned, _ := skills_adopt_all_apply({}, fx.ui)
	if testing.expect(t, !one_owned.ok && bulk_owned.ok && strings.contains(bulk_owned.data, "refused_realpath"), "owned symlinked SKILL.md refused") {
		witnesses.owned_link_refused += 1
	}

	// 1. Inventory shadow & project-match checks.
	skills_snapshot_reset_for_test()
	inv_r, _ := skills_inventory_apply(Skills_Inventory{project_id = 9991}, fx.ui)
	inv_o, ok := cs_json_obj(t, inv_r)
	if !ok do return
	if sh_dh, found := cs_find_by_name(cs_arr(inv_o, "deckhand_skills"), "shadowed-one"); testing.expect(t, found, "shadowed-one missing") {
		shs := cs_arr(sh_dh, "shadowed_by")
		testing.expect(t, len(shs) == 1 && cs_bool(shs[0].(json.Object), "pi_native_wins"), "pi_native_wins=true")
	}
	if cx_dh, found := cs_find_by_name(cs_arr(inv_o, "deckhand_skills"), "agents-shared"); testing.expect(t, found, "agents-shared missing") {
		shs := cs_arr(cx_dh, "shadowed_by")
		testing.expect(t, cs_bool(cx_dh, "matches_project") && len(shs) == 1 && cs_str(shs[0].(json.Object), "harness") == "codex" && !cs_bool(shs[0].(json.Object), "pi_native_wins"), "codex-only shadow")
	}
	if dr_dh, found := cs_find_by_name(cs_arr(inv_o, "deckhand_skills"), "draft-shadow"); testing.expect(t, found, "draft-shadow missing") {
		testing.expect_value(t, len(cs_arr(dr_dh, "shadowed_by")), 0)
	}
	if mt, found := cs_find_by_name(cs_arr(inv_o, "native_skills"), "my-tool"); found {
		testing.expect(t, cs_int(mt, "file_count") == 2 && cs_bool(mt, "can_archive"), "my-tool discovered")
	} else {
		testing.expect(t, false, "my-tool missing")
	}
	if ag, found := cs_find_by_name(cs_arr(inv_o, "native_skills"), "agy-skill"); found {
		testing.expect(t, cs_bool(ag, "can_archive"), "agy-skill archivable")
	} else {
		testing.expect(t, false, "agy-skill missing")
	}

	// 2. Collision refusal on existing locked slug (dry-run conflict=true, execute refused, content untouched).
	dry_dup, _ := skill_adopt_apply(Skill_Adopt{source_path = nat_dup}, fx.ui)
	dry_dup_o, ok2 := cs_json_obj(t, dry_dup)
	if !ok2 do return
	testing.expect(t, cs_bool(dry_dup_o, "conflict"), "dry-run reports conflict=true")
	exec_dup, _ := skill_adopt_apply(Skill_Adopt{source_path = nat_dup, expected_digest = cs_str(dry_dup_o, "digest")}, fx.ui)
	still_dup, _, _ := memory_read_text_nofollow(fmt.tprintf("%s/SKILL.md", dup_dir), context.temp_allocator)
	if testing.expectf(t, !exec_dup.ok && strings.contains(exec_dup.error, "already exists") && still_dup == dup_md, "collision refused at admission & original untouched: %q", exec_dup.error) do witnesses.conflict_refused += 1

	// 3. Skill_Set_Scope: CAS mismatch, invalid-scope partial refusal, bad project paths, valid update preserving extra_frontmatter.
	bad_scopes := []Skill_Set_Scope{
		{name = "shadowed-one", harnesses = "claude,codex", expected_version = 99},
		{name = "invalid-scope-skill", harnesses = "pi", expected_version = 1},
		{name = "dup-slug", projects = "my-repo", expected_version = 3},
		{name = "dup-slug", projects = "/", expected_version = 3},
		{name = "dup-slug", projects = "[/repo]", expected_version = 3},
	}
	for bs in bad_scopes {
		r_bs, _ := skill_set_scope_apply(bs, fx.ui)
		if testing.expectf(t, !r_bs.ok, "bad scope update %v must fail", bs) do witnesses.scope_refused += 1
	}
	ok_sc, _ := skill_set_scope_apply(Skill_Set_Scope{name = "shadowed-one", harnesses = "claude,codex", allow_atlas_patches = true, expected_version = 1}, fx.ui)
	sc_o, ok3 := cs_json_obj(t, ok_sc)
	if !ok3 do return
	saved_md, _, _ := memory_read_text_nofollow(fmt.tprintf("%s/SKILL.md", dh_shadowed), context.temp_allocator)
	if testing.expect(t, cs_int(sc_o, "version") == 2 && cs_bool(sc_o, "allow_atlas_patches") && strings.contains(saved_md, "disable-model-invocation: true"), "scope updated & extra_frontmatter preserved") {
		witnesses.scope_updated += 1
	}

	// 4. skill_patch_approve refused when allow_atlas_patches=false + export idempotency (inode & mtime preserved).
	np_body := "1. Step one.\n\n## Error Recovery\n- Recover.\n"
	_ = cs_write_skill(fmt.tprintf("%s/skills/no-patch-skill", fx.ir.notes), "no-patch-skill", "User skill", "version: 1\ncreated_by: user\nstatus: active\n", fmt.tprintf("\n%s", np_body))
	skills_snapshot_reset_for_test()
	pa_res := skill_patch_approve("no-patch-skill", "append_step", "Step two.", skill_body_sha256(np_body, context.temp_allocator), "test")
	testing.expect(t, !pa_res.ok && strings.contains(pa_res.error, "does not allow automatic Atlas patches"), pa_res.error)

	_, _ = skills_sync_harnesses()
	exp_root := skills_harness_export_root(context.temp_allocator)
	exp_np := fmt.tprintf("%s/pi/no-patch-skill/SKILL.md", exp_root)
	st1, st2: posix.stat_t
	testing.expect_value(t, posix.lstat(strings.clone_to_cstring(exp_np, context.temp_allocator), &st1), posix.result.OK)
	_, _ = skills_sync_harnesses()
	testing.expect_value(t, posix.lstat(strings.clone_to_cstring(exp_np, context.temp_allocator), &st2), posix.result.OK)
	testing.expect(t, st1.st_ino == st2.st_ino && st1.st_mtim.tv_sec == st2.st_mtim.tv_sec && st1.st_mtim.tv_nsec == st2.st_mtim.tv_nsec, "idempotent export preserves inode & mtime")

	// 5. Multi-file Skill_Adopt (SKILL.md normalization) -> mode preservation -> export -> edit + re-trust -> restore.
	dry_r, _ := skill_adopt_apply(Skill_Adopt{source_path = fmt.tprintf("%s/SKILL.md", native_dir), archive_source = true}, fx.ui)
	dry_o, ok4 := cs_json_obj(t, dry_r)
	if !ok4 do return
	digest := cs_str(dry_o, "digest")
	testing.expect(t, cs_bool(dry_o, "dry_run") && cs_str(dry_o, "slug") == "my-tool" && cs_int(dry_o, "file_count") == 2 && digest != "", "dry-run preview")

	exec_r, _ := skill_adopt_apply(Skill_Adopt{source_path = native_dir, harnesses = "pi,claude", archive_source = true, expected_digest = digest}, fx.ui)
	exec_o, ok5 := cs_json_obj(t, exec_r)
	if !ok5 do return
	adopt_id := cs_str(exec_o, "adopt_id")
	adopted_dir := fmt.tprintf("%s/skills/my-tool", fx.ir.notes)
	adopted_md, _, _ := memory_read_text_nofollow(fmt.tprintf("%s/SKILL.md", adopted_dir), context.temp_allocator)
	ameta, _, afm_ok, _ := skill_parse_frontmatter(adopted_md, context.temp_allocator)
	st_bin, st_tpl: posix.stat_t
	_ = posix.lstat(strings.clone_to_cstring(fmt.tprintf("%s/bin/run.sh", adopted_dir), context.temp_allocator), &st_bin)
	_ = posix.lstat(strings.clone_to_cstring(fmt.tprintf("%s/templates/out.txt", adopted_dir), context.temp_allocator), &st_tpl)
	if testing.expect(t, !cs_bool(exec_o, "dry_run") && cs_bool(exec_o, "assets_trusted") && cs_bool(exec_o, "archived") && adopt_id != "" && !os.exists(native_dir), "adopted & archived") &&
		testing.expect(t, afm_ok && !ameta.allow_atlas_patches && strings.contains(adopted_md, "disable-model-invocation: true"), "frontmatter & allow_atlas_patches=false") &&
		testing.expect(t, (.IXUSR in st_bin.st_mode) && !(.IXUSR in st_tpl.st_mode), "0700/0600 modes preserved") &&
		testing.expect(t, os.is_file(fmt.tprintf("%s/pi/my-tool/bin/run.sh", exp_root)) && os.is_file(fmt.tprintf("%s/claude-plugin/skills/my-tool/templates/out.txt", exp_root)), "immediate export") {
		witnesses.adopted += 1
	}

	_ = cs_write_file(fmt.tprintf("%s/templates/out.txt", adopted_dir), "updated template\n")
	trust_r, _ := skill_trust_assets_apply(Skill_Trust_Assets{name = "my-tool"}, fx.ui)
	trust_o, ok6 := cs_json_obj(t, trust_r)
	if !ok6 do return
	exp_tpl, _, _ := memory_read_text_nofollow(fmt.tprintf("%s/pi/my-tool/templates/out.txt", exp_root), context.temp_allocator)
	if testing.expect(t, cs_int(trust_o, "file_count") == 2 && exp_tpl == "updated template\n", "re-trusted & re-exported") do witnesses.trusted += 1

	rest_r, _ := adoption_restore_apply(Adoption_Restore{id = adopt_id, remove_deckhand_copy = true}, fx.ui)
	rest_o, ok7 := cs_json_obj(t, rest_r)
	if !ok7 do return
	if testing.expect(t, cs_bool(rest_o, "restored") && cs_bool(rest_o, "removed_deckhand_copy") && os.is_file(fmt.tprintf("%s/bin/run.sh", native_dir)) && !os.exists(adopted_dir) && !os.exists(fmt.tprintf("%s/pi/my-tool", exp_root)), "restored & cleaned exports") {
		witnesses.restored += 1
	}

	// 6. Agy archive parity.
	if _, ok8 := cs_adopt_skill_exec(t, Skill_Adopt{source_path = agy_dir, archive_source = true}, fx.ui); ok8 && testing.expect(t, !os.exists(agy_dir), "agy archive parity") {
		witnesses.agy_archived += 1
	}

	// 7. #574 adoption_stage backup staging outside ~/.claude/skills on force_overwrite restore + rollback.
	cl_skills_dir := fmt.tprintf("%s/.claude/skills", fx.fake_home)
	cl_staged := cs_write_skill(fmt.tprintf("%s/staged-sk", cl_skills_dir), "staged-sk", "Original Claude skill", "", "Original claude body\n")
	cl_exec_o, ok9 := cs_adopt_skill_exec(t, Skill_Adopt{source_path = cl_staged, archive_source = true}, fx.ui)
	if !ok9 do return
	cl_adopt_id := cs_str(cl_exec_o, "adopt_id")
	_ = cs_write_skill(cl_staged, "staged-sk", "Displaced occupant", "", "Displaced claude occupant\n")

	ledger_write_fail_hook = proc() -> bool { return true }
	cl_fail, _ := adoption_restore_apply(Adoption_Restore{id = cl_adopt_id, remove_deckhand_copy = true, force_overwrite = true}, fx.ui)
	ledger_write_fail_hook = nil
	testing.expect(t, !cl_fail.ok && strings.contains(cl_fail.error, "injected write failure"), cl_fail.error)
	disp_md, _, _ := memory_read_text_nofollow(fmt.tprintf("%s/SKILL.md", cl_staged), context.temp_allocator)
	testing.expect(t, strings.contains(disp_md, "Displaced claude occupant"), "displaced occupant returned on rollback")
	cl_entries, _ := os.read_all_directory_by_path(cl_skills_dir, context.temp_allocator)
	for ce in cl_entries {
		testing.expectf(t, !strings.has_prefix(ce.name, ".pending-"), "no staging dir leaked into ~/.claude/skills: %s", ce.name)
	}
	cl_retry, _ := adoption_restore_apply(Adoption_Restore{id = cl_adopt_id, remove_deckhand_copy = true, force_overwrite = true}, fx.ui)
	rest_cl_md, _, _ := memory_read_text_nofollow(fmt.tprintf("%s/SKILL.md", cl_staged), context.temp_allocator)
	if testing.expect(t, cl_retry.ok && strings.contains(rest_cl_md, "Original claude body") && !os.exists(fmt.tprintf("%s/skills/staged-sk", fx.ir.notes)), "retry restores original claude skill") {
		witnesses.claude_staged_rollback += 1
	}

	testing.expect_value(t, witnesses.conflict_refused, 1)
	testing.expect_value(t, witnesses.owned_link_refused, 1)
	testing.expect_value(t, witnesses.scope_refused, len(bad_scopes))
	testing.expect_value(t, witnesses.scope_updated, 1)
	testing.expect_value(t, witnesses.adopted, 1)
	testing.expect_value(t, witnesses.trusted, 1)
	testing.expect_value(t, witnesses.restored, 1)
	testing.expect_value(t, witnesses.agy_archived, 1)
	testing.expect_value(t, witnesses.claude_staged_rollback, 1)
}

// ---- Test 5: Codex catalog decoupling, review inventory budget & watchers ----

@(test)
skills_delivery_watchers_and_review_budget :: proc(t: ^testing.T) {
	fx, alloc := cs_fixture_begin(t, "cs-delivery")
	context.allocator = alloc

	// 1. Codex catalog decoupled from atlas_learns=false.
	state.settings.atlas_learns = false
	_ = cs_write_skill(fmt.tprintf("%s/skills/codex-helper", fx.ir.notes), "codex-helper", "Helps Codex run tests", "version: 1\ncreated_by: user\nstatus: active\nscope_harnesses: codex\n")
	_, _ = skills_sync_harnesses()
	testing.expect(t, memory_loaded_has_codex_skills(fx.ui, "codex") && memory_loaded_has_context(fx.ui, "codex") && !memory_loaded_has_codex_skills(fx.ui, "claude"), "codex catalog decoupled")
	ml_r, _ := memory_loaded_apply(Memory_Loaded{harness = "codex"}, fx.ui)
	ml_o, ok := cs_json_obj(t, ml_r)
	if !ok do return
	testing.expect(t, !cs_bool(ml_o, "enabled") && cs_bool(ml_o, "skills_catalog_available") && strings.contains(cs_str(ml_o, "skills_catalog"), "<deckhand_skills>") && strings.contains(cs_str(ml_o, "skills_catalog"), "codex-helper"), "codex catalog content")

	// 2. 25 user skills (allow_atlas_patches=false) must NEVER crowd out zzz-agent-skill in REVIEW_INVENTORY.
	for i in 0 ..< 25 {
		slug := fmt.tprintf("aaa-user-skill-%02d", i)
		_ = cs_write_skill(fmt.tprintf("%s/skills/%s", fx.ir.notes, slug), slug, fmt.tprintf("User adopted skill number %02d with a reasonably long description for budget testing", i), "version: 1\ncreated_by: user\nstatus: active\nallow_atlas_patches: false\n", "\n1. Do step.\n\n## Error Recovery\n- Fix it.\n")
	}
	_ = cs_write_skill(fmt.tprintf("%s/skills/zzz-agent-skill", fx.ir.notes), "zzz-agent-skill", "Atlas learned skill that must never be crowded out", "version: 1\ncreated_by: agent\nstatus: active\n", "\n1. Step.\n\n## Error Recovery\n- Recover.\n")
	skills_snapshot_reset_for_test()
	inv := review_build_inventory(context.temp_allocator)
	testing.expect(t, strings.contains(inv, "zzz-agent-skill") && strings.contains(inv, "## User Skills"), "user skills bounded & agent skill preserved")

	state.settings.atlas_learns = true
	run_dir := fmt.tprintf("%s/review-run", fx.real_root)
	os.make_directory_all(run_dir)
	run := Review_Async_Run{
		run_dir         = run_dir,
		meta_path       = fmt.tprintf("%s/meta.json", run_dir),
		applied_path    = fmt.tprintf("%s/applied.json", run_dir),
		stdout_raw      = learn_test_ndjson(`{"proposals":[{"kind":"skill_patch","target":"aaa-user-skill-00","op":"append_step","content":"2. Extra step.","why":"test"}]}`),
		surfaced_skills = []string{"aaa-user-skill-00"},
	}
	review_apply_typed_proposals(&run)
	applied_json, _, _ := memory_read_text_nofollow(run.applied_path, context.temp_allocator)
	testing.expect(t, strings.contains(applied_json, "does not allow Atlas patches"), applied_json)

	// 3. Watchers: pi, Claude, and Codex watch only their own instruction files & harness-skills dirs.
	idir := fmt.tprintf("%s/instructions", fx.ir.notes)
	exp_root := skills_harness_export_root(context.temp_allocator)
	proj_cwd := fmt.tprintf("%s/proj-watch", fx.real_root)
	for d in ([5]string{idir, fmt.tprintf("%s/pi", exp_root), fmt.tprintf("%s/claude-plugin/skills", exp_root), fmt.tprintf("%s/codex", exp_root), proj_cwd}) {
		os.make_directory_all(d)
	}
	testing.cleanup(t, proc(_: rawptr) {
		context.allocator = runtime.heap_allocator()
		reload_build({})
		claude_reload_build({}, .Claude)
		claude_reload_build({}, .Codex)
	}, nil)

	reload_build([]string{proj_cwd})
	real_pi := fs_real(fmt.tprintf("%s/pi", exp_root))
	if real_pi == "" do real_pi = fmt.tprintf("%s/pi", exp_root)
	testing.expect(t, cs_has(reload_watch_dirs(), real_pi), "reload_build watches harness-skills/pi")

	watch_cases := [2]struct{ h: Harness, want_md, forbid_md, want_skills: string }{
		{.Claude, "CLAUDE.md", "pi.md", fmt.tprintf("%s/claude-plugin/skills/", exp_root)},
		{.Codex, "codex.md", "CLAUDE.md", fmt.tprintf("%s/codex/", exp_root)},
	}
	for wc in watch_cases {
		claude_reload_build([]string{proj_cwd}, wc.h)
		srcs := claude_reload_sources_for_test(wc.h)
		_, has_ag := srcs[fmt.tprintf("%s/AGENTS.md", idir)]
		_, has_md := srcs[fmt.tprintf("%s/%s", idir, wc.want_md)]
		_, has_ov := srcs[fmt.tprintf("%s/overrides.json", idir)]
		_, has_no := srcs[fmt.tprintf("%s/%s", idir, wc.forbid_md)]
		_, has_sk := srcs[wc.want_skills]
		testing.expectf(t, has_ag && has_md && has_ov && !has_no && has_sk, "watcher mismatch for %v", wc.h)
	}
}

// ---- Test 6: Unarchive CAS/dial/lock rules + dial-bypass stat clearing model ----

@(test)
skill_write_unarchive_and_dial_bypass_model :: proc(t: ^testing.T) {
	fx, alloc := cs_fixture_begin(t, "cs-unarch-dial")
	context.allocator = alloc
	state.settings.atlas_learns = true
	state.settings.dial_atlas_skills = .Balanced

	agent := Caller{kind = .Panel, tab_id = 42}
	exp_root := skills_harness_export_root(context.temp_allocator)
	valid_body := "1. Run `echo check` and verify exit 0.\n2. Run `echo done` and verify output.\n\n## Error Recovery\n- If exit code is non-zero, rerun with `--verbose` and inspect stderr.\n"

	// Part A: Unarchive state/CAS/dial/lock transitions.
	add_r, _ := skill_write_apply(Skill_Write{op = "add", name = "user-sk", description = "User owned skill", body = valid_body}, fx.ui)
	if !testing.expectf(t, add_r.ok, "add failed: %s", add_r.error) do return
	not_arch, _ := skill_write_apply(Skill_Write{op = "unarchive", name = "user-sk", expected_version = 1}, fx.ui)
	testing.expect(t, !not_arch.ok && strings.contains(not_arch.error, "not archived"), not_arch.error)

	arch_r, _ := skill_write_apply(Skill_Write{op = "archive", name = "user-sk", expected_version = 1}, fx.ui)
	testing.expect(t, arch_r.ok && !os.exists(fmt.tprintf("%s/pi/user-sk/SKILL.md", exp_root)), "archived export removed")
	skills_record_first_seen("user-sk", 1700000000)

	unarch_refusals := []struct{ cmd: Skill_Write, caller: Caller, want_err: string }{
		{{op = "unarchive", name = "user-sk", expected_version = 0}, fx.ui, "expected_version"},
		{{op = "unarchive", name = "user-sk", expected_version = 1}, fx.ui, "version conflict"},
		{{op = "unarchive", name = "user-sk", expected_version = 2}, agent, "balanced mode refuses"},
	}
	for ur in unarch_refusals {
		r, _ := skill_write_apply(ur.cmd, ur.caller)
		testing.expectf(t, !r.ok && strings.contains(r.error, ur.want_err), "want %q got %q", ur.want_err, r.error)
	}

	unarch_r, _ := skill_write_apply(Skill_Write{op = "unarchive", name = "user-sk", expected_version = 2}, fx.ui)
	unarch_o, ok := cs_json_obj(t, unarch_r)
	if !ok do return
	testing.expect(t, cs_str(unarch_o, "status") == "active" && cs_int(unarch_o, "version") == 3 && os.is_file(fmt.tprintf("%s/pi/user-sk/SKILL.md", exp_root)), "unarchived & re-exported")
	recs, _ := skills_list_records(context.temp_allocator)
	saw_reset := false
	for rec in recs do if rec.meta.name == "user-sk" && rec.first_seen_ts == 0 do saw_reset = true
	testing.expect(t, saw_reset, "first_seen_ts reset to 0")
	cs_check_ledger_clean(t, "skill:user-sk", fx.ui)

	// Locked archived skill refused for agent even under Free, allowed for UI; agent-owned archived unlocked -> draft under Balanced.
	_ = cs_write_skill(fmt.tprintf("%s/skills/locked-arch", fx.ir.notes), "locked-arch", "Locked archived", "version: 2\ncreated_by: agent\nstatus: archived\nlocked: true\n", valid_body)
	_ = cs_write_skill(fmt.tprintf("%s/skills/agent-arch", fx.ir.notes), "agent-arch", "Agent archived", "version: 2\ncreated_by: agent\nstatus: archived\n", valid_body)
	skills_snapshot_reset_for_test()

	state.settings.dial_atlas_skills = .Free
	ag_lock, _ := skill_write_apply(Skill_Write{op = "unarchive", name = "locked-arch", expected_version = 2}, agent)
	testing.expect(t, !ag_lock.ok && strings.contains(ag_lock.error, "locked"), ag_lock.error)
	ui_lock, _ := skill_write_apply(Skill_Write{op = "unarchive", name = "locked-arch", expected_version = 2}, fx.ui)
	ui_lock_o, _ := cs_json_obj(t, ui_lock)
	testing.expect(t, cs_str(ui_lock_o, "status") == "active" && cs_int(ui_lock_o, "version") == 3, "UI unarchived locked")

	state.settings.dial_atlas_skills = .Balanced
	ag_ok, _ := skill_write_apply(Skill_Write{op = "unarchive", name = "agent-arch", expected_version = 2}, agent)
	ag_ok_o, _ := cs_json_obj(t, ag_ok)
	testing.expect(t, cs_str(ag_ok_o, "status") == "draft" && cs_int(ag_ok_o, "version") == 3, "agent unarchived to draft")

	// Part B: Dial-bypass prevention across all 3 paths (skill_remove, manual disk delete, draft backup restore).
	add_and_graduate :: proc(t: ^testing.T, slug, desc, body, exp_root: string, agent: Caller) -> bool {
		r, _ := skill_write_apply(Skill_Write{op = "add", name = slug, description = desc, body = body}, agent)
		if !testing.expectf(t, r.ok, "add %s failed: %s", slug, r.error) do return false
		for _ in 0 ..< SKILL_GRADUATE_MIN_USES {
			ru, _ := skill_record_use_apply(Skill_Record_Use{name = slug, trigger = "agent", harness = "pi"}, agent)
			if !testing.expectf(t, ru.ok, "record_use %s failed: %s", slug, ru.error) do return false
		}
		return testing.expectf(t, os.is_file(fmt.tprintf("%s/pi/%s/SKILL.md", exp_root, slug)), "%s graduated & exported", slug)
	}
	expect_unexported_draft :: proc(t: ^testing.T, slug, exp_root: string) -> bool {
		rs, _ := skills_list_records(context.temp_allocator)
		found_draft := false
		for rec in rs do if rec.meta.name == slug && rec.effective_status == "draft" do found_draft = true
		return testing.expectf(t, found_draft && !os.exists(fmt.tprintf("%s/pi/%s/SKILL.md", exp_root, slug)), "%s must remain unexported draft", slug)
	}

	bypass_witnesses := 0
	// Path 1: skill_remove -> agent re-add.
	if !add_and_graduate(t, "dial-bypass", "First", valid_body, exp_root, agent) do return
	r_rm, _ := skill_remove_apply(Skill_Remove{kind = "deckhand", name = "dial-bypass"}, fx.ui)
	testing.expect(t, r_rm.ok && !os.exists(fmt.tprintf("%s/pi/dial-bypass", exp_root)), "removed export")
	r_readd, _ := skill_write_apply(Skill_Write{op = "add", name = "dial-bypass", description = "Second", body = valid_body}, agent)
	if testing.expect(t, r_readd.ok) && expect_unexported_draft(t, "dial-bypass", exp_root) do bypass_witnesses += 1

	// Path 2: manual disk delete -> agent re-add.
	if !add_and_graduate(t, "manual-del", "First", valid_body, exp_root, agent) do return
	os.remove_all(fmt.tprintf("%s/skills/manual-del", fx.ir.notes))
	skills_snapshot_reset_for_test()
	r_readd2, _ := skill_write_apply(Skill_Write{op = "add", name = "manual-del", description = "Second", body = valid_body}, agent)
	if testing.expect(t, r_readd2.ok) && expect_unexported_draft(t, "manual-del", exp_root) do bypass_witnesses += 1

	// Path 3: ungraduated draft backup (no skill-stats.json) restored after graduated replacement deleted.
	r_add3, _ := skill_write_apply(Skill_Write{op = "add", name = "restore-stale-stats", description = "Draft", body = valid_body}, agent)
	if !testing.expect(t, r_add3.ok, r_add3.error) do return
	r_rm3, _ := skill_remove_apply(Skill_Remove{kind = "deckhand", name = "restore-stale-stats"}, fx.ui)
	rm3_o, ok3 := cs_json_obj(t, r_rm3)
	if !ok3 do return
	draft_bak := cs_str(rm3_o, "backup_id")
	testing.expect(t, draft_bak != "" && !os.exists(fmt.tprintf("%s/%s/skill-stats.json", adoption_backups_root(context.temp_allocator), draft_bak)), "draft backup has no stats")
	if !add_and_graduate(t, "restore-stale-stats", "Graduated", valid_body, exp_root, agent) do return
	os.remove_all(fmt.tprintf("%s/skills/restore-stale-stats", fx.ir.notes))
	skills_snapshot_reset_for_test()
	r_rest3, _ := adoption_restore_apply(Adoption_Restore{id = draft_bak}, fx.ui)
	if testing.expect(t, r_rest3.ok, r_rest3.error) && expect_unexported_draft(t, "restore-stale-stats", exp_root) do bypass_witnesses += 1

	testing.expect_value(t, bypass_witnesses, 3)
}

// ---- Test 7: Deckhand/native removal, security matrix, symlink-only non-clobber & force-overwrite locks ----

@(test)
skill_remove_deckhand_native_and_force_overwrite_matrix :: proc(t: ^testing.T) {
	fx, alloc := cs_fixture_begin(t, "cs-rm-matrix")
	context.allocator = alloc

	witnesses := struct{ dh_refusals, nat_refusals, lock_refusals, restored_ok, tamper_blocked, displaced_backed_up: int }{}

	// Part A: Deckhand skill removal, export cleanup, manifest prune, restore & tampered-asset guard.
	g_dir := cs_write_skill(fmt.tprintf("%s/skills/global-rm", fx.ir.notes), "global-rm", "Global", "version: 2\ncreated_by: user\nstatus: active\n", "\n# Global\n")
	_ = cs_write_file(fmt.tprintf("%s/scripts/run.sh", g_dir), "#!/bin/sh\necho ok\n")
	_, _, terr := skill_assets_trust_slug("global-rm")
	if !testing.expectf(t, terr == "", "trust failed: %s", terr) do return

	proj_dir := fmt.tprintf("%s/my-proj", fx.real_root)
	os.make_directory_all(proj_dir)
	canon_proj := scope_canonical_project(proj_dir, context.temp_allocator)
	p_dir := cs_write_skill(fmt.tprintf("%s/skills/proj-rm", fx.ir.notes), "proj-rm", "Project", fmt.tprintf("version: 1\ncreated_by: user\nstatus: active\nscope_projects: %s\n", canon_proj))
	_ = cs_write_skill(fmt.tprintf("%s/skills/locked-rm", fx.ir.notes), "locked-rm", "Locked", "version: 1\ncreated_by: user\nstatus: active\nlocked: true\n")

	skills_snapshot_reset_for_test()
	_, _ = skills_sync_harnesses()
	exp_root := skills_harness_export_root(context.temp_allocator)
	phash := skill_project_hash(canon_proj, context.temp_allocator)
	testing.expect(t, os.is_file(fmt.tprintf("%s/pi/global-rm/scripts/run.sh", exp_root)) && os.is_file(fmt.tprintf("%s/pi-projects/%s/proj-rm/SKILL.md", exp_root, phash)), "initial exports")

	non_local := [5]Caller{{kind = .Panel, tab_id = 7}, {kind = .Mod}, {kind = .UI, web = true}, {kind = .UI, hub = true}, {kind = .Control}}
	for bc in non_local {
		if testing.expectf(t, !run_command(Skill_Remove{kind = "deckhand", name = "global-rm"}, bc).ok, "refuse non-local %v", bc) do witnesses.dh_refusals += 1
	}
	r_lock, _ := skill_remove_apply(Skill_Remove{kind = "deckhand", name = "locked-rm"}, fx.ui)
	r_cas, _ := skill_remove_apply(Skill_Remove{kind = "deckhand", name = "global-rm", expected_version = 99}, fx.ui)
	if testing.expect(t, !r_lock.ok && strings.contains(r_lock.error, "locked"), r_lock.error) do witnesses.dh_refusals += 1
	if testing.expect(t, !r_cas.ok && strings.contains(r_cas.error, "version mismatch"), r_cas.error) do witnesses.dh_refusals += 1

	r_g, _ := skill_remove_apply(Skill_Remove{kind = "deckhand", name = "global-rm", expected_version = 2}, fx.ui)
	g_o, ok := cs_json_obj(t, r_g)
	if !ok do return
	g_bak_id := cs_str(g_o, "backup_id")
	testing.expect(t, g_bak_id != "" && cs_str(g_o, "kind") == "deckhand" && cs_bool(g_o, "archived") && !cs_bool(g_o, "was_symlink"), "remove response")
	testing.expect(t, !os.exists(g_dir) && !os.exists(fmt.tprintf("%s/pi/global-rm", exp_root)) && !cs_manifest_has("global-rm"), "dir/export/manifest cleaned")

	r_p, _ := skill_remove_apply(Skill_Remove{kind = "deckhand", name = "proj-rm", expected_version = 1}, fx.ui)
	testing.expect(t, r_p.ok && !os.exists(p_dir) && !os.exists(fmt.tprintf("%s/pi-projects/%s/proj-rm", exp_root, phash)), "proj-rm cleaned")

	al_r, _ := adoption_list_apply(Adoption_List{}, fx.ui)
	al_o, _ := cs_json_obj(t, al_r)
	saw_entry := false
	for item in cs_arr(al_o, "adoptions") {
		ao := item.(json.Object)
		if cs_str(ao, "id") == g_bak_id {
			saw_entry = cs_str(ao, "kind") == "skill_removed" && cs_str(ao, "dest_path") == "" && cs_bool(ao, "archived") && !cs_bool(ao, "restored")
		}
	}
	testing.expect(t, saw_entry, "skill_removed listed in adoption_list")

	rest_g, _ := adoption_restore_apply(Adoption_Restore{id = g_bak_id}, fx.ui)
	rest_go, _ := cs_json_obj(t, rest_g)
	if testing.expect(t, cs_bool(rest_go, "restored") && os.is_file(fmt.tprintf("%s/pi/global-rm/scripts/run.sh", exp_root)), "restored & verified asset re-exported") do witnesses.restored_ok += 1
	cs_check_ledger_clean(t, "skill:global-rm", fx.ui)

	// Tampered backup asset must NOT be auto-trusted/exported on restore.
	r_g2, _ := skill_remove_apply(Skill_Remove{kind = "deckhand", name = "global-rm"}, fx.ui)
	g2_o, _ := cs_json_obj(t, r_g2)
	g2_bak := cs_str(g2_o, "backup_id")
	_ = cs_write_file(fmt.tprintf("%s/%s/payload/global-rm/scripts/run.sh", adoption_backups_root(context.temp_allocator), g2_bak), "#!/bin/sh\necho tampered\n")
	rest_g2, _ := adoption_restore_apply(Adoption_Restore{id = g2_bak}, fx.ui)
	if testing.expect(t, rest_g2.ok && os.is_file(fmt.tprintf("%s/pi/global-rm/SKILL.md", exp_root)) && !os.exists(fmt.tprintf("%s/pi/global-rm/scripts/run.sh", exp_root)), "tampered asset blocked") {
		witnesses.tamper_blocked += 1
	}

	// Part B: Native skill removal, can_remove accuracy, symlink-only non-clobber & security matrix.
	nat_dir := cs_write_skill(fmt.tprintf("%s/.agents/skills/nat-dir", fx.fake_home), "nat-dir", "Regular native")
	pi_alias := fmt.tprintf("%s/.pi/agent/skills/nat-dir", fx.fake_home)
	cl_root := fmt.tprintf("%s/.claude/skills", fx.fake_home)
	cl_alias := fmt.tprintf("%s/nat-dir", cl_root)
	if !cs_symlink(t, nat_dir, pi_alias) || !cs_symlink(t, nat_dir, cl_alias) do return

	ext_target := cs_write_skill(fmt.tprintf("%s/external-repo/ext-link", fx.real_root), "ext-link", "External linked")
	direct_link := fmt.tprintf("%s/ext-link", cl_root)
	if !cs_symlink(t, ext_target, direct_link) do return

	cop_dir := cs_write_skill(fmt.tprintf("%s/.copilot/skills/cop-sk", fx.fake_home), "cop-sk", "Read-only copilot")
	real_cx := fmt.tprintf("%s/ext-codex-skills", fx.real_root)
	cx_sk := cs_write_skill(fmt.tprintf("%s/sym-anc-sk", real_cx), "sym-anc-sk", "Under symlinked ancestor")
	if !cs_symlink(t, real_cx, fmt.tprintf("%s/.codex/skills", fx.fake_home)) do return
	sym_anc_path := fmt.tprintf("%s/.codex/skills/sym-anc-sk", fx.fake_home)

	inv_r, _ := skills_inventory_apply(Skills_Inventory{}, fx.ui)
	inv_o, _ := cs_json_obj(t, inv_r)
	can_rm_table := [4]struct{ name: string, sym, arch, rm: bool }{
		{"nat-dir", false, true, true},
		{"ext-link", true, false, true},
		{"cop-sk", false, false, false},
		{"sym-anc-sk", false, false, false},
	}
	for row in can_rm_table {
		no, found := cs_find_by_name(cs_arr(inv_o, "native_skills"), row.name)
		testing.expectf(t, found && cs_bool(no, "is_symlink") == row.sym && cs_bool(no, "can_archive") == row.arch && cs_bool(no, "can_remove") == row.rm, "can_remove row %s", row.name)
	}

	rm_nat, _ := skill_remove_apply(Skill_Remove{kind = "native", source_path = nat_dir, cleanup_symlinks = true}, fx.ui)
	rm_nat_o, _ := cs_json_obj(t, rm_nat)
	nat_bak := cs_str(rm_nat_o, "backup_id")
	testing.expect(t, nat_bak != "" && !cs_bool(rm_nat_o, "was_symlink") && !os.exists(nat_dir) && !memory_is_symlink_path(pi_alias) && !memory_is_symlink_path(cl_alias), "native + aliases removed")
	rest_nat, _ := adoption_restore_apply(Adoption_Restore{id = nat_bak}, fx.ui)
	rest_nat_o, _ := cs_json_obj(t, rest_nat)
	if testing.expect(t, cs_bool(rest_nat_o, "restored") && cs_int(rest_nat_o, "restored_symlinks") == 2 && os.is_file(fmt.tprintf("%s/SKILL.md", nat_dir)) && memory_is_symlink_path(pi_alias) && memory_is_symlink_path(cl_alias), "native + 2 aliases restored") {
		witnesses.restored_ok += 1
	}

	// Direct symlink removal & symlink-only non-clobber guard.
	rm_link, _ := skill_remove_apply(Skill_Remove{kind = "native", source_path = direct_link}, fx.ui)
	rm_link_o, _ := cs_json_obj(t, rm_link)
	link_bak := cs_str(rm_link_o, "backup_id")
	testing.expect(t, link_bak != "" && cs_bool(rm_link_o, "was_symlink") && !memory_is_symlink_path(direct_link) && os.is_file(fmt.tprintf("%s/SKILL.md", ext_target)), "symlink unlinked, target intact")
	os.make_directory_all(direct_link)
	rc1, _ := adoption_restore_apply(Adoption_Restore{id = link_bak, force_overwrite = false}, fx.ui)
	rc2, _ := adoption_restore_apply(Adoption_Restore{id = link_bak, force_overwrite = true}, fx.ui)
	testing.expect(t, !rc1.ok && strings.contains(rc1.error, "already exists") && !rc2.ok && strings.contains(rc2.error, "non-symlink"), "symlink-only non-clobber")
	os.remove_all(direct_link)
	rest_link, _ := adoption_restore_apply(Adoption_Restore{id = link_bak}, fx.ui)
	rest_link_o, _ := cs_json_obj(t, rest_link)
	if testing.expect(t, cs_bool(rest_link_o, "restored") && cs_int(rest_link_o, "restored_symlinks") == 1 && memory_is_symlink_path(direct_link), "symlink recreated") do witnesses.restored_ok += 1

	// Native removal security refusal table.
	agy_prof := fmt.tprintf("%s/antigravity/profiles/default/skills/bad-prof", strings.trim_right(data_dir(context.temp_allocator), "/"))
	os.make_directory_all(agy_prof)
	arb_dir := fmt.tprintf("%s/not-a-skill", cl_root)
	_ = cs_write_file(fmt.tprintf("%s/notes.txt", arb_dir), "keep me\n")
	dh_owned := cs_write_skill(fmt.tprintf("%s/skills/owned-dh", fx.ir.notes), "owned-dh", "DH owned", "version: 1\ncreated_by: user\nstatus: active\n")

	nat_sec_cases := []struct{ path, want_err, must_exist: string }{
		{cop_dir, "", cop_dir},
		{agy_prof, "antigravity profile", agy_prof},
		{sym_anc_path, "", cx_sk},
		{arb_dir, "", fmt.tprintf("%s/notes.txt", arb_dir)},
		{dh_owned, "kind=deckhand", dh_owned},
	}
	for nsc in nat_sec_cases {
		r, _ := skill_remove_apply(Skill_Remove{kind = "native", source_path = nsc.path}, fx.ui)
		if testing.expectf(t, !r.ok && (nsc.want_err == "" || strings.contains(r.error, nsc.want_err)) && os.exists(nsc.must_exist), "native refusal %s: %s", nsc.path, r.error) {
			witnesses.nat_refusals += 1
		}
	}
	// Symlinked ancestor pointing inside another writable root still hits symlinked parent check.
	_ = os.remove(fmt.tprintf("%s/.codex/skills", fx.fake_home))
	if !cs_symlink(t, fmt.tprintf("%s/.agents/skills", fx.fake_home), fmt.tprintf("%s/.codex/skills", fx.fake_home)) do return
	r_anc2, _ := skill_remove_apply(Skill_Remove{kind = "native", source_path = fmt.tprintf("%s/.codex/skills/nat-dir", fx.fake_home)}, fx.ui)
	if testing.expect(t, !r_anc2.ok && strings.contains(r_anc2.error, "symlinked parent"), r_anc2.error) do witnesses.nat_refusals += 1
	for bc in non_local[:4] {
		if testing.expectf(t, !run_command(Skill_Remove{kind = "native", source_path = nat_dir}, bc).ok, "native non-local %v", bc) do witnesses.nat_refusals += 1
	}

	// Part C: Force-overwrite restore lock & reversible displacement matrix (locked, unclosed corrupt, UTF-8 BOM, unlocked).
	ov_dir := cs_write_skill(fmt.tprintf("%s/skills/ov-sk", fx.ir.notes), "ov-sk", "Original V1", "version: 1\ncreated_by: user\nstatus: active\n", "\nOriginal V1 body\n")
	skills_snapshot_reset_for_test()
	ru, _ := skill_record_use_apply(Skill_Record_Use{name = "ov-sk", trigger = "user", harness = "pi"}, fx.ui)
	if !testing.expect(t, ru.ok, ru.error) do return
	r_rm1, _ := skill_remove_apply(Skill_Remove{kind = "deckhand", name = "ov-sk"}, fx.ui)
	rm1_o, _ := cs_json_obj(t, r_rm1)
	bak1 := cs_str(rm1_o, "backup_id")

	lock_variants := []struct{ label, raw: string, expect_fm_ok: bool }{
		{"normal_locked", "---\nname: ov-sk\ndescription: Locked\nversion: 1\ncreated_by: user\nstatus: active\nlocked: true\n---\n\nLocked body\n", true},
		{"unclosed_locked", "---\nname: ov-sk\nlocked: true\n\nUnclosed locked body\n", false},
		{"bom_locked", "\xef\xbb\xbf---\nname: ov-sk\nlocked: true\n---\n\nBOM locked body\n", true},
	}
	ov_md_path := fmt.tprintf("%s/SKILL.md", ov_dir)
	for lv in lock_variants {
		lm, _, fm_ok, _ := skill_parse_frontmatter(lv.raw, context.temp_allocator)
		testing.expectf(t, fm_ok == lv.expect_fm_ok && (!fm_ok || lm.locked), "parse %s", lv.label)
		_ = cs_write_file(ov_md_path, lv.raw)
		skills_snapshot_reset_for_test()
		r_rm_l, _ := skill_remove_apply(Skill_Remove{kind = "deckhand", name = "ov-sk"}, fx.ui)
		r_ov_l, _ := adoption_restore_apply(Adoption_Restore{id = bak1, force_overwrite = true}, fx.ui)
		still_b, read_err := os.read_entire_file(ov_md_path, context.temp_allocator)
		if testing.expectf(t, !r_rm_l.ok && strings.contains(r_rm_l.error, "locked") && !r_ov_l.ok && strings.contains(r_ov_l.error, "locked") && read_err == nil && string(still_b) == lv.raw, "lock variant %s", lv.label) {
			witnesses.lock_refusals += 1
		}
	}

	// Unlocked occupant ("Displaced V2") backed up reversibly while Original V1 & usage_count=1 restore cleanly.
	_ = cs_write_skill(ov_dir, "ov-sk", "Displaced V2", "version: 2\ncreated_by: user\nstatus: active\nlocked: false\n", "\nDisplaced V2 body\n")
	skills_snapshot_reset_for_test()
	r_ov_ok, _ := adoption_restore_apply(Adoption_Restore{id = bak1, force_overwrite = true}, fx.ui)
	testing.expect(t, r_ov_ok.ok, r_ov_ok.error)
	rest_b, _ := os.read_entire_file(fmt.tprintf("%s/SKILL.md", ov_dir), context.temp_allocator)
	testing.expect(t, strings.contains(string(rest_b), "Original V1 body"), "original V1 restored")
	recs, _ := skills_list_records(context.temp_allocator)
	restored_uses := 0
	for rec in recs do if rec.meta.name == "ov-sk" do restored_uses = rec.meta.usage_count
	testing.expect_value(t, restored_uses, 1)

	al2, _ := adoption_list_apply(Adoption_List{}, fx.ui)
	al2_o, _ := cs_json_obj(t, al2)
	for item in cs_arr(al2_o, "adoptions") {
		ao := item.(json.Object)
		aid := cs_str(ao, "id")
		if aid != bak1 && cs_str(ao, "kind") == "skill_removed" && !cs_bool(ao, "restored") {
			if db, err := os.read_entire_file(fmt.tprintf("%s/%s/payload/ov-sk/SKILL.md", adoption_backups_root(context.temp_allocator), aid), context.temp_allocator); err == nil && strings.contains(string(db), "Displaced V2 body") {
				witnesses.displaced_backed_up += 1
			}
		}
	}
	cs_check_ledger_clean(t, "skill:ov-sk", fx.ui)

	testing.expect_value(t, witnesses.dh_refusals, len(non_local) + 2)
	testing.expect_value(t, witnesses.nat_refusals, len(nat_sec_cases) + 1 + 4)
	testing.expect_value(t, witnesses.lock_refusals, len(lock_variants))
	testing.expect_value(t, witnesses.restored_ok, 3)
	testing.expect_value(t, witnesses.tamper_blocked, 1)
	testing.expect_value(t, witnesses.displaced_backed_up, 1)
}
