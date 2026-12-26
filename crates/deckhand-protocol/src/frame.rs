//! How messages and terminal bytes share one link. A frame is
//!
//! ```text
//! [channel u32][kind u8][length u32][payload: length bytes]      numbers are little-endian
//! ```
//!
//! Channel 0 carries JSON messages and nothing else. Every other channel is one stream the core opened for
//! this link: a terminal, or a file being sent. Bytes of a stream carry their offset, both ways, so after a
//! lost link each side says where it was, and nothing is typed or shown twice.
//!
//! Every program of ours speaks frames. A client that needs no streams, like a script of the user's own, may speak the same
//! messages as lines of JSON. The first byte tells which: a frame of channel 0 starts with a zero, a line with `{`.
//!
//! A kind's number is never changed or used again. A reader skips a kind it doesn't know.

use crate::{
    limits::{CHUNK_BYTES_MAX, COLUMNS_MAX, FRAME_BYTES_MAX, ROWS_MAX},
    macros::checked,
};

pub const HEADER_BYTES: usize = 9;

/// A stream of this link. 0 is no stream: that is where messages go.
pub type Channel = std::num::NonZeroU32;

checked! {
    /// A terminal's size: columns and rows, 1 to `COLUMNS_MAX` and `ROWS_MAX`, and the pixels of the screen that all of
    /// them together take: a cell needn't be whole pixels. 0 pixels: nobody knows.
    #[derive(Copy, Eq)]
    pub struct Grid {
        #[cfg_attr(feature = "export", schemars(range(min = 1, max = COLUMNS_MAX)))] cols: u16,
        #[cfg_attr(feature = "export", schemars(range(min = 1, max = ROWS_MAX)))] rows: u16,
        width: u16,
        height: u16
    }
}

impl Grid {
    /// Whether a terminal can have this size. No message or frame with another is read.
    pub fn check(&self) -> Result<(), &'static str> {
        let fits = (1..=COLUMNS_MAX).contains(&self.cols) && (1..=ROWS_MAX).contains(&self.rows);
        if fits { Ok(()) } else { Err("a terminal has 1 to 2000 columns and 1 to 1000 rows") }
    }
    fn bytes(self) -> [u8; 8] {
        let mut out = [0; 8];
        for (to, side) in out.chunks_mut(2).zip([self.cols, self.rows, self.width, self.height]) {
            to.copy_from_slice(&side.to_le_bytes());
        }
        out
    }
    fn read(from: [u8; 8]) -> Option<Self> {
        let at = |i: usize| u16::from_le_bytes([from[i], from[i + 1]]);
        let grid = Self { cols: at(0), rows: at(2), width: at(4), height: at(6) };
        grid.check().is_ok().then_some(grid)
    }
}

/// How a terminal's picture is written down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SnapshotFormat {
    /// Bytes that draw it again in any terminal.
    Vt = 1,
    /// Ghostty's own, exact. Only between programs of one machine: its reader trusts what it reads.
    Ghostty = 2,
}

