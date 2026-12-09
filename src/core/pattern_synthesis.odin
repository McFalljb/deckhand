package core

// The retired pattern synthesis command (Self-Improving Harness v3, PR 7). Cluster-backed
// synthesis used to spawn a model over sampled transcripts; that pipeline, its state file
// (synth-state.json, left on disk untouched) and its budget share are gone. Recurring corrections
// across sessions are a zero-LLM Case source now (recurring_corrections.odin), and a Case is
// diagnosed with Investigate (atlas_investigate). The command stays on the wire (grow-only API)
// and always refuses.

Synthesis_Run :: struct {
	dry_run: bool `cmd:"omit"`,
}

SYNTHESIS_RETIRED :: "pattern synthesis was retired; use Investigate on a Case"

synthesis_run_apply :: proc(c: Synthesis_Run, caller: Caller) -> (Result, bool) {
	return fail(SYNTHESIS_RETIRED), false
}
