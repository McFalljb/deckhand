//! What is not staged of a text (the file's in the index -> the text), and what is staged (HEAD's -> the
//! index's): the editor's gutter marks, and the edits that put one change back or into the index. A mark is
//! one hunk of one of those two differences, and what is done to it is done to exactly its lines.
//!
//! A text is the lines between its "\n"s: one that ends with a line break has an empty last line. A
//! line's ending is no change, so a file checked out with CRLF has no marks.

use std::ops::Range;

use gpui_kit::component::input::{Rope, RopeExt as _};
use similar::DiffOp;

use crate::ops::{self, Look, Op};

/// The file as git has it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitBase {
    /// Its text in HEAD.
    pub head: String,
    /// Its text in the index. None: it is not in it, or in a conflict.
    pub index: Option<String>,
}

impl GitBase {
    /// What a mark's `old` lines are lines of.
    pub fn before(&self, staged: bool) -> &str {
        self.index.as_deref().filter(|_| !staged).unwrap_or(&self.head)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitMarkKind {
    Added,
    Modified,
    Removed,
}

/// A run of changed lines (0-based).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitMark {
    pub kind: GitMarkKind,
    pub staged: bool,
    /// The lines that were there: of [`GitBase::before`].
    pub old: Range<usize>,
    /// Its lines in the index: what is staged, else what it takes the place of (none of it without an index).
    pub index: Range<usize>,
    /// Its lines in the edited text; none: they are gone from above `lines.start`. Of what is staged it is
    /// where that is by now, to be drawn: no edit is made of it.
    pub lines: Range<usize>,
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

/// Past so many steps (half a second of them, off the main thread) the rest is one changed block.
const DIFF_STEPS: usize = 5 * ops::DIFF_STEPS;

/// The lines of a text, without their endings.
pub fn lines_of(text: &str) -> Vec<&str> {
    text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect()
}

/// The lines of `a` that `b` has otherwise, and what it has there.
fn changes(a: &[&str], b: &[&str], steps: usize) -> Changes {
    let mut all: Changes = Vec::new();
    let (mut old, mut new) = (0, 0);
    // (by the lengths alone: the empty side of an op may be given a place that is not its own)
    for op in (Look { left: steps, exact: true }).diff(a, b) {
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

/// Where the lines `at` are in the text that `by` leads to.
fn carry(at: &Range<usize>, by: &Changes) -> Range<usize> {
    // (a line behind the change before `next`)
    let behind = |next: usize, line: usize| next.checked_sub(1).map_or(line, |ix| by[ix].1.end + line.saturating_sub(by[ix].0.end));
    let next = by.partition_point(|(old, _)| old.end <= at.start);
    let start = by.get(next).filter(|(old, _)| old.start < at.start).map_or_else(|| behind(next, at.start), |(_, new)| new.start);
    let end = behind(by.partition_point(|(old, _)| old.start < at.end), at.end);
    start..if at.is_empty() { start } else { end.max(start) }
}

pub fn git_marks(base: &GitBase, text: &str) -> Vec<GitMark> {
    marks_within(base, text, DIFF_STEPS)
}

fn marks_within(base: &GitBase, text: &str, steps: usize) -> Vec<GitMark> {
    let (head, text) = (lines_of(&base.head), lines_of(text));
    let index = base.index.as_deref().map(lines_of);
    let open = changes(index.as_ref().unwrap_or(&head), &text, steps);
    // most of the time the index is HEAD's own
    let staged = index.filter(|_| base.index.as_ref() != Some(&base.head)).map(|index| changes(&head, &index, steps)).unwrap_or_default();
    let kind = |old: &Range<usize>, new: &Range<usize>| match (old.is_empty(), new.is_empty()) {
        (true, _) => GitMarkKind::Added,
        (_, true) => GitMarkKind::Removed,
        _ => GitMarkKind::Modified,
    };
    let mut marks: Vec<GitMark> = staged.iter().map(|(old, index)| GitMark { kind: kind(old, index), staged: true, old: old.clone(), index: index.clone(), lines: carry(index, &open) }).collect();
    marks.extend(open.into_iter().map(|(old, lines)| GitMark { kind: kind(&old, &lines), staged: false, index: old.clone(), old, lines }));
    marks.sort_by_key(|m| (m.lines.start, m.staged));
    marks
}

/// The edit that puts the lines `of` of `from` in the place of the lines `at` of `text`. They get its line
/// break if it has one kind only, else they keep their own.
fn splice(text: &str, at: &Range<usize>, from: &str, of: &Range<usize>) -> Op {
    let (here, there): (Vec<_>, Vec<_>) = (text.split('\n').collect(), from.split('\n').collect());
    let own = match text.matches("\r\n").count() {
        _ if here.len() == 1 => None,
        0 => Some("\n"),
        all => (all == here.len() - 1).then_some("\r\n"),
    };
    // what is between a line and the next
    let after = |line: usize| (line + 1 < there.len()).then(|| own.unwrap_or(if there[line].ends_with('\r') { "\r\n" } else { "\n" }));
    let mut new = String::new();
    for line in of.clone() {
        let eol = after(line);
        new += there[line].strip_suffix('\r').filter(|_| eol.is_some()).unwrap_or(there[line]);
        new += eol.filter(|_| line + 1 < of.end).unwrap_or_default();
    }
    let before = of.start.checked_sub(1).and_then(after);
    let start = |line: usize| here[..line].iter().map(|l| l.len() + 1).sum::<usize>();
    let end = |line: usize| match here.len() - 1 {
        last if line == last => text.len(),
        _ => start(line) + here[line].strip_suffix('\r').unwrap_or(here[line]).len(),
    };
    let (from, to, ins) = match (of.is_empty(), at.is_empty()) {
        (false, false) => (start(at.start), end(at.end - 1), new),
        (false, true) if at.start < here.len() => (start(at.start), start(at.start), new + after(of.end - 1).or(before).unwrap_or("\n")),
        (false, true) => (text.len(), text.len(), before.or(after(of.end - 1)).unwrap_or("\n").to_owned() + &new),
        (true, _) if at.end < here.len() => (start(at.start), start(at.end), new),
        (true, _) => (at.start.checked_sub(1).map_or(0, end), text.len(), new),
    };
    Op::new(from, to - from, ins)
}

/// The edit of `text` that puts the old lines of `mark`, which is not staged, back.
pub fn revert(base: &GitBase, text: &str, mark: &GitMark) -> Op {
    debug_assert!(!mark.staged, "its lines in the text are not its own");
    splice(text, &mark.lines, base.before(false), &mark.old)
}

/// Where the lines `at` of `seen` are in `now`, with the line above and the one below as they were. None:
/// they are others, or are there twice and nobody can say which are meant.
fn still(seen: &str, now: &str, at: &Range<usize>) -> Option<Range<usize>> {
    let (seen, now): (Vec<_>, Vec<_>) = (seen.split('\n').collect(), now.split('\n').collect());
    let above = seen.iter().zip(&now).take_while(|(a, b)| a == b).count();
    let below = seen.iter().rev().zip(now.iter().rev()).take_while(|(a, b)| a == b).count();
    match (at.end < above, seen.len() - at.start < below) {
        (true, false) => Some(at.clone()),
        (false, true) => Some(at.start + now.len() - seen.len()..at.end + now.len() - seen.len()),
        _ => None,
    }
}

/// The index's text once the change `mark` of `text` is staged, or is no more when it is. `now`: what the
/// index has at the time of writing, which may be another than the user saw. Whatever else is staged stays
/// as it is; where the lines the user saw are not there any more it is refused, and why.
pub fn stage(base: &GitBase, text: &str, mark: &GitMark, now: &str) -> Result<String, &'static str> {
    let seen = base.index.as_deref().ok_or("Git's index does not have this file: stage it in Changes")?;
    let (from, of) = if mark.staged { (&*base.head, &mark.old) } else { (text, &mark.lines) };
    let put = |index: &str, at: &Range<usize>| {
        let op = splice(index, at, from, of);
        let mut out = index.to_owned();
        out.replace_range(op.at..op.end(), &op.ins);
        out
    };
    let done = put(seen, &mark.index);
    if now == seen || now == done {
        return Ok(done); // (pressed twice, it is there already)
    }
    let at = still(seen, now, &mark.index).ok_or("What is staged here has changed since: look at the change again")?;
    Ok(put(now, &at))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn random() -> impl FnMut(usize) -> usize {
        let mut seed = 7u64;
        move |n| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        }
    }

    /// Every text of one to three lines that are "a", "b" or empty.
    fn small() -> Vec<String> {
        let mut all: Vec<Vec<&str>> = vec![vec![]];
        for from in [0, 1, 4] {
            let longer: Vec<_> = all[from..].iter().flat_map(|t| ["a", "b", ""].map(|l| [&**t, &[l]].concat())).collect();
            all.extend(longer);
        }
        all[1..].iter().map(|t| t.join("\n")).collect()
    }

    /// One of up to eight lines, that are often alike; they break in one way, or each in its own.
    fn any(random: &mut impl FnMut(usize) -> usize) -> String {
        let (lines, eol) = (random(8), random(3));
        let broken = (0..lines).map(|_| ["a", "b", "c", "", "{"][random(5)].to_owned() + ["\n", "\r\n"][if eol < 2 { eol } else { random(2) }]);
        broken.collect::<String>() + ["", "", "a", "b"][random(4)]
    }

    /// The one line break that all of a text's are, if they are.
    fn eol(text: &str) -> Option<&'static str> {
        let (all, crlf) = (text.matches('\n').count(), text.matches("\r\n").count());
        if all == 0 || crlf > 0 && crlf < all { None } else { Some(if crlf > 0 { "\r\n" } else { "\n" }) }
    }

    /// `text` with the lines `at` as the lines `of` of `from`.
    fn with<'a>(text: &'a str, at: &Range<usize>, from: &'a str, of: &Range<usize>) -> Vec<&'a str> {
        let text = lines_of(text);
        [&text[..at.start], &lines_of(from)[of.clone()], &text[at.end..]].concat()
    }

    /// `out` has the lines of `text` but for `at`, each byte of them, and `text`'s line break if it is one.
    fn keeps(text: &str, at: &Range<usize>, out: &str) -> bool {
        let lines: Vec<_> = text.split('\n').collect();
        let above = lines[..at.start].join("\n");
        // (the break above goes with the last lines)
        out.starts_with(if at.end == lines.len() { above.strip_suffix('\r').unwrap_or(&above) } else { &above })
            && out.ends_with(&lines[at.end..].join("\n"))
            && eol(text).is_none_or(|kind| eol(out).is_none_or(|now| now == kind))
    }

    /// Staged or taken out one after the other, each with the marks made anew, until there are none.
    fn one_by_one(base: &GitBase, text: &str, staged: bool, last: bool) -> String {
        let mut base = base.clone();
        for _ in 0..30 {
            let marks = git_marks(&base, text);
            let mut left = marks.iter().filter(|m| m.staged == staged);
            let Some(mark) = (if last { left.next_back() } else { left.next() }) else { return base.index.unwrap() };
            base.index = Some(stage(&base, text, mark, base.index.as_ref().unwrap()).unwrap());
        }
        panic!("it comes to no end: {base:?} {text:?}");
    }

    /// All that is to hold for any three texts, and wherever the search for what they share gives up. How
    /// many marks they have when it does not.
    fn holds(head: &str, index: &str, text: &str) -> usize {
        for steps in [0, 5, 15] {
            hold(head, index, text, steps);
        }
        hold(head, index, text, DIFF_STEPS)
    }

    fn hold(head: &str, index: &str, text: &str, steps: usize) -> usize {
        let base = GitBase { head: head.into(), index: Some(index.into()) };
        let marks = marks_within(&base, text, steps);
        let case = || format!("{head:?} {index:?} {text:?}: {marks:?}");
        assert!(marks.is_sorted_by_key(|m| (m.lines.start, m.staged)), "{}", case());
        for m in &marks {
            // it does what is seen, and to nothing else
            let (from, of) = if m.staged { (head, &m.old) } else { (text, &m.lines) };
            let out = stage(&base, text, m, index).unwrap();
            assert_eq!(lines_of(&out), with(index, &m.index, from, of), "{}", case());
            assert!(out != index && keeps(index, &m.index, &out), "{} {out:?}", case());
            assert_eq!(stage(&base, text, m, &out).as_ref(), Ok(&out), "pressed twice: {}", case());
            if m.staged {
                // it is drawn at its own lines where they are as they were staged
                let mut open = marks.iter().filter(|o| !o.staged);
                let changed = open.any(|o| o.index.start < m.index.end && m.index.start < o.index.end);
                assert!(changed || lines_of(text)[m.lines.clone()] == lines_of(index)[m.index.clone()], "{}", case());
            } else {
                let (op, mut out) = (revert(&base, text, m), text.to_owned());
                out.replace_range(op.at..op.end(), &op.ins);
                assert_eq!(lines_of(&out), with(text, &m.lines, index, &m.old), "{}", case());
                assert!(keeps(text, &m.lines, &out), "{} {out:?}", case());
            }
        }
        // the two kinds are all there is between the three texts
        for (staged, from, to) in [(false, text, text), (true, head, head)] {
            let mut all = index.to_owned();
            for m in marks.iter().filter(|m| m.staged == staged).rev() {
                let op = splice(&all, &m.index, from, if staged { &m.old } else { &m.lines });
                all.replace_range(op.at..op.end(), &op.ins);
            }
            assert_eq!(lines_of(&all), lines_of(to), "{}", case());
            assert!(eol(index).is_none() || eol(index) != eol(to) || all == to, "each byte: {} {all:?}", case());
        }
        marks.len()
    }

    #[test]
    fn a_change_is_staged_and_put_back_exactly_whatever_the_texts() {
        let (small, mut random, mut marks) = (small(), random(), 0);
        assert_eq!(small.len(), 39);
        for index in &small {
            for text in &small {
                marks += small.iter().map(|head| holds(head, index, text)).sum::<usize>();
                // (what is staged has no part in the one, nor the text in the other)
                let base = GitBase { head: text.clone(), index: Some(index.clone()) };
                for last in [false, true] {
                    assert_eq!(&one_by_one(&base, text, false, last), text, "{index:?}");
                    assert_eq!(&one_by_one(&base, index, true, last), text, "{index:?}");
                }
            }
        }
        for _ in 0..4000 {
            let [head, index, text] = [any(&mut random), any(&mut random), any(&mut random)];
            marks += holds(&head, &index, &text);
            let base = GitBase { head: head.clone(), index: Some(index) };
            for last in [false, true] {
                assert_eq!(lines_of(&one_by_one(&base, &text, false, last)), lines_of(&text), "{base:?}");
                assert_eq!(lines_of(&one_by_one(&base, &text, true, last)), lines_of(&head), "{base:?} {text:?}");
            }
        }
        assert!(marks > 150_000, "{marks}");
    }

    #[test]
    fn an_index_that_moved_has_the_change_at_the_lines_that_were_seen_or_not_at_all() {
        let (small, mut random) = (small(), random());
        let (mut done, mut refused) = (0, 0);
        // whatever it is now: what is replaced is what was seen, between the lines that were seen
        let mut any_index = |seen: &str, now: &str, text: &str| {
            let base = GitBase { head: seen.into(), index: Some(seen.into()) };
            for m in git_marks(&base, text) {
                let Ok(out) = stage(&base, text, &m, now) else {
                    refused += 1;
                    continue;
                };
                done += 1;
                let (was, is, at) = (seen.split('\n').collect::<Vec<_>>(), now.split('\n').collect::<Vec<_>>(), &m.index);
                let there = (0..=is.len()).filter(|start| start + at.len() <= is.len()).any(|start| {
                    let end = start + at.len();
                    let near = |lines: &[&str], at: Range<usize>| (at.start.checked_sub(1).map(|n| lines[n].to_owned()), lines[at.clone()].join("\n"), lines.get(at.end).map(|l| l.to_string()));
                    near(&is, start..end) == near(&was, at.clone()) && lines_of(&out) == with(now, &(start..end), text, &m.lines) && keeps(now, &(start..end), &out)
                });
                assert!(there || out == now && Ok(out) == stage(&base, text, &m, seen), "{seen:?} is {now:?} by now: {text:?} {m:?}");
            }
        };
        for seen in &small {
            for now in &small {
                small.iter().for_each(|text| any_index(seen, now, text));
            }
        }
        for _ in 0..20_000 {
            any_index(&any(&mut random), &any(&mut random), &any(&mut random));
        }
        assert!(done > 5000 && refused > 5000, "{done} {refused}");

        // an edit elsewhere, at a known place, often of lines that are there already: the change goes where its
        // own lines are now
        let (mut done, mut refused) = (0, 0);
        for _ in 0..20_000 {
            let [seen, other, text] = [any(&mut random), any(&mut random), any(&mut random)];
            let other = if random(2) == 0 { &seen } else { &other };
            let base = GitBase { head: seen.clone(), index: Some(seen.clone()) };
            for m in git_marks(&base, &text) {
                let (lines, new) = (seen.split('\n').count(), other.split('\n').count());
                // (up to the line above it, or from the one below)
                let above = random(2) == 0;
                let (from, to) = if above { (0, m.index.start.saturating_sub(1)) } else { (m.index.end + 1, lines) };
                if from >= to {
                    continue;
                }
                let start = from + random(to - from);
                let gone = start..start + random(to - start + 1);
                let first = random(new);
                let of = first..first + random(new - first + 1);
                let op = splice(&seen, &gone, other, &of);
                let mut now = seen.clone();
                now.replace_range(op.at..op.end(), &op.ins);
                if now == seen || now == stage(&base, &text, &m, &seen).unwrap() {
                    continue; // (nothing was edited, or it is by now what the user was shown it would be)
                }
                match stage(&base, &text, &m, &now) {
                    Ok(out) => {
                        let at = if above { m.index.start + of.len() - gone.len()..m.index.end + of.len() - gone.len() } else { m.index.clone() };
                        assert_eq!(lines_of(&out), with(&now, &at, &text, &m.lines), "{seen:?} is {now:?} by now: {text:?} {m:?}");
                        done += 1;
                    }
                    Err(_) => refused += 1,
                }
            }
        }
        assert!(done > 5000 && refused > 100, "{done} {refused}");
    }

    // What the reviews of it lost: the marks of three texts, by the lines that were there and what they became,
    // and what pressing one makes of the index.
    #[test]
    fn what_was_lost_before() {
        type Text = &'static str;
        type Case = (Text, Text, Text, &'static [(bool, Text, Text)], usize, Text);
        let table: &[Case] = &[
            // B was staged and put back in the text since: it is there to see, and stays
            ("a\nb\nc\nd\n", "a\nB\nc\nd\n", "a\nb\nc\nD\n", &[(false, "B", "b"), (true, "b", "B"), (false, "d", "D")], 2, "a\nB\nc\nD\n"),
            // the text is HEAD's own, and something is staged
            ("a\nb\n", "a\nB\n", "a\nb\n", &[(false, "B", "b"), (true, "b", "B")], 1, "a\nb\n"),
            // a staged last line goes only where it is seen to go
            ("a\nb\n", "a\nb\nindex", "a\nb", &[(false, "index", ""), (true, "", "index")], 0, "a\nb"),
            ("a\nb\nc\n", "a\nX\nextra\nc\n", "a\nX\nc\n", &[(true, "b", "X|extra"), (false, "extra", "")], 1, "a\nX\nc\n"),
            // what was pressed is staged then
            ("a\nb\nc\n", "a\nB\nc\n", "a\nb\nX\nc\n", &[(false, "B", "b|X"), (true, "b", "B")], 0, "a\nb\nX\nc\n"),
            ("a\n", "", "a", &[(false, "", "a"), (true, "a", "")], 0, "a"),
            // it breaks its lines as it does, and may end without a break
            ("a\r\nb", "A\r\nb", "a\nb\nc", &[(false, "A", "a"), (true, "a", "A"), (false, "", "c")], 2, "A\r\nb\r\nc"),
        ];
        for (head, index, text, marks, press, out) in table {
            let base = GitBase { head: (*head).into(), index: Some((*index).into()) };
            let made = git_marks(&base, text);
            let lines = |of: &str, at: &Range<usize>| lines_of(of)[at.clone()].join("|");
            let seen: Vec<_> = made.iter().map(|m| (m.staged, lines(base.before(m.staged), &m.old), if m.staged { lines(index, &m.index) } else { lines(text, &m.lines) })).collect();
            assert_eq!(seen, marks.iter().map(|m| (m.0, m.1.to_owned(), m.2.to_owned())).collect::<Vec<_>>(), "{head:?} {index:?} {text:?}");
            assert_eq!(stage(&base, text, &made[*press], index).as_deref(), Ok(*out), "{head:?} {index:?} {text:?}");
        }
        // staged elsewhere between the look and the press
        let base = GitBase { head: "a\nb\nc\n".into(), index: Some("a\nb\nc\n".into()) };
        let text = "a\neditor\nc\n";
        let mark = &git_marks(&base, text)[0];
        assert!(stage(&base, text, mark, "a\nexternal\nc\n").is_err());
        assert_eq!(stage(&base, text, mark, "a\nb\nc\nd\n").as_deref(), Ok("a\neditor\nc\nd\n"));
        // the block is there twice: which one was seen, nobody can say
        let base = GitBase { head: "{\na\n}\n".into(), index: Some("{\na\n}\n".into()) };
        let text = "{\nb\n}\n";
        assert!(stage(&base, text, &git_marks(&base, text)[0], "{\na\n}\n{\na\n}\n").is_err());
        assert!(stage(&GitBase { index: None, ..base.clone() }, text, &git_marks(&base, text)[0], "").is_err());
    }
}
