package core

// Guards (loop v4 step 6): what to watch for in an agent's tool calls, as data (src/shellguard's
// match objects: literal words, numbers and globs, never a regex), what to do on a match (remind,
// block, or one vetted rewrite), and where (projects, harnesses, roles, models).
//
// - The store: <data_dir>/guards.json (0600, O_NOFOLLOW, atomic rename, jsonguard, at most 64),
//   written only by guard_set (the local user). Each write is a ledger entry `guard:<id>` with Undo.
// - The command_guard runtime policies are guards too, derived: each compiles into the snapshot
//   with its policy's id, a reminder with its vetted text (runtime_policies.odin stays their store
//   and Settings › Policies their editor until they move here). A shadow-mode one compiles as a
//   record the hook records with the core and never shows (shadow_until).
// - The snapshot: <data_dir>/guards/active.json (0600, atomic): the enabled guards, compiled, each
//   harness's message resolved, project scopes canonical. Agent processes get its path as
//   DECKHAND_GUARDS_FILE (socket_claude_env) and read it without the socket; it is rewritten after
//   every guard or policy write or restore, and at core start.

import "core:crypto/hash"
import "core:encoding/hex"
import "core:encoding/json"
import "core:fmt"
import "core:path/filepath"
import "core:strings"
import "core:sync"
import "core:time"
import "core:unicode/utf8"
import jg "../jsonguard"
import sg "../shellguard"

// ---- commands ----

Guard_List :: struct {}

Guard_Set :: struct {
	id:      string,
	status:  string `cmd:"omit"`, // draft (default) | enabled | paused | disabled
	action:  string `cmd:"omit"`, // remind (default) | block | rewrite
	match:   string `cmd:"codec=raw"`, // a shellguard match object (parse_guard_match)
	rewrite: string `cmd:"omit,codec=raw"`, // action rewrite: a shellguard rewrite object (parse_guard_rewrite)
	message: string `cmd:"codec=raw"`, // {"default": text, "pi"|"claude"|"codex"|"copilot"|"agy": text}
	scope:   string `cmd:"omit,codec=raw"`, // {"projects":[…],"harnesses":[…],"roles":[…],"models":[…]} ([] = all)
	limits:  string `cmd:"omit,codec=raw"`, // {"min_hits":N,"max_per_session":N}
	why:     string `cmd:"omit,red=bytes"`,
}

// ---- the record ----

GUARDS_MAX :: 64
GUARDS_MAX_BYTES :: 512 * 1024
GUARD_MESSAGE_MAX :: 600 // characters
GUARD_WHY_MAX :: 240
GUARD_LIMIT_MAX :: 10
GUARD_DEFAULT_MAX_PER_SESSION :: 3
GUARDS_SNAPSHOT_VERSION :: 1

// The message keys: default, then one per harness (a harness without its own gets default).
GUARD_MESSAGE_KEYS := [?]string{"default", "pi", "claude", "codex", "copilot", "agy"}
GUARD_HARNESSES := [?]string{"pi", "claude", "codex", "copilot", "agy"}

Guard_Record :: struct {
	id:               string,
	version:          int, // +1 on every change
	status:           string, // draft | enabled | paused | disabled
	action:           string, // remind | block | rewrite
	match:            sg.Guard_Match,
	rewrite:          Maybe(sg.Rewrite),
	messages:         [len(GUARD_MESSAGE_KEYS)]string, // by GUARD_MESSAGE_KEYS; "" = default's
	projects:         []string, // canonical repo roots ([] = all)
	harnesses:        []string,
	roles:            []string, // main | subagent
	models:           []string,
	min_hits:         int,
	max_per_session:  int,
	drafted_by:       string, // user | investigator | builtin | migrated
	approved_by:      string, // user (mac) | user (web); "" until first enabled
	approved_at:      i64,
	action_chosen_by: string, // who picked block or rewrite; "" for remind
	why:              string,
	created_ts:       i64,
	updated_ts:       i64,
}

@(private = "file")
guards_mu: sync.Mutex
@(private = "file")
guards_snapshot_mu: sync.Mutex

guards_path :: proc(allocator := context.temp_allocator) -> string {
	d := runtime_policies_data_dir(context.temp_allocator)
	if d == "" do return ""
	return fmt.aprintf("%s/guards.json", d, allocator = allocator)
}

