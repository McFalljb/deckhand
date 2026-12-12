package core

// Recurring user corrections (Self-Improving Harness v3, spec §3.2.D): the zero-LLM detector that
// groups the same correction across distinct root sessions (same polarity, >= 3 shared meaningful
// tokens, Jaccard >= 0.50). atlas_case_sources.odin feeds it one digest per root session and turns
// each group into a recurring_correction Case. It came from the retired pattern synthesis pipeline,
// whose model-spawning half was deleted in PR 7 and its synthesis_run command in loop v4; the names are kept.

import "core:fmt"
import "core:strings"

SYNTH_DIGEST_MAX_PER_CAT :: 8 // corrections kept per root session: this x 2
SYNTH_MIN_SHARED_TOKENS :: 3
SYNTH_MIN_JACCARD :: 0.50

// One root session's corrections, as the detector reads them.
Synth_Session_Digest :: struct {
	session_label:    string, // opaque root session key; never a raw filesystem path
	user_corrections: [dynamic]string,
}

Synth_Recurring_Correction :: struct {
	text:           string,
	session_count:  int,
	session_labels: [dynamic]string,
	polarity:       int,
	why:            string, // "You said this in N sessions"
}

synth_recurring_correction_free :: proc(rc: ^Synth_Recurring_Correction, alloc := context.allocator) {
	if rc == nil do return
	delete(rc.text, alloc)
	for s in rc.session_labels do delete(s, alloc)
	delete(rc.session_labels)
	delete(rc.why, alloc)
}

// Dedicated raw-text negation detector so mid-sentence negations ("please don't use bun...")
// never group with positive preferences ("please use bun...").
@(private = "package")
synth_has_negation_polarity :: proc(raw: string) -> bool {
	low := strings.to_lower(strings.trim_space(raw), context.temp_allocator)
	if low == "" do return false
	if strings.has_prefix(low, "not ") || strings.has_prefix(low, "no ") || strings.has_prefix(low, "no,") {
		return true
	}
	for cue in ([]string{
		"don't",
		"dont",
		"do not",
		"never",
		"stop ",
		"avoid ",
		"shouldn't",
		"should not",
		"must not",
		"can't",
		"cannot",
		"won't",
		"no, ",
		" not ",
	}) {
		if strings.contains(low, cue) do return true
	}
	return false
}

// Inspects each sampled session's user_corrections, groups same-polarity items across distinct
// sessions using rule_token_overlap (shared >= 3 meaningful tokens AND Jaccard >= 0.50), and
// emits a grounded Synth_Recurring_Correction whenever an item recurs across >= 2 distinct sessions.
synth_detect_recurring_corrections :: proc(
	digests: []Synth_Session_Digest,
	allocator := context.temp_allocator,
) -> [dynamic]Synth_Recurring_Correction {
	out := make([dynamic]Synth_Recurring_Correction, 0, 4, allocator)
	if len(digests) < 2 do return out

	Item :: struct {
		sess_idx:   int,
		sess_label: string,
		text:       string,
		pol:        int,
		is_neg:     bool,
		tokens:     []string,
	}
	items := make([dynamic]Item, 0, 16, context.temp_allocator)
	for d, di in digests {
		for raw_corr in d.user_corrections {
			clean := strings.trim_space(raw_corr)
			if clean == "" do continue
			pol, toks := review_extract_polarity_and_tokens(clean, context.temp_allocator)
			if len(toks) < SYNTH_MIN_SHARED_TOKENS do continue
			is_neg := (pol < 0) || synth_has_negation_polarity(clean)
			eff_pol := is_neg ? -1 : pol
			append(&items, Item{
				sess_idx   = di,
				sess_label = d.session_label,
				text       = clean,
				pol        = eff_pol,
				is_neg     = is_neg,
				tokens     = toks,
			})
		}
	}
	if len(items) < 2 do return out

	Group :: struct {
		pol:          int,
		is_neg:       bool,
		rep_text:     string,
		rep_tokens:   []string,
		sess_indices: [dynamic]int,
		sess_labels:  [dynamic]string,
	}
	groups := make([dynamic]Group, 0, len(items), context.temp_allocator)

	for it in items {
		matched_idx := -1
		for &g, gi in groups {
			if g.is_neg != it.is_neg do continue
			shared, jacc := rule_token_overlap(it.tokens, g.rep_tokens)
			if shared >= SYNTH_MIN_SHARED_TOKENS && jacc >= SYNTH_MIN_JACCARD {
				matched_idx = gi
				break
			}
		}
		if matched_idx >= 0 {
			g := &groups[matched_idx]
			has_sess := false
			for si in g.sess_indices {
				if si == it.sess_idx {
					has_sess = true
					break
				}
			}
			if !has_sess {
				append(&g.sess_indices, it.sess_idx)
				append(&g.sess_labels, it.sess_label)
			}
		} else {
			si := make([dynamic]int, 0, 4, context.temp_allocator)
			sl := make([dynamic]string, 0, 4, context.temp_allocator)
			append(&si, it.sess_idx)
			append(&sl, it.sess_label)
			append(&groups, Group{
				pol          = it.pol,
				is_neg       = it.is_neg,
				rep_text     = it.text,
				rep_tokens   = it.tokens,
				sess_indices = si,
				sess_labels  = sl,
			})
		}
	}

	for g in groups {
		if len(g.sess_indices) < 2 do continue
		labels := make([dynamic]string, 0, len(g.sess_labels), allocator)
		for lbl in g.sess_labels {
			append(&labels, strings.clone(lbl, allocator))
		}
		n := len(labels)
		append(&out, Synth_Recurring_Correction{
			text           = strings.clone(g.rep_text, allocator),
			session_count  = n,
			session_labels = labels,
			polarity       = g.pol,
			why            = fmt.aprintf("You said this in %d sessions", n, allocator = allocator),
		})
	}
	return out
}
