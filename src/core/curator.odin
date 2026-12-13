package core

// Atlas A5: Weekly Curator Report, Editable Curator Prompt & Stale-Skill Lifecycle.
//
// Storage layout:
//   - No prompt file: the LLM curator job is gone, so prompts/curator.md is no longer
//     seeded; curator_report's prompt_seeded JSON field stays and is always false.
//   - Curator run state: <data_dir>/metrics/curator-state.json (0600, O_NOFOLLOW, atomic, jsonguard;
//     guarantees the first curator run is strictly report-only even if apply_archival is requested).
//
// Deterministic curator engine (NO LLM):
//   1. 7-day ledger & undo metrics broken down by Ledger_Kind (.Memory, .Skill, .Mod, .Prompt).
//   2. Skill lifecycle & stale archival: marks agent-authored (NEVER user, pinned, or locked!) skills
//      stale after 14 days of zero use and archives them (status: archived, ledger-recorded, never
//      deleted) after 30 days of zero use when apply_archival==true (and not first run); summarizes
//      per-skill usage counts and total cost_delta_usd from skill-usage.jsonl.
//   3. Papercut clusters grouped by (target_kind, target_name) with counts.
//   4. Friction summary: papercut hotspots, high-undo areas, and cross-harness drift lint warnings.
//   5. Instruction rule pruning candidates via rule_find_prune_candidates().

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:math"
import "core:os"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"
import jg "../jsonguard"
import sq "../sqlite"

// ---- commands ----

Curator_Report :: struct {
	apply_archival: bool `cmd:"omit"`, // default false (report-only); only .User_Here may set true
}

// ---- constants ----

CURATOR_STALE_DAYS :: 14
CURATOR_ARCHIVE_DAYS :: 30
CURATOR_RECALL_DECAY_DAYS :: 60
CURATOR_PROMOTE_WINDOW_DAYS :: 60
CURATOR_PROMOTE_MIN_HITS :: 3
CURATOR_PROMOTE_MIN_DAYS :: 2
CURATOR_LOADED_WARN_PCT :: 75.0
CURATOR_LOADED_OLDEST_LIMIT :: 5
CURATOR_QUARANTINE_WINDOW_DAYS :: 60
CURATOR_QUARANTINE_MIN_EXPOSED :: 20
CURATOR_QUARANTINE_MIN_HOLDOUT :: 8
CURATOR_QUARANTINE_DELTA_MIN :: 0.15
CURATOR_QUARANTINE_Z_MIN :: 1.96
CURATOR_QUARANTINE_BAD_ERR_STREAK :: 3
CURATOR_QUARANTINE_BAD_INTERRUPTS :: 2
CURATOR_QUARANTINE_SESSION_SCAN_LIMIT :: 20000

// Test-only opt-in to exercise curator_report's native_memory_scan_default() gating with temp env dirs.
@(private = "package")
curator_allow_native_default_scan_for_test := false
CURATOR_NORTH_STAR_TOP_LIMIT :: 5
CURATOR_USAGE_LOG_MAX_BYTES :: 4 * 1024 * 1024
CURATOR_STATE_MAX_BYTES :: 64 * 1024

@(private = "file")
curator_mu: sync.Mutex

// ---- retired opt-in weekly curator job ----

CURATOR_JOB_FILENAME :: "atlas-weekly-curator.md"
CURATOR_JOB_ID :: "atlas-weekly-curator"

@(private = "package")
curator_job_retire_checked: bool // once per process (core thread)

// The weekly curator sweep (curator_sweep.odin) replaced the opt-in markdown curator job. A user who
// had enabled the Deckhand-seeded <jobs>/atlas-weekly-curator.md (seed marker
// <data>/metrics/curator-job-seeded present and the note's frontmatter still Deckhand's) gets it
// switched to `enabled: false` once, with one Atlas notice. The note is never deleted; a
// user-authored note, or one the user re-enables afterwards, is left alone
// (<data>/metrics/curator-job-retired records the one-time pass).
curator_retire_seeded_job :: proc() -> (changed: bool, err: string) {
	jobs_dir_raw := folder_of(.Jobs)
	mdir_raw := skills_metrics_dir(context.temp_allocator)
	if jobs_dir_raw == "" || mdir_raw == "" do return false, ""

	sync.lock(&curator_mu)
	defer sync.unlock(&curator_mu)

	md := strings.trim_right(mdir_raw, "/")
	_, seeded, serr := memory_read_text_nofollow(fmt.tprintf("%s/curator-job-seeded", md))
	if serr != "" do return false, serr
	if !seeded do return false, "" // Deckhand never seeded a curator job here
	retired_path := fmt.tprintf("%s/curator-job-retired", md)
	_, retired, rerr := memory_read_text_nofollow(retired_path)
	if rerr != "" do return false, rerr
	if retired do return false, ""

	jobs_dir := strings.trim_right(jobs_dir_raw, "/")
	abs := fmt.tprintf("%s/%s", jobs_dir, CURATOR_JOB_FILENAME)
	raw, exists, nerr := memory_read_text_nofollow(abs)
	if nerr != "" do return false, nerr
	if exists && strings.has_prefix(raw, "---\n") {
		fm_end := strings.index(raw[4:], "\n---")
		if fm_end >= 0 {
			fm := raw[:4 + fm_end + 1]
			deckhand_seeded := strings.contains(fm, "\nupdated_by: deckhand\n") && strings.contains(fm, "\nid: atlas-weekly-curator\n")
			if deckhand_seeded && strings.contains(fm, "\nenabled: true\n") {
				new_fm, _ := strings.replace(fm, "\nenabled: true\n", "\nenabled: false\n", 1, context.temp_allocator)
				if wok, werr := memory_write_atomic(jobs_dir, abs, strings.concatenate({new_fm, raw[len(fm):]}, context.temp_allocator)); !wok {
					return false, werr
				}
				changed = true
				notify_info("Atlas", "The weekly curator sweep replaced the atlas-weekly-curator job, so it was turned off (the note is kept)")
			}
		}
	}
	mdir, mderr := memory_ensure_dir_nofollow(md)
	if mderr != "" do return changed, mderr
	if mok, mwerr := memory_write_atomic(mdir, fmt.tprintf("%s/curator-job-retired", mdir), "1\n"); !mok {
		return changed, mwerr
	}
	return changed, ""
}

// ---- curator run state (<data_dir>/metrics/curator-state.json) ----

@(private = "file")
Curator_Run_State :: struct {
	run_count:   int,
	last_run_ts: i64,
}

@(private = "file")
curator_state_path :: proc(allocator := context.temp_allocator) -> string {
	mdir := skills_metrics_dir(context.temp_allocator)
	if mdir == "" do return ""
	return fmt.aprintf("%s/curator-state.json", mdir, allocator = allocator)
}

@(private = "file")
curator_state_load_locked :: proc() -> Curator_Run_State {
	st: Curator_Run_State
	p := curator_state_path()
	if p == "" do return st
	raw, exists, rerr := memory_read_text_nofollow(p)
	if rerr != "" || !exists || strings.trim_space(raw) == "" || len(raw) > CURATOR_STATE_MAX_BYTES do return st
	val, perr := jg.parse_string(raw, allocator = context.temp_allocator)
	if perr != nil do return st
	root, ok := val.(json.Object)
	if !ok do return st
	if rc, rok := root["run_count"].(json.Integer); rok && rc >= 0 do st.run_count = int(rc)
	else if rcf, rfok := root["run_count"].(json.Float); rfok && rcf >= 0 do st.run_count = int(rcf)
	if ts, tok := root["last_run_ts"].(json.Integer); tok && ts >= 0 do st.last_run_ts = i64(ts)
	else if tsf, tfok := root["last_run_ts"].(json.Float); tfok && tsf >= 0 do st.last_run_ts = i64(tsf)
	return st
}

@(private = "file")
curator_state_save_locked :: proc(st: Curator_Run_State) {
	mdir := skills_metrics_dir()
	if mdir == "" do return
	p := curator_state_path()
	content := fmt.tprintf(`{{"run_count":%d,"last_run_ts":%d}}`+"\n", st.run_count, st.last_run_ts)
	_, _ = memory_write_atomic(mdir, p, content)
}

// ---- skill-usage.jsonl aggregation ----

@(private = "package")
Curator_Usage_Agg :: struct {
	events:         int,
	cost_delta_usd: f64,
	last_ts:        i64,
}

@(private = "package")
curator_read_tail_nofollow :: proc(abs_path: string, max_bytes: int, allocator := context.temp_allocator) -> (raw: string, ok: bool) {
	cpath := strings.clone_to_cstring(abs_path, context.temp_allocator)
	fd := posix.open(cpath, {.NONBLOCK, .NOFOLLOW, .CLOEXEC})
	if fd < 0 do return "", false
	defer posix.close(fd)

	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK || !posix.S_ISREG(st.st_mode) {
		return "", false
	}
	fsize := i64(st.st_size)
	if fsize <= 0 do return "", true

	offset := fsize > i64(max_bytes) ? fsize - i64(max_bytes) : 0
	if offset > 0 {
		if posix.lseek(fd, posix.off_t(offset), .SET) < 0 {
			return "", false
		}
	}
	want := int(min(fsize - offset, i64(max_bytes)))
	buf := make([]u8, want, allocator)
	total := 0
	for total < want {
		n := posix.read(fd, raw_data(buf[total:]), uint(want - total))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return "", false
		}
		if n == 0 do break
		total += int(n)
	}
	out := string(buf[:total])
	if offset > 0 {
		nl := strings.index_byte(out, '\n')
		if nl < 0 do return "", true
		out = out[nl + 1:]
	}
	return out, true
}

@(private = "package")
curator_read_skill_usage :: proc(allocator := context.temp_allocator) -> map[string]Curator_Usage_Agg {
	agg := make(map[string]Curator_Usage_Agg, 16, allocator)
	p := skills_usage_log_path()
	if p == "" do return agg
	raw, rok := curator_read_tail_nofollow(p, CURATOR_USAGE_LOG_MAX_BYTES, context.temp_allocator)
	if !rok || raw == "" do return agg

	for ln in strings.split_lines(raw, context.temp_allocator) {
		t := strings.trim_space(ln)
		if t == "" || !strings.has_prefix(t, "{") do continue
		val, perr := jg.parse_string(t, allocator = context.temp_allocator)
		if perr != nil do continue
		o, ok := val.(json.Object)
		if !ok do continue
		sk, sok := o["skill"].(json.String)
		if !sok || !skill_name_ok(sk) do continue
		key := strings.clone(sk, allocator)
		cur := agg[key]
		cur.events += 1
		if cd, cok := o["cost_delta_usd"].(json.Float); cok && !math.is_nan(cd) && !math.is_inf(cd, 0) && cd >= 0 {
			cur.cost_delta_usd += cd
		} else if cdi, ciok := o["cost_delta_usd"].(json.Integer); ciok && cdi >= 0 {
			cur.cost_delta_usd += f64(cdi)
		}
		if ts, tok := o["ts"].(json.Integer); tok && i64(ts) > cur.last_ts {
			cur.last_ts = i64(ts)
		} else if tsf, tfok := o["ts"].(json.Float); tfok && i64(tsf) > cur.last_ts {
			cur.last_ts = i64(tsf)
		}
		agg[key] = cur
	}
	return agg
}

@(private = "package")
curator_file_mtime :: proc(abs_path: string) -> i64 {
	st: posix.stat_t
	if posix.lstat(strings.clone_to_cstring(abs_path, context.temp_allocator), &st) != .OK {
		return 0
	}
	return i64(st.st_mtim.tv_sec)
}

// ---- curator report structures & deterministic builder ----

Curator_Skill_Summary :: struct {
	name:           string,
	created_by:     string,
	status:         string,
	pinned:         bool,
	locked:         bool,
	usage_count:    int,
	usage_events:   int,
	cost_delta_usd: f64,
	idle_days:      int,
	lifecycle_flag: string, // "", "stale_candidate", "archive_candidate", "marked_stale", "archived"
}

Curator_Mod_Row :: struct {
	id:                string,
	created_by:        string,
	status:            string,
	claim:             string,
	metric:            string,
	use_count:         int,
	error_count:       int,
	total_ms:          i64,
	idle_days:         int,
	baseline_metric:   f64,
	current_metric:    f64,
	archive_candidate: bool,
	archived:          bool,
}

Curator_Recall_Decay_Candidate :: struct {
	id:            string,
	version:       int,
	kind:          string, // "fact" | "lesson" | "preference" | "project"
	rel_path:      string, // "recall/<kind>.md"
	age_days:      int,
	exposures_60d: int,
	archived:      bool,
	change_id:     u64,
}

Curator_Quarantine_Candidate :: struct {
	id:               string,
	version:          int,
	kind:             string, // "fact" | "lesson" | "preference" | "project"
	rel_path:         string, // "recall/<kind>.md"
	exposed_count:    int,
	exposed_bad:      int,
	exposed_bad_rate: f64,
	holdout_count:    int,
	holdout_bad:      int,
	holdout_bad_rate: f64,
	delta:            f64, // exposed_bad_rate - holdout_bad_rate
	z_score:          f64, // one-sided two-proportion z-score (>= 1.96)
	archived:         bool,
	change_id:        u64,
}

North_Star_Window :: struct {
	sessions:               int,
	err_streak_sessions:    int,
	retry_streak_sessions:  int,
	total_interrupts:       int,
	err_streak_pct:         f64,
	retry_streak_pct:       f64,
	interrupts_per_session: f64,
}

North_Star_Top_Item :: struct {
	id:   string,
	kind: string,
	hits: int,
}

North_Star_Metrics :: struct {
	w7:             North_Star_Window,
	w30:            North_Star_Window,
	recall_hits_7d: int,
	top_recalled:   [dynamic]North_Star_Top_Item,
}

Curator_Promote_Candidate :: struct {
	id:            string,
	version:       int,
	kind:          string, // "fact" | "lesson" | "preference" | "project"
	rel_path:      string, // "recall/<kind>.md"
	suggested_to:  string, // "user" for preference, else "memory"
	hits:          int,
	open_hits:     int,
	distinct_days: int,
	last_ts:       i64,
	preview:       string, // redacted <= 120B preview
}

