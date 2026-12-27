//! Whose each question of the core is that something in this window brought about. To the core all of it is the user's: which
//! script it was, only the window knows.

use std::collections::BTreeMap;

use deckhand_protocol::id::{AskId, RequestId};

/// Who can ask here. The more is the less trusted.
pub trait Trusted: Clone + Ord {}
impl<T: Clone + Ord> Trusted for T {}

/// Who asked for what, until its end is told.
#[derive(Debug)]
pub struct Askers<Who> {
    asked: BTreeMap<RequestId, Who>,
    questions: BTreeMap<AskId, (RequestId, Who)>,
}
impl<Who> Default for Askers<Who> {
    fn default() -> Self {
        Self { asked: BTreeMap::new(), questions: BTreeMap::new() }
    }
}
impl<Who: Trusted> Askers<Who> {
    pub fn asks(&mut self, id: RequestId, who: Who) {
        self.asked.insert(id, who);
    }
    /// The user is asked before this one goes on. It isn't over.
    pub fn is_asked(&mut self, id: RequestId, ask: AskId) {
        if let Some(who) = self.asked.get(&id) {
            self.questions.insert(ask, (id, who.clone()));
        }
    }
    /// It is over, and so is its question.
    pub fn ended(&mut self, id: RequestId) -> Option<Who> {
        self.questions.retain(|_, (of, _)| *of != id);
        self.asked.remove(&id)
    }
    /// Whose this question is. A question can be shown before it is known what it belongs to: then it is the least trusted's of
    /// all that wait without one. `None`: nothing of this window's can have brought it about.
    pub fn whose(&self, ask: AskId) -> Option<&Who> {
        let known = |id: &RequestId| self.questions.values().any(|(of, _)| of == id);
        self.questions.get(&ask).map(|(_, who)| who).or_else(|| self.asked.iter().filter(|(id, _)| !known(id)).map(|(_, who)| who).max())
    }
    /// It is another core: none of the questions there were is one of its.
    pub fn anew(&mut self) {
        self.questions.clear();
    }
    pub fn is_empty(&self) -> bool {
        self.asked.is_empty()
    }
}
