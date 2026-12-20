package core

// Local token and cost usage from pi session transcripts (docs/GUIDE.md "Usage"; usage.odin):
// aggregates assistant turn usage from `<pi_agent_dir>/sessions/*/*.jsonl` and nested
// `pi-subagents` transcripts (up to depth 3 below `<sessions>/<project>/`) across every provider
// used in pi — Antigravity (`antigravity`, `antigravity-<name>`) and every other pi provider
// (`anthropic`, `claude-bridge`, `openai`, `openai-codex`, `google`, `openrouter`, `opencode-go`,
// …). Reads only regular non-symlink `.jsonl` session transcripts modified within the last 30 days,
// with an incremental `(mtime, size)` cache per file so repeated scans take milliseconds. Never
// reads any credential file, never makes network requests, and never spawns a child process.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:mem"
import "core:mem/virtual"
import "core:slice"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:thread"
import "core:time"
import jg "../jsonguard"

USAGE_MODELS_MAX :: 8
USAGE_SUBAGENT_ROLES_MAX :: 16
USAGE_PI_POLL_EVERY :: 30 // s between incremental transcript scans while visible
USAGE_PI_WINDOW_SECS :: 30 * 24 * 3600 // 30 days
USAGE_PI_FILE_MAX :: 64 * 1024 * 1024 // skip abnormally huge files
USAGE_PI_SUBDIR_MAX_DEPTH :: 3 // max nested directory levels below <sessions>/<project>/
USAGE_PI_DIR_MAX_ENTRIES :: 32768 // per-directory cap for top-level <sessions>/<project>/
USAGE_PI_WALK_MAX_ENTRIES :: 80000 // top-level walked entry cap (mirrors MEMORY_WALK_MAX_ENTRIES)
USAGE_PI_SUBAGENT_WALK_MAX_ENTRIES :: 40000 // separate subagent walk cap (mirrors MEMORY_SUBAGENT_WALK_MAX_ENTRIES)
USAGE_PI_DIR_CUTOFF_GRACE_SECS :: 2 * 24 * 3600 // 2-day grace margin on folder mtime (mirrors memory_index.odin)

// Overridable in unit tests so bounded directory walking can be exercised deterministically.
usage_pi_dir_max_entries := USAGE_PI_DIR_MAX_ENTRIES
usage_pi_walk_max_entries := USAGE_PI_WALK_MAX_ENTRIES
usage_pi_subagent_walk_max_entries := USAGE_PI_SUBAGENT_WALK_MAX_ENTRIES

// Local token & cost totals for one time window (today / 7d / 30d).
Usage_Period :: struct {
	turns:       i64,
	input:       i64,
	output:      i64,
	cache_read:  i64,
	cache_write: i64,
	cost:        f64, // USD (0 for subscriptions or unpriced providers)
}

// Per-model breakdown inside a provider's local usage row.
Usage_Model_Totals :: struct {
	model: string,
	today: Usage_Period,
	week:  Usage_Period,
	month: Usage_Period,
}

// Per-role subagent token/cost/duration totals across 30d / 7d / today.
Usage_Subagent_Role :: struct {
	role:            string,
	runs:            i64,
	today_runs:      i64,
	week_runs:       i64,
	today:           Usage_Period,
	week:            Usage_Period,
	month:           Usage_Period,
	avg_duration_ms: i64,
}

// Parent vs subagents spend split and per-role subagent totals (pi & Antigravity local scan).
Usage_Subagent_Summary :: struct {
	parent_today:   Usage_Period,
	parent_week:    Usage_Period,
	parent_month:   Usage_Period,
	subagent_today: Usage_Period,
	subagent_week:  Usage_Period,
	subagent_month: Usage_Period,
	subagent_runs:  i64,
	roles:          []Usage_Subagent_Role,
}

// Worker result handed back via Usage_Pi_Done (heap-allocated).
Usage_Pi_Result :: struct {
	entries:          [dynamic]Usage_Account,
	subagent_summary: Usage_Subagent_Summary,
}

// Internal command: the pi transcript scan finished.
Usage_Pi_Done :: struct {
	result: ^Usage_Pi_Result `cmd:"-,borrow"`,
}

usage_period_tokens :: proc(p: Usage_Period) -> i64 {
	return p.input + p.output + p.cache_read + p.cache_write
}

usage_period_add :: proc(dst: ^Usage_Period, src: Usage_Period) {
	dst.turns += src.turns
	dst.input += src.input
	dst.output += src.output
	dst.cache_read += src.cache_read
	dst.cache_write += src.cache_write
	dst.cost += src.cost
}

// Human-friendly token count: "842", "4.2k", "420k", "1.4M", "142M", "1.2B". Temp.
usage_tokens_text :: proc(n: i64) -> string {
	v := max(n, 0)
	switch {
	case v < 1_000:
		return fmt.tprintf("%d", v)
	case v < 10_000:
		return fmt.tprintf("%.1fk", f64(v) / 1e3)
	case v < 1_000_000:
		return fmt.tprintf("%.0fk", f64(v) / 1e3)
	case v < 10_000_000:
		return fmt.tprintf("%.1fM", f64(v) / 1e6)
	case v < 1_000_000_000:
		return fmt.tprintf("%.0fM", f64(v) / 1e6)
	}
	return fmt.tprintf("%.1fB", f64(v) / 1e9)
}

// Human-friendly USD cost: "", "<$0.01", "$6.71", "$142". Temp.
usage_cost_text :: proc(c: f64) -> string {
	if c <= 0 do return ""
	if c < 0.01 do return "<$0.01"
	if c < 100 do return fmt.tprintf("$%.2f", c)
	return fmt.tprintf("$%.0f", c)
}

