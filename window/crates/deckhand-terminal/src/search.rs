//! Finding text in a terminal's scrollback and screen (src/term_search.odin): plain text in any or
//! exact case, or a regular expression. A soft-wrapped line is searched as one line, and a match is
//! mapped back to the cells it covers. The text is read once per change of the terminal, and while
//! output streams at most every [`THROTTLE`], so typing in the find bar never reads it again.

use std::ops::Range;
use std::time::{Duration, Instant};

use ghostty_sys::{Point, PointSpace, Screen, Terminal};
use regex::{Regex, RegexBuilder};

/// Matches kept, the newest.
pub const MAX_MATCHES: usize = 10_000;
/// Rows searched, the newest.
const MAX_ROWS: usize = 50_000;
/// Output while the bar is open is searched again at most this often.
pub const THROTTLE: Duration = Duration::from_millis(250);

/// Cells of a match, in screen rows (0: the top of the scrollback). `end_col` is not included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    pub start_row: u32,
    pub start_col: u16,
    pub end_row: u32,
    pub end_col: u16,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub case_sensitive: bool,
    pub regex: bool,
}

/// What the searched text was read from.
#[derive(Clone, Copy, PartialEq)]
struct Content {
    generation: u64,
    total_rows: usize,
    cols: u16,
    rows: u16,
    screen: Screen,
}

struct RowSpan {
    row: u32,
    /// the row's bytes in the text, without the newline after a row that does not wrap
    bytes: Range<usize>,
}

#[derive(Default)]
pub struct Search {
    query: Query,
    /// the query the matches are for
    searched: Option<Query>,
    matches: Vec<Match>,
    current: Option<usize>,
    capped: bool,
    error: Option<&'static str>,
    text: String,
    spans: Vec<RowSpan>,
    content: Option<Content>,
    read_at: Option<Instant>,
    pending: bool,
    reads: usize,
    limit: Option<usize>,
}

/// When the matches may be brought up to date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refresh {
    /// the user asked: now
    Now,
    /// output arrived: at most every [`THROTTLE`]
    Output,
}

impl Search {
    pub fn query(&self) -> &Query {
        &self.query
    }

    pub fn matches(&self) -> &[Match] {
        &self.matches
    }

    /// The current match's index.
    pub fn current(&self) -> Option<usize> {
        self.current
    }

    /// There are more, older matches than are kept.
    pub fn capped(&self) -> bool {
        self.capped
    }

