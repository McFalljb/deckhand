package core

// Harness-rule overlays with 3 unconditional security guards:
//
// Overlays let approved mods (with .Harness_Overlay capability) or the local user extend
// HARNESS_MANIFEST rows with tighter minimum version pins, install/update command templates,
// and status-mapping rules.
//
// ALL 3 Mandatory Guards are enforced unconditionally regardless of Safety Dial:
//   Guard 1 — Literal Expanded Install/Update Command in Change Log:
//     install_cmd / update_cmd are sanitized (<= 512 bytes, no NUL or control chars) and
//     expanded via harness_expand_template() BEFORE storing or recording. The literal expanded
//     shell command is recorded verbatim in the ledger diff_summary and notification.
//   Guard 2 — Version Pins Only Tighten:
//     Strict semver (major.minor.patch, optional leading 'v') is parsed and compared against
//     both the built-in Harness_Row.min_version and any active overlay pin for (harness, row_id).
//     Loosening below either is refused.
//   Guard 3 — Status Mapping Cannot Report Idle While Core Signals Say Working/Waiting:
//     harness_overlay_eval_status() NEVER allows an overlay rule to downgrade .Working,
//     .Progress, .Waiting, .Permission, .Question, or .Auth to .Idle or .None.
//
// Persistence: <data_dir>/harness-overlays.json (0600 atomic write, jg.parse_string).
// Lifecycle: disabling, blaming, reverting, or archiving a mod automatically deactivates
// its overlays via harness_overlays_deactivate_for_mod().

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"
import jg "../jsonguard"

HARNESS_OVERLAYS_FILE :: "harness-overlays.json"
HARNESS_OVERLAYS_MAX_BYTES :: 512 * 1024
HARNESS_OVERLAY_CMD_MAX :: 512
HARNESS_OVERLAY_RULES_MAX :: 16
HARNESS_OVERLAY_MATCH_MAX :: 128
HARNESS_OVERLAY_MAX_COUNT :: 64
HARNESS_OVERLAY_MAX_PER_MOD :: 16

Harness_Status_Rule :: struct {
	match_text:    string,
	target_status: Status_Mark,
}

Harness_Overlay_Status :: enum u8 {
	Active,
	Pending,
}

HARNESS_OVERLAY_STATUS_NAMES := [Harness_Overlay_Status]string {
	.Active  = "active",
	.Pending = "pending",
}

// ---- commands ----

Harness_Overlay_List :: struct {}

Harness_Overlay_Set :: struct {
	harness:      Harness               `cmd:"names=harness"`,
	row_id:       string,
	min_version:  string                `cmd:"omit"`,
	install_cmd:  string                `cmd:"omit"`,
	update_cmd:   string                `cmd:"omit"`,
	status_rules: []Harness_Status_Rule `cmd:"omit,codec=harness_status_rules"`,
	why:          string                `cmd:"omit"`,
}

Harness_Overlay_Approve :: struct {
	overlay_id: string,
	reject:     bool `cmd:"omit"`,
}

Harness_Overlay_Remove :: struct {
	overlay_id: string,
}

// ---- stored overlay record ----

Harness_Overlay_Entry :: struct {
	overlay_id:           string,
	owner_kind:           string, // "user" or "mod"
	mod_id:               string, // owning mod_id (or "user" for local user)
	harness:              Harness,
	row_id:               string,
	status:               Harness_Overlay_Status,
	min_version:          string,
	install_cmd:          string,
	update_cmd:           string,
	expanded_install_cmd: string,
	expanded_update_cmd:  string,
	status_rules:         [dynamic]Harness_Status_Rule,
	why:                  string,
	created_ts:           i64,
}

@(private = "file")
Harness_Overlay_Store :: struct {
	mu:               sync.Mutex,
	init:             bool,
	loaded:           bool,
	image:            string, // exact checked source; empty only for a missing store
	seq:              u64,
	dir_override:     string,
	entries:          [dynamic]Harness_Overlay_Entry,
	pending_remove_all: bool, // Disable All could not read the set of owners
	pending_removals: map[string]bool, // heap-owned mod IDs removed in memory but not yet on disk
}

@(private = "file")
overlay_store: Harness_Overlay_Store

// ---- Guard 2: strict semver parser & comparator ----

Harness_Semver :: struct {
	major: int,
	minor: int,
	patch: int,
}

// Strict semver parser aligned with version_triple(): major.minor.patch with NO leading 'v',
// each component 0..999999 (<= 6 digits), verified against version_triple(canonical).
harness_semver_parse :: proc(raw: string) -> (v: Harness_Semver, ok: bool) {
	s := strings.trim_space(raw)
	if len(s) == 0 || len(s) > 64 do return {}, false

	parts: [3]string
	pidx := 0
	start := 0
	for i := 0; i <= len(s); i += 1 {
		if i == len(s) || s[i] == '.' {
			if pidx >= 3 do return {}, false
			seg := s[start:i]
			if len(seg) == 0 || len(seg) > 6 do return {}, false
			for j in 0 ..< len(seg) {
				if seg[j] < '0' || seg[j] > '9' do return {}, false
			}
			parts[pidx] = seg
			pidx += 1
			start = i + 1
		}
	}
	if pidx != 3 do return {}, false

	maj, ok1 := strconv.parse_int(parts[0], 10)
	min_v, ok2 := strconv.parse_int(parts[1], 10)
	pat, ok3 := strconv.parse_int(parts[2], 10)
	if !ok1 || !ok2 || !ok3 || maj < 0 || min_v < 0 || pat < 0 || maj > 999999 || min_v > 999999 || pat > 999999 {
		return {}, false
	}
	canonical := fmt.tprintf("%d.%d.%d", maj, min_v, pat)
	if _, vok := version_triple(canonical); !vok do return {}, false
	return Harness_Semver{major = maj, minor = min_v, patch = pat}, true
}

