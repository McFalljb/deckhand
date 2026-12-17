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
// compaction notices), slash commands and interruptions; one per prompt, oldest first (the
// file's order), the newest PROMPT_MARKS_MAX. Each says whether the harness draws it again when
// it draws the conversation (counted): pi draws its session's active branch (the leaf, the last
// entry, and its parents) from its latest compaction's kept entries on (buildContextEntries);
// Claude Code what follows its latest compact boundary. The others may still be on the screen
// (drawn before), so they are looked for too, but a backfill that misses them is complete.
// The file is read from its end, at most PROMPT_HISTORY_READ_MAX bytes, without following a
// symlink and never blocking (a FIFO is refused); pi's only from its sessions folder.

import "core:encoding/json"
import "core:os"
import "core:path/filepath"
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
	text:    string, // trimmed
	at:      time.Time, // {} when the entry had no time
	counted: bool, // drawn again when the harness draws the conversation
}

// A terminal's parsed history, read again only when its file changed (size, time) (owned).
Prompt_History_Cache :: struct {
	path:  string,
	size:  i64,
	mtime: time.Time,
	hist:  [dynamic]Prompt_History,
	reads: int, // files read and parsed (resource counter)
}

prompt_history_cache_free :: proc(c: ^Prompt_History_Cache) {
	for h in c.hist do delete(h.text)
	delete(c.hist)
	delete(c.path)
	reads := c.reads
	c^ = {reads = reads}
}

