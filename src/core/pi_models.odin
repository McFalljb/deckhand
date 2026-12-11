package core

// Cached catalog of available pi models for dropdowns (the job sheet's Model picker,
// Atlas's Menu_Review_Model, and the browser's job_draft).
//
// Instant local sources (zero subprocess wait, zero secrets):
//   1. <pi_agent_dir>/settings.json (mtime-cached): ONLY defaultProvider, defaultModel, and
//      enabledModels (skipping glob patterns with *, ?, [; NEVER reads models.json, auth.json,
//      or any credential file).
//   2. Deckhand state: state.settings.agent_model, agent_model(), state.settings.review_model,
//      and any open pi tab's active model.
//
// Async background enrichment (never in unit tests or test mode):
//   Runs `pi --list-models` with a short timeout, at most once every 5 minutes, and merges
//   its tabular output into the cache with local/enabled models prioritized first.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:slice"
import "core:strings"
import "core:sync"
import "core:thread"
import "core:time"
import jg "../jsonguard"

Pi_Model_Entry :: struct {
	id:       string, // "provider/model" (without :thinking suffix)
	thinking: bool,
}

AGENT_THINKING_LEVELS :: [?]string{"off", "minimal", "low", "medium", "high", "xhigh"}

PI_MODELS_TTL :: 5 * time.Minute
PI_MODELS_TIMEOUT :: 8 * time.Second
PI_MODELS_PARSE_MAX :: 2000 // internal cap so late-alphabet providers survive until merge
PI_MODELS_WIRE_MAX :: 250   // cap for JSON wire responses after prioritization

// Whether s (case-insensitive) is one of pi's thinking levels.
agent_thinking_valid :: proc(s: string) -> bool {
	if s == "" do return false
	low := strings.to_lower(s, context.temp_allocator)
	for lvl in AGENT_THINKING_LEVELS do if low == lvl do return true
	return false
}

// Splits "provider/id[:thinking]" into its base "provider/id" and normalized thinking level.
// Only splits on ":" AFTER "/" and only when the trailing suffix is a known thinking level,
// so provider names and model tags like "ollama/llama3:8b" stay intact.
agent_model_split :: proc(full: string) -> (base: string, thinking: string) {
	s := strings.trim_space(full)
	if s == "" do return "", ""
	slash := strings.index_byte(s, '/')
	if slash < 0 do return s, ""
	after := s[slash + 1:]
	colon := strings.last_index_byte(after, ':')
	if colon < 0 do return s, ""
	suffix := after[colon + 1:]
	if !agent_thinking_valid(suffix) do return s, ""
	return s[:slash + 1 + colon], strings.to_lower(suffix, context.temp_allocator)
}

// Composes "provider/id" and an optional thinking level into "provider/id[:thinking]".
// Never produces ":thinking" without a non-empty base model.
agent_model_join :: proc(base, thinking: string) -> string {
	b := strings.trim_space(base)
	if b == "" do return ""
	t := strings.trim_space(thinking)
	if t == "" do return b
	return fmt.tprintf("%s:%s", b, t)
}

@(private = "file")
is_yes_no :: proc(s: string) -> bool {
	return strings.equal_fold(s, "yes") || strings.equal_fold(s, "no")
}

// Parses the tabular output of `pi --list-models`:
//   provider   model                      context  max-out  thinking  images
//   anthropic  claude-sonnet-4-20250514   200K     64K      yes       yes
// Only parses rows AFTER seeing the header line, requires >= 6 fields with yes/no in the
// thinking and images columns so non-table stdout (e.g. "No models available...") is ignored.
// Deduplicates by "provider/model", preserving thinking = true if any row reports it.
pi_models_parse_list :: proc(text: string, allocator := context.temp_allocator) -> []Pi_Model_Entry {
	out := make([dynamic]Pi_Model_Entry, allocator)
	index := make(map[string]int, context.temp_allocator)
	saw_header := false
	for raw in strings.split_lines(text, context.temp_allocator) {
		line := strings.trim_space(raw)
		if line == "" do continue
		fields := strings.fields(line, context.temp_allocator)
		if len(fields) < 6 do continue
		prov, mod := fields[0], fields[1]
		if !saw_header {
			if strings.equal_fold(prov, "provider") && strings.equal_fold(mod, "model") &&
			   strings.equal_fold(fields[4], "thinking") && strings.equal_fold(fields[5], "images") {
				saw_header = true
			}
			continue
		}
		if strings.has_prefix(prov, "-") || strings.has_prefix(prov, "=") do continue
		if !is_yes_no(fields[4]) || !is_yes_no(fields[5]) do continue
		id := fmt.tprintf("%s/%s", prov, mod)
		if !agent_model_valid(id) do continue
		base, _ := agent_model_split(id)
		if !agent_model_valid(base) do continue
		th := strings.equal_fold(fields[4], "yes")
		if idx, exists := index[base]; exists {
			if th do out[idx].thinking = true
			continue
		}
		if len(out) >= PI_MODELS_PARSE_MAX do break
		cloned := strings.clone(base, allocator)
		index[cloned] = len(out)
		append(&out, Pi_Model_Entry{id = cloned, thinking = th})
	}
	return out[:]
}

