//! One way to read v1's JSON: a store is a table of fields ([`stored!`]), and whatever doesn't fit it is named by its place.
//! As in v1, one bad field or entry doesn't cost the others.

use std::collections::BTreeMap;
use std::fmt;

use deckhand_protocol::json::{JsonLimits, check_quietly};
use serde_json::{Map, Value};

use super::Lost;

/// Where a value is in its store, and what became of the fields so far.
#[derive(Debug, Default)]
pub struct At {
    place: String,
    pub lost: Vec<Lost>,
    pub left: Vec<String>,
}

impl At {
    pub fn lose(&mut self, why: impl fmt::Display) {
        self.lost.push(Lost { what: self.place.clone(), why: why.to_string() });
    }
    /// `None`, and noted down.
    fn isnt<T>(&mut self, what: &str) -> Option<T> {
        self.lose(format_args!("it isn't {what}"));
        None
    }
    /// What `read` says is at `step` from here: `.key` or `[3]`.
    pub fn within<R>(&mut self, step: impl fmt::Display, read: impl FnOnce(&mut Self) -> R) -> R {
        let length = self.place.len();
        self.place += &step.to_string();
        if length == 0 && self.place.starts_with('.') {
            self.place.remove(0);
        }
        let result = read(self);
        self.place.truncate(length);
        result
    }
    /// Takes a field out of its map. Without it there is the empty value: v1 writes most only if they are something else.
    pub fn field<T: Stored + Default>(&mut self, map: &mut Map<String, Value>, key: &str) -> T {
        match map.remove(key) {
            None => self.within(format_args!(".{key}"), T::absent),
            Some(value) => self.within(format_args!(".{key}"), |at| T::stored(value, at)).unwrap_or_default(),
        }
    }
    /// What v1 always writes. `None`: it is told that it isn't there, if nothing else is told of it.
    pub fn needed<T: Default>(&mut self, key: &str, value: Option<T>) -> T {
        if value.is_none() && self.lost.iter().all(|lost| lost.what != key) {
            self.within(key, |at| at.lose("it isn't there"));
        }
        value.unwrap_or_default()
    }
    /// The keys that nobody asked for.
    pub fn leave(&mut self, map: Map<String, Value>) {
        for key in map.keys() {
            self.within(format_args!(".{key}"), |at| at.left.push(at.place.clone()));
        }
    }
    /// Takes away the entries of a list that v1 takes for none, and says so.
    pub fn retain<T>(&mut self, list: &str, entries: &mut Vec<T>, why: &str, mut is_one: impl FnMut(&T) -> bool) {
        let mut number = 0;
        entries.retain(|entry| {
            let is_one = is_one(entry);
            if !is_one {
                self.within(format_args!(".{list}<{number}>"), |at| at.lose(why));
            }
            number += 1;
            is_one
        });
    }
}

/// What a value of v1's JSON can be read as. `None`: it is something else, which is in [`At::lost`].
pub trait Stored: Sized {
    fn stored(value: Value, at: &mut At) -> Option<Self>;
    /// What there is without its key.
    fn absent(_: &mut At) -> Self
    where
        Self: Default,
    {
        Self::default()
    }
}

/// What says whether somebody may do something, or whether it is on. **`None`: v1 doesn't say it, or no longer readably. That is
/// named, and is never *yes*, *all* or *on*.** One bad entry of a list is enough, for an empty list can mean all.
#[derive(Clone, Debug, PartialEq)]
pub struct Told<T>(pub Option<T>);

impl<T> Default for Told<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T: Stored> Stored for Told<T> {
    fn stored(value: Value, at: &mut At) -> Option<Self> {
        let before = at.lost.len();
        let told = T::stored(value, at);
        Some(Self(told.filter(|_| at.lost.len() == before)))
    }
    fn absent(at: &mut At) -> Self {
        at.lose("it isn't there");
        Self(None)
    }
}

