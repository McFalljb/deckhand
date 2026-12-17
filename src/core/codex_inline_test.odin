package core

// Settings › Harnesses › Codex › Inline mode (codex_inline_args): a Codex start gets
// --no-alt-screen once, by default; never when the setting is off or the user chose (their flags,
// their config.toml, their --profile's file). Whatever comes out passes Codex's own flag rule.

import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

@(test)
codex_inline_flag :: proc(t: ^testing.T) {
	keep := state.settings.codex_inline_off
	defer state.settings.codex_inline_off = keep
	base := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
	if base == "" do base = "/tmp"
	home := fmt.tprintf("%s/dh-codex-inline-%d-%d", base, posix.getpid(), time.now()._nsec % 1_000_000_000)
	_ = os.make_directory_all(home, {.Read_User, .Write_User, .Execute_User})
	defer os.remove_all(home)
	write :: proc(path, text: string) {_ = os.write_entire_file(path, transmute([]u8)text)}
	j :: proc(a: []string) -> string {return strings.join(a, " ", context.temp_allocator)}
	count :: proc(a: []string) -> int {
		n := 0
		for x in a do if x == "--no-alt-screen" do n += 1
		return n
	}
	state.settings.codex_inline_off = false
	added := [][]string{{}, {"-m", "o3"}, {"-c", "model=o3"}, {"--search", "-p", "work"}, {"--config=tui.notifications=true"}}
	chosen := [][]string{
		{"--no-alt-screen"},
		{"-m", "o3", "--no-alt-screen"},
		{"-c", "tui.alternate_screen=always"},
		{"--config", "tui.alternate_screen=\"never\""},
		{"--config=tui.alternate_screen=never"},
		{"-ctui.alternate_screen=always"},
		{"-c", "tui={alternate_screen=\"always\"}"},
		{"-c", "\"tui\".\"alternate_screen\"=never"},
	}
	for user in added {
		got := codex_inline_args(user, home)
		testing.expectf(t, count(got) == 1 && j(got[:len(user)]) == j(user), "%v: the flag added once, after theirs: %v", user, got)
		testing.expectf(t, j(codex_inline_args(got, home)) == j(got), "%v: adding again changes nothing", user)
		testing.expectf(t, codex_args_check(got) == "", "%v: passes Codex's rule: %s", user, codex_args_check(got))
		plain, why := codex_plain_args("/w/p", "", got)
		testing.expectf(t, why == "" && count(plain) == 1, "%v: a plain tab's command line: %v %s", user, plain, why)
	}
	for user in chosen do testing.expectf(t, j(codex_inline_args(user, home)) == j(user), "%v: the user's choice, unchanged", user)
	// the home's config.toml: a comment is no choice; the key, a dotted key or a profile's is
	write(fmt.tprintf("%s/config.toml", home), "model = \"o3\"\n# alternate_screen = \"always\"\n")
	testing.expect_value(t, count(codex_inline_args(nil, home)), 1)
	for text in ([]string{"[tui]\nalternate_screen = \"always\"\n", "tui.alternate_screen = \"never\"\n", "[profiles.work.tui]\n  alternate_screen = \"always\"\n"}) {
		write(fmt.tprintf("%s/config.toml", home), text)
		testing.expectf(t, count(codex_inline_args(nil, home)) == 0, "config.toml %q: the user's choice", text)
	}
	os.remove(fmt.tprintf("%s/config.toml", home))
	// the --profile's own file
	write(fmt.tprintf("%s/work.config.toml", home), "[tui]\nalternate_screen = \"always\"\n")
	testing.expect_value(t, count(codex_inline_args({"-p", "work"}, home)), 0)
	testing.expect_value(t, count(codex_inline_args({"--profile=work"}, home)), 0)
	testing.expect_value(t, count(codex_inline_args({"-p", "other"}, home)), 1)
	testing.expect_value(t, count(codex_inline_args(nil, home)), 1)
	// no room left for another flag: none added
	full := make([]string, CLAUDE_ARGS_MAX, context.temp_allocator)
	for &x in full do x = "--search"
	testing.expect_value(t, len(codex_inline_args(full, home)), CLAUDE_ARGS_MAX)
	// the setting off: the flags as they are
	state.settings.codex_inline_off = true
	for user in added do testing.expectf(t, j(codex_inline_args(user, home)) == j(user), "off: %v unchanged", user)
}

// set_codex_inline: the user's at this Mac (the UI's command), and an agent's is refused.
@(test)
codex_inline_setting :: proc(t: ^testing.T) {
	keep := state.settings.codex_inline_off
	defer state.settings.codex_inline_off = keep
	state.settings.codex_inline_off = false
	r := run_command(Set_Codex_Inline{on = false}, {kind = .UI})
	testing.expect(t, r.ok && state.settings.codex_inline_off, "turned off")
	r = run_command(Set_Codex_Inline{on = true}, {kind = .Control})
	testing.expect(t, !r.ok && state.settings.codex_inline_off, "an agent's: refused, unchanged")
	r = run_command(Set_Codex_Inline{on = true}, {kind = .UI})
	testing.expect(t, r.ok && !state.settings.codex_inline_off, "back on")
}
