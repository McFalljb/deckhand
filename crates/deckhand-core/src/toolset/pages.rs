//! How a long answer is cut where the command has an `after` of its own: `state.get` and `notice.list`. Everything else is cut by
//! whoever shows it, by the same budget (`Entry::budget`).
//!
//! **A row is whole, and an answer fits its budget as it is sent,** every escape counted. **An answer goes on behind the last row
//! that was told, by that row's own id.** So whatever comes and goes meanwhile, nothing that stays is left out or told twice.

use deckhand_protocol::command::CommandName;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

/// For what stands around a reply in its message: the request's id, the revision of the views, and the cursor.
const AROUND: usize = 512;
/// What takes no more than this in the answer is never cut: ids, words and short lists.
const STAYS: usize = 200;

/// `K`: a row's id, in the order in which they are told.
pub(super) struct Page<K> {
    /// An answer has room for so much, and this one still has so much. In bytes.
    room: usize,
    left: usize,
    limit: usize,
    after: Option<K>,
    last: Option<K>,
    is_full: bool,
    /// A row of it is there only in part.
    pub shortened: bool,
}
impl<K: Ord + Clone> Page<K> {
    /// `empty`: the reply without its rows. `limit`: so many rows at most.
    pub fn new(command: CommandName, empty: &impl Serialize, after: Option<K>, limit: usize) -> Self {
        let budget = command.entry().expect("what has pages is in the catalogue").budget as usize;
        let room = budget - AROUND - bytes(empty);
        Self { room, left: room, limit, after, last: None, is_full: false, shortened: false }
    }
    /// Those that go into this answer. They come in the order of their ids, and behind all that came before.
    pub fn rows<R: Serialize + DeserializeOwned>(&mut self, rows: impl IntoIterator<Item = (K, R)>) -> Vec<R> {
        let mut told = vec![];
        for (id, row) in rows {
            if self.is_full {
                break;
            }
            if self.after.as_ref().is_some_and(|after| id <= *after) {
                continue;
            }
            assert!(self.last.as_ref().is_none_or(|last| *last < id), "rows out of their order: one would be left out");
            // (and a comma)
            let is_whole = self.fits(&row);
            let row = if is_whole { row } else { shorter(row, self.room - 1) };
            let takes = bytes(&row) + 1;
            if takes > self.left || self.limit == 0 {
                self.is_full = true;
                break;
            }
            (self.left, self.limit, self.last) = (self.left - takes, self.limit - 1, Some(id));
            self.shortened |= !is_whole;
            told.push(row);
        }
        told
    }
    /// Whether it fits into an answer at all.
    pub fn fits(&self, row: &impl Serialize) -> bool {
        bytes(row) < self.room
    }
    /// Where the next answer goes on. `None`: that was all.
    pub fn after(self) -> Option<K> {
        self.last.filter(|_| self.is_full)
    }
}

fn bytes(what: &impl Serialize) -> usize {
    serde_json::to_vec(what).expect("it is JSON").len()
}
/// Whatever is the longest in it ends early, again and again, until it fits.
fn shorter<R: Serialize + DeserializeOwned>(row: R, most: usize) -> R {
    let mut row = serde_json::to_value(row).expect("it is JSON");
    while bytes(&row) > most && cut(&mut row) {}
    serde_json::from_value(row).expect("a shorter text is one, too, and so is a shorter list")
}
/// Half of the longest text or list in it goes. `false`: nothing of it is long.
fn cut(value: &mut Value) -> bool {
    let whole = bytes(value);
    if whole <= STAYS {
        return false;
    }
    match value {
        Value::String(text) => {
            text.truncate(text.floor_char_boundary(text.len() / 2));
            text.push('…');
            true
        }
        Value::Array(all) => {
            // (if one of them is most of it, that one is long and not the list)
            let long = all.iter_mut().find(|it| bytes(*it) > whole / 2);
            long.is_some_and(cut) || {
                all.truncate(all.len() / 2);
                true
            }
        }
        Value::Object(fields) => {
            let mut fields: Vec<_> = fields.values_mut().collect();
            fields.sort_by_cached_key(|it| std::cmp::Reverse(bytes(*it)));
            fields.into_iter().any(cut)
        }
        _ => false,
    }
}
