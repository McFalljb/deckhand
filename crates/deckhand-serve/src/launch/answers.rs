//! Who answers on a socket: whether it is Deckhand's, and whether it does anything. A holder is asked something that every
//! holder refuses, so the core that is attached to it doesn't notice.

use std::io::{self, ErrorKind};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use deckhand_holder_wire::frame::{Broken, Frame, measure};
use deckhand_holder_wire::limits::{DATA_MAX, HEADER_BYTES};
use deckhand_holder_wire::message::{ToCore, ToHolder};
use deckhand_os::framed::{Framed, Unreadable};
use deckhand_os::{places, poll, process, sock};
use deckhand_trust::secframework::{NotForked, check_peer};
use deckhand_trust::{AuditToken, CORE_IDS, Decision, own_uid, peer_allowed, peer_read_token};
use rustix::process::Pid;

/// A socket that nobody listens on is tried so often before its holder counts as dead: on macOS one that has too much to do
/// looks the same.
const TRIES: u32 = 5;
const BETWEEN: Duration = Duration::from_millis(30);
/// How long a holder may take for its answer. It answers at once, but for the time that it is being replaced by a newer one.
const HOLDER_WAIT: Duration = Duration::from_secs(6);

/// A program of Deckhand's at the other end of a socket.
#[derive(Debug)]
pub(super) struct Found {
    pub pid: Pid,
    /// Tells it from a later process with its number.
    pub born: u64,
    pub token: AuditToken,
    socket: OwnedFd,
}

enum Knock {
    Nobody,
    /// It is somebody else's program, and what is wrong with it.
    Stranger(String),
    Found(Found),
}

