package core

// The Mods page's cards (docs/plans/mods-and-services.md §3, ui/deckhand/components/mods.lua):
// mod.toml's `icon` and `open`, checked when the manifest is parsed (mod_manifest_parse) and so
// inside the hash the user approves; which mod's details are open (set_page_detail: view state,
// State.page_detail); and a card's click (mod_open). The click is the user's and the effect the
// mod's: the target is read from the version the user approved, never from the request or from a
// pending or drifted version, and a mod can never click itself (mod_open is the user's and in
// MOD_DENIED_COMMANDS). A browser tab a card opened carries "Opened by mod <name>" for its whole
// life (Browser_Tab.opened_by_mod), drawn by Deckhand, never by a Lua file.

import "core:fmt"
import "core:strings"

MOD_OPEN_MAX :: 512 // mod.toml's open, in bytes
MOD_ICON_DEFAULT :: "file_package" // a card's glyph when its mod names none

// Which global page's details drawer is open: the Mods page's (page "mods", id a mod's id), or
// none (page ""). View state: never saved; every viewer sees the same drawer.
Page_Detail :: struct {
	page: string,
	id:   string,
}

Set_Page_Detail :: struct {
	page: string, // "mods" or "services"
	id:   string `cmd:"omit"`, // a mod's id (a service's); "" closes the details
}

Mod_Open :: struct {
	mod_id: string,
}

Mod_Open_Kind :: enum u8 {
	Details,
	Action,
	Service,
	Url,
}

// The icons a mod may name: Deckhand's set, less what would pass for Deckhand's own marks (the app
// and its small mark), a harness's logo or glyph, or a session's status mark.
mod_icon_ok :: proc(name: string) -> bool {
	for ic in Icon {
		#partial switch ic {
		case .None, .Logo_Pi, .Logo_Claude, .Harness_Pi, .Harness_Claude, .Harness_Codex, .Harness_Agy, .Harness_Copilot,
		     .Mark_Idle, .Mark_Exited, .Mark_Working, .Mark_Progress, .Mark_Waiting, .Mark_Permission, .Mark_Question,
		     .Mark_Auth, .Mark_Done, .Mark_Error, .Mark_Offline, .Skipper, .Deckhand:
			continue
		}
		if enum_wire_name(ic) == name do return true
	}
	return false
}

// mod.toml's open: details | action:<action id> | service:<name> | url:<a loopback http(s) URL
// with a port from 1024> (mod_open_url_ok). Anything else is refused when the manifest is parsed.
mod_open_parse :: proc(v: string) -> (kind: Mod_Open_Kind, target: string, ok: bool) {
	if len(v) == 0 || len(v) > MOD_OPEN_MAX do return .Details, "", false
	if v == "details" do return .Details, "", true
	if strings.has_prefix(v, "action:") {
		t := v[len("action:"):]
		return .Action, t, mod_id_ok(t)
	}
	if strings.has_prefix(v, "service:") {
		t := v[len("service:"):]
		return .Service, t, mod_id_ok(t)
	}
	if strings.has_prefix(v, "url:") {
		t := v[len("url:"):]
		return .Url, t, mod_open_url_ok(t)
	}
	return .Details, "", false
}

// http or https (lower case), host 127.0.0.1, localhost or [::1], an explicit port 1024–65535
// (decimal, no leading zero), no user:pass@, then nothing or a path, query or fragment of printable
// ASCII (no space, no backslash). Loopback is a scope cut, not a security control: the label on
// the tab it opens is (docs/plans/mods-and-services.md §3.5).
mod_open_url_ok :: proc(u: string) -> bool {
	if len(u) == 0 || len(u) > MOD_OPEN_MAX do return false
	rest: string
	switch {
	case strings.has_prefix(u, "http://"):  rest = u[len("http://"):]
	case strings.has_prefix(u, "https://"): rest = u[len("https://"):]
	case: return false
	}
	end := strings.index_any(rest, "/?#")
	auth, tail := rest, ""
	if end >= 0 do auth, tail = rest[:end], rest[end:]
	port: string
	switch {
	case strings.has_prefix(auth, "[::1]:"):     port = auth[len("[::1]:"):]
	case strings.has_prefix(auth, "127.0.0.1:"): port = auth[len("127.0.0.1:"):]
	case strings.has_prefix(auth, "localhost:"): port = auth[len("localhost:"):]
	case: return false
	}
	if len(port) == 0 || len(port) > 5 || port[0] == '0' do return false
	n := 0
	for c in transmute([]u8)port {
		if c < '0' || c > '9' do return false
		n = n * 10 + int(c - '0')
	}
	if n < 1024 || n > 65535 do return false
	for c in transmute([]u8)tail do if c <= ' ' || c >= 0x7f || c == '\\' do return false
	return true
}

