package main

// The main folder and its subfolders (folders.odin): effective paths and
// overrides, migration from notes_dir/chats_dir, detection of an existing
// notes folder, subfolders made (and nothing else touched), the
// PI_KIT_NOTES_DIR that pi tabs and jobs get, caller rules, the chats'
// AGENTS.md starter. Temp dirs and a temp HOME only.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import "core"
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
fo_dir :: proc() -> string {
	d := fmt.aprintf("%s/pd-folders-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec)
	os.make_directory_all(d)
	return core.real_path(d)
}

@(private = "file")
Fo_Saved :: struct {
	settings: core.Settings,
	home:     string,
	env:      string,
	root:     string,
}

@(private = "file")
fo_begin :: proc(dir: string) -> Fo_Saved {
	s := Fo_Saved{settings = state.settings, home = strings.clone(os.get_env("HOME", context.temp_allocator)), env = strings.clone(os.get_env("PI_KIT_NOTES_DIR", context.temp_allocator)), root = core.home_root}
	state.settings = {}
	state.home_dir_prev = ""
	os.unset_env("PI_KIT_NOTES_DIR")
	home := fmt.tprintf("%s/home", dir)
	os.make_directory_all(home)
	os.set_env("HOME", home)
	core.home_root = fmt.aprintf("%s/data", dir)
	os.make_directory_all(core.home_root)
	return s
}

@(private = "file")
fo_end :: proc(s: Fo_Saved, dir: string) {
	state.settings = s.settings
	state.home_dir_prev = ""
	os.set_env("HOME", s.home)
	if s.env != "" do os.set_env("PI_KIT_NOTES_DIR", s.env)
	core.home_root = s.root
	os.remove_all(dir)
}

@(test)
folders_effective_paths :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fo_dir()
	saved := fo_begin(dir)
	defer fo_end(saved, dir)
	home := os.get_env("HOME", context.temp_allocator)
	// nothing set: no notes folders; chats in ~/Chats as before
	for k in core.Folder_Kind do if k != .Chats do testing.expect_value(t, core.folder_of(k), "")
	testing.expect_value(t, core.folder_of(.Chats), fmt.tprintf("%s/Chats", home))
	testing.expect_value(t, core.notes_root(), "")
	// a main folder: every subfolder inside it
	state.settings.home_dir = "/m"
	testing.expect_value(t, core.folder_of(.Jobs), "/m/jobs")
	testing.expect_value(t, core.folder_of(.Sessions), "/m/sessions")
	testing.expect_value(t, core.folder_of(.Memory), "/m/memory")
	testing.expect_value(t, core.folder_of(.Atlas), "/m/atlas")
	testing.expect_value(t, core.folder_of(.Chats), "/m/chats")
	testing.expect_value(t, core.notes_root(), "/m")
	// an override wins
	state.settings.folders[.Chats] = "/elsewhere/talks"
	state.settings.folders[.Jobs] = "/j"
	testing.expect_value(t, core.folder_of(.Chats), "/elsewhere/talks")
	testing.expect_value(t, core.folder_of(.Jobs), "/j")
	testing.expect(t, core.folder_custom(.Chats) && !core.folder_custom(.Atlas))
	// session notes go to <PI_KIT_NOTES_DIR>/sessions/: a sessions override is that folder's parent
	state.settings.folders[.Sessions] = "/v/sessions"
	testing.expect_value(t, core.notes_root(), "/v")
}

