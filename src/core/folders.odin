package core

// The main folder (Settings.home_dir) and its standard subfolders:
//
//   <main>/sessions/   session notes (<PI_KIT_NOTES_DIR>/sessions/)
//   <main>/jobs/       Atlas's job notes (jobs.odin)
//   <main>/memory/     memory notes (planned)
//   <main>/atlas/      Atlas's prompt ATLAS.md, HEARTBEAT.md (agent.odin)
//   <main>/chats/      where chats run (sessions.odin), with their AGENTS.md
//
// Each subfolder may be overridden (Settings.folders, user-only); the
// effective path is the override, else <main>/<name> (folder_of). Without a
// main folder there are no notes folders (jobs wait for one) and chats run
// in ~/Chats, as before. Setting the main folder makes the missing standard
// subfolders, empty; nothing else in it is touched, and nothing is ever
// moved. The first-run sheet (ui_setup.odin) sets it up.
//
// pi, Claude, Codex, agy and Copilot tabs and job runs get
// PI_KIT_NOTES_DIR=<main folder> (the notes root, the parent of the sessions
// folder), or none without a main folder; never an inherited value (child_env
// drops it) nor one the login profile exports (the tabs' `$SHELL -l -c`
// script sets Deckhand's again after the profile: NOTES_DIR_SH). Shell tabs
// are the user's own interactive shell: their profile's value stands.

import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:time"

Folder_Kind :: enum u8 {
	Sessions,
	Jobs,
	Memory,
	Atlas,
	Chats,
}

// What each subfolder holds (the Settings tab, the setup summary).
FOLDER_DOES := [Folder_Kind]string {
	.Sessions = "session notes",
	.Jobs     = "Atlas's job notes",
	.Memory   = "memory notes",
	.Atlas    = "Atlas's prompt",
	.Chats    = "where chats run",
}

// User-only: the main folder ("" = not set). create: make it first (the
// setup sheet's "Create ~/Deckhand").
Set_Home_Dir :: struct {
	path:   string `cmd:"opt"`,
	create: bool `cmd:"omit"`,
	setup:  bool `cmd:"ui,omit"`, // the setup sheet's Done (UI only): closes it when this succeeds, else shows why there
	setup_chats: string `cmd:"ui,omit"`, // Setup only: explicit path, including <new main>/chats to clear an override
}
// User-only: a subfolder's override ("" = <main>/<name>).
Set_Folder :: struct {
	kind: Folder_Kind `cmd:"names=folder"`,
	path: string `cmd:"opt"`,
}
// User-only: the first-run sheet opens; closing it (Done or Skip) marks
// setup as seen, so it does not open by itself again.
Setup_Sheet :: struct {
	open: bool,
}

// The effective path of a subfolder for these settings (temp allocator).
folder_path :: proc(st: Settings, k: Folder_Kind) -> string {
	if st.folders[k] != "" do return st.folders[k]
	if st.home_dir != "" do return fmt.tprintf("%s/%s", st.home_dir, enum_wire_name(k))
	if k == .Chats do return fmt.tprintf("%s/Chats", os.get_env("HOME", context.temp_allocator))
	return ""
}

folder_of :: proc(k: Folder_Kind) -> string {return folder_path(state.settings, k)}
folder_custom :: proc(k: Folder_Kind) -> bool {return state.settings.folders[k] != ""}

// The folder is set and can be reached (its override, or the main folder).
folder_reachable :: proc(k: Folder_Kind) -> bool {
	if o := state.settings.folders[k]; o != "" do return path_kind(o) == .Dir
	return state.settings.home_dir != "" && path_kind(state.settings.home_dir) == .Dir
}

// The notes root (PI_KIT_NOTES_DIR as Deckhand passes it): the sessions
// folder's parent ("" = none).
notes_root :: proc() -> string {
	s := folder_of(.Sessions)
	if s == "" || filepath.base(s) != "sessions" do return ""
	return filepath.dir(s)
}

// The entry pi tabs, Claude tabs and job runs get ("" = none: no main folder).
notes_env :: proc() -> string {
	if r := notes_root(); r != "" do return fmt.tprintf("PI_KIT_NOTES_DIR=%s", r)
	return ""
}