Curator_Loaded_Oldest_Entry :: struct {
	id:          string,
	version:     int,
	kind:        string,
	age_days:    int,
	age_unknown: bool,
	preview:     string, // redacted <= 120B preview
}

Curator_Loaded_File_Health :: struct {
	file:            string, // "USER.md" | "MEMORY.md"
	chars:           int,
	cap:             int,
	percent:         f64,
	at_warn:         bool,   // percent >= 75.0
	entry_count:     int,
	unlocked_count:  int,
	oldest_unlocked: [dynamic]Curator_Loaded_Oldest_Entry,
}

Curator_Loaded_Health :: struct {
	user:   Curator_Loaded_File_Health,
	memory: Curator_Loaded_File_Health,
}

Curator_Search_Health_Window :: struct {
	searches:             int,
	zero_hits:            int,
	zero_hit_rate:        f64,  // 0.0 .. 1.0
	opens:                int,
	search_to_open_ratio: f64,  // opens / searches
	p95_latency_ms:       i64,
	window_truncated:     bool, // true when log rotation trimmed entries newer than this window's cutoff
}

Curator_Search_Health :: struct {
	w7:  Curator_Search_Health_Window,
	w30: Curator_Search_Health_Window,
}

@(private = "package")
curator_memory_line_is_pinned :: proc(line: string) -> bool {
	t := strings.trim_space(line)
	if !strings.has_prefix(t, "- [") do return false
	close_br := strings.index_byte(t, ']')
	if close_br <= 3 do return false
	meta := t[3:close_br]
	for p in strings.fields(meta, context.temp_allocator) {
		low := strings.to_lower(p, context.temp_allocator)
		if low == "pinned" || low == "pinned:true" do return true
	}
	return false
}

// Strictly read-only scan of memory/recall/{fact,lesson,preference,project}.md (O_NOFOLLOW)
// for unlocked, unpinned entries aged >= 60 days with 0 exposures in the last 60 days.
// Skips decay (returns 0 candidates with skipped_reason) until exposure telemetry has been
// active for at least 60 days (first_log_ts > 0 && now - first_log_ts >= 60d).
// NEVER touches USER.md, MEMORY.md, or locked entries, and never creates missing directories.
@(private = "package")
curator_scan_recall_decay_candidates :: proc(
	now_ts: i64 = 0,
	allocator := context.temp_allocator,
) -> (out: [dynamic]Curator_Recall_Decay_Candidate, skipped_reason: string) {
	out = make([dynamic]Curator_Recall_Decay_Candidate, allocator)
	now := now_ts > 0 ? now_ts : time.now()._nsec / 1_000_000_000

	first_log_ts, last_seen := exposure_log_decay_snapshot(context.temp_allocator)
	decay_secs := i64(CURATOR_RECALL_DECAY_DAYS) * 86400
	if first_log_ts <= 0 || now - first_log_ts < decay_secs {
		return out, "exposure log < 60d old"
	}

	mem_dir := memory_store_dir(context.temp_allocator)
	if mem_dir == "" || memory_is_symlink_path(mem_dir) || !os.is_dir(mem_dir) do return out, ""
	recall_dir := fmt.tprintf("%s/recall", strings.trim_right(mem_dir, "/"))
	if memory_is_symlink_path(recall_dir) || !os.is_dir(recall_dir) do return out, ""

	cutoff_60 := now - decay_secs
	ledger_ts := ledger_memory_entry_last_ts(context.temp_allocator)

	kinds := [4]string{"fact", "lesson", "preference", "project"}
	for k in kinds {
		abs := fmt.tprintf("%s/%s.md", recall_dir, k)
		raw, exists, rerr := memory_read_text_nofollow(abs, context.temp_allocator)
		if rerr != "" || !exists || raw == "" do continue
		file_mtime := curator_file_mtime(abs)

		for ln in strings.split_lines(raw, context.temp_allocator) {
			e, ok := memory_parse_entry_line(ln)
			if !ok || e.id == "" do continue
			if e.locked || curator_memory_line_is_pinned(ln) do continue

			// Use per-entry ledger_ts when present so adding a new entry to recall/<kind>.md
			// does not reset the age of older entries in the same file, while still protecting
			// fresh entries whose file mtime was backdated. Fall back to file_mtime only when
			// the entry has no ledger timestamp.
			ref_ts := file_mtime
			if lts, has := ledger_ts[e.id]; has && lts > 0 {
				ref_ts = lts
			}
			if ref_ts <= 0 do continue

			age_days := int(max(now - ref_ts, 0) / 86400)
			if age_days < CURATOR_RECALL_DECAY_DAYS do continue

			if seen_ts, was_seen := last_seen[e.id]; was_seen && seen_ts >= cutoff_60 {
				continue
			}

			append(&out, Curator_Recall_Decay_Candidate{
				id            = strings.clone(e.id, allocator),
				version       = e.version,
				kind          = k,
				rel_path      = fmt.aprintf("recall/%s.md", k, allocator = allocator),
				age_days      = age_days,
				exposures_60d = 0,
			})
		}
	}

	slice.sort_by(out[:], proc(a, b: Curator_Recall_Decay_Candidate) -> bool {
		if a.rel_path != b.rel_path do return a.rel_path < b.rel_path
		return a.id < b.id
	})
	return out, ""
}

// Atomically batch-archives eligible decayed Recall candidates from AT MOST ONE recall/<kind>.md
// file per curator run: ONE atomic update to recall/<kind>.md + ONE ARCHIVE.md append + ONE paired
// ledger record (who = "curator", link_pair = true). Stopping after the first committed file group
// ensures a second ARCHIVE.md write never supersedes the first group's linked undo record, keeping
// every run's archival 1-click undoable while deferring any other files to the next curator run.
// NEVER touches FORGOTTEN.md, locked/pinned entries, USER.md, or MEMORY.md.
@(private = "file")
curator_apply_recall_decay :: proc(cands: []Curator_Recall_Decay_Candidate) -> (archived_count: int, deferred_files: int) {
	if len(cands) == 0 do return 0, 0
	raw_dir := memory_store_dir(context.temp_allocator)
	if raw_dir == "" do return 0, 0
	mem_dir, derr := memory_ensure_dir_nofollow(raw_dir)
	if derr != "" do return 0, 0

	today := memory_today_utc()
	// Candidates are sorted by rel_path; process one contiguous per-file group at a time.
	i := 0
	for i < len(cands) {
		rel := cands[i].rel_path
		j := i + 1
		for j < len(cands) && cands[j].rel_path == rel do j += 1
		group := cands[i:j]
		i = j

		// Safety guard: strictly recall/{fact,lesson,preference,project}.md only.
		kind := group[0].kind
		if kind != "fact" && kind != "lesson" && kind != "preference" && kind != "project" do continue
		abs_src := fmt.tprintf("%s/recall/%s.md", mem_dir, kind)
		abs_arch := fmt.tprintf("%s/ARCHIVE.md", mem_dir)

		sync.lock(&memory_write_mu)
		batch := Memory_File_Batch{mem_dir = mem_dir, caller = Caller{kind = .Control}, link_pair = true}
		src_ix, serr := memory_batch_load(&batch, rel, abs_src)
		if serr != "" || !batch.files[src_ix].prev_exists {
			sync.unlock(&memory_write_mu)
			continue
		}
		arch_ix, aerr := memory_batch_load(&batch, "ARCHIVE.md", abs_arch)
		if aerr != "" {
			sync.unlock(&memory_write_mu)
			continue
		}

		// Map expected CAS versions by id for this file group.
		want_idx := make(map[string]int, len(group), context.temp_allocator)
		for g, gi in group {
			want_idx[g.id] = gi
		}

		kept_lines := make([dynamic]string, 0, len(batch.files[src_ix].lines), context.temp_allocator)
		arch_lines := make([dynamic]string, 0, len(batch.files[arch_ix].lines) + len(group), context.temp_allocator)
		for l in batch.files[arch_ix].lines do append(&arch_lines, l)

		matched_group_ix := make([dynamic]int, 0, len(group), context.temp_allocator)
		for ln in batch.files[src_ix].lines {
			if e, ok := memory_parse_entry_line(ln); ok {
				if gi, wanted := want_idx[e.id]; wanted && e.version == group[gi].version && !e.locked && !curator_memory_line_is_pinned(ln) {
					append(&arch_lines, fmt.tprintf("%s (archived %s)", memory_format_entry(e), today))
					append(&matched_group_ix, gi)
					continue
				}
			}
			append(&kept_lines, ln)
		}

		if len(matched_group_ix) == 0 {
			sync.unlock(&memory_write_mu)
			continue
		}

		arch_next := memory_join_lines(arch_lines[:])
		src_next := memory_join_lines(kept_lines[:])
		summary := ""
		if len(matched_group_ix) == 1 {
			summary = fmt.tprintf("archive ^%s (%s)", group[matched_group_ix[0]].id, rel)
		} else {
			summary = fmt.tprintf("archive %d decayed recall entries (%s)", len(matched_group_ix), rel)
		}
		reason := fmt.tprintf("curator recall decay: %d entries unused >= %dd with 0 exposures in 60d", len(matched_group_ix), CURATOR_RECALL_DECAY_DAYS)

		// Crash-safe write order: ARCHIVE.md first, then recall/<kind>.md; paired undo links both.
		memory_batch_mark_dirty(&batch, arch_ix, arch_next, fmt.tprintf("archive %d recall entries", len(matched_group_ix)), primary = false)
		memory_batch_mark_dirty(&batch, src_ix, src_next, summary, primary = true)

		cid, cerr := memory_batch_commit(&batch, "curator", reason)
		sync.unlock(&memory_write_mu)
		if cerr != "" do continue

		for gi in matched_group_ix {
			group[gi].archived = true
			group[gi].change_id = cid
			archived_count += 1
		}

		// Stop after the first committed file group so ARCHIVE.md is written at most once per run
		// and this run's paired Ledger_Undo record is never superseded by a second file group.
		k := i
		for k < len(cands) {
			deferred_files += 1
			rem_rel := cands[k].rel_path
			for k < len(cands) && cands[k].rel_path == rem_rel do k += 1
		}
		break
	}
	return archived_count, deferred_files
}

@(private = "file")
curator_count_distinct_recall_files :: proc(cands: []Curator_Recall_Decay_Candidate) -> int {
	n := 0
	i := 0
	for i < len(cands) {
		n += 1
		rel := cands[i].rel_path
		for i < len(cands) && cands[i].rel_path == rel do i += 1
	}
	return n
}

@(private = "file")
curator_note_session_outcome :: proc(outcomes: ^map[string]bool, raw_key: string, is_bad: bool) {
	h := exposure_session_hash(raw_key, context.temp_allocator)
	if h == "" do return
	if cur, has := outcomes^[h]; has {
		outcomes^[h] = cur || is_bad
	} else {
		outcomes^[h] = is_bad
	}
}

// Bounded read-only SQL scan of recent 60d session_stats rows mapping hashed session keys to
// bad-outcome booleans (max_err_streak >= 3 or interrupts >= 2).
@(private = "file")
curator_query_session_outcomes_60d :: proc(now_ts: i64, allocator := context.temp_allocator) -> map[string]bool {
	outcomes := make(map[string]bool, 64, allocator)
	db_path := memory_db_path(context.temp_allocator)
	if db_path == "" || !os.exists(db_path) do return outcomes

	db, oerr := memory_query_db_get(db_path, create_if_missing = false)
	if oerr != "" || db == nil do return outcomes

	cutoff_60 := now_ts - i64(CURATOR_QUARANTINE_WINDOW_DAYS) * 86400
	sql_str :: `
		SELECT source_path, max_err_streak, interrupts
		FROM session_stats
		WHERE date_ts >= ?1 AND is_subagent = 0
		ORDER BY date_ts DESC
		LIMIT ?2
	`
	stmt, perr := sq.prepare(db, sql_str)
	if (perr != "" || stmt == nil) && memory_query_db_invalidate_on_err(db) {
		db2, e2 := memory_query_db_get(db_path, create_if_missing = false)
		if e2 == "" && db2 != nil {
			stmt, perr = sq.prepare(db2, sql_str)
		}
	}
	if perr != "" || stmt == nil do return outcomes
	defer sq.finalize(stmt)

	sq.bind_int64(stmt, 1, cutoff_60)
	sq.bind_int64(stmt, 2, CURATOR_QUARANTINE_SESSION_SCAN_LIMIT)
	for sq.step(stmt) == sq.ROW {
		src := sq.column_text(stmt, 0)
		if src == "" do continue
		max_err := int(sq.column_int64(stmt, 1))
		intr := int(sq.column_int64(stmt, 2))
		is_bad := max_err >= CURATOR_QUARANTINE_BAD_ERR_STREAK || intr >= CURATOR_QUARANTINE_BAD_INTERRUPTS

		// Match full source_path as well as canonical filename stems (Claude UUID, pi post-'_' UUID,
		// Codex trailing 36-char UUID) via identical 16-hex SHA-256 session_hash.
		curator_note_session_outcome(&outcomes, src, is_bad)

		base := src
		if sl := strings.last_index_byte(src, '/'); sl >= 0 && sl + 1 < len(src) {
			base = src[sl + 1:]
		}
		stem := strings.trim_suffix(base, ".zst")
		stem = strings.trim_suffix(stem, ".jsonl")
		if stem != "" && stem != src {
			curator_note_session_outcome(&outcomes, stem, is_bad)
			if us := strings.last_index_byte(stem, '_'); us >= 0 && us + 1 < len(stem) {
				curator_note_session_outcome(&outcomes, stem[us + 1:], is_bad)
			}
			if strings.has_prefix(stem, "rollout-") && len(stem) >= 36 {
				curator_note_session_outcome(&outcomes, stem[len(stem) - 36:], is_bad)
			}
		}
	}
	return outcomes
}

