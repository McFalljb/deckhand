//! The window's question to the session holder's supervisor while its core never comes up (P6;
//! holder_client.odin's holder_supervise_ask): SUPERVISE{op: "status" | "use_previous"} as the
//! first frame on a holder socket of ours whose code is the holder's, answered by
//! SUPERVISE_STATUS. The holder wire's frame is [kind u8][terminal u32 LE][len u32 LE][payload]
//! (src/holderwire: a different field order from corewire's), its control payloads JSON.

use std::io::{Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

use deckhand_wire::trust::{self, CORE_IDS, Decision, Peer};
use serde::Deserialize;

use crate::paths::holder_socks;

pub const HOLDER_HEADER_SIZE: usize = 9;
/// a JSON control payload of a known kind, at most
pub const HOLDER_MAX_CONTROL: usize = 1024 * 1024;
pub const KIND_SUPERVISE: u8 = 33;
pub const KIND_SUPERVISE_STATUS: u8 = 34;

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct SuperviseStatus {
    /// a core is attached
    #[serde(default)]
    pub core: bool,
    /// failed cores and launches in a row (since the last healthy core)
    #[serde(default)]
    pub crashes: i64,
    /// it stopped relaunching
    #[serde(default)]
    pub gave_up: bool,
    /// a previous core is installed (Use previous core can work)
    #[serde(default)]
    pub previous: bool,
}

/// SUPERVISE{op} as a holder frame.
pub fn encode_supervise(op: &str) -> Vec<u8> {
    let payload = format!(r#"{{"op":{}}}"#, serde_json::to_string(op).expect("a string encodes"));
    let mut out = Vec::with_capacity(HOLDER_HEADER_SIZE + payload.len());
    out.push(KIND_SUPERVISE);
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload.as_bytes());
    out
}

#[derive(Debug, PartialEq, Eq)]
pub enum Decoded {
    NeedMore,
    Status(SuperviseStatus),
    /// another kind first, a payload too large, or bad JSON: not an answer
    Other,
}

/// The first holder frame in b, if it is a SUPERVISE_STATUS.
pub fn decode_status(b: &[u8]) -> Decoded {
    if b.len() < HOLDER_HEADER_SIZE {
        return Decoded::NeedMore;
    }
    let kind = b[0];
    let len = u32::from_le_bytes([b[5], b[6], b[7], b[8]]) as usize;
    if len > HOLDER_MAX_CONTROL {
        return Decoded::Other;
    }
    if b.len() < HOLDER_HEADER_SIZE + len {
        return Decoded::NeedMore;
    }
    if kind != KIND_SUPERVISE_STATUS {
        return Decoded::Other;
    }
    match serde_json::from_slice(&b[HOLDER_HEADER_SIZE..HOLDER_HEADER_SIZE + len]) {
        Ok(st) => Decoded::Status(st),
        Err(_) => Decoded::Other,
    }
}

/// Asks each holder socket in run (ours, its code the holder's) until one answers. None: none did.
pub fn holder_supervise_ask(run: &Path, op: &str) -> Option<SuperviseStatus> {
    holder_supervise_ask_with(run, op, holder_peer_check)
}

/// The holder check before a byte goes: ours, and the holder's code. None: refused.
pub type HolderCheck = fn(RawFd) -> Option<Peer>;

pub fn holder_peer_check(fd: RawFd) -> Option<Peer> {
    let (peer, tok) = trust::peer_read_token(fd);
    (trust::peer_allowed(trust::own_uid(), peer) == Decision::Allow && trust::peer_dr_check(&tok, CORE_IDS).0 == Decision::Allow).then_some(peer)
}

/// holder_supervise_ask with its peer check given (tests).
pub fn holder_supervise_ask_with(run: &Path, op: &str, check: HolderCheck) -> Option<SuperviseStatus> {
    for path in holder_socks(run) {
        let Ok(mut s) = UnixStream::connect(&path) else { continue };
        let fd = s.as_raw_fd();
        let Some(peer) = check(fd) else { continue };
        if let Some(st) = ask_on(&mut s, op, Duration::from_secs(2), || trust::peer_still(peer, trust::peer_read(fd)) == Decision::Allow) {
            return Some(st);
        }
    }
    None
}

/// The question on a connected stream; still: the peer is still the one checked (after each read).
pub fn ask_on(s: &mut UnixStream, op: &str, wait: Duration, mut still: impl FnMut() -> bool) -> Option<SuperviseStatus> {
    s.write_all(&encode_supervise(op)).ok()?;
    let deadline = Instant::now() + wait;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match decode_status(&buf) {
            Decoded::Status(st) => return Some(st),
            Decoded::Other => return None,
            Decoded::NeedMore => {}
        }
        let left = deadline.checked_duration_since(Instant::now()).filter(|d| !d.is_zero())?;
        s.set_read_timeout(Some(left)).ok()?;
        let n = s.read(&mut chunk).ok()?;
        if n == 0 || !still() {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(kind: u8, payload: &str) -> Vec<u8> {
        let mut b = vec![kind];
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        b.extend_from_slice(payload.as_bytes());
        b
    }

    #[test]
    fn the_holder_frames() {
        assert_eq!(encode_supervise("status"), frame(KIND_SUPERVISE, r#"{"op":"status"}"#));
        let st = frame(KIND_SUPERVISE_STATUS, r#"{"core":false,"crashes":3,"gave_up":true,"previous":true,"newer":1}"#);
        for n in 0..st.len() {
            assert_eq!(decode_status(&st[..n]), Decoded::NeedMore);
        }
        assert_eq!(decode_status(&st), Decoded::Status(SuperviseStatus { core: false, crashes: 3, gave_up: true, previous: true }));
        assert_eq!(decode_status(&frame(32, r#"{"kind":33}"#)), Decoded::Other); // UNKNOWN{kind}: an older holder
        assert_eq!(decode_status(&frame(KIND_SUPERVISE_STATUS, "[")), Decoded::Other);
        let mut huge = vec![KIND_SUPERVISE_STATUS, 0, 0, 0, 0];
        huge.extend_from_slice(&((HOLDER_MAX_CONTROL + 1) as u32).to_le_bytes());
        assert_eq!(decode_status(&huge), Decoded::Other);
    }

    #[test]
    fn asks_a_fake_supervisor() {
        let (mut a, mut b) = UnixStream::pair().unwrap();
        let t = std::thread::spawn(move || {
            let mut got = [0u8; 64];
            let n = b.read(&mut got).unwrap();
            assert_eq!(&got[..n], &encode_supervise("use_previous")[..]);
            let st = frame(KIND_SUPERVISE_STATUS, r#"{"core":true,"crashes":0,"gave_up":false,"previous":false}"#);
            b.write_all(&st[..4]).unwrap(); // in two reads
            std::thread::sleep(Duration::from_millis(20));
            b.write_all(&st[4..]).unwrap();
        });
        let st = ask_on(&mut a, "use_previous", Duration::from_secs(5), || true).unwrap();
        assert!(st.core);
        t.join().unwrap();
        // a peer that changed between reads: no answer
        let (mut a, mut b) = UnixStream::pair().unwrap();
        std::thread::spawn(move || {
            let mut got = [0u8; 64];
            let _ = b.read(&mut got);
            let _ = b.write_all(&frame(KIND_SUPERVISE_STATUS, "{}"));
        });
        assert_eq!(ask_on(&mut a, "status", Duration::from_secs(5), || false), None);
    }

    fn not_a_byte_was_sent(l: &std::os::unix::net::UnixListener) {
        let (mut s, _) = l.accept().unwrap();
        let _ = s.set_read_timeout(Some(Duration::from_millis(200))); // EINVAL once the asker closed its end (macOS)
        let mut b = [0u8; 16];
        assert_eq!(s.read(&mut b).unwrap_or(0), 0, "refused before a byte was sent");
    }

    // A holder socket whose peer the check refuses gets no question at all (not a timed-out one).
    #[test]
    fn a_refused_holder_is_asked_nothing() {
        let dir = tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap();
        assert_eq!(holder_supervise_ask(dir.path(), "status"), None, "no holder");
        let l = std::os::unix::net::UnixListener::bind(dir.path().join("holder-0a1b2c3d.sock")).unwrap();
        let start = Instant::now();
        assert_eq!(holder_supervise_ask_with(dir.path(), "status", |_| None), None);
        assert!(start.elapsed() < Duration::from_secs(1), "refused at once, not by the 2 s wait");
        not_a_byte_was_sent(&l);
        // and one the check allows is asked (the fake answers)
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut got = [0u8; 64];
            let n = s.read(&mut got).unwrap();
            assert_eq!(&got[..n], &encode_supervise("status")[..]);
            s.write_all(&frame(KIND_SUPERVISE_STATUS, r#"{"core":true}"#)).unwrap();
            let _ = std::io::copy(&mut s, &mut std::io::sink()); // open until the asker is done (its peer check)
        });
        let st = holder_supervise_ask_with(dir.path(), "status", |fd| Some(trust::peer_read(fd))).unwrap();
        assert!(st.core);
        t.join().unwrap();
    }

    // macOS: this test binary's code is not the holder's, so the real check refuses it. (Linux has
    // no code signing: the same-user check is the whole check there.)
    #[cfg(target_os = "macos")]
    #[test]
    fn the_real_check_refuses_code_that_is_not_the_holders() {
        let dir = tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap();
        let l = std::os::unix::net::UnixListener::bind(dir.path().join("holder-0a1b2c3d.sock")).unwrap();
        let start = Instant::now();
        assert_eq!(holder_supervise_ask(dir.path(), "status"), None);
        assert!(start.elapsed() < Duration::from_secs(1));
        not_a_byte_was_sent(&l);
    }
}
