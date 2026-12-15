package uilua

// The headless UI host's line protocol (tools/deckhand-ui-host; W01 §3.4, §4.1): JSON lines in
// from the core's ui_supervisor.odin, lines out "<client>\t<message>" (the core relays the
// message to that client verbatim; client "*" is the core's own: effects, diagnostics).
//
// In:
//   {"type":"view.full","rev":N,"views":{"<selector>":<json>,…}}   every selector (others dropped)
//   {"type":"view.delta","rev":N,"views":{"<selector>":<json>|null,…}}
//   {"type":"config.theme","look":"deckhand.warm","light":true}       the user's look changed
//   {"type":"ui.subscribe","client":"c","root":"deckhand.root","profile":"desktop"|"compact","have":G,"api":1}
//   {"type":"ui.event","client":"c","ticket":N,"gen":G,"node":"0x…","event":"press","args":{…}}
//   {"type":"ui.ack","client":"c","gen":G}
//   {"type":"ui.unsubscribe","client":"c"}
// Out, per client: ui.full (on subscribe, or when a patch cannot say it), ui.patch (base = the
// client's generation), ui.reset; at most UI_CREDIT unacked generations in flight per client
// (past that the client waits, then gets a ui.full of where things are). A ui.full over
// FULL_MAX (the core's line limit) is a ui.reset{why:"too_large"} instead, and the client is
// dropped until it subscribes again. A ui.event names the generation it was made on (gen):
// host_event refuses a stale one. A core-issued ticket gets one private ui.effect batch (even
// when empty), before any resulting tree update. Its identity is the committed node's, never
// a field in an event or in Lua's effect data.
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
FULL_MAX :: 8 * 1024 * 1024 - 4096 // a line, client id included: under the core's UI_HOST_LINE_MAX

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
	hs.host.local_window = false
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
	for i := 0; i < len(hs.clients); i += 1 {
		c := &hs.clients[i]
		pr := &hs.host.profiles[c.profile]
		if !pr.has || c.sent == pr.gen do continue
		if c.sent - c.acked >= UI_CREDIT {
			c.waiting = true
			continue
		}
		msg := c.waiting ? "" : profile_patch(&hs.host, c.profile, c.sent)
		if msg == "" do msg = uiir.encode_full(&pr.tree, context.temp_allocator)
		if len(c.id) + 1 + len(msg) > FULL_MAX {
			emit(hs, c.id, `{"v":1,"type":"ui.reset","why":"too_large"}`)
			delete(c.id, hs.host.allocator)
			ordered_remove(&hs.clients, i)
			i -= 1
			continue
		}
		emit(hs, c.id, msg)
		c.sent, c.waiting = pr.gen, false
	}
	headless_effects_emit(hs) // not from an event: no ticket, never runnable
}

@(private)
headless_effects_emit :: proc(hs: ^Headless, ticket: json.Integer = 0, client := "", provider := "", trust := "") {
	if len(hs.host.effects) == 0 && ticket == 0 do return
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"v":1,"type":"ui.effect","ticket":%d,"client":`, ticket)
	json_str(&b, client)
	strings.write_string(&b, `,"provider":`)
	json_str(&b, provider)
	strings.write_string(&b, `,"trust":`)
	json_str(&b, trust)
	prefix := strings.builder_len(b)
	strings.write_string(&b, `,"effects":[`)
	for e, i in hs.host.effects {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"kind":`)
		json_str(&b, e.kind)
		fmt.sbprintf(&b, `,"data":%s}}`, e.json)
		if strings.builder_len(b) + 4 > FULL_MAX {
			// The ticket is single-use. Reject the whole batch instead of running a prefix.
			resize(&b.buf, prefix)
			strings.write_string(&b, `,"overflow":true,"effects":[`)
			break
		}
	}
	strings.write_string(&b, "]}")
	emit(hs, "*", strings.to_string(b))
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
	case "config.theme":
		look, _ := o["look"].(json.String)
		light, _ := o["light"].(json.Boolean)
		if (look != "" && string(look) != h.look) || bool(light) != h.light {
			if look != "" {
				delete(h.look, h.allocator)
				h.look = strings.clone(string(look), h.allocator)
			}
			h.light = bool(light)
			if h.has_pkg do host_reload(h, nil) // the theme resolves with the generation
		}
	case "ui.subscribe":
		if api, aok := o["api"].(json.Integer); aok && api != uiir.API_REVISION {
			emit(hs, string(client), `{"v":1,"type":"ui.reset","why":"api_mismatch"}`)
			return true
		}
		profile := PROFILE_DESKTOP
		if pn, _ := o["profile"].(json.String); pn == "compact" do profile = PROFILE_COMPACT
		if root, rok := o["root"].(json.String); rok && root != "" && string(root) != h.root {
			if h.cur != nil && resolve(h, h.cur, string(root)) != nil {
				delete(h.root, h.allocator)
				h.root = strings.clone(string(root), h.allocator)
				mark_all_dirty(h.cur)
				host_update(h)
			} else {
				host_diag(&h.diags, "", string(root), "", 0, DIAG_WARN, fmt.tprintf("ui.subscribe: no root component %s", root))
			}
		}
		if viewport, ok := o["viewport"].(json.Object); ok && profile == PROFILE_DESKTOP {
			height := viewport["h"].(json.Integer) or_else 0
			if width, has := viewport["w"].(json.Integer); has && width > 0 && host_set_width(h, int(width), int(height)) do host_update(h)
		}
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
		gen, gok := o["gen"].(json.Integer)
		if !gok || gen <= 0 do return true // which tree it was made on is unknown: refused
		id, iok := strconv.parse_u64_of_base(strings.trim_prefix(string(node_s), "0x"), 16)
		if !iok do return false
		args := ""
		if a, has := o["args"]; has {
			if text, merr := json.marshal(a, {}, context.temp_allocator); merr == nil do args = string(text)
		}
		headless_effects_emit(hs) // nothing pending may inherit this press
		profile := hs.clients[i].profile
		ticket := o["ticket"].(json.Integer) or_else 0
		if accepted, _ := host_event(h, profile, uiir.Node_Id(id), string(event), args, u64(gen)); accepted {
			tree := &h.profiles[profile].tree
			provider := tree.providers[tree.nodes[node_index(tree, uiir.Node_Id(id))].provider]
			headless_effects_emit(hs, ticket, string(client), uiir.str_get(tree, provider.id), uiir.TRUST_NAMES[provider.trust])
		} else {
			// A failed handler may already have dispatched. Never run its partial effects.
			headless_effects_emit(hs, ticket, string(client))
		}
		host_update(h)
	case:
		return false
	}
	headless_publish(hs)
	return true
}
