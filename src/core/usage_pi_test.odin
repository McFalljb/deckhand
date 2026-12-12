package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

// The "now" a usage test scans at: local noon of usage_now()'s day. Its "today" turns, a few
// minutes before it, are on the same local day (usage_local_day_start) at whatever time the tests
// run; a real now just after midnight put them on yesterday.
usage_test_noon :: proc() -> i64 {
	c, _ := unix_to_local(usage_now())
	noon, _ := local_to_unix({c.year, c.month, c.day, 12, 0})
	return noon
}

@(test)
usage_pi_formatting :: proc(t: ^testing.T) {
	testing.expect_value(t, usage_tokens_text(0), "0")
	testing.expect_value(t, usage_tokens_text(842), "842")
	testing.expect_value(t, usage_tokens_text(4_250), "4.2k")
	testing.expect_value(t, usage_tokens_text(420_000), "420k")
	testing.expect_value(t, usage_tokens_text(1_450_000), "1.4M")
	testing.expect_value(t, usage_tokens_text(1_460_000), "1.5M")
	testing.expect_value(t, usage_tokens_text(142_000_000), "142M")
	testing.expect_value(t, usage_tokens_text(1_250_000_000), "1.2B")

	testing.expect_value(t, usage_cost_text(0), "")
	testing.expect_value(t, usage_cost_text(0.002), "<$0.01")
	testing.expect_value(t, usage_cost_text(6.712), "$6.71")
	testing.expect_value(t, usage_cost_text(142.4), "$142")

	testing.expect_value(t, usage_provider_source("antigravity"), Usage_Source.Antigravity)
	testing.expect_value(t, usage_provider_source("antigravity-work"), Usage_Source.Antigravity)
	testing.expect_value(t, usage_provider_source("openai"), Usage_Source.Pi)
	testing.expect_value(t, usage_provider_label("antigravity"), "Antigravity")
	testing.expect_value(t, usage_provider_label("antigravity-work"), "Antigravity · work")
	testing.expect_value(t, usage_provider_label("openai"), "OpenAI (pi)")
	testing.expect_value(t, usage_provider_label("opencode-go"), "OpenCode (pi)")
	testing.expect_value(t, usage_provider_label("custom-lab"), "Custom lab (pi)")
}

