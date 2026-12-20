package transcript

// Shared pi session JSONL header + line decoder (Step 6 PR 6.4).
//
// Serves:
//   - Header readers: `sessions.odin` (`header_cwd`), `session_info.odin` (`session_facts_read`),
//     `pi_handoff.odin` (`handoff_header_fd`).
//   - Line readers: `titles.odin`, `usage_pi.odin`, `memory_parsers.odin`, `memory_read_session.odin`.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:strings"
import jg "../jsonguard"

Pi_Header :: struct {
	valid:     bool, // true iff JSON object has type == "session"
	id:        string,
	cwd:       string,
	has_cwd:   bool,
	timestamp: string,
	model:     string, // explicit "model", else "provider/modelId" or "modelId"
	provider:  string,
	model_id:  string,
}

Pi_Line_Kind :: enum u8 {
	Unknown,
	Session,
	Session_Info,
	Model_Change,
	Compaction,
	Branch_Summary,
	Custom,
	Message,
}

Pi_Tool_Call :: struct {
	id:   string,
	name: string,
	args: json.Value,  // "arguments", else "input"
	raw:  json.Object, // original content part object
}

Pi_Usage :: struct {
	present:     bool,
	input:       i64,
	output:      i64,
	cache_read:  i64,
	cache_write: i64,
	cost_total:  f64,
}

Pi_Line_Event :: struct {
	kind:           Pi_Line_Kind,
	timestamp:      string,
	// Session
	header:         Pi_Header,
	// Session_Info
	has_name:       bool,
	name:           string,
	// Model_Change
	provider:       string,
	model_id:       string,
	// Compaction / Branch_Summary
	tokens_before:  i64,
	summary:        string,
	usage:          Pi_Usage,
	// Custom
	custom_type:    string,
	custom_data:    json.Object,
	goal_objective: string,
	// Message
	role:           string,
	msg_provider:   string,
	msg_model:      string,
	msg_timestamp:  i64,
	stop_reason:    string,
	error_message:  string,
	text:           string,
	tool_calls:     []Pi_Tool_Call,
	// toolResult
	tool_call_id:   string,
	tool_name:      string,
	is_error:       bool,
	has_error_flag: bool,
	duration_ms:    i64, // -1 if absent
	tool_output:    string,
	msg_obj:        json.Object,
}

// One token count (`input`, `output`, `cacheRead`, `cacheWrite`) of a pi usage object: its
// `agyActual` field's when that is a number (Antigravity's real counts when the visible ones are
// not: integrations/pi/lib/antigravity.ts usageOf), else `visible`; never below 0. A missing,
// partial or malformed agyActual falls back field by field.
usage_agy_actual :: proc(u: json.Object, k: string, visible: i64) -> i64 {
	if a, ok := u["agyActual"].(json.Object); ok {
		#partial switch x in a[k] {
		case json.Integer: return max(i64(x), 0)
		case json.Float:   return x >= 0 && x < 1e15 ? i64(x) : 0
		}
	}
	return max(visible, 0)
}

// Decodes a pi session header JSON object. Populates `cwd`/`has_cwd` even when `type != "session"`
// so `header_cwd` keeps legacy compatibility, while `hdr.valid` strictly requires `type == "session"`.
@(private = "package")
pi_transcript_decode_header_obj :: proc(obj: json.Object, alloc := context.temp_allocator) -> (hdr: Pi_Header) {
	if t, ok := obj["type"].(json.String); ok && string(t) == "session" {
		hdr.valid = true
	}
	if s, ok := obj["id"].(json.String); ok do hdr.id = string(s)
	if s, ok := obj["cwd"].(json.String); ok {
		hdr.cwd = string(s)
		hdr.has_cwd = true
	}
	if s, ok := obj["timestamp"].(json.String); ok do hdr.timestamp = string(s)
	if s, ok := obj["provider"].(json.String); ok do hdr.provider = string(s)
	if s, ok := obj["modelId"].(json.String); ok do hdr.model_id = string(s)
	if s, ok := obj["model"].(json.String); ok && s != "" {
		hdr.model = string(s)
	} else if hdr.model_id != "" {
		hdr.model = hdr.provider != "" ? fmt.aprintf("%s/%s", hdr.provider, hdr.model_id, allocator = alloc) : hdr.model_id
	}
	return hdr
}

// Parses and decodes a single pi session header JSONL line.
pi_transcript_decode_header_line :: proc(
	line: string,
	alloc := context.temp_allocator,
	copy_strings := false,
) -> (hdr: Pi_Header, obj: json.Object, ok: bool) {
	v, perr := jg.parse(transmute([]u8)line, .JSON, copy_strings, alloc)
	if perr != nil do return {}, nil, false
	o, is_obj := v.(json.Object)
	if !is_obj do return {}, nil, false
	return pi_transcript_decode_header_obj(o, alloc), o, true
}

