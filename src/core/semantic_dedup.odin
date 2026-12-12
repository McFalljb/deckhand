package core

// Atlas Phase 3.2: Pluggable Semantic Near-Duplicate Detection Seam.
//
// Pure-Odin, zero-dependency semantic near-duplicate scorer designed to complement
// raw token Jaccard for instruction rules, lessons, and memory deduplication:
//   - Combines boundary-padded character 3-gram cosine similarity (catching morphological
//     variants like "running tests" / "run test suite", "./build.sh" / "build.sh", plurals,
//     and minor typos) with light-stemmed word-token Jaccard.
//   - Enforces a strict directional polarity/negation guard: if one side negates/forbids
//     while the other affirms, similarity is ALWAYS 0.0 and is_duplicate is ALWAYS false
//     (even when an external embedder callback is registered).
//   - Exposes an explicit optional `Semantic_Embedder_Proc` callback seam for future
//     local embedding providers (e.g., sqlite-vec) while falling back cleanly to the
//     pure-Odin hybrid scorer when unset or unavailable.
//   - Strictly O(len(a) + len(b)) with zero persistent heap allocations.

import "base:runtime"
import "core:math"
import "core:strings"
import "core:sync"

SEMANTIC_DEDUP_DEFAULT_THRESHOLD :: 0.72
SEMANTIC_DEDUP_MIN_TOKENS :: 3
SEMANTIC_DEDUP_TRIGRAM_WEIGHT :: 0.65
SEMANTIC_DEDUP_TOKEN_WEIGHT :: 0.35

// Optional callback seam for future local embedding providers (e.g., sqlite-vec).
// Implementations should allocate the returned slice using `allocator` (typically
// `context.temp_allocator`) and return `ok = false` to fall back cleanly to the
// built-in pure-Odin char-3gram + token hybrid scorer.
Semantic_Embedder_Proc :: #type proc(text: string, allocator: runtime.Allocator) -> (vec: []f32, ok: bool)

@(private = "file")
semantic_embedder_mu: sync.Mutex

@(private = "file")
semantic_embedder_fn: Semantic_Embedder_Proc

// Registers (or clears when fn == nil) the optional embedding callback.
// Returns the previous callback so callers/tests can cleanly restore it.
semantic_dedup_set_embedder :: proc(fn: Semantic_Embedder_Proc) -> Semantic_Embedder_Proc {
	sync.lock(&semantic_embedder_mu)
	defer sync.unlock(&semantic_embedder_mu)
	prev := semantic_embedder_fn
	semantic_embedder_fn = fn
	return prev
}

// Returns the currently registered embedding callback (or nil).
semantic_dedup_get_embedder :: proc() -> Semantic_Embedder_Proc {
	sync.lock(&semantic_embedder_mu)
	defer sync.unlock(&semantic_embedder_mu)
	return semantic_embedder_fn
}

// Computes cosine similarity between two equal-length non-empty finite float32 vectors.
semantic_dedup_cosine_f32 :: proc(a, b: []f32) -> (score: f64, ok: bool) {
	if len(a) == 0 || len(a) != len(b) do return 0.0, false
	dot: f64 = 0.0
	na: f64 = 0.0
	nb: f64 = 0.0
	for i in 0 ..< len(a) {
		va := f64(a[i])
		vb := f64(b[i])
		if math.is_nan(va) || math.is_inf(va, 0) || math.is_nan(vb) || math.is_inf(vb, 0) {
			return 0.0, false
		}
		dot += va * vb
		na += va * va
		nb += vb * vb
	}
	if na <= 0.0 || nb <= 0.0 do return 0.0, false
	cos := dot / (math.sqrt(na) * math.sqrt(nb))
	if math.is_nan(cos) || math.is_inf(cos, 0) do return 0.0, false
	if cos > 1.0 do cos = 1.0
	if cos < -1.0 do cos = -1.0
	return cos, true
}

