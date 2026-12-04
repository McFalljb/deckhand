package core

// Action items: non-blocking questions a pi agent leaves for the user to answer
// in the right sidebar (docs/PROTOCOL.md).
//
// Source of truth lives on the pi session branch (`integrations/pi/extensions/action-items`).
// Core holds only the tab's current open and answered_pending items in runtime State
// (`Tab.action_items`, streamed via `action_items:<tab_id>`), cleared on tab exit, close
// or last bridge disconnect just like `Tab.panels`.
//
// Caller rules:
//   - `action_items.set` (`who = .Bridge`): only the tab's own non-Claude pi bridge.
//   - `action_item_answer` (`who = .User_Here`): only the local user on this Mac.
//
// Untrusted agent text is strictly bounded and sanitized (one-line titles/labels/plans,
// multi-line control/bidi-stripped Markdown context rendered strictly as data).

import "core:fmt"
import "core:strings"
import "core:unicode/utf8"

ACTION_ITEMS_MAX :: 20
ACTION_ITEM_OPTIONS_MAX :: 12
ACTION_ITEM_ID_MAX :: 32
ACTION_ITEM_TITLE_MAX :: 120
ACTION_ITEM_CONTEXT_MAX :: 8192
ACTION_ITEM_OPT_LABEL_MAX :: 120
ACTION_ITEM_OPT_DESC_MAX :: 400
ACTION_ITEM_PLAN_MAX :: 400
ACTION_ITEM_ANSWER_TEXT_MAX :: 4096

Action_Item_Mode :: enum u8 {
	Open,
	Single,
	Multi,
}

ACTION_ITEM_MODE_NAMES := [Action_Item_Mode]string {
	.Open   = "open",
	.Single = "single",
	.Multi  = "multi",
}

Action_Item_Status :: enum u8 {
	Open,
	Answered_Pending,
}

ACTION_ITEM_STATUS_NAMES := [Action_Item_Status]string {
	.Open             = "open",
	.Answered_Pending = "answered_pending",
}

Action_Item_Option :: struct {
	label:       string,
	description: string,
}

Action_Item :: struct {
	id:              string,
	rev:             u64,
	title:           string,
	body:            string `json:"context"`, // Markdown context (wire key "context")
	mode:            Action_Item_Mode,
	options:         [dynamic]Action_Item_Option,
	allow_free_text: bool,
	default_plan:    string,
	status:          Action_Item_Status,
	answer_selected: [dynamic]int,
	answer_text:     string,
}

Action_Item_Option_In :: struct {
	label:       string,
	description: string,
}

Action_Item_In :: struct {
	id:              string,
	rev:             u64,
	title:           string,
	body:            string,
	mode:            Action_Item_Mode,
	options:         []Action_Item_Option_In,
	allow_free_text: bool,
	default_plan:    string,
	status:          Action_Item_Status,
	answer_selected: []int,
	answer_text:     string,
}

// Bridge -> Core: replace the pi tab's current open and answered_pending action items.
Action_Items_Set :: struct {
	tab_id: u64 `cmd:"opt"`,
	items:  []Action_Item_In `cmd:"red=items:items,codec=action_items"`,
}

// Window -> Core -> Bridge: local user answers (or updates a pending answer for) an action item.
Action_Item_Answer :: struct {
	tab_id:   u64,
	item_id:  string `cmd:"log=cut:32,full"`,
	selected: []int `cmd:"omit,codec=int_list"`,
	text:     string `cmd:"omit,red=bytes"`,
	rev:      u64 `cmd:"omit"`,
}

// Bridge send hook (replaced by unit tests).
action_item_bridge_send := socket_bridge_send_raw

action_item_free :: proc(item: ^Action_Item) {
	delete(item.id)
	delete(item.title)
	delete(item.body)
	for o in item.options {
		delete(o.label)
		delete(o.description)
	}
	delete(item.options)
	delete(item.default_plan)
	delete(item.answer_selected)
	delete(item.answer_text)
	item^ = {}
}

tab_clear_action_items :: proc(t: ^Tab) {
	for &it in t.action_items do action_item_free(&it)
	clear(&t.action_items)
}

// Count of unanswered (open) action items on a tab. Answered-pending items do not count.
tab_open_action_items_count :: proc(t: Tab) -> int {
	n := 0
	for it in t.action_items do if it.status == .Open do n += 1
	return n
}

