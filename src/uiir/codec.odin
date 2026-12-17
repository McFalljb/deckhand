package uiir

// The ui.full / ui.patch JSON (§3.4), shared byte for byte with the web client
// (web/src/uitree, golden vectors in tests/ui-wire/v1/). The encoder is canonical: keys in a
// fixed order, a field left out when zero or empty, ids and 64-bit hashes as "0x" + lowercase
// hex, f32 in their shortest form, strings escaped as JSON requires and no more (", \, and
// bytes < 0x20: \b \t \n \f \r or \u00xx). The decoder reads any key order, ignores keys it
// does not know (the wire only grows), and refuses wrong types and out-of-range numbers.
//
// A node: {"id" (ui.full only), "k" kind, "key", "p" parent id, "c" child ids (ui.full only),
// "pv" provider index, "cp" component, "l" layout {"w","h": {"k","v","min","max"}, "pad",
// "gap", "dir", "align", "justify", "split"}, "s" style {"bg","fg","border","radius" (token
// numbers), "weight","tone","motion","size","bg_alpha","fg_alpha","border_alpha" (tint percents),"reveal"}, "sem" {"role","label","desc","live"}, "f" focus {"on",
// "order","nav"}, "t" text, "i" icon, "e" {event: action}, "sf" surface {"k","view","vk"},
// "n" native, "fl" [flags], "src" {"file","line","component"}}.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:mem/virtual"
import "core:slice"
import "core:strconv"
import "core:strings"
import jg "../jsonguard"

NODE_KIND_NAMES := [Node_Kind]string {
	.None         = "none",
	.Row          = "row",
	.Column       = "column",
	.Stack        = "stack",
	.Grid         = "grid",
	.Split        = "split",
	.Scroll       = "scroll",
	.Virtual_List = "virtual_list",
	.Spacer       = "spacer",
	.Separator    = "separator",
	.Text         = "text",
	.Icon         = "icon",
	.Badge        = "badge",
	.Markdown     = "markdown",
	.Diff         = "diff",
	.Button       = "button",
	.Toggle       = "toggle",
	.Field        = "field",
	.Menu         = "menu",
	.Menu_Item    = "menu_item",
	.Tree         = "tree",
	.Tree_Item    = "tree_item",
	.Tabs         = "tabs",
	.Tab          = "tab",
	.Table        = "table",
	.Dialog       = "dialog",
	.Tooltip      = "tooltip",
	.Focus_Group  = "focus_group",
	.Slot         = "slot",
	.Surface      = "surface",
	.Native       = "native",
}
SURFACE_KIND_NAMES := [Surface_Kind]string {
	.None     = "none",
	.Terminal = "terminal",
	.Editor   = "editor",
	.Browser  = "browser",
	.Image    = "image",
	.Diff     = "diff",
	.App      = "app",
	.Markdown = "markdown",
}
NATIVE_KIND_NAMES := [Native_Kind]string {
	.None         = "none",
	.Approval     = "approval",
	.Origin_Label = "origin_label",
	.Attention    = "attention",
	.Recovery     = "recovery",
}
EVENT_NAMES := [Event_Kind]string {
	.Press   = "press",
	.Change  = "change",
	.Submit  = "submit",
	.Select  = "select",
	.Toggle  = "toggle",
	.Drop    = "drop",
	.Context = "context",
	.Double_Click = "double_click",
	.Drag = "drag",
}
FLAG_NAMES := [Node_Flag]string {
	.Hidden   = "hidden",
	.Virtual  = "virtual",
	.Clip     = "clip",
	.Wrap     = "wrap",
	.Selected = "selected",
	.Disabled = "disabled",
	.Modal    = "modal",
	.Mirror   = "mirror",
	.Replace_Parent = "replace_parent",
	.Code = "code",
	.Save_Key = "save_key",
	.File_Keys = "file_keys",
	.No_Dismiss = "no_dismiss",
	.Elide_End = "elide_end",
	.Elide_Middle = "elide_middle",
	.End_Sheet = "end_sheet",
	.Tabular = "tabular",
}
SIZE_KIND_NAMES := [Size_Kind]string {
	.Fit     = "fit",
	.Grow    = "grow",
	.Fixed   = "fixed",
	.Percent = "percent",
}
DIR_NAMES := [Dir]string {
	.Row    = "row",
	.Column = "column",
}
TRUST_NAMES := [Trust]string {
	.Bundled = "bundled",
	.User    = "user",
	.Mod     = "mod",
}

// ---- encoding ----

