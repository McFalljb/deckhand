//! What stands before a place in a text that its program adds to, so that a change there is seen, wherever it is.
//!
//! It is a chain of hashes: one for each whole block with that of the block before it, and one for the rest. (The state of one hash over
//! all of it would hold the last bytes as they are, and this is stored where no secret may be.)

use sha2::{Digest, Sha256};

type Hash = [u8; 32];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Before {
    at: u64,
    blocks: Hash,
    rest: Hash,
}
impl Before {
    pub const BLOCK: u64 = 64 * 1024;

    pub fn nothing() -> Self {
        Self { at: 0, blocks: Hash::default(), rest: hash(&[], &[]) }
    }
    /// So many bytes stand before it.
    pub fn at(&self) -> u64 {
        self.at
    }
    /// Where its last block begins that isn't whole: to go on, all from there is needed.
    pub fn from(&self) -> u64 {
        self.at - self.at % Self::BLOCK
    }
    /// The same after `text`, which begins at [`Before::from`] and goes on past `at`. `None`: what is there up to `at` is another text.
    pub fn and(&self, text: &[u8]) -> Option<Self> {
        let rest = (self.at - self.from()) as usize;
        if text.len() < rest || hash(&[], &text[..rest]) != self.rest {
            return None;
        }
        let (blocks, rest) = text.as_chunks::<{ Self::BLOCK as usize }>();
        let blocks = blocks.iter().fold(self.blocks, |before, block| hash(&before, block));
        Some(Self { at: self.from() + text.len() as u64, blocks, rest: hash(&[], rest) })
    }

    /// Bytes to store. The place is stored with them.
    pub fn bytes(&self) -> Vec<u8> {
        [self.blocks, self.rest].concat()
    }
    pub fn of_bytes(at: u64, bytes: &[u8]) -> Option<Self> {
        let (blocks, rest) = bytes.split_first_chunk()?;
        Some(Self { at, blocks: *blocks, rest: rest.try_into().ok()? })
    }
}
fn hash(before: &[u8], block: &[u8]) -> Hash {
    Sha256::new().chain_update(before).chain_update(block).finalize().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_the_same_in_any_steps_and_sees_every_change() {
        const BLOCK: usize = Before::BLOCK as usize;
        let text: Vec<u8> = (0..BLOCK * 2 + 100).map(|n| (n % 251) as u8).collect();
        let to = |ends: &[usize]| {
            ends.iter().try_fold(Before::nothing(), |before, end| {
                let stored = Before::of_bytes(before.at(), &before.bytes()).unwrap();
                assert_eq!(stored, before);
                stored.and(&text[before.from() as usize..*end])
            })
        };
        let whole = to(&[text.len()]).unwrap();
        for ends in [&[0, 1, 2, BLOCK - 1, BLOCK, BLOCK + 1, text.len()][..], &[BLOCK * 2, text.len()], &[100, 100, text.len(), text.len()]] {
            assert_eq!(to(ends), Some(whole), "{ends:?}");
        }
        for at in [0, BLOCK - 1, BLOCK, BLOCK * 2, text.len() - 1] {
            let mut other = text.clone();
            other[at] ^= 1;
            assert_ne!(Before::nothing().and(&other), Some(whole), "{at}");
        }
        // what isn't whole is compared before anything is added
        let mut other = text[whole.from() as usize..].to_vec();
        other.extend(b"more");
        assert!(whole.and(&other).is_some() && whole.and(&other[..50]).is_none());
        other[99] ^= 1;
        assert_eq!(whole.and(&other), None);
        assert_eq!(Before::of_bytes(1, &[0; 63]), None);
    }
}
