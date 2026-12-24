//! How a note, or a place in an old chat, is named. What search prints is what the other commands take, and
//! a note's name carries its revision, so nobody changes a text they haven't seen.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};

use crate::id::{BadId, ConversationId, HasIds, NoteId, SeeId, SkillId, export_text, hex};

/// The start of the hash of a note's line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NoteRev(pub [u8; 4]);

/// A note as it was seen: `note_k3x9#9f3c01aa`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NoteRef {
    pub note: NoteId,
    pub rev: NoteRev,
}

impl fmt::Display for NoteRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{:08x}", self.note, u32::from_be_bytes(self.rev.0))
    }
}
impl FromStr for NoteRef {
    type Err = BadId;
    fn from_str(text: &str) -> Result<Self, BadId> {
        let Some((note, rev)) = text.split_once('#') else {
            let _: NoteId = text.parse()?;
            return Err(BadId(format!("{text:?} is without its revision: copy the whole id, #… included")));
        };
        let rev = hex(rev).ok_or_else(|| BadId(format!("a revision is 8 digits 0-9 a-f, not {rev:?}")))?;
        Ok(Self { note: note.parse()?, rev: NoteRev(rev) })
    }
}

/// Something memory can open.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum MemoryRef {
    /// Any revision: reading an older one shows what is there now.
    Note(NoteId, Option<NoteRev>),
    /// `skill_deploy`
    Skill(SkillId),
    /// A chat's outline, or some of its turns: `conv_0199ab#12-30`.
    Chat(ConversationId, Option<Turns>),
    /// How v1 named a chat in a note's sources: `sess_` and 16 digits.
    V1Chat([u8; 8]),
}

/// From the first to the last, both included, counted from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Turns {
    first: u32,
    last: u32,
}

impl Turns {
    pub fn new(first: u32, last: u32) -> Option<Self> {
        (first >= 1 && first <= last).then_some(Self { first, last })
    }
    pub fn first(self) -> u32 {
        self.first
    }
    pub fn last(self) -> u32 {
        self.last
    }
}

impl fmt::Display for MemoryRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Note(note, None) => note.fmt(f),
            Self::Note(note, Some(rev)) => NoteRef { note: note.clone(), rev: *rev }.fmt(f),
            Self::Skill(skill) => write!(f, "skill_{skill}"),
            Self::Chat(chat, None) => chat.fmt(f),
            Self::Chat(chat, Some(turns)) => write!(f, "{chat}#{}-{}", turns.first, turns.last),
            Self::V1Chat(chat) => write!(f, "sess_{:016x}", u64::from_be_bytes(*chat)),
        }
    }
}
impl FromStr for MemoryRef {
    type Err = BadId;
    fn from_str(text: &str) -> Result<Self, BadId> {
        if text.starts_with("note_") {
            return match text.contains('#') {
                true => text.parse().map(|NoteRef { note, rev }| Self::Note(note, Some(rev))),
                false => text.parse().map(|note| Self::Note(note, None)),
            };
        }
        if let Some(skill) = text.strip_prefix("skill_") {
            return skill.parse().map(Self::Skill);
        }
        if let Some(chat) = text.strip_prefix("sess_").and_then(hex) {
            return Ok(Self::V1Chat(chat));
        }
        let Some((chat, turns)) = text.split_once('#') else {
            return text.parse().map(|chat| Self::Chat(chat, None)).map_err(|BadId(why)| BadId(format!("{why}. Copy an id from memory search")));
        };
        let number = |digits: &str| digits.bytes().all(|b| b.is_ascii_digit()).then(|| digits.parse().ok()).flatten();
        let turns = turns.split_once('-').and_then(|(first, last)| Turns::new(number(first)?, number(last)?));
        let turns = turns.ok_or_else(|| BadId(format!("the turns of a chat are like #12-30, not in {text:?}")))?;
        Ok(Self::Chat(chat.parse()?, Some(turns)))
    }
}

macro_rules! refs {
    ($($t:ident $typescript:literal $pattern:literal;)*) => { $(
        impl Serialize for $t {
            fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> { to.collect_str(self) }
        }
        impl<'de> Deserialize<'de> for $t {
            fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
                String::deserialize(from)?.parse().map_err(D::Error::custom)
            }
        }
        export_text!($t, stringify!($t), $typescript, $pattern);
    )* };
}
refs! {
    NoteRef "`note_${string}#${string}`" "^note_[^#]+#[0-9a-f]{8}$";
    MemoryRef "`note_${string}` | `skill_${string}` | `conv_${string}` | `sess_${string}`" "^(note|skill|conv|sess)_";
}
impl HasIds for NoteRef {
    fn each_id(&mut self, see: SeeId<'_>) {
        self.note.each_id(see);
    }
}
impl HasIds for MemoryRef {
    fn each_id(&mut self, see: SeeId<'_>) {
        match self {
            Self::Note(note, _) => note.each_id(see),
            Self::Skill(skill) => skill.each_id(see),
            Self::Chat(chat, _) => chat.each_id(see),
            Self::V1Chat(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::{Sample, Source};

    impl Sample for NoteRef {
        fn sample(from: &mut Source) -> Self {
            Self { note: Sample::sample(from), rev: NoteRev([from.byte(); 4]) }
        }
    }
    impl Sample for MemoryRef {
        fn sample(from: &mut Source) -> Self {
            match from.byte() % 4 {
                0 => Self::Note(Sample::sample(from), bool::sample(from).then_some(NoteRev([1, 2, 3, 0xff]))),
                1 => Self::Skill(Sample::sample(from)),
                2 => Self::Chat(Sample::sample(from), bool::sample(from).then(|| Turns::new(12, 30).unwrap())),
                _ => Self::V1Chat([from.byte(); 8]),
            }
        }
    }

    #[test]
    fn a_change_names_the_text_that_was_seen() {
        assert_eq!("note_k3x9#9f3c01aa".parse::<NoteRef>().unwrap().rev, NoteRev([0x9f, 0x3c, 0x01, 0xaa]));
        assert!("note_k3x9".parse::<NoteRef>().unwrap_err().0.contains("without its revision"));
        for bad in ["note_k3x9#", "note_k3x9#9f3c01a", "note_k3x9#9F3C01AA", "conv_a#12-30", "note_#9f3c01aa"] {
            assert!(bad.parse::<NoteRef>().is_err(), "{bad}");
        }
    }

    #[test]
    fn what_search_prints_can_be_opened() {
        for text in ["note_k3x9", "note_k3x9#9f3c01aa", "skill_deploy", "conv_0199-ab", "conv_0199-ab#12-30", "sess_0123456789abcdef"] {
            assert_eq!(text.parse::<MemoryRef>().unwrap().to_string(), text);
        }
        for bad in ["", "tab_1", "conv_a#", "conv_a#5", "conv_a#0-3", "conv_a#5-4", "conv_a#+1-4", "sess_01", "k3x9"] {
            assert!(bad.parse::<MemoryRef>().is_err(), "{bad}");
        }
    }
}
