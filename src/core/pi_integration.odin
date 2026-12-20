package core

// Deckhand's pi integration (integrations/pi, docs/HARNESSES.md): pi extensions Deckhand ships
// in the app and loads into every pi tab with `pi -e <path>`, as it loads its Claude Code plugin
// with --plugin-dir. Nothing is written to pi's settings.
//
//   - Where: DECKHAND_PI_INTEGRATION (test mode only: scenes), else the bundle's Contents/Resources/pi (Deckhand Core.app's: Resources/integrations/pi), else
//     pi next to the binary (a bare build). It must hold extensions.json.
//   - The path a pi tab gets (pi_integration_launch_of): an installed core runs from
//     <data>/core/<version>-<sha12>/ (core_versions.odin). When `current` points at that version,
//     pi tabs get the same folder through the link, <data>/core/current/…, for every -e, Atlas's
//     --skill and DECKHAND_PI_DIR (what the integration hands its subagents and reads
//     later, lib/integration-dir.ts). pi keeps an -e path as given and reads it again on /reload
//     (it imports the file's realpath, so import.meta.url names the version folder: hence the
//     variable). After an update such a tab takes the new version's integration with /reload,
//     keeping its conversation (holder_adopt: the reload bar, "Deckhand updated — Reload N idle
//     tabs"). A core reached through `previous` (Use previous core), a bare or development build
//     and the test-mode folder give the folder itself, as before. Each pi tab records which it got
//     (Tab_Reload.origin, .build; Held_Start's in tokens.json): a version folder's tab keeps that
//     version installed while it runs (core_collect_keep) and, once that version is not the
//     running core's, is offered a restart ("on an older Deckhand version").
//   - What: extensions.json lists the extensions in load order, each required or optional. Every
//     pi start (start_pi: new tabs, chats, Atlas, restores, restarts) gets one `-e
//     <dir>/extensions/<name>` per required one and per optional one turned on (pi_extension_on:
//     the user's choice in the Settings tab's "pi extensions" group, Set_Pi_Extension, else the
//     manifest's `default`). Jobs run `pi --mode json` and get none: the required parts are inert
//     there (each starts only in the interactive TUI) and the optional ones are the user's choice
//     for tabs. Two exceptions: the optional `memory` (pi_job_memory_args), and for an `access:
//     full` run the required `desk` with the deckhand-desk skill (pi_job_desk_args,
//     jobs_control.odin), which then starts in JSON mode too (DECKHAND_JOB set).
//   - Optional extensions: guardrails, shell, agents, model-rules, memory, action-items. A choice
//     applies at a tab's next start: each pi tab records which it started with (Tab.reload.extras,
//     pi_integration_extras), and one that differs from the choices now is outdated for the
//     restart bar (reload_outdated, ui_reload.odin: "pi extensions changed — Restart N idle tabs").
//   - Atlas also gets `--skill <dir>/skills/deckhand-desk` (pi_integration_atlas_args): Deckhand's
//     desk skill, which the Atlas prompt names. pi 1.5.0 lists --skill paths after the user's and
//     packages' skills (resource-loader.js mergePaths(..., additionalSkillPaths)) and keeps the
//     first skill of a name, so it has a name of its own.
//   - Namespace: a pi tab's environment carries DECKHAND_SOCKET, DECKHAND_TOKEN and
//     DECKHAND_SHOTS_DIR (Atlas: also DECKHAND_CONTROL_TOKEN), never the old PI_DESK_SOCKET,
//     PI_DESK_TOKEN or PI_DESK_CONTROL_TOKEN (socket_pi_env).
//   - Minimum pi: PI_MIN_VERSION. A pi known (state.reload.pi_version, read from its package
//     on disk, never run; before a pi tab ran and it was probed, pi as new tabs find it by stat:
//     pi_version_known) to be older gets no -e; its tabs get a bar saying so (ui_claude.odin's
//     status bar), and so does the setup sheet. Unknown: loaded.

import "base:runtime"
import "core:encoding/json"
import jg "../jsonguard"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:time"

