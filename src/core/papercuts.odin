package core

// Recall-only papercut reporting & listing (`papercut_report`, `papercut_list`).
// Entries live under <notes_root>/memory/papercuts/{skill,tool,deckhand}.md (NEVER Loaded tier),
// are scanned on write AND re-scanned on read, and carry tamper-evident SHA-256 provenance stamps
// in core-owned atlas-cases.json.

import "core:crypto"
import "core:encoding/hex"
import "core:fmt"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:time"

PAPERCUT_DAILY_AGENT_CAP :: 20

// Overridable in tests if needed.
papercut_daily_agent_cap := PAPERCUT_DAILY_AGENT_CAP

// ---- commands ----

Papercut_Report :: struct {
	target_kind:   string, // "skill" | "tool" | "deckhand"
	target_name:   string, // sanitized slug/identifier
	what_tried:    string `cmd:"red=bytes"`,
	expected:      string `cmd:"red=bytes"`,
	actual:        string `cmd:"red=bytes"`,
	suggested_fix: string `cmd:"omit,red=bytes"`,
	project:       string `cmd:"omit"`,
	harness:       string `cmd:"omit"`,
	session_id:    string `cmd:"omit"`,
}

Papercut_List :: struct {
	target_kind: string `cmd:"omit"`,
	project:     string `cmd:"omit"`,
	limit:       int    `cmd:"omit,nonneg,max=500"`,
}

// ---- papercuts (Recall-only, NEVER Loaded tier) ----

@(private = "file")
papercut_mu: sync.Mutex

Papercut_Entry :: struct {
	id:                string,
	date:              string,
	ts:                i64, // optional unix seconds (0 for legacy entries without ts:)
	target_kind:       string,
	target_name:       string,
	project:           string,
	harness:           string,
	session_id:        string,
	what_tried:        string,
	expected:          string,
	actual:            string,
	suggested_fix:     string,
	// Hardened provenance fields (verified strictly against core's stamped_papercuts registry in atlas-cases.json):
	origin_project_id: u64,
	core_stamped:      bool,
	user_filed:        bool,
	unverified_source: bool,
}

Papercut_Group :: struct {
	target_kind:   string,
	target_name:   string,
	count:         int,
	latest_date:   string,
	latest_actual: string,
	latest_fix:    string,
}

@(private = "file")
papercut_valid_target_kind :: proc(k: string) -> (string, bool) {
	s := strings.to_lower(strings.trim_space(k), context.temp_allocator)
	switch s {
	case "skill", "tool", "deckhand":
		return s, true
	}
	return "", false
}