harness_semver_canonical :: proc(v: Harness_Semver, allocator := context.temp_allocator) -> string {
	return fmt.aprintf("%d.%d.%d", v.major, v.minor, v.patch, allocator = allocator)
}

// Returns -1 if a < b, 0 if a == b, +1 if a > b.
harness_semver_cmp :: proc(a, b: Harness_Semver) -> int {
	if a.major != b.major do return a.major < b.major ? -1 : 1
	if a.minor != b.minor do return a.minor < b.minor ? -1 : 1
	if a.patch != b.patch do return a.patch < b.patch ? -1 : 1
	return 0
}

// ---- store lifecycle & persistence (<data_dir>/harness-overlays.json) ----

@(private = "file")
overlay_entry_free :: proc(e: ^Harness_Overlay_Entry) {
	a := runtime.heap_allocator()
	delete(e.overlay_id, a)
	delete(e.owner_kind, a)
	delete(e.mod_id, a)
	delete(e.row_id, a)
	delete(e.min_version, a)
	delete(e.install_cmd, a)
	delete(e.update_cmd, a)
	delete(e.expanded_install_cmd, a)
	delete(e.expanded_update_cmd, a)
	for r in e.status_rules {
		delete(r.match_text, a)
	}
	delete(e.status_rules)
	delete(e.why, a)
	e^ = {}
}

@(private = "file")
overlay_store_ensure_init_locked :: proc() {
	if overlay_store.init do return
	overlay_store.entries = make([dynamic]Harness_Overlay_Entry, 0, 4, runtime.heap_allocator())
	overlay_store.pending_removals = make(map[string]bool, runtime.heap_allocator())
	overlay_store.init = true
}

@(private = "file")
overlay_clear_removals_locked :: proc() {
	for id in overlay_store.pending_removals do delete(id, runtime.heap_allocator())
	clear(&overlay_store.pending_removals)
	overlay_store.pending_remove_all = false
}

@(private = "file")
overlay_base_dir :: proc(allocator := context.temp_allocator) -> string {
	if overlay_store.dir_override != "" {
		return strings.clone(strings.trim_right(overlay_store.dir_override, "/"), allocator)
	}
	return mod_base_dir(allocator)
}

@(private = "file")
overlay_file_path :: proc(allocator := context.temp_allocator) -> string {
	base := overlay_base_dir(context.temp_allocator)
	if base == "" do return ""
	return fmt.aprintf("%s/%s", base, HARNESS_OVERLAYS_FILE, allocator = allocator)
}

harness_overlays_reset :: proc(dir_override := "") {
	sync.lock(&overlay_store.mu)
	defer sync.unlock(&overlay_store.mu)
	a := runtime.heap_allocator()
	if overlay_store.init {
		for &e in overlay_store.entries do overlay_entry_free(&e)
		delete(overlay_store.entries)
		overlay_clear_removals_locked()
		delete(overlay_store.pending_removals)
		overlay_store.pending_removals = nil
		overlay_store.init = false
	}
	overlay_store.loaded = false
	delete(overlay_store.image, a)
	overlay_store.image = ""
	overlay_store.seq = 0
	delete(overlay_store.dir_override, a)
	overlay_store.dir_override = dir_override != "" ? strings.clone(dir_override, a) : ""
}

@(private = "file")
harness_from_name :: proc(s: string) -> (Harness, bool) {
	for h in Harness {
		if enum_wire_name(h) == s do return h, true
	}
	return .Pi, false
}

@(private = "file")
status_mark_from_name :: proc(s: string) -> (Status_Mark, bool) {
	for m in Status_Mark {
		if enum_wire_name(m) == s do return m, true
	}
	return .None, false
}

