//! How a note, or a place in an old chat, is named. What search prints is what the other commands take, and
//! the name of a note, an entry or a block carries its revision, so nobody changes a text they haven't seen.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};

use crate::id::{BadId, ConversationId, HasIds, NoteId, SeeId, SkillId, TimelineId, export_text, hex};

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
        write!(f, "{}#{}", self.note, self.rev)
    }
}
impl FromStr for NoteRef {
    type Err = BadId;
    fn from_str(text: &str) -> Result<Self, BadId> {
        let Some((note, rev)) = text.split_once('#') else {
            let _: NoteId = text.parse()?;
            return Err(BadId(format!("{text:?} is without its revision: copy the whole id, #… included")));
        };
        Ok(Self { note: note.parse()?, rev: rev.parse()? })
    }
}
impl fmt::Display for NoteRev {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:08x}", u32::from_be_bytes(self.0))
    }
}
impl FromStr for NoteRev {
    type Err = BadId;
    fn from_str(text: &str) -> Result<Self, BadId> {
        hex(text).map(Self).ok_or_else(|| BadId(format!("a revision is 8 digits 0-9 a-f, not {text:?}")))
    }
}

/// An entry of a timeline as it was seen, by its number: `tl_k3x9.1234#9f3c01aa`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EntryRef {
    pub timeline: TimelineId,
    pub number: u32,
    pub rev: NoteRev,
}
/// Two, four, eight … entries of a timeline that one line sums up, from the first to the last, and how often that line was taken away:
/// `tl_k3x9.1232-1235#2`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BlockRef {
    pub timeline: TimelineId,
    first: u32,
    width: u32,
    pub rev: u32,
}
impl BlockRef {
    /// `None`: no block is there. Its width is a power of two, and it begins at a multiple of that.
    pub fn new(timeline: TimelineId, first: u32, width: u32, rev: u32) -> Option<Self> {
        let is_one = width >= 2 && width.is_power_of_two() && first.is_multiple_of(width) && first.checked_add(width).is_some();
        is_one.then_some(Self { timeline, first, width, rev })
    }
    pub fn first(&self) -> u32 {
        self.first
    }
    pub fn width(&self) -> u32 {
        self.width
    }
}
impl fmt::Display for EntryRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}#{}", self.timeline, self.number, self.rev)
    }
}
impl fmt::Display for BlockRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}-{}#{}", self.timeline, self.first, self.first + self.width - 1, self.rev)
    }
}
/// A number as it is printed, so that each thing has one name.
fn counted(text: &str) -> Option<u32> {
    text.parse().ok().filter(|n: &u32| n.to_string() == text)
}
/// The timeline, what follows its dot, and the revision.
fn in_timeline(text: &str) -> Option<(&str, &str, &str)> {
    let (name, rev) = text.split_once('#')?;
    name.rsplit_once('.').map(|(timeline, at)| (timeline, at, rev))
}
impl FromStr for EntryRef {
    type Err = BadId;
    fn from_str(text: &str) -> Result<Self, BadId> {
        let parts = in_timeline(text).and_then(|(timeline, number, rev)| Some((timeline, counted(number)?, rev)));
        let (timeline, number, rev) = parts.ok_or_else(|| BadId(format!("an entry is like tl_k3x9.1234#9f3c01aa, not {text:?}: copy the whole id")))?;
        Ok(Self { timeline: timeline.parse()?, number, rev: rev.parse()? })
    }
}
impl FromStr for BlockRef {
    type Err = BadId;
    fn from_str(text: &str) -> Result<Self, BadId> {
        let parts = in_timeline(text).and_then(|(timeline, at, rev)| {
            let (first, last) = at.split_once('-')?;
            Some((timeline, counted(first)?, counted(last)?, counted(rev)?))
        });
        let not_one = || BadId(format!("a block is like tl_k3x9.1232-1235#2, not {text:?}: copy the whole id"));
        let (timeline, first, last, rev) = parts.ok_or_else(not_one)?;
        let width = last.checked_sub(first).and_then(|more| more.checked_add(1)).ok_or_else(not_one)?;
        Self::new(timeline.parse()?, first, width, rev).ok_or_else(not_one)
    }
}