PI_MIN_VERSION :: "1.4.0" // `-e` and the extension API the integration uses (docs/HARNESSES.md)
PI_UPDATE_COMMAND :: "pi " + PI_SELF_UPDATE_ARGS // the checklist's (harness_manifest.odin), for the pi on PATH

// Tests: the integration's folder instead of the bundle's.
pi_integration_override: string
// Tests: whether an optional extension is turned on, instead of pi_extension_on.
pi_integration_optional_on: proc(name: string) -> bool

// The user's choice for one optional extension (Settings.pi_extensions).
Pi_Extension_Choice :: struct {
	name: string,
	on:   bool,
}

// An optional extension of the manifest, for the Settings tab (temp-allocated strings).
Pi_Optional_Extension :: struct {
	name, does: string,
	default_on: bool,
	on:         bool, // turned on now (pi_extension_on)
}

// Set_Pi_Extension: turn one of the integration's optional extensions on or off for the pi tabs
// started from now on (user-only: what loads into every pi, guardrails among them).
Set_Pi_Extension :: struct {
	name: string,
	on:   bool,
}

// The skill Atlas gets (pi_integration_atlas_args); the Atlas prompt names it.
PI_ATLAS_SKILL :: "deckhand-desk"

// The variable that tells a pi tab's integration the folder it was given (lib/integration-dir.ts).
PI_DIR_ENV :: "DECKHAND_PI_DIR"

// Where a pi tab loaded the integration from (Tab_Reload.origin, Held_Start.origin in tokens.json).
Pi_Origin :: enum u8 {
	Unknown, // no record: adopted from a core older than the record (an installed version's folder, most likely)
	Other, // not an installed core's (a bare or development build, the test-mode folder), or none
	Version, // <data>/core/<version>-<sha12>/… itself (a core reached through previous, or not current)
	Link, // <data>/core/current/…: its /reload loads the version current points at then
}

PI_ORIGIN_NAMES := [Pi_Origin]string {
	.Unknown = "",
	.Other   = "other",
	.Version = "version",
	.Link    = "link",
}

// The build in an install dir's name (core_key's "<version>-<sha12>"): its sha12 as a number.
core_key_build :: proc(key: string) -> (build: u64, ok: bool) {
	if len(key) < 14 || key[len(key) - 13] != '-' do return 0, false
	for c in key[len(key) - 12:] do if !(c >= '0' && c <= '9' || c >= 'a' && c <= 'f') do return 0, false
	build, ok = strconv.parse_u64_of_base(key[len(key) - 12:], 16)
	return build, ok && build != 0
}

// The folder pi tabs get for the integration in dir (the running core's): through
// <data>/core/current when dir is inside the installed version current points at (Link), dir
// itself inside another installed version (Version) or anywhere else (Other). build: the version's
// (core_key_build). Pure but for reading the links. Temp.
pi_integration_link_of :: proc(dir: string) -> (out: string, origin: Pi_Origin, build: u64) {
	d := dir
	for _ in 0 ..< 12 {
		parent := filepath.dir(d)
		if parent == d || len(parent) >= len(d) || !strings.has_prefix(dir, d) do break
		if filepath.base(parent) == CORE_VERSIONS_DIR {
			name := filepath.base(d)
			cur := core_link_read(parent, CORE_CURRENT)
			if name == CORE_CURRENT {
				if b, ok := core_key_build(cur); ok do return dir, .Link, b
			} else if b, ok := core_key_build(name); ok {
				if cur == name do return fmt.tprintf("%s/%s%s", parent, CORE_CURRENT, dir[len(d):]), .Link, b
				return dir, .Version, b
			}
		}
		d = parent
	}
	return dir, .Other, 0
}

// The folder pi tabs started now get for the integration in dir (pi_integration_dir()), and where
// it is (pi_integration_given). Temp.
pi_integration_launch_of :: proc(dir: string) -> (out: string, origin: Pi_Origin, build: u64) {
	return pi_integration_given(dir, pi_integration_from_env(test_mode()))
}

