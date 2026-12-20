// The shared UI IR (docs/programmable-ide/W01-ARCHITECTURE.md §3.3): the node tree a Lua
// component renders into, that the window lays out natively and the core sends to web clients
// as ui.full / ui.patch (§3.4, codec.odin). Pure: imports only base:*, core:* and ../jsonguard,
// so the core may link it (scripts/check-core-boundary.sh).
//
// A Tree owns its strings (Tree.strings; a Str is an offset and length into it), so nothing a
// VM made outlives the render. Nodes live in Tree.nodes; index 0 is a zero sentinel, and the
// links (parent, first_child, next_sibling) are indices, 0 = none. Tree_Builder makes a tree
// with O(1) checks per write; uiir_check (validate.odin) checks a whole tree.
package uiir

import "core:unicode/utf8"
import "core:mem/virtual"

API_REVISION :: 1
IR_WIRE :: 1
MAX_NODES :: 20_000
MAX_NODES_PER_COMPONENT :: 4_000
MAX_DEPTH :: 64
MAX_TEXT :: 16 * 1024 // bytes in one Str
MAX_STRINGS :: 4 * 1024 * 1024 // bytes in Tree.strings
MAX_ACTIONS :: 8_192
// Counters (generations, revisions, line numbers) go on the wire as JSON numbers: a JS client
// reads them exactly only up to 2^53 - 1.
MAX_SAFE_INT :: 1 << 53 - 1
PROFILE_NAMES := [?]string{"desktop", "compact"}

// Width in logical points after text scaling. An older subscription has no size.
width_class :: proc(width: int) -> string {
	if width <= 0 || width >= 1200 do return "wide"
	return width >= 960 ? "medium" : "narrow"
}

// fnv1a64(provider ‖ 0 ‖ parent (8 bytes, little-endian) ‖ 0 ‖ key); 0 means none, never an id.
Node_Id :: distinct u64

node_id_make :: proc(provider: string, parent: Node_Id, key: string) -> Node_Id {
	h := u64(0xcbf29ce484222325)
	for i in 0 ..< len(provider) do h = (h ~ u64(provider[i])) * 0x100000001b3
	h = (h ~ 0) * 0x100000001b3
	for i in 0 ..< 8 do h = (h ~ (u64(parent) >> (8 * uint(i)) & 0xff)) * 0x100000001b3
	h = (h ~ 0) * 0x100000001b3
	for i in 0 ..< len(key) do h = (h ~ u64(key[i])) * 0x100000001b3
	return Node_Id(h == 0 ? 1 : h)
}

Node_Kind :: enum u8 {
	None, Row, Column, Stack, Grid, Split, Scroll, Spacer, Separator,
	Text, Icon, Badge, Markdown, Diff, Button, Toggle, Field, Menu, Menu_Item,
	Tree, Tree_Item, Tabs, Tab, Table, Dialog, Tooltip, Focus_Group, Slot, Surface, Native,
}
Surface_Kind :: enum u8 {None, Terminal, Editor, Browser, Image, Diff, App, Markdown}
Native_Kind :: enum u8 {None, Approval, Origin_Label, Attention, Recovery}
Token :: distinct u16 // 1-based index into Tree.theme.tokens; 0 = unset
Size_Kind :: enum u8 {Fit, Grow, Fixed, Percent}
Size :: struct {
	kind:     Size_Kind,
	v:        f32,
	min, max: f32,
}
Dir :: enum u8 {Row, Column}
Layout :: struct {
	w, h:            Size,
	pad:             [4]u16,
	gap:             u16,
	dir:             Dir,
	align, justify:  u8,
	split_ratio_key: u32,
}
Style :: struct {
	bg, fg, border, radius: Token,
	weight, tone, motion:   u8,
	size:                   u8, // 0 unset (body, or caption for secondary/muted text), else UI_SIZE_NAMES
	// A tint ("accent/12"): the token's colour at this percent of its own alpha, 0 = as the
	// theme gives it, else TINT_MIN..TINT_MAX; set only beside its token.
	bg_alpha, fg_alpha, border_alpha: u8,
	// reveal = "hover": 0 always drawn, REVEAL_HOVER laid out but drawn and hit only while its
	// scope (its parent) is hovered, has focus within, is selected or holds an open menu's trigger.
	reveal: u8,
}
REVEAL_HOVER :: 1
// reveal is for small row actions (UI-API.md): never on what floats in its own layer, scrolls,
// stacks, splits or places a component, a surface or a native. A tooltip may be inside a reveal
// node (its host's), not be one; the walker also refuses these, and clip = true, inside one.
REVEAL_REFUSED :: bit_set[Node_Kind]{.Stack, .Split, .Scroll, .Menu, .Dialog, .Tooltip, .Slot, .Surface, .Native}
TINT_MIN :: 1
TINT_MAX :: 99

