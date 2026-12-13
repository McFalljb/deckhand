package core

// Scoped pi extension resolution for Atlas background runs (reviews, synthesis, investigations).
// Passes `--no-extensions --no-skills --no-context-files --no-prompt-templates --no-themes` plus
// at most one `-e <local path>` for the chosen model's provider. Resolves fresh on the run's own
// worker thread with stripped env + PI_OFFLINE=1 (providers from pi's built-ins, Deckhand's
// bundled extensions, or user pi packages from `pi list` only; loose extensions are never loaded).

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:sync"
import "core:time"
import jg "../jsonguard"

@(private = "package")
pi_provider_probe_timeout: time.Duration = 8 * time.Second
@(private = "package")
pi_provider_refresh_cap: time.Duration = 30 * time.Second
@(private = "package")
pi_provider_prefilter_byte_cap: i64 = 4 * 1024 * 1024
@(private = "package")
pi_provider_prefilter_file_cap: int = 1000

@(private = "package")
Pi_Provider_Env :: struct {
	pi_path, agent_dir, integration_dir: string,
	env_vars:                            []string,
}

@(private = "file")
Pi_Ext_Cand :: struct { path: string, filtered: bool }

@(private = "file")
pi_prov_state: struct {
	mu:                       sync.Mutex,
	review_model, review_err: string,
	review_err_ts:            i64, // unix seconds review_err was first set for review_model (0: none)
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
	return {
		pi_path         = strings.clone(job_pi_path(), alloc),
		agent_dir       = strings.clone(pi_agent_dir(), alloc),
		integration_dir = strings.clone(pi_integration_dir(), alloc),
		env_vars        = pi_atlas_stripped_env(nil, alloc),
	}
}

@(private = "package")
pi_provider_env_free :: proc(e: ^Pi_Provider_Env, alloc: runtime.Allocator) {
	for s in ([]string{e.pi_path, e.agent_dir, e.integration_dir}) do delete(s, alloc)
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
	return strings.has_suffix(p, ".ts") || strings.has_suffix(p, ".js")
}

// Reads only `packages` in `<agent_dir>/settings.json` to distinguish real extension filters
// (`extensions` or `autoload` keys) from object entries that only filter prompts/skills.
@(private = "file")
pi_prov_read_pkg_filters :: proc(agent_dir: string) -> (seen, ext_filt: map[string]bool, err: string) {
	ta := context.temp_allocator
	seen = make(map[string]bool, 8, ta)
	ext_filt = make(map[string]bool, 8, ta)
	if agent_dir == "" do return
	spath := fmt.tprintf("%s/settings.json", agent_dir)
	if path_kind(spath) != .File do return
	raw, ok := review_read_text_bounded(spath, 512 * 1024, false)
	if !ok do return seen, ext_filt, "failed to read pi settings.json"
	if strings.trim_space(raw) == "" do return
	v, perr := jg.parse_string(raw, .JSON, true, ta)
	if perr != nil do return seen, ext_filt, "failed to parse pi settings.json"
	root, rok := v.(json.Object)
	if !rok do return
	if pkgs, pok := root["packages"].(json.Array); pok {
		for item in pkgs {
			if s, sok := item.(json.String); sok && s != "" {
				seen[s] = true
			} else if obj, ook := item.(json.Object); ook {
				if src, src_ok := obj["source"].(json.String); src_ok && src != "" {
					seen[src] = true
					if ("extensions" in obj) || ("autoload" in obj) do ext_filt[src] = true
				}
			}
		}
	}
	return
}

// Collects user-level packages from `pi list` (run from "/" so project packages are excluded).
@(private = "file")
pi_prov_candidates :: proc(env: Pi_Provider_Env, timeout: time.Duration, stop: ^bool) -> (cands: []Pi_Ext_Cand, err: string) {
	ta := context.temp_allocator
	pkg_seen, pkg_ext_filt, serr := pi_prov_read_pkg_filters(env.agent_dir)
	if serr != "" do return nil, serr

	raw, code, ran := run_bounded_exit("/", {env.pi_path, "list"}, timeout, env_vars = env.env_vars, pgroup = true, stop = stop)
	if !ran {
		aborted := stop != nil && sync.atomic_load(stop)
		return nil, aborted ? "probe cancelled" : "probe timed out"
	}
	if code != 0 do return nil, fmt.tprintf("pi list exited with code %d", code)

	out := make([dynamic]Pi_Ext_Cand, 0, 16, ta)
	seen := make(map[string]int, 16, ta)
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
			p, _ := filepath.clean(trimmed, ta)
			if !strings.has_prefix(p, "/") do continue
			if k := path_kind(p); k != .File && k != .Dir do continue
			key := fs_real(p)
			if key == "" do key = p
			if idx, exists := seen[key]; exists {
				if cur_filtered do out[idx].filtered = true
				continue
			}
			seen[key] = len(out)
			append(&out, Pi_Ext_Cand{path = p, filtered = cur_filtered})
		} else if strings.has_prefix(line, "  ") {
			is_filt := strings.has_suffix(trimmed, " (filtered)")
			src := is_filt ? strings.trim_space(trimmed[:len(trimmed)-len(" (filtered)")]) : trimmed
			cur_filtered = is_filt && (!pkg_seen[src] || pkg_ext_filt[src])
		}
	}
	return out[:], ""
}

