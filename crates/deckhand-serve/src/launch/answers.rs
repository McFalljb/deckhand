//! Who listens on a socket, and whether that is Deckhand's. Nothing is said to them: whether a holder does anything, the core finds
//! out that says `HELLO` to it, and it can serve without one.

use std::io::ErrorKind;
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::Path;
use std::time::{Duration, Instant};

use deckhand_os::{places, process, sock};
use deckhand_trust::secframework::{NotForked, check_peer};
use deckhand_trust::{AuditToken, CORE_IDS, Decision, own_uid, peer_allowed, peer_read_token};
use rustix::process::Pid;

/// A program of Deckhand's at the other end of a socket.
#[derive(Debug)]
pub struct Found {
    pub pid: Pid,
    /// Tells it from a later process with its number.
    pub born: u64,
    pub token: AuditToken,
    /// Nothing was said on it yet.
    pub socket: OwnedFd,
}

/// A session holder from another build listening on a holder socket.
#[derive(Debug)]
pub struct ForeignHolder {
    pub pid: Pid,
    pub born: u64,
    pub why: String,
}

/// Outcome of probing holder sockets in a runtime folder.
#[derive(Debug)]
pub enum HolderReach {
    Found(Found),
    Foreign(ForeignHolder),
    None,
}

impl HolderReach {
    pub fn into_found(self) -> Option<Found> {
        match self {
            Self::Found(found) => Some(found),
            Self::Foreign(_) | Self::None => None,
        }
    }
}

enum Knock {
    Nobody,
    /// It is somebody else's program, and what is wrong with it.
    Stranger(String),
    Foreign(ForeignHolder),
    Found(Found),
}

