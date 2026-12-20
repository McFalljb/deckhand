package core

// Unit tests for mtime-cached memory_snapshot, memory_list pagination/filtering/redaction/64KB cap,
// warm 5,000-entry performance, and virtualized visible-window bounds.

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:testing"
import "core:time"
import "core:unicode/utf8"
import jg "../jsonguard"

@(private = "file")
ms_test_mu: sync.Mutex

@(private = "file")
ms_test_dir :: proc(name: string) -> string {
	tmp := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
	if tmp == "" do tmp = "/tmp"
	d := fmt.tprintf("%s/deckhand-ms-%s-%d", tmp, name, os.get_pid())
	os.remove_all(d)
	os.make_directory_all(d)
	return strings.trim_right(d, "/")
}

@(private = "file")
ms_parse_obj :: proc(t: ^testing.T, data: string) -> (json.Object, bool) {
	v, err := jg.parse(transmute([]u8)data, .JSON, true, context.temp_allocator)
	testing.expectf(t, err == nil, "parse json failed: %v (%s)", err, data)
	if err != nil do return nil, false
	o, ok := v.(json.Object)
	testing.expect(t, ok, "expected json object")
	return o, ok
}

@(private = "file")
ms_str :: proc(o: json.Object, key: string) -> string {
	if s, ok := o[key].(json.String); ok do return string(s)
	return ""
}

@(private = "file")
ms_int :: proc(o: json.Object, key: string) -> int {
	if n, ok := o[key].(json.Integer); ok do return int(n)
	return 0
}

@(private = "file")
ms_bool :: proc(o: json.Object, key: string) -> bool {
	if b, ok := o[key].(json.Boolean); ok do return bool(b)
	return false
}

