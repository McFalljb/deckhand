package uiir

// Run from the repo root (./build.sh test does): the golden vectors are in tests/ui-wire/v1/.
// UI_WIRE_REGOLD=1 writes vectors that do not exist yet; never use it to make a changed one
// pass (the web client replays the same files).
//
// The contracts (docs/programmable-ide/W01-ARCHITECTURE.md §3.3, §3.4): uiir_check accepts
// every tree the builder makes and refuses each broken one; decode_full(encode_full(t)) == t;
// apply(old, diff(old, new)) == new (the same arrays, so the same bytes) over generated trees,
// patch sequences and every pair of small trees; a refused patch changes nothing.

import "core:fmt"
import "core:math/rand"
import "core:os"
import "core:slice"
import "core:strings"
import "core:testing"

GOLDEN_DIR :: "tests/ui-wire/v1"

// ---- a sample tree with every feature ----

// 1 root column            (deckhand)
//   2 row "bar"
//     3 button "go"         press -> 1, bg token 1
//     4 text "count"
//   5 surface terminal view 7
//   6 native approval
//   7 column "list"         (user)
//     8 text "item:1"       select -> 2
//     9 text "item:2"
sample_tree :: proc(text := "3 waiting", with_extra := false, without_list := false) -> Tree {
	b: Tree_Builder
	builder_init(&b, 812, 4471)
	builder_provider(&b, "deckhand", .Bundled, 3)
	builder_provider(&b, "user", .User, 1, {0 = 0xab, 31 = 0x01})
	accent := builder_token(&b, "accent", "#3b82f6")
	builder_token(&b, "rail", "#111418")
	b.tree.theme.hash = 0x5eed
	rename := builder_action(&b, "session.rename", `{ "session": 12 }`)
	pick := builder_action(&b, "ui.intent", `{"name":"pick","args":[1,2.5,"x"]}`, 2)
	extra: Action_Ref
	if with_extra do extra = builder_action(&b, "session.new")
	builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow, v = 1}, h = {kind = .Grow, v = 1}, dir = .Column, gap = 4}}, {key = "root", file = "root.lua"})
	{
		builder_open(&b, {kind = .Row, layout = {pad = {4, 8, 4, 8}, align = 1}}, {key = "bar"})
		builder_leaf(&b, {kind = .Button, style = {bg = accent, weight = 2}, focus = {focusable = true, order = -1}, events = ev(.Press, rename)}, {key = "go", text = "Rename \"it\" — ü", label = "Rename"})
		builder_leaf(&b, {kind = .Text, flags = {.Wrap, .Clip}, sem = {live = 1}}, {key = "count", text = text, file = "bar.lua"})
		if with_extra do builder_leaf(&b, {kind = .Button, events = ev(.Press, extra)}, {key = "new", text = "New", icon = "plus"})
		builder_close(&b)
	}
	builder_leaf(&b, {kind = .Surface, surface = {kind = .Terminal, view = 7, view_kind = 1}, layout = {h = {kind = .Fixed, v = 240.5, min = 80}}}, {key = "term"})
	builder_leaf(&b, {kind = .Native, native = .Approval}, {key = "approve"})
	if !without_list {
		builder_open(&b, {kind = .Column, provider = 1, component = 3}, {key = "list", desc = "Sessions"})
		builder_leaf(&b, {kind = .Text, provider = 1, events = ev(.Select, pick)}, {key = "item:1", text = "one\ttab\nline"})
		builder_leaf(&b, {kind = .Text, provider = 1}, {key = "item:2", text = "two"})
		builder_close(&b)
	}
	builder_close(&b)
	builder_diag(&b, 1, "user.sidebar", "sidebar.lua", 14, 2, "attempt to index a nil value")
	t, err := builder_finish(&b)
	assert(err == "", err)
	return t
}

ev :: proc(e: Event_Kind, r: Action_Ref) -> (out: [Event_Kind]Action_Ref) {
	out[e] = r
	return
}

@(test)
node_ids_are_namespaced :: proc(t: ^testing.T) {
	// a reference: FNV-1a 64 over the spelled-out bytes
	ref :: proc(bytes: []u8) -> u64 {
		h := u64(0xcbf29ce484222325)
		for c in bytes do h = (h ~ u64(c)) * 0x100000001b3
		return h
	}
	buf := make([dynamic]u8, context.temp_allocator)
	append(&buf, "deckhand")
	append(&buf, 0, 0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01, 0)
	append(&buf, "session:12")
	testing.expect_value(t, u64(node_id_make("deckhand", Node_Id(0x0102030405060708), "session:12")), ref(buf[:]))
	// the separators keep the parts apart, and each part counts
	testing.expect(t, node_id_make("ab", 1, "c") != node_id_make("a", 1, "bc"))
	testing.expect(t, node_id_make("p", 1, "k") != node_id_make("p", 2, "k"))
	testing.expect(t, node_id_make("p", 1, "k") != node_id_make("q", 1, "k"))
	testing.expect(t, node_id_make("p", 1, "k") == node_id_make("p", 1, "k"))
	// the builder names a node by its provider, parent and key
	s := sample_tree()
	defer tree_destroy(&s)
	testing.expect_value(t, s.nodes[3].id, node_id_make("deckhand", s.nodes[2].id, "go"))
	testing.expect_value(t, s.nodes[8].id, node_id_make("user", s.nodes[7].id, "item:1"))
	testing.expect_value(t, s.nodes[1].id, node_id_make("deckhand", 0, "root"))
	free_all(context.temp_allocator)
}

// ---- uiir_check ----

Mutant :: struct {
	name, want: string,
	f:          proc(t: ^Tree),
}

