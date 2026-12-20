package core

// Live-synced setup templates (W01 DR-15, locked decision L3; Release-Plan §07, D09): a named,
// reusable agent setup — a harness, an optional model and tool selections from the catalog
// (tool_catalog.odin) — linked to projects.
//
//   Setup_Template{id, rev, name, harness, model, selections, provenance}: references only. Never
//     credentials, previous consent, terminal data or copied instructions (it has no field for
//     them, and a file's unknown keys are dropped).
//   Template_Link{project_id, template_id, mode Live | Pinned(rev), overrides}: per project. An
//     override is a local choice for one selection: no sync ever touches it, nor any workspace
//     choice not written by this template (origin other than "template:<id>": overridden_locally).
//
// An edit bumps rev (the previous selections stay in history, for Pinned links). Before any write,
// template_preview_sync reports per selection: applies, blocked (unsupported target, restriction,
// lock), missing (not in the catalog, or a pinned revision gone), overridden_locally, unmanaged
// (the harness manages that kind itself). template_sync_linked then writes the applicable
// selections into every Live link's workspace activations (origin "template:<id>"), removes the
// ones the template dropped, and records the whole sync as one ledger group: ledger_undo with its
// change_id restores the exact previous catalog and links, and refuses over a later change or an
// out-of-band edit of either file (ledger_undo_refusal, ledger.odin).
//
// Storage: <data_dir>/setup-templates.json (TEMPLATES_VERSION), through the ledger like the
// catalog; unreadable or newer: never overwritten, every command refuses (fail closed).

import "core:fmt"
import "core:slice"
import "core:strings"
import jg "../jsonguard"

TEMPLATES_FILE :: "setup-templates.json"
TEMPLATES_VERSION :: 1
TEMPLATE_HISTORY_MAX :: 16
TEMPLATE_MAX :: 256
TEMPLATE_SELECTIONS_MAX :: 512
TEMPLATE_NAME_MAX :: 120

// A selection or a local override: a catalog id and on/off ("inherit" only as a command value).
Template_Selection :: struct {
	id:   string,
	mode: string,
}

Template_Provenance :: struct {
	source:       string, // "user_direct" | "agent_direct"
	author:       string,
	created_from: string, // e.g. the project a setup was saved from
}

Template_Revision :: struct {
	rev:        u64,
	selections: [dynamic]Template_Selection,
}

Setup_Template :: struct {
	id:         string,
	rev:        u64,
	name:       string,
	harness:    string,
	model:      string,
	selections: [dynamic]Template_Selection,
	provenance: Template_Provenance,
	history:    [dynamic]Template_Revision, // earlier revisions, newest last (Pinned links)
}

// mode: "live" | "pinned". project_id: the project's workspace key (its folder until W07's ids).
Template_Link :: struct {
	project_id:  string,
	template_id: string,
	mode:        string,
	pinned_rev:  u64,
	applied_rev: u64,
	overrides:   [dynamic]Template_Selection,
}

Templates_File :: struct {
	v:         int,
	templates: [dynamic]Setup_Template,
	links:     [dynamic]Template_Link,
}

Template_Sync_Status :: enum u8 {
	Applies,
	Blocked,
	Missing,
	Overridden_Locally,
	Unmanaged,
}

TEMPLATE_SYNC_STATUS_NAMES := [Template_Sync_Status]string {
	.Applies            = "applies",
	.Blocked            = "blocked",
	.Missing            = "missing",
	.Overridden_Locally = "overridden_locally",
	.Unmanaged          = "unmanaged",
}

Template_Preview_Item :: struct {
	id:     string,
	mode:   string,
	status: Template_Sync_Status,
	reason: string,
	change: bool, // applying it changes the workspace's activation
}

Template_Preview :: struct {
	project_id: string,
	link_mode:  string,
	rev:        u64,
	items:      [dynamic]Template_Preview_Item,
	removed:    [dynamic]string, // template-written choices the template no longer has
}

templates_file_path :: proc() -> string {
	d := catalog_dir()
	return d == "" ? "" : fmt.tprintf("%s/%s", d, TEMPLATES_FILE)
}