// pi_integration_link_of, but the test-mode folder (test_dir: DECKHAND_PI_INTEGRATION's) is given
// as it is. Temp.
pi_integration_given :: proc(dir, test_dir: string) -> (out: string, origin: Pi_Origin, build: u64) {
	if dir == "" do return "", .Other, 0
	if test_dir != "" && test_dir == dir do return dir, .Other, 0
	return pi_integration_link_of(dir)
}

// The integration's folder for one pi start, read once (pi_launch_now): the core's own (dir), the
// one the start passes (given: its -e, Atlas's --skill, DECKHAND_PI_DIR) and where that is. A
// start never reads `current` twice, so its arguments and its record agree.
Pi_Launch :: struct {
	dir, given: string,
	origin:     Pi_Origin,
	build:      u64,
}

// The folder a pi start uses now (pi_integration_launch_of of pi_integration_dir()). Temp.
pi_launch_now :: proc() -> Pi_Launch {
	dir := pi_integration_dir()
	given, origin, build := pi_integration_launch_of(dir)
	return {dir = dir, given = given, origin = origin, build = build}
}

// What a pi tab records when it starts (start_pi, restarts): the optional extensions, the
// integration's content stamp, the -e list (pi_integration_names) and where it loads it from (l:
// the folder its start used). Nothing outdated about it.
pi_reload_record_start :: proc(tab: ^Tab, l: Pi_Launch) {
	tab.reload.extras = pi_integration_extras() // which optional ones: a later change offers a restart (reload_outdated)
	tab.reload.integration = pi_integration_stamp()
	tab.reload.names = pi_integration_names()
	tab.reload.integration_stale = false
	tab.reload.origin, tab.reload.build = l.origin, l.build
}

// What an adopted pi tab needs (holder_adopt), from its start record and what a pi tab started now
// gets: reload, when it loads through core/current, current is this core's version and the
// integration's content changed (pi's /reload takes the new one); stale (a restart), when it runs
// another integration's content, or from a version folder a start now would not use (an older
// Deckhand version's), or from an unknown folder while this core is an installed one, or through
// core/current while this core is not current's (its /reload and its children would load
// current's, another core's), or with another -e list than a start now passes (now_names: a
// /reload re-reads the paths it started with, so a renamed, added or dropped extension needs a
// restart; 0 in an older record: not known). Pure.
pi_adopt_needs :: proc(saved: Held_Start, now_origin: Pi_Origin, now_build, now_stamp: u64, now_names: u64 = 0) -> (reload, stale: bool) {
	changed := now_stamp != 0 && saved.integration != now_stamp
	if saved.names != 0 && now_names != 0 && saved.names != now_names do return false, true
	switch saved.origin {
	case .Link:
		if now_origin == .Link do return changed, false
		return false, true // this core is not current's: a restart gives it this core's folder
	case .Version:
		return false, changed || now_origin == .Link || (now_origin == .Version && now_build != saved.build)
	case .Unknown:
		return false, changed || now_origin == .Link || now_origin == .Version
	case .Other:
		return false, changed
	}
	return false, changed
}

@(private = "file")
Pi_Extension :: struct {
	name:       string,
	required:   bool,
	default_on: bool, // optional ones: on until the user chooses
	does:       string,
}

Pi_Bundled_Prompt :: struct {
	name:     string,
	fullpath: string,
}

@(private = "file")
manifest_dir: string // the folder the cached manifest came from ("" = none read)
@(private = "file")
manifest: [dynamic]Pi_Extension
@(private = "file")
bundled_prompts_dir: string // cached <dir>/prompts folder ("" = not loaded)
@(private = "file")
bundled_prompts: [dynamic]Pi_Bundled_Prompt
@(private = "file")
manifest_stamp: u64 // non-zero content digest of manifest_dir (0 = not hashed yet: pi_integration_stamp)
@(private = "file")
pi_optional_present: u64 // manifest bits observed by the launch list or the UI inventory
@(private = "file")
pi_inventory_too_old: bool // until the running pi version probe answers

