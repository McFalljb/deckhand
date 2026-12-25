//! Where a reply is cut, and how whoever reads it goes on. A place in a reply is a path into it: `[3, 7]` is before the eighth
//! row of its fourth field, and everything before that was shown.
//!
//! **A row is whole.** Only one that doesn't fit a page by itself is cut within. A long text is cut between its lines, and a
//! line only if it is longer than a page.
//!
//! **Where one goes on has to be said for a reply that is made anew,** and may be another by then. So a cursor says what was
//! shown last: a row by its first field, or else how many rows or lines there were and a hash of them. If that isn't there any
//! more, whoever asks begins anew, and hears so. **No word of somebody else's is in a cursor,** which stands in a line of
//! Deckhand's: what they wrote is there as its hash.
//!
//! | Cursor | Goes on |
//! |---|---|
//! | `agents` | with this field |
//! | `tabs:tab_12` | behind this row |
//! | `files:=5b4a392817` | behind the row whose first field, a file's name say, has this hash |
//! | `mail:mail_7,text:80%1f2e3d4c5b` | in the text of this row, behind 80 lines |
//! | `rows:40%9a8b7c6d5e` | behind 40 rows that have no id |
//! | `text:2+4096%5b4a392817` | within the third line, behind 4096 bytes of it |

use super::data::{Data, Field, Name, Part};

pub type Place = Vec<usize>;

/// So many parts it has: fields, rows, lines.
fn parts(data: &Data) -> usize {
    match data {
        Data::Record(fields) => fields.len(),
        Data::List(items) => items.len(),
        Data::Text(_, text) | Data::Json(_, text) => text.split_inclusive('\n').count(),
        _ => 0,
    }
}
fn inside(data: &Data, at: usize) -> Option<&Data> {
    match data {
        Data::Record(fields) => fields.get(at).map(|field| &field.value),
        Data::List(items) => items.get(at),
        _ => None,
    }
}

/// What stands between two places. `to`: `None` for the end.
pub fn between(data: &Data, from: &[usize], to: Option<&[usize]>) -> Data {
    let start = from.first().copied().unwrap_or(0);
    let (end, within) = to.map_or((usize::MAX, false), |to| (to[0], to.len() > 1));
    // (the last one, if it is cut within, counts too)
    let these = start..end.saturating_add(usize::from(within));
    let of = |i: usize, one: &Data| {
        let from = if i == start { from.get(1..).unwrap_or(&[]) } else { &[] };
        let to = to.filter(|_| within && i == end).map(|to| &to[1..]);
        if from.is_empty() && to.is_none() { one.clone() } else { between(one, from, to) }
    };
    let part = |data: Data, of: usize, within: bool| {
        let part = Part { from: start + 1, to: these.end.min(of), of, within };
        // (nor is it whole if only a part of its first or its last row is there)
        let whole = (part.from, part.to, within) == (1, of, false) && from.len() < 2 && to.is_none_or(|to| to.len() < 2);
        if whole { data } else { Data::Part(Box::new(data), part) }
    };
    match data {
        Data::Record(fields) => Data::Record(fields.iter().enumerate().skip(start).take(these.len()).map(|(i, field)| Field { value: of(i, &field.value), ..field.clone() }).collect()),
        Data::List(items) => {
            let mut there: Vec<_> = items.iter().enumerate().skip(start).take(these.len()).map(|(i, item)| of(i, item)).collect();
            // (a row that goes on says again which one it is)
            if let (true, Some(Data::Record(row)), Some(Data::Record(rest))) = (from.get(1).is_some_and(|field| *field > 0), items.get(start), there.first_mut()) {
                rest.splice(..0, row.first().filter(|first| id(&first.value).is_some()).cloned());
            }
            part(Data::List(there), items.len(), false)
        }
        Data::Text(by, text) | Data::Json(by, text) => {
            let lines: Vec<_> = text.split_inclusive('\n').collect();
            let begins = |place: &[usize]| {
                let whole: usize = lines[..place[0].min(lines.len())].iter().map(|line| line.len()).sum();
                whole + place.get(1).unwrap_or(&0)
            };
            let piece = text[if from.is_empty() { 0 } else { begins(from) }..to.map_or(text.len(), begins)].to_string();
            let piece = if matches!(data, Data::Json(..)) { Data::Json(*by, piece) } else { Data::Text(*by, piece) };
            part(piece, lines.len(), from.len() > 1)
        }
        _ => data.clone(),
    }
}