@(private = "file")
overlay_store_load_locked :: proc() {
	overlay_store_ensure_init_locked()
	// Undo and external edits do not own this mutex. Refresh before
	// effective reads as well as edits; never merge against newer bytes.
	p := overlay_file_path()
	raw, exists, read_err := memory_read_text_nofollow(p)
	if overlay_store.loaded && read_err == "" && exists == (overlay_store.image != "") && raw == overlay_store.image do return
	for &e in overlay_store.entries do overlay_entry_free(&e)
	clear(&overlay_store.entries)
	overlay_store.loaded = false
	delete(overlay_store.image, runtime.heap_allocator())
	overlay_store.image = ""
	if read_err != "" do return
	if !exists {
		overlay_store.pending_remove_all = false
		overlay_store.loaded = true
		return
	}
	if raw == "" || len(raw) > HARNESS_OVERLAYS_MAX_BYTES do return
	defer if !overlay_store.loaded {
		for &e in overlay_store.entries do overlay_entry_free(&e)
		clear(&overlay_store.entries)
	}

	v, perr := jg.parse_string(raw, .JSON, true, context.temp_allocator)
	if perr != nil do return
	root, rok := v.(json.Object)
	if !rok do return
	if version, ok := root["v"].(json.Integer); !ok || version != 1 do return
	arr, aok := root["overlays"].(json.Array)
	if !aok || len(arr) > 2 * HARNESS_OVERLAY_MAX_COUNT do return

	a := runtime.heap_allocator()
	for item in arr {
		o, ook := item.(json.Object)
		if !ook do return
		oid, ok1 := o["overlay_id"].(json.String)
		mid, ok2 := o["mod_id"].(json.String)
		hs, ok3 := o["harness"].(json.String)
		rid, ok4 := o["row_id"].(json.String)
		sts, ok5 := o["status"].(json.String)
		if !ok1 || !ok2 || !ok3 || !ok4 || !ok5 do return
		h, hok := harness_from_name(string(hs))
		if !hok do return
		if row, row_ok := harness_row(string(rid)); !row_ok || row.harness != h do return

		ov_status: Harness_Overlay_Status = .Pending
		if string(sts) == "active" do ov_status = .Active
		else if string(sts) == "pending" do ov_status = .Pending
		else do return

		owner_kind := "user"
		if value, present := o["owner_kind"]; present {
			kind, valid := value.(json.String)
			if !valid || (kind != "user" && kind != "mod") do return
			owner_kind = string(kind)
		} else if string(mid) != "" && string(mid) != "user" {
			owner_kind = "mod"
		}

		if owner_kind == "mod" && !mod_id_ok(string(mid)) do return
		if owner_kind == "user" && mid != "" && mid != "user" do return
		for field in ([]string{"min_version", "install_cmd", "update_cmd", "expanded_install_cmd", "expanded_update_cmd", "why"}) {
			if value, present := o[field]; present {
				if _, ok := value.(json.String); !ok do return
			}
		}
		if string(oid) == "" do return
		for prev in overlay_store.entries do if prev.overlay_id == string(oid) do return
		e := Harness_Overlay_Entry{
			overlay_id   = strings.clone(string(oid), a),
			owner_kind   = strings.clone(owner_kind, a),
			mod_id       = strings.clone(string(mid), a),
			harness      = h,
			row_id       = strings.clone(string(rid), a),
			status       = ov_status,
			status_rules = make([dynamic]Harness_Status_Rule, 0, 2, a),
		}
		defer if e.overlay_id != "" do overlay_entry_free(&e)
		if s, sok := o["min_version"].(json.String); sok && string(s) != "" {
			sv, valid := harness_semver_parse(string(s))
			if !valid do return
			e.min_version = harness_semver_canonical(sv, a)
		}
		if s, sok := o["install_cmd"].(json.String); sok do e.install_cmd = strings.clone(string(s), a)
		if s, sok := o["update_cmd"].(json.String); sok do e.update_cmd = strings.clone(string(s), a)
		if s, sok := o["expanded_install_cmd"].(json.String); sok do e.expanded_install_cmd = strings.clone(string(s), a)
		if s, sok := o["expanded_update_cmd"].(json.String); sok do e.expanded_update_cmd = strings.clone(string(s), a)
		if e.expanded_install_cmd != "" && e.install_cmd != e.expanded_install_cmd {
			delete(e.install_cmd, a)
			e.install_cmd = strings.clone(e.expanded_install_cmd, a)
		}
		if e.expanded_update_cmd != "" && e.update_cmd != e.expanded_update_cmd {
			delete(e.update_cmd, a)
			e.update_cmd = strings.clone(e.expanded_update_cmd, a)
		}
		if s, sok := o["why"].(json.String); sok do e.why = strings.clone(string(s), a)
		if ts, tok := o["created_ts"].(json.Integer); tok && ts >= 0 do e.created_ts = i64(ts)
		else if tsf, tfok := o["created_ts"].(json.Float); tfok && tsf >= 0 do e.created_ts = i64(tsf)

		if value, present := o["status_rules"]; present {
			rarr, valid := value.(json.Array)
			if !valid do return
			for rv in rarr {
				if len(e.status_rules) >= HARNESS_OVERLAY_RULES_MAX do return
				ro, rook := rv.(json.Object)
				if !rook do return
				mt, mok := ro["match_text"].(json.String)
				ts_s, tsok := ro["target_status"].(json.String)
				if !mok || !tsok || string(mt) == "" do return
				tm, tmok := status_mark_from_name(string(ts_s))
				if !tmok || tm == .None do return
				append(&e.status_rules, Harness_Status_Rule{
					match_text    = strings.clone(string(mt), a),
					target_status = tm,
				})
			}
		}
		append(&overlay_store.entries, e)
		e = {}
		overlay_store.seq += 1
	}
	// Only a complete valid image can narrow an unreadable Disable All
	// to the affected owners. Filter before exposing any active entries.
	#reverse for &e, i in overlay_store.entries {
		if e.owner_kind != "mod" do continue
		if overlay_store.pending_remove_all && e.mod_id not_in overlay_store.pending_removals {
			overlay_store.pending_removals[e.mod_id] = true
			e.mod_id = ""
		} else if e.mod_id not_in overlay_store.pending_removals do continue
		overlay_entry_free(&e)
		ordered_remove(&overlay_store.entries, i)
	}
	overlay_store.pending_remove_all = false
	overlay_store.image = strings.clone(raw, a)
	overlay_store.loaded = true
}

@(private = "file")
overlay_to_cp :: proc(e: Harness_Overlay_Entry, clone := true, allocator := context.temp_allocator) -> Ui_Cp_Overlay {
	dup :: proc(s: string, clone: bool, allocator: runtime.Allocator) -> string {
		return clone ? strings.clone(s, allocator) : s
	}
	return {
		overlay_id  = dup(e.overlay_id, clone, allocator),
		owner_kind  = e.owner_kind != "" ? dup(e.owner_kind, clone, allocator) : "user",
		mod_id      = dup(e.mod_id, clone, allocator),
		harness     = enum_wire_name(e.harness),
		row_id      = dup(e.row_id, clone, allocator),
		status      = HARNESS_OVERLAY_STATUS_NAMES[e.status],
		min_version = dup(e.min_version, clone, allocator),
		install_cmd = dup(e.install_cmd, clone, allocator),
		update_cmd  = dup(e.update_cmd, clone, allocator),
	}
}

