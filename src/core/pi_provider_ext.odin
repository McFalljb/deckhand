package core

// Scoped pi extension resolution for Atlas background runs (reviews, synthesis, investigations).
// Passes `--no-extensions --no-skills --no-context-files --no-prompt-templates --no-themes` plus
// at most one `-e <local path>` for the chosen model's provider. Probes run ONLY off the core
// thread (warm-up or review worker) with stripped env + PI_OFFLINE=1.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:hash"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:sync"
import "core:thread"
import "core:time"
import jg "../jsonguard"

PI_PROVIDER_CACHE_VER :: 1
PI_PROVIDER_PREFILTER_CAP :: 512 * 1024

@(private = "package")
pi_provider_probe_timeout: time.Duration = 8 * time.Second
@(private = "package")
pi_provider_refresh_cap: time.Duration = 30 * time.Second

@(private = "package")
Pi_Provider_Env :: struct {
	pi_path, pi_ver, agent_dir, integration_dir, cache_dir, cache_path: string,
	env_vars: []string,
}

@(private = "file")
Pi_Ext_Cand :: struct {
	path:     string,
	filtered: bool,
}

@(private = "file")
Pi_Provider_Cache :: struct {
	version:           int                 `json:"version"`,
	pi_path:           string              `json:"pi_path"`,
	pi_ver:            string              `json:"pi_ver"`,
	agent_dir:         string              `json:"agent_dir"`,
	settings_mtime:    i64                 `json:"settings_mtime"`,
	settings_size:     i64                 `json:"settings_size"`,
	models_mtime:      i64                 `json:"models_mtime"`,
	models_size:       i64                 `json:"models_size"`,
	ext_dir_mtime:     i64                 `json:"ext_dir_mtime"`,
	ext_dir_size:      i64                 `json:"ext_dir_size"`,
	list_hash:         u64                 `json:"list_hash"`,
	baseline_ok:       bool                `json:"baseline_ok"`,
	baseline:          []string            `json:"baseline"`,
	candidates_probed: bool                `json:"candidates_probed"`,
	providers:         map[string][]string `json:"providers"`,
	filtered_paths:    []string            `json:"filtered_paths"`,
	probe_err:         string              `json:"probe_err"`,
}

