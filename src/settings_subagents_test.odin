package main

// Settings › Subagents on the master-detail layout (ui_settings_subagents*.odin): measured with 30
// profiles and a 400-line profile at 2560×1410, 1440×900, 1000×700 and 800×600, the sidebar open
// and closed, at scale 1 and 2 (Save, Revert and Delete… in the pinned header, in view; the
// confirmation too; no pane taller than the window; one pane at a time when narrow). Against a
// fake separate core: Delete… archives with the profile's hash (never subagent_profile_delete), a
// built-in shows Reset to default…, the Archived filter lists the reply's archived profiles with
// their dates, Restore and Delete permanently send their commands, a refusal toasts once with
// core's text. The project picker is sp_project_options; Esc cancels a confirmation; ↑/↓ and ⌘F.
// Under a temp HOME: the user's real files are never read.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"
import cw "corewire"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
SUB_N :: 30 // profiles: 4 built-ins, 20 custom global, 6 for the project

@(private = "file")
SUB_ARCHIVED_TS :: 1_700_000_000 // Nov 14, 2023 (UTC)

@(private = "file")
sub_setup :: proc() -> (base, proj: string) {
	context.allocator = runtime.heap_allocator()
	core.inbox_drain()
	atlas_page_cleanup()
	state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true, right_open = false}}
	core.platform = {quit = proc() {}, notify = proc(title, body: string) {}}
	app.window_active = true
	ui_hover = nil
	deck = {cards = deck.cards}
	spage.on, spage.sel, spage.section = false, -1, .Appearance
	sp_edit_end()
	sp_clear_active_field()
	sp_md_confirm_close()
	tf_set(&spage.search, "")
	tf_set(&sp_sub.search_field, "")
	sp_sub.filter, sp_sub.view_mode = .All, .Form
	sp_sub.new_open, sp_sub.clone_open, sp_sub.adopt_all_open, sp_sub.pending_switch_active = false, false, false, false
	sp_sub.sel_is_native, sp_sub.sel_is_archived = false, false
	sp_sections_set_str(&sp_sub.sel_key, "")
	sp_sections_set_str(&sp_sub.draft.key, "")
	state.settings.reduce_motion = true
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	base = fmt.aprintf("%s/dh-spsub-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
	home := fmt.tprintf("%s/home", base)
	proj = fmt.aprintf("%s/code/proj", base)
	os.make_directory_all(fmt.tprintf("%s/.pi/agent", home))
	os.make_directory_all(fmt.tprintf("%s/.git", proj))
	os.set_env("HOME", home)
	os.unset_env("PI_CODING_AGENT_DIR")
	os.unset_env("XDG_CONFIG_HOME")
	os.unset_env("PI_KIT_NOTES_DIR")
	os.unset_env("CLAUDE_CONFIG_DIR")
	core.home_root = fmt.aprintf("%s/data", base)
	os.make_directory_all(core.home_root)
	state.settings.home_dir = strings.clone(fmt.tprintf("%s/notes", base))
	core.harness_installed_probe[.Pi] = stand_in_installed
	core.harness_installed_probe[.Claude] = stand_in_installed
	core.harness_checklist_forget()
	append(&state.projects, core.Project{id = 1, group = .Projects, cwd = strings.clone(proj), label = strings.clone("proj")})
	state.selected_project = 1
	s := core.Open_Session{id = 10, project_id = 1, pi_session_id = strings.clone("s10"), cwd = strings.clone(proj), title = strings.clone("Work")}
	append(&s.tabs, core.Tab{id = 11, kind = core.Shell_Tab{}, title = strings.clone("sh"), status = .Exited})
	s.active_tab = 11
	core.session_panes_init(&s)
	append(&state.open_sessions, s)
	state.current_session = 10
	return
}

@(private = "file")
sub_teardown :: proc(base: string) {
	sp_md_confirm_close()
	settings_page_off()
	spage.on = false
	sp_clear_active_field()
	toast_clear()
	atlas_page_cleanup()
	os.remove_all(base)
}

// One profile's JSON (subagent_profiles_get's shape); `body` is already JSON-escaped.
@(private = "file")
sub_profile_json :: proc(b: ^strings.Builder, role: string, builtin, customized: bool, project, model, hash, body: string, archived_ts: i64 = 0) {
	scope := project != "" ? "project" : "global"
	fmt.sbprintf(b, `{{"role":%q,"slug":%q,"is_builtin":%v,"scope_kind":%q,"project_path":%q,"title":"%s profile","description":"Reviews %s changes for risky edits","read_only":false,"mode":"writer","model":%q,"thinking":"high","fallback_models":["openai/gpt-5"],"cross_provider":true,"tools":["read","search"],"exclude_tools":[],"skills":["deploy-check"],"mcp_servers":[],"harnesses":["pi","claude"],"projects":[],"async":false,"timeout_ms":0,"path":"/tmp/agents/%s.md","exists":true,"customized":%v,"text":"%s","default_text":"","hash":%q,"bytes":2048,"lines":40,"estimated_tokens":512,"shadowed_by":[]`, role, role, builtin, scope, project, role, role, model, role, customized, body, hash)
	if archived_ts > 0 do fmt.sbprintf(b, `,"archived_ts":%d`, archived_ts)
	strings.write_string(b, "}")
}

