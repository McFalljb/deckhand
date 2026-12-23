//! Who is at the other end, asked of the kernel alone. Everything here is a plain system call or a pure rule, so a
//! process that was forked and has not run another program may use it.
//!
//! macOS: `LOCAL_PEERTOKEN` names the process that **last** did I/O on the peer's socket, asked anew each time. After
//! an exec it is the new program (same pid, new `pidversion`), after the socket went to a child it is that child, and
//! once that process has exited the call fails. So a peer is read before any byte is, and again before the bytes of
//! each read are acted on. Any change ends the link.
//!
//! Linux: `SO_PEERCRED` names who connected (or made the pair), fixed then. Where it matters who writes *now*, the
//! kernel puts the writer's credentials on each message ([`name_writers`], [`read_named`]).

use crate::Decision;

#[cfg(unix)]
pub type RawFd = std::os::fd::RawFd;
#[cfg(not(unix))]
pub type RawFd = i64;

/// A socket's peer as the kernel reported it at one moment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Peer {
    /// false: it couldn't be read (the last process to use the socket is gone)
    pub ok: bool,
    pub pid: i32,
    /// changes at every exec of that pid (0 on Linux)
    pub pidversion: i32,
    pub euid: u32,
}

/// macOS's `audit_token_t` (`val[1]` euid, `val[5]` pid, `val[7]` pidversion); on Linux `val[5]` is the pid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct AuditToken {
    pub val: [u32; 8],
}

impl Peer {
    pub fn of_token(tok: &AuditToken) -> Peer {
        Peer { ok: true, pid: tok.val[5] as i32, pidversion: tok.val[7] as i32, euid: tok.val[1] }
    }
}

// ---- the rules

/// At connect, before a byte is read or sent: may this peer be talked to at all?
pub fn peer_allowed(own_uid: u32, at_connect: Peer) -> Decision {
    if !at_connect.ok {
        return Decision::NoPeer;
    }
    if at_connect.euid != own_uid {
        return Decision::OtherUser;
    }
    Decision::Allow
}

/// Before acting on bytes read from a peer that passed [`peer_allowed`]: still the same process and program?
pub fn peer_still(at_connect: Peer, now: Peer) -> Decision {
    if !now.ok {
        return Decision::NoPeer;
    }
    if now.pid != at_connect.pid || now.pidversion != at_connect.pidversion || now.euid != at_connect.euid {
        return Decision::Changed;
    }
    Decision::Allow
}

/// Is the peer the very process that is expected there: a child we started, or the pid a holder says it has? An
/// unknown pid (0) is nobody's.
pub fn peer_is(own_uid: u32, expected: i64, peer: Peer) -> Decision {
    match peer_allowed(own_uid, peer) {
        Decision::Allow if expected <= 0 || i64::from(peer.pid) != expected => Decision::Changed,
        d => d,
    }
}

/// The keeper's question, before it hands the terminals over: is the peer the holder's own pid, now running another
/// program than the one that forked the keeper (`old_pidversion`)? What program, [`image_allowed`] says.
///
/// Linux has no pidversion. There the socket shows it: only the new program has its other end.
pub fn successor_allowed(own_uid: u32, holder_pid: i32, old_pidversion: i32, peer: Peer) -> Decision {
    match peer_is(own_uid, holder_pid.into(), peer) {
        Decision::Allow if cfg!(not(target_os = "linux")) && peer.pidversion == old_pidversion => Decision::NotExec,
        d => d,
    }
}

/// The code a process runs, or that a file holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeIdentity {
    /// Its signature validates. Linux, which has none: an ELF file that nobody else may write.
    pub valid: bool,
    /// Its signing identifier. Linux: the core's, for a file of ours.
    pub identifier: String,
}

/// May this code have the holder's terminals? Its identifier must be our own, and its signature valid. `None`: there
/// is no code, or it can't be read; for our own, nothing passes then.
///
/// This stops accidents (a stray or wrong program), not somebody who runs code as this user: they can sign anything
/// with any identifier. It asks no more because the keeper, which was forked, may ask only the kernel. The new
/// holder's whole signature is checked by the core when it attaches.
pub fn image_allowed(own: Option<&CodeIdentity>, got: Option<&CodeIdentity>) -> Decision {
    match (own, got) {
        (None, _) | (_, None) => Decision::NoCode,
        (Some(own), _) if own.identifier.is_empty() => Decision::NoCode,
        (_, Some(got)) if !got.valid => Decision::BadSignature,
        (Some(own), Some(got)) if got.identifier != own.identifier => Decision::WrongIdentity,
        _ => Decision::Allow,
    }
}

