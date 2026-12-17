package main

// The "with flags…" actions (actions.odin): New session with flags… is a project's launcher, so
// Chats (their own New chat, no flags) refuse it; a tab's with-flags row is offered only while
// that harness is, as its plain New … tab row (harness.odin *_offered).

import "core:strings"
import "core:testing"
import "core"

@(test)
flags_actions_refuse_chats_and_missing_harnesses :: proc(t: ^testing.T) {
	state^ = core.State{}
	defer state^ = core.State{}
	append(&state.projects, core.Project{id = 1, group = .Projects, cwd = strings.clone("/Users/me/code/api"), label = strings.clone("code/api")})
	append(&state.projects, core.Project{id = 2, group = .Chats, cwd = strings.clone("/Users/me/chats"), label = strings.clone("Chats")})
	append(&state.open_sessions, core.Open_Session{id = 5, project_id = 1})
	state.current_session = 5
	enabled :: proc(t: ^testing.T, id: string) -> bool {
		a := action_by_id(id)
		if a == nil do return false
		cmd, ok := a.make()
		if ok {
			// A window request can arrive before the core acknowledges opening
			// the picker. The focus change itself must select the flags form.
			focus, picker := cmd.(core.Set_Focus)
			testing.expectf(t, picker && focus.widget == strings.concatenate({"picker:", id}, context.temp_allocator), "%s lost the launch target", id)
		}
		return ok
	}
	state.selected_project = 1
	testing.expect(t, enabled(t, "new_session_flags"))
	state.selected_project = 2
	testing.expect(t, !enabled(t, "new_session_flags"), "a chat starts from New chat, which has no flags")

	H :: [4]core.Harness{.Claude, .Codex, .Agy, .Copilot}
	ID :: [4]string{"new_claude_tab_flags", "new_codex_tab_flags", "new_agy_tab_flags", "new_copilot_tab_flags"}
	for h in H do core.harness_installed_probe[h] = proc() -> bool {return false}
	defer for h in H do core.harness_installed_probe[h] = nil
	for id in ID do testing.expectf(t, !enabled(t, id), "%s offered with its harness not installed", id)
	for h in H do core.harness_installed_probe[h] = proc() -> bool {return true}
	for id in ID do testing.expectf(t, enabled(t, id), "%s not offered with its harness installed", id)
}

@(test)
new_menu_shortcut :: proc(t: ^testing.T) {
	if a := action_by_id("new_menu"); testing.expect(t, a != nil) {
		cmd, ok := a.make()
		testing.expect(t, ok && a.keys == "⌘N" && cmd.(core.Set_Focus).widget == "picker:new")
	}
	testing.expect_value(t, action_by_id("new_chat").keys, "")
	session := action_by_id("new_session")
	testing.expect_value(t, session.keys, "⇧⌘N")
	cmd, ok := session.make()
	focus, picker := cmd.(core.Set_Focus)
	testing.expect(t, ok && picker && focus.widget == "picker:new_session" && session.ui == nil)
}