@(private = "file")
curator_read_ledger_bounded :: proc(path: string, allocator := context.temp_allocator) -> (body: string, ok: bool) {
	if path == "" || memory_is_symlink_path(path) do return "", false
	fd := posix.open(strings.clone_to_cstring(path, context.temp_allocator), {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
	if fd < 0 do return "", false
	defer posix.close(fd)
	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK || !posix.S_ISREG(st.st_mode) do return "", false
	if st.st_size <= 0 || i64(st.st_size) > LEDGER_FILE_CAP do return "", false
	buf := make([]u8, int(st.st_size), allocator)
	got := 0
	for got < len(buf) {
		n := posix.read(fd, raw_data(buf[got:]), uint(len(buf)) - uint(got))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return "", false
		}
		if n == 0 do break
		got += int(n)
	}
	return string(buf[:got]), true
}

// Scans ledger.json (read-only, O_NOFOLLOW) for any "curator quarantine" memory change that the
// user reverted via Ledger_Undo within the last `window_days`, returning the set of protected
// `mem_...` entry IDs so Curator never re-quarantines an entry the user explicitly restored.
@(private = "file")
curator_quarantine_undone_set :: proc(
	window_days: int = CURATOR_QUARANTINE_WINDOW_DAYS,
	now_ts: i64 = 0,
	allocator := context.temp_allocator,
) -> map[string]bool {
	out := make(map[string]bool, 8, allocator)
	lpath := ledger_file_path(context.temp_allocator)
	body, rok := curator_read_ledger_bounded(lpath, context.temp_allocator)
	if !rok || body == "" do return out
	parsed, pok, _ := ledger_parse(body, context.temp_allocator)
	if !pok do return out

	now := now_ts > 0 ? now_ts : time.now()._nsec / 1_000_000_000
	cutoff := window_days > 0 ? now - i64(window_days) * 86400 : 0

	// 1. Collect change IDs reverted within the window ("reverted change #<cid>").
	reverted_cids := make(map[u64]bool, 8, context.temp_allocator)
	for ch in parsed.changes {
		if ch.kind != .Memory || ch.action != .Reverted do continue
		if window_days > 0 && ch.ts < cutoff do continue
		prefix :: "reverted change #"
		if !strings.has_prefix(ch.why, prefix) do continue
		rest := ch.why[len(prefix):]
		end := 0
		for end < len(rest) && rest[end] >= '0' && rest[end] <= '9' do end += 1
		if end == 0 do continue
		if orig_cid, cok := strconv.parse_u64(rest[:end]); cok && orig_cid > 0 {
			reverted_cids[orig_cid] = true
		}
	}
	if len(reverted_cids) == 0 do return out

	// 2. For every reverted "curator quarantine" memory change, extract all ^mem_<hex> IDs from diff_summary.
	for ch in parsed.changes {
		if ch.kind != .Memory || ch.action != .Recorded do continue
		if !(ch.change_id in reverted_cids) do continue
		if !strings.contains(strings.to_lower(ch.why, context.temp_allocator), "curator quarantine") do continue

		rest := ch.diff_summary
		for {
			idx := strings.index(rest, "^mem_")
			if idx < 0 do break
			start := idx + 1 // points at "mem_"
			end := start + 4
			for end < len(rest) {
				c := rest[end]
				if (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f') {
					end += 1
				} else {
					break
				}
			}
			cand := rest[start:end]
			if memory_id_ok(cand) {
				out[strings.clone(cand, allocator)] = true
			}
			if end >= len(rest) do break
			rest = rest[end:]
		}
	}
	return out
}

// Returns true if the user reverted a "curator quarantine" archival of `entry_id` within `window_days`.
@(private = "package")
ledger_entry_was_quarantine_undone :: proc(
	entry_id: string,
	window_days: int = CURATOR_QUARANTINE_WINDOW_DAYS,
	now_ts: i64 = 0,
) -> bool {
	if !memory_id_ok(entry_id) do return false
	undone := curator_quarantine_undone_set(window_days, now_ts, context.temp_allocator)
	return undone[entry_id]
}

// Joins exposure_log_attribution_snapshot(60, now) against recent 60d session_stats rows to find
// unlocked, unpinned Recall entries (recall/{fact,lesson,preference,project}.md ONLY — NEVER
// Loaded USER.md / MEMORY.md) with statistically significant negative outcomes:
//   - exposed_count >= 20 distinct matched sessions AND holdout_count >= 8 distinct matched sessions
//   - exposed_bad_rate > holdout_bad_rate + 0.15 (bad = max_err_streak >= 3 or interrupts >= 2)
//   - one-sided two-proportion z-score >= 1.96 (alpha ~2.5%)
//   - NOT previously quarantine-undone by the user via Ledger_Undo within 60 days.
@(private = "package")
curator_scan_quarantine_candidates :: proc(
	now_ts: i64 = 0,
	allocator := context.temp_allocator,
) -> (out: [dynamic]Curator_Quarantine_Candidate, window_truncated: bool) {
	out = make([dynamic]Curator_Quarantine_Candidate, allocator)
	now := now_ts > 0 ? now_ts : time.now()._nsec / 1_000_000_000

	attr, trunc := exposure_log_attribution_snapshot(CURATOR_QUARANTINE_WINDOW_DAYS, now, context.temp_allocator)
	window_truncated = trunc
	if len(attr) == 0 do return out, window_truncated

	outcomes := curator_query_session_outcomes_60d(now, context.temp_allocator)
	if len(outcomes) == 0 do return out, window_truncated

	mem_dir := memory_store_dir(context.temp_allocator)
	if mem_dir == "" || memory_is_symlink_path(mem_dir) || !os.is_dir(mem_dir) do return out, window_truncated
	recall_dir := fmt.tprintf("%s/recall", strings.trim_right(mem_dir, "/"))
	if memory_is_symlink_path(recall_dir) || !os.is_dir(recall_dir) do return out, window_truncated

	undone_ids := curator_quarantine_undone_set(CURATOR_QUARANTINE_WINDOW_DAYS, now, context.temp_allocator)

	kinds := [4]string{"fact", "lesson", "preference", "project"}
	for k in kinds {
		abs := fmt.tprintf("%s/%s.md", recall_dir, k)
		raw, exists, rerr := memory_read_text_nofollow(abs, context.temp_allocator)
		if rerr != "" || !exists || raw == "" do continue

		for ln in strings.split_lines(raw, context.temp_allocator) {
			e, ok := memory_parse_entry_line(ln)
			if !ok || e.id == "" do continue
			if e.locked || curator_memory_line_is_pinned(ln) do continue
			if undone_ids[e.id] do continue

			a, has := attr[e.id]
			if !has do continue

			exp_n, exp_bad := 0, 0
			for sh in a.exposed_sessions {
				if is_bad, matched := outcomes[sh]; matched {
					exp_n += 1
					if is_bad do exp_bad += 1
				}
			}
			hold_n, hold_bad := 0, 0
			for sh in a.holdout_sessions {
				if is_bad, matched := outcomes[sh]; matched {
					hold_n += 1
					if is_bad do hold_bad += 1
				}
			}
			if exp_n < CURATOR_QUARANTINE_MIN_EXPOSED || hold_n < CURATOR_QUARANTINE_MIN_HOLDOUT do continue

			exp_rate := f64(exp_bad) / f64(exp_n)
			hold_rate := f64(hold_bad) / f64(hold_n)
			delta := exp_rate - hold_rate
			if delta <= CURATOR_QUARANTINE_DELTA_MIN + 1e-9 do continue

			p_pool := f64(exp_bad + hold_bad) / f64(exp_n + hold_n)
			se := math.sqrt(p_pool * (1.0 - p_pool) * (1.0 / f64(exp_n) + 1.0 / f64(hold_n)))
			if se <= 0.0 do continue
			z_score := delta / se
			if z_score < CURATOR_QUARANTINE_Z_MIN do continue

			append(&out, Curator_Quarantine_Candidate{
				id               = strings.clone(e.id, allocator),
				version          = e.version,
				kind             = k,
				rel_path         = fmt.aprintf("recall/%s.md", k, allocator = allocator),
				exposed_count    = exp_n,
				exposed_bad      = exp_bad,
				exposed_bad_rate = exp_rate,
				holdout_count    = hold_n,
				holdout_bad      = hold_bad,
				holdout_bad_rate = hold_rate,
				delta            = delta,
				z_score          = z_score,
			})
		}
	}

	slice.sort_by(out[:], proc(a, b: Curator_Quarantine_Candidate) -> bool {
		if a.rel_path != b.rel_path do return a.rel_path < b.rel_path
		if a.delta != b.delta do return a.delta > b.delta
		return a.id < b.id
	})
	return out, window_truncated
}

// Atomically batch-archives eligible quarantine Recall candidates from AT MOST ONE recall/<kind>.md
// file per curator run using the exact same Memory_File_Batch (link_pair = true, who = "curator")
// mechanism as Recall decay, so ARCHIVE.md is written at most once and Ledger_Undo cleanly restores
// both recall/<kind>.md and ARCHIVE.md. NEVER touches FORGOTTEN.md, locked/pinned, USER.md, or MEMORY.md.
@(private = "file")
curator_apply_quarantine :: proc(cands: []Curator_Quarantine_Candidate) -> (archived_count: int, deferred_files: int) {
	if len(cands) == 0 do return 0, 0
	raw_dir := memory_store_dir(context.temp_allocator)
	if raw_dir == "" do return 0, 0
	mem_dir, derr := memory_ensure_dir_nofollow(raw_dir)
	if derr != "" do return 0, 0

	today := memory_today_utc()
	i := 0
	for i < len(cands) {
		rel := cands[i].rel_path
		j := i + 1
		for j < len(cands) && cands[j].rel_path == rel do j += 1
		group := cands[i:j]
		i = j

		kind := group[0].kind
		if kind != "fact" && kind != "lesson" && kind != "preference" && kind != "project" do continue
		abs_src := fmt.tprintf("%s/recall/%s.md", mem_dir, kind)
		abs_arch := fmt.tprintf("%s/ARCHIVE.md", mem_dir)

		sync.lock(&memory_write_mu)
		batch := Memory_File_Batch{mem_dir = mem_dir, caller = Caller{kind = .Control}, link_pair = true}
		src_ix, serr := memory_batch_load(&batch, rel, abs_src)
		if serr != "" || !batch.files[src_ix].prev_exists {
			sync.unlock(&memory_write_mu)
			continue
		}
		arch_ix, aerr := memory_batch_load(&batch, "ARCHIVE.md", abs_arch)
		if aerr != "" {
			sync.unlock(&memory_write_mu)
			continue
		}

		want_idx := make(map[string]int, len(group), context.temp_allocator)
		for g, gi in group {
			want_idx[g.id] = gi
		}

		kept_lines := make([dynamic]string, 0, len(batch.files[src_ix].lines), context.temp_allocator)
		arch_lines := make([dynamic]string, 0, len(batch.files[arch_ix].lines) + len(group), context.temp_allocator)
		for l in batch.files[arch_ix].lines do append(&arch_lines, l)

		matched_group_ix := make([dynamic]int, 0, len(group), context.temp_allocator)
		for ln in batch.files[src_ix].lines {
			if e, ok := memory_parse_entry_line(ln); ok {
				if gi, wanted := want_idx[e.id]; wanted && e.version == group[gi].version && !e.locked && !curator_memory_line_is_pinned(ln) {
					exp_pct := int(math.round(group[gi].exposed_bad_rate * 100.0))
					hold_pct := int(math.round(group[gi].holdout_bad_rate * 100.0))
					item_reason := fmt.tprintf("curator quarantine: negative holdout delta (exposed %d%% vs holdout %d%%)", exp_pct, hold_pct)
					append(&arch_lines, fmt.tprintf("%s (archived %s; %s)", memory_format_entry(e), today, item_reason))
					append(&matched_group_ix, gi)
					continue
				}
			}
			append(&kept_lines, ln)
		}

		if len(matched_group_ix) == 0 {
			sync.unlock(&memory_write_mu)
			continue
		}

		arch_next := memory_join_lines(arch_lines[:])
		src_next := memory_join_lines(kept_lines[:])
		lead := group[matched_group_ix[0]]
		lead_exp_pct := int(math.round(lead.exposed_bad_rate * 100.0))
		lead_hold_pct := int(math.round(lead.holdout_bad_rate * 100.0))
		reason := fmt.tprintf("curator quarantine: negative holdout delta (exposed %d%% vs holdout %d%%)", lead_exp_pct, lead_hold_pct)
		// List quarantined ^mem_id values in diff_summary without ever slicing mid-ID so
		// Ledger_Undo protects every listed entry in a multi-entry batch from re-quarantine.
		tail := fmt.tprintf(" (%s)", rel)
		budget := LEDGER_CHANGE_DIFF_MAX - len(tail)
		sb := strings.builder_make(context.temp_allocator)
		strings.write_string(&sb, "quarantine ")
		omitted := 0
		for gi, idx in matched_group_ix {
			item := idx > 0 ? fmt.tprintf(", ^%s", group[gi].id) : fmt.tprintf("^%s", group[gi].id)
			if strings.builder_len(sb) + len(item) > budget {
				omitted = len(matched_group_ix) - idx
				break
			}
			strings.write_string(&sb, item)
		}
		if omitted > 0 {
			more := fmt.tprintf(" (+%d more)", omitted)
			if strings.builder_len(sb) + len(more) <= budget {
				strings.write_string(&sb, more)
			}
		}
		if strings.builder_len(sb) + len(tail) <= LEDGER_CHANGE_DIFF_MAX {
			strings.write_string(&sb, tail)
		}
		summary := strings.to_string(sb)

		memory_batch_mark_dirty(&batch, arch_ix, arch_next, fmt.tprintf("quarantine %d recall entries", len(matched_group_ix)), primary = false)
		memory_batch_mark_dirty(&batch, src_ix, src_next, summary, primary = true)

		cid, cerr := memory_batch_commit(&batch, "curator", reason)
		sync.unlock(&memory_write_mu)
		if cerr != "" do continue

		for gi in matched_group_ix {
			group[gi].archived = true
			group[gi].change_id = cid
			archived_count += 1
		}

		k := i
		for k < len(cands) {
			deferred_files += 1
			rem_rel := cands[k].rel_path
			for k < len(cands) && cands[k].rel_path == rem_rel do k += 1
		}
		break
	}
	return archived_count, deferred_files
}

@(private = "file")
north_star_finalize_window :: proc(w: ^North_Star_Window) {
	if w.sessions <= 0 do return
	denom := f64(w.sessions)
	w.err_streak_pct = f64(w.err_streak_sessions) * 100.0 / denom
	w.retry_streak_pct = f64(w.retry_streak_sessions) * 100.0 / denom
	w.interrupts_per_session = f64(w.total_interrupts) / denom
}

// Read-only aggregate query over memory-index.db's session_stats for 7d and 30d windows.
@(private = "package")
curator_query_north_star_sessions :: proc(now_ts: i64 = 0) -> (w7: North_Star_Window, w30: North_Star_Window) {
	now := now_ts > 0 ? now_ts : time.now()._nsec / 1_000_000_000
	db_path := memory_db_path(context.temp_allocator)
	if db_path == "" || !os.exists(db_path) do return {}, {}

	db, oerr := memory_query_db_get(db_path, create_if_missing = false)
	if oerr != "" || db == nil do return {}, {}

	cutoff_30 := now - 30 * 86400
	cutoff_7 := now - 7 * 86400
	sql_str :: `
		SELECT
			COUNT(*),
			COALESCE(SUM(CASE WHEN max_err_streak >= 3 THEN 1 ELSE 0 END), 0),
			COALESCE(SUM(CASE WHEN max_identical_call_streak >= 3 THEN 1 ELSE 0 END), 0),
			COALESCE(SUM(interrupts), 0),
			COALESCE(SUM(CASE WHEN date_ts >= ?2 THEN 1 ELSE 0 END), 0),
			COALESCE(SUM(CASE WHEN date_ts >= ?2 AND max_err_streak >= 3 THEN 1 ELSE 0 END), 0),
			COALESCE(SUM(CASE WHEN date_ts >= ?2 AND max_identical_call_streak >= 3 THEN 1 ELSE 0 END), 0),
			COALESCE(SUM(CASE WHEN date_ts >= ?2 THEN interrupts ELSE 0 END), 0)
		FROM session_stats
		WHERE date_ts >= ?1 AND is_subagent = 0
	`

	stmt, perr := sq.prepare(db, sql_str)
	if (perr != "" || stmt == nil) && memory_query_db_invalidate_on_err(db) {
		db2, e2 := memory_query_db_get(db_path, create_if_missing = false)
		if e2 == "" && db2 != nil {
			stmt, perr = sq.prepare(db2, sql_str)
		}
	}
	if perr != "" || stmt == nil do return {}, {}
	defer sq.finalize(stmt)

	sq.bind_int64(stmt, 1, cutoff_30)
	sq.bind_int64(stmt, 2, cutoff_7)
	if sq.step(stmt) == sq.ROW {
		w30.sessions = int(sq.column_int64(stmt, 0))
		w30.err_streak_sessions = int(sq.column_int64(stmt, 1))
		w30.retry_streak_sessions = int(sq.column_int64(stmt, 2))
		w30.total_interrupts = int(sq.column_int64(stmt, 3))
		w7.sessions = int(sq.column_int64(stmt, 4))
		w7.err_streak_sessions = int(sq.column_int64(stmt, 5))
		w7.retry_streak_sessions = int(sq.column_int64(stmt, 6))
		w7.total_interrupts = int(sq.column_int64(stmt, 7))
		north_star_finalize_window(&w7)
		north_star_finalize_window(&w30)
	}
	return w7, w30
}

// Collects 7d & 30d session_stats North Star metrics plus 7d exposure log summary + top 5 items.
@(private = "package")
curator_collect_north_star :: proc(now_ts: i64 = 0, allocator := context.temp_allocator) -> (ns: North_Star_Metrics) {
	now := now_ts > 0 ? now_ts : time.now()._nsec / 1_000_000_000
	ns.w7, ns.w30 = curator_query_north_star_sessions(now)
	ns.top_recalled = make([dynamic]North_Star_Top_Item, 0, CURATOR_NORTH_STAR_TOP_LIMIT, allocator)

	exp_7, total_7 := exposure_log_stats(7, context.temp_allocator, now)
	ns.recall_hits_7d = total_7
	if len(exp_7) == 0 do return ns

	Ranked :: struct {
		id:      string,
		kind:    string,
		hits:    int,
		last_ts: i64,
	}
	ranked := make([dynamic]Ranked, 0, len(exp_7), context.temp_allocator)
	for id, st in exp_7 {
		append(&ranked, Ranked{id = id, kind = st.kind, hits = st.hits, last_ts = st.last_ts})
	}
	slice.sort_by(ranked[:], proc(a, b: Ranked) -> bool {
		if a.hits != b.hits do return a.hits > b.hits
		if a.last_ts != b.last_ts do return a.last_ts > b.last_ts
		return a.id < b.id
	})
	top_n := min(len(ranked), CURATOR_NORTH_STAR_TOP_LIMIT)
	for i in 0 ..< top_n {
		append(&ns.top_recalled, North_Star_Top_Item{
			id   = strings.clone(ranked[i].id, allocator),
			kind = strings.clone(ranked[i].kind, allocator),
			hits = ranked[i].hits,
		})
	}
	return ns
}

// Strictly read-only scan of memory/recall/{fact,lesson,preference,project}.md for entries with
// >= CURATOR_PROMOTE_MIN_HITS (3) non-holdout exposures/opens across >= CURATOR_PROMOTE_MIN_DAYS (2)
// distinct UTC days over the last CURATOR_PROMOTE_WINDOW_DAYS (60) days.
// NEVER auto-promotes without user approval.
@(private = "package")
curator_scan_promote_to_l0_candidates :: proc(
	now_ts: i64 = 0,
	allocator := context.temp_allocator,
) -> [dynamic]Curator_Promote_Candidate {
	out := make([dynamic]Curator_Promote_Candidate, allocator)
	now := now_ts > 0 ? now_ts : time.now()._nsec / 1_000_000_000

	promo := exposure_log_promotion_stats(CURATOR_PROMOTE_WINDOW_DAYS, now, context.temp_allocator)
	if len(promo) == 0 do return out

	mem_dir := memory_store_dir(context.temp_allocator)
	if mem_dir == "" || memory_is_symlink_path(mem_dir) || !os.is_dir(mem_dir) do return out
	recall_dir := fmt.tprintf("%s/recall", strings.trim_right(mem_dir, "/"))
	if memory_is_symlink_path(recall_dir) || !os.is_dir(recall_dir) do return out

	kinds := [4]string{"fact", "lesson", "preference", "project"}
	for k in kinds {
		abs := fmt.tprintf("%s/%s.md", recall_dir, k)
		raw, exists, rerr := memory_read_text_nofollow(abs, context.temp_allocator)
		if rerr != "" || !exists || raw == "" do continue

		for ln in strings.split_lines(raw, context.temp_allocator) {
			e, ok := memory_parse_entry_line(ln)
			if !ok || e.id == "" do continue
			st, has := promo[e.id]
			if !has do continue
			if st.hits < CURATOR_PROMOTE_MIN_HITS || st.distinct_days < CURATOR_PROMOTE_MIN_DAYS do continue

			append(&out, Curator_Promote_Candidate{
				id            = strings.clone(e.id, allocator),
				version       = e.version,
				kind          = k,
				rel_path      = fmt.aprintf("recall/%s.md", k, allocator = allocator),
				suggested_to  = k == "preference" ? "user" : "memory",
				hits          = st.hits,
				open_hits     = st.open_hits,
				distinct_days = st.distinct_days,
				last_ts       = st.last_ts,
				preview       = strings.clone(cut_utf8(memory_redact(e.text, context.temp_allocator), 120), allocator),
			})
		}
	}

	slice.sort_by(out[:], proc(a, b: Curator_Promote_Candidate) -> bool {
		if a.hits != b.hits do return a.hits > b.hits
		if a.distinct_days != b.distinct_days do return a.distinct_days > b.distinct_days
		return a.id < b.id
	})
	return out
}

// Strictly read-only Loaded capacity health for USER.md and MEMORY.md (budget chars excluding refs:...).
// When utilization >= 75%, lists up to CURATOR_LOADED_OLDEST_LIMIT oldest unlocked entries for user
// review without claiming they were "unused".
@(private = "package")
curator_collect_loaded_health :: proc(
	now_ts: i64 = 0,
	allocator := context.temp_allocator,
) -> (lh: Curator_Loaded_Health) {
	now := now_ts > 0 ? now_ts : time.now()._nsec / 1_000_000_000
	lh.user = Curator_Loaded_File_Health{
		file            = "USER.md",
		cap             = MEMORY_USER_CAP,
		oldest_unlocked = make([dynamic]Curator_Loaded_Oldest_Entry, allocator),
	}
	lh.memory = Curator_Loaded_File_Health{
		file            = "MEMORY.md",
		cap             = MEMORY_MEMORY_CAP,
		oldest_unlocked = make([dynamic]Curator_Loaded_Oldest_Entry, allocator),
	}

	mem_dir := memory_store_dir(context.temp_allocator)
	if mem_dir == "" || memory_is_symlink_path(mem_dir) || !os.is_dir(mem_dir) do return lh
	trimmed_dir := strings.trim_right(mem_dir, "/")
	ledger_ts := ledger_memory_entry_last_ts(context.temp_allocator)

	inspect_one :: proc(
		abs_path, target: string,
		fh: ^Curator_Loaded_File_Health,
		ledger_ts: map[string]i64,
		now: i64,
		allocator: runtime.Allocator,
	) {
		raw, exists, rerr := memory_read_text_nofollow(abs_path, context.temp_allocator)
		if rerr != "" || !exists || raw == "" do return
		fh.chars = memory_budget_runes(raw, memory_ref_overhead_for_target(target))
		if fh.cap > 0 {
			fh.percent = f64(fh.chars) * 100.0 / f64(fh.cap)
		}
		fh.at_warn = fh.percent >= CURATOR_LOADED_WARN_PCT

		Cand :: struct {
			entry:   Curator_Loaded_Oldest_Entry,
			ref_ts:  i64,
			line_ix: int,
		}
		cands := make([dynamic]Cand, 0, 16, context.temp_allocator)

		line_ix := 0
		for ln in strings.split_lines(raw, context.temp_allocator) {
			line_ix += 1
			e, ok := memory_parse_entry_line(ln, MEMORY_REFS_MAX_LOADED)
			if !ok || e.id == "" do continue
			fh.entry_count += 1
			if e.locked || curator_memory_line_is_pinned(ln) do continue
			fh.unlocked_count += 1
			if fh.at_warn {
				// Legacy entries without a ledger timestamp fall back to 0 (with line_ix tie-break)
				// so they sort as OLDEST unlocked for review rather than newest via file mtime.
				ref_ts: i64 = 0
				if lts, has := ledger_ts[e.id]; has && lts > 0 {
					ref_ts = lts
				}
				age_days := ref_ts > 0 ? int(max(now - ref_ts, 0) / 86400) : 0
				append(&cands, Cand{
					entry = Curator_Loaded_Oldest_Entry{
						id          = e.id,
						version     = e.version,
						kind        = e.kind,
						age_days    = age_days,
						age_unknown = ref_ts == 0,
						preview     = cut_utf8(memory_redact(e.text, context.temp_allocator), 120),
					},
					ref_ts  = ref_ts,
					line_ix = line_ix,
				})
			}
		}

		if fh.at_warn && len(cands) > 0 {
			slice.sort_by(cands[:], proc(a, b: Cand) -> bool {
				if a.ref_ts != b.ref_ts do return a.ref_ts < b.ref_ts
				return a.line_ix < b.line_ix
			})
			lim := min(len(cands), CURATOR_LOADED_OLDEST_LIMIT)
			for i in 0 ..< lim {
				append(&fh.oldest_unlocked, Curator_Loaded_Oldest_Entry{
					id          = strings.clone(cands[i].entry.id, allocator),
					version     = cands[i].entry.version,
					kind        = strings.clone(cands[i].entry.kind, allocator),
					age_days    = cands[i].entry.age_days,
					age_unknown = cands[i].entry.age_unknown,
					preview     = strings.clone(cands[i].entry.preview, allocator),
				})
			}
		}
	}

	inspect_one(fmt.tprintf("%s/USER.md", trimmed_dir), "user", &lh.user, ledger_ts, now, allocator)
	inspect_one(fmt.tprintf("%s/MEMORY.md", trimmed_dir), "memory", &lh.memory, ledger_ts, now, allocator)
	return lh
}

@(private = "file")
curator_search_health_finalize :: proc(w: ^Curator_Search_Health_Window, lats: []i64) {
	if w.searches > 0 {
		w.zero_hit_rate = f64(w.zero_hits) / f64(w.searches)
		w.search_to_open_ratio = f64(w.opens) / f64(w.searches)
	}
	if len(lats) > 0 {
		slice.sort(lats)
		idx := int(math.ceil(0.95 * f64(len(lats)))) - 1
		if idx < 0 do idx = 0
		if idx >= len(lats) do idx = len(lats) - 1
		w.p95_latency_ms = lats[idx]
	}
}

// Summarizes short-window (7d / 30d) search health telemetry strictly from memory-metrics.jsonl
// (and rotated memory-metrics.jsonl.1 if present), read-only via O_NOFOLLOW.
@(private = "package")
curator_collect_search_health :: proc(now_ts: i64 = 0) -> (sh: Curator_Search_Health) {
	now := now_ts > 0 ? now_ts : time.now()._nsec / 1_000_000_000
	mpath := memory_metrics_path(context.temp_allocator)
	if mpath == "" do return sh

	cutoff_30 := now - 30 * 86400
	cutoff_7 := now - 7 * 86400
	LAT_CAP :: 16384
	lats_7 := make([dynamic]i64, 0, 64, context.temp_allocator)
	lats_30 := make([dynamic]i64, 0, 128, context.temp_allocator)

	parse_ts :: proc(o: json.Object) -> (ts: i64, ok: bool) {
		#partial switch v in o["ts"] {
		case json.String:
			t, consumed := time.rfc3339_to_time_utc(string(v))
			if consumed > 0 do return time.time_to_unix(t), true
		case json.Integer:
			if v > 0 do return i64(v), true
		case json.Float:
			if v > 0 do return i64(v), true
		}
		return 0, false
	}

	scan_file :: proc(
		path: string,
		cutoff_7, cutoff_30: i64,
		sh: ^Curator_Search_Health,
		lats_7, lats_30: ^[dynamic]i64,
		earliest_ts: ^i64,
		saw_file: ^bool,
	) {
		if path == "" || memory_is_symlink_path(path) do return
		raw, rok := curator_read_tail_nofollow(path, LOG_FILE_CAP, context.temp_allocator)
		if !rok || raw == "" do return
		saw_file^ = true
		for ln in strings.split_lines(raw, context.temp_allocator) {
			t := strings.trim_space(ln)
			if t == "" || t[0] != '{' do continue
			o, ok := memory_parse_jsonl_object(t, context.temp_allocator)
			if !ok do continue
			ts, tok := parse_ts(o)
			if !tok || ts <= 0 do continue
			if earliest_ts^ == 0 || ts < earliest_ts^ {
				earliest_ts^ = ts
			}
			if ts < cutoff_30 do continue
			op_v, op_ok := o["op"].(json.String)
			if !op_ok do continue
			in_7 := ts >= cutoff_7
			switch string(op_v) {
			case "search":
				sh.w30.searches += 1
				if in_7 do sh.w7.searches += 1
				is_zero := false
				if zv, zok := o["zero_hit"].(json.Boolean); zok {
					is_zero = bool(zv)
				} else if hv, hok := o["hits"].(json.Integer); hok {
					is_zero = hv == 0
				}
				if is_zero {
					sh.w30.zero_hits += 1
					if in_7 do sh.w7.zero_hits += 1
				}
				lat: i64 = -1
				#partial switch lv in o["latency_ms"] {
				case json.Integer: if lv >= 0 do lat = i64(lv)
				case json.Float:   if lv >= 0 do lat = i64(lv)
				}
				if lat >= 0 {
					if len(lats_30^) < LAT_CAP do append(lats_30, lat)
					if in_7 && len(lats_7^) < LAT_CAP do append(lats_7, lat)
				}
			case "open":
				found := true
				if fv, fok := o["found"].(json.Boolean); fok {
					found = bool(fv)
				}
				if found {
					sh.w30.opens += 1
					if in_7 do sh.w7.opens += 1
				}
			}
		}
	}

	earliest_ts: i64 = 0
	has_rotated := false
	has_active := false
	rot_path := fmt.tprintf("%s.1", mpath)
	scan_file(rot_path, cutoff_7, cutoff_30, &sh, &lats_7, &lats_30, &earliest_ts, &has_rotated)
	scan_file(mpath, cutoff_7, cutoff_30, &sh, &lats_7, &lats_30, &earliest_ts, &has_active)
	if has_rotated && earliest_ts > 0 {
		if earliest_ts > cutoff_30 do sh.w30.window_truncated = true
		if earliest_ts > cutoff_7  do sh.w7.window_truncated = true
	}
	curator_search_health_finalize(&sh.w7, lats_7[:])
	curator_search_health_finalize(&sh.w30, lats_30[:])
	return sh
}

