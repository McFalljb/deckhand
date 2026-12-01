package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"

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

	now := usage_now()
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

	now := usage_now()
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
