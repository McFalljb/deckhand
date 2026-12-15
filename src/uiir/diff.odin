package uiir

import "core:fmt"
import "core:slice"

// One ui.patch op (§3.4). Strings are borrowed: from the new tree (tree_diff) or the decode's
// allocator (decode_patch); tree_apply copies them into the tree.
Put :: struct {
	id, parent: Node_Id, // parent 0: the root
	node:       Node, // links and Strs ignored
	s:          Node_Strs,
}
Kids :: struct {
	id:   Node_Id,
	kids: []Node_Id,
}
Text :: struct {
	id:   Node_Id,
	text: string,
}
Del :: struct {
	id: Node_Id,
}
Act :: struct {
	index:         u32,
	id, args_json: string, // id "": clear the slot
	kind:          u8,
}
Theme :: struct {
	hash:   u64,
	tokens: [][2]string, // name, value; sorted by name
}
Diag :: struct {
	provider, component, file: string,
	line:                      u32,
	level:                     u8,
	text:                      string,
}
Patch_Op :: union {
	Put,
	Kids,
	Text,
	Del,
	Act,
	Theme,
	Diag,
}
Patch :: struct {
	base, gen, view_rev: u64,
	ops:                 []Patch_Op,
}

// Semantics of the ops, in order (tree_apply):
// - put: create the node (no children yet) or replace an existing one's fields, keeping its
//   children; parent must exist (0 for the root, and only for it);
// - kids: set a node's children (each child's parent too), in order;
// - text: set a node's text;
// - del: remove the node and every node in its subtree (as linked now: a chain ends at the
//   first child an earlier kids op gave another parent); later ops may put an id again;
// - act: set action slot index (an empty id clears it; trailing cleared slots are dropped);
// - theme: replace the theme; diag: append a diagnostic (provider by id).
// After the ops the tree is rebuilt in pre-order from the root (so equal trees are equal
// arrays) and must pass uiir_check, else nothing changes.

// Appends to out the ops that turn old into new (each tree valid), in the order Del, Theme,
// Act, Put (pre-order), Kids, Text, Diag. False (out unchanged) when a patch cannot say it
// and the client needs ui.full: another api, profile, root id or providers, or diagnostics
// that are not old's plus more. Kids slices are allocated with out's allocator.
tree_diff :: proc(old, new: ^Tree, out: ^[dynamic]Patch_Op) -> bool {
	if old.api != new.api || old.profile != new.profile do return false
	if old.nodes[old.root].id != new.nodes[new.root].id do return false
	if len(old.providers) != len(new.providers) || len(old.diags) > len(new.diags) do return false
	for p, i in old.providers {
		q := new.providers[i]
		if str_get(old, p.id) != str_get(new, q.id) || p.trust != q.trust || p.generation != q.generation || p.hash != q.hash do return false
	}
	for d, i in old.diags do if !diag_same(old, d, new, new.diags[i]) do return false
	if new.root == 0 do return true // both empty

	allocator := out.allocator
	if allocator.procedure == nil do allocator = context.allocator
	new_ids := make(map[Node_Id]u32, len(new.nodes), context.temp_allocator)
	for i in 1 ..< len(new.nodes) do new_ids[new.nodes[i].id] = u32(i)
	old_ids := make(map[Node_Id]u32, len(old.nodes), context.temp_allocator)
	for i in 1 ..< len(old.nodes) do old_ids[old.nodes[i].id] = u32(i)

	// gone: deleted, or under a deleted node (the del takes it, so new puts it afresh)
	gone := make([]bool, len(old.nodes), context.temp_allocator)
	for i in preorder(old) {
		nd := old.nodes[i]
		_, kept := new_ids[nd.id]
		if gone[nd.parent] {gone[i] = true; continue}
		if !kept {
			gone[i] = true
			append(out, Del{nd.id})
		}
	}
	if !theme_same(old, new) {
		toks := make([][2]string, len(new.theme.tokens), allocator)
		for tok, i in new.theme.tokens do toks[i] = {str_get(new, tok.name), str_get(new, tok.value)}
		append(out, Theme{new.theme.hash, toks})
	}
	for i in 1 ..< max(len(old.actions), len(new.actions)) {
		a := i < len(old.actions) ? old.actions[i] : {}
		b := i < len(new.actions) ? new.actions[i] : {}
		if !action_same(old, a, new, b) do append(out, Act{u32(i), str_get(new, b.id), str_get(new, b.args_json), b.kind})
	}
	order := preorder(new)
	for i in order {
		nd := &new.nodes[i]
		parent := new.nodes[nd.parent].id
		oi, found := old_ids[nd.id]
		if !found || gone[oi] {
			append(out, Put{nd.id, parent, node_strip(nd^), node_strs(new, nd)})
			continue
		}
		od := &old.nodes[oi]
		if node_strip(od^) != node_strip(nd^) || old.nodes[od.parent].id != parent || !strs_same(node_strs(old, od), node_strs(new, nd), false) {
			append(out, Put{nd.id, parent, node_strip(nd^), node_strs(new, nd)})
		}
	}
	for i in order {
		nd := &new.nodes[i]
		oi, found := old_ids[nd.id]
		fresh := !found || gone[oi]
		same := !fresh
		if same {
			c, d := old.nodes[oi].first_child, nd.first_child
			for ; c != 0 && d != 0; c, d = old.nodes[c].next_sibling, new.nodes[d].next_sibling {
				if old.nodes[c].id != new.nodes[d].id do break
			}
			same = c == 0 && d == 0
		}
		if same || (fresh && nd.first_child == 0) do continue
		kids := make([dynamic]Node_Id, allocator)
		for c := nd.first_child; c != 0; c = new.nodes[c].next_sibling do append(&kids, new.nodes[c].id)
		append(out, Kids{nd.id, kids[:]})
	}
	for i in order {
		nd := &new.nodes[i]
		oi, found := old_ids[nd.id]
		if !found || gone[oi] do continue
		od := &old.nodes[oi]
		if node_strip(od^) == node_strip(nd^) && old.nodes[od.parent].id == new.nodes[nd.parent].id && strs_same(node_strs(old, od), node_strs(new, nd), false) && str_get(old, od.text) != str_get(new, nd.text) {
			append(out, Text{nd.id, str_get(new, nd.text)})
		}
	}
	for d in new.diags[len(old.diags):] {
		append(out, Diag{str_get(new, new.providers[d.provider].id), str_get(new, d.component), str_get(new, d.src.file), d.src.line, d.level, str_get(new, d.text)})
	}
	return true
}

