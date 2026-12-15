package core

// Pending customization requests for the Atlas Inbox.
//
// Persistent bounded store at <data_dir>/metrics/pending-proposals.json
// (0600, O_NOFOLLOW, atomic rename, jsonguard, max 200 entries), with an in-memory
// mutex-guarded cached count `pending_proposals_count_fast()` (ZERO disk I/O on
// core_tick) and startup hydrate `pending_proposals_refresh()`.
//

import "base:runtime"
import "core:crypto"
import "core:crypto/sha2"
import "core:encoding/hex"
import "core:encoding/json"
import "core:fmt"
import "core:path/filepath"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:time"

// ---- commands ----

Proposal_List :: struct {
	brief: bool `cmd:"omit"`,
	limit: int  `cmd:"omit,nonneg,max=200"`,
}

Proposal_Approve :: struct {
	id:              string,
	scope_projects:  string `cmd:"omit,red=bytes"`,
	scope_harnesses: string `cmd:"omit"`,
	scope_models:    string `cmd:"omit"`,
	target:          string `cmd:"omit"`, // "", "recall", "loaded", "user", "memory"
	base_hash:       string `cmd:"omit"`, // SHA-256 hash pin for additive skill patch approval
	patch_review:    string `cmd:"omit,log=bytes,full"`, // retired; kept on the wire
}

Proposal_Dismiss :: struct {
	id:       string,
	remember: bool   `cmd:"omit"`,
	reason:   string `cmd:"omit,red=bytes"`,
}

// ---- constants & types ----

PENDING_PROPOSALS_MAX_ENTRIES :: 200
PENDING_PROPOSALS_MAX_BYTES :: 2 * 1024 * 1024
PENDING_PROPOSAL_CUSTOM_CMD_MAX_BYTES :: 64 * 1024
PROPOSAL_RETIRED_APPROVE_ERR :: "Atlas learning proposals were retired"

Pending_Proposal :: struct {
	id:                   string,
	kind:                 string, // only customization remains actionable
	retired_json:         string, // retain inert rows when a customization changes the same file
	signature:            string,
	scope_key:            string,
	scope_projects:       string, // CSV (narrowest default: canonical project_root)
	scope_harnesses:      string, // CSV (e.g. "pi")
	scope_models:         string, // CSV (e.g. normalized model)
	session_id:           string,
	project_tag:          string,
	summary:              string,
	why:                  string,
	// review metadata (all kinds)
	suggested_scope:      string, // "global" | "project" | "" (advisory hint only)
	seen_sessions:        int,    // defaults to 1; bumped on distinct-session consolidation
	seen_session_ids:     string, // compact CSV of up to 16 seen session IDs (prevents same-session double counting)
	similar_to:           string, // core-computed same-polarity overlap warning
	conflict_note:        string, // core-computed opposite-polarity warning
	// kind == "customization" (safety-dial-gated agent customization request)
	custom_cmd_type:      string,
	custom_cmd_json:      string,
	created_ts:           i64,
}

@(private = "file")
Pending_Proposals_Cache :: struct {
	meta:    Proposal_Store_Cache,
	entries: [dynamic]Pending_Proposal,
}

@(private = "file")
pending_proposals_mu: sync.Mutex
@(private = "file")
pending_proposals_count_cached: int
@(private = "file")
pending_proposals_cache: Pending_Proposals_Cache
@(private = "file")
pending_proposals_disk_reads: int // test-observable counter
@(private = "file")
pending_proposals_disk_writes: int // test-observable counter

@(private = "package")
pending_proposals_io_counts_for_test :: proc() -> (reads, writes: int) {
	sync.lock(&pending_proposals_mu)
	defer sync.unlock(&pending_proposals_mu)
	return pending_proposals_disk_reads, pending_proposals_disk_writes
}

@(private = "package")
pending_proposals_reset_cache_for_test :: proc() {
	sync.lock(&pending_proposals_mu)
	defer sync.unlock(&pending_proposals_mu)
	pending_proposals_cache.meta.valid = false
	pending_proposals_disk_reads = 0
	pending_proposals_disk_writes = 0
}

@(private = "package")
pending_proposals_reset_count_for_test :: proc() {
	sync.lock(&pending_proposals_mu)
	defer sync.unlock(&pending_proposals_mu)
	pending_proposals_count_cached = 0
	pending_proposals_cache.meta.valid = false
	pending_proposals_disk_reads = 0
	pending_proposals_disk_writes = 0
}

// Pure read-only structural invariants over staged/loaded pending proposals and cache state
// (zero disk I/O, zero state mutation, temp_allocator scratch only).
@(private = "package")
pending_proposals_store_check :: proc(
	entries: []Pending_Proposal,
	check_known_kinds := false,
	check_unique_ids := true,
	canaries: []string = nil,
) -> string {
	if len(entries) > PENDING_PROPOSALS_MAX_ENTRIES do return "pending proposals exceed max entries"
	seen_ids := make(map[string]bool, len(entries), context.temp_allocator)
	for p in entries {
		if p.id == "" || p.kind == "" || p.signature == "" {
			return "proposal missing required id, kind, or signature"
		}
		if check_known_kinds && p.retired_json == "" && !proposal_is_active_kind(p.kind) {
			return "unknown proposal kind"
		}
		if check_unique_ids {
			if seen_ids[p.id] do return "duplicate proposal id"
			seen_ids[p.id] = true
		}
		if p.seen_sessions < 1 do return "proposal seen_sessions must be >= 1"
		if p.created_ts < 0 do return "proposal created_ts must be >= 0"
		if len(p.custom_cmd_json) > PENDING_PROPOSAL_CUSTOM_CMD_MAX_BYTES {
			return "customization payload exceeds byte limit"
		}
		for c in canaries {
			if c == "" do continue
			for fld in ([2]string{
				p.summary,
				p.why,
			}) {
				if strings.contains(fld, c) do return "proposal leaked canary"
			}
		}
	}
	return ""
}

