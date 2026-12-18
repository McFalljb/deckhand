package core

// Settings › Harnesses › pi › Inline mode (pi_inline, set_pi_inline): a pi start ends with
// `--tui-mode regular`, by default; never when the user chose (their flags, pi's settings, global
// or the project's), on a pi known to be older than 1.0 (whose default is regular), or with the
// switch off. The flag passes pi's own rule.

import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

// Every case (flags, the default and the project's pi flags × pi's settings × pi's version), with
// the switch on and off: on, the flag
// exactly where the user chose nothing and pi is 1.0 or newer (or unknown); off, never (toggle
// identity: pi's own command line); turned on again (the command), each answer as before.
@(test)
pi_inline_flag :: proc(t: ^testing.T) {
	base := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
	if base == "" do base = "/tmp"
	dir := fmt.tprintf("%s/dh-pi-inline-%d-%d", base, posix.getpid(), time.now()._nsec % 1_000_000_000)
	agent, proj := fmt.tprintf("%s/agent", dir), fmt.tprintf("%s/proj", dir)
	_ = os.make_directory_all(agent)
	_ = os.make_directory_all(fmt.tprintf("%s/.pi", proj))
	defer os.remove_all(dir)
	keep_dir := os.get_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	os.set_env("PI_CODING_AGENT_DIR", agent)
	defer {
		if keep_dir == "" do os.unset_env("PI_CODING_AGENT_DIR")
		else do os.set_env("PI_CODING_AGENT_DIR", keep_dir)
	}
	keep_v, keep_off := state.reload.pi_version, state.settings.pi_inline_off
	defer state.reload.pi_version, state.settings.pi_inline_off = keep_v, keep_off
	write :: proc(path, text: string) {_ = os.write_entire_file(path, transmute([]u8)text)}
	testing.expect(t, pi_args_check({"--tui-mode", "regular"}) == "", "the flag passes pi's rule")
	Flags :: struct {
		args:   []string,
		chosen: bool,
	}
	flags := []Flags{{nil, false}, {{"--model", "sonnet"}, false}, {{"--thinking", "high", "--offline"}, false}, {{"--tui-mode", "fullscreen"}, true}, {{"--model", "x", "--tui-mode", "regular"}, true}, {{"--tui-mode=fullscreen"}, true}}
	Settings :: struct {
		global, project: string, // "": no file
		chosen:          bool,
		cwd:             bool, // the tab has a project folder
	}
	settings := []Settings{
		{"", "", false, true},
		{`{"theme": "dark", "packages": []}`, `{"theme": "light"}`, false, true}, // other keys: no choice
		{`{"theme": "dark", "tuiMode": "fullscreen"}`, "", true, true},
		{`{"tuiMode": "regular"}`, "", true, true},
		{"", `{"tuiMode": "fullscreen"}`, true, true},
		{"", `{"tuiMode": "fullscreen"}`, false, false}, // no project: the global settings only
	}
	Version :: struct {
		v:   string,
		old: bool,
	}
	versions := []Version{{"0.84.0", true}, {"0.99.2", true}, {"1.0.0", false}, {"1.10.0", false}, {"", false}}
	// where a start's flags come from besides its own: the default pi flags and the project's,
	// whether or not this start passes them (a restore, a resume, an agent's tab do not)
	Elsewhere :: struct {
		defaults, project: string,
		chosen:            bool,
	}
	elsewhere := []Elsewhere{{"", "", false}, {"--offline", "--model sonnet", false}, {"--tui-mode fullscreen", "", true}, {"", "--offline --tui-mode fullscreen", true}}
	keep_flags := state.settings.harness_flags[.Pi]
	defer state.settings.harness_flags[.Pi] = keep_flags
	// "unknown" on every machine: DECKHAND_CMD replaces pi (pi_version_known), never the pi installed here
	keep_cmd, had_cmd := os.lookup_env("DECKHAND_CMD", context.temp_allocator)
	os.set_env("DECKHAND_CMD", "sleep 30")
	defer {
		if had_cmd do os.set_env("DECKHAND_CMD", keep_cmd)
		else do os.unset_env("DECKHAND_CMD")
	}
	answers := make([dynamic]bool, context.temp_allocator)
	added, refused_by := 0, [3]int{}
	for round in 0 ..< 3 { // on, off, on again (the command both times)
		r := run_command(Set_Pi_Inline{on = round != 1}, {kind = .UI})
		testing.expect(t, r.ok && state.settings.pi_inline_off == (round == 1), "the switch")
		n := 0
		for s in settings {
			gpath, ppath := fmt.tprintf("%s/settings.json", agent), fmt.tprintf("%s/.pi/settings.json", proj)
			os.remove(gpath)
			os.remove(ppath)
			if s.global != "" do write(gpath, s.global)
			if s.project != "" do write(ppath, s.project)
			for f in flags do for v in versions do for e in elsewhere {
				state.reload.pi_version = v.v
				state.settings.harness_flags[.Pi] = e.defaults
				got := pi_inline(f.args, s.cwd ? proj : "", e.project)
				want := round != 1 && !f.chosen && !e.chosen && !s.chosen && !v.old
				testing.expectf(t, got == want, "round %d, flags %v, defaults %q, project %q, settings %v, pi %q: %v, want %v", round, f.args, e.defaults, e.project, s, v.v, got, want)
				if round == 0 {
					append(&answers, got)
					if got do added += 1
					if f.chosen || e.chosen do refused_by[0] += 1
					else if s.chosen do refused_by[1] += 1
					else if v.old do refused_by[2] += 1
				} else if round == 2 do testing.expectf(t, got == answers[n], "on again: case %d as before", n)
				n += 1
			}
		}
	}
	testing.expectf(t, added > 0 && refused_by[0] > 0 && refused_by[1] > 0 && refused_by[2] > 0, "sometimes each: added %d, refused by flags, settings, version %v", added, refused_by)
}

// set_pi_inline: the user's at this Mac (the UI's command), and an agent's is refused.
@(test)
pi_inline_setting :: proc(t: ^testing.T) {
	keep := state.settings.pi_inline_off
	defer state.settings.pi_inline_off = keep
	state.settings.pi_inline_off = false
	r := run_command(Set_Pi_Inline{on = false}, {kind = .UI})
	testing.expect(t, r.ok && state.settings.pi_inline_off, "turned off")
	r = run_command(Set_Pi_Inline{on = true}, {kind = .Control})
	testing.expect(t, !r.ok && state.settings.pi_inline_off, "an agent's: refused, unchanged")
	r = run_command(Set_Pi_Inline{on = true}, {kind = .UI})
	testing.expect(t, r.ok && !state.settings.pi_inline_off, "back on")
}
