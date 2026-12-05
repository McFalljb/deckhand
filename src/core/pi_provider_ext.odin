package core

// Scoped pi extension resolution for Atlas background runs (reviews, synthesis, investigations).
// Passes `--no-extensions --no-skills --no-context-files --no-prompt-templates --no-themes` plus
// at most one `-e <local path>` for the chosen model's provider. Probes run ONLY off the core
// thread (warm-up or review worker) with stripped env + PI_OFFLINE=1.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:sync"
import "core:thread"
import "core:time"
import jg "../jsonguard"

PI_PROVIDER_CACHE_VER :: 2
PI_PROVIDER_PREFILTER_CAP :: 512 * 1024

@(private = "package")
pi_provider_probe_timeout: time.Duration = 8 * time.Second
@(private = "package")
pi_provider_refresh_cap: time.Duration = 30 * time.Second
@(private = "package")
pi_provider_neg_ttl_s: i64 = 10 * 60

@(private = "package")
Pi_Provider_Env :: struct {
	pi_path, pi_ver, agent_dir, integration_dir, cache_dir, cache_path: string,
	env_vars: []string,
}

@(private = "file")
Pi_Ext_Cand :: struct { path: string, filtered: bool }

@(private = "file")
Pi_Cand_Cache :: struct {
	path:      string   `json:"path"`,
	stamp_m:   i64      `json:"stamp_m"`,
	stamp_s:   i64      `json:"stamp_s"`,
	has_reg:   bool     `json:"has_reg"`,
	filtered:  bool     `json:"filtered"`,
	providers: []string `json:"providers"`,
}

@(private = "file")
Pi_Provider_Cache :: struct {
	version:      int             `json:"version"`,
	pi_path:      string          `json:"pi_path"`,
	pi_ver:       string          `json:"pi_ver"`,
	agent_dir:    string          `json:"agent_dir"`,
	settings_m:   i64             `json:"settings_m"`,
	settings_s:   i64             `json:"settings_s"`,
	models_m:     i64             `json:"models_m"`,
	models_s:     i64             `json:"models_s"`,
	ext_dir_m:    i64             `json:"ext_dir_m"`,
	ext_dir_s:    i64             `json:"ext_dir_s"`,
	probed_at:    i64             `json:"probed_at"`,
	baseline_ok:  bool            `json:"baseline_ok"`,
	baseline:     []string        `json:"baseline"`,
	cands_probed: bool            `json:"cands_probed"`,
	cands:        []Pi_Cand_Cache `json:"cands"`,
}

@(private = "file")
Pi_Settings_Cfg :: struct {
	pkg_seen, pkg_ext_filt: map[string]bool,
	ext_inc, ext_rules:     []string, // ext_rules keep leading !/+/- prefix
}

@(private = "file")
pi_prov_state: struct {
	mu, probe_mu:             sync.Mutex, // mu: core-safe; probe_mu: background workers only
	cache_json:               string,
	review_model, review_err: string,
	want_rev, want_inv:       string,
	refresh_wanted:           bool, // atomic
	force_refresh:            bool, // atomic
	warmup_running:           bool,
	warmup_stop:              bool, // atomic
	warmup_th:                ^thread.Thread,
}

@(private = "package")
pi_atlas_stripped_env :: proc(extra: []string = nil, alloc := context.temp_allocator) -> []string {
	tmp := make([dynamic]string, 0, 12 + len(extra), context.temp_allocator)
	for k in ([]string{"HOME", "USER", "LANG", "TMPDIR", "PI_CODING_AGENT_DIR"}) {
		if v := os.get_env(k, context.temp_allocator); v != "" do append(&tmp, fmt.tprintf("%s=%s", k, v)) // env-read-ok: k from the literal list above
	}
	append(&tmp, fmt.tprintf("PATH=%s", jobs_env_path()), "PI_OFFLINE=1", "NO_COLOR=1")
	append(&tmp, ..extra)
	out := make([]string, len(tmp), alloc)
	for s, i in tmp do out[i] = alloc == context.temp_allocator ? s : strings.clone(s, alloc)
	return out
}