@(private = "file")
semantic_dedup_is_stop_word :: proc(w: string) -> bool {
	switch w {
	case "a", "an", "the", "to", "in", "on", "of", "for", "with", "and", "or",
		"by", "at", "be", "is", "are", "it", "this", "that", "as", "from",
		"into", "when", "if", "all", "any":
		return true
	}
	return false
}

@(private = "file")
semantic_dedup_is_negation_word :: proc(w: string) -> bool {
	switch w {
	case "never", "not", "no",
		"dont", "don't", "doesnt", "doesn't", "didnt", "didn't",
		"cant", "can't", "cannot",
		"wont", "won't",
		"mustnt", "mustn't", "shouldnt", "shouldn't",
		"couldnt", "couldn't", "wouldnt", "wouldn't",
		"avoid", "avoids",
		"forbid", "forbids", "forbidden",
		"prohibit", "prohibits", "prohibited",
		"disallow", "disallows", "disallowed":
		return true
	}
	return false
}

// Maps UTF-8 right single quotation mark / curly apostrophe (U+2019) to ASCII '\''
// so contractions like "Don’t", "can’t", "won’t", "shouldn’t", "mustn’t" normalize
// identically before polarity checks and tokenization. Zero allocation on ASCII inputs.
@(private = "file")
semantic_dedup_normalize_apostrophes :: proc(s: string, allocator := context.temp_allocator) -> string {
	if !strings.contains(s, "\xe2\x80\x99") do return s
	res, _ := strings.replace_all(s, "\xe2\x80\x99", "'", allocator)
	return res
}

