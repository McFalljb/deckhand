//! A reply as compact text, by one rule for all of them:
//!
//! ```text
//! session ses_3                                       what is short, one beside the other, each by its name
//! tabs (2):                                           a list of records: a line for each, its id first, without a name
//!   tab_7, title "Login", unseen, used 5 min ago
//!   tab_9, title "say \"hi\"", report (done, by "pi")
//! text (lines 81-83 of 214):                          a long text: its lines, each behind a mark
//! | # Setup
//! ```
//!
//! **What is there is shown.** Only in a list a field that is always there is left out if it says *no* or nothing
//! (`Field::is_left_out`), and whoever prints this says which. A moment is how long ago it was.
//!
//! **Somebody else's words** stand between quotes, or behind a `|` at the beginning of each line. Neither can be ended from
//! inside: a quote and a line end in them are written as `\"` and `\n`. Their JSON always stands behind a `|`, so that `""`
//! isn't taken for an empty text of theirs, nor `[]` for a list of Deckhand's.

use deckhand_protocol::{catalogue::replies::By, text::unseen};

use super::data::{Data, Field, Name, Part, quote};

/// What is longer has lines of its own.
const SHORT: usize = 160;
/// Behind each line of somebody else's text. The second: it goes on in the middle of a line.
pub const LINE: &str = "| ";
pub const WITHIN: &str = "|…";

pub struct Text {
    now: i64,
    pub out: String,
}

impl Text {
    /// `now`: in milliseconds since 1970.
    pub fn new(now: i64) -> Self {
        Self { now, out: String::new() }
    }

    /// The fields of a record: the short ones in one line, and then the others, each by itself. `inner`: it isn't the reply
    /// itself. `row`: it is in a list.
    pub fn fields(&mut self, fields: &[Field], indent: usize, inner: bool, row: bool) {
        let (mut line, mut long) = (vec![], vec![]);
        for (i, field) in fields.iter().enumerate().filter(|(_, field)| !field.is_left_out(row)) {
            match self.short(field, inner && i == 0, inner, row) {
                Some(short) => line.push(short),
                None => long.push(field),
            }
        }
        if !line.is_empty() {
            self.out += &format!("{:indent$}{}\n", "", line.join(", "));
        }
        for field in long {
            self.block(&label(field), &field.value, if inner { indent + 2 } else { indent }, row);
        }
    }

    /// The field in one piece of a line. `None`: it needs lines of its own. `first`: of its record.
    fn short(&self, field: &Field, first: bool, inner: bool, row: bool) -> Option<String> {
        let label = label(field);
        Some(match &field.value {
            // The first field says what the record is about. If that is its id, or which kind it is, it needs no name.
            Data::Word(word, None) if first && field.is == Name::Must => word.clone(),
            Data::Word(word, Some(of)) if first && *of == field.name => word.clone(),
            Data::Truth(true) => label,
            Data::Truth(false) => format!("not {label}"),
            Data::List(items) if items.is_empty() => format!("no {label}"),
            // (a list of records of the reply itself is what was asked for)
            Data::List(items) if !inner && matches!(items[0], Data::Record(_)) => return None,
            value => {
                let said = self.value(value, row)?;
                if said.len() > SHORT && !matches!(value, Data::Word(..) | Data::Number(_)) {
                    return None;
                }
                format!("{label} {said}")
            }
        })
    }

    /// In one line, however long. `None`: it has line ends, or is only a part, or is JSON.
    fn value(&self, value: &Data, row: bool) -> Option<String> {
        Some(match value {
            Data::Truth(yes) => yes.to_string(),
            Data::Number(word) | Data::Word(word, _) => word.clone(),
            Data::Moment(ms) => when(self.now, *ms),
            Data::Text(By::Deckhand, text) if !text.is_empty() => text.clone(),
            Data::Text(_, text) if text.trim_end_matches('\n').contains('\n') => return None,
            Data::Text(_, text) => quoted(text),
            Data::Json(..) | Data::Part(..) => return None,
            Data::List(items) => {
                let items: Option<Vec<_>> = items.iter().map(|item| self.value(item, true)).collect();
                format!("[{}]", items?.join(", "))
            }
            Data::Record(fields) => {
                let shown = fields.iter().enumerate().filter(|(_, field)| !field.is_left_out(row));
                let said: Vec<_> = shown.map(|(i, field)| self.short(field, i == 0, true, row)).collect::<Option<_>>()?;
                if let [one] = &said[..] { one.clone() } else { format!("({})", said.join(", ")) }
            }
        })
    }