@(test)
folders_commands :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fo_dir()
	saved := fo_begin(dir)
	defer fo_end(saved, dir)
	ui := core.Caller{kind = .UI}
	main_ := fmt.tprintf("%s/main", dir)
	os.make_directory_all(main_)
	// something of the user's in it: never touched
	_ = os.write_entire_file(fmt.tprintf("%s/README.md", main_), transmute([]u8)string("mine"))
	os.make_directory_all(fmt.tprintf("%s/jobs", main_))
	_ = os.write_entire_file(fmt.tprintf("%s/jobs/x.md", main_), transmute([]u8)string("job"))
	// caller rules: the user's only
	for k in ([]core.Caller_Kind{.Control, .Script, .Panel}) {
		testing.expect_value(t, core.run_command(core.Set_Home_Dir{path = main_}, {kind = k}).error, "not allowed for this caller")
		testing.expect_value(t, core.run_command(core.Set_Folder{kind = .Jobs, path = main_}, {kind = k}).error, "not allowed for this caller")
		testing.expect_value(t, core.run_command(core.Setup_Sheet{open = true}, {kind = k}).error, "not allowed for this caller")
	}
	testing.expect_value(t, core.run_command(core.Set_Home_Dir{path = "relative"}, ui).error, "path must be absolute")
	testing.expect_value(t, core.run_command(core.Set_Home_Dir{path = fmt.tprintf("%s/nope", dir)}, ui).error, "no such folder")
	r := core.run_command(core.Set_Home_Dir{path = main_}, ui)
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, state.settings.home_dir, main_)
	// the missing subfolders are made, empty; what was there stays
	for k in core.Folder_Kind do testing.expectf(t, os.is_dir(fmt.tprintf("%s/%s", main_, core.FOLDER_NAMES[k])), "%s/ made", core.FOLDER_NAMES[k])
	entries, _ := os.read_all_directory_by_path(main_, context.temp_allocator)
	testing.expect_value(t, len(entries), len(core.Folder_Kind) + 1) // the subfolders + README.md
	data, _ := os.read_entire_file(fmt.tprintf("%s/README.md", main_), context.temp_allocator)
	testing.expect_value(t, string(data), "mine")
	data, _ = os.read_entire_file(fmt.tprintf("%s/jobs/x.md", main_), context.temp_allocator)
	testing.expect_value(t, string(data), "job")
	mem, _ := os.read_all_directory_by_path(fmt.tprintf("%s/memory", main_), context.temp_allocator)
	testing.expect_value(t, len(mem), 0)
	// create: ~/pi-desk for a new user
	r = core.run_command(core.Set_Home_Dir{path = "~/pi-desk", create = true}, ui)
	testing.expect(t, r.ok, r.error)
	nh := fmt.tprintf("%s/pi-desk", os.get_env("HOME", context.temp_allocator))
	testing.expect_value(t, state.settings.home_dir, nh)
	testing.expect(t, os.is_dir(fmt.tprintf("%s/jobs", nh)))
	// the old main folder is offered (Reveal), never moved
	testing.expect_value(t, state.home_dir_prev, main_)
	testing.expect(t, os.exists(fmt.tprintf("%s/README.md", main_)))
	// overrides: an existing folder, or "" for the default
	other := fmt.tprintf("%s/other-jobs", dir)
	testing.expect_value(t, core.run_command(core.Set_Folder{kind = .Jobs, path = other}, ui).error, "no such folder")
	os.make_directory_all(other)
	testing.expect(t, core.run_command(core.Set_Folder{kind = .Jobs, path = other}, ui).ok)
	testing.expect_value(t, core.folder_of(.Jobs), other)
	testing.expect(t, core.run_command(core.Set_Folder{kind = .Jobs, path = ""}, ui).ok)
	testing.expect_value(t, core.folder_of(.Jobs), fmt.tprintf("%s/jobs", nh))
	// the default path given as an override stays the default
	testing.expect(t, core.run_command(core.Set_Folder{kind = .Memory, path = fmt.tprintf("%s/memory", nh)}, ui).ok)
	testing.expect(t, !core.folder_custom(.Memory))
	// session notes go to sessions/ in the notes root: a sessions folder must be named sessions
	testing.expect(t, strings.contains(core.run_command(core.Set_Folder{kind = .Sessions, path = other}, ui).error, "named sessions"))
	// chats: a folder that may not exist yet (made on the first chat)
	talks := fmt.tprintf("%s/talks", dir)
	testing.expect(t, core.run_command(core.Set_Folder{kind = .Chats, path = talks}, ui).ok)
	testing.expect_value(t, core.folder_of(.Chats), talks)
	// the old wire names still parse
	cmd, perr := core.parse_command(`{"type":"set_chats_dir","path":"/x"}`)
	testing.expect_value(t, perr, "")
	sf, is_sf := cmd.(core.Set_Folder)
	testing.expect(t, is_sf && sf.kind == .Chats && sf.path == "/x")
	cmd, perr = core.parse_command(`{"type":"set_notes_dir","path":"/x"}`)
	_, is_hd := cmd.(core.Set_Home_Dir)
	testing.expect(t, perr == "" && is_hd)
	cmd, perr = core.parse_command(`{"type":"set_folder","kind":"memory","path":""}`)
	sf, is_sf = cmd.(core.Set_Folder)
	testing.expect(t, perr == "" && is_sf && sf.kind == .Memory)
	// get_state shows the effective folders
	b := strings.builder_make(context.temp_allocator)
	core.write_state(&b, state^)
	text := strings.to_string(b)
	testing.expect_value(t, core.json_path(text, "settings.home_dir"), nh)
	testing.expect_value(t, core.json_path(text, "settings.folders.jobs.path"), fmt.tprintf("%s/jobs", nh))
	testing.expect_value(t, core.json_path(text, "settings.folders.jobs.custom"), "false")
	testing.expect_value(t, core.json_path(text, "settings.folders.chats.custom"), "true")
	testing.expect_value(t, core.json_path(text, "settings.notes_env.value"), nh)
}

