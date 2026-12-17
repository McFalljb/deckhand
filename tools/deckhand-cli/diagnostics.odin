package deckhand_cli

// An offline report: no core, socket, credentials or healthy window required.
// The window writes fixed fields (src/window_log.odin); never echo a malformed line.
import "core:fmt"
import "core:os"
import "core:slice"
import "core:strconv"
import "core:strings"

@(private = "file")
Cost :: struct {
	name, source: string,
	calls, wall, cpu, worst, worst_cpu, rss, rss_gain, lua, lua_gain: i64,
}

diagnostics_report :: proc(c: ^Ctx) -> int {
	home := c.getenv("HOME")
	if !strings.has_prefix(home, "/") {c.write_err(c, "No home directory for local diagnostics.\n"); return 1}
	a := context.temp_allocator
	base := fmt.tprintf("%s/Library/Application Support/Deckhand/run/diagnostics.log", home)
	costs := make(map[string]Cost, a)
	issues := make(map[string]int, a)
	first, last: string
	for path in ([]string{fmt.tprintf("%s.1", base), base}) {
		data, err := os.read_entire_file(path, a)
		if err != nil do continue
		for line in strings.split_lines(string(data), a) {
			fields := strings.fields(line, a)
			if len(fields) < 5 || len(fields[0]) != 20 do continue
			if fields[1] == "perf" && len(fields) == 13 {
				v: [9]i64
				valid := true
				for &n, i in v {
					ok: bool
					n, ok = strconv.parse_i64_of_base(fields[4+i], 10)
					if !ok || n < 0 {valid = false; break}
				}
				if !valid || v[0] == 0 do continue
				if fields[2] not_in costs do costs[fields[2]] = {name = fields[2]}
				row := &costs[fields[2]]
				row.calls += v[0]
				row.wall += v[1]
				row.cpu += v[2]
				if v[3] >= row.worst do row.source = fields[3]
				row.worst, row.worst_cpu = max(row.worst, v[3]), max(row.worst_cpu, v[4])
				row.rss, row.rss_gain = max(row.rss, v[5]), max(row.rss_gain, v[6])
				row.lua, row.lua_gain = max(row.lua, v[7]), max(row.lua_gain, v[8])
			} else if len(fields) == 5 && (fields[1] == "error" || fields[1] == "warning") {
				issues[strings.join(fields[1:], " ", a)] += 1
			} else do continue
			if first == "" do first = fields[0]
			last = fields[0]
		}
	}
	if first == "" {c.write_err(c, "No local diagnostics yet. Run a diagnostics-enabled Deckhand window first.\n"); return 1}
	rows := make([dynamic]Cost, a)
	for _, cost in costs do append(&rows, cost)
	slice.sort_by(rows[:], proc(x, y: Cost) -> bool {return x.worst > y.worst})
	fmt_line :: proc(c: ^Ctx, row: Cost) {
		per_call := 1000.0 * f64(row.calls)
		println_out(c, fmt.tprintf("%-15s %-7d %-8.2f %-8.2f %-8.2f %-8.2f %-7.1f %-7.1f %-7.1f %-7.1f  %s", row.name, row.calls, f64(row.wall)/per_call, f64(row.worst)/1000, f64(row.cpu)/per_call, f64(row.worst_cpu)/1000, f64(row.rss)/1024, f64(row.rss_gain)/1024, f64(row.lua)/1024, f64(row.lua_gain)/1024, row.source))
	}
	println_out(c, fmt.tprintf("Deckhand window  %s to %s  |  ms and MiB; stages overlap", first, last))
	println_out(c, "Operation       Calls   Avg ms   Max ms   CPU avg  CPU max  RSS     +RSS    Lua     +Lua     Source")
	for row in rows do fmt_line(c, row)
	println_out(c, "CPU: window thread. Memory: highest observed size and largest positive change, not allocation totals.")
	println_out(c, "\nIssues by source (count, severity, category, source, component)")
	if len(issues) == 0 do println_out(c, "None recorded.")
	for k, n in issues do println_out(c, fmt.tprintf("%-6d  %s", n, k))
	return 0
}
