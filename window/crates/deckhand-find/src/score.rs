//! How well a file's path answers what was typed to go to it.
//!
//! The scoring is adapted from Visual Studio Code's `src/vs/base/common/fuzzyScorer.ts`:
//! Copyright (c) Microsoft Corporation, MIT License (THIRD_PARTY_NOTICES.md).

use std::{cmp::Ordering, ops::Range};

/// A match of the name is better than any of the whole path, and one at the name's start better still.
const IN_NAME: i32 = 1 << 16;
const AT_START_OF_NAME: i32 = 1 << 17;
const WHOLE: i32 = 1 << 18;

/// What was typed, made ready to be looked for in many paths.
pub struct Wanted {
    /// Its words: each has to be there.
    words: Vec<Word>,
}

struct Word {
    chars: Vec<char>,
    lower: Vec<char>,
    /// It names a folder too, so it is looked for in the whole path only.
    is_path: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Scored {
    pub score: i32,
    /// What matched, in bytes of the path, in order.
    pub spans: Vec<Range<usize>>,
}

/// What scoring writes its table in: kept from one path to the next.
#[derive(Default)]
pub struct Scratch {
    target: Vec<char>,
    lower: Vec<char>,
    scores: Vec<i32>,
    runs: Vec<i32>,
}

fn small(c: char) -> char {
    if c.is_ascii() { c.to_ascii_lowercase() } else { c.to_lowercase().next().unwrap_or(c) }
}

impl Wanted {
    pub fn new(typed: &str) -> Self {
        let word = |text: &str| {
            let chars: Vec<char> = text.chars().collect();
            Word { lower: chars.iter().copied().map(small).collect(), is_path: chars.contains(&'/'), chars }
        };
        Self { words: typed.split_whitespace().map(|text| word(text.trim_start_matches("./"))).filter(|word| !word.chars.is_empty()).collect() }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// `None`: some word is not in it.
    pub fn score(&self, path: &str, scratch: &mut Scratch) -> Option<Scored> {
        let name_at = path.rfind('/').map_or(0, |at| at + 1);
        let (mut score, mut places) = (0, Vec::new());
        for word in &self.words {
            // (most paths end here)
            let mut rest = path.chars();
            if !word.lower.iter().all(|wanted| rest.any(|c| small(c) == *wanted)) {
                return None;
            }
            let in_name = if word.is_path { None } else { word.find(&path[name_at..], scratch) };
            let (own, chars, from) = match in_name {
                Some((own, chars)) => {
                    let (own_len, name_len) = (word.chars.len(), scratch.target.len());
                    let starts = scratch.lower.starts_with(&word.lower);
                    (own + if starts { AT_START_OF_NAME + (own_len * 100 / name_len) as i32 } else { IN_NAME }, chars, name_at)
                }
                None => {
                    let (own, chars) = word.find(path, scratch)?;
                    (if scratch.lower == word.lower { WHOLE } else { own }, chars, 0)
                }
            };
            score += own;
            // characters of `target` to bytes of the path
            let mut bytes = path[from..].char_indices().map(|(at, c)| (from + at)..(from + at + c.len_utf8()));
            let mut passed = 0;
            for at in chars {
                places.extend(bytes.nth(at - passed));
                passed = at + 1;
            }
        }
        places.sort_by_key(|place| place.start);
        let mut spans: Vec<Range<usize>> = Vec::new();
        for place in places {
            match spans.last_mut() {
                Some(last) if place.start <= last.end => last.end = last.end.max(place.end),
                _ => spans.push(place),
            }
        }
        Some(Scored { score, spans })
    }
}

impl Word {
    /// The best way to read the word in `target`: its score, and which characters those are.
    fn find(&self, target: &str, scratch: &mut Scratch) -> Option<(i32, Vec<usize>)> {
        let Scratch { target: chars, lower, scores, runs } = scratch;
        chars.clear();
        chars.extend(target.chars());
        lower.clear();
        lower.extend(chars.iter().copied().map(small));
        let (rows, columns) = (self.chars.len(), chars.len());
        if rows > columns {
            return None;
        }
        scores.clear();
        scores.resize(rows * columns, 0);
        runs.clear();
        runs.resize(rows * columns, 0);
        for row in 0..rows {
            for column in 0..columns {
                let at = row * columns + column;
                let left = if column > 0 { scores[at - 1] } else { 0 };
                let (diagonal, run) = if row > 0 && column > 0 { (scores[at - columns - 1], runs[at - columns - 1]) } else { (0, 0) };
                // without a match of what is before it in the word, this one is none
                let own = if row > 0 && diagonal == 0 { 0 } else { self.score_of(row, chars, lower, column, run) };
                (scores[at], runs[at]) = if own > 0 && diagonal + own >= left { (diagonal + own, run + 1) } else { (left, 0) };
            }
        }
        let score = scores[rows * columns - 1];
        if score == 0 {
            return None;
        }
        let mut places = Vec::with_capacity(rows);
        let (mut row, mut column) = (rows, columns);
        while row > 0 && column > 0 {
            if runs[(row - 1) * columns + column - 1] > 0 {
                places.push(column - 1);
                row -= 1;
            }
            column -= 1;
        }
        places.reverse();
        (places.len() == rows).then_some((score, places))
    }