@(test)
usage_pi_scan_and_rows :: proc(t: ^testing.T) {
	dir, err := os.make_directory_temp("", "dh-usage-pi-*", context.temp_allocator)
	testing.expect(t, err == nil, "temp dir")
	defer os.remove_all(dir)

	proj := fmt.tprintf("%s/--Users-test-proj--", dir)
	testing.expect(t, os.make_directory_all(proj) == nil, "proj dir")

	now := usage_test_noon()
	ts_today := now - 120 // 2 minutes ago
	ts_week := now - 3 * 86400 // 3 days ago
	ts_month := now - 15 * 86400 // 15 days ago
	ts_old := now - 40 * 86400 // outside 30d cutoff

	mk_line :: proc(ts_s: i64, prov, model: string, inp, outp, cr: i64, cost: f64) -> string {
		return fmt.tprintf(
			`{{"type":"message","message":{{"role":"assistant","provider":"%s","model":"%s","timestamp":%d,"usage":{{"input":%d,"output":%d,"cacheRead":%d,"cacheWrite":0,"cost":{{"total":%.4f}}}}}}}}`,
			prov, model, ts_s * 1000, inp, outp, cr, cost,
		)
	}

	s1 := strings.concatenate({
		`{"type":"session","id":"s1"}`, "\n",
		`{"type":"message","message":{"role":"user","content":"hi"}}`, "\n",
		`not json at all`, "\n",
		mk_line(ts_today, "antigravity", "gemini-4-neon", 100_000, 10_000, 900_000, 0), "\n",
		mk_line(ts_week, "antigravity", "gemini-4-neon", 200_000, 20_000, 1_800_000, 0), "\n",
		mk_line(ts_old, "antigravity", "gemini-old", 9_999_999, 0, 0, 0), "\n",
		mk_line(ts_today, "antigravity", "gemini-4-neon", 0, 0, 0, 0), "\n", // zero-usage turn skipped
		mk_line(ts_today, "openai", "gpt-6-astra", 200_000, 30_000, 190_000, 1.24), "\n",
		mk_line(ts_week, "openai", "gpt-6.1-sol", 400_000, 50_000, 1_000_000, 5.47), "\n",
		mk_line(ts_month, "openai", "gpt-6-astra", 500_000, 50_000, 2_000_000, 11.69), "\n",
		mk_line(ts_week, "opencode-go", "deepseek-v4.1-flash", 500_000, 100_000, 2_000_000, 0.19), "\n",
	}, context.temp_allocator)
	f1 := fmt.tprintf("%s/sess1.jsonl", proj)
	testing.expect(t, os.write_entire_file_from_bytes(f1, transmute([]u8)s1) == nil, "write sess1")

	res := usage_pi_scan_dir(dir, now, use_cache = false)
	defer usage_pi_result_free(res)

	testing.expect_value(t, len(res.entries), 3)
	// Antigravity comes first, then pi providers by 7d cost/tokens descending (openai > opencode-go)
	ag := res.entries[0]
	testing.expect_value(t, ag.source, Usage_Source.Antigravity)
	testing.expect_value(t, ag.provider, "antigravity")
	testing.expect_value(t, ag.label, "Antigravity")
	testing.expect_value(t, ag.today.turns, i64(1))
	testing.expect_value(t, usage_period_tokens(ag.today), i64(1_010_000))
	testing.expect_value(t, ag.week.turns, i64(2))
	testing.expect_value(t, usage_period_tokens(ag.month), i64(3_030_000)) // 40d turn excluded!

	oa := res.entries[1]
	testing.expect_value(t, oa.source, Usage_Source.Pi)
	testing.expect_value(t, oa.provider, "openai")
	testing.expect_value(t, oa.label, "OpenAI (pi)")
	testing.expect_value(t, oa.today.turns, i64(1))
	testing.expect_value(t, oa.week.turns, i64(2))
	testing.expect_value(t, oa.month.turns, i64(3))
	testing.expect_value(t, len(oa.models), 2)
	testing.expect_value(t, oa.models[0].model, "gpt-6-astra") // $12.93 > $5.47

	oc := res.entries[2]
	testing.expect_value(t, oc.provider, "opencode-go")
	testing.expect_value(t, oc.today.turns, i64(0))
	testing.expect_value(t, oc.week.turns, i64(1))

	// Check row and tooltip formatting.
	ag_row := usage_row(ag, now)
	testing.expect_value(t, ag_row.note, "today 1.0M tok · 7d 3.0M tok")
	testing.expect_value(t, ag_row.line, "today 1.0M")
	testing.expect(t, strings.contains(ag_row.tip, "Antigravity (pi sessions)"), ag_row.tip)
	testing.expect(t, strings.contains(ag_row.tip, "gemini-4-neon"), ag_row.tip)

	oa_row := usage_row(oa, now)
	testing.expect_value(t, oa_row.note, "today $1.24 (420k) · 7d $6.71")
	testing.expect_value(t, oa_row.line, "today $1.24")
	testing.expect(t, strings.contains(oa_row.tip, "gpt-6-astra"), oa_row.tip)

	oc_row := usage_row(oc, now)
	testing.expect_value(t, oc_row.note, "7d $0.19 (2.6M)")
	testing.expect_value(t, oc_row.line, "7d $0.19")
}

// An Antigravity reply's `usage.agyActual` (its real counts, when input/cacheRead show a subagent's
// context size or agy spent tokens outside the turn) is counted instead of the visible fields.
@(test)
usage_pi_prefers_agy_actual :: proc(t: ^testing.T) {
	dir, err := os.make_directory_temp("", "dh-usage-pi-actual-*", context.temp_allocator)
	testing.expect(t, err == nil, "temp dir")
	defer os.remove_all(dir)
	proj := fmt.tprintf("%s/--Users-test-proj--", dir)
	testing.expect(t, os.make_directory_all(proj) == nil, "proj dir")

	now := usage_test_noon()
	ms := (now - 60) * 1000
	s := strings.concatenate({
		// scaled to a 184k context, really 655,853 + 14,862,409 + 4,000 output
		fmt.tprintf(`{{"type":"message","message":{{"role":"assistant","provider":"antigravity","model":"default","timestamp":%d,"usage":{{"input":7678,"output":4000,"cacheRead":176322,"cacheWrite":0,"totalTokens":184000,"agyActual":{{"input":655853,"output":4000,"cacheRead":14862409,"cacheWrite":0}},"cost":{{"total":0}}}}}}}}`, ms), "\n",
		// a bridged-tool leg: its cacheRead is the context size, its real usage is on the last reply
		fmt.tprintf(`{{"type":"message","message":{{"role":"assistant","provider":"antigravity","model":"default","timestamp":%d,"usage":{{"input":0,"output":0,"cacheRead":350000,"cacheWrite":0,"totalTokens":350000,"agyActual":{{"input":0,"output":0,"cacheRead":0,"cacheWrite":0}},"cost":{{"total":0}}}}}}}}`, ms), "\n",
		// no agyActual: the visible fields
		fmt.tprintf(`{{"type":"message","message":{{"role":"assistant","provider":"antigravity","model":"default","timestamp":%d,"usage":{{"input":1200,"output":80,"cacheRead":300,"cacheWrite":0,"cost":{{"total":0}}}}}}}}`, ms), "\n",
	}, context.temp_allocator)
	testing.expect(t, os.write_entire_file_from_bytes(fmt.tprintf("%s/s.jsonl", proj), transmute([]u8)s) == nil, "write")

	res := usage_pi_scan_dir(dir, now, use_cache = false)
	defer usage_pi_result_free(res)
	testing.expect_value(t, len(res.entries), 1)
	if len(res.entries) != 1 do return
	ag := res.entries[0]
	testing.expect_value(t, ag.today.turns, i64(2))
	testing.expect_value(t, ag.today.input, i64(655_853 + 1200))
	testing.expect_value(t, ag.today.cache_read, i64(14_862_409 + 300))
	testing.expect_value(t, ag.today.output, i64(4000 + 80))
}

