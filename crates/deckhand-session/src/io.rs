//! One link's thread: it waits for a core, checks who that is, and carries frames both ways. It decides nothing else: whatever
//! comes goes to the session, which says when the time is up.

use std::{
    collections::VecDeque,
    fmt,
    io::{ErrorKind, Read},
    os::{
        fd::{AsFd, AsRawFd, OwnedFd},
        unix::fs::MetadataExt,
    },
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};

use deckhand_os::{
    places, poll,
    poll::Want,
    sock,
    wake::{self, Waker, Wakes},
};
use deckhand_protocol::{
    frame::{Channel, Frame, Grid, SnapshotFormat},
    hello::{Client, ClientRun, Hello, WindowHello, write_hello},
    limits::FRAME_BYTES_MAX,
    message::{FromCore, read_core},
    text::{Line, Secret},
    version::PROTOCOL,
};
use deckhand_trust::{Decision, Peer, kernel::peer_read, peer_still};

/// A core that is starting is there by then.
const STARTS_WITHIN: Duration = Duration::from_secs(60);
/// Between two looks whether it is.
const LOOK_AGAIN: Duration = Duration::from_millis(100);
/// Whoever didn't get to look for so long was stopped, or the machine slept: that time doesn't count.
const WAS_STOPPED: Duration = Duration::from_secs(5);
/// So much is read at once.
const PIECE: usize = 64 << 10;
/// While so much waits for the session, nothing more is read.
const IN_MAX: usize = 1 << 20;
/// With more than this to send, the core has read nothing for so long that the link is of no use.
const OUT_MAX: usize = 64 << 20;

/// Where the core is, and who may be it.
pub struct Door {
    /// The folder with the core's socket and the window's token: `places::run_v2`.
    pub run: PathBuf,
    /// Of this program. A development build has none.
    pub version: Option<Line>,
    /// Who is at the other end, asked before a byte is sent: `deckhand_trust::core_peer_check`. An error: nobody whom the window
    /// may talk to.
    pub check: fn(i32) -> Result<Peer, String>,
    pub waits: Waits,
}
/// How long the window waits, once there is a core. `default`: as it should. Tests have less time.
#[derive(Debug, Clone, Copy)]
pub struct Waits {
    /// For the welcome.
    pub welcome: Duration,
    /// For everything whole, and what became of each open request.
    pub live: Duration,
    /// After so long without a word, or with a request that nothing was said to, the core is asked whether it is there.
    pub quiet: Duration,
    /// For its answer to that: nothing else counts. (The user doesn't wait for this: a core that ends is noticed at once.)
    pub pong: Duration,
    /// Before the first new link after a loss. Each next one waits twice as long, up to 16 times this.
    pub again: Duration,
    /// So many new links in a minute.
    pub tries: u32,
}
impl Default for Waits {
    fn default() -> Self {
        let seconds = Duration::from_secs;
        Self { welcome: seconds(5), live: seconds(15), quiet: seconds(20), pong: seconds(30), again: Duration::from_millis(250), tries: 6 }
    }
}

pub enum Came {
    /// There is a core, and the hello was sent.
    Connected,
    Message(Box<FromCore>),
    Frame(Channel, Piece),
    /// Nothing follows. `never`: no core was there for as long as one can take to start.
    Ended {
        why: String,
        never: bool,
    },
}
/// What the core says on a stream, with bytes of its own.
pub enum Piece {
    Data { offset: u64, bytes: Vec<u8> },
    Snapshot { offset: u64, grid: Grid, format: SnapshotFormat, bytes: Vec<u8> },
    Resize { offset: u64, grid: Grid },
    Scroll { offset: u64 },
    Credit(u32),
    Close,
}

pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// The session's end. Dropped, the link is over, and nobody waits for its thread.
pub struct Link {
    shared: Arc<Shared>,
    waker: Waker,
}
struct Shared {
    state: Mutex<State>,
    wake: Wake,
}
#[derive(Default)]
struct State {
    /// Each with the memory that it takes.
    came: VecDeque<(Came, usize)>,
    came_bytes: usize,
    /// Nothing is read, since too much waits.
    is_held: bool,
    out: VecDeque<Vec<u8>>,
    out_bytes: usize,
    /// Nothing can be sent any more. What the core said before that is still read.
    is_mute: bool,
    /// When to wake the session although nothing came, and whether that was done.
    due: Option<Instant>,
    is_told: bool,
    is_closed: bool,
}
impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("nobody fails with it")
    }
    /// For the thread. Whoever sees an empty list waits for a call.
    fn push(&self, all: Vec<(Came, usize)>) {
        let mut state = self.state();
        let wakes = state.came.is_empty() && !all.is_empty() && !state.is_closed;
        state.came_bytes += all.iter().map(|it| it.1).sum::<usize>();
        state.came.extend(all);
        drop(state);
        if wakes {
            (self.wake)();
        }
    }
}

impl Link {
    /// Dials after a while.
    pub fn dial(door: Arc<Door>, run: ClientRun, after: Duration, wake: Wake) -> std::io::Result<Self> {
        let (waker, wakes) = wake::pair()?;
        let shared = Arc::new(Shared { state: Mutex::default(), wake });
        let line = Lives { door, run, shared: shared.clone(), wakes };
        thread::Builder::new().name("deckhand-link".into()).spawn(move || {
            let ended = line.lives(after);
            line.shared.state().is_mute = true; // (nobody would take it any more)
            if let Err(Stops { why, never }) = ended {
                line.shared.push(vec![(Came::Ended { why, never }, 0)]);
            }
        })?;
        Ok(Self { shared, waker })
    }
    pub fn take(&self) -> Option<Came> {
        let mut state = self.shared.state();
        let (came, bytes) = state.came.pop_front()?;
        state.came_bytes -= bytes;
        let goes_on = state.is_held && state.came_bytes < IN_MAX / 2;
        drop(state);
        if goes_on {
            self.waker.wake();
        }
        Some(came)
    }
    pub fn send(&self, frame: &Frame<'_>) {
        let mut bytes = vec![];
        frame.write(&mut bytes);
        let mut state = self.shared.state();
        if !state.is_mute {
            state.out_bytes += bytes.len();
            state.out.push_back(bytes);
            drop(state);
            self.waker.wake();
        }
    }
    /// Wakes the session at that moment, once.
    pub fn wakes_at(&self, due: Instant) {
        let mut state = self.shared.state();
        (state.due, state.is_told) = (Some(due), false);
        drop(state);
        self.waker.wake();
    }
    /// It is that late, and all that came by then was taken.
    pub fn is_due(&self) -> bool {
        let state = self.shared.state();
        state.is_told && state.came.is_empty()
    }
}
impl Drop for Link {
    fn drop(&mut self) {
        self.shared.state().is_closed = true;
        self.waker.wake();
    }
}

struct Lives {
    door: Arc<Door>,
    run: ClientRun,
    shared: Arc<Shared>,
    wakes: Wakes,
}
/// Why a link ends.
struct Stops {
    why: String,
    never: bool,
}
impl<T: fmt::Display> From<T> for Stops {
    fn from(why: T) -> Self {
        Self { why: why.to_string(), never: false }
    }
}