// Splits a colour prop's value: "accent" -> ("accent", 0), "accent/12" -> ("accent", 12).
// ok false for a malformed tint: an empty name, or a suffix that is not 1..99 written in
// decimal without a leading zero ("accent/", "accent/0", "accent/100", "accent/07", "accent/x",
// "accent/12/3"). The name is not looked up here.
token_tint_split :: proc(s: string) -> (name: string, pct: u8, ok: bool) {
	slash := -1
	for i in 0 ..< len(s) do if s[i] == '/' {slash = i; break}
	if slash < 0 do return s, 0, true
	digits := s[slash + 1:]
	if slash == 0 || len(digits) == 0 || len(digits) > 2 || digits[0] == '0' do return "", 0, false
	v := 0
	for ch in transmute([]u8)digits {
		if ch < '0' || ch > '9' do return "", 0, false
		v = v * 10 + int(ch - '0')
	}
	return s[:slash], u8(v), true
}
Semantics :: struct {
	role:        u8,
	label, desc: Str,
	live:        u8,
}
Focus :: struct {
	focusable: bool,
	order:     i16,
	group_nav: u8,
	shortcut:  u8, // 0 none, otherwise SHORTCUT_NAMES index
}
Str :: struct {
	off, len: u32,
} // into Tree.strings
Action_Ref :: distinct u32 // index into Tree.actions; 0 = none
Event_Kind :: enum u8 {Press, Change, Submit, Select, Toggle, Drop, Context, Double_Click, Drag}
Source_Loc :: struct {
	file: Str,
	line: u32,
}
// Mirror: a read-only placeholder for a view another surface node holds interactively (one
// interactive attachment per view, §3.2).
// Wire indices: append only. The desktop browser reads 9…17 on tabs, 18…23 on sessions.
SHORTCUT_NAMES := [?]string{
	"", "f2", "cmd+backspace", "j", "k", "cmd+z", "a", "d", "x",
	"cmd+1", "cmd+2", "cmd+3", "cmd+4", "cmd+5", "cmd+6", "cmd+7", "cmd+8", "cmd+9",
	"opt+cmd+1", "opt+cmd+2", "opt+cmd+3", "opt+cmd+4", "opt+cmd+5", "opt+cmd+6",
	"cmd+c", "cmd+x", "cmd+v", "cmd+d", "cmd+a", "space",
}

Node_Flag :: enum u8 {Hidden, Clip, Wrap, Selected, Disabled, Modal, Mirror, Replace_Parent, Code, Save_Key, File_Keys, No_Dismiss, Elide_End, Elide_Middle, End_Sheet, Tabular}
Node_Flags :: bit_set[Node_Flag;u32]
Surface :: struct {
	kind:      Surface_Kind,
	view:      u64, // tab id or doc id
	view_kind: u8,
}

Node :: struct {
	id:                                Node_Id,
	key:                               Str,
	kind:                              Node_Kind,
	parent, first_child, next_sibling: u32, // indices; 0 = none (index 0 is a sentinel)
	provider:                          u16, // index into Tree.providers
	component:                         u16,
	component_id:                      Str, // on a placement root only: the component that rendered it
	layout:                            Layout,
	style:                             Style,
	sem:                               Semantics,
	focus:                             Focus,
	text, icon:                        Str,
	events:                            [Event_Kind]Action_Ref,
	surface:                           Surface,
	native:                            Native_Kind,
	flags:                             Node_Flags,
	src:                               Source_Loc,
}
// A node's strings as Odin strings (builder input, Put ops, borrowed from a tree by node_strs).
Node_Strs :: struct {
	key, label, desc, text, icon, file, component_id: string,
}

// args_json: canonical JSON (canonical_json), or "" for none. An empty id is a cleared slot.
Action :: struct {
	id, args_json: Str,
	kind:          u8,
}
Trust :: enum u8 {Bundled, User, Mod}

