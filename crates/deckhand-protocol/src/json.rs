//! Reading JSON that somebody else wrote: a client, a page, another machine. It is checked whole before
//! anything is built from it: nesting, how many keys, and no key twice. Two readers of `{"a":1,"a":2}`
//! can disagree on what it says, so nobody gets to send it.

use std::{any::TypeId, collections::BTreeSet, fmt};

use serde::{
    Deserialize, Serialize,
    de::{DeserializeOwned, DeserializeSeed, Deserializer, Error, IgnoredAny, MapAccess, SeqAccess, Unexpected, Visitor},
    ser::{SerializeMap, Serializer},
};
use serde_json::{Value, value::RawValue};

use crate::{
    id::{export_as, no_ids},
    limits::{ID_BYTES_MAX, JSON, JSON_BYTES_MAX, REFUSAL_BYTES_MAX},
};

/// How much of it there may be. Its size in bytes is bounded before it comes here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JsonLimits {
    /// Arrays and objects inside each other.
    pub depth: u32,
    /// Keys in all objects together.
    pub keys: u32,
}

/// Why it wasn't read. The sentence says where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadJson(pub String);

impl fmt::Display for BadJson {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for BadJson {}
impl From<serde_json::Error> for BadJson {
    fn from(error: serde_json::Error) -> Self {
        Self(error.to_string())
    }
}

/// One whole JSON value within the limits, as a `T`.
pub fn read<T: DeserializeOwned>(bytes: &[u8], limits: JsonLimits) -> Result<T, BadJson> {
    check(bytes, limits)?;
    Ok(parse(bytes)?)
}

/// One JSON value as a `T`. Always as text: a second kind of reader would have every type compiled twice.
pub(crate) fn parse<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, serde_json::Error> {
    serde_json::from_str(std::str::from_utf8(bytes).map_err(Error::custom)?)
}

/// Whether `bytes` are one JSON value within the limits, with no key twice in an object. A number may be larger than any
/// that a program here can hold.
pub fn check(bytes: &[u8], limits: JsonLimits) -> Result<(), BadJson> {
    look_over(bytes, limits, |key, _| format!("the key {:?} twice in one object", short(key)))
}
/// The same, for whoever may not show what is written there: the sentence says what is wrong and where, and quotes nothing.
pub fn check_quietly(bytes: &[u8], limits: JsonLimits) -> Result<(), BadJson> {
    look_over(bytes, limits, |_, at| format!("a key twice in one object, at byte {at}"))
}
fn look_over(bytes: &[u8], limits: JsonLimits, twice: fn(&str, usize) -> String) -> Result<(), BadJson> {
    let bad = |why: &str| Err(BadJson(why.into()));
    let text = std::str::from_utf8(bytes).map_err(|error| BadJson(error.to_string()))?;
    serde_json::from_str::<IgnoredAny>(text)?;
    // It is JSON. What is left to do is counting, and looking into the texts.
    let mut open: Vec<BTreeSet<String>> = vec![];
    let (mut at, mut keys) = (0, 0);
    while let Some(byte) = bytes.get(at) {
        let mut long = 1;
        match byte {
            b'[' | b'{' if open.len() >= limits.depth as usize => return bad("nested too deeply"),
            b'[' | b'{' => open.push(BTreeSet::new()),
            b']' | b'}' => _ = open.pop(),
            b'"' => {
                while bytes[at + long] != b'"' {
                    long += if bytes[at + long] == b'\\' { 2 } else { 1 };
                }
                long += 1;
                let (string, rest) = (&text[at..at + long], &text[at + long..]);
                let is_key = rest.trim_ascii_start().starts_with(':');
                if is_key || string.contains('\\') {
                    let string: String = serde_json::from_str(string)?;
                    if is_key {
                        keys += 1;
                        if keys > limits.keys {
                            return bad("too many keys");
                        }
                        if let Some(key) = open.last_mut().and_then(|there| there.replace(string)) {
                            return bad(&twice(&key, at));
                        }
                    }
                }
            }
            _ => {}
        }
        at += long;
    }
    Ok(())
}

macro_rules! raw_json {
    ($( $(#[$m:meta])* $name:ident; )*) => { $(
        $(#[$m])*
        #[derive(Clone, Serialize)]
        #[serde(transparent)]
        pub struct $name(Box<RawValue>);
        impl $name {
            /// As it is written.
            pub fn text(&self) -> &str {
                self.0.get()
            }
            pub fn read<T: DeserializeOwned>(&self) -> Result<T, BadJson> {
                Ok(serde_json::from_str(self.text())?)
            }
        }
        impl PartialEq for $name {
            fn eq(&self, other: &Self) -> bool {
                self.text() == other.text()
            }
        }
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.text())
            }
        }
        export_as!($name, stringify!($name), "unknown", {});
        no_ids!($name);
    )* };
}
raw_json! {
    /// JSON that means something only to somebody else: an app, a plugin, a page. It goes through exactly as it
    /// was written, its numbers and the order of its keys included: JavaScript, which has only floats, may still
    /// read another number than the one that stands there. Only a line end between two parts of it becomes a
    /// space: a message can be a line itself. It is within `limits::JSON`, so that every message has room for it.
    Json;
    /// JSON of a type of ours that isn't known where it stands. What it is in limits it.
    Typed;
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        Self::within(Box::deserialize(from)?).map_err(D::Error::custom)
    }
}
impl Json {
    /// What was made here. An error if it is over the limits.
    pub fn of(value: &impl Serialize) -> Result<Self, BadJson> {
        Self::within(serde_json::value::to_raw_value(value)?)
    }
    fn within(raw: Box<RawValue>) -> Result<Self, BadJson> {
        if raw.get().len() > JSON_BYTES_MAX {
            return Err(BadJson("larger than 1 MiB".into()));
        }
        check(raw.get().as_bytes(), JSON)?;
        // (inside a string it is written `\n`)
        if !raw.get().contains(['\n', '\r']) {
            return Ok(Self(raw));
        }
        Ok(Self(RawValue::from_string(raw.get().replace(['\n', '\r'], " "))?))
    }
}
impl<'de> Deserialize<'de> for Typed {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        Box::deserialize(from).map(Self)
    }
}
impl Typed {
    pub fn of(value: &impl Serialize) -> Self {
        Self(serde_json::value::to_raw_value(value).expect("it is JSON"))
    }
}

