package lua_sandbox

// The UI profile (docs/programmable-ide/W01-ARCHITECTURE.md DR-05, §3.2): a persistent VM on
// the same sandbox as `deckhand do` and the mods (sandbox.odin: the allocation cap, the
// instruction and wall budgets, the safe libraries, text-only chunks, no io/os/package/debug),
// that loads a UI package's modules and renders its components.
//
// Phases. A module loads in .Load (deck.ui.extend/replace/layout/theme/command/keybinding may
// register then, and only then); select(view) runs in .Select and render(props, st, ctx) in
// .Render; an intent handler runs in .Intent. Side effects (deck.actions.dispatch, deck.exec,
// deck.timer.after, deck.ui.restore) raise in every phase but .Intent: render and select are
// pure, and a candidate generation (reload.odin in src/uilua) loads with side effects disabled.
//
// Output. render returns a node table (ui.* constructors make them: {t = kind, key = …,
// …props, [1..n] = children}); a C-side walker (ui_walk_node) copies it straight into a
// uiir.Tree_Builder, every string copied into the tree (Tree.strings): no Lua string or
// callback outlives the call, so nothing borrowed crosses a generation. A slot is a Slot node
// whose text is the slot id (its walked children are the fallback); ui.use(id) is a Slot node
// "use:<id>" and ctx.original() a Slot node "original:": the host (src/uilua) composes them.
//
// Isolation. Each module runs with its own _ENV (its globals are its own; _G is that table),
// reading through a frozen base: the safe base functions, the standard libraries, ui and deck,
// each a userdata proxy (rawset cannot reach it, its metatable is protected), and no `load`.
// The host runs bundled code in one VM and user and mod code in another (src/uilua), so no
// module can change what another calls, and one that exhausts its VM's memory cap starves only
// that VM: a call that hit the cap fails even when a pcall swallowed it, and the VM is not used
// again. render() gets ui.state read-only.
//
// Budgets are per call (ui_budget_start): UI_DEFAULT_MAX_INSTRUCTIONS per render (§4.3: 2 M),
// UI_DEFAULT_MAX_MEM for the VM (32 MiB; the bundled desk can grow on demand).

import "base:intrinsics"
import "base:runtime"
import "core:c"
import "core:encoding/json"
import "core:fmt"
import "core:math"
import "core:mem"
import "core:mem/virtual"
import "core:slice"
import "core:strings"
import "core:time"
import jg "../jsonguard"
import "../uiir"

UI_DEFAULT_MAX_MEM :: 32 * 1024 * 1024
// A large Settings view peaked near 94 MiB. Allow a replacement while the old
// view is still live, but keep a hard stop for a runaway bundled component.
UI_BUNDLED_MAX_MEM :: 256 * 1024 * 1024
UI_DEFAULT_MAX_INSTRUCTIONS :: i64(2_000_000)
UI_DEFAULT_DEADLINE :: 1 * time.Second
UI_MAX_MODULE_BYTES :: 256 * 1024

// Lua patterns in a user's or a mod's UI VM (ui_pattern_check_cb): string.find/match/gmatch/gsub
// run in C, where the instruction hook never fires, so a pattern that backtracks a lot holds the
// window's main thread past every budget. One is refused before it runs when its subject or
// pattern is too long, it has too many quantifiers, or its worst case (each quantifier that can
// backtrack: the longest run of the subject its item matches, + 1; up to a literal that ends the
// match, only its runs without that literal) passes UI_PATTERN_COST_MAX.
UI_PATTERN_SUBJECT_MAX :: 16 * 1024
UI_PLAIN_SUBJECT_MAX :: 64 * 1024 // find with plain = true, or a pattern without special characters
UI_PATTERN_MAX :: 256
UI_PATTERN_QUANTIFIERS_MAX :: 8
UI_PATTERN_COST_MAX :: f64(1 << 22)

UI_REG_MODS :: "__dh_ui_mods" // module name -> what it returned
UI_REG_STATE :: "__dh_ui_state" // state key -> ui.state table
UI_REG_HELPERS :: "__dh_ui_helpers" // UI_PRELUDE's functions
UI_REG_VIEW_CACHE :: "__dh_ui_view_cache" // selector -> decoded Lua table (trusted VM only; invalidated on view change)
UI_REG_BACKING :: "__dh_ui_backing" // the table behind the read-only `ui` (ui.tokens)
UI_REG_BASE :: "__dh_ui_base" // what a module's _ENV reads through: frozen stdlib, ui, deck
UI_REG_ENV_MT :: "__dh_ui_env_mt" // every module _ENV's (protected) metatable
UI_REG_FN_ID :: "__dh_ui_fn_id" // weak-keyed table (__mode="k"): closure -> monotonic u64 id (no ABA)

// Registrations per VM: far below a u16 index (the host's component index), and each one a
// bounded amount of host memory outside the Lua cap.
UI_MAX_EXTENDS :: 4096
UI_MAX_REPLACES :: 1024
UI_MAX_COMMANDS :: 1024
UI_MAX_KEYBINDINGS :: 1024
UI_MAX_LAYOUTS :: 256
UI_MAX_THEMES :: 256

UI_Phase :: enum u8 {Idle, Load, Select, Render, Intent}
UI_PHASE_NAMES := [UI_Phase]string {
	.Idle   = "idle",
	.Load   = "load",
	.Select = "select()",
	.Render = "render()",
	.Intent = "intent",
}

// The prop names the walker reads (ui/api.lua lists the same: uilua_test checks it).
UI_TONE_NAMES := [?]string{"", "default", "muted", "secondary", "accent", "running", "waiting", "done", "error", "on_accent"}
UI_WEIGHT_NAMES := [?]string{"", "regular", "medium", "semibold", "bold"}
// Text sizes (uiir.Style.size): caption, body, title (section), heading (surface), display (hero).
UI_SIZE_NAMES := [?]string{"", "caption", "body", "title", "heading", "display"}
UI_ALIGN_NAMES := [?]string{"", "start", "center", "end", "stretch", "between"}
UI_MOTION_NAMES := [?]string{"", "hover", "switch", "slide"}
// reveal (uiir.Style.reveal): "hover" draws a node only while its parent is hovered, focused within or selected.
UI_REVEAL_NAMES := [?]string{"", "hover"}
UI_NAV_NAMES := [?]string{"", "vertical", "horizontal", "grid"}
UI_LIVE_NAMES := [?]string{"", "polite", "assertive"}
UI_ROLE_NAMES := [?]string {
	"", "button", "link", "heading", "list", "listitem", "tab", "tablist", "tree", "treeitem", "dialog", "status", "region",
	"navigation", "main", "complementary", "toolbar", "menu", "menuitem", "textbox", "checkbox", "img", "separator", "alert", "log", "group",
}
UI_ACTION_KIND_NAMES := [?]string{"core", "native", "intent", "mod"}
UI_ACTION_INTENT :: u8(2)
UI_VIEW_KIND_NAMES := [?]string{"", "tab", "doc"}
// The functions on ui, deck, deck.ui, deck.actions and deck.timer beside the node constructors
// (ui_setup_cb registers deck.ui's from this list; ui/api.lua lists the same: api_contract_test).
UI_FUNCTION_NAMES := [?]string{"slot", "use", "component", "intent"}
UI_DECK_NAMES := [?]string{"log", "act", "exec"}
UI_DECK_UI_NAMES := [?]string{"extend", "replace", "layout", "theme", "command", "keybinding", "inspect", "restore", "choose"}
UI_DECK_ACTIONS_NAMES := [?]string{"dispatch", "list", "applicable"}
UI_DECK_TIMER_NAMES := [?]string{"after"}
// The fields of ui.component{} the host reads (api = the API revision the component was written for).
UI_COMPONENT_FIELDS := [?]string{"id", "slot", "order", "api", "select", "render", "compact", "state", "intents"}
// The ui.* constructors that make a node of that kind (ui.slot, ui.use, ui.component and
// ui.intent are their own).
UI_NODE_CTORS := [?]uiir.Node_Kind {
	.Row, .Column, .Stack, .Grid, .Split, .Scroll, .Virtual_List, .Spacer, .Separator, .Text, .Icon, .Badge, .Markdown,
	.Diff, .Button, .Toggle, .Field, .Menu, .Menu_Item, .Tree, .Tree_Item, .Tabs, .Tab, .Table, .Dialog, .Tooltip,
	.Focus_Group, .Surface, .Native,
}

// The host's (src/uilua) side of a VM: what select() reads, where effects go, inspect/restore.
UI_View_Fn :: #type proc(ud: rawptr, selector: string) -> (json: string, ok: bool)
UI_Effect_Fn :: #type proc(ud: rawptr, kind, json: string)
UI_Query_Fn :: #type proc(ud: rawptr, what, arg: string) -> (json: string)

UI_Config :: struct {
	max_mem_bytes:    int,
	max_instructions: i64,
	deadline:         time.Duration,
	ud:               rawptr,
	view_fn:          UI_View_Fn,
	effect_fn:        UI_Effect_Fn,
	query_fn:         UI_Query_Fn,
	log_fn:           Log_Fn,
	// The bundled package's VM: only it may read the deck.ui.inspect() snapshot (every provider's
	// components and diagnostics) or pin a conflict's winner (deck.ui.choose): a mod cannot read
	// the others or choose itself.
	trusted:          bool,
}

// Load-time registrations (owned strings; provider and file of the module that made them).
UI_Extend :: struct {
	slot, component, provider, file: string,
	order:                           i64,
	line:                            u32,
}
UI_Replace :: struct {
	target, by, provider, file: string,
	wrap:                       bool,
	line:                       u32,
}
UI_Command :: struct {
	id, title, action, provider: string,
}
UI_Keybinding :: struct {
	chord, action, provider: string,
}
// A deck.ui.layout or deck.ui.theme registration: its module is "layout:<name>" / "theme:<name>".
UI_Named :: struct {
	name, provider, file: string,
}

UI_VM :: struct {
	sb:          Sandbox, // first: sandbox_from_state's pointer is the VM's
	L:           ^State,
	cfg:         UI_Config,
	allocator:   mem.Allocator,
	phase:       UI_Phase,
	provider:    string, // the module loading now (borrowed for the load)
	file:        string,
	extends:     [dynamic]UI_Extend,
	replaces:    [dynamic]UI_Replace,
	commands:    [dynamic]UI_Command,
	keybindings: [dynamic]UI_Keybinding,
	layouts:     [dynamic]UI_Named, // deck.ui.layout: modules "layout:<name>"
	themes:      [dynamic]UI_Named, // deck.ui.theme: modules "theme:<id>"
	next_fn_id:  u64, // monotonic closure id counter for UI_REG_FN_ID (prevents LClosure* ABA)
	oom:         bool, // a call hit the memory cap: the VM is not used again (host calls refuse)
}

UI_Module_Kind :: enum u8 {None, Component, Theme, Value}

UI_Component_Info :: struct {
	id, slot:                             string, // owned (allocator given)
	order:                                i64,
	has_select, has_render, has_compact:  bool,
	has_state:                            bool,
}

// What one render needs to know.
UI_Render_In :: struct {
	module:      string, // the component's module (registry key)
	component:   string, // its id (ctx.component)
	placement:   string, // the ui.use key, not the private state key
	provider:    string,
	trust:       uiir.Trust,
	file:        string, // Node.src.file of what it makes
	profile:     u8,
	tokens:      [][2]string, // the theme's (sorted by name, unique)
	tokens_hash: u64, // optional precomputed hash of tokens (host passes g.theme_hash)
	original:    bool, // a wrapping replacement: ctx.original is offered
	state_key:   string,
}

// Props-hash memoization input/output for ui_vm_render: when has_prev is true and the canonical
// hash of (props, st, profile, placement, original, ...) matches prev_hash, ui_vm_render sets
// hit = true and skips render() and ui_walk_node() so the host can reuse its cached fragment.
UI_Render_Memo :: struct {
	has_prev:  bool, // input: caller holds a valid, non-failed fragment for prev_hash
	prev_hash: u64,  // input: canonical hash of the cached fragment's render inputs
	hashable:  bool, // output: current render inputs were canonically hashable
	hash:      u64,  // output: canonical hash of current render inputs (valid when hashable)
	hit:       bool, // output: has_prev && hashable && hash == prev_hash (render & walk skipped)
}

@(private = "file", thread_local)
ui_vm_live: int

// VMs this thread created and has not destroyed yet (a resource counter for the reload tests;
// a VM lives on the thread that made it).
ui_vm_live_count :: proc() -> int {return ui_vm_live}

@(private = "file")
ui_vm_of :: proc "contextless" (L: ^State) -> ^UI_VM {return (^UI_VM)(sandbox_from_state(L))}

// Helpers the walker and the state code need, in Lua (loaded once per VM, kept in the registry).
@(private = "file")
UI_PRELUDE :: `
local function copy(v, d)
	if type(v) ~= "table" then return v end
	if d > 32 then error("ui.state: nested too deeply", 0) end
	local t = {}
	for k, x in next, v do t[k] = copy(x, d + 1) end
	return t
end
local h = {}
function h.state_make(spec, stored, stored_schema)
	local st = type(spec.state) == "table" and spec.state or {}
	local s = copy(st.defaults or {}, 0)
	if stored == nil then return s, nil end
	local schema = st.schema or 1
	if stored_schema ~= schema then
		if type(st.migrate) ~= "function" then
			return s, "ui.state: saved schema " .. tostring(stored_schema) .. ", component wants " .. tostring(schema) .. " and has no migrate: reset"
		end
		local ok, m = pcall(st.migrate, copy(stored, 0), stored_schema)
		if not ok or type(m) ~= "table" then return s, "ui.state: migrate failed (" .. tostring(m) .. "): reset" end
		stored = m
	end
	for k, v in next, stored do s[k] = copy(v, 0) end
	return s, nil
end
function h.state_pick(spec, s, reloading)
	local st = type(spec.state) == "table" and spec.state or {}
	local out = {}
	if type(st.persist) == "table" then
		for _, k in ipairs(st.persist) do if s[k] ~= nil then out[k] = copy(s[k], 0) end end
	end
	if reloading and type(st.retain) == "table" then
		for _, k in ipairs(st.retain) do if s[k] ~= nil then out[k] = copy(s[k], 0) end end
	end
	return out, st.schema or 1
end
function h.flatten(spec, appearance)
	if type(spec) ~= "table" or type(spec.appearance) ~= "table" then
		error("a theme returns {id, name, appearance = {dark = tokens, light = tokens}}", 0)
	end
	local toks = spec.appearance[appearance]
	if type(toks) ~= "table" then error("the theme has no " .. appearance .. " appearance", 0) end
	local out = {}
	local function walk(prefix, t, d)
		if d > 4 then error("theme tokens nested too deeply", 0) end
		for k, v in next, t do
			local name = prefix .. tostring(k)
			if type(v) == "table" then walk(name .. ".", v, d + 1)
			elseif type(v) == "string" or type(v) == "number" then out[#out + 1] = {name, tostring(v)}
			else error("theme token " .. name .. ": want a string or a table", 0) end
		end
	end
	walk("", toks, 0)
	return out
end
-- render()'s view of ui.state: reads see the state (nested tables too), writes raise. A rawset
-- lands on this throwaway proxy only, never the state.
function h.readonly(t)
	local p = {}
	return setmetatable(p, {
		__index = function(_, k)
			local v = t[k]
			if type(v) == "table" then return h.readonly(v) end
			return v
		end,
		__newindex = function() error("ui.state is read-only in render(): change it in an intent", 2) end,
		__len = function() return #t end,
		__pairs = function()
			return function(_, k)
				local nk, nv = next(t, k)
				if type(nv) == "table" then nv = h.readonly(nv) end
				return nk, nv
			end, p, nil
		end,
		__metatable = false,
	})
end
return h
`

@(private = "file")
ui_caller_line :: proc "contextless" (L: ^State) -> i64 {
	ar: Debug
	if lua_getstack(L, 1, &ar) != 0 && lua_getinfo(L, "l", &ar) != 0 do return i64(max(ar.currentline, 0))
	return 0
}

