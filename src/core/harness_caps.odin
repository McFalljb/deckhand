package core

// The harness capability matrix (Release-Plan §07 "One catalog, multiple harnesses", W08): one
// data row per (harness adapter, tool kind or instruction source) saying what Deckhand can do
// with that kind for that harness. The tool catalog (tool_catalog.odin), the instruction planner
// and setup templates (setup_templates.odin) read only these rows and the adapter descriptors:
// no screen, resolver or template rule switches on a harness name. A new harness is a new
// adapter descriptor plus its rows (the unfamiliar fixture adapter in w08_harness_test.odin
// proves it), not a new code path.
//
// Each operation is recorded separately, because harnesses differ per operation:
//   inspect          Deckhand can list/read the kind for this harness
//   create, edit     Deckhand can write a definition of the kind that this harness loads
//   local_activate   Deckhand can turn an item on/off for one workspace without touching shared
//                    native settings (per run, or a Deckhand-owned file)
//   session_select   Deckhand can choose items per launched session
//   verify           Deckhand can check a definition before it is used (lint, parse)
//   reload           a running tab can pick a change up without a restart (pi's /reload)
//   restart          a running tab picks a change up only by restarting on its conversation
//   evidence         Deckhand observes which revision a running tab applied (otherwise Unknown)
//   externally_managed  the harness or its user owns the setting (a Claude user MCP server):
//                    listed for information, never a Deckhand toggle
//
// Facts are those of the existing integrations: docs/HARNESSES.md, reload.odin (pi: /reload),
// claude_reload.odin (Claude: live settings/skills/subagents; restart for CLAUDE.md, commands,
// MCP), customization.odin (instruction overrides, native discovery). Deckhand mods are not agent
// tools loaded into a model: the Mods row has no operation for any harness.

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:sync"

Cap_Kind :: enum u8 {
	Skills,
	Subagents,
	Prompts,
	Extensions,
	Mods,
	MCP,
	Instructions,
}

CAP_KIND_NAMES := [Cap_Kind]string {
	.Skills       = "skills",
	.Subagents    = "subagents",
	.Prompts      = "prompts",
	.Extensions   = "extensions",
	.Mods         = "mods",
	.MCP          = "mcp",
	.Instructions = "instructions",
}

Cap_Op :: enum u8 {
	Inspect,
	Create,
	Edit,
	Local_Activate,
	Session_Select,
	Verify,
	Reload,
	Restart,
	Evidence,
	Externally_Managed,
}

CAP_OP_NAMES := [Cap_Op]string {
	.Inspect            = "inspect",
	.Create             = "create",
	.Edit               = "edit",
	.Local_Activate     = "local_activate",
	.Session_Select     = "session_select",
	.Verify             = "verify",
	.Reload             = "reload",
	.Restart            = "restart",
	.Evidence           = "evidence",
	.Externally_Managed = "externally_managed",
}

Cap_Ops :: bit_set[Cap_Op;u16]

// When a configuration change reaches a running tab of the harness.
Cap_Apply :: enum u8 {
	None, // not applied by Deckhand (unsupported, or externally managed)
	Live, // the harness picks it up by itself
	Reload, // the tab's reload (pi's /reload)
	Restart, // a restart on the same conversation
	Next_Launch, // only sessions started after the change
}

CAP_APPLY_NAMES := [Cap_Apply]string {
	.None        = "none",
	.Live        = "live",
	.Reload      = "reload",
	.Restart     = "restart",
	.Next_Launch = "next_launch",
}

Harness_Capability_Row :: struct {
	harness:                  string, // adapter id
	kind:                     Cap_Kind,
	ops:                      Cap_Ops,
	apply:                    Cap_Apply,
	note:                     string,
	required_extension:       string, // tool id (e.g. "extension:agents") needed to register this kind
	required_extension_owner: string, // "" = all owners; else only definitions with matching owner
}

// The instruction sources an adapter combines, in the adapter's own order (Release-Plan §07:
// "according to each adapter's actual order, not a universal concatenation rule").
Instruction_Layer_Kind :: enum u8 {
	Shared, // Deckhand Global AGENTS.md (<notes_root>/instructions/AGENTS.md)
	Project, // the project's (or dock's) AGENTS.md
	Harness_Addition, // <notes_root>/instructions/<harness file> in inherit/append/replace mode
	Native_Unmanaged, // files the harness reads itself that Deckhand does not manage
}

INSTRUCTION_LAYER_KIND_NAMES := [Instruction_Layer_Kind]string {
	.Shared           = "shared",
	.Project          = "project",
	.Harness_Addition = "harness_addition",
	.Native_Unmanaged = "native_unmanaged",
}