/// Whether the texts from this place on alone are more than so many bytes. It looks at no more of them than it has to.
fn is_over(data: &Data, from: &[usize], bytes: usize) -> bool {
    fn count(data: &Data, from: &[usize], left: &mut usize) -> bool {
        let start = from.first().copied().unwrap_or(0);
        let deeper = |i: usize| if i == start { from.get(1..).unwrap_or(&[]) } else { &[] };
        match data {
            // (a line end can be shown in half as many)
            Data::Text(_, text) if from.is_empty() => {
                *left = left.saturating_sub(text.len() / 2);
                *left == 0
            }
            Data::Record(fields) => fields.iter().enumerate().skip(start).any(|(i, field)| count(&field.value, deeper(i), left)),
            Data::List(items) => items.iter().enumerate().skip(start).any(|(i, item)| count(item, deeper(i), left)),
            _ => false,
        }
    }
    count(data, from, &mut { bytes })
}

/// The furthest place from this one on up to which it `fits` into so many bytes. `None`: the end. It always goes on, if need be
/// with more than fits: nobody could ever read what comes after.
pub fn furthest(data: &Data, from: &[usize], budget: usize, fits: impl Fn(Option<&[usize]>) -> bool) -> Option<Place> {
    if !is_over(data, from, budget) && fits(None) {
        return None;
    }
    let search = Search { fits: &|place: &[usize]| place_or_end(data, place).is_some_and(|place| fits(Some(&place))) };
    let place = search.within(data, &mut vec![], from, true).unwrap_or_else(|| {
        let mut next = if from.is_empty() { vec![0] } else { from[..from.len().min(2)].to_vec() };
        *next.last_mut().expect("it has one") += 1;
        next
    });
    place_or_end(data, &place)
}
/// The end of a list is the beginning of what comes after it.
fn place_or_end(data: &Data, place: &[usize]) -> Option<Place> {
    let mut place = place.to_vec();
    while let Some((last, before)) = place.split_last() {
        let holds = before.iter().try_fold(data, |data, at| inside(data, *at));
        // (a place within a line is before its end: `within`)
        if holds.is_none_or(|holds| *last < parts(holds)) {
            return Some(place);
        }
        place.pop();
        *place.last_mut()? += 1;
    }
    None
}

struct Search<'a> {
    fits: &'a dyn Fn(&[usize]) -> bool,
}
impl Search<'_> {
    /// The furthest one inside this part of the reply, if anything of it fits. `alone`: nothing else is on the page yet, so a
    /// row can be cut within.
    fn within(&self, data: &Data, at: &mut Vec<usize>, from: &[usize], alone: bool) -> Option<Place> {
        let start = from.first().copied().unwrap_or(0);
        let place = |to: usize| at.iter().copied().chain([to]).collect::<Place>();
        let last = most(start, parts(data), |to| (self.fits)(&place(to))).map(place);
        let next = last.as_ref().map_or(start, |place| place[place.len() - 1]);
        let alone = alone && last.is_none();
        let from = if next == start { from.get(1..).unwrap_or(&[]) } else { &[] };
        let opens = matches!(data, Data::Record(_)) && matches!(inside(data, next), Some(Data::List(_) | Data::Record(_) | Data::Text(..) | Data::Json(..)));
        let deeper = if let (Data::Text(_, text) | Data::Json(_, text), true) = (data, alone) {
            text.split_inclusive('\n').nth(next).and_then(|line| self.in_line(line, at, next, from.first().copied().unwrap_or(0)))
        } else if opens || alone {
            at.push(next);
            let deeper = inside(data, next).and_then(|inside| self.within(inside, at, from, alone));
            at.pop();
            deeper
        } else {
            None
        };
        deeper.or(last)
    }
    fn in_line(&self, line: &str, at: &[usize], number: usize, from: usize) -> Option<Place> {
        // (no page has room for more)
        const MOST: usize = 1 << 16;
        let ends: Vec<_> = line[from..].char_indices().skip(1).take(MOST).map(|(i, _)| from + i).collect();
        let place = |end: usize| at.iter().copied().chain([number, ends[end - 1]]).collect::<Place>();
        most(0, ends.len(), |end| (self.fits)(&place(end))).map(place)
    }
}
/// The largest number after `start`, up to `end`, that `fits`: so does each before it. It looks at few that are much too large.
fn most(start: usize, end: usize, fits: impl Fn(usize) -> bool) -> Option<usize> {
    let (mut good, mut step) = (start, 1);
    while good < end && fits((good + step).min(end)) {
        good = (good + step).min(end);
        step *= 2;
    }
    let mut bad = (good + step).min(end);
    while bad > good + 1 {
        let middle = good + (bad - good) / 2;
        if fits(middle) { good = middle } else { bad = middle }
    }
    (good > start).then_some(good)
}

// ---- how a place is said

