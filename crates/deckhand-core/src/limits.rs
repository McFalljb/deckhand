//! How much the domains here keep, and for how long they wait, and the engine's limits again. (A domain with a package of its own has a
//! `limits.rs` there.)

use std::time::Duration;

pub use deckhand_engine::limits::*;

deckhand_engine::limits! {
    /// Agents that work at once for one that no agent started for a result, those included that their own start, if they may.
    CHILDREN_MAX: usize = 16, Workers Refuse;
    /// Agents that ended and have no tab, for each agent that started some: it can go on with those.
    ENDED_AGENTS_KEPT_MAX: usize = 32, Wire DropOldest;
    /// What `agent.status` gives of a result, in bytes. All of a longer one is in the file that it names.
    RESULT_BYTES_MAX: usize = 256 << 10, Wire DropOldest;
    /// Documents that are saved and that nobody has open any more, with their history, in bytes. They are kept for a client that
    /// can still come back. One with text that isn't saved is never touched, and doesn't count.
    DOCS_LEFT_BYTES_MAX: usize = 64 << 20, Wire DropOldest;
    /// A text that isn't saved and that is still kept for after a crash, in bytes. (v1: `JOURNAL_DOC_MAX`)
    COPY_BYTES_MAX: usize = 8 << 20, Wire Refuse;
    /// All those copies together. None that somebody can still want makes room for another. (v1: `JOURNAL_TOTAL_MAX`)
    COPIES_BYTES_MAX: u64 = 64 << 20, Wire Refuse;
    /// Pieces of news that wait for one agent. With one more the oldest goes that owes it no answer, and one piece in its place says how many
    /// did. What the user or somebody else has answered, and what expects an answer, never goes: of those there are as many as
    /// `ASKS_PER_CALLER_MAX` and the limits of mail allow (16 unread for one agent, 64 open questions).
    NEWS_WAITING_MAX: usize = deckhand_protocol::news::WAITING_MAX, Wire DropOldest;
    /// Of what one task gave, in bytes, as long as a piece of news names it. Of more there is the beginning and the end.
    TASK_RESULT_BYTES_MAX: usize = 256 << 10, Wire DropOldest;
    /// Agents and tabs that one agent watches.
    WATCHES_MAX: usize = 20, Wire Refuse;
    /// Texts that wait until an agent in a terminal can take them. (v1: `CLAUDE_HELD_MAX`)
    HELD_TEXTS_MAX: usize = 8, Wire Refuse;
    /// Each of them, in bytes: with what stands around it, it goes to the holder in one piece. (v1: 64 KiB, `CLAUDE_PROMPT_MAX`)
    HELD_TEXT_BYTES_MAX: usize = (64 << 10) - 32, Wire Refuse;
    /// Changes in the ledger that were undone, or that later ones cover. With more the oldest goes, and what is kept to undo it.
    CHANGES_KEPT_MAX: usize = 500, Wire DropOldest;
    /// Changes that are the last ones of something. With more the oldest goes, too.
    LAST_CHANGES_MAX: usize = 512, Wire DropOldest;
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
    /// Entries of the bell.
    NOTICES_MAX: usize = 200, Wire DropOldest;

    /// Between two notices of the same plugin or the same agent, and between any two of scripts.
    NOTICE_POSTS_EVERY: Duration = Duration::from_secs(5), Wait Refuse;
    /// For a `wait` and a question to the user that say no time of their own, and the longest that they can: the user can be away for days.
    FOR_USER_MAX: Duration = Duration::from_secs(deckhand_protocol::catalogue::FOR_USER as u64), Wait GiveUp;
    /// For a result that was still being read when its agent ended, before that counts as failed.
    RESULT_WAIT: Duration = Duration::from_secs(5), Wait GiveUp;
    /// A copy whose file is gone, from its folder that is still there. (v1: `JOURNAL_RETENTION`)
    COPY_WAIT: Duration = Duration::from_secs(14 * 24 * 60 * 60), Wait GiveUp;
    /// For a change of files, from its first look to its end or all the way back. Each of its jobs has a time of its own.
    CHANGE_WAIT: Duration = Duration::from_secs(10 * 60), Wait GiveUp;
    /// After a change couldn't go back, or its folder couldn't go, before the core tries that again by itself.
    BACK_AGAIN: Duration = Duration::from_secs(60), Wait GiveUp;
}