@(test)
check_refuses_each_mutant :: proc(t: ^testing.T) {
	s := sample_tree()
	defer tree_destroy(&s)
	testing.expect_value(t, uiir_check(&s), "")
	mutants := []Mutant {
		{"a child listing its grandparent", "cycle", proc(t: ^Tree) {t.nodes[4].first_child = 2}},
		{"a sibling chain looping", "cycle", proc(t: ^Tree) {t.nodes[9].next_sibling = 8}},
		{"a node its own child", "cycle", proc(t: ^Tree) {t.nodes[3].first_child = 3}},
		{"an id twice", "node id", proc(t: ^Tree) {t.nodes[9].id = t.nodes[8].id}},
		{"id 0", "id 0", proc(t: ^Tree) {t.nodes[3].id = 0}},
		{"a parent not listing the child", "its parent is not", proc(t: ^Tree) {t.nodes[3].parent = 7}},
		{"an orphan", "orphan", proc(t: ^Tree) {t.nodes[8].next_sibling = 0}},
		{"a link out of range", "out of range", proc(t: ^Tree) {t.nodes[2].next_sibling = 99}},
		{"the root with a parent", "root has a parent", proc(t: ^Tree) {t.nodes[1].parent = 2}},
		{"the root with a sibling", "root has a sibling", proc(t: ^Tree) {t.nodes[1].next_sibling = 2}},
		{"a trailing cleared action", "trailing", proc(t: ^Tree) {append(&t.actions, Action{})}},
		{"the root out of range", "root", proc(t: ^Tree) {t.root = 50}},
		{"no root", "root", proc(t: ^Tree) {t.root = 0}},
		{"node 0 not zero", "sentinel", proc(t: ^Tree) {t.nodes[0].kind = .Row}},
		{"action 0 not zero", "sentinel", proc(t: ^Tree) {t.actions[0].kind = 1}},
		{"a Str past the strings", "string", proc(t: ^Tree) {t.nodes[3].text = {u32(len(t.strings)), 5}}},
		{"a Str over MAX_TEXT", "string", proc(t: ^Tree) {
				off := len(t.strings)
				resize(&t.strings, off + MAX_TEXT + 1)
				slice.fill(t.strings[off:], 'a')
				t.nodes[3].text = {u32(off), MAX_TEXT + 1}
			}},
		{"a Str not UTF-8", "string", proc(t: ^Tree) {append(&t.strings, 0xff); t.nodes[3].key = {u32(len(t.strings) - 1), 1}}},
		{"a token name not UTF-8", "token", proc(t: ^Tree) {append(&t.strings, 0xc3); t.theme.tokens[0].name = {u32(len(t.strings) - 1), 1}}},
		{"kind None", "kind", proc(t: ^Tree) {t.nodes[4].kind = .None}},
		{"kind out of range", "kind", proc(t: ^Tree) {t.nodes[4].kind = Node_Kind(200)}},
		{"a token not in the theme", "token", proc(t: ^Tree) {t.nodes[3].style.fg = 3}},
		{"a tint without its token", "tint", proc(t: ^Tree) {t.nodes[3].style.fg_alpha = 12}},
		{"a tint over 99", "tint", proc(t: ^Tree) {t.nodes[3].style.bg_alpha = 100}},
		{"an unknown reveal", "reveal", proc(t: ^Tree) {t.nodes[3].style.reveal = REVEAL_HOVER + 1}},
		{"a reveal on a surface", "reveal", proc(t: ^Tree) {t.nodes[5].style.reveal = REVEAL_HOVER}},
		{"an event to no action", "event", proc(t: ^Tree) {t.nodes[3].events[.Context] = 99}},
		{"an event to a cleared action", "event", proc(t: ^Tree) {t.actions[1] = {}}},
		{"a cleared action with args", "cleared", proc(t: ^Tree) {t.actions[2].id = {}}},
		{"two interactive surfaces for a view", "two interactive surfaces", proc(t: ^Tree) {
				t.nodes[8].kind = .Surface
				t.nodes[8].surface = t.nodes[5].surface
				t.nodes[8].events = {}
			}},
		{"a surface kind on a text", "surface", proc(t: ^Tree) {t.nodes[4].surface.kind = .Editor}},
		{"a surface view on a text", "surface view", proc(t: ^Tree) {t.nodes[4].surface.view = 3}},
		{"a surface without a kind", "surface", proc(t: ^Tree) {t.nodes[5].surface.kind = .None}},
		{"a native node from a mod provider", "untrusted", proc(t: ^Tree) {t.providers[1].trust = .Mod; t.nodes[6].provider = 1}},
		{"a native node without a native kind", "native", proc(t: ^Tree) {t.nodes[6].native = .None}},
		{"a native kind on a text", "native", proc(t: ^Tree) {t.nodes[4].native = .Recovery}},
		{"a mirror flag on a text", "mirror", proc(t: ^Tree) {t.nodes[4].flags += {.Mirror}}},
		{"an unknown flag", "unknown flag", proc(t: ^Tree) {t.nodes[4].flags = transmute(Node_Flags)u32(1 << (uint(max(Node_Flag)) + 1))}},
		{"a NaN size", "finite", proc(t: ^Tree) {z: f32; t.nodes[2].layout.w.v = 0 / z}},
		{"an infinite size", "finite", proc(t: ^Tree) {z: f32; t.nodes[2].layout.h.max = 1 / z}},
		{"a size kind out of range", "enum", proc(t: ^Tree) {t.nodes[2].layout.w.kind = Size_Kind(9)}},
		{"a provider out of range", "provider", proc(t: ^Tree) {t.nodes[4].provider = 9}},
		{"a provider twice", "twice", proc(t: ^Tree) {t.providers[1].id = t.providers[0].id}},
		{"a provider without an id", "provider", proc(t: ^Tree) {t.providers[1].id = {}}},
		{"theme tokens out of order", "sorted", proc(t: ^Tree) {t.theme.tokens[0], t.theme.tokens[1] = t.theme.tokens[1], t.theme.tokens[0]}},
		{"a theme token twice", "sorted", proc(t: ^Tree) {t.theme.tokens[1] = t.theme.tokens[0]}},
		{"another api", "api", proc(t: ^Tree) {t.api = 2}},
		{"an unknown profile", "profile", proc(t: ^Tree) {t.profile = 9}},
		{"a generation JS cannot read", "MAX_SAFE_INT", proc(t: ^Tree) {t.generation = MAX_SAFE_INT + 1}},
		{"a diagnostic's provider out of range", "diagnostic", proc(t: ^Tree) {t.diags[0].provider = 9}},
		{"nodes over MAX_NODES", "MAX_NODES", proc(t: ^Tree) {resize(&t.nodes, MAX_NODES + 2)}},
		{"actions over MAX_ACTIONS", "MAX_ACTIONS", proc(t: ^Tree) {resize(&t.actions, MAX_ACTIONS + 2)}},
		{"strings over MAX_STRINGS", "MAX_STRINGS", proc(t: ^Tree) {resize(&t.strings, MAX_STRINGS + 1)}},
	}
	refused := 0
	for m in mutants {
		c := tree_clone(&s)
		m.f(&c)
		msg := uiir_check(&c)
		if testing.expectf(t, strings.contains(msg, m.want), "%s: want %q in %q", m.name, m.want, msg) do refused += 1
		tree_destroy(&c)
	}
	testing.expect_value(t, refused, len(mutants)) // sometimes: every refusal ran
	testing.expect_value(t, uiir_check(&s), "") // the clones were copies
	// the same view as a read-only mirror is fine
	c := tree_clone(&s)
	c.nodes[8].kind = .Surface
	c.nodes[8].surface = c.nodes[5].surface
	c.nodes[8].flags += {.Mirror}
	c.nodes[8].events = {}
	testing.expect_value(t, uiir_check(&c), "")
	// and another view_kind is another view
	c.nodes[8].flags -= {.Mirror}
	c.nodes[8].surface.view_kind = 2
	testing.expect_value(t, uiir_check(&c), "")
	tree_destroy(&c)
	free_all(context.temp_allocator)
}

@(test)
check_depth_and_component_limits :: proc(t: ^testing.T) {
	// a chain MAX_DEPTH deep passes; one more node under it is refused, by the builder and the check
	b: Tree_Builder
	builder_init(&b)
	builder_provider(&b, "deckhand", .Bundled)
	for _ in 0 ..< MAX_DEPTH do builder_open(&b, {kind = .Column}, {})
	testing.expect_value(t, builder_open(&b, {kind = .Text}, {}), 0)
	builder_close(&b)
	for _ in 0 ..< MAX_DEPTH do builder_close(&b)
	_, err := builder_finish(&b)
	testing.expect(t, strings.contains(err, "MAX_DEPTH"), err)

	builder_init(&b)
	builder_provider(&b, "deckhand", .Bundled)
	for _ in 0 ..< MAX_DEPTH do builder_open(&b, {kind = .Column}, {})
	for _ in 0 ..< MAX_DEPTH do builder_close(&b)
	deep: Tree
	deep, err = builder_finish(&b)
	testing.expect_value(t, err, "")
	testing.expect_value(t, uiir_check(&deep), "")
	last := u32(len(deep.nodes) - 1)
	append(&deep.nodes, Node{id = 42, kind = .Text, parent = last})
	deep.nodes[last].first_child = last + 1
	testing.expect(t, strings.contains(uiir_check(&deep), "MAX_DEPTH"))
	tree_destroy(&deep)

	// MAX_NODES_PER_COMPONENT nodes of one component, then one more
	builder_init(&b)
	builder_provider(&b, "deckhand", .Bundled)
	builder_open(&b, {kind = .Column}, {})
	for i in 0 ..< MAX_NODES_PER_COMPONENT do builder_leaf(&b, {id = Node_Id(i + 10), kind = .Text, component = 5}, {})
	builder_close(&b)
	full: Tree
	full, err = builder_finish(&b)
	testing.expect_value(t, err, "")
	testing.expect_value(t, uiir_check(&full), "")
	full.nodes[1].component = 5
	testing.expect(t, strings.contains(uiir_check(&full), "MAX_NODES_PER_COMPONENT"))
	tree_destroy(&full)
	builder_init(&b)
	builder_provider(&b, "deckhand", .Bundled)
	builder_open(&b, {kind = .Column, component = 5}, {})
	for i in 0 ..< MAX_NODES_PER_COMPONENT do builder_leaf(&b, {id = Node_Id(i + 10), kind = .Text, component = 5}, {})
	builder_close(&b)
	_, err = builder_finish(&b)
	testing.expect(t, strings.contains(err, "MAX_NODES_PER_COMPONENT"), err)
	free_all(context.temp_allocator)
}

@(test)
builder_refuses_at_the_write :: proc(t: ^testing.T) {
	Case :: struct {
		name, want: string,
		f:          proc(b: ^Tree_Builder),
	}
	cases := []Case {
		{"a second root", "second root", proc(b: ^Tree_Builder) {builder_leaf(b, {kind = .Row}, {}); builder_leaf(b, {kind = .Row}, {})}},
		{"an id twice", "id twice", proc(b: ^Tree_Builder) {
				builder_open(b, {kind = .Row}, {})
				builder_leaf(b, {kind = .Text}, {key = "a"})
				builder_leaf(b, {kind = .Text}, {key = "a"})
				builder_close(b)
			}},
		{"no kind", "kind", proc(b: ^Tree_Builder) {builder_leaf(b, {}, {})}},
		{"an unknown provider", "provider", proc(b: ^Tree_Builder) {builder_leaf(b, {kind = .Row, provider = 4}, {})}},
		{"tokens out of order", "out of order", proc(b: ^Tree_Builder) {builder_token(b, "b", "1"); builder_token(b, "a", "2")}},
		{"a token twice", "out of order", proc(b: ^Tree_Builder) {builder_token(b, "a", "1"); builder_token(b, "a", "2")}},
		{"a token not added", "token", proc(b: ^Tree_Builder) {builder_leaf(b, {kind = .Row, style = {fg = 1}}, {})}},
		{"an event to no action", "event", proc(b: ^Tree_Builder) {builder_leaf(b, {kind = .Button, events = ev(.Press, 1)}, {})}},
		{"an action without an id", "action", proc(b: ^Tree_Builder) {builder_action(b, "")}},
		{"action args that are not JSON", "JSON", proc(b: ^Tree_Builder) {builder_action(b, "a", "{nope")}},
		// refused before canonicalizing, though the canonical form (`{}`) would fit
		{"action args over MAX_TEXT", "MAX_TEXT", proc(b: ^Tree_Builder) {builder_action(b, "a", strings.concatenate({strings.repeat(" ", MAX_TEXT, context.temp_allocator), "{}"}, context.temp_allocator))}},
		{"action args with an unsafe integer", "JSON", proc(b: ^Tree_Builder) {builder_action(b, "a", `{"n":18446744073709551617}`)}},
		{"two interactive surfaces", "second interactive surface", proc(b: ^Tree_Builder) {
				builder_open(b, {kind = .Row}, {})
				builder_leaf(b, {kind = .Surface, surface = {kind = .Editor, view = 3}}, {key = "a"})
				builder_leaf(b, {kind = .Surface, surface = {kind = .Editor, view = 3}}, {key = "b"})
				builder_close(b)
			}},
		{"native from a mod provider", "untrusted", proc(b: ^Tree_Builder) {
				m := builder_provider(b, "modx", .Mod)
				builder_leaf(b, {kind = .Native, native = .Attention, provider = m}, {})
			}},
		{"a string over MAX_TEXT", "MAX_TEXT", proc(b: ^Tree_Builder) {builder_leaf(b, {kind = .Text}, {text = strings.repeat("x", MAX_TEXT + 1, context.temp_allocator)})}},
		{"a string not UTF-8", "UTF-8", proc(b: ^Tree_Builder) {builder_leaf(b, {kind = .Text}, {label = "\xff"})}},
		{"a provider twice", "twice", proc(b: ^Tree_Builder) {builder_provider(b, "deckhand", .Mod)}},
		{"a node left open", "still open", proc(b: ^Tree_Builder) {builder_open(b, {kind = .Row}, {})}},
		{"a diagnostic from no provider", "provider", proc(b: ^Tree_Builder) {builder_diag(b, 7, "", "", 0, 0, "")}},
	}
	for c in cases {
		b: Tree_Builder
		builder_init(&b)
		builder_provider(&b, "deckhand", .Bundled)
		c.f(&b)
		tr, err := builder_finish(&b)
		testing.expectf(t, strings.contains(err, c.want), "%s: want %q in %q", c.name, c.want, err)
		testing.expect_value(t, len(tr.nodes), 0) // nothing handed out
	}
	// the same writes with the refusal fixed pass: a mirror, a bundled native, and a user native
	b: Tree_Builder
	builder_init(&b)
	builder_provider(&b, "deckhand", .Bundled)
	u := builder_provider(&b, "user", .User)
	builder_open(&b, {kind = .Row}, {})
	builder_leaf(&b, {kind = .Surface, surface = {kind = .Editor, view = 3}}, {key = "a"})
	builder_leaf(&b, {kind = .Surface, surface = {kind = .Editor, view = 3}, flags = {.Mirror}}, {key = "b"})
	builder_leaf(&b, {kind = .Native, native = .Attention}, {key = "n"})
	builder_leaf(&b, {kind = .Native, native = .Approval, provider = u}, {key = "un"})
	builder_close(&b)
	tr, err := builder_finish(&b)
	testing.expect_value(t, err, "")
	testing.expect_value(t, uiir_check(&tr), "")
	tree_destroy(&tr)
	free_all(context.temp_allocator)
}

