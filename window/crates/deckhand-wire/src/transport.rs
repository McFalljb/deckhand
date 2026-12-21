//! The framed wire over a connected stream (src/corewire/transport_sock.odin's rules), with a
//! reader thread and a writer thread so the UI thread never blocks on the socket: `send` only
//! queues, `try_recv` only takes what the reader decoded, and a [`Waker`] tells the owner (GPUI)
//! that something came, so nothing polls.
//!
//! Sending (OutQueue, pure and table-tested):
//! - Three queues, written in this order: channel 0 (JSON, so it never waits behind terminal
//!   data), then snapshots, then everything else.
//! - A SNAPSHOT is exempt from the cap and keeps one slot per channel: a newer one replaces one
//!   still queued (not one being written). It also drops the DATA and RESIZE frames queued for its
//!   channel before it (it carries their effect, and is written ahead of them).
//! - Other frames are refused (Full) once `cap` bytes are queued.
//! - Channel 0 and snapshots stop at the ceiling, cap + 2 largest frames: past it the transport
//!   closes (Overflow): a reader that stops is capped, then cut off.
//!
//! Reading: whole frames, a header over MAX_PAYLOAD refused (TooLarge, closed). After every read
//! that returned bytes, and before they are decoded, the owner's peer check runs (the window
//! passes trust::peer_still against the peer read at connect): false closes (PeerChanged) and the
//! bytes are dropped. The reader holds at most READ_BACKLOG decoded frames: a core that sends
//! faster than the window takes frames waits in the kernel, not in our memory.
//!
//! The connection: [`Duplex`] (a Unix stream socket; Windows' named pipe is behind the same trait,
//! W5's to fill: [`Endpoint`]).

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TryRecvError, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::frame::{HEADER_SIZE, JSON_CHANNEL, Kind, MAX_PAYLOAD, OwnedFrame, Stream, header_bytes};

/// socket.odin's socket_out_cap.
pub const OUT_CAP: usize = 4 << 20;
const READ_CHUNK: usize = 64 * 1024;
/// Decoded frames the reader keeps for the owner (transport_sock.odin's BACKLOG_MAX_FRAMES).
pub const READ_BACKLOG: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendError {
    Closed,
    /// payload over MAX_PAYLOAD
    TooLarge,
    /// cap bytes are queued (not for channel 0 or SNAPSHOT)
    Full,
    /// the hard ceiling: the transport is now closed
    Overflow,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CloseReason {
    #[default]
    None,
    /// close() on this side
    Local,
    /// EOF (every frame before it was returned)
    PeerClosed,
    /// a header over MAX_PAYLOAD
    TooLarge,
    /// EOF in the middle of a frame
    Truncated,
    /// the peer check refused the process behind the bytes
    PeerChanged,
    /// exempt sends past the ceiling
    Overflow,
    /// a read or write failed
    IoError,
}

impl CloseReason {
    /// In words, for logs and alerts (sock_reason_text).
    pub fn text(self) -> &'static str {
        match self {
            CloseReason::None => "still open",
            CloseReason::Local => "closed by this side",
            CloseReason::PeerClosed => "closed by the other side",
            CloseReason::TooLarge => "closed by this side: a frame over the size limit came",
            CloseReason::Truncated => "closed by the other side in the middle of a frame",
            CloseReason::PeerChanged => "closed by this side: the process behind the socket was not the one checked at connect",
            CloseReason::Overflow => "closed by this side: the other side stopped reading and too much was queued",
            CloseReason::IoError => "a read or write failed",
        }
    }

    /// Whether frames decoded before the close are still handed out (an EOF's are; nothing after
    /// a refusal is).
    fn drains(self) -> bool {
        matches!(self, CloseReason::None | CloseReason::Local | CloseReason::PeerClosed | CloseReason::Truncated)
    }
}

#[derive(Debug)]
struct Item {
    channel: u32,
    kind: u8,
    /// header + payload
    bytes: Vec<u8>,
}

/// The send queues and their rules, without the socket.
#[derive(Debug)]
pub struct OutQueue {
    cap: usize,
    ctl: VecDeque<Item>,
    snaps: Vec<Item>,
    data: VecDeque<Item>,
    /// bytes not written yet, the one being written included
    queued: usize,
}

impl OutQueue {
    pub fn new(cap: usize) -> Self {
        OutQueue { cap, ctl: VecDeque::new(), snaps: Vec::new(), data: VecDeque::new(), queued: 0 }
    }

