package core

import "base:runtime"
import "core:math"
import "core:strings"
import "core:testing"

@(private = "file")
mock_embedder_calls: int

@(private = "file")
mock_embedder_semantic :: proc(text: string, allocator: runtime.Allocator) -> (vec: []f32, ok: bool) {
	mock_embedder_calls += 1
	low := strings.to_lower(text, context.temp_allocator)
	vec = make([]f32, 3, allocator)
	if strings.contains(low, "database") || strings.contains(low, "sqlite") {
		vec[0], vec[1], vec[2] = 0.9, 0.4, 0.1
	} else {
		vec[0], vec[1], vec[2] = 0.1, 0.2, 0.97
	}
	return vec, true
}

@(private = "file")
mock_embedder_failing :: proc(text: string, allocator: runtime.Allocator) -> (vec: []f32, ok: bool) {
	mock_embedder_calls += 1
	return nil, false
}

@(test)
semantic_dedup_morphological_polarity_short_unrelated_and_embedder_seam :: proc(t: ^testing.T) {
	// Ensure clean default state before and after test.
	prev := semantic_dedup_set_embedder(nil)
	defer {
		_ = semantic_dedup_set_embedder(prev)
	}

	// (a) Morphological / paraphrase near-duplicates score high (>= 0.72) and match as duplicates.
	a1 := "Always run the test suite before pushing"
	b1 := "Always running tests before pushing to git"
	s1 := semantic_dedup_score(a1, b1)
	testing.expectf(t, s1 >= SEMANTIC_DEDUP_DEFAULT_THRESHOLD, "morphological paraphrase should score >= 0.72, got %.4f", s1)
	testing.expect(t, semantic_dedup_is_duplicate(a1, b1), "morphological paraphrase must be detected as duplicate")

	a2 := "Run ./build.sh test before committing"
	b2 := "Running build.sh tests before commit"
	s2 := semantic_dedup_score(a2, b2)
	testing.expectf(t, s2 >= SEMANTIC_DEDUP_DEFAULT_THRESHOLD, "./build.sh vs build.sh variant should score >= 0.72, got %.4f", s2)
	testing.expect(t, semantic_dedup_is_duplicate(a2, b2), "./build.sh morphological variant must match")

	// (b) Opposite-polarity rules MUST return 0.0 / false (never collapsed as duplicates!).
	testing.expect_value(t, semantic_dedup_score("Always run tests", "Never run tests"), 0.0)
	testing.expect(t, !semantic_dedup_is_duplicate("Always run tests", "Never run tests"), "Always vs Never must never collide")

	testing.expect_value(t, semantic_dedup_score("Run unit tests before pushing", "Do not run unit tests before pushing"), 0.0)
	testing.expect(t, !semantic_dedup_is_duplicate("Run unit tests before pushing", "Do not run unit tests before pushing"), "affirmative vs do not must never collide")

	testing.expect_value(t, semantic_dedup_score("Prefer raw SQL queries in handlers", "Avoid raw SQL queries in handlers"), 0.0)
	testing.expect(t, !semantic_dedup_is_duplicate("Prefer raw SQL queries in handlers", "Avoid raw SQL queries in handlers"), "prefer vs avoid must never collide")

	// UTF-8 curly apostrophe (U+2019) contractions must trigger the polarity guard.
	testing.expect_value(t, semantic_dedup_score("Don\xe2\x80\x99t force push to the main branch", "Force push to the main branch"), 0.0)
	testing.expect(t, !semantic_dedup_is_duplicate("Don\xe2\x80\x99t force push to the main branch", "Force push to the main branch"), "curly-apostrophe Don't must never match affirmative")
	testing.expect_value(t, semantic_dedup_score("You can\xe2\x80\x99t skip unit tests before pushing", "You can skip unit tests before pushing"), 0.0)
	testing.expect(t, !semantic_dedup_is_duplicate("You can\xe2\x80\x99t skip unit tests before pushing", "You can skip unit tests before pushing"), "curly-apostrophe can't must never match affirmative")

	// Swapped directional comparisons must return 0.0 / false.
	testing.expect_value(t, semantic_dedup_score("Use tabs, not spaces", "Use spaces, not tabs"), 0.0)
	testing.expect(t, !semantic_dedup_is_duplicate("Use tabs, not spaces", "Use spaces, not tabs"), "swapped ', not ' comparison must never match")
	testing.expect_value(t, semantic_dedup_score("Prefer rebase over merge", "Prefer merge over rebase"), 0.0)
	testing.expect(t, !semantic_dedup_is_duplicate("Prefer rebase over merge", "Prefer merge over rebase"), "swapped 'over' comparison must never match")
	testing.expect_value(t, semantic_dedup_score("Prefer rebase instead of merge", "Prefer merge instead of rebase"), 0.0)
	testing.expect(t, !semantic_dedup_is_duplicate("Prefer rebase instead of merge", "Prefer merge instead of rebase"), "swapped 'instead of' comparison must never match")
	testing.expect_value(t, semantic_dedup_score("Prefer rebase rather than merge", "Prefer merge rather than rebase"), 0.0)
	testing.expect(t, !semantic_dedup_is_duplicate("Prefer rebase rather than merge", "Prefer merge rather than rebase"), "swapped 'rather than' comparison must never match")

	// Same-direction comparison sharing a verb on both sides must NOT self-conflict.
	testing.expect(t, semantic_dedup_score("Prefer running tests over running linters", "Prefer running tests over running linters") >= 0.99, "identical directional rule must not self-conflict")
	testing.expect(t, semantic_dedup_is_duplicate("Prefer running tests over running linters", "Prefer running tests over running linters"), "identical directional rule must match itself")

	// Invalid thresholds (<= 0, > 1.0, NaN) must return false.
	testing.expect(t, !semantic_dedup_is_duplicate(a1, b1, 0.0), "threshold == 0.0 must return false")
	testing.expect(t, !semantic_dedup_is_duplicate(a1, b1, -0.5), "negative threshold must return false")
	testing.expect(t, !semantic_dedup_is_duplicate(a1, b1, 1.1), "threshold > 1.0 must return false")
	testing.expect(t, !semantic_dedup_is_duplicate(a1, b1, math.nan_f64()), "NaN threshold must return false")

	// Two matching negative directives CAN still deduplicate against each other.
	neg_a := "Never force push commits to main branch"
	neg_b := "Never force pushing commit to main branch"
	testing.expect(t, semantic_dedup_is_duplicate(neg_a, neg_b), "same-polarity negative near-duplicates should match")

	// Compound hyphenated words like "no-op" must NOT falsely trigger negation polarity conflict.
	noop_a := "Keep refresh handler as no-op when cache warm"
	noop_b := "Keeping refresh handlers as no-op when cache warm"
	testing.expect(t, semantic_dedup_score(noop_a, noop_b) >= SEMANTIC_DEDUP_DEFAULT_THRESHOLD, "no-op compound should not falsely trigger negation")

	// (c) Unrelated rules and distinct-action rules score low and return false.
	u_score := semantic_dedup_score(
		"Always run the test suite before pushing",
		"Use sqlite WAL mode for concurrent database readers",
	)
	testing.expectf(t, u_score < 0.30, "unrelated rules should score < 0.30, got %.4f", u_score)
	testing.expect(t, !semantic_dedup_is_duplicate(
		"Always run the test suite before pushing",
		"Use sqlite WAL mode for concurrent database readers",
	))

	diff_action := semantic_dedup_score(
		"Always run the test suite before pushing",
		"Always check git status before merging",
	)
	testing.expectf(t, diff_action < SEMANTIC_DEDUP_DEFAULT_THRESHOLD, "distinct actions should score < 0.72, got %.4f", diff_action)
	testing.expect(t, !semantic_dedup_is_duplicate(
		"Always run the test suite before pushing",
		"Always check git status before merging",
	))

	// (d) Short < 3 meaningful token directives (e.g. "@AGENTS.md") MUST return false!
	testing.expect(t, !semantic_dedup_is_duplicate("@AGENTS.md", "@AGENTS.md"), "@AGENTS.md has < 3 tokens and must return false")
	testing.expect(t, !semantic_dedup_is_duplicate("run tests", "run tests"), "2-token directive must return false")
	testing.expect(t, !semantic_dedup_is_duplicate("", ""), "empty strings must return false")

	// (e) Custom mock Semantic_Embedder_Proc seam works cleanly, respects polarity/token guards,
	//     falls back cleanly on error, and resets properly.
	mock_embedder_calls = 0
	old_emb := semantic_dedup_set_embedder(mock_embedder_semantic)
	testing.expect(t, old_emb == nil, "initial embedder must be nil")
	testing.expect(t, semantic_dedup_get_embedder() != nil, "embedder must be registered")

	// Lexically disjoint strings that the mock embedder maps to identical vectors -> duplicate!
	testing.expect(t, semantic_dedup_is_duplicate(
		"Configure sqlite journal mode for readers",
		"Tune database storage engine for concurrency",
	), "mock embedder cosine should match semantically linked database statements")
	testing.expect_value(t, mock_embedder_calls, 2)

	// Polarity guard MUST still reject even when mock embedder would return identical vectors!
	calls_before_pol := mock_embedder_calls
	testing.expect(t, !semantic_dedup_is_duplicate(
		"Always enable sqlite WAL journal mode",
		"Never enable sqlite WAL journal mode",
	), "polarity guard must override embedder similarity")
	testing.expect_value(t, mock_embedder_calls, calls_before_pol)

	// Short < 3 token guard MUST still reject before invoking embedder!
	testing.expect(t, !semantic_dedup_is_duplicate("@AGENTS.md", "@AGENTS.md"))
	testing.expect_value(t, mock_embedder_calls, calls_before_pol)

	// Failing embedder (ok == false) falls back cleanly to pure-Odin hybrid scorer.
	_ = semantic_dedup_set_embedder(mock_embedder_failing)
	testing.expect(t, semantic_dedup_is_duplicate(a1, b1), "fallback to pure-Odin scorer when embedder returns ok=false")

	// Resetting embedder back to nil restores pure-Odin behavior cleanly.
	_ = semantic_dedup_set_embedder(nil)
	testing.expect(t, semantic_dedup_get_embedder() == nil, "embedder must reset to nil")
	testing.expect(t, !semantic_dedup_is_duplicate(
		"Configure sqlite journal mode for readers",
		"Tune database storage engine for concurrency",
	), "after reset to nil, lexically disjoint strings should no longer match")
}