// Scans `.ts`/`.js` files under a package for `registerProvider`. Returns `complete = false` if a
// file exceeds the byte cap, the package exceeds the file/depth cap, or a file cannot be read.
@(private = "file")
pi_cand_has_register_provider :: proc(entry: string, depth := 0, left: ^int = nil) -> (found, complete: bool) {
	if depth > 8 do return false, false
	k, st := path_stat(entry)
	if k == .File {
		if st.size == 0 do return false, true
		txt, ok := review_read_text_bounded(entry, pi_provider_prefilter_byte_cap, false)
		if !ok do return false, false
		if strings.contains(txt, "registerProvider") do return true, true
		return false, st.size <= pi_provider_prefilter_byte_cap
	}
	if k != .Dir do return false, true
	lim := pi_provider_prefilter_file_cap
	rem := left != nil ? left : &lim
	ents, err := os.read_all_directory_by_path(entry, context.temp_allocator)
	if err != nil do return false, false
	slice.sort_by(ents, proc(a, b: os.File_Info) -> bool { return a.name < b.name })
	all_ok := true
	for e in ents {
		if e.name == "" || strings.has_prefix(e.name, ".") || e.name == "node_modules" || e.name == "test" || e.name == "tests" do continue
		if e.type == .Regular && pi_prov_is_js(e.name) {
			if rem^ <= 0 do return false, false
			rem^ -= 1
			f, c := pi_cand_has_register_provider(e.fullpath, depth + 1, rem)
			if f do return true, true
			if !c do all_ok = false
		} else if e.type == .Directory {
			f, c := pi_cand_has_register_provider(e.fullpath, depth + 1, rem)
			if f do return true, true
			if !c do all_ok = false
		}
	}
	return false, all_ok
}

