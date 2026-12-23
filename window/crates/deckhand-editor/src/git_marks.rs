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
fn changes(a: &[&str], b: &[&str]) -> Changes {
    let mut all: Changes = Vec::new();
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

type Changes = Vec<(Range<usize>, Range<usize>)>;

/// Where the change `ix` from `a` to `b` can as well be said to be: lines that came, or went, may be the
/// same ones a little above or below, up to the change before and the one after.
fn slides(a: &[&str], b: &[&str], changes: &Changes, ix: usize) -> Range<usize> {
    let (old, new) = &changes[ix];
    let (lines, run) = match (old.is_empty(), new.is_empty()) {
        (true, false) => (b, new),
        (false, true) => (a, old),
        _ => return old.clone(),
    };
    let above = old.start - if ix > 0 { changes[ix - 1].0.end } else { 0 };
    let below = changes.get(ix + 1).map_or(a.len(), |next| next.0.start) - old.end;
    let up = (1..=above).take_while(|n| lines[run.start - n] == lines[run.end - n]).count();
    let down = (0..below).take_while(|n| lines[run.start + n] == lines[run.end + n]).count();
    old.start - up..old.end + down
}

/// Which lines of `b` stand for the lines `of` of `a`, `changes` being those from `a` to `b`: what is changed
/// within them is a part of them, what is changed beside them is not. `with` is to come in their place.
/// None: it cannot be told which.
fn follow(a: &[&str], b: &[&str], changes: &Changes, of: &Range<usize>, with: &[&str]) -> Option<Range<usize>> {
    let first = changes.partition_point(|(old, _)| old.end < of.start).saturating_sub(1);
    let last = changes.len().min(changes.partition_point(|(old, _)| old.start <= of.end) + 1);
    let shift = changes.get(first).map_or(0, |(old, new)| new.start as isize - old.start as isize);
    let (mut start, mut end) = (of.start as isize + shift, of.end as isize + shift);
    for ix in first..last {
        let (old, new) = &changes[ix];
        let grown = new.len() as isize - old.len() as isize;
        let (may, came) = (slides(a, b, changes, ix), old.is_empty());
        // the lines that came, as they are when they are said to be at `gap`
        let came_at = |gap: usize| (came && may.start <= gap && gap <= may.end).then(|| &b[new.start + gap - old.start..new.end + gap - old.start]);
        let part = old == of
            // right above or below: its own only if it has them too
            || came_at(of.start).is_some_and(|lines| with.starts_with(lines))
            || came_at(of.end).is_some_and(|lines| with.ends_with(lines))
            || of.start <= may.start && may.end <= of.end && !(came && (old.start == of.start || old.start == of.end));
        // other lines right beside, where some are to come: they may be the same ones, or those before a change.
        // Only where they are gone, or are one line that became another, is it clear
        let clear = new.is_empty() || old.len() == 1 && new.len() == 1 && !with.contains(&b[new.start]);
        let beside = (old.end == of.start || old.start == of.end) && !with.is_empty() && !clear;
        let same_place = came && of.is_empty();
        if beside && !part || part && grown > 0 && with.is_empty() {
            return None; // (or lines that came would go with theirs)
        } else if part {
            end += grown;
        } else if may.end < of.start || may.end == of.start && !same_place {
            (start, end) = (start + grown, end + grown);
        } else if !(may.start > of.end || may.start == of.end && !same_place) {
            return None;
        }
    }
    Some(start as usize..end as usize)
}

/// The three texts, by their lines, and what is changed: from HEAD to the index, and from the text back to it.
struct Three<'a> {
    head: Vec<&'a str>,
    index: Vec<&'a str>,
    text: Vec<&'a str>,
    staged: Changes,
    open: Changes,
}

impl<'a> Three<'a> {
    fn new(head: Vec<&'a str>, index: Vec<&'a str>, text: Vec<&'a str>) -> Self {
        let staged = changes(&head, &index);
        let open = changes(&index, &text).into_iter().map(|(from, to)| (to, from)).collect();
        Self { head, index, text, staged, open }
    }

    /// The lines of the index that the change `old` -> `lines` is in, or would take the place of, and whether
    /// they are as the change has them. None: what is staged there cannot be told from it.
    fn place(&self, old: &Range<usize>, lines: &Range<usize>) -> Option<(Range<usize>, bool)> {
        let (was, now) = (&self.head[old.clone()], &self.text[lines.clone()]);
        // most are a change of the index, or one that it is without, exactly
        let up = self.staged.binary_search_by_key(&old.start, |(from, _)| from.start).ok().map(|ix| &self.staged[ix]);
        let up = up.filter(|(from, to)| from == old && self.index[to.clone()] == *now).map(|(_, at)| at);
        let down = self.open.binary_search_by_key(&lines.start, |(from, _)| from.start).ok().map(|ix| &self.open[ix]);
        let down = down.filter(|(from, to)| from == lines && self.index[to.clone()] == *was).map(|(_, at)| at);
        match (up, down) {
            (Some(at), None) => return Some((at.clone(), true)),
            (None, Some(at)) => return Some((at.clone(), false)),
            (Some(_), Some(_)) => return None,
            (None, None) => {}
        }
        // else staged and changed again, or beside something else that is staged; by the text it may not be
        // said to be elsewhere
        let at = follow(&self.head, &self.index, &self.staged, old, now)?;
        let by_text = follow(&self.text, &self.index, &self.open, lines, was);
        let is = self.index[at.clone()] == *now;
        by_text.is_none_or(|by_text| by_text == at).then_some((at, is))
    }