@(test)
memory_snapshot_list_filter_pagination_redaction_and_no_abs_paths :: proc(t: ^testing.T) {
	sync.lock(&mw_test_mu)
	defer sync.unlock(&mw_test_mu)

	root := ms_test_dir("list")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	os.make_directory_all(ddir)
	os.make_directory_all(fmt.tprintf("%s/memory/recall", notes))

	old_state := state
	old_cooldown := memory_sync_cooldown
	old_data_env := os.get_env("DECKHAND_DATA_DIR", context.temp_allocator)
	os.set_env("DECKHAND_DATA_DIR", ddir)
	memory_sync_cooldown = 0
	memory_sync_reset()
	memory_snapshot_reset_for_test()
	ledger_reset(ddir)
	defer {
		memory_snapshot_reset_for_test()
		memory_sync_reset()
		ledger_reset()
		memory_sync_cooldown = old_cooldown
		state = old_state
		if old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
	}

	state = {}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true
	state.settings.dial_atlas_memory = .Balanced

	// Seed files directly, including an out-of-band secret-shaped string to verify redaction on read.
	user_line := "- [kind:preference v:1 src:user] Prefers concise diffs <!-- ^mem_11111111 -->"
	mem_line := "- [kind:fact v:2 src:agent locked project:deckhand] Uses Odin core with sk-proj-ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567890 <!-- ^mem_22222222 -->"
	rec_pref_line := "- [kind:preference v:1 src:agent] Recall preference alpha <!-- ^mem_33333333 -->"
	rec_lesson_line := "- [kind:lesson v:1 src:agent] Always run tests before PR <!-- ^mem_44444444 -->"

	_ = os.write_entire_file(fmt.tprintf("%s/memory/USER.md", notes), transmute([]u8)fmt.tprintf("# User\n%s\n", user_line))
	_ = os.write_entire_file(fmt.tprintf("%s/memory/recall/fact.md", notes), transmute([]u8)fmt.tprintf("%s\n", mem_line))
	_ = os.write_entire_file(fmt.tprintf("%s/memory/recall/preference.md", notes), transmute([]u8)fmt.tprintf("%s\n", rec_pref_line))
	_ = os.write_entire_file(fmt.tprintf("%s/memory/recall/lesson.md", notes), transmute([]u8)fmt.tprintf("%s\n", rec_lesson_line))

	ui := Caller{kind = .UI}

	testing.expect(t, tk_write(fmt.tprintf("%s/memory/MEMORY.md", notes), "- [kind:fact v:1 src:user] retired <!-- ^mem_fefefefe -->\n"))
	// 1. Cold read: loads existing files from disk, redacts secret, emits relative paths only.
	r1 := run_command(Memory_List{limit = 50}, ui)
	testing.expectf(t, r1.ok, "memory_list failed: %s", r1.error)
	testing.expect(t, !strings.contains(r1.data, root), "memory_list must never expose raw absolute root path")
	testing.expect(t, !strings.contains(r1.data, notes), "memory_list must never expose raw absolute notes path")
	testing.expect(t, !strings.contains(r1.data, "sk-proj-ABCDEFGHIJKLMNOPQRSTUVWXYZ"), "memory_list must redact secrets")

	testing.expect(t, !strings.contains(r1.data, "mem_fefefefe"))
	reads_after_cold := memory_snapshot_disk_reads_for_test()
	testing.expect(t, reads_after_cold == 4, fmt.tprintf("expected 4 disk reads for 4 active files, got %d", reads_after_cold))

	o1, ok1 := ms_parse_obj(t, r1.data)
	testing.expect(t, ok1)
	testing.expect_value(t, ms_int(o1, "total"), 4)
	testing.expect_value(t, ms_bool(o1, "has_more"), false)

	items1, iok1 := o1["items"].(json.Array)
	testing.expect(t, iok1 && len(items1) == 4)
	if len(items1) == 4 {
		it0 := items1[0].(json.Object)
		testing.expect_value(t, ms_str(it0, "id"), "mem_11111111")
		testing.expect_value(t, ms_str(it0, "file"), "memory/USER.md")
		testing.expect_value(t, ms_int(it0, "line"), 2) // line 1 is "# User"
		testing.expect_value(t, ms_int(it0, "line_chars"), utf8.rune_count_in_string(user_line) + 1)

		it1 := items1[1].(json.Object)
		testing.expect_value(t, ms_str(it1, "id"), "mem_22222222")
		testing.expect_value(t, ms_str(it1, "file"), "memory/recall/fact.md")
		testing.expect_value(t, ms_int(it1, "line"), 1)
		testing.expect_value(t, ms_bool(it1, "locked"), true)
		testing.expect_value(t, ms_str(it1, "project"), "deckhand")
		testing.expect_value(t, ms_str(it1, "source"), "agent")
	}

	caps, cok := o1["capacities"].(json.Object)
	testing.expect(t, cok)
	testing.expect_value(t, ms_int(caps, "user_cap"), MEMORY_USER_CAP)
	testing.expect_value(t, ms_int(caps, "memory_cap"), 0)
	testing.expect(t, ms_int(caps, "user_used") > 0)
	testing.expect(t, ms_int(caps, "memory_used") == 0)

	// 2. Warm read: 0 additional disk reads!
	r_warm := run_command(Memory_List{tier = "loaded"}, ui)
	testing.expect(t, r_warm.ok)
	testing.expect_value(t, memory_snapshot_disk_reads_for_test(), reads_after_cold)
	ow, _ := ms_parse_obj(t, r_warm.data)
	testing.expect_value(t, ms_int(ow, "total"), 1)

	// 3. Kind filters: "user", "lesson"
	r_u := run_command(Memory_List{kind = "user"}, ui)
	testing.expect(t, r_u.ok)
	ou, _ := ms_parse_obj(t, r_u.data)
	testing.expect_value(t, ms_int(ou, "total"), 1)

	r_l := run_command(Memory_List{kind = "lesson"}, ui)
	testing.expect(t, r_l.ok)
	ol, _ := ms_parse_obj(t, r_l.data)
	testing.expect_value(t, ms_int(ol, "total"), 1)

	// 4. Cursor pagination (limit = 2, offset-based pos:<N> cursor)
	p1 := run_command(Memory_List{limit = 2}, ui)
	testing.expect(t, p1.ok)
	op1, _ := ms_parse_obj(t, p1.data)
	testing.expect_value(t, ms_int(op1, "total"), 4)
	testing.expect_value(t, ms_bool(op1, "has_more"), true)
	cur1 := ms_str(op1, "next_cursor")
	testing.expect_value(t, cur1, "pos:2")

	p2 := run_command(Memory_List{after = cur1, limit = 2}, ui)
	testing.expect(t, p2.ok)
	op2, _ := ms_parse_obj(t, p2.data)
	testing.expect_value(t, ms_bool(op2, "has_more"), false)
	items_p2 := op2["items"].(json.Array)
	testing.expect_value(t, len(items_p2), 2)
	if len(items_p2) == 2 {
		testing.expect_value(t, ms_str(items_p2[0].(json.Object), "id"), "mem_33333333")
		testing.expect_value(t, ms_str(items_p2[1].(json.Object), "id"), "mem_44444444")
	}

	// 5. Write-through update via memory_write: immediately visible with 0 extra disk reads!
	rw := run_command(Memory_Write{op = "add", target = "recall", kind = "project", text = "New write-through project note"}, ui)
	testing.expectf(t, rw.ok, "memory_write failed: %s", rw.error)
	r_after_w := run_command(Memory_List{kind = "project"}, ui)
	testing.expect(t, r_after_w.ok)
	testing.expect_value(t, memory_snapshot_disk_reads_for_test(), reads_after_cold)
	oaw, _ := ms_parse_obj(t, r_after_w.data)
	testing.expect_value(t, ms_int(oaw, "total"), 1)

	// 6. Out-of-band edit detected after recheck interval expires (only changed file re-read).
	oob_line := "- [kind:fact v:1 src:user] Out-of-band edit detected <!-- ^mem_55555555 -->\n"
	_ = os.write_entire_file(fmt.tprintf("%s/memory/recall/preference.md", notes), transmute([]u8)fmt.tprintf("%s\n%s", rec_pref_line, oob_line))
	memory_snapshot_expire_recheck_for_test()
	r_oob := run_command(Memory_List{tier = "recall"}, ui)
	testing.expect(t, r_oob.ok)
	testing.expect(t, strings.contains(r_oob.data, "mem_55555555"), "out-of-band edit should be visible after recheck")
	testing.expect_value(t, memory_snapshot_disk_reads_for_test(), reads_after_cold + 1)
}

