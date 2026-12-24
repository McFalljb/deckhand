//! Open documents: edits, undo, the crash journal, saving and the outline.

use std::sync::Arc;

use deckhand_protocol::{
    command::{
        desk::{DocDecision, Done, UnsavedFate},
        files::unsaved,
    },
    error::{ErrorCode, Refusal},
    id::{DocId, TabId},
    number::Count,
    table::Table,
    view::{DocRow, RecoverableRow},
};

use crate::{
    engine::{Cx, Outcome, Step, command::stubs, on},
    model::{Domain, place::Place, rows::state},
    views::See,
};

state! {
    pub struct Docs {
        open: Live<DocId, Doc>,
    }
}
#[derive(Debug)]
pub enum News {
    /// A save is over: which text its file has now, or why it has another.
    Saved { doc: DocId, rev: Result<Count, Refusal> },
}
impl Domain for Docs {}

#[derive(Debug, Clone, PartialEq)]
pub struct Doc {
    place: Place,
    text: Arc<str>,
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
    pub(crate) fn put(&mut self, id: DocId, place: Place, text: &str, rev: u32, tab: TabId) {
        self.open.insert(id, Doc { place, text: text.into(), rev: rev.into(), saved: None, tabs: vec![tab] });
    }
}

/// What the user decided about a document's unsaved text. Only for the very text they saw.
pub fn decided(cx: &Cx<'_>, id: DocId, by: &[DocDecision]) -> Result<UnsavedFate, Refusal> {
    let doc = cx.model.docs.open.get(&id).ok_or_else(|| Refusal::new(ErrorCode::NotFound, "This document isn't open."))?;
    let decision = by.iter().find(|it| it.doc == id && it.rev == doc.rev);
    decision.map(|it| it.then).ok_or_else(|| Refusal::new(ErrorCode::UnsavedChanges, format!("{} has changes that aren't saved.", cx.see().named(&doc.place))))
}

/// Writes its text to its file. `Saved` follows.
pub fn save(cx: &mut Cx<'_>, id: DocId) -> Result<(), Refusal> {
    let Some(Doc { place, text, rev, .. }) = cx.model.docs.open.get(&id).cloned() else { return Ok(()) };
    cx.begin(on::save(&place, Arc::<[u8]>::from(text)), Saving { doc: id, rev })
}
/// It is a unit of its own, and refuses nothing: so nothing takes back what is known of the file.
#[derive(Debug, Clone)]
struct Saving {
    doc: DocId,
    rev: Count,
}
impl Step for Saving {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        let rev = came.map(|()| self.rev);
        if let Ok(rev) = rev
            && let Some(doc) = cx.model.docs.open.change(&self.doc)
        {
            doc.saved = Some(rev);
        }
        cx.tell(News::Saved { doc: self.doc, rev });
        Ok(Done {}.into())
    }
}

/// A tab is gone, and with it every document that only it showed.
pub fn let_go(cx: &mut Cx<'_>, tab: TabId) {
    let docs = &mut cx.model.docs;
    docs.open.change_each(|_, doc| doc.tabs.retain(|it| *it != tab));
    docs.open.remove_each(|_, doc| doc.tabs.is_empty());
}

pub fn docs(_: &See<'_>) -> Option<Table<DocId, DocRow>> {
    None
}
pub fn recoverable(_: &See<'_>) -> Option<Table<String, RecoverableRow>> {
    None
}

stubs! {
    files: DocOpen DocEdit DocSave DocReload DocKeep DocCompare DocUndo DocRedo DocClose DocRecover DocImage DocState DocGoto DocWrap DocViewSource DocScroll;
}
