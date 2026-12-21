package core

// Supervised mod host, mod.toml manifest parser, proposals, registry, mod actions,
// and UI prompt bridge (#191 items 5, 7, 8).
//
// A mod is <data_dir>/mods/<mod_id>/: mod.toml, an optional headless worker (worker/main.js, run by
// deckhand-mod-host in src/js_sandbox) and optional window UI (ui/**/*.js). Until Lua goes, a mod may
// have init.lua instead of a worker, and ui/**/*.lua; never both workers.
//
// Security boundaries:
// - Directory opens use
//   O_NOFOLLOW | O_CLOEXEC and verify fd_real_path stays strictly inside <data_dir>/mods/.
// - Host binary (`deckhand-mod-host`) is resolved ONLY beside the running Deckhand executable
//   (or app bundle / build dir) — NEVER from <data_dir>.
// - Isolation policy:
//     * Display-only mods (caps <= {.Display, .Read_State, .Focus}) share ONE display host.
//     * Any mod with elevated capabilities (Send_Text, Run_Process, File_Write, Network,
//       Harness_Overlay, Exec) gets its OWN dedicated host process.
// - Inherited fd token delivery: freshly minted .Mod tokens are written once to a private
//   config pipe (--config-fd) and closed; NEVER passed via environment variables or argv.
//   A keepalive pipe (--keepalive-fd) stays open in core so hosts exit immediately on core
//   death or upgrade.
// - Agents never take over user-owned mods (created_by == "user"): an agent's edit keeps that
//   owner and is written only inside the user's agent access naming the mod (delegation.odin),
//   with one undoable history group; outside it the agent gets a non-writing preview.
// - Safety Dial governs proposals: Strict -> pending approval; Balanced -> display-only
//   without cap increase auto-loads, elevated or cap increase -> pending approval; Free ->
//   loads and announces. An exec mod's every new version waits for approval on every dial.
// - Post-crash safety: when hc.previous == "crash", mods start paused with a bell notice.
// - 3 consecutive errors/overruns/crashes auto-disable the mod (Disabled_Blame), revoke its
//   .Mod token, stop its host (if isolated), and emit a blame notification.
// - Failed reload keeps the last good load running.

import "base:runtime"
import "core:c"
import "core:crypto/hash"
import "core:encoding/hex"
import "core:encoding/json"
import "core:fmt"
import "core:math"
import "core:mem/virtual"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:sys/posix"
import "core:time"
import "core:unicode/utf8"
import jg "../jsonguard"
import "../parsers"

MOD_MANIFEST_FILE :: "mod.toml"
MOD_WORKER_DIR :: "worker"
MOD_WORKER_FILE :: "worker/main.js"
MOD_ENTRY_FILE :: "init.lua" // LEGACY-LUA (W5-B: delete)
MOD_STATE_FILE :: "mod-state.json"
MOD_STATE_MAX :: 1024 * 1024
MOD_MANIFEST_MAX :: 64 * 1024
MOD_SCRIPT_MAX :: 256 * 1024
MOD_HISTORY_CAP :: 20
MOD_BLAME_LIMIT :: 3
MOD_ACTIONS_MAX :: 64
MOD_EVENTS_MAX :: 32
MOD_PANES_MAX :: 16
MOD_LINK_HANDLERS_MAX :: 32
MOD_PANE_ARGS_MAX :: 64
MOD_PANE_TEXT_MAX :: 4096 // a pane's command, cwd or one argument
MOD_LINK_PATTERN_MAX :: 512
MOD_ACTION_TITLE_MAX :: 80
MOD_ACTION_SUBTITLE_MAX :: 120
MOD_PROMPT_TEXT_MAX :: 240
MOD_PROMPT_ITEMS_MAX :: 64
MOD_PROMPT_DEFAULT_MS :: 30_000
MOD_PROMPT_MAX_MS :: 60_000
MOD_PROMPT_ACTION_WINDOW :: 30 * time.Second
MOD_REAP_KILL_AFTER :: 5 * time.Second
MOD_HOST_CONFIG_MAX :: 8 * 1024 * 1024
MOD_CLAIM_MAX :: 240
MOD_METRIC_MAX :: 96
MOD_MAX_ACTIVE_AGENT_MODS :: 128
MOD_CIRCUIT_BREAKER_MIN_CHANGES :: 10
MOD_CIRCUIT_BREAKER_UNDO_RATIO :: 0.50
MOD_COMMANDS_LOG_TAIL_MAX :: 2 * 1024 * 1024
MOD_METRICS_SAVE_INTERVAL :: 5 * time.Second

MOD_DISPLAY_ONLY_CAPS :: Mod_Caps{.Display, .Read_State, .Focus}

Mod_Status :: enum u8 {
	Loaded,
	Disabled,
	Pending_Approval,
	Disabled_Blame,
	Out_Of_Band,
	Error,
}

Mod_Host_Mode :: enum u8 {
	None,
	Shared_Display,
	Isolated,
}

Mod_Manifest :: struct {
	id:              string,
	version:         string,
	api:             int,
	name:            string,
	description:     string,
	created_by:      string, // "user" | "agent"
	claim:           string,
	metric:          string,
	baseline_metric: f64, // -1 if unset
	enabled:         bool,
	capabilities:    Mod_Caps,
	icon:            string, // its card's glyph: one of MOD_ICONS ("" = MOD_ICON_DEFAULT; mod_open.odin)
	open:            string, // what a click on its card does: details | action:<id> | service:<name> | url:<loopback url> ("" = details)
	// what it adds to Deckhand, for the user to approve with the rest (mod_contributes_check)
	actions:         []Mod_Manifest_Action,
	events:          []string, // [[events]] match: the only events its worker hears; none: every one it may read
	panes:           []Mod_Pane,
	link_handlers:   []Mod_Link_Handler,
}

// [[actions]]: a palette and menu command. It exists once the worker registers handler
// (deck.action(handler, fn)), or the window's ui/main.js runs it.
Mod_Manifest_Action :: struct {
	id, label, shortcut, description: string,
	handler:                          string, // "" in mod.toml: the id
}

Mod_Pane_Kind :: enum u8 {
	Gpui, // entry: a ui/ script the window draws (needs display)
	Command, // command, args, cwd: a program in a terminal (needs exec)
}

Mod_Pane_Placement :: enum u8 {
	Split,
	Tab,
	Modal,
}

// [[panes]]
Mod_Pane :: struct {
	id, title:           string,
	kind:                Mod_Pane_Kind,
	entry, command, cwd: string,
	args:                []string,
	placement:           Mod_Pane_Placement,
}

// [[link_handlers]]: a clicked link or text that matches pattern (a regular expression in Rust regex
// syntax: no look-around, no backreferences) runs an action or opens a pane of the same mod.
Mod_Link_Handler :: struct {
	id, pattern, action, pane: string, // action or pane: exactly one
}

Mod_Registered_Action :: struct {
	mod_id:    string,
	action_id: string,
	title:     string,
	subtitle:  string,
}

Mod_UI_Prompt_Kind :: enum u8 {
	None,
	Input,
	Pick,
}

Mod_UI_Prompt_State :: struct {
	request_id:  u64,
	mod_id:      string,
	kind:        Mod_UI_Prompt_Kind,
	prompt:      string,
	placeholder: string,
	items:       [dynamic]string,
}

// ---- commands ----

Mod_List :: struct {}

Mod_Check :: struct {}

Mod_Reload :: struct {
	id: string `cmd:"omit"`,
}

Mod_Propose :: struct {
	id:            string,
	manifest_toml: string `cmd:"red=bytes"`,
	init_lua:      string `cmd:"omit,red=bytes"`, // LEGACY-LUA (W5-B: delete)
	worker_js:     string `cmd:"omit,red=bytes"`, // worker/main.js; neither: the mod has only a manifest and ui/
	why:           string `cmd:"omit,red=bytes"`,
	base_hash:     string `cmd:"omit"`, // the revision (mod_list's hash) the edit was made from: a granted write needs it to still be on disk
}

Mod_Approve :: struct {
	id:   string,
	hash: string `cmd:"omit"`,
}

Mod_Disable :: struct {
	id:  string `cmd:"omit"`,
	all: bool   `cmd:"omit"`,
}

Mod_Revert :: struct {
	id: string,
}

Mod_Register_Action :: struct {
	action_id: string,
	title:     string,
	subtitle:  string `cmd:"omit"`,
}

Mod_Report_Error :: struct {
	error:      string,
	kind:       string `cmd:"omit"`,
	mod_id:     string `cmd:"codec=has"`, // the caller's own, or left out (caller_may refuses another's, and "")
	has_mod_id: bool `cmd:"log=-,noparse"`,
}

Mod_UI_Prompt :: struct {
	kind:        Mod_UI_Prompt_Kind `cmd:"names=mod_prompt_kind"`,
	prompt:      string,
	placeholder: string   `cmd:"omit"`,
	items:       []string `cmd:"omit"`,
	timeout_ms:  int      `cmd:"omit,max=60000,nonneg"`,
}

Mod_UI_Prompt_Reply :: struct {
	request_id: u64,
	accepted:   bool,
	value:      string `cmd:"omit,red=bytes"`,
}

Restart_Without_Mods :: struct {}

// ---- runtime supervisor state ----

Mod_Snapshot :: struct {
	manifest: Mod_Manifest,
	toml_src: string,
	lua_src:  string, // LEGACY-LUA (W5-B: delete): init.lua
	js_src:   string, // worker/main.js; "" when it has none
	ui_src:   string, // the mod's ui/ files (mod_ui_read's blob; "" none): the approval covers them too
	hash:     string, // 64-hex SHA-256 of "deckhand-mod-v1\x00" || len(toml) || ":" || toml || "\x00" || len(lua) || ":" || lua (|| "\x00worker\x00" || len(js) || ":" || js) (|| "\x00ui\x00" || ui_src), each only when it has any
}

Mod_Hold :: enum u8 {
	None,
	Disabled,
	Blamed,
}

Mod_Origin :: enum u8 {
	Local_User,
	Agent,
	Disk,
	Granted, // an agent's edit of a user-owned mod inside the user's agent access (delegation.odin)
}

Mod_Record :: struct {
	id:                 string,
	dir:                string,
	has_approved:       bool,
	approved:           Mod_Snapshot,
	has_candidate:      bool,
	candidate:          Mod_Snapshot,
	hold:               Mod_Hold,
	disk_error:         string,
	drift:              bool,
	error_count:        int,
	last_error:         string,
	history:            [dynamic]string, // bounded ring up to MOD_HISTORY_CAP
	has_prev_backup:    bool,
	prev_manifest_toml: string,
	prev_init_lua:      string,
	prev_worker_js:     string,
	host_pid:           i32,
	host_mode:          Mod_Host_Mode,
	// Telemetry & lifecycle metrics (#191 item 11), persisted in mod-state.json
	use_count:          int,
	error_count_total:  int,
	total_ms:           i64,
	last_used_ts:       i64,
	first_seen_ts:      i64,
	baseline_metric:    f64, // -1 if unset
	current_metric:     f64, // -1 if unset
	archived:           bool,
}

Mod_Host_Proc :: struct {
	pid:          i32,
	keepalive_fd: posix.FD, // write end held by core; closed on stop/exit
	shared:       bool,
	mod_ids:      [dynamic]string,
}

Mod_Reap_Entry :: struct {
	pid:       i32,
	killed_at: time.Tick,
}

Mod_Prompt_Wait :: struct {
	active:     bool,
	request_id: u64,
	mod_id:     string,
	deadline:   time.Tick,
}

Mod_Host_State :: struct {
	init:                bool,
	state_corrupt:       bool,   // true during startup if mod-state.json was corrupt (fail closed)
	tmp_seq:             u64,    // monotonic counter for unique temp file names
	dir_override:        string, // heap-owned (tests)
	bin_override:        string, // heap-owned (tests)
	no_spawn:            bool,   // unit tests that test policy without spawning real processes
	test_window_present: bool,   // unit tests simulating attached UI window
	test_window_set:     bool,
	mods:                map[string]^Mod_Record,
	hosts:               [dynamic]Mod_Host_Proc,
	reaping:             [dynamic]Mod_Reap_Entry,
	last_action_ts:      map[string]time.Tick, // last user-triggered mod.action per mod_id
	prompt_wait:         Mod_Prompt_Wait,
	metrics_dirty:       bool,
	last_metrics_save:   time.Time,
	uses_moved:          bool,      // a use or a drift the Mods page shows, not shown yet (mod_host_tick)
	uses_shown:          time.Tick, // when the last was
}

@(private)
mod_host: Mod_Host_State

// ---- helpers & lifecycle ----

@(private)
mod_host_ensure_init :: proc() {
	if mod_host.init do return
	a := runtime.heap_allocator()
	mod_host.mods = make(map[string]^Mod_Record, 8, a)
	mod_host.hosts = make([dynamic]Mod_Host_Proc, 0, 4, a)
	mod_host.reaping = make([dynamic]Mod_Reap_Entry, 0, 4, a)
	mod_host.last_action_ts = make(map[string]time.Tick, 8, a)
	mod_host.init = true
}

mod_host_note_user_action :: proc(mod_id: string) {
	if !mod_id_ok(mod_id) do return
	mod_host_ensure_init()
	if mod_id in mod_host.last_action_ts {
		mod_host.last_action_ts[mod_id] = time.tick_now()
	} else {
		mod_host.last_action_ts[strings.clone(mod_id, runtime.heap_allocator())] = time.tick_now()
	}
}

mod_is_display_only :: proc(caps: Mod_Caps) -> bool {
	return (caps - MOD_DISPLAY_ONLY_CAPS) == {}
}

mod_host_mode_for_caps :: proc(caps: Mod_Caps) -> Mod_Host_Mode {
	return mod_is_display_only(caps) ? .Shared_Display : .Isolated
}

// Computes effective mod status from the single source of truth (hold + approved + candidate + drift).
mod_status :: proc(r: ^Mod_Record) -> Mod_Status {
	if r.hold == .Blamed do return .Disabled_Blame
	if r.hold == .Disabled do return .Disabled
	if !r.has_approved && r.has_candidate do return .Pending_Approval
	if !r.has_approved do return .Error
	if !r.approved.manifest.enabled || !mods_active() do return .Disabled
	if r.has_candidate do return .Pending_Approval
	if r.drift do return .Out_Of_Band
	return .Loaded
}

// Whether this mod's approved snapshot should currently run in a supervised host.
mod_should_run :: proc(r: ^Mod_Record) -> bool {
	return r.hold == .None && r.has_approved && r.approved.manifest.enabled && mods_active()
}

// An approved mod's UI files as the window's UI bridge loads them (ui_host_bridge.odin).
Mod_UI :: struct {
	id:    string,
	caps:  Mod_Caps, // its approved capabilities: what its UI's dispatches may ask for
	files: [][2]string, // {path under ui/, source}: the approved bytes
	hash:  string, // the approved snapshot's hash (mod_snapshot_hash) the folder on disk matched
}

// The running mods' UI files (temp; all: the .js ones too, for the window's bundle; else only what the
// Lua UI hosts load), read again on every call: a mod is in it only while it
// runs (approved, enabled, not held, mods on), has not drifted, and its folder on disk now (ui/
// included) hashes to exactly what the user approved; its files are then the approved bytes. A
// ui/ file dropped or edited after the approval leaves the mod out until a new version is approved.
mods_running_ui :: proc(all := false) -> []Mod_UI {
	out := make([dynamic]Mod_UI, context.temp_allocator)
	if !mod_host.init do return out[:]
	root := mod_mods_dir(context.temp_allocator)
	if root == "" do return out[:]
	ids := make([dynamic]string, context.temp_allocator)
	for id, r in mod_host.mods do if mod_should_run(r) && !r.drift do append(&ids, id)
	slice.sort(ids[:])
	for id in ids {
		r := mod_host.mods[id]
		disk, _, ok, _ := mod_snapshot_read(root, id, false, context.temp_allocator)
		if !ok || disk.hash != r.approved.hash do continue
		files, fok := mod_ui_files(r.approved.ui_src)
		if !fok do continue
		if !all { // LEGACY-LUA (W5-B: delete)
			lua := make([dynamic][2]string, context.temp_allocator)
			for f in files do if strings.has_suffix(f[0], ".lua") do append(&lua, f)
			files = lua[:]
		}
		append(&out, Mod_UI{id = id, caps = r.approved.manifest.capabilities, files = files, hash = r.approved.hash})
	}
	return out[:]
}

// Moves at every mod_check, mod_reload, mod_approve, mod_disable and mod_revert (never reset, not
// even by mod_host_reset): each may change what mods_running_ui finds on disk without moving a
// record's approved hash or drift (a folder restored before a check, a candidate parked).
mods_ui_gen: u64

// What mods_ui_bundle_json can give moves only when this does: mods_ui_gen, and each known mod's
// id, whether it runs undrifted (mod_should_run, drift) with its approved hash, whether a candidate
// waits and its disk error. In memory only (no disk read): an attached window's bundle is built
// again only when it moved, and sent only when its bytes differ from the last sent (view_stream.odin).
mods_ui_bundle_stamp :: proc() -> u64 {
	h := u64(0xcbf29ce484222325)
	mix :: proc(h: ^u64, s: string) {
		for i in 0 ..< len(s) do h^ = (h^ ~ u64(s[i])) * 0x100000001b3
		h^ = (h^ ~ 0xff) * 0x100000001b3
	}
	mix(&h, fmt.tprint(mods_ui_gen))
	if !mod_host.init do return h
	mix(&h, mods_active() ? "on" : "off")
	mix(&h, mod_mods_dir(context.temp_allocator))
	ids := make([dynamic]string, context.temp_allocator)
	for id in mod_host.mods do append(&ids, id)
	slice.sort(ids[:])
	for id in ids {
		r := mod_host.mods[id]
		mix(&h, id)
		mix(&h, mod_should_run(r) && !r.drift ? r.approved.hash : "-")
		mix(&h, r.has_candidate ? r.candidate.hash : "-")
		mix(&h, r.disk_error)
	}
	return h
}

// mods.ui_bundle (docs/PROTOCOL.md): the running mods' approved UI bytes for the attached window,
// from mods_running_ui only (approved, running, not drifted, the folder on disk hashing to exactly
// what the user approved), never a file read for this message: each mod's approved hash and caps,
// and each file with its SHA-256 so the window checks what it loads, and what its approved manifest
// contributes (mod_contributes_write). A mod whose disk bytes moved
// since its approval is left out until a version is approved. Temp.
mods_ui_bundle_json :: proc() -> string {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"v":%d,"type":"mods.ui_bundle","mods":[`, PROTOCOL_VERSION)
	for m, i in mods_running_ui(all = true) {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"id":`)
		json_quote(&b, m.id)
		strings.write_string(&b, `,"hash":`)
		json_quote(&b, m.hash)
		strings.write_string(&b, `,"caps":`)
		strings.write_string(&b, mod_caps_json(m.caps))
		strings.write_string(&b, `,"files":[`)
		for f, k in m.files {
			if k > 0 do strings.write_byte(&b, ',')
			sum: [32]u8
			hash.hash_string_to_buffer(.SHA256, f[1], sum[:])
			strings.write_string(&b, `{"path":`)
			json_quote(&b, f[0])
			strings.write_string(&b, `,"sha256":`)
			json_quote(&b, string(hex.encode(sum[:], context.temp_allocator)))
			strings.write_string(&b, `,"source":`)
			json_quote(&b, f[1])
			strings.write_byte(&b, '}')
		}
		strings.write_byte(&b, ']')
		mod_contributes_write(&b, "contributes", &mod_host.mods[m.id].approved.manifest)
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, "]}")
	return strings.to_string(b)
}

// `,"<key>":{"actions":[…],"events":[…],"panes":[…],"link_handlers":[…]}` for a manifest that adds
// anything; nothing at all for one that does not.
@(private = "file")
mod_contributes_write :: proc(b: ^strings.Builder, key: string, m: ^Mod_Manifest) {
	if len(m.actions) + len(m.events) + len(m.panes) + len(m.link_handlers) == 0 do return
	field :: proc(b: ^strings.Builder, name, v: string) {
		if b.buf[len(b.buf) - 1] != '{' do strings.write_byte(b, ',')
		json_quote(b, name)
		strings.write_byte(b, ':')
		json_quote(b, v)
	}
	list :: proc(b: ^strings.Builder, items: []string) {
		strings.write_byte(b, '[')
		for v, i in items {
			if i > 0 do strings.write_byte(b, ',')
			json_quote(b, v)
		}
		strings.write_byte(b, ']')
	}
	fmt.sbprintf(b, `,"%s":{{"actions":[`, key)
	for a, i in m.actions {
		strings.write_string(b, i > 0 ? ",{" : "{")
		field(b, "id", a.id)
		field(b, "label", a.label)
		field(b, "shortcut", a.shortcut)
		field(b, "description", a.description)
		field(b, "handler", a.handler)
		strings.write_byte(b, '}')
	}
	strings.write_string(b, `],"events":`)
	list(b, m.events)
	strings.write_string(b, `,"panes":[`)
	for p, i in m.panes {
		strings.write_string(b, i > 0 ? ",{" : "{")
		field(b, "id", p.id)
		field(b, "title", p.title)
		field(b, "kind", enum_wire_name(p.kind))
		field(b, "placement", enum_wire_name(p.placement))
		switch p.kind {
		case .Gpui:
			field(b, "entry", p.entry)
		case .Command:
			field(b, "command", p.command)
			strings.write_string(b, `,"args":`)
			list(b, p.args)
			field(b, "cwd", p.cwd)
		}
		strings.write_byte(b, '}')
	}
	strings.write_string(b, `],"link_handlers":[`)
	for h, i in m.link_handlers {
		strings.write_string(b, i > 0 ? ",{" : "{")
		field(b, "id", h.id)
		field(b, "pattern", h.pattern)
		if h.action != "" do field(b, "action", h.action)
		else do field(b, "pane", h.pane)
		strings.write_byte(b, '}')
	}
	strings.write_string(b, "]}")
}