/// What a row is known by: its first field, or itself. An id or a number says itself, unless it has a `:` in it, and a short
/// text is there as its hash.
fn id(first: &Data) -> Option<String> {
    const LONGEST: usize = 200;
    match first {
        Data::Number(word) | Data::Word(word, _) if !word.contains(':') && word.len() <= LONGEST => Some(word.clone()),
        Data::Word(text, _) | Data::Text(_, text) if (1..=LONGEST).contains(&text.len()) => Some(format!("={}", hash([text].into_iter()))),
        _ => None,
    }
}
fn id_of(row: &Data) -> Option<String> {
    if let Data::Record(fields) = row { id(&fields.first()?.value) } else { id(row) }
}
/// Which of these rows has this id. `None` if none has it, or several.
fn row_of(items: &[Data], id: &str) -> Option<usize> {
    let mut found = items.iter().enumerate().filter(|(_, item)| id_of(item).as_deref() == Some(id)).map(|(i, _)| i);
    found.next().filter(|_| found.next().is_none())
}

/// FNV-1a. Nobody is kept out by it: it tells that something is another than it was.
fn hash(texts: impl Iterator<Item = impl AsRef<str>>) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for text in texts {
        // (and where each ends)
        for byte in text.as_ref().bytes().chain([0xff]) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    format!("{:010x}", hash >> 24)
}
fn rows_before(items: &[Data], count: usize) -> String {
    format!("{count}%{}", hash(items[..count].iter().map(Data::json)))
}
fn text_before(text: &str, place: &[usize]) -> String {
    let lines: usize = text.split_inclusive('\n').take(place[0]).map(str::len).sum();
    let within = place.get(1).copied().unwrap_or(0);
    let hash = hash([&text[..lines + within]].into_iter());
    if within == 0 { format!("{}%{hash}", place[0]) } else { format!("{}+{within}%{hash}", place[0]) }
}

/// A field by its name. One that somebody else named goes by its place.
fn field_at(fields: &[Field], at: usize) -> String {
    let name = &fields[at].name;
    if matches!(fields[at].is, Name::Must | Name::May) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') { name.clone() } else { format!("@{at}") }
}

/// The cursor for a place. It needs no quotes in a shell.
pub fn cursor(data: &Data, place: &[usize]) -> String {
    let (Some(at), deeper) = (place.first().copied(), place.get(1..).unwrap_or(&[])) else { return String::new() };
    match data {
        Data::Record(fields) => {
            let (name, rest) = (field_at(fields, at), cursor(&fields[at].value, deeper));
            if rest.is_empty() { name } else { format!("{name}:{rest}") }
        }
        Data::List(items) => {
            // (behind a row, or in one)
            let row = if deeper.is_empty() { at.checked_sub(1) } else { Some(at) };
            let known = row.and_then(|row| id_of(&items[row]).filter(|id| row_of(items, id) == Some(row)));
            let said = known.unwrap_or_else(|| rows_before(items, at));
            let rest = items.get(at).map_or(String::new(), |item| cursor(item, deeper));
            match (rest.is_empty(), items.get(at)) {
                (true, _) => said,
                (false, Some(Data::Record(_))) => format!("{said},{rest}"),
                (false, _) => format!("{said},:{rest}"),
            }
        }
        Data::Text(_, text) | Data::Json(_, text) => text_before(text, place),
        _ => String::new(),
    }
}

/// The place that a cursor says, in this reply. `None`: what was before it isn't as it was.
pub fn place(data: &Data, cursor: &str) -> Option<Place> {
    match data {
        Data::Record(fields) => {
            let (name, rest) = cursor.split_once(':').map_or((cursor, None), |(name, rest)| (name, Some(rest)));
            let at = (0..fields.len()).find(|at| field_at(fields, *at) == name)?;
            Some([at].into_iter().chain(rest.map_or(Some(vec![]), |rest| place(&fields[at].value, rest))?).collect())
        }
        Data::List(items) => {
            let (row, rest) = cursor.split_once(',').map_or((cursor, None), |(row, rest)| (row, Some(rest)));
            // (before the row that it names, if it goes on inside it)
            let at = match row.split_once('%') {
                Some((count, _)) => count.parse().ok().filter(|count| *count <= items.len() && rows_before(items, *count) == row)?,
                None => row_of(items, row)? + usize::from(rest.is_none()),
            };
            let Some(rest) = rest else { return Some(vec![at]) };
            Some([at].into_iter().chain(place(items.get(at)?, rest.strip_prefix(':').unwrap_or(rest))?).collect())
        }
        Data::Text(_, text) | Data::Json(_, text) => {
            let (count, _) = cursor.split_once('%')?;
            let (lines, within) = count.split_once('+').map_or((count, None), |(lines, within)| (lines, Some(within)));
            let place: Vec<usize> = [lines].into_iter().chain(within).map(str::parse).collect::<Result<_, _>>().ok()?;
            let line = text.split_inclusive('\n').nth(place[0])?;
            let is_there = place.get(1).is_none_or(|within| *within > 0 && *within < line.len() && line.is_char_boundary(*within));
            (is_there && text_before(text, &place) == cursor).then_some(place)
        }
        _ => None,
    }
}
