package uilua

// The UI host (W01 §3, §4, DR-05): one package generation in isolated lua_sandbox.UI_VMs
// (bundled code in VM_BUNDLED, local user overrides/components in VM_USER, and third-party
// mods in VM_UNTRUSTED, each module with its own _ENV), its components and their placement,
// and per profile ("desktop", "compact") the committed uiir.Tree. The window's local VM and
// the headless deckhand-ui-host (headless.odin) both run this, over the same package and the
// same deck.view JSON, so equal inputs make equal trees.
//
// Placement. The root (normally deckhand.root) renders a fragment; a Slot node in
// it ("workspace.navigator") takes the components that extend that slot (component.slot or
// deck.ui.extend, ordered by order then id; none: the slot's fallback children); "use:<id>"
// places that component; "original:" (ctx.original, in a wrapping replacement) the replaced
// one. A user override (provider "user", the same id) stands for the bundled component until
// deck.ui.restore. deck.ui.replace(target, by) puts by in target's place; two providers
// replacing one target is a conflict the user resolves (host_choose): load order never decides,
// so until then neither applies and a diagnostic says so.
//
// Invalidation. Each placed component is a unit ("X", or "X>Y" for Y in X's place) caching its
// fragment and the deck.view selectors its select() read, each at the revision it saw. A
// selector's JSON changing bumps that selector's revision; only units that read it re-render.
// Terminal output is no selector (core/ui_view.odin keeps it out), so it rebuilds nothing.
// An intent re-renders the units of its component (its ui.state changed).
//
// Strings in a committed tree are the tree's (builder copies), never the VM's.

import "core:encoding/json"
import "core:fmt"
import "core:mem"
import "core:slice"
import "core:strconv"
import "core:strings"
import jg "../jsonguard"
import lua "../lua_sandbox"
import "../uiir"

DEFAULT_ROOT :: "deckhand.root"
DEFAULT_LOOK :: "deckhand.study06"
CRASH_LOOP_LIMIT :: 3 // consecutive failures before safe mode (overrides bypassed)
MAX_DIAGS :: 32
MAX_PLACE_DEPTH :: 16
MAX_COMPONENTS :: 2048 // per generation (component_index is a u16)
MAX_UNITS_PER_PROVIDER :: 512 // placed in one profile's tree (each ui.use instance is a unit)
MAX_STATE_ENTRIES_PER_PROVIDER :: 512 // persisted ui.state instances (h.state_store)
VM_BUNDLED :: u8(0) // Generation.vms: the bundled package's VM (trusted)
VM_USER :: u8(1) // local user overrides/components (local-UI capabilities, pattern guard, own globals and memory cap)
VM_UNTRUSTED :: u8(2) // third-party mods (strict sandbox, own globals and memory cap)
PROFILE_DESKTOP :: u8(0)
PROFILE_COMPACT :: u8(1)
DIAG_INFO :: u8(0)
DIAG_WARN :: u8(1)
DIAG_ERROR :: u8(2)

Diag :: struct {
	provider, component, file, text: string, // owned
	line:                            u32,
	level:                           u8,
}

Component :: struct {
	id, module, provider, file, slot: string, // owned
	trust:                            uiir.Trust,
	order:                            i64,
	has_state:                        bool,
	vm:                               u8, // VM_BUNDLED, VM_USER, or VM_UNTRUSTED
}

Theme_Ref :: struct {
	module: string, // owned
	vm:     u8,
}

// A deck.ui.replace registration (by, provider: the VM's strings, alive as long as the
// generation; provider: whose deck.ui.replace).
Replacement :: struct {
	by:       string,
	wrap:     bool,
	provider: string,
}

Unit :: struct {
	component:      string, // the rendered component's id (owned)
	frag:           uiir.Tree,
	ok:             bool, // frag is a good render (the last one)
	dirty:          bool,
	failed:         bool, // the last render failed (frag, if ok, is the one before)
	deps:           map[string]u64, // selector -> its revision when select read it
	renders:        int,
	memo_hits:      int,
	props_hash:     u64,
	has_props_hash: bool,
	live:           bool, // placed by the compose in progress (or the last one): the rest are swept
	state:          string, // its ui.state key ("": none; owned)
}

Conflict :: struct {
	target: string,
	bys:    [dynamic]string,
}

Gen_Provider :: struct {
	id:    string,
	trust: uiir.Trust,
	hash:  [32]u8,
}

Generation :: struct {
	// Three isolated VMs, never shared across trust tiers: bundled code runs in VM_BUNDLED,
	// local user overrides/components in VM_USER (local-UI capabilities with pattern guard, own
	// globals and memory cap), and third-party mods in VM_UNTRUSTED (strict sandbox with pattern
	// guard, own globals and memory cap). VM_USER and VM_UNTRUSTED are nil when the package has
	// no files of that trust.
	vms:        [3]^lua.UI_VM,
	number:     u64,
	components: [dynamic]Component,
	themes:     map[string]Theme_Ref, // theme id -> its module (owned)
	replaces:   map[string][dynamic]Replacement, // target -> its replacements (keys: the VM's)
	state_ready: map[string]bool, // ui.state keys initialized in their VM (owned)
	tokens:     [][2]string,
	theme_hash: u64,
	look:       string,
	units:      [2]map[string]^Unit, // per profile
	providers:  [dynamic]Gen_Provider,
	conflicts:  [dynamic]Conflict,
}

View :: struct {
	json: string, // canonical (uiir.canonical_json), owned
	hash: u64,
	rev:  u64,
}

Profile :: struct {
	active:    bool,
	tree:      uiir.Tree, // committed
	has:       bool,
	prev:      uiir.Tree, // the one before (a patch's base)
	has_prev:  bool,
	gen:       u64, // tree.generation
	diag_sig:  u64, // hash of h.diags when this tree was composed
	recovery:  bool, // tree is the pre-Lua recovery tree (no good generation)
	inst:      map[uiir.Node_Id]string, // tree's nodes with an intent -> their instance key (owned)
}

Stored_State :: struct {
	json:   string,
	schema: i64,
}

Effect :: struct {
	kind, json: string,
}

Host :: struct {
	allocator:    mem.Allocator,
	cur:          ^Generation, // nil: no good generation (the recovery tree shows)
	pkg:          Package, // the last package offered (quarantine reloads it without a provider)
	has_pkg:      bool,
	views:        map[string]View,
	view_rev:     u64, // State.version of the views
	rev_counter:  u64,
	profiles:     [2]Profile,
	diags:        [dynamic]Diag,
	fail_count:   int, // consecutive failures
	safe_mode:    bool, // fail_count reached CRASH_LOOP_LIMIT: user and mod code bypassed
	quarantined:  map[string]bool, // providers
	restored:     map[string]bool, // components whose override / replacement was dropped
	chosen:       map[string]string, // conflict target -> the replacement the user chose
	look:         string,
	light:        bool,
	root:         string,
	platform:     string,
	width_class:  string, // desktop; compact is always narrow
	short:        bool, // desktop presentation only
	local_window: bool, // native by default; cleared by headless_init
	state_store:  map[string]Stored_State,
	effects:      [dynamic]Effect,
	job_submit:   uiir.Node_Id, // one outstanding Create/Save, tied to its bundled instance
	job_serial:   json.Integer,
	recording:    ^Unit,
	bundled_view: bool, // true only inside a local-UI VM's (VM_BUNDLED or VM_USER) select/render
	numbers:      u64, // generations made
	reloading:    int, // host_reload is running (host_update leaves the safe-mode reload to it)
	// authoring (inspect.odin)
	user_command_ok: proc(cmd: string) -> bool,
	user_commands: map[string]bool, // headless equivalent supplied by the core
	winners:      map[string]string, // component -> the provider the user pinned ("deckhand": the default)
	excluded:     map[string]Excluded, // package path -> why host_load left that user or mod file out
	probing:      bool, // host_load's trial reload: nothing counted or committed, the blame kept
	probes:       [dynamic]Excluded, // that trial's blame: every user or mod file it found broken (owned)
	composing:    ^Generation, // the generation compose is placing (the snapshot describes it)
	compose_diags: ^[dynamic]Diag, // and its diagnostics
	in_event:     bool, // an intent is running (a winner change waits for the caller's host_update)
	inspect_hash: u64, // the snapshot's hash, and its revision (selector SNAPSHOT_SELECTOR)
	inspect_rev:  u64,
	ui_dir, data_dir, mods_dir: string, // where package paths live on this machine ("": unknown)
	// counters (rule 5: the hard branches ran)
	reloads, reload_failures, quarantines, late_failures, renders, memo_hits, composes: int,
	inspect_builds: int, // snapshots inspect_refresh built (only while a unit reads it)
	no_memo:        bool, // tests: bypass props-hash memoization (unmemoized oracle)
	on_view_miss:   proc(ud: rawptr, selector: string), // optional lazy view projector (called during render)
	view_miss_ud:   rawptr,
}