// Local UI code owned by Deckhand itself or the local user's <data_dir>/ui/ overrides.
// Third-party mods (.Mod) are never local UI and stay strictly sandboxed.
trust_is_local_ui :: proc(trust: Trust) -> bool {
	return trust == .Bundled || trust == .User
}
Provider :: struct {
	id:         Str,
	trust:      Trust,
	generation: u64,
	hash:       [32]u8,
}
Diagnostic :: struct {
	provider:  u16,
	component: Str,
	src:       Source_Loc,
	level:     u8,
	text:      Str,
}
// Tokens sorted by name, unique: Token(i) names tokens[i - 1], on both ends of the wire.
Theme_Token :: struct {
	name, value: Str,
}
Theme_Tokens :: struct {
	hash:   u64,
	tokens: [dynamic]Theme_Token,
}

Tree :: struct {
	generation, base_generation: u64,
	view_rev:                    u64, // the State.version composed against
	api:                         u16,
	profile:                     u8,
	root:                        u32,
	nodes:                       [dynamic]Node, // [0] is a zero sentinel
	strings:                     [dynamic]u8,
	actions:                     [dynamic]Action, // [0] is a zero sentinel
	providers:                   [dynamic]Provider,
	diags:                       [dynamic]Diagnostic,
	theme:                       Theme_Tokens,
}

tree_init :: proc(t: ^Tree, allocator := context.allocator) {
	t^ = Tree {
		api       = API_REVISION,
		nodes     = make([dynamic]Node, 1, 16, allocator),
		strings   = make([dynamic]u8, allocator),
		actions   = make([dynamic]Action, 1, 4, allocator),
		providers = make([dynamic]Provider, allocator),
		diags     = make([dynamic]Diagnostic, allocator),
	}
	t.theme.tokens = make([dynamic]Theme_Token, allocator)
}

tree_destroy :: proc(t: ^Tree) {
	delete(t.nodes)
	delete(t.strings)
	delete(t.actions)
	delete(t.providers)
	delete(t.diags)
	delete(t.theme.tokens)
	t^ = {}
}

tree_clone :: proc(t: ^Tree, allocator := context.allocator) -> (c: Tree) {
	c = t^
	c.nodes = make([dynamic]Node, len(t.nodes), max(len(t.nodes), 1), allocator)
	copy(c.nodes[:], t.nodes[:])
	c.strings = make([dynamic]u8, len(t.strings), max(len(t.strings), 1), allocator)
	copy(c.strings[:], t.strings[:])
	c.actions = make([dynamic]Action, len(t.actions), max(len(t.actions), 1), allocator)
	copy(c.actions[:], t.actions[:])
	c.providers = make([dynamic]Provider, len(t.providers), max(len(t.providers), 1), allocator)
	copy(c.providers[:], t.providers[:])
	c.diags = make([dynamic]Diagnostic, len(t.diags), max(len(t.diags), 1), allocator)
	copy(c.diags[:], t.diags[:])
	c.theme.tokens = make([dynamic]Theme_Token, len(t.theme.tokens), max(len(t.theme.tokens), 1), allocator)
	copy(c.theme.tokens[:], t.theme.tokens[:])
	return
}

// The text of s (borrowed from t; "" when out of bounds: uiir_check reports that).
str_get :: proc(t: ^Tree, s: Str) -> string {
	if u64(s.off) + u64(s.len) > u64(len(t.strings)) do return ""
	return string(t.strings[s.off:][:s.len])
}

node_strs :: proc(t: ^Tree, n: ^Node) -> Node_Strs {
	return {
		key = str_get(t, n.key),
		label = str_get(t, n.sem.label),
		desc = str_get(t, n.sem.desc),
		text = str_get(t, n.text),
		icon = str_get(t, n.icon),
		file = str_get(t, n.src.file),
		component_id = str_get(t, n.component_id),
	}
}

// Appends s to t.strings (no limits checked: the builder checks at the write, uiir_check after).
@(private)
str_put :: proc(t: ^Tree, s: string) -> Str {
	if len(s) == 0 do return {}
	off := len(t.strings)
	append(&t.strings, s)
	return {u32(off), u32(len(s))}
}

@(private)
node_put_strs :: proc(t: ^Tree, n: ^Node, s: Node_Strs) {
	n.key = str_put(t, s.key)
	n.sem.label = str_put(t, s.label)
	n.sem.desc = str_put(t, s.desc)
	n.text = str_put(t, s.text)
	n.icon = str_put(t, s.icon)
	n.src.file = str_put(t, s.file)
	n.component_id = str_put(t, s.component_id)
}

