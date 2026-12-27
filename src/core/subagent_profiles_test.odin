package core

// What the scripts (tests/cmd/subagent_*.cmd) cannot reach: the frontmatter helpers only an export
// uses, and the Claude plugin staged at a Claude tab's start (its folder, its GC, the restart a
// profile's change causes).

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

// home is the customization home until t ends.
sp_custom_home :: proc(t: ^testing.T, home: string) {
	heap := runtime.heap_allocator()
	testing.cleanup(t, proc(p: rawptr) {
		customization_home_override = (^string)(p)^
		free(p, runtime.heap_allocator())
	}, new_clone(customization_home_override, heap))
	customization_home_override = home
}

@(test)
subagent_frontmatter_helpers :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	defer free_all(context.temp_allocator)

	// the raw slug check (file stems, adopt and skills are not lowercased first, as create is)
	testing.expect(t, subagent_slug_valid("worker"), "simple slug valid")
	testing.expect(t, subagent_slug_valid("blender-artist_2"), "hyphen/underscore/digit slug valid")
	testing.expect(t, !subagent_slug_valid(""), "empty slug invalid")
	testing.expect(t, !subagent_slug_valid("-leading-dash"), "leading dash invalid")
	testing.expect(t, !subagent_slug_valid("UpperCase"), "uppercase invalid")
	testing.expect(t, !subagent_slug_valid("../escape"), "traversal invalid")
	testing.expect(t, !subagent_slug_valid(strings.repeat("a", 65, context.temp_allocator)), "over 64 chars invalid")

	// frontmatter stripped only when it is one: keyed (BOM, CRLF), empty; a rule or prose is body
	hr := "---\n\n# Heading\n\n---\nMore text"
	no_key := "---\njust plain prose\n---\nBody"
	for c in ([][2]string{{"---\n---\nHello", "Hello"}, {"\xef\xbb\xbf---\r\nname: reviewer\r\ntools: Bash\r\n---\r\nBody line", "Body line"}, {hr, hr}, {no_key, no_key}}) {
		testing.expect_value(t, subagent_strip_yaml_frontmatter(c[0]), c[1])
	}
	// the fence may end in blanks and tabs; a key may hold digits, `_` and `-` and have blanks before
	// its colon, but not start with a digit or `-` or be indented
	for c in ([][2]string{{"--- \t\nexclude-tools_2 \t: a\n---\t\nBody", "Body"}, {"---x\nname: a\n---\nB", "---x\nname: a\n---\nB"}, {"---\n2name: a\n---\nB", "---\n2name: a\n---\nB"}, {"---\n-name: a\n---\nB", "---\n-name: a\n---\nB"}, {"---\n  name: a\n---\nB", "---\n  name: a\n---\nB"}, {"---\nname a\n---\nB", "---\nname a\n---\nB"}}) {
		testing.expect_value(t, subagent_strip_yaml_frontmatter(c[0]), c[1])
	}

	// a round trip keeps comments, unknown keys and every field
	src := "---\n# User comment preserved\nname: blender-artist\ndescription: \"3D scene artist: lighting & shaders\"\nmode: writer\nmodel: antigravity/gemini-4-neon\nthinking: high\nfallbackModels:\n  - claude-bridge/claude-opus-5-5\n  - openai-codex/gpt-5.4\ncrossProvider: false\ntools: read, search, edit\nexcludeTools: [bash]\nskills: [blender-lighting, mesh-check]\nmcpServers: [blender]\nharnesses: [pi, claude, agy]\nprojects: [/Users/me/proj-a]\nasync: true\ntimeoutMs: 120000\ncustomFlag: keep-me\n---\n\nBuild clean scenes and verify lighting.\n"
	fm1, body1, has1 := subagent_parse_md(src, context.temp_allocator)
	testing.expect(t, has1 && fm1.has_cross_provider && !fm1.cross_provider && fm1.has_async && fm1.async && fm1.has_mcp_servers, "flags tracked")
	testing.expect_value(t, fmt.tprint(fm1.fallback_models, fm1.tools, fm1.exclude_tools, fm1.skills, fm1.harnesses, fm1.projects, fm1.timeout_ms), `["claude-bridge/claude-opus-5-5", "openai-codex/gpt-5.4"] ["read", "search", "edit"] ["bash"] ["blender-lighting", "mesh-check"] ["pi", "claude", "agy"] ["/Users/me/proj-a"] 120000`)
	ser := subagent_serialize_md(fm1, body1, context.temp_allocator)
	testing.expect(t, strings.contains(ser, "# User comment preserved") && strings.contains(ser, "customFlag: keep-me"), ser)
	fm2, body2, _ := subagent_parse_md(ser, context.temp_allocator)
	testing.expect(t, fm2.name == fm1.name && fm2.description == fm1.description && fm2.mode == fm1.mode && fm2.model == fm1.model && fm2.thinking == fm1.thinking && body2 == body1, ser)
	testing.expect(t, fm2.has_cross_provider && !fm2.cross_provider && fm2.has_async && fm2.async && fm2.timeout_ms == 120000, ser)
	plain_fm, plain_body, plain_has := subagent_parse_md("Just a plain body.\n\nSecond paragraph.\n", context.temp_allocator)
	testing.expect(t, !plain_has, "plain markdown has no frontmatter")
	testing.expect_value(t, subagent_serialize_md(plain_fm, plain_body, context.temp_allocator), "Just a plain body.\n\nSecond paragraph.\n")
	_, hr_body, hr_has := subagent_parse_md("---\n\n# Title\n", context.temp_allocator)
	testing.expect(t, !hr_has && hr_body == "---\n\n# Title", "a rule is not frontmatter")

	// portable tools per harness: allowed, disallowed
	port := Subagent_Frontmatter{mode = "writer", tools = []string{"read", "search", "edit", "execute", "web"}, exclude_tools = []string{"edit"}}
	ro_empty := Subagent_Frontmatter{mode = "read-only", exclude_tools = []string{"read", "search", "execute"}}
	agy_strict := Subagent_Frontmatter{mode = "writer", tools = []string{"Read", "Grep", "edit_file"}}
	Map :: struct {
		fm:              ^Subagent_Frontmatter,
		harness, tools, disallowed: string,
	}
	for c in ([]Map {
		{&port, "pi", "read,ls,grep,find,bash,web_search,source_check,fetch_content,get_search_content", "edit,write"},
		{&port, "claude", "Read,Grep,Glob,Bash,WebSearch,WebFetch", "Edit,Write,NotebookEdit"},
		{&port, "agy", "read_file,run_command,search_web", "edit_file,write_file"},
		{&port, "copilot", "read,ls,grep,glob,bash,web_search,web_fetch", "edit,write"},
		{&port, "codex", "read,search,shell,web_search", "edit,write"},
		{&agy_strict, "agy", "edit_file", ""},
		{&ro_empty, "claude", "", "Read,Grep,Glob,Bash,Edit,Write,NotebookEdit"},
	}) {
		tools, dis := subagent_map_tools_for_harness(c.fm^, c.harness, context.temp_allocator)
		testing.expect_value(t, strings.join(tools, ",", context.temp_allocator), c.tools)
		if c.fm != &agy_strict do testing.expect_value(t, strings.join(dis, ",", context.temp_allocator), c.disallowed)
	}

	// skill folders: the project's, then the notes', then the exported ones; a bad name never
	env := ir_env_begin(t, "subprof-skills")
	defer ir_env_end(&env)
	n_skill := fmt.tprintf("%s/skills/notes-skill", env.notes)
	p_skill := fmt.tprintf("%s/.deckhand/skills/proj-skill", env.proj_dir)
	h_skill := fmt.tprintf("%s/pi/exported-skill", skills_harness_export_root(context.temp_allocator))
	for d in ([]string{n_skill, p_skill, h_skill}) do tk_write(fmt.tprintf("%s/SKILL.md", d), "# Skill\n")
	resolved := subagent_resolve_skill_dirs([]string{"proj-skill", "notes-skill", "exported-skill", "missing-skill", "../bad"}, env.proj_dir, context.temp_allocator)
	testing.expect_value(t, strings.join(resolved, ",", context.temp_allocator), strings.join({p_skill, n_skill, h_skill}, ",", context.temp_allocator))
}