    /// The most one direction may hold queued.
    pub fn ceiling(&self) -> usize {
        self.cap + 2 * (HEADER_SIZE + MAX_PAYLOAD)
    }

    pub fn queued(&self) -> usize {
        self.queued
    }

    fn replaces(o: &Item, channel: u32) -> bool {
        o.channel == channel && (o.kind == Kind::Data as u8 || o.kind == Kind::Resize as u8)
    }

    /// Queues one frame. Err(Overflow): the caller closes the transport.
    pub fn push(&mut self, channel: u32, kind: Kind, payload: &[u8]) -> Result<(), SendError> {
        if payload.len() > MAX_PAYLOAD {
            return Err(SendError::TooLarge);
        }
        let n = HEADER_SIZE + payload.len();
        let exempt = channel == JSON_CHANNEL || kind == Kind::Snapshot;
        let mut freed = 0; // what a snapshot replaces
        if kind == Kind::Snapshot {
            freed += self.snaps.iter().filter(|o| o.channel == channel).map(|o| o.bytes.len()).sum::<usize>();
            freed += self.data.iter().filter(|o| Self::replaces(o, channel)).map(|o| o.bytes.len()).sum::<usize>();
        }
        let after = self.queued - freed + n;
        if !exempt && after > self.cap {
            return Err(SendError::Full);
        }
        if after > self.ceiling() {
            return Err(SendError::Overflow);
        }
        let mut bytes = Vec::with_capacity(n);
        bytes.extend_from_slice(&header_bytes(channel, kind as u8, payload.len()));
        bytes.extend_from_slice(payload);
        let item = Item { channel, kind: kind as u8, bytes };
        if channel == JSON_CHANNEL {
            self.ctl.push_back(item);
        } else if kind == Kind::Snapshot {
            self.data.retain(|o| !Self::replaces(o, channel));
            match self.snaps.iter_mut().find(|o| o.channel == channel) {
                Some(slot) => *slot = item,
                None => self.snaps.push(item),
            }
        } else {
            self.data.push_back(item);
        }
        self.queued = after;
        self.check();
        Ok(())
    }

    /// The next frame to write (it stays counted in `queued` until `written`).
    fn pop(&mut self) -> Option<Item> {
        if let Some(i) = self.ctl.pop_front() {
            return Some(i);
        }
        if !self.snaps.is_empty() {
            return Some(self.snaps.remove(0));
        }
        self.data.pop_front()
    }

    fn written(&mut self, n: usize) {
        self.queued -= n;
    }

    fn clear(&mut self) {
        self.ctl.clear();
        self.snaps.clear();
        self.data.clear();
        self.queued = 0;
    }

    /// What is queued, in the order it will be written: (channel, kind, payload length).
    pub fn order(&self) -> Vec<(u32, u8, usize)> {
        self.ctl.iter().chain(self.snaps.iter()).chain(self.data.iter()).map(|i| (i.channel, i.kind, i.bytes.len() - HEADER_SIZE)).collect()
    }

    /// The queues' invariants: queued covers what the queues hold, one snapshot per channel.
    fn check(&self) {
        let held: usize = self.ctl.iter().chain(self.snaps.iter()).chain(self.data.iter()).map(|i| i.bytes.len()).sum();
        debug_assert!(held <= self.queued, "queued {} under what is held {}", self.queued, held);
        debug_assert!(self.queued <= self.ceiling());
        debug_assert!(self.ctl.iter().all(|i| i.channel == JSON_CHANNEL));
        debug_assert!(self.snaps.iter().enumerate().all(|(k, a)| self.snaps[k + 1..].iter().all(|b| b.channel != a.channel)));
    }
}

/// A connected byte stream both threads can use.
pub trait Duplex: Read + Write + Send + Sync + 'static {
    fn try_clone_duplex(&self) -> io::Result<Box<dyn Duplex>>;
    /// Ends both directions (the peer sees the end; a blocked read or write returns).
    fn shutdown_both(&self);
}

#[cfg(unix)]
impl Duplex for std::os::unix::net::UnixStream {
    fn try_clone_duplex(&self) -> io::Result<Box<dyn Duplex>> {
        Ok(Box::new(self.try_clone()?))
    }
    fn shutdown_both(&self) {
        let _ = self.shutdown(std::net::Shutdown::Both);
    }
}

/// Where a core listens: core.sock, or (Windows) a named pipe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Endpoint {
    Unix(std::path::PathBuf),
    NamedPipe(String),
}

