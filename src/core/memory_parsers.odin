package core

// Transcript JSONL parsers for Atlas FTS5 search (src/core/memory_index.odin):
//   - Claude Code:  <claude_dir>/projects/<slug>/*.jsonl
//   - pi:           <pi_agent_dir>/sessions/<encoded-cwd>/<timestamp>_<id>.jsonl
//   - Codex:        <codex_home>/sessions/YYYY/MM/DD/rollout-<time>-<uuid>.jsonl
//
// All parsers run inside the per-source scratch arena (context.temp_allocator bound to scratch),
// read regular non-symlink files via memory_read_regular_file (O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC,
// S_ISREG, size cap, credential inode check), skip corrupt/oversized lines safely, and redact
// every turn with memory_redact BEFORE splitting into bounded chunks.

import "base:runtime"
import "core:encoding/json"
import "core:strings"
import jg "../jsonguard"

@(private = "file")
Memory_Turn :: struct {
	idx:  int,
	date: string,
	role: string, // "user" or "assistant"
	text: string,
}

// Emits redacted, bounded chunks for a parsed sequence of conversation turns.
// Redacts each turn with memory_redact BEFORE splitting into bounded sub-chunks so secrets
// or PEM blocks spanning sub-chunk boundaries never leak.
@(private = "file")
memory_emit_turn_chunks :: proc(
	src: Memory_Source,
	title: string,
	turns: []Memory_Turn,
	alloc: runtime.Allocator,
) -> [dynamic]Memory_Chunk {
	chunks := make([dynamic]Memory_Chunk, alloc)
	for tr in turns {
		prefix := tr.role == "user" ? "User: " : "Assistant: "
		full := memory_redact(strings.concatenate({prefix, tr.text}, alloc), alloc)
		if len(full) <= MEMORY_CHUNK_MAX_BYTES {
			append(&chunks, Memory_Chunk{
				chunk_id  = memory_chunk_id(src.kind, src.path, tr.idx, tr.idx, 0, alloc),
				date      = tr.date,
				title     = title,
				start_pos = tr.idx,
				end_pos   = tr.idx,
				body      = full,
			})
		} else {
			sub := 0
			off := 0
			for off < len(full) {
				piece := cut_utf8(full[off:], MEMORY_CHUNK_MAX_BYTES)
				if len(piece) == 0 do break
				append(&chunks, Memory_Chunk{
					chunk_id  = memory_chunk_id(src.kind, src.path, tr.idx, tr.idx, sub, alloc),
					date      = tr.date,
					title     = title,
					start_pos = tr.idx,
					end_pos   = tr.idx,
					body      = piece,
				})
				off += len(piece)
				sub += 1
			}
		}
	}
	return chunks
}

// Shared guarded JSON object parser for transcript JSONL lines (line cap + depth check first).
@(private = "package")
memory_parse_jsonl_object :: proc(line: string, alloc: runtime.Allocator) -> (o: json.Object, ok: bool) {
	if len(line) < 2 || line[0] != '{' do return nil, false
	if len(line) > CLAUDE_DISK_CHUNK || !json_depth_ok(line) do return nil, false
	v, perr := jg.parse(transmute([]u8)line, .JSON, false, alloc)
	if perr != nil do return nil, false
	o, ok = v.(json.Object)
	return o, ok
}

// Canonicalizes a transcript's cwd into a project_path (falling back to raw cwd if missing on disk).
@(private = "file")
memory_canonical_cwd :: proc(cwd: string, alloc: runtime.Allocator) -> string {
	if cwd == "" do return ""
	real := fs_real(cwd, alloc)
	return real != "" ? real : cwd
}

// Extracts the first line of a user message for fallback session titles.
@(private = "file")
memory_first_line :: proc(s: string) -> string {
	if nl := strings.index_byte(s, '\n'); nl >= 0 do return s[:nl]
	return s
}

// ---- Claude Code JSONL parser ----