// The plugin a Claude tab starts with: a content-addressed folder with every file (bin/ runnable),
// the same folder while nothing changed, a new one with a customized profile (also through a notes
// folder reached by a link), and a profile file is a restart for the reload watch.
@(test)
subagent_claude_staged_plugin_and_reload :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	defer free_all(context.temp_allocator)

	env := ir_env_begin(t, "subprof-stage")
	defer ir_env_end(&env)
	testing.expect_value(t, claude_file_class(fmt.tprintf("%s/instructions/agents/reviewer.md", env.notes)), Claude_File_Class.Restart)
	claude_reload_build([]string{env.proj_dir}, .Claude)
	scope, watched := claude_reload_sources_for_test(.Claude)[fmt.tprintf("%s/instructions/agents/", env.notes)]
	testing.expect(t, watched && scope == "", "the agents folder is watched")
	claude_reload_build(nil, .Claude)

	real_notes := fmt.tprintf("%s/real_notes", env.root)
	os.make_directory_all(real_notes)
	testing.expect_value(t, posix.symlink(fmt.ctprintf("%s", real_notes), fmt.ctprintf("%s/notes_link", env.root)), posix.result.OK)
	state.settings.home_dir = fmt.aprintf("%s/notes_link", env.root)

	wd, _ := os.get_working_directory(context.temp_allocator)
	bundled := fmt.tprintf("%s/integrations/claude-code", wd)
	staged1 := claude_staged_plugin_dir(bundled, 0, context.temp_allocator)
	testing.expect(t, strings.contains(staged1, "/harness-skills/claude-deckhand/"), staged1)
	for f in ([]string{".claude-plugin/plugin.json", "hooks/hooks.json", "skills/deckhand/SKILL.md", "bin/deckhand"}) do testing.expectf(t, os.exists(fmt.tprintf("%s/%s", staged1, f)), "%s staged", f)
	bin_st: posix.stat_t
	testing.expect_value(t, posix.stat(fmt.ctprintf("%s/bin/deckhand", staged1), &bin_st), posix.result.OK)
	testing.expect(t, .IXUSR in bin_st.st_mode, "bin/deckhand is executable")
	testing.expect_value(t, claude_staged_plugin_dir(bundled, 0, context.temp_allocator), staged1)

	r := run_command(Subagent_Profile_Set{role = "researcher", text = string("Verify primary RFCs first.\n")}, Caller{kind = .UI})
	testing.expect(t, r.ok, r.error)
	staged2 := claude_staged_plugin_dir(bundled, 0, context.temp_allocator)
	testing.expect(t, staged2 != staged1 && os.exists(staged1), "a new folder; the fresh old one stays")
	res, _ := os.read_entire_file(fmt.tprintf("%s/agents/researcher.md", staged2), context.temp_allocator)
	testing.expect(t, strings.contains(string(res), "Verify primary RFCs first."), string(res))

}

