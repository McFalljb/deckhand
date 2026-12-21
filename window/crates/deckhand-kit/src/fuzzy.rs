//! Fuzzy matching for the command palette and searchable lists.

use std::ops::Range;

/// How well a query matched, and which bytes of the text it matched.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct FuzzyMatch {
    /// Higher is better. Comparable only between matches of one query.
    pub score: i32,
    /// Ascending, non-adjacent byte ranges of the text, on character boundaries.
    pub spans: Vec<Range<usize>>,
}

const HIT: i32 = 16;
const WORD_START: i32 = 12;
const CONSECUTIVE: i32 = 14;
const TEXT_START: i32 = 8;
const GAP: i32 = 1;
/// The most a gap costs, so a long label is not hopeless.
const GAP_MAX: i32 = 10;
/// Long enough for any label; what is past it is not searched.
const TEXT_MAX: usize = 256;

/// Matches `query` in `text`, ignoring case and spaces in the query; `None` when some character is
/// missing. Of all the ways to match it takes the best scoring: runs and word starts win, so "nst"
/// finds **N**ew **S**hell **T**ab. An empty query matches everything equally.
pub fn fuzzy_match(query: &str, text: &str) -> Option<FuzzyMatch> {
    let query: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).map(fold).collect();
    if query.is_empty() {
        return Some(FuzzyMatch::default());
    }
    let text: Vec<(usize, char)> = text.char_indices().take(TEXT_MAX).collect();
    let n = text.len();
    if query.len() > n {
        return None;
    }

    // best[q][t]: the best score with query[q] matched at text[t], and where query[q - 1] was.
    const NONE: i32 = i32::MIN / 2;
    let mut best = vec![vec![(NONE, 0usize); n]; query.len()];
    for (q, wanted) in query.iter().enumerate() {
        for t in q..n {
            if fold(text[t].1) != *wanted {
                continue;
            }
            let here = HIT + if is_word_start(&text, t) { WORD_START } else { 0 };
            best[q][t] = if q == 0 {
                (here + if t == 0 { TEXT_START } else { 0 } - (t as i32 * GAP).min(GAP_MAX), 0)
            } else {
                (q - 1..t)
                    .filter(|&p| best[q - 1][p].0 > NONE)
                    .map(|p| {
                        let gap = (t - p - 1) as i32;
                        (best[q - 1][p].0 + here + if gap == 0 { CONSECUTIVE } else { -(gap * GAP).min(GAP_MAX) }, p)
                    })
                    .max_by_key(|(score, _)| *score)
                    .unwrap_or((NONE, 0))
            };
        }
    }

    let last = best.last()?;
    let (mut at, score) = last.iter().enumerate().map(|(t, b)| (t, b.0)).filter(|(_, s)| *s > NONE).max_by_key(|(t, s)| (*s, std::cmp::Reverse(*t)))?;
    let mut spans: Vec<Range<usize>> = Vec::new();
    for q in (0..query.len()).rev() {
        let (start, c) = text[at];
        let end = start + c.len_utf8();
        match spans.last_mut() {
            Some(span) if span.start == end => span.start = start,
            _ => spans.push(start..end),
        }
        at = best[q][at].1;
    }
    spans.reverse();
    Some(FuzzyMatch { score, spans })
}

fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn is_word_start(text: &[(usize, char)], t: usize) -> bool {
    let c = text[t].1;
    c.is_alphanumeric() && (t == 0 || !text[t - 1].1.is_alphanumeric() || (c.is_uppercase() && text[t - 1].1.is_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matched(query: &str, text: &str) -> Option<String> {
        fuzzy_match(query, text).map(|m| m.spans.into_iter().map(|s| format!("[{}]", &text[s])).collect())
    }

    #[test]
    fn highlights_the_best_reading() {
        assert_eq!(matched("nst", "New shell tab").unwrap(), "[N][s][t]");
        assert_eq!(matched("tab", "Rotate a tab").unwrap(), "[tab]");
        assert_eq!(matched("new tab", "New shell tab").unwrap(), "[New][tab]");
        assert_eq!(matched("é", "Café É").unwrap(), "[É]");
        assert_eq!(matched("", "anything").unwrap(), "");
        assert_eq!(matched("xyz", "New shell tab"), None);
        assert_eq!(matched("tabs", "tab"), None);
    }

    #[test]
    fn ranks_runs_and_word_starts_first() {
        let score = |text| fuzzy_match("split", text).unwrap().score;
        assert!(score("Split pane right") > score("Unsplit panes"));
        assert!(score("Unsplit panes") > score("Search project list items"));
    }

    /// For any pair: the spans, read in order, spell the query.
    #[test]
    fn spans_always_spell_the_query() {
        let texts = ["New shell tab", "aAbBaAbB", "Répéter — l'été", "ab ab ab", "⌘K palette"];
        let queries = ["a", "ab", "ba", "aab", "été", "ne", "k", "pal", "bb"];
        let mut hits = 0;
        for text in texts {
            for query in queries {
                let naive = query.chars().try_fold(text.chars(), |mut rest, c| rest.any(|t| fold(t) == fold(c)).then_some(rest)).is_some();
                let found = fuzzy_match(query, text);
                assert_eq!(found.is_some(), naive, "{query:?} in {text:?}");
                let Some(found) = found else { continue };
                hits += 1;
                let spelled: String = found.spans.iter().flat_map(|s| text[s.clone()].chars()).map(fold).collect();
                assert_eq!(spelled, query, "in {text:?}");
                assert!(found.spans.windows(2).all(|w| w[0].end < w[1].start), "{:?}", found.spans);
            }
        }
        assert!(hits > 10);
    }
}
