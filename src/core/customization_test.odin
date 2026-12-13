package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:mem"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core:unicode/utf8"
import jg "../jsonguard"

// ---- Shared cross-file test environment contract (preserved for dependent suites) ----

@(private = "package")
IR_Env :: struct {
	using home: Tk_Atlas_Home,
	proj_dir:   string,
	old:        ^IR_Saved,
}

@(private = "file")
IR_Saved :: struct {
	state:    State,
	home:     string,
	cooldown: type_of(memory_sync_cooldown),
	data:     string,
	had_data: bool,
	ended:    bool,
	alloc:    runtime.Allocator,
}

@(private = "package")
ir_env_begin :: proc(t: ^testing.T, label: string) -> IR_Env {
	e := IR_Env{home = tk_atlas_dirs(t, fmt.tprintf("deckhand-ir-%s", label))}
	e.proj_dir = fmt.tprintf("%s/proj", e.root)
	for d in ([]string{e.notes, e.data_root, e.proj_dir}) do os.make_directory_all(d)

	// Other suites need the original globals immediately after ir_env_end, before
	// their own defers finish. Also restore on a fatal test that skips those defers.
	heap := runtime.heap_allocator()
	e.old = new_clone(IR_Saved{
		state    = state,
		home     = home_root,
		cooldown = memory_sync_cooldown,
		alloc    = context.allocator,
	}, heap)
	e.old.data, e.old.had_data = os.lookup_env("DECKHAND_DATA_DIR", heap)
	testing.cleanup(t, proc(p: rawptr) {
		context.allocator = runtime.heap_allocator()
		old := (^IR_Saved)(p)
		ir_env_restore(old)
		free(old, runtime.heap_allocator())
	}, e.old)
	os.set_env("DECKHAND_DATA_DIR", e.data_root)
	home_root = e.data_root
	tk_atlas_memory(e.home)
	state.settings.dial_atlas_memory = .Balanced
	state.projects = make([dynamic]Project, 0, 2, heap)
	append(&state.projects, Project{id = 42, name = "demo", cwd = e.proj_dir})
	return e
}

@(private = "package")
ir_env_end :: proc(e: ^IR_Env) {
	ir_env_restore(e.old)
}

@(private = "file")
ir_env_restore :: proc(old: ^IR_Saved) {
	if old.ended do return
	old.ended = true
	prev_alloc := context.allocator
	defer context.allocator = prev_alloc

	notice_alloc := state.notices.items.allocator
	if notice_alloc.procedure == nil do notice_alloc = old.alloc
	context.allocator = notice_alloc
	for &n in state.notices.items do notice_free(&n)
	delete(state.notices.items)

	context.allocator = runtime.heap_allocator()
	delete(state.projects)
	memory_sync_reset()
	ledger_reset()
	home_root = old.home
	memory_sync_cooldown = old.cooldown
	state = old.state
	if old.had_data do os.set_env("DECKHAND_DATA_DIR", old.data)
	else do os.unset_env("DECKHAND_DATA_DIR")
	delete(old.data, runtime.heap_allocator())
}

@(private = "file")
cust_parse_data :: proc(t: ^testing.T, r: Result) -> json.Object {
	testing.expectf(t, r.ok, "expected ok result, got err=%q", r.error)
	val, err := jg.parse_string(r.data, allocator = context.temp_allocator)
	testing.expectf(t, err == nil, "invalid JSON data: %v (%s)", err, r.data)
	o, ok := val.(json.Object)
	testing.expect(t, ok, "expected JSON object data")
	return o
}

@(private = "file")
cust_str :: proc(o: json.Object, key: string) -> string {
	if s, ok := o[key].(json.String); ok do return s
	return ""
}

@(private = "file")
cust_bool :: proc(o: json.Object, key: string) -> bool {
	if b, ok := o[key].(json.Boolean); ok do return b
	return false
}

@(private = "file")
cust_int :: proc(o: json.Object, key: string) -> int {
	if v, ok := o[key].(json.Integer); ok do return int(v)
	if v, ok := o[key].(json.Float); ok do return int(v)
	return 0
}

