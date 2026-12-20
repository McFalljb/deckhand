package core

// Local-only curation mutations for Atlas v2.2 "What Atlas knows" (`memory_curate`).
//
// Command: `memory_curate {op, id, version, to?}` (`who = .User_Here` ONLY — refused for paired
// browsers, remote hubs, agents, and scripts).
//
// Operations:
//   - "lock" / "unlock": flips ONLY the `locked` flag and bumps `version + 1`, strictly preserving
//     `text`, `kind`, `project`, and `source` (`src:` provenance).
//   - "archive": refuses locked entries; moves entry to ARCHIVE.md WITHOUT touching FORGOTTEN.md.
//   - "forget":  refuses locked entries; moves entry to ARCHIVE.md AND appends to FORGOTTEN.md.
//   - "move":    moves entry to `to` ("user" | "recall") keeping the same `id`, bumping
//     `version + 1`, preserving `source`, `project`, `kind`, `locked`, and `text`; runs write
//     security scan + FORGOTTEN.md check; refuses honestly with `{code:"capacity", cur, next, cap,
//     over_by}` (leaving BOTH files unchanged) if destination Loaded cap would be exceeded; writes
//     destination atomically BEFORE trimming source, records in ledger, updates `memory_snapshot`
//     write-through, and bumps `memory_sync_gen`.

import "core:fmt"
import "core:strings"
import "core:sync"
import "core:unicode/utf8"

Memory_Curate :: struct {
	op:      string,                // "lock", "unlock", "archive", "forget", "move"
	id:      string,                // mem_...
	version: int    `cmd:"nonneg"`, // compare-and-swap version (> 0)
	to:      string `cmd:"omit"`,   // required for op="move": "user", "recall"
	confirm: string `cmd:"omit,red=token"`,
}

@(private = "file")
memory_curate_ok_result :: proc(
	op, id: string,
	version: int,
	tier, target, rel_in_mem: string,
	locked, archived, forgotten: bool,
	chars: int,
	change_id: u64,
) -> Result {
	rel_file := fmt.tprintf("memory/%s", rel_in_mem)
	b := strings.builder_make(context.temp_allocator)
	strings.write_byte(&b, '{')
	strings.write_string(&b, `"op":`); json_quote(&b, op)
	strings.write_string(&b, `,"id":`); json_quote(&b, id)
	fmt.sbprintf(&b, `,"version":%d`, version)
	strings.write_string(&b, `,"tier":`); json_quote(&b, tier)
	strings.write_string(&b, `,"target":`); json_quote(&b, target)
	strings.write_string(&b, `,"file":`); json_quote(&b, rel_file)
	fmt.sbprintf(&b, `,"locked":%v,"archived":%v,"forgotten":%v,"chars":%d,"change_id":%d}}`,
		locked, archived, forgotten, chars, change_id)
	return {ok = true, data = strings.to_string(b)}
}

// A migration card already holds memory_write_mu. Prepare only the move,
// against the output of preceding moves, with the same checks as the command.
@(private = "package")
Memory_Prepared_Move :: struct {
	projected: map[string]string,
	edits:     []Ledger_File_Edit,
	primary:   int,
}