// O(len(s)) directional negation detector. Keeps apostrophes and internal hyphens
// inside words so contractions ("don't") match while compounds ("no-op", "non-empty")
// do not trigger false negation.
@(private = "file")
semantic_dedup_is_negated :: proc(s: string) -> bool {
	if len(s) == 0 do return false
	norm := semantic_dedup_normalize_apostrophes(s, context.temp_allocator)
	b := strings.builder_make(0, 32, context.temp_allocator)
	check_word :: proc(b: ^strings.Builder) -> bool {
		if strings.builder_len(b^) == 0 do return false
		w := strings.trim(strings.to_string(b^), "'-")
		strings.builder_reset(b)
		return w != "" && semantic_dedup_is_negation_word(w)
	}
	for i in 0 ..< len(norm) {
		c := norm[i]
		if c >= 'A' && c <= 'Z' do c += 32
		if (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '\'' || c == '-' {
			strings.write_byte(&b, c)
		} else {
			if check_word(&b) do return true
		}
	}
	return check_word(&b)
}

@(private = "file")
semantic_dedup_normalize_for_compare :: proc(s: string, allocator := context.temp_allocator) -> string {
	norm := semantic_dedup_normalize_apostrophes(s, context.temp_allocator)
	b := strings.builder_make(0, len(norm), allocator)
	prev_space := true
	for i in 0 ..< len(norm) {
		c := norm[i]
		if c >= 'A' && c <= 'Z' do c += 32
		if c == ' ' || c == '\t' || c == '\r' || c == '\n' {
			if !prev_space {
				strings.write_byte(&b, ' ')
				prev_space = true
			}
		} else if c != '`' && c != '*' {
			strings.write_byte(&b, c)
			prev_space = false
		}
	}
	return strings.trim_right(strings.trim_space(strings.to_string(b)), " .;:!")
}

// Extracts distinctive (preferred_only, discouraged_only) stemmed token sets when a rule
// contains a directional comparative separator (" instead of ", " rather than ", " over ",
// ", not ", " not ") splitting it into two non-empty sides.
@(private = "file")
semantic_dedup_extract_directional :: proc(
	s: string,
) -> (pref_only: map[string]bool, disc_only: map[string]bool, ok: bool) {
	norm := semantic_dedup_normalize_for_compare(s, context.temp_allocator)
	if len(norm) == 0 do return nil, nil, false

	seps := [5]string{" instead of ", " rather than ", " over ", ", not ", " not "}
	left := ""
	right := ""
	matched := false
	for sep in seps {
		if idx := strings.index(norm, sep); idx > 0 && idx + len(sep) < len(norm) {
			left = strings.trim_space(norm[:idx])
			right = strings.trim_space(norm[idx + len(sep):])
			if left != "" && right != "" {
				matched = true
				break
			}
		}
	}
	if !matched do return nil, nil, false

	ltoks := semantic_dedup_tokenize(left, context.temp_allocator)
	rtoks := semantic_dedup_tokenize(right, context.temp_allocator)
	if len(ltoks) == 0 || len(rtoks) == 0 do return nil, nil, false

	lset := make(map[string]bool, len(ltoks), context.temp_allocator)
	rset := make(map[string]bool, len(rtoks), context.temp_allocator)
	for w in ltoks do lset[semantic_dedup_light_stem(w)] = true
	for w in rtoks do rset[semantic_dedup_light_stem(w)] = true

	// Retain only tokens distinctive to each side so shared verbs/nouns appearing on both
	// sides of the same rule never cause a rule to conflict with itself.
	pref_only = make(map[string]bool, len(lset), context.temp_allocator)
	disc_only = make(map[string]bool, len(rset), context.temp_allocator)
	for w in lset {
		if !rset[w] do pref_only[w] = true
	}
	for w in rset {
		if !lset[w] do disc_only[w] = true
	}
	if len(pref_only) == 0 || len(disc_only) == 0 do return nil, nil, false
	return pref_only, disc_only, true
}

@(private = "file")
semantic_dedup_sets_overlap :: proc(a, b: map[string]bool) -> bool {
	if len(a) == 0 || len(b) == 0 do return false
	if len(a) <= len(b) {
		for k in a {
			if b[k] do return true
		}
	} else {
		for k in b {
			if a[k] do return true
		}
	}
	return false
}

// Returns true when both rules express directional comparisons whose preferred and
// discouraged sides are swapped (e.g., "Use tabs, not spaces" vs "Use spaces, not tabs",
// or "Prefer rebase over merge" vs "Prefer merge over rebase").
@(private = "file")
semantic_dedup_directional_conflict :: proc(a, b: string) -> bool {
	ap, ad, aok := semantic_dedup_extract_directional(a)
	if !aok do return false
	bp, bd, bok := semantic_dedup_extract_directional(b)
	if !bok do return false
	return semantic_dedup_sets_overlap(ap, bd) && semantic_dedup_sets_overlap(ad, bp)
}

@(private = "file")
semantic_dedup_polarity_conflict :: proc(a, b: string) -> bool {
	if semantic_dedup_is_negated(a) != semantic_dedup_is_negated(b) do return true
	return semantic_dedup_directional_conflict(a, b)
}

// O(len(s)) alphanumeric lowercased deduplicated meaningful tokens (len >= 2, stop words dropped).
@(private = "file")
semantic_dedup_tokenize :: proc(s: string, allocator := context.temp_allocator) -> []string {
	norm := semantic_dedup_normalize_apostrophes(s, context.temp_allocator)
	out := make([dynamic]string, 0, 16, allocator)
	seen := make(map[string]bool, 16, context.temp_allocator)
	b := strings.builder_make(0, 32, context.temp_allocator)
	flush :: proc(b: ^strings.Builder, out: ^[dynamic]string, seen: ^map[string]bool, allocator: runtime.Allocator) {
		if strings.builder_len(b^) == 0 do return
		tok := strings.to_string(b^)
		if len(tok) >= 2 && !semantic_dedup_is_stop_word(tok) && !seen^[tok] {
			cloned := strings.clone(tok, allocator)
			seen^[cloned] = true
			append(out, cloned)
		}
		strings.builder_reset(b)
	}
	for i in 0 ..< len(norm) {
		c := norm[i]
		if c >= 'A' && c <= 'Z' do c += 32
		if (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') {
			strings.write_byte(&b, c)
		} else {
			flush(&b, &out, &seen, allocator)
		}
	}
	flush(&b, &out, &seen, allocator)
	return out[:]
}

// Lightweight deterministic English suffix normalizer for word-token Jaccard.
@(private = "file")
semantic_dedup_light_stem :: proc(w: string) -> string {
	n := len(w)
	if n > 5 && strings.has_suffix(w, "ing") {
		s := w[:n - 3]
		if len(s) >= 3 && s[len(s) - 1] == s[len(s) - 2] {
			last := s[len(s) - 1]
			if last != 's' && last != 'l' && last != 'z' {
				s = s[:len(s) - 1]
			}
		}
		return s
	}
	if n > 4 && strings.has_suffix(w, "ed") {
		s := w[:n - 2]
		if len(s) >= 3 && s[len(s) - 1] == s[len(s) - 2] {
			last := s[len(s) - 1]
			if last != 's' && last != 'l' && last != 'z' {
				s = s[:len(s) - 1]
			}
		}
		return s
	}
	if n > 4 && (strings.has_suffix(w, "ches") || strings.has_suffix(w, "shes") || strings.has_suffix(w, "xes") || strings.has_suffix(w, "ses")) {
		return w[:n - 2]
	}
	if n > 3 && w[n - 1] == 's' && w[n - 2] != 's' {
		return w[:n - 1]
	}
	return w
}

@(private = "file")
semantic_dedup_pack_trigram :: proc(c0, c1, c2: u8) -> u32 {
	return (u32(c0) << 16) | (u32(c1) << 8) | u32(c2)
}

@(private = "file")
semantic_dedup_add_word_trigrams :: proc(counts: ^map[u32]int, w: string) {
	n := len(w)
	if n == 0 do return
	// Virtual boundary-padded word: '^' + w + '$'
	// Total padded length is n + 2 (>= 3 whenever n >= 1).
	get_byte :: proc(w: string, idx: int) -> u8 {
		if idx == 0 do return '^'
		if idx == len(w) + 1 do return '$'
		return w[idx - 1]
	}
	for i in 0 ..< n {
		k := semantic_dedup_pack_trigram(get_byte(w, i), get_byte(w, i + 1), get_byte(w, i + 2))
		counts^[k] = counts^[k] + 1
	}
}

@(private = "file")
semantic_dedup_trigram_cosine :: proc(toks_a, toks_b: []string) -> f64 {
	if len(toks_a) == 0 || len(toks_b) == 0 do return 0.0
	ca := make(map[u32]int, len(toks_a) * 4, context.temp_allocator)
	cb := make(map[u32]int, len(toks_b) * 4, context.temp_allocator)
	for w in toks_a do semantic_dedup_add_word_trigrams(&ca, w)
	for w in toks_b do semantic_dedup_add_word_trigrams(&cb, w)

	dot: f64 = 0.0
	na: f64 = 0.0
	nb: f64 = 0.0
	for k, va in ca {
		fa := f64(va)
		na += fa * fa
		if vb, has := cb[k]; has {
			dot += fa * f64(vb)
		}
	}
	for _, vb in cb {
		fb := f64(vb)
		nb += fb * fb
	}
	if na <= 0.0 || nb <= 0.0 do return 0.0
	cos := dot / (math.sqrt(na) * math.sqrt(nb))
	if cos < 0.0 do return 0.0
	if cos > 1.0 do return 1.0
	return cos
}

@(private = "file")
semantic_dedup_stemmed_jaccard :: proc(toks_a, toks_b: []string) -> f64 {
	if len(toks_a) == 0 || len(toks_b) == 0 do return 0.0
	sa := make(map[string]bool, len(toks_a), context.temp_allocator)
	sb := make(map[string]bool, len(toks_b), context.temp_allocator)
	for w in toks_a do sa[semantic_dedup_light_stem(w)] = true
	for w in toks_b do sb[semantic_dedup_light_stem(w)] = true
	return set_jaccard(sa, sb)
}

@(private = "file")
semantic_dedup_hybrid_tokens :: proc(toks_a, toks_b: []string) -> f64 {
	if len(toks_a) == 0 || len(toks_b) == 0 do return 0.0
	tri := semantic_dedup_trigram_cosine(toks_a, toks_b)
	jac := semantic_dedup_stemmed_jaccard(toks_a, toks_b)
	score := SEMANTIC_DEDUP_TRIGRAM_WEIGHT * tri + SEMANTIC_DEDUP_TOKEN_WEIGHT * jac
	if score < 0.0 do return 0.0
	if score > 1.0 do return 1.0
	return score
}

// Computes pure-Odin semantic near-duplicate similarity in [0.0, 1.0] combining
// boundary-padded character 3-gram cosine similarity and light-stemmed word-token Jaccard.
// Enforces a strict directional polarity/negation guard: returns 0.0 whenever one side
// negates while the other affirms. Strictly O(len(a) + len(b)).
semantic_dedup_score :: proc(a, b: string) -> f64 {
	if strings.trim_space(a) == "" || strings.trim_space(b) == "" do return 0.0
	if semantic_dedup_polarity_conflict(a, b) do return 0.0
	toks_a := semantic_dedup_tokenize(a, context.temp_allocator)
	toks_b := semantic_dedup_tokenize(b, context.temp_allocator)
	return semantic_dedup_hybrid_tokens(toks_a, toks_b)
}

// Returns true when `cand` and `existing` are semantic near-duplicates at or above `threshold`.
// Refuses short inputs with < 3 meaningful tokens on either side (e.g., "@AGENTS.md"),
// enforces the directional polarity/negation guard unconditionally, and uses the registered
// optional `Semantic_Embedder_Proc` cosine similarity when configured (falling back cleanly
// to the built-in char-3gram + token hybrid when nil or on embedder failure).
semantic_dedup_is_duplicate :: proc(
	cand, existing: string,
	threshold: f64 = SEMANTIC_DEDUP_DEFAULT_THRESHOLD,
) -> bool {
	if math.is_nan(threshold) || threshold <= 0.0 || threshold > 1.0 do return false
	if strings.trim_space(cand) == "" || strings.trim_space(existing) == "" do return false
	if semantic_dedup_polarity_conflict(cand, existing) do return false

	toks_a := semantic_dedup_tokenize(cand, context.temp_allocator)
	toks_b := semantic_dedup_tokenize(existing, context.temp_allocator)
	if len(toks_a) < SEMANTIC_DEDUP_MIN_TOKENS || len(toks_b) < SEMANTIC_DEDUP_MIN_TOKENS {
		return false
	}

	if emb := semantic_dedup_get_embedder(); emb != nil {
		va, oka := emb(cand, context.temp_allocator)
		vb, okb := emb(existing, context.temp_allocator)
		if oka && okb {
			if cos, cok := semantic_dedup_cosine_f32(va, vb); cok {
				if cos < 0.0 do cos = 0.0
				return cos >= threshold
			}
		}
	}

	score := semantic_dedup_hybrid_tokens(toks_a, toks_b)
	return score >= threshold
}

// Jaccard similarity of two token sets (shared / union); 0 when either is empty.
@(private = "package")
set_jaccard :: proc(a, b: map[string]bool) -> f64 {
	if len(a) == 0 || len(b) == 0 do return 0.0
	small, big := a, b
	if len(b) < len(a) {
		small, big = b, a
	}
	shared := 0
	for tok in small {
		if big[tok] do shared += 1
	}
	union_n := len(a) + len(b) - shared
	if union_n <= 0 do return 0.0
	return f64(shared) / f64(union_n)
}