// Text-only depth-1 hint scan of `<agent_dir>/extensions/` run only on a no-package refusal.
// Never executes anything; only names a loose extension that may provide the missing provider.
@(private = "file")
pi_loose_ext_hint :: proc(agent_dir, prov: string) -> string {
	if agent_dir == "" || prov == "" do return ""
	ents, err := os.read_all_directory_by_path(fmt.tprintf("%s/extensions", agent_dir), context.temp_allocator)
	if err != nil do return ""
	slice.sort_by(ents, proc(a, b: os.File_Info) -> bool { return a.name < b.name })
	for e in ents {
		if e.name == "" || strings.has_prefix(e.name, ".") || e.name == "node_modules" do continue
		p := ""
		if e.type == .Regular && pi_prov_is_js(e.name) do p = e.fullpath
		else if e.type == .Directory {
			for idx in ([]string{"index.ts", "index.js"}) {
				if q := fmt.tprintf("%s/%s", e.fullpath, idx); path_kind(q) == .File { p = q; break }
			}
		}
		if p != "" {
			if txt, ok := review_read_text_bounded(p, 64 * 1024, true); ok && strings.contains(txt, "registerProvider") && strings.contains(txt, prov) {
				return e.name
			}
		}
	}
	return ""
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
	// 1. Deckhand's bundled manifest (antigravity, antigravity-*).
	if st := pi_provider_static_ext(env.integration_dir, prov, alloc); st != "" {
		if is_review do pi_provider_set_review_status(model, "")
		return st, ""
	}
	if stop != nil && sync.atomic_load(stop) do return "", "probe cancelled"

	ta := context.temp_allocator
	deadline := time.tick_add(time.tick_now(), pi_provider_refresh_cap)
	// 2. Baseline `pi --no-extensions --list-models`; built-in / models.json providers need no `-e`.
	bp, _, berr := pi_probe_list_providers(env.pi_path, "", env.env_vars, pi_provider_probe_timeout, stop)
	if stop != nil && sync.atomic_load(stop) do return "", "probe cancelled"
	if berr != "" {
		err = fmt.aprintf("pi extension probe failed for '%s': %s", prov, berr, allocator = alloc)
		if is_review do pi_provider_set_review_status(model, err)
		return "", err
	}
	base_set := make(map[string]bool, len(bp), ta)
	for p in bp do base_set[p] = true
	if base_set[prov] {
		if is_review do pi_provider_set_review_status(model, "")
		return "", ""
	}

	// 3. Candidates are user pi packages from `pi list` only.
	rem := time.tick_diff(time.tick_now(), deadline)
	cands, cerr := pi_prov_candidates(env, min(pi_provider_probe_timeout, max(rem, 0)), stop)
	if stop != nil && sync.atomic_load(stop) do return "", "probe cancelled"
	if cerr != "" {
		err = fmt.aprintf("pi extension probe failed for '%s': %s", prov, cerr, allocator = alloc)
		if is_review do pi_provider_set_review_status(model, err)
		return "", err
	}

	// 4 & 5. Pre-filter, refuse filtered or unscannable packages, and probe matching packages serially.
	hits := make([dynamic]string, 0, 2, ta)
	for cand in cands {
		if stop != nil && sync.atomic_load(stop) do return "", "probe cancelled"
		found, complete := pi_cand_has_register_provider(cand.path)
		if !complete {
			err = fmt.aprintf("could not scan pi package %s (size or file limit exceeded)", cand.path, allocator = alloc)
			break
		}
		if !found do continue
		if cand.filtered {
			err = fmt.aprintf("the pi package %s has an extension filter in your pi settings; Atlas can't load part of a package", cand.path, allocator = alloc)
			break
		}
		crem := time.tick_diff(time.tick_now(), deadline)
		if crem <= 0 {
			err = fmt.aprintf("pi extension probe failed for '%s': package %s not probed (refresh limit reached)", prov, cand.path, allocator = alloc)
			break
		}
		ps, _, pe := pi_probe_list_providers(env.pi_path, cand.path, env.env_vars, min(pi_provider_probe_timeout, crem), stop)
		if stop != nil && sync.atomic_load(stop) do return "", "probe cancelled"
		if pe != "" {
			err = fmt.aprintf("pi extension probe failed for '%s': package %s failed (%s)", prov, cand.path, pe, allocator = alloc)
			break
		}
		for p in ps {
			if !base_set[p] && p == prov && !slice.contains(hits[:], cand.path) do append(&hits, cand.path)
		}
	}

	// 6. Decide: exactly one hit loads; two or more or zero refuses.
	if err == "" {
		if len(hits) == 1 {
			ext_path = strings.clone(hits[0], alloc)
		} else if len(hits) >= 2 {
			err = fmt.aprintf("%s pi packages provide '%s': %s", len(hits) == 2 ? "two" : "multiple", prov, strings.join(hits[:], ", ", ta), allocator = alloc)
		} else if hint := pi_loose_ext_hint(env.agent_dir, prov); hint != "" {
			err = fmt.aprintf("No pi package provides '%s'. Atlas only loads providers installed as pi packages (`pi install <path>`); '%s' may provide it.", prov, hint, allocator = alloc)
		} else {
			err = fmt.aprintf("No pi package provides '%s'. Atlas only loads providers installed as pi packages (`pi install <path>`).", prov, allocator = alloc)
		}
	}
	if is_review && (stop == nil || !sync.atomic_load(stop)) do pi_provider_set_review_status(model, err)
	return ext_path, err
}

@(private = "package")
pi_provider_set_review_status :: proc(model, err_msg: string) {
	h := runtime.heap_allocator()
	sync.lock(&pi_prov_state.mu)
	changed := pi_prov_state.review_model != model || pi_prov_state.review_err != err_msg
	// since when: kept while the same model stays refused, whatever the message says now
	if err_msg == "" do pi_prov_state.review_err_ts = 0
	else if pi_prov_state.review_model != model || pi_prov_state.review_err == "" do pi_prov_state.review_err_ts = time.time_to_unix(time.now())
	delete(pi_prov_state.review_model, h); delete(pi_prov_state.review_err, h)
	pi_prov_state.review_model, pi_prov_state.review_err = strings.clone(model, h), strings.clone(err_msg, h)
	sync.unlock(&pi_prov_state.mu)
	if changed && platform.wake != nil do platform.wake()
}

@(private = "package")
pi_provider_clear_review_error :: proc() { pi_provider_set_review_status("", "") }

@(private = "package")
pi_provider_review_error_cached :: proc(alloc := context.temp_allocator) -> (msg: string, since_ts: i64) {
	rm := review_effective_model()
	im := investigator_effective_model()
	if rm == "" && im == "" do return "", 0
	sync.lock(&pi_prov_state.mu)
	defer sync.unlock(&pi_prov_state.mu)
	if pi_prov_state.review_err != "" && ((rm != "" && pi_prov_state.review_model == rm) || (im != "" && pi_prov_state.review_model == im)) {
		return fmt.aprintf("Atlas paused: %s", pi_prov_state.review_err, allocator = alloc), pi_prov_state.review_err_ts
	}
	return "", 0
}

@(private = "package")
pi_provider_reset :: proc() {
	h := runtime.heap_allocator()
	sync.lock(&pi_prov_state.mu)
	delete(pi_prov_state.review_model, h); pi_prov_state.review_model = ""
	delete(pi_prov_state.review_err, h); pi_prov_state.review_err = ""
	pi_prov_state.review_err_ts = 0
	sync.unlock(&pi_prov_state.mu)
}