encode_full :: proc(t: ^Tree, allocator := context.allocator) -> string {
	w := strings.builder_make(allocator)
	strings.write_string(&w, `{"v":1,"type":"ui.full","gen":`)
	strings.write_u64(&w, t.generation)
	if t.base_generation != 0 {strings.write_string(&w, `,"base":`); strings.write_u64(&w, t.base_generation)}
	strings.write_string(&w, `,"view_rev":`)
	strings.write_u64(&w, t.view_rev)
	strings.write_string(&w, `,"api":`)
	strings.write_u64(&w, u64(t.api))
	strings.write_string(&w, `,"profile":`)
	write_str(&w, int(t.profile) < len(PROFILE_NAMES) ? PROFILE_NAMES[t.profile] : "")
	strings.write_string(&w, `,"theme":`)
	write_theme(&w, t, t.theme.hash, nil)
	if t.root != 0 {strings.write_string(&w, `,"root":`); write_id(&w, t.nodes[t.root].id)}
	strings.write_string(&w, `,"nodes":[`)
	for i in 1 ..< len(t.nodes) {
		if i > 1 do strings.write_byte(&w, ',')
		n := &t.nodes[i]
		strings.write_string(&w, `{"id":`)
		write_id(&w, n.id)
		write_node_body(&w, t, n, node_strs(t, n), t.nodes[n.parent].id)
	}
	strings.write_string(&w, `],"actions":[`)
	for a, i in t.actions[1:] {
		if i > 0 do strings.write_byte(&w, ',')
		write_action(&w, str_get(t, a.id), str_get(t, a.args_json), a.kind)
	}
	strings.write_string(&w, `],"providers":[`)
	for p, i in t.providers {
		if i > 0 do strings.write_byte(&w, ',')
		strings.write_string(&w, `{"id":`)
		write_str(&w, str_get(t, p.id))
		strings.write_string(&w, `,"trust":`)
		write_str(&w, p.trust <= max(Trust) ? TRUST_NAMES[p.trust] : "")
		if p.generation != 0 {strings.write_string(&w, `,"gen":`); strings.write_u64(&w, p.generation)}
		if p.hash != {} {
			strings.write_string(&w, `,"hash":"`)
			for b in p.hash do fmt.sbprintf(&w, "%02x", b)
			strings.write_byte(&w, '"')
		}
		strings.write_byte(&w, '}')
	}
	strings.write_byte(&w, ']')
	if len(t.diags) > 0 {
		strings.write_string(&w, `,"diags":[`)
		for d, i in t.diags {
			if i > 0 do strings.write_byte(&w, ',')
			pid := int(d.provider) < len(t.providers) ? str_get(t, t.providers[d.provider].id) : ""
			write_diag(&w, pid, str_get(t, d.component), str_get(t, d.src.file), d.src.line, d.level, str_get(t, d.text))
		}
		strings.write_byte(&w, ']')
	}
	strings.write_string(&w, `,"part":1,"parts":1}`)
	return strings.to_string(w)
}

encode_patch :: proc(base, gen, view_rev: u64, ops: []Patch_Op, allocator := context.allocator) -> string {
	w := strings.builder_make(allocator)
	fmt.sbprintf(&w, `{{"v":1,"type":"ui.patch","base":%d,"gen":%d,"view_rev":%d,"ops":[`, base, gen, view_rev)
	for op, i in ops {
		if i > 0 do strings.write_byte(&w, ',')
		switch o in op {
		case Put:
			strings.write_string(&w, `["put",`)
			write_id(&w, o.id)
			strings.write_byte(&w, ',')
			n := o.node
			write_node_body(&w, nil, &n, o.s, o.parent)
		case Kids:
			strings.write_string(&w, `["kids",`)
			write_id(&w, o.id)
			strings.write_string(&w, `,[`)
			for k, j in o.kids {
				if j > 0 do strings.write_byte(&w, ',')
				write_id(&w, k)
			}
			strings.write_byte(&w, ']')
		case Text:
			strings.write_string(&w, `["text",`)
			write_id(&w, o.id)
			strings.write_byte(&w, ',')
			write_str(&w, o.text)
		case Del:
			strings.write_string(&w, `["del",`)
			write_id(&w, o.id)
		case Act:
			fmt.sbprintf(&w, `["act",%d,`, o.index)
			write_action(&w, o.id, o.args_json, o.kind)
		case Theme:
			strings.write_string(&w, `["theme",`)
			write_theme(&w, nil, o.hash, o.tokens)
		case Diag:
			strings.write_string(&w, `["diag",`)
			write_diag(&w, o.provider, o.component, o.file, o.line, o.level, o.text)
		}
		strings.write_byte(&w, ']')
	}
	strings.write_string(&w, "]}")
	return strings.to_string(w)
}

// What deck.ui.inspect shows of the node at index (§3.2) from the IR (the window adds bounds
// and overflow, which layout decides).
encode_inspect_node :: proc(t: ^Tree, index: u32, allocator := context.allocator) -> string {
	w := strings.builder_make(allocator)
	if index == 0 || int(index) >= len(t.nodes) {
		strings.write_string(&w, "null")
		return strings.to_string(w)
	}
	n := &t.nodes[index]
	strings.write_string(&w, `{"id":`)
	write_id(&w, n.id)
	strings.write_string(&w, `,"key":`)
	write_str(&w, str_get(t, n.key))
	strings.write_string(&w, `,"kind":`)
	write_str(&w, n.kind <= max(Node_Kind) ? NODE_KIND_NAMES[n.kind] : "")
	strings.write_string(&w, `,"provider":`)
	write_str(&w, int(n.provider) < len(t.providers) ? str_get(t, t.providers[n.provider].id) : "")
	fmt.sbprintf(&w, `,"component":%d,"source":{{"file":`, n.component)
	write_str(&w, str_get(t, n.src.file))
	fmt.sbprintf(&w, `,"line":%d}},"focus":{{"on":%v,"order":%d,"nav":%d}},"generation":%d`, n.src.line, n.focus.focusable, n.focus.order, n.focus.group_nav, t.generation)
	strings.write_string(&w, `,"parent":`)
	if n.parent != 0 do write_id(&w, t.nodes[n.parent].id)
	else do strings.write_string(&w, "null")
	kids := 0
	for c := n.first_child; c != 0 && kids < len(t.nodes); c = t.nodes[c].next_sibling do kids += 1
	fmt.sbprintf(&w, `,"children":%d}}`, kids)
	return strings.to_string(w)
}

@(private)
write_id :: proc(w: ^strings.Builder, id: Node_Id) {
	strings.write_string(w, `"0x`)
	strings.write_u64(w, u64(id), 16)
	strings.write_byte(w, '"')
}