@(private = "package")
memory_chunk_claude_transcript :: proc(
	src: Memory_Source,
	alloc: runtime.Allocator,
	has_cred_snapshot := false,
	cred_ids: []Cred_Id = nil,
) -> (chunks: [dynamic]Memory_Chunk, title, project_path: string, read_stamp: Disk_Stamp, read_ok: bool) {
	data, st, ok := memory_read_regular_file(
		src.path,
		MEMORY_MAX_TRANSCRIPT_BYTES,
		check_cred = true,
		has_cred_snapshot = has_cred_snapshot,
		cred_ids = cred_ids,
		expect_root_real = src.root_real,
		allocator = alloc,
	)
	if !ok do return nil, "", "", {}, false
	read_stamp = st

	file_date := strings.clone(date_from_ns(read_stamp.mtime), alloc)
	first_prompt, custom_title, ai_title, summary_title: string
	cwd := ""
	decided_sc := false
	is_sidechain := false

	turns := make([dynamic]Memory_Turn, alloc)
	turn_idx := 0

	rest := string(data)
	for len(rest) > 0 {
		nl := strings.index_byte(rest, '\n')
		line: string
		if nl < 0 {
			line = rest
			rest = ""
		} else {
			line = rest[:nl]
			rest = rest[nl + 1:]
		}
		line = strings.trim_right(line, "\r")
		o, o_ok := memory_parse_jsonl_object(line, alloc)
		if !o_ok do continue

		if c, cok := o["cwd"].(json.String); cok && cwd == "" {
			cwd = string(c)
		}
		if sc, has_sc := o["isSidechain"].(json.Boolean); has_sc {
			if !decided_sc {
				decided_sc = true
				is_sidechain = bool(sc)
				if is_sidechain do return nil, "", "", read_stamp, true // valid sidechain skipped (read_ok = true)
			}
			if bool(sc) do continue
		}

		typ, _ := o["type"].(json.String)
		switch typ {
		case "custom-title":
			if t, tok := o["customTitle"].(json.String); tok do custom_title = string(t)
			continue
		case "ai-title":
			if t, tok := o["aiTitle"].(json.String); tok do ai_title = string(t)
			continue
		case "summary":
			if t, tok := o["summary"].(json.String); tok do summary_title = string(t)
			continue
		}
		if typ != "user" && typ != "assistant" do continue
		if m, _ := o["isMeta"].(json.Boolean); m do continue
		if m, _ := o["isCompactSummary"].(json.Boolean); m do continue

		msg, msg_ok := o["message"].(json.Object)
		if !msg_ok do continue
		role, _ := msg["role"].(json.String)
		if role != "user" && role != "assistant" do continue

		tb := strings.builder_make(alloc)
		#partial switch c in msg["content"] {
		case json.String:
			strings.write_string(&tb, string(c))
		case json.Array:
			for part in c {
				po, pok := part.(json.Object)
				if !pok do continue
				if pt, _ := po["type"].(json.String); pt != "text" do continue
				if txt, tok := po["text"].(json.String); tok && len(txt) > 0 {
					if strings.builder_len(tb) > 0 do strings.write_byte(&tb, '\n')
					strings.write_string(&tb, string(txt))
				}
			}
		}
		txt := strings.trim_space(strings.to_string(tb))
		if txt == "" do continue
		if role == "user" {
			skip := false
			for pre in ([]string{
				"<command-name>", "<command-message>", "<command-args>",
				"<local-command-stdout>", "<local-command-stderr>", "<local-command-caveat>",
				"<bash-input>", "<bash-stdout>", "<bash-stderr>",
				"<system-reminder>", "<user-memory-input>", "[Request interrupted", "Caveat:",
			}) {
				if strings.has_prefix(txt, pre) {
					skip = true
					break
				}
			}
			if skip do continue
			if first_prompt == "" do first_prompt = memory_first_line(txt)
		}

		ts_date := file_date
		if ts, tok := o["timestamp"].(json.String); tok {
			if d := date_from_str(string(ts)); d != "" do ts_date = strings.clone(d, alloc)
		}

		turn_idx += 1
		append(&turns, Memory_Turn{idx = turn_idx, date = ts_date, role = role, text = txt})
	}

	if is_sidechain do return nil, "", "", read_stamp, true

	raw_title := custom_title
	if raw_title == "" do raw_title = first_prompt
	if raw_title == "" do raw_title = ai_title
	if raw_title == "" do raw_title = summary_title
	title = cut_utf8(memory_sanitize_title(raw_title, alloc), CLAUDE_TITLE_MAX)
	if title == "" do title = "Claude session"

	project_path = memory_canonical_cwd(cwd, alloc)
	chunks = memory_emit_turn_chunks(src, title, turns[:], alloc)
	return chunks, title, project_path, read_stamp, true
}