@(private = "package")
pi_provider_env_capture :: proc(alloc: runtime.Allocator) -> Pi_Provider_Env {
	mdir := skills_metrics_dir(context.temp_allocator)
	return {
		pi_path         = strings.clone(job_pi_path(), alloc),
		pi_ver          = strings.clone(pi_version_known(), alloc),
		agent_dir       = strings.clone(pi_agent_dir(), alloc),
		integration_dir = strings.clone(pi_integration_dir(), alloc),
		cache_dir       = strings.clone(mdir, alloc),
		cache_path      = mdir != "" ? fmt.aprintf("%s/pi-provider-map.json", mdir, allocator = alloc) : "",
		env_vars        = pi_atlas_stripped_env(nil, alloc),
	}
}

@(private = "package")
pi_provider_env_free :: proc(e: ^Pi_Provider_Env, alloc: runtime.Allocator) {
	for s in ([]string{e.pi_path, e.pi_ver, e.agent_dir, e.integration_dir, e.cache_dir, e.cache_path}) do delete(s, alloc)
	for s in e.env_vars do delete(s, alloc)
	delete(e.env_vars, alloc)
	e^ = {}
}

@(private = "package")
pi_model_provider :: proc(model: string) -> string {
	s := strings.trim_space(model)
	slash := strings.index_byte(s, '/')
	return slash > 0 ? s[:slash] : ""
}

@(private = "file")
pi_provider_static_ext :: proc(integration_dir, provider: string, alloc := context.temp_allocator) -> string {
	if integration_dir == "" || provider == "" do return ""
	data, err := os.read_entire_file(fmt.tprintf("%s/extensions.json", integration_dir), context.temp_allocator)
	if err != nil do return ""
	raw: struct { extensions: []struct { name: string, providers: []string } }
	if jg.unmarshal(data, &raw, .JSON, context.temp_allocator) != nil do return ""
	for e in raw.extensions {
		if e.name == "" || e.name == "." || e.name == ".." || strings.contains_any(e.name, "/\\") do continue
		for pat in e.providers {
			hit := pat == provider || (strings.has_suffix(pat, "*") && len(pat) > 1 && strings.has_prefix(provider, pat[:len(pat)-1]))
			if !hit do continue
			p := fmt.tprintf("%s/extensions/%s", integration_dir, e.name)
			if k := path_kind(p); k == .Dir || k == .File do return strings.clone(p, alloc)
		}
	}
	return ""
}

@(private = "file")
pi_prov_is_js :: proc(p: string) -> bool {
	return strings.has_suffix(p, ".ts") || strings.has_suffix(p, ".js") || strings.has_suffix(p, ".mjs") || strings.has_suffix(p, ".cjs")
}

@(private = "file")
pi_resolve_local :: proc(raw, base_dir, home: string) -> string {
	s := strings.trim_space(raw)
	if strings.has_prefix(s, "~/") && home != "" do s = fmt.tprintf("%s/%s", strings.trim_right(home, "/"), s[2:])
	else if !strings.has_prefix(s, "/") && base_dir != "" do s = fmt.tprintf("%s/%s", strings.trim_right(base_dir, "/"), s)
	p, _ := filepath.clean(s, context.temp_allocator)
	return p
}