@(test)
customization_override_modes_and_codex_support :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)

	env := ir_env_begin(t, "cust-override-modes")
	defer ir_env_end(&env)

	idir := fmt.tprintf("%s/instructions", env.notes)
	os.make_directory_all(idir)
	_ = os.write_entire_file(fmt.tprintf("%s/AGENTS.md", idir), transmute([]u8)string("- Global rule from AGENTS.md.\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/pi.md", idir), transmute([]u8)string("- Pi-specific rule.\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/CLAUDE.md", idir), transmute([]u8)string("- Claude-specific rule.\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/codex.md", idir), transmute([]u8)string("- Codex-specific rule.\n"))

	// 1. Backward-compat default: without overrides.json, non-empty <H>.md defaults to "append".
	testing.expect_value(t, instruction_override_mode("pi"), Instruction_Override_Mode.Append)
	testing.expect_value(t, instruction_override_mode("claude"), Instruction_Override_Mode.Append)
	testing.expect_value(t, instruction_override_mode("codex"), Instruction_Override_Mode.Append)

	_, cx_fmt, _ := rule_load_managed_instructions("codex")
	testing.expect(t, strings.contains(cx_fmt, "Global rule from AGENTS.md."), cx_fmt)
	testing.expect(t, strings.contains(cx_fmt, "## codex.md\n- Codex-specific rule."), cx_fmt)

	// 2. Explicit modes via overrides.json: pi=inherit, claude=replace, codex=append.
	_ = os.write_entire_file(fmt.tprintf("%s/overrides.json", idir), transmute([]u8)string(`{"pi":"inherit","claude":"replace","codex":"append"}`))
	testing.expect_value(t, instruction_override_mode("pi"), Instruction_Override_Mode.Inherit)
	testing.expect_value(t, instruction_override_mode("claude"), Instruction_Override_Mode.Replace)
	testing.expect_value(t, instruction_override_mode("codex"), Instruction_Override_Mode.Append)

	_, pi_fmt, _ := rule_load_managed_instructions("pi")
	testing.expect(t, strings.contains(pi_fmt, "Global rule from AGENTS.md."), pi_fmt)
	testing.expect(t, !strings.contains(pi_fmt, "Pi-specific rule."), "inherit mode must exclude pi.md")

	_, cl_fmt, _ := rule_load_managed_instructions("claude")
	testing.expect(t, !strings.contains(cl_fmt, "Global rule from AGENTS.md."), "replace mode must exclude AGENTS.md")
	testing.expect(t, strings.contains(cl_fmt, "## CLAUDE.md\n- Claude-specific rule."), cl_fmt)

	_, cx_fmt2, _ := rule_load_managed_instructions("codex")
	testing.expect(t, strings.contains(cx_fmt2, "Global rule from AGENTS.md."), cx_fmt2)
	testing.expect(t, strings.contains(cx_fmt2, "## codex.md\n- Codex-specific rule."), cx_fmt2)

	// 3. Empty/missing override file without overrides.json defaults to "inherit".
	_ = os.remove(fmt.tprintf("%s/overrides.json", idir))
	_ = os.remove(fmt.tprintf("%s/codex.md", idir))
	testing.expect_value(t, instruction_override_mode("codex"), Instruction_Override_Mode.Inherit)
}

@(test)
customization_decoupled_from_atlas_learning :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)

	env := ir_env_begin(t, "cust-decoupled")
	defer ir_env_end(&env)

	idir := fmt.tprintf("%s/instructions", env.notes)
	os.make_directory_all(idir)
	_ = os.write_entire_file(fmt.tprintf("%s/AGENTS.md", idir), transmute([]u8)string("- Always use git worktrees.\n"))

	mem_dir := fmt.tprintf("%s/memory", env.notes)
	os.make_directory_all(mem_dir)
	_ = os.write_entire_file(fmt.tprintf("%s/USER.md", mem_dir), transmute([]u8)string("- [kind:preference v:1 src:user] Prefers concise diffs <!-- ^mem_11223344 -->\n"))

	ctl := Caller{kind = .Control}

	// Case A: atlas_learns = false
	state.settings.atlas_learns = false
	state.settings.learning_paused = false
	testing.expect(t, memory_loaded_has_instructions(ctl), "instructions_available must be true when atlas_learns=false")
	testing.expect(t, memory_loaded_has_context(ctl), "memory_loaded_has_context must be true when managed instructions exist even if atlas_learns=false")

	r_off := run_command(Memory_Loaded{harness = "claude"}, ctl)
	d_off := cust_parse_data(t, r_off)
	testing.expect_value(t, cust_bool(d_off, "enabled"), false)
	testing.expect_value(t, cust_bool(d_off, "instructions_available"), true)
	testing.expect_value(t, cust_str(d_off, "context"), "")
	testing.expect(t, strings.contains(cust_str(d_off, "instructions_context"), "Always use git worktrees."), "instructions delivered when atlas_learns=false")

	// Case B: atlas_learns = true, learning_paused = true
	state.settings.atlas_learns = true
	state.settings.learning_paused = true
	r_paused := run_command(Memory_Loaded{harness = "codex"}, ctl)
	d_paused := cust_parse_data(t, r_paused)
	testing.expect_value(t, cust_bool(d_paused, "enabled"), false)
	testing.expect_value(t, cust_bool(d_paused, "instructions_available"), true)
	testing.expect_value(t, cust_str(d_paused, "context"), "")
	testing.expect(t, strings.contains(cust_str(d_paused, "instructions_context"), "Always use git worktrees."), "instructions delivered when learning_paused=true")

	// Case C: atlas_learns = true, learning_paused = false delivers BOTH USER.md and instructions
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	r_on := run_command(Memory_Loaded{harness = "claude"}, ctl)
	d_on := cust_parse_data(t, r_on)
	testing.expect_value(t, cust_bool(d_on, "enabled"), true)
	testing.expect(t, strings.contains(cust_str(d_on, "context"), "Prefers concise diffs"), "USER.md delivered when enabled=true")
	testing.expect(t, strings.contains(cust_str(d_on, "instructions_context"), "Always use git worktrees."), "instructions delivered alongside USER.md when enabled=true")

	// Case D: claude_rows_session exposes both memory_available and instructions_available even when atlas_learns=false,
	// and detects harness-specific replace-mode CLAUDE.md when AGENTS.md is absent and caller.tab_id == 0.
	state.settings.atlas_learns = false
	state.settings.learning_paused = false
	ct := Claude_Tab{harness = .Claude}
	sess_json := claude_rows_session(&ct, Claude_Session_Report{session_id = "sess-decoupled", source = "startup"}, ctl)
	testing.expect(t, strings.contains(sess_json, `"memory_available":true`), sess_json)
	testing.expect(t, strings.contains(sess_json, `"instructions_available":true`), sess_json)

	_ = os.remove(fmt.tprintf("%s/AGENTS.md", idir))
	_ = os.write_entire_file(fmt.tprintf("%s/CLAUDE.md", idir), transmute([]u8)string("- Claude replace-only rule.\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/overrides.json", idir), transmute([]u8)string(`{"claude":"replace"}`))
	sess_rep_json := claude_rows_session(&ct, Claude_Session_Report{session_id = "sess-replace-only", source = "startup"}, ctl)
	testing.expect(t, strings.contains(sess_rep_json, `"instructions_available":true`), "claude_rows_session passes ct.harness so replace-only CLAUDE.md is detected without tab_id")
}

