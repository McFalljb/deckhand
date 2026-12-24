//! Which versions can talk to each other. An agent's integration outlives an update of Deckhand, and two
//! machines are updated one after the other, so each side says the newest protocol it speaks and the
//! oldest it still understands.
//!
//! Two builds of one protocol needn't be the same. This may be added without a new protocol, and nothing else
//! (`version::tests::what_may_be_added` adds one of each):
//!
//! | New | Whoever doesn't know it |
//! |---|---|
//! | a kind of frame | skips the frame |
//! | a message of the core | skips it: `FromCore::Skip` |
//! | an event | the same |
//! | a view | doesn't ask for it, and leaves out one it is sent |
//! | a field in what the core sends (`wire!`) | reads the rest |
//! | a command | the client: `OrNew::New` wherever it is named, and it answers a `call` with it (`FromCore::Answer`). The core: `unknown_command` |
//! | a setting | leaves it out of the list (`Known`) |
//! | a field in what a client sends (`args!`) | the core refuses the message and names the field: nothing is left out unseen |
//! | an error code | `ErrorCode::Unrecognised`, with the sentence |
//! | a refusal's detail, or a setting that would lift it | reads the code and the sentence without it |
//!
//! Everything else needs a new protocol, spoken only when both sides know it: a message of a client or a kind of
//! one, a word of a `choice!`, a kind in a `union!`, a field that has to be there, any field in a type that both
//! sides send (`args!` in a view, like a service's spec), or another meaning of something there is.

use crate::macros::args;

/// A name out of a list that grows: a later build's is kept as it is written.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "export", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum OrNew<T> {
    Known(T),
    New(String),
}

impl<T: Copy> OrNew<T> {
    pub fn known(&self) -> Option<T> {
        match self {
            Self::Known(name) => Some(*name),
            Self::New(_) => None,
        }
    }
}
impl<T> From<T> for OrNew<T> {
    fn from(name: T) -> Self {
        Self::Known(name)
    }
}
impl<T> crate::id::HasIds for OrNew<T> {
    fn each_id(&mut self, _: crate::id::SeeId<'_>) {}
}
#[cfg(feature = "export")]
impl<T: ts_rs::TS + 'static> ts_rs::TS for OrNew<T> {
    type WithoutGenerics = Self;
    type OptionInnerType = Self;
    fn name(cfg: &ts_rs::Config) -> String {
        format!("({} | (string & {{}}))", T::name(cfg))
    }
    fn inline(cfg: &ts_rs::Config) -> String {
        Self::name(cfg)
    }
    fn visit_dependencies(visitor: &mut impl ts_rs::TypeVisitor) {
        Self::visit_generics(visitor);
    }
    fn visit_generics(visitor: &mut impl ts_rs::TypeVisitor) {
        visitor.visit::<T>();
        T::visit_generics(visitor);
    }
}
#[cfg(test)]
impl<T: crate::sample::Sample> crate::sample::Sample for OrNew<T> {
    fn sample(from: &mut crate::sample::Source) -> Self {
        if from.byte() < 200 { Self::Known(T::sample(from)) } else { Self::New("later.thing".into()) }
    }
}

/// A list of what a later build has more kinds of, like the settings: one that can't be read is left out.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "export", derive(schemars::JsonSchema), schemars(inline))]
#[serde(transparent)]
pub struct Known<T>(pub Vec<T>);