// SUB_N profiles (4 built-ins, the first customized; 20 custom global; 6 for `proj`, the last with
// a 400-line body), 3 archived, 2 native files.
@(private = "file")
sub_fixture :: proc(proj: string) -> string {
	long := strings.builder_make(context.temp_allocator)
	strings.write_string(&long, `---\nname: proj-agent-5\nmode: writer\n---\n`)
	for i in 0 ..< 400 do fmt.sbprintf(&long, `%d. Run ./scripts/step-%d.sh --check and confirm the output mentions step %d before going on.\n`, i + 1, i, i)
	short := `---\nname: x\n---\nReview the patch.\n`
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"agents_dir":"/tmp/agents","profiles":[`)
	builtins := [4]string{"worker", "reviewer", "researcher", "simplifier"}
	for i in 0 ..< SUB_N {
		if i > 0 do strings.write_byte(&b, ',')
		switch {
		case i < 4:
			sub_profile_json(&b, builtins[i], true, i == 0, "", "", fmt.tprintf("hb%d", i), short)
		case i < 24:
			sub_profile_json(&b, fmt.tprintf("custom-%02d", i - 4), false, false, "", i % 3 == 0 ? "anthropic/claude-sonnet-4" : "", fmt.tprintf("hc%d", i), short)
		case:
			sub_profile_json(&b, fmt.tprintf("proj-agent-%d", i - 24), false, false, proj, "", fmt.tprintf("hp%d", i), i == SUB_N - 1 ? strings.to_string(long) : short)
		}
	}
	strings.write_string(&b, `],"archived":[`)
	for i in 0 ..< 3 {
		if i > 0 do strings.write_byte(&b, ',')
		sub_profile_json(&b, fmt.tprintf("old-%d", i), false, false, "", "", fmt.tprintf("ha%d", i), short, archived_ts = SUB_ARCHIVED_TS + i64(i))
	}
	strings.write_string(&b, `],"custom_files":[`)
	for i in 0 ..< 2 {
		if i > 0 do strings.write_byte(&b, ',')
		fmt.sbprintf(&b, `{{"harness":"claude","name":"native-%d","path":"/tmp/claude/agents/native-%d.md","scope_kind":"global","project_path":"","account":"default","format":"md","can_archive":true,"already_in_deckhand":false,"shadows":[],"bytes":300,"lines":12,"estimated_tokens":80}}`, i, i)
	}
	strings.write_string(&b, `],"templates":[{"id":"blank","title":"Blank","description":"An empty profile","mode":"writer","thinking":"","cross_provider":false,"tools":[],"skills":[],"mcp_servers":[]}]}`)
	return strings.to_string(b)
}

@(private = "file")
sub_load :: proc(proj: string) {
	atlas_subprof_apply(core.Result{ok = true, data = sub_fixture(proj)})
}

@(private = "file")
sub_find :: proc(slug: string) -> int {
	for p, i in atlas_page.subagent_profiles.profiles do if p.slug == slug do return i
	return -1
}

@(private = "file")
sub_box :: proc(name: string, idx := -1) -> (clay.BoundingBox, bool) {
	d := clay.GetElementData(idx >= 0 ? clay.ID(name, u32(idx)) : clay.ID(name))
	return d.boundingBox, d.found && d.boundingBox.height > 0
}

@(private = "file")
sub_within :: proc(b, v: clay.BoundingBox) -> bool {
	e :: 0.5
	return b.x >= v.x - e && b.y >= v.y - e && b.x + b.width <= v.x + v.width + e && b.y + b.height <= v.y + v.height + e
}

@(private = "file")
sub_lay :: proc(w, h: f32) -> clay.ClayArray(clay.RenderCommand) {
	for _ in 0 ..< 3 do _ = ui_layout(w, h)
	return ui_layout(w, h)
}

@(private = "file")
sub_texts :: proc(cmds_in: clay.ClayArray(clay.RenderCommand)) -> string {
	cmds := cmds_in
	b := strings.builder_make(context.temp_allocator)
	for i in 0 ..< cmds.length {
		rc := clay.RenderCommandArray_Get(&cmds, i)
		if rc.commandType != .Text do continue
		strings.write_string(&b, string(rc.renderData.text.stringContents.chars[:rc.renderData.text.stringContents.length]))
		strings.write_byte(&b, '\n')
	}
	return strings.to_string(b)
}

@(private = "file")
sub_key :: proc(k: sapp.Keycode, mods: u32 = 0) -> sapp.Event {
	return {type = .KEY_DOWN, key_code = k, modifiers = mods}
}

@(test)
settings_subagents_layout_measured :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, proj := sub_setup()
	frames0 := core.app_frames_called
	core.app_frames_called = max(frames0, 1)
	sp_rows.built = false
	defer {
		app.dpi = 1
		fonts_apply(theme_font_config(theme()), 1)
		core.app_frames_called = frames0
		sp_rows.built = false
		sub_teardown(base)
	}
	settings_page_open(.Subagents)
	core.inbox_drain()
	sub_load(proj)
	last := sub_find("proj-agent-5")
	if !testing.expect(t, last == SUB_N - 1, "the fixture") do return
	sizes := [4][2]f32{{2560, 1410}, {1440, 900}, {1000, 700}, {800, 600}}
	for scale in ([]f32{1, 2}) {
		app.dpi = scale
		fonts_apply(theme_font_config(theme()), scale)
		for sz in sizes {
			for sidebar in ([]bool{true, false}) {
				state.layout.left_open = sidebar
				where_ := fmt.tprintf("%.0fx%.0f scale %.0f sidebar %v", sz[0], sz[1], scale, sidebar)
				w, h := sz[0] * scale, sz[1] * scale
				win := clay.BoundingBox{0, 0, w, h}
				sp_md_back()
				sp_md_confirm_close()
				sp_sub.view_mode = .Form
				sp_sub_select_profile_idx(0, force = true)
				sub_lay(w, h)
				body, ok := sub_box("spbody")
				if !testing.expectf(t, ok, "%s: spbody", where_) do continue
				testing.expectf(t, !clay.GetScrollContainerData(clay.ID("spbody")).found && sub_within(body, win), "%s: the page body %v does not scroll", where_, body)
				row, rok := sub_box("sp_md_row")
				testing.expectf(t, rok && sub_within(row, body), "%s: the panes %v inside the body %v", where_, row, body)
				wide := row.width >= px(SP_MD_NARROW)
				lp, lok := sub_box("sp_md_listpane")
				testing.expectf(t, lok && lp.height <= h && sub_within(lp, body), "%s: the list pane %v fits", where_, lp)
				// the last profile picked (a click): narrow shows its detail alone
				settings_ex_click({kind = .Sub_Select_Profile, idx = last})
				sub_lay(w, h)
				dp, dok := sub_box("sp_md_detailpane")
				if !testing.expectf(t, dok, "%s: the detail", where_) do continue
				testing.expectf(t, dp.height <= h && sub_within(dp, body), "%s: the detail pane %v fits the body %v", where_, dp, body)
				if wide {
					r, rk := sub_box("sp_sub_prow", last)
					lv, _ := sub_box("sp_md_list", int(core.Setting_Section.Subagents))
					testing.expectf(t, rk && sub_within(r, lv), "%s: row 30 %v kept in view in %v", where_, r, lv)
				} else {
					_, still := sub_box("sp_md_listpane")
					bb, bok := sub_box("sp_md_back")
					testing.expectf(t, !still && bok && sub_within(bb, dp), "%s: narrow: the detail alone, with ← Back", where_)
				}
				// the header's buttons, even scrolled to the end of the form
				dsc := clay.GetScrollContainerData(sp_md_scroll_id(.Detail))
				testing.expectf(t, dsc.found, "%s: the detail scrolls on its own", where_)
				if sz[1] < 1000 do testing.expectf(t, dsc.contentDimensions.height > dsc.scrollContainerDimensions.height, "%s: the form scrolls in its pane", where_)
				if dsc.found do dsc.scrollPosition.y = -100000
				sub_lay(w, h)
				for id in ([]string{"sp_sub_save", "sp_sub_revert", "sp_sub_reset"}) {
					b, bok := sub_box(id)
					testing.expectf(t, bok && sub_within(b, dp) && sub_within(b, win), "%s: %s %v in view", where_, id, b)
				}
				// Delete…: its confirmation in the header, in view
				settings_ex_click({kind = .Sub_Reset_Start, idx = last})
				cmds := sub_lay(w, h)
				for id in ([]string{"sp_md_confirm", "sp_md_confirm_ok", "sp_md_confirm_no", "sp_sub_reset"}) {
					b, bok := sub_box(id)
					testing.expectf(t, bok && sub_within(b, body) && sub_within(b, win), "%s: %s %v in view with the confirmation open", where_, id, b)
				}
				if scale == 1 {
					sv, _ := sub_box("sp_sub_save")
					dl, _ := sub_box("sp_sub_reset")
					cf, _ := sub_box("sp_md_confirm_ok")
					fmt.printfln("[measure] %s: %s, detail pane h %.0f (body %.0f, window %.0f), Save y %.0f, Delete… y %.0f, confirm y %.0f, form h %.0f", where_, wide ? "wide" : "narrow", dp.height, body.height, h, sv.y, dl.y, cf.y, dsc.contentDimensions.height)
				}
				for p in audit(cmds, where_, w, h = h) do testing.expectf(t, false, "%s", p)
				sp_md_confirm_close()
				// the profile file: all 400 lines, last, in the detail's own scroll
				sp_sub.view_mode = .Raw
				sub_lay(w, h)
				xsc := clay.GetScrollContainerData(sp_md_scroll_id(.Detail))
				testing.expectf(t, xsc.found && xsc.contentDimensions.height > 400 * px(10), "%s: the whole file in the detail's scroll (%v)", where_, xsc.contentDimensions.height)
				testing.expectf(t, !clay.GetScrollContainerData(clay.ID("sp_sub_md")).found, "%s: the file has no scroll of its own", where_)
				if xsc.found do xsc.scrollPosition.y = -100000
				sub_lay(w, h)
				box, xok := sub_box("sp_sub_md")
				xdv, _ := sub_box("sp_md_detail", int(core.Setting_Section.Subagents))
				testing.expectf(t, xok && box.y + box.height <= xdv.y + xdv.height + 0.5 && xdv.y + xdv.height - (box.y + box.height) < px(SP_3), "%s: at the detail's end, the file %v ends it (%v)", where_, box, xdv)
				sp_sub.view_mode = .Form
			}
		}
	}
}

// ---- a fake separate core (a socketpair), as in ui_atlas_cases_test.odin ----

@(private = "file")
Sub_Harness :: struct {
	fds:          [2]posix.FD,
	sock_win:     cw.Sock_Transport,
	sock_core:    cw.Sock_Transport,
	saved_client: Client,
}

@(private = "file")
sub_begin :: proc(h: ^Sub_Harness) -> bool {
	if posix.socketpair(.UNIX, .STREAM, .IP, &h.fds) != .OK do return false
	heap := runtime.heap_allocator()
	h.saved_client = client
	client = {}
	client.attached = true
	client.main = sync.current_thread_id()
	client.results = make(map[string]core.Result, heap)
	client.abandoned = make(map[string]bool, heap)
	client.tab_facts_sent = make(map[u64]string, heap)
	cw.sock_open(&h.sock_win, h.fds[0])
	cw.sock_open(&h.sock_core, h.fds[1])
	client.sock = &h.sock_win
	return true
}

@(private = "file")
sub_end :: proc(h: ^Sub_Harness) {
	heap := runtime.heap_allocator()
	atlas_page_cleanup()
	cw.sock_destroy(&h.sock_win)
	cw.sock_destroy(&h.sock_core)
	for k, r in client.results {
		core.result_free(r)
		delete(k, heap)
	}
	delete(client.results)
	for k in client.abandoned do delete(k, heap)
	delete(client.abandoned)
	for k in client.pending do delete(k, heap)
	delete(client.pending)
	for _, v in client.tab_facts_sent do delete(v, heap)
	delete(client.tab_facts_sent)
	delete(client.facts_sent, heap)
	delete(client.focus_wait, heap)
	client = h.saved_client
}

// Every command the window sent since (drains them).
@(private = "file")
sub_sent :: proc(h: ^Sub_Harness) -> []string {
	out := make([dynamic]string, context.temp_allocator)
	for _ in 0 ..< 64 {
		cw.sock_wait(&h.sock_core, 20)
		f, err := cw.sock_recv(&h.sock_core, context.temp_allocator)
		if err != .None do break
		append(&out, strings.clone(string(f.payload), context.temp_allocator))
	}
	return out[:]
}

// The one command of type `want` among `sent` (its id and JSON; "" when none, or more than one).
@(private = "file")
sub_cmd :: proc(sent: []string, want: string) -> (id, payload: string) {
	needle := fmt.tprintf(`"type":"%s"`, want)
	n := 0
	for text in sent {
		if !strings.contains(text, needle) do continue
		n += 1
		payload = text
		if i := strings.index(text, `"id":"`); i >= 0 {
			rest := text[i + 6:]
			if e := strings.index_byte(rest, '"'); e >= 0 do id = rest[:e]
		}
	}
	if n != 1 do return "", ""
	return
}

