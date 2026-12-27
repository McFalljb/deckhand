//! Whose each question of the core is that something in this window brought about. To the core all of it is the user's: which
//! script it was, only the window knows.

use std::collections::{BTreeMap, BTreeSet};

use deckhand_protocol::id::{AskId, RequestId};

/// Who can ask here. The more is the less trusted.
pub trait Trusted: Clone + Ord {}
impl<T: Clone + Ord> Trusted for T {}

/// Who asked for what, until its end is told.
#[derive(Debug)]
pub struct Askers<Who> {
    seq: u64,
    asked: BTreeMap<RequestId, (u64, Who)>,
    questions: BTreeMap<AskId, (RequestId, Who)>,
    seen: BTreeMap<AskId, u64>,
}
impl<Who> Default for Askers<Who> {
    fn default() -> Self {
        Self { seq: 0, asked: BTreeMap::new(), questions: BTreeMap::new(), seen: BTreeMap::new() }
    }
}
impl<Who: Trusted> Askers<Who> {
    pub fn asks(&mut self, id: RequestId, who: Who) {
        self.seq += 1;
        self.asked.insert(id, (self.seq, who));
    }
    /// These questions are now shown. Each one that isn't known yet can only belong to a request sent before it appeared.
    pub fn seen(&mut self, asks: impl IntoIterator<Item = AskId>) {
        let live: BTreeSet<AskId> = asks.into_iter().collect();
        self.seen.retain(|ask, _| live.contains(ask));
        for ask in live {
            self.seen.entry(ask).or_insert(self.seq);
        }
    }
    /// The user is asked before this one goes on. It isn't over.
    pub fn is_asked(&mut self, id: RequestId, ask: AskId) {
        if let Some((_, who)) = self.asked.get(&id) {
            self.questions.insert(ask, (id, who.clone()));
        }
    }
    /// It is over, and so is its question.
    pub fn ended(&mut self, id: RequestId) -> Option<Who> {
        self.questions.retain(|_, (of, _)| *of != id);
        self.asked.remove(&id).map(|(_, who)| who)
    }
    /// Whose this question is. A question can be shown before it is known what it belongs to: then it is the least trusted's of
    /// all that waited before it appeared without one. `None`: nothing of this window's can have brought it about.
    pub fn whose(&self, ask: AskId) -> Option<&Who> {
        let known = |id: &RequestId| self.questions.values().any(|(of, _)| of == id);
        self.questions.get(&ask).map(|(_, who)| who).or_else(|| {
            let cutoff = self.seen.get(&ask).copied().unwrap_or(self.seq);
            self.asked.iter().filter(|(id, (at, _))| *at <= cutoff && !known(id)).map(|(_, (_, who))| who).max()
        })
    }
    /// It is another core: none of the questions there were is one of its.
    pub fn anew(&mut self) {
        self.questions.clear();
        self.seen.clear();
    }
    pub fn is_empty(&self) -> bool {
        self.asked.is_empty()
    }
}