    /// Whether the change is staged; where that cannot be told, whether the text has nothing there that the
    /// index is without.
    fn is_staged(&self, mark: &GitMark) -> bool {
        self.place(&mark.old, &mark.lines).map_or_else(
            || {
                let next = self.open.partition_point(|(from, _)| from.end < mark.lines.start);
                self.open.get(next).is_none_or(|(from, _)| from.start > mark.lines.end)
            },
            |(_, is)| is,
        )
    }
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
        let three = Three::new(head, lines_of(index), text);
        marks.iter_mut().for_each(|m| m.staged = three.is_staged(m));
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

/// The index's text once the change `mark` of `text` is staged, or is no more when it is. Whatever else is
/// staged stays as it is: when that cannot be told from the change, it is refused, and why.
pub fn stage(base: &GitBase, text: &str, mark: &GitMark) -> Result<String, &'static str> {
    let index = base.index.as_ref().ok_or("Git's index does not have this file: stage it in Changes")?;
    let three = Three::new(lines_of(&base.head), lines_of(index), lines_of(text));
    let (at, staged) = three.place(&mark.old, &mark.lines).ok_or("Something else is staged at these lines: use Changes for this file")?;
    if staged != mark.staged {
        // (since it was drawn)
        return if staged { Ok(index.clone()) } else { Err("This change is not staged as it is here any more") };
    }
    let op = splice(index, at, if staged { &three.head[mark.old.clone()] } else { &three.text[mark.lines.clone()] });
    let mut out = index.clone();
    out.replace_range(op.at..op.end(), &op.ins);
    Ok(out)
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
        let (mut reverted, mut staged, mut refused) = (0, 0, 0);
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
                let (mut steps, mut no) = (0, 0);
                loop {
                    let marks = git_marks(&base, &now);
                    let Some(mark) = marks.iter().filter(|m| m.staged != up).nth(no) else { break };
                    match stage(&base, &now, mark) {
                        Ok(index) => {
                            assert_ne!(Some(&index), base.index.as_ref(), "{case}: it does something");
                            base.index = Some(index);
                            staged += 1;
                        }
                        Err(_) => {
                            assert!(alike, "{case}");
                            (refused, no) = (refused + 1, no + 1);
                        }
                    }
                    steps += 1;
                    assert!(steps < 50, "{case}: it comes to an end {base:?} {marks:?}");
                }
                if no == 0 && (up || !alike) {
                    assert_eq!(lines_of(base.index.as_ref().unwrap()), lines_of(if up { &now } else { &head }), "{case}");
                }
            }
        }
        assert!(reverted > 300 && staged > 600 && refused < 20, "{reverted} {staged} {refused}");
    }

    /// What one of three texts has at each line of HEAD, and above each and below the last.
    #[derive(Clone, PartialEq, Debug)]
    struct Text {
        gaps: Vec<Option<String>>,
        lines: Vec<Option<String>>,
    }

    impl Text {
        fn between(&self, from: usize, to: usize) -> Vec<&str> {
            (from..to).flat_map(|n| [&self.gaps[n], &self.lines[n]]).flatten().map(String::as_str).collect()
        }

        fn all(&self) -> Vec<&str> {
            let mut all = self.between(0, self.lines.len());
            all.extend(self.gaps.last().unwrap().as_deref());
            all
        }
    }

    // Whatever is staged and whatever is in the text: with a change staged, or taken out, the index is the one
    // before with that change and nothing else. Or it is refused.
    #[test]
    fn what_else_is_staged_stays_as_it_is() {
        let mut seed = 11u64;
        let mut random = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        let (mut done, mut undone, mut refused, mut others) = (0, 0, 0, 0);
        for round in 0..4000 {
            let n = 1 + random(6);
            let head = Text { gaps: vec![None; n + 1], lines: (0..n).map(|n| Some(format!("line {n}"))).collect() };
            let mut other = |by: &str, from: &Text| {
                let mut text = from.clone();
                for n in 0..=n {
                    if random(5) == 0 {
                        text.gaps[n] = [None, Some(format!("{by} above {n}"))][random(2)].clone();
                    }
                    if n < head.lines.len() && random(4) == 0 {
                        text.lines[n] = [None, Some(format!("{by} {n}")), head.lines[n].clone()][random(3)].clone();
                    }
                }
                text
            };
            let index = other("index", &head);
            let text = other("text", [&head, &index][round % 2]);
            let base = GitBase { head: head.all().join("\n"), index: Some(index.all().join("\n")) };
            let here = text.all().join("\n");
            if [&head, &index, &text].iter().any(|t| t.all().is_empty()) {
                continue; // (a text of no lines has an empty one)
            }
            for mark in git_marks(&base, &here) {
                let case = format!("round {round}: {:?} {:?} {:?} {mark:?}", head.all(), index.all(), text.all());
                let (from, to) = (mark.old.start, mark.old.end);
                let (with, now) = if mark.staged { (&head, lines_of(&base.head)[mark.old.clone()].to_vec()) } else { (&text, lines_of(&here)[mark.lines.clone()].to_vec()) };
                // whether nothing is staged at its lines or right beside them
                let alone = (from.saturating_sub(1)..(to + 1).min(n)).all(|n| index.lines[n] == head.lines[n]) && (from.saturating_sub(1)..=(to + 1).min(n)).all(|n| index.gaps[n].is_none());
                match stage(&base, &here, &mark) {
                    Err(_) => {
                        assert!(!alone, "{case}: there is nothing in its way");
                        refused += 1;
                    }
                    Ok(out) => {
                        // what is staged above and below it stays, but for what is the change's own there
                        // (one that came with another in the place of a line of the change's: it is that, changed again)
                        let again = |line: usize| index.lines[line] != head.lines[line];
                        let edge = |at: usize, line: usize| {
                            let own = mark.staged && index.gaps[at] == text.gaps[at] || index.gaps[at] == with.gaps[at];
                            index.gaps[at].as_deref().filter(|_| from != to && !own && !again(line))
                        };
                        // (one that stands for a line of HEAD's that is gone beside it is no part of the change)
                        let gone = |line: usize| from == to && !mark.staged && index.lines.get(line).is_some_and(Option::is_none);
                        let stood = |is: bool| index.gaps[from].as_deref().filter(|_| is);
                        let ways = [(None, None), (stood(from > 0 && gone(from.max(1) - 1)), None), (None, stood(gone(from)))].map(|(before, after)| {
                            let mut wanted = index.between(0, from);
                            wanted.extend(before.or(edge(from, from)));
                            wanted.extend(&now);
                            wanted.extend(after.or(edge(to, to.max(1) - 1)));
                            if to < n {
                                wanted.extend(index.lines[to].as_deref());
                                wanted.extend(index.between(to + 1, n));
                                wanted.extend(index.gaps[n].as_deref());
                            }
                            wanted.join("\n")
                        });
                        assert!(ways.contains(&out), "{case}: {out:?}");
                        others += usize::from(!alone);
                        if mark.staged { undone += 1 } else { done += 1 }
                    }
                }
            }
        }
        assert!(done > 1000 && undone > 500 && refused > 50 && others > 500, "{done} {undone} {refused} {others}");
    }

    #[test]
    fn what_is_staged_and_is_another_in_the_text_stays_or_nothing_is_done() {
        let by = |head: &str, index: &str, text: &str, ix: usize| {
            let base = GitBase { head: head.into(), index: Some(index.into()) };
            let marks = git_marks(&base, text);
            stage(&base, text, &marks[ix])
        };
        // B was staged and put back in the text since
        assert_eq!(by("a\nb\nc\nd\ne\n", "a\nB\nc\nd\ne\n", "a\nb\nc\nD\ne\n", 0).as_deref(), Ok("a\nB\nc\nD\ne\n"));
        // the same lines are there twice: which are HEAD's, nobody can say
        assert!(by("{\na\n}\n", "{\na\n}\n{\na\n}\n", "{\nb\n}\n", 0).is_err());
        // a function was staged, and a line comes above the bracket and the empty line that both ends have
        assert_eq!(by("x\n}\n\nz\n", "x\n}\n\nnew\n}\n\nz\n", "x\ny\n}\n\nnew\n}\n\nz\n", 0).as_deref(), Ok("x\ny\n}\n\nnew\n}\n\nz\n"));
        // it breaks its lines as it does, and may end without a break
        assert_eq!(by("a\r\nb", "A\r\nb", "a\nb\nc", 0).as_deref(), Ok("A\r\nb\r\nc"));
    }

    #[test]
    fn an_index_of_its_own_keeps_what_is_staged_already() {
        let base = GitBase { head: "a\nb\nc\nd\ne\n".into(), index: Some("a\nB\nc\nd\ne\n".into()) };
        let text = "a\nB\nc\nD\ne\n";
        let marks = git_marks(&base, text);
        assert_eq!(marks.iter().map(|m| (m.lines.clone(), m.staged)).collect::<Vec<_>>(), [(1..2, true), (3..4, false)]);
        assert_eq!(stage(&base, text, &marks[1]).as_deref(), Ok(text));
        assert_eq!(stage(&base, text, &marks[0]).as_deref(), Ok(&*base.head));
        assert!(stage(&GitBase { index: None, ..base.clone() }, text, &marks[1]).is_err());
        // staged, and changed again since: the lines that are here go in
        let text = "a\nBB\nc\nd\ne\n";
        let marks = git_marks(&base, text);
        assert!(!marks[0].staged);
        assert_eq!(stage(&base, text, &marks[0]).as_deref(), Ok(text));
    }
}
