package core

// Held-message banner text for Claude/Codex tabs (read by ui_view_desk.odin).

import "core:fmt"
import "core:strings"

// A Claude or Codex tab's held texts, in one line: "1 message from Atlas waits: you are typing a
// message · “…”".
claude_held_message :: proc(tab: ^Tab, ct: ^Agent_Tab) -> string {
	n := len(ct.held)
	if n == 0 do return ""
	who := ct.held[0].who
	_, why := agent_tab_ready(tab, ct)
	if why == "" do why = "sending"
	return fmt.tprintf("%d %s from %s %s: %s · “%s”", n, n == 1 ? "message" : "messages", who, n == 1 ? "waits" : "wait", why, held_preview(ct.held[0].text))
}

// The first held text as one short line: control characters (tabs, escapes, line breaks) become
// spaces, bidi and invisible characters dropped, at most HELD_PREVIEW_MAX bytes on a character boundary.
@(private = "file")
HELD_PREVIEW_MAX :: 48

@(private = "file")
held_preview :: proc(text: string) -> string {
	b := strings.builder_make(context.temp_allocator)
	space := false
	for r in text {
		// bidi controls and invisible characters: dropped (they could disguise the text)
		if (r >= 0x200b && r <= 0x200f) || (r >= 0x202a && r <= 0x202e) || (r >= 0x2066 && r <= 0x2069) || r == 0xfeff do continue
		if r < 0x20 || r == 0x7f || (r >= 0x80 && r < 0xa0) || r == 0x2028 || r == 0x2029 {
			if !space do strings.write_byte(&b, ' ')
			space = true
			continue
		}
		strings.write_rune(&b, r)
		space = r == ' '
	}
	line := strings.trim_space(strings.to_string(b))
	if len(line) <= HELD_PREVIEW_MAX do return line
	return strings.concatenate({cut_utf8(line, HELD_PREVIEW_MAX), "…"}, context.temp_allocator)
}
