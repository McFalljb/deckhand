//! How many texts wait for an agent, and how long they can be, what flags and accounts there can be, and the engine's limits again.

pub use deckhand_engine::limits::*;

deckhand_engine::limits! {
    /// Texts that wait until an agent in a terminal can take them. (v1: `CLAUDE_HELD_MAX`)
    HELD_TEXTS_MAX: usize = 8, Wire Refuse;
    /// Each of them, in bytes: with what stands around it, it goes to the holder in one piece. (v1: 64 KiB, `CLAUDE_PROMPT_MAX`)
    HELD_TEXT_BYTES_MAX: usize = (64 << 10) - 32, Wire Refuse;
    /// The words of all flags that one start gets, those among them that the user saved.
    FLAG_WORDS_MAX: usize = 16, Wire Refuse;
    /// Each of these, in bytes.
    FLAG_BYTES_MAX: usize = 1 << 10, Wire Refuse;
    /// All of them together, in bytes.
    FLAGS_BYTES_MAX: usize = 4 << 10, Wire Refuse;
    /// Accounts of one harness.
    ACCOUNTS_MAX: usize = 64, Wire Refuse;
    /// Of these, how many Deckhand finds by itself.
    ACCOUNTS_FOUND_MAX: usize = 32, Wire Refuse;
    /// What an account is called, in signs.
    ACCOUNT_NAME_CHARS_MAX: usize = 40, Wire Refuse;
}