// Each write's strings together count against MAX_STRINGS: a builder never hands out a tree
// uiir_check refuses. Two strings that each fit, padded to one MAX_TEXT short of the limit.
@(test)
builder_counts_a_write_s_strings_together :: proc(t: ^testing.T) {
	half := strings.repeat("x", MAX_TEXT / 2 + 1, context.temp_allocator)
	Write :: proc(b: ^Tree_Builder, s: string)
	writes := []Write {
		proc(b: ^Tree_Builder, s: string) {builder_leaf(b, {kind = .Text}, {text = s, label = s})},
		proc(b: ^Tree_Builder, s: string) {builder_token(b, s, s)},
		proc(b: ^Tree_Builder, s: string) {builder_action(b, s, fmt.tprintf(`"%s"`, s[2:]))},
		proc(b: ^Tree_Builder, s: string) {builder_diag(b, 0, s, "", 0, 0, s)},
	}
	for w, i in writes {
		for pad in ([]int{MAX_STRINGS - MAX_TEXT, MAX_STRINGS - 2 * MAX_TEXT}) {
			b: Tree_Builder
			builder_init(&b)
			builder_provider(&b, "deckhand", .Bundled)
			if i != 0 do builder_leaf(&b, {kind = .Row}, {})
			resize(&b.tree.strings, pad)
			w(&b, half)
			tr, err := builder_finish(&b)
			if pad == MAX_STRINGS - MAX_TEXT {
				testing.expectf(t, strings.contains(err, "MAX_STRINGS"), "write %d: %q", i, err)
			} else if testing.expectf(t, err == "", "write %d: %q", i, err) {
				testing.expect_value(t, uiir_check(&tr), "")
			}
			tree_destroy(&tr)
		}
	}
	free_all(context.temp_allocator)
}

// ---- codec ----

@(test)
codec_round_trips :: proc(t: ^testing.T) {
	s := sample_tree()
	s.nodes[4].flags += {.Tabular}
	s.nodes[9].flags += {.Code}
	defer tree_destroy(&s)
	enc := encode_full(&s, context.temp_allocator)
	testing.expect(t, strings.contains(enc, `"tabular"`) && strings.contains(enc, `"code"`))
	d, err := decode_full(enc)
	testing.expect_value(t, err, "")
	eq, why := tree_equal(&s, &d)
	testing.expect(t, eq, why)
	testing.expect_value(t, encode_full(&d, context.temp_allocator), enc) // canonical: the same bytes
	tree_destroy(&d)
	// action args are stored canonical: sorted keys, no spaces
	testing.expect_value(t, str_get(&s, s.actions[2].args_json), `{"args":[1,2.5,"x"],"name":"pick"}`)
	for raw in ([]string{`{"b":1,"a":{"d":[true,null,-0.5,1e3],"c":"é\n"}}`, `[]`, `"x"`, `12`, `{}`}) {
		c1, ok1 := canonical_json(raw, context.temp_allocator)
		c2, ok2 := canonical_json(c1, context.temp_allocator)
		testing.expect(t, ok1 && ok2)
		testing.expect_value(t, c2, c1) // idempotent
	}
	_, bad := canonical_json(`{"a":1e999}`, context.temp_allocator)
	testing.expect(t, !bad)
	// integers outside ±(2^53 - 1) are refused, not wrapped; the bounds and floats pass
	for raw in ([]string{`{"n":18446744073709551617}`, `{"n":9223372036854775808}`, `[9007199254740993]`, `-9007199254740992`, `[1,{"a":[100000000000000000000]}]`}) {
		_, ok := canonical_json(raw, context.temp_allocator)
		testing.expectf(t, !ok, "%s: canonicalized", raw)
	}
	for rw in ([][2]string{{`[9007199254740991,-9007199254740991,0,-0]`, `[9007199254740991,-9007199254740991,0,0]`}, {`{"s":"18446744073709551617","f":1.5e3}`, `{"f":1500,"s":"18446744073709551617"}`}, {`["\"9007199254740993"]`, `["\"9007199254740993"]`}}) {
		c, ok := canonical_json(rw[0], context.temp_allocator)
		testing.expectf(t, ok && c == rw[1], "%s: %q %v", rw[0], c, ok)
	}

	// inspect
	ins := encode_inspect_node(&s, 3, context.temp_allocator)
	testing.expect(t, strings.contains(ins, `"kind":"button"`) && strings.contains(ins, `"provider":"deckhand"`) && strings.contains(ins, `"generation":812`), ins)
	testing.expect_value(t, encode_inspect_node(&s, 0, context.temp_allocator), "null")
	free_all(context.temp_allocator)
}

@(test)
decode_refuses_bad_messages :: proc(t: ^testing.T) {
	s := sample_tree()
	defer tree_destroy(&s)
	good := encode_full(&s, context.temp_allocator)
	Case :: struct {
		from, to, want: string,
	}
	cases := []Case {
		{`"v":1`, `"v":2`, "wire version"},
		{`"type":"ui.full"`, `"type":"ui.patch"`, "type"},
		{`"gen":812`, `"gen":-1`, "gen"},
		{`"gen":812`, `"gen":9007199254740992`, "unsafe integer"},
		// integers JS cannot read exactly, or past 64 bits (refused before the parse wraps them)
		{`"gen":812`, `"gen":18446744073709551617`, "unsafe integer"},
		{`"gen":812`, `"gen":9223372036854775808`, "unsafe integer"},
		{`"gen":812`, `"gen":9007199254740993`, "unsafe integer"},
		{`"session":12`, `"session":18446744073709551617`, "unsafe integer"},
		{`"session":12`, `"session":-9007199254740992`, "unsafe integer"},
		// a trailing cleared slot: tree_apply drops those, so no tree has one
		{`],"providers":`, `,null],"providers":`, "trailing"},
		{`"gen":812,`, ``, "gen"},
		{`"k":"button"`, `"k":"buton"`, "unknown"},
		{`"k":"button"`, `"k":"none"`, "kind"},
		{`"id":"0x`, `"id":"1x`, "hex"},
		{`"pad":[4,8,4,8]`, `"pad":[4,8,4]`, "pad"},
		{`"pad":[4,8,4,8]`, `"pad":[4,8,4,70000]`, "pad"},
		{`"trust":"user"`, `"trust":"root"`, "unknown"},
		{`"profile":"desktop"`, `"profile":"phone"`, "unknown"},
		{`"press":1`, `"press":99`, "event"},
		{`"press":1`, `"press":"1"`, "press"},
		{`"order":-1`, `"order":40000`, "order"},
		{`"on":true`, `"on":1`, "on"},
		{`"part":1,"parts":1`, `"part":1,"parts":2`, "chunked"},
		{`"n":"approval"`, `"n":"maybe"`, "unknown"},
	}
	for c in cases {
		testing.expectf(t, strings.contains(good, c.from), "the sample has no %q", c.from)
		bad, _ := strings.replace(good, c.from, c.to, 1, context.temp_allocator)
		d, err := decode_full(bad)
		testing.expectf(t, strings.contains(err, c.want), "%s -> %s: want %q in %q", c.from, c.to, c.want, err)
		testing.expect_value(t, len(d.nodes), 0)
	}
	for bad in ([]string{"", "[", "{}", `{"v":1}`, "\xff", strings.repeat("[", 100_000, context.temp_allocator), `{"v":1,"type":"ui.patch","base":1,"gen":2,"view_rev":0,"ops":[["zap","0x1"]]}`}) {
		_, err := decode_full(bad)
		testing.expect(t, err != "")
		_, perr := decode_patch(bad, context.temp_allocator)
		testing.expect(t, perr != "")
	}
	for bad in ([]string{`[["put","0x1"]]`, `[["del","0x1","0x2"]]`, `[["kids","0x1",["zz"]]]`, `[["act",0]]`, `[["act",99999,null]]`, `[["text","0x1",3]]`, `[["theme",{"hash":"0x1"}]]`, `[["diag",{}]]`, `[[]]`, `[7]`}) {
		msg := fmt.tprintf(`{{"v":1,"type":"ui.patch","base":1,"gen":2,"view_rev":0,"ops":%s}}`, bad)
		_, err := decode_patch(msg, context.temp_allocator)
		testing.expectf(t, err != "", "%s decoded", bad)
	}
	for bad in ([]string{`{"v":18446744073709551617,"type":"ui.patch","base":18446744073709551617,"gen":2,"view_rev":0,"ops":[]}`, `{"v":1,"type":"ui.patch","base":1,"gen":2,"view_rev":0,"ops":[["act",1,{"id":"a","args":9223372036854775808}]]}`}) {
		_, err := decode_patch(bad, context.temp_allocator)
		testing.expectf(t, strings.contains(err, "unsafe integer"), "%s: %q", bad, err)
	}
	free_all(context.temp_allocator)
}