@(test)
memory_snapshot_payload_64kb_cap :: proc(t: ^testing.T) {
	sync.lock(&mw_test_mu)
	defer sync.unlock(&mw_test_mu)

	root := ms_test_dir("cap64k")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	os.make_directory_all(ddir)
	os.make_directory_all(fmt.tprintf("%s/memory/recall", notes))

	old_state := state
	old_data_env := os.get_env("DECKHAND_DATA_DIR", context.temp_allocator)
	os.set_env("DECKHAND_DATA_DIR", ddir)
	memory_snapshot_reset_for_test()
	defer {
		memory_snapshot_reset_for_test()
		state = old_state
		if old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
	}

	state = {}
	state.settings.home_dir = notes

	// Write 100 entries with ~700-byte text each (total serialized JSON > 140 KB if uncapped).
	body_pad := strings.repeat("abcdefghij ", 65, context.temp_allocator)
	b := strings.builder_make(context.temp_allocator)
	for i in 0 ..< 100 {
		fmt.sbprintf(&b, "- [kind:fact v:1 src:agent] Entry %03d %s <!-- ^mem_%08x -->\n", i, body_pad, i + 1)
	}
	_ = os.write_entire_file(fmt.tprintf("%s/memory/recall/fact.md", notes), transmute([]u8)strings.to_string(b))

	ui := Caller{kind = .UI}
	r := run_command(Memory_List{limit = 100}, ui)
	testing.expectf(t, r.ok, "memory_list failed: %s", r.error)
	testing.expectf(t, len(r.data) <= MEMORY_LIST_MAX_JSON_BYTES, "payload %d exceeded 64 KB cap", len(r.data))

	o, ok := ms_parse_obj(t, r.data)
	testing.expect(t, ok)
	testing.expect_value(t, ms_int(o, "total"), 100)
	testing.expect_value(t, ms_bool(o, "has_more"), true)
	cur := ms_str(o, "next_cursor")
	testing.expect(t, cur != "", "expected non-empty next_cursor when 64 KB cap truncates page")
	items := o["items"].(json.Array)
	testing.expect(t, len(items) > 0 && len(items) < 100, fmt.tprintf("expected partial page due to 64 KB cap, got %d items", len(items)))

	// Following cursor yields next page also <= 64 KB.
	r2 := run_command(Memory_List{after = cur, limit = 100}, ui)
	testing.expect(t, r2.ok && len(r2.data) <= MEMORY_LIST_MAX_JSON_BYTES)
}