// Tests: read the manifest again.
pi_integration_forget :: proc() {
	for e in manifest {
		delete(e.name)
		delete(e.does)
	}
	clear(&manifest)
	delete(manifest_dir)
	manifest_dir = ""
	for bp in bundled_prompts {
		delete(bp.name, runtime.heap_allocator())
		delete(bp.fullpath, runtime.heap_allocator())
	}
	delete(bundled_prompts)
	bundled_prompts = nil
	delete(bundled_prompts_dir, runtime.heap_allocator())
	bundled_prompts_dir = ""
	manifest_stamp = 0
	pi_optional_present, pi_inventory_too_old = 0, false
}

// The integration's folder ("" = not in this build). Temp-allocated.
pi_integration_dir :: proc() -> string {
	ok :: proc(p: string) -> bool {return path_kind(fmt.tprintf("%s/extensions.json", p)) == .File}
	if pi_integration_override != "" do return ok(pi_integration_override) ? pi_integration_override : ""
	// unit tests: only the override (the test binary in build/ would find build/pi)
	when ODIN_TEST do return ""
	if p := pi_integration_from_env(test_mode()); p != "" do return p
	exe := executable_path()
	if exe == "" do return ""
	dir := filepath.dir(exe)
	for c in ([]string{"../Resources/pi", "../Resources/integrations/pi", "pi"}) { // Deckhand.app, Deckhand Core.app (a separate core), a bare build
		p, _ := filepath.join({dir, c}, context.temp_allocator)
		if ok(p) do return p
	}
	return ""
}

// DECKHAND_PI_INTEGRATION's folder: in test mode only, absolute, holding extensions.json; else "".
// Test mode (DECKHAND_SCRIPT) is switched on by the environment too, so this is the same trust
// boundary as DECKHAND_CMD (the command a pi tab runs): whoever sets Deckhand's environment.
pi_integration_from_env :: proc(test: bool) -> string {
	if !test do return ""
	p := hook_env(.Pi_Integration)
	if p == "" || !filepath.is_abs(p) || path_kind(fmt.tprintf("%s/extensions.json", p)) != .File do return ""
	return p
}

// pi is known to be older than PI_MIN_VERSION (unknown or unparsable: false).
pi_too_old :: proc() -> bool {return pi_version_below(pi_version_known())}

// pi's version: during a start, that of the binary the start runs (pi_start_bin); else the probed
// one (reload.odin: once a pi tab runs), else, before that, pi as new tabs find it (harness_path:
// the tabs' PATH, pi's managed install, nvm's and fnm's folders, then what the login shell named),
// its package read by stat, never run; looked at again after PI_VERSION_GUESS_EVERY while frames
// are drawn. "" = unknown, and while DECKHAND_CMD replaces pi.
pi_version_known :: proc() -> string {
	if pi_start_bin != "" {
		if v := harness_version_of(.Pi, pi_start_bin); v != "" do return v
	}
	if v := state.reload.pi_version; v != "" do return v
	if hook_env(.Cmd) != "" do return "" // as probe_again: pi is replaced
	@(static) guess: struct {
		at:      time.Tick,
		version: string,
	}
	if app_frames_called != 0 && guess.at != {} && time.tick_since(guess.at) < PI_VERSION_GUESS_EVERY do return guess.version
	v := harness_version_of(.Pi, harness_path(.Pi))
	if app_frames_called == 0 do return v // unit tests draw no frames: no cache
	delete(guess.version, runtime.heap_allocator())
	guess = {at = time.tick_now(), version = strings.clone(v, runtime.heap_allocator())}
	return guess.version
}

PI_VERSION_GUESS_EVERY :: 10 * time.Second

@(private = "file")
pi_version_below :: proc(v: string) -> bool {
	have, ok := semver_parse(v)
	if !ok do return false
	min, _ := semver_parse(PI_MIN_VERSION)
	return semver_less(have, min)
}

