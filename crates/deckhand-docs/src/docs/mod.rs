//! Open documents: edits, undo, the crash journal, saving and the outline.
//!
//! **What others use** is in this file. A document is one for each file, whoever has it open and wherever. Its text and the
//! order of all edits are the core's; a client has a copy, sends its edits (`change`) and is told of those of the others
//! (`patch`). `open` says who has it open and when it goes. `text`, `edit` and `undo` know no documents.

mod change;
mod disk;
mod edit;
#[cfg(test)]
mod edit_cases;
mod journal;
mod open;
mod patch;
#[cfg(test)]
mod proofs;
mod recover;
mod save;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod text;
mod undo;

use std::collections::BTreeMap;

use deckhand_files::acts::Id;
use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    authority::{Is, Target},
    caller::Caller,
    command::{
        desk::{DocDecision, UnsavedFate},
        files::{LineEnd, OnDisk, unsaved},
    },
    error::{ErrorCode, Refusal},
    id::{DocId, TabId},
    limits::DOC_BYTES_MAX,
    number::Count,
    policy::Reach,
    table::Table,
    text::{Line, Sha256},
    view::{DocRow, Recovery, ViewName, Views},
};
use deckhand_syntax::Language;

use crate::{
    engine::{
        Cx, Now, UnitNo, Warning,
        above::{self, ForEngine},
        command::{commands, stubs},
        io::{LinkId, files::SignIn},
        links,
    },
    limits::{CLIENT_WAIT, DOCS_LEFT_BYTES_MAX},
    model::{self, Domain, Model, place::Place, rows::state},
    views::See,
    workspace::{self, For, Opened, Reached},
};
use change::{Author, HISTORY_BYTES_MAX, HISTORY_MAX};
use disk::Look;
pub use journal::{END as RECOVERY_END, Kept, are_kept, hurry, recovery_header, takes_over};
pub use open::discard_for_update;
pub use recover::recoverable;
pub use save::{ExpectedFolders, SAVE_WAIT, discard, save};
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
        /// Every copy of a text, by its name: `journal`.
        copies: Live<String, journal::Copy>,
        /// Those of earlier cores are read.
        is_scanned: Live<(), ()>,
        /// A job of `journal` is at the drive: one at a time.
        is_at_drive: Live<(), ()>,
    }
}
#[derive(Debug)]
pub enum News {
    /// A save is over: which revision its file has now, or why it has something else.
    Saved { doc: DocId, real: Place, rev: Result<Count, Refusal> },
}
/// What it does for the engine.
pub const FOR_ENGINE: above::Texts = above::Texts { unsaved: |model| model[Docs].unsaved().collect(), decided };
impl Domain for Docs {
    const FOR_ENGINE: ForEngine = ForEngine::Texts(FOR_ENGINE);
    commands! { DocOpen DocEdit DocSave DocReload DocKeep DocCompare DocUndo DocRedo DocClose DocRecover DocImage DocState }
    fn view(view: ViewName, see: &See<'_>, into: &mut Views) {
        match view {
            ViewName::Docs => into.docs = docs(see),
            ViewName::Recoverable => into.recoverable = recoverable(see),
            _ => {}
        }
    }
    fn start(cx: &mut Cx<'_>) {
        recover::scan(cx);
    }
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        if let Some(links::News::Went(link)) = news.of() {
            open::went(cx, *link);
        }
        if let Some(workspace::News::Moved { from, to }) = news.of() {
            let moved = |at: &Place| from.way_to(at).and_then(|way| to.inside(way));
            let mut changed = vec![];
            let mut aliases = BTreeMap::new();
            let unit = cx.unit();
            cx.model[Docs].open.change_each(|id, doc| {
                if let Some(real) = moved(&doc.opened.real) {
                    if doc.place != doc.opened.real {
                        aliases.insert(doc.place.clone(), real.clone());
                    }
                    doc.place = real.clone();
                    doc.opened.real = real;
                    doc.settled = unit;
                    changed.push(*id);
                } else if let Some(path) = moved(&doc.place) {
                    doc.place = path;
                }
            });
            cx.model[Docs].shown.change_each(|_, at| {
                if let Some(new) = aliases.get(at).cloned().or_else(|| moved(at)) {
                    *at = new;
                }
            });
            for id in changed {
                journal::changed(cx, id);
            }
            disk::follow(cx);
        }
        if let Some(workspace::News::OnDisk(folders)) = news.of() {
            disk::heard(cx, folders);
        }
    }
    fn next(model: &Model, _: Now) -> Option<Moment> {
        let left = model[Docs].open.iter().filter(|(_, doc)| !doc.is_unsaved()).filter_map(|(_, doc)| doc.left).min().map(|left| left.after(CLIENT_WAIT));
        left.into_iter().chain(journal::next(model)).chain(disk::next(&model[Docs])).min()
    }
    /// What is neither in its file nor on the drive is nowhere else.
    fn keeps_awake(model: &Model, _: Now) -> bool {
        journal::are_kept(model) != Kept::All
    }
    fn due(cx: &mut Cx<'_>) {
        open::sweep(cx);
        journal::due(cx);
        disk::due(cx);
    }
    fn check(model: &Model) {
        model[Docs].check();
        journal::check(model);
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
    /// What was there when it was opened.
    opened: Opened,
    text: Text,
    line_end: LineEnd,
    /// Its file isn't all UTF-8. What isn't is shown as `\u{fffd}`, so nobody changes this text or writes it anywhere.
    lossy: bool,
    saved: Option<Count>,
    /// It was saved, on a disk that can't promise to keep it (`Saved::NotKept`). So it needs a copy until it is another text. **What can still
    /// be lost:** once this core has ended the copy goes as soon as the file can be synced, and if the disk only says that it has it, or this
    /// document has to go before that for want of room, a power cut right then takes the text. The same goes
    /// for the saved text once newer text was typed over it and thrown away: after *Reload* for a moment, after *Close* until the disk has it.
    unsure: Option<Count>,
    /// What its text began from, or what was saved last. Only that is ever replaced.
    disk: OnDisk,
    /// What its file had when somebody looked last, and which thing that was.
    seen: OnDisk,
    is: Option<Id>,
    look: Look,
    /// Which revision is being saved, or waits for its place.
    saving: Option<Count>,
    /// The last one that was to be saved, and its text, as long as nobody knows whether the file has it.
    tried: Option<(Count, Sha256)>,
    /// When the last save ended. What somebody began to read before that says nothing.
    settled: UnitNo,
    journal: journal::Journal,
    undo: Stack,
    redo: Stack,
    /// Since when nobody has it open: `Docs::who_has`.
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
        let opened = Opened { real: place.clone(), sign_in: SignIn::No };
        let (look, settled, journal) = Default::default();
        let seen = disk.clone();
        Self {
            rev,
            oldest: rev,
            history_bytes: 0,
            place,
            opened,
            text,
            line_end,
            lossy: false,
            saved: Some(rev),
            unsure: None,
            disk,
            seen,
            is: None,
            look,
            saving: None,
            tried: None,
            settled,
            journal,
            undo,
            redo,
            left: None,
        }
    }
    /// Whether this caller gets at it.
    fn reach(&self, model: &Model, who: &Caller, what: For) -> Result<Reached, Refusal> {
        workspace::reach_opened(model, who, &self.place, &self.opened, what)
    }
    fn is_unsaved(&self) -> bool {
        unsaved(self.rev, self.saved)
    }
}
impl Docs {
    /// Those that nobody has open any more once this tab is closed, if their text isn't saved. (For a moment there can be two:
    /// the tab shows another file, and somebody still has the one before.)
    pub fn lost_with(&self, tab: TabId) -> Vec<DocId> {
        self.lost_with_tabs(&[tab])
    }
    /// Those that nobody has open any more once all of these tabs are closed, if their text isn't saved.
    pub fn lost_with_tabs(&self, tabs: &[TabId]) -> Vec<DocId> {
        let only_there = |id: DocId| self.is_had(id) && self.who_has(id).all(|(_, at)| at.is_some_and(|tab| tabs.contains(&tab)));
        self.open.iter().filter(|(id, doc)| doc.is_unsaved() && only_there(**id)).map(|(id, _)| *id).collect()
    }
    /// Those with text that isn't in their files.
    pub fn unsaved(&self) -> impl Iterator<Item = DocId> {
        self.unsaved_revisions().map(|(id, _)| id)
    }
    /// What an update may ask the user to discard. A later edit needs a new decision.
    pub fn unsaved_revisions(&self) -> impl Iterator<Item = (DocId, Count)> {
        self.open.iter().filter(|(_, doc)| doc.is_unsaved()).map(|(id, doc)| (*id, doc.rev))
    }
    /// A dirty preview stays even if another tab has the same document open.
    pub fn unsaved_in(&self, tab: TabId) -> Vec<DocId> {
        self.unsaved().filter(|id| self.who_has(*id).any(|(_, at)| at == Some(tab))).collect()
    }
    pub fn is_shown_in(&self, tab: TabId) -> bool {
        self.open.iter().any(|(id, _)| self.who_has(*id).any(|(_, at)| at == Some(tab)))
    }

