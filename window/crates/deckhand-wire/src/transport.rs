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
//! bytes are dropped. The reader holds at most READ_BACKLOG decoded frames and BACKLOG_MAX_BYTES of
//! them (transport_sock.odin's BACKLOG_MAX_FRAMES and BACKLOG_MAX_BYTES): a core that sends faster
//! than the window takes frames waits in the kernel, not in our memory. Before the reader waits for
//! room it calls the waker, so an owner that drains only when woken always gets to drain.
//!
//! Stopping: both threads wait for the stream and for [`Stop`] together, never inside a read or a
//! write. macOS can lose the wakeup shutdown(2) owes a thread already blocked in read(2), and Drop
//! joins the threads, so a lost one hung the owner for as long as the peer stayed open.
//!
//! The connection: [`Duplex`] (a Unix stream socket; Windows' named pipe is behind the same trait,
//! W5's to fill: [`Endpoint`]).

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::frame::{HEADER_SIZE, JSON_CHANNEL, Kind, MAX_PAYLOAD, OwnedFrame, Stream, header_bytes};

/// socket.odin's socket_out_cap.
pub const OUT_CAP: usize = 4 << 20;
const READ_CHUNK: usize = 64 * 1024;
/// Decoded frames the reader keeps for the owner (transport_sock.odin's BACKLOG_MAX_FRAMES).
pub const READ_BACKLOG: usize = 4096;
/// Bytes of decoded frames (headers counted) the reader keeps: the transport's ceiling.
pub const BACKLOG_MAX_BYTES: usize = OUT_CAP + 2 * (HEADER_SIZE + MAX_PAYLOAD);
/// The kernel buffers asked for each way (transport_sock.odin's SOCK_BUFFER). Best effort.
pub const SOCK_BUFFER: usize = 2 * 1024 * 1024;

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

/// Tells both threads the transport closed: a pipe that turns readable once, for good.
pub struct Stop {
    rx: io::PipeReader,
    tx: io::PipeWriter,
    told: AtomicBool,
}

impl Stop {
    fn new() -> io::Result<Stop> {
        let (rx, tx) = io::pipe()?;
        Ok(Stop { rx, tx, told: AtomicBool::new(false) })
    }