@(private = "file")
sub_reply :: proc(h: ^Sub_Harness, id, result: string) {
	payload := fmt.tprintf(`{{"type":"result","id":"%s","result":{{%s}}}}`, id, result)
	_ = cw.sock_send(&h.sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)payload)
	_, _ = cw.sock_flush(&h.sock_core)
	client_io(50)
	_ = atlas_page_tick()
}

// Delete… on a custom profile: an inline confirmation that says where it goes, then
// subagent_profile_archive with its hash (never subagent_profile_delete); the toast only after the
// reply. A customized built-in offers Reset to default… instead, a stock one neither.
@(test)
settings_subagents_delete_archives_and_builtins_reset :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, proj := sub_setup()
	defer sub_teardown(base)
	settings_page_open(.Subagents) // before the fake core: the window opens it itself
	core.inbox_drain()
	sub_load(proj)
	h: Sub_Harness
	if !testing.expect(t, sub_begin(&h), "socketpair") do return
	defer sub_end(&h)
	W, H :: 1440, 900
	idx := sub_find("proj-agent-2")
	settings_ex_click({kind = .Sub_Select_Profile, idx = idx})
	sub_lay(W, H)
	_ = sub_sent(&h)
	settings_ex_click({kind = .Sub_Reset_Start, idx = idx})
	texts := sub_texts(sub_lay(W, H))
	testing.expect(t, strings.contains(texts, "Delete proj-agent-2? It moves to Archived; you can restore it."), "the confirmation says where it goes")
	toast_clear()
	settings_ex_click({kind = .Sub_Reset_Confirm, idx = idx})
	testing.expect(t, !sp_md_confirm_any(), "the confirmation closes")
	testing.expect_value(t, toast.text, "") // no toast before the reply
	sent := sub_sent(&h)
	id, cmd := sub_cmd(sent, "subagent_profile_archive")
	if testing.expectf(t, id != "", "subagent_profile_archive sent once: %v", sent) {
		for want in ([]string{`"role":"proj-agent-2"`, `"scope":"project"`, `"expected_hash":"hp26"`, `"archived":true`}) {
			testing.expectf(t, strings.contains(cmd, want), "%s in %s", want, cmd)
		}
		testing.expectf(t, strings.contains(cmd, fmt.tprintf(`"project_cwd":%q`, proj)), "the project in %s", cmd)
	}
	pid, _ := sub_cmd(sent, "subagent_profile_delete")
	testing.expect(t, pid == "" && !strings.contains(strings.join(sent, "\n", context.temp_allocator), "subagent_profile_delete"), "never subagent_profile_delete")
	testing.expect(t, sp_sub_busy(atlas_subprof_key(atlas_page.subagent_profiles.profiles[idx])), "Delete… off while it runs")
	sub_reply(&h, id, `"ok":true,"data":{"ok":true,"role":"proj-agent-2"}`)
	testing.expect_value(t, toast.text, "Deleted proj-agent-2. It's in Archived.")

	// a customized built-in: Reset to default…, no Delete…
	settings_ex_click({kind = .Sub_Select_Profile, idx = sub_find("worker")})
	texts = sub_texts(sub_lay(W, H))
	testing.expect(t, strings.contains(texts, "Reset to default…") && !strings.contains(texts, "Delete…"), "a customized built-in: Reset to default…")
	settings_ex_click({kind = .Sub_Reset_Start, idx = sub_find("worker")})
	testing.expect(t, sp_md_confirm_shown("reset") && !sp_md_confirm_shown("delete"), "Reset asks first")
	sp_md_confirm_close()
	// a stock built-in: neither
	settings_ex_click({kind = .Sub_Select_Profile, idx = sub_find("reviewer")})
	texts = sub_texts(sub_lay(W, H))
	testing.expect(t, !strings.contains(texts, "Reset to default…") && !strings.contains(texts, "Delete…"), "a stock built-in: nothing to reset or delete")
	_, rok := sub_box("sp_sub_save")
	testing.expect(t, rok, "Save stays in the header")
}