// ---- asking the kernel

/// The peer of a connected Unix socket, now.
pub fn peer_read(fd: RawFd) -> Peer {
    peer_read_token(fd).0
}

pub use system::{code_of_peer, name_writers, own_uid, peer_read_token, read_named, self_token};

/// This process, as a peer would see it.
pub fn self_peer() -> Peer {
    self_token().map(|t| if cfg!(target_os = "macos") { Peer::of_token(&t) } else { Peer { ok: true, pid: t.val[5] as i32, pidversion: 0, euid: own_uid() } }).unwrap_or_default()
}

/// This process's own code.
pub fn code_of_self() -> Option<CodeIdentity> {
    code_of_peer(&self_token()?)
}

#[cfg(target_os = "macos")]
mod system {
    use std::ffi::{c_int, c_uint, c_void};

    use super::{AuditToken, CodeIdentity, Peer, RawFd};

    const CS_OPS_STATUS: c_uint = 0;
    const CS_OPS_IDENTITY: c_uint = 11;
    const CS_VALID: u32 = 1;
    const TASK_AUDIT_TOKEN: c_uint = 15;

    unsafe extern "C" {
        static mach_task_self_: libc::mach_port_t;
        fn csops_audittoken(pid: c_int, ops: c_uint, buf: *mut c_void, size: usize, token: *mut AuditToken) -> c_int;
    }

    pub fn own_uid() -> u32 {
        // SAFETY: it has no preconditions and can't fail.
        unsafe { libc::geteuid() }
    }

    /// The peer, with the token that names it for the checks of its code: one read, one process.
    pub fn peer_read_token(fd: RawFd) -> (Peer, AuditToken) {
        const SOL_LOCAL: c_int = 0;
        let mut tok = AuditToken::default();
        let mut n = size_of::<AuditToken>() as libc::socklen_t;
        // SAFETY: `tok` is writable and of the size that `n` says.
        let rc = unsafe { libc::getsockopt(fd, SOL_LOCAL, libc::LOCAL_PEERTOKEN, (&raw mut tok).cast(), &mut n) };
        if rc != 0 || n as usize != size_of::<AuditToken>() { Default::default() } else { (Peer::of_token(&tok), tok) }
    }

    /// The token of this process.
    pub fn self_token() -> Option<AuditToken> {
        let mut tok = AuditToken::default();
        let mut n = tok.val.len() as libc::mach_msg_type_number_t;
        // SAFETY: `tok` is writable and has the `n` words that this kind of answer has.
        let rc = unsafe { libc::task_info(mach_task_self_, TASK_AUDIT_TOKEN, (&raw mut tok).cast(), &mut n) };
        (rc == 0 && n as usize == tok.val.len()).then_some(tok)
    }

    fn csops(tok: &AuditToken, ops: c_uint, buf: &mut [u8]) -> bool {
        let mut tok = *tok;
        // SAFETY: `buf` is writable for its length, and `tok` is a token.
        unsafe { csops_audittoken(tok.val[5] as c_int, ops, buf.as_mut_ptr().cast(), buf.len(), &mut tok) == 0 }
    }

    /// The kernel's code-signing flags for exactly the program the token names. `None`: it is gone, or runs another.
    pub fn code_flags(tok: &AuditToken) -> Option<u32> {
        let mut flags = [0; 4];
        csops(tok, CS_OPS_STATUS, &mut flags).then_some(u32::from_ne_bytes(flags))
    }

    /// The code of exactly the program the token names. `None`: it is gone, or runs another by now.
    pub fn code_of_peer(tok: &AuditToken) -> Option<CodeIdentity> {
        let valid = code_flags(tok)? & CS_VALID != 0;
        // A magic number and the whole length, both big-endian, then the identifier with a zero at its end
        let mut blob = [0; 1024];
        let identifier = if csops(tok, CS_OPS_IDENTITY, &mut blob) { identifier_in(&blob) } else { None };
        Some(CodeIdentity { valid, identifier: identifier.unwrap_or_default() })
    }

    fn identifier_in(blob: &[u8]) -> Option<String> {
        let length = u32::from_be_bytes(blob.get(4..8)?.try_into().ok()?) as usize;
        let text = blob.get(8..length)?.split(|b| *b == 0).next()?;
        str::from_utf8(text).ok().map(str::to_owned)
    }

