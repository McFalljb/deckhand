package shellguard

import "core:strings"
import "core:testing"

@(private = "file")
Rule :: enum {
	Rg,
	Fd,
	Push,
	Sleep,
}

@(private = "file")
RULES := [Rule]string {
	.Rg    = RULE_PREFER_RG,
	.Fd    = RULE_PREFER_FD,
	.Push  = RULE_TESTS_BEFORE_PUSH,
	.Sleep = RULE_NO_FOREGROUND_SLEEP,
}

// Every command against every rule, through match_command_guard and the rule's spec (match_guard);
// an unknown or empty rule never matches. The expected sets are
// what the core's and the CLI hook's copies of the matcher (which this package replaced) both
// returned, row for row, including the known miss `nice sleep 60` (nice is not a wrapper here);
// the rows after "lookalikes" pin this package's answers for inputs a security review asked about.
@(test)
match_command_guard_table :: proc(t: ^testing.T) {
	Case :: struct {
		cmd:  string,
		want: bit_set[Rule],
	}
	cases := [?]Case {
		// plain commands and paths
		{"grep foo bar", {.Rg}},
		{"egrep foo bar", {.Rg}},
		{"fgrep foo bar", {.Rg}},
		{"/usr/bin/grep -rn foo .", {.Rg}},
		{"./grep foo", {.Rg}},
		{"find . -name '*.odin'", {.Fd}},
		{"/usr/bin/find . -type f", {.Fd}},
		{"git push", {.Push}},
		{"git push origin main", {.Push}},
		{"sleep 60", {.Sleep}},
		{"rg foo", {}},
		{"fd foo", {}},
		{"echo grep", {}},
		{"echo find . -name x", {}},
		{"grepx foo", {}},
		{"mygrep foo", {}},
		{"findutils --version", {}},
		{"git status", {}},
		{"git pushx", {}},
		{"ls -la", {}},
		// empty and blank
		{"", {}},
		{"   ", {}},
		{"\n\n", {}},
		{"\t", {}},
		// pipes and lists
		{"ls | grep foo", {.Rg}},
		{"ps aux|grep x", {.Rg}},
		{"cat f |& grep err", {.Rg}},
		{"cd src && find . -name x", {.Fd}},
		{"false || grep foo", {.Rg}},
		{"echo a; grep b c", {.Rg}},
		{"make test && git push", {.Push}},
		{"make test || git push", {.Push}},
		{"ls | find . -name x", {.Fd}},
		{"echo a&&grep b", {.Rg}},
		{"echo a & grep b", {.Rg}},
		{"echo a\ngrep b", {.Rg}},
		{"echo a\r\ngrep b\r\n", {.Rg}},
		{"echo a\tgrep b", {}},
		{"grep\tfoo", {.Rg}},
		{"x=1;find .", {.Fd}},
		// subshells, groups, substitutions, backticks
		{"(grep foo bar)", {.Rg}},
		{"(cd src; find .)", {.Fd}},
		{"{ grep foo; }", {.Rg}},
		{"{grep foo; }", {.Rg}},
		{"echo $(grep foo bar)", {.Rg}},
		{"echo $(find . -name x)", {.Fd}},
		{"echo \"$(grep foo)\"", {}},
		{"echo `grep foo`", {.Rg}},
		{"x=`find .`", {.Fd}},
		{"echo $(echo $(grep deep))", {.Rg}},
		{"echo $(git push)", {.Push}},
		{"echo $(sleep 60)", {.Sleep}},
		{"(sleep 60)", {.Sleep}},
		{"echo $((1+2)) && grep foo", {.Rg}},
		{"echo $((1<<2))\ngrep foo bar", {.Rg}},
		{"echo $(((1+2)<<1)) && grep foo bar", {.Rg}},
		{"echo $(( a || b )) grep", {}},
		{"echo $(( a | b )) && find .", {.Fd}},
		{"echo $((1<<2)) <<EOF\ngrep x\nEOF", {}},
		// parameter expansion
		{"echo ${#a} && git push", {.Push}},
		{"echo ${FOO:-bar} | grep baz", {.Rg}},
		{"echo ${FOO:-${BAR}} && find .", {.Fd}},
		{"echo ${a} grep", {}},
		{"echo ${a;grep}", {}},
		// quoting
		{"echo 'grep foo'", {}},
		{"echo \"grep foo\"", {}},
		{"'grep' foo", {.Rg}},
		{"\"grep\" foo", {.Rg}},
		{"echo 'a | grep b'", {}},
		{"echo \"a; find .\"", {}},
		{"echo \"a\\\"; grep b\"", {}},
		{"echo 'it''s' && grep x", {.Rg}},
		{"echo \"unterminated grep", {}},
		{"echo 'unterminated && grep x", {}},
		{"g\"rep\" foo", {.Rg}},
		{"\\grep foo", {.Rg}},
		{"gr\\ep foo", {.Rg}},
		{"echo \\; grep foo", {}},
		{"echo a \\\n&& grep foo", {.Rg}},
		{"echo a \\\ngrep foo", {}},
		// flags and benign mentions
		{"git log --grep foo", {}},
		{"git log --grep=find", {}},
		{"rg --files | head", {}},
		{"fd -e odin", {}},
		{"echo --find", {}},
		{"cat grep.txt", {}},
		{"vim find.odin", {}},
		// comments
		{"# grep foo", {}},
		{"echo hi # grep foo", {}},
		{"echo hi #\ngrep foo", {.Rg}},
		{"echo a#b grep", {}},
		{"echo a #find\nls", {}},
		// env assignments and env wrapper
		{"FOO=bar grep x", {.Rg}},
		{"FOO=bar BAZ=1 find .", {.Fd}},
		{"\"FOO=bar\" grep x", {}},
		{"1FOO=bar grep x", {}},
		{"=bar grep x", {}},
		{"env grep foo", {.Rg}},
		{"env FOO=1 grep foo", {.Rg}},
		{"env -i PATH=/bin find .", {.Fd}},
		{"env -u HOME grep foo", {.Rg}},
		{"env --unset HOME grep foo", {.Rg}},
		{"env -C /tmp find .", {.Fd}},
		{"env --chdir /tmp find .", {.Fd}},
		{"env -S 'x y' grep", {.Rg}},
		{"env -- grep foo", {.Rg}},
		{"env FOO=1 -- sleep 60", {.Sleep}},
		{"env 'FOO=1' grep foo", {}},
		// other wrappers and keywords
		{"sudo find / -name x", {.Fd}},
		{"sudo -u root grep foo", {.Rg}},
		{"sudo -g wheel -- git push", {.Push}},
		{"sudo FOO=1 grep x", {.Rg}},
		{"command grep foo", {.Rg}},
		{"command -v grep", {.Rg}},
		{"command -- find .", {.Fd}},
		{"builtin grep foo", {.Rg}},
		{"exec find .", {.Fd}},
		{"nohup grep foo", {.Rg}},
		{"time find .", {.Fd}},
		{"time -p grep foo", {.Rg}},
		{"! grep foo", {.Rg}},
		{"if grep -q x f; then echo y; fi", {.Rg}},
		{"if true; then find .; fi", {.Fd}},
		{"if true; then :; else grep x; fi", {.Rg}},
		{"if a; then b; elif grep x; then c; fi", {.Rg}},
		{"while read l; do grep \"$l\" f; done < list", {.Rg}},
		{"until git push; do sleep 1; done", {.Push}},
		{"nice grep foo", {}},
		{"nice sleep 60", {}},
		{"nice -n 10 sleep 60", {}},
		{"xargs grep foo", {.Rg}},
		{"ls | xargs grep foo", {.Rg}},
		{"ls | xargs -I{} grep foo {}", {.Rg}},
		{"ls | xargs -I {} find {}", {.Fd}},
		{"ls | xargs -n 1 find", {.Fd}},
		{"ls | xargs -P 4 -n1 grep x", {.Rg}},
		{"ls | xargs -0 grep x", {.Rg}},
		{"ls | xargs -- find", {.Fd}},
		{"ls | xargs", {}},
		// git push forms
		{"git -C /repo push", {.Push}},
		{"git -C /repo --no-pager push origin HEAD", {.Push}},
		{"git -c user.name=x push", {.Push}},
		{"git --git-dir=.git push", {.Push}},
		{"git --git-dir .git push", {.Push}},
		{"git --work-tree /w push", {.Push}},
		{"git --namespace ns push", {.Push}},
		{"git --config-env=a=b push", {.Push}},
		{"git --super-prefix x push", {.Push}},
		{"git --no-pager -- push", {.Push}},
		{"git push --dry-run", {}},
		{"git push -n origin main", {}},
		{"git push origin main -n", {}},
		{"git push -- -n", {.Push}},
		{"git push --force-with-lease", {.Push}},
		{"git commit -m 'push' && git push", {.Push}},
		{"git commit -m \"git push\"", {}},
		{"/usr/bin/git push", {.Push}},
		{"GIT_SSH=x git push", {.Push}},
		{"git -C", {}},
		// heredocs and here-strings
		{"cat <<EOF\ngrep -rn foo src/\nEOF", {}},
		{"cat <<'EOF'\nfind . -name '*.odin'\nEOF", {}},
		{"cat <<\"EOF\"\ngit push\nEOF\ngrep x", {.Rg}},
		{"cat <<-EOF\n\tgit push origin main\n\tEOF", {}},
		{"cat <<-EOF\n\tgit push\n\tEOF\nfind .", {.Fd}},
		{"cat <<EOF\nIt's a test\nEOF\ngrep foo bar", {.Rg}},
		{"cat <<EOF | grep foo\nhello\nEOF", {.Rg}},
		{"cat <<EOF\nsleep 60\nEOF", {}},
		{"cat <<A <<B\ngrep a\nA\nfind b\nB\ngit push", {.Push}},
		{"cat <<A <<B\ngrep a\nA\nfind b\nB", {}},
		{"cat <<EOF\ngrep x", {}},
		{"cat <<EOF\r\ngrep x\r\nEOF\r\nfind .", {.Fd}},
		{"cat << EOF\ngrep x\nEOF\nsleep 60", {.Sleep}},
		{"cat <<E\\OF\ngrep x\nEOF\nfind .", {.Fd}},
		{"cat <<\nfind .", {.Fd}},
		{"cat <<;grep x", {.Rg}},
		{"cat <<EOF;grep x\nbody\nEOF", {.Rg}},
		{"cat <<< \"grep foo\"", {}},
		{"cat <<< 'x'\ngrep -rn foo .", {.Rg}},
		{"cat <<< x; sleep 60", {.Sleep}},
		{"cat <<<x && find .", {.Fd}},
		{"python3 - <<'PY'\nimport os\nos.system('git push')\nPY", {}},
		// redirections
		{"grep foo 2>&1", {.Rg}},
		{"find . 2>/dev/null", {.Fd}},
		{"echo x >&2 && grep y", {.Rg}},
		{"echo x &> log; grep y", {.Rg}},
		{"echo x &>> log && find .", {.Fd}},
		{"grep x <&3", {.Rg}},
		{"cat < in | grep x > out", {.Rg}},
		// no_foreground_sleep: durations
		{"sleep 15", {.Sleep}},
		{"sleep 14", {}},
		{"sleep 14.9", {}},
		{"sleep 15.0", {.Sleep}},
		{"sleep 1m", {.Sleep}},
		{"sleep 0.25h", {.Sleep}},
		{"sleep 1d", {.Sleep}},
		{"sleep 10s", {}},
		{"sleep 14s", {}},
		{"sleep 10 5", {.Sleep}},
		{"sleep 1m 1s", {.Sleep}},
		{"sleep infinity", {.Sleep}},
		{"sleep inf", {.Sleep}},
		{"sleep $N", {}},
		{"sleep --help", {}},
		{"sleep", {}},
		{"sleep 1.2.3", {}},
		{"sleep .5", {}},
		{"sleep 30x", {}},
		{"sleep 60 > /dev/null", {.Sleep}},
		{"sleep 60>out", {}},
		{"sleep 5 >60", {}},
		{"sleep 60 2>&1", {.Sleep}},
		{"sleep 60 &> log", {.Sleep}},
		{"sleep 60 &>> log", {.Sleep}},
		{"sleep '60'", {.Sleep}},
		{"\"sleep\" 60", {.Sleep}},
		{"/bin/sleep 60", {.Sleep}},
		// no_foreground_sleep: background and wait
		{"sleep 60 &", {}},
		{"sleep 60 & echo started", {}},
		{"sleep 60 & wait", {.Sleep}},
		{"sleep 60 & echo x; wait $!", {.Sleep}},
		{"wait", {}},
		{"echo a & wait", {}},
		{"sleep 60 && echo done", {.Sleep}},
		{"sleep 60 && echo done &", {}},
		{"sleep 60 || true &", {}},
		{"sleep 60 | cat &", {}},
		{"sleep 60 | cat", {.Sleep}},
		{"sleep 60 & sleep 60", {.Sleep}},
		{"(sleep 60) &", {}},
		{"( sleep 60; echo x ) &", {}},
		{"{ sleep 60; } &", {}},
		{"{ sleep 60; }", {.Sleep}},
		{"nohup sleep 60 &", {}},
		{"nohup sleep 60", {.Sleep}},
		{"timeout 5 sleep 60", {}},
		{"timeout 30 sleep 60", {.Sleep}},
		{"timeout 0 sleep 60", {.Sleep}},
		{"timeout -s KILL 30 sleep 60", {.Sleep}},
		{"timeout -k 5 10 sleep 60", {}},
		{"timeout --signal TERM 5 sleep 60", {}},
		{"timeout 1m sleep 600", {.Sleep}},
		{"gtimeout 5 sleep 60", {}},
		{"timeout 30 bash -c 'sleep 60'", {}},
		{"for i in 1 2; do sleep 60; done", {.Sleep}},
		{"for i in 1 2; do sleep 60; done &", {}},
		{"for i in 1 2; do sleep 1; done", {}},
		{"while true; do sleep 60; done &", {}},
		{"while true; do sleep 60; done", {.Sleep}},
		{"until curl -s x; do sleep 30; done", {.Sleep}},
		{"if true; then sleep 60; fi", {.Sleep}},
		{"if true; then sleep 60; fi &", {}},
		{"case $x in a) sleep 60;; esac", {.Sleep}},
		{"case $x in a) sleep 60;; esac &", {}},
		{"case $x in a) echo;; b) sleep 60 ;; esac", {.Sleep}},
		{"case $x in a) sleep 60 ;& b) echo ;;& esac", {.Sleep}},
		{"echo `sleep 60`", {.Sleep}},
		{"x=$(sleep 60) &", {}},
		{"sleep 60; echo x &", {.Sleep}},
		{"echo x &\nsleep 60", {.Sleep}},
		{"echo x; sleep 60 &\nwait", {.Sleep}},
		{"sleep 60 &\necho y", {}},
		{"bash -c 'sleep 60'", {}},
		{"sh -c \"sleep 60\"", {}},
		{"xargs sleep 60", {.Sleep}},
		{"env -u X sleep 60", {.Sleep}},
		{"sudo sleep 60", {.Sleep}},
		{"command sleep 60", {.Sleep}},
		{"time sleep 60", {.Sleep}},
		{"exec sleep 60", {.Sleep}},
		{"FOO=1 sleep 60", {.Sleep}},
		{"sleep 60 # wait", {.Sleep}},
		{"# sleep 60", {}},
		{"echo 'sleep 60'", {}},
		{"echo sleep 60", {}},
		{"if sleep 60 & then :; fi", {}},
		{"{ sleep 60 & }", {}},
		{"(sleep 60 &)", {}},
		{"done; sleep 60", {.Sleep}},
		{"fi\nsleep 60", {.Sleep}},
		{"esac; sleep 60 &", {}},
		{"}; sleep 60", {.Sleep}},
		{") sleep 60", {.Sleep}},
		// mixed rules in one line
		{"grep x && find . && git push && sleep 60", {.Rg, .Fd, .Push, .Sleep}},
		{"sleep 60 & grep x | find . ; git push -n", {.Rg, .Fd}},
		// lookalikes in the command name: no match (known misses; bytes are compared as written)
		{"gr\u0435p foo", {}}, // Cyrillic е
		{"f\u0456nd .", {}}, // Cyrillic і
		{"g\u0456t push", {}},
		{"sl\u0435ep 60", {}},
		{"gr\u200dep foo", {}}, // a zero-width joiner inside
		{"\u200dgrep foo", {}}, // and before
		{"grep\u200d foo", {}}, // and after
		// escaped and quoted command names: the shell's word, so they match
		{"\\find .", {.Fd}},
		{"\\sleep 60", {.Sleep}},
		{"\\g\\r\\e\\p x", {.Rg}},
		{"\"gr\"ep x", {.Rg}},
		{"\"/usr/bin/grep\" x", {.Rg}},
		{"'git' push", {.Push}},
		// nested wrappers
		{"env nice grep foo", {}}, // known miss: nice is not a wrapper
		{"nohup nice grep x", {}}, // known miss: nice
		{"timeout 5 env grep foo", {.Rg}},
		{"exec grep foo", {.Rg}},
		{"command exec env grep foo", {.Rg}},
		{"command -- exec -- grep x", {.Rg}},
		{"sudo env timeout 5 find .", {.Fd}},
		{"time nohup git push", {.Push}},
		{"env timeout 5 sleep 60", {}}, // timeout caps the wait at 5 s
		{"timeout 5 env sleep 60", {}},
	}
	for c in cases {
		for r in Rule {
			want := r in c.want
			testing.expectf(t, match_command_guard(RULES[r], c.cmd) == want, "%s on %q: want %v", RULES[r], c.cmd, want)
			g, _ := builtin_guard(RULES[r])
			testing.expectf(t, match_guard(g, {tool = .Shell, command = c.cmd}) == want, "%s's spec on %q: want %v", RULES[r], c.cmd, want)
		}
		testing.expectf(t, !match_command_guard("unknown_rule", c.cmd) && !match_command_guard("", c.cmd), "an unknown rule matched %q", c.cmd)
	}
}

