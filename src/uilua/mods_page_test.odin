package uilua

// The Mods page (ui/deckhand/components/mods.lua, mod_detail.lua; docs/GUIDE.md "The Mods page"),
// through the bundled VM: each card's status words against a table, swept over status × hold ×
// paused × the master switch; the Bridge's dot counts exactly the cards "Needs you" shows; the
// filters partition the cards and the order ignores the input's; and every button sends its core
// command, with the Mac-only ones off in a browser (Settings' rules).

import "core:fmt"
import "core:slice"
import "core:strings"
import "core:testing"
import "../uiir"

@(private = "file")
MP_STATUSES := [?]string{"loaded", "disabled", "pending_approval", "disabled_blame", "out_of_band", "error"}
@(private = "file")
MP_HOLDS := [?]string{"none", "disabled", "blamed"}

// The words a card's status says (the plan's table, docs/plans/mods-and-services.md §3.2).
@(private = "file")
mp_ref_word :: proc(status, hold: string, paused: bool) -> string {
	if paused && (status == "loaded" || status == "disabled" && hold == "none") do return "Paused"
	switch status {
	case "loaded":           return "On"
	case "disabled":         return "Off"
	case "pending_approval": return "Needs approval"
	case "disabled_blame":   return "Quarantined"
	case "out_of_band":      return "Changed outside Deckhand"
	}
	return "Error"
}

@(private = "file")
mp_needs :: proc(status: string) -> bool {
	return status == "pending_approval" || status == "out_of_band" || status == "disabled_blame" || status == "error"
}

@(private = "file")
Mp_Mod :: struct {
	id, status, hold, open, label: string,
	caps, asks:                   string, // JSON arrays' insides
}