@(test)
customization_ledger_weekly_stats_excludes_user :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)

	env := ir_env_begin(t, "cust-ledger-user")
	defer ir_env_end(&env)

	ui := Caller{kind = .UI}
	// User edits instructions via Instructions_Set (records who="user" under rule:global/AGENTS.md) and undoes it.
	r1 := run_command(Instructions_Set{target = "global", text = string("- User rule 1\n")}, ui)
	d1 := cust_parse_data(t, r1)
	cid1 := u64(cust_int(d1, "change_id"))
	testing.expect(t, cid1 > 0, "Instructions_Set records a ledger change_id")

	r2 := run_command(Instructions_Set{target = "global", text = string("- User rule 2\n")}, ui)
	d2 := cust_parse_data(t, r2)
	cid2 := u64(cust_int(d2, "change_id"))
	testing.expect(t, cid2 > cid1, "second Instructions_Set records a new ledger change_id")

	// Undo user change via ledger_undo.
	r_undo := run_command(Ledger_Undo{change_id = cid2}, ui)
	testing.expect(t, r_undo.ok, r_undo.error)

	now := time.now()._nsec / 1_000_000_000
	stats := ledger_weekly_kind_stats(now - 3600)
	testing.expect_value(t, stats[.Prompt].total, 0)
	testing.expect_value(t, stats[.Prompt].reverted, 0)
}

@(test)
customization_set_cas_no_line_cap_and_permissions :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)

	env := ir_env_begin(t, "cust-set-cas")
	defer ir_env_end(&env)

	ui := Caller{kind = .UI}
	ctl := Caller{kind = .Control}

	// a remote hub passes the gate (who else may not: tests/authority/matrix.golden) and is refused here
	hub := Caller{kind = .UI, hub = true}
	testing.expect(t, !run_command(Instructions_Set{target = "global", text = string("nope\n")}, hub).ok, "hub caller must be refused for Instructions_Set")
	// Local agent (.Panel / .Control) may read Instructions_Get / Adoption_List, and under
	// Balanced/Strict queues a customization Inbox proposal rather than writing directly.
	panel := Caller{kind = .Panel, tab_id = 7}
	testing.expect(t, run_command(Instructions_Get{}, panel).ok, "local panel tab may read Instructions_Get")
	testing.expect(t, run_command(Adoption_List{}, panel).ok, "local panel tab may read Adoption_List")
	r_ctl_q := run_command(Instructions_Set{target = "global", text = string("queued\n")}, ctl)
	testing.expect(t, r_ctl_q.ok, "local control caller should queue proposal under default Strict/Balanced dial")
	d_ctl_q := cust_parse_data(t, r_ctl_q)
	testing.expect(t, cust_bool(d_ctl_q, "queued"), "local control Instructions_Set must queue under default dial")

	// User can write >150 lines without hitting Atlas's RULE_GLOBAL_LINE_CAP.
	big := strings.builder_make(context.temp_allocator)
	for i in 0 ..< 180 {
		fmt.sbprintf(&big, "- User line %03d\n", i)
	}
	r_ok := run_command(Instructions_Set{target = "global", text = strings.to_string(big)}, ui)
	d_ok := cust_parse_data(t, r_ok)
	h1 := cust_str(d_ok, "hash")
	testing.expect(t, h1 != "", "hash returned")

	// CAS mismatch refused.
	r_cas_bad := run_command(Instructions_Set{target = "global", text = string("new\n"), expected_hash = "deadbeef"}, ui)
	testing.expect(t, !r_cas_bad.ok, "stale expected_hash must fail")

	// CAS match succeeds and updates overrides.json mode on harness target.
	r_cas_ok := run_command(Instructions_Set{target = "global", text = string("- Concise global.\n"), expected_hash = h1}, ui)
	testing.expect(t, r_cas_ok.ok, r_cas_ok.error)

	r_mode := run_command(Instructions_Set{target = "codex", mode = "replace", text = string("- Codex only.\n")}, ui)
	d_mode := cust_parse_data(t, r_mode)
	testing.expect_value(t, cust_str(d_mode, "mode"), "replace")
	testing.expect_value(t, cust_str(d_mode, "file"), "codex.md")
	testing.expect_value(t, instruction_override_mode("codex"), Instruction_Override_Mode.Replace)

	// Email round-trip: Instructions_Get returns raw text/bytes/hash for local editing without clobbering emails,
	// while Memory_Loaded (LLM delivery) still redacts emails.
	email_doc := "- Contact dev@example.com for deploy questions.\n"
	r_em := run_command(Instructions_Set{target = "global", text = email_doc}, ui)
	testing.expect(t, r_em.ok, r_em.error)
	r_em_pi := run_command(Instructions_Set{target = "pi", mode = "append", text = string("- Pi owner: pi-dev@example.com\n")}, ui)
	testing.expect(t, r_em_pi.ok, r_em_pi.error)

	r_get := run_command(Instructions_Get{}, ui)
	d_get := cust_parse_data(t, r_get)
	g_obj, _ := d_get["global"].(json.Object)
	testing.expect_value(t, cust_str(g_obj, "text"), email_doc)
	testing.expect_value(t, cust_int(g_obj, "bytes"), len(email_doc))
	g_hash := cust_str(g_obj, "hash")
	h_obj, _ := d_get["harnesses"].(json.Object)
	pi_obj, _ := h_obj["pi"].(json.Object)
	testing.expect_value(t, cust_str(pi_obj, "override_text"), "- Pi owner: pi-dev@example.com\n")
	// Round-trip save back with CAS hash preserves email intact.
	r_rt := run_command(Instructions_Set{target = "global", text = cust_str(g_obj, "text"), expected_hash = g_hash}, ui)
	testing.expect(t, r_rt.ok, r_rt.error)
	// Memory_Loaded still redacts emails for LLM delivery.
	r_ml := run_command(Memory_Loaded{harness = "pi"}, ctl)
	d_ml := cust_parse_data(t, r_ml)
	testing.expect(t, !strings.contains(cust_str(d_ml, "instructions_context"), "dev@example.com"), "Memory_Loaded must still redact emails")
	testing.expect(t, strings.contains(cust_str(d_ml, "instructions_context"), "[REDACTED EMAIL]"), "Memory_Loaded redacts email marker")
}

