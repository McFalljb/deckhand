//! Selecting with the pointer (src/term_view.odin): cells, words or lines, as many clicks as the
//! press had. The ends a drag extends from are tracked by the terminal, so they stay on their text
//! while output scrolls it.

use ghostty_sys::{Point, PointSpace, Terminal, TrackedCell, Wide};

/// What ends a word besides blanks (Ghostty's selection-word-chars).
const WORD_BREAKS: &str = "'\"│`|:;,()[]{}<>$";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Cell,
    Word,
    Line,
}

impl Unit {
    pub fn of_clicks(clicks: usize) -> Self {
        match clicks {
            0 | 1 => Unit::Cell,
            2 => Unit::Word,
            _ => Unit::Line,
        }
    }
}

/// A selection being dragged. Give it back with [`Drag::end`].
#[derive(Debug)]
pub struct Drag {
    unit: Unit,
    /// what the press selected: its first and last cell (for cells, both the press)
    first: TrackedCell,
    last: TrackedCell,
}

impl Drag {
    /// A press at viewport cell `at`. With `extend`, the selection there is keeps its start.
    pub fn begin(t: &mut Terminal, at: Point, unit: Unit, extend: bool) -> Option<Self> {
        let cell = t.convert(PointSpace::Viewport, at, PointSpace::Screen)?;
        let anchor = t.selection().filter(|_| extend && unit == Unit::Cell).map(|(start, _)| start);
        let (first, last) = anchor.map_or_else(|| span(t, cell, unit), |a| (a, a));
        let tracked = t.track(PointSpace::Screen, first)?;
        let Some(last_tracked) = t.track(PointSpace::Screen, last) else {
            t.untrack(tracked);
            return None;
        };
        if anchor.is_some() {
            t.select(first, cell);
        } else if unit == Unit::Cell {
            t.clear_selection(); // a click selects nothing
        } else {
            t.select(first, last);
        }
        Some(Self { unit, first: tracked, last: last_tracked })
    }

    /// The pointer is over viewport cell `at`. False: nothing changed (or what the drag began on has
    /// left the scrollback).
    pub fn move_to(&self, t: &mut Terminal, at: Point) -> bool {
        let Some(cell) = t.convert(PointSpace::Viewport, at, PointSpace::Screen) else { return false };
        let (Some(first), Some(last)) = (t.tracked(&self.first, PointSpace::Screen), t.tracked(&self.last, PointSpace::Screen)) else { return false };
        let (lo, hi) = span(t, cell, self.unit);
        if self.unit == Unit::Cell && cell == first && t.selection().is_none() {
            return false; // not moved off the cell yet
        }
        // from the far end of what the press selected
        let ends = if lo < first { (last, lo) } else { (first, hi.max(last)) };
        if t.selection() == Some(ends) {
            return false;
        }
        t.select(ends.0, ends.1)
    }

    pub fn end(self, t: &mut Terminal) {
        t.untrack(self.first);
        t.untrack(self.last);
    }
}