// Merges priority models (settings.json enabledModels + defaults + active sessions) with extra
// models (e.g. from `pi --list-models`). Deduplicates by base "provider/model", preserves
// thinking = true if any source reports it, keeps priority items first in order, and sorts
// remaining extra items alphabetically by id.
pi_models_merge :: proc(priority: []Pi_Model_Entry, extra: []Pi_Model_Entry, allocator := context.temp_allocator) -> []Pi_Model_Entry {
	out := make([dynamic]Pi_Model_Entry, allocator)
	index := make(map[string]int, context.temp_allocator)

	add_one :: proc(out: ^[dynamic]Pi_Model_Entry, index: ^map[string]int, e: Pi_Model_Entry, allocator: runtime.Allocator) {
		base, _ := agent_model_split(e.id)
		if !agent_model_valid(base) do return
		if idx, exists := index[base]; exists {
			if e.thinking do out[idx].thinking = true
			return
		}
		if len(out) >= PI_MODELS_PARSE_MAX do return
		cloned := strings.clone(base, allocator)
		index[cloned] = len(out)
		append(out, Pi_Model_Entry{id = cloned, thinking = e.thinking})
	}

	for e in priority do add_one(&out, &index, e, allocator)

	// update thinking flags on priority items from extra, and collect new extra items
	rest := make([dynamic]Pi_Model_Entry, context.temp_allocator)
	rest_index := make(map[string]int, context.temp_allocator)
	for e in extra {
		base, _ := agent_model_split(e.id)
		if !agent_model_valid(base) do continue
		if idx, exists := index[base]; exists {
			if e.thinking do out[idx].thinking = true
			continue
		}
		if ridx, rexists := rest_index[base]; rexists {
			if e.thinking do rest[ridx].thinking = true
			continue
		}
		rest_index[base] = len(rest)
		append(&rest, Pi_Model_Entry{id = base, thinking = e.thinking})
	}

	slice.sort_by(rest[:], proc(a, b: Pi_Model_Entry) -> bool {
		return a.id < b.id
	})
	for e in rest {
		if len(out) >= PI_MODELS_PARSE_MAX do break
		append(&out, Pi_Model_Entry{id = strings.clone(e.id, allocator), thinking = e.thinking})
	}
	return out[:]
}

// mtime-cached read of <pi_agent_dir>/settings.json: ONLY defaultProvider, defaultModel,
// and enabledModels (never models.json or credential files).
@(private = "file")
pi_settings_cache: struct {
	lock:          sync.Mutex,
	path:          string, // heap
	stamp:         Disk_Stamp,
	valid:         bool,
	default_model: string, // heap
	entries:       [dynamic]Pi_Model_Entry, // heap strings
}

// Refreshes pi_settings_cache if the path or (mtime, size) changed. Caller holds lock.
@(private = "file")
pi_settings_models :: proc() {
	heap := runtime.heap_allocator()
	c := &pi_settings_cache
	path := fmt.tprintf("%s/settings.json", pi_agent_dir())
	k, st := path_stat(path)
	if c.valid && c.path == path && c.stamp == st do return

	delete(c.path, heap)
	c.path = strings.clone(path, heap)
	c.stamp = st
	c.valid = true
	delete(c.default_model, heap)
	c.default_model = ""
	for e in c.entries do delete(e.id, heap)
	clear(&c.entries)
	if c.entries.allocator.procedure == nil {
		c.entries = make([dynamic]Pi_Model_Entry, heap)
	}

	if k != .File || st.size > 4 << 20 do return
	data, err := os.read_entire_file(path, context.temp_allocator)
	if err != nil do return
	v, jerr := jg.parse(data, .JSON5, true, context.temp_allocator)
	if jerr != nil do return
	root, ok := v.(json.Object)
	if !ok do return

	dp, _ := root["defaultProvider"].(json.String)
	dm, _ := root["defaultModel"].(json.String)
	if dp != "" && dm != "" {
		base, _ := agent_model_split(fmt.tprintf("%s/%s", dp, dm))
		if agent_model_valid(base) && !strings.contains_any(base, "*?[") {
			c.default_model = strings.clone(base, heap)
			append(&c.entries, Pi_Model_Entry{id = strings.clone(base, heap)})
		}
	}
	if enabled, eok := root["enabledModels"].(json.Array); eok {
		for it in enabled {
			s, sok := it.(json.String)
			if !sok do continue
			// skip pi glob patterns like "anthropic/*"
			if strings.contains_any(string(s), "*?[") do continue
			base, th := agent_model_split(string(s))
			if agent_model_valid(base) {
				append(&c.entries, Pi_Model_Entry{id = strings.clone(base, heap), thinking = th != "" && th != "off"})
			}
		}
	}
}