// Raises msg (formatted into a stack buffer first: lua_error does not return).
@(private = "file")
ui_raise :: proc "contextless" (L: ^State, format: string, args: ..any) -> c.int {
	context = runtime.default_context()
	buf: [512]u8
	s := fmt.bprintf(buf[:], format, ..args)
	lua_push_odin_string(L, s)
	return lua_error(L)
}

@(private = "file")
ui_check_budget :: proc "contextless" (L: ^State) {
	sb := sandbox_from_state(L)
	if sb == nil do return
	if reason := check_budget(L, sb, 0); reason != nil {
		lua_pushstring(L, reason)
		lua_error(L)
	}
}

// t[key] = v without metamethods (v on the top, popped).
@(private = "file")
ui_rawset_str :: proc "contextless" (L: ^State, t: c.int, key: cstring) {
	t := lua_absindex(L, t) // the table, counted with the value on the top
	lua_pushstring(L, key)
	lua_pushvalue(L, -2)
	lua_rawset(L, t)
	lua_pop(L, 1)
}

// Pushes t[name] without metamethods; returns its type.
@(private = "file")
ui_field :: proc "contextless" (L: ^State, t: c.int, name: cstring) -> c.int {
	t := lua_absindex(L, t)
	lua_pushstring(L, name)
	return lua_rawget(L, t)
}

// ---- constructors ----

// ui.<kind>(props | text): props.t = kind, props._line = the caller's line.
@(private = "file")
ui_ctor_cb :: proc "c" (L: ^State) -> c.int {
	ui_check_budget(L)
	tbl: c.int
	switch lua_type(L, 1) {
	case LUA_TTABLE:
		tbl = 1
	case LUA_TNONE, LUA_TNIL:
		lua_createtable(L, 0, 2)
		tbl = lua_gettop(L)
	case LUA_TSTRING, LUA_TNUMBER:
		lua_createtable(L, 1, 2)
		lua_pushvalue(L, 1)
		lua_rawseti(L, -2, 1)
		tbl = lua_gettop(L)
	case:
		return ui_raise(L, "ui constructor: want a table of props")
	}
	lua_pushvalue(L, lua_upvalueindex(1))
	ui_rawset_str(L, tbl, "t")
	if line := ui_caller_line(L); line > 0 {
		lua_pushinteger(L, line)
		ui_rawset_str(L, tbl, "_line")
	}
	lua_pushvalue(L, tbl)
	return 1
}

// ui.slot(id, {fallback = node}?)
@(private = "file")
ui_slot_cb :: proc "c" (L: ^State) -> c.int {
	ui_check_budget(L)
	if lua_type(L, 1) != LUA_TSTRING do return ui_raise(L, "ui.slot: want a slot id string")
	if lua_type(L, 2) == LUA_TTABLE {
		lua_pushvalue(L, 2)
	} else {
		lua_createtable(L, 0, 3)
	}
	tbl := lua_gettop(L)
	lua_pushstring(L, "slot")
	ui_rawset_str(L, tbl, "t")
	lua_pushvalue(L, 1)
	ui_rawset_str(L, tbl, "slot")
	if line := ui_caller_line(L); line > 0 {
		lua_pushinteger(L, line)
		ui_rawset_str(L, tbl, "_line")
	}
	return 1
}

// ui.use(component_id, {key = …}?): the component, composed in place.
@(private = "file")
ui_use_cb :: proc "c" (L: ^State) -> c.int {
	ui_check_budget(L)
	if lua_type(L, 1) != LUA_TSTRING do return ui_raise(L, "ui.use: want a component id string")
	if lua_type(L, 2) == LUA_TTABLE {
		lua_pushvalue(L, 2)
	} else {
		lua_createtable(L, 0, 3)
	}
	tbl := lua_gettop(L)
	lua_pushstring(L, "use")
	ui_rawset_str(L, tbl, "t")
	lua_pushvalue(L, 1)
	ui_rawset_str(L, tbl, "id")
	if line := ui_caller_line(L); line > 0 {
		lua_pushinteger(L, line)
		ui_rawset_str(L, tbl, "_line")
	}
	return 1
}

// ui.component{...}: a module's definition (t = "component").
@(private = "file")
ui_component_cb :: proc "c" (L: ^State) -> c.int {
	ui_check_budget(L)
	if lua_type(L, 1) != LUA_TTABLE do return ui_raise(L, "ui.component: want a table {id?, slot?, select?, render, state?, intents?, compact?}")
	lua_pushstring(L, "component")
	ui_rawset_str(L, 1, "t")
	if line := ui_caller_line(L); line > 0 {
		lua_pushinteger(L, line)
		ui_rawset_str(L, 1, "_line")
	}
	lua_pushvalue(L, 1)
	return 1
}

// ui.intent(name, args?) / deck.act(id, args?): an Action {action, args, kind} (upvalue 1: kind).
@(private = "file")
ui_action_cb :: proc "c" (L: ^State) -> c.int {
	ui_check_budget(L)
	if lua_type(L, 1) != LUA_TSTRING do return ui_raise(L, "an action needs an id string")
	if lua_type(L, 2) != LUA_TNONE && lua_type(L, 2) != LUA_TNIL && lua_type(L, 2) != LUA_TTABLE {
		return ui_raise(L, "an action's args must be a table")
	}
	has_args := lua_type(L, 2) == LUA_TTABLE
	lua_createtable(L, 0, 3)
	tbl := lua_gettop(L)
	lua_pushvalue(L, 1)
	ui_rawset_str(L, tbl, "action")
	if has_args {
		lua_pushvalue(L, 2)
		ui_rawset_str(L, tbl, "args")
	}
	lua_pushvalue(L, lua_upvalueindex(1))
	ui_rawset_str(L, tbl, "kind")
	return 1
}

// ctx.original(): the wrapped component, composed in place.
@(private = "file")
ui_original_cb :: proc "c" (L: ^State) -> c.int {
	ui_check_budget(L)
	lua_createtable(L, 0, 2)
	lua_pushstring(L, "original")
	ui_rawset_str(L, -2, "t")
	return 1
}

// ---- side effects (only in .Intent) ----

@(private = "file")
ui_effects_refused :: proc "contextless" (L: ^State, what: string) {
	vm := ui_vm_of(L)
	if vm.phase != .Intent {
		ui_raise(L, "%s: side effects are disabled in %s (only an intent may act)", what, UI_PHASE_NAMES[vm.phase])
	}
}

// Encodes arg 1 to JSON and hands it to the host as an effect of kind (upvalue 1).
@(private = "file")
ui_effect_cb :: proc "c" (L: ^State) -> c.int {
	ui_check_budget(L)
	vm := ui_vm_of(L)
	kind, _ := lua_to_odin_string(L, lua_upvalueindex(1))
	ui_effects_refused(L, kind)
	if lua_type(L, 1) != LUA_TTABLE do return ui_raise(L, "%s: want a table", kind)
	context = runtime.default_context()
	arena: virtual.Arena
	if virtual.arena_init_growing(&arena) != nil do return ui_raise(L, "%s: out of host memory", kind)
	a := virtual.arena_allocator(&arena)
	b := strings.builder_make(a)
	seen := make(map[rawptr]bool, 8, a)
	if e := lua_to_json(L, 1, &b, 1, &seen, MAX_JSON_BYTES, a); e != "" {
		buf: [256]u8
		msg := fmt.bprintf(buf[:], "%s: %s", kind, e)
		virtual.arena_destroy(&arena)
		lua_push_odin_string(L, msg)
		return lua_error(L)
	}
	if vm.cfg.effect_fn != nil do vm.cfg.effect_fn(vm.cfg.ud, kind, strings.to_string(b))
	virtual.arena_destroy(&arena)
	return 0
}

// deck.timer.after(ms, intent_name): an effect {ms, intent}.
@(private = "file")
ui_timer_cb :: proc "c" (L: ^State) -> c.int {
	ui_check_budget(L)
	vm := ui_vm_of(L)
	ui_effects_refused(L, "deck.timer.after")
	if lua_type(L, 1) != LUA_TNUMBER || lua_type(L, 2) != LUA_TSTRING do return ui_raise(L, "deck.timer.after: want (ms, intent name)")
	context = runtime.default_context()
	name, _ := lua_to_odin_string(L, 2)
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"ms":%d,"intent":`, lua_tointegerx(L, 1, nil))
	write_json_string(&b, name)
	strings.write_byte(&b, '}')
	if vm.cfg.effect_fn != nil do vm.cfg.effect_fn(vm.cfg.ud, "timer", strings.to_string(b))
	return 0
}

// ---- load-time registrations ----

@(private = "file")
ui_load_only :: proc "contextless" (L: ^State, what: string) -> ^UI_VM {
	vm := ui_vm_of(L)
	if vm.phase != .Load do ui_raise(L, "%s can only be called while the package loads", what)
	return vm
}

@(private = "file")
ui_arg_str :: proc "contextless" (L: ^State, i: c.int, what: string) -> string {
	s, ok := lua_to_odin_string(L, i)
	if !ok || len(s) == 0 || len(s) > 256 do ui_raise(L, "%s: argument %d must be a non-empty string", what, i)
	return s
}

@(private = "file")
ui_extend_cb :: proc "c" (L: ^State) -> c.int {
	ui_check_budget(L)
	vm := ui_load_only(L, "deck.ui.extend")
	if len(vm.extends) >= UI_MAX_EXTENDS do return ui_raise(L, "deck.ui.extend: too many (over %d)", UI_MAX_EXTENDS)
	slot := ui_arg_str(L, 1, "deck.ui.extend")
	comp := ui_arg_str(L, 2, "deck.ui.extend")
	order: i64
	if lua_type(L, 3) == LUA_TTABLE {
		if ui_field(L, 3, "order") == LUA_TNUMBER do order = lua_tointegerx(L, -1, nil)
		lua_pop(L, 1)
	}
	context = runtime.default_context()
	context.allocator = vm.allocator
	append(&vm.extends, UI_Extend{strings.clone(slot), strings.clone(comp), strings.clone(vm.provider), strings.clone(vm.file), order, u32(ui_caller_line(L))})
	return 0
}

@(private = "file")
ui_replace_cb :: proc "c" (L: ^State) -> c.int {
	ui_check_budget(L)
	vm := ui_load_only(L, "deck.ui.replace")
	if len(vm.replaces) >= UI_MAX_REPLACES do return ui_raise(L, "deck.ui.replace: too many (over %d)", UI_MAX_REPLACES)
	target := ui_arg_str(L, 1, "deck.ui.replace")
	by := ui_arg_str(L, 2, "deck.ui.replace")
	wrap := false
	if lua_type(L, 3) == LUA_TTABLE {
		ui_field(L, 3, "wrap")
		wrap = lua_toboolean(L, -1) != 0
		lua_pop(L, 1)
	}
	context = runtime.default_context()
	context.allocator = vm.allocator
	append(&vm.replaces, UI_Replace{strings.clone(target), strings.clone(by), strings.clone(vm.provider), strings.clone(vm.file), wrap, u32(ui_caller_line(L))})
	return 0
}

// deck.ui.layout(name, render_fn | ui.component{...}): a root the user may pick.
@(private = "file")
ui_layout_cb :: proc "c" (L: ^State) -> c.int {
	ui_check_budget(L)
	vm := ui_load_only(L, "deck.ui.layout")
	if len(vm.layouts) >= UI_MAX_LAYOUTS do return ui_raise(L, "deck.ui.layout: too many (over %d)", UI_MAX_LAYOUTS)
	name := ui_arg_str(L, 1, "deck.ui.layout")
	context = runtime.default_context()
	module := fmt.tprintf("layout:%s", name)
	lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_MODS)
	lua_push_odin_string(L, module)
	switch lua_type(L, 2) {
	case LUA_TFUNCTION:
		lua_createtable(L, 0, 3)
		lua_pushstring(L, "component")
		ui_rawset_str(L, -2, "t")
		lua_pushvalue(L, 2)
		ui_rawset_str(L, -2, "render")
	case LUA_TTABLE:
		lua_pushvalue(L, 2)
	case:
		return ui_raise(L, "deck.ui.layout: want (name, render function or ui.component{})")
	}
	lua_rawset(L, -3)
	lua_pop(L, 1)
	context.allocator = vm.allocator
	append(&vm.layouts, UI_Named{strings.clone(name), strings.clone(vm.provider), strings.clone(vm.file)})
	return 0
}

// deck.ui.theme(id, {name?, appearance = {dark = …, light = …}})
@(private = "file")
ui_theme_cb :: proc "c" (L: ^State) -> c.int {
	ui_check_budget(L)
	vm := ui_load_only(L, "deck.ui.theme")
	if len(vm.themes) >= UI_MAX_THEMES do return ui_raise(L, "deck.ui.theme: too many (over %d)", UI_MAX_THEMES)
	id := ui_arg_str(L, 1, "deck.ui.theme")
	if lua_type(L, 2) != LUA_TTABLE do return ui_raise(L, "deck.ui.theme: want (id, {appearance = {dark = tokens, light = tokens}})")
	context = runtime.default_context()
	lua_pushvalue(L, 1)
	ui_rawset_str(L, 2, "id")
	lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_MODS)
	lua_push_odin_string(L, fmt.tprintf("theme:%s", id))
	lua_pushvalue(L, 2)
	lua_rawset(L, -3)
	lua_pop(L, 1)
	context.allocator = vm.allocator
	append(&vm.themes, UI_Named{strings.clone(id), strings.clone(vm.provider), strings.clone(vm.file)})
	return 0
}

// deck.ui.command(id, {title, action?})
@(private = "file")
ui_command_cb :: proc "c" (L: ^State) -> c.int {
	ui_check_budget(L)
	vm := ui_load_only(L, "deck.ui.command")
	if len(vm.commands) >= UI_MAX_COMMANDS do return ui_raise(L, "deck.ui.command: too many (over %d)", UI_MAX_COMMANDS)
	id := ui_arg_str(L, 1, "deck.ui.command")
	title, action: string
	if lua_type(L, 2) == LUA_TTABLE {
		if ui_field(L, 2, "title") == LUA_TSTRING do title, _ = lua_to_odin_string(L, -1)
		lua_pop(L, 1)
		if ui_field(L, 2, "action") == LUA_TSTRING do action, _ = lua_to_odin_string(L, -1)
		lua_pop(L, 1)
	}
	if title == "" do title = id
	if action == "" do action = id
	context = runtime.default_context()
	context.allocator = vm.allocator
	append(&vm.commands, UI_Command{strings.clone(id), strings.clone(title), strings.clone(action), strings.clone(vm.provider)})
	return 0
}

@(private = "file")
ui_keybinding_cb :: proc "c" (L: ^State) -> c.int {
	ui_check_budget(L)
	vm := ui_load_only(L, "deck.ui.keybinding")
	if len(vm.keybindings) >= UI_MAX_KEYBINDINGS do return ui_raise(L, "deck.ui.keybinding: too many (over %d)", UI_MAX_KEYBINDINGS)
	chord := ui_arg_str(L, 1, "deck.ui.keybinding")
	action := ui_arg_str(L, 2, "deck.ui.keybinding")
	context = runtime.default_context()
	context.allocator = vm.allocator
	append(&vm.keybindings, UI_Keybinding{strings.clone(chord), strings.clone(action), strings.clone(vm.provider)})
	return 0
}

// deck.ui.inspect(node_key | component_id) -> {id, component, provider, source, bounds, focus,
// overflow, generation, diag} or nil. Read-only, but not in select/render (they stay pure).
// deck.ui.inspect() (no argument; the bundled VM only) -> the authoring snapshot {components,
// conflicts, diagnostics, broken, themes, active_theme, safe_mode}: in select (the host records
// it as a dependency, like a deck.view selector) or an intent, never in render.
@(private = "file")
ui_inspect_cb :: proc "c" (L: ^State) -> c.int {
	ui_check_budget(L)
	vm := ui_vm_of(L)
	if lua_type(L, 1) == LUA_TNONE || lua_type(L, 1) == LUA_TNIL {
		if !vm.cfg.trusted do return ui_raise(L, "deck.ui.inspect(): the snapshot is for bundled components only")
		if vm.phase == .Render || vm.phase == .Load do return ui_raise(L, "deck.ui.inspect(): not in %s (read it in select)", UI_PHASE_NAMES[vm.phase])
		if vm.cfg.query_fn == nil {
			lua_pushnil(L)
			return 1
		}
		context = runtime.default_context()
		if !ui_push_json(L, vm.cfg.query_fn(vm.cfg.ud, "snapshot", "")) do lua_pushnil(L)
		return 1
	}
	if vm.phase == .Select || vm.phase == .Render do return ui_raise(L, "deck.ui.inspect: not in %s (it must stay pure)", UI_PHASE_NAMES[vm.phase])
	q := ui_arg_str(L, 1, "deck.ui.inspect")
	if vm.cfg.query_fn == nil {
		lua_pushnil(L)
		return 1
	}
	context = runtime.default_context()
	text := vm.cfg.query_fn(vm.cfg.ud, "inspect", q)
	if !ui_push_json(L, text) do lua_pushnil(L)
	return 1
}

// deck.ui.restore(component_id): drop its override or replacement (an intent's side effect).
@(private = "file")
ui_restore_cb :: proc "c" (L: ^State) -> c.int {
	ui_check_budget(L)
	vm := ui_vm_of(L)
	ui_effects_refused(L, "deck.ui.restore")
	id := ui_arg_str(L, 1, "deck.ui.restore")
	context = runtime.default_context()
	if vm.cfg.query_fn != nil do vm.cfg.query_fn(vm.cfg.ud, "restore", id)
	return 0
}

// deck.ui.choose(component_id, provider_id): the user's pick among competing replacements (an
// intent's side effect, the bundled VM only); "" clears the pin, "deckhand" restores the default.
@(private = "file")
ui_choose_cb :: proc "c" (L: ^State) -> c.int {
	ui_check_budget(L)
	vm := ui_vm_of(L)
	ui_effects_refused(L, "deck.ui.choose")
	if !vm.cfg.trusted do return ui_raise(L, "deck.ui.choose: only the user (a bundled component) picks a winner")
	id := ui_arg_str(L, 1, "deck.ui.choose")
	provider, ok := lua_to_odin_string(L, 2)
	if !ok || len(provider) > 256 do return ui_raise(L, "deck.ui.choose: argument 2 must be a provider id string")
	context = runtime.default_context()
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"component":`)
	write_json_string(&b, id)
	strings.write_string(&b, `,"provider":`)
	write_json_string(&b, provider)
	strings.write_byte(&b, '}')
	if vm.cfg.query_fn != nil do vm.cfg.query_fn(vm.cfg.ud, "choose", strings.to_string(b))
	return 0
}