@(private = "file")
mp_atlas :: proc(mods: []Mp_Mod, enabled := true, paused := false) -> string {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"mods":{{"enabled":%v,"paused":%v,"dial":"balanced","error":"","items":[`, enabled, paused)
	for m, i in mods {
		if i > 0 do strings.write_byte(&b, ',')
		fmt.sbprintf(&b, `{{"id":"%s","name":"Mod %s","version":"1.0","description":"What %s does.","created_by":"user","status":"%s","hold":"%s","hash":"hash-%s",`,
			m.id, m.id, m.id, m.status, m.hold != "" ? m.hold : "none", m.id)
		fmt.sbprintf(&b, `"caps":[%s],"pending_caps":[%s],"errors":0,"last_error":"","archived":false,"icon":"clock","open":"%s","open_label":"%s","claim":"","use_count":2,"last_used":"2h ago","actions":[]}}`,
			m.caps, m.asks, m.open != "" ? m.open : "details", m.label != "" ? m.label : "Opens its details")
	}
	strings.write_string(&b, "]}}")
	return strings.to_string(b)
}

// node index under root (any depth) with this key (0: none)
@(private = "file")
mp_under :: proc(tr: ^uiir.Tree, root: u32, key: string) -> u32 {
	for n, i in tr.nodes {
		if i == 0 || uiir.str_get(tr, n.key) != key do continue
		for p := n.parent; p != 0; p = tr.nodes[p].parent do if p == root do return u32(i)
	}
	return 0
}

// Fires the node keyed `key` under the node keyed `under` (any depth), as waveb_fire does.
@(private = "file")
mp_fire :: proc(t: ^testing.T, h: ^Host, p: u8, under, key: string, event := "press", want: ..string) {
	tr := &h.profiles[p].tree
	root := waveb_find(tr, under)
	i := root != 0 ? mp_under(tr, root, key) : 0
	if !testing.expectf(t, i != 0, "missing %s under %s", key, under) do return
	host_effects_clear(h)
	ok, why := host_event(h, p, tr.nodes[i].id, event, "", tr.generation)
	testing.expectf(t, ok, "%s/%s: %s", under, key, why)
	host_update(h)
	testing.expect_value(t, uiir.uiir_check(tr), "")
	if len(want) == 0 do return
	for e in h.effects {
		matches := true
		for part in want do if !strings.contains(e.json, part) do matches = false
		if matches do return
	}
	testing.expectf(t, false, "%s/%s: expected %v, got %v", under, key, want, h.effects[:])
}

// Whether the node keyed `key` under `under` is there and disabled.
@(private = "file")
mp_disabled :: proc(tr: ^uiir.Tree, under, key: string) -> bool {
	root := waveb_find(tr, under)
	i := root != 0 ? mp_under(tr, root, key) : 0
	return i != 0 && .Disabled in tr.nodes[i].flags
}

// The cards on screen, in order.
@(private = "file")
mp_cards :: proc(tr: ^uiir.Tree) -> [dynamic]string {
	out := make([dynamic]string, context.temp_allocator)
	for n in tr.nodes do if k := uiir.str_get(tr, n.key); strings.has_prefix(k, "mod:") && n.kind == .Column do append(&out, k[len("mod:"):])
	return out
}

@(private = "file")
mp_host :: proc(h: ^Host, pkg: ^Package, platform, atlas: string, detail := "") -> bool {
	host_init(h)
	delete(h.platform)
	h.platform = strings.clone(platform)
	h.view_rev = 1
	assert(host_set_view(h, "status", `{"left_tab":"mods","allowed":{"mod_check":true},"host_name":"Studio"}`))
	nav := detail == "" ? `{"left_tab":"mods"}` : fmt.tprintf(`{{"left_tab":"mods","page_detail":{{"page":"mods","id":"%s"}}}}`, detail)
	assert(host_set_view(h, "navigation", nav))
	assert(host_set_view(h, "atlas", atlas))
	return host_reload(h, pkg)
}

@(test)
mods_page_status_words_and_needs_you :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	mods := make([dynamic]Mp_Mod, context.temp_allocator)
	for s, i in MP_STATUSES do for hd, j in MP_HOLDS do append(&mods, Mp_Mod{id = fmt.tprintf("s%dh%d", i, j), status = s, hold = hd, caps = `"display"`})
	words := make(map[string]int, 8, context.temp_allocator) // sometimes: every word is reached
	for paused in ([]bool{false, true}) do for enabled in ([]bool{true, false}) {
		h: Host
		ok := mp_host(&h, &pkg, "macos", mp_atlas(mods[:], enabled, paused))
		defer host_destroy(&h)
		if !testing.expectf(t, ok, "reload: %v", h.diags[:]) do return
		host_activate(&h, PROFILE_DESKTOP)
		tr := &h.profiles[PROFILE_DESKTOP].tree
		need := 0
		for m in mods {
			card := waveb_find(tr, fmt.tprintf("mod:%s", m.id))
			if !testing.expectf(t, card != 0, "card %s", m.id) do continue
			word := uiir.str_get(tr, tr.nodes[mp_under(tr, card, "status")].text)
			want := mp_ref_word(m.status, m.hold, paused)
			testing.expectf(t, word == want, "%s/%s paused %v on %v: %q, want %q", m.status, m.hold, paused, enabled, word, want)
			words[strings.clone(word, context.temp_allocator)] += 1
			if mp_needs(m.status) do need += 1
		}
		// the Bridge's Mods: a dot saying how many need you, and the cards "Needs you" shows
		dot := mp_under(tr, waveb_find(tr, "mods"), "attention")
		testing.expectf(t, dot != 0 && uiir.str_get(tr, tr.nodes[dot].sem.label) == fmt.tprintf("%d mods need you", need), "the dot counts %d", need)
		all := len(mp_cards(tr))
		testing.expect_value(t, all, len(mods)) // All is the identity
		counts: [3]int
		for f, i in ([]string{"needs", "on", "off"}) {
			waveb_fire(t, &h, PROFILE_DESKTOP, fmt.tprintf("show:%s", f))
			counts[i] = len(mp_cards(tr))
			for id in mp_cards(tr) {
				for m in mods do if m.id == id && f == "needs" do testing.expectf(t, mp_needs(m.status), "%s under Needs you", id)
				for m in mods do if m.id == id && f != "needs" do testing.expectf(t, !mp_needs(m.status), "%s under %s", id, f)
			}
		}
		testing.expectf(t, counts[0] == need, "Needs you shows %d cards, the dot says %d", counts[0], need)
		testing.expectf(t, counts[0] + counts[1] + counts[2] == all, "Needs you, On and Off split the %d cards: %v", all, counts)
		waveb_fire(t, &h, PROFILE_DESKTOP, "show:all")
		testing.expect_value(t, len(mp_cards(tr)), all)
	}
	for w in ([]string{"On", "Off", "Paused", "Needs approval", "Quarantined", "Changed outside Deckhand", "Error"}) do testing.expectf(t, words[w] > 0, "the sweep reached %q", w)
}

// The order depends on the mods, never on the list's order: needs you, then on, then off, by name.
@(test)
mods_page_order_ignores_input_order :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	mods := []Mp_Mod{{id = "zeta", status = "loaded"}, {id = "alpha", status = "disabled", hold = "disabled"}, {id = "mid", status = "error"},
		{id = "beta", status = "loaded"}, {id = "omega", status = "pending_approval"}, {id = "gamma", status = "disabled", hold = "disabled"}}
	orders := make([dynamic]string, context.temp_allocator)
	perm := slice.clone(mods, context.temp_allocator)
	for round in 0 ..< 4 {
		if round > 0 do slice.reverse(perm) // and a rotation: other orders of the same mods
		if round == 2 do slice.rotate_left(perm, 2)
		h: Host
		ok := mp_host(&h, &pkg, "macos", mp_atlas(perm))
		defer host_destroy(&h)
		if !testing.expectf(t, ok, "reload: %v", h.diags[:]) do return
		host_activate(&h, PROFILE_DESKTOP)
		append(&orders, strings.join(mp_cards(&h.profiles[PROFILE_DESKTOP].tree)[:], ",", context.temp_allocator))
	}
	testing.expect_value(t, orders[0], "mid,omega,beta,zeta,alpha,gamma")
	for o in orders do testing.expect_value(t, o, orders[0])
}

// Every button is its core command; Enable, Approve and Reload are this Mac's (off in a browser),
// Disable and Revert anyone's; a page or a service a card opens opens at the Mac only, so in a
// browser the card opens its details.
@(test)
mods_page_commands_and_web_authority :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	mods := []Mp_Mod{
		{id = "on", status = "loaded", caps = `"display","exec"`, open = "url:http://127.0.0.1:8787/", label = "Opens 127.0.0.1:8787 in a browser tab"},
		{id = "held", status = "disabled", hold = "disabled", caps = `"display"`},
		{id = "asks", status = "pending_approval", asks = `"display","network"`},
	}
	for platform in ([]string{"macos", "web"}) do for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		mac := platform == "macos"
		h: Host
		ok := mp_host(&h, &pkg, platform, mp_atlas(mods))
		defer host_destroy(&h)
		if !testing.expectf(t, ok, "reload: %v", h.diags[:]) do return
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		// a click: the mod's own target at the Mac; its details in a browser
		if mac do mp_fire(t, &h, p, "mod:on", "open", "press", `"action":"mod_open"`, `"mod_id":"on"`)
		else do mp_fire(t, &h, p, "mod:on", "open", "press", `"action":"set_page_detail"`, `"id":"on"`)
		mp_fire(t, &h, p, "mod:held", "open", "press", `"action":"mod_open"`, `"mod_id":"held"`)
		testing.expect(t, mp_under(tr, waveb_find(tr, "mod:on"), "warning") != 0, "exec says it can run any command")
		// the switch: off anywhere; on at the Mac only; a pending version is reviewed, never approved
		mp_fire(t, &h, p, "mod:on", "toggle", "toggle", `"action":"mod_disable"`, `"id":"on"`)
		testing.expectf(t, mp_disabled(tr, "mod:held", "toggle") == !mac, "%s: Enable at the Mac only", platform)
		if mac do mp_fire(t, &h, p, "mod:held", "toggle", "toggle", `"action":"mod_approve"`, `"id":"held"`, `"hash":"hash-held"`)
		testing.expect_value(t, mp_under(tr, waveb_find(tr, "mod:asks"), "toggle"), 0)
		mp_fire(t, &h, p, "mod:asks", "review", "press", `"action":"set_page_detail"`, `"page":"mods"`, `"id":"asks"`)
		// the ⋯ menu
		mp_fire(t, &h, p, "mod:on", "more")
		if mac do mp_fire(t, &h, p, "mod_menu", "reload", "press", `"action":"mod_reload"`, `"id":"on"`)
		else do testing.expect(t, mp_disabled(tr, "mod_menu", "reload"), "Reload at the Mac only")
		if mac do mp_fire(t, &h, p, "mod:on", "more") // Reload closed it
		mp_fire(t, &h, p, "mod_menu", "revert", "press", `"action":"mod_revert"`, `"id":"on"`)
		// the header
		mp_fire(t, &h, p, "page_header", "check", "press", `"action":"mod_check"`)
		testing.expectf(t, mp_disabled(tr, "page_header", "reload_all") == !mac, "%s: Reload all at the Mac only", platform)
		mp_fire(t, &h, p, "page_header", "settings", "press", `"action":"set_focus"`, `"widget":"settings_mods"`)
		if p == PROFILE_COMPACT do mp_fire(t, &h, p, "page_header", "back", "press", `"action":"set_left_tab"`, `"tab":"sessions"`)
	}
	// the details of a pending mod, in a drawer (desktop) or in the cards' place (phone)
	for platform in ([]string{"macos", "web"}) do for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		mac := platform == "macos"
		h: Host
		ok := mp_host(&h, &pkg, platform, mp_atlas(mods), detail = "asks")
		defer host_destroy(&h)
		if !testing.expectf(t, ok, "reload: %v", h.diags[:]) do return
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		testing.expect(t, waveb_find(tr, "deckhand.mod_detail") != 0, "the details show")
		testing.expectf(t, (waveb_find(tr, "cards") == 0) == (p == PROFILE_COMPACT), "a phone shows the details in the cards' place")
		testing.expect(t, strings.contains(uiir.str_get(tr, tr.nodes[mp_under(tr, waveb_find(tr, "deckhand.mod_detail"), "requests")].text), "network"), "what it asks for")
		testing.expectf(t, mp_disabled(tr, "deckhand.mod_detail", "approve") == !mac && mp_under(tr, waveb_find(tr, "deckhand.mod_detail"), "approve") != 0, "%s: Approve at the Mac only", platform)
		if mac do mp_fire(t, &h, p, "deckhand.mod_detail", "approve", "press", `"action":"mod_approve"`, `"id":"asks"`, `"hash":"hash-asks"`)
		mp_fire(t, &h, p, "deckhand.mod_detail", "disable", "press", `"action":"mod_disable"`, `"id":"asks"`)
		mp_fire(t, &h, p, "deckhand.mod_detail", "close", "press", `"action":"set_page_detail"`, `"id":""`)
	}
}

// Paused, off, empty and failed lists: each says so, with its way out.
@(test)
mods_page_states :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	for platform in ([]string{"macos", "web"}) {
		mac := platform == "macos"
		h: Host
		ok := mp_host(&h, &pkg, platform, mp_atlas([]Mp_Mod{{id = "x", status = "disabled"}}, enabled = false, paused = true))
		defer host_destroy(&h)
		if !testing.expectf(t, ok, "reload: %v", h.diags[:]) do return
		host_activate(&h, PROFILE_DESKTOP)
		tr := &h.profiles[PROFILE_DESKTOP].tree
		testing.expectf(t, waveb_find(tr, "paused/resume") != 0 && mp_disabled(tr, "paused", "resume") == !mac, "%s: Resume at the Mac only", platform)
		if mac do mp_fire(t, &h, PROFILE_DESKTOP, "paused", "resume", "press", `"action":"set_mods_paused"`, `"paused":false`)
		mp_fire(t, &h, PROFILE_DESKTOP, "off", "turn_on", "press", `"action":"set_focus"`, `"widget":"settings_mods"`)
		h.view_rev += 1
		assert(host_set_view(&h, "atlas", `{"mods":{"enabled":true,"paused":false,"items":[],"error":""}}`))
		host_update(&h)
		testing.expect(t, waveb_find(tr, "empty") != 0 && waveb_find(tr, "paused") == 0, "empty")
		mp_fire(t, &h, PROFILE_DESKTOP, "empty", "ask_atlas", "press", `"action":"set_focus"`, `"widget":"atlas:chat"`)
		h.view_rev += 1
		assert(host_set_view(&h, "atlas", `{"mods":{"enabled":true,"paused":false,"items":[],"error":"mod-state.json is unreadable"}}`))
		host_update(&h)
		mp_fire(t, &h, PROFILE_DESKTOP, "failed", "retry", "press", `"action":"mod_check"`)
		h.view_rev += 1
		assert(host_set_view(&h, "atlas", `{"pending":0}`))
		host_update(&h)
		testing.expect(t, waveb_find(tr, "loading") != 0, "loading until the list comes")
	}
}
