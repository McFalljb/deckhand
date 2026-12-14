package uilua

// Exercise the actual bundled routes and commands, including the compact profile.
import "core:fmt"
import "core:strings"
import "core:testing"
import "../uiir"

@(test)
waveb_bridge :: proc(t: ^testing.T) {
	pkg: Package
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	defer package_destroy(&pkg)
	package_seal(&pkg)
	for p in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		h: Host
		host_init(&h)
		defer host_destroy(&h)
		h.view_rev = 1
		for v in ([][2]string{
			{"workspaces", `{"selected":1,"items":[{"id":1,"label":"Harbor"},{"id":2,"label":"Chats"}],"machines":[{"no":2,"name":"Studio","status":"offline"}]}`},
			{"sessions", `{"open":[{"id":4,"project":1,"title":"Fix checkout","active_tab":10,"waiting":true},{"id":5,"project":1,"title":"Tests","working":true},{"id":6,"project":2,"title":"Plan"}],` +
				`"history":[{"id":"old","project_id":1,"title":"Previous","resume_id":"saved"},{"id":"missing","project_id":1,"gone":true}],` +
				`"chat_history":[{"id":"chat","project_id":2,"title":"Planning"},{"id":"lost","project_id":2,"gone":true}]}`},
			{"agents", `{"items":[{"session":4,"tab":10,"state":"idle","harness":"pi","waiting":true}]}`},
			{"notifications", `{"unread":2}`},
			{"usage", `{"totals":{"today":{"tokens":41,"cost":1.5},"week":{"tokens":52,"cost":2.75},"month":{"tokens":63,"cost":3}},"items":[{"source":"pi","status":"ok","provider":"Test","extra_spend":"extra usage $5","models":[{"model":"sample","week":{"tokens":37,"cost":1}}]}]}`},
			{"files", `{"outline_symbols":[{"name":"parse","line":11}]}`},
			{"window", `{"request":{"serial":1,"id":"peek_next_needing_you","tab":10},"default_flags":{"pi":"not for palette"}}`},
		}) {testing.expect(t, host_set_view(&h, v[0], v[1]), v[0])}
		if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
		host_activate(&h, p)
		tr := &h.profiles[p].tree
		check :: proc(t: ^testing.T, h: ^Host, p: u8) {
			tr := &h.profiles[p].tree
			testing.expect_value(t, uiir.uiir_check(tr), "")
			testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
			for a in tr.actions[1:] do if a.kind == 0 && a.id.len != 0 {
				cmd := uiir.str_get(tr, a.id)
				testing.expect(t, strings.contains(#load("../core/command_table.odin", string), fmt.tprintf(`{{type = %q`, cmd)), cmd)
			}
		}
		node :: proc(tr: ^uiir.Tree, key: string, from: u32 = 0) -> u32 {
			for i in 1 ..< u32(len(tr.nodes)) {
				if uiir.str_get(tr, tr.nodes[i].key) != key do continue
				if from == 0 do return i
				for j := tr.nodes[i].parent; j != 0; j = tr.nodes[j].parent do if j == from do return i
			}
			return 0
		}
		fire :: proc(t: ^testing.T, h: ^Host, p: u8, i: u32, event := "press", args := "") -> string {
			tr := &h.profiles[p].tree
			if !testing.expect(t, i != 0, "control present") do return ""
			host_effects_clear(h)
			ok, err := host_event(h, p, tr.nodes[i].id, event, args, tr.generation)
			testing.expect(t, ok, err)
			host_update(h)
			check(t, h, p)
			return len(h.effects) > 0 ? h.effects[len(h.effects)-1].json : ""
		}
		status :: proc(h: ^Host, json: string) {
			h.view_rev += 1
			host_set_view(h, "status", json)
			host_update(h)
		}
		for group, i in ([]string{"needs", "working", "ready"}) {
			card := node(tr, fmt.tprintf("card:%d", i+4), node(tr, group, node(tr, "deckhand.deck")))
			testing.expectf(t, card != 0 && node(tr, "open", card) != 0, "%s card", group)
		}
		if p == PROFILE_DESKTOP {
			for k in ([]string{"rail:left", "rail:right", "open:fleet", "open:bell", "counts", "view:working"}) do testing.expect(t, node(tr, k) != 0, k)
			side := node(tr, "deckhand.sidebar")
			testing.expect_value(t, fire(t, &h, p, node(tr, "sort", side)), "")
			testing.expect(t, node(tr, "sort_menu") != 0)
			fire(t, &h, p, node(tr, "sort_menu"), "toggle")
			testing.expect_value(t, fire(t, &h, p, node(tr, "machine:2"), "context"), "")
			for k in ([]string{"connect", "login", "page", "remove"}) do testing.expect(t, node(tr, k, node(tr, "machine_menu")) != 0, k)
			fire(t, &h, p, node(tr, "session:4", side), "context")
			menu := node(tr, "row_menu")
			testing.expect(t, menu != 0 && node(tr, "cancel", menu) == 0)
			for k in ([]string{"peek", "focus", "pin", "hide", "unread", "restart", "new", "rename_project", "close"}) do testing.expect(t, node(tr, k, menu) != 0, k)
			status(&h, `{"home_open":true}`)
			testing.expect(t, strings.contains(fire(t, &h, p, node(tr, "atlas", node(tr, "deckhand.bridge"))), `"open":false`))
			status(&h, `{"left_open":false}`)
			testing.expect(t, strings.contains(fire(t, &h, p, node(tr, "show_bridge")), `"left_open":true`))
		}
		status(&h, `{"focus_widget":"picker"}`)
		check(t, &h, p)
		for c in ([][4]string{{"old", "missing", "1", "saved"}, {"chat", "lost", "2", "chat"}}) {
			if c[0] == "chat" do fire(t, &h, p, node(tr, "chats", node(tr, "deckhand.picker")))
			gone := node(tr, fmt.tprintf("resume:%s", c[1]))
			testing.expect(t, gone != 0 && .Disabled in tr.nodes[gone].flags && tr.nodes[gone].events[.Press] == 0, "gone is inert")
			e := fire(t, &h, p, node(tr, fmt.tprintf("resume:%s", c[0])))
			for w in ([]string{`"action":"open_session"`, fmt.tprintf(`"project_id":%s`, c[2]), fmt.tprintf(`"pi_session_id":%q`, c[3])}) do testing.expectf(t, strings.contains(e, w), "%s: %s", w, e)
		}
		status(&h, `{"focus_widget":"fleet"}`)
		if p == PROFILE_DESKTOP {
			peek := tr.nodes[node(tr, "peek_view")]
			testing.expect(t, .Mirror in peek.flags && peek.surface.view == 10)
		}
		status(&h, `{"focus_widget":"palette","active_tab":18}`)
		check(t, &h, p)
		for k in ([]string{"quick:instructions", "quick:library", "quick:new", "quick:dock", "quick:inbox", "quick:bridge", "quick:crew", "quick:log", "quick:settings", "quick:folder", "quick:jobs", "quick:tools", "quick:deck"}) do testing.expect(t, node(tr, k) != 0, k)
		testing.expect_value(t, uiir.str_get(tr, tr.nodes[node(tr, "hint", node(tr, "deckhand.palette"))].text), "↑ ↓ Navigate   ↵ Open   Esc Close")
		for n in tr.nodes do testing.expect(t, !strings.contains(uiir.str_get(tr, n.text), "not for palette"))
		for q in ([]string{"@par", ":11"}) {
			fire(t, &h, p, node(tr, "query"), "change", fmt.tprintf(`{{"value":%q}}`, q))
			e := fire(t, &h, p, node(tr, "query"), "submit")
			testing.expectf(t, strings.contains(e, `"action":"goto"`) && strings.contains(e, `"line":11`) && strings.contains(e, `"tab_id":18`), "%s", e)
		}
		status(&h, `{"focus_widget":"usage"}`)
		for c in ([][2]string{{"today", "41 tokens · $1.50"}, {"week", "52 tokens · $2.75"}, {"month", "63 tokens · $3.00"}}) {
			button := node(tr, fmt.tprintf("period:%s", c[0]))
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[node(tr, "total", button)].text), c[1])
			fire(t, &h, p, button)
			if c[0] == "week" do testing.expect_value(t, uiir.str_get(tr, tr.nodes[node(tr, "amount", node(tr, "model:1"))].text), "37 tokens · $1.00")
		}
		host_set_view(&h, "window", `{"request":{"id":"new_codex_tab_flags","serial":2}}`)
		status(&h, `{"focus_widget":"picker","current_session":4}`)
		fire(t, &h, p, node(tr, "flags"), "change", `{"value":"--model 'two words'"}`)
		e := fire(t, &h, p, node(tr, "start", node(tr, "deckhand.picker")))
		for w in ([]string{`"action":"new_claude_tab"`, `"harness":"codex"`, `"session":4`, `"args":["--model","two words"]`}) do testing.expectf(t, strings.contains(e, w), "%s: %s", w, e)
	}
}
