package uilua

// The Services page (ui/deckhand/components/services.lua; docs/GUIDE.md "Services";
// docs/plans/mods-and-services.md §4.9), through the bundled VM. The contract, from the plan and
// the guide before the page: each status says its word in its colour (a table, below), swept
// over every status × health × changed × stopped by you × reachable × open page × Keep sessions
// running × platform; a card offers Start only when it is not running (stopped, failed, backing
// off), Stop when it runs or is due, Restart when it runs, Open when it runs with a page; Start
// and Restart are off while Keep sessions running is off or the file changed; saving and deleting
// are the user's at the Mac (never a browser's). One card per service, in an order that ignores
// the list's; the Bridge counts the running ones and marks failed ones. The log drawer appends
// the replies the window (or the core, for a browser) asks for once a second, and starts again on
// a reset.

import "core:fmt"
import "core:slice"
import "core:strings"
import "core:testing"
import lua "../lua_sandbox"
import "../uiir"

@(private = "file")
SP_STATUSES := [?]string{"stopped", "waiting", "starting", "running", "unhealthy", "stopping", "backoff", "away", "failed"}
@(private = "file")
SP_HEALTH := [?]string{"none", "unknown", "ok", "failing"}

// The plan's statuses (§4.3) in words and colour (POLISH-V2.md Colour: green done, blue working,
// amber waiting, red error, grey stopped), and the order the page lists them in (§4.9).
@(private = "file")
sp_ref :: proc(status: string) -> (word, tone: string, rank: int) {
	switch status {
	case "failed":    return "Failed", "error", 1
	case "away":      return "Away", "waiting", 2
	case "unhealthy": return "Unhealthy", "error", 3
	case "waiting":   return "Waiting", "waiting", 4
	case "backoff":   return "Backoff", "waiting", 4
	case "starting":  return "Starting", "running", 5
	case "running":   return "Running", "done", 5
	case "stopping":  return "Stopping", "running", 5
	}
	return "Stopped", "muted", 6
}

@(private = "file")
Sp_Svc :: struct {
	id, name, status, health, open: string,
	changed, by_user, wildcard:      bool,
	restarts:                        int,
}