@(private = "file")
overlay_write_entry_json :: proc(b: ^strings.Builder, e: Harness_Overlay_Entry) {
	cp := overlay_to_cp(e, clone = false)
	strings.write_string(b, `{"overlay_id":`); json_quote(b, cp.overlay_id)
	strings.write_string(b, `,"owner_kind":`); json_quote(b, cp.owner_kind)
	strings.write_string(b, `,"mod_id":`); json_quote(b, cp.mod_id)
	strings.write_string(b, `,"harness":`); json_quote(b, cp.harness)
	strings.write_string(b, `,"row_id":`); json_quote(b, cp.row_id)
	strings.write_string(b, `,"status":`); json_quote(b, cp.status)
	strings.write_string(b, `,"min_version":`); json_quote(b, cp.min_version)
	strings.write_string(b, `,"install_cmd":`); json_quote(b, cp.install_cmd)
	strings.write_string(b, `,"update_cmd":`); json_quote(b, cp.update_cmd)
	strings.write_string(b, `,"expanded_install_cmd":`); json_quote(b, e.expanded_install_cmd)
	strings.write_string(b, `,"expanded_update_cmd":`); json_quote(b, e.expanded_update_cmd)
	strings.write_string(b, `,"why":`); json_quote(b, e.why)
	fmt.sbprintf(b, `,"created_ts":%d,"status_rules":[`, e.created_ts)
	for r, ri in e.status_rules {
		if ri > 0 do strings.write_byte(b, ',')
		strings.write_string(b, `{"match_text":`); json_quote(b, r.match_text)
		strings.write_string(b, `,"target_status":`); json_quote(b, enum_wire_name(r.target_status))
		strings.write_byte(b, '}')
	}
	strings.write_string(b, "]}")
}

@(private = "file")
overlay_store_save_locked :: proc(admitted: ^Ledger_Data = nil) -> bool {
	base := overlay_base_dir(context.temp_allocator)
	if base == "" || !private_dir(base) do return false

	full := fmt.tprintf("%s/%s", base, HARNESS_OVERLAYS_FILE)
	if !overlay_store.loaded || memory_is_symlink_path(full) do return false
	target, err := ledger_capture_target(fs_real_resolve(full))
	if err != "" do return false
	want := overlay_store.image == "" ? "missing" : ledger_payload_hash(LEDGER_FILE_DOMAIN, overlay_store.image, context.temp_allocator)
	if target.digest != want do return false
	body := overlay_body(overlay_store.entries[:])
	if !ledger_install_overlay_removal(target, body, admitted) do return false
	overlay_store_saved_locked(body)
	return true
}

@(private = "file")
overlay_store_saved_locked :: proc(body: string) {
	delete(overlay_store.image, runtime.heap_allocator())
	overlay_store.image = strings.clone(body, runtime.heap_allocator())
	overlay_clear_removals_locked()
}