@(private = "package")
pending_proposals_cache_check :: proc() -> string {
	sync.lock(&pending_proposals_mu)
	defer sync.unlock(&pending_proposals_mu)
	if pending_proposals_count_cached < 0 || pending_proposals_count_cached > PENDING_PROPOSALS_MAX_ENTRIES {
		return "cached proposal count out of bounds"
	}
	if pending_proposals_cache.meta.valid {
		if pending_proposals_count_cached != pending_proposals_active_count(pending_proposals_cache.entries[:]) {
			return "cached proposal count disagrees with cache entries"
		}
		return pending_proposals_store_check(pending_proposals_cache.entries[:])
	}
	return ""
}

@(private = "file")
pending_proposal_clone :: proc(p: Pending_Proposal, a: runtime.Allocator) -> Pending_Proposal {
	out := p
	out.id = strings.clone(p.id, a)
	out.kind = strings.clone(p.kind, a)
	out.signature = strings.clone(p.signature, a)
	out.scope_key = strings.clone(p.scope_key, a)
	out.scope_projects = strings.clone(p.scope_projects, a)
	out.scope_harnesses = strings.clone(p.scope_harnesses, a)
	out.scope_models = strings.clone(p.scope_models, a)
	out.session_id = strings.clone(p.session_id, a)
	out.project_tag = strings.clone(p.project_tag, a)
	out.summary = strings.clone(p.summary, a)
	out.why = strings.clone(p.why, a)
	out.suggested_scope = strings.clone(p.suggested_scope, a)
	out.seen_session_ids = strings.clone(p.seen_session_ids, a)
	out.similar_to = strings.clone(p.similar_to, a)
	out.conflict_note = strings.clone(p.conflict_note, a)
	out.custom_cmd_type = strings.clone(p.custom_cmd_type, a)
	out.custom_cmd_json = strings.clone(p.custom_cmd_json, a)
	out.retired_json = strings.clone(p.retired_json, a)
	return out
}

@(private = "file")
pending_proposals_cache_store_locked :: proc(file: Proposal_Store_File, src: []Pending_Proposal) {
	ca := proposal_store_cache_reset(&pending_proposals_cache.meta, file)
	pending_proposals_cache.entries = make([dynamic]Pending_Proposal, 0, len(src), ca)
	for p in src {
		append(&pending_proposals_cache.entries, pending_proposal_clone(p, ca))
	}
	pending_proposals_cache.meta.valid = true
}

// Fast in-memory count of pending customizations (ZERO disk I/O — safe for core_tick).
pending_proposals_count_fast :: proc() -> int {
	sync.lock(&pending_proposals_mu)
	defer sync.unlock(&pending_proposals_mu)
	return pending_proposals_count_cached
}

// Reloads pending-proposals.json (updating the cached count) and returns the count.
// Called at startup (main.odin, serve.odin) and by atlas_overview.
pending_proposals_refresh :: proc() -> int {
	sync.lock(&pending_proposals_mu)
	defer sync.unlock(&pending_proposals_mu)
	entries, err := pending_proposals_load_locked(context.temp_allocator)
	if err != "" do return pending_proposals_count_cached
	pending_proposals_count_cached = pending_proposals_active_count(entries[:])
	return pending_proposals_count_cached
}

// Returns a snapshot of currently pending proposals (uses mtime-validated cache).
@(private = "package")
pending_proposals_snapshot :: proc(allocator := context.temp_allocator) -> (entries: [dynamic]Pending_Proposal, err: string) {
	sync.lock(&pending_proposals_mu)
	defer sync.unlock(&pending_proposals_mu)
	return pending_proposals_load_locked(allocator)
}

// ---- deterministic signatures & scope keys ----
@(private = "package")
proposal_hash_hex16 :: proc(parts: []string, allocator := context.temp_allocator) -> string {
	ctx: sha2.Context_256
	sha2.init_256(&ctx)
	sep := [1]u8{0}
	for p, i in parts {
		if i > 0 do sha2.update(&ctx, sep[:])
		sha2.update(&ctx, transmute([]u8)p)
	}
	digest: [32]u8
	sha2.final(&ctx, digest[:])
	hex_chars := "0123456789abcdef"
	buf: [16]u8
	for i in 0 ..< 8 {
		buf[i * 2] = hex_chars[digest[i] >> 4]
		buf[i * 2 + 1] = hex_chars[digest[i] & 0x0f]
	}
	return strings.clone(string(buf[:]), allocator)
}

proposal_is_active_kind :: proc(kind: string) -> bool {
	return kind == "customization"
}

pending_proposals_active_count :: proc(entries: []Pending_Proposal) -> int {
	n := 0
	for p in entries do if proposal_is_active_kind(p.kind) do n += 1
	return n
}


// Deterministic canonical scope key from (scope_projects, scope_harnesses, scope_models) CSVs.
// Returns "" when all three axes are empty/global.
proposal_scope_key :: proc(scope_projects, scope_harnesses, scope_models: string, allocator := context.temp_allocator) -> string {
	sc, err := scope_parse_csv_fields(scope_projects, scope_harnesses, scope_models, context.temp_allocator)
	if err != "" || sc.invalid {
		return fmt.aprintf("raw:%s|%s|%s", strings.trim_space(scope_projects), strings.trim_space(scope_harnesses), strings.trim_space(scope_models), allocator = allocator)
	}
	if len(sc.projects) == 0 && len(sc.harnesses) == 0 && len(sc.models) == 0 {
		return ""
	}
	ps := make([dynamic]string, 0, len(sc.projects), context.temp_allocator)
	for p in sc.projects do append(&ps, scope_canonical_project(p, context.temp_allocator))
	slice.sort(ps[:])

	hs := make([dynamic]string, 0, len(sc.harnesses), context.temp_allocator)
	for h in sc.harnesses do append(&hs, scope_normalize_harness(h))
	slice.sort(hs[:])

	ms := make([dynamic]string, 0, len(sc.models), context.temp_allocator)
	for m in sc.models do append(&ms, scope_normalize_model(m, context.temp_allocator))
	slice.sort(ms[:])

	return fmt.aprintf(
		"p=%s|h=%s|m=%s",
		strings.join(ps[:], ",", context.temp_allocator),
		strings.join(hs[:], ",", context.temp_allocator),
		strings.join(ms[:], ",", context.temp_allocator),
		allocator = allocator,
	)
}