impl Lives {
    /// `Ok`: the session has let go of it.
    fn lives(&self, after: Duration) -> Result<(), Stops> {
        if self.naps(after) {
            return Ok(());
        }
        let Some((socket, token)) = self.finds()? else { return Ok(()) };
        let peer = (self.door.check)(socket.as_raw_fd())?;
        let hello = Hello { protocol: PROTOCOL, client: Client::Window(WindowHello { token }), version: self.door.version.clone(), run: Some(self.run) };
        let mut out = vec![];
        Frame::Message(&write_hello(&hello)).write(&mut out);
        self.shared.push(vec![(Came::Connected, 0)]);
        self.carries(&socket, peer, out)
    }
    /// Whether the session has let go of it meanwhile.
    fn naps(&self, time: Duration) -> bool {
        let until = Instant::now() + time;
        loop {
            self.wakes.clear();
            let left = until.saturating_duration_since(Instant::now());
            if self.shared.state().is_closed || left.is_zero() {
                return self.shared.state().is_closed;
            }
            let _ = poll::wait(&[Want { name: (), fd: self.wakes.as_fd(), read: true, write: false }], Some(left));
        }
    }
    /// A core counts once its token is there: it writes that before it listens, and takes it away when it ends.
    fn finds(&self) -> Result<Option<(OwnedFd, Secret)>, Stops> {
        let (mut began, mut last) = (Instant::now(), Instant::now());
        loop {
            let why = match sock::connect(&self.door.run.join(places::CORE_SOCKET)) {
                Ok(socket) => match token(&self.door.run) {
                    Ok(token) => return Ok(Some((socket, token))),
                    Err(why) => why,
                },
                Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused | ErrorKind::WouldBlock | ErrorKind::Interrupted) => e.to_string(),
                Err(e) => return Err(format!("Deckhand's core can't be reached: {e}").into()),
            };
            if last.elapsed() >= WAS_STOPPED {
                began = Instant::now();
            }
            last = Instant::now();
            if began.elapsed() >= STARTS_WITHIN {
                return Err(Stops { why: format!("Deckhand's core isn't running ({why})"), never: true });
            }
            if self.naps(LOOK_AGAIN) {
                return Ok(None);
            }
        }
    }

    /// Reads and writes until the end. **A write that fails ends nothing:** what the core said last, and why it hung up, may
    /// still be unread.
    fn carries(&self, socket: &OwnedFd, peer: Peer, mut out: Vec<u8>) -> Result<(), Stops> {
        let (mut sent, mut came, mut piece) = (0, vec![], vec![0; PIECE]);
        loop {
            self.wakes.clear();
            let (reads, left) = {
                let mut state = self.shared.state();
                if state.is_closed {
                    return Ok(());
                }
                if state.out_bytes > OUT_MAX {
                    return Err("Deckhand's core doesn't read what it is sent".into());
                }
                if sent == out.len() {
                    (out, sent) = (state.out.pop_front().unwrap_or_default(), 0);
                    state.out_bytes -= out.len();
                }
                state.is_held = state.came_bytes >= IN_MAX;
                (!state.is_held, state.due.filter(|_| !state.is_held && !state.is_told).map(|due| due.saturating_duration_since(Instant::now())))
            };
            let wants = [Want { name: false, fd: self.wakes.as_fd(), read: true, write: false }, Want { name: true, fd: socket.as_fd(), read: reads, write: sent < out.len() }];
            let ready = poll::wait(&wants, left).map_err(|e| format!("this program can't wait for Deckhand's core: {e}"))?;
            let is_ready = |to: fn(&poll::Ready<bool>) -> bool| ready.iter().any(|it| it.name && to(it));
            if is_ready(|it| it.write) {
                match sock::send(socket, &out[sent..], &[]) {
                    Ok(bytes) => sent += bytes,
                    Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
                    Err(_) => {
                        let mut state = self.shared.state();
                        (state.is_mute, state.out_bytes) = (true, 0);
                        state.out.clear();
                        sent = out.len();
                    }
                }
            }
            if is_ready(|it| it.read) {
                match sock::receive(socket, &mut piece) {
                    Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
                    // (Linux says "reset" if the core had left something of ours unread)
                    Err(e) if e.kind() != ErrorKind::ConnectionReset => return Err(format!("the link to Deckhand's core failed: {e}").into()),
                    Ok(it) if it.bytes > 0 => {
                        if !still_speaks(socket, peer) {
                            return Err("another program has taken the place of Deckhand's core".into());
                        }
                        came.extend_from_slice(&piece[..it.bytes]);
                        self.shared.push(frames(&mut came)?);
                    }
                    _ => return Err("Deckhand's core closed the connection".into()),
                }
            } else if left.is_some_and(|left| left.is_zero()) {
                // (only now is it sure that nothing had come by then)
                self.shared.state().is_told = true;
                (self.shared.wake)();
            }
        }
    }
}

/// Whether what was just read is still of whom the check passed. If nobody can say that any more, they have hung up, and said it
/// before. Only while the link is there it is somebody else's.
fn still_speaks(socket: &OwnedFd, peer: Peer) -> bool {
    match peer_still(peer, peer_read(socket.as_raw_fd())) {
        Decision::Allow => true,
        Decision::NoPeer => rustix::net::getpeername(socket).is_err(),
        _ => false,
    }
}

