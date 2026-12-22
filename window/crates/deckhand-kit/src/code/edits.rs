//! What the line commands do to a text: from the text and its selections to the edits and the
//! selections after them. No window here, so that every rule can be tested on its own.

use std::ops::Range;

use gpui_kit::component::input::{Rope, RopeExt as _};

use super::language::Comments;

/// The selections of an editor, the main one first, and whether each has its caret at its start.
pub type Selections = Vec<(Range<usize>, bool)>;

/// `text` in the place of the bytes `range`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
}

impl Edit {
    pub fn new(range: Range<usize>, text: impl Into<String>) -> Self {
        Self { range, text: text.into() }
    }
}

/// Edits in the text's order, none touching the one before, all of them on the text as it was; and the
/// selections after them.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Change {
    pub edits: Vec<Edit>,
    pub selections: Selections,
}

impl Change {
    fn some(self) -> Option<Self> {
        (!self.edits.is_empty()).then_some(self)
    }

    #[cfg(any(test, debug_assertions))]
    pub fn check(&self, text: &Rope) {
        for pair in self.edits.windows(2) {
            assert!(pair[0].range.end <= pair[1].range.start && pair[0].range != pair[1].range, "edits out of order: {pair:?}");
        }
        assert!(self.edits.iter().all(|e| e.range.start <= e.range.end && e.range.end <= text.len()), "an edit past the end");
    }

    /// The text after it.
    pub fn applied(&self, text: &Rope) -> Rope {
        let mut out = text.clone();
        for edit in self.edits.iter().rev() {
            out.replace(edit.range.clone(), &edit.text);
        }
        out
    }
}

/// Where places in the text are after `edits`; one at an edit's start goes behind what was put there
/// when `after`.
struct Moved<'a> {
    edits: &'a [Edit],
    /// How much longer the text is after the edits before each, and after all.
    shift: Vec<isize>,
}

impl<'a> Moved<'a> {
    fn by(edits: &'a [Edit]) -> Self {
        let mut shift = vec![0];
        for edit in edits {
            shift.push(shift[shift.len() - 1] + edit.text.len() as isize - edit.range.len() as isize);
        }
        Self { edits, shift }
    }

    fn at(&self, place: usize, after: bool) -> usize {
        // the edits wholly before the place
        let n = self.edits.partition_point(|e| e.range.end < place || e.range.end == place && (after || !e.range.is_empty()));
        match self.edits.get(n) {
            Some(edit) if edit.range.start < place => edit.range.start.saturating_add_signed(self.shift[n]) + (place - edit.range.start).min(edit.text.len()),
            _ => place.saturating_add_signed(self.shift[n]),
        }
    }

    /// A selection grows with what is put at its ends; a caret goes behind it.
    fn selections(&self, selections: &[(Range<usize>, bool)]) -> Selections {
        selections.iter().map(|(r, reversed)| (self.at(r.start, r.is_empty())..self.at(r.end, true), *reversed)).collect()
    }
}

fn row_of(text: &Rope, at: usize) -> usize {
    text.offset_to_point(at).row
}

/// Where the row after `row` starts, or the text ends.
fn next_start(text: &Rope, row: usize) -> usize {
    if row + 1 < text.lines_len() { text.line_start_offset(row + 1) } else { text.len() }
}

/// A row without its line break.
fn line(text: &Rope, row: usize) -> String {
    let mut line = text.slice(text.line_start_offset(row)..next_start(text, row)).to_string();
    if line.ends_with('\n') {
        line.pop();
    }
    if line.ends_with('\r') {
        line.pop();
    }
    line
}

fn end_of(text: &Rope, row: usize) -> usize {
    text.line_start_offset(row) + line(text, row).len()
}

/// The first and last rows a selection is on: one that ends at the start of a row is not on it.
fn rows_of(text: &Rope, selection: &Range<usize>) -> (usize, usize) {
    let (first, last) = (row_of(text, selection.start), row_of(text, selection.end));
    let short = last > first && text.line_start_offset(last) == selection.end;
    (first, last - usize::from(short))
}