    /// Why the query can't be searched for.
    pub fn error(&self) -> Option<&'static str> {
        self.error
    }

    /// Output has not been searched yet (it came within [`THROTTLE`]): when it may be.
    pub fn due(&self) -> Option<Instant> {
        self.read_at.filter(|_| self.pending).map(|at| at + THROTTLE)
    }

    /// How often the terminal's text was read.
    pub fn reads(&self) -> usize {
        self.reads
    }

    /// The terminal is another one now.
    pub fn invalidate(&mut self) {
        self.content = None;
        self.searched = None;
    }

    /// Searches for `query`, picking the newest match at or above the viewport's end.
    pub fn set_query(&mut self, query: Query, t: &Terminal, generation: u64, now: Instant) {
        self.query = query;
        self.refresh(t, generation, Refresh::Now, now);
    }

    /// Brings the matches up to date. After output the current match stays the nearest to what it was.
    /// `now` is the clock [`Search::due`] is on.
    pub fn refresh(&mut self, t: &Terminal, generation: u64, when: Refresh, now: Instant) {
        if self.query.text.is_empty() {
            self.matches.clear();
            (self.searched, self.current, self.capped, self.error, self.pending) = (None, None, false, None, false);
            return;
        }
        let content = Content { generation, total_rows: t.total_rows(), cols: t.cols(), rows: t.rows(), screen: t.active_screen() };
        let new_query = self.searched.as_ref() != Some(&self.query);
        let stale = self.content != Some(content);
        self.pending = false;
        if !stale && !new_query {
            return;
        }
        if stale {
            let recent = self.read_at.is_some_and(|at| now.saturating_duration_since(at) < THROTTLE);
            if when == Refresh::Output && !new_query && self.content.is_some() && recent {
                self.pending = true;
                return;
            }
            self.read(t);
            self.read_at = Some(now);
            self.content = Some(content);
        }
        let before = self.current.and_then(|i| self.matches.get(i)).copied().filter(|_| !new_query);
        self.searched = Some(self.query.clone());
        let ranges = self.find(self.limit.unwrap_or(MAX_MATCHES));
        self.matches = self.to_cells(t, &ranges);
        self.current = if self.matches.is_empty() {
            None
        } else if let Some(b) = before {
            let after = self.matches.iter().position(|m| (m.start_row, m.start_col) >= (b.start_row, b.start_col));
            Some(after.unwrap_or(self.matches.len() - 1))
        } else {
            let bar = t.scrollbar();
            let shown = self.matches.iter().rposition(|m| u64::from(m.start_row) < bar.offset + bar.len);
            Some(shown.unwrap_or(self.matches.len() - 1))
        };
    }

    /// Goes to the next (newer) or the previous match, around the ends, and shows it.
    pub fn step(&mut self, t: &mut Terminal, generation: u64, forward: bool, now: Instant) {
        self.refresh(t, generation, Refresh::Now, now);
        let n = self.matches.len();
        if n == 0 {
            return;
        }
        self.current = Some(match (self.current, forward) {
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
            (None, true) => 0,
            (None, false) => n - 1,
        });
        self.reveal(t);
    }

    /// Scrolls the current match into view, away from the edges (the find bar covers the top).
    pub fn reveal(&self, t: &mut Terminal) {
        let Some(m) = self.current.and_then(|i| self.matches.get(i)) else { return };
        let bar = t.scrollbar();
        if bar.len == 0 {
            return;
        }
        let margin = 3.min(bar.len / 3);
        let (start, end) = (u64::from(m.start_row), u64::from(m.end_row));
        let above_end = end + margin < bar.offset + bar.len;
        if above_end && (start >= bar.offset + margin || (bar.offset == 0 && start < bar.len)) {
            return;
        }
        t.scroll_to_row(start.saturating_sub(bar.len / 2) as usize);
    }

    /// The matches with a cell in screen rows `rows`, with their indices.
    pub fn visible(&self, rows: Range<u64>) -> impl Iterator<Item = (usize, &Match)> {
        let first = self.matches.partition_point(|m| u64::from(m.end_row) < rows.start);
        self.matches.iter().enumerate().skip(first).take_while(move |(_, m)| u64::from(m.start_row) < rows.end)
    }

    fn read(&mut self, t: &Terminal) {
        self.text.clear();
        self.spans.clear();
        self.reads += 1;
        let raw = String::from_utf8(t.plain_text().unwrap_or_default()).unwrap_or_default();
        let total = raw.split('\n').count().min(t.total_rows());
        self.text.reserve(raw.len());
        for (y, line) in raw.split('\n').take(total).enumerate().skip(total.saturating_sub(MAX_ROWS)) {
            let wraps = !line.is_empty() && t.cell(PointSpace::Screen, Point::new(0, y as u32)).is_some_and(|c| c.row_wraps());
            let start = self.text.len();
            self.text.push_str(if wraps { line } else { line.trim_end_matches(' ') });
            self.spans.push(RowSpan { row: y as u32, bytes: start..self.text.len() });
            if !wraps && y + 1 < total {
                self.text.push('\n');
            }
        }
    }

    /// Byte ranges of the newest `limit` matches, oldest first.
    fn find(&mut self, limit: usize) -> Vec<Range<usize>> {
        self.error = None;
        self.capped = false;
        let q = &self.query;
        let matcher = if q.regex {
            // `^` and `$` are a line's
            match RegexBuilder::new(&q.text).multi_line(true).case_insensitive(!q.case_sensitive).build() {
                Ok(re) => Matcher::Regex(re),
                Err(_) => {
                    self.error = Some("bad pattern");
                    return Vec::new();
                }
            }
        } else if q.case_sensitive {
            Matcher::Exact(&q.text)
        } else {
            Matcher::any_case(&q.text)
        };
        let mut found = Vec::new();
        let mut line_matches = Vec::new();
        let across_lines = q.regex && (q.text.contains("\\n") || q.text.contains("\\r") || q.text.contains(['\n', '\r']));
        if across_lines {
            matcher.find(&self.text, 0, &mut found);
            self.capped = found.len() > limit;
            found.drain(..found.len().saturating_sub(limit));
            return found;
        }
        // from the newest line up, so the limit keeps what is nearest
        let mut end = self.text.len();
        'lines: loop {
            let start = self.text[..end].rfind('\n').map_or(0, |i| i + 1);
            line_matches.clear();
            matcher.find(&self.text[start..end], start, &mut line_matches);
            for m in line_matches.drain(..).rev() {
                if found.len() == limit {
                    self.capped = true;
                    break 'lines;
                }
                found.push(m);
            }
            if start == 0 {
                break;
            }
            end = start - 1;
        }
        found.reverse();
        found
    }

    fn to_cells(&self, t: &Terminal, ranges: &[Range<usize>]) -> Vec<Match> {
        let cols = t.cols();
        let mut out = Vec::with_capacity(ranges.len());
        // matches come in row order: one row's cells serve all of its matches
        let mut rows = [CellMap::default(), CellMap::default()];
        for r in ranges {
            let first = self.spans.partition_point(|s| s.bytes.end <= r.start);
            let last = self.spans.partition_point(|s| s.bytes.start < r.end);
            // a match that ends on newlines ends with the last row that has text
            let Some(last) = (first..last).rev().find(|i| !self.spans[*i].bytes.is_empty()) else { continue };
            let (a, b) = (&self.spans[first], &self.spans[last]);
            rows[0].read(t, a.row, cols);
            let start_col = rows[0].col_at(r.start.saturating_sub(a.bytes.start));
            let end_cells = if b.row == a.row {
                &rows[0]
            } else {
                rows[1].read(t, b.row, cols);
                &rows[1]
            };
            let mut end_col = end_cells.col_after(r.end.min(b.bytes.end) - b.bytes.start).min(cols);
            if a.row == b.row {
                end_col = end_col.max(start_col + 1).min(cols);
            }
            out.push(Match { start_row: a.row, start_col, end_row: b.row, end_col });
        }
        out
    }

    #[cfg(test)]
    pub(crate) fn set_limit(&mut self, limit: usize) {
        self.limit = Some(limit);
    }
}