// Formats an inline `[scope: ...]` tag from validated scope CSVs, or "" if global.
@(private = "package")
proposal_format_inline_scope :: proc(scope_projects, scope_harnesses, scope_models: string) -> string {
	sc, err := scope_parse_csv_fields(scope_projects, scope_harnesses, scope_models, context.temp_allocator)
	if err != "" || sc.invalid do return ""
	if len(sc.projects) == 0 && len(sc.harnesses) == 0 && len(sc.models) == 0 do return ""
	parts := make([dynamic]string, 0, 3, context.temp_allocator)
	if len(sc.projects) > 0 {
		append(&parts, fmt.tprintf("projects=%s", strings.join(sc.projects, ", ", context.temp_allocator)))
	}
	if len(sc.harnesses) > 0 {
		append(&parts, fmt.tprintf("harnesses=%s", strings.join(sc.harnesses, ", ", context.temp_allocator)))
	}
	if len(sc.models) > 0 {
		append(&parts, fmt.tprintf("models=%s", strings.join(sc.models, ", ", context.temp_allocator)))
	}
	return fmt.tprintf("[scope: %s]", strings.join(parts[:], "; ", context.temp_allocator))
}

// ---- path, ID & persistence ----

pending_proposals_path :: proc(allocator := context.temp_allocator) -> string {
	mdir := skills_metrics_dir(context.temp_allocator)
	if mdir == "" do return ""
	return fmt.aprintf("%s/pending-proposals.json", mdir, allocator = allocator)
}

@(private = "file")
pending_proposal_gen_id :: proc(allocator := context.temp_allocator) -> string {
	rnd: [4]u8
	crypto.rand_bytes(rnd[:])
	return fmt.aprintf("prop_%s", string(hex.encode(rnd[:], context.temp_allocator)), allocator = allocator)
}

@(private = "file")
pending_proposals_load_locked :: proc(allocator := context.temp_allocator, fresh := false) -> (entries: [dynamic]Pending_Proposal, err: string) {
	entries = make([dynamic]Pending_Proposal, allocator)
	path := pending_proposals_path(context.temp_allocator)
	if path == "" do return entries, "metrics directory unavailable"

	file, is_sym := proposal_store_stat(path)
	if !fresh && !is_sym && pending_proposals_cache.meta.valid && pending_proposals_cache.meta.file == file {
		for p in pending_proposals_cache.entries {
			append(&entries, pending_proposal_clone(p, allocator))
		}
		pending_proposals_count_cached = pending_proposals_active_count(entries[:])
		return entries, ""
	}

	pending_proposals_disk_reads += 1
	root, empty, rerr := proposal_store_read(path, "pending-proposals.json", PENDING_PROPOSALS_MAX_BYTES)
	if rerr != "" do return entries, rerr
	if empty {
		pending_proposals_count_cached = 0
		pending_proposals_cache_store_locked(file, entries[:])
		return entries, ""
	}
	arr, aok := root["proposals"].(json.Array)
	if !aok do return entries, "pending-proposals.json missing proposals array"

	if len(arr) > PENDING_PROPOSALS_MAX_ENTRIES do return entries, "pending proposals exceed max entries"
	for item in arr {
		o, ok := item.(json.Object)
		if !ok do continue
		id, _ := o["id"].(json.String)
		kind, _ := o["kind"].(json.String)
		sig, _ := o["signature"].(json.String)
		if !proposal_is_active_kind(kind) {
			raw, merr := json.marshal(item, {}, context.temp_allocator)
			if merr != nil do return entries, "cannot preserve retired proposal"
			append(&entries, Pending_Proposal{id = strings.clone(id, allocator), kind = strings.clone(kind, allocator), signature = strings.clone(sig, allocator), seen_sessions = 1, retired_json = strings.clone(string(raw), allocator)})
			continue
		}
		if id == "" || kind == "" || sig == "" do continue
		str_of :: proc(o: json.Object, k: string, alloc: runtime.Allocator) -> string {
			if s, ok := o[k].(json.String); ok do return strings.clone(string(s), alloc)
			return ""
		}
		int_of :: proc(o: json.Object, k: string) -> int {
			#partial switch tv in o[k] {
			case json.Integer: return int(tv)
			case json.Float:   return int(tv)
			}
			return 0
		}
		cts: i64 = 0
		#partial switch tv in o["created_ts"] {
		case json.Integer: cts = i64(tv)
		case json.Float:   cts = i64(tv)
		}
		seen_sessions := int_of(o, "seen_sessions")
		if seen_sessions <= 0 do seen_sessions = 1
		sess_id := str_of(o, "session_id", allocator)
		seen_sids := str_of(o, "seen_session_ids", allocator)
		if seen_sids == "" && sess_id != "" {
			seen_sids = strings.clone(sess_id, allocator)
		}

		np := Pending_Proposal{
			id                    = strings.clone(string(id), allocator),
			kind                  = strings.clone(string(kind), allocator),
			signature             = strings.clone(string(sig), allocator),
			scope_key             = str_of(o, "scope_key", allocator),
			scope_projects        = str_of(o, "scope_projects", allocator),
			scope_harnesses       = str_of(o, "scope_harnesses", allocator),
			scope_models          = str_of(o, "scope_models", allocator),
			session_id            = sess_id,
			project_tag           = str_of(o, "project_tag", allocator),
			summary               = str_of(o, "summary", allocator),
			why                   = str_of(o, "why", allocator),
			suggested_scope       = str_of(o, "suggested_scope", allocator),
			seen_sessions         = seen_sessions,
			seen_session_ids      = seen_sids,
			similar_to            = str_of(o, "similar_to", allocator),
			conflict_note         = str_of(o, "conflict_note", allocator),
			custom_cmd_type       = str_of(o, "custom_cmd_type", allocator),
			custom_cmd_json       = str_of(o, "custom_cmd_json", allocator),
			created_ts            = cts,
		}

		append(&entries, np)
	}
	pending_proposals_count_cached = pending_proposals_active_count(entries[:])
	pending_proposals_cache_store_locked(file, entries[:])
	return entries, ""
}