@(test)
subagent_claude_staged_gc_grace_and_live_tabs :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	defer free_all(context.temp_allocator)

	env := ir_env_begin(t, "subprof-gc")
	defer ir_env_end(&env)

	old_override := claude_staged_gc_max_age_override
	claude_staged_gc_max_age_override = 3600 // 1 hour deterministic grace window
	defer claude_staged_gc_max_age_override = old_override

	wd, _ := os.get_working_directory(context.temp_allocator)
	bundled := fmt.tprintf("%s/integrations/claude-code", wd)
	ui := Caller{kind = .UI}

	set_dir_mtime :: proc(t: ^testing.T, dir: string, ts: i64) {
		times := [2]posix.timespec{{tv_sec = posix.time_t(ts)}, {tv_sec = posix.time_t(ts)}}
		testing.expectf(t, posix.utimensat(posix.AT_FDCWD, fmt.ctprintf("%s", dir), &times, {.SYMLINK_NOFOLLOW}) == .OK, "backdate %s", dir)
	}
	now_sec := time.now()._nsec / 1_000_000_000

	// (a) a fresh untracked folder (a held Claude tab's, after a core restart) stays when a new one is staged
	staged1 := claude_staged_plugin_dir(bundled, 0, context.temp_allocator)
	testing.expect(t, run_command(Subagent_Profile_Set{role = "reviewer", text = string("Custom reviewer v1\n")}, ui).ok, "customize reviewer")
	staged2 := claude_staged_plugin_dir(bundled, 0, context.temp_allocator)
	testing.expect(t, staged2 != staged1 && os.exists(staged1), "fresh untracked staged1 NOT deleted during grace window")

	// (b) reusing a backdated folder makes it fresh
	set_dir_mtime(t, staged1, now_sec - 7200)
	testing.expect(t, run_command(Subagent_Profile_Set{role = "reviewer", reset = true}, ui).ok, "reset reviewer")
	testing.expect_value(t, claude_staged_plugin_dir(bundled, 0, context.temp_allocator), staged1)
	st: posix.stat_t
	testing.expect_value(t, posix.lstat(fmt.ctprintf("%s", staged1), &st), posix.result.OK)
	testing.expect(t, now_sec - i64(st.st_mtim.tv_sec) < 60, "reusing staged1 refreshed its mtime")

	// (c) an untracked folder older than the grace window is collected
	set_dir_mtime(t, staged1, now_sec - 7200)
	testing.expect(t, run_command(Subagent_Profile_Set{role = "reviewer", text = string("Custom reviewer v1\n")}, ui).ok, "re-apply custom reviewer")
	testing.expect_value(t, claude_staged_plugin_dir(bundled, 0, context.temp_allocator), staged2)
	testing.expect(t, !os.exists(staged1), "expired untracked staged1 IS deleted by GC")

	// (d) a running Claude tab's folder is never collected, however old
	tab_id: u64 = 998877
	tabs := make([dynamic]Tab)
	append(&tabs, Tab{id = tab_id, kind = Agent_Tab{harness = .Claude}, status = .Running, cwd = env.proj_dir})
	append(&state.open_sessions, Open_Session{id = tab_id, tabs = tabs})
	defer {
		subagent_staged_forget(.Claude, tab_id)
		s := pop(&state.open_sessions)
		delete(s.tabs)
	}
	testing.expect_value(t, claude_staged_plugin_dir(bundled, tab_id, context.temp_allocator), staged2)
	set_dir_mtime(t, staged2, now_sec - 7200)
	testing.expect(t, run_command(Subagent_Profile_Set{role = "worker", text = string("Custom worker v2\n")}, ui).ok, "customize worker")
	testing.expect(t, claude_staged_plugin_dir(bundled, 0, context.temp_allocator) != staged2 && os.exists(staged2), "tracked dir for a live Claude tab NEVER deleted")
}

