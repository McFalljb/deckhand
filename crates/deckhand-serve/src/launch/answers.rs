//! Who answers on a socket: whether it is Deckhand's, and whether it does anything. A holder is asked something that every
//! holder refuses, so the core that is attached to it doesn't notice.

use std::io::ErrorKind;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::path::Path;
use std::time::{Duration, Instant};

use deckhand_holder_wire::frame::{Broken, Frame, measure};
use deckhand_holder_wire::limits::{DATA_MAX, HEADER_BYTES};
use deckhand_holder_wire::message::{ToCore, ToHolder};
use deckhand_os::framed::{Framed, Unreadable};
use deckhand_os::{places, poll, process, sock};
use deckhand_trust::secframework::{NotForked, check_peer};
use deckhand_trust::{AuditToken, CORE_IDS, Decision, own_uid, peer_allowed, peer_read_token};
use rustix::process::Pid;

/// How long a holder may take for its answer. It answers at once, but for the time that it is being replaced by a newer one.
const HOLDER_WAIT: Duration = Duration::from_secs(6);

/// A program of Deckhand's at the other end of a socket.
#[derive(Debug)]
pub(super) struct Found {
    pub pid: Pid,
    /// Tells it from a later process with its number.
    pub born: u64,
    pub token: AuditToken,
    /// Nothing was said on it yet.
    pub socket: OwnedFd,
}

enum Knock {
    Nobody,
    /// It is somebody else's program, and what is wrong with it.
    Stranger(String),
    Found(Found),
}

fn knock(proof: &NotForked, path: &Path) -> Result<Knock, String> {
    let begin = Instant::now();
    loop {
        // (whoever has ended refuses the next one, and whoever is there is seen soon)
        let socket = match sock::connect(path) {
            Ok(socket) => socket,
            // (macOS says the same of one that has too much to do. Then another one is started, and finds it)
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => return Ok(Knock::Nobody),
            Err(e) if e.kind() == ErrorKind::WouldBlock => return Err(format!("whoever listens on {} lets nobody in any more: it hangs", path.display())),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        if let Some(who) = who_is(proof, path, socket) {
            return Ok(who);
        }
        if begin.elapsed() > Duration::from_secs(1) {
            return Err(format!("whoever listens on {} hangs up at once, so nobody can say who it is", path.display()));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// `None`: they have hung up, and macOS doesn't know any more who that was. (Linux does.)
fn who_is(proof: &NotForked, path: &Path, socket: OwnedFd) -> Option<Knock> {
    let (peer, token) = peer_read_token(socket.as_raw_fd());
    let decision = match peer_allowed(own_uid(), peer) {
        Decision::Allow => check_peer(proof, &token, CORE_IDS).0,
        Decision::NoPeer => return None,
        other => other,
    };
    if decision != Decision::Allow {
        return Some(Knock::Stranger(format!("process {} listens on {}, and isn't Deckhand's ({})", peer.pid, path.display(), decision.odin_name())));
    }
    let Some(pid) = Pid::from_raw(peer.pid) else { return Some(Knock::Nobody) };
    Some(process::born(pid).map_or(Knock::Nobody, |born| Knock::Found(Found { pid, born, token, socket })))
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

/// The same without asking it anything: whoever says `HELLO` to it hears whether it answers. `None`: nobody listens there, also
/// not when asked again. (macOS says the same of one that has too much to do.)
pub(super) fn listens(proof: &NotForked, run: &Path, strangers: &mut Vec<String>) -> Result<Option<Found>, String> {
    const ASKED: u32 = if cfg!(target_os = "macos") { 5 } else { 2 };
    for n in 1..=ASKED {
        let sockets = places::holder_sockets(run).map_err(|e| format!("{} can't be read: {e}", run.display()))?;
        for path in &sockets {
            match knock(proof, path)? {
                Knock::Nobody => {}
                Knock::Stranger(who) => strangers.extend((!strangers.contains(&who)).then_some(who)),
                Knock::Found(found) => return Ok(Some(found)),
            }
        }
        if sockets.is_empty() || n == ASKED {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(None)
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
    let tell = |signal| match process::life(found.pid, found.born) {
        process::Life::Runs => process::signal(found.pid, signal).is_ok(),
        process::Life::Ended => true,
        process::Life::Unknown => false, // its number may be another one's by now
    };
    let ended = tell(libc::SIGTERM) && is_gone(Duration::from_secs(4)) || tell(libc::SIGKILL) && is_gone(Duration::from_secs(1));
    if ended { Ok(()) } else { Err(format!("process {} is from a login that has ended, and can't be ended", found.pid)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn somebody() -> (std::process::Child, Found) {
        let child = std::process::Command::new("sleep").arg("60").spawn().unwrap();
        let pid = Pid::from_child(&child);
        (child, Found { pid, born: process::born(pid).unwrap(), token: AuditToken::default(), socket: std::fs::File::open("/dev/null").unwrap().into() })
    }

    #[test]
    fn a_number_that_is_another_ones_by_now_is_left_alone() {
        let (mut child, mut found) = somebody();
        found.born += 1;
        let gone = end(&found, Instant::now() + Duration::from_secs(5));
        let still_runs = child.try_wait().unwrap().is_none();
        found.born -= 1;
        let ended = end(&found, Instant::now() + Duration::from_secs(5));
        let _ = child.kill();
        child.wait().unwrap();
        assert_eq!((gone, still_runs, ended), (Ok(()), true, Ok(())));
    }

    #[test]
    fn somebody_who_hangs_up_at_once_is_there_all_the_same() {
        let only_ours = std::os::unix::fs::PermissionsExt::from_mode(0o700); // whatever the umask is
        let folder = tempfile::Builder::new().prefix("dh").permissions(only_ours).tempdir_in("/tmp").unwrap();
        let path = folder.path().join("a.sock");
        let listener = sock::listen(&path).unwrap();
        let proof = NotForked::proof().unwrap();
        let socket = sock::connect(&path).unwrap();
        drop(sock::accept(&listener).unwrap());
        assert!(!matches!(who_is(&proof, &path, socket), Some(Knock::Nobody)));
        drop(listener);
        assert!(matches!(knock(&proof, &path), Ok(Knock::Nobody)), "and nobody is there when nobody listens");
    }

    /// No descriptor is left to ask the kernel with, so nobody can tell whose number it is.
    #[cfg(target_os = "linux")]
    #[test]
    fn nobody_is_ended_on_a_guess() {
        use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
        let (mut child, found) = somebody();
        let limit = getrlimit(Resource::Nofile);
        setrlimit(Resource::Nofile, Rlimit { current: Some(0), ..limit }).unwrap();
        let seen = process::life(found.pid, found.born);
        let done = end(&found, Instant::now() + Duration::from_secs(1));
        setrlimit(Resource::Nofile, limit).unwrap();
        let still_runs = child.try_wait().unwrap().is_none();
        let _ = child.kill();
        child.wait().unwrap();
        assert_eq!(seen, process::Life::Unknown);
        assert!(still_runs && done.is_err(), "{done:?}");
    }
}