@(private = "package")
templates_load_disk :: proc(path: string, allocator := context.temp_allocator) -> (f: Templates_File, text: string, exists: bool, err: string) {
	if path == "" do return {}, "", false, "no data directory"
	raw: string
	raw, exists, err = w08_read(path)
	if allocator != context.temp_allocator {
		text = strings.clone(raw, allocator)
		err = strings.clone(err, allocator)
	} else {
		text = raw
	}
	f.v = TEMPLATES_VERSION
	if err != "" || !exists do return
	if jg.unmarshal_string(raw, &f, allocator = allocator) != nil do return {}, text, true, "setup-templates.json is unreadable (left as it is)"
	if f.v > TEMPLATES_VERSION do return {}, text, true, "setup-templates.json is from a newer Deckhand"
	if len(f.templates) > TEMPLATE_MAX do return {}, text, true, "setup-templates.json is over its limits"
	return
}

templates_load :: proc(fresh := false) -> (f: Templates_File, text: string, exists: bool, err: string) {
	return library_templates_load(fresh = fresh, allocator = context.temp_allocator)
}

template_find :: proc(f: ^Templates_File, id: string) -> ^Setup_Template {
	for &t in f.templates do if t.id == id do return &t
	return nil
}

template_link_find :: proc(f: ^Templates_File, project_id: string) -> ^Template_Link {
	for &l in f.links do if l.project_id == project_id do return &l
	return nil
}

catalog_selection_find :: proc(list: []Template_Selection, id: string) -> (^Template_Selection, int) {
	for &s, i in list do if s.id == id do return &s, i
	return nil, -1
}

// Sets (Inherit: removes) one selection or override.
catalog_selection_put :: proc(list: ^[dynamic]Template_Selection, id: string, mode: Activation_Mode) {
	s, i := catalog_selection_find(list[:], id)
	if mode == .Inherit {
		if i >= 0 do ordered_remove(list, i)
		return
	}
	if s == nil {
		if list^ == nil do list^ = make([dynamic]Template_Selection, context.temp_allocator)
		append(list, Template_Selection{id = id})
		s = &list[len(list) - 1]
	}
	s.mode = ACTIVATION_MODE_NAMES[mode]
}

// The selections a link follows: the current revision (Live), or its pinned one (nil: gone).
template_selection :: proc(t: ^Setup_Template, l: ^Template_Link) -> []Template_Selection {
	if l == nil || l.mode != "pinned" || l.pinned_rev == t.rev do return t.selections[:]
	for &h in t.history do if h.rev == l.pinned_rev do return h.selections[:]
	return nil
}

// What syncing t to one link would do (nothing written).
template_preview_sync :: proc(cf: ^Catalog_File, defs: []Tool_Def, t: ^Setup_Template, l: ^Template_Link) -> Template_Preview {
	p := Template_Preview{project_id = l.project_id, link_mode = l.mode, rev = l.mode == "pinned" ? l.pinned_rev : t.rev}
	p.items = make([dynamic]Template_Preview_Item, context.temp_allocator)
	p.removed = make([dynamic]string, context.temp_allocator)
	sel := template_selection(t, l)
	if sel == nil {
		for s in t.selections do append(&p.items, Template_Preview_Item{id = s.id, mode = s.mode, status = .Missing, reason = "the pinned revision is gone"})
		return p
	}
	origin := fmt.tprintf("template:%s", t.id)
	ws := catalog_workspace(cf, l.project_id)
	for s in sel {
		item := Template_Preview_Item{id = s.id, mode = s.mode}
		want, mok := activation_mode_parse(s.mode)
		r := catalog_resolve(cf, defs, {l.project_id, t.harness, t.model}, s.id)
		switch {
		case !mok || want == .Inherit:
			item.status, item.reason = .Blocked, "not an on/off selection"
		case r.source == .Missing:
			item.status, item.reason = .Missing, r.reason
		case r.source == .External:
			item.status, item.reason = .Unmanaged, r.reason
		case r.source == .Unsupported || r.source == .Restricted || r.source == .Lock:
			item.status, item.reason = .Blocked, r.reason
		case:
			cur: ^Catalog_Entry
			if ws != nil do cur, _ = catalog_entry(&ws.tools, s.id)
			if o, _ := catalog_selection_find(l.overrides[:], s.id); o != nil {
				item.status, item.reason = .Overridden_Locally, fmt.tprintf("kept: this project's own choice is %s", o.mode)
			} else if cur != nil && cur.origin != origin {
				// a choice the project made itself (not this template's): never overwritten
				item.status, item.reason = .Overridden_Locally, fmt.tprintf("kept: this project's own choice is %s", cur.mode)
			} else {
				item.status = .Applies
				item.change = cur == nil || cur.mode != s.mode
			}
		}
		append(&p.items, item)
	}
	if ws != nil {
		for e in ws.tools {
			if e.origin != origin do continue
			if x, _ := catalog_selection_find(sel, e.id); x != nil do continue
			if o, _ := catalog_selection_find(l.overrides[:], e.id); o != nil do continue
			append(&p.removed, e.id)
		}
	}
	return p
}