// deck.actions.list() -> {{id, title, action}} (the package's deck.ui.command registrations)
@(private = "file")
ui_actions_list_cb :: proc "c" (L: ^State) -> c.int {
	ui_check_budget(L)
	vm := ui_vm_of(L)
	lua_createtable(L, c.int(len(vm.commands)), 0)
	for cmd, i in vm.commands {
		lua_createtable(L, 0, 3)
		lua_push_odin_string(L, cmd.id)
		ui_rawset_str(L, -2, "id")
		lua_push_odin_string(L, cmd.title)
		ui_rawset_str(L, -2, "title")
		lua_push_odin_string(L, cmd.action)
		ui_rawset_str(L, -2, "action")
		lua_rawseti(L, -2, i64(i + 1))
	}
	return 1
}

@(private = "file")
ui_actions_applicable_cb :: proc "c" (L: ^State) -> c.int {
	ui_check_budget(L)
	s, ok := lua_to_odin_string(L, 1)
	lua_pushboolean(L, ok && len(s) > 0 ? 1 : 0)
	return 1
}

// ---- deck.view (select's argument) ----

// __index of a view proxy: the selector's JSON from the host (which records the access: the
// dependency set), decoded once and cached in upvalue 1.
@(private = "file")
ui_view_index_cb :: proc "c" (L: ^State) -> c.int {
	ui_check_budget(L)
	vm := ui_vm_of(L)
	if lua_type(L, 2) != LUA_TSTRING {
		lua_pushnil(L)
		return 1
	}
	lua_pushvalue(L, 2)
	if lua_rawget(L, lua_upvalueindex(1)) != LUA_TNIL do return 1
	lua_pop(L, 1)
	key, _ := lua_to_odin_string(L, 2)
	if vm.cfg.view_fn == nil {
		lua_pushnil(L)
		return 1
	}
	context = runtime.default_context()
	text, ok := vm.cfg.view_fn(vm.cfg.ud, key)
	if !ok {
		lua_pushnil(L)
		return 1
	}
	cacheable := vm.cfg.trusted && key != "client" && key != "__inspect"
	if cacheable {
		if lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_VIEW_CACHE) == LUA_TTABLE {
			lua_pushvalue(L, 2)
			if lua_rawget(L, -2) != LUA_TNIL {
				lua_remove(L, -2) // drop cache table, keep decoded value
				lua_pushvalue(L, 2)
				lua_pushvalue(L, -2)
				lua_rawset(L, lua_upvalueindex(1))
				return 1
			}
			lua_pop(L, 2) // nil + cache table
		} else {
			lua_pop(L, 1)
		}
	}
	if !ui_push_json(L, text) do return ui_raise(L, "deck.view.%s: the selector's JSON does not decode", key)
	if cacheable {
		if lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_VIEW_CACHE) == LUA_TTABLE {
			lua_pushvalue(L, 2)
			lua_pushvalue(L, -3)
			lua_rawset(L, -3)
		}
		lua_pop(L, 1)
	}
	lua_pushvalue(L, 2)
	lua_pushvalue(L, -2)
	lua_rawset(L, lua_upvalueindex(1))
	return 1
}

// Clears one selector from the VM's decoded-view cache (called by the host when that selector's
// JSON changes or is removed).
ui_vm_invalidate_view :: proc(vm: ^UI_VM, selector: string) {
	if vm == nil || vm.L == nil || vm.oom || !vm.cfg.trusted do return
	L := vm.L
	top := lua_gettop(L)
	defer lua_settop(L, top)
	if lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_VIEW_CACHE) != LUA_TTABLE do return
	lua_push_odin_string(L, selector)
	lua_pushnil(L)
	lua_rawset(L, -3)
}

@(private = "file")
ui_push_json_cb :: proc "c" (L: ^State) -> c.int {
	context = runtime.default_context()
	vp := (^json.Value)(lua_topointer(L, 1))
	if err := json_to_lua(L, vp^, 0); err != "" {
		lua_push_odin_string(L, err)
		return lua_error(L)
	}
	return 1
}

// Pushes text decoded (false: nothing pushed). Host memory is freed before any Lua error.
@(private = "file")
ui_push_json :: proc(L: ^State, text: string) -> bool {
	arena: virtual.Arena
	if virtual.arena_init_growing(&arena) != nil do return false
	v, perr := jg.parse_string(text, .JSON, true, virtual.arena_allocator(&arena))
	if perr != nil {
		virtual.arena_destroy(&arena)
		return false
	}
	lua_pushcfunction(L, ui_push_json_cb)
	lua_pushlightuserdata(L, &v)
	st := lua_pcall(L, 1, 1, 0)
	virtual.arena_destroy(&arena)
	if st != LUA_OK {
		lua_pop(L, 1)
		return false
	}
	return true
}

// What may go wrong with a pattern call in an untrusted VM, before it runs ("" none): what is the
// function's name, p its pattern, s its subject; plain: find's plain flag.
ui_pattern_refusal :: proc(what, s, p: string, plain: bool) -> string {
	SPECIALS :: "^$*+?.([%-"
	if plain || !strings.contains_any(p, SPECIALS) {
		if len(s) > UI_PLAIN_SUBJECT_MAX do return fmt.tprintf("string.%s: subject over %d bytes: too long for a plain pattern search in a UI module", what, UI_PLAIN_SUBJECT_MAX)
		if plain do return ""
	} else if len(s) > UI_PATTERN_SUBJECT_MAX {
		return fmt.tprintf("string.%s: subject over %d bytes: too long for a pattern in a UI module", what, UI_PATTERN_SUBJECT_MAX)
	}
	if len(p) > UI_PATTERN_MAX do return fmt.tprintf("string.%s: pattern over %d bytes: too long for a UI module", what, UI_PATTERN_MAX)
	n := f64(len(s) + 1)
	// gmatch takes "^" as a character; the others anchor on it (one start, not len(s) + 1)
	i := 0
	if what != "gmatch" && len(p) > 0 && p[0] == '^' do i = 1
	cost := i == 1 ? 1 : n
	Item :: struct {
		factor:   f64, // its ways to match when what follows fails
		fails:    bool, // it can fail (so what is before it backtracks)
		optional: bool, // its factor counts only when something after it can fail
		single:   bool, // one character of set, no quantifier
		scan:     bool, // set with * + or -: its factor is the longest run of set
		set:      [256]bool,
	}
	items := make([dynamic]Item, 0, 16, context.temp_allocator)
	quantifiers := 0
	for i < len(p) {
		ch := p[i]
		switch {
		case ch == '(' || ch == ')':
			i += 1
			continue
		case ch == '$' && i == len(p) - 1:
			append(&items, Item{factor = 1, fails = true})
			i += 1
			continue
		case ch == '%' && i + 1 < len(p) && p[i + 1] == 'b':
			append(&items, Item{factor = n, fails = true}) // a scan to its closing character
			i += 4
			continue
		case ch == '%' && i + 1 < len(p) && p[i + 1] >= '0' && p[i + 1] <= '9':
			append(&items, Item{factor = n, fails = true}) // a back reference: a compare as long as it
			i += 2
			continue
		case ch == '%' && i + 1 < len(p) && p[i + 1] == 'f':
			_, next, ok := ui_pattern_class(p, i + 2)
			if !ok do return "" // malformed: the library says so
			append(&items, Item{factor = 1, fails = true})
			i = next
			continue
		}
		class, next, ok := ui_pattern_class(p, i)
		if !ok do return ""
		i = next
		q: u8 = i < len(p) ? p[i] : 0
		if q != '*' && q != '+' && q != '-' && q != '?' {
			append(&items, Item{factor = 1, fails = true, single = true, set = class})
			continue
		}
		i += 1
		quantifiers += 1
		if quantifiers > UI_PATTERN_QUANTIFIERS_MAX {
			return fmt.tprintf("string.%s: pattern too complex for a UI module (over %d of * + - ?)", what, UI_PATTERN_QUANTIFIERS_MAX)
		}
		if q == '?' {
			append(&items, Item{factor = 2, fails = false, optional = true})
			continue
		}
		append(&items, Item{factor = f64(ui_pattern_longest_run(s, class) + 1), fails = q == '+', optional = true, scan = true, set = class})
	}
	// A scan followed by one character c, with nothing after c that can fail ("(.-)\n", "<(.-)>",
	// "(.-)=(.*)"): an attempt ends at the first c it can reach (a match: the search, or this
	// match, is over), so it fails, and is tried again, only over a run without c: its factor is
	// the longest run of its set without c. What is before it multiplies as before.
	fails_after, fails_after_next := false, false // can items k+1.. fail; can items k+2..
	#reverse for it, k in items {
		factor := it.factor
		if it.scan && k + 1 < len(items) && items[k + 1].single && !fails_after_next {
			without: [256]bool
			for b in 0 ..< 256 do without[b] = it.set[b] && !items[k + 1].set[b]
			factor = f64(ui_pattern_longest_run(s, without) + 1)
		}
		if !it.optional || fails_after do cost *= factor
		if cost > UI_PATTERN_COST_MAX {
			return fmt.tprintf("string.%s: pattern too complex for a UI module (on this subject it could backtrack for too long)", what)
		}
		fails_after_next = fails_after
		fails_after ||= it.fails
	}
	return ""
}

// The longest run of s's bytes in set.
@(private = "file")
ui_pattern_longest_run :: proc(s: string, set: [256]bool) -> int {
	run, longest := 0, 0
	for b in transmute([]u8)s {
		run = set[b] ? run + 1 : 0
		longest = max(longest, run)
	}
	return longest
}

// The bytes a pattern's single-character item at p[i:] matches (lstrlib's singlematch, its C
// locale classes), and where the item ends. ok false: malformed (the library raises on it).
@(private = "file")
ui_pattern_class :: proc(p: string, i: int) -> (set: [256]bool, next: int, ok: bool) {
	class_has :: proc(b, cl: u8) -> bool {
		lower := cl | 0x20
		res: bool
		switch lower {
		case 'a': res = (b | 0x20) >= 'a' && (b | 0x20) <= 'z'
		case 'c': res = b < 32 || b == 127
		case 'd': res = b >= '0' && b <= '9'
		case 'g': res = b > 32 && b < 127
		case 'l': res = b >= 'a' && b <= 'z'
		case 'p': res = b > 32 && b < 127 && !(b >= '0' && b <= '9') && !((b | 0x20) >= 'a' && (b | 0x20) <= 'z')
		case 's': res = b == ' ' || (b >= 9 && b <= 13)
		case 'u': res = b >= 'A' && b <= 'Z'
		case 'w': res = (b >= '0' && b <= '9') || ((b | 0x20) >= 'a' && (b | 0x20) <= 'z')
		case 'x': res = (b >= '0' && b <= '9') || ((b | 0x20) >= 'a' && (b | 0x20) <= 'f')
		case 'z': res = b == 0
		case: return b == cl
		}
		return cl >= 'a' && cl <= 'z' ? res : !res
	}
	if i >= len(p) do return {}, i, false
	switch p[i] {
	case '.':
		for &x in set do x = true
		return set, i + 1, true
	case '%':
		if i + 1 >= len(p) do return {}, i, false
		for b in 0 ..< 256 do set[b] = class_has(u8(b), p[i + 1])
		return set, i + 2, true
	case '[':
		j := i + 1
		neg := j < len(p) && p[j] == '^'
		if neg do j += 1
		first := true
		for {
			if j >= len(p) do return {}, i, false
			if p[j] == ']' && !first do break
			first = false
			if p[j] == '%' {
				if j + 1 >= len(p) do return {}, i, false
				for b in 0 ..< 256 do set[b] ||= class_has(u8(b), p[j + 1])
				j += 2
			} else if j + 2 < len(p) && p[j + 1] == '-' && p[j + 2] != ']' {
				for b in int(p[j]) ..= int(p[j + 2]) do set[b] = true
				j += 3
			} else {
				set[p[j]] = true
				j += 1
			}
		}
		if neg do for &x in set do x = !x
		return set, j + 1, true
	}
	set[p[i]] = true
	return set, i + 1, true
}

// string.find/match/gmatch/gsub's check in an untrusted VM (UI_PATTERN_GUARD wraps them):
// (name, s, p, a3, a4) as the call has them; raises when ui_pattern_refusal says no. Arguments of
// the wrong type are left to the library's own errors.
@(private = "file")
ui_pattern_check_cb :: proc "c" (L: ^State) -> c.int {
	context = runtime.default_context()
	for k in c.int(2) ..= 3 {
		if t := lua_type(L, k); t != LUA_TSTRING && t != LUA_TNUMBER do return 0
	}
	what, _ := lua_to_odin_string(L, 1)
	n: c.size_t
	sp := lua_tolstring(L, 2, &n)
	s := string(sp[:n])
	pp := lua_tolstring(L, 3, &n)
	p := string(pp[:n])
	plain := what == "find" && lua_toboolean(L, 5) != 0
	if why := ui_pattern_refusal(what, s, p, plain); why != "" do return ui_raise(L, "%s", why)
	return 0
}

// The real string table's pattern functions (also what ("…"):find reaches) checked first; run
// once at setup, its originals then reachable only from these closures.
UI_PATTERN_GUARD :: `local string, check = ...
for _, name in ipairs({"find", "match", "gmatch", "gsub"}) do
	local f = string[name]
	string[name] = function(s, p, ...)
		check(name, s, p, ...)
		return f(s, p, ...)
	end
end`

