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
		inputs_before := sync.atomic_load(&ui_control_plane_inputs)
		_ = ui_window_view()
		testing.expect(t, discovery_flush_for_test(), "Tools discovery settled")
		testing.expect(t, sync.atomic_load(&ui_control_plane_inputs) > inputs_before, "publish bumped ui_control_plane_input_moved")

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
		inputs_before = sync.atomic_load(&ui_control_plane_inputs)
		state.selected_project = 43
		_ = ui_window_view()
		testing.expect(t, discovery_flush_for_test(), "focus-project switch discovery settled")
		testing.expect(t, sync.atomic_load(&ui_control_plane_inputs) > inputs_before, "project switch bumped inputs")
		cp_b := ui_window_view()
		cp_b_str := fmt.tprintf("%v", cp_b.plans)
		testing.expect(t, strings.contains(cp_b_str, "style-b.instructions.md"), "proj b copilot instruction discovered on focus switch")
		testing.expect(t, !strings.contains(cp_b_str, "style-a.instructions.md"), "proj a instruction not leaked into proj b")

		// 3. Rescan picks up a newly written native file and bumps inputs.
		new_prompt := fmt.tprintf("%s/prompts/after-rescan.md", f.pi_dir)
		testing.expect(t, tk_write(new_prompt, "Rescanned prompt.\n"))
		inputs_before = sync.atomic_load(&ui_control_plane_inputs)
		r_rescan := run_command(Rescan{}, {kind = .UI})
		testing.expect(t, r_rescan.ok, r_rescan.error)
		testing.expect(t, discovery_flush_for_test(), "Rescan discovery settled")
		testing.expect(t, sync.atomic_load(&ui_control_plane_inputs) > inputs_before, "Rescan bumped inputs")
		cp_rescan := ui_window_view()
		has_rescanned := false
		for tool in cp_rescan.tools do if tool.global.id == "prompt:pi:after-rescan" do has_rescanned = true
		testing.expect(t, has_rescanned, "Rescan discovered new native prompt")

		// 4. Native-file mutation (Prompt_Create) invalidates, re-discovers, and bumps inputs.
		inputs_before = sync.atomic_load(&ui_control_plane_inputs)
		r_pc := run_command(Prompt_Create{harness = "pi", scope = "global", name = "created-prompt"}, {kind = .UI})
		testing.expect(t, r_pc.ok, r_pc.error)
		testing.expect(t, discovery_flush_for_test(), "Prompt_Create discovery settled")
		testing.expect(t, sync.atomic_load(&ui_control_plane_inputs) > inputs_before, "Prompt_Create bumped inputs")
		cp_pc := ui_window_view()
		has_created := false
		for tool in cp_pc.tools do if tool.global.id == "prompt:pi:created-prompt" do has_created = true
		testing.expect(t, has_created, "Prompt_Create reflected in cached discovery")

		// 5. Adoption mutation (Skill_Adopt dry-run -> execute with archive_source) invalidates & re-discovers cleanly.
		sk_src := fmt.tprintf("%s/skills/native-global-sk", f.claude_dir)
		r_prev := run_command(Skill_Adopt{source_path = sk_src, archive_source = true}, {kind = .UI})
		testing.expect(t, r_prev.ok, r_prev.error)
		digest := json_path(r_prev.data, "digest")
		testing.expect(t, digest != "", r_prev.data)
		inputs_before = sync.atomic_load(&ui_control_plane_inputs)
		r_ad := run_command(Skill_Adopt{
			source_path     = sk_src,
			archive_source  = true,
			expected_digest = digest,
		}, {kind = .UI})
		testing.expect(t, r_ad.ok, r_ad.error)
		testing.expect(t, discovery_flush_for_test(), "Skill_Adopt discovery settled")
		testing.expect(t, sync.atomic_load(&ui_control_plane_inputs) > inputs_before, "Skill_Adopt bumped inputs")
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
}