HARNESS_ADAPTER_ID_MAX :: 32
HARNESS_ADAPTER_MAX :: 16 // registered (non-built-in) adapters

// How thoroughly a harness adapter isolates user customizations when "Only what Deckhand assigns" is enabled.
Isolation_Support :: enum u8 {
	None, // no per-run isolation mechanism
	Partial, // per-item CLI suppression or shared-profile isolation with documented CLI limits
	Full, // per-run CLI suppression of user customizations while preserving sign-in and history
}

ISOLATION_SUPPORT_NAMES := [Isolation_Support]string {
	.None    = "none",
	.Partial = "partial",
	.Full    = "full",
}

// One harness adapter's description: everything screens and resolvers need to know about it.
// Built-in entries live in HARNESS_SPECS (harness_adapters.odin) and populate HARNESS_ADAPTERS_BUILTIN.
Harness_Adapter :: struct {
	id:                string,
	name:              string,
	builtin:           bool,
	terminals:         bool, // runs in a terminal tab
	global_only:                 bool, // uses one shared profile across projects (e.g. agy): only library defaults apply
	managed_only_tracks_default: bool, // launch digest also depends on the library managed_only default (e.g. pi hosting agy)
	isolation_support: Isolation_Support,
	isolation_note:    string, // user-facing summary of what "Only what Deckhand assigns" isolates and any CLI caveats
	instruction_order: []Instruction_Layer_Kind,
	project_native:    string, // the project instruction file the harness reads itself ("" = none known)
	native_files:      []string, // other workspace-relative instruction files it reads itself (unmanaged)
	addition_file:     string, // its harness addition under <notes_root>/instructions/ ("" = <id>.md)
}

@(private = "file")
CAPS_PI_TOOL :: Cap_Ops{.Inspect, .Create, .Edit, .Local_Activate, .Session_Select, .Verify, .Reload, .Restart, .Evidence}
@(private = "file")
CAPS_INSPECT_RESTART :: Cap_Ops{.Inspect, .Restart}