@(private = "file")
ui_setup_cb :: proc "c" (L: ^State) -> c.int {
	context = runtime.default_context()
	open_safe_libs(L)
	if vm := ui_vm_of(L); vm != nil && !vm.cfg.trusted {
		g := UI_PATTERN_GUARD
		if luaL_loadbufferx(L, raw_data(g), c.size_t(len(g)), "=ui_pattern_guard", "t") != LUA_OK do return lua_error(L)
		lua_getglobal(L, "string")
		lua_pushcfunction(L, ui_pattern_check_cb)
		if lua_pcall(L, 2, 0, 0) != LUA_OK do return lua_error(L)
	}
	lua_createtable(L, 0, 16)
	lua_setfield(L, LUA_REGISTRYINDEX, UI_REG_MODS)
	lua_createtable(L, 0, 16)
	lua_setfield(L, LUA_REGISTRYINDEX, UI_REG_STATE)
	lua_createtable(L, 0, 16)
	lua_setfield(L, LUA_REGISTRYINDEX, UI_REG_VIEW_CACHE)
	// Weak-keyed closure -> monotonic u64 id table for ABA-free props/upvalue hashing.
	lua_createtable(L, 0, 16)
	lua_createtable(L, 0, 1)
	lua_pushstring(L, "k")
	lua_setfield(L, -2, "__mode")
	lua_setmetatable(L, -2)
	lua_setfield(L, LUA_REGISTRYINDEX, UI_REG_FN_ID)
	pre := UI_PRELUDE
	if luaL_loadbufferx(L, raw_data(pre), c.size_t(len(pre)), "@ui_prelude", "t") != LUA_OK do return lua_error(L)
	lua_pcall(L, 0, 1, 0)
	lua_setfield(L, LUA_REGISTRYINDEX, UI_REG_HELPERS)

	// ui
	lua_createtable(L, 0, 40)
	ui_backing := lua_gettop(L)
	for k in UI_NODE_CTORS {
		name := uiir.NODE_KIND_NAMES[k]
		lua_push_odin_string(L, name)
		lua_pushcclosure(L, ui_ctor_cb, 1)
		lua_setfield(L, ui_backing, strings.clone_to_cstring(name, context.temp_allocator))
	}
	lua_pushcfunction(L, ui_slot_cb)
	lua_setfield(L, ui_backing, "slot")
	lua_pushcfunction(L, ui_use_cb)
	lua_setfield(L, ui_backing, "use")
	lua_pushcfunction(L, ui_component_cb)
	lua_setfield(L, ui_backing, "component")
	lua_pushstring(L, "intent")
	lua_pushcclosure(L, ui_action_cb, 1)
	lua_setfield(L, ui_backing, "intent")
	lua_pushinteger(L, uiir.API_REVISION)
	lua_setfield(L, ui_backing, "api")
	lua_createtable(L, 0, 0) // ui.tokens: filled by ui_vm_set_tokens
	lua_setfield(L, ui_backing, "tokens")
	lua_pushvalue(L, ui_backing)
	lua_setfield(L, LUA_REGISTRYINDEX, UI_REG_BACKING)

	// deck
	lua_createtable(L, 0, 8)
	deck := lua_gettop(L)
	lua_pushcfunction(L, deck_log_cb)
	lua_setfield(L, deck, "log")
	lua_pushstring(L, "core")
	lua_pushcclosure(L, ui_action_cb, 1)
	lua_setfield(L, deck, "act")
	lua_pushstring(L, "deck.exec")
	lua_pushcclosure(L, ui_effect_cb, 1)
	lua_setfield(L, deck, "exec")

	lua_createtable(L, 0, 3) // deck.actions
	lua_pushstring(L, "deck.actions.dispatch")
	lua_pushcclosure(L, ui_effect_cb, 1)
	lua_setfield(L, -2, "dispatch")
	lua_pushcfunction(L, ui_actions_list_cb)
	lua_setfield(L, -2, "list")
	lua_pushcfunction(L, ui_actions_applicable_cb)
	lua_setfield(L, -2, "applicable")
	ui_proxy(L)
	lua_setfield(L, deck, "actions")

	lua_createtable(L, 0, 1) // deck.timer
	lua_pushcfunction(L, ui_timer_cb)
	lua_setfield(L, -2, "after")
	ui_proxy(L)
	lua_setfield(L, deck, "timer")

	lua_createtable(L, 0, 10) // deck.ui
	lua_pushinteger(L, uiir.API_REVISION)
	lua_setfield(L, -2, "api")
	deck_ui_cbs := [len(UI_DECK_UI_NAMES)]CFunction{ui_extend_cb, ui_replace_cb, ui_layout_cb, ui_theme_cb, ui_command_cb, ui_keybinding_cb, ui_inspect_cb, ui_restore_cb, ui_choose_cb}
	for name, i in UI_DECK_UI_NAMES {
		lua_pushcfunction(L, deck_ui_cbs[i])
		lua_setfield(L, -2, strings.clone_to_cstring(name, context.temp_allocator))
	}
	ui_proxy(L)
	lua_setfield(L, deck, "ui")

	// What a module sees (ui_vm_load gives each its own _ENV reading through this): the safe
	// base functions, the standard libraries, ui and deck. Everything shared is frozen: a
	// userdata proxy (no rawset reaches it, its metatable is protected), so no module can
	// change what another module (or a bundled component) calls. The real globals (the
	// prelude's) are never reachable from a module; neither is `load` (it would run a chunk there).
	lua_createtable(L, 0, 32)
	base := lua_gettop(L)
	for name in ([]cstring{
		"assert", "error", "ipairs", "next", "pairs", "pcall", "print", "rawequal", "rawget", "rawlen", "rawset",
		"select", "setmetatable", "getmetatable", "tonumber", "tostring", "type", "xpcall", "_VERSION",
	}) {
		lua_getglobal(L, name)
		lua_setfield(L, base, name)
	}
	for name in ([]cstring{"string", "table", "math", "utf8", "coroutine"}) {
		lua_getglobal(L, name)
		ui_proxy(L)
		lua_setfield(L, base, name)
	}
	lua_pushvalue(L, ui_backing)
	ui_proxy(L)
	lua_setfield(L, base, "ui")
	lua_pushvalue(L, deck)
	ui_proxy(L)
	lua_setfield(L, base, "deck")
	lua_pushvalue(L, base)
	lua_setfield(L, LUA_REGISTRYINDEX, UI_REG_BASE)
	lua_createtable(L, 0, 2)
	lua_pushvalue(L, base)
	lua_setfield(L, -2, "__index")
	lua_pushboolean(L, 0)
	lua_setfield(L, -2, "__metatable")
	lua_setfield(L, LUA_REGISTRYINDEX, UI_REG_ENV_MT)
	// ("").rep reads the real string table: getmetatable("") must not hand it out
	lua_pushstring(L, "")
	if lua_getmetatable(L, -1) != 0 {
		lua_pushboolean(L, 0)
		lua_setfield(L, -2, "__metatable")
	}
	lua_settop(L, 0)
	return 0
}

// Replaces the table on the top with a read-only proxy of it: a userdata (rawset refuses it)
// whose protected metatable reads through to the table and refuses writes.
@(private = "file")
ui_proxy :: proc "contextless" (L: ^State) {
	t := lua_absindex(L, -1)
	lua_newuserdatauv(L, 0, 0)
	lua_createtable(L, 0, 3)
	lua_pushvalue(L, t)
	lua_setfield(L, -2, "__index")
	lua_pushcfunction(L, ui_readonly_newindex)
	lua_setfield(L, -2, "__newindex")
	lua_pushboolean(L, 0)
	lua_setfield(L, -2, "__metatable")
	lua_setmetatable(L, -2)
	lua_remove(L, t)
}

@(private = "file")
ui_readonly_newindex :: proc "c" (L: ^State) -> c.int {
	lua_pushstring(L, "read-only: ui, deck and the standard libraries cannot be changed")
	return lua_error(L)
}

// ---- lifecycle ----

ui_vm_create :: proc(cfg: UI_Config, allocator := context.allocator) -> (vm: ^UI_VM, err: string) {
	vm = new(UI_VM, allocator)
	vm.allocator = allocator
	vm.cfg = cfg
	if vm.cfg.max_mem_bytes <= 0 {
		vm.cfg.max_mem_bytes = UI_DEFAULT_MAX_MEM
		if cfg.trusted do vm.sb.grow_limit = UI_BUNDLED_MAX_MEM
	}
	if vm.cfg.max_instructions <= 0 do vm.cfg.max_instructions = UI_DEFAULT_MAX_INSTRUCTIONS
	if vm.cfg.deadline <= 0 do vm.cfg.deadline = UI_DEFAULT_DEADLINE
	vm.sb.cfg = Config {
		max_mem_bytes    = vm.cfg.max_mem_bytes,
		max_instructions = vm.cfg.max_instructions,
		deadline         = vm.cfg.deadline,
		log_fn           = cfg.log_fn,
		log_ud           = cfg.ud,
	}
	vm.sb.started = time.tick_now()
	vm.extends = make([dynamic]UI_Extend, allocator)
	vm.replaces = make([dynamic]UI_Replace, allocator)
	vm.commands = make([dynamic]UI_Command, allocator)
	vm.keybindings = make([dynamic]UI_Keybinding, allocator)
	vm.layouts = make([dynamic]UI_Named, allocator)
	vm.themes = make([dynamic]UI_Named, allocator)
	vm.L = lua_newstate(lua_alloc_cb, &vm.sb)
	ui_vm_live += 1
	if vm.L == nil {
		ui_vm_destroy(vm)
		return nil, strings.clone("failed to create Lua state", allocator)
	}
	lua_pushcfunction(vm.L, ui_setup_cb)
	if st := lua_pcall(vm.L, 0, 0, 0); st != LUA_OK || vm.sb.mem_exceeded {
		msg := "failed to initialize the UI sandbox"
		if s, ok := lua_to_odin_string(vm.L, -1); ok && len(s) > 0 do msg = s
		err = strings.clone(msg, allocator)
		ui_vm_destroy(vm)
		return nil, err
	}
	return vm, ""
}

ui_vm_destroy :: proc(vm: ^UI_VM) {
	if vm == nil do return
	if vm.L != nil do lua_close(vm.L)
	context.allocator = vm.allocator
	for e in vm.extends {delete(e.slot); delete(e.component); delete(e.provider); delete(e.file)}
	for r in vm.replaces {delete(r.target); delete(r.by); delete(r.provider); delete(r.file)}
	for m in vm.commands {delete(m.id); delete(m.title); delete(m.action); delete(m.provider)}
	for k in vm.keybindings {delete(k.chord); delete(k.action); delete(k.provider)}
	for n in vm.layouts {delete(n.name); delete(n.provider); delete(n.file)}
	for n in vm.themes {delete(n.name); delete(n.provider); delete(n.file)}
	delete(vm.extends)
	delete(vm.replaces)
	delete(vm.commands)
	delete(vm.keybindings)
	delete(vm.layouts)
	delete(vm.themes)
	free(vm)
	ui_vm_live -= 1
}

@(private = "file")
ui_budget_start :: proc(vm: ^UI_VM, phase: UI_Phase) {
	vm.phase = phase
	vm.sb.instructions = 0
	vm.sb.budget_exceeded = false
	vm.sb.budget_reason = ""
	vm.sb.mem_exceeded = false
	vm.sb.started = time.tick_now()
	lua_sethook(vm.L, hook_cb, LUA_MASKCOUNT, HOOK_STEP)
}

// The error of a failed lua_pcall (temp allocator), from the top of the stack.
@(private = "file")
ui_call_error :: proc(vm: ^UI_VM, st: c.int) -> string {
	if vm.sb.budget_exceeded do return vm.sb.budget_reason != "" ? vm.sb.budget_reason : "instruction budget exceeded"
	if st == LUA_ERRMEM || vm.sb.mem_exceeded do return "memory limit exceeded"
	if s, ok := lua_to_odin_string(vm.L, -1); ok && len(s) > 0 do return strings.clone(s, context.temp_allocator)
	return "Lua error"
}

// A call failed: Lua raised, a budget ran out, or it hit the memory cap (even one a pcall in
// the module swallowed: the VM is then at its cap, so it is not used again).
@(private = "file")
ui_failed :: proc(vm: ^UI_VM, st: c.int) -> bool {
	if vm.sb.mem_exceeded || st == LUA_ERRMEM do vm.oom = true
	return st != LUA_OK || vm.sb.budget_exceeded || vm.oom
}

UI_OOM :: "memory limit exceeded (this VM is not used again)"

// Loads module (a text chunk named "@<file>", so errors say file:line) in .Load and keeps what
// it returns. err: "" or the reason (allocator's).
ui_vm_load :: proc(vm: ^UI_VM, module, source, provider, file: string, allocator := context.allocator) -> (err: string) {
	L := vm.L
	top := lua_gettop(L)
	defer {lua_settop(L, top); vm.phase = .Idle; vm.provider, vm.file = "", ""}
	if len(source) > 0 && source[0] == 0x1b do return strings.clone("binary bytecode chunks are not allowed in sandbox", allocator)
	if len(source) > UI_MAX_MODULE_BYTES do return fmt.aprintf("%s: over %d bytes", file, UI_MAX_MODULE_BYTES, allocator = allocator)
	if vm.oom do return strings.clone(UI_OOM, allocator)
	vm.provider, vm.file = provider, file
	cname := strings.clone_to_cstring(fmt.tprintf("@%s", file), context.temp_allocator)
	ui_budget_start(vm, .Load)
	if st := luaL_loadbufferx(L, len(source) > 0 ? raw_data(source) : nil, c.size_t(len(source)), cname, "t"); st != LUA_OK {
		return strings.clone(ui_call_error(vm, st), allocator)
	}
	// its own _ENV: globals it sets are its own (_G is that table); reads go through the frozen base
	lua_createtable(L, 0, 4)
	lua_pushvalue(L, -1)
	lua_setfield(L, -2, "_G")
	lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_ENV_MT)
	lua_setmetatable(L, -2)
	if lua_setupvalue(L, -2, 1) == nil do lua_pop(L, 1)
	if st := lua_pcall(L, 0, 1, 0); ui_failed(vm, st) {
		return strings.clone(ui_call_error(vm, st), allocator)
	}
	if lua_type(L, -1) == LUA_TNIL do return fmt.aprintf("%s: a ui module must return a value (ui.component{{...}} or a theme)", file, allocator = allocator)
	lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_MODS)
	lua_push_odin_string(L, module)
	lua_pushvalue(L, -3)
	lua_rawset(L, -3)
	return ""
}

// Pushes registry mods[module]; returns its type.
@(private = "file")
ui_push_module :: proc(L: ^State, module: string) -> c.int {
	lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_MODS)
	lua_push_odin_string(L, module)
	t := lua_rawget(L, -2)
	lua_remove(L, -2)
	return t
}

ui_vm_module_kind :: proc(vm: ^UI_VM, module: string) -> UI_Module_Kind {
	L := vm.L
	top := lua_gettop(L)
	defer lua_settop(L, top)
	lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_MODS)
	lua_push_odin_string(L, module)
	switch lua_rawget(L, -2) {
	case LUA_TNIL, LUA_TNONE:
		return .None
	case LUA_TTABLE:
		if ui_field(L, -1, "t") == LUA_TSTRING {
			if s, _ := lua_to_odin_string(L, -1); s == "component" do return .Component
		}
		lua_pop(L, 1)
		if ui_field(L, -1, "appearance") == LUA_TTABLE do return .Theme
	}
	return .Value
}

ui_vm_component_info :: proc(vm: ^UI_VM, module: string, allocator := context.allocator) -> (info: UI_Component_Info, ok: bool) {
	L := vm.L
	top := lua_gettop(L)
	defer lua_settop(L, top)
	lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_MODS)
	lua_push_odin_string(L, module)
	if lua_rawget(L, -2) != LUA_TTABLE do return {}, false
	spec := lua_gettop(L)
	if ui_field(L, spec, "id") == LUA_TSTRING {s, _ := lua_to_odin_string(L, -1); info.id = strings.clone(s, allocator)}
	lua_pop(L, 1)
	if ui_field(L, spec, "slot") == LUA_TSTRING {s, _ := lua_to_odin_string(L, -1); info.slot = strings.clone(s, allocator)}
	lua_pop(L, 1)
	if ui_field(L, spec, "order") == LUA_TNUMBER do info.order = lua_tointegerx(L, -1, nil)
	lua_pop(L, 1)
	info.has_select = ui_field(L, spec, "select") == LUA_TFUNCTION
	lua_pop(L, 1)
	info.has_render = ui_field(L, spec, "render") == LUA_TFUNCTION
	lua_pop(L, 1)
	info.has_compact = ui_field(L, spec, "compact") == LUA_TFUNCTION
	lua_pop(L, 1)
	info.has_state = ui_field(L, spec, "state") == LUA_TTABLE
	lua_pop(L, 1)
	return info, true
}