@(private)
write_str :: proc(w: ^strings.Builder, s: string) {
	strings.write_byte(w, '"')
	start := 0
	for i in 0 ..< len(s) {
		c := s[i]
		if c >= 0x20 && c != '"' && c != '\\' do continue
		strings.write_string(w, s[start:i])
		start = i + 1
		switch c {
		case '"': strings.write_string(w, `\"`)
		case '\\': strings.write_string(w, `\\`)
		case '\b': strings.write_string(w, `\b`)
		case '\t': strings.write_string(w, `\t`)
		case '\n': strings.write_string(w, `\n`)
		case '\f': strings.write_string(w, `\f`)
		case '\r': strings.write_string(w, `\r`)
		case: fmt.sbprintf(w, `\u%04x`, c)
		}
	}
	strings.write_string(w, s[start:])
	strings.write_byte(w, '"')
}

@(private)
write_float :: proc(w: ^strings.Builder, f: f64, bits: int) {
	buf: [64]u8
	s := strconv.write_float(buf[:], f, 'g', -1, bits)
	if len(s) > 0 && s[0] == '+' do s = s[1:]
	strings.write_string(w, s)
}

// A comma before every field but the first of an object.
@(private)
field :: proc(w: ^strings.Builder, first: ^bool, name: string) {
	if !first^ do strings.write_byte(w, ',')
	first^ = false
	strings.write_byte(w, '"')
	strings.write_string(w, name)
	strings.write_string(w, `":`)
}
@(private)
field_u :: proc(w: ^strings.Builder, first: ^bool, name: string, v: u64) {
	if v == 0 do return
	field(w, first, name)
	strings.write_u64(w, v)
}
@(private)
field_s :: proc(w: ^strings.Builder, first: ^bool, name: string, s: string) {
	if s == "" do return
	field(w, first, name)
	write_str(w, s)
}

@(private)
write_size :: proc(w: ^strings.Builder, first: ^bool, name: string, s: Size) {
	if s == {} do return
	field(w, first, name)
	strings.write_byte(w, '{')
	f := true
	if s.kind != .Fit {field(w, &f, "k"); write_str(w, s.kind <= max(Size_Kind) ? SIZE_KIND_NAMES[s.kind] : "")}
	if s.v != 0 {field(w, &f, "v"); write_float(w, f64(s.v), 32)}
	if s.min != 0 {field(w, &f, "min"); write_float(w, f64(s.min), 32)}
	if s.max != 0 {field(w, &f, "max"); write_float(w, f64(s.max), 32)}
	strings.write_byte(w, '}')
}

// The node's fields (the object, from "k" on). t: for the children ("c", ui.full); nil in a put.
@(private)
write_node_body :: proc(w: ^strings.Builder, t: ^Tree, n: ^Node, s: Node_Strs, parent: Node_Id) {
	first := false // ui.full: after {"id":… (the caller's); a put: the brace is ours
	if t == nil {strings.write_byte(w, '{'); first = true}
	field(w, &first, "k")
	write_str(w, n.kind <= max(Node_Kind) ? NODE_KIND_NAMES[n.kind] : "")
	field_s(w, &first, "key", s.key)
	if parent != 0 {field(w, &first, "p"); write_id(w, parent)}
	if t != nil && n.first_child != 0 {
		field(w, &first, "c")
		strings.write_byte(w, '[')
		steps := 0
		for c := n.first_child; c != 0 && steps < len(t.nodes); c = t.nodes[c].next_sibling {
			if steps > 0 do strings.write_byte(w, ',')
			write_id(w, t.nodes[c].id)
			steps += 1
		}
		strings.write_byte(w, ']')
	}
	field_u(w, &first, "pv", u64(n.provider))
	field_u(w, &first, "cp", u64(n.component))
	if l := n.layout; l != {} {
		field(w, &first, "l")
		strings.write_byte(w, '{')
		f := true
		write_size(w, &f, "w", l.w)
		write_size(w, &f, "h", l.h)
		if l.pad != {} {field(w, &f, "pad"); fmt.sbprintf(w, "[%d,%d,%d,%d]", l.pad[0], l.pad[1], l.pad[2], l.pad[3])}
		field_u(w, &f, "gap", u64(l.gap))
		if l.dir != .Row {field(w, &f, "dir"); write_str(w, l.dir <= max(Dir) ? DIR_NAMES[l.dir] : "")}
		field_u(w, &f, "align", u64(l.align))
		field_u(w, &f, "justify", u64(l.justify))
		field_u(w, &f, "split", u64(l.split_ratio_key))
		strings.write_byte(w, '}')
	}
	if st := n.style; st != {} {
		field(w, &first, "s")
		strings.write_byte(w, '{')
		f := true
		field_u(w, &f, "bg", u64(st.bg))
		field_u(w, &f, "fg", u64(st.fg))
		field_u(w, &f, "border", u64(st.border))
		field_u(w, &f, "radius", u64(st.radius))
		field_u(w, &f, "weight", u64(st.weight))
		field_u(w, &f, "tone", u64(st.tone))
		field_u(w, &f, "motion", u64(st.motion))
		field_u(w, &f, "size", u64(st.size))
		field_u(w, &f, "bg_alpha", u64(st.bg_alpha))
		field_u(w, &f, "fg_alpha", u64(st.fg_alpha))
		field_u(w, &f, "border_alpha", u64(st.border_alpha))
		field_u(w, &f, "reveal", u64(st.reveal))
		strings.write_byte(w, '}')
	}
	if n.sem.role != 0 || n.sem.live != 0 || s.label != "" || s.desc != "" {
		field(w, &first, "sem")
		strings.write_byte(w, '{')
		f := true
		field_u(w, &f, "role", u64(n.sem.role))
		field_s(w, &f, "label", s.label)
		field_s(w, &f, "desc", s.desc)
		field_u(w, &f, "live", u64(n.sem.live))
		strings.write_byte(w, '}')
	}
	if n.focus != {} {
		field(w, &first, "f")
		strings.write_byte(w, '{')
		f := true
		if n.focus.focusable {field(w, &f, "on"); strings.write_string(w, "true")}
		if n.focus.order != 0 {field(w, &f, "order"); strings.write_i64(w, i64(n.focus.order))}
		field_u(w, &f, "nav", u64(n.focus.group_nav))
		field_u(w, &f, "shortcut", u64(n.focus.shortcut))
		strings.write_byte(w, '}')
	}
	field_s(w, &first, "t", s.text)
	field_s(w, &first, "i", s.icon)
	if n.events != {} {
		field(w, &first, "e")
		strings.write_byte(w, '{')
		f := true
		for r, e in n.events do field_u(w, &f, EVENT_NAMES[e], u64(r))
		strings.write_byte(w, '}')
	}
	if n.surface != {} {
		field(w, &first, "sf")
		strings.write_byte(w, '{')
		f := true
		field(w, &f, "k")
		write_str(w, n.surface.kind <= max(Surface_Kind) ? SURFACE_KIND_NAMES[n.surface.kind] : "")
		if n.surface.view != 0 {field(w, &f, "view"); write_id(w, Node_Id(n.surface.view))}
		field_u(w, &f, "vk", u64(n.surface.view_kind))
		strings.write_byte(w, '}')
	}
	if n.native != .None {field(w, &first, "n"); write_str(w, n.native <= max(Native_Kind) ? NATIVE_KIND_NAMES[n.native] : "")}
	if n.flags != {} {
		field(w, &first, "fl")
		strings.write_byte(w, '[')
		j := 0
		for fl in Node_Flag do if fl in n.flags {
			if j > 0 do strings.write_byte(w, ',')
			write_str(w, FLAG_NAMES[fl])
			j += 1
		}
		strings.write_byte(w, ']')
	}
	if s.file != "" || n.src.line != 0 || s.component_id != "" {
		field(w, &first, "src")
		strings.write_byte(w, '{')
		f := true
		field_s(w, &f, "file", s.file)
		field_u(w, &f, "line", u64(n.src.line))
		field_s(w, &f, "component", s.component_id)
		strings.write_byte(w, '}')
	}
	strings.write_byte(w, '}')
}

