//! What was done to a document, and the batch that takes it back. Nothing in here knows a document.
//!
//! **Every text that was put in keeps its place, seen or not.** What somebody deletes is only not seen any more. So to take a
//! batch back is to show again what it hid and to hide what it put in, wherever that is by now, and nobody has to guess where a
//! text belongs that comes back. A batch that took another one back is read the same way.
//!
//! **A redo stands for what was done at first**, and whatever takes that back for the first undo of it, however often somebody goes
//! back and forth. So an undo of the redo hides all that they had put in, also what the redo itself didn't have to bring because
//! somebody else had brought it back. And it is the same undo whatever others do elsewhere in the meantime.
//!
//! All this is made anew from the history for each undo, and forgotten. It begins as far back as the undos in it reach. What
//! the history doesn't reach back to any more counts as a text of its own: only then can something of one's own stay, or can it
//! matter what others did elsewhere.
//!
//! Two rules for several people: what somebody deleted comes when they take that back, also if whoever wrote it has taken it back
//! meanwhile. And what isn't seen changes for nobody: a redo doesn't delete once more what somebody else has deleted by then.

use std::{collections::BTreeMap, sync::Arc};

use deckhand_protocol::{caller::Caller, id::TabId, number::Serial};

use super::edit::Edit;

/// What made one revision of a text.
#[derive(Debug, Clone, PartialEq)]
pub struct Batch {
    pub caller: Caller,
    pub by: Serial,
    /// Of the text before it.
    pub edits: Arc<[Edit]>,
    /// Its inverse, of the text after it: one edit for each.
    pub back: Arc<[Edit]>,
    /// The revisions that it took back.
    pub undoes: Option<Revs>,
}

impl Batch {
    /// What it takes, about.
    pub fn bytes(&self) -> usize {
        self.edits.iter().chain(&*self.back).map(|edit| size_of::<Edit>() + edit.insert.len()).sum()
    }
}

/// Some revisions of one document, as runs of them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Revs(Vec<(u64, u64)>);
impl Revs {
    pub fn one(rev: u64) -> Self {
        Self(vec![(rev, rev)])
    }
    /// A later one than all that are there.
    pub fn add(&mut self, rev: u64) {
        match self.0.last_mut() {
            Some((_, last)) if *last + 1 == rev => *last = rev,
            _ => self.0.push((rev, rev)),
        }
    }
    pub fn first(&self) -> u64 {
        self.0[0].0
    }
    fn has(&self, rev: u64) -> bool {
        let after = self.0.partition_point(|(first, _)| *first <= rev);
        after > 0 && rev <= self.0[after - 1].1
    }
}

/// Whose undo something is: somebody's in one tab, whatever link or run of a client they had. So a page that is loaded again
/// can still take back what it wrote.
#[derive(Debug, Clone, PartialEq)]
pub struct Whose {
    pub caller: Caller,
    pub tab: Option<TabId>,
}
/// What is taken back in one step.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub whose: Whose,
    pub by: Serial,
    /// The client's own number for it: its next edits belong to it, too.
    pub group: Option<Serial>,
    pub revs: Revs,
}
/// The last is the next to be taken back. It belongs to the document, with the groups of everybody in it.
pub type Stack = Arc<Vec<Arc<Group>>>;
/// Groups that can be undone, and as many that can be redone. The oldest goes.
pub const GROUPS_MAX: usize = 1000;

pub fn push(stack: &mut Stack, group: Group) {
    let stack = Arc::make_mut(stack);
    if stack.len() == GROUPS_MAX {
        stack.remove(0);
    }
    stack.push(Arc::new(group));
}
/// Adds an edit to the last group, if that is this client's and has this number. Whether it did.
pub fn goes_on(stack: &mut Stack, whose: &Whose, by: Serial, group: Serial, rev: u64) -> bool {
    let is_it = |last: &Arc<Group>| last.group == Some(group) && last.by == by && last.whose == *whose;
    if !stack.last().is_some_and(is_it) {
        return false;
    }
    let last = Arc::make_mut(stack).last_mut().expect("just seen");
    Arc::make_mut(last).revs.add(rev);
    true
}

/// What one undo may cost, in chunks that are passed: with the batch that comes of it some 100 ms. 200,000 edits since what is
/// taken back cost less than that, and 300,000 more.
const COST_MAX: usize = 40_000_000;
/// To look at a piece. The same again for each time that it was brought back: that is a list, and every part of the piece has one.
const COST_OF_A_PIECE: usize = 4;
const COST_OF_AN_EDIT: usize = 128;

