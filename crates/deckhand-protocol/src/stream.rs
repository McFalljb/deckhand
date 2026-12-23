//! What is too large for a message, or can be: a document's text, an image, a plugin's code, a view of
//! everything. A message says on which channel it comes, how large it is and its hash; its bytes follow there
//! in pieces, each with its offset, and then the channel closes. Until the last piece is there and the hash is
//! right, the reader has nothing. Other frames go between the pieces, so the link stays usable meanwhile.

use sha2::Digest as _;

use crate::{frame::Channel, limits::CHUNK_BYTES_MAX, macros::wire, number::Count, text::Sha256};

wire! {
    /// The bytes come on `channel`.
    pub struct Streamed { channel: Channel, bytes: Count, hash: Sha256 }
}

impl Streamed {
    pub fn new(channel: Channel, bytes: &[u8]) -> Self {
        Self { channel, bytes: Count::new(bytes.len() as u64).expect("it fits into memory"), hash: hash(bytes) }
    }
}

fn hash(bytes: &[u8]) -> Sha256 {
    Sha256(sha2::Sha256::digest(bytes).into())
}

/// The pieces to send, each with its offset.
pub fn pieces(bytes: &[u8]) -> impl Iterator<Item = (u64, &[u8])> {
    bytes.chunks(CHUNK_BYTES_MAX as usize).scan(0, |offset, piece| {
        let at = *offset;
        *offset += piece.len() as u64;
        Some((at, piece))
    })
}

/// Why what came can't be used. The reader asks for it again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadStream {
    /// It is said to be larger than this kind of thing may be.
    TooLarge,
    /// A piece is missing, or came twice.
    Gap,
    /// It isn't as long as was said, or not what was sent.
    Damaged,
}

/// What has come of one so far.
#[derive(Debug)]
pub struct Incoming {
    of: Streamed,
    got: Vec<u8>,
}

impl Incoming {
    /// `max`: how large this kind of thing may be, from `limits`.
    pub fn new(of: Streamed, max: u64) -> Result<Self, BadStream> {
        if of.bytes.get() > max { Err(BadStream::TooLarge) } else { Ok(Self { of, got: vec![] }) }
    }
    pub fn piece(&mut self, offset: u64, bytes: &[u8]) -> Result<(), BadStream> {
        if offset != self.got.len() as u64 {
            return Err(BadStream::Gap);
        }
        if (self.got.len() + bytes.len()) as u64 > self.of.bytes.get() {
            return Err(BadStream::Damaged);
        }
        self.got.extend_from_slice(bytes);
        Ok(())
    }
    /// The channel closed: all of it, if it is all there.
    pub fn done(self) -> Result<Vec<u8>, BadStream> {
        let whole = self.got.len() as u64 == self.of.bytes.get() && hash(&self.got) == self.of.hash;
        if whole { Ok(self.got) } else { Err(BadStream::Damaged) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::DOC_BYTES_MAX;

    fn sent(bytes: &[u8]) -> (Incoming, Vec<(u64, &[u8])>) {
        (Incoming::new(Streamed::new(Channel::MIN, bytes), DOC_BYTES_MAX).unwrap(), pieces(bytes).collect())
    }

    #[test]
    fn the_largest_document_arrives_in_pieces() {
        let text: Vec<u8> = (0..DOC_BYTES_MAX as u32).map(|n| (n % 251) as u8).collect();
        let (mut incoming, pieces) = sent(&text);
        assert!(pieces.iter().all(|(_, piece)| piece.len() <= CHUNK_BYTES_MAX as usize) && pieces.len() == 320);
        pieces.iter().for_each(|(at, piece)| incoming.piece(*at, piece).unwrap());
        assert!(incoming.done().unwrap() == text);
        assert_eq!(sent(b"").0.done(), Ok(vec![]), "an empty file");
    }

    #[test]
    fn what_isnt_whole_is_nothing() {
        let bytes = vec![7; 3 * CHUNK_BYTES_MAX as usize];
        let (mut incoming, pieces) = sent(&bytes);
        incoming.piece(pieces[0].0, pieces[0].1).unwrap();
        assert_eq!(incoming.piece(pieces[2].0, pieces[2].1), Err(BadStream::Gap));
        assert_eq!(incoming.piece(pieces[0].0, pieces[0].1), Err(BadStream::Gap), "twice");
        assert_eq!(incoming.done(), Err(BadStream::Damaged), "it ended early");
        let (mut other, _) = sent(b"abc");
        assert_eq!(other.piece(0, b"abcd"), Err(BadStream::Damaged), "more than was said");
        other.piece(0, b"abx").unwrap();
        assert_eq!(other.done(), Err(BadStream::Damaged), "something else");
        let large = Streamed { bytes: Count::new(DOC_BYTES_MAX + 1).unwrap(), ..Streamed::new(Channel::MIN, b"") };
        assert_eq!(Incoming::new(large, DOC_BYTES_MAX).unwrap_err(), BadStream::TooLarge);
    }
}