/// `most`: so long somebody is asked who listens and can't be seen.
fn knock(proof: &NotForked, path: &Path, most: Duration) -> Result<Knock, String> {
    let begin = Instant::now();
    loop {
        // (whoever has ended refuses the next one, whoever is there is seen soon, and whoever is only busy lets somebody in soon)
        let why = match sock::connect(path) {
            Ok(socket) => match who_is(proof, path, socket) {
                Some(who) => return Ok(who),
                None => "hangs up at once, so nobody can say who it is",
            },
            // (macOS says the same of one that has too much to do. Then another one is started, and finds it)
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => return Ok(Knock::Nobody),
            Err(e) if e.kind() == ErrorKind::WouldBlock => "lets nobody in any more: it hangs",
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        if begin.elapsed() > most {
            return Err(format!("whoever listens on {} {why}", path.display()));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn classify_rejection(peer_decision: Decision, decision: Decision, raw_pid: i32, path: &Path, born: impl FnOnce(Pid) -> Option<u64>) -> Knock {
    let why = format!("process {raw_pid} listens on {}, and isn't Deckhand's ({})", path.display(), decision.odin_name());
    if peer_decision == Decision::Allow
        && matches!(decision, Decision::WrongSigner | Decision::BadSignature | Decision::NoRuntime | Decision::Debuggable)
        && let Some(pid) = Pid::from_raw(raw_pid)
        && let Some(born) = born(pid)
    {
        return Knock::Foreign(ForeignHolder { pid, born, why });
    }
    Knock::Stranger(why)
}

/// `None`: they have hung up, and macOS doesn't know any more who that was. (Linux does.)
fn who_is(proof: &NotForked, path: &Path, socket: OwnedFd) -> Option<Knock> {
    let (peer, token) = peer_read_token(socket.as_raw_fd());
    let peer_decision = peer_allowed(own_uid(), peer);
    let decision = match peer_decision {
        Decision::Allow => check_peer(proof, &token, CORE_IDS).0,
        Decision::NoPeer => return None,
        other => other,
    };
    if decision != Decision::Allow {
        return Some(classify_rejection(peer_decision, decision, peer.pid, path, process::born));
    }
    let Some(pid) = Pid::from_raw(peer.pid) else { return Some(Knock::Nobody) };
    Some(process::born(pid).map_or(Knock::Nobody, |born| Knock::Found(Found { pid, born, token, socket })))
}

/// The core that listens in this folder, if there is one. That it listens is all that is asked.
pub(super) fn core(proof: &NotForked, place: &Path, most: Duration) -> Result<Option<Found>, String> {
    match knock(proof, &place.join(places::CORE_SOCKET), most)? {
        Knock::Nobody => Ok(None),
        Knock::Found(found) => Ok(Some(found)),
        // a core couldn't listen there either
        Knock::Stranger(who) | Knock::Foreign(ForeignHolder { why: who, .. }) => Err(format!("{who}. End it, and try again")),
    }
}

/// The holder that listens for this runtime folder, if there is one: whoever says `HELLO` to it hears whether it answers. `None`:
/// nobody listens there, also not when asked again. (macOS says the same of one that has too much to do.) `strangers`: whoever
/// else has a holder's name there. That is told and passed over, since a new holder has a name of its own.
pub(super) fn holder(proof: &NotForked, run: &Path, strangers: &mut Vec<String>, most: Duration) -> Result<HolderReach, String> {
    const ASKED: u32 = if cfg!(target_os = "macos") { 5 } else { 2 };
    let mut foreign: Option<ForeignHolder> = None;
    for n in 1..=ASKED {
        let sockets = places::holder_sockets(run).map_err(|e| format!("{} can't be read: {e}", run.display()))?;
        for path in &sockets {
            match knock(proof, path, most)? {
                Knock::Nobody => {}
                Knock::Stranger(who) => strangers.extend((!strangers.contains(&who)).then_some(who)),
                Knock::Foreign(f) => {
                    if foreign.is_none() {
                        foreign = Some(f);
                    }
                }
                Knock::Found(found) => return Ok(HolderReach::Found(found)),
            }
        }
        if sockets.is_empty() || n == ASKED {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(match foreign {
        Some(f) => HolderReach::Foreign(f),
        None => HolderReach::None,
    })
}

/// Sends a signal to exactly this process. Whether that is done, or it has ended.
pub(super) fn tell(found: &Found, signal: i32) -> bool {
    match process::life(found.pid, found.born) {
        process::Life::Runs => process::signal(found.pid, signal).is_ok(),
        process::Life::Ended => true,
        process::Life::Unknown => false, // its number may be another one's by now
    }
}

/// Ends a process that is of no use to anybody, first by asking, and `within` that time in another way.
pub(super) fn end(found: &Found, until: Instant, within: Duration) -> Result<(), String> {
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
    let ended = tell(found, libc::SIGTERM) && is_gone(within) || tell(found, libc::SIGKILL) && is_gone(Duration::from_secs(1));
    if ended { Ok(()) } else { Err(format!("process {} is from a login that has ended, and can't be ended", found.pid)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launch::system::WAITS;

    fn somebody() -> (std::process::Child, Found) {
        let child = std::process::Command::new("sleep").arg("60").spawn().unwrap();
        let pid = Pid::from_child(&child);
        (child, Found { pid, born: process::born(pid).unwrap(), token: AuditToken::default(), socket: std::fs::File::open("/dev/null").unwrap().into() })
    }

    #[test]
    fn a_number_that_is_another_ones_by_now_is_left_alone() {
        let (mut child, mut found) = somebody();
        found.born += 1;
        let gone = end(&found, Instant::now() + Duration::from_secs(5), WAITS.ends);
        let still_runs = child.try_wait().unwrap().is_none();
        found.born -= 1;
        let ended = end(&found, Instant::now() + Duration::from_secs(5), WAITS.ends);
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
        assert!(matches!(knock(&proof, &path, WAITS.knocks), Ok(Knock::Nobody)), "and nobody is there when nobody listens");
    }

    /// So many wait that Linux lets nobody else wait (macOS refuses them, as if nobody was there). Only if it stays so it hangs.
    #[cfg(target_os = "linux")]
    #[test]
    fn whoever_is_only_busy_for_a_moment_doesnt_hang() {
        let only_ours = std::os::unix::fs::PermissionsExt::from_mode(0o700);
        let folder = tempfile::Builder::new().prefix("dh").permissions(only_ours).tempdir_in("/tmp").unwrap();
        let path = folder.path().join("a.sock");
        let listener = sock::listen(&path).unwrap();
        let proof = NotForked::proof().unwrap();
        let waiting: Vec<_> = std::iter::from_fn(|| sock::connect(&path).ok()).collect();
        assert!(waiting.len() < 100 && matches!(knock(&proof, &path, Duration::from_millis(100)), Err(why) if why.contains("it hangs")));
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(100));
                drop(sock::accept(&listener).unwrap());
            });
            assert!(!matches!(knock(&proof, &path, WAITS.knocks), Err(_) | Ok(Knock::Nobody)));
        });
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
        let done = end(&found, Instant::now() + Duration::from_secs(1), WAITS.ends);
        setrlimit(Resource::Nofile, limit).unwrap();
        let still_runs = child.try_wait().unwrap().is_none();
        let _ = child.kill();
        child.wait().unwrap();
        assert_eq!(seen, process::Life::Unknown);
        assert!(still_runs && done.is_err(), "{done:?}");
    }

    #[test]
    fn foreign_build_decisions_are_classified_without_claiming_strangers() {
        let path = Path::new("/tmp/holder-12345678.sock");
        for decision in [Decision::WrongSigner, Decision::BadSignature, Decision::NoRuntime, Decision::Debuggable] {
            let knock = classify_rejection(Decision::Allow, decision, 4242, path, |_| Some(999));
            assert!(matches!(knock, Knock::Foreign(ForeignHolder { pid, born: 999, .. }) if pid.as_raw_nonzero().get() == 4242), "{decision:?} must map to Knock::Foreign");
            // Missing pid or missing process::born falls back to Knock::Stranger.
            assert!(matches!(classify_rejection(Decision::Allow, decision, 0, path, |_| Some(999)), Knock::Stranger(_)));
            assert!(matches!(classify_rejection(Decision::Allow, decision, 4242, path, |_| None), Knock::Stranger(_)));
        }
        for (peer_dec, dec) in [(Decision::OtherUser, Decision::OtherUser), (Decision::Allow, Decision::WrongIdentity)] {
            assert!(matches!(classify_rejection(peer_dec, dec, 4242, path, |_| Some(999)), Knock::Stranger(_)), "{dec:?} must remain Knock::Stranger");
        }
    }
}