memory_curate_apply :: proc(c: Memory_Curate, caller: Caller, move: ^Memory_Prepared_Move = nil) -> (Result, bool) {
	// Defense-in-depth: command_table also enforces who = .User_Control (local Mac user or local non-job Atlas).
	if !caller_is_local_user_or_control(caller) {
		return fail("memory_curate is local Mac only"), false
	}

	op := strings.to_lower(strings.trim_space(c.op), context.temp_allocator)
	switch op {
	case "lock", "unlock", "archive", "forget", "move":
	case:
		return fail("op must be lock, unlock, archive, forget, or move"), false
	}

	id_req := strings.trim_space(c.id)
	if !memory_id_ok(id_req) {
		return fail("valid id (mem_...) is required"), false
	}
	if c.version <= 0 {
		return fail("version (> 0) is required for compare-and-swap"), false
	}

	to_req := strings.to_lower(strings.trim_space(c.to), context.temp_allocator)
	if op == "move" {
		if to_req == "memory" do return fail(MEMORY_RETIRED_TARGET), false
		if to_req != "user" && to_req != "recall" {
			return fail("move requires to = user or recall"), false
		}
	}

	raw_dir := memory_store_dir()
	if raw_dir == "" do return fail("notes root is not configured"), false
	mem_dir, derr := memory_ensure_dir_nofollow(raw_dir)
	if derr != "" do return fail(derr), false

	projected: map[string]string
	if move != nil {
		assert(op == "move")
		projected = move.projected
	} else do sync.lock(&memory_write_mu)
	defer if move == nil do sync.unlock(&memory_write_mu)

	loc, lerr := memory_locate_entry(mem_dir, id_req, projected)
	if lerr != "" do return fail(lerr), false
	if !loc.found do return fail("memory entry not found"), false
	if loc.entry.version != c.version {
		return fail(fmt.tprintf("version conflict: expected v%d, current is v%d", c.version, loc.entry.version)), false
	}

	batch := Memory_File_Batch{mem_dir = mem_dir, caller = caller}
	who := "user"
	why := fmt.tprintf("memory_curate %s", op)

	switch op {
	case "lock", "unlock":
		want_locked := op == "lock"
		updated := loc.entry
		cap_chars := memory_cap_for_target(loc.target)
		ref_ovh := memory_ref_overhead_for_target(loc.target)
		cur_chars := cap_chars > 0 ? memory_budget_runes(loc.raw, ref_ovh) : utf8.rune_count_in_string(loc.raw)
		if updated.locked == want_locked {
			return memory_curate_ok_result(
				op, updated.id, updated.version, loc.tier, loc.target, loc.rel,
				updated.locked, false, false, cur_chars, 0,
			), false
		}
		updated.locked = want_locked
		updated.version += 1
		// Strictly preserve exact text, kind, project, refs, and source (src: provenance).

		new_line := memory_format_entry(updated)
		loc_ix := memory_batch_seed_loc(&batch, loc)
		next := memory_join_with_edit(batch.files[loc_ix].lines[:], loc.line_ix, new_line)

		next_chars := cap_chars > 0 ? memory_budget_runes(next, ref_ovh) : utf8.rune_count_in_string(next)
		if cap_chars > 0 && next_chars > cap_chars && next_chars > cur_chars {
			over_by := next_chars - cap_chars
			return Result{
				ok    = false,
				error = fmt.tprintf("capacity exceeded for memory/%s (%d -> %d / %d, over by %d)", loc.rel, cur_chars, next_chars, cap_chars, over_by),
				data  = fmt.tprintf(`{{"code":"capacity","cur":%d,"next":%d,"cap":%d,"over_by":%d}}`, cur_chars, next_chars, cap_chars, over_by),
			}, false
		}

		memory_batch_mark_dirty(&batch, loc_ix, next, fmt.tprintf("%s ^%s v%d (%s)", op, updated.id, updated.version, loc.rel), primary = true)
		cid, cerr := memory_batch_commit(&batch, who, why)
		if cerr != "" do return fail(cerr), false

		return memory_curate_ok_result(
			op, updated.id, updated.version, loc.tier, loc.target, loc.rel,
			updated.locked, false, false, next_chars, cid,
		), false

	case "archive", "forget":
		if loc.entry.locked {
			return fail(fmt.tprintf("entry is locked; unlock it before %s", op == "archive" ? "archiving" : "forgetting")), false
		}

		today := memory_today_utc()
		loc_ix := memory_batch_seed_loc(&batch, loc)

		arch_path := fmt.tprintf("%s/ARCHIVE.md", mem_dir)
		arch_ix, aerr := memory_batch_load(&batch, "ARCHIVE.md", arch_path)
		if aerr != "" do return fail(aerr), false
		arch_line := fmt.tprintf("%s (%s %s)", memory_format_entry(loc.entry), op == "forget" ? "forgotten" : "archived", today)
		arch_next := memory_join_with_edit(batch.files[arch_ix].lines[:], -1, arch_line)

		ordered_remove(&batch.files[loc_ix].lines, loc.line_ix)
		shrunk := memory_join_lines(batch.files[loc_ix].lines[:])

		// Crash-safe order: ARCHIVE.md first, then source file, then FORGOTTEN.md (for forget only).
		memory_batch_mark_dirty(&batch, arch_ix, arch_next, fmt.tprintf("%s ^%s", op, loc.entry.id), primary = false)
		memory_batch_mark_dirty(&batch, loc_ix, shrunk, fmt.tprintf("%s ^%s (%s)", op, loc.entry.id, loc.rel), primary = true)

		did_forget := false
		if op == "forget" {
			forgot_path := fmt.tprintf("%s/FORGOTTEN.md", mem_dir)
			forgot_ix, ferr := memory_batch_load(&batch, "FORGOTTEN.md", forgot_path)
			if ferr != "" do return fail(ferr), false
			forgot_line := fmt.tprintf("- %s (%s, ^%s)", strings.to_lower(memory_clean_single_line(loc.entry.text), context.temp_allocator), today, loc.entry.id)
			forgot_next := memory_join_with_edit(batch.files[forgot_ix].lines[:], -1, forgot_line)
			memory_batch_mark_dirty(&batch, forgot_ix, forgot_next, fmt.tprintf("forget ^%s", loc.entry.id), primary = false)
			did_forget = true
		}

		cid, cerr := memory_batch_commit(&batch, who, why)
		if cerr != "" do return fail(cerr), false

		shrunk_chars := loc.tier == "loaded" ? memory_budget_runes(shrunk, memory_ref_overhead_for_target(loc.target)) : utf8.rune_count_in_string(shrunk)
		return memory_curate_ok_result(
			op, loc.entry.id, loc.entry.version, loc.tier, loc.target, loc.rel,
			false, true, did_forget, shrunk_chars, cid,
		), false

	case "move":
		if loc.target == to_req {
			return fail(fmt.tprintf("entry is already in %s", to_req)), false
		}

		// Write-security scan & FORGOTTEN.md check on the entry text before moving to destination.
		if scan_err := memory_scan_write_text(loc.entry.text); scan_err != "" {
			return fail(scan_err), false
		}
		if term, hit, ferr := memory_check_forgotten(mem_dir, loc.entry.text); ferr != "" {
			return fail(fmt.tprintf("refused: cannot read FORGOTTEN.md (%s)", ferr)), false
		} else if hit {
			return fail(fmt.tprintf("refused: matches FORGOTTEN.md entry (%s)", term)), false
		}

		updated := loc.entry
		updated.version += 1
		// Keep same id, source (src:), project, kind, locked, refs (trimmed to Loaded cap when moving to Loaded), and text.
		dest_ref_cap := memory_refs_cap_for_target(to_req)
		if len(updated.refs) > dest_ref_cap {
			updated.refs = updated.refs[:dest_ref_cap]
		}
		new_line := memory_format_entry(updated)

		dest_abs, dest_rel, dest_tier := memory_target_path(mem_dir, to_req, updated.kind)
		loc_ix := memory_batch_seed_loc(&batch, loc)
		dest_ix, derr2 := memory_batch_load(&batch, dest_rel, dest_abs, projected)
		if derr2 != "" do return fail(derr2), false

		cap_chars := memory_cap_for_target(to_req)
		dest_ref_ovh := memory_ref_overhead_for_target(to_req)
		cur_chars := cap_chars > 0 ? memory_budget_runes(batch.files[dest_ix].prev_raw, dest_ref_ovh) : utf8.rune_count_in_string(batch.files[dest_ix].prev_raw)
		dest_next := memory_join_with_edit(batch.files[dest_ix].lines[:], -1, new_line)
		next_chars := cap_chars > 0 ? memory_budget_runes(dest_next, dest_ref_ovh) : utf8.rune_count_in_string(dest_next)

		// Honest capacity refusal: NEVER silently reroute to Recall; leave BOTH files untouched.
		if cap_chars > 0 && next_chars > cap_chars {
			over_by := next_chars - cap_chars
			return Result{
				ok    = false,
				error = fmt.tprintf("capacity exceeded for memory/%s (%d -> %d / %d, over by %d)", dest_rel, cur_chars, next_chars, cap_chars, over_by),
				data  = fmt.tprintf(`{{"code":"capacity","cur":%d,"next":%d,"cap":%d,"over_by":%d}}`, cur_chars, next_chars, cap_chars, over_by),
			}, false
		}

		ordered_remove(&batch.files[loc_ix].lines, loc.line_ix)
		shrunk := memory_join_lines(batch.files[loc_ix].lines[:])

		// Crash-safe order: write destination atomically BEFORE trimming source (rollback on failure).
		// Link both ledger changes as an atomic undo pair so undoing the move restores BOTH files.
		batch.link_pair = true
		memory_batch_mark_dirty(&batch, dest_ix, dest_next, fmt.tprintf("move ^%s -> %s", updated.id, dest_rel), primary = true)
		memory_batch_mark_dirty(&batch, loc_ix, shrunk, fmt.tprintf("aux: move ^%s out of %s", updated.id, loc.rel), primary = false)

		move_why := fmt.tprintf("memory_curate move to %s", to_req)
		if move != nil {
			move.edits, move.primary, lerr = memory_batch_edits(&batch, who, move_why)
			if lerr != "" do return fail(lerr), false
			return {ok = true}, false
		}
		cid, cerr := memory_batch_commit(&batch, who, move_why)
		if cerr != "" do return fail(cerr), false

		return memory_curate_ok_result(
			op, updated.id, updated.version, dest_tier, to_req, dest_rel,
			updated.locked, false, false, next_chars, cid,
		), false
	}

	return fail("unsupported memory_curate op"), false
}
