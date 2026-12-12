package core

// The comments area of the command transcripts (transcript_test.odin, TR_AREAS). `fixture
// comments_bridge` puts stubs in for what pending comments send a pi tab's bridge: each push
// (pi.attach, pi.attach_clear) is written as `! push`, Send now's pi.prompt as `! prompt`, both
// taken while `set bridge` says up (full: the prompt refused, as a full queue does). A script
// without the fixture has none of it (the socket's own, which sends nothing in tests).

import "core:encoding/json"
import "core:fmt"
import "core:strings"

tr_area_comments :: proc() -> Tr_Area {
	return {
		tables = {fixtures = TC_FIXTURES[:]},
		begin = proc(_: ^Tr) {tc_saved = {comments_push, comments_prompt, comments_connected}},
		stop = proc(_: ^Tr) {comments_push, comments_prompt, comments_connected = tc_saved.push, tc_saved.prompt, tc_saved.connected},
	}
}

// The bridge hooks before the script.
@(private = "file")
tc_saved: struct {
	push:      type_of(comments_push),
	prompt:    type_of(comments_prompt),
	connected: type_of(comments_connected),
}

@(private = "file")
TC_FIXTURES := [?]Tr_Verb {
	// comments_bridge: the comments' pushes and prompts written (the stubs below)
	{"comments_bridge", "", 0, proc(_: ^Tr, _: []string, _: map[string]string) {
		comments_push, comments_prompt, comments_connected = tc_push, tc_prompt, tc_connected
	}},
}

@(private = "file")
tc_push :: proc(tab_id: u64, body: string) -> bool {
	fmt.sbprintf(&tr_cur.out, "  ! push tab=%d up=%v {{%s}}\n", tab_id, tr_cur.bridge_up, body)
	if v, err := json.parse_string(fmt.tprintf("{{%s}}", strings.trim_prefix(body, `"pi.attach",`)), .JSON, true, context.temp_allocator); err == nil && strings.has_prefix(body, `"pi.attach",`) {
		if id, ok := v.(json.Object)["attachment_id"].(json.Integer); ok do tr_cur.stubbed[.Attach] = u64(id) // $sent(attach)
	}
	return tr_cur.bridge_up
}

@(private = "file")
tc_prompt :: proc(tab_id, request_id: u64, cmd: Command) -> bool {
	p := cmd.(Pi_Prompt)
	b := strings.builder_make(context.temp_allocator)
	json_quote(&b, p.text)
	mime := len(p.images) > 0 ? p.images[0].mime : ""
	fmt.sbprintf(&tr_cur.out, "  ! prompt tab=%d req=%d up=%v full=%v images=%d %s %s\n", tab_id, request_id, tr_cur.bridge_up, tr_cur.queue_full, len(p.images), mime, strings.to_string(b))
	tr_cur.stubbed[.Prompt] = request_id // $sent(prompt)
	return tr_cur.bridge_up && !tr_cur.queue_full
}

@(private = "file")
tc_connected :: proc(_: u64) -> bool {return tr_cur.bridge_up}
