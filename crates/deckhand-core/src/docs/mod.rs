//! Open documents: edits, undo, the crash journal, saving and the outline.

use deckhand_protocol::{
    command::{
        desk::{DocDecision, UnsavedFate},
        files::unsaved,
    },
    error::{ErrorCode, Refusal},
    id::{DocId, TabId},
    number::Count,
    text::HostPath,
};

use crate::{
    engine::Cx,
    model::{Domain, rows::state},
};

state! {
    pub struct Docs {
        open: Live<DocId, Doc>,
    }
}
pub enum News {}
impl Domain for Docs {}

#[derive(Debug, Clone, PartialEq)]
pub struct Doc {
    path: HostPath,
    text: String,
    rev: Count,
    saved: Option<Count>,
    tabs: Vec<TabId>,
}

impl Docs {
    /// The one that nobody has open any more once this tab is closed, if its text isn't saved.
    pub fn lost_with(&self, tab: TabId) -> Option<DocId> {
        self.open.iter().find(|(_, doc)| doc.tabs == [tab] && unsaved(doc.rev, doc.saved)).map(|(id, _)| *id)
    }
    pub fn is_shown_in(&self, tab: TabId) -> bool {
        self.open.iter().any(|(_, doc)| doc.tabs.contains(&tab))
    }
    #[cfg(test)]
    pub(crate) fn put(&mut self, id: DocId, path: HostPath, text: &str, rev: u32, tab: TabId) {
        self.open.insert(id, Doc { path, text: text.into(), rev: rev.into(), saved: None, tabs: vec![tab] });
    }
}

/// Does what the user decided about a document's unsaved text. Only for the very text they saw.
pub fn settle(cx: &mut Cx<'_>, id: DocId, decided: &[DocDecision]) -> Result<(), Refusal> {
    let docs = &mut cx.model.docs;
    let Some(doc) = docs.open.get(&id).cloned() else { return Ok(()) };
    let Some(decision) = decided.iter().find(|it| it.doc == id && it.rev == doc.rev) else {
        return Err(Refusal::new(ErrorCode::UnsavedChanges, format!("{} has changes that aren't saved.", doc.path)));
    };
    if decision.then == UnsavedFate::Save {
        cx.save(doc.path.as_str().as_ref(), doc.text.as_bytes())?;
        cx.model.docs.open.change(&id).expect("it is open").saved = Some(doc.rev);
    }
    Ok(())
}

/// A tab is gone, and with it every document that only it showed.
pub fn let_go(cx: &mut Cx<'_>, tab: TabId) {
    let docs = &mut cx.model.docs;
    docs.open.change_each(|_, doc| doc.tabs.retain(|it| *it != tab));
    let nobodys: Vec<_> = docs.open.iter().filter(|(_, doc)| doc.tabs.is_empty()).map(|(id, _)| *id).collect();
    nobodys.iter().for_each(|id| drop(docs.open.remove(id)));
}