// Whether a pi provider id belongs to Antigravity (.Antigravity) or another pi provider (.Pi).
usage_provider_source :: proc(provider: string) -> Usage_Source {
	if provider == "antigravity" || strings.has_prefix(provider, "antigravity-") do return .Antigravity
	return .Pi
}

// Display label for a pi provider id. Temp.
usage_provider_label :: proc(provider: string) -> string {
	if provider == "antigravity" do return "Antigravity"
	if strings.has_prefix(provider, "antigravity-") {
		acct := provider[len("antigravity-"):]
		return acct != "" ? fmt.tprintf("Antigravity · %s", acct) : "Antigravity"
	}
	switch provider {
	case "anthropic":         return "Anthropic (pi)"
	case "claude-bridge":     return "Claude (pi)"
	case "openai":            return "OpenAI (pi)"
	case "openai-codex":      return "Codex (pi)"
	case "google":            return "Google (pi)"
	case "google-gemini-cli": return "Gemini CLI (pi)"
	case "openrouter":        return "OpenRouter (pi)"
	case "opencode-go":       return "OpenCode (pi)"
	case "xai":               return "xAI (pi)"
	case "mistral":           return "Mistral (pi)"
	case "groq":              return "Groq (pi)"
	case "deepseek":          return "DeepSeek (pi)"
	case "amazon-bedrock":    return "Bedrock (pi)"
	case "google-vertex":     return "Vertex (pi)"
	}
	pretty, _ := strings.replace_all(provider, "-", " ", context.temp_allocator)
	return fmt.tprintf("%s (pi)", usage_plan_name(pretty))
}

// Local midnight (Unix seconds) for `now`, falling back to now - 24h across DST edge cases.
usage_local_day_start :: proc(now: i64) -> i64 {
	c, _ := unix_to_local(now)
	if t, ok := local_to_unix({c.year, c.month, c.day, 0, 0}); ok do return t
	return now - 24 * 3600
}

// ---- incremental transcript cache (owned by the worker under mu) ----

@(private = "package")
Pi_Usage_Turn :: struct {
	ts:          i64,
	provider:    string, // heap
	model:       string, // heap
	is_subagent: bool,
	agent_role:  string, // heap
	input:       i64,
	output:      i64,
	cache_read:  i64,
	cache_write: i64,
	cost:        f64,
}

@(private = "file")
Pi_File_Entry :: struct {
	mtime:       i64,
	size:        i64,
	is_subagent: bool,
	agent_role:  string, // heap
	duration_ms: i64,
	turns:       [dynamic]Pi_Usage_Turn,
}

@(private = "file")
pi_usage_cache: struct {
	mu:    sync.Mutex,
	files: map[string]Pi_File_Entry,
}

@(private = "file")
pi_file_entry_free :: proc(e: ^Pi_File_Entry) {
	heap := runtime.heap_allocator()
	delete(e.agent_role, heap)
	e.agent_role = ""
	for t in e.turns {
		delete(t.provider, heap)
		delete(t.model, heap)
		delete(t.agent_role, heap)
	}
	delete(e.turns)
}

@(private = "file")
pi_cache_clear :: proc() {
	sync.mutex_lock(&pi_usage_cache.mu)
	defer sync.mutex_unlock(&pi_usage_cache.mu)
	heap := runtime.heap_allocator()
	for k, &v in pi_usage_cache.files {
		pi_file_entry_free(&v)
		delete(k, heap)
	}
	delete(pi_usage_cache.files)
	pi_usage_cache.files = {}
}

usage_account_owned_free :: proc(a: ^Usage_Account) {
	heap := runtime.heap_allocator()
	delete(a.key, heap)
	delete(a.home, heap)
	delete(a.label, heap)
	delete(a.plan, heap)
	delete(a.credits, heap)
	delete(a.error, heap)
	delete(a.account_hash, heap)
	delete(a.no_limits_why, heap)
	delete(a.live_note, heap)
	delete(a.provider, heap)
	for h in a.also do delete(h, heap)
	delete(a.also, heap)
	for w in a.windows do delete(w.name, heap)
	delete(a.windows, heap)
	for m in a.models do delete(m.model, heap)
	delete(a.models, heap)
}

usage_subagent_summary_free :: proc(s: ^Usage_Subagent_Summary) {
	heap := runtime.heap_allocator()
	for r in s.roles do delete(r.role, heap)
	delete(s.roles, heap)
	s^ = {}
}

usage_pi_result_free :: proc(r: ^Usage_Pi_Result) {
	if r == nil do return
	for &e in r.entries do usage_account_owned_free(&e)
	delete(r.entries)
	usage_subagent_summary_free(&r.subagent_summary)
	free(r, runtime.heap_allocator())
}

