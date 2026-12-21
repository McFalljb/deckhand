//! The framed wire between a window and its core (src/corewire/wire.odin; docs/plans/background-core.md
//! §5.1): what core.sock carries after an NDJSON hello with `framed: true`. Pure: no sockets, no
//! JSON (payloads are opaque here).
//!
//! A frame is `[channel u32 LE][kind u8][len u32 LE][payload ≤ 16 MiB]`. Channel 0 carries JSON
//! messages as DATA; channels ≥ 1 are terminal streams. The header and the kind numbers are frozen
//! forever (golden vectors in tests/framed-wire/v1/). New kinds may be added; a receiver ignores
//! kinds it does not know, so the raw kind byte survives decoding.

pub const HEADER_SIZE: usize = 9;
pub const MAX_PAYLOAD: usize = 16 * 1024 * 1024;
pub const JSON_CHANNEL: u32 = 0;

/// Kind numbers never change or get reused. 0 is never sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Kind {
    /// channel 0: one JSON message; a terminal: output (core → window) or input
    Data = 1,
    /// meta JSON + GHOSTSNP bytes (§5.5)
    Snapshot = 2,
    /// {offset, cols, rows, xpixel, ypixel}, applied at that byte offset
    Resize = 3,
    /// more DATA bytes the window can take (§5.6)
    Credit = 4,
    /// the channel ends
    Close = 5,
    /// the terminal gained or lost focus
    Focus = 6,
}

impl Kind {
    pub const ALL: [Kind; 6] = [Kind::Data, Kind::Snapshot, Kind::Resize, Kind::Credit, Kind::Close, Kind::Focus];
    pub const LAST: Kind = Kind::Focus;

    /// The kind of a raw byte; None for 0 and for a newer peer's kinds.
    pub fn from_u8(b: u8) -> Option<Kind> {
        Kind::ALL.get(usize::from(b).wrapping_sub(1)).copied()
    }
}

pub fn is_known(kind: u8) -> bool {
    Kind::from_u8(kind).is_some()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub channel: u32,
    /// raw, so an unknown kind survives decoding
    pub kind: u8,
    pub len: u32,
}

/// One frame, its payload borrowed from the input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame<'a> {
    pub channel: u32,
    pub kind: u8,
    pub payload: &'a [u8],
}

impl Frame<'_> {
    pub fn known_kind(&self) -> Option<Kind> {
        Kind::from_u8(self.kind)
    }

    pub fn to_owned(&self) -> OwnedFrame {
        OwnedFrame { channel: self.channel, kind: self.kind, payload: self.payload.to_vec() }
    }
}

/// A frame that owns its payload (what the transport hands its owner).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedFrame {
    pub channel: u32,
    pub kind: u8,
    pub payload: Vec<u8>,
}

