//! What a batch of edits is, and what becomes of it when another one came first. Nothing in here knows a document.
//!
//! Every batch is of one text: its places are bytes of that text, in order, and no two edits overlap.

use std::{ops::Range, sync::Arc};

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
    moved(ours, theirs, ours_first, |_, _, _| {})
}
/// The same, and its inverse. `back`: the inverse of `ours`.
pub fn transform_both(ours: &[Edit], back: &[Edit], theirs: &[Edit], ours_first: bool) -> (Vec<Edit>, Vec<Edit>) {
    let mut deleted: Vec<String> = vec![];
    let out = moved(ours, theirs, ours_first, |to, of, part| {
        deleted.resize(to + 1, String::new());
        deleted[to].push_str(&back[of].insert[part]);
    });
    deleted.resize(out.len(), String::new());
    let back = inverse(&out, deleted.into_iter());
    (out, back)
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

/// `deletes`: that an edit that comes out, by its number, deletes this part of what one of ours did.
fn moved(ours: &[Edit], theirs: &[Edit], ours_first: bool, mut deletes: impl FnMut(usize, usize, Range<usize>)) -> Vec<Edit> {
    let mut out: Vec<Edit> = vec![];
    // which of theirs are wholly before our edit, and what they put in and took away
    let (mut next, mut put, mut gone) = (0, 0, 0);
    for (n, our) in ours.iter().enumerate() {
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
                deletes(out.len() - 1, n, from - our.at..to - our.at);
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

/// Whether both make the same text of every text. (One deletion can be written as two that touch.)
pub fn do_the_same(a: &[Edit], b: &[Edit]) -> bool {
    let merged = |edits: &[Edit]| {
        let mut out: Vec<(usize, usize, String)> = vec![];
        for edit in edits {
            match out.last_mut() {
                Some((at, delete, insert)) if *at + *delete == edit.at => {
                    *delete += edit.delete;
                    insert.push_str(&edit.insert);
                }
                _ => out.push((edit.at, edit.delete, edit.insert.to_string())),
            }
        }
        out
    };
    a == b || merged(a) == merged(b)
}

/// One batch that does what `first` does and then `then`, which is of the text after `first`.
pub fn joined(first: &[Edit], then: &[Edit]) -> Vec<Edit> {
    let mut on = Joining { first: first.iter(), next: None, put: "", at: 0, open: None, out: vec![] };
    on.next = on.first.next();
    let mut at = 0;
    for edit in then {
        on.pass(edit.at - at, false);
        on.insert(&edit.insert);
        on.pass(edit.delete, true);
        at = edit.end();
    }
    on.done()
}
/// Goes through the text between the two batches, and says what became of each part of it since the text before both.
struct Joining<'a> {
    first: std::slice::Iter<'a, Edit>,
    next: Option<&'a Edit>,
    /// What is still to come of a text that `first` put in.
    put: &'a str,
    /// How far it is through the text before both.
    at: usize,
    /// The edit that is being made: there is nothing between it and here that stays.
    open: Option<(usize, usize, String)>,
    out: Vec<Edit>,
}
impl Joining<'_> {
    fn pass(&mut self, mut n: usize, goes: bool) {
        while n > 0 {
            if !self.put.is_empty() {
                let (now, rest) = self.put.split_at(n.min(self.put.len()));
                if !goes {
                    self.insert(now);
                }
                self.put = rest;
                n -= now.len();
                continue;
            }
            let until = self.next.map_or(usize::MAX, |edit| edit.at - self.at);
            if until == 0 {
                self.begin();
                continue;
            }
            let now = n.min(until);
            if goes {
                self.delete(now)
            } else {
                self.keep(now)
            }
            n -= now;
        }
    }
    /// The next edit of `first` is here.
    fn begin(&mut self) {
        let edit = self.next.take().expect("there is one");
        self.delete(edit.delete);
        self.put = &edit.insert;
        self.next = self.first.next();
    }
    fn open(&mut self) -> &mut (usize, usize, String) {
        self.open.get_or_insert((self.at, 0, String::new()))
    }
    fn insert(&mut self, text: &str) {
        self.open().2.push_str(text);
    }
    fn delete(&mut self, n: usize) {
        self.open().1 += n;
        self.at += n;
    }
    fn keep(&mut self, n: usize) {
        self.close();
        self.at += n;
    }
    fn close(&mut self) {
        if let Some((at, delete, insert)) = self.open.take().filter(|(_, delete, insert)| *delete > 0 || !insert.is_empty()) {
            self.out.push(Edit { at, delete, insert: insert.into() });
        }
    }
    fn done(mut self) -> Vec<Edit> {
        loop {
            let put = std::mem::take(&mut self.put);
            self.insert(put);
            let Some(edit) = self.next else { break };
            if edit.at > self.at {
                self.keep(edit.at - self.at);
            }
            self.begin();
        }
        self.close();
        self.out
    }
}