Curator_Report_Data :: struct {
	generated_ts:            i64,
	first_run_report_only:   bool,
	applied_archival:        bool,
	ledger_stats:            [Ledger_Kind]Ledger_Kind_Weekly_Stat,
	skills:                  [dynamic]Curator_Skill_Summary,
	stale_candidates:        int,
	archive_candidates:      int,
	marked_stale_count:      int,
	archived_count:          int,
	mods:                    [dynamic]Curator_Mod_Row,
	mod_archive_candidates:  int,
	mods_archived_count:     int,
	recall_decay_candidates:     [dynamic]Curator_Recall_Decay_Candidate,
	recall_decay_skipped_reason: string,
	recall_archival_paused:      bool,
	recall_archived_count:       int,
	recall_deferred_files:       int,
	quarantine_candidates:       [dynamic]Curator_Quarantine_Candidate,
	quarantine_archived_count:   int,
	quarantine_deferred_files:   int,
	quarantine_window_truncated: bool,
	native_import:               Native_Memory_Summary,
	native_import_paused:        bool,
	promote_to_l0:               [dynamic]Curator_Promote_Candidate,
	loaded_health:               Curator_Loaded_Health,
	search_health:               Curator_Search_Health,
	north_star:                  North_Star_Metrics,
	routing:                     Routing_Insights,
	papercut_total:          int,
	papercut_groups:         [dynamic]Papercut_Group,
	high_undo_areas:         [dynamic]string,
	papercut_hotspots:       [dynamic]string,
	drift_report:            Rule_Drift_Report,
	prune_candidates:        [dynamic]Rule_Prune_Candidate,
	report_md:               string,
}

