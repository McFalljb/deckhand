package core

// Code-enforced rejected proposal store.
//
// Persistent bounded store at <data_dir>/metrics/rejected-proposals.json
// (0600, O_NOFOLLOW, atomic rename, jsonguard, max 500 entries).
//
// Core computes and attaches deterministic signatures itself; `rejection_is_blocked`
// is enforced in Odin code before staging or applying proposals — never left to LLM
// honour-system prompts. Users can inspect dismissed patterns via `rejection_list`
// and restore them via `rejection_restore` (local user only).

import "base:runtime"
import "core:crypto"
import "core:encoding/hex"
import "core:encoding/json"
import "core:fmt"
import "core:math"
import "core:mem/virtual"
import "core:path/filepath"
import "core:strings"
import "core:sync"
import "core:time"

// ---- commands ----

Rejection_List :: struct {}

Rejection_Restore :: struct {
	id: string,
}

// ---- constants & types ----

REJECTION_STORE_MAX_ENTRIES :: 500
REJECTION_STORE_MAX_BYTES :: 1024 * 1024
REJECTION_SUMMARY_MAX :: 240
REJECTION_REASON_MAX :: 240
REJECTION_CASE_MUTE_DEFAULT_DAYS :: 30
REJECTION_CASE_MUTE_MAX_DAYS :: 90

Rejection_Entry :: struct {
	id:                        string,
	signature:                 string,
	target_surface:            string, // "memory" | "skill" | "skill_patch" | "policy" | "rule" | "case" | v2 proposal surfaces
	scope_key:                 string,
	summary:                   string,
	reason:                    string,
	created_ts:                i64,
	expires_ts:                i64, // 0 = never expires (downgrade-safe additive field)
	baseline_rate_at_suppress: f64, // rate when muted for 2x spike auto-lift (0 = omitted)
}

@(private = "file")
Rejection_Store_Cache :: struct {
	digest: [32]u8,
	revision: u64,
	complete: bool,
	meta:    Learning_Store_Cache,
	entries: [dynamic]Rejection_Entry,
}

@(private = "file")
Forgotten_Lines_Cache :: struct {
	valid:      bool,
	arena_init: bool,
	arena:      virtual.Arena,
	path:       string,
	exists:     bool,
	mtime_sec:  i64,
	mtime_nsec: i64,
	size:       i64,
	terms:      [dynamic]string,
}

@(private = "file")
rejection_mu: sync.Mutex
@(private = "file")
rejection_cache: Rejection_Store_Cache
@(private = "file")
forgotten_cache: Forgotten_Lines_Cache

@(private = "file")
rejection_entry_clone :: proc(e: Rejection_Entry, a: runtime.Allocator) -> Rejection_Entry {
	return Rejection_Entry{
		id                        = strings.clone(e.id, a),
		signature                 = strings.clone(e.signature, a),
		target_surface            = strings.clone(e.target_surface, a),
		scope_key                 = strings.clone(e.scope_key, a),
		summary                   = strings.clone(e.summary, a),
		reason                    = strings.clone(e.reason, a),
		created_ts                = e.created_ts,
		expires_ts                = e.expires_ts,
		baseline_rate_at_suppress = e.baseline_rate_at_suppress,
	}
}

@(private = "file")
rejection_effective_expires_ts :: proc(e: Rejection_Entry) -> i64 {
	if e.expires_ts > 0 do return e.expires_ts
	if e.target_surface == "case" {
		// Downgrade safety: if an older core rewrote rejected-proposals.json and stripped expires_ts,
		// default Case mutes to created_ts + 30 days so a Case mute can never become permanent.
		base := e.created_ts > 0 ? e.created_ts : 0
		return base + i64(REJECTION_CASE_MUTE_DEFAULT_DAYS) * 86400
	}
	return 0
}

@(private = "file")
rejection_entry_is_expired :: proc(e: Rejection_Entry, now_s: i64) -> bool {
	exp := rejection_effective_expires_ts(e)
	return exp > 0 && now_s >= exp
}

@(private = "file")
rejection_clean_rate :: proc(r: f64) -> f64 {
	if math.is_nan(r) || math.is_inf(r, 0) || r < 0 do return 0
	return r
}

@(private = "file")
rejection_entries_clone :: proc(src: []Rejection_Entry, allocator: runtime.Allocator) -> [dynamic]Rejection_Entry {
	entries := make([dynamic]Rejection_Entry, 0, len(src), allocator)
	for e in src do append(&entries, rejection_entry_clone(e, allocator))
	return entries
}

@(private = "file")
rejection_cache_store_locked :: proc(file: Learning_Store_File, src: []Rejection_Entry) {
	sync.atomic_add(&rejection_cache.revision, 1)
	ca := learning_store_cache_reset(&rejection_cache.meta, file)
	rejection_cache.entries = rejection_entries_clone(src, ca)
	rejection_cache.meta.valid = true
}

