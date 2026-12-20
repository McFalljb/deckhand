package core

// Shared Claude Code JSONL provenance tracker & line decoder (Step 6 PR 6.4).
//
// Serves: `claude_disk.odin` (`found_read`, `transcript_cwd`), `claude_panels.odin`
// (`claude_usage_lines`), `memory_parsers.odin` (`memory_chunk_claude_transcript`),
// and `memory_read_session.odin` (`case "claude"`).

import "base:runtime"
import "core:encoding/json"
import "core:strings"

// Stateful provenance tracker for Claude transcripts so non-human detection only looks at
// opening real conversation lines (non-meta, non-compact, non-attachment user/assistant turns).
// Real human CLI sessions frequently contain later `type:"attachment"` lines with `entrypoint:"sdk-ts"`;
// those must NEVER cause a human session to be dropped. `userType` is intentionally ignored
// (it distinguishes account types like "ant" vs "external", not human vs agent).
@(private = "package")
Claude_Session_Provenance :: struct {
	decided_sc:   bool,
	is_sidechain: bool,
	decided_ep:   bool,
	is_sdk_only:  bool,
}

@(private = "package")
claude_session_check_provenance :: proc(p: ^Claude_Session_Provenance, o: json.Object) -> (stop_session: bool, skip_line: bool) {
	if sc, has_sc := o["isSidechain"].(json.Boolean); has_sc {
		if !p.decided_sc {
			p.decided_sc = true
			p.is_sidechain = bool(sc)
			if p.is_sidechain do return true, true
		}
		if bool(sc) do return false, true
	}

	typ, _ := o["type"].(json.String)
	is_conv := (typ == "user" || typ == "assistant")
	if is_conv {
		if m, _ := o["isMeta"].(json.Boolean); m do is_conv = false
		if m, _ := o["isCompactSummary"].(json.Boolean); m do is_conv = false
	}
	if is_conv {
		if ep, has_ep := o["entrypoint"].(json.String); has_ep && string(ep) != "" {
			if !p.decided_ep {
				p.decided_ep = true
				p.is_sdk_only = (string(ep) == "sdk-ts")
			} else if p.is_sdk_only && string(ep) != "sdk-ts" {
				p.is_sdk_only = false
			}
		} else if !p.decided_ep {
			p.decided_ep = true
			p.is_sdk_only = false
		}
	}
	return false, false
}

@(private = "package")
claude_session_is_non_human :: proc(p: Claude_Session_Provenance) -> bool {
	return p.is_sidechain || p.is_sdk_only
}

Claude_Line_Kind :: enum u8 {
	Unknown,
	Custom_Title,
	Ai_Title,
	Summary,
	Compact_Boundary,
	Message, // type == "user" or "assistant", !isMeta, !isCompactSummary, valid message + role
}

Claude_Tool_Use :: struct {
	id:    string,
	name:  string,
	input: json.Value,
	raw:   json.Object,
}

Claude_Tool_Result :: struct {
	tool_use_id: string,
	is_error:    bool,
	has_status:  bool,
	text:        string,
}

Claude_Line_Usage :: struct {
	present:        bool,
	input_tokens:   i64,
	output_tokens:  i64,
	cache_read:     i64,
	cache_creation: i64,
	cost_usd:       f64,
}

Claude_Line_Event :: struct {
	kind:               Claude_Line_Kind,
	raw_type:           string,
	cwd:                string,
	has_is_sidechain:   bool,
	is_sidechain:       bool,
	is_meta:            bool,
	is_compact_summary: bool,
	timestamp:          string,
	outer_model:        string,
	// Title events
	has_title:          bool,
	title:              string,
	// Message metadata (populated whenever message object is present)
	has_message:        bool,
	role:               string,
	msg_id:             string,
	msg_model:          string,
	stop_reason:        string,
	is_api_error:       bool,
	error_str:          string,
	has_thinking:       bool,
	first_text:         string, // first "text" part (or string content) for title scanning
	text:               string, // all non-empty "text" parts joined by '\n' (trimmed)
	tool_uses:          []Claude_Tool_Use,
	tool_results:       []Claude_Tool_Result,
	usage:              Claude_Line_Usage,
}

