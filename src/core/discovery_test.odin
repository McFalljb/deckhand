package core

// On-demand native third-party discovery worker tests (Step 3 PR 3.2):
// Verifies:
// - discovery_check() invariants, immutable snapshot publication, and clean shutdown with
//   0 leaks under mem.Tracking_Allocator.
// - Zero native discovery disk I/O and 0 scans on .Sessions, .Files, .Jobs, and Atlas
//   (including with a browser client attached via ui_supervisor_running()).
// - tabs.applied and tabs.project_tools immediately reflect managed library items from
//   library_store, plus cached native items once scanned (never triggering on .Sessions).
// - Triggering on .Tools / .Inventory / .Project_Settings / settings_focus / setup /
//   focus-project switch / Rescan / adoption mutation populates all 5 native families and
//   bumps ui_control_plane_input_moved().
// - Credential hard-link refusal in native discovery.
// - Coalescing & cancellation on rapid project switches without races or memory leaks.

import "base:runtime"
import "core:fmt"
import "core:mem"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"

when ODIN_TEST {
	@(private = "file")
	DISC_SECRET :: "disc-secret-token-9876543210"

	@(private = "file")
	Disc_Fix :: struct {
		using ir:   IR_Env,
		proj_b:     string,
		home_dir:   string,
		pi_dir:     string,
		claude_dir: string,
		codex_dir:  string,
		pi_auth:    string,
	}

	@(private = "file")
	disc_fix :: proc(t: ^testing.T, tag: string) -> (f: Disc_Fix) {
		f.ir = ir_env_begin(t, tag)
		f.proj_b = fmt.tprintf("%s/proj-b", f.root)
		f.home_dir = fmt.tprintf("%s/home", f.root)
		f.pi_dir = fmt.tprintf("%s/.pi/agent", f.home_dir)
		f.claude_dir = fmt.tprintf("%s/.claude", f.home_dir)
		f.codex_dir = fmt.tprintf("%s/.codex", f.home_dir)
		f.pi_auth = fmt.tprintf("%s/auth.json", f.pi_dir)

		os.make_directory_all(f.proj_b)
		append(&state.projects, Project{id = 43, name = "b", cwd = f.proj_b})
		tk_env(t, "HOME", f.home_dir)
		tk_env(t, "PI_CODING_AGENT_DIR", f.pi_dir)
		tk_env(t, "CLAUDE_CONFIG_DIR", f.claude_dir)
		tk_env(t, "CODEX_HOME", f.codex_dir)
		tk_env(t, "COPILOT_HOME", fmt.tprintf("%s/.copilot", f.home_dir))
		tk_env(t, "PATH", "/usr/bin:/bin")

		w08_reset(f.data_root)
		customization_home_override = f.home_dir
		catalog_skill_source, catalog_native_sources = true, true
		ui_window_view_free()
		discovery_reset()
		testing.cleanup(t, proc(_: rawptr) {
			for start := time.tick_now(); scan_thread != nil && time.tick_since(start) < 5 * time.Second; {
				inbox_drain()
				if scan_thread != nil do time.sleep(time.Millisecond)
			}
			discovery_test_step_hook = nil
			ui_window_view_free()
			discovery_reset()
			customization_home_override = ""
			catalog_skill_source, catalog_native_sources = true, true
			w08_reset()
		}, nil)

		write :: proc(t: ^testing.T, path, text: string) {
			testing.expect(t, tk_write(path, text), path)
		}

		// Credential file + hard-linked leak attempts (must NEVER be read or projected).
		write(t, f.pi_auth, fmt.tprintf(`{"token":"%s"}`, DISC_SECRET))

		// Managed library items (library_store, always available immediately on .Sessions).
		write(t, fmt.tprintf("%s/instructions/AGENTS.md", f.notes), "- managed shared rule\n")
		write(t, fmt.tprintf("%s/skills/managed-sk/SKILL.md", f.notes), "---\nname: managed-sk\ndescription: Managed skill\n---\nBody.\n")
		write(t, fmt.tprintf("%s/AGENTS.md", f.proj_dir), "# project a managed\n")
		write(t, fmt.tprintf("%s/AGENTS.md", f.proj_b), "# project b managed\n")

		// Family 1: Native instructions + workspace a.native_files + hard-linked credential.
		write(t, fmt.tprintf("%s/AGENTS.md", f.pi_dir), "# pi native global\n")
		write(t, fmt.tprintf("%s/CLAUDE.md", f.claude_dir), "# claude native global\n")
		write(t, fmt.tprintf("%s/CLAUDE.md", f.proj_dir), "# proj a native claude\n")
		write(t, fmt.tprintf("%s/CLAUDE.md", f.proj_b), "# proj b native claude\n")
		write(t, fmt.tprintf("%s/.github/instructions/style-a.instructions.md", f.proj_dir), "# style a\n")
		write(t, fmt.tprintf("%s/.github/instructions/style-b.instructions.md", f.proj_b), "# style b\n")
		testing.expect(t, posix.link(
			strings.clone_to_cstring(f.pi_auth, context.temp_allocator),
			fmt.ctprintf("%s/.github/instructions/leak.instructions.md", f.proj_dir),
		) == .OK, "hard-link credential in .github")

		// Family 2: Native skills (global + project).
		write(t, fmt.tprintf("%s/skills/native-global-sk/SKILL.md", f.claude_dir), "---\nname: native-global-sk\ndescription: Global native skill\n---\nBody.\n")
		write(t, fmt.tprintf("%s/.github/skills/native-proj-sk/SKILL.md", f.proj_dir), "---\nname: native-proj-sk\ndescription: Proj native skill\n---\nBody.\n")

		// Family 3: Native Crew profiles (global + project).
		write(t, fmt.tprintf("%s/agents/native-scout.md", f.claude_dir), "---\ndescription: Global native scout\n---\nScout body.\n")
		write(t, fmt.tprintf("%s/.claude/agents/proj-helper.md", f.proj_dir), "---\ndescription: Project helper\n---\nHelper body.\n")

		// Family 4: Native prompt folders (global + project).
		write(t, fmt.tprintf("%s/prompts/global-prompt.md", f.pi_dir), "Global prompt body.\n")
		write(t, fmt.tprintf("%s/.claude/commands/proj-prompt.md", f.proj_dir), "Proj prompt body.\n")

		// Family 5: Codex plugins + Codex config.toml MCP servers.
		os.make_directory_all(fmt.tprintf("%s/plugins/cache/mkt/codex-plug/1.2.0", f.codex_dir))
		write(t, fmt.tprintf("%s/config.toml", f.codex_dir), "[mcp_servers.codex_alpha]\ncommand = \"secret-cmd\"\ntoken = \"sk-1234567890\"\n")

		return
	}

	// Zero native discovery disk I/O on .Sessions, .Files, .Jobs, and Atlas — including when a
	// browser client is attached (ui_supervisor_running() == true). tabs.applied and
	// tabs.project_tools immediately reflect managed library items from library_store, and
	// include cached native items only after discovery has run on a discovery view.
	@(test)
	discovery_zero_io_on_sessions_and_browser :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := disc_fix(t, "disc-zero-sess")

		// Attach a simulated browser UI host process id to prove browser on .Sessions does NOT
		// trigger settings or native discovery via ui_supervisor_wants_settings().
		saved_pid := ui_sup.pid
		ui_sup.pid = 99999
		defer ui_sup.pid = saved_pid
		testing.expect(t, ui_supervisor_running(), "browser UI host attached")

		// Non-discovery views: .Sessions, .Files, .Jobs, Atlas (selected_project = 0), shortcuts.
		for v in ([]struct {tab: Left_Tab, focus: string, proj: u64}{
			{.Sessions, "", 42},
			{.Sessions, "", 43},
			{.Files, "", 42},
			{.Jobs, "", 42},
			{.Sessions, "", 0},
			{.Sessions, "shortcuts", 42},
		}) {
			state.layout.left_tab = v.tab
			state.focus_widget = v.focus
			state.selected_project = v.proj
			testing.expect(t, !ui_supervisor_wants_discovery(), "non-discovery view must not want discovery")
			if v.focus != "shortcuts" {
				testing.expect(t, !ui_supervisor_wants_settings(), "browser on non-settings view must not force settings")
			}
			_ = ui_window_view()
		}
		testing.expect_value(t, discovery_stats().scans, 0)
		testing.expect_value(t, discovery_stats().requests, 0)
		testing.expect_value(t, discovery_check(), "")

		// Verify 0 disk I/O on native discovery paths during warm .Sessions gathers (ui_cp_catalog + ui_cp_instructions).
		state.layout.left_tab = .Sessions
		state.focus_widget = ""
		state.selected_project = 42
		// Warm library_store slots first.
		_ = ui_control_plane_gather(atlas = false, settings = false)
		// Stall every native third-party root so ANY touch on them would register a stall hit!
		for native_dir in ([]string{f.pi_dir, f.claude_dir, f.codex_dir, fmt.tprintf("%s/.github", f.proj_dir)}) {
			frame_io_stall_set(native_dir, time.Millisecond)
			cp := ui_control_plane_gather(atlas = false, settings = false)
			hits := frame_io_stall_release()
			testing.expectf(t, hits == 0, "native dir %s was touched %d times on .Sessions!", native_dir, hits)
			// Managed library items still project immediately on .Sessions!
			has_managed_skill := false
			for tool in cp.tools do if tool.global.id == "skill:managed-sk" do has_managed_skill = true
			testing.expect(t, has_managed_skill, "managed skill immediately present on .Sessions")
			has_native_prompt := false
			for tool in cp.tools do if tool.global.id == "prompt:pi:global-prompt" || tool.global.id == "prompt:claude:proj-prompt" do has_native_prompt = true
			testing.expect(t, !has_native_prompt, "unscanned native prompts not loaded on .Sessions")
			// tabs.applied immediately reflects managed instruction + managed skill layers.
			cp.harness = "pi"
			cp.applied = uv_applied_evidence(&cp)
			testing.expect(t, strings.contains(cp.applied, `"name":"AGENTS.md","source":"global"`), cp.applied)
			testing.expect(t, strings.contains(cp.applied, `"name":"managed-sk"`), cp.applied)
			testing.expect(t, !strings.contains(cp.applied, "style-a.instructions.md"), "unscanned native instruction absent on .Sessions")
		}
		testing.expect_value(t, discovery_stats().scans, 0)

		// Now open .Tools once so discovery runs, then return to .Sessions: cached native items
		// now appear on .Sessions without triggering any new scan!
		state.layout.left_tab = .Tools
		_ = ui_window_view()
		testing.expect(t, discovery_flush_for_test(), "discovery finished on .Tools")
		scans_after_tools := discovery_stats().scans
		testing.expect(t, scans_after_tools >= 1, "sometimes: .Tools triggered native discovery")

		state.layout.left_tab = .Sessions
		cp_after := ui_control_plane_gather(atlas = false, settings = false)
		has_cached_prompt := false
		for tool in cp_after.tools do if tool.global.id == "prompt:claude:proj-prompt" do has_cached_prompt = true
		testing.expect(t, has_cached_prompt, "cached native prompt shows on .Sessions after .Tools scanned")
		testing.expect_value(t, discovery_stats().scans, scans_after_tools)
		testing.expect_value(t, discovery_check(), "")
	}

	// Triggering on .Tools / .Inventory / .Project_Settings / settings_focus / setup /
	// focus-project switch / Rescan / adoption mutation populates all 5 native families,
	// bumps ui_control_plane_input_moved(), and refuses hard-linked credentials.
	@(test)
	discovery_triggers_and_all_five_families :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := disc_fix(t, "disc-triggers")

		// Check all discovery view predicates.
		for tc in ([]struct {tab: Left_Tab, focus: string, want: bool}{
			{.Sessions, "", false},
			{.Files, "", false},
			{.Jobs, "", false},
			{.Sessions, "shortcuts", false},
			{.Tools, "", true},
			{.Inventory, "", true},
			{.Project_Settings, "", true},
			{.Sessions, "settings", true},
			{.Sessions, "settings_tools", true},
			{.Sessions, "settings_crew", true},
			{.Sessions, "settings_instructions", true},
			{.Sessions, "setup", true},
		}) {
			state.layout.left_tab, state.focus_widget = tc.tab, tc.focus
			testing.expectf(t, ui_supervisor_wants_discovery() == tc.want, "tab=%v focus=%q", tc.tab, tc.focus)
		}

		// 1. Open .Tools on project 42 -> worker populates all 5 families and bumps inputs!
		state.layout.left_tab = .Tools
		state.focus_widget = ""
		state.selected_project = 42
		inputs_before := sync.atomic_load(&ui_control_plane_input_rev[.Catalog])
		_ = ui_window_view()
		testing.expect(t, discovery_flush_for_test(), "Tools discovery settled")
		testing.expect(t, sync.atomic_load(&ui_control_plane_input_rev[.Catalog]) > inputs_before, "publish bumped ui_control_plane_input_moved")

		cp := ui_window_view()
		// Family 1: Native instructions + workspace native_files (and credential hard-link refused).
		cp_str := fmt.tprintf("%v", cp.plans)
		testing.expect(t, strings.contains(cp_str, "style-a.instructions.md"), "Family 1: project copilot instruction")
		testing.expect(t, strings.contains(cp_str, fmt.tprintf("%s/CLAUDE.md", f.proj_dir)), "Family 1: workspace CLAUDE.md native_file")
		testing.expect(t, !strings.contains(cp_str, "leak.instructions.md"), "Family 1: hard-linked credential refused")
		testing.expect(t, !strings.contains(cp_str, DISC_SECRET), "Family 1: secret bytes never loaded")

		// Family 2: Native skills (global + project).
		sk_str := fmt.tprintf("%v", cp.skills.native_skills)
		testing.expect(t, strings.contains(sk_str, "native-global-sk"), "Family 2: global native skill")
		testing.expect(t, strings.contains(sk_str, "native-proj-sk"), "Family 2: project native skill")

		// Family 3: Native Crew profiles (global + project).
		pr_str := fmt.tprintf("%v", cp.profiles.custom_files)
		testing.expect(t, strings.contains(pr_str, "native-scout"), "Family 3: global native Crew profile")
		testing.expect(t, strings.contains(pr_str, "proj-helper"), "Family 3: project native Crew profile")

		// Family 4: Native prompts (global + project).
		has_gprompt, has_pprompt := false, false
		for tool in cp.tools {
			if tool.global.id == "prompt:pi:global-prompt" do has_gprompt = true
			if tool.global.id == "prompt:claude:proj-prompt" do has_pprompt = true
		}
		testing.expect(t, has_gprompt && has_pprompt, "Family 4: global and project native prompts")

		// Family 5: Codex plugins + Codex config.toml MCP names (without secret values).
		pl_str := fmt.tprintf("%v", cp.plugins)
		mcp_str := fmt.tprintf("%v", cp.mcp)
		testing.expect(t, strings.contains(pl_str, "codex-plug@mkt"), "Family 5: Codex plugin")
		testing.expect(t, strings.contains(mcp_str, "codex_alpha"), "Family 5: Codex MCP server name")
		testing.expect(t, !strings.contains(mcp_str, "secret-cmd") && !strings.contains(mcp_str, "sk-1234567890"), "Family 5: no config values leaked")

		// 2. Focus-project switch while .Tools is open scans project 43!
		inputs_before = sync.atomic_load(&ui_control_plane_input_rev[.Catalog])
		state.selected_project = 43
		_ = ui_window_view()
		testing.expect(t, discovery_flush_for_test(), "focus-project switch discovery settled")
		testing.expect(t, sync.atomic_load(&ui_control_plane_input_rev[.Catalog]) > inputs_before, "project switch bumped inputs")
		cp_b := ui_window_view()
		cp_b_str := fmt.tprintf("%v", cp_b.plans)
		testing.expect(t, strings.contains(cp_b_str, "style-b.instructions.md"), "proj b copilot instruction discovered on focus switch")
		testing.expect(t, !strings.contains(cp_b_str, "style-a.instructions.md"), "proj a instruction not leaked into proj b")

		// 3. Rescan picks up a newly written native file and bumps inputs.
		new_prompt := fmt.tprintf("%s/prompts/after-rescan.md", f.pi_dir)
		testing.expect(t, tk_write(new_prompt, "Rescanned prompt.\n"))
		inputs_before = sync.atomic_load(&ui_control_plane_input_rev[.Catalog])
		r_rescan := run_command(Rescan{}, {kind = .UI})
		testing.expect(t, r_rescan.ok, r_rescan.error)
		testing.expect(t, discovery_flush_for_test(), "Rescan discovery settled")
		testing.expect(t, sync.atomic_load(&ui_control_plane_input_rev[.Catalog]) > inputs_before, "Rescan bumped inputs")
		cp_rescan := ui_window_view()
		has_rescanned := false
		for tool in cp_rescan.tools do if tool.global.id == "prompt:pi:after-rescan" do has_rescanned = true
		testing.expect(t, has_rescanned, "Rescan discovered new native prompt")

		// 4. Native-file mutation (Prompt_Create) invalidates, re-discovers, and bumps inputs.
		inputs_before = sync.atomic_load(&ui_control_plane_input_rev[.Catalog])
		r_pc := run_command(Prompt_Create{harness = "pi", scope = "global", name = "created-prompt"}, {kind = .UI})
		testing.expect(t, r_pc.ok, r_pc.error)
		testing.expect(t, discovery_flush_for_test(), "Prompt_Create discovery settled")
		testing.expect(t, sync.atomic_load(&ui_control_plane_input_rev[.Catalog]) > inputs_before, "Prompt_Create bumped inputs")
		cp_pc := ui_window_view()
		has_created := false
		for tool in cp_pc.tools do if tool.global.id == "prompt:created-prompt" do has_created = true
		testing.expect(t, has_created, "Prompt_Create reflected in catalog view")

		// 5. Adoption mutation (Skill_Adopt dry-run -> execute with archive_source) invalidates & re-discovers cleanly.
		sk_src := fmt.tprintf("%s/skills/native-global-sk", f.claude_dir)
		r_prev := run_command(Skill_Adopt{source_path = sk_src, archive_source = true}, {kind = .UI})
		testing.expect(t, r_prev.ok, r_prev.error)
		digest := json_path(r_prev.data, "digest")
		testing.expect(t, digest != "", r_prev.data)
		inputs_before = sync.atomic_load(&ui_control_plane_input_rev[.Catalog])
		r_ad := run_command(Skill_Adopt{
			source_path     = sk_src,
			archive_source  = true,
			expected_digest = digest,
		}, {kind = .UI})
		testing.expect(t, r_ad.ok, r_ad.error)
		testing.expect(t, discovery_flush_for_test(), "Skill_Adopt discovery settled")
		testing.expect(t, sync.atomic_load(&ui_control_plane_input_rev[.Catalog]) > inputs_before, "Skill_Adopt bumped inputs")
		cp_ad := ui_window_view()
		testing.expect(t, !strings.contains(fmt.tprintf("%v", cp_ad.skills.native_skills), "native-global-sk"), "adopted+archived native skill removed from cached discovery")
		testing.expect_value(t, discovery_check(), "")
	}

	// Rapid project switches coalesce pending jobs and cancel stale in-flight work cleanly,
	// ending with the final project's snapshot, valid discovery_check(), and ZERO memory leaks
	// under mem.Tracking_Allocator after discovery_stop().
	@(test)
	discovery_coalescing_cancellation_and_zero_leaks :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := disc_fix(t, "disc-coalesce")

		track: mem.Tracking_Allocator
		mem.tracking_allocator_init(&track, runtime.heap_allocator())
		defer mem.tracking_allocator_destroy(&track)
		discovery_reset()
		discovery_test_allocator = mem.tracking_allocator(&track)
		defer {
			discovery_test_step_hook = nil
			discovery_reset()
			discovery_test_allocator = {}
		}

		// Create 5 workspaces so rapid switches exercise both coalescing and cancellation.
		ws_list: [5]string
		for i in 0 ..< len(ws_list) {
			d := fmt.tprintf("%s/rapid-%d", f.root, i)
			os.make_directory_all(d)
			testing.expect(t, tk_write(fmt.tprintf("%s/.github/instructions/r%d.instructions.md", d, i), fmt.tprintf("# rapid %d\n", i)))
			append(&state.projects, Project{id = u64(100 + i), name = fmt.tprintf("rapid-%d", i), cwd = d})
			ws_list[i] = d
		}

		// Slow down the first worker step slightly so subsequent requests overtake it (coalesce/cancel).
		@(static) hook_hits: int
		hook_hits = 0
		discovery_test_step_hook = proc(job_gen: u64, workspace: string) {
			if sync.atomic_add(&hook_hits, 1) == 0 {
				time.sleep(15 * time.Millisecond)
			}
		}

		for ws in ws_list {
			discovery_want(ws, force = true)
		}
		testing.expect(t, discovery_flush_for_test(), "rapid switch burst settled")
		discovery_test_step_hook = nil

		st := discovery_stats()
		testing.expectf(t, st.coalesced > 0 || st.cancelled > 0, "sometimes: rapid switches coalesced (%d) or cancelled (%d)", st.coalesced, st.cancelled)
		testing.expect(t, st.published >= 1, "final snapshot published")
		testing.expect_value(t, discovery_check(), "")

		// Final workspace's native instruction is present in the published snapshot.
		last_ws := ws_list[len(ws_list) - 1]
		ins, _, have_ws := discovery_cached_instructions(last_ws, true)
		testing.expect(t, have_ws, "final workspace cached")
		found_last := false
		for item in ins do if strings.contains(item.info.source_path, "r4.instructions.md") do found_last = true
		testing.expect(t, found_last, "final workspace native instruction present")

		// Synchronous test helper also populates cleanly with zero leaks.
		discovery_invalidate()
		testing.expect_value(t, discovery_live_arenas(), 0)
		testing.expect_value(t, discovery_check(), "")
		discovery_run_sync_for_test(f.proj_dir)
		testing.expect_value(t, discovery_check(), "")
		ins_sync, _, have_sync := discovery_cached_instructions(f.proj_dir, true)
		testing.expect(t, have_sync && len(ins_sync) > 0, "sync helper populated snapshot")

		// Clean shutdown frees every arena, job, and heap map (0 leaked allocations!).
		discovery_stop()
		testing.expect_value(t, discovery_live_arenas(), 0)
		testing.expect_value(t, discovery_check(), "")
		testing.expect_value(t, len(track.allocation_map), 0)
		testing.expect_value(t, len(track.bad_free_array), 0)
	}

	// Regression (P0): background discovery worker must NEVER call settings_credential_name /
	// credential_path / live_cred_marks (which read mutable main-thread state and mutate the
	// unsynchronized global live_marks cache). It must match credentials purely via job.creds
	// and its worker-local Credential_Mark_Cache.
	@(test)
	discovery_worker_no_live_cred_race :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := disc_fix(t, "disc-no-cred-race")

		// Add a Claude-marked directory containing a fake credential file so folder-marker
		// checks execute on the worker thread, plus a credential-named .md prompt (id_rsa.md)
		// that passes the .md/non-dot/catalog_id_ok checks and is refused ONLY by disc_cred_match_path.
		marked_dir := fmt.tprintf("%s/marked-claude", f.home_dir)
		testing.expect(t, tk_write(fmt.tprintf("%s/.credentials.json", marked_dir), `{"secret":"1"}`))
		testing.expect(t, tk_write(fmt.tprintf("%s/prompts/hidden.md", f.pi_dir), "ok\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/prompts/id_rsa.md", f.pi_dir), "secret key prompt\n"))

		live_cred_marks_forget()
		testing.expect(t, !live_cred_marks_touched(), "precondition: live_marks untouched")

		discovery_want(f.proj_dir, force = true)
		testing.expect(t, discovery_flush_for_test(), "worker scan settled")
		testing.expect(t, !live_cred_marks_touched(), "worker must never touch main-thread live_cred_marks")

		// Verify normal prompt was discovered while credential-named .md prompt was refused by the worker's snapshot matcher.
		prompts, ok := discovery_cached_prompts()
		testing.expect(t, ok, "prompts cached")
		saw_normal := false
		for p in prompts {
			if p.name == "hidden" do saw_normal = true
			testing.expectf(t, !strings.contains(p.origin, "id_rsa.md"), "credential .md prompt must be refused: %s", p.origin)
		}
		testing.expect(t, saw_normal, "non-credential prompt hidden.md was scanned")
		ins, _, have_ws := discovery_cached_instructions(f.proj_dir, true)
		testing.expect(t, have_ws, "workspace instructions cached")
		for item in ins {
			testing.expectf(t, !strings.contains(item.info.source_path, "leak.instructions.md"), "hard-linked credential refused")
		}
		testing.expect_value(t, discovery_check(), "")
	}

	// Regression (P1): FS events delivered via core_note_fs_events must invalidate warm
	// discovery snapshots when native files change, re-triggering a background scan only
	// while a discovery view is open (never on .Sessions), and ignoring unrelated code edits.
	@(test)
	discovery_fs_events_refresh_native_files :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := disc_fix(t, "disc-fs-events")

		state.layout.left_tab = .Tools
		state.focus_widget = ""
		state.selected_project = 42
		_ = ui_window_view()
		testing.expect(t, discovery_flush_for_test(), "initial Tools discovery settled")

		// 1. Unrelated code file FS event must NOT invalidate or re-scan discovery.
		st_before := discovery_stats()
		core_note_fs_events([]string{fmt.tprintf("%s/src/main.odin", f.proj_dir)}, []u32{0})
		st_after_unrel := discovery_stats()
		testing.expect_value(t, st_after_unrel.invalidations, st_before.invalidations)
		testing.expect_value(t, st_after_unrel.scans, st_before.scans)

		// 2. Editing a watched workspace native file (CLAUDE.md) + FS event refreshes snapshot.
		claude_md := fmt.tprintf("%s/CLAUDE.md", f.proj_dir)
		UPDATED_CLAUDE :: "# proj a native claude UPDATED via FS event\n"
		testing.expect(t, os.write_entire_file(claude_md, transmute([]u8)string(UPDATED_CLAUDE)) == nil)
		inputs_before := sync.atomic_load(&ui_control_plane_input_rev[.Catalog])
		core_note_fs_events([]string{claude_md}, []u32{0})
		testing.expect(t, discovery_flush_for_test(), "CLAUDE.md FS event re-scan settled")
		testing.expect(t, sync.atomic_load(&ui_control_plane_input_rev[.Catalog]) > inputs_before, "FS event re-scan bumped inputs")
		_, ws_files, have_ws := discovery_cached_instructions(f.proj_dir, true)
		testing.expect(t, have_ws, "workspace instructions refreshed")
		saw_updated := false
		for wf in ws_files {
			if wf.source.path == claude_md && wf.source.text == UPDATED_CLAUDE do saw_updated = true
		}
		testing.expect(t, saw_updated, "updated CLAUDE.md bytes reflected after core_note_fs_events")

		// 3. Adding a new native prompt + FS event refreshes cached prompts.
		new_prompt := fmt.tprintf("%s/prompts/fs-event-prompt.md", f.pi_dir)
		testing.expect(t, os.write_entire_file(new_prompt, transmute([]u8)string("FS event prompt\n")) == nil)
		core_note_fs_events([]string{new_prompt}, []u32{0})
		testing.expect(t, discovery_flush_for_test(), "new native prompt FS event re-scan settled")
		cp_after := ui_window_view()
		has_fs_prompt := false
		for tool in cp_after.tools do if tool.global.id == "prompt:pi:fs-event-prompt" do has_fs_prompt = true
		testing.expect(t, has_fs_prompt, "new native prompt appears after core_note_fs_events")

		// 4. On .Sessions (non-discovery view), FS event invalidates stale cache WITHOUT starting a scan.
		state.layout.left_tab = .Sessions
		state.focus_widget = ""
		scans_before := discovery_stats().scans
		invs_before := discovery_stats().invalidations
		testing.expect(t, os.write_entire_file(claude_md, transmute([]u8)string("# third edit\n")) == nil)
		core_note_fs_events([]string{claude_md}, []u32{0})
		testing.expect(t, discovery_stats().invalidations > invs_before, "stale snapshot invalidated on .Sessions")
		testing.expect_value(t, discovery_stats().scans, scans_before)
		testing.expect(t, !discovery_busy(), "no background scan started while on .Sessions")
		testing.expect_value(t, discovery_check(), "")
	}

	// Regression (P1): cached native skills must carry pre-resolved real_path & can_remove from
	// the discovery worker so deduplication & inventory collection on Tools under fsnap register
	// ZERO fsnap .Real/.Stat/.Lstat entries on native skill paths (preventing 2s fsnap polling).
	@(test)
	discovery_cached_skills_zero_fsnap_real_probes :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := disc_fix(t, "disc-skills-fsnap")

		// Add a symlinked alias of native-global-sk under codex so deduplication exercises real_path.
		codex_skills := fmt.tprintf("%s/skills", f.codex_dir)
		os.make_directory_all(codex_skills)
		global_sk := fmt.tprintf("%s/skills/native-global-sk", f.claude_dir)
		alias_sk := fmt.tprintf("%s/native-global-sk", codex_skills)
		proj_sk := fmt.tprintf("%s/.github/skills/native-proj-sk", f.proj_dir)
		testing.expect(t, posix.symlink(
			strings.clone_to_cstring(global_sk, context.temp_allocator),
			strings.clone_to_cstring(alias_sk, context.temp_allocator),
		) == .OK, "symlink alias for native skill dedup")

		fsnap_on = true
		defer {
			ui_window_view_free()
			discovery_reset()
			fsnap_reset()
			fsnap_on = false
		}

		state.layout.left_tab = .Tools
		state.focus_widget = ""
		state.selected_project = 42

		// Settle both discovery worker and fsnap passes on .Tools.
		settled := false
		for start := time.tick_now(); time.tick_since(start) < 10 * time.Second; {
			_ = ui_window_view()
			if !ui_sup.cp_waiting && !discovery_busy() && !ui_cp_snapshot_due() && discovery_stats().published > 0 {
				settled = true
				break
			}
			time.sleep(time.Millisecond)
		}
		testing.expect(t, settled, "Tools settled under fsnap + discovery")

		// Verify cached native skills were deduplicated with linked_paths and accurate can_remove.
		found_global, found_proj := false, false
		for ns in ui_sup.cp.skills.native_skills {
			if ns.name == "native-global-sk" {
				found_global = true
				testing.expect(t, len(ns.linked_paths) == 1 && ns.linked_paths[0] == alias_sk, "dedup merged symlink alias via pre-resolved real_path")
				testing.expect(t, ns.can_remove, "writable global native skill remains removable")
			}
			if ns.name == "native-proj-sk" {
				found_proj = true
				testing.expect(t, !ns.can_remove, "copilot project native skill is read-only")
			}
		}
		testing.expect(t, found_global && found_proj, "both native skills projected on Tools")

		// Assert ZERO fsnap probes (especially .Real!) were registered for any native skill path.
		for e in fsnap_entries() {
			is_native_sk := strings.contains(e.path, "native-global-sk") || strings.contains(e.path, "native-proj-sk")
			testing.expectf(t, !is_native_sk, "cached native skill registered fsnap %v probe on %s!", e.op, e.path)
		}
		testing.expect_value(t, discovery_check(), "")
	}

	// Regression (P1): ui_control_plane_input_moved() must happen BEFORE done_cond is signaled,
	// so discovery_flush_for_test() (or any waiter) always observes the bumped input generation
	// and platform.wake() runs while disc.running is still true.
	@(test)
	discovery_flush_observes_input_moved :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := disc_fix(t, "disc-flush-order")

		@(static) wake_calls: int
		@(static) wake_saw_busy: int
		wake_calls = 0
		wake_saw_busy = 0
		saved_wake := platform.wake
		platform.wake = proc() {
			sync.atomic_add(&wake_calls, 1)
			if discovery_busy() do sync.atomic_add(&wake_saw_busy, 1)
		}
		defer platform.wake = saved_wake

		for i in 0 ..< 20 {
			discovery_invalidate()
			inputs_before := sync.atomic_load(&ui_control_plane_input_rev[.Catalog])
			wakes_before := sync.atomic_load(&wake_calls)
			discovery_want(f.proj_dir, force = true)
			testing.expect(t, discovery_flush_for_test(), "flush settled")
			inputs_after := sync.atomic_load(&ui_control_plane_input_rev[.Catalog])
			wakes_after := sync.atomic_load(&wake_calls)
			testing.expectf(t, inputs_after > inputs_before, "iter %d: ui_control_plane_inputs must be bumped before done_cond wakes waiter (%d -> %d)", i, inputs_before, inputs_after)
			testing.expectf(t, wakes_after > wakes_before, "iter %d: platform.wake must complete before done_cond wakes waiter", i)
		}
		testing.expect_value(t, sync.atomic_load(&wake_saw_busy), sync.atomic_load(&wake_calls))
		testing.expect_value(t, discovery_check(), "")
	}

	@(private = "file")
	disc_test_path_under :: proc(cand, root: string) -> bool {
		c := strings.trim_right(cand, "/")
		r := strings.trim_right(root, "/")
		if c == "" || r == "" do return false
		return c == r || (len(c) > len(r) && c[len(r)] == '/' && strings.has_prefix(c, r))
	}

	// Unified exact-dependency pivot (Round 2 P1s):
	// 1. reload_watch_dirs() / core_watch_dirs() registers discovery watch dirs ONLY while open
	//    and returns empty discovery dirs on .Sessions (zero 2s watch_roots_check I/O).
	// 2. Never widens watch dirs to $HOME or "/" even when a workspace sits at $HOME or a harness
	//    subdir does not exist yet.
	// 3. Retains active watch coverage during an in-flight refresh while open (no watch flapping).
	@(test)
	discovery_exact_deps_watch_dirs_and_never_home :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := disc_fix(t, "disc-watch-dirs")

		// Register $HOME itself as a project to verify we NEVER widen watch dirs to $HOME.
		append(&state.projects, Project{id = 99, name = "home-proj", cwd = f.home_dir})

		real_home := strings.trim_right(fs_real(f.home_dir), "/")
		real_proj := strings.trim_right(fs_real(f.proj_dir), "/")
		real_pi := strings.trim_right(fs_real(f.pi_dir), "/")
		real_claude := strings.trim_right(fs_real(f.claude_dir), "/")
		real_codex := strings.trim_right(fs_real(f.codex_dir), "/")

		// Closed on .Sessions before any scan: zero discovery watch dirs.
		state.layout.left_tab = .Sessions
		state.focus_widget = ""
		state.selected_project = 42
		testing.expect_value(t, len(discovery_watch_dirs()), 0)

		// Open .Tools on project 42 -> real reload_watch_dirs() / core_watch_dirs() includes exact discovery watch roots.
		state.layout.left_tab = .Tools
		_ = ui_window_view()
		testing.expect(t, discovery_flush_for_test(), "initial Tools scan settled")

		dw := discovery_watch_dirs()
		rw_dirs := reload_watch_dirs()
		cw_dirs := core_watch_dirs()
		testing.expect(t, len(dw) > 0, "discovery_watch_dirs non-empty while open")

		has_dir :: proc(list: []string, target: string) -> bool {
			for d in list {
				if d == target || disc_test_path_under(target, d) do return true
			}
			return false
		}
		for want in ([]string{real_proj, real_pi, real_claude, real_codex}) {
			testing.expectf(t, has_dir(dw, want), "discovery_watch_dirs missing %s (got %v)", want, dw)
			testing.expectf(t, has_dir(rw_dirs, want), "reload_watch_dirs missing %s (got %v)", want, rw_dirs)
			testing.expectf(t, has_dir(cw_dirs, want), "core_watch_dirs missing %s (got %v)", want, cw_dirs)
		}
		for d in dw {
			testing.expectf(t, d != "/" && d != f.home_dir && d != real_home, "watch dir must NEVER widen to $HOME or '/': %s", d)
			testing.expectf(t, !disc_test_path_under(real_home, d), "watch dir must NEVER be an ancestor of $HOME: %s", d)
		}

		// Switch focus to $HOME project while .Tools stays open: still NEVER watches $HOME!
		state.selected_project = 99
		_ = ui_window_view()
		testing.expect(t, discovery_flush_for_test(), "home-proj scan settled")
		dw_home := discovery_watch_dirs()
		for d in dw_home {
			testing.expectf(t, d != "/" && d != f.home_dir && d != real_home && !disc_test_path_under(real_home, d), "home-proj must NEVER widen watch dir to $HOME: %s", d)
		}

		// Switch back to project 42 and trigger an in-flight refresh: watch dirs MUST stay non-empty mid-rescan!
		state.selected_project = 42
		_ = ui_window_view()
		testing.expect(t, discovery_flush_for_test(), "proj 42 scan settled")
		@(static) saw_watch_mid_scan: bool
		saw_watch_mid_scan = false
		discovery_test_step_hook = proc(job_gen: u64, workspace: string) {
			time.sleep(20 * time.Millisecond)
		}
		claude_md := fmt.tprintf("%s/CLAUDE.md", f.proj_dir)
		core_note_fs_events([]string{claude_md}, []u32{0})
		// While refresh is in-flight, discovery_watch_dirs() retains active coverage (no flapping).
		mid_dw := discovery_watch_dirs()
		testing.expect(t, has_dir(mid_dw, real_proj) && has_dir(mid_dw, real_pi), "watch coverage retained mid-rescan")
		testing.expect(t, discovery_flush_for_test(), "mid-scan refresh settled")
		discovery_test_step_hook = nil

		// Close to .Sessions: discovery_watch_dirs() drops to empty immediately.
		state.layout.left_tab = .Sessions
		state.focus_widget = ""
		testing.expect_value(t, len(discovery_watch_dirs()), 0)
		for d in core_watch_dirs() {
			testing.expectf(t, d != real_proj && d != real_pi && d != real_claude && d != real_codex, "closed .Sessions must not export discovery watch dir: %s", d)
		}
		testing.expect_value(t, discovery_check(), "")
	}

	// Unified exact-dependency pivot (Round 2 P1s):
	// 1. External edit to a symlinked skill's physical target (/opt-shared/foo/SKILL.md linked
	//    from ~/.pi/agent/skills/foo) is watched and invalidates/refreshes discovery.
	// 2. Creation of previously missing candidates (<ws>/.github/copilot-instructions.md when
	//    .github did not exist, and ~/.pi/agent/prompts/born-later.md when prompts/ did not exist)
	//    invalidates and refreshes discovery.
	// 3. Parent watch coverage is NOT matching authority: editing <ws>/.github/workflows/ci.yml
	//    causes ZERO discovery invalidations and ZERO scans.
	@(test)
	discovery_symlink_target_missing_candidates_and_no_github_noise :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := disc_fix(t, "disc-exact-match")

		// Create an external shared skill outside $HOME and <ws>, symlinked into ~/.pi/agent/skills/ext-shared.
		ext_dir := fmt.tprintf("%s/opt-shared/foo", f.root)
		ext_skill_md := fmt.tprintf("%s/SKILL.md", ext_dir)
		testing.expect(t, tk_write(ext_skill_md, "---\nname: ext-shared\ndescription: v1 external symlink target\n---\nBody.\n"))
		pi_skills := fmt.tprintf("%s/skills", f.pi_dir)
		os.make_directory_all(pi_skills)
		testing.expect(t, posix.symlink(
			strings.clone_to_cstring(ext_dir, context.temp_allocator),
			strings.clone_to_cstring(fmt.tprintf("%s/ext-shared", pi_skills), context.temp_allocator),
		) == .OK, "symlink skill to external shared dir")

		// Create a fresh workspace WITHOUT .github/ at all (so copilot-instructions.md is initially missing),
		// and remove ~/.pi/agent/prompts so the prompts folder is initially missing too!
		clean_ws := fmt.tprintf("%s/clean-ws", f.root)
		os.make_directory_all(clean_ws)
		append(&state.projects, Project{id = 77, name = "clean-ws", cwd = clean_ws})
		os.remove_all(fmt.tprintf("%s/prompts", f.pi_dir))

		state.layout.left_tab = .Tools
		state.focus_widget = ""
		state.selected_project = 77
		_ = ui_window_view()
		testing.expect(t, discovery_flush_for_test(), "initial scan settled")

		// Verify physical symlink target dir IS registered in reload_watch_dirs().
		real_ext := strings.trim_right(fs_real(ext_dir), "/")
		found_ext_watch := false
		for d in reload_watch_dirs() {
			if d == real_ext || disc_test_path_under(real_ext, d) do found_ext_watch = true
		}
		testing.expectf(t, found_ext_watch, "symlinked skill target %s must be in reload_watch_dirs()", real_ext)

		// 1. Edit symlinked skill's physical target -> invalidates & refreshes updated description!
		testing.expect(t, tk_write(ext_skill_md, "---\nname: ext-shared\ndescription: v2 updated external target\n---\nBody.\n"))
		core_note_fs_events([]string{fmt.tprintf("%s/SKILL.md", real_ext)}, []u32{0})
		testing.expect(t, discovery_flush_for_test(), "symlink target FS event settled")
		skills, sk_ok := discovery_cached_skills()
		testing.expect(t, sk_ok, "skills cached")
		saw_v2_skill := false
		for s in skills {
			if s.name == "ext-shared" && s.description == "v2 updated external target" do saw_v2_skill = true
		}
		testing.expect(t, saw_v2_skill, "external edit to symlinked skill physical target refreshed discovery")

		// 2. Unrelated <ws>/.github/workflows/ci.yml edit causes ZERO discovery invalidations!
		ci_yml := fmt.tprintf("%s/.github/workflows/ci.yml", clean_ws)
		testing.expect(t, tk_write(ci_yml, "name: CI\n"))
		st_before_ci := discovery_stats()
		core_note_fs_events([]string{ci_yml}, []u32{0})
		core_note_fs_events([]string{ci_yml}, []u32{FSE_ITEM_CREATED | 0x10000})
		core_note_fs_events([]string{ci_yml}, []u32{FSE_ITEM_REMOVED | 0x10000})
		st_after_ci := discovery_stats()
		testing.expect_value(t, st_after_ci.invalidations, st_before_ci.invalidations)
		testing.expect_value(t, st_after_ci.scans, st_before_ci.scans)

		// 3. Creating previously missing <ws>/.github/copilot-instructions.md invalidates & discovers it!
		copilot_md := fmt.tprintf("%s/.github/copilot-instructions.md", clean_ws)
		testing.expect(t, tk_write(copilot_md, "# newly created copilot instructions\n"))
		core_note_fs_events([]string{copilot_md}, []u32{FSE_ITEM_CREATED})
		testing.expect(t, discovery_flush_for_test(), "missing copilot-instructions.md creation settled")
		_, ws_files, have_ws := discovery_cached_instructions(clean_ws, true)
		testing.expect(t, have_ws, "clean_ws cached")
		saw_copilot := false
		for wf in ws_files {
			if wf.source.path == copilot_md && wf.source.exists && strings.contains(wf.source.text, "newly created copilot instructions") {
				saw_copilot = true
			}
		}
		testing.expect(t, saw_copilot, "previously missing .github/copilot-instructions.md discovered on creation")

		// 4. Creating previously missing ~/.pi/agent/prompts/born-later.md invalidates & discovers it!
		born_prompt := fmt.tprintf("%s/prompts/born-later.md", f.pi_dir)
		testing.expect(t, tk_write(born_prompt, "Prompt created after initial scan.\n"))
		core_note_fs_events([]string{born_prompt}, []u32{FSE_ITEM_CREATED})
		testing.expect(t, discovery_flush_for_test(), "previously missing prompts/ creation settled")
		prompts, p_ok := discovery_cached_prompts()
		testing.expect(t, p_ok, "prompts cached")
		saw_born := false
		for p in prompts do if p.name == "born-later" do saw_born = true
		testing.expect(t, saw_born, "previously missing ~/.pi/agent/prompts/born-later.md discovered on creation")
		testing.expect_value(t, discovery_check(), "")
	}

	// Unified exact-dependency pivot (Round 2 P1s):
	// 1. Close -> .Sessions drops active watch dirs and marks warm snapshots stale WITHOUT
	//    discarding cached rows; warm reopen serves cached rows immediately and asynchronously
	//    revalidates (picking up edits made while closed).
	// 2. Dropped-event flags (FSE_USER_DROPPED, FSE_MUST_SCAN_SUBDIRS, FSE_ROOT_CHANGED) and
	//    watch-install reconciliation (FSE_WATCH_INSTALLED) refresh edits made during the install
	//    window, while FSE_WATCH_INSTALLED on .Sessions is a strict no-op.
	@(test)
	discovery_close_warm_reopen_and_dropped_install_reconcile :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := disc_fix(t, "disc-reopen-reconcile")

		track: mem.Tracking_Allocator
		mem.tracking_allocator_init(&track, runtime.heap_allocator())
		defer mem.tracking_allocator_destroy(&track)
		discovery_reset()
		discovery_test_allocator = mem.tracking_allocator(&track)
		defer {
			discovery_test_step_hook = nil
			discovery_reset()
			discovery_test_allocator = {}
		}

		claude_md := fmt.tprintf("%s/CLAUDE.md", f.proj_dir)
		real_proj := strings.trim_right(fs_real(f.proj_dir), "/")
		real_pi := strings.trim_right(fs_real(f.pi_dir), "/")

		// Open .Tools -> initial scan populates warm cache and watch dirs.
		state.layout.left_tab = .Tools
		state.focus_widget = ""
		state.selected_project = 42
		_ = ui_window_view()
		testing.expect(t, discovery_flush_for_test(), "initial Tools scan settled")
		testing.expect(t, len(discovery_watch_dirs()) > 0, "watch dirs active while open")

		// Close to .Sessions: watch dirs drop immediately, cached rows stay warm!
		state.layout.left_tab = .Sessions
		_ = ui_window_view()
		testing.expect_value(t, len(discovery_watch_dirs()), 0)
		_, ws_still_warm, have_warm := discovery_cached_instructions(f.proj_dir, true)
		testing.expect(t, have_warm && len(ws_still_warm) > 0, "closing to .Sessions preserves cached rows")

		// Edit CLAUDE.md while closed (no FS event, no watch dirs active, zero scans).
		WHILE_CLOSED :: "# edited while closed on .Sessions\n"
		testing.expect(t, os.write_entire_file(claude_md, transmute([]u8)string(WHILE_CLOSED)) == nil)
		scans_closed := discovery_stats().scans
		invs_closed := discovery_stats().invalidations
		// FSE_WATCH_INSTALLED while closed on .Sessions must be a strict no-op.
		core_note_fs_events([]string{real_proj}, []u32{FSE_WATCH_INSTALLED})
		testing.expect_value(t, discovery_stats().scans, scans_closed)
		testing.expect_value(t, discovery_stats().invalidations, invs_closed)

		// Reopen .Tools: slow the worker slightly so we verify warm rows are served IMMEDIATELY
		// on the reopen frame while async revalidation runs in the background!
		discovery_test_step_hook = proc(job_gen: u64, workspace: string) {
			time.sleep(20 * time.Millisecond)
		}
		state.layout.left_tab = .Tools
		_ = ui_window_view()
		_, ws_immediate, have_imm := discovery_cached_instructions(f.proj_dir, true)
		testing.expect(t, have_imm && len(ws_immediate) > 0, "warm reopen serves cached rows immediately with zero flash")
		testing.expect(t, discovery_flush_for_test(), "async revalidation on reopen settled")
		discovery_test_step_hook = nil
		testing.expect(t, discovery_stats().scans > scans_closed, "reopen asynchronously revalidated stale snapshot")
		_, ws_reval, _ := discovery_cached_instructions(f.proj_dir, true)
		saw_closed_edit := false
		for wf in ws_reval {
			if wf.source.path == claude_md && wf.source.text == WHILE_CLOSED do saw_closed_edit = true
		}
		testing.expect(t, saw_closed_edit, "reopen async revalidation picked up edit made while closed")

		// Watch-install reconciliation (FSE_WATCH_INSTALLED) while open refreshes raced edits!
		RACED_EDIT :: "# raced edit during dh_fsw_set SinceNow install window\n"
		testing.expect(t, os.write_entire_file(claude_md, transmute([]u8)string(RACED_EDIT)) == nil)
		core_note_fs_events([]string{real_proj}, []u32{FSE_WATCH_INSTALLED})
		testing.expect(t, discovery_flush_for_test(), "FSE_WATCH_INSTALLED reconcile settled")
		_, ws_rec, _ := discovery_cached_instructions(f.proj_dir, true)
		saw_raced := false
		for wf in ws_rec {
			if wf.source.path == claude_md && wf.source.text == RACED_EDIT do saw_raced = true
		}
		testing.expect(t, saw_raced, "FSE_WATCH_INSTALLED reconciled edit made during install window")

		// Dropped-event flag (FSE_USER_DROPPED) forces global invalidation & rescan while open.
		DROPPED_EDIT :: "# edit missed before FSE_USER_DROPPED\n"
		testing.expect(t, os.write_entire_file(claude_md, transmute([]u8)string(DROPPED_EDIT)) == nil)
		core_note_fs_events([]string{"/"}, []u32{FSE_USER_DROPPED})
		testing.expect(t, discovery_flush_for_test(), "FSE_USER_DROPPED rescan settled")
		_, ws_drop, _ := discovery_cached_instructions(f.proj_dir, true)
		saw_drop := false
		for wf in ws_drop {
			if wf.source.path == claude_md && wf.source.text == DROPPED_EDIT do saw_drop = true
		}
		testing.expect(t, saw_drop, "FSE_USER_DROPPED refreshed discovery")

		// FSE_MUST_SCAN_SUBDIRS on watched root (~/.pi/agent) invalidates & rescans prompts.
		drop_prompt := fmt.tprintf("%s/prompts/after-must-scan.md", f.pi_dir)
		testing.expect(t, tk_write(drop_prompt, "After must scan.\n"))
		core_note_fs_events([]string{real_pi}, []u32{FSE_MUST_SCAN_SUBDIRS})
		testing.expect(t, discovery_flush_for_test(), "FSE_MUST_SCAN_SUBDIRS rescan settled")
		prompts, p_ok := discovery_cached_prompts()
		testing.expect(t, p_ok, "prompts cached")
		saw_must := false
		for p in prompts do if p.name == "after-must-scan" do saw_must = true
		testing.expect(t, saw_must, "FSE_MUST_SCAN_SUBDIRS refreshed prompt tree")

		// Clean stop: zero leaks!
		discovery_stop()
		testing.expect_value(t, discovery_live_arenas(), 0)
		testing.expect_value(t, discovery_check(), "")
		testing.expect_value(t, len(track.allocation_map), 0)
		testing.expect_value(t, len(track.bad_free_array), 0)
	}
}