// Where tab_id's history is: its file and format; .None when there is none to read (yet).
prompt_history_source :: proc(tab_id: u64) -> (path: string, kind: Prompt_History_Kind) {
	s, tab, i := find_tab(tab_id)
	if tab == nil || !prompt_tab(tab) do return "", .None
	#partial switch k in tab.kind {
	case Pi_Tab:
		if i != 0 || s.agent != .Pi do return "", .None
		p := prompt_history_pi_file(s.session_file, s.session_dir)
		if p == "" do return "", .None
		return p, .Pi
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

// A pi session file the bridge reported, if it is a .jsonl file in pi's sessions folder
// (sessions_root: PI_CODING_AGENT_DIR's) or the session's own folder (session_dir, Deckhand's
// choice): its real path, "" otherwise (also when a folder on its way is a symlink out of them).
// Checked at each read.
prompt_history_pi_file :: proc(path, session_dir: string) -> string {
	if !filepath.is_abs(path) || !strings.has_suffix(path, ".jsonl") do return ""
	real := fs_real(path)
	for root in ([]string{sessions_root(context.temp_allocator), session_dir}) {
		if root == "" do continue
		r := fs_real(root)
		if r != "" && r != "/" && real != r && within(real, r) && strings.has_suffix(real, ".jsonl") do return real
	}
	return ""
}

// The prompts in the file at path (temp; nil when it cannot be read).
prompt_history_read :: proc(path: string, kind: Prompt_History_Kind) -> []Prompt_History {
	data, ok := review_read_text_bounded(path, PROMPT_HISTORY_READ_MAX, nofollow = true, tail = true)
	if !ok do return nil
	return prompt_history_parse(kind, data)
}

// The prompts in the file at path through c: read and parsed again only when the path, its size
// or its time changed (c's; nil when it cannot be read).
prompt_history_cached :: proc(c: ^Prompt_History_Cache, path: string, kind: Prompt_History_Kind) -> []Prompt_History {
	fi, err := os.lstat(path, context.temp_allocator)
	if err != nil || fi.type != .Regular do return nil
	if c.path == path && c.size == fi.size && c.mtime == fi.modification_time do return c.hist[:]
	prompt_history_cache_free(c)
	c.reads += 1
	hist := prompt_history_read(path, kind)
	if hist == nil do return nil
	c.path, c.size, c.mtime = strings.clone(path), fi.size, fi.modification_time
	for h in hist do append(&c.hist, Prompt_History{text = strings.clone(h.text), at = h.at, counted = h.counted})
	return c.hist[:]
}

// The prompts in data, JSON lines of kind's format (temp; a broken line is skipped).
prompt_history_parse :: proc(kind: Prompt_History_Kind, data: string) -> []Prompt_History {
	if kind == .None do return nil
	out := make([dynamic]Prompt_History, context.temp_allocator)
	entries := make([dynamic]Pi_Entry, context.temp_allocator) // pi's
	compacted := 0 // Claude: the prompts before its latest compact boundary
	text := data
	for line in strings.split_lines_iterator(&text) {
		top: [5]string
		if kind == .Pi || strings.contains(line, "compact_boundary") do prompt_json_top(line, {"type", "id", "parentId", "firstKeptEntryId", "subtype"}, top[:])
		if kind == .Pi && top[1] != "" && top[0] != "session" do append(&entries, Pi_Entry{id = top[1], parent = top[2], kept = top[3], compaction = top[0] == "compaction", prompt = -1})
		if kind == .Claude && top[0] == "system" && top[4] == "compact_boundary" do compacted = len(out)
		if !strings.contains(line, `"user"`) do continue // the cheap test first: most lines are not the user's
		o, is := memory_parse_jsonl_object(line, context.temp_allocator) // guarded: its size and depth first
		if !is do continue
		msg: json.Object
		#partial switch kind {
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
		said := strings.trim_space(prompt_history_text(msg["content"]))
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
		if kind == .Pi && len(entries) > 0 && entries[len(entries) - 1].id == top[1] do entries[len(entries) - 1].prompt = len(out)
		append(&out, Prompt_History{text = said, at = at, counted = true})
	}
	switch kind {
	case .None:
	case .Claude:
		for &h in out[:compacted] do h.counted = false
	case .Pi:
		if len(entries) > 0 do prompt_history_pi_drawn(entries[:], out[:])
	}
	if len(out) > PROMPT_MARKS_MAX do return out[len(out) - PROMPT_MARKS_MAX:]
	return out[:]
}

// A pi session entry's place in its tree (temp).
@(private = "file")
Pi_Entry :: struct {
	id, parent, kept: string, // kept: a compaction's firstKeptEntryId
	compaction:       bool,
	prompt:           int, // its prompt's index in the parse's out; -1: none
}

// pi's drawn prompts (buildContextEntries): the active branch, the last entry and its parents
// (a parent not in the file's read tail ends it: older), from its latest compaction's
// firstKeptEntryId on. Only these stay counted.
@(private = "file")
prompt_history_pi_drawn :: proc(entries: []Pi_Entry, out: []Prompt_History) {
	by_id := make(map[string]int, len(entries), context.temp_allocator)
	for e, i in entries do by_id[e.id] = i
	path := make([dynamic]int, context.temp_allocator) // leaf first
	for i := len(entries) - 1; len(path) < len(entries); {
		append(&path, i)
		next, has := by_id[entries[i].parent]
		if !has || entries[i].parent == "" do break
		i = next
	}
	for &h in out do h.counted = false
	compaction := -1 // its index in path (path is leaf first: the first one is the latest)
	for e, j in path do if entries[e].compaction {compaction = j; break}
	kept := compaction < 0
	for j := len(path) - 1; j >= 0; j -= 1 { // root first
		e := entries[path[j]]
		if compaction >= 0 && e.id == entries[path[compaction]].kept do kept = true
		if j < compaction do kept = true // after the compaction
		if e.prompt >= 0 && kept do out[e.prompt].counted = true
	}
}

// The string members of a one-line JSON object's top level that keys names: out[i] is keys[i]'s
// (raw, escapes kept; "" when absent or not a string). The other values are skipped, not parsed:
// any size, any depth. A malformed line ends it.
@(private = "file")
prompt_json_top :: proc(line: string, keys: []string, out: []string) {
	i := 0
	ws :: proc(s: string, i: ^int) {for i^ < len(s) && (s[i^] == ' ' || s[i^] == '\t' || s[i^] == '\r') do i^ += 1}
	str :: proc(s: string, i: ^int) -> (string, bool) { // s[i] is '"'
		j := i^ + 1
		for j < len(s) && s[j] != '"' do j += s[j] == '\\' ? 2 : 1
		if j >= len(s) do return "", false
		v := s[i^ + 1:j]
		i^ = j + 1
		return v, true
	}
	ws(line, &i)
	if i >= len(line) || line[i] != '{' do return
	i += 1
	for {
		ws(line, &i)
		if i >= len(line) || line[i] != '"' do return
		key, ok := str(line, &i)
		if !ok do return
		ws(line, &i)
		if i >= len(line) || line[i] != ':' do return
		i += 1
		ws(line, &i)
		if i >= len(line) do return
		if line[i] == '"' {
			v, vok := str(line, &i)
			if !vok do return
			for k, n in keys do if k == key do out[n] = v
		} else {
			depth := 0
			for i < len(line) {
				c := line[i]
				if c == '"' {
					if _, sok := str(line, &i); !sok do return
					continue
				}
				if depth == 0 && (c == ',' || c == '}') do break
				if c == '{' || c == '[' do depth += 1
				else if c == '}' || c == ']' do depth -= 1
				i += 1
			}
		}
		ws(line, &i)
		if i >= len(line) || line[i] != ',' do return
		i += 1
	}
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
