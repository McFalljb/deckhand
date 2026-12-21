package core

// App tabs' frame channel, the parts that need no GPU or second process
// (`./build.sh test`): the Mach messages' layout, the key and sender checks,
// the drop rules, the ring's generation bookkeeping, key names for input,
// and the app commands' parsing and permissions. The live channel is the
// app-tab scene (tests/scripts/app-tab.sh).

import "base:runtime"
import "core:c"
import "core:encoding/json"
import "core:fmt"
import "core:strings"
import "core:testing"

@(test)
app_commands_parse_and_permissions :: proc(t: ^testing.T) {
	c, err := parse_command(`{"type":"app_input","tab_id":4,"events":[{"event":"key","action":"down","key":"w"},{"event":"char","text":"é"}]}`, context.temp_allocator)
	testing.expect_value(t, err, "")
	ai := c.(App_Input)
	testing.expect(t, len(ai.events) == 2 && ai.tab_id == 4, "app_input events")
	_, err = parse_command(`{"type":"app_input","tab_id":4,"events":["key w"]}`, context.temp_allocator)
	testing.expect(t, err != "", "events must be objects")
	// who sends app_* (an app's program: nothing): tests/authority/matrix.golden
}

// app_events hands back what the app sent as one JSON value: trailing
// tokens on the app's line cannot add keys to the reply.
@(test)
app_events_cannot_be_injected :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator() // global maps outlive the test
	tab: u64 = 991
	defer app_events_forget(tab)
	app_event_in(tab, "tab.log", `{"type":"event","event":"tab.log","data":{"text":"hi"}}}],"next":999,"x":[{"y":{"z":0`)
	app_event_in(tab, "tab.log", `{"type":"event","event":"tab.log","data":{"text":"ok"}}`)
	out := app_events_json(tab, "log", 0, 10)
	v, err := json.parse_string(out, .JSON, true, context.temp_allocator)
	testing.expectf(t, err == nil, "%v: %s", err, out)
	obj := v.(json.Object)
	testing.expect_value(t, len(obj), 2) // events, next
	evs := obj["events"].(json.Array)
	testing.expect(t, len(evs) >= 1, "the clean event is there")
	last := evs[len(evs) - 1].(json.Object)
	testing.expect_value(t, obj["next"].(json.Integer), last["seq"].(json.Integer))
	for e in evs {
		inner := e.(json.Object)["event"].(json.Object)
		testing.expect(t, !("next" in inner) && !("x" in inner), "nothing of the trailing tokens")
	}
	// a single parse of the reply: no trailing tokens of its own
	testing.expect(t, strings.has_suffix(out, fmt.tprintf(`],"next":%d}`, last["seq"].(json.Integer))), out)
}

// An app's event topics are capped: a flood of new topic names is dropped.
@(test)
app_event_topics_are_capped :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator() // global maps outlive the test
	tab: u64 = 992
	defer app_events_forget(tab)
	for i in 0 ..< APP_EVENT_TOPICS + 10 do app_event_in(tab, fmt.tprintf("tab.t%d", i), `{"type":"event","event":"x"}`)
	testing.expect_value(t, app_event_topic_count(tab), APP_EVENT_TOPICS)
}

// app_events hands back the app's JSON as sent: tiny floats, integers past
// i64 and escaped control characters in keys survive (a re-marshal broke them).
@(test)
app_events_keep_the_apps_json :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator() // global maps outlive the test
	tab: u64 = 993
	defer app_events_forget(tab)
	line := `{"type":"event","event":"tab.log","data":{"f":1e-20,"n":12345678901234567890,"k\u0001":true}}`
	app_event_in(tab, "tab.log", line)
	out := app_events_json(tab, "log", 0, 10)
	testing.expectf(t, strings.contains(out, line), "the line as sent: %s", out)
	// still a single JSON value: no trailing tokens
	app_event_in(tab, "tab.log", `{"type":"event","event":"tab.log"} {"x":1}`)
	app_event_in(tab, "tab.log", `[1]`)
	testing.expect(t, strings.count(app_events_json(tab, "log", 0, 10), `"seq":`) == 1, "trailing tokens and non-objects refused")
}