host_set_user_command_check :: proc(h: ^Host, check: proc(cmd: string) -> bool) {
	h.user_command_ok = check
}

// The config is read once at startup, before loading any components.
host_set_user_commands :: proc(h: ^Host, commands: json.Array) {
	assert(h.user_commands == nil)
	h.user_commands = make(map[string]bool, h.allocator)
	for entry in commands {
		if cmd, ok := entry.(json.String); ok && string(cmd) not_in h.user_commands {
			h.user_commands[strings.clone(string(cmd), h.allocator)] = true
		}
	}
}

host_init :: proc(h: ^Host, allocator := context.allocator) {
	h^ = {}
	h.allocator = allocator
	context.allocator = allocator
	h.views = make(map[string]View)
	h.diags = make([dynamic]Diag)
	h.quarantined = make(map[string]bool)
	h.restored = make(map[string]bool)
	h.chosen = make(map[string]string)
	h.winners = make(map[string]string)
	h.excluded = make(map[string]Excluded)
	h.probes = make([dynamic]Excluded)
	h.state_store = make(map[string]Stored_State)
	h.effects = make([dynamic]Effect)
	h.look = strings.clone(DEFAULT_LOOK)
	h.root = strings.clone(DEFAULT_ROOT)
	h.platform = strings.clone("macos")
	h.local_window = true
	h.width_class = "wide"
	h.profiles[PROFILE_DESKTOP].active = true
}

host_destroy :: proc(h: ^Host) {
	context.allocator = h.allocator
	if h.cur != nil do generation_destroy(h, h.cur)
	if h.has_pkg do package_destroy(&h.pkg)
	for cmd in h.user_commands do delete(cmd)
	delete(h.user_commands)
	for k, v in h.views {delete(k); delete(v.json)}
	delete(h.views)
	for &p in h.profiles {
		if p.has do uiir.tree_destroy(&p.tree)
		if p.has_prev do uiir.tree_destroy(&p.prev)
		inst_free(h, &p.inst)
	}
	for d in h.diags do diag_free(d)
	delete(h.diags)
	for k in h.quarantined do delete(k)
	delete(h.quarantined)
	for k in h.restored do delete(k)
	delete(h.restored)
	for k, v in h.chosen {delete(k); delete(v)}
	delete(h.chosen)
	for k, v in h.winners {delete(k); delete(v)}
	delete(h.winners)
	excluded_clear(h)
	delete(h.excluded)
	probes_clear(h)
	delete(h.probes)
	delete(h.ui_dir)
	delete(h.data_dir)
	delete(h.mods_dir)
	for k, v in h.state_store {delete(k); delete(v.json)}
	delete(h.state_store)
	host_effects_clear(h)
	delete(h.effects)
	delete(h.look)
	delete(h.root)
	delete(h.platform)
	h^ = {}
}

@(private)
diag_free :: proc(d: Diag) {
	delete(d.provider)
	delete(d.component)
	delete(d.file)
	delete(d.text)
}

// The window observer gets the original component file, not a path parsed from error text.
@(thread_local)
diag_observer: proc(d: ^Diag, file: string)

// Adds a diagnostic (copied). file/line: from Lua's "file:line: …" when the text has one.
host_diag :: proc(diags: ^[dynamic]Diag, provider, component, file: string, line: u32, level: u8, text: string) {
	f, l := file, line
	if lf, ll, ok := lua_location(text); ok {f, l = lf, ll}
	if len(diags) >= MAX_DIAGS {
		diag_free(diags[0])
		ordered_remove(diags, 0)
	}
	a := diags.allocator
	append(diags, Diag{strings.clone(provider, a), strings.clone(component, a), strings.clone(f, a), strings.clone(text, a), l, level})
	if diag_observer != nil do diag_observer(&diags[len(diags)-1], file)
}

// "deckhand/root.lua:12: attempt to …" -> ("deckhand/root.lua", 12).
lua_location :: proc(msg: string) -> (file: string, line: u32, ok: bool) {
	for i := 0; i < len(msg); i += 1 {
		if msg[i] != ':' do continue
		j := i + 1
		for j < len(msg) && msg[j] >= '0' && msg[j] <= '9' do j += 1
		if j > i + 1 && j < len(msg) && msg[j] == ':' && i > 0 {
			n, _ := strconv.parse_uint(msg[i + 1:j], 10)
			return msg[:i], u32(min(n, uint(max(u32)))), true
		}
	}
	return "", 0, false
}

host_effects_clear :: proc(h: ^Host) {
	for e in h.effects {delete(e.kind, h.allocator); delete(e.json, h.allocator)}
	clear(&h.effects)
}

@(private)
generation_destroy :: proc(h: ^Host, g: ^Generation) {
	context.allocator = h.allocator
	for vm in g.vms do if vm != nil do lua.ui_vm_destroy(vm)
	for c in g.components {delete(c.id); delete(c.module); delete(c.provider); delete(c.file); delete(c.slot)}
	delete(g.components)
	for k, v in g.themes {delete(k); delete(v.module)}
	delete(g.themes)
	for _, v in g.replaces do delete(v)
	delete(g.replaces)
	for k in g.state_ready do delete(k)
	delete(g.state_ready)
	lua.ui_vm_tokens_free(g.tokens)
	delete(g.look)
	for &m in g.units {
		for k, u in m {
			delete(k)
			unit_free(u)
		}
		delete(m)
	}
	for p in g.providers do delete(p.id)
	delete(g.providers)
	for c in g.conflicts {
		delete(c.target)
		for b in c.bys do delete(b)
		delete(c.bys)
	}
	delete(g.conflicts)
	free(g)
}

@(private)
inst_free :: proc(h: ^Host, m: ^map[uiir.Node_Id]string) {
	for _, v in m do delete(v, h.allocator)
	delete(m^)
	m^ = nil
}

@(private)
unit_free :: proc(u: ^Unit) {
	delete(u.component)
	delete(u.state)
	if u.ok do uiir.tree_destroy(&u.frag)
	for k in u.deps do delete(k)
	delete(u.deps)
	free(u)
}

// ---- deck.view ----

@(private)
invalidate_vms_view :: proc(h: ^Host, selector: string) {
	if h.cur == nil do return
	for vm in h.cur.vms do lua.ui_vm_invalidate_view(vm, selector)
}

// Sets one selector's JSON (canonicalized unless canonical=true for already-deterministic
// core.ui_view_json output; "" or "null" drops it). A changed value bumps its revision:
// the units that read it re-render at the next host_update.
host_set_view :: proc(h: ^Host, selector, text: string, canonical := false) -> bool {
	context.allocator = h.allocator
	if selector == "web_result" do invalidate_vms_view(h, "window")
	if text == "" || text == "null" {
		if selector in h.views {
			k, v := delete_key(&h.views, selector)
			delete(k)
			delete(v.json)
			h.rev_counter += 1
			invalidate_vms_view(h, selector)
		}
		return true
	}
	canon := text
	if !canonical {
		ok: bool
		canon, ok = uiir.canonical_json(text, context.temp_allocator)
		if !ok do return false
	} else {
		when #config(DECKHAND_TEST_HOOKS, true) {
			_, ok := uiir.canonical_json(text, context.temp_allocator)
			assert(ok, "host_set_view(canonical=true) received invalid or non-canonicalisable JSON")
		}
	}
	// A save is a transition, not a visibility flag. Deliver it before a later
	// delta can replace last_result, including when several arrive in one frame.
	if h.job_submit != 0 && selector == (h.platform == "web" ? "web_result" : "window") && strings.contains(canon, `"save_serial":`) {
		v, _ := jg.parse_string(canon, .JSON, true, context.temp_allocator)
		w, _ := v.(json.Object)
		res, _ := w["last_result"].(json.Object)
		cmd := res["command"].(json.String) or_else ""
		if serial, has := res["save_serial"].(json.Integer); has && serial == h.job_serial && cmd == (h.platform == "web" ? "job_create" : "job_form_save") {
			if data, err := json.marshal(res, allocator = context.temp_allocator); err == nil do host_window_intent(h, h.job_submit, "save_result", string(data))
			h.job_submit = 0
		}
	}
	hash := theme_hash({{selector, canon}})
	if v, has := &h.views[selector]; has {
		if v.hash == hash do return true
		delete(v.json)
		h.rev_counter += 1
		v.json, v.hash, v.rev = strings.clone(canon), hash, h.rev_counter
		invalidate_vms_view(h, selector)
		return true
	}
	h.rev_counter += 1
	h.views[strings.clone(selector)] = View{strings.clone(canon), hash, h.rev_counter}
	invalidate_vms_view(h, selector)
	return true
}

