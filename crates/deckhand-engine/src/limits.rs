//! Every operational limit, what happens when it is full, and the two wires' limits again.
//!
//! None of these is about how much a person may have: sessions, tabs, projects and machines have no limit, and long lists
//! are paged.

use std::time::Duration;

pub use deckhand_holder_wire::limits as holder;
pub use deckhand_protocol::limits as client;

use crate::engine::io::Pool;

/// What a limit is about, and so whether it could ever be a setting (docs/plans/rust-core-rewrite.md §3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// Security, memory and backpressure: fixed.
    Wire,
    Workers,
    /// A time.
    Wait,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhenFull {
    /// Whoever asks is told so, with a code.
    Refuse,
    /// It isn't read on until there is room: that link only.
    StopReading,
    /// What is newer takes the place of what waits.
    Replace,
    /// It is done later.
    Wait,
    /// The oldest goes, and whoever asks for it is told that it did.
    DropOldest,
    DropLink,
    /// What waits is over, and the one who asked is told.
    GiveUp,
}
#[derive(Debug, Clone, Copy)]
pub struct Limit {
    pub name: &'static str,
    pub class: Class,
    pub when_full: WhenFull,
    pub about: &'static str,
}

macro_rules! limits {
    ($( $(#[doc = $about:literal])* $name:ident: $t:ty = $value:expr, $class:ident $full:ident; )*) => {
        $( $(#[doc = $about])* pub const $name: $t = $value; )*
        /// Which limit. Every test that shows one full is named beside it, in `engine::proofs::limits`.
        #[cfg(any(test, feature = "testing"))]
        #[allow(non_camel_case_types, reason = "the names of the limits")]
        pub enum Which { $($name),* }
        pub const ALL: &[Limit] = &[$( Limit { name: stringify!($name), class: Class::$class, when_full: WhenFull::$full, about: concat!($($about),*) } ),*];
    };
}
limits! {
    /// Links at once, those included that haven't said hello.
    LINKS_MAX: usize = 512, Wire Refuse;
    /// Messages of one link that the core hasn't looked at yet. What the read that fills it brought still goes in.
    INBOX_MESSAGES_MAX: usize = 256, Wire StopReading;
    /// The same in bytes. One message always fits.
    INBOX_BYTES_MAX: usize = client::FRAME_BYTES_MAX as usize, Wire StopReading;
    /// Changes of the views that wait for one link, in bytes. One always fits.
    OUTBOX_VIEW_BYTES_MAX: usize = 4 << 20, Wire Replace;
    /// Everything else that waits for one link, in bytes. The message that fills it still goes.
    OUTBOX_BYTES_MAX: usize = 32 << 20, Wire DropLink;
    /// What terminals show, and waits for one link, in bytes. The frame that fills it still goes, however large its picture is:
    /// so there are never more than this and one frame. The rest waits in the core, where a picture can take its place.
    OUTBOX_FRAMES_BYTES_MAX: usize = 128 << 10, Wire Wait;
    /// Output that a terminal hasn't read, since reading it takes long, in bytes. The oldest goes, and the terminal says so.
    OUTPUT_WAITS_MAX: usize = 1 << 20, Wire DropOldest;
    /// Output of a terminal that a viewer was sent and hasn't said that it took, in bytes. The rest waits until it has.
    VIEWER_CREDIT: usize = 256 << 10, Wire Wait;
    /// Output that a viewer lacks, in bytes. If it is more, it gets a picture instead.
    VIEWER_BEHIND_MAX: usize = 4 << 20, Wire Replace;
    /// A terminal's last output that is kept for a viewer that comes back, in bytes. If that isn't enough, it gets a picture.
    OUTPUT_KEPT_MAX: usize = 256 << 10, Wire DropOldest;
    /// A terminal's picture for a browser, in bytes. What has scrolled away gives way, and never what can be seen.
    PICTURE_FOR_BROWSER_MAX: usize = 256 << 10, Wire DropOldest;
    /// The same for another machine. Neither gets a larger one, also if what can be seen now is more: then there is none.
    PICTURE_FOR_MACHINE_MAX: usize = 2 << 20, Wire DropOldest;
    /// The same for this machine's window: one frame has room for it.
    PICTURE_FOR_WINDOW_MAX: usize = client::FRAME_BYTES_MAX as usize - 17, Wire DropOldest;
    /// What is typed for a program that doesn't read it, in bytes. A piece for which there is no room is dropped, and whoever
    /// typed it is told.
    INPUT_WAITS_MAX: usize = 8 << 20, Wire Refuse;
    /// What the holder is told of that before the program has taken what was before it, in bytes: less than the holder has room
    /// for.
    INPUT_AHEAD_MAX: usize = 256 << 10, Wire Wait;
    /// Viewers of one terminal of which it is remembered how much of their typing was taken, so that they can come back. With
    /// more, those that have been away for longest are forgotten: they begin anew. One that is there doesn't go.
    TYPISTS_MAX: usize = 64, Wire DropOldest;
    /// Requests of one client that wait for something, questions to the user among them.
    PENDING_PER_CLIENT_MAX: usize = 64, Wire Refuse;
    /// Questions to the user that one caller has open, unless it is the user.
    ASKS_PER_CALLER_MAX: usize = 12, Wire Refuse;
    /// Answers kept for a client until it says that it has them, in number.
    ANSWERS_KEPT_MAX: usize = 256, Wire DropOldest;
    /// The same in bytes.
    ANSWERS_KEPT_BYTES_MAX: usize = 4 << 20, Wire DropOldest;
    /// An answer that is stored with what was done. Of a larger one the store only says that it was given.
    ANSWER_STORED_BYTES_MAX: usize = 64 << 10, Wire DropOldest;
    /// Events kept for whoever asks for those it missed, in number.
    EVENTS_KEPT_MAX: usize = 1024, Wire DropOldest;
    /// The same in bytes.
    EVENTS_KEPT_BYTES_MAX: usize = 4 << 20, Wire DropOldest;
    /// Clients of which the store remembers how far their requests were let go. With more it begins a new epoch, and forgets
    /// those that can't come back.
    CLIENTS_KEPT_MAX: usize = 20_000, Wire DropOldest;
    /// Clients without a link that can still come back.
    CLIENTS_AWAY_MAX: usize = 4_096, Wire DropOldest;
    /// Agents that ended and have no tab, for each agent that started some: it can go on with those.
    ENDED_AGENTS_KEPT_MAX: usize = 32, Wire DropOldest;
    /// Documents that are saved and that nobody has open any more, with their history, in bytes. They are kept for a client that
    /// can still come back. One with text that isn't saved is never touched, and doesn't count.
    DOCS_LEFT_BYTES_MAX: usize = 64 << 20, Wire DropOldest;
    /// A text that isn't saved and that is still kept for after a crash, in bytes. (v1: `JOURNAL_DOC_MAX`)
    COPY_BYTES_MAX: usize = 8 << 20, Wire Refuse;
    /// All those copies together. None that somebody can still want makes room for another. (v1: `JOURNAL_TOTAL_MAX`)
    COPIES_BYTES_MAX: u64 = 64 << 20, Wire Refuse;
    /// Checkouts of one repository that are shown. (v1: `WT_MAX`)
    CHECKOUTS_MAX: usize = 32, Wire DropOldest;
    /// Folders that were opened by themselves, for the list of the last ones. (v1: `RECENT_FOLDERS_MAX`)
    RECENT_FOLDERS_MAX: usize = 12, Wire DropOldest;
    /// Projects whose Files tree shows another checkout, for one viewer. (v1: `FILES_ROOTS_MAX`)
    TREE_ROOTS_MAX: usize = 32, Wire DropOldest;
    /// Folders that are open in one tree. (v1: `FILES_EXPANDED_MAX`)
    FOLDERS_OPEN_MAX: usize = 256, Wire DropOldest;
    /// What an app says before its hello could be answered, in bytes: until then nobody knows where it draws. It is at most
    /// `INBOX_MESSAGES_MAX` lines, since the turn that lets it in hears them all.
    APP_EARLY_BYTES_MAX: usize = 64 << 10, Wire DropLink;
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
    /// Rules for closing that the user has for the agents of a single harness.
    CLOSE_RULES_MAX: usize = 32, Wire Refuse;
    /// Tokens that the user has copied. Each one is good until its core ends.
    CONTROL_TOKENS_MAX: usize = 32, Wire Refuse;
    /// Entries of the bell.
    NOTICES_MAX: usize = 200, Wire DropOldest;
    /// Units that one turn does. The rest waits for the next one, which comes at once: after whatever else has happened.
    UNITS_PER_TURN_MAX: usize = 1_000, Wire Wait;

    /// Between two notices of the same plugin or the same agent, and between any two of scripts.
    NOTICE_POSTS_EVERY: Duration = Duration::from_secs(5), Wait Refuse;
    /// From the first byte of a link to its hello.
    HELLO_WAIT: Duration = Duration::from_secs(5), Wait DropLink;
    /// For an answer of a client that the core asked. What takes a time of its own has that, and this beside it.
    CALL_WAIT: Duration = Duration::from_secs(10), Wait GiveUp;
    /// For what a page or an app does. The window gives it up by itself before that.
    PAGE_WAIT: Duration = Duration::from_secs(60), Wait GiveUp;
    /// For what the user has to agree to in the window, like a page that gets a file.
    PERSON_WAIT: Duration = Duration::from_secs(3 * 60), Wait GiveUp;
    /// The longest time that a command can ask for.
    ASKED_WAIT_MAX: Duration = Duration::from_secs(10 * 60), Wait GiveUp;
    /// For a `wait` and a question to the user that say no time of their own, and the longest that they can: the user can be away for days.
    FOR_USER_MAX: Duration = Duration::from_secs(deckhand_protocol::catalogue::FOR_USER as u64), Wait GiveUp;
    /// For a job's place, until it starts.
    QUEUE_WAIT: Duration = Duration::from_secs(60), Wait GiveUp;
    /// For the end of a cancelled job, or the answer to a cancelled call that acts, before whoever waits is told that nobody
    /// knows.
    CANCEL_WAIT: Duration = Duration::from_secs(5), Wait GiveUp;
    /// For a result that was still being read when its agent ended, before that counts as failed.
    RESULT_WAIT: Duration = Duration::from_secs(5), Wait GiveUp;
    /// For a client whose link was lost: its questions and answers are kept so long.
    CLIENT_WAIT: Duration = Duration::from_secs(60 * 60), Wait GiveUp;
    /// Before a terminal's picture is tried again that couldn't be made. It doubles each time, up to the second one.
    PICTURE_AGAIN: Duration = Duration::from_millis(50), Wait Wait;
    PICTURE_AGAIN_MAX: Duration = Duration::from_secs(2), Wait Wait;
    /// Nobody is connected and nothing needs a core (`Domain::keeps_awake`) for so long without a break: it ends. As in v1. While
    /// the machine sleeps, that time stands still.
    REST: Duration = Duration::from_secs(10 * 60), Wait GiveUp;
    /// After a write that failed, before the core does something by itself again.
    WRITE_AGAIN: Duration = Duration::from_secs(5), Wait GiveUp;
    /// A copy whose file is gone, from its folder that is still there. (v1: `JOURNAL_RETENTION`)
    COPY_WAIT: Duration = Duration::from_secs(14 * 24 * 60 * 60), Wait GiveUp;
    /// For a change of files, from its first look to its end or all the way back. Each of its jobs has a time of its own.
    CHANGE_WAIT: Duration = Duration::from_secs(10 * 60), Wait GiveUp;
    /// After a change couldn't go back, or its folder couldn't go, before the core tries that again by itself.
    BACK_AGAIN: Duration = Duration::from_secs(60), Wait GiveUp;
}

/// How many jobs of a kind run at once, and how many more wait. One more is refused with `queue_full`.
pub const fn workers(pool: Pool) -> (usize, usize) {
    match pool {
        Pool::Files => (4, 64),
        Pool::Git => (4, 64),
        Pool::Network => (4, 32),
        Pool::Programs => (8, 64),
        Pool::Index => (1, 16),
        Pool::Copies => (1, 256),
    }
}