    /// Before the pair's other end is given away: makes the kernel name each writer. Nothing to do here.
    pub fn name_writers(_fd: RawFd) -> bool {
        true
    }

    /// Reads once, and says who wrote it. `None`: nothing came (the caller polls first), it ended, or the writer can't
    /// be named. Bytes that come in parts must all be of the same peer ([`super::peer_still`]).
    ///
    /// A descriptor that comes along is closed, and the bytes refused. Any read of a Unix socket puts it into this
    /// process, also one that has no room to say so, and it would stay open unseen.
    pub fn read_named(fd: RawFd, into: &mut [u8]) -> Option<(usize, Peer, AuditToken)> {
        // Aligned as a control message has to be, and more than the kernel lets anyone send at once (254 descriptors)
        let mut control = [0_u64; 256];
        let mut iov = libc::iovec { iov_base: into.as_mut_ptr().cast(), iov_len: into.len() };
        // SAFETY: a msghdr of zeros is an empty one.
        let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = size_of_val(&control) as libc::socklen_t;
        // SAFETY: `msg` points to `into` and `control`, both writable for the lengths it says, and both outlive the call.
        let n = unsafe { libc::recvmsg(fd, &mut msg, libc::MSG_DONTWAIT) };
        let n = usize::try_from(n).ok()?;
        let extra = msg.msg_controllen != 0;
        // SAFETY: recvmsg filled `msg` in, `control` still lives, and each header lies within the length it set. The
        // descriptors are new ones of this process that nobody else knows, so they are ours to close.
        unsafe {
            let mut head = libc::CMSG_FIRSTHDR(&msg);
            while let Some(h) = head.as_ref() {
                if h.cmsg_level == libc::SOL_SOCKET && h.cmsg_type == libc::SCM_RIGHTS {
                    let bytes = h.cmsg_len as usize - libc::CMSG_LEN(0) as usize;
                    for i in 0..bytes / size_of::<c_int>() {
                        libc::close(libc::CMSG_DATA(h).cast::<c_int>().add(i).read_unaligned());
                    }
                }
                head = libc::CMSG_NXTHDR(&msg, h);
            }
        }
        // With the bytes in hand, the last one to use the other end is the one that wrote them
        let (peer, tok) = peer_read_token(fd);
        (n > 0 && !extra && peer.ok).then_some((n, peer, tok))
    }
}
#[cfg(target_os = "macos")]
pub(crate) use system::code_flags;

#[cfg(target_os = "linux")]
mod system {
    use std::ffi::c_int;
    use std::fs::File;
    use std::io::Read;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::path::Path;

    use super::{AuditToken, CodeIdentity, Peer, RawFd};

    pub fn own_uid() -> u32 {
        // SAFETY: it has no preconditions and can't fail.
        unsafe { libc::geteuid() }
    }

    fn named(cred: libc::ucred) -> Option<(Peer, AuditToken)> {
        let mut tok = AuditToken::default();
        tok.val[5] = cred.pid as u32;
        // pid 0: a process outside our container, which can't be named
        (cred.pid > 0).then_some((Peer { ok: true, pid: cred.pid, pidversion: 0, euid: cred.uid }, tok))
    }

