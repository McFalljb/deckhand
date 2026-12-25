//! Open documents: edits, undo, the crash journal, saving and the outline.
//!
//! **What others use** is in this file. A document is one for each file, whoever has it open and wherever. Its text and the
//! order of all edits are the core's; a client has a copy, sends its edits (`change`) and is told of those of the others
//! (`patch`). `open` says who has it open and when it goes. `text`, `edit` and `undo` know no documents.

mod change;
mod edit;
#[cfg(test)]
mod edit_cases;
mod open;
mod patch;
#[cfg(test)]
pub(crate) mod proofs;
mod text;
mod undo;

use std::{collections::BTreeMap, time::Duration};

use deckhand_files::save::{Saved, Why};
use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    authority::{Is, Target},
    command::{
        desk::{DocDecision, Done, UnsavedFate},
        files::{DiskHas, DiskState, LineEnd, OnDisk, unsaved},
    },
    error::{ErrorCode, Refusal},
    id::{DocId, TabId},
    limits::DOC_BYTES_MAX,
    number::Count,
    table::Table,
    text::{Line, Sha256},
    view::{DocRow, RecoverableRow, Recovery},
};
use deckhand_syntax::Language;
use sha2::Digest;

use crate::{
    engine::{
        Cx, Now, Outcome, Step, Unasked,
        command::stubs,
        io::{LinkId, Save},
        links, on,
    },
    limits::{CLIENT_WAIT, DOCS_LEFT_BYTES_MAX},
    model::{self, Domain, Model, place::Place, rows::state},
    views::See,
    workspace::{self, For},
};
use change::{HISTORY_BYTES_MAX, HISTORY_MAX};
use text::Text;
use undo::{Batch, GROUPS_MAX, Stack};