@(private = "file")
overlay_body :: proc(entries: []Harness_Overlay_Entry) -> string {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"v":1,"overlays":[`)
	for e, i in entries {
		if i > 0 do strings.write_byte(&b, ',')
		overlay_write_entry_json(&b, e)
	}
	strings.write_string(&b, "]}\n")

	return strings.to_string(b)
}

// Emergency owner revocation above must never depend on audit capacity.
// User and mod edits publish the proposed image before activating it.
@(private = "file")
overlay_commit_locked :: proc(entries: []Harness_Overlay_Entry, oid, actor, why, summary: string, status: Ledger_Status, action: Ledger_Action) -> string {
	path := overlay_file_path()
	if !overlay_store.loaded do return "unreadable or invalid harness overlay store"
	// The Undo pre-image must not reintroduce a revoked owner. The caller
	// stages its proposal separately so this flush saves only the removal.
	if overlay_store.pending_remove_all || len(overlay_store.pending_removals) != 0 {
		if !overlay_store_save_locked() do return "cannot save pending overlay removal"
	}
	previous := overlay_store.image
	body := overlay_body(entries)
	if len(body) > HARNESS_OVERLAYS_MAX_BYTES || len(entries) > 2 * HARNESS_OVERLAY_MAX_COUNT do return "overlay capacity exceeded"
	_, err := ledger_commit_files([]Ledger_File_Edit{{
		root = overlay_base_dir(), before = previous, exists = previous != "", after = body,
		item = {id = fmt.tprintf("mod:overlay:%s", oid), kind = .Mod, path = path, who = actor, why = why,
		        diff_summary = summary, status = status, action = action},
	}})
	if err == "" do overlay_store_saved_locked(body)
	return err
}

@(private = "file")
overlay_remove_locked :: proc(idx: int, actor, why: string) -> string {
	entries := make([dynamic]Harness_Overlay_Entry, context.temp_allocator)
	append(&entries, ..overlay_store.entries[:])
	ordered_remove(&entries, idx)
	e := &overlay_store.entries[idx]
	if err := overlay_commit_locked(entries[:], e.overlay_id, actor, why, overlay_diff_summary(e^, context.temp_allocator), .Reverted, .Reverted); err != "" do return err
	overlay_entry_free(e)
	ordered_remove(&overlay_store.entries, idx)
	return ""
}

// ---- validation helpers ----

@(private = "file")
overlay_validate_cmd :: proc(raw: string) -> (clean: string, ok: bool, err: string) {
	if raw == "" do return "", true, ""
	if len(raw) > HARNESS_OVERLAY_CMD_MAX {
		return "", false, fmt.tprintf("command exceeds %d byte limit", HARNESS_OVERLAY_CMD_MAX)
	}
	for i in 0 ..< len(raw) {
		ch := raw[i]
		if ch == 0 || ch < 0x20 || ch == 0x7f {
			return "", false, "command contains forbidden control or NUL characters"
		}
	}
	trimmed := strings.trim_space(raw)
	if trimmed == "" do return "", false, "command cannot be blank whitespace"
	return trimmed, true, ""
}

// Guard 2 check: returns error if proposed min_version is malformed or loosens below
// built-in row.min_version or any active overlay pin for (harness, row_id).
@(private = "file")
overlay_check_version_pin_locked :: proc(row: Harness_Row, proposed_str: string) -> string {
	if proposed_str == "" do return ""
	prop, pok := harness_semver_parse(proposed_str)
	if !pok {
		return fmt.tprintf("invalid semver min_version %q (expected major.minor.patch)", proposed_str)
	}
	if row.min_version != "" {
		if cur, cok := harness_semver_parse(row.min_version); cok {
			if harness_semver_cmp(prop, cur) < 0 {
				return fmt.tprintf("version pin may only tighten; cannot loosen below built-in %s", row.min_version)
			}
		}
	}
	for e in overlay_store.entries {
		if e.status != .Active || e.harness != row.harness || e.row_id != row.id || e.min_version == "" do continue
		if cur, cok := harness_semver_parse(e.min_version); cok {
			if harness_semver_cmp(prop, cur) < 0 {
				return fmt.tprintf("version pin may only tighten; cannot loosen below active overlay pin %s", e.min_version)
			}
		}
	}
	return ""
}

// Builds the ledger diff_summary containing the literal expanded install/update commands (Guard 1).
@(private = "file")
overlay_diff_summary :: proc(e: Harness_Overlay_Entry, allocator := context.temp_allocator) -> string {
	b := strings.builder_make(allocator)
	who_str := e.owner_kind == "mod" ? fmt.tprintf("mod:%s", e.mod_id) : "user"
	fmt.sbprintf(&b, "harness_overlay %s (%s/%s by %s)", e.overlay_id, enum_wire_name(e.harness), e.row_id, who_str)
	if e.min_version != "" {
		fmt.sbprintf(&b, " min_version=%s", e.min_version)
	}
	if e.expanded_install_cmd != "" {
		fmt.sbprintf(&b, " install=%s", e.expanded_install_cmd)
	}
	if e.expanded_update_cmd != "" {
		fmt.sbprintf(&b, " update=%s", e.expanded_update_cmd)
	}
	if len(e.status_rules) > 0 {
		fmt.sbprintf(&b, " status_rules=%d", len(e.status_rules))
	}
	return strings.to_string(b)
}

// ---- Guard 3: status mapping evaluation ----

@(private = "file")
status_mark_is_active_work_or_wait :: proc(m: Status_Mark) -> bool {
	#partial switch m {
	case .Working, .Progress, .Waiting, .Permission, .Question, .Auth, .Error:
		return true
	}
	return false
}

@(private = "file")
status_mark_is_quiet_target :: proc(m: Status_Mark) -> bool {
	#partial switch m {
	case .Idle, .None, .Done, .Exited:
		return true
	}
	return false
}

// Evaluates active harness-rule overlay status mappings for `harness` against `sample_text`.
// Guard 3 (unconditional): if core_status is Working/Progress/Waiting/Permission/Question/Auth/Error,
// an overlay rule is NEVER allowed to downgrade it to Idle/None/Done/Exited.
// Mod-owned overlays are skipped whenever !mods_active().
harness_overlay_eval_status :: proc(harness: Harness, core_status: Status_Mark, sample_text: string) -> (status: Status_Mark, matched: bool) {
	if sample_text == "" do return core_status, false

	sync.lock(&overlay_store.mu)
	defer sync.unlock(&overlay_store.mu)
	if !overlay_store.init && overlay_store.dir_override == "" && mod_base_dir(context.temp_allocator) == "" {
		return core_status, false
	}
	overlay_store_load_locked()

	allow_mods := mods_active()
	for e in overlay_store.entries {
		if e.status != .Active || e.harness != harness do continue
		if e.owner_kind == "mod" && !allow_mods do continue
		for rule in e.status_rules {
			if rule.match_text == "" do continue
			if !strings.contains(sample_text, rule.match_text) do continue
			// Guard 3: never downgrade active/waiting/error core status to idle/none/done/exited.
			if status_mark_is_active_work_or_wait(core_status) && status_mark_is_quiet_target(rule.target_status) {
				return core_status, false
			}
			return rule.target_status, true
		}
	}
	return core_status, false
}

// ---- effective manifest row & mod lifecycle hooks ----

// Applies active overlays for (r.harness, r.id) onto a copy of `r`:
// - tightest canonical min_version (Guard 2)
// - approved literal expanded install_cmd / update_cmd (Guard 1)
// Mod-owned overlays are skipped whenever !mods_active().
harness_effective_row :: proc(r: Harness_Row, allocator := context.temp_allocator) -> Harness_Row {
	eff := r
	sync.lock(&overlay_store.mu)
	defer sync.unlock(&overlay_store.mu)
	if !overlay_store.init && overlay_store.dir_override == "" && mod_base_dir(context.temp_allocator) == "" {
		return eff
	}
	overlay_store_load_locked()

	allow_mods := mods_active()
	best_ver, has_best := harness_semver_parse(eff.min_version)
	for e in overlay_store.entries {
		if e.status != .Active || e.harness != r.harness || e.row_id != r.id do continue
		if e.owner_kind == "mod" && !allow_mods do continue
		if e.min_version != "" {
			if cand, cok := harness_semver_parse(e.min_version); cok {
				if !has_best || harness_semver_cmp(cand, best_ver) > 0 {
					best_ver = cand
					has_best = true
					eff.min_version = harness_semver_canonical(cand, allocator)
				}
			}
		}
		if e.install_cmd != "" {
			eff.install = strings.clone(e.install_cmd, allocator)
			eff.install_literal = true
		}
		if e.update_cmd != "" {
			uc := strings.clone(e.update_cmd, allocator)
			eff.update_literal = true
			if eff.kind == .Third_Party {
				eff.update_any = uc
			} else {
				for layout in Install_Layout {
					eff.update[layout] = uc
				}
			}
		}
	}
	return eff
}

// Retry only this owner's failed removal before allowing it to run again.
// An unreadable Disable All must first rediscover the affected owners.
@(private = "package")
overlay_admit_mod_approval :: proc(mod_id, dir, caps: string) -> string {
	sync.lock(&overlay_store.mu)
	defer sync.unlock(&overlay_store.mu)
	d, err := ledger_begin_admission()
	defer ledger_end_admission()
	if err != "" do return err
	plan, why := ledger_plan_batch(&d, []Ledger_Record_Item{{
		id = fmt.tprintf("mod:%s", mod_id), kind = .Mod, path = dir, who = "user", why = "approved mod", action = .Approved,
		diff_summary = fmt.tprintf("approved mod %s caps=%s", mod_id, caps),
	}}, nil)
	if why != "" do return why
	if overlay_store.pending_remove_all {
		overlay_store_load_locked()
		if !overlay_store.loaded do return "Cannot enable: cannot verify prior overlay removal. Restore read access and retry Enable."
	}
	if mod_id in overlay_store.pending_removals {
		overlay_store_load_locked()
		if !overlay_store_save_locked(&d) do return "Cannot enable this mod because its overlay removal was not saved. Restore write access and retry Enable."
	}
	return ledger_publish_batch(plan)
}

harness_overlays_deactivate_for_mod :: proc(mod_id: string) -> bool {
	if mod_id == "" do return true
	return overlay_deactivate_mod_owned(mod_id)
}

harness_overlays_deactivate_all_mod_owned :: proc() -> bool {
	return overlay_deactivate_mod_owned("")
}

// Load even before Settings has been opened. Remove immediately, but keep the
// owner pending until publication succeeds so a repeated Disable retries the save.
@(private = "file")
overlay_deactivate_mod_owned :: proc(only_id: string) -> bool {
	sync.lock(&overlay_store.mu)
	defer sync.unlock(&overlay_store.mu)
	overlay_store_load_locked()
	if !overlay_store.loaded {
		if only_id == "" do overlay_store.pending_remove_all = true
		if only_id != "" && only_id not_in overlay_store.pending_removals do overlay_store.pending_removals[strings.clone(only_id, runtime.heap_allocator())] = true
		return false
	}

	before := len(overlay_store.entries)
	#reverse for &e, i in overlay_store.entries {
		if e.owner_kind != "mod" || (only_id != "" && e.mod_id != only_id) do continue
		if e.mod_id not_in overlay_store.pending_removals {
			overlay_store.pending_removals[e.mod_id] = true
			e.mod_id = "" // transfer the heap-owned ID before freeing the entry
		}
		overlay_entry_free(&e)
		ordered_remove(&overlay_store.entries, i)
	}
	pending := only_id == "" ? len(overlay_store.pending_removals) > 0 : only_id in overlay_store.pending_removals
	saved := !pending || overlay_store_save_locked()
	// A host failure can remove pending rules without a UI command.
	if len(overlay_store.entries) != before {
		fsnap_poke_parts({.Settings_Overlays, .Atlas_Proposals})
		ui_control_plane_input_moved({.Settings_Overlays, .Atlas_Proposals})
	}
	return saved
}

// ---- command handlers ----

@(private = "package")
harness_overlay_list_collect :: proc(allocator := context.temp_allocator) -> []Ui_Cp_Overlay {
	sync.lock(&overlay_store.mu)
	defer sync.unlock(&overlay_store.mu)
	overlay_store_load_locked()

	if len(overlay_store.entries) == 0 do return nil
	out := make([]Ui_Cp_Overlay, len(overlay_store.entries), allocator)
	for e, i in overlay_store.entries {
		out[i] = overlay_to_cp(e, clone = true, allocator = allocator)
	}
	return out
}

apply_harness_overlay_list :: proc(c: Harness_Overlay_List) -> (Result, bool) {
	sync.lock(&overlay_store.mu)
	defer sync.unlock(&overlay_store.mu)
	overlay_store_load_locked()

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"overlays":[`)
	active_count := 0
	pending_count := 0
	for e, i in overlay_store.entries {
		if i > 0 do strings.write_byte(&b, ',')
		overlay_write_entry_json(&b, e)
		if e.status == .Active do active_count += 1
		else do pending_count += 1
	}
	fmt.sbprintf(&b, `],"active_count":%d,"pending_count":%d,"total":%d}}`, active_count, pending_count, len(overlay_store.entries))
	return {ok = true, data = strings.to_string(b)}, false
}

