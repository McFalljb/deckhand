package main

// The Jobs page's words (ui/deckhand/components/jobs.lua) read from its rendered rows: a schedule
// in plain words must mean the fire times the core's own parser gives the note's text
// (core.cron_parse, core.schedule_parse), or be the text as written; a run line as the core writes
// it (jobs.odin, the note's line: "- <stamp> <icon> <status> <dur>[ $cost] — <headline> ·
// [run](…)", a skip "- <stamp> ⏭ skipped (<reason>)[ ×N]") shows its time, result, duration,
// cost and headline.

import "core:fmt"
import "core:strconv"
import "core:strings"
import "core:testing"
import "core"
import "uiir"
import "uilua"

@(private = "file")
JW_UI :: #directory + "/../ui"

@(private = "file")
jw_start :: proc(t: ^testing.T, h: ^uilua.Host, pkg: ^uilua.Package) -> bool {
	p: uilua.Package
	err := uilua.package_read_bundled(&p, JW_UI)
	if !testing.expectf(t, err == "", "the bundled package reads: %s", err) do return false
	for &x in p.files do if x.path == "deckhand/root.lua" {
		delete(x.source, p.files.allocator)
		x.source = strings.clone(`return ui.component{id = "deckhand.root", render = function(p, st, ctx) return ui.column{key = "shell", grow = 1, ui.use("deckhand.jobs", {key = "deckhand.jobs"})} end}`, p.files.allocator)
	}
	uilua.package_seal(&p)
	pkg^ = p
	uilua.host_init(h)
	h.view_rev = 1
	assert(uilua.host_set_view(h, "status", `{"left_tab":"jobs"}`))
	assert(uilua.host_set_view(h, "jobs", `{"items":[]}`))
	ok := uilua.host_reload(h, pkg)
	return testing.expectf(t, ok && len(h.diags) == 0, "the package loads: %v", h.diags[:])
}

// The node keyed `key` under an ancestor keyed `parent` (0: none).
@(private = "file")
jw_node :: proc(tr: ^uiir.Tree, parent, key: string) -> u32 {
	for n, i in tr.nodes do if uiir.str_get(tr, n.key) == key {
		for p := n.parent; p != 0; p = tr.nodes[p].parent do if uiir.str_get(tr, tr.nodes[p].key) == parent do return u32(i)
	}
	return 0
}

@(private = "file")
jw_text :: proc(tr: ^uiir.Tree, parent, key: string) -> string {
	i := jw_node(tr, parent, key)
	return i == 0 ? "<none>" : uiir.str_get(tr, tr.nodes[i].text)
}

