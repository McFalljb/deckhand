package uilua

// W10 control plane components (ui/deckhand/components: settings, instructions, tools,
// templates, agent_access) over the bundled package, as deck.view's control plane projections
// (core/ui_view.odin) shape them. Requirements (Release-Plan D06-D09, D16; W00 §3.5):
// - each renders a tree uiir_check accepts, in the desktop and the compact profile, with no
//   diagnostic, and the compact one is never wider than a phone;
// - Settings places every one of the registry's 71 rows (read from the registry's own source) in
//   exactly one of its grouped sections, its search finds each row by its label and each section by its
//   name, a narrower query never finds more (monotone, a subset), and Esc unwinds one layer at a time;
// - Settings › Instructions edits the shared AGENTS.md in the real editor: an interactive
//   ui.surface on the Document Service's document;
// - Instructions shows delivery (managed, native, excluded), freshness and conflicts; Tools the
//   resolution source, runtime state, Trace and Compare; Templates Live vs Pinned, local
//   overrides, Sync and the grouped Undo; Agent access Active, Paused and Suspended grants with
//   Pause, Resume, Narrow, Revoke and Undo group, and each control dispatches its command.

import "core:fmt"
import "core:os"
import "core:slice"
import "core:strings"
import "core:testing"
import "../uiir"

@(private = "file")
REGISTRY_SRC :: #directory + "/../core/settings_registry.odin"

@(private = "file")
W10_Row :: struct {
	id, section, card, label, hint, keywords, kind, command, ext: string,
	choices:                                                      [dynamic][2]string,
}

// The value of `key = "…"` (or `key = .Name`, lowercased) in one registry line ("" if none).
@(private = "file")
w10_field :: proc(line, key: string) -> string {
	i := strings.index(line, key)
	if i < 0 do return ""
	rest := line[i + len(key):]
	if strings.has_prefix(rest, "\"") {
		j := strings.index_byte(rest[1:], '"')
		return j < 0 ? "" : rest[1:j + 1]
	}
	if strings.has_prefix(rest, ".") {
		j := 1
		for j < len(rest) && (rest[j] == '_' || rest[j] >= 'a' && rest[j] <= 'z' || rest[j] >= 'A' && rest[j] <= 'Z') do j += 1
		return strings.to_lower(rest[1:j], context.temp_allocator)
	}
	return ""
}

// The SETTINGS rows, read from settings_registry.odin itself (temp).
@(private = "file")
w10_registry :: proc(t: ^testing.T) -> []W10_Row {
	data, err := os.read_entire_file(REGISTRY_SRC, context.temp_allocator)
	testing.expectf(t, err == nil, "reads %s", REGISTRY_SRC)
	text := string(data)
	start := strings.index(text, "SETTINGS := [?]Setting {")
	testing.expect(t, start >= 0, "the SETTINGS table")
	if start < 0 do return nil
	text = text[start:]
	text = text[:strings.index(text, "\n}\n")]
	rows := make([dynamic]W10_Row, context.temp_allocator)
	for line in strings.split_lines(text, context.temp_allocator) {
		l := strings.trim_space(line)
		if !strings.has_prefix(l, "{id = \"") do continue
		r := W10_Row{id = w10_field(l, "id = "), section = w10_field(l, "section = "), card = w10_field(l, "card = "),
			label = w10_field(l, "label = "), hint = w10_field(l, "hint = "), keywords = w10_field(l, "keywords = "),
			kind = w10_field(l, "kind = "), command = w10_field(l, "command = "), ext = w10_field(l, "ext = ")}
		r.choices = make([dynamic][2]string, context.temp_allocator)
		if c := strings.index(l, "choices = {"); c >= 0 {
			rest := l[c + len("choices = {"):]
			for strings.has_prefix(rest, "{\"") {
				a := rest[2:]
				q := strings.index_byte(a, '"')
				b := a[q + 4:] // `", "`
				q2 := strings.index_byte(b, '"')
				append(&r.choices, [2]string{a[:q], b[:q2]})
				rest = strings.trim_left(b[q2 + 2:], ", ") // `"}`
			}
		}
		append(&rows, r)
	}
	return rows[:]
}