// Applies ops to t, all or nothing: on a refusal t is unchanged and err says why
// (temp-allocated). See the op semantics above. Generations are tree_apply_patch's.
tree_apply :: proc(t: ^Tree, ops: []Patch_Op) -> (ok: bool, err: string) {
	if t.root == 0 && len(ops) > 0 do return false, "a patch to an empty tree"
	w := tree_clone(t)
	defer tree_destroy(&w)
	ids := make(map[Node_Id]u32, len(w.nodes), context.temp_allocator)
	for i in 1 ..< len(w.nodes) do ids[w.nodes[i].id] = u32(i)
	dead := make([dynamic]bool, len(w.nodes), context.temp_allocator)
	listed := make([dynamic]int, len(w.nodes), context.temp_allocator) // the last kids op listing each node
	lookup :: proc(ids: map[Node_Id]u32, id: Node_Id, what: string) -> (u32, string) {
		i, found := ids[id]
		if !found do return 0, fmt.tprintf("%s: no node %x", what, u64(id))
		return i, ""
	}
	for op, op_i in ops {
		// stop runaway growth before the rebuild and uiir_check bound the result
		if len(w.nodes) > 2 * MAX_NODES + 1 || len(w.strings) > 2 * MAX_STRINGS do return false, "the patch grows the tree past its limits"
		switch o in op {
		case Put:
			if o.id == 0 do return false, "put: id 0"
			for s in ([]string{o.s.key, o.s.label, o.s.desc, o.s.text, o.s.icon, o.s.file, o.s.component_id}) do if len(s) > MAX_TEXT do return false, "put: a string over MAX_TEXT"
			p: u32
			if o.parent == 0 {
				if o.id != w.nodes[w.root].id do return false, fmt.tprintf("put: node %x without a parent", u64(o.id))
			} else if o.id == w.nodes[w.root].id {
				return false, "put: the root with a parent"
			} else {
				msg: string
				if p, msg = lookup(ids, o.parent, "put's parent"); msg != "" do return false, msg
			}
			n := o.node
			n.id, n.parent = o.id, p
			node_put_strs(&w, &n, o.s)
			if i, found := ids[o.id]; found {
				n.first_child, n.next_sibling = w.nodes[i].first_child, w.nodes[i].next_sibling
				w.nodes[i] = n
			} else {
				n.first_child, n.next_sibling = 0, 0
				ids[o.id] = u32(len(w.nodes))
				append(&w.nodes, n)
				append(&dead, false)
				append(&listed, 0)
			}
		case Kids:
			if len(o.kids) > MAX_NODES do return false, "kids: over MAX_NODES"
			p, msg := lookup(ids, o.id, "kids")
			if msg != "" do return false, msg
			prev := u32(0)
			for k in o.kids {
				c: u32
				if c, msg = lookup(ids, k, "kids' child"); msg != "" do return false, msg
				if c == p do return false, "kids: a node its own child"
				if listed[c] == op_i + 1 do return false, "kids: a child twice"
				listed[c] = op_i + 1
				if prev == 0 do w.nodes[p].first_child = c
				else do w.nodes[prev].next_sibling = c
				w.nodes[c].parent = p
				prev = c
			}
			if prev == 0 do w.nodes[p].first_child = 0
			else do w.nodes[prev].next_sibling = 0
		case Text:
			if len(o.text) > MAX_TEXT do return false, "text: over MAX_TEXT"
			i, msg := lookup(ids, o.id, "text")
			if msg != "" do return false, msg
			w.nodes[i].text = str_put(&w, o.text)
		case Del:
			i, msg := lookup(ids, o.id, "del")
			if msg != "" do return false, msg
			if i == w.root do return false, "del: the root"
			stack := make([dynamic]u32, 0, 16, context.temp_allocator)
			append(&stack, i)
			for steps := 0; len(stack) > 0; steps += 1 {
				if steps > len(w.nodes) do return false, "del: a cycle"
				j := pop(&stack)
				if dead[j] do continue
				dead[j] = true
				delete_key(&ids, w.nodes[j].id)
				for c := w.nodes[j].first_child; c != 0 && w.nodes[c].parent == j && len(stack) <= len(w.nodes); c = w.nodes[c].next_sibling do append(&stack, c)
			}
		case Act:
			if o.index == 0 || o.index > MAX_ACTIONS do return false, "act: index out of range"
			if len(o.id) > MAX_TEXT || len(o.args_json) > MAX_TEXT do return false, "act: over MAX_TEXT"
			if o.id == "" && (o.args_json != "" || o.kind != 0) do return false, "act: a cleared slot with args"
			for len(w.actions) <= int(o.index) do append(&w.actions, Action{})
			w.actions[o.index] = {str_put(&w, o.id), str_put(&w, o.args_json), o.kind}
		case Theme:
			if len(o.tokens) > int(max(u16)) do return false, "theme: too many tokens"
			clear(&w.theme.tokens)
			w.theme.hash = o.hash
			for tok in o.tokens {
				if len(tok[0]) > MAX_TEXT || len(tok[1]) > MAX_TEXT do return false, "theme: over MAX_TEXT"
				append(&w.theme.tokens, Theme_Token{str_put(&w, tok[0]), str_put(&w, tok[1])})
			}
		case Diag:
			if len(o.component) > MAX_TEXT || len(o.file) > MAX_TEXT || len(o.text) > MAX_TEXT do return false, "diag: over MAX_TEXT"
			p := -1
			for q, i in w.providers do if str_get(&w, q.id) == o.provider do p = i
			if p < 0 do return false, fmt.tprintf("diag: no provider %q", o.provider)
			append(&w.diags, Diagnostic{u16(p), str_put(&w, o.component), {str_put(&w, o.file), o.line}, o.level, str_put(&w, o.text)})
		}
	}
	for len(w.actions) > 1 && w.actions[len(w.actions) - 1].id.len == 0 do pop(&w.actions)
	nt, msg := rebuild(&w, dead[:])
	if msg != "" do return false, msg
	if msg = uiir_check(&nt); msg != "" {
		tree_destroy(&nt)
		return false, msg
	}
	tree_destroy(t)
	t^ = nt
	return true, ""
}