@(private = "file")
sp_json :: proc(list: []Sp_Svc, keep := true, may_save := true) -> string {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"keep_sessions":%v,"max":32,"may_run":true,"may_save":%v,"may_delete":%v,"items":[`, keep, may_save, may_save)
	for s, i in list {
		if i > 0 do strings.write_byte(&b, ',')
		live := s.status == "running" || s.status == "starting" || s.status == "unhealthy" || s.status == "stopping"
		fmt.sbprintf(&b, `{{"id":"%s","name":"%s","description":"","owner":"user","status":"%s","health":"%s","ports":[8787],"open":"%s","pid":%d,`,
			s.id, s.name != "" ? s.name : s.id, s.status, s.health != "" ? s.health : "none", s.open, live ? 4242 : 0)
		if live do strings.write_string(&b, `"since":"Dec 17, 14:02",`)
		fmt.sbprintf(&b, `"restarts":%d,"last_exit":{{"known":%v,"code":1,"signal":0}},"changed":%v,"stopped_by_user":%v,"start":"deckhand","restart":"on_failure","wildcard":%v,"note":"why %s"}}`,
			s.restarts, s.restarts > 0, s.changed, s.by_user, s.wildcard, s.id)
	}
	strings.write_string(&b, "]}")
	return strings.to_string(b)
}

@(private = "file")
sp_under :: proc(tr: ^uiir.Tree, root: u32, key: string) -> u32 {
	if root == 0 do return 0
	for n, i in tr.nodes {
		if i == 0 || uiir.str_get(tr, n.key) != key do continue
		for p := n.parent; p != 0; p = tr.nodes[p].parent do if p == root do return u32(i)
	}
	return 0
}

@(private = "file")
sp_text :: proc(tr: ^uiir.Tree, i: u32) -> string {return i == 0 ? "" : uiir.str_get(tr, tr.nodes[i].text)}

@(private = "file")
sp_off :: proc(tr: ^uiir.Tree, i: u32) -> bool {return i != 0 && .Disabled in tr.nodes[i].flags}

// Presses the node keyed `key` under `under` (any depth); with want, one effect must hold them all.
@(private = "file")
sp_fire :: proc(t: ^testing.T, h: ^Host, p: u8, under, key: string, event := "press", args := "", want: ..string, loc := #caller_location) -> bool {
	tr := &h.profiles[p].tree
	i := sp_under(tr, waveb_find(tr, under), key)
	if !testing.expectf(t, i != 0, "missing %s under %s", key, under, loc = loc) do return false
	host_effects_clear(h)
	ok, why := host_event(h, p, tr.nodes[i].id, event, args, tr.generation)
	testing.expectf(t, ok, "%s/%s: %s", under, key, why, loc = loc)
	host_update(h)
	testing.expect_value(t, uiir.uiir_check(tr), "", loc = loc)
	if len(want) == 0 do return true
	for e in h.effects {
		matches := true
		for part in want do if !strings.contains(e.json, part) do matches = false
		if matches do return true
	}
	testing.expectf(t, false, "%s/%s: expected %v, got %v", under, key, want, h.effects[:], loc = loc)
	return false
}

// A card's key: "service:" and its id with "/" as ":" (services.lua)
@(private = "file")
sp_key :: proc(id: string) -> string {
	k, _ := strings.replace(id, "/", ":", 1, context.temp_allocator)
	return fmt.tprintf("service:%s", k)
}

@(private = "file")
sp_cards :: proc(tr: ^uiir.Tree) -> [dynamic]string {
	out := make([dynamic]string, context.temp_allocator)
	for n in tr.nodes do if k := uiir.str_get(tr, n.key); strings.has_prefix(k, "service:") && n.kind == .Column {
		id, _ := strings.replace(k[len("service:"):], ":", "/", 1, context.temp_allocator)
		append(&out, id)
	}
	return out
}

@(private = "file")
sp_host :: proc(h: ^Host, pkg: ^Package, platform, services: string, detail := "", window := "") -> bool {
	host_init(h)
	delete(h.platform)
	h.platform = strings.clone(platform)
	h.view_rev = 1
	assert(host_set_view(h, "status", `{"left_tab":"services","host_name":"Studio"}`))
	nav := detail == "" ? `{"left_tab":"services"}` : fmt.tprintf(`{{"left_tab":"services","page_detail":{{"page":"services","id":"%s"}}}}`, detail)
	assert(host_set_view(h, "navigation", nav))
	assert(host_set_view(h, "services", services))
	if window != "" do assert(host_set_view(h, platform == "web" ? "web_result" : "window", window))
	return host_reload(h, pkg)
}

// Every status × health × changed × stopped by you × reachable × an open page, under Keep
// sessions running on and off, at the Mac and in a browser, on a desktop and a phone: the word
// and its colour from the table; what the card offers from the plan's rules.
@(test)
services_page_status_and_actions_sweep :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	reached := make(map[string]int, 16, context.temp_allocator) // sometimes: each branch ran
	tone_of :: proc(tr: ^uiir.Tree, i: u32) -> string {
		x := int(tr.nodes[i].style.tone)
		return x < len(lua.UI_TONE_NAMES) ? lua.UI_TONE_NAMES[x] : "?"
	}
	// one page per status (every health and flag on it): a tree of every card at once is too large
	for st, i in SP_STATUSES do for keep in ([]bool{true, false}) do for platform in ([]string{"macos", "web"}) do for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		list := make([dynamic]Sp_Svc, context.temp_allocator)
		for hl, j in SP_HEALTH do for flags in 0 ..< 16 {
			append(&list, Sp_Svc{id = fmt.tprintf("u/s%dh%df%d", i, j, flags), status = st, health = hl, changed = flags & 1 != 0, by_user = flags & 2 != 0,
				wildcard = flags & 4 != 0, open = flags & 8 != 0 ? "http://127.0.0.1:8787/" : ""})
		}
		mac := platform == "macos"
		h: Host
		ok := sp_host(&h, &pkg, platform, sp_json(list[:], keep, may_save = mac))
		defer host_destroy(&h)
		if !testing.expectf(t, ok, "reload: %v", h.diags[:]) do return
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		testing.expect_value(t, len(sp_cards(tr)), len(list)) // one card per service
		for s in list {
			at := fmt.tprintf("%v keep=%v %s profile %d", s, keep, platform, p)
			card := waveb_find(tr, sp_key(s.id))
			if !testing.expectf(t, card != 0, "%s: its card", at) do continue
			word, tone, _ := sp_ref(s.status)
			status := sp_under(tr, card, "status")
			testing.expectf(t, sp_text(tr, status) == word && tone_of(tr, status) == tone, "%s: %q in %s, want %q in %s", at, sp_text(tr, status), tone_of(tr, status), word, tone)
			start, stop, restart, open := sp_under(tr, card, "start"), sp_under(tr, card, "stop"), sp_under(tr, card, "restart"), sp_under(tr, card, "open")
			live := s.status == "starting" || s.status == "running" || s.status == "unhealthy"
			want_start := s.status == "stopped" || s.status == "failed" || s.status == "backoff"
			want_stop := live || s.status == "waiting" || s.status == "backoff"
			testing.expectf(t, (start != 0) == want_start, "%s: Start %v", at, start != 0)
			testing.expectf(t, (stop != 0) == want_stop, "%s: Stop %v", at, stop != 0)
			testing.expectf(t, (restart != 0) == live, "%s: Restart %v", at, restart != 0)
			testing.expectf(t, (open != 0) == (s.status == "running" && s.open != ""), "%s: Open %v", at, open != 0)
			if s.status == "running" do testing.expectf(t, start == 0, "%s: never Start while running", at)
			runs_blocked := !keep || s.changed
			for b in ([]u32{start, restart}) do if b != 0 {
				testing.expectf(t, sp_off(tr, b) == runs_blocked, "%s: Start/Restart off %v, want %v", at, sp_off(tr, b), runs_blocked)
				reached[runs_blocked ? "start blocked" : "start offered"] += 1
			}
			if stop != 0 do testing.expectf(t, !sp_off(tr, stop), "%s: Stop is always offered", at)
			if open != 0 do testing.expectf(t, sp_off(tr, open) == !mac, "%s: Open at the Mac only", at)
			logs := sp_under(tr, card, "logs")
			testing.expectf(t, logs != 0 && sp_off(tr, logs) == !mac, "%s: Logs at the Mac only (service_logs is User_Here)", at)
			testing.expectf(t, (sp_under(tr, card, "wildcard") != 0) == s.wildcard, "%s: the network warning", at)
			testing.expectf(t, (sp_under(tr, card, "changed") != 0) == s.changed, "%s: changed: review", at)
			review := sp_under(tr, card, "review")
			testing.expectf(t, (review != 0) == s.changed && (review == 0 || sp_off(tr, review) == !mac), "%s: Review… at the Mac only", at)
			testing.expectf(t, sp_text(tr, sp_under(tr, card, "note")) == fmt.tprintf("why %s", s.id), "%s: the core's reason", at)
			reached[word] += 1
		}
		// the ⋯ menu: Edit and Delete at the Mac only (service_save and service_delete are User_Here)
		first := sp_key(list[0].id)
		sp_fire(t, &h, p, first, "more")
		testing.expectf(t, sp_off(tr, sp_under(tr, waveb_find(tr, "service_menu"), "edit")) == !mac, "%s: Edit at the Mac only", platform)
		testing.expectf(t, sp_off(tr, sp_under(tr, waveb_find(tr, "service_menu"), "delete")) == !mac, "%s: Delete at the Mac only", platform)
		new := sp_under(tr, waveb_find(tr, "deckhand.services"), "new")
		testing.expectf(t, new != 0 && sp_off(tr, new), "%s: New service… at the Mac only, and never past 32 services (%d here)", platform, len(list))
		// Keep sessions running off: the bar and its way to the setting
		bar := waveb_find(tr, "keep")
		testing.expectf(t, (bar != 0) == !keep, "%s keep=%v: the bar", platform, keep)
		if !keep do sp_fire(t, &h, p, "keep", "turn_on", want = {`"action":"set_focus"`, `"widget":"settings:keep_sessions"`})
	}
	for w in ([]string{"Stopped", "Waiting", "Starting", "Running", "Unhealthy", "Stopping", "Backoff", "Away", "Failed", "start blocked", "start offered"}) {
		testing.expectf(t, reached[w] > 0, "the sweep reached %q", w)
	}
}

// The order is the plan's (failed, away, unhealthy, waiting, running, stopped; by name in each),
// whatever the list's; a card never moves while you work on the page, until you leave it.
@(test)
services_page_order :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	list := []Sp_Svc{{id = "u/z", name = "Zed", status = "stopped"}, {id = "u/a", name = "Api", status = "running"}, {id = "u/f", name = "Feed", status = "failed"},
		{id = "u/w", name = "Wiki", status = "waiting"}, {id = "u/h", name = "Hub", status = "unhealthy"}, {id = "u/y", name = "Away", status = "away"}, {id = "u/d", name = "Docs", status = "running"}}
	orders := make([dynamic]string, context.temp_allocator)
	perm := slice.clone(list, context.temp_allocator)
	for round in 0 ..< 4 {
		if round > 0 do slice.reverse(perm)
		if round == 2 do slice.rotate_left(perm, 3)
		h: Host
		ok := sp_host(&h, &pkg, "macos", sp_json(perm))
		defer host_destroy(&h)
		if !testing.expectf(t, ok, "reload: %v", h.diags[:]) do return
		host_activate(&h, PROFILE_DESKTOP)
		append(&orders, strings.join(sp_cards(&h.profiles[PROFILE_DESKTOP].tree)[:], ",", context.temp_allocator))
	}
	testing.expect_value(t, orders[0], "u/f,u/y,u/h,u/w,u/a,u/d,u/z")
	for o in orders do testing.expect_value(t, o, orders[0])
	// Stop on Api: it says stopped next, and stays where it was until the page is left
	h: Host
	ok := sp_host(&h, &pkg, "macos", sp_json(list))
	defer host_destroy(&h)
	if !testing.expectf(t, ok, "reload: %v", h.diags[:]) do return
	host_activate(&h, PROFILE_DESKTOP)
	tr := &h.profiles[PROFILE_DESKTOP].tree
	sp_fire(t, &h, PROFILE_DESKTOP, sp_key("u/a"), "stop", want = {`"action":"service_stop"`, `"id":"u/a"`})
	after := slice.clone(list, context.temp_allocator)
	after[1].status = "stopped"
	h.view_rev += 1
	assert(host_set_view(&h, "services", sp_json(after)))
	host_update(&h)
	testing.expect_value(t, strings.join(sp_cards(tr)[:], ",", context.temp_allocator), orders[0])
	for tab in ([]string{"sessions", "services"}) {
		h.view_rev += 1
		assert(host_set_view(&h, "status", fmt.tprintf(`{{"left_tab":"%s","host_name":"Studio"}}`, tab)))
		assert(host_set_view(&h, "navigation", fmt.tprintf(`{{"left_tab":"%s"}}`, tab)))
		host_update(&h)
	}
	testing.expect_value(t, strings.join(sp_cards(tr)[:], ",", context.temp_allocator), "u/f,u/y,u/h,u/w,u/d,u/a,u/z")
}

// Each button sends its core command for its own service; the Bridge's Services counts the
// running ones and says, in words, how many failed.
@(test)
services_page_commands_and_bridge :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	list := []Sp_Svc{{id = "u/web", status = "running", open = "http://127.0.0.1:8787/"}, {id = "u/api", status = "running"}, {id = "u/old", status = "stopped"},
		{id = "u/bad", status = "failed"}, {id = "u/bad2", status = "failed"}}
	for platform in ([]string{"macos", "web"}) do for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		mac := platform == "macos"
		h: Host
		ok := sp_host(&h, &pkg, platform, sp_json(list, may_save = mac))
		defer host_destroy(&h)
		if !testing.expectf(t, ok, "reload: %v", h.diags[:]) do return
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		sp_fire(t, &h, p, sp_key("u/old"), "start", want = {`"action":"service_start"`, `"id":"u/old"`})
		sp_fire(t, &h, p, sp_key("u/web"), "restart", want = {`"action":"service_restart"`, `"id":"u/web"`})
		sp_fire(t, &h, p, sp_key("u/web"), "stop", want = {`"action":"service_stop"`, `"id":"u/web"`})
		if mac {
			sp_fire(t, &h, p, sp_key("u/api"), "logs", want = {`"action":"set_page_detail"`, `"page":"services"`, `"id":"u/api"`})
			sp_fire(t, &h, p, sp_key("u/web"), "open", want = {`"action":"browser_open"`, `"url":"http://127.0.0.1:8787/"`})
			testing.expect(t, strings.contains(h.effects[len(h.effects) - 1].json, `"tab":"sessions"`), "Open gives way to the session it opens in")
			// Delete asks first; Keep it sends nothing, Delete sends service_delete
			sp_fire(t, &h, p, sp_key("u/old"), "more")
			sp_fire(t, &h, p, "service_menu", "delete")
			testing.expect(t, waveb_find(tr, "delete_confirm") != 0 && len(h.effects) == 0, "Delete asks first")
			sp_fire(t, &h, p, "delete_confirm", "keep")
			testing.expect(t, waveb_find(tr, "delete_confirm") == 0 && len(h.effects) == 0, "Keep it deletes nothing")
			sp_fire(t, &h, p, sp_key("u/old"), "more")
			sp_fire(t, &h, p, "service_menu", "delete")
			sp_fire(t, &h, p, "delete_confirm", "delete", want = {`"action":"service_delete"`, `"id":"u/old"`})
			// Edit asks for its approved text (service_list{id})
			sp_fire(t, &h, p, sp_key("u/api"), "more")
			sp_fire(t, &h, p, "service_menu", "edit", want = {`"action":"service_list"`, `"id":"u/api"`})
		}
		if p == PROFILE_DESKTOP {
			nav := waveb_find(tr, "services")
			testing.expect(t, nav != 0 && sp_text(tr, sp_under(tr, nav, "count")) == "2", "the Bridge counts the running ones")
			mark := sp_under(tr, nav, "attention")
			testing.expect(t, mark != 0 && uiir.str_get(tr, tr.nodes[mark].sem.label) == "2 services failed", "a mark, in words, while any failed")
			sp_fire(t, &h, p, "deckhand.navigation", "services", want = {`"action":"set_left_tab"`, `"tab":"services"`})
		} else do sp_fire(t, &h, p, "page_header", "back", want = {`"action":"set_left_tab"`, `"tab":"sessions"`})
	}
}

// New service… and Edit…: the text saved is the text shown or typed; a refused save keeps the
// editor open with the core's error, an accepted one closes it; a browser never saves.
@(test)
services_page_editor :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	list := []Sp_Svc{{id = "u/api", status = "running"}}
	h: Host
	ok := sp_host(&h, &pkg, "macos", sp_json(list))
	defer host_destroy(&h)
	if !testing.expectf(t, ok, "reload: %v", h.diags[:]) do return
	host_activate(&h, PROFILE_DESKTOP)
	tr := &h.profiles[PROFILE_DESKTOP].tree
	window :: proc(h: ^Host, json: string) {
		h.view_rev += 1
		assert(host_set_view(h, "window", json))
		host_update(h)
	}
	// New service…: the template; typed text is what is saved
	sp_fire(t, &h, PROFILE_DESKTOP, "page_header", "new")
	if !testing.expect(t, waveb_find(tr, "service_editor") != 0, "the editor opens") do return
	TOML :: `name = \"Docs\"\nargv = [\"mkdocs\", \"serve\"]\n`
	sp_fire(t, &h, PROFILE_DESKTOP, "service_editor", "toml", "change", fmt.tprintf(`{{"value":"%s"}}`, TOML))
	sp_fire(t, &h, PROFILE_DESKTOP, "service_editor", "save", want = {`"action":"service_save"`, `"toml":"name = \"Docs\"`})
	for e in h.effects do testing.expectf(t, !strings.contains(e.json, `"id"`), "a new service's save names no id: %s", e.json)
	window(&h, `{"last_result":{"seq":5,"command":"service_save","ok":false,"error":"mkdocs was not found","data":null}}`)
	testing.expect(t, sp_text(tr, sp_under(tr, waveb_find(tr, "service_editor"), "error")) == "mkdocs was not found", "a refused save says why and stays open")
	// a log read (its own view) changes nothing
	h.view_rev += 1
	assert(host_set_view(&h, "service_log", `{"seq":1,"command":"service_logs","ok":true,"error":"","data":{"id":"u/x","text":"","from":0,"next":0,"size":0,"reset":false}}`))
	host_update(&h)
	testing.expect(t, sp_text(tr, sp_under(tr, waveb_find(tr, "service_editor"), "error")) == "mkdocs was not found", "still open, with its error")
	sp_fire(t, &h, PROFILE_DESKTOP, "service_editor", "save", want = {`"action":"service_save"`})
	window(&h, `{"last_result":{"seq":7,"command":"service_save","ok":true,"error":"","data":{"id":"u/docs","hash":"ab","argv0":"/x/mkdocs","note":"Services need Keep sessions running (Settings › Sessions & files)"}}}`)
	testing.expect(t, waveb_find(tr, "service_editor") == 0, "an accepted save closes it")
	testing.expect(t, strings.contains(sp_text(tr, sp_under(tr, waveb_find(tr, "saved"), "text")), "Keep sessions"), "the save's note shows")
	// Edit…: its approved text, saved under its id
	sp_fire(t, &h, PROFILE_DESKTOP, sp_key("u/api"), "more")
	sp_fire(t, &h, PROFILE_DESKTOP, "service_menu", "edit", want = {`"action":"service_list"`, `"id":"u/api"`})
	testing.expect(t, sp_under(tr, waveb_find(tr, "service_editor"), "loading") != 0, "reading its text")
	window(&h, `{"last_result":{"seq":8,"command":"service_list","ok":true,"error":"","data":{"service":{"id":"u/api"},"spec":"name = \"Api\"\n","argv0":"/bin/x"}}}`)
	field := sp_under(tr, waveb_find(tr, "service_editor"), "toml")
	testing.expect(t, field != 0 && sp_text(tr, field) == "name = \"Api\"\n", "its approved text")
	sp_fire(t, &h, PROFILE_DESKTOP, "service_editor", "save", want = {`"action":"service_save"`, `"id":"u/api"`, `"toml":"name = \"Api\"\n"`})
	sp_fire(t, &h, PROFILE_DESKTOP, "service_editor", "cancel")
	testing.expect(t, waveb_find(tr, "service_editor") == 0, "Cancel closes it")
}

// The log drawer shows the last read's text as it is (each read is the log's end; nothing is kept
// in the component): a newer read replaces it, a rotated log shows the new one, another service's
// read is not this drawer's, and a UI reload (a theme change) with the drawer open still shows
// it. Copy and × are its own. The replies come in their own view (service_log), never
// last_result. Logs are Mac-only (service_logs is User_Here): a browser's drawer says so, shows
// no log text even were a service_log view to reach it, and has no Copy.
@(test)
services_page_log_drawer :: proc(t: ^testing.T) {
	pkg: Package
	defer package_destroy(&pkg)
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	list := []Sp_Svc{{id = "u/api", status = "running"}}
	for platform in ([]string{"macos", "web"}) do for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		h: Host
		ok := sp_host(&h, &pkg, platform, sp_json(list, may_save = platform == "macos"), detail = "u/api")
		defer host_destroy(&h)
		if !testing.expectf(t, ok, "reload: %v", h.diags[:]) do return
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		seq := 100
		reply :: proc(h: ^Host, seq: ^int, from, next: int, text: string, id := "u/api", log := "L1") {
			seq^ += 1
			h.view_rev += 1
			assert(host_set_view(h, "service_log",
				fmt.tprintf(`{{"seq":%d,"command":"service_logs","ok":true,"error":"","data":{{"id":"%s","text":"%s","from":%d,"next":%d,"size":%d,"reset":false,"log":"%s"}}}}`, seq^, id, text, from, next, next, log)))
			host_update(h)
		}
		shown :: proc(tr: ^uiir.Tree) -> string {return sp_text(tr, sp_under(tr, waveb_find(tr, "service_log"), "text"))}
		at := fmt.tprintf("%s profile %d", platform, p)
		testing.expectf(t, (waveb_find(tr, "cards") == 0) == (p == PROFILE_COMPACT), "%s: a phone shows the log in the cards' place", at)
		testing.expectf(t, (sp_under(tr, waveb_find(tr, "service_log"), "loading") != 0) == (platform == "macos"), "%s: reading until the first reply (at the Mac)", at)
		if platform == "web" {
			drawer := waveb_find(tr, "service_log")
			testing.expectf(t, drawer != 0 && sp_under(tr, drawer, "mac_only") != 0, "%s: the drawer says logs are on the Mac", at)
			reply(&h, &seq, 0, 4, `one\n`)
			testing.expectf(t, shown(tr) == "" && sp_under(tr, drawer, "copy") == 0, "%s: no log text and no Copy in a browser: %q", at, shown(tr))
			sp_fire(t, &h, p, "service_log", "close", want = {`"action":"set_page_detail"`, `"id":""`})
			continue
		}
		reply(&h, &seq, 0, 4, `one\n`)
		testing.expectf(t, shown(tr) == "one\n", "%s: the log: %q", at, shown(tr))
		reply(&h, &seq, 0, 8, `one\ntwo\n`)
		testing.expectf(t, shown(tr) == "one\ntwo\n", "%s: the newer end: %q", at, shown(tr))
		// a theme change: the package loads again, the component's own state is gone; the view stays
		testing.expectf(t, host_reload(&h, &pkg), "%s: reload: %v", at, h.diags[:])
		host_update(&h)
		tr = &h.profiles[p].tree
		testing.expectf(t, shown(tr) == "one\ntwo\n", "%s: after a UI reload the drawer still shows the log: %q", at, shown(tr))
		reply(&h, &seq, 0, 8, `rotated\n`, log = "L2") // the same next, another log
		testing.expectf(t, shown(tr) == "rotated\n", "%s: a rotation shows the new log: %q", at, shown(tr))
		reply(&h, &seq, 0, 4, `xyz\n`, id = "u/other") // another service's: not this drawer's
		testing.expectf(t, shown(tr) == "" && sp_under(tr, waveb_find(tr, "service_log"), "loading") != 0, "%s: another service's read is not shown: %q", at, shown(tr))
		reply(&h, &seq, 0, 9, `rotated\nx\n`, log = "L2")
		sp_fire(t, &h, p, "service_log", "copy", want = {`"kind":"native"`, `"action":"service_logs_copy"`, `"id":"u/api"`})
		sp_fire(t, &h, p, "service_log", "close", want = {`"action":"set_page_detail"`, `"id":""`})
	}
}