apply_harness_overlay_set :: proc(c: Harness_Overlay_Set, caller: Caller) -> (Result, bool) {
	is_local_user := memory_is_local_user(caller)
	is_mod := caller.kind == .Mod && mod_id_ok(caller.mod_id)
	if !is_local_user && !is_mod {
		return fail("only local user or mods with harness_overlay capability may set harness overlays"), false
	}

	if c.harness != .Claude && c.harness != .Pi && c.harness != .Codex {
		return fail("harness must be claude, pi, or codex"), false
	}
	row, row_ok := harness_row(c.row_id)
	if !row_ok || row.harness != c.harness {
		return fail(fmt.tprintf("unknown harness row %q for harness %s", c.row_id, enum_wire_name(c.harness))), false
	}

	// Must change at least one field.
	if c.min_version == "" && c.install_cmd == "" && c.update_cmd == "" && len(c.status_rules) == 0 {
		return fail("harness_overlay_set requires at least one of min_version, install_cmd, update_cmd, or status_rules"), false
	}

	// Guard 1: sanitize install_cmd & update_cmd and expand deterministically using the real
	// detected binary/layout for this row BEFORE storing/recording.
	icmd, iok, ierr := overlay_validate_cmd(c.install_cmd)
	if !iok do return fail(fmt.tprintf("invalid install_cmd: %s", ierr)), false
	ucmd, uok, uerr := overlay_validate_cmd(c.update_cmd)
	if !uok do return fail(fmt.tprintf("invalid update_cmd: %s", uerr)), false

	exp_install := ""
	exp_update := ""
	if icmd != "" || ucmd != "" {
		det_layout, det_bin, det_real, det_pi := harness_detect_row_context(row)
		if icmd != "" {
			exp_install, _, _ = harness_expand_template(row, icmd, det_layout, det_bin, det_real, det_pi, context.temp_allocator)
		}
		if ucmd != "" {
			exp_update, _, _ = harness_expand_template(row, ucmd, det_layout, det_bin, det_real, det_pi, context.temp_allocator)
		}
	}

	// Guard 3 input validation: reject empty match_text, control chars, or invalid target_status.
	if len(c.status_rules) > HARNESS_OVERLAY_RULES_MAX {
		return fail(fmt.tprintf("status_rules exceeds limit (%d)", HARNESS_OVERLAY_RULES_MAX)), false
	}
	for rule in c.status_rules {
		mt := strings.trim_space(rule.match_text)
		if mt == "" || len(mt) > HARNESS_OVERLAY_MATCH_MAX {
			return fail("status_rule match_text must be 1..128 non-empty bytes"), false
		}
		for ch in transmute([]u8)mt {
			if ch == 0 || ch < 0x20 || ch == 0x7f {
				return fail("status_rule match_text contains control characters"), false
			}
		}
		if rule.target_status == .None {
			return fail("status_rule target_status cannot be none"), false
		}
	}

	owner_kind := is_mod ? "mod" : "user"
	owner := is_mod ? caller.mod_id : "user"
	ledger_who := is_mod ? fmt.tprintf("mod:%s", caller.mod_id) : "user"
	why := mod_sanitize_label(c.why != "" ? c.why : "harness overlay", 240, context.temp_allocator)

	sync.lock(&overlay_store.mu)
	overlay_store_load_locked()

	// Separate mod-owned and user-owned caps + per-mod cap (16) so mods cannot exhaust user capacity.
	if is_mod {
		mod_total := 0
		this_mod := 0
		for e in overlay_store.entries {
			if e.owner_kind == "mod" {
				mod_total += 1
				if e.mod_id == caller.mod_id do this_mod += 1
			}
		}
		if this_mod >= HARNESS_OVERLAY_MAX_PER_MOD {
			sync.unlock(&overlay_store.mu)
			return fail(fmt.tprintf("per-mod harness overlay limit reached (%d)", HARNESS_OVERLAY_MAX_PER_MOD)), false
		}
		if mod_total >= HARNESS_OVERLAY_MAX_COUNT {
			sync.unlock(&overlay_store.mu)
			return fail("mod harness overlay limit reached"), false
		}
	} else {
		user_total := 0
		for e in overlay_store.entries {
			if e.owner_kind != "mod" do user_total += 1
		}
		if user_total >= HARNESS_OVERLAY_MAX_COUNT {
			sync.unlock(&overlay_store.mu)
			return fail("harness overlay limit reached"), false
		}
	}

	// Guard 2 (unconditional): version pins may ONLY tighten, stored in canonical major.minor.patch.
	if verr := overlay_check_version_pin_locked(row, c.min_version); verr != "" {
		sync.unlock(&overlay_store.mu)
		return fail(verr), false
	}
	canon_min_ver := ""
	if c.min_version != "" {
		if sv, svok := harness_semver_parse(c.min_version); svok {
			canon_min_ver = harness_semver_canonical(sv, context.temp_allocator)
		}
	}

	// Safety Dial gating: local user applies immediately; mod caller parks as pending under
	// .Strict or .Balanced, applies immediately under .Free with prominent highlight.
	ov_status: Harness_Overlay_Status = .Active
	if !is_local_user && safety_dial_of(.Mods) != .Free {
		ov_status = .Pending
	}

	overlay_store.seq += 1
	now := time.now()._nsec / 1_000_000_000
	a := runtime.heap_allocator()
	oid := fmt.aprintf("hov-%d-%d", now, overlay_store.seq, allocator = a)

	rules := make([dynamic]Harness_Status_Rule, 0, len(c.status_rules), a)
	for rule in c.status_rules {
		append(&rules, Harness_Status_Rule{
			match_text    = strings.clone(strings.trim_space(rule.match_text), a),
			target_status = rule.target_status,
		})
	}

	entry := Harness_Overlay_Entry{
		overlay_id           = oid,
		owner_kind           = strings.clone(owner_kind, a),
		mod_id               = strings.clone(owner, a),
		harness              = c.harness,
		row_id               = strings.clone(c.row_id, a),
		status               = ov_status,
		min_version          = strings.clone(canon_min_ver, a),
		install_cmd          = strings.clone(exp_install, a),
		update_cmd           = strings.clone(exp_update, a),
		expanded_install_cmd = strings.clone(exp_install, a),
		expanded_update_cmd  = strings.clone(exp_update, a),
		status_rules         = rules,
		why                  = strings.clone(why, a),
		created_ts           = now,
	}
	diff_summary := overlay_diff_summary(entry, context.temp_allocator)
	l_status: Ledger_Status = ov_status == .Active ? .Active : .Pending
	proposed := make([dynamic]Harness_Overlay_Entry, 0, len(overlay_store.entries) + 1, context.temp_allocator)
	append(&proposed, ..overlay_store.entries[:])
	append(&proposed, entry)
	if err := overlay_commit_locked(proposed[:], oid, ledger_who, why, diff_summary, l_status, .Recorded); err != "" {
		overlay_entry_free(&entry)
		overlay_store.seq -= 1
		sync.unlock(&overlay_store.mu)
		return fail(err), false
	}
	append(&overlay_store.entries, entry)
	res_b := strings.builder_make(context.temp_allocator)
	overlay_write_entry_json(&res_b, entry)
	res_json := strings.to_string(res_b)
	oid_tmp := strings.clone(entry.overlay_id, context.temp_allocator)
	sync.unlock(&overlay_store.mu)

	if ov_status == .Pending {
		notify_failed(
			fmt.tprintf("Harness overlay %s needs approval", oid_tmp),
			diff_summary,
		)
	} else if !is_local_user {
		notify_failed(
			fmt.tprintf("Harness overlay %s applied", oid_tmp),
			diff_summary,
		)
	}

	return {ok = true, data = res_json}, true
}

