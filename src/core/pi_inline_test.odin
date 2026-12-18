package core

// pi tabs in the terminal's scrollback (pi_inline): a start ends with `--tui-mode regular`, by
// default; never when the user chose (their flags, pi's settings, global or the project's) or on a
// pi known to be older than 1.0, whose default is regular. The flag passes pi's own rule.

import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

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
	keep_v := state.reload.pi_version
	defer state.reload.pi_version = keep_v
	state.reload.pi_version = "1.10.0"
	write :: proc(path, text: string) {_ = os.write_entire_file(path, transmute([]u8)text)}
	testing.expect(t, pi_args_check({"--tui-mode", "regular"}) == "", "the flag passes pi's rule")
	for args in ([][]string{{}, {"--model", "sonnet"}, {"--thinking", "high", "--offline"}}) {
		testing.expectf(t, pi_inline(args, proj), "%v: added", args)
	}
	for args in ([][]string{{"--tui-mode", "fullscreen"}, {"--model", "x", "--tui-mode", "regular"}, {"--tui-mode=fullscreen"}}) {
		testing.expectf(t, !pi_inline(args, proj), "%v: the user's choice", args)
	}
	// pi's settings: a key elsewhere is no choice; tuiMode, global or the project's, is
	write(fmt.tprintf("%s/settings.json", agent), `{"theme": "dark", "packages": []}`)
	write(fmt.tprintf("%s/.pi/settings.json", proj), `{"theme": "light"}`)
	testing.expect(t, pi_inline(nil, proj), "other keys: added")
	write(fmt.tprintf("%s/settings.json", agent), `{"theme": "dark", "tuiMode": "fullscreen"}`)
	testing.expect(t, !pi_inline(nil, proj), "global tuiMode: the user's choice")
	write(fmt.tprintf("%s/settings.json", agent), `{"theme": "dark"}`)
	write(fmt.tprintf("%s/.pi/settings.json", proj), `{"tuiMode": "fullscreen"}`)
	testing.expect(t, !pi_inline(nil, proj), "the project's tuiMode: the user's choice")
	testing.expect(t, pi_inline(nil, ""), "no project: the global settings only")
	os.remove(fmt.tprintf("%s/.pi/settings.json", proj))
	// pi's version: before 1.0 regular is its default; unknown counts as new
	for v in ([]string{"0.99.2", "0.84.0"}) {
		state.reload.pi_version = v
		testing.expectf(t, !pi_inline(nil, proj), "pi %s: none", v)
	}
	for v in ([]string{"1.0.0", "1.10.0", ""}) {
		state.reload.pi_version = v
		testing.expectf(t, pi_inline(nil, proj), "pi %q: added", v)
	}
}
