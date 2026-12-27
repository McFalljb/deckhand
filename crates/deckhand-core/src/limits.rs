//! How much the domains here keep, and for how long they wait, and the engine's limits again. (A domain with a package of its own has a
//! `limits.rs` there.)

pub use deckhand_engine::limits::*;

deckhand_engine::limits! {
    /// Agents that work at once for one that no agent started for a result, those included that their own start, if they may.
    CHILDREN_MAX: usize = 16, Workers Refuse;
    /// Texts that wait until an agent in a terminal can take them. (v1: `CLAUDE_HELD_MAX`)
    HELD_TEXTS_MAX: usize = 8, Wire Refuse;
    /// Each of them, in bytes: with what stands around it, it goes to the holder in one piece. (v1: 64 KiB, `CLAUDE_PROMPT_MAX`)
    HELD_TEXT_BYTES_MAX: usize = (64 << 10) - 32, Wire Refuse;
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
}
