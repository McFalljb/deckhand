//! What a release is signed with, and what is checked before one is installed.
//!
//! A release file has a `.sig` beside it: three lines, `deckhand-update-sig v3`, `cdhash …` and
//! `signature …` (base64). The signature is Ed25519, over a [`Manifest`] that is never sent: whoever
//! checks writes it again from the file in hand. So a signature holds for one version, one file name and
//! one content. Installed apps read this format, so it can't change: a new one needs a new number.

mod archive;
mod key;
mod manifest;

pub use archive::{CoreArchive, Offer};
pub use key::{BadKey, PrivateKey, PublicKey, SIG_FILE_MAX};
pub use manifest::{Asset, BadCdHash, BadVersion, CdHash, Digest, Manifest, Target, Version, app_name, core_name, parse_core_name};

use std::fmt;

/// Why a release file is not taken. The text is for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The name is not a core archive's.
    Name,
    /// It is for this other system or processor.
    Target(Target),
    /// Its version, which is not newer than the one here.
    NotNewer(Version),
    /// The `.sig` file is not in the format above, or is another kind of file's.
    SigFile,
    /// The signature is not this key's for this version, name and content.
    Signature,
    /// Signed, but it holds something that is never unpacked: what, and where.
    Contents(String),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Name => f.write_str("this is not the name of a Deckhand core archive"),
            Refused::Target(target) => write!(f, "the archive is for {target}, not for this machine"),
            Refused::NotNewer(version) => write!(f, "the archive's version, {version}, is not newer than the one here"),
            Refused::SigFile => f.write_str("its signature file is not one Deckhand reads"),
            Refused::Signature => f.write_str("its signature is not valid"),
            Refused::Contents(what) => f.write_str(what),
        }
    }
}

impl std::error::Error for Refused {}