// ---- diff and apply ----

// Diffs old -> new, sends the patch through the codec, applies it to a copy of old, and expects
// new (and new's bytes). Counts the op kinds in hits.
round_trip_patch :: proc(t: ^testing.T, old, new: ^Tree, hits: ^map[string]int, loc := #caller_location) -> bool {
	ops := make([dynamic]Patch_Op, context.temp_allocator)
	if !testing.expect(t, tree_diff(old, new, &ops), "tree_diff refused", loc = loc) do return false
	for op in ops {
		name: string
		switch o in op {
		case Put: name = "put"
		case Kids: name = "kids"
		case Text: name = "text"
		case Del: name = "del"
		case Act: name = "act"
		case Theme: name = "theme"
		case Diag: name = "diag"
		}
		hits[name] += 1
	}
	enc := encode_patch(old.generation, new.generation, new.view_rev, ops[:], context.temp_allocator)
	p, err := decode_patch(enc, context.temp_allocator)
	if !testing.expectf(t, err == "", "decode_patch: %s\n%s", err, enc, loc = loc) do return false
	testing.expect_value(t, encode_patch(p.base, p.gen, p.view_rev, p.ops, context.temp_allocator), enc, loc = loc)
	c := tree_clone(old)
	defer tree_destroy(&c)
	ok, aerr := tree_apply_patch(&c, p)
	if !testing.expectf(t, ok, "apply: %s\n%s", aerr, enc, loc = loc) do return false
	eq, why := tree_equal(&c, new)
	if !testing.expectf(t, eq, "apply(old, diff(old, new)) != new: %s\n%s", why, enc, loc = loc) do return false
	testing.expect_value(t, encode_full(&c, context.temp_allocator), encode_full(new, context.temp_allocator), loc = loc)
	return true
}

@(test)
diff_of_the_same_tree_is_empty :: proc(t: ^testing.T) {
	s := sample_tree()
	defer tree_destroy(&s)
	ops := make([dynamic]Patch_Op, context.temp_allocator)
	testing.expect(t, tree_diff(&s, &s, &ops))
	testing.expect_value(t, len(ops), 0)
	c := tree_clone(&s)
	defer tree_destroy(&c)
	ok, err := tree_apply(&c, ops[:])
	testing.expect(t, ok, err)
	eq, why := tree_equal(&c, &s)
	testing.expect(t, eq, why)
	// what a patch cannot say: another root, providers, profile, diagnostics dropped
	o := tree_clone(&s)
	defer tree_destroy(&o)
	o.nodes[1].id = 77
	testing.expect(t, !tree_diff(&s, &o, &ops))
	o.nodes[1].id = s.nodes[1].id
	o.profile = 1
	testing.expect(t, !tree_diff(&s, &o, &ops))
	o.profile = 0
	o.providers[1].generation += 1
	testing.expect(t, !tree_diff(&s, &o, &ops))
	o.providers[1].generation -= 1
	pop(&o.diags)
	testing.expect(t, !tree_diff(&s, &o, &ops))
	testing.expect_value(t, len(ops), 0)
	free_all(context.temp_allocator)
}

@(test)
apply_refusals_change_nothing :: proc(t: ^testing.T) {
	s := sample_tree()
	defer tree_destroy(&s)
	before := encode_full(&s, context.temp_allocator)
	id :: proc(s: ^Tree, i: int) -> Node_Id {return s.nodes[i].id}
	Case :: struct {
		want: string,
		ops:  []Patch_Op,
	}
	cases := []Case {
		{"no node", {Text{99, "x"}}},
		{"no node", {Kids{id(&s, 2), {id(&s, 3), 99}}}},
		{"its own child", {Kids{id(&s, 2), {id(&s, 2)}}}},
		{"parent is not", {Kids{id(&s, 3), {id(&s, 2)}}}}, // 2 under its own child (and still listed by the root)
		{"twice", {Kids{id(&s, 2), {id(&s, 3), id(&s, 3)}}}},
		{"without a parent", {Put{55, 0, {kind = .Text}, {}}}},
		{"orphan", {Put{55, id(&s, 2), {kind = .Text}, {}}}}, // put but never listed
		{"its parent is not", {Put{id(&s, 3), id(&s, 7), {kind = .Button}, {}}}}, // moved without kids
		{"the root", {Del{id(&s, 1)}}},
		{"the root with a parent", {Put{id(&s, 1), id(&s, 2), {kind = .Column}, {key = "root"}}}},
		{"no node", {Del{id(&s, 7)}, Text{id(&s, 8), "gone"}}},
		{"no node", {Del{id(&s, 7)}, Del{id(&s, 7)}}},
		{"MAX_TEXT", {Text{id(&s, 4), strings.repeat("x", MAX_TEXT + 1, context.temp_allocator)}}},
		{"not UTF-8", {Text{id(&s, 4), "\xc3"}}},
		{"index", {Act{0, "x", "", 0}}},
		{"event", {Act{1, "", "", 0}}}, // node 3 still presses action 1
		{"no provider", {Diag{"nobody", "", "", 0, 0, ""}}},
		{"token", {Put{id(&s, 4), id(&s, 2), {kind = .Text, style = {fg = 2}}, {key = "count"}}, Theme{1, {{"accent", "#fff"}}}}},
		{"sorted", {Theme{1, {{"b", "1"}, {"a", "2"}}}}},
		{"two interactive surfaces", {Put{55, id(&s, 1), {kind = .Surface, surface = {kind = .Terminal, view = 7, view_kind = 1}}, {}}, Kids{id(&s, 1), {id(&s, 2), id(&s, 5), id(&s, 6), id(&s, 7), 55}}}},
	}
	for c in cases {
		ok, err := tree_apply(&s, c.ops)
		testing.expectf(t, !ok && strings.contains(err, c.want), "want %q, got ok=%v %q", c.want, ok, err)
		testing.expect_value(t, encode_full(&s, context.temp_allocator), before)
	}
	// A native node from a .Mod provider is refused; a .User provider may emit one.
	{
		ms := tree_clone(&s)
		defer tree_destroy(&ms)
		ms.providers[1].trust = .Mod
		mbefore := encode_full(&ms, context.temp_allocator)
		mok, merr := tree_apply(&ms, {Put{id(&ms, 8), id(&ms, 7), {kind = .Native, native = .Recovery, provider = 1}, {key = "item:1"}}})
		testing.expectf(t, !mok && strings.contains(merr, "untrusted"), "want untrusted, got ok=%v %q", mok, merr)
		testing.expect_value(t, encode_full(&ms, context.temp_allocator), mbefore)
	}
	p := Patch{base = 811, gen = 900}
	ok, err := tree_apply_patch(&s, p)
	testing.expect(t, !ok && strings.contains(err, "base"), err)
	testing.expect_value(t, s.generation, 812)
	// a patch must move the generation forward
	for gen in ([]u64{812, 3}) {
		ok, err = tree_apply_patch(&s, {base = 812, gen = gen})
		testing.expectf(t, !ok && strings.contains(err, "generation"), "gen %d: %v %q", gen, ok, err)
		testing.expect_value(t, s.generation, 812)
	}
	ok, err = tree_apply_patch(&s, {base = 812, gen = 813})
	testing.expect(t, ok, err)
	free_all(context.temp_allocator)
}