// ---- pi JSONL parser ----
//
// Format (<pi_agent_dir>/sessions/<encoded-cwd>/<timestamp>_<id>.jsonl):
//   - {"type":"session","id":"...","timestamp":"2026-11-28T10:00:00.000Z","cwd":"/path/to/proj"}
//   - {"type":"session_info","name":"Renamed session"}  (latest wins; empty clears)
//   - {"type":"custom","customType":"pi-goal","data":{"goal":{"objective":"..."}}}
//   - {"type":"message","timestamp":"...","message":{"role":"user"|"assistant","content":...}}
//     where content is a string or an array of {type:"text", text:"..."} blocks
//     (thinking / toolCall / image blocks are skipped).

@(private = "package")
memory_chunk_pi_transcript :: proc(
	src: Memory_Source,
	alloc: runtime.Allocator,
	has_cred_snapshot := false,
	cred_ids: []Cred_Id = nil,
) -> (chunks: [dynamic]Memory_Chunk, title, project_path: string, read_stamp: Disk_Stamp, read_ok: bool) {
	data, st, ok := memory_read_regular_file(
		src.path,
		MEMORY_MAX_TRANSCRIPT_BYTES,
		check_cred = true,
		has_cred_snapshot = has_cred_snapshot,
		cred_ids = cred_ids,
		expect_root_real = src.root_real,
		allocator = alloc,
	)
	if !ok do return nil, "", "", {}, false
	read_stamp = st

	file_date := strings.clone(date_from_ns(read_stamp.mtime), alloc)
	header_date := ""
	session_name := ""
	first_prompt := ""
	goal_title := ""
	cwd := ""

	turns := make([dynamic]Memory_Turn, alloc)
	turn_idx := 0

	rest := string(data)
	for len(rest) > 0 {
		nl := strings.index_byte(rest, '\n')
		line: string
		if nl < 0 {
			line = rest
			rest = ""
		} else {
			line = rest[:nl]
			rest = rest[nl + 1:]
		}
		line = strings.trim_right(line, "\r")
		o, o_ok := memory_parse_jsonl_object(line, alloc)
		if !o_ok do continue

		typ, _ := o["type"].(json.String)
		switch typ {
		case "session":
			if c, cok := o["cwd"].(json.String); cok && cwd == "" {
				cwd = string(c)
			}
			if ts, tok := o["timestamp"].(json.String); tok && header_date == "" {
				if d := date_from_str(string(ts)); d != "" do header_date = strings.clone(d, alloc)
			}
			continue
		case "session_info":
			// Latest session_info entry wins; an empty name clears an earlier name (matches titles.odin).
			if n, nok := o["name"].(json.String); nok {
				session_name = strings.trim_space(string(n))
			}
			continue
		case "custom":
			if goal_title == "" {
				if ct, _ := o["customType"].(json.String); ct == "pi-goal" {
					if d, dok := o["data"].(json.Object); dok {
						if g, gok := d["goal"].(json.Object); gok {
							if obj, ook := g["objective"].(json.String); ook {
								goal_title = strings.trim_space(string(obj))
							}
						}
					}
				}
			}
			continue
		case "message":
			msg, msg_ok := o["message"].(json.Object)
			if !msg_ok do continue
			role, _ := msg["role"].(json.String)
			if role != "user" && role != "assistant" do continue

			tb := strings.builder_make(alloc)
			#partial switch c in msg["content"] {
			case json.String:
				strings.write_string(&tb, string(c))
			case json.Array:
				for part in c {
					po, pok := part.(json.Object)
					if !pok do continue
					if pt, _ := po["type"].(json.String); pt != "text" do continue
					if txt, tok := po["text"].(json.String); tok && len(txt) > 0 {
						if strings.builder_len(tb) > 0 do strings.write_byte(&tb, '\n')
						strings.write_string(&tb, string(txt))
					}
				}
			}
			txt := strings.trim_space(strings.to_string(tb))
			if txt == "" do continue

			if role == "user" && first_prompt == "" {
				first_prompt = memory_first_line(txt)
			}

			ts_date := ""
			if ts, tok := o["timestamp"].(json.String); tok {
				if d := date_from_str(string(ts)); d != "" do ts_date = strings.clone(d, alloc)
			}
			if ts_date == "" {
				ms: i64 = 0
				#partial switch x in msg["timestamp"] {
				case json.Integer: ms = i64(x)
				case json.Float:   ms = i64(x)
				}
				if ms > 0 {
					ns := ms > 1_000_000_000_000 ? ms * 1_000_000 : ms * 1_000_000_000
					if d := date_from_ns(ns); d != "" do ts_date = strings.clone(d, alloc)
				}
			}
			if ts_date == "" do ts_date = header_date != "" ? header_date : file_date

			turn_idx += 1
			append(&turns, Memory_Turn{idx = turn_idx, date = ts_date, role = role, text = txt})
		}
	}

	raw_title := session_name
	if raw_title == "" do raw_title = first_prompt
	if raw_title == "" do raw_title = goal_title
	title = cut_utf8(memory_sanitize_title(raw_title, alloc), CLAUDE_TITLE_MAX)
	if title == "" do title = "Pi session"

	project_path = memory_canonical_cwd(cwd, alloc)
	chunks = memory_emit_turn_chunks(src, title, turns[:], alloc)
	return chunks, title, project_path, read_stamp, true
}