// Applies a preview to the catalog (in memory): applicable selections written, dropped ones removed.
template_apply_preview :: proc(cf: ^Catalog_File, t: ^Setup_Template, l: ^Template_Link, p: Template_Preview) {
	origin := fmt.tprintf("template:%s", t.id)
	ws := catalog_workspace(cf, l.project_id, create = true)
	for it in p.items {
		if it.status != .Applies do continue
		if cur, _ := catalog_entry(&ws.tools, it.id); cur != nil && cur.origin != origin do continue // the project's own choice
		m, _ := activation_mode_parse(it.mode)
		catalog_put(&ws.tools, it.id, m, origin)
	}
	for id in p.removed do catalog_put(&ws.tools, id, .Inherit, "")
	if len(ws.tools) == 0 && ws.managed_only == "" {
		for x, i in cf.workspaces do if x.key == l.project_id {ordered_remove(&cf.workspaces, i); break}
	}
	l.applied_rev = p.rev
}

template_write_preview :: proc(b: ^strings.Builder, p: Template_Preview) {
	strings.write_string(b, `{"project_id":`); json_quote(b, p.project_id)
	strings.write_string(b, `,"mode":`); json_quote(b, p.link_mode)
	fmt.sbprintf(b, `,"rev":%d,"items":[`, p.rev)
	for it, i in p.items {
		if i > 0 do strings.write_byte(b, ',')
		strings.write_string(b, `{"id":`); json_quote(b, it.id)
		strings.write_string(b, `,"mode":`); json_quote(b, it.mode)
		strings.write_string(b, `,"status":`); json_quote(b, TEMPLATE_SYNC_STATUS_NAMES[it.status])
		strings.write_string(b, `,"reason":`); json_quote(b, it.reason)
		fmt.sbprintf(b, `,"change":%v}}`, it.change)
	}
	strings.write_string(b, `],"removed":[`)
	for id, i in p.removed {
		if i > 0 do strings.write_byte(b, ',')
		json_quote(b, id)
	}
	strings.write_string(b, "]}")
}

// Propagates template id to every Live link (Pinned links keep their revision) as one ledger
// group; preview: report only. Caller holds w08_lock.
template_sync_linked :: proc(id, who: string, preview: bool, b: ^strings.Builder) -> (cid: u64, err: string) {
	cf, cbefore, cexists, cerr := catalog_load(fresh = !preview)
	if cerr != "" do return 0, cerr
	tf, tbefore, texists, terr := templates_load(fresh = !preview)
	if terr != "" do return 0, terr
	t := template_find(&tf, id)
	if t == nil do return 0, "unknown template"
	defs := catalog_defs(&cf)
	strings.write_string(b, `"previews":[`)
	n, synced := 0, 0
	for &l in tf.links {
		if l.template_id != id do continue
		if n > 0 do strings.write_byte(b, ',')
		n += 1
		p := template_preview_sync(&cf, defs, t, &l)
		template_write_preview(b, p)
		if l.mode != "live" do continue
		synced += 1
		if !preview do template_apply_preview(&cf, t, &l, p)
	}
	fmt.sbprintf(b, `],"synced":%d`, synced)
	if preview || synced == 0 do return 0, ""
	return w08_commit([]W08_Write{
		{id = "setup:catalog", path = catalog_file_path(), before = cbefore, exists = cexists, after = w08_encode(cf)},
		{id = "setup:templates", path = templates_file_path(), before = tbefore, exists = texists, after = w08_encode(tf)},
	}, who, "setup template sync", fmt.tprintf("sync %s rev %d to %d live projects", t.id, t.rev, synced))
}