// A tab's extra environment plus PI_KIT_NOTES_DIR, and DECKHAND_NOTES_DIR (the same, or empty
// for none) for NOTES_DIR_SH (temp allocator).
pi_extra_env :: proc(env: []string) -> []string {
	out := make([dynamic]string, 0, len(env) + 2, context.temp_allocator)
	append(&out, ..env)
	if n := notes_env(); n != "" do append(&out, n)
	append(&out, fmt.tprintf("DECKHAND_NOTES_DIR=%s", notes_root()))
	return out[:]
}

// The shell line that sets the tab's PI_KIT_NOTES_DIR again after the login profile ran (a tab's
// start puts it before the command, as CLAUDE_ACCOUNT_SH): DECKHAND_NOTES_DIR set = Deckhand's
// (empty: no main folder, so none); not set = the environment as the profile left it.
NOTES_DIR_SH :: `if [ -n "${DECKHAND_NOTES_DIR+x}" ]; then if [ -n "$DECKHAND_NOTES_DIR" ]; then PI_KIT_NOTES_DIR=$DECKHAND_NOTES_DIR; export PI_KIT_NOTES_DIR; else unset PI_KIT_NOTES_DIR; fi; unset DECKHAND_NOTES_DIR; fi; `

// The first-run sheet opens by itself: no main folder, never set up or skipped.
setup_due :: proc() -> bool {return state.settings.home_dir == "" && !state.settings.setup_seen}

// MIGRATION, removable (with notes_env_inherited, Settings.notes_env_offered, its two lines in
// persist.odin, the start's calls in main.odin and coremain/serve.odin, and setup_detect's first
// line) once no one upgrades from a Deckhand that took the user's own PI_KIT_NOTES_DIR as the
// notes root while no main folder was set (pi-kit's; now only the main folder counts). At start,
// once: no main folder and an inherited PI_KIT_NOTES_DIR that is a folder make the first-run sheet
// due again, even after it was done or skipped, with that folder as its suggestion
// (setup_detect). It is never adopted without the user. True when it did.
notes_env_migrate :: proc() -> bool {
	if state.settings.notes_env_offered || notes_env_inherited() == "" do return false
	state.settings.notes_env_offered = true
	state.settings.setup_seen = false
	persist.gen += 1
	return true
}

// MIGRATION (notes_env_migrate): Deckhand's own PI_KIT_NOTES_DIR (its environment, the login
// shell's merged in at start) while no main folder is set, when it is a folder; else "".
notes_env_inherited :: proc() -> string {
	if state.settings.home_dir != "" do return ""
	v := strings.trim_space(os.get_env("PI_KIT_NOTES_DIR", context.temp_allocator))
	if !strings.has_prefix(v, "/") || !os.is_dir(v) do return ""
	return v
}

// The Settings tab's row for a folder (not a file).
folder_row_path :: proc(k: Folder_Kind) -> string {return fmt.tprintf("deckhand:folder:%s", enum_wire_name(k))}
FOLDER_MAIN_ROW :: "deckhand:folder:main"
FOLDER_PREV_ROW :: "deckhand:folder:previous"

// The folder kind of a Settings row path, or false.
folder_row_kind :: proc(path: string) -> (Folder_Kind, bool) {
	for k in Folder_Kind do if path == folder_row_path(k) do return k, true
	return {}, false
}

// ~/x -> $HOME/x; then absolute and clean, or an error (also the setup sheet's typed account folder).
folder_arg :: proc(p: string) -> (string, string) {
	path := strings.trim_space(p)
	if path == "" do return "", ""
	if path == "~" || strings.has_prefix(path, "~/") do path = strings.concatenate({os.get_env("HOME", context.temp_allocator), path[1:]}, context.temp_allocator)
	if !filepath.is_abs(path) do return "", "path must be absolute"
	path, _ = filepath.clean(path, context.temp_allocator)
	return path, ""
}

// Makes the main folder's missing standard subfolders (not overridden
// ones), empty. Nothing else in it is touched.
folders_make :: proc() {
	h := state.settings.home_dir
	if h == "" || !os.is_dir(h) do return
	for k in Folder_Kind {
		if state.settings.folders[k] != "" do continue
		p := fmt.tprintf("%s/%s", h, enum_wire_name(k))
		if !os.exists(p) do os.make_directory(p)
	}
}

// Today as YYYY-MM-DD (local), for .bak names.
date_stamp :: proc() -> string {
	y, m, d := time.date(time.now())
	return fmt.tprintf("%04d-%02d-%02d", y, int(m), d)
}