// Parses one pi session `.jsonl` file for assistant turns with non-zero usage, and pi's
// compaction and branch summaries' (their model calls: attributed to the session's model then,
// the last assistant reply's or model_change before them),
// plus optional subagent role (`<active_agent name="..."/>` / header metadata / path fallback)
// and wall-clock span in a single pass with zero extra file reads.
@(private = "package")
pi_parse_file :: proc(path: string, fallback_ts: i64, is_subagent: bool, out: ^[dynamic]Pi_Usage_Turn) -> (agent_role: string, duration_ms: i64) {
	heap := runtime.heap_allocator()
	orig_len := len(out^)
	Ctx :: struct {
		heap:        runtime.Allocator,
		fallback_ts: i64,
		is_subagent: bool,
		out:         ^[dynamic]Pi_Usage_Turn,
		first_ts_ms: i64,
		last_ts_ms:  i64,
		last_prov:   string,
		last_model:  string,
		found_role:  string,
	}
	ctx := Ctx{
		heap        = heap,
		fallback_ts = fallback_ts,
		is_subagent = is_subagent,
		out         = out,
	}
	defer {
		delete(ctx.last_prov, heap)
		delete(ctx.last_model, heap)
		if ctx.found_role != "" do delete(ctx.found_role, heap)
	}

	on_line :: proc(ud: rawptr, line: string, _: i64, _: bool, _: i64, line_alloc: runtime.Allocator) -> bool {
		c := (^Ctx)(ud)
		if len(line) < 20 do return true

		// Only parse lines that can legitimately carry role metadata (session, custom, or system/developer/user message)
		// or assistant usage — never scan raw JSONL lines (which would match toolResult stdout or assistant prose).
		need_role_parse := c.is_subagent && c.found_role == "" && (
			strings.contains(line, `"session"`) ||
			strings.contains(line, `"custom"`) ||
			strings.contains(line, `"system"`) ||
			strings.contains(line, `"developer"`) ||
			strings.contains(line, `"user"`)
		)
		has_usage := strings.contains(line, `"usage"`) && (strings.contains(line, `"assistant"`) || strings.contains(line, `"compaction"`) || strings.contains(line, `"branch_summary"`))
		if !has_usage && !need_role_parse && !strings.contains(line, `"model_change"`) do return true

		val, jerr := jg.parse(transmute([]u8)line, .JSON, allocator = line_alloc, max_depth = jg.MAX_DEPTH_TRANSCRIPT, fix_utf8 = true)
		if jerr != nil do return true
		obj, ok := val.(json.Object)
		if !ok do return true

		note_model :: proc(prov, model: ^string, p, m: string, heap: runtime.Allocator) {
			if p == "" || p == prov^ && m == model^ do return
			delete(prov^, heap)
			delete(model^, heap)
			prov^ = strings.clone(p, heap)
			model^ = strings.clone(m, heap)
		}
		record_ts_ms :: proc(first_ts, last_ts: ^i64, raw_ms: i64) {
			if raw_ms <= 0 do return
			ms := raw_ms > 1_000_000_000_000 ? raw_ms : raw_ms * 1000
			if ms <= 0 do return
			if first_ts^ == 0 || ms < first_ts^ do first_ts^ = ms
			if ms > last_ts^ do last_ts^ = ms
		}

		ev := pi_transcript_decode_line(obj, line_alloc, allow_alt_usage_keys = false, decode_tools = false)
		if ev.kind != .Session && ev.timestamp != "" {
			if ms := tool_calls_parse_iso_ms(ev.timestamp); ms > 0 {
				record_ts_ms(&c.first_ts_ms, &c.last_ts_ms, ms)
			}
		}

		#partial switch ev.kind {
		case .Session:
			if c.is_subagent && c.found_role == "" {
				c.found_role = subagent_extract_role_from_obj(obj, c.heap)
			}
		case .Custom:
			if c.is_subagent && c.found_role == "" && ev.custom_data != nil {
				c.found_role = subagent_extract_role_from_obj(ev.custom_data, c.heap)
			}
		case .Model_Change:
			p := strings.to_lower(strings.trim_space(ev.provider), line_alloc)
			note_model(&c.last_prov, &c.last_model, cut_utf8(p, USAGE_TEXT_MAX), cut_utf8(strings.trim_space(ev.model_id), USAGE_TEXT_MAX), c.heap)
		case .Compaction, .Branch_Summary:
			if !ev.usage.present || c.last_prov == "" do return true
			u := ev.usage
			if u.input == 0 && u.output == 0 && u.cache_read == 0 && u.cache_write == 0 && u.cost_total <= 0 do return true
			ts_ms := ev.timestamp != "" ? tool_calls_parse_iso_ms(ev.timestamp) : 0
			append(c.out, Pi_Usage_Turn{
				ts          = ts_ms > 0 ? ts_ms / 1000 : c.fallback_ts,
				provider    = strings.clone(c.last_prov, c.heap),
				model       = strings.clone(c.last_model, c.heap),
				is_subagent = c.is_subagent,
				input       = u.input,
				output      = u.output,
				cache_read  = u.cache_read,
				cache_write = u.cache_write,
				cost        = u.cost_total,
			})
		case .Message:
			if c.is_subagent && c.found_role == "" && (ev.role == "system" || ev.role == "developer" || ev.role == "user") {
				c.found_role = pi_content_extract_active_agent(ev.msg_obj["content"], c.heap)
			}
			if ev.role != "assistant" || !ev.usage.present do return true
			prov := strings.to_lower(strings.trim_space(ev.msg_provider), line_alloc)
			if prov == "" do return true
			prov = cut_utf8(prov, USAGE_TEXT_MAX)
			model := cut_utf8(strings.trim_space(ev.msg_model), USAGE_TEXT_MAX)
			note_model(&c.last_prov, &c.last_model, prov, model, c.heap)

			u := ev.usage
			if u.input == 0 && u.output == 0 && u.cache_read == 0 && u.cache_write == 0 && u.cost_total <= 0 do return true
			ts_ms := max(ev.msg_timestamp, 0)
			if ts_ms > 0 do record_ts_ms(&c.first_ts_ms, &c.last_ts_ms, ts_ms)
			ts := ts_ms > 1_000_000_000_000 ? ts_ms / 1000 : (ts_ms > 0 ? ts_ms : c.fallback_ts)
			append(c.out, Pi_Usage_Turn{
				ts          = ts,
				provider    = strings.clone(prov, c.heap),
				model       = strings.clone(model, c.heap),
				is_subagent = c.is_subagent,
				input       = u.input,
				output      = u.output,
				cache_read  = u.cache_read,
				cache_write = u.cache_write,
				cost        = u.cost_total,
			})
		}
		return true
	}

	stamp, sres := transcript_stream_path(
		path,
		{nofollow = true, reject_over_size = USAGE_PI_FILE_MAX},
		{
			max_read_bytes = USAGE_PI_FILE_MAX,
			max_line_bytes = USAGE_PI_FILE_MAX,
			per_line_arena = true,
			on_line        = on_line,
			ud             = &ctx,
		},
	)
	if sres.err != .None || sres.cap_reached || stamp.size == 0 {
		for &t in out^[orig_len:] {
			delete(t.provider, heap)
			delete(t.model, heap)
			delete(t.agent_role, heap)
		}
		resize(out, orig_len)
		return "", 0
	}

	if is_subagent {
		if ctx.found_role == "" {
			ctx.found_role = subagent_extract_role_from_path(path, heap)
		}
		if ctx.found_role == "" {
			ctx.found_role = strings.clone("subagent", heap)
		}
		agent_role = strings.clone(ctx.found_role, heap)
		for &t in out^[orig_len:] {
			t.is_subagent = true
			t.agent_role = strings.clone(ctx.found_role, heap)
		}
	}
	if ctx.first_ts_ms > 0 && ctx.last_ts_ms >= ctx.first_ts_ms {
		duration_ms = ctx.last_ts_ms - ctx.first_ts_ms
	}
	return agent_role, duration_ms
}