// Big inputs: a 64 KB pipeline, 1000 nested $( ), 1000 heredocs on one line. No crash, and the
// same answer twice.
@(test)
match_command_guard_big_inputs :: proc(t: ^testing.T) {
	long := strings.builder_make(context.temp_allocator)
	for strings.builder_len(long) < 64 * 1024 do strings.write_string(&long, "echo aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa | ")
	strings.write_string(&long, "grep x")
	nested := strings.builder_make(context.temp_allocator)
	for _ in 0 ..< 1000 do strings.write_string(&nested, "echo $( ")
	strings.write_string(&nested, "sleep 60; grep x")
	for _ in 0 ..< 1000 do strings.write_string(&nested, " )")
	heredocs := strings.builder_make(context.temp_allocator)
	strings.write_string(&heredocs, "cat")
	for _ in 0 ..< 1000 do strings.write_string(&heredocs, " <<EOF")
	strings.write_byte(&heredocs, '\n')
	for _ in 0 ..< 1000 do strings.write_string(&heredocs, "grep x\nEOF\n")
	strings.write_string(&heredocs, "find .")
	cases := [?]struct {
		cmd:  string,
		want: bit_set[Rule],
	} {
		{strings.to_string(long), {.Rg}},
		{strings.to_string(nested), {.Rg, .Sleep}},
		{strings.to_string(heredocs), {.Fd}}, // the bodies are skipped
	}
	for c, i in cases {
		for r in Rule {
			want := r in c.want
			testing.expectf(t, match_command_guard(RULES[r], c.cmd) == want, "%s on big input %d: want %v", RULES[r], i, want)
			testing.expectf(t, match_command_guard(RULES[r], c.cmd) == want, "%s on big input %d again: want %v", RULES[r], i, want)
		}
	}
}