// A partial or malformed `agyActual` falls back field by field to the visible numbers, never below
// 0; pi's compaction and branch summary entries count their own model call (attributed to the
// session's model then), so with agy's /compact on the next reply's agyActual every token counts once.
@(test)
usage_pi_agy_actual_fallback_and_summaries :: proc(t: ^testing.T) {
	parse :: proc(s: string) -> json.Object {
		v, _ := json.parse_string(s, allocator = context.temp_allocator)
		return v.(json.Object) or_else nil
	}
	u := parse(`{"input":100,"output":50,"cacheRead":7,"agyActual":{"input":5000,"output":"lots","cacheRead":-3}}`)
	testing.expect_value(t, usage_agy_actual(u, "input", 100), i64(5000))
	testing.expect_value(t, usage_agy_actual(u, "output", 50), i64(50))     // malformed: visible
	testing.expect_value(t, usage_agy_actual(u, "cacheRead", 7), i64(0))    // negative: 0
	testing.expect_value(t, usage_agy_actual(u, "cacheWrite", 9), i64(9))   // missing: visible
	testing.expect_value(t, usage_agy_actual(parse(`{"agyActual":[1]}`), "input", 4), i64(4))
	testing.expect_value(t, usage_agy_actual(parse(`{"agyActual":{"input":12.0}}`), "input", 4), i64(12))
	testing.expect_value(t, usage_agy_actual(parse(`{}`), "input", -4), i64(0))

	dir, err := os.make_directory_temp("", "dh-usage-pi-sum-*", context.temp_allocator)
	testing.expect(t, err == nil, "temp dir")
	defer os.remove_all(dir)
	proj := fmt.tprintf("%s/--Users-test-proj--", dir)
	testing.expect(t, os.make_directory_all(proj) == nil, "proj dir")

	now := usage_test_noon()
	ms := (now - 60) * 1000
	y, mo, d := time.date(time.unix(now - 60, 0))
	h, mi, sc := time.clock(time.unix(now - 60, 0))
	iso := fmt.tprintf("%04d-%02d-%02dT%02d:%02d:%02d.000Z", y, int(mo), d, h, mi, sc)
	s := strings.concatenate({
		`{"type":"model_change","provider":"antigravity","modelId":"default"}`, "\n",
		// pi summarized before any reply: the session's model from model_change
		fmt.tprintf(`{{"type":"branch_summary","id":"b1","timestamp":"%s","summary":"S","usage":{{"input":10,"output":1,"cacheRead":0,"cacheWrite":0,"agyActual":{{"input":20}},"cost":{{"total":0}}}}}}`, iso), "\n",
		// partial agyActual: input from it, output and cacheRead visible; cacheWrite clamped
		fmt.tprintf(`{{"type":"message","message":{{"role":"assistant","provider":"antigravity","model":"default","timestamp":%d,"usage":{{"input":100,"output":50,"cacheRead":7,"cacheWrite":-5,"agyActual":{{"input":5000,"output":"x"}},"cost":{{"total":0}}}}}}}}`, ms), "\n",
		// pi's compaction: agy wrote the summary (9,000 in, 700 out), counted here only
		fmt.tprintf(`{{"type":"compaction","id":"c1","timestamp":"%s","summary":"S","firstKeptEntryId":"x","tokensBefore":1,"usage":{{"input":9000,"output":700,"cacheRead":0,"cacheWrite":0,"cost":{{"total":0}}}}}}`, iso), "\n",
		// the next reply: its own 1,200 + agy's /compact (400 in, 60 out, 50,000 cached) on agyActual
		fmt.tprintf(`{{"type":"message","message":{{"role":"assistant","provider":"antigravity","model":"default","timestamp":%d,"usage":{{"input":1200,"output":80,"cacheRead":300,"cacheWrite":0,"agyActual":{{"input":1600,"output":140,"cacheRead":50300,"cacheWrite":0}},"cost":{{"total":0}}}}}}}}`, ms), "\n",
		// another provider: pi's summary for it is counted too, as that provider's
		`{"type":"model_change","provider":"anthropic","modelId":"claude-sonnet-4-5"}`, "\n",
		fmt.tprintf(`{{"type":"compaction","id":"c2","timestamp":"%s","summary":"S","firstKeptEntryId":"y","tokensBefore":1,"usage":{{"input":3000,"output":200,"cacheRead":0,"cacheWrite":0,"cost":{{"total":0.02}}}}}}`, iso), "\n",
		// a compaction entry with no usage (an older pi, or a hook's summary): nothing
		fmt.tprintf(`{{"type":"compaction","id":"c3","timestamp":"%s","summary":"S","firstKeptEntryId":"z","tokensBefore":1}}`, iso), "\n",
	}, context.temp_allocator)
	testing.expect(t, os.write_entire_file_from_bytes(fmt.tprintf("%s/s.jsonl", proj), transmute([]u8)s) == nil, "write")

	res := usage_pi_scan_dir(dir, now, use_cache = false)
	defer usage_pi_result_free(res)
	if !testing.expect_value(t, len(res.entries), 2) do return
	for e in res.entries {
		switch e.provider {
		case "antigravity":
			testing.expect_value(t, e.today.turns, i64(4))
			testing.expect_value(t, e.today.input, i64(20 + 5000 + 9000 + 1600))
			testing.expect_value(t, e.today.output, i64(1 + 50 + 700 + 140))
			testing.expect_value(t, e.today.cache_read, i64(7 + 50300))
			testing.expect_value(t, e.today.cache_write, i64(0))
		case "anthropic":
			testing.expect_value(t, e.today.turns, i64(1))
			testing.expect_value(t, e.today.input, i64(3000))
			testing.expect_value(t, e.today.output, i64(200))
		case:
			testing.expectf(t, false, "unexpected provider %s", e.provider)
		}
	}
}