// del takes the subtree as linked now: a child an earlier kids op moved elsewhere stays.
@(test)
apply_del_keeps_a_moved_child :: proc(t: ^testing.T) {
	// root -> [D -> [X, Y], P]
	b: Tree_Builder
	builder_init(&b)
	builder_provider(&b, "deckhand", .Bundled)
	builder_open(&b, {id = 1, kind = .Column}, {})
	builder_open(&b, {id = 2, kind = .Column}, {})
	builder_leaf(&b, {id = 3, kind = .Text}, {})
	builder_leaf(&b, {id = 4, kind = .Text}, {})
	builder_close(&b)
	builder_leaf(&b, {id = 5, kind = .Column}, {})
	builder_close(&b)
	tr, err := builder_finish(&b)
	assert(err == "", err)
	defer tree_destroy(&tr)
	c := tree_clone(&tr)
	ok, aerr := tree_apply(&c, {Kids{5, {4}}, Del{2}}) // Y moved under P, then D deleted
	if testing.expect(t, ok, aerr) {
		testing.expect_value(t, len(c.nodes), 4) // root, P, Y
		found := false
		for n in c.nodes[1:] do if n.id == 4 do found = c.nodes[n.parent].id == 5
		testing.expect(t, found, "Y is not under P")
	}
	tree_destroy(&c)
	// X moved instead: kids cut D's chain after X, so Y is unreachable and the patch is refused
	before := encode_full(&tr, context.temp_allocator)
	ok, aerr = tree_apply(&tr, {Kids{5, {3}}, Del{2}})
	testing.expect(t, !ok && strings.contains(aerr, "orphan"), aerr)
	testing.expect_value(t, encode_full(&tr, context.temp_allocator), before)
	free_all(context.temp_allocator)
}

// ---- generated trees ----

G_Node :: struct {
	n:      Node,
	s:      Node_Strs,
	parent: int, // -1: the root
	kids:   [dynamic]int,
	alive:  bool,
}
G_Action :: struct {
	id, args: string,
	kind:     u8,
}
G_Diag :: struct {
	provider:   u16,
	file, text: string,
	line:       u32,
}
G :: struct {
	nodes:     [dynamic]G_Node,
	actions:   [dynamic]G_Action,
	tokens:    [dynamic][2]string,
	hash:      u64,
	diags:     [dynamic]G_Diag,
	next_view: u64,
}

STRS := [?]string{"", "a", "hello", `quote"s`, `back\slash`, "tab\tnew\nline", "ctl\x01\x1f", "ünïcødé", "emoji 😀", "<b>&amp;</b>", "/", "x y z"}
ARGS := [?]string{"", `{"session":12}`, `{"b":[1,2.5,true,null],"a":"x"}`, `[1,"two"]`, `"s"`, `-3`, `1e3`}
PLAIN_KINDS := [?]Node_Kind{.Row, .Column, .Stack, .Grid, .Split, .Scroll, .Spacer, .Separator, .Text, .Icon, .Badge, .Markdown, .Diff, .Button, .Toggle, .Field, .Menu, .Menu_Item, .Tree, .Tree_Item, .Tabs, .Tab, .Table, .Dialog, .Tooltip, .Focus_Group, .Slot}

pick_str :: proc() -> string {return STRS[rand.int_max(len(STRS))]}

g_random_fields :: proc(g: ^G, n: ^Node, s: ^Node_Strs) {
	size :: proc() -> Size {
		if rand.int_max(3) == 0 do return {}
		return {Size_Kind(rand.int_max(4)), rand.float32_range(-500, 500), f32(rand.int_max(50)), rand.int_max(2) == 0 ? 0 : rand.float32() * 1e6}
	}
	n.layout = {size(), size(), {u16(rand.int_max(9)), 0, u16(rand.int_max(70000) % 65536), 2}, u16(rand.int_max(4)), Dir(rand.int_max(2)), u8(rand.int_max(4)), u8(rand.int_max(256)), u32(rand.int_max(3))}
	tok :: proc(g: ^G) -> Token {return Token(rand.int_max(len(g.tokens) + 1))}
	n.style = {tok(g), tok(g), tok(g), tok(g), u8(rand.int_max(3)), u8(rand.int_max(3)), u8(rand.int_max(3)), u8(rand.int_max(6)), 0, 0, 0, 0}
	if n.kind not_in REVEAL_REFUSED do n.style.reveal = u8(rand.int_max(REVEAL_HOVER + 1))
	tint :: proc(tok: Token) -> u8 {return tok == 0 || rand.int_max(2) == 0 ? 0 : u8(1 + rand.int_max(TINT_MAX))}
	n.style.bg_alpha, n.style.fg_alpha, n.style.border_alpha = tint(n.style.bg), tint(n.style.fg), tint(n.style.border)
	n.sem.role, n.sem.live = u8(rand.int_max(5)), u8(rand.int_max(2))
	n.focus = {rand.int_max(2) == 0, i16(rand.int_max(65536) - 32768), u8(rand.int_max(3)), 0}
	n.events = {}
	for e in Event_Kind do if rand.int_max(4) == 0 do n.events[e] = Action_Ref(rand.int_max(len(g.actions) + 1))
	n.flags = transmute(Node_Flags)u32(rand.int_max(1 << uint(Node_Flag.Mirror))) // not Mirror
	n.src.line = rand.uint32()
	n.component = u16(rand.int_max(3))
	s.label, s.desc, s.text, s.icon, s.file = pick_str(), pick_str(), pick_str(), pick_str(), pick_str()
}

g_new_node :: proc(g: ^G, parent: int) -> int {
	n: Node
	s: Node_Strs
	n.id = Node_Id(rand.uint64() | 1)
	n.provider = u16(rand.int_max(2))
	switch rand.int_max(12) {
	case 0:
		n.kind = .Surface
		g.next_view += 1
		n.surface = {Surface_Kind(1 + rand.int_max(7)), g.next_view, u8(rand.int_max(2))}
	case 1:
		n.kind = .Native
		n.native = Native_Kind(1 + rand.int_max(4))
		n.provider = 0
	case:
		n.kind = PLAIN_KINDS[rand.int_max(len(PLAIN_KINDS))]
	}
	g_random_fields(g, &n, &s)
	s.key = fmt.tprintf("k%d", rand.int_max(1000))
	append(&g.nodes, G_Node{n = n, s = s, parent = parent, kids = make([dynamic]int, context.temp_allocator), alive = true})
	i := len(g.nodes) - 1
	if parent >= 0 do append(&g.nodes[parent].kids, i)
	return i
}

g_random :: proc() -> G {
	g := G {
		nodes   = make([dynamic]G_Node, context.temp_allocator),
		actions = make([dynamic]G_Action, context.temp_allocator),
		tokens  = make([dynamic][2]string, context.temp_allocator),
		diags   = make([dynamic]G_Diag, context.temp_allocator),
		hash    = rand.uint64(),
	}
	for i in 0 ..< rand.int_max(5) do append(&g.tokens, [2]string{fmt.tprintf("t%02d", i * 10), pick_str()})
	for _ in 0 ..< rand.int_max(6) do append(&g.actions, G_Action{fmt.tprintf("act.%d", rand.int_max(100)), ARGS[rand.int_max(len(ARGS))], u8(rand.int_max(3))})
	if rand.int_max(2) == 0 do append(&g.diags, G_Diag{1, "a.lua", pick_str(), 3})
	g_new_node(&g, -1)
	g.nodes[0].n.kind, g.nodes[0].n.surface, g.nodes[0].n.native = .Column, {}, .None
	for _ in 0 ..< rand.int_max(60) do g_new_node(&g, g_pick(&g, 0))
	return g
}

g_copy :: proc(g: ^G) -> G {
	c := g^
	c.nodes = slice.clone_to_dynamic(g.nodes[:], context.temp_allocator)
	for &n in c.nodes do n.kids = slice.clone_to_dynamic(n.kids[:], context.temp_allocator)
	c.actions = slice.clone_to_dynamic(g.actions[:], context.temp_allocator)
	c.tokens = slice.clone_to_dynamic(g.tokens[:], context.temp_allocator)
	c.diags = slice.clone_to_dynamic(g.diags[:], context.temp_allocator)
	return c
}

// a random live node (from from on, so 1 skips the root), or the root
g_pick :: proc(g: ^G, from: int) -> int {
	for _ in 0 ..< 50 {
		i := from + rand.int_max(len(g.nodes) - from) if len(g.nodes) > from else 0
		if g.nodes[i].alive do return i
	}
	return 0
}
g_depth :: proc(g: ^G, i: int) -> int {
	d := 1
	for j := i; g.nodes[j].parent >= 0; j = g.nodes[j].parent do d += 1
	return d
}
g_height :: proc(g: ^G, i: int) -> int {
	h := 0
	for k in g.nodes[i].kids do h = max(h, g_height(g, k))
	return h + 1
}
g_under :: proc(g: ^G, i, top: int) -> bool {
	for j := i; j >= 0; j = g.nodes[j].parent do if j == top do return true
	return false
}
g_unlink :: proc(g: ^G, i: int) {
	p := &g.nodes[g.nodes[i].parent]
	if k, found := slice.linear_search(p.kids[:], i); found do ordered_remove(&p.kids, k)
}
g_kill :: proc(g: ^G, i: int) {
	g.nodes[i].alive = false
	for k in g.nodes[i].kids do g_kill(g, k)
}
g_move :: proc(g: ^G, i, to: int) -> bool {
	if i == 0 || g_under(g, to, i) || g_depth(g, to) + g_height(g, i) > 40 do return false
	g_unlink(g, i)
	g.nodes[i].parent = to
	inject_at(&g.nodes[to].kids, rand.int_max(len(g.nodes[to].kids) + 1), i)
	return true
}

Edit :: enum {Text, Fields, Key, Delete, Move, Insert, Reorder, Rescue, Actions, Theme, Diag}