// {"id","args","kind"}, or null for a cleared slot. args_json is canonical JSON (written as is).
@(private)
write_action :: proc(w: ^strings.Builder, id, args_json: string, kind: u8) {
	if id == "" {strings.write_string(w, "null"); return}
	strings.write_string(w, `{"id":`)
	write_str(w, id)
	if args_json != "" {strings.write_string(w, `,"args":`); strings.write_string(w, args_json)}
	if kind != 0 {strings.write_string(w, `,"kind":`); strings.write_u64(w, u64(kind))}
	strings.write_byte(w, '}')
}

// {"hash","tokens":{name: value}} from t's theme (tokens nil) or from tokens.
@(private)
write_theme :: proc(w: ^strings.Builder, t: ^Tree, hash: u64, tokens: [][2]string) {
	strings.write_string(w, `{"hash":`)
	write_id(w, Node_Id(hash))
	strings.write_string(w, `,"tokens":{`)
	n := t != nil ? len(t.theme.tokens) : len(tokens)
	for i in 0 ..< n {
		if i > 0 do strings.write_byte(w, ',')
		name, value: string
		if t != nil do name, value = str_get(t, t.theme.tokens[i].name), str_get(t, t.theme.tokens[i].value)
		else do name, value = tokens[i][0], tokens[i][1]
		write_str(w, name)
		strings.write_byte(w, ':')
		write_str(w, value)
	}
	strings.write_string(w, "}}")
}

@(private)
write_diag :: proc(w: ^strings.Builder, provider, component, file: string, line: u32, level: u8, text: string) {
	strings.write_string(w, `{"provider":`)
	write_str(w, provider)
	f := false
	field_s(w, &f, "component", component)
	field_s(w, &f, "file", file)
	field_u(w, &f, "line", u64(line))
	field_u(w, &f, "level", u64(level))
	field_s(w, &f, "text", text)
	strings.write_byte(w, '}')
}

// s as canonical JSON (keys sorted, no whitespace, numbers in their shortest form, strings
// escaped as the encoder does): what action args are stored and sent as, so equal args are
// equal bytes. False when s is not JSON (or a number is not finite).
canonical_json :: proc(s: string, allocator := context.allocator) -> (string, bool) {
	arena: virtual.Arena
	if virtual.arena_init_growing(&arena) != nil do return "", false
	defer virtual.arena_destroy(&arena)
	return canonical_json_in(s, allocator, &arena)
}

@(private)
canonical_json_in :: proc(s: string, allocator: runtime.Allocator, arena: ^virtual.Arena) -> (string, bool) {
	if !ints_safe(s) do return "", false
	v, err := jg.parse_string(s, .JSON, true, virtual.arena_allocator(arena))
	if err != nil do return "", false
	w := strings.builder_make(allocator)
	if !write_value(&w, v) {
		strings.builder_destroy(&w)
		return "", false
	}
	return strings.to_string(w), true
}

// False when JSON text s has an integer literal outside ±MAX_SAFE_INT: what a JS client cannot
// read exactly, and (past 64 bits) what json.parse silently wraps. Run before parsing; skips
// strings, and leaves literals with a fraction or exponent to the float rules.
@(private)
ints_safe :: proc(s: string) -> bool {
	for i := 0; i < len(s); i += 1 {
		switch s[i] {
		case '"':
			for i += 1; i < len(s) && s[i] != '"'; i += 1 do if s[i] == '\\' do i += 1
		case '0' ..= '9':
			start := i
			for i < len(s) && s[i] >= '0' && s[i] <= '9' do i += 1
			if i < len(s) && (s[i] == '.' || s[i] == 'e' || s[i] == 'E') {
				for i < len(s) && strings.index_byte("0123456789.eE+-", s[i]) >= 0 do i += 1
			} else {
				if i - start > 16 do return false // 2^53 - 1 has 16 digits
				v, ok := strconv.parse_u64_of_base(s[start:i], 10)
				if !ok || v > MAX_SAFE_INT do return false
			}
			i -= 1
		}
	}
	return true
}