/// What a reader said is wrong, without a line and a column: they would be of a part nobody sees.
pub(crate) fn why(error: &serde_json::Error) -> String {
    /// (the error can hold a whole text that somebody sent)
    struct Beginning(String);
    impl fmt::Write for Beginning {
        fn write_str(&mut self, more: &str) -> fmt::Result {
            self.0.push_str(&more[..more.floor_char_boundary(REFUSAL_BYTES_MAX - self.0.len().min(REFUSAL_BYTES_MAX))]);
            if self.0.len() < REFUSAL_BYTES_MAX - 3 { Ok(()) } else { Err(fmt::Error) }
        }
    }
    let mut text = Beginning(String::new());
    let whole = fmt::Write::write_fmt(&mut text, format_args!("{error}")).is_ok();
    let Beginning(text) = text;
    text.rsplit_once(" at line ").filter(|_| whole).map_or(text.clone(), |(why, _)| why.into())
}

/// The same about the value of a field, which it names. Around another one it is the way there: `` `at.x`: 0 or more ``.
pub(crate) fn at(field: &str, error: &serde_json::Error) -> serde_json::Error {
    let why = why(error);
    let inside = why.strip_prefix('`').and_then(|rest| rest.split_once("`: "));
    Error::custom(inside.map_or_else(|| format!("`{field}`: {why}"), |(inside, why)| format!("`{field}.{inside}`: {why}")))
}

/// What [`at`] said, for whoever looks into this field already.
pub(crate) fn within(field: &str, why: &str) -> String {
    let inside = why.strip_prefix('`').and_then(|rest| rest.strip_prefix(field));
    inside.and_then(|rest| rest.strip_prefix("`: ").map(Into::into).or_else(|| rest.strip_prefix('.').map(|rest| format!("`{rest}")))).unwrap_or_else(|| why.into())
}

/// A field's value as a `T`.
fn value<T: DeserializeOwned>(raw: &RawValue) -> Result<T, serde_json::Error> {
    let raw = raw.get();
    // Where no text belongs, serde would write all of a long one into its error, six bytes for one.
    if raw.len() > REFUSAL_BYTES_MAX && raw.starts_with('"') {
        serde_json::from_str::<T>("\"\"").map(drop).or_else(|error| if error.to_string().starts_with("invalid type") { Err(error) } else { Ok(()) })?;
    }
    serde_json::from_str(raw)
}

/// The beginning of a name somebody sent, for a sentence about it.
pub(crate) fn short(name: &str) -> &str {
    &name[..name.floor_char_boundary(80)]
}

/// The word or whole number at each of these places in JSON that `check` took: `["command", "type"]` is the `type`
/// of the `command`. All else is skipped, and nothing of it kept. A word is cut to more than any id or name can
/// have, so that a cut one is never taken for another.
pub(crate) fn words<const N: usize>(bytes: &[u8], places: [&[&str]; N]) -> [Value; N] {
    let mut found = [const { Value::Null }; N];
    // (whoever asks has its error already)
    let _ = Find { places: places.map(Some), found: &mut found }.deserialize(&mut serde_json::Deserializer::from_slice(bytes));
    found
}

