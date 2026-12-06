package main

// Unit tests for project-wide content search (project_search.odin):
// plain case-insensitive, case-sensitive (Aa), regex (.*), invalid regex,
// path/glob filter, binary/large/secret/.git skip, match & file caps,
// background worker + atomic generation cancellation, keyboard navigation,
// opening a match via Show_File at exact 1-based line, shortcut remapping,
// and clean teardown with zero memory leaks.

import "base:runtime"
import "core:fmt"
import "core:mem"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
ps_test_dir :: proc(tag: string) -> string {
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	dir := fmt.aprintf("%s/deckhand-psearch-%s-%d", strings.trim_right(tmp, "/"), tag, time.now()._nsec)
	os.make_directory_all(dir)
	return dir
}

@(private = "file")
ps_write :: proc(path, content: string) {
	_ = os.write_entire_file(path, transmute([]u8)content)
}

@(private = "file")
ps_test_reset :: proc() {
	context.allocator = runtime.heap_allocator()
	project_search_shutdown()
	ids := make([dynamic]u64, context.temp_allocator)
	for id, _ in editors do append(&ids, id)
	for id in ids do editor_drop(id)
	core.inbox_drain()
	state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true}}
	core.platform = {quit = proc() {}, wake = proc() {}, notify = proc(title, body: string) {}}
	win_os = {set_clipboard = proc(s: string) {}}
	deck = {cards = deck.cards}
	spage.on = false
	upage.on = false
	ui_hover = nil
}

@(test)
project_search_plain_case_regex_and_filters :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	ps_test_reset()
	defer project_search_shutdown()

	dir := ps_test_dir("match")
	defer {
		os.remove_all(dir)
		delete(dir)
	}
	os.make_directory_all(fmt.tprintf("%s/src", dir))
	os.make_directory_all(fmt.tprintf("%s/docs", dir))
	os.make_directory_all(fmt.tprintf("%s/.git", dir))

	ps_write(fmt.tprintf("%s/src/alpha.odin", dir), "package alpha\n\n// Needle here\nfoo_needle :: proc() {\n\treturn\n}\n")
	ps_write(fmt.tprintf("%s/docs/readme.md", dir), "# Guide\nFind NEEDLE in docs\nSecond line\n")
	// Files that MUST be skipped:
	// 1. .git directory contents
	ps_write(fmt.tprintf("%s/.git/config", dir), "needle inside git config\n")
	// 2. Binary file (contains NUL bytes)
	bin_data := []u8{'n', 'e', 'e', 'd', 'l', 'e', 0, 1, 2, 3, 'x', 'y', 'z'}
	_ = os.write_entire_file(fmt.tprintf("%s/src/blob.bin", dir), bin_data)
	// 3. Secret/credential file (.pem)
	ps_write(fmt.tprintf("%s/src/private.pem", dir), "needle secret key\n")
	// 4. Oversized file (> 1 MiB)
	big := make([]u8, PS_MAX_FILE_BYTES + 128)
	defer delete(big)
	for &b in big do b = 'a'
	copy(big[:6], "needle")
	_ = os.write_entire_file(fmt.tprintf("%s/src/huge.txt", dir), big)

	// 1) Plain case-insensitive search (default): finds alpha.odin (lines 3 & 4) + readme.md (line 2).
	res := project_search_run_sync(dir, "needle", case_sensitive = false, use_regex = false)
	defer search_results_free(&res)
	testing.expect_value(t, res.regex_err, "")
	testing.expect_value(t, res.files_with_hits, 2)
	testing.expect_value(t, res.total_matches, 3)
	// Verify grouping, 1-based line numbers, and highlighted match span.
	found_alpha, found_docs := false, false
	for g in res.groups {
		testing.expect(t, !strings.contains(g.rel_path, ".git"), "must skip .git")
		testing.expect(t, !strings.has_suffix(g.rel_path, ".bin"), "must skip binary")
		testing.expect(t, !strings.has_suffix(g.rel_path, ".pem"), "must skip secret .pem")
		testing.expect(t, !strings.has_suffix(g.rel_path, "huge.txt"), "must skip >1MiB file")
		if g.rel_path == "src/alpha.odin" {
			found_alpha = true
			testing.expect_value(t, len(g.matches), 2)
			if len(g.matches) == 2 {
				testing.expect_value(t, g.matches[0].line, 3)
				testing.expect_value(t, g.matches[0].excerpt[g.matches[0].match_lo:g.matches[0].match_hi], "Needle")
				testing.expect_value(t, g.matches[1].line, 4)
				testing.expect_value(t, g.matches[1].excerpt[g.matches[1].match_lo:g.matches[1].match_hi], "needle")
			}
		}
		if g.rel_path == "docs/readme.md" {
			found_docs = true
			testing.expect_value(t, len(g.matches), 1)
			if len(g.matches) == 1 {
				testing.expect_value(t, g.matches[0].line, 2)
				testing.expect_value(t, g.matches[0].excerpt[g.matches[0].match_lo:g.matches[0].match_hi], "NEEDLE")
			}
		}
	}
	testing.expect(t, found_alpha && found_docs, "both expected file groups present")

	// 2) Case-sensitive search: only exact lowercase "needle" on alpha.odin line 4.
	res_cs := project_search_run_sync(dir, "needle", case_sensitive = true, use_regex = false)
	defer search_results_free(&res_cs)
	testing.expect_value(t, res_cs.files_with_hits, 1)
	testing.expect_value(t, res_cs.total_matches, 1)
	if len(res_cs.groups) == 1 && len(res_cs.groups[0].matches) == 1 {
		testing.expect_value(t, res_cs.groups[0].rel_path, "src/alpha.odin")
		testing.expect_value(t, res_cs.groups[0].matches[0].line, 4)
	}

	// 3) Regex search: match `foo_[a-z]+`.
	res_re := project_search_run_sync(dir, `foo_[a-z]+`, case_sensitive = false, use_regex = true)
	defer search_results_free(&res_re)
	testing.expect_value(t, res_re.regex_err, "")
	testing.expect_value(t, res_re.total_matches, 1)
	if len(res_re.groups) == 1 && len(res_re.groups[0].matches) == 1 {
		m := res_re.groups[0].matches[0]
		testing.expect_value(t, m.line, 4)
		testing.expect_value(t, m.excerpt[m.match_lo:m.match_hi], "foo_needle")
	}

	// 4) Invalid regex returns an inline error cleanly without crashing.
	res_bad := project_search_run_sync(dir, "[unclosed(", case_sensitive = false, use_regex = true)
	defer search_results_free(&res_bad)
	testing.expect(t, res_bad.regex_err != "", "invalid regex should report error")
	testing.expect_value(t, res_bad.total_matches, 0)

	// 5) Path filter: glob `*.md` matches only docs/readme.md; substring `src/` matches only src/alpha.odin.
	res_glob := project_search_run_sync(dir, "needle", path_filter = "*.md")
	defer search_results_free(&res_glob)
	testing.expect_value(t, res_glob.files_with_hits, 1)
	if len(res_glob.groups) == 1 do testing.expect_value(t, res_glob.groups[0].rel_path, "docs/readme.md")

	res_sub := project_search_run_sync(dir, "needle", path_filter = "src/")
	defer search_results_free(&res_sub)
	testing.expect_value(t, res_sub.files_with_hits, 1)
	if len(res_sub.groups) == 1 do testing.expect_value(t, res_sub.groups[0].rel_path, "src/alpha.odin")
}