/// One character's lower case. (Where that is more than one character, İ, its first: a match is
/// compared character by character.)
fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

enum Matcher<'a> {
    Exact(&'a str),
    /// the query in lower case, and for each length of a part of it that matched, the longest shorter
    /// one that then did too (Knuth, Morris and Pratt): no character of a line is looked at again
    AnyCase(Vec<char>, Vec<usize>),
    Regex(Regex),
}

/// With `k` characters of `q` matched, how many are after `c` too.
fn matched(q: &[char], back: &[usize], mut k: usize, c: char) -> usize {
    while k > 0 && q[k] != c {
        #[cfg(test)]
        tests::BACK.set(tests::BACK.get() + 1);
        k = back[k - 1];
    }
    k + usize::from(q[k] == c)
}

impl Matcher<'_> {
    fn any_case(query: &str) -> Self {
        let q: Vec<char> = query.chars().map(lower).collect();
        let mut back = vec![0; q.len()];
        for i in 1..q.len() {
            back[i] = matched(&q, &back, back[i - 1], q[i]);
        }
        Matcher::AnyCase(q, back)
    }

    /// The matches in `line`, none overlapping, as ranges `base` further on. Empty ones are none.
    fn find(&self, line: &str, base: usize, out: &mut Vec<Range<usize>>) {
        let mut add = |r: Range<usize>| {
            if !r.is_empty() {
                out.push(base + r.start..base + r.end);
            }
        };
        match self {
            Matcher::Exact(q) => line.match_indices(q).for_each(|(i, m)| add(i..i + m.len())),
            Matcher::Regex(re) => re.find_iter(line).for_each(|m| add(m.range())),
            Matcher::AnyCase(q, _) if q.is_empty() => {}
            Matcher::AnyCase(q, back) => {
                let mut k = 0;
                for (i, c) in line.char_indices() {
                    k = matched(q, back, k, lower(c));
                    if k == q.len() {
                        k = 0; // the next one starts after it
                        let end = i + c.len_utf8();
                        // as many characters back; they may be longer or shorter than the query's
                        let start = line[..end].char_indices().rev().nth(q.len() - 1).map_or(0, |(i, _)| i);
                        add(start..end);
                    }
                }
            }
        }
    }
}