when TEST_HOOKS {
@(test)
usage_pi_incremental_cache :: proc(t: ^testing.T) {
	usage_pi_reset_for_test()
	defer usage_pi_reset_for_test()

	dir, err := os.make_directory_temp("", "dh-usage-pi-cache-*", context.temp_allocator)
	testing.expect(t, err == nil, "temp dir")
	defer os.remove_all(dir)

	proj := fmt.tprintf("%s/--Users-test-proj--", dir)
	testing.expect(t, os.make_directory_all(proj) == nil, "proj dir")

	now := usage_test_noon()
	f1 := fmt.tprintf("%s/sess1.jsonl", proj)
	line1 := fmt.tprintf(`{{"type":"message","message":{{"role":"assistant","provider":"anthropic","model":"claude-sonnet-4-5","timestamp":%d,"usage":{{"input":1000,"output":200,"cacheRead":0,"cacheWrite":0,"cost":{{"total":0.05}}}}}}}}` + "\n", (now - 60) * 1000)
	testing.expect(t, os.write_entire_file_from_bytes(f1, transmute([]u8)line1) == nil, "write 1")

	r1 := usage_pi_scan_dir(dir, now, use_cache = true)
	testing.expect_value(t, len(r1.entries), 1)
	testing.expect_value(t, r1.entries[0].today.turns, i64(1))
	usage_pi_result_free(r1)

	// Re-scan unchanged file (cache hit).
	r2 := usage_pi_scan_dir(dir, now, use_cache = true)
	testing.expect_value(t, len(r2.entries), 1)
	testing.expect_value(t, r2.entries[0].today.turns, i64(1))
	usage_pi_result_free(r2)

	// Append a second turn (size changes -> cache invalidates and re-parses).
	both := strings.concatenate({line1, line1}, context.temp_allocator)
	testing.expect(t, os.write_entire_file_from_bytes(f1, transmute([]u8)both) == nil, "write 2")
	r3 := usage_pi_scan_dir(dir, now, use_cache = true)
	testing.expect_value(t, len(r3.entries), 1)
	testing.expect_value(t, r3.entries[0].today.turns, i64(2))
	usage_pi_result_free(r3)

	// Delete file -> evicted cleanly.
	os.remove(f1)
	r4 := usage_pi_scan_dir(dir, now, use_cache = true)
	testing.expect_value(t, len(r4.entries), 0)
	usage_pi_result_free(r4)
}
} // when TEST_HOOKS