@(private = "file")
pending_proposal_serialize_one :: proc(b: ^strings.Builder, p: Pending_Proposal) {
	if p.retired_json != "" {
		strings.write_string(b, p.retired_json)
		return
	}
	strings.write_string(b, `{"id":`); json_quote(b, p.id)
	strings.write_string(b, `,"kind":`); json_quote(b, p.kind)
	strings.write_string(b, `,"signature":`); json_quote(b, p.signature)
	strings.write_string(b, `,"scope_key":`); json_quote(b, p.scope_key)
	strings.write_string(b, `,"scope_projects":`); json_quote(b, p.scope_projects)
	strings.write_string(b, `,"scope_harnesses":`); json_quote(b, p.scope_harnesses)
	strings.write_string(b, `,"scope_models":`); json_quote(b, p.scope_models)
	strings.write_string(b, `,"session_id":`); json_quote(b, p.session_id)
	strings.write_string(b, `,"project_tag":`); json_quote(b, p.project_tag)
	strings.write_string(b, `,"summary":`); json_quote(b, p.summary)
	strings.write_string(b, `,"why":`); json_quote(b, p.why)
	strings.write_string(b, `,"suggested_scope":`); json_quote(b, p.suggested_scope)
	seen := p.seen_sessions > 0 ? p.seen_sessions : 1
	fmt.sbprintf(b, `,"seen_sessions":%d`, seen)
	seen_sids := p.seen_session_ids != "" ? p.seen_session_ids : p.session_id
	strings.write_string(b, `,"seen_session_ids":`); json_quote(b, seen_sids)
	strings.write_string(b, `,"similar_to":`); json_quote(b, p.similar_to)
	strings.write_string(b, `,"conflict_note":`); json_quote(b, p.conflict_note)
	if p.custom_cmd_type != "" {
		strings.write_string(b, `,"custom_cmd_type":`); json_quote(b, p.custom_cmd_type)
		strings.write_string(b, `,"custom_cmd_json":`); json_quote(b, p.custom_cmd_json)
	}
	fmt.sbprintf(b, `,"created_ts":%d}`, p.created_ts)
}

@(private = "file")
pending_proposals_save_locked :: proc(entries: []Pending_Proposal) -> (ok: bool, err: string) {
	path := pending_proposals_path(context.temp_allocator)
	if path == "" do return false, "metrics directory unavailable"
	dir := filepath.dir(path)
	real_dir, derr := memory_ensure_dir_nofollow(dir)
	if derr != "" do return false, derr

	start := len(entries) > PENDING_PROPOSALS_MAX_ENTRIES ? len(entries) - PENDING_PROPOSALS_MAX_ENTRIES : 0
	cand := entries[start:]
	serialized := make([]string, len(cand), context.temp_allocator)
	for p, i in cand {
		eb := strings.builder_make(context.temp_allocator)
		pending_proposal_serialize_one(&eb, p)
		serialized[i] = strings.to_string(eb)
	}

	// Enforce PENDING_PROPOSALS_MAX_BYTES by dropping oldest proposals first so
	// pending-proposals.json can never exceed the load limit.
	header :: `{"version":2,"proposals":[`
	footer :: "]}\n"
	total_bytes := len(header) + len(footer)
	keep_rel := len(serialized)
	for i := len(serialized) - 1; i >= 0; i -= 1 {
		add := len(serialized[i]) + (keep_rel < len(serialized) ? 1 : 0)
		if total_bytes + add > PENDING_PROPOSALS_MAX_BYTES {
			break
		}
		total_bytes += add
		keep_rel = i
	}
	keep_from := start + keep_rel
	for p in entries[:keep_from] do if p.retired_json != "" do return false, "Inbox full; cannot discard retired proposals"

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, header)
	for i in keep_rel ..< len(serialized) {
		if i > keep_rel do strings.write_byte(&b, ',')
		strings.write_string(&b, serialized[i])
	}
	strings.write_string(&b, footer)
	wok, werr := proposal_store_write(&pending_proposals_cache.meta, real_dir, path, strings.to_string(b))
	if wok {
		pending_proposals_disk_writes += 1
		pending_proposals_count_cached = pending_proposals_active_count(entries[keep_from:])
		file, _ := proposal_store_stat(path)
		pending_proposals_cache_store_locked(file, entries[keep_from:])
	}
	return wok, werr
}