@(test)
project_search_match_and_file_caps :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	ps_test_reset()
	defer project_search_shutdown()

	dir := ps_test_dir("caps")
	defer {
		os.remove_all(dir)
		delete(dir)
	}
	for i in 0 ..< 5 {
		ps_write(fmt.tprintf("%s/file_%d.txt", dir, i), "hit 1\nhit 2\nhit 3\n")
	}

	// Match cap: 4 matches max across 5 files (15 total hits).
	r1 := project_search_run_sync(dir, "hit", max_matches = 4, max_files = 100)
	defer search_results_free(&r1)
	testing.expect(t, r1.capped_matches, "match cap flag set")
	testing.expect_value(t, r1.total_matches, 4)

	// File cap: 2 files max.
	r2 := project_search_run_sync(dir, "hit", max_matches = 100, max_files = 2)
	defer search_results_free(&r2)
	testing.expect(t, r2.capped_files, "file cap flag set")
	testing.expect_value(t, r2.files_with_hits, 2)
}

@(private = "file")
ps_test_wakes: i32

@(test)
project_search_background_worker_cancellation_and_show_file :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	ps_test_reset()
	defer project_search_shutdown()

	saved_win := core.window
	defer core.window = saved_win
	core.window = window_hooks_app()

	dir := ps_test_dir("async")
	defer {
		os.remove_all(dir)
		delete(dir)
	}
	real_dir := core.fs_real(dir)
	for i in 0 ..< 10 {
		ps_write(fmt.tprintf("%s/mod_%02d.odin", dir, i), fmt.tprintf("package p\n// common_token %d\n", i))
	}
	target_file := fmt.tprintf("%s/target.odin", dir)
	ps_write(target_file, "package p\nline two\nline three\nunique_final_target :: proc() {}\nline five\n")

	// Set up a project and an open session on this Mac.
	p := core.Project{id = 1, group = .Projects, cwd = strings.clone(real_dir), label = strings.clone("proj")}
	append(&state.projects, p)
	state.selected_project = p.id
	s := core.Open_Session{id = 10, project_id = 1, pi_session_id = strings.clone("s10"), cwd = strings.clone(real_dir), title = strings.clone("Work")}
	append(&s.tabs, core.Tab{id = 11, kind = core.Shell_Tab{}, title = strings.clone("sh"), status = .Exited})
	s.active_tab = 11
	core.session_panes_init(&s)
	append(&state.open_sessions, s)
	state.current_session = 10

	sync.atomic_store(&ps_test_wakes, 0)
	core.platform.wake = proc() {sync.atomic_add(&ps_test_wakes, 1)}

	// Open project search via action (⇧⌘F).
	action_run("search_project")
	core.inbox_drain()
	testing.expect(t, project_search_shown(), "project search view is shown")
	testing.expect_value(t, state.focus_widget, "project_search")
	testing.expect(t, core.cur_view() == nil, "no session shown under project search")

	// Rapidly supersede queries to test atomic generation cancellation.
	tf_set(&psearch.query_field, "common_token")
	project_search_start()
	tf_set(&psearch.query_field, "package")
	project_search_start()
	tf_set(&psearch.query_field, "unique_final_target")
	project_search_start()

	// Wait for the latest generation's results to arrive via project_search_tick().
	got := core.wait_until(3000, proc() -> bool {
		if project_search_tick() && psearch.results.query == "unique_final_target" do return true
		return psearch.results.query == "unique_final_target" && !project_search_is_searching()
	})
	testing.expect(t, got, "background search completed with latest query")
	testing.expect(t, sync.atomic_load(&ps_test_wakes) > 0, "platform.wake was signalled")
	testing.expect_value(t, psearch.results.query, "unique_final_target")
	testing.expect_value(t, psearch.results.total_matches, 1)
	testing.expect_value(t, psearch.results.files_with_hits, 1)
	testing.expect(t, psearch.sel >= 0 && psearch.sel < len(psearch.rows), "first match auto-selected")

	// Open selected match (Enter): dispatches Show_File at exact 1-based line 4 and dismisses view!
	enter := sapp.Event{type = .KEY_DOWN, key_code = .ENTER}
	testing.expect(t, project_search_key(&enter), "Enter handled by project search")
	core.inbox_drain()

	testing.expect(t, !project_search_shown(), "search view dismissed after opening match")
	testing.expect_value(t, state.current_session, u64(10))
	ed := tab_editor()
	testing.expect(t, ed != nil, "editor tab opened for matched file")
	if ed != nil {
		testing.expect_value(t, core.fs_real(ed.path), core.fs_real(target_file))
		line, _ := ed_line_col(ed, ed.cursor)
		testing.expect_value(t, line, 4) // exact 1-based line!
		editor_drop(ed.tab_id)
	}

	// Re-opening remembers last query and results for the same project root!
	project_search_open()
	core.inbox_drain()
	testing.expect(t, project_search_shown(), "re-opened")
	testing.expect_value(t, tf_text(&psearch.query_field), "unique_final_target")
	testing.expect_value(t, psearch.results.total_matches, 1)

	// Escape dismisses and returns to the session.
	esc := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}
	testing.expect(t, project_search_key(&esc), "Esc handled")
	core.inbox_drain()
	testing.expect(t, !project_search_shown(), "Esc dismissed search view")
	testing.expect_value(t, state.current_session, u64(10))
}