// Returns the manifest to display in UI/listings: candidate if pending, else approved, else nil.
mod_display_manifest :: proc(r: ^Mod_Record) -> ^Mod_Manifest {
	if r.has_candidate do return &r.candidate.manifest
	if r.has_approved do return &r.approved.manifest
	return nil
}

// Returns whether any mod host processes are currently tracked (for diagnostics/tests).
// NOTE: core_idle_facts() intentionally does NOT consult this — live mod hosts never
// prevent the 10-minute idle exit of a separate core.
mod_host_running_count :: proc() -> int {
	if !mod_host.init do return 0
	return len(mod_host.hosts)
}

// Fast in-memory count of mods waiting for user approval or flagged out-of-band (zero disk I/O).
mod_pending_count_fast :: proc() -> int {
	if !mod_host.init do return 0
	n := 0
	for _, r in mod_host.mods {
		st := mod_status(r)
		if st == .Pending_Approval || st == .Out_Of_Band || r.has_candidate do n += 1
	}
	return n
}

// Initializes mod_host if needed and returns the count of pending/out-of-band mods.
mod_pending_count_refresh :: proc() -> int {
	mod_host_ensure_init()
	return mod_pending_count_fast()
}

// Pure read-only structural invariants for mod manifests and mod_host supervisor state.
// Allocates scratch only on context.temp_allocator; performs zero disk I/O and zero mutation.
@(private = "package")
mod_manifest_check :: proc(m: Mod_Manifest) -> string {
	if !mod_id_ok(m.id) do return "invalid manifest id"
	if m.version == "" || len(m.version) > 64 do return "invalid manifest version"
	if m.api != 1 do return "unsupported manifest api"
	if m.name == "" || len(m.name) > 128 do return "invalid manifest name"
	if len(m.description) > 512 do return "manifest description exceeds cap"
	if m.created_by != "user" && m.created_by != "agent" do return "invalid manifest created_by"
	if len(m.claim) > MOD_CLAIM_MAX do return "manifest claim exceeds cap"
	if len(m.metric) > MOD_METRIC_MAX do return "manifest metric exceeds cap"
	if math.is_nan(m.baseline_metric) || math.is_inf(m.baseline_metric, 0) do return "non-finite manifest baseline_metric"
	if m.icon != "" && !mod_icon_ok(m.icon) do return "invalid manifest icon"
	if m.open != "" {
		if _, _, ok := mod_open_parse(m.open); !ok do return "invalid manifest open"
	}
	return mod_contributes_check(m)
}

// What a manifest adds is well formed, points only at its own parts, and asks for the capability
// each part needs, so that the capabilities the user approves say what the mod can do.
@(private = "file")
mod_contributes_check :: proc(m: Mod_Manifest) -> string {
	text_ok :: proc(s: string, cap: int) -> bool {
		if s == "" || len(s) > cap do return false
		for i in 0 ..< len(s) do if s[i] < 0x20 || s[i] == 0x7f do return false
		return true
	}
	if len(m.actions) > MOD_ACTIONS_MAX || len(m.events) > MOD_EVENTS_MAX || len(m.panes) > MOD_PANES_MAX || len(m.link_handlers) > MOD_LINK_HANDLERS_MAX {
		return "too many [[actions]], [[events]], [[panes]] or [[link_handlers]]"
	}
	for a, i in m.actions {
		if !mod_id_ok(a.id) || !mod_id_ok(a.handler) do return "[[actions]]: id and handler must be lower-case names (a-z, 0-9, - and _)"
		if a.label == "" do return fmt.tprintf("[[actions]] %s: label is required", a.id)
		if a.shortcut != "" && !text_ok(a.shortcut, 64) do return fmt.tprintf("[[actions]] %s: invalid shortcut", a.id)
		for b in m.actions[:i] do if b.id == a.id do return fmt.tprintf("[[actions]] %s is declared twice", a.id)
	}
	for e in m.events {
		name := strings.trim_suffix(e, "*")
		ok := len(e) <= 128 && e != ""
		for i in 0 ..< len(name) do switch name[i] {
		case 'a' ..= 'z', '0' ..= '9', '_', '.':
		case: ok = false
		}
		if !ok do return "[[events]]: match must be an event name, or a prefix ending in *"
	}
	if len(m.events) > 0 && .Read_State not_in m.capabilities do return "[[events]] needs the read_state capability"
	for p, i in m.panes {
		if !mod_id_ok(p.id) do return "[[panes]]: id must be a lower-case name (a-z, 0-9, - and _)"
		if p.title == "" do return fmt.tprintf("[[panes]] %s: title is required", p.id)
		for q in m.panes[:i] do if q.id == p.id do return fmt.tprintf("[[panes]] %s is declared twice", p.id)
		switch p.kind {
		case .Gpui:
			if p.command != "" || p.cwd != "" || len(p.args) > 0 do return fmt.tprintf("[[panes]] %s: command, args and cwd are for kind = \"command\"", p.id)
			if !text_ok(p.entry, 512) || !strings.has_prefix(p.entry, "ui/") || !strings.has_suffix(p.entry, ".js") do return fmt.tprintf("[[panes]] %s: entry must be a ui/ script (ui/main.js)", p.id)
			if .Display not_in m.capabilities do return fmt.tprintf("[[panes]] %s needs the display capability", p.id)
		case .Command:
			if p.entry != "" do return fmt.tprintf("[[panes]] %s: entry is for kind = \"gpui\"", p.id)
			if !text_ok(p.command, MOD_PANE_TEXT_MAX) || (p.cwd != "" && !text_ok(p.cwd, MOD_PANE_TEXT_MAX)) do return fmt.tprintf("[[panes]] %s: invalid command or cwd", p.id)
			if len(p.args) > MOD_PANE_ARGS_MAX do return fmt.tprintf("[[panes]] %s: too many args", p.id)
			for a in p.args do if a != "" && !text_ok(a, MOD_PANE_TEXT_MAX) do return fmt.tprintf("[[panes]] %s: invalid args", p.id)
			if .Exec not_in m.capabilities do return fmt.tprintf("[[panes]] %s runs a command: it needs the exec capability", p.id)
		}
	}
	for h, i in m.link_handlers {
		if !mod_id_ok(h.id) do return "[[link_handlers]]: id must be a lower-case name (a-z, 0-9, - and _)"
		for g in m.link_handlers[:i] do if g.id == h.id do return fmt.tprintf("[[link_handlers]] %s is declared twice", h.id)
		if !text_ok(h.pattern, MOD_LINK_PATTERN_MAX) do return fmt.tprintf("[[link_handlers]] %s: invalid pattern", h.id)
		for k := 0; k + 1 < len(h.pattern); k += 1 {
			rest := h.pattern[k:]
			if rest[0] == '\\' {
				if rest[1] >= '1' && rest[1] <= '9' || rest[1] == 'k' do return fmt.tprintf("[[link_handlers]] %s: a pattern has no backreferences", h.id)
				k += 1 // the escaped character
				continue
			}
			for look in ([]string{"(?=", "(?!", "(?<=", "(?<!"}) do if strings.has_prefix(rest, look) do return fmt.tprintf("[[link_handlers]] %s: a pattern has no look-around", h.id)
		}
		if (h.action == "") == (h.pane == "") do return fmt.tprintf("[[link_handlers]] %s: name an action or a pane", h.id)
		found := false
		for a in m.actions do if h.action != "" && a.id == h.action do found = true
		for p in m.panes do if h.pane != "" && p.id == h.pane do found = true
		if !found do return fmt.tprintf("[[link_handlers]] %s: its action or pane is not in this mod.toml", h.id)
	}
	return ""
}

@(private = "package")
mod_host_state_check :: proc() -> string {
	if !mod_host.init {
		if len(mod_host.mods) != 0 || len(mod_host.hosts) != 0 || len(mod_host.reaping) != 0 || len(mod_host.last_action_ts) != 0 {
			return "uninitialized mod_host holds live collections"
		}
	} else {
		if cap := mod_effective_active_agent_cap(); cap > 0 && mod_active_agent_count() > cap do return "active agent mod count exceeds cap"
		for k, r in mod_host.mods {
			if r == nil do return "nil Mod_Record in mod_host.mods"
			if k != r.id || !mod_id_ok(r.id) do return "mod map key/id mismatch or invalid id"
			if len(r.history) > MOD_HISTORY_CAP do return "mod history exceeds cap"
			if r.error_count < 0 || r.error_count_total < 0 || r.use_count < 0 || r.total_ms < 0 do return "negative mod metrics"
			if r.has_approved {
				if err := mod_manifest_check(r.approved.manifest); err != "" do return err
				if r.approved.manifest.id != r.id do return "approved manifest id mismatch"
				if !mod_hex64_ok(r.approved.hash) do return "approved hash not 64-hex"
				if r.approved.hash != mod_snapshot_hash(r.approved.toml_src, r.approved.lua_src, context.temp_allocator, r.approved.ui_src, r.approved.js_src) do return "approved hash digest mismatch"
			}
			if r.has_candidate {
				if err := mod_manifest_check(r.candidate.manifest); err != "" do return err
				if r.candidate.manifest.id != r.id do return "candidate manifest id mismatch"
				if !mod_hex64_ok(r.candidate.hash) do return "candidate hash not 64-hex"
				if r.candidate.hash != mod_snapshot_hash(r.candidate.toml_src, r.candidate.lua_src, context.temp_allocator, r.candidate.ui_src, r.candidate.js_src) do return "candidate hash digest mismatch"
				if r.has_approved && r.candidate.hash == r.approved.hash do return "candidate duplicates approved snapshot"
			}
			st := mod_status(r)
			if r.hold == .Blamed && st != .Disabled_Blame do return "blamed hold status mismatch"
			if r.hold == .Disabled && st != .Disabled do return "disabled hold status mismatch"
			if r.hold != .None {
				if mod_should_run(r) do return "held mod marked runnable"
				if r.host_mode != .None do return "held mod still has host_mode"
			}
			if r.host_mode != .None {
				if !mod_should_run(r) do return "non-runnable mod has host_mode"
				if r.host_mode != mod_host_mode_for_caps(r.approved.manifest.capabilities) do return "mod host_mode violates capability isolation"
			}
		}

		shared_hosts := 0
		seen_host_mods := make(map[string]bool, len(mod_host.mods), context.temp_allocator)
		for h in mod_host.hosts {
			if h.shared {
				shared_hosts += 1
				if shared_hosts > 1 do return "more than one shared display host"
			} else if len(h.mod_ids) > 1 {
				return "isolated host serves multiple mods"
			}
			for id in h.mod_ids {
				if !mod_id_ok(id) do return "invalid mod_id in host proc"
				if seen_host_mods[id] do return "duplicate mod_id across host procs"
				seen_host_mods[id] = true
				if r, ok := mod_host.mods[id]; ok {
					if r.hold != .None do return "held mod still attached to host proc"
					if h.shared && r.has_approved && !mod_is_display_only(r.approved.manifest.capabilities) {
						return "elevated mod placed in shared display host"
					}
				}
			}
		}
	}

	if len(state.mod_actions) > MOD_ACTIONS_MAX do return "registered mod actions exceed cap"
	seen_acts := make(map[string]bool, len(state.mod_actions), context.temp_allocator)
	for act in state.mod_actions {
		if !mod_id_ok(act.mod_id) || !mod_id_ok(act.action_id) do return "invalid mod action identifier"
		if act.title == "" || len(act.title) > MOD_ACTION_TITLE_MAX || len(act.subtitle) > MOD_ACTION_SUBTITLE_MAX {
			return "invalid mod action label length"
		}
		key := fmt.tprintf("%s\x00%s", act.mod_id, act.action_id)
		if seen_acts[key] do return "duplicate mod action"
		seen_acts[key] = true
		if mod_host.init {
			if r, ok := mod_host.mods[act.mod_id]; ok && r.hold != .None {
				return "held mod retains registered action"
			}
		}
	}

	if mod_host.prompt_wait.active {
		if state.mod_prompt.request_id == 0 || state.mod_prompt.request_id != mod_host.prompt_wait.request_id {
			return "active prompt_wait request_id mismatch"
		}
		if !mod_id_ok(mod_host.prompt_wait.mod_id) || state.mod_prompt.mod_id != mod_host.prompt_wait.mod_id {
			return "active prompt_wait mod_id mismatch"
		}
		if state.mod_prompt.kind != .Input && state.mod_prompt.kind != .Pick do return "active prompt has invalid kind"
		if state.mod_prompt.prompt == "" do return "active prompt has empty text"
		if state.mod_prompt.kind == .Pick && (len(state.mod_prompt.items) == 0 || len(state.mod_prompt.items) > MOD_PROMPT_ITEMS_MAX) {
			return "active pick prompt items out of bounds"
		}
		if mod_host.init {
			if r, ok := mod_host.mods[mod_host.prompt_wait.mod_id]; ok && r.hold != .None {
				return "held mod retains active UI prompt"
			}
		}
	} else {
		if state.mod_prompt.request_id != 0 || state.mod_prompt.kind != .None || state.mod_prompt.mod_id != "" || len(state.mod_prompt.items) != 0 {
			return "inactive prompt_wait left stale state.mod_prompt"
		}
	}
	return ""
}

@(private = "file")
mod_manifest_free :: proc(m: ^Mod_Manifest) {
	a := runtime.heap_allocator()
	delete(m.id, a)
	delete(m.version, a)
	delete(m.name, a)
	delete(m.description, a)
	delete(m.created_by, a)
	delete(m.claim, a)
	delete(m.metric, a)
	delete(m.icon, a)
	delete(m.open, a)
	for x in m.actions {
		for v in ([]string{x.id, x.label, x.shortcut, x.description, x.handler}) do delete(v, a)
	}
	delete(m.actions, a)
	mod_strings_free(m.events, a)
	for x in m.panes {
		for v in ([]string{x.id, x.title, x.entry, x.command, x.cwd}) do delete(v, a)
		mod_strings_free(x.args, a)
	}
	delete(m.panes, a)
	for x in m.link_handlers {
		for v in ([]string{x.id, x.pattern, x.action, x.pane}) do delete(v, a)
	}
	delete(m.link_handlers, a)
	m^ = {}
}

@(private = "file")
mod_strings_clone :: proc(items: []string, allocator: runtime.Allocator) -> []string {
	out := make([]string, len(items), allocator)
	for v, i in items do out[i] = strings.clone(v, allocator)
	return out
}

@(private = "file")
mod_strings_free :: proc(items: []string, allocator: runtime.Allocator) {
	for v in items do delete(v, allocator)
	delete(items, allocator)
}

@(private = "file")
mod_manifest_clone :: proc(m: Mod_Manifest, allocator := context.allocator) -> Mod_Manifest {
	actions := make([]Mod_Manifest_Action, len(m.actions), allocator)
	for x, i in m.actions do actions[i] = {
		id          = strings.clone(x.id, allocator),
		label       = strings.clone(x.label, allocator),
		shortcut    = strings.clone(x.shortcut, allocator),
		description = strings.clone(x.description, allocator),
		handler     = strings.clone(x.handler, allocator),
	}
	panes := make([]Mod_Pane, len(m.panes), allocator)
	for x, i in m.panes do panes[i] = {
		id        = strings.clone(x.id, allocator),
		title     = strings.clone(x.title, allocator),
		kind      = x.kind,
		entry     = strings.clone(x.entry, allocator),
		command   = strings.clone(x.command, allocator),
		cwd       = strings.clone(x.cwd, allocator),
		args      = mod_strings_clone(x.args, allocator),
		placement = x.placement,
	}
	links := make([]Mod_Link_Handler, len(m.link_handlers), allocator)
	for x, i in m.link_handlers do links[i] = {
		id      = strings.clone(x.id, allocator),
		pattern = strings.clone(x.pattern, allocator),
		action  = strings.clone(x.action, allocator),
		pane    = strings.clone(x.pane, allocator),
	}
	return Mod_Manifest{
		id              = strings.clone(m.id, allocator),
		version         = strings.clone(m.version, allocator),
		api             = m.api,
		name            = strings.clone(m.name, allocator),
		description     = strings.clone(m.description, allocator),
		created_by      = strings.clone(m.created_by, allocator),
		claim           = strings.clone(m.claim, allocator),
		metric          = strings.clone(m.metric, allocator),
		baseline_metric = m.baseline_metric,
		enabled         = m.enabled,
		capabilities    = m.capabilities,
		icon            = strings.clone(m.icon, allocator),
		open            = strings.clone(m.open, allocator),
		actions         = actions,
		events          = mod_strings_clone(m.events, allocator),
		panes           = panes,
		link_handlers   = links,
	}
}

@(private = "file")
mod_snapshot_free :: proc(s: ^Mod_Snapshot) {
	a := runtime.heap_allocator()
	mod_manifest_free(&s.manifest)
	delete(s.toml_src, a)
	delete(s.lua_src, a)
	delete(s.js_src, a)
	delete(s.ui_src, a)
	delete(s.hash, a)
	s^ = {}
}

@(private = "file")
mod_record_get_or_create :: proc(id: string) -> ^Mod_Record {
	if r, ok := mod_host.mods[id]; ok do return r
	a := runtime.heap_allocator()
	r := new(Mod_Record, a)
	r.id = strings.clone(id, a)
	r.history = make([dynamic]string, 0, 4, a)
	r.baseline_metric = -1
	r.current_metric = -1
	mod_host.mods[strings.clone(id, a)] = r
	return r
}

@(private = "file")
mod_record_free :: proc(r: ^Mod_Record) {
	if r == nil do return
	a := runtime.heap_allocator()
	delete(r.id, a)
	delete(r.dir, a)
	if r.has_approved do mod_snapshot_free(&r.approved)
	if r.has_candidate do mod_snapshot_free(&r.candidate)
	delete(r.disk_error, a)
	delete(r.last_error, a)
	for h in r.history do delete(h, a)
	delete(r.history)
	delete(r.prev_manifest_toml, a)
	delete(r.prev_init_lua, a)
	delete(r.prev_worker_js, a)
	free(r, a)
}

@(private = "file")
mod_host_terminate_pid :: proc(pid: i32) {
	if pid <= 0 do return
	posix.kill(posix.pid_t(pid), .SIGTERM)
	st: i32
	r := posix.waitpid(posix.pid_t(pid), &st, {.NOHANG})
	if r == 0 {
		append(&mod_host.reaping, Mod_Reap_Entry{pid = pid, killed_at = time.tick_now()})
	}
}

@(private = "file")
mod_host_reap_pending :: proc() {
	if !mod_host.init || len(mod_host.reaping) == 0 do return
	now := time.tick_now()
	i := 0
	for i < len(mod_host.reaping) {
		e := &mod_host.reaping[i]
		st: i32
		r := posix.waitpid(posix.pid_t(e.pid), &st, {.NOHANG})
		if r == posix.pid_t(e.pid) || (r < 0 && posix.errno() == .ECHILD) {
			ordered_remove(&mod_host.reaping, i)
			continue
		}
		if time.tick_diff(e.killed_at, now) >= MOD_REAP_KILL_AFTER {
			posix.kill(posix.pid_t(e.pid), .SIGKILL)
			r2 := posix.waitpid(posix.pid_t(e.pid), &st, {.NOHANG})
			if r2 == posix.pid_t(e.pid) || (r2 < 0 && posix.errno() == .ECHILD) {
				ordered_remove(&mod_host.reaping, i)
				continue
			}
		}
		i += 1
	}
}

mod_host_stop_all :: proc() {
	if !mod_host.init do return
	if mod_host.metrics_dirty {
		mod_state_save()
	}
	a := runtime.heap_allocator()
	for &h in mod_host.hosts {
		if h.keepalive_fd >= 0 {
			posix.close(h.keepalive_fd)
			h.keepalive_fd = -1
		}
		if h.pid > 0 {
			mod_host_terminate_pid(h.pid)
		}
		for id in h.mod_ids do delete(id, a)
		delete(h.mod_ids)
	}
	clear(&mod_host.hosts)
	for _, r in mod_host.mods {
		r.host_pid = 0
	}
	mod_prompt_cancel_for_mod("")
}

// Pauses all running mod hosts without losing approved/hold state so unpausing restores them.
mod_host_pause_all :: proc() {
	mod_host_ensure_init()
	mod_host_stop_all()
	for id, r in mod_host.mods {
		socket_revoke_mod_token(id)
		r.host_mode = .None
	}
	mod_actions_clear_all()
}

// Resumes mods when mods_active() becomes true (after pause, crash-pause, or enabling master switch).
mod_host_resume :: proc() {
	mod_host_ensure_init()
	if !mods_active() do return
	if len(mod_host.mods) == 0 {
		mod_host_scan_disk()
	}
	mod_host_reconcile()
}

// Resets all in-memory mod host state (used by unit tests and shutdown).
mod_host_reset :: proc(dir_override := "", no_spawn := false) {
	mod_exec_shutdown()
	mod_host_stop_all()
	a := runtime.heap_allocator()
	if mod_host.init {
		for k, r in mod_host.mods {
			socket_revoke_mod_token(k)
			mod_record_free(r)
			delete(k, a)
		}
		for e in mod_host.reaping {
			if e.pid > 0 {
				posix.kill(posix.pid_t(e.pid), .SIGKILL)
				st: i32
				_ = posix.waitpid(posix.pid_t(e.pid), &st, {.NOHANG})
			}
		}
		for k, _ in mod_host.last_action_ts do delete(k, a)
		clear(&mod_host.mods)
		delete(mod_host.mods)
		delete(mod_host.hosts)
		delete(mod_host.reaping)
		delete(mod_host.last_action_ts)
		// nil, not left pointing at freed memory: code that reads them before the next init
		// (mod_list, the atlas view) iterates nothing, as before the first init
		mod_host.mods, mod_host.hosts, mod_host.reaping, mod_host.last_action_ts = nil, nil, nil, nil
		mod_host.init = false
	}
	mod_host.state_corrupt = false
	delete(mod_host.dir_override, a)
	mod_host.dir_override = dir_override != "" ? strings.clone(dir_override, a) : ""
	delete(mod_host.bin_override, a)
	mod_host.bin_override = ""
	mod_host.no_spawn = no_spawn
	mod_host.test_window_present = false
	mod_host.test_window_set = false
	delete(mod_host.prompt_wait.mod_id, a)
	mod_host.prompt_wait = {}
	mod_host.metrics_dirty = false
	mod_host.last_metrics_save = {}
	mod_actions_clear_all()
	mod_prompt_clear_state()
}

