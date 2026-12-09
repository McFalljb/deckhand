package core

// The zero-LLM recurring correction detector (recurring_corrections.odin).

import "core:strings"
import "core:testing"

@(test)
recurring_corrections_group_across_sessions :: proc(t: ^testing.T) {
	d1 := Synth_Session_Digest{
		session_label    = "sess_aaaa1111",
		user_corrections = make([dynamic]string, context.temp_allocator),
	}
	append(&d1.user_corrections,
		"Always run ./build.sh test with PATH=/usr/bin before opening pull request",
		"please don't use bun install for packages",
		"Please prefer ripgrep over grep in shell scripts",
		"Please prefer ripgrep over grep in shell scripts for speed", // duplicate in SAME session only
		"Please run prettier format check on typescript files before you edit frontend templates",
	)

	d2 := Synth_Session_Digest{
		session_label    = "sess_bbbb2222",
		user_corrections = make([dynamic]string, context.temp_allocator),
	}
	append(&d2.user_corrections,
		"Please always run ./build.sh test with PATH=/usr/bin before pull request",
		"please use bun install for packages", // opposite polarity to mid-sentence "don't"!
		"When you run database migration files never edit production schema directly without backup", // shares 3 generic words (run, files, edit) but unrelated (< 0.50 Jaccard)
	)

	d3 := Synth_Session_Digest{
		session_label    = "sess_cccc3333",
		user_corrections = make([dynamic]string, context.temp_allocator),
	}
	append(&d3.user_corrections,
		"Remember to always run ./build.sh test with PATH=/usr/bin before opening pull request",
	)

	digests := []Synth_Session_Digest{d1, d2, d3}
	rec := synth_detect_recurring_corrections(digests, context.allocator)
	defer {
		for &r in rec do synth_recurring_correction_free(&r, context.allocator)
		delete(rec)
	}

	// Only the ./build.sh test correction recurs across >= 2 distinct sessions with same polarity
	// and Jaccard >= 0.50.
	// - "please don't use bun install for packages" vs "please use bun install for packages" -> opposite polarity, MUST NOT group.
	// - "ripgrep" only appeared in d1 (twice in same session) -> MUST NOT emit.
	// - Unrelated long corrections sharing 3 generic words (run, files, edit) -> Jaccard < 0.50, MUST NOT group.
	testing.expect_value(t, len(rec), 1)
	if len(rec) == 1 {
		testing.expect_value(t, rec[0].session_count, 3)
		testing.expect_value(t, rec[0].why, "You said this in 3 sessions")
		testing.expect_value(t, len(rec[0].session_labels), 3)
		testing.expect(t, strings.contains(rec[0].text, "./build.sh test"), "expected recurring build.sh correction")
	}
}

// The retired synthesis_run command refuses and names what replaced it.
@(test)
synthesis_run_retired_refuses :: proc(t: ^testing.T) {
	for dry in ([]bool{false, true}) {
		r := run_command(Synthesis_Run{dry_run = dry}, Caller{kind = .UI})
		testing.expect(t, !r.ok && r.error == SYNTHESIS_RETIRED, r.error)
	}
	testing.expect(t, strings.contains(SYNTHESIS_RETIRED, "Investigate"), SYNTHESIS_RETIRED)
}
