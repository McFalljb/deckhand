//! A reply as it came: its fields keep their order, and its numbers the way they were written.

use std::fmt::Write as _;

use deckhand_protocol::text::unseen;
use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, Visitor},
};
use serde_json::value::RawValue;

#[derive(Debug, Clone, PartialEq)]
pub enum Data {
    /// `null`, `true`, a number.
    Word(String),
    Text(String),
    /// JSON that means something only to whoever wrote it, an app say: as a text that can be read line by line.
    Json(String),
    List(Vec<Data>),
    Record(Vec<(String, Data)>),
    /// Not all of a list or a text: only these of its rows or lines.
    Part(Box<Data>, Part),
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

impl Data {
    /// What is JSON already, as every reply is that the client gives.
    pub fn read(json: &str) -> serde_json::Result<Self> {
        Self::of(serde_json::from_str(json)?)
    }
    fn of(raw: &RawValue) -> serde_json::Result<Self> {
        let json = raw.get();
        Ok(match json.as_bytes()[0] {
            b'"' => Self::Text(serde_json::from_str(json)?),
            b'[' => Self::List(serde_json::from_str::<Vec<&RawValue>>(json)?.into_iter().map(Self::of).collect::<Result<_, _>>()?),
            b'{' => {
                let fields = serde_json::from_str::<Fields>(json)?.0;
                Self::Record(fields.into_iter().map(|(name, value)| Ok((name, Self::of(value)?))).collect::<serde_json::Result<_>>()?)
            }
            _ => Self::Word(json.into()),
        })
    }

    /// Nothing is said by it.
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Word(word) => word == "null",
            Self::Text(text) => text.is_empty(),
            Self::List(items) => items.is_empty(),
            Self::Record(fields) => fields.is_empty(),
            Self::Json(_) | Self::Part(..) => false,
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
            Self::Word(word) => out.push_str(word),
            Self::Text(text) => quote(text, out),
            // (its line ends stand between its parts)
            Self::Json(json) => out.push_str(&Self::read(json).map_or_else(|_| json.clone(), |data| data.json())),
            Self::List(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    out.push_str(if i > 0 { "," } else { "" });
                    item.write(out);
                }
                out.push(']');
            }
            Self::Record(fields) => {
                out.push('{');
                for (i, (name, value)) in fields.iter().enumerate() {
                    out.push_str(if i > 0 { "," } else { "" });
                    quote(name, out);
                    out.push(':');
                    value.write(out);
                }
                out.push('}');
            }
            // (a part of somebody's JSON isn't any)
            Self::Part(part, _) => match &**part {
                Self::Json(piece) => quote(piece, out),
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
            Self::Record(fields) => {
                for (name, value) in fields {
                    value.find_parts(&if at.is_empty() { name.clone() } else { format!("{at}.{name}") }, found);
                }
            }
            Self::Word(_) | Self::Text(_) | Self::Json(_) => {}
        }
    }

    /// The same JSON in lines: what is short stays in one.
    pub fn in_lines(&self) -> String {
        const SHORT: usize = 120;
        fn lines(data: &Data, indent: usize, out: &mut String) {
            let short = data.json();
            let (open, close, inside): (_, _, Vec<(Option<&str>, &Data)>) = match data {
                _ if short.len() <= SHORT => return out.push_str(&short),
                Data::List(items) => ('[', ']', items.iter().map(|item| (None, item)).collect()),
                Data::Record(fields) => ('{', '}', fields.iter().map(|(name, value)| (Some(name.as_str()), value)).collect()),
                _ => return out.push_str(&short),
            };
            out.push(open);
            for (i, (name, value)) in inside.into_iter().enumerate() {
                let _ = write!(out, "{}\n{:indent$} ", if i > 0 { "," } else { "" }, "");
                if let Some(name) = name {
                    quote(name, out);
                    out.push_str(": ");
                }
                lines(value, indent + 1, out);
            }
            let _ = write!(out, "\n{:indent$}{close}", "");
        }
        let mut out = String::new();
        lines(self, 0, &mut out);
        out
    }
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
