package core

// `access: research` (jobs_note.odin, jobs.odin job_argv, job_research_args): a read job with a
// sandboxed shell. Its argv (JOB_RESEARCH_TOOLS last, after its guardrails' -e; no pi grep), the
// parse (and an unknown level still an error), and its guardrails' path through the integration
// folder. The runs (refused without the guardrails; the environment): jobs_steps_test.odin.

import "base:runtime"
import "core:fmt"
import "core:mem/virtual"
import "core:os"
import "core:slice"
import "core:strings"
import "core:testing"
import "core:time"

@(private = "file")
parse :: proc(access: string, extra := "") -> Job_Def {
	arena: virtual.Arena
	_ = virtual.arena_init_growing(&arena)
	text := fmt.tprintf("---\nid: r1\nenabled: true\nschedule: manual\naccess: %s\n---\n# R\n\n## Prompt\nLook.\n\n%s", access, extra)
	return job_parse(text, "/n/jobs/r1.md", virtual.arena_allocator(&arena)) // leaked in tests
}

@(test)
jobs_research_parse :: proc(t: ^testing.T) {
	d := parse("research")
	testing.expect_value(t, d.err, "")
	testing.expect_value(t, d.access, Job_Access.Research)
	// the other levels as before
	testing.expect_value(t, parse("read").access, Job_Access.Read)
	testing.expect_value(t, parse("full").access, Job_Access.Full)
	testing.expect(t, strings.contains(parse("workspace").err, "access: workspace is not supported yet"), parse("workspace").err)
	// an unknown level is still an error (the job does not run)
	for bad in ([]string{"sandbox", "Research", "research,full"}) {
		e := parse(bad).err
		testing.expectf(t, strings.contains(e, "access: read, research or full"), "%s: %q", bad, e)
	}
	// a research run cannot write handoff.json: a Handoff after its Prompt needs full
	h := parse("research", "## Handoff\nFix {key}.\n")
	testing.expect(t, strings.contains(h.err, "needs access: full"), h.err)
}

@(test)
jobs_research_argv :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved := pi_integration_override
	defer {pi_integration_override = saved; pi_integration_forget()}
	pi_integration_override = "" // no memory -e: the argv exactly
	pi_integration_forget()
	guard := []string{"-e", "/i/extensions/guardrails/readonly.ts"}
	argv := job_argv("/bin/pi", "/s", "uuid", "anthropic/m", "", "/pre.md", "look", .Research, guard)
	want := []string{"/bin/pi", "--mode", "json", "--session-dir", "/s", "--session-id", "uuid", "-e", "/i/extensions/guardrails/readonly.ts", "--model", "anthropic/m", "--tools", "read,find,ls,bash", "--exclude-tools", "mcp__*", "--no-mcp", "--append-system-prompt", "/pre.md", "--", "look"}
	testing.expectf(t, slice.equal(argv, want), "research argv:\n%v\nwant\n%v", argv, want)
	// no pi grep (it searches hidden files outside the sandbox); a read job keeps its own tools
	rt := JOB_RESEARCH_TOOLS
	testing.expect(t, !strings.contains(rt[1], "grep"), rt[1])
	ro := PI_READONLY_ARGS
	read := job_argv("/bin/pi", "/s", "uuid", "", "", "/pre.md", "x", .Read)
	testing.expect(t, slice.equal(read[len(read) - 9:len(read) - 4], ro[:]), "a read job: PI_READONLY_ARGS as before")
	for a in read do testing.expect(t, a != "read,find,ls,bash" && !strings.has_suffix(a, "readonly.ts"), "a read job: no research tools or guardrails")
	for a in job_argv("/bin/pi", "/s", "uuid", "", "", "/pre.md", "x", .Full) do testing.expect(t, a != "--tools" && a != "--no-mcp", "a full job: pi's own tools")
}

// The guardrails' -e is the integration folder's readonly.ts; none without it or on a pi too old
// for -e (the run is then refused: jobs_steps_test.odin).
@(test)
jobs_research_guardrails_path :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fmt.aprintf("%s/pd-research-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	defer {os.remove_all(dir); delete(dir)}
	os.make_directory_all(fmt.tprintf("%s/extensions/guardrails", dir))
	_ = os.write_entire_file(fmt.tprintf("%s/extensions.json", dir), transmute([]u8)string(`{"extensions":[]}`))
	saved_ov, saved_v := pi_integration_override, state.reload.pi_version
	defer {
		pi_integration_override = saved_ov
		state.reload.pi_version = saved_v
		pi_integration_forget()
	}
	pi_integration_override = dir
	state.reload.pi_version = "1.8.0"
	pi_integration_forget()
	testing.expect(t, job_research_args() == nil, "no readonly.ts: none")
	_ = os.write_entire_file(fmt.tprintf("%s/extensions/guardrails/readonly.ts", dir), transmute([]u8)string("export default () => {};\n"))
	pi_integration_forget()
	args := job_research_args()
	testing.expectf(t, len(args) == 2 && args[0] == "-e" && args[1] == fmt.tprintf("%s/extensions/guardrails/readonly.ts", dir), "%v", args)
	state.reload.pi_version = "1.0.0" // older than PI_MIN_VERSION: no -e
	testing.expect(t, job_research_args() == nil, "a pi too old for -e: none")
	state.reload.pi_version = "1.8.0"
	pi_integration_override = ""
	pi_integration_forget()
	testing.expect(t, job_research_args() == nil, "no integration: none")
}
