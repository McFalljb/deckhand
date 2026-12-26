//! How a long answer is cut where the command has an `after` of its own: `state.get` and `notice.list`. Everything else is cut by
//! whoever shows it, by the same budget (`Entry::budget`).
//!
//! **A row is whole.** An answer has as many as fit its budget as it is sent, every escape counted, and one that no answer has room
//! for comes alone. **No row is larger than half a frame,** whatever it gathered and whoever made it: such a one is told as in the
//! summary, and without such a form it is refused. So an answer always goes into a message.
//!
//! **An answer goes on behind the last row that was told, by that row's own id.** So whatever comes and goes meanwhile, nothing that
//! stays is left out or told twice.

use std::fmt::Debug;

use deckhand_protocol::{
    command::CommandName,
    error::{ErrorCode, Refusal},
    limits::FRAME_BYTES_MAX,
    view::{NoticeRow, ProjectRow, SessionPanes, SessionRow},
};
use serde::Serialize;

/// For what stands around a reply in its message: the request's id, the revision of the views, and the cursor.
const AROUND: usize = 1024;
/// Of one row, in bytes. The rest of a frame is for what stands around it.
const ROW_MAX: usize = FRAME_BYTES_MAX as usize / 2;

/// What an answer has rows of.
pub(super) trait Row: Serialize {
    /// As it is in the summary of everything. `true`: a text of it only begins there.
    fn shorten(&mut self) -> bool {
        false
    }
}
impl Row for NoticeRow {}
impl Row for ProjectRow {}
impl Row for SessionRow {}
impl Row for SessionPanes {}

/// `K`: a row's id, in the order in which they are told.
pub(super) struct Page<K> {
    /// In bytes.
    left: usize,
    limit: usize,
    after: Option<K>,
    /// It is the summary of everything.
    is_short: bool,
    last: Option<K>,
    is_full: bool,
    /// Of a row that it has not all is told, and nobody would know.
    pub is_shortened: bool,
}
impl<K: Ord + Debug> Page<K> {
    /// `empty`: the reply without its rows. `limit`: so many rows at most, and at least one.
    pub fn new(command: CommandName, empty: &impl Serialize, after: Option<K>, limit: usize, is_short: bool) -> Self {
        let budget = command.entry().expect("what has pages is in the catalogue").budget as usize;
        Self { left: budget - AROUND - bytes(empty), limit, after, is_short, last: None, is_full: false, is_shortened: false }
    }
    /// Those that go into this answer. They come in the order of their ids, and behind all that came before.
    pub fn rows<R: Row>(&mut self, rows: impl IntoIterator<Item = (K, R)>) -> Result<Vec<R>, Refusal> {
        let mut told = vec![];
        for (id, mut row) in rows {
            if self.is_full || self.after.as_ref().is_some_and(|after| id <= *after) {
                continue;
            }
            assert!(self.last.as_ref().is_none_or(|last| *last < id), "rows out of their order: one would be left out");
            let mut only_begins = self.is_short && row.shorten();
            let mut takes = bytes(&row);
            if takes > ROW_MAX {
                row.shorten();
                (only_begins, takes) = (true, bytes(&row));
            }
            // (and a comma)
            if self.last.is_some() && (takes + 1 > self.left || self.limit == 0) {
                self.is_full = true;
                continue;
            }
            if takes > ROW_MAX {
                return Err(Refusal::new(ErrorCode::TooLarge, format!("{id:?} is too large to be told: {takes} bytes.")));
            }
            (self.left, self.limit, self.last) = (self.left.saturating_sub(takes + 1), self.limit - 1, Some(id));
            self.is_shortened |= only_begins;
            told.push(row);
        }
        Ok(told)
    }
    /// Where the next answer goes on. `None`: that was all.
    pub fn after(self) -> Option<K> {
        self.last.filter(|_| self.is_full)
    }
}
fn bytes(what: &impl Serialize) -> usize {
    serde_json::to_vec(what).expect("it is JSON").len()
}