@(private = "file")
pi_decode_usage :: proc(u: json.Object, msg: json.Object, allow_alt_keys: bool) -> (res: Pi_Usage) {
	res.present = true
	inp := transcript_json_i64(u, "input")
	outp := transcript_json_i64(u, "output")
	cr := transcript_json_i64(u, "cacheRead")
	cw := transcript_json_i64(u, "cacheWrite")
	if allow_alt_keys {
		if inp == 0 do inp = transcript_json_i64(u, "input_tokens")
		if outp == 0 do outp = transcript_json_i64(u, "output_tokens")
		if cr == 0 do cr = transcript_json_i64(u, "cache_read_input_tokens")
	}
	res.input = usage_agy_actual(u, "input", inp)
	res.output = usage_agy_actual(u, "output", outp)
	res.cache_read = usage_agy_actual(u, "cacheRead", cr)
	res.cache_write = usage_agy_actual(u, "cacheWrite", cw)
	if co, cok := u["cost"].(json.Object); cok {
		res.cost_total = transcript_json_f64(co, "total")
	}
	if allow_alt_keys {
		if res.cost_total <= 0 do res.cost_total = transcript_json_f64(u, "costUSD")
		if res.cost_total <= 0 && msg != nil do res.cost_total = transcript_json_f64(msg, "costUSD")
	}
	return res
}

// Normalizes a subagent role identifier (e.g. "deckhand.worker", "deckhand.reviewer",
// "blender-artist"). Returns "" if invalid or generic non-role token.
subagent_normalize_role_name :: proc(raw: string, alloc := context.temp_allocator) -> string {
	s := strings.to_lower(strings.trim_space(raw), context.temp_allocator)
	s = strings.trim(s, `"'` + "`<>()[]{}:;,")
	if len(s) == 0 || len(s) > 64 do return ""
	if strings.contains(s, "..") do return ""
	switch s {
	case "pi", "claude", "codex", "copilot", "system", "user", "assistant", "tool", "developer", "true", "false", "subagent":
		return ""
	}
	c0 := s[0]
	if !((c0 >= 'a' && c0 <= 'z') || (c0 >= '0' && c0 <= '9')) do return ""
	for i in 0 ..< len(s) {
		ch := s[i]
		ok := (ch >= 'a' && ch <= 'z') || (ch >= '0' && ch <= '9') || ch == '.' || ch == '-' || ch == '_'
		if !ok do return ""
	}
	return strings.clone(s, alloc)
}

// Extracts normalized agent role from `<active_agent name="..."/>` (or `name='...'`) inside text.
subagent_extract_active_agent_tag :: proc(text: string, alloc := context.temp_allocator) -> string {
	if len(text) < 15 || !strings.contains(text, "<active_agent") do return ""
	rest := text
	for {
		idx := strings.index(rest, "<active_agent")
		if idx < 0 do return ""
		after := rest[idx + len("<active_agent"):]
		gt := strings.index_byte(after, '>')
		if gt < 0 do return ""
		tag_body := after[:gt]
		nidx := strings.index(tag_body, "name=")
		if nidx >= 0 {
			val := strings.trim_left_space(tag_body[nidx + len("name="):])
			if len(val) >= 2 && (val[0] == '"' || val[0] == '\'') {
				q := val[0]
				end_q := strings.index_byte(val[1:], q)
				if end_q > 0 {
					if norm := subagent_normalize_role_name(val[1:1 + end_q], alloc); norm != "" {
						return norm
					}
				}
			}
		}
		rest = after[gt + 1:]
	}
}

// Scans a pi message content field (string or array of {text:...}) for an `<active_agent>` role tag.
pi_content_extract_active_agent :: proc(content: json.Value, alloc: runtime.Allocator) -> string {
	#partial switch c in content {
	case json.String:
		return subagent_extract_active_agent_tag(string(c), alloc)
	case json.Array:
		for part in c {
			if po, pok := part.(json.Object); pok {
				if txt, tok := po["text"].(json.String); tok {
					if r := subagent_extract_active_agent_tag(string(txt), alloc); r != "" {
						return r
					}
				}
			}
		}
	}
	return ""
}