@(test)
project_search_and_filter_shortcut_remapping :: proc(t: ^testing.T) {
	S, SH, A := u32(sapp.MODIFIER_SUPER), u32(sapp.MODIFIER_SHIFT), u32(sapp.MODIFIER_ALT)
	testing.expect_value(t, action_by_id("search_project").keys, "⇧⌘F")
	testing.expect_value(t, action_by_id("filter").keys, "⌥⇧⌘F")
	testing.expect_value(t, action_by_id("goto_symbol").keys, "⇧⌘O")
	testing.expect_value(t, menubar_key_action(.F, S | SH), "search_project")
	testing.expect_value(t, menubar_key_action(.F, S | SH | A), "filter")
	testing.expect_value(t, menubar_key_action(.O, S | SH), "goto_symbol")
}

@(test)
project_search_layout_collapse_and_navigation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	ps_test_reset()
	defer project_search_shutdown()

	dir := ps_test_dir("layout")
	defer {
		os.remove_all(dir)
		delete(dir)
	}
	real_dir := core.fs_real(dir)
	ps_write(fmt.tprintf("%s/a.odin", dir), "package a\nmatch_one\nmatch_two\n")
	ps_write(fmt.tprintf("%s/b.odin", dir), "package b\nmatch_three\n")

	p := core.Project{id = 1, group = .Projects, cwd = strings.clone(real_dir), label = strings.clone("proj")}
	append(&state.projects, p)
	state.selected_project = p.id

	project_search_open()
	core.inbox_drain()
	tf_set(&psearch.query_field, "match_")
	project_search_start()
	got := core.wait_until(3000, proc() -> bool {
		if project_search_tick() && psearch.results.total_matches == 3 do return true
		return psearch.results.total_matches == 3 && !project_search_is_searching()
	})
	testing.expect(t, got, "3 matches found")
	// 2 file headers + 3 match rows = 5 rows.
	testing.expect_value(t, len(psearch.rows), 5)
	testing.expect_value(t, psearch.sel, 1) // first match row (index 0 is header a.odin)

	// Step down skips file header of b.odin and lands on match_two (2), then match_three (4).
	down := sapp.Event{type = .KEY_DOWN, key_code = .DOWN}
	up := sapp.Event{type = .KEY_DOWN, key_code = .UP}
	testing.expect(t, project_search_key(&down))
	testing.expect_value(t, psearch.sel, 2)
	testing.expect(t, project_search_key(&down))
	testing.expect_value(t, psearch.sel, 4)
	testing.expect(t, project_search_key(&up))
	testing.expect_value(t, psearch.sel, 2)

	// Layout at normal and minimum window sizes renders cleanly.
	_ = ui_layout(1400, 860)
	_ = ui_layout(f32(WINDOW_MIN_W), f32(WINDOW_MIN_H))

	// Clicking file header 0 (a.odin) collapses its 2 matches -> 3 rows remain (hdr a, hdr b, match b).
	project_search_click(0)
	testing.expect_value(t, len(psearch.rows), 3)
	testing.expect_value(t, psearch.sel, 2) // moved to first remaining visible match

	// Clicking file header 0 again expands it back to 5 rows.
	project_search_click(0)
	testing.expect_value(t, len(psearch.rows), 5)

	// Tab switches between query and path-filter fields.
	tab := sapp.Event{type = .KEY_DOWN, key_code = .TAB}
	testing.expect_value(t, psearch.active_field, PS_Field_Kind.Query)
	testing.expect(t, project_search_key(&tab))
	testing.expect_value(t, psearch.active_field, PS_Field_Kind.Path_Filter)
	testing.expect(t, project_search_key(&tab))
	testing.expect_value(t, psearch.active_field, PS_Field_Kind.Query)
}

