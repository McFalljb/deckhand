//! What `tests/scripts/sign-dr.sh` signs and runs: the real check of a peer's signature (`deckhand-trust`), over a
//! socket pair, by this program's own signature as the script made it.
//!
//! ```text
//! sign-dr-check mode            our own kind of signature: "SelfSigned", …
//! sign-dr-check req ID          the requirement that a peer with identifier ID must meet
//! sign-dr-check file ID FILE    the decision on the code in a file, or a bundle
//! sign-dr-check peer ID PEER    runs PEER, whose input is the socket: the decision on its code, and its version
//! sign-dr-check exec ID PEER    the same, then PEER becomes /bin/cat and the token from before is asked about again:
//!                               that decision, and its status
//! ```
//! PEER is the script's `peer.c`: it writes a byte, reads one, then becomes the program in its arguments, if any.

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("sign-dr-check: only macOS signs programs");
    std::process::exit(2);
}

/// Killed and reaped however this program goes on. If this program is killed itself, PEER's input ends, and so does PEER.
#[cfg(target_os = "macos")]
struct Peer(std::process::Child);
#[cfg(target_os = "macos")]
impl Drop for Peer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(target_os = "macos")]
fn main() {
    use std::io::{Read, Write};
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::os::unix::net::UnixStream;

    use deckhand_trust::secframework::{NotForked, check_file, check_peer, own_signature};
    use deckhand_trust::{Decision, peer_read, peer_read_token, peer_requirement, peer_still};

    let proof = NotForked::proof().expect("this program was started, not forked");
    let args: Vec<_> = std::env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let (then_exec, id, peer) = match args[..] {
        ["mode"] => {
            let own = own_signature(&proof);
            return if own.ok { println!("{:?}", own.mode) } else { println!("unreadable") };
        }
        ["req", id] => return println!("{}", peer_requirement(&own_signature(&proof), &[id]).expect("a requirement")),
        ["file", id, file] => return println!("{}", check_file(&proof, file.as_ref(), &[id]).odin_name()),
        ["peer", id, peer] => (&[][..], id, peer),
        ["exec", id, peer] => (&["/bin/cat"][..], id, peer),
        _ => {
            eprintln!("usage: sign-dr-check mode | req ID | file ID FILE | peer ID PEER | exec ID PEER");
            std::process::exit(2);
        }
    };
    let (mut ours, theirs) = UnixStream::pair().expect("a socket pair");
    let _peer = Peer(std::process::Command::new(peer).args(then_exec).stdin(OwnedFd::from(theirs)).spawn().expect("PEER starts"));
    ours.read_exact(&mut [0]).expect("a byte from PEER");
    let (before, token) = peer_read_token(ours.as_raw_fd());
    let (decision, code) = check_peer(&proof, &token, &[id]);
    println!("{} {}", decision.odin_name(), code.version);
    if !then_exec.is_empty() {
        ours.write_all(b"x").expect("PEER reads");
        while peer_still(before, peer_read(ours.as_raw_fd())) == Decision::Allow {
            std::thread::yield_now();
        }
        let (decision, code) = check_peer(&proof, &token, &[id]);
        println!("{} {}", decision.odin_name(), code.status);
    }
}