@(private = "file")
forgotten_terms_load_locked :: proc(fpath: string, allocator := context.temp_allocator) -> (terms: []string, err: string) {
	ex, is_sym, mms, mmn, sz := file_stat_sig(fpath)
	if !is_sym &&
	   forgotten_cache.valid &&
	   forgotten_cache.path == fpath &&
	   forgotten_cache.exists == ex &&
	   forgotten_cache.mtime_sec == mms &&
	   forgotten_cache.mtime_nsec == mmn &&
	   forgotten_cache.size == sz {
		out := make([]string, len(forgotten_cache.terms), allocator)
		for t, i in forgotten_cache.terms do out[i] = strings.clone(t, allocator)
		return out, ""
	}

	raw, exists, rerr := memory_read_text_nofollow(fpath, context.temp_allocator)
	if rerr != "" {
		return nil, fmt.tprintf("cannot read FORGOTTEN.md (%s)", rerr)
	}

	if !forgotten_cache.arena_init {
		_ = virtual.arena_init_growing(&forgotten_cache.arena)
		forgotten_cache.arena_init = true
	} else {
		virtual.arena_free_all(&forgotten_cache.arena)
	}
	ca := virtual.arena_allocator(&forgotten_cache.arena)
	forgotten_cache.path = strings.clone(fpath, ca)
	forgotten_cache.exists = ex
	forgotten_cache.mtime_sec = mms
	forgotten_cache.mtime_nsec = mmn
	forgotten_cache.size = sz
	forgotten_cache.terms = make([dynamic]string, 0, 16, ca)

	if exists && raw != "" {
		for line in strings.split_lines(raw, context.temp_allocator) {
			lt := strings.trim_space(line)
			if lt == "" || strings.has_prefix(lt, "#") do continue
			term := memory_forgotten_line_fingerprint(lt)
			if len(term) < 3 do continue
			append(&forgotten_cache.terms, strings.clone(term, ca))
		}
	}
	forgotten_cache.valid = true

	out := make([]string, len(forgotten_cache.terms), allocator)
	for t, i in forgotten_cache.terms do out[i] = strings.clone(t, allocator)
	return out, ""
}

// ---- path & ID helpers ----

rejection_store_path :: proc(allocator := context.temp_allocator) -> string {
	mdir := skills_metrics_dir(context.temp_allocator)
	if mdir == "" do return ""
	return fmt.aprintf("%s/rejected-proposals.json", mdir, allocator = allocator)
}

@(private = "file")
rejection_gen_id :: proc(allocator := context.temp_allocator) -> string {
	rnd: [4]u8
	crypto.rand_bytes(rnd[:])
	return fmt.aprintf("rej_%s", string(hex.encode(rnd[:], context.temp_allocator)), allocator = allocator)
}

@(private = "file")
rejection_clean_text :: proc(s: string, max_len: int, allocator := context.temp_allocator) -> string {
	one := strings.trim_space(one_line(s, context.temp_allocator))
	if one == "" do return ""
	red := redact_secrets(one)
	return strings.clone(cut_utf8(red, max_len), allocator)
}

// ---- persistence (0600, O_NOFOLLOW, atomic rename, jsonguard) ----

// With borrow_cached, entries are read-only and valid only until the next cache
// reset or unlock of rejection_mu, whichever comes first. A save resets the cache.
@(private = "file")
rejection_store_load_locked :: proc(allocator := context.temp_allocator, borrow_cached := false) -> (entries: [dynamic]Rejection_Entry, err: string) {
	path := rejection_store_path(context.temp_allocator)
	if path == "" do return entries, "metrics directory unavailable"

	file, is_sym := learning_store_stat(path)
	if !is_sym && rejection_cache.meta.valid && rejection_cache.meta.file == file {
		if borrow_cached do return rejection_cache.entries, ""
		return rejection_entries_clone(rejection_cache.entries[:], allocator), ""
	}

	entries = make([dynamic]Rejection_Entry, allocator)
	digest: [32]u8
	root, empty, rerr := learning_store_read(path, "rejected-proposals.json", REJECTION_STORE_MAX_BYTES, &digest)
	if rerr != "" do return entries, rerr
	if empty {
		rejection_cache.digest, rejection_cache.complete = digest, !file.exists
		rejection_cache_store_locked(file, entries[:])
		return entries, ""
	}
	arr, aok := root["entries"].(json.Array)
	if !aok do return entries, "rejected-proposals.json missing entries array"

	for item in arr {
		if len(entries) >= REJECTION_STORE_MAX_ENTRIES do break
		o, ok := item.(json.Object)
		if !ok do continue
		id, _ := o["id"].(json.String)
		sig, _ := o["signature"].(json.String)
		surf, _ := o["target_surface"].(json.String)
		if id == "" || sig == "" || surf == "" do continue
		skey, _ := o["scope_key"].(json.String)
		summary, _ := o["summary"].(json.String)
		reason, _ := o["reason"].(json.String)
		cts: i64 = 0
		#partial switch tv in o["created_ts"] {
		case json.Integer: cts = i64(tv)
		case json.Float:   cts = i64(tv)
		}
		ets: i64 = 0
		#partial switch tv in o["expires_ts"] {
		case json.Integer: ets = i64(tv)
		case json.Float:   ets = i64(tv)
		}
		brate: f64 = 0
		#partial switch tv in o["baseline_rate_at_suppress"] {
		case json.Integer: brate = f64(tv)
		case json.Float:   brate = f64(tv)
		}
		brate = rejection_clean_rate(brate)
		eff_ets := ets > 0 ? ets : 0
		if string(surf) == "case" && eff_ets <= 0 {
			base := cts > 0 ? cts : 0
			eff_ets = base + i64(REJECTION_CASE_MUTE_DEFAULT_DAYS) * 86400
		}
		append(&entries, Rejection_Entry{
			id                        = strings.clone(string(id), allocator),
			signature                 = strings.clone(string(sig), allocator),
			target_surface            = strings.clone(string(surf), allocator),
			scope_key                 = strings.clone(string(skey), allocator),
			summary                   = strings.clone(string(summary), allocator),
			reason                    = strings.clone(string(reason), allocator),
			created_ts                = cts,
			expires_ts                = eff_ets,
			baseline_rate_at_suppress = brate,
		})
	}
	rejection_cache.digest, rejection_cache.complete = digest, len(entries) == len(arr)
	rejection_cache_store_locked(file, entries[:])
	return entries, ""
}