// After a folder changed: Atlas's prompt follows (a copy, §8), the jobs are
// read again, the Settings tab rebuilt, and a new chats folder leaves the
// project list (the old one becomes an ordinary project) and gets its
// instructions.
@(private = "file")
folders_changed :: proc(chats_before: string) {
	if folder_reachable(.Atlas) {
		if path_kind(agent_prompt_data_path()) == .File do agent_prompt_ensure()
		agent_prompt_migrate(date_stamp())
	}
	jobs_scan(true)
	settings_gen += 1
	if chats_cwd() != chats_before {
		rescan_now()
		chats_instructions_ensure(date_stamp())
	}
}

// Set_Home_Dir: the main folder (folders_apply).
@(private = "file")
home_dir_apply :: proc(c: Set_Home_Dir, caller: Caller) -> (r: Result, changed: bool) {
	path, err := folder_arg(c.path)
	if err != "" do return fail(err), false
	if why := account_holding_why(path); why != "" && caller.kind != .Internal do return fail(why), false
	// Finish is a single transaction. No directory creation, settings writes or
	// scans until both choices pass the same checks as their standalone commands.
	chats := state.settings.folders[.Chats]
	if c.setup_chats != "" {
		if !c.setup || caller.kind != .UI || caller_from_web(caller) || caller_from_hub(caller) || state.focus_widget != "setup" do return fail("not the local setup sheet"), false
		if path == "" do return fail("Choose a main folder"), false
		chats, err = folder_arg(c.setup_chats)
		if err != "" do return fail(err), false
		if why := account_holding_why(chats); why != "" do return fail(why), false
		if os.exists(chats) && !os.is_dir(chats) do return fail("Chats needs a folder"), false
		if chats == fmt.tprintf("%s/chats", path) do chats = ""
		else do chats = real_path(chats)
	}
	if path != "" {
		if c.create do os.make_directory_all(path)
		// a saved main folder on a drive that is not there stays set
		if !os.is_dir(path) && caller.kind != .Internal do return fail("no such folder"), false
	}
	before := strings.clone(chats_cwd(), context.temp_allocator)
	if chats != state.settings.folders[.Chats] {
		delete(state.settings.folders[.Chats])
		state.settings.folders[.Chats] = strings.clone(chats)
		changed = true
	}
	if path != state.settings.home_dir {
		if old := state.settings.home_dir; old != "" {
			delete(state.home_dir_prev)
			state.home_dir_prev = strings.clone(old) // offered in Finder, never moved
		}
		delete(state.settings.home_dir)
		state.settings.home_dir = strings.clone(path)
		// an override that is the new default is the default
		for k in Folder_Kind do if path != "" && state.settings.folders[k] == fmt.tprintf("%s/%s", path, enum_wire_name(k)) {
			delete(state.settings.folders[k])
			state.settings.folders[k] = ""
		}
		changed = true
	}
	home_files_dir_invalidate()
	if caller.kind != .Internal {
		folders_make()
		chats_instructions_ensure(date_stamp())
	}
	if changed {
		if hs := home_session(); hs != nil {
			cwd := home_cwd()
			if cwd != hs.cwd {
				delete(hs.cwd)
				hs.cwd = cwd
			} else do delete(cwd)
		}
		folders_changed(before)
	}
	return {ok = true}, changed
}

folders_apply :: proc(cmd: Command, caller: Caller) -> (r: Result, changed: bool) {
	if c, ok := cmd.(Set_Home_Dir); ok && c.setup {
		if c.setup_chats != "" && harness_run_holds_sheet() do return fail("an install is running"), false
		r, changed = home_dir_apply(c, caller)
		if !r.ok {
			window_setup_sheet(.Failed, r.error)
			return
		}
		cr, cch := folders_apply(Setup_Sheet{open = false}, caller)
		return cr, changed || cch
	}
	#partial switch c in cmd {
	case Set_Home_Dir:
		return home_dir_apply(c, caller)
	case Set_Folder:
		path, err := folder_arg(c.path)
		if err != "" do return fail(err), false
		if path != "" {
			if why := account_holding_why(path); why != "" && caller.kind != .Internal do return fail(why), false
			if c.kind == .Sessions && filepath.base(path) != "sessions" do return fail("session notes go to <notes root>/sessions/: pick a folder named sessions"), false
			if c.kind == .Chats do path = real_path(path) // pi's cwd, and so its store dir, has no symlinks; made on the first chat
			else if !os.is_dir(path) && caller.kind != .Internal do return fail("no such folder"), false
			if h := state.settings.home_dir; h != "" && path == fmt.tprintf("%s/%s", h, enum_wire_name(c.kind)) do path = ""
		}
		if path == state.settings.folders[c.kind] {
			if caller.kind != .Internal do folders_make()
			return {ok = true}, false
		}
		before := strings.clone(chats_cwd(), context.temp_allocator)
		delete(state.settings.folders[c.kind])
		state.settings.folders[c.kind] = strings.clone(path)
		if caller.kind != .Internal do folders_make() // back to the default: made if missing
		folders_changed(before)
		return {ok = true}, true
	case Setup_Sheet:
		if !c.open && harness_run_holds_sheet() do return fail("an install is running on the setup sheet: wait for it, or ⌃C in its terminal"), false
		if c.open {
			window_setup_sheet(.Begin)
			if state.focus_widget != "setup" {
				delete(state.focus_widget)
				state.focus_widget = strings.clone("setup")
			}
			return {ok = true}, true
		}
		if state.focus_widget == "setup" {
			delete(state.focus_widget)
			state.focus_widget = ""
		}
		state.settings.setup_seen = true
		if !ODIN_TEST && !autotest_active && !memory_sync_auto_enabled {
			memory_sync_enable_auto()
		}
		return {ok = true}, true
	}
	return fail("unknown command"), false
}