g_mutate :: proc(g: ^G, hits: ^map[string]int) {
	for _ in 0 ..< 1 + rand.int_max(4) {
		e := Edit(rand.int_max(len(Edit)))
		switch e {
		case .Text: g.nodes[g_pick(g, 0)].s.text = pick_str()
		case .Fields:
			i := g_pick(g, 0)
			s := g.nodes[i].s
			g_random_fields(g, &g.nodes[i].n, &g.nodes[i].s)
			g.nodes[i].s.key = s.key
		case .Key: g.nodes[g_pick(g, 1)].s.key = fmt.tprintf("k%d", rand.int_max(1000))
		case .Delete:
			i := g_pick(g, 1)
			if i == 0 do continue
			g_unlink(g, i)
			g_kill(g, i)
		case .Move: if g_move(g, g_pick(g, 1), g_pick(g, 0)) do hits["edit move"] += 1
		case .Insert: for _ in 0 ..< 1 + rand.int_max(3) do g_new_node(g, g_pick(g, 0))
		case .Reorder:
			i := g_pick(g, 0)
			rand.shuffle(g.nodes[i].kids[:])
		case .Rescue:
			// a node under x moves out, then x is deleted: the patch puts it (and its subtree) afresh
			x := g_pick(g, 1)
			if x == 0 || len(g.nodes[x].kids) == 0 do continue
			y := g.nodes[x].kids[rand.int_max(len(g.nodes[x].kids))]
			if len(g.nodes[y].kids) > 0 && rand.int_max(2) == 0 do y = g.nodes[y].kids[0]
			to := g_pick(g, 0)
			if g_under(g, to, x) || !g_move(g, y, to) do continue
			g_unlink(g, x)
			g_kill(g, x)
			hits["edit rescue"] += 1
		case .Actions:
			switch rand.int_max(3) {
			case 0: append(&g.actions, G_Action{fmt.tprintf("act.%d", rand.int_max(100)), ARGS[rand.int_max(len(ARGS))], 0})
			case 1: if len(g.actions) > 0 do g.actions[rand.int_max(len(g.actions))].args = ARGS[rand.int_max(len(ARGS))]
			case 2:
				if len(g.actions) == 0 do continue
				pop(&g.actions)
				for &n in g.nodes do for &r in n.n.events do if int(r) > len(g.actions) do r = 0
				hits["edit drop action"] += 1
			}
		case .Theme:
			switch rand.int_max(3) {
			case 0: if len(g.tokens) > 0 do g.tokens[rand.int_max(len(g.tokens))][1] = pick_str()
			case 1: g.hash = rand.uint64()
			case 2:
				if len(g.tokens) == 0 do continue
				pop(&g.tokens)
				for &n in g.nodes {
					st := &n.n.style
					for tk in ([]^Token{&st.bg, &st.fg, &st.border, &st.radius}) do if int(tk^) > len(g.tokens) do tk^ = 0
					if st.bg == 0 do st.bg_alpha = 0 // a tint goes with its token
					if st.fg == 0 do st.fg_alpha = 0
					if st.border == 0 do st.border_alpha = 0
				}
			}
		case .Diag: append(&g.diags, G_Diag{0, "b.lua", pick_str(), rand.uint32()})
		}
	}
}

g_build :: proc(g: ^G, gen, base: u64) -> Tree {
	b: Tree_Builder
	builder_init(&b, gen, gen * 3)
	b.tree.base_generation = base
	builder_provider(&b, "deckhand", .Bundled, 1)
	builder_provider(&b, "user", .User, 2)
	for tok in g.tokens do builder_token(&b, tok[0], tok[1])
	b.tree.theme.hash = g.hash
	for a in g.actions do builder_action(&b, a.id, a.args, a.kind)
	node :: proc(g: ^G, b: ^Tree_Builder, i: int) {
		builder_open(b, g.nodes[i].n, g.nodes[i].s)
		for k in g.nodes[i].kids do node(g, b, k)
		builder_close(b)
	}
	node(g, &b, 0)
	for d in g.diags do builder_diag(&b, d.provider, "c", d.file, d.line, 1, d.text)
	t, err := builder_finish(&b)
	assert(err == "", err)
	return t
}

@(test)
generated_trees_round_trip :: proc(t: ^testing.T) {
	hits := make(map[string]int)
	defer delete(hits)
	for _ in 0 ..< 150 {
		g := g_random()
		old := g_build(&g, 1, 0)
		testing.expect_value(t, uiir_check(&old), "")
		// the full codec
		d, err := decode_full(encode_full(&old, context.temp_allocator))
		if testing.expect_value(t, err, "") {
			eq, why := tree_equal(&old, &d)
			testing.expect(t, eq, why)
			tree_destroy(&d)
		}
		// a sequence of patches, applied in turn to one replica (as a client does)
		replica := tree_clone(&old)
		prev := old
		for step in 0 ..< 5 {
			g2 := g_copy(&g)
			g_mutate(&g2, &hits)
			new := g_build(&g2, u64(step + 2), prev.generation)
			testing.expect_value(t, uiir_check(&new), "")
			round_trip_patch(t, &prev, &new, &hits)
			ops := make([dynamic]Patch_Op, context.temp_allocator)
			tree_diff(&prev, &new, &ops)
			ok, aerr := tree_apply_patch(&replica, {prev.generation, new.generation, new.view_rev, ops[:]})
			testing.expect(t, ok, aerr)
			tree_destroy(&prev)
			prev, g = new, g2
		}
		eq, why := tree_equal(&replica, &prev)
		testing.expect(t, eq, why)
		tree_destroy(&replica)
		tree_destroy(&prev)
		free_all(context.temp_allocator)
	}
	// sometimes: every op and the hard edits happened
	for name in ([]string{"put", "kids", "text", "del", "act", "theme", "diag", "edit move", "edit rescue", "edit drop action"}) {
		testing.expectf(t, hits[name] > 0, "never hit: %s (%v)", name, hits)
	}
}

// Every pair of trees over a root R and nodes A, B, C (each absent or under any other present
// node, children in any order, A's text one of two): apply(old, diff(old, new)) == new.
@(test)
small_trees_exhaustive :: proc(t: ^testing.T) {
	Config :: struct {
		parent: [4]int, // 0: absent; else 1..4 (R, A, B, C)
		order:  [3]int, // the order of A, B, C among siblings
		text:   bool,
	}
	PERMS := [6][3]int{{1, 2, 3}, {1, 3, 2}, {2, 1, 3}, {2, 3, 1}, {3, 1, 2}, {3, 2, 1}}
	build :: proc(c: Config) -> Tree {
		b: Tree_Builder
		builder_init(&b)
		builder_provider(&b, "deckhand", .Bundled)
		node :: proc(b: ^Tree_Builder, c: Config, i: int) {
			builder_open(b, {id = Node_Id(i * 100), kind = i == 1 ? .Column : .Text}, {text = i == 2 && c.text ? "y" : "x"})
			for k in c.order do if c.parent[k] == i do node(b, c, k + 1)
			builder_close(b)
		}
		node(&b, c, 1)
		tr, err := builder_finish(&b)
		assert(err == "", err)
		return tr
	}
	// parent choice j: 0 absent, else the j-th node other than self (R first)
	choose :: proc(self, j: int) -> int {
		if j == 0 do return 0
		n := 0
		for o in 1 ..= 4 do if o != self {
			n += 1
			if n == j do return o
		}
		return 0
	}
	trees := make([dynamic]Tree, context.temp_allocator)
	seen := make(map[string]bool, context.temp_allocator)
	for pa in 0 ..< 4 do for pb in 0 ..< 4 do for pc in 0 ..< 4 do for perm in PERMS do for text in ([]bool{false, true}) {
		c := Config{{0, choose(2, pa), choose(3, pb), choose(4, pc)}, {perm[0], perm[1], perm[2]}, text}
		// present nodes hang from present nodes, without a cycle
		ok := true
		for k in 1 ..< 4 {
			if c.parent[k] == 0 do continue
			j, steps := k + 1, 0
			for j != 1 && ok {
				p := c.parent[j - 1]
				if p == 0 || steps > 4 do ok = false
				j = p
				steps += 1
			}
		}
		if !ok do continue
		tr := build(c)
		enc := encode_full(&tr, context.temp_allocator)
		if enc in seen {tree_destroy(&tr); continue} // the order only matters among siblings
		seen[enc] = true
		append(&trees, tr)
	}
	pairs := 0
	hits := make(map[string]int)
	defer delete(hits)
	for &a in trees do for &b in trees {
		ops := make([dynamic]Patch_Op, context.temp_allocator)
		if !testing.expect(t, tree_diff(&a, &b, &ops)) do return
		c := tree_clone(&a)
		ok, err := tree_apply(&c, ops[:])
		if !testing.expect(t, ok, err) do return
		eq, why := tree_equal(&c, &b)
		if !testing.expect(t, eq, why) do return
		for op in ops do if _, is_del := op.(Del); is_del do hits["del"] += 1
		pairs += 1
		tree_destroy(&c)
	}
	for &tr in trees do tree_destroy(&tr)
	testing.expect(t, len(trees) > 50)
	testing.expect_value(t, pairs, len(trees) * len(trees))
	testing.expect(t, hits["del"] > 0)
	free_all(context.temp_allocator)
}

// ---- golden vectors ----

cycle_tree :: proc() -> Tree {
	b: Tree_Builder
	builder_init(&b, 5, 9)
	builder_provider(&b, "deckhand", .Bundled)
	builder_open(&b, {kind = .Column}, {key = "root"})
	builder_open(&b, {kind = .Row}, {key = "a"})
	builder_leaf(&b, {kind = .Text}, {key = "b", text = "b"})
	builder_close(&b)
	builder_close(&b)
	tr, err := builder_finish(&b)
	assert(err == "", err)
	tr.nodes[3].first_child = 2 // b lists a, its parent, as its child
	return tr
}

