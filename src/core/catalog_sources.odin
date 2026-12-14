package core

// The catalog's native sources (catalog_defs, tool_catalog.odin): definitions Deckhand finds in
// the harnesses' and its own places rather than in tool-catalog.json. Harness-specific by nature
// (pi's integration, Claude Code's user MCP list), so kept out of the generic resolver, which
// names no harness (w08_harness_test.odin's adapter proof).

import "core:fmt"
import "core:slice"
import "core:strings"

// The definitions Deckhand finds rather than the catalog holds (temp), one source per kind the
// shared skills do not cover: the bundled Crew subagent roles, Deckhand's optional pi extensions
// (their on/off is Settings' switch: the definition's default), installed Lua mods, the default
// Claude Code account's user MCP servers (Claude manages them: informational) and the shared
// AGENTS.md. Prompts have no native source: the catalog's own definitions carry them.
// The ids are a contract with the Tool Library (ui/deckhand/components/tools.lua): no catalog
// default toggle for "mcp:claude:<name>" (Claude Code manages it), and "extension:<name>" is
// switched with set_pi_extension{name} (its real on/off), never a catalog global.
catalog_native_defs :: proc() -> []Tool_Def {
	a := context.temp_allocator
	out := make([dynamic]Tool_Def, a)
	def :: proc(id, name, kind, owner, origin: string, default_on: bool, harnesses: ..string) -> Tool_Def {
		d := Tool_Def{id = id, name = name, kind = kind, owner = owner, origin = origin, review = "approved", default_on = default_on}
		d.harnesses = make([dynamic]string, context.temp_allocator)
		d.projects = make([dynamic]string, context.temp_allocator)
		d.models = make([dynamic]string, context.temp_allocator)
		append(&d.harnesses, ..harnesses)
		return d
	}
	for m in SUBAGENT_ROLES do append(&out, def(fmt.tprintf("subagent:%s", m.role), m.title, "subagents", "deckhand", "crew", true))
	for e in pi_integration_optional() {
		append(&out, def(fmt.tprintf("extension:%s", e.name), e.name, "extensions", "deckhand", "pi integration", e.on, "pi"))
	}
	for id, r in mod_host.mods {
		if r == nil || r.archived || !catalog_id_ok(id) do continue
		name, owner := id, "user"
		if r.has_approved {
			if r.approved.manifest.name != "" do name = r.approved.manifest.name
			if r.approved.manifest.created_by != "" do owner = r.approved.manifest.created_by
		}
		append(&out, def(fmt.tprintf("mod:%s", id), strings.clone(name, a), "mods", strings.clone(owner, a), "mods", r.has_approved && r.hold == .None))
	}
	if dir := claude_config_dir(); dir != "" {
		_, mcp, _ := claude_lists_of(dir)
		for m in mcp {
			if !catalog_id_ok(m.name) do continue
			append(&out, def(fmt.tprintf("mcp:claude:%s", m.name), m.name, "mcp", "claude", "claude user settings", true, "claude"))
		}
	}
	append(&out, def("instruction:shared", "Shared AGENTS.md", "instructions", "user", "instructions", true))
	// mods are listed in a stable order (the map's is not)
	slice.sort_by(out[:], proc(x, y: Tool_Def) -> bool {return x.id < y.id})
	return out[:]
}