// ---- finding an existing notes folder (the setup sheet's first choice) ----

// Where the user keeps notes already: the first absolute path named in pi's
// global AGENTS.md (or Claude Code's CLAUDE.md) that is a folder with a sessions/ folder, and not pi's agent folder or a folder
// above it, $HOME, / or a git checkout (no suggestion beats a wrong one).
// why says how it was found ("" path = none).
detect_notes_folder :: proc(agents_md: string) -> (path: string, why: string) {
	if settings_credential(agents_md) do return "", "" // never a sign-in or Claude's state, by any name
	if k, st := path_stat(agents_md); k != .File || st.size > 1 << 20 do return "", ""
	data, err := fsio_read_bytes(agents_md, {max_bytes = 1 << 20})
	if err != .None do return "", ""
	home := os.get_env("HOME", context.temp_allocator)
	// pi's agent folder (it has sessions/ too) and every folder above it
	agent_dirs := [2]string{agents_md[:max(strings.last_index_byte(agents_md, '/'), 0)], pi_agent_dir()}
	never :: proc(p, home: string, agent_dirs: []string) -> bool {
		if p == "/" || p == home || p == real_path(home) do return true
		for a in agent_dirs do if a != "" && (path_under(a, p) || path_under(real_path(a), p)) do return true
		return os.exists(fmt.tprintf("%s/.git", p))
	}
	is_sep :: proc(r: rune) -> bool {
		switch r {
		case ' ', '\t', '\n', '\r', '`', '"', '\'', '(', ')', '[', ']', '<', '>', ',', ';', '|', '*':
			return true
		}
		return false
	}
	text := string(data)
	for len(text) > 0 {
		i := 0
		for i < len(text) && is_sep(rune(text[i])) do i += 1
		j := i
		for j < len(text) && !is_sep(rune(text[j])) do j += 1
		tok := text[i:j]
		text = text[j:]
		if len(tok) > 1024 || !(strings.has_prefix(tok, "/") || strings.has_prefix(tok, "~/")) do continue
		tok = strings.trim_right(tok, ".:!?_")
		if strings.has_prefix(tok, "~/") {
			if home == "" do continue
			tok = strings.concatenate({home, tok[1:]}, context.temp_allocator)
		}
		p, _ := filepath.clean(tok, context.temp_allocator)
		if !os.is_dir(p) || never(p, home, agent_dirs[:]) do continue
		if os.is_dir(fmt.tprintf("%s/sessions", p)) do return p, fmt.tprintf("named in %s; it has a sessions/ folder", fs_display(agents_md))
	}
	return "", ""
}

// q is p or inside it (clean absolute paths).
path_under :: proc(q, p: string) -> bool {
	if p == "/" do return strings.has_prefix(q, "/")
	return q == p || strings.has_prefix(q, p) && len(q) > len(p) && q[len(p)] == '/'
}