@(private = "file")
template_slug :: proc(name: string) -> string {
	b := strings.builder_make(context.temp_allocator)
	for c in transmute([]u8)strings.to_lower(strings.trim_space(name), context.temp_allocator) {
		switch {
		case c >= 'a' && c <= 'z' || c >= '0' && c <= '9':
			strings.write_byte(&b, c)
		case strings.builder_len(b) > 0 && !strings.has_suffix(strings.to_string(b), "-"):
			strings.write_byte(&b, '-')
		}
		if strings.builder_len(b) >= 48 do break
	}
	return strings.trim_right(strings.to_string(b), "-")
}

// "id=on" / "id=off" entries: references only (catalog ids), refused otherwise.
@(private = "file")
template_parse_selections :: proc(raw: []string) -> (out: [dynamic]Template_Selection, err: string) {
	out = make([dynamic]Template_Selection, 0, len(raw), context.temp_allocator)
	if len(raw) > TEMPLATE_SELECTIONS_MAX do return out, "too many selections"
	for s in raw {
		eq := strings.last_index_byte(s, '=')
		if eq <= 0 do return out, fmt.tprintf("selection %q: want id=on or id=off", s)
		id, mode := strings.trim_space(s[:eq]), strings.trim_space(s[eq + 1:])
		if !catalog_id_ok(id) do return out, fmt.tprintf("selection %q: not a catalog id", id)
		m, ok := activation_mode_parse(mode)
		if !ok || m == .Inherit do return out, fmt.tprintf("selection %q: want on or off", id)
		if x, _ := catalog_selection_find(out[:], id); x != nil do return out, fmt.tprintf("selection %q twice", id)
		append(&out, Template_Selection{id = id, mode = ACTIVATION_MODE_NAMES[m]})
	}
	return
}

// ---- commands ----

Setup_Template_Save :: struct {
	id:           string   `cmd:"omit,red=bytes"`, // "" = a new template (id from name)
	name:         string   `cmd:"red=bytes"`,
	harness:      string   `cmd:"red=bytes"`,
	model:        string   `cmd:"omit,red=bytes"`,
	selections:   []string `cmd:"omit,red=len"`, // "tool_id=on" | "tool_id=off"
	created_from: string   `cmd:"omit,red=bytes"`,
	sync:         bool     `cmd:"omit"`, // then sync every Live link (a second, separate undo)
	confirm:      string   `cmd:"omit,red=token"`,
}

Setup_Template_Apply :: struct {
	template_id: string `cmd:"red=bytes"`,
	project_id:  u64,
	mode:        string `cmd:"omit,red=bytes"`, // live (default) | pinned (the current revision)
	preview:     bool   `cmd:"omit"`,
	confirm:     string `cmd:"omit,red=token"`,
}

Setup_Template_Sync :: struct {
	template_id: string `cmd:"red=bytes"`,
	preview:     bool   `cmd:"omit"`,
	confirm:     string `cmd:"omit,red=token"`,
}

Setup_Template_Unlink :: struct {
	project_id: u64,
	confirm:    string `cmd:"omit,red=token"`,
}