HARNESS_CAPS_BUILTIN := [?]Harness_Capability_Row {
	// pi: everything is loaded per run (-e, settings) and picked up by /reload (reload.odin);
	// Deckhand knows each tab's reload generation.
	{harness = "pi", kind = .Skills, ops = CAPS_PI_TOOL, apply = .Reload},
	{harness = "pi", kind = .Subagents, ops = CAPS_PI_TOOL, apply = .Reload, required_extension = "extension:agents"},
	{harness = "pi", kind = .Prompts, ops = CAPS_PI_TOOL, apply = .Reload, required_extension = "extension:agents", required_extension_owner = "deckhand"},
	{harness = "pi", kind = .Extensions, ops = CAPS_PI_TOOL - {.Create}, apply = .Reload, note = "Deckhand's optional pi extensions (-e per run)"},
	{harness = "pi", kind = .Mods, note = "Deckhand mods are not agent tools"},
	{harness = "pi", kind = .MCP, note = "pi has no MCP client"},
	{harness = "pi", kind = .Instructions, ops = {.Inspect, .Create, .Edit, .Local_Activate, .Reload, .Restart, .Evidence}, apply = .Reload},
	// Claude Code applies skills and subagents in existing folders by itself; CLAUDE.md,
	// commands and the project's .mcp.json only at start (claude_reload.odin: Restart).
	{harness = "claude", kind = .Skills, ops = {.Inspect, .Create, .Edit, .Local_Activate, .Verify, .Restart}, apply = .Live},
	{harness = "claude", kind = .Subagents, ops = {.Inspect, .Create, .Edit, .Local_Activate, .Verify, .Restart}, apply = .Live},
	{harness = "claude", kind = .Prompts, ops = {.Inspect, .Create, .Edit, .Local_Activate, .Restart, .Evidence}, apply = .Restart},
	{harness = "claude", kind = .Extensions, ops = {.Inspect, .Restart, .Evidence}, apply = .Restart, note = "plugins: Deckhand's own via --plugin-dir; enabledPlugins are the user's"},
	{harness = "claude", kind = .Mods, note = "Deckhand mods are not agent tools"},
	{harness = "claude", kind = .MCP, ops = {.Inspect, .Externally_Managed}, apply = .None, note = "a user MCP listing is not a connection test or a local disable switch"},
	{harness = "claude", kind = .Instructions, ops = {.Inspect, .Create, .Edit, .Local_Activate, .Restart, .Evidence}, apply = .Restart},
	// Codex: hooks and MCP per run (-c); skills and prompts from its home at start.
	{harness = "codex", kind = .Skills, ops = {.Inspect, .Create, .Edit, .Local_Activate, .Restart}, apply = .Restart},
	{harness = "codex", kind = .Subagents, ops = {.Inspect, .Local_Activate, .Restart}, apply = .Restart},
	{harness = "codex", kind = .Prompts, ops = {.Inspect, .Restart}, apply = .Restart},
	{harness = "codex", kind = .Extensions, note = "no extension mechanism"},
	{harness = "codex", kind = .Mods, note = "Deckhand mods are not agent tools"},
	{harness = "codex", kind = .MCP, ops = {.Inspect, .Externally_Managed}, apply = .None, note = "config.toml servers are the user's; Deckhand's own is per run"},
	{harness = "codex", kind = .Instructions, ops = {.Inspect, .Create, .Edit, .Local_Activate, .Restart}, apply = .Restart},
	// Antigravity mounts a shared profile. Copilot plugins are chosen per launch.
	{harness = "agy", kind = .Skills, ops = CAPS_INSPECT_RESTART, apply = .Restart, note = "agy uses one shared profile · the same in every project"},
	{harness = "agy", kind = .Subagents, ops = {.Inspect}, apply = .None, note = "agy uses one shared profile · the same in every project"},
	{harness = "agy", kind = .Prompts, apply = .None},
	{harness = "agy", kind = .Extensions, apply = .None},
	{harness = "agy", kind = .Mods, note = "Deckhand mods are not agent tools"},
	{harness = "agy", kind = .MCP, ops = {.Inspect, .Externally_Managed}, apply = .None},
	{harness = "agy", kind = .Instructions, ops = {.Inspect, .Create, .Edit, .Local_Activate, .Restart}, apply = .Restart},
	{harness = "copilot", kind = .Skills, ops = {.Inspect, .Local_Activate, .Restart}, apply = .Restart},
	{harness = "copilot", kind = .Subagents, ops = {.Inspect, .Local_Activate, .Restart}, apply = .Restart},
	{harness = "copilot", kind = .Prompts, apply = .None},
	{harness = "copilot", kind = .Extensions, apply = .None},
	{harness = "copilot", kind = .Mods, note = "Deckhand mods are not agent tools"},
	{harness = "copilot", kind = .MCP, ops = {.Inspect, .Externally_Managed}, apply = .None},
	{harness = "copilot", kind = .Instructions, ops = {.Inspect, .Create, .Edit, .Local_Activate, .Restart}, apply = .Restart, note = "native copilot-instructions.md files are read-only"},
}

// Adapters registered at run time (heap; tests and fixtures). Never persisted.
@(private = "file")
caps_registry: struct {
	mu:       sync.Mutex,
	adapters: [dynamic]Harness_Adapter,
	rows:     [dynamic]Harness_Capability_Row,
}

harness_adapter_id_ok :: proc(id: string) -> bool {
	if len(id) == 0 || len(id) > HARNESS_ADAPTER_ID_MAX do return false
	for c, i in transmute([]u8)id {
		ok := c >= 'a' && c <= 'z' || c >= '0' && c <= '9' || (i > 0 && (c == '-' || c == '_'))
		if !ok do return false
	}
	return true
}

// Adds an adapter and its rows (cloned). Refuses a built-in id, a duplicate, a bad id, a row
// for another harness and a row the matrix invariant refuses (harness_caps_row_problem).
harness_adapter_register :: proc(a: Harness_Adapter, rows: []Harness_Capability_Row) -> string {
	if !harness_adapter_id_ok(a.id) do return "invalid adapter id"
	for b in HARNESS_ADAPTERS_BUILTIN do if b.id == a.id do return "adapter id is built in"
	for r in rows {
		if r.harness != a.id do return "row for another harness"
		if p := harness_caps_row_problem(r); p != "" do return p
	}
	sync.guard(&caps_registry.mu)
	for b in caps_registry.adapters do if b.id == a.id do return "adapter already registered"
	if len(caps_registry.adapters) >= HARNESS_ADAPTER_MAX do return "too many adapters"
	h := runtime.heap_allocator()
	c := a
	c.builtin = false
	c.id = strings.clone(a.id, h)
	c.name = strings.clone(a.name, h)
	c.isolation_note = strings.clone(a.isolation_note, h)
	c.project_native = strings.clone(a.project_native, h)
	c.addition_file = strings.clone(a.addition_file, h)
	c.instruction_order = make([]Instruction_Layer_Kind, len(a.instruction_order), h)
	copy(c.instruction_order, a.instruction_order)
	c.native_files = make([]string, len(a.native_files), h)
	for f, i in a.native_files do c.native_files[i] = strings.clone(f, h)
	if caps_registry.adapters == nil do caps_registry.adapters = make([dynamic]Harness_Adapter, h)
	if caps_registry.rows == nil do caps_registry.rows = make([dynamic]Harness_Capability_Row, h)
	append(&caps_registry.adapters, c)
	for r in rows {
		rc := r
		rc.harness = c.id
		rc.note = strings.clone(r.note, h)
		rc.required_extension = strings.clone(r.required_extension, h)
		rc.required_extension_owner = strings.clone(r.required_extension_owner, h)
		append(&caps_registry.rows, rc)
	}
	return ""
}