// An existing notes_dir becomes the main folder (no setup sheet), an
// existing chats_dir (or the old default ~/Chats) the chats override; nothing
// is made or moved.
@(test)
folders_migration :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fo_dir()
	saved := fo_begin(dir)
	defer fo_end(saved, dir)
	home := os.get_env("HOME", context.temp_allocator)
	notes := fmt.tprintf("%s/vault", dir)
	os.make_directory_all(fmt.tprintf("%s/jobs", notes))
	ws :: proc(settings: string) -> string {return fmt.tprintf(`{{"v":%d,"settings":%s}}`, core.WORKSPACE_VERSION, settings)}
	testing.expect_value(t, core.workspace_restore(ws(fmt.tprintf(`{{"notes_dir":"%s","chats_dir":"%s/talks"}}`, notes, dir))), "")
	testing.expect_value(t, state.settings.home_dir, notes)
	testing.expect_value(t, core.folder_of(.Jobs), fmt.tprintf("%s/jobs", notes))
	testing.expect_value(t, core.folder_of(.Chats), fmt.tprintf("%s/talks", dir))
	testing.expect(t, !core.setup_due(), "no setup sheet")
	testing.expect(t, !os.exists(fmt.tprintf("%s/sessions", notes)), "nothing made by the migration")
	// saved in the new shape
	text := core.workspace_json()
	testing.expect(t, strings.contains(text, `"home_dir"`) && !strings.contains(text, `"notes_dir"`), text)
	// notes_dir and no chats_dir: chats stay where they ran (~/Chats)
	state.settings = {}
	testing.expect_value(t, core.workspace_restore(ws(fmt.tprintf(`{{"notes_dir":"%s"}}`, notes))), "")
	testing.expect_value(t, core.folder_of(.Chats), fmt.tprintf("%s/Chats", home))
	// a chats_dir that is <main>/chats: the default, no override
	state.settings = {}
	testing.expect_value(t, core.workspace_restore(ws(fmt.tprintf(`{{"notes_dir":"%s","chats_dir":"%s/chats"}}`, notes, notes))), "")
	testing.expect(t, !core.folder_custom(.Chats))
	// no notes_dir: the setup sheet is due, once
	state.settings = {}
	testing.expect_value(t, core.workspace_restore(ws(fmt.tprintf(`{{"chats_dir":"%s/talks"}}`, dir))), "")
	testing.expect(t, core.setup_due())
	testing.expect_value(t, core.folder_of(.Chats), fmt.tprintf("%s/talks", dir))
	core.run_command(core.Setup_Sheet{open = false}, {kind = .UI})
	testing.expect(t, !core.setup_due(), "skipped: not again")
	text = core.workspace_json()
	state.settings = {}
	testing.expect_value(t, core.workspace_restore(text), "")
	testing.expect(t, !core.setup_due(), "skipped: saved")
	// the new shape round-trips
	state.settings = {}
	testing.expect_value(t, core.workspace_restore(ws(fmt.tprintf(`{{"home_dir":"%s","folders":{{"memory":"%s/mem"}}}}`, notes, dir))), "")
	testing.expect_value(t, core.folder_of(.Memory), fmt.tprintf("%s/mem", dir))
	testing.expect_value(t, core.folder_of(.Chats), fmt.tprintf("%s/chats", notes))
}

@(test)
folders_detect :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fo_dir()
	defer os.remove_all(dir)
	vault := fmt.tprintf("%s/notes/agents-demo", dir)
	repo := fmt.tprintf("%s/code/repo", dir)
	os.make_directory_all(fmt.tprintf("%s/sessions", vault))
	_ = os.write_entire_file(fmt.tprintf("%s/README.md", vault), transmute([]u8)string("rules"))
	os.make_directory_all(repo)
	_ = os.write_entire_file(fmt.tprintf("%s/README.md", repo), transmute([]u8)string("repo"))
	agents := fmt.tprintf("%s/AGENTS.md", dir)
	text := fmt.tprintf("# rules\n\nWork in `%s` (a repo).\n- Notes live in `%s/`, shared with pi.\n- Not there: /no/such/place.\n", repo, vault)
	_ = os.write_entire_file(agents, transmute([]u8)text)
	// a folder with sessions/, not one with only a README.md
	p, why := core.detect_notes_folder(agents)
	testing.expect_value(t, p, vault)
	testing.expect(t, strings.contains(why, "AGENTS.md"), why)
	// a README-only folder is not offered (review round 1); nothing at all: ""
	_ = os.write_entire_file(agents, transmute([]u8)fmt.tprintf("see %s.\n", repo))
	p, _ = core.detect_notes_folder(agents)
	testing.expect_value(t, p, "")
	_ = os.write_entire_file(agents, transmute([]u8)string("nothing here /tmp/x\n"))
	p, why = core.detect_notes_folder(agents)
	testing.expect_value(t, p, "")
	p, _ = core.detect_notes_folder(fmt.tprintf("%s/missing.md", dir))
	testing.expect_value(t, p, "")
}