// The manifest of the integration in `dir` (read once per folder; a gather's miss: again next time,
// fsnap.odin). pi_reload_extras reads it without touching the disk.
@(private = "file")
manifest_load :: proc(dir: string) {
	if dir != manifest_dir {
		r := path_read(fmt.tprintf("%s/extensions.json", dir), false, FSNAP_READ_MAX)
		if fsnap_reading && r.errno == .EAGAIN do return
		pi_integration_forget()
		manifest_dir = strings.clone(dir)
		if r.read_ok {
			data := transmute([]u8)r.text
			Raw :: struct {
				extensions: []struct {
					name:       string,
					required:   bool,
					default_on: bool `json:"default"`,
					does:       string,
				},
			}
			raw: Raw
			if jg.unmarshal(data, &raw, .JSON, context.temp_allocator) == nil {
				for e in raw.extensions do append(&manifest, Pi_Extension{name = strings.clone(e.name), required = e.required, default_on = e.default_on, does = strings.clone(e.does)})
			} else do log_ln("Deckhand: the pi integration's extensions.json is not valid JSON")
		}
	}
}

// Bundled prompt files in <pi_integration>/prompts (cached per integration folder; a gather's
// miss is never latched: fsnap.odin). Temp-allocated copies.
pi_integration_bundled_prompts :: proc(allocator := context.temp_allocator) -> []Pi_Bundled_Prompt {
	dir := pi_integration_dir()
	if dir == "" do return nil
	pdir := fmt.tprintf("%s/prompts", dir)
	if pdir != bundled_prompts_dir {
		misses := fsnap_misses()
		entries, ok := fsnap_list(pdir, context.temp_allocator)
		if fsnap_reading && fsnap_misses() != misses do return nil
		heap := runtime.heap_allocator()
		for bp in bundled_prompts {
			delete(bp.name, heap)
			delete(bp.fullpath, heap)
		}
		clear(&bundled_prompts)
		if bundled_prompts.allocator.procedure == nil do bundled_prompts.allocator = heap
		delete(bundled_prompts_dir, heap)
		bundled_prompts_dir = strings.clone(pdir, heap)
		if ok {
			for entry in entries {
				if entry.type != .Regular || !strings.has_suffix(entry.name, ".md") || strings.has_prefix(entry.name, ".") do continue
				name := strings.trim_suffix(entry.name, ".md")
				if settings_credential_name(entry.fullpath) do continue
				append(&bundled_prompts, Pi_Bundled_Prompt{name = strings.clone(name, heap), fullpath = strings.clone(entry.fullpath, heap)})
			}
		}
	}
	out := make([]Pi_Bundled_Prompt, len(bundled_prompts), allocator)
	for bp, i in bundled_prompts {
		out[i] = {name = strings.clone(bp.name, allocator), fullpath = strings.clone(bp.fullpath, allocator)}
	}
	return out
}

// A manifest name that is a plain folder name.
@(private = "file")
plain_name :: proc(name: string) -> bool {
	return name != "" && name != "." && name != ".." && !strings.contains_any(name, "/\\")
}

// Whether an optional extension is turned on: the user's choice, else the manifest's default.
pi_extension_on :: proc(name: string, default_on: Maybe(bool) = nil) -> bool {
	if pi_integration_optional_on != nil do return pi_integration_optional_on(name)
	for c in state.settings.pi_extensions do if c.name == name do return c.on
	if on, known := default_on.?; known do return on
	if dir := pi_integration_dir(); dir != "" {
		manifest_load(dir)
		for e in manifest do if e.name == name && !e.required do return e.default_on
	}
	return false
}

// The arguments every pi start gets before its own: `-e <dir>/extensions/<name>` per extension
// to load, in the manifest's order. None without the integration or on a pi known to be too old.
// A name that is not a plain folder name, or whose folder is missing, is left out. Temp-allocated.
pi_integration_args :: proc() -> []string {
	return pi_integration_args_for(pi_launch_now())
}

// pi_integration_args through the folder l of one start (start_pi). Temp.
pi_integration_args_for :: proc(l: Pi_Launch) -> []string {
	args, _, _ := integration_load_list(l.dir, l.given)
	return args
}

