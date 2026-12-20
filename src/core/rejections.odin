package core

// Code-enforced rejected proposal store.
//
// Persistent bounded store at <data_dir>/metrics/rejected-proposals.json
// (0600, O_NOFOLLOW, atomic rename, jsonguard, max 500 entries).
//

import "base:runtime"
import "core:crypto"
import "core:encoding/hex"
import "core:encoding/json"
import "core:fmt"
import "core:path/filepath"
import "core:strings"
import "core:sync"
import "core:time"

// ---- commands ----

Rejection_List :: struct {}

Rejection_Restore :: struct {
	id:      string,
	confirm: string `cmd:"omit,red=token"`,
}

// ---- constants & types ----

REJECTION_STORE_MAX_ENTRIES :: 500
REJECTION_STORE_MAX_BYTES :: 1024 * 1024
REJECTION_SUMMARY_MAX :: 240
REJECTION_REASON_MAX :: 240

Rejection_Entry :: struct {
	id:                        string,
	signature:                 string,
	target_surface:            string,
	scope_key:                 string,
	summary:                   string,
	reason:                    string,
	created_ts:                i64,
	retired_json:              string, // retain old records when a customization is dismissed
}

@(private = "file")
Rejection_Store_Cache :: struct {
	meta:    Proposal_Store_Cache,
	entries: [dynamic]Rejection_Entry,
}

@(private = "file")
rejection_mu: sync.Mutex
@(private = "file")
rejection_cache: Rejection_Store_Cache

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
		retired_json = strings.clone(e.retired_json, a),
	}
}

@(private = "file")
rejection_entries_clone :: proc(src: []Rejection_Entry, allocator: runtime.Allocator) -> [dynamic]Rejection_Entry {
	entries := make([dynamic]Rejection_Entry, 0, len(src), allocator)
	for e in src do append(&entries, rejection_entry_clone(e, allocator))
	return entries
}

@(private = "file")
rejection_cache_store_locked :: proc(file: Proposal_Store_File, src: []Rejection_Entry) {
	ca := proposal_store_cache_reset(&rejection_cache.meta, file)
	rejection_cache.entries = rejection_entries_clone(src, ca)
	rejection_cache.meta.valid = fsnap_misses() == 0 // a gather's miss is never kept (fsnap.odin)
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

@(private = "file")
rejection_store_load_locked :: proc(allocator := context.temp_allocator) -> (entries: [dynamic]Rejection_Entry, err: string) {
	path := rejection_store_path(context.temp_allocator)
	if path == "" do return entries, "metrics directory unavailable"

	file, is_sym := proposal_store_stat(path)
	if !is_sym && rejection_cache.meta.valid && rejection_cache.meta.file == file {
		return rejection_entries_clone(rejection_cache.entries[:], allocator), ""
	}

	entries = make([dynamic]Rejection_Entry, allocator)
	root, empty, rerr := proposal_store_read(path, "rejected-proposals.json", REJECTION_STORE_MAX_BYTES)
	if rerr != "" do return entries, rerr
	if empty {
		rejection_cache_store_locked(file, entries[:])
		return entries, ""
	}
	arr, aok := root["entries"].(json.Array)
	if !aok do return entries, "rejected-proposals.json missing entries array"

	if len(arr) > REJECTION_STORE_MAX_ENTRIES do return entries, "dismissal history exceeds max entries"
	for item in arr {
		o, ok := item.(json.Object)
		if !ok do continue
		id, _ := o["id"].(json.String)
		sig, _ := o["signature"].(json.String)
		surf, _ := o["target_surface"].(json.String)
		if surf == "case" {
			expires := i64(o["expires_ts"].(json.Float) or_else 0)
			if expires <= 0 do expires = i64(o["created_ts"].(json.Float) or_else 0) + 30 * 86400
			if expires <= time.time_to_unix(time.now()) do continue
		}
		if surf != "customization" {
			raw, merr := json.marshal(item, {}, context.temp_allocator)
			if merr != nil do return entries, "cannot preserve retired dismissal"
			append(&entries, Rejection_Entry{retired_json = strings.clone(string(raw), allocator)})
			continue
		}
		if id == "" || sig == "" || surf == "" do continue
		skey, _ := o["scope_key"].(json.String)
		summary, _ := o["summary"].(json.String)
		reason, _ := o["reason"].(json.String)
		cts: i64 = 0
		#partial switch tv in o["created_ts"] {
		case json.Integer: cts = i64(tv)
		case json.Float:   cts = i64(tv)
		}
		append(&entries, Rejection_Entry{
			id                        = strings.clone(string(id), allocator),
			signature                 = strings.clone(string(sig), allocator),
			target_surface            = strings.clone(string(surf), allocator),
			scope_key                 = strings.clone(string(skey), allocator),
			summary                   = strings.clone(string(summary), allocator),
			reason                    = strings.clone(string(reason), allocator),
			created_ts                = cts,
		})
	}
	rejection_cache_store_locked(file, entries[:])
	return entries, ""
}