// n without its links and strings: what two trees' versions of a node are compared on.
@(private)
node_strip :: proc(n: Node) -> Node {
	n := n
	n.parent, n.first_child, n.next_sibling = 0, 0, 0
	n.key, n.text, n.icon, n.sem.label, n.sem.desc, n.src.file, n.component_id = {}, {}, {}, {}, {}, {}, {}
	return n
}

// Builds a tree in pre-order (open a node, its children, close it), checking each write in
// O(1): limits, unique ids, kinds, references to providers/tokens/actions already added, one
// interactive surface per view, Native only from a Bundled provider. The first refusal sticks
// (later writes do nothing) and builder_finish returns it. Ids: Node.id, or when 0,
// node_id_make(provider id, parent id, key).
Tree_Builder :: struct {
	tree:          Tree,
	args_arena:    ^virtual.Arena, // action parser scratch, reset between rows
	stack:         [dynamic][2]u32, // open nodes: index, last child
	ids:           map[Node_Id]u32,
	views:         map[[2]u64]u32, // interactive surface (view_kind, view) -> node
	per_component: map[u32]int,
	err:           string,
	// Stable action slots (builder_reuse_actions): an action the previous tree had keeps its slot,
	// so a node whose action did not change keeps its event refs and a patch never re-puts it
	// because an action was added or removed before it. reuse: each action's free slots there,
	// highest first (pop: lowest); free: the slots empty there, highest first.
	// drained: the table filled and every slot still in reuse moved to free (once per build).
	reuse:         map[Action_Key][dynamic]u32,
	free:          [dynamic]u32,
	drained:       bool,
}

// An action's identity for builder_reuse_actions (strings: the previous tree's, alive while
// the builder runs).
Action_Key :: struct {
	id, args: string,
	kind:     u8,
}

builder_init :: proc(b: ^Tree_Builder, generation: u64 = 1, view_rev: u64 = 0, profile: u8 = 0, allocator := context.allocator) {
	b^ = {}
	tree_init(&b.tree, allocator)
	b.tree.generation, b.tree.view_rev, b.tree.profile = generation, view_rev, profile
	b.stack = make([dynamic][2]u32, allocator)
	b.ids = make(map[Node_Id]u32, allocator)
	b.views = make(map[[2]u64]u32, allocator)
	b.per_component = make(map[u32]int, allocator)
}

// Frees the builder (and its tree unless builder_finish handed it out).
builder_destroy :: proc(b: ^Tree_Builder) {
	tree_destroy(&b.tree)
	if b.args_arena != nil {
		virtual.arena_destroy(b.args_arena)
		free(b.args_arena, b.stack.allocator)
	}
	delete(b.stack)
	delete(b.ids)
	delete(b.views)
	delete(b.per_component)
	for _, v in b.reuse do delete(v)
	delete(b.reuse)
	delete(b.free)
	b^ = {}
}

// Offers the previous tree's action slots (call before the first builder_action; prev must
// outlive the builder): an identical action (id, args, kind) takes its old slot, one per use in
// pre-order, and a new one takes a slot that was empty there, else the end (else, the table at
// MAX_ACTIONS, a slot an old action left: only more than MAX_ACTIONS live actions is refused). Slots no action took
// stay empty (cleared: a patch's Act clears them on the client) and the trailing ones are
// trimmed (builder_finish), so the table never grows past the live actions plus one build's
// churn. A table over half of MAX_ACTIONS that is mostly empty is compacted instead: no reuse,
// dense from 1 (one larger patch, then stable again).
builder_reuse_actions :: proc(b: ^Tree_Builder, prev: ^Tree) {
	if b.err != "" || prev == nil || len(prev.actions) <= 1 || len(b.tree.actions) != 1 do return
	live := 0
	for a in prev.actions[1:] do if a.id.len != 0 do live += 1
	slots := len(prev.actions) - 1
	if slots > MAX_ACTIONS / 2 && live * 2 < slots do return
	allocator := b.tree.actions.allocator
	if b.reuse == nil do b.reuse = make(map[Action_Key][dynamic]u32, allocator)
	if b.free.allocator.procedure == nil do b.free = make([dynamic]u32, allocator)
	for i := len(prev.actions) - 1; i >= 1; i -= 1 {
		a := prev.actions[i]
		if a.id.len == 0 {
			append(&b.free, u32(i))
			continue
		}
		k := Action_Key{str_get(prev, a.id), str_get(prev, a.args_json), a.kind}
		list, ok := &b.reuse[k]
		if !ok {
			b.reuse[k] = make([dynamic]u32, 0, 1, allocator)
			list = &b.reuse[k]
		}
		append(list, u32(i))
	}
	resize(&b.tree.actions, len(prev.actions)) // every slot empty until an action takes it
}