// What a card's click does, in Deckhand's words (never the mod's own text): the Mods page's label
// under each card and mod_open's answer.
mod_open_label :: proc(open: string, action_title := "") -> string {
	kind, target, ok := mod_open_parse(open)
	if !ok do return "Opens its details"
	switch kind {
	case .Details: return "Opens its details"
	// its own title after a colon: "Run tests" never reads "Runs Run tests"
	case .Action:  return fmt.tprintf("Runs its action: %s", action_title != "" ? one_line(action_title, context.temp_allocator) : target)
	case .Service: return "Opens its service's page (services are not available yet)"
	case .Url:
		host := target[strings.index(target, "://") + 3:]
		if i := strings.index_any(host, "/?#"); i >= 0 do host = host[:i]
		return fmt.tprintf("Opens %s in a browser tab", host)
	}
	return "Opens its details"
}

// ---- set_page_detail ----

apply_set_page_detail :: proc(c: Set_Page_Detail) -> (Result, bool) {
	if c.page != "mods" && c.page != "services" do return fail(`page must be "mods" or "services"`), false
	if c.page == "mods" && c.id != "" && !mod_id_ok(c.id) do return fail("invalid mod id"), false
	if c.page == "services" && c.id != "" && !service_id_ok(c.id) do return fail("invalid service id"), false
	page := c.id == "" ? "" : c.page
	if state.page_detail.page == page && state.page_detail.id == c.id do return {ok = true}, false
	page_detail_set(page, c.id)
	return {ok = true}, true
}

// State.page_detail's strings are its own (heap).
@(private = "file")
page_detail_set :: proc(page, id: string) {
	old := state.page_detail
	state.page_detail = {page = strings.clone(page), id = strings.clone(id)}
	delete(old.page)
	delete(old.id)
}

// ---- mod_open ----

// Browser tabs a card asked the window for, by tab id, until their record exists (the window may
// answer later: browser_record_add takes the label from here). At most MOD_OPEN_PENDING_MAX.
MOD_OPEN_PENDING_MAX :: 8
Mod_Open_Pending :: struct {
	tab_id: u64,
	mod_id: string, // owned: the tab's record takes them
	name:   string,
}
@(private)
mod_open_pending: [dynamic]Mod_Open_Pending

// The label a browser tab gets when its record is made (browser_record_add): a card opened it.
mod_open_take_origin :: proc(tab_id: u64) -> (mod_id, name: string, ok: bool) {
	for p, i in mod_open_pending do if p.tab_id == tab_id {
		ordered_remove(&mod_open_pending, i)
		return p.mod_id, p.name, true
	}
	return "", "", false
}

// A card's page that will not open (the window refused, the session went): its label goes.
mod_open_drop_origin :: proc(tab_id: u64) {
	if id, name, ok := mod_open_take_origin(tab_id); ok {
		delete(id)
		delete(name)
	}
}

// Drops the labels of tabs the window no longer owes (its answer timed out, its request was
// cancelled, the window went): those tabs never come, so a click must not wait for them.
@(private = "file")
mod_open_pending_prune :: proc() {
	for i := len(mod_open_pending) - 1; i >= 0; i -= 1 {
		p := mod_open_pending[i]
		if tab_host_waits_for_tab(p.tab_id) do continue
		delete(p.mod_id)
		delete(p.name)
		ordered_remove(&mod_open_pending, i)
	}
}

@(private = "file")
mod_open_pending_add :: proc(tab_id: u64, mod_id, name: string) {
	if len(mod_open_pending) >= MOD_OPEN_PENDING_MAX {
		old := mod_open_pending[0]
		delete(old.mod_id)
		delete(old.name)
		ordered_remove(&mod_open_pending, 0)
	}
	append(&mod_open_pending, Mod_Open_Pending{tab_id = tab_id, mod_id = strings.clone(mod_id), name = strings.clone(name)})
}

// The page a card opened is in a session: leave the Mods page (a global page over the desk) for it.
@(private = "file")
mod_open_show_session :: proc() {
	if state.layout.left_tab == .Mods do files_apply(Set_Left_Tab{tab = .Sessions, keep_layout = true}, {kind = .UI})
}

