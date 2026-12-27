//! One line of a text that others write, too. Every other byte of it stays as it is.
//!
//! A line is what stands between two line ends, and is known by its hash. So it is found wherever it stands by now, and one that
//! stands there twice is nobody's: whoever wants to change it is refused.

use deckhand_protocol::text::Sha256;
use serde::{Deserialize, Serialize};

use super::image::hash;

/// Where a line stood that is gone, so that it can come back there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Stood {
    /// So many were above it.
    line: u32,
    /// The hash of the one above. Without one it was the first.
    under: Option<Sha256>,
    /// It was the last one, and no line end came after it.
    last: bool,
}
#[derive(Debug, PartialEq)]
pub(super) struct Edited {
    pub text: Vec<u8>,
    /// The line that was there, and where.
    pub old: Option<(Vec<u8>, Stood)>,
}

/// `was` becomes `to`. Without `was`, `to` is new: it comes where it `stood`, or at the end. `None`: the text isn't like that.
pub(super) fn edit(text: &[u8], was: Option<Sha256>, to: Option<&[u8]>, stood: Option<Stood>) -> Option<Edited> {
    let mut lines: Vec<_> = text.split(|byte| *byte == b'\n').collect();
    let hashes: Vec<_> = lines.iter().map(|line| hash(line)).collect();
    let with = |of: Sha256| hashes.iter().enumerate().filter(move |(_, its)| **its == of).map(|(at, _)| at);
    // (the same line a second time would be nobody's)
    if to.is_some_and(|to| was != Some(hash(to)) && with(hash(to)).next().is_some()) {
        return None;
    }
    let Some(was) = was else {
        let is_last = stood.is_some_and(|stood| stood.last);
        if is_last && text.is_empty() && stood?.under.is_none() {
            lines.clear();
        }
        // (nothing stands after the last line end, but for a line that did before)
        let end = lines.len() - usize::from(lines.last().is_some_and(|last| last.is_empty()));
        let under = |Stood { line, under, .. }: Stood| under.map_or(Some(0), |above| with(above).map(|at| at + 1).min_by_key(|at| at.abs_diff(line as usize)));
        let at = stood.and_then(under).map_or(end, |at| if is_last { at } else { at.min(end) });
        lines.insert(at.min(lines.len()), to?);
        return Some(Edited { text: lines.join(&b'\n'), old: None });
    };
    let mut its = with(was);
    let (at, None) = (its.next()?, its.next()) else { return None };
    let stood = Stood { line: at as u32, under: at.checked_sub(1).map(|above| hashes[above]), last: at + 1 == lines.len() };
    let old = lines[at].to_vec();
    match to {
        Some(to) => lines[at] = to,
        None => drop(lines.remove(at)),
    }
    Some(Edited { text: lines.join(&b'\n'), old: Some((old, stood)) })
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn text(lines: &[&str]) -> Vec<u8> {
        lines.concat().into()
    }

    /// Whatever the text: a line that comes, goes or changes leaves every other byte, and the way back is the same text again.
    #[test]
    fn every_other_byte_stays() {
        let pieces = prop::collection::vec(prop::sample::select(vec!["a", "b", "x", "\n", "\n", "\r\n", "ä"]), 0..9);
        let line = || prop::option::of(prop::sample::select(vec!["a", "b", "x", "new"]));
        proptest!(ProptestConfig::with_cases(4000), |(pieces in pieces, was in line(), to in line())| {
            let before = text(&pieces);
            let hashed = |line: Option<&str>| line.map(|line| hash(line.as_bytes()));
            let to = to.or(if was.is_none() { Some("new") } else { None });
            let Some(there) = edit(&before, hashed(was), to.map(str::as_bytes), None) else {
                // It is refused only if the line isn't there once, or the new one already is.
                let count = |line: &str| before.split(|b| *b == b'\n').filter(|it| *it == line.as_bytes()).count();
                prop_assert!(was.is_some_and(|was| count(was) != 1) || to.is_some_and(|to| was != Some(to) && count(to) > 0));
                return Ok(());
            };
            let old = there.old.as_ref();
            prop_assert_eq!(old.map(|(line, _)| &**line), was.map(str::as_bytes));
            let back = edit(&there.text, hashed(to), was.map(str::as_bytes), old.map(|(_, stood)| *stood)).expect("nobody else was there");
            prop_assert_eq!(back.text, before);
        });
    }

    #[test]
    fn it_is_found_wherever_it_stands_by_then() {
        let hashed = |line: &str| Some(hash(line.as_bytes()));
        let gone = edit(b"a\n\nb\nc\n", hashed("c"), None, None).unwrap();
        assert_eq!(gone.text, b"a\n\nb\n");
        let stood = gone.old.unwrap().1;
        for (now, then) in [("a\n\nb\n", "a\n\nb\nc\n"), ("0\na\n\nb\n\nd\n", "0\na\n\nb\nc\n\nd\n"), ("a\nd\n", "a\nd\nc\n"), ("", "c\n"), ("a", "a\nc")] {
            assert_eq!(String::from_utf8(edit(now.as_bytes(), None, Some(b"c"), Some(stood)).unwrap().text).unwrap(), then, "{now:?}");
        }
        assert_eq!(edit(b"a\nb\na\n", hashed("a"), Some(b"c"), None), None, "nobody can say which of the two is meant");
    }
}