// One job with this schedule; its row's schedule line.
@(private = "file")
jw_words :: proc(h: ^uilua.Host, schedule: string) -> string {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"items":[{"id":"j","name":"J","owner_kind":"other","enabled":true,"schedule":`)
	core.json_quote(&b, schedule)
	strings.write_string(&b, `}]}`)
	h.view_rev += 1
	assert(uilua.host_set_view(h, "jobs", strings.to_string(b)))
	uilua.host_update(h)
	return jw_text(&h.profiles[uilua.PROFILE_DESKTOP].tree, "job:j", "schedule")
}

@(private = "file")
Jw_Fires :: struct {
	minute: bit_set[0 ..< 60;u64],
	hour:   bit_set[0 ..< 24;u32],
	dow:    bit_set[0 ..< 7;u8],
	dom:    int, // 0: every day of the month
}

@(private = "file")
JW_DAYS := [7]string{"Sundays", "Mondays", "Tuesdays", "Wednesdays", "Thursdays", "Fridays", "Saturdays"}

// What a cron phrase claims (ok = false: not a cron phrase, or one no schedule can mean).
@(private = "file")
jw_meaning :: proc(phrase: string) -> (f: Jw_Fires, ok: bool) {
	all_min: bit_set[0 ..< 60;u64]
	all_hour: bit_set[0 ..< 24;u32]
	for m in 0 ..< 60 do all_min += {m}
	for x in 0 ..< 24 do all_hour += {x}
	f.dow = {0, 1, 2, 3, 4, 5, 6}
	clock :: proc(s: string) -> (h, m: int, ok: bool) {
		if len(s) != 5 || s[2] != ':' do return
		h, _ = strconv.parse_int(s[:2], 10)
		m, _ = strconv.parse_int(s[3:], 10)
		return h, m, true
	}
	n := 0
	switch {
	case phrase == "Every minute":
		return {minute = all_min, hour = all_hour, dow = f.dow}, true
	case strings.has_prefix(phrase, "Every ") && strings.has_suffix(phrase, " minutes"):
		n, _ = strconv.parse_int(phrase[6:len(phrase) - 8], 10)
		// every N minutes: the same gap across the hour too
		if n <= 1 || 60 % n != 0 do return
		for m := 0; m < 60; m += n do f.minute += {m}
		f.hour = all_hour
		return f, true
	case strings.has_prefix(phrase, "Every hour") || strings.has_prefix(phrase, "Every ") && strings.contains(phrase, " hours"):
		rest := phrase[6:]
		n = 1
		if !strings.has_prefix(rest, "hour") {
			sp := strings.index_byte(rest, ' ')
			n, _ = strconv.parse_int(rest[:sp], 10)
			rest = rest[sp + 1:]
		}
		if n < 1 || 24 % n != 0 do return
		mm := 0
		if i := strings.index(rest, " at :"); i >= 0 do mm, _ = strconv.parse_int(rest[i + 5:], 10)
		f.minute = {mm}
		for x := 0; x < 24; x += n do f.hour += {x}
		return f, true
	}
	at := strings.last_index(phrase, " at ")
	if at < 0 do return
	h, m, cok := clock(phrase[at + 4:])
	if !cok do return
	f.minute, f.hour = {m}, {h}
	days := phrase[:at]
	switch {
	case days == "Daily":
	case days == "Weekdays":
		f.dow = {1, 2, 3, 4, 5}
	case days == "Weekends":
		f.dow = {0, 6}
	case strings.has_prefix(days, "Monthly on day "):
		f.dom, _ = strconv.parse_int(days[15:], 10)
	case:
		f.dow = {}
		list, _ := strings.replace_all(days, " and ", ", ", context.temp_allocator)
		for d in strings.split(list, ", ", context.temp_allocator) {
			found := false
			for name, i in JW_DAYS do if name == d {f.dow += {i}; found = true}
			if !found do return
		}
	}
	return f, true
}

// A schedule's words agree with the core: a cron phrase names exactly the core's fire times,
// "every" and "at" phrases the core's interval and moment, anything else is the note's text.
@(test)
jobs_schedule_words_mean_the_core_schedule :: proc(t: ^testing.T) {
	pkg: uilua.Package
	h: uilua.Host
	defer uilua.package_destroy(&pkg)
	defer uilua.host_destroy(&h)
	if !jw_start(t, &h, &pkg) do return
	cases := make([dynamic]string, context.temp_allocator)
	for n in 0 ..= 90 do append(&cases, fmt.tprintf("*/%d * * * *", n))
	for n in 0 ..= 30 do append(&cases, fmt.tprintf("0 */%d * * *", n), fmt.tprintf("15 */%d * * *", n))
	for m in ([]int{0, 5, 30, 59, 60}) do for x in ([]int{0, 9, 23, 24}) do append(&cases, fmt.tprintf("%d %d * * *", m, x))
	for d in 0 ..= 8 do append(&cases, fmt.tprintf("30 8 * * %d", d))
	append(&cases, "0 9 * * 1-5", "0 9 * * 0,6", "0 9 * * 6,0", "0 9 * * 6-7", "0 9 * * 0-6", "0 9 * * 1,4", "0 9 * * 0,7",
		"0 9 * * 5-7", "0 9 * * 1-5/2", "0 9 * * 1,3,5", "0 9 1 * *", "0 9 31 * *", "0 9 1 * 1", "0 9 * 1 *", "* * * * *",
		"15 * * * *", "*/15 9 * * *", "0 9-17 * * *", "00 09 * * *", "  0 9 * * *  ", "0 9 * * mon", "0 9 32 * *", "*/00 * * * *", "0 */00 * * *")
	phrased, raw := 0, 0
	for expr in cases {
		words := jw_words(&h, expr)
		c, cerr := core.cron_parse(strings.trim_space(expr))
		f, ok := jw_meaning(words)
		if !ok {
			testing.expectf(t, words == strings.trim_space(expr), "%q: %q is neither a schedule's meaning nor the text as written", expr, words)
			raw += 1
			continue
		}
		phrased += 1
		if !testing.expectf(t, cerr == "", "%q reads %q, but the core refuses it: %s", expr, words, cerr) do continue
		all_months := true
		for mo in 1 ..= 12 do if mo not_in c.month do all_months = false
		days_ok := f.dom == 0 ? c.dom_any && c.dow == f.dow : !c.dom_any && c.dow_any && card(c.dom) == 1 && f.dom in c.dom
		testing.expectf(t, c.minute == f.minute && c.hour == f.hour && days_ok && all_months,
			"%q reads %q: minutes %v hours %v (core %v %v), days %v dom %d (core %v any %v, dom any %v)", expr, words, f.minute, f.hour, c.minute, c.hour, f.dow, f.dom, c.dow, c.dow_any, c.dom_any)
	}
	// sometimes: both branches ran
	testing.expectf(t, phrased > 40 && raw > 40, "phrased %d, raw %d", phrased, raw)

	// every N, at, manual: the core's interval and moment; unknown forms as written
	for x in ([][2]string{{"every 6h", "Every 6 hours"}, {"every 1h", "Every hour"}, {"every 30m", "Every 30 minutes"}, {"every 90m", "Every 90 minutes"},
		{"every 1d", "Every day"}, {"every 2d", "Every 2 days"}, {"every 90s", "every 90s"}, {"every 0h", "every 0h"}, {"manual", "Manual"}, {"", ""},
		{"at 2026-12-20 09:00", "Once, Dec 20, 2026 at 09:00"}, {"at 2028-02-29 23:59", "Once, Feb 29, 2028 at 23:59"},
		{"at 2026-02-29 09:00", "at 2026-02-29 09:00"}, {"at 2026-13-01 09:00", "at 2026-13-01 09:00"}, {"at 2026-12-20 24:00", "at 2026-12-20 24:00"},
		{"daily 09:00", "daily 09:00"}, {"weekly", "weekly"}}) {
		words := jw_words(&h, x[0])
		testing.expectf(t, words == x[1], "%q reads %q, want %q", x[0], words, x[1])
		s, err := core.schedule_parse(x[0])
		if strings.has_prefix(words, "Once, ") do testing.expectf(t, err == "" && s.kind == .At, "%q: the core reads a moment (%s)", x[0], err)
		if strings.has_prefix(words, "Every ") {
			unit := strings.has_suffix(words, "minutes") || strings.has_suffix(words, "minute") ? i64(60) : strings.has_suffix(words, "hours") || strings.has_suffix(words, "hour") ? 3600 : 86400
			n, has := strconv.parse_i64(strings.fields(words, context.temp_allocator)[1], 10)
			if !has do n = 1
			testing.expectf(t, err == "" && s.kind == .Every && s.every == n * unit, "%q reads %q, the core every %d s (%s)", x[0], words, s.every, err)
		}
		if words == x[0] && x[0] != "" do testing.expectf(t, err != "" || x[0] == "every 90s", "%q is valid, yet shown as written", x[0])
	}
}

// Run lines in the core's own format: time, result word, duration (and cost), headline. A line in
// another shape is shown as written.
@(test)
jobs_run_lines_read_the_core_format :: proc(t: ^testing.T) {
	pkg: uilua.Package
	h: uilua.Host
	defer uilua.package_destroy(&pkg)
	defer uilua.host_destroy(&h)
	if !jw_start(t, &h, &pkg) do return
	line :: proc(stamp, status, dur, cost, headline: string) -> string {
		l := fmt.tprintf("- %s %s %s %s", stamp, core.job_status_icon(status), status, dur)
		if cost != "" do l = fmt.tprintf("%s $%s", l, cost)
		return fmt.tprintf("%s — %s · [run](file:///notes/jobs/runs/x/summary.md)", l, headline)
	}
	Want :: struct {
		line, at, result, took, headline: string,
	}
	wants := []Want{
		{line("2026-12-14 09:00", "ok", "2m05s", "0.12", "All tests passed"), "Dec 14, 09:00", "Passed", "2 min · $0.12", "All tests passed"},
		{line("2026-12-13 23:59", "failed", "45s", "", "stopped by the user"), "Dec 13, 23:59", "Stopped", "45 s", "stopped by the user"},
		{line("2026-01-02 07:05", "needs_you", "1h02m", "3.50", "approve the force push"), "Jan 2, 07:05", "Needs you", "1 h 2 min · $3.50", "approve the force push"},
		{line("2026-06-30 12:00", "weird_state", "3s", "", "new"), "Jun 30, 12:00", "Weird state", "3 s", "new"},
		{"- 2026-12-12 09:00 ⏭ skipped (asleep) ×3", "Dec 12, 09:00", "Skipped", "", "asleep ×3"},
		{"- 2026-12-11 09:00 ⏭ skipped (overlap)", "Dec 11, 09:00", "Skipped", "", "overlap"},
	}
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"items":[{"id":"j","name":"J","owner_kind":"other","enabled":true,"schedule":"manual","history":[`)
	for w, i in wants {
		if i > 0 do strings.write_byte(&b, ',')
		core.json_quote(&b, w.line)
	}
	strings.write_string(&b, `,"ok: built"]}]}`)
	h.view_rev += 1
	assert(uilua.host_set_view(&h, "jobs", strings.to_string(b)))
	uilua.host_update(&h)
	tr := &h.profiles[uilua.PROFILE_DESKTOP].tree
	name := jw_node(tr, "job:j", "name")
	if !testing.expect(t, name != 0, "the job's row") do return
	ok, err := uilua.host_event(&h, uilua.PROFILE_DESKTOP, tr.nodes[name].id, "press")
	testing.expectf(t, ok, "open the row: %s", err)
	uilua.host_update(&h)
	tr = &h.profiles[uilua.PROFILE_DESKTOP].tree
	for w, i in wants {
		run := fmt.tprintf("run:%d", i + 1)
		testing.expectf(t, jw_text(tr, run, "when") == w.at, "%s when: %q", run, jw_text(tr, run, "when"))
		st := jw_node(tr, run, "status")
		testing.expectf(t, st != 0 && uiir.str_get(tr, tr.nodes[st].sem.label) == w.result, "%s result: %q", run, st != 0 ? uiir.str_get(tr, tr.nodes[st].sem.label) : "<none>")
		testing.expectf(t, jw_text(tr, run, "took") == w.took, "%s took: %q", run, jw_text(tr, run, "took"))
		testing.expectf(t, jw_text(tr, run, "headline") == w.headline, "%s headline: %q", run, jw_text(tr, run, "headline"))
	}
	other := jw_node(tr, "runs", fmt.tprintf("run:%d", len(wants) + 1))
	testing.expectf(t, other != 0 && uiir.str_get(tr, tr.nodes[other].text) == "ok: built", "another shape stays as written")
}