// Scheduled jobs load only the optional `memory` extension when enabled (no interactive TUI
// extensions): gives jobs the frozen USER.md/MEMORY.md snapshot (the core's for a full run, the
// notes root's files otherwise) and, where the run's tools allow, the memory_* tools.
pi_job_memory_args :: proc(tools: ^Catalog_Launch = nil) -> []string {
	if pi_too_old() || !pi_launch_extension_on("memory", tools) do return nil
	l := pi_launch_now()
	if l.dir == "" || path_kind(fmt.tprintf("%s/extensions/memory", l.dir)) != .Dir do return nil
	out := make([]string, 2, context.temp_allocator)
	out[0] = "-e"
	out[1] = fmt.tprintf("%s/extensions/memory", l.given)
	return out
}

// An `access: full` job run's Deckhand control (jobs_control.odin): `-e <dir>/extensions/desk`
// (it starts in JSON mode when DECKHAND_JOB is set) and the deckhand-desk skill, as Atlas gets it.
// None without the integration, its desk extension, or on a pi too old. Temp-allocated.
pi_job_desk_args :: proc() -> []string {
	if pi_too_old() do return nil
	l := pi_launch_now() // both through the same folder (core/current when that is this core's)
	if l.dir == "" || path_kind(fmt.tprintf("%s/extensions/desk", l.dir)) != .Dir do return nil
	out := make([dynamic]string, context.temp_allocator)
	append(&out, "-e", fmt.tprintf("%s/extensions/desk", l.given))
	append(&out, ..pi_integration_atlas_args_for(l))
	return out[:]
}

// Which optional extensions a pi start loads now: bit i = the manifest's entry i (the same choices
// as pi_integration_args). A pi tab keeps the value it started with (Tab.reload.extras).
pi_integration_extras :: proc() -> u64 {
	_, extras, _ := integration_load_list(pi_integration_dir(), "")
	return extras
}

// The extensions a pi start passes now, by name in order: a non-zero digest (Tab.reload.names,
// Held_Start.names). pi's /reload loads the -e paths a process started with again, so a tab whose
// list differs from this needs a restart, not a reload (pi_adopt_needs).
pi_integration_names :: proc(tools: ^Catalog_Launch = nil) -> u64 {
	_, _, names := integration_load_list(pi_integration_dir(), "", tools)
	return names
}

// Non-zero FNV-1a content digest of the bundled pi integration folder this core runs with
// (0 when none). Hashing runtime file contents (not the path) catches in-place Deckhand.app
// updates and avoids false restarts across core upgrades that did not change integrations/pi.
// Recorded per held pi tab in tokens.json so a core adopting tabs across a handover detects
// tabs still running a different bundled integration and offers Restart.
pi_integration_stamp :: proc() -> u64 {
	dir := pi_integration_dir()
	if dir == "" do return 0
	manifest_load(dir)
	if manifest_stamp == 0 do manifest_stamp = integration_content_stamp(dir) // never for the views
	return manifest_stamp
}

@(private = "file")
fnv1a_bytes :: proc(h: ^u64, data: []u8) {
	v := h^
	for b in data {
		v ~= u64(b)
		v *= 1099511628211
	}
	h^ = v
}

@(private = "file")
fnv1a_file :: proc(h: ^u64, rel, full: string) {
	data, err := fsio_read_bytes(full, {max_bytes = 4 << 20}, context.allocator)
	if err != .None do return
	defer delete(data)
	fnv1a_bytes(h, transmute([]u8)rel)
	sep := [1]u8{0}
	fnv1a_bytes(h, sep[:])
	fnv1a_bytes(h, data)
	fnv1a_bytes(h, sep[:])
}

@(private = "file")
fnv1a_tree :: proc(h: ^u64, root, rel_dir: string, depth: int) {
	if depth > 8 do return
	full_dir := fmt.tprintf("%s/%s", root, rel_dir)
	entries, err := os.read_all_directory_by_path(fio(full_dir), context.allocator)
	if err != nil do return
	defer os.file_info_slice_delete(entries, context.allocator)
	names := make([dynamic]string, 0, len(entries), context.allocator)
	defer delete(names)
	for e in entries {
		if e.name == "" || strings.has_prefix(e.name, ".") || e.name == "node_modules" || e.name == "test" do continue
		append(&names, e.name)
	}
	slice.sort(names[:])
	for name in names {
		rel := fmt.tprintf("%s/%s", rel_dir, name)
		full := fmt.tprintf("%s/%s", root, rel)
		switch path_kind(full) {
		case .File: fnv1a_file(h, rel, full)
		case .Dir:  fnv1a_tree(h, root, rel, depth + 1)
		case .Missing, .Other:
		}
	}
}