    fn doc(&self, id: DocId) -> Result<&Doc, Refusal> {
        self.open.get(&id).ok_or_else(|| Refusal::new(ErrorCode::NotFound, "This document isn't open. Open it with `attach`."))
    }
    /// The document that a tab shows, once a client has opened its text.
    pub fn in_tab(&self, tab: TabId) -> Option<DocId> {
        self.at(self.shown.get(&tab)?)
    }
    fn at(&self, place: &Place) -> Option<DocId> {
        self.open.iter().find(|(_, doc)| doc.place == *place).map(|(id, _)| *id)
    }
    /// Which one is of this file: by the name that it was opened with, or because both names are one file.
    fn which(&self, file: &disk::Read) -> Option<DocId> {
        let is_it = |doc: &Doc| doc.place == file.place || doc.is == Some(file.is) || doc.opened.real == file.opened.real;
        self.open.iter().find(|(_, doc)| is_it(doc)).map(|(id, _)| *id)
    }
    /// Who has it open: every view that a client has of it, and every tab that shows its file, whether a client is there or not.
    fn who_has(&self, id: DocId) -> impl Iterator<Item = (Option<LinkId>, Option<TabId>)> {
        let views = self.views.iter().filter(move |((of, ..), _)| *of == id).map(|((_, link, tab), _)| (Some(*link), *tab));
        views.chain(self.tabs(id).map(|tab| (None, Some(tab))))
    }
    fn is_had(&self, id: DocId) -> bool {
        self.who_has(id).next().is_some()
    }
    /// The tabs that show its file.
    fn tabs(&self, id: DocId) -> impl Iterator<Item = TabId> {
        self.open.get(&id).into_iter().flat_map(|doc| self.tabs_of(&doc.place))
    }
    fn tabs_of(&self, place: &Place) -> impl Iterator<Item = TabId> {
        self.shown.iter().filter(move |(_, file)| *file == place).map(|(tab, _)| *tab)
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
            assert!(doc.left.is_none() || doc.needs_copy() || batches > 0, "{id} is there for nobody");
            history += batches as usize;
            left += if doc.left.is_some() && !doc.is_unsaved() { self.bytes(*id) } else { 0 };
        }
        assert_eq!(self.history.len(), history, "a batch belongs to no document");
        assert!(left <= DOCS_LEFT_BYTES_MAX, "documents that nobody has open take {left} bytes");
        let mut typed_in = BTreeMap::new();
        for ((id, link, tab), view) in self.views.iter() {
            assert!(self.open.get(id).is_some(), "a view of {id}, which isn't open");
            assert!(!view.interactive || typed_in.insert((id, link), tab).is_none(), "{link:?} types in two views of {id}");
        }
    }
}