@(private)
write_value :: proc(w: ^strings.Builder, v: json.Value) -> bool {
	switch x in v {
	case json.Null: strings.write_string(w, "null")
	case json.Integer: strings.write_i64(w, x)
	case json.Float:
		if x != x || x - x != 0 do return false
		write_float(w, x, 64)
	case json.Boolean: strings.write_string(w, x ? "true" : "false")
	case json.String: write_str(w, x)
	case json.Array:
		strings.write_byte(w, '[')
		for e, i in x {
			if i > 0 do strings.write_byte(w, ',')
			if !write_value(w, e) do return false
		}
		strings.write_byte(w, ']')
	case json.Object:
		keys := make([dynamic]string, 0, len(x), context.temp_allocator)
		for k in x do append(&keys, k)
		slice.sort(keys[:])
		strings.write_byte(w, '{')
		for k, i in keys {
			if i > 0 do strings.write_byte(w, ',')
			write_str(w, k)
			strings.write_byte(w, ':')
			if !write_value(w, x[k]) do return false
		}
		strings.write_byte(w, '}')
	case: strings.write_string(w, "null")
	}
	return true
}

// ---- decoding ----

// A decode's state: the first error sticks, so a reader returns a zero value and goes on.
@(private)
Dec :: struct {
	err: string,
}

@(private)
fail :: proc(d: ^Dec, format: string, args: ..any) {
	if d.err == "" do d.err = fmt.tprintf(format, ..args)
}

@(private)
as_obj :: proc(d: ^Dec, v: json.Value, what: string) -> json.Object {
	o, ok := v.(json.Object)
	if !ok do fail(d, "%s: not an object", what)
	return o
}
@(private)
as_arr :: proc(d: ^Dec, v: json.Value, what: string) -> json.Array {
	a, ok := v.(json.Array)
	if !ok do fail(d, "%s: not an array", what)
	return a
}
@(private)
as_str :: proc(d: ^Dec, v: json.Value, what: string) -> string {
	s, ok := v.(json.String)
	if !ok do fail(d, "%s: not a string", what)
	return s
}
@(private)
as_uint :: proc(d: ^Dec, v: json.Value, what: string, limit: u64) -> u64 {
	i, ok := v.(json.Integer)
	if !ok || i < 0 || u64(i) > limit {
		fail(d, "%s: not an integer in 0..%d", what, limit)
		return 0
	}
	return u64(i)
}
@(private)
as_id :: proc(d: ^Dec, v: json.Value, what: string) -> u64 {
	s := as_str(d, v, what)
	if d.err != "" do return 0
	if len(s) < 3 || len(s) > 18 || s[0] != '0' || s[1] != 'x' {
		fail(d, "%s: not a 0x hex id", what)
		return 0
	}
	x: u64
	for c in transmute([]u8)s[2:] {
		digit: u64
		switch c {
		case '0' ..= '9': digit = u64(c - '0')
		case 'a' ..= 'f': digit = u64(c - 'a' + 10)
		case 'A' ..= 'F': digit = u64(c - 'A' + 10)
		case:
			fail(d, "%s: not a 0x hex id", what)
			return 0
		}
		x = x << 4 | digit
	}
	return x
}
@(private)
as_name :: proc(d: ^Dec, v: json.Value, names: []string, what: string) -> int {
	s := as_str(d, v, what)
	if d.err != "" do return 0
	for n, i in names do if n == s do return i
	fail(d, "%s: unknown %q", what, s)
	return 0
}
@(private)
as_f32 :: proc(d: ^Dec, v: json.Value, what: string) -> f32 {
	#partial switch x in v {
	case json.Integer: return f32(x)
	case json.Float:
		if x != x || x - x != 0 || abs(x) > f64(max(f32)) do break
		return f32(x)
	}
	fail(d, "%s: not a finite number", what)
	return 0
}
@(private)
opt_uint :: proc(d: ^Dec, o: json.Object, key: string, limit: u64) -> u64 {
	v, ok := o[key]
	return ok ? as_uint(d, v, key, limit) : 0
}
@(private)
opt_str :: proc(d: ^Dec, o: json.Object, key: string) -> string {
	v, ok := o[key]
	return ok ? as_str(d, v, key) : ""
}
@(private)
need :: proc(d: ^Dec, o: json.Object, key: string) -> json.Value {
	v, ok := o[key]
	if !ok do fail(d, "%q missing", key)
	return v
}

// Parses s (guarded by jsonguard) into an arena the caller destroys.
@(private)
parse_message :: proc(d: ^Dec, s: string, arena: ^virtual.Arena, type: string) -> json.Object {
	if virtual.arena_init_growing(arena) != nil {
		fail(d, "out of memory")
		return nil
	}
	if !ints_safe(s) {
		fail(d, "an unsafe integer (outside ±(2^53 - 1))")
		return nil
	}
	v, err := jg.parse_string(s, .JSON, true, virtual.arena_allocator(arena))
	if err != nil {
		fail(d, "not JSON (%v)", err)
		return nil
	}
	o := as_obj(d, v, "the message")
	if d.err != "" do return nil
	if as_uint(d, need(d, o, "v"), "v", max(u64)) != IR_WIRE && d.err == "" do fail(d, "wire version is not %d", IR_WIRE)
	if t := as_str(d, need(d, o, "type"), "type"); d.err == "" && t != type do fail(d, "type %q, not %q", t, type)
	return o
}