@(private = "file")
pi_prov_state: struct {
	mu, probe_mu:             sync.Mutex, // mu: core-safe; probe_mu: background workers only
	cache_json:               string,
	review_model, review_err: string,
	want_rev, want_inv:       string,
	refresh_wanted:           bool, // atomic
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

// Collects candidate extension roots from `pi list` (User packages only, run from "/") plus
// top-level entries under `<agent_dir>/extensions/`. Never touches project-level `.pi/`.
@(private = "file")
pi_prov_candidates :: proc(env: Pi_Provider_Env, timeout: time.Duration, stop: ^bool) -> (cands: []Pi_Ext_Cand, list_hash: u64, err: string) {
	ta := context.temp_allocator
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
		return nil, 0, aborted ? "probe cancelled" : "probe timed out"
	}
	if code != 0 do return nil, 0, fmt.tprintf("pi list exited with code %d", code)
	list_hash = hash.fnv64a(transmute([]u8)raw)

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
			cur_filtered = strings.has_suffix(trimmed, "(filtered)")
		}
	}

	if env.agent_dir != "" {
		ext_dir := fmt.tprintf("%s/extensions", env.agent_dir)
		if ents, derr := os.read_all_directory_by_path(ext_dir, ta); derr == nil {
			slice.sort_by(ents, proc(a, b: os.File_Info) -> bool { return a.name < b.name })
			for e in ents {
				if e.name == "" || strings.has_prefix(e.name, ".") || e.name == "node_modules" do continue
				if e.type == .Directory || (e.type == .Regular && pi_prov_is_js(e.name)) {
					add_cand(&out, &seen, e.fullpath, false)
				}
			}
		}
	}
	return out[:], list_hash, ""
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
	raw, code, ran := run_bounded_exit("/", argv[:], timeout, env_vars = env_vars, pgroup = true, stop = stop)
	if !ran {
		aborted := stop != nil && sync.atomic_load(stop)
		return nil, !aborted, aborted ? "probe cancelled" : "probe timed out"
	}
	if code != 0 do return nil, false, fmt.tprintf("pi --list-models exited with code %d", code)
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
	sync.lock(&pi_prov_state.probe_mu)
	defer sync.unlock(&pi_prov_state.probe_mu)

	ta, heap := context.temp_allocator, runtime.heap_allocator()
	_, s_st := path_stat(env.agent_dir != "" ? fmt.tprintf("%s/settings.json", env.agent_dir) : "")
	_, m_st := path_stat(env.agent_dir != "" ? fmt.tprintf("%s/models.json", env.agent_dir) : "")
	_, e_st := path_stat(env.agent_dir != "" ? fmt.tprintf("%s/extensions", env.agent_dir) : "")
	matches :: proc(c: Pi_Provider_Cache, env: Pi_Provider_Env, ss, ms, es: Disk_Stamp) -> bool {
		return c.version == PI_PROVIDER_CACHE_VER && c.pi_path == env.pi_path && c.pi_ver == env.pi_ver && c.agent_dir == env.agent_dir &&
			c.settings_mtime == ss.mtime && c.settings_size == ss.size &&
			c.models_mtime == ms.mtime && c.models_size == ms.size &&
			c.ext_dir_mtime == es.mtime && c.ext_dir_size == es.size
	}

	cache: Pi_Provider_Cache
	have := false
	sync.lock(&pi_prov_state.mu)
	mem_json := strings.clone(pi_prov_state.cache_json, ta)
	sync.unlock(&pi_prov_state.mu)
	if mem_json != "" && jg.unmarshal(transmute([]u8)mem_json, &cache, .JSON, ta) == nil && matches(cache, env, s_st, m_st, e_st) do have = true
	if !have && env.cache_path != "" {
		if txt, ex, rerr := memory_read_text_nofollow(env.cache_path, ta); rerr == "" && ex && txt != "" {
			if jg.unmarshal(transmute([]u8)txt, &cache, .JSON, ta) == nil && matches(cache, env, s_st, m_st, e_st) do have = true
		}
	}

	dirty := false
	deadline := time.tick_add(time.tick_now(), pi_provider_refresh_cap)
	if !have {
		cache = {
			version = PI_PROVIDER_CACHE_VER, pi_path = env.pi_path, pi_ver = env.pi_ver, agent_dir = env.agent_dir,
			settings_mtime = s_st.mtime, settings_size = s_st.size, models_mtime = m_st.mtime, models_size = m_st.size,
			ext_dir_mtime = e_st.mtime, ext_dir_size = e_st.size, providers = make(map[string][]string, 8, ta),
		}
		if bp, _, berr := pi_probe_list_providers(env.pi_path, "", env.env_vars, pi_provider_probe_timeout, stop); berr == "" {
			cache.baseline_ok, cache.baseline = true, bp
		} else {
			cache.probe_err = berr
		}
		dirty = true
	}
	if cache.providers == nil do cache.providers = make(map[string][]string, 8, ta)
	base_set := make(map[string]bool, len(cache.baseline), ta)
	for p in cache.baseline do base_set[p] = true

	// Fast path: built-in / models.json providers never run `pi list` or probe third-party candidates.
	if cache.baseline_ok && !base_set[prov] && !cache.candidates_probed {
		rem := time.tick_diff(time.tick_now(), deadline)
		cands, lhash, lerr := pi_prov_candidates(env, min(pi_provider_probe_timeout, max(rem, 0)), stop)
		if lerr != "" {
			cache.probe_err = lerr
		} else {
			cache.list_hash = lhash
			filts := make([dynamic]string, 0, 4, ta)
			for cand in cands {
				if cand.filtered do append(&filts, cand.path)
				if !pi_cand_has_register_provider(cand.path) do continue
				crem := time.tick_diff(time.tick_now(), deadline)
				if crem <= 0 {
					if cache.probe_err == "" do cache.probe_err = "probe exceeded refresh limit"
					break
				}
				ps, _, pe := pi_probe_list_providers(env.pi_path, cand.path, env.env_vars, min(pi_provider_probe_timeout, crem), stop)
				if pe != "" && cache.probe_err == "" do cache.probe_err = pe
				if pe == "" {
					for p in ps {
						if base_set[p] do continue
						cur := cache.providers[p]
						if !slice.contains(cur, cand.path) {
							nxt := make([]string, len(cur) + 1, ta)
							copy(nxt, cur)
							nxt[len(cur)] = cand.path
							cache.providers[p] = nxt
						}
					}
				}
			}
			cache.filtered_paths, cache.candidates_probed = filts[:], true
		}
		dirty = true
	}

	paths := cache.providers[prov]
	if !cache.baseline_ok {
		err = fmt.aprintf("pi extension probe failed for '%s': %s", prov, cache.probe_err != "" ? cache.probe_err : "baseline failed", allocator = alloc)
	} else if !base_set[prov] {
		if len(paths) == 1 {
			if slice.contains(cache.filtered_paths, paths[0]) {
				err = fmt.aprintf("the pi package that provides '%s' has an extension filter in your pi settings; Atlas can't load part of a package", prov, allocator = alloc)
			} else {
				ext_path = strings.clone(paths[0], alloc)
			}
		} else if len(paths) >= 2 {
			err = fmt.aprintf("%s extensions provide '%s': %s", len(paths) == 2 ? "two" : "multiple", prov, strings.join(paths, ", ", ta), allocator = alloc)
		} else if cache.probe_err != "" {
			err = fmt.aprintf("pi extension probe failed for '%s': %s", prov, cache.probe_err, allocator = alloc)
		} else {
			err = fmt.aprintf("no pi extension provides '%s'", prov, allocator = alloc)
		}
	}

	if cache.baseline_ok && cache.probe_err == "" {
		if jb, merr := json.marshal(cache, {}, ta); merr == nil {
			js := string(jb)
			if dirty && env.cache_dir != "" && env.cache_path != "" {
				if _, derr := memory_ensure_dir_nofollow(env.cache_dir); derr == "" {
					_, _ = memory_write_atomic(env.cache_dir, env.cache_path, js)
				}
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
	delete(pi_prov_state.review_model, h)
	delete(pi_prov_state.review_err, h)
	pi_prov_state.review_model = strings.clone(model, h)
	pi_prov_state.review_err = strings.clone(err_msg, h)
	sync.unlock(&pi_prov_state.mu)
	if changed && platform.wake != nil do platform.wake()
}

@(private = "package")
pi_provider_clear_review_error :: proc() { pi_provider_set_review_status("", "") }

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
		thread.join(pi_prov_state.warmup_th)
		thread.destroy(pi_prov_state.warmup_th)
		pi_prov_state.warmup_th = nil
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
			if r_m != "" && !sync.atomic_load(&pi_prov_state.warmup_stop) {
				_, _ = pi_provider_resolve_on_worker(r_m, ep^, true, &pi_prov_state.warmup_stop)
			}
			if i_m != "" && i_m != r_m && !sync.atomic_load(&pi_prov_state.warmup_stop) {
				_, _ = pi_provider_resolve_on_worker(i_m, ep^, false, &pi_prov_state.warmup_stop)
			}
			free_all(context.temp_allocator)
		}
	})
	sync.unlock(&pi_prov_state.mu)
}

@(private = "package")
pi_provider_shutdown :: proc() {
	sync.atomic_store(&pi_prov_state.warmup_stop, true)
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
		delete(s^, h)
		s^ = ""
	}
	sync.atomic_store(&pi_prov_state.refresh_wanted, false)
	sync.unlock(&pi_prov_state.mu)
}
