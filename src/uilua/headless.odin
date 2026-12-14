package uilua

// The headless UI host's line protocol (tools/deckhand-ui-host; W01 §3.4, §4.1): JSON lines in
// from the core's ui_supervisor.odin, lines out "<client>\t<message>" (the core relays the
// message to that client verbatim; client "*" is the core's own: effects, diagnostics).
//
// In:
//   {"type":"view.full","rev":N,"views":{"<selector>":<json>,…}}   every selector (others dropped)
//   {"type":"view.delta","rev":N,"views":{"<selector>":<json>|null,…}}
//   {"type":"ui.subscribe","client":"c","profile":"desktop"|"compact","have":G,"api":1}
//   {"type":"ui.event","client":"c","gen":G,"node":"0x…","event":"press","args":{…}}
//   {"type":"ui.ack","client":"c","gen":G}
//   {"type":"ui.unsubscribe","client":"c"}
// Out, per client: ui.full (on subscribe, or when a patch cannot say it), ui.patch (base = the
// client's generation), ui.reset; at most UI_CREDIT unacked generations in flight per client
// (past that the client waits, then gets a ui.full of where things are).
//
// The window's local VM drives the same Host directly (host_set_view, host_update) and makes
// its patches with profile_patch: equal inputs, equal bytes (the parity test).

import "core:encoding/json"
import "core:fmt"
import "core:strconv"
import "core:strings"
import jg "../jsonguard"
import "../uiir"

UI_CREDIT :: 2
PATCH_MAX :: 256 * 1024

Client :: struct {
	id:      string, // owned
	profile: u8,
	sent:    u64, // the generation it was last sent
	acked:   u64,
	waiting: bool, // out of credit: a ui.full once it acks
}

Headless :: struct {
	host:    Host,
	clients: [dynamic]Client,
	out:     [dynamic]string, // lines to write (owned)
}

headless_init :: proc(hs: ^Headless, allocator := context.allocator) {
	hs^ = {}
	host_init(&hs.host, allocator)
	hs.clients = make([dynamic]Client, allocator)
	hs.out = make([dynamic]string, allocator)
}

headless_destroy :: proc(hs: ^Headless) {
	a := hs.host.allocator
	for c in hs.clients do delete(c.id, a)
	delete(hs.clients)
	headless_out_clear(hs)
	delete(hs.out)
	host_destroy(&hs.host)
}

headless_out_clear :: proc(hs: ^Headless) {
	for l in hs.out do delete(l, hs.host.allocator)
	clear(&hs.out)
}

@(private)
emit :: proc(hs: ^Headless, client, msg: string) {
	append(&hs.out, strings.concatenate({client, "\t", msg}, hs.host.allocator))
}

// The patch from generation `from` to profile p's tree (temp), or "" when only a ui.full can
// say it (from is not the previous generation, or tree_diff refuses, or it is too large).
profile_patch :: proc(h: ^Host, p: u8, from: u64) -> string {
	pr := &h.profiles[p]
	if !pr.has || !pr.has_prev || pr.prev.generation != from do return ""
	ops := make([dynamic]uiir.Patch_Op, context.temp_allocator)
	if !uiir.tree_diff(&pr.prev, &pr.tree, &ops) do return ""
	msg := uiir.encode_patch(pr.prev.generation, pr.tree.generation, pr.tree.view_rev, ops[:], context.temp_allocator)
	return len(msg) <= PATCH_MAX ? msg : ""
}

// Sends each client what it is missing of its profile's tree.
headless_publish :: proc(hs: ^Headless) {
	for &c in hs.clients {
		pr := &hs.host.profiles[c.profile]
		if !pr.has || c.sent == pr.gen do continue
		if c.sent - c.acked >= UI_CREDIT {
			c.waiting = true
			continue
		}
		msg := c.waiting ? "" : profile_patch(&hs.host, c.profile, c.sent)
		if msg == "" do msg = uiir.encode_full(&pr.tree, context.temp_allocator)
		emit(hs, c.id, msg)
		c.sent, c.waiting = pr.gen, false
	}
	for e in hs.host.effects {
		b := strings.builder_make(context.temp_allocator)
		strings.write_string(&b, `{"v":1,"type":"ui.effect","kind":`)
		json_str(&b, e.kind)
		fmt.sbprintf(&b, `,"data":%s}`, e.json)
		emit(hs, "*", strings.to_string(b))
	}
	host_effects_clear(&hs.host)
}

@(private)
find_client :: proc(hs: ^Headless, id: string) -> int {
	for c, i in hs.clients do if c.id == id do return i
	return -1
}

// Handles one input line; what to send is appended to hs.out. False: a line it could not read.
headless_handle :: proc(hs: ^Headless, line: string) -> bool {
	h := &hs.host
	v, err := jg.parse_string(line, .JSON, true, context.temp_allocator)
	if err != nil do return false
	o, ok := v.(json.Object)
	if !ok do return false
	type, _ := o["type"].(json.String)
	client, _ := o["client"].(json.String)
	switch type {
	case "view.full", "view.delta":
		views, vok := o["views"].(json.Object)
		if !vok do return false
		if rev, rok := o["rev"].(json.Integer); rok && rev >= 0 do h.view_rev = u64(rev)
		if type == "view.full" {
			gone := make([dynamic]string, context.temp_allocator)
			for k in h.views do if k not_in views do append(&gone, k)
			for k in gone do host_set_view(h, k, "")
		}
		for k, x in views {
			text, merr := json.marshal(x, {}, context.temp_allocator)
			if merr != nil do return false
			host_set_view(h, k, string(text))
		}
		host_update(h)
	case "ui.subscribe":
		if api, aok := o["api"].(json.Integer); aok && api != uiir.API_REVISION {
			emit(hs, string(client), `{"v":1,"type":"ui.reset","why":"api_mismatch"}`)
			return true
		}
		profile := PROFILE_DESKTOP
		if pn, _ := o["profile"].(json.String); pn == "compact" do profile = PROFILE_COMPACT
		host_activate(h, profile)
		i := find_client(hs, string(client))
		if i < 0 {
			append(&hs.clients, Client{id = strings.clone(string(client), h.allocator)})
			i = len(hs.clients) - 1
		}
		c := &hs.clients[i]
		c.profile, c.sent, c.acked, c.waiting = profile, 0, 0, true // a full, whatever it has
	case "ui.ack":
		i := find_client(hs, string(client))
		if i < 0 do return true
		if g, gok := o["gen"].(json.Integer); gok && g >= 0 && u64(g) <= hs.clients[i].sent do hs.clients[i].acked = max(hs.clients[i].acked, u64(g))
	case "ui.unsubscribe":
		if i := find_client(hs, string(client)); i >= 0 {
			delete(hs.clients[i].id, h.allocator)
			ordered_remove(&hs.clients, i)
		}
	case "ui.event":
		i := find_client(hs, string(client))
		if i < 0 do return true
		node_s, _ := o["node"].(json.String)
		event, _ := o["event"].(json.String)
		id, iok := strconv.parse_u64_of_base(strings.trim_prefix(string(node_s), "0x"), 16)
		if !iok do return false
		args := ""
		if a, has := o["args"]; has {
			if text, merr := json.marshal(a, {}, context.temp_allocator); merr == nil do args = string(text)
		}
		host_event(h, hs.clients[i].profile, uiir.Node_Id(id), string(event), args)
		host_update(h)
	case:
		return false
	}
	headless_publish(hs)
	return true
}