// The Archived filter lists the reply's archived profiles, each with its date; Restore sends
// subagent_profile_archive {archived: false} with the hash, Delete permanently… asks ("This can't
// be undone.") then sends subagent_profile_purge. A refusal toasts once, with core's text.
@(test)
settings_subagents_archived_restore_purge_refusal :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, proj := sub_setup()
	defer sub_teardown(base)
	settings_page_open(.Subagents) // before the fake core: the window opens it itself
	core.inbox_drain()
	sub_load(proj)
	h: Sub_Harness
	if !testing.expect(t, sub_begin(&h), "socketpair") do return
	defer sub_end(&h)
	W, H :: 1440, 900
	sub_lay(W, H)
	_, aok := sub_box("sp_sub_arow", 0)
	testing.expect(t, !aok, "All: no archived rows")
	settings_ex_click({kind = .Sub_Filter, idx = int(Sp_Sub_Filter.Archived)})
	testing.expect(t, sp_sub.sel_is_archived && sp_sub_archived_idx() == 0, "the Archived filter selects the first archived profile")
	texts := sub_texts(sub_lay(W, H))
	for i in 0 ..< 3 {
		_, ok := sub_box("sp_sub_arow", i)
		testing.expectf(t, ok, "archived row %d", i)
	}
	_, pok := sub_box("sp_sub_prow", 0)
	testing.expect(t, !pok, "Archived: no active rows")
	testing.expect(t, strings.contains(texts, "Archived Nov 14, 2023"), "the date it was archived")
	testing.expect(t, strings.contains(texts, "Archived (3)"), "the chip's count")
	for want in ([]string{"Restore", "Delete permanently…", "Reviews old-0 changes for risky edits", "deploy-check"}) {
		testing.expectf(t, strings.contains(texts, want), "the detail shows %q", want)
	}
	_ = sub_sent(&h)

	// Restore: refused by core (an active twin); one toast, core's words
	refusal := `An active profile named "old-1" exists: delete or rename it, or delete the archived copy permanently`
	settings_ex_click({kind = .Sub_Select_Archived, idx = 1})
	sub_lay(W, H)
	toast_clear()
	settings_ex_click({kind = .Sub_Restore, idx = 1})
	sent := sub_sent(&h)
	id, cmd := sub_cmd(sent, "subagent_profile_archive")
	if testing.expectf(t, id != "", "Restore sent once: %v", sent) {
		for want in ([]string{`"role":"old-1"`, `"expected_hash":"ha1"`, `"archived":false`}) do testing.expectf(t, strings.contains(cmd, want), "%s in %s", want, cmd)
	}
	testing.expect_value(t, toast.text, "")
	sub_reply(&h, id, fmt.tprintf(`"ok":false,"error":%q`, refusal))
	testing.expect_value(t, toast.text, refusal)
	testing.expect(t, toast.err, "an error toast")
	again := sub_sent(&h)
	rid, _ := sub_cmd(again, "subagent_profile_archive")
	testing.expect(t, rid == "", "nothing sent again")
	testing.expect_value(t, toast.text, refusal) // the refresh after it adds no second toast

	// Delete permanently…: asks, says it can't be undone, then purges
	settings_ex_click({kind = .Sub_Purge_Start})
	texts = sub_texts(sub_lay(W, H))
	testing.expectf(t, strings.contains(texts, "Permanently delete old-1? This can't be undone."), "the purge confirmation: %s", texts)
	b, bok := sub_box("sp_md_confirm_ok")
	d, _ := sub_box("sp_md_detailpane")
	testing.expect(t, bok && sub_within(b, d), "its button in the detail's header")
	settings_ex_click({kind = .Sub_Purge_Confirm, idx = 1})
	sent = sub_sent(&h)
	id, cmd = sub_cmd(sent, "subagent_profile_purge")
	if testing.expectf(t, id != "", "purge sent once: %v", sent) {
		testing.expectf(t, strings.contains(cmd, `"role":"old-1"`) && strings.contains(cmd, `"scope":"global"`), "its profile: %s", cmd)
	}
	sub_reply(&h, id, `"ok":true,"data":{"ok":true,"role":"old-1"}`)
	testing.expect_value(t, toast.text, "Deleted old-1 permanently")

	// Restore that core accepts
	settings_ex_click({kind = .Sub_Restore, idx = 2})
	id, _ = sub_cmd(sub_sent(&h), "subagent_profile_archive")
	sub_reply(&h, id, `"ok":true,"data":{"ok":true,"role":"old-2"}`)
	testing.expect_value(t, toast.text, "Restored old-2")
}