@(private = "package")
papercut_sanitize_name :: proc(s: string) -> string {
	t := strings.trim_space(s)
	if t == "" do return ""
	b := strings.builder_make(context.temp_allocator)
	for i in 0 ..< len(t) {
		c := t[i]
		if (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '-' || c == '_' || c == '.' || c == ':' {
			strings.write_byte(&b, c)
		}
		if strings.builder_len(b) >= 64 do break
	}
	return strings.to_string(b)
}

@(private = "file")
papercut_gen_id :: proc(allocator := context.temp_allocator) -> string {
	rnd: [4]u8
	crypto.rand_bytes(rnd[:])
	return fmt.aprintf("pc_%s", string(hex.encode(rnd[:], context.temp_allocator)), allocator = allocator)
}

@(private = "package")
papercut_escape_pipe :: proc(s: string) -> string {
	out, _ := strings.replace_all(s, "|", "/", context.temp_allocator)
	return out
}

@(private = "file")
papercut_format_line :: proc(e: Papercut_Entry, allocator := context.temp_allocator) -> string {
	b := strings.builder_make(allocator)
	fmt.sbprintf(&b, "- [date:%s", e.date)
	if e.ts > 0 {
		fmt.sbprintf(&b, " ts:%d", e.ts)
	}
	fmt.sbprintf(&b, " target:%s/%s", e.target_kind, e.target_name)
	if e.project != "" {
		strings.write_string(&b, " proj:")
		strings.write_string(&b, e.project)
	}
	if e.origin_project_id > 0 {
		fmt.sbprintf(&b, " proj_id:%d", e.origin_project_id)
	}
	if e.core_stamped {
		strings.write_string(&b, " stamped:1")
	}
	if e.harness != "" {
		strings.write_string(&b, " harness:")
		strings.write_string(&b, e.harness)
	}
	if e.session_id != "" {
		strings.write_string(&b, " session:")
		strings.write_string(&b, e.session_id)
	}
	strings.write_string(&b, "] tried: ")
	strings.write_string(&b, papercut_escape_pipe(e.what_tried))
	strings.write_string(&b, " | expected: ")
	strings.write_string(&b, papercut_escape_pipe(e.expected))
	strings.write_string(&b, " | actual: ")
	strings.write_string(&b, papercut_escape_pipe(e.actual))
	if e.suggested_fix != "" {
		strings.write_string(&b, " | fix: ")
		strings.write_string(&b, papercut_escape_pipe(e.suggested_fix))
	}
	fmt.sbprintf(&b, " <!-- ^%s -->", e.id)
	return strings.to_string(b)
}

@(private = "file")
papercut_parse_line :: proc(line: string, default_kind: string) -> (e: Papercut_Entry, ok: bool) {
	t := strings.trim_space(line)
	if !strings.has_prefix(t, "- [") do return {}, false
	close_br := strings.index_byte(t, ']')
	if close_br <= 3 do return {}, false

	meta := t[3:close_br]
	rest := strings.trim_space(t[close_br + 1:])

	// Optional trailing <!-- ^pc_... -->
	if mi := strings.last_index(rest, "<!-- ^"); mi >= 0 {
		after := rest[mi + 6:]
		if end_mi := strings.index(after, "-->"); end_mi > 0 {
			e.id = strings.trim_space(after[:end_mi])
		}
		rest = strings.trim_space(rest[:mi])
	}

	e.target_kind = default_kind
	for tok in strings.fields(meta, context.temp_allocator) {
		if strings.has_prefix(tok, "date:") {
			e.date = tok[5:]
		} else if strings.has_prefix(tok, "ts:") {
			if parsed_ts, ts_ok := strconv.parse_i64(tok[3:]); ts_ok && parsed_ts > 0 {
				e.ts = parsed_ts
			}
		} else if strings.has_prefix(tok, "target:") {
			tgt := tok[7:]
			if sl := strings.index_byte(tgt, '/'); sl > 0 {
				e.target_kind = tgt[:sl]
				e.target_name = tgt[sl + 1:]
			} else {
				e.target_name = tgt
			}
		} else if strings.has_prefix(tok, "proj:") {
			e.project = tok[5:]
		} else if strings.has_prefix(tok, "harness:") {
			e.harness = tok[8:]
		} else if strings.has_prefix(tok, "session:") {
			e.session_id = tok[8:]
		}
	}
	if e.target_name == "" do return {}, false

	for part in strings.split(rest, " | ", context.temp_allocator) {
		p := strings.trim_space(part)
		if strings.has_prefix(p, "tried: ") {
			e.what_tried = strings.trim_space(p[7:])
		} else if strings.has_prefix(p, "expected: ") {
			e.expected = strings.trim_space(p[10:])
		} else if strings.has_prefix(p, "actual: ") {
			e.actual = strings.trim_space(p[8:])
		} else if strings.has_prefix(p, "fix: ") {
			e.suggested_fix = strings.trim_space(p[5:])
		}
	}
	return e, true
}

@(private = "file")
papercut_entry_passes_rescan :: proc(e: Papercut_Entry) -> bool {
	if memory_scan_write_text(e.target_name) != "" do return false
	if memory_scan_write_text(e.what_tried) != "" do return false
	if memory_scan_write_text(e.expected) != "" do return false
	if memory_scan_write_text(e.actual) != "" do return false
	if strings.trim_space(e.suggested_fix) != "" {
		if memory_scan_write_text(e.suggested_fix) != "" do return false
	}
	return true
}

// Reads papercut entries from disk with mandatory read-time re-scan & tamper-evident stamp verification:
// 1. Every text field is re-scanned via memory_scan_write_text; any secret/PEM/bidi/control/injection
//    tampering is quarantined (excluded from results, atlas-cases.json, Inbox, and Fix Sessions).
// 2. core_stamped / origin_project_id / user_filed are NEVER trusted from markdown bracket tokens;
//    they are verified strictly against core's stamped_papercuts SHA-256 registry in atlas-cases.json.
@(private = "package")
papercut_read_entries :: proc(mem_dir, kind_filter, project_filter: string, allocator := context.temp_allocator) -> [dynamic]Papercut_Entry {
	out := make([dynamic]Papercut_Entry, allocator)
	if mem_dir == "" do return out
	// Snapshot core's stamped_papercuts registry ONCE under atlas_cases_mu (O(1) map lookup per line).
	stamp_map, stamp_err := atlas_cases_stamped_papercuts_snapshot(context.temp_allocator)
	kinds := [3]string{"skill", "tool", "deckhand"}
	for k in kinds {
		if kind_filter != "" && k != kind_filter do continue
		fpath := fmt.tprintf("%s/papercuts/%s.md", mem_dir, k)
		raw, exists, rerr := memory_read_text_nofollow(fpath, context.temp_allocator)
		if rerr != "" || !exists || raw == "" do continue
		for line in strings.split_lines(raw, context.temp_allocator) {
			e, ok := papercut_parse_line(line, k)
			if !ok do continue
			// Mandatory read-time re-scan: quarantine tampered entries.
			if !papercut_entry_passes_rescan(e) do continue
			if project_filter != "" && e.project != project_filter do continue

			// Tamper-evident provenance check: NEVER trust disk tokens.
			stamp: Atlas_Stamped_Papercut
			verified := false
			if stamp_err == "" && e.id != "" {
				digest := atlas_papercut_content_sha256(
					e.id, e.target_kind, e.target_name,
					e.project, e.harness, e.session_id, e.ts,
					e.what_tried, e.expected, e.actual, e.suggested_fix,
					context.temp_allocator,
				)
				if sp, has_sp := stamp_map[e.id]; has_sp && sp.content_sha256 == digest {
					stamp = sp
					verified = true
				}
			}

			append(&out, Papercut_Entry{
				id                = strings.clone(e.id, allocator),
				date              = strings.clone(e.date, allocator),
				ts                = e.ts,
				target_kind       = strings.clone(e.target_kind, allocator),
				target_name       = strings.clone(e.target_name, allocator),
				project           = strings.clone(e.project, allocator),
				harness           = strings.clone(e.harness, allocator),
				session_id        = strings.clone(e.session_id, allocator),
				what_tried        = strings.clone(e.what_tried, allocator),
				expected          = strings.clone(e.expected, allocator),
				actual            = strings.clone(e.actual, allocator),
				suggested_fix     = strings.clone(e.suggested_fix, allocator),
				origin_project_id = verified ? stamp.origin_project_id : 0,
				core_stamped      = verified,
				user_filed        = verified ? stamp.user_filed : false,
				unverified_source = !verified,
			})
		}
	}
	return out
}

papercut_report_apply :: proc(c: Papercut_Report, caller: Caller) -> (Result, bool) {
	is_local := memory_is_local_user(caller)
	if !is_local && !atlas_learning_active() {
		return fail("Atlas learning is off or paused"), false
	}

	tk, tk_ok := papercut_valid_target_kind(c.target_kind)
	if !tk_ok do return fail("target_kind must be skill, tool, or deckhand"), false

	tname := papercut_sanitize_name(c.target_name)
	if tname == "" do return fail("target_name must be a non-empty identifier"), false

	// Run memory_scan_write_text on every text field (refusing secrets/PEM/bidi/control/injection).
	if err := memory_scan_write_text(c.what_tried); err != "" {
		return fail(fmt.tprintf("what_tried: %s", err)), false
	}
	if err := memory_scan_write_text(c.expected); err != "" {
		return fail(fmt.tprintf("expected: %s", err)), false
	}
	if err := memory_scan_write_text(c.actual); err != "" {
		return fail(fmt.tprintf("actual: %s", err)), false
	}
	clean_fix := ""
	if strings.trim_space(c.suggested_fix) != "" {
		if err := memory_scan_write_text(c.suggested_fix); err != "" {
			return fail(fmt.tprintf("suggested_fix: %s", err)), false
		}
		clean_fix = redact_secrets(memory_clean_single_line(c.suggested_fix))
	}

	clean_tried := redact_secrets(memory_clean_single_line(c.what_tried))
	clean_expected := redact_secrets(memory_clean_single_line(c.expected))
	clean_actual := redact_secrets(memory_clean_single_line(c.actual))

	raw_dir := memory_store_dir()
	if raw_dir == "" do return fail("notes root is not configured"), false
	mem_dir, derr := memory_ensure_dir_nofollow(raw_dir)
	if derr != "" do return fail(derr), false

	proj := memory_sanitize_tag(c.project)
	harness := memory_sanitize_tag(strings.to_lower(strings.trim_space(c.harness), context.temp_allocator))
	sid := ""
	origin_project_id: u64 = 0
	user_filed := is_local
	core_stamped := true
	// Anti-spoofing: project sessions ALWAYS get stamped with their real registered numeric project_id & session ID;
	// non-local non-project callers (e.g. Home/Atlas agent tabs) derive sid strictly from core's caller identity
	// and NEVER trust caller-supplied c.session_id.
	if s, is_proj := memory_caller_project_session(caller); is_proj {
		if s == nil do return fail("project session unavailable"), false
		proj = memory_sanitize_tag(memory_project_label(s.cwd))
		origin_project_id = s.project_id
		real_sid := s.pi_session_id != "" ? s.pi_session_id : fmt.tprintf("%d", s.id)
		sid = papercut_sanitize_name(real_sid)
	} else if is_local {
		origin_project_id = atlas_find_registered_project_id(c.project)
		sid = papercut_sanitize_name(c.session_id)
	} else if caller.tab_id != 0 {
		if hs, _, _ := find_tab(caller.tab_id); hs != nil && hs.pi_session_id != "" {
			sid = papercut_sanitize_name(hs.pi_session_id)
		} else {
			sid = papercut_sanitize_name(fmt.tprintf("tab:%d", caller.tab_id))
		}
	}

	entry := Papercut_Entry{
		id                = papercut_gen_id(),
		date              = memory_today_utc(),
		ts                = time.now()._nsec / 1_000_000_000,
		target_kind       = tk,
		target_name       = tname,
		project           = proj,
		harness           = harness,
		session_id        = sid,
		what_tried        = clean_tried,
		expected          = clean_expected,
		actual            = clean_actual,
		suggested_fix     = clean_fix,
		origin_project_id = origin_project_id,
		core_stamped      = core_stamped,
		user_filed        = user_filed,
		unverified_source = !core_stamped,
	}

	rel := fmt.tprintf("papercuts/%s.md", tk)
	abs := fmt.tprintf("%s/%s", mem_dir, rel)
	lid := fmt.tprintf("memory:%s", rel)
	who := memory_who_label(caller)
	line := papercut_format_line(entry)

	sync.lock(&papercut_mu)

	if !is_local && papercut_count_recent_agent(86400) >= papercut_daily_agent_cap {
		sync.unlock(&papercut_mu)
		return fail(fmt.tprintf("daily agent papercut cap reached (%d/day)", papercut_daily_agent_cap)), false
	}

	prev_raw, prev_exists, rerr := memory_read_text_nofollow(abs)
	if rerr != "" {
		sync.unlock(&papercut_mu)
		return fail(rerr), false
	}

	next_b := strings.builder_make(context.temp_allocator)
	if !prev_exists || strings.trim_space(prev_raw) == "" {
		fmt.sbprintf(&next_b, "# Papercuts (%s)\n\n", tk)
	} else {
		strings.write_string(&next_b, prev_raw)
		if !strings.has_suffix(prev_raw, "\n") do strings.write_byte(&next_b, '\n')
	}
	strings.write_string(&next_b, line)
	strings.write_byte(&next_b, '\n')
	next_raw := strings.to_string(next_b)

	cid, lerr := ledger_commit_files([]Ledger_File_Edit{{
		root = mem_dir, before = prev_raw, after = next_raw, exists = prev_exists,
		baseline_why = "initial pre-papercut snapshot",
		item = {id = lid, kind = .Memory, path = abs, who = who,
		        why = fmt.tprintf("papercut %s/%s", tk, tname),
		        diff_summary = fmt.tprintf("papercut ^%s (%s/%s)", entry.id, tk, tname)},
	}})
	sync.unlock(&papercut_mu)
	if lerr != "" do return fail(lerr), false

	// Record tamper-evident provenance stamp in core-owned atlas-cases.json and cluster into Cases/Inbox.
	root_key := atlas_root_session_key(entry.session_id, "", "", nil, preserve_subagent = false, allocator = context.temp_allocator)
	_, _ = atlas_cases_record_papercut_stamp(entry, root_key)
	_, _, _ = atlas_cases_ingest_papercuts()

	memory_sync_trigger()

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"id":`); json_quote(&b, entry.id)
	strings.write_string(&b, `,"target_kind":`); json_quote(&b, tk)
	strings.write_string(&b, `,"target_name":`); json_quote(&b, tname)
	strings.write_string(&b, `,"file":`); json_quote(&b, rel)
	strings.write_string(&b, `,"tier":"recall"`)
	fmt.sbprintf(&b, `,"origin_project_id":%d,"core_stamped":%v,"change_id":%d}`, entry.origin_project_id, entry.core_stamped, cid)
	return {ok = true, data = strings.to_string(b)}, false
}

@(private = "package")
papercut_group_entries :: proc(entries: []Papercut_Entry, allocator := context.temp_allocator) -> [dynamic]Papercut_Group {
	groups := make([dynamic]Papercut_Group, allocator)
	idx_by_key := make(map[string]int, 16, context.temp_allocator)
	for e in entries {
		key := fmt.tprintf("%s/%s", e.target_kind, e.target_name)
		if ix, found := idx_by_key[key]; found {
			groups[ix].count += 1
			groups[ix].latest_date = e.date
			groups[ix].latest_actual = e.actual
			if e.suggested_fix != "" do groups[ix].latest_fix = e.suggested_fix
		} else {
			idx_by_key[key] = len(groups)
			append(&groups, Papercut_Group{
				target_kind   = e.target_kind,
				target_name   = e.target_name,
				count         = 1,
				latest_date   = e.date,
				latest_actual = e.actual,
				latest_fix    = e.suggested_fix,
			})
		}
	}
	slice.sort_by(groups[:], proc(a, b: Papercut_Group) -> bool {
		if a.count != b.count do return a.count > b.count
		if a.target_kind != b.target_kind do return a.target_kind < b.target_kind
		return a.target_name < b.target_name
	})
	return groups
}

@(private = "package")
papercut_collect_groups :: proc(allocator := context.temp_allocator) -> (total: int, groups: [dynamic]Papercut_Group) {
	mem_dir := memory_store_dir()
	entries := papercut_read_entries(mem_dir, "", "", allocator)
	return len(entries), papercut_group_entries(entries[:], allocator)
}

papercut_list_apply :: proc(c: Papercut_List, caller: Caller) -> (Result, bool) {
	kind_filter := ""
	if strings.trim_space(c.target_kind) != "" {
		k, ok := papercut_valid_target_kind(c.target_kind)
		if !ok do return fail("target_kind must be skill, tool, or deckhand"), false
		kind_filter = k
	}
	proj_filter := memory_sanitize_tag(c.project)
	if s, is_proj := memory_caller_project_session(caller); is_proj {
		if s == nil do return fail("project session unavailable"), false
		proj_filter = memory_sanitize_tag(memory_project_label(s.cwd))
	}
	limit := c.limit > 0 ? min(c.limit, 500) : 50

	mem_dir := memory_store_dir()
	entries := papercut_read_entries(mem_dir, kind_filter, proj_filter, context.temp_allocator)

	// Group by (target_kind, target_name) with counts.
	groups := papercut_group_entries(entries[:], context.temp_allocator)

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"total":%d,"groups":[`, len(entries))
	for g, i in groups {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"target_kind":`); json_quote(&b, g.target_kind)
		strings.write_string(&b, `,"target_name":`); json_quote(&b, g.target_name)
		fmt.sbprintf(&b, `,"count":%d`, g.count)
		strings.write_string(&b, `,"latest_date":`); json_quote(&b, g.latest_date)
		strings.write_string(&b, `,"latest_actual":`); json_quote(&b, g.latest_actual)
		if g.latest_fix != "" {
			strings.write_string(&b, `,"latest_fix":`); json_quote(&b, g.latest_fix)
		}
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, `],"entries":[`)
	// Emit newest entries first, up to limit.
	written := 0
	#reverse for e in entries {
		if written >= limit do break
		if written > 0 do strings.write_byte(&b, ',')
		written += 1
		strings.write_string(&b, `{"id":`); json_quote(&b, e.id)
		strings.write_string(&b, `,"date":`); json_quote(&b, e.date)
		strings.write_string(&b, `,"target_kind":`); json_quote(&b, e.target_kind)
		strings.write_string(&b, `,"target_name":`); json_quote(&b, e.target_name)
		if e.project != "" {
			strings.write_string(&b, `,"project":`); json_quote(&b, e.project)
		}
		if e.harness != "" {
			strings.write_string(&b, `,"harness":`); json_quote(&b, e.harness)
		}
		if e.session_id != "" {
			strings.write_string(&b, `,"session_id":`); json_quote(&b, e.session_id)
		}
		strings.write_string(&b, `,"what_tried":`); json_quote(&b, e.what_tried)
		strings.write_string(&b, `,"expected":`); json_quote(&b, e.expected)
		strings.write_string(&b, `,"actual":`); json_quote(&b, e.actual)
		if e.suggested_fix != "" {
			strings.write_string(&b, `,"suggested_fix":`); json_quote(&b, e.suggested_fix)
		}
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, `]}`)
	return {ok = true, data = strings.to_string(b)}, false
}
