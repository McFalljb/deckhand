//! Reading JSON that somebody else wrote: a client, a page, another machine. It is checked whole before
//! anything is built from it: nesting, how many keys, and no key twice. Two readers of `{"a":1,"a":2}`
//! can disagree on what it says, so nobody gets to send it.

use std::{collections::BTreeSet, fmt};

use serde::de::{DeserializeOwned, DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};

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
    Ok(serde_json::from_slice(bytes)?)
}

/// Whether `bytes` are one JSON value within the limits, with no key twice in an object.
pub fn check(bytes: &[u8], limits: JsonLimits) -> Result<(), BadJson> {
    let mut json = serde_json::Deserializer::from_slice(bytes);
    let mut keys = limits.keys;
    Walk { depth: limits.depth, keys: &mut keys }.deserialize(&mut json)?;
    Ok(json.end()?)
}

struct Walk<'k> {
    depth: u32,
    keys: &'k mut u32,
}

impl Walk<'_> {
    fn inside<E: Error>(&mut self) -> Result<Walk<'_>, E> {
        let depth = self.depth.checked_sub(1).ok_or_else(|| E::custom("nested too deeply"))?;
        Ok(Walk { depth, keys: self.keys })
    }
}

impl<'de> DeserializeSeed<'de> for Walk<'_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<(), D::Error> {
        from.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Walk<'_> {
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
    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }
    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
    fn visit_str<E>(self, _: &str) -> Result<(), E> {
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(mut self, mut items: A) -> Result<(), A::Error> {
        let inside = self.inside()?;
        while items.next_element_seed(Walk { depth: inside.depth, keys: &mut *inside.keys })?.is_some() {}
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(mut self, mut fields: A) -> Result<(), A::Error> {
        let inside = self.inside()?;
        let mut seen = BTreeSet::new();
        while let Some(key) = fields.next_key::<String>()? {
            *inside.keys = inside.keys.checked_sub(1).ok_or_else(|| Error::custom("too many keys"))?;
            fields.next_value_seed(Walk { depth: inside.depth, keys: &mut *inside.keys })?;
            if let Some(twice) = seen.replace(key) {
                return Err(Error::custom(format_args!("the key {twice:?} twice in one object")));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::Value;

    const SMALL: JsonLimits = JsonLimits { depth: 3, keys: 4 };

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

    #[test]
    fn hostile_text_is_refused() {
        assert!(refusal(r#"{"a":1,"a":2}"#).contains("twice"));
        assert!(refusal(r#"{"a":1,"\u0061":2}"#).contains("twice"), "however the key is spelled");
        for bad in ["", " ", "{", "[1,]", "{\"a\"}", "1 2", "{} {}", "nul", "1e999", "\"\n\"", "'a'", "// a\n1", "0x10", "NaN", "\"\\ud800\""] {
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