// Regression for #281: usage_snapshot_json() must emit valid JSON when pi usage accounts
// have month.turns > 0 (unescaped `{` in fmt.sbprintf emitted `%!(MISSING CLOSE BRACE)`
// and broke Atlas's control-socket get_state).
@(test)
usage_pi_state_json_is_valid_json :: proc(t: ^testing.T) {
	saved := state
	defer state = saved
	state = {}

	models := [?]Usage_Model_Totals{
		{
			model = "gpt-6-astra",
			month = {turns = 3, input = 1000, output = 500, cache_read = 200, cache_write = 100, cost = 1.25},
		},
	}
	entries := [?]Usage_Account{
		{
			key      = "pi:openai",
			source   = .Pi,
			provider = "openai",
			label    = "OpenAI (pi)",
			status   = .Ok,
			today    = {turns = 1, input = 400, output = 100, cost = 0.25},
			week     = {turns = 2, input = 700, output = 300, cost = 0.75},
			month    = {turns = 3, input = 1000, output = 500, cache_read = 200, cache_write = 100, cost = 1.25},
			models   = models[:],
		},
	}
	state.usage = entries[:]

	raw := state_json()
	testing.expectf(t, !strings.contains(raw, "%!("), "state_json emitted fmt error: %s", raw)
	v, perr := json.parse(transmute([]u8)raw, allocator = context.temp_allocator)
	testing.expectf(t, perr == .None, "state_json must be valid JSON, parse error: %v", perr)
	if perr != .None do return
	root_obj := v.(json.Object)
	usage_arr := root_obj["usage"].(json.Array)
	testing.expect_value(t, len(usage_arr), 1)
	u0 := usage_arr[0].(json.Object)
	today := u0["today"].(json.Object)
	testing.expect_value(t, i64(today["turns"].(json.Float)), i64(1))
	month := u0["month"].(json.Object)
	testing.expect_value(t, i64(month["total_tokens"].(json.Float)), i64(1800))
	mods := u0["models"].(json.Array)
	testing.expect_value(t, len(mods), 1)
	m0 := mods[0].(json.Object)
	testing.expect_value(t, m0["model"].(json.String), "gpt-6-astra")
}

