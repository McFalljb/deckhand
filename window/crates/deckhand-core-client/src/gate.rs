//! Whether this window may begin, before it does anything at all: before it asks a login shell, makes a folder, writes a guide,
//! reads the user's panels or starts a core. Another Deckhand's data can be here, with sessions that still run.
//!
//! **Nothing of this window's is written or started without a [`Checked`],** and only [`check`] makes one. Whoever needs the
//! folders has them from it, and never looks for them again: the answer to *where* can change when an old Deckhand ends.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::env::Env;
use crate::paths::{data_dir, run_dir};

/// The folders that this window works in, and that it may.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    data: PathBuf,
    run: PathBuf,
}

impl Checked {
    pub fn data(&self) -> &Path {
        &self.data
    }
    pub fn run(&self) -> &Path {
        &self.run
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Gate {
    Open(Checked),
    /// The user has to say yes first, to what this shows them. After that it is checked again.
    Asks(Value),
    /// It isn't known, and why. **That is no new home:** nothing may begin.
    Shut(String),
}

/// What there is in these folders, found out without changing anything.
pub trait Look {
    fn look(&self, data: &Path, run: &Path) -> Result<Found, String>;
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// Nothing of an earlier Deckhand's, or the user has said what is to become of it.
    Ours,
    /// What the user is to be shown.
    Earlier(Value),
}

/// Makes nothing and starts nothing but `look`.
pub fn check(env: &Env, look: &dyn Look) -> Gate {
    let Some(data) = data_dir(env).filter(|data| data.is_absolute()) else { return Gate::Shut("This account has no home folder where Deckhand could keep its data.".into()) };
    let run = run_dir(env, &data);
    match look.look(&data, &run) {
        Ok(Found::Ours) => Gate::Open(Checked { data, run }),
        Ok(Found::Earlier(shows)) => Gate::Asks(shows),
        Err(why) => Gate::Shut(why),
    }
}