state! {
    pub struct Docs {
        open: Live<DocId, Doc>,
        /// Each batch by the revision that it made. (A row of its own: a list of them would be copied for each key.)
        history: Live<(DocId, Count), Batch>,
        /// Who is told of what becomes of a document, and in which tab they show it.
        views: Live<(DocId, LinkId, Option<TabId>), View>,
        /// The file of each tab that shows one: `shows`.
        shown: Live<TabId, Place>,
    }
}
#[derive(Debug)]
pub enum News {
    /// A save is over: which revision its file has now, or why it has something else.
    Saved { doc: DocId, rev: Result<Count, Refusal> },
}
impl Domain for Docs {
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        if let model::News::Links(links::News::Went(link)) = news {
            open::went(cx, *link);
        }
    }
    fn next(&self, _: Now) -> Option<Moment> {
        self.open.iter().filter(|(_, doc)| !doc.is_unsaved()).filter_map(|(_, doc)| doc.left).min().map(|left| left.after(CLIENT_WAIT))
    }
    fn due(cx: &mut Cx<'_>) {
        open::sweep(cx);
    }
    fn check(model: &Model) {
        model.docs.check();
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Doc {
    /// One more with each batch. (It comes first: two rows are compared by it, and only then by their texts.)
    rev: Count,
    /// The oldest text that an edit can still be of. `history` has every batch since.
    oldest: Count,
    /// What those take.
    history_bytes: usize,
    place: Place,
    text: Text,
    line_end: LineEnd,
    /// Its file isn't all UTF-8. What isn't is shown as `\u{fffd}`, so nobody changes this text or writes it anywhere.
    lossy: bool,
    saved: Option<Count>,
    /// What its text began from, or what was saved last. Only that is ever replaced.
    disk: OnDisk,
    /// Which revision is being saved, or waits for its place.
    saving: Option<Count>,
    tabs: Vec<TabId>,
    undo: Stack,
    redo: Stack,
    /// Since when nobody has it open, neither a client nor a tab.
    left: Option<Moment>,
}
/// Somebody's view of a document.
#[derive(Debug, Clone, PartialEq)]
struct View {
    /// The one of theirs that they type in.
    interactive: bool,
}

impl Doc {
    /// As it is in its file.
    fn new(place: Place, text: Text, rev: Count, line_end: LineEnd, disk: OnDisk) -> Self {
        let (undo, redo) = Default::default();
        Self { rev, oldest: rev, history_bytes: 0, place, text, line_end, lossy: false, saved: Some(rev), disk, saving: None, tabs: vec![], undo, redo, left: None }
    }
    fn is_unsaved(&self) -> bool {
        unsaved(self.rev, self.saved)
    }
}
impl Docs {
    /// Those that nobody has open any more once this tab is closed, if their text isn't saved. (For a moment there can be two:
    /// the tab shows another file, and somebody still has the one before.)
    pub fn lost_with(&self, tab: TabId) -> Vec<DocId> {
        let only_there = |id: DocId| !self.views.iter().any(|((of, _, at), _)| *of == id && *at != Some(tab));
        self.open.iter().filter(|(id, doc)| doc.tabs == [tab] && doc.is_unsaved() && only_there(**id)).map(|(id, _)| *id).collect()
    }
    pub fn is_shown_in(&self, tab: TabId) -> bool {
        self.open.iter().any(|(_, doc)| doc.tabs.contains(&tab))
    }

    fn doc(&self, id: DocId) -> Result<&Doc, Refusal> {
        self.open.get(&id).ok_or_else(|| Refusal::new(ErrorCode::NotFound, "This document isn't open. Open it with `attach`."))
    }
    fn at(&self, place: &Place) -> Option<DocId> {
        self.open.iter().find(|(_, doc)| doc.place == *place).map(|(id, _)| *id)
    }
    /// Whether anybody has it open.
    fn is_had(&self, id: DocId) -> bool {
        !self.open.get(&id).is_none_or(|doc| doc.tabs.is_empty()) || self.views.iter().any(|((of, ..), _)| *of == id)
    }
    /// Every batch after this revision, which isn't older than `oldest`.
    fn since(&self, id: DocId, rev: Count) -> Vec<(u64, &Batch)> {
        let now = self.open.get(&id).map_or(0, |doc| doc.rev.get());
        let batch = |rev: u64| (rev, self.history.get(&(id, Count::new(rev).expect("it was one"))).expect("the history has it"));
        (rev.get() + 1..=now).map(batch).collect()
    }
    /// What it takes, with its history.
    fn bytes(&self, id: DocId) -> usize {
        self.open.get(&id).map_or(0, |doc| doc.text.len() + doc.history_bytes)
    }

    fn check(&self) {
        let mut left = 0;
        let mut history = 0;
        for (id, doc) in self.open.iter() {
            doc.text.check();
            assert!(doc.text.len() as u64 <= DOC_BYTES_MAX, "{id} is too large");
            let batches = doc.rev.get() - doc.oldest.get();
            let since = self.since(*id, doc.oldest);
            assert!(batches <= HISTORY_MAX && since.len() as u64 == batches, "{id} has a gap in its history");
            assert_eq!(doc.history_bytes, since.iter().map(|(_, batch)| batch.bytes()).sum::<usize>(), "{id} counts what its history takes wrong");
            assert!(doc.history_bytes <= HISTORY_BYTES_MAX || batches == 1, "the history of {id} takes too much");
            assert!(doc.undo.len() <= GROUPS_MAX && doc.redo.len() <= GROUPS_MAX, "{id} has too much to undo");
            assert_eq!(doc.left.is_none(), self.is_had(*id), "{id} doesn't know whether anybody has it open");
            assert!(doc.saved.is_none_or(|saved| saved <= doc.rev), "{id} was saved before it was written");
            assert!(!doc.lossy || doc.rev == doc.oldest, "{id} was changed, and its text isn't what its file has");
            assert!(doc.left.is_none() || doc.is_unsaved() || batches > 0, "{id} is there for nobody");
            history += batches as usize;
            left += if doc.left.is_some() && !doc.is_unsaved() { self.bytes(*id) } else { 0 };
        }
        assert_eq!(self.history.len(), history, "a batch belongs to no document");
        assert!(left <= DOCS_LEFT_BYTES_MAX, "documents that nobody has open take {left} bytes");
        let mut typed_in = BTreeMap::new();
        for ((id, link, tab), view) in self.views.iter() {
            assert!(self.open.get(id).is_some_and(|doc| tab.is_none_or(|tab| doc.tabs.contains(&tab))), "a view of {id} that it doesn't know");
            assert!(!view.interactive || typed_in.insert((id, link), tab).is_none(), "{link:?} types in two views of {id}");
        }
    }

    #[cfg(test)]
    pub(crate) fn put(&mut self, id: DocId, place: Place, text: &str, rev: u32, disk: OnDisk, tab: TabId) {
        let saving = self.open.get(&id).and_then(|doc| doc.saving);
        let doc = Doc::new(place, Text::new(text), rev.into(), LineEnd::Lf, disk);
        self.open.insert(id, Doc { saved: None, saving, tabs: vec![tab], ..doc });
    }
}

/// Which file a tab shows, as whoever makes the tab knows. `doc.open` finds it by that.
pub fn shows(cx: &mut Cx<'_>, tab: TabId, file: Place) {
    cx.model.docs.shown.insert(tab, file);
}

/// What a command about a file is about, if this caller may get at it.
fn about_place(cx: &Cx<'_>, place: &Place, what: For) -> Result<Target, Refusal> {
    workspace::reach(cx.model, cx.caller, place, what).map(|it| Target::new(it.at, Is::Thing { started: false, taken_over: false }))
}
fn about(cx: &Cx<'_>, id: DocId, what: For) -> Result<Target, Refusal> {
    about_place(cx, &cx.model.docs.doc(id)?.place, what)
}
fn is_readonly(see: &See<'_>, doc: &Doc) -> bool {
    doc.lossy || workspace::reach(see.model, see.who, &doc.place, For::Write).map_or(true, |it| it.readonly)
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
    if doc.lossy {
        return Err(Refusal::new(ErrorCode::NoAccess, format!("{} isn't all UTF-8, so it can only be read here.", cx.see().named(&doc.place))));
    }
    let (rev, text) = (doc.rev, doc.text.bytes());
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
        open::written(cx, self.doc);
        Ok(Done {}.into())
    }
}