// pi tabs and job runs get PI_KIT_NOTES_DIR=<main folder>; one inherited
// from Deckhand's own environment never reaches a tab, nor one the login
// profile exports (NOTES_DIR_SH, run after it: claude_rows_notes_env starts the tabs).
@(test)
folders_notes_env :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fo_dir()
	saved := fo_begin(dir)
	defer fo_end(saved, dir)
	testing.expect_value(t, core.notes_env(), "")
	state.settings.home_dir = "/m"
	testing.expect_value(t, core.notes_env(), "PI_KIT_NOTES_DIR=/m")
	// Deckhand's own environment has one: ignored, the tab gets the main folder only
	os.set_env("PI_KIT_NOTES_DIR", "/env")
	defer os.unset_env("PI_KIT_NOTES_DIR")
	testing.expect_value(t, core.notes_env(), "PI_KIT_NOTES_DIR=/m")
	for main in ([]string{"/m", ""}) {
		state.settings.home_dir = main
		env := core.child_env(core.pi_extra_env(nil))
		n := 0
		for e in env do if strings.has_prefix(e, "PI_KIT_NOTES_DIR=") {
			n += 1
			testing.expect_value(t, e, "PI_KIT_NOTES_DIR=/m")
		}
		testing.expect_value(t, n, main == "" ? 0 : 1)
		handoff := 0
		for e in env do if strings.has_prefix(e, "DECKHAND_NOTES_DIR=") {
			handoff += 1
			testing.expect_value(t, e, fmt.tprintf("DECKHAND_NOTES_DIR=%s", main))
		}
		testing.expect_value(t, handoff, 1) // the handoff for NOTES_DIR_SH, even when empty
	}
	// NOTES_DIR_SH over what a profile left: Deckhand's value, none, or (no handoff) untouched
	show := strings.concatenate({core.NOTES_DIR_SH, `printf '%s|%s' "${PI_KIT_NOTES_DIR-none}" "${DECKHAND_NOTES_DIR-gone}"`}, context.temp_allocator)
	for c in ([][2]string{{"DECKHAND_NOTES_DIR=/m", "/m|gone"}, {"DECKHAND_NOTES_DIR=", "none|gone"}, {"X=1", "/theirs|gone"}}) {
		out, ok := core.run_bounded("", {"/usr/bin/env", "-i", "PI_KIT_NOTES_DIR=/theirs", c[0], "/bin/sh", "-c", show}, 10 * time.Second)
		testing.expect(t, ok, c[0])
		testing.expect_value(t, out, c[1])
	}
}

