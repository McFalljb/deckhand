//! `antigravity/accounts.json`: the user's Antigravity accounts, which Deckhand and Pi's extension both change
//! (`integrations/pi/lib/agy-accounts.ts`). There is no secret in it.
//!
//! Each reads it again when it has the lock and keeps what it doesn't know, so no change of the other one is lost.

use crate::{
    json_file::LEFT_BEHIND,
    lock::{self, Lock, LockError},
    read::{ReadError, read_own},
    write::{self, Lasts, Sync, WriteError, folder_of, make_folders, sweep_beside, write_atomic},
};
use serde_json::{Map, Value};
use std::{fmt, io, os::unix::fs::MetadataExt, os::unix::fs::PermissionsExt, path::Path, time::SystemTime};

const ABOUT: &str = "Deckhand's Antigravity accounts (pi tabs and Deckhand's Settings). No secrets: API keys are in pi's credential store.";

#[derive(Debug)]
pub enum AccountsError {
    /// Pi is changing it now. Try again in a moment.
    Lock(LockError),
    Read(ReadError),
    /// The user has to repair it: nothing is written over it.
    NotAnObject,
    Write(WriteError),
}

impl fmt::Display for AccountsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Lock(error) => error.fmt(f),
            Self::Read(error) => error.fmt(f),
            Self::NotAnObject => f.write_str("it isn't a JSON object: repair it or remove it"),
            Self::Write(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for AccountsError {}

/// What is in the file, at most `most` bytes. Nothing, if there is none.
pub fn read(file: &Path, most: usize) -> Result<Map<String, Value>, AccountsError> {
    let text = read_own(file, most).map_err(AccountsError::Read)?.unwrap_or_default();
    if text.trim_ascii().is_empty() {
        return Ok(Map::new());
    }
    serde_json::from_slice(&text).map_err(|_| AccountsError::NotAnObject)
}

/// Lets `change` change what is in the file now, and writes it if that says so and it is at most `most` bytes. It
/// never waits: while Pi has the lock it is an error, and `change` hasn't run.
pub fn update(file: &Path, most: usize, now: SystemTime, change: impl FnOnce(&mut Map<String, Value>) -> bool) -> Result<(), AccountsError> {
    let folder = folder_of(file);
    make_folders(folder, Some(Sync::Given)).and_then(|()| make_private(folder)).map_err(|error| AccountsError::Write(error.into()))?;
    let mut name = file.as_os_str().to_owned();
    name.push(".lock");
    let lock = Lock::take(Path::new(&name), now).map_err(AccountsError::Lock)?;
    // what killed programs left: of a write, Pi's of one, and of taking the lock
    let is_litter = |end: &str| {
        let (of_pi, of_the_lock) = (end.strip_prefix(".tmp-"), end.strip_prefix(".lock"));
        write::is_litter(end) || of_pi.is_some_and(lock::is_of_a_process) || of_the_lock.is_some_and(lock::is_litter)
    };
    sweep_beside(file, now, LEFT_BEHIND, is_litter);
    let mut accounts = read(file, most)?;
    if !change(&mut accounts) {
        return Ok(());
    }
    accounts.entry("about").or_insert_with(|| ABOUT.into());
    let mut text = serde_json::to_vec_pretty(&accounts).map_err(|error| AccountsError::Write(io::Error::from(error).into()))?;
    text.push(b'\n');
    if text.len() > most {
        return Err(AccountsError::Write(WriteError::TooLarge));
    }
    serde_json::from_slice::<Map<String, Value>>(&text).map_err(|error| AccountsError::Write(WriteError::Unreadable(error)))?;
    if !lock.is_held() {
        return Err(AccountsError::Lock(LockError::Held(None)));
    }
    write_atomic(file, &text, 0o600, Lasts::PowerCut).map_err(AccountsError::Write)
}

/// The profiles beside the file have sign-ins in them, and an older version made this folder readable for all.
fn make_private(folder: &Path) -> io::Result<()> {
    let about = folder.symlink_metadata()?;
    if about.is_dir() && about.uid() == rustix::process::geteuid().as_raw() && about.mode() & 0o077 != 0 {
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}
