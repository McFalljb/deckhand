//! What changed in a text against the file's in HEAD, line by line, and what is staged of it: the
//! editor's gutter marks (src/editor_git.odin's git_gutter_update), and the edits that put one change
//! back or into the index.
//!
//! A text is the lines between its "\n"s: one that ends with a line break has an empty last line. A
//! line's ending is no change, so a file checked out with CRLF has no marks.

use std::ops::Range;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{Rope, RopeExt as _};
use similar::{Algorithm, DiffOp, capture_diff_slices_deadline};

use crate::ops::Op;

/// The file as git has it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitBase {
    /// Its text in HEAD.
    pub head: String,
    /// Its text in the index. None: it is not in it, or in a conflict.
    pub index: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitMarkKind {
    Added,
    Modified,
    /// Lines were removed just above `lines.start` (`lines` is empty).
    Removed,
}

/// A run of changed lines (0-based) of the edited text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitMark {
    pub kind: GitMarkKind,
    pub lines: Range<usize>,
    /// The lines of HEAD it stands for.
    pub old: Range<usize>,
    /// The index has these lines as the text has them.
    pub staged: bool,
}

impl GitMark {
    /// The bytes of its lines in `text`.
    pub fn bytes(&self, text: &Rope) -> Range<usize> {
        text.line_start_offset(self.lines.start)..text.line_start_offset(self.lines.end)
    }

    /// Whether the change is at line `row`: one that removed lines is at both it was between.
    pub fn is_at(&self, row: usize) -> bool {
        self.lines.contains(&row) || self.lines.is_empty() && (row == self.lines.start || row + 1 == self.lines.start)
    }
}

/// Past this the rest is one changed block.
const DIFF_TIME: Duration = Duration::from_millis(500);

/// The lines of a text, without their endings.
pub fn lines_of(text: &str) -> Vec<&str> {
    text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect()
}

/// The lines of `a` that `b` has otherwise, and what it has there.
fn changes(a: &[&str], b: &[&str]) -> Vec<(Range<usize>, Range<usize>)> {
    let mut all: Vec<(Range<usize>, Range<usize>)> = Vec::new();
    let (mut old, mut new) = (0, 0);
    // (by the lengths alone: the empty side of an op may be given a place that is not its own)
    for op in capture_diff_slices_deadline(Algorithm::Myers, a, b, Some(Instant::now() + DIFF_TIME)) {
        let (from, to) = ((old, new), (old + op.old_range().len(), new + op.new_range().len()));
        (old, new) = to;
        match all.last_mut() {
            _ if matches!(op, DiffOp::Equal { .. }) => {}
            Some(last) if (last.0.end, last.1.end) == from => (last.0.end, last.1.end) = to,
            _ => all.push((from.0..to.0, from.1..to.1)),
        }
    }
    all
}

/// Whether two runs of lines of one text have a line, or a place between lines, in common.
fn meet(a: &Range<usize>, b: &Range<usize>) -> bool {
    if a.is_empty() || b.is_empty() { a.start <= b.end && b.start <= a.end } else { a.start < b.end && b.start < a.end }
}

/// Which of `marks` the change at `at` is a part of: those it meets, else the nearest. (Where lines are
/// alike, two diffs of nearly the same texts may put one change at different ones.)
fn marks_of(at: &Range<usize>, marks: &[Range<usize>]) -> Vec<usize> {
    let met: Vec<usize> = (0..marks.len()).filter(|ix| meet(at, &marks[*ix])).collect();
    if met.is_empty() { nearest(at, marks).into_iter().collect() } else { met }
}

fn nearest(to: &Range<usize>, all: &[Range<usize>]) -> Option<usize> {
    (0..all.len()).min_by_key(|ix| all[*ix].start.abs_diff(to.start))
}