@(test)
customization_symlink_ancestor_adopt_restore_and_security :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)

	env := ir_env_begin(t, "cust-adopt-restore")
	defer ir_env_end(&env)

	fake_home := fmt.tprintf("%s/fakehome", env.root)
	os.make_directory_all(fake_home)
	prev_home := customization_home_override
	customization_home_override = fake_home
	defer { customization_home_override = prev_home }

	ui := Caller{kind = .UI}

	// 1. Setup real native files + symlinked parent dir (dotfiles) + agy ~/.gemini + forbidden agy profile.
	claude_dir := fmt.tprintf("%s/.claude", fake_home)
	os.make_directory_all(claude_dir)
	// Mark the config directory before its first cached credential check.
	cred_path := fmt.tprintf("%s/.credentials.json", claude_dir)
	testing.expect(t, tk_write(cred_path, "{}"))
	claude_md := fmt.tprintf("%s/CLAUDE.md", claude_dir)
	_ = os.write_entire_file(claude_md, transmute([]u8)string("- Native Claude rule.\n"))

	dotfiles_pi := fmt.tprintf("%s/dotfiles/pi_agent", fake_home)
	os.make_directory_all(dotfiles_pi)
	_ = os.write_entire_file(fmt.tprintf("%s/AGENTS.md", dotfiles_pi), transmute([]u8)string("- Dotfiles pi rule.\n"))
	os.make_directory_all(fmt.tprintf("%s/.pi", fake_home))
	pi_link := fmt.tprintf("%s/.pi/agent", fake_home)
	_ = posix.symlink(strings.clone_to_cstring(dotfiles_pi, context.temp_allocator), strings.clone_to_cstring(pi_link, context.temp_allocator))
	pi_md := fmt.tprintf("%s/AGENTS.md", pi_link)

	gemini_dir := fmt.tprintf("%s/.gemini", fake_home)
	os.make_directory_all(gemini_dir)
	gemini_md := fmt.tprintf("%s/GEMINI.md", gemini_dir)
	_ = os.write_entire_file(gemini_md, transmute([]u8)string("- Native Gemini rule.\n"))

	agy_prof_dir := fmt.tprintf("%s/antigravity/profiles/default", env.data_root)
	os.make_directory_all(agy_prof_dir)
	agy_prof_md := fmt.tprintf("%s/AGENTS.md", agy_prof_dir)
	_ = os.write_entire_file(agy_prof_md, transmute([]u8)string("- Secret profile file.\n"))

	// 2. Full ancestor symlink check detects symlinked parent dir (~/.pi/agent -> dotfiles/pi_agent).
	testing.expect(t, !path_has_symlink_ancestor(claude_md, stop_at_home = true), "regular path under HOME has no symlink ancestor")
	testing.expect(t, path_has_symlink_ancestor(pi_md, stop_at_home = true), "file under symlinked parent dir MUST be detected")

	// 3. Instructions_Get discovers native files including agy ~/.gemini/GEMINI.md, never agy profiles.
	r_get := run_command(Instructions_Get{}, ui)
	d_get := cust_parse_data(t, r_get)
	testing.expect(t, !strings.contains(r_get.data, "antigravity/profiles"), "Instructions_Get must never read antigravity/profiles")
	hs_obj, _ := d_get["harnesses"].(json.Object)
	agy_h_obj, _ := hs_obj["agy"].(json.Object)
	agy_h_files, _ := agy_h_obj["native_files"].(json.Array)
	testing.expect(t, len(agy_h_files) == 1, "discovered ~/.gemini/GEMINI.md under harnesses.agy")
	agy_obj, _ := d_get["agy"].(json.Object)
	testing.expect_value(t, cust_bool(agy_obj, "read_only"), false)
	agy_files, _ := agy_obj["native_files"].(json.Array)
	testing.expect(t, len(agy_files) == 1, "discovered ~/.gemini/GEMINI.md")

	// 4. Dry-run & execute Instructions_Adopt with archive_source=true & mode=replace on regular ~/.claude/CLAUDE.md.
	r_dry := run_command(Instructions_Adopt{source_path = claude_md, target = "claude", mode = "replace", archive_source = true}, ui)
	d_dry := cust_parse_data(t, r_dry)
	testing.expect_value(t, cust_bool(d_dry, "dry_run"), true)
	testing.expect_value(t, cust_bool(d_dry, "has_symlink_ancestor"), false)
	testing.expect_value(t, cust_bool(d_dry, "can_archive"), true)
	digest := cust_str(d_dry, "digest")
	testing.expect(t, digest != "", "dry-run returns digest")

	// Stale expected_digest must fail.
	r_bad_dig := run_command(Instructions_Adopt{source_path = claude_md, target = "claude", mode = "replace", expected_digest = "deadbeef"}, ui)
	testing.expect(t, !r_bad_dig.ok, "expected_digest mismatch must fail")

	r_exec := run_command(Instructions_Adopt{
		source_path     = claude_md,
		target          = "claude",
		mode            = "replace",
		archive_source  = true,
		expected_digest = digest,
	}, ui)
	d_exec := cust_parse_data(t, r_exec)
	testing.expect_value(t, cust_bool(d_exec, "dry_run"), false)
	testing.expect_value(t, cust_bool(d_exec, "archived"), true)
	adopt_id := cust_str(d_exec, "adopt_id")
	testing.expect(t, adopt_id != "", "adopt_id returned")
	testing.expect(t, !os.exists(claude_md), "archived native source was moved aside")
	testing.expect_value(t, instruction_override_mode("claude"), Instruction_Override_Mode.Replace)

	// 5. Symlinked parent dir: dry-run reports can_archive=false; execute with archive_source=true REFUSED,
	//    but copy-only adoption (archive_source=false) SUCCEEDS and leaves original symlink intact.
	r_sym_dry := run_command(Instructions_Adopt{source_path = pi_md, target = "pi", archive_source = true}, ui)
	d_sym_dry := cust_parse_data(t, r_sym_dry)
	testing.expect_value(t, cust_bool(d_sym_dry, "has_symlink_ancestor"), true)
	testing.expect_value(t, cust_bool(d_sym_dry, "can_archive"), false)
	r_sym_arch := run_command(Instructions_Adopt{
		source_path     = pi_md,
		target          = "pi",
		archive_source  = true,
		expected_digest = cust_str(d_sym_dry, "digest"),
	}, ui)
	testing.expect(t, !r_sym_arch.ok, "archiving a file under a symlinked parent dir must be refused")
	r_sym_copy := run_command(Instructions_Adopt{
		source_path     = pi_md,
		target          = "pi",
		archive_source  = false,
		expected_digest = cust_str(d_sym_dry, "digest"),
	}, ui)
	testing.expect(t, r_sym_copy.ok, "copy-only adoption of symlinked file must succeed")
	testing.expect(t, os.exists(pi_md), "copy-only adoption leaves original file untouched")

	// 6. Credential path, antigravity/profiles path, and Deckhand-owned notes/data paths refused.
	r_cred := run_command(Instructions_Adopt{source_path = cred_path, target = "global"}, ui)
	testing.expect(t, !r_cred.ok, "credential path must be refused")
	r_agy_prof := run_command(Instructions_Adopt{source_path = agy_prof_md, target = "global"}, ui)
	testing.expect(t, !r_agy_prof.ok, "antigravity/profiles path must be refused")
	r_own_notes := run_command(Instructions_Adopt{source_path = fmt.tprintf("%s/instructions/CLAUDE.md", env.notes), target = "global"}, ui)
	testing.expect(t, !r_own_notes.ok, "adopting from Deckhand's own notes_root must be refused")
	r_own_data := run_command(Instructions_Adopt{source_path = fmt.tprintf("%s/adoption-backups/%s/manifest.json", env.data_root, adopt_id), target = "global"}, ui)
	testing.expect(t, !r_own_data.ok, "adopting from Deckhand's own data_dir must be refused")

	// 7. Adoption_List lists our archived adoption.
	r_list := run_command(Adoption_List{}, ui)
	d_list := cust_parse_data(t, r_list)
	adopts, _ := d_list["adoptions"].(json.Array)
	testing.expect(t, len(adopts) == 1, "Adoption_List returns 1 manifest")

	// 8. Non-clobber guard on Adoption_Restore: if a new file exists at source_path, refuse without force_overwrite.
	_ = os.write_entire_file(claude_md, transmute([]u8)string("- Newly recreated native file.\n"))
	r_clobber := run_command(Adoption_Restore{id = adopt_id}, ui)
	testing.expect(t, !r_clobber.ok, "Adoption_Restore must refuse to clobber newly created file at source_path")

	// A failed ledger drop must put the displaced file back under its
	// allowed native name and retain both copies for a subsequent retry.
	restore := Adoption_Restore{id = adopt_id, remove_deckhand_copy = true, force_overwrite = true}
	ledger_write_fail_hook = proc() -> bool {return true}
	failed := run_command(restore, ui)
	ledger_write_fail_hook = nil
	testing.expect(t, !failed.ok && strings.contains(failed.error, "injected write failure"), failed.error)
	recreated, recreate_err := os.read_entire_file(claude_md, context.temp_allocator)
	testing.expect(t, recreate_err == nil && string(recreated) == "- Newly recreated native file.\n")
	testing.expect(t, os.exists(fmt.tprintf("%s/instructions/CLAUDE.md", env.notes)))
	testing.expect_value(t, instruction_override_mode("claude"), Instruction_Override_Mode.Replace)

	// With force_overwrite=true and remove_deckhand_copy=true, restore succeeds, removes Deckhand copy,
	// resets claude mode from replace -> inherit, and keeps ledger_check clean (0 out_of_band).
	r_restore := run_command(restore, ui)
	d_restore := cust_parse_data(t, r_restore)
	testing.expect_value(t, cust_bool(d_restore, "restored"), true)
	testing.expect_value(t, cust_bool(d_restore, "removed_deckhand_copy"), true)
	restored_bytes, read_err := os.read_entire_file(claude_md, context.temp_allocator)
	testing.expect(t, read_err == nil && string(restored_bytes) == "- Native Claude rule.\n", "original native content restored")
	testing.expect(t, !os.exists(fmt.tprintf("%s/instructions/CLAUDE.md", env.notes)), "Deckhand copy removed when remove_deckhand_copy=true")
	testing.expect_value(t, instruction_override_mode("claude"), Instruction_Override_Mode.Inherit)

	r_lchk := run_command(Ledger_Check{}, ui)
	d_lchk := cust_parse_data(t, r_lchk)
	testing.expect_value(t, cust_bool(d_lchk, "ok"), true)
	oob_arr, _ := d_lchk["out_of_band"].(json.Array)
	testing.expect_value(t, len(oob_arr), 0)
}

