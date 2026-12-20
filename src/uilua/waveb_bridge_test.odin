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
			{"workspaces", `{"selected":1,"can_forget_missing":true,"items":[{"id":3,"label":"Beacon","pinned":true},{"id":1,"label":"Harbor"},{"id":2,"group":"chats","label":"Chats","cwd":"/Users/test/Deckhand/chats"}],"machines":[{"no":2,"name":"Studio","status":"offline"}]}`},
			{"sessions", `{"open":[{"id":4,"project":1,"title":"Fix checkout","active_tab":10,"waiting":true},{"id":5,"project":1,"title":"Tests","working":true},{"id":6,"project":2,"title":"Plan"}],` +
				`"history":[{"id":"old","project_id":1,"title":"Previous","resume_id":"saved"},{"id":"missing","project_id":1,"gone":true},{"id":"other","project_id":3,"title":"Release plan","harness":"codex"}],` +
				`"chat_history":[{"id":"chat","project_id":2,"title":"Planning","harness":"codex"},{"id":"lost","project_id":2,"gone":true}]}`},
			{"agents", `{"items":[{"session":4,"tab":10,"state":"idle","harness":"pi","waiting":true,"fleet_rank":1}]}`},
			{"notifications", `{"unread":2}`},
			{"usage", `{"totals":{"today":{"tokens":41,"cost":1.5},"week":{"tokens":52,"cost":2.75},"month":{"tokens":63,"cost":3}},"items":[{"source":"pi","status":"ok","provider":"Test","extra_spend":"extra usage $5","models":[{"model":"sample","week":{"tokens":37,"cost":1}}]}]}`},
			{"files", `{"outline_symbols":[{"name":"parse","line":11}]}`},
			{"tabs", `{"items":[{"id":10,"kind":"pi"},{"id":18,"kind":"editor"}]}`},
			{"window", `{"default_flags":{"pi":"not for palette"}}`},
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
		if p == PROFILE_DESKTOP {
			for group, i in ([]string{"needs", "working", "ready"}) {
				card := node(tr, fmt.tprintf("card:%d", i+4), node(tr, group, node(tr, "deckhand.deck")))
				testing.expectf(t, card != 0 && node(tr, "open", card) != 0, "%s card", group)
			}
		} else {
			home := node(tr, "deckhand.compact_home")
			testing.expect(t, home != 0, "compact home rendered")
			testing.expect(t, node(tr, "ticket:4", node(tr, "section:needs_you", home)) != 0, "needs you ticket")
			testing.expect(t, node(tr, "working:5", node(tr, "section:working", home)) != 0, "working row")
			testing.expect(t, node(tr, "done:6", node(tr, "section:done", home)) != 0, "finished row")
		}
		if p == PROFILE_DESKTOP {
			for k in ([]string{"rail:left", "rail:right", "open:bell", "filters_more"}) do testing.expect(t, node(tr, k) != 0, k)
			// The two sides of the outer split must keep the same share as the Inspector toggles.
			weights :: proc(tr: ^uiir.Tree) -> [2]f32 {
				left := tr.nodes[node(tr, "rail:left")].first_child
				return {tr.nodes[left].layout.w.v, tr.nodes[tr.nodes[left].next_sibling].layout.w.v}
			}
			shown := weights(tr)
			status(&h, `{"right_open":false}`)
			hidden := weights(tr)
			testing.expect(t, shown[0] > 0 && shown[1] > 0 && shown[0]*hidden[1] == shown[1]*hidden[0], "stable Bridge width")
			status(&h, `{}`)
			side := node(tr, "deckhand.sidebar")
			testing.expect_value(t, fire(t, &h, p, node(tr, "sort", side)), "")
			testing.expect(t, node(tr, "sort_menu") != 0)
			fire(t, &h, p, node(tr, "sort_menu"), "toggle")
			testing.expect_value(t, fire(t, &h, p, node(tr, "machine:2"), "context"), "")
			for k in ([]string{"connect", "login", "page", "remove"}) do testing.expect(t, node(tr, k, node(tr, "machine_menu")) != 0, k)
			fire(t, &h, p, node(tr, "session:4", side), "context")
			menu := node(tr, "row_menu")
			testing.expect(t, menu != 0 && node(tr, "cancel", menu) == 0)
			focus := fire(t, &h, p, node(tr, "focus", menu))
			testing.expect(t, strings.contains(focus, `"action":"focus_session","args":{"session":4}`) && node(tr, "row_menu") == 0)
			// The core owns focus. An external Escape sends no component intent.
			entries := 0
			for round in 0 ..< 3 {
				for link in ([][2]string{{"open:projects", "Projects"}, {"open:chats", "Chats"}, {"open:picker", "New session"}}) {
					e := fire(t, &h, p, node(tr, link[0]))
					if link[0] == "open:picker" {
						testing.expect(t, strings.contains(e, `"widget":"picker:new"`))
						status(&h, `{"focus_widget":"picker","focus_target":"new"}`)
						// New session now includes choosing a project.
						e = fire(t, &h, p, node(tr, "current", node(tr, "new_menu")))
					}
					testing.expectf(t, strings.contains(e, `"action":"set_focus"`) && strings.contains(e, link[0] == "open:picker" ? `"widget":"picker:new_session"` : `"widget":"picker"`), "%s takes focus: %s", link[0], e)
					status(&h, link[0] == "open:picker" ? `{"focus_widget":"picker","focus_target":"new_session"}` : `{"focus_widget":"picker"}`)
					header := node(tr, "deckhand.chats")
					if link[1] != "Chats" {
						header = node(tr, "library", node(tr, "deckhand.projects"))
						list := node(tr, "list", node(tr, "projects", node(tr, "deckhand.picker")))
						testing.expect_value(t, uiir.str_get(tr, tr.nodes[tr.nodes[list].first_child].key), "row:1")
						fire(t, &h, p, node(tr, "project:1"))
					} else {
						testing.expect_value(t, uiir.str_get(tr, tr.nodes[node(tr, "folder", node(tr, "deckhand.chats"))].text), "~/Deckhand/chats")
						fire(t, &h, p, node(tr, "query", node(tr, "deckhand.chats")), "change", `{"value":"test"}`)
					}
					testing.expect_value(t, uiir.str_get(tr, tr.nodes[header].text), link[1])
					status(&h, `{"focus_widget":""}`)
					testing.expect(t, node(tr, "deckhand.picker") == 0 && node(tr, "deckhand.chats") == 0, "Escape closed the library")
				}
				if round == 0 do entries = len(h.state_store)
				testing.expect_value(t, len(h.state_store), entries)
			}
			status(&h, `{"home_open":true}`)
			testing.expect(t, strings.contains(fire(t, &h, p, node(tr, "atlas", node(tr, "deckhand.bridge"))), `"open":false`))
			status(&h, `{"left_open":false}`)
			testing.expect(t, strings.contains(fire(t, &h, p, node(tr, "show_bridge")), `"left_open":true`))
		}
		status(&h, `{"focus_widget":"picker"}`)
		check(t, &h, p)
		forget := node(tr, "forget", node(tr, "footer", node(tr, "deckhand.projects")))
		testing.expect(t, strings.contains(fire(t, &h, p, forget), `"action":"projects_forget_missing"`))
		for c in ([][4]string{{"old", "missing", "1", "saved"}, {"chat", "lost", "2", "chat"}}) {
			if c[0] == "chat" {
				e := fire(t, &h, p, node(tr, "chats", node(tr, "footer", node(tr, "deckhand.projects"))))
				testing.expect(t, strings.contains(e, `"widget":"picker:chats"`), "Chats opens its own picker")
				status(&h, `{"focus_widget":"picker","focus_target":"chats"}`)
				fire(t, &h, p, node(tr, "sort", node(tr, "deckhand.chats")))
				e = fire(t, &h, p, node(tr, "name", node(tr, "chat_sort")))
				testing.expect(t, strings.contains(e, `"action":"set_sort","args":{"by":"name","section":"chats"}`), e)
				// The same two conversations trade places when the core changes sort.
				before := strings.clone(h.views["sessions"].json, context.temp_allocator)
				for by in ([]string{"recent", "name", "created", "attention"}) {
					host_set_view(&h, "sessions", fmt.tprintf(`{{"chat_sort":"%s","open":[{{"id":6,"project":2,"title":"Roadmap","shown_at":20}},{{"id":7,"project":2,"title":"Archive","shown_at":10,"waiting":true}}],"chat_history":[{{"id":"chat","project_id":2,"title":"Planning","harness":"codex"}},{{"id":"lost","project_id":2,"gone":true}}]}}`, by))
					status(&h, `{"focus_widget":"picker","focus_target":"chats"}`)
					chats := node(tr, "deckhand.chats")
					first, second := node(tr, "open:6", chats), node(tr, "open:7", chats)
					testing.expectf(t, first > 0 && second > 0 && (first < second) == (by == "recent"), "chats ordered by %s", by)
				}
				host_set_view(&h, "sessions", before)
				status(&h, `{"focus_widget":"picker","focus_target":"chats"}`)
				query := node(tr, "query", node(tr, "deckhand.chats"))
				fire(t, &h, p, query, "change", `{"value":"codex plan"}`)
				testing.expect(t, node(tr, "open:6") == 0 && node(tr, "resume:chat") != 0, "chat title and harness search")
				e = fire(t, &h, p, query, "submit")
				testing.expect(t, strings.contains(e, `"pi_session_id":"chat"`), e)
				fire(t, &h, p, query, "change", `{"value":""}`)
			}
			gone := node(tr, fmt.tprintf("resume:%s", c[1]))
			testing.expect(t, gone != 0 && .Disabled in tr.nodes[gone].flags && tr.nodes[gone].events[.Press] == 0, "gone is inert")
			e := fire(t, &h, p, node(tr, fmt.tprintf("resume:%s", c[0])))
			for w in ([]string{`"action":"open_session"`, fmt.tprintf(`"project_id":%s`, c[2]), fmt.tprintf(`"pi_session_id":%q`, c[3])}) do testing.expectf(t, strings.contains(e, w), "%s: %s", w, e)
		}
		status(&h, `{"focus_widget":""}`)
		host_set_view(&h, "window", `{"request":{"serial":1,"id":"peek_next_needing_you","tab":10},"default_flags":{"pi":"not for palette"}}`)
		status(&h, `{"focus_widget":"fleet"}`)
		if p == PROFILE_DESKTOP {
			peek := tr.nodes[node(tr, "peek_view")]
			testing.expect(t, .Mirror in peek.flags && peek.surface.view == 10)
			status(&h, `{"focus_widget":""}`)
			testing.expect(t, host_reload(&h, nil))
			status(&h, `{"focus_widget":"fleet"}`)
			testing.expect(t, node(tr, "peek_view") == 0, "Escape consumes Fleet Peek")
		}
		status(&h, `{"focus_widget":"palette","active_tab":10}`)
		check(t, &h, p)
		for k in ([]string{"quick:instructions", "quick:library", "quick:new_menu", "quick:inbox", "quick:bridge", "quick:crew", "quick:log", "quick:settings", "quick:jobs", "quick:tools", "quick:deck"}) do testing.expect(t, node(tr, k) != 0, k)
		testing.expect_value(t, uiir.str_get(tr, tr.nodes[node(tr, "hint", node(tr, "deckhand.palette"))].text), p == PROFILE_COMPACT ? "Tap a result to open it." : "↑ ↓ Navigate   ↵ Open   Esc Close")
		for n in tr.nodes do testing.expect(t, !strings.contains(uiir.str_get(tr, n.text), "not for palette"))
		testing.expect(t, node(tr, "project:2", node(tr, "deckhand.palette")) == 0, "no Select Project for Chats")
		fire(t, &h, p, node(tr, "query"), "change", `{"value":"beacon release"}`)
		resume := fire(t, &h, p, node(tr, "query"), "submit")
		testing.expect(t, strings.contains(resume, `"project_id":3`) && strings.contains(resume, `"pi_session_id":"other"`), resume)
		for q in ([]string{"@par", ":11"}) {
			status(&h, `{"focus_widget":"palette","active_tab":10}`)
			fire(t, &h, p, node(tr, "query"), "change", fmt.tprintf(`{{"value":%q}}`, q))
			testing.expect(t, node(tr, "results", node(tr, "deckhand.palette")) == 0 && tr.nodes[node(tr, "query")].events[.Submit] == 0, "no terminal jump")
			status(&h, `{"focus_widget":"palette","active_tab":18}`)
			fire(t, &h, p, node(tr, "query"), "change", fmt.tprintf(`{{"value":%q}}`, q))
			e := fire(t, &h, p, node(tr, "query"), "submit")
			testing.expectf(t, strings.contains(e, `"action":"goto"`) && strings.contains(e, `"line":11`) && strings.contains(e, `"tab_id":18`), "%s", e)
		}
		host_set_view(&h, "actions", `{"live":true,"items":[{"id":"browser_find","title":"Browser: find in page","enabled":true}]}`)
		status(&h, `{"focus_widget":"palette","active_tab":17}`)
		find_page := node(tr, "action:browser_find")
		if testing.expect(t, find_page != 0, "native Browser find still available") {
			testing.expect(t, strings.contains(fire(t, &h, p, find_page), `"kind":"native"`), "Mac uses its native find bar")
		}
		status(&h, `{"focus_widget":"usage"}`)
		for c in ([][2]string{{"today", "41 tokens · $1.50"}, {"week", "52 tokens · $2.75"}, {"month", "63 tokens · $3.00"}}) {
			button := node(tr, fmt.tprintf("period:%s", c[0]))
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[node(tr, "total", button)].text), c[1])
			fire(t, &h, p, button)
			if c[0] == "week" do testing.expect_value(t, uiir.str_get(tr, tr.nodes[node(tr, "amount", node(tr, "model:1"))].text), "37 tokens · $1.00")
		}
		host_set_view(&h, "window", `{"request":{"id":"new_codex_tab_flags","serial":2}}`)
		picker :: `{"focus_widget":"picker","current_session":4,"session_project":1}`
		status(&h, picker)
		fire(t, &h, p, node(tr, "flags"), "change", `{"value":"--model 'two words'"}`)
		e := fire(t, &h, p, node(tr, "start", node(tr, "deckhand.picker")))
		for w in ([]string{`"action":"new_claude_tab"`, `"harness":"codex"`, `"session":4`, `"args":["--model","two words"]`}) do testing.expectf(t, strings.contains(e, w), "%s: %s", w, e)
		status(&h, `{"focus_widget":""}`)
		testing.expect(t, node(tr, "filter", node(tr, "deckhand.picker")) == 0, "consuming a dismissed flags request leaves no picker controls on the desk")
		host_set_view(&h, "window", `{"request":{"id":"new_codex_tab_flags","serial":7}}`)
		status(&h, picker)
		testing.expect(t, node(tr, "flags") != 0, "new serial requests flags")
		fire(t, &h, p, node(tr, "project:1"))
		status(&h, `{"focus_widget":""}`)
		if p == PROFILE_COMPACT do testing.expect(t, host_reload(&h, nil))
		status(&h, picker)
		testing.expect(t, node(tr, "flags") == 0 && node(tr, "create", node(tr, "deckhand.picker")) != 0, "Escape consumes tab flags")
		fire(t, &h, p, node(tr, "filter", node(tr, "deckhand.picker")), "change", `{"value":"Beacon"}`)
		testing.expect(t, node(tr, "resume:old") == 0 && node(tr, "empty_history") == 0, "fallback project has not been scanned")
		testing.expect(t, node(tr, "resume:other") != 0, "saved sessions are available before a disk scan")
		e = fire(t, &h, p, node(tr, "load_recent"))
		testing.expect(t, strings.contains(e, `"action":"select_project"`) && strings.contains(e, `"project_id":3`), e)
		status(&h, `{"focus_widget":""}`)
		for i in 0 ..< 2 {
			status(&h, `{"focus_widget":"picker","focus_target":"new_codex_tab_flags","current_session":4,"session_project":1}`)
			testing.expectf(t, node(tr, "flags") != 0, "Mac mirrors flags after native request, opening %d", i)
			status(&h, `{"focus_widget":""}`)
		}
		host_set_view(&h, "window", `{"request":{"id":"new_codex_tab_flags","serial":8}}`)
		status(&h, picker)
		fire(t, &h, p, node(tr, "project:3"))
		e = fire(t, &h, p, node(tr, "start", node(tr, "deckhand.picker")))
		testing.expect(t, strings.contains(e, `"action":"new_claude_tab"`) && strings.contains(e, `"project_id":3`) && !strings.contains(e, `"session":`), e)
		host_set_view(&h, "files", `{"worktrees":[{"current":true,"branch":"main","path":"/code/Harbor"}]}`)
		status(&h, `{"current_session":6,"session_project":2,"left_tab":"files"}`)
		ide := node(tr, "deckhand.ide")
		testing.expect(t, ide != 0 && node(tr, "picker", ide) == 0, "no project checkout on a chat")
		status(&h, `{"current_session":6,"active_tab":10,"session_project":2}`)
		if p == PROFILE_DESKTOP {
			fire(t, &h, p, node(tr, "new", node(tr, "strip")))
			testing.expect(t, node(tr, "new_menu") != 0 && node(tr, "new:pi", node(tr, "new_menu")) == 0, "no project session from a Chat tab")
			fire(t, &h, p, node(tr, "session:6", node(tr, "deckhand.sidebar")), "context")
			menu := node(tr, "row_menu")
			testing.expect(t, menu != 0 && node(tr, "new", menu) == 0 && node(tr, "rename_project", menu) == 0, "Chats is not a project")
		} else {
			testing.expect_value(t, uiir.uiir_check(tr), "")
			testing.expect(t, node(tr, "session_head") != 0 && node(tr, "strip") == 0, "compact active session uses full-bleed session_head")
		}
		host_set_view(&h, "sessions", `{}`)
		host_set_view(&h, "settings", `{"harnesses":[{"id":"pi","installed":true},{"id":"codex","installed":true}]}`)
		status(&h, `{}`)
		// New… and the Chats footer replace the Welcome button and the sidebar +.
		status(&h, `{"focus_widget":"picker","focus_target":"new"}`)
		e = fire(t, &h, p, node(tr, "chat", node(tr, "new_menu")))
		testing.expect(t, strings.contains(e, `"widget":"picker:new_chat"`) && !strings.contains(e, `"project_id"`), e)
		status(&h, `{"focus_widget":"picker","focus_target":"chats"}`)
		fire(t, &h, p, node(tr, "new_chat", node(tr, "deckhand.chats")))
		testing.expect(t, node(tr, "chat_launch") != 0 && node(tr, "deckhand.picker") == 0)
		status(&h, `{}`)
		host_set_view(&h, "window", `{"request":{"id":"new_chat","serial":9}}`)
		status(&h, picker)
		testing.expectf(t, node(tr, "deckhand.picker") == 0 && node(tr, "chat_launch", node(tr, "deckhand.chats")) != 0, "chat launcher is independent of projects (%d)", p)
		e = fire(t, &h, p, node(tr, "start", node(tr, "chat_launch")))
		testing.expect(t, strings.contains(e, `"action":"new_chat","args":{"project_id":2}`), e)
		fire(t, &h, p, node(tr, "harness:codex"))
		e = fire(t, &h, p, node(tr, "start", node(tr, "chat_launch")))
		for w in ([]string{`"action":"new_claude_session"`, `"harness":"codex"`, `"project_id":2`}) do testing.expectf(t, strings.contains(e, w), "%s: %s", w, e)
		status(&h, `{}`)
		status(&h, picker)
		testing.expect(t, node(tr, "project:1") != 0 && node(tr, "project:2") == 0, "chat request consumed")
		status(&h, `{}`)
		host_set_view(&h, "window", `{"request":{"id":"rename_project","serial":10},"rename_name":"~/code/harbor"}`)
		status(&h, picker)
		field := node(tr, "rename_text")
		testing.expect_value(t, uiir.str_get(tr, tr.nodes[field].text), "~/code/harbor")
		fire(t, &h, p, field, "submit", `{"value":"Dockyard"}`)
		testing.expectf(t, len(h.effects) == 2 && strings.contains(h.effects[0].json, `"action":"rename_project"`) && strings.contains(h.effects[0].json, `"project_id":1`) && strings.contains(h.effects[0].json, `"name":"Dockyard"`) && strings.contains(h.effects[1].json, `"widget":""`), "%v", h.effects[:])
		if p == PROFILE_DESKTOP {
			side := node(tr, "deckhand.sidebar")
			// A global page owns selection, not the session still running underneath it.
			host_set_view(&h, "sessions", `{"current":4,"global_view":true,"open":[{"id":4,"project":1,"pi_session_id":"s4"}]}`)
			status(&h, `{"focus_widget":"atlas"}`)
			atlas := node(tr, "atlas", node(tr, "deckhand.bridge"))
			testing.expect(t, .Selected in tr.nodes[atlas].flags && .Selected not_in tr.nodes[node(tr, "session:4", side)].flags)
			testing.expect(t, node(tr, "pin:4", side) == 0, "unpinned sessions still have Pin in their menu")
			testing.expect(t, strings.contains(fire(t, &h, p, atlas), `"widget":""`), "exit an Atlas deep link")
			host_set_view(&h, "sessions", `{"current":4,"open":[{"id":4,"project":1,"pi_session_id":"s4"}]}`)
			status(&h, `{}`)
			testing.expect(t, .Selected in tr.nodes[node(tr, "session:4", side)].flags)
			host_set_view(&h, "settings", `{"last_harness":"claude","harnesses":[{"id":"pi","installed":true},{"id":"claude","installed":true,"accounts":["Studio","Work"],"chosen":"Studio","projects":[{"project_id":1,"account":"Work","account_source":"project"}]}]}`)
			host_set_view(&h, "sessions", `{"current":4,"open":[{"id":4,"project":1,"agent":"claude","pi_session_id":"s4","transcript":true}],"history":[{"id":"old","project_id":1,"harness":"pi"}]}`)
			status(&h, `{}`)
			fire(t, &h, p, node(tr, "session:4", side), "context")
			e = fire(t, &h, p, node(tr, "copy_path", node(tr, "row_menu")))
			testing.expect(t, strings.contains(e, `"action":"copy_path","args":{"pi_session_id":"s4","project_id":1}`), e)
			fire(t, &h, p, node(tr, "session:4", side), "context")
			fire(t, &h, p, node(tr, "rename", node(tr, "row_menu")))
			e = fire(t, &h, p, node(tr, "name", node(tr, "rename_session")), "submit", `{"value":"Parser design"}`)
			testing.expect(t, strings.contains(e, `"action":"claude_rename","args":{"claude_session_id":"s4","title":"Parser design"}`), e)
			e = fire(t, &h, p, node(tr, "info:4", side))
			testing.expect(t, strings.contains(e, `"action":"session_info","args":{"pi_session_id":"s4","project_id":1}`), e)
			host_set_view(&h, "window", `{"last_result":{"seq":1,"ok":true,"command":"session_info","data":{"id":"s4","text":"model: opus"}}}`)
			status(&h, `{}`)
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[node(tr, "facts", node(tr, "session_info"))].text), "model: opus")
			e = fire(t, &h, p, node(tr, "send", node(tr, "session_info")))
			testing.expect(t, strings.contains(e, `"action":"session_info","args":{"pi_session_id":"s4","project_id":1,"to":"agent"}`), e)
			host_set_view(&h, "workspaces", `{"selected":1,"sort":"name","items":[{"id":1,"label":"Harbor","rank":2},{"id":2,"label":"Hidden","rank":0,"listed":false},{"id":3,"label":"Alpha","rank":1}]}`)
			status(&h, picker)
			list := node(tr, "list", node(tr, "projects", node(tr, "deckhand.picker")))
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[tr.nodes[list].first_child].key), "row:3")
			testing.expect(t, .Selected in tr.nodes[node(tr, "project:1", list)].flags && node(tr, "project:2", list) == 0)
			fire(t, &h, p, node(tr, "sort", node(tr, "projects", node(tr, "deckhand.picker"))))
			e = fire(t, &h, p, node(tr, "name", node(tr, "project_sort")))
			testing.expect(t, strings.contains(e, `"action":"set_sort","args":{"by":"name","section":"projects"}`), e)
			fire(t, &h, p, node(tr, "project:3", list), "context")
			e = fire(t, &h, p, node(tr, "hide", node(tr, "project_menu")))
			testing.expect(t, strings.contains(e, `"action":"set_hidden","args":{"hidden":true,"project_id":3}`), e)
			fire(t, &h, p, node(tr, "resume:old"), "context")
			e = fire(t, &h, p, node(tr, "copy_info", node(tr, "session_menu")))
			testing.expect(t, strings.contains(e, `"action":"session_info","args":{"pi_session_id":"old","project_id":1,"to":"clipboard"}`), e)
			fire(t, &h, p, node(tr, "create", node(tr, "deckhand.picker")))
			account := node(tr, "value", node(tr, "accounts", node(tr, "deckhand.picker")))
			testing.expect(t, account != 0 && uiir.str_get(tr, tr.nodes[account].text) == "Work", "New session shows the effective project account")
			e = fire(t, &h, p, node(tr, "start", node(tr, "deckhand.picker")))
			testing.expect(t, strings.contains(e, `"action":"new_claude_session"`) && strings.contains(e, `"harness":"claude"`), e)
			status(&h, `{}`)
			host_set_view(&h, "settings", `{"last_harness":"claude","harnesses":[{"id":"pi","installed":true},{"id":"claude","installed":false}]}`)
			status(&h, picker)
			fire(t, &h, p, node(tr, "project:1", node(tr, "deckhand.picker")), "context")
			testing.expect(t, node(tr, "new:claude", node(tr, "project_menu")) == 0)
			fire(t, &h, p, node(tr, "new", node(tr, "project_menu")))
			e = fire(t, &h, p, node(tr, "start", node(tr, "deckhand.picker")))
			testing.expect(t, strings.contains(e, `"action":"new_chat"`), e)
			host_set_view(&h, "window", `{"request":{"id":"claude_status_settings","serial":11}}`)
			host_set_view(&h, "settings", `{"items":[{"id":"pi_status","section":"agents","label":"pi","card":"pi","kind":"status"},{"id":"claude_status","section":"agents","label":"Claude Code","card":"Claude Code","kind":"status"}]}`)
			status(&h, `{"focus_widget":"settings"}`)
			testing.expect_value(t, uiir.str_get(tr, tr.nodes[node(tr, "breadcrumb")].text), "Settings / Harnesses / Claude Code")
			claude, pi := node(tr, "setting:claude_status"), node(tr, "setting:pi_status")
			testing.expect(t, claude > 0 && pi == 0, "the silent hook opens its own harness")
		}
	}
}