    /// A byte that is never read, not a closed end: a child that inherited the write end would
    /// keep a closed one from being seen.
    fn tell(&self) {
        if !self.told.swap(true, Ordering::SeqCst) {
            let _ = (&self.tx).write_all(&[1]);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ready {
    Read,
    Write,
}

/// A connected byte stream both threads can use. After `nonblocking`, a read or write that would
/// wait fails with WouldBlock instead.
pub trait Duplex: Read + Write + Send + Sync + 'static {
    fn try_clone_duplex(&self) -> io::Result<Box<dyn Duplex>>;
    /// Ends both directions: the peer sees the end.
    fn shutdown_both(&self);
    /// Applies to every clone.
    fn nonblocking(&self) -> io::Result<()>;
    /// Waits until a read (or write) has something to do, an end or an error included. False:
    /// `stop` was told, which ends the wait whatever the peer does.
    fn wait(&self, ready: Ready, stop: &Stop) -> io::Result<bool>;
    /// Asks the kernel for SOCK_BUFFER each way (best effort; the kernel caps it).
    fn tune_buffers(&self) {}
}

#[cfg(unix)]
impl Duplex for std::os::unix::net::UnixStream {
    fn try_clone_duplex(&self) -> io::Result<Box<dyn Duplex>> {
        Ok(Box::new(self.try_clone()?))
    }
    fn shutdown_both(&self) {
        let _ = self.shutdown(std::net::Shutdown::Both);
    }
    fn nonblocking(&self) -> io::Result<()> {
        self.set_nonblocking(true)
    }
    fn wait(&self, ready: Ready, stop: &Stop) -> io::Result<bool> {
        use std::os::fd::AsRawFd;
        let events = match ready {
            Ready::Read => libc::POLLIN,
            Ready::Write => libc::POLLOUT,
        };
        loop {
            let mut fds = [libc::pollfd { fd: self.as_raw_fd(), events, revents: 0 }, libc::pollfd { fd: stop.rx.as_raw_fd(), events: libc::POLLIN, revents: 0 }];
            // SAFETY: two pollfds, both fds open while they are borrowed.
            if unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(e);
            }
            if fds[1].revents != 0 {
                return Ok(false);
            }
            if fds[0].revents != 0 {
                return Ok(true);
            }
        }
    }
    fn tune_buffers(&self) {
        use std::os::fd::AsRawFd;
        // macOS gives a Unix stream socket 8 KiB each way: a terminal's stream would move 8 KiB per
        // wakeup of the reader.
        for opt in [libc::SO_SNDBUF, libc::SO_RCVBUF] {
            let size = SOCK_BUFFER as libc::c_int;
            // SAFETY: a valid fd, and a c_int of the size given.
            unsafe { libc::setsockopt(self.as_raw_fd(), libc::SOL_SOCKET, opt, (&size as *const libc::c_int).cast(), size_of::<libc::c_int>() as libc::socklen_t) };
        }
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
    /// decoded frames the owner has not taken, and their bytes (headers counted)
    inq: VecDeque<OwnedFrame>,
    inq_bytes: usize,
}

impl State {
    fn inq_room(&self, n: usize, max_bytes: usize) -> bool {
        // one frame always fits an empty backlog (a frame of MAX_PAYLOAD under a smaller budget)
        self.inq.is_empty() || (self.inq.len() < READ_BACKLOG && self.inq_bytes + n <= max_bytes)
    }

    fn inq_pop(&mut self) -> Option<OwnedFrame> {
        let f = self.inq.pop_front()?;
        self.inq_bytes -= HEADER_SIZE + f.payload.len();
        Some(f)
    }

    fn check(&self) {
        debug_assert!(self.inq.len() <= READ_BACKLOG);
        debug_assert_eq!(self.inq_bytes, self.inq.iter().map(|f| HEADER_SIZE + f.payload.len()).sum::<usize>());
    }
}

struct Shared {
    st: Mutex<State>,
    /// the writer waits on it for frames to send
    cv: Condvar,
    /// the owner waits on it for frames, the reader for room in the backlog
    in_cv: Condvar,
    conn: Box<dyn Duplex>,
    stop: Stop,
    waker: Option<Waker>,
    backlog_bytes: usize,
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
        self.stop.tell();
        self.conn.shutdown_both();
        self.cv.notify_all();
        self.in_cv.notify_all();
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
        if !st.reason.drains() {
            st.inq.clear(); // nothing after a refusal is handed out
            st.inq_bytes = 0;
        }
    }

    fn wake(&self) {
        if let Some(w) = &self.waker {
            w();
        }
    }

    /// The reader hands one frame over, waiting for room (the owner woken first). False: closed.
    fn push_frame(&self, f: OwnedFrame) -> bool {
        let n = HEADER_SIZE + f.payload.len();
        let mut st = self.lock();
        loop {
            if st.closed {
                return false;
            }
            if st.inq_room(n, self.backlog_bytes) {
                break;
            }
            // full: the owner drains when woken, so it is woken before the reader waits
            drop(st);
            self.wake();
            st = self.lock();
            while !st.closed && !st.inq_room(n, self.backlog_bytes) {
                st = self.in_cv.wait(st).unwrap_or_else(|e| e.into_inner());
            }
        }
        st.inq.push_back(f);
        st.inq_bytes += n;
        st.check();
        drop(st);
        self.in_cv.notify_all();
        true
    }
}

pub struct Options {
    pub cap: usize,
    pub peer_check: Option<PeerCheck>,
    pub waker: Option<Waker>,
    /// bytes already read past the hello line (checked with peer_check first, like any read)
    pub initial: Vec<u8>,
    /// the backlog's byte budget (BACKLOG_MAX_BYTES; tests: smaller)
    pub backlog_bytes: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options { cap: OUT_CAP, peer_check: None, waker: None, initial: Vec::new(), backlog_bytes: BACKLOG_MAX_BYTES }
    }
}

pub struct Transport {
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
}

impl Transport {
    /// Takes over a connected stream: starts its reader and writer threads.
    pub fn open(conn: Box<dyn Duplex>, opts: Options) -> io::Result<Transport> {
        Self::open_on(conn, opts, |name, body| std::thread::Builder::new().name(name.into()).spawn(body))
    }

