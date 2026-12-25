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
//! What is empty is left out, and so is a *no* in a list. A moment is how long ago it was.
//!
//! **Somebody else's words** (`fields`) stand between quotes, or behind a `|` at the beginning of each line. Neither can be
//! ended from inside: a quote and a line end in them are written as `\"` and `\n`.

use deckhand_protocol::text::unseen;

use super::{
    data::{Data, Part, quote},
    fields::{Shown, is_word, moment, shown},
};

/// What is longer has lines of its own.
const SHORT: usize = 160;
/// Behind each line of somebody else's text. The second: it goes on in the middle of a line.
pub const LINE: &str = "| ";
pub const WITHIN: &str = "|…";

/// The fields that say which kind of something it is.
const KINDS: &[&str] = &["asks", "by", "end", "fact", "kind", "result", "state", "type"];

pub struct Text {
    now: i64,
    pub out: String,
    /// A row has left out a *no*.
    pub left_out: bool,
}

impl Text {
    /// `now`: in milliseconds since 1970.
    pub fn new(now: i64) -> Self {
        Self { now, out: String::new(), left_out: false }
    }

    /// The fields of the reply itself. Here a *no* is an answer, and so is an empty list.
    pub fn reply(&mut self, data: &Data) {
        let Data::Record(fields) = data else { return self.block("", data, 0, false) };
        self.fields(fields, 0, false, false);
    }

    /// The fields of a record: the short ones in one line, and then the others, each by itself. `inner`: it isn't the reply
    /// itself. `row`: it is in a list.
    fn fields(&mut self, fields: &[(String, Data)], indent: usize, inner: bool, row: bool) {
        let (mut line, mut long) = (vec![], vec![]);
        for (i, (name, value)) in fields.iter().enumerate() {
            match if inner && i == 0 { self.first(name, value, row) } else { self.short(name, value, inner, row) } {
                Some(short) => line.push(short),
                None => long.push((name, value)),
            }
        }
        line.retain(|short| !short.is_empty());
        if !line.is_empty() {
            self.out += &format!("{:indent$}{}\n", "", line.join(", "));
        }
        for (name, value) in long {
            self.block(name, value, if inner { indent + 2 } else { indent }, row);
        }
    }
    /// The first field of a record says what it is about. If that is its id, or which kind it is, it needs no name.
    fn first(&mut self, name: &str, value: &Data, row: bool) -> Option<String> {
        match value {
            Data::Text(text) if shown(name, text) == Shown::Bare && (KINDS.contains(&name) || is_id_of(name, text)) => Some(text.clone()),
            _ => self.short(name, value, true, row),
        }
    }

    /// The field in one piece of a line, or nothing if it says nothing. `None`: it needs lines of its own.
    fn short(&mut self, name: &str, value: &Data, inner: bool, row: bool) -> Option<String> {
        let label = label(name);
        match value {
            Data::Word(word) if word == "true" => Some(label),
            Data::Word(word) if word == "false" && row => {
                self.left_out = true;
                Some(String::new())
            }
            Data::Word(word) if word == "false" => Some(format!("not {label}")),
            Data::List(items) if items.is_empty() && !inner => Some(format!("no {label}")),
            value if value.is_empty() => Some(String::new()),
            // (a list of records of the reply itself is what was asked for)
            Data::List(items) if !inner && matches!(items[0], Data::Record(_)) => None,
            value => {
                let said = self.value(name, value, row)?;
                (said.len() <= SHORT || matches!(value, Data::Text(text) if shown(name, text) == Shown::Bare)).then(|| format!("{label} {said}"))
            }
        }
    }