guards_snapshot_path :: proc(allocator := context.temp_allocator) -> string {
	d := runtime_policies_data_dir(context.temp_allocator)
	if d == "" do return ""
	return fmt.aprintf("%s/guards/active.json", d, allocator = allocator)
}

// A session's project as a guard's scope compares it (scope_resolve_caller, then scope_matches):
// the canonical repo root of its folder; "" for a chat or none.
guards_project_root :: proc(s: ^Open_Session) -> string {
	if s == nil || s.home || s.cwd == "" do return ""
	return scope_canonical_repo_root(scope_canonical_project(s.cwd))
}

// ---- JSON ----

@(private = "file")
guard_write_strings :: proc(b: ^strings.Builder, list: []string) {
	strings.write_byte(b, '[')
	for s, i in list {
		if i > 0 do strings.write_byte(b, ',')
		json_quote(b, s)
	}
	strings.write_byte(b, ']')
}

@(private = "file")
guard_write_scope :: proc(b: ^strings.Builder, projects, harnesses, roles, models: []string) {
	strings.write_string(b, `{"projects":`)
	guard_write_strings(b, projects)
	strings.write_string(b, `,"harnesses":`)
	guard_write_strings(b, harnesses)
	strings.write_string(b, `,"roles":`)
	guard_write_strings(b, roles)
	strings.write_string(b, `,"models":`)
	guard_write_strings(b, models)
	strings.write_byte(b, '}')
}

// One record as the store, the ledger and guard_list keep it.
@(private = "file")
guard_write_json :: proc(b: ^strings.Builder, g: Guard_Record) {
	strings.write_string(b, `{"id":`)
	json_quote(b, g.id)
	fmt.sbprintf(b, `,"version":%d,"status":`, g.version)
	json_quote(b, g.status)
	strings.write_string(b, `,"action":`)
	json_quote(b, g.action)
	strings.write_string(b, `,"match":`)
	sg.write_guard_match(b, g.match)
	if r, ok := g.rewrite.?; ok {
		strings.write_string(b, `,"rewrite":`)
		sg.write_guard_rewrite(b, r)
	}
	strings.write_string(b, `,"message":{`)
	n := 0
	for k, i in GUARD_MESSAGE_KEYS {
		if g.messages[i] == "" do continue
		if n > 0 do strings.write_byte(b, ',')
		json_quote(b, k)
		strings.write_byte(b, ':')
		json_quote(b, g.messages[i])
		n += 1
	}
	strings.write_string(b, `},"scope":`)
	guard_write_scope(b, g.projects, g.harnesses, g.roles, g.models)
	fmt.sbprintf(b, `,"limits":{{"min_hits":%d,"max_per_session":%d}}`, g.min_hits, g.max_per_session)
	strings.write_string(b, `,"provenance":{"drafted_by":`)
	json_quote(b, g.drafted_by)
	strings.write_string(b, `,"approved_by":`)
	json_quote(b, g.approved_by)
	fmt.sbprintf(b, `,"approved_at":%d,"action_chosen_by":`, g.approved_at)
	json_quote(b, g.action_chosen_by)
	strings.write_string(b, `},"why":`)
	json_quote(b, g.why)
	fmt.sbprintf(b, `,"created_ts":%d,"updated_ts":%d}`, g.created_ts, g.updated_ts)
}

@(private = "file")
guard_message_ok :: proc(s: string) -> bool {
	if s == "" || !utf8.valid_string(s) || utf8.rune_count(s) > GUARD_MESSAGE_MAX do return false
	if strings.contains(s, "<<<MEMORY_DATA") do return false
	for c in transmute([]u8)s do if c < 0x20 || c == 0x7f do return false
	return true
}

@(private = "file")
guard_string_list :: proc(v: json.Value, max_n: int) -> (out: []string, ok: bool) {
	if v == nil do return nil, true
	arr, is_arr := v.(json.Array)
	if !is_arr || len(arr) > max_n do return nil, false
	list := make([dynamic]string, 0, len(arr), context.temp_allocator)
	for x in arr {
		s, is_str := x.(json.String)
		if !is_str || strings.trim_space(s) == "" || strings.contains_any(s, ",\r\n") do return nil, false
		append(&list, strings.trim_space(s))
	}
	return list[:], true
}