@(private = "file")
pi_prov_read_settings :: proc(agent_dir, home: string) -> (cfg: Pi_Settings_Cfg, err: string) {
	ta := context.temp_allocator
	cfg.pkg_seen = make(map[string]bool, 8, ta)
	cfg.pkg_ext_filt = make(map[string]bool, 8, ta)
	if agent_dir == "" do return cfg, ""
	spath := fmt.tprintf("%s/settings.json", agent_dir)
	if path_kind(spath) != .File do return cfg, ""
	raw, ok := review_read_text_bounded(spath, PI_PROVIDER_PREFILTER_CAP, false)
	if !ok do return cfg, "failed to read pi settings.json"
	if strings.trim_space(raw) == "" do return cfg, ""
	v, perr := jg.parse_string(raw, .JSON, true, ta)
	if perr != nil do return cfg, "failed to parse pi settings.json"
	root, rok := v.(json.Object)
	if !rok do return cfg, ""

	if pkgs, pok := root["packages"].(json.Array); pok {
		for item in pkgs {
			if s, sok := item.(json.String); sok && s != "" {
				cfg.pkg_seen[s] = true
			} else if obj, ook := item.(json.Object); ook {
				if src, src_ok := obj["source"].(json.String); src_ok && src != "" {
					cfg.pkg_seen[src] = true
					av, aok := obj["autoload"].(json.Boolean)
					if ("extensions" in obj) || (aok && !av) do cfg.pkg_ext_filt[src] = true
				}
			}
		}
	}
	if exts, eok := root["extensions"].(json.Array); eok {
		inc, rules := make([dynamic]string, 0, len(exts), ta), make([dynamic]string, 0, len(exts), ta)
		for item in exts {
			raw_e, sok := item.(json.String)
			if !sok do return cfg, "unsupported non-string entry in pi settings extensions"
			e := strings.trim_space(raw_e)
			if e == "" do continue
			is_op := e[0] == '!' || e[0] == '+' || e[0] == '-'
			body := is_op ? e[1:] : e
			if strings.has_prefix(body, "builtin:") do continue
			bad_glob := strings.contains(body, "**") || strings.contains_any(body, "[]{}()")
			bad_non_bang := (!is_op || e[0] != '!') && strings.contains_any(body, "*?")
			bad_scheme := !is_op && (strings.has_prefix(body, "npm:") || strings.has_prefix(body, "git:") ||
				strings.has_prefix(body, "http:") || strings.has_prefix(body, "https:") || strings.has_prefix(body, "ssh:"))
			if bad_glob || bad_non_bang || bad_scheme {
				return cfg, fmt.tprintf("unsupported pi extensions setting entry %q; Atlas can't interpret it safely", e)
			}
			if is_op do append(&rules, e)
			else do append(&inc, pi_resolve_local(body, agent_dir, home))
		}
		cfg.ext_inc, cfg.ext_rules = inc[:], rules[:]
	}
	return cfg, ""
}

@(private = "file")
pi_ext_is_excluded :: proc(raw_p, cand_p, agent_dir, home: string, rules: []string) -> bool {
	if len(rules) == 0 do return false
	ta := context.temp_allocator
	bd := strings.trim_right(agent_dir, "/")
	forms := make([dynamic]string, 0, 10, ta)
	is_dir := path_kind(cand_p) == .Dir
	for p, idx in ([2]string{raw_p, cand_p}) {
		if p == "" || (idx == 1 && cand_p == raw_p) do continue
		r := (bd != "" && strings.has_prefix(p, bd) && len(p) > len(bd) && p[len(bd)] == '/') ? p[len(bd)+1:] : p
		append(&forms, p, r)
		if is_dir do append(&forms, fmt.tprintf("%s/index.ts", p), fmt.tprintf("%s/index.js", p), fmt.tprintf("%s/index.ts", r), fmt.tprintf("%s/index.js", r))
	}
	enabled := true
	for pass in ([3]byte{'!', '+', '-'}) {
		for rule in rules {
			if rule[0] != pass do continue
			pat := strings.trim_prefix(strings.trim_space(rule[1:]), "./")
			hit := false
			if pass == '!' {
				m1, _ := filepath.match(pat, filepath.base(raw_p))
				m2, _ := filepath.match(pat, filepath.base(cand_p))
				hit = m1 || m2
				for f in forms {
					if hit do break
					m, _ := filepath.match(pat, f)
					hit = m
				}
			} else {
				if strings.has_prefix(pat, "~/") && home != "" do pat = fmt.tprintf("%s/%s", strings.trim_right(home, "/"), pat[2:])
				pat, _ = filepath.clean(pat, ta)
				hit = slice.contains(forms[:], pat)
			}
			if hit do enabled = (pass == '+')
		}
	}
	return !enabled
}