@(private = "file")
usage_pi_lstat :: proc(path: string) -> (sb: posix.stat_t, ok: bool) {
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	if posix.lstat(cpath, &sb) != .OK do return {}, false
	return sb, true
}

@(private = "file")
usage_pi_read_dir_names_bounded :: proc(dir: string, max_entries: int, visited: ^int, max_total: int, alloc := context.temp_allocator) -> []string {
	if max_entries <= 0 || max_total <= 0 || visited^ >= max_total do return nil
	d := posix.opendir(strings.clone_to_cstring(dir, context.temp_allocator))
	if d == nil do return nil
	defer posix.closedir(d)
	out := make([dynamic]string, alloc)
	dir_count := 0
	for {
		e := posix.readdir(d)
		if e == nil do break
		name := string(cstring(raw_data(e.d_name[:])))
		if len(name) == 0 || name[0] == '.' do continue
		if dir_count >= max_entries || visited^ >= max_total do break
		dir_count += 1
		visited^ += 1
		append(&out, strings.clone(name, alloc))
	}
	slice.sort_by(out[:], proc(a, b: string) -> bool {
		return a > b
	})
	return out[:]
}

// Scans `<root>/*/*.jsonl` and nested subagent subdirectories up to depth 3 below `<root>/<project>/`
// (skipping symlinks, under a bounded entry cap, updating the incremental cache when `use_cache` is
// true) and builds heap-owned `Usage_Account` rows (Antigravity first, then other pi providers by 7d
// activity).
usage_pi_scan_dir :: proc(root: string, now: i64, use_cache := true) -> ^Usage_Pi_Result {
	heap := runtime.heap_allocator()
	res := new(Usage_Pi_Result, heap)
	res.entries = make([dynamic]Usage_Account, heap)
	if root == "" do return res

	cutoff := now - USAGE_PI_WINDOW_SECS
	week_start := now - 7 * 24 * 3600
	today_start := usage_local_day_start(now)

	scan_arena: virtual.Arena
	_ = virtual.arena_init_growing(&scan_arena)
	defer virtual.arena_destroy(&scan_arena)
	sa := virtual.arena_allocator(&scan_arena)

	Model_Agg :: struct {
		today, week, month: Usage_Period,
	}
	Prov_Agg :: struct {
		today, week, month: Usage_Period,
		latest_ts:          i64,
		models:             map[string]Model_Agg,
	}
	Role_Agg :: struct {
		runs, today_runs, week_runs: i64,
		dur_sum_ms, dur_count:       i64,
		today, week, month:          Usage_Period,
	}
	Sub_Agg :: struct {
		parent_today, parent_week, parent_month:       Usage_Period,
		subagent_today, subagent_week, subagent_month: Usage_Period,
		subagent_runs:                                 i64,
		roles:                                         map[string]Role_Agg,
	}
	provs := make(map[string]Prov_Agg, allocator = sa)
	sub_agg := Sub_Agg{roles = make(map[string]Role_Agg, allocator = sa)}

	add_turns :: proc(
		provs: ^map[string]Prov_Agg,
		sub_agg: ^Sub_Agg,
		turns: []Pi_Usage_Turn,
		is_subagent: bool,
		file_role: string,
		file_dur_ms: i64,
		cutoff, week_start, today_start: i64,
		sa: mem.Allocator,
	) {
		in_month := false
		in_week := false
		in_today := false
		eff_role := is_subagent ? (file_role != "" ? file_role : "subagent") : ""
		for t in turns {
			if t.ts < cutoff do continue
			in_month = true
			if t.ts >= week_start do in_week = true
			if t.ts >= today_start do in_today = true
			p := Usage_Period{turns = 1, input = t.input, output = t.output, cache_read = t.cache_read, cache_write = t.cache_write, cost = t.cost}
			if !(t.provider in provs) {
				provs[strings.clone(t.provider, sa)] = Prov_Agg{models = make(map[string]Model_Agg, allocator = sa)}
			}
			pa := &provs[t.provider]
			if t.ts > pa.latest_ts do pa.latest_ts = t.ts
			usage_period_add(&pa.month, p)
			if t.ts >= week_start do usage_period_add(&pa.week, p)
			if t.ts >= today_start do usage_period_add(&pa.today, p)
			if t.model != "" {
				if !(t.model in pa.models) {
					pa.models[strings.clone(t.model, sa)] = {}
				}
				ma := &pa.models[t.model]
				usage_period_add(&ma.month, p)
				if t.ts >= week_start do usage_period_add(&ma.week, p)
				if t.ts >= today_start do usage_period_add(&ma.today, p)
			}
			if is_subagent || t.is_subagent {
				usage_period_add(&sub_agg.subagent_month, p)
				if t.ts >= week_start do usage_period_add(&sub_agg.subagent_week, p)
				if t.ts >= today_start do usage_period_add(&sub_agg.subagent_today, p)
				rk := t.agent_role != "" ? t.agent_role : eff_role
				if rk == "" do rk = "subagent"
				if !(rk in sub_agg.roles) {
					sub_agg.roles[strings.clone(rk, sa)] = {}
				}
				ra := &sub_agg.roles[rk]
				usage_period_add(&ra.month, p)
				if t.ts >= week_start do usage_period_add(&ra.week, p)
				if t.ts >= today_start do usage_period_add(&ra.today, p)
			} else {
				usage_period_add(&sub_agg.parent_month, p)
				if t.ts >= week_start do usage_period_add(&sub_agg.parent_week, p)
				if t.ts >= today_start do usage_period_add(&sub_agg.parent_today, p)
			}
		}
		if is_subagent && in_month {
			sub_agg.subagent_runs += 1
			if !(eff_role in sub_agg.roles) {
				sub_agg.roles[strings.clone(eff_role, sa)] = {}
			}
			ra := &sub_agg.roles[eff_role]
			ra.runs += 1
			if in_week do ra.week_runs += 1
			if in_today do ra.today_runs += 1
			if file_dur_ms > 0 {
				ra.dur_sum_ms += file_dur_ms
				ra.dur_count += 1
			}
		}
	}

	if use_cache do sync.mutex_lock(&pi_usage_cache.mu)
	defer if use_cache do sync.mutex_unlock(&pi_usage_cache.mu)

	seen := make(map[string]bool, allocator = sa)
	Scan_Ctx :: struct {
		provs:       ^map[string]Prov_Agg,
		sub_agg:     ^Sub_Agg,
		seen:        ^map[string]bool,
		cutoff:      i64,
		week_start:  i64,
		today_start: i64,
		use_cache:   bool,
		sa:          mem.Allocator,
		heap:        mem.Allocator,
	}
	scan_ctx := Scan_Ctx{
		provs       = &provs,
		sub_agg     = &sub_agg,
		seen        = &seen,
		cutoff      = cutoff,
		week_start  = week_start,
		today_start = today_start,
		use_cache   = use_cache,
		sa          = sa,
		heap        = heap,
	}

	process_file :: proc(ctx: ^Scan_Ctx, full: string, mtime, size: i64, is_subagent: bool) {
		if size <= 0 || size > USAGE_PI_FILE_MAX do return
		if mtime < ctx.cutoff do return
		if ctx.use_cache {
			ctx.seen^[strings.clone(full, ctx.sa)] = true
			if entry, ok := &pi_usage_cache.files[full]; ok && entry.mtime == mtime && entry.size == size && entry.is_subagent == is_subagent {
				add_turns(ctx.provs, ctx.sub_agg, entry.turns[:], entry.is_subagent, entry.agent_role, entry.duration_ms, ctx.cutoff, ctx.week_start, ctx.today_start, ctx.sa)
				return
			}
			if old, had := &pi_usage_cache.files[full]; had {
				pi_file_entry_free(old)
				old.mtime, old.size, old.is_subagent = mtime, size, is_subagent
				old.turns = make([dynamic]Pi_Usage_Turn, ctx.heap)
				old.agent_role, old.duration_ms = pi_parse_file(full, mtime, is_subagent, &old.turns)
				add_turns(ctx.provs, ctx.sub_agg, old.turns[:], old.is_subagent, old.agent_role, old.duration_ms, ctx.cutoff, ctx.week_start, ctx.today_start, ctx.sa)
			} else {
				ne := Pi_File_Entry{mtime = mtime, size = size, is_subagent = is_subagent, turns = make([dynamic]Pi_Usage_Turn, ctx.heap)}
				ne.agent_role, ne.duration_ms = pi_parse_file(full, mtime, is_subagent, &ne.turns)
				pi_usage_cache.files[strings.clone(full, ctx.heap)] = ne
				add_turns(ctx.provs, ctx.sub_agg, ne.turns[:], ne.is_subagent, ne.agent_role, ne.duration_ms, ctx.cutoff, ctx.week_start, ctx.today_start, ctx.sa)
			}
		} else {
			turns := make([dynamic]Pi_Usage_Turn, ctx.heap)
			role, dur_ms := pi_parse_file(full, mtime, is_subagent, &turns)
			add_turns(ctx.provs, ctx.sub_agg, turns[:], is_subagent, role, dur_ms, ctx.cutoff, ctx.week_start, ctx.today_start, ctx.sa)
			delete(role, ctx.heap)
			for t in turns {
				delete(t.provider, ctx.heap)
				delete(t.model, ctx.heap)
				delete(t.agent_role, ctx.heap)
			}
			delete(turns)
		}
	}

	Sub_Dir_Entry :: struct {
		path:  string,
		name:  string,
		mtime: i64,
	}

	sort_subdirs_newest_first :: proc(dirs: []Sub_Dir_Entry) {
		slice.sort_by(dirs, proc(a, b: Sub_Dir_Entry) -> bool {
			if a.mtime != b.mtime do return a.mtime > b.mtime
			return a.name > b.name
		})
	}

	walk_subdirs :: proc(ctx: ^Scan_Ctx, dir, root_real: string, depth: int, visited: ^int, max_total: int, dir_cutoff: i64) {
		if depth > USAGE_PI_SUBDIR_MAX_DEPTH || visited^ >= max_total do return
		runtime.DEFAULT_TEMP_ALLOCATOR_TEMP_GUARD()
		names := usage_pi_read_dir_names_bounded(dir, max_total, visited, max_total, context.temp_allocator)
		child_dirs := make([dynamic]Sub_Dir_Entry, context.temp_allocator)
		for name in names {
			full := fmt.tprintf("%s/%s", dir, name)
			sb, ok := usage_pi_lstat(full)
			if !ok || posix.S_ISLNK(sb.st_mode) do continue
			if posix.S_ISDIR(sb.st_mode) {
				if name == "subagent-artifacts" || depth >= USAGE_PI_SUBDIR_MAX_DEPTH do continue
				dir_mtime := i64(sb.st_mtim.tv_sec)
				if dir_mtime < dir_cutoff do continue
				append(&child_dirs, Sub_Dir_Entry{path = full, name = name, mtime = dir_mtime})
				continue
			}
			if !posix.S_ISREG(sb.st_mode) || !strings.has_suffix(name, ".jsonl") do continue
			size := i64(sb.st_size)
			mtime := i64(sb.st_mtim.tv_sec)
			if size <= 0 || size > USAGE_PI_FILE_MAX || mtime < ctx.cutoff do continue
			real := fs_real(full)
			if real == "" || !within(real, root_real) do continue
			process_file(ctx, real, mtime, size, is_subagent = true)
		}
		sort_subdirs_newest_first(child_dirs[:])
		for cd in child_dirs {
			if visited^ >= max_total do break
			real := fs_real(cd.path)
			if real == "" || !within(real, root_real) do continue
			walk_subdirs(ctx, real, root_real, depth + 1, visited, max_total, dir_cutoff)
		}
	}

	top_max_entries := usage_pi_dir_max_entries
	top_max_total := usage_pi_walk_max_entries
	sub_max_total := usage_pi_subagent_walk_max_entries
	dir_cutoff := cutoff - USAGE_PI_DIR_CUTOFF_GRACE_SECS
	top_visited := 0
	sub_roots := make([dynamic]Sub_Dir_Entry, sa)
	if root_real := fs_real(root); root_real != "" {
		root_real = strings.trim_right(root_real, "/")
		proj_names := usage_pi_read_dir_names_bounded(root_real, top_max_entries, &top_visited, top_max_total, sa)
		for pname in proj_names {
			if top_visited >= top_max_total do break
			runtime.DEFAULT_TEMP_ALLOCATOR_TEMP_GUARD()
			pdir := fmt.tprintf("%s/%s", root_real, pname)
			psb, pok := usage_pi_lstat(pdir)
			if !pok || posix.S_ISLNK(psb.st_mode) || !posix.S_ISDIR(psb.st_mode) do continue
			pdir_real := fs_real(pdir)
			if pdir_real == "" || !within(pdir_real, root_real) do continue
			entries := usage_pi_read_dir_names_bounded(pdir_real, top_max_entries, &top_visited, top_max_total, context.temp_allocator)
			for name in entries {
				full := fmt.tprintf("%s/%s", pdir_real, name)
				sb, ok := usage_pi_lstat(full)
				if !ok || posix.S_ISLNK(sb.st_mode) do continue
				if posix.S_ISDIR(sb.st_mode) {
					if name == "subagent-artifacts" do continue
					append(&sub_roots, Sub_Dir_Entry{
						path  = strings.clone(full, sa),
						name  = strings.clone(name, sa),
						mtime = i64(sb.st_mtim.tv_sec),
					})
					continue
				}
				if !posix.S_ISREG(sb.st_mode) || !strings.has_suffix(name, ".jsonl") do continue
				size := i64(sb.st_size)
				mtime := i64(sb.st_mtim.tv_sec)
				if size <= 0 || size > USAGE_PI_FILE_MAX || mtime < cutoff do continue
				real := fs_real(full)
				if real == "" || !within(real, root_real) do continue
				process_file(&scan_ctx, real, mtime, size, is_subagent = false)
			}
		}
		// Walk nested subagent subdirectories (depth 1..3 below <sessions>/<project>/) newest-first
		// under a separate entry budget so neither top-level sessions nor old runs can starve
		// recent subagent usage.
		sort_subdirs_newest_first(sub_roots[:])
		sub_visited := 0
		for sr in sub_roots {
			if sub_visited >= sub_max_total do break
			sub_real := fs_real(sr.path)
			if sub_real == "" || !within(sub_real, root_real) do continue
			walk_subdirs(&scan_ctx, sub_real, root_real, 1, &sub_visited, sub_max_total, dir_cutoff)
		}
	}

	// Evict deleted or aged-out files from the cache.
	if use_cache {
		drop_keys := make([dynamic]string, context.temp_allocator)
		for k in pi_usage_cache.files do if !seen[k] do append(&drop_keys, k)
		for k in drop_keys {
			if e, ok := &pi_usage_cache.files[k]; ok do pi_file_entry_free(e)
			delete_key(&pi_usage_cache.files, k)
			delete(k, heap)
		}
	}

	// Materialize sorted Usage_Account rows (Antigravity first, then other pi providers).
	keys := make([dynamic]string, 0, len(provs), context.temp_allocator)
	for k in provs do append(&keys, k)
	sort_ctx := provs
	context.user_ptr = &sort_ctx
	slice.sort_by(keys[:], proc(a, b: string) -> bool {
		m := (^map[string]Prov_Agg)(context.user_ptr)
		sa, sb := usage_provider_source(a), usage_provider_source(b)
		if sa != sb do return sa == .Antigravity
		if sa == .Antigravity {
			if a == "antigravity" != (b == "antigravity") do return a == "antigravity"
			return a < b
		}
		pa, pb := m[a], m[b]
		if pa.week.cost != pb.week.cost do return pa.week.cost > pb.week.cost
		ta, tb := usage_period_tokens(pa.week), usage_period_tokens(pb.week)
		if ta != tb do return ta > tb
		ma, mb := usage_period_tokens(pa.month), usage_period_tokens(pb.month)
		if ma != mb do return ma > mb
		return a < b
	})

	counts: [Usage_Source]int
	for prov in keys {
		src := usage_provider_source(prov)
		if counts[src] >= USAGE_ACCOUNTS_MAX do continue
		counts[src] += 1
		pa := provs[prov]
		// Top models by 30d cost then tokens.
		mkeys := make([dynamic]string, 0, len(pa.models), context.temp_allocator)
		for mk in pa.models do append(&mkeys, mk)
		msort := pa.models
		context.user_ptr = &msort
		slice.sort_by(mkeys[:], proc(a, b: string) -> bool {
			mm := (^map[string]Model_Agg)(context.user_ptr)
			ma, mb := mm[a], mm[b]
			if ma.month.cost != mb.month.cost do return ma.month.cost > mb.month.cost
			ta, tb := usage_period_tokens(ma.month), usage_period_tokens(mb.month)
			if ta != tb do return ta > tb
			return a < b
		})
		n_models := min(len(mkeys), USAGE_MODELS_MAX)
		models := make([]Usage_Model_Totals, n_models, heap)
		for mk, i in mkeys[:n_models] {
			ma := pa.models[mk]
			models[i] = Usage_Model_Totals{model = strings.clone(mk, heap), today = ma.today, week = ma.week, month = ma.month}
		}
		append(&res.entries, Usage_Account{
			key      = strings.clone(usage_key(src, prov), heap),
			source   = src,
			home     = strings.clone(root, heap),
			label    = strings.clone(usage_provider_label(prov), heap),
			provider = strings.clone(prov, heap),
			status   = .Ok,
			read_at  = now,
			today    = pa.today,
			week     = pa.week,
			month    = pa.month,
			models   = models,
		})
	}

	// Materialize parent-vs-subagent summary and per-role subagent breakdown (sorted by 30d cost, tokens, runs).
	rkeys := make([dynamic]string, 0, len(sub_agg.roles), context.temp_allocator)
	for rk in sub_agg.roles do append(&rkeys, rk)
	rsort := sub_agg.roles
	context.user_ptr = &rsort
	slice.sort_by(rkeys[:], proc(a, b: string) -> bool {
		rm := (^map[string]Role_Agg)(context.user_ptr)
		ra, rb := rm[a], rm[b]
		if ra.month.cost != rb.month.cost do return ra.month.cost > rb.month.cost
		ta, tb := usage_period_tokens(ra.month), usage_period_tokens(rb.month)
		if ta != tb do return ta > tb
		if ra.runs != rb.runs do return ra.runs > rb.runs
		return a < b
	})
	// Cap visible roles at USAGE_SUBAGENT_ROLES_MAX; when more distinct roles exist,
	// fold all overflow roles beyond slot 15 into an "other" bucket so By Role always sums to Subagents total.
	roles: []Usage_Subagent_Role
	if len(rkeys) <= USAGE_SUBAGENT_ROLES_MAX {
		roles = make([]Usage_Subagent_Role, len(rkeys), heap)
		for rk, i in rkeys {
			ra := sub_agg.roles[rk]
			avg_dur := ra.dur_count > 0 ? ra.dur_sum_ms / ra.dur_count : 0
			roles[i] = Usage_Subagent_Role{
				role            = strings.clone(rk, heap),
				runs            = ra.runs,
				today_runs      = ra.today_runs,
				week_runs       = ra.week_runs,
				today           = ra.today,
				week            = ra.week,
				month           = ra.month,
				avg_duration_ms = avg_dur,
			}
		}
	} else {
		existing_other_idx := -1
		for rk, i in rkeys[:USAGE_SUBAGENT_ROLES_MAX] {
			if rk == "other" {
				existing_other_idx = i
				break
			}
		}
		if existing_other_idx >= 0 {
			roles = make([]Usage_Subagent_Role, USAGE_SUBAGENT_ROLES_MAX, heap)
			other_agg := sub_agg.roles["other"]
			for rk in rkeys[USAGE_SUBAGENT_ROLES_MAX:] {
				ra := sub_agg.roles[rk]
				other_agg.runs += ra.runs
				other_agg.today_runs += ra.today_runs
				other_agg.week_runs += ra.week_runs
				usage_period_add(&other_agg.today, ra.today)
				usage_period_add(&other_agg.week, ra.week)
				usage_period_add(&other_agg.month, ra.month)
				other_agg.dur_sum_ms += ra.dur_sum_ms
				other_agg.dur_count += ra.dur_count
			}
			for rk, i in rkeys[:USAGE_SUBAGENT_ROLES_MAX] {
				ra := i == existing_other_idx ? other_agg : sub_agg.roles[rk]
				avg_dur := ra.dur_count > 0 ? ra.dur_sum_ms / ra.dur_count : 0
				roles[i] = Usage_Subagent_Role{
					role            = strings.clone(rk, heap),
					runs            = ra.runs,
					today_runs      = ra.today_runs,
					week_runs       = ra.week_runs,
					today           = ra.today,
					week            = ra.week,
					month           = ra.month,
					avg_duration_ms = avg_dur,
				}
			}
		} else {
			keep_n := USAGE_SUBAGENT_ROLES_MAX - 1
			roles = make([]Usage_Subagent_Role, USAGE_SUBAGENT_ROLES_MAX, heap)
			for rk, i in rkeys[:keep_n] {
				ra := sub_agg.roles[rk]
				avg_dur := ra.dur_count > 0 ? ra.dur_sum_ms / ra.dur_count : 0
				roles[i] = Usage_Subagent_Role{
					role            = strings.clone(rk, heap),
					runs            = ra.runs,
					today_runs      = ra.today_runs,
					week_runs       = ra.week_runs,
					today           = ra.today,
					week            = ra.week,
					month           = ra.month,
					avg_duration_ms = avg_dur,
				}
			}
			other_agg := Role_Agg{}
			for rk in rkeys[keep_n:] {
				ra := sub_agg.roles[rk]
				other_agg.runs += ra.runs
				other_agg.today_runs += ra.today_runs
				other_agg.week_runs += ra.week_runs
				usage_period_add(&other_agg.today, ra.today)
				usage_period_add(&other_agg.week, ra.week)
				usage_period_add(&other_agg.month, ra.month)
				other_agg.dur_sum_ms += ra.dur_sum_ms
				other_agg.dur_count += ra.dur_count
			}
			other_avg := other_agg.dur_count > 0 ? other_agg.dur_sum_ms / other_agg.dur_count : 0
			roles[keep_n] = Usage_Subagent_Role{
				role            = strings.clone("other", heap),
				runs            = other_agg.runs,
				today_runs      = other_agg.today_runs,
				week_runs       = other_agg.week_runs,
				today           = other_agg.today,
				week            = other_agg.week,
				month           = other_agg.month,
				avg_duration_ms = other_avg,
			}
		}
	}
	res.subagent_summary = Usage_Subagent_Summary{
		parent_today   = sub_agg.parent_today,
		parent_week    = sub_agg.parent_week,
		parent_month   = sub_agg.parent_month,
		subagent_today = sub_agg.subagent_today,
		subagent_week  = sub_agg.subagent_week,
		subagent_month = sub_agg.subagent_month,
		subagent_runs  = sub_agg.subagent_runs,
		roles          = roles,
	}
	return res
}