impl OwnedFrame {
    pub fn known_kind(&self) -> Option<Kind> {
        Kind::from_u8(self.kind)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameError {
    /// not a whole frame yet
    NeedMore,
    /// len > MAX_PAYLOAD: the stream is unusable, close it
    TooLarge,
}

pub fn header_bytes(channel: u32, kind: u8, n: usize) -> [u8; HEADER_SIZE] {
    assert!(n <= MAX_PAYLOAD, "frame payload over MAX_PAYLOAD");
    let mut h = [0u8; HEADER_SIZE];
    h[0..4].copy_from_slice(&channel.to_le_bytes());
    h[4] = kind;
    h[5..9].copy_from_slice(&(n as u32).to_le_bytes());
    h
}

/// Appends a raw header (any kind byte, an unknown one included).
pub fn put_header(out: &mut Vec<u8>, channel: u32, kind: u8, n: usize) {
    out.extend_from_slice(&header_bytes(channel, kind, n));
}

/// Appends one frame. False (and nothing appended) if the payload is over MAX_PAYLOAD.
pub fn encode(out: &mut Vec<u8>, channel: u32, kind: Kind, payload: &[u8]) -> bool {
    encode_raw(out, channel, kind as u8, payload)
}

/// encode with a raw kind byte (tests, a newer kind).
pub fn encode_raw(out: &mut Vec<u8>, channel: u32, kind: u8, payload: &[u8]) -> bool {
    if payload.len() > MAX_PAYLOAD {
        return false;
    }
    out.reserve(HEADER_SIZE + payload.len());
    put_header(out, channel, kind, payload.len());
    out.extend_from_slice(payload);
    true
}

pub fn parse_header(b: &[u8]) -> Option<Header> {
    if b.len() < HEADER_SIZE {
        return None;
    }
    Some(Header { channel: u32::from_le_bytes([b[0], b[1], b[2], b[3]]), kind: b[4], len: u32::from_le_bytes([b[5], b[6], b[7], b[8]]) })
}

/// The first whole frame in b and how many bytes it took. TooLarge is known from the header
/// alone, before the payload arrives.
pub fn next_frame(b: &[u8]) -> Result<(Frame<'_>, usize), FrameError> {
    let h = parse_header(b).ok_or(FrameError::NeedMore)?;
    if h.len as usize > MAX_PAYLOAD {
        return Err(FrameError::TooLarge);
    }
    let end = HEADER_SIZE + h.len as usize;
    if b.len() < end {
        return Err(FrameError::NeedMore);
    }
    Ok((Frame { channel: h.channel, kind: h.kind, payload: &b[HEADER_SIZE..end] }, end))
}

/// A byte stream in, whole frames out. After TooLarge the stream stays failed (its owner closes
/// the connection). Drain with `next` after every `feed`: the buffer holds whatever has not been
/// taken out.
#[derive(Default, Debug)]
pub struct Stream {
    buf: Vec<u8>,
    head: usize,
    failed: bool,
}

const COMPACT_AT: usize = 64 * 1024;

impl Stream {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn feed(&mut self, b: &[u8]) {
        if self.failed {
            return;
        }
        if self.head > 0 && self.head == self.buf.len() {
            self.buf.clear();
            self.head = 0;
        } else if self.head > COMPACT_AT && self.head * 2 > self.buf.len() {
            self.buf.drain(..self.head);
            self.head = 0;
        }
        self.buf.extend_from_slice(b);
    }

    /// The next whole frame, valid until the next feed or next.
    #[allow(clippy::should_implement_trait)] // it lends from the buffer: not an Iterator
    pub fn next(&mut self) -> Result<Frame<'_>, FrameError> {
        if self.failed {
            return Err(FrameError::TooLarge);
        }
        let start = self.head;
        match next_frame(&self.buf[start..]) {
            Ok((f, used)) => {
                let (channel, kind) = (f.channel, f.kind);
                self.head += used;
                Ok(Frame { channel, kind, payload: &self.buf[start + HEADER_SIZE..start + used] })
            }
            Err(FrameError::TooLarge) => {
                self.failed = true;
                Err(FrameError::TooLarge)
            }
            Err(e) => Err(e),
        }
    }

    /// Bytes fed but not yet returned as frames.
    pub fn pending(&self) -> usize {
        self.buf.len() - self.head
    }

    pub fn failed(&self) -> bool {
        self.failed
    }

    /// The read offset into the buffer (compaction tests).
    pub fn head(&self) -> usize {
        self.head
    }

    /// Whether a whole frame (or a fatal header) waits in the buffer.
    pub fn ready(&self) -> bool {
        !matches!(next_frame(&self.buf[self.head..]), Err(FrameError::NeedMore))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_layout() {
        let mut b = Vec::new();
        assert!(encode(&mut b, 0x0102_0304, Kind::Data, b"hi"));
        assert_eq!(b, b"\x04\x03\x02\x01\x01\x02\x00\x00\x00hi");
        let (f, used) = next_frame(&b).unwrap();
        assert_eq!(used, 11);
        assert_eq!(f.channel, 0x0102_0304);
        assert_eq!(f.kind, Kind::Data as u8);
        assert_eq!(f.payload, b"hi");
        // kind numbers, frozen
        let nums: Vec<u8> = Kind::ALL.iter().map(|k| *k as u8).collect();
        assert_eq!(nums, [1, 2, 3, 4, 5, 6]);
        assert!(!is_known(0) && !is_known(7) && !is_known(255));
        for k in Kind::ALL {
            assert_eq!(Kind::from_u8(k as u8), Some(k));
        }
    }

    #[test]
    fn frame_limits() {
        let mut b = vec![0u8; HEADER_SIZE];
        b[4] = Kind::Snapshot as u8;
        b[5..9].copy_from_slice(&[0, 0, 0, 1]); // exactly 16 MiB: allowed, needs more bytes
        assert_eq!(next_frame(&b).unwrap_err(), FrameError::NeedMore);
        b[5] = 1; // 16 MiB + 1: fatal at the header
        assert_eq!(next_frame(&b).unwrap_err(), FrameError::TooLarge);
        b[5..9].copy_from_slice(&[0xff; 4]);
        assert_eq!(next_frame(&b).unwrap_err(), FrameError::TooLarge);
        for n in 0..HEADER_SIZE {
            assert_eq!(next_frame(&b[..n]).unwrap_err(), FrameError::NeedMore);
        }
        let big = vec![0u8; MAX_PAYLOAD + 1];
        let mut out = Vec::new();
        assert!(!encode(&mut out, 1, Kind::Data, &big));
        assert!(out.is_empty());
        assert!(encode(&mut out, 1, Kind::Data, &big[..MAX_PAYLOAD]));
        let (f, used) = next_frame(&out).unwrap();
        assert_eq!(used, HEADER_SIZE + MAX_PAYLOAD);
        assert_eq!(f.payload.len(), MAX_PAYLOAD);
        // a failed stream stays failed
        let mut s = Stream::new();
        s.feed(&b);
        assert_eq!(s.next().unwrap_err(), FrameError::TooLarge);
        s.feed(&out);
        assert_eq!(s.next().unwrap_err(), FrameError::TooLarge);
    }

    // Compaction keeps a partial frame whole: a frame over 64 KiB is read (so head passes the
    // threshold), then part of the next arrives, then the rest.
    #[test]
    fn stream_compaction() {
        let big: Vec<u8> = (0..100_000u32).map(|i| (i * 13) as u8).collect();
        let small: Vec<u8> = (0..30_000u32).map(|i| (i * 7 + 1) as u8).collect();
        let mut b = Vec::new();
        encode(&mut b, 1, Kind::Snapshot, &big);
        let first = b.len();
        encode(&mut b, 2, Kind::Data, &small);
        let mut s = Stream::new();
        let cut = first + 10_000;
        s.feed(&b[..cut]);
        {
            let f = s.next().unwrap();
            assert!(f.channel == 1 && f.payload == &big[..]);
        }
        assert_eq!(s.next().unwrap_err(), FrameError::NeedMore);
        s.feed(&b[cut..]); // compacts: head > 64 KiB and more than half the buffer
        assert_eq!(s.head(), 0);
        let f = s.next().unwrap();
        assert!(f.channel == 2 && f.payload == &small[..]);
        assert_eq!(s.pending(), 0);
    }
}