@(private = "file")
pending_proposals_stage_one_locked :: proc(
	entries: ^[dynamic]Pending_Proposal,
	p: Pending_Proposal,
	allocator := context.temp_allocator,
) -> (staged_id: string, already_pending: bool, dirty: bool, err: string) {
	if !proposal_is_active_kind(p.kind) {
		return "", false, false, PROPOSAL_RETIRED_APPROVE_ERR
	}
	if p.signature == "" {
		return "", false, false, "proposal signature is required"
	}
	if len(p.custom_cmd_json) > PENDING_PROPOSAL_CUSTOM_CMD_MAX_BYTES {
		return "", false, false, fmt.tprintf("customization command payload exceeds %d-byte limit", PENDING_PROPOSAL_CUSTOM_CMD_MAX_BYTES)
	}

	for existing in entries^ {
		if existing.signature == p.signature && existing.kind == p.kind && existing.scope_key == p.scope_key {
			return strings.clone(existing.id, allocator), true, false, ""
		}
	}

	np := p
	if np.id == "" do np.id = pending_proposal_gen_id(context.temp_allocator)
	if np.created_ts <= 0 do np.created_ts = time.time_to_unix(time.now())
	if np.seen_sessions <= 0 do np.seen_sessions = 1
	if np.seen_session_ids == "" && np.session_id != "" do np.seen_session_ids = np.session_id
	append(entries, np)
	return strings.clone(np.id, allocator), false, true, ""
}

// Stages a customization into pending-proposals.json
// (deduping by signature + kind + scope_key). Updates cached count and syncs state.atlas_pending.
pending_proposals_stage :: proc(p: Pending_Proposal, allocator := context.temp_allocator) -> (staged_id: string, already_pending: bool, err: string) {
	if !proposal_is_active_kind(p.kind) {
		return "", false, PROPOSAL_RETIRED_APPROVE_ERR
	}
	if p.signature == "" {
		return "", false, "proposal signature is required"
	}
	if len(p.custom_cmd_json) > PENDING_PROPOSAL_CUSTOM_CMD_MAX_BYTES {
		return "", false, fmt.tprintf("customization command payload exceeds %d-byte limit", PENDING_PROPOSAL_CUSTOM_CMD_MAX_BYTES)
	}

	sync.lock(&pending_proposals_mu)
	entries, lerr := pending_proposals_load_locked()
	if lerr != "" {
		sync.unlock(&pending_proposals_mu)
		return "", false, lerr
	}

	id, already, dirty, serr := pending_proposals_stage_one_locked(&entries, p, allocator)
	if serr != "" {
		sync.unlock(&pending_proposals_mu)
		return "", false, serr
	}
	if dirty {
		wok, werr := pending_proposals_save_locked(entries[:])
		sync.unlock(&pending_proposals_mu)
		if !wok do return "", false, werr
		if !already do atlas_live_state_sync()
		return id, already, ""
	}
	sync.unlock(&pending_proposals_mu)
	return id, already, ""
}

Proposal_Presentation :: struct {
	delivery:      string,
	target_file:   string,
	preview:       string,
	conflict_note: string,
}

