package core

// The prompts in a harness's history (prompt_history.odin): the fixtures (a pi session and a Claude
// Code transcript with tool calls and results, slash commands, notices, a compaction, a subagent's
// prompt, an interruption, an image), and random histories against a reference model.

import "core:fmt"
import "core:os"
import "core:sys/posix"
import "core:strings"
import "core:testing"
import "core:time"

@(private = "file")
ph_texts :: proc(h: []Prompt_History) -> string {
	b := strings.builder_make(context.temp_allocator)
	for x, i in h {
		if i > 0 do strings.write_byte(&b, '|')
		strings.write_string(&b, x.text)
	}
	return strings.to_string(b)
}

// The fixtures: pi's session and Claude Code's transcript give the same prompts, the one before
// the compaction not counted (neither harness draws it again).
@(test)
prompt_history_fixtures :: proc(t: ^testing.T) {
	WANT :: "Fix the redirect bug when the cart is empty|Rename `foo_bar` in the **cart** module|Then update its imports\nand the docs"
	for c in ([]struct {
			path: string,
			kind: Prompt_History_Kind,
		}{{"tests/prompt-history/pi-session.jsonl", .Pi}, {"tests/prompt-history/claude-transcript.jsonl", .Claude}}) {
		h := prompt_history_read(c.path, c.kind)
		testing.expectf(t, ph_texts(h) == WANT, "%s: %q", c.path, ph_texts(h))
		if len(h) == 3 {
			testing.expectf(t, time.to_unix_seconds(h[0].at) == 1797501600 && time.to_unix_seconds(h[2].at) == 1797501900, "%s: the times", c.path)
			testing.expectf(t, !h[0].counted && h[1].counted && h[2].counted, "%s: the one before the compaction is not drawn again", c.path)
		}
		testing.expectf(t, len(prompt_history_read(c.path, .None)) == 0, "%s: no format, nothing", c.path)
	}
	testing.expect(t, prompt_history_read("tests/prompt-history/missing.jsonl", .Pi) == nil, "a missing file: nothing")
}

// Random histories of every kind of line both formats hold, against the reference: the user's own
// text messages, in order, their text parts joined; nothing else. Then the cap: the newest
// PROMPT_MARKS_MAX.
@(test)
prompt_history_matches_reference :: proc(t: ^testing.T) {
	Line :: enum {
		Prompt, // a user message the user typed (string content, or text parts with an image)
		Slash, // "/model"
		Notice, // a notice the harness wrote as the user's (<command-name>, <system-reminder>, …)
		Tool_Result, // a tool's result (Claude: a user line; pi: role toolResult)
		Assistant,
		Meta, // Claude: isMeta; pi: a custom message
		Compact, // Claude: isCompactSummary; pi: a compaction entry
		Sidechain, // Claude: a subagent's prompt; pi: a session header
		Interrupt,
		Broken, // not JSON
	}
	seed: u64 = 0x2545f4914f6cdd1d
	next :: proc(s: ^u64) -> u64 {
		s^ ~= s^ << 13
		s^ ~= s^ >> 7
		s^ ~= s^ << 17
		return s^
	}
	seen: [Line]int
	for kind in ([]Prompt_History_Kind{.Pi, .Claude}) {
		for c in 0 ..< 200 {
			b := strings.builder_make(context.temp_allocator)
			want := make([dynamic]string, context.temp_allocator)
			n := int(next(&seed) % 12)
			for i in 0 ..< n {
				l := Line(next(&seed) % len(Line))
				seen[l] += 1
				ts := fmt.tprintf("2026-12-17T10:%02d:%02d.000Z", i / 60, i % 60)
				text := fmt.tprintf("prompt %d of case %d with \"quotes\" and \\ a slash", i, c)
				parts := next(&seed) % 2 == 0
				content := parts ? fmt.tprintf(`[{{"type":"image","data":"x"}},{{"type":"text","text":%s}}]`, ph_json(text)) : ph_json(text)
				switch l {
				case .Prompt:
					append(&want, text)
					if kind == .Pi do fmt.sbprintf(&b, `{{"type":"message","timestamp":"%s","message":{{"role":"user","content":%s}}}}`, ts, content)
					else do fmt.sbprintf(&b, `{{"type":"user","isSidechain":false,"message":{{"role":"user","content":%s}},"timestamp":"%s"}}`, content, ts)
				case .Slash, .Notice, .Interrupt:
					said := l == .Slash ? "/model opus" : l == .Interrupt ? "[Request interrupted by user for tool use]" : "<system-reminder>the user said</system-reminder>"
					if kind == .Pi do fmt.sbprintf(&b, `{{"type":"message","timestamp":"%s","message":{{"role":"user","content":%s}}}}`, ts, ph_json(said))
					else do fmt.sbprintf(&b, `{{"type":"user","message":{{"role":"user","content":%s}},"timestamp":"%s"}}`, ph_json(said), ts)
				case .Tool_Result:
					if kind == .Pi do fmt.sbprintf(&b, `{{"type":"message","message":{{"role":"toolResult","toolCallId":"t","content":[{{"type":"text","text":"the user's file"}}]}}}}`)
					else do fmt.sbprintf(&b, `{{"type":"user","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"t","content":"the user's file"}}]}}}}`)
				case .Assistant:
					if kind == .Pi do fmt.sbprintf(&b, `{{"type":"message","message":{{"role":"assistant","content":[{{"type":"text","text":"the user asked"}}]}}}}`)
					else do fmt.sbprintf(&b, `{{"type":"assistant","message":{{"role":"assistant","content":[{{"type":"text","text":"the user asked"}}]}}}}`)
				case .Meta:
					if kind == .Pi do fmt.sbprintf(&b, `{{"type":"custom_message","customType":"x","content":"for the user"}}`)
					else do fmt.sbprintf(&b, `{{"type":"user","isMeta":true,"message":{{"role":"user","content":%s}}}}`, ph_json(text))
				case .Compact:
					if kind == .Pi do fmt.sbprintf(&b, `{{"type":"compaction","summary":"the user wanted"}}`)
					else do fmt.sbprintf(&b, `{{"type":"user","isCompactSummary":true,"message":{{"role":"user","content":%s}}}}`, ph_json(text))
				case .Sidechain:
					if kind == .Pi do fmt.sbprintf(&b, `{{"type":"session","id":"user"}}`)
					else do fmt.sbprintf(&b, `{{"type":"user","isSidechain":true,"message":{{"role":"user","content":%s}}}}`, ph_json(text))
				case .Broken:
					strings.write_string(&b, `{"type":"user","message":{"role":"user","content":"cut`)
				}
				strings.write_byte(&b, '\n')
			}
			got := prompt_history_parse(kind, strings.to_string(b))
			testing.expectf(t, ph_texts(got) == strings.join(want[:], "|"), "%v case %d:\n%s\ngot  %q\nwant %q", kind, c, strings.to_string(b), ph_texts(got), strings.join(want[:], "|"))
		}
	}
	for l in Line do testing.expectf(t, seen[l] > 20, "sometimes %v: %d", l, seen[l])
	// the cap: the newest PROMPT_MARKS_MAX
	b := strings.builder_make(context.temp_allocator)
	for i in 0 ..< PROMPT_MARKS_MAX + 7 do fmt.sbprintf(&b, `{{"type":"user","message":{{"role":"user","content":"prompt %d"}}}}`+"\n", i)
	got := prompt_history_parse(.Claude, strings.to_string(b))
	testing.expectf(t, len(got) == PROMPT_MARKS_MAX && got[0].text == "prompt 7" && got[len(got) - 1].text == fmt.tprintf("prompt %d", PROMPT_MARKS_MAX + 6), "the newest %d: %d", PROMPT_MARKS_MAX, len(got))
	// a file larger than PROMPT_HISTORY_READ_MAX: its end, from a whole line
	path := fmt.tprintf("%s/dh-ph-%d.jsonl", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec)
	defer os.remove(path)
	big := strings.builder_make(context.temp_allocator)
	pad := strings.repeat("x", 4000, context.temp_allocator)
	for i := 0; strings.builder_len(big) < PROMPT_HISTORY_READ_MAX + 100_000; i += 1 {
		fmt.sbprintf(&big, `{{"type":"user","message":{{"role":"user","content":"prompt %d %s"}}}}`+"\n", i, pad)
	}
	strings.write_string(&big, `{"type":"user","message":{"role":"user","content":"the last one"}}`+"\n")
	_ = os.write_entire_file(path, transmute([]u8)strings.to_string(big))
	h := prompt_history_read(path, .Claude)
	testing.expectf(t, len(h) > 0 && h[len(h) - 1].text == "the last one" && strings.has_prefix(h[0].text, "prompt "), "the end of a big file: %d", len(h))
}

