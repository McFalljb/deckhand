package core

// A tab's prompts from its harness's own conversation history, for the prompt rail's backfill
// (prompt_marks.odin): the prompts the user sent before the marks' terminal began (a reload, a
// restart, a resume, a core that adopted the terminal). The sources:
//
//   - pi: the session file the bridge reported (Open_Session.session_file, pi.session), its
//     `{"type":"message","message":{"role":"user","content":…}}` entries.
//   - Claude Code: the transcript its SessionStart hook reported (the history entry's transcript,
//     claude_transcript_file: only under a Claude account's projects/), its `{"type":"user",
//     "message":{"role":"user","content":…}}` lines, less the sidechain (a subagent's), meta and
//     compaction-summary ones.
//   - Codex, Copilot: none (Deckhand keeps no path to their rollout files for a tab): their tabs'
//     marks are the live ones.
//
// From both: the text parts only (a tool result is no prompt), less the harness's own notices
// (transcript_is_automated_notice: slash commands' <command-name>, bash input, system reminders,
// compaction notices), slash commands and interruptions; one per prompt, oldest first, the
// newest PROMPT_MARKS_MAX. The file is read from its end, at most PROMPT_HISTORY_READ_MAX bytes,
// without following a symlink and never blocking (a FIFO is refused).

import "core:encoding/json"
import "core:strings"
import "core:time"

PROMPT_HISTORY_READ_MAX :: 8 * 1024 * 1024

Prompt_History_Kind :: enum {
	None,
	Pi,
	Claude,
}

// One prompt from a history (temp).
Prompt_History :: struct {
	text: string,
	at:   time.Time, // {} when the entry had no time
}

// Where tab_id's history is: its file and format; .None when there is none to read (yet).
prompt_history_source :: proc(tab_id: u64) -> (path: string, kind: Prompt_History_Kind) {
	s, tab, i := find_tab(tab_id)
	if tab == nil || !prompt_tab(tab) do return "", .None
	#partial switch k in tab.kind {
	case Pi_Tab:
		if i != 0 || s.agent != .Pi || !strings.has_suffix(s.session_file, ".jsonl") do return "", .None
		return s.session_file, .Pi
	case Claude_Tab:
		if k.harness != .Claude || k.session_id == "" do return "", .None
		rec, _ := claude_record(k.session_id)
		if rec == nil do return "", .None
		p, _ := claude_transcript_file(rec)
		if p == "" do return "", .None
		return p, .Claude
	}
	return "", .None
}

// The prompts in the file at path (temp; nil when it cannot be read).
prompt_history_read :: proc(path: string, kind: Prompt_History_Kind) -> []Prompt_History {
	data, ok := review_read_text_bounded(path, PROMPT_HISTORY_READ_MAX, nofollow = true, tail = true)
	if !ok do return nil
	return prompt_history_parse(kind, data)
}

// The prompts in data, JSON lines of kind's format (temp; a broken line is skipped).
prompt_history_parse :: proc(kind: Prompt_History_Kind, data: string) -> []Prompt_History {
	out := make([dynamic]Prompt_History, context.temp_allocator)
	text := data
	for line in strings.split_lines_iterator(&text) {
		if !strings.contains(line, `"user"`) do continue // the cheap test first: most lines are not the user's
		o, is := memory_parse_jsonl_object(line, context.temp_allocator) // guarded: its size and depth first
		if !is do continue
		msg: json.Object
		switch kind {
		case .None:
			return nil
		case .Pi:
			if t, _ := o["type"].(json.String); t != "message" do continue
			msg, is = o["message"].(json.Object)
		case .Claude:
			if t, _ := o["type"].(json.String); t != "user" do continue
			if b, _ := o["isSidechain"].(json.Boolean); b do continue
			if b, _ := o["isMeta"].(json.Boolean); b do continue
			if b, _ := o["isCompactSummary"].(json.Boolean); b do continue
			msg, is = o["message"].(json.Object)
		}
		if !is do continue
		if r, _ := msg["role"].(json.String); r != "user" do continue
		said := prompt_history_text(msg["content"])
		if !prompt_history_prompt(said) do continue
		at: time.Time
		if ts, has := o["timestamp"].(json.String); has {
			if ms := tool_calls_parse_iso_ms(string(ts)); ms > 0 do at = time.from_nanoseconds(ms * 1_000_000)
		}
		if at == {} {
			#partial switch x in msg["timestamp"] {
			case json.Integer: if x > 0 do at = time.from_nanoseconds(i64(x) * 1_000_000)
			case json.Float:   if x > 0 do at = time.from_nanoseconds(i64(x) * 1_000_000)
			}
		}
		append(&out, Prompt_History{text = said, at = at})
	}
	if len(out) > PROMPT_MARKS_MAX do return out[len(out) - PROMPT_MARKS_MAX:]
	return out[:]
}

// A message's content as the user's words: a string, or its text parts joined (temp; "" when it
// has none: a tool result, an image alone).
@(private = "file")
prompt_history_text :: proc(content: json.Value) -> string {
	#partial switch c in content {
	case json.String:
		return string(c)
	case json.Array:
		b := strings.builder_make(context.temp_allocator)
		for part in c {
			po, is := part.(json.Object)
			if !is do continue
			if t, _ := po["type"].(json.String); t != "text" do continue
			if s, ok := po["text"].(json.String); ok && s != "" {
				if strings.builder_len(b) > 0 do strings.write_byte(&b, '\n')
				strings.write_string(&b, string(s))
			}
		}
		return strings.to_string(b)
	}
	return ""
}

// Whether a user message's text is a prompt the user typed: not empty, no slash command, no
// notice the harness wrote itself, no interruption.
prompt_history_prompt :: proc(said: string) -> bool {
	t := strings.trim_space(said)
	if t == "" || t[0] == '/' do return false
	if strings.has_prefix(t, "[Request interrupted") do return false
	if transcript_is_automated_notice(t) do return false
	return prompt_preview(t) != ""
}