@(test)
project_search_skips_symlinks_to_credentials_and_secrets :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	ps_test_reset()
	defer project_search_shutdown()

	base := ps_test_dir("symlinks")
	defer {
		os.remove_all(base)
		delete(base)
	}
	fake_home := fmt.tprintf("%s/home", base)
	proj := fmt.tprintf("%s/proj", base)
	ssh_dir := fmt.tprintf("%s/.ssh", fake_home)
	claude_proj := fmt.tprintf("%s/.claude/projects/-x", fake_home)
	os.make_directory_all(ssh_dir)
	os.make_directory_all(claude_proj)
	os.make_directory_all(proj)

	saved_home := strings.clone(os.get_env("HOME", context.temp_allocator))
	defer {
		if saved_home != "" do os.set_env("HOME", saved_home)
		else do os.unset_env("HOME")
		delete(saved_home)
	}
	os.set_env("HOME", fake_home)

	secret_key := fmt.tprintf("%s/id_ed25519", ssh_dir)
	secret_claude := fmt.tprintf("%s/abc.jsonl", claude_proj)
	ps_write(secret_key, "SECRET_LEAK_TOKEN_999 private key\n")
	ps_write(secret_claude, `{"secret":"SECRET_LEAK_TOKEN_999"}` + "\n")
	ps_write(fmt.tprintf("%s/safe.txt", proj), "SAFE_TOKEN_111 regular file\n")

	// (a) Direct file symlinks inside project pointing to ~/.ssh and ~/.claude transcripts.
	_ = posix.symlink(strings.clone_to_cstring(secret_claude, context.temp_allocator), strings.clone_to_cstring(fmt.tprintf("%s/notes.jsonl", proj), context.temp_allocator))
	_ = posix.symlink(strings.clone_to_cstring(secret_key, context.temp_allocator), strings.clone_to_cstring(fmt.tprintf("%s/key.txt", proj), context.temp_allocator))
	// (b) Symlinked subdirectories pointing to credential/secret folders.
	_ = posix.symlink(strings.clone_to_cstring(claude_proj, context.temp_allocator), strings.clone_to_cstring(fmt.tprintf("%s/linked_claude", proj), context.temp_allocator))
	_ = posix.symlink(strings.clone_to_cstring(ssh_dir, context.temp_allocator), strings.clone_to_cstring(fmt.tprintf("%s/linked_ssh", proj), context.temp_allocator))

	// Searching for the secret token must find ZERO matches (both direct symlinks and symlinked subdirs skipped).
	res_secret := project_search_run_sync(proj, "SECRET_LEAK_TOKEN_999")
	defer search_results_free(&res_secret)
	testing.expect_value(t, res_secret.total_matches, 0)
	testing.expect_value(t, res_secret.files_with_hits, 0)

	// Regular project files still match normally.
	res_safe := project_search_run_sync(proj, "SAFE_TOKEN_111")
	defer search_results_free(&res_safe)
	testing.expect_value(t, res_safe.total_matches, 1)
	testing.expect_value(t, res_safe.files_with_hits, 1)
}