// Collects candidate extension roots matching pi 1.8.0 user-level loading: `pi list` (User packages
// only, run from "/"), `<agent_dir>/extensions/` (following top-level symlinks once via realpath),
// and local include entries in `settings.json` `extensions`, honoring `-`/`!`/`+` overrides.
@(private = "file")
pi_prov_candidates :: proc(env: Pi_Provider_Env, timeout: time.Duration, stop: ^bool) -> (cands: []Pi_Ext_Cand, err: string) {
	ta := context.temp_allocator
	home := ""
	for kv in env.env_vars do if strings.has_prefix(kv, "HOME=") { home = kv[5:]; break }
	s_cfg, serr := pi_prov_read_settings(env.agent_dir, home)
	if serr != "" do return nil, serr

	out := make([dynamic]Pi_Ext_Cand, 0, 16, ta)
	seen := make(map[string]int, 16, ta)
	add_cand :: proc(out: ^[dynamic]Pi_Ext_Cand, seen: ^map[string]int, raw: string, filtered: bool) {
		p, _ := filepath.clean(strings.trim_space(raw), context.temp_allocator)
		if !strings.has_prefix(p, "/") do return
		if k := path_kind(p); k != .File && k != .Dir do return
		key := fs_real(p)
		if key == "" do key = p
		if idx, exists := seen[key]; exists {
			if filtered do out[idx].filtered = true
			return
		}
		seen[key] = len(out^)
		append(out, Pi_Ext_Cand{path = p, filtered = filtered})
	}

	raw, code, ran := run_bounded_exit("/", {env.pi_path, "list"}, timeout, env_vars = env.env_vars, pgroup = true, stop = stop)
	if !ran {
		aborted := stop != nil && sync.atomic_load(stop)
		return nil, aborted ? "probe cancelled" : "probe timed out"
	}
	if code != 0 do return nil, fmt.tprintf("pi list exited with code %d", code)

	in_user, cur_filtered := false, false
	for line in strings.split_lines(raw, ta) {
		trimmed := strings.trim_space(line)
		if trimmed == "" do continue
		if !strings.has_prefix(line, " ") {
			in_user = trimmed == "User packages:"
			cur_filtered = false
			continue
		}
		if !in_user do continue
		if strings.has_prefix(line, "    ") {
			add_cand(&out, &seen, trimmed, cur_filtered)
		} else if strings.has_prefix(line, "  ") {
			is_filt := strings.has_suffix(trimmed, " (filtered)")
			src := is_filt ? strings.trim_space(trimmed[:len(trimmed)-len(" (filtered)")]) : trimmed
			cur_filtered = is_filt && (!s_cfg.pkg_seen[src] || s_cfg.pkg_ext_filt[src])
		}
	}

	scan_dir :: proc(dir, agent_dir, home: string, rules: []string, out: ^[dynamic]Pi_Ext_Cand, seen: ^map[string]int) {
		ents, derr := os.read_all_directory_by_path(dir, context.temp_allocator)
		if derr != nil do return
		slice.sort_by(ents, proc(a, b: os.File_Info) -> bool { return a.name < b.name })
		for e in ents {
			if e.name == "" || strings.has_prefix(e.name, ".") || e.name == "node_modules" do continue
			cand_p, kind := e.fullpath, e.type
			if kind == .Symlink {
				if real := fs_real(e.fullpath); real != "" {
					if k := path_kind(real); k == .Dir || k == .File {
						kind = k == .Dir ? .Directory : .Regular
						cand_p = real
					} else do continue
				} else do continue
			}
			if (kind == .Directory || (kind == .Regular && (pi_prov_is_js(e.name) || pi_prov_is_js(cand_p)))) &&
			   !pi_ext_is_excluded(e.fullpath, cand_p, agent_dir, home, rules) {
				add_cand(out, seen, cand_p, false)
			}
		}
	}
	if env.agent_dir != "" do scan_dir(fmt.tprintf("%s/extensions", env.agent_dir), env.agent_dir, home, s_cfg.ext_rules, &out, &seen)

	for inc in s_cfg.ext_inc {
		real := fs_real(inc)
		if real == "" do real = inc
		k := path_kind(real)
		is_root := k == .File || (k == .Dir && (path_kind(fmt.tprintf("%s/package.json", real)) == .File ||
			path_kind(fmt.tprintf("%s/index.ts", real)) == .File || path_kind(fmt.tprintf("%s/index.js", real)) == .File))
		if is_root {
			if !pi_ext_is_excluded(inc, real, env.agent_dir, home, s_cfg.ext_rules) do add_cand(&out, &seen, real, false)
		} else if k == .Dir {
			scan_dir(real, env.agent_dir, home, s_cfg.ext_rules, &out, &seen)
		}
	}
	return out[:], ""
}

@(private = "file")
pi_cand_stamp :: proc(path: string) -> (bool, Disk_Stamp) {
	k, st := path_stat(path)
	if k == .File do return true, st
	if k != .Dir do return false, {}
	for name in ([]string{"package.json", "index.ts", "index.js"}) {
		if fk, fst := path_stat(fmt.tprintf("%s/%s", path, name)); fk == .File do return true, fst
	}
	return true, st
}