apply_harness_overlay_approve :: proc(c: Harness_Overlay_Approve) -> (Result, bool) {
	if strings.trim_space(c.overlay_id) == "" {
		return fail("overlay_id is required"), false
	}

	sync.lock(&overlay_store.mu)
	overlay_store_load_locked()

	idx := -1
	for e, i in overlay_store.entries {
		if e.overlay_id == c.overlay_id {
			idx = i
			break
		}
	}
	if idx < 0 {
		sync.unlock(&overlay_store.mu)
		return fail("unknown overlay_id"), false
	}

	e := &overlay_store.entries[idx]
	if e.status != .Pending {
		sync.unlock(&overlay_store.mu)
		return fail("overlay is not pending approval"), false
	}

	oid_tmp := strings.clone(e.overlay_id, context.temp_allocator)
	diff_summary := overlay_diff_summary(e^, context.temp_allocator)
	if c.reject {
		err := overlay_remove_locked(idx, "user", "rejected harness overlay")
		sync.unlock(&overlay_store.mu)
		if err != "" do return fail(err), false
		return {ok = true, data = fmt.tprintf(`{{"overlay_id":"%s","status":"rejected"}}`, oid_tmp)}, true
	}

	// Re-verify Guard 2 on approval in case another overlay tightened min_version while pending.
	row, row_ok := harness_row(e.row_id)
	if !row_ok {
		sync.unlock(&overlay_store.mu)
		return fail("harness row no longer exists"), false
	}
	if verr := overlay_check_version_pin_locked(row, e.min_version); verr != "" {
		sync.unlock(&overlay_store.mu)
		return fail(verr), false
	}

	proposed := slice.clone(overlay_store.entries[:], context.temp_allocator)
	proposed[idx].status = .Active
	if err := overlay_commit_locked(proposed, oid_tmp, "user", "approved harness overlay", diff_summary, .Active, .Approved); err != "" {
		sync.unlock(&overlay_store.mu)
		return fail(err), false
	}
	e.status = .Active
	res_b := strings.builder_make(context.temp_allocator)
	overlay_write_entry_json(&res_b, e^)
	res_json := strings.to_string(res_b)
	sync.unlock(&overlay_store.mu)

	return {ok = true, data = res_json}, true
}