/// What can be forgotten: a note, or an entry of a timeline.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum NoteOrEntry {
    Note(NoteRef),
    Entry(EntryRef),
}
impl fmt::Display for NoteOrEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Note(note) => note.fmt(f),
            Self::Entry(entry) => entry.fmt(f),
        }
    }
}
impl FromStr for NoteOrEntry {
    type Err = BadId;
    fn from_str(text: &str) -> Result<Self, BadId> {
        if text.starts_with("tl_") { text.parse().map(Self::Entry) } else { text.parse().map(Self::Note) }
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
    /// An entry of a timeline. As with a note, what is there now is shown, whichever revision is named.
    Entry(EntryRef),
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
            Self::Entry(entry) => entry.fmt(f),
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
        if text.starts_with("tl_") {
            return text.parse().map(Self::Entry);
        }
        if let Some(skill) = text.strip_prefix("skill_") {
            return skill.parse().map(Self::Skill);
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
    EntryRef "`tl_${string}.${number}#${string}`" "^tl_[^#]+[.][0-9]+#[0-9a-f]{8}$";
    BlockRef "`tl_${string}.${number}-${number}#${number}`" "^tl_[^#]+[.][0-9]+-[0-9]+#[0-9]+$";
    NoteOrEntry "`note_${string}#${string}` | `tl_${string}.${number}#${string}`" "^(note_[^#]+|tl_[^#]+[.][0-9]+)#[0-9a-f]{8}$";
    MemoryRef "`note_${string}` | `skill_${string}` | `conv_${string}` | `tl_${string}.${number}#${string}`" "^((note|skill|conv)_|tl_[^#]+[.][0-9]+#[0-9a-f]{8}$)";
}
impl HasIds for NoteRef {
    fn each_id(&mut self, see: SeeId<'_>) {
        self.note.each_id(see);
    }
}
impl HasIds for EntryRef {
    fn each_id(&mut self, see: SeeId<'_>) {
        self.timeline.each_id(see);
    }
}
impl HasIds for BlockRef {
    fn each_id(&mut self, see: SeeId<'_>) {
        self.timeline.each_id(see);
    }
}
impl HasIds for NoteOrEntry {
    fn each_id(&mut self, see: SeeId<'_>) {
        match self {
            Self::Note(note) => note.each_id(see),
            Self::Entry(entry) => entry.each_id(see),
        }
    }
}
impl HasIds for MemoryRef {
    fn each_id(&mut self, see: SeeId<'_>) {
        match self {
            Self::Note(note, _) => note.each_id(see),
            Self::Skill(skill) => skill.each_id(see),
            Self::Chat(chat, _) => chat.each_id(see),
            Self::Entry(entry) => entry.each_id(see),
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
    impl Sample for EntryRef {
        fn sample(from: &mut Source) -> Self {
            Self { timeline: Sample::sample(from), number: 1234, rev: NoteRev([from.byte(); 4]) }
        }
    }
    impl Sample for BlockRef {
        fn sample(from: &mut Source) -> Self {
            Self::new(Sample::sample(from), 1232, 4, from.byte().into()).unwrap()
        }
    }
    impl Sample for NoteOrEntry {
        fn sample(from: &mut Source) -> Self {
            if bool::sample(from) { Self::Note(Sample::sample(from)) } else { Self::Entry(Sample::sample(from)) }
        }
    }
    impl Sample for MemoryRef {
        fn sample(from: &mut Source) -> Self {
            match from.byte() % 4 {
                0 => Self::Note(Sample::sample(from), bool::sample(from).then_some(NoteRev([1, 2, 3, 0xff]))),
                1 => Self::Skill(Sample::sample(from)),
                2 => Self::Entry(Sample::sample(from)),
                _ => Self::Chat(Sample::sample(from), bool::sample(from).then(|| Turns::new(12, 30).unwrap())),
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
    fn an_entry_and_a_block_have_one_name_each() {
        for text in ["tl_k3x9.0#9f3c01aa", "tl_a.b.7#00000000"] {
            assert_eq!(text.parse::<EntryRef>().unwrap().to_string(), text);
            assert_eq!(text.parse::<NoteOrEntry>().unwrap().to_string(), text);
        }
        for text in ["tl_k3x9.0-1#0", "tl_k3x9.1232-1235#2"] {
            assert_eq!(text.parse::<BlockRef>().unwrap().to_string(), text);
        }
        for bad in ["tl_a.1", "tl_a.01#9f3c01aa", "tl_a.+1#9f3c01aa", "tl_a#9f3c01aa", "tl_a.4294967296#9f3c01aa", "note_a.1#9f3c01aa", "tl_a.0-1#0"] {
            assert!(bad.parse::<EntryRef>().is_err() && bad.parse::<NoteOrEntry>().is_err() == !bad.starts_with("note_"), "{bad}");
        }
        for bad in ["tl_a.0-1", "tl_a.0-0#0", "tl_a.0-2#0", "tl_a.2-5#0", "tl_a.3-2#0", "tl_a.0-01#0", "tl_a.4294967294-4294967295#0", "tl_a.1#9f3c01aa"] {
            assert!(bad.parse::<BlockRef>().is_err(), "{bad}");
        }
    }

    #[test]
    fn what_search_prints_can_be_opened() {
        for text in ["note_k3x9", "note_k3x9#9f3c01aa", "skill_deploy", "conv_0199-ab", "conv_0199-ab#12-30", "tl_k3x9.1234#9f3c01aa"] {
            assert_eq!(text.parse::<MemoryRef>().unwrap().to_string(), text);
        }
        for bad in ["", "tab_1", "conv_a#", "conv_a#5", "conv_a#0-3", "conv_a#5-4", "conv_a#+1-4", "sess_0123456789abcdef", "k3x9", "tl_k3x9", "tl_k3x9.0-1#0"] {
            assert!(bad.parse::<MemoryRef>().is_err(), "{bad}");
        }
    }
}