// Decodes a parsed Claude Code transcript JSON object into a flat Claude_Line_Event.
@(private = "package")
claude_transcript_decode_line :: proc(
	o: json.Object,
	alloc := context.temp_allocator,
	decode_text := true,
	decode_tools := true,
) -> (ev: Claude_Line_Event) {
	if t, ok := o["type"].(json.String); ok do ev.raw_type = string(t)
	if c, ok := o["cwd"].(json.String); ok do ev.cwd = string(c)
	if sc, has := o["isSidechain"].(json.Boolean); has {
		ev.has_is_sidechain = true
		ev.is_sidechain = bool(sc)
	}
	if m, _ := o["isMeta"].(json.Boolean); m do ev.is_meta = true
	if m, _ := o["isCompactSummary"].(json.Boolean); m do ev.is_compact_summary = true
	if ts, ok := o["timestamp"].(json.String); ok do ev.timestamp = string(ts)
	if m, ok := o["model"].(json.String); ok do ev.outer_model = string(m)

	switch ev.raw_type {
	case "custom-title":
		ev.kind = .Custom_Title
		if t, ok := o["customTitle"].(json.String); ok {
			ev.has_title = true
			ev.title = string(t)
		}
		return ev
	case "ai-title":
		ev.kind = .Ai_Title
		if t, ok := o["aiTitle"].(json.String); ok {
			ev.has_title = true
			ev.title = string(t)
		}
		return ev
	case "summary":
		ev.kind = .Summary
		if t, ok := o["summary"].(json.String); ok {
			ev.has_title = true
			ev.title = string(t)
		}
		return ev
	case "system":
		if sub, ok := o["subtype"].(json.String); ok && sub == "compact_boundary" {
			ev.kind = .Compact_Boundary
		}
		return ev
	}

	msg, msg_ok := o["message"].(json.Object)
	if !msg_ok do return ev
	ev.has_message = true
	if m, ok := msg["model"].(json.String); ok do ev.msg_model = string(m)
	if r, ok := msg["role"].(json.String); ok do ev.role = string(r)
	if id, ok := msg["id"].(json.String); ok do ev.msg_id = string(id)
	if sr, ok := msg["stop_reason"].(json.String); ok do ev.stop_reason = string(sr)
	if ae, _ := o["isApiErrorMessage"].(json.Boolean); ae do ev.is_api_error = true
	if es, ok := o["error"].(json.String); ok do ev.error_str = string(es)

	if ev.role == "assistant" {
		if u, uok := msg["usage"].(json.Object); uok {
			cost := transcript_json_f64(o, "costUSD")
			if cost <= 0 do cost = transcript_json_f64(msg, "costUSD")
			ev.usage = Claude_Line_Usage{
				present        = true,
				input_tokens   = transcript_json_i64(u, "input_tokens"),
				output_tokens  = transcript_json_i64(u, "output_tokens"),
				cache_read     = transcript_json_i64(u, "cache_read_input_tokens"),
				cache_creation = transcript_json_i64(u, "cache_creation_input_tokens"),
				cost_usd       = cost,
			}
		}
	}

	is_conv_msg := (ev.raw_type == "user" || ev.raw_type == "assistant") &&
	               !ev.is_meta && !ev.is_compact_summary &&
	               (ev.role == "user" || ev.role == "assistant")
	if is_conv_msg do ev.kind = .Message

	// Scan message.content for thinking (assistant usage) and/or text & tool parts (conv messages).
	want_content := is_conv_msg && (decode_text || decode_tools)
	if !want_content && ev.role != "assistant" do return ev

	tb := strings.builder_make(alloc)
	uses: [dynamic]Claude_Tool_Use
	results: [dynamic]Claude_Tool_Result
	if is_conv_msg && decode_tools {
		uses = make([dynamic]Claude_Tool_Use, 0, 2, alloc)
		results = make([dynamic]Claude_Tool_Result, 0, 2, alloc)
	}
	got_first := false

	#partial switch content in msg["content"] {
	case json.String:
		if is_conv_msg && decode_text {
			ev.first_text = string(content)
			strings.write_string(&tb, string(content))
		}
	case json.Array:
		for part in content {
			po, pok := part.(json.Object)
			if !pok do continue
			pt, _ := po["type"].(json.String)
			switch pt {
			case "thinking", "redacted_thinking":
				ev.has_thinking = true
			case "text":
				if is_conv_msg && decode_text {
					txt, tok := po["text"].(json.String)
					if !got_first {
						got_first = true
						ev.first_text = string(txt)
					}
					if tok && len(txt) > 0 {
						if strings.builder_len(tb) > 0 do strings.write_byte(&tb, '\n')
						strings.write_string(&tb, string(txt))
					}
				}
			case "tool_use":
				if is_conv_msg && decode_tools {
					tid, _ := po["id"].(json.String)
					tname, _ := po["name"].(json.String)
					append(&uses, Claude_Tool_Use{id = string(tid), name = string(tname), input = po["input"], raw = po})
				}
			case "tool_result":
				if is_conv_msg && decode_tools {
					tid, _ := po["tool_use_id"].(json.String)
					is_err, has_st := po["is_error"].(json.Boolean)
					out_txt := transcript_json_text_content(po["content"], alloc)
					append(&results, Claude_Tool_Result{
						tool_use_id = string(tid),
						is_error    = bool(is_err),
						has_status  = has_st,
						text        = out_txt,
					})
				}
			}
		}
	}

	if is_conv_msg && decode_text {
		ev.text = strings.trim_space(strings.to_string(tb))
	}
	if len(uses) > 0 do ev.tool_uses = uses[:]
	if len(results) > 0 do ev.tool_results = results[:]
	return ev
}