@(private = "file")
proposal_compute_presentation :: proc(p: Pending_Proposal, skills_snap: []Skill_Record) -> (out: Proposal_Presentation) {
	out.conflict_note = p.conflict_note

	switch p.kind {
	case "customization":
		out.target_file = p.custom_cmd_type != "" ? p.custom_cmd_type : "customization"
		out.delivery = "If you turn this on: applies this agent-requested customization change on your Mac."
		pb := strings.builder_make(context.temp_allocator)
		short_hash :: proc(h: string) -> string {
			t := strings.trim_space(h)
			if len(t) > 12 do return t[:12]
			return t
		}
		target_inst_file :: proc(t: string) -> string {
			switch strings.to_lower(strings.trim_space(t), context.temp_allocator) {
			case "global":  return "instructions/AGENTS.md"
			case "pi":      return "instructions/pi.md"
			case "claude":  return "instructions/CLAUDE.md"
			case "codex":   return "instructions/codex.md"
			case "agy":     return "instructions/agy.md"
			case "copilot": return "instructions/copilot.md"
			}
			return t != "" ? fmt.tprintf("instructions/%s", t) : "instructions"
		}
		parsed_cmd, perr := parse_command(p.custom_cmd_json, context.temp_allocator)
		if perr != "" {
			lbl := strings.trim_space(p.summary)
			if lbl == "" do lbl = out.target_file
			out.preview = fmt.tprintf("+ %s\n(payload parse error: %s)", lbl, perr)
			break
		}
		#partial switch cc in parsed_cmd {
		case Instructions_Set:
			tf := target_inst_file(cc.target)
			out.target_file = tf
			fmt.sbprintf(&pb, "Target: %s", tf)
			if m := strings.trim_space(cc.mode); m != "" {
				fmt.sbprintf(&pb, "\nMode: %s", m)
			}
			if txt, has_txt := cc.text.?; has_txt {
				fmt.sbprintf(&pb, "\nContent (%d bytes):", len(txt))
				trimmed := strings.trim_space(txt)
				if trimmed == "" {
					strings.write_string(&pb, "\n+ (empty)")
				} else {
					rem := trimmed
					for raw_line in strings.split_lines_iterator(&rem) {
						strings.write_string(&pb, "\n+ ")
						strings.write_string(&pb, raw_line)
					}
				}
			}
		case Instructions_Adopt:
			tf := target_inst_file(cc.target)
			out.target_file = tf
			fmt.sbprintf(&pb, "Source: %s\nTarget: %s", cc.source_path, tf)
			if m := strings.trim_space(cc.mode); m != "" {
				fmt.sbprintf(&pb, "\nMode: %s", m)
			}
			fmt.sbprintf(&pb, "\nArchive source: %v · Cleanup symlinks: %v", cc.archive_source, cc.cleanup_symlinks)
		case Skill_Adopt:
			slug := strings.trim_space(cc.name)
			clean_src, _ := filepath.clean(strings.trim_space(cc.source_path), context.temp_allocator)
			src_dir := strings.equal_fold(filepath.base(clean_src), "SKILL.md") ? filepath.dir(clean_src) : clean_src
			if slug == "" && src_dir != "" {
				slug = strings.to_lower(filepath.base(src_dir), context.temp_allocator)
			}
			out.target_file = slug != "" ? fmt.tprintf("skills/%s/SKILL.md", slug) : "skills/"
			fmt.sbprintf(&pb, "Source: %s\nTarget skill: %s", cc.source_path, slug != "" ? slug : "(auto)")
			if h := strings.trim_space(cc.harnesses); h != "" {
				fmt.sbprintf(&pb, "\nHarnesses: %s", h)
			}
			if pr := strings.trim_space(cc.projects); pr != "" {
				fmt.sbprintf(&pb, "\nProjects: %s", pr)
			}
			fmt.sbprintf(&pb, "\nArchive source: %v · Cleanup symlinks: %v", cc.archive_source, cc.cleanup_symlinks)
			if src_dir != "" && strings.has_prefix(src_dir, "/") && !customization_path_has_dotdot(src_dir) &&
			   !customization_is_agy_profile_path(src_dir) && !settings_credential_name(src_dir) && !settings_credential(src_dir) {
				if real_s := strings.trim_right(fs_real(src_dir), "/"); real_s != "" &&
				   !customization_is_agy_profile_path(real_s) && !settings_credential_name(real_s) && !settings_credential(real_s) {
					if scan, serr := skill_scan_assets(real_s, context.temp_allocator); serr == "" {
						fmt.sbprintf(&pb, "\nSibling files: %d", len(scan.files))
						if len(scan.files) > 0 {
							strings.write_string(&pb, " (")
							lim := min(len(scan.files), 8)
							for i in 0 ..< lim {
								if i > 0 do strings.write_string(&pb, ", ")
								strings.write_string(&pb, scan.files[i].rel_path)
							}
							if len(scan.files) > lim {
								fmt.sbprintf(&pb, ", +%d more", len(scan.files) - lim)
							}
							strings.write_byte(&pb, ')')
						}
					}
				}
			}
		case Skills_Adopt_All:
			out.target_file = "skills/* (bulk adopt)"
			dh_slugs := make(map[string]bool, len(skills_snap), context.temp_allocator)
			for sr in skills_snap {
				dh_slugs[sr.meta.name] = true
			}
			excluded := make(map[string]bool, 8, context.temp_allocator)
			if ex_raw := strings.trim_space(cc.exclude_slugs); ex_raw != "" {
				for tok in strings.split(ex_raw, ",", context.temp_allocator) {
					t := strings.to_lower(strings.trim_space(tok), context.temp_allocator)
					if t != "" do excluded[t] = true
				}
			}
			natives := customization_discover_native_skills(context.temp_allocator)
			slugs := make([dynamic]string, 0, len(natives), context.temp_allocator)
			seen_sl := make(map[string]bool, len(natives), context.temp_allocator)
			for ns in natives {
				sl := strings.to_lower(strings.trim_space(ns.name), context.temp_allocator)
				if !skill_name_ok(sl) || dh_slugs[sl] || excluded[sl] || seen_sl[sl] do continue
				seen_sl[sl] = true
				append(&slugs, sl)
			}
			slice.sort(slugs[:])
			fmt.sbprintf(&pb, "Skills to adopt: %d", len(slugs))
			fmt.sbprintf(&pb, "\nArchive source: %v · Cleanup symlinks: %v", cc.archive_source, cc.cleanup_symlinks)
			if h := strings.trim_space(cc.harnesses); h != "" {
				fmt.sbprintf(&pb, "\nHarnesses: %s", h)
			}
			if ex := strings.trim_space(cc.exclude_slugs); ex != "" {
				fmt.sbprintf(&pb, "\nExclude: %s", ex)
			}
			if len(slugs) > 0 {
				strings.write_string(&pb, "\nSlugs: ")
				lim := min(len(slugs), 12)
				for i in 0 ..< lim {
					if i > 0 do strings.write_string(&pb, ", ")
					strings.write_string(&pb, slugs[i])
				}
				if len(slugs) > lim {
					fmt.sbprintf(&pb, ", +%d more", len(slugs) - lim)
				}
			}
		case Skill_Set_Scope:
			out.target_file = fmt.tprintf("skills/%s/SKILL.md", cc.name)
			fmt.sbprintf(&pb, "Skill: %s", cc.name)
			if hv, has_h := cc.harnesses.?; has_h {
				fmt.sbprintf(&pb, "\nHarnesses: %s", strings.trim_space(hv) != "" ? hv : "all")
			}
			if pv, has_p := cc.projects.?; has_p {
				fmt.sbprintf(&pb, "\nProjects: %s", strings.trim_space(pv) != "" ? pv : "global")
			}
			if av, has_a := cc.allow_atlas_patches.?; has_a {
				fmt.sbprintf(&pb, "\nAllow Atlas patches: %v", av)
			}
		case Skill_Trust_Assets:
			out.target_file = fmt.tprintf("skills/%s/", cc.name)
			fmt.sbprintf(&pb, "Trust assets for skill: %s", cc.name)
			if sh := short_hash(cc.expected_manifest_sha256); sh != "" {
				fmt.sbprintf(&pb, "\nPinned manifest SHA-256: %s…", sh)
			}
		case Skills_Trust_All:
			out.target_file = "skills/* (asset trust)"
			sync.lock(&skills_mu)
			manifests := skills_asset_manifests_load_locked(context.temp_allocator)
			cur_digest, dirty_items := skills_trust_all_compute_digest_locked(skills_snap, manifests, context.temp_allocator)
			sync.unlock(&skills_mu)
			fmt.sbprintf(&pb, "Trust assets for %d dirty skill(s)", len(dirty_items))
			if sh := short_hash(cc.expected_digest); sh != "" {
				fmt.sbprintf(&pb, "\nPinned batch digest: %s…", sh)
				if cur_digest != strings.trim_space(cc.expected_digest) {
					strings.write_string(&pb, " (CHANGED — approval will refuse)")
				}
			}
			if len(dirty_items) > 0 {
				strings.write_string(&pb, "\nSkills: ")
				lim := min(len(dirty_items), 12)
				for i in 0 ..< lim {
					if i > 0 do strings.write_string(&pb, ", ")
					fmt.sbprintf(&pb, "%s (%s…)", dirty_items[i].slug, short_hash(dirty_items[i].manifest_sha256))
				}
				if len(dirty_items) > lim {
					fmt.sbprintf(&pb, ", +%d more", len(dirty_items) - lim)
				}
			}
		case:
			lbl := strings.trim_space(p.summary)
			if lbl == "" do lbl = out.target_file
			fmt.sbprintf(&pb, "+ %s", lbl)
		}
		out.preview = strings.to_string(pb)

	}
	return
}