// tree_apply for a whole ui.patch: refused (t unchanged) unless p.base is t's generation and
// p.gen is past it; then t takes p's generation and view_rev.
tree_apply_patch :: proc(t: ^Tree, p: Patch) -> (ok: bool, err: string) {
	if p.base != t.generation do return false, fmt.tprintf("patch base %d, tree generation %d", p.base, t.generation)
	if p.gen <= p.base do return false, fmt.tprintf("patch generation %d not past its base %d", p.gen, p.base)
	if p.gen > MAX_SAFE_INT || p.view_rev > MAX_SAFE_INT do return false, "a generation over MAX_SAFE_INT"
	ok, err = tree_apply(t, p.ops)
	if ok do t.generation, t.base_generation, t.view_rev = p.gen, p.base, p.view_rev
	return
}

// Equal as trees, keyed by Node_Id: same header, theme, actions, providers, diagnostics, and
// for each id the same node (fields, strings, parent, children in order), wherever it sits in
// the arrays. Else false and the first difference.
tree_equal :: proc(a, b: ^Tree) -> (bool, string) {
	if a.generation != b.generation || a.base_generation != b.base_generation || a.view_rev != b.view_rev || a.api != b.api || a.profile != b.profile {
		return false, "headers differ"
	}
	if !theme_same(a, b) do return false, "themes differ"
	if len(a.actions) != len(b.actions) do return false, "action counts differ"
	for x, i in a.actions do if !action_same(a, x, b, b.actions[i]) do return false, fmt.tprintf("action %d differs", i)
	if len(a.providers) != len(b.providers) || len(a.diags) != len(b.diags) do return false, "providers or diagnostics differ"
	for p, i in a.providers {
		q := b.providers[i]
		if str_get(a, p.id) != str_get(b, q.id) || p.trust != q.trust || p.generation != q.generation || p.hash != q.hash do return false, "providers differ"
	}
	for d, i in a.diags do if !diag_same(a, d, b, b.diags[i]) do return false, fmt.tprintf("diagnostic %d differs", i)
	if len(a.nodes) != len(b.nodes) do return false, fmt.tprintf("node counts %d and %d", len(a.nodes), len(b.nodes))
	if a.nodes[a.root].id != b.nodes[b.root].id do return false, "roots differ"
	ids := make(map[Node_Id]u32, len(b.nodes), context.temp_allocator)
	for i in 1 ..< len(b.nodes) do ids[b.nodes[i].id] = u32(i)
	for i in 1 ..< len(a.nodes) {
		x := &a.nodes[i]
		j, found := ids[x.id]
		if !found do return false, fmt.tprintf("node %x only in one tree", u64(x.id))
		y := &b.nodes[j]
		if node_strip(x^) != node_strip(y^) || !strs_same(node_strs(a, x), node_strs(b, y), true) do return false, fmt.tprintf("node %x differs", u64(x.id))
		if a.nodes[x.parent].id != b.nodes[y.parent].id do return false, fmt.tprintf("node %x: parents differ", u64(x.id))
		c, d := x.first_child, y.first_child
		for steps := 0; c != 0 && d != 0 && steps < len(a.nodes); steps += 1 {
			if a.nodes[c].id != b.nodes[d].id do break
			c, d = a.nodes[c].next_sibling, b.nodes[d].next_sibling
		}
		if c != 0 || d != 0 do return false, fmt.tprintf("node %x: children differ", u64(x.id))
	}
	return true, ""
}