    /// In one line, however long. `None`: it has line ends, or is only a part.
    fn value(&mut self, name: &str, value: &Data, row: bool) -> Option<String> {
        Some(match value {
            Data::Word(word) => moment(name, word).map_or(word.clone(), |ms| when(self.now, ms)),
            Data::Text(text) if text.trim_end_matches('\n').contains('\n') => return None,
            Data::Text(text) => self.words(name, text),
            Data::Json(json) if json.contains('\n') => return None,
            Data::Json(json) => json.clone(),
            Data::Part(..) => return None,
            Data::List(items) => {
                let items: Option<Vec<_>> = items.iter().map(|item| self.value(name, item, true)).collect();
                format!("[{}]", items?.join(", "))
            }
            Data::Record(fields) => {
                let mut said = vec![];
                for (i, (name, value)) in fields.iter().enumerate() {
                    said.push(if i == 0 { self.first(name, value, row) } else { self.short(name, value, true, row) }?);
                }
                said.retain(|said| !said.is_empty());
                if let [one] = &said[..] { one.clone() } else { format!("({})", said.join(", ")) }
            }
        })
    }
    fn words(&self, name: &str, text: &str) -> String {
        if shown(name, text) == Shown::Bare {
            return text.into();
        }
        let mut quoted = String::new();
        quote(text, &mut quoted);
        quoted
    }

    /// The field in lines of its own, under its name.
    fn block(&mut self, name: &str, value: &Data, indent: usize, row: bool) {
        let (value, part) = if let Data::Part(value, part) = value { (&**value, Some(*part)) } else { (value, None) };
        let label = label(name);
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
            Data::List(items) => items.iter().for_each(|item| self.item(name, item, indent + 2)),
            Data::Record(fields) => self.fields(fields, indent + 2, true, row),
            Data::Text(text) | Data::Json(text) => self.marked(text, part.is_some_and(|part| part.within), indent),
            Data::Word(_) | Data::Part(..) => unreachable!("a word is short, and a part isn't one of a part"),
        }
    }
    fn item(&mut self, name: &str, item: &Data, indent: usize) {
        match item {
            Data::Record(fields) => self.fields(fields, indent, true, true),
            // (only one that is larger than a page)
            Data::Part(..) => self.block("", item, indent, true),
            item => {
                let said = match item {
                    Data::Text(text) => self.words(name, text),
                    item => self.value(name, item, true).unwrap_or_else(|| item.json()),
                };
                self.out += &format!("{:indent$}{said}\n", "");
            }
        }
    }
    fn marked(&mut self, text: &str, within: bool, indent: usize) {
        for (i, line) in text.split_inclusive('\n').enumerate() {
            let line = line.strip_suffix('\n').map_or(line, |line| line.strip_suffix('\r').unwrap_or(line));
            let mark = if i == 0 && within { WITHIN } else { LINE };
            self.out += &format!("{:indent$}{mark}", "");
            for c in line.chars() {
                if unseen(c) && c != '\t' {
                    self.out.extend(c.escape_unicode());
                } else {
                    self.out.push(c);
                }
            }
            self.out.push('\n');
        }
    }
}

/// The reply with its short fields first, which are in the first line of the first page.
pub fn in_order(reply: Data) -> Data {
    let Data::Record(fields) = reply else { return reply };
    let (short, long): (Vec<_>, Vec<_>) = fields.into_iter().partition(|(name, value)| Text::new(0).short(name, value, false, false).is_some());
    Data::Record(short.into_iter().chain(long).collect())
}

/// `tab` with `tab_7`, `agent` with `agt_5`: the id says itself of what it is one. In `active`, `tab_7` doesn't.
fn is_id_of(name: &str, word: &str) -> bool {
    let is_short_for = |kind: &str| {
        let mut letters = name.chars();
        name.starts_with(&kind[..kind.len().min(1)]) && kind.chars().all(|of| letters.any(|c| c == of))
    };
    word.split_once('_').is_some_and(|(kind, rest)| !kind.is_empty() && rest.contains(|c: char| c.is_ascii_digit()) && is_short_for(kind))
}

/// The name of a field. Where a reply has names of somebody else's instead, they are marked like all their words.
fn label(name: &str) -> String {
    let mut label = String::new();
    if name.is_empty() || is_word(name) || name.starts_with('_') {
        label.push_str(name)
    } else {
        quote(name, &mut label)
    }
    label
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
