//! How many notes are kept and changed, and the engine's limits again.

#[allow(unused_imports, reason = "the same paths as in every package of the core")]
pub use deckhand_engine::limits::*;

deckhand_engine::limits! {
    /// Notes, whoever's they are.
    NOTES_MAX: usize = 10_000, Wire Refuse;
    /// Of these one owner's, for a new one is compared with all of theirs.
    NOTES_OF_ONE_MAX: usize = 2_000, Wire Refuse;
    /// What the pinned notes take that one agent gets at its start, in characters. The rest of the 6,000 is for its project's timeline
    /// and the last chats.
    PINNED_CHARS_MAX: usize = 2_600, Wire Refuse;
    /// How often all agents together change notes within a day, on two of the levels.
    NOTES_A_DAY_STRICT: usize = 50, Wire Refuse;
    NOTES_A_DAY_BALANCED: usize = 200, Wire Refuse;
    /// A page of what somebody opens, and the rows that a query tells, in bytes.
    PAGE_BYTES_MAX: usize = 32 << 10, Wire Wait;
    /// Entries of one timeline: 68 years at 40 a day.
    ENTRIES_MAX: u32 = 1_000_000, Wire Refuse;
    /// How many of them agents add within a day: on *Strict*, and on the other two levels.
    ENTRIES_A_DAY_STRICT: u32 = 50, Wire Refuse;
    ENTRIES_A_DAY: u32 = 200, Wire Refuse;
}