// Node indices in pre-order from the root (children in order); temp-allocated. For a valid tree.
@(private)
preorder :: proc(t: ^Tree) -> []u32 {
	out := make([dynamic]u32, 0, len(t.nodes), context.temp_allocator)
	if t.root == 0 do return out[:]
	stack := make([dynamic]u32, 0, 64, context.temp_allocator)
	kids := make([dynamic]u32, 0, 16, context.temp_allocator)
	append(&stack, t.root)
	for len(stack) > 0 && len(out) < len(t.nodes) {
		i := pop(&stack)
		append(&out, i)
		clear(&kids)
		for c := t.nodes[i].first_child; c != 0 && len(kids) < len(t.nodes); c = t.nodes[c].next_sibling do append(&kids, c)
		slice.reverse(kids[:])
		append(&stack, ..kids[:])
	}
	return out[:]
}

// w rebuilt from its root in pre-order without the dead nodes (dropped from the chains), with
// fresh strings: a new tree (the caller's), or why not. Each live node must be reached once,
// from the node it names as its parent.
@(private)
rebuild :: proc(w: ^Tree, dead: []bool) -> (nt: Tree, err: string) {
	tree_init(&nt, w.nodes.allocator)
	nt.generation, nt.base_generation, nt.view_rev, nt.api, nt.profile = w.generation, w.base_generation, w.view_rev, w.api, w.profile
	nt.theme.hash = w.theme.hash
	for tok in w.theme.tokens do append(&nt.theme.tokens, Theme_Token{str_put(&nt, str_get(w, tok.name)), str_put(&nt, str_get(w, tok.value))})
	for a in w.actions[1:] do append(&nt.actions, Action{str_put(&nt, str_get(w, a.id)), str_put(&nt, str_get(w, a.args_json)), a.kind})
	for p in w.providers do append(&nt.providers, Provider{str_put(&nt, str_get(w, p.id)), p.trust, p.generation, p.hash})
	for d in w.diags {
		append(&nt.diags, Diagnostic{d.provider, str_put(&nt, str_get(w, d.component)), {str_put(&nt, str_get(w, d.src.file)), d.src.line}, d.level, str_put(&nt, str_get(w, d.text))})
	}
	live := 0
	for i in 1 ..< len(w.nodes) do if !dead[i] do live += 1
	if live == 0 do return
	Item :: struct {
		old, parent: u32, // parent: in nt
	}
	seen := make([]bool, len(w.nodes), context.temp_allocator)
	last := make([dynamic]u32, 1, len(w.nodes), context.temp_allocator) // last child per nt node
	stack := make([dynamic]Item, 0, 64, context.temp_allocator)
	kids := make([dynamic]u32, 0, 16, context.temp_allocator)
	append(&stack, Item{w.root, 0})
	steps := 0
	for len(stack) > 0 {
		it := pop(&stack)
		if seen[it.old] {
			tree_destroy(&nt)
			return {}, fmt.tprintf("a cycle: node %x is reached twice", u64(w.nodes[it.old].id))
		}
		seen[it.old] = true
		n := w.nodes[it.old]
		i := u32(len(nt.nodes))
		n.parent, n.first_child, n.next_sibling = it.parent, 0, 0
		node_put_strs(&nt, &n, node_strs(w, &w.nodes[it.old]))
		append(&nt.nodes, n)
		append(&last, 0)
		if it.parent == 0 do nt.root = i
		else if last[it.parent] == 0 do nt.nodes[it.parent].first_child = i
		else do nt.nodes[last[it.parent]].next_sibling = i
		if it.parent != 0 do last[it.parent] = i
		clear(&kids)
		for c := w.nodes[it.old].first_child; c != 0; c = w.nodes[c].next_sibling {
			steps += 1
			if steps > 4 * len(w.nodes) {
				tree_destroy(&nt)
				return {}, "a cycle in a child chain"
			}
			if dead[c] do continue
			if w.nodes[c].parent != it.old {
				tree_destroy(&nt)
				return {}, fmt.tprintf("node %x: its parent is not the node listing it", u64(w.nodes[c].id))
			}
			append(&kids, c)
		}
		#reverse for c in kids do append(&stack, Item{c, i})
	}
	if len(nt.nodes) - 1 != live {
		for i in 1 ..< len(w.nodes) do if !dead[i] && !seen[i] {
			tree_destroy(&nt)
			return {}, fmt.tprintf("node %x: an orphan (not reachable from the root)", u64(w.nodes[i].id))
		}
	}
	return
}