/// One frame, its bytes still where they were read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frame<'a> {
    /// One JSON message.
    Message(&'a [u8]),
    /// Bytes of a stream from `offset` on: a program's output, what the user typed for it, or a piece of
    /// something large. At most `CHUNK_BYTES_MAX`.
    Data { channel: Channel, offset: u64, bytes: &'a [u8] },
    /// Only from a client: like the `Data` that its user types, and counted with that, but the terminal says it by itself.
    /// The mouse moved, a wheel that turns into arrow keys, the keyboard came or went.
    Report { channel: Channel, offset: u64, bytes: &'a [u8] },
    /// The whole picture at `offset`, instead of the bytes before it.
    Snapshot { channel: Channel, offset: u64, grid: Grid, format: SnapshotFormat, bytes: &'a [u8] },
    /// The size, from `offset` on.
    Resize { channel: Channel, offset: u64, grid: Grid },
    /// Deckhand itself has typed there at `offset` for somebody: whoever has scrolled back goes down to where it shows. What
    /// a viewer types scrolls only that viewer, by itself.
    Scroll { channel: Channel, offset: u64 },
    /// The reader took this many bytes more; the writer may send as many again.
    Credit { channel: Channel, bytes: u32 },
    /// The stream is over. Its channel can be used again. (Of a terminal's the core says it in a message.)
    Close { channel: Channel },
    /// The terminal got or lost the keyboard on this client's screen.
    Focus { channel: Channel, gained: bool },
    /// A kind this build doesn't know: skip it.
    Unknown { channel: u32, kind: u8 },
}

/// Bytes that aren't frames. The link ends: nobody can tell where the next frame begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadFrame {
    TooLarge,
    /// A message on a stream's channel, or a stream's frame on channel 0.
    WrongChannel,
    /// The payload isn't what its kind says.
    Malformed,
}

const DATA: u8 = 1;
const SNAPSHOT: u8 = 2;
const RESIZE: u8 = 3;
const CREDIT: u8 = 4;
const CLOSE: u8 = 5;
const FOCUS: u8 = 6;
const MESSAGE: u8 = 7;
const REPORT: u8 = 8;
const SCROLL: u8 = 9;

impl<'a> Frame<'a> {
    /// The first frame of `buf` and how many bytes it took, or `None` until more of it came. `max` is the
    /// largest payload taken now: `HELLO_BYTES_MAX` before the hello, `FRAME_BYTES_MAX` after it.
    pub fn split(buf: &'a [u8], max: u32) -> Result<Option<(Self, usize)>, BadFrame> {
        let Some((head, rest)) = buf.split_first_chunk::<HEADER_BYTES>() else { return Ok(None) };
        let [c0, c1, c2, c3, kind, l0, l1, l2, l3] = *head;
        let length = u32::from_le_bytes([l0, l1, l2, l3]);
        if length > max {
            return Err(BadFrame::TooLarge);
        }
        let Some(payload) = rest.get(..length as usize) else { return Ok(None) };
        let frame = Self::read(u32::from_le_bytes([c0, c1, c2, c3]), kind, payload)?;
        Ok(Some((frame, HEADER_BYTES + payload.len())))
    }

    fn read(channel: u32, kind: u8, payload: &'a [u8]) -> Result<Self, BadFrame> {
        if !(DATA..=SCROLL).contains(&kind) {
            return Ok(Self::Unknown { channel, kind });
        }
        let stream = Channel::new(channel);
        if kind == MESSAGE {
            return if stream.is_none() { Ok(Self::Message(payload)) } else { Err(BadFrame::WrongChannel) };
        }
        let channel = stream.ok_or(BadFrame::WrongChannel)?;
        let with_offset = || payload.split_first_chunk::<8>().map(|(offset, rest)| (u64::from_le_bytes(*offset), rest));
        if matches!(kind, DATA | REPORT) && payload.len() > 8 + CHUNK_BYTES_MAX as usize {
            return Err(BadFrame::TooLarge);
        }
        let frame = match kind {
            DATA => with_offset().map(|(offset, bytes)| Self::Data { channel, offset, bytes }),
            REPORT => with_offset().map(|(offset, bytes)| Self::Report { channel, offset, bytes }),
            SNAPSHOT => with_offset().and_then(|(offset, rest)| {
                let (grid, rest) = rest.split_first_chunk::<8>()?;
                let (format, bytes) = rest.split_first()?;
                let format = match format {
                    1 => SnapshotFormat::Vt,
                    2 => SnapshotFormat::Ghostty,
                    _ => return None,
                };
                Some(Self::Snapshot { channel, offset, grid: Grid::read(*grid)?, format, bytes })
            }),
            RESIZE => with_offset().and_then(|(offset, grid)| Some(Self::Resize { channel, offset, grid: Grid::read(grid.try_into().ok()?)? })),
            SCROLL => with_offset().and_then(|(offset, rest)| rest.is_empty().then_some(Self::Scroll { channel, offset })),
            CREDIT => payload.try_into().ok().map(|bytes| Self::Credit { channel, bytes: u32::from_le_bytes(bytes) }),
            CLOSE => payload.is_empty().then_some(Self::Close { channel }),
            FOCUS => match payload {
                [0] => Some(Self::Focus { channel, gained: false }),
                [1] => Some(Self::Focus { channel, gained: true }),
                _ => None,
            },
            _ => unreachable!("the range above"),
        };
        frame.ok_or(BadFrame::Malformed)
    }

    /// Adds the frame to `out`.
    ///
    /// # Panics
    /// If the payload is over `FRAME_BYTES_MAX`, or the piece of a stream over `CHUNK_BYTES_MAX`: whoever makes
    /// frames cuts them first.
    pub fn write(&self, out: &mut Vec<u8>) {
        let (head, bytes) = self.head();
        out.extend_from_slice(&head);
        out.extend_from_slice(bytes);
    }

    /// The frame as what goes before its bytes, and the bytes themselves: they needn't be copied to be sent
    /// to several clients.
    pub fn head(&self) -> (Vec<u8>, &'a [u8]) {
        let (channel, kind, fields, bytes): (u32, u8, Vec<u8>, &[u8]) = match *self {
            Self::Message(json) => (0, MESSAGE, vec![], json),
            Self::Data { channel, offset, bytes } => (channel.get(), DATA, offset.to_le_bytes().into(), bytes),
            Self::Report { channel, offset, bytes } => (channel.get(), REPORT, offset.to_le_bytes().into(), bytes),
            Self::Snapshot { channel, offset, grid, format, bytes } => (channel.get(), SNAPSHOT, [&offset.to_le_bytes()[..], &grid.bytes(), &[format as u8]].concat(), bytes),
            Self::Resize { channel, offset, grid } => (channel.get(), RESIZE, [offset.to_le_bytes(), grid.bytes()].concat(), &[]),
            Self::Scroll { channel, offset } => (channel.get(), SCROLL, offset.to_le_bytes().into(), &[]),
            Self::Credit { channel, bytes } => (channel.get(), CREDIT, bytes.to_le_bytes().into(), &[]),
            Self::Close { channel } => (channel.get(), CLOSE, vec![], &[]),
            Self::Focus { channel, gained } => (channel.get(), FOCUS, vec![u8::from(gained)], &[]),
            Self::Unknown { channel, kind } => (channel, kind, vec![], &[]),
        };
        assert!(!matches!(kind, DATA | REPORT) || bytes.len() <= CHUNK_BYTES_MAX as usize, "a piece within CHUNK_BYTES_MAX");
        let length = u32::try_from(fields.len() + bytes.len()).ok().filter(|length| *length <= FRAME_BYTES_MAX);
        let length = length.expect("a frame within FRAME_BYTES_MAX");
        ([&channel.to_le_bytes()[..], &[kind], &length.to_le_bytes(), &fields].concat(), bytes)
    }
}

/// The first line of `buf`, without its end, and how many bytes it took: for clients that speak lines. A line is the
/// same message as the payload of a frame, so `max` is what it is for `Frame::split`.
pub fn split_line(buf: &[u8], max: u32) -> Result<Option<(&[u8], usize)>, BadFrame> {
    let end = buf.iter().take(max as usize + 1).position(|byte| *byte == b'\n');
    match end {
        Some(end) => Ok(Some((&buf[..end], end + 1))),
        None if buf.len() > max as usize => Err(BadFrame::TooLarge),
        None => Ok(None),
    }
}

/// What a forwarded port's stream begins with: the port on the other machine's own 127.0.0.1, and nothing
/// else. It has no room for a host, so it can't become a way into that machine's network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForwardHeader {
    pub port: std::num::NonZeroU16,
}

impl ForwardHeader {
    pub const BYTES: usize = 2;
    pub fn write(self) -> [u8; Self::BYTES] {
        self.port.get().to_be_bytes()
    }
    /// `None` for port 0, which would mean "any".
    pub fn read(bytes: [u8; Self::BYTES]) -> Option<Self> {
        std::num::NonZeroU16::new(u16::from_be_bytes(bytes)).map(|port| Self { port })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn channel(n: u32) -> Channel {
        Channel::new(n).unwrap()
    }
    const GRID: Grid = Grid { cols: 80, rows: 24, width: 720, height: 444 };

    fn written(frame: Frame<'_>) -> Vec<u8> {
        let mut out = vec![];
        frame.write(&mut out);
        out
    }

    /// The bytes themselves: another build has to read them.
    #[test]
    fn the_bytes_never_change() {
        let cases: [(Frame<'_>, &[u8]); 10] = [
            (Frame::Message(b"{}"), b"\0\0\0\0\x07\x02\0\0\0{}"),
            (Frame::Data { channel: channel(1), offset: 258, bytes: b"ls" }, b"\x01\0\0\0\x01\x0a\0\0\0\x02\x01\0\0\0\0\0\0ls"),
            (Frame::Snapshot { channel: channel(1), offset: 3, grid: GRID, format: SnapshotFormat::Vt, bytes: b"$" }, b"\x01\0\0\0\x02\x12\0\0\0\x03\0\0\0\0\0\0\0\x50\0\x18\0\xd0\x02\xbc\x01\x01$"),
            (Frame::Resize { channel: channel(2), offset: 3, grid: GRID }, b"\x02\0\0\0\x03\x10\0\0\0\x03\0\0\0\0\0\0\0\x50\0\x18\0\xd0\x02\xbc\x01"),
            (Frame::Credit { channel: channel(256), bytes: 65536 }, b"\0\x01\0\0\x04\x04\0\0\0\0\0\x01\0"),
            (Frame::Close { channel: channel(1) }, b"\x01\0\0\0\x05\0\0\0\0"),
            (Frame::Focus { channel: channel(1), gained: true }, b"\x01\0\0\0\x06\x01\0\0\0\x01"),
            (Frame::Report { channel: channel(1), offset: 258, bytes: b"\x1b[I" }, b"\x01\0\0\0\x08\x0b\0\0\0\x02\x01\0\0\0\0\0\0\x1b[I"),
            (Frame::Scroll { channel: channel(1), offset: 3 }, b"\x01\0\0\0\x09\x08\0\0\0\x03\0\0\0\0\0\0\0"),
            (Frame::Unknown { channel: 9, kind: 200 }, b"\x09\0\0\0\xc8\0\0\0\0"),
        ];
        for (frame, bytes) in cases {
            assert_eq!(written(frame), bytes, "{frame:?}");
            assert_eq!(Frame::split(bytes, FRAME_BYTES_MAX), Ok(Some((frame, bytes.len()))));
        }
    }

    #[test]
    fn what_is_no_frame_ends_the_link() {
        let head = |channel: u32, kind: u8, payload: &[u8]| [&channel.to_le_bytes()[..], &[kind], &(payload.len() as u32).to_le_bytes(), payload].concat();
        let read = |bytes: &[u8]| Frame::split(bytes, FRAME_BYTES_MAX).map(drop);
        assert_eq!(read(&head(1, MESSAGE, b"{}")), Err(BadFrame::WrongChannel));
        for kind in (DATA..=SCROLL).filter(|kind| *kind != MESSAGE) {
            assert_eq!(read(&head(0, kind, &[0; 40])), Err(BadFrame::WrongChannel), "kind {kind}");
        }
        for (kind, payload) in [
            (DATA, &[0; 7][..]),
            (SNAPSHOT, &[0; 16]),
            (RESIZE, &[1; 15]),
            (RESIZE, &[1; 17]),
            (CREDIT, &[0; 3]),
            (CREDIT, &[0; 5]),
            (CLOSE, &[0]),
            (FOCUS, &[]),
            (FOCUS, &[2]),
            (REPORT, &[0; 7]),
            (SCROLL, &[0; 7]),
            (SCROLL, &[0; 9]),
        ] {
            assert_eq!(read(&head(1, kind, payload)), Err(BadFrame::Malformed), "kind {kind} {payload:?}");
        }
        // (the largest and one more: with a larger one the session holder refuses the terminal, and the emulator ends the core)
        for (cols, rows, is_read) in [(0, 24, false), (80, 0, false), (1, 1, true), (2000, 1000, true), (2001, 1000, false), (2000, 1001, false)] {
            let grid = Grid { cols, rows, width: 0, height: u16::MAX }.bytes();
            for (kind, rest) in [(RESIZE, &[][..]), (SNAPSHOT, &[1])] {
                let expected = if is_read { Ok(()) } else { Err(BadFrame::Malformed) };
                assert_eq!(read(&head(1, kind, &[&[0; 8][..], &grid, rest].concat())), expected, "{cols} x {rows}");
            }
        }
        assert_eq!(read(&head(1, SNAPSHOT, &[&[0; 8][..], &GRID.bytes(), &[3]].concat())), Err(BadFrame::Malformed));
        assert!(read(&head(7, 200, b"later")).is_ok(), "a kind of a later build is skipped");
    }

    #[test]
    fn the_largest_frame_and_one_byte_more() {
        let bytes = written(Frame::Message(&[b' '; 16]));
        assert!(matches!(Frame::split(&bytes, 16), Ok(Some(_))));
        assert_eq!(Frame::split(&bytes, 15), Err(BadFrame::TooLarge));
        assert_eq!(Frame::split(&bytes[..HEADER_BYTES], 15), Err(BadFrame::TooLarge), "said before its bytes are taken in");
    }

    #[test]
    fn a_piece_of_a_stream_is_small() {
        for kind in [DATA, REPORT] {
            let piece = |length: u32| [&[1, 0, 0, 0, kind][..], &(8 + length).to_le_bytes(), &vec![0; 8 + length as usize]].concat();
            assert!(matches!(Frame::split(&piece(CHUNK_BYTES_MAX), FRAME_BYTES_MAX), Ok(Some(_))));
            assert_eq!(Frame::split(&piece(CHUNK_BYTES_MAX + 1), FRAME_BYTES_MAX), Err(BadFrame::TooLarge));
            let write = |length: u32| {
                let (channel, bytes) = (channel(1), vec![0; length as usize]);
                std::panic::catch_unwind(|| written(if kind == DATA { Frame::Data { channel, offset: 0, bytes: &bytes } } else { Frame::Report { channel, offset: 0, bytes: &bytes } }))
            };
            assert!(write(CHUNK_BYTES_MAX).is_ok() && write(CHUNK_BYTES_MAX + 1).is_err());
        }
    }

    #[test]
    fn a_line_and_a_line_too_long() {
        assert_eq!(split_line(b"{}\n{", 8), Ok(Some((&b"{}"[..], 3))));
        assert_eq!(split_line(b"12345678\n", 8), Ok(Some((&b"12345678"[..], 9))));
        assert_eq!(split_line(b"12345678", 8), Ok(None));
        assert_eq!(split_line(b"123456789", 8), Err(BadFrame::TooLarge));
        assert_eq!(split_line(b"123456789\n", 8), Err(BadFrame::TooLarge));
    }

    #[test]
    fn a_forward_is_a_port_and_nothing_else() {
        for port in 0..=u16::MAX {
            let read = ForwardHeader::read(port.to_be_bytes());
            assert_eq!(read.map(ForwardHeader::write), (port != 0).then(|| port.to_be_bytes()));
        }
        assert_eq!(size_of::<ForwardHeader>(), ForwardHeader::BYTES);
    }

    proptest! {
        #[test]
        fn frames_come_back_as_they_were(kind in 0u8..9, n in 1u32.., offset in any::<u64>(), bytes in proptest::collection::vec(any::<u8>(), 0..64), cols in 1u16..=COLUMNS_MAX, gained in any::<bool>(), cut in any::<prop::sample::Index>()) {
            let (channel, grid) = (channel(n), Grid { cols, ..GRID });
            let frame = match kind {
                0 => Frame::Message(&bytes),
                1 => Frame::Data { channel, offset, bytes: &bytes },
                2 => Frame::Snapshot { channel, offset, grid, format: if gained { SnapshotFormat::Vt } else { SnapshotFormat::Ghostty }, bytes: &bytes },
                3 => Frame::Resize { channel, offset, grid },
                4 => Frame::Credit { channel, bytes: n },
                5 => Frame::Close { channel },
                6 => Frame::Report { channel, offset, bytes: &bytes },
                7 => Frame::Scroll { channel, offset },
                _ => Frame::Focus { channel, gained },
            };
            let mut all = written(frame);
            let whole = all.len();
            prop_assert_eq!(Frame::split(&all[..cut.index(whole)], FRAME_BYTES_MAX), Ok(None), "until all of it came");
            all.extend_from_slice(b"next");
            prop_assert_eq!(Frame::split(&all, FRAME_BYTES_MAX), Ok(Some((frame, whole))));
        }

        #[test]
        fn no_bytes_make_it_panic(bytes in proptest::collection::vec(any::<u8>(), 0..64)) {
            let _ = Frame::split(&bytes, 1024);
        }
    }
}