@(private = "file")
proposal_load_by_id :: proc(id: string) -> (card: Pending_Proposal, err: string) {
	sync.lock(&pending_proposals_mu)
	defer sync.unlock(&pending_proposals_mu)
	entries, lerr := pending_proposals_load_locked(fresh = true)
	if lerr != "" do return {}, lerr
	idx := -1
	for p, i in entries do if p.id == id {
		if idx >= 0 do return {}, "ambiguous proposal id"
		idx = i
	}
	if idx < 0 do return {}, "proposal id not found"
	if !proposal_is_active_kind(entries[idx].kind) do return {}, PROPOSAL_RETIRED_APPROVE_ERR
	return entries[idx], ""
}

@(private = "file")
proposal_remove_by_id :: proc(id: string) -> string {
	sync.guard(&pending_proposals_mu)
	entries, err := pending_proposals_load_locked(fresh = true)
	if err != "" do return err
	idx := -1
	for p, i in entries do if p.id == id {
		if idx >= 0 do return "ambiguous proposal id"
		idx = i
	}
	if idx < 0 do return "Proposal gone. Refresh Inbox."
	if !proposal_is_active_kind(entries[idx].kind) do return PROPOSAL_RETIRED_APPROVE_ERR
	ordered_remove(&entries, idx)
	_, err = pending_proposals_save_locked(entries[:])
	return err
}

// ---- command handlers ----