@(private = "file")
rejection_store_save_locked :: proc(entries: []Rejection_Entry, now_override: i64 = 0) -> (ok: bool, err: string) {
	path := rejection_store_path(context.temp_allocator)
	if path == "" do return false, "metrics directory unavailable"
	dir := filepath.dir(path)
	real_dir, derr := memory_ensure_dir_nofollow(dir)
	if derr != "" do return false, derr

	// Prune already-expired Case mutes BEFORE trimming to REJECTION_STORE_MAX_ENTRIES so dead
	// Case mutes never evict valid user proposal rejections.
	now := now_override > 0 ? now_override : time.time_to_unix(time.now())
	kept := make([dynamic]Rejection_Entry, 0, len(entries), context.temp_allocator)
	for e in entries {
		if e.target_surface == "case" && rejection_entry_is_expired(e, now) {
			continue
		}
		append(&kept, e)
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"version":1,"entries":[`)
	start := len(kept) > REJECTION_STORE_MAX_ENTRIES ? len(kept) - REJECTION_STORE_MAX_ENTRIES : 0
	for i in start ..< len(kept) {
		if i > start do strings.write_byte(&b, ',')
		e := kept[i]
		strings.write_string(&b, `{"id":`); json_quote(&b, e.id)
		strings.write_string(&b, `,"signature":`); json_quote(&b, e.signature)
		strings.write_string(&b, `,"target_surface":`); json_quote(&b, e.target_surface)
		strings.write_string(&b, `,"scope_key":`); json_quote(&b, e.scope_key)
		strings.write_string(&b, `,"summary":`); json_quote(&b, e.summary)
		strings.write_string(&b, `,"reason":`); json_quote(&b, e.reason)
		fmt.sbprintf(&b, `,"created_ts":%d`, e.created_ts)
		if e.expires_ts > 0 {
			fmt.sbprintf(&b, `,"expires_ts":%d`, e.expires_ts)
		}
		brate := rejection_clean_rate(e.baseline_rate_at_suppress)
		if brate > 0 {
			fmt.sbprintf(&b, `,"baseline_rate_at_suppress":%.6f`, brate)
		}
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, "]}\n")
	wok, werr := learning_store_write(&rejection_cache.meta, real_dir, path, strings.to_string(b))
	if wok {
		file, _ := learning_store_stat(path)
		rejection_cache.digest, rejection_cache.complete = learning_store_digest(strings.to_string(b)), true
		rejection_cache_store_locked(file, kept[start:])
	}
	return wok, werr
}

// ---- core enforcement API ----

// Returns (true, "") if (signature, target_surface, scope_key) is blocked by an active rejection entry
// (also matching a global rejection with scope_key == "" for the same signature + target_surface).
// Returns (false, err) on storage/parse error so callers can fail closed.
rejection_is_blocked :: proc(signature, target_surface, scope_key: string) -> (blocked: bool, err: string) {
	if signature == "" || target_surface == "" do return false, ""
	sync.lock(&rejection_mu)
	defer sync.unlock(&rejection_mu)

	entries, lerr := rejection_store_load_locked(context.temp_allocator)
	if lerr != "" do return false, lerr
	now := time.time_to_unix(time.now())
	for e in entries {
		if rejection_entry_is_expired(e, now) do continue
		if e.signature == signature && e.target_surface == target_surface {
			if e.scope_key == scope_key || e.scope_key == "" {
				return true, ""
			}
		}
	}
	return false, ""
}

// Summaries of active (unexpired) proposal rejections, newest first, at most max_n (0 = all).
// Case mutes are excluded. Read-only; used by the Investigator for Odin-side dedup and as
// fenced negative-taste context.
@(private = "package")
rejection_recent_summaries :: proc(max_n: int, allocator := context.temp_allocator) -> (out: [dynamic]string, err: string) {
	out = make([dynamic]string, 0, max_n > 0 ? max_n : 16, allocator)
	sync.lock(&rejection_mu)
	entries, lerr := rejection_store_load_locked(context.temp_allocator)
	sync.unlock(&rejection_mu)
	if lerr != "" do return out, lerr
	now := time.time_to_unix(time.now())
	for i := len(entries) - 1; i >= 0; i -= 1 {
		e := entries[i]
		if e.target_surface == "case" || rejection_entry_is_expired(e, now) || strings.trim_space(e.summary) == "" do continue
		append(&out, strings.clone(e.summary, allocator))
		if max_n > 0 && len(out) >= max_n do break
	}
	return out, ""
}

// Extracts polarity (-1 negative, +1 positive, 0 neutral) and meaningful non-stopword body tokens.
// Directive prefixes are stripped via rule_extract_directive; negation keywords in neutral lines
// (e.g. "banned", "forbidden", "prohibited") also yield negative polarity so contradictions never
// match or consolidate with positive/neutral statements.
@(private = "package")
review_extract_polarity_and_tokens :: proc(text: string, allocator := context.temp_allocator) -> (pol: int, body_tokens: []string) {
	norm := rule_normalize_line(text, context.temp_allocator)
	if norm == "" do return 0, nil
	p, body := rule_extract_directive(norm, allocator)
	if p != 0 {
		return p, body
	}
	toks := rule_tokenize(norm, drop_stop = true, allocator = context.temp_allocator)
	if len(toks) == 0 do return 0, nil
	has_neg := false
	for tok in toks {
		switch tok {
		case "never", "avoid", "forbid", "forbidden", "banned", "prohibited", "disallow", "disallowed", "dont", "don't":
			has_neg = true
		}
	}
	out := make([dynamic]string, 0, len(toks), allocator)
	for tok in toks {
		if has_neg {
			switch tok {
			case "never", "avoid", "forbid", "forbidden", "banned", "prohibited", "disallow", "disallowed", "dont", "don't":
				continue
			}
		}
		append(&out, strings.clone(tok, allocator))
	}
	return has_neg ? -1 : 0, out[:]
}

// Splits "<slug>/<op>: <patch_text>" for "skill_patch" rejection entries so fuzzy Jaccard
// matching only compares patches targeting the SAME skill slug and op.
@(private = "file")
rejection_split_skill_patch_scope :: proc(s: string) -> (scope_prefix, body: string, ok: bool) {
	colon := strings.index(s, ": ")
	if colon <= 0 do return "", "", false
	prefix := strings.trim_space(s[:colon])
	if strings.index_byte(prefix, '/') <= 0 do return "", "", false
	return strings.to_lower(prefix, context.temp_allocator), strings.trim_space(s[colon + 2:]), true
}

// Scope-insensitive dismissal gate for end-of-session review proposals:
// 1) Matches entries in rejected-proposals.json with the same target_surface by exact signature (ignoring scope_key).
// 2) Matches same-surface rejected-proposals.json summaries with identical polarity, shared >= 3, and Jaccard >= 0.50
//    (for target_surface == "skill_patch", fuzzy matching is strictly scoped to the same <slug>/<op> prefix).
// 3) For target_surface == "memory", matches FORGOTTEN.md entries by exact fingerprint or identical polarity with
//    shared >= 3 and Jaccard >= 0.50.
// Returns (false, "", err) on storage/read error so callers fail closed.
rejection_is_blocked_any_scope :: proc(signature, target_surface, candidate_text: string) -> (blocked: bool, reason: string, err: string) {
	if target_surface == "" do return false, "", ""
	is_skill_patch := target_surface == "skill_patch"
	cand_patch_scope := ""
	cand_fuzzy_text := candidate_text
	cand_has_patch_scope := false
	if is_skill_patch {
		cand_patch_scope, cand_fuzzy_text, cand_has_patch_scope = rejection_split_skill_patch_scope(candidate_text)
	}
	cand_pol, cand_tokens := review_extract_polarity_and_tokens(cand_fuzzy_text, context.temp_allocator)

	sync.lock(&rejection_mu)
	entries, lerr := rejection_store_load_locked(context.temp_allocator)
	sync.unlock(&rejection_mu)
	if lerr != "" do return false, "", lerr

	now := time.time_to_unix(time.now())
	for e in entries {
		if rejection_entry_is_expired(e, now) do continue
		if e.target_surface != target_surface do continue
		if signature != "" && e.signature == signature {
			return true, "suppressed by user rejection store (exact signature)", ""
		}
		// Never run proposal fuzzy matching on Case mutes (target_surface == "case").
		if target_surface == "case" do continue
		if len(cand_tokens) >= 3 && e.summary != "" {
			rej_fuzzy_text := e.summary
			if is_skill_patch {
				if !cand_has_patch_scope do continue
				rej_scope, rej_body, rej_ok := rejection_split_skill_patch_scope(e.summary)
				if !rej_ok || rej_scope != cand_patch_scope do continue
				rej_fuzzy_text = rej_body
			}
			rej_pol, rej_tokens := review_extract_polarity_and_tokens(rej_fuzzy_text, context.temp_allocator)
			if cand_pol != rej_pol do continue
			shared, jacc := rule_token_overlap(cand_tokens, rej_tokens)
			if shared >= 3 && jacc >= 0.50 {
				return true, "suppressed by user rejection store (similar dismissed proposal)", ""
			}
		}
	}

	// Check FORGOTTEN.md for memory proposals only (fail closed on unreadable/symlinked file).
	if target_surface == "memory" {
		if mem_dir := memory_store_dir(); mem_dir != "" && strings.trim_space(candidate_text) != "" {
			fpath := fmt.tprintf("%s/FORGOTTEN.md", mem_dir)
			sync.lock(&rejection_mu)
			terms, ferr := forgotten_terms_load_locked(fpath, context.temp_allocator)
			sync.unlock(&rejection_mu)
			if ferr != "" {
				return false, "", ferr
			}
			if len(terms) > 0 {
				cand_clean := strings.to_lower(memory_clean_single_line(candidate_text), context.temp_allocator)
				for term in terms {
					if cand_clean == term {
						return true, fmt.tprintf("suppressed by FORGOTTEN.md (%s)", term), ""
					}
					if len(cand_tokens) >= 3 {
						term_pol, term_tokens := review_extract_polarity_and_tokens(term, context.temp_allocator)
						if cand_pol != term_pol do continue
						shared, jacc := rule_token_overlap(cand_tokens, term_tokens)
						if shared >= 3 && jacc >= 0.50 {
							return true, fmt.tprintf("suppressed by FORGOTTEN.md (%s)", term), ""
						}
					}
				}
			}
		}
	}

	return false, "", ""
}

// Records a rejected proposal pattern (deduplicating by signature + target_surface + scope_key,
// bounded to REJECTION_STORE_MAX_ENTRIES by evicting oldest entries).
rejection_record :: proc(signature, target_surface, scope_key, summary, reason: string, allocator := context.temp_allocator) -> (entry: Rejection_Entry, ok: bool, err: string) {
	if signature == "" || target_surface == "" {
		return {}, false, "signature and target_surface are required"
	}
	sync.lock(&rejection_mu)
	defer sync.unlock(&rejection_mu)

	entries, lerr := rejection_store_load_locked(context.temp_allocator)
	if lerr != "" do return {}, false, lerr

	now := time.time_to_unix(time.now())
	clean_summary := rejection_clean_text(summary, REJECTION_SUMMARY_MAX, context.temp_allocator)
	clean_reason := rejection_clean_text(reason, REJECTION_REASON_MAX, context.temp_allocator)

	// Update in place if this exact (signature, target_surface, scope_key) is already recorded.
	for &e in entries {
		if e.signature == signature && e.target_surface == target_surface && e.scope_key == scope_key {
			if clean_summary != "" do e.summary = clean_summary
			if clean_reason != "" do e.reason = clean_reason
			e.created_ts = now
			if wok, werr := rejection_store_save_locked(entries[:]); !wok {
				return {}, false, werr
			}
			return Rejection_Entry{
				id             = strings.clone(e.id, allocator),
				signature      = strings.clone(e.signature, allocator),
				target_surface = strings.clone(e.target_surface, allocator),
				scope_key      = strings.clone(e.scope_key, allocator),
				summary        = strings.clone(e.summary, allocator),
				reason         = strings.clone(e.reason, allocator),
				created_ts     = e.created_ts,
			}, true, ""
		}
	}

	ne := Rejection_Entry{
		id             = rejection_gen_id(context.temp_allocator),
		signature      = signature,
		target_surface = target_surface,
		scope_key      = scope_key,
		summary        = clean_summary,
		reason         = clean_reason,
		created_ts     = now,
	}
	append(&entries, ne)
	if wok, werr := rejection_store_save_locked(entries[:]); !wok {
		return {}, false, werr
	}
	return Rejection_Entry{
		id             = strings.clone(ne.id, allocator),
		signature      = strings.clone(ne.signature, allocator),
		target_surface = strings.clone(ne.target_surface, allocator),
		scope_key      = strings.clone(ne.scope_key, allocator),
		summary        = strings.clone(ne.summary, allocator),
		reason         = strings.clone(ne.reason, allocator),
		created_ts     = ne.created_ts,
	}, true, ""
}

// ---- Case mutes (target_surface == "case", expiry & 2x-spike auto-lift) ----

// Records or updates a Case mute in rejected-proposals.json (target_surface = "case").
// Strictly refuses severity_tier == 1 (Harness / MCP Breakage cannot be muted).
rejection_mute_case :: proc(
	case_id, summary, reason: string,
	severity_tier: int,
	baseline_rate: f64,
	duration_days := REJECTION_CASE_MUTE_DEFAULT_DAYS,
	now_override: i64 = 0,
	allocator := context.temp_allocator,
) -> (entry: Rejection_Entry, ok: bool, err: string) {
	cid := strings.trim_space(case_id)
	if cid == "" {
		return {}, false, "case_id is required"
	}
	if severity_tier == 1 {
		return {}, false, "Harness / MCP Breakage (severity tier 1) cases cannot be muted"
	}
	days := duration_days
	if days <= 0 do days = REJECTION_CASE_MUTE_DEFAULT_DAYS
	if days > REJECTION_CASE_MUTE_MAX_DAYS do days = REJECTION_CASE_MUTE_MAX_DAYS

	now := now_override > 0 ? now_override : time.time_to_unix(time.now())
	expires := now + i64(days) * 86400
	brate := rejection_clean_rate(baseline_rate)

	sync.lock(&rejection_mu)
	defer sync.unlock(&rejection_mu)

	entries, lerr := rejection_store_load_locked(context.temp_allocator)
	if lerr != "" do return {}, false, lerr

	clean_summary := rejection_clean_text(summary, REJECTION_SUMMARY_MAX, context.temp_allocator)
	clean_reason := rejection_clean_text(reason, REJECTION_REASON_MAX, context.temp_allocator)

	for &e in entries {
		if e.target_surface == "case" && e.signature == cid {
			if clean_summary != "" do e.summary = clean_summary
			e.reason = clean_reason
			e.created_ts = now
			e.expires_ts = expires
			e.baseline_rate_at_suppress = brate
			if wok, werr := rejection_store_save_locked(entries[:], now); !wok {
				return {}, false, werr
			}
			return rejection_entry_clone(e, allocator), true, ""
		}
	}

	ne := Rejection_Entry{
		id                        = rejection_gen_id(context.temp_allocator),
		signature                 = cid,
		target_surface            = "case",
		scope_key                 = "",
		summary                   = clean_summary,
		reason                    = clean_reason,
		created_ts                = now,
		expires_ts                = expires,
		baseline_rate_at_suppress = brate,
	}
	append(&entries, ne)
	if wok, werr := rejection_store_save_locked(entries[:], now); !wok {
		return {}, false, werr
	}
	return rejection_entry_clone(ne, allocator), true, ""
}

// A scoped run never lifts a mute or adopts a new rejection revision.
@(private = "package")
rejection_fix_revision :: proc(c: Atlas_Case) -> u64 {
	sync.guard(&rejection_mu)
	entries, err := rejection_store_load_locked(borrow_cached = true)
	if err != "" || !rejection_cache.complete || !learning_store_matches(rejection_cache.meta.file.path, rejection_cache.digest) do return 0
	idx, lift := rejection_case_match(entries[:], c.case_id, c.current_rate, time.time_to_unix(time.now()), c.severity_tier)
	if idx >= 0 && lift == "" do return 0
	return sync.atomic_load(&rejection_cache.revision)
}

@(private = "package")
rejection_fix_current :: proc(revision: u64) -> bool {
	return revision != 0 && revision == sync.atomic_load(&rejection_cache.revision)
}

// One owned snapshot for the private list, not a separate store read per row.
@(private = "package")
rejection_case_snapshot :: proc() -> ([dynamic]Rejection_Entry, string) {
	sync.guard(&rejection_mu)
	return rejection_store_load_locked()
}

// First matching entry, and the lift that would apply without changing it.
@(private = "package")
rejection_case_match :: proc(entries: []Rejection_Entry, cid: string, current_rate: f64, now: i64, severity_tier: int) -> (idx: int, reason: string) {
	idx = -1
	for e, i in entries {
		if e.target_surface == "case" && e.signature == cid {
			idx = i
			break
		}
	}
	if idx < 0 do return

	e := entries[idx]
	if severity_tier == 1 {
		reason = "tier1_escalation"
	} else if rejection_entry_is_expired(e, now) {
		reason = "expired"
	} else if !math.is_nan(current_rate) && !math.is_inf(current_rate, 0) && current_rate >= 0 {
		brate := rejection_clean_rate(e.baseline_rate_at_suppress)
		if (brate > 0 && current_rate >= brate * 2.0) || (brate <= 0 && current_rate >= 2.0) {
			reason = "rate_spike_2x"
		}
	}
	return
}

// Checks whether a Case is actively muted in rejected-proposals.json.
// Automatically lifts and removes the mute entry (unless read_only == true) on:
// - tier 1 escalation (severity_tier == 1: Harness / MCP Breakage can never remain muted),
// - expiry (now >= effective expires_ts), OR
// - a >= 2x rate spike (baseline > 0 && current >= baseline*2.0, or baseline <= 0 && current >= 2.0).
rejection_case_is_muted :: proc(
	case_id: string,
	current_rate: f64,
	now_override: i64 = 0,
	allocator := context.temp_allocator,
	severity_tier: int = 0,
	read_only := false,
) -> (muted: bool, auto_lifted: bool, lift_reason: string, entry: Rejection_Entry, err: string) {
	cid := strings.trim_space(case_id)
	if cid == "" do return false, false, "", {}, ""
	now := now_override > 0 ? now_override : time.time_to_unix(time.now())

	sync.lock(&rejection_mu)
	defer sync.unlock(&rejection_mu)

	entries, lerr := rejection_store_load_locked(borrow_cached = true)
	if lerr != "" do return false, false, "", {}, lerr

	idx, reason := rejection_case_match(entries[:], cid, current_rate, now, severity_tier)
	if idx < 0 do return false, false, "", {}, ""
	e := entries[idx]

	if reason != "" {
		cloned := rejection_entry_clone(e, allocator)
		if read_only {
			return false, false, reason, cloned, ""
		}
		// The store can be borrowed. Own both the edit and its strings before saving.
		owned := rejection_entries_clone(entries[:], context.temp_allocator)
		ordered_remove(&owned, idx)
		if wok, werr := rejection_store_save_locked(owned[:], now); !wok {
			return false, false, "", {}, werr
		}
		return false, true, reason, cloned, ""
	}

	return true, false, "", rejection_entry_clone(e, allocator), ""
}

// Auto-lifts a muted Case in rejected-proposals.json if its current rate spiked >= 2x
// (or if it expired or escalated to Tier 1). Used during detector -> Case sync.
rejection_case_auto_lift_if_spiked :: proc(
	case_id: string,
	current_rate: f64,
	now_override: i64 = 0,
	severity_tier: int = 0,
) -> (auto_lifted: bool, lift_reason: string, err: string) {
	_, lifted, reason, _, rerr := rejection_case_is_muted(
		case_id,
		current_rate,
		now_override,
		context.temp_allocator,
		severity_tier = severity_tier,
		read_only = false,
	)
	return lifted, reason, rerr
}

// Removes an active Case mute from rejected-proposals.json.
rejection_unmute_case :: proc(case_id: string) -> (removed: bool, err: string) {
	cid := strings.trim_space(case_id)
	if cid == "" do return false, "case_id is required"

	sync.lock(&rejection_mu)
	defer sync.unlock(&rejection_mu)

	entries, lerr := rejection_store_load_locked(context.temp_allocator)
	if lerr != "" do return false, lerr

	found := false
	for i := len(entries) - 1; i >= 0; i -= 1 {
		if entries[i].target_surface == "case" && entries[i].signature == cid {
			ordered_remove(&entries, i)
			found = true
		}
	}
	if !found do return false, ""
	if wok, werr := rejection_store_save_locked(entries[:]); !wok {
		return false, werr
	}
	return true, ""
}

// Lists active (non-expired) Case mutes from rejected-proposals.json.
rejection_list_muted_cases :: proc(now_override: i64 = 0, allocator := context.temp_allocator) -> (out: [dynamic]Rejection_Entry, err: string) {
	out = make([dynamic]Rejection_Entry, allocator)
	now := now_override > 0 ? now_override : time.time_to_unix(time.now())

	sync.lock(&rejection_mu)
	entries, lerr := rejection_store_load_locked(context.temp_allocator)
	sync.unlock(&rejection_mu)
	if lerr != "" do return out, lerr

	for e in entries {
		if e.target_surface != "case" do continue
		if rejection_entry_is_expired(e, now) do continue
		append(&out, rejection_entry_clone(e, allocator))
	}
	return out, ""
}

// ---- command handlers ----

rejection_list_apply :: proc(c: Rejection_List, caller: Caller) -> (Result, bool) {
	sync.lock(&rejection_mu)
	entries, lerr := rejection_store_load_locked(context.temp_allocator)
	sync.unlock(&rejection_mu)
	if lerr != "" do return fail(lerr), false

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"count":%d,"entries":[`, len(entries))
	// Newest first.
	written := 0
	#reverse for e in entries {
		if written > 0 do strings.write_byte(&b, ',')
		written += 1
		strings.write_string(&b, `{"id":`); json_quote(&b, e.id)
		strings.write_string(&b, `,"signature":`); json_quote(&b, e.signature)
		strings.write_string(&b, `,"target_surface":`); json_quote(&b, e.target_surface)
		strings.write_string(&b, `,"scope_key":`); json_quote(&b, e.scope_key)
		strings.write_string(&b, `,"summary":`); json_quote(&b, e.summary)
		strings.write_string(&b, `,"reason":`); json_quote(&b, e.reason)
		fmt.sbprintf(&b, `,"created_ts":%d`, e.created_ts)
		if e.expires_ts > 0 {
			fmt.sbprintf(&b, `,"expires_ts":%d`, e.expires_ts)
		}
		brate := rejection_clean_rate(e.baseline_rate_at_suppress)
		if brate > 0 {
			fmt.sbprintf(&b, `,"baseline_rate_at_suppress":%.6f`, brate)
		}
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, `]}`)
	return {ok = true, data = strings.to_string(b)}, false
}

rejection_restore_apply :: proc(c: Rejection_Restore, caller: Caller) -> (Result, bool) {
	if !memory_is_local_user(caller) {
		return fail("rejection_restore requires the local user"), false
	}
	id := strings.trim_space(c.id)
	if id == "" do return fail("id is required"), false

	sync.lock(&rejection_mu)
	defer sync.unlock(&rejection_mu)

	entries, lerr := rejection_store_load_locked(context.temp_allocator)
	if lerr != "" do return fail(lerr), false

	idx := -1
	for e, i in entries {
		if e.id == id {
			idx = i
			break
		}
	}
	if idx < 0 do return fail("rejection id not found"), false

	removed := entries[idx]
	ordered_remove(&entries, idx)
	if wok, werr := rejection_store_save_locked(entries[:]); !wok {
		return fail(werr), false
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"restored":true,"id":`); json_quote(&b, removed.id)
	strings.write_string(&b, `,"signature":`); json_quote(&b, removed.signature)
	strings.write_string(&b, `,"target_surface":`); json_quote(&b, removed.target_surface)
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, false
}

// ---- shared directive & token-overlap helpers ----

@(private = "file")
rule_is_stop_word :: proc(w: string) -> bool {
	switch w {
	case "a", "an", "the", "to", "in", "on", "of", "for", "with", "and", "or", "by", "at", "be", "is", "are", "it", "this", "that", "as", "from", "into", "when", "if", "all", "any":
		return true
	}
	return false
}

@(private = "package")
rule_tokenize :: proc(s: string, drop_stop: bool, allocator := context.temp_allocator) -> []string {
	out := make([dynamic]string, allocator)
	b := strings.builder_make(context.temp_allocator)
	flush :: proc(b: ^strings.Builder, out: ^[dynamic]string, drop_stop: bool, allocator: runtime.Allocator) {
		if strings.builder_len(b^) == 0 do return
		tok := strings.to_string(b^)
		if len(tok) >= 2 && (!drop_stop || !rule_is_stop_word(tok)) {
			dup := false
			for e in out^ do if e == tok { dup = true; break }
			if !dup do append(out, strings.clone(tok, allocator))
		}
		strings.builder_reset(b)
	}
	for i in 0 ..< len(s) {
		c := s[i]
		if (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '_' || c == '-' {
			strings.write_byte(&b, c)
		} else if c >= 'A' && c <= 'Z' {
			strings.write_byte(&b, c + 32)
		} else {
			flush(&b, &out, drop_stop, allocator)
		}
	}
	flush(&b, &out, drop_stop, allocator)
	return out[:]
}

@(private = "file")
rule_strip_bullet_prefix :: proc(s: string) -> string {
	t := strings.trim_space(s)
	if strings.has_prefix(t, "- ") || strings.has_prefix(t, "* ") || strings.has_prefix(t, "+ ") {
		return strings.trim_space(t[2:])
	}
	i := 0
	for i < len(t) && t[i] >= '0' && t[i] <= '9' do i += 1
	if i > 0 && i + 1 < len(t) && (t[i] == '.' || t[i] == ')') && t[i + 1] == ' ' {
		return strings.trim_space(t[i + 2:])
	}
	return t
}

@(private = "package")
rule_normalize_line :: proc(s: string, allocator := context.temp_allocator) -> string {
	stripped := rule_strip_bullet_prefix(s)
	b := strings.builder_make(allocator)
	prev_space := true
	for i in 0 ..< len(stripped) {
		c := stripped[i]
		if c >= 'A' && c <= 'Z' do c += 32
		if c == ' ' || c == '\t' || c == '\r' || c == '\n' {
			if !prev_space {
				strings.write_byte(&b, ' ')
				prev_space = true
			}
		} else if c != '`' && c != '*' && c != '_' {
			strings.write_byte(&b, c)
			prev_space = false
		}
	}
	return strings.trim_right(strings.to_string(b), " .;:!")
}

