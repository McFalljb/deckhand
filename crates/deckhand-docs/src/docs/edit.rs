//! What a batch of edits is, and what becomes of it when another one came first. Nothing in here knows a document.
//!
//! Every batch is of one text: its places are bytes of that text, in order, and no two edits overlap.

use std::sync::Arc;

use deckhand_protocol::{command::files::DocChange, number::Count};

/// From `at` on `delete` bytes go, and `insert` comes there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub at: usize,
    pub delete: usize,
    pub insert: Arc<str>,
}
impl Edit {
    pub fn end(&self) -> usize {
        self.at + self.delete
    }
}

/// What a client sent, if it is a batch for a text of this many bytes. (A `Count` is too small for a sum to run over.)
pub fn read(changes: Vec<DocChange>, len: usize) -> Option<Vec<Edit>> {
    let place = |count: Count| usize::try_from(count.get()).ok();
    let mut end = 0;
    let mut one = |change: DocChange| {
        let edit = Edit { at: place(change.at)?, delete: place(change.delete)?, insert: change.insert.into() };
        let fits = end <= edit.at && edit.end() <= len;
        end = edit.end();
        fits.then_some(edit)
    };
    changes.into_iter().map(&mut one).collect()
}
pub fn tell(edits: &[Edit]) -> Vec<DocChange> {
    let count = |n: usize| Count::new(n as u64).expect("a text is shorter");
    edits.iter().map(|edit| DocChange { at: count(edit.at), delete: count(edit.delete), insert: (*edit.insert).into() }).collect()
}
/// How many bytes a text had before this batch.
pub fn len_before(len: usize, edits: &[Edit]) -> usize {
    edits.iter().map(|edit| edit.delete).sum::<usize>() + len - edits.iter().map(|edit| edit.insert.len()).sum::<usize>()
}

/// `ours` for the text that has `theirs` already. Both are of the same text. What either deletes is gone, and what either
/// inserts stays: a deletion goes around it. Where both insert at one place, ours comes first if `ours_first`.
///
/// Whoever does `theirs` and then this has the same text as whoever does it the other way round, with the other order.
/// `edit_cases` has examples, which every client's own `transform` is tested by.
pub fn transform(ours: &[Edit], theirs: &[Edit], ours_first: bool) -> Vec<Edit> {
    let mut out: Vec<Edit> = vec![];
    // which of theirs are wholly before our edit, and what they put in and took away
    let (mut next, mut put, mut gone) = (0, 0, 0);
    for our in ours {
        while let Some(their) = theirs.get(next).filter(|their| their.end() < our.at || their.delete > 0 && their.end() == our.at) {
            put += their.insert.len();
            gone += their.delete;
            next += 1;
        }
        let theirs = &theirs[next..];
        let of_this = out.len();
        if !our.insert.is_empty() {
            let mut at = our.at + put;
            for their in theirs {
                if their.at < our.at {
                    // (what it stood in is gone, and theirs is in that place)
                    at = their.at + put + their.insert.len();
                } else if their.at == our.at && !ours_first {
                    at += their.insert.len();
                }
                if their.end() > our.at || their.at > our.at {
                    break;
                }
            }
            out.push(Edit { at: at - gone, delete: 0, insert: our.insert.clone() });
        }
        // What we delete, but for what they deleted, on both sides of each text of theirs.
        let (mut from, mut put, mut gone) = (our.at, put, gone);
        let mut delete = |from: usize, to: usize, put: usize, gone: usize| {
            if from < to {
                let at = from + put - gone;
                match out[of_this..].last_mut().filter(|last| last.end() == at) {
                    Some(last) => last.delete += to - from,
                    None => out.push(Edit { at, delete: to - from, insert: "".into() }),
                }
            }
        };
        for their in theirs.iter().take_while(|their| their.at < our.end()) {
            delete(from, their.at, put, gone);
            from = from.max(their.end());
            put += their.insert.len();
            gone += their.delete;
        }
        delete(from, our.end(), put, gone);
    }
    out
}
/// The batch that takes `edits` back, by the texts that they delete.
pub fn inverse(edits: &[Edit], deleted: impl Iterator<Item = String>) -> Vec<Edit> {
    let (mut put, mut gone) = (0, 0);
    let back = |(edit, deleted): (&Edit, String)| {
        let at = edit.at + put - gone;
        put += edit.insert.len();
        gone += edit.delete;
        Edit { at, delete: edit.insert.len(), insert: deleted.into() }
    };
    edits.iter().zip(deleted).map(back).collect()
}