@(test)
credential_snapshot_matches_settings_credential_name :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	base := ps_test_dir("credsnap")
	defer {
		os.remove_all(base)
		delete(base)
	}
	fake_home := fmt.tprintf("%s/home", base)
	copilot_home := fmt.tprintf("%s/copilot-custom", base)
	os.make_directory_all(fmt.tprintf("%s/.pi/agent/intercom", fake_home))
	os.make_directory_all(fmt.tprintf("%s/.claude/projects/-p", fake_home))
	os.make_directory_all(fmt.tprintf("%s/.codex/sessions", fake_home))
	os.make_directory_all(copilot_home)

	saved_home := strings.clone(os.get_env("HOME", context.temp_allocator))
	saved_pi := strings.clone(os.get_env("PI_CODING_AGENT_DIR", context.temp_allocator))
	saved_claude := strings.clone(os.get_env("CLAUDE_CONFIG_DIR", context.temp_allocator))
	saved_codex := strings.clone(os.get_env("CODEX_HOME", context.temp_allocator))
	saved_copilot := strings.clone(os.get_env("COPILOT_HOME", context.temp_allocator))
	restore_env :: proc(k, v: string) {
		if v != "" do os.set_env(k, v)
		else do os.unset_env(k)
	}
	defer {
		restore_env("HOME", saved_home)
		restore_env("PI_CODING_AGENT_DIR", saved_pi)
		restore_env("CLAUDE_CONFIG_DIR", saved_claude)
		restore_env("CODEX_HOME", saved_codex)
		restore_env("COPILOT_HOME", saved_copilot)
		delete(saved_home)
		delete(saved_pi)
		delete(saved_claude)
		delete(saved_codex)
		delete(saved_copilot)
	}
	os.set_env("HOME", fake_home)
	os.unset_env("PI_CODING_AGENT_DIR")
	os.unset_env("CLAUDE_CONFIG_DIR")
	os.unset_env("CODEX_HOME")
	os.set_env("COPILOT_HOME", copilot_home)

	// Build and free snapshot under a tracking allocator to verify zero leaks.
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, runtime.heap_allocator())
	defer mem.tracking_allocator_destroy(&track)
	ta := mem.tracking_allocator(&track)

	snap := core.credential_snapshot(ta)
	cases := [?]struct {
		path: string,
		want: bool,
	}{
		// Pi sign-in & secret files vs user config
		{fmt.tprintf("%s/.pi/agent/auth.json", fake_home), true},
		{fmt.tprintf("%s/.pi/agent/intercom/msg.json", fake_home), true},
		{fmt.tprintf("%s/.pi/agent/secrets/api.txt", fake_home), true},
		{fmt.tprintf("%s/.pi/agent/settings.json", fake_home), false},
		// Claude credentials & transcripts vs user config
		{fmt.tprintf("%s/.claude/.credentials.json", fake_home), true},
		{fmt.tprintf("%s/.claude.json", fake_home), true},
		{fmt.tprintf("%s/.claude/projects/-p/abc.jsonl", fake_home), true},
		{fmt.tprintf("%s/.claude/settings.json", fake_home), false},
		{fmt.tprintf("%s/.claude/skills/my/SKILL.md", fake_home), false},
		// Codex auth & sessions vs user config
		{fmt.tprintf("%s/.codex/auth.json", fake_home), true},
		{fmt.tprintf("%s/.codex/sessions/rollout.jsonl", fake_home), true},
		{fmt.tprintf("%s/.codex/config.toml", fake_home), false},
		// Agy token files
		{fmt.tprintf("%s/proj/acp_token.json", base), true},
		{fmt.tprintf("%s/proj/oauth_creds.json", base), true},
		// Copilot sensitive files & state vs user config
		{fmt.tprintf("%s/config.json", copilot_home), true},
		{fmt.tprintf("%s/mcp-secrets/tok.json", copilot_home), true},
		{fmt.tprintf("%s/settings.json", copilot_home), false},
		// Ordinary project code
		{fmt.tprintf("%s/proj/main.odin", base), false},
	}
	for c in cases {
		got_snap := core.credential_path_snap(c.path, &snap)
		got_live := core.settings_credential_name(c.path)
		testing.expectf(t, got_snap == c.want, "credential_path_snap(%q) = %v, want %v", c.path, got_snap, c.want)
		testing.expectf(t, got_snap == got_live, "parity mismatch for %q: snap=%v live=%v", c.path, got_snap, got_live)
	}

	core.credential_snapshot_free(&snap, ta)
	testing.expectf(t, len(track.allocation_map) == 0, "credential_snapshot leaked %d allocations", len(track.allocation_map))
}