/// `places`: what is left of the way to each, for those that lead through here.
struct Find<'a, 'f, const N: usize> {
    places: [Option<&'a [&'a str]>; N],
    found: &'f mut [Value; N],
}

impl<const N: usize> Find<'_, '_, N> {
    fn is(self, word: impl Into<Value>) {
        let word = word.into();
        for (_, found) in self.places.iter().zip(self.found).filter(|(place, _)| **place == Some(&[])) {
            found.clone_from(&word);
        }
    }
}

impl<'de, const N: usize> DeserializeSeed<'de> for Find<'_, '_, N> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<(), D::Error> {
        from.deserialize_any(self)
    }
}

impl<'de, const N: usize> Visitor<'de> for Find<'_, '_, N> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON")
    }
    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }
    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }
    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }
    fn visit_u64<E>(self, number: u64) -> Result<(), E> {
        self.is(number);
        Ok(())
    }
    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
    fn visit_str<E>(self, word: &str) -> Result<(), E> {
        self.is(&word[..word.floor_char_boundary(4 * ID_BYTES_MAX)]);
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, items: A) -> Result<(), A::Error> {
        IgnoredAny.visit_seq(items).map(drop)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<(), A::Error> {
        while let Some(places) = fields.next_key_seed(Inside(self.places))? {
            if places.iter().all(Option::is_none) {
                fields.next_value::<IgnoredAny>()?;
            } else {
                fields.next_value_seed(Find { places, found: &mut *self.found })?;
            }
        }
        Ok(())
    }
}

/// A key, as what it leaves of each place.
struct Inside<'a, const N: usize>([Option<&'a [&'a str]>; N]);

impl<'de, 'a, const N: usize> DeserializeSeed<'de> for Inside<'a, N> {
    type Value = [Option<&'a [&'a str]>; N];
    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<Self::Value, D::Error> {
        from.deserialize_str(self)
    }
}
impl<'a, const N: usize> Visitor<'_> for Inside<'a, N> {
    type Value = [Option<&'a [&'a str]>; N];
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a key")
    }
    fn visit_str<E>(self, key: &str) -> Result<Self::Value, E> {
        Ok(self.0.map(|place| place?.split_first().filter(|(first, _)| **first == key).map(|(_, rest)| rest)))
    }
}

/// A struct on the wire, as its fields. `macros::a_struct!` writes this for each. There are many hundreds, and a
/// derived reader is compiled anew for every kind of deserializer it meets; here only `object` is. It takes a
/// `serde_json` reader or `Value`, so TOML is made a `Value` first.
pub(crate) trait Object: Sized {
    /// What is wrong with it if it isn't one.
    fn from_fields(fields: Fields) -> Result<Self, serde_json::Error>;
    fn put_fields<M: SerializeMap>(&self, to: &mut M) -> Result<(), M::Error>;
}

pub(crate) fn read_object<'de, T: Object, D: Deserializer<'de>>(from: D) -> Result<T, D::Error> {
    T::from_fields(Fields::deserialize(from)?).map_err(|error| D::Error::custom(why(&error)))
}
/// (Not as serde's `struct`: `serde_json` would have every field's type compiled once more, for its `RawValue`.)
pub(crate) fn write_object<S: Serializer>(value: &impl Object, to: S) -> Result<S::Ok, S::Error> {
    let mut to = to.serialize_map(None)?;
    value.put_fields(&mut to)?;
    to.end()
}

/// The fields of an object, each still as it is written.
pub(crate) struct Fields(Vec<(String, Box<RawValue>)>);

impl<'de> Deserialize<'de> for Fields {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct Object;
        impl<'de> Visitor<'de> for Object {
            type Value = Fields;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object")
            }
            fn visit_str<E: Error>(self, _: &str) -> Result<Fields, E> {
                Err(E::invalid_type(Unexpected::Other("text"), &self))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut from: A) -> Result<Fields, A::Error> {
                let mut fields = vec![];
                while let Some(field) = from.next_entry()? {
                    fields.push(field);
                }
                Ok(Fields(fields))
            }
        }
        // (`deserialize_map` would show the whole of a text in its error)
        from.deserialize_any(Object)
    }
}