@(test)
memory_snapshot_warm_perf_5000_entries_and_virtualization :: proc(t: ^testing.T) {
	sync.lock(&mw_test_mu)
	defer sync.unlock(&mw_test_mu)

	root := ms_test_dir("perf5k")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	os.make_directory_all(ddir)
	os.make_directory_all(fmt.tprintf("%s/memory/recall", notes))

	old_state := state
	old_data_env := os.get_env("DECKHAND_DATA_DIR", context.temp_allocator)
	os.set_env("DECKHAND_DATA_DIR", ddir)
	memory_snapshot_reset_for_test()
	defer {
		memory_snapshot_reset_for_test()
		state = old_state
		if old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
	}

	state = {}
	state.settings.home_dir = notes

	b := strings.builder_make(context.temp_allocator)
	for i in 0 ..< 5000 {
		fmt.sbprintf(&b, "- [kind:fact v:1 src:agent] Concise recall entry number %d for perf check <!-- ^mem_%08x -->\n", i, i + 1)
	}
	_ = os.write_entire_file(fmt.tprintf("%s/memory/recall/fact.md", notes), transmute([]u8)strings.to_string(b))

	ui := Caller{kind = .UI}

	// Warm the snapshot cache once (baseline cold CPU time in this process).
	t_cold0 := thread_cpu_now()
	r_cold := run_command(Memory_List{limit = 100}, ui)
	cold_cpu := thread_cpu_since(t_cold0)
	testing.expectf(t, r_cold.ok, "cold memory_list failed: %s", r_cold.error)
	reads_after_cold := memory_snapshot_disk_reads_for_test()
	testing.expect(t, reads_after_cold > 0, "cold memory_list must read from disk")

	// Measure warm memory_list for 100 rows out of 5,000 entries: CPU time, best of 5.
	best_warm := time.Duration(1 << 62)
	r_warm: Result
	for _ in 0 ..< 5 {
		t0 := thread_cpu_now()
		r_warm = run_command(Memory_List{limit = 100}, ui)
		best_warm = min(best_warm, thread_cpu_since(t0))
		testing.expect(t, r_warm.ok)
		testing.expect_value(t, memory_snapshot_disk_reads_for_test(), reads_after_cold)
	}
	ow, _ := ms_parse_obj(t, r_warm.data)
	testing.expect_value(t, ms_int(ow, "total"), 5000)
	testing.expect_value(t, len(ow["items"].(json.Array)), 100)
	// Same-process ratio against cold baseline: warm cached path must stay far faster than a cold
	// disk parse regardless of runner speed, while perf_expect enforces the strict 10 ms budget.
	testing.expectf(t, best_warm * 3 <= cold_cpu, "warm memory_list (%v) was not >=3x faster than cold (%v)", best_warm, cold_cpu)
	perf_expect(t, "memory_snapshot_warm_perf_5000: warm memory_list (100/5000), best of 5", best_warm, 10 * time.Millisecond)

	// Virtualization check: 5,000 rows at 30px height in a 600px viewport must emit <= 40 visible rows at any scroll offset.
	for sc in ([4]f32{0, 15_000, 75_000, 1e9}) {
		first, last, _ := files_visible(5000, sc, 600, 30)
		visible := last - first
		testing.expectf(t, visible > 0 && visible <= 40, "expected <= 40 visible rows for 5,000 entries at scroll %.0f, got %d", sc, visible)
	}
}