@(test)
customization_prune_allowed_on_over_cap_user_file :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)

	env := ir_env_begin(t, "cust-prune-over-cap")
	defer ir_env_end(&env)

	ui := Caller{kind = .UI}
	agent := Caller{kind = .Control}

	// Write a 170-line user AGENTS.md (> RULE_GLOBAL_LINE_CAP = 150).
	sb := strings.builder_make(context.temp_allocator)
	for i in 0 ..< 170 {
		fmt.sbprintf(&sb, "- User line %03d.\n", i)
	}
	r_set := run_command(Instructions_Set{target = "global", text = strings.to_string(sb)}, ui)
	testing.expect(t, r_set.ok, r_set.error)

	// Retired Rule_Propose / Rule_Approve refuse cleanly without mutating the 170-line user file;
	// editing via Instructions_Set removes the line directly (no 150-line cap on user files).
	r_prop := run_command(Rule_Propose{
		target_kind     = "global",
		target_file     = "AGENTS.md",
		add_lines       = {},
		remove_lines    = {"- User line 050."},
		evidence        = "stale rule",
		target_friction = "unused",
	}, agent)
	testing.expect(t, !r_prop.ok && r_prop.error == RULES_RETIRED, r_prop.error)
	r_app := run_command(Rule_Approve{proposal_id = "rule_retired"}, ui)
	testing.expect(t, !r_app.ok && r_app.error == RULES_RETIRED, r_app.error)

	raw_before, _ := os.read_entire_file(fmt.tprintf("%s/instructions/AGENTS.md", env.notes), context.temp_allocator)
	testing.expect_value(t, len(rule_split_lines(string(raw_before), context.temp_allocator)), 170)

	sb2 := strings.builder_make(context.temp_allocator)
	for i in 0 ..< 170 {
		if i == 50 do continue
		fmt.sbprintf(&sb2, "- User line %03d.\n", i)
	}
	r_edit := run_command(Instructions_Set{target = "global", text = strings.to_string(sb2)}, ui)
	testing.expect(t, r_edit.ok, r_edit.error)
	raw, read_err := os.read_entire_file(fmt.tprintf("%s/instructions/AGENTS.md", env.notes), context.temp_allocator)
	testing.expect(t, read_err == nil, "read edited AGENTS.md")
	testing.expect_value(t, len(rule_split_lines(string(raw), context.temp_allocator)), 169)
	testing.expect(t, !strings.contains(string(raw), "- User line 050."), "edited line removed")
}