/// The rows the selections are on, as blocks with at least one row between them.
fn blocks(text: &Rope, selections: &[(Range<usize>, bool)]) -> Vec<(usize, usize)> {
    let mut all: Vec<_> = selections.iter().map(|(r, _)| rows_of(text, r)).collect();
    all.sort_unstable();
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (first, last) in all {
        match out.last_mut() {
            Some(before) if first <= before.1 + 1 => before.1 = before.1.max(last),
            _ => out.push((first, last)),
        }
    }
    out
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// Comments the selected lines out, or in when all of them are (blank ones aside).
pub fn toggle_comment(text: &Rope, selections: &[(Range<usize>, bool)], comments: Comments) -> Option<Change> {
    let Some(token) = comments.line else { return comments.block.and_then(|block| toggle_block_lines(text, selections, block)) };
    let blocks: Vec<Vec<(usize, String)>> =
        blocks(text, selections).into_iter().map(|(first, last)| (first..=last).map(|row| (text.line_start_offset(row), line(text, row))).filter(|(_, l)| !l.trim().is_empty()).collect()).collect();
    let on = blocks.iter().flatten().all(|(_, l)| l.trim_start().starts_with(token));
    let mut edits = Vec::new();
    for block in &blocks {
        // the tokens stand in one column
        let column = block.iter().map(|(_, l)| indent(l)).min().unwrap_or(0);
        for (start, l) in block {
            edits.push(if on {
                let at = start + indent(l);
                let space = usize::from(l.trim_start()[token.len()..].starts_with(' '));
                Edit::new(at..at + token.len() + space, "")
            } else {
                // (a tab is one byte, and so is a space: `column` is within the line's indent)
                Edit::new(start + column..start + column, format!("{token} "))
            });
        }
    }
    let selections = Moved::by(&edits).selections(selections);
    Change { edits, selections }.some()
}

/// The same with a pair round each block of lines, in a language that has no line comment.
fn toggle_block_lines(text: &Rope, selections: &[(Range<usize>, bool)], (open, close): (&str, &str)) -> Option<Change> {
    // each block's text, without the space round it
    let spans: Vec<(usize, String)> = blocks(text, selections)
        .into_iter()
        .filter_map(|(first, last)| {
            let start = text.line_start_offset(first);
            let whole = text.slice(start..end_of(text, last)).to_string();
            let inner = whole.trim();
            (!inner.is_empty()).then(|| (start + indent(&whole), inner.to_owned()))
        })
        .collect();
    let on = spans.iter().all(|(_, t)| t.len() >= open.len() + close.len() && t.starts_with(open) && t.ends_with(close));
    let mut edits = Vec::new();
    for (start, inner) in spans {
        wrap(&mut edits, start, &inner, open, close, on);
    }
    let selections = Moved::by(&edits).selections(selections);
    Change { edits, selections }.some()
}

/// Puts a pair round `inner`, which is at `start`, or takes it away.
fn wrap(edits: &mut Vec<Edit>, start: usize, inner: &str, open: &str, close: &str, on: bool) {
    let end = start + inner.len();
    if !on {
        edits.push(Edit::new(start..start, format!("{open} ")));
        edits.push(Edit::new(end..end, format!(" {close}")));
        return;
    }
    let body = &inner[open.len()..inner.len() - close.len()];
    let lead = usize::from(body.starts_with(' '));
    let tail = usize::from(body.len() > lead && body.ends_with(' '));
    if body.len() == lead + tail {
        edits.push(Edit::new(start..end, "")); // nothing between the two
    } else {
        edits.push(Edit::new(start..start + open.len() + lead, ""));
        edits.push(Edit::new(end - close.len() - tail..end, ""));
    }
}

/// Puts a block comment round each selection, or takes away the one it is in; at a caret, the one on its
/// line. A language without one comments its lines.
pub fn toggle_block_comment(text: &Rope, selections: &[(Range<usize>, bool)], comments: Comments) -> Option<Change> {
    let Some((open, close)) = comments.block else { return toggle_comment(text, selections, comments) };
    // (the span, whether it is a comment now), in the text's order
    let mut spans: Vec<(Range<usize>, bool)> = Vec::new();
    let mut order: Vec<&Range<usize>> = selections.iter().map(|(r, _)| r).collect();
    order.sort_by_key(|r| r.start);
    for r in order {
        let inner = text.slice(r.clone()).to_string();
        let found = if inner.trim().len() >= open.len() + close.len() && inner.trim().starts_with(open) && inner.trim().ends_with(close) {
            let start = r.start + indent(&inner);
            Some(start..start + inner.trim().len())
        } else {
            // the pair round it, with no other between, on the rows it is on
            let (first, last) = (row_of(text, r.start), row_of(text, r.end));
            let (from, to) = (text.line_start_offset(first), end_of(text, last).max(r.end));
            let (before, after) = (text.slice(from..r.start).to_string(), text.slice(r.end..to).to_string());
            let start = before.rfind(open).filter(|at| !before[at + open.len()..].contains(close));
            let end = after.find(close).filter(|at| !after[..*at].contains(open));
            start.zip(end).map(|(start, end)| from + start..r.end + end + close.len())
        };
        let span = found.map_or((r.clone(), false), |span| (span, true));
        if spans.last().is_none_or(|(before, _)| before.end <= span.0.start && *before != span.0) {
            spans.push(span);
        }
    }
    let mut edits = Vec::new();
    for (span, on) in &spans {
        if !on && span.is_empty() {
            edits.push(Edit::new(span.clone(), format!("{open}  {close}")));
        } else {
            wrap(&mut edits, span.start, &text.slice(span.clone()).to_string(), open, close, *on);
        }
    }
    let moved = Moved::by(&edits);
    let selections = selections
        .iter()
        .map(|(r, reversed)| {
            // a caret goes between the two, and a selection stays what it was
            if r.is_empty() && spans.iter().any(|(span, on)| !on && span == r) {
                let at = moved.at(r.start, false) + open.len() + 1;
                return (at..at, false);
            }
            (moved.at(r.start, true)..moved.at(r.end, r.is_empty()), *reversed)
        })
        .collect();
    Change { edits, selections }.some()
}

/// Moves the selected lines over the one above (`up`) or below.
pub fn move_lines(text: &Rope, selections: &[(Range<usize>, bool)], up: bool, eol: &str) -> Option<Change> {
    let rows = text.lines_len();
    let mut edits = Vec::new();
    // (first row, last row, how far its text goes)
    let mut moved: Vec<(usize, usize, isize)> = Vec::new();
    for (first, last) in blocks(text, selections) {
        if up && first == 0 || !up && last + 1 >= rows {
            continue;
        }
        let other = if up { first - 1 } else { last + 1 };
        let over = line(text, other);
        let start = text.line_start_offset(first);
        if up {
            let from = text.line_start_offset(other);
            edits.push(Edit::new(from..start, ""));
            edits.push(Edit::new(end_of(text, last)..end_of(text, last), format!("{eol}{over}")));
            moved.push((first, last, -((start - from) as isize)));
        } else {
            edits.push(Edit::new(start..start, format!("{over}{eol}")));
            edits.push(Edit::new(end_of(text, last)..end_of(text, other), ""));
            moved.push((first, last, (over.len() + eol.len()) as isize));
        }
    }
    let selections = selections
        .iter()
        .map(|(r, reversed)| {
            let (row, by) = (row_of(text, r.start), |at: usize, shift| at.saturating_add_signed(shift));
            let shift = moved.iter().find(|(first, last, _)| (*first..=*last).contains(&row)).map_or(0, |m| m.2);
            // a selection up to the start of the row after goes no further than the text
            (by(r.start, shift)..by(r.end, shift).min(text.len()), *reversed)
        })
        .collect();
    Change { edits, selections }.some()
}

/// Puts a copy of the selected lines under them; the carets go to the upper one (`up`) or the lower.
pub fn duplicate_lines(text: &Rope, selections: &[(Range<usize>, bool)], up: bool, eol: &str) -> Option<Change> {
    let mut edits = Vec::new();
    // (its last row, how much longer the text is by it)
    let mut added: Vec<(usize, usize)> = Vec::new();
    for (first, last) in blocks(text, selections) {
        let (start, end) = (text.line_start_offset(first), end_of(text, last));
        edits.push(Edit::new(end..end, format!("{eol}{}", text.slice(start..end))));
        added.push((last, end - start + eol.len()));
    }
    let selections = selections
        .iter()
        .map(|(r, reversed)| {
            let row = row_of(text, r.start);
            // the copies above it, and its own when the carets go down
            let by: usize = added.iter().enumerate().take_while(|(i, (last, _))| *last < row || !up && (*i == 0 || added[i - 1].0 < row)).map(|(_, (_, n))| n).sum();
            (r.start + by..r.end + by, *reversed)
        })
        .collect();
    Change { edits, selections }.some()
}

/// Deletes the selected lines. The caret stays in its column of the line that comes there.
pub fn delete_lines(text: &Rope, selections: &[(Range<usize>, bool)]) -> Option<Change> {
    let blocks = blocks(text, selections);
    let edits: Vec<Edit> = blocks
        .iter()
        .map(|(first, last)| {
            let (start, end) = (text.line_start_offset(*first), next_start(text, *last));
            // the last line goes with the break before it
            let last_row = last + 1 >= text.lines_len();
            Edit::new(if last_row && *first > 0 { end_of(text, first - 1)..end } else { start..end }, "")
        })
        .filter(|edit| !edit.range.is_empty())
        .collect();
    let after = Change { edits, selections: Vec::new() };
    let new = after.applied(text);
    let mut gone = 0;
    let mut carets: Vec<(usize, usize)> = blocks
        .iter()
        .map(|(first, last)| {
            let row = (first - gone).min(new.lines_len() - 1);
            gone += last - first + 1;
            (*first, new.line_start_offset(row))
        })
        .collect();
    // the main selection's first
    let main = row_of(text, selections[0].0.start);
    let at = blocks.iter().position(|(first, last)| (*first..=*last).contains(&main)).unwrap_or(0);
    let column = line(text, main)[..].char_indices().take_while(|(i, _)| *i < selections[0].0.start - text.line_start_offset(main)).count();
    carets.rotate_left(at);
    let selections = carets
        .into_iter()
        .map(|(_, start)| {
            let there = line(&new, row_of(&new, start));
            let at = start + there.char_indices().nth(column).map_or(there.len(), |(i, _)| i);
            (at..at, false)
        })
        .collect();
    Change { selections, ..after }.some()
}

/// Joins the selected lines into one, or the caret's with the next, with one space where they meet.
pub fn join_lines(text: &Rope, selections: &[(Range<usize>, bool)]) -> Option<Change> {
    let rows = text.lines_len();
    let mut seams: Vec<usize> = selections
        .iter()
        .flat_map(|(r, _)| {
            let (first, last) = rows_of(text, r);
            first..last.max(first + 1)
        })
        .filter(|row| row + 1 < rows)
        .collect();
    seams.sort_unstable();
    seams.dedup();
    let edits: Vec<Edit> = seams
        .iter()
        .map(|&row| {
            let (above, below) = (line(text, row), line(text, row + 1));
            // a blank line between two others goes whole, with the seam after it
            let from = text.line_start_offset(row) + if above.trim().is_empty() { above.len() } else { above.trim_end().len() };
            let to = text.line_start_offset(row + 1) + indent(&below);
            let joins = !above.trim().is_empty() && !below.trim().is_empty();
            Edit::new(from..to, if joins { " " } else { "" })
        })
        .collect();
    let moved = Moved::by(&edits);
    let selections = selections
        .iter()
        .map(|(r, reversed)| {
            if !r.is_empty() {
                return (moved.at(r.start, false)..moved.at(r.end, false), *reversed);
            }
            let row = row_of(text, r.start);
            let at = seams.binary_search(&row).map_or(r.start, |i| edits[i].range.start);
            let at = moved.at(at, false);
            (at..at, false)
        })
        .collect();
    Change { edits, selections }.some()
}

/// Puts a pair round each selection, which stays what it was. None when one of them is a caret.
pub fn surround(selections: &[(Range<usize>, bool)], open: char, close: char) -> Option<Change> {
    if selections.iter().any(|(r, _)| r.is_empty()) {
        return None;
    }
    let mut order: Vec<_> = selections.iter().map(|(r, _)| r.clone()).collect();
    order.sort_by_key(|r| r.start);
    let mut edits: Vec<Edit> = Vec::new();
    for r in order {
        match edits.last_mut() {
            // two that touch: one edit has the end of the first and the start of the second
            Some(before) if before.range.start == r.start => before.text.push(open),
            _ => edits.push(Edit::new(r.start..r.start, open)),
        }
        edits.push(Edit::new(r.end..r.end, close));
    }
    let moved = Moved::by(&edits);
    let selections = selections.iter().map(|(r, reversed)| (moved.at(r.start, true)..moved.at(r.end, false), *reversed)).collect();
    Change { edits, selections }.some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code::language::comments;

    /// A text with its selections in it: `|` is a caret, `<` and `>` are round a selection; the first is
    /// the main one.
    fn marked(source: &str) -> (Rope, Selections) {
        let (mut text, mut selections, mut open) = (String::new(), Vec::new(), None);
        for c in source.chars() {
            match c {
                '|' => selections.push((text.len()..text.len(), false)),
                '<' => open = Some(text.len()),
                '>' => selections.push((open.take().unwrap()..text.len(), false)),
                c => text.push(c),
            }
        }
        (Rope::from_str(&text), selections)
    }

    fn shown(text: &Rope, selections: &Selections) -> String {
        let mut marks: Vec<(usize, u8, char)> = Vec::new();
        for (r, _) in selections {
            if r.is_empty() {
                marks.push((r.start, 1, '|'));
            } else {
                marks.extend([(r.start, 2, '<'), (r.end, 0, '>')]);
            }
        }
        marks.sort_unstable();
        let mut out = text.to_string();
        for (at, _, c) in marks.into_iter().rev() {
            out.insert(at, c);
        }
        out
    }

    fn does(source: &str, act: impl Fn(&Rope, &Selections) -> Option<Change>) -> String {
        let (text, selections) = marked(source);
        let Some(change) = act(&text, &selections) else { return "nothing".into() };
        change.check(&text);
        shown(&change.applied(&text), &change.selections)
    }

    fn comment(language: &str, source: &str) -> String {
        does(source, |t, s| toggle_comment(t, s, comments(language)))
    }

    #[test]
    fn lines_are_commented_in_one_column_and_back() {
        for (language, off, on) in [
            ("rust", "fn a() {\n    x|;\n}\n", "fn a() {\n    // x|;\n}\n"),
            ("rust", "  <a\n\n    b>\nc", "  <// a\n\n  //   b>\nc"),
            ("python", "\tif x:|\r\n\t\ty|\r\n", "\t# if x:|\r\n\t# \ty|\r\n"),
            ("ini", "a=1|", "; a=1|"),
        ] {
            assert_eq!((comment(language, off).as_str(), comment(language, on).as_str()), (on, off), "{language}");
        }
        assert_eq!(comment("css", "  a|b {}\nx"), "  /* a|b {} */\nx");
        assert_eq!(comment("css", "  /* a|b {} */\nx"), "  a|b {}\nx");
        // one that is not commented comments all, and a token without its space goes too
        assert_eq!(comment("rust", "<//a\nb>"), "<// //a\n// b>");
        assert_eq!(comment("rust", "//a|"), "a|");
        assert_eq!((comment("rust", "\n|\n"), comment("text", "a|")), ("nothing".into(), "nothing".into()));
    }

    #[test]
    fn a_block_comment_goes_round_a_selection_and_away_again() {
        let block = |language: &str, source: &str| does(source, |t, s| toggle_block_comment(t, s, comments(language)));
        assert_eq!(block("rust", "a <b c> d"), "a /* <b c> */ d");
        assert_eq!(block("rust", "a /* <b c> */ d"), "a <b c> d");
        assert_eq!(block("rust", "a </* b */> d"), "a <b> d");
        assert_eq!(block("rust", "a /* b| */ d /* e */"), "a b| d /* e */");
        assert_eq!(block("rust", "a| d /* e */"), "a/* | */ d /* e */");
        assert_eq!(block("rust", "a/* | */ d"), "a| d");
        assert_eq!(block("python", "a|\n"), "# a|\n", "a language without one comments the line");
    }

    #[test]
    fn lines_move_over_their_neighbours() {
        let moves = |up: bool, source: &str| does(source, |t, s| move_lines(t, s, up, "\n"));
        assert_eq!(moves(true, "a\nb|b\nc"), "b|b\na\nc");
        assert_eq!(moves(false, "a\nb|b\nc"), "a\nc\nb|b", "the last line has no break");
        assert_eq!(moves(true, "a\nc\nb|b"), "a\nb|b\nc");
        assert_eq!(moves(false, "a|\nb|\nc\nd|\ne"), "c\na|\nb|\ne\nd|");
        assert_eq!(moves(true, "a\n<b\nc\n>d"), "<b\nc\n>a\nd", "the row it ends at the start of stays");
        assert_eq!((moves(true, "a|\nb"), moves(false, "a\nb|")), ("nothing".into(), "nothing".into()));
        let crlf = |t: &Rope, s: &Selections| move_lines(t, s, false, "\r\n");
        assert_eq!(does("a|\r\nb", crlf), "b\r\na|");
    }

    #[test]
    fn lines_are_copied_with_the_carets_above_or_below() {
        let copies = |up: bool, source: &str| does(source, |t, s| duplicate_lines(t, s, up, "\n"));
        assert_eq!(copies(false, "a|b\nc"), "ab\na|b\nc");
        assert_eq!(copies(true, "a|b\nc"), "a|b\nab\nc");
        assert_eq!(copies(false, "<a\nb>"), "a\nb\n<a\nb>");
        assert_eq!(copies(false, "a|\nx\nb|"), "a\na|\nx\nb\nb|");
        assert_eq!(copies(true, "a|\nx\nb|"), "a|\na\nx\nb|\nb");
    }

    #[test]
    fn lines_go_and_the_caret_keeps_its_column() {
        let gone = |source: &str| does(source, delete_lines_of);
        fn delete_lines_of(t: &Rope, s: &Selections) -> Option<Change> {
            delete_lines(t, s)
        }
        assert_eq!(gone("abc\nde|f\nghijk\n"), "abc\ngh|ijk\n");
        assert_eq!(gone("ébc\nde|f\né"), "ébc\né|");
        assert_eq!(gone("abc\nde|f"), "ab|c");
        assert_eq!(gone("abc\r\nde|f"), "ab|c", "with the whole break before it");
        assert_eq!(gone("a<b\nc>d\ne"), "e|");
        assert_eq!(gone("a|\nb\nc|\nd"), "b|\nd|");
        assert_eq!((gone("ab|"), gone("|")), ("|".into(), "nothing".into()));
    }

    #[test]
    fn lines_join_with_one_space() {
        let joins = |source: &str| does(source, |t, s| join_lines(t, s));
        assert_eq!(joins("a|b  \n    c\nd"), "ab| c\nd");
        assert_eq!(joins("<a\n  b\n  c>\nd"), "<a b c>\nd");
        assert_eq!(joins("a|\n\nb"), "a|\nb");
        assert_eq!(joins("a|\nb\nc|\nd"), "a| b\nc| d");
        assert_eq!(joins("a|"), "nothing");
    }

    #[test]
    fn a_pair_goes_round_every_selection() {
        let quoted = |source: &str| does(source, |_, s| surround(s, '(', ')'));
        assert_eq!(quoted("a <b> <c>"), "a (<b>) (<c>)");
        assert_eq!(quoted("a <b> c|"), "nothing");
        assert_eq!(does("<a><b>", |_, s| surround(s, '"', '"')), "\"<a>\"\"<b>\"");
    }

    /// Whatever the text and wherever the carets, a command's edits fit, its selections are places in
    /// the text after it, and those that have a way back go there.
    #[test]
    fn every_command_fits_any_text_and_the_ways_back_are_ways_back() {
        const PIECES: [&str; 9] = ["a", "\n", "é", "  ", "\t", "// ", "/* ", " */", "日本\n"];
        let mut seed = 1u64;
        let mut roll = |n: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % n
        };
        let mut went_back = 0;
        for _ in 0..4000 {
            let text = Rope::from_str(&(0..roll(12)).map(|_| PIECES[roll(9)]).collect::<String>());
            let places: Vec<usize> = (0..=text.len()).filter(|at| text.is_char_boundary(*at)).collect();
            // disjoint, in the text's order, then the main one first
            let mut ends: Vec<usize> = (0..2 * (1 + roll(3))).map(|_| places[roll(places.len())]).collect();
            ends.sort_unstable();
            let mut selections: Selections = ends.chunks(2).map(|c| (c[0]..c[1], false)).collect();
            selections.dedup_by(|b, a| b.0.start <= a.0.end);
            let main = roll(selections.len());
            selections.swap(0, main);
            let c = comments("rust");
            type Command = Box<dyn Fn(&Rope, &Selections) -> Option<Change>>;
            let all: [(&str, Command); 9] = [
                ("comment", Box::new(move |t, s| toggle_comment(t, s, c))),
                ("block", Box::new(move |t, s| toggle_block_comment(t, s, c))),
                ("lines in a block", Box::new(move |t, s| toggle_comment(t, s, comments("css")))),
                ("up", Box::new(|t, s| move_lines(t, s, true, "\n"))),
                ("down", Box::new(|t, s| move_lines(t, s, false, "\n"))),
                ("copy up", Box::new(|t, s| duplicate_lines(t, s, true, "\n"))),
                ("copy down", Box::new(|t, s| duplicate_lines(t, s, false, "\n"))),
                ("delete", Box::new(|t, s| delete_lines(t, s))),
                ("join", Box::new(|t, s| join_lines(t, s))),
            ];
            let after: Vec<Option<(Rope, Selections)>> = all
                .iter()
                .map(|(name, act)| {
                    let change = act(&text, &selections)?;
                    change.check(&text);
                    let new = change.applied(&text);
                    for (r, _) in &change.selections {
                        assert!(
                            r.start <= r.end && r.end <= new.len() && new.is_char_boundary(r.start) && new.is_char_boundary(r.end),
                            "{name}: {r:?} in {:?} from {:?} {selections:?}",
                            new.to_string(),
                            text.to_string()
                        );
                    }
                    Some((new, change.selections))
                })
                .collect();
            // down and up again; a selection that ended behind its last line's break may have none there
            if let (Some((moved, there)), [(r, _)]) = (&after[4], selections.as_slice())
                && (r.is_empty() || text.line_start_offset(row_of(&text, r.end)) != r.end)
            {
                let back = move_lines(moved, there, true, "\n").expect("there is a line above now");
                assert_eq!(back.applied(moved).to_string(), text.to_string());
                went_back += 1;
            }
            // both copies are the same text
            assert_eq!(after[5].as_ref().map(|a| a.0.to_string()), after[6].as_ref().map(|a| a.0.to_string()));
        }
        assert!(went_back > 500, "{went_back}");
    }
}
