package core

// The Services page's view (ui_view.odin "services"; docs/plans/mods-and-services.md §4.9, §4.11)
// and the Stop All confirmation that names the services it stops (Q1). Requirements: the window
// sees every row's field the page shows, a browser the same rows without a path in a note or a
// description and without save or delete (User_Here), another machine's core no row and no
// command; a quit that stops services names those with a process, and only those.

import "core:encoding/json"
import "core:strings"
import "core:testing"

@(private = "file")
uvs_rows :: proc() -> [dynamic]Service_Row {
	rows := make([dynamic]Service_Row, context.temp_allocator)
	web := Service_Row{id = "u/web", name = "Web", owner = "user", status = .Running, health = "ok", open = "http://127.0.0.1:8787/", pid = 4242, started_at = 1_797_000_000, restarts = 2,
		last_exit = {known = true, code = 1}, wildcard = true, note = "", description = "serves /Users/someone/secret-path/site"}
	web.ports = make([dynamic]int, context.temp_allocator)
	append(&web.ports, 8787)
	append(&rows, web)
	append(&rows, Service_Row{id = "u/api", name = "API", owner = "user", status = .Backoff, health = "none", note = "cwd /Users/someone/secret-path/api is missing", changed = true})
	append(&rows, Service_Row{id = "u/old", name = "Old", owner = "user", status = .Stopped, health = "none", stopped_by_user = true, start = .Manual, restart = .Never})
	return rows
}

@(test)
ui_view_services_by_caller :: proc(t: ^testing.T) {
	s: State
	s.settings.keep_sessions = true
	s.services = uvs_rows()
	items :: proc(t: ^testing.T, text: string) -> (o: json.Object, list: json.Array) {
		v, err := json.parse_string(text, allocator = context.temp_allocator)
		o, _ = v.(json.Object)
		list, _ = o["items"].(json.Array)
		testing.expectf(t, err == nil, "%v: %s", err, text)
		return
	}
	// the window: every field, and save and delete
	text, _ := ui_view_json(&s, "services", {})
	o, list := items(t, text)
	testing.expect(t, len(list) == 3 && o["keep_sessions"].(json.Boolean) && o["may_run"].(json.Boolean) && o["may_save"].(json.Boolean) && o["may_delete"].(json.Boolean), text)
	w, _ := list[0].(json.Object)
	for key in ([]string{"id", "name", "description", "owner", "status", "health", "ports", "open", "pid", "since", "restarts", "last_exit", "changed", "stopped_by_user", "start", "restart", "wildcard", "note"}) {
		testing.expectf(t, key in w, "the row has %s: %s", key, text)
	}
	testing.expect(t, w["status"].(json.String) == "running" && w["wildcard"].(json.Boolean) && len(w["ports"].(json.Array)) == 1, text)
	testing.expect(t, strings.contains(text, "secret-path"), "this Mac's window sees the paths")
	a, _ := list[1].(json.Object)
	testing.expect(t, a["changed"].(json.Boolean) && "since" not_in a, "no process: no since")
	// a browser: the rows, no path, no save or delete
	text, _ = ui_view_json(&s, "services", {web = true})
	o, list = items(t, text)
	testing.expect(t, len(list) == 3 && o["may_run"].(json.Boolean) && !o["may_save"].(json.Boolean) && !o["may_delete"].(json.Boolean), text)
	testing.expectf(t, !strings.contains(text, "secret-path") && strings.contains(text, "cwd api is missing"), "a browser's notes name no path: %s", text)
	// another machine's core: nothing of this Mac's, nothing it may do
	text, _ = ui_view_json(&s, "services", {hub = true})
	o, list = items(t, text)
	testing.expect(t, len(list) == 0 && !o["may_run"].(json.Boolean) && !o["may_save"].(json.Boolean), text)
}

@(test)
quit_names_the_services_it_stops :: proc(t: ^testing.T) {
	saved := state.services
	defer state.services = saved
	state.services = uvs_rows()
	testing.expect_value(t, quit_services_note(), "1 service will stop: Web.") // backoff and stopped have no process
	for st in ([]Service_Status{.Starting, .Unhealthy, .Stopping, .Away}) {
		state.services[1].status = st
		testing.expectf(t, quit_services_note() == "2 services will stop: Web and API.", "%v: %s", st, quit_services_note())
	}
	for st in ([]Service_Status{.Stopped, .Waiting, .Backoff, .Failed}) {
		state.services[0].status, state.services[1].status = st, st
		testing.expectf(t, quit_services_note() == "", "%v: nothing with a process: %s", st, quit_services_note())
	}
	many := make([dynamic]Service_Row, context.temp_allocator)
	for name in ([]string{"A", "B", "C", "D", "E", "F", "G"}) do append(&many, Service_Row{name = name, status = .Running})
	state.services = many
	testing.expect_value(t, quit_services_note(), "7 services will stop: A, B, C, D, E and 2 more.")
}