harness_adapter_unregister :: proc(id: string) -> bool {
	sync.guard(&caps_registry.mu)
	h := runtime.heap_allocator()
	found := false
	for i := len(caps_registry.rows) - 1; i >= 0; i -= 1 {
		if caps_registry.rows[i].harness != id do continue
		delete(caps_registry.rows[i].note, h)
		delete(caps_registry.rows[i].required_extension, h)
		delete(caps_registry.rows[i].required_extension_owner, h)
		ordered_remove(&caps_registry.rows, i)
	}
	for a, i in caps_registry.adapters {
		if a.id != id do continue
		for f in a.native_files do delete(f, h)
		delete(a.native_files, h)
		delete(a.instruction_order, h)
		delete(a.project_native, h)
		delete(a.addition_file, h)
		delete(a.isolation_note, h)
		delete(a.name, h)
		ordered_remove(&caps_registry.adapters, i)
		delete(a.id, h) // after the row loop above compared against it
		found = true
		break
	}
	return found
}

// Every adapter, built-in first (a temp copy: a registered adapter's strings stay valid until
// it is unregistered).
harness_adapters :: proc(allocator := context.temp_allocator) -> []Harness_Adapter {
	out := make([dynamic]Harness_Adapter, 0, len(HARNESS_ADAPTERS_BUILTIN) + 4, allocator)
	for a in HARNESS_ADAPTERS_BUILTIN do append(&out, a)
	sync.guard(&caps_registry.mu)
	append(&out, ..caps_registry.adapters[:])
	return out[:]
}

harness_adapter_find :: proc(id: string) -> (Harness_Adapter, bool) {
	if h, ok := harness_from_id(id); ok do return HARNESS_SPECS[h].adapter, true
	sync.guard(&caps_registry.mu)
	for a in caps_registry.adapters do if a.id == id do return a, true
	return {}, false
}

// The rows of one adapter ("" = every adapter), built-in first.
harness_caps_rows :: proc(harness := "", allocator := context.temp_allocator) -> []Harness_Capability_Row {
	out := make([dynamic]Harness_Capability_Row, 0, len(HARNESS_CAPS_BUILTIN), allocator)
	for r in HARNESS_CAPS_BUILTIN do if harness == "" || r.harness == harness do append(&out, r)
	sync.guard(&caps_registry.mu)
	for r in caps_registry.rows do if harness == "" || r.harness == harness do append(&out, r)
	return out[:]
}

// A harness's row for a kind; a missing row is a row with no operation (unsupported).
harness_caps_row :: proc(harness: string, kind: Cap_Kind) -> (Harness_Capability_Row, bool) {
	for r in HARNESS_CAPS_BUILTIN do if r.harness == harness && r.kind == kind do return r, true
	sync.guard(&caps_registry.mu)
	for r in caps_registry.rows do if r.harness == harness && r.kind == kind do return r, true
	return {harness = harness, kind = kind}, false
}

// Why a row is not a valid matrix row ("" = valid). The invariants the screens rely on:
// an externally managed setting is never a Deckhand toggle or edit; a reload or restart
// operation names how changes apply; evidence needs something to observe; Mods are never an
// agent tool; every operation needs inspect.
harness_caps_row_problem :: proc(r: Harness_Capability_Row) -> string {
	if r.ops != {} && .Inspect not_in r.ops do return "an operation without inspect"
	if .Externally_Managed in r.ops {
		if r.ops & {.Create, .Edit, .Local_Activate, .Session_Select} != {} do return "an externally managed kind cannot be toggled or edited"
		if r.apply != .None do return "an externally managed kind is not applied by Deckhand"
	}
	if r.kind == .Mods && r.ops != {} do return "Deckhand mods are not agent tools"
	if r.ops & {.Local_Activate, .Session_Select} != {} && r.apply == .None do return "an activation without an apply timing"
	if r.apply == .Reload && .Reload not_in r.ops do return "reload timing without the reload operation"
	if r.apply == .Restart && .Restart not_in r.ops do return "restart timing without the restart operation"
	if r.required_extension_owner != "" && r.required_extension == "" do return "required_extension_owner without required_extension"
	return ""
}