    /// The peer, with the token that names it for the checks of its code: one read, one process.
    pub fn peer_read_token(fd: RawFd) -> (Peer, AuditToken) {
        let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
        let mut n = size_of::<libc::ucred>() as libc::socklen_t;
        // SAFETY: `cred` is writable and of the size that `n` says.
        let rc = unsafe { libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut cred).cast(), &mut n) };
        if rc != 0 || n as usize != size_of::<libc::ucred>() { Default::default() } else { named(cred).unwrap_or_default() }
    }

    /// The token of this process.
    pub fn self_token() -> Option<AuditToken> {
        let mut tok = AuditToken::default();
        tok.val[5] = std::process::id();
        Some(tok)
    }

    /// The program that the token's process runs now, even if its file was replaced since. Linux has no signatures, so
    /// this is only [`code_of_file`]'s question.
    pub fn code_of_peer(tok: &AuditToken) -> Option<CodeIdentity> {
        code_of_file(Path::new(&format!("/proc/{}/exe", tok.val[5])))
    }

    /// The file as a program of ours: a regular one (else `None`), owned by this user (else it has no identifier),
    /// that nobody else may write, and ELF (else it isn't valid). What was opened is what is checked.
    pub fn code_of_file(path: &Path) -> Option<CodeIdentity> {
        // a named pipe would hold the open for ever
        let mut file = File::options().read(true).custom_flags(libc::O_NONBLOCK).open(path).ok()?;
        let about = file.metadata().ok()?;
        if !about.is_file() {
            return None;
        }
        if about.uid() != own_uid() {
            return Some(CodeIdentity { valid: true, identifier: String::new() });
        }
        let mut magic = [0; 4];
        let elf = file.read_exact(&mut magic).is_ok() && magic == *b"\x7fELF";
        let valid = elf && about.mode() & libc::S_IWOTH == 0;
        Some(CodeIdentity { valid, identifier: if valid { crate::CORE_IDS[0].to_owned() } else { String::new() } })
    }

    /// Before the pair's other end is given away: makes the kernel name each writer.
    pub fn name_writers(fd: RawFd) -> bool {
        let one: c_int = 1;
        // SAFETY: the option's value is an int, and its size is said.
        unsafe { libc::setsockopt(fd, libc::SOL_SOCKET, libc::SO_PASSCRED, (&raw const one).cast(), size_of::<c_int>() as libc::socklen_t) == 0 }
    }

    /// Reads once, and says who wrote it. `None`: nothing came (the caller polls first), it ended, or the writer can't
    /// be named. Bytes that come in parts must all be of the same peer ([`super::peer_still`]).
    pub fn read_named(fd: RawFd, into: &mut [u8]) -> Option<(usize, Peer, AuditToken)> {
        // SAFETY: it only computes a size.
        const SPACE: usize = unsafe { libc::CMSG_SPACE(size_of::<libc::ucred>() as u32) } as usize;
        /// Aligned as a control message has to be. It has no room for a descriptor, so none can come in unseen.
        #[repr(C)]
        union Control {
            bytes: [u8; SPACE],
            align: libc::cmsghdr,
        }
        let mut control = Control { bytes: [0; SPACE] };
        let mut iov = libc::iovec { iov_base: into.as_mut_ptr().cast(), iov_len: into.len() };
        // SAFETY: a msghdr of zeros is an empty one.
        let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = (&raw mut control).cast();
        msg.msg_controllen = SPACE as _;
        // SAFETY: `msg` points to `into` and `control`, both writable for the lengths it says, and both outlive the call.
        let n = unsafe { libc::recvmsg(fd, &mut msg, libc::MSG_DONTWAIT | libc::MSG_CMSG_CLOEXEC) };
        let n = usize::try_from(n).ok().filter(|n| *n > 0)?;
        // more came with it than the writer's name: nobody of ours does that
        if msg.msg_flags & (libc::MSG_CTRUNC | libc::MSG_TRUNC) != 0 {
            return None;
        }
        // SAFETY: `msg` was filled in by recvmsg, and `control` still lives.
        let head = unsafe { libc::CMSG_FIRSTHDR(&msg).as_ref() }?;
        // SAFETY: it only computes a size.
        let whole = unsafe { libc::CMSG_LEN(size_of::<libc::ucred>() as u32) } as usize;
        if head.cmsg_level != libc::SOL_SOCKET || head.cmsg_type != libc::SCM_CREDENTIALS || head.cmsg_len as usize != whole {
            return None;
        }
        // SAFETY: the message is of the kind and length that hold a ucred; its place may be unaligned.
        let (peer, tok) = named(unsafe { libc::CMSG_DATA(head).cast::<libc::ucred>().read_unaligned() })?;
        Some((n, peer, tok))
    }
}
#[cfg(target_os = "linux")]
pub use system::code_of_file;

/// Nothing can be asked elsewhere, so nobody passes.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod system {
    use super::{AuditToken, CodeIdentity, Peer, RawFd};

    pub fn own_uid() -> u32 {
        0
    }
    pub fn peer_read_token(_fd: RawFd) -> (Peer, AuditToken) {
        Default::default()
    }
    pub fn self_token() -> Option<AuditToken> {
        None
    }
    pub fn code_of_peer(_tok: &AuditToken) -> Option<CodeIdentity> {
        None
    }
    pub fn name_writers(_fd: RawFd) -> bool {
        false
    }
    pub fn read_named(_fd: RawFd, _into: &mut [u8]) -> Option<(usize, Peer, AuditToken)> {
        None
    }
}