@(private = "file")
ph_json :: proc(s: string) -> string {
	b := strings.builder_make(context.temp_allocator)
	json_quote(&b, s)
	return strings.to_string(b)
}

// pi's session file is read only from pi's sessions folder (PI_CODING_AGENT_DIR's) or the
// session's own folder: the bridge reports the path. Refused: a file elsewhere, one reached through
// a symlinked folder or "..", not .jsonl, a relative path.
@(test)
prompt_history_pi_file_inside :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/dh-ph-pi-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	defer os.remove_all(root)
	agent, outside, own := fmt.tprintf("%s/agent", root), fmt.tprintf("%s/outside", root), fmt.tprintf("%s/own", root)
	store := fmt.tprintf("%s/sessions/--w-proj--", agent)
	for d in ([]string{store, outside, own}) do _ = os.make_directory_all(d)
	for f in ([]string{"s.jsonl", "s.txt"}) do _ = os.write_entire_file(fmt.tprintf("%s/%s", store, f), transmute([]u8)string("{}\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/o.jsonl", outside), transmute([]u8)string("{}\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/m.jsonl", own), transmute([]u8)string("{}\n"))
	testing.expect(t, posix.symlink(strings.clone_to_cstring(outside, context.temp_allocator), strings.clone_to_cstring(fmt.tprintf("%s/sessions/link", agent), context.temp_allocator)) == .OK, "the symlinked folder")
	old, had := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	defer {if had do os.set_env("PI_CODING_AGENT_DIR", old); else do os.unset_env("PI_CODING_AGENT_DIR")}
	os.set_env("PI_CODING_AGENT_DIR", agent)
	in_store := prompt_history_pi_file(fmt.tprintf("%s/s.jsonl", store), "")
	testing.expectf(t, in_store != "" && strings.has_suffix(in_store, "/agent/sessions/--w-proj--/s.jsonl"), "in pi's sessions folder: %q", in_store)
	testing.expect(t, prompt_history_pi_file(fmt.tprintf("%s/m.jsonl", own), own) != "", "in the session's own folder")
	for bad in ([]string{fmt.tprintf("%s/o.jsonl", outside), fmt.tprintf("%s/sessions/link/o.jsonl", agent), fmt.tprintf("%s/../../../outside/o.jsonl", store), fmt.tprintf("%s/s.txt", store), "agent/sessions/--w-proj--/s.jsonl", ""}) {
		testing.expectf(t, prompt_history_pi_file(bad, "") == "", "refused: %q", bad)
	}
	testing.expect(t, prompt_history_pi_file(fmt.tprintf("%s/m.jsonl", own), "") == "", "the session's folder only when it is the session's")
}