// A module's field (a table's, read raw): an integer / a string (allocator's).
ui_vm_module_int :: proc(vm: ^UI_VM, module, field: string) -> (v: i64, ok: bool) {
	L := vm.L
	top := lua_gettop(L)
	defer lua_settop(L, top)
	if ui_push_module(L, module) != LUA_TTABLE do return 0, false
	lua_push_odin_string(L, field)
	if lua_rawget(L, -2) != LUA_TNUMBER || lua_isinteger(L, -1) == 0 do return 0, false
	return lua_tointegerx(L, -1, nil), true
}

ui_vm_module_str :: proc(vm: ^UI_VM, module, field: string, allocator := context.allocator) -> (v: string, ok: bool) {
	L := vm.L
	top := lua_gettop(L)
	defer lua_settop(L, top)
	if ui_push_module(L, module) != LUA_TTABLE do return "", false
	lua_push_odin_string(L, field)
	if lua_rawget(L, -2) != LUA_TSTRING do return "", false
	s, _ := lua_to_odin_string(L, -1)
	return strings.clone(s, allocator), true
}

// A module's field that is an array of strings (api.lua's lists), allocator's.
ui_vm_module_strings :: proc(vm: ^UI_VM, module, field: string, allocator := context.allocator) -> (out: []string, ok: bool) {
	L := vm.L
	top := lua_gettop(L)
	defer lua_settop(L, top)
	if ui_push_module(L, module) != LUA_TTABLE do return nil, false
	lua_push_odin_string(L, field)
	if lua_rawget(L, -2) != LUA_TTABLE do return nil, false
	n := int(lua_rawlen(L, -1))
	out = make([]string, n, allocator)
	for i in 0 ..< n {
		lua_rawgeti(L, -1, i64(i + 1))
		s, _ := lua_to_odin_string(L, -1)
		out[i] = strings.clone(s, allocator)
		lua_pop(L, 1)
	}
	return out, true
}

// The names of the functions a module finds on one of the API tables ("ui", "deck", "deck.ui",
// "deck.actions", "deck.timer"): every key of the table behind the read-only proxy whose value is
// a function, sorted (allocator's). What is really registered, for api_contract_test.
ui_vm_api_functions :: proc(vm: ^UI_VM, table: string, allocator := context.allocator) -> (out: []string, ok: bool) {
	L := vm.L
	top := lua_gettop(L)
	defer lua_settop(L, top)
	// the proxy on the top -> the table behind it (its metatable's __index)
	backing :: proc(L: ^State) -> bool {
		if lua_type(L, -1) != LUA_TUSERDATA || lua_getmetatable(L, -1) == 0 do return false
		lua_pushstring(L, "__index")
		return lua_rawget(L, -2) == LUA_TTABLE
	}
	lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_BASE)
	parts := strings.split(table, ".", context.temp_allocator)
	for p in parts {
		lua_push_odin_string(L, p)
		lua_rawget(L, -2)
		if !backing(L) do return nil, false
	}
	t := lua_gettop(L)
	names := make([dynamic]string, allocator)
	lua_pushnil(L)
	for lua_next(L, t) != 0 {
		if lua_type(L, -2) == LUA_TSTRING && lua_type(L, -1) == LUA_TFUNCTION {
			s, _ := lua_to_odin_string(L, -2)
			append(&names, strings.clone(s, allocator))
		}
		lua_pop(L, 1)
	}
	slice.sort(names[:])
	return names[:], true
}

ui_vm_component_info_free :: proc(info: ^UI_Component_Info, allocator := context.allocator) {
	delete(info.id, allocator)
	delete(info.slot, allocator)
	info^ = {}
}

// Only the bundled kit, before any components load. Export functions, never mutable data.
ui_vm_install_kit :: proc(vm: ^UI_VM, module: string, required: []string) -> bool {
	L := vm.L
	top := lua_gettop(L)
	defer lua_settop(L, top)
	lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_BACKING)
	if ui_push_module(L, module) != LUA_TTABLE || len(required) == 0 do return false
	lua_createtable(L, 0, c.int(len(required)))
	for name in required {
		lua_push_odin_string(L, name)
		lua_pushvalue(L, -1)
		if lua_rawget(L, -4) != LUA_TFUNCTION do return false
		lua_rawset(L, -3)
	}
	lua_remove(L, -2)
	ui_proxy(L)
	lua_setfield(L, -2, "kit")
	return true
}

// ui.tokens = {name = name, …}: the names a component may use (values stay in the host).
ui_vm_set_tokens :: proc(vm: ^UI_VM, tokens: [][2]string) {
	L := vm.L
	top := lua_gettop(L)
	defer lua_settop(L, top)
	lua_createtable(L, 0, c.int(len(tokens)))
	for t in tokens {
		lua_push_odin_string(L, t[0])
		lua_push_odin_string(L, t[0])
		lua_rawset(L, -3)
	}
	ui_proxy(L)
	lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_BACKING)
	lua_pushstring(L, "tokens")
	lua_pushvalue(L, -3)
	lua_rawset(L, -3)
}

// A theme module's tokens in one appearance ("dark" | "light"), flattened ("term.ansi.1") and
// sorted (allocator's; free with ui_vm_tokens_free).
ui_vm_theme_tokens :: proc(vm: ^UI_VM, module, appearance: string, allocator := context.allocator) -> (tokens: [][2]string, err: string) {
	if vm.oom do return nil, strings.clone(UI_OOM, allocator)
	L := vm.L
	top := lua_gettop(L)
	defer {lua_settop(L, top); vm.phase = .Idle}
	lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_HELPERS)
	lua_getfield(L, -1, "flatten")
	lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_MODS)
	lua_push_odin_string(L, module)
	lua_rawget(L, -2)
	lua_remove(L, -2)
	lua_push_odin_string(L, appearance)
	ui_budget_start(vm, .Select)
	if st := lua_pcall(L, 2, 1, 0); ui_failed(vm, st) do return nil, strings.clone(ui_call_error(vm, st), allocator)
	n := int(lua_rawlen(L, -1))
	tokens = make([][2]string, n, allocator)
	for i in 0 ..< n {
		lua_rawgeti(L, -1, i64(i + 1))
		lua_rawgeti(L, -1, 1)
		name, _ := lua_to_odin_string(L, -1)
		lua_rawgeti(L, -2, 2)
		value, _ := lua_to_odin_string(L, -1)
		tokens[i] = {strings.clone(name, allocator), strings.clone(value, allocator)}
		lua_pop(L, 3)
	}
	// Lua compares strings with strcoll. Match theme_check and token lookup's
	// byte order even if the native app changes locale between reloads.
	slice.sort_by(tokens, proc(a, b: [2]string) -> bool {return a[0] < b[0]})
	return tokens, ""
}

ui_vm_tokens_free :: proc(tokens: [][2]string, allocator := context.allocator) {
	for t in tokens {delete(t[0], allocator); delete(t[1], allocator)}
	delete(tokens, allocator)
}

// ---- ui.state ----

// Makes the instance's ui.state (state_key) from the component's defaults and, when given, what
// was saved (stored_json, from schema stored_schema); a schema mismatch without a working
// migrate resets to the defaults and returns why (a diagnostic, allocator's).
ui_vm_state_init :: proc(vm: ^UI_VM, module, state_key, stored_json: string, stored_schema: i64, allocator := context.allocator) -> (diag: string) {
	if vm.oom do return strings.clone(UI_OOM, allocator)
	L := vm.L
	top := lua_gettop(L)
	defer {lua_settop(L, top); vm.phase = .Idle}
	lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_HELPERS)
	lua_getfield(L, -1, "state_make")
	if ui_push_module(L, module) != LUA_TTABLE do return strings.clone("no such component module", allocator)
	if stored_json == "" || !ui_push_json(L, stored_json) do lua_pushnil(L)
	lua_pushinteger(L, stored_schema)
	ui_budget_start(vm, .Select)
	if st := lua_pcall(L, 3, 2, 0); ui_failed(vm, st) {
		if vm.oom do return strings.clone(UI_OOM, allocator)
		msg := strings.clone(ui_call_error(vm, st), allocator)
		lua_settop(L, top)
		lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_STATE)
		lua_push_odin_string(L, state_key)
		lua_createtable(L, 0, 0)
		lua_rawset(L, -3)
		return msg
	}
	if s, ok := lua_to_odin_string(L, -1); ok do diag = strings.clone(s, allocator)
	lua_pop(L, 1)
	lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_STATE)
	lua_push_odin_string(L, state_key)
	lua_pushvalue(L, -3)
	lua_rawset(L, -3)
	return
}

// Only a live generation handoff includes state.retain; never put that result in the store.
ui_vm_state_export :: proc(vm: ^UI_VM, module, state_key: string, allocator := context.allocator, reloading := false) -> (text: string, schema: i64, ok: bool) {
	if vm.oom do return "", 0, false
	L := vm.L
	top := lua_gettop(L)
	defer {lua_settop(L, top); vm.phase = .Idle}
	lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_HELPERS)
	lua_getfield(L, -1, "state_pick")
	if ui_push_module(L, module) != LUA_TTABLE do return "", 0, false
	lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_STATE)
	lua_push_odin_string(L, state_key)
	if lua_rawget(L, -2) != LUA_TTABLE do return "", 0, false
	lua_copy(L, -1, -2)
	lua_pop(L, 1)
	lua_pushboolean(L, i32(reloading))
	ui_budget_start(vm, .Select)
	if st := lua_pcall(L, 3, 2, 0); ui_failed(vm, st) do return "", 0, false
	schema = lua_tointegerx(L, -1, nil)
	b := strings.builder_make(allocator)
	seen := make(map[rawptr]bool, 8, context.temp_allocator)
	if e := lua_to_json(L, -2, &b, 1, &seen, MAX_JSON_BYTES, context.temp_allocator); e != "" {
		strings.builder_destroy(&b)
		return "", 0, false
	}
	return strings.to_string(b), schema, true
}

// Runs component.intents[name](st, args) in .Intent (the one phase with side effects).
ui_vm_intent :: proc(vm: ^UI_VM, module, state_key, name, args_json: string, allocator := context.allocator) -> (err: string) {
	if vm.oom do return strings.clone(UI_OOM, allocator)
	L := vm.L
	top := lua_gettop(L)
	defer {lua_settop(L, top); vm.phase = .Idle}
	if ui_push_module(L, module) != LUA_TTABLE do return strings.clone("no such component", allocator)
	if ui_field(L, -1, "intents") != LUA_TTABLE do return fmt.aprintf("the component has no intent %q", name, allocator = allocator)
	lua_push_odin_string(L, name)
	if lua_rawget(L, -2) != LUA_TFUNCTION do return fmt.aprintf("the component has no intent %q", name, allocator = allocator)
	ui_push_state(L, state_key)
	if args_json == "" || !ui_push_json(L, args_json) do lua_createtable(L, 0, 0)
	ui_budget_start(vm, .Intent)
	if st := lua_pcall(L, 2, 0, 0); ui_failed(vm, st) do return strings.clone(ui_call_error(vm, st), allocator)
	return ""
}

@(private = "file")
ui_push_state :: proc(L: ^State, state_key: string) {
	lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_STATE)
	lua_push_odin_string(L, state_key)
	if lua_rawget(L, -2) != LUA_TTABLE {
		lua_pop(L, 1)
		lua_createtable(L, 0, 0)
		lua_push_odin_string(L, state_key)
		lua_pushvalue(L, -2)
		lua_rawset(L, -4)
	}
	lua_copy(L, -1, -2)
	lua_pop(L, 1)
}

// ---- render ----

UI_Walk :: struct {
	b:        uiir.Tree_Builder,
	tokens:   [][2]string,
	file:     string,
	err:      string,
	err_line: u32,
	err_buf:  [320]u8,
	in_reveal: int, // reveal = "hover" nodes around the node walked
}

@(private = "file")
ui_walk_fail :: proc(w: ^UI_Walk, line: u32, format: string, args: ..any) {
	if w.err != "" do return
	w.err = fmt.bprintf(w.err_buf[:], format, ..args)
	w.err_line = line
}

// Unit-level desktop click profile. Never read a clock or retain component names in a release VM.
when ODIN_TEST {
	UI_Render_Sample :: struct {calls: int, select, render, walk: time.Duration}
	@(thread_local)
	ui_render_samples: map[string]UI_Render_Sample
}

// ---- canonical props/state hashing (props-hash memoization) ----

UI_HASH_MAX_DEPTH  :: 32
UI_HASH_MAX_VALUES :: 65536
UI_HASH_MAX_FNS    :: 128

@(private = "file")
UI_HASH_TAG_NIL      :: u64(0x1111_1111_1111_1111)
@(private = "file")
UI_HASH_TAG_BOOL     :: u64(0x2222_2222_2222_2222)
@(private = "file")
UI_HASH_TAG_INT      :: u64(0x3333_3333_3333_3333)
@(private = "file")
UI_HASH_TAG_FLOAT    :: u64(0x4444_4444_4444_4444)
@(private = "file")
UI_HASH_TAG_STRING   :: u64(0x5555_5555_5555_5555)
@(private = "file")
UI_HASH_TAG_TABLE    :: u64(0x6666_6666_6666_6666)
@(private = "file")
UI_HASH_TAG_FN       :: u64(0x7777_7777_7777_7777)
@(private = "file")
UI_HASH_TAG_USERDATA :: u64(0x8888_8888_8888_8888)
@(private = "file")
UI_HASH_TAG_MODULE_ENV :: u64(0x9999_9999_9999_9999)

@(private = "file")
UI_Hash_Env_State :: struct {
	vm:              ^UI_VM,
	env_mt:          rawptr, // LUA_REGISTRYINDEX[UI_REG_ENV_MT]: module _ENV's protected metatable
	fn_id_tbl:       c.int,  // positive stack index of LUA_REGISTRYINDEX[UI_REG_FN_ID]
	module_env:      rawptr, // first module _ENV encountered during upvalue walk (hashed once at root)
	module_env_slot: c.int,  // positive stack index holding module_env (nil until seen)
	active_fns:      [UI_HASH_MAX_FNS]u64,
	active_fn_count: int,
	seen_fns:        [UI_HASH_MAX_FNS]u64,
	fn_count:        int,
	fn_acc1:         u64,
	fn_acc2:         u64,
	seen_tbls:       [128]struct {
		ptr:  rawptr,
		hash: u64,
	},
	tbl_count:       int,
}

@(private = "file")
ui_fn_id_set_cb :: proc "c" (L: ^State) -> c.int {
	// stack: 1 = UI_REG_FN_ID table, 2 = closure, 3 = integer id
	lua_pushvalue(L, 2)
	lua_pushvalue(L, 3)
	lua_rawset(L, 1)
	return 0
}

// Returns a monotonic, never-reused u64 ID for the Lua function at fn_abs using the weak-keyed
// registry table UI_REG_FN_ID so GC + allocator pointer reuse cannot cause ABA collisions.
@(private = "file")
ui_fn_id_get :: proc(L: ^State, fn_abs: c.int, env: ^UI_Hash_Env_State) -> (u64, bool) {
	if env.vm == nil || env.fn_id_tbl == 0 do return 0, false
	if lua_checkstack(L, 5) == 0 do return 0, false
	lua_pushvalue(L, fn_abs)
	if lua_rawget(L, env.fn_id_tbl) == LUA_TNUMBER && lua_isinteger(L, -1) != 0 {
		id := transmute(u64)lua_tointegerx(L, -1, nil)
		lua_pop(L, 1)
		return id, true
	}
	lua_pop(L, 1)
	env.vm.next_fn_id += 1
	id := env.vm.next_fn_id
	lua_pushcfunction(L, ui_fn_id_set_cb)
	lua_pushvalue(L, env.fn_id_tbl)
	lua_pushvalue(L, fn_abs)
	lua_pushinteger(L, transmute(i64)id)
	st := lua_pcall(L, 3, 0, 0)
	if st != LUA_OK do lua_pop(L, 1)
	if ui_failed(env.vm, st) do return 0, false
	return id, true
}