apply_harness_overlay_remove :: proc(c: Harness_Overlay_Remove, caller: Caller) -> (Result, bool) {
	if strings.trim_space(c.overlay_id) == "" {
		return fail("overlay_id is required"), false
	}
	is_local_user := memory_is_local_user(caller)
	is_mod := caller.kind == .Mod && mod_id_ok(caller.mod_id)
	if !is_local_user && !is_mod {
		return fail("not allowed to remove harness overlays"), false
	}

	sync.lock(&overlay_store.mu)
	overlay_store_load_locked()

	idx := -1
	for e, i in overlay_store.entries {
		if e.overlay_id == c.overlay_id {
			idx = i
			break
		}
	}
	if idx < 0 {
		sync.unlock(&overlay_store.mu)
		return fail("unknown overlay_id"), false
	}

	e := &overlay_store.entries[idx]
	if is_mod && (e.owner_kind != "mod" || e.mod_id != caller.mod_id) {
		sync.unlock(&overlay_store.mu)
		return fail("mods can only remove their own harness overlays"), false
	}

	oid_tmp := strings.clone(e.overlay_id, context.temp_allocator)
	actor := is_mod ? fmt.tprintf("mod:%s", caller.mod_id) : "user"
	err := overlay_remove_locked(idx, actor, "removed harness overlay")
	sync.unlock(&overlay_store.mu)
	if err != "" do return fail(err), false
	return {ok = true, data = fmt.tprintf(`{{"overlay_id":"%s","removed":true}}`, oid_tmp)}, true
}
