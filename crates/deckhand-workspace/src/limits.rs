//! How many checkouts, folders and trees are kept, and the engine's limits again.

#[allow(unused_imports, reason = "the same paths as in every package of the core")]
pub use deckhand_engine::limits::*;

deckhand_engine::limits! {
    /// Trash receipts kept only in this core.
    RESTORE_MAX: usize = 200, Wire DropOldest;
    /// Checkouts of one repository that are shown. (v1: `WT_MAX`)
    CHECKOUTS_MAX: usize = 32, Wire DropOldest;
    /// Folders that were opened by themselves, for the list of the last ones. (v1: `RECENT_FOLDERS_MAX`)
    RECENT_FOLDERS_MAX: usize = 12, Wire DropOldest;
    /// Projects whose Files tree shows another checkout, for one viewer. (v1: `FILES_ROOTS_MAX`)
    TREE_ROOTS_MAX: usize = 32, Wire DropOldest;
    /// Folders that are open in one tree. (v1: `FILES_EXPANDED_MAX`)
    FOLDERS_OPEN_MAX: usize = 256, Wire DropOldest;
}