@(private = "file")
pi_cand_has_register_provider :: proc(entry: string, depth := 0, left: ^int = nil) -> bool {
	if depth > 4 do return false
	if k := path_kind(entry); k == .File {
		txt, ok := review_read_text_bounded(entry, PI_PROVIDER_PREFILTER_CAP, false)
		return ok && strings.contains(txt, "registerProvider")
	} else if k != .Dir do return false
	lim := 64
	rem := left != nil ? left : &lim
	ents, err := os.read_all_directory_by_path(entry, context.temp_allocator)
	if err != nil do return false
	for e in ents {
		if rem^ <= 0 do break
		if e.name == "" || strings.has_prefix(e.name, ".") || e.name == "node_modules" || e.name == "test" || e.name == "tests" do continue
		if e.type == .Regular && pi_prov_is_js(e.name) {
			rem^ -= 1
			if pi_cand_has_register_provider(e.fullpath, depth + 1, rem) do return true
		} else if e.type == .Directory && pi_cand_has_register_provider(e.fullpath, depth + 1, rem) {
			return true
		}
	}
	return false
}

@(private = "file")
pi_probe_list_providers :: proc(pi_path, ext_arg: string, env_vars: []string, timeout: time.Duration, stop: ^bool) -> (provs: []string, timed_out: bool, err: string) {
	if pi_path == "" do return nil, false, JOBS_NEED_PI
	ta := context.temp_allocator
	argv := make([dynamic]string, 0, 10, ta)
	append(&argv, pi_path, "--no-extensions", "--no-skills", "--no-context-files", "--no-prompt-templates", "--no-themes")
	if ext_arg != "" do append(&argv, "-e", ext_arg)
	append(&argv, "--list-models")
	raw, code, ran := run_bounded_exit("/", argv[:], timeout, env_vars = env_vars, pgroup = true, stop = stop, merge_stderr = true)
	if !ran {
		aborted := stop != nil && sync.atomic_load(stop)
		return nil, !aborted, aborted ? "probe cancelled" : "probe timed out"
	}
	if code != 0 do return nil, false, fmt.tprintf("pi --list-models exited with code %d", code)
	if strings.contains(raw, "Failed to load extension") do return nil, false, "failed to load extension"
	out := make([dynamic]string, 0, 8, ta)
	seen := make(map[string]bool, 16, ta)
	for m in pi_models_parse_list(raw, ta) {
		if p := pi_model_provider(m.id); p != "" && !seen[p] {
			seen[p] = true
			append(&out, p)
		}
	}
	return out[:], false, ""
}