/// Which cell each byte of a row's text is in.
#[derive(Default)]
struct CellMap {
    row: Option<u32>,
    /// for each cell with text: its first byte, its column, how many columns it takes
    cells: Vec<(usize, u16, u16)>,
}

impl CellMap {
    fn read(&mut self, t: &Terminal, row: u32, cols: u16) {
        if self.row == Some(row) {
            return;
        }
        self.row = Some(row);
        self.cells.clear();
        let (mut at, mut text) = (0, String::new());
        for x in 0..cols {
            let Some(cell) = t.cell(PointSpace::Screen, Point::new(x, row)) else { break };
            if cell.wide().is_spacer() {
                continue;
            }
            self.cells.push((at, x, if cell.wide() == ghostty_sys::Wide::Wide { 2 } else { 1 }));
            text.clear();
            cell.push_grapheme(&mut text);
            at += text.len().max(1); // an empty cell is written as a space
        }
    }

    /// The column of the cell byte `at` is in.
    fn col_at(&self, at: usize) -> u16 {
        let i = self.cells.partition_point(|c| c.0 <= at);
        self.cells.get(i.saturating_sub(1)).map_or(0, |c| c.1)
    }

    /// The column after the cell the byte before `end` is in.
    fn col_after(&self, end: usize) -> u16 {
        let i = self.cells.partition_point(|c| c.0 < end);
        self.cells.get(i.saturating_sub(1)).map_or(1, |c| c.1 + c.2)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    thread_local! {
        /// How often [`matched`] went back in the query.
        pub static BACK: Cell<usize> = const { Cell::new(0) };
    }

    /// A clock that has nothing to do with the machine's.
    fn clock() -> Instant {
        Instant::now() + Duration::from_secs(3600)
    }

    fn term(cols: u16, rows: u16, text: &str) -> Terminal {
        let mut t = Terminal::new(cols, rows).unwrap();
        crate::snapshot::limits(&mut t);
        t.set_dec_mode(2027, true);
        t.write(text.as_bytes());
        t
    }

    fn query(text: &str, case_sensitive: bool, regex: bool) -> Query {
        Query { text: text.into(), case_sensitive, regex }
    }

    fn m(start_row: u32, start_col: u16, end_row: u32, end_col: u16) -> Match {
        Match { start_row, start_col, end_row, end_col }
    }

    #[test]
    fn matches_are_exact_cells() {
        let now = clock();
        const ERRS: &str = "err42 warn7 ERR99\r\nok";
        const ANCHORS: &str = "foofoo\r\nfoo bar\r\nabab ab";
        // İ and Ⱥ change length in lower case, in opposite directions
        const SHIFT: &str = "\u{130} AB \u{23a} ALPHA";
        // wide characters, then a line wrapped at 12 columns
        const WIDE: &str = "\r\n你好 abc\r\n1234567890abcdef";
        const CLUSTER: &str = "👩‍👩‍👧 e\u{301}x mom";
        type Case<'a> = (&'a str, u16, bool, bool, &'a str, &'a [Match]);
        let cases: &[Case] = &[
            (ERRS, 40, true, false, "err[0-9]+", &[m(0, 0, 0, 5), m(0, 12, 0, 17)]),
            (ERRS, 40, true, true, "err[0-9]+", &[m(0, 0, 0, 5)]),
            (ERRS, 40, true, true, "z*", &[]), // empty matches are none
            (ERRS, 40, true, false, "99\\nok", &[m(0, 15, 1, 2)]),
            (ERRS, 40, false, false, "err42 warn7", &[m(0, 0, 0, 11)]),
            (ANCHORS, 40, true, false, "^foo", &[m(0, 0, 0, 3), m(1, 0, 1, 3)]),
            (ANCHORS, 40, true, false, "\\bab", &[m(2, 0, 2, 2), m(2, 5, 2, 7)]),
            (ANCHORS, 40, true, false, "foo$", &[m(0, 3, 0, 6)]),
            (SHIFT, 40, false, false, "ab", &[m(0, 2, 0, 4)]),
            (SHIFT, 40, false, false, "alpha", &[m(0, 7, 0, 12)]),
            (WIDE, 12, false, false, "好", &[m(1, 2, 1, 4)]),
            (WIDE, 12, false, false, "abc", &[m(1, 5, 1, 8), m(2, 10, 3, 1)]),
            (WIDE, 12, false, false, "90abcd", &[m(2, 8, 3, 2)]),
            (CLUSTER, 40, false, false, "mom", &[m(0, 6, 0, 9)]),
            (CLUSTER, 40, false, false, "\u{301}x", &[m(0, 3, 0, 5)]), // a whole cell for part of its grapheme
        ];
        for (screen, cols, regex, case, q, want) in cases {
            let t = term(*cols, 6, screen);
            let mut s = Search::default();
            s.set_query(query(q, *case, *regex), &t, 1, now);
            assert_eq!(s.matches(), *want, "{q:?} (case {case}) in {screen:?}");
            assert_eq!(s.error(), None);
        }
        let mut s = Search::default();
        s.set_query(query("[unclosed", true, true), &term(40, 5, ERRS), 1, now);
        assert_eq!((s.error(), s.matches().len(), s.current()), (Some("bad pattern"), 0, None));
    }