// A node's fields from a node object, strings borrowed from the parse.
@(private)
read_node_body :: proc(d: ^Dec, o: json.Object) -> (n: Node, s: Node_Strs, parent: Node_Id) {
	n.kind = Node_Kind(as_name(d, need(d, o, "k"), slice.enumerated_array(&NODE_KIND_NAMES), "k"))
	s.key = opt_str(d, o, "key")
	if v, ok := o["p"]; ok do parent = Node_Id(as_id(d, v, "p"))
	n.provider = u16(opt_uint(d, o, "pv", u64(max(u16))))
	n.component = u16(opt_uint(d, o, "cp", u64(max(u16))))
	if v, ok := o["l"]; ok {
		l := as_obj(d, v, "l")
		size :: proc(d: ^Dec, l: json.Object, key: string) -> (s: Size) {
			v, ok := l[key]
			if !ok do return
			o := as_obj(d, v, key)
			if k, ok := o["k"]; ok do s.kind = Size_Kind(as_name(d, k, slice.enumerated_array(&SIZE_KIND_NAMES), "size k"))
			if x, ok := o["v"]; ok do s.v = as_f32(d, x, "v")
			if x, ok := o["min"]; ok do s.min = as_f32(d, x, "min")
			if x, ok := o["max"]; ok do s.max = as_f32(d, x, "max")
			return
		}
		n.layout.w = size(d, l, "w")
		n.layout.h = size(d, l, "h")
		if p, ok := l["pad"]; ok {
			a := as_arr(d, p, "pad")
			if d.err == "" && len(a) != 4 do fail(d, "pad: not 4 numbers")
			if d.err == "" do for x, i in a do n.layout.pad[i] = u16(as_uint(d, x, "pad", u64(max(u16))))
		}
		n.layout.gap = u16(opt_uint(d, l, "gap", u64(max(u16))))
		if v, ok := l["dir"]; ok do n.layout.dir = Dir(as_name(d, v, slice.enumerated_array(&DIR_NAMES), "dir"))
		n.layout.align = u8(opt_uint(d, l, "align", 255))
		n.layout.justify = u8(opt_uint(d, l, "justify", 255))
		n.layout.split_ratio_key = u32(opt_uint(d, l, "split", u64(max(u32))))
	}
	if v, ok := o["s"]; ok {
		st := as_obj(d, v, "s")
		n.style.bg = Token(opt_uint(d, st, "bg", u64(max(u16))))
		n.style.fg = Token(opt_uint(d, st, "fg", u64(max(u16))))
		n.style.border = Token(opt_uint(d, st, "border", u64(max(u16))))
		n.style.radius = Token(opt_uint(d, st, "radius", u64(max(u16))))
		n.style.weight = u8(opt_uint(d, st, "weight", 255))
		n.style.tone = u8(opt_uint(d, st, "tone", 255))
		n.style.motion = u8(opt_uint(d, st, "motion", 255))
		n.style.size = u8(opt_uint(d, st, "size", 255))
		n.style.bg_alpha = u8(opt_uint(d, st, "bg_alpha", 255))
		n.style.fg_alpha = u8(opt_uint(d, st, "fg_alpha", 255))
		n.style.border_alpha = u8(opt_uint(d, st, "border_alpha", 255))
		n.style.reveal = u8(opt_uint(d, st, "reveal", 255))
	}
	if v, ok := o["sem"]; ok {
		sem := as_obj(d, v, "sem")
		n.sem.role = u8(opt_uint(d, sem, "role", 255))
		s.label = opt_str(d, sem, "label")
		s.desc = opt_str(d, sem, "desc")
		n.sem.live = u8(opt_uint(d, sem, "live", 255))
	}
	if v, ok := o["f"]; ok {
		f := as_obj(d, v, "f")
		if on, ok := f["on"]; ok {
			b, isb := on.(json.Boolean)
			if !isb do fail(d, "f.on: not a boolean")
			n.focus.focusable = b
		}
		if x, ok := f["order"]; ok {
			i, isi := x.(json.Integer)
			if !isi || i < i64(min(i16)) || i > i64(max(i16)) do fail(d, "f.order: not an i16")
			else do n.focus.order = i16(i)
		}
		n.focus.group_nav = u8(opt_uint(d, f, "nav", 255))
		n.focus.shortcut = u8(opt_uint(d, f, "shortcut", 255))
	}
	s.text = opt_str(d, o, "t")
	s.icon = opt_str(d, o, "i")
	if v, ok := o["e"]; ok {
		e := as_obj(d, v, "e")
		for name, ek in EVENT_NAMES do n.events[ek] = Action_Ref(opt_uint(d, e, name, MAX_ACTIONS))
	}
	if v, ok := o["sf"]; ok {
		sf := as_obj(d, v, "sf")
		n.surface.kind = Surface_Kind(as_name(d, need(d, sf, "k"), slice.enumerated_array(&SURFACE_KIND_NAMES), "sf.k"))
		if x, ok := sf["view"]; ok do n.surface.view = as_id(d, x, "sf.view")
		n.surface.view_kind = u8(opt_uint(d, sf, "vk", 255))
	}
	if v, ok := o["n"]; ok do n.native = Native_Kind(as_name(d, v, slice.enumerated_array(&NATIVE_KIND_NAMES), "n"))
	if v, ok := o["fl"]; ok {
		for x in as_arr(d, v, "fl") do n.flags += {Node_Flag(as_name(d, x, slice.enumerated_array(&FLAG_NAMES), "fl"))}
	}
	if v, ok := o["src"]; ok {
		src := as_obj(d, v, "src")
		s.file = opt_str(d, src, "file")
		s.component_id = opt_str(d, src, "component")
		n.src.line = u32(opt_uint(d, src, "line", u64(max(u32))))
	}
	return
}

