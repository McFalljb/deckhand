//! Deckhand's own small JSON files. One that can't be read is never written over: the next save moves it aside
//! first, and one with single bad entries is copied aside. So is one with something that its type doesn't know, such as a
//! newer Deckhand's field: the save after it would lose that.

use std::{
    ffi::OsString,
    fmt,
    io::Write,
    marker::PhantomData,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{
    read::{ReadError, read_own},
    write::{Lasts, Moved, Sync, Temporary, WriteError, folder_of, if_it_can, make_folders, nonce, rename_new, sweep, sync, write_atomic},
};

/// A temporary file older than this belongs to no program that is still writing.
pub(crate) const LEFT_BEHIND: Duration = Duration::from_secs(60);

/// Why a file that is there gives no value.
#[derive(Debug)]
pub enum LoadError {
    Read(ReadError),
    NotJson(serde_json::Error),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(error) => error.fmt(f),
            Self::NotJson(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for LoadError {}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Aside {
    Nothing,
    Copy,
    Move,
}

/// A file that holds a `T`. It has been read once: only then can it be saved.
#[derive(Debug)]
pub struct JsonFile<T> {
    path: PathBuf,
    most: usize,
    lasts: Lasts,
    aside: Aside,
    holds: PhantomData<fn(T) -> T>,
}

impl<T: Serialize + DeserializeOwned> JsonFile<T> {
    /// Reads it, at most `most` bytes. `Ok(None)`: there is no such file. An error isn't the same: the caller
    /// must not go on as if there were none.
    pub fn open(path: &Path, most: usize, lasts: Lasts, now: SystemTime) -> (Self, Result<Option<T>, LoadError>) {
        sweep(path, now, LEFT_BEHIND);
        let mut file = Self { path: path.into(), most, lasts, aside: Aside::Nothing, holds: PhantomData };
        let loaded = match read_own(path, most) {
            Ok(None) => Ok(None),
            Ok(Some(text)) => serde_json::from_slice(&text).map_err(LoadError::NotJson).map(|value| {
                if !would_keep_all(&value, &text) {
                    file.aside = Aside::Copy;
                }
                Some(value)
            }),
            Err(error) => Err(LoadError::Read(error)),
        };
        if loaded.is_err() {
            file.aside = Aside::Move;
        }
        (file, loaded)
    }

    /// Something in it was left out because it couldn't be read: the next save keeps a copy.
    pub fn keep_a_copy(&mut self) {
        if self.aside == Aside::Nothing {
            self.aside = Aside::Copy;
        }
    }

    /// It was read, but is of no use, such as a key that is none: the next save moves it aside.
    pub fn move_aside(&mut self) {
        self.aside = Aside::Move;
    }

    /// Writes `value`, for the user alone, if it can be read again as [`JsonFile::open`] does. If the file that is there
    /// can't be kept first, nothing is written.
    pub fn save(&mut self, value: &T, now: SystemTime) -> Result<(), WriteError> {
        let mut text = serde_json::to_vec(value).map_err(std::io::Error::from)?;
        text.push(b'\n');
        if text.len() > self.most {
            return Err(WriteError::TooLarge);
        }
        serde_json::from_slice::<T>(&text).map_err(WriteError::Unreadable)?;
        make_folders(folder_of(&self.path), (self.lasts == Lasts::PowerCut).then_some(Sync::Given))?;
        self.set_aside(now)?;
        write_atomic(&self.path, &text, 0o600, self.lasts)
    }

    fn set_aside(&mut self, now: SystemTime) -> Result<(), WriteError> {
        if self.aside == Aside::Nothing || self.path.symlink_metadata().is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound) {
            self.aside = Aside::Nothing;
            return Ok(());
        }
        // (copied beside it under a name of its own, so both ways end with a rename that replaces nothing)
        let from = if self.aside == Aside::Move { self.path.clone() } else { self.copy()? };
        let seconds = now.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs();
        for n in 1..1000 {
            let mut name = OsString::from(&self.path);
            name.push(format!(".unreadable-{seconds}"));
            if n > 1 {
                name.push(format!("-{n}"));
            }
            match rename_new(&from, Path::new(&name)) {
                Moved::Done => {
                    self.aside = Aside::Nothing;
                    return Ok(());
                }
                Moved::Taken => {}
                Moved::Failed(error) => return Err(error.into()),
                Moved::OtherDisk | Moved::Unsupported => return Err(std::io::Error::from(std::io::ErrorKind::Unsupported).into()),
            }
        }
        Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists).into())
    }

    fn copy(&self) -> Result<PathBuf, WriteError> {
        let text = read_own(&self.path, self.most).map_err(std::io::Error::other)?.unwrap_or_default();
        let mut copy = Temporary::beside(&self.path, 0o600, "", &format!(".tmp-{}", nonce()))?;
        copy.file.write_all(&text)?;
        if self.lasts == Lasts::PowerCut {
            // (the save that follows waits for the disk, and says if it can't promise anything)
            if_it_can(sync(&copy.file, Sync::InOrder))?;
        }
        copy.keep = true;
        Ok(copy.path.clone())
    }
}

/// Whether `value`, written again, has all that is in `text`, which it was read from.
fn would_keep_all<T: Serialize>(value: &T, text: &[u8]) -> bool {
    matches!((serde_json::to_value(value), serde_json::from_slice(text)), (Ok(again), Ok(file)) if has_all(&again, &file))
}

fn has_all(again: &Value, file: &Value) -> bool {
    match (again, file) {
        // (a field that is left out when it is empty)
        (Value::Object(again), Value::Object(file)) => file.iter().all(|(key, value)| again.get(key).map_or(value.is_null(), |again| has_all(again, value))),
        (Value::Array(again), Value::Array(file)) => {
            // (a set is written in any order)
            let sorted = |list: &[Value]| {
                let mut list: Vec<String> = list.iter().map(Value::to_string).collect();
                list.sort();
                list
            };
            again.len() == file.len() && (again.iter().zip(file).all(|(again, file)| has_all(again, file)) || sorted(again) == sorted(file))
        }
        (Value::Number(again), Value::Number(file)) => again == file || again.as_f64() == file.as_f64(),
        _ => again == file,
    }
}

/// The entries of a list that can be read, and how many can't: one bad entry doesn't cost the others
/// ([`JsonFile::keep_a_copy`]).
pub fn good_entries<E: DeserializeOwned>(list: Vec<Value>) -> (Vec<E>, usize) {
    let all = list.len();
    let good: Vec<E> = list.into_iter().filter_map(|entry| serde_json::from_value(entry).ok()).collect();
    let bad = all - good.len();
    (good, bad)
}