/// A text that was put in, or that was there at the beginning, or a part of one.
#[derive(Clone)]
struct Piece<'a> {
    len: usize,
    /// Empty as long as nobody has deleted what was there at the beginning, and nobody asks for it.
    says: &'a str,
    /// The batch that put it in. 0: it was there at the beginning. (Here and below: or one that stands for that batch.)
    put: u64,
    /// The batch that hid it, if it isn't seen. If that is `put`: by taking back that it was put in.
    hid: Option<u64>,
    /// The batches that took back somebody's deletion of it. Each of them can be taken back, too.
    given: Vec<u64>,
}
impl<'a> Piece<'a> {
    fn new(len: usize, says: &'a str, put: u64) -> Self {
        Self { len, says, put, hid: None, given: vec![] }
    }
    fn is_seen(&self) -> bool {
        self.hid.is_none()
    }
    /// Its end, from `at` on.
    fn split_off(&mut self, at: usize) -> Self {
        let (says, rest) = if self.says.is_empty() { ("", "") } else { self.says.split_at(at) };
        let end = Self { len: self.len - at, says: rest, ..self.clone() };
        (self.len, self.says) = (at, says);
        end
    }
    /// Whether it is seen where it wasn't, or the other way round, without `which`.
    fn turns(&self, which: &Revs) -> bool {
        match self.hid {
            // (they can have put it in themselves before they deleted it. Then it wasn't there before either)
            Some(hid) => which.has(hid) && (hid == self.put || !which.has(self.put)),
            None => which.has(self.put) || self.given.iter().any(|rev| which.has(*rev)),
        }
    }
    /// `rev` hides it, maybe because it takes `which` back.
    fn hide(&mut self, which: Option<&Revs>, rev: u64) {
        if which.is_some_and(|which| which.has(self.put)) {
            self.put = rev;
        } else if let Some(which) = which {
            // (none of them would change anything: whoever shows it again is named like it. But the list would only grow)
            self.given.retain(|rev| !which.has(*rev));
        }
        self.hid = Some(rev);
    }
    /// `rev` shows it again.
    fn show(&mut self, rev: u64) {
        if self.hid == Some(self.put) {
            self.put = rev;
        } else {
            self.given.push(rev);
        }
        self.hid = None;
    }
}

/// Every piece in its place. In chunks, so that a place in the text is found without a look at all of them.
struct Pieces<'a> {
    chunks: Vec<Chunk<'a>>,
    /// The most pieces that a chunk has.
    most: usize,
    cost: usize,
}
struct Chunk<'a> {
    /// How long the text in it is that is seen.
    seen: usize,
    pieces: Vec<Piece<'a>>,
}
impl<'a> Chunk<'a> {
    fn new(pieces: Vec<Piece<'a>>) -> Self {
        Self { seen: pieces.iter().filter(|it| it.is_seen()).map(|it| it.len).sum(), pieces }
    }
}
/// Pieces in a chunk, about. One that has more after a batch is divided.
const CHUNK: usize = 64;
/// Between two pieces: a chunk, and how many of its pieces are before it.
type Place = (usize, usize);

impl<'a> Pieces<'a> {
    /// The chunk of the next piece. (There always is one: the last goes on for ever.)
    fn next(&mut self, at: &mut Place) -> &mut Chunk<'a> {
        if at.1 == self.chunks[at.0].pieces.len() {
            *at = (at.0 + 1, 0);
        }
        let chunk = &mut self.chunks[at.0];
        self.cost += COST_OF_A_PIECE * (1 + chunk.pieces[at.1].given.len());
        chunk
    }
    fn insert(&mut self, at: Place, piece: Piece<'a>) {
        let pieces = &mut self.chunks[at.0].pieces;
        pieces.insert(at.1, piece);
        self.most = self.most.max(pieces.len());
    }
    /// Goes on over so much that is seen, and is right behind it: before whatever isn't seen there.
    fn pass(&mut self, at: &mut Place, mut seen: usize) {
        while seen > 0 {
            if at.1 == self.chunks[at.0].pieces.len() {
                *at = (at.0 + 1, 0);
            }
            if at.1 == 0 && self.chunks[at.0].seen < seen {
                self.cost += 1;
                seen -= self.chunks[at.0].seen;
                at.0 += 1;
                continue;
            }
            let piece = &mut self.next(at).pieces[at.1];
            at.1 += 1;
            if piece.is_seen() && piece.len > seen {
                let end = piece.split_off(seen);
                return self.insert(*at, end);
            }
            seen -= if piece.is_seen() { piece.len } else { 0 };
        }
    }
    /// From here on `gone` goes, and `comes` comes. If that takes `which` back, what was there before is shown again. Whether there was
    /// a text to put in that wasn't there.
    fn change(&mut self, at: &mut Place, mut gone: &'a str, mut comes: &'a str, which: Option<&Revs>, rev: u64) -> bool {
        while !gone.is_empty() || which.is_some() && !comes.is_empty() {
            let chunk = self.next(at);
            let piece = &mut chunk.pieces[at.1];
            let mut end = None;
            if !piece.is_seen() {
                if which.is_some_and(|which| piece.turns(which))
                    && let Some(rest) = comes.strip_prefix(piece.says)
                {
                    comes = rest;
                    chunk.seen += piece.len;
                    piece.show(rev);
                }
            } else if gone.is_empty() {
                break;
            } else {
                end = (piece.len > gone.len()).then(|| piece.split_off(gone.len()));
                (piece.says, gone) = gone.split_at(piece.len);
                chunk.seen -= piece.len;
                piece.hide(which, rev);
            }
            at.1 += 1;
            end.into_iter().for_each(|end| self.insert(*at, end));
        }
        if !comes.is_empty() {
            self.insert(*at, Piece::new(comes.len(), comes, rev));
            self.chunks[at.0].seen += comes.len();
            at.1 += 1;
        }
        !comes.is_empty()
    }
    fn takes(&mut self, rev: u64, batch: &'a Batch, undoes: Option<&Revs>) {
        self.cost += COST_OF_AN_EDIT * batch.edits.len();
        let (mut at, mut end, mut anew) = ((0, 0), 0, false);
        for (edit, back) in batch.edits.iter().zip(&*batch.back) {
            self.pass(&mut at, edit.at - end);
            end = edit.end();
            anew |= self.change(&mut at, &back.insert, &edit.insert, undoes, rev);
        }
        // Where two texts stood to each other isn't known any more if one of them is older than the history. So what an undo showed can
        // have been put in anew, and what it is from isn't shown a second time.
        if let Some(which) = undoes.filter(|_| anew) {
            for chunk in &mut self.chunks {
                self.cost += COST_OF_A_PIECE * chunk.pieces.len();
                chunk.pieces.iter_mut().filter(|it| !it.is_seen() && it.turns(which)).for_each(|it| it.hid = Some(0));
            }
        }
        if self.most > 2 * CHUNK {
            self.divide();
        }
    }
    fn divide(&mut self) {
        self.most = 0;
        self.cost += self.chunks.len();
        for mut chunk in std::mem::take(&mut self.chunks) {
            if chunk.pieces.len() > 2 * CHUNK {
                let mut pieces = chunk.pieces.into_iter();
                while pieces.len() > CHUNK {
                    self.chunks.push(Chunk::new(pieces.by_ref().take(CHUNK).collect()));
                }
                chunk = Chunk::new(pieces.collect());
            }
            self.chunks.push(chunk);
        }
    }
}

