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
			{"workspaces", `{"selected":1,"items":[{"id":1,"label":"Harbor","cwd":"/src/harbor"},{"id":2,"label":"Chats"}],"machines":[{"no":3,"name":"Builder","status":"offline"}]}`},
			{"actions", `{"live":true,"items":[{"id":"close_tab","title":"Close tab","enabled":false},{"id":"new_chat","title":"New chat","shortcut":"⌘N","enabled":true}]}`},
			{"window", `{"setup":{"suggested":"~/Notes","harnesses":[{"id":"pi","name":"pi","installed":true}]}}`},
			{"notifications", `{"unread":1,"items":[{"id":9,"kind":"waiting","title":"Choose a branch","place":"Harbor","tab":12}]}`},
			{"usage", `{"items":[{"source":"claude","label":"work","plan":"Max","read_at":100,"bars":[{"name":"","known":true,"used":82,"window_mins":300,"resets_at":3700}]}]}`},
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
			key, event, want := "", "press", ""
			switch id {
			case "welcome": key, want = "new", `"widget":"picker"`
			case "palette":
				testing.expect(t, .Selected in tr.nodes[lookup(tr, comp, "action:new_chat")].flags, "first enabled action")
				key, event, want = "query", "submit", `"action":"new_chat"`
			case "picker":
				testing.expect(t, .Selected in tr.nodes[lookup(tr, comp, "project:1")].flags, "selected project")
				field := lookup(tr, comp, "filter")
				ok, why := host_event(&h, profile, tr.nodes[field].id, "change", `{"value":"chats"}`, tr.generation)
				testing.expect(t, ok, why)
				host_update(&h)
				testing.expect(t, lookup(tr, comp, "project:1") == 0, "filter narrows projects")
				key, event, want = "filter", "submit", `"project_id":2`
			case "setup": key, event, want = "folder", "submit", `"action":"setup_done"`
			case "fleet": key, want = "connect", `"action":"machine_connect"`
			case "notifications": key, want = "n:9", `"action":"focus_tab"`
			case "usage":
				testing.expect_value(t, uiir.str_get(tr, tr.nodes[lookup(tr, comp, "used")].text), "82%")
				key, want = "refresh", `"action":"refresh_usage"`
			}
			i := lookup(tr, comp, key)
			if !testing.expectf(t, i != 0, "%s/%s in profile %d", comp, key, profile) do continue
			host_effects_clear(&h)
			ok, why := host_event(&h, profile, tr.nodes[i].id, event, "", tr.generation)
			testing.expect(t, ok, why)
			testing.expectf(t, len(h.effects) > 0 && strings.contains(h.effects[len(h.effects)-1].json, want), "%s: %v", id, h.effects[:])
		}
		testing.expectf(t, len(h.diags) == 0, "%v", h.diags[:])
	}
}