impl Fields {
    fn take(&mut self, name: &'static str) -> Result<Option<Box<RawValue>>, serde_json::Error> {
        let mut named = (0..self.0.len()).filter(|at| self.0[*at].0 == name);
        match (named.next(), named.next()) {
            (Some(_), Some(_)) => Err(Error::duplicate_field(name)),
            (Some(at), None) => Ok(Some(self.0.remove(at).1)),
            (None, _) => Ok(None),
        }
    }
    pub(crate) fn needed<T: DeserializeOwned>(&mut self, name: &'static str) -> Result<T, serde_json::Error> {
        value(&self.take(name)?.ok_or_else(|| Error::missing_field(name))?).map_err(|error| at(name, &error))
    }
    /// `null` is the same as nothing there, except where any JSON can stand: there it is what somebody said.
    pub(crate) fn optional<T: DeserializeOwned + 'static>(&mut self, name: &'static str) -> Result<Option<T>, serde_json::Error> {
        let any = TypeId::of::<T>() == TypeId::of::<Json>();
        self.take(name)?.filter(|raw| any || raw.get() != "null").map(|raw| value(&raw).map_err(|error| at(name, &error))).transpose()
    }
    /// It may be missing, but nothing else may stand there: not even `null`.
    pub(crate) fn needed_if_there<T: DeserializeOwned>(&mut self, name: &'static str) -> Result<Option<T>, serde_json::Error> {
        self.take(name)?.map(|raw| value(&raw).map_err(|error| at(name, &error))).transpose()
    }
    /// For whoever doesn't mind what else it could be.
    pub(crate) fn get<T: DeserializeOwned>(&self, name: &str) -> Option<T> {
        self.0.iter().find(|(field, _)| field == name).and_then(|(_, raw)| value(raw).ok())
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// Which one of these it is, if it is one and nothing else.
    pub(crate) fn only_one_of(&self, names: &'static [&'static str]) -> Result<&'static str, serde_json::Error> {
        let known = |field: &str| names.iter().find(|name| **name == field);
        match &self.0[..] {
            [(field, _)] => known(field).copied().ok_or_else(|| Error::unknown_field(short(field), names)),
            _ => Err(Error::custom(format_args!("say one of {}, and only one", names.join(", ")))),
        }
    }
    /// Refuses a field that nobody took.
    pub(crate) fn no_others(&self, known: &'static [&'static str]) -> Result<(), serde_json::Error> {
        self.0.first().map_or(Ok(()), |(name, _)| Err(Error::unknown_field(short(name), known)))
    }
}

/// The words of a `choice!`: `AppTabs` is `app_tabs`.
pub(crate) fn snake_case(names: &[&str]) -> Vec<&'static str> {
    let word = |name: &&str| name.char_indices().flat_map(|(at, c)| (at > 0 && c.is_ascii_uppercase()).then_some('_').into_iter().chain([c.to_ascii_lowercase()])).collect::<String>();
    // (made once for each type, and there as long as it is)
    names.iter().map(|name| &*word(name).leak()).collect()
}