// Pure read-only structural invariants over Curator_Report_Data (never mutates state or disk).
@(private = "package")
curator_report_check :: proc(rep: Curator_Report_Data) -> string {
	if rep.generated_ts <= 0 do return "invalid generated_ts"
	if rep.first_run_report_only && rep.applied_archival do return "first run applied archival"
	if !rep.applied_archival {
		if rep.marked_stale_count != 0 || rep.archived_count != 0 || rep.mods_archived_count != 0 ||
		   rep.recall_archived_count != 0 || rep.quarantine_archived_count != 0 {
			return "report-only run recorded archival mutations"
		}
	}
	if rep.recall_archival_paused && (rep.recall_archived_count != 0 || rep.quarantine_archived_count != 0) {
		return "paused learning archived recall or quarantine entries"
	}

	// Skills summary accounting & protection invariants.
	sk_stale, sk_marked, sk_arch_cand, sk_archived := 0, 0, 0, 0
	for sk, i in rep.skills {
		if sk.name == "" || (i > 0 && rep.skills[i - 1].name >= sk.name) {
			return "skills unsorted or duplicate"
		}
		if sk.idle_days < 0 || sk.usage_count < 0 || sk.usage_events < 0 do return "negative skill counters"
		protected := sk.created_by != "agent" || sk.pinned || sk.locked
		if protected && sk.lifecycle_flag != "" do return "protected skill flagged by curator"
		switch sk.lifecycle_flag {
		case "":
		case "stale_candidate":
			sk_stale += 1
		case "marked_stale":
			sk_stale += 1
			sk_marked += 1
			if sk.status != "stale" do return "marked_stale skill status mismatch"
		case "archive_candidate":
			sk_arch_cand += 1
		case "archived":
			sk_arch_cand += 1
			sk_archived += 1
			if sk.status != "archived" do return "archived skill status mismatch"
		case:
			return "unknown skill lifecycle_flag"
		}
	}
	if sk_stale != rep.stale_candidates || sk_marked != rep.marked_stale_count ||
	   sk_arch_cand != rep.archive_candidates || sk_archived != rep.archived_count {
		return "skill summary counts mismatch"
	}

	// Recall decay plan invariants (Recall-only, 1-file-per-run atomic batch).
	if rep.recall_decay_skipped_reason != "" {
		if len(rep.recall_decay_candidates) != 0 || rep.recall_archived_count != 0 {
			return "skipped recall decay reported candidates or archival"
		}
	}
	decay_ids := make(map[string]bool, len(rep.recall_decay_candidates), context.temp_allocator)
	decay_has_dup := false
	decay_arch_n := 0
	decay_arch_rel := ""
	decay_arch_cid: u64 = 0
	for c, i in rep.recall_decay_candidates {
		if c.id == "" do return "empty recall decay id"
		if decay_ids[c.id] do decay_has_dup = true
		decay_ids[c.id] = true
		if c.rel_path != fmt.tprintf("recall/%s.md", c.kind) || !curator_recall_rel_ok(c.rel_path) {
			return "recall decay candidate outside recall files"
		}
		if c.age_days < CURATOR_RECALL_DECAY_DAYS || c.exposures_60d != 0 do return "recall decay threshold violated"
		if i > 0 {
			prev := rep.recall_decay_candidates[i - 1]
			if prev.rel_path > c.rel_path || (prev.rel_path == c.rel_path && prev.id > c.id) {
				return "recall decay candidates unsorted"
			}
		}
		if c.archived {
			if c.change_id == 0 do return "archived decay candidate missing change_id"
			if decay_arch_n == 0 {
				decay_arch_rel = c.rel_path
				decay_arch_cid = c.change_id
			} else if c.rel_path != decay_arch_rel || c.change_id != decay_arch_cid {
				return "recall decay archived across multiple files or change_ids in one run"
			}
			decay_arch_n += 1
		} else if c.change_id != 0 {
			return "unarchived decay candidate carried change_id"
		}
	}
	if rep.recall_deferred_files < 0 ||
	   (!decay_has_dup && decay_arch_n != rep.recall_archived_count) ||
	   (decay_has_dup && ((decay_arch_n == 0) != (rep.recall_archived_count == 0) || rep.recall_archived_count < decay_arch_n)) {
		return "recall decay archival count mismatch"
	}

	// Quarantine invariants (Recall-only, statistical thresholds, 1-file-per-run atomic batch).
	q_ids := make(map[string]bool, len(rep.quarantine_candidates), context.temp_allocator)
	q_has_dup := false
	q_arch_n := 0
	q_arch_rel := ""
	q_arch_cid: u64 = 0
	for c, i in rep.quarantine_candidates {
		if c.id == "" do return "empty quarantine id"
		if q_ids[c.id] do q_has_dup = true
		q_ids[c.id] = true
		if c.rel_path != fmt.tprintf("recall/%s.md", c.kind) || !curator_recall_rel_ok(c.rel_path) {
			return "quarantine candidate outside recall files"
		}
		if c.exposed_count < CURATOR_QUARANTINE_MIN_EXPOSED || c.holdout_count < CURATOR_QUARANTINE_MIN_HOLDOUT ||
		   c.exposed_bad < 0 || c.exposed_bad > c.exposed_count ||
		   c.holdout_bad < 0 || c.holdout_bad > c.holdout_count ||
		   c.delta <= CURATOR_QUARANTINE_DELTA_MIN || c.z_score < CURATOR_QUARANTINE_Z_MIN {
			return "quarantine statistical guardrail violated"
		}
		if i > 0 {
			prev := rep.quarantine_candidates[i - 1]
			if prev.rel_path > c.rel_path ||
			   (prev.rel_path == c.rel_path && prev.delta < c.delta) ||
			   (prev.rel_path == c.rel_path && prev.delta == c.delta && prev.id > c.id) {
				return "quarantine candidates unsorted"
			}
		}
		if c.archived {
			if c.change_id == 0 do return "archived quarantine candidate missing change_id"
			if q_arch_n == 0 {
				q_arch_rel = c.rel_path
				q_arch_cid = c.change_id
			} else if c.rel_path != q_arch_rel || c.change_id != q_arch_cid {
				return "quarantine archived across multiple files or change_ids in one run"
			}
			q_arch_n += 1
		} else if c.change_id != 0 {
			return "unarchived quarantine candidate carried change_id"
		}
	}
	if rep.quarantine_deferred_files < 0 ||
	   (!q_has_dup && q_arch_n != rep.quarantine_archived_count) ||
	   (q_has_dup && ((q_arch_n == 0) != (rep.quarantine_archived_count == 0) || rep.quarantine_archived_count < q_arch_n)) {
		return "quarantine archival count mismatch"
	}

	// Shared 1-file-per-run ARCHIVE.md budget between quarantine and decay.
	if rep.quarantine_archived_count > 0 && rep.recall_archived_count > 0 {
		return "quarantine and recall decay both archived in the same run"
	}
	if rep.quarantine_archived_count > 0 && len(rep.recall_decay_candidates) > 0 && rep.recall_deferred_files <= 0 {
		return "recall decay not marked deferred when quarantine used archive budget"
	}

	// Promote-to-L0 invariants (read-only suggestions).
	for c, i in rep.promote_to_l0 {
		if c.id == "" do return "empty promote_to_l0 id"
		if c.rel_path != fmt.tprintf("recall/%s.md", c.kind) || !curator_recall_rel_ok(c.rel_path) {
			return "promote_to_l0 candidate outside recall files"
		}
		want_to := c.kind == "preference" ? "user" : "memory"
		if c.suggested_to != want_to do return "promote_to_l0 suggested_to mismatch"
		if c.hits < CURATOR_PROMOTE_MIN_HITS || c.distinct_days < CURATOR_PROMOTE_MIN_DAYS ||
		   c.open_hits < 0 || c.open_hits > c.hits || c.distinct_days > c.hits || len(c.preview) > 120 {
			return "promote_to_l0 threshold or bounds violated"
		}
		if i > 0 {
			prev := rep.promote_to_l0[i - 1]
			if prev.hits < c.hits ||
			   (prev.hits == c.hits && prev.distinct_days < c.distinct_days) ||
			   (prev.hits == c.hits && prev.distinct_days == c.distinct_days && prev.id > c.id) {
				return "promote_to_l0 candidates unsorted"
			}
		}
	}

	// Loaded capacity health invariants.
	check_loaded :: proc(fh: Curator_Loaded_File_Health, want_file: string, want_cap: int) -> string {
		if fh.file != want_file || fh.cap != want_cap do return "loaded health metadata mismatch"
		if fh.chars < 0 || fh.percent < 0 || fh.entry_count < 0 || fh.unlocked_count < 0 || fh.unlocked_count > fh.entry_count {
			return "invalid loaded health counts"
		}
		if fh.at_warn != (fh.percent >= CURATOR_LOADED_WARN_PCT) do return "loaded health at_warn mismatch"
		if !fh.at_warn {
			if len(fh.oldest_unlocked) != 0 do return "oldest_unlocked populated below warn threshold"
			return ""
		}
		if len(fh.oldest_unlocked) > min(fh.unlocked_count, CURATOR_LOADED_OLDEST_LIMIT) {
			return "oldest_unlocked exceeds limit or unlocked_count"
		}
		saw_known := false
		for oe, i in fh.oldest_unlocked {
			if oe.id == "" || oe.age_days < 0 || len(oe.preview) > 120 {
				return "invalid oldest_unlocked entry"
			}
			if oe.age_unknown {
				if saw_known do return "legacy unknown-age entry sorted after known-age entry"
			} else {
				if saw_known && fh.oldest_unlocked[i - 1].age_days < oe.age_days {
					return "oldest_unlocked not sorted oldest-first"
				}
				saw_known = true
			}
		}
		return ""
	}
	if err := check_loaded(rep.loaded_health.user, "USER.md", MEMORY_USER_CAP); err != "" do return err
	if err := check_loaded(rep.loaded_health.memory, "MEMORY.md", MEMORY_MEMORY_CAP); err != "" do return err

	// Search health & North Star 7d <= 30d window monotonicity.
	s7, s30 := rep.search_health.w7, rep.search_health.w30
	if s7.searches < 0 || s7.zero_hits < 0 || s7.zero_hits > s7.searches || s7.opens < 0 || s7.p95_latency_ms < 0 ||
	   s30.searches < 0 || s30.zero_hits < 0 || s30.zero_hits > s30.searches || s30.opens < 0 || s30.p95_latency_ms < 0 ||
	   s7.searches > s30.searches || s7.zero_hits > s30.zero_hits || s7.opens > s30.opens ||
	   (s7.window_truncated && !s30.window_truncated) {
		return "search health window invariant violated"
	}
	n7, n30 := rep.north_star.w7, rep.north_star.w30
	if n7.sessions < 0 || n7.err_streak_sessions < 0 || n7.err_streak_sessions > n7.sessions ||
	   n7.retry_streak_sessions < 0 || n7.retry_streak_sessions > n7.sessions || n7.total_interrupts < 0 ||
	   n30.sessions < 0 || n30.err_streak_sessions < 0 || n30.err_streak_sessions > n30.sessions ||
	   n30.retry_streak_sessions < 0 || n30.retry_streak_sessions > n30.sessions || n30.total_interrupts < 0 ||
	   n7.sessions > n30.sessions || n7.err_streak_sessions > n30.err_streak_sessions ||
	   n7.retry_streak_sessions > n30.retry_streak_sessions || n7.total_interrupts > n30.total_interrupts ||
	   rep.north_star.recall_hits_7d < 0 || len(rep.north_star.top_recalled) > CURATOR_NORTH_STAR_TOP_LIMIT {
		return "north star window invariant violated"
	}
	for it, i in rep.north_star.top_recalled {
		if it.id == "" || it.hits <= 0 || (i > 0 && rep.north_star.top_recalled[i - 1].hits < it.hits) {
			return "north star top_recalled invalid or unsorted"
		}
	}
	return ""
}