@(private = "package")
pi_provider_resolve_on_worker :: proc(model: string, env: Pi_Provider_Env, is_review: bool, stop: ^bool, alloc := context.temp_allocator) -> (ext_path, err: string) {
	prov := pi_model_provider(model)
	if prov == "" do return "", "invalid model (missing provider)"
	if st := pi_provider_static_ext(env.integration_dir, prov, alloc); st != "" {
		if is_review do pi_provider_set_review_status(model, "")
		return st, ""
	}
	for !sync.try_lock(&pi_prov_state.probe_mu) {
		if stop != nil && sync.atomic_load(stop) do return "", "probe cancelled"
		time.sleep(10 * time.Millisecond)
	}
	defer sync.unlock(&pi_prov_state.probe_mu)
	if stop != nil && sync.atomic_load(stop) do return "", "probe cancelled"

	ta, heap := context.temp_allocator, runtime.heap_allocator()
	_, s_st := path_stat(env.agent_dir != "" ? fmt.tprintf("%s/settings.json", env.agent_dir) : "")
	_, m_st := path_stat(env.agent_dir != "" ? fmt.tprintf("%s/models.json", env.agent_dir) : "")
	_, e_st := path_stat(env.agent_dir != "" ? fmt.tprintf("%s/extensions", env.agent_dir) : "")
	matches :: proc(c: Pi_Provider_Cache, env: Pi_Provider_Env, ss, ms, es: Disk_Stamp) -> bool {
		return c.version == PI_PROVIDER_CACHE_VER && c.pi_path == env.pi_path && c.pi_ver == env.pi_ver && c.agent_dir == env.agent_dir &&
			c.settings_m == ss.mtime && c.settings_s == ss.size && c.models_m == ms.mtime && c.models_s == ms.size && c.ext_dir_m == es.mtime && c.ext_dir_s == es.size
	}
	ext_ok :: proc(p: string) -> bool {
		k := path_kind(p)
		return strings.has_prefix(p, "/") && (k == .File || k == .Dir) && pi_cand_has_register_provider(p)
	}

	forced := sync.atomic_exchange(&pi_prov_state.force_refresh, false)
	cache: Pi_Provider_Cache
	have := false
	if !forced {
		sync.lock(&pi_prov_state.mu)
		mem_json := strings.clone(pi_prov_state.cache_json, ta)
		sync.unlock(&pi_prov_state.mu)
		if mem_json != "" && jg.unmarshal(transmute([]u8)mem_json, &cache, .JSON, ta) == nil && matches(cache, env, s_st, m_st, e_st) do have = true
		if !have && env.cache_path != "" {
			if txt, ex, rerr := memory_read_text_nofollow(env.cache_path, ta); rerr == "" && ex && txt != "" {
				if jg.unmarshal(transmute([]u8)txt, &cache, .JSON, ta) == nil && matches(cache, env, s_st, m_st, e_st) do have = true
			}
		}
	}

	dirty, base_err := false, ""
	deadline := time.tick_add(time.tick_now(), pi_provider_refresh_cap)
	if !have || !cache.baseline_ok {
		cache = {
			version = PI_PROVIDER_CACHE_VER, pi_path = env.pi_path, pi_ver = env.pi_ver, agent_dir = env.agent_dir,
			settings_m = s_st.mtime, settings_s = s_st.size, models_m = m_st.mtime, models_s = m_st.size, ext_dir_m = e_st.mtime, ext_dir_s = e_st.size,
		}
		if bp, _, berr := pi_probe_list_providers(env.pi_path, "", env.env_vars, pi_provider_probe_timeout, stop); berr == "" {
			cache.baseline_ok, cache.baseline = true, bp
		} else {
			if stop != nil && sync.atomic_load(stop) do return "", "probe cancelled"
			base_err = berr
		}
		dirty = true
	}
	base_set := make(map[string]bool, len(cache.baseline), ta)
	for p in cache.baseline do base_set[p] = true

	cand_fail := ""
	if !cache.baseline_ok {
		err = fmt.aprintf("pi extension probe failed for '%s': %s", prov, base_err != "" ? base_err : "baseline failed", allocator = alloc)
	} else if !base_set[prov] {
		now_s := time.time_to_unix(time.now())
		cands_valid, neg_expired := cache.cands_probed && !forced, false
		for c in cache.cands {
			if !cands_valid do break
			if ok, st := pi_cand_stamp(c.path); !ok || st.mtime != c.stamp_m || st.size != c.stamp_s do cands_valid = false
		}
		hits := make([dynamic]Pi_Cand_Cache, 0, 2, ta)
		if cands_valid {
			for c in cache.cands do if slice.contains(c.providers, prov) do append(&hits, c)
			if len(hits) == 1 && !hits[0].filtered && !ext_ok(hits[0].path) {
				cands_valid = false
			} else if len(hits) == 0 && (cache.probed_at <= 0 || now_s < cache.probed_at || now_s - cache.probed_at >= pi_provider_neg_ttl_s) {
				cands_valid, neg_expired = false, true
			}
		}

		if !cands_valid {
			prev_map := make(map[string]Pi_Cand_Cache, len(cache.cands), ta)
			if !forced && !neg_expired do for c in cache.cands do prev_map[c.path] = c
			rem := time.tick_diff(time.tick_now(), deadline)
			cands, cerr := pi_prov_candidates(env, min(pi_provider_probe_timeout, max(rem, 0)), stop)
			if stop != nil && sync.atomic_load(stop) do return "", "probe cancelled"
			if cerr != "" {
				cand_fail = cerr
			} else {
				next := make([dynamic]Pi_Cand_Cache, 0, len(cands), ta)
				for cand in cands {
					if stop != nil && sync.atomic_load(stop) do return "", "probe cancelled"
					_, st := pi_cand_stamp(cand.path)
					if !pi_cand_has_register_provider(cand.path) {
						append(&next, Pi_Cand_Cache{path = cand.path, stamp_m = st.mtime, stamp_s = st.size, filtered = cand.filtered})
						continue
					}
					if prev, ok := prev_map[cand.path]; ok && prev.has_reg && prev.stamp_m == st.mtime && prev.stamp_s == st.size {
						append(&next, Pi_Cand_Cache{path = cand.path, stamp_m = st.mtime, stamp_s = st.size, has_reg = true, filtered = cand.filtered, providers = prev.providers})
						continue
					}
					crem := time.tick_diff(time.tick_now(), deadline)
					if crem <= 0 {
						if cand_fail == "" do cand_fail = fmt.tprintf("candidate %s not probed (refresh limit reached)", cand.path)
						continue
					}
					ps, _, pe := pi_probe_list_providers(env.pi_path, cand.path, env.env_vars, min(pi_provider_probe_timeout, crem), stop)
					if stop != nil && sync.atomic_load(stop) do return "", "probe cancelled"
					if pe != "" {
						if cand_fail == "" do cand_fail = fmt.tprintf("candidate %s failed (%s)", cand.path, pe)
						continue
					}
					added := make([dynamic]string, 0, len(ps), ta)
					for p in ps do if !base_set[p] && !slice.contains(added[:], p) do append(&added, p)
					append(&next, Pi_Cand_Cache{path = cand.path, stamp_m = st.mtime, stamp_s = st.size, has_reg = true, filtered = cand.filtered, providers = added[:]})
				}
				cache.cands, cache.cands_probed, dirty = next[:], cand_fail == "", true
				if cache.cands_probed do cache.probed_at = time.time_to_unix(time.now())
			}
			clear(&hits)
			for c in cache.cands do if slice.contains(c.providers, prov) do append(&hits, c)
		}

		if cand_fail != "" {
			err = fmt.aprintf("pi extension probe failed for '%s': %s", prov, cand_fail, allocator = alloc)
		} else if len(hits) == 1 {
			if hits[0].filtered {
				err = fmt.aprintf("the pi package that provides '%s' has an extension filter in your pi settings; Atlas can't load part of a package", prov, allocator = alloc)
			} else if !ext_ok(hits[0].path) {
				err = fmt.aprintf("pi extension path '%s' for '%s' is no longer valid", hits[0].path, prov, allocator = alloc)
			} else {
				ext_path = strings.clone(hits[0].path, alloc)
			}
		} else if len(hits) >= 2 {
			hp := make([]string, len(hits), ta)
			for h, i in hits do hp[i] = h.path
			err = fmt.aprintf("%s extensions provide '%s': %s", len(hp) == 2 ? "two" : "multiple", prov, strings.join(hp, ", ", ta), allocator = alloc)
		} else {
			err = fmt.aprintf("no pi extension provides '%s'", prov, allocator = alloc)
		}
	}

	if cache.baseline_ok && (dirty || !have) {
		if jb, merr := json.marshal(cache, {}, ta); merr == nil {
			js := string(jb)
			if dirty && env.cache_dir != "" && env.cache_path != "" {
				if _, derr := memory_ensure_dir_nofollow(env.cache_dir); derr == "" do _, _ = memory_write_atomic(env.cache_dir, env.cache_path, js)
			}
			sync.lock(&pi_prov_state.mu)
			delete(pi_prov_state.cache_json, heap)
			pi_prov_state.cache_json = strings.clone(js, heap)
			sync.unlock(&pi_prov_state.mu)
		}
	}
	if is_review && (stop == nil || !sync.atomic_load(stop)) do pi_provider_set_review_status(model, err)
	return ext_path, err
}