    /// ...each started by `spawn` (tests: one that fails).
    fn open_on(conn: Box<dyn Duplex>, mut opts: Options, spawn: impl Fn(&str, Box<dyn FnOnce() + Send>) -> io::Result<JoinHandle<()>>) -> io::Result<Transport> {
        conn.tune_buffers();
        conn.nonblocking()?;
        let reader_conn = conn.try_clone_duplex()?;
        let writer_conn = conn.try_clone_duplex()?;
        let st = State { out: OutQueue::new(opts.cap), closed: false, reason: CloseReason::None, inq: VecDeque::new(), inq_bytes: 0 };
        let shared = Arc::new(Shared { st: Mutex::new(st), cv: Condvar::new(), in_cv: Condvar::new(), conn, stop: Stop::new()?, waker: opts.waker.take(), backlog_bytes: opts.backlog_bytes });
        // dropped on an error, it ends and joins the thread that did start
        let mut this = Transport { shared: shared.clone(), threads: Vec::new() };
        let (reading, initial, check) = (shared.clone(), std::mem::take(&mut opts.initial), opts.peer_check.take());
        this.threads.push(spawn("deckhand-wire-read", Box::new(move || read_loop(reading, reader_conn, check, initial)))?);
        this.threads.push(spawn("deckhand-wire-write", Box::new(move || write_loop(shared, writer_conn)))?);
        Ok(this)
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
        self.recv_until(None)
    }

    /// try_recv, waiting up to `wait` for a frame (off the UI thread: tests, the dial's hello).
    pub fn recv_timeout(&self, wait: Duration) -> Result<Option<OwnedFrame>, CloseReason> {
        self.recv_until(Some(Instant::now() + wait))
    }