proposal_list_apply :: proc(c: Proposal_List, caller: Caller) -> (Result, bool) {
	sync.lock(&pending_proposals_mu)
	entries, lerr := pending_proposals_load_locked(context.temp_allocator)
	sync.unlock(&pending_proposals_mu)
	if lerr != "" do return fail(lerr), false

	// Load skills snapshot ONCE (0 disk reads warm) if any bulk customization proposal is present.
	skills_snap: []Skill_Record
	for p in entries {
		if p.kind == "customization" && (p.custom_cmd_type == "skills_adopt_all" || p.custom_cmd_type == "skills_trust_all") {
			if recs, serr := skills_list_records(context.temp_allocator); serr == "" {
				skills_snap = recs[:]
			}
			break
		}
	}

	max_out := c.limit > 0 ? min(c.limit, PENDING_PROPOSALS_MAX_ENTRIES) : PENDING_PROPOSALS_MAX_ENTRIES

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"count":%d,"proposals":[`, pending_proposals_active_count(entries[:]))
	written := 0
	#reverse for p in entries {
		if !proposal_is_active_kind(p.kind) do continue
		if written >= max_out do break
		if written > 0 do strings.write_byte(&b, ',')
		written += 1
		pres := proposal_compute_presentation(p, skills_snap)
		strings.write_string(&b, `{"id":`); json_quote(&b, p.id)
		strings.write_string(&b, `,"kind":`); json_quote(&b, p.kind)
		strings.write_string(&b, `,"signature":`); json_quote(&b, p.signature)
		strings.write_string(&b, `,"scope_key":`); json_quote(&b, p.scope_key)
		strings.write_string(&b, `,"scope_projects":`); json_quote(&b, p.scope_projects)
		strings.write_string(&b, `,"scope_harnesses":`); json_quote(&b, p.scope_harnesses)
		strings.write_string(&b, `,"scope_models":`); json_quote(&b, p.scope_models)
		strings.write_string(&b, `,"session_id":`); json_quote(&b, p.session_id)
		strings.write_string(&b, `,"summary":`); json_quote(&b, p.summary)
		strings.write_string(&b, `,"why":`); json_quote(&b, p.why)
		strings.write_string(&b, `,"suggested_scope":`); json_quote(&b, p.suggested_scope)
		seen := p.seen_sessions > 0 ? p.seen_sessions : 1
		fmt.sbprintf(&b, `,"seen_sessions":%d`, seen)
		strings.write_string(&b, `,"similar_to":`); json_quote(&b, p.similar_to)
		strings.write_string(&b, `,"conflict_note":`); json_quote(&b, pres.conflict_note)
		strings.write_string(&b, `,"delivery":`); json_quote(&b, pres.delivery)
		strings.write_string(&b, `,"target_file":`); json_quote(&b, pres.target_file)
		strings.write_string(&b, `,"preview":`); json_quote(&b, pres.preview)
		strings.write_string(&b, `,"capacity_note":""`)
		strings.write_string(&b, `,"target_locked":false`)
		strings.write_string(&b, `,"custom_cmd_type":`); json_quote(&b, p.custom_cmd_type)
		fmt.sbprintf(&b, `,"created_ts":%d}`, p.created_ts)
	}
	strings.write_string(&b, `]}`)
	return {ok = true, data = strings.to_string(b)}, false
}

@(private = "file")
proposal_resolve_override_axis :: proc(axis, override_raw, default_raw: string) -> (val: string, err: string) {
	ov := strings.trim_space(override_raw)
	if ov == "" {
		return strings.trim_space(default_raw), ""
	}
	if scope_is_clear_token(ov) {
		return "", ""
	}
	items, _, perr := scope_parse_update_axis(axis, ov, context.temp_allocator)
	if perr != "" do return "", perr
	return strings.join(items, ", ", context.temp_allocator), ""
}

proposal_approve_apply :: proc(c: Proposal_Approve, caller: Caller) -> (Result, bool) {
	if !memory_is_local_user(caller) {
		return fail("proposal_approve requires the local user"), false
	}
	id := strings.trim_space(c.id)
	if id == "" do return fail("id is required"), false

	p, lerr := proposal_load_by_id(id)
	if lerr != "" do return fail(lerr), false

	eff_projects, e1 := proposal_resolve_override_axis("scope_projects", c.scope_projects, p.scope_projects)
	if e1 != "" do return fail(e1), false
	eff_harnesses, e2 := proposal_resolve_override_axis("scope_harnesses", c.scope_harnesses, p.scope_harnesses)
	if e2 != "" do return fail(e2), false
	eff_models, e3 := proposal_resolve_override_axis("scope_models", c.scope_models, p.scope_models)
	if e3 != "" do return fail(e3), false

	// Validate optional target override (grow-only wire tolerance).
	req_target := strings.to_lower(strings.trim_space(c.target), context.temp_allocator)
	switch req_target {
	case "", "recall", "loaded", "user", "memory":
	case:
		return fail("target must be recall, loaded, user, or memory"), false
	}

	// Validate final combined scope (fail closed).
	if _, serr := scope_parse_csv_fields(eff_projects, eff_harnesses, eff_models, context.temp_allocator); serr != "" {
		return fail(serr), false
	}

	apply_res: Result
	if p.kind == "customization" {
		// Strictly allowlist only the 7 customization mutation commands.
		switch p.custom_cmd_type {
		case "instructions_set", "instructions_adopt", "skill_set_scope",
		     "skill_trust_assets", "skill_adopt", "skills_adopt_all", "skills_trust_all":
		case:
			return fail("unsupported customization command in proposal"), false
		}
		if strings.trim_space(p.custom_cmd_json) == "" {
			return fail("customization proposal is missing command payload"), false
		}
		parsed_cmd, perr := parse_command(p.custom_cmd_json, context.temp_allocator)
		if perr != "" {
			return fail(fmt.tprintf("invalid customization proposal payload: %s", perr)), false
		}
		if command_type(parsed_cmd) != p.custom_cmd_type {
			return fail("customization proposal command type mismatch"), false
		}
		internal_caller := Caller{kind = .Internal}
		#partial switch cc in parsed_cmd {
		case Instructions_Set:
			apply_res, _ = instructions_set_apply(cc, internal_caller)
		case Instructions_Adopt:
			apply_res, _ = instructions_adopt_apply(cc, internal_caller)
		case Skill_Set_Scope:
			apply_res, _ = skill_set_scope_apply(cc, internal_caller)
		case Skill_Trust_Assets:
			apply_res, _ = skill_trust_assets_apply(cc, internal_caller)
		case Skill_Adopt:
			apply_res, _ = skill_adopt_apply(cc, internal_caller)
		case Skills_Adopt_All:
			apply_res, _ = skills_adopt_all_apply(cc, internal_caller)
		case Skills_Trust_All:
			apply_res, _ = skills_trust_all_apply(cc, internal_caller)
		case:
			return fail("unsupported customization command in proposal"), false
		}
	} else {
		return fail("unsupported proposal kind"), false
	}

	if !apply_res.ok {
		return fail(apply_res.error), false
	}

	warning := ""
	if err := proposal_remove_by_id(p.id); err != "" {
		warning = "Applied, but Inbox cleanup failed. Refresh Inbox before deciding again."
	}

	atlas_live_state_sync()

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"approved":true,"id":`); json_quote(&b, p.id)
	strings.write_string(&b, `,"kind":`); json_quote(&b, p.kind)
	strings.write_string(&b, `,"scope_projects":`); json_quote(&b, eff_projects)
	strings.write_string(&b, `,"scope_harnesses":`); json_quote(&b, eff_harnesses)
	strings.write_string(&b, `,"scope_models":`); json_quote(&b, eff_models)
	strings.write_string(&b, `,"detail":`); json_quote(&b, apply_res.data)
	if warning != "" {
		strings.write_string(&b, `,"warning":`); json_quote(&b, warning)
	}
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, false
}

@(private = "package")
proposal_extract_json_u64 :: proc(raw, key: string) -> u64 {
	pat := fmt.tprintf(`"%s":`, key)
	idx := strings.index(raw, pat)
	if idx < 0 do return 0
	rest := strings.trim_left(raw[idx + len(pat):], " \t")
	end := 0
	for end < len(rest) && rest[end] >= '0' && rest[end] <= '9' {
		end += 1
	}
	if end == 0 do return 0
	v, ok := strconv.parse_u64(rest[:end])
	return ok ? v : 0
}

proposal_dismiss_apply :: proc(c: Proposal_Dismiss, caller: Caller) -> (Result, bool) {
	if !memory_is_local_user(caller) {
		return fail("proposal_dismiss requires the local user"), false
	}
	id := strings.trim_space(c.id)
	if id == "" do return fail("id is required"), false

	removed, err := proposal_load_by_id(id)
	if err != "" do return fail(err), false

	rej_id := ""
	if c.remember {
		re, rok, rerr := rejection_record(removed.signature, removed.kind, removed.scope_key, removed.summary, c.reason, context.temp_allocator)
		if !rok {
			return fail(fmt.tprintf("failed to record rejection: %s", rerr)), false
		}
		rej_id = re.id
	}

	if err := proposal_remove_by_id(removed.id); err != "" do return fail(err), false

	atlas_live_state_sync()

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"dismissed":true,"id":`); json_quote(&b, removed.id)
	fmt.sbprintf(&b, `,"remembered":%v`, c.remember)
	if rej_id != "" {
		strings.write_string(&b, `,"rejection_id":`); json_quote(&b, rej_id)
	}
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, false
}