@(private = "file")
ui_hash_splitmix :: proc "contextless" (x: u64) -> u64 {
	z := x + 0x9e3779b97f4a7c15
	z = (z ~ (z >> 30)) * 0xbf58476d1ce4e5b9
	z = (z ~ (z >> 27)) * 0x94d049bb133111eb
	return z ~ (z >> 31)
}

@(private = "file")
ui_hash_mix :: proc "contextless" (a, b: u64) -> u64 {
	return ui_hash_splitmix(a ~ ui_hash_splitmix(b))
}

@(private = "file")
ui_hash_str :: proc "contextless" (s: string) -> u64 {
	b := transmute([]u8)s
	n := len(b)
	h := u64(0xcbf29ce484222325) ~ u64(n)
	i := 0
	#no_bounds_check for i + 8 <= n {
		w := intrinsics.unaligned_load((^u64le)(&b[i]))
		h = (h ~ u64(w)) * 0x100000001b3
		i += 8
	}
	#no_bounds_check for i < n {
		h = (h ~ u64(b[i])) * 0x100000001b3
		i += 1
	}
	return ui_hash_mix(u64(n), h)
}

@(private = "file")
ui_hash_empty_table :: proc "contextless" () -> u64 {
	return ui_hash_mix(UI_HASH_TAG_TABLE, ui_hash_mix(0, ui_hash_mix(0, 0)))
}

@(private = "file")
ui_hash_table :: proc(L: ^State, abs: c.int, depth: int, ancestors: ^[UI_HASH_MAX_DEPTH + 1]rawptr, visits: ^int, env: ^UI_Hash_Env_State = nil) -> (h: u64, ok: bool) {
	if lua_checkstack(L, 4) == 0 do return 0, false
	acc1, acc2, count: u64
	lua_pushnil(L)
	for lua_next(L, abs) != 0 {
		kt := lua_type(L, -2)
		kh: u64
		kok := true
		if kt == LUA_TSTRING {
			ks, _ := lua_to_odin_string(L, -2)
			visits^ += 1
			if visits^ > UI_HASH_MAX_VALUES {
				lua_pop(L, 2)
				return 0, false
			}
			kh = ui_hash_mix(UI_HASH_TAG_STRING, ui_hash_str(ks))
		} else if kt == LUA_TNUMBER && lua_isinteger(L, -2) != 0 {
			visits^ += 1
			if visits^ > UI_HASH_MAX_VALUES {
				lua_pop(L, 2)
				return 0, false
			}
			kh = ui_hash_mix(UI_HASH_TAG_INT, transmute(u64)lua_tointegerx(L, -2, nil))
		} else {
			kh, kok = ui_hash_lua_value(L, -2, depth + 1, ancestors, visits, env)
			if !kok {
				lua_pop(L, 2)
				return 0, false
			}
		}
		vh, vok := ui_hash_lua_value(L, -1, depth + 1, ancestors, visits, env)
		lua_pop(L, 1) // pop value, keep key for next lua_next
		if !vok {
			lua_pop(L, 1) // pop key
			return 0, false
		}
		eh := ui_hash_mix(kh ~ 0x9e3779b97f4a7c15, vh)
		acc1 += eh
		acc2 ~= ui_hash_splitmix(eh ~ 0xbf58476d1ce4e5b9)
		count += 1
	}
	return ui_hash_mix(UI_HASH_TAG_TABLE, ui_hash_mix(count, ui_hash_mix(acc1, acc2))), true
}

// Canonically hashes the Lua value at idx without invoking metamethods (allocation-free for
// env == nil; at most one UI_REG_FN_ID insert per newly seen closure for env != nil).
// Order-independent for table keys (commutative wrapping sum + XOR of mixed entries + count),
// distinguishes nil/bool/int/float/string/table (-0.0 == 0.0, canonical NaN), and returns
// ok = false on cycles, metatables (including the lazy deck.view proxy), functions, userdata,
// threads, excessive nesting, or visit overflow so those always miss cleanly.
// When env != nil (walking the render closure's upvalues), frozen ui_proxy userdata and reachable
// helper closures are traversed, while the module's _ENV table is recorded once (returning
// UI_HASH_TAG_MODULE_ENV without recursing) and hashed at the root by ui_hash_render_inputs.
@(private)
ui_hash_lua_value :: proc(L: ^State, idx: c.int, depth: int, ancestors: ^[UI_HASH_MAX_DEPTH + 1]rawptr, visits: ^int, env: ^UI_Hash_Env_State = nil) -> (h: u64, ok: bool) {
	visits^ += 1
	if visits^ > UI_HASH_MAX_VALUES do return 0, false
	abs := idx > 0 ? idx : lua_absindex(L, idx)
	switch lua_type(L, abs) {
	case LUA_TNIL:
		return ui_hash_splitmix(UI_HASH_TAG_NIL), true
	case LUA_TBOOLEAN:
		return ui_hash_mix(UI_HASH_TAG_BOOL, lua_toboolean(L, abs) != 0 ? 1 : 0), true
	case LUA_TNUMBER:
		if lua_isinteger(L, abs) != 0 {
			v := transmute(u64)lua_tointegerx(L, abs, nil)
			return ui_hash_mix(UI_HASH_TAG_INT, v), true
		}
		f := lua_tonumberx(L, abs, nil)
		bits: u64
		if math.is_nan(f) {
			bits = 0x7ff8_0000_0000_0000
		} else if f == 0 {
			bits = 0
		} else {
			bits = transmute(u64)f
		}
		return ui_hash_mix(UI_HASH_TAG_FLOAT, bits), true
	case LUA_TSTRING:
		s, _ := lua_to_odin_string(L, abs)
		return ui_hash_mix(UI_HASH_TAG_STRING, ui_hash_str(s)), true
	case LUA_TUSERDATA:
		if env == nil do return 0, false
		// In UI_VM, all full userdata are read-only frozen proxies created by ui_proxy.
		return ui_hash_mix(UI_HASH_TAG_USERDATA, u64(uintptr(lua_topointer(L, abs)))), true
	case LUA_TFUNCTION:
		if env == nil do return 0, false
		fn_id, id_ok := ui_fn_id_get(L, abs, env)
		if !id_ok do return 0, false
		id := ui_hash_mix(UI_HASH_TAG_FN, fn_id)
		for i in 0 ..< env.active_fn_count do if env.active_fns[i] == fn_id do return 0, false
		for i in 0 ..< env.fn_count do if env.seen_fns[i] == fn_id do return id, true
		if env.active_fn_count >= UI_HASH_MAX_FNS || env.fn_count >= UI_HASH_MAX_FNS do return 0, false
		if lua_checkstack(L, 4) == 0 do return 0, false
		env.active_fns[env.active_fn_count] = fn_id
		env.active_fn_count += 1
		defer env.active_fn_count -= 1
		up_h := id
		for n := c.int(1); ; n += 1 {
			if lua_getupvalue(L, abs, n) == nil do break
			uh, uok := ui_hash_lua_value(L, -1, depth, ancestors, visits, env)
			lua_pop(L, 1)
			if !uok do return 0, false
			up_h = ui_hash_mix(up_h, uh)
		}
		if env.fn_count >= UI_HASH_MAX_FNS do return 0, false
		env.seen_fns[env.fn_count] = fn_id
		env.fn_count += 1
		env.fn_acc1 += up_h
		env.fn_acc2 ~= ui_hash_splitmix(up_h ~ 0x94d049bb133111eb)
		return id, true
	case LUA_TTABLE:
		if depth >= UI_HASH_MAX_DEPTH do return 0, false
		ptr := lua_topointer(L, abs)
		if lua_getmetatable(L, abs) != 0 {
			mt_ptr := lua_topointer(L, -1)
			lua_pop(L, 1)
			if env != nil && env.env_mt != nil && mt_ptr == env.env_mt {
				if env.module_env == nil {
					env.module_env = ptr
					lua_copy(L, abs, env.module_env_slot)
				} else if ptr != env.module_env {
					return 0, false
				}
				return ui_hash_splitmix(UI_HASH_TAG_MODULE_ENV), true
			}
			return 0, false
		}
		for i in 0 ..< depth do if ancestors[i] == ptr do return 0, false
		if env != nil {
			for i in 0 ..< env.tbl_count do if env.seen_tbls[i].ptr == ptr do return env.seen_tbls[i].hash, true
		}
		ancestors[depth] = ptr
		th, tok := ui_hash_table(L, abs, depth, ancestors, visits, env)
		if !tok do return 0, false
		if env != nil && env.tbl_count < len(env.seen_tbls) {
			env.seen_tbls[env.tbl_count] = {ptr, th}
			env.tbl_count += 1
		}
		return th, true
	case:
		return 0, false
	}
}

@(private)
ui_hash_render_inputs :: proc(vm: ^UI_VM, props_idx, fn_idx: c.int, in_: UI_Render_In) -> (h: u64, hashable: bool) {
	L := vm.L
	props_abs := lua_absindex(L, props_idx)
	fn_abs := lua_absindex(L, fn_idx)
	ancestors: [UI_HASH_MAX_DEPTH + 1]rawptr
	visits := 0
	props_h, pok := ui_hash_lua_value(L, props_abs, 0, &ancestors, &visits)
	if !pok do return 0, false

	if lua_checkstack(L, 6) == 0 do return 0, false
	st_h: u64
	st_ok: bool
	lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_STATE)
	lua_push_odin_string(L, in_.state_key)
	if lua_rawget(L, -2) == LUA_TTABLE {
		st_h, st_ok = ui_hash_lua_value(L, -1, 0, &ancestors, &visits)
	} else {
		st_h, st_ok = ui_hash_empty_table(), true
	}
	lua_pop(L, 2)
	if !st_ok do return 0, false

	// Hash the render closure's reachable upvalues (module-level locals and module _ENV globals)
	// so any component keeping module-scoped state (e.g. job_sheet's incoming/placed) misses
	// whenever that state changes.
	env_state := UI_Hash_Env_State{vm = vm}
	if lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_ENV_MT) == LUA_TTABLE {
		env_state.env_mt = lua_topointer(L, -1)
	}
	lua_pop(L, 1)
	if lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_FN_ID) != LUA_TTABLE {
		lua_pop(L, 1)
		return 0, false
	}
	env_state.fn_id_tbl = lua_gettop(L)
	lua_pushnil(L)
	env_state.module_env_slot = lua_gettop(L)
	defer lua_pop(L, 2)

	fn_id, fok := ui_hash_lua_value(L, fn_abs, 0, &ancestors, &visits, &env_state)
	if !fok do return 0, false
	module_env_h: u64
	if env_state.module_env != nil {
		ancestors[0] = env_state.module_env
		mh, mok := ui_hash_table(L, env_state.module_env_slot, 0, &ancestors, &visits, &env_state)
		if !mok do return 0, false
		module_env_h = mh
	}
	env_h := ui_hash_mix(fn_id, ui_hash_mix(module_env_h, ui_hash_mix(u64(env_state.fn_count), ui_hash_mix(env_state.fn_acc1, env_state.fn_acc2))))

	tok_h := in_.tokens_hash
	if tok_h == 0 && len(in_.tokens) > 0 {
		tok_h = u64(0xcbf29ce484222325)
		for t in in_.tokens {
			tok_h = ui_hash_mix(tok_h, ui_hash_str(t[0]))
			tok_h = ui_hash_mix(tok_h, ui_hash_str(t[1]))
		}
	}

	h = ui_hash_str(in_.module)
	h = ui_hash_mix(h, ui_hash_str(in_.component))
	h = ui_hash_mix(h, ui_hash_str(in_.placement))
	h = ui_hash_mix(h, ui_hash_str(in_.provider))
	h = ui_hash_mix(h, ui_hash_str(in_.file))
	flags := (u64(in_.profile) << 16) | (u64(in_.trust) << 8) | u64(in_.original ? 1 : 0)
	h = ui_hash_mix(h, flags)
	h = ui_hash_mix(h, tok_h)
	h = ui_hash_mix(h, props_h)
	h = ui_hash_mix(h, st_h)
	h = ui_hash_mix(h, env_h)
	return h, true
}

// Runs select(view) then render(props, st, ctx) (compact on the compact profile, when the
// component has one) and copies the node it returns into a fragment tree (one provider, the
// theme's tokens; ids from keys). touched: the host's view_fn records select's reads.
// err (allocator's) names the file and line when Lua or the walker knows them.
// When memo != nil, hashes (props, st, profile, placement, original, closure upvalues, ...);
// on match against memo.prev_hash (when memo.has_prev), sets memo.hit = true and skips
// render() and ui_walk_node().
ui_vm_render :: proc(vm: ^UI_VM, in_: UI_Render_In, allocator := context.allocator, memo: ^UI_Render_Memo = nil) -> (frag: uiir.Tree, err: string, line: u32) {
	if memo != nil {
		memo.hashable = false
		memo.hash = 0
		memo.hit = false
	}
	if vm.oom do return {}, strings.clone(UI_OOM, allocator), 0
	L := vm.L
	top := lua_gettop(L)
	defer {lua_settop(L, top); vm.phase = .Idle}
	if lua_checkstack(L, 16) == 0 do return {}, strings.clone("Lua stack overflow", allocator), 0
	if ui_push_module(L, in_.module) != LUA_TTABLE do return {}, fmt.aprintf("no component module %q", in_.module, allocator = allocator), 0
	spec := lua_gettop(L)

	when ODIN_TEST {
		started, selected, rendered: time.Tick
		if ui_render_samples.allocator.procedure != nil do started = time.tick_now()
	}
	// select(view) -> props
	ui_budget_start(vm, .Select)
	if ui_field(L, spec, "select") == LUA_TFUNCTION {
		lua_createtable(L, 0, 0) // proxy
		lua_createtable(L, 0, 3)
		lua_createtable(L, 0, 8) // the cache: upvalue
		lua_pushcclosure(L, ui_view_index_cb, 1)
		lua_setfield(L, -2, "__index")
		lua_pushcfunction(L, deck_readonly_newindex)
		lua_setfield(L, -2, "__newindex")
		lua_pushboolean(L, 0)
		lua_setfield(L, -2, "__metatable")
		lua_setmetatable(L, -2)
		if st := lua_pcall(L, 1, 1, 0); ui_failed(vm, st) {
			return {}, strings.clone(ui_call_error(vm, st), allocator), 0
		}
	} else {
		lua_pop(L, 1)
		lua_createtable(L, 0, 0)
	}
	props := lua_gettop(L)

	// render(props, st, ctx) -> node
	fn: c.int = LUA_TNIL
	if in_.profile == 1 {
		fn = ui_field(L, spec, "compact")
		if fn != LUA_TFUNCTION do lua_pop(L, 1)
	}
	if fn != LUA_TFUNCTION && ui_field(L, spec, "render") != LUA_TFUNCTION {
		return {}, fmt.aprintf("%s: component %s has no render function", in_.file, in_.component, allocator = allocator), 0
	}
	fn_idx := lua_gettop(L)
	if memo != nil {
		memo.hash, memo.hashable = ui_hash_render_inputs(vm, props, fn_idx, in_)
		if ui_failed(vm, LUA_OK) {
			memo^ = {}
			return {}, strings.clone(ui_call_error(vm, LUA_ERRMEM), allocator), 0
		}
		memo.hit = memo.has_prev && memo.hashable && memo.hash == memo.prev_hash
		if memo.hit {
			when ODIN_TEST do if ui_render_samples.allocator.procedure != nil {
				sample := ui_render_samples[in_.component]
				sample.select += time.tick_since(started)
				ui_render_samples[in_.component] = sample
			}
			return {}, "", 0
		}
	}
	when ODIN_TEST do if ui_render_samples.allocator.procedure != nil do selected = time.tick_now()
	lua_pushvalue(L, props)
	// st, read-only (render stays pure: the window's and the headless host's renders agree)
	lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_HELPERS)
	lua_getfield(L, -1, "readonly")
	lua_remove(L, -2)
	ui_push_state(L, in_.state_key)
	if st := lua_pcall(L, 1, 1, 0); ui_failed(vm, st) do return {}, strings.clone(ui_call_error(vm, st), allocator), 0
	lua_createtable(L, 0, 3)
	lua_push_odin_string(L, int(in_.profile) < len(uiir.PROFILE_NAMES) ? uiir.PROFILE_NAMES[in_.profile] : "")
	lua_setfield(L, -2, "profile")
	lua_push_odin_string(L, in_.component)
	lua_setfield(L, -2, "component")
	lua_push_odin_string(L, in_.placement)
	lua_setfield(L, -2, "placement")
	if in_.original {
		lua_pushcfunction(L, ui_original_cb)
		lua_setfield(L, -2, "original")
	}
	ui_budget_start(vm, .Render)
	if st := lua_pcall(L, 3, 1, 0); ui_failed(vm, st) {
		return {}, strings.clone(ui_call_error(vm, st), allocator), 0
	}

	when ODIN_TEST do if ui_render_samples.allocator.procedure != nil do rendered = time.tick_now()
	// the walk (protected: a Lua error while reading the table leaves the builder to free)
	w := new(UI_Walk, context.temp_allocator)
	w.tokens, w.file = in_.tokens, in_.file
	uiir.builder_init(&w.b, 1, 0, in_.profile, allocator)
	uiir.builder_provider(&w.b, in_.provider, in_.trust)
	for t in in_.tokens do uiir.builder_token(&w.b, t[0], t[1])
	lua_pushcfunction(L, ui_walk_cb)
	lua_pushlightuserdata(L, w)
	lua_pushvalue(L, -3)
	st := lua_pcall(L, 2, 0, 0)
	if ui_failed(vm, st) {
		uiir.builder_destroy(&w.b)
		return {}, strings.clone(ui_call_error(vm, st), allocator), 0
	}
	if w.err != "" {
		uiir.builder_destroy(&w.b)
		return {}, fmt.aprintf("%s:%d: %s", in_.file, w.err_line, w.err, allocator = allocator), w.err_line
	}
	t, berr := uiir.builder_finish(&w.b)
	if berr != "" do return {}, fmt.aprintf("%s: %s", in_.file, berr, allocator = allocator), 0
	when ODIN_TEST do if ui_render_samples.allocator.procedure != nil {
		sample := ui_render_samples[in_.component]
		sample.calls += 1
		sample.select += time.tick_diff(started, selected)
		sample.render += time.tick_diff(selected, rendered)
		sample.walk += time.tick_since(rendered)
		ui_render_samples[in_.component] = sample
	}
	return t, "", 0
}