impl Endpoint {
    pub fn connect(&self) -> io::Result<Box<dyn Duplex>> {
        match self {
            #[cfg(unix)]
            Endpoint::Unix(p) => Ok(Box::new(std::os::unix::net::UnixStream::connect(p)?)),
            #[cfg(not(unix))]
            Endpoint::Unix(_) => Err(io::Error::new(io::ErrorKind::Unsupported, "no Unix sockets here")),
            Endpoint::NamedPipe(_) => Err(io::Error::new(io::ErrorKind::Unsupported, "named pipes: not built yet (Windows)")),
        }
    }
}

/// Whether the socket's peer is still the process checked at connect. Runs on the reader thread
/// after each read.
pub type PeerCheck = Box<dyn FnMut() -> bool + Send>;
/// Something came (a frame, or the end): the owner looks with try_recv. Any thread.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

struct State {
    out: OutQueue,
    closed: bool,
    reason: CloseReason,
}

struct Shared {
    st: Mutex<State>,
    cv: Condvar,
    conn: Box<dyn Duplex>,
    waker: Option<Waker>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Closes for `why` (the first reason sticks) and drops what was queued.
    fn fail(&self, why: CloseReason) {
        let mut st = self.lock();
        Self::fail_locked(&mut st, why);
        drop(st);
        self.conn.shutdown_both();
        self.cv.notify_all();
        if let Some(w) = &self.waker {
            w();
        }
    }

    fn fail_locked(st: &mut State, why: CloseReason) {
        if !st.closed {
            st.closed = true;
            st.reason = why;
        }
        st.out.clear();
    }
}

pub struct Options {
    pub cap: usize,
    pub peer_check: Option<PeerCheck>,
    pub waker: Option<Waker>,
    /// bytes already read past the hello line (checked with peer_check first, like any read)
    pub initial: Vec<u8>,
}

impl Default for Options {
    fn default() -> Self {
        Options { cap: OUT_CAP, peer_check: None, waker: None, initial: Vec::new() }
    }
}

pub struct Transport {
    shared: Arc<Shared>,
    rx: Receiver<OwnedFrame>,
    threads: Vec<JoinHandle<()>>,
}

impl Transport {
    /// Takes over a connected stream: starts its reader and writer threads.
    pub fn open(conn: Box<dyn Duplex>, mut opts: Options) -> io::Result<Transport> {
        let reader_conn = conn.try_clone_duplex()?;
        let writer_conn = conn.try_clone_duplex()?;
        let shared = Arc::new(Shared { st: Mutex::new(State { out: OutQueue::new(opts.cap), closed: false, reason: CloseReason::None }), cv: Condvar::new(), conn, waker: opts.waker.take() });
        let (tx, rx) = sync_channel(READ_BACKLOG);
        let r = {
            let shared = shared.clone();
            let initial = std::mem::take(&mut opts.initial);
            let check = opts.peer_check.take();
            std::thread::Builder::new().name("deckhand-wire-read".into()).spawn(move || read_loop(shared, reader_conn, tx, check, initial))?
        };
        let w = {
            let shared = shared.clone();
            std::thread::Builder::new().name("deckhand-wire-write".into()).spawn(move || write_loop(shared, writer_conn))?
        };
        Ok(Transport { shared, rx, threads: vec![r, w] })
    }

    /// Queues one frame for the writer. Never blocks on the socket.
    pub fn send(&self, channel: u32, kind: Kind, payload: &[u8]) -> Result<(), SendError> {
        let mut st = self.shared.lock();
        if st.closed {
            return Err(SendError::Closed);
        }
        match st.out.push(channel, kind, payload) {
            Ok(()) => {
                drop(st);
                self.shared.cv.notify_all();
                Ok(())
            }
            Err(SendError::Overflow) => {
                drop(st);
                self.shared.fail(CloseReason::Overflow);
                Err(SendError::Overflow)
            }
            Err(e) => Err(e),
        }
    }

    /// One JSON message on channel 0.
    pub fn send_json(&self, text: &str) -> Result<(), SendError> {
        self.send(JSON_CHANNEL, Kind::Data, text.as_bytes())
    }

    /// The next frame. Ok(None): none yet. Err(reason): closed, and every frame it hands out was
    /// handed out (after an EOF; nothing after a refusal).
    pub fn try_recv(&self) -> Result<Option<OwnedFrame>, CloseReason> {
        let reason = self.reason();
        if !reason.drains() {
            return Err(reason);
        }
        match self.rx.try_recv() {
            Ok(f) => Ok(Some(f)),
            Err(TryRecvError::Empty) if reason == CloseReason::None => Ok(None),
            Err(TryRecvError::Empty) => Err(reason),
            Err(TryRecvError::Disconnected) => Err(self.reason()),
        }
    }