action_item_id_ok :: proc(id: string) -> bool {
	if len(id) == 0 || len(id) > ACTION_ITEM_ID_MAX do return false
	for i in 0 ..< len(id) {
		c := id[i]
		ok := (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '-' || c == '_'
		if !ok do return false
	}
	return true
}

// Multi-line sanitizer for untrusted Markdown context or user text:
// normalizes CRLF/CR to LF, keeps LF and TAB, replaces other C0/C1/line-break controls
// with space, drops DEL, invalid UTF-8, and invisible/bidi characters (rune_hidden),
// then cuts to at most `max_bytes` on a UTF-8 boundary.
action_item_multiline :: proc(s: string, max_bytes: int, allocator := context.allocator) -> string {
	b := strings.builder_make(0, min(len(s), max_bytes), allocator)
	prev_cr := false
	for r in s {
		if r == '\r' {
			strings.write_byte(&b, '\n')
			prev_cr = true
			continue
		}
		if r == '\n' {
			if !prev_cr do strings.write_byte(&b, '\n')
			prev_cr = false
			continue
		}
		prev_cr = false
		if r == '\t' {
			strings.write_byte(&b, '\t')
			continue
		}
		if r == utf8.RUNE_ERROR || r == 0x7f || rune_hidden(r) do continue
		if r < 0x20 || (r >= 0x80 && r < 0xa0) || r == 0x2028 || r == 0x2029 {
			strings.write_byte(&b, ' ')
			continue
		}
		strings.write_rune(&b, r)
	}
	raw := strings.to_string(b)
	cut := cut_utf8(raw, max_bytes)
	if len(cut) == len(raw) do return raw
	out := strings.clone(cut, allocator)
	strings.builder_destroy(&b)
	return out
}

@(private = "file")
action_item_one_line :: proc(s: string, max_bytes: int) -> string {
	t := strings.trim_space(one_line(s, context.temp_allocator))
	return strings.clone(cut_utf8(t, max_bytes))
}

@(private = "file")
action_items_equal :: proc(a, b: []Action_Item) -> bool {
	if len(a) != len(b) do return false
	for i in 0 ..< len(a) {
		x, y := a[i], b[i]
		if x.id != y.id || x.rev != y.rev || x.title != y.title || x.body != y.body || x.mode != y.mode ||
		   x.allow_free_text != y.allow_free_text || x.default_plan != y.default_plan ||
		   x.status != y.status || x.answer_text != y.answer_text {
			return false
		}
		if len(x.options) != len(y.options) || len(x.answer_selected) != len(y.answer_selected) do return false
		for j in 0 ..< len(x.options) {
			if x.options[j].label != y.options[j].label || x.options[j].description != y.options[j].description do return false
		}
		for j in 0 ..< len(x.answer_selected) {
			if x.answer_selected[j] != y.answer_selected[j] do return false
		}
	}
	return true
}

action_items_set_apply :: proc(c: Action_Items_Set, caller: Caller) -> (Result, bool) {
	_, tab := pi_tab(c.tab_id)
	if tab == nil do return fail("no such pi tab"), false
	if tab.status != .Running do return fail("the tab's process has exited"), false
	if len(c.items) > ACTION_ITEMS_MAX do return fail(fmt.tprintf("too many action items (max %d)", ACTION_ITEMS_MAX)), false

	next := make([dynamic]Action_Item, 0, len(c.items))
	cleanup := true
	defer if cleanup {
		for &it in next do action_item_free(&it)
		delete(next)
	}

	seen := make(map[string]bool, len(c.items), context.temp_allocator)
	for raw in c.items {
		if !action_item_id_ok(raw.id) do return fail("action item id must be 1-32 ASCII [A-Za-z0-9_-] characters"), false
		if seen[raw.id] do return fail("duplicate action item id"), false
		seen[raw.id] = true

		title := strings.trim_space(one_line(raw.title, context.temp_allocator))
		if title == "" do return fail("action item title is required"), false
		if len(raw.options) > ACTION_ITEM_OPTIONS_MAX do return fail(fmt.tprintf("too many options (max %d)", ACTION_ITEM_OPTIONS_MAX)), false
		if raw.mode == .Open && len(raw.options) > 0 do return fail("open action items cannot have options"), false
		if (raw.mode == .Single || raw.mode == .Multi) && len(raw.options) == 0 do return fail("choice action items require at least one option"), false

		it := Action_Item {
			id              = strings.clone(raw.id),
			rev             = raw.rev > 0 ? raw.rev : 1,
			title           = strings.clone(cut_utf8(title, ACTION_ITEM_TITLE_MAX)),
			body            = action_item_multiline(raw.body, ACTION_ITEM_CONTEXT_MAX),
			mode            = raw.mode,
			allow_free_text = raw.mode == .Open ? true : raw.allow_free_text,
			default_plan    = action_item_one_line(raw.default_plan, ACTION_ITEM_PLAN_MAX),
			status          = raw.status,
		}
		opt_err := ""
		for opt in raw.options {
			lbl := strings.trim_space(one_line(opt.label, context.temp_allocator))
			if lbl == "" {
				opt_err = "option label is required"
				break
			}
			append(&it.options, Action_Item_Option{
				label       = strings.clone(cut_utf8(lbl, ACTION_ITEM_OPT_LABEL_MAX)),
				description = action_item_one_line(opt.description, ACTION_ITEM_OPT_DESC_MAX),
			})
		}
		if opt_err != "" {
			action_item_free(&it)
			return fail(opt_err), false
		}
		if raw.status == .Answered_Pending {
			sel_seen := make(map[int]bool, len(raw.answer_selected), context.temp_allocator)
			for idx in raw.answer_selected {
				if idx < 0 || idx >= len(it.options) || sel_seen[idx] do continue
				if it.mode == .Open do break
				if it.mode == .Single && len(it.answer_selected) >= 1 do break
				sel_seen[idx] = true
				append(&it.answer_selected, idx)
			}
			it.answer_text = action_item_multiline(raw.answer_text, ACTION_ITEM_ANSWER_TEXT_MAX)
		}
		append(&next, it)
	}

	if action_items_equal(tab.action_items[:], next[:]) {
		return {ok = true}, false
	}
	cleanup = false
	tab_clear_action_items(tab)
	delete(tab.action_items)
	tab.action_items = next
	return {ok = true}, true
}

action_item_answer_apply :: proc(c: Action_Item_Answer, caller: Caller, request_id: u64) -> (Result, bool) {
	_, tab := pi_tab(c.tab_id)
	if tab == nil do return fail("no such pi tab"), false
	if tab.status != .Running do return fail("the tab's process has exited"), false
	if !action_item_id_ok(c.item_id) do return fail("invalid action item id"), false

	item: ^Action_Item
	for &it in tab.action_items {
		if it.id == c.item_id {
			item = &it
			break
		}
	}
	if item == nil do return fail("no such action item"), false
	if item.status != .Open && item.status != .Answered_Pending {
		return fail("action item cannot be answered in its current status"), false
	}
	if c.rev > 0 && item.rev > 0 && c.rev != item.rev {
		return fail("The agent changed this question. Review it and answer again."), false
	}

	sel := make([dynamic]int, 0, len(c.selected), context.temp_allocator)
	seen := make(map[int]bool, len(c.selected), context.temp_allocator)
	for idx in c.selected {
		if idx < 0 || idx >= len(item.options) do return fail("selected option index out of range"), false
		if seen[idx] do continue
		seen[idx] = true
		append(&sel, idx)
	}
	if item.mode == .Open && len(sel) > 0 do return fail("open action items do not accept option selections"), false
	if item.mode == .Single && len(sel) > 1 do return fail("single-choice action items accept at most one option"), false

	if len(c.text) > ACTION_ITEM_ANSWER_TEXT_MAX {
		return fail(fmt.tprintf("answer text is too long (max %d bytes)", ACTION_ITEM_ANSWER_TEXT_MAX)), false
	}
	clean_text := action_item_multiline(c.text, ACTION_ITEM_ANSWER_TEXT_MAX, context.temp_allocator)
	trimmed := strings.trim_space(clean_text)
	if trimmed != "" && item.mode != .Open && !item.allow_free_text {
		return fail("this action item does not allow free-text notes"), false
	}
	if len(sel) == 0 && trimmed == "" {
		return fail("choose an option or enter an answer"), false
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `"pi.action_item_answer","item_id":`)
	json_quote(&b, item.id)
	strings.write_string(&b, `,"selected":[`)
	for idx, i in sel {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_int(&b, idx)
	}
	strings.write_string(&b, `],"text":`)
	json_quote(&b, clean_text)
	if c.rev > 0 {
		strings.write_string(&b, `,"rev":`)
		strings.write_u64(&b, c.rev)
	}
	if !action_item_bridge_send(tab.id, request_id, strings.to_string(b)) {
		return fail("no bridge connected for this tab"), false
	}
	return {ok = true, pending = true}, false
}
