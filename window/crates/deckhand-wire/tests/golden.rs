//! The frozen corewire v1 encoding (src/corewire/wire_test.odin): every golden vector in
//! tests/framed-wire/v1/ is what this codec writes for its frame, decodes whole, and every kind
//! has one. Plus the stream decoder's chunking and a bounded fuzz pass.

use std::collections::BTreeSet;
use std::path::PathBuf;

use deckhand_wire::frame::{FrameError, HEADER_SIZE, JSON_CHANNEL, Kind, Stream, encode, is_known, next_frame, put_header};

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../tests/framed-wire/v1")
}

/// wire_test.odin's golden_frames, frame for frame.
fn golden_frames() -> Vec<(&'static str, Vec<u8>)> {
    let add = |channel: u32, kind: Kind, payload: &[u8]| {
        let mut b = Vec::new();
        assert!(encode(&mut b, channel, kind, payload));
        b
    };
    vec![
        ("data-json", add(JSON_CHANNEL, Kind::Data, br#"{"id":1,"method":"state.subscribe"}"#)),
        ("data-terminal", add(7, Kind::Data, b"ls\r")),
        ("snapshot", add(0x0102_0304, Kind::Snapshot, b"")),
        ("resize", add(7, Kind::Resize, b"")),
        ("credit", add(7, Kind::Credit, b"")),
        ("close", add(7, Kind::Close, b"")),
        ("focus", add(0xffff_ffff, Kind::Focus, b"")),
    ]
}

#[test]
fn golden_vectors() {
    let dir = golden_dir();
    let on_disk: BTreeSet<String> = std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())).map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    let ours: BTreeSet<String> = golden_frames().iter().map(|(n, _)| format!("{n}.bin")).collect();
    assert_eq!(on_disk, ours, "every vector on disk is one this codec writes, and none is missing");
    let mut covered = BTreeSet::new();
    for (name, bytes) in golden_frames() {
        let path = dir.join(format!("{name}.bin"));
        let want = std::fs::read(&path).unwrap_or_else(|e| panic!("{} missing: {e}", path.display()));
        assert_eq!(want, bytes, "{}: a frozen encoding changed", path.display());
        let (f, used) = next_frame(&want).unwrap();
        assert_eq!(used, want.len());
        assert!(is_known(f.kind));
        // and through the stream decoder, a byte at a time
        let mut s = Stream::new();
        let mut got = 0;
        for b in &want {
            s.feed(std::slice::from_ref(b));
            while let Ok(g) = s.next() {
                assert_eq!((g.channel, g.kind, g.payload), (f.channel, f.kind, f.payload));
                got += 1;
            }
        }
        assert_eq!(got, 1);
        covered.insert(f.kind);
    }
    let all: BTreeSet<u8> = Kind::ALL.iter().map(|k| *k as u8).collect();
    assert_eq!(covered, all, "every kind has a vector");
}

/// A small deterministic PRNG (xorshift64*), so the property runs are reproducible.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

// Random chunking: the stream decoder yields the same frames however the bytes arrive.
#[test]
fn stream_chunking() {
    let mut all = Vec::new();
    for (_, g) in golden_frames() {
        all.extend_from_slice(&g);
    }
    let big: Vec<u8> = (0..200_000u32).map(|i| (i * 7) as u8).collect();
    encode(&mut all, 9, Kind::Snapshot, &big);
    put_header(&mut all, 9, 200, 3); // an unknown kind: decoded, then ignored by its receiver
    all.extend_from_slice(b"abc");
    let want = golden_frames().len() + 2;
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..50 {
        let mut s = Stream::new();
        let (mut got, mut unknown, mut i) = (0, 0, 0);
        while i < all.len() {
            let max = if rng.below(2) == 0 { 7 } else { 70_000 };
            let n = (1 + rng.below(max)).min(all.len() - i);
            s.feed(&all[i..i + n]);
            i += n;
            loop {
                match s.next() {
                    Ok(f) => {
                        got += 1;
                        if !is_known(f.kind) {
                            unknown += 1;
                        }
                        if f.kind == Kind::Snapshot as u8 && f.channel == 9 {
                            assert_eq!(f.payload, &big[..]);
                        }
                    }
                    Err(e) => {
                        assert_eq!(e, FrameError::NeedMore);
                        break;
                    }
                }
            }
        }
        assert_eq!((got, unknown, s.pending()), (want, 1, 0));
    }
}

// A bounded fuzz pass: random and mutated bytes never panic the decoder, a frame never reads past
// its input, and a stream fed the same bytes in random chunks gives the same frames as one
// next_frame walk.
#[test]
fn decoder_fuzz() {
    let seeds: Vec<Vec<u8>> = golden_frames().into_iter().map(|(_, b)| b).collect();
    let mut rng = Rng(0xdead_beef_cafe_f00d);
    for _ in 0..40_000 {
        let mut buf: Vec<u8> = Vec::new();
        match rng.below(3) {
            0 => {
                let n = rng.below(200);
                put_header(&mut buf, rng.next() as u32, rng.below(256) as u8, n);
                buf.extend((0..n).map(|_| rng.below(256) as u8));
            }
            1 => {
                for _ in 0..1 + rng.below(3) {
                    buf.extend_from_slice(&seeds[rng.below(seeds.len())]);
                }
                for _ in 0..1 + rng.below(4) {
                    if buf.is_empty() {
                        break;
                    }
                    let at = rng.below(buf.len());
                    match rng.below(3) {
                        0 => buf[at] ^= 1 << rng.below(8),
                        1 => buf.insert(at, rng.below(256) as u8),
                        _ => buf.truncate(at),
                    }
                }
            }
            _ => buf.extend((0..rng.below(64)).map(|_| rng.below(256) as u8)),
        }
        let mut walk = Vec::new();
        let mut rest = &buf[..];
        let walk_err = loop {
            match next_frame(rest) {
                Ok((f, used)) => {
                    assert!(used >= HEADER_SIZE && used <= rest.len());
                    assert_eq!(f.payload.len(), used - HEADER_SIZE);
                    walk.push(f.to_owned());
                    rest = &rest[used..];
                }
                Err(e) => break e,
            }
        };
        let mut s = Stream::new();
        let (mut n, mut i, mut stream_err) = (0, 0, None);
        while i < buf.len() && stream_err != Some(FrameError::TooLarge) {
            let k = (1 + rng.below(32)).min(buf.len() - i);
            s.feed(&buf[i..i + k]);
            i += k;
            loop {
                match s.next() {
                    Ok(f) => {
                        let w = &walk[n];
                        assert_eq!((f.channel, f.kind, f.payload), (w.channel, w.kind, &w.payload[..]));
                        n += 1;
                    }
                    Err(e) => {
                        stream_err = Some(e);
                        break;
                    }
                }
            }
        }
        assert_eq!(n, walk.len());
        if walk_err == FrameError::TooLarge {
            assert_eq!(stream_err, Some(FrameError::TooLarge));
        }
    }
}
