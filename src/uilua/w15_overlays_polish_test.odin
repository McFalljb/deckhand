package uilua

// Exercise the bundled overlays through the actual focus route, including the empty desk.
// Enter must agree with the highlighted result even when the first match cannot run.
import "core:fmt"
import "core:strings"
import "core:testing"
import "../uiir"

@(test)
w15_overlays_polish :: proc(t: ^testing.T) {
	pkg: Package
	testing.expect_value(t, package_read_bundled(&pkg, UI_DIR), "")
	defer package_destroy(&pkg)
	package_seal(&pkg)
	for profile in ([]u8{PROFILE_DESKTOP, PROFILE_COMPACT}) {
		h: Host
		host_init(&h)
		defer host_destroy(&h)
		h.view_rev = 1
		for v in ([][2]string{
			{"workspaces", `{"selected":1,"items":[{"id":1,"label":"Harbor","cwd":"~/code/harbor","repo":true},{"id":2,"label":"Chats"},{"id":6,"label":"Conversations","group":"chats"},` +
				`{"id":3,"label":"Home","cwd":"~"},{"id":4,"label":"Home alias","cwd":"/Users/test"},{"id":5,"label":"Parent","cwd":"~/notes/.."}],` +
				`"machines":[{"no":3,"name":"Builder","status":"offline"}]}`},
			{"actions", `{"live":true,"items":[{"id":"chat_instructions","title":"Chat instructions for new sessions","enabled":false},{"id":"new_chat","title":"New chat","enabled":true},{"id":"new_menu","title":"New…","shortcut":"⌘N","enabled":true}]}`},
			{"window", `{"setup":{"suggested":"~/Notes","harnesses":[{"id":"pi","name":"pi","installed":true}]}}`},
			{"notifications", `{"unread":1,"items":[{"id":9,"kind":"waiting","title":"Choose a branch","place":"Harbor","tab":12}]}`},
			{"usage", `{"items":[{"source":"claude","label":"work","plan":"Max","via":"status_line","read_at":100,"bars":[{"name":"","known":true,"used":82,"window_mins":300,"resets_at":3700},{"name":"Opus","known":true,"used":98,"passed":true,"resets_at":200}]},{"source":"codex","status":"no_limits"}]}`},
		}) {
			testing.expect(t, host_set_view(&h, v[0], v[1]), v[0])
		}
		if !testing.expectf(t, host_reload(&h, &pkg), "%v", h.diags[:]) do return
		host_activate(&h, profile)
		tr := &h.profiles[profile].tree
		lookup :: proc(tr: ^uiir.Tree, component, key: string) -> u32 {
			for i in 1 ..< u32(len(tr.nodes)) {
				if uiir.str_get(tr, tr.nodes[i].key) != key do continue
				for j := tr.nodes[i].parent; j != 0; j = tr.nodes[j].parent {
					if uiir.str_get(tr, tr.nodes[j].key) == component do return i
				}
			}
			return 0
		}
		fire :: proc(t: ^testing.T, h: ^Host, profile: u8, comp, key, event: string, args := "") {
			tr := &h.profiles[profile].tree
			i := lookup(tr, comp, key)
			if !testing.expectf(t, i != 0, "%s/%s in profile %d", comp, key, profile) do return
			host_effects_clear(h)
			ok, why := host_event(h, profile, tr.nodes[i].id, event, args, tr.generation)
			testing.expect(t, ok, why)
			host_update(h)
		}
		for id in ([]string{"welcome", "palette", "picker", "setup", "fleet", "notifications", "usage"}) {
			comp := fmt.tprintf("deckhand.%s", id)
			h.view_rev += 1
			host_set_view(&h, "status", fmt.tprintf(`{{"focus_widget":%q}}`, id == "welcome" ? "" : id))
			host_update(&h)
			// uiir_check rejects duplicate node IDs (derived from provider, parent and key).
			testing.expect_value(t, uiir.uiir_check(tr), "")
			for a in tr.actions[1:] {
				if a.kind != 0 || a.id.len == 0 do continue
				cmd := uiir.str_get(tr, a.id)
				testing.expect(t, strings.contains(#load("../core/command_table.odin", string), fmt.tprintf(`{{type = %q`, cmd)), cmd)
			}
			if id == "welcome" || id == "setup" {
				if id == "setup" {
					host_set_view(&h, "sessions", `{}`)
					host_update(&h)
				}
				tiles := 0
				for n in tr.nodes do if n.kind == .Icon && uiir.str_get(tr, n.icon) == "deckhand" {
					tiles += 1
					testing.expect(t, n.style.fg == 0 && n.layout.w.v == 64 && n.layout.h.v == 64)
					testing.expect_value(t, n.id, tr.nodes[lookup(tr, comp, "icon")].id)
				}
				testing.expectf(t, tiles == 1, "%s: one full-colour Deckhand tile, got %d", id, tiles)
			}
			key, event, want := "", "press", ""
			switch id {
			case "welcome":
				testing.expect(t, lookup(tr, comp, "shortcuts") == 0, "one launch surface without a second row of shortcuts")
				testing.expect(t, lookup(tr, comp, "brand") != 0)
				for k in ([]string{"folder", "open_folder", "new_chat", "docks"}) do testing.expect(t, lookup(tr, comp, k) == 0, k)
				testing.expect_value(t, uiir.str_get(tr, tr.nodes[lookup(tr, comp, "new")].sem.label), "New session")
				key, want = "new", `"widget":"picker:new_session"`
			case "palette":
				testing.expect(t, .Selected in tr.nodes[lookup(tr, comp, "quick:instructions")].flags, "first curated destination")
				fire(t, &h, profile, comp, "query", "change", `{"value":"ncht"}`)
				testing.expect(t, .Selected in tr.nodes[lookup(tr, comp, "action:new_chat")].flags, "scattered letters find New chat")
				fire(t, &h, profile, comp, "query", "change", `{"value":"chat n"}`)
				testing.expect(t, tr.nodes[lookup(tr, comp, "results")].first_child == lookup(tr, comp, "action:chat_instructions"), "disabled prefix match ranks ahead of New chat")
				testing.expect(t, .Selected in tr.nodes[lookup(tr, comp, "action:new_chat")].flags, "first enabled action")
				fire(t, &h, profile, comp, "query", "submit")
				testing.expectf(t, len(h.effects) > 0 && strings.contains(h.effects[len(h.effects)-1].json, `"action":"new_chat"`), "%v", h.effects[:])
				// Reopening an empty palette leads with the last action, not a saved query or command.
				host_set_view(&h, "status", `{}`)
				host_update(&h)
				host_set_view(&h, "status", `{"focus_widget":"palette"}`)
				host_update(&h)
				first := tr.nodes[lookup(tr, comp, "results")].first_child
				testing.expect_value(t, uiir.str_get(tr, tr.nodes[first].key), "action:new_chat")
				testing.expect(t, .Selected in tr.nodes[first].flags)
				testing.expect_value(t, uiir.uiir_check(tr), "")
				fire(t, &h, profile, comp, "connect:3", "press")
				testing.expect(t, len(h.effects) > 0 && strings.contains(h.effects[len(h.effects)-1].json, `"action":"machine_connect","args":{"no":3}`))
				fire(t, &h, profile, comp, "quick:library", "press")
				host_set_view(&h, "status", `{}`)
				host_update(&h)
				host_set_view(&h, "status", `{"focus_widget":"palette"}`)
				host_update(&h)
				first = tr.nodes[lookup(tr, comp, "results")].first_child
				testing.expect_value(t, uiir.str_get(tr, tr.nodes[first].key), "quick:library")
				testing.expect_value(t, uiir.str_get(tr, tr.nodes[tr.nodes[first].next_sibling].key), "action:new_chat")
				h.view_rev += 1
				host_set_view(&h, "sessions", `{"open":[{"id":7,"project":1,"title":"Fix login","shown_at":3},{"id":8,"project":6,"title":"Chat about logs","shown_at":9}],"history":[{"id":"old","title":"Past","project_id":1,"updated_ts":4}]}`)
				host_set_view(&h, "library", `{"history":[{"id":"new","title":"Recent notes","project_id":6,"updated_ts":8}]}`)
				host_update(&h)
				first = tr.nodes[lookup(tr, comp, "results")].first_child
				for k in ([]string{"quick:library", "action:new_chat", "session:8", "session:7", "session:new", "session:old"}) {
					testing.expect_value(t, uiir.str_get(tr, tr.nodes[first].key), k)
					first = tr.nodes[first].next_sibling
				}
				fire(t, &h, profile, comp, "query", "change", `{"value":"rcnt nts"}`)
				testing.expect(t, .Selected in tr.nodes[lookup(tr, comp, "session:new")].flags, "fuzzy indexed chat")
				fire(t, &h, profile, comp, "query", "change", `{"value":"harbor"}`)
				testing.expect(t, .Selected in tr.nodes[lookup(tr, comp, "project:1")].flags, "project beats session detail")
				key, event, want = "query", "submit", `"action":"select_project"`
			case "picker":
				testing.expect_value(t, uiir.str_get(tr, tr.nodes[lookup(tr, "project:1", "tile")].text), "HA")
				testing.expect(t, .Selected in tr.nodes[lookup(tr, comp, "project:1")].flags, "selected project")
				testing.expect(t, lookup(tr, comp, "project:6") == 0, "Chats is not a project, even with no history")
				fire(t, &h, profile, comp, "filter", "change", `{"value":"chats"}`)
				testing.expect(t, lookup(tr, comp, "project:1") == 0, "filter narrows projects")
				key, event, want = "filter", "submit", `"project_id":2`
			case "setup":
				testing.expect(t, lookup(tr, "deckhand.welcome", "card") == 0, "Setup replaces Welcome")
				testing.expect(t, lookup(tr, comp, "pick") == 0, "no safe alternative to the detected folder")
				// After editing the field, Pick can restore the detected path but must not
				// suggest the repo, home, or an unrequested ~/Documents.
				fire(t, &h, profile, comp, "folder", "change", `{"value":"~/Draft"}`)
				fire(t, &h, profile, comp, "pick", "press")
				paths := lookup(tr, comp, "paths")
				count := 0
				for i := tr.nodes[paths].first_child; i != 0; i = tr.nodes[i].next_sibling {
					testing.expect_value(t, uiir.str_get(tr, tr.nodes[i].sem.label), "~/Notes")
					count += 1
				}
				testing.expect_value(t, count, 1)
				key, event, want = "folder", "submit", `"action":"setup_done"`
			case "fleet":
				testing.expect(t, tr.nodes[lookup(tr, comp, "machines")].kind != .Scroll && tr.nodes[lookup(tr, comp, "body")].kind == .Scroll, "Fleet scrolls as one list")
				testing.expect(t, .Wrap not_in tr.nodes[lookup(tr, comp, "machine:3")].flags && lookup(tr, "machine:3", "open") != 0, "offline row keeps the action rail")
				key, want = "connect", `"action":"machine_connect"`
				testing.expect_value(t, uiir.str_get(tr, tr.nodes[lookup(tr, comp, key)].sem.label), "Reconnect")
			case "notifications":
				for c in ([][2]string{{"read_all", `"action":"notifications_mark_read","args":{"all":true}`}, {"clear", `"action":"notifications_clear"`}}) {
					fire(t, &h, profile, comp, "more", "press")
					fire(t, &h, profile, comp, c[0], "press")
					testing.expect(t, len(h.effects) == 1 && strings.contains(h.effects[0].json, c[1]), c[0])
				}
				key, want = "n:9", `"action":"focus_tab"`
				group := tr.nodes[tr.nodes[lookup(tr, comp, key)].parent].kind
				testing.expect(t, group == .Menu || group == .Focus_Group, "arrow navigation between notifications")
			case "usage":
				reset := uiir.str_get(tr, tr.nodes[lookup(tr, comp, "reset")].text)
				// Unix 3700 is Thursday 01:01 UTC, not "Resets in 1h" from the stale reading.
				testing.expect(t, strings.contains(reset, "Thu 01:01 UTC") && !strings.contains(reset, "Resets in"), reset)
				testing.expect_value(t, uiir.str_get(tr, tr.nodes[lookup(tr, comp, "used")].text), "82%")
				testing.expect_value(t, uiir.str_get(tr, tr.nodes[lookup(tr, "account:1", "source")].text), "Claude status line")
				testing.expect_value(t, uiir.str_get(tr, tr.nodes[lookup(tr, "bar:2", "used")].text), "No new data")
				testing.expect(t, lookup(tr, "bar:2", "fill") == 0, "a passed reset hides the old share")
				testing.expect_value(t, uiir.str_get(tr, tr.nodes[lookup(tr, "account:2", "status")].text), "No plan limits (API key)")
				key, want = "refresh", `"action":"refresh_usage"`
			}
			title := uiir.str_get(tr, tr.nodes[lookup(tr, comp, "title")].text)
			testing.expect(t, title != "Inbox" && title != "Machines" && title != "Account limits" && title != "Coding agent", title)
			fire(t, &h, profile, comp, key, event)
			if id == "notifications" {
				testing.expect(t, len(h.effects) == 3 && strings.contains(h.effects[0].json, `"action":"notifications_mark_read","args":{"id":9}`) && strings.contains(h.effects[1].json, `"widget":""`), "read just that notice and close before jumping")
			}
			if id == "picker" {
				testing.expectf(t, len(h.effects) == 1 && strings.contains(h.effects[0].json, `"action":"select_project"`), "Enter selects a project named Chats, never starts a chat: %v", h.effects[:])
			}
			testing.expectf(t, len(h.effects) > 0 && strings.contains(h.effects[len(h.effects)-1].json, want), "%s: %v", id, h.effects[:])
		}
		testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
	}
}
