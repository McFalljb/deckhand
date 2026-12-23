//! Who may talk to whom. Every program of Deckhand checks who is at the other end of a socket before it says or
//! believes anything. First: is it this user? Then, where it matters: is it Deckhand's own code, signed as we are?
//!
//! - [`kernel`]: what the kernel says of a peer. Safe at any time, also after a fork.
//! - [`secframework`]: the whole signature, from macOS's Security framework. It talks to other processes, which hangs or
//!   crashes in a process that was forked and hasn't run another program. So it can't be called without a
//!   [`secframework::NotForked`], and such a process gets none.
//!
//! What a peer's code must have follows from our own signature:
//!
//! | ours | the peer's |
//! |---|---|
//! | ad hoc (built from source) | the expected identifier |
//! | "Deckhand Self-Signed" | the identifier, and our certificate |
//! | a Developer ID | the identifier, Apple's anchor, our Team ID, the hardened runtime, and no debugger allowed |
//!
//! The first two guard against accidents: another user, a stale socket, a wrong program. They don't stop somebody who
//! runs code as this user, who can sign with the same certificate or load code into our program. Linux has no
//! signatures, so there this user's processes are trusted.

pub mod kernel;
pub mod secframework;
mod window;

pub use kernel::{AuditToken, Peer, RawFd, own_uid, peer_allowed, peer_read, peer_read_token, peer_still};
pub use window::{core_peer_check, peer_change_text, peer_dr_check};

/// The window's signing identifiers.
pub const WINDOW_IDS: &[&str] = &["dev.deckhand.app"];
/// The core's and the holder's.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    /// it couldn't be read
    NoPeer,
    OtherUser,
    /// not the process, or the program, that it was
    Changed,
    /// the holder's pid, but still its old program
    NotExec,
    /// no code for that process: it ended, or runs another program by now. Or ours is unknown
    NoCode,
    BadSignature,
    /// not the expected identifier
    WrongIdentity,
    /// the identifier, but not signed as we are
    WrongSigner,
    /// a Developer ID without the hardened runtime
    NoRuntime,
    /// a Developer ID that lets a debugger in
    Debuggable,
}

impl Decision {
    /// Its name in messages and logs: "(Wrong_Identity)".
    pub fn odin_name(self) -> &'static str {
        match self {
            Decision::Allow => "Allow",
            Decision::NoPeer => "No_Peer",
            Decision::OtherUser => "Other_User",
            Decision::Changed => "Changed",
            Decision::NotExec => "Not_Exec",
            Decision::NoCode => "No_Code",
            Decision::BadSignature => "Bad_Signature",
            Decision::WrongIdentity => "Wrong_Identity",
            Decision::WrongSigner => "Wrong_Signer",
            Decision::NoRuntime => "No_Runtime",
            Decision::Debuggable => "Debuggable",
        }
    }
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
