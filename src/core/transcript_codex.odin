package core

// Shared Codex rollout JSONL line decoder + single FNV-hash turn deduplicator (Step 6 PR 6.4).
//
// Serves: `codex_disk.odin` (`codex_first_line`), `memory_parsers.odin`
// (`memory_chunk_codex_transcript`), and `memory_read_session.odin` (`case "codex"`).

import "base:runtime"
import "core:encoding/json"
import "core:hash"
import "core:strings"

// Deduplicates adjacent response_item/message and event_msg/(user_message|agent_message)
// mirrors that Codex writes for the same turn. Shared by indexer and read-session so
// turn numbering can never drift.
Codex_Turn_Dedup :: struct {
	last_role:       string,
	last_hash:       u64,
	last_len:        int,
	last_from_event: bool,
	last_paired:     bool,
}

// O(1) invariant checker for Codex_Turn_Dedup ("" = sound).
codex_turn_dedup_check :: proc(d: Codex_Turn_Dedup) -> string {
	if d.last_paired && d.last_role == "" {
		return "codex_turn_dedup: paired without prior role"
	}
	if d.last_role != "" && d.last_role != "user" && d.last_role != "assistant" {
		return "codex_turn_dedup: invalid role"
	}
	if d.last_len < 0 {
		return "codex_turn_dedup: negative length"
	}
	return ""
}

// Returns true if (role, txt, from_event) is the paired mirror of the immediately preceding
// turn (and consumes the pair so a third identical message counts as a new turn). Otherwise
// records the new turn and returns false.
@(private = "package")
codex_turn_dedup_is_dup :: proc(d: ^Codex_Turn_Dedup, role, txt: string, from_event: bool) -> (dup: bool) {
	when TEST_HOOKS do defer if why := codex_turn_dedup_check(d^); why != "" do panic(why)

	norm_role := role == "user" ? "user" : "assistant"
	h := hash.fnv64a(transmute([]u8)txt)
	if d.last_role != "" && d.last_role == norm_role && d.last_len == len(txt) &&
	   d.last_hash == h && !d.last_paired && d.last_from_event != from_event {
		d.last_paired = true
		return true
	}
	d.last_role = norm_role
	d.last_hash = h
	d.last_len = len(txt)
	d.last_from_event = from_event
	d.last_paired = false
	return false
}

Codex_Line_Kind :: enum u8 {
	Unknown,
	Session_Meta,
	Turn_Context,
	Message,      // response_item/message OR event_msg/(user_message|agent_message)
	Tool_Call,    // response_item/(function_call|custom_tool_call)
	Tool_Output,  // response_item/(function_call_output|custom_tool_call_output)
	Token_Count,  // event_msg/token_count
	Turn_Aborted, // event_msg/turn_aborted
}

Codex_Line_Event :: struct {
	kind:                Codex_Line_Kind,
	raw_type:            string,
	has_payload:         bool,
	timestamp:           string,
	// Session_Meta
	session_id:          string,
	cwd:                 string,
	source:              string,
	has_source:          bool,
	source_is_string:    bool,
	is_subagent:         bool, // has_source && !source_is_string
	payload_timestamp:   string,
	// Model (session_meta, turn_context, response_item)
	model:               string,
	// Message
	role:                string, // "user" or "assistant"
	text:                string, // trimmed text
	from_event:          bool,
	// Tool_Call
	call_id:             string,
	tool_name:           string,
	tool_args:           json.Value, // arguments else input
	// Tool_Output
	tool_output:         string,
	// Token_Count
	has_tokens:          bool,
	input_tokens:        i64,
	output_tokens:       i64,
	cached_input_tokens: i64,
}

// Decodes a parsed Codex rollout JSON object into a flat Codex_Line_Event.
@(private = "package")
codex_transcript_decode_line :: proc(o: json.Object, alloc := context.temp_allocator) -> (ev: Codex_Line_Event) {
	if t, ok := o["type"].(json.String); ok do ev.raw_type = string(t)
	if ts, ok := o["timestamp"].(json.String); ok do ev.timestamp = string(ts)
	pl, pl_ok := o["payload"].(json.Object)
	if !pl_ok do return ev
	ev.has_payload = true

	switch ev.raw_type {
	case "session_meta":
		ev.kind = .Session_Meta
		if s, ok := pl["id"].(json.String); ok do ev.session_id = string(s)
		if s, ok := pl["cwd"].(json.String); ok do ev.cwd = string(s)
		if s, ok := pl["model"].(json.String); ok do ev.model = string(s)
		if s, ok := pl["timestamp"].(json.String); ok do ev.payload_timestamp = string(s)
		if src_val, has_src := pl["source"]; has_src {
			ev.has_source = true
			if s, is_str := src_val.(json.String); is_str {
				ev.source_is_string = true
				ev.source = string(s)
			} else {
				ev.is_subagent = true
			}
		}

	case "turn_context":
		ev.kind = .Turn_Context
		if s, ok := pl["model"].(json.String); ok do ev.model = string(s)

	case "response_item":
		if s, ok := pl["model"].(json.String); ok do ev.model = string(s)
		pt, _ := pl["type"].(json.String)
		switch pt {
		case "message":
			role, _ := pl["role"].(json.String)
			if role != "user" && role != "assistant" do return ev
			tb := strings.builder_make(alloc)
			#partial switch content in pl["content"] {
			case json.String:
				strings.write_string(&tb, string(content))
			case json.Array:
				for part in content {
					po, pok := part.(json.Object)
					if !pok do continue
					part_type, _ := po["type"].(json.String)
					if part_type != "input_text" && part_type != "output_text" && part_type != "text" do continue
					if txt, tok := po["text"].(json.String); tok && len(txt) > 0 {
						if strings.builder_len(tb) > 0 do strings.write_byte(&tb, '\n')
						strings.write_string(&tb, string(txt))
					}
				}
			}
			ev.kind = .Message
			ev.role = string(role)
			ev.text = strings.trim_space(strings.to_string(tb))
			ev.from_event = false

		case "function_call", "custom_tool_call":
			ev.kind = .Tool_Call
			if s, ok := pl["call_id"].(json.String); ok do ev.call_id = string(s)
			if s, ok := pl["name"].(json.String); ok do ev.tool_name = string(s)
			inp := pl["arguments"]
			if inp == nil do inp = pl["input"]
			ev.tool_args = inp

		case "function_call_output", "custom_tool_call_output":
			ev.kind = .Tool_Output
			if s, ok := pl["call_id"].(json.String); ok do ev.call_id = string(s)
			if s, ok := pl["output"].(json.String); ok do ev.tool_output = string(s)
		}

	case "event_msg":
		pt, _ := pl["type"].(json.String)
		switch pt {
		case "token_count":
			ev.kind = .Token_Count
			if info, iok := pl["info"].(json.Object); iok {
				if tot, tok := info["total_token_usage"].(json.Object); tok {
					ev.has_tokens = true
					ev.input_tokens = transcript_json_i64(tot, "input_tokens")
					ev.output_tokens = transcript_json_i64(tot, "output_tokens")
					ev.cached_input_tokens = transcript_json_i64(tot, "cached_input_tokens")
				}
			}

		case "turn_aborted":
			ev.kind = .Turn_Aborted

		case "user_message", "agent_message":
			msg_str, mok := pl["message"].(json.String)
			if !mok do return ev
			ev.kind = .Message
			ev.role = pt == "user_message" ? "user" : "assistant"
			ev.text = strings.trim_space(string(msg_str))
			ev.from_event = true
		}
	}
	return ev
}