// ---- scheduling & state (core thread) ----

@(private = "file")
usage_pi_state: struct {
	entries:          [dynamic]Usage_Account, // heap-owned latest scan
	subagent_summary: Usage_Subagent_Summary, // heap-owned latest scan
	scanning:         bool,
	scanned:          bool, // initial scan completed (or started)
	next_at:          i64,
	forced:           bool,
}

usage_pi_entries :: proc() -> []Usage_Account {return usage_pi_state.entries[:]}
usage_pi_subagent_summary :: proc() -> Usage_Subagent_Summary {return usage_pi_state.subagent_summary}

usage_pi_force :: proc() {
	usage_pi_state.forced = true
}

usage_pi_done_apply :: proc(res: ^Usage_Pi_Result) {
	defer usage_pi_result_free(res)
	usage_pi_state.scanning = false
	for &e in usage_pi_state.entries do usage_account_owned_free(&e)
	clear(&usage_pi_state.entries)
	usage_subagent_summary_free(&usage_pi_state.subagent_summary)
	if res != nil {
		for e in res.entries do append(&usage_pi_state.entries, e)
		clear(&res.entries) // ownership moved into usage_pi_state.entries
		usage_pi_state.subagent_summary = res.subagent_summary
		res.subagent_summary = {} // ownership moved into usage_pi_state.subagent_summary
	}
	usage_bump_gen()
}