// Leave over half the rail for scrolling: budget 206 pt for the Bridge
// controls and hairlines, seven 30 pt links and a 9 pt divider/inset.
// Compact owns a separate drawer; older subscriptions have no height.
host_set_width :: proc(h: ^Host, width: int, height := 0) -> bool {
	class := uiir.width_class(width)
	short := height > 0 && height < 2 * (206 + 7 * 30 + 9)
	if class == h.width_class && short == h.short do return false
	h.width_class, h.short = class, short
	if h.cur != nil do for _, u in h.cur.units[PROFILE_DESKTOP] do if "client" in u.deps do u.dirty = true
	return true
}

// The selector's revision now (0: absent; client is invalidated by host_set_width).
@(private)
view_rev_of :: proc(h: ^Host, selector: string) -> u64 {
	if selector == "client" do return 1
	if selector == SNAPSHOT_SELECTOR do return h.inspect_rev
	if v, ok := h.views[selector]; ok do return v.rev
	return 0
}

// True when at least one placed unit in an active profile currently subscribes to selector.
host_selector_used :: proc(h: ^Host, selector: string) -> bool {
	if h.cur == nil do return false
	for p in 0 ..< len(h.profiles) {
		if !h.profiles[p].active do continue
		for _, u in h.cur.units[p] do if selector in u.deps do return true
	}
	return false
}

BUNDLED_ONLY_SELECTORS := [?]string{"window", "library", "service_log", "queued_answers"}

@(private)
host_view_fn :: proc(ud: rawptr, selector: string) -> (text: string, ok: bool) {
	h := (^Host)(ud)
	// The local window holds private command replies and default flags. Third-party mods may
	// never read them, even when replacing or wrapping a bundled component. Local UI (.Bundled
	// and local <data_dir>/ui .User overrides) may read them so all stock components can be
	// overridden live. service_log is likewise denied to third-party mods.
	if selector == "web_result" || !h.bundled_view && slice.contains(BUNDLED_ONLY_SELECTORS[:], selector) do return "", false
	// Web never receives the native window. Its own result-only view is bundled-only too.
	selector := selector == "window" && h.platform == "web" ? "web_result" : selector
	if h.on_view_miss != nil && selector != "client" do h.on_view_miss(h.view_miss_ud, selector)
	if u := h.recording; u != nil {
		if _, has := u.deps[selector]; !has do u.deps[strings.clone(selector, h.allocator)] = view_rev_of(h, selector)
	}
	if selector == "client" do return client_json(h, host_recording_profile), true
	if v, has := h.views[selector]; has do return v.json, true
	return "", false
}

@(private, thread_local)
host_recording_profile: u8 // the profile of the render in progress (one render at a time per thread: tests run hosts on several)

