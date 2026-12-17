package core

// Settings › Harnesses › Claude Code › Inline mode (claude_inline_settings): a Claude start's
// --settings carries "tui":"default" once, by default, whether Deckhand's status line settings
// are there or not; never when the setting is off or the tab's own --settings chose (sets tui,
// names a file, does not parse). Whatever comes out is JSON Claude Code reads.

import "core:encoding/json"
import "core:strings"
import "core:testing"

@(test)
claude_inline_tui :: proc(t: ^testing.T) {
	keep := state.settings.claude_inline_off
	defer state.settings.claude_inline_off = keep
	j :: proc(a: []string) -> string {return strings.join(a, " ", context.temp_allocator)}
	// the --settings values of a start (Deckhand's, then the tab's): each parses, and how many say tui, which value
	tui_of :: proc(t: ^testing.T, insert, args: []string) -> (n: int, last: string) {
		all := make([dynamic]string, context.temp_allocator)
		append(&all, ..insert)
		append(&all, ..args)
		for a, i in all {
			v := ""
			if a == "--settings" && i + 1 < len(all) do v = all[i + 1]
			else if strings.has_prefix(a, "--settings=") do v = a[len("--settings="):]
			if !strings.has_prefix(strings.trim_space(v), "{") do continue
			o, ok := usage_settings_parse(v)
			testing.expectf(t, ok, "not a JSON object: %s", v)
			if s, has := o["tui"].(json.String); has {
				n += 1
				last = string(s)
			}
		}
		return
	}
	ours := []string{"--settings", `{"statusLine":{"type":"command","command":"'/c' statusline"}}`}
	state.settings.claude_inline_off = false
	// added once: into ours, alone, or into the tab's own inline --settings
	added := []struct {
		insert, args: []string,
	} {
		{nil, nil},
		{nil, {"--model", "sonnet"}},
		{ours, nil},
		{ours, {"--verbose"}},
		{nil, {"--settings", `{"model":"opus"}`}},
		{nil, {"--settings={}"}},
		{nil, {"--settings", ` { } `}},
		{nil, {"--settings", `{"statusLine":{"type":"command","command":"mine"}}`}},
	}
	for c in added {
		ins, args := claude_inline_settings(c.insert, c.args)
		n, v := tui_of(t, ins, args)
		testing.expectf(t, n == 1 && v == "default", "%v %v: tui once, default: %v %v", c.insert, c.args, ins, args)
		i2, a2 := claude_inline_settings(ins, args)
		n2, _ := tui_of(t, i2, a2)
		testing.expectf(t, n2 == 1, "%v %v: again: still once", c.insert, c.args)
		testing.expectf(t, len(args) == len(c.args), "%v: the tab's flags keep their count", c.args)
	}
	// the tab chose: its --settings left as it is, nothing of ours beside it
	chosen := [][]string{
		{"--settings", `{"tui":"fullscreen"}`},
		{"--settings=" + `{"tui":"fullscreen","model":"opus"}`},
		{"--settings", "/Users/me/fullscreen.json"},
		{"--settings", "{not json"},
	}
	for args in chosen {
		ins, out := claude_inline_settings(nil, args)
		testing.expectf(t, len(ins) == 0 && j(out) == j(args), "%v: the tab's choice, unchanged: %v %v", args, ins, out)
	}
	// off: everything as it was
	state.settings.claude_inline_off = true
	for c in added {
		ins, args := claude_inline_settings(c.insert, c.args)
		testing.expectf(t, j(ins) == j(c.insert) && j(args) == j(c.args), "off: %v %v unchanged", c.insert, c.args)
	}
}

// set_claude_inline: the user's at this Mac (the UI's command), and an agent's is refused.
@(test)
claude_inline_setting :: proc(t: ^testing.T) {
	keep := state.settings.claude_inline_off
	defer state.settings.claude_inline_off = keep
	state.settings.claude_inline_off = false
	r := run_command(Set_Claude_Inline{on = false}, {kind = .UI})
	testing.expect(t, r.ok && state.settings.claude_inline_off, "turned off")
	r = run_command(Set_Claude_Inline{on = true}, {kind = .Control})
	testing.expect(t, !r.ok && state.settings.claude_inline_off, "an agent's: refused, unchanged")
	r = run_command(Set_Claude_Inline{on = true}, {kind = .UI})
	testing.expect(t, r.ok && !state.settings.claude_inline_off, "back on")
}