@(private = "file")
integration_content_stamp :: proc(dir: string) -> u64 {
	h: u64 = 14695981039346656037
	fnv1a_file(&h, "extensions.json", fmt.tprintf("%s/extensions.json", dir))
	for sub in ([]string{"extensions", "lib", "skills"}) {
		fnv1a_tree(&h, dir, sub, 0)
	}
	return h == 0 ? 1 : h
}

// A broken catalog must not drop guardrails or silently undo Settings.
@(private = "file")
pi_launch_extension_on :: proc(name: string, tools: ^Catalog_Launch) -> bool {
	if tools == nil || tools.failed do return pi_extension_on(name)
	return !catalog_omits(tools, fmt.tprintf("extension:%s", name))
}

// The extensions of the integration in dir a pi start loads: the -e arguments through given (the
// folder the start passes; "" = none wanted), the optional ones' bits, and the names' digest.
@(private = "package")
integration_load_list :: proc(dir, given: string, tools: ^Catalog_Launch = nil) -> (args: []string, extras: u64, names: u64) {
	h: u64 = 14695981039346656037
	pi_optional_present = 0
	if dir == "" do return nil, 0, h
	manifest_load(dir)
	pi_inventory_too_old = pi_too_old()
	out := make([dynamic]string, context.temp_allocator)
	sep := [1]u8{0}
	for e, i in manifest {
		if !plain_name(e.name) do continue
		if path_kind(fmt.tprintf("%s/extensions/%s", dir, e.name)) != .Dir do continue
		if !e.required && i < 64 do pi_optional_present |= 1 << u64(i)
		if pi_inventory_too_old || !e.required && !pi_launch_extension_on(e.name, tools) do continue
		if given != "" do append(&out, "-e", fmt.tprintf("%s/extensions/%s", given, e.name))
		if !e.required && i < 64 do extras |= 1 << u64(i)
		fnv1a_bytes(&h, transmute([]u8)e.name)
		fnv1a_bytes(&h, sep[:])
	}
	return out[:], extras, h == 0 ? 1 : h
}

// The launch list and the window's existing inventory (whenever the file
// snapshot moves) already check the folders. Combine those bits with live
// choices and the version probe; even a cold restart bar never touches disk.
pi_reload_extras :: proc() -> (extras: u64) {
	if replica_cp_fed do return replica_cp.pi_extras // a window's: the core's (it reads no manifest itself)
	v := state.reload.pi_version
	if v == "" ? pi_inventory_too_old : pi_version_below(v) do return 0
	for e, i in manifest {
		if i >= 64 do break
		bit := u64(1) << u64(i)
		if pi_optional_present & bit == 0 do continue
		if pi_extension_on(e.name, e.default_on) do extras |= bit
	}
	return
}

// The manifest's optional extensions, in its order, for the Settings tab (none without the
// integration in this build). Temp-allocated.
pi_integration_optional :: proc(inventory_version: Maybe(string) = nil) -> []Pi_Optional_Extension {
	pi_optional_present = 0
	dir := pi_integration_dir()
	if dir == "" do return nil
	manifest_load(dir)
	if v, known := inventory_version.?; known do pi_inventory_too_old = pi_version_below(v)
	out := make([dynamic]Pi_Optional_Extension, context.temp_allocator)
	for e, i in manifest {
		if e.required || !plain_name(e.name) || path_kind(fmt.tprintf("%s/extensions/%s", dir, e.name)) != .Dir do continue
		if i < 64 do pi_optional_present |= 1 << u64(i)
		append(&out, Pi_Optional_Extension{name = strings.clone(e.name, context.temp_allocator), does = strings.clone(e.does, context.temp_allocator), default_on = e.default_on, on = pi_extension_on(e.name, e.default_on)})
	}
	return out[:]
}