@(private)
read_action :: proc(d: ^Dec, v: json.Value) -> (id, args: string, kind: u8) {
	if _, null := v.(json.Null); null do return
	o := as_obj(d, v, "action")
	id = as_str(d, need(d, o, "id"), "action id")
	if d.err == "" && id == "" do fail(d, "an action with an empty id")
	if a, ok := o["args"]; ok {
		w := strings.builder_make(context.temp_allocator)
		if !write_value(&w, a) do fail(d, "action args: a number that is not finite")
		args = strings.to_string(w)
	}
	kind = u8(opt_uint(d, o, "kind", 255))
	return
}

@(private)
read_theme :: proc(d: ^Dec, v: json.Value) -> (hash: u64, tokens: [][2]string) {
	o := as_obj(d, v, "theme")
	hash = as_id(d, need(d, o, "hash"), "theme hash")
	toks := as_obj(d, need(d, o, "tokens"), "theme tokens")
	if d.err != "" do return
	if len(toks) > int(max(u16)) {
		fail(d, "theme: too many tokens")
		return
	}
	tokens = make([][2]string, len(toks), context.temp_allocator)
	i := 0
	for k, val in toks {
		tokens[i] = {k, as_str(d, val, "token value")}
		i += 1
	}
	slice.sort_by(tokens, proc(a, b: [2]string) -> bool {return a[0] < b[0]})
	return
}

@(private)
read_diag :: proc(d: ^Dec, v: json.Value) -> (g: Diag) {
	o := as_obj(d, v, "diag")
	g.provider = as_str(d, need(d, o, "provider"), "diag provider")
	g.component = opt_str(d, o, "component")
	g.file = opt_str(d, o, "file")
	g.line = u32(opt_uint(d, o, "line", u64(max(u32))))
	g.level = u8(opt_uint(d, o, "level", 255))
	g.text = opt_str(d, o, "text")
	return
}

// A ui.full message into a tree (allocated with allocator; tree_destroy it), which must pass
// uiir_check; else err (temp-allocated) and nothing to free. One part only: reassembling a
// chunked ui.full is the transport's.
decode_full :: proc(s: string, allocator := context.allocator) -> (t: Tree, err: string) {
	d: Dec
	arena: virtual.Arena
	defer virtual.arena_destroy(&arena)
	o := parse_message(&d, s, &arena, "ui.full")
	if d.err != "" do return {}, d.err
	if (opt_uint(&d, o, "part", max(u64)) > 1 || opt_uint(&d, o, "parts", max(u64)) > 1) && d.err == "" do fail(&d, "a part of a chunked ui.full")
	tree_init(&t, allocator)
	t.generation = as_uint(&d, need(&d, o, "gen"), "gen", MAX_SAFE_INT)
	t.base_generation = opt_uint(&d, o, "base", MAX_SAFE_INT)
	t.view_rev = as_uint(&d, need(&d, o, "view_rev"), "view_rev", MAX_SAFE_INT)
	t.api = u16(as_uint(&d, need(&d, o, "api"), "api", u64(max(u16))))
	t.profile = u8(as_name(&d, need(&d, o, "profile"), PROFILE_NAMES[:], "profile"))
	hash, tokens := read_theme(&d, need(&d, o, "theme"))
	t.theme.hash = hash
	for tok in tokens do append(&t.theme.tokens, Theme_Token{str_put(&t, tok[0]), str_put(&t, tok[1])})
	if v, ok := o["providers"]; ok {
		for pv in as_arr(&d, v, "providers") {
			po := as_obj(&d, pv, "provider")
			if d.err != "" do break
			p := Provider {
				id         = str_put(&t, as_str(&d, need(&d, po, "id"), "provider id")),
				trust      = Trust(as_name(&d, need(&d, po, "trust"), slice.enumerated_array(&TRUST_NAMES), "trust")),
				generation = opt_uint(&d, po, "gen", MAX_SAFE_INT),
			}
			if h := opt_str(&d, po, "hash"); h != "" {
				if len(h) != 64 do fail(&d, "provider hash: not 64 hex digits")
				else do for i in 0 ..< 32 {
					b, ok := strconv.parse_u64_of_base(h[2 * i:][:2], 16)
					if !ok do fail(&d, "provider hash: not hex")
					p.hash[i] = u8(b)
				}
			}
			append(&t.providers, p)
		}
	}
	if v, ok := o["actions"]; ok {
		acts := as_arr(&d, v, "actions")
		if len(acts) > MAX_ACTIONS do fail(&d, "actions over MAX_ACTIONS")
		if d.err == "" do for av in acts {
			id, args, kind := read_action(&d, av)
			append(&t.actions, Action{str_put(&t, id), str_put(&t, args), kind})
		}
	}
	if v, ok := o["diags"]; ok {
		for dv in as_arr(&d, v, "diags") {
			g := read_diag(&d, dv)
			p := -1
			for q, i in t.providers do if str_get(&t, q.id) == g.provider do p = i
			if p < 0 && d.err == "" do fail(&d, "diag: no provider %q", g.provider)
			if d.err != "" do break
			append(&t.diags, Diagnostic{u16(p), str_put(&t, g.component), {str_put(&t, g.file), g.line}, g.level, str_put(&t, g.text)})
		}
	}
	// nodes in array order; parents from "p", the chains from "c"
	nodes := as_arr(&d, need(&d, o, "nodes"), "nodes")
	if len(nodes) > MAX_NODES do fail(&d, "nodes over MAX_NODES")
	ids := make(map[Node_Id]u32, len(nodes), context.temp_allocator)
	parents := make([]Node_Id, len(nodes) + 1, context.temp_allocator)
	if d.err == "" do for nv, i in nodes {
		no := as_obj(&d, nv, "node")
		if d.err != "" do break
		id := Node_Id(as_id(&d, need(&d, no, "id"), "node id"))
		n, ns, parent := read_node_body(&d, no)
		if d.err != "" do break
		if id == 0 || id in ids {
			fail(&d, "node id %x: zero or twice", u64(id))
			break
		}
		n.id = id
		node_put_strs(&t, &n, ns)
		ids[id] = u32(i + 1)
		parents[i + 1] = parent
		append(&t.nodes, n)
	}
	if d.err == "" do for nv, i in nodes {
		no := nv.(json.Object)
		if p := parents[i + 1]; p != 0 {
			pi, ok := ids[p]
			if !ok {fail(&d, "node %x: no parent %x", u64(t.nodes[i + 1].id), u64(p)); break}
			t.nodes[i + 1].parent = pi
		}
		cv, has := no["c"]
		if !has do continue
		prev := u32(0)
		for k in as_arr(&d, cv, "c") {
			c, ok := ids[Node_Id(as_id(&d, k, "child id"))]
			if !ok && d.err == "" do fail(&d, "node %x: an unknown child", u64(t.nodes[i + 1].id))
			if d.err != "" do break
			if prev == 0 do t.nodes[i + 1].first_child = c
			else do t.nodes[prev].next_sibling = c
			prev = c
		}
		if d.err != "" do break
	}
	if v, ok := o["root"]; ok && d.err == "" {
		r, found := ids[Node_Id(as_id(&d, v, "root"))]
		if !found && d.err == "" do fail(&d, "the root is not a node")
		t.root = r
	}
	if d.err == "" do if msg := uiir_check(&t); msg != "" do fail(&d, "%s", msg)
	if d.err != "" {
		tree_destroy(&t)
		return {}, d.err
	}
	return t, ""
}