setup_template_save_apply :: proc(c: Setup_Template_Save, caller: Caller) -> (Result, bool) {
	if !customization_caller_may_mutate(caller) do return fail("only the local user or a local agent can change setup templates"), false
	name := strings.trim_space(c.name)
	if name == "" || len(name) > TEMPLATE_NAME_MAX do return fail("a template needs a name (at most 120 bytes)"), false
	harness := strings.to_lower(strings.trim_space(c.harness), context.temp_allocator)
	if _, ok := harness_adapter_find(harness); !ok do return fail("unknown harness"), false
	sel, serr := template_parse_selections(c.selections)
	if serr != "" do return fail(serr), false
	who := customization_ledger_who(caller)
	w08_lock()
	defer w08_unlock()
	tf, before, exists, terr := templates_load(fresh = true)
	if terr != "" do return fail(terr), false
	t: ^Setup_Template
	if c.id != "" {
		t = template_find(&tf, c.id)
		if t == nil do return fail("unknown template"), false
		if t.history == nil do t.history = make([dynamic]Template_Revision, context.temp_allocator)
		append(&t.history, Template_Revision{rev = t.rev, selections = t.selections})
		if len(t.history) > TEMPLATE_HISTORY_MAX do ordered_remove(&t.history, 0)
		t.rev += 1
	} else {
		if len(tf.templates) >= TEMPLATE_MAX do return fail("too many templates"), false
		base := template_slug(name)
		if base == "" do base = "setup"
		id := base
		for i := 2; template_find(&tf, id) != nil; i += 1 do id = fmt.tprintf("%s-%d", base, i)
		append(&tf.templates, Setup_Template{id = id, rev = 1, provenance = {source = who, author = who, created_from = strings.trim_space(c.created_from)}})
		t = &tf.templates[len(tf.templates) - 1]
	}
	t.name, t.harness, t.model, t.selections = name, harness, strings.trim_space(c.model), sel
	cid, cerr := w08_commit([]W08_Write{{id = "setup:templates", path = templates_file_path(), before = before, exists = exists, after = w08_encode(tf)}}, who, "setup template saved", fmt.tprintf("%s rev %d (%d selections)", t.id, t.rev, len(sel)))
	if cerr != "" do return fail(cerr), false
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"id":`); json_quote(&b, t.id)
	fmt.sbprintf(&b, `,"rev":%d,"change_id":%d,`, t.rev, cid)
	tid := strings.clone(t.id, context.temp_allocator)
	sync_cid, sync_err := template_sync_linked(tid, who, !c.sync, &b)
	if sync_err != "" do return fail(fmt.tprintf("saved (change %d); sync failed: %s", cid, sync_err)), false
	fmt.sbprintf(&b, `,"sync_change_id":%d}}`, sync_cid)
	return {ok = true, data = strings.to_string(b)}, false
}

setup_template_apply_apply :: proc(c: Setup_Template_Apply, caller: Caller) -> (Result, bool) {
	if !c.preview && !customization_caller_may_mutate(caller) do return fail("only the local user or a local agent can apply setup templates"), false
	ws, werr := catalog_workspace_key(c.project_id)
	if werr != "" do return fail(werr), false
	if ws == "" do return fail("project_id is required"), false
	mode := c.mode == "" ? "live" : c.mode
	if mode != "live" && mode != "pinned" do return fail("mode must be live or pinned"), false
	w08_lock()
	defer w08_unlock()
	cf, cbefore, cexists, cerr := catalog_load(fresh = !c.preview)
	if cerr != "" do return fail(cerr), false
	tf, tbefore, texists, terr := templates_load(fresh = !c.preview)
	if terr != "" do return fail(terr), false
	t := template_find(&tf, c.template_id)
	if t == nil do return fail("unknown template"), false
	l := template_link_find(&tf, ws)
	if l != nil && l.template_id != c.template_id do return fail(fmt.tprintf("the project follows template %q: unlink it first", l.template_id)), false
	if l == nil {
		append(&tf.links, Template_Link{project_id = ws, template_id = t.id, overrides = make([dynamic]Template_Selection, context.temp_allocator)})
		l = &tf.links[len(tf.links) - 1]
	}
	l.mode = mode
	if mode == "pinned" do l.pinned_rev = t.rev // (re-)pinned at the current revision
	if mode == "live" do l.pinned_rev = 0
	defs := catalog_defs(&cf)
	p := template_preview_sync(&cf, defs, t, l)
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"preview":`)
	template_write_preview(&b, p)
	cid: u64
	if !c.preview {
		template_apply_preview(&cf, t, l, p)
		err: string
		cid, err = w08_commit([]W08_Write{
			{id = "setup:catalog", path = catalog_file_path(), before = cbefore, exists = cexists, after = w08_encode(cf)},
			{id = "setup:templates", path = templates_file_path(), before = tbefore, exists = texists, after = w08_encode(tf)},
		}, customization_ledger_who(caller), "setup template applied", fmt.tprintf("%s rev %d to %s (%s)", t.id, p.rev, ws, mode))
		if err != "" do return fail(err), false
	}
	fmt.sbprintf(&b, `,"change_id":%d}}`, cid)
	return {ok = true, data = strings.to_string(b)}, false
}

