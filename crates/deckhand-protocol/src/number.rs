//! Whole numbers on the wire. JavaScript keeps one exactly up to 2^53 - 1 and rounds a larger one without a
//! word, so a wire type can't hold a `u64` at all (it has no `HasIds`, and doesn't compile). It holds one of:
//!
//! - `Count`: how many, how far, how long. A JSON number, and never above 2^53 - 1.
//! - `Serial`: a number that can be anything up to 2^64 - 1. Its digits as a text.
//! - `text::Wall`: a moment, within what a `Count` can be.
//!
//! `u32` and smaller always fit.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};

use crate::id::{BadId, as_text, export_as, no_ids};

/// How many, how far, how long: exact in JavaScript, too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize)]
#[serde(transparent)]
pub struct Count(u64);

impl Count {
    pub const MAX: Self = Self((1 << 53) - 1);
    pub const fn new(n: u64) -> Option<Self> {
        if n <= Self::MAX.0 { Some(Self(n)) } else { None }
    }
    pub const fn get(self) -> u64 {
        self.0
    }
}
impl From<u32> for Count {
    fn from(n: u32) -> Self {
        Self(n.into())
    }
}
impl fmt::Display for Count {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl<'de> Deserialize<'de> for Count {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        Self::new(u64::deserialize(from)?).ok_or_else(|| D::Error::custom("a number over 2^53 - 1"))
    }
}
export_as!(Count, "Count", "number", { "type": "integer", "minimum": 0, "maximum": Count::MAX.0 });
no_ids!(Count);

/// A number that can be too large for JavaScript: its digits as a text, on the wire and in keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Serial(pub u64);

impl fmt::Display for Serial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl FromStr for Serial {
    type Err = BadId;
    fn from_str(text: &str) -> Result<Self, BadId> {
        let serial = text.parse().ok().map(Self).filter(|serial| serial.to_string() == text);
        serial.ok_or_else(|| BadId(format!("a serial is a number in digits, not {:?}", text.chars().take(40).collect::<String>())))
    }
}
as_text!(Serial, "^(0|[1-9][0-9]{0,19})$");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_count_ends_where_javascript_does() {
        let read = serde_json::from_str::<Count>;
        assert_eq!(read("9007199254740991").unwrap(), Count::MAX);
        assert!(read("9007199254740992").is_err() && read("-1").is_err() && read("1.5").is_err() && read("\"1\"").is_err());
        assert_eq!((Count::new(Count::MAX.get()), Count::new(Count::MAX.get() + 1)), (Some(Count::MAX), None));
    }

    #[test]
    fn a_serial_keeps_every_digit() {
        for n in [0, 9_007_199_254_740_993, u64::MAX] {
            let json = serde_json::to_string(&Serial(n)).unwrap();
            assert_eq!(json, format!("\"{n}\""));
            assert_eq!(serde_json::from_str::<Serial>(&json).unwrap(), Serial(n));
        }
        for bad in ["1", "\"\"", "\"01\"", "\"+1\"", "\"-1\"", "\"18446744073709551616\"", "\"1 \""] {
            assert!(serde_json::from_str::<Serial>(bad).is_err(), "{bad}");
        }
    }
}