// The tree (now the caller's: tree_destroy it), or the first refusal (and nothing to free).
builder_finish :: proc(b: ^Tree_Builder) -> (t: Tree, err: string) {
	if b.err == "" && len(b.stack) != 0 do builder_fail(b, "a node is still open")
	err = b.err
	if err == "" {
		// slots reuse left empty at the end: none trailing (uiir_check)
		for len(b.tree.actions) > 1 && b.tree.actions[len(b.tree.actions) - 1].id.len == 0 do pop(&b.tree.actions)
		t = b.tree
		b.tree = {}
	}
	builder_destroy(b)
	return
}

builder_fail :: proc(b: ^Tree_Builder, msg: string) {
	if b.err == "" do b.err = msg
}

// The strings one write appends, checked together: each at most MAX_TEXT (else what) and UTF-8,
// and all of them still within MAX_STRINGS.
@(private)
builder_str :: proc(b: ^Tree_Builder, what: string, strs: ..string) -> bool {
	total := len(b.tree.strings)
	for s in strs {
		if len(s) > MAX_TEXT {builder_fail(b, what); return false}
		if !utf8.valid_string(s) {builder_fail(b, "a string is not UTF-8"); return false}
		total += len(s)
	}
	if total > MAX_STRINGS {builder_fail(b, "strings over MAX_STRINGS"); return false}
	return true
}

builder_provider :: proc(b: ^Tree_Builder, id: string, trust: Trust, generation: u64 = 0, hash: [32]u8 = {}) -> u16 {
	if b.err != "" || !builder_str(b, "a provider id over MAX_TEXT", id) do return 0
	if id == "" || len(b.tree.providers) >= int(max(u16)) {builder_fail(b, "a provider needs an id"); return 0}
	if generation > MAX_SAFE_INT {builder_fail(b, "a provider generation over MAX_SAFE_INT"); return 0}
	for &p in b.tree.providers do if str_get(&b.tree, p.id) == id {builder_fail(b, "a provider added twice"); return 0}
	append(&b.tree.providers, Provider{str_put(&b.tree, id), trust, generation, hash})
	return u16(len(b.tree.providers) - 1)
}

// Tokens are added in ascending name order (strictly: unique).
builder_token :: proc(b: ^Tree_Builder, name, value: string) -> Token {
	if b.err != "" || !builder_str(b, "a token over MAX_TEXT", name, value) do return 0
	toks := &b.tree.theme.tokens
	if name == "" || len(toks) >= int(max(u16)) {builder_fail(b, "a token needs a name"); return 0}
	if len(toks) > 0 && str_get(&b.tree, toks[len(toks) - 1].name) >= name {builder_fail(b, "tokens out of order"); return 0}
	append(toks, Theme_Token{str_put(&b.tree, name), str_put(&b.tree, value)})
	return Token(len(toks))
}

builder_action :: proc(b: ^Tree_Builder, id: string, args_json: string = "", kind: u8 = 0) -> Action_Ref {
	if b.err != "" || !builder_str(b, "an action id over MAX_TEXT", id) do return 0
	if id == "" {builder_fail(b, "an action needs an id"); return 0}
	args := ""
	if args_json != "" {
		if len(args_json) > MAX_TEXT {builder_fail(b, "action args over MAX_TEXT"); return 0} // before parsing
		ok: bool
		if b.args_arena == nil {
			arena := new(virtual.Arena, b.stack.allocator)
			if virtual.arena_init_growing(arena) != nil {
				free(arena, b.stack.allocator)
				builder_fail(b, "out of memory")
				return 0
			}
			b.args_arena = arena
		}
		args, ok = canonical_json_in(args_json, context.temp_allocator, b.args_arena)
		virtual.arena_free_all(b.args_arena)
		if !ok {builder_fail(b, "action args are not JSON"); return 0}
	}
	return builder_put_action(b, id, args, kind)
}