// Returns pi's configured defaultProvider/defaultModel from settings.json (mtime-cached), or "".
pi_default_model :: proc(allocator := context.temp_allocator) -> string {
	sync.lock(&pi_settings_cache.lock)
	defer sync.unlock(&pi_settings_cache.lock)
	pi_settings_models()
	if pi_settings_cache.default_model == "" do return ""
	return strings.clone(pi_settings_cache.default_model, allocator)
}

@(private = "file")
pi_models_local :: proc() -> []Pi_Model_Entry {
	out := make([dynamic]Pi_Model_Entry, context.temp_allocator)
	// 1. Active Atlas / Deckhand configured models first
	if m := state.settings.agent_model; m != "" {
		base, th := agent_model_split(m)
		if agent_model_valid(base) do append(&out, Pi_Model_Entry{id = base, thinking = th != "" && th != "off"})
	}
	if m := agent_model(); m != "" {
		base, th := agent_model_split(m)
		if agent_model_valid(base) do append(&out, Pi_Model_Entry{id = base, thinking = th != "" && th != "off"})
	}
	if m := state.settings.atlas_model; m != "" {
		base, th := agent_model_split(m)
		if agent_model_valid(base) do append(&out, Pi_Model_Entry{id = base, thinking = th != "" && th != "off"})
	}
	if m := state.settings.review_model; m != "" {
		base, th := agent_model_split(m)
		if agent_model_valid(base) do append(&out, Pi_Model_Entry{id = base, thinking = th != "" && th != "off"})
	}
	if m := state.settings.investigator_model; m != "" {
		base, th := agent_model_split(m)
		if agent_model_valid(base) do append(&out, Pi_Model_Entry{id = base, thinking = th != "" && th != "off"})
	}
	// 2. ~/.pi/agent/settings.json (mtime-cached: defaultProvider/defaultModel + enabledModels)
	sync.lock(&pi_settings_cache.lock)
	pi_settings_models()
	for e in pi_settings_cache.entries {
		append(&out, Pi_Model_Entry{id = strings.clone(e.id, context.temp_allocator), thinking = e.thinking})
	}
	sync.unlock(&pi_settings_cache.lock)
	// 3. Any open pi session's active model
	for s in state.open_sessions {
		for tab in s.tabs {
			if pt, ok := tab.kind.(Pi_Tab); ok && pt.model != "" {
				base, _ := agent_model_split(pt.model)
				if agent_model_valid(base) {
					append(&out, Pi_Model_Entry{id = base, thinking = pt.thinking != "" && pt.thinking != "off"})
				}
			}
		}
	}
	return out[:]
}

@(private = "file")
pi_models_cache: struct {
	lock:     sync.Mutex,
	fetching: bool,
	has_at:   bool,
	last_at:  time.Tick,
	cli_list: [dynamic]Pi_Model_Entry, // heap strings
	gen:      u64, // bumped when cli_list changes (pi_models_gen)
}