@(test)
customization_managed_instructions_security_and_bounding :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)

	env := ir_env_begin(t, "cust-inst-security-bound")
	defer ir_env_end(&env)

	Hit :: enum {
		Missing_And_Whitespace_Skipped,
		Symlink_Dir_Refused,
		Symlink_File_Refused,
		Harness_Delivery_Matrix,
		Truncate_UTF8_Boundary,
		Bounded_Fair_Budget_And_Redacted,
	}
	hits: bit_set[Hit]

	ctl := Caller{kind = .Control}
	idir := fmt.tprintf("%s/instructions", env.notes)
	agents_path := fmt.tprintf("%s/AGENTS.md", idir)
	pi_path := fmt.tprintf("%s/pi.md", idir)
	claude_path := fmt.tprintf("%s/CLAUDE.md", idir)
	codex_path := fmt.tprintf("%s/codex.md", idir)
	gh_canary := "ghp_" + "abcdefghijklmnopqrstuvwxyz1234567890"
	sk_canary := "sk-" + "ant-api03-1234567890abcdefghijklmnopqrstuvwxyz1234567890"
	email_canary := "ops-secret@example.com"

	// 1. Missing instructions directory returns empty without truncation.
	raw_none, fmt_none, trunc_none := rule_load_managed_instructions("pi")
	testing.expect(t, raw_none == "" && fmt_none == "" && !trunc_none && !rule_has_managed_instructions("pi"), "missing dir skipped")

	// 2. Symlinked instructions directory itself is refused.
	outside_dir := fmt.tprintf("%s/outside_inst", env.root)
	os.make_directory_all(outside_dir)
	_ = os.write_entire_file(fmt.tprintf("%s/AGENTS.md", outside_dir), transmute([]u8)string("- Escaped dir symlink rule.\n"))
	testing.expect_value(t, posix.symlink(strings.clone_to_cstring(outside_dir, context.temp_allocator), strings.clone_to_cstring(idir, context.temp_allocator)), posix.result.OK)
	raw_dsym, fmt_dsym, trunc_dsym := rule_load_managed_instructions("pi")
	testing.expect(t, raw_dsym == "" && fmt_dsym == "" && !trunc_dsym && !rule_has_managed_instructions("pi"), "symlinked instructions dir refused")
	_ = os.remove(idir)
	hits += {.Symlink_Dir_Refused}

	// 3. Symlinked AGENTS.md refused & whitespace-only pi.md skipped.
	os.make_directory_all(idir)
	outside_file := fmt.tprintf("%s/outside.md", env.root)
	_ = os.write_entire_file(outside_file, transmute([]u8)string("- Escaped symlink rule.\n"))
	testing.expect_value(t, posix.symlink(strings.clone_to_cstring(outside_file, context.temp_allocator), strings.clone_to_cstring(agents_path, context.temp_allocator)), posix.result.OK)
	_ = os.write_entire_file(pi_path, transmute([]u8)string("   \n\t\n"))
	raw_sym, fmt_sym, trunc_sym := rule_load_managed_instructions("pi")
	testing.expect(t, raw_sym == "" && fmt_sym == "" && !trunc_sym && !rule_has_managed_instructions("pi") && !memory_loaded_has_context(ctl), "symlink file & whitespace skipped")
	_ = os.remove(agents_path)
	hits += {.Symlink_File_Refused, .Missing_And_Whitespace_Skipped}

	// 4. Harness-specific delivery matrix via Memory_Loaded.
	_ = os.write_entire_file(agents_path, transmute([]u8)string("- Always run tests before merge.\n"))
	_ = os.write_entire_file(pi_path, transmute([]u8)string("- Use pi memory tools for recalls.\n"))
	_ = os.write_entire_file(claude_path, transmute([]u8)string("- Use Read before Edit in Claude Code.\n"))
	_ = os.write_entire_file(codex_path, transmute([]u8)string("- Keep codex patches surgical.\n"))

	Deliv_Case :: struct { harness, want_a, want_b, forbid_a, forbid_b: string }
	deliv_cases := [?]Deliv_Case{
		{"pi",     "## AGENTS.md\n- Always run tests before merge.", "## pi.md\n- Use pi memory tools for recalls.", "CLAUDE.md", "codex.md"},
		{"claude", "## AGENTS.md\n- Always run tests before merge.", "## CLAUDE.md\n- Use Read before Edit in Claude Code.", "pi.md", "codex.md"},
		{"codex",  "## AGENTS.md\n- Always run tests before merge.", "## codex.md\n- Keep codex patches surgical.", "pi.md", "CLAUDE.md"},
	}
	for dc in deliv_cases {
		d := cust_parse_data(t, run_command(Memory_Loaded{harness = dc.harness}, ctl))
		testing.expect_value(t, cust_bool(d, "instructions_available"), true)
		inst := cust_str(d, "instructions_context")
		testing.expect(t, strings.has_prefix(inst, "# Deckhand Managed Instructions (user-approved rules)\n"), inst)
		testing.expect(t, strings.contains(inst, dc.want_a), inst)
		testing.expect(t, strings.contains(inst, dc.want_b), inst)
		testing.expect(t, !strings.contains(inst, dc.forbid_a) && !strings.contains(inst, dc.forbid_b), inst)
	}
	hits += {.Harness_Delivery_Matrix}

	// 5. Direct UTF-8 / newline boundary tests for rule_truncate_utf8_line (never splits multi-byte runes).
	short_utf8 := "alpha é 🚀\n"
	testing.expect_value(t, rule_truncate_utf8_line(short_utf8, len(short_utf8)), short_utf8)
	two_lines := "first é 🚀\nsecond 中 🦀\n"
	nl_cut := rule_truncate_utf8_line(two_lines, len("first é 🚀\n") + 5)
	testing.expect_value(t, nl_cut, "first é 🚀\n")
	testing.expect(t, utf8.valid_string(nl_cut), "newline-bounded cut is valid UTF-8")

	// Single long line with 2/3/4-byte UTF-8 runes and no newline: every cut length stays valid UTF-8.
	no_nl := "aé中🚀bé中🚀c"
	for cap_b in 0 ..= len(no_nl) {
		cut := rule_truncate_utf8_line(no_nl, cap_b)
		testing.expectf(t, len(cut) <= cap_b, "cap=%d exceeded: len=%d", cap_b, len(cut))
		testing.expectf(t, utf8.valid_string(cut), "cap=%d split UTF-8 rune: %q", cap_b, cut)
		if cap_b >= len(no_nl) {
			testing.expect_value(t, cut, no_nl)
		}
	}
	hits += {.Truncate_UTF8_Boundary}

	// 6. 16 KiB cap (MEMORY_INSTRUCTIONS_CONTEXT_MAX), fair two-file budget sharing (no starvation in either direction),
	//    valid UTF-8 newline boundary, and non-email secret token + email redaction.
	big := strings.builder_make(context.temp_allocator)
	for i in 0 ..< 260 {
		fmt.sbprintf(&big, "- Rule line %03d: keep managed global instructions bounded cleanly at UTF-8 newlines 🚀é.\n", i)
	}
	_ = os.write_entire_file(agents_path, transmute([]u8)strings.to_string(big))
	_ = os.write_entire_file(pi_path, transmute([]u8)fmt.tprintf(
		"- Keep pi harness rule visible even when AGENTS.md is huge.\n- Token %s and key %s and %s must redact.\n",
		gh_canary, sk_canary, email_canary))

	raw_big, fmt_big, trunc_big := rule_load_managed_instructions("pi")
	testing.expect(t, len(raw_big) > 0 && len(raw_big) <= MEMORY_INSTRUCTIONS_CONTEXT_MAX, "raw bounded to 16 KiB")
	testing.expect(t, len(fmt_big) > 0 && len(fmt_big) <= MEMORY_INSTRUCTIONS_CONTEXT_MAX, "formatted bounded to 16 KiB")
	testing.expect_value(t, trunc_big, true)
	testing.expect(t, utf8.valid_string(raw_big) && utf8.valid_string(fmt_big), "truncated output is valid UTF-8")
	testing.expect(t, strings.has_suffix(raw_big, "\n") && strings.has_suffix(fmt_big, "\n"), "ends cleanly at newline")
	testing.expect(t, strings.contains(fmt_big, "Keep pi harness rule visible"), "pi.md not starved by large AGENTS.md")
	testing.expect(t, strings.contains(fmt_big, "must redact.") && strings.contains(fmt_big, "[REDACTED]") && strings.contains(fmt_big, "[REDACTED EMAIL]"), "redacted line-2 placeholders preserved")
	for secret in ([]string{gh_canary, sk_canary, email_canary}) {
		testing.expectf(t, !strings.contains(raw_big, secret) && !strings.contains(fmt_big, secret), "secret %q leaked", secret)
	}

	// Also verify heap-allocated return path (non-temp allocator) frees cleanly with 0 leaks under a live Tracking_Allocator.
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, runtime.heap_allocator())
	defer mem.tracking_allocator_destroy(&track)
	tracked := mem.tracking_allocator(&track)
	raw_heap, fmt_heap, trunc_heap := rule_load_managed_instructions("pi", tracked)
	testing.expect(t, len(track.allocation_map) > 0, "heap return actually allocated on tracked allocator")
	testing.expect(t, trunc_heap && len(fmt_heap) <= MEMORY_INSTRUCTIONS_CONTEXT_MAX && !strings.contains(fmt_heap, gh_canary), "heap return bounded & redacted")
	delete(raw_heap, tracked)
	delete(fmt_heap, tracked)
	testing.expect(t, len(track.allocation_map) == 0 && len(track.bad_free_array) == 0, "heap return frees cleanly with 0 leaks and 0 bad frees")

	// Also verify Memory_Loaded wire output redacts non-email secrets and bounds cleanly.
	d_ml := cust_parse_data(t, run_command(Memory_Loaded{harness = "pi"}, ctl))
	inst_ml := cust_str(d_ml, "instructions_context")
	testing.expect(t, len(inst_ml) > 0 && len(inst_ml) <= MEMORY_INSTRUCTIONS_CONTEXT_MAX, "Memory_Loaded bounded")
	testing.expect(t, utf8.valid_string(inst_ml), "Memory_Loaded valid UTF-8")
	testing.expect(t, strings.contains(inst_ml, "Keep pi harness rule visible") && strings.contains(inst_ml, "must redact.") && strings.contains(inst_ml, "[REDACTED]") && strings.contains(inst_ml, "[REDACTED EMAIL]"), "Memory_Loaded keeps pi.md and redacted line-2 placeholders")
	for secret in ([]string{gh_canary, sk_canary, email_canary}) {
		testing.expectf(t, !strings.contains(inst_ml, secret), "Memory_Loaded leaked secret %q", secret)
	}

	// Reverse direction: huge pi.md must not starve small AGENTS.md, and both huge share fairly.
	_ = os.write_entire_file(agents_path, transmute([]u8)string("- Small AGENTS.md rule stays visible.\n"))
	_ = os.write_entire_file(pi_path, transmute([]u8)strings.to_string(big))
	_, fmt_rev, trunc_rev := rule_load_managed_instructions("pi")
	testing.expect(t, trunc_rev && len(fmt_rev) <= MEMORY_INSTRUCTIONS_CONTEXT_MAX && utf8.valid_string(fmt_rev), "reverse bounded valid UTF-8")
	testing.expect(t, strings.contains(fmt_rev, "Small AGENTS.md rule stays visible."), "AGENTS.md not starved by large pi.md")

	_ = os.write_entire_file(agents_path, transmute([]u8)strings.to_string(big))
	_, fmt_both, trunc_both := rule_load_managed_instructions("pi")
	testing.expect(t, trunc_both && len(fmt_both) <= MEMORY_INSTRUCTIONS_CONTEXT_MAX && utf8.valid_string(fmt_both), "both-huge bounded valid UTF-8")
	testing.expect(t, strings.contains(fmt_both, "## AGENTS.md\n") && strings.contains(fmt_both, "## pi.md\n"), "both-huge keeps both headers")
	hits += {.Bounded_Fair_Budget_And_Redacted}

	testing.expect_value(t, hits, bit_set[Hit]{
		.Missing_And_Whitespace_Skipped,
		.Symlink_Dir_Refused,
		.Symlink_File_Refused,
		.Harness_Delivery_Matrix,
		.Truncate_UTF8_Boundary,
		.Bounded_Fair_Budget_And_Redacted,
	})
}
