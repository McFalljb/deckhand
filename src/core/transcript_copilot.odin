package core

// Shared Copilot CLI events.jsonl line decoder (Step 6 PR 6.4).
//
// Serves: `memory_parsers.odin` (`memory_chunk_copilot_transcript`) and
// `memory_read_session.odin` (`case "copilot"`). Enforces one authoritative rule
// for top-level `assistant.message` (skipping subagent replies with `parentToolCallId != ""`)
// and `tool.execution_start` / `tool.execution_complete` extraction so turn numbering
// stays 1:1 between FTS indexing and read-session windows.

import "core:encoding/json"
import "core:strings"

Copilot_Line_Kind :: enum u8 {
	Unknown,
	Session_Start,
	Session_Resume,
	Model_Change,
	Abort,
	User_Message,
	Assistant_Message, // top-level only (parentToolCallId == "")
	Tool_Execution_Start,
	Tool_Execution_Complete,
	Skill_Invoked,
}

Copilot_Line_Event :: struct {
	kind:           Copilot_Line_Kind,
	raw_type:       string,
	timestamp:      string,
	// Session_Start / Session_Resume
	session_id:     string,
	cwd:            string, // data.context.cwd else data.cwd (absolute only)
	selected_model: string,
	start_time:     string,
	// Model_Change / Assistant_Message
	model:          string,
	// User_Message / Assistant_Message
	text:           string, // trimmed content
	// Tool_Execution_Start / Tool_Execution_Complete
	tool_call_id:   string,
	tool_name:      string, // data.toolName else data.name
	tool_args:      json.Value,
	tool_is_error:  bool,
	tool_output:    string,
	// Skill_Invoked
	skill_name:     string,
	skill_path:     string,
}

@(private = "file")
copilot_event_cwd :: proc(data: json.Object) -> string {
	if cx, ok := data["context"].(json.Object); ok {
		if s, sok := cx["cwd"].(json.String); sok && strings.has_prefix(string(s), "/") do return string(s)
	}
	if s, sok := data["cwd"].(json.String); sok && strings.has_prefix(string(s), "/") do return string(s)
	return ""
}

// Decodes a parsed Copilot CLI events.jsonl JSON object into a flat Copilot_Line_Event.
// Returns ok = false when `type` is missing/empty or `data` is not an object.
@(private = "package")
copilot_transcript_decode_line :: proc(o: json.Object) -> (ev: Copilot_Line_Event, ok: bool) {
	typ, _ := o["type"].(json.String)
	data, data_ok := o["data"].(json.Object)
	if typ == "" || !data_ok do return ev, false

	ev.raw_type = string(typ)
	if ts, tok := o["timestamp"].(json.String); tok do ev.timestamp = string(ts)

	switch ev.raw_type {
	case "session.start", "session.resume":
		ev.kind = ev.raw_type == "session.start" ? .Session_Start : .Session_Resume
		if s, sok := data["sessionId"].(json.String); sok do ev.session_id = strings.trim_space(string(s))
		ev.cwd = copilot_event_cwd(data)
		if m, mok := data["selectedModel"].(json.String); mok do ev.selected_model = string(m)
		if st, stok := data["startTime"].(json.String); stok do ev.start_time = string(st)

	case "session.model_change":
		ev.kind = .Model_Change
		if m, mok := data["newModel"].(json.String); mok do ev.model = string(m)

	case "abort":
		ev.kind = .Abort

	case "user.message":
		ev.kind = .User_Message
		if s, sok := data["content"].(json.String); sok {
			ev.text = strings.trim_space(string(s))
		}

	case "assistant.message":
		// A subagent's reply (inside a task tool call) is not this session's conversation.
		if p, pok := data["parentToolCallId"].(json.String); pok && p != "" do return ev, true
		ev.kind = .Assistant_Message
		if m, mok := data["model"].(json.String); mok do ev.model = string(m)
		if s, sok := data["content"].(json.String); sok {
			ev.text = strings.trim_space(string(s))
		}

	case "tool.execution_start":
		ev.kind = .Tool_Execution_Start
		if s, sok := data["toolCallId"].(json.String); sok do ev.tool_call_id = string(s)
		tname, _ := data["toolName"].(json.String)
		if tname == "" do tname, _ = data["name"].(json.String)
		ev.tool_name = string(tname)
		ev.tool_args = data["arguments"]

	case "tool.execution_complete":
		ev.kind = .Tool_Execution_Complete
		if s, sok := data["toolCallId"].(json.String); sok do ev.tool_call_id = string(s)
		if ok_v, has := data["success"].(json.Boolean); has do ev.tool_is_error = !bool(ok_v)
		if res, rok := data["result"].(json.Object); rok {
			if s, sok := res["content"].(json.String); sok do ev.tool_output = string(s)
		} else if s, sok := data["result"].(json.String); sok {
			ev.tool_output = string(s)
		}
		if eo, eok := data["error"].(json.Object); eok {
			ev.tool_is_error = true
			if m, mok := eo["message"].(json.String); mok && m != "" do ev.tool_output = string(m)
		} else if es, eok := data["error"].(json.String); eok && es != "" {
			ev.tool_is_error = true
			ev.tool_output = string(es)
		}

	case "skill.invoked":
		ev.kind = .Skill_Invoked
		if n, nok := data["name"].(json.String); nok do ev.skill_name = string(n)
		if p, pok := data["path"].(json.String); pok do ev.skill_path = string(p)
	}
	return ev, true
}