/// Takes the whole frames out of what came.
fn frames(came: &mut Vec<u8>) -> Result<Vec<(Came, usize)>, String> {
    let (mut all, mut at) = (vec![], 0);
    while let Some((frame, length)) = Frame::split(&came[at..], FRAME_BYTES_MAX).map_err(|_| "Deckhand's core sent something that isn't a message")? {
        at += length;
        let (channel, piece) = match frame {
            Frame::Message(message) => {
                // (what is wrong with it isn't said: there can be a secret in it)
                let message = read_core(message).map_err(|_| "Deckhand's core sent a message that can't be read")?;
                all.push((Came::Message(Box::new(message)), length + size_of::<FromCore>()));
                continue;
            }
            Frame::Data { channel, offset, bytes } => (channel, Piece::Data { offset, bytes: bytes.into() }),
            Frame::Snapshot { channel, offset, grid, format, bytes } => (channel, Piece::Snapshot { offset, grid, format, bytes: bytes.into() }),
            Frame::Resize { channel, offset, grid } => (channel, Piece::Resize { offset, grid }),
            Frame::Scroll { channel, offset } => (channel, Piece::Scroll { offset }),
            Frame::Credit { channel, bytes } => (channel, Piece::Credit(bytes)),
            Frame::Close { channel } => (channel, Piece::Close),
            // (only a client says the first two)
            Frame::Report { .. } | Frame::Focus { .. } | Frame::Unknown { .. } => continue,
        };
        all.push((Came::Frame(channel, piece), length + size_of::<Came>()));
    }
    came.drain(..at);
    came.shrink_to(2 * PIECE);
    Ok(all)
}

/// The token that the core has written for this window: 64 digits in a file of this user's that nobody else can read.
fn token(run: &Path) -> Result<Secret, String> {
    let path = run.join(places::WINDOW_TOKEN);
    let bad = || format!("{} isn't a token of Deckhand's", path.display());
    let file = places::open_own(&path)?;
    if file.metadata().map_err(|e| e.to_string())?.mode() & 0o066 != 0 {
        return Err(bad());
    }
    let mut token = String::new();
    file.take(65).read_to_string(&mut token).map_err(|_| bad())?;
    if places::is_hex(&token, 64) { Ok(Secret::new(token)) } else { Err(bad()) }
}

#[cfg(test)]
mod tests {
    use std::{io::Write, os::unix::net::UnixStream, sync::mpsc};

    use deckhand_protocol::{id::ClientId, message::CoreMessage, number::Count};

    use super::*;

    const RUN: ClientRun = ClientRun { id: ClientId(1), received: Count::MAX };
    fn door(run: &str) -> Arc<Door> {
        Arc::new(Door { run: run.into(), version: None, check: |_| Err("nobody".into()), waits: Waits::default() })
    }

    /// #718: the core says that another window is there, and hangs up. This one was sending just then: if it didn't hear it, it
    /// would dial again, and take the other's place.
    #[test]
    fn the_last_word_is_heard_though_a_write_failed_before() {
        let (ours, mut core) = UnixStream::pair().unwrap();
        ours.set_nonblocking(true).unwrap();
        let (socket, (_waker, wakes)) = (OwnedFd::from(ours), wake::pair().unwrap());
        let peer = peer_read(socket.as_raw_fd());
        let mut said = vec![];
        Frame::Message(br#"{"type":"refused","protocol":{"speaks":2,"accepts":2},"refusal":{"code":"already_exists","message":"x"}}"#).write(&mut said);
        core.write_all(&said).unwrap();
        drop(core);
        let line = Lives { door: door(""), run: RUN, shared: Arc::new(Shared { state: Mutex::default(), wake: Arc::new(|| {}) }), wakes };
        assert!(line.carries(&socket, peer, b"x".to_vec()).is_err());
        let state = line.shared.state();
        assert!(state.is_mute, "the write came first, and failed");
        assert!(matches!(state.came.front(), Some((Came::Message(it), _)) if matches!(**it, FromCore::Message(CoreMessage::Refused(_)))));
    }

    #[test]
    fn nothing_is_put_where_nobody_takes_it_any_more() {
        let (woken, wakes) = mpsc::channel();
        // (no socket can be below that, so its thread ends at once)
        let link = Link::dial(door("/dev/null"), RUN, Duration::ZERO, Arc::new(move || woken.send(()).unwrap())).unwrap();
        wakes.recv().unwrap();
        link.send(&Frame::Message(b"{}"));
        assert!(link.shared.state().out.is_empty());
    }
}
