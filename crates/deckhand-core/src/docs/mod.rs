//! Open documents: edits, undo, the crash journal, saving and the outline.

use std::{sync::Arc, time::Duration};

use deckhand_files::save::{Saved, Why};
use deckhand_protocol::{
    command::{
        desk::{DocDecision, Done, UnsavedFate},
        files::{DiskHas, OnDisk, unsaved},
    },
    error::{ErrorCode, Refusal},
    id::{DocId, TabId},
    number::Count,
    table::Table,
    text::Sha256,
    view::{DocRow, RecoverableRow},
};
use sha2::Digest;

use crate::{
    engine::{Cx, Outcome, Step, Unasked, command::stubs, io::Save, on},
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
    /// A save is over: which revision its file has now, or why it has something else.
    Saved { doc: DocId, rev: Result<Count, Refusal> },
}
impl Domain for Docs {}

#[derive(Debug, Clone, PartialEq)]
pub struct Doc {
    place: Place,
    text: Arc<str>,
    rev: Count,
    saved: Option<Count>,
    /// What its text began from, or what was saved last. Only that is ever replaced.
    disk: OnDisk,
    /// Which revision is being saved, or waits for its place.
    saving: Option<Count>,
    tabs: Vec<TabId>,
}

impl Docs {
    /// The one that nobody has open any more once this tab is closed, if its text isn't saved.
    pub fn lost_with(&self, tab: TabId) -> Option<DocId> {
        self.open.iter().find(|(_, doc)| doc.tabs == [tab] && unsaved(doc.rev, doc.saved)).map(|(id, _)| *id)
    }
    /// Those with text that isn't in their files.
    pub fn unsaved(&self) -> impl Iterator<Item = DocId> {
        self.open.iter().filter(|(_, doc)| unsaved(doc.rev, doc.saved)).map(|(id, _)| *id)
    }
    pub fn is_shown_in(&self, tab: TabId) -> bool {
        self.open.iter().any(|(_, doc)| doc.tabs.contains(&tab))
    }
    #[cfg(test)]
    pub(crate) fn put(&mut self, id: DocId, place: Place, text: &str, rev: u32, disk: OnDisk, tab: TabId) {
        let saving = self.open.get(&id).and_then(|doc| doc.saving);
        self.open.insert(id, Doc { place, text: text.into(), rev: rev.into(), saved: None, disk, saving, tabs: vec![tab] });
    }
}

/// What the user decided about a document's unsaved text. Only for the very text they saw.
pub fn decided(cx: &Cx<'_>, id: DocId, by: &[DocDecision]) -> Result<UnsavedFate, Refusal> {
    let doc = cx.model.docs.open.get(&id).ok_or_else(|| Refusal::new(ErrorCode::NotFound, "This document isn't open."))?;
    let decision = by.iter().find(|it| it.doc == id && it.rev == doc.rev);
    decision.map(|it| it.then).ok_or_else(|| Refusal::new(ErrorCode::UnsavedChanges, format!("{} has changes that aren't saved.", cx.see().named(&doc.place))))
}

/// How long somebody waits for `News::Saved`. It always comes: a save that takes too long is given up before that.
pub const SAVE_WAIT: Duration = Duration::from_secs(120);

/// Writes its text to its file. `News::Saved` follows, maybe of an older revision that is being saved already.
pub fn save(cx: &mut Cx<'_>, id: DocId) -> Result<(), Refusal> {
    let Some(doc) = cx.model.docs.open.get(&id).filter(|doc| doc.saving.is_none()) else { return Ok(()) };
    let (rev, text) = (doc.rev, Arc::<[u8]>::from(doc.text.clone()));
    let hash = Sha256(sha2::Sha256::digest(&text).into());
    let work = Save { to: doc.place.clone(), text, instead_of: doc.disk.clone() };
    cx.begin(on::work(work), Saving { doc: id, rev, hash })?;
    cx.model.docs.open.change(&id).expect("just seen").saving = Some(rev);
    Ok(())
}
/// Its text isn't wanted any more. A save that waits for its place is taken back, and whoever waits for it is told. Whether
/// there is one that has begun: `News::Saved` follows then.
pub fn discard(cx: &mut Cx<'_>, id: DocId) -> bool {
    let Some(saving) = cx.model.docs.open.get(&id).and_then(|doc| doc.saving) else { return false };
    if !cx.is_queued(|step: &Saving| step.doc == id && step.rev == saving) {
        return true;
    }
    cx.model.docs.open.change(&id).expect("just seen").saving = None;
    cx.tell(News::Saved { doc: id, rev: Err(Refusal::new(ErrorCode::Cancelled, "Its text was discarded.")) });
    false
}
/// It is a unit of its own, and refuses nothing: so nothing takes back what is known of the file.
#[derive(Debug, Clone, PartialEq)]
struct Saving {
    doc: DocId,
    rev: Count,
    hash: Sha256,
}
impl Step for Saving {
    type Came = Saved;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Saved, Refusal>) -> Outcome<Done> {
        if cx.model.docs.open.get(&self.doc).is_some_and(|doc| doc.saving != Some(self.rev)) {
            // (it was taken back)
            return Ok(Done {}.into());
        }
        let name = cx.model.docs.open.get(&self.doc).map_or(String::new(), |doc| cx.see().named(&doc.place));
        let rev = match came {
            // (what may not survive a power cut stays in the crash journal, too)
            Ok(Saved::Saved(_) | Saved::NotKept(..)) => Ok(self.rev),
            Ok(Saved::Untouched(Why::Changed)) => Err(Refusal::new(ErrorCode::Conflict, format!("Another program changed {name}. Nothing was written."))),
            Ok(Saved::Untouched(Why::ReadOnly)) => Err(Refusal::new(ErrorCode::NoAccess, format!("{name} can't be written to."))),
            Ok(Saved::Untouched(Why::TooLarge)) => Err(Refusal::new(ErrorCode::TooLarge, format!("{name} would be too large."))),
            Ok(Saved::Untouched(Why::Failed(why))) => Err(Refusal::new(ErrorCode::NoAccess, format!("{name} wasn't saved: {why}"))),
            Ok(Saved::KeptBeside(beside, _)) => Err(Refusal::new(ErrorCode::Conflict, format!("Another program wrote {name} at the same moment. The other text is in {}.", beside.display()))),
            Err(refusal) => Err(refusal),
        };
        if let Some(doc) = cx.model.docs.open.change(&self.doc) {
            doc.saving = None;
            if rev.is_ok() {
                (doc.saved, doc.disk) = (Some(self.rev), OnDisk::File(DiskHas { hash: self.hash }));
            }
        }
        cx.tell(News::Saved { doc: self.doc, rev });
        Ok(Done {}.into())
    }
}

impl Unasked for Saving {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model.docs.open.get(&self.doc).is_some_and(|doc| doc.saving == Some(self.rev))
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
    files: DocOpen DocEdit DocSave DocReload DocKeep DocCompare DocUndo DocRedo DocClose DocRecover DocImage DocState;
}
