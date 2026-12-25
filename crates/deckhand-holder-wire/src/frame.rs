//! The header, and the bounds that are judged by it before anything more is read.
//!
//! ```text
//! [length u32][type u8][child key u64][number u64][data]      little-endian; length counts what follows it
//! ```

use crate::limits::{DATA_MAX, GREETING_MAX, HEADER_BYTES, PIECE_MAX, RECORD_MAX};

/// What a frame says. A number is never changed or used again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Type {
    // frozen: enough to refuse or upgrade any holder
    Hello = 1,
    Welcome = 2,
    Refused = 3,
    Upgrade = 4,
    // from the holder
    Holder = 16,
    Child = 17,
    Listed = 18,
    Output = 19,
    Errors = 20,
    InputResult = 21,
    FrontIs = 22,
    Pong = 23,
    Supervision = 24,
    Bye = 25,
    LockHeld = 26,
    // from the core
    Stored = 32,
    Spawn = 33,
    Confirm = 34,
    Input = 35,
    CloseInput = 36,
    InputIfIdle = 37,
    Resize = 38,
    Signal = 39,
    Release = 40,
    Front = 41,
    Ping = 42,
    Supervise = 43,
    Goodbye = 44,
    KeepLock = 45,
    Keep = 46,
}

/// Every type, with the most bytes of data it may have.
pub const TYPES: [(Type, usize); 30] = [
    (Type::Hello, GREETING_MAX),
    (Type::Welcome, GREETING_MAX),
    (Type::Refused, GREETING_MAX),
    (Type::Upgrade, GREETING_MAX),
    (Type::Holder, RECORD_MAX),
    (Type::Child, RECORD_MAX),
    (Type::Listed, 0),
    (Type::Output, PIECE_MAX),
    (Type::Errors, PIECE_MAX),
    (Type::InputResult, 1),
    (Type::FrontIs, RECORD_MAX),
    (Type::Pong, 0),
    (Type::Supervision, RECORD_MAX),
    (Type::Bye, 32),
    (Type::LockHeld, 0),
    (Type::Stored, crate::limits::MARK_MAX),
    (Type::Spawn, DATA_MAX),
    (Type::Confirm, 0),
    (Type::Input, PIECE_MAX),
    (Type::CloseInput, 0),
    (Type::InputIfIdle, DATA_MAX),
    (Type::Resize, 8),
    (Type::Signal, 1),
    (Type::Release, 0),
    (Type::Front, 0),
    (Type::Ping, 0),
    (Type::Supervise, GREETING_MAX),
    (Type::Goodbye, 0),
    (Type::KeepLock, 0),
    (Type::Keep, 0),
];

impl Type {
    pub fn of(number: u8) -> Option<Self> {
        TYPES.iter().map(|(t, _)| *t).find(|t| *t as u8 == number)
    }
    /// Whether the lock comes with it, as a descriptor at its first byte. None comes with any other.
    pub fn brings_the_lock(self) -> bool {
        matches!(self, Self::KeepLock | Self::LockHeld)
    }
}

/// The most data a frame of this type may have. An unknown one, from a newer program, may have the most of any.
pub fn data_max(number: u8) -> usize {
    TYPES.iter().find(|(t, _)| *t as u8 == number).map_or(DATA_MAX, |(_, max)| *max)
}

/// One frame, its data still where it was read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame<'a> {
    pub number_of_type: u8,
    pub key: u64,
    pub number: u64,
    pub data: &'a [u8],
    /// A descriptor came with its first byte.
    pub descriptor: bool,
}

/// The stream can't be read on: nothing says where the next frame begins. The link ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Broken;

/// How many bytes the frame with this header has in all. One that is too long is never waited for.
pub fn measure(header: &[u8]) -> Result<usize, Broken> {
    let (length, rest) = header.split_first_chunk::<4>().ok_or(Broken)?;
    let number_of_type = rest.first().ok_or(Broken)?;
    let length = u32::from_le_bytes(*length) as usize;
    let smallest = HEADER_BYTES - 4;
    if length < smallest || length - smallest > data_max(*number_of_type) {
        return Err(Broken);
    }
    Ok(4 + length)
}

/// The same for the first frame a holder reads on a link: `HELLO`, or a window's `SUPERVISE`. Anything else is
/// refused before its data is read.
pub fn measure_first(header: &[u8]) -> Result<usize, Broken> {
    match header.get(4) {
        Some(t) if *t != Type::Hello as u8 && *t != Type::Supervise as u8 => Err(Broken),
        _ => measure(header),
    }
}

impl<'a> Frame<'a> {
    /// Reads a frame that [`measure`] found to be whole. `descriptor`: whether one came with it. If none belongs there the
    /// link ends, and the caller closes it. If one is missing, the message that wants it is refused
    /// ([`crate::message::Code::Lock`]).
    pub fn parse(whole: &'a [u8], descriptor: bool) -> Result<Self, Broken> {
        if measure(whole)? != whole.len() || (descriptor && !Type::of(whole[4]).is_some_and(Type::brings_the_lock)) {
            return Err(Broken);
        }
        let u64_at = |at: usize| u64::from_le_bytes(std::array::from_fn(|i| whole[at + i]));
        Ok(Self { number_of_type: whole[4], key: u64_at(5), number: u64_at(13), data: &whole[HEADER_BYTES..], descriptor })
    }

    /// Appends the frame. The caller has kept to [`data_max`], and sends the descriptor, if one belongs to it.
    pub fn put(&self, out: &mut Vec<u8>) {
        assert!(self.data.len() <= data_max(self.number_of_type), "a frame the other end would refuse");
        out.reserve(HEADER_BYTES + self.data.len());
        out.extend(((HEADER_BYTES - 4 + self.data.len()) as u32).to_le_bytes());
        out.push(self.number_of_type);
        out.extend(self.key.to_le_bytes());
        out.extend(self.number.to_le_bytes());
        out.extend(self.data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_type_is_in_the_table_once() {
        for (i, (t, max)) in TYPES.iter().enumerate() {
            assert!(TYPES[..i].iter().all(|(other, _)| *other as u8 != *t as u8), "{t:?} twice");
            assert!(*max <= DATA_MAX);
            assert_eq!(Type::of(*t as u8), Some(*t));
        }
    }

    /// One byte more than allowed ends the link, and exactly the most is let through, for every type.
    #[test]
    fn a_length_is_judged_by_the_header_alone() {
        let head = |length: usize, t: u8| [&(length as u32).to_le_bytes()[..], &[t]].concat();
        for t in 0..=255 {
            let most = 17 + data_max(t);
            assert_eq!(measure(&head(most, t)), Ok(4 + most));
            assert_eq!(measure(&head(most + 1, t)), Err(Broken));
            assert_eq!(measure(&head(17, t)), Ok(21));
            assert_eq!(measure(&head(16, t)), Err(Broken));
            let first = [Type::Hello as u8, Type::Supervise as u8].contains(&t);
            assert_eq!(measure_first(&head(17, t)).is_ok(), first, "type {t} as the first frame");
        }
        assert_eq!(measure(&head(u32::MAX as usize, 99)), Err(Broken));
        for cut in 0..5 {
            assert_eq!(measure(&head(17, 1)[..cut]), Err(Broken));
        }
    }
}