// Seeding a role's default text or resetting it unchanged is no restart for Claude tabs; an edit is.
@(test)
subagent_claude_reload_effective_digest_no_false_restart :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	defer free_all(context.temp_allocator)

	env := ir_env_begin(t, "subprof-reload-digest")
	defer ir_env_end(&env)
	prev_claude := state.reload.claude
	defer {
		state.reload.claude = prev_claude
		claude_reload_watch_reset()
	}
	state.reload.claude = {}
	claude_reload_watch_reset()
	tabs := make([dynamic]Tab)
	append(&tabs, Tab{id = 998801, kind = Agent_Tab{harness = .Claude}, status = .Running, cwd = env.proj_dir})
	append(&state.open_sessions, Open_Session{id = 998801, tabs = tabs})
	defer {
		s := pop(&state.open_sessions)
		delete(s.tabs)
	}

	ui := Caller{kind = .UI}
	claude_reload_poll_now(.Claude)
	gen_base := state.reload.claude.gen
	d0 := subagent_profiles_claude_effective_digest()
	m, _ := subagent_role_meta("reviewer")
	seed := run_command(Subagent_Profile_Set{role = "reviewer", text = subagent_load_role_profile(m).default_text}, ui)
	testing.expect(t, seed.ok, seed.error)
	rev_path := fmt.tprintf("%s/instructions/agents/reviewer.md", env.notes)
	testing.expect_value(t, subagent_profiles_claude_effective_digest(), d0)
	claude_reload_note_save(rev_path)
	claude_reload_poll_now(.Claude)
	testing.expect_value(t, state.reload.claude.gen, gen_base)

	testing.expect(t, run_command(Subagent_Profile_Set{role = "reviewer", reset = true}, ui).ok, "reset unmodified reviewer")
	testing.expect_value(t, subagent_profiles_claude_effective_digest(), d0)
	claude_reload_poll_now(.Claude)
	testing.expect_value(t, state.reload.claude.gen, gen_base)

	// an editor's save
	tk_write(rev_path, "Always audit integer overflow.\n")
	testing.expect(t, subagent_profiles_claude_effective_digest() != d0, "an edit changes the digest")
	claude_reload_poll_now(.Claude)
	testing.expect(t, state.reload.claude.gen > gen_base, "an edit is a restart for Claude tabs")
}

