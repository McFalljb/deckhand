package uiir

import "core:fmt"
import "core:unicode/utf8"

// "" when t is a well-formed tree, else what is wrong (temp-allocated). Checks: the sentinels,
// the limits (nodes, depth, strings, actions, nodes per component), every Str in bounds, at most
// MAX_TEXT and UTF-8, unique nonzero Node_Ids, kinds and enums in range, tokens in the theme
// (sorted, unique names), events naming actions, no trailing cleared action (tree_apply drops
// them), parent/child links agreeing with no cycle and
// no node unreachable from the root, one interactive surface per view, Native only from a
// Bundled provider. O(nodes + strings). Run at commit in tests and simulations (AGENTS.md rule 1).
uiir_check :: proc(t: ^Tree) -> string {
	if t.api != API_REVISION do return fmt.tprintf("api %d, not %d", t.api, API_REVISION)
	if int(t.profile) >= len(PROFILE_NAMES) do return "an unknown profile"
	if t.generation > MAX_SAFE_INT || t.base_generation > MAX_SAFE_INT || t.view_rev > MAX_SAFE_INT {
		return "a generation or revision over MAX_SAFE_INT"
	}
	if len(t.nodes) < 1 || t.nodes[0] != {} do return "node 0 is not the zero sentinel"
	if len(t.actions) < 1 || t.actions[0] != {} do return "action 0 is not the zero sentinel"
	if len(t.nodes) - 1 > MAX_NODES do return "nodes over MAX_NODES"
	if len(t.actions) - 1 > MAX_ACTIONS do return "actions over MAX_ACTIONS"
	if len(t.strings) > MAX_STRINGS do return "strings over MAX_STRINGS"
	if len(t.providers) > int(max(u16)) || len(t.theme.tokens) > int(max(u16)) do return "too many providers or tokens"

	for p, i in t.providers {
		if !str_ok(t, p.id) || p.id.len == 0 do return fmt.tprintf("provider %d: a bad id", i)
		if p.trust > max(Trust) do return fmt.tprintf("provider %d: an unknown trust", i)
		if p.generation > MAX_SAFE_INT do return fmt.tprintf("provider %d: a generation over MAX_SAFE_INT", i)
		for q in t.providers[:i] do if str_get(t, q.id) == str_get(t, p.id) do return fmt.tprintf("provider %q twice", str_get(t, p.id))
	}
	for tok, i in t.theme.tokens {
		if !str_ok(t, tok.name) || !str_ok(t, tok.value) || tok.name.len == 0 do return fmt.tprintf("token %d: a bad string", i + 1)
		if i > 0 && str_get(t, t.theme.tokens[i - 1].name) >= str_get(t, tok.name) do return "theme tokens not sorted by name (or a name twice)"
	}
	for a, i in t.actions {
		if !str_ok(t, a.id) || !str_ok(t, a.args_json) do return fmt.tprintf("action %d: a bad string", i)
		if a.id.len == 0 && (a.args_json.len != 0 || a.kind != 0) do return fmt.tprintf("action %d: cleared but not empty", i)
	}
	if len(t.actions) > 1 && t.actions[len(t.actions) - 1].id.len == 0 do return "a trailing cleared action"
	for d, i in t.diags {
		if int(d.provider) >= len(t.providers) do return fmt.tprintf("diagnostic %d: an unknown provider", i)
		if !str_ok(t, d.component) || !str_ok(t, d.src.file) || !str_ok(t, d.text) do return fmt.tprintf("diagnostic %d: a bad string", i)
	}

	n := u32(len(t.nodes))
	if (t.root == 0) != (n == 1) || t.root >= n do return "the root is missing or out of range"
	if t.root != 0 && t.nodes[t.root].parent != 0 do return "the root has a parent"
	if t.root != 0 && t.nodes[t.root].next_sibling != 0 do return "the root has a sibling"
	ids := make(map[Node_Id]u32, int(n), context.temp_allocator)
	views := make(map[[2]u64]u32, 16, context.temp_allocator)
	per_component := make(map[u32]int, 16, context.temp_allocator)
	for i in 1 ..< n {
		nd := &t.nodes[i]
		if nd.id == 0 do return fmt.tprintf("node %d: id 0", i)
		if j, dup := ids[nd.id]; dup do return fmt.tprintf("node id %x at %d and %d", u64(nd.id), j, i)
		ids[nd.id] = i
		if nd.parent >= n || nd.first_child >= n || nd.next_sibling >= n do return fmt.tprintf("node %x: a link out of range", u64(nd.id))
		for s in ([]Str{nd.key, nd.text, nd.icon, nd.sem.label, nd.sem.desc, nd.src.file, nd.component_id}) {
			if !str_ok(t, s) do return fmt.tprintf("node %x: a string out of bounds, over MAX_TEXT or not UTF-8", u64(nd.id))
		}
		if msg := node_fields_check(t, nd); msg != "" do return fmt.tprintf("node %x: %s", u64(nd.id), msg)
		if nd.kind == .Surface && .Mirror not_in nd.flags {
			v := [2]u64{u64(nd.surface.view_kind), nd.surface.view}
			if j, dup := views[v]; dup do return fmt.tprintf("nodes %x and %x: two interactive surfaces for view %d", u64(t.nodes[j].id), u64(nd.id), nd.surface.view)
			views[v] = i
		}
		if nd.component != 0 {
			k := u32(nd.provider) << 16 | u32(nd.component)
			per_component[k] += 1
			if per_component[k] > MAX_NODES_PER_COMPONENT do return "nodes over MAX_NODES_PER_COMPONENT"
		}
	}

	// The structure: walk from the root along the child chains. A node seen twice is a cycle
	// (or a node shared by two chains); each child names its chain's owner as its parent; all
	// nodes are reached.
	if n == 1 do return ""
	seen := make([]bool, n, context.temp_allocator)
	Item :: struct {
		i, depth: u32,
	}
	stack := make([dynamic]Item, 0, 64, context.temp_allocator)
	append(&stack, Item{t.root, 1})
	seen[t.root] = true
	reached := u32(1)
	for len(stack) > 0 {
		it := pop(&stack)
		if it.depth > MAX_DEPTH do return fmt.tprintf("node %x: deeper than MAX_DEPTH", u64(t.nodes[it.i].id))
		for c := t.nodes[it.i].first_child; c != 0; c = t.nodes[c].next_sibling {
			if seen[c] do return fmt.tprintf("a cycle: node %x is reached twice", u64(t.nodes[c].id))
			if t.nodes[c].parent != it.i do return fmt.tprintf("node %x: its parent is not the node listing it", u64(t.nodes[c].id))
			seen[c] = true
			reached += 1
			append(&stack, Item{c, it.depth + 1})
		}
	}
	if reached != n - 1 {
		for i in 1 ..< n do if !seen[i] do return fmt.tprintf("node %x: an orphan (not reachable from the root)", u64(t.nodes[i].id))
	}
	return ""
}

@(private)
str_ok :: proc(t: ^Tree, s: Str) -> bool {
	if u64(s.off) + u64(s.len) > u64(len(t.strings)) || s.len > MAX_TEXT do return false
	return utf8.valid_string(string(t.strings[s.off:][:s.len]))
}