@(private = "file")
pi_provider_set_review_status :: proc(model, err_msg: string) {
	h := runtime.heap_allocator()
	sync.lock(&pi_prov_state.mu)
	changed := pi_prov_state.review_model != model || pi_prov_state.review_err != err_msg
	delete(pi_prov_state.review_model, h); delete(pi_prov_state.review_err, h)
	pi_prov_state.review_model, pi_prov_state.review_err = strings.clone(model, h), strings.clone(err_msg, h)
	sync.unlock(&pi_prov_state.mu)
	if changed && platform.wake != nil do platform.wake()
}

@(private = "package")
pi_provider_clear_review_error :: proc() { pi_provider_set_review_status("", "") }

@(private = "package")
pi_provider_invalidate_cache :: proc() {
	sync.atomic_store(&pi_prov_state.force_refresh, true)
	sync.lock(&pi_prov_state.mu)
	delete(pi_prov_state.cache_json, runtime.heap_allocator()); pi_prov_state.cache_json = ""
	sync.unlock(&pi_prov_state.mu)
}

@(private = "package")
pi_provider_review_error_cached :: proc(alloc := context.temp_allocator) -> string {
	rm := review_effective_model()
	if rm == "" do return ""
	sync.lock(&pi_prov_state.mu)
	defer sync.unlock(&pi_prov_state.mu)
	if pi_prov_state.review_model == rm && pi_prov_state.review_err != "" {
		return fmt.aprintf("Reviews paused: %s", pi_prov_state.review_err, allocator = alloc)
	}
	return ""
}