@(private = "package")
rule_extract_directive :: proc(norm: string, allocator := context.temp_allocator) -> (pol: int, body_tokens: []string) {
	neg_prefixes := [?]string{"never ", "do not ", "don't ", "avoid ", "forbid ", "must not ", "never use ", "do not use ", "don't use "}
	pos_prefixes := [?]string{"always ", "must ", "always use ", "prefer ", "require ", "use "}

	for p in neg_prefixes {
		if strings.has_prefix(norm, p) {
			rest := strings.trim_space(norm[len(p):])
			if strings.has_prefix(rest, "use ") do rest = strings.trim_space(rest[4:])
			return -1, rule_tokenize(rest, drop_stop = true, allocator = allocator)
		}
	}
	for p in pos_prefixes {
		if strings.has_prefix(norm, p) {
			rest := strings.trim_space(norm[len(p):])
			if strings.has_prefix(rest, "use ") do rest = strings.trim_space(rest[4:])
			return 1, rule_tokenize(rest, drop_stop = true, allocator = allocator)
		}
	}
	return 0, nil
}

@(private = "package")
rule_token_overlap :: proc(a, b: []string) -> (shared: int, jaccard: f64) {
	if len(a) == 0 || len(b) == 0 do return 0, 0
	for ta in a {
		for tb in b {
			if ta == tb {
				shared += 1
				break
			}
		}
	}
	union_sz := len(a) + len(b) - shared
	if union_sz > 0 do jaccard = f64(shared) / f64(union_sz)
	return shared, jaccard
}