    fn recv_until(&self, deadline: Option<Instant>) -> Result<Option<OwnedFrame>, CloseReason> {
        let mut st = self.shared.lock();
        loop {
            if !st.reason.drains() {
                return Err(st.reason);
            }
            if let Some(f) = st.inq_pop() {
                drop(st);
                self.shared.in_cv.notify_all(); // room for the reader
                return Ok(Some(f));
            }
            if st.closed {
                return Err(st.reason);
            }
            let left = match deadline.and_then(|d| d.checked_duration_since(Instant::now())) {
                Some(left) if !left.is_zero() => left,
                _ => return Ok(None),
            };
            st = self.shared.in_cv.wait_timeout(st, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// The decoded frames waiting for the owner, and their bytes (headers counted).
    pub fn backlog(&self) -> (usize, usize) {
        let st = self.shared.lock();
        (st.inq.len(), st.inq_bytes)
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
        self.shared.fail(CloseReason::Local); // wakes a reader waiting for room, and the writer
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

fn read_loop(shared: Arc<Shared>, mut conn: Box<dyn Duplex>, mut check: Option<PeerCheck>, initial: Vec<u8>) {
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
                    let f = f.to_owned();
                    if !shared.push_frame(f) {
                        return false; // closed
                    }
                }
                Err(crate::frame::FrameError::NeedMore) => break,
                Err(crate::frame::FrameError::TooLarge) => {
                    shared.fail(CloseReason::TooLarge);
                    return false;
                }
            }
        }
        shared.wake();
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
            // Linux's end of a socket whose peer left something of ours unread: what it said before stands
            Err(e) if e.kind() == io::ErrorKind::ConnectionReset => 0,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => match conn.wait(Ready::Read, &shared.stop) {
                Ok(true) => continue,
                Ok(false) => return,
                Err(_) => {
                    shared.fail(CloseReason::IoError);
                    return;
                }
            },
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

/// All of `bytes`, waiting for room. An error once `stop` is told.
fn write_whole(conn: &mut dyn Duplex, mut bytes: &[u8], stop: &Stop) -> io::Result<()> {
    while !bytes.is_empty() {
        match conn.write(bytes) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => bytes = &bytes[n..],
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                if !conn.wait(Ready::Write, stop)? {
                    return Err(io::ErrorKind::ConnectionAborted.into());
                }
            }
            Err(e) => return Err(e),
        }
    }
    conn.flush()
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
        let res = write_whole(&mut *conn, &item.bytes, &shared.stop);
        let mut st = shared.lock();
        if st.closed {
            return;
        }
        match res {
            Ok(()) => st.out.written(item.bytes.len()),
            // the other side is gone: what it said last (that another window took the view, or that it
            // quits) may still be unread, so the reader reads to the end, and ends the link there
            Err(e) if matches!(e.kind(), io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset) => {
                st.out.clear();
                return;
            }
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
    use std::sync::atomic::AtomicUsize;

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
        peer.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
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
        let deadline = Instant::now() + Duration::from_secs(60);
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
        let deadline = Instant::now() + Duration::from_secs(60);
        while woke.load(Ordering::SeqCst) == 0 {
            assert!(Instant::now() < deadline, "woken after the frames are there");
            std::thread::yield_now();
        }
        // EOF: every frame before it, then PeerClosed
        encode(&mut bytes, 0, Kind::Data, b"{}");
        b.write_all(&bytes[bytes.len() - HEADER_SIZE - 2..]).unwrap();
        drop(b);
        assert_eq!(recv_all(&t, 1).len(), 1);
        let deadline = Instant::now() + Duration::from_secs(60);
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
        let deadline = Instant::now() + Duration::from_secs(60);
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
        let deadline = Instant::now() + Duration::from_secs(60);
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
        let deadline = Instant::now() + Duration::from_secs(60);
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
        assert!(start.elapsed() < Duration::from_secs(60), "sends never block on the socket");
    }

    #[test]
    fn close_is_local() {
        let (a, mut b) = pair();
        let t = Transport::open(Box::new(a), Options::default()).unwrap();
        t.close();
        assert_eq!(t.reason(), CloseReason::Local);
        assert_eq!(t.send_json("{}"), Err(SendError::Closed));
        let mut buf = [0u8; 8];
        b.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        assert_eq!(b.read(&mut buf).unwrap(), 0, "the peer sees the end");
    }

    // An owner that drains only when woken (GPUI's): more than READ_BACKLOG frames in one batch
    // must not leave the reader waiting for room before it ever woke the owner.
    #[test]
    fn more_frames_than_the_backlog_in_one_batch_wake_the_owner() {
        let n = READ_BACKLOG * 2 + 7;
        let mut initial = Vec::new();
        for i in 0..n {
            encode(&mut initial, 1, Kind::Data, &(i as u32).to_le_bytes());
        }
        let (a, _b) = pair();
        let (wake_tx, wake_rx) = std::sync::mpsc::channel::<()>();
        let waker: Waker = Arc::new(move || _ = wake_tx.send(()));
        let t = Arc::new(Transport::open(Box::new(a), Options { waker: Some(waker), initial, ..Default::default() }).unwrap());
        let got = Arc::new(AtomicUsize::new(0));
        let owner = {
            let (t, got) = (t.clone(), got.clone());
            std::thread::spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(60);
                while got.load(Ordering::SeqCst) < n && Instant::now() < deadline {
                    if wake_rx.recv_timeout(Duration::from_millis(100)).is_err() {
                        continue; // only a wake makes it look (no polling of the transport)
                    }
                    while let Ok(Some(f)) = t.try_recv() {
                        assert_eq!(f.payload, (got.load(Ordering::SeqCst) as u32).to_le_bytes(), "in order");
                        got.fetch_add(1, Ordering::SeqCst);
                    }
                }
            })
        };
        owner.join().unwrap();
        assert_eq!(got.load(Ordering::SeqCst), n);
        assert_eq!(t.backlog(), (0, 0));
    }

    // The backlog's byte budget: past it the reader stops taking frames (they wait in the kernel),
    // and takes the rest once the owner drains.
    #[test]
    fn the_backlog_is_capped_by_bytes_too() {
        let (a, mut b) = pair();
        let budget = 4 * (HEADER_SIZE + 1000);
        let t = Transport::open(Box::new(a), Options { backlog_bytes: budget, ..Default::default() }).unwrap();
        let mut bytes = Vec::new();
        for _ in 0..20 {
            encode(&mut bytes, 2, Kind::Data, &[7; 1000]);
        }
        // from another thread: what the reader leaves waits in the kernel, and a write blocks on it
        let mut w = b.try_clone().unwrap();
        let writer = std::thread::spawn(move || w.write_all(&bytes).unwrap());
        let deadline = Instant::now() + Duration::from_secs(60);
        while t.backlog().0 < 4 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(100)); // the reader had time to take more, if it would
        let (frames, held) = t.backlog();
        assert_eq!((frames, held), (4, budget), "no more than the budget is decoded");
        assert_eq!(recv_all(&t, 20).len(), 20, "the rest comes as the owner drains");
        writer.join().unwrap();
        // one frame larger than the whole budget still goes through an empty backlog
        let mut big = Vec::new();
        encode(&mut big, 2, Kind::Data, &vec![1; budget * 2]);
        let writer = std::thread::spawn(move || b.write_all(&big).unwrap());
        assert_eq!(recv_all(&t, 1)[0].payload.len(), budget * 2);
        writer.join().unwrap();
    }

    #[test]
    fn close_wakes_a_waiting_owner_and_a_reader_waiting_for_room() {
        let (a, mut b) = pair();
        let t = Arc::new(Transport::open(Box::new(a), Options { backlog_bytes: HEADER_SIZE + 10, ..Default::default() }).unwrap());
        let mut bytes = Vec::new();
        for _ in 0..3 {
            encode(&mut bytes, 2, Kind::Data, &[0; 10]);
        }
        b.write_all(&bytes).unwrap(); // the reader holds one and waits for room
        let deadline = Instant::now() + Duration::from_secs(60);
        while t.backlog().0 < 1 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        let waiter = {
            let t = t.clone();
            std::thread::spawn(move || {
                // drain, then wait: close ends the wait long before its five minutes
                while let Ok(Some(_)) = t.try_recv() {}
                let start = Instant::now();
                let r = loop {
                    match t.recv_timeout(Duration::from_secs(300)) {
                        Ok(Some(_)) => continue,
                        other => break other,
                    }
                };
                (r, start.elapsed())
            })
        };
        std::thread::sleep(Duration::from_millis(100));
        t.close();
        let (r, took) = waiter.join().unwrap();
        assert_eq!(r, Err(CloseReason::Local));
        assert!(took < Duration::from_secs(60));
        drop(Arc::try_unwrap(t).ok().expect("one owner left")); // joins both threads
    }

    /// Runs `f` on a thread of its own: false if it takes over a minute.
    fn ends(f: impl FnOnce() + Send + 'static) -> bool {
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            f();
            let _ = done.send(());
        });
        wait.recv_timeout(Duration::from_secs(60)).is_ok()
    }

    /// A socket whose shutdown wakes nobody on this side: the wakeup macOS loses now and then,
    /// lost every time.
    struct LostWake(UnixStream);

    impl Read for LostWake {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0.read(buf)
        }
    }
    impl Write for LostWake {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl Duplex for LostWake {
        fn try_clone_duplex(&self) -> io::Result<Box<dyn Duplex>> {
            Ok(Box::new(LostWake(self.0.try_clone()?)))
        }
        fn shutdown_both(&self) {}
        fn nonblocking(&self) -> io::Result<()> {
            self.0.nonblocking()
        }
        fn wait(&self, ready: Ready, stop: &Stop) -> io::Result<bool> {
            self.0.wait(ready, stop)
        }
    }

    /// A socket that reads nothing until a while after a write of its has failed: what the other side
    /// said last is still unread then.
    struct ReadsLate(UnixStream, Arc<AtomicBool>);

    impl Read for ReadsLate {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            while !self.1.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
            std::thread::sleep(Duration::from_millis(50));
            self.0.read(buf)
        }
    }
    impl Write for ReadsLate {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let wrote = self.0.write(buf);
            if wrote.as_ref().is_err_and(|e| e.kind() != io::ErrorKind::WouldBlock) {
                self.1.store(true, Ordering::SeqCst);
            }
            wrote
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl Duplex for ReadsLate {
        fn try_clone_duplex(&self) -> io::Result<Box<dyn Duplex>> {
            Ok(Box::new(ReadsLate(self.0.try_clone()?, self.1.clone())))
        }
        fn shutdown_both(&self) {
            self.0.shutdown_both();
        }
        fn nonblocking(&self) -> io::Result<()> {
            self.0.nonblocking()
        }
        fn wait(&self, ready: Ready, stop: &Stop) -> io::Result<bool> {
            self.0.wait(ready, stop)
        }
    }

    // The core says that another window took the view, and hangs up. This side was writing: what it
    // said is still heard, or the window would dial again and take the view back.
    #[test]
    fn what_was_said_before_a_failed_write_is_still_heard() {
        let (a, mut peer) = pair();
        let mut said = Vec::new();
        encode(&mut said, 0, Kind::Data, b"taken");
        peer.write_all(&said).unwrap();
        drop(peer);
        let t = Transport::open(Box::new(ReadsLate(a, Arc::default())), Options::default()).unwrap();
        t.send_json("{}").unwrap();
        let first = t.recv_timeout(Duration::from_secs(60)).unwrap().expect("a frame within a minute");
        assert_eq!(first.payload, b"taken");
        assert_eq!(t.recv_timeout(Duration::from_secs(60)).unwrap_err(), CloseReason::PeerClosed);
        assert_eq!(t.send_json("{}"), Err(SendError::Closed));
    }

    // The peer stays open and shutdown wakes nobody: the reader waits for bytes, and the writer
    // for room in a socket the peer never reads.
    #[test]
    fn drop_ends_both_threads_without_the_shutdowns_wakeup() {
        let (a, _peer) = pair();
        let t = Transport::open(Box::new(LostWake(a)), Options::default()).unwrap();
        let big = vec![0; MAX_PAYLOAD];
        let deadline = Instant::now() + Duration::from_secs(60);
        while t.queued() < OUT_CAP / 2 && Instant::now() < deadline {
            t.send_json(std::str::from_utf8(&big).unwrap()).unwrap();
        }
        std::thread::sleep(Duration::from_millis(50)); // both threads are in their waits
        assert!(t.queued() > 0, "the writer is waiting for room");
        assert!(ends(move || drop(t)));
    }

    // The reader runs already when the writer cannot start: it has ended, and the socket with it, by
    // the time the error is there.
    #[test]
    fn a_writer_that_cannot_start_leaves_no_reader() {
        let (a, mut peer) = pair();
        peer.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        let ended = Arc::new(AtomicBool::new(false));
        let opened = Transport::open_on(Box::new(a), Options::default(), |name, body| {
            if name == "deckhand-wire-write" {
                return Err(io::Error::other("no more threads"));
            }
            let ended = ended.clone();
            std::thread::Builder::new().spawn(move || {
                body();
                ended.store(true, Ordering::SeqCst);
            })
        });
        assert_eq!(opened.err().unwrap().to_string(), "no more threads");
        assert!(ended.load(Ordering::SeqCst), "the reader was joined");
        assert_eq!(peer.read(&mut [0; 8]).unwrap(), 0, "the peer sees the end");
    }

    // The real sockets, both ends in one process and many at once: a drop right after the open
    // races the reader into its first wait.
    #[test]
    fn dropping_either_end_first_never_hangs() {
        let lanes: Vec<_> = (0..8)
            .map(|lane| {
                std::thread::spawn(move || {
                    for round in 0..100 {
                        let (a, b) = pair();
                        let a = Transport::open(Box::new(a), Options::default()).unwrap();
                        let b = Transport::open(Box::new(b), Options::default()).unwrap();
                        if round % 2 == 0 {
                            a.send_json("{}").unwrap();
                            assert!(b.recv_timeout(Duration::from_secs(60)).unwrap().is_some());
                        }
                        let (first, second) = if (lane + round) % 3 == 0 { (b, a) } else { (a, b) };
                        assert!(ends(move || drop(first)), "lane {lane} round {round}: the end that goes first");
                        assert!(ends(move || drop(second)), "lane {lane} round {round}: the end that goes second");
                    }
                })
            })
            .collect();
        for lane in lanes {
            lane.join().unwrap();
        }
    }

    #[test]
    fn socket_buffers_are_raised() {
        use std::os::fd::AsRawFd;
        let (a, _b) = pair();
        let fd = a.as_raw_fd();
        let _t = Transport::open(Box::new(a), Options::default()).unwrap();
        for opt in [libc::SO_SNDBUF, libc::SO_RCVBUF] {
            let mut v: libc::c_int = 0;
            let mut len = size_of::<libc::c_int>() as libc::socklen_t;
            // SAFETY: a valid fd (the transport keeps it open), an out c_int and its length.
            assert_eq!(unsafe { libc::getsockopt(fd, libc::SOL_SOCKET, opt, (&mut v as *mut libc::c_int).cast(), &mut len) }, 0);
            // the kernel caps it (Linux: net.core.*mem_max); macOS takes the 2 MiB asked for
            #[cfg(target_os = "macos")]
            assert!(v as usize >= SOCK_BUFFER, "{v}");
            #[cfg(not(target_os = "macos"))]
            assert!(v > 0);
        }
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