mod_host_set_bin_override :: proc(path: string) {
	a := runtime.heap_allocator()
	delete(mod_host.bin_override, a)
	mod_host.bin_override = path != "" ? strings.clone(path, a) : ""
}

mod_host_set_test_window :: proc(present: bool) {
	mod_host.test_window_set = true
	mod_host.test_window_present = present
}

mod_base_dir :: proc(allocator := context.temp_allocator) -> string {
	if mod_host.dir_override != "" {
		return strings.clone(strings.trim_right(mod_host.dir_override, "/"), allocator)
	}
	if home_root != "" {
		return strings.clone(strings.trim_right(home_root, "/"), allocator)
	}
	d := strings.trim_right(data_dir(context.temp_allocator), "/")
	if d == "" do return ""
	return strings.clone(d, allocator)
}

mod_mods_dir :: proc(allocator := context.temp_allocator) -> string {
	base := mod_base_dir(context.temp_allocator)
	if base == "" do return ""
	return fmt.aprintf("%s/mods", base, allocator = allocator)
}

mod_state_path :: proc(allocator := context.temp_allocator) -> string {
	base := mod_base_dir(context.temp_allocator)
	if base == "" do return ""
	return fmt.aprintf("%s/%s", base, MOD_STATE_FILE, allocator = allocator)
}

// Strips ASCII control chars, newlines, and Unicode bidi overrides (U+202A..U+202E, U+2066..U+2069).
mod_sanitize_label :: proc(s: string, max_bytes: int, allocator := context.temp_allocator) -> string {
	if s == "" do return ""
	b := strings.builder_make(context.temp_allocator)
	for r in s {
		if r < 0x20 || r == 0x7f || r == 0x2028 || r == 0x2029 {
			strings.write_byte(&b, ' ')
			continue
		}
		if (r >= 0x202A && r <= 0x202E) || (r >= 0x2066 && r <= 0x2069) || r == 0x200E || r == 0x200F {
			continue
		}
		strings.write_rune(&b, r)
	}
	trimmed := strings.trim_space(strings.to_string(b))
	cut := cut_utf8(trimmed, max_bytes)
	return allocator == context.temp_allocator ? cut : strings.clone(cut, allocator)
}

// ---- strict zero-dependency mod.toml parser (shared scanner in toml.odin) ----

// Parses and strictly validates a mod.toml manifest.
// Rejects unknown keys, unknown capabilities, invalid mod_id, bad api version,
// invalid created_by, or mismatched expected_id (dir name).
mod_manifest_parse :: proc(toml_src: string, expected_id := "", allocator := context.temp_allocator) -> (out: Mod_Manifest, ok: bool, err: string) {
	if len(toml_src) == 0 || len(toml_src) > MOD_MANIFEST_MAX {
		return {}, false, "mod.toml is empty or exceeds size limit"
	}
	if strings.index_byte(toml_src, 0) >= 0 {
		return {}, false, "mod.toml contains NUL byte"
	}

	out.enabled = true
	out.created_by = "user"
	out.baseline_metric = -1
	seen := make(map[string]bool, 16, context.temp_allocator)
	has_id, has_ver, has_api := false, false, false
	actions := make([dynamic]Mod_Manifest_Action, context.temp_allocator)
	events := make([dynamic]string, context.temp_allocator)
	panes := make([dynamic]Mod_Pane, context.temp_allocator)
	links := make([dynamic]Mod_Link_Handler, context.temp_allocator)
	section := "" // "": the mod's own keys, else the [[section]] whose last element the keys are for
	section_seen: map[string]bool

	it := parsers.toml_scan_iter_init(toml_src, allocator = context.temp_allocator)
	for ev in parsers.toml_scan_next(&it, context.temp_allocator) {
		switch ev.kind {
		case .Table:
			if len(ev.header.parts) == 1 && !ev.header.parts[0].quoted {
				name := ev.header.parts[0].value
				if !ev.header.is_array && name == "mod" {
					section = ""
					continue
				}
				if ev.header.is_array {
					section_seen = make(map[string]bool, 8, context.temp_allocator)
					section = name
					switch name {
					case "actions":
						append(&actions, Mod_Manifest_Action{})
						continue
					case "events":
						append(&events, "")
						continue
					case "panes":
						append(&panes, Mod_Pane{})
						continue
					case "link_handlers":
						append(&links, Mod_Link_Handler{})
						continue
					}
				}
			}
			return {}, false, fmt.tprintf("unsupported TOML section %q", ev.raw)
		case .Malformed:
			return {}, false, fmt.tprintf("malformed line in mod.toml: %q", cut_utf8(ev.raw, 40))
		case .Key_Value:
		}

		key, val := ev.key, ev.value
		if section != "" {
			if key in section_seen do return {}, false, fmt.tprintf("duplicate key %q in [[%s]]", key, section)
			section_seen[key] = true
			known := false
			switch section {
			case "actions":       known = mod_action_key(&actions[len(actions) - 1], key, ev)
			case "events":        if key == "match" && ev.is_string do events[len(events) - 1], known = val, true
			case "panes":         known = mod_pane_key(&panes[len(panes) - 1], key, ev)
			case "link_handlers": known = mod_link_key(&links[len(links) - 1], key, ev)
			}
			if !known do return {}, false, fmt.tprintf("unknown key or invalid value: %q in [[%s]]", key, section)
			continue
		}
		if key in seen do return {}, false, fmt.tprintf("duplicate key %q in mod.toml", key)
		seen[key] = true

		switch key {
		case "id":
			if !ev.is_string || !mod_id_ok(val) do return {}, false, "invalid mod id in mod.toml"
			out.id = val
			has_id = true
		case "version":
			if !ev.is_string || val == "" || len(val) > 64 do return {}, false, "invalid version in mod.toml"
			out.version = val
			has_ver = true
		case "api":
			if ev.is_string {
				if val != "1" do return {}, false, "unsupported api version (expected 1)"
				out.api = 1
			} else {
				n, nok := strconv.parse_int(val, 10)
				if !nok || n != 1 do return {}, false, "unsupported api version (expected 1)"
				out.api = n
			}
			has_api = true
		case "name":
			if !ev.is_string || len(val) > 128 do return {}, false, "invalid name in mod.toml"
			out.name = mod_sanitize_label(val, 128, context.temp_allocator)
		case "description":
			if !ev.is_string || len(val) > 512 do return {}, false, "invalid description in mod.toml"
			out.description = mod_sanitize_label(val, 512, context.temp_allocator)
		case "created_by":
			if !ev.is_string || (val != "user" && val != "agent") do return {}, false, "created_by must be \"user\" or \"agent\""
			out.created_by = val
		case "claim":
			if !ev.is_string || len(val) > MOD_CLAIM_MAX do return {}, false, "invalid claim in mod.toml"
			out.claim = mod_sanitize_label(val, MOD_CLAIM_MAX, context.temp_allocator)
		case "metric":
			if !ev.is_string || len(val) > MOD_METRIC_MAX do return {}, false, "invalid metric in mod.toml"
			out.metric = mod_sanitize_label(val, MOD_METRIC_MAX, context.temp_allocator)
		case "baseline_metric":
			if ev.is_string do return {}, false, "baseline_metric must be a finite non-negative number"
			fv, fok := strconv.parse_f64(val)
			if !fok || math.is_nan(fv) || math.is_inf(fv, 0) || fv < 0 {
				return {}, false, "baseline_metric must be a finite non-negative number"
			}
			out.baseline_metric = fv
		case "enabled":
			if ev.is_string do return {}, false, "enabled must be true or false"
			if val == "true" do out.enabled = true
			else if val == "false" do out.enabled = false
			else do return {}, false, "enabled must be true or false"
		case "capabilities":
			if ev.is_string do return {}, false, "invalid capabilities array in mod.toml"
			arr, aok := parsers.toml_parse_string_array(val, context.temp_allocator)
			if !aok do return {}, false, "invalid capabilities array in mod.toml"
			caps: Mod_Caps
			for cn in arr {
				cap, cok := mod_cap_from_name(cn)
				if !cok do return {}, false, fmt.tprintf("unknown capability %q in mod.toml", cn)
				caps += {cap}
			}
			out.capabilities = caps
		case "icon":
			if !ev.is_string || !mod_icon_ok(val) do return {}, false, "icon must be one of Deckhand's icon names (docs/GUIDE.md, Mods and capabilities)"
			out.icon = val
		case "open":
			if !ev.is_string do return {}, false, "invalid open in mod.toml"
			if _, _, pok := mod_open_parse(val); !pok {
				return {}, false, "open must be details, action:<action id>, service:<name> or url:<http(s)://127.0.0.1, localhost or [::1] with a port from 1024>"
			}
			out.open = val
		case:
			return {}, false, fmt.tprintf("unknown key %q in mod.toml", key)
		}
	}
	if it.failed do return {}, false, "malformed value in mod.toml"

	if !has_id do return {}, false, "mod.toml missing required key \"id\""
	if !has_ver do return {}, false, "mod.toml missing required key \"version\""
	if !has_api do return {}, false, "mod.toml missing required key \"api\""
	if expected_id != "" && out.id != expected_id {
		return {}, false, fmt.tprintf("mod.toml id %q does not match directory name %q", out.id, expected_id)
	}
	if out.name == "" do out.name = out.id
	for &x in actions do if x.handler == "" do x.handler = x.id
	out.actions, out.events, out.panes, out.link_handlers = actions[:], events[:], panes[:], links[:]
	if why := mod_contributes_check(out); why != "" do return {}, false, why

	if allocator != context.temp_allocator {
		out = mod_manifest_clone(out, allocator)
	}
	return out, true, ""
}

// One key of a [[actions]], [[panes]] or [[link_handlers]] element: false for a key it does not have or
// a value of the wrong type (mod_contributes_check judges the values).
@(private = "file")
mod_action_key :: proc(x: ^Mod_Manifest_Action, key: string, ev: parsers.Toml_Event) -> bool {
	if !ev.is_string do return false
	switch key {
	case "id":          x.id = ev.value
	case "label":       x.label = mod_sanitize_label(ev.value, MOD_ACTION_TITLE_MAX)
	case "shortcut":    x.shortcut = ev.value
	case "description": x.description = mod_sanitize_label(ev.value, MOD_ACTION_SUBTITLE_MAX)
	case "handler":     x.handler = ev.value
	case:               return false
	}
	return true
}

@(private = "file")
mod_pane_key :: proc(x: ^Mod_Pane, key: string, ev: parsers.Toml_Event) -> bool {
	if key == "args" {
		ok: bool
		if !ev.is_string do x.args, ok = parsers.toml_parse_string_array(ev.value, context.temp_allocator)
		return ok
	}
	if !ev.is_string do return false
	switch key {
	case "id":      x.id = ev.value
	case "title":   x.title = mod_sanitize_label(ev.value, MOD_ACTION_TITLE_MAX)
	case "entry":   x.entry = ev.value
	case "command": x.command = ev.value
	case "cwd":     x.cwd = ev.value
	case "kind":
		for k in Mod_Pane_Kind do if enum_wire_name(k) == ev.value {
			x.kind = k
			return true
		}
		return false
	case "placement":
		for k in Mod_Pane_Placement do if enum_wire_name(k) == ev.value {
			x.placement = k
			return true
		}
		return false
	case: return false
	}
	return true
}

@(private = "file")
mod_link_key :: proc(x: ^Mod_Link_Handler, key: string, ev: parsers.Toml_Event) -> bool {
	if !ev.is_string do return false
	switch key {
	case "id":      x.id = ev.value
	case "pattern": x.pattern = ev.value
	case "action":  x.action = ev.value
	case "pane":    x.pane = ev.value
	case:           return false
	}
	return true
}

// ---- safe symlink-proof mod directory I/O ----

