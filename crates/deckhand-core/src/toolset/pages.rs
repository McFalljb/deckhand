//! How a long answer is cut where the command has an `after` of its own: `state.get` and `notice.list`. Everything else is cut by
//! whoever shows it, by the same budget (`Entry::budget`).
//!
//! **A row is whole.** An answer has as many as fit its budget as it is sent, every escape counted, and one that no answer has room
//! for comes alone. The largest is what one message of a client brings, a question of 16 MiB less 64 KiB (`CLIENT_BYTES_MAX`): so it
//! goes into a frame with all that stands around it. Only a tab gathers what came in several, the prompts that it holds back: see
//! `fits_a_frame`.
//!
//! **An answer goes on behind the last row that was told, by that row's own id.** So whatever comes and goes meanwhile, nothing that
//! stays is left out or told twice.

use deckhand_protocol::{command::CommandName, limits::CLIENT_BYTES_MAX};
use serde::Serialize;

/// For what stands around a reply in its message: the request's id, the revision of the views, and the cursor.
const AROUND: usize = 1024;

/// `K`: a row's id, in the order in which they are told.
pub(super) struct Page<K> {
    /// In bytes.
    left: usize,
    limit: usize,
    after: Option<K>,
    last: Option<K>,
    is_full: bool,
}
impl<K: Ord + Clone> Page<K> {
    /// `empty`: the reply without its rows. `limit`: so many rows at most, and at least one.
    pub fn new(command: CommandName, empty: &impl Serialize, after: Option<K>, limit: usize) -> Self {
        let budget = command.entry().expect("what has pages is in the catalogue").budget as usize;
        Self { left: budget - AROUND - bytes(empty), limit, after, last: None, is_full: false }
    }
    /// Those that go into this answer. They come in the order of their ids, and behind all that came before.
    pub fn rows<R: Serialize>(&mut self, rows: impl IntoIterator<Item = (K, R)>) -> Vec<R> {
        let mut told = vec![];
        for (id, row) in rows {
            if self.is_full || self.after.as_ref().is_some_and(|after| id <= *after) {
                continue;
            }
            assert!(self.last.as_ref().is_none_or(|last| *last < id), "rows out of their order: one would be left out");
            // (and a comma)
            let takes = bytes(&row) + 1;
            if self.last.is_some() && (takes > self.left || self.limit == 0) {
                self.is_full = true;
                continue;
            }
            (self.left, self.limit, self.last) = (self.left.saturating_sub(takes), self.limit - 1, Some(id));
            told.push(row);
        }
        told
    }
    /// Where the next answer goes on. `None`: that was all.
    pub fn after(self) -> Option<K> {
        self.last.filter(|_| self.is_full)
    }
}
/// A larger one can't be sent at all.
pub(super) fn fits_a_frame(row: &impl Serialize) -> bool {
    bytes(row) <= CLIENT_BYTES_MAX as usize
}
fn bytes(what: &impl Serialize) -> usize {
    serde_json::to_vec(what).expect("it is JSON").len()
}