// The matrix invariant (tests run it after every registration): each adapter has a valid,
// unique row per kind it lists and a known instruction order without repeats.
harness_caps_check :: proc() -> string {
	if p := harness_specs_check(); p != "" do return p
	for a in harness_adapters() {
		if !harness_adapter_id_ok(a.id) do return fmt.tprintf("adapter %q: invalid id", a.id)
		seen: bit_set[Instruction_Layer_Kind]
		for k in a.instruction_order {
			if k in seen do return fmt.tprintf("adapter %q: instruction layer %v repeated", a.id, k)
			seen += {k}
		}
		kinds: bit_set[Cap_Kind]
		for r in harness_caps_rows(a.id) {
			if r.kind in kinds do return fmt.tprintf("adapter %q: two rows for %v", a.id, r.kind)
			kinds += {r.kind}
			if p := harness_caps_row_problem(r); p != "" do return fmt.tprintf("adapter %q %v: %s", a.id, r.kind, p)
		}
	}
	for r in harness_caps_rows() {
		if _, ok := harness_adapter_find(r.harness); !ok do return fmt.tprintf("row for unknown adapter %q", r.harness)
	}
	return ""
}

harness_caps_write_ops :: proc(b: ^strings.Builder, ops: Cap_Ops) {
	strings.write_byte(b, '[')
	n := 0
	for op in Cap_Op {
		if op not_in ops do continue
		if n > 0 do strings.write_byte(b, ',')
		json_quote(b, CAP_OP_NAMES[op])
		n += 1
	}
	strings.write_byte(b, ']')
}

// ---- harness_capabilities ----

Harness_Capabilities :: struct {
	harness: string `cmd:"omit,red=bytes"`, // "" = every adapter
}

// One generic projection for every adapter (built in or registered): the same keys for each.
harness_capabilities_apply :: proc(c: Harness_Capabilities) -> (Result, bool) {
	want := strings.trim_space(c.harness)
	if want != "" {
		if _, ok := harness_adapter_find(want); !ok do return fail("unknown harness"), false
	}
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"ops":[`)
	for op, i in Cap_Op {
		if i > 0 do strings.write_byte(&b, ',')
		json_quote(&b, CAP_OP_NAMES[op])
	}
	strings.write_string(&b, `],"adapters":[`)
	n := 0
	for a in harness_adapters() {
		if want != "" && a.id != want do continue
		if n > 0 do strings.write_byte(&b, ',')
		n += 1
		strings.write_string(&b, `{"id":`); json_quote(&b, a.id)
		strings.write_string(&b, `,"name":`); json_quote(&b, a.name)
		strings.write_string(&b, `,"isolation_support":`); json_quote(&b, ISOLATION_SUPPORT_NAMES[a.isolation_support])
		strings.write_string(&b, `,"isolation_note":`); json_quote(&b, a.isolation_note)
		fmt.sbprintf(&b, `,"builtin":%v,"terminals":%v,"instruction_order":[`, a.builtin, a.terminals)
		for k, i in a.instruction_order {
			if i > 0 do strings.write_byte(&b, ',')
			json_quote(&b, INSTRUCTION_LAYER_KIND_NAMES[k])
		}
		strings.write_string(&b, `],"rows":[`)
		for k, i in Cap_Kind {
			r, _ := harness_caps_row(a.id, k)
			if i > 0 do strings.write_byte(&b, ',')
			strings.write_string(&b, `{"kind":`); json_quote(&b, CAP_KIND_NAMES[k])
			strings.write_string(&b, `,"ops":`); harness_caps_write_ops(&b, r.ops)
			strings.write_string(&b, `,"apply":`); json_quote(&b, CAP_APPLY_NAMES[r.apply])
			fmt.sbprintf(&b, `,"externally_managed":%v,"note":`, .Externally_Managed in r.ops)
			json_quote(&b, r.note)
			strings.write_byte(&b, '}')
		}
		strings.write_string(&b, "]}")
	}
	strings.write_string(&b, "]}")
	return {ok = true, data = strings.to_string(b)}, false
}