@(test)
usage_pi_nested_subagents_and_safety :: proc(t: ^testing.T) {
	dir, err := os.make_directory_temp("", "dh-usage-pi-nested-*", context.temp_allocator)
	testing.expect(t, err == nil, "temp dir")
	defer os.remove_all(dir)

	outside, oerr := os.make_directory_temp("", "dh-usage-pi-outside-*", context.temp_allocator)
	testing.expect(t, oerr == nil, "outside temp dir")
	defer os.remove_all(outside)

	proj := fmt.tprintf("%s/--Users-test-proj--", dir)
	run_d2 := fmt.tprintf("%s/parent-stem/run-1", proj)
	run_d3 := fmt.tprintf("%s/parent-stem/batch-a/run-2", proj)
	too_deep := fmt.tprintf("%s/parent-stem/a/b/c", proj) // depth 4 below <sessions>/<project>/
	artifacts_dir := fmt.tprintf("%s/parent-stem/subagent-artifacts", proj)
	testing.expect(t, os.make_directory_all(run_d2) == nil, "run_d2")
	testing.expect(t, os.make_directory_all(run_d3) == nil, "run_d3")
	testing.expect(t, os.make_directory_all(too_deep) == nil, "too_deep")
	testing.expect(t, os.make_directory_all(artifacts_dir) == nil, "artifacts_dir")

	now := usage_test_noon()
	ts := (now - 60) * 1000
	mk := proc(ts_ms: i64, prov, model: string, inp, outp: i64, cost: f64) -> string {
		return fmt.tprintf(
			`{{"type":"message","message":{{"role":"assistant","provider":"%s","model":"%s","timestamp":%d,"usage":{{"input":%d,"output":%d,"cacheRead":0,"cacheWrite":0,"cost":{{"total":%.4f}}}}}}}}` + "\n",
			prov, model, ts_ms, inp, outp, cost,
		)
	}

	// Depth 0: top-level parent transcript (1 turn, 1000 tok)
	parent_f := fmt.tprintf("%s/parent-stem.jsonl", proj)
	testing.expect(t, os.write_entire_file_from_bytes(parent_f, transmute([]u8)mk(ts, "antigravity", "gemini-4-neon", 800, 200, 0)) == nil)

	// Depth 2: <project>/<parent-stem>/run-1/session.jsonl (1 turn, 2000 tok)
	child_d2 := fmt.tprintf("%s/session.jsonl", run_d2)
	testing.expect(t, os.write_entire_file_from_bytes(child_d2, transmute([]u8)mk(ts, "antigravity", "gemini-4-neon", 1500, 500, 0)) == nil)

	// Depth 3: <project>/<parent-stem>/batch-a/run-2/session.jsonl (1 turn, 3000 tok, openai)
	child_d3 := fmt.tprintf("%s/session.jsonl", run_d3)
	testing.expect(t, os.write_entire_file_from_bytes(child_d3, transmute([]u8)mk(ts, "openai", "gpt-6-astra", 2500, 500, 0.50)) == nil)

	// Depth 4: must be ignored
	deep_f := fmt.tprintf("%s/session.jsonl", too_deep)
	testing.expect(t, os.write_entire_file_from_bytes(deep_f, transmute([]u8)mk(ts, "antigravity", "gemini-4-neon", 99_000, 0, 0)) == nil)

	// subagent-artifacts: must be ignored
	art_f := fmt.tprintf("%s/artifact.jsonl", artifacts_dir)
	testing.expect(t, os.write_entire_file_from_bytes(art_f, transmute([]u8)mk(ts, "antigravity", "gemini-4-neon", 88_000, 0, 0)) == nil)

	// Outside file referenced via symlink (escape) and symlinked dir loop: both must be ignored
	outside_f := fmt.tprintf("%s/escaped.jsonl", outside)
	testing.expect(t, os.write_entire_file_from_bytes(outside_f, transmute([]u8)mk(ts, "anthropic", "claude-opus", 77_000, 0, 9.99)) == nil)
	sym_file := fmt.tprintf("%s/escape.jsonl", run_d2)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(outside_f, context.temp_allocator), strings.clone_to_cstring(sym_file, context.temp_allocator)) == .OK, "symlink file")
	sym_loop := fmt.tprintf("%s/parent-stem/loop", proj)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(proj, context.temp_allocator), strings.clone_to_cstring(sym_loop, context.temp_allocator)) == .OK, "symlink loop dir")

	res := usage_pi_scan_dir(dir, now, use_cache = false)
	defer usage_pi_result_free(res)

	testing.expect_value(t, len(res.entries), 2) // antigravity + openai (NOT anthropic from symlink!)
	if len(res.entries) >= 2 {
		ag := res.entries[0]
		testing.expect_value(t, ag.provider, "antigravity")
		testing.expect_value(t, ag.today.turns, i64(2)) // parent + depth-2 child
		testing.expect_value(t, usage_period_tokens(ag.today), i64(3000)) // 1000 + 2000 (depth 4 & artifacts excluded)

		oa := res.entries[1]
		testing.expect_value(t, oa.provider, "openai")
		testing.expect_value(t, oa.today.turns, i64(1)) // depth-3 child
		testing.expect_value(t, usage_period_tokens(oa.today), i64(3000))
	}
}