// The Projects picker is the shared one (sp_project_options): a folder that's gone is left out,
// the empty choice reads "All projects".
@(test)
settings_subagents_projects_picker :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, proj := sub_setup()
	defer sub_teardown(base)
	defer picker_close(cancelled = true)
	append(&state.projects, core.Project{id = 2, group = .Projects, cwd = fmt.aprintf("%s/code/gone", base), label = strings.clone("gone"), missing = true})
	other := fmt.aprintf("%s/code/other", base)
	os.make_directory_all(fmt.tprintf("%s/.git", other))
	append(&state.projects, core.Project{id = 3, group = .Projects, cwd = other, label = strings.clone("other")})
	settings_page_open(.Subagents)
	core.inbox_drain()
	sub_load(proj)
	settings_ex_click({kind = .Sub_Select_Profile, idx = sub_find("custom-01")})
	sub_lay(1440, 900)
	settings_ex_click({kind = .Sub_Projects_Pick})
	if !testing.expect(t, picker.open, "the picker opens") do return
	testing.expect_value(t, picker.empty_all_label, "All projects")
	want := sp_project_options(sp_sub.draft.projects[:])
	testing.expect_value(t, len(picker.options), len(want))
	if len(picker.options) == len(want) {
		for o, i in picker.options {
			testing.expect_value(t, o.id, want[i].id)
			testing.expect_value(t, o.label, want[i].label)
		}
	}
	for o in picker.options do testing.expectf(t, !strings.has_suffix(o.id, "/gone"), "a gone folder left out: %s", o.id)
}