@(test)
project_search_reopen_after_esc_cancel_reruns_stale_query :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	ps_test_reset()
	defer project_search_shutdown()

	dir := ps_test_dir("reopen")
	defer {
		os.remove_all(dir)
		delete(dir)
	}
	real_dir := core.fs_real(dir)
	ps_write(fmt.tprintf("%s/a.odin", dir), "package a\nalpha_token :: 1\nbeta_token :: 2\n")

	p := core.Project{id = 1, group = .Projects, cwd = strings.clone(real_dir), label = strings.clone("proj")}
	append(&state.projects, p)
	state.selected_project = p.id
	s := core.Open_Session{id = 10, project_id = 1, pi_session_id = strings.clone("s10"), cwd = strings.clone(real_dir), title = strings.clone("Work")}
	append(&s.tabs, core.Tab{id = 11, kind = core.Shell_Tab{}, title = strings.clone("sh"), status = .Exited})
	s.active_tab = 11
	core.session_panes_init(&s)
	append(&state.open_sessions, s)
	state.current_session = 10

	// 1) Complete a search for alpha_token.
	project_search_open()
	core.inbox_drain()
	tf_set(&psearch.query_field, "alpha_token")
	project_search_start()
	got1 := core.wait_until(3000, proc() -> bool {
		if project_search_tick() && psearch.results.query == "alpha_token" do return true
		return psearch.results.query == "alpha_token" && !project_search_is_searching()
	})
	testing.expect(t, got1, "initial alpha_token search completed")
	testing.expect_value(t, psearch.results.query, "alpha_token")

	// 2) Edit query to beta_token, start search, and immediately dismiss with Esc before consuming results.
	tf_set(&psearch.query_field, "beta_token")
	project_search_start()
	esc := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}
	testing.expect(t, project_search_key(&esc), "Esc closes search")
	core.inbox_drain()
	testing.expect(t, !project_search_shown(), "closed")
	testing.expect_value(t, psearch.results.query, "alpha_token") // still holding older results

	// 3) Reopen on the same project root: must detect stale/cancelled query and re-run beta_token!
	project_search_open()
	core.inbox_drain()
	testing.expect(t, project_search_shown(), "reopened")
	got2 := core.wait_until(3000, proc() -> bool {
		if project_search_tick() && psearch.results.query == "beta_token" do return true
		return psearch.results.query == "beta_token" && !project_search_is_searching()
	})
	testing.expect(t, got2, "reopen restarted cancelled beta_token search")
	testing.expect_value(t, psearch.results.query, "beta_token")
	testing.expect_value(t, psearch.results.total_matches, 1)
}