// The chats folder's AGENTS.md: written when missing, never over a file,
// an unedited older starter upgraded (with a .bak).
@(test)
folders_chats_instructions :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fo_dir()
	saved := fo_begin(dir)
	defer fo_end(saved, dir)
	talks := fmt.tprintf("%s/talks", dir)
	p := fmt.tprintf("%s/AGENTS.md", talks)
	// no folder yet: nothing made at startup
	state.settings.folders[.Chats] = strings.clone(talks)
	core.chats_instructions_ensure("2026-11-01")
	testing.expect(t, !os.exists(talks), "the folder is not made at startup")
	// the folder there: the starter
	os.make_directory_all(talks)
	core.chats_instructions_ensure("2026-11-01")
	data, _ := os.read_entire_file(p, context.temp_allocator)
	testing.expect_value(t, string(data), core.CHATS_AGENTS_STARTER)
	// edited: kept
	_ = os.write_entire_file(p, transmute([]u8)string("# my chat rules\n"))
	core.chats_instructions_ensure("2026-11-01")
	data, _ = os.read_entire_file(p, context.temp_allocator)
	testing.expect_value(t, string(data), "# my chat rules\n")
	// an unedited older starter: replaced, the old one kept as .bak-<date>
	old := "# Chats (an older starter)\n"
	testing.expect(t, core.chats_instructions_upgrade(p, "2026-11-01", {old}) == false, "an edited file is not an old starter")
	_ = os.write_entire_file(p, transmute([]u8)old)
	testing.expect(t, core.chats_instructions_upgrade(p, "2026-11-01", {old}))
	data, _ = os.read_entire_file(p, context.temp_allocator)
	testing.expect_value(t, string(data), core.CHATS_AGENTS_STARTER)
	bak, _ := os.read_entire_file(fmt.tprintf("%s.bak-2026-11-01", p), context.temp_allocator)
	testing.expect_value(t, string(bak), old)
	// every shipped older starter upgrades to the current one
	for x, i in core.CHATS_AGENTS_OLD_STARTERS {
		testing.expectf(t, x != core.CHATS_AGENTS_STARTER, "old starter %d is the current one", i)
		_ = os.write_entire_file(p, transmute([]u8)x)
		core.chats_instructions_ensure(fmt.tprintf("2026-11-%02d", 2 + i))
		data, _ = os.read_entire_file(p, context.temp_allocator)
		testing.expect_value(t, string(data), core.CHATS_AGENTS_STARTER)
	}
	// a new chats folder gets one when it is set
	other := fmt.tprintf("%s/other", dir)
	os.make_directory_all(other)
	testing.expect(t, core.run_command(core.Set_Folder{kind = .Chats, path = other}, {kind = .UI}).ok)
	testing.expect(t, os.exists(fmt.tprintf("%s/AGENTS.md", other)))
	// shown in the Settings tab's Chats group (Create when missing)
	found := false
	for r in core.settings_file_rows() do if r.group == "chats" && r.path == fmt.tprintf("%s/AGENTS.md", other) do found = true
	testing.expect(t, found, "Settings: Chat instructions")
	// and in the Folders group
	folders_row := false
	for r in core.settings_file_rows() do if r.group == "folders" && r.path == core.folder_row_path(.Jobs) do folders_row = true
	testing.expect(t, folders_row, "Settings: Folders")
}

// Review round 1: a chats folder that is $HOME, / or holds a project or a
// job's folder gets no starter AGENTS.md (pi applies it to every folder
// below: "not a coding agent" would reach those pi tabs). The Settings tab's
// Chat instructions row stays (Create is the user's explicit choice).
@(test)
folders_chats_instructions_not_too_wide :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fo_dir()
	saved := fo_begin(dir)
	defer fo_end(saved, dir)
	home := os.get_env("HOME", context.temp_allocator)
	// chats = $HOME (an old chats_dir carried over): nothing written
	state.settings.folders[.Chats] = strings.clone(home)
	core.chats_instructions_ensure("2026-11-01")
	testing.expect(t, !os.exists(fmt.tprintf("%s/AGENTS.md", home)), "no starter in $HOME")
	found := false
	for r in core.settings_file_rows() do if r.group == "chats" && r.path == fmt.tprintf("%s/AGENTS.md", home) do found = true
	testing.expect(t, found, "the Chat instructions row is still shown")
	// chats = a folder that holds a known project: nothing written
	work := fmt.tprintf("%s/work", dir)
	repo := fmt.tprintf("%s/repo", work)
	os.make_directory_all(repo)
	saved_projects := state.projects
	state.projects = {}
	defer {
		delete(state.projects)
		state.projects = saved_projects
	}
	append(&state.projects, core.Project{group = .Projects, cwd = repo})
	state.settings.folders[.Chats] = strings.clone(work)
	core.chats_instructions_ensure("2026-11-01")
	testing.expect(t, !os.exists(fmt.tprintf("%s/AGENTS.md", work)), "no starter above a project")
	// the project itself as the chats folder: nothing either
	state.settings.folders[.Chats] = strings.clone(repo)
	core.chats_instructions_ensure("2026-11-01")
	testing.expect(t, !os.exists(fmt.tprintf("%s/AGENTS.md", repo)), "no starter in a project")
	// a folder beside the project: the starter
	talks := fmt.tprintf("%s/talks", dir)
	os.make_directory_all(talks)
	state.settings.folders[.Chats] = strings.clone(talks)
	core.chats_instructions_ensure("2026-11-01")
	testing.expect(t, os.exists(fmt.tprintf("%s/AGENTS.md", talks)), "a plain chats folder gets the starter")
	// the root: never (checked without writing there)
	testing.expect(t, core.chats_folder_too_wide("/"), "/ is too wide")
	testing.expect(t, core.chats_folder_too_wide(home), "$HOME is too wide")
	testing.expect(t, !core.chats_folder_too_wide(talks), "talks is fine")
}