@(private = "file")
rejection_store_save_locked :: proc(entries: []Rejection_Entry) -> (ok: bool, err: string) {
	path := rejection_store_path(context.temp_allocator)
	if path == "" do return false, "metrics directory unavailable"
	dir := filepath.dir(path)
	real_dir, derr := memory_ensure_dir_nofollow(dir)
	if derr != "" do return false, derr

	rows := make([]string, len(entries), context.temp_allocator)
	for e, i in entries {
		if e.retired_json != "" {
			rows[i] = e.retired_json
			continue
		}
		b := strings.builder_make(context.temp_allocator)
		strings.write_string(&b, `{"id":`); json_quote(&b, e.id)
		strings.write_string(&b, `,"signature":`); json_quote(&b, e.signature)
		strings.write_string(&b, `,"target_surface":`); json_quote(&b, e.target_surface)
		strings.write_string(&b, `,"scope_key":`); json_quote(&b, e.scope_key)
		strings.write_string(&b, `,"summary":`); json_quote(&b, e.summary)
		strings.write_string(&b, `,"reason":`); json_quote(&b, e.reason)
		fmt.sbprintf(&b, `,"created_ts":%d`, e.created_ts)
		strings.write_byte(&b, '}')
		rows[i] = strings.to_string(b)
	}
	body, kept := proposal_store_fit(entries, rows, `{"version":1,"entries":[`, REJECTION_STORE_MAX_ENTRIES, REJECTION_STORE_MAX_BYTES)
	wok, werr := proposal_store_write(&rejection_cache.meta, real_dir, path, body)
	if wok {
		file, _ := proposal_store_stat(path)
		rejection_cache_store_locked(file, kept)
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
	for e in entries {
		if e.retired_json != "" do continue
		if e.signature == signature && e.target_surface == target_surface {
			if e.scope_key == scope_key || e.scope_key == "" {
				return true, ""
			}
		}
	}
	return false, ""
}

// Records a rejected proposal pattern (deduplicating by signature + target_surface + scope_key,
// bounded to REJECTION_STORE_MAX_ENTRIES).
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

// ---- command handlers ----

@(private = "package")
rejection_list_collect :: proc(allocator := context.temp_allocator) -> (out: Atlas_Wire_Rejection_List, err: string) {
	sync.lock(&rejection_mu)
	entries, lerr := rejection_store_load_locked(allocator)
	sync.unlock(&rejection_mu)
	if lerr != "" do return {}, lerr

	count := 0
	for e in entries do if e.target_surface == "customization" do count += 1
	out.count = count
	if count > 0 {
		list := make([]Atlas_Wire_Rejection, count, allocator)
		written := 0
		// Newest first.
		#reverse for e in entries {
			if e.target_surface != "customization" do continue
			list[written] = {
				id             = e.id,
				signature      = e.signature,
				target_surface = e.target_surface,
				scope_key      = e.scope_key,
				summary        = e.summary,
				reason         = e.reason,
				created_ts     = e.created_ts,
			}
			written += 1
		}
		out.entries = list
	}
	return out, ""
}

rejection_list_apply :: proc(c: Rejection_List, caller: Caller) -> (Result, bool) {
	out, lerr := rejection_list_collect(context.temp_allocator)
	if lerr != "" do return fail(lerr), false

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"count":%d,"entries":[`, out.count)
	for e, i in out.entries {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"id":`); json_quote(&b, e.id)
		strings.write_string(&b, `,"signature":`); json_quote(&b, e.signature)
		strings.write_string(&b, `,"target_surface":`); json_quote(&b, e.target_surface)
		strings.write_string(&b, `,"scope_key":`); json_quote(&b, e.scope_key)
		strings.write_string(&b, `,"summary":`); json_quote(&b, e.summary)
		strings.write_string(&b, `,"reason":`); json_quote(&b, e.reason)
		fmt.sbprintf(&b, `,"created_ts":%d`, e.created_ts)
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, `]}`)
	return {ok = true, data = strings.to_string(b)}, false
}

rejection_restore_apply :: proc(c: Rejection_Restore, caller: Caller) -> (Result, bool) {
	if !caller_is_local_user_or_control(caller) {
		return fail("rejection_restore requires the local user or control"), false
	}
	id := strings.trim_space(c.id)
	if id == "" do return fail("id is required"), false

	sync.lock(&rejection_mu)
	defer sync.unlock(&rejection_mu)

	entries, lerr := rejection_store_load_locked(context.temp_allocator)
	if lerr != "" do return fail(lerr), false

	idx := -1
	for e, i in entries {
		if e.id == id && e.target_surface == "customization" {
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
