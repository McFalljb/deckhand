//! A packed chat, which can only be read from its start on. So the worker keeps this from one step to the next: else each step would
//! unpack all of it up to where the last one came.

use crate::transcript::{LinesError, Unpacker};

/// Bytes of the file that it takes at once.
const INPUT: usize = 128 << 10;

pub struct Unpacks {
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
    /// The file is damaged or cut off.
    Broken,
}
impl Unpacks {
    pub fn new() -> Result<Self, LinesError> {
        Ok(Self { unpacker: Unpacker::new()?, used: 0, text: vec![], from: 0 })
    }
    /// At most `most` bytes of the text from this place on, or from a later one than before. It takes about `room` bytes of the file, and
    /// makes as many, and no more. `read` gives some of the file: so many bytes from a place on, and fewer only at its end.
    pub fn part<E>(&mut self, from: u64, most: usize, mut room: usize, mut read: impl FnMut(u64, usize) -> Result<Vec<u8>, E>) -> Result<Unpacked, E> {
        assert!(from >= self.from, "it can't go back");
        loop {
            let passed = usize::try_from(from - self.from).unwrap_or(usize::MAX).min(self.text.len());
            self.text.drain(..passed);
            self.from += passed as u64;
            if self.text.len() >= most {
                return Ok(Unpacked::Text(self.text[..most].to_vec()));
            }
            if room == 0 {
                return Ok(Unpacked::NotYet);
            }
            let (file, before) = (read(self.used, INPUT)?, self.text.len());
            let Ok(used) = self.unpacker.unpack(&file, &mut self.text, room) else { return Ok(Unpacked::Broken) };
            let made = self.text.len() - before;
            if used == 0 && made == 0 {
                let is_its_end = file.is_empty() && self.unpacker.has_ended();
                return Ok(if is_its_end { Unpacked::Text(self.text.clone()) } else { Unpacked::Broken });
            }
            self.used += used as u64;
            room = room.saturating_sub(used.max(made));
        }
    }
    /// Whether it can still give the text from this place on.
    pub fn has(&self, from: u64) -> bool {
        from >= self.from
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
        // all of it from a place on, in steps with so much room
        let all = |file: &[u8], start: u64, most: usize, room: usize| -> Option<(Vec<u8>, usize)> {
            let (mut by, mut found, mut steps) = (Unpacks::new().unwrap(), vec![], 0);
            loop {
                steps += 1;
                let from = start + found.len() as u64;
                assert!(by.has(from));
                match by.part(from, most, room, |at, most| reads(file, at, most)).unwrap() {
                    Unpacked::Text(part) if part.len() < most => return Some(([found, part].concat(), steps)),
                    Unpacked::Text(part) => found.extend(part),
                    Unpacked::NotYet => {}
                    Unpacked::Broken => return None,
                }
            }
        };
        for (start, most, room) in [(0, 100_000, 1 << 20), (0, 1 << 20, 1 << 14), (1_500_000, 70_000, 1 << 16), (0, 1 << 23, 1 << 17)] {
            let (found, steps) = all(&packed, start, most, room).unwrap();
            assert!(found == text[start as usize..], "{start} {most} {room}");
            assert!(steps >= found.len() / most, "{steps}");
        }
        // (nobody wants anything of it but whether it is whole: many steps, and none of them keeps any text)
        let mut by = Unpacks::new().unwrap();
        let mut steps = 0;
        while let Unpacked::NotYet = by.part(u64::MAX, 1, 1 << 17, |at, most| reads(&packed, at, most)).unwrap() {
            assert!(by.text.capacity() <= 1 << 18);
            steps += 1;
        }
        assert!((15..40).contains(&steps), "{steps}");
        for file in [&packed[..packed.len() - 1], &packed[..packed.len() / 2], &[&packed[..], b"more"].concat(), b"no such file"] {
            assert!(all(file, 0, 1 << 20, 1 << 20).is_none());
        }
        assert_eq!(all(&[], 0, 10, 10).map(|it| it.0), Some(vec![]));
    }
}