// Esc closes the confirmation (Delete…, and the unsaved-changes question, keeping the draft),
// then Settings; ↑/↓ select the next row; ⌘F goes to the list's filter; narrow: ← Back.
@(test)
settings_subagents_keys :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, proj := sub_setup()
	defer sub_teardown(base)
	settings_page_open(.Subagents)
	core.inbox_drain()
	sub_load(proj)
	W, H :: 1440, 900
	a := sub_find("custom-03")
	settings_ex_click({kind = .Sub_Select_Profile, idx = a})
	sub_lay(W, H)
	esc := sub_key(.ESCAPE)
	settings_ex_click({kind = .Sub_Reset_Start, idx = a})
	sub_lay(W, H)
	testing.expect(t, sp_md_confirm_shown("delete"), "Delete… asks")
	testing.expect(t, settings_page_key(&esc), "Esc taken")
	testing.expect(t, !sp_md_confirm_any(), "Esc cancels the confirmation")
	testing.expect(t, settings_page_shown() && spage.section == .Subagents, "Settings stays")
	testing.expect_value(t, sp_sub.draft.role, "custom-03")

	// unsaved changes, another row: the question; Esc keeps the draft
	tf_set(&sp_sub.draft.desc_field, "Edited")
	sub_lay(W, H)
	_, sok := sub_box("sp_sub_save")
	testing.expect(t, sok && sp_sub_draft_dirty(), "Save on with changes")
	settings_ex_click({kind = .Sub_Select_Profile, idx = sub_find("custom-04")})
	sub_lay(W, H)
	testing.expect(t, sp_md_confirm_shown("discard") && sp_sub.pending_switch_active, "the unsaved-changes question")
	settings_page_key(&esc)
	sub_lay(W, H)
	testing.expect(t, !sp_sub.pending_switch_active && sp_sub.draft.role == "custom-03" && tf_text(&sp_sub.draft.desc_field) == "Edited", "Esc: the draft kept")
	settings_ex_click({kind = .Sub_Form_Revert})
	testing.expect(t, !sp_sub_draft_dirty(), "Revert")

	// ↑/↓ step through the list as shown
	down, up := sub_key(.DOWN), sub_key(.UP)
	settings_page_key(&down)
	testing.expect_value(t, sp_sub.draft.role, "custom-04")
	settings_page_key(&up)
	settings_page_key(&up)
	testing.expect_value(t, sp_sub.draft.role, "custom-02")
	// ⌘F: the list's filter
	state.focus_widget = "settings_page"
	cmd_f := sub_key(.F, sapp.MODIFIER_SUPER)
	testing.expect(t, widget_event(&cmd_f), "⌘F taken")
	testing.expect(t, spage.active_field == &sp_sub.search_field, "⌘F: the filter")
	sp_clear_active_field()
	state.focus_widget = ""

	// narrow: the list, a row, its detail with ← Back, Esc back to the list
	sp_md_back()
	sub_lay(800, 600)
	_, lok := sub_box("sp_md_listpane")
	testing.expect(t, lok, "narrow: the list")
	settings_ex_click({kind = .Sub_Select_Profile, idx = sub_find("custom-05")})
	sub_lay(800, 600)
	_, dok := sub_box("sp_md_detailpane")
	_, bok := sub_box("sp_md_back")
	testing.expect(t, dok && bok, "narrow: the detail, ← Back")
	settings_page_key(&esc)
	sub_lay(800, 600)
	_, lok = sub_box("sp_md_listpane")
	testing.expect(t, lok && sp_sub.draft.role == "custom-05", "Esc: back to the list, the row kept")
	// + New subagent shows in the detail; Esc closes it
	settings_ex_click({kind = .Sub_New_Toggle})
	sp_clear_active_field()
	sub_lay(800, 600)
	_, nok := sub_box("sp_sub_new_ok")
	testing.expect(t, nok, "New: Create in the header")
	settings_page_key(&esc)
	testing.expect(t, !sp_sub.new_open, "Esc closes New")
}