    /// Plain search finds what the library's own search finds, wherever both are defined (ASCII).
    #[test]
    fn agrees_with_the_library() {
        let now = clock();
        let mut text = String::new();
        for i in 0..200 {
            text.push_str(&format!("\x1b[3{}m{} needle{} {}\x1b[0m\r\n", i % 8, "x".repeat(i % 37), i % 7, "Needle ".repeat(i % 3)));
        }
        let mut t = term(30, 8, &text);
        for q in ["needle", "needle3", "x needle", "dle ", "zzz"] {
            let mut s = Search::default();
            s.set_query(query(q, false, false), &t, 1, now);
            let mut native: Vec<Match> = t.native_search(q).unwrap().iter().map(|n| m(n.start.y, n.start.x, n.end.y, n.end.x + 1)).collect();
            native.sort_by_key(|m| (m.start_row, m.start_col));
            assert_eq!(s.matches(), native, "{q}");
            assert_eq!(native.is_empty(), q == "zzz");
        }
    }

    #[test]
    fn steps_around_and_scrolls() {
        let now = clock();
        let mut t = Terminal::new(40, 5).unwrap();
        crate::snapshot::limits(&mut t);
        for i in 0..30 {
            t.write(format!("row {i:02} {}\r\n", if [2, 12, 28].contains(&i) { "needle here" } else { "filler" }).as_bytes());
        }
        let mut s = Search::default();
        s.set_query(query("needle", false, false), &t, 1, now);
        assert_eq!((s.matches().len(), s.current()), (3, Some(2)), "the newest in view");
        for (forward, want, row) in [(false, 1, 12), (false, 0, 2), (false, 2, 28), (true, 0, 2), (true, 1, 12)] {
            s.step(&mut t, 1, forward, now);
            assert_eq!(s.current(), Some(want));
            let bar = t.scrollbar();
            assert!((bar.offset..bar.offset + bar.len).contains(&row), "row {row} in {bar:?}");
            assert_eq!(s.visible(bar.offset..bar.offset + bar.len).map(|(i, _)| i).collect::<Vec<_>>(), [want]);
        }
        assert_eq!(s.reads(), 1, "stepping reads nothing again");
    }