// The detection for this machine: an inherited PI_KIT_NOTES_DIR while no main folder is set
// (MIGRATION: notes_env_migrate), else pi's global AGENTS.md (only that file: never pi's CLAUDE.md
// or an override), else Claude Code's global CLAUDE.md (its config folder's: CLAUDE_CONFIG_DIR
// or ~/.claude; that folder, which has a sessions/ of its own, is never the
// answer). Read in Deckhand only; the sheet shows only the path found.
setup_detect :: proc() -> (string, string) {
	if p := notes_env_inherited(); p != "" do return p, "PI_KIT_NOTES_DIR is set to it" // MIGRATION
	if p, why := detect_notes_folder(fmt.tprintf("%s/AGENTS.md", pi_agent_dir())); p != "" do return p, why
	if cd := claude_config_dir(); cd != "" do return detect_notes_folder(fmt.tprintf("%s/CLAUDE.md", cd))
	return "", ""
}

// The setup sheet's line about the harnesses (pi_installed, claude_installed, codex_installed:
// looked for, never run; harness.odin): which are installed, and what that means.
setup_claude_line :: proc() -> string {
	pi, claude, codex := pi_installed(), claude_installed(), codex_installed()
	if !pi && !claude && !codex do return NO_HARNESS
	NO_PI :: " pi isn't installed (optional: Atlas and jobs run on pi)."
	if claude {
		// one account (a config folder there): which; several: the step before listed them
		which := "Claude Code is installed"
		if accts := claude_accounts(.Claude); len(accts) == 1 && path_kind(accts[0].dir) == .Dir do which = fmt.tprintf("Claude Code is installed (its account: %s)", path_tilde(accts[0].dir))
		if !pi && !codex do return fmt.tprintf("%s: New session starts it.%s", which, NO_PI)
		if !pi do return fmt.tprintf("%s, and Codex: New session asks which one to start.%s", which, NO_PI)
		return fmt.tprintf("%s, and %s: New session asks which one to start.%s", which, codex ? "pi and Codex" : "pi", pi_setup_note())
	}
	if codex {
		if !pi do return fmt.tprintf("Codex is installed: New session starts it.%s Claude Code isn't installed (optional): install it to open Claude tabs and sessions.", NO_PI)
		return fmt.tprintf("Codex and pi are installed: New session asks which one to start. Claude Code isn't installed (optional): install it to open Claude tabs and sessions.%s", pi_setup_note())
	}
	return fmt.tprintf("Claude Code isn't installed (optional): install it to open Claude tabs and sessions; everything else works without it.%s", pi_setup_note()) // here pi alone is installed (none: NO_HARNESS above)
}

// ---- the chats' instructions (pi reads AGENTS.md from its cwd) ----

CHATS_AGENTS_STARTER :: `# Chats

This folder is where the user chats outside any project. Here you are a
conversation partner, reader and researcher — not a coding agent or
orchestrator.

## Talk and research, don't do project work
- Answer the question asked: explain, read, research, compare, summarise,
  brainstorm, plan.
- Lead with the answer, then the reasoning. Plain language; short paragraphs.
- **Stay read-only by default:** reading files, docs or repos the user points
  to is fine, but never create, edit or delete files, never run mutating shell
  commands, and never spawn subagents unless the user explicitly asks you to.
- **Global coding & delegation rules do not apply here:** ignore worktree,
  subagent-delegation, review-gate and implementation workflow rules from the
  global AGENTS.md in chats. Handle questions and research directly in this
  thread.
- If a request turns into real coding or project work, say so and suggest
  opening it in a project tab instead.

## Look things up
- For anything recent, factual, niche or checkable, search the web and read
  the sources with the search/fetch tools available here (say so if none are
  available) instead of answering from memory.
- Cite primary sources (official docs, papers, filings) as links next to the
  claims they support. Say when sources disagree or when something couldn't
  be verified.

## Show, don't just tell
- Use a diagram when structure, flow, sequence or comparison matters. Because
  the answer is read in a terminal, draw with Unicode box characters inside a
  code block:

      ┌─────────┐    request    ┌─────────┐
      │ Client  │ ────────────▶ │ Server  │
      └─────────┘ ◀──────────── └─────────┘
                    response

- Use markdown tables for comparisons, numbered steps for procedures, and
  short code snippets only when they explain something.
- Use a mermaid block only if the user asks for one (the terminal shows it as
  text).

## Keep it a conversation
- Ask one clarifying question when the request is ambiguous; otherwise make a
  sensible assumption and state it.
- Only offer a follow-up or deeper dive at the end when there is a genuinely
  useful next angle.
`

// Earlier starters, byte for byte: an unedited copy of one is replaced by
// the current starter (kept as AGENTS.md.bak-<date>). Add the old text here
// whenever CHATS_AGENTS_STARTER changes.
CHATS_AGENTS_OLD_STARTERS := []string{CHATS_AGENTS_STARTER_V1}