// Triggers a non-blocking background `pi --list-models` refresh (at most once every 5 minutes).
// Strictly a no-op in unit tests and test mode (never starts a real `pi` from a test).
pi_models_refresh :: proc() {
	if ODIN_TEST || test_mode() do return

	pi_bin := job_pi_path()
	if pi_bin == "" do pi_bin = harness_binary(.Pi)
	if pi_bin == "" do pi_bin = harness_shell_path(.Pi)
	if pi_bin == "" do return

	sync.lock(&pi_models_cache.lock)
	if pi_models_cache.fetching || (pi_models_cache.has_at && time.tick_since(pi_models_cache.last_at) < PI_MODELS_TTL) {
		sync.unlock(&pi_models_cache.lock)
		return
	}
	pi_models_cache.fetching = true
	pi_models_cache.has_at = true
	pi_models_cache.last_at = time.tick_now()
	bin_heap := strings.clone(pi_bin, runtime.heap_allocator())
	sync.unlock(&pi_models_cache.lock)

	t := thread.create_and_start_with_poly_data(bin_heap, proc(bin: string) {
		defer free_all(context.temp_allocator)
		defer delete(bin, runtime.heap_allocator())
		out, code, ran := run_bounded_exit("", {bin, "--list-models"}, PI_MODELS_TIMEOUT)
		parsed: []Pi_Model_Entry
		if ran && code == 0 {
			parsed = pi_models_parse_list(out, context.temp_allocator)
		}
		heap := runtime.heap_allocator()
		sync.lock(&pi_models_cache.lock)
		if ran && code == 0 && len(parsed) > 0 {
			for e in pi_models_cache.cli_list do delete(e.id, heap)
			clear(&pi_models_cache.cli_list)
			if pi_models_cache.cli_list.allocator.procedure == nil {
				pi_models_cache.cli_list = make([dynamic]Pi_Model_Entry, heap)
			}
			for e in parsed {
				append(&pi_models_cache.cli_list, Pi_Model_Entry{id = strings.clone(e.id, heap), thinking = e.thinking})
			}
			pi_models_cache.gen += 1
		}
		pi_models_cache.fetching = false
		sync.unlock(&pi_models_cache.lock)
		if platform.wake != nil do platform.wake()
	}, self_cleanup = true)
	if t == nil {
		sync.lock(&pi_models_cache.lock)
		pi_models_cache.fetching = false
		sync.unlock(&pi_models_cache.lock)
		delete(bin_heap, runtime.heap_allocator())
	}
}

// Whether pi would find a model a subagent names (its `model:` or a `fallbackModels` entry) in
// its own list, matched as pi's router matches (integrations/pi/lib/agents.ts matchAvailableModel):
// the whole "provider/id", in any case; a bare id (no "/") also as the part after a provider or
// within it (an alias, such as "sonnet"). loaded: pi's list (`pi --list-models`) has come in;
// until it has, nothing is known and nothing is flagged. "" and "inherit": listed.
pi_model_listed :: proc(model: string) -> (listed, loaded: bool) {
	base, _ := agent_model_split(model)
	if base == "" || strings.equal_fold(base, "inherit") do return true, true
	bare := strings.index_byte(base, '/') < 0
	sync.lock(&pi_models_cache.lock)
	defer sync.unlock(&pi_models_cache.lock)
	if len(pi_models_cache.cli_list) == 0 do return false, false
	for e in pi_models_cache.cli_list {
		if strings.equal_fold(e.id, base) do return true, true
		if !bare do continue
		aid := e.id
		if slash := strings.index_byte(aid, '/'); slash >= 0 do aid = aid[slash + 1:]
		for i := 0; i + len(base) <= len(aid); i += 1 {
			if strings.equal_fold(aid[i:i + len(base)], base) do return true, true
		}
	}
	return false, true
}

// Bumps each time pi's list changes: a check cached against it (pi_model_listed) is redone.
pi_models_gen :: proc() -> u64 {
	sync.lock(&pi_models_cache.lock)
	defer sync.unlock(&pi_models_cache.lock)
	return pi_models_cache.gen
}

when TEST_HOOKS {
	// Tests: pi's model list as `pi --list-models` would have given it (nil: none came in).
	pi_models_set_cli_for_test :: proc(ids: []string) {
		heap := runtime.heap_allocator()
		sync.lock(&pi_models_cache.lock)
		defer sync.unlock(&pi_models_cache.lock)
		for e in pi_models_cache.cli_list do delete(e.id, heap)
		clear(&pi_models_cache.cli_list)
		if pi_models_cache.cli_list.allocator.procedure == nil do pi_models_cache.cli_list = make([dynamic]Pi_Model_Entry, heap)
		for id in ids do append(&pi_models_cache.cli_list, Pi_Model_Entry{id = strings.clone(id, heap)})
		pi_models_cache.gen += 1
	}
}

// Returns the current merged & deduplicated pi model catalog (instant local sources first,
// followed by cached `pi --list-models` entries alphabetically).
pi_models_snapshot :: proc(allocator := context.temp_allocator) -> []Pi_Model_Entry {
	local := pi_models_local()
	cli := make([dynamic]Pi_Model_Entry, context.temp_allocator)
	sync.lock(&pi_models_cache.lock)
	for e in pi_models_cache.cli_list {
		append(&cli, Pi_Model_Entry{id = strings.clone(e.id, context.temp_allocator), thinking = e.thinking})
	}
	sync.unlock(&pi_models_cache.lock)
	return pi_models_merge(local, cli[:], allocator)
}
