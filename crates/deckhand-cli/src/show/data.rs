//! A reply, read by its type (`catalogue::replies`). Its fields keep their order, and its numbers the way they were written.
//!
//! **What this build doesn't know is somebody else's,** whole and whatever it is: a field of a later build, a value of another
//! kind than its type has. And what may never be shown ([`Hidden`]) is gone from here on, before anything is measured, cut or
//! put in quotes.

use std::fmt::Write as _;

use deckhand_protocol::{
    catalogue::replies::{self, By, Is},
    command::CommandName,
    text::unseen,
};
use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, Visitor},
};
use serde_json::value::RawValue;

#[derive(Debug, Clone, PartialEq)]
pub enum Data {
    Truth(bool),
    /// As it was written. Or `null`.
    Number(String),
    /// In milliseconds since 1970.
    Moment(i64),
    /// A choice, or an id and what it says itself to be one of: `tab` for `tab_7`.
    Word(String, Option<&'static str>),
    Text(By, String),
    /// Any JSON, as a text that can be read line by line.
    Json(By, String),
    List(Vec<Data>),
    Record(Vec<Field>),
    /// Not all of a list or a text: only these of its rows or lines.
    Part(Box<Data>, Part),
}
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub name: String,
    pub is: Name,
    pub value: Data,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Name {
    /// Of a field that is always there.
    Must,
    May,
    /// Of a field that this build doesn't know.
    New,
    /// Somebody else named it.
    Theirs,
}

/// Counted from 1, both included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    pub from: usize,
    pub to: usize,
    pub of: usize,
    /// It goes on in the middle of a line, which was too long for one page.
    pub within: bool,
}

/// What is never shown, wherever it stands: what is printed is kept in more places than it came from.
#[derive(Debug, Default)]
pub struct Hidden {
    /// The token of whoever asks.
    pub token: Option<String>,
    /// What was typed into a page. A text that has it in it isn't shown at all.
    pub typed: Option<String>,
}
impl Hidden {
    /// What is shown of a text that somebody else wrote. Deckhand's own words are put beside it afterwards, and never looked at:
    /// `field` can be typed, and is a part of `sensitive_field`.
    pub fn out_of(&self, text: String) -> String {
        let has_typed = self.typed.as_ref().is_some_and(|typed| !typed.is_empty() && text.contains(typed));
        if has_typed { "(not shown: what was typed is in it)".into() } else { self.without_token(text) }
    }
    /// The same of one that Deckhand wrote.
    fn without_token(&self, text: String) -> String {
        match &self.token {
            Some(token) if !token.is_empty() && text.contains(token) => text.replace(token, SECRET),
            _ => text,
        }
    }
}
pub const SECRET: &str = "<secret>";

/// What is no field of its record: it fits nothing.
static UNKNOWN: Is = Is::Either(&[]);