/// Which file a tab shows, as whoever makes the tab knows. `doc.open` finds it by that.
pub fn shows(cx: &mut Cx<'_>, tab: TabId, file: Place) {
    open::shows(cx, tab, file);
}

/// What a command about a file is about, if this caller may get at it.
fn about_place(cx: &Cx<'_>, place: &Place, what: For) -> Result<Target, Refusal> {
    workspace::reach(cx.model, cx.caller, place, what).map(target)
}
fn target(reached: Reached) -> Target {
    Target::new(reached.at, Is::Thing { started: false, taken_over: false })
}
fn about(cx: &Cx<'_>, id: DocId, what: For) -> Result<Target, Refusal> {
    cx.model[Docs].doc(id)?.reach(cx.model, cx.caller, what).map(target)
}
/// For what a command was about that has begun: this is asked again after each wait, and by then it can have gone by itself.
fn gone_since() -> Target {
    Target { harmless: true, ..Target::new(Reach::OwnSession, Is::Thing { started: true, taken_over: false }) }
}
fn language(doc: &Doc) -> Option<Line> {
    Language::for_path(doc.place.name()).map(|language| Line::cleaned(language.name()))
}
fn is_readonly(see: &See<'_>, doc: &Doc) -> bool {
    doc.lossy || doc.reach(see.model, see.who, For::Write).map_or(true, |it| it.readonly)
}

