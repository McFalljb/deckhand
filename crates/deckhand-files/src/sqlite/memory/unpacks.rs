//! A packed chat, which can only be read from its start on. So a round keeps this from one step to the next: else each step would unpack
//! all of it up to where the last one came.

use super::Stamp;
use crate::transcript::{Damaged, Unpacker};
use std::fmt;

/// Bytes of the file that it takes at once.
const INPUT: usize = 128 << 10;
/// Of a chat, however small its file is.
const TEXT_MAX: u64 = 1 << 30;

pub struct Unpacks {
    /// The state of the file that it unpacks.
    of: Stamp,
    unpacker: Unpacker,
    /// So many bytes of the file it has used.
    used: u64,
    /// The text that it has and nobody has got past yet, and where that begins in all of it.
    text: Vec<u8>,
    from: u64,
}
/// What there is from a place on.
pub enum Unpacked {
    /// Fewer bytes than somebody wants only at its end, and that is a good one.
    Text(Vec<u8>),
    /// It hasn't come that far. Ask again.
    NotYet,
    /// The file is damaged or cut off, or there is more in it than in any chat.
    Broken,
}
impl Unpacks {
    pub fn new(of: Stamp) -> Result<Self, Damaged> {
        Ok(Self { of, unpacker: Unpacker::new()?, used: 0, text: vec![], from: 0 })
    }
    /// At most `most` bytes of the text from this place on, up to which it has to have come. It takes about `room` bytes of the file, and
    /// makes as many, and no more. `read` gives some of the file: so many bytes from a place on, and fewer only at its end.
    pub fn part<E>(&mut self, from: u64, most: usize, mut room: usize, mut read: impl FnMut(u64, usize) -> Result<Vec<u8>, E>) -> Result<Unpacked, E> {
        assert!(self.has(self.of, from), "it can't go back, nor pass anything over");
        self.text.drain(..(from - self.from) as usize);
        self.from = from;
        loop {
            if self.text.len() >= most {
                return Ok(Unpacked::Text(self.text[..most].to_vec()));
            }
            if room == 0 {
                return Ok(Unpacked::NotYet);
            }
            let (file, before) = (read(self.used, INPUT)?, self.text.len());
            let used = self.unpacker.unpack(&file, &mut self.text, room).ok().filter(|_| self.from + self.text.len() as u64 <= TEXT_MAX);
            let (Some(used), made) = (used, self.text.len() - before) else { return Ok(Unpacked::Broken) };
            if used == 0 && made == 0 {
                let is_its_end = file.is_empty() && self.unpacker.has_ended();
                return Ok(if is_its_end { Unpacked::Text(self.text.clone()) } else { Unpacked::Broken });
            }
            self.used += used as u64;
            room = room.saturating_sub(used.max(made));
        }
    }
    /// Whether it can still give the text of this state from this place on, and has come that far.
    pub fn has(&self, of: Stamp, from: u64) -> bool {
        self.of == of && (self.from..=self.from + self.text.len() as u64).contains(&from)
    }
}
impl PartialEq for Unpacks {
    fn eq(&self, other: &Self) -> bool {
        (self.of, self.used, self.from) == (other.of, other.used, other.from)
    }
}
impl fmt::Debug for Unpacks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Unpacks({:?} from {})", self.of, self.from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_gives_the_same_text_in_any_parts_and_says_which_file_isnt_whole() {
        let text: Vec<u8> = (0..700_000u32).flat_map(|n| (n.wrapping_mul(2_654_435_761) >> 20).to_le_bytes()).collect();
        let packed = zstd::encode_all(&*text, 3).unwrap();
        let reads = |file: &[u8], at: u64, most: usize| Ok::<_, ()>(file.iter().skip(at as usize).take(most).copied().collect());
        let of = Stamp { disk: 1, file: 2, size: 3, written: 4 };
        // all of it, in steps with so much room
        let all = |file: &[u8], most: usize, room: usize| -> Option<(Vec<u8>, usize)> {
            let (mut by, mut found, mut steps) = (Unpacks::new(of).unwrap(), vec![], 0);
            loop {
                steps += 1;
                let from = found.len() as u64;
                assert!(by.has(of, from) && !by.has(Stamp { written: 5, ..of }, from) && !by.has(of, u64::MAX));
                match by.part(from, most, room, |at, most| reads(file, at, most)).unwrap() {
                    Unpacked::Text(part) if part.len() < most => return Some(([found, part].concat(), steps)),
                    Unpacked::Text(part) => found.extend(part),
                    Unpacked::NotYet => {}
                    Unpacked::Broken => return None,
                }
            }
        };
        for (most, room) in [(100_000, 1 << 20), (1 << 20, 1 << 14), (1 << 23, 1 << 17)] {
            let (found, steps) = all(&packed, most, room).unwrap();
            assert!(found == text, "{most} {room}");
            assert!(steps >= found.len() / most.min(4 * room), "{steps}");
        }
        for file in [&packed[..packed.len() - 1], &packed[..packed.len() / 2], &[&packed[..], b"more"].concat(), b"no such file"] {
            assert!(all(file, 1 << 20, 1 << 20).is_none());
        }
        assert_eq!(all(&[], 10, 10).map(|it| it.0), Some(vec![]));
    }
    /// 20 KB on the disk can be of any length: 128 KiB for each 4 bytes.
    #[test]
    fn a_packed_file_that_swells_beyond_reason_is_broken() {
        let swells = |blocks: usize| {
            let header = |n: usize| ((1u32 << 17) << 3 | 1 << 1 | u32::from(n + 1 == blocks)).to_le_bytes();
            let bytes: Vec<u8> = [0x28, 0xb5, 0x2f, 0xfd, 0, 11 << 3].into_iter().chain((0..blocks).flat_map(|n| header(n)[..3].iter().copied().chain([b'a']).collect::<Vec<_>>())).collect();
            let reads = |at: u64, most: usize| Ok::<_, ()>(bytes.iter().skip(at as usize).take(most).copied().collect());
            let (mut by, mut from) = (Unpacks::new(Stamp { disk: 1, file: 2, size: 3, written: 4 }).unwrap(), 0);
            loop {
                match by.part(from, 1 << 24, 1 << 26, reads).unwrap() {
                    Unpacked::Text(part) if part.is_empty() => return Some(from),
                    Unpacked::Text(part) => from += part.len() as u64,
                    Unpacked::NotYet => {}
                    Unpacked::Broken => return None,
                }
            }
        };
        assert_eq!([swells(8192), swells(8193)], [Some(1 << 30), None]);
    }
}