// A ui.patch message: its ops and their strings are allocated with allocator (use an arena and
// free it whole). err (temp-allocated) when it is not a well-formed ui.patch.
decode_patch :: proc(s: string, allocator := context.allocator) -> (p: Patch, err: string) {
	d: Dec
	arena: virtual.Arena
	defer virtual.arena_destroy(&arena)
	o := parse_message(&d, s, &arena, "ui.patch")
	if d.err != "" do return {}, d.err
	p.base = as_uint(&d, need(&d, o, "base"), "base", MAX_SAFE_INT)
	p.gen = as_uint(&d, need(&d, o, "gen"), "gen", MAX_SAFE_INT)
	p.view_rev = as_uint(&d, need(&d, o, "view_rev"), "view_rev", MAX_SAFE_INT)
	ops_v := as_arr(&d, need(&d, o, "ops"), "ops")
	if len(ops_v) > 4 * MAX_NODES + MAX_ACTIONS do fail(&d, "too many ops")
	if d.err != "" do return {}, d.err
	ops := make([dynamic]Patch_Op, 0, len(ops_v), allocator)
	clone :: proc(s: string, a: runtime.Allocator) -> string {return strings.clone(s, a)}
	for ov in ops_v {
		a := as_arr(&d, ov, "op")
		if d.err == "" && (len(a) < 2 || len(a) > 3) do fail(&d, "an op is not 2 or 3 items")
		if d.err != "" do break
		name := as_str(&d, a[0], "op name")
		argc := 2
		switch name {
		case "put":
			argc = 3
			if len(a) != 3 do break
			n, ns, parent := read_node_body(&d, as_obj(&d, a[2], "put"))
			ns = {clone(ns.key, allocator), clone(ns.label, allocator), clone(ns.desc, allocator), clone(ns.text, allocator), clone(ns.icon, allocator), clone(ns.file, allocator), clone(ns.component_id, allocator)}
			id := Node_Id(as_id(&d, a[1], "put id"))
			n.id = id
			append(&ops, Put{id, parent, n, ns})
		case "kids":
			argc = 3
			if len(a) != 3 do break
			kv := as_arr(&d, a[2], "kids")
			kids := make([]Node_Id, len(kv), allocator)
			for k, i in kv do kids[i] = Node_Id(as_id(&d, k, "kid"))
			append(&ops, Kids{Node_Id(as_id(&d, a[1], "kids id")), kids})
		case "text":
			argc = 3
			if len(a) != 3 do break
			append(&ops, Text{Node_Id(as_id(&d, a[1], "text id")), clone(as_str(&d, a[2], "text"), allocator)})
		case "del":
			append(&ops, Del{Node_Id(as_id(&d, a[1], "del id"))})
		case "act":
			argc = 3
			if len(a) != 3 do break
			index := u32(as_uint(&d, a[1], "act index", MAX_ACTIONS))
			id, args, kind := read_action(&d, a[2])
			append(&ops, Act{index, clone(id, allocator), clone(args, allocator), kind})
		case "theme":
			hash, tokens := read_theme(&d, a[1])
			toks := make([][2]string, len(tokens), allocator)
			for tok, i in tokens do toks[i] = {clone(tok[0], allocator), clone(tok[1], allocator)}
			append(&ops, Theme{hash, toks})
		case "diag":
			g := read_diag(&d, a[1])
			append(&ops, Diag{clone(g.provider, allocator), clone(g.component, allocator), clone(g.file, allocator), g.line, g.level, clone(g.text, allocator)})
		case:
			if d.err == "" do fail(&d, "unknown op %q", name)
		}
		if d.err == "" && len(a) != argc do fail(&d, "op %q: %d items", name, len(a))
		if d.err != "" do break
	}
	if d.err != "" do return {}, d.err
	p.ops = ops[:]
	return
}