@(private = "file")
mod_open_dir_checked :: proc(mods_root, mod_id: string) -> (dir_fd: posix.FD, canon_dir: string, ok: bool, err: string) {
	if !mod_id_ok(mod_id) do return -1, "", false, "invalid mod_id"
	root_canon := real_path(mods_root)
	if root_canon == "" do return -1, "", false, "mods directory missing"
	dir_path := fmt.tprintf("%s/%s", strings.trim_right(root_canon, "/"), mod_id)
	cdir := strings.clone_to_cstring(dir_path, context.temp_allocator)
	fd := posix.open(cdir, {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if fd < 0 {
		e := posix.errno()
		if e == .ELOOP do return -1, "", false, "mod directory symlink refused"
		if e == .ENOENT do return -1, "", false, "mod directory not found"
		return -1, "", false, "cannot open mod directory"
	}
	real := fd_real_path(fd)
	prefix := fmt.tprintf("%s/", strings.trim_right(root_canon, "/"))
	if real == "" || !strings.has_prefix(real, prefix) || real != dir_path {
		posix.close(fd)
		return -1, "", false, "mod directory escapes mods root"
	}
	return fd, real, true, ""
}

@(private = "file")
mod_read_file_in_dir :: proc(dir_fd: posix.FD, name: string, max_bytes: int, allocator := context.temp_allocator) -> (body: string, ok: bool, err: string) {
	if name == "" || strings.contains_any(name, "/\\") || strings.index_byte(name, 0) >= 0 {
		return "", false, "invalid filename"
	}
	r := fsio_read_at(dir_fd, name, {
		max_bytes    = max_bytes,
		nofollow     = true,
		check_growth = true,
	}, allocator)
	switch r.err {
	case .None:        return r.text, true, ""
	case .Symlink:     return "", false, fmt.tprintf("symlink refused: %s", name)
	case .Missing:
		if r.errno == .ENOENT do return "", false, fmt.tprintf("missing %s", name)
		return "", false, fmt.tprintf("cannot open %s", name)
	case .Not_Regular: return "", false, fmt.tprintf("%s is not a regular file", name)
	case .Too_Large:   return "", false, fmt.tprintf("%s exceeds size limit", name)
	case .Changed:     return "", false, fmt.tprintf("%s changed while reading", name)
	case .Uid_Mismatch, .Hard_Linked, .Refused, .Io_Error:
		if !r.stat_ok do return "", false, fmt.tprintf("cannot open %s", name)
		return "", false, fmt.tprintf("cannot read %s", name)
	}
	return "", false, fmt.tprintf("cannot read %s", name)
}

MOD_UI_DIR :: "ui"
MOD_UI_FILES_MAX :: 256
MOD_UI_TOTAL_MAX :: 4 * 1024 * 1024
MOD_UI_DEPTH_MAX :: 6

// A mod's UI files (its ui/ folder: the window's UI bridge loads them, ui_host_bridge.odin) as
// the one blob its approval hash covers: every .js and .lua file under ui/ (folders to MOD_UI_DEPTH_MAX,
// dot names skipped), sorted by path, each "<len(path)>:<path><len(body)>:<body>". No ui/ folder:
// "" (the hash a mod without UI files always had). Every open is O_NOFOLLOW from the mod's own
// folder fd down: a link anywhere under ui/ is refused, as package_load.odin refuses it.
@(private = "file")
mod_ui_read :: proc(dir_fd: posix.FD, allocator := context.temp_allocator) -> (blob: string, ok: bool, err: string) {
	fd := posix.openat(dir_fd, MOD_UI_DIR, {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if fd < 0 {
		#partial switch posix.errno() {
		case .ENOENT: return "", true, ""
		case .ELOOP:  return "", false, "symlink refused: ui"
		case .ENOTDIR: return "", false, "ui is not a folder"
		}
		return "", false, "cannot open ui"
	}
	files := make([dynamic][2]string, context.temp_allocator)
	total := 0
	if werr := mod_ui_walk(fd, MOD_UI_DIR, 0, &files, &total); werr != "" do return "", false, werr
	if len(files) == 0 do return "", true, ""
	slice.sort_by(files[:], proc(a, b: [2]string) -> bool {return a[0] < b[0]})
	b := strings.builder_make(allocator)
	for f in files do fmt.sbprintf(&b, "%d:%s%d:%s", len(f[0]), f[0], len(f[1]), f[1])
	return strings.to_string(b), true, ""
}

// The .js and .lua files under the folder fd (taken: closed here), named rel/<name>, into files (temp).
@(private = "file")
mod_ui_walk :: proc(fd: posix.FD, rel: string, depth: int, files: ^[dynamic][2]string, total: ^int) -> string {
	d := posix.fdopendir(fd)
	if d == nil {
		posix.close(fd)
		return fmt.tprintf("cannot read %s", rel)
	}
	defer posix.closedir(d)
	if depth > MOD_UI_DEPTH_MAX do return fmt.tprintf("%s: folders nested too deeply", rel)
	names := make([dynamic]string, context.temp_allocator)
	for {
		e := posix.readdir(d)
		if e == nil do break
		n := strings.clone(string(cstring(raw_data(e.d_name[:]))), context.temp_allocator)
		if strings.has_prefix(n, ".") do continue
		append(&names, n)
	}
	slice.sort(names[:])
	for n in names {
		child := fmt.tprintf("%s/%s", rel, n)
		cn := strings.clone_to_cstring(n, context.temp_allocator)
		st: posix.stat_t
		if posix.fstatat(fd, cn, &st, {.SYMLINK_NOFOLLOW}) != .OK do return fmt.tprintf("cannot stat %s", child)
		switch {
		case posix.S_ISLNK(st.st_mode):
			return fmt.tprintf("symlink refused: %s", child)
		case posix.S_ISDIR(st.st_mode):
			sub := posix.openat(fd, cn, {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
			if sub < 0 do return fmt.tprintf("cannot open %s", child)
			if err := mod_ui_walk(sub, child, depth + 1, files, total); err != "" do return err
		case posix.S_ISREG(st.st_mode) && (strings.has_suffix(n, ".js") || strings.has_suffix(n, ".lua")):
			body, ok, err := mod_read_file_in_dir(fd, n, MOD_SCRIPT_MAX)
			if !ok do return fmt.tprintf("%s: %s", child, err)
			if strings.index_byte(body, 0) >= 0 || !utf8.valid_string(body) do return fmt.tprintf("%s: not UTF-8 text", child)
			total^ += len(body)
			if len(files) >= MOD_UI_FILES_MAX || total^ > MOD_UI_TOTAL_MAX do return "ui: too many or too large files"
			append(files, [2]string{child[len(MOD_UI_DIR) + 1:], body})
		}
	}
	return ""
}

// mod_ui_read's blob back into its files ({path under ui/, source}, temp; slices of blob).
mod_ui_files :: proc(blob: string) -> (files: [][2]string, ok: bool) {
	out := make([dynamic][2]string, context.temp_allocator)
	rest := blob
	field :: proc(rest: ^string) -> (string, bool) {
		colon := strings.index_byte(rest^, ':')
		if colon <= 0 do return "", false
		n, nok := strconv.parse_int(rest[:colon], 10)
		if !nok || n < 0 || colon + 1 + n > len(rest^) do return "", false
		v := rest[colon + 1:colon + 1 + n]
		rest^ = rest[colon + 1 + n:]
		return v, true
	}
	for len(rest) > 0 {
		path, pok := field(&rest)
		body, bok := field(&rest)
		if !pok || !bok do return nil, false
		append(&out, [2]string{path, body})
	}
	return out[:], true
}

@(private = "file")
mod_write_file_atomic :: proc(dir_path, name, body: string) -> (ok: bool, err: string) {
	if name == "" || strings.contains_any(name, "/\\") do return false, "invalid filename"
	full := fmt.tprintf("%s/%s", strings.trim_right(dir_path, "/"), name)
	mod_host.tmp_seq += 1
	werr, _ := fsio_write_atomic_string(full, body, {check_target_regular = true, dot_prefix = true})
	if werr != .None {
		switch werr {
		case .Target_Not_Regular: return false, fmt.tprintf("refusing non-regular file %s", name)
		case .Open_Failed:        return false, fmt.tprintf("cannot create temp file for %s", name)
		case .None, .In_Snapshot, .Mkdir_Failed, .Write_Failed, .Chmod_Failed, .Sync_Failed, .Rename_Failed:
			return false, fmt.tprintf("cannot write %s", name)
		}
	}
	return true, ""
}

// Creates a private 0600 temp file, unlinks it immediately, writes `data`, seeks to 0,
// and returns the open FD (with FD_CLOEXEC set; caller clears FD_CLOEXEC before fork).
// Avoids OS pipe buffer limits and SIGPIPE deadlocks while leaving nothing on disk.
@(private)
mod_create_mem_file_fd :: proc(data: string) -> (fd: posix.FD, ok: bool) {
	dir := mod_base_dir(context.temp_allocator)
	if dir == "" || !os.is_dir(dir) {
		dir = "/tmp"
	}
	mod_host.tmp_seq += 1
	path := fmt.tprintf("%s/.mod-mem-%d-%d-%d", strings.trim_right(dir, "/"), posix.getpid(), time.now()._nsec % 1_000_000_000, mod_host.tmp_seq)
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	fd = posix.open(cpath, {.RDWR, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, {.IRUSR, .IWUSR})
	if fd < 0 {
		// Fallback to /tmp if base_dir wasn't writable
		if dir != "/tmp" {
			mod_host.tmp_seq += 1
			path = fmt.tprintf("/tmp/.mod-mem-%d-%d-%d", posix.getpid(), time.now()._nsec % 1_000_000_000, mod_host.tmp_seq)
			cpath = strings.clone_to_cstring(path, context.temp_allocator)
			fd = posix.open(cpath, {.RDWR, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, {.IRUSR, .IWUSR})
		}
		if fd < 0 do return -1, false
	}
	posix.unlink(cpath)

	rest := transmute([]u8)data
	for len(rest) > 0 {
		n := posix.write(fd, raw_data(rest), uint(len(rest)))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			posix.close(fd)
			return -1, false
		}
		rest = rest[n:]
	}
	if posix.lseek(fd, 0, .SET) < 0 {
		posix.close(fd)
		return -1, false
	}
	return fd, true
}

mod_validate_source :: proc(name, src: string) -> string {
	if len(src) == 0 do return fmt.tprintf("%s is empty", name)
	if len(src) > MOD_SCRIPT_MAX do return fmt.tprintf("%s exceeds 256 KiB limit", name)
	if strings.index_byte(src, 0) >= 0 do return fmt.tprintf("%s contains NUL byte", name)
	if !utf8.valid_string(src) do return fmt.tprintf("%s must be valid UTF-8", name)
	return ""
}

mod_validate_lua_source :: proc(src: string) -> string {
	if why := mod_validate_source(MOD_ENTRY_FILE, src); why != "" do return why
	if len(src) >= 4 && src[0] == 0x1b && src[1] == 'L' && src[2] == 'u' && src[3] == 'a' {
		return "binary Lua bytecode is refused"
	}
	return ""
}

// Computes the 64-hex SHA-256 content hash of a mod snapshot:
// SHA-256("deckhand-mod-v1\x00" || len(toml) || ":" || toml || "\x00" || len(lua) || ":" || lua
//         [|| "\x00worker\x00" || len(js) || ":" || js, only when it has worker/main.js]
//         [|| "\x00ui\x00" || ui, only when the mod has ui/ files: a mod without any hashes as before])
mod_snapshot_hash :: proc(toml_src, lua_src: string, allocator := context.temp_allocator, ui_src := "", js_src := "") -> string {
	ctx: hash.Context
	hash.init(&ctx, .SHA256)
	hdr := "deckhand-mod-v1\x00"
	hash.update(&ctx, transmute([]u8)hdr)
	tlen := fmt.tprintf("%d:", len(toml_src))
	hash.update(&ctx, transmute([]u8)tlen)
	hash.update(&ctx, transmute([]u8)toml_src)
	nul := [1]u8{0}
	hash.update(&ctx, nul[:])
	llen := fmt.tprintf("%d:", len(lua_src))
	hash.update(&ctx, transmute([]u8)llen)
	hash.update(&ctx, transmute([]u8)lua_src)
	if js_src != "" {
		worker_tag := fmt.tprintf("\x00worker\x00%d:", len(js_src))
		hash.update(&ctx, transmute([]u8)worker_tag)
		hash.update(&ctx, transmute([]u8)js_src)
	}
	if ui_src != "" {
		ui_tag := "\x00ui\x00"
		hash.update(&ctx, transmute([]u8)ui_tag)
		hash.update(&ctx, transmute([]u8)ui_src)
	}
	sum: [32]u8
	hash.final(&ctx, sum[:])
	return strings.clone(string(hex.encode(sum[:], context.temp_allocator)), allocator)
}

// Validates and constructs an immutable Mod_Snapshot from raw bytes.
// ui_src: the mod's ui/ files (mod_ui_read's blob; a proposal's bytes carry none: its caller
// passes the approved ones, or for a mod with no approved version the ones on disk).
mod_snapshot_from_bytes :: proc(id, toml_src, lua_src: string, check_syntax: bool, a: runtime.Allocator, ui_src := "", js_src := "") -> (snap: Mod_Snapshot, ok: bool, err: string) {
	if !mod_id_ok(id) do return {}, false, "invalid mod_id"
	if js_src != "" && lua_src != "" do return {}, false, "a mod has worker/main.js or init.lua, not both"
	if js_src != "" {
		if why := mod_validate_source(MOD_WORKER_FILE, js_src); why != "" do return {}, false, why
	}
	if lua_src != "" {
		if lerr := mod_validate_lua_source(lua_src); lerr != "" do return {}, false, lerr
	}
	m, mok, merr := mod_manifest_parse(toml_src, expected_id = id, allocator = context.temp_allocator)
	if !mok do return {}, false, merr
	if js_src == "" && lua_src == "" && ui_src == "" && len(m.panes) == 0 {
		return {}, false, "this mod does nothing: it has no worker/main.js, no ui/ files and no [[panes]]"
	}
	ui_files, _ := mod_ui_files(ui_src)
	for p in m.panes do if p.kind == .Gpui {
		found := false
		for f in ui_files do if f[0] == p.entry[len("ui/"):] do found = true
		if !found do return {}, false, fmt.tprintf("[[panes]] %s: %s is not in the mod's folder", p.id, p.entry)
	}
	if check_syntax && (js_src != "" || lua_src != "") {
		if sok, serr := mod_check_syntax_bytes(js_src != "" ? js_src : lua_src, js_src != ""); !sok {
			return {}, false, serr
		}
	}
	snap = Mod_Snapshot{
		manifest = mod_manifest_clone(m, a),
		toml_src = strings.clone(toml_src, a),
		lua_src  = strings.clone(lua_src, a),
		js_src   = strings.clone(js_src, a),
		ui_src   = strings.clone(ui_src, a),
		hash     = mod_snapshot_hash(toml_src, lua_src, a, ui_src, js_src),
	}
	return snap, true, ""
}

// The mod's ui/ files on disk now (mod_ui_read's blob; "" without a folder or ui/ yet): for a
// proposal of a mod with no approved version, which writes only mod.toml and the worker and waits
// for an approval that covers these too.
mod_ui_on_disk :: proc(id: string) -> (blob: string, err: string) {
	root := mod_mods_dir(context.temp_allocator)
	if root == "" do return "", ""
	fd, _, ok, why := mod_open_dir_checked(root, id)
	if !ok do return "", why == "mod directory not found" || why == "mods directory missing" ? "" : why
	defer posix.close(fd)
	ui, uok, uerr := mod_ui_read(fd)
	if !uok do return "", uerr
	return ui, ""
}

// The bytes the approval covers, as they are in an open mod folder (temp). "" for a worker it does not
// have; an empty worker file is an error, not a mod without one.
@(private = "file")
Mod_Disk :: struct {
	toml, lua, js, ui: string,
}

@(private = "file")
mod_disk_read :: proc(dir_fd: posix.FD) -> (d: Mod_Disk, err: string) {
	exists :: proc(dir_fd: posix.FD, name: cstring) -> bool {
		st: posix.stat_t
		return posix.fstatat(dir_fd, name, &st, {.SYMLINK_NOFOLLOW}) == .OK
	}
	ok: bool
	if d.toml, ok, err = mod_read_file_in_dir(dir_fd, MOD_MANIFEST_FILE, MOD_MANIFEST_MAX); !ok do return
	if exists(dir_fd, MOD_ENTRY_FILE) {
		if d.lua, ok, err = mod_read_file_in_dir(dir_fd, MOD_ENTRY_FILE, MOD_SCRIPT_MAX); !ok do return
		if d.lua == "" do return d, "init.lua is empty"
	}
	if exists(dir_fd, MOD_WORKER_DIR) {
		wfd := posix.openat(dir_fd, MOD_WORKER_DIR, {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
		if wfd < 0 do return d, "worker is not a folder"
		defer posix.close(wfd)
		if exists(wfd, "main.js") {
			if d.js, ok, err = mod_read_file_in_dir(wfd, "main.js", MOD_SCRIPT_MAX); !ok do return d, fmt.tprintf("worker/%s", err)
			if d.js == "" do return d, "worker/main.js is empty"
		}
	}
	d.ui, ok, err = mod_ui_read(dir_fd)
	return
}

// Reads and validates a mod directory on disk (mod.toml, its worker, ui/), refusing any symlink escape.
mod_snapshot_read :: proc(root, id: string, check_syntax: bool, a: runtime.Allocator) -> (snap: Mod_Snapshot, canon_dir: string, ok: bool, err: string) {
	dir_fd, cdir, dok, derr := mod_open_dir_checked(root, id)
	if !dok do return {}, "", false, derr
	defer posix.close(dir_fd)
	d, rerr := mod_disk_read(dir_fd)
	if rerr != "" do return {}, "", false, rerr
	s, sok, serr := mod_snapshot_from_bytes(id, d.toml, d.lua, check_syntax, a, d.ui, d.js)
	if !sok do return {}, "", false, serr

	return s, strings.clone(cdir, a), true, ""
}

// ---- host binary resolution (NEVER from <data_dir>) ----

mod_host_bin_find :: proc(allocator := context.temp_allocator) -> string {
	if mod_host.bin_override != "" {
		if os.is_file(mod_host.bin_override) do return strings.clone(mod_host.bin_override, allocator)
		return ""
	}
	if env_bin := hook_env(.Mod_Host_Bin, context.temp_allocator); env_bin != "" {
		if os.is_file(env_bin) do return strings.clone(env_bin, allocator)
		return ""
	}
	exe := holder_own_exe()
	if exe != "" {
		dir := filepath.dir(exe)
		candidates := [?]string{
			fmt.tprintf("%s/deckhand-mod-host", dir),
			fmt.tprintf("%s/../Helpers/Deckhand Core.app/Contents/MacOS/deckhand-mod-host", dir),
		}
		for cand in candidates {
			if os.is_file(cand) do return strings.clone(cand, allocator)
		}
	}
	return ""
}

// Validates a worker's syntax using `deckhand-mod-host --check -` (init.lua's: with --lua) reading from an unlinked 0600 fd
// on stdin without executing handlers. Returns (true, "") when valid or when host binary is
// unavailable in policy-only unit tests.
@(private = "file")
mod_check_syntax_bytes :: proc(src: string, js: bool) -> (ok: bool, err: string) {
	if mod_host.no_spawn && mod_host.bin_override == "" do return true, ""
	bin := mod_host_bin_find(context.temp_allocator)
	if bin == "" do return true, ""

	src_fd, sok := mod_create_mem_file_fd(src)
	if !sok do return false, "cannot create syntax check temp fd"

	err_pipe: [2]posix.FD
	if posix.pipe(&err_pipe) != .OK {
		posix.close(src_fd)
		return false, "cannot create syntax check pipe"
	}
	posix.fcntl(err_pipe[0], .SETFD, posix.FD_CLOEXEC)
	posix.fcntl(err_pipe[1], .SETFD, 0)
	posix.fcntl(src_fd, .SETFD, 0)

	// Pre-allocate ALL argv strings BEFORE fork() for async-signal safety.
	cbin := strings.clone_to_cstring(bin, context.temp_allocator)
	argv := [5]cstring{cbin, "--check", "-", js ? nil : "--lua", nil}

	pid := posix.fork()
	if pid < 0 {
		posix.close(src_fd)
		posix.close(err_pipe[0])
		posix.close(err_pipe[1])
		return false, "fork failed during syntax check"
	}
	if pid == 0 {
		// Child: async-signal-safe only (no allocations or Odin runtime calls).
		posix.close(err_pipe[0])
		_ = posix.dup2(src_fd, posix.FD(0))
		_ = posix.dup2(err_pipe[1], posix.FD(2))
		if src_fd > posix.FD(2) do posix.close(src_fd)
		if err_pipe[1] > posix.FD(2) do posix.close(err_pipe[1])
		for fd := posix.FD(3); fd < posix.FD(1024); fd += 1 {
			posix.close(fd)
		}
		posix.execv(cbin, raw_data(argv[:]))
		posix._exit(127)
	}

	posix.close(src_fd)
	posix.close(err_pipe[1])
	buf: [512]u8
	got := 0
	for got < len(buf) {
		n := posix.read(err_pipe[0], &buf[got], uint(len(buf) - got))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			break
		}
		if n == 0 do break
		got += int(n)
	}
	posix.close(err_pipe[0])

	st: i32
	for {
		r := posix.waitpid(pid, &st, {})
		if r < 0 && posix.errno() == .EINTR do continue
		break
	}
	if posix.WIFEXITED(st) && posix.WEXITSTATUS(st) == 0 {
		return true, ""
	}
	msg := strings.trim_space(string(buf[:got]))
	if msg == "" do msg = js ? "syntax error in worker/main.js" : "Lua syntax error in init.lua"
	return false, mod_sanitize_label(msg, 240, context.temp_allocator)
}

// ---- host process spawning with inherited config_fd & keepalive_fd ----

// Builds bootstrap config JSON delivering the exact approved worker source bytes over --config-fd.
mod_host_build_config_json :: proc(sock_path: string, keepalive_fd: posix.FD, mods: []^Mod_Record, allocator := context.temp_allocator) -> string {
	b := strings.builder_make(allocator)
	strings.write_string(&b, `{"socket_path":`)
	json_quote(&b, sock_path)
	fmt.sbprintf(&b, `,"keepalive_fd":%d,"mods":[`, int(keepalive_fd))
	for r, i in mods {
		if i > 0 do strings.write_byte(&b, ',')
		caps := r.approved.manifest.capabilities
		// Mint a fresh ephemeral .Mod token bound strictly to this mod_id and approved capabilities.
		tok := socket_mint_token({kind = .Mod, mod_id = r.id, mod_caps = caps}, context.temp_allocator)
		strings.write_string(&b, `{"id":`)
		json_quote(&b, r.id)
		strings.write_string(&b, `,"source":`)
		json_quote(&b, r.approved.js_src != "" ? r.approved.js_src : r.approved.lua_src)
		strings.write_string(&b, `,"token":`)
		json_quote(&b, tok)
		strings.write_string(&b, `,"caps":`)
		strings.write_string(&b, mod_caps_json(caps, context.temp_allocator))
		if r.approved.js_src != "" {
			strings.write_string(&b, `,"lang":"js"`)
			for e, k in r.approved.manifest.events {
				strings.write_string(&b, k == 0 ? `,"events":[` : ",")
				json_quote(&b, e)
			}
			if len(r.approved.manifest.events) > 0 do strings.write_byte(&b, ']')
		}
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, "]}")
	return strings.to_string(b)
}

@(private = "file")
mod_host_spawn_group :: proc(mods: []^Mod_Record, shared: bool) -> (ok: bool, err: string) {
	if len(mods) == 0 do return true, ""
	if mod_host.no_spawn {
		// Policy-only test mode: still mint tokens so token revocation tests work!
		for r in mods {
			_ = socket_mint_token({kind = .Mod, mod_id = r.id, mod_caps = r.approved.manifest.capabilities}, context.temp_allocator)
		}
		return true, ""
	}
	bin := mod_host_bin_find(context.temp_allocator)
	if bin == "" do return false, "deckhand-mod-host binary not found"
	sock := socket_path()
	if sock == "" do return false, "core socket is not running"

	ka_pipe: [2]posix.FD
	if posix.pipe(&ka_pipe) != .OK {
		return false, "cannot create keepalive pipe"
	}
	// Mark write end CLOEXEC so child never inherits write end; read end MUST be inherited.
	posix.fcntl(ka_pipe[1], .SETFD, posix.FD_CLOEXEC)
	posix.fcntl(ka_pipe[0], .SETFD, 0)

	cfg_json := mod_host_build_config_json(sock, ka_pipe[0], mods, context.temp_allocator)
	if len(cfg_json) > MOD_HOST_CONFIG_MAX {
		posix.close(ka_pipe[0]); posix.close(ka_pipe[1])
		return false, "mod host config exceeds limit"
	}

	cfg_fd, cok := mod_create_mem_file_fd(cfg_json)
	if !cok {
		posix.close(ka_pipe[0]); posix.close(ka_pipe[1])
		return false, "cannot create config temp fd"
	}
	posix.fcntl(cfg_fd, .SETFD, 0)

	// Pre-allocate ALL argv strings BEFORE fork() so child does ZERO allocations or runtime calls.
	cbin := strings.clone_to_cstring(bin, context.temp_allocator)
	cfg_arg := strings.clone_to_cstring(fmt.tprintf("%d", int(cfg_fd)), context.temp_allocator)
	ka_arg := strings.clone_to_cstring(fmt.tprintf("%d", int(ka_pipe[0])), context.temp_allocator)
	argv := [6]cstring{cbin, "--config-fd", cfg_arg, "--keepalive-fd", ka_arg, nil}

	pid := posix.fork()
	if pid < 0 {
		posix.close(cfg_fd)
		posix.close(ka_pipe[0]); posix.close(ka_pipe[1])
		return false, "fork failed"
	}
	if pid == 0 {
		// Child: async-signal-safe ONLY (no allocations, no Odin runtime calls).
		posix.close(ka_pipe[1])
		for fd := posix.FD(3); fd < posix.FD(1024); fd += 1 {
			if fd == cfg_fd || fd == ka_pipe[0] do continue
			posix.close(fd)
		}
		posix.execv(cbin, raw_data(argv[:]))
		posix._exit(127)
	}

	// Parent: close child's read ends; keep keepalive write end open.
	posix.close(cfg_fd)
	posix.close(ka_pipe[0])

	a := runtime.heap_allocator()
	ids := make([dynamic]string, 0, len(mods), a)
	for r in mods {
		append(&ids, strings.clone(r.id, a))
		r.host_pid = i32(pid)
	}
	append(&mod_host.hosts, Mod_Host_Proc{
		pid          = i32(pid),
		keepalive_fd = ka_pipe[1],
		shared       = shared,
		mod_ids      = ids,
	})
	return true, ""
}

// Reconciles running host processes with the mods that should currently run:
// - Display-only mods share ONE host process.
// - Elevated-cap mods each get their OWN dedicated host process.
// - A mod without a worker (only ui/ or panes) runs in the window alone: no host, no token.
mod_host_reconcile :: proc() {
	mod_host_ensure_init()
	mod_host_stop_all()
	for id, r in mod_host.mods {
		socket_revoke_mod_token(id)
		r.host_mode = .None
	}
	if !mods_active() do return

	shared_mods := make([dynamic]^Mod_Record, 0, 4, context.temp_allocator)
	isolated_mods := make([dynamic]^Mod_Record, 0, 4, context.temp_allocator)
	for _, r in mod_host.mods {
		if !mod_should_run(r) || (r.approved.js_src == "" && r.approved.lua_src == "") do continue
		r.host_mode = mod_host_mode_for_caps(r.approved.manifest.capabilities)
		if r.host_mode == .Shared_Display {
			append(&shared_mods, r)
		} else {
			append(&isolated_mods, r)
		}
	}
	if len(shared_mods) > 0 {
		if ok, err := mod_host_spawn_group(shared_mods[:], shared = true); !ok {
			log_ln("Deckhand: mod host (shared) failed:", err)
		}
	}
	for r in isolated_mods {
		one := [1]^Mod_Record{r}
		if ok, err := mod_host_spawn_group(one[:], shared = false); !ok {
			log_ln("Deckhand: mod host (isolated) failed for", r.id, ":", err)
		}
	}
}

// ---- core-owned persisted mod state (<data_dir>/mod-state.json) ----

@(private = "file")
mod_hex64_ok :: proc(s: string) -> bool {
	if len(s) != 64 do return false
	for i in 0 ..< len(s) {
		c := s[i]
		if !((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f')) do return false
	}
	return true
}

@(private = "file")
mod_hold_from_name :: proc(s: string) -> (Mod_Hold, bool) {
	switch s {
	case "none":     return .None, true
	case "disabled": return .Disabled, true
	case "blamed":   return .Blamed, true
	}
	return .None, false
}

@(private = "file")
mod_state_quarantine_corrupt :: proc(path: string) {
	ts := time.now()._nsec / 1_000_000_000
	bad := fmt.tprintf("%s.bad-%d", path, ts)
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	cbad := strings.clone_to_cstring(bad, context.temp_allocator)
	_ = posix.rename(cpath, cbad)
	mod_host.state_corrupt = true
	notify_failed("Mod state reset", "mod-state.json was corrupt; all mods held disabled until re-enabled in Atlas")
}

// Loads <data_dir>/mod-state.json.
// Populates persisted holds (and blame errors) in mod_host.mods and returns a map of
// mod_id -> persisted approved_hash (temp-allocated). On corrupt JSON, moves the file aside
// and sets mod_host.state_corrupt = true so all discovered mods fail closed (hold = .Disabled).
@(private = "file")
mod_state_load :: proc() -> (persisted_hashes: map[string]string) {
	persisted_hashes = make(map[string]string, 8, context.temp_allocator)
	path := mod_state_path(context.temp_allocator)
	if path == "" do return

	r := fsio_read(path, {max_bytes = MOD_STATE_MAX, nofollow = true, check_growth = true, use_fsnap = false})
	if r.err == .Missing && r.errno == .ENOENT do return
	if r.err != .None {
		mod_state_quarantine_corrupt(path)
		return
	}

	v, perr := jg.parse_string(r.text, .JSON, true, context.temp_allocator)
	if perr != nil {
		mod_state_quarantine_corrupt(path)
		return
	}
	root_obj, rok := v.(json.Object)
	if !rok {
		mod_state_quarantine_corrupt(path)
		return
	}
	ver, vok := root_obj["v"].(json.Integer)
	if !vok || ver != 1 {
		mod_state_quarantine_corrupt(path)
		return
	}
	mods_obj, mok := root_obj["mods"].(json.Object)
	if !mok {
		mod_state_quarantine_corrupt(path)
		return
	}

	// Validate all entries before mutating state so partial corruption still fails closed.
	Parsed_Entry :: struct {
		id:                string,
		approved_hash:     string,
		hold:              Mod_Hold,
		last_error:        string,
		use_count:         int,
		error_count_total: int,
		total_ms:          i64,
		last_used_ts:      i64,
		first_seen_ts:     i64,
		baseline_metric:   f64,
		current_metric:    f64,
		archived:          bool,
		has_metrics:       bool,
	}
	parse_opt_i64 :: proc(mo: json.Object, key: string) -> (val: i64, present: bool, ok: bool) {
		v, has := mo[key]
		if !has do return 0, false, true
		if iv, is_i := v.(json.Integer); is_i && iv >= 0 do return i64(iv), true, true
		if fv, is_f := v.(json.Float); is_f && !math.is_nan(fv) && !math.is_inf(fv, 0) && fv >= 0 do return i64(fv), true, true
		return 0, true, false
	}
	parse_opt_metric_f64 :: proc(mo: json.Object, key: string) -> (val: f64, present: bool, ok: bool) {
		v, has := mo[key]
		if !has do return -1, false, true
		if fv, is_f := v.(json.Float); is_f && !math.is_nan(fv) && !math.is_inf(fv, 0) do return fv, true, true
		if iv, is_i := v.(json.Integer); is_i do return f64(iv), true, true
		return -1, true, false
	}
	parsed := make([dynamic]Parsed_Entry, 0, len(mods_obj), context.temp_allocator)
	for id, mv in mods_obj {
		if !mod_id_ok(id) {
			mod_state_quarantine_corrupt(path)
			return
		}
		mo, is_o := mv.(json.Object)
		if !is_o {
			mod_state_quarantine_corrupt(path)
			return
		}
		hold_s, has_hold := mo["hold"].(json.String)
		hold, hok := mod_hold_from_name(string(hold_s))
		if !has_hold || !hok {
			mod_state_quarantine_corrupt(path)
			return
		}
		ah := ""
		if ah_v, has_ah := mo["approved_hash"]; has_ah {
			ah_s, is_s := ah_v.(json.String)
			if !is_s || (string(ah_s) != "" && !mod_hex64_ok(string(ah_s))) {
				mod_state_quarantine_corrupt(path)
				return
			}
			ah = string(ah_s)
		}
		le := ""
		if le_v, has_le := mo["last_error"]; has_le {
			le_s, is_s := le_v.(json.String)
			if !is_s {
				mod_state_quarantine_corrupt(path)
				return
			}
			le = string(le_s)
		}
		uc, has_uc, uc_ok := parse_opt_i64(mo, "use_count")
		ect, has_ect, ect_ok := parse_opt_i64(mo, "error_count_total")
		tms, has_tms, tms_ok := parse_opt_i64(mo, "total_ms")
		lut, has_lut, lut_ok := parse_opt_i64(mo, "last_used_ts")
		fst, has_fst, fst_ok := parse_opt_i64(mo, "first_seen_ts")
		bm, has_bm, bm_ok := parse_opt_metric_f64(mo, "baseline_metric")
		cm, has_cm, cm_ok := parse_opt_metric_f64(mo, "current_metric")
		if !uc_ok || !ect_ok || !tms_ok || !lut_ok || !fst_ok || !bm_ok || !cm_ok {
			mod_state_quarantine_corrupt(path)
			return
		}
		archived := false
		has_arch := false
		if av, has_a := mo["archived"]; has_a {
			ab, is_b := av.(json.Boolean)
			if !is_b {
				mod_state_quarantine_corrupt(path)
				return
			}
			archived = bool(ab)
			has_arch = true
		}
		has_m := has_uc || has_ect || has_tms || has_lut || has_fst || has_bm || has_cm || has_arch
		append(&parsed, Parsed_Entry{
			id                = id,
			approved_hash     = ah,
			hold              = hold,
			last_error        = le,
			use_count         = int(uc),
			error_count_total = int(ect),
			total_ms          = tms,
			last_used_ts      = lut,
			first_seen_ts     = fst,
			baseline_metric   = bm,
			current_metric    = cm,
			archived          = archived,
			has_metrics       = has_m,
		})
	}

	a := runtime.heap_allocator()
	for e in parsed {
		if e.approved_hash != "" {
			persisted_hashes[strings.clone(e.id, context.temp_allocator)] = strings.clone(e.approved_hash, context.temp_allocator)
		}
		if e.hold != .None || e.has_metrics {
			r := mod_record_get_or_create(e.id)
			if e.hold != .None {
				r.hold = e.hold
				if e.last_error != "" {
					delete(r.last_error, a)
					r.last_error = mod_sanitize_label(e.last_error, 240, a)
				}
			}
			if e.has_metrics {
				r.use_count = e.use_count
				r.error_count_total = e.error_count_total
				r.total_ms = e.total_ms
				r.last_used_ts = e.last_used_ts
				r.first_seen_ts = e.first_seen_ts
				r.baseline_metric = e.baseline_metric
				r.current_metric = e.current_metric
				r.archived = e.archived
			}
		}
	}
	return persisted_hashes
}

// Atomically persists <data_dir>/mod-state.json with mode 0600.
@(private = "file")
mod_state_save :: proc() -> bool {
	defer mod_host.last_metrics_save = time.now() // debounce failed attempts too
	base := mod_base_dir(context.temp_allocator)
	if base == "" || !private_dir(base) do return false

	ids := make([dynamic]string, 0, len(mod_host.mods), context.temp_allocator)
	for id, r in mod_host.mods {
		if r.has_approved || r.hold != .None || r.use_count > 0 || r.error_count_total > 0 || r.first_seen_ts > 0 || r.archived {
			append(&ids, id)
		}
	}
	slice.sort(ids[:])

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"v":1,"mods":{`)
	for id, idx in ids {
		r := mod_host.mods[id]
		if idx > 0 do strings.write_byte(&b, ',')
		json_quote(&b, id)
		strings.write_string(&b, `:{"approved_hash":`)
		json_quote(&b, r.has_approved ? r.approved.hash : "")
		strings.write_string(&b, `,"hold":`)
		json_quote(&b, enum_wire_name(r.hold))
		strings.write_string(&b, `,"last_error":`)
		json_quote(&b, r.hold == .Blamed ? r.last_error : "")
		fmt.sbprintf(&b, `,"use_count":%d,"error_count_total":%d,"total_ms":%d,"last_used_ts":%d,"first_seen_ts":%d,"baseline_metric":%.4f,"current_metric":%.4f,"archived":%v}`,
			r.use_count, r.error_count_total, r.total_ms, r.last_used_ts, r.first_seen_ts, r.baseline_metric, r.current_metric, r.archived)
	}
	strings.write_string(&b, "}}\n")
	body := strings.to_string(b)
	// Keep the startup reader's fail-closed quarantine for oversized state rather than
	// leaving stale active approvals on disk. Don't promise a readable hold in that case.
	ok, _ := mod_write_file_atomic(base, MOD_STATE_FILE, body)
	if ok do mod_host.metrics_dirty = false
	return ok && len(body) <= MOD_STATE_MAX
}

mod_host_flush_metrics :: proc() {
	if mod_host.init && mod_host.metrics_dirty {
		mod_state_save()
	}
}

// ---- mod metrics, active agent cap, archival & undo circuit breaker (#191 item 11) ----

// Overridable in tests: -1 (default) uses MOD_MAX_ACTIVE_AGENT_MODS (lifted under .Free); >= 0 overrides cap when not .Free.
mod_active_agent_cap_override := -1

mod_effective_active_agent_cap :: proc() -> int {
	if permission_level() == .Free do return 0
	if mod_active_agent_cap_override >= 0 do return mod_active_agent_cap_override
	return MOD_MAX_ACTIVE_AGENT_MODS
}

mod_agent_cap_error :: proc() -> string {
	return fmt.tprintf("active agent-made mod limit reached (%d); disable or archive an unused mod first", mod_effective_active_agent_cap())
}

mod_is_active_agent_mod :: proc(r: ^Mod_Record) -> bool {
	if r == nil do return false
	return r.hold == .None && r.has_approved && r.approved.manifest.enabled && r.approved.manifest.created_by != "user"
}

mod_active_agent_count :: proc(exclude_id := "") -> int {
	if !mod_host.init do return 0
	n := 0
	for id, r in mod_host.mods {
		if exclude_id != "" && id == exclude_id do continue
		if mod_is_active_agent_mod(r) do n += 1
	}
	return n
}

mod_would_exceed_agent_cap :: proc(r: ^Mod_Record, next_manifest: Mod_Manifest, next_hold: Mod_Hold) -> bool {
	cap := mod_effective_active_agent_cap()
	if cap <= 0 do return false
	if next_hold != .None || !next_manifest.enabled || next_manifest.created_by == "user" do return false
	if r != nil && mod_is_active_agent_mod(r) do return false
	return mod_active_agent_count(r != nil ? r.id : "") >= cap
}

// Reconciles active agent-made mods after leaving .Free so mod_host_state_check() stays
// valid immediately: holds over-cap active agent mods disabled while preserving their
// approved snapshots (matching startup over-cap handling).
mod_host_enforce_agent_cap :: proc() -> int {
	if !mod_host.init do return 0
	cap := mod_effective_active_agent_cap()
	if cap <= 0 do return 0

	active := make([dynamic]^Mod_Record, 0, len(mod_host.mods), context.temp_allocator)
	for _, r in mod_host.mods {
		if mod_is_active_agent_mod(r) {
			append(&active, r)
		}
	}
	if len(active) <= cap do return 0

	slice.sort_by(active[:], proc(a, b: ^Mod_Record) -> bool {
		if a.first_seen_ts != b.first_seen_ts do return a.first_seen_ts < b.first_seen_ts
		return a.id < b.id
	})

	disabled := 0
	for r in active[cap:] {
		r.hold = .Disabled
		r.host_mode = .None
		mod_prompt_cancel_for_mod(r.id)
		socket_revoke_mod_token(r.id)
		mod_actions_remove_for_mod(r.id)
		harness_overlays_deactivate_for_mod(r.id)
		mod_history_push(r, fmt.tprintf("held disabled on permission change: active agent-made mod limit reached (%d)", cap))
		disabled += 1
	}

	if disabled > 0 {
		mod_state_save()
		ui_control_plane_input_moved({.Atlas_Mods, .Catalog, .Settings_Overlays})
		if mods_active() || len(mod_host.hosts) > 0 {
			mod_host_reconcile()
		}
	}
	return disabled
}

mod_host_record_use :: proc(mod_id: string, duration_ms: i64 = 0, is_error := false, now_ts: i64 = 0) {
	if !mod_id_ok(mod_id) do return
	mod_host_ensure_init()
	r, ok := mod_host.mods[mod_id]
	if !ok do return
	now := now_ts > 0 ? now_ts : time.now()._nsec / 1_000_000_000
	if is_error {
		r.error_count_total += 1
	} else {
		r.use_count += 1
	}
	if duration_ms > 0 do r.total_ms += duration_ms
	if now > r.last_used_ts do r.last_used_ts = now
	if r.first_seen_ts == 0 && now > 0 do r.first_seen_ts = now
	mod_host.metrics_dirty = true
	mod_host.uses_moved = true
}

// Returns true if any registered mod declares a "commands.*" metric.
mod_any_uses_command_metric :: proc() -> bool {
	if !mod_host.init do return false
	for _, r in mod_host.mods {
		dm := mod_display_manifest(r)
		if dm != nil && strings.has_prefix(dm.metric, "commands.") do return true
	}
	return false
}

@(private = "file")
mod_file_mtime :: proc(abs_path: string) -> i64 {
	st: posix.stat_t
	if posix.lstat(strings.clone_to_cstring(abs_path, context.temp_allocator), &st) != .OK {
		return 0
	}
	return i64(st.st_mtim.tv_sec)
}

// Scans commands.log tail ONCE and builds a map[command_type]count.
mod_build_command_counts :: proc(allocator := context.temp_allocator) -> (counts: map[string]int, ok: bool) {
	counts = make(map[string]int, 16, allocator)
	p := ""
	if mod_host.dir_override != "" {
		p = fmt.tprintf("%s/commands.log", strings.trim_right(mod_host.dir_override, "/"))
	} else {
		p = event_log_path()
		if p == "" {
			base := mod_base_dir(context.temp_allocator)
			if base != "" do p = fmt.tprintf("%s/commands.log", base)
		}
	}
	if p == "" do return counts, true
	tr := fsio_read(p, {max_bytes = MOD_COMMANDS_LOG_TAIL_MAX, nofollow = true, tail = true, use_fsnap = false})
	if tr.err != .None || tr.text == "" do return counts, true
	raw := tr.text
	if tr.cut {
		nl := strings.index_byte(raw, '\n')
		if nl < 0 do return counts, true
		raw = raw[nl + 1:]
	}
	prefix := `"type":"`
	rest := raw
	for {
		idx := strings.index(rest, prefix)
		if idx < 0 do break
		after := rest[idx + len(prefix):]
		end := strings.index_byte(after, '"')
		if end < 0 do break
		cmd_name := after[:end]
		if cmd_name != "" {
			if cmd_name in counts {
				counts[cmd_name] += 1
			} else {
				counts[strings.clone(cmd_name, allocator)] = 1
			}
		}
		rest = after[end + 1:]
	}
	return counts, true
}

// Computes live metric value for built-in core metrics:
//   - "commands.<name>": count of command events with type=<name> in commands.log tail
//   - "status_since.<status>" or "status_since.<status>_ms": total elapsed ms across open tabs in that status
mod_compute_live_metric :: proc(metric_name: string, now := time.Time{}, cmd_counts: ^map[string]int = nil) -> (val: f64, ok: bool) {
	if metric_name == "" do return -1, false
	if strings.has_prefix(metric_name, "commands.") {
		cmd_name := metric_name[len("commands."):]
		if cmd_name == "" || strings.contains_any(cmd_name, "\"\\\n\r") do return -1, false
		if cmd_counts != nil {
			return f64(cmd_counts^[cmd_name]), true
		}
		counts, cok := mod_build_command_counts(context.temp_allocator)
		if !cok do return 0, true
		return f64(counts[cmd_name]), true
	}
	if strings.has_prefix(metric_name, "status_since.") {
		target := metric_name[len("status_since."):]
		if strings.has_suffix(target, "_ms") {
			target = target[:len(target) - 3]
		}
		if target == "" do return -1, false
		now_t := now != {} ? now : time.now()
		total_ms: f64 = 0
		for &s in state.open_sessions {
			for &t in s.tabs {
				if t.status_since == {} do continue
				mark := status_mark(tab_status_view(t))
				matched := enum_wire_name(mark) == target
				if !matched && target == "waiting" {
					matched = mark == .Waiting || mark == .Permission || mark == .Question || mark == .Auth
				}
				if !matched && target == "working" {
					matched = mark == .Working || mark == .Progress
				}
				if matched {
					diff_ns := now_t._nsec - t.status_since._nsec
					if diff_ns > 0 {
						total_ms += f64(diff_ns) / 1_000_000.0
					}
				}
			}
		}
		return total_ms, true
	}
	return -1, false
}

mod_effective_current_metric :: proc(r: ^Mod_Record, cmd_counts: ^map[string]int = nil) -> f64 {
	if r == nil do return -1
	dm := mod_display_manifest(r)
	metric := dm != nil ? dm.metric : ""
	if metric == "errors" {
		return f64(r.error_count_total)
	}
	if metric != "" {
		if v, ok := mod_compute_live_metric(metric, {}, cmd_counts); ok {
			return v
		}
	}
	return r.current_metric
}

Mod_Circuit_Status :: struct {
	tripped:             bool,
	total_agent_changes: int,
	reverted_changes:    int,
	undo_rate:           f64,
}

// Inspects agent-authored .Mod ledger changes
// since max(now - 7d, mods_resumed_ts). Thresholds follow permission_level() (undo_breaker_thresholds):
// Strict >= 5 & > 30%, Balanced >= 10 & > 50%, Free off.
mod_check_circuit_breaker :: proc(apply_pause := true, now_ts: i64 = 0) -> (st: Mod_Circuit_Status) {
	now := now_ts > 0 ? now_ts : time.now()._nsec / 1_000_000_000
	window_start := max(now - 7 * 86400, state.settings.mods_resumed_ts)
	total, reverted := ledger_recent_agent_mod_undo_stats(window_start)
	st.total_agent_changes = total
	st.reverted_changes = reverted
	if total > 0 {
		st.undo_rate = f64(reverted) / f64(total)
	}
	min_changes, max_ratio, enabled := undo_breaker_thresholds()
	if enabled && total >= min_changes && st.undo_rate > max_ratio {
		st.tripped = true
		if apply_pause {
			was_paused := state.settings.mods_paused
			state.settings.mods_paused = true
			ui_control_plane_input_moved({.Atlas_Mods}) // Atlas's mod list
			mod_host_pause_all()
			if !was_paused {
				persist.gen += 1
				window_state_changed()
				pct := int(st.undo_rate * 100.0 + 0.5)
				limit_pct := int(max_ratio * 100.0 + 0.5)
				notify_atlas_warning(
					"mod-undo-circuit-breaker",
					"Mods paused (high undo rate)",
					fmt.tprintf("%d of %d agent mod changes (%d%%) undone in the last 7 days (>%d%%). Resume in Atlas Safety or via set_mods_paused(false).",
						reverted, total, pct, limit_pct),
				)
			}
		}
	}
	return st
}

// ---- unified policy & snapshot ingestion pipeline ----

mod_policy_accepts :: proc(cand: ^Mod_Snapshot, approved: ^Mod_Snapshot, origin: Mod_Origin) -> bool {
	if origin == .Local_User && cand.manifest.created_by == "user" {
		return true
	}
	// inside a grant (and its undo): the user's mod, as long as its execution powers stay what
	// they approved: a mod with code-running powers loads only as the very bytes approved
	if origin == .Granted && cand.manifest.created_by == "user" {
		if cand.manifest.capabilities & MOD_CAPS_RUN_CODE != {} do return approved != nil && approved.hash == cand.hash
		return approved != nil && (cand.manifest.capabilities - approved.manifest.capabilities) == {}
	}
	// exec runs any command on this Mac: every new version of an exec mod (new code or manifest,
	// exec new or kept) waits for the user's approval, whatever the Safety Dial says (Free
	// included); only the very bytes the user approved load
	if .Exec in cand.manifest.capabilities {
		return approved != nil && approved.hash == cand.hash
	}
	switch safety_dial_of(.Mods) {
	case .Strict:
		return false
	case .Balanced:
		return mod_is_display_only(cand.manifest.capabilities) &&
			(approved == nil || (cand.manifest.capabilities - approved.manifest.capabilities) == {})
	case .Free:
		return true
	}
	return false
}

// Single gate for offering a validated snapshot to a Mod_Record.
// Takes ownership of `snap` (heap-allocated). NEVER touches `r.hold` except when an
// already-approved agent mod exceeds the 20-mod active cap on startup (preserves approval
// and holds disabled instead of wiping approved_hash).
@(private = "file")
mod_offer :: proc(r: ^Mod_Record, snap: Mod_Snapshot, origin: Mod_Origin, who, why: string, persisted_approved_hash := "", record_ledger := true) -> (ok: bool, err: string) {
	s := snap
	if r.first_seen_ts == 0 {
		mt := r.dir != "" ? mod_file_mtime(r.dir) : 0
		r.first_seen_ts = mt > 0 ? mt : time.now()._nsec / 1_000_000_000
	}
	if s.manifest.baseline_metric >= 0 && r.baseline_metric < 0 {
		r.baseline_metric = s.manifest.baseline_metric
	}
	if r.has_approved && r.approved.hash == s.hash {
		if r.has_candidate {
			mod_snapshot_free(&r.candidate)
			r.has_candidate = false
		}
		r.drift = false
		mod_snapshot_free(&s)
		return true, ""
	}
	if persisted_approved_hash != "" && s.hash == persisted_approved_hash {
		over_cap := mod_would_exceed_agent_cap(r, s.manifest, r.hold)
		if r.has_approved do mod_snapshot_free(&r.approved)
		r.approved = s
		r.has_approved = true
		if r.has_candidate {
			mod_snapshot_free(&r.candidate)
			r.has_candidate = false
		}
		r.drift = false
		if over_cap {
			// Preserve approval on startup over-cap: hold disabled instead of wiping approved_hash.
			// Defer save until the end of startup so later mods in the scan don't lose saved hashes.
			r.hold = .Disabled
			mod_history_push(r, fmt.tprintf("held disabled at startup: active agent-made mod limit reached (%d)", mod_effective_active_agent_cap()))
			mod_host.metrics_dirty = true
		}
		return true, ""
	}
	if mod_policy_accepts(&s, r.has_approved ? &r.approved : nil, origin) {
		if mod_would_exceed_agent_cap(r, s.manifest, r.hold) {
			mod_snapshot_free(&s)
			return false, mod_agent_cap_error()
		}
		diff_summary := fmt.tprintf("mod %s v%s caps=%s", s.manifest.id, s.manifest.version, mod_caps_json(s.manifest.capabilities, context.temp_allocator))
		if record_ledger && r.dir != "" {
			if _, ok, err := ledger_record_internal(fmt.tprintf("mod:%s", r.id), .Mod, r.dir, who, why, diff_summary, .Active, .Recorded); !ok {
				mod_snapshot_free(&s)
				return false, err
			}
		}
		if r.has_approved do mod_snapshot_free(&r.approved)
		r.approved = s
		r.has_approved = true
		if r.has_candidate {
			mod_snapshot_free(&r.candidate)
			r.has_candidate = false
		}
		r.drift = false
		r.error_count = 0
		mod_state_save()
		if origin == .Agent && safety_dial_of(.Mods) == .Free && r.hold == .None {
			notify_failed(fmt.tprintf("Mod %s loaded", r.id), diff_summary)
		}
		return true, ""
	}
	// Needs approval: keep previously approved snapshot untouched; park new bytes as candidate.
	if r.has_candidate && r.candidate.hash == s.hash {
		mod_snapshot_free(&s)
		return true, ""
	}
	diff_summary := fmt.tprintf("mod %s v%s caps=%s", s.manifest.id, s.manifest.version, mod_caps_json(s.manifest.capabilities, context.temp_allocator))
	if record_ledger && r.dir != "" {
		if _, ok, err := ledger_record_internal(fmt.tprintf("mod:%s", r.id), .Mod, r.dir, who, why, diff_summary, .Pending, .Recorded); !ok {
			mod_snapshot_free(&s)
			return false, err
		}
	}
	if r.has_candidate do mod_snapshot_free(&r.candidate)
	r.candidate = s
	r.has_candidate = true
	notify_failed(fmt.tprintf("Mod %s needs approval", r.id), fmt.tprintf("%s — approve in Atlas → Skills & Mods", diff_summary))
	return true, ""
}

// Reads a mod directory from disk, validates syntax, and offers the snapshot through mod_offer.
// On read/parse/syntax failure, records disk_error while keeping r.approved untouched!
@(private = "file")
mod_refresh :: proc(id: string, persisted_approved_hash := "", record_ledger := true) -> (ok: bool, err: string) {
	if !mod_id_ok(id) do return false, "invalid mod_id"
	root := mod_mods_dir(context.temp_allocator)
	if root == "" do return false, "no mods directory"

	a := runtime.heap_allocator()
	snap, cdir, sok, serr := mod_snapshot_read(root, id, check_syntax = true, a = a)
	if !sok {
		r := mod_record_get_or_create(id)
		delete(r.disk_error, a)
		r.disk_error = mod_sanitize_label(serr, 240, a)
		if r.has_approved {
			mod_history_push(r, fmt.tprintf("reload failed (kept last good): %s", r.disk_error))
		} else {
			mod_history_push(r, fmt.tprintf("load failed: %s", r.disk_error))
		}
		return false, serr
	}

	r := mod_record_get_or_create(id)
	delete(r.dir, a)
	r.dir = cdir
	delete(r.disk_error, a)
	r.disk_error = ""
	who := snap.manifest.created_by != "" ? snap.manifest.created_by : "user"
	ook, oerr := mod_offer(r, snap, .Disk, who, "loaded from disk", persisted_approved_hash, record_ledger = record_ledger)
	if !ook {
		r.disk_error = mod_sanitize_label(oerr, 240, a)
		mod_history_push(r, fmt.tprintf("load refused: %s", r.disk_error))
		return false, oerr
	}
	return true, ""
}

// ---- post-crash safety & periodic tick ----

mod_host_apply_crash_pause :: proc() {
	mod_host_ensure_init()
	state.settings.mods_paused = true
	ui_control_plane_input_moved({.Atlas_Mods}) // Atlas's mod list
	mod_host_pause_all()
	notify_failed("Mods", "Deckhand recovered from a crash — mods are paused. Re-enable in Atlas → Safety when ready.")
}

@(private = "file")
mod_host_scan_disk :: proc() {
	mod_host_ensure_init()
	persisted_hashes := mod_state_load()

	root := mod_mods_dir(context.temp_allocator)
	if root != "" && os.is_dir(root) {
		if entries, err := os.read_all_directory_by_path(root, context.temp_allocator); err == nil {
			for e in entries {
				if !mod_id_ok(e.name) do continue
				_, _ = mod_refresh(e.name, persisted_hashes[e.name])
				if mod_host.state_corrupt {
					if r, ok := mod_host.mods[e.name]; ok {
						r.hold = .Disabled
					}
				}
			}
		}
	}
	// A prior overlay removal may have failed on disk. Reapply persisted holds before
	// hosts start, even if the overlay store is still unwritable.
	for id, r in mod_host.mods {
		if r.hold != .None do harness_overlays_deactivate_for_mod(id)
	}
	if mod_host.state_corrupt || mod_host.metrics_dirty {
		mod_state_save()
		mod_host.state_corrupt = false
	}
}

mod_host_on_startup :: proc(after_crash := false) {
	mod_exec_reap_orphans() // what a crashed core's mod execs left running (mod_exec.odin)
	mod_host_scan_disk()

	if after_crash || hc.previous == "crash" {
		mod_host_apply_crash_pause()
		return
	}
	if mods_active() {
		cb := mod_check_circuit_breaker(apply_pause = true)
		if !cb.tripped {
			mod_host_reconcile()
		}
	}
}

mod_host_tick :: proc() {
	mod_exec_tick() // mods' commands: ended, reported, started (mod_exec.odin)
	if !mod_host.init do return
	// 0. Reap previously terminated host processes (escalate to SIGKILL after 5s).
	mod_host_reap_pending()
	// 1. Reap exited host processes and collect crashed mod_ids FIRST before mutating state
	//    or calling mod_record_error / mod_host_reconcile (prevents UAF/double-free/pid-reuse SIGTERM).
	if len(mod_host.hosts) > 0 {
		a := runtime.heap_allocator()
		crashed_mods := make([dynamic]string, 0, 4, context.temp_allocator)
		need_reconcile := false
		i := 0
		for i < len(mod_host.hosts) {
			h := &mod_host.hosts[i]
			st: i32
			r := posix.waitpid(posix.pid_t(h.pid), &st, {.NOHANG})
			if r == posix.pid_t(h.pid) || (r < 0 && posix.errno() == .ECHILD) {
				if h.keepalive_fd >= 0 {
					posix.close(h.keepalive_fd)
					h.keepalive_fd = -1
				}
				crashed := (r == posix.pid_t(h.pid)) && (!posix.WIFEXITED(st) || posix.WEXITSTATUS(st) != 0)
				for id in h.mod_ids {
					if crashed {
						append(&crashed_mods, strings.clone(id, context.temp_allocator))
					}
					if rec, ok := mod_host.mods[id]; ok && rec.host_pid == h.pid {
						rec.host_pid = 0
					}
					delete(id, a)
				}
				if crashed do need_reconcile = true
				delete(h.mod_ids)
				ordered_remove(&mod_host.hosts, i)
				continue
			}
			i += 1
		}
		for id in crashed_mods {
			mod_record_error(id, "mod host process crashed")
		}
		if need_reconcile && mods_active() {
			mod_host_reconcile()
		}
	}
	// 2. Expire timed-out mod_ui_prompt requests.
	if mod_host.prompt_wait.active && time.tick_diff(time.tick_now(), mod_host.prompt_wait.deadline) <= 0 {
		mod_prompt_finish(false, "", "timeout")
	}
	// 3. The Mods page's uses and drift: Atlas's part is read again, at most once a second (a busy
	//    mod's every call would gather it again)
	if mod_host.uses_moved && time.tick_since(mod_host.uses_shown) >= time.Second {
		mod_host.uses_moved, mod_host.uses_shown = false, time.tick_now()
		ui_control_plane_bump({.Atlas_Mods})
	}
	// 4. Flush debounced mod metrics writes every 5 seconds.
	if mod_host.metrics_dirty && (mod_host.last_metrics_save == {} || time.diff(mod_host.last_metrics_save, time.now()) >= MOD_METRICS_SAVE_INTERVAL) {
		mod_state_save()
	}
}

// ---- error tracking & 3-error auto-disable ----

@(private = "file")
mod_history_push :: proc(r: ^Mod_Record, entry: string) {
	a := runtime.heap_allocator()
	clean := mod_sanitize_label(entry, 240, a)
	if len(r.history) >= MOD_HISTORY_CAP {
		delete(r.history[0], a)
		ordered_remove(&r.history, 0)
	}
	append(&r.history, clean)
}

mod_record_error :: proc(mod_id, err_msg: string) -> (disabled: bool) {
	mod_host_ensure_init()
	r, ok := mod_host.mods[mod_id]
	if !ok do return false
	a := runtime.heap_allocator()
	now := time.now()._nsec / 1_000_000_000
	r.error_count += 1
	r.error_count_total += 1
	ui_control_plane_input_moved({.Atlas_Mods}) // Atlas's mod list: its errors, a blamed hold
	if now > r.last_used_ts do r.last_used_ts = now
	if r.first_seen_ts == 0 && now > 0 do r.first_seen_ts = now
	delete(r.last_error, a)
	r.last_error = mod_sanitize_label(err_msg, 240, a)
	mod_history_push(r, fmt.tprintf("error: %s", r.last_error))
	if r.error_count >= MOD_BLAME_LIMIT {
		r.hold = .Blamed
		r.host_mode = .None
		mod_state_save()
		mod_prompt_cancel_for_mod(mod_id)
		socket_revoke_mod_token(mod_id)
		mod_actions_remove_for_mod(mod_id)
		mod_host_stop_mod_host(mod_id)
		harness_overlays_deactivate_for_mod(mod_id)
		ui_control_plane_input_moved({.Catalog, .Settings_Overlays}) // catalog_native_defs derives default_on from r.hold == .None; mod overlays deactivated
		notify_failed(fmt.tprintf("Mod %s disabled", mod_id), fmt.tprintf("Disabled after %d errors: %s", r.error_count, r.last_error))
		return true
	}
	mod_state_save()
	return false
}

@(private = "file")
mod_host_stop_mod_host :: proc(mod_id: string) {
	a := runtime.heap_allocator()
	for i := 0; i < len(mod_host.hosts); i += 1 {
		h := &mod_host.hosts[i]
		found := false
		for id in h.mod_ids do if id == mod_id { found = true; break }
		if !found do continue
		if !h.shared || len(h.mod_ids) <= 1 {
			if h.keepalive_fd >= 0 {
				posix.close(h.keepalive_fd)
				h.keepalive_fd = -1
			}
			if h.pid > 0 {
				mod_host_terminate_pid(h.pid)
			}
			for id in h.mod_ids do delete(id, a)
			delete(h.mod_ids)
			ordered_remove(&mod_host.hosts, i)
		} else {
			// Shared display host has other mods: reconcile so the remaining ones keep running without mod_id.
			mod_host_reconcile()
		}
		return
	}
}

// ---- mod actions registry (State.mod_actions) ----

mod_actions_clear_all :: proc() {
	a := runtime.heap_allocator()
	for act in state.mod_actions {
		delete(act.mod_id, a)
		delete(act.action_id, a)
		delete(act.title, a)
		delete(act.subtitle, a)
	}
	clear(&state.mod_actions)
	mod_surfaces_clear_all()
}

mod_actions_remove_for_mod :: proc(mod_id: string) {
	a := runtime.heap_allocator()
	i := 0
	for i < len(state.mod_actions) {
		if state.mod_actions[i].mod_id == mod_id {
			delete(state.mod_actions[i].mod_id, a)
			delete(state.mod_actions[i].action_id, a)
			delete(state.mod_actions[i].title, a)
			delete(state.mod_actions[i].subtitle, a)
			ordered_remove(&state.mod_actions, i)
			continue
		}
		i += 1
	}
	mod_surfaces_clear_for_mod(mod_id)
}

// ---- UI prompt bridge (State.mod_prompt) ----

mod_prompt_clear_state :: proc() {
	a := runtime.heap_allocator()
	delete(state.mod_prompt.mod_id, a)
	delete(state.mod_prompt.prompt, a)
	delete(state.mod_prompt.placeholder, a)
	for it in state.mod_prompt.items do delete(it, a)
	clear(&state.mod_prompt.items)
	state.mod_prompt.request_id = 0
	state.mod_prompt.mod_id = ""
	state.mod_prompt.kind = .None
	state.mod_prompt.prompt = ""
	state.mod_prompt.placeholder = ""
}

@(private = "file")
mod_has_ui_window :: proc() -> bool {
	if mod_host.test_window_set do return mod_host.test_window_present
	return window_link_is_window() // a hub or a browser may not answer it (mod_ui_prompt_reply is User_Here)
}

@(private = "file")
mod_prompt_finish :: proc(accepted: bool, value: string, reason: string) {
	if !mod_host.prompt_wait.active do return
	req_id := mod_host.prompt_wait.request_id
	a := runtime.heap_allocator()
	delete(mod_host.prompt_wait.mod_id, a)
	mod_host.prompt_wait = {}
	mod_prompt_clear_state()

	b := strings.builder_make(context.temp_allocator)
	if accepted {
		strings.write_string(&b, `{"ok":true,"value":`)
		json_quote(&b, value)
		strings.write_byte(&b, '}')
	} else {
		strings.write_string(&b, `{"ok":false,"reason":`)
		json_quote(&b, reason)
		strings.write_byte(&b, '}')
	}
	data := strings.clone(strings.to_string(b), context.temp_allocator)
	emit_event(Finished_Event{
		request_id = req_id,
		result     = {ok = true, data = data},
		private    = true,
	})
	window_state_changed()
}

@(private = "file")
mod_prompt_cancel_for_mod :: proc(mod_id: string) {
	if mod_host.prompt_wait.active && (mod_id == "" || mod_host.prompt_wait.mod_id == mod_id) {
		mod_prompt_finish(false, "", "cancelled")
	}
}

// ---- command handlers ----

// Rounds v to match `fmt.sbprintf("%.4f", v)` + `strconv.parse_f64` bit-for-bit
// (round-half-to-even, preserving -0.0 sign bit, zero heap allocations).
@(private = "package")
mod_round_metric :: proc(v: f64) -> f64 {
	if math.is_nan(v) || math.is_inf(v, 0) || math.abs(v) >= 4.503599627370496e15 do return v
	buf: [64]u8
	s := fmt.bprintf(buf[:], "%.4f", v)
	parsed, ok := strconv.parse_f64(s)
	if !ok do return v
	if parsed == 0 && strings.has_prefix(s, "-") && !math.sign_bit(parsed) {
		return math.copy_sign(f64(0), f64(-1))
	}
	return parsed
}

@(private = "file")
mod_caps_names :: proc(caps: Mod_Caps, allocator := context.temp_allocator) -> []string {
	if caps == {} do return nil
	out := make([dynamic]string, 0, card(caps), allocator)
	for c in Mod_Cap {
		if c in caps do append(&out, enum_wire_name(c))
	}
	return out[:]
}

@(private = "package")
mod_list_collect :: proc(allocator := context.temp_allocator) -> (out: Atlas_Wire_Mod_List) {
	mod_host_ensure_init()
	ids := make([dynamic]string, 0, len(mod_host.mods), context.temp_allocator)
	for id, _ in mod_host.mods do append(&ids, id)
	slice.sort(ids[:])

	cmd_counts: map[string]int
	cmd_counts_ptr: ^map[string]int = nil
	if mod_any_uses_command_metric() {
		cmd_counts, _ = mod_build_command_counts(context.temp_allocator)
		cmd_counts_ptr = &cmd_counts
	}

	out = {
		enabled = state.settings.mods_enabled,
		paused  = state.settings.mods_paused,
		dial    = SAFETY_DIAL_NAMES[safety_dial_of(.Mods)],
	}
	if len(ids) == 0 do return

	mods := make([]Atlas_Wire_Mod, len(ids), allocator)
	for id, idx in ids {
		r := mod_host.mods[id]
		dm := mod_display_manifest(r)
		name := dm != nil && dm.name != "" ? dm.name : r.id
		ver := dm != nil ? dm.version : ""
		desc := dm != nil ? dm.description : ""
		cby := dm != nil ? dm.created_by : ""
		claim := dm != nil ? dm.claim : ""
		metric := dm != nil ? dm.metric : ""
		st := mod_status(r)
		cur_hash := r.has_candidate ? r.candidate.hash : (r.has_approved ? r.approved.hash : "")
		approved_caps := r.has_approved ? r.approved.manifest.capabilities : Mod_Caps{}
		pending_caps := r.has_candidate ? r.candidate.manifest.capabilities : Mod_Caps{}
		err_txt := r.last_error != "" ? r.last_error : r.disk_error
		cur_metric := mod_effective_current_metric(r, cmd_counts_ptr)
		shown := r.has_approved ? &r.approved.manifest : dm

		actions := make([dynamic]Atlas_Wire_Mod_Action, 0, 0, allocator)
		for act in state.mod_actions {
			if act.mod_id != id do continue
			append(&actions, Atlas_Wire_Mod_Action{
				action_id = strings.clone(act.action_id, allocator),
				title     = strings.clone(act.title, allocator),
				subtitle  = strings.clone(act.subtitle, allocator),
			})
		}

		mods[idx] = {
			id                = strings.clone(r.id, allocator),
			name              = strings.clone(name, allocator),
			version           = strings.clone(ver, allocator),
			description       = strings.clone(desc, allocator),
			created_by        = strings.clone(cby, allocator),
			claim             = strings.clone(claim, allocator),
			metric            = strings.clone(metric, allocator),
			status            = enum_wire_name(st),
			hold              = enum_wire_name(r.hold),
			hash              = strings.clone(cur_hash, allocator),
			approved_hash     = r.has_approved ? strings.clone(r.approved.hash, allocator) : "",
			has_previous      = r.has_prev_backup,
			caps              = mod_caps_names(approved_caps, allocator),
			pending_caps      = mod_caps_names(pending_caps, allocator),
			errors            = r.error_count,
			use_count         = r.use_count,
			error_count_total = r.error_count_total,
			total_ms          = r.total_ms,
			last_used_ts      = r.last_used_ts,
			first_seen_ts     = r.first_seen_ts,
			baseline_metric   = mod_round_metric(r.baseline_metric),
			current_metric    = mod_round_metric(cur_metric),
			archived          = r.archived,
			last_error        = strings.clone(err_txt, allocator),
			host_mode         = enum_wire_name(r.host_mode),
			icon              = shown != nil && shown.icon != "" ? strings.clone(shown.icon, allocator) : MOD_ICON_DEFAULT,
			open              = r.has_approved && r.approved.manifest.open != "" ? strings.clone(r.approved.manifest.open, allocator) : "details",
			actions           = actions[:],
		}
	}
	out.mods = mods
	return
}

apply_mod_list :: proc(c: Mod_List) -> (Result, bool) {
	out := mod_list_collect(context.temp_allocator)
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"enabled":`)
	strings.write_string(&b, out.enabled ? "true" : "false")
	strings.write_string(&b, `,"paused":`)
	strings.write_string(&b, out.paused ? "true" : "false")
	strings.write_string(&b, `,"dial":`)
	json_quote(&b, out.dial)
	strings.write_string(&b, `,"mods":[`)
	for m, idx in out.mods {
		if idx > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"id":`)
		json_quote(&b, m.id)
		strings.write_string(&b, `,"name":`)
		json_quote(&b, m.name)
		strings.write_string(&b, `,"version":`)
		json_quote(&b, m.version)
		strings.write_string(&b, `,"description":`)
		json_quote(&b, m.description)
		strings.write_string(&b, `,"created_by":`)
		json_quote(&b, m.created_by)
		strings.write_string(&b, `,"claim":`)
		json_quote(&b, m.claim)
		strings.write_string(&b, `,"metric":`)
		json_quote(&b, m.metric)
		strings.write_string(&b, `,"status":`)
		json_quote(&b, m.status)
		strings.write_string(&b, `,"hold":`)
		json_quote(&b, m.hold)
		strings.write_string(&b, `,"hash":`)
		json_quote(&b, m.hash)
		// the approved version's own (hash is a waiting version's while one waits): what Enable
		// sends, so re-enabling a held mod never approves what waits (apply_mod_approve)
		strings.write_string(&b, `,"approved_hash":`)
		json_quote(&b, m.approved_hash)
		// mod_revert has an earlier version to go back to (else it only turns the mod off)
		fmt.sbprintf(&b, `,"has_previous":%v`, m.has_previous)
		strings.write_string(&b, `,"caps":[`)
		for cap, ci in m.caps {
			if ci > 0 do strings.write_byte(&b, ',')
			json_quote(&b, cap)
		}
		strings.write_string(&b, `],"pending_caps":[`)
		for cap, ci in m.pending_caps {
			if ci > 0 do strings.write_byte(&b, ',')
			json_quote(&b, cap)
		}
		strings.write_string(&b, `],"errors":`)
		strings.write_int(&b, m.errors)
		fmt.sbprintf(&b, `,"use_count":%d,"error_count_total":%d,"total_ms":%d,"last_used_ts":%d,"first_seen_ts":%d,"baseline_metric":%.4f,"current_metric":%.4f,"archived":%v`,
			m.use_count, m.error_count_total, m.total_ms, m.last_used_ts, m.first_seen_ts, m.baseline_metric, m.current_metric, m.archived)
		strings.write_string(&b, `,"last_error":`)
		json_quote(&b, m.last_error)
		strings.write_string(&b, `,"host_mode":`)
		json_quote(&b, m.host_mode)
		// its card (mod_open.odin): the glyph, and what a click does, from the version you approved
		// only (a pending one changes neither until you approve it)
		strings.write_string(&b, `,"icon":`)
		json_quote(&b, m.icon)
		strings.write_string(&b, `,"open":`)
		json_quote(&b, m.open)
		// what the approved version adds, and what a waiting one would (only when it adds anything)
		if r := mod_host.mods[m.id]; r != nil {
			if r.has_approved do mod_contributes_write(&b, "contributes", &r.approved.manifest)
			if r.has_candidate do mod_contributes_write(&b, "pending_contributes", &r.candidate.manifest)
		}
		strings.write_string(&b, `,"actions":[`)
		for act, ac in m.actions {
			if ac > 0 do strings.write_byte(&b, ',')
			strings.write_string(&b, `{"action_id":`)
			json_quote(&b, act.action_id)
			strings.write_string(&b, `,"title":`)
			json_quote(&b, act.title)
			strings.write_string(&b, `,"subtitle":`)
			json_quote(&b, act.subtitle)
			strings.write_byte(&b, '}')
		}
		strings.write_string(&b, "]}")
	}
	strings.write_string(&b, "]}")
	return {ok = true, data = strings.to_string(b)}, false
}

// Read-only drift check: hashes each approved mod on disk and sets r.drift without changing
// gating, holds, or running bytes.
apply_mod_check :: proc(c: Mod_Check) -> (Result, bool) {
	mod_host_ensure_init()
	mods_ui_gen += 1 // the window's mods.ui_bundle is looked at again (mods_ui_bundle_stamp)
	res, ch := apply_ledger_check(Ledger_Check{kind = "mod"})
	root := mod_mods_dir(context.temp_allocator)
	for id, r in mod_host.mods {
		was := r.drift
		defer if r.drift != was do mod_host.uses_moved = true // a check's drift shows (mod_host_tick), whoever asked
		if !r.has_approved {
			r.drift = false
			continue
		}
		if root == "" {
			r.drift = true
			continue
		}
		dir_fd, _, dok, _ := mod_open_dir_checked(root, id)
		if !dok {
			r.drift = true
			continue
		}
		d, rerr := mod_disk_read(dir_fd)
		posix.close(dir_fd)
		if rerr != "" {
			r.drift = true
			continue
		}
		disk_hash := mod_snapshot_hash(d.toml, d.lua, context.temp_allocator, d.ui, d.js)
		r.drift = disk_hash != r.approved.hash
	}
	return res, ch
}

apply_mod_reload :: proc(c: Mod_Reload) -> (Result, bool) {
	mod_host_ensure_init()
	mods_ui_gen += 1 // the window's mods.ui_bundle is looked at again (mods_ui_bundle_stamp)
	root := mod_mods_dir(context.temp_allocator)
	if root == "" do return fail("no mods directory"), false

	if c.id != "" {
		if !mod_id_ok(c.id) do return fail("invalid mod_id"), false
		ok, err := mod_refresh(c.id)
		if !ok {
			if r, has := mod_host.mods[c.id]; has && r.has_approved {
				return fail(fmt.tprintf("reload failed (last good version kept running): %s", err)), false
			}
			return fail(err), false
		}
		r := mod_host.mods[c.id]
		if r.hold == .None {
			a := runtime.heap_allocator()
			r.error_count = 0
			delete(r.last_error, a)
			r.last_error = ""
		}
		if mods_active() do mod_host_reconcile()
		return {ok = true, data = fmt.tprintf(`{{"id":"%s","status":"%s"}}`, r.id, enum_wire_name(mod_status(r)))}, true
	}

	// Reload All: refresh every directory under <data_dir>/mods/ and detect deleted directories
	// while preserving all records and holds.
	on_disk := make(map[string]bool, 8, context.temp_allocator)
	if os.is_dir(root) {
		if entries, err := os.read_all_directory_by_path(root, context.temp_allocator); err == nil {
			for e in entries {
				if !mod_id_ok(e.name) do continue
				on_disk[e.name] = true
				_, _ = mod_refresh(e.name)
			}
		}
	}
	a := runtime.heap_allocator()
	removed_any := false
	for id, r in mod_host.mods {
		if id in on_disk do continue
		// Directory removed from disk: stop host and clear snapshots, but KEEP record and hold!
		mod_prompt_cancel_for_mod(id)
		socket_revoke_mod_token(id)
		mod_actions_remove_for_mod(id)
		mod_host_stop_mod_host(id)
		harness_overlays_deactivate_for_mod(id)
		if r.has_approved {
			mod_snapshot_free(&r.approved)
			r.has_approved = false
			removed_any = true
		}
		if r.has_candidate {
			mod_snapshot_free(&r.candidate)
			r.has_candidate = false
		}
		delete(r.dir, a)
		r.dir = ""
		r.host_mode = .None
		r.drift = false
	}
	if removed_any do mod_state_save()
	if mods_active() do mod_host_reconcile()
	return {ok = true, data = fmt.tprintf(`{{"count":%d}}`, len(mod_host.mods))}, true
}

// The files a proposal, a granted edit or a revert writes: mod.toml, and the worker it has, if any.
@(private = "file")
Mod_Files :: struct {
	toml, lua, js: string,
}

@(private = "file")
mod_files_worker :: proc(f: Mod_Files) -> (name, body: string) {
	if f.js != "" do return MOD_WORKER_FILE, f.js
	if f.lua != "" do return MOD_ENTRY_FILE, f.lua
	return "", ""
}

// Project exactly the installed files into the ordinary directory
// digest. All other siblings still pass through the checked tree walker.
@(private = "file")
mod_plan_install :: proc(d: ^Ledger_Data, item: Ledger_Record_Item, new: Mod_Files) -> (Ledger_Record_Plan, string) {
	files := make(map[string]string, 2, context.temp_allocator)
	files[MOD_MANIFEST_FILE] = new.toml
	if name, body := mod_files_worker(new); name != "" do files[name] = body
	return ledger_plan_records(d, []Ledger_Record_Item{item}, nil, nil, files)
}

// Writes new over the mod's folder and publishes plan, or puts everything back. It never removes a
// file, so a mod keeps the kind of worker it has: another kind is the user's to change on disk.
@(private = "file")
mod_install_files :: proc(plan: Ledger_Record_Plan, id: string, new: Mod_Files, local: bool, expect_hash := "") -> (old: Mod_Files, had_prev: bool, err: string) {
	root := mod_mods_dir()
	if root == "" || !private_dir(root) do return {}, false, "cannot create mods directory"
	dir := fmt.tprintf("%s/%s", strings.trim_right(root, "/"), id)
	if !os.is_dir(dir) && os.make_directory_all(dir, {.Read_User, .Write_User, .Execute_User}) != nil do return {}, false, "cannot create mod directory"
	fd, canon, ok, why := mod_open_dir_checked(root, id)
	if !ok do return {}, false, why
	defer posix.close(fd)
	if canon != plan.entries[0].path do return {}, false, "mod directory changed"
	worker, worker_body := mod_files_worker(new)
	for name in ([]string{MOD_WORKER_FILE, MOD_ENTRY_FILE}) {
		if name != worker && os.exists(fmt.tprintf("%s/%s", canon, name)) do return {}, false, fmt.tprintf("this mod has %s: a proposal cannot replace it with %s; remove it from the mod's folder first, or propose another mod id", name, worker == "" ? "no worker" : worker)
	}
	made_worker_dir := false
	if worker == MOD_WORKER_FILE {
		made_worker_dir = posix.mkdirat(fd, MOD_WORKER_DIR, {.IRUSR, .IWUSR, .IXUSR}) == .OK
		if !made_worker_dir && posix.errno() != .EEXIST do return {}, false, "cannot create the worker folder"
	}
	defer if err != "" && made_worker_dir do posix.unlinkat(fd, MOD_WORKER_DIR, {.REMOVEDIR}) // empty again: rolled back
	names := [2]string{MOD_MANIFEST_FILE, worker}
	count := worker == "" ? 1 : 2
	original, installed: [2]Ledger_Target
	previous: [2]string
	for name, i in names[:count] {
		original[i], why = ledger_capture_target(fmt.tprintf("%s/%s", canon, name))
		if why != "" do return {}, false, why
		if original[i].digest == "missing" do continue
		r := fsio_read(original[i].path, {max_bytes = i == 0 ? MOD_MANIFEST_MAX : MOD_SCRIPT_MAX, nofollow = true, check_growth = true, use_fsnap = false})
		if r.err != .None do return {}, false, fmt.tprintf("cannot read %s", name)
		previous[i] = r.text
		if ledger_payload_hash(LEDGER_FILE_DOMAIN, previous[i], context.temp_allocator) != original[i].digest do return {}, false, "mod changed on disk"
	}
	old = {toml = previous[0], js = worker == MOD_WORKER_FILE ? previous[1] : "", lua = worker == MOD_ENTRY_FILE ? previous[1] : ""}
	// expect_hash: the revision checked before (a granted write, an undo): still the one replaced
	if expect_hash != "" {
		ui_body, uok, uerr := mod_ui_read(fd)
		if !uok do return {}, false, uerr
		if mod_snapshot_hash(old.toml, old.lua, ui_src = ui_body, js_src = old.js) != expect_hash do return {}, false, "mod changed on disk"
	}
	if !local && original[0].digest != "missing" {
		if m, valid, _ := mod_manifest_parse(previous[0], expected_id = id, allocator = context.temp_allocator); valid && m.created_by == "user" {
			return {}, false, "cannot overwrite user-owned mod; propose a separate mod id instead"
		}
	}
	bodies := [2]string{new.toml, worker_body}
	for body, i in bodies[:count] {
		installed[i], why = ledger_install(original[i], body)
		if why != "" do break
	}
	if why == "" do why = ledger_publish_batch(plan)
	if why != "" {
		partial := false
		#reverse for target, i in installed do if target.path != "" && ledger_rollback(target, original[i], previous[i]) != "" do partial = true
		if partial do why = fmt.tprintf("%s; could not safely restore previous mod files", why)
		return {}, false, why
	}
	return old, original[0].digest != "missing" && (count == 1 || original[1].digest != "missing"), ""
}

apply_mod_propose :: proc(c: Mod_Propose, caller: Caller) -> (Result, bool) {
	mod_host_ensure_init()
	if !mod_id_ok(c.id) do return fail("invalid mod_id"), false

	is_local_user := (caller.kind == .UI || caller.kind == .Internal) && !caller_from_hub(caller) && !caller_from_web(caller)

	// Build & validate snapshot (including the syntax check) BEFORE writing any files to disk.
	a := runtime.heap_allocator()
	existing, has_existing := mod_host.mods[c.id]
	// A proposal carries mod.toml and the worker only; its ui/ files stay as they are. An approved
	// mod's new version keeps the approved ui/ bytes (ones changed on disk since stay drift until the
	// user approves them); only a mod with no approved version takes the ones on disk.
	ui_src := ""
	if has_existing && existing.has_approved {
		ui_src = existing.approved.ui_src
	} else {
		uerr: string
		ui_src, uerr = mod_ui_on_disk(c.id)
		if uerr != "" do return fail(uerr), false
	}
	snap, sok, serr := mod_snapshot_from_bytes(c.id, c.manifest_toml, c.init_lua, check_syntax = true, a = a, ui_src = ui_src, js_src = c.worker_js)
	// Agents / non-local callers never take over a user-owned mod: an edit keeps created_by =
	// "user" and goes through the user's agent access (delegation.odin), else it is a preview.
	user_owned := has_existing && !is_local_user && mod_user_owned(existing)
	if user_owned && (!sok || snap.manifest.created_by != "user") {
		if sok do mod_snapshot_free(&snap)
		return fail("cannot overwrite user-owned mod; propose a separate mod id instead"), false
	}
	if !sok do return fail(serr), false
	snap_owned := true
	defer if snap_owned do mod_snapshot_free(&snap)
	if user_owned do return mod_propose_delegated(existing, c, &snap, &snap_owned, caller)

	if !is_local_user && snap.manifest.created_by == "user" {
		return fail("non-local callers cannot create a mod with created_by = \"user\""), false
	}

	origin: Mod_Origin = is_local_user ? .Local_User : .Agent
	// Enforce active agent-made mods cap BEFORE writing files if this proposal would become active immediately.
	accepted := mod_policy_accepts(&snap, has_existing && existing.has_approved ? &existing.approved : nil, origin)
	if accepted {
		next_hold := has_existing ? existing.hold : Mod_Hold.None
		if mod_would_exceed_agent_cap(has_existing ? existing : nil, snap.manifest, next_hold) {
			return fail(mod_agent_cap_error()), false
		}
	}

	root := mod_mods_dir(context.temp_allocator)
	if root == "" do return fail("no mods directory"), false
	who := is_local_user ? "user" : (snap.manifest.created_by != "" ? snap.manifest.created_by : "agent")
	why := c.why != "" ? c.why : "proposed mod"

	// mod_offer does not record unchanged approved bytes or an already
	// parked candidate. Avoid both writes only when disk still agrees.
	already_approved := has_existing && existing.has_approved && existing.approved.hash == snap.hash
	already_parked := has_existing && !accepted && existing.has_candidate && existing.candidate.hash == snap.hash
	if already_approved || already_parked {
		disk, canon, ok, _ := mod_snapshot_read(root, c.id, false, context.temp_allocator)
		if ok && disk.hash == snap.hash && canon == existing.dir {
			snap_owned = false
			if offered, err := mod_offer(existing, snap, origin, who, why); !offered do return fail(err), false
			return {ok = true, data = fmt.tprintf(`{{"id":"%s","status":"%s","host_mode":"%s"}}`, existing.id, enum_wire_name(mod_status(existing)), enum_wire_name(existing.host_mode))}, true
		}
	}

	snap_owned = false
	r, err := mod_install_snapshot(c.id, snap, origin, who, why, accepted || already_approved, is_local_user)
	if err != "" do return fail(err), false
	return {
		ok   = true,
		data = fmt.tprintf(`{{"id":"%s","status":"%s","host_mode":"%s"}}`, r.id, enum_wire_name(mod_status(r)), enum_wire_name(r.host_mode)),
	}, true
}

// The user made it: in memory (shown or approved manifest) says created_by = "user".
@(private = "file")
mod_user_owned :: proc(r: ^Mod_Record) -> bool {
	dm := mod_display_manifest(r)
	return (dm != nil && dm.created_by == "user") || (r.has_approved && r.approved.manifest.created_by == "user")
}

// Writes a validated snapshot's files but ui/ (ledger first, rolled back on failure), then offers it
// to the record and reloads. Takes ownership of snap. active: its ledger entry is active (else
// pending); local: may overwrite a user-owned mod (the user, their agent access, their undo).
// drop_worker: snap has no worker and the folder's goes too (an undo to before there was one).
@(private = "file")
mod_install_snapshot :: proc(id: string, snap: Mod_Snapshot, origin: Mod_Origin, who, why: string, active, local: bool, expect_hash := "", drop_worker := false) -> (r: ^Mod_Record, err: string) {
	assert(!drop_worker || snap.js_src == "" && snap.lua_src == "" && expect_hash != "")
	snap := snap
	root := mod_mods_dir(context.temp_allocator)
	if root == "" {
		mod_snapshot_free(&snap)
		return nil, "no mods directory"
	}
	a := runtime.heap_allocator()
	new := Mod_Files{toml = snap.toml_src, lua = snap.lua_src, js = snap.js_src}
	prev: Mod_Files
	canon_dir: string
	had_prev := false
	{
		d, aerr := ledger_begin_admission()
		defer ledger_end_admission()
		if aerr != "" {
			mod_snapshot_free(&snap)
			return nil, aerr
		}
		expect := expect_hash
		dropped: Mod_Files
		if drop_worker {
			dropped, expect, aerr = mod_worker_drop(root, id, expect_hash)
			if aerr != "" {
				mod_snapshot_free(&snap)
				return nil, aerr
			}
		}
		defer if drop_worker && err != "" do if perr := mod_worker_put_back(root, id, dropped); perr != "" do err = fmt.tprintf("%s; could not put back the worker: %s", err, perr)
		item := Ledger_Record_Item{
			id = fmt.tprintf("mod:%s", id), kind = .Mod, path = fmt.tprintf("%s/%s", root, id), who = who, why = why,
			status = active ? .Active : .Pending,
			diff_summary = fmt.tprintf("mod %s v%s caps=%s", id, snap.manifest.version, mod_caps_json(snap.manifest.capabilities, context.temp_allocator)),
		}
		plan, perr := mod_plan_install(&d, item, new)
		if perr != "" {
			mod_snapshot_free(&snap)
			return nil, perr
		}
		canon_dir = plan.entries[0].path
		ierr: string
		prev, had_prev, ierr = mod_install_files(plan, id, new, local, expect)
		if ierr != "" {
			mod_snapshot_free(&snap)
			return nil, ierr
		}
		if drop_worker do prev.js, prev.lua = dropped.js, dropped.lua
	}

	r = mod_record_get_or_create(id)
	delete(r.dir, a)
	r.dir = strings.clone(canon_dir, a)
	delete(r.disk_error, a)
	r.disk_error = ""
	// kept only while a revert can write it back: a mod that just got its first worker has none
	if had_prev || r.has_prev_backup && ((r.prev_worker_js != "") != (new.js != "") || (r.prev_init_lua != "") != (new.lua != "")) do mod_backup_set(r, prev, had_prev)
	if ook, oerr := mod_offer(r, snap, origin, who, why, record_ledger = false); !ook do return nil, oerr
	if mod_should_run(r) do mod_host_reconcile()
	return r, ""
}

// Removes the worker of the mod whose folder is still expect_hash, and its worker/ folder when that
// is then empty. dropped: what it was; rest: the folder's hash without it.
@(private = "file")
mod_worker_drop :: proc(root, id, expect_hash: string) -> (dropped: Mod_Files, rest, err: string) {
	disk, dir, ok, derr := mod_snapshot_read(root, id, false, context.temp_allocator)
	if !ok do return {}, "", derr
	if disk.hash != expect_hash do return {}, "", "mod changed on disk"
	dropped = {js = disk.js_src, lua = disk.lua_src}
	name, body := mod_files_worker(dropped)
	if name == "" do return {}, "", "this mod has no worker"
	path := fmt.tprintf("%s/%s", dir, name)
	t: Ledger_Target
	if t, err = ledger_capture_target(path); err != "" do return {}, "", err
	if t.digest != ledger_payload_hash(LEDGER_FILE_DOMAIN, body, context.temp_allocator) do return {}, "", "mod changed on disk"
	if err = ledger_rollback(t, {path = t.path, parent = t.parent, digest = "missing"}, ""); err != "" {
		_ = mod_worker_put_back(root, id, dropped) // removed, but not confirmed; else it is still there
		return {}, "", err
	}
	if name == MOD_WORKER_FILE do posix.rmdir(strings.clone_to_cstring(fmt.tprintf("%s/%s", dir, MOD_WORKER_DIR), context.temp_allocator)) // kept when it holds more
	return dropped, mod_snapshot_hash(disk.toml_src, "", ui_src = disk.ui_src), ""
}

@(private = "file")
mod_worker_put_back :: proc(root, id: string, dropped: Mod_Files) -> string {
	fd, dir, ok, why := mod_open_dir_checked(root, id)
	if !ok do return why
	defer posix.close(fd)
	name, body := mod_files_worker(dropped)
	if name == MOD_WORKER_FILE do posix.mkdirat(fd, MOD_WORKER_DIR, {.IRUSR, .IWUSR, .IXUSR}) // there: fine
	t: Ledger_Target
	if t, why = ledger_capture_target(fmt.tprintf("%s/%s", dir, name)); why != "" do return why
	if t.digest != "missing" do return "another one is there"
	_, why = ledger_install(t, body)
	return why
}

// The version a revert goes back to (has: false forgets it).
@(private = "file")
mod_backup_set :: proc(r: ^Mod_Record, f: Mod_Files, has: bool) {
	a := runtime.heap_allocator()
	delete(r.prev_manifest_toml, a)
	delete(r.prev_init_lua, a)
	delete(r.prev_worker_js, a)
	r.prev_manifest_toml, r.prev_init_lua, r.prev_worker_js = "", "", ""
	if has {
		r.prev_manifest_toml = strings.clone(f.toml, a)
		r.prev_init_lua = strings.clone(f.lua, a)
		r.prev_worker_js = strings.clone(f.js, a)
	}
	r.has_prev_backup = has
}

// Capabilities that amount to running code: commands (exec), typing into shells and agent tabs
// (send_text), opening processes (run_process), writing files (file_write) or acting on the web
// (network). A mod holding one has its code as an executable payload.
MOD_CAPS_RUN_CODE :: Mod_Caps{.Exec, .Send_Text, .Run_Process, .File_Write, .Network, .Harness_Overlay}

// What makes an edit to a user's mod material even inside a grant (Release-Plan §04 step 4):
// new execution powers. The code of a mod that can run code is its executable payload, so any
// change to it waits for the user's approval (hash-pinned, W01 §2.2); a first worker and added
// capabilities need one decision.
@(private = "file")
mod_grant_material :: proc(r: ^Mod_Record, disk: Mod_Snapshot, cand: ^Mod_Snapshot) -> string {
	base := r.has_approved ? r.approved.manifest.capabilities : disk.manifest.capabilities
	if (cand.manifest.capabilities | base) & MOD_CAPS_RUN_CODE != {} && cand.hash != disk.hash {
		return "this mod can run commands, type into tabs, write files or use the network: a new version of it needs your approval"
	}
	if disk.js_src == "" && disk.lua_src == "" && (cand.js_src != "" || cand.lua_src != "") {
		return "this change gives the mod its first worker, code that runs without a window: it needs your approval"
	}
	if added := cand.manifest.capabilities - base; added != {} {
		return fmt.tprintf("this change adds capabilities %s: it needs your decision", mod_caps_json(added, context.temp_allocator))
	}
	return ""
}

// A non-local caller's edit of a user-owned mod: written in place under an active grant naming
// that mod (one history group, undoable), else a non-writing preview, never a silent refusal.
@(private = "file")
mod_propose_delegated :: proc(r: ^Mod_Record, c: Mod_Propose, snap: ^Mod_Snapshot, snap_owned: ^bool, caller: Caller) -> (Result, bool) {
	root := mod_mods_dir(context.temp_allocator)
	if root == "" do return fail("no mods directory"), false
	disk, _, dok, derr := mod_snapshot_read(root, c.id, false, context.temp_allocator)
	if !dok do return fail(derr), false
	if disk.manifest.created_by != "user" do return fail("cannot overwrite user-owned mod; propose a separate mod id instead"), false
	// the ui/ files of this one read of the folder, the one checked against the approved hash below
	if snap.ui_src != disk.ui_src {
		ha := runtime.heap_allocator()
		delete(snap.ui_src, ha)
		delete(snap.hash, ha)
		snap.ui_src = strings.clone(disk.ui_src, ha)
		snap.hash = mod_snapshot_hash(snap.toml_src, snap.lua_src, ha, snap.ui_src, snap.js_src)
	}
	s := delegation_store()
	target := Grant_Target{.Mod, c.id}
	ticket, decision := delegation_begin(s, delegation_caller_of(caller), .Mod_Source, target, disk.hash)
	conflict := ""
	if _, allowed := decision.(Grant_Allow); allowed {
		if !r.has_approved || disk.hash != r.approved.hash {
			// out-of-band bytes the user never approved: never the base of an agent's edit (its
			// undo would install them as the user's own)
			decision = Grant_Ask_Material{"this mod on disk is not the version you approved: approve or revert it before an agent edits it"}
		} else if why := mod_grant_material(r, disk, snap); why != "" {
			decision = Grant_Ask_Material{why}
		} else if c.base_hash != disk.hash {
			conflict = c.base_hash == "" ? "send base_hash: the revision (mod_list hash) this edit was made from" : "the mod changed since that revision: read it again"
		}
	}
	if deny, denied := decision.(Grant_Deny); denied do return fail(deny.why), false
	if _, allowed := decision.(Grant_Allow); !allowed || conflict != "" {
		name, why := decision_name(decision)
		if conflict != "" do name, why = "conflict", conflict
		b := strings.builder_make(context.temp_allocator)
		fmt.sbprintf(&b, `{{"id":"%s","status":"%s","applied":false,"decision":"%s","why":`, r.id, enum_wire_name(mod_status(r)), name)
		json_quote(&b, why)
		fmt.sbprintf(&b, `,"preview":{{"hash":"%s","current_hash":"%s","manifest_changed":%v,"script_changed":%v}}}}`,
			snap.hash, disk.hash, snap.toml_src != disk.toml_src, snap.lua_src != disk.lua_src || snap.js_src != disk.js_src)
		return {ok = true, data = strings.to_string(b)}, false
	}
	if snap.hash == disk.hash do return {ok = true, data = fmt.tprintf(`{{"id":"%s","status":"%s","applied":true,"decision":"allow","unchanged":true}}`, r.id, enum_wire_name(mod_status(r)))}, false

	// Commit: the grant and the revision on disk again, then the history entry, then the files.
	now_disk, _, nok, nerr := mod_snapshot_read(root, c.id, false, context.temp_allocator)
	if !nok do return fail(nerr), false
	if now_disk.hash != c.base_hash do return fail("the mod changed since that revision: read it again"), false
	recheck := delegation_commit_check(s, ticket, now_disk.hash)
	if deny, denied := recheck.(Grant_Deny); denied do return fail(deny.why), false
	base := [2]Grant_Group_File{{MOD_MANIFEST_FILE, disk.toml_src}, disk.js_src != "" ? {GRANT_BASE_WORKER, disk.js_src} : {MOD_ENTRY_FILE, disk.lua_src}}
	bases := disk.js_src == "" && disk.lua_src == "" ? base[:1] : base[:]
	group, undo_text, rerr := delegation_record(s, ticket, disk.hash, snap.hash, bases, delegation_now())
	if rerr != "" do return fail(rerr), false
	who := fmt.tprintf("grant:%d", ticket.grant_id)
	why := c.why != "" ? c.why : "agent edit under agent access"
	snap_owned^ = false
	rec, err := mod_install_snapshot(c.id, snap^, .Granted, who, why, true, true, expect_hash = c.base_hash)
	if err != "" {
		delegation_rollback(s, undo_text, group)
		return fail(err), false
	}
	return {ok = true, data = fmt.tprintf(`{{"id":"%s","status":"%s","host_mode":"%s","applied":true,"decision":"allow","grant":%d,"group":%d}}`,
		rec.id, enum_wire_name(mod_status(rec)), enum_wire_name(rec.host_mode), ticket.grant_id, group)}, true
}

// A history group's saved base files as a mod's sources.
mod_grant_base_sources :: proc(files: []Grant_Group_File) -> (toml, lua, js: string) {
	for f in files do switch f.name {
	case MOD_MANIFEST_FILE: toml = f.base
	case MOD_ENTRY_FILE:    lua = f.base
	case GRANT_BASE_WORKER: js = f.base
	}
	return
}

// Undo of a delegation history group (delegation.odin): puts back the group's base files only
// while the mod on disk is still the agent's last write (expect_hash); otherwise reports the
// current revision as a conflict and writes nothing. The base loads by itself only within what
// is approved now (mod_policy_accepts, .Granted); more capabilities, or code-running ones that
// are not the approved bytes, wait for the user's approval like any other new version. A base without
// a worker takes away the one the folder has now.
mod_grant_restore :: proc(id: string, files: []Grant_Group_File, expect_hash, why: string) -> (current: string, conflict: bool, err: string) {
	mod_host_ensure_init()
	if !mod_id_ok(id) do return "", false, "invalid mod_id"
	root := mod_mods_dir(context.temp_allocator)
	if root == "" do return "", false, "no mods directory"
	disk, _, ok, derr := mod_snapshot_read(root, id, false, context.temp_allocator)
	if !ok do return "", false, derr
	if disk.hash != expect_hash do return disk.hash, true, ""
	toml, lua, js := mod_grant_base_sources(files)
	snap, sok, serr := mod_snapshot_from_bytes(id, toml, lua, check_syntax = true, a = runtime.heap_allocator(), ui_src = disk.ui_src, js_src = js) // ui/ stays on disk
	if !sok do return "", false, serr
	if snap.manifest.created_by != "user" {
		mod_snapshot_free(&snap)
		return "", false, "the saved base is not the user's mod"
	}
	r := mod_host.mods[id]
	accepted := mod_policy_accepts(&snap, r != nil && r.has_approved ? &r.approved : nil, .Granted)
	drop := js == "" && lua == "" && (disk.js_src != "" || disk.lua_src != "")
	if _, ierr := mod_install_snapshot(id, snap, .Granted, "user", why, accepted, true, expect_hash = expect_hash, drop_worker = drop); ierr != "" do return "", false, ierr
	return disk.hash, false, ""
}

apply_mod_approve :: proc(c: Mod_Approve) -> (Result, bool) {
	mod_host_ensure_init()
	mods_ui_gen += 1 // the window's mods.ui_bundle is looked at again (mods_ui_bundle_stamp)
	if !mod_id_ok(c.id) do return fail("invalid mod_id"), false
	r, has := mod_host.mods[c.id]
	if !has do return fail("unknown mod"), false

	// Distinguish re-enabling an already-approved version from promoting a pending candidate:
	// if caller passes an explicit hash matching r.approved (and differing from r.candidate),
	// only clear the hold without promoting the unreviewed candidate.
	promote_candidate := false
	if r.has_candidate {
		if c.hash != "" && r.has_approved && c.hash == r.approved.hash && c.hash != r.candidate.hash {
			promote_candidate = false
		} else if c.hash != "" && c.hash != r.candidate.hash {
			return fail("mod changed since you viewed it; refresh and review before approving"), false
		} else {
			promote_candidate = true
		}
	} else if r.has_approved {
		if c.hash != "" && c.hash != r.approved.hash {
			return fail("mod changed since you viewed it; refresh and review before approving"), false
		}
	} else {
		return fail("mod has no valid version to approve"), false
	}

	// Enforce active agent-made mods cap before promoting / re-enabling.
	next_manifest := promote_candidate ? r.candidate.manifest : r.approved.manifest
	if mod_would_exceed_agent_cap(r, next_manifest, .None) {
		return fail(mod_agent_cap_error()), false
	}
	if why := overlay_admit_mod_approval(c.id, r.dir, mod_caps_json(next_manifest.capabilities, context.temp_allocator)); why != "" do return fail(why), false

	a := runtime.heap_allocator()
	if promote_candidate {
		if r.has_approved do mod_snapshot_free(&r.approved)
		r.approved = r.candidate
		r.has_approved = true
		r.candidate = {}
		r.has_candidate = false
		r.drift = false
		if .Display not_in r.approved.manifest.capabilities {
			mod_surfaces_clear_for_mod(r.id)
		}
	}
	was_archived := r.archived
	r.hold = .None
	r.archived = false
	if was_archived {
		r.last_used_ts = time.now()._nsec / 1_000_000_000
	}
	r.error_count = 0
	if r.approved.manifest.baseline_metric >= 0 && r.baseline_metric < 0 {
		r.baseline_metric = r.approved.manifest.baseline_metric
	}
	delete(r.last_error, a)
	r.last_error = ""
	delete(r.disk_error, a)
	r.disk_error = ""
	mod_history_push(r, promote_candidate ? "approved by user" : "enabled by user")
	mod_state_save()

	if mods_active() do mod_host_reconcile()
	return {
		ok   = true,
		data = fmt.tprintf(`{{"id":"%s","status":"%s","host_mode":"%s"}}`, r.id, enum_wire_name(mod_status(r)), enum_wire_name(r.host_mode)),
	}, true
}

@(private = "file")
mod_record_disable :: proc(r: ^Mod_Record, why: string) -> bool {
	if r.dir == "" do return false
	// Disable All can parse a full ledger per mod. Release each attempt's scratch promptly.
	scratch: virtual.Arena
	_ = virtual.arena_init_growing(&scratch)
	defer virtual.arena_destroy(&scratch)
	context.temp_allocator = virtual.arena_allocator(&scratch)
	_, ok, _ := ledger_record_internal(fmt.tprintf("mod:%s", r.id), .Mod, r.dir, "user", why, "held disabled by user", .Active, .Paused)
	return ok
}

apply_mod_disable :: proc(c: Mod_Disable) -> (Result, bool) {
	mod_host_ensure_init()
	mods_ui_gen += 1 // the window's mods.ui_bundle is looked at again (mods_ui_bundle_stamp)
	if !c.all {
		if !mod_id_ok(c.id) do return fail("invalid mod_id"), false
		if c.id not_in mod_host.mods do return fail("unknown mod"), false
	}

	// The unconditional hold save below includes metrics. Suppress the earlier flush
	// during stop-all (also reached via a shared host's reconcile).
	was_dirty := mod_host.metrics_dirty
	mod_host.metrics_dirty = false
	overlays_saved: bool
	if c.all {
		for _, r in mod_host.mods do r.hold = .Disabled
		mod_host_pause_all()
		overlays_saved = harness_overlays_deactivate_all_mod_owned()
	} else {
		r := mod_host.mods[c.id]
		r.hold = .Disabled
		r.host_mode = .None
		mod_prompt_cancel_for_mod(c.id)
		socket_revoke_mod_token(c.id)
		mod_actions_remove_for_mod(c.id)
		mod_host_stop_mod_host(c.id)
		overlays_saved = harness_overlays_deactivate_for_mod(c.id)
		mod_history_push(r, "disabled by user")
	}

	// Finish the emergency stop for every target before any best-effort audit I/O.
	mod_host.metrics_dirty = was_dirty || mod_host.metrics_dirty
	saved := mod_state_save()
	recorded := true
	if c.all {
		for _, r in mod_host.mods {
			if !mod_record_disable(r, "disabled all mods") do recorded = false
		}
	} else {
		recorded = mod_record_disable(mod_host.mods[c.id], "disabled mod")
	}
	warning := ""
	if !recorded || !overlays_saved || !saved {
		what := c.all ? "All mods disabled." : "Disabled."
		audit := c.all ? " Undo history incomplete." : " Not recorded in Undo history."
		warning = fmt.tprintf(`,"warning":"%s%s%s%s"`, what, recorded ? "" : audit,
			overlays_saved ? "" : " Overlay removal not saved.", saved ? "" : " May not stay disabled after restart.")
	}
	data := c.all ? fmt.tprintf(`{{"disabled":"all"%s}}`, warning) : fmt.tprintf(`{{"id":"%s","status":"disabled"%s}}`, c.id, warning)
	return {ok = true, data = data}, true
}

apply_mod_revert :: proc(c: Mod_Revert) -> (Result, bool) {
	mod_host_ensure_init()
	mods_ui_gen += 1 // the window's mods.ui_bundle is looked at again (mods_ui_bundle_stamp)
	if !mod_id_ok(c.id) do return fail("invalid mod_id"), false
	r, has := mod_host.mods[c.id]
	if !has do return fail("unknown mod"), false

	revert_err: string
	reverted := r.has_prev_backup && r.dir != ""
	if r.dir == "" do return fail("no mod directory to record"), false
	{
		d, err := ledger_begin_admission()
		defer ledger_end_admission()
		if err != "" do return fail(err), false
		item := Ledger_Record_Item{id = fmt.tprintf("mod:%s", c.id), kind = .Mod, path = r.dir, who = "user", why = "reverted mod",
		                           status = .Reverted, action = .Reverted, diff_summary = reverted ? "restored previous version" : "disabled mod (no previous backup)"}
		plan: Ledger_Record_Plan
		prev := Mod_Files{toml = r.prev_manifest_toml, lua = r.prev_init_lua, js = r.prev_worker_js}
		if reverted do plan, err = mod_plan_install(&d, item, prev)
		else do plan, err = ledger_plan_batch(&d, []Ledger_Record_Item{item}, nil)
		if err != "" do return fail(err), false
		// Set hold = .Disabled BEFORE stopping host so shared-host reconcile does NOT restart this mod!
		r.hold = .Disabled
		r.host_mode = .None
		mod_prompt_cancel_for_mod(c.id)
		socket_revoke_mod_token(c.id)
		mod_actions_remove_for_mod(c.id)
		mod_host_stop_mod_host(c.id)
		if reverted do _, _, err = mod_install_files(plan, c.id, prev, true)
		else do err = ledger_publish_batch(plan)
		revert_err = err
	}

	// Overlay writers enter the ledger under the overlay lock. Do not
	// acquire that lock until writer exclusion is released.
	harness_overlays_deactivate_for_mod(c.id)
	if revert_err != "" {
		mod_state_save()
		ui_control_plane_input_moved({.Atlas_Mods, .Catalog, .Settings_Overlays})
		return fail(fmt.tprintf("mod disabled; revert failed: %s", revert_err)), false
	}

	if reverted {
		mod_backup_set(r, {}, false)
		// Refresh snapshot from disk while keeping r.hold = .Disabled (do NOT record a new
		// agent ledger entry that would dilute the mod undo circuit breaker).
		_, _ = mod_refresh(c.id, record_ledger = false)
	}
	mod_state_save()
	_ = mod_check_circuit_breaker(apply_pause = true)
	mod_history_push(r, reverted ? "reverted to previous version" : "reverted (disabled; no backup)")
	return {ok = true, data = fmt.tprintf(`{{"id":"%s","status":"disabled","reverted":%s}}`, c.id, reverted ? "true" : "false")}, true
}

apply_mod_register_action :: proc(c: Mod_Register_Action, caller: Caller) -> (Result, bool) {
	if caller.kind != .Mod || !mod_id_ok(caller.mod_id) {
		return fail("mod_register_action is only allowed for mod callers"), false
	}
	if !mod_id_ok(c.action_id) do return fail("invalid action_id"), false
	// the approved mod.toml's [[actions]] that name it as their handler, in the manifest's own words;
	// else one action of the worker's own
	if r, ok := mod_host.mods[caller.mod_id]; ok && r.has_approved {
		b := strings.builder_make(context.temp_allocator)
		n := 0
		for x in r.approved.manifest.actions do if x.handler == c.action_id {
			if why := mod_action_register(caller.mod_id, x.id, x.label, x.description); why != "" do return fail(why), n > 0
			if n > 0 do strings.write_byte(&b, ',')
			json_quote(&b, x.id)
			n += 1
		}
		if n > 0 do return {ok = true, data = fmt.tprintf(`{{"mod_id":"%s","action_id":"%s","actions":[%s]}}`, caller.mod_id, c.action_id, strings.to_string(b))}, true
	}
	title := mod_sanitize_label(c.title, MOD_ACTION_TITLE_MAX, context.temp_allocator)
	if title == "" do return fail("action title is required"), false
	if why := mod_action_register(caller.mod_id, c.action_id, title, mod_sanitize_label(c.subtitle, MOD_ACTION_SUBTITLE_MAX, context.temp_allocator)); why != "" do return fail(why), false
	return {ok = true, data = fmt.tprintf(`{{"mod_id":"%s","action_id":"%s"}}`, caller.mod_id, c.action_id)}, true
}

@(private = "file")
mod_action_register :: proc(mod_id, action_id, title, subtitle: string) -> (err: string) {
	a := runtime.heap_allocator()
	if state.mod_actions.allocator.procedure == nil {
		state.mod_actions = make([dynamic]Mod_Registered_Action, 0, 4, a)
	}
	// Update existing entry if same (mod_id, action_id)
	for &act in state.mod_actions {
		if act.mod_id == mod_id && act.action_id == action_id {
			delete(act.title, a)
			delete(act.subtitle, a)
			act.title = strings.clone(title, a)
			act.subtitle = strings.clone(subtitle, a)
			return ""
		}
	}
	if len(state.mod_actions) >= MOD_ACTIONS_MAX do return "registered mod actions limit reached"
	append(&state.mod_actions, Mod_Registered_Action{
		mod_id    = strings.clone(mod_id, a),
		action_id = strings.clone(action_id, a),
		title     = strings.clone(title, a),
		subtitle  = strings.clone(subtitle, a),
	})
	return ""
}

apply_mod_report_error :: proc(c: Mod_Report_Error, caller: Caller) -> (Result, bool) {
	if caller.kind != .Mod || !mod_id_ok(caller.mod_id) {
		return fail("mod_report_error is only allowed for mod callers"), false
	}
	// Successful handler recovery resets the consecutive error counter.
	if c.kind == "ok" && c.error == "" {
		mod_host_ensure_init()
		if r, ok := mod_host.mods[caller.mod_id]; ok && mod_status(r) == .Loaded {
			r.error_count = 0
		}
		return {
			ok   = true,
			data = fmt.tprintf(`{{"mod_id":"%s","disabled":false}}`, caller.mod_id),
		}, false
	}
	msg := c.kind != "" ? fmt.tprintf("[%s] %s", c.kind, c.error) : c.error
	disabled := mod_record_error(caller.mod_id, msg)
	return {
		ok   = true,
		data = fmt.tprintf(`{{"mod_id":"%s","disabled":%s}}`, caller.mod_id, disabled ? "true" : "false"),
	}, disabled
}

apply_mod_ui_prompt :: proc(c: Mod_UI_Prompt, caller: Caller, request_id: u64) -> (Result, bool) {
	mod_host_ensure_init()
	if caller.kind != .Mod || !mod_id_ok(caller.mod_id) {
		return fail("mod_ui_prompt is only allowed for mod callers"), false
	}
	if c.kind != .Input && c.kind != .Pick {
		return fail("kind must be input or pick"), false
	}
	prompt_text := mod_sanitize_label(c.prompt, MOD_PROMPT_TEXT_MAX, context.temp_allocator)
	if prompt_text == "" do return fail("prompt is required"), false
	if c.kind == .Pick && (len(c.items) == 0 || len(c.items) > MOD_PROMPT_ITEMS_MAX) {
		return fail("pick prompt requires 1..64 items"), false
	}

	// Gate UI prompts on a recent user-triggered mod.action (prevents unprompted focus/input hijacking).
	ts, has_ts := mod_host.last_action_ts[caller.mod_id]
	if !has_ts || time.tick_since(ts) > MOD_PROMPT_ACTION_WINDOW {
		return fail("mod_ui_prompt requires a recent user-triggered mod.action"), false
	}

	if !mod_has_ui_window() {
		return {ok = true, data = `{"ok":false,"reason":"no_window"}`}, false
	}
	if mod_host.prompt_wait.active {
		return {ok = true, data = `{"ok":false,"reason":"busy"}`}, false
	}

	timeout_ms := c.timeout_ms > 0 ? min(c.timeout_ms, MOD_PROMPT_MAX_MS) : MOD_PROMPT_DEFAULT_MS
	a := runtime.heap_allocator()
	if state.mod_prompt.items.allocator.procedure == nil {
		state.mod_prompt.items = make([dynamic]string, 0, 4, a)
	}
	mod_prompt_clear_state()
	state.mod_prompt.request_id = request_id
	state.mod_prompt.mod_id = strings.clone(caller.mod_id, a)
	state.mod_prompt.kind = c.kind
	state.mod_prompt.prompt = strings.clone(prompt_text, a)
	state.mod_prompt.placeholder = strings.clone(mod_sanitize_label(c.placeholder, MOD_PROMPT_TEXT_MAX, context.temp_allocator), a)
	for item in c.items {
		append(&state.mod_prompt.items, strings.clone(mod_sanitize_label(item, MOD_PROMPT_TEXT_MAX, context.temp_allocator), a))
	}

	mod_host.prompt_wait = {
		active     = true,
		request_id = request_id,
		mod_id     = strings.clone(caller.mod_id, a),
		deadline   = time.tick_add(time.tick_now(), time.Duration(timeout_ms) * time.Millisecond),
	}
	return {ok = true, pending = true}, true
}

apply_mod_ui_prompt_reply :: proc(c: Mod_UI_Prompt_Reply) -> (Result, bool) {
	if !mod_host.prompt_wait.active || state.mod_prompt.request_id != c.request_id {
		return fail("no matching active mod prompt"), false
	}
	if c.accepted {
		mod_prompt_finish(true, c.value, "")
	} else {
		mod_prompt_finish(false, "", "cancelled")
	}
	return {ok = true}, true
}

apply_restart_without_mods :: proc() -> (Result, bool) {
	mod_host_ensure_init()
	state.settings.mods_paused = true
	ui_control_plane_input_moved({.Atlas_Mods}) // Atlas's mod list
	mod_host_pause_all()
	harness_overlays_deactivate_all_mod_owned()
	notify_failed("Mods paused", "Restarted without mods — all Lua mods are paused. Re-enable in Atlas → Safety when ready.")
	return {ok = true, data = `{"mods_paused":true}`}, true
}