// The initial Chats starter (2026-11).
CHATS_AGENTS_STARTER_V1 :: `# Chats

This folder is where the user chats with pi outside any project. Here you are a
conversation partner and researcher, not a coding agent.

## Default to talking, not building
- Answer the question asked: explain, compare, summarise, brainstorm, plan.
- Lead with the answer, then the reasoning. Plain language; short paragraphs.
- Don't create, edit or run files unless the user asks for that. If a request
  really is a coding task, say so and suggest opening it in a project instead.
- The coding workflow rules in the global AGENTS.md (worktrees, delegating to
  workers, review gates, session notes) don't apply in chats unless the user
  asks for coding work.

## Look things up
- For anything recent, factual, niche or checkable, search the web with the
  web search and fetch tools you have (pi has none built in: extensions or MCP
  servers add them; say so if you have none) instead of answering from
  memory. Read the sources, then answer.
- Cite sources as links next to the claims they support. Say when sources
  disagree or when you couldn't verify something.
- Prefer primary sources (official docs, papers, filings) over summaries.

## Show, don't just tell
- Use a diagram when structure, flow, sequence or comparison matters. The
  answer is read in a terminal, so draw with Unicode box characters inside a
  code block:

      ┌─────────┐    request    ┌─────────┐
      │ Client  │ ────────────▶ │ Server  │
      └─────────┘ ◀──────────── └─────────┘
                    response

- Use markdown tables for comparisons, numbered steps for procedures, and
  short code snippets only when they explain something.
- Use a mermaid block only if the user asks for one (the terminal shows it as
  text).

## Keep it a conversation
- Ask one clarifying question when the request is ambiguous; otherwise make a
  sensible assumption and say what it was.
- Offer a next step or a deeper dive at the end, in one line.
`

// A chats folder that is $HOME, / or holds (or is) a project's or a job's
// folder: pi applies its AGENTS.md to every folder below, so the starter
// ("not a coding agent") would reach those pi tabs. No starter there; the
// Settings tab's Chat instructions row still offers Create.
chats_folder_too_wide :: proc(d: string) -> bool {
	if d == "" || d == "/" do return true
	home := os.get_env("HOME", context.temp_allocator)
	if home != "" && (d == home || d == real_path(home)) do return true
	for p in state.projects do if p.group == .Projects && p.machine == 0 && p.cwd != "" && path_under(p.cwd, d) do return true
	for f in jobs_folders() do if path_under(f, d) || path_under(real_path(f), d) do return true
	return false
}

// The chats folder's AGENTS.md (temp allocator).
chats_instructions_path :: proc() -> string {return fmt.tprintf("%s/AGENTS.md", chats_cwd())}

// At startup, setup and when the chats folder changes: the starter in a
// chats folder that exists and has no instructions file pi reads (never
// over a file: O_EXCL; never beside an AGENTS.override.md or CLAUDE.md,
// which pi would read instead); an unedited older starter is upgraded.
chats_instructions_ensure :: proc(today: string) {
	d := chats_cwd()
	if !os.is_dir(d) || chats_folder_too_wide(d) do return
	p := fmt.tprintf("%s/AGENTS.md", d)
	if path_kind(p) == .File {
		chats_instructions_upgrade(p, today, CHATS_AGENTS_OLD_STARTERS)
		return
	}
	if context_file(d) != "" do return
	f, err := os.open(p, {.Write, .Create, .Excl}, os.perm_number(0o644))
	if err != nil do return
	_, werr := os.write_string(f, CHATS_AGENTS_STARTER)
	os.close(f)
	if werr != nil do os.remove(p)
}

// An AGENTS.md that is byte for byte an older starter becomes the current
// one; the old text stays as <path>.bak-<today>. True when it replaced it.
chats_instructions_upgrade :: proc(path, today: string, olds: []string) -> bool {
	data, err := fsio_read_bytes(path, {max_bytes = 1 << 20, use_fsnap = false})
	if err != .None do return false
	old := false
	for x in olds do if string(data) == x do old = true
	if !old do return false
	bak := fmt.tprintf("%s.bak-%s", path, today)
	if os.exists(bak) do return false
	if os.write_entire_file(bak, data) != nil do return false
	return os.write_entire_file(path, transmute([]u8)string(CHATS_AGENTS_STARTER)) == nil
}