impl Data {
    /// `json`: what is JSON already, as every reply is that the client gives.
    pub fn read(json: &str, is: &'static Is, hidden: &Hidden) -> Self {
        serde_json::from_str(json).map_or_else(|_| Self::Text(By::Others, hidden.out_of(json.into())), |raw| Self::of(raw, is, hidden))
    }
    fn of(raw: &RawValue, is: &'static Is, hidden: &Hidden) -> Self {
        let json = raw.get();
        let own = || hidden.without_token(serde_json::from_str(json).unwrap_or_else(|_| json.into()));
        let text = || hidden.out_of(serde_json::from_str(json).unwrap_or_else(|_| json.into()));
        let known = |fields: &'static [replies::Field], name: &str| -> (Name, &'static Is) {
            let field = fields.iter().find(|field| field.name == name);
            field.map_or((Name::New, &UNKNOWN), |field| (if field.needed { Name::Must } else { Name::May }, field.is))
        };
        let record = |is: &dyn Fn(&str) -> (Name, &'static Is)| {
            let of = |(name, value): (String, &RawValue)| {
                let (named, is) = is(&name);
                Field { name: if matches!(named, Name::Must | Name::May) { hidden.without_token(name) } else { hidden.out_of(name) }, is: named, value: Self::of(value, is, hidden) }
            };
            Self::Record(named(raw).into_iter().map(of).collect())
        };
        // The word in the field that tells several records apart.
        let kind = |tag: &str| named(raw).iter().find(|(name, _)| name == tag).and_then(|(_, word)| serde_json::from_str::<String>(word.get()).ok()).unwrap_or_default();
        match (is, json.as_bytes()[0]) {
            (Is::Truth, b't' | b'f') => Self::Truth(json == "true"),
            (Is::Number, b'-' | b'0'..=b'9') | (Is::Nothing, b'n') => Self::Number(json.into()),
            (Is::Moment, b'-' | b'0'..=b'9') if json.parse::<i64>().is_ok() => Self::Moment(json.parse().unwrap_or_default()),
            (Is::Ident(of), b'"') if is_word(&own()) => Self::Word(own(), Some(of)),
            (Is::Choice, b'"') if is_word(&own()) => Self::Word(own(), None),
            (Is::Secret, _) => Self::Text(By::Deckhand, SECRET.into()),
            // (Deckhand writes no others)
            (Is::Text(By::Deckhand), b'"') if !own().contains(unseen) => Self::Text(By::Deckhand, own()),
            (Is::Text(By::User), b'"') => Self::Text(By::User, text()),
            (Is::List(of), b'[') => Self::List(items(raw).into_iter().map(|item| Self::of(item, of, hidden)).collect()),
            (Is::Names(by, of), b'{') => record(&|_| (if *by == By::Deckhand { Name::May } else { Name::Theirs }, of)),
            (Is::Record(fields), b'{') => record(&|name| known(fields, name)),
            (Is::Kinds(tag, kinds), b'{') if let Some((_, Is::Record(fields))) = kinds.iter().find(|(word, _)| *word == kind(tag)) => {
                record(&|name| if name == *tag { (Name::Must, &Is::Choice) } else { known(fields, name) })
            }
            (Is::Replied, b'{') => {
                let command = CommandName::from_name(&kind("command"));
                record(&|name| match (name, command) {
                    ("command", _) => (Name::Must, &Is::Choice),
                    ("reply", Some(command)) => (Name::Must, replies::of(command)),
                    _ => (Name::New, &UNKNOWN),
                })
            }
            (Is::Either(several), begin) if let Some(is) = several.iter().find(|is| can_begin(is, begin)) => Self::of(raw, is, hidden),
            (Is::Json(by), _) => Self::Json(*by, in_lines(raw, hidden)),
            (_, b'"') => Self::Text(By::Others, text()),
            _ => Self::Json(By::Others, in_lines(raw, hidden)),
        }
    }

    /// It says *no*, or nothing.
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Truth(yes) => !yes,
            Self::Text(_, text) => text.is_empty(),
            Self::List(items) => items.is_empty(),
            Self::Record(fields) => fields.is_empty(),
            Self::Number(_) | Self::Moment(_) | Self::Word(..) | Self::Json(..) | Self::Part(..) => false,
        }
    }

    /// In one line. What is only a part says so beside it ([`Data::parts`]).
    pub fn json(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }
    fn write(&self, out: &mut String) {
        match self {
            Self::Truth(yes) => out.push_str(if *yes { "true" } else { "false" }),
            Self::Number(number) => out.push_str(number),
            Self::Moment(ms) => out.push_str(&ms.to_string()),
            Self::Word(text, _) | Self::Text(_, text) => quote(text, out),
            // (its line ends stand between its parts)
            Self::Json(_, json) => match serde_json::from_str(json) {
                Ok(raw) => write_raw(raw, &Hidden::default(), None, out),
                Err(_) => quote(json, out),
            },
            Self::List(items) => between(out, ['[', ']'], items, |item, out| item.write(out)),
            Self::Record(fields) => between(out, ['{', '}'], fields, |Field { name, value, .. }, out| {
                quote(name, out);
                out.push(':');
                value.write(out);
            }),
            // (a part of somebody's JSON isn't any)
            Self::Part(part, _) => match &**part {
                Self::Json(_, piece) => quote(piece, out),
                part => part.write(out),
            },
        }
    }

    /// Which lists and texts in it are only parts, each by where it is: `mail[0].text`. And whether it is a list.
    pub fn parts(&self) -> Vec<(String, Part, bool)> {
        let mut found = vec![];
        self.find_parts("", &mut found);
        found
    }
    fn find_parts(&self, at: &str, found: &mut Vec<(String, Part, bool)>) {
        match self {
            Self::Part(part, which) => {
                found.push((at.into(), *which, matches!(**part, Self::List(_))));
                part.find_parts(at, found);
            }
            Self::List(items) => items.iter().enumerate().for_each(|(i, item)| item.find_parts(&format!("{at}[{i}]"), found)),
            Self::Record(fields) => fields.iter().for_each(|field| field.value.find_parts(&inside(at, &field.name), found)),
            _ => {}
        }
    }

    /// The places of these, as paths, each once: `news[].item.state.text`.
    pub fn places(&self, wanted: Wanted) -> Vec<String> {
        let mut found = vec![];
        self.find_places("", wanted, &mut found);
        found
    }
    fn find_places(&self, at: &str, wanted: Wanted, found: &mut Vec<String>) {
        let is_one = |at: String, found: &mut Vec<String>| found.extend(Some(at).filter(|at| !found.contains(at)));
        match self {
            Self::Text(by, text) if Wanted::By(*by) == wanted && !text.is_empty() => is_one(at.into(), found),
            Self::Json(by, _) if Wanted::By(*by) == wanted => is_one(at.into(), found),
            Self::Part(part, _) => part.find_places(at, wanted, found),
            Self::List(items) => items.iter().for_each(|item| item.find_places(&format!("{at}[]"), wanted, found)),
            Self::Record(fields) => {
                for field in fields {
                    match field.is {
                        // (its names are theirs as well)
                        Name::Theirs if wanted == Wanted::By(By::Others) => return is_one(at.into(), found),
                        _ if wanted == Wanted::LeftOut && field.is_left_out(at.contains("[]")) => is_one(inside(at, &field.name), found),
                        _ => field.value.find_places(&inside(at, &field.name), wanted, found),
                    }
                }
            }
            _ => {}
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    By(By),
    /// What a row of a list doesn't show: a field that is always there, and says no more than *no*.
    LeftOut,
}
impl Field {
    pub fn is_left_out(&self, in_list: bool) -> bool {
        in_list && self.is == Name::Must && self.value.is_empty()
    }
}
fn inside(at: &str, name: &str) -> String {
    if at.is_empty() { name.into() } else { format!("{at}.{name}") }
}

/// What every id and every choice is. One that isn't came from somewhere else.
fn is_word(text: &str) -> bool {
    const LONGEST: usize = 160;
    text.len() <= LONGEST && text.starts_with(|c: char| c.is_ascii_alphanumeric()) && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-./:@#".contains(&b))
}
/// Whether JSON that begins like this can be one.
fn can_begin(is: &Is, begin: u8) -> bool {
    match is {
        Is::Truth => matches!(begin, b't' | b'f'),
        Is::Number | Is::Moment => begin == b'-' || begin.is_ascii_digit(),
        Is::Nothing => begin == b'n',
        Is::Ident(_) | Is::Choice | Is::Text(_) | Is::Secret => begin == b'"',
        Is::List(_) => begin == b'[',
        Is::Names(..) | Is::Record(_) | Is::Kinds(..) | Is::Replied => begin == b'{',
        Is::Json(_) => true,
        Is::Either(several) => several.iter().any(|is| can_begin(is, begin)),
    }
}

fn items(raw: &RawValue) -> Vec<&RawValue> {
    serde_json::from_str(raw.get()).unwrap_or_default()
}
fn named(raw: &RawValue) -> Vec<(String, &RawValue)> {
    serde_json::from_str::<Fields<'_>>(raw.get()).map(|fields| fields.0).unwrap_or_default()
}
fn between<T>(out: &mut String, ends: [char; 2], all: &[T], mut write: impl FnMut(&T, &mut String)) {
    out.push(ends[0]);
    for (i, one) in all.iter().enumerate() {
        out.push_str(if i > 0 { "," } else { "" });
        write(one, out);
    }
    out.push(ends[1]);
}
/// JSON of anybody's, in one line. With `lines` what is long is put into several, and so far to the right.
fn write_raw(raw: &RawValue, hidden: &Hidden, lines: Option<usize>, out: &mut String) {
    const SHORT: usize = 120;
    let json = raw.get();
    if lines.is_some() {
        let begin = out.len();
        write_raw(raw, hidden, None, out);
        if out.len() - begin <= SHORT || !json.starts_with(['[', '{']) {
            return;
        }
        out.truncate(begin);
    }
    let (ends, inside): (_, Vec<(Option<String>, &RawValue)>) = match json.as_bytes()[0] {
        b'[' => (['[', ']'], items(raw).into_iter().map(|item| (None, item)).collect()),
        b'{' => (['{', '}'], named(raw).into_iter().map(|(name, value)| (Some(hidden.out_of(name)), value)).collect()),
        b'"' => return quote(&hidden.out_of(serde_json::from_str(json).unwrap_or_else(|_| json.into())), out),
        _ if hidden.out_of(json.into()) == json => return out.push_str(json),
        _ => return quote(&hidden.out_of(json.into()), out),
    };
    let new_line = |indent: Option<usize>, out: &mut String| {
        if let Some(indent) = indent {
            write!(out, "\n{:indent$}", "").expect("it is a String")
        }
    };
    let deeper = lines.map(|indent| indent + 1);
    between(out, ends, &inside, |(name, value), out| {
        new_line(deeper, out);
        if let Some(name) = name {
            quote(name, out);
            out.push_str(if lines.is_some() { ": " } else { ":" });
        }
        write_raw(value, hidden, deeper, out);
    });
    let end = out.pop();
    new_line(lines, out);
    out.extend(end);
}
fn in_lines(raw: &RawValue, hidden: &Hidden) -> String {
    let mut out = String::new();
    write_raw(raw, hidden, Some(0), &mut out);
    out
}

/// A text between quotes, as JSON has it. What nobody would see, or what changes how the rest is read, stands there as its
/// number.
pub fn quote(text: &str, out: &mut String) {
    let json = serde_json::to_string(text).expect("a text is JSON");
    if !json.contains(unseen) {
        return out.push_str(&json);
    }
    for c in json.chars() {
        if unseen(c) {
            c.encode_utf16(&mut [0; 2]).iter().for_each(|unit| write!(out, "\\u{unit:04x}").expect("it is a String"));
        } else {
            out.push(c);
        }
    }
}

#[derive(Default)]
struct Fields<'a>(Vec<(String, &'a RawValue)>);

impl<'de> Deserialize<'de> for Fields<'de> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct InOrder;
        impl<'de> Visitor<'de> for InOrder {
            type Value = Fields<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut fields = vec![];
                while let Some(field) = map.next_entry()? {
                    fields.push(field);
                }
                Ok(Fields(fields))
            }
        }
        from.deserialize_map(InOrder)
    }
}