@(test)
memory_snapshot_cursor_survives_delete_and_v9_line_chars :: proc(t: ^testing.T) {
	sync.lock(&mw_test_mu)
	defer sync.unlock(&mw_test_mu)

	root := ms_test_dir("curdel")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	os.make_directory_all(ddir)
	os.make_directory_all(fmt.tprintf("%s/memory/recall", notes))

	old_state := state
	old_cooldown := memory_sync_cooldown
	old_data_env := os.get_env("DECKHAND_DATA_DIR", context.temp_allocator)
	os.set_env("DECKHAND_DATA_DIR", ddir)
	memory_sync_cooldown = 0
	memory_sync_reset()
	memory_snapshot_reset_for_test()
	ledger_reset(ddir)
	defer {
		memory_snapshot_reset_for_test()
		memory_sync_reset()
		ledger_reset()
		memory_sync_cooldown = old_cooldown
		state = old_state
		if old_data_env != "" do os.set_env("DECKHAND_DATA_DIR", old_data_env)
		else do os.unset_env("DECKHAND_DATA_DIR")
	}

	state = {}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true

	l1 := "- [kind:fact v:9 src:agent] Entry one with v9 rollover <!-- ^mem_aaaa0001 -->"
	l2 := "- [kind:fact v:1 src:agent] Entry two to delete <!-- ^mem_aaaa0002 -->"
	l3 := "- [kind:fact v:1 src:agent] Entry three remains <!-- ^mem_aaaa0003 -->"
	l4 := "- [kind:fact v:1 src:agent] Entry four remains <!-- ^mem_aaaa0004 -->"
	_ = os.write_entire_file(
		fmt.tprintf("%s/memory/recall/fact.md", notes),
		transmute([]u8)fmt.tprintf("%s\n%s\n%s\n%s\n", l1, l2, l3, l4),
	)

	ui := Caller{kind = .UI}

	// Page 1 (limit=2): verify v:9 line_chars accounts for v:9 -> v:10 digit rollover (+1 char).
	p1 := run_command(Memory_List{limit = 2}, ui)
	testing.expectf(t, p1.ok, "p1 failed: %s", p1.error)
	op1, _ := ms_parse_obj(t, p1.data)
	cur := ms_str(op1, "next_cursor")
	testing.expect_value(t, cur, "pos:2")
	it0 := op1["items"].(json.Array)[0].(json.Object)
	expected_v10_line := "- [kind:fact v:10 src:agent] Entry one with v9 rollover <!-- ^mem_aaaa0001 -->"
	testing.expect_value(t, ms_int(it0, "line_chars"), utf8.rune_count_in_string(expected_v10_line) + 1)

	// Archive the last item of page 1 (mem_aaaa0002) BEFORE requesting page 2.
	ra := run_command(Memory_Curate{op = "archive", id = "mem_aaaa0002", version = 1}, ui)
	testing.expectf(t, ra.ok, "archive failed: %s", ra.error)

	// Offset cursor "pos:2" still advances cleanly to remaining tail without returning empty/stale!
	p2 := run_command(Memory_List{after = cur, limit = 2}, ui)
	testing.expectf(t, p2.ok, "p2 failed: %s", p2.error)
	op2, _ := ms_parse_obj(t, p2.data)
	testing.expect_value(t, ms_bool(op2, "stale_cursor"), false)
	items2 := op2["items"].(json.Array)
	testing.expect(t, len(items2) >= 1, "offset cursor must still return remaining items after page-1 delete")

	// Legacy entry-id cursor for deleted item reports stale_cursor=true instead of silent empty end.
	p_stale := run_command(Memory_List{after = "mem_aaaa0002", limit = 2}, ui)
	testing.expect(t, p_stale.ok)
	os_obj, _ := ms_parse_obj(t, p_stale.data)
	testing.expect_value(t, ms_bool(os_obj, "stale_cursor"), true)
	testing.expect_value(t, ms_bool(os_obj, "has_more"), false)
}