    #[test]
    fn reads_once_a_change_and_throttles_output() {
        let now = clock();
        let mut t = term(40, 5, "");
        let mut s = Search::default();
        for i in 0..5 {
            t.write(format!("line {i}\r\n").as_bytes());
            s.refresh(&t, i, Refresh::Output, now);
        }
        assert_eq!((s.reads(), s.due()), (0, None), "an empty query reads nothing");
        s.set_query(query("line", false, false), &t, 5, now);
        s.set_query(query("LINE", true, false), &t, 5, now);
        assert_eq!((s.reads(), s.matches().len(), s.current()), (1, 0, None));
        s.set_query(query("line", false, false), &t, 5, now);
        assert_eq!((s.reads(), s.matches().len()), (1, 5));
        for i in 5..10 {
            t.write(format!("line {i}\r\n").as_bytes());
            s.refresh(&t, 1 + i, Refresh::Output, now);
        }
        assert_eq!((s.reads(), s.matches().len()), (1, 5));
        // on the caller's clock, wherever that is
        assert_eq!(s.due(), Some(now + THROTTLE));
        let now = now + THROTTLE;
        s.refresh(&t, 11, Refresh::Output, now);
        assert_eq!((s.reads(), s.matches().len(), s.due(), s.current()), (2, 10, None, Some(4)), "the current match stays");
        t.write(b"a token\r\n");
        s.set_query(query("token", false, false), &t, 12, now);
        assert_eq!((s.reads(), s.matches().len()), (3, 1), "the user's change does not wait");
        s.set_query(query("", false, false), &t, 12, now);
        assert_eq!((s.matches().len(), s.current()), (0, None));
    }

    #[test]
    fn the_limit_keeps_the_newest() {
        let now = clock();
        let mut text = String::new();
        for i in 0..20 {
            text.push_str(&format!("row {i:02} hit\r\n"));
        }
        let t = term(100, 5, &text);
        for regex in [false, true] {
            let mut s = Search::default();
            s.set_limit(5);
            s.set_query(query(if regex { "h[a-z]+" } else { "hit" }, false, regex), &t, 1, now);
            assert!(s.capped());
            assert_eq!(s.matches().iter().map(|m| m.start_row).collect::<Vec<_>>(), [15, 16, 17, 18, 19]);
        }
        let t = term(100, 5, &vec!["a".repeat(100); 110].join("\r\n"));
        let mut s = Search::default();
        s.set_query(query("a", false, false), &t, 1, now);
        assert_eq!((s.capped(), s.matches().len(), s.matches()[0].start_row), (true, MAX_MATCHES, 10));
    }

    fn found(line: &str, q: &str) -> Vec<Range<usize>> {
        let mut out = Vec::new();
        Matcher::any_case(q).find(line, 0, &mut out);
        out
    }

    /// Every short line of three letters, one that changes its length in lower case, against looking
    /// for each query at each place.
    #[test]
    fn any_case_finds_what_looking_everywhere_finds() {
        let words = |n: usize| (0..4usize.pow(n as u32)).map(move |i| (0..n).map(|d| ['a', 'A', 'b', '\u{130}'][i / 4usize.pow(d as u32) % 4]).collect::<String>());
        let mut matches = 0;
        for q in (1..=4).flat_map(words) {
            let low: Vec<char> = q.chars().map(lower).collect();
            for line in (0..=5).flat_map(words) {
                let chars: Vec<(usize, char)> = line.char_indices().collect();
                let (mut want, mut i) = (Vec::new(), 0);
                while i + low.len() <= chars.len() {
                    if chars[i..i + low.len()].iter().zip(&low).all(|((_, a), b)| lower(*a) == *b) {
                        let end = chars.get(i + low.len()).map_or(line.len(), |c| c.0);
                        want.push(chars[i].0..end);
                        i += low.len();
                    } else {
                        i += 1;
                    }
                }
                matches += want.len();
                assert_eq!(found(&line, &q), want, "{q:?} in {line:?}");
            }
        }
        assert!(matches > 10_000, "{matches}");
    }

    /// A query that nearly matches everywhere takes no longer than any other: it goes back once for a
    /// character at most, in the line and in the query itself.
    #[test]
    fn a_long_near_match_is_linear() {
        let (line, q) = ("a".repeat(100_000), "a".repeat(5_000) + "b");
        BACK.set(0);
        assert!(found(&line, &q).is_empty());
        let back = BACK.get();
        assert!((95_000..=line.len() + q.len()).contains(&back), "{back}");
        assert_eq!(found(&(line + "B"), &q).first(), Some(&(95_000..100_001)));
    }
}