// over: a row id -> its raw JSON value instead of the kind's default.
@(private = "file")
w10_settings_json :: proc(rows: []W10_Row, over: map[string]string = nil) -> string {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"theme":"graphite","appearance":"system","can_manage_tools":true,"count":%d,"items":[`, len(rows))
	for r, i in rows {
		if i > 0 do strings.write_byte(&b, ',')
		fmt.sbprintf(&b, `{{"id":%q,"section":%q,"card":%q,"label":%q,"hint":%q,"keywords":%q,"kind":%q,"command":%q,"ext":%q,"action":"","badge":"","this_mac_only":%v,"read_only":false,"choices":[`,
			r.id, r.section, r.card, r.label, r.hint, r.keywords, r.kind, r.command, r.ext, r.id == "control_token")
		for c, j in r.choices {
			if j > 0 do strings.write_byte(&b, ',')
			fmt.sbprintf(&b, `{{"action":%q,"name":%q}}`, c[0], c[1])
		}
		strings.write_byte(&b, ']')
		if v, has := over[r.id]; has {
			fmt.sbprintf(&b, `,"value":%s}}`, v)
			continue
		}
		switch r.kind {
		case "switch": strings.write_string(&b, `,"value":true`)
		case "choice": fmt.sbprintf(&b, `,"value":%q`, len(r.choices) > 0 ? strings.to_lower(r.choices[0][1], context.temp_allocator) : "")
		case "stepper": strings.write_string(&b, `,"value":13`)
		}
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, `],"sections":[{"id":"agents","name":"Harnesses & Accounts","keywords":"coding agents"}],`)
	strings.write_string(&b, `"looks":[{"id":"study06","name":"Study 06","theme":"deckhand.study06","action":"look_study06","current":false},{"id":"graphite","name":"Graphite","theme":"deckhand.graphite","action":"look_graphite","current":true},{"id":"warm","name":"Warm","theme":"deckhand.warm","action":"look_warm","current":false},{"id":"ghostty","name":"Ghostty","theme":"deckhand.ghostty","action":"look_ghostty","current":false}],`)
	strings.write_string(&b, `"harnesses":[{"id":"pi","name":"pi","installed":true,"version":"0.70.0","accounts":[]},{"id":"claude","name":"Claude Code","installed":true,"version":"2.1.0","accounts":["default","work"],"chosen":"work","plan":"max"},{"id":"codex","name":"Codex","installed":true,"signed_out":true,"accounts":["default"]},{"id":"agy","name":"Antigravity","installed":false,"accounts":[]},{"id":"copilot","name":"GitHub Copilot","installed":false,"accounts":[]}],`)
	strings.write_string(&b, `"machines":{"enabled":true,"items":[{"no":1,"name":"studio","status":"online","version":"0.25.0"}]},`)
	strings.write_string(&b, `"web":{"enabled":true,"listening":true,"failed":false,"pairing":true,"devices":[{"id":"d1","name":"Phone","linked":true}]},`)
	strings.write_string(&b, `"safety":{"permission_level":"strict","dial_mods":"strict","dial_atlas_memory":"balanced","dial_atlas_skills":"free","mods_paused":true},`)
	strings.write_string(&b, `"updates":{"current":"0.25.0","phase":"none","latest":"0.26.0","signed":true,"cannot":""}}`)
	return strings.to_string(b)
}

@(private = "file")
W10_TOOLS :: `{"actions":[],"kinds":["skills","subagents","prompts","extensions","mods","mcp","instructions"],
"adapters":[{"id":"pi","name":"pi"},{"id":"claude","name":"Claude Code"}],
"caps":[{"harness":"pi","kind":"skills","ops":["inspect","local_activate","reload"]},{"harness":"pi","kind":"subagents","ops":["local_activate"]},{"harness":"pi","kind":"extensions","ops":["local_activate"]},{"harness":"pi","kind":"mcp","ops":[]},{"harness":"claude","kind":"mcp","ops":["inspect","externally_managed"]},{"harness":"claude","kind":"skills","ops":["local_activate"]}],
"project":{"id":1,"label":"deckhand","harness":"pi"},
"catalog":{"error":"","items":[
 {"id":"skill:review","name":"review","kind":"skills","owner":"user","version":"3","locked":false,"assign":{"all":true,"on":1,"of":2},
  "global":{"on":true,"source":"global","workspace":"inherit","runtime":"configured","steps":[{"step":"definition","outcome":"global"},{"step":"global","outcome":"on"}]},
  "here":{"on":true,"source":"workspace","workspace":"on","runtime":"pending_reload","next_action":"reload the tab","steps":[{"step":"definition","outcome":"global"},{"step":"workspace","outcome":"on"}]}},
 {"id":"subagent:worker","name":"Worker","kind":"subagents","owner":"deckhand","locked":false,
  "global":{"on":true,"source":"global","workspace":"inherit","runtime":"configured","steps":[]},
  "here":{"on":true,"source":"template","workspace":"on","origin":"template:base","runtime":"confirmed_loaded","steps":[]}},
 {"id":"mcp:claude:github","name":"github","kind":"mcp","owner":"claude","locked":false,
  "global":{"on":true,"source":"global","workspace":"inherit","runtime":"configured","steps":[]},
  "here":{"on":false,"source":"external","workspace":"off","reason":"claude manages mcp itself","runtime":"externally_managed","steps":[]}},
 {"id":"extension:guardrails","name":"guardrails","kind":"extensions","owner":"deckhand","locked":false,
  "global":{"on":true,"source":"global","workspace":"inherit","runtime":"configured","steps":[]},
  "here":{"on":false,"source":"workspace","workspace":"off","runtime":"restart_required","steps":[]}},
 {"id":"mod:compact","name":"compact","kind":"mods","owner":"user","locked":true,
  "global":{"on":true,"source":"lock","workspace":"inherit","runtime":"configured","steps":[]},
  "here":{"on":true,"source":"lock","workspace":"inherit","runtime":"unavailable","steps":[]}},
 {"id":"prompt:fix","name":"fix","kind":"prompts","owner":"user","locked":false,
  "global":{"on":false,"source":"global","workspace":"inherit","runtime":"configured","steps":[]},
  "here":{"on":false,"source":"global","workspace":"inherit","runtime":"configured","steps":[]}},
 {"id":"skill:lint","name":"lint","kind":"skills","owner":"user","locked":false,
  "global":{"on":true,"source":"global","workspace":"inherit","runtime":"configured","steps":[]},
  "here":{"on":true,"source":"global","workspace":"inherit","runtime":"configured","steps":[]}}]},
"compare":{"workspaces":[{"project":1,"label":"deckhand"},{"project":2,"label":"harbor"}],"rows":[
 {"id":"skill:review","global_on":true,"differs":true,"cells":[{"on":true,"source":"workspace"},{"on":false,"source":"workspace"}]},
 {"id":"prompt:fix","global_on":false,"differs":false,"cells":[{"on":false,"source":"global"},{"on":false,"source":"global"}]}]},
"templates":{"error":"","items":[
 {"id":"base","rev":2,"name":"Base","harness":"pi","model":"anthropic/x","selections":[{"id":"skill:review","mode":"on"},{"id":"subagent:worker","mode":"on"}]},
 {"id":"lean","rev":1,"name":"Lean","harness":"claude","selections":[{"id":"mcp:claude:github","mode":"on"},{"id":"gone:x","mode":"on"},{"id":"skill:review","mode":"on"}]}],
 "links":[{"project":1,"label":"deckhand","template":"base","mode":"live","pinned_rev":0,"applied_rev":2,"overrides":[{"id":"skill:review","mode":"off"}],
  "preview":{"rev":2,"items":[{"id":"skill:review","mode":"on","status":"overridden_locally","reason":"a local choice"},{"id":"subagent:worker","mode":"on","status":"applies"},{"id":"mcp:claude:github","mode":"on","status":"unmanaged"},{"id":"gone:x","mode":"on","status":"missing"},{"id":"extension:guardrails","mode":"on","status":"blocked"}],"removed":[]}},
  {"project":2,"label":"harbor","template":"lean","mode":"pinned","pinned_rev":1,"applied_rev":1,"overrides":[],"preview":{"rev":1,"items":[],"removed":[]}}]},
"instructions":{"shared":{"doc":77,"path":"/shared/AGENTS.md","dirty":true,"present":true},"plans":[
 {"harness":"pi","apply":"reload","evidence":"fresh","change_id":12,"conflicts":[],"layers":[
  {"kind":"native_unmanaged","delivery":"native","reason":"unmanaged: the harness reads it itself","present":true,"name":"AGENTS.md"},
  {"kind":"shared","delivery":"managed","present":true,"name":"AGENTS.md"},
  {"kind":"harness_addition","delivery":"excluded","reason":"inherit: no harness addition","present":false,"name":"pi.md"}]},
 {"harness":"claude","apply":"restart","evidence":"stale","reason":"AGENTS.md changed on disk","change_id":0,"conflicts":["duplicate: AGENTS.md and CLAUDE.md"],"layers":[
  {"kind":"native_unmanaged","delivery":"native","present":true,"name":"CLAUDE.md"},
  {"kind":"shared","delivery":"excluded","reason":"the harness already reads the same text in CLAUDE.md","present":true,"name":"AGENTS.md"}]}],
 "unsupported":["copilot"]},
"undo":{"change_id":41,"area":"templates"}}`

@(private = "file")
W10_AGENTS :: `{"items":[],"access":{"error":"","propose_only":["mods"],"grants":[
 {"id":1,"harness":"claude","profile":"work","actions":["skill","mod_source"],"targets":[{"kind":"mod","id":"compact","label":"compact"}],"duration":"until_revoked","created_from":"ui_action","last_used_ts":100,"state":"active","groups":2,"undone_groups":0},
 {"id":2,"harness":"pi","profile":"default","actions":["theme"],"targets":[{"kind":"project","id":"1","label":"1"}],"duration":"session","last_used_ts":0,"state":"paused","groups":0},
 {"id":3,"harness":"codex","profile":"default","actions":["prompt","instruction"],"targets":[{"kind":"file","id":"","label":"a file on this Mac"}],"duration":"until_revoked","last_used_ts":5,"state":"suspended_breaker","groups":6,"undone_groups":3}],
 "groups":[{"id":10,"grant":1,"target":{"kind":"mod","id":"compact","label":"compact"},"commits":3,"state":"closed"}]}}`

@(private = "file")
w10_root :: proc(uses: ..string) -> string {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `return ui.component{id = "deckhand.root", render = function(p, st, ctx) return ui.column{key = "shell", grow = 1, `)
	for u in uses do fmt.sbprintf(&b, `ui.use(%q, {{key = %q}}), `, u, u)
	strings.write_string(&b, `ui.surface{key = "terminal", kind = "terminal", view = "tab:7", grow = 1}} end}`)
	return strings.to_string(b)
}

@(private = "file")
w10_start :: proc(t: ^testing.T, h: ^Host, pkg: ^Package, uses: ..string) -> bool {
	pkg^ = with_root(t, w10_root(..uses))
	host_init(h)
	h.view_rev = 1
	for v in FIXTURE_SMALL do assert(host_set_view(h, v[0], v[1]), v[0])
	assert(host_set_view(h, "settings", w10_settings_json(w10_registry(t))))
	assert(host_set_view(h, "tools", W10_TOOLS))
	assert(host_set_view(h, "agents", W10_AGENTS))
	assert(host_set_view(h, "client", `{"profile":"desktop","platform":"macos"}`))
	ok := host_reload(h, pkg)
	testing.expectf(t, ok, "the package loads: %v", h.diags[:])
	testing.expectf(t, len(h.diags) == 0, "no diagnostics: %v", h.diags[:])
	return ok
}

@(private = "file")
with_root :: proc(t: ^testing.T, src: string) -> Package {
	p: Package
	err := package_read_bundled(&p, UI_DIR)
	testing.expectf(t, err == "", "the bundled package reads: %s", err)
	for &x in p.files do if x.path == "deckhand/root.lua" {
		delete(x.source, p.files.allocator)
		x.source = strings.clone(src, p.files.allocator)
	}
	package_seal(&p)
	return p
}

// The first node with this key (0: none).
@(private = "file")
first_key :: proc(tr: ^uiir.Tree, key: string) -> u32 {
	for i in 1 ..< len(tr.nodes) do if uiir.str_get(tr, tr.nodes[i].key) == key do return u32(i)
	return 0
}

// Every node index with this key (temp).
@(private = "file")
keyed :: proc(tr: ^uiir.Tree, key: string) -> []u32 {
	out := make([dynamic]u32, context.temp_allocator)
	for i in 1 ..< len(tr.nodes) do if uiir.str_get(tr, tr.nodes[i].key) == key do append(&out, u32(i))
	return out[:]
}

@(private = "file")
under :: proc(tr: ^uiir.Tree, i: u32, ancestor: string) -> bool {
	for p := tr.nodes[i].parent; p != 0; p = tr.nodes[p].parent do if uiir.str_get(tr, tr.nodes[p].key) == ancestor do return true
	return false
}

// The node with key under an ancestor with key ancestor (0: none).
@(private = "file")
find_in :: proc(tr: ^uiir.Tree, ancestor, key: string) -> u32 {
	for i in keyed(tr, key) do if under(tr, i, ancestor) do return i
	return 0
}

// The texts of every node with this key under ancestor (sorted, temp).
@(private = "package")
texts_in :: proc(tr: ^uiir.Tree, ancestor, key: string) -> []string {
	out := make([dynamic]string, context.temp_allocator)
	for i in keyed(tr, key) do if ancestor == "" || under(tr, i, ancestor) do append(&out, uiir.str_get(tr, tr.nodes[i].text))
	slice.sort(out[:])
	return out[:]
}

@(private = "package")
has :: proc(list: []string, x: string) -> bool {
	for y in list do if y == x do return true
	return false
}

// The setting ids placed in a tree (temp).
@(private = "file")
placed :: proc(tr: ^uiir.Tree) -> map[string]int {
	out := make(map[string]int, context.temp_allocator)
	for i in 1 ..< len(tr.nodes) {
		k := uiir.str_get(tr, tr.nodes[i].key)
		// A section change releases the previous tree; keep the observed ids for the sweep.
		if strings.has_prefix(k, "setting:") do out[strings.clone(k[len("setting:"):], context.temp_allocator)] += 1
	}
	return out
}

// Presses the node (an intent runs and the trees update; a command is an effect).
@(private = "file")
press :: proc(t: ^testing.T, h: ^Host, p: u8, i: u32, what: string, event := "press", args := "") -> bool {
	if i == 0 {
		testing.expectf(t, false, "%s: no such node", what)
		return false
	}
	tr := &h.profiles[p].tree
	ok, err := host_event(h, p, tr.nodes[i].id, event, args)
	testing.expectf(t, ok, "%s: %s (node %d of %d, profile %d, active %v)", what, err, i, len(tr.nodes), p, h.profiles[p].has)
	host_update(h)
	return ok
}

@(private = "file")
effect_has :: proc(h: ^Host, parts: ..string) -> bool {
	outer: for e in h.effects {
		for p in parts do if !strings.contains(e.json, p) do continue outer
		return true
	}
	return false
}

// A compact tree is never wider than a phone: no fixed width over 360.
@(private = "file")
narrow_enough :: proc(t: ^testing.T, tr: ^uiir.Tree, what: string) {
	for i in 1 ..< len(tr.nodes) {
		n := tr.nodes[i]
		if n.layout.w.kind == .Fixed && n.layout.w.v > 360 {
			testing.expectf(t, false, "%s: %s is %v wide on a phone", what, uiir.str_get(tr, n.key), n.layout.w.v)
		}
	}
}

W10_COMPONENTS :: [?]string{"deckhand.settings", "deckhand.instructions", "deckhand.agent_setup", "deckhand.templates", "deckhand.agent_access"}

@(test)
w10_components_render_in_both_profiles :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	comps := W10_COMPONENTS
	if !w10_start(t, &h, &pkg, ..comps[:]) do return
	kinds := [?]uiir.Node_Kind{.Dialog, .Column, .Column, .Column, .Column}
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		testing.expectf(t, uiir.uiir_check(tr) == "", "profile %d: %s", p, uiir.uiir_check(tr))
		testing.expect(t, !h.profiles[p].recovery, "not the recovery tree")
		for c, i in W10_COMPONENTS {
			// ui.use places the component under a slot node of that key, its root taking the key too
			slot: u32
			for k in keyed(tr, c) do if tr.nodes[k].kind == .Slot { slot = k; break } // not the embedded Instructions inside Settings
			root := slot != 0 ? tr.nodes[slot].first_child : 0
			kind := p == PROFILE_COMPACT && c == "deckhand.agent_setup" ? uiir.Node_Kind.Scroll : kinds[i]
			testing.expectf(t, slot != 0 && tr.nodes[slot].kind == .Slot && root != 0 && tr.nodes[root].kind == kind && uiir.str_get(tr, tr.nodes[root].key) == c,
				"profile %d: %s renders its %v", p, c, kind)
		}
		term := first_key(tr, "terminal")
		testing.expect(t, term != 0 && tr.nodes[term].surface.kind == .Terminal, "the terminal is still there")
		if p == PROFILE_COMPACT do narrow_enough(t, tr, "compact")
	}
	testing.expectf(t, len(h.diags) == 0, "no diagnostics: %v", h.diags[:])
}

@(test)
w10_settings_sections_and_search :: proc(t: ^testing.T) {
	rows := w10_registry(t)
	testing.expect_value(t, len(rows), 71)
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	if !w10_start(t, &h, &pkg, "deckhand.settings") do return
	D :: PROFILE_DESKTOP
	SECTIONS := [?]string{"appearance", "inspector", "notifications", "browser", "harnesses", "instructions", "tools", "atlas", "jobs", "machines", "safety"}
	SUBPAGES := [?][2]string{
		{"appearance", "updates"}, {"appearance", "keyboard"}, {"appearance", "edit_ui"}, {"harnesses", "templates"},
		{"harnesses", "pi"}, {"harnesses", "claude"}, {"harnesses", "codex"}, {"harnesses", "agy"}, {"harnesses", "copilot"},
		{"harnesses", "overlays"}, {"atlas", "learning"}, {"machines", "web"}, {"safety", "agent_access"},
		{"safety", "confirmations"}, {"safety", "mods"},
	}
	// A direct Tool library request overrides the current page, not the next normal opening.
	initial := &h.profiles[D].tree
	testing.expect(t, has(texts_in(initial, "header", "breadcrumb"), "Settings / Instructions"))
	for target in ([]string{"pi_default_flags", "claude_default_flags", "codex_default_flags", "agy_default_flags", "copilot_default_flags", "machine_add", "machines"}) {
		w10_view(&h, "window", fmt.tprintf(`{{"request":{{"id":"settings:%s"}},"default_flags":{{}}}}`, target))
		row := first_key(initial, fmt.tprintf("setting:%s", target))
		testing.expectf(t, row != 0 && initial.nodes[row].style.bg != 0, "deep link highlights %s", target)
		if target != "machines" {
			field := target == "machine_add" ? "machine_name" : target
			testing.expectf(t, first_key(initial, fmt.tprintf("input:%s", field)) != 0, "%s is editable", target)
		}
	}
	w10_view(&h, "window", `{}`)
	w10_view(&h, "status", `{"focus_widget":"settings_crew"}`)
	testing.expect(t, has(texts_in(initial, "header", "breadcrumb"), "Settings / Tool library"))
	testing.expect(t, first_key(initial, "tool:subagent:worker") != 0 && first_key(initial, "tool:skill:review") == 0, "Crew deep link selects the Crew kind")
	w10_view(&h, "status", `{"focus_widget":"settings_tools"}`)
	testing.expect(t, has(texts_in(initial, "header", "breadcrumb"), "Settings / Tool library"))
	testing.expect(t, first_key(initial, "tool:skill:review") != 0, "the library opens all kinds")
	w10_view(&h, "status", `{"focus_widget":"settings"}`)
	testing.expect(t, has(texts_in(initial, "header", "breadcrumb"), "Settings / Instructions"))
	w10_view(&h, "status", `{"focus_widget":"settings_tools"}`)
	press(t, &h, D, find_in(initial, "rail", "section:atlas"), "go from direct tools to Atlas")
	testing.expect(t, effect_has(&h, `"action":"set_focus"`, `"widget":"settings"`))
	host_effects_clear(&h)
	w10_view(&h, "status", `{"focus_widget":"settings"}`)
	testing.expect(t, has(texts_in(initial, "header", "breadcrumb"), "Settings / Atlas"))
	// always: every row in exactly one section; sometimes: every section opens (the bespoke ones place their components)
	seen := make(map[string]int, context.temp_allocator)
	for sid in SECTIONS {
		tr := &h.profiles[D].tree
		if !press(t, &h, D, find_in(tr, "rail", fmt.tprintf("section:%s", sid)), sid) do continue
		tr = &h.profiles[D].tree
		testing.expectf(t, uiir.uiir_check(tr) == "", "%s: %s", sid, uiir.uiir_check(tr))
		tab := tr.nodes[find_in(tr, "rail", fmt.tprintf("section:%s", sid))]
		testing.expectf(t, .Selected in tab.flags, "%s is the selected section", sid)
		// Harnesses opens on one of its entries (pi) beside the list; the entries count below.
		if sid != "harnesses" do for id, n in placed(tr) do seen[id] += n
		switch sid {
		case "instructions", "tools":
			testing.expectf(t, first_key(tr, sid) != 0, "%s places its component", sid)
			if sid == "instructions" {
				testing.expect(t, effect_has(&h, `"action":"instruction_plan"`, `"project_id":1`))
				host_effects_clear(&h)
			}
		}
		for pair in SUBPAGES {
			if pair[0] != sid do continue
			id := pair[1]
			if !press(t, &h, D, find_in(tr, "content", fmt.tprintf("sub:%s", id)), id) do continue
			testing.expect_value(t, uiir.uiir_check(tr), "")
			for key, n in placed(tr) {
				if sid == "harnesses" do testing.expectf(t, strings.has_prefix(key, fmt.tprintf("%s_", id)), "%s belongs only on its own page, not %s", key, id)
				seen[key] += n
			}
			switch id {
			case "agent_access", "edit_ui", "templates", "policies", "overlays": testing.expectf(t, first_key(tr, id) != 0, "%s places its component", id)
			}
			// Harnesses entries change the details in place; there is no subpage to back out of.
			if sid == "harnesses" do testing.expectf(t, first_key(tr, "back") == 0, "%s has no back button", id)
			else do press(t, &h, D, first_key(tr, "back"), "back to section")
		}
	}
	testing.expectf(t, len(h.diags) == 0, "no diagnostics: %v", h.diags[:])
	for r in rows do testing.expectf(t, seen[r.id] == 1, "%s is in exactly one section (%d)", r.id, seen[r.id])
	testing.expect_value(t, len(seen), len(rows))

	search :: proc(t: ^testing.T, h: ^Host, q: string) -> map[string]int {
		tr := &h.profiles[D].tree
		press(t, h, D, first_key(tr, "search"), q, "change", fmt.tprintf(`{{"value":%q}}`, q))
		return placed(&h.profiles[D].tree)
	}
	// each row by its label (the row's own words), each section by its name
	for r in rows {
		label, _ := strings.replace_all(r.label, "…", "", context.temp_allocator)
		got := search(t, &h, label)
		testing.expectf(t, got[r.id] == 1, "searching %q finds %s", label, r.id)
	}
	names := [?]string{"Appearance", "Inspector", "Notifications", "Sessions & files", "Harnesses", "Instructions", "Tool library", "Atlas", "Job defaults", "Machines", "Safety"}
	for name, i in names {
		search(t, &h, name)
		testing.expectf(t, find_in(&h.profiles[D].tree, "results", fmt.tprintf("goto:%s", SECTIONS[i])) != 0, "searching %q finds its section", name)
	}
	for pair in SUBPAGES {
		search(t, &h, pair[1])
		testing.expectf(t, find_in(&h.profiles[D].tree, "results", fmt.tprintf("goto:%s", pair[1])) != 0, "search finds %s", pair[1])
	}
	for alias in ([]string{"crew", "skills"}) {
		search(t, &h, alias)
		testing.expectf(t, find_in(initial, "results", "goto:tools") != 0, "%s is part of the Tool library", alias)
	}
	// the empty query is no search: a section, and no results
	all := search(t, &h, "")
	testing.expect(t, first_key(&h.profiles[D].tree, "results") == 0, "no query: no results")
	_ = all
	// monotone: a narrower query finds a subset
	wide := search(t, &h, "claude")
	narrow := search(t, &h, "claude usage")
	testing.expect(t, len(narrow) > 0 && len(narrow) < len(wide), "a narrower query finds fewer")
	for id in narrow do testing.expectf(t, id in wide, "%s: a subset", id)
	none := search(t, &h, "zzqx-nothing")
	testing.expect_value(t, len(none), 0)
	testing.expect(t, find_in(&h.profiles[D].tree, "results", "none") != 0, "says nothing matches")
	// a row only this Mac's user may change says so
	search(t, &h, "control")
	testing.expect(t, has(texts_in(&h.profiles[D].tree, "setting:control_token", "here"), "Only you, at this Mac"), "control_token: this Mac only")

	// Esc unwinds one layer: the search, then Settings (the keyboard goes back)
	press(t, &h, D, first_key(&h.profiles[D].tree, "back"), "esc: the search")
	testing.expect(t, first_key(&h.profiles[D].tree, "results") == 0, "the search is gone")
	testing.expect_value(t, len(h.effects), 0)
	press(t, &h, D, find_in(initial, "deckhand.settings", "deckhand.settings"), "esc: Settings", "toggle")
	testing.expectf(t, effect_has(&h, `"action":"set_focus"`, `"widget":""`), "closing Settings gives the keyboard back: %v", h.effects[:])
	host_effects_clear(&h)

	// a switch dispatches its command with the opposite value
	press(t, &h, D, find_in(&h.profiles[D].tree, "rail", "section:appearance"), "appearance")
	settings_tree := &h.profiles[D].tree
	sw := find_in(settings_tree, "setting:reduce_motion", "control:reduce_motion")
	testing.expect(t, uiir.str_get(settings_tree, settings_tree.nodes[sw].sem.label) != "", "a named switch")
	press(t, &h, D, find_in(&h.profiles[D].tree, "setting:reduce_motion", "control:reduce_motion"), "reduce motion", "toggle")
	testing.expectf(t, effect_has(&h, `"action":"set_reduce_motion"`, `"on":false`), "the switch's command: %v", h.effects[:])

	// compact: the section list, then one section, never wider than a phone
	host_activate(&h, PROFILE_COMPACT)
	C :: PROFILE_COMPACT
	press(t, &h, C, first_key(&h.profiles[C].tree, "back"), "compact: back to the section list")
	testing.expect(t, first_key(&h.profiles[C].tree, "section:appearance") != 0, "the section list")
	for sid in SECTIONS {
		tr := &h.profiles[C].tree
		if !press(t, &h, C, find_in(tr, "content", fmt.tprintf("section:%s", sid)), sid) do continue
		tr = &h.profiles[C].tree
		testing.expectf(t, uiir.uiir_check(tr) == "", "compact %s: %s", sid, uiir.uiir_check(tr))
		narrow_enough(t, tr, sid)
		press(t, &h, C, first_key(tr, "back"), "compact: back")
	}
	testing.expectf(t, len(h.diags) == 0, "no diagnostics: %v", h.diags[:])
}

// Config files are a local request, not an editable path field. Two identical
// names in different scopes must open/create exactly the row the user picked.
@(test)
w10_settings_config_files :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	if !w10_start(t, &h, &pkg, "deckhand.settings") do return
	D :: PROFILE_DESKTOP
	tr := &h.profiles[D].tree
	w10_view(&h, "status", `{"focus_widget":"settings","current_session":7}`)
	press(t, &h, D, find_in(tr, "rail", "section:browser"), "Sessions & files")
	if !press(t, &h, D, first_key(tr, "config-list"), "browse config files") do return
	testing.expect(t, effect_has(&h, `"kind":"native"`, `"action":"settings_files"`))
	host_effects_clear(&h)
	w10_view(&h, "window", `{"last_result":{"command":"settings_files","ok":true,"data":{"session":7,"query":"","folder":"","items":[
		{"group":"pi (global)","label":"settings.json","path":"/pi/settings.json","op":"open"},
		{"group":"This project","label":"settings.json","path":"/project/.pi/settings.json","op":"create"},
		{"group":"This project","label":".pi","path":"/project/.pi","op":"folder"}]}}}`)
	for pair in ([][2]string{{"open", "/pi/settings.json"}, {"create", "/project/.pi/settings.json"}, {"folder", "/project/.pi"}}) {
		op, path := pair[0], pair[1]
		press(t, &h, D, first_key(tr, fmt.tprintf("config-%s", op)), op)
		testing.expect(t, effect_has(&h, `"action":"settings_files"`, fmt.tprintf(`"path":%q`, path), fmt.tprintf(`"op":%q`, op), `"session":7`))
		host_effects_clear(&h)
	}
	press(t, &h, D, first_key(tr, "search"), "filter loaded rows", "change", `{"value":"global settings"}`)
	testing.expect(t, first_key(tr, "config-open") != 0 && first_key(tr, "config-create") == 0 && len(h.effects) == 0)
	press(t, &h, D, first_key(tr, "config-search"), "search all files")
	testing.expect(t, effect_has(&h, `"action":"settings_files"`, `"query":"global settings"`))
	w10_view(&h, "status", `{"focus_widget":"settings","current_session":8}`)
	testing.expect(t, first_key(tr, "config-open") == 0, "never retarget a stale result")
	w10_view(&h, "window", `{"last_result":{"command":"settings_files","ok":true,"data":{"session":8,"needs_session":true,"query":"global settings","folder":"","items":[
		{"group":"pi (global)","label":"settings.json","path":"/pi/settings.json","op":"open"}]}}}`)
	open := first_key(tr, "config-open")
	testing.expect(t, open != 0 && .Disabled in tr.nodes[open].flags, "without a local session, browse only")
	delete(h.platform)
	h.platform = strings.clone("web")
	testing.expect(t, host_reload(&h, &pkg))
	press(t, &h, D, first_key(tr, "search"), "web search", "change", `{"value":"global settings"}`)
	testing.expect(t, first_key(tr, "results") != 0 && first_key(tr, "config-search") == 0, "no native file requests on the web")
	testing.expectf(t, len(h.diags) == 0, "no diagnostics: %v", h.diags[:])
}

// Settings › Instructions: the shared AGENTS.md in the real editor (the Document Service's document).
@(test)
w10_settings_edits_instructions_inline :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	if !w10_start(t, &h, &pkg, "deckhand.settings") do return
	press(t, &h, 0, find_in(&h.profiles[0].tree, "rail", "section:instructions"), "instructions")
	testing.expect(t, first_key(&h.profiles[0].tree, "shared-editor") == 0, "no editor until asked")
	press(t, &h, 0, find_in(&h.profiles[0].tree, "instructions", "edit"), "edit")
	tr := &h.profiles[0].tree
	testing.expect_value(t, uiir.uiir_check(tr), "")
	i := find_in(tr, "deckhand.settings", "shared-editor")
	testing.expect(t, i != 0, "the editor is inside Settings")
	if i == 0 do return
	n := tr.nodes[i]
	testing.expectf(t, n.kind == .Surface && n.surface.kind == .Editor && n.surface.view_kind == 2 && n.surface.view == 77 && .Mirror not_in n.flags,
		"an interactive editor surface on doc 77: %v", n.surface)
	testing.expect(t, has(texts_in(tr, "editor", "dirty"), "Unsaved"), "the dirty state shows")
	testing.expect(t, effect_has(&h, `"action":"open_file"`, `"path":"/shared/AGENTS.md"`, `"background":true`), "open in the background, not in the workspace")
	testing.expect(t, has(texts_in(tr, "editor", "context"), "/shared/AGENTS.md"), "desktop shows the editing context")
	press(t, &h, 0, find_in(tr, "editor", "save"), "save")
	testing.expectf(t, effect_has(&h, `"action":"instructions_finish"`, `"doc_id":77`, `"close":false`), "save: %v", h.effects[:])
	press(t, &h, 0, find_in(tr, "editor", "back"), "back")
	testing.expect(t, .Disabled in tr.nodes[find_in(tr, "confirm", "discard")].flags, "cannot discard changes made before Settings opened")
	press(t, &h, 0, find_in(tr, "confirm", "save"), "save before leaving")
	h.view_rev += 1
	assert(host_set_view(&h, "window", `{"last_result":{"seq":1,"command":"instructions_finish","ok":false,"error":"changed on disk"}}`))
	host_update(&h)
	testing.expect(t, first_key(tr, "shared-editor") != 0 && has(texts_in(tr, "editor", "error"), "changed on disk"), "a refused save leaves the same document open")
}

@(test)
w10_instructions_preview :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	if !w10_start(t, &h, &pkg, "deckhand.instructions") do return
	tr := &h.profiles[0].tree
	for layer, i in ([]string{"Read by pi itself", "Sent by Deckhand", "Not sent: Nothing extra is chosen"}) {
		testing.expectf(t, has(texts_in(tr, fmt.tprintf("layer:%d", i+1), "delivery"), layer), "pi layer %d: %s", i+1, layer)
	}
	for mode in ([]string{"inherit", "append", "replace"}) {
		press(t, &h, 0, find_in(tr, "mode:pi", mode), mode)
		testing.expect(t, effect_has(&h, `"action":"instructions_set"`, `"target":"pi"`, fmt.tprintf(`"mode":%q`, mode)))
	}
	testing.expect(t, has(texts_in(tr, "plan:pi", "freshness"), "Up to date"))
	testing.expect(t, first_key(tr, "unsupported") != 0 && find_in(tr, "plan:pi", "conflict:1") == 0)
	testing.expect_value(t, len(texts_in(tr, "plan:pi", "order")), 3)
	press(t, &h, 0, find_in(tr, "plan:pi", "undo"), "undo")
	testing.expect(t, effect_has(&h, `"action":"ledger_undo"`, `"change_id":12`))
	press(t, &h, 0, first_key(tr, "pick-harness"), "choose")
	press(t, &h, 0, first_key(tr, "harness:claude"), "Claude Code")
	testing.expect(t, effect_has(&h, `"action":"instruction_plan"`, `"harness":"claude"`, `"project_id":1`))
	testing.expect(t, has(texts_in(tr, "plan:claude", "freshness"), "Changed since written"))
	testing.expect(t, find_in(tr, "plan:claude", "conflict:1") != 0 && find_in(tr, "plan:claude", "undo") == 0)
	for n in tr.nodes do for word in ([]string{"native_unmanaged", "excluded", "fresh", "stale", "Inherit"}) {
		for text in ([]string{uiir.str_get(tr, n.text), uiir.str_get(tr, n.sem.label)}) do testing.expectf(t, !strings.contains(text, word), "%s: %s", word, text)
	}
	press(t, &h, 0, first_key(tr, "more"), "more")
	press(t, &h, 0, first_key(tr, "apply"), "apply")
	testing.expect(t, effect_has(&h, `"action":"instruction_plan"`, `"apply":true`, `"project_id":1`))
	w10_view(&h, "tools", `{"project":{"id":1,"label":"Harbor"},"instructions":{"project_files":[{"name":"CLAUDE.md","path":"/harbor/CLAUDE.md","present":false}],
		"plans":[{"harness":"claude","mode":"replace","reason":"the last apply failed: disk full","conflicts":["replace mode with no addition: the harness gets no shared rules"]}]}}`)
	testing.expect(t, has(texts_in(tr, "CLAUDE.md", "edit"), "Create"))
	testing.expect(t, has(texts_in(tr, "plan:claude", "why"), "Couldn’t write the plan: disk full"))
	testing.expect(t, has(texts_in(tr, "plan:claude", "conflict:1"), "Claude Code gets no shared rules because its file is empty."))
	press(t, &h, 0, find_in(tr, "CLAUDE.md", "edit"), "create")
	testing.expect(t, effect_has(&h, `"action":"create_file"`, `"path":"/harbor/CLAUDE.md"`))
	press(t, &h, 0, find_in(tr, "editor", "back"), "back")
	w10_view(&h, "tools", `{"project":{"id":1,"label":"Harbor"},"instructions":{"project_files":[{"name":"CLAUDE.md","path":"/harbor/CLAUDE.md","present":true}],
		"plans":[{"harness":"claude","reason":"the plan changed since it was applied"}]}}`)
	testing.expect(t, has(texts_in(tr, "CLAUDE.md", "edit"), "Edit"))
	testing.expect(t, has(texts_in(tr, "plan:claude", "why"), "The plan has changed since it was written."))
	host_activate(&h, PROFILE_COMPACT)
	compact := &h.profiles[PROFILE_COMPACT].tree
	modes := first_key(compact, "mode:claude")
	testing.expect(t, modes != 0, "mode selection on a phone")
	testing.expect_value(t, uiir.uiir_check(&h.profiles[1].tree), "")
}

// Adoption must preview the exact source and destination; only confirmation sends the digest.
@(test)
w10_native_adoption :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	if !w10_start(t, &h, &pkg, "deckhand.instructions", "deckhand.settings_skills") do return
	tr := &h.profiles[0].tree
	w10_view(&h, "tools", `{"instructions":{"plans":[{"harness":"pi","apply":"reload","evidence":"none","layers":[
		{"kind":"native_unmanaged","delivery":"native","name":"AGENTS.md","path":"/native/AGENTS.md","present":true}]}]}}`)
	w10_view(&h, "settings", `{"skills":[{"name":"review","source":"native","path":"/native/review"}]}`)
	w10_view(&h, "workspaces", `{"selected":1,"items":[{"id":1,"machine":0,"label":"Harbor","cwd":"/repo/one"},{"id":2,"machine":0,"label":"Boat","cwd":"/repo/two"},{"id":3,"machine":1,"label":"Remote","cwd":"/remote"}]}`)
	press(t, &h, 0, first_key(tr, "found"), "found files")
	press(t, &h, 0, find_in(tr, "native:1", "global"), "preview shared")
	testing.expect(t, effect_has(&h, `"action":"instructions_adopt"`, `"source_path":"/native/AGENTS.md"`, `"target":"global"`) && !effect_has(&h, `"expected_digest"`))
	w10_view(&h, "window", `{"last_result":{"seq":1,"command":"instructions_adopt","ok":true,"data":{"dry_run":true,"source_path":"/native/AGENTS.md","target":"global","dest_path":"/shared/AGENTS.md","digest":"text","conflict":true,"can_archive":true}}}`)
	testing.expect_value(t, find_in(tr, "native:1", "replace"), 0)
	testing.expect(t, find_in(tr, "native:1", "overwrite") != 0)
	archive := find_in(tr, "native:1", "archive")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[archive].sem.label), "Archive original (recommended)")
	for enabled in ([]bool{true, false}) {
		if !enabled do press(t, &h, 0, archive, "keep source", "toggle")
		host_effects_clear(&h)
		press(t, &h, 0, find_in(tr, "native:1", "confirm"), "confirm overwrite")
		testing.expect(t, effect_has(&h, `"target":"global"`, `"expected_digest":"text"`, fmt.tprintf(`"archive_source":%v`, enabled),
			fmt.tprintf(`"cleanup_symlinks":%v`, enabled)) && !effect_has(&h, `"mode"`))
	}
	host_effects_clear(&h)
	press(t, &h, 0, find_in(tr, "native:1", "cancel"), "cancel preview")
	testing.expect_value(t, find_in(tr, "native:1", "preview"), 0)
	testing.expect_value(t, len(h.effects), 0)
	press(t, &h, 0, find_in(tr, "native:1", "adopt"), "preview harness")
	testing.expect(t, effect_has(&h, `"action":"instructions_adopt"`, `"target":"pi"`) && !effect_has(&h, `"expected_digest"`))
	for mode, i in ([]string{"replace", "append"}) {
		w10_view(&h, "window", fmt.tprintf(`{{"last_result":{{"seq":%d,"command":"instructions_adopt","ok":true,"data":{{"dry_run":true,"source_path":"/native/AGENTS.md","target":"pi","dest_path":"/shared/pi.md","digest":"text","can_archive":false,"has_symlink_ancestor":%v}}}}}}`, i+2, i == 0))
		testing.expect(t, .Disabled in tr.nodes[find_in(tr, "native:1", "archive")].flags)
		reason := uiir.str_get(tr, tr.nodes[find_in(tr, "native:1", "archive-reason")].text)
		testing.expect(t, strings.contains(reason, i == 0 ? "symlinked folder" : "read-only"), reason)
		press(t, &h, 0, find_in(tr, "native:1", mode), mode)
		press(t, &h, 0, find_in(tr, "native:1", "confirm"), "confirm harness")
		testing.expect(t, effect_has(&h, `"target":"pi"`, fmt.tprintf(`"mode":%q`, mode), `"expected_digest":"text"`, `"archive_source":false`, `"cleanup_symlinks":false`))
	}
	host_effects_clear(&h)
	press(t, &h, 0, find_in(tr, "skill:1", "adopt"), "preview skill")
	testing.expect(t, effect_has(&h, `"action":"skill_adopt"`, `"source_path":"/native/review"`) && !effect_has(&h, `"expected_digest"`))
	w10_view(&h, "window", `{"last_result":{"seq":3,"command":"skill_adopt","ok":true,"data":{"dry_run":true,"source_path":"/native/review","slug":"review","digest":"before","conflict":true,"can_archive":true}}}`)
	testing.expect_value(t, find_in(tr, "skill:1", "confirm"), 0)
	press(t, &h, 0, find_in(tr, "skill:1", "adopt-name"), "pick name", "change", `{"value":"review-team"}`)
	press(t, &h, 0, find_in(tr, "skill:1", "preview-name"), "preview new name")
	testing.expect(t, effect_has(&h, `"action":"skill_adopt"`, `"name":"review-team"`) && !effect_has(&h, `"expected_digest"`))
	w10_view(&h, "window", `{"last_result":{"seq":4,"command":"skill_adopt","ok":true,"data":{"dry_run":true,"source_path":"/native/review","slug":"review-team","digest":"after","can_archive":true}}}`)
	testing.expect_value(t, find_in(tr, "skill:1", "project:3"), 0)
	press(t, &h, 0, find_in(tr, "skill:1", "only"), "current project")
	press(t, &h, 0, find_in(tr, "skill:1", "project:2"), "second project")
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[find_in(tr, "skill:1", "archive")].sem.label), "Archive original (recommended)")
	press(t, &h, 0, find_in(tr, "skill:1", "confirm"), "adopt skill")
	testing.expect(t, effect_has(&h, `"action":"skill_adopt"`, `"expected_digest":"after"`, `"name":"review-team"`, `"projects":"/repo/one,/repo/two"`, `"archive_source":true`, `"cleanup_symlinks":true`))
	for key in ([]string{"project:1", "project:2"}) do press(t, &h, 0, find_in(tr, "skill:1", key), "unselect project")
	testing.expect(t, .Disabled in tr.nodes[find_in(tr, "skill:1", "confirm")].flags, "empty selection is not consent to share globally")
	press(t, &h, 0, find_in(tr, "skill:1", "all-projects"), "all projects")
	press(t, &h, 0, find_in(tr, "skill:1", "archive"), "keep source", "toggle")
	press(t, &h, 0, find_in(tr, "skill:1", "confirm"), "all projects")
	testing.expect(t, effect_has(&h, `"expected_digest":"after"`, `"projects":""`, `"archive_source":false`, `"cleanup_symlinks":false`))
	w10_view(&h, "window", `{"last_result":{"seq":5,"command":"skill_adopt","ok":true,"data":{"dry_run":true,"source_path":"/native/review","slug":"review-team","digest":"changed","can_archive":false}}}`)
	testing.expect(t, .Disabled in tr.nodes[find_in(tr, "skill:1", "archive")].flags)
	press(t, &h, 0, find_in(tr, "skill:1", "confirm"), "copy only")
	testing.expect(t, effect_has(&h, `"expected_digest":"changed"`, `"archive_source":false`, `"cleanup_symlinks":false`))
	delete(h.platform)
	h.platform = strings.clone("web")
	w10_view(&h, "status", `{"host_name":"Studio","allowed":{"skill_write":true}}`)
	testing.expect(t, host_reload(&h, &pkg))
	press(t, &h, 0, first_key(tr, "found"), "found files")
	for section in ([]string{"native:1", "skill:1"}) {
		testing.expect(t, .Disabled in tr.nodes[find_in(tr, section, "adopt")].flags, section)
		testing.expect_value(t, find_in(tr, section, "confirm"), 0)
	}
	testing.expect(t, .Disabled in tr.nodes[find_in(tr, "native:1", "global")].flags)
	for comp in ([]string{"deckhand.instructions", "deckhand.settings_skills"}) do testing.expect(t, has(texts_in(tr, comp, "here"), "Edit at your Mac · Studio"))
	testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
}

@(test)
w10_tool_library :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	if !w10_start(t, &h, &pkg, "deckhand.project_settings") do return
	w10_view(&h, "status", `{"session_project":1,"allowed":{"set_project_memory_link":true}}`)
	tr := &h.profiles[0].tree
	for linked in ([]bool{false, true}) {
		w10_view(&h, "settings", fmt.tprintf(`{{"memory_projects":[{{"id":2,"label":"Harbor","linked":%v}}]}}`, linked))
		press(t, &h, 0, first_key(tr, "link:2"), "memory link", "toggle")
		testing.expect(t, effect_has(&h, `"action":"set_project_memory_link"`, `"project_id":1`, `"target_project_id":2`, fmt.tprintf(`"linked":%v`, !linked)))
	}
	w10_view(&h, "settings", w10_settings_json(w10_registry(t)))
	for id in ([]string{"skill:review", "subagent:worker", "mcp:claude:github", "extension:guardrails", "mod:compact", "prompt:fix"}) {
		testing.expectf(t, first_key(tr, fmt.tprintf("tool:%s", id)) != 0, "%s is listed", id)
	}
	runtime := texts_in(tr, "list", "runtime")
	for r in ([]string{"Reload to use", "Loaded", "Restart to use", "Not running here"}) do testing.expectf(t, has(runtime, r), "runtime %q: %v", r, runtime)
	for phrase in ([]string{"From setup Base", "Managed by Claude Code", "Deckhand itself", "Off in deckhand"}) {
		found := false
		for line in texts_in(tr, "list", "scope") do if strings.contains(line, phrase) do found = true
		testing.expectf(t, found, "%s", phrase)
	}
	for id in ([]string{"mcp:claude:github", "mod:compact"}) do testing.expect_value(t, first_key(tr, fmt.tprintf("switch:%s", id)), 0)
	press(t, &h, 0, first_key(tr, "show"), "filter")
	press(t, &h, 0, first_key(tr, "filter:On here"), "enabled only")
	testing.expect(t, first_key(tr, "tool:prompt:fix") == 0 && first_key(tr, "tool:skill:review") != 0)
	press(t, &h, 0, first_key(tr, "show"), "filter")
	press(t, &h, 0, first_key(tr, "filter:All"), "show all")
	press(t, &h, 0, first_key(tr, "switch:extension:guardrails"), "add", "toggle")
	testing.expect(t, effect_has(&h, `"action":"catalog_set_activations"`, `"1/extension:guardrails=inherit"`))
	press(t, &h, 0, first_key(tr, "options:skill:review"), "select review")
	press(t, &h, 0, find_in(tr, "actions", "inherit"), "inherit")
	testing.expect(t, effect_has(&h, `"1/skill:review=inherit"`))
	// Trace
	press(t, &h, 0, find_in(&h.profiles[0].tree, "actions", "trace"), "trace")
	tr = &h.profiles[0].tree
	testing.expect(t, find_in(tr, "trace", "global") != 0 && find_in(tr, "trace", "here") != 0, "the trace shows both resolutions")
	testing.expect(t, len(keyed(tr, "step:2")) >= 2, "with their steps")
	testing.expect(t, find_in(tr, "trace", "in:2") != 0, "and every workspace")
	press(t, &h, 0, first_key(tr, "library"), "open library")
	testing.expect(t, effect_has(&h, `"widget":"settings_tools"`))
	host_destroy(&h)
	package_destroy(&pkg)
	h, pkg = {}, {}
	if !w10_start(t, &h, &pkg, "deckhand.agent_setup") do return
	press(t, &h, 0, first_key(tr, "compare"), "compare")
	tr = &h.profiles[0].tree
	row := find_in(tr, "compare", "row:skill:review")
	testing.expect(t, row != 0 && .Selected in tr.nodes[row].flags, "a tool that differs stands out")
	testing.expect_value(t, first_key(tr, "row:prompt:fix"), 0)
	press(t, &h, 0, first_key(tr, "differences"), "all rows", "toggle")
	same := find_in(tr, "compare", "row:prompt:fix")
	testing.expect(t, same != 0 && .Selected not_in tr.nodes[same].flags, "one that does not, does not")
	press(t, &h, 0, first_key(tr, "library"), "library")
	// a kind filter: only that kind
	press(t, &h, 0, find_in(tr, "kinds", "kind:mcp"), "kind")
	tr = &h.profiles[0].tree
	n := 0
	for i in 1 ..< len(tr.nodes) do if strings.has_prefix(uiir.str_get(tr, tr.nodes[i].key), "tool:") do n += 1
	testing.expect_value(t, n, 1)
	// the Library: the global default and its lock
	press(t, &h, 0, find_in(tr, "kinds", "kind:all"), "all kinds")
	tr = &h.profiles[0].tree
	testing.expect(t, first_key(tr, "tool:prompt:fix") != 0, "the library lists every tool")
	press(t, &h, 0, first_key(tr, "tool:prompt:fix"), "prompt")
	press(t, &h, 0, first_key(tr, "all-projects"), "default")
	testing.expect(t, !effect_has(&h, `"action":"catalog_set_activations"`), "wait for confirmation")
	press(t, &h, 0, find_in(tr, "global-confirm", "apply"), "confirm")
	testing.expect(t, effect_has(&h, `"action":"catalog_set_activations"`, `"0/prompt:fix=on"`), "a global default")
	// a harness filter: what that harness can receive (claude: skills only of these)
	press(t, &h, 0, first_key(tr, "show"), "filters")
	press(t, &h, 0, find_in(&h.profiles[0].tree, "harnesses", "harness:claude"), "harness")
	tr = &h.profiles[0].tree
	testing.expect(t, first_key(tr, "tool:skill:review") != 0 && first_key(tr, "tool:extension:guardrails") == 0, "claude: skills, not pi extensions")
	host_activate(&h, PROFILE_COMPACT)
	testing.expect_value(t, uiir.uiir_check(&h.profiles[1].tree), "")
	narrow_enough(t, &h.profiles[1].tree, "tools")
}

// W10 R2 P2: a pi extension's global switch is set_pi_extension (User_Here): from a browser it is
// off with "At your Mac", as Settings' this_mac_only rows; at the Mac it works.
@(test)
w10_tools_extension_switch_is_this_mac_only :: proc(t: ^testing.T) {
	for platform in ([]string{"macos", "web"}) {
		pkg: Package
		h: Host
		if w10_start(t, &h, &pkg, "deckhand.agent_setup") {
			delete(h.platform)
			h.platform = strings.clone(platform)
			testing.expect(t, host_reload(&h, &pkg), "reload") // a new generation reads deck.view.client afresh
			press(t, &h, 0, first_key(&h.profiles[0].tree, "tool:extension:guardrails"), "extension")
			tr := &h.profiles[0].tree
			testing.expect_value(t, uiir.uiir_check(tr), "")
			sw := find_in(tr, "detail", "default")
			testing.expectf(t, sw != 0 && tr.nodes[sw].kind == .Toggle, "%s: the extension's switch", platform)
			web := platform == "web"
			if sw != 0 do testing.expectf(t, (.Disabled in tr.nodes[sw].flags) == web, "%s: disabled only from a browser", platform)
			testing.expectf(t, has(texts_in(tr, "deckhand.agent_setup", "here"), "At your Mac · Deckhand host") == web, "%s: the hint only from a browser", platform)
			if !web {
				press(t, &h, 0, sw, "switch", "toggle")
				testing.expectf(t, effect_has(&h, `"action":"set_pi_extension"`, `"name":"guardrails"`), "at the Mac the switch sends set_pi_extension: %v", h.effects[:])
			}
			press(t, &h, 0, first_key(tr, "tool:prompt:fix"), "prompt")
			other := find_in(tr, "detail", "all-projects")
			testing.expectf(t, other != 0 && (.Disabled in tr.nodes[other].flags) == web, "%s: assignment is Mac-only", platform)
		}
		host_destroy(&h)
		package_destroy(&pkg)
	}
}

@(test)
w10_setup_templates :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	if !w10_start(t, &h, &pkg, "deckhand.templates") do return
	tr := &h.profiles[0].tree
	testing.expect(t, has(texts_in(tr, "template:base", "link"), "Live"), "base is linked Live here")
	testing.expect(t, find_in(tr, "template:base", "overrides") != 0, "with a local override")
	status := texts_in(tr, "template:base", "status")
	for s in ([]string{"Applies", "Blocked", "Missing", "Overridden locally", "Unmanaged"}) do testing.expectf(t, has(status, s), "base: %q (%v)", s, status)
	// lean is not linked here: Live or Pinned, and a preview from the resolver
	testing.expect(t, find_in(tr, "template:lean", "link") == 0, "lean is not linked here")
	lean := texts_in(tr, "template:lean", "status")
	testing.expectf(t, has(lean, "Unmanaged") && has(lean, "Missing"), "lean's preview: %v", lean)
	press(t, &h, 0, find_in(tr, "template:lean", "pinned"), "pinned")
	testing.expectf(t, effect_has(&h, `"action":"setup_template_apply"`, `"mode":"pinned"`, `"template_id":"lean"`, `"project_id":1`), "pinned: %v", h.effects[:])
	press(t, &h, 0, find_in(&h.profiles[0].tree, "template:base", "sync"), "sync")
	testing.expect(t, effect_has(&h, `"action":"setup_template_sync"`, `"template_id":"base"`), "sync all Live")
	press(t, &h, 0, find_in(&h.profiles[0].tree, "template:base", "unlink"), "unlink")
	testing.expect(t, effect_has(&h, `"action":"setup_template_unlink"`, `"project_id":1`), "unlink")
	press(t, &h, 0, find_in(&h.profiles[0].tree, "deckhand.templates", "undo"), "undo")
	testing.expect(t, effect_has(&h, `"action":"ledger_undo"`, `"change_id":41`), "the grouped undo")
	testing.expect(t, first_key(&h.profiles[0].tree, "pending") != 0, "the context line counts changes waiting for a reload")
	// save this project's setup
	press(t, &h, 0, find_in(&h.profiles[0].tree, "deckhand.templates", "new"), "new")
	press(t, &h, 0, find_in(&h.profiles[0].tree, "editor", "name"), "name", "change", `{"value":"Harbor"}`)
	press(t, &h, 0, find_in(&h.profiles[0].tree, "editor", "save"), "save")
	testing.expectf(t, effect_has(&h, `"action":"setup_template_save"`, `"name":"Harbor"`, `"skill:review=on"`), "save: %v", h.effects[:])
	host_activate(&h, PROFILE_COMPACT)
	testing.expect_value(t, uiir.uiir_check(&h.profiles[1].tree), "")
}

@(test)
w10_agent_access :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	if !w10_start(t, &h, &pkg, "deckhand.agent_access") do return
	tr := &h.profiles[0].tree
	states := texts_in(tr, "deckhand.agent_access", "state")
	testing.expect(t, has(texts_in(tr, "grant:1", "used"), "Last use: Not reported"), "ignore epoch placeholder")
	for s in ([]string{"Active", "Paused", "Suspended"}) do testing.expectf(t, has(states, s), "%s grant: %v", s, states)
	testing.expect(t, find_in(tr, "grant:1", "pause") != 0 && find_in(tr, "grant:1", "resume") == 0, "active: Pause")
	testing.expect(t, find_in(tr, "grant:2", "resume") != 0 && find_in(tr, "grant:2", "pause") == 0, "paused: Resume")
	testing.expect(t, find_in(tr, "grant:3", "resume") != 0 && find_in(tr, "grant:3", "breaker") != 0, "suspended: why, and Resume")
	for g in 1 ..= 3 do testing.expectf(t, find_in(tr, fmt.tprintf("grant:%d", g), "revoke") != 0, "grant %d: Revoke", g)
	testing.expect(t, has(texts_in(tr, "grant:3", "where"), "Where: file a file on this Mac"), "a file target without its path")
	press(t, &h, 0, find_in(tr, "grant:1", "pause"), "pause")
	testing.expect(t, effect_has(&h, `"action":"grant_pause"`, `"id":1`), "pause")
	press(t, &h, 0, find_in(&h.profiles[0].tree, "grant:3", "resume"), "resume")
	testing.expect(t, effect_has(&h, `"action":"grant_resume"`, `"id":3`), "resume")
	press(t, &h, 0, find_in(&h.profiles[0].tree, "grant:2", "revoke"), "revoke")
	testing.expect(t, effect_has(&h, `"action":"grant_revoke"`, `"id":2`), "revoke")
	press(t, &h, 0, find_in(&h.profiles[0].tree, "group:10", "undo"), "undo group")
	testing.expect(t, effect_has(&h, `"action":"grant_undo_group"`, `"group":10`), "undo group")
	press(t, &h, 0, find_in(&h.profiles[0].tree, "grant:1", "narrow"), "narrow")
	press(t, &h, 0, find_in(&h.profiles[0].tree, "grant:1", "drop:skill"), "drop skill")
	testing.expectf(t, effect_has(&h, `"action":"grant_narrow"`, `"actions":["mod_source"]`), "narrow to a subset: %v", h.effects[:])
	// a new grant: chosen actions, this project, until revoked, from the UI
	press(t, &h, 0, first_key(&h.profiles[0].tree, "new"), "new")
	press(t, &h, 0, find_in(&h.profiles[0].tree, "create", "action:theme"), "theme", "toggle")
	press(t, &h, 0, find_in(&h.profiles[0].tree, "create", "grant"), "grant")
	testing.expectf(t, effect_has(&h, `"action":"grant_create"`, `"actions":["theme"]`, `"targets":["project:1"]`, `"created_from":"ui_action"`), "create: %v", h.effects[:])
	host_activate(&h, PROFILE_COMPACT)
	testing.expect_value(t, uiir.uiir_check(&h.profiles[1].tree), "")
}

// A view replaced (the core sent it again) and the trees rendered over it.
@(private = "file")
w10_view :: proc(h: ^Host, selector, text: string) {
	h.view_rev += 1
	assert(host_set_view(h, selector, text), selector)
	host_update(h)
}

// The last effect that names this action (its JSON; "" if none).
@(private = "file")
effect_of :: proc(h: ^Host, action: string) -> string {
	key := fmt.tprintf(`"action":%q`, action)
	for i := len(h.effects) - 1; i >= 0; i -= 1 do if strings.contains(h.effects[i].json, key) do return h.effects[i].json
	return ""
}

// Edit keeps the template's own setup: its selections and model, whatever project is focused
// (none, or one that does not follow it); only a new template takes this project's own choices
// (its workspace and template entries, on and off), never what is merely on by default.
@(test)
w10_template_edit_keeps_its_own_setup :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	if !w10_start(t, &h, &pkg, "deckhand.templates") do return
	// another project's template, edited from this one: its selections, not this project's
	press(t, &h, 0, find_in(&h.profiles[0].tree, "template:lean", "edit"), "edit lean")
	press(t, &h, 0, find_in(&h.profiles[0].tree, "editor", "save"), "save lean")
	lean := effect_of(&h, "setup_template_save")
	testing.expectf(t, strings.contains(lean, `"id":"lean"`) && strings.contains(lean, `"selections":["mcp:claude:github=on","gone:x=on","skill:review=on"]`), "lean keeps its selections: %s", lean)
	testing.expectf(t, !strings.contains(lean, "subagent:worker") && !strings.contains(lean, "skill:lint"), "nothing of this project's: %s", lean)
	host_effects_clear(&h)
	press(t, &h, 0, find_in(&h.profiles[0].tree, "editor", "cancel"), "cancel")

	// no project focused: rename Base; its selections and model stay
	none, _ := strings.replace(W10_TOOLS, `"project":{"id":1,"label":"deckhand","harness":"pi"}`, `"project":null`, 1, context.temp_allocator)
	w10_view(&h, "tools", none)
	press(t, &h, 0, find_in(&h.profiles[0].tree, "template:base", "edit"), "edit base")
	press(t, &h, 0, find_in(&h.profiles[0].tree, "editor", "name"), "name", "change", `{"value":"Base 2"}`)
	press(t, &h, 0, find_in(&h.profiles[0].tree, "editor", "save"), "save base")
	base := effect_of(&h, "setup_template_save")
	testing.expectf(t, strings.contains(base, `"id":"base"`) && strings.contains(base, `"name":"Base 2"`) && strings.contains(base, `"model":"anthropic/x"`) &&
		strings.contains(base, `"selections":["skill:review=on","subagent:worker=on"]`), "base keeps its selections and model: %s", base)
	host_effects_clear(&h)
	press(t, &h, 0, find_in(&h.profiles[0].tree, "editor", "cancel"), "cancel")

	// a new template from this project: its own choices, never what is only on by default
	w10_view(&h, "tools", W10_TOOLS)
	press(t, &h, 0, find_in(&h.profiles[0].tree, "deckhand.templates", "new"), "new")
	press(t, &h, 0, find_in(&h.profiles[0].tree, "editor", "name"), "name", "change", `{"value":"Harbor"}`)
	press(t, &h, 0, find_in(&h.profiles[0].tree, "editor", "save"), "save new")
	fresh := effect_of(&h, "setup_template_save")
	testing.expectf(t, strings.contains(fresh, `"selections":["skill:review=on","subagent:worker=on","extension:guardrails=off"]`), "this project's own choices: %s", fresh)
	testing.expectf(t, !strings.contains(fresh, `"id":`) && !strings.contains(fresh, "skill:lint") && !strings.contains(fresh, "mod:compact"), "a new one, without the defaults: %s", fresh)
}

// The jobs kill switch: on is jobs_pause, off is jobs_resume (neither takes an `on`).
@(test)
w10_settings_jobs_kill_switch :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	if !w10_start(t, &h, &pkg, "deckhand.settings") do return
	rows := w10_registry(t)
	press(t, &h, 0, find_in(&h.profiles[0].tree, "rail", "section:jobs"), "Job defaults")
	for paused in ([]bool{true, false}) {
		over := make(map[string]string, context.temp_allocator)
		over["jobs_paused"] = paused ? "true" : "false"
		w10_view(&h, "settings", w10_settings_json(rows, over))
		host_effects_clear(&h)
		press(t, &h, 0, find_in(&h.profiles[0].tree, "setting:jobs_paused", "control:jobs_paused"), "pause all jobs", "toggle")
		want := paused ? "jobs_resume" : "jobs_pause"
		e := effect_of(&h, want)
		testing.expectf(t, e != "" && !strings.contains(e, `"on"`), "paused=%v: %s with no on: %v", paused, want, h.effects[:])
	}
}

// Terminal text: 0 (the look's) or 9-28 points, so the stepper goes 0 <-> 9 and stops at 28.
@(test)
w10_settings_terminal_text_steps :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	if !w10_start(t, &h, &pkg, "deckhand.settings") do return
	rows := w10_registry(t)
	press(t, &h, 0, find_in(&h.profiles[0].tree, "rail", "section:appearance"), "appearance")
	// value -> what − and + send (-1: disabled)
	CASES := [?][3]int{{0, -1, 9}, {9, 0, 10}, {13, 12, 14}, {28, 27, -1}}
	for c in CASES {
		over := make(map[string]string, context.temp_allocator)
		over["term_text"] = fmt.tprintf("%d", c[0])
		w10_view(&h, "settings", w10_settings_json(rows, over))
		for b, k in ([]string{"less", "more"}) {
			tr := &h.profiles[0].tree
			i := find_in(tr, "control:term_text", b)
			testing.expectf(t, i != 0, "%d: %s", c[0], b)
			if i == 0 do continue
			if c[k + 1] < 0 {
				testing.expectf(t, .Disabled in tr.nodes[i].flags, "%d: %s is disabled", c[0], b)
				continue
			}
			host_effects_clear(&h)
			press(t, &h, 0, i, b)
			e := effect_of(&h, "set_terminal_text_size")
			testing.expectf(t, strings.contains(e, fmt.tprintf(`"pt":%d}`, c[k + 1])), "%d %s: pt %d (%s)", c[0], b, c[k + 1], e)
		}
	}
}

// Native catalog tools: Claude Code's MCP servers are Claude's (no global toggle); a pi
// extension's switch is set_pi_extension, showing the extension's real state (Settings').
@(test)
w10_tool_library_native_controls :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	if !w10_start(t, &h, &pkg, "deckhand.agent_setup") do return
	over := make(map[string]string, context.temp_allocator)
	over["pi_ext_guardrails"] = "false"
	w10_view(&h, "settings", w10_settings_json(w10_registry(t), over))
	press(t, &h, 0, first_key(&h.profiles[0].tree, "tool:mcp:claude:github"), "Claude MCP")
	tr := &h.profiles[0].tree
	testing.expect(t, find_in(tr, "detail", "default") == 0, "no global toggle for Claude's MCP server")
	testing.expect(t, find_in(tr, "detail", "external") != 0, "it says Claude Code manages it")
	press(t, &h, 0, first_key(tr, "tool:extension:guardrails"), "extension")
	g := find_in(tr, "detail", "default")
	testing.expect(t, g != 0 && .Selected not_in tr.nodes[g].flags, "guardrails shows Settings' state (off), not the catalog default (on)")
	host_effects_clear(&h)
	press(t, &h, 0, g, "guardrails", "toggle")
	e := effect_of(&h, "set_pi_extension")
	testing.expectf(t, strings.contains(e, `"name":"guardrails"`) && strings.contains(e, `"on":true`) && effect_of(&h, "catalog_set_activations") == "", "set_pi_extension: %v", h.effects[:])
	press(t, &h, 0, first_key(tr, "tool:prompt:fix"), "prompt")
	press(t, &h, 0, first_key(tr, "all-projects"), "default")
	testing.expect(t, has(texts_in(tr, "global-confirm", "impact"), "Projects you turned on will follow the default. New projects will start with this tool on."))
	press(t, &h, 0, find_in(tr, "global-confirm", "apply"), "confirm")
	testing.expect(t, effect_has(&h, `"action":"catalog_set_activations"`, `"0/prompt:fix=on"`), "a catalog global")
}

// Compare is an entry point into the same Settings dialog, not a second dialog.
@(test)
agent_setup_navigation :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	host_init(&h)
	h.view_rev = 1
	assert(host_set_view(&h, "status", `{"left_tab":"inventory"}`))
	if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
	p :: PROFILE_DESKTOP
	tr := &h.profiles[p].tree
	testing.expect(t, waveb_find(tr, "overview") != 0, "opens Compare")
	waveb_fire(t, &h, p, "section:appearance", "press", "", `"widget":"settings"`)
	testing.expect(t, effect_has(&h, `"action":"set_left_tab"`, `"tab":"sessions"`))
	w10_view(&h, "status", `{"left_tab":"sessions","focus_widget":"settings"}`)
	testing.expect(t, has(texts_in(tr, "header", "breadcrumb"), "Settings / Appearance"))
	waveb_fire(t, &h, p, "done", "press", "", `"action":"set_focus"`, `"widget":""`)
	w10_view(&h, "status", `{"left_tab":"sessions"}`)
	testing.expect(t, waveb_find(tr, "deckhand.settings") == 0 && len(h.diags) == 0)
	// Even if a direct section request takes priority, Done must leave inventory.
	w10_view(&h, "status", `{"left_tab":"inventory","focus_widget":"settings_tools"}`)
	waveb_fire(t, &h, p, "done", "press", "", `"action":"set_focus"`, `"widget":""`)
	testing.expect(t, effect_has(&h, `"action":"set_left_tab"`, `"tab":"sessions"`))
}

// The workspace in the inspector, not the active session, owns every override.
@(test)
workspace_inventory_management :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	if !w10_start(t, &h, &pkg, "deckhand.agent_setup") do return
	w10_view(&h, "workspaces", `{"items":[{"id":1,"label":"deckhand"},{"id":2,"label":"harbor"}]}`)
	w10_view(&h, "status", `{"left_tab":"inventory"}`)
	tr := &h.profiles[0].tree
	for key in ([]string{"ws:2", "choose", "choice:skill:review", "filter:Overrides"}) {
		press(t, &h, 0, first_key(tr, key), key)
	}
	testing.expect(t, .Selected in tr.nodes[first_key(tr, "ws:2")].flags, "picked project survives filtering")
	cell := find_in(tr, "row:skill:review", "ws:2")
	press(t, &h, 0, cell, "inspect harbor")
	testing.expect(t, first_key(tr, "ws:1") == 0 && first_key(tr, "ws:2") != 0, "cell pins only harbor")
	press(t, &h, 0, first_key(tr, "ws:2"), "turn on for harbor")
	press(t, &h, 0, first_key(tr, "save-projects"), "save")
	testing.expect(t, effect_has(&h, `"action":"catalog_set_activations"`, `"changes":["2/skill:review=inherit"]`), "only the selected workspace")
	testing.expectf(t, len(h.diags) == 0, "no diagnostics: %v", h.diags[:])
}

// Sharing is an explicit, local assignment. An empty checklist is not the
// unrestricted preset, and a profile edit must save its other changes with it.
@(test)
w10_tool_sharing :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	if !w10_start(t, &h, &pkg, "deckhand.tool_editor") do return
	w10_view(&h, "workspaces", `{"selected":1,"items":[
		{"id":1,"label":"Harbor","cwd":"/harbor","machine":0},{"id":2,"label":"Dock","cwd":"/dock","machine":0},
		{"id":3,"label":"Chats","cwd":"/chat","group":"chats","machine":0},{"id":4,"label":"Remote","cwd":"/remote","machine":1},
		{"id":5,"label":"Gone","cwd":"/gone","missing":true,"machine":0},
		{"id":6,"label":"Branch","cwd":"/branch","machine":0}]}`)
	w10_view(&h, "window", `{"last_result":{"seq":1,"command":"skill_list","ok":true,"data":{"edit":{"name":"check","path":"/skills/check/SKILL.md","version":3,"hash":"original","description":"Test","text":"Steps","harnesses":["pi"],"projects":["/old"],"project_roots":{"/branch":"/harbor"}}}}}`)
	tr := &h.profiles[0].tree
	testing.expect(t, .No_Dismiss in tr.nodes[find_in(tr, "deckhand.tool_editor", "deckhand.tool_editor")].flags && first_key(tr, "close") == 0, "protect skill drafts")
	testing.expect(t, first_key(tr, "dialog_close") != 0, "guarded exit in the editor header")
	if !press(t, &h, 0, first_key(tr, "sharing"), "skill sharing") do return
	for key in ([]string{"project:3", "project:4", "project:5", "project:6"}) do testing.expectf(t, first_key(tr, key) == 0, "%s is not a distinct local project", key)
	press(t, &h, 0, first_key(tr, "unavailable:1"), "remove moved project")
	testing.expect(t, .Disabled in tr.nodes[first_key(tr, "tool-save")].flags, "removing the last project cannot enable all")
	press(t, &h, 0, first_key(tr, "project-search"), "search", "change", `{"value":"HRB"}`)
	testing.expect(t, first_key(tr, "project:2") == 0, "search narrows the list")
	press(t, &h, 0, first_key(tr, "project:1"), "Harbor")
	testing.expect(t, .Selected in tr.nodes[first_key(tr, "project:1")].flags, "Harbor selected")
	press(t, &h, 0, first_key(tr, "project-search"), "clear", "change", `{"value":""}`)
	press(t, &h, 0, first_key(tr, "project:2"), "Dock")
	testing.expect(t, .Selected in tr.nodes[first_key(tr, "project:1")].flags, "Harbor still selected")
	press(t, &h, 0, first_key(tr, "share:pi"), "remove last harness")
	testing.expect(t, .Disabled in tr.nodes[first_key(tr, "tool-save")].flags, "last harness cannot enable all")
	press(t, &h, 0, first_key(tr, "share:codex"), "Codex")
	testing.expect_value(t, len(h.effects), 0)
	press(t, &h, 0, first_key(tr, "tool-save"), "save scope")
	testing.expectf(t, effect_has(&h, `"action":"skill_set_scope"`, `"expected_version":3`, `"expected_hash":"original"`, `"expected_path":"/skills/check/SKILL.md"`, `"name":"check"`, `"projects":"/harbor,/dock"`, `"harnesses":"codex"`), "skill scope: %v", h.effects[:])
	w10_view(&h, "window", `{"last_result":{"seq":2,"command":"skill_set_scope","ok":true,"data":{"name":"check","version":4,"hash":"updated"}}}`)
	press(t, &h, 0, first_key(tr, "prompt"), "skill")
	press(t, &h, 0, first_key(tr, "tool-source"), "edit", "change", `{"value":"More"}`)
	testing.expect(t, .Disabled in tr.nodes[first_key(tr, "sharing")].flags, "save text before a separate scope mutation")
	press(t, &h, 0, first_key(tr, "tool-save"), "save skill")
	testing.expect(t, effect_has(&h, `"action":"skill_write"`, `"name":"check"`, `"description":"Test"`, `"expected_version":4`, `"expected_hash":"updated"`, `"body":"More"`))
	w10_view(&h, "window", `{"last_result":{"seq":3,"command":"subagent_profiles_get","ok":true,"data":{"edit":{"role":"pilot","scope":"global","path":"/agents/pilot.md","hash":"agent","text":"Run","harnesses":["pi"],"projects":["/dock"]}}}}`)
	press(t, &h, 0, first_key(tr, "tool-source"), "edit", "change", `{"value":"Review"}`)
	for key in ([]string{"sharing", "project:1", "all", "tool-save"}) do press(t, &h, 0, first_key(tr, key), key)
	testing.expectf(t, effect_has(&h, `"action":"subagent_profile_set"`, `"expected_hash":"agent"`, `"expected_path":"/agents/pilot.md"`, `"text":"Review"`, `"projects":["/dock","/harbor"]`, `"harnesses":[""]`), "profile patch: %v", h.effects[:])
	w10_view(&h, "window", `{"last_result":{"seq":4,"command":"subagent_profiles_get","ok":true,"data":{"edit":{"role":"pilot","scope":"project","project_cwd":"/dock","path":"/dock/.deckhand/agents/pilot.md","hash":"local","text":"Run"}}}}`)
	press(t, &h, 0, first_key(tr, "sharing"), "local profile")
	testing.expect(t, first_key(tr, "all-projects") == 0 && first_key(tr, "project:1") == 0, "a project file cannot be shared elsewhere")
	w10_view(&h, "window", `{"last_result":{"seq":5,"command":"skill_list","ok":true,"data":{"edit":{"name":"check","path":"/skills/check/SKILL.md","version":6,"hash":"broken","description":"Test","text":"Steps","scope_invalid":true,"harnesses":[],"projects":[]}}}}`)
	for key in ([]string{"sharing", "all-projects"}) do press(t, &h, 0, first_key(tr, key), key)
	testing.expect(t, .Disabled in tr.nodes[first_key(tr, "tool-save")].flags, "an unreadable scope requires both choices")
	for key in ([]string{"all", "tool-save"}) do press(t, &h, 0, first_key(tr, key), key)
	testing.expect(t, effect_has(&h, `"action":"skill_set_scope"`, `"expected_version":6`, `"projects":""`, `"harnesses":""`), "explicit global scope")
	w10_view(&h, "window", `{"last_result":{"seq":6,"command":"skill_set_scope","ok":false,"error":"changed on disk"}}`)
	testing.expect(t, first_key(tr, "sharing-panel") != 0 && has(texts_in(tr, "editor", "error"), "changed on disk"), "a conflict retains the draft on Sharing")
	w10_view(&h, "window", `{"last_result":{"seq":7,"command":"skill_list","ok":true,"data":{"edit":{"name":"check","path":"/skills/check/SKILL.md","version":7,"text":"Last good"}}}}`)
	w10_view(&h, "window", `{"last_result":{"seq":8,"command":"skill_list","ok":false,"error":"read failed","data":{"edit":{"path":"/skills/check/SKILL.md","text":"Not a valid read"}}}}`)
	testing.expect_value(t, uiir.str_get(tr, tr.nodes[first_key(tr, "tool-source")].text), "Last good")
	testing.expect(t, first_key(tr, "tool-save") == 0 || .Disabled in tr.nodes[first_key(tr, "tool-save")].flags)
	press(t, &h, 0, first_key(tr, "retry"), "retry read")
	testing.expect(t, effect_has(&h, `"action":"skill_list"`, `"edit_path":"/skills/check/SKILL.md"`))
	delete(h.platform)
	h.platform = strings.clone("web")
	testing.expect(t, host_reload(&h, &pkg))
	testing.expect(t, first_key(tr, "tool-save") == 0, "no remote editing")
	testing.expectf(t, len(h.diags) == 0, "no diagnostics: %v", h.diags[:])
}

// A search covers the entire registered set without materializing every row
// or embedding the repository map and the whole selection in each action.
@(test)
w10_tools_many_projects :: proc(t: ^testing.T) {
	workspaces, roots := strings.builder_make(context.temp_allocator), strings.builder_make(context.temp_allocator)
	strings.write_string(&workspaces, `{"selected":1,"items":[`)
	for i in 1 ..= 1600 {
		if i > 1 {
			strings.write_byte(&workspaces, ',')
			strings.write_byte(&roots, ',')
		}
		fmt.sbprintf(&workspaces, `{{"id":%d,"label":"Harbor %d","cwd":"/checkout-%d","machine":0}}`, i, i, i)
		fmt.sbprintf(&roots, `"/checkout-%d":"/repo-%d"`, i, i)
	}
	strings.write_string(&workspaces, `]}`)
	for component in ([]string{"deckhand.tool_editor", "deckhand.agent_setup"}) {
		pkg: Package
		h: Host
		defer package_destroy(&pkg)
		defer host_destroy(&h)
		if !w10_start(t, &h, &pkg, component) do continue
		w10_view(&h, "workspaces", strings.to_string(workspaces))
		tr := &h.profiles[0].tree
		sharing := component == "deckhand.tool_editor"
		if sharing {
			w10_view(&h, "window", strings.concatenate({`{"last_result":{"seq":1,"command":"skill_list","ok":true,"data":{"edit":{"name":"check","path":"/skills/check/SKILL.md","version":3,"hash":"original","description":"Test","text":"Steps","harnesses":[],"projects":["/repo-1","/repo-2"],"project_roots":{`, strings.to_string(roots), `}}}}}`}, context.temp_allocator))
			press(t, &h, 0, first_key(tr, "sharing"), "sharing")
		} else do w10_view(&h, "status", `{"left_tab":"inventory"}`)
		prefix := sharing ? "project:" : "ws:"
		if !testing.expectf(t, first_key(tr, fmt.tprintf("%s1", prefix)) != 0 && first_key(tr, fmt.tprintf("%s1600", prefix)) == 0 && len(h.diags) == 0, "%s must page 1600 projects: %v", component, h.diags[:]) do continue
		press(t, &h, 0, first_key(tr, "projects-last"), "last page")
		press(t, &h, 0, first_key(tr, fmt.tprintf("%s1600", prefix)), "last project")
		search := sharing ? "project-search" : "tool_search"
		press(t, &h, 0, first_key(tr, search), "search all", "change", `{"value":"Harbor 812"}`)
		testing.expect(t, first_key(tr, fmt.tprintf("%s812", prefix)) != 0 && first_key(tr, fmt.tprintf("%s1600", prefix)) == 0, "narrowing resets pagination")
		press(t, &h, 0, first_key(tr, search), "clear", "change", `{"value":""}`)
		if sharing {
			testing.expect(t, .Selected in tr.nodes[first_key(tr, "project:1600")].flags, "last selection remains pinned after search")
			for a in tr.actions {
				args := uiir.str_get(tr, a.args_json)
				testing.expect(t, !strings.contains(args, `"project_roots"`) && !(uiir.str_get(tr, a.id) == "share" && strings.contains(args, `"/repo-1","/repo-2"`)), "no bulk data on row actions or worktree map on save")
			}
			press(t, &h, 0, first_key(tr, "tool-save"), "save")
			testing.expect(t, effect_has(&h, `"action":"skill_set_scope"`, `"projects":"/repo-1,/repo-2,/repo-1600"`), "save the complete selection")
			w10_view(&h, "window", strings.concatenate({`{"last_result":{"seq":2,"command":"skill_set_scope","ok":true,"data":{"name":"check","version":4,"hash":"updated","scope_projects":["/repo-1","/repo-2","/repo-1600"],"scope_harnesses":[],"project_roots":{`, strings.to_string(roots), `}}}}`}, context.temp_allocator))
			testing.expect(t, first_key(tr, "worktrees") != 0 && .Selected in tr.nodes[first_key(tr, "project:1600")].flags, "the reply shows the saved worktree scope")
			press(t, &h, 0, first_key(tr, "project:1"), "uncheck from saved set")
			press(t, &h, 0, first_key(tr, "tool-save"), "save again")
			testing.expect(t, effect_has(&h, `"expected_version":4`, `"projects":"/repo-2,/repo-1600"`), "a second edit uses the saved selection")
		} else do testing.expect(t, has(texts_in(tr, "summary", "selected"), "Harbor 1600"), "inventory selection survives search")
		testing.expectf(t, len(h.diags) == 0 && uiir.uiir_check(tr) == "", "%s: %v", component, h.diags[:])
	}
}

@(test)
w10_customization_authority :: proc(t: ^testing.T) {
	for platform in ([]string{"macos", "web"}) {
		pkg: Package
		h: Host
		defer package_destroy(&pkg)
		defer host_destroy(&h)
		if !w10_start(t, &h, &pkg, "deckhand.settings_skills", "deckhand.settings_crew", "deckhand.agent_setup") do return
		delete(h.platform)
		h.platform = strings.clone(platform)
		web := platform == "web"
		w10_view(&h, "settings", fmt.tprintf(`{{"can_manage_tools":%v,"subagent_project":"/repo","subagent_native":[{{"name":"review","scope":"global","path":"/local/review.md","harness":"pi","can_archive":true}},{{"name":"helper","scope":"project","project_cwd":"/repo","path":"/repo/helper.md","harness":"copilot","can_archive":false}}]}}`, !web))
		w10_view(&h, "atlas", `{"log":{"adoptions":[{"id":"removed","kind":"native_skill_removed","name":"review"}]}}`)
		w10_view(&h, "status", `{"focus_widget":"settings_tools","host_name":"Studio"}`)
		testing.expect(t, host_reload(&h, &pkg))
		tr := &h.profiles[0].tree
		for key in ([]string{"new", "skills-adopt", "crew-adopt"}) {
			i := first_key(tr, key)
			testing.expectf(t, i != 0 && (.Disabled in tr.nodes[i].flags) == web, "%s: %s", platform, key)
		}
		if web {
			testing.expect(t, has(texts_in(tr, "deckhand.agent_setup", "here"), "At your Mac · Studio"))
			w10_view(&h, "status", `{"focus_widget":"settings_tools","host_name":"Studio"}`)
			for key in ([]string{"all-projects", "chosen-projects", "ws:1", "ws:2", "target-harness:pi", "more", "lock"}) {
				i := find_in(tr, "detail", key)
				testing.expectf(t, i != 0 && .Disabled in tr.nodes[i].flags, "%s", key)
			}
			continue
		}
		press(t, &h, 0, first_key(tr, "skills-adopt"), "preview")
		testing.expect(t, effect_has(&h, `"action":"skills_adopt_all"`))
		w10_view(&h, "window", `{"last_result":{"command":"skills_adopt_all","ok":true,"data":{"dry_run":true,"digest":"preview","items":[{"slug":"review","can_archive":true},{"slug":"helper","can_archive":false}]}}}`)
		for archive in ([]bool{true, false}) {
			if !archive do press(t, &h, 0, first_key(tr, "archive-originals"), "keep originals", "toggle")
			host_effects_clear(&h)
			press(t, &h, 0, first_key(tr, "confirm-adopt"), "adopt preview")
			testing.expect(t, effect_has(&h, `"action":"skills_adopt_all"`, `"expected_digest":"preview"`,
				fmt.tprintf(`"archive_source":%v`, archive), fmt.tprintf(`"cleanup_symlinks":%v`, archive)))
		}
		for archive in ([]bool{true, false}) {
			host_effects_clear(&h)
			press(t, &h, 0, first_key(tr, "crew-adopt"), "review")
			testing.expect(t, has(texts_in(tr, "bulk", "hint"), "Copy profiles found in harness files. Existing Deckhand profiles are skipped."))
			if !archive do press(t, &h, 0, find_in(tr, "bulk", "archive-originals"), "keep profiles", "toggle")
			testing.expect(t, !effect_has(&h, `"action":"subagents_adopt_all"`))
			press(t, &h, 0, first_key(tr, "confirm-crew"), "adopt crew")
			testing.expect(t, effect_has(&h, `"action":"subagents_adopt_all"`, fmt.tprintf(`"archive_native":%v`, archive), `"scope":"global"`))
		}
		press(t, &h, 0, first_key(tr, "crew-adopt"), "review")
		press(t, &h, 0, find_in(tr, "bulk", "target:project"), "project profiles")
		testing.expect(t, .Disabled in tr.nodes[find_in(tr, "bulk", "archive-originals")].flags)
		press(t, &h, 0, first_key(tr, "confirm-crew"), "copy only")
		testing.expect(t, effect_has(&h, `"action":"subagents_adopt_all"`, `"archive_native":false`, `"scope":"project"`))
		press(t, &h, 0, first_key(tr, "delete-backup"), "delete")
		testing.expect(t, !effect_has(&h, `"action":"adoption_purge"`))
		press(t, &h, 0, first_key(tr, "confirm-delete"), "confirm")
		testing.expect(t, effect_has(&h, `"action":"adoption_purge"`, `"id":"removed"`))
		testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
	}
}

// A qualified focus may arrive while Settings is already open. Local navigation
// must clear that device's target, including the library link with no direct arg.
@(test)
w10_settings_deep_link_departure :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	if !w10_start(t, &h, &pkg, "deckhand.settings") do return
	tr := &h.profiles[PROFILE_DESKTOP].tree
	press(t, &h, 0, first_key(tr, "section:atlas"), "choose another section")
	w10_view(&h, "status", `{"focus_widget":"settings","focus_target":"pi_default_flags"}`)
	row := first_key(tr, "setting:pi_default_flags")
	testing.expect(t, row != 0 && tr.nodes[row].style.bg != 0, "deep link selected the flags row")
	host_effects_clear(&h)
	press(t, &h, 0, find_in(tr, "content", "library"), "Manage skills, extensions and agents")
	testing.expect(t, effect_has(&h, `"action":"set_focus"`, `"widget":"settings"`), "release the qualified focus")
	w10_view(&h, "status", `{"focus_widget":"settings"}`)
	testing.expect(t, has(texts_in(tr, "header", "breadcrumb"), "Settings / Tool library"))
	testing.expect_value(t, first_key(tr, "setting:pi_default_flags"), 0)
}

@(test)
w10_browser_instructions_and_templates :: proc(t: ^testing.T) {
	pkg: Package
	h: Host
	defer package_destroy(&pkg)
	defer host_destroy(&h)
	if !w10_start(t, &h, &pkg, "deckhand.instructions", "deckhand.templates", "deckhand.settings_skills") do return
	// A native hub is not local just because it renders on macOS.
	w10_view(&h, "settings", `{}`)
	tr_missing := &h.profiles[0].tree
	for key in ([]string{"new", "sync", "unlink"}) do testing.expectf(t, .Disabled in tr_missing.nodes[find_in(tr_missing, "deckhand.templates", key)].flags, "%s needs a reported capability", key)
	w10_view(&h, "settings", `{"can_manage_tools":false}`)
	w10_view(&h, "status", `{"host_name":"Studio"}`)
	for comp in ([]string{"deckhand.templates", "deckhand.instructions"}) do testing.expect(t, has(texts_in(&h.profiles[0].tree, comp, "here"), "Edit at your Mac · Studio"))
	delete(h.platform)
	h.platform = strings.clone("web")
	w10_view(&h, "status", `{"host_name":"Studio","allowed":{"instruction_plan":true,"instructions_set":false}}`)
	tr := &h.profiles[0].tree
	for key in ([]string{"live", "pinned", "unlink", "sync", "new"}) {
		i := find_in(tr, "deckhand.templates", key)
		testing.expectf(t, i != 0 && .Disabled in tr.nodes[i].flags, "Mac-only template: %s", key)
	}
	w10_view(&h, "status", `{"host_name":"Studio","allowed":{"instruction_plan":true,"instructions_set":false,"skill_write":false}}`)
	testing.expect(t, has(texts_in(tr, "locked", "here"), "Agent memory is off"))
	w10_view(&h, "atlas", `{"safety":{"atlas_learns":true,"dial_atlas_skills":"strict"}}`)
	testing.expect(t, has(texts_in(tr, "locked", "here"), "Strict Safety Dial: approve skill writes at your Mac"))
	testing.expect(t, .Disabled in tr.nodes[find_in(tr, "locked", "create")].flags)
	w10_view(&h, "atlas", `{"safety":{"atlas_learns":true,"dial_atlas_skills":"balanced"}}`)
	w10_view(&h, "status", `{"host_name":"Studio","allowed":{"instruction_plan":true,"instructions_set":false,"skill_write":true}}`)
	testing.expect_value(t, find_in(tr, "create", "name"), 0)
	press(t, &h, 0, find_in(tr, "installed", "new-skill"), "new skill")
	testing.expect(t, has(texts_in(tr, "create", "here"), "Saved as an agent write"))
	if testing.expect(t, find_in(tr, "create", "name") != 0, "browser skill form") {
		for key in ([]string{"name", "description", "body"}) do press(t, &h, 0, find_in(tr, "create", key), key, "change", `{"value":"review"}`)
		press(t, &h, 0, find_in(tr, "create", "create"), "create skill")
		testing.expect(t, effect_has(&h, `"action":"skill_write"`, `"op":"add"`, `"name":"review"`))
	}
	w10_view(&h, "tools", `{"project":{"id":1,"label":"Harbor"},"instructions":{"project_files":[{"name":"AGENTS.md","handle":"@abc/AGENTS.md"},{"name":"CLAUDE.md","handle":"@abc/CLAUDE.md"}],"plans":[{"harness":"pi","apply":"reload","evidence":"fresh","layers":[]}]}}`)
	// Mac-only: the shared editor stays visible but disabled on web, and pressing it does nothing.
	shared_edit := find_in(tr, "shared", "edit")
	testing.expect(t, shared_edit != 0 && .Disabled in tr.nodes[shared_edit].flags && has(texts_in(tr, "deckhand.instructions", "here"), "Edit at your Mac · Studio"), "no web action for shared instructions")
	for key in ([]string{"project", "CLAUDE.md"}) {
		press(t, &h, 0, find_in(tr, key, "edit"), key)
		testing.expect(t, effect_has(&h, `"action":"show_file"`, key == "project" ? `"path":"@abc/AGENTS.md"` : `"path":"@abc/CLAUDE.md"`))
	}
	press(t, &h, 0, find_in(tr, "effective", "preview"), "preview")
	testing.expect(t, effect_has(&h, `"action":"instruction_plan"`, `"project_id":1`) && !effect_has(&h, `"apply":true`))
	w10_view(&h, "tools", `{"project":{"id":1},"instructions":{"project_files":[{"name":"AGENTS.md","handle":"@abc/AGENTS.md","create":true},{"name":"CLAUDE.md","reason":"Switch Files to the project checkout"}]}}`)
	testing.expect(t, has(texts_in(tr, "CLAUDE.md", "reason"), "Switch Files to the project checkout"))
	host_effects_clear(&h)
	press(t, &h, 0, find_in(tr, "project", "edit"), "create and open")
	testing.expect(t, effect_has(&h, `"action":"create_file"`, `"path":"@abc/AGENTS.md"`) && !effect_has(&h, `"action":"show_file"`))
}
