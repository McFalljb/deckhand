//! How much is kept of documents that nobody has open, and of texts that aren't saved, and the engine's limits again.

use std::time::Duration;

#[allow(unused_imports, reason = "the same paths as in every package of the core")]
pub use deckhand_engine::limits::*;

deckhand_engine::limits! {
    /// Documents that are saved and that nobody has open any more, with their history, in bytes. They are kept for a client that
    /// can still come back. One with text that isn't saved is never touched, and doesn't count.
    DOCS_LEFT_BYTES_MAX: usize = 64 << 20, Wire DropOldest;
    /// A text that isn't saved and that is still kept for after a crash, in bytes. (v1: `JOURNAL_DOC_MAX`)
    COPY_BYTES_MAX: usize = 8 << 20, Wire Refuse;
    /// All those copies together. None that somebody can still want makes room for another. (v1: `JOURNAL_TOTAL_MAX`)
    COPIES_BYTES_MAX: u64 = 64 << 20, Wire Refuse;

    /// A copy whose file is gone, from its folder that is still there. (v1: `JOURNAL_RETENTION`)
    COPY_WAIT: Duration = Duration::from_secs(14 * 24 * 60 * 60), Wait GiveUp;
}