impl Stored for Value {
    fn stored(value: Value, _: &mut At) -> Option<Self> {
        Some(value)
    }
}
impl Stored for String {
    fn stored(value: Value, at: &mut At) -> Option<Self> {
        if let Value::String(text) = value { Some(text) } else { at.isnt("a text") }
    }
}
impl Stored for bool {
    fn stored(value: Value, at: &mut At) -> Option<Self> {
        value.as_bool().or_else(|| at.isnt("true or false"))
    }
}
impl Stored for f64 {
    fn stored(value: Value, at: &mut At) -> Option<Self> {
        value.as_f64().or_else(|| at.isnt("a number"))
    }
}
/// (v1 takes one with a point for a whole number, too)
impl Stored for i64 {
    fn stored(value: Value, at: &mut At) -> Option<Self> {
        value.as_i64().or_else(|| value.as_f64().filter(|number| number.abs() < 9e15).map(|number| number as i64)).or_else(|| at.isnt("a whole number"))
    }
}
/// In a list it keeps its place, so that those behind it keep theirs.
impl<T: Stored> Stored for Option<T> {
    fn stored(value: Value, at: &mut At) -> Option<Self> {
        Some(T::stored(value, at))
    }
}
impl<T: Stored> Stored for Vec<T> {
    fn stored(value: Value, at: &mut At) -> Option<Self> {
        let Value::Array(list) = value else { return at.isnt("a list") };
        Some(list.into_iter().enumerate().filter_map(|(number, value)| at.within(format_args!("[{number}]"), |at| T::stored(value, at))).collect())
    }
}
impl<T: Stored> Stored for BTreeMap<String, T> {
    fn stored(value: Value, at: &mut At) -> Option<Self> {
        let map = object(value, at)?;
        Some(map.into_iter().filter_map(|(key, value)| Some((key.clone(), at.within(format_args!(".{key}"), |at| T::stored(value, at))?))).collect())
    }
}
pub fn object(value: Value, at: &mut At) -> Option<Map<String, Value>> {
    if let Value::Object(map) = value { Some(map) } else { at.isnt("an object") }
}

/// Structs whose fields are v1's keys, or say which key is theirs.
macro_rules! stored {
    (@key $field:ident) => { stringify!($field) };
    (@key $field:ident $key:literal) => { $key };
    ($($(#[$about:meta])* struct $name:ident { $($(#[$note:meta])* $field:ident: $type:ty $(= $key:literal)?,)* })*) => {$(
        $(#[$about])*
        #[derive(Clone, Debug, Default, PartialEq)]
        pub struct $name { $($(#[$note])* pub $field: $type,)* }
        impl $crate::import_v1::read::fields::Stored for $name {
            fn stored(value: serde_json::Value, at: &mut $crate::import_v1::read::fields::At) -> Option<Self> {
                let mut map = $crate::import_v1::read::fields::object(value, at)?;
                let it = Self { $($field: at.field(&mut map, stored!(@key $field $($key)?)),)* };
                at.leave(map);
                Some(it)
            }
        }
    )*};
}
pub(super) use stored;

/// Enums of which v1 writes each as a word.
macro_rules! words {
    ($($(#[$about:meta])* enum $name:ident { $($word:ident = $($text:literal)|+,)* })*) => {$(
        $(#[$about])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name { $($word,)* }
        impl $crate::import_v1::read::fields::Stored for $name {
            fn stored(value: serde_json::Value, at: &mut $crate::import_v1::read::fields::At) -> Option<Self> {
                match value.as_str() {
                    $(Some($($text)|+) => Some(Self::$word),)*
                    _ => { at.lose("v1 has no such word here"); None }
                }
            }
        }
    )*};
}
pub(super) use words;

/// A value as v1 parses one: a key that is there twice makes it none, for one of the two would be gone without a word.
pub fn parse(text: &[u8]) -> Result<Value, String> {
    // (as many keys as the largest store of v1's, of 4 MiB, has room for)
    const LIMITS: JsonLimits = JsonLimits { depth: 64, keys: 1_000_000 };
    check_quietly(text, LIMITS).map_err(|why| why.to_string())?;
    serde_json::from_slice(text).map_err(|why| why.to_string())
}