// A row picked closes + New subagent and Adopt all… (else they kept the detail); unsaved changes
// ask in the detail wherever the pick comes from (a click with New open, ↑/↓ in a narrow list, a
// Settings search result), and a narrow window shows it. A selected profile gone (deleted) falls
// back to the first row of the list as filtered, not of another filter.
@(test)
settings_subagents_pick_and_fallback :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, proj := sub_setup()
	defer sub_teardown(base)
	settings_page_open(.Subagents)
	core.inbox_drain()
	sub_load(proj)
	W, H :: 1440, 900
	esc := sub_key(.ESCAPE)
	settings_ex_click({kind = .Sub_Select_Profile, idx = sub_find("custom-03")})
	sub_lay(W, H)
	settings_ex_click({kind = .Sub_New_Toggle})
	sp_clear_active_field()
	sub_lay(W, H)
	settings_ex_click({kind = .Sub_Select_Profile, idx = sub_find("custom-04")})
	testing.expect(t, !sp_sub.new_open, "a pick closes New")
	sub_lay(W, H)
	testing.expect_value(t, sp_sub.draft.role, "custom-04")
	settings_ex_click({kind = .Sub_Adopt_All_Start})
	sub_lay(W, H)
	testing.expect(t, sp_sub.adopt_all_open, "Adopt all open")
	settings_ex_click({kind = .Sub_Select_Profile, idx = sub_find("custom-05")})
	testing.expect(t, !sp_sub.adopt_all_open, "a pick closes Adopt all")
	sub_lay(W, H)
	testing.expect_value(t, sp_sub.draft.role, "custom-05")

	asked :: proc(t: ^testing.T, what: string, w, h: f32, loc := #caller_location) {
		cmds := sub_lay(w, h)
		testing.expect(t, sp_md_confirm_shown("discard") && sp_sub.pending_switch_active, what, loc = loc)
		testing.expect_value(t, sp_sub.draft.role, "custom-05", loc = loc)
		testing.expect(t, strings.contains(sub_texts(cmds), "Discard"), what, loc = loc)
		_, shown := sub_box("sp_md_confirm")
		testing.expect(t, shown, what, loc = loc)
	}
	tf_set(&sp_sub.draft.desc_field, "Edited")
	sub_lay(W, H)
	// New open, then a row: New closes, the question stays through the next layouts
	settings_ex_click({kind = .Sub_New_Toggle})
	sp_clear_active_field()
	sub_lay(W, H)
	settings_ex_click({kind = .Sub_Select_Profile, idx = sub_find("custom-06")})
	asked(t, "New: asked", W, H)
	settings_page_key(&esc)
	// narrow, the list shown: ↓ asks, and the detail shows the question
	sp_md_back()
	sub_lay(800, 600)
	down := sub_key(.DOWN)
	settings_page_key(&down)
	asked(t, "narrow ↓: asked", 800, 600)
	testing.expect(t, sp_md_showing_detail(), "narrow: the detail")
	settings_page_key(&esc)
	// a Settings search result
	settings_ex_click({kind = .Search_Jump_Subagent, idx = sub_find("custom-07")})
	asked(t, "search: asked", 800, 600)
	settings_page_key(&esc)
	settings_ex_click({kind = .Sub_Form_Revert})

	// the selected project profile deleted: the Project filter's first row, not worker
	sp_sub.filter = .Project
	settings_ex_click({kind = .Sub_Select_Profile, idx = sub_find("proj-agent-2")})
	sub_lay(W, H)
	sp_sections_set_str(&sp_sub.sel_key, "gone/proj-agent-x")
	sub_lay(W, H)
	testing.expect(t, strings.has_prefix(sp_sub.draft.role, "proj-agent-"), "within the filter")
	sp_sub.filter = .All
}

