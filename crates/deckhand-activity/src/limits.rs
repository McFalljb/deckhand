//! How many agents that ended, pieces of news and notices are kept, and for how long somebody waits, and the engine's limits again.

pub use deckhand_engine::limits::*;
use std::time::Duration;

deckhand_engine::limits! {
    /// Agents that ended and have no tab, for each agent that started some: it can go on with those.
    ENDED_AGENTS_KEPT_MAX: usize = 32, Wire DropOldest;
    /// What `agent.status` gives of a result, in bytes. All of a longer one is in the file that it names.
    RESULT_BYTES_MAX: usize = 256 << 10, Wire DropOldest;
    /// Pieces of news that wait for one agent. With one more the oldest goes that owes it no answer, and one piece in its place says how many
    /// did. What the user or somebody else has answered, and what expects an answer, never goes: of those there are as many as
    /// `ASKS_PER_CALLER_MAX` and the limits of mail allow (16 unread for one agent, 64 open questions).
    NEWS_WAITING_MAX: usize = deckhand_protocol::news::WAITING_MAX, Wire DropOldest;
    /// Of what one task gave, in bytes, as long as a piece of news names it. Of more there is the beginning and the end.
    TASK_RESULT_BYTES_MAX: usize = 256 << 10, Wire DropOldest;
    /// Agents and tabs that one agent watches.
    WATCHES_MAX: usize = 20, Wire Refuse;
    /// Entries of the bell.
    NOTICES_MAX: usize = 200, Wire DropOldest;

    /// Between two notices of the same plugin or the same agent, and between any two of scripts.
    NOTICE_POSTS_EVERY: Duration = Duration::from_secs(5), Wait Refuse;
    /// For a `wait` and a question to the user that say no time of their own, and the longest that they can: the user can be away for days.
    FOR_USER_MAX: Duration = Duration::from_secs(deckhand_protocol::catalogue::FOR_USER as u64), Wait GiveUp;
    /// For a result that was still being read when its agent ended, before that counts as failed.
    RESULT_WAIT: Duration = Duration::from_secs(5), Wait GiveUp;
}
