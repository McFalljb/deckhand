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
mp_ref_word :: proc(status, hold: string, paused: bool, enabled := true) -> string {
	if paused && enabled && (status == "loaded" || status == "disabled" && hold == "none") do return "Paused"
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

// A mod as mod_list says it: its approved version's hash is "appr-<id>" (none: unapproved), and
// while a version waits the list's hash is that one's, "cand-<id>" (mod_host.odin apply_mod_list).
@(private = "file")
Mp_Mod :: struct {
	id, status, hold, open, label: string,
	caps, asks:                   string, // JSON arrays' insides
	waiting, unapproved, previous: bool,
	error:                        string,
}

@(private = "file")
mp_atlas :: proc(mods: []Mp_Mod, enabled := true, paused := false) -> string {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"mods":{{"enabled":%v,"paused":%v,"dial":"balanced","error":"","loading":false,"items":[`, enabled, paused)
	for m, i in mods {
		if i > 0 do strings.write_byte(&b, ',')
		approved := m.unapproved ? "" : fmt.tprintf("appr-%s", m.id)
		hash := m.waiting ? fmt.tprintf("cand-%s", m.id) : approved
		fmt.sbprintf(&b, `{{"id":"%s","name":"Mod %s","version":"1.0","description":"What %s does.","created_by":"user","status":"%s","hold":"%s","hash":"%s","approved_hash":"%s","has_previous":%v,`,
			m.id, m.id, m.id, m.status, m.hold != "" ? m.hold : "none", hash, approved, m.previous)
		fmt.sbprintf(&b, `"caps":[%s],"pending_caps":[%s],"errors":0,"last_error":"%s","archived":false,"icon":"clock","open":"%s","open_label":"%s","claim":"","use_count":2,"last_used":"2h ago","actions":[]}}`,
			m.caps, m.asks, m.error, m.open != "" ? m.open : "details", m.label != "" ? m.label : "Opens its details")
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
			want := mp_ref_word(m.status, m.hold, paused, enabled)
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

// The order depends on the mods, never on the list's order: needs you, then by name; a card never
// moves when its own switch flips (on and off share a place).
@(test)
mods_page_order_ignores_input_order :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	mods := []Mp_Mod{{id = "zeta", status = "loaded"}, {id = "alpha", status = "disabled", hold = "disabled"}, {id = "mid", status = "error"},
		{id = "beta", status = "loaded"}, {id = "omega", status = "pending_approval", waiting = true}, {id = "gamma", status = "disabled", hold = "disabled"}}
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
	testing.expect_value(t, orders[0], "mid,omega,alpha,beta,gamma,zeta")
	for o in orders do testing.expect_value(t, o, orders[0])
	// each switch flipped (on to held off, held off to on): the same order
	flipped := slice.clone(mods, context.temp_allocator)
	for &m in flipped {
		if m.status == "loaded" do m.status, m.hold = "disabled", "disabled"
		else if m.hold == "disabled" do m.status, m.hold = "loaded", "none"
	}
	h: Host
	ok := mp_host(&h, &pkg, "macos", mp_atlas(flipped))
	defer host_destroy(&h)
	if !testing.expectf(t, ok, "reload: %v", h.diags[:]) do return
	host_activate(&h, PROFILE_DESKTOP)
	testing.expect_value(t, strings.join(mp_cards(&h.profiles[PROFILE_DESKTOP].tree)[:], ",", context.temp_allocator), orders[0])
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
		{id = "held", status = "disabled", hold = "disabled", caps = `"display"`, previous = true},
		{id = "asks", status = "pending_approval", asks = `"display","network"`, waiting = true},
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
		if mac do mp_fire(t, &h, p, "mod:held", "toggle", "toggle", `"action":"mod_approve"`, `"id":"held"`, `"hash":"appr-held"`)
		testing.expect_value(t, mp_under(tr, mp_under(tr, waveb_find(tr, "mod:held"), "toggle"), "tip"), 0) // the page says "at your Mac" already
		testing.expect_value(t, mp_under(tr, waveb_find(tr, "mod:asks"), "toggle"), 0)
		mp_fire(t, &h, p, "mod:asks", "review", "press", `"action":"set_page_detail"`, `"page":"mods"`, `"id":"asks"`)
		// the ⋯ menu
		mp_fire(t, &h, p, "mod:on", "more")
		if mac do mp_fire(t, &h, p, "mod_menu", "reload", "press", `"action":"mod_reload"`, `"id":"on"`)
		else do testing.expect(t, mp_disabled(tr, "mod_menu", "reload"), "Reload at the Mac only")
		if mac do mp_fire(t, &h, p, "mod:on", "more") // Reload closed it
		testing.expect(t, mp_disabled(tr, "mod_menu", "revert"), "no earlier version: Revert is off")
		mp_fire(t, &h, p, "mod:on", "more") // closed
		mp_fire(t, &h, p, "mod:held", "more")
		mp_fire(t, &h, p, "mod_menu", "revert", "press", `"action":"mod_revert"`, `"id":"held"`)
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
		if mac do mp_fire(t, &h, p, "deckhand.mod_detail", "approve", "press", `"action":"mod_approve"`, `"id":"asks"`, `"hash":"cand-asks"`)
		testing.expect(t, mp_under(tr, mp_under(tr, waveb_find(tr, "deckhand.mod_detail"), "asks"), "approve") != 0, "Approve is the review: under what it asks for")
		testing.expect(t, mp_disabled(tr, "deckhand.mod_detail", "revert"), "no earlier version: Revert is off")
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
		// a window whose core has not answered yet: the atlas view as ui_view.odin writes it then
		// (ui_view_atlas_mods_loading_until_the_core_answers): loading, no alert, no count
		h.view_rev += 1
		assert(host_set_view(&h, "atlas", `{"pending":0,"mods":{"enabled":true,"paused":false,"dial":"balanced","error":"","loading":true,"items":[]}}`))
		host_update(&h)
		testing.expect(t, waveb_find(tr, "loading") != 0 && waveb_find(tr, "failed") == 0 && waveb_find(tr, "retry") == 0 && waveb_find(tr, "empty") == 0, "loading until the list comes")
		nav := waveb_find(tr, "mods")
		testing.expect(t, nav != 0 && mp_under(tr, nav, "count") == 0 && mp_under(tr, nav, "attention") == 0, "the Bridge says no count while loading")
		testing.expect(t, !strings.contains(uiir.str_get(tr, tr.nodes[waveb_find(tr, "summary")].text), "0"), "no 0 installed while loading")
		h.view_rev += 1
		assert(host_set_view(&h, "atlas", `{"pending":0,"mods":{"enabled":true,"paused":false,"dial":"balanced","error":"the core could not read mod-state.json","loading":false,"items":[]}}`))
		host_update(&h)
		testing.expect(t, strings.contains(uiir.str_get(tr, tr.nodes[waveb_find(tr, "failed/message")].text), "the core could not read mod-state.json"), "the first answer's own error")
	}
}

// A mod's record, as mod_host.odin keeps it, and the status mod_status gives it (the reference).
@(private = "file")
Mp_Rec :: struct {
	hold:                                     string,
	approved, candidate, enabled, drift: bool,
}

@(private = "file")
mp_ref_status :: proc(r: Mp_Rec, active: bool) -> string {
	if r.hold == "blamed" do return "disabled_blame"
	if r.hold == "disabled" do return "disabled"
	if !r.approved && r.candidate do return "pending_approval"
	if !r.approved do return "error"
	if !r.enabled || !active do return "disabled"
	if r.candidate do return "pending_approval"
	if r.drift do return "out_of_band"
	return "loaded"
}

// Every record (hold × approved × a version waiting × mod.toml's enabled × drift) under every
// master switch, pause and platform: the card's control and the details' buttons send only what
// the plan allows. A waiting version is approved only by Approve under "Waiting for your
// approval" (its own hash); the switch and Enable send the approved version's hash, never a
// waiting one's, and never show while one waits. The switch agrees with the pill: on exactly when
// the pill says On or Changed outside Deckhand; off with Off, Paused or Quarantined.
@(test)
mods_page_controls_never_approve_a_waiting_version :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	recs := make([dynamic]Mp_Rec, context.temp_allocator)
	for hold in MP_HOLDS do for approved in ([]bool{false, true}) do for candidate in ([]bool{false, true}) do for enabled in ([]bool{false, true}) do for drift in ([]bool{false, true}) {
		if !approved && (!enabled || drift) do continue // nothing approved: neither is read
		append(&recs, Mp_Rec{hold, approved, candidate, enabled, drift})
	}
	reached: map[string]int // sometimes: each control and each refusal ran
	reached.allocator = context.temp_allocator
	for mods_on in ([]bool{true, false}) do for paused in ([]bool{false, true}) do for platform in ([]string{"macos", "web"}) {
		mac, active := platform == "macos", mods_on && !paused
		mods := make([dynamic]Mp_Mod, context.temp_allocator)
		for r, i in recs {
			append(&mods, Mp_Mod{id = fmt.tprintf("r%d", i), status = mp_ref_status(r, active), hold = r.hold, caps = `"display"`,
				asks = r.candidate ? `"display","exec"` : "", waiting = r.candidate, unapproved = !r.approved})
		}
		h: Host
		ok := mp_host(&h, &pkg, platform, mp_atlas(mods[:], mods_on, paused))
		defer host_destroy(&h)
		if !testing.expectf(t, ok, "reload: %v", h.diags[:]) do return
		host_activate(&h, PROFILE_DESKTOP)
		tr := &h.profiles[PROFILE_DESKTOP].tree
		for r, i in recs {
			m := mods[i]
			at := fmt.tprintf("%v on=%v paused=%v %s", r, mods_on, paused, platform)
			card := waveb_find(tr, fmt.tprintf("mod:%s", m.id))
			if !testing.expectf(t, card != 0, "card %s", at) do continue
			word := uiir.str_get(tr, tr.nodes[mp_under(tr, card, "status")].text)
			review, toggle := mp_under(tr, card, "review"), mp_under(tr, card, "toggle")
			testing.expectf(t, (review != 0) != (toggle != 0), "%s: one control", at)
			if r.candidate || !r.approved {
				testing.expectf(t, review != 0, "%s: a waiting or unapproved version is reviewed, never switched", at)
				mp_fire(t, &h, PROFILE_DESKTOP, fmt.tprintf("mod:%s", m.id), "review", "press", `"action":"set_page_detail"`, fmt.tprintf(`"id":"%s"`, m.id))
				reached["review"] += 1
				continue
			}
			if toggle == 0 do continue
			on := .Selected in tr.nodes[toggle].flags
			is_on := word == "On" || word == "Changed outside Deckhand"
			testing.expectf(t, on == is_on, "%s: the switch says %v, the pill %q", at, on, word)
			if !on do testing.expectf(t, word == "Off" || word == "Paused" || word == "Quarantined", "%s: off says %q", at, word)
			held := r.hold != "none"
			may := on || held && active && mac
			if !testing.expectf(t, (.Disabled not_in tr.nodes[toggle].flags) == may, "%s: switch enabled %v, want %v", at, .Disabled not_in tr.nodes[toggle].flags, may) do continue
			if !may {
				reached[active ? "off at the Mac" : "off: mods off or paused"] += 1
				continue
			}
			if on {
				mp_fire(t, &h, PROFILE_DESKTOP, fmt.tprintf("mod:%s", m.id), "toggle", "toggle", `"action":"mod_disable"`)
				reached["disable"] += 1
			} else {
				mp_fire(t, &h, PROFILE_DESKTOP, fmt.tprintf("mod:%s", m.id), "toggle", "toggle", `"action":"mod_approve"`, fmt.tprintf(`"hash":"appr-%s"`, m.id))
				reached["enable"] += 1
			}
		}
		// the details: each mod's, one after another
		for r, i in recs {
			m := mods[i]
			at := fmt.tprintf("details %v on=%v paused=%v %s", r, mods_on, paused, platform)
			h.view_rev += 1
			assert(host_set_view(&h, "navigation", fmt.tprintf(`{{"left_tab":"mods","page_detail":{{"page":"mods","id":"%s"}}}}`, m.id)))
			host_update(&h)
			d := waveb_find(tr, "deckhand.mod_detail")
			held := r.hold != "none"
			enable, approve := mp_under(tr, d, "enable"), mp_under(tr, d, "approve")
			testing.expectf(t, (enable != 0) == (held && r.approved), "%s: Enable iff held with an approved version", at)
			testing.expectf(t, (approve != 0) == r.candidate, "%s: Approve iff a version waits", at)
			asks := mp_under(tr, d, "asks")
			if approve != 0 do testing.expectf(t, mp_under(tr, asks, "approve") == approve, "%s: Approve under Waiting for your approval", at)
			// the waiting version's exec warning is its own, never under What it may do
			testing.expectf(t, mp_under(tr, mp_under(tr, d, "may"), "warning") == 0, "%s: exec under What it may do", at)
			if r.candidate do testing.expectf(t, mp_under(tr, asks, "warning") != 0, "%s: the waiting version's exec warning", at)
			if mac && enable != 0 {
				mp_fire(t, &h, PROFILE_DESKTOP, "deckhand.mod_detail", "enable", "press", `"action":"mod_approve"`, fmt.tprintf(`"hash":"appr-%s"`, m.id))
				reached["details enable"] += 1
			}
			if mac && approve != 0 {
				mp_fire(t, &h, PROFILE_DESKTOP, "deckhand.mod_detail", "approve", "press", `"action":"mod_approve"`, fmt.tprintf(`"hash":"cand-%s"`, m.id))
				reached["details approve"] += 1
			}
			if !mac do testing.expectf(t, (enable == 0 || .Disabled in tr.nodes[enable].flags) && (approve == 0 || .Disabled in tr.nodes[approve].flags), "%s: at the Mac only", at)
			// no other button of the details approves anything
			others := make([dynamic]uiir.Node_Id, context.temp_allocator)
			for n, j in tr.nodes {
				if j == 0 || u32(j) == enable || u32(j) == approve || n.kind != .Button || .Disabled in n.flags do continue
				for q := n.parent; q != 0; q = tr.nodes[q].parent do if q == d {append(&others, n.id); break}
			}
			for id in others {
				host_effects_clear(&h)
				host_event(&h, PROFILE_DESKTOP, id, "press", "", tr.generation)
				for e in h.effects do testing.expectf(t, !strings.contains(e.json, "mod_approve"), "%s: a button approves: %s", at, e.json)
				host_update(&h)
			}
		}
	}
	for want in ([]string{"review", "disable", "enable", "off at the Mac", "off: mods off or paused", "details enable", "details approve"}) do testing.expectf(t, reached[want] > 0, "the sweep reached %q (%v)", want, reached)
}

// The whole card opens it (its words, badges, warning, error, what a click does and when it was
// used); its switch and ⋯ are their own. An active filter or search is always on screen (or it
// would hide cards with nothing saying so). The Bridge's Mods says how many need you in words.
@(test)
mods_page_card_target_filters_and_bridge_words :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	many := make([dynamic]Mp_Mod, context.temp_allocator)
	for i in 0 ..< 10 do append(&many, Mp_Mod{id = fmt.tprintf("m%d", i), status = i == 0 ? "disabled_blame" : "loaded", hold = i == 0 ? "blamed" : "none",
		caps = `"display","exec"`, error = i == 0 ? "boom" : ""})
	h: Host
	ok := mp_host(&h, &pkg, "macos", mp_atlas(many[:]))
	defer host_destroy(&h)
	if !testing.expectf(t, ok, "reload: %v", h.diags[:]) do return
	host_activate(&h, PROFILE_DESKTOP)
	tr := &h.profiles[PROFILE_DESKTOP].tree
	card := waveb_find(tr, "mod:m0")
	open := mp_under(tr, card, "open")
	for key in ([]string{"name", "status", "description", "cap:exec", "warning", "error", "click", "used"}) do testing.expectf(t, mp_under(tr, open, key) != 0, "%s is part of the card's click", key)
	for key in ([]string{"toggle", "more"}) do testing.expectf(t, mp_under(tr, card, key) != 0 && mp_under(tr, open, key) == 0, "%s is its own", key)
	// the Bridge: the count and, in its words, how many need you
	nav := waveb_find(tr, "mods")
	testing.expect(t, strings.contains(uiir.str_get(tr, tr.nodes[nav].sem.label), "1 mod needs you"), uiir.str_get(tr, tr.nodes[nav].sem.label))
	// a filter, then fewer mods than the search shows for: the filter stays on screen
	waveb_fire(t, &h, PROFILE_DESKTOP, "show:needs")
	testing.expect_value(t, len(mp_cards(tr)), 1)
	h.view_rev += 1
	assert(host_set_view(&h, "atlas", mp_atlas(many[:3])))
	host_update(&h)
	page := waveb_find(tr, "deckhand.mods")
	testing.expect(t, mp_under(tr, page, "filter") != 0 && len(mp_cards(tr)) == 1, "an active filter stays on screen")
	waveb_fire(t, &h, PROFILE_DESKTOP, "show:all")
	page = waveb_find(tr, "deckhand.mods")
	testing.expect(t, mp_under(tr, page, "filter") == 0 && len(mp_cards(tr)) == 3, "no filter: no row below 9 mods")
}
