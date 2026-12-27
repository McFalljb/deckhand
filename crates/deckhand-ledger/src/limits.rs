//! How many changes are kept, how large one can be, and for how long it waits, and the engine's limits again.

use std::time::Duration;

#[allow(unused_imports, reason = "the same paths as in every package of the core")]
pub use deckhand_engine::limits::*;

deckhand_engine::limits! {
    /// Changes in the ledger that were undone, or that later ones cover. With more the oldest goes, and what is kept to undo it.
    CHANGES_KEPT_MAX: usize = 500, Wire DropOldest;
    /// Changes that are the last ones of something. With more the oldest goes, too.
    LAST_CHANGES_MAX: usize = 512, Wire DropOldest;
    /// Files, lines and folders that one change is about.
    PARTS_MAX: usize = 64, Wire Refuse;
    /// A text that a change replaces, in bytes: it is kept, to put it back.
    KEPT_TEXT_BYTES_MAX: usize = 4 << 20, Wire Refuse;
    /// A file that is read to tell whether it was changed, in bytes.
    HASHED_FILE_BYTES_MAX: usize = 16 << 20, Wire Refuse;
    /// The same for all files of a folder.
    FOLDER_BYTES_MAX: usize = 32 << 20, Wire Refuse;
    /// Files and folders in such a folder.
    FOLDER_ENTRIES_MAX: usize = 2_048, Wire Refuse;
    /// Folders within folders in it.
    FOLDER_DEPTH_MAX: usize = 16, Wire Refuse;

    /// For a change of files, from its first look to its end or all the way back. Each of its jobs has a time of its own.
    CHANGE_WAIT: Duration = Duration::from_secs(10 * 60), Wait GiveUp;
    /// After a change couldn't go back, or its folder couldn't go, before the core tries that again by itself.
    BACK_AGAIN: Duration = Duration::from_secs(60), Wait GiveUp;
}