@(test)
project_search_unicode_case_folding_exact_offsets :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	ps_test_reset()
	defer project_search_shutdown()

	dir := ps_test_dir("unicode")
	defer {
		os.remove_all(dir)
		delete(dir)
	}
	// İ (U+0130, 2 UTF-8 bytes -> 'i', 1 byte) and K (U+212A Kelvin sign, 3 UTF-8 bytes -> 'k', 1 byte).
	line1 := "\u0130 alpha target"
	line2 := "\u212Aelvin_scale \u212A beta"
	line3 := "prefix \u0130\u212A match_after_unicode"
	ps_write(fmt.tprintf("%s/uni.txt", dir), fmt.tprintf("%s\n%s\n%s\n", line1, line2, line3))

	// 1) Match ASCII "target" after İ (2 bytes -> 1 byte): byte col must not skew!
	r1 := project_search_run_sync(dir, "target", case_sensitive = false)
	defer search_results_free(&r1)
	testing.expect_value(t, r1.total_matches, 1)
	if len(r1.groups) == 1 && len(r1.groups[0].matches) == 1 {
		m := r1.groups[0].matches[0]
		testing.expect_value(t, m.line, 1)
		testing.expect_value(t, m.excerpt[m.match_lo:m.match_hi], "target")
		want_col := strings.index(line1, "target") + 1
		testing.expect_value(t, m.col, want_col)
	}

	// 2) Case-insensitive "i alpha" matches "İ alpha" with exact original UTF-8 slice.
	r2 := project_search_run_sync(dir, "i alpha", case_sensitive = false)
	defer search_results_free(&r2)
	testing.expect_value(t, r2.total_matches, 1)
	if len(r2.groups) == 1 && len(r2.groups[0].matches) == 1 {
		m := r2.groups[0].matches[0]
		testing.expect_value(t, m.line, 1)
		testing.expect_value(t, m.excerpt[m.match_lo:m.match_hi], "\u0130 alpha")
		testing.expect_value(t, m.col, 1)
	}

	// 3) Case-insensitive "kelvin" matches "Kelvin" (3-byte Kelvin sign -> 1-byte 'k').
	r3 := project_search_run_sync(dir, "kelvin", case_sensitive = false)
	defer search_results_free(&r3)
	testing.expect_value(t, r3.total_matches, 1)
	if len(r3.groups) == 1 && len(r3.groups[0].matches) == 1 {
		m := r3.groups[0].matches[0]
		testing.expect_value(t, m.line, 2)
		testing.expect_value(t, m.excerpt[m.match_lo:m.match_hi], "\u212Aelvin")
		testing.expect_value(t, m.col, 1)
	}

	// 4) Match "match_after_unicode" after both İ and K on line 3: exact original byte column.
	r4 := project_search_run_sync(dir, "match_after_unicode", case_sensitive = false)
	defer search_results_free(&r4)
	testing.expect_value(t, r4.total_matches, 1)
	if len(r4.groups) == 1 && len(r4.groups[0].matches) == 1 {
		m := r4.groups[0].matches[0]
		testing.expect_value(t, m.line, 3)
		testing.expect_value(t, m.excerpt[m.match_lo:m.match_hi], "match_after_unicode")
		want_col := strings.index(line3, "match_after_unicode") + 1
		testing.expect_value(t, m.col, want_col)
	}
}