// Called from usage_tick on the core thread: runs one initial local scan once a window attaches
// (so pi-only and Antigravity users see rows immediately), then refreshes incrementally every
// USAGE_PI_POLL_EVERY seconds while usage is visible or forced.
usage_pi_tick :: proc(now: i64, auto: bool) {
	if usage_pi_state.scanning do return
	when TEST_HOOKS {
		if ODIN_TEST && !usage_reads_in_unit_tests do return
	}
	// Initial scan runs as soon as a visible window is attached (even before usage_visible is set,
	// avoiding the chicken-and-egg when no Codex/Claude accounts exist yet).
	is_win, f := window_link_is_window(), window_facts()
	when TEST_HOOKS {
		if usage_test_facts != nil do is_win, f = true, usage_test_facts
	}
	initial := !usage_pi_state.scanned && is_win && f != nil && !f.hidden
	due := usage_pi_state.forced || initial || (auto && now >= usage_pi_state.next_at)
	if !due do return

	root := sessions_root(runtime.heap_allocator())
	if root == "" {
		usage_pi_state.forced = false
		usage_pi_state.scanned = true
		usage_pi_state.next_at = now + USAGE_PI_POLL_EVERY
		return
	}
	usage_pi_state.forced = false
	usage_pi_state.scanned = true
	usage_pi_state.scanning = true
	usage_pi_state.next_at = now + USAGE_PI_POLL_EVERY

	Job :: struct {
		root: string, // heap
		now:  i64,
	}
	t := thread.create_and_start_with_poly_data(Job{root, now}, proc(j: Job) {
		defer free_all(context.temp_allocator)
		res := usage_pi_scan_dir(j.root, j.now, true)
		inbox_submit(Usage_Pi_Done{result = res}, {kind = .Internal})
		delete(j.root, runtime.heap_allocator())
		if platform.wake != nil do platform.wake()
	}, self_cleanup = true)
	if t == nil {
		delete(root, runtime.heap_allocator())
		usage_pi_state.scanning = false
	}
}

when TEST_HOOKS {
	usage_pi_reset_for_test :: proc() {
		for &e in usage_pi_state.entries do usage_account_owned_free(&e)
		clear(&usage_pi_state.entries)
		usage_subagent_summary_free(&usage_pi_state.subagent_summary)
		usage_pi_state.scanning = false
		usage_pi_state.scanned = false
		usage_pi_state.next_at = 0
		usage_pi_state.forced = false
		pi_cache_clear()
	}
	usage_pi_set_for_test :: proc(res: ^Usage_Pi_Result) {
		usage_pi_done_apply(res)
		usage_publish_for_test()
	}
	usage_pi_cache_len_for_test :: proc() -> int {
		sync.mutex_lock(&pi_usage_cache.mu)
		defer sync.mutex_unlock(&pi_usage_cache.mu)
		return len(pi_usage_cache.files)
	}
}