    /// The field in lines of its own, under its name.
    fn block(&mut self, label: &str, value: &Data, indent: usize, row: bool) {
        let (value, part) = if let Data::Part(value, part) = value { (&**value, Some(*part)) } else { (value, None) };
        let head = match (value, part) {
            (Data::List(_), Some(Part { from, to, of, .. })) if from == to => format!("{label} ({from} of {of}):"),
            (Data::List(_), Some(Part { from, to, of, .. })) => format!("{label} ({from}-{to} of {of}):"),
            (_, Some(Part { from, to, of, .. })) if from == to => format!("{label} (line {from} of {of}):"),
            (_, Some(Part { from, to, of, .. })) => format!("{label} (lines {from}-{to} of {of}):"),
            (Data::List(items), None) => format!("{label} ({}):", items.len()),
            _ => format!("{label}:"),
        };
        self.out += &format!("{:indent$}{}\n", "", head.trim_start());
        match value {
            Data::List(items) => items.iter().for_each(|item| self.item(item, indent + 2)),
            Data::Record(fields) => self.fields(fields, indent + 2, true, row),
            Data::Text(by, text) | Data::Json(by, text) => self.marked(*by, text, part, indent),
            value => self.out += &format!("{:indent$}{}\n", "", self.value(value, row).unwrap_or_default()),
        }
    }
    fn item(&mut self, item: &Data, indent: usize) {
        match item {
            Data::Record(fields) => self.fields(fields, indent, true, true),
            // (only one that is larger than a page)
            Data::Part(..) => self.block("", item, indent, true),
            item => {
                let said = self.value(item, true).unwrap_or_else(|| if let Data::Text(_, text) | Data::Json(_, text) = item { quoted(text) } else { item.json() });
                self.out += &format!("{:indent$}{said}\n", "");
            }
        }
    }
    /// Each line behind its mark. After the last line end stands an empty one, so that a text that ends with one can be told
    /// from one that doesn't.
    fn marked(&mut self, by: By, text: &str, part: Option<Part>, indent: usize) {
        let line = |mark: &str, line: &str| {
            let mut shown = format!("{:indent$}{}", "", if by == By::Deckhand { "" } else { mark });
            for c in line.chars() {
                if unseen(c) && c != '\t' { shown.extend(c.escape_unicode()) } else { shown.push(c) }
            }
            shown + "\n"
        };
        for (i, piece) in text.split_inclusive('\n').enumerate() {
            let goes_on = i == 0 && part.is_some_and(|part| part.within);
            self.out += &line(if goes_on { WITHIN } else { LINE }, piece.strip_suffix('\n').unwrap_or(piece));
        }
        if text.ends_with('\n') && part.is_none_or(|part| part.to == part.of) {
            self.out += &line(LINE, "");
        }
    }
}

/// The reply with its short fields first, which are in the first line of the first page.
pub fn in_order(fields: Vec<Field>) -> Vec<Field> {
    let (short, long): (Vec<_>, Vec<_>) = fields.into_iter().partition(|field| Text::new(0).short(field, false, false, false).is_some());
    short.into_iter().chain(long).collect()
}

/// The name of a field. One that somebody else gave is marked like all their words.
fn label(field: &Field) -> String {
    if matches!(field.is, Name::Must | Name::May) { field.name.clone() } else { quoted(&field.name) }
}

/// Somebody else's words in one piece of a line, with their mark.
pub fn quoted(text: &str) -> String {
    let mut out = String::new();
    quote(text, &mut out);
    out
}

/// How long ago it was, or in how long it is. What is weeks away is said by its day.
pub fn when(now: i64, ms: i64) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    let seconds = now.abs_diff(ms) / 1000;
    let long = match seconds {
        ..MINUTE => format!("{seconds} s"),
        MINUTE..HOUR => format!("{} min", seconds / MINUTE),
        HOUR..DAY => format!("{} h", seconds / HOUR),
        _ if seconds < 2 * DAY => "1 day".into(),
        _ if seconds < 21 * DAY => format!("{} days", seconds / DAY),
        _ => return day(ms),
    };
    if ms > now { format!("in {long}") } else { format!("{long} ago") }
}
/// `2026-12-24`, in UTC.
fn day(ms: i64) -> String {
    // (years that begin in March have their odd day at the end)
    let days = ms.div_euclid(86_400_000) + 719_468;
    let (era, of_era) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let (month, next) = if month < 10 { (month + 3, 0) } else { (month - 9, 1) };
    format!("{:04}-{month:02}-{day:02}", year + era * 400 + next)
}
