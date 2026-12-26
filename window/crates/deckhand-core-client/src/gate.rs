//! Whether this window may begin, before it does anything at all: before it asks a login shell, makes a folder, writes a guide,
//! reads the user's panels or starts a core. Another Deckhand's data can be here, with sessions that still run.
//!
//! **Nothing of this window's is written or started without a [`Checked`],** and only [`check`] makes one. Whoever needs the
//! folders has them from it. They are found once, before the first check ([`crate::paths::folders`]), and never looked for again:
//! the answer to *where* can change when an old Deckhand ends.

use std::path::Path;

use deckhand_os::places::Folders;
use deckhand_protocol::earlier::Earlier;
use deckhand_protocol::text::SomeLine;

/// The folders that this window works in, and that it may.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked(Folders);

impl Checked {
    pub fn data(&self) -> &Path {
        &self.0.data
    }
    pub fn run(&self) -> &Path {
        &self.0.run
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Gate {
    Open(Checked),
    /// The user has to say yes first, to what this shows them. After that the same folders are checked again.
    Asks(Vec<SomeLine>),
    /// It isn't known, and why. **That is no new home:** nothing may begin.
    Shut(String),
}

/// What there is in these folders, found out without changing anything.
pub trait Look {
    fn look(&self, at: &Folders) -> Result<Earlier, String>;
}

/// Makes nothing and starts nothing but `look`.
pub fn check(at: &Folders, look: &dyn Look) -> Gate {
    match look.look(at) {
        Ok(Earlier::Nothing(_)) => Gate::Open(Checked(at.clone())),
        Ok(Earlier::This(shows)) => Gate::Asks(shows),
        Err(why) => Gate::Shut(why),
    }
}