@(test)
golden_vectors :: proc(t: ^testing.T) {
	regold := os.get_env("UI_WIRE_REGOLD", context.temp_allocator) == "1"
	base := sample_tree()
	defer tree_destroy(&base)
	edited := sample_tree("4 waiting", with_extra = true)
	edited.generation, edited.base_generation, edited.view_rev = 813, 812, 4472
	defer tree_destroy(&edited)
	pruned := sample_tree(without_list = true)
	pruned.generation, pruned.base_generation, pruned.view_rev = 813, 812, 4472
	defer tree_destroy(&pruned)
	elided := sample_tree()
	defer tree_destroy(&elided)
	elided.generation, elided.base_generation, elided.view_rev = 813, 812, 4472
	elided.nodes[4].flags, elided.nodes[9].flags = {.Elide_End}, {.Elide_Middle}
	sheet := sample_tree()
	defer tree_destroy(&sheet)
	sheet.generation, sheet.base_generation, sheet.view_rev = 813, 812, 4472
	sheet.nodes[7].kind, sheet.nodes[7].flags = .Dialog, {.End_Sheet}
	tinted := sample_tree()
	defer tree_destroy(&tinted)
	tinted.generation, tinted.base_generation, tinted.view_rev = 813, 812, 4472
	tinted.nodes[3].style.bg_alpha = 12 // "accent/12"
	tinted.nodes[4].style.fg, tinted.nodes[4].style.fg_alpha, tinted.nodes[4].style.border, tinted.nodes[4].style.border_alpha = 1, 40, 2, 99
	// reveal = "hover" on a button, nothing else changed (a reveal-only put)
	revealed := sample_tree()
	defer tree_destroy(&revealed)
	revealed.generation, revealed.base_generation, revealed.view_rev = 813, 812, 4472
	revealed.nodes[3].style.reveal = REVEAL_HOVER
	bad := cycle_tree()
	defer tree_destroy(&bad)
	patch :: proc(old, new: ^Tree) -> string {
		ops := make([dynamic]Patch_Op, context.temp_allocator)
		assert(tree_diff(old, new, &ops))
		return encode_patch(old.generation, new.generation, new.view_rev, ops[:], context.temp_allocator)
	}
	Vector :: struct {
		name, bytes: string,
		want:        ^Tree, // a patch: base after it; nil for ui.full
		refused:     string,
	}
	vectors := []Vector {
		{"full_minimal", encode_full(&base, context.temp_allocator), nil, ""},
		{"patch_edit", patch(&base, &edited), &edited, ""},
		{"patch_delete_subtree", patch(&base, &pruned), &pruned, ""},
		{"patch_elide", patch(&base, &elided), &elided, ""},
		{"patch_sheet", patch(&base, &sheet), &sheet, ""},
		{"patch_tint", patch(&base, &tinted), &tinted, ""},
		{"patch_reveal", patch(&base, &revealed), &revealed, ""},
		{"invalid_cycle", encode_full(&bad, context.temp_allocator), nil, "cycle"},
	}
	files: [8]string
	for v, i in vectors {
		path := fmt.tprintf("%s/%s.json", GOLDEN_DIR, v.name)
		if regold {
			os.make_directory_all(GOLDEN_DIR)
			if _, err := os.stat(path, context.temp_allocator); err != nil do testing.expect(t, os.write_entire_file(path, transmute([]u8)v.bytes) == nil)
		}
		data, err := os.read_entire_file(path, context.temp_allocator)
		if !testing.expectf(t, err == nil, "%s missing (a frozen vector; UI_WIRE_REGOLD=1 writes new ones)", path) do continue
		files[i] = string(data)
		testing.expectf(t, files[i] == v.bytes, "%s: a frozen encoding changed:\n  want %s\n  got  %s", path, files[i], v.bytes)
	}
	// replay the files themselves: the full decodes and re-encodes to its bytes, each patch
	// applies to it and gives the tree it was made from, the cycle is refused
	if files[0] == "" do return
	full, err := decode_full(files[0])
	if !testing.expect_value(t, err, "") do return
	defer tree_destroy(&full)
	testing.expect_value(t, encode_full(&full, context.temp_allocator), files[0])
	for v, i in vectors[1:7] {
		p, perr := decode_patch(files[i + 1], context.temp_allocator)
		if !testing.expectf(t, perr == "", "%s: %s", v.name, perr) do continue
		testing.expect_value(t, encode_patch(p.base, p.gen, p.view_rev, p.ops, context.temp_allocator), files[i + 1])
		c := tree_clone(&full)
		ok, aerr := tree_apply_patch(&c, p)
		testing.expectf(t, ok, "%s: %s", v.name, aerr)
		eq, why := tree_equal(&c, v.want)
		testing.expectf(t, eq, "%s: %s", v.name, why)
		tree_destroy(&c)
	}
	_, cerr := decode_full(files[7])
	testing.expectf(t, strings.contains(cerr, "cycle"), "invalid_cycle: %q", cerr)
	free_all(context.temp_allocator)
}

// ---- stable action slots (builder_reuse_actions) ----

// A list: a row per id (its own action) and a tail button after them; built over prev's slots.
@(private = "file")
slots_tree :: proc(ids: []int, prev: ^Tree) -> Tree {
	b: Tree_Builder
	builder_init(&b, 2, 1)
	if prev != nil do builder_reuse_actions(&b, prev)
	builder_provider(&b, "deckhand", .Bundled)
	builder_open(&b, {kind = .Column}, {key = "root"})
	for id in ids {
		a := builder_action(&b, "focus_session", fmt.tprintf(`{{"session":%d}}`, id))
		builder_leaf(&b, {kind = .Button, events = ev(.Press, a)}, {key = fmt.tprintf("row:%d", id), text = "row"})
	}
	tail := builder_action(&b, "next_needing_you")
	builder_leaf(&b, {kind = .Button, events = ev(.Press, tail)}, {key = "tail", text = "Next"})
	builder_close(&b)
	tr, err := builder_finish(&b)
	assert(err == "", err)
	return tr
}

// Requirements (W09 invalidation): an action-bearing node added early in pre-order re-puts no
// later node whose action is unchanged (the patch is the new node, its parent's kids and the
// action slot); the patch applies to the old tree giving the new one, and the full with empty
// slots round-trips; insert/remove churn keeps the table bounded (live actions plus one build's
// churn) and every tree valid; a table over half MAX_ACTIONS that is mostly empty is compacted.
@(test)
action_slots_are_stable :: proc(t: ^testing.T) {
	prev := slots_tree({4, 5}, nil)
	defer tree_destroy(&prev)
	next := slots_tree({3, 4, 5}, &prev)
	defer tree_destroy(&next)
	testing.expect_value(t, uiir_check(&next), "")
	ops := make([dynamic]Patch_Op, context.temp_allocator)
	testing.expect(t, tree_diff(&prev, &next, &ops), "a patch says it")
	puts, acts := 0, 0
	for op in ops {
		#partial switch o in op {
		case Put: puts += 1; testing.expect(t, str_get(&next, next.nodes[node_index_of(&next, o.id)].key) == "row:3", "only the new row is put")
		case Act: acts += 1
		}
	}
	testing.expect_value(t, puts, 1)
	testing.expect_value(t, acts, 1)
	// the same without reuse: the old (dense) allocation re-puts every later row (the fault this fixes)
	dense := slots_tree({3, 4, 5}, nil)
	defer tree_destroy(&dense)
	dops := make([dynamic]Patch_Op, context.temp_allocator)
	tree_diff(&prev, &dense, &dops)
	dputs := 0
	for op in dops do if _, is := op.(Put); is do dputs += 1
	testing.expect(t, dputs > 1, "dense allocation re-puts later rows")
	// apply(prev, diff) == next; a removal leaves an empty slot that round-trips through the codec
	c := tree_clone(&prev)
	defer tree_destroy(&c)
	ok, err := tree_apply(&c, ops[:])
	testing.expect(t, ok, err)
	eq, why := tree_equal(&c, &next)
	testing.expect(t, eq, why)
	holed := slots_tree({3, 5}, &next)
	defer tree_destroy(&holed)
	testing.expect_value(t, uiir_check(&holed), "")
	empty := 0
	for a in holed.actions[1:] do if a.id.len == 0 do empty += 1
	testing.expect_value(t, empty, 1)
	full := encode_full(&holed, context.temp_allocator)
	back, derr := decode_full(full)
	testing.expect_value(t, derr, "")
	beq, bwhy := tree_equal(&back, &holed)
	testing.expect(t, beq, bwhy)
	tree_destroy(&back)
	hops := make([dynamic]Patch_Op, context.temp_allocator)
	testing.expect(t, tree_diff(&next, &holed, &hops), "removal is a patch")
	c2 := tree_clone(&next)
	defer tree_destroy(&c2)
	ok, err = tree_apply(&c2, hops[:])
	testing.expect(t, ok, err)
	eq, why = tree_equal(&c2, &holed)
	testing.expect(t, eq, why)
	// churn: 2000 rounds of insert one, remove one, over a window of 20 live rows: bounded
	r := rand.create(7)
	gen := rand.default_random_generator(&r)
	cur := slots_tree({}, nil)
	live := make([dynamic]int)
	defer delete(live)
	next_id := 100
	max_slots := 0
	for round in 0 ..< 2000 {
		if len(live) < 20 || (len(live) < 24 && rand.int_max(2, gen) == 0) {
			inject_at(&live, rand.int_max(len(live) + 1, gen), next_id)
			next_id += 1
		} else {
			ordered_remove(&live, rand.int_max(len(live), gen))
		}
		nt := slots_tree(live[:], &cur)
		if msg := uiir_check(&nt); msg != "" {
			testing.expectf(t, false, "round %d: %s", round, msg)
			tree_destroy(&nt)
			break
		}
		max_slots = max(max_slots, len(nt.actions) - 1)
		tree_destroy(&cur)
		cur = nt
		free_all(context.temp_allocator)
	}
	tree_destroy(&cur)
	testing.expectf(t, max_slots <= 26, "the table stays bounded: %d slots for at most 25 live actions", max_slots)
	// compaction: a mostly empty table over MAX_ACTIONS/2 is not reused
	big: Tree_Builder
	builder_init(&big, 1, 1)
	builder_provider(&big, "deckhand", .Bundled)
	builder_open(&big, {kind = .Column}, {key = "root"})
	for i in 0 ..< MAX_ACTIONS / 2 + 10 do builder_action(&big, "x", fmt.tprintf(`{{"i":%d}}`, i))
	last := builder_action(&big, "keep")
	builder_leaf(&big, {kind = .Button, events = ev(.Press, last)}, {key = "b", text = "b"})
	builder_close(&big)
	sparse, serr := builder_finish(&big)
	testing.expect_value(t, serr, "")
	for i in 1 ..< len(sparse.actions) - 1 do sparse.actions[i] = {} // only "keep" is live
	compact := slots_tree({1}, &sparse)
	testing.expect_value(t, len(compact.actions), 3) // dense again: row:1 and tail
	tree_destroy(&compact)
	tree_destroy(&sparse)
}