/// The first and last cell of the unit around a screen cell.
fn span(t: &Terminal, at: Point, unit: Unit) -> (Point, Point) {
    match unit {
        Unit::Cell => (at, at),
        Unit::Line => (Point::new(0, at.y), Point::new(t.cols().saturating_sub(1), at.y)),
        Unit::Word => word(t, at),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Blank,
    Break,
    Word,
    /// a wide character's second cell: whatever the character before it is
    Tail,
}

/// The word around a screen cell on its row, or the run of blanks, or the one character that ends
/// words.
fn word(t: &Terminal, at: Point) -> (Point, Point) {
    let class = |x: u16| match t.cell(PointSpace::Screen, Point::new(x, at.y)) {
        None => Class::Blank,
        Some(c) if c.wide() == Wide::SpacerTail => Class::Tail,
        Some(c) => match c.codepoint() {
            None | Some(' ' | '\t') => Class::Blank,
            Some(c) if WORD_BREAKS.contains(c) => Class::Break,
            Some(_) => Class::Word,
        },
    };
    let row: Vec<Class> = (0..t.cols()).map(class).collect();
    let mut x = usize::from(at.x).min(row.len().saturating_sub(1));
    while x > 0 && row[x] == Class::Tail {
        x -= 1;
    }
    let kind = row.get(x).copied().unwrap_or(Class::Blank);
    let same = |c: Class| if c == Class::Tail { kind != Class::Blank } else { c == kind };
    let (mut lo, mut hi) = (x, x);
    if kind == Class::Break {
        hi += usize::from(row.get(x + 1) == Some(&Class::Tail));
    } else {
        while lo > 0 && same(row[lo - 1]) {
            lo -= 1;
        }
        // a break character's second cell is not this word's
        while row[lo] == Class::Tail {
            lo += 1;
        }
        while hi + 1 < row.len() && same(row[hi + 1]) {
            hi += 1;
        }
    }
    (Point::new(lo as u16, at.y), Point::new(hi as u16, at.y))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn term(text: &str) -> Terminal {
        let mut t = Terminal::new(30, 4).unwrap();
        t.set_scrollback_max(1 << 20);
        t.write(text.as_bytes());
        t
    }

    fn drag(t: &mut Terminal, unit: Unit, from: (u16, u32), to: &[(u16, u32)]) -> String {
        t.clear_selection();
        let d = Drag::begin(t, Point::new(from.0, from.1), unit, false).unwrap();
        for (x, y) in to {
            d.move_to(t, Point::new(*x, *y));
        }
        d.end(t);
        t.selection_text()
    }

    #[test]
    fn words() {
        let t = &mut term("foo.bar/baz (日本語) a  b$x\r\n\"q\" 日│本");
        for (at, want) in [
            ((0, 0), "foo.bar/baz"),
            ((10, 0), "foo.bar/baz"),
            ((12, 0), "("),
            ((13, 0), "日本語"),
            ((14, 0), "日本語"),
            ((18, 0), "日本語"),
            ((19, 0), ")"),
            ((21, 0), "a"),
            ((25, 0), "$"),
            ((1, 1), "q"),
            ((4, 1), "日"),
            ((7, 1), "本"),
        ] {
            assert_eq!(drag(t, Unit::Word, at, &[]), want, "at {at:?}");
        }
        // blanks are one run
        t.clear_selection();
        Drag::begin(t, Point::new(22, 0), Unit::Word, false).unwrap().end(t);
        assert_eq!(t.selection(), Some((Point::new(22, 0), Point::new(23, 0))));
    }

    #[test]
    fn drags() {
        let t = &mut term("one two three\r\nfour five six\r\nseven");
        assert_eq!(drag(t, Unit::Cell, (4, 0), &[]), "", "a click selects nothing");
        assert_eq!(drag(t, Unit::Cell, (4, 0), &[(4, 0)]), "");
        assert_eq!(drag(t, Unit::Cell, (4, 0), &[(6, 0)]), "two");
        assert_eq!(drag(t, Unit::Cell, (4, 0), &[(6, 0), (4, 0)]), "t", "back on the first cell");
        assert_eq!(drag(t, Unit::Cell, (6, 0), &[(4, 0)]), "two", "backwards");
        assert_eq!(drag(t, Unit::Cell, (8, 0), &[(3, 1)]), "three\nfour");
        // words and lines grow by words and lines, and keep the first one either way
        assert_eq!(drag(t, Unit::Word, (5, 0), &[(9, 0)]), "two three");
        assert_eq!(drag(t, Unit::Word, (5, 0), &[(9, 0), (1, 0)]), "one two");
        assert_eq!(drag(t, Unit::Word, (6, 1), &[(9, 0)]), "three\nfour five");
        assert_eq!(drag(t, Unit::Line, (6, 1), &[]), "four five six");
        assert_eq!(drag(t, Unit::Line, (6, 1), &[(0, 2)]), "four five six\nseven");
        assert_eq!(drag(t, Unit::Line, (6, 1), &[(0, 2), (3, 0)]), "one two three\nfour five six");
    }

    #[test]
    fn shift_extends() {
        let t = &mut term("one two three");
        assert_eq!(drag(t, Unit::Cell, (4, 0), &[(6, 0)]), "two");
        Drag::begin(t, Point::new(12, 0), Unit::Cell, true).unwrap().end(t);
        assert_eq!(t.selection_text(), "two three");
        Drag::begin(t, Point::new(0, 0), Unit::Cell, true).unwrap().end(t);
        assert_eq!(t.selection_text(), "one t");
        t.clear_selection();
        Drag::begin(t, Point::new(0, 0), Unit::Cell, true).unwrap().end(t);
        assert_eq!(t.selection(), None, "nothing to extend: a click");
    }

    #[test]
    fn a_drag_stays_on_its_text() {
        let t = &mut term("one two three");
        let d = Drag::begin(t, Point::new(4, 0), Unit::Word, false).unwrap();
        t.write(b"\r\na\r\nb\r\nc\r\nd\r\ne");
        t.scroll_to_top();
        d.move_to(t, Point::new(10, 0));
        assert_eq!(t.selection_text(), "two three");
        d.end(t);
    }
}