// Regression: subagent_attach_shadowing keeps intermediate prof_shadows/cust_shadows scratch arrays
// on temp_allocator so managed-vs-native shadowing and cross-harness collisions leak zero heap memory.
@(test)
subagent_attach_shadowing_no_heap_leak :: proc(t: ^testing.T) {
	defer free_all(context.temp_allocator)

	profiles := [2]Subagent_Profile_View {
		{
			slug       = "reviewer",
			scope_kind = "global",
			path       = "/notes/instructions/agents/reviewer.md",
		},
		{
			slug         = "auditor",
			scope_kind   = "project",
			project_path = "/work/demo-proj",
			path         = "/work/demo-proj/.deckhand/agents/auditor.md",
			harnesses    = []string{"pi", "claude"},
		},
	}
	customs := [5]Subagent_Custom_File {
		{
			harness    = "pi",
			name       = "Reviewer",
			path       = "/home/.pi/agent/agents/Reviewer.md",
			scope_kind = "global",
			account    = "default",
		},
		{
			harness    = "claude",
			name       = "reviewer",
			path       = "/home/.claude/agents/reviewer.md",
			scope_kind = "global",
			account    = "work",
		},
		{
			harness      = "claude",
			name         = "auditor",
			path         = "/work/demo-proj/.claude/agents/auditor.md",
			scope_kind   = "project",
			project_path = "/work/demo-proj",
			account      = "demo-proj",
		},
		{
			harness    = "pi",
			name       = "helper",
			path       = "/home/.pi/agent/agents/helper.md",
			scope_kind = "global",
			account    = "default",
		},
		{
			harness    = "codex",
			name       = "Helper",
			path       = "/home/.codex/agents/Helper.toml",
			scope_kind = "global",
			account    = "default",
		},
	}

	subagent_attach_shadowing(profiles[:], customs[:], context.allocator)
	defer {
		for p in profiles do delete(p.shadowed_by)
		for cf in customs do delete(cf.shadows)
	}

	// Managed-vs-native shadowing
	testing.expect_value(t, len(profiles[0].shadowed_by), 2)
	testing.expect_value(t, profiles[0].shadowed_by[0].harness, "pi")
	testing.expect_value(t, profiles[0].shadowed_by[0].pi_native_wins, true)
	testing.expect_value(t, profiles[0].shadowed_by[0].reason, "shadows_deckhand")
	testing.expect_value(t, profiles[0].shadowed_by[1].harness, "claude")
	testing.expect_value(t, profiles[0].shadowed_by[1].pi_native_wins, false)
	testing.expect_value(t, len(profiles[1].shadowed_by), 1)
	testing.expect_value(t, profiles[1].shadowed_by[0].reason, "shadows_deckhand")

	// Managed shadowing + cross-harness collisions on native agents
	testing.expect(t, customs[0].already_in_deckhand && customs[1].already_in_deckhand && customs[2].already_in_deckhand, "matched customs flagged")
	testing.expect(t, !customs[3].already_in_deckhand && !customs[4].already_in_deckhand, "unmanaged customs stay unflagged")
	testing.expect_value(t, len(customs[0].shadows), 2)
	testing.expect_value(t, customs[0].shadows[0].reason, "shadows_deckhand")
	testing.expect_value(t, customs[0].shadows[0].account, "global")
	testing.expect_value(t, customs[0].shadows[1].reason, "cross_harness_collision")
	testing.expect_value(t, customs[0].shadows[1].harness, "claude")
	testing.expect_value(t, len(customs[1].shadows), 2)
	testing.expect_value(t, customs[1].shadows[0].reason, "shadows_deckhand")
	testing.expect_value(t, customs[1].shadows[1].reason, "cross_harness_collision")
	testing.expect_value(t, customs[1].shadows[1].harness, "pi")
	testing.expect_value(t, len(customs[2].shadows), 1)
	testing.expect_value(t, customs[2].shadows[0].account, "demo-proj")
	testing.expect_value(t, customs[2].shadows[0].reason, "shadows_deckhand")
	testing.expect_value(t, len(customs[3].shadows), 1)
	testing.expect_value(t, customs[3].shadows[0].reason, "cross_harness_collision")
	testing.expect_value(t, customs[3].shadows[0].harness, "codex")
	testing.expect_value(t, len(customs[4].shadows), 1)
	testing.expect_value(t, customs[4].shadows[0].reason, "cross_harness_collision")
	testing.expect_value(t, customs[4].shadows[0].harness, "pi")

	// Also verify default temp_allocator mode leaves zero heap allocations.
	profiles_tmp := profiles
	customs_tmp := customs
	for &p in profiles_tmp do p.shadowed_by = nil
	for &cf in customs_tmp do cf.shadows = nil
	subagent_attach_shadowing(profiles_tmp[:], customs_tmp[:])
	testing.expect_value(t, len(profiles_tmp[0].shadowed_by), 2)
	testing.expect_value(t, len(customs_tmp[3].shadows), 1)
}
