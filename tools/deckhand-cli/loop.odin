package deckhand_cli

// `deckhand loop candidates [--top N] [--class err|poll|slow] [--json]`: the ranked candidate list
// (the core's loop_candidates). Text: one line per candidate, as scripts/loop-eval/replay.py rank
// prints its table; --json: the core's data object as it is. Not ranked yet, the index updating, or
// an error: one line saying so, exit 1. Exit 2 on a usage error.

import "core:encoding/json"
import "core:fmt"
import "core:strconv"
import "core:strings"

LOOP_USAGE :: `Usage:
  deckhand loop candidates [--top N] [--class err|poll|slow] [--json]`

parse_loop_cli :: proc(args: []string) -> (cmd: string, as_json: bool, err: string) {
	if len(args) == 0 || args[0] != "candidates" do return "", false, LOOP_USAGE
	f, ferr := parse_flags(args[1:], {"top", "class"}, {"json"})
	if ferr != "" do return "", false, ferr
	if len(f.pos) > 0 do return "", false, fmt.aprintf("unexpected argument %q", f.pos[0])
	w := jw_begin()
	jw_str(&w, "type", "loop_candidates")
	if s, ok := f.vals["top"]; ok {
		n, pok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
		if !pok || n < 1 || n > 50 do return "", false, "--top must be a whole number between 1 and 50"
		jw_int(&w, "top", n)
	}
	if s, ok := f.vals["class"]; ok {
		cl := strings.trim_space(s)
		if cl != "err" && cl != "poll" && cl != "slow" do return "", false, "--class must be err, poll or slow"
		jw_str(&w, "class", cl)
	}
	return jw_end(&w), f.bools["json"], ""
}

// s right-aligned in w columns (Odin's %3d pads with zeros)
@(private = "file")
loop_pad :: proc(s: string, w: int) -> string {
	return len(s) >= w ? s : strings.concatenate({strings.repeat(" ", w - len(s), context.temp_allocator), s}, context.temp_allocator)
}

// The title without the memory fence around it (the CLI prints to the user, not to a model).
@(private = "file")
loop_unfence :: proc(s: string) -> string {
	out := strings.trim_space(s)
	out = strings.trim_prefix(out, "<<<MEMORY_DATA_START>>>")
	out = strings.trim_suffix(out, "<<<MEMORY_DATA_END>>>")
	return strings.trim_space(out)
}

run_loop :: proc(c: ^Ctx, args: []string) -> int {
	if len(args) > 0 && (args[0] == "--help" || args[0] == "-h" || args[0] == "help") {
		println_out(c, LOOP_USAGE)
		return 0
	}
	cmd, as_json, uerr := parse_loop_cli(args)
	if uerr != "" {
		c.write_err(c, strings.concatenate({"deckhand loop: ", uerr, uerr == LOOP_USAGE ? "" : "\n" + LOOP_USAGE, "\n"}))
		return 2
	}
	t, terr := transport(c)
	if terr != "" {
		c.write_err(c, fmt.aprintf("deckhand loop candidates: %s\n", terr))
		return 1
	}
	result, err := t.call(t, cmd, DEFAULT_TIMEOUT_MS)
	if err != "" {
		c.write_err(c, fmt.aprintf("deckhand loop candidates: %s\n", err))
		return 1
	}
	if !is_true(result, "ok") {
		c.write_err(c, fmt.aprintf("deckhand loop candidates: %s\n", get_text(result, "error")))
		return 1
	}
	data := get_obj(result, "data")
	if !is_true(data, "ready") {
		why := get_text(data, "error")
		if why != "" do why = fmt.aprintf("couldn't rank: %s", why)
		else if is_true(data, "updating") do why = "memory index is updating; try again shortly"
		else do why = "nothing ranked yet; try again shortly"
		c.write_err(c, fmt.aprintf("deckhand loop candidates: %s\n", why))
		return 1
	}
	if as_json {
		println_out(c, json_text(data))
		return 0
	}
	cands := get_arr(data, "candidates")
	calls, _ := get_int(data, "calls")
	if len(cands) == 0 {
		println_out(c, fmt.aprintf("nothing recurring in the last 14 days (ranked over %d calls)", calls))
		return 0
	}
	for v in cands {
		x, _ := v.(json.Object)
		k := get_obj(x, "counted")
		rank, _ := get_int(x, "rank")
		score, _ := get_num(x, "score")
		hits, _ := get_int(k, "hits")
		sess, _ := get_int(k, "root_sessions")
		days, _ := get_int(k, "days")
		title := loop_unfence(get_text(x, "title"))
		n := 0
		for _, i in title { // 110 characters, as replay.py's key[:110]
			if n == 110 {
				title = title[:i]
				break
			}
			n += 1
		}
		println_out(c, fmt.aprintf("%s  %s  %-4s  n=%-5d sess=%-4d days=%-2d  %s", loop_pad(fmt.tprintf("%d", rank), 3), loop_pad(fmt.tprintf("%.1f", score), 10), get_text(x, "class"), hits, sess, days, title))
	}
	return 0
}
