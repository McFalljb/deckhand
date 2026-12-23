//! Which versions can talk to each other. An agent's integration outlives an update of Deckhand, and two
//! machines are updated one after the other, so each side says the newest protocol it speaks and the
//! oldest it still understands.

use crate::macros::args;

/// The protocol of this build. v1's was 1.
pub const PROTOCOL: Protocol = Protocol { speaks: 2, accepts: 2 };

args! {
    /// The newest protocol a side speaks and the oldest it still understands.
    #[derive(Copy, Eq)]
    pub struct Protocol { speaks: u16, accepts: u16 }
}

/// Who has to be updated before the two can talk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skew {
    TheyAreOlder,
    TheyAreNewer,
}

impl Protocol {
    /// The protocol both sides use. The two sides come to the same answer.
    pub fn agree(self, theirs: Self) -> Result<u16, Skew> {
        let both = self.speaks.min(theirs.speaks);
        if both < self.accepts {
            Err(Skew::TheyAreOlder)
        } else if both < theirs.accepts {
            Err(Skew::TheyAreNewer)
        } else {
            Ok(both)
        }
    }
}

/// A release, `2.3.1`. A development build has none, and is never compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Release {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl Release {
    /// Digits only, no leading zeros. Anything else isn't a release.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|part| {
            let plain = !part.is_empty() && part.len() <= 9 && part.bytes().all(|b| b.is_ascii_digit());
            (plain && (part.len() == 1 || !part.starts_with('0'))).then(|| part.parse().ok()).flatten()
        });
        let release = Self { major: parts.next()??, minor: parts.next()??, patch: parts.next()?? };
        parts.next().is_none().then_some(release)
    }
}

/// The newest window that used these sessions. An older one is refused, since it may not understand what
/// the newer one stored, unless the user lowers the floor from an attached window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WindowFloor(pub Option<Release>);

impl WindowFloor {
    /// Once there is a floor, a window without a release can't show that it is new enough.
    pub fn allows(self, window: Option<Release>) -> bool {
        self.0.is_none() || window >= self.0
    }
    /// The floor after this window attached: never lower.
    pub fn raised(self, window: Option<Release>) -> Self {
        Self(self.0.max(window))
    }
    /// The user chose an older window. Raising is not what this is for, so it is refused.
    pub fn lowered(self, to: Release) -> Option<Self> {
        (Some(to) <= self.0).then_some(Self(Some(to)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn both_sides_agree(a in 0u16..6, a_down in 0u16..6, b in 0u16..6, b_down in 0u16..6) {
            let ours = Protocol { speaks: a, accepts: a.saturating_sub(a_down) };
            let theirs = Protocol { speaks: b, accepts: b.saturating_sub(b_down) };
            match (ours.agree(theirs), theirs.agree(ours)) {
                (Ok(x), Ok(y)) => {
                    prop_assert_eq!(x, y);
                    prop_assert!(x >= ours.accepts && x >= theirs.accepts && x <= ours.speaks && x <= theirs.speaks);
                }
                (Err(Skew::TheyAreOlder), Err(Skew::TheyAreNewer)) | (Err(Skew::TheyAreNewer), Err(Skew::TheyAreOlder)) => {}
                other => prop_assert!(false, "{:?}", other),
            }
        }
    }

    #[test]
    fn a_release_is_three_plain_numbers() {
        assert_eq!(Release::parse("2.10.3"), Some(Release { major: 2, minor: 10, patch: 3 }));
        for bad in ["", "2", "2.1", "2.1.", ".2.1", "2.1.3.4", "2.1.x", "02.1.3", "2.1.3-beta", " 2.1.3", "2.1.3 ", "v2.1.3", "2.-1.3", "2.+1.3", "2.1.9999999999", "2.1.٣"] {
            assert_eq!(Release::parse(bad), None, "{bad}");
        }
        assert!(Release::parse("2.10.0") > Release::parse("2.9.9"));
    }

    #[test]
    fn the_floor_only_falls_when_the_user_says_so() {
        let v = |s| Release::parse(s);
        let none = WindowFloor::default();
        assert!(none.allows(v("0.1.0")) && none.allows(None));
        let floor = none.raised(v("2.3.0"));
        assert_eq!(floor.raised(v("2.2.9")), floor);
        assert_eq!(floor.raised(None), floor);
        assert!(floor.allows(v("2.3.0")) && floor.allows(v("2.4.0")));
        assert!(!floor.allows(v("2.2.9")) && !floor.allows(None));
        assert_eq!(floor.lowered(v("2.2.0").unwrap()), Some(WindowFloor(v("2.2.0"))));
        assert_eq!(floor.lowered(v("2.4.0").unwrap()), None);
        assert_eq!(none.lowered(v("2.0.0").unwrap()), None, "there is nothing to lower");
    }
}