setup_template_sync_apply :: proc(c: Setup_Template_Sync, caller: Caller) -> (Result, bool) {
	if !c.preview && !customization_caller_may_mutate(caller) do return fail("only the local user or a local agent can sync setup templates"), false
	w08_lock()
	defer w08_unlock()
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"template_id":`); json_quote(&b, c.template_id)
	strings.write_byte(&b, ',')
	cid, err := template_sync_linked(c.template_id, customization_ledger_who(caller), c.preview, &b)
	if err != "" do return fail(err), false
	fmt.sbprintf(&b, `,"change_id":%d}}`, cid)
	return {ok = true, data = strings.to_string(b)}, false
}

// Detaches a project: its activations stay as they are (now the project's own choices).
setup_template_unlink_apply :: proc(c: Setup_Template_Unlink, caller: Caller) -> (Result, bool) {
	if !customization_caller_may_mutate(caller) do return fail("only the local user or a local agent can unlink setup templates"), false
	ws, werr := catalog_workspace_key(c.project_id)
	if werr != "" do return fail(werr), false
	if ws == "" do return fail("project_id is required"), false
	w08_lock()
	defer w08_unlock()
	cf, cbefore, cexists, cerr := catalog_load(fresh = true)
	if cerr != "" do return fail(cerr), false
	tf, tbefore, texists, terr := templates_load(fresh = true)
	if terr != "" do return fail(terr), false
	idx := -1
	for l, i in tf.links do if l.project_id == ws do idx = i
	if idx < 0 do return fail("the project follows no template"), false
	origin := fmt.tprintf("template:%s", tf.links[idx].template_id)
	if w := catalog_workspace(&cf, ws); w != nil {
		for &e in w.tools do if e.origin == origin do e.origin = "user"
	}
	tid := tf.links[idx].template_id
	ordered_remove(&tf.links, idx)
	cid, err := w08_commit([]W08_Write{
		{id = "setup:catalog", path = catalog_file_path(), before = cbefore, exists = cexists, after = w08_encode(cf)},
		{id = "setup:templates", path = templates_file_path(), before = tbefore, exists = texists, after = w08_encode(tf)},
	}, customization_ledger_who(caller), "setup template unlinked", fmt.tprintf("%s from %s", tid, ws))
	if err != "" do return fail(err), false
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"template_id":`); json_quote(&b, tid)
	fmt.sbprintf(&b, `,"change_id":%d}}`, cid)
	return {ok = true, data = strings.to_string(b)}, false
}

// The templates' invariant (tests run it after each step): links name known templates, a
// workspace has at most one link, pinned revisions are at or below the template's, overrides
// and selections are on/off catalog ids without repeats.
setup_templates_check :: proc(f: ^Templates_File) -> string {
	seen := make(map[string]bool, context.temp_allocator)
	for &t in f.templates {
		if seen[t.id] do return fmt.tprintf("template %q twice", t.id)
		seen[t.id] = true
		if t.rev == 0 do return fmt.tprintf("template %q: rev 0", t.id)
		if p := template_selections_problem(t.selections[:]); p != "" do return fmt.tprintf("template %q: %s", t.id, p)
	}
	ws := make(map[string]bool, context.temp_allocator)
	for &l in f.links {
		if ws[l.project_id] do return fmt.tprintf("project %q linked twice", l.project_id)
		ws[l.project_id] = true
		t := template_find(f, l.template_id)
		if t == nil do return fmt.tprintf("project %q links unknown template %q", l.project_id, l.template_id)
		if l.mode != "live" && l.mode != "pinned" do return fmt.tprintf("project %q: link mode %q", l.project_id, l.mode)
		if l.mode == "pinned" && (l.pinned_rev == 0 || l.pinned_rev > t.rev) do return fmt.tprintf("project %q: pinned rev %d", l.project_id, l.pinned_rev)
		if l.applied_rev > t.rev do return fmt.tprintf("project %q: applied rev %d past %d", l.project_id, l.applied_rev, t.rev)
		if p := template_selections_problem(l.overrides[:]); p != "" do return fmt.tprintf("project %q overrides: %s", l.project_id, p)
	}
	return ""
}

@(private = "file")
template_selections_problem :: proc(list: []Template_Selection) -> string {
	ids := make([dynamic]string, 0, len(list), context.temp_allocator)
	for s in list {
		if !catalog_id_ok(s.id) do return fmt.tprintf("bad id %q", s.id)
		if s.mode != "on" && s.mode != "off" do return fmt.tprintf("%q: mode %q", s.id, s.mode)
		append(&ids, s.id)
	}
	slice.sort(ids[:])
	for i in 1 ..< max(len(ids), 1) do if ids[i] == ids[i - 1] do return fmt.tprintf("%q twice", ids[i])
	return ""
}