// Compose from a finished fragment, not arbitrary JSON. builder_action already
// validated and canonicalized these bytes. Keep the destination's size/slot checks.
builder_copy_action :: proc(b: ^Tree_Builder, src: ^Tree, ref: Action_Ref) -> Action_Ref {
	a := src.actions[ref]
	return builder_put_action(b, str_get(src, a.id), str_get(src, a.args_json), a.kind)
}

@(private)
builder_put_action :: proc(b: ^Tree_Builder, id, args: string, kind: u8) -> Action_Ref {
	if b.err != "" || !builder_str(b, "action args over MAX_TEXT", id, args) do return 0
	if id == "" {builder_fail(b, "an action needs an id"); return 0}
	a := Action{str_put(&b.tree, id), str_put(&b.tree, args), kind}
	if b.reuse != nil {
		if list, ok := &b.reuse[Action_Key{id, args, kind}]; ok && len(list) > 0 {
			slot := pop(list)
			b.tree.actions[slot] = a
			return Action_Ref(slot)
		}
		for len(b.free) > 0 {
			slot := pop(&b.free)
			if b.tree.actions[slot].id.len != 0 do continue
			b.tree.actions[slot] = a
			return Action_Ref(slot)
		}
	}
	if len(b.tree.actions) > MAX_ACTIONS {
		// the table is full: a slot an old action left (still unclaimed in this build), else
		// refused. The first time, every unclaimed slot moves to free (one pass per build, not a
		// scan of reuse per action); then each is a pop.
		if b.reuse != nil && !b.drained {
			b.drained = true
			for _, &list in b.reuse {
				append(&b.free, ..list[:])
				clear(&list)
			}
		}
		for len(b.free) > 0 {
			slot := pop(&b.free)
			if b.tree.actions[slot].id.len != 0 do continue
			b.tree.actions[slot] = a
			return Action_Ref(slot)
		}
		builder_fail(b, "actions over MAX_ACTIONS")
		return 0
	}
	append(&b.tree.actions, a)
	return Action_Ref(len(b.tree.actions) - 1)
}

builder_diag :: proc(b: ^Tree_Builder, provider: u16, component, file: string, line: u32, level: u8, text: string) {
	if b.err != "" || !builder_str(b, "a diagnostic over MAX_TEXT", component, file, text) do return
	if int(provider) >= len(b.tree.providers) {builder_fail(b, "a diagnostic's provider is unknown"); return}
	append(&b.tree.diags, Diagnostic{provider, str_put(&b.tree, component), {str_put(&b.tree, file), line}, level, str_put(&b.tree, text)})
}

// Opens a node (n's links and Strs are ignored; s gives its strings). Returns its index (0 once
// refused). Always pair with builder_close.
builder_open :: proc(b: ^Tree_Builder, n: Node, s: Node_Strs) -> u32 {
	t := &b.tree
	parent := len(b.stack) > 0 ? b.stack[len(b.stack) - 1][0] : 0
	if b.err == "" do builder_check_node(b, n, s, parent)
	if b.err != "" {
		append(&b.stack, [2]u32{0, 0})
		return 0
	}
	n := n
	if n.id == 0 do n.id = node_id_make(str_get(t, t.providers[n.provider].id), t.nodes[parent].id, s.key)
	if n.id in b.ids {
		builder_fail(b, "a node id twice")
		append(&b.stack, [2]u32{0, 0})
		return 0
	}
	n.parent, n.first_child, n.next_sibling = parent, 0, 0
	node_put_strs(t, &n, s)
	i := u32(len(t.nodes))
	append(&t.nodes, n)
	b.ids[n.id] = i
	if n.kind == .Surface && .Mirror not_in n.flags do b.views[{u64(n.surface.view_kind), n.surface.view}] = i
	if n.component != 0 do b.per_component[u32(n.provider) << 16 | u32(n.component)] += 1
	if parent == 0 {
		t.root = i
	} else {
		top := &b.stack[len(b.stack) - 1]
		if top[1] == 0 do t.nodes[parent].first_child = i
		else do t.nodes[top[1]].next_sibling = i
		top[1] = i
	}
	append(&b.stack, [2]u32{i, 0})
	return i
}

builder_close :: proc(b: ^Tree_Builder) {
	assert(len(b.stack) > 0, "builder_close without builder_open")
	pop(&b.stack)
}