// The parts a guard_set sends and the store keeps, validated (temp). Each part is a JSON value;
// nil: absent.
@(private = "file")
guard_validate :: proc(
	id, status, action: string,
	match_v, rewrite_v, message_v, scope_v, limits_v: json.Value,
) -> (g: Guard_Record, err: string) {
	if !policy_id_valid(id) do return {}, "guard id must match [a-z0-9][a-z0-9_-]{0,63}"
	g.id = id
	g.status = status == "" ? "draft" : status
	switch g.status {
	case "draft", "enabled", "paused", "disabled":
	case: return {}, "status must be draft, enabled, paused or disabled"
	}
	g.action = action == "" ? "remind" : action
	switch g.action {
	case "remind", "block", "rewrite":
	case: return {}, "action must be remind, block or rewrite"
	}

	m, merr := sg.parse_guard_match(match_v, context.temp_allocator)
	if merr != "" do return {}, merr
	g.match = m

	if rewrite_v != nil {
		if g.action != "rewrite" do return {}, "a rewrite needs action rewrite"
		r, rerr := sg.parse_guard_rewrite(rewrite_v, context.temp_allocator)
		if rerr != "" do return {}, rerr
		if r.op == .Prepend_Env && m.tools - {.Shell, .Shell_Bg} != {} do return {}, "prepend_env rewrites only shell calls"
		g.rewrite = r
	} else if g.action == "rewrite" {
		return {}, "action rewrite needs a rewrite"
	}

	mo, is_obj := message_v.(json.Object)
	if !is_obj do return {}, "message must be an object with a default text"
	for k, v in mo {
		idx := -1
		for key, i in GUARD_MESSAGE_KEYS do if key == k do idx = i
		s, is_str := v.(json.String)
		if idx < 0 || !is_str || !guard_message_ok(s) do return {}, "message texts are default, pi, claude, codex, copilot or agy: 1 to 600 characters, no control characters"
		g.messages[idx] = s
	}
	if g.messages[0] == "" do return {}, "message needs a default text"

	if scope_v != nil {
		so, ok := scope_v.(json.Object)
		if !ok do return {}, "scope must be an object"
		for k in so {
			switch k {
			case "projects", "harnesses", "roles", "models":
			case: return {}, "scope has an unknown key"
			}
		}
		projects, pok := guard_string_list(so["projects"], 32)
		harnesses, hok := guard_string_list(so["harnesses"], 8)
		roles, rok := guard_string_list(so["roles"], 2)
		models, mok := guard_string_list(so["models"], 32)
		if !pok || !hok || !rok || !mok do return {}, "scope lists hold names without commas"
		for h in harnesses do if scope_normalize_harness(h) == "" do return {}, "scope.harnesses: pi, claude, codex, copilot or agy"
		for r in roles do if r != "main" && r != "subagent" do return {}, "scope.roles: main or subagent"
		sc, serr := scope_parse_csv_fields(strings.join(projects, ",", context.temp_allocator), strings.join(harnesses, ",", context.temp_allocator), strings.join(models, ",", context.temp_allocator), context.temp_allocator)
		if serr != "" || sc.invalid do return {}, serr != "" ? serr : "invalid guard scope"
		g.projects, g.harnesses, g.roles, g.models = sc.projects, sc.harnesses, roles, sc.models
	}

	g.min_hits, g.max_per_session = 1, GUARD_DEFAULT_MAX_PER_SESSION
	if limits_v != nil {
		lo, ok := limits_v.(json.Object)
		if !ok do return {}, "limits must be an object"
		for k, v in lo {
			n, is_num := guard_json_int(v)
			if !is_num || n < 1 || n > GUARD_LIMIT_MAX do return {}, "limits are min_hits and max_per_session, 1 to 10"
			switch k {
			case "min_hits": g.min_hits = n
			case "max_per_session": g.max_per_session = n
			case: return {}, "limits has an unknown key"
			}
		}
	}
	return g, ""
}

@(private = "file")
guard_json_int :: proc(v: json.Value) -> (int, bool) {
	#partial switch n in v {
	case json.Integer: return int(n), true
	case json.Float: if n == f64(int(n)) do return int(n), true
	}
	return 0, false
}