impl Unasked for Saving {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model.docs.open.get(&self.doc).is_some_and(|doc| doc.saving == Some(self.rev))
    }
}

/// A tab is gone, and with it every document that only it showed. Whoever closes it has asked about `lost_with` before.
pub fn let_go(cx: &mut Cx<'_>, tab: TabId) {
    open::let_go(cx, tab);
}

pub fn docs(see: &See<'_>) -> Option<Table<DocId, DocRow>> {
    let row = |(id, doc): (&DocId, &Doc)| {
        // (whoever may not read it doesn't hear of it)
        workspace::reach(see.model, see.who, &doc.place, For::Read).ok()?;
        let readonly = is_readonly(see, doc);
        let row = DocRow {
            doc: *id,
            path: see.file(&doc.place),
            rev: doc.rev,
            // (D2 looks at the disk)
            disk: DiskState::Same,
            line_end: doc.line_end,
            readonly,
            tabs: doc.tabs.clone(),
            // (there is no crash journal yet, so nothing is kept)
            recovery: if readonly { Recovery::ReadOnly } else { Recovery::NoRoom },
            saved: doc.saved,
            language: Language::for_path(doc.place.name()).map(|language| Line::cleaned(language.name())),
            checkout: None,
        };
        Some((*id, row))
    };
    Some(Table(see.model.docs.open.iter().filter_map(row).collect()))
}
pub fn recoverable(_: &See<'_>) -> Option<Table<String, RecoverableRow>> {
    None
}

stubs! {
    files: DocSave DocReload DocKeep DocCompare DocRecover DocImage DocState;
}
