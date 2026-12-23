//! The successor's secret. An update names the one core that may attach next, and that core proves itself with it.

use std::fmt;

/// 256 random bits. Wiped when dropped, and never printed.
#[derive(Clone)]
pub struct Secret([u8; 32]);

impl Secret {
    /// Takes the bytes and wipes where they were.
    pub fn take(from: &mut [u8; 32]) -> Self {
        let secret = Self(*from);
        wipe(from);
        secret
    }
    /// 64 lower-case hex digits, as it is passed on between programs. Anything else is none.
    pub fn from_hex(text: &[u8]) -> Option<Self> {
        let mut out = Self([0; 32]);
        if text.len() != 64 {
            return None;
        }
        for (byte, [high, low]) in out.0.iter_mut().zip(text.as_chunks().0) {
            *byte = digit(*high)? << 4 | digit(*low)?;
        }
        Some(out)
    }
    /// The same digits. The caller wipes them after use.
    pub fn to_hex(&self) -> [u8; 64] {
        let mut out = [0; 64];
        for (pair, byte) in out.as_chunks_mut().0.iter_mut().zip(self.0) {
            *pair = [byte >> 4, byte & 15].map(|n| b"0123456789abcdef"[usize::from(n)]);
        }
        out
    }
    pub fn bytes(&self) -> &[u8; 32] {
        &self.0
    }
    /// Whether they are the same, in a time that doesn't tell how much of it is.
    pub fn matches(&self, other: &[u8; 32]) -> bool {
        std::hint::black_box(self.0.iter().zip(other).fold(0, |diff, (a, b)| diff | (a ^ b))) == 0
    }
}

impl PartialEq for Secret {
    fn eq(&self, other: &Self) -> bool {
        self.matches(&other.0)
    }
}
impl Eq for Secret {}

impl Drop for Secret {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret")
    }
}

/// Zeroes bytes that held a secret, in a way the compiler keeps.
pub fn wipe(bytes: &mut [u8]) {
    for byte in bytes {
        // SAFETY: `byte` is a valid, exclusive reference. Volatile, so that the write isn't removed as unused.
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

fn digit(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn successor_secret_compare() {
        let hex = b"00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
        let secret = Secret::from_hex(hex).unwrap();
        assert!(secret.matches(secret.bytes()));
        assert_eq!(&secret.to_hex(), hex);
        for at in 0..32 {
            for bit in 0..8 {
                let mut other = *secret.bytes();
                other[at] ^= 1 << bit;
                assert!(!secret.matches(&other), "byte {at}, bit {bit}");
            }
        }
        // only 256 bits, in lower-case hex
        for bad in [&hex[..62], &hex[..0], b"00112233445566778899AABBCCDDEEFF00112233445566778899aabbccddeeff", b"0011223344556677 899aabbccddeeff00112233445566778899aabbccddeeff"] {
            assert!(Secret::from_hex(bad).is_none(), "{}", bad.escape_ascii());
        }
        assert_eq!(format!("{secret:?}"), "Secret");
    }

    #[test]
    fn a_secret_is_wiped_where_it_was() {
        let mut from = [7; 32];
        let secret = Secret::take(&mut from);
        assert_eq!((from, *secret.bytes()), ([0; 32], [7; 32]));
        // where it lived, after its drop
        let mut place = std::mem::ManuallyDrop::new(secret);
        // SAFETY: dropped once, here; `Secret` is plain bytes, which stay readable in `place`.
        unsafe { std::mem::ManuallyDrop::drop(&mut place) };
        assert_eq!(place.0, [0; 32]);
    }
}