/// The batch that takes `which` back, for the text after all of `history`. That has every revision up to now, and `which` among
/// them. `None`: too much has changed since.
pub fn taken_back(history: &[(u64, &Batch)], which: &Revs) -> Option<Vec<Edit>> {
    // what each undo took back, and what those stand for that took back an undo
    let (mut took, mut stands): (BTreeMap<u64, &Revs>, BTreeMap<u64, &Revs>) = Default::default();
    let mut way: Vec<(u64, &Batch, Option<&Revs>)> = vec![];
    for (rev, batch) in history {
        // (if it isn't known any more what it took back, it is an edit like any other)
        if let Some(undoes) = batch.undoes.as_ref().filter(|it| it.first() >= history[0].0) {
            if let Some(before) = took.get(&undoes.first()) {
                stands.insert(*rev, before);
            }
            took.insert(*rev, stands.get(&undoes.first()).copied().unwrap_or(undoes));
            // One that only does the last one's inverse leaves everything as it was before both.
            if stands.contains_key(rev) && way.last().is_some_and(|(last, it, _)| *undoes == Revs::one(*last) && batch.edits == it.back) {
                way.pop();
                continue;
            }
        }
        way.push((*rev, batch, took.get(rev).copied()));
    }
    let which = stands.get(&which.first()).copied().unwrap_or(which);
    let name = |rev: u64| stands.get(&rev).map_or(rev, |it| it.first());
    // (if nothing but the last batch is meant, all this is known)
    let is_it = |(rev, ..): &&(u64, &Batch, Option<&Revs>)| which.has(name(*rev));
    if let Some((_, batch, _)) = way.last().filter(is_it)
        && way.iter().filter(is_it).count() == 1
    {
        return Some(batch.back.to_vec());
    }
    // What an undo took back has to be known, too.
    let mut first = which.first();
    for (rev, _, undoes) in way.iter().rev() {
        if *rev < first {
            break;
        }
        first = undoes.map_or(first, |undoes| first.min(undoes.first()));
    }
    // (more than any text has: its end is never reached)
    let all = Piece::new(usize::MAX / 4, "", 0);
    let mut pieces = Pieces { chunks: vec![Chunk::new(vec![all])], most: 1, cost: 0 };
    for (rev, batch, undoes) in way.into_iter().filter(|(rev, ..)| *rev >= first) {
        pieces.takes(name(rev), batch, undoes);
        if pieces.cost > COST_MAX {
            return None;
        }
    }
    let (mut at, mut out): (usize, Vec<(usize, usize, String)>) = (0, vec![]);
    for piece in pieces.chunks.iter().flat_map(|chunk| &chunk.pieces) {
        if piece.turns(which) {
            if !out.last().is_some_and(|(last, delete, _)| last + delete == at) {
                out.push((at, 0, String::new()));
            }
            let (_, delete, insert) = out.last_mut().expect("just there");
            if piece.is_seen() { *delete += piece.len } else { insert.push_str(piece.says) }
        }
        at += if piece.is_seen() { piece.len } else { 0 };
    }
    Some(out.into_iter().map(|(at, delete, insert)| Edit { at, delete, insert: insert.into() }).collect())
}