builder_leaf :: proc(b: ^Tree_Builder, n: Node, s: Node_Strs) -> u32 {
	i := builder_open(b, n, s)
	builder_close(b)
	return i
}

@(private)
builder_check_node :: proc(b: ^Tree_Builder, n: Node, s: Node_Strs, parent: u32) {
	t := &b.tree
	switch {
	case parent == 0 && t.root != 0: builder_fail(b, "a second root")
	case len(b.stack) >= MAX_DEPTH: builder_fail(b, "deeper than MAX_DEPTH")
	case len(t.nodes) > MAX_NODES: builder_fail(b, "nodes over MAX_NODES")
	case n.kind == .None || n.kind > max(Node_Kind): builder_fail(b, "a node without a kind")
	case int(n.provider) >= len(t.providers): builder_fail(b, "a node's provider is unknown")
	}
	if b.err != "" do return
	if !builder_str(b, "a string over MAX_TEXT", s.key, s.label, s.desc, s.text, s.icon, s.file, s.component_id) do return
	n := n
	if msg := node_fields_check(t, &n); msg != "" {builder_fail(b, msg); return}
	if n.kind == .Surface && .Mirror not_in n.flags && ([2]u64{u64(n.surface.view_kind), n.surface.view} in b.views) {
		builder_fail(b, "a second interactive surface for a view")
		return
	}
	if n.component != 0 && b.per_component[u32(n.provider) << 16 | u32(n.component)] >= MAX_NODES_PER_COMPONENT {
		builder_fail(b, "nodes over MAX_NODES_PER_COMPONENT")
	}
}

// The checks on one node's own fields (not links or strings), shared by the builder and
// uiir_check: "" when fine.
@(private)
node_fields_check :: proc(t: ^Tree, n: ^Node) -> string {
	if n.kind == .None || n.kind > max(Node_Kind) do return "a node without a kind"
	if int(n.provider) >= len(t.providers) do return "a node's provider is unknown"
	ntok := Token(len(t.theme.tokens))
	if n.style.bg > ntok || n.style.fg > ntok || n.style.border > ntok || n.style.radius > ntok do return "a token not in the theme"
	for a in ([3][2]u16{{u16(n.style.bg_alpha), u16(n.style.bg)}, {u16(n.style.fg_alpha), u16(n.style.fg)}, {u16(n.style.border_alpha), u16(n.style.border)}}) {
		if a[0] != 0 && (a[0] > TINT_MAX || a[1] == 0) do return "a tint out of 1..99 or without its token"
	}
	if n.style.reveal > REVEAL_HOVER do return "an unknown reveal"
	if n.style.reveal != 0 && n.kind in REVEAL_REFUSED do return "a reveal on a kind that cannot take it"
	for r in n.events {
		if r == 0 do continue
		if int(r) >= len(t.actions) || t.actions[r].id.len == 0 do return "an event names no action"
	}
	if n.layout.w.kind > max(Size_Kind) || n.layout.h.kind > max(Size_Kind) || n.layout.dir > max(Dir) do return "a layout enum out of range"
	for f in ([]f32{n.layout.w.v, n.layout.w.min, n.layout.w.max, n.layout.h.v, n.layout.h.min, n.layout.h.max}) {
		if f != f || f - f != 0 do return "a size is not finite"
	}
	if n.surface.kind > max(Surface_Kind) || n.native > max(Native_Kind) do return "a surface or native kind out of range"
	if (n.kind == .Surface) != (n.surface.kind != .None) do return "a surface kind on a node that is not a surface (or none on one)"
	if n.kind != .Surface && (n.surface.view != 0 || n.surface.view_kind != 0) do return "a surface view on a node that is not a surface"
	if (n.kind == .Native) != (n.native != .None) do return "a native kind on a node that is not native (or none on one)"
	if n.kind == .Native && !trust_is_local_ui(t.providers[n.provider].trust) do return "a native node from an untrusted provider"
	if .Mirror in n.flags && n.kind != .Surface do return "a mirror flag on a node that is not a surface"
	if (.Elide_End in n.flags || .Elide_Middle in n.flags) && (n.kind != .Text || .Elide_End in n.flags && .Elide_Middle in n.flags) do return "invalid text elision"
	if .End_Sheet in n.flags && n.kind != .Dialog do return "end sheet is not a dialog"
	if transmute(u32)n.flags >= 1 << (uint(max(Node_Flag)) + 1) do return "an unknown flag"
	return ""
}
