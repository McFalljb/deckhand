//! One way to read v1's JSON: a store is a table of fields ([`stored!`]), and whatever doesn't fit it is named by its place.
//! As in v1, one bad field or entry doesn't cost the others.

use std::collections::BTreeMap;
use std::fmt;

use serde::de::{Deserialize, Deserializer, Error, MapAccess, SeqAccess, Visitor};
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
    /// Takes a field out of its map. Without it, or with nothing in it, there is the empty value: v1 writes most only if they are
    /// something else.
    pub fn field<T: Stored + Default>(&mut self, map: &mut Map<String, Value>, key: &str) -> T {
        match map.remove(key) {
            None | Some(Value::Null) => T::default(),
            Some(value) => self.within(format_args!(".{key}"), |at| T::stored(value, at)).unwrap_or_default(),
        }
    }
    /// The keys that nobody asked for.
    pub fn leave(&mut self, map: Map<String, Value>) {
        for key in map.keys() {
            self.within(format_args!(".{key}"), |at| at.left.push(at.place.clone()));
        }
    }
    /// Takes away the entries of a list that v1 takes for none, and says so.
    pub fn retain<T>(&mut self, list: &str, entries: &mut Vec<T>, why: &str, is_one: impl Fn(&T) -> bool) {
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
        Some(if value.is_null() { None } else { T::stored(value, at) })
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

/// A value as v1 parses one: a key that is there twice makes it none, for one of the two would be gone without a word.
pub fn parse(text: &[u8]) -> Result<Value, String> {
    serde_json::from_slice(text).map(|Strict(value)| value).map_err(|why| why.to_string())
}

struct Strict(Value);

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        from.deserialize_any(Any).map(Self)
    }
}

struct Any;

impl<'de> Visitor<'de> for Any {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON")
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_bool<E>(self, is: bool) -> Result<Value, E> {
        Ok(is.into())
    }
    fn visit_i64<E>(self, number: i64) -> Result<Value, E> {
        Ok(number.into())
    }
    fn visit_u64<E>(self, number: u64) -> Result<Value, E> {
        Ok(number.into())
    }
    fn visit_f64<E>(self, number: f64) -> Result<Value, E> {
        Ok(number.into())
    }
    fn visit_str<E>(self, text: &str) -> Result<Value, E> {
        Ok(text.into())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut from: A) -> Result<Value, A::Error> {
        let mut list = vec![];
        while let Some(Strict(value)) = from.next_element()? {
            list.push(value);
        }
        Ok(list.into())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut from: A) -> Result<Value, A::Error> {
        let mut map = Map::new();
        while let Some(key) = from.next_key::<String>()? {
            let Strict(value) = from.next_value()?;
            if map.insert(key, value).is_some() {
                return Err(A::Error::custom("a key is there twice"));
            }
        }
        Ok(map.into())
    }
}