// Review round 1: detection never offers pi's agent folder (it has
// sessions/) or a folder above it, $HOME, /, or a git checkout; a folder
// with only a README.md is no longer offered.
@(test)
folders_detect_not_wrong :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fo_dir()
	saved := fo_begin(dir)
	defer fo_end(saved, dir)
	home := os.get_env("HOME", context.temp_allocator)
	agent := fmt.tprintf("%s/.pi/agent", home)
	os.make_directory_all(fmt.tprintf("%s/sessions", agent))
	os.make_directory_all(fmt.tprintf("%s/sessions", home))
	repo := fmt.tprintf("%s/code/repo", dir)
	os.make_directory_all(fmt.tprintf("%s/sessions", repo))
	os.make_directory_all(fmt.tprintf("%s/.git", repo))
	readme := fmt.tprintf("%s/docs", dir)
	os.make_directory_all(readme)
	_ = os.write_entire_file(fmt.tprintf("%s/README.md", readme), transmute([]u8)string("x"))
	agents := fmt.tprintf("%s/AGENTS.md", agent)
	try :: proc(agents, text: string) -> string {
		_ = os.write_entire_file(agents, transmute([]u8)text)
		p, _ := core.detect_notes_folder(agents)
		return p
	}
	testing.expect_value(t, try(agents, fmt.tprintf("pi keeps sessions in %s/\n", agent)), "")
	testing.expect_value(t, try(agents, "pi keeps sessions in ~/.pi/agent/sessions and ~/.pi\n"), "")
	testing.expect_value(t, try(agents, "Home: ~/ and ~\n"), "")
	testing.expect_value(t, try(agents, fmt.tprintf("Home: %s\n", home)), "")
	testing.expect_value(t, try(agents, fmt.tprintf("Work in %s\n", repo)), "")
	testing.expect_value(t, try(agents, fmt.tprintf("Docs in %s\n", readme)), "")
	// the vault is still found among them
	vault := fmt.tprintf("%s/notes/agents-demo", dir)
	os.make_directory_all(fmt.tprintf("%s/sessions", vault))
	testing.expect_value(t, try(agents, fmt.tprintf("%s %s %s %s\n", agent, repo, readme, vault)), vault)
}

// Review round 1: detection reads only ~/.pi/agent/AGENTS.md, never
// CLAUDE.md or AGENTS.override.md.
@(test)
folders_detect_reads_only_agents_md :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fo_dir()
	saved := fo_begin(dir)
	defer fo_end(saved, dir)
	old_cad := strings.clone(os.get_env("PI_CODING_AGENT_DIR", context.temp_allocator))
	os.unset_env("PI_CODING_AGENT_DIR")
	defer if old_cad != "" do os.set_env("PI_CODING_AGENT_DIR", old_cad)
	home := os.get_env("HOME", context.temp_allocator)
	agent := fmt.tprintf("%s/.pi/agent", home)
	os.make_directory_all(agent)
	vault := fmt.tprintf("%s/notes/agents-demo", dir)
	os.make_directory_all(fmt.tprintf("%s/sessions", vault))
	for name in ([]string{"CLAUDE.md", "AGENTS.override.md"}) {
		p := fmt.tprintf("%s/%s", agent, name)
		_ = os.write_entire_file(p, transmute([]u8)fmt.tprintf("Notes live in %s\n", vault))
		got, _ := core.setup_detect()
		testing.expectf(t, got == "", "%s is not read: got %q", name, got)
		os.remove(p)
	}
	_ = os.write_entire_file(fmt.tprintf("%s/AGENTS.md", agent), transmute([]u8)fmt.tprintf("Notes live in %s\n", vault))
	got, _ := core.setup_detect()
	testing.expect_value(t, got, vault)
}

