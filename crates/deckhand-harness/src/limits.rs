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
    /// Rules owned by the local user across all harnesses. (v1: `HARNESS_OVERLAY_MAX_COUNT`)
    USER_RULES_MAX: usize = 64, Wire Refuse;
    /// Rules owned by plugins, agents and scripts together.
    PLUGIN_RULES_MAX: usize = 64, Wire Refuse;
    /// Rules owned by any single plugin, agent or all scripts together. (v1: `HARNESS_OVERLAY_MAX_PER_MOD`)
    RULES_PER_OWNER_MAX: usize = 16, Wire Refuse;
    /// Status-mapping entries on one harness rule. (v1: `HARNESS_OVERLAY_RULES_MAX`)
    RULE_STATUS_MAX: usize = 16, Wire Refuse;
    /// Maximum length in bytes of a harness rule install or update command. (v1: `HARNESS_OVERLAY_CMD_MAX`)
    RULE_CMD_BYTES_MAX: usize = 512, Wire Refuse;
    /// Maximum length in bytes of a status rule pattern. (v1: `HARNESS_OVERLAY_MATCH_MAX`)
    RULE_PATTERN_BYTES_MAX: usize = 128, Wire Refuse;
}