    /// try_recv, waiting up to `wait` for a frame (off the UI thread: tests, the dial's hello).
    pub fn recv_timeout(&self, wait: Duration) -> Result<Option<OwnedFrame>, CloseReason> {
        let reason = self.reason();
        if !reason.drains() {
            return Err(reason);
        }
        match self.rx.recv_timeout(wait) {
            Ok(f) => Ok(Some(f)),
            Err(RecvTimeoutError::Timeout) if self.reason() == CloseReason::None => Ok(None),
            Err(_) => match self.rx.try_recv() {
                Ok(f) if self.reason().drains() => Ok(Some(f)),
                _ => Err(self.reason()),
            },
        }
    }

    /// Bytes queued and not yet written.
    pub fn queued(&self) -> usize {
        self.shared.lock().out.queued()
    }

    /// Why it closed (None while open).
    pub fn reason(&self) -> CloseReason {
        self.shared.lock().reason
    }

    pub fn is_closed(&self) -> bool {
        self.shared.lock().closed
    }

    /// Ends the link: later sends fail, and what was queued is dropped.
    pub fn close(&self) {
        self.shared.fail(CloseReason::Local);
    }
}

impl Drop for Transport {
    fn drop(&mut self) {
        self.shared.fail(CloseReason::Local);
        // the reader may be blocked handing a frame over: the receiver goes first
        let rx = std::mem::replace(&mut self.rx, sync_channel(1).1);
        drop(rx);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

fn read_loop(shared: Arc<Shared>, mut conn: Box<dyn Duplex>, tx: SyncSender<OwnedFrame>, mut check: Option<PeerCheck>, initial: Vec<u8>) {
    let mut s = Stream::new();
    // bytes in: checked, decoded, handed over. False: the reader stops.
    let mut take = |bytes: &[u8], s: &mut Stream| -> bool {
        if shared.lock().closed {
            return false;
        }
        // the bytes are acted on only if the process behind them is still the one checked (§5.3)
        if let Some(c) = check.as_mut()
            && !c()
        {
            shared.fail(CloseReason::PeerChanged);
            return false;
        }
        s.feed(bytes);
        loop {
            match s.next() {
                Ok(f) => {
                    if tx.send(f.to_owned()).is_err() {
                        return false; // the transport went
                    }
                }
                Err(crate::frame::FrameError::NeedMore) => break,
                Err(crate::frame::FrameError::TooLarge) => {
                    shared.fail(CloseReason::TooLarge);
                    return false;
                }
            }
        }
        if let Some(w) = &shared.waker {
            w();
        }
        true
    };
    if !initial.is_empty() && !take(&initial, &mut s) {
        return;
    }
    let mut chunk = vec![0u8; READ_CHUNK];
    loop {
        let n = match conn.read(&mut chunk) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => {
                shared.fail(CloseReason::IoError);
                return;
            }
        };
        if n == 0 {
            shared.fail(if s.pending() > 0 { CloseReason::Truncated } else { CloseReason::PeerClosed });
            return;
        }
        if !take(&chunk[..n], &mut s) {
            return;
        }
    }
}

fn write_loop(shared: Arc<Shared>, mut conn: Box<dyn Duplex>) {
    loop {
        let item = {
            let mut st = shared.lock();
            loop {
                if st.closed {
                    return;
                }
                if let Some(i) = st.out.pop() {
                    break i;
                }
                st = shared.cv.wait(st).unwrap_or_else(|e| e.into_inner());
            }
        };
        let res = conn.write_all(&item.bytes).and_then(|_| conn.flush());
        let mut st = shared.lock();
        if st.closed {
            return;
        }
        match res {
            Ok(()) => st.out.written(item.bytes.len()),
            Err(_) => {
                drop(st);
                shared.fail(CloseReason::IoError);
                return;
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::net::UnixStream;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Instant;

    use super::*;
    use crate::frame::{encode, encode_raw};

    const D: u8 = Kind::Data as u8;
    const S: u8 = Kind::Snapshot as u8;
    const R: u8 = Kind::Resize as u8;

    #[test]
    fn queue_order_snapshots_and_caps() {
        let mut q = OutQueue::new(100);
        q.push(7, Kind::Data, &[0; 10]).unwrap();
        q.push(7, Kind::Resize, &[0; 2]).unwrap();
        q.push(8, Kind::Data, &[0; 3]).unwrap();
        q.push(0, Kind::Data, b"{}").unwrap();
        q.push(7, Kind::Snapshot, &[0; 50]).unwrap(); // drops channel 7's DATA and RESIZE
        assert_eq!(q.order(), vec![(0, D, 2), (7, S, 50), (8, D, 3)]);
        q.push(7, Kind::Snapshot, &[0; 60]).unwrap(); // replaces the queued one
        assert_eq!(q.order(), vec![(0, D, 2), (7, S, 60), (8, D, 3)]);
        assert_eq!(q.queued(), (2 + 60 + 3) + 3 * HEADER_SIZE);
        // past the cap: data refused, channel 0 and snapshots exempt
        assert_eq!(q.push(8, Kind::Data, &[0; 40]), Err(SendError::Full));
        q.push(0, Kind::Data, &[0; 40]).unwrap();
        q.push(9, Kind::Snapshot, &[0; 40]).unwrap();
        assert_eq!(q.push(1, Kind::Data, &vec![0; MAX_PAYLOAD + 1]), Err(SendError::TooLarge));
        // the ceiling: cap + 2 largest frames
        let mut q = OutQueue::new(0);
        q.push(0, Kind::Data, &vec![0; MAX_PAYLOAD]).unwrap();
        q.push(0, Kind::Data, &vec![0; MAX_PAYLOAD]).unwrap();
        assert_eq!(q.push(0, Kind::Data, b"x"), Err(SendError::Overflow));
    }

    fn pair() -> (UnixStream, UnixStream) {
        UnixStream::pair().unwrap()
    }

    fn read_frames(peer: &mut UnixStream, want: usize) -> Vec<OwnedFrame> {
        peer.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut s = Stream::new();
        let mut out = Vec::new();
        let mut buf = [0u8; 65536];
        while out.len() < want {
            let n = peer.read(&mut buf).unwrap();
            assert!(n > 0, "the transport closed early");
            s.feed(&buf[..n]);
            while let Ok(f) = s.next() {
                out.push(f.to_owned());
            }
        }
        out
    }

    fn recv_all(t: &Transport, n: usize) -> Vec<OwnedFrame> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut got = Vec::new();
        while got.len() < n && Instant::now() < deadline {
            if let Ok(Some(f)) = t.recv_timeout(Duration::from_millis(50)) {
                got.push(f);
            }
        }
        got
    }

    #[test]
    fn frames_both_ways_and_json_first() {
        let (a, mut b) = pair();
        let woke = Arc::new(AtomicUsize::new(0));
        let w = woke.clone();
        let t = Transport::open(Box::new(a), Options { waker: Some(Arc::new(move || _ = w.fetch_add(1, Ordering::SeqCst))), ..Default::default() }).unwrap();
        t.send_json(r#"{"type":"state.subscribe"}"#).unwrap();
        t.send(3, Kind::Data, b"ls\r").unwrap();
        let got = read_frames(&mut b, 2);
        assert_eq!(got[0].channel, 0);
        assert_eq!(got[1].payload, b"ls\r");
        // the core's side: frames in, an unknown kind among them (handed out; its owner ignores it)
        let mut bytes = Vec::new();
        encode(&mut bytes, 0, Kind::Data, br#"{"type":"toast"}"#);
        encode_raw(&mut bytes, 5, 200, b"abc");
        encode(&mut bytes, 5, Kind::Close, b"");
        b.write_all(&bytes).unwrap();
        let got = recv_all(&t, 3);
        assert_eq!(got.iter().map(|f| f.kind).collect::<Vec<_>>(), vec![D, 200, Kind::Close as u8]);
        assert!(woke.load(Ordering::SeqCst) > 0);
        // EOF: every frame before it, then PeerClosed
        encode(&mut bytes, 0, Kind::Data, b"{}");
        b.write_all(&bytes[bytes.len() - HEADER_SIZE - 2..]).unwrap();
        drop(b);
        assert_eq!(recv_all(&t, 1).len(), 1);
        let deadline = Instant::now() + Duration::from_secs(5);
        while t.reason() == CloseReason::None && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(t.try_recv().unwrap_err(), CloseReason::PeerClosed);
        assert_eq!(t.send_json("{}"), Err(SendError::Closed));
    }

    #[test]
    fn initial_bytes_and_truncation() {
        let (a, b) = pair();
        let mut initial = Vec::new();
        encode(&mut initial, 0, Kind::Data, b"{\"type\":\"view.full\"}");
        encode(&mut initial, 4, Kind::Data, b"half");
        initial.truncate(initial.len() - 2); // the second frame never ends
        let t = Transport::open(Box::new(a), Options { initial, ..Default::default() }).unwrap();
        assert_eq!(recv_all(&t, 1)[0].channel, 0);
        drop(b);
        let deadline = Instant::now() + Duration::from_secs(5);
        while t.reason() == CloseReason::None && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(t.reason(), CloseReason::Truncated);
    }

    #[test]
    fn refusals_close_and_hand_out_nothing_more() {
        // a header over MAX_PAYLOAD
        let (a, mut b) = pair();
        let t = Transport::open(Box::new(a), Options::default()).unwrap();
        let mut bytes = vec![0u8; HEADER_SIZE];
        bytes[4] = D;
        bytes[5..9].copy_from_slice(&((MAX_PAYLOAD + 1) as u32).to_le_bytes());
        b.write_all(&bytes).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while t.reason() == CloseReason::None && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(t.try_recv().unwrap_err(), CloseReason::TooLarge);
        // the peer check refuses the second read: its bytes are never decoded
        let (a, mut b) = pair();
        let ok = Arc::new(AtomicBool::new(true));
        let o = ok.clone();
        let t = Transport::open(Box::new(a), Options { peer_check: Some(Box::new(move || o.load(Ordering::SeqCst))), ..Default::default() }).unwrap();
        let mut f = Vec::new();
        encode(&mut f, 0, Kind::Data, b"{}");
        b.write_all(&f).unwrap();
        assert_eq!(recv_all(&t, 1).len(), 1);
        ok.store(false, Ordering::SeqCst);
        b.write_all(&f).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while t.reason() == CloseReason::None && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(t.reason(), CloseReason::PeerChanged);
        assert_eq!(t.try_recv().unwrap_err(), CloseReason::PeerChanged);
    }

    // A core that never reads: data is capped (Full), then the exempt sends hit the ceiling and
    // the transport closes; the UI thread's sends never block meanwhile.
    #[test]
    fn a_stalled_peer_is_capped_then_cut_off() {
        let (a, _b) = pair();
        let t = Transport::open(Box::new(a), Options { cap: 64 * 1024, ..Default::default() }).unwrap();
        let start = Instant::now();
        let mut full = false;
        for _ in 0..10_000 {
            match t.send(3, Kind::Data, &[0; 1024]) {
                Ok(()) => {}
                Err(SendError::Full) => {
                    full = true;
                    break;
                }
                Err(e) => panic!("{e:?}"),
            }
        }
        assert!(full);
        let big = vec![0u8; MAX_PAYLOAD];
        let mut over = false;
        for _ in 0..4 {
            if t.send(0, Kind::Data, &big) == Err(SendError::Overflow) {
                over = true;
                break;
            }
        }
        assert!(over);
        assert_eq!(t.reason(), CloseReason::Overflow);
        assert!(start.elapsed() < Duration::from_secs(5), "sends never block on the socket");
    }

    #[test]
    fn close_is_local() {
        let (a, mut b) = pair();
        let t = Transport::open(Box::new(a), Options::default()).unwrap();
        t.close();
        assert_eq!(t.reason(), CloseReason::Local);
        assert_eq!(t.send_json("{}"), Err(SendError::Closed));
        let mut buf = [0u8; 8];
        b.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        assert_eq!(b.read(&mut buf).unwrap(), 0, "the peer sees the end");
    }

    #[test]
    fn named_pipes_are_not_built_yet() {
        assert_eq!(Endpoint::NamedPipe(r"\\.\pipe\deckhand".into()).connect().err().unwrap().kind(), io::ErrorKind::Unsupported);
    }

    #[test]
    fn resize_and_data_for_other_channels_survive_a_snapshot() {
        let mut q = OutQueue::new(OUT_CAP);
        q.push(4, Kind::Resize, &[1]).unwrap();
        q.push(5, Kind::Data, &[2]).unwrap();
        q.push(4, Kind::Credit, &[3]).unwrap();
        q.push(4, Kind::Snapshot, &[4]).unwrap();
        assert_eq!(q.order(), vec![(4, S, 1), (5, D, 1), (4, Kind::Credit as u8, 1)]);
        let _ = R;
    }
}
