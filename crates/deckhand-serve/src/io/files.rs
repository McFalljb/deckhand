//! The user's files, as a worker reads and saves them ([`Outside`](deckhand_core::engine::io::Outside)).

use std::io;

use deckhand_core::{engine::io::Save, model::place::Place};
use deckhand_files::{
    credentials::Credentials,
    read::{Links, Of, Over, ReadError, open},
    save::{self, Saved, Why},
};
use deckhand_protocol::{
    command::files::{DiskHas, DiskHasNothing, OnDisk},
    error::{ErrorCode, Refusal},
    limits::DOC_BYTES_MAX,
    text::Sha256,
};

/// What a new file may be, before the user's own mask takes from it.
const NEW: u32 = 0o666;

/// All of a file, or why not. A link is followed, and what it leads to is asked whether it is a sign-in.
pub fn read(from: &Place, most: usize, credentials: &Credentials) -> Result<Vec<u8>, Refusal> {
    let read = open(from.path(), Links::Follow, Of::Anyone(credentials)).and_then(|mut file| file.read(most, Over::Refuse));
    read.map(|contents| contents.bytes).map_err(|why| {
        let code = match &why {
            ReadError::Missing => ErrorCode::NotFound,
            ReadError::Credential => ErrorCode::CredentialsFile,
            ReadError::TooLarge => ErrorCode::TooLarge,
            ReadError::Changed => ErrorCode::Busy,
            ReadError::Link | ReadError::NotAFile => ErrorCode::NotReadable,
            ReadError::NotOurs | ReadError::HardLinked | ReadError::Elsewhere | ReadError::Io(_) => ErrorCode::NoAccess,
        };
        Refusal::new(code, format!("{} can't be read: {why}.", from.name()))
    })
}

/// Puts the text there, if what is there is what it is to replace. What really became of it, whatever that is.
pub fn save(save: &Save, credentials: &Credentials) -> Saved {
    let failed = |why: ReadError| Saved::Untouched(Why::Failed(io::Error::other(why.to_string())));
    let most = DOC_BYTES_MAX as usize;
    let found = match save::look(save.to.path(), credentials, most) {
        Ok(found) => found,
        Err(ReadError::Changed) => return Saved::Untouched(Why::Changed),
        Err(ReadError::TooLarge) => return Saved::Untouched(Why::TooLarge),
        Err(ReadError::Io(why)) => return Saved::Untouched(Why::Failed(why)),
        Err(why) => return failed(why),
    };
    let there = found.hash().map_or(OnDisk::Nothing(DiskHasNothing {}), |hash| OnDisk::File(DiskHas { hash: Sha256(hash) }));
    if there != save.instead_of {
        return Saved::Untouched(Why::Changed);
    }
    save::save(found, &save.text, NEW)
}
