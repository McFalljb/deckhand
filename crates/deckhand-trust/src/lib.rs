//! Who may talk to whom (src/trust/trust.odin; docs/plans/background-core.md §5.3, §5.4): the
//! window's half. Every decision is a pure fn here (table-tested); the reads that feed them are
//! at the bottom ([`peer_read_token`]) and in `darwin.rs` ([`peer_dr_check`]).
//!
//! macOS: LOCAL_PEERTOKEN reports the process that LAST did I/O on the peer socket. So the window
//! reads the core's peer before it sends a byte, and again after every read it acts on; any
//! change of pid or pidversion drops the link. Then the core's code is checked against a
//! designated requirement built from the window's OWN signature: ad hoc → the identifier;
//! "Deckhand Self-Signed" → identifier + our certificate's leaf hash; Developer ID → Apple anchor,
//! Team ID, hardened runtime, no get-task-allow. Linux: SO_PEERCRED, the same user only.

#[cfg(target_os = "macos")]
mod darwin;
#[cfg(target_os = "macos")]
pub use darwin::{own_signature, peer_dr_check};

/// The window's signing identifiers the core accepts (dev.pi-desk.app until the alias period ends).
pub const WINDOW_IDS: &[&str] = &["dev.pi-desk.app", "dev.deckhand.app"];
/// The core's and the holder's (Deckhand Core.app).
pub const CORE_IDS: &[&str] = &["dev.deckhand.core"];

pub const CS_GET_TASK_ALLOW: u32 = 0x4;
pub const CS_RUNTIME: u32 = 0x10000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// signed ad hoc: same user and identifier
    #[default]
    Adhoc,
    /// "Deckhand Self-Signed": identifier and our certificate leaf hash
    SelfSigned,
    /// a Developer ID: the Apple anchor and our Team ID, hardened runtime
    DeveloperId,
}

/// A socket peer as the kernel reported it at one moment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Peer {
    /// false: the read failed (the last process to use the socket is gone)
    pub ok: bool,
    pub pid: i32,
    /// changes at every exec of that pid (0 on Linux)
    pub pidversion: i32,
    pub euid: u32,
}

/// macOS's audit_token_t (val[1] euid, val[5] pid, val[7] pidversion); on Linux val[5] is the pid.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    NoPeer,
    OtherUser,
    Changed,
    NoCode,
    BadSignature,
    WrongIdentity,
    WrongSigner,
    NoRuntime,
    Debuggable,
}

impl Decision {
    /// Odin's name for it (what the core's refusals say: "(Wrong_Identity)").
    pub fn odin_name(self) -> &'static str {
        match self {
            Decision::Allow => "Allow",
            Decision::NoPeer => "No_Peer",
            Decision::OtherUser => "Other_User",
            Decision::Changed => "Changed",
            Decision::NoCode => "No_Code",
            Decision::BadSignature => "Bad_Signature",
            Decision::WrongIdentity => "Wrong_Identity",
            Decision::WrongSigner => "Wrong_Signer",
            Decision::NoRuntime => "No_Runtime",
            Decision::Debuggable => "Debuggable",
        }
    }
}

/// At connect, before anything is sent: may this peer be talked to at all?
pub fn peer_allowed(own_uid: u32, at_connect: Peer) -> Decision {
    if !at_connect.ok {
        return Decision::NoPeer;
    }
    if at_connect.euid != own_uid {
        return Decision::OtherUser;
    }
    Decision::Allow
}

/// Before acting on bytes read from a peer that passed peer_allowed: still the same process and
/// image?
pub fn peer_still(at_connect: Peer, now: Peer) -> Decision {
    if !now.ok {
        return Decision::NoPeer;
    }
    if now.pid != at_connect.pid || now.pidversion != at_connect.pidversion || now.euid != at_connect.euid {
        return Decision::Changed;
    }
    Decision::Allow
}

/// Our own signature (read once per process). ok false: unknown, every DR check fails closed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OwnSignature {
    pub ok: bool,
    pub mode: Mode,
    pub identifier: String,
    /// 40 lower-case hex digits: the leaf certificate's SHA-1 (not Adhoc)
    pub leaf_sha1: String,
    /// Developer_Id only
    pub team_id: String,
}