@(test)
project_search_skips_copied_claude_and_agy_profile_folders :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	ps_test_reset()
	defer project_search_shutdown()

	base := ps_test_dir("copied-profiles")
	defer {
		os.remove_all(base)
		delete(base)
	}
	fake_home := fmt.tprintf("%s/home", base)
	proj := fmt.tprintf("%s/proj", base)
	os.make_directory_all(fake_home)
	os.make_directory_all(proj)

	saved_home := strings.clone(os.get_env("HOME", context.temp_allocator))
	saved_claude := strings.clone(os.get_env("CLAUDE_CONFIG_DIR", context.temp_allocator))
	restore_env :: proc(k, v: string) {
		if v != "" do os.set_env(k, v)
		else do os.unset_env(k)
	}
	defer {
		restore_env("HOME", saved_home)
		restore_env("CLAUDE_CONFIG_DIR", saved_claude)
		delete(saved_home)
		delete(saved_claude)
	}
	os.set_env("HOME", fake_home)
	os.unset_env("CLAUDE_CONFIG_DIR")

	// Copied Claude profile folder inside the project (not under ~/.claude or CLAUDE_CONFIG_DIR).
	os.make_directory_all(fmt.tprintf("%s/old-profile/projects/-x", proj))
	claude_marker := fmt.tprintf("%s/old-profile/.claude.json", proj)
	claude_hist := fmt.tprintf("%s/old-profile/history.jsonl", proj)
	claude_transcript := fmt.tprintf("%s/old-profile/projects/-x/abc.jsonl", proj)
	claude_allowed := fmt.tprintf("%s/old-profile/CLAUDE.md", proj)
	ps_write(claude_marker, `{"token":"PROFILE_SECRET_777"}` + "\n")
	ps_write(claude_hist, `{"secret":"PROFILE_SECRET_777"}` + "\n")
	ps_write(claude_transcript, `{"msg":"PROFILE_SECRET_777"}` + "\n")
	ps_write(claude_allowed, "# Instructions ALLOWED_CONFIG_888\n")

	// Copied Agy profile folder inside the project (antigravity-acp marker + sensitive file + allowed GEMINI.md).
	os.make_directory_all(fmt.tprintf("%s/old-agy/antigravity-acp", proj))
	os.make_directory_all(fmt.tprintf("%s/old-agy/conversations", proj))
	agy_marker := fmt.tprintf("%s/old-agy/antigravity-acp/installation_id", proj)
	agy_conv := fmt.tprintf("%s/old-agy/conversations/chat.jsonl", proj)
	agy_allowed := fmt.tprintf("%s/old-agy/GEMINI.md", proj)
	ps_write(agy_marker, "install-id-123\n")
	ps_write(agy_conv, `{"secret":"PROFILE_SECRET_777"}` + "\n")
	ps_write(agy_allowed, "# Gemini rules ALLOWED_CONFIG_888\n")

	// Copied Antigravity IDE-marked folder (antigravity/installation_id guard mark).
	os.make_directory_all(fmt.tprintf("%s/old-agy-ide/antigravity", proj))
	agy_ide_marker := fmt.tprintf("%s/old-agy-ide/antigravity/installation_id", proj)
	agy_ide_state := fmt.tprintf("%s/old-agy-ide/state.json", proj)
	ps_write(agy_ide_marker, "ide-id-456\n")
	ps_write(agy_ide_state, `{"secret":"PROFILE_SECRET_777"}` + "\n")

	// Ordinary project file.
	normal_file := fmt.tprintf("%s/main.odin", proj)
	ps_write(normal_file, "package main // ALLOWED_CONFIG_888\n")
	testing.expect(t, os.exists(claude_marker), "claude marker file created")
	testing.expect(t, os.exists(agy_marker), "agy marker file created")
	testing.expect(t, os.exists(agy_ide_marker), "agy ide marker file created")

	// 1) Search must skip all sensitive files inside the copied Claude and Agy profile folders.
	res_secret := project_search_run_sync(proj, "PROFILE_SECRET_777")
	defer search_results_free(&res_secret)
	testing.expect_value(t, res_secret.total_matches, 0)
	testing.expect_value(t, res_secret.files_with_hits, 0)

	// 2) Allowed config entries (CLAUDE.md, GEMINI.md) and ordinary project files are still searchable.
	res_allowed := project_search_run_sync(proj, "ALLOWED_CONFIG_888")
	defer search_results_free(&res_allowed)
	testing.expect_value(t, res_allowed.total_matches, 3)
	testing.expect_value(t, res_allowed.files_with_hits, 3)

	// 3) Verify credential_path_snap matches settings_credential_name (with and without Credential_Mark_Cache)
	// and verify zero leaks on both snapshot and mark cache.
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, runtime.heap_allocator())
	defer mem.tracking_allocator_destroy(&track)
	ta := mem.tracking_allocator(&track)

	snap := core.credential_snapshot(ta)
	marks := core.credential_mark_cache_init(ta)
	cases := [?]struct {
		path: string,
		want: bool,
	}{
		{claude_marker, true},
		{claude_hist, true},
		{claude_transcript, true},
		{claude_allowed, false},
		{agy_conv, true},
		{agy_allowed, false},
		{agy_ide_state, true},
		{normal_file, false},
	}
	for c in cases {
		got_cached := core.credential_path_snap(c.path, &snap, &marks)
		got_uncached := core.credential_path_snap(c.path, &snap)
		got_live := core.settings_credential_name(c.path)
		testing.expectf(t, got_cached == c.want, "credential_path_snap cached(%q) = %v, want %v", c.path, got_cached, c.want)
		testing.expectf(t, got_uncached == c.want, "credential_path_snap uncached(%q) = %v, want %v", c.path, got_uncached, c.want)
		testing.expectf(t, got_cached == got_live, "parity mismatch for %q: snap=%v live=%v", c.path, got_cached, got_live)
	}
	// Second pass exercises cache hits for already-walked directories.
	for c in cases {
		testing.expect_value(t, core.credential_path_snap(c.path, &snap, &marks), c.want)
	}
	core.credential_mark_cache_free(&marks)
	core.credential_snapshot_free(&snap, ta)
	testing.expectf(t, len(track.allocation_map) == 0, "credential snapshot/marks leaked %d allocations", len(track.allocation_map))
}

@(test)
project_search_run_sync_preserves_caller_temp_allocations :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	ps_test_reset()
	defer project_search_shutdown()

	dir := ps_test_dir("sync-temp")
	defer {
		os.remove_all(dir)
		delete(dir)
	}
	// Create > 64 files to exceed the old periodic free_all(context.temp_allocator) batch size.
	for i in 0 ..< 75 {
		ps_write(fmt.tprintf("%s/f%02d.txt", dir, i), fmt.tprintf("line %d NEEDLE_SYNC\n", i))
	}

	// Allocate a sentinel string in context.temp_allocator BEFORE calling project_search_run_sync.
	sentinel := fmt.tprintf("CALLER_TEMP_SENTINEL_%d_%s", 12345, "intact")

	res := project_search_run_sync(dir, "NEEDLE_SYNC")
	defer search_results_free(&res)
	testing.expect_value(t, res.total_matches, 75)
	testing.expect_value(t, res.files_with_hits, 75)

	// Allocate more temp memory after the call: if project_search_run_sync had wiped
	// context.temp_allocator, these allocations would overwrite sentinel's backing bytes.
	for i in 0 ..< 16 {
		_ = fmt.tprintf("OVERWRITE_BUFFER_%04d_XXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXX", i)
	}
	testing.expect_value(t, sentinel, "CALLER_TEMP_SENTINEL_12345_intact")
}
