package core

// In-memory managed library store (library_store.odin):
// - warm reads of catalog, templates, project harnesses, evidence, managed instructions + overrides,
//   and managed Crew profiles (built-in, global custom, project, archived) perform 0 disk I/O
//   (verified with frame_io_scope / frame_io_take on catalog_launch, catalog_skill_on,
//   project_harness_for, ui_cp_catalog, ui_cp_instructions, and subagent_profiles);
// - every internal mutation command, Doc_Save, Create_File/Rename_Path/Delete_Path, Fs_Changed,
//   Rescan, and Ledger_Undo immediately reflects fresh data;
// - reload_watch_dirs() safely includes physical <notes_root>/{skills,instructions} (skipping symlinks);
// - fsnap_reading misses are never latched into the store;
// - zero dangling temp_allocator pointers, zero memory leaks across reload/reset cycles, and
//   library_store_check() == "" holds at every step.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:mem"
import "core:mem/virtual"
import "core:os"
import "core:slice"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import jg "../jsonguard"

when ODIN_TEST {
	@(private = "file")
	Lib_Env :: struct {
		using ir: IR_Env,
		proj_b:   string,
		home_dir: string,
	}

	@(private = "file")
	lib_test_begin :: proc(t: ^testing.T, tag: string) -> (e: Lib_Env) {
		e.ir = ir_env_begin(t, tag)
		e.proj_b = fmt.tprintf("%s/proj-b", e.root)
		e.home_dir = fmt.tprintf("%s/home", e.root)
		for d in ([]string{e.proj_b, e.home_dir, fmt.tprintf("%s/instructions", e.notes), fmt.tprintf("%s/skills", e.notes)}) {
			os.make_directory_all(d)
		}
		append(&state.projects, Project{id = 43, name = "b", cwd = e.proj_b})
		w08_reset(e.data_root)
		catalog_skill_source = false
		catalog_native_sources = false
		customization_home_override = e.home_dir
		testing.cleanup(t, proc(_: rawptr) {
			doc_service_reset()
			library_store_reset()
			customization_home_override = ""
			catalog_skill_source = true
			catalog_native_sources = true
			w08_reset()
		}, nil)
		return
	}

	@(private = "file")
	lib_json_u64 :: proc(t: ^testing.T, data, key: string) -> u64 {
		v, err := jg.parse_string(data, allocator = context.temp_allocator)
		testing.expectf(t, err == nil, "bad JSON: %s", data)
		o, _ := v.(json.Object)
		if f, ok := o[key].(json.Float); ok do return u64(f)
		if i, ok := o[key].(json.Integer); ok do return u64(i)
		return 0
	}

	@(private = "file")
	lib_seed_catalog :: proc(t: ^testing.T, defs: []Tool_Def) {
		f := Catalog_File{v = CATALOG_VERSION}
		f.defs = make([dynamic]Tool_Def, context.temp_allocator)
		append(&f.defs, ..defs)
		testing.expect(t, tk_write(catalog_file_path(), w08_encode(f)))
	}

	// Proves with frame_io_scope / frame_io_take that warm catalog_launch, catalog_skill_on,
	// project_harness_for, ui_cp_catalog, ui_cp_instructions (managed layers), and subagent_profiles
	// perform 0 disk calls for library files, while cold loads genuinely hit disk (always + sometimes).
	@(test)
	library_store_warm_zero_disk_io :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		e := lib_test_begin(t, "lib-warm")
		ui := Caller{kind = .UI}

		// Seed all 6 managed library domains.
		lib_seed_catalog(t, []Tool_Def{
			{id = "sk:alpha", name = "alpha", kind = "skills", owner = "user", origin = "test", review = "approved", default_on = true},
			{id = "prompt:ship", name = "ship", kind = "prompts", owner = "user", origin = "test", review = "approved", default_on = false},
		})
		testing.expect(t, run_command(Catalog_Set_Activation{project_id = 42, tool_id = "prompt:ship", mode = "on"}, ui).ok)
		testing.expect(t, run_command(Setup_Template_Save{name = "Core Setup", harness = "pi", selections = []string{"sk:alpha=on"}}, ui).ok)
		testing.expect(t, run_command(Setup_Template_Apply{template_id = "core-setup", project_id = 42}, ui).ok)
		testing.expect(t, run_command(Set_Project_Harness{project_id = 42, harness = .Claude, field = "model", value = "claude-sonnet-4-6"}, ui).ok)

		idir := fmt.tprintf("%s/instructions", e.notes)
		testing.expect(t, tk_write(fmt.tprintf("%s/AGENTS.md", idir), "- shared library rule\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/pi.md", idir), "- pi library addition\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/CLAUDE.md", idir), "- claude library addition\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/overrides.json", idir), `{"pi":"append","claude":"replace","codex":"inherit"}`))
		testing.expect(t, run_command(Instruction_Plan{project_id = 42, harness = "pi", apply = true}, ui).ok)

		// Managed Crew profiles: customized built-in, global custom + archived, project + archived.
		testing.expect(t, tk_write(fmt.tprintf("%s/instructions/agents/reviewer.md", e.notes), "---\ndescription: Custom reviewer\nmode: read-only\n---\nCheck invariants.\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/instructions/agents/global-bot.md", e.notes), "---\ndescription: Global helper\nharnesses: [pi, claude]\n---\nHelp globally.\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/instructions/agents/.archived/old-bot.md", e.notes), "---\ndescription: Archived helper\n---\nRetired.\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/.deckhand/agents/proj-bot.md", e.proj_dir), "---\ndescription: Project helper\nharnesses: [pi]\n---\nHelp in project.\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/.deckhand/agents/.archived/proj-old.md", e.proj_dir), "---\ndescription: Archived project helper\n---\nOld.\n"))

		// Start from a completely cold store and verify cold reads actually touch disk (sometimes).
		library_store_reset()
		testing.expect_value(t, library_store_check(), "")

		cold_launch_io, warm_launch_io: Frame_Io
		cold_cp_cat_io, warm_cp_cat_io: Frame_Io
		cold_ins_io, warm_ins_io: Frame_Io
		cold_prof_io, warm_prof_io: Frame_Io

		{
			frame_io_scope("library_store_test")
			frame_io_take()

			// 1. Cold vs warm catalog_launch + catalog_skill_on + project_harness_for
			l1 := catalog_launch("pi", e.proj_dir, project_id = 42)
			ph1 := project_harness_for(e.proj_dir, .Claude)
			cf1, _, _, cerr1 := catalog_load()
			sk_on1 := catalog_skill_on(&cf1, Skill_Meta{name = "alpha"}, e.proj_dir, "pi")
			cold_launch_io = frame_io_take()
			testing.expect(t, !l1.failed && l1.digest != "" && cerr1 == "", "cold launch ok")
			testing.expect_value(t, ph1.model, "claude-sonnet-4-6")
			testing.expect(t, sk_on1)
			testing.expect(t, cold_launch_io.calls > 0, "sometimes: cold launch reads disk")

			l2 := catalog_launch("pi", e.proj_dir, project_id = 42)
			ph2 := project_harness_for(e.proj_dir, .Claude)
			cf2, _, _, cerr2 := catalog_load()
			sk_on2 := catalog_skill_on(&cf2, Skill_Meta{name = "alpha"}, e.proj_dir, "pi")
			warm_launch_io = frame_io_take()
			testing.expect_value(t, warm_launch_io.calls, 0)
			testing.expect(t, !l2.failed && l2.digest == l1.digest && cerr2 == "" && ph2.model == ph1.model && sk_on2 == sk_on1, "warm launch agrees with cold")
			testing.expect_value(t, library_store_check(), "")

			// 2. Cold vs warm ui_cp_catalog (including templates + catalog)
			library_store_invalidate({.Catalog, .Templates})
			frame_io_take()
			cp_cat_cold := Ui_Control_Plane{has_project = true, workspace = e.proj_dir, harness = "pi", project = 42}
			ui_cp_catalog(&cp_cat_cold)
			cold_cp_cat_io = frame_io_take()
			testing.expect(t, cold_cp_cat_io.calls > 0, "sometimes: cold ui_cp_catalog reads disk")
			testing.expect(t, len(cp_cat_cold.templates) == 1 && len(cp_cat_cold.links) == 1, "templates populated")

			cp_cat_warm := Ui_Control_Plane{has_project = true, workspace = e.proj_dir, harness = "pi", project = 42}
			ui_cp_catalog(&cp_cat_warm)
			warm_cp_cat_io = frame_io_take()
			testing.expect_value(t, warm_cp_cat_io.calls, 0)
			testing.expect(t, len(cp_cat_warm.tools) == len(cp_cat_cold.tools) && len(cp_cat_warm.templates) == 1 && len(cp_cat_warm.links) == 1, "warm ui_cp_catalog matches cold")
			testing.expect_value(t, library_store_check(), "")

			// 3. Cold vs warm managed instructions + overrides + evidence + notes_real across all 5 harnesses
			library_store_invalidate({.Instructions, .Evidence, .Notes_Real})
			frame_io_take()
			ev_cold := instruction_evidence_load()
			real_cold := library_notes_real_root(e.notes)
			for a in harness_adapters() {
				_ = instruction_plan_input_with_natives(a, "", nil)
			}
			cold_ins_io = frame_io_take()
			testing.expect(t, cold_ins_io.calls > 0, "sometimes: cold instructions/evidence reads disk")
			testing.expect(t, len(ev_cold.targets) == 1 && real_cold != "", "evidence & real notes populated")

			ev_warm := instruction_evidence_load()
			real_warm := library_notes_real_root(e.notes)
			for a in harness_adapters() {
				inp := instruction_plan_input_with_natives(a, "", nil)
				if a.id == "pi" do testing.expect_value(t, inp.addition_mode, Instruction_Override_Mode.Append)
				if a.id == "claude" do testing.expect_value(t, inp.addition_mode, Instruction_Override_Mode.Replace)
				if a.id == "codex" do testing.expect_value(t, inp.addition_mode, Instruction_Override_Mode.Inherit)
			}
			_, pi_fmt, _ := rule_load_managed_instructions("pi")
			warm_ins_io = frame_io_take()
			testing.expect_value(t, warm_ins_io.calls, 0)
			testing.expect(t, len(ev_warm.targets) == 1 && real_warm == real_cold && strings.contains(pi_fmt, "pi library addition"))
			testing.expect_value(t, library_store_check(), "")

			// Also verify warm ui_cp_instructions hits library_store with 0 additional library loads across all 5 adapters.
			cp_ins1 := Ui_Control_Plane{harnesses = make([]Ui_Cp_Harness, len(Harness), context.temp_allocator)}
			for h in Harness do cp_ins1.harnesses[int(h)].id = enum_wire_name(h)
			ui_cp_instructions(&cp_ins1)
			stats_before := library_store_stats()
			cp_ins2 := Ui_Control_Plane{harnesses = make([]Ui_Cp_Harness, len(Harness), context.temp_allocator)}
			for h in Harness do cp_ins2.harnesses[int(h)].id = enum_wire_name(h)
			ui_cp_instructions(&cp_ins2)
			stats_after := library_store_stats()
			testing.expect_value(t, stats_after.loads[.Instructions], stats_before.loads[.Instructions])
			testing.expect_value(t, stats_after.loads[.Evidence], stats_before.loads[.Evidence])
			testing.expect_value(t, stats_after.loads[.Notes_Real], stats_before.loads[.Notes_Real])
			testing.expect(t, stats_after.hits[.Instructions] >= stats_before.hits[.Instructions] + len(HARNESS_ADAPTERS_BUILTIN), "warm ui_cp_instructions served all harnesses from memory")
			testing.expect(t, stats_after.hits[.Evidence] > stats_before.hits[.Evidence], "warm ui_cp_instructions served evidence from memory")
			testing.expect(t, stats_after.hits[.Notes_Real] > stats_before.hits[.Notes_Real], "warm ui_cp_instructions served notes_real from memory")

			// 4. Cold vs warm managed Crew profiles (built-in, global custom, project, archived)
			library_store_invalidate(LIBRARY_PROFILE_SLOTS)
			frame_io_take()
			for m in SUBAGENT_ROLES do _ = subagent_load_role_profile(m)
			gc1 := subagent_load_custom_managed_profiles(archived = false)
			ga1 := subagent_load_custom_managed_profiles(archived = true)
			pc1 := subagent_load_project_managed_profiles(archived = false, only_workspace = e.proj_dir)
			pa1 := subagent_load_project_managed_profiles(archived = true, only_workspace = e.proj_dir)
			cold_prof_io = frame_io_take()
			testing.expect(t, cold_prof_io.calls > 0, "sometimes: cold profiles read disk")
			testing.expect(t, len(gc1) == 1 && len(ga1) == 1 && len(pc1) == 1 && len(pa1) == 1)

			rev := subagent_load_role_profile(SUBAGENT_ROLES[1])
			for m in SUBAGENT_ROLES do _ = subagent_load_role_profile(m)
			gc2 := subagent_load_custom_managed_profiles(archived = false)
			ga2 := subagent_load_custom_managed_profiles(archived = true)
			pc2 := subagent_load_project_managed_profiles(archived = false, only_workspace = e.proj_dir)
			pa2 := subagent_load_project_managed_profiles(archived = true, only_workspace = e.proj_dir)
			warm_prof_io = frame_io_take()
			testing.expect_value(t, warm_prof_io.calls, 0)
			testing.expect(t, rev.customized && rev.description == "Custom reviewer")
			testing.expect(t, len(gc2) == 1 && gc2[0].slug == "global-bot")
			testing.expect(t, len(ga2) == 1 && ga2[0].slug == "old-bot")
			testing.expect(t, len(pc2) == 1 && pc2[0].slug == "proj-bot")
			testing.expect(t, len(pa2) == 1 && pa2[0].slug == "proj-old")
			testing.expect_value(t, library_store_check(), "")
		}
		if os.get_env("FRAME_IO_REPORT", context.temp_allocator) != "" {
			fmt.eprintfln("library_store frame_io cold -> warm: launch=%d->%d ui_cp_catalog=%d->%d instructions=%d->%d profiles=%d->%d",
				cold_launch_io.calls, warm_launch_io.calls,
				cold_cp_cat_io.calls, warm_cp_cat_io.calls,
				cold_ins_io.calls, warm_ins_io.calls,
				cold_prof_io.calls, warm_prof_io.calls)
		}
	}

	// Proves every mutation path immediately invalidates and reflects fresh data:
	// Catalog_Set_Activation, Setup_Template_Save, Set_Project_Harness, Instructions_Set,
	// Subagent_Profile_{Create,Archive,Purge}, Doc_Save, Create_File/Rename_Path/Delete_Path,
	// Fs_Changed, Rescan, Ledger_Undo, plus reload_watch_dirs() coverage.
	@(test)
	library_store_invalidation_and_watch_dirs :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		e := lib_test_begin(t, "lib-inv")
		ui := Caller{kind = .UI}

		// 1. Catalog & Undo invalidation
		lib_seed_catalog(t, []Tool_Def{
			{id = "sk:one", name = "one", kind = "skills", owner = "user", origin = "test", review = "approved", default_on = true},
		})
		f0, _, _, _ := catalog_load()
		testing.expect(t, catalog_resolve(&f0, f0.defs[:], {e.proj_dir, "pi", ""}, "sk:one").on)

		r_off := run_command(Catalog_Set_Activation{project_id = 42, tool_id = "sk:one", mode = "off"}, ui)
		testing.expect(t, r_off.ok, r_off.error)
		cid_off := lib_json_u64(t, r_off.data, "change_id")
		f1, _, _, _ := catalog_load()
		testing.expect(t, !catalog_resolve(&f1, f1.defs[:], {e.proj_dir, "pi", ""}, "sk:one").on, "Catalog_Set_Activation invalidated catalog")

		testing.expect(t, run_command(Ledger_Undo{change_id = cid_off}, ui).ok)
		f2, _, _, _ := catalog_load()
		testing.expect(t, catalog_resolve(&f2, f2.defs[:], {e.proj_dir, "pi", ""}, "sk:one").on, "Ledger_Undo invalidated catalog")
		testing.expect_value(t, library_store_check(), "")

		// 2. Setup template invalidation
		testing.expect(t, run_command(Setup_Template_Save{name = "My Setup", harness = "pi", selections = []string{"sk:one=on"}}, ui).ok)
		tf1, _, _, _ := templates_load()
		testing.expect(t, len(tf1.templates) == 1 && tf1.templates[0].rev == 1)
		testing.expect(t, run_command(Setup_Template_Save{id = "my-setup", name = "My Setup", harness = "pi", selections = []string{"sk:one=off"}}, ui).ok)
		tf2, _, _, _ := templates_load()
		testing.expect(t, len(tf2.templates) == 1 && tf2.templates[0].rev == 2, "Setup_Template_Save invalidated templates")

		// 3. Project harness invalidation
		testing.expect_value(t, project_harness_for(e.proj_dir, .Claude).model, "")
		testing.expect(t, run_command(Set_Project_Harness{project_id = 42, harness = .Claude, field = "model", value = "claude-opus-4-6"}, ui).ok)
		testing.expect_value(t, project_harness_for(e.proj_dir, .Claude).model, "claude-opus-4-6")

		// 4. Instructions_Set invalidation
		testing.expect_value(t, instruction_override_mode("pi"), Instruction_Override_Mode.Inherit)
		testing.expect(t, run_command(Instructions_Set{target = "pi", text = "- fresh pi rule\n", mode = "replace"}, ui).ok)
		testing.expect_value(t, instruction_override_mode("pi"), Instruction_Override_Mode.Replace)
		_, pi_fmt, _ := rule_load_managed_instructions("pi")
		testing.expect(t, strings.contains(pi_fmt, "fresh pi rule"), pi_fmt)

		// 5. Subagent profile Create -> Archive -> Purge invalidation
		testing.expect_value(t, len(subagent_load_custom_managed_profiles(archived = false)), 0)
		testing.expect(t, run_command(Subagent_Profile_Create{slug = "qa-bot", description = "Runs checks", body = "Check everything.\n"}, ui).ok)
		active1 := subagent_load_custom_managed_profiles(archived = false)
		testing.expect(t, len(active1) == 1 && active1[0].slug == "qa-bot", "Subagent_Profile_Create invalidated profiles")

		testing.expect(t, run_command(Subagent_Profile_Archive{role = "qa-bot", archived = true}, ui).ok)
		testing.expect_value(t, len(subagent_load_custom_managed_profiles(archived = false)), 0)
		arch1 := subagent_load_custom_managed_profiles(archived = true)
		testing.expect(t, len(arch1) == 1 && arch1[0].slug == "qa-bot", "Subagent_Profile_Archive invalidated active & archived")

		testing.expect(t, run_command(Subagent_Profile_Purge{role = "qa-bot"}, ui).ok)
		testing.expect_value(t, len(subagent_load_custom_managed_profiles(archived = true)), 0)
		testing.expect_value(t, library_store_check(), "")

		// 6. Doc_Save invalidation on <notes_root>/instructions/AGENTS.md
		doc_service_reset()
		agents_md := fmt.tprintf("%s/instructions/AGENTS.md", e.notes)
		testing.expect(t, run_command(Instructions_Set{target = "global", text = "- v1 rule\n"}, ui).ok)
		tf_before, ok_before, sym_before := library_instructions_file("AGENTS.md")
		testing.expect(t, ok_before && !sym_before && strings.contains(tf_before.text, "v1 rule"))

		ro := run_command(Doc_Open{path = agents_md}, ui)
		testing.expect(t, ro.ok, ro.error)
		doc_id := lib_json_u64(t, ro.data, "doc_id")
		rev_before := ui_control_plane_rev
		re := run_command(Doc_Edit{doc_id = doc_id, base_rev = 0, ops = []string{`{"at":0,"del":10,"ins":"- v2 saved\n"}`}}, ui)
		testing.expect(t, re.ok, re.error)
		rs := run_command(Doc_Save{doc_id = doc_id}, ui)
		testing.expect(t, rs.ok, rs.error)
		testing.expect(t, ui_control_plane_rev > rev_before, "Doc_Save bumped control plane")
		tf_after, ok_after, sym_after := library_instructions_file("AGENTS.md")
		testing.expect(t, ok_after && !sym_after && strings.contains(tf_after.text, "v2 saved"), tf_after.text)

		// 7. Create_File / Rename_Path / Delete_Path invalidation on <proj>/.deckhand/agents/
		testing.expect_value(t, len(subagent_load_project_managed_profiles(only_workspace = e.proj_dir)), 0)
		proj_agents := fmt.tprintf("%s/.deckhand/agents", e.proj_dir)
		os.make_directory_all(proj_agents)
		p1 := fmt.tprintf("%s/alpha.md", proj_agents)
		p2 := fmt.tprintf("%s/beta.md", proj_agents)
		testing.expect(t, run_command(Create_File{path = p1}, ui).ok)
		pp1 := subagent_load_project_managed_profiles(only_workspace = e.proj_dir)
		testing.expect(t, len(pp1) == 1 && pp1[0].slug == "alpha", "Create_File invalidated project profiles")
		testing.expect(t, run_command(Rename_Path{from = p1, to = p2}, ui).ok)
		pp2 := subagent_load_project_managed_profiles(only_workspace = e.proj_dir)
		testing.expect(t, len(pp2) == 1 && pp2[0].slug == "beta", "Rename_Path invalidated project profiles")
		saved_trash := fs_trash_fn
		fs_trash_fn = proc(path: string) -> bool {return os.remove(path) == nil}
		defer fs_trash_fn = saved_trash
		r_del_ask := run_command(Delete_Path{path = p2}, ui)
		testing.expect(t, r_del_ask.confirm_token != "", "Delete_Path asks confirmation")
		r_del := run_command(Delete_Path{path = p2, confirm = r_del_ask.confirm_token}, ui)
		testing.expect(t, r_del.ok, r_del.error)
		testing.expect_value(t, len(subagent_load_project_managed_profiles(only_workspace = e.proj_dir)), 0)

		// 8. Fs_Changed (separate-core) and direct library_store_note_fs_changed (in-process) invalidation
		pi_md := fmt.tprintf("%s/instructions/pi.md", e.notes)
		ext_prof := fmt.tprintf("%s/instructions/agents/ext-bot.md", e.notes)
		inst_dir := fmt.tprintf("%s/instructions", e.notes)
		sk_dir := fmt.tprintf("%s/skills/ext-skill", e.notes)
		sk_md := fmt.tprintf("%s/SKILL.md", sk_dir)
		os.make_directory_all(fmt.tprintf("%s/instructions/agents", e.notes))
		os.make_directory_all(sk_dir)
		testing.expect_value(t, os.write_entire_file(sk_md, transmute([]u8)string("---\nname: ext-skill\ndescription: v1\n---\nBody.\n")), nil)
		skills_snapshot_reset_for_test()
		// Warm .Instructions, .Profiles_Global, .Watch_Dirs, and skills_snapshot.
		_, _, _ = library_instructions_file("pi.md")
		_ = subagent_load_custom_managed_profiles()
		_ = library_store_watch_dirs()
		_, _ = skills_scan_all()
		scans_before_fs := skills_snapshot_disk_scans_for_test()
		wd_loads_before := library_store_stats().loads[.Watch_Dirs]
		// Mutate on disk directly without Deckhand command.
		testing.expect_value(t, os.write_entire_file(pi_md, transmute([]u8)string("- external edit\n")), nil)
		testing.expect_value(t, os.write_entire_file(ext_prof, transmute([]u8)string("---\ndescription: External\n---\nBody.\n")), nil)
		// Before Fs_Changed: warm cache serves previous data (0 disk I/O).
		tf_stale, _, _ := library_instructions_file("pi.md")
		testing.expect(t, strings.contains(tf_stale.text, "fresh pi rule"), "warm cache held prior bytes before Fs_Changed")
		testing.expect_value(t, len(subagent_load_custom_managed_profiles()), 0)
		// Separate-core Fs_Changed -> invalidates .Instructions, .Profiles_Global, .Watch_Dirs, skills_snapshot.
		rev_fs := ui_control_plane_rev
		testing.expect(t, run_command(Fs_Changed{paths = []string{pi_md, ext_prof, inst_dir, sk_md}}, Caller{kind = .Internal}).ok)
		testing.expect(t, ui_control_plane_rev > rev_fs, "Fs_Changed bumped control plane")
		tf_fresh, _, _ := library_instructions_file("pi.md")
		testing.expect(t, strings.contains(tf_fresh.text, "external edit"), tf_fresh.text)
		ext_loaded := subagent_load_custom_managed_profiles()
		testing.expect(t, len(ext_loaded) == 1 && ext_loaded[0].slug == "ext-bot", "Fs_Changed invalidated global profiles")
		_ = library_store_watch_dirs()
		testing.expect(t, library_store_stats().loads[.Watch_Dirs] > wd_loads_before, "Fs_Changed invalidated watch dirs")
		_, _ = skills_scan_all()
		testing.expect(t, skills_snapshot_disk_scans_for_test() > scans_before_fs, "Fs_Changed invalidated skills_snapshot")

		// Direct library_store_note_fs_changed (in-process editor_tick path) invalidates the same slots + skills_snapshot.
		scans_before_direct := skills_snapshot_disk_scans_for_test()
		wd_loads_direct := library_store_stats().loads[.Watch_Dirs]
		testing.expect_value(t, os.write_entire_file(pi_md, transmute([]u8)string("- in-process edit\n")), nil)
		ext_prof2 := fmt.tprintf("%s/instructions/agents/inproc-bot.md", e.notes)
		testing.expect_value(t, os.write_entire_file(ext_prof2, transmute([]u8)string("---\ndescription: Inproc\n---\nBody.\n")), nil)
		rev_direct := ui_control_plane_rev
		library_store_note_fs_changed([]string{pi_md, ext_prof2, inst_dir, sk_md})
		testing.expect(t, ui_control_plane_rev > rev_direct, "in-process note_fs_changed bumped control plane")
		tf_direct, _, _ := library_instructions_file("pi.md")
		testing.expect(t, strings.contains(tf_direct.text, "in-process edit"), tf_direct.text)
		ext_loaded2 := subagent_load_custom_managed_profiles()
		testing.expect_value(t, len(ext_loaded2), 2)
		_ = library_store_watch_dirs()
		testing.expect(t, library_store_stats().loads[.Watch_Dirs] > wd_loads_direct, "in-process note_fs_changed invalidated watch dirs")
		_, _ = skills_scan_all()
		testing.expect(t, skills_snapshot_disk_scans_for_test() > scans_before_direct, "in-process note_fs_changed invalidated skills_snapshot")

		// 9. Rescan invalidates out-of-band JSON store edits too.
		cat_path := catalog_file_path()
		// Warm catalog slot first before writing directly to disk.
		f_warm_rescan, _, _, _ := catalog_load()
		testing.expect(t, len(f_warm_rescan.defs) == 1 && f_warm_rescan.defs[0].id == "sk:one", "catalog warmed before out-of-band edit")
		f_res := Catalog_File{v = CATALOG_VERSION}
		f_res.defs = make([dynamic]Tool_Def, context.temp_allocator)
		append(&f_res.defs, Tool_Def{id = "sk:rescanned", name = "rescanned", kind = "skills", owner = "user", origin = "test", review = "approved", default_on = true})
		testing.expect_value(t, os.write_entire_file(cat_path, transmute([]u8)w08_encode(f_res)), nil)
		f_before_rescan, _, _, _ := catalog_load()
		testing.expect(t, len(f_before_rescan.defs) == 1 && f_before_rescan.defs[0].id == "sk:one", "cached before Rescan")
		testing.expect(t, run_command(Rescan{}, ui).ok)
		f_after_rescan, _, _, _ := catalog_load()
		testing.expect(t, len(f_after_rescan.defs) == 1 && f_after_rescan.defs[0].id == "sk:rescanned", "Rescan refreshed catalog")

		// 10. reload_watch_dirs() safely includes physical <notes_root>/{skills,instructions}, skipping symlinks.
		watch := reload_watch_dirs()
		real_skills := strings.trim_right(fs_real(fmt.tprintf("%s/skills", e.notes)), "/")
		real_inst := strings.trim_right(fs_real(fmt.tprintf("%s/instructions", e.notes)), "/")
		testing.expect(t, slice.contains(watch, real_skills), "reload_watch_dirs includes notes/skills")
		testing.expect(t, slice.contains(watch, real_inst), "reload_watch_dirs includes notes/instructions")
		// Replace skills dir with a symlink and verify it is NOT watched.
		sym_target := fmt.tprintf("%s/sym-skills", e.root)
		os.make_directory_all(sym_target)
		skills_dir := fmt.tprintf("%s/skills", e.notes)
		os.remove_all(skills_dir)
		testing.expect_value(t, posix.symlink(strings.clone_to_cstring(sym_target, context.temp_allocator), strings.clone_to_cstring(skills_dir, context.temp_allocator)), posix.result.OK)
		library_store_invalidate({.Watch_Dirs})
		watch2 := reload_watch_dirs()
		testing.expect(t, !slice.contains(watch2, strings.trim_right(fs_real(sym_target), "/")), "symlinked skills dir not watched")
		testing.expect(t, slice.contains(watch2, real_inst), "real instructions dir still watched")
		testing.expect_value(t, library_store_check(), "")
	}

	// Proves:
	// 1. Zero dangling context.temp_allocator pointers (populate under disposable arena, destroy it, read warm).
	// 2. Zero memory leaks across repeated populate -> invalidate -> reset cycles.
	// 3. fsnap_reading misses are never latched into library_store.
	@(test)
	library_store_lifetimes_leaks_and_fsnap_non_latching :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		e := lib_test_begin(t, "lib-life")
		ui := Caller{kind = .UI}

		lib_seed_catalog(t, []Tool_Def{
			{id = "sk:persist", name = "persist", kind = "skills", owner = "user", origin = "test", review = "approved", default_on = true},
		})
		testing.expect(t, run_command(Setup_Template_Save{name = "Persist", harness = "pi", selections = []string{"sk:persist=on"}}, ui).ok)
		testing.expect(t, run_command(Set_Project_Harness{project_id = 42, harness = .Claude, field = "model", value = "claude-sonnet-4-6"}, ui).ok)
		testing.expect(t, tk_write(fmt.tprintf("%s/instructions/AGENTS.md", e.notes), "- durable rule\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/instructions/overrides.json", e.notes), `{"pi":"append"}`))
		testing.expect(t, run_command(Instruction_Plan{project_id = 42, harness = "pi", apply = true}, ui).ok)
		testing.expect(t, tk_write(fmt.tprintf("%s/instructions/agents/durable-bot.md", e.notes), "---\ndescription: Durable\n---\nBody.\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/.deckhand/agents/proj-durable.md", e.proj_dir), "---\ndescription: Proj Durable\n---\nBody.\n"))

		// 1. Populate all slots under a disposable temp_allocator arena, then destroy that arena.
		library_store_reset()
		{
			tmp_arena: virtual.Arena
			testing.expect_value(t, virtual.arena_init_growing(&tmp_arena), virtual.Allocator_Error.None)
			saved_temp := context.temp_allocator
			context.temp_allocator = virtual.arena_allocator(&tmp_arena)
			_, _, _, _ = catalog_load()
			_, _, _, _ = templates_load()
			_, _, _ = project_harness_load()
			_ = instruction_evidence_load()
			_ = instruction_override_mode("pi")
			_ = subagent_load_role_profile(SUBAGENT_ROLES[0])
			_ = subagent_load_custom_managed_profiles()
			_ = subagent_load_project_managed_profiles(only_workspace = e.proj_dir)
			_ = library_notes_real_root(e.notes)
			_ = library_store_watch_dirs()
			context.temp_allocator = saved_temp
			virtual.arena_destroy(&tmp_arena)
		}
		testing.expect_value(t, library_store_check(), "")

		// Every warm read after unmapping the populate temp arena must succeed intact with 0 disk calls.
		{
			frame_io_scope("library_store_post_unmap")
			frame_io_take()
			cf, _, _, cerr := catalog_load()
			tf, _, _, terr := templates_load()
			ph, _, perr := project_harness_load()
			ev := instruction_evidence_load()
			mode := instruction_override_mode("pi")
			ag, ag_ok, ag_sym := library_instructions_file("AGENTS.md")
			gc := subagent_load_custom_managed_profiles()
			pc := subagent_load_project_managed_profiles(only_workspace = e.proj_dir)
			real := library_notes_real_root(e.notes)
			watch := library_store_watch_dirs()
			io := frame_io_take()

			testing.expect_value(t, io.calls, 0)
			testing.expect(t, cerr == "" && len(cf.defs) == 1 && cf.defs[0].id == "sk:persist")
			testing.expect(t, terr == "" && len(tf.templates) == 1 && tf.templates[0].name == "Persist")
			testing.expect(t, perr == "" && len(ph.choices) == 1 && ph.choices[0].model == "claude-sonnet-4-6")
			testing.expect(t, len(ev.targets) == 1 && mode == .Append && ag_ok && !ag_sym && strings.contains(ag.text, "durable rule"))
			testing.expect(t, len(gc) == 1 && gc[0].slug == "durable-bot")
			testing.expect(t, len(pc) == 1 && pc[0].slug == "proj-durable")
			testing.expect(t, real != "" && len(watch) == 2)
		}

		// 2. Repeated populate -> invalidate -> reset cycles track lib_store's own heap allocations
		// (arenas, project profile maps & keys) and leave 0 tracked leaks, 0 bad frees, 0 live arenas.
		library_store_reset()
		testing.expect_value(t, library_store_live_arenas(), 0)
		track: mem.Tracking_Allocator
		mem.tracking_allocator_init(&track, runtime.heap_allocator())
		defer mem.tracking_allocator_destroy(&track)
		tracked := mem.tracking_allocator(&track)
		lib_store_test_allocator = tracked
		defer {
			library_store_reset()
			lib_store_test_allocator = {}
		}
		for _ in 0 ..< 4 {
			_, _, _, _ = library_catalog_load(allocator = context.temp_allocator)
			_, _, _, _ = library_templates_load(allocator = context.temp_allocator)
			_, _, _ = library_project_harness_load(allocator = context.temp_allocator)
			_ = library_evidence_load(allocator = context.temp_allocator)
			_ = library_instruction_override_mode("pi")
			_ = library_subagent_role_profile(SUBAGENT_ROLES[0], allocator = context.temp_allocator)
			_ = library_subagent_custom_profiles(allocator = context.temp_allocator, archived = false)
			_ = library_subagent_custom_profiles(allocator = context.temp_allocator, archived = true)
			_ = library_subagent_project_profiles(allocator = context.temp_allocator, archived = false, only_workspace = e.proj_dir)
			_ = library_subagent_project_profiles(allocator = context.temp_allocator, archived = true, only_workspace = e.proj_dir)
			_ = library_notes_real_root(e.notes, allocator = context.temp_allocator)
			_ = library_store_watch_dirs(allocator = context.temp_allocator)
			testing.expect(t, library_store_live_arenas() > 0, "sometimes: populated store holds live arenas")
			testing.expect_value(t, library_store_check(), "")
			library_store_invalidate_all()
			testing.expect_value(t, library_store_live_arenas(), 0)
			testing.expect_value(t, library_store_check(), "")
		}
		library_store_reset()
		testing.expect_value(t, library_store_live_arenas(), 0)
		testing.expect_value(t, library_store_check(), "")
		testing.expect(t, track.total_allocation_count > 0, "sometimes: tracked allocator recorded lib_store heap allocations")
		testing.expect_value(t, len(track.allocation_map), 0)
		testing.expect_value(t, len(track.bad_free_array), 0)

		// Also verify explicit non-temp allocator return (including project_harness write.path) survives temp arena wipe & frees cleanly.
		lib_store_test_allocator = {}
		cf_t, txt_t, _, _ := library_catalog_load(allocator = tracked)
		ph_t, pw_t, _ := library_project_harness_load(allocator = tracked)
		testing.expect(t, len(track.allocation_map) > 0, "tracked allocator used for returned values")
		delete(pw_t.path, tracked)
		delete(pw_t.before, tracked)
		for x in ph_t.choices {
			delete(x.workspace, tracked); delete(x.harness, tracked); delete(x.account, tracked)
			delete(x.model, tracked); delete(x.thinking, tracked); delete(x.flags, tracked)
		}
		delete(ph_t.choices)
		delete(txt_t, tracked)
		for d in cf_t.defs {
			delete(d.id, tracked); delete(d.name, tracked); delete(d.kind, tracked)
			delete(d.owner, tracked); delete(d.origin, tracked); delete(d.version, tracked)
			delete(d.project, tracked); delete(d.review, tracked)
			for s in d.harnesses do delete(s, tracked); delete(d.harnesses)
			for s in d.projects do delete(s, tracked); delete(d.projects)
			for s in d.models do delete(s, tracked); delete(d.models)
		}
		delete(cf_t.defs)
		for g in cf_t.globals {delete(g.id, tracked); delete(g.mode, tracked); delete(g.origin, tracked)}
		delete(cf_t.globals)
		for w in cf_t.workspaces {
			delete(w.key, tracked)
			for te in w.tools {delete(te.id, tracked); delete(te.mode, tracked); delete(te.origin, tracked)}
			delete(w.tools)
		}
		delete(cf_t.workspaces)
		testing.expect_value(t, len(track.allocation_map), 0)
		testing.expect_value(t, len(track.bad_free_array), 0)
		library_store_reset()
		testing.expect_value(t, library_store_live_arenas(), 0)
		testing.expect_value(t, library_store_check(), "")

		// 3. fsnap_reading non-latching: a miss inside fsnap_scope never latches empty/stale state.
		fsnap_on = true
		defer {
			fsnap_reset()
			fsnap_on = false
		}
		library_store_reset()
		{
			fsnap_scope()
			testing.expect(t, fsnap_reading)
			_, _, _, _ = catalog_load()
			_ = instruction_override_mode("pi")
			_ = subagent_load_custom_managed_profiles()
			testing.expect(t, fsnap_misses() > 0, "sometimes: cold fsnap scope missed")
		}
		st_after_miss := library_store_stats()
		testing.expect_value(t, st_after_miss.loads[.Catalog], 0)
		testing.expect_value(t, st_after_miss.loads[.Instructions], 0)
		testing.expect_value(t, st_after_miss.loads[.Profiles_Global], 0)
		// Real load after fsnap_scope ends sees the actual disk content.
		cf_ok, _, _, _ := catalog_load()
		testing.expect(t, len(cf_ok.defs) == 1 && cf_ok.defs[0].id == "sk:persist", "miss was not latched")
		testing.expect_value(t, instruction_override_mode("pi"), Instruction_Override_Mode.Append)
		testing.expect_value(t, len(subagent_load_custom_managed_profiles()), 1)
		testing.expect_value(t, library_store_check(), "")
	}

	// P1 #2: Set_Home (drawer toggle) does NOT evict warm library slots or skills_snapshot;
	// Set_Home_Dir and Set_Folder DO invalidate library_store, skills_snapshot, fsnap, and
	// control plane, and lib_cached_notes_real_in_memory never cross-contaminates /real/A vs /real/B.
	@(test)
	library_store_set_home_vs_folder_and_root_guard :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		e := lib_test_begin(t, "lib-home-guard")
		ui := Caller{kind = .UI}

		// Create two distinct real vaults and two symlinks pointing at them.
		real_a := fmt.tprintf("%s/real-a", e.root)
		real_b := fmt.tprintf("%s/real-b", e.root)
		link_a := fmt.tprintf("%s/link-a", e.root)
		link_b := fmt.tprintf("%s/link-b", e.root)
		chats_dir := fmt.tprintf("%s/chats-custom", e.root)
		for d in ([]string{
			fmt.tprintf("%s/instructions", real_a), fmt.tprintf("%s/skills/sk-a", real_a),
			fmt.tprintf("%s/instructions", real_b), fmt.tprintf("%s/skills/sk-b", real_b),
			chats_dir,
		}) {
			os.make_directory_all(d)
		}
		testing.expect_value(t, posix.symlink(strings.clone_to_cstring(real_a, context.temp_allocator), strings.clone_to_cstring(link_a, context.temp_allocator)), posix.result.OK)
		testing.expect_value(t, posix.symlink(strings.clone_to_cstring(real_b, context.temp_allocator), strings.clone_to_cstring(link_b, context.temp_allocator)), posix.result.OK)
		testing.expect(t, tk_write(fmt.tprintf("%s/instructions/AGENTS.md", real_a), "- rules from vault A\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/instructions/AGENTS.md", real_b), "- rules from vault B\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/skills/sk-a/SKILL.md", real_a), "---\nname: sk-a\ndescription: A\n---\nA\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/skills/sk-b/SKILL.md", real_b), "---\nname: sk-b\ndescription: B\n---\nB\n"))

		// Use heap-owned strings for state.settings.home_dir so Set_Home_Dir can delete cleanly.
		state.settings.home_dir = strings.clone(link_a)
		defer {
			delete(state.settings.home_dir); state.settings.home_dir = ""
			delete(state.home_dir_prev); state.home_dir_prev = ""
			for k in Folder_Kind {
				delete(state.settings.folders[k])
				state.settings.folders[k] = ""
			}
		}

		// Warm library_store + skills_snapshot on vault A.
		library_store_reset()
		skills_snapshot_reset_for_test()
		real_a_phys := library_notes_real_root(link_a)
		testing.expect(t, real_a_phys != "")
		_ = library_store_watch_dirs()
		tf_a, ok_a, _ := library_instructions_file("AGENTS.md")
		testing.expect(t, ok_a && strings.contains(tf_a.text, "vault A"))
		_, _ = skills_scan_all()
		scans_a := skills_snapshot_disk_scans_for_test()
		stats_before_home := library_store_stats()

		// (a) Set_Home (drawer toggle) must NOT evict warm library slots or skills_snapshot.
		testing.expect(t, run_command(Set_Home{open = false}, ui).ok)
		ui_control_plane_note(Set_Home{open = true}, {ok = true})
		tf_a2, ok_a2, _ := library_instructions_file("AGENTS.md")
		_ = library_notes_real_root(link_a)
		_ = library_store_watch_dirs()
		_, _ = skills_scan_all()
		stats_after_home := library_store_stats()
		testing.expect(t, ok_a2 && strings.contains(tf_a2.text, "vault A"))
		testing.expect_value(t, stats_after_home.invalidations, stats_before_home.invalidations)
		testing.expect_value(t, stats_after_home.loads[.Instructions], stats_before_home.loads[.Instructions])
		testing.expect_value(t, stats_after_home.loads[.Notes_Real], stats_before_home.loads[.Notes_Real])
		testing.expect_value(t, stats_after_home.loads[.Watch_Dirs], stats_before_home.loads[.Watch_Dirs])
		testing.expect_value(t, skills_snapshot_disk_scans_for_test(), scans_a)

		// Root-mismatch guard: even if home_dir changes without invalidation, cached real_a must
		// NOT be returned for link_b and must never cross-contaminate library_instructions_read_if_managed.
		saved_hd := state.settings.home_dir
		state.settings.home_dir = link_b
		src_cross, managed_cross := library_instructions_read_if_managed(fmt.tprintf("%s/instructions/AGENTS.md", real_a_phys))
		testing.expect(t, !managed_cross && src_cross.text == "", "stale /real/A never matched while notes_root is B")
		state.settings.home_dir = saved_hd

		// (b) Set_Home_Dir invalidates library_store + skills_snapshot and bumps control plane.
		rev_before_hd := ui_control_plane_rev
		inv_before_hd := library_store_stats().invalidations
		testing.expect(t, run_command(Set_Home_Dir{path = link_b}, ui).ok)
		testing.expect(t, ui_control_plane_rev > rev_before_hd, "Set_Home_Dir bumped control plane")
		testing.expect(t, library_store_stats().invalidations > inv_before_hd, "Set_Home_Dir invalidated library_store")

		tf_b, ok_b, _ := library_instructions_file("AGENTS.md")
		testing.expect(t, ok_b && strings.contains(tf_b.text, "vault B"), tf_b.text)
		real_b_phys := library_notes_real_root(link_b)
		testing.expect(t, real_b_phys != "" && real_b_phys != real_a_phys)
		_, _ = skills_scan_all()
		testing.expect(t, skills_snapshot_disk_scans_for_test() > scans_a, "Set_Home_Dir invalidated skills_snapshot")

		// Verify /real/A is NOT managed while /real/B IS managed with vault B bytes.
		_, managed_a := library_instructions_read_if_managed(fmt.tprintf("%s/instructions/AGENTS.md", real_a_phys))
		testing.expect(t, !managed_a, "/real/A not cross-contaminated after Set_Home_Dir to B")
		src_b, managed_b := library_instructions_read_if_managed(fmt.tprintf("%s/instructions/AGENTS.md", real_b_phys))
		testing.expect(t, managed_b && src_b.exists && strings.contains(src_b.text, "vault B"), "vault B physical path served cleanly")

		// (c) Set_Folder also invalidates library_store + skills_snapshot and bumps control plane.
		scans_before_sf := skills_snapshot_disk_scans_for_test()
		inv_before_sf := library_store_stats().invalidations
		rev_before_sf := ui_control_plane_rev
		testing.expect(t, run_command(Set_Folder{kind = .Chats, path = chats_dir}, ui).ok)
		testing.expect(t, ui_control_plane_rev > rev_before_sf, "Set_Folder bumped control plane")
		testing.expect(t, library_store_stats().invalidations > inv_before_sf, "Set_Folder invalidated library_store")
		_, _ = skills_scan_all()
		testing.expect(t, skills_snapshot_disk_scans_for_test() > scans_before_sf, "Set_Folder invalidated skills_snapshot")
		testing.expect_value(t, library_store_check(), "")
	}

	// P1 #3: When notes_root traverses a symlink and .Notes_Real + .Watch_Dirs are cold,
	// Doc_Save, library_store_note_path_changed, and library_store_note_fs_changed receiving
	// canonical physical (fs_real) paths still invalidate .Instructions and .Profiles_Global.
	@(test)
	library_store_symlink_notes_root_cold_invalidation :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		e := lib_test_begin(t, "lib-sym-cold")
		ui := Caller{kind = .UI}

		real_notes := fmt.tprintf("%s/real-vault", e.root)
		link_notes := fmt.tprintf("%s/link-vault", e.root)
		os.make_directory_all(fmt.tprintf("%s/instructions/agents", real_notes))
		testing.expect_value(t, posix.symlink(strings.clone_to_cstring(real_notes, context.temp_allocator), strings.clone_to_cstring(link_notes, context.temp_allocator)), posix.result.OK)

		state.settings.home_dir = link_notes
		phys_notes := strings.trim_right(fs_real(link_notes), "/")
		phys_agents_md := fmt.tprintf("%s/instructions/AGENTS.md", phys_notes)
		phys_custom_md := fmt.tprintf("%s/instructions/agents/sym-bot.md", phys_notes)
		phys_fs_bot_md := fmt.tprintf("%s/instructions/agents/sym-fs-bot.md", phys_notes)
		testing.expect(t, phys_notes != "" && phys_notes != link_notes)

		testing.expect_value(t, os.write_entire_file(phys_agents_md, transmute([]u8)string("- v1 sym\n")), nil)

		// 1. Doc_Save with .Notes_Real and .Watch_Dirs COLD.
		library_store_reset()
		doc_service_reset()
		tf1, ok1, _ := library_instructions_file("AGENTS.md")
		testing.expect(t, ok1 && strings.contains(tf1.text, "v1 sym"))
		library_store_invalidate({.Notes_Real, .Watch_Dirs})

		ro := run_command(Doc_Open{path = fmt.tprintf("%s/instructions/AGENTS.md", link_notes)}, ui)
		testing.expect(t, ro.ok, ro.error)
		doc_id := lib_json_u64(t, ro.data, "doc_id")
		re := run_command(Doc_Edit{doc_id = doc_id, base_rev = 0, ops = []string{`{"at":0,"del":9,"ins":"- v2 doc\n"}`}}, ui)
		testing.expect(t, re.ok, re.error)
		rs := run_command(Doc_Save{doc_id = doc_id}, ui)
		testing.expect(t, rs.ok, rs.error)
		tf2, ok2, _ := library_instructions_file("AGENTS.md")
		testing.expect(t, ok2 && strings.contains(tf2.text, "v2 doc"), tf2.text)

		// 2. library_store_note_path_changed on physical AGENTS.md and agents/*.md with .Notes_Real + .Watch_Dirs COLD.
		_ = subagent_load_custom_managed_profiles()
		testing.expect_value(t, len(subagent_load_custom_managed_profiles()), 0)
		testing.expect_value(t, os.write_entire_file(phys_agents_md, transmute([]u8)string("- v3 path\n")), nil)
		testing.expect_value(t, os.write_entire_file(phys_custom_md, transmute([]u8)string("---\ndescription: Sym Bot\n---\nBody.\n")), nil)
		library_store_invalidate({.Notes_Real, .Watch_Dirs})
		testing.expect(t, library_store_note_path_changed(phys_agents_md, bump_cp = true))
		library_store_invalidate({.Notes_Real, .Watch_Dirs})
		testing.expect(t, library_store_note_path_changed(phys_custom_md, bump_cp = true))

		tf3, ok3, _ := library_instructions_file("AGENTS.md")
		testing.expect(t, ok3 && strings.contains(tf3.text, "v3 path"), tf3.text)
		profs1 := subagent_load_custom_managed_profiles()
		testing.expect(t, len(profs1) == 1 && profs1[0].slug == "sym-bot", "path_changed invalidated global profiles via physical path")

		// 3. library_store_note_fs_changed on physical AGENTS.md and agents/*.md with .Notes_Real + .Watch_Dirs COLD.
		testing.expect_value(t, os.write_entire_file(phys_agents_md, transmute([]u8)string("- v4 fsev\n")), nil)
		testing.expect_value(t, os.write_entire_file(phys_fs_bot_md, transmute([]u8)string("---\ndescription: Sym FS Bot\n---\nBody.\n")), nil)
		library_store_invalidate({.Notes_Real, .Watch_Dirs})
		library_store_note_fs_changed([]string{phys_agents_md, phys_fs_bot_md})

		tf4, ok4, _ := library_instructions_file("AGENTS.md")
		testing.expect(t, ok4 && strings.contains(tf4.text, "v4 fsev"), tf4.text)
		profs2 := subagent_load_custom_managed_profiles()
		testing.expect_value(t, len(profs2), 2)
		testing.expect_value(t, library_store_check(), "")
	}

	// P1 #4: Fs_Copy_Done (full and partial copies), Rescan_Done, and Projects_Forget_Missing
	// invalidate cached project profiles / stores properly.
	@(test)
	library_store_copy_rescan_and_forget_missing_invalidation :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		e := lib_test_begin(t, "lib-p1-4")
		ui := Caller{kind = .UI}

		// Negative-cache project profiles for e.proj_dir (0 profiles).
		library_store_reset()
		testing.expect_value(t, len(subagent_load_project_managed_profiles(only_workspace = e.proj_dir)), 0)

		// 1a. Fs_Copy_Done (full copy, copied > 0, err == "") invalidates negative-cached project profiles.
		proj_agents := fmt.tprintf("%s/.deckhand/agents", e.proj_dir)
		os.make_directory_all(proj_agents)
		copied_path := fmt.tprintf("%s/copied-bot.md", proj_agents)
		testing.expect_value(t, os.write_entire_file(copied_path, transmute([]u8)string("---\ndescription: Copied\n---\nBody.\n")), nil)
		// Still negative-cached before Fs_Copy_Done.
		testing.expect_value(t, len(subagent_load_project_managed_profiles(only_workspace = e.proj_dir)), 0)
		rev_copy := ui_control_plane_rev
		r_copy := run_command(Fs_Copy_Done{path = copied_path, copied = 1, total = 1}, Caller{kind = .Internal})
		testing.expect(t, r_copy.ok, r_copy.error)
		testing.expect(t, ui_control_plane_rev > rev_copy, "Fs_Copy_Done bumped control plane")
		pp1 := subagent_load_project_managed_profiles(only_workspace = e.proj_dir)
		testing.expect(t, len(pp1) == 1 && pp1[0].slug == "copied-bot", "Fs_Copy_Done invalidated project profiles")

		// 1b. Fs_Copy_Done (partial copy, copied > 0, err != "" -> fs_copy_done returns !ok) STILL invalidates!
		partial_path := fmt.tprintf("%s/partial-bot.md", proj_agents)
		testing.expect_value(t, os.write_entire_file(partial_path, transmute([]u8)string("---\ndescription: Partial\n---\nBody.\n")), nil)
		testing.expect_value(t, len(subagent_load_project_managed_profiles(only_workspace = e.proj_dir)), 1)
		rev_part := ui_control_plane_rev
		r_part := fs_copy_done(Fs_Copy_Done{path = partial_path, copied = 1, total = 2, failed = "second.md", err = "disk full"})
		defer {delete(r_part.error); delete(r_part.data)}
		testing.expect(t, !r_part.ok, "partial copy returns error result")
		testing.expect(t, ui_control_plane_rev > rev_part, "partial Fs_Copy_Done still bumped control plane")
		pp2 := subagent_load_project_managed_profiles(only_workspace = e.proj_dir)
		testing.expect_value(t, len(pp2), 2)

		// 2. Rescan_Done invalidates project profiles & bumps control plane.
		rescan_bot := fmt.tprintf("%s/rescan-bot.md", proj_agents)
		testing.expect_value(t, os.write_entire_file(rescan_bot, transmute([]u8)string("---\ndescription: Rescanned\n---\nBody.\n")), nil)
		testing.expect_value(t, len(subagent_load_project_managed_profiles(only_workspace = e.proj_dir)), 2)
		rev_rescan := ui_control_plane_rev
		ui_control_plane_note(Rescan_Done{}, {ok = true})
		testing.expect(t, ui_control_plane_rev > rev_rescan, "Rescan_Done bumped control plane")
		pp3 := subagent_load_project_managed_profiles(only_workspace = e.proj_dir)
		testing.expect_value(t, len(pp3), 3)

		// 3. Projects_Forget_Missing invalidates .Profiles_Project and .Profiles_Project_Archived.
		miss_dir := fmt.tprintf("%s/missing-proj", e.root)
		os.make_directory_all(fmt.tprintf("%s/.deckhand/agents", miss_dir))
		testing.expect_value(t, os.write_entire_file(fmt.tprintf("%s/.deckhand/agents/miss-bot.md", miss_dir), transmute([]u8)string("---\ndescription: Missing\n---\nBody.\n")), nil)
		append(&state.projects, Project{id = 44, name = "miss", cwd = miss_dir})
		testing.expect_value(t, len(subagent_load_project_managed_profiles(only_workspace = miss_dir)), 1)
		// Mark missing and forget via Projects_Forget_Missing.
		for &p in state.projects do if p.id == 44 do p.missing = true
		inv_before_forget := library_store_stats().invalidations
		testing.expect(t, run_command(Projects_Forget_Missing{cwds = []string{miss_dir}}, ui).ok)
		testing.expect(t, library_store_stats().invalidations > inv_before_forget, "Projects_Forget_Missing invalidated project profile slots")
		testing.expect_value(t, len(subagent_load_project_managed_profiles(only_workspace = miss_dir)), 0)
		testing.expect_value(t, library_store_check(), "")
	}

	// P1 #5 & P2 #3: Symlinked <notes_root>/instructions never leaks paths into input.shared/addition,
	// plan.layers, or evidence.json (matching origin/main); missing non-symlink dir still records paths;
	// and {"v":0} catalog/templates/evidence pass library_store_check().
	@(test)
	library_store_symlink_instructions_and_v0_contract :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		e := lib_test_begin(t, "lib-sym-ins")
		ui := Caller{kind = .UI}

		// Replace <notes>/instructions with a symlink pointing outside.
		sym_target := fmt.tprintf("%s/outside-instructions", e.root)
		os.make_directory_all(sym_target)
		testing.expect(t, tk_write(fmt.tprintf("%s/AGENTS.md", sym_target), "- leaked secret rule\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/pi.md", sym_target), "- leaked pi addition\n"))
		idir := fmt.tprintf("%s/instructions", e.notes)
		os.remove_all(idir)
		testing.expect_value(t, posix.symlink(strings.clone_to_cstring(sym_target, context.temp_allocator), strings.clone_to_cstring(idir, context.temp_allocator)), posix.result.OK)
		library_store_reset()

		tf, idir_ok, idir_sym := library_instructions_file("AGENTS.md")
		testing.expect(t, !idir_ok && idir_sym && tf.path == "" && !tf.exists, "symlinked instructions dir flagged cleanly")

		pi_adapter := HARNESS_ADAPTERS_BUILTIN[.Pi]
		inp := instruction_plan_input_with_natives(pi_adapter, "", nil)
		testing.expect_value(t, inp.shared.path, "")
		testing.expect_value(t, inp.addition.path, "")
		testing.expect(t, !inp.shared.exists && !inp.addition.exists)
		plan, plan_err := instruction_plan_resolve(inp)
		testing.expect_value(t, plan_err, "")
		for layer in plan.layers {
			testing.expect(t, !strings.contains(layer.path, "/instructions/"), layer.path)
		}
		testing.expect(t, run_command(Instruction_Plan{harness = "pi", apply = true}, ui).ok)
		ev := instruction_evidence_load(fresh = true)
		for target in ev.targets {
			for src in target.sources {
				testing.expect(t, !strings.contains(src.path, "/instructions/"), src.path)
			}
		}
		testing.expect_value(t, library_store_check(), "")

		// Contrast: non-symlink missing <notes>/instructions still populates missing paths (matching origin/main).
		os.remove(idir)
		library_store_invalidate({.Instructions})
		_, miss_ok, miss_sym := library_instructions_file("AGENTS.md")
		testing.expect(t, !miss_ok && !miss_sym, "missing non-symlink dir is not flagged as symlink")
		inp_miss := instruction_plan_input_with_natives(pi_adapter, "", nil)
		testing.expect_value(t, inp_miss.shared.path, fmt.tprintf("%s/AGENTS.md", idir))
		testing.expect_value(t, inp_miss.addition.path, fmt.tprintf("%s/pi.md", idir))
		testing.expect(t, !inp_miss.shared.exists && !inp_miss.addition.exists)

		// P2 #3: {"v":0} catalog, templates, and evidence files load cleanly and satisfy library_store_check().
		testing.expect(t, tk_write(catalog_file_path(), `{"v":0}`))
		testing.expect(t, tk_write(templates_file_path(), `{"v":0}`))
		os.make_directory_all(instruction_plans_dir())
		testing.expect(t, tk_write(fmt.tprintf("%s/%s", instruction_plans_dir(), INSTRUCTION_EVIDENCE_FILE), `{"v":0}`))
		library_store_reset()
		_, _, _, cerr := catalog_load()
		_, _, _, terr := templates_load()
		_ = instruction_evidence_load()
		testing.expect_value(t, cerr, "")
		testing.expect_value(t, terr, "")
		testing.expect_value(t, library_store_check(), "")
	}

	// Proves write-site invalidation: direct store saves (w08_commit for catalog & templates,
	// project_harness_save for project-harnesses, and instruction_plan_apply for evidence)
	// invalidate their corresponding library_store slots automatically WITHOUT run_command.
	@(test)
	library_store_direct_store_writes_invalidate_without_run_command :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		e := lib_test_begin(t, "lib-direct-save")
		library_store_reset()

		// 1. Direct catalog save via w08_commit (no run_command / no library_store_note_command).
		cf0, cb0, ce0, cerr0 := catalog_load()
		testing.expect(t, cerr0 == "" && !ce0 && len(cf0.defs) == 0)
		append(&cf0.defs, Tool_Def{id = "sk:direct", name = "direct", kind = "skills", owner = "user", origin = "test", review = "approved", default_on = true})
		cid_c, err_c := w08_commit([]W08_Write{{id = "setup:catalog", path = catalog_file_path(), before = cb0, exists = ce0, after = w08_encode(cf0)}}, "user", "direct catalog save", "direct test")
		testing.expect(t, err_c == "" && cid_c != 0, err_c)
		cf1, _, ce1, cerr1 := catalog_load()
		testing.expect(t, cerr1 == "" && ce1 && len(cf1.defs) == 1 && cf1.defs[0].id == "sk:direct", "direct w08_commit invalidated .Catalog")

		// 2. Direct templates save via w08_commit (no run_command).
		tf0, tb0, te0, terr0 := templates_load()
		testing.expect(t, terr0 == "" && !te0 && len(tf0.templates) == 0)
		append(&tf0.templates, Setup_Template{id = "direct-tpl", rev = 1, name = "Direct", harness = "pi"})
		cid_t, err_t := w08_commit([]W08_Write{{id = "setup:templates", path = templates_file_path(), before = tb0, exists = te0, after = w08_encode(tf0)}}, "user", "direct templates save", "direct test")
		testing.expect(t, err_t == "" && cid_t != 0, err_t)
		tf1, _, te1, terr1 := templates_load()
		testing.expect(t, terr1 == "" && te1 && len(tf1.templates) == 1 && tf1.templates[0].id == "direct-tpl", "direct w08_commit invalidated .Templates")

		// 3. Direct project_harness_save (no run_command).
		pf0, pw0, perr0 := project_harness_load()
		testing.expect(t, perr0 == "" && len(pf0.choices) == 0)
		append(&pf0.choices, Project_Harness{workspace = e.proj_dir, harness = "claude", model = "claude-sonnet-4-6"})
		rp, changed_p := project_harness_save(pw0, pf0, "direct project harness save")
		testing.expect(t, rp.ok && changed_p, rp.error)
		testing.expect_value(t, project_harness_for(e.proj_dir, .Claude).model, "claude-sonnet-4-6")

		// 4. Direct instruction_plan_apply (no run_command) invalidates .Evidence.
		ev0 := instruction_evidence_load()
		testing.expect_value(t, len(ev0.targets), 0)
		inp := instruction_plan_input_with_natives(HARNESS_ADAPTERS_BUILTIN[.Pi], "", nil)
		plan, perr := instruction_plan_resolve(inp)
		testing.expect_value(t, perr, "")
		_, save_err := instruction_plan_apply([]Effective_Instructions{plan}, []Instruction_Plan_Input{inp}, "user")
		testing.expect_value(t, save_err, "")
		ev1 := instruction_evidence_load()
		testing.expect_value(t, len(ev1.targets), 1)

		// 5. Clearing a customized subagent profile with whitespace-only text invalidates LIBRARY_PROFILE_SLOTS.
		ui := Caller{kind = .UI}
		worker_meta, w_ok := subagent_role_meta("worker")
		testing.expect(t, w_ok)
		r_set := run_command(Subagent_Profile_Set{role = "worker", text = "Custom worker override.\n"}, ui)
		testing.expect(t, r_set.ok, r_set.error)
		testing.expect(t, subagent_load_role_profile(worker_meta).customized, "worker profile should be customized")
		r_clr := run_command(Subagent_Profile_Set{role = "worker", text = "   \n"}, ui)
		testing.expect(t, r_clr.ok, r_clr.error)
		testing.expect(t, !subagent_load_role_profile(worker_meta).customized, "whitespace-only Subagent_Profile_Set must invalidate cached profile")

		// 6. Non-document Save_File (tab_host_after) invalidates managed instructions.
		agents_path := fmt.tprintf("%s/instructions/AGENTS.md", e.notes)
		os.make_directory_all(fmt.tprintf("%s/instructions", e.notes))
		testing.expect_value(t, os.write_entire_file(agents_path, transmute([]u8)string("- before Save_File\n")), nil)
		library_store_invalidate({.Instructions})
		tf_pre, ok_pre, _ := library_instructions_file("AGENTS.md")
		testing.expect(t, ok_pre && strings.contains(tf_pre.text, "before Save_File"), tf_pre.text)
		testing.expect_value(t, os.write_entire_file(agents_path, transmute([]u8)string("- saved via Save_File\n")), nil)
		// Still warm before Save_File route hook runs.
		tf_warm, _, _ := library_instructions_file("AGENTS.md")
		testing.expect(t, strings.contains(tf_warm.text, "before Save_File"))
		tab_id: u64 = 7701
		cloned_path := strings.clone(agents_path)
		tabs := make([dynamic]Tab, context.allocator)
		append(&tabs, Tab{id = tab_id, kind = Editor_Tab{path = cloned_path}})
		prev_open := len(state.open_sessions)
		append(&state.open_sessions, Open_Session{id = 7700, tabs = tabs})
		defer {
			for len(state.open_sessions) > prev_open {
				popped := pop(&state.open_sessions)
				delete(popped.tabs)
			}
			delete(cloned_path)
		}
		rev_save := ui_control_plane_rev
		r_save := Result{ok = true}
		_ = tab_host_after(Save_File{tab_id = tab_id}, ui, tab_id, &r_save, true)
		testing.expect(t, ui_control_plane_rev > rev_save, "Save_File bumped control plane")
		tf_post, ok_post, _ := library_instructions_file("AGENTS.md")
		testing.expect(t, ok_post && strings.contains(tf_post.text, "saved via Save_File"), tf_post.text)
		testing.expect_value(t, library_store_check(), "")
	}
}