curator_build_report :: proc(
	apply_archival: bool,
	now_ts: i64 = 0,
	allocator := context.temp_allocator,
	record_run := true,
) -> (rep: Curator_Report_Data, err: string) {
	now := now_ts > 0 ? now_ts : time.now()._nsec / 1_000_000_000
	rep.generated_ts = now
	rep.skills = make([dynamic]Curator_Skill_Summary, allocator)
	rep.mods = make([dynamic]Curator_Mod_Row, allocator)
	rep.high_undo_areas = make([dynamic]string, allocator)
	rep.papercut_hotspots = make([dynamic]string, allocator)

	// Track first-run safety guard: first curator run is ALWAYS report-only.
	sync.lock(&curator_mu)
	run_st := curator_state_load_locked()
	is_first_run := run_st.run_count == 0
	do_apply := record_run && apply_archival && !is_first_run
	rep.first_run_report_only = is_first_run
	rep.applied_archival = do_apply
	if record_run {
		run_st.run_count += 1
		run_st.last_run_ts = now
		curator_state_save_locked(run_st)
	}
	sync.unlock(&curator_mu)

	// 1. Ledger & undo metrics over last 7 days broken down by Ledger_Kind.
	rep.ledger_stats = ledger_weekly_kind_stats(now - 7 * 86400)
	for k in Ledger_Kind {
		st := rep.ledger_stats[k]
		if st.total >= 3 && st.undo_rate >= 0.25 {
			append(&rep.high_undo_areas, fmt.aprintf("%s (%d/%d = %.0f%%)", LEDGER_KIND_NAMES[k], st.reverted, st.total, st.undo_rate * 100.0, allocator = allocator))
		}
	}

	// 2. Skill lifecycle, stale/archive detection, and usage/cost summary.
	records, serr := skills_scan_all(context.temp_allocator)
	if serr != "" do return rep, serr
	usage_agg := curator_read_skill_usage(context.temp_allocator)

	for rec in records {
		ua := usage_agg[rec.meta.name]
		ref_ts := rec.meta.last_used_ts
		if ua.last_ts > ref_ts do ref_ts = ua.last_ts
		if ref_ts == 0 {
			ref_ts = rec.first_seen_ts > 0 ? rec.first_seen_ts : curator_file_mtime(rec.abs_path)
		}
		idle_days := ref_ts > 0 ? int(max(now - ref_ts, 0) / 86400) : 0

		eff_status := rec.effective_status
		flag := ""

		// Only agent-authored, non-pinned, non-locked, non-archived skills are eligible.
		eligible := rec.meta.created_by == "agent" && !rec.meta.pinned && !rec.meta.locked && eff_status != "archived"
		if eligible {
			if idle_days >= CURATOR_ARCHIVE_DAYS {
				rep.archive_candidates += 1
				if do_apply {
					_, changed, terr := skill_curator_transition(rec.meta.name, "archived", fmt.tprintf("unused for %d days (>= %d)", idle_days, CURATOR_ARCHIVE_DAYS))
					if terr == "" && changed {
						eff_status = "archived"
						flag = "archived"
						rep.archived_count += 1
					} else {
						flag = "archive_candidate"
					}
				} else {
					flag = "archive_candidate"
				}
			} else if idle_days >= CURATOR_STALE_DAYS {
				rep.stale_candidates += 1
				if do_apply && eff_status != "stale" {
					// Persist original idle clock before rewriting SKILL.md bumps mtime.
					if rec.meta.last_used_ts == 0 && ua.last_ts == 0 && rec.first_seen_ts == 0 && ref_ts > 0 {
						skills_record_first_seen(rec.meta.name, ref_ts)
					}
					_, changed, terr := skill_curator_transition(rec.meta.name, "stale", fmt.tprintf("unused for %d days (>= %d)", idle_days, CURATOR_STALE_DAYS))
					if terr == "" && changed {
						eff_status = "stale"
						flag = "marked_stale"
						rep.marked_stale_count += 1
					} else {
						flag = "stale_candidate"
					}
				} else {
					flag = "stale_candidate"
				}
			}
		}

		append(&rep.skills, Curator_Skill_Summary{
			name           = strings.clone(rec.meta.name, allocator),
			created_by     = strings.clone(rec.meta.created_by, allocator),
			status         = strings.clone(eff_status, allocator),
			pinned         = rec.meta.pinned,
			locked         = rec.meta.locked,
			usage_count    = rec.meta.usage_count,
			usage_events   = ua.events,
			cost_delta_usd = ua.cost_delta_usd,
			idle_days      = idle_days,
			lifecycle_flag = flag,
		})
	}
	slice.sort_by(rep.skills[:], proc(a, b: Curator_Skill_Summary) -> bool {
		return a.name < b.name
	})

	// 2b. Mod usage, claim/metric before-and-after, and 30-day unused agent mod archival.
	if mod_host.init {
		mod_host_flush_metrics()
		cmd_counts: map[string]int
		cmd_counts_ptr: ^map[string]int = nil
		if mod_any_uses_command_metric() {
			cmd_counts, _ = mod_build_command_counts(context.temp_allocator)
			cmd_counts_ptr = &cmd_counts
		}
		mod_ids := make([dynamic]string, 0, len(mod_host.mods), context.temp_allocator)
		for id, _ in mod_host.mods do append(&mod_ids, id)
		slice.sort(mod_ids[:])
		for id in mod_ids {
			r := mod_host.mods[id]
			dm := mod_display_manifest(r)
			cby := dm != nil && dm.created_by != "" ? dm.created_by : "user"
			claim := dm != nil ? dm.claim : ""
			metric := dm != nil ? dm.metric : ""
			ref_ts := r.last_used_ts
			if ref_ts == 0 {
				ref_ts = r.first_seen_ts > 0 ? r.first_seen_ts : (r.dir != "" ? curator_file_mtime(r.dir) : 0)
			}
			idle_days := ref_ts > 0 ? int(max(now - ref_ts, 0) / 86400) : 0
			cur_m := mod_effective_current_metric(r, cmd_counts_ptr)

			eligible := cby != "user" && !r.archived && idle_days >= CURATOR_ARCHIVE_DAYS
			arch_cand := eligible
			archived_now := r.archived
			if eligible {
				rep.mod_archive_candidates += 1
				if do_apply {
					did_arch, aerr := mod_host_archive_unused(id, fmt.tprintf("unused for %d days (>= %d)", idle_days, CURATOR_ARCHIVE_DAYS))
					if aerr == "" && did_arch {
						archived_now = true
						rep.mods_archived_count += 1
					}
				}
			}
			append(&rep.mods, Curator_Mod_Row{
				id                = strings.clone(id, allocator),
				created_by        = strings.clone(cby, allocator),
				status            = strings.clone(enum_wire_name(mod_status(r)), allocator),
				claim             = strings.clone(claim, allocator),
				metric            = strings.clone(metric, allocator),
				use_count         = r.use_count,
				error_count       = r.error_count_total,
				total_ms          = r.total_ms,
				idle_days         = idle_days,
				baseline_metric   = r.baseline_metric,
				current_metric    = cur_m,
				archive_candidate = arch_cand,
				archived          = archived_now,
			})
		}
	}

	// 2c. Outcome-based auto-quarantine and 60-day zero-exposure Recall memory decay
	//     (unlocked/unpinned Recall entries only; NEVER touches locked entries or USER.md / MEMORY.md).
	//     BOTH share the exact 1-file-per-run atomic Memory_File_Batch budget so ARCHIVE.md is
	//     written at most once per curator run and 1-click Ledger_Undo is never superseded.
	rep.quarantine_candidates, rep.quarantine_window_truncated = curator_scan_quarantine_candidates(now, allocator)
	rep.recall_decay_candidates, rep.recall_decay_skipped_reason = curator_scan_recall_decay_candidates(now, allocator)
	if do_apply {
		if !atlas_learning_active() {
			rep.recall_archival_paused = true
		} else {
			archive_budget_used := false
			if len(rep.quarantine_candidates) > 0 {
				rep.quarantine_archived_count, rep.quarantine_deferred_files = curator_apply_quarantine(rep.quarantine_candidates[:])
				if rep.quarantine_archived_count > 0 {
					archive_budget_used = true
				}
			}
			if len(rep.recall_decay_candidates) > 0 {
				if archive_budget_used {
					rep.recall_deferred_files = curator_count_distinct_recall_files(rep.recall_decay_candidates[:])
				} else {
					rep.recall_archived_count, rep.recall_deferred_files = curator_apply_recall_decay(rep.recall_decay_candidates[:])
				}
			}
		}
	}

	// 2d. Read-only native Claude Code & Codex memory evidence summary.
	//     Strictly gated on atlas_learning_active(): when Atlas learning is off or paused, NEVER
	//     reads ~/.claude or ~/.codex files. Also skipped during normal unit tests / test_mode
	//     unless explicitly opted in via curator_allow_native_default_scan_for_test.
	if !atlas_learning_active() {
		rep.native_import_paused = true
	} else if record_run && (curator_allow_native_default_scan_for_test || (!ODIN_TEST && !test_mode())) {
		_, _ = native_memory_scan_default(now, context.temp_allocator)
	}
	rep.native_import = native_memory_load_summary()

	// 3. Papercut clusters.
	rep.papercut_total, rep.papercut_groups = papercut_collect_groups(allocator)
	for g in rep.papercut_groups {
		if g.count >= 2 {
			append(&rep.papercut_hotspots, fmt.aprintf("%s/%s (%d)", g.target_kind, g.target_name, g.count, allocator = allocator))
		}
	}

	// 4. Cross-harness drift lint.
	rep.drift_report, _ = rule_run_drift_lint(0, allocator)

	// 5. Instruction rule pruning candidates.
	rep.prune_candidates, _ = rule_find_prune_candidates(RULE_PRUNE_DEFAULT_AGE_DAYS, now, allocator)

	// 5b. North Star metrics (7d & 30d session_stats + 7d recall/skill exposures),
	//     exposure-driven Promote-to-L0 candidates (read-only; never auto-promoted),
	//     Loaded capacity health (USER.md / MEMORY.md), and 7d/30d search health telemetry.
	rep.north_star = curator_collect_north_star(now, allocator)
	rep.promote_to_l0 = curator_scan_promote_to_l0_candidates(now, allocator)
	rep.loaded_health = curator_collect_loaded_health(now, allocator)
	rep.search_health = curator_collect_search_health(now)

	// 5c. Learned model/harness routing insights (60d window, >= 10 sessions per cell, >= 0.12 bad-rate spread).
	rep.routing = routing_query_insights(ROUTING_DEFAULT_WINDOW_DAYS, ROUTING_DEFAULT_MIN_SESSIONS, now, allocator)

	// 6. Compact Markdown report.
	mb := strings.builder_make(allocator)
	strings.write_string(&mb, "# Atlas Weekly Curator Report\n\n")
	if rep.first_run_report_only {
		strings.write_string(&mb, "_First run: report-only mode (no skills, mods, or recall memories archived)._\n\n")
	} else if rep.applied_archival {
		fmt.sbprintf(&mb, "_Applied lifecycle updates: %d skills marked stale, %d skills archived, %d mods archived, %d recall memories archived, %d memories quarantined._\n\n",
			rep.marked_stale_count, rep.archived_count, rep.mods_archived_count, rep.recall_archived_count, rep.quarantine_archived_count)
	}

	strings.write_string(&mb, "## North Star Metrics (7d & 30d)\n")
	fmt.sbprintf(&mb, "- 7d: %d sessions, %.1f%% error streak (>=3), %.1f%% identical retry streak (>=3), %.2f interrupts/session\n",
		rep.north_star.w7.sessions, rep.north_star.w7.err_streak_pct, rep.north_star.w7.retry_streak_pct, rep.north_star.w7.interrupts_per_session)
	fmt.sbprintf(&mb, "- 30d: %d sessions, %.1f%% error streak (>=3), %.1f%% identical retry streak (>=3), %.2f interrupts/session\n",
		rep.north_star.w30.sessions, rep.north_star.w30.err_streak_pct, rep.north_star.w30.retry_streak_pct, rep.north_star.w30.interrupts_per_session)
	fmt.sbprintf(&mb, "- Helped %d times this week", rep.north_star.recall_hits_7d)
	if len(rep.north_star.top_recalled) > 0 {
		strings.write_string(&mb, " (top recalled: ")
		for item, i in rep.north_star.top_recalled {
			if i > 0 do strings.write_string(&mb, ", ")
			if item.kind != "" {
				fmt.sbprintf(&mb, "%s:%s (%d)", item.kind, item.id, item.hits)
			} else {
				fmt.sbprintf(&mb, "%s (%d)", item.id, item.hits)
			}
		}
		strings.write_byte(&mb, ')')
	}
	strings.write_string(&mb, "\n\n## Search Health Telemetry (7d & 30d)\n")
	w7_trunc := rep.search_health.w7.window_truncated ? " [window truncated by log rotation]" : ""
	w30_trunc := rep.search_health.w30.window_truncated ? " [window truncated by log rotation]" : ""
	fmt.sbprintf(&mb, "- 7d: %d searches, %.1f%% zero-hit (%d), %d opens (open/search=%.2f), p95=%dms%s\n",
		rep.search_health.w7.searches, rep.search_health.w7.zero_hit_rate * 100.0, rep.search_health.w7.zero_hits,
		rep.search_health.w7.opens, rep.search_health.w7.search_to_open_ratio, rep.search_health.w7.p95_latency_ms, w7_trunc)
	fmt.sbprintf(&mb, "- 30d: %d searches, %.1f%% zero-hit (%d), %d opens (open/search=%.2f), p95=%dms%s\n",
		rep.search_health.w30.searches, rep.search_health.w30.zero_hit_rate * 100.0, rep.search_health.w30.zero_hits,
		rep.search_health.w30.opens, rep.search_health.w30.search_to_open_ratio, rep.search_health.w30.p95_latency_ms, w30_trunc)

	strings.write_string(&mb, "\n## Promote to Loaded (L0) Candidates\n")
	strings.write_string(&mb, "_Recall entries exposed or opened >= 3 times across >= 2 distinct days (last 60d). Never auto-promoted; promote via Atlas UI or `memory_curate move`._\n")
	if len(rep.promote_to_l0) == 0 {
		strings.write_string(&mb, "- None.\n")
	} else {
		for cand in rep.promote_to_l0 {
			fmt.sbprintf(&mb, "- ^%s (%s -> %s, hits=%d, opens=%d, days=%d): %s\n",
				cand.id, cand.rel_path, cand.suggested_to, cand.hits, cand.open_hits, cand.distinct_days, cand.preview)
		}
	}

	strings.write_string(&mb, "\n## Loaded Memory Capacity Health\n")
	write_loaded_health_md :: proc(mb: ^strings.Builder, fh: Curator_Loaded_File_Health) {
		warn_s := fh.at_warn ? " [>=75% full — review oldest unlocked entries]" : ""
		fmt.sbprintf(mb, "- %s: %d / %d chars (%.1f%%, %d entries, %d unlocked)%s\n",
			fh.file, fh.chars, fh.cap, fh.percent, fh.entry_count, fh.unlocked_count, warn_s)
		if fh.at_warn {
			for oe in fh.oldest_unlocked {
				if oe.age_unknown {
					fmt.sbprintf(mb, "  - oldest unlocked for review: ^%s (v%d, %s, age=legacy/unknown): %s\n",
						oe.id, oe.version, oe.kind, oe.preview)
				} else {
					fmt.sbprintf(mb, "  - oldest unlocked for review: ^%s (v%d, %s, age=%dd): %s\n",
						oe.id, oe.version, oe.kind, oe.age_days, oe.preview)
				}
			}
		}
	}
	write_loaded_health_md(&mb, rep.loaded_health.user)
	write_loaded_health_md(&mb, rep.loaded_health.memory)
	strings.write_string(&mb, "\n")

	strings.write_string(&mb, "## Ledger & Undo Rates (7d)\n")
	for k in Ledger_Kind {
		st := rep.ledger_stats[k]
		fmt.sbprintf(&mb, "- %s: %d changes, %d undone (%.0f%%)\n", LEDGER_KIND_NAMES[k], st.total, st.reverted, st.undo_rate * 100.0)
	}

	strings.write_string(&mb, "\n## Skills & Usage\n")
	if len(rep.skills) == 0 {
		strings.write_string(&mb, "- No managed skills found.\n")
	} else {
		for sk in rep.skills {
			flag_str := sk.lifecycle_flag != "" ? fmt.tprintf(" [%s]", sk.lifecycle_flag) : ""
			fmt.sbprintf(&mb, "- %s (%s, by %s): uses=%d, events=%d, cost=$%.4f, idle=%dd%s\n",
				sk.name, sk.status, sk.created_by, sk.usage_count, sk.usage_events, sk.cost_delta_usd, sk.idle_days, flag_str)
		}
	}

	strings.write_string(&mb, "\n## Mods & Usage\n")
	if len(rep.mods) == 0 {
		strings.write_string(&mb, "- No mods tracked.\n")
	} else {
		for m in rep.mods {
			flag_str := ""
			if m.archived {
				flag_str = " [archived]"
			} else if m.archive_candidate {
				flag_str = " [archive_candidate]"
			}
			claim_str := m.claim != "" ? fmt.tprintf(", claim=%q", m.claim) : ""
			metric_str := ""
			if m.metric != "" {
				metric_str = fmt.tprintf(", metric=%s(%.2f->%.2f)", m.metric, m.baseline_metric, m.current_metric)
			}
			fmt.sbprintf(&mb, "- %s (%s, by %s): uses=%d, errors=%d, time=%dms, idle=%dd%s%s%s\n",
				m.id, m.status, m.created_by, m.use_count, m.error_count, m.total_ms, m.idle_days, claim_str, metric_str, flag_str)
		}
	}

	strings.write_string(&mb, "\n## Papercut Clusters\n")
	if len(rep.papercut_groups) == 0 {
		strings.write_string(&mb, "- None.\n")
	} else {
		for g in rep.papercut_groups {
			fmt.sbprintf(&mb, "- %s/%s: %d\n", g.target_kind, g.target_name, g.count)
		}
	}

	drift_warnings := len(rep.drift_report.duplicates) + len(rep.drift_report.contradictions) + len(rep.drift_report.over_budget) + len(rep.drift_report.subagent_issues)
	strings.write_string(&mb, "\n## Friction & Drift Summary\n")
	fmt.sbprintf(&mb, "- High-undo areas: %d\n", len(rep.high_undo_areas))
	fmt.sbprintf(&mb, "- Papercut hotspots: %d\n", len(rep.papercut_hotspots))
	fmt.sbprintf(&mb, "- Cross-harness drift warnings: %d (duplicates=%d, contradictions=%d, over_budget=%d, subagent_issues=%d)\n",
		drift_warnings, len(rep.drift_report.duplicates), len(rep.drift_report.contradictions), len(rep.drift_report.over_budget), len(rep.drift_report.subagent_issues))

	strings.write_string(&mb, "\n## Instruction Rule Pruning Candidates\n")
	if len(rep.prune_candidates) == 0 {
		strings.write_string(&mb, "- None.\n")
	} else {
		for cand in rep.prune_candidates {
			fmt.sbprintf(&mb, "- %s (%s): %s (%dd uncited)\n", cand.rule_id, cand.rel_key, cand.reason, cand.days_uncited)
		}
	}

	strings.write_string(&mb, "\n## Recall Decay Candidates\n")
	strings.write_string(&mb, "_Recall exposure tracking covers memory_recall hits._\n")
	if rep.recall_archival_paused {
		strings.write_string(&mb, "_Recall decay archival skipped: Atlas learning is off or paused._\n")
	}
	if rep.recall_deferred_files > 0 {
		fmt.sbprintf(&mb, "_Deferred %d additional recall file(s) to the next curator run so this run's archival stays 1-click undoable._\n", rep.recall_deferred_files)
	}
	if rep.recall_decay_skipped_reason != "" {
		fmt.sbprintf(&mb, "- Skipped (%s).\n", rep.recall_decay_skipped_reason)
	} else if len(rep.recall_decay_candidates) == 0 {
		strings.write_string(&mb, "- None.\n")
	} else {
		for cand in rep.recall_decay_candidates {
			flag_str := cand.archived ? "archived" : "archive_candidate"
			fmt.sbprintf(&mb, "- %s (%s, age=%dd, exposures_60d=%d) [%s]\n",
				cand.id, cand.rel_path, cand.age_days, cand.exposures_60d, flag_str)
		}
	}

	strings.write_string(&mb, "\n## Holdout Outcome Attribution & Quarantine\n")
	if rep.quarantine_window_truncated {
		strings.write_string(&mb, "_Attribution window truncated by exposure log compaction/cap; older 60d sessions may be incomplete._\n")
	}
	if rep.recall_archival_paused && len(rep.quarantine_candidates) > 0 {
		strings.write_string(&mb, "_Quarantine archival skipped: Atlas learning is off or paused._\n")
	}
	if rep.quarantine_deferred_files > 0 {
		fmt.sbprintf(&mb, "_Deferred %d additional quarantine recall file(s) to the next curator run so this run's archival stays 1-click undoable._\n", rep.quarantine_deferred_files)
	}
	if len(rep.quarantine_candidates) == 0 {
		strings.write_string(&mb, "- None.\n")
	} else {
		for cand in rep.quarantine_candidates {
			flag_str := cand.archived ? "archived" : "quarantine_candidate"
			fmt.sbprintf(&mb, "- %s (%s, exposed=%d/%d [%.0f%%], holdout=%d/%d [%.0f%%], delta=+%.0f%%, z=%.2f) [%s]\n",
				cand.id, cand.rel_path,
				cand.exposed_bad, cand.exposed_count, cand.exposed_bad_rate * 100.0,
				cand.holdout_bad, cand.holdout_count, cand.holdout_bad_rate * 100.0,
				cand.delta * 100.0, cand.z_score, flag_str)
		}
	}

	strings.write_string(&mb, "\n## Native Claude & Codex Memory Evidence\n")
	if rep.native_import_paused {
		strings.write_string(&mb, "_Native memory scan skipped: Atlas learning is off or paused._\n")
	}
	fmt.sbprintf(&mb, "- Scanned files: claude=%d, codex=%d\n", rep.native_import.claude_files, rep.native_import.codex_files)
	fmt.sbprintf(&mb, "- Extracted items: total=%d, new=%d, already_covered=%d, skipped_unsafe=%d\n",
		rep.native_import.total_items, rep.native_import.new_items, rep.native_import.already_covered, rep.native_import.skipped_unsafe)

	strings.write_string(&mb, "\n## Model & Harness Routing Insights\n")
	if len(rep.routing.recommendations) == 0 && len(rep.routing.role_recommendations) == 0 {
		fmt.sbprintf(&mb, "- None (window=%dd, min_sessions=%d, qualifying_cells=%d).\n",
			rep.routing.window_days, rep.routing.min_sessions, rep.routing.qualifying_cells)
	} else {
		fmt.sbprintf(&mb, "_Window: %dd, min_sessions: %d, qualifying_cells: %d._\n",
			rep.routing.window_days, rep.routing.min_sessions, rep.routing.qualifying_cells)
		for rec in rep.routing.recommendations {
			fmt.sbprintf(&mb, "- %s\n", rec.summary)
		}
		for rrec in rep.routing.role_recommendations {
			fmt.sbprintf(&mb, "- %s\n", rrec.summary)
		}
	}

	rep.report_md = strings.to_string(mb)
	when ODIN_TEST {
		if rerr := curator_report_check(rep); rerr != "" do return rep, rerr
	}
	return rep, ""
}