@(private)
strs_same :: proc(a, b: Node_Strs, with_text: bool) -> bool {
	return a.key == b.key && a.label == b.label && a.desc == b.desc && a.icon == b.icon && a.file == b.file && a.component_id == b.component_id && (!with_text || a.text == b.text)
}
@(private)
action_same :: proc(ta: ^Tree, a: Action, tb: ^Tree, b: Action) -> bool {
	return str_get(ta, a.id) == str_get(tb, b.id) && str_get(ta, a.args_json) == str_get(tb, b.args_json) && a.kind == b.kind
}
@(private)
diag_same :: proc(ta: ^Tree, a: Diagnostic, tb: ^Tree, b: Diagnostic) -> bool {
	return(
		a.provider == b.provider &&
		a.level == b.level &&
		a.src.line == b.src.line &&
		str_get(ta, a.component) == str_get(tb, b.component) &&
		str_get(ta, a.src.file) == str_get(tb, b.src.file) &&
		str_get(ta, a.text) == str_get(tb, b.text) \
	)
}
@(private)
theme_same :: proc(a, b: ^Tree) -> bool {
	if a.theme.hash != b.theme.hash || len(a.theme.tokens) != len(b.theme.tokens) do return false
	for x, i in a.theme.tokens {
		y := b.theme.tokens[i]
		if str_get(a, x.name) != str_get(b, y.name) || str_get(a, x.value) != str_get(b, y.value) do return false
	}
	return true
}