// Decodes a parsed pi transcript JSON object into a flat Pi_Line_Event.
// All slices/strings are allocated in `alloc` (or alias `o`).
pi_transcript_decode_line :: proc(
	o: json.Object,
	alloc := context.temp_allocator,
	allow_alt_usage_keys := false,
	decode_tools := true,
	text_sep: u8 = '\n',
) -> (ev: Pi_Line_Event) {
	ev.duration_ms = -1
	if ts, tok := o["timestamp"].(json.String); tok do ev.timestamp = string(ts)
	typ, _ := o["type"].(json.String)

	switch typ {
	case "session":
		ev.kind = .Session
		ev.header = pi_transcript_decode_header_obj(o, alloc)

	case "session_info":
		ev.kind = .Session_Info
		if n, nok := o["name"].(json.String); nok {
			ev.has_name = true
			ev.name = string(n)
		}

	case "model_change":
		ev.kind = .Model_Change
		if p, ok := o["provider"].(json.String); ok do ev.provider = string(p)
		if m, ok := o["modelId"].(json.String); ok do ev.model_id = string(m)

	case "compaction", "branch_summary":
		ev.kind = typ == "compaction" ? .Compaction : .Branch_Summary
		if typ == "compaction" {
			#partial switch tbv in o["tokensBefore"] {
			case json.Integer: ev.tokens_before = i64(tbv)
			case json.Float:   ev.tokens_before = i64(tbv)
			}
			if s, ok := o["summary"].(json.String); ok do ev.summary = string(s)
		}
		if u, uok := o["usage"].(json.Object); uok {
			ev.usage = pi_decode_usage(u, nil, false)
		}

	case "custom":
		ev.kind = .Custom
		if ct, ok := o["customType"].(json.String); ok do ev.custom_type = string(ct)
		if d, dok := o["data"].(json.Object); dok {
			ev.custom_data = d
			if ev.custom_type == "pi-goal" {
				if g, gok := d["goal"].(json.Object); gok {
					if obj_s, ook := g["objective"].(json.String); ook {
						ev.goal_objective = string(obj_s)
					}
				}
			}
		}

	case "message":
		msg, mok := o["message"].(json.Object)
		if !mok do return ev
		ev.kind = .Message
		ev.msg_obj = msg
		if r, ok := msg["role"].(json.String); ok do ev.role = string(r)
		if p, ok := msg["provider"].(json.String); ok do ev.msg_provider = string(p)
		if m, ok := msg["model"].(json.String); ok do ev.msg_model = string(m)
		if sr, ok := msg["stopReason"].(json.String); ok do ev.stop_reason = string(sr)
		if em, ok := msg["errorMessage"].(json.String); ok do ev.error_message = string(em)
		#partial switch x in msg["timestamp"] {
		case json.Integer: ev.msg_timestamp = i64(x)
		case json.Float:   ev.msg_timestamp = i64(x)
		}

		switch ev.role {
		case "user", "assistant":
			tb := strings.builder_make(alloc)
			tools: [dynamic]Pi_Tool_Call
			if decode_tools && ev.role == "assistant" {
				tools = make([dynamic]Pi_Tool_Call, 0, 2, alloc)
			}
			#partial switch content in msg["content"] {
			case json.String:
				strings.write_string(&tb, string(content))
			case json.Array:
				for part in content {
					po, pok := part.(json.Object)
					if !pok do continue
					pt, _ := po["type"].(json.String)
					switch pt {
					case "text":
						if txt, tok := po["text"].(json.String); tok && (len(txt) > 0 || text_sep == ' ') {
							if strings.builder_len(tb) > 0 do strings.write_byte(&tb, text_sep)
							strings.write_string(&tb, string(txt))
						}
					case "toolCall", "tool_use":
						if decode_tools && ev.role == "assistant" {
							tid, _ := po["id"].(json.String)
							tname, _ := po["name"].(json.String)
							inp := po["arguments"]
							if inp == nil do inp = po["input"]
							append(&tools, Pi_Tool_Call{id = string(tid), name = string(tname), args = inp, raw = po})
						}
					}
				}
			}
			ev.text = strings.to_string(tb)
			if len(tools) > 0 do ev.tool_calls = tools[:]
			if ev.role == "assistant" {
				if u, uok := msg["usage"].(json.Object); uok {
					ev.usage = pi_decode_usage(u, msg, allow_alt_usage_keys)
				}
			}

		case "toolResult":
			if tid, ok := msg["toolCallId"].(json.String); ok do ev.tool_call_id = string(tid)
			if tn, ok := msg["toolName"].(json.String); ok do ev.tool_name = string(tn)
			if is_e, has := msg["isError"].(json.Boolean); has {
				ev.is_error = bool(is_e)
				ev.has_error_flag = true
			}
			#partial switch dv in msg["durationMs"] {
			case json.Integer: if i64(dv) >= 0 do ev.duration_ms = i64(dv)
			case json.Float:   if dv >= 0 do ev.duration_ms = i64(dv)
			}
			if ev.duration_ms < 0 {
				if det, dok := msg["details"].(json.Object); dok {
					#partial switch dv in det["durationMs"] {
					case json.Integer: if i64(dv) >= 0 do ev.duration_ms = i64(dv)
					case json.Float:   if dv >= 0 do ev.duration_ms = i64(dv)
					}
				}
			}
			ev.tool_output = transcript_json_text_content(msg["content"], alloc)
		}
	}
	return ev
}