// Review round 1: Done keeps the sheet open (setup not marked seen) when
// the main folder cannot be set, and says why.
@(test)
folders_setup_done_fails :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fo_dir()
	saved := fo_begin(dir)
	defer fo_end(saved, dir)
	saved_focus := state.focus_widget
	state.focus_widget = ""
	defer {
		delete(state.focus_widget)
		state.focus_widget = saved_focus
	}
	core.inbox_drain()
	testing.expect(t, core.run_command(core.Setup_Sheet{open = true}, {kind = .UI}).ok)
	gone := fmt.tprintf("%s/gone", dir)
	setup_picked(false, gone) // a picked folder, removed before Done
	setup_ui.separate = false
	setup_ui.step = setup_steps() - 1
	e := sapp.Event{type = .KEY_DOWN, key_code = .ENTER}
	setup_event(&e)
	core.inbox_drain()
	testing.expect_value(t, state.focus_widget, "setup")
	testing.expect(t, !state.settings.setup_seen, "not marked seen")
	testing.expect_value(t, state.settings.home_dir, "")
	testing.expect(t, setup_ui.err != "", "the error shows in the sheet")
	// the folder there: Done closes it
	os.make_directory_all(gone)
	setup_event(&e)
	core.inbox_drain()
	testing.expect_value(t, state.focus_widget, "")
	testing.expect(t, state.settings.setup_seen, "seen")
	testing.expect_value(t, state.settings.home_dir, gone)
	testing.expect_value(t, setup_ui.err, "")
}

// The setup sheet also finds a notes folder named in Claude Code's own CLAUDE.md (the config
// folder's: CLAUDE_CONFIG_DIR, else ~/.claude), after pi's AGENTS.md, by the same rule: a folder
// with a sessions/ folder, never the config folder itself (it has a sessions/ of its own). Only
// the path found is shown. And it says whether Claude Code is installed (by looking, never run).
@(test)
folders_detect_claude_md :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fo_dir()
	saved := fo_begin(dir)
	defer fo_end(saved, dir)
	old_cad := strings.clone(os.get_env("PI_CODING_AGENT_DIR", context.temp_allocator))
	os.unset_env("PI_CODING_AGENT_DIR")
	defer if old_cad != "" do os.set_env("PI_CODING_AGENT_DIR", old_cad)
	os.unset_env("CLAUDE_CONFIG_DIR")
	defer os.unset_env("CLAUDE_CONFIG_DIR")
	home := os.get_env("HOME", context.temp_allocator)
	cfg := fmt.tprintf("%s/.claude", home)
	os.make_directory_all(fmt.tprintf("%s/sessions", cfg))
	vault := fmt.tprintf("%s/notes/vault", dir)
	os.make_directory_all(fmt.tprintf("%s/sessions", vault))
	md := fmt.tprintf("%s/CLAUDE.md", cfg)
	_ = os.write_entire_file(md, transmute([]u8)fmt.tprintf("State in %s\nNotes live in %s/\n", cfg, vault))
	got, why := core.setup_detect()
	testing.expect_value(t, got, vault)
	testing.expectf(t, strings.contains(why, "~/.claude/CLAUDE.md"), "says where: %s", why)
	// the config folder itself is never suggested
	_ = os.write_entire_file(md, transmute([]u8)fmt.tprintf("State in %s\n", cfg))
	got, _ = core.setup_detect()
	testing.expect_value(t, got, "")
	// CLAUDE_CONFIG_DIR is Claude's folder
	other := fmt.tprintf("%s/claude-other", dir)
	os.make_directory_all(other)
	_ = os.write_entire_file(fmt.tprintf("%s/CLAUDE.md", other), transmute([]u8)fmt.tprintf("Notes: %s\n", vault))
	os.set_env("CLAUDE_CONFIG_DIR", other)
	got, _ = core.setup_detect()
	testing.expect_value(t, got, vault)
	// never read through a credential: a notes file that links to Claude's sign-in file (fake here)
	cred := fmt.tprintf("%s/.credentials.json", other)
	_ = os.write_entire_file(cred, transmute([]u8)fmt.tprintf("Notes: %s\n", vault))
	ln := fmt.tprintf("%s/linked.md", dir)
	os.symlink(cred, ln)
	got, _ = core.detect_notes_folder(ln)
	testing.expect_value(t, got, "")
	// pi's AGENTS.md first
	vault2 := fmt.tprintf("%s/notes/pi-vault", dir)
	os.make_directory_all(fmt.tprintf("%s/sessions", vault2))
	agent := fmt.tprintf("%s/.pi/agent", home)
	os.make_directory_all(agent)
	_ = os.write_entire_file(fmt.tprintf("%s/AGENTS.md", agent), transmute([]u8)fmt.tprintf("Notes live in %s\n", vault2))
	got, _ = core.setup_detect()
	testing.expect_value(t, got, vault2)
	// Claude Code's presence, for the sheet
	defer core.harness_installed_probe[.Claude] = nil
	defer core.harness_installed_probe[.Pi] = nil
	core.harness_installed_probe[.Pi] = proc() -> bool {return true}
	core.harness_installed_probe[.Claude] = proc() -> bool {return true}
	testing.expect(t, strings.has_prefix(core.setup_claude_line(), "Claude Code is installed"), core.setup_claude_line())
	testing.expect(t, strings.contains(core.setup_claude_line(), "New session asks which"), core.setup_claude_line()) // both: the picker
	core.harness_installed_probe[.Claude] = proc() -> bool {return false}
	testing.expect(t, strings.has_prefix(core.setup_claude_line(), "Claude Code isn't installed"), core.setup_claude_line())
	// pi-desk without pi (harness.odin): Claude Code alone, or nothing
	core.harness_installed_probe[.Pi] = proc() -> bool {return false}
	core.harness_installed_probe[.Claude] = proc() -> bool {return true}
	testing.expect(t, strings.has_prefix(core.setup_claude_line(), "Claude Code is installed"), core.setup_claude_line())
	testing.expect(t, strings.contains(core.setup_claude_line(), "pi isn't installed"), core.setup_claude_line())
	core.harness_installed_probe[.Claude] = proc() -> bool {return false}
	defer core.harness_installed_probe[.Codex] = nil
	core.harness_installed_probe[.Codex] = proc() -> bool {return false}
	testing.expect_value(t, core.setup_claude_line(), core.NO_HARNESS)
	// Codex counts as a harness too (audit): alone, with pi, with Claude Code
	core.harness_installed_probe[.Codex] = proc() -> bool {return true}
	line := core.setup_claude_line()
	testing.expect(t, strings.has_prefix(line, "Codex is installed") && strings.contains(line, "New session starts it"), line)
	core.harness_installed_probe[.Pi] = proc() -> bool {return true}
	line = core.setup_claude_line()
	testing.expect(t, strings.contains(line, "Codex") && strings.contains(line, "New session asks which"), line)
	core.harness_installed_probe[.Pi] = proc() -> bool {return false}
	core.harness_installed_probe[.Claude] = proc() -> bool {return true}
	line = core.setup_claude_line()
	testing.expect(t, strings.has_prefix(line, "Claude Code is installed") && strings.contains(line, "Codex") && strings.contains(line, "New session asks which") && strings.contains(line, "pi isn't installed"), line)
}

