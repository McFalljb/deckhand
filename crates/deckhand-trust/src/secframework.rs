//! Checks of whole signatures. On macOS they ask the Security framework, which talks to other processes over XPC and
//! must never be used in a process that was forked and hasn't run another program since. Hence [`NotForked`].
//!
//! Each of these can leave threads of the framework behind for many seconds, and a process with a second thread mustn't
//! fork. So the holder has them asked by a program that it starts: a token names a process for anybody who has it.

use std::marker::PhantomData;
use std::path::Path;

use crate::kernel::{AuditToken, CodeIdentity};
use crate::{CodeCheck, Decision, OwnSignature};

#[cfg(target_os = "macos")]
mod darwin;
#[cfg(target_os = "macos")]
use darwin as system;

/// The proof that this process may use the Security framework. A forked process can't make one: the kernel knows that
/// it hasn't run another program since. It shouldn't bring one along: it is neither `Send` nor `Sync`, and what goes
/// through a fork (`deckhand_os::process::fork`) has to be `Send`. And one that it has all the same, because everything
/// was copied, names another process: each use looks at that, and then refuses.
#[derive(Debug)]
pub struct NotForked {
    process: u32,
    stays_here: PhantomData<*const ()>,
}

impl NotForked {
    pub fn proof() -> Option<Self> {
        system::may_ask().then(|| Self { process: std::process::id(), stays_here: PhantomData })
    }
    fn holds(&self) -> bool {
        self.process == std::process::id()
    }
}

/// Our own signature, and from it what a peer's must be. Read once.
pub fn own_signature(proof: &NotForked) -> OwnSignature {
    if proof.holds() { system::own_signature() } else { OwnSignature::default() }
}

/// Whether the process the token names runs the code of one of `ids`, signed as we are. The token must have been read
/// from the socket before a byte was; a program that was replaced since is found out by it. The user is checked
/// before this ([`crate::kernel::peer_allowed`]), and on Linux that was all.
pub fn check_peer(proof: &NotForked, tok: &AuditToken, ids: &[&str]) -> (Decision, CodeCheck) {
    if proof.holds() { system::check_peer(tok, ids) } else { (Decision::NoCode, CodeCheck::default()) }
}

/// The code in a file, or in a bundle. It finds a wrong file early; the file can still change before it runs, so what
/// runs then is asked for with [`crate::kernel::code_of_peer`].
pub fn code_of_file(proof: &NotForked, path: &Path) -> Option<CodeIdentity> {
    if proof.holds() { system::code_of_file(path) } else { None }
}

/// Whether a file, or a bundle with all that is in it, is the code of one of `ids`, signed as we are. For what is about to
/// be installed or started. Linux has no signatures: there it is a program of this user's ([`crate::kernel::image_allowed`]).
pub fn check_file(proof: &NotForked, path: &Path, ids: &[&str]) -> Decision {
    if proof.holds() { system::check_file(path, ids) } else { Decision::NoCode }
}

#[cfg(target_os = "linux")]
mod system {
    use std::path::Path;

    pub use super::super::kernel::code_of_file;
    use crate::kernel::{code_of_self, image_allowed};

    use super::{AuditToken, CodeCheck, Decision, OwnSignature};

    /// There is no such framework, so nothing that a forked process couldn't use.
    pub fn may_ask() -> bool {
        true
    }
    pub fn own_signature() -> OwnSignature {
        OwnSignature::default()
    }
    pub fn check_peer(_tok: &AuditToken, _ids: &[&str]) -> (Decision, CodeCheck) {
        (Decision::Allow, CodeCheck::default())
    }
    pub fn check_file(path: &Path, _ids: &[&str]) -> Decision {
        image_allowed(code_of_self().as_ref(), code_of_file(path).as_ref())
    }
}

/// Nothing can be asked elsewhere, so nobody passes.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod system {
    use super::{AuditToken, CodeCheck, CodeIdentity, Decision, OwnSignature, Path};

    pub fn may_ask() -> bool {
        false
    }
    pub fn own_signature() -> OwnSignature {
        OwnSignature::default()
    }
    pub fn check_peer(_tok: &AuditToken, _ids: &[&str]) -> (Decision, CodeCheck) {
        (Decision::NoCode, CodeCheck::default())
    }
    pub fn code_of_file(_path: &Path) -> Option<CodeIdentity> {
        None
    }
    pub fn check_file(_path: &Path, _ids: &[&str]) -> Decision {
        Decision::NoCode
    }
}
