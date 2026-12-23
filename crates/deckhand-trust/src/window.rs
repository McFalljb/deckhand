//! What the window calls. It is never forked, so these get their [`NotForked`] themselves. Anything else asks for one.

use crate::kernel::{AuditToken, Peer, RawFd, own_uid, peer_allowed, peer_read_token};
use crate::secframework::{NotForked, check_peer};
use crate::{CORE_IDS, CodeCheck, Decision};

/// [`check_peer`] for a process that is never forked. In one that was, nobody passes.
#[doc(hidden)]
pub fn peer_dr_check(tok: &AuditToken, ids: &[&str]) -> (Decision, CodeCheck) {
    NotForked::proof().map_or((Decision::NoCode, CodeCheck::default()), |proof| check_peer(&proof, tok, ids))
}

/// The window's check of the core before it sends a byte: this user, and the core's code. `Ok`: the peer that later
/// reads are compared with.
pub fn core_peer_check(fd: RawFd) -> Result<Peer, String> {
    let (p, tok) = peer_read_token(fd);
    let d = peer_allowed(own_uid(), p);
    if d != Decision::Allow {
        return Err(format!("the process on core.sock is not ours ({})", d.odin_name()));
    }
    let (d, got) = peer_dr_check(&tok, CORE_IDS);
    if d != Decision::Allow {
        return Err(format!("the process on core.sock is not Deckhand's core: its code: {} (identifier {:?}, status {})", d.odin_name(), got.identifier, got.status));
    }
    Ok(p)
}

/// How a peer changed, in words.
pub fn peer_change_text(at_connect: Peer, now: Peer) -> String {
    if !now.ok {
        return format!("connected to pid {}; now no process: the last one to use the other end has exited", at_connect.pid);
    }
    if now.pid != at_connect.pid {
        return format!("connected to pid {}; now pid {}", at_connect.pid, now.pid);
    }
    if now.pidversion != at_connect.pidversion {
        return format!("pid {} ran another program since", now.pid);
    }
    format!("pid {}, now another user", now.pid)
}
