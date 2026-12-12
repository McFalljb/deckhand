package core

// The settings archive's area of the command transcripts (customization*.odin, subagent_*.odin,
// project_tidy.odin; transcript_test.odin, TR_AREAS). `set skills_sync` exports the skills to the
// harnesses again; `show subagent_export` is which subagents a harness's export gets.

import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"

tr_area_archive :: proc() -> Tr_Area {
	return {tables = {sets = TA_SETS[:], shows = TA_SHOWS[:]}}
}

@(private = "file")
TA_SETS := [?]Tr_Verb {
	// skills_sync: the skills exported to the harnesses again (skills_sync_harnesses, as at a start)
	{"skills_sync", "", 0, proc(tr: ^Tr, _: []string, _: map[string]string) {
		if _, err := skills_sync_harnesses(); err != "" do tr_fail(tr, fmt.tprintf("skills_sync: %s", err))
	}},
}

@(private = "file")
TA_SHOWS := [?]Tr_Verb {
	// subagent_export HARNESS [CWD]: the subagents a harness's export gets (global, or the project's)
	{"subagent_export", "", 2, proc(tr: ^Tr, args: []string, _: map[string]string) {
		if len(args) == 0 {
			tr_fail(tr, "show subagent_export HARNESS [CWD]")
			return
		}
		fmt.sbprintf(&tr.out, "  %s:", args[0])
		for e in subagent_collect_for_harness(args[0], args[1] if len(args) > 1 else "") do fmt.sbprintf(&tr.out, " %s", e.slug)
		fmt.sbprintf(&tr.out, "\n")
	}},
}

@(test)
cmd_settings_archive :: proc(t: ^testing.T) {cmdlog(t, "settings_archive")}

@(test)
cmd_settings_archive_profiles :: proc(t: ^testing.T) {cmdlog(t, "settings_archive_profiles")}

@(test)
cmd_projects_forget :: proc(t: ^testing.T) {cmdlog(t, "projects_forget")}

// The area's rows do what they say and refuse what they cannot read, where a golden update cannot
// take a mistake.
@(test)
cmd_harness_archive :: proc(t: ^testing.T) {
	{
		bad: Tr
		context.allocator = tr_begin(&bad, t)
		tr_run(&bad, {"fixture home", "fixture notes", "fixture file data/harness-skills x", "set skills_sync", "show subagent_export"})
		out := strings.clone(strings.to_string(bad.out), context.temp_allocator)
		failures := bad.failures
		tr_stop(&bad)
		for l in ([]string{"FAILED: skills_sync: ", "FAILED: show subagent_export HARNESS [CWD]"}) {
			testing.expectf(t, strings.contains(out, l), "%q in\n%s", l, out)
		}
		testing.expect_value(t, failures, 2)
	}
	tr: Tr
	context.allocator = tr_begin(&tr, t)
	defer tr_stop(&tr)
	tr_run(&tr, {"fixture home", "fixture notes", `fixture file notes/instructions/agents/c1.md "---\ndescription: d\nharnesses: [claude]\n---\nb\n"`})
	mark := len(tr.out.buf)
	tr_run(&tr, {"show subagent_export claude", "show subagent_export pi"})
	roles := strings.builder_make(context.temp_allocator)
	for r in SUBAGENT_ROLES do fmt.sbprintf(&roles, " %s", r.role)
	want := fmt.tprintf("show subagent_export claude\n  claude:%s c1\nshow subagent_export pi\n  pi:%s\n", strings.to_string(roles), strings.to_string(roles))
	testing.expectf(t, string(tr.out.buf[mark:]) == want, "%q", string(tr.out.buf[mark:]))
	// skills_sync: the skills exported (an active one there after it)
	tr_run(&tr, {`fixture file notes/skills/s1/SKILL.md "---\nname: s1\ndescription: d\nstatus: active\nversion: 1\ncreated_by: user\n---\nbody\n"`, "set skills_sync"})
	testing.expect(t, os.is_file(fmt.tprintf("%s/data/harness-skills/codex/s1/SKILL.md", tr.home)), "set skills_sync: exported")
	testing.expect_value(t, tr.failures, 0)
}
