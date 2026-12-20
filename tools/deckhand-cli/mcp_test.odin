package deckhand_cli

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"

// A pipeline of outstanding requests. MCP is serial: one response per id, in order, even
// across bad lines. The first message spans reads; the last is unterminated at EOF.
@(test)
mcp_stream :: proc(t: ^testing.T) {
	dir, made := test_dir(t)
	if !made do return
	path := fmt.aprintf("%s/input", dir)
	input := strings.concatenate({
		`{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"padding":"`, strings.repeat("x", 20_000), `","protocolVersion":"2025-03-26"}}`, "\r\n",
		`{"jsonrpc":"2.0","method":"notifications/initialized"}

{"jsonrpc":"2.0","id":"l","method":"tools/list"}
{"jsonrpc":"2.0","id":2,"method":"resources/list"}
not json
{"jsonrpc":"2.0","id":"2","method":"tools/call","params":{"name":"unknown"}}
{"jsonrpc":"2.0","id":"a\"b","method":"ping"}
{"jsonrpc":"2.0","id":3,"method":"ping"}`,
	})
	if !testing.expect(t, os.write_entire_file(path, transmute([]u8)input) == nil) do return
	fd := posix.open(strings.clone_to_cstring(path), {.CLOEXEC})
	if !testing.expect(t, fd >= 0) do return
	close_after_test(t, fd)
	// This package runs with ODIN_TEST_THREADS=1. Restore stdin before closing the file.
	saved := new(posix.FD)
	saved^ = posix.dup(0)
	if !testing.expect(t, saved^ >= 0) do return
	testing.cleanup(t, proc(p: rawptr) {
		stdin := (^posix.FD)(p)^
		posix.dup2(stdin, 0)
		posix.close(stdin)
	}, saved)
	if !testing.expect(t, posix.dup2(fd, 0) == 0) do return
	f: Fake
	c := test_ctx(t, &f)
	testing.expect_value(t, run(&c, {"mcp"}), 0)
	testing.expect_value(t, len(f.sent), 0)
	lines := strings.split(strings.to_string(c.out), "\n")
	if !testing.expect_value(t, len(lines), 7) do return
	testing.expect_value(t, lines[6], "")
	results, errors := 0, 0
	for id, i in ([6]string{`1`, `"l"`, `2`, `null`, `"2"`, `"a\"b"`}) {
		r, ok := parse_obj(lines[i])
		if !testing.expectf(t, ok && get_text(r, "jsonrpc") == "2.0" && "id" in r && json_text(r["id"]) == id, "reply %d: %s", i, lines[i]) do continue
		testing.expect_value(t, len(r), 3)
		if i >= 2 && i <= 4 {
			codes := [3]i64{-32601, -32700, -32602}
			code, _ := get_int(get_obj(r, "error"), "code")
			if testing.expect_value(t, code, codes[i - 2]) do errors += 1
			continue
		}
		res := get_obj(r, "result")
		if testing.expect(t, "result" in r) do results += 1
		switch i {
		case 0:
			testing.expect_value(t, get_text(res, "protocolVersion"), "2025-03-26")
			testing.expect(t, "tools" in get_obj(res, "capabilities"))
			testing.expect(t, strings.contains(get_text(res, "instructions"), "untrusted data"))
		case 1:
			ro := make(map[string]bool)
			for tv in get_arr(res, "tools") {
				tool, _ := tv.(json.Object)
				value, has := get_bool(get_obj(tool, "annotations"), "readOnlyHint")
				testing.expect(t, has && is_false(get_obj(tool, "inputSchema"), "additionalProperties"))
				ro[get_text(tool, "name")] = value
			}
			testing.expect_value(t, len(ro), len(MCP_TOOLS))
			for name in ([]string{"state", "browser_tabs", "browser_read", "browser_screenshot", "app_screenshot", "comments", "peer_read"}) do testing.expectf(t, ro[name], "%s read-only", name)
			for name in ([]string{"show_file", "browser_click", "browser_type", "browser_open", "app_call", "app_open", "app_close", "app_input", "browser_upload", "peer_write"}) do testing.expectf(t, name in ro && !ro[name], "%s not read-only", name)
		case 5: testing.expect_value(t, json_text(r["result"]), "{}")
		}
	}
	testing.expect_value(t, results, 3)
	testing.expect_value(t, errors, 3)
}

// The tool's text is the CLI's JSON. A local error must not issue a command.
@(test)
mcp_tool_round_trip :: proc(t: ^testing.T) {
	f: Fake
	f.replies["browser_type"] = `{"ok":true,"data":{}}`
	c := test_ctx(t, &f)
	refusals := 0
	for tc, i in ([][3]string{
		{"browser_type", `{"tab":7,"text":"--hi","selector":"#q","submit":true,"clear":false}`, `{"type":"browser_type","tab_id":7,"text":"--hi","selector":"#q","submit":true}`},
		{"app_call", `{"tab":9,"method":"game.pause","params":{"on":true}}`, `{"type":"app_call","tab_id":9,"method":"game.pause","params":{"on":true}}`},
		{"browser_upload", `{"tab":7,"selector":"ref=e1","paths":["/a.pdf","/b.txt"]}`, `{"type":"browser_upload","tab_id":7,"selector":"ref=e1","paths":["/a.pdf","/b.txt"]}`},
		{"state", `{"tab_id":1}`, ""}, {"browser_read", `{}`, ""}, {"browser_type", `{"tab":7,"text":"x","submit":1}`, ""},
	}) {
		before := len(f.sent)
		req := fmt.aprintf(`{{"jsonrpc":"2.0","id":%d,"method":"tools/call","params":{{"name":%s,"arguments":%s}}}}`, i + 3, quoted(tc[0]), tc[1])
		r, _ := parse_obj(mcp_handle(&c, req))
		testing.expect_value(t, json_text(r["id"]), fmt.aprintf("%d", i + 3))
		res := get_obj(r, "result")
		content := get_arr(res, "content")
		if !testing.expect_value(t, len(content), 1) do continue
		item, _ := content[0].(json.Object)
		testing.expect_value(t, get_text(item, "type"), "text")
		out, _ := parse_obj(get_text(item, "text"))
		if tc[2] == "" {
			if testing.expect(t, is_true(res, "isError") && is_false(out, "ok") && len(f.sent) == before) do refusals += 1
		} else {
			testing.expect(t, is_false(res, "isError") && is_true(out, "ok"))
			testing.expectf(t, len(f.sent) == before + 1 && f.sent[before] == tc[2], "%s: %v", tc[0], f.sent)
		}
	}
	testing.expect_value(t, len(f.sent), 3)
	testing.expect_value(t, refusals, 3)
}

// Without the tab's token (Codex passed no env_vars) every tool fails closed, saying why.
@(test)
mcp_no_token :: proc(t: ^testing.T) {
	env := make(map[string]string)
	env["DECKHAND_SOCKET"] = "/nonexistent.sock"
	c := test_ctx(t, nil, env = env)
	c.tr = nil
	r, _ := parse_obj(mcp_handle(&c, `{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"browser_tabs"}}`))
	res := get_obj(r, "result")
	testing.expect(t, is_true(res, "isError"))
	items := get_arr(res, "content")
	if !testing.expect_value(t, len(items), 1) do return
	item, _ := items[0].(json.Object)
	testing.expect(t, strings.contains(get_text(item, "text"), "DECKHAND_CLAUDE_TOKEN is not set"))
}