@(private = "file")
ui_walk_cb :: proc "c" (L: ^State) -> c.int {
	context = runtime.default_context()
	w := (^UI_Walk)(lua_topointer(L, 1))
	ui_walk_node(L, 2, w, 1, 0, "")
	return 0
}

@(private = "file")
ui_get_str :: proc(L: ^State, t: c.int, name: cstring) -> (s: string, ok: bool) {
	if ui_field(L, t, name) == LUA_TSTRING do s, ok = lua_to_odin_string(L, -1)
	lua_pop(L, 1)
	return
}

@(private = "file")
ui_prop_type :: proc(L: ^State, slot: c.int) -> c.int {
	return slot == 0 ? LUA_TNIL : lua_type(L, slot)
}

@(private = "file")
ui_prop_str :: proc(L: ^State, slot: c.int) -> (s: string, ok: bool) {
	if slot == 0 do return "", false
	return lua_to_odin_string(L, slot)
}

@(private = "file")
ui_prop_num :: proc(L: ^State, slot: c.int) -> (f: f64, ok: bool) {
	if ui_prop_type(L, slot) != LUA_TNUMBER do return 0, false
	return lua_tonumberx(L, slot, nil), true
}

@(private = "file")
ui_prop_bool :: proc(L: ^State, slot: c.int) -> bool {
	return slot != 0 && lua_toboolean(L, slot) != 0
}

@(private = "file")
ui_name_index :: proc(names: []string, s: string) -> (int, bool) {
	for n, i in names do if n == s do return i, true
	return 0, false
}

// A named prop: its index in names (0 = unset), or a walk error.
@(private = "file")
ui_get_name :: proc(L: ^State, slot: c.int, name: string, names: []string, w: ^UI_Walk, line: u32) -> u8 {
	s, ok := ui_prop_str(L, slot)
	if !ok do return 0
	i, found := ui_name_index(names, s)
	if !found || i == 0 {
		ui_walk_fail(w, line, "%s = %q is not one of %v", name, s, names[1:])
		return 0
	}
	return u8(i)
}

// A token prop: a theme token's name, or for a colour (tint) "<name>/<NN>", the token at NN
// percent (1..99) of its alpha (uiir.token_tint_split).
@(private = "file")
ui_token :: proc(L: ^State, slot: c.int, name: string, w: ^UI_Walk, line: u32, tint: ^u8 = nil) -> uiir.Token {
	s, ok := ui_prop_str(L, slot)
	if !ok do return 0
	tok, pct, tok_ok := uiir.token_tint_split(s)
	if !tok_ok || (pct != 0 && tint == nil) {
		if tint == nil do ui_walk_fail(w, line, "%s = %q is not a theme token", name, s)
		else do ui_walk_fail(w, line, "%s = %q is not a theme token or <token>/<1-99>", name, s)
		return 0
	}
	lo, hi := 0, len(w.tokens)
	for lo < hi {
		mid := (lo + hi) / 2
		if w.tokens[mid][0] < tok do lo = mid + 1
		else do hi = mid
	}
	if lo < len(w.tokens) && w.tokens[lo][0] == tok {
		if tint != nil do tint^ = pct
		return uiir.Token(lo + 1)
	}
	ui_walk_fail(w, line, "%s = %q is not a theme token", name, s)
	return 0
}

@(private = "file")
ui_size :: proc(L: ^State, slot: c.int, name: string, w: ^UI_Walk, line: u32) -> (sz: uiir.Size, set: bool) {
	switch ui_prop_type(L, slot) {
	case LUA_TNUMBER:
		sz = {kind = .Fixed, v = f32(lua_tonumberx(L, slot, nil))}
		set = true
	case LUA_TSTRING:
		s, _ := lua_to_odin_string(L, slot)
		set = true
		switch {
		case s == "grow": sz.kind = .Grow
		case s == "fit": sz.kind = .Fit
		case len(s) > 1 && s[len(s) - 1] == '%':
			v := 0.0
			for ch in s[:len(s) - 1] {
				if ch < '0' || ch > '9' {ui_walk_fail(w, line, "%s = %q: want a number, \"grow\", \"fit\" or \"N%%\"", name, s); break}
				v = v * 10 + f64(ch - '0')
			}
			sz = {kind = .Percent, v = f32(v)}
		case: ui_walk_fail(w, line, "%s = %q: want a number, \"grow\", \"fit\" or \"N%%\"", name, s)
		}
	case LUA_TNIL:
	case:
		ui_walk_fail(w, line, "%s: want a number or a string", name)
	}
	return
}

@(private = "file")
ui_u16 :: proc(f: f64) -> u16 {return u16(clamp(f, 0, 65535))}

@(private = "file")
EVENT_FIELDS := [uiir.Event_Kind]cstring {
	.Press   = "on_press",
	.Change  = "on_change",
	.Submit  = "on_submit",
	.Select  = "on_select",
	.Toggle  = "on_toggle",
	.Drop    = "on_drop",
	.Context = "on_context",
	.Double_Click = "on_double_click",
	.Drag = "on_drag",
}

// fnv1a32 of a split's ratio key (Layout.split_ratio_key; 0 = none).
@(private = "file")
ui_hash32 :: proc(s: string) -> u32 {
	h := u32(0x811c9dc5)
	for i in 0 ..< len(s) do h = (h ~ u32(s[i])) * 0x01000193
	return h == 0 ? 1 : h
}

// Absolute Lua stack indices, zero for an absent prop. Keep recognized values rooted
// until the node is done so validation, defaults and action IDs follow the same fixed
// order regardless of the table's hash order. Unknown keys cost no stack space.
@(private = "file")
UI_Node_Props :: struct {
	t, _line, slot, id, key, text, label, desc, icon, hide_label: c.int,
	title, src, view, value, placeholder, name, ref:              c.int,
	axis, dir, ratio_key, nav, pad, gap, align, justify:          c.int,
	w, h, grow, min_w, max_w, min_h, max_h:                       c.int,
	bg, fg, border, radius, weight, tone, motion, size, reveal:   c.int,
	role, live, focusable, focus_order:                           c.int,
	hidden, selected, active, disabled, wrap, clip, elide, on:    c.int,
	dismiss, modal, replace_parent, placement:                    c.int,
	code, tabular, save_key, shortcut, file_keys:                 c.int,
	kind, mirror, fallback, items, render:                        c.int,
	events:                                                      [uiir.Event_Kind]c.int,
}

@(private = "file")
UI_PROP_SLOTS :: size_of(UI_Node_Props) / size_of(c.int)

@(private = "file")
ui_node_props :: proc(L: ^State, idx, top: c.int) -> (p: UI_Node_Props) {
	slot := top + 1
	visited := 0
	lua_pushnil(L)
	for lua_next(L, idx) != 0 {
		visited += 1
		if visited % 256 == 0 do ui_check_budget(L) // the instruction hook doesn't run in lua_next
		// lua_to_odin_string checks LUA_TSTRING before lua_tolstring: never
		// stringify a numeric key in place (lua_next needs the original key).
		name, ok := lua_to_odin_string(L, -2)
		if !ok {lua_pop(L, 1); continue}
		switch name {
		case "t": p.t = slot
		case "_line": p._line = slot
		case "slot": p.slot = slot
		case "id": p.id = slot
		case "key": p.key = slot
		case "text": p.text = slot
		case "label": p.label = slot
		case "desc": p.desc = slot
		case "icon": p.icon = slot
		case "hide_label": p.hide_label = slot
		case "title": p.title = slot
		case "src": p.src = slot
		case "view": p.view = slot
		case "value": p.value = slot
		case "placeholder": p.placeholder = slot
		case "name": p.name = slot
		case "ref": p.ref = slot
		case "axis": p.axis = slot
		case "dir": p.dir = slot
		case "ratio_key": p.ratio_key = slot
		case "nav": p.nav = slot
		case "w": p.w = slot
		case "h": p.h = slot
		case "grow": p.grow = slot
		case "min_w": p.min_w = slot
		case "max_w": p.max_w = slot
		case "min_h": p.min_h = slot
		case "max_h": p.max_h = slot
		case "pad": p.pad = slot
		case "gap": p.gap = slot
		case "align": p.align = slot
		case "justify": p.justify = slot
		case "bg": p.bg = slot
		case "fg": p.fg = slot
		case "border": p.border = slot
		case "radius": p.radius = slot
		case "weight": p.weight = slot
		case "tone": p.tone = slot
		case "motion": p.motion = slot
		case "size": p.size = slot
		case "reveal": p.reveal = slot
		case "role": p.role = slot
		case "live": p.live = slot
		case "focusable": p.focusable = slot
		case "focus_order": p.focus_order = slot
		case "hidden": p.hidden = slot
		case "selected": p.selected = slot
		case "active": p.active = slot
		case "disabled": p.disabled = slot
		case "wrap": p.wrap = slot
		case "clip": p.clip = slot
		case "elide": p.elide = slot
		case "on": p.on = slot
		case "dismiss": p.dismiss = slot
		case "modal": p.modal = slot
		case "replace_parent": p.replace_parent = slot
		case "placement": p.placement = slot
		case "code": p.code = slot
		case "tabular": p.tabular = slot
		case "save_key": p.save_key = slot
		case "shortcut": p.shortcut = slot
		case "file_keys": p.file_keys = slot
		case "kind": p.kind = slot
		case "mirror": p.mirror = slot
		case "fallback": p.fallback = slot
		case "items": p.items = slot
		case "render": p.render = slot
		case "on_press": p.events[.Press] = slot
		case "on_change": p.events[.Change] = slot
		case "on_submit": p.events[.Submit] = slot
		case "on_select": p.events[.Select] = slot
		case "on_toggle": p.events[.Toggle] = slot
		case "on_drop": p.events[.Drop] = slot
		case "on_context": p.events[.Context] = slot
		case "on_double_click": p.events[.Double_Click] = slot
		case "on_drag": p.events[.Drag] = slot
		case:
			lua_pop(L, 1)
			continue
		}
		// Each field occurs at most once. Save the value below the iterator key.
		assert(slot <= top + UI_PROP_SLOTS)
		lua_rotate(L, -2, 1)
		slot += 1
	}
	return
}

