//! State that another program could have written to Deckhand's folder, so it is signed with a key that is never
//! in a file. One header line, then the text:
//!
//! ```text
//! deckhand-mac 1 <kind> <64 hex digits: HMAC-SHA256 of "deckhand-mac 1 <kind>\n" and the text>
//! ```
//!
//! The kind is signed too: a file of one kind is never taken for another.

use std::path::Path;

use sha2::{Digest, Sha256};

use crate::{
    read::{ReadError, read_own},
    write::{Lasts, WriteError, write_atomic},
};

const START: &str = "deckhand-mac 1";
const HEADER_MOST: usize = 128;

pub type Key = [u8; 32];

/// What the state is, such as `handover`: 1 to 32 letters from `a` to `z`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Kind(&'static str);

impl Kind {
    pub const fn new(name: &'static str) -> Self {
        let bytes = name.as_bytes();
        assert!(!bytes.is_empty() && bytes.len() <= 32, "a kind has 1 to 32 letters");
        let mut at = 0;
        while at < bytes.len() {
            assert!(bytes[at].is_ascii_lowercase(), "a kind has letters from a to z");
            at += 1;
        }
        Self(name)
    }
}

/// Writes at most `most` bytes, as many as its reader takes.
pub fn write_sealed(path: &Path, kind: Kind, text: &[u8], key: &Key, most: usize, lasts: Lasts) -> Result<(), WriteError> {
    if text.len() > most {
        return Err(WriteError::TooLarge);
    }
    let mut whole = format!("{START} {} {}\n", kind.0, hex(&seal(kind, text, key))).into_bytes();
    whole.extend_from_slice(text);
    write_atomic(path, &whole, 0o600, lasts)
}

/// The text, if there is one that was sealed with this key and kind. `Ok(None)` otherwise: whether the file is
/// missing, cut, edited or another's makes no difference to whoever reads it.
pub fn read_sealed(path: &Path, kind: Kind, key: &Key, most: usize) -> Result<Option<Vec<u8>>, ReadError> {
    let Some(mut whole) = read_own(path, most.saturating_add(HEADER_MOST))? else { return Ok(None) };
    let Some(end) = whole.iter().position(|byte| *byte == b'\n') else { return Ok(None) };
    let text = whole.split_off(end + 1);
    if text.len() > most {
        return Err(ReadError::TooLarge);
    }
    let want = format!("{START} {} {}\n", kind.0, hex(&seal(kind, &text, key)));
    Ok(is_same(want.as_bytes(), &whole).then_some(text))
}

/// HMAC-SHA256 (RFC 2104) with a key that is shorter than a block.
fn seal(kind: Kind, text: &[u8], key: &Key) -> [u8; 32] {
    let pad = |with: u8| {
        let mut block = [with; 64];
        block.iter_mut().zip(key).for_each(|(byte, key)| *byte ^= key);
        block
    };
    let inner = Sha256::new().chain_update(pad(0x36)).chain_update(START).chain_update(" ").chain_update(kind.0).chain_update("\n").chain_update(text).finalize();
    Sha256::new().chain_update(pad(0x5c)).chain_update(inner).finalize().into()
}

/// In a time that doesn't tell how much of it is right.
fn is_same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && std::hint::black_box(a.iter().zip(b).fold(0, |differs, (a, b)| differs | (a ^ b))) == 0
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