// A scope saved at a linked worktree's path names the repo, as the project picker does, not the
// worktree's folder: in the form's Projects row and in an archived profile's facts.
@(test)
settings_subagents_scope_names_the_repo :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, proj := sub_setup()
	defer sub_teardown(base)
	repo := fmt.tprintf("%s/org/app", base)
	wt := fmt.tprintf("%s/org/app-wt/fix-x", base)
	gitdir := fmt.tprintf("%s/.git/worktrees/fix-x", repo)
	os.make_directory_all(gitdir)
	os.make_directory_all(wt)
	_ = os.write_entire_file(fmt.tprintf("%s/.git", wt), transmute([]u8)fmt.tprintf("gitdir: %s\n", gitdir))
	_ = os.write_entire_file(fmt.tprintf("%s/commondir", gitdir), transmute([]u8)string("../..\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/gitdir", gitdir), transmute([]u8)fmt.tprintf("%s/.git\n", wt))
	if !testing.expect_value(t, sp_project_name(core.scope_canonical_project(wt)), "app") do return
	settings_page_open(.Subagents)
	core.inbox_drain()
	sub_load(proj)
	W, H :: 1440, 900
	scoped := []string{wt}
	i := sub_find("custom-03")
	atlas_page.subagent_profiles.profiles[i].projects = scoped
	atlas_page.subagent_profiles.archived[0].projects = scoped
	settings_ex_click({kind = .Sub_Select_Profile, idx = i})
	texts := sub_texts(sub_lay(W, H))
	testing.expect(t, strings.contains(texts, "\napp\n"), "the form: app")
	testing.expect(t, !strings.contains(texts, "fix-x"), "the form: not fix-x")
	settings_ex_click({kind = .Sub_Select_Archived, idx = 0})
	texts = sub_texts(sub_lay(W, H))
	testing.expect(t, strings.contains(texts, "\napp\n"), "archived: app")
	testing.expect(t, !strings.contains(texts, "fix-x"), "archived: not fix-x")
	atlas_page.subagent_profiles.profiles[i].projects = nil
	atlas_page.subagent_profiles.archived[0].projects = nil
}