/// The mode, from what our own signature says. None: a signer we cannot describe.
pub fn mode_of_signature(adhoc: bool, leaf_sha1: &str, team_id: &str, apple_anchor: bool) -> Option<Mode> {
    if adhoc {
        return Some(Mode::Adhoc);
    }
    if !is_hex40(leaf_sha1) {
        return None;
    }
    if apple_anchor {
        return team_id_ok(team_id).then_some(Mode::DeveloperId);
    }
    Some(Mode::SelfSigned)
}

/// The requirement a peer's code must satisfy: one of ids, signed as we are. None when it cannot
/// be written (our signature unknown, no ids, or a character the requirement language could read
/// as syntax).
pub fn peer_requirement(own: &OwnSignature, ids: &[&str]) -> Option<String> {
    if !own.ok || ids.is_empty() {
        return None;
    }
    let mut b = String::new();
    if own.mode == Mode::DeveloperId {
        if !team_id_ok(&own.team_id) {
            return None;
        }
        b.push_str(&format!(r#"anchor apple generic and certificate leaf[subject.OU] = "{}" and "#, own.team_id));
    }
    if ids.len() > 1 {
        b.push('(');
    }
    for (i, id) in ids.iter().enumerate() {
        if !identifier_ok(id) {
            return None;
        }
        if i > 0 {
            b.push_str(" or ");
        }
        b.push_str(&format!(r#"identifier "{id}""#));
    }
    if ids.len() > 1 {
        b.push(')');
    }
    if own.mode == Mode::SelfSigned {
        if !is_hex40(&own.leaf_sha1) {
            return None;
        }
        b.push_str(&format!(r#" and certificate leaf = H"{}""#, own.leaf_sha1));
    }
    Some(b)
}

/// A peer's code as the Security framework saw it, by the audit token read at connect.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeCheck {
    /// there is code for the token (not: it exec'd since, or exited)
    pub found: bool,
    pub valid: bool,
    /// and it satisfies peer_requirement
    pub meets: bool,
    pub identifier: String,
    /// the kernel's code-signing status for that process (CS_*)
    pub flags: u32,
    /// CFBundleShortVersionString from its signed Info.plist ("" if none)
    pub version: String,
    /// the OSStatus of the check, for logs
    pub status: i32,
}

/// May this code talk to us? ids: the identifiers its role may have.
pub fn peer_code_allowed(own: &OwnSignature, ids: &[&str], got: &CodeCheck) -> Decision {
    if !own.ok || !got.found {
        return Decision::NoCode;
    }
    if !got.valid {
        return Decision::BadSignature;
    }
    if got.identifier.is_empty() || !ids.contains(&got.identifier.as_str()) {
        return Decision::WrongIdentity;
    }
    if !got.meets {
        return Decision::WrongSigner;
    }
    if own.mode == Mode::DeveloperId {
        if got.flags & CS_RUNTIME == 0 {
            return Decision::NoRuntime;
        }
        if got.flags & CS_GET_TASK_ALLOW != 0 {
            return Decision::Debuggable;
        }
    }
    Decision::Allow
}

fn identifier_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 255 && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-')
}

fn team_id_ok(s: &str) -> bool {
    s.len() == 10 && s.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

fn is_hex40(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// The window's check of the core before it sends a byte (window_sock.odin's core_peer_check):
/// this user, and the core's code. Ok: the peer that later reads are compared with.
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

/// How a peer changed, in words (link_log.odin's peer_change_text).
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

// ---- reading a peer ----

#[cfg(unix)]
pub type RawFd = std::os::fd::RawFd;
#[cfg(not(unix))]
pub type RawFd = i64;

#[cfg(unix)]
pub fn own_uid() -> u32 {
    // SAFETY: geteuid has no preconditions.
    unsafe { libc::geteuid() }
}
#[cfg(not(unix))]
pub fn own_uid() -> u32 {
    0
}

/// The peer of a connected Unix socket, now.
pub fn peer_read(fd: RawFd) -> Peer {
    peer_read_token(fd).0
}

#[cfg(target_os = "macos")]
pub fn peer_read_token(fd: RawFd) -> (Peer, AuditToken) {
    const SOL_LOCAL: libc::c_int = 0;
    const LOCAL_PEERTOKEN: libc::c_int = 0x006;
    let mut tok = AuditToken::default();
    let mut n = std::mem::size_of::<AuditToken>() as libc::socklen_t;
    // SAFETY: tok is a properly sized, writable buffer and n holds its size.
    let rc = unsafe { libc::getsockopt(fd, SOL_LOCAL, LOCAL_PEERTOKEN, (&mut tok as *mut AuditToken).cast(), &mut n) };
    if rc != 0 || n as usize != std::mem::size_of::<AuditToken>() {
        return (Peer::default(), AuditToken::default());
    }
    (Peer::of_token(&tok), tok)
}

#[cfg(target_os = "linux")]
pub fn peer_read_token(fd: RawFd) -> (Peer, AuditToken) {
    let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut n = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: cred is a properly sized, writable ucred and n holds its size.
    let rc = unsafe { libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_PEERCRED, (&mut cred as *mut libc::ucred).cast(), &mut n) };
    if rc != 0 || n as usize != std::mem::size_of::<libc::ucred>() || cred.pid <= 0 {
        return (Peer::default(), AuditToken::default());
    }
    let mut tok = AuditToken::default();
    tok.val[5] = cred.pid as u32;
    (Peer { ok: true, pid: cred.pid, pidversion: 0, euid: cred.uid }, tok)
}

/// No peer reads elsewhere (Windows' named pipes: W5's), so every check fails closed.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn peer_read_token(_fd: RawFd) -> (Peer, AuditToken) {
    (Peer::default(), AuditToken::default())
}

/// Linux has no code signing: the caller checked the same user first, and that is the check.
#[cfg(target_os = "linux")]
pub fn peer_dr_check(_tok: &AuditToken, _ids: &[&str]) -> (Decision, CodeCheck) {
    (Decision::Allow, CodeCheck::default())
}
#[cfg(target_os = "linux")]
pub fn own_signature() -> OwnSignature {
    OwnSignature::default()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn peer_dr_check(_tok: &AuditToken, _ids: &[&str]) -> (Decision, CodeCheck) {
    (Decision::NoCode, CodeCheck::default())
}
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn own_signature() -> OwnSignature {
    OwnSignature::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEAF: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn peer_rules() {
        let p = Peer { ok: true, pid: 10, pidversion: 3, euid: 501 };
        assert_eq!(peer_allowed(501, p), Decision::Allow);
        assert_eq!(peer_allowed(502, p), Decision::OtherUser);
        assert_eq!(peer_allowed(501, Peer::default()), Decision::NoPeer);
        assert_eq!(peer_still(p, p), Decision::Allow);
        assert_eq!(peer_still(p, Peer { pidversion: 4, ..p }), Decision::Changed); // an exec
        assert_eq!(peer_still(p, Peer { pid: 11, ..p }), Decision::Changed); // the fd went to a child
        assert_eq!(peer_still(p, Peer { euid: 0, ..p }), Decision::Changed);
        assert_eq!(peer_still(p, Peer::default()), Decision::NoPeer);
        let tok = AuditToken { val: [0, 501, 0, 0, 0, 10, 0, 3] };
        assert_eq!(Peer::of_token(&tok), p);
    }

    #[test]
    fn modes_and_requirements() {
        assert_eq!(mode_of_signature(true, "", "", false), Some(Mode::Adhoc));
        assert_eq!(mode_of_signature(false, LEAF, "", false), Some(Mode::SelfSigned));
        assert_eq!(mode_of_signature(false, LEAF, "ABCDE12345", true), Some(Mode::DeveloperId));
        assert_eq!(mode_of_signature(false, "nothex", "", false), None);
        assert_eq!(mode_of_signature(false, LEAF, "abc", true), None);

        let adhoc = OwnSignature { ok: true, mode: Mode::Adhoc, identifier: "dev.deckhand.app".into(), ..Default::default() };
        assert_eq!(peer_requirement(&adhoc, CORE_IDS).unwrap(), r#"identifier "dev.deckhand.core""#);
        assert_eq!(peer_requirement(&adhoc, WINDOW_IDS).unwrap(), r#"(identifier "dev.pi-desk.app" or identifier "dev.deckhand.app")"#);
        let selfs = OwnSignature { mode: Mode::SelfSigned, leaf_sha1: LEAF.into(), ..adhoc.clone() };
        assert_eq!(peer_requirement(&selfs, CORE_IDS).unwrap(), format!(r#"identifier "dev.deckhand.core" and certificate leaf = H"{LEAF}""#));
        let dev = OwnSignature { mode: Mode::DeveloperId, team_id: "ABCDE12345".into(), ..selfs.clone() };
        assert_eq!(peer_requirement(&dev, CORE_IDS).unwrap(), r#"anchor apple generic and certificate leaf[subject.OU] = "ABCDE12345" and identifier "dev.deckhand.core""#);
        // fails closed
        assert_eq!(peer_requirement(&OwnSignature::default(), CORE_IDS), None);
        assert_eq!(peer_requirement(&adhoc, &[]), None);
        assert_eq!(peer_requirement(&adhoc, &[r#"x" or anchor apple"#]), None);
        assert_eq!(peer_requirement(&OwnSignature { leaf_sha1: "x".into(), ..selfs }, CORE_IDS), None);
    }

    #[test]
    fn code_rules() {
        let own = OwnSignature { ok: true, mode: Mode::DeveloperId, team_id: "ABCDE12345".into(), ..Default::default() };
        let good = CodeCheck { found: true, valid: true, meets: true, identifier: "dev.deckhand.core".into(), flags: CS_RUNTIME, ..Default::default() };
        assert_eq!(peer_code_allowed(&own, CORE_IDS, &good), Decision::Allow);
        let rows = [
            (CodeCheck { found: false, ..good.clone() }, Decision::NoCode),
            (CodeCheck { valid: false, ..good.clone() }, Decision::BadSignature),
            (CodeCheck { identifier: "dev.deckhand.app".into(), ..good.clone() }, Decision::WrongIdentity),
            (CodeCheck { identifier: String::new(), ..good.clone() }, Decision::WrongIdentity),
            (CodeCheck { meets: false, ..good.clone() }, Decision::WrongSigner),
            (CodeCheck { flags: 0, ..good.clone() }, Decision::NoRuntime),
            (CodeCheck { flags: CS_RUNTIME | CS_GET_TASK_ALLOW, ..good.clone() }, Decision::Debuggable),
        ];
        for (got, want) in rows {
            assert_eq!(peer_code_allowed(&own, CORE_IDS, &got), want, "{got:?}");
        }
        assert_eq!(peer_code_allowed(&OwnSignature::default(), CORE_IDS, &good), Decision::NoCode);
        // the runtime flags are Developer ID's only
        let adhoc = OwnSignature { mode: Mode::Adhoc, ..own };
        assert_eq!(peer_code_allowed(&adhoc, CORE_IDS, &CodeCheck { flags: 0, ..good }), Decision::Allow);
    }

    // A socketpair's peer is this very process: same user, and the same image on a second read.
    #[cfg(unix)]
    #[test]
    fn reads_a_socketpair_peer() {
        use std::os::fd::AsRawFd;
        let (a, _b) = std::os::unix::net::UnixStream::pair().unwrap();
        let p = peer_read(a.as_raw_fd());
        assert!(p.ok);
        assert_eq!(p.pid, std::process::id() as i32);
        assert_eq!(peer_allowed(own_uid(), p), Decision::Allow);
        assert_eq!(peer_still(p, peer_read(a.as_raw_fd())), Decision::Allow);
    }

    // Our own test binary is linker-signed ad hoc: the check of a peer that is ourselves fails
    // for the core's identifier, and closed (never Allow), whatever our signature reads as.
    #[cfg(target_os = "macos")]
    #[test]
    fn dr_check_refuses_a_peer_that_is_not_the_core() {
        use std::os::fd::AsRawFd;
        let (a, _b) = std::os::unix::net::UnixStream::pair().unwrap();
        let (_, tok) = peer_read_token(a.as_raw_fd());
        let (d, _) = peer_dr_check(&tok, CORE_IDS);
        assert_ne!(d, Decision::Allow);
        assert!(core_peer_check(a.as_raw_fd()).is_err());
    }
}