/// One of the words that a type has a list of.
pub(crate) fn read_word<'de, T, D: Deserializer<'de>>(from: D, find: fn(&str) -> Option<T>, words: &'static [&'static str]) -> Result<T, D::Error> {
    let word = String::deserialize(from)?;
    find(&word).ok_or_else(|| D::Error::unknown_variant(short(&word), words))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const SMALL: JsonLimits = JsonLimits { depth: 3, keys: 4 };

    #[test]
    fn what_is_somebody_elses_stays_as_it_was_written() {
        let text = r#"{ "b":18446744073709551617, "a":[1.0,  1e2,"\u00e9"] }"#;
        let json: Json = read(text.as_bytes(), JsonLimits { depth: 9, keys: 9 }).unwrap();
        assert_eq!((json.text(), serde_json::to_string(&json).unwrap().as_str()), (text, text));
    }

    /// Also where nobody checked the whole first: `Json::read`.
    #[test]
    fn a_field_twice_is_refused_by_the_type_itself() {
        let read = |text: &str| parse::<crate::message::Ping>(text.as_bytes()).map_err(|error| why(&error));
        assert!(read(r#"{"n":1}"#).is_ok());
        assert_eq!(read(r#"{"n":1,"n":1}"#), Err("duplicate field `n`".into()));
    }

    #[test]
    fn a_word_is_found_by_its_place_alone() {
        let look = |text: &str| words(text.as_bytes(), [&["type"], &["command", "type"], &["n"]]).map(|word| word.to_string());
        assert_eq!(look(r#"{"x":{"type":"no"},"command":{"a":[{"type":"no"}],"\u0074ype":"tab.close"},"type":"command","n":7}"#), ["\"command\"", "\"tab.close\"", "7"]);
        for none in ["[]", "7", "{}", r#"["command",{"type":"no"}]"#, r#"{"type":{"type":"no"},"command":"type","n":[7]}"#, r#"{"type":null,"command":[{"type":"no"}],"n":-7}"#] {
            assert_eq!(look(none), ["null"; 3], "{none}");
        }
        let [long] = words(format!("{{\"id\":\"{}\"}}", "ä".repeat(1 << 20)).as_bytes(), [&["id"]]);
        assert_eq!(long.as_str().unwrap().len(), 4 * ID_BYTES_MAX);
    }

    fn refusal(text: impl AsRef<[u8]>) -> String {
        check(text.as_ref(), SMALL).expect_err("refused").0
    }

    #[test]
    fn at_each_limit_and_one_past_it() {
        assert_eq!(check(b"[[[1]]]", SMALL), Ok(()));
        assert!(refusal("[[[[1]]]]").contains("nested too deeply"));
        assert!(refusal(r#"{"a":{"a":{"a":{}}}}"#).contains("nested too deeply"));
        assert_eq!(check(br#"{"a":1,"b":{"a":1,"b":2}}"#, SMALL), Ok(()));
        assert!(refusal(r#"[{"a":1,"b":2},{"a":1,"b":2,"c":3}]"#).contains("too many keys"));
    }

    /// A number that no program here can hold may mean something to whom it is for. Who wants a number of it is told no.
    #[test]
    fn a_number_can_be_larger_than_ours() {
        let json: Json = read(b"[1e400,-1e999]", SMALL).unwrap();
        assert_eq!(json.text(), "[1e400,-1e999]");
        assert!(read::<Vec<f64>>(b"[1e400]", SMALL).is_err() && read::<Value>(b"[1e400]", SMALL).is_err());
    }

    #[test]
    fn hostile_text_is_refused() {
        assert!(refusal(r#"{"a":1,"a":2}"#).contains("twice"));
        assert!(refusal(r#"{"a":1,"\u0061":2}"#).contains("twice"), "however the key is spelled");
        assert_eq!(check_quietly(br#"{"a":{"secret":1,"\u0073ecret":2}}"#, SMALL).unwrap_err().0, "a key twice in one object, at byte 17");
        assert_eq!(check_quietly(b"[[[[1]]]]", SMALL), check(b"[[[[1]]]]", SMALL));
        for bad in ["", " ", "{", "[1,]", "{\"a\"}", "1 2", "{} {}", "nul", "1e", "\"\n\"", "'a'", "// a\n1", "0x10", "NaN", "\"\\ud800\""] {
            refusal(bad);
        }
        refusal(b"\"\xff\xfe\"");
        refusal(b"{\"\xc3\x28\":1}");
        // Deep enough to end the stack of a reader that counts nothing.
        refusal("[".repeat(1 << 20));
        refusal("{\"a\":".repeat(1 << 20));
    }

    fn any_json() -> impl Strategy<Value = Value> {
        let leaf = prop_oneof![Just(Value::Null), any::<bool>().prop_map(Value::from), any::<i64>().prop_map(Value::from), ".{0,8}".prop_map(Value::from)];
        leaf.prop_recursive(6, 64, 6, |inner| {
            prop_oneof![
                proptest::collection::vec(inner.clone(), 0..6).prop_map(Value::from),
                proptest::collection::btree_map(".{0,4}", inner, 0..6).prop_map(|map| Value::Object(map.into_iter().collect())),
            ]
        })
    }

    fn measure(value: &Value) -> (u32, u32) {
        let inside: Vec<_> = match value {
            Value::Array(items) => items.iter().map(measure).collect(),
            Value::Object(map) => map.values().map(measure).collect(),
            _ => return (0, 0),
        };
        let own = value.as_object().map_or(0, |map| map.len() as u32);
        (1 + inside.iter().map(|i| i.0).max().unwrap_or(0), own + inside.iter().map(|i| i.1).sum::<u32>())
    }

    proptest! {
        #[test]
        fn exactly_what_fits_is_read(value in any_json(), depth in 0u32..8, keys in 0u32..40) {
            let text = serde_json::to_vec(&value).unwrap();
            let fits = measure(&value) <= (depth, u32::MAX) && measure(&value).1 <= keys;
            let read = read::<Value>(&text, JsonLimits { depth, keys });
            prop_assert_eq!(read.is_ok(), fits);
            if let Ok(same) = read { prop_assert_eq!(same, value); }
        }

        #[test]
        fn no_bytes_make_it_panic(bytes in proptest::collection::vec(any::<u8>(), 0..200)) {
            let _ = check(&bytes, SMALL);
        }
    }
}