@(private)
client_json :: proc(h: ^Host, profile: u8) -> string {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"caps":{"surfaces":true,"local_window":`)
	strings.write_string(&b, h.local_window && h.platform == "macos" ? "true" : "false")
	strings.write_string(&b, `},"platform":`)
	json_str(&b, h.platform)
	strings.write_string(&b, `,"width_class":`)
	json_str(&b, profile == PROFILE_COMPACT ? "narrow" : h.width_class)
	strings.write_string(&b, `,"height_class":`)
	json_str(&b, profile == PROFILE_DESKTOP && h.short ? "short" : "tall")
	strings.write_string(&b, `,"profile":`)
	json_str(&b, uiir.PROFILE_NAMES[profile])
	strings.write_byte(&b, '}')
	return strings.to_string(b)
}

@(private)
host_effect_fn :: proc(ud: rawptr, kind, text: string) {
	h := (^Host)(ud)
	append(&h.effects, Effect{strings.clone(kind, h.allocator), strings.clone(text, h.allocator)})
}

@(private)
host_query_fn :: proc(ud: rawptr, what, arg: string) -> string {
	h := (^Host)(ud)
	switch what {
	case "inspect":
		return host_inspect(h, arg)
	case "restore":
		host_restore(h, arg)
	case "snapshot":
		if u := h.recording; u != nil {
			if _, has := u.deps[SNAPSHOT_SELECTOR]; !has do u.deps[strings.clone(SNAPSHOT_SELECTOR, h.allocator)] = h.inspect_rev
		}
		return inspect_snapshot_json(h, h.recording != nil && host_recording_profile == PROFILE_COMPACT || h.platform == "web")
	case "choose":
		v, err := jg.parse_string(arg, .JSON, true, context.temp_allocator)
		if o, ok := v.(json.Object); err == nil && ok {
			c, _ := o["component"].(json.String)
			p, _ := o["provider"].(json.String)
			host_set_override_winner(h, string(c), string(p))
		}
	}
	return "null"
}

// ---- components, placement ----

@(private)
find_component :: proc(g: ^Generation, id: string, bundled_only := false) -> ^Component {
	found: ^Component
	for &c in g.components {
		if c.id != id do continue
		if c.trust == .Bundled {
			if found == nil do found = &c
		} else if !bundled_only {
			found = &c // an override stands for the bundled one
		}
	}
	return found
}

// The component placed as id: the override the user pinned, else the bundled one when restored,
// else its override (the last one loaded) or itself. Never nil for an id g has.
@(private)
resolve :: proc(h: ^Host, g: ^Generation, id: string) -> ^Component {
	if w, pinned := h.winners[id]; pinned && w != BUNDLED_PROVIDER {
		for &c in g.components do if c.id == id && c.provider == w do return &c
	}
	if h.restored[id] {
		if c := find_component(g, id, bundled_only = true); c != nil do return c
	}
	return find_component(g, id)
}

// Does g have a bundled component id (what a restore brings back)?
@(private)
has_bundled :: proc(g: ^Generation, id: string) -> bool {
	c := find_component(g, id, bundled_only = true)
	return c != nil && c.trust == .Bundled
}

@(private)
component_index :: proc(g: ^Generation, c: ^Component) -> u16 {
	return u16(mem.ptr_sub(c, &g.components[0]) + 1)
}

// ui.state's key: provider/component/instance_key (W01 §3.2). The instance is "" where the
// component is placed by a slot or as the root, and the placing unit and the ui.use node's key
// for a ui.use (two placements, two states).
@(private)
state_key :: proc(c: ^Component, inst: string) -> string {
	return fmt.tprintf("%s/%s/%s", c.provider, c.id, inst)
}

// The instance's ui.state made in its VM (from what was saved), once per generation.
@(private)
state_ensure :: proc(h: ^Host, g: ^Generation, comp: ^Component, key: string, diags: ^[dynamic]Diag) {
	if !comp.has_state || key in g.state_ready do return
	g.state_ready[strings.clone(key, h.allocator)] = true
	stored, had := h.state_store[key]
	// A hot reload has both VMs alive during composition. Carry explicitly
	// retained fields between identical owners, never through the disk store.
	if old := h.cur; old != nil && old != g && key in old.state_ready {
		for &prev in old.components {
			if prev.id != comp.id || prev.provider != comp.provider || prev.trust != comp.trust do continue
			if text, schema, ok := lua.ui_vm_state_export(old.vms[prev.vm], prev.module, key, context.temp_allocator, reloading = true); ok {
				stored = {text, schema}
			}
			break
		}
	}
	if d := lua.ui_vm_state_init(g.vms[comp.vm], comp.module, key, stored.json, stored.schema, context.temp_allocator); d != "" {
		host_diag(diags, comp.provider, comp.id, comp.file, 0, DIAG_WARN, d)
		if had {
			k, v := delete_key(&h.state_store, key)
			delete(k, h.allocator)
			delete(v.json, h.allocator)
		}
	}
}

// The replacement in target's place: one provider's (or the user's choice among several).
@(private)
replacement_for :: proc(h: ^Host, g: ^Generation, target: string) -> (by: string, wrap: bool, provider: string, ok: bool) {
	if h.restored[target] do return "", false, "", false
	list, has := g.replaces[target]
	if !has do return "", false, "", false
	if w, pinned := h.winners[target]; pinned {
		// the user's pick: that provider's replacement, else none (the default or an override)
		for r in list do if r.provider == w && find_component(g, r.by) != nil do return r.by, r.wrap, r.provider, true
		return "", false, "", false
	}
	n := 0
	for r in list {
		if find_component(g, r.by) == nil do continue
		if chosen, has := h.chosen[target]; has && chosen == r.by do return r.by, r.wrap, r.provider, true
		if n == 0 || r.by != by {
			n += 1
			by, wrap, provider = r.by, r.wrap, r.provider
		}
	}
	if n == 1 do return by, wrap, provider, true
	return "", false, "", false
}

@(private)
Ext :: struct {
	id:       string,
	order:    i64,
	provider: string, // whose deck.ui.extend placed it ("": the component's own slot)
}

// The components extending slot, by order then id.
@(private)
extensions :: proc(g: ^Generation, slot: string) -> []Ext {
	list := make([dynamic]Ext, context.temp_allocator)
	add :: proc(list: ^[dynamic]Ext, e: Ext) {
		for x in list do if x.id == e.id do return
		append(list, e)
	}
	for c in g.components do if c.slot == slot do add(&list, Ext{c.id, c.order, ""})
	for vm in g.vms do if vm != nil do for e in vm.extends do if e.slot == slot && find_component(g, e.component) != nil do add(&list, Ext{e.component, e.order, e.provider})
	slice.sort_by(list[:], proc(a, b: Ext) -> bool {return a.order < b.order || (a.order == b.order && a.id < b.id)})
	return list[:]
}

@(private)
Compose :: struct {
	h:         ^Host,
	g:         ^Generation,
	b:         ^uiir.Tree_Builder,
	profile:   u8,
	diags:     ^[dynamic]Diag,
	stack:     [dynamic]string, // the placed components' keys ("X", "X>Y"): a cycle check
	units:     [dynamic]string, // their unit keys (with the instance)
	insts:     [dynamic]string, // their instance keys
	failed:    [dynamic]^Component, // rendered and failed, or blamed for the tree (late failure handling)
	err_comp:  ^Component, // the component whose node the builder refused first, and its line
	err_line:  u32,
	err_other: ^Component, // the owner of the node it conflicts with (a surface or an id), if known
	owners:    [dynamic]^Component, // tree node index -> the component that made it
	placers:   [dynamic]string, // tree node index -> the provider (not bundled) whose extend or replace placed it
	placer:    string, // that provider for the placement in progress ("": none)
	err_placer, other_placer: string, // the refused node's and the one it conflicts with's
	live:      map[string]int, // provider -> its units placed so far (MAX_UNITS_PER_PROVIDER)
	inst:      map[uiir.Node_Id]string, // nodes with an intent -> their instance (h.allocator)
	prov_idx:  map[string]u16,
}

// Renders the unit (key) when it has no good fragment or is dirty. False: it failed (a
// diagnostic says why; its last good fragment, if any, stays). nil: its provider has placed
// MAX_UNITS_PER_PROVIDER units in this tree already (a failure of that component).
@(private)
unit_render :: proc(c: ^Compose, key: string, rendered: ^Component, wrap: bool, inst: string) -> ^Unit {
	h, g := c.h, c.g
	units := &g.units[c.profile]
	u, has := units[key]
	if !has || !u.live {
		n := c.live[rendered.provider]
		c.live[rendered.provider] = n + 1
		if n >= MAX_UNITS_PER_PROVIDER {
			if n == MAX_UNITS_PER_PROVIDER {
				host_diag(c.diags, rendered.provider, rendered.id, rendered.file, 0, DIAG_ERROR, fmt.tprintf("%s places more than %d component instances", rendered.provider, MAX_UNITS_PER_PROVIDER))
				append(&c.failed, rendered)
			}
			return nil
		}
	}
	if !has {
		u = new(Unit, h.allocator)
		u.component = strings.clone(rendered.id, h.allocator)
		u.deps = make(map[string]u64, 4, h.allocator)
		u.dirty = true
		units[strings.clone(key, h.allocator)] = u
	}
	u.live = true
	if u.ok && !u.dirty do return u
	if u.failed && !u.dirty do return u
	for k in u.deps do delete(k, h.allocator)
	clear(&u.deps)
	skey := state_key(rendered, inst)
	if want := rendered.has_state ? skey : ""; u.state != want {
		delete(u.state, h.allocator)
		u.state = strings.clone(want, h.allocator)
	}
	state_ensure(h, g, rendered, skey, c.diags)
	h.recording, host_recording_profile = u, c.profile
	h.bundled_view = (rendered.trust == .Bundled && rendered.vm == VM_BUNDLED) || (rendered.trust == .User && rendered.vm == VM_USER)
	memo: lua.UI_Render_Memo
	memo_ptr: ^lua.UI_Render_Memo
	if !h.no_memo {
		memo = {
			has_prev  = u.ok && !u.failed && u.has_props_hash,
			prev_hash = u.props_hash,
		}
		memo_ptr = &memo
	}
	frag, err, _ := lua.ui_vm_render(g.vms[rendered.vm], {
		module      = rendered.module,
		component   = rendered.id,
		placement   = inst[strings.last_index_byte(inst, '/') + 1:],
		provider    = rendered.provider,
		trust       = rendered.trust,
		file        = rendered.file,
		profile     = c.profile,
		tokens      = g.tokens,
		tokens_hash = g.theme_hash,
		original    = wrap,
		state_key   = skey,
	}, h.allocator, memo_ptr)
	h.recording = nil
	h.bundled_view = false
	u.dirty = false
	if err == "" && memo_ptr != nil && memo.hit {
		assert(u.ok && !u.failed && u.has_props_hash && memo.hashable && memo.hash == u.props_hash)
		u.memo_hits += 1
		h.memo_hits += 1
		return u
	}
	u.renders += 1
	h.renders += 1
	if err != "" {
		host_diag(c.diags, rendered.provider, rendered.id, rendered.file, 0, DIAG_ERROR, err)
		delete(err, h.allocator)
		u.failed = true
		u.has_props_hash = false
		u.props_hash = 0
		append(&c.failed, rendered)
		return u
	}
	if u.ok do uiir.tree_destroy(&u.frag)
	u.frag, u.ok, u.failed = frag, true, false
	if memo_ptr != nil && memo.hashable {
		u.has_props_hash = true
		u.props_hash = memo.hash
	} else {
		u.has_props_hash = false
		u.props_hash = 0
	}
	return u
}

// Places component id (as itself, or by its replacement) under the open node, as instance inst.
// placer: the provider whose deck.ui.extend placed it ("": none); it, or the provider of a
// replacement, is blamed for what the placement breaks (when not bundled).
@(private)
place :: proc(c: ^Compose, id: string, inst: string, as_original := false, placer := "") {
	saved := c.placer
	defer c.placer = saved
	placed_by :: proc(c: ^Compose, p: string) {
		if i, ok := c.prov_idx[p]; ok && c.g.providers[i].trust != .Bundled do c.placer = p
	}
	placed_by(c, placer)
	if len(c.stack) >= MAX_PLACE_DEPTH {
		host_diag(c.diags, "", id, "", 0, DIAG_ERROR, fmt.tprintf("components nested deeper than %d", MAX_PLACE_DEPTH))
		return
	}
	comp := resolve(c.h, c.g, id)
	if comp == nil {
		host_diag(c.diags, "", id, "", 0, DIAG_WARN, fmt.tprintf("no component %s", id))
		return
	}
	key := id
	rendered := comp
	wrap := false
	if !as_original {
		if by, w, prov, ok := replacement_for(c.h, c.g, id); ok {
			if r := resolve(c.h, c.g, by); r != nil {
				rendered, wrap = r, w
				key = fmt.tprintf("%s>%s", id, by)
				placed_by(c, prov)
			}
		}
	}
	for s in c.stack do if s == key {
		host_diag(c.diags, rendered.provider, id, rendered.file, 0, DIAG_ERROR, fmt.tprintf("%s places itself", id))
		return
	}
	unit := inst == "" ? key : fmt.tprintf("%s@%s", key, inst)
	u := unit_render(c, unit, rendered, wrap, inst)
	if u == nil || !u.ok do return
	append(&c.stack, key)
	append(&c.units, unit)
	append(&c.insts, inst)
	copy_node(c, &u.frag, u.frag.root, rendered, id, id)
	pop(&c.stack)
	pop(&c.units)
	pop(&c.insts)
}

// The component that made the node the refused one conflicts with (the first interactive
// surface for its view, or the node with its id), when the builder's refusal says which.
@(private)
conflict_owner :: proc(c: ^Compose, n: ^uiir.Node, s: uiir.Node_Strs) -> (owner: ^Component, placer: string) {
	j := u32(0)
	switch c.b.err {
	case "a second interactive surface for a view":
		j = c.b.views[{u64(n.surface.view_kind), n.surface.view}] or_else 0
	case "a node id twice":
		parent := u32(0)
		if len(c.b.stack) >= 2 do parent = c.b.stack[len(c.b.stack) - 2][0]
		if int(n.provider) < len(c.g.providers) {
			id := uiir.node_id_make(c.g.providers[n.provider].id, c.b.tree.nodes[parent].id, s.key)
			j = c.b.ids[id] or_else 0
		}
	}
	if j == 0 || int(j) >= len(c.owners) do return nil, ""
	return c.owners[j], c.placers[j]
}

@(private)
copy_node :: proc(c: ^Compose, frag: ^uiir.Tree, i: u32, comp: ^Component, placed, root_key: string) {
	n := frag.nodes[i]
	s := uiir.node_strs(frag, &n)
	if root_key != "" do s.key, s.component_id = root_key, comp.id // placement and actual provider component can differ
	n.id = 0
	n.provider = c.prov_idx[comp.provider]
	n.component = component_index(c.g, comp)
	intent := false
	for &r in n.events {
		if r == 0 do continue
		a := frag.actions[r]
		if a.kind == lua.UI_ACTION_INTENT do intent = true
		r = uiir.builder_copy_action(c.b, frag, r)
	}
	at := uiir.builder_open(c.b, n, s)
	defer uiir.builder_close(c.b)
	if c.b.err != "" {
		if c.err_comp == nil {
			c.err_comp, c.err_line, c.err_placer = comp, n.src.line, c.placer
			c.err_other, c.other_placer = conflict_owner(c, &n, s)
		}
		return
	}
	for len(c.owners) <= int(at) {append(&c.owners, nil); append(&c.placers, "")}
	c.owners[at], c.placers[at] = comp, c.placer
	// A bundled inline draft may live in a different component from the
	// dialog that owns Esc. Stop at that dialog or a provider boundary.
	if n.kind == .Field && .No_Dismiss in n.flags {
		t := c.b.tree
		t.nodes[at].flags -= {.No_Dismiss}
		if n.events[.Toggle] != 0 {
			for j := at; j != 0; j = t.nodes[j].parent {
				parent := &t.nodes[j]
				if !uiir.trust_is_local_ui(t.providers[parent.provider].trust) || parent.flags & {.Hidden, .Disabled} != {} do break
				if parent.kind == .Dialog {
					parent.flags += {.No_Dismiss}
					t.nodes[at].flags += {.No_Dismiss}
					break
				}
			}
		}
	}
	if intent && len(c.insts) > 0 do c.inst[c.b.tree.nodes[at].id] = strings.clone(c.insts[len(c.insts) - 1], c.h.allocator)
	inst := len(c.insts) > 0 ? c.insts[len(c.insts) - 1] : ""
	if n.kind == .Slot {
		switch {
		case strings.has_prefix(s.text, "use:"):
			// its own instance: the placing unit and this node's key
			unit := len(c.units) > 0 ? c.units[len(c.units) - 1] : ""
			place(c, s.text[4:], fmt.tprintf("%s/%s", unit, s.key))
			return
		case s.text == "original:":
			place(c, placed, inst, as_original = true)
			return
		case:
			if exts := extensions(c.g, s.text); len(exts) > 0 {
				for e in exts do place(c, e.id, inst, placer = e.provider)
				return
			}
		}
	}
	for ch := n.first_child; ch != 0; ch = frag.nodes[ch].next_sibling do copy_node(c, frag, ch, comp, placed, "")
}

// Who a tree the builder (or uiir_check) refused is blamed on: never bundled code when code
// that is not bundled took part. The refused node's component, else the one it conflicts with,
// else the provider (not bundled) whose extend or replace placed either of them (a mod placing
// a bundled component twice), else the component (not bundled) that made the most nodes; nil:
// bundled code alone.
@(private)
compose_blame :: proc(c: ^Compose) -> ^Component {
	for cand in ([]^Component{c.err_comp, c.err_other}) do if cand != nil && cand.trust != .Bundled do return cand
	for p in ([]string{c.err_placer, c.other_placer}) do if p != "" {
		for &comp in c.g.components do if comp.provider == p && comp.trust != .Bundled do return &comp
	}
	counts := make(map[^Component]int, 8, context.temp_allocator)
	best: ^Component
	for o in c.owners {
		if o == nil || o.trust == .Bundled do continue
		counts[o] += 1
		if best == nil || counts[o] > counts[best] do best = o
	}
	return best
}

// The generation composed for profile: a new tree (the caller's) passing uiir_check, and its
// nodes' instances (the caller's: inst_free), or why not.
@(private)
compose :: proc(h: ^Host, g: ^Generation, profile: u8, gen: u64, diags: ^[dynamic]Diag) -> (t: uiir.Tree, err: string, failed: [dynamic]^Component, inst: map[uiir.Node_Id]string) {
	b: uiir.Tree_Builder
	uiir.builder_init(&b, gen, h.view_rev, profile, h.allocator)
	// the committed tree's action slots: an unchanged node keeps its event refs (a patch is what changed)
	if h.profiles[profile].has && !h.profiles[profile].recovery do uiir.builder_reuse_actions(&b, &h.profiles[profile].tree)
	c := Compose{h = h, g = g, b = &b, profile = profile, diags = diags}
	saved_g, saved_d := h.composing, h.compose_diags
	h.composing, h.compose_diags = g, diags
	defer {h.composing, h.compose_diags = saved_g, saved_d}
	c.stack = make([dynamic]string, context.temp_allocator)
	c.units = make([dynamic]string, context.temp_allocator)
	c.insts = make([dynamic]string, context.temp_allocator)
	c.failed = make([dynamic]^Component, context.temp_allocator)
	c.owners = make([dynamic]^Component, context.temp_allocator)
	c.placers = make([dynamic]string, context.temp_allocator)
	c.live = make(map[string]int, 8, context.temp_allocator)
	for _, u in g.units[profile] do u.live = false
	c.inst = make(map[uiir.Node_Id]string, 16, h.allocator)
	c.prov_idx = make(map[string]u16, len(g.providers), context.temp_allocator)
	for p, i in g.providers {
		uiir.builder_provider(&b, p.id, p.trust, g.number, p.hash)
		c.prov_idx[p.id] = u16(i)
	}
	for tok in g.tokens do uiir.builder_token(&b, tok[0], tok[1])
	b.tree.theme.hash = g.theme_hash
	place(&c, h.root, "")
	if b.err == "" && b.tree.root == 0 do uiir.builder_fail(&b, fmt.tprintf("the root %s rendered nothing", h.root))
	for d in diags do uiir.builder_diag(&b, c.prov_idx[d.provider], d.component, d.file, d.line, d.level, d.text)
	t, err = uiir.builder_finish(&b)
	failed = c.failed
	if err == "" {
		if e := uiir.uiir_check(&t); e != "" {
			uiir.tree_destroy(&t)
			err = e
		} else {
			units_sweep(h, g, profile)
		}
	} else if e := c.err_comp; e != nil {
		host_diag(diags, e.provider, e.id, e.file, c.err_line, DIAG_ERROR, fmt.tprintf("%s:%d: %s", e.file, c.err_line, err))
	}
	if err != "" {
		if blame := compose_blame(&c); blame != nil {
			if blame != c.err_comp do host_diag(diags, blame.provider, blame.id, blame.file, 0, DIAG_ERROR, fmt.tprintf("the tree is refused (%s): blamed on %s, not bundled code", err, blame.id))
			append(&failed, blame)
		}
		inst_free(h, &c.inst)
		return {}, strings.clone(err, context.temp_allocator), failed, nil
	}
	return t, "", failed, c.inst
}

// Frees profile's units the last compose did not place (a ui.use key that changed, a component
// no longer placed), and the ui.state keys no unit has any more (what was saved stays in
// h.state_store: a placement that comes back gets it again).
@(private)
units_sweep :: proc(h: ^Host, g: ^Generation, profile: u8) {
	context.allocator = h.allocator
	units := &g.units[profile]
	dead := make([dynamic]string, context.temp_allocator)
	for k, u in units do if !u.live do append(&dead, k)
	if len(dead) == 0 do return
	for k in dead {
		key, u := delete_key(units, k)
		delete(key)
		unit_free(u)
	}
	keep := make(map[string]bool, len(g.state_ready), context.temp_allocator)
	for &m in g.units do for _, u in m do if u.state != "" do keep[u.state] = true
	clear(&dead)
	for k in g.state_ready do if k not_in keep do append(&dead, k)
	for k in dead {
		key, _ := delete_key(&g.state_ready, k)
		delete(key)
	}
}

// Marks dirty every unit whose selectors changed since it rendered.
@(private)
invalidate :: proc(h: ^Host, g: ^Generation) {
	inspect_refresh(h, g)
	for &m in g.units do for _, u in m {
		if u.dirty do continue
		for sel, rev in u.deps do if view_rev_of(h, sel) != rev {u.dirty = true; break}
	}
}

@(private)
mark_component_dirty :: proc(g: ^Generation, id: string) {
	for &m in g.units do for _, u in m do if u.component == id do u.dirty = true
}

@(private)
mark_all_dirty :: proc(g: ^Generation) {
	for &m in g.units do for _, u in m {
		u.dirty = true
		u.has_props_hash = false
		u.props_hash = 0
	}
}

// Commits t (and its nodes' instances, taken) as profile's tree when it differs from the
// committed one (generation + 1).
@(private)
profile_commit :: proc(h: ^Host, p: u8, t: ^uiir.Tree, inst: map[uiir.Node_Id]string, recovery := false) -> bool {
	pr := &h.profiles[p]
	pr.diag_sig = diag_sig(h.diags[:])
	inst_free(h, &pr.inst)
	pr.inst = inst
	if pr.has {
		t.generation, t.view_rev = pr.tree.generation, pr.tree.view_rev
		same, _ := uiir.tree_equal(&pr.tree, t)
		if same && pr.recovery == recovery {
			uiir.tree_destroy(t)
			return false
		}
	}
	pr.gen += 1
	t.generation, t.view_rev = pr.gen, h.view_rev
	if pr.has_prev do uiir.tree_destroy(&pr.prev)
	pr.prev, pr.has_prev = pr.tree, pr.has
	pr.tree, pr.has, pr.recovery = t^, true, recovery
	return true
}

@(private)
diag_sig :: proc(diags: []Diag) -> u64 {
	h := u64(0xcbf29ce484222325)
	mix_s :: proc(h: ^u64, s: string) {
		for i in 0 ..< len(s) do h^ = (h^ ~ u64(s[i])) * 0x100000001b3
		h^ = (h^ ~ 0xff) * 0x100000001b3
	}
	for d in diags {
		mix_s(&h, d.provider)
		mix_s(&h, d.component)
		mix_s(&h, d.file)
		mix_s(&h, d.text)
		h = (h ~ (u64(d.line) << 8 | u64(d.level))) * 0x100000001b3
	}
	return h
}

@(private)
profile_needs_compose :: proc(h: ^Host, g: ^Generation, p: int, dsig: u64) -> bool {
	pr := &h.profiles[p]
	if !pr.has || pr.recovery || len(g.units[p]) == 0 || pr.diag_sig != dsig do return true
	for _, u in g.units[p] do if u.dirty do return true
	return false
}

// Composes every active profile of the current generation and commits what changed.
// changed[p]: profile p has a new tree. A render failure from a provider that is not bundled
// (a late failure), or a whole tree refused with such a provider in it (compose_blame),
// quarantines that provider and reloads without it (stock comes back); a bundled component's
// failure keeps its last good fragment. The failure that makes CRASH_LOOP_LIMIT in a row
// turns safe mode on and reloads now: the bundled package alone, in this update.
host_update :: proc(h: ^Host) -> (changed: [2]bool) {
	if h.cur == nil do return
	invalidate(h, h.cur)
	dsig := diag_sig(h.diags[:])
	quarantine: string
	clean := true
	for p in 0 ..< len(h.profiles) {
		if !h.profiles[p].active do continue
		if !profile_needs_compose(h, h.cur, p, dsig) do continue
		h.composes += 1
		t, err, failed, inst := compose(h, h.cur, u8(p), h.profiles[p].gen + 1, &h.diags)
		for f in failed {
			clean = false
			h.late_failures += 1
			if f.trust != .Bundled && quarantine == "" do quarantine = strings.clone(f.provider, context.temp_allocator)
		}
		if err != "" {
			clean = false
			host_diag(&h.diags, "", h.root, "", 0, DIAG_ERROR, fmt.tprintf("the tree does not validate: %s", err))
			continue
		}
		h.profiles[p].diag_sig = diag_sig(h.diags[:])
		if profile_commit(h, u8(p), &t, inst) do changed[p] = true
	}
	entered := !clean && note_failure(h) // only a reload that commits clears fail_count
	switch {
	case quarantine != "":
		host_quarantine(h, quarantine) // in safe mode, its reload loads the bundled package alone
	case entered && h.reloading == 0 && h.has_pkg:
		host_reload(h, nil)
	case:
		return
	}
	for p in 0 ..< len(h.profiles) do if h.profiles[p].active do changed[p] = true
	return
}

// Turns a profile on (the headless host: a client subscribed with it); composes it now.
host_activate :: proc(h: ^Host, p: u8) {
	if h.profiles[p].active do return
	h.profiles[p].active = true
	if h.cur == nil {
		host_recovery_commit(h)
		return
	}
	host_update(h)
}

// One more failure in a row. True: this one turned safe mode on (the caller reloads now).
@(private)
note_failure :: proc(h: ^Host) -> bool {
	h.fail_count += 1
	if h.fail_count >= CRASH_LOOP_LIMIT && !h.safe_mode {
		h.safe_mode = true
		host_diag(&h.diags, "", "", "", 0, DIAG_ERROR, fmt.tprintf("%d failures in a row: safe mode (user and mod UI code is bypassed until it is fixed)", h.fail_count))
		return true
	}
	return false
}

// Drops provider's code: reloads the package without it (stock comes back).
host_quarantine :: proc(h: ^Host, provider: string) {
	if provider == "" || provider == BUNDLED_PROVIDER || h.quarantined[provider] do return
	h.quarantined[strings.clone(provider, h.allocator)] = true
	h.quarantines += 1
	host_diag(&h.diags, provider, "", "", 0, DIAG_ERROR, fmt.tprintf("provider %s failed after it loaded: quarantined, the stock UI is back", provider))
	if h.has_pkg do host_reload(h, nil)
}

// Drops component id's override or replacement (deck.ui.restore); refused for an id with no
// bundled component (nothing to restore).
host_restore :: proc(h: ^Host, id: string) {
	if h.cur != nil && !has_bundled(h.cur, id) do return
	if !h.restored[id] do h.restored[strings.clone(id, h.allocator)] = true
	if h.cur != nil do mark_all_dirty(h.cur)
}

// The user chose by for target's conflicting replacements.
host_choose :: proc(h: ^Host, target, by: string) {
	if old, ok := h.chosen[target]; ok {
		delete(old, h.allocator)
		h.chosen[target] = strings.clone(by, h.allocator)
	} else {
		h.chosen[strings.clone(target, h.allocator)] = strings.clone(by, h.allocator)
	}
	if h.cur != nil do mark_all_dirty(h.cur)
}

// ---- events, state ----

// Only read a committed UIIR action preset, bounded to a single Str.
drag_preset :: proc(args: string) -> json.Object {
	if args == "" || len(args) > uiir.MAX_TEXT do return nil
	v, _ := jg.parse_string(args, .JSON, true, context.temp_allocator)
	return v.(json.Object) or_else nil
}

// Expand a selected file only at release, from the same committed tree. Putting
// the whole selection on every row would make Select All quadratic.
drag_payload :: proc(t: ^uiir.Tree, src: ^uiir.Node) -> string {
	payload := uiir.str_get(t, t.actions[src.events[.Drag]].args_json)
	if src.kind != .Tree_Item || .Selected not_in src.flags do return payload
	o := drag_preset(payload)
	if !(o["selection"].(json.Boolean) or_else false) || (o["kind"].(json.String) or_else "") != "file" do return payload
	parent := src.parent
	for parent != 0 && t.nodes[parent].kind != .Tree do parent = t.nodes[parent].parent
	if parent == 0 do return ""
	handles := make(json.Array, context.temp_allocator)
	for &n in t.nodes {
		if n.kind != .Tree_Item || n.component != src.component || n.provider != src.provider || .Selected not_in n.flags do continue
		ref := n.events[.Drag]
		if ref == 0 || t.actions[ref].kind != lua.UI_ACTION_INTENT do continue
		p := &n
		for p.parent != 0 && p.flags & {.Hidden, .Disabled, .Mirror} == {} && p.kind != .Tree do p = &t.nodes[p.parent]
		if p != &t.nodes[parent] do continue
		row := o
		if &n != src do row = drag_preset(uiir.str_get(t, t.actions[ref].args_json))
		if (row["kind"].(json.String) or_else "") == "file" do append(&handles, row["handle"])
	}
	o["handles"] = handles
	text, err := json.marshal(o, {}, context.temp_allocator)
	return err == nil ? string(text) : ""
}

// A client's event on a node of profile's committed tree: an intent runs in its component's VM
// (its component re-renders at the next host_update); a core action becomes a "dispatch" effect
// for the client to send as a command (with the node's provenance). gen: the generation the
// client pressed on (0: the caller's is the committed tree, the window's own); an older one is
// refused unless it is the previous generation and the node's action there is the same (a
// toggle never fires the action it turned into). The action's own args stand; a client's are
// merged in (never over them) for value-bearing events only (change, submit). False: no such
// node or event, a stale generation, or the intent failed (a diagnostic says why).
host_event :: proc(h: ^Host, p: u8, node: uiir.Node_Id, event: string, args_json: string = "", gen: u64 = 0, local_drop := "") -> (ok: bool, err: string) {
	pr := &h.profiles[p]
	if !pr.has || h.cur == nil do return false, "no tree"
	t := &pr.tree
	idx := node_index(t, node)
	if idx == 0 do return false, "no such node"
	n := &t.nodes[idx]
	ek: uiir.Event_Kind
	found := false
	for name, k in uiir.EVENT_NAMES do if name == event {ek, found = k, true}
	if !found || ek == .Drag || n.events[ek] == 0 do return false, "the node has no such event"
	a := t.actions[n.events[ek]]
	id, args := uiir.str_get(t, a.id), uiir.str_get(t, a.args_json)
	if gen != 0 && gen != t.generation {
		if !pr.has_prev || pr.prev.generation != gen do return false, "a stale generation"
		pi := node_index(&pr.prev, node)
		if pi == 0 || pr.prev.nodes[pi].events[ek] == 0 do return false, "a stale generation"
		old, cur := pr.prev.providers[pr.prev.nodes[pi].provider], t.providers[n.provider]
		if old.trust != cur.trust || uiir.str_get(&pr.prev, old.id) != uiir.str_get(t, cur.id) do return false, "a stale generation: the provider changed"
		pa := pr.prev.actions[pr.prev.nodes[pi].events[ek]]
		if pa.kind != a.kind || uiir.str_get(&pr.prev, pa.id) != id || uiir.str_get(&pr.prev, pa.args_json) != args {
			return false, "a stale generation: the node's action changed"
		}
	}
	if ek == .Toggle && n.kind == .Dialog && .No_Dismiss in n.flags && uiir.trust_is_local_ui(t.providers[n.provider].trust) {
		// Route through the field's own component and instance, never a nested dialog.
		for j := n.first_child; j != 0; {
			x := &t.nodes[j]
			if x.kind == .Field && .No_Dismiss in x.flags do return host_event(h, p, x.id, event, gen = gen)
			if x.kind != .Dialog && x.first_child != 0 {j = x.first_child; continue}
			for j != idx && t.nodes[j].next_sibling == 0 do j = t.nodes[j].parent
			if j == idx do break
			j = t.nodes[j].next_sibling
		}
	}
	value_event := (ek == .Change || ek == .Submit) && args_json != "" && args_json != "{}"
	// Decode once: the same preset both opts into a drag and wins the merge.
	preset: json.Value
	if (value_event || ek == .Drop) && args != "" {
		if len(args) > uiir.MAX_TEXT do return false, "oversized action preset"
		preset, _ = jg.parse_string(args, .JSON, true, context.temp_allocator)
	}
	if value_event do args = merge_args(args, preset, args_json)
	// Only the native window can supply a payload. A browser may name a source
	// in this exact generation; both presets come from the committed tree.
	drop := local_drop
	if ek == .Drop && drop == "" {
		// A hex node ID, a zone name and a boolean fit in 64 bytes on the wire.
		if len(args_json) > 64 do return false, "oversized drop coordinates"
		target, _ := preset.(json.Object)
		v, _ := jg.parse_string(args_json, .JSON, true, context.temp_allocator, max_depth = 1, max_keys = 3)
		o, _ := v.(json.Object)
		accept := target["accept_drag"].(json.Boolean) or_else false
		if accept || "source" in o {
			if !accept || gen != t.generation || len(o) != 3 do return false, "not a current drag"
			source := string(o["source"].(json.String) or_else "")
			zone := string(o["zone"].(json.String) or_else "")
			alt, flag := o["alt"].(json.Boolean)
			if !flag || !slice.contains([]string{"center", "left", "right", "top", "bottom"}, zone) do return false, "invalid drop coordinates"
			from, parsed := strconv.parse_u64_of_base(strings.trim_prefix(source, "0x"), 16)
			si := node_index(t, uiir.Node_Id(from))
			if !parsed || si == 0 || si == idx do return false, "no drag source"
			src := &t.nodes[si]
			ref := src.events[.Drag]
			if (src.kind != .Tree_Item && src.kind != .Tab) || ref == 0 || t.actions[ref].kind != lua.UI_ACTION_INTENT ||
			   !uiir.trust_is_local_ui(t.providers[src.provider].trust) {
				return false, "not a trusted drag source"
			}
			for i in ([2]u32{si, idx}) {
				for j := i; j != 0; j = t.nodes[j].parent {
					if t.nodes[j].flags & {.Hidden, .Disabled, .Mirror} != {} do return false, "inactive drag node"
				}
			}
			payload := drag_payload(t, src)
			if payload == "" do return false, "empty drag preset"
			drop = fmt.tprintf(`{{"payload":%s,"zone":"%s","alt":%v}}`, payload, zone, bool(alt))
		}
	}
	if ek == .Drop && drop != "" {
		if gen != t.generation || a.kind != lua.UI_ACTION_INTENT || !uiir.trust_is_local_ui(t.providers[n.provider].trust) do return false, "not a current trusted drop target"
		args = merge_args(args, preset, drop)
	}
	if a.kind != lua.UI_ACTION_INTENT {
		b := strings.builder_make(context.temp_allocator)
		strings.write_string(&b, `{"action":`)
		json_str(&b, id)
		strings.write_string(&b, `,"args":`)
		strings.write_string(&b, args == "" ? "{}" : args)
		strings.write_string(&b, `,"kind":`) // a native action is the client's, never a core command
		json_str(&b, int(a.kind) < len(lua.UI_ACTION_KIND_NAMES) ? lua.UI_ACTION_KIND_NAMES[a.kind] : "")
		fmt.sbprintf(&b, `,"provenance":{{"provider":`)
		json_str(&b, uiir.str_get(t, t.providers[n.provider].id))
		strings.write_string(&b, `,"component":`)
		json_str(&b, n.component > 0 && int(n.component) <= len(h.cur.components) ? h.cur.components[n.component - 1].id : "")
		fmt.sbprintf(&b, `,"node":"0x%x"}}}}`, u64(n.id))
		host_effect_fn(h, "deck.actions.dispatch", strings.to_string(b))
		return true, ""
	}
	if n.component == 0 || int(n.component) > len(h.cur.components) do return false, "the node has no component"
	comp := &h.cur.components[n.component - 1]
	key := state_key(comp, pr.inst[node] or_else "")
	state_ensure(h, h.cur, comp, key, &h.diags)
	h.in_event = true
	e := lua.ui_vm_intent(h.cur.vms[comp.vm], comp.module, key, id, args, context.temp_allocator)
	h.in_event = false
	if e != "" {
		host_diag(&h.diags, comp.provider, comp.id, comp.file, 0, DIAG_ERROR, e)
		switch {
		case note_failure(h) && h.reloading == 0 && h.has_pkg:
			host_reload(h, nil) // safe mode, now
		case comp.trust != .Bundled:
			host_quarantine(h, comp.provider)
		}
		return false, e
	}
	if uiir.trust_is_local_ui(comp.trust) && comp.id == "deckhand.job_sheet" && id == "save" {
		v, _ := jg.parse_string(args, .JSON, true, context.temp_allocator)
		preset, _ := v.(json.Object)
		if serial, ok := preset["save_serial"].(json.Integer); ok && serial > 0 do h.job_submit, h.job_serial = node, serial
	}
	state_save(h, comp, key)
	mark_component_dirty(h.cur, comp.id)
	return true, ""
}

// Only the originating, still-mounted local UI component (.Bundled or .User override) may
// receive a window callback. These intents are never client events and never reach mods.
host_window_intent :: proc(h: ^Host, node: uiir.Node_Id, intent: string, args := "{}") -> bool {
	if h.cur == nil do return false
	owner: string
	switch intent {
	case "validate", "save_result": owner = "deckhand.job_sheet"
	case "machine_result":         owner = "deckhand.settings"
	case: return false
	}
	pr := &h.profiles[PROFILE_DESKTOP]
	inst, mounted := pr.inst[node]
	if !mounted do return false
	i := node_index(&pr.tree, node)
	if i == 0 do return false
	idx := pr.tree.nodes[i].component
	if idx == 0 || int(idx) > len(h.cur.components) do return false
	comp := &h.cur.components[idx - 1]
	if !uiir.trust_is_local_ui(comp.trust) || comp.id != owner do return false
	key := state_key(comp, inst)
	if key not_in h.cur.state_ready do return false
	if err := lua.ui_vm_intent(h.cur.vms[comp.vm], comp.module, key, intent, args, context.temp_allocator); err != "" {
		host_diag(&h.diags, comp.provider, comp.id, comp.file, 0, DIAG_ERROR, err)
		return false
	}
	mark_component_dirty(h.cur, comp.id)
	return true
}

@(private)
node_index :: proc(t: ^uiir.Tree, node: uiir.Node_Id) -> u32 {
	for i in 1 ..< len(t.nodes) do if t.nodes[i].id == node do return u32(i)
	return 0
}

// preset's keys over client's (both JSON objects; preset may be ""), sorted (temp).
@(private)
merge_args :: proc(preset: string, parsed: json.Value, client: string) -> string {
	cv, cerr := jg.parse_string(client, .JSON, true, context.temp_allocator)
	co, cok := cv.(json.Object)
	if cerr != nil || !cok do return preset
	if preset != "" {
		po, pok := parsed.(json.Object)
		if !pok do return preset
		for k, v in po do co[k] = v
	}
	text, merr := json.marshal(co, {sort_maps_by_key = true}, context.temp_allocator)
	return merr == nil ? string(text) : preset
}

@(private)
state_save :: proc(h: ^Host, comp: ^Component, key: string) {
	if !comp.has_state do return
	text, schema, ok := lua.ui_vm_state_export(h.cur.vms[comp.vm], comp.module, key, h.allocator)
	if !ok do return
	if old, has := &h.state_store[key]; has {
		delete(old.json, h.allocator)
		old^ = {text, schema}
	} else if state_count(h, comp.provider) >= MAX_STATE_ENTRIES_PER_PROVIDER {
		delete(text, h.allocator)
		msg := fmt.tprintf("%s keeps ui.state for more than %d instances: no more is saved", comp.provider, MAX_STATE_ENTRIES_PER_PROVIDER)
		for d in h.diags do if d.text == msg do return
		host_diag(&h.diags, comp.provider, comp.id, comp.file, 0, DIAG_WARN, msg)
	} else {
		h.state_store[strings.clone(key, h.allocator)] = {text, schema}
	}
}

// How many instances of provider's components h.state_store keeps ("<provider>/…" keys).
@(private)
state_count :: proc(h: ^Host, provider: string) -> int {
	n := 0
	for k in h.state_store do if len(k) > len(provider) && k[len(provider)] == '/' && strings.has_prefix(k, provider) do n += 1
	return n
}

// Every instance's persisted ui.state: {"<provider>/<component>/": {"schema": n, "data": {…}}}
// (sorted keys; what the core saves to <data_dir>/ui-state.json).
host_state_json :: proc(h: ^Host, allocator := context.allocator) -> string {
	keys := make([dynamic]string, context.temp_allocator)
	for k in h.state_store do append(&keys, k)
	slice.sort(keys[:])
	b := strings.builder_make(allocator)
	strings.write_byte(&b, '{')
	for k, i in keys {
		if i > 0 do strings.write_byte(&b, ',')
		s := h.state_store[k]
		json_str(&b, k)
		fmt.sbprintf(&b, `:{{"data":%s,"schema":%d}}`, s.json, s.schema)
	}
	strings.write_byte(&b, '}')
	return strings.to_string(b)
}

// Loads saved ui.state (applied when components load: the next reload).
host_state_load :: proc(h: ^Host, text: string) -> bool {
	v, err := jg.parse_string(text, .JSON, true, context.temp_allocator)
	if err != nil do return false
	o, ok := v.(json.Object)
	if !ok do return false
	for k, x in o {
		e, eok := x.(json.Object)
		if !eok do continue
		schema, _ := e["schema"].(json.Integer)
		data, merr := json.marshal(e["data"], {}, context.temp_allocator)
		if merr != nil do continue
		if old, has := &h.state_store[k]; has {
			delete(old.json, h.allocator)
			old^ = {strings.clone(string(data), h.allocator), i64(schema)}
		} else if slash := strings.index_byte(k, '/'); slash > 0 && state_count(h, k[:slash]) >= MAX_STATE_ENTRIES_PER_PROVIDER {
			continue // over the provider's cap
		} else {
			h.state_store[strings.clone(k, h.allocator)] = {strings.clone(string(data), h.allocator), i64(schema)}
		}
	}
	return true
}

// Resets component id's ui.state, every instance of it (drops what was saved; its defaults
// come back).
host_state_reset :: proc(h: ^Host, id: string) {
	if h.cur == nil do return
	comp := resolve(h, h.cur, id)
	if comp == nil do return
	prefix := state_key(comp, "")
	keys := make([dynamic]string, context.temp_allocator)
	for k in h.state_store do if strings.has_prefix(k, prefix) do append(&keys, k)
	for k in keys {
		key, v := delete_key(&h.state_store, k)
		delete(key, h.allocator)
		delete(v.json, h.allocator)
	}
	clear(&keys)
	for k in h.cur.state_ready do if strings.has_prefix(k, prefix) do append(&keys, strings.clone(k, context.temp_allocator))
	if len(keys) == 0 do append(&keys, prefix)
	for k in keys {
		if d := lua.ui_vm_state_init(h.cur.vms[comp.vm], comp.module, k, "", 0, context.temp_allocator); d != "" do host_diag(&h.diags, comp.provider, comp.id, comp.file, 0, DIAG_WARN, d)
	}
	for &m in h.cur.units do for _, u in m do if u.component == comp.id {
		u.has_props_hash = false
		u.props_hash = 0
	}
	mark_component_dirty(h.cur, comp.id)
}

// ---- inspect ----

// deck.ui.inspect(node_key | component_id): {id, component, provider, source = {file, line},
// bounds, focus, overflow, generation, diag} of the desktop tree's node (temp JSON; "null":
// none). Bounds and overflow are the window's to fill (layout decides them): null and false here.
host_inspect :: proc(h: ^Host, q: string) -> string {
	pr := &h.profiles[PROFILE_DESKTOP]
	if !pr.has do return "null"
	t := &pr.tree
	idx := u32(0)
	if h.cur != nil {
		if comp := resolve(h, h.cur, q); comp != nil {
			ci := component_index(h.cur, comp)
			for i in 1 ..< len(t.nodes) do if t.nodes[i].component == ci {idx = u32(i); break}
		}
	}
	if idx == 0 do for i in 1 ..< len(t.nodes) do if uiir.str_get(t, t.nodes[i].key) == q {idx = u32(i); break}
	if idx == 0 do return "null"
	n := &t.nodes[idx]
	comp_id := ""
	if h.cur != nil && n.component > 0 && int(n.component) <= len(h.cur.components) do comp_id = h.cur.components[n.component - 1].id
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"id":"0x%x","component":`, u64(n.id))
	json_str(&b, comp_id)
	strings.write_string(&b, `,"provider":`)
	json_str(&b, uiir.str_get(t, t.providers[n.provider].id))
	strings.write_string(&b, `,"source":{"file":`)
	json_str(&b, uiir.str_get(t, n.src.file))
	fmt.sbprintf(&b, `,"line":%d}},"bounds":null,"focus":{{"focusable":%v,"order":%d}},"overflow":false,"generation":%d,"diag":`, n.src.line, n.focus.focusable, n.focus.order, t.generation)
	diag := ""
	for d in h.diags do if d.component == comp_id && comp_id != "" do diag = d.text
	if diag == "" do strings.write_string(&b, "null")
	else do json_str(&b, diag)
	strings.write_byte(&b, '}')
	return strings.to_string(b)
}

