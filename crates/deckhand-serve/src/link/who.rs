//! Who is at the other end of a socket: what the kernel says, and for Deckhand's window its signature. Never what they say of
//! themselves.
//!
//! **A window is known by its signature, so only macOS has one here.** Linux has no signatures. There any program of this user's
//! could say to be the window, so none is (as in v1): whoever wants the user's rights there comes through the network edge.

use std::os::fd::{AsFd, AsRawFd};

use deckhand_core::engine::io::{ProcessId, Signed};
use deckhand_os::process;
use deckhand_protocol::version::Release;
use deckhand_trust::{AuditToken, Decision, Peer, WINDOW_IDS, kernel::code_of_peer, own_uid, peer_allowed, peer_dr_check, peer_read_token, peer_still};
use rustix::process::Pid;

/// Whoever opened a socket, as the kernel named them then.
#[derive(Debug)]
pub struct Opener {
    peer: Peer,
    token: AuditToken,
    /// They, the one that started them, and so on.
    pub line: Vec<ProcessId>,
}

impl Opener {
    /// An error: they aren't let in, and a line for the log. Without one they hung up before anybody looked, and macOS doesn't
    /// know any more who it was. That is somebody, but nobody who waits for anything: a client says nothing but its hello before
    /// it is welcomed.
    pub fn of(socket: impl AsFd) -> Result<Self, Option<String>> {
        let (peer, token) = peer_read_token(socket.as_fd().as_raw_fd());
        match peer_allowed(own_uid(), peer) {
            Decision::Allow => {}
            Decision::NoPeer => return Err(None),
            other => return Err(Some(format!("process {} may not connect ({})", peer.pid, other.odin_name()))),
        }
        let line = Pid::from_raw(peer.pid).map_or(vec![], process::line);
        let line = line.into_iter().map(|(pid, started)| ProcessId { pid: pid.as_raw_nonzero().get() as u32, started }).collect();
        Ok(Self { peer, token, line })
    }
    pub fn pid(&self) -> i32 {
        self.peer.pid
    }
    /// Whether its signature says that it is the window, and none of these started it. That is cheap to ask, and no proof.
    pub fn may_be_window(&self, starters: &[ProcessId]) -> bool {
        cfg!(target_os = "macos") && !self.line.iter().any(|it| starters.contains(it)) && code_of_peer(&self.token).is_some_and(|code| WINDOW_IDS.contains(&&*code.identifier))
    }
    /// Whether it is Deckhand's window, signed as this program is, and its version as signed. Else why not. This asks other
    /// programs of the system, which can take long: never on the core's thread.
    pub fn is_window(&self) -> Result<Signed, &'static str> {
        let (decision, code) = peer_dr_check(&self.token, WINDOW_IDS);
        if decision == Decision::Allow { Ok(Signed { version: Release::parse(&code.version) }) } else { Err(decision.odin_name()) }
    }
    /// Whether what was just read is still theirs. macOS says who used the other end last, so this comes after the read. If it
    /// can't say that any more, they have hung up, and said it before. Only while the link is still there it was somebody else,
    /// who had it from them and is gone.
    ///
    /// This finds a program that keeps the window's link, not each byte of one: macOS names whoever *touched* it last, so what
    /// another one wrote passes if the window reads before the core does. Nobody has that link but whom the window gave it.
    pub fn still_speaks(&self, socket: impl AsFd) -> bool {
        match peer_still(self.peer, peer_read_token(socket.as_fd().as_raw_fd()).0) {
            Decision::Allow => true,
            Decision::NoPeer => rustix::net::getpeername(socket).is_err(),
            _ => false,
        }
    }
}