impl<'de, T: serde::de::DeserializeOwned> serde::Deserialize<'de> for Known<T> {
    fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let all = Vec::<crate::json::Json>::deserialize(from)?;
        Ok(Self(all.iter().filter_map(|one| one.read().ok()).collect()))
    }
}
impl<T: crate::id::HasIds> crate::id::HasIds for Known<T> {
    fn each_id(&mut self, see: crate::id::SeeId<'_>) {
        self.0.each_id(see);
    }
}
#[cfg(feature = "export")]
impl<T: ts_rs::TS + 'static> ts_rs::TS for Known<T> {
    type WithoutGenerics = Self;
    type OptionInnerType = Self;
    fn name(cfg: &ts_rs::Config) -> String {
        Vec::<T>::name(cfg)
    }
    fn inline(cfg: &ts_rs::Config) -> String {
        Vec::<T>::inline(cfg)
    }
    fn visit_dependencies(visitor: &mut impl ts_rs::TypeVisitor) {
        Self::visit_generics(visitor);
    }
    fn visit_generics(visitor: &mut impl ts_rs::TypeVisitor) {
        visitor.visit::<T>();
        T::visit_generics(visitor);
    }
}
#[cfg(test)]
impl<T: crate::sample::Sample> crate::sample::Sample for Known<T> {
    fn sample(from: &mut crate::sample::Source) -> Self {
        Self(crate::sample::Sample::sample(from))
    }
}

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
    use crate::{
        command::CommandName,
        error::{ErrorCode, Refusal},
        frame::Frame,
        limits::FRAME_BYTES_MAX,
        message::{CoreMessage, FromCore, read_client, read_core},
    };
    use proptest::prelude::*;
    use serde_json::{Value, json};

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

    /// Every line of the table above, with something made up.
    #[test]
    fn what_may_be_added() {
        let core = |message: Value| {
            read_core(&serde_json::to_vec(&message).unwrap()).map(|read| match read {
                FromCore::Message(message) => Some(message),
                FromCore::Skip => None,
                FromCore::Answer(answer) => panic!("{answer:?}"),
            })
        };
        let client = |message: Value| read_client(&serde_json::to_vec(&message).unwrap()).map_err(|bad| (bad.refusal.code(), bad.refusal.message().to_string()));
        let frame = [&[0, 0, 0, 0, 99, 2, 0, 0, 0][..], b"??"].concat();
        assert!(matches!(Frame::split(&frame, FRAME_BYTES_MAX), Ok(Some((Frame::Unknown { kind: 99, .. }, 11)))));

        assert_eq!(core(json!({ "type": "sung", "song": 1 })), Ok(None), "a message");
        let event = |what: Value| core(json!({ "type": "event", "seq": 1, "at": 1, "what": what }));
        assert_eq!(event(json!({ "event": "moon.rose", "phase": 3 })), Ok(None), "an event");
        assert!(event(json!({ "event": "core.tick", "phase": 3 })).unwrap().is_some());
        assert!(event(json!({ "event": "tab.exited" })).is_err(), "one we know, and it lacks something");
        assert!(core(json!({ "song": 1 })).is_err() && core(json!({ "type": 1 })).is_err());

        let at = json!({ "epoch": "1", "rev": 1 });
        for views in [json!({ "weather": { "rain": true } }), json!({ "desk": { "home_open": true, "left_tab": "files", "mood": "good" } })] {
            assert!(core(json!({ "type": "view.full", "at": at, "views": views })).unwrap().is_some(), "a view, or a field of one: {views}");
        }

        let welcome = json!({ "type": "welcome", "protocol": 2, "core": { "machine": "3f9a0c11d2e4b5a6", "name": "desk", "epoch": "1", "os": "linux", "arch": "x86_64", "managed": true },
            "store_epoch": "0000000000000003", "caller": { "kind": "user_here" }, "commands": ["tab.close", "moon.land"], "weather": 1 });
        let Ok(Some(CoreMessage::Welcome(welcome))) = core(welcome) else { panic!("a command") };
        assert!(welcome.has(CommandName::TabClose) && !welcome.has(CommandName::TabFocus));
        assert_eq!(welcome.commands[1], OrNew::New("moon.land".into()));
        assert!(event(json!({ "event": "command", "command": "moon.land", "by": { "kind": "user_here" }, "ok": true })).unwrap().is_some());
        let ask = |command: Value| client(json!({ "type": "command", "id": "req_0000000000000003_0000000000000001_1", "command": command })).map(drop).unwrap_err();
        assert_eq!(ask(json!({ "type": "moon.land" })).0, ErrorCode::UnknownCommand);
        let (code, why) = ask(json!({ "type": "tab.close", "tab": "tab_1", "softly": true }));
        assert!(code == ErrorCode::BadArguments && why.contains("softly"), "a field of a client: {why}");

        let refusal = |refusal: Value| serde_json::from_value::<Refusal>(refusal).unwrap();
        assert_eq!(refusal(json!({ "code": "moon_full", "message": "No." })), Refusal::new(ErrorCode::Unrecognised, "No."));
        let new_parts = [
            json!({ "detail": { "kind": "moon", "phase": 3 } }),
            json!({ "detail": { "kind": "quota" } }),
            json!({ "detail": 3 }),
            json!({ "lift": { "setting": { "kind": "moon" } } }),
            json!({ "weather": 1 }),
        ];
        for new in new_parts {
            for code in [ErrorCode::NotPermitted, ErrorCode::NotFound] {
                let mut sent = json!({ "code": code, "message": "No." });
                sent.as_object_mut().unwrap().extend(new.as_object().unwrap().clone());
                let read = refusal(sent);
                assert_eq!((read.code(), read.message(), read.detail(), read.lift()), (code, "No.", None, None), "{new}");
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