// A stored record (its own write's JSON): validated as guard_set validates, plus its bookkeeping.
@(private = "file")
guard_parse_obj :: proc(o: json.Object) -> (g: Guard_Record, ok: bool) {
	str :: proc(o: json.Object, k: string) -> string {
		s, _ := o[k].(json.String)
		return s
	}
	i64_of :: proc(o: json.Object, k: string) -> i64 {
		#partial switch n in o[k] {
		case json.Integer: return i64(n)
		case json.Float: return i64(n)
		}
		return 0
	}
	err: string
	g, err = guard_validate(str(o, "id"), str(o, "status"), str(o, "action"), o["match"], o["rewrite"], o["message"], o["scope"], o["limits"])
	if err != "" do return {}, false
	g.version = int(i64_of(o, "version"))
	pv, _ := o["provenance"].(json.Object)
	g.drafted_by = str(pv, "drafted_by")
	g.approved_by = str(pv, "approved_by")
	g.approved_at = i64_of(pv, "approved_at")
	g.action_chosen_by = str(pv, "action_chosen_by")
	g.why = str(o, "why")
	g.created_ts = i64_of(o, "created_ts")
	g.updated_ts = i64_of(o, "updated_ts")
	return g, true
}

// ---- the store ----

@(private = "file")
guards_load_locked :: proc(strict := false) -> (guards: [dynamic]Guard_Record, err: string) {
	guards = make([dynamic]Guard_Record, context.temp_allocator)
	path := guards_path()
	if path == "" do return guards, "data directory unavailable"
	raw, exists, rerr := memory_read_text_nofollow(path, context.temp_allocator)
	if rerr != "" do return guards, rerr
	if !exists || strings.trim_space(raw) == "" do return guards, ""
	if len(raw) > GUARDS_MAX_BYTES do return guards, "guards.json exceeds max size"
	v, perr := jg.parse_string(raw, .JSON, false, context.temp_allocator)
	if perr != nil do return guards, "guards.json is corrupt JSON"
	root, _ := v.(json.Object)
	arr, aok := root["guards"].(json.Array)
	if !aok do return guards, "guards.json missing guards array"
	if strict && len(arr) > GUARDS_MAX do return guards, "guards.json exceeds max guard count; refusing to overwrite"
	for item in arr {
		if len(guards) >= GUARDS_MAX do break
		o, _ := item.(json.Object)
		g, ok := guard_parse_obj(o)
		if !ok {
			if strict do return guards, "guards.json contains an invalid guard; refusing to overwrite"
			continue
		}
		append(&guards, g)
	}
	return guards, ""
}