// Atlas's extra arguments from the integration: `--skill <dir>/skills/deckhand-desk` when it has that skill
// (and pi is new enough to load the integration at all). Temp-allocated.
pi_integration_atlas_args :: proc() -> []string {
	return pi_integration_atlas_args_for(pi_launch_now())
}

// pi_integration_atlas_args through the folder l of one start (start_pi, pi_job_desk_args). Temp.
pi_integration_atlas_args_for :: proc(l: Pi_Launch) -> []string {
	if pi_too_old() || l.dir == "" do return nil
	if path_kind(fmt.tprintf("%s/skills/%s/SKILL.md", l.dir, PI_ATLAS_SKILL)) != .File do return nil
	out := make([]string, 2, context.temp_allocator)
	out[0], out[1] = "--skill", fmt.tprintf("%s/skills/%s", l.given, PI_ATLAS_SKILL)
	return out
}

// Set_Pi_Extension (commands.odin's apply hands it here).
pi_integration_apply :: proc(cmd: Command, caller: Caller) -> (Result, bool) {
	c, ok := cmd.(Set_Pi_Extension)
	if !ok do return fail("not a pi extension command"), false
	if !plain_name(c.name) do return fail("not an optional pi extension"), false
	// a saved choice coming back (persist) is kept as it is; the user's only for an optional
	// extension this build has
	if caller.kind != .Internal {
		known := false
		for e in pi_integration_optional() do if e.name == c.name do known = true
		if !known do return fail(fmt.tprintf("%q is not an optional pi extension of this Deckhand", c.name)), false
	}
	for &x in state.settings.pi_extensions {
		if x.name != c.name do continue
		if x.on == c.on do return {ok = true}, false
		x.on = c.on
		changed_pi_extensions()
		return {ok = true}, true
	}
	if len(state.settings.pi_extensions) >= 64 do return fail("too many pi extension choices"), false
	append(&state.settings.pi_extensions, Pi_Extension_Choice{name = strings.clone(c.name), on = c.on})
	changed_pi_extensions()
	return {ok = true}, true
}

@(private = "file")
changed_pi_extensions :: proc() {
	settings_gen += 1 // the Settings tab's rows
	state.reload.restart_dismissed = false // the restart bar offers the tabs that started otherwise
}

// ---- the version bar over a pi tab (drawn with the Claude tabs' status bar, ui_claude.odin) ----

@(private = "file")
pi_dismissed: string // the version whose bar the user dismissed (this run of Deckhand)

// Tests: nothing dismissed.
pi_status_reset :: proc() {
	delete(pi_dismissed)
	pi_dismissed = ""
}

// The bar over a running pi tab whose pi is older than PI_MIN_VERSION ("" = none).
pi_status_message :: proc(tab: ^Tab) -> string {
	if tab == nil || tab.status != .Running do return ""
	if _, is := tab.kind.(Pi_Tab); !is do return ""
	v := tab.reload.version
	if !pi_version_below(v) || v == pi_dismissed do return ""
	return fmt.tprintf("pi %s is older than %s, which Deckhand needs for its features in pi tabs (status, waits, comments, panels, Atlas's and the browser tools), so they don't work here. Update pi (%s, or the way you installed it), then restart the tab.", v, PI_MIN_VERSION, PI_UPDATE_COMMAND)
}

pi_status_dismiss :: proc(tab: ^Tab) {
	if tab == nil do return
	window_state_changed()
	delete(pi_dismissed)
	pi_dismissed = strings.clone(tab.reload.version)
}

// The setup sheet's sentence about an old pi ("" = none).
pi_setup_note :: proc() -> string {
	if !pi_too_old() do return ""
	return fmt.tprintf(" pi %s is older than %s, which Deckhand needs for its features in pi tabs: update it (%s).", pi_version_known(), PI_MIN_VERSION, PI_UPDATE_COMMAND)
}

// The pi binary a start runs, while start_pi decides its arguments ("" = none): its version
// decides `-e` (pi_version_known), and the tab is told its folder (pi_tab_cmd).
pi_start_bin: string