    fn score_of(&self, row: usize, chars: &[char], lower: &[char], at: usize, run: i32) -> i32 {
        if self.lower[row] != lower[at] {
            return 0;
        }
        let mut score = 1;
        // the longer it goes on without a gap the better, up to a point
        score += run.min(3) * 6 + (run - 3).max(0) * 3;
        score += i32::from(self.chars[row] == chars[at]);
        score += match at.checked_sub(1).map(|before| chars[before]) {
            None => 8,
            Some('/' | '\\') => 5,
            Some('_' | '-' | '.' | ' ' | '\'' | '"' | ':') => 4,
            Some(_) if chars[at].is_uppercase() && run == 0 => 2,
            Some(_) => 0,
        };
        score
    }
}

/// The best first; of equals the shorter name, then the shorter path.
pub fn order(a: (&str, i32), b: (&str, i32)) -> Ordering {
    let name = |path: &str| path.len() - path.rfind('/').map_or(0, |at| at + 1);
    b.1.cmp(&a.1).then_with(|| name(a.0).cmp(&name(b.0))).then_with(|| a.0.len().cmp(&b.0.len())).then_with(|| a.0.cmp(b.0))
}

/// The best `most` of the paths, best first.
pub fn best<'a>(typed: &str, paths: impl IntoIterator<Item = &'a str>, most: usize) -> Vec<(&'a str, Scored)> {
    let (wanted, mut scratch) = (Wanted::new(typed), Scratch::default());
    let mut found: Vec<_> = paths.into_iter().filter_map(|path| Some((path, wanted.score(path, &mut scratch)?))).collect();
    let by = |a: &(&str, Scored), b: &(&str, Scored)| order((a.0, a.1.score), (b.0, b.1.score));
    if found.len() > most && most > 0 {
        found.select_nth_unstable_by(most - 1, by);
        found.truncate(most);
    }
    found.sort_unstable_by(by);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATHS: [&str; 9] = [
        "window/src/main.rs",
        "window/defaults/panels/ide/main.js",
        "window/defaults/panels/overlays/main.js",
        "docs/MAINTAINERS.md",
        "src/core/domain.odin",
        "src/host_surfaces.rs",
        "src/surfaces.rs",
        "README.md",
        "tests/été.txt",
    ];

    fn first(typed: &str) -> &'static str {
        best(typed, PATHS, 50).first().map_or("", |(path, _)| path)
    }

    #[test]
    fn the_name_is_worth_more_than_its_folders() {
        for (typed, path) in [
            ("main.rs", "window/src/main.rs"),
            ("main", "window/src/main.rs"),
            ("ide/main", "window/defaults/panels/ide/main.js"),
            ("overlays main", "window/defaults/panels/overlays/main.js"),
            ("main ide", "window/defaults/panels/ide/main.js"),
            ("surf", "src/surfaces.rs"),
            ("hs", "src/host_surfaces.rs"),
            ("readme", "README.md"),
            ("src/surfaces.rs", "src/surfaces.rs"),
            ("Été", "tests/été.txt"),
            ("zz", ""),
        ] {
            assert_eq!(first(typed), path, "{typed}");
        }
        assert_eq!(best("", PATHS, 2).len(), 2, "nothing typed is every file");
        assert_eq!(best("main", PATHS, 2).len(), 2);
    }

    /// For any pair: what matched, read in order, spells the word.
    #[test]
    fn the_spans_spell_what_was_typed() {
        for typed in ["main", "ide/main", "surf", "wdm", "é", "MD", "s/s"] {
            for (path, found) in best(typed, PATHS, 50) {
                let spelled: String = found.spans.iter().flat_map(|span| path[span.clone()].chars()).map(small).collect();
                assert_eq!(spelled, typed.to_lowercase(), "in {path}");
                assert!(found.spans.windows(2).all(|two| two[0].end < two[1].start), "{:?}", found.spans);
            }
        }
    }
}