/// What was decided about a document's unsaved text. Only for the very text they saw, and only by whoever `may_decide`.
pub fn decided(cx: &Cx<'_>, id: DocId, by: &[DocDecision]) -> Result<UnsavedFate, Refusal> {
    let doc = cx.model[Docs].doc(id)?;
    let then = by.iter().find(|it| it.doc == id && it.rev == doc.rev).map(|it| it.then);
    may_decide(cx, id, then)?;
    then.ok_or_else(|| Refusal::new(ErrorCode::UnsavedChanges, format!("{} has changes that aren't saved.", cx.see().named(&doc.place))))
}
/// Whether the caller may do that with its unsaved text. Whoever may not even read it is told no name. To save it is to write its file,
/// and to throw it away is to change the text, so they have to be somebody who may. And only the user throws away what somebody else
/// wrote. **Whoever sits here can always give up what is open here,** whatever has become of its project: else nothing would close it.
fn may_decide(cx: &Cx<'_>, id: DocId, then: Option<UnsavedFate>) -> Result<(), Refusal> {
    let doc = cx.model[Docs].doc(id)?;
    let is_here = *cx.caller == Caller::UserHere {};
    if !is_here {
        about(cx, id, For::Read)?;
    }
    if then == Some(UnsavedFate::Save) || then.is_some() && !is_here {
        change::may_write(cx, id)?;
    }
    // (a link is another client each time, and an agent is still the same one. All scripts have one name)
    let run = matches!(cx.caller, Caller::Script {}).then(|| Author::of(cx).by);
    let is_theirs = |batch: &Batch| batch.caller == *cx.caller && run.is_none_or(|run| batch.by == run);
    let wrote_all = |saved: Count| saved >= doc.oldest && cx.model[Docs].since(id, saved).iter().all(|(_, batch)| is_theirs(batch));
    if then != Some(UnsavedFate::Discard) || cx.caller.is_user() || doc.saved.is_some_and(wrote_all) {
        return Ok(());
    }
    Err(Refusal::new(ErrorCode::NoAccess, format!("{} has changes of somebody else that aren't saved. Only the user can give them up.", cx.see().named(&doc.place))))
}

/// The texts in a folder that aren't saved: whoever isn't at this machine gets at them no more once nobody works there.
pub struct InFolders;
impl workspace::Above for InFolders {
    fn unsaved_in(&self, cx: &Cx<'_>, folder: &Place) -> Option<Warning> {
        let docs = cx.model[Docs].open.iter().filter(|(_, doc)| (doc.is_unsaved() || doc.saving.is_some()) && (folder.way_to(&doc.place).is_some() || folder.way_to(&doc.opened.real).is_some()));
        let warning = |(id, doc): (&DocId, &Doc)| Warning::new(&(id, doc.rev), format!("{} has changes that aren't saved.", cx.see().named(&doc.place)));
        Warning::all(docs.map(warning))
    }
}

/// Whoever has rules for what a file may say, and stands above `docs`: job notes, a harness's settings. A core is given all of them at its
/// start: `AllRules`.
pub trait Rules: Sync {
    /// `Err`: this text isn't saved there, and why. The place is the real one, and `replacing` is the disk revision being replaced.
    /// On success the worker must still verify the folders on which that decision depended.
    fn may_say(&self, cx: &Cx<'_>, file: &Place, replacing: &OnDisk, text: &[u8]) -> Result<ExpectedFolders, Refusal>;
}
/// One of `engine::above::Above::others`. Whoever puts a core together makes it, and only this domain sees who is in it.
pub struct AllRules(&'static [&'static dyn Rules]);
impl AllRules {
    pub const fn new(all: &'static [&'static dyn Rules]) -> Self {
        Self(all)
    }
}

/// A tab is gone, and with it every document that only it showed. Whoever closes it has asked about `lost_with` before.
pub fn let_go(cx: &mut Cx<'_>, tab: TabId) {
    open::let_go(cx, tab);
}

pub fn docs(see: &See<'_>) -> Option<Table<DocId, DocRow>> {
    let row = |(id, doc): (&DocId, &Doc)| {
        // (whoever may not read it doesn't hear of it)
        doc.reach(see.model, see.who, For::Read).ok()?;
        let readonly = is_readonly(see, doc);
        let row = DocRow {
            doc: *id,
            path: see.file(&doc.place),
            rev: doc.rev,
            disk: doc.state(),
            line_end: doc.line_end,
            readonly,
            tabs: see.model[Docs].tabs(*id).collect(),
            recovery: if readonly && !doc.is_unsaved() { Recovery::ReadOnly } else { doc.recovery(see.model) },
            saved: doc.saved,
            language: language(doc),
            checkout: None,
        };
        Some((*id, row))
    };
    Some(Table(see.model[Docs].open.iter().filter_map(row).collect()))
}

stubs! {
    Docs;
    files: DocImage;
}
