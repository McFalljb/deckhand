//! Whole numbers on the wire. JavaScript keeps one exactly up to 2^53 - 1 and rounds a larger one without a
//! word, so a wire type can't hold a `u64` at all (it has no `HasIds`, and doesn't compile). It holds one of:
//!
//! - `Count`: how many, how far, how long. A JSON number, and never above 2^53 - 1.
//! - `Positive`: the same, from 1 on, for what makes no sense as 0: a line, a version, how many at most, how long.
//! - `TimerMs`: how long a timer lasts that an agent sets.
//! - `Serial`: a larger one, or one that is a key. Its digits as a text.
//! - `text::Wall`: a moment, within what a `Count` can be.
//!
//! `u32` and smaller always fit.
//!
//! **A number written as a text has at most 19 digits,** here and in ids. Every such number is a `u64`, so a pattern can
//! say exactly which texts are one: `[1-9][0-9]{0,18}`, and `0` for a `Serial`.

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
    /// So many more. The largest that there is stays what it is: whoever counts as far says that there are at least as many.
    pub fn plus(self, more: u64) -> Self {
        Self(self.0.saturating_add(more).min(Self::MAX.0))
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

/// From 1 on: a line's number, a version, how many at most, how long in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct Positive(u32);

impl Positive {
    pub const fn new(n: u32) -> Option<Self> {
        if n > 0 { Some(Self(n)) } else { None }
    }
    pub const fn get(self) -> u32 {
        self.0
    }
}
impl fmt::Display for Positive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl<'de> Deserialize<'de> for Positive {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        u32::deserialize(from).ok().and_then(Self::new).ok_or_else(|| D::Error::custom("a whole number from 1 to 4294967295"))
    }
}
export_as!(Positive, "Positive", "number", { "type": "integer", "minimum": 1, "maximum": u32::MAX });
no_ids!(Positive);

/// From a minute to an hour, in milliseconds: how long a timer lasts that an agent sets. Any other number is refused with both, and
/// not made to fit, so that whoever asked for a day doesn't wait for one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct TimerMs(u32);

impl TimerMs {
    pub const MIN: Self = Self(60_000);
    pub const MAX: Self = Self(3_600_000);
    pub const fn new(ms: u32) -> Option<Self> {
        if Self::MIN.0 <= ms && ms <= Self::MAX.0 { Some(Self(ms)) } else { None }
    }
    pub const fn get(self) -> u32 {
        self.0
    }
}
impl<'de> Deserialize<'de> for TimerMs {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        u32::deserialize(from).ok().and_then(Self::new).ok_or_else(|| D::Error::custom("a timer lasts from 60000 to 3600000 milliseconds"))
    }
}
export_as!(TimerMs, "TimerMs", "number", { "type": "integer", "minimum": TimerMs::MIN.0, "maximum": TimerMs::MAX.0 });
no_ids!(TimerMs);

/// The largest number of 19 digits.
pub(crate) const DIGITS_MAX: u64 = 9_999_999_999_999_999_999;
/// A number from its digits, without a zero before them.
pub(crate) fn digits(text: &str) -> Option<u64> {
    let plain = text.len() <= 19 && text.bytes().all(|b| b.is_ascii_digit()) && (text == "0" || !text.starts_with('0'));
    plain.then(|| text.parse().ok()).flatten()
}

/// A number that can be too large for JavaScript, or is a key: its digits as a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Serial(u64);

impl Serial {
    pub const MAX: Self = Self(DIGITS_MAX);
    pub const fn new(n: u64) -> Option<Self> {
        if n <= DIGITS_MAX { Some(Self(n)) } else { None }
    }
    /// One out of all there are, from random bits.
    pub const fn random(bits: u64) -> Self {
        Self(bits % (DIGITS_MAX + 1))
    }
    pub const fn get(self) -> u64 {
        self.0
    }
}
impl From<u32> for Serial {
    fn from(n: u32) -> Self {
        Self(n.into())
    }
}
impl fmt::Display for Serial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl FromStr for Serial {
    type Err = BadId;
    fn from_str(text: &str) -> Result<Self, BadId> {
        digits(text).map(Self).ok_or_else(|| BadId(format!("a serial is a number in digits, not {:?}", text.chars().take(40).collect::<String>())))
    }
}
as_text!(Serial, "^(0|[1-9][0-9]{0,18})$");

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
    fn a_timer_is_refused_with_both_its_ends() {
        let read = serde_json::from_str::<TimerMs>;
        assert_eq!(["60000", "3600000"].map(|ms| read(ms).unwrap()), [TimerMs::MIN, TimerMs::MAX]);
        for bad in ["0", "59999", "3600001", "86400000", "4294967296", "-60000", "60000.5"] {
            let why = read(bad).unwrap_err().to_string();
            assert!(["60000", "3600000"].iter().all(|end| why.contains(end)), "{bad}: {why}");
        }
    }

    #[test]
    fn a_serial_keeps_every_digit() {
        for n in [0, 9_007_199_254_740_993, DIGITS_MAX] {
            let json = serde_json::to_string(&Serial::new(n)).unwrap();
            assert_eq!(json, format!("\"{n}\""));
            assert_eq!(serde_json::from_str::<Serial>(&json).ok(), Serial::new(n));
        }
        assert_eq!((Serial::new(DIGITS_MAX + 1), DIGITS_MAX.to_string().len(), (DIGITS_MAX + 1).to_string().len()), (None, 19, 20));
        assert_eq!([DIGITS_MAX, DIGITS_MAX + 1, u64::MAX].map(|bits| Serial::random(bits).get()), [DIGITS_MAX, 0, u64::MAX - DIGITS_MAX - 1]);
        for bad in ["1", "\"\"", "\"01\"", "\"+1\"", "\"-1\"", "\"10000000000000000000\"", "\"18446744073709551616\"", "\"1 \""] {
            assert!(serde_json::from_str::<Serial>(bad).is_err(), "{bad}");
        }
    }
}