@(private = "file")
guards_save_locked :: proc(guards: []Guard_Record) -> (ok: bool, err: string) {
	path := guards_path()
	if path == "" do return false, "data directory unavailable"
	real_dir, derr := memory_ensure_dir_nofollow(filepath.dir(path))
	if derr != "" do return false, derr
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"version":1,"guards":[`)
	for g, i in guards[:min(len(guards), GUARDS_MAX)] {
		if i > 0 do strings.write_byte(&b, ',')
		guard_write_json(&b, g)
	}
	strings.write_string(&b, "]}\n")
	return memory_write_atomic(real_dir, fmt.tprintf("%s/%s", real_dir, filepath.base(path)), strings.to_string(b))
}

// Whether a guard_set record has this id (policy_set refuses it for a command_guard policy).
guards_has_id :: proc(id: string) -> bool {
	sync.lock(&guards_mu)
	defer sync.unlock(&guards_mu)
	guards, _ := guards_load_locked()
	for g in guards do if g.id == id do return true
	return false
}

// ---- the ledger's hooks (guard:<id>, ledger.odin) ----

@(private = "package")
guard_current_snapshot_json :: proc(id: string, allocator := context.temp_allocator) -> (snap: string, err: string) {
	sync.lock(&guards_mu)
	defer sync.unlock(&guards_mu)
	guards, lerr := guards_load_locked()
	if lerr != "" do return "", lerr
	for g in guards {
		if g.id == id {
			b := strings.builder_make(allocator)
			guard_write_json(&b, g)
			return strings.to_string(b), ""
		}
	}
	return strings.clone(`{"absent":true}`, allocator), ""
}

// Restores only `id` in guards.json from its ledger snapshot, then the snapshot file.
@(private = "package")
guard_restore_snapshot :: proc(id, snap_json: string) -> (ok: bool, err: string) {
	if !policy_id_valid(id) do return false, "invalid guard id"
	v, perr := jg.parse_string(snap_json, .JSON, false, context.temp_allocator)
	if perr != nil do return false, "guard backup snapshot is corrupt JSON"
	o, is_obj := v.(json.Object)
	if !is_obj do return false, "guard backup snapshot must be a JSON object"
	absent := false
	if ab, aok := o["absent"].(json.Boolean); aok && bool(ab) do absent = true
	restored: Guard_Record
	if !absent {
		g, gok := guard_parse_obj(o)
		if !gok do return false, "guard backup snapshot is invalid"
		if g.id != id do return false, "guard backup snapshot id mismatch"
		restored = g
	}
	{
		sync.lock(&guards_mu)
		defer sync.unlock(&guards_mu)
		guards, lerr := guards_load_locked(strict = true)
		if lerr != "" do return false, lerr
		idx := -1
		for g, i in guards do if g.id == id do idx = i
		switch {
		case absent && idx >= 0: ordered_remove(&guards, idx)
		case absent:
		case idx >= 0: guards[idx] = restored
		case len(guards) >= GUARDS_MAX: return false, "guard limit reached"
		case: append(&guards, restored)
		}
		if sok, serr := guards_save_locked(guards[:]); !sok do return false, serr
	}
	guards_snapshot_write()
	return true, ""
}

// ---- the snapshot ----

// One compiled snapshot record. source "policy": a command_guard runtime policy (its trigger is
// recorded with policy_trigger_record); shadow_until >= 0: in shadow mode until then (0: no end),
// recorded and never shown while it lasts.
@(private = "file")
guard_snapshot_write_record :: proc(
	b: ^strings.Builder,
	id: string,
	version: int,
	action, source: string,
	shadow_until: i64,
	m: sg.Guard_Match,
	rewrite: Maybe(sg.Rewrite),
	messages: []string, // by GUARD_HARNESSES, resolved
	projects, harnesses, roles, models: []string,
	min_hits, max_per_session: int,
) -> bool {
	// a project scope as hooks compare it: canonical repo roots (scope_project_entry_matches)
	canon := make([dynamic]string, 0, len(projects), context.temp_allocator)
	for p in projects do if c := scope_canonical_repo_root(p, context.temp_allocator); c != "" do append(&canon, c)
	if len(projects) > 0 && len(canon) == 0 do return false // no project it names exists: it matches nothing
	strings.write_string(b, `{"id":`)
	json_quote(b, id)
	fmt.sbprintf(b, `,"version":%d,"action":`, version)
	json_quote(b, action)
	strings.write_string(b, `,"source":`)
	json_quote(b, source)
	if shadow_until >= 0 do fmt.sbprintf(b, `,"shadow_until":%d`, shadow_until)
	strings.write_string(b, `,"match":`)
	sg.write_guard_match(b, m)
	if r, ok := rewrite.?; ok {
		strings.write_string(b, `,"rewrite":`)
		sg.write_guard_rewrite(b, r)
	}
	strings.write_string(b, `,"message":{`)
	for h, i in GUARD_HARNESSES {
		if i > 0 do strings.write_byte(b, ',')
		json_quote(b, h)
		strings.write_byte(b, ':')
		json_quote(b, messages[i])
	}
	strings.write_string(b, `},"scope":`)
	guard_write_scope(b, canon[:], harnesses, roles, models)
	fmt.sbprintf(b, `,"limits":{{"min_hits":%d,"max_per_session":%d}}}`, min_hits, max_per_session)
	return true
}

// The snapshot's text: every enabled guard_set record and every enabled command_guard policy.
guards_snapshot_text :: proc() -> (text: string, err: string) {
	sync.lock(&guards_mu)
	guards, gerr := guards_load_locked()
	sync.unlock(&guards_mu)
	if gerr != "" do return "", gerr
	policies, perr := runtime_policies_list()
	if perr != "" do return "", perr

	arr := strings.builder_make(context.temp_allocator)
	strings.write_byte(&arr, '[')
	n := 0
	messages: [len(GUARD_HARNESSES)]string
	for g in guards {
		if g.status != "enabled" do continue
		for _, i in GUARD_HARNESSES do messages[i] = g.messages[i + 1] != "" ? g.messages[i + 1] : g.messages[0]
		rec := strings.builder_make(context.temp_allocator)
		if !guard_snapshot_write_record(&rec, g.id, g.version, g.action, "guard", -1, g.match, g.rewrite, messages[:], g.projects, g.harnesses, g.roles, g.models, g.min_hits, g.max_per_session) do continue
		if n > 0 do strings.write_byte(&arr, ',')
		strings.write_string(&arr, strings.to_string(rec))
		n += 1
	}
	for p in policies {
		if !p.enabled || p.kind != POLICY_KIND_COMMAND_GUARD do continue
		m, ok := sg.builtin_guard(p.rule)
		if !ok do continue
		sc, serr := scope_parse_csv_fields(p.scope_projects, p.scope_harnesses, p.scope_models, context.temp_allocator)
		if serr != "" || sc.invalid do continue
		for h, i in GUARD_HARNESSES do messages[i] = policy_vetted_nudge_text(p.kind, p.rule, h)
		rec := strings.builder_make(context.temp_allocator)
		if !guard_snapshot_write_record(&rec, p.id, 0, "remind", "policy", p.shadow_mode ? max(p.shadow_until_ts, 0) : -1, m, nil, messages[:], sc.projects, sc.harnesses, nil, sc.models, p.threshold, p.max_triggers_per_session) do continue
		if n > 0 do strings.write_byte(&arr, ',')
		strings.write_string(&arr, strings.to_string(rec))
		n += 1
	}
	strings.write_byte(&arr, ']')
	ctx: hash.Context
	hash.init(&ctx, .SHA256)
	hash.update(&ctx, arr.buf[:])
	sum: [32]u8
	hash.final(&ctx, sum[:])
	return fmt.tprintf(`{{"version":%d,"hash":"sha256:%s","guards":%s}}`+"\n", GUARDS_SNAPSHOT_VERSION, string(hex.encode(sum[:], context.temp_allocator)), strings.to_string(arr)), ""
}

// Writes the snapshot from both stores as they are now (serialised: a slower writer never puts
// an older state back). A failure leaves the last snapshot and says why.
guards_snapshot_write :: proc() -> (ok: bool, err: string) {
	sync.lock(&guards_snapshot_mu)
	defer sync.unlock(&guards_snapshot_mu)
	text, terr := guards_snapshot_text()
	if terr != "" do return false, terr
	path := guards_snapshot_path()
	if path == "" do return false, "data directory unavailable"
	data_dir := runtime_policies_data_dir()
	if _, derr := memory_ensure_dir_nofollow(data_dir); derr != "" do return false, derr
	return memory_write_atomic(data_dir, path, text)
}

// ---- command handlers ----

guard_list_apply :: proc(c: Guard_List, caller: Caller) -> (Result, bool) {
	sync.lock(&guards_mu)
	guards, lerr := guards_load_locked()
	sync.unlock(&guards_mu)
	if lerr != "" do return fail(lerr), false
	policies, perr := runtime_policies_list()
	if perr != "" do return fail(perr), false

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"guards":[`)
	n := 0
	for g in guards {
		if n > 0 do strings.write_byte(&b, ',')
		guard_write_json(&b, g)
		strings.pop_byte(&b)
		strings.write_string(&b, `,"read_only":false}`)
		n += 1
	}
	// the command_guard policies, as the guards they compile to: edited in Settings › Policies
	for p in policies {
		if p.kind != POLICY_KIND_COMMAND_GUARD do continue
		m, ok := sg.builtin_guard(p.rule)
		if !ok do continue
		sc, _ := scope_parse_csv_fields(p.scope_projects, p.scope_harnesses, p.scope_models, context.temp_allocator)
		g := Guard_Record {
			id              = p.id,
			status          = p.enabled ? "enabled" : "disabled",
			action          = "remind",
			match           = m,
			projects        = sc.projects,
			harnesses       = sc.harnesses,
			models          = sc.models,
			min_hits        = p.threshold,
			max_per_session = p.max_triggers_per_session,
			drafted_by      = "migrated",
			why             = p.why,
			created_ts      = p.created_ts,
			updated_ts      = p.updated_ts,
		}
		g.messages[0] = policy_vetted_nudge_text(p.kind, p.rule, "")
		g.messages[2] = policy_vetted_nudge_text(p.kind, p.rule, "claude")
		if n > 0 do strings.write_byte(&b, ',')
		guard_write_json(&b, g)
		strings.pop_byte(&b)
		fmt.sbprintf(&b, `,"read_only":true,"policy_kind":"command_guard","shadow":%v}`, policy_is_in_shadow(p))
		n += 1
	}
	fmt.sbprintf(&b, `],"count":%d}`, n)
	return {ok = true, data = strings.to_string(b)}, false
}