when TEST_HOOKS {
@(test)
usage_pi_nested_incremental_cache_and_cap :: proc(t: ^testing.T) {
	usage_pi_reset_for_test()
	defer usage_pi_reset_for_test()

	dir, err := os.make_directory_temp("", "dh-usage-pi-ncache-*", context.temp_allocator)
	testing.expect(t, err == nil, "temp dir")
	defer os.remove_all(dir)

	proj := fmt.tprintf("%s/--Users-test-proj--", dir)
	run1 := fmt.tprintf("%s/parent-1/run-1", proj)
	testing.expect(t, os.make_directory_all(run1) == nil, "run1 dir")

	now := usage_test_noon()
	line := fmt.tprintf(
		`{{"type":"message","message":{{"role":"assistant","provider":"antigravity","model":"gemini-4-neon","timestamp":%d,"usage":{{"input":500,"output":100,"cacheRead":0,"cacheWrite":0,"cost":{{"total":0}}}}}}}}` + "\n",
		(now - 60) * 1000,
	)
	top_f := fmt.tprintf("%s/parent-1.jsonl", proj)
	sub_f := fmt.tprintf("%s/session.jsonl", run1)
	testing.expect(t, os.write_entire_file_from_bytes(top_f, transmute([]u8)line) == nil)
	testing.expect(t, os.write_entire_file_from_bytes(sub_f, transmute([]u8)line) == nil)

	// Initial scan caches both top-level and nested transcript.
	r1 := usage_pi_scan_dir(dir, now, use_cache = true)
	testing.expect_value(t, len(r1.entries), 1)
	testing.expect_value(t, r1.entries[0].today.turns, i64(2))
	testing.expect_value(t, usage_pi_cache_len_for_test(), 2)
	usage_pi_result_free(r1)

	// Re-scan unchanged -> cache hit, still 2 turns and 2 cached files.
	r2 := usage_pi_scan_dir(dir, now, use_cache = true)
	testing.expect_value(t, r2.entries[0].today.turns, i64(2))
	testing.expect_value(t, usage_pi_cache_len_for_test(), 2)
	usage_pi_result_free(r2)

	// Grow nested transcript -> cache invalidates and updates turn count to 3.
	both := strings.concatenate({line, line}, context.temp_allocator)
	testing.expect(t, os.write_entire_file_from_bytes(sub_f, transmute([]u8)both) == nil)
	r3 := usage_pi_scan_dir(dir, now, use_cache = true)
	testing.expect_value(t, r3.entries[0].today.turns, i64(3))
	testing.expect_value(t, usage_pi_cache_len_for_test(), 2)
	usage_pi_result_free(r3)

	// Delete nested transcript -> evicted cleanly from pi_usage_cache.
	os.remove(sub_f)
	r4 := usage_pi_scan_dir(dir, now, use_cache = true)
	testing.expect_value(t, len(r4.entries), 1)
	testing.expect_value(t, r4.entries[0].today.turns, i64(1))
	testing.expect_value(t, usage_pi_cache_len_for_test(), 1)
	usage_pi_result_free(r4)

	// Bounded walk cap: cap total visited entries so huge subagent trees stay bounded
	// and never starve top-level transcripts.
	for i in 0 ..< 8 {
		rdir := fmt.tprintf("%s/parent-1/run-%02d", proj, i + 2)
		testing.expect(t, os.make_directory_all(rdir) == nil)
		rf := fmt.tprintf("%s/session.jsonl", rdir)
		testing.expect(t, os.write_entire_file_from_bytes(rf, transmute([]u8)line) == nil)
	}
	saved_cap := usage_pi_subagent_walk_max_entries
	usage_pi_subagent_walk_max_entries = 6 // strictly fewer entries than all 8 nested runs (2 entries per run)
	defer usage_pi_subagent_walk_max_entries = saved_cap

	r_cap := usage_pi_scan_dir(dir, now, use_cache = false)
	defer usage_pi_result_free(r_cap)
	testing.expect_value(t, len(r_cap.entries), 1)
	if len(r_cap.entries) == 1 {
		// Top-level transcript (1 turn) must be counted, and total turns must stay strictly below all 9 files.
		testing.expect(t, r_cap.entries[0].today.turns >= 1, "top-level transcript must not be starved")
		testing.expect(t, r_cap.entries[0].today.turns < 9, "walk cap must bound visited nested entries")
	}
}

@(test)
usage_pi_subagent_budget_and_newest_first :: proc(t: ^testing.T) {
	usage_pi_reset_for_test()
	defer usage_pi_reset_for_test()

	dir, err := os.make_directory_temp("", "dh-usage-pi-budget-*", context.temp_allocator)
	testing.expect(t, err == nil, "temp dir")
	defer os.remove_all(dir)

	proj := fmt.tprintf("%s/--Users-test-proj--", dir)
	testing.expect(t, os.make_directory_all(proj) == nil, "proj dir")

	now := usage_test_noon()
	mk := proc(ts_s: i64, prov, model: string) -> string {
		return fmt.tprintf(
			`{{"type":"message","message":{{"role":"assistant","provider":"%s","model":"%s","timestamp":%d,"usage":{{"input":500,"output":100,"cacheRead":0,"cacheWrite":0,"cost":{{"total":0.01}}}}}}}}` + "\n",
			prov, model, ts_s * 1000,
		)
	}
	set_mtime :: proc(p: string, sec: i64) {
		times := [2]posix.timespec{{tv_sec = posix.time_t(sec)}, {tv_sec = posix.time_t(sec)}}
		_ = posix.utimensat(posix.AT_FDCWD, strings.clone_to_cstring(p, context.temp_allocator), &times, {.SYMLINK_NOFOLLOW})
	}

	// Part A: 3 older subagent trees (openai, 10d ago) + 2 newest subagent trees (antigravity, today).
	// Under a tight walk cap, newest trees must be visited first so antigravity survives.
	old_ts := now - 10 * 86400
	new_ts := now - 60
	for i in 0 ..< 3 {
		pdir := fmt.tprintf("%s/2026-01-0%d_old", proj, i + 1)
		rdir := fmt.tprintf("%s/run-1", pdir)
		testing.expect(t, os.make_directory_all(rdir) == nil)
		rf := fmt.tprintf("%s/session.jsonl", rdir)
		testing.expect(t, os.write_entire_file_from_bytes(rf, transmute([]u8)mk(old_ts, "openai", "gpt-6-astra")) == nil)
		set_mtime(rf, old_ts)
		set_mtime(rdir, old_ts)
		set_mtime(pdir, old_ts)
	}
	for i in 0 ..< 2 {
		pdir := fmt.tprintf("%s/2026-12-0%d_new", proj, i + 6)
		rdir := fmt.tprintf("%s/run-1", pdir)
		testing.expect(t, os.make_directory_all(rdir) == nil)
		rf := fmt.tprintf("%s/session.jsonl", rdir)
		testing.expect(t, os.write_entire_file_from_bytes(rf, transmute([]u8)mk(new_ts, "antigravity", "gemini-4-neon")) == nil)
		set_mtime(rf, new_ts)
		set_mtime(rdir, new_ts)
		set_mtime(pdir, new_ts)
	}

	// Also add an aged-out (>32d) nested run dir inside a recent parent-stem to confirm folder-mtime skip.
	aged_ts := now - 40 * 86400
	aged_rdir := fmt.tprintf("%s/2026-12-07_new/run-0-aged", proj)
	testing.expect(t, os.make_directory_all(aged_rdir) == nil)
	aged_rf := fmt.tprintf("%s/session.jsonl", aged_rdir)
	testing.expect(t, os.write_entire_file_from_bytes(aged_rf, transmute([]u8)mk(new_ts, "anthropic", "claude-opus")) == nil)
	set_mtime(aged_rf, aged_ts)
	set_mtime(aged_rdir, aged_ts)
	set_mtime(fmt.tprintf("%s/2026-12-07_new", proj), new_ts)

	saved_top := usage_pi_walk_max_entries
	saved_sub := usage_pi_subagent_walk_max_entries
	defer usage_pi_walk_max_entries = saved_top
	defer usage_pi_subagent_walk_max_entries = saved_sub

	// Subagent budget of 5 entries allows scanning both newest parent trees (2026-12-07_new has 2 entries
	// at depth 1 + 1 at depth 2 = 3; 2026-12-06_new has 1 + 1 = 2; aged run-0-aged is skipped without
	// descending!) while cutting off the 3 older trees.
	usage_pi_subagent_walk_max_entries = 5

	r := usage_pi_scan_dir(dir, now, use_cache = false)
	defer usage_pi_result_free(r)
	found_ag := false
	found_oa := false
	found_aged_anth := false
	for e in r.entries {
		if e.provider == "antigravity" && e.today.turns == 2 do found_ag = true
		if e.provider == "openai" do found_oa = true
		if e.provider == "anthropic" do found_aged_anth = true
	}
	testing.expect(t, found_ag, "newest subagent runs (antigravity, 2 turns) must survive under tight subagent cap")
	testing.expect(t, !found_oa, "older subagent trees must be the ones truncated when subagent cap is reached")
	testing.expect(t, !found_aged_anth, "aged-out (>32d) nested run dir must be skipped before descending")

	// Part B: Top-level budget completely exhausted must NOT starve subagent walk.
	dir2, err2 := os.make_directory_temp("", "dh-usage-pi-indep-*", context.temp_allocator)
	testing.expect(t, err2 == nil)
	defer os.remove_all(dir2)
	proj2 := fmt.tprintf("%s/--Users-test-proj2--", dir2)
	sub2 := fmt.tprintf("%s/parent-top/run-1", proj2)
	testing.expect(t, os.make_directory_all(sub2) == nil)
	for i in 0 ..< 6 {
		tf := fmt.tprintf("%s/top-%d.jsonl", proj2, i)
		testing.expect(t, os.write_entire_file_from_bytes(tf, transmute([]u8)mk(new_ts, "antigravity", "gemini-4-neon")) == nil)
	}
	sf2 := fmt.tprintf("%s/session.jsonl", sub2)
	testing.expect(t, os.write_entire_file_from_bytes(sf2, transmute([]u8)mk(new_ts, "openai", "gpt-6-astra")) == nil)

	usage_pi_walk_max_entries = 8 // 1 proj2 + 6 top files + 1 parent-top = 8 (100% of top-level budget used)
	usage_pi_subagent_walk_max_entries = 10
	r2 := usage_pi_scan_dir(dir2, now, use_cache = false)
	defer usage_pi_result_free(r2)
	found_sub_oa := false
	for e in r2.entries {
		if e.provider == "openai" && e.today.turns == 1 do found_sub_oa = true
	}
	testing.expect(t, found_sub_oa, "exhausting top-level walk budget must not starve separate subagent walk budget")
}
} // when TEST_HOOKS