pi_provider_warmup_startup :: proc() {
	rev, inv := review_effective_model(), investigator_effective_model()
	if ((ODIN_TEST || test_mode()) && state.settings.pi_path == "") || (rev == "" && inv == "") do return
	h := runtime.heap_allocator()
	env := pi_provider_env_capture(h)
	if env.pi_path == "" { pi_provider_env_free(&env, h); return }

	sync.lock(&pi_prov_state.mu)
	delete(pi_prov_state.want_rev, h); pi_prov_state.want_rev = strings.clone(rev, h)
	delete(pi_prov_state.want_inv, h); pi_prov_state.want_inv = strings.clone(inv, h)
	sync.atomic_store(&pi_prov_state.refresh_wanted, true)
	if pi_prov_state.warmup_running {
		sync.unlock(&pi_prov_state.mu)
		pi_provider_env_free(&env, h)
		return
	}
	if pi_prov_state.warmup_th != nil {
		thread.join(pi_prov_state.warmup_th); thread.destroy(pi_prov_state.warmup_th); pi_prov_state.warmup_th = nil
	}
	env_ptr := new(Pi_Provider_Env, h)
	env_ptr^ = env
	pi_prov_state.warmup_running = true
	sync.atomic_store(&pi_prov_state.warmup_stop, false)
	pi_prov_state.warmup_th = thread.create_and_start_with_poly_data(env_ptr, proc(ep: ^Pi_Provider_Env) {
		context.allocator = runtime.heap_allocator()
		defer { pi_provider_env_free(ep, runtime.heap_allocator()); free(ep); free_all(context.temp_allocator) }
		for {
			sync.lock(&pi_prov_state.mu)
			if sync.atomic_load(&pi_prov_state.warmup_stop) || !sync.atomic_exchange(&pi_prov_state.refresh_wanted, false) {
				pi_prov_state.warmup_running = false
				sync.unlock(&pi_prov_state.mu)
				return
			}
			r_m := strings.clone(pi_prov_state.want_rev, context.temp_allocator)
			i_m := strings.clone(pi_prov_state.want_inv, context.temp_allocator)
			sync.unlock(&pi_prov_state.mu)
			if r_m != "" && !sync.atomic_load(&pi_prov_state.warmup_stop) do _, _ = pi_provider_resolve_on_worker(r_m, ep^, true, &pi_prov_state.warmup_stop)
			if i_m != "" && i_m != r_m && !sync.atomic_load(&pi_prov_state.warmup_stop) do _, _ = pi_provider_resolve_on_worker(i_m, ep^, false, &pi_prov_state.warmup_stop)
			free_all(context.temp_allocator)
		}
	})
	sync.unlock(&pi_prov_state.mu)
}

@(private = "package")
pi_provider_stop_warmup :: proc() { sync.atomic_store(&pi_prov_state.warmup_stop, true) }

@(private = "package")
pi_provider_shutdown :: proc() {
	pi_provider_stop_warmup()
	sync.lock(&pi_prov_state.mu)
	th := pi_prov_state.warmup_th
	pi_prov_state.warmup_th = nil
	sync.unlock(&pi_prov_state.mu)
	if th != nil { thread.join(th); thread.destroy(th) }
}

@(private = "package")
pi_provider_reset :: proc() {
	pi_provider_shutdown()
	h := runtime.heap_allocator()
	sync.lock(&pi_prov_state.mu)
	for s in ([5]^string{&pi_prov_state.cache_json, &pi_prov_state.review_model, &pi_prov_state.review_err, &pi_prov_state.want_rev, &pi_prov_state.want_inv}) {
		delete(s^, h); s^ = ""
	}
	sync.atomic_store(&pi_prov_state.refresh_wanted, false)
	sync.atomic_store(&pi_prov_state.force_refresh, false)
	sync.unlock(&pi_prov_state.mu)
}