@(private = "file")
mod_open_details :: proc(id, opened, note: string) -> (Result, bool) {
	ch := false
	if state.page_detail.page != "mods" || state.page_detail.id != id {
		page_detail_set("mods", id)
		ch = true
	}
	if state.layout.left_tab != .Mods {
		r, lch := files_apply(Set_Left_Tab{tab = .Mods, keep_layout = true}, {kind = .UI})
		ch = ch || (r.ok && lch)
	}
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"mod_id":`)
	json_quote(&b, id)
	strings.write_string(&b, `,"opened":"details","asked":`)
	json_quote(&b, opened)
	if note != "" {
		strings.write_string(&b, `,"note":`)
		json_quote(&b, note)
	}
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, ch
}

// A click on a mod's card. Its target is the approved manifest's open, whatever the mod asks for
// now: a pending version (a candidate) or files changed on disk (drift) never move a click. A mod
// that is not running opens its details instead (with a note saying why); so does an action it
// has not registered, and a service (not available yet). A URL opens only at this Mac.
apply_mod_open :: proc(c: Mod_Open, caller: Caller, request_id: u64) -> (Result, bool) {
	if !mod_id_ok(c.mod_id) do return fail("invalid mod id"), false
	mod_host_ensure_init()
	r, known := mod_host.mods[c.mod_id]
	if !known do return fail("no such mod"), false
	if !r.has_approved do return mod_open_details(c.mod_id, "details", "")
	m := &r.approved.manifest
	open := m.open != "" ? m.open : "details"
	kind, target, ok := mod_open_parse(open)
	if !ok || kind == .Details do return mod_open_details(c.mod_id, "details", "")
	name := m.name != "" ? m.name : r.id
	// the approved version runs (a pending one waiting beside it changes nothing here)
	if !mod_should_run(r) {
		return mod_open_details(c.mod_id, open, fmt.tprintf("%s is not running, so its card opens its details", one_line(name, context.temp_allocator)))
	}
	switch kind {
	case .Details:
	case .Service:
		return mod_open_details(c.mod_id, open, "Services are not available in this version of Deckhand")
	case .Action:
		for &a in state.mod_actions do if a.mod_id == c.mod_id && a.action_id == target {
			res, _ := mod_action_apply(Mod_Action{mod_id = c.mod_id, action_id = target}, caller)
			if !res.ok do return res, false
			return {ok = true, data = fmt.tprintf(`{{"mod_id":"%s","opened":"action","action_id":"%s"}}`, c.mod_id, target)}, false
		}
		return mod_open_details(c.mod_id, open, fmt.tprintf("This mod has no action %s right now", target))
	case .Url:
		if caller_from_web(caller) || caller_from_hub(caller) do return fail("Opens at your Mac: a card's page opens in a browser tab there"), false
		// one tab per click: while a tab this card opened is loading, a click shows that tab
		for &s in state.open_sessions do for &t in s.tabs {
			bt, is := t.kind.(Browser_Tab)
			if is && bt.opened_by_mod == c.mod_id && bt.loading {
				focus_session(s.id, caller)
				mod_open_show_session()
				session_show_tab(&s, t.id)
				return {ok = true, data = fmt.tprintf(`{{"mod_id":"%s","opened":"url","tab_id":%d,"again":true}}`, c.mod_id, t.id)}, true
			}
		}
		mod_open_pending_prune()
		for p in mod_open_pending do if p.mod_id == c.mod_id do return {ok = true, data = fmt.tprintf(`{{"mod_id":"%s","opened":"url","tab_id":%d,"again":true}}`, c.mod_id, p.tab_id)}, false
		s, opened := machine_host_session()
		if s == nil do return fail(MACHINE_PAGE_NO_SESSION), opened
		focus_session(s.id, caller)
		mod_open_show_session()
		tab_id := new_id()
		mod_open_pending_add(tab_id, c.mod_id, one_line(name, context.temp_allocator))
		res, _, made := browser_open_tab(s, target, caller, request_id, tab_id)
		if !res.ok {
			mod_open_drop_origin(tab_id)
			return res, true
		}
		if !res.pending do res.data = fmt.tprintf(`{{"mod_id":"%s","opened":"url","tab_id":%d}}`, c.mod_id, made)
		return res, true
	}
	return mod_open_details(c.mod_id, "details", "")
}