@(private = "file")
node_index_of :: proc(t: ^Tree, id: Node_Id) -> u32 {
	for i in 1 ..< len(t.nodes) do if t.nodes[i].id == id do return u32(i)
	return 0
}

// A tree of n actions with args offset+i on one node (prev: reuse its slots), or its refusal.
@(private = "file")
full_actions_tree :: proc(n, offset: int, prev: ^Tree) -> (Tree, string) {
	b: Tree_Builder
	builder_init(&b, 1, 1)
	if prev != nil do builder_reuse_actions(&b, prev)
	builder_provider(&b, "deckhand", .Bundled)
	first: Action_Ref
	for i in 0 ..< n {
		a := builder_action(&b, "x", fmt.tprintf(`{{"i":%d}}`, offset + i))
		if i == 0 do first = a
	}
	builder_leaf(&b, {kind = .Button, events = ev(.Press, first)}, {key = "root", text = "b"})
	return builder_finish(&b)
}

// Requirement (W09 round 1): reuse never refuses a compose that has at most MAX_ACTIONS live
// actions. A committed tree with exactly MAX_ACTIONS recomposes unchanged and with every
// action's args changed (the freed slots are offered to the new actions); MAX_ACTIONS + 1 live
// actions is still refused.
@(test)
action_reuse_at_max_actions :: proc(t: ^testing.T) {
	prev, err := full_actions_tree(MAX_ACTIONS, 0, nil)
	defer tree_destroy(&prev)
	testing.expect_value(t, err, "")
	testing.expect_value(t, len(prev.actions) - 1, MAX_ACTIONS)
	same, serr := full_actions_tree(MAX_ACTIONS, 0, &prev)
	defer tree_destroy(&same)
	testing.expect_value(t, serr, "")
	testing.expect_value(t, uiir_check(&same), "")
	eq, why := tree_equal(&prev, &same)
	testing.expect(t, eq, why)
	changed, cerr := full_actions_tree(MAX_ACTIONS, MAX_ACTIONS, &prev)
	defer tree_destroy(&changed)
	testing.expect_value(t, cerr, "")
	testing.expect_value(t, uiir_check(&changed), "")
	testing.expect_value(t, len(changed.actions) - 1, MAX_ACTIONS)
	half, herr := full_actions_tree(MAX_ACTIONS, MAX_ACTIONS / 2, &prev) // half kept, half new
	defer tree_destroy(&half)
	testing.expect_value(t, herr, "")
	testing.expect_value(t, uiir_check(&half), "")
	over, oerr := full_actions_tree(MAX_ACTIONS + 1, 0, &prev)
	defer tree_destroy(&over)
	testing.expect_value(t, oerr, "actions over MAX_ACTIONS")
	free_all(context.temp_allocator)
}

// The shortcut byte is append-only. A focused pane's first through ninth tab
// retain their declaration through the same wire codec as menu buttons.
@(test)
tab_shortcuts_round_trip :: proc(t: ^testing.T) {
	for name, i in ([]string{"", "f2", "cmd+backspace", "j", "k", "cmd+z", "a", "d", "x"}) do testing.expect_value(t, SHORTCUT_NAMES[i], name)
	b: Tree_Builder
	builder_init(&b, 1, 1)
	builder_provider(&b, "deckhand", .Bundled, 1)
	builder_open(&b, {kind = .Tabs}, {key = "tabs"})
	for i in 1 ..= 9 {
		name := fmt.tprintf("cmd+%d", i)
		index, found := slice.linear_search(SHORTCUT_NAMES[:], name)
		testing.expect(t, found && index == 8+i, name)
		builder_leaf(&b, {kind = .Tab, focus = {shortcut = u8(8+i)}}, {key = name})
	}
	builder_close(&b)
	s, err := builder_finish(&b)
	defer tree_destroy(&s)
	if !testing.expect_value(t, err, "") do return
	testing.expect_value(t, uiir_check(&s), "")
	d, why := decode_full(encode_full(&s, context.temp_allocator))
	defer tree_destroy(&d)
	if !testing.expect_value(t, why, "") do return
	equal, message := tree_equal(&s, &d)
	testing.expect(t, equal, message)
}

// ---- tints ----

// "<token>/<NN>": token_tint_split accepts exactly NN in 1..99 (decimal, no leading zero) after a
// nonempty name, and gives back what was written; a plain name is a tint of 0 (as the theme has it).
@(test)
token_tint_split_sweep :: proc(t: ^testing.T) {
	accepted, refused := 0, 0
	for name in ([]string{"accent", "sel", "term.ansi.1", "radius.md", "x"}) {
		n, pct, ok := token_tint_split(name)
		testing.expect(t, ok && n == name && pct == 0, name)
		for v in 0 ..= 100 {
			for form in ([]string{"%s/%d", "%s/0%d", "%s/%d/3", "%s/%d/", "%s/ %d", "%s/+%d", "%s/-%d", "/%d"}) {
				s := form == "/%d" ? fmt.tprintf(form, v) : fmt.tprintf(form, name, v)
				n, pct, ok := token_tint_split(s)
				want := form == "%s/%d" && v >= TINT_MIN && v <= TINT_MAX
				testing.expectf(t, ok == want, "%q: ok %v, want %v", s, ok, want)
				if ok {
					testing.expectf(t, n == name && int(pct) == v, "%q: %q %d", s, n, pct)
					accepted += 1
				} else do refused += 1
			}
		}
	}
	for s in ([]string{"accent/", "/", "/12", "accent/x", "accent/1x", "accent/1.5", "accent//12", "accent/١٢", "accent/12/3", "accent/100", "accent/0", "accent/00"}) {
		_, _, ok := token_tint_split(s)
		testing.expectf(t, !ok, "%q is refused", s)
	}
	testing.expect_value(t, accepted, 5 * 99) // sometimes: both sides ran
	testing.expect(t, refused > 5 * 99)
}

// ---- reveal ----

// The browser refuses a reveal on the same kinds (web/src/uitree/types.ts REVEAL_REFUSED), so the
// window and the browser never disagree about a tree; and a reveal on any other kind is fine.
@(test)
reveal_refused_kinds_agree_with_the_browser :: proc(t: ^testing.T) {
	data, err := os.read_entire_file("web/src/uitree/types.ts", context.temp_allocator)
	if !testing.expect(t, err == nil, "reads web/src/uitree/types.ts (run from the repo root)") do return
	src := string(data)
	at := strings.index(src, "export const REVEAL_REFUSED")
	if !testing.expect(t, at >= 0, "REVEAL_REFUSED in types.ts") do return
	line := src[at:]
	line = line[:strings.index_byte(line, '\n')]
	refused := 0
	for k in Node_Kind {
		if k == .None do continue
		in_ts := strings.contains(line, fmt.tprintf("%q", NODE_KIND_NAMES[k]))
		testing.expectf(t, in_ts == (k in REVEAL_REFUSED), "%s: browser refuses %v, window %v", NODE_KIND_NAMES[k], in_ts, k in REVEAL_REFUSED)
		tr := sample_tree()
		tr.nodes[3].kind, tr.nodes[3].style.reveal = k, REVEAL_HOVER
		if k == .Surface do tr.nodes[3].surface = {kind = .Terminal, view = 99, view_kind = 1}
		if k == .Native do tr.nodes[3].native = .Attention
		msg := uiir_check(&tr)
		if k in REVEAL_REFUSED {
			testing.expectf(t, strings.contains(msg, "reveal"), "%s with a reveal refused: %q", NODE_KIND_NAMES[k], msg)
			refused += 1
		} else do testing.expectf(t, !strings.contains(msg, "reveal"), "%s with a reveal: %q", NODE_KIND_NAMES[k], msg)
		tree_destroy(&tr)
	}
	testing.expect_value(t, refused, card(REVEAL_REFUSED))
}