// ---- command handler ----

curator_report_apply :: proc(c: Curator_Report, caller: Caller) -> (Result, bool) {
	if c.apply_archival && !memory_is_local_user(caller) {
		return fail("only the local user can pass apply_archival=true"), false
	}

	rep, err := curator_build_report(c.apply_archival, 0, context.temp_allocator)
	if err != "" do return fail(err), false

	drift_warnings := len(rep.drift_report.duplicates) + len(rep.drift_report.contradictions) + len(rep.drift_report.over_budget) + len(rep.drift_report.subagent_issues)

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"generated_ts":%d,"prompt_seeded":false,"first_run_report_only":%v,"applied_archival":%v,"ledger":{{`,
		rep.generated_ts, rep.first_run_report_only, rep.applied_archival)
	for k, ki in Ledger_Kind {
		if ki > 0 do strings.write_byte(&b, ',')
		st := rep.ledger_stats[k]
		fmt.sbprintf(&b, `"%s":{{"total":%d,"reverted":%d,"undo_rate":%.4f}}`,
			LEDGER_KIND_NAMES[k], st.total, st.reverted, st.undo_rate)
	}
	fmt.sbprintf(&b, `}},"skills_summary":{{"total":%d,"stale_candidates":%d,"archive_candidates":%d,"marked_stale":%d,"archived":%d,"skills":[`,
		len(rep.skills), rep.stale_candidates, rep.archive_candidates, rep.marked_stale_count, rep.archived_count)
	for sk, i in rep.skills {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"name":`); json_quote(&b, sk.name)
		strings.write_string(&b, `,"created_by":`); json_quote(&b, sk.created_by)
		strings.write_string(&b, `,"status":`); json_quote(&b, sk.status)
		fmt.sbprintf(&b, `,"pinned":%v,"locked":%v,"usage_count":%d,"usage_events":%d,"cost_delta_usd":%.4f,"idle_days":%d`,
			sk.pinned, sk.locked, sk.usage_count, sk.usage_events, sk.cost_delta_usd, sk.idle_days)
		if sk.lifecycle_flag != "" {
			strings.write_string(&b, `,"lifecycle_flag":`); json_quote(&b, sk.lifecycle_flag)
		}
		strings.write_byte(&b, '}')
	}
	fmt.sbprintf(&b, `]}},"mods_summary":{{"total":%d,"archive_candidates":%d,"archived":%d,"mods":[`,
		len(rep.mods), rep.mod_archive_candidates, rep.mods_archived_count)
	for m, i in rep.mods {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"id":`); json_quote(&b, m.id)
		strings.write_string(&b, `,"created_by":`); json_quote(&b, m.created_by)
		strings.write_string(&b, `,"status":`); json_quote(&b, m.status)
		strings.write_string(&b, `,"claim":`); json_quote(&b, m.claim)
		strings.write_string(&b, `,"metric":`); json_quote(&b, m.metric)
		fmt.sbprintf(&b, `,"use_count":%d,"error_count":%d,"total_ms":%d,"idle_days":%d,"baseline_metric":%.4f,"current_metric":%.4f,"archive_candidate":%v,"archived":%v}}`,
			m.use_count, m.error_count, m.total_ms, m.idle_days, m.baseline_metric, m.current_metric, m.archive_candidate, m.archived)
	}
	fmt.sbprintf(&b, `]}},"papercuts":{{"total":%d,"clusters":[`, rep.papercut_total)
	for g, i in rep.papercut_groups {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"target_kind":`); json_quote(&b, g.target_kind)
		strings.write_string(&b, `,"target_name":`); json_quote(&b, g.target_name)
		fmt.sbprintf(&b, `,"count":%d}}`, g.count)
	}
	strings.write_string(&b, `]},"friction":{"high_undo_areas":[`)
	for s, i in rep.high_undo_areas {
		if i > 0 do strings.write_byte(&b, ',')
		json_quote(&b, s)
	}
	strings.write_string(&b, `],"papercut_hotspots":[`)
	for s, i in rep.papercut_hotspots {
		if i > 0 do strings.write_byte(&b, ',')
		json_quote(&b, s)
	}
	fmt.sbprintf(&b, `],"drift_warning_count":%d,"drift_duplicates":%d,"drift_contradictions":%d,"drift_over_budget":%d}},`,
		drift_warnings, len(rep.drift_report.duplicates), len(rep.drift_report.contradictions), len(rep.drift_report.over_budget))
	strings.write_string(&b, `"prune_candidates":[`)
	for cand, i in rep.prune_candidates {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"rule_id":`); json_quote(&b, cand.rule_id)
		strings.write_string(&b, `,"rel_key":`); json_quote(&b, cand.rel_key)
		strings.write_string(&b, `,"reason":`); json_quote(&b, cand.reason)
		fmt.sbprintf(&b, `,"days_uncited":%d}}`, cand.days_uncited)
	}
	fmt.sbprintf(&b, `],"recall_decay":{{"candidates":%d,"archived":%d`,
		len(rep.recall_decay_candidates), rep.recall_archived_count)
	if rep.recall_decay_skipped_reason != "" {
		strings.write_string(&b, `,"skipped_reason":`); json_quote(&b, rep.recall_decay_skipped_reason)
	}
	if rep.recall_archival_paused {
		strings.write_string(&b, `,"archival_paused":true`)
	}
	if rep.recall_deferred_files > 0 {
		fmt.sbprintf(&b, `,"deferred_files":%d`, rep.recall_deferred_files)
	}
	strings.write_string(&b, `,"items":[`)
	for cand, i in rep.recall_decay_candidates {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"id":`); json_quote(&b, cand.id)
		strings.write_string(&b, `,"kind":`); json_quote(&b, cand.kind)
		strings.write_string(&b, `,"rel_path":`); json_quote(&b, cand.rel_path)
		fmt.sbprintf(&b, `,"age_days":%d,"exposures_60d":%d,"archived":%v,"change_id":%d}}`,
			cand.age_days, cand.exposures_60d, cand.archived, cand.change_id)
	}
	fmt.sbprintf(&b, `]}},"quarantine":{{"candidates":%d,"archived":%d`,
		len(rep.quarantine_candidates), rep.quarantine_archived_count)
	if rep.quarantine_deferred_files > 0 {
		fmt.sbprintf(&b, `,"deferred_files":%d`, rep.quarantine_deferred_files)
	}
	if rep.quarantine_window_truncated {
		strings.write_string(&b, `,"window_truncated":true`)
	}
	strings.write_string(&b, `,"items":[`)
	for cand, i in rep.quarantine_candidates {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"id":`); json_quote(&b, cand.id)
		strings.write_string(&b, `,"kind":`); json_quote(&b, cand.kind)
		strings.write_string(&b, `,"rel_path":`); json_quote(&b, cand.rel_path)
		fmt.sbprintf(&b, `,"exposed_count":%d,"exposed_bad":%d,"exposed_bad_rate":%.4f,"holdout_count":%d,"holdout_bad":%d,"holdout_bad_rate":%.4f,"delta":%.4f,"z_score":%.4f,"archived":%v,"change_id":%d}}`,
			cand.exposed_count, cand.exposed_bad, cand.exposed_bad_rate,
			cand.holdout_count, cand.holdout_bad, cand.holdout_bad_rate,
			cand.delta, cand.z_score, cand.archived, cand.change_id)
	}
	fmt.sbprintf(&b, `]}},"native_import":{{"scanned_ts":%d,"claude_files":%d,"codex_files":%d,"total_items":%d,"new_items":%d,"already_covered":%d,"skipped_unsafe":%d`,
		rep.native_import.scanned_ts,
		rep.native_import.claude_files,
		rep.native_import.codex_files,
		rep.native_import.total_items,
		rep.native_import.new_items,
		rep.native_import.already_covered,
		rep.native_import.skipped_unsafe)
	if rep.native_import_paused {
		strings.write_string(&b, `,"scan_paused":true`)
	}
	strings.write_string(&b, `},`)
	fmt.sbprintf(&b, `"north_star":{{"sessions_7d":%d,"err_streak_pct_7d":%.2f,"retry_streak_pct_7d":%.2f,"interrupts_per_session_7d":%.4f,"sessions_30d":%d,"err_streak_pct_30d":%.2f,"retry_streak_pct_30d":%.2f,"interrupts_per_session_30d":%.4f,"recall_hits_7d":%d,"top_recalled":[`,
		rep.north_star.w7.sessions, rep.north_star.w7.err_streak_pct, rep.north_star.w7.retry_streak_pct, rep.north_star.w7.interrupts_per_session,
		rep.north_star.w30.sessions, rep.north_star.w30.err_streak_pct, rep.north_star.w30.retry_streak_pct, rep.north_star.w30.interrupts_per_session,
		rep.north_star.recall_hits_7d)
	for item, i in rep.north_star.top_recalled {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"id":`); json_quote(&b, item.id)
		strings.write_string(&b, `,"kind":`); json_quote(&b, item.kind)
		fmt.sbprintf(&b, `,"hits":%d}}`, item.hits)
	}
	fmt.sbprintf(&b, `]},"routing":{{"window_days":%d,"min_sessions":%d,"qualifying_cells":%d,"recommendations":[`,
		rep.routing.window_days, rep.routing.min_sessions, rep.routing.qualifying_cells)
	for rec, i in rep.routing.recommendations {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"project":`); json_quote(&b, rec.project_name)
		strings.write_string(&b, `,"best_harness":`); json_quote(&b, rec.best_harness)
		strings.write_string(&b, `,"best_model":`); json_quote(&b, rec.best_model)
		fmt.sbprintf(&b, `,"best_sessions":%d,"best_bad_rate":%.4f`, rec.best_sessions, rec.best_bad_rate)
		strings.write_string(&b, `,"worst_harness":`); json_quote(&b, rec.worst_harness)
		strings.write_string(&b, `,"worst_model":`); json_quote(&b, rec.worst_model)
		fmt.sbprintf(&b, `,"worst_sessions":%d,"worst_bad_rate":%.4f,"spread":%.4f,"z_score":%.4f`, rec.worst_sessions, rec.worst_bad_rate, rec.bad_rate_spread, rec.z_score)
		strings.write_string(&b, `,"summary":`); json_quote(&b, rec.summary)
		strings.write_byte(&b, '}')
	}
	if len(rep.routing.role_cells) > 0 {
		strings.write_string(&b, `],"role_cells":[`)
		for rc, ri in rep.routing.role_cells {
			if ri > 0 do strings.write_byte(&b, ',')
			strings.write_string(&b, `{"agent_role":`); json_quote(&b, rc.agent_role)
			strings.write_string(&b, `,"provider":`); json_quote(&b, rc.provider)
			strings.write_string(&b, `,"model":`); json_quote(&b, rc.model)
			fmt.sbprintf(&b, `,"runs":%d,"success_rate":%.4f,"error_rate":%.4f,"avg_tokens":%.1f,"avg_cost_usd":%.4f,"avg_duration_ms":%.1f}}`,
				rc.runs, rc.success_rate, rc.error_rate, rc.avg_tokens, rc.avg_cost_usd, rc.avg_duration_ms)
		}
	}
	if len(rep.routing.role_recommendations) > 0 {
		strings.write_string(&b, `],"role_recommendations":[`)
		for rrec, ri in rep.routing.role_recommendations {
			if ri > 0 do strings.write_byte(&b, ',')
			strings.write_string(&b, `{"agent_role":`); json_quote(&b, rrec.agent_role)
			strings.write_string(&b, `,"best_provider":`); json_quote(&b, rrec.best_provider)
			strings.write_string(&b, `,"best_model":`); json_quote(&b, rrec.best_model)
			fmt.sbprintf(&b, `,"best_runs":%d,"best_error_rate":%.4f,"best_avg_cost":%.4f`, rrec.best_runs, rrec.best_error_rate, rrec.best_avg_cost)
			strings.write_string(&b, `,"worst_provider":`); json_quote(&b, rrec.worst_provider)
			strings.write_string(&b, `,"worst_model":`); json_quote(&b, rrec.worst_model)
			fmt.sbprintf(&b, `,"worst_runs":%d,"worst_error_rate":%.4f,"worst_avg_cost":%.4f,"spread":%.4f,"z_score":%.4f`, rrec.worst_runs, rrec.worst_error_rate, rrec.worst_avg_cost, rrec.error_rate_spread, rrec.z_score)
			strings.write_string(&b, `,"summary":`); json_quote(&b, rrec.summary)
			strings.write_byte(&b, '}')
		}
	}
	strings.write_string(&b, `]},"promote_to_l0":[`)
	for cand, i in rep.promote_to_l0 {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"id":`); json_quote(&b, cand.id)
		fmt.sbprintf(&b, `,"version":%d`, cand.version)
		strings.write_string(&b, `,"kind":`); json_quote(&b, cand.kind)
		strings.write_string(&b, `,"rel_path":`); json_quote(&b, cand.rel_path)
		strings.write_string(&b, `,"suggested_to":`); json_quote(&b, cand.suggested_to)
		fmt.sbprintf(&b, `,"hits":%d,"open_hits":%d,"distinct_days":%d,"last_ts":%d`,
			cand.hits, cand.open_hits, cand.distinct_days, cand.last_ts)
		strings.write_string(&b, `,"preview":`); json_quote(&b, cand.preview)
		strings.write_byte(&b, '}')
	}
	write_loaded_file_json :: proc(b: ^strings.Builder, fh: Curator_Loaded_File_Health) {
		strings.write_string(b, `{"file":`); json_quote(b, fh.file)
		fmt.sbprintf(b, `,"chars":%d,"cap":%d,"percent":%.2f,"at_warn":%v,"entry_count":%d,"unlocked_count":%d,"oldest_unlocked":[`,
			fh.chars, fh.cap, fh.percent, fh.at_warn, fh.entry_count, fh.unlocked_count)
		for oe, oi in fh.oldest_unlocked {
			if oi > 0 do strings.write_byte(b, ',')
			strings.write_string(b, `{"id":`); json_quote(b, oe.id)
			fmt.sbprintf(b, `,"version":%d`, oe.version)
			strings.write_string(b, `,"kind":`); json_quote(b, oe.kind)
			if oe.age_unknown {
				strings.write_string(b, `,"age_unknown":true`)
			} else {
				fmt.sbprintf(b, `,"age_days":%d`, oe.age_days)
			}
			strings.write_string(b, `,"preview":`); json_quote(b, oe.preview)
			strings.write_byte(b, '}')
		}
		strings.write_string(b, `]}`)
	}
	strings.write_string(&b, `],"loaded_health":{"user":`)
	write_loaded_file_json(&b, rep.loaded_health.user)
	strings.write_string(&b, `,"memory":`)
	write_loaded_file_json(&b, rep.loaded_health.memory)
	write_search_window_json :: proc(b: ^strings.Builder, w: Curator_Search_Health_Window) {
		fmt.sbprintf(
			b,
			`{{"searches":%d,"zero_hits":%d,"zero_hit_rate":%.4f,"opens":%d,"search_to_open_ratio":%.4f,"p95_latency_ms":%d`,
			w.searches, w.zero_hits, w.zero_hit_rate, w.opens, w.search_to_open_ratio, w.p95_latency_ms,
		)
		if w.window_truncated {
			strings.write_string(b, `,"window_truncated":true`)
		}
		strings.write_byte(b, '}')
	}
	strings.write_string(&b, `},"search_health":{"w7":`)
	write_search_window_json(&b, rep.search_health.w7)
	strings.write_string(&b, `,"w30":`)
	write_search_window_json(&b, rep.search_health.w30)
	strings.write_string(&b, `},"report_md":`)
	json_quote(&b, rep.report_md)
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, false
}