// ---- small things ----

// s as a JSON string (uiir's escaping: ", \ and bytes < 0x20).
json_str :: proc(b: ^strings.Builder, s: string) {
	strings.write_byte(b, '"')
	for i in 0 ..< len(s) {
		ch := s[i]
		switch ch {
		case '"': strings.write_string(b, `\"`)
		case '\\': strings.write_string(b, `\\`)
		case '\n': strings.write_string(b, `\n`)
		case '\r': strings.write_string(b, `\r`)
		case '\t': strings.write_string(b, `\t`)
		case '\b': strings.write_string(b, `\b`)
		case '\f': strings.write_string(b, `\f`)
		case:
			if ch < 0x20 do fmt.sbprintf(b, `\u%04x`, ch)
			else do strings.write_byte(b, ch)
		}
	}
	strings.write_byte(b, '"')
}

// A unit's render count (tests: what re-rendered).
host_renders :: proc(h: ^Host, p: u8, key: string) -> int {
	if h.cur == nil do return 0
	if u, ok := h.cur.units[p][key]; ok do return u.renders
	return 0
}

// A unit's props-memo hit count (tests: renders skipped when props and state were unchanged).
host_memo_hits :: proc(h: ^Host, p: u8, key: string) -> int {
	if h.cur == nil do return 0
	if u, ok := h.cur.units[p][key]; ok do return u.memo_hits
	return 0
}

// Invariants for cached unit fragments and props-hash memoization.
host_units_check :: proc(h: ^Host) {
	if h.cur == nil do return
	assert(h.memo_hits == 0 || h.renders > 0, "host memo hit requires at least one prior render")
	live_hits := 0
	for &m in h.cur.units do for _, u in m {
		assert(!u.has_props_hash || (u.ok && !u.failed), "cached props_hash requires a valid non-failed fragment")
		assert(u.memo_hits == 0 || u.renders > 0, "unit memo hit requires at least one prior render")
		live_hits += u.memo_hits
	}
	assert(live_hits <= h.memo_hits, "live unit memo hits cannot exceed host total")
}