// MIGRATION (folders.odin notes_env_migrate, removable with it): no main folder and an inherited
// PI_KIT_NOTES_DIR that is a folder open the setup sheet again, once, even after it was done or
// skipped, with that folder as its suggestion; never adopted without the user.
@(test)
folders_notes_env_migration :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fo_dir()
	saved := fo_begin(dir)
	defer fo_end(saved, dir)
	defer os.unset_env("PI_KIT_NOTES_DIR")
	theirs := fmt.tprintf("%s/theirs", dir)
	os.make_directory_all(theirs)
	state.settings.setup_seen = true // the sheet was skipped before the upgrade
	// none set, or not a folder: nothing
	testing.expect(t, !core.notes_env_migrate(), "no PI_KIT_NOTES_DIR")
	os.set_env("PI_KIT_NOTES_DIR", fmt.tprintf("%s/missing", dir))
	testing.expect(t, !core.notes_env_migrate(), "not a folder")
	testing.expect(t, !core.setup_due())
	// a main folder: nothing either
	os.set_env("PI_KIT_NOTES_DIR", theirs)
	state.settings.home_dir = "/m"
	testing.expect(t, !core.notes_env_migrate(), "a main folder is set")
	p, _ := core.setup_detect()
	testing.expect(t, p != theirs, "not offered over a main folder")
	state.settings.home_dir = ""
	// the upgrade: the sheet is due again, suggesting their folder, which is not adopted
	testing.expect(t, core.notes_env_migrate(), "offered")
	testing.expect(t, core.setup_due(), "the sheet opens again")
	p2, why := core.setup_detect()
	testing.expect_value(t, p2, theirs)
	testing.expect_value(t, why, "PI_KIT_NOTES_DIR is set to it")
	testing.expect_value(t, state.settings.home_dir, "")
	testing.expect_value(t, core.notes_env(), "")
	// skipped again: once only, also after a restart (the mark is saved)
	testing.expect(t, core.run_command(core.Setup_Sheet{open = false}, {kind = .UI}).ok)
	testing.expect(t, !core.setup_due())
	testing.expect(t, !core.notes_env_migrate(), "once")
	text := core.workspace_json()
	testing.expect(t, strings.contains(text, `"notes_env_offered":true`), "saved")
	state.settings = {}
	testing.expect_value(t, core.workspace_restore(text), "")
	testing.expect(t, state.settings.notes_env_offered && state.settings.setup_seen, "restored")
	testing.expect(t, !core.notes_env_migrate(), "not again after a restart")
}