// ---- Codex rollout JSONL parser ----
//
// Format (<codex_home>/sessions/YYYY/MM/DD/rollout-<time>-<uuid>.jsonl):
//   - {"timestamp":"...","type":"session_meta","payload":{"id":"...","cwd":"/path","source":"cli"|"vscode"|{...}}}
//     (object source such as {"subagent":...} is a subagent rollout and is skipped)
//   - {"timestamp":"...","type":"response_item","payload":{"type":"message","role":"user"|"assistant",
//      "content":[{"type":"input_text"|"output_text"|"text","text":"..."}]}}
//   - {"timestamp":"...","type":"event_msg","payload":{"type":"user_message"|"agent_message","message":"..."}}
//
// Codex rollouts often emit both response_item and event_msg for the same turn; we prefer
// response_item turns when present and fall back to event_msg turns otherwise to avoid
// duplicate indexing.

@(private = "package")
codex_user_boilerplate :: proc(txt: string) -> bool {
	for pre in ([]string{
		"<environment_context>",
		"<INSTRUCTIONS>",
		"# AGENTS.md instructions for ",
		"<turn_aborted>",
		"<permissions instructions>",
		"<collaboration_mode>",
	}) {
		if strings.has_prefix(txt, pre) do return true
	}
	return false
}

// Indexes plain `.jsonl` Codex rollouts (compressed `.jsonl.zst` rollouts are not indexed).
@(private = "package")
memory_chunk_codex_transcript :: proc(
	src: Memory_Source,
	alloc: runtime.Allocator,
	has_cred_snapshot := false,
	cred_ids: []Cred_Id = nil,
) -> (chunks: [dynamic]Memory_Chunk, title, project_path: string, read_stamp: Disk_Stamp, read_ok: bool) {
	data, st, ok := memory_read_regular_file(
		src.path,
		MEMORY_MAX_TRANSCRIPT_BYTES,
		check_cred = true,
		has_cred_snapshot = has_cred_snapshot,
		cred_ids = cred_ids,
		expect_root_real = src.root_real,
		allocator = alloc,
	)
	if !ok do return nil, "", "", {}, false
	read_stamp = st

	file_date := strings.clone(date_from_ns(read_stamp.mtime), alloc)
	header_date := ""
	cwd := ""
	saw_session_meta := false
	is_subagent := false

	// Single chronological turn list with adjacent-only response_item <-> event_msg deduplication.
	// If a response_item line is skipped (e.g. >64 KiB base64 image), its short event_msg mirror
	// survives without losing the turn, while adjacent response_item + event_msg pairs are deduped.
	turns := make([dynamic]Memory_Turn, alloc)
	turn_idx := 0
	last_from_event := false
	last_paired := false

	add_turn :: proc(turns: ^[dynamic]Memory_Turn, turn_idx: ^int, last_from_event, last_paired: ^bool, role, txt, ts_date: string, from_event: bool) {
		if len(turns^) > 0 {
			prev := turns^[len(turns^) - 1]
			if prev.role == role && prev.text == txt && !last_paired^ && last_from_event^ != from_event {
				last_paired^ = true
				return
			}
		}
		turn_idx^ += 1
		append(turns, Memory_Turn{idx = turn_idx^, date = ts_date, role = role, text = txt})
		last_from_event^ = from_event
		last_paired^ = false
	}

	rest := string(data)
	for len(rest) > 0 {
		nl := strings.index_byte(rest, '\n')
		line: string
		if nl < 0 {
			line = rest
			rest = ""
		} else {
			line = rest[:nl]
			rest = rest[nl + 1:]
		}
		line = strings.trim_right(line, "\r")
		if len(strings.trim_space(line)) == 0 do continue
		o, o_ok := memory_parse_jsonl_object(line, alloc)
		if !o_ok {
			// Fail closed if session_meta has not been parsed yet so an unreadable/oversized header
			// can never bypass subagent exclusion. Once session_meta is parsed, oversized message
			// lines (e.g. base64 images) are safely skipped even if their text mentions "session_meta".
			if !saw_session_meta {
				return nil, "", "", read_stamp, true
			}
			continue
		}

		typ, _ := o["type"].(json.String)
		pl, pl_ok := o["payload"].(json.Object)
		if !pl_ok {
			if typ == "session_meta" do return nil, "", "", read_stamp, true
			continue
		}

		entry_date := ""
		if ts, tok := o["timestamp"].(json.String); tok {
			if d := date_from_str(string(ts)); d != "" do entry_date = strings.clone(d, alloc)
		}

		switch typ {
		case "session_meta":
			saw_session_meta = true
			if c, cok := pl["cwd"].(json.String); cok && cwd == "" {
				cwd = string(c)
			}
			if header_date == "" {
				if entry_date != "" {
					header_date = entry_date
				} else if ts, tok := pl["timestamp"].(json.String); tok {
					if d := date_from_str(string(ts)); d != "" do header_date = strings.clone(d, alloc)
				}
			}
			// A non-string source (e.g. {"subagent": ...}) is a subagent rollout: skip cleanly.
			if src_val, has_src := pl["source"]; has_src {
				if _, is_str := src_val.(json.String); !is_str {
					is_subagent = true
					return nil, "", "", read_stamp, true
				}
			}

		case "response_item":
			pt, _ := pl["type"].(json.String)
			if pt != "message" do continue
			role, _ := pl["role"].(json.String)
			if role != "user" && role != "assistant" do continue

			tb := strings.builder_make(alloc)
			#partial switch c in pl["content"] {
			case json.String:
				strings.write_string(&tb, string(c))
			case json.Array:
				for part in c {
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
			txt := strings.trim_space(strings.to_string(tb))
			if txt == "" do continue
			if role == "user" && codex_user_boilerplate(txt) do continue

			ts_date := entry_date != "" ? entry_date : (header_date != "" ? header_date : file_date)
			add_turn(&turns, &turn_idx, &last_from_event, &last_paired, role, txt, ts_date, from_event = false)

		case "event_msg":
			pt, _ := pl["type"].(json.String)
			role := ""
			if pt == "user_message" do role = "user"
			else if pt == "agent_message" do role = "assistant"
			else do continue

			msg_str, mok := pl["message"].(json.String)
			if !mok do continue
			txt := strings.trim_space(string(msg_str))
			if txt == "" do continue
			if role == "user" && codex_user_boilerplate(txt) do continue

			ts_date := entry_date != "" ? entry_date : (header_date != "" ? header_date : file_date)
			add_turn(&turns, &turn_idx, &last_from_event, &last_paired, role, txt, ts_date, from_event = true)
		}
	}

	if is_subagent || !saw_session_meta do return nil, "", "", read_stamp, true

	first_prompt := ""
	for tr in turns {
		if tr.role == "user" {
			first_prompt = memory_first_line(tr.text)
			break
		}
	}

	title = cut_utf8(memory_sanitize_title(first_prompt, alloc), CLAUDE_TITLE_MAX)
	if title == "" do title = "Codex session"

	project_path = memory_canonical_cwd(cwd, alloc)
	chunks = memory_emit_turn_chunks(src, title, turns[:], alloc)
	return chunks, title, project_path, read_stamp, true
}