guard_set_apply :: proc(c: Guard_Set, caller: Caller) -> (Result, bool) {
	if !memory_is_local_user(caller) do return fail("guard_set requires the local user"), false
	parse_part :: proc(raw: string) -> (json.Value, bool) {
		if strings.trim_space(raw) == "" do return nil, true
		v, err := jg.parse_string(raw, .JSON, false, context.temp_allocator)
		return v, err == nil
	}
	match_v, ok1 := parse_part(c.match)
	rewrite_v, ok2 := parse_part(c.rewrite)
	message_v, ok3 := parse_part(c.message)
	scope_v, ok4 := parse_part(c.scope)
	limits_v, ok5 := parse_part(c.limits)
	if !(ok1 && ok2 && ok3 && ok4 && ok5) do return fail("guard_set: a part is not JSON"), false

	id := strings.trim_space(c.id)
	g, verr := guard_validate(id, strings.trim_space(c.status), strings.trim_space(c.action), match_v, rewrite_v, message_v, scope_v, limits_v)
	if verr != "" do return fail(verr), false
	if runtime_policies_has_command_guard(id) {
		return fail("this guard is a command guardrail policy: edit it in Settings › Policies"), false
	}

	who := caller_from_web(caller) ? "user (web)" : "user (mac)"
	g.why = cut_utf8(redact_secrets(strings.trim_space(one_line(c.why, context.temp_allocator))), GUARD_WHY_MAX)
	now := time.time_to_unix(time.now())
	before_json := `{"absent":true}`
	after_json := ""
	{
		sync.lock(&guards_mu)
		defer sync.unlock(&guards_mu)
		guards, lerr := guards_load_locked(strict = true)
		if lerr != "" do return fail(lerr), false
		idx := -1
		for x, i in guards do if x.id == id do idx = i
		g.version, g.created_ts, g.drafted_by = 1, now, "user"
		if idx >= 0 {
			old := guards[idx]
			ob := strings.builder_make(context.temp_allocator)
			guard_write_json(&ob, old)
			before_json = strings.to_string(ob)
			g.version = old.version + 1
			g.created_ts = old.created_ts
			g.drafted_by = old.drafted_by != "" ? old.drafted_by : "user"
			g.approved_by, g.approved_at, g.action_chosen_by = old.approved_by, old.approved_at, old.action_chosen_by
		} else if len(guards) >= GUARDS_MAX {
			return fail(fmt.tprintf("guard limit reached (max %d)", GUARDS_MAX)), false
		}
		g.updated_ts = now
		if g.status == "enabled" {
			g.approved_by, g.approved_at = who, now
		}
		g.action_chosen_by = g.action == "remind" ? "" : who
		if idx >= 0 do guards[idx] = g
		else do append(&guards, g)
		ab := strings.builder_make(context.temp_allocator)
		guard_write_json(&ab, g)
		after_json = strings.to_string(ab)
		if sok, serr := guards_save_locked(guards[:]); !sok do return fail(serr), false
	}

	summary := fmt.tprintf("%s guard %s (v%d, %s, %s)", before_json == `{"absent":true}` ? "created" : "updated", id, g.version, g.status, g.action)
	if _, lok, lerr := ledger_record_policy_snapshot(id, guards_path(), before_json, after_json, who, g.why, summary, prefix = "guard"); !lok {
		_, _ = guard_restore_snapshot(id, before_json)
		return fail(fmt.tprintf("failed to record guard in ledger: %s", lerr)), false
	}
	guards_snapshot_write()

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"guard":`)
	guard_write_json(&b, g)
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, false
}