pub fn git_marks(base: &GitBase, text: &str) -> Vec<GitMark> {
    let (head, text) = (lines_of(&base.head), lines_of(text));
    let changed = changes(&head, &text);
    let mut marks: Vec<GitMark> = changed
        .into_iter()
        .map(|(old, lines)| GitMark {
            kind: match (old.is_empty(), lines.is_empty()) {
                (true, _) => GitMarkKind::Added,
                (_, true) => GitMarkKind::Removed,
                _ => GitMarkKind::Modified,
            },
            lines,
            old,
            staged: false,
        })
        .collect();
    // most of the time the index is HEAD's own
    if let Some(index) = base.index.as_ref().filter(|index| **index != base.head && !marks.is_empty()) {
        let places: Vec<_> = marks.iter().map(|m| m.lines.clone()).collect();
        marks.iter_mut().for_each(|m| m.staged = true);
        for (_, new) in changes(&lines_of(index), &text) {
            marks_of(&new, &places).into_iter().for_each(|ix| marks[ix].staged = false);
        }
    }
    marks
}

/// The edit that puts `with` in the place of the lines `at` of `text`, with the text's own line breaks.
fn splice(text: &str, at: Range<usize>, with: &[&str]) -> Op {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let starts: Vec<usize> = std::iter::once(0).chain(text.match_indices('\n').map(|(i, _)| i + 1)).collect();
    let end_of = |line: usize| match starts.get(line + 1) {
        Some(next) => next - if text[..*next].ends_with("\r\n") { 2 } else { 1 },
        None => text.len(),
    };
    let new = with.join(eol);
    let (from, to, ins) = match (with.is_empty(), at.is_empty()) {
        (false, false) => (starts[at.start], end_of(at.end - 1), new),
        (false, true) if at.start < starts.len() => (starts[at.start], starts[at.start], new + eol),
        (false, true) => (text.len(), text.len(), format!("{eol}{new}")),
        (true, _) if at.end < starts.len() => (starts[at.start], starts[at.end], new),
        (true, _) if at.start > 0 => (end_of(at.start - 1), text.len(), new),
        (true, _) => (0, text.len(), new),
    };
    Op::new(from, to - from, ins)
}

/// The edit of `text` that makes the change `mark` as it was in HEAD.
pub fn revert(base: &GitBase, text: &str, mark: &GitMark) -> Op {
    splice(text, mark.lines.clone(), &lines_of(&base.head)[mark.old.clone()])
}