// Copies the node at idx and its children into w.b (pre-order). pos: its place among its
// siblings (an unkeyed node's key is "<kind>#<pos>"); key: one the parent chose (a virtual
// list's item key) or "".
@(private = "file")
ui_walk_node :: proc(L: ^State, idx: c.int, w: ^UI_Walk, pos: int, depth: int, key: string) {
	if w.err != "" || w.b.err != "" do return
	if depth >= uiir.MAX_DEPTH {ui_walk_fail(w, 0, "the tree is deeper than %d", uiir.MAX_DEPTH); return}
	if lua_checkstack(L, UI_PROP_SLOTS + 12) == 0 {ui_walk_fail(w, 0, "Lua stack overflow"); return}
	idx := lua_absindex(L, idx)
	if lua_type(L, idx) != LUA_TTABLE {
		tn := lua_typename(L, lua_type(L, idx))
		ui_walk_fail(w, 0, "a node must be a table made by a ui.* constructor (got %s)", tn != nil ? string(tn) : "?")
		return
	}
	top := lua_gettop(L)
	defer lua_settop(L, top)
	p := ui_node_props(L, idx, top)
	line := u32(0)
	if f, ok := ui_prop_num(L, p._line); ok do line = u32(clamp(f, 0, f64(max(u32))))
	kname, has_kind := ui_prop_str(L, p.t)
	if !has_kind {ui_walk_fail(w, line, "a node without a kind (make it with a ui.* constructor)"); return}

	n: uiir.Node
	s: uiir.Node_Strs
	s.file, n.src.line = w.file, line
	switch kname {
	case "slot":
		n.kind = .Slot
		s.text, _ = ui_prop_str(L, p.slot)
	case "use":
		n.kind = .Slot
		id, _ := ui_prop_str(L, p.id)
		s.text = fmt.tprintf("use:%s", id)
	case "original":
		n.kind = .Slot
		s.text = "original:"
	case "component":
		ui_walk_fail(w, line, "ui.component{} defines a module: place another component with ui.use(id)")
		return
	case:
		found := false
		for k in uiir.Node_Kind do if k != .None && uiir.NODE_KIND_NAMES[k] == kname {n.kind, found = k, true; break}
		if !found {ui_walk_fail(w, line, "unknown node kind %q", kname); return}
	}

	// key: the parent's choice, the node's own, else its kind and place
	switch {
	case key != "":
		s.key = key
	case:
		switch ui_prop_type(L, p.key) {
		case LUA_TSTRING:
			s.key, _ = lua_to_odin_string(L, p.key)
		case LUA_TNUMBER:
			s.key = fmt.tprintf("%d", lua_tointegerx(L, p.key, nil))
		case LUA_TNIL:
			s.key = fmt.tprintf("%s#%d", kname, pos)
		case:
			ui_walk_fail(w, line, "key: want a string or an integer")
		}
	}

	// text: [1], text=, or the kind's own field
	if s.text == "" {
		if lua_rawgeti(L, idx, 1) == LUA_TSTRING || lua_type(L, -1) == LUA_TNUMBER {
			if lua_type(L, -1) == LUA_TNUMBER do s.text = fmt.tprintf("%v", lua_tonumberx(L, -1, nil))
			else do s.text, _ = lua_to_odin_string(L, -1)
		}
		lua_pop(L, 1)
	}
	if s.text == "" do s.text, _ = ui_prop_str(L, p.text)
	label, _ := ui_prop_str(L, p.label)
	s.label = label
	s.desc, _ = ui_prop_str(L, p.desc)
	s.icon, _ = ui_prop_str(L, p.icon)
	#partial switch n.kind {
	case .Button, .Menu_Item, .Tab, .Tree_Item, .Toggle, .Badge:
		if n.kind == .Button && ui_prop_bool(L, p.hide_label) do s.text = ""
		else if s.text == "" do s.text = label
	case .Dialog:
		if s.text == "" do s.text, _ = ui_prop_str(L, p.title)
	case .Markdown:
		if s.text == "" do s.text, _ = ui_prop_str(L, p.src)
	case .Diff:
		if s.text == "" do s.text, _ = ui_prop_str(L, p.view)
	case .Field:
		if s.text == "" do s.text, _ = ui_prop_str(L, p.value)
		if s.desc == "" do s.desc, _ = ui_prop_str(L, p.placeholder)
	case .Icon:
		if s.icon == "" do s.icon, _ = ui_prop_str(L, p.name)
	case .Native:
		if s.text == "" do s.text, _ = ui_prop_str(L, p.ref)
	}

	// layout
	#partial switch n.kind {
	case .Column, .Menu, .Tree, .Dialog, .Virtual_List, .Table, .Slot:
		n.layout.dir = .Column // a slot stacks the components extending it (uitree.css's .uit-k-slot)
	case .Scroll:
		n.layout.dir = .Column
		n.flags += {.Clip}
		if ax, _ := ui_prop_str(L, p.axis); ax == "x" do n.layout.dir = .Row
	case .Split:
		if d, _ := ui_prop_str(L, p.dir); d == "column" || d == "vertical" do n.layout.dir = .Column
		if rk, ok := ui_prop_str(L, p.ratio_key); ok do n.layout.split_ratio_key = ui_hash32(rk)
	case .Focus_Group:
		n.focus.group_nav = ui_get_name(L, p.nav, "nav", UI_NAV_NAMES[:], w, line)
		if n.focus.group_nav != 2 do n.layout.dir = .Column
	}
	w_set, h_set: bool
	n.layout.w, w_set = ui_size(L, p.w, "w", w, line)
	n.layout.h, h_set = ui_size(L, p.h, "h", w, line)
	switch ui_prop_type(L, p.grow) {
	case LUA_TBOOLEAN, LUA_TNUMBER:
		g := lua_type(L, p.grow) == LUA_TNUMBER ? f32(lua_tonumberx(L, p.grow, nil)) : (lua_toboolean(L, p.grow) != 0 ? 1 : 0)
		if g > 0 {
			if !w_set do n.layout.w = {kind = .Grow, v = g}
			if !h_set do n.layout.h = {kind = .Grow, v = g}
		}
	}
	if f, ok := ui_prop_num(L, p.min_w); ok do n.layout.w.min = f32(f)
	if f, ok := ui_prop_num(L, p.max_w); ok do n.layout.w.max = f32(f)
	if f, ok := ui_prop_num(L, p.min_h); ok do n.layout.h.min = f32(f)
	if f, ok := ui_prop_num(L, p.max_h); ok do n.layout.h.max = f32(f)
	switch ui_prop_type(L, p.pad) {
	case LUA_TNUMBER:
		pad := ui_u16(lua_tonumberx(L, p.pad, nil))
		n.layout.pad = {pad, pad, pad, pad}
	case LUA_TTABLE:
		k := int(lua_rawlen(L, p.pad))
		v: [4]u16
		for i in 0 ..< min(k, 4) {
			lua_rawgeti(L, p.pad, i64(i + 1))
			v[i] = ui_u16(lua_tonumberx(L, -1, nil))
			lua_pop(L, 1)
		}
		switch k {
		case 1: n.layout.pad = {v[0], v[0], v[0], v[0]}
		case 2: n.layout.pad = {v[0], v[1], v[0], v[1]}
		case 4: n.layout.pad = v
		case: ui_walk_fail(w, line, "pad: want a number or {v, h} or {top, right, bottom, left}")
		}
	}
	if f, ok := ui_prop_num(L, p.gap); ok do n.layout.gap = ui_u16(f)
	n.layout.align = ui_get_name(L, p.align, "align", UI_ALIGN_NAMES[:], w, line)
	n.layout.justify = ui_get_name(L, p.justify, "justify", UI_ALIGN_NAMES[:], w, line)

	// style
	n.style.bg = ui_token(L, p.bg, "bg", w, line, &n.style.bg_alpha)
	n.style.fg = ui_token(L, p.fg, "fg", w, line, &n.style.fg_alpha)
	n.style.border = ui_token(L, p.border, "border", w, line, &n.style.border_alpha)
	n.style.radius = ui_token(L, p.radius, "radius", w, line)
	n.style.weight = ui_get_name(L, p.weight, "weight", UI_WEIGHT_NAMES[:], w, line)
	n.style.tone = ui_get_name(L, p.tone, "tone", UI_TONE_NAMES[:], w, line)
	n.style.motion = ui_get_name(L, p.motion, "motion", UI_MOTION_NAMES[:], w, line)
	n.style.size = ui_get_name(L, p.size, "size", UI_SIZE_NAMES[:], w, line)
	// reveal: "hover", or false/nil for always; any other value is refused (not ignored)
	switch ui_prop_type(L, p.reveal) {
	case LUA_TNIL:
	case LUA_TBOOLEAN:
		if lua_toboolean(L, p.reveal) != 0 do ui_walk_fail(w, line, "reveal = true is not one of %v", UI_REVEAL_NAMES[1:])
	case LUA_TSTRING:
		v, _ := lua_to_odin_string(L, p.reveal)
		if i, found := ui_name_index(UI_REVEAL_NAMES[:], v); found && i != 0 do n.style.reveal = u8(i)
		else do ui_walk_fail(w, line, "reveal = %q is not one of %v", v, UI_REVEAL_NAMES[1:])
	case:
		ui_walk_fail(w, line, "reveal = %s is not one of %v", lua_typename(L, lua_type(L, p.reveal)), UI_REVEAL_NAMES[1:])
	}

	// semantics and focus
	n.sem.role = ui_get_name(L, p.role, "role", UI_ROLE_NAMES[:], w, line)
	if n.sem.role == 0 {
		default_role := ""
		#partial switch n.kind {
		case .Button: default_role = "button"
		case .Tab: default_role = "tab"
		case .Tabs: default_role = "tablist"
		case .Tree: default_role = "tree"
		case .Tree_Item: default_role = "treeitem"
		case .Dialog: default_role = "dialog"
		case .Menu: default_role = "menu"
		case .Menu_Item: default_role = "menuitem"
		case .Field: default_role = "textbox"
		case .Toggle: default_role = "checkbox"
		case .Separator: default_role = "separator"
		}
		if i, ok := ui_name_index(UI_ROLE_NAMES[:], default_role); ok do n.sem.role = u8(i)
	}
	n.sem.live = ui_get_name(L, p.live, "live", UI_LIVE_NAMES[:], w, line)
	#partial switch n.kind {
	case .Button, .Toggle, .Field, .Menu_Item, .Tab, .Tree_Item:
		n.focus.focusable = true
	}
	if p.focusable != 0 do n.focus.focusable = ui_prop_bool(L, p.focusable)
	if f, ok := ui_prop_num(L, p.focus_order); ok do n.focus.order = i16(clamp(f, -32768, 32767))

	// flags
	if ui_prop_bool(L, p.hidden) do n.flags += {.Hidden}
	if ui_prop_bool(L, p.selected) do n.flags += {.Selected}
	if ui_prop_bool(L, p.active) do n.flags += {.Selected}
	if ui_prop_bool(L, p.disabled) do n.flags += {.Disabled}
	if ui_prop_bool(L, p.wrap) do n.flags += {.Wrap}
	clip := ui_prop_bool(L, p.clip)
	if clip do n.flags += {.Clip}
	if n.kind == .Text {
		if elide := ui_get_name(L, p.elide, "elide", {"", "end", "middle"}, w, line); elide != 0 {
			n.flags += {.Clip}
			n.flags -= {.Wrap}
			if elide == 1 do n.flags += {.Elide_End}
			else do n.flags += {.Elide_Middle}
			if s.label == "" do s.label = s.text
		}
	}
	if n.kind == .Toggle {
		if ui_prop_bool(L, p.on) do n.flags += {.Selected}
	}
	if n.kind == .Dialog || (n.kind == .Field && ui_vm_of(L).cfg.trusted) {
		if p.dismiss != 0 && !ui_prop_bool(L, p.dismiss) do n.flags += {.No_Dismiss}
	}
	if n.kind == .Dialog {
		if p.modal == 0 || ui_prop_bool(L, p.modal) do n.flags += {.Modal}
		if ui_prop_bool(L, p.replace_parent) do n.flags += {.Replace_Parent}
		if ui_get_name(L, p.placement, "placement", {"", "center", "end"}, w, line) == 2 do n.flags += {.End_Sheet}
	}
	if n.kind == .Field || n.kind == .Text do if ui_prop_bool(L, p.code) do n.flags += {.Code}
	if n.kind == .Text do if ui_prop_bool(L, p.tabular) do n.flags += {.Tabular}
	if n.kind == .Button {
		if ui_prop_bool(L, p.save_key) do n.flags += {.Save_Key}
	}
	if n.kind == .Button || n.kind == .Tab {
		n.focus.shortcut = ui_get_name(L, p.shortcut, "shortcut", uiir.SHORTCUT_NAMES[:], w, line)
	}
	if n.kind == .Tree {
		if ui_prop_bool(L, p.file_keys) do n.flags += {.File_Keys}
	}
	if n.kind == .Virtual_List do n.flags += {.Virtual}

	// surface / native
	if n.kind == .Surface {
		sk, _ := ui_prop_str(L, p.kind)
		for k in uiir.Surface_Kind do if k != .None && uiir.SURFACE_KIND_NAMES[k] == sk do n.surface.kind = k
		if n.surface.kind == .None {ui_walk_fail(w, line, "ui.surface: kind = %q is not a surface kind", sk); return}
		switch ui_prop_type(L, p.view) {
		case LUA_TNUMBER:
			n.surface.view, n.surface.view_kind = u64(max(lua_tointegerx(L, p.view, nil), 0)), 1
		case LUA_TSTRING:
			v, _ := lua_to_odin_string(L, p.view)
			colon := strings.index_byte(v, ':')
			vk := colon > 0 ? v[:colon] : ""
			id: u64
			ok := colon > 0 && colon + 1 < len(v)
			if ok do for ch in v[colon + 1:] {
				if ch < '0' || ch > '9' || id > max(u64) / 10 {ok = false; break}
				id = id * 10 + u64(ch - '0')
			}
			ki, kok := ui_name_index(UI_VIEW_KIND_NAMES[:], vk)
			if !ok || !kok || ki == 0 {ui_walk_fail(w, line, "ui.surface: view = %q: want \"tab:<id>\" or \"doc:<id>\"", v)}
			n.surface.view, n.surface.view_kind = id, u8(ki)
		}
		if ui_prop_bool(L, p.mirror) do n.flags += {.Mirror}
	}
	if n.kind == .Native {
		nk, _ := ui_prop_str(L, p.kind)
		for k in uiir.Native_Kind do if k != .None && uiir.NATIVE_KIND_NAMES[k] == nk do n.native = k
		if n.native == .None {ui_walk_fail(w, line, "ui.native: kind = %q is not a native kind", nk); return}
	}

	// events: {action, args?, kind?} (deck.act, ui.intent)
	for ek in uiir.Event_Kind {
		ev := p.events[ek]
		if ev == 0 do continue
		if lua_type(L, ev) == LUA_TTABLE {
			id, idok := ui_get_str(L, ev, "action")
			kind_name, _ := ui_get_str(L, ev, "kind")
			ki, kok := ui_name_index(UI_ACTION_KIND_NAMES[:], kind_name == "" ? "core" : kind_name)
			args := ""
			if ui_field(L, ev, "args") == LUA_TTABLE {
				b := strings.builder_make(context.temp_allocator)
				seen := make(map[rawptr]bool, 4, context.temp_allocator)
				if e := lua_to_json(L, -1, &b, 1, &seen, uiir.MAX_TEXT, context.temp_allocator); e != "" {
					ui_walk_fail(w, line, "%s args: %s", EVENT_FIELDS[ek], e)
				}
				args = strings.to_string(b)
			}
			lua_pop(L, 1)
			if !idok || !kok {
				ui_walk_fail(w, line, "%s: want an action (deck.act(id, args) or ui.intent(name, args))", EVENT_FIELDS[ek])
			} else if w.err == "" {
				n.events[ek] = uiir.builder_action(&w.b, id, args == "{}" ? "" : args, u8(ki))
			}
		} else {
			ui_walk_fail(w, line, "%s: want an action (deck.act(id, args) or ui.intent(name, args))", EVENT_FIELDS[ek])
		}
	}
	// reveal = "hover" is for small row actions: not on, nor around, what floats, scrolls, clips
	// or holds another component or a surface (a tooltip inside one is its host's)
	if n.style.reveal != 0 && (n.kind in uiir.REVEAL_REFUSED || clip) {
		ui_walk_fail(w, line, "reveal = \"hover\" is for small row actions: not on %s", clip ? "a node with clip = true" : fmt.tprintf("ui.%s", kname))
	} else if w.in_reveal > 0 && (n.kind in uiir.REVEAL_REFUSED && n.kind != .Tooltip || clip) {
		ui_walk_fail(w, line, "%s inside a reveal = \"hover\" node: it is for small row actions", clip ? "clip = true" : fmt.tprintf("ui.%s", kname))
	}
	if w.err != "" || w.b.err != "" do return
	if n.style.reveal != 0 do w.in_reveal += 1
	defer if n.style.reveal != 0 do w.in_reveal -= 1

	uiir.builder_open(&w.b, n, s)
	defer uiir.builder_close(&w.b)
	if w.b.err != "" {
		ui_walk_fail(w, line, "%s", w.b.err)
		return
	}

	// children: a slot's fallback, a virtual list's items, the array part
	switch {
	case n.kind == .Slot:
		if ui_prop_type(L, p.fallback) == LUA_TTABLE do ui_walk_node(L, p.fallback, w, 1, depth + 1, "")
	case n.kind == .Virtual_List:
		items, render, keyfn := p.items, p.render, p.key
		if ui_prop_type(L, items) != LUA_TTABLE {
			ui_walk_fail(w, line, "ui.virtual_list: want items = {…}")
			return
		}
		if ui_prop_type(L, render) != LUA_TFUNCTION {ui_walk_fail(w, line, "ui.virtual_list: want render = function(item)"); return}
		count := int(lua_rawlen(L, items))
		for i in 1 ..= count {
			if w.err != "" || w.b.err != "" do break
			k := fmt.tprintf("item#%d", i)
			if ui_prop_type(L, keyfn) == LUA_TFUNCTION {
				lua_pushvalue(L, keyfn)
				lua_rawgeti(L, items, i64(i))
				if lua_pcall(L, 1, 1, 0) != LUA_OK {ui_walk_fail(w, line, "ui.virtual_list key: %s", ui_top_string(L)); lua_pop(L, 1); break}
				if lua_type(L, -1) == LUA_TSTRING do k = strings.clone(ui_top_string(L), context.temp_allocator)
				else if lua_type(L, -1) == LUA_TNUMBER do k = fmt.tprintf("%d", lua_tointegerx(L, -1, nil))
				lua_pop(L, 1)
			}
			lua_pushvalue(L, render)
			lua_rawgeti(L, items, i64(i))
			if lua_pcall(L, 1, 1, 0) != LUA_OK {ui_walk_fail(w, line, "ui.virtual_list render: %s", ui_top_string(L)); lua_pop(L, 1); break}
			ui_walk_node(L, -1, w, i, depth + 1, k)
			lua_pop(L, 1)
		}
	case:
		count := int(lua_rawlen(L, idx))
		for i in 1 ..= count {
			if w.err != "" || w.b.err != "" do break
			switch lua_rawgeti(L, idx, i64(i)) {
			case LUA_TTABLE:
				ui_walk_node(L, -1, w, i, depth + 1, "")
			case LUA_TSTRING, LUA_TNUMBER:
				if i != 1 do ui_walk_fail(w, line, "child %d is text: wrap it in ui.text{}", i)
			case LUA_TBOOLEAN, LUA_TNIL: // `cond and ui.x{}` that was false: nothing
			case:
				ui_walk_fail(w, line, "child %d is not a node", i)
			}
			lua_pop(L, 1)
		}
	}
	if w.b.err != "" do ui_walk_fail(w, line, "%s", w.b.err)
}

@(private = "file")
ui_top_string :: proc(L: ^State) -> string {
	s, _ := lua_to_odin_string(L, -1)
	return s
}