fn knock(proof: &NotForked, path: &Path) -> Result<Knock, String> {
    let socket = match sock::connect(path) {
        Ok(socket) => socket,
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => return Ok(Knock::Nobody),
        Err(e) if e.kind() == ErrorKind::WouldBlock => return Err(format!("whoever listens on {} lets nobody in any more: it hangs", path.display())),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let (peer, token) = peer_read_token(socket.as_raw_fd());
    let decision = match peer_allowed(own_uid(), peer) {
        Decision::Allow => check_peer(proof, &token, CORE_IDS).0,
        // it has ended since
        Decision::NoPeer => return Ok(Knock::Nobody),
        other => other,
    };
    if decision != Decision::Allow {
        return Ok(Knock::Stranger(format!("process {} listens on {}, and isn't Deckhand's ({})", peer.pid, path.display(), decision.odin_name())));
    }
    let Some(pid) = Pid::from_raw(peer.pid) else { return Ok(Knock::Nobody) };
    Ok(process::born(pid).map_or(Knock::Nobody, |born| Knock::Found(Found { pid, born, token, socket })))
}

/// The core that listens in this folder, if there is one. That it listens is all that is asked.
pub(super) fn core(proof: &NotForked, place: &Path) -> Result<Option<Found>, String> {
    match knock(proof, &place.join(places::CORE_SOCKET))? {
        Knock::Nobody => Ok(None),
        Knock::Found(found) => Ok(Some(found)),
        // a core couldn't listen there either
        Knock::Stranger(who) => Err(format!("{who}. End it, and try again")),
    }
}

/// The same, asked several times.
pub(super) fn core_at_last(proof: &NotForked, place: &Path) -> Result<Option<Found>, String> {
    several_times(|| core(proof, place))
}

/// The holder of this runtime folder, if one is there. `strangers`: whoever else has a holder's name there; that is told and
/// passed over, since a new holder has a name of its own.
pub(super) fn holder(proof: &NotForked, run: &Path, until: Instant, strangers: &mut Vec<String>) -> Result<Option<Found>, String> {
    let sockets = places::holder_sockets(run).map_err(|e| format!("{} can't be read: {e}", run.display()))?;
    for path in sockets {
        match knock(proof, &path)? {
            Knock::Nobody => {}
            Knock::Stranger(who) => strangers.extend((!strangers.contains(&who)).then_some(who)),
            Knock::Found(found) => match says_something(&found, until.min(Instant::now() + HOLDER_WAIT)) {
                Ok(true) => return Ok(Some(found)),
                Ok(false) => {} // it was about to end
                Err(what) => {
                    return Err(format!("the session holder (process {}) {what}. Its sessions are still in it. Try again; if it stays so, end that process, and its sessions with it", found.pid));
                }
            },
        }
    }
    Ok(None)
}

/// The same, asked several times. What no process listens on any more is removed then, where that is sure.
pub(super) fn holder_at_last(proof: &NotForked, run: &Path, until: Instant, strangers: &mut Vec<String>) -> Result<Option<Found>, String> {
    let before: Vec<PathBuf> = places::holder_sockets(run).unwrap_or_default();
    let found = several_times(|| holder(proof, run, until, strangers))?;
    // Linux tells one that is dead from one that is busy
    if cfg!(target_os = "linux") && found.is_none() {
        let is_dead = |path: &PathBuf| sock::connect(path).is_err_and(|e| e.kind() == ErrorKind::ConnectionRefused);
        before.iter().filter(|path| is_dead(path)).for_each(|path| {
            let _ = std::fs::remove_file(path); // (it is only one more to look at)
        });
    }
    Ok(found)
}

fn several_times<T>(mut look: impl FnMut() -> Result<Option<T>, String>) -> Result<Option<T>, String> {
    for _ in 1..TRIES {
        if let Some(found) = look()? {
            return Ok(Some(found));
        }
        std::thread::sleep(BETWEEN);
    }
    look()
}

/// Whether the holder answers. `false`: it closed the link without a word. An error: what it does instead.
fn says_something(holder: &Found, until: Instant) -> Result<bool, String> {
    let mut ask = vec![];
    // no link begins with this, so it is refused, and nothing changes for anybody
    ToHolder::Ping { ask: 0 }.put(&mut ask).expect("a ping fits in a frame");
    if sock::send(&holder.socket, &ask, &[]).is_err() {
        return Ok(false);
    }
    let socket = holder.socket.try_clone().map_err(|e| e.to_string())?;
    let mut link = Framed::new(socket, HEADER_BYTES, HEADER_BYTES + DATA_MAX, 0).map_err(|e| e.to_string())?;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("doesn't answer: it hangs".into());
        }
        let want = [poll::Want { name: (), fd: holder.socket.as_fd(), read: true, write: false }];
        poll::wait(&want, Some(left)).map_err(|e| e.to_string())?;
        match link.fill() {
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => continue,
            Err(_) => return Ok(false),
            Ok(count) => {
                let is_known = |bytes: &[u8]| Frame::parse(bytes, false).is_ok_and(|frame| ToCore::read(&frame).is_ok());
                match link.next(|header| measure(header).map_err(|Broken| Unreadable::TooLong)) {
                    Ok(Some(message)) if is_known(message.bytes) => return Ok(true),
                    Ok(None) if count == 0 => return Ok(false),
                    Ok(None) => {}
                    _ => return Err("answers in a way that no session holder does".into()),
                }
            }
        }
    }
}

/// Ends a process that is of no use to anybody, first by asking.
pub(super) fn end(found: &Found, until: Instant) -> Result<(), String> {
    let is_gone = |most: Duration| {
        let end = until.min(Instant::now() + most);
        while process::life(found.pid, found.born) != process::Life::Ended {
            if Instant::now() >= end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        true
    };
    let tell = |signal| -> io::Result<()> { if process::life(found.pid, found.born) == process::Life::Ended { Ok(()) } else { process::signal(found.pid, signal) } };
    let ended = tell(libc::SIGTERM).is_ok() && is_gone(Duration::from_secs(4)) || tell(libc::SIGKILL).is_ok() && is_gone(Duration::from_secs(1));
    if ended { Ok(()) } else { Err(format!("process {} is from a login that has ended, and doesn't end", found.pid)) }
}