/// The index's text once the change `` of `text` is staged, or is no more when it is. None: the
/// file is not in the index.
pub fn stage(base: &GitBase, text: &str, marks: &[GitMark], ix: usize) -> Option<String> {
    let index = base.index.as_ref()?;
    let (head, here, text) = (lines_of(&base.head), lines_of(index), lines_of(text));
    let staged = marks[ix].staged;
    // each: where it is in the text or HEAD, by which the marks have it, and what comes where in the index
    let steps: Vec<(Range<usize>, Range<usize>, &[&str])> = if staged {
        changes(&head, &here).into_iter().map(|(old, new)| (old.clone(), new, &head[old])).collect()
    } else {
        changes(&here, &text).into_iter().map(|(old, new)| (new.clone(), old, &text[new])).collect()
    };
    let places: Vec<_> = marks.iter().map(|m| if staged { m.old.clone() } else { m.lines.clone() }).collect();
    let mut chosen: Vec<usize> = (0..steps.len()).filter(|step| marks_of(&steps[*step].0, &places).contains(&ix)).collect();
    if chosen.is_empty() {
        chosen.extend(nearest(&places[ix], &steps.iter().map(|step| step.0.clone()).collect::<Vec<_>>()));
    }
    let mut out = index.clone();
    for step in chosen.into_iter().rev() {
        let op = splice(&out, steps[step].1.clone(), steps[step].2);
        out.replace_range(op.at..op.end(), &op.ins);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A text and what became of it: `alike`, of a few different lines, else of lines that are all
    /// different, some left out and some new. Either may end, and break its lines, in any way.
    fn texts(alike: bool, random: &mut impl FnMut(usize) -> usize) -> [String; 2] {
        let lines: [Vec<String>; 2] = if alike {
            [0, 0].map(|_| (0..random(7)).map(|_| ["a", "b", "c", ""][random(4)].to_owned()).collect())
        } else {
            let head: Vec<String> = (0..random(7)).map(|n| format!("old {n}")).collect();
            let mut now = Vec::new();
            for n in 0..7 {
                now.extend(head.get(n).filter(|_| random(3) > 0).cloned());
                now.extend((random(3) == 0).then(|| format!("new {n}")));
            }
            [head, now]
        };
        lines.map(|lines| {
            let eol = ["\n", "\r\n"][random(2)];
            lines.join(eol) + ["", eol][random(2)]
        })
    }

    // Whatever the texts: each change reverted leaves HEAD's lines, and each one staged the text's in the
    // index. Unstaged one by one they leave HEAD's again, where no line is like another.
    #[test]
    fn changes_go_back_and_into_the_index_one_by_one() {
        let mut seed = 7u64;
        let mut random = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        let (mut reverted, mut staged) = (0, 0);
        for round in 0..300 {
            let alike = round % 2 == 0;
            let [head, now] = texts(alike, &mut random);
            let case = format!("round {round}: {head:?} -> {now:?}");
            let base = GitBase { index: Some(head.clone()), head: head.clone() };

            let (mut here, mut steps) = (now.clone(), 0);
            loop {
                let marks = git_marks(&base, &here);
                assert!(marks.windows(2).all(|two| two[0].lines.end <= two[1].lines.start), "{case} {marks:?}");
                let Some(mark) = marks.first() else { break };
                let op = revert(&base, &here, mark);
                here.replace_range(op.at..op.end(), &op.ins);
                // (where lines are alike the others may be told apart otherwise then)
                assert!(alike || git_marks(&base, &here).len() == marks.len() - 1, "{case}: {here:?}");
                reverted += 1;
                steps += 1;
                assert!(steps < 50, "{case}: it comes to an end");
            }
            assert_eq!(lines_of(&here), lines_of(&head), "{case}");

            let mut base = base;
            for up in [true, false] {
                let mut steps = 0;
                loop {
                    let marks = git_marks(&base, &now);
                    let Some(ix) = marks.iter().position(|m| m.staged != up) else { break };
                    let index = stage(&base, &now, &marks, ix);
                    assert_ne!(index, base.index, "{case}: it does something");
                    base.index = index;
                    staged += 1;
                    steps += 1;
                    assert!(steps < 50, "{case}: it comes to an end");
                }
                if up || !alike {
                    assert_eq!(lines_of(base.index.as_ref().unwrap()), lines_of(if up { &now } else { &head }), "{case}");
                }
            }
        }
        assert!(reverted > 300 && staged > 600, "{reverted} {staged}");
    }

    #[test]
    fn an_index_of_its_own_keeps_what_is_staged_already() {
        let base = GitBase { head: "a\nb\nc\nd\ne\n".into(), index: Some("a\nB\nc\nd\ne\n".into()) };
        let text = "a\nB\nc\nD\ne\n";
        let marks = git_marks(&base, text);
        assert_eq!(marks.iter().map(|m| (m.lines.clone(), m.staged)).collect::<Vec<_>>(), [(1..2, true), (3..4, false)]);
        assert_eq!(stage(&base, text, &marks, 1).as_deref(), Some(text));
        assert_eq!(stage(&base, text, &marks, 0).as_deref(), Some(&*base.head));
        assert_eq!(stage(&GitBase { index: None, ..base.clone() }, text, &marks, 1), None);
        // staged, and changed again since: the lines that are here go in
        let text = "a\nBB\nc\nd\ne\n";
        let marks = git_marks(&base, text);
        assert!(!marks[0].staged);
        assert_eq!(stage(&base, text, &marks, 0).as_deref(), Some(text));
    }
}
