//! What a document's file has, and what becomes of the document when that isn't what its text began from any more.
//!
//! | The file, as somebody saw it last | the text is saved | it isn't |
//! |---|---|---|
//! | has what the text began from | nothing | nothing |
//! | has another text | the document takes it | both stay as they are, until somebody decides: reload, keep, or save over what they saw |
//! | is gone | the text stays | the text stays, and is written anew only by somebody who knows |
//! | couldn't be looked at | nothing: that isn't gone | nothing |
//!
//! That something changed in its folder is only a reason to look (`workspace::News::OnDisk`). Whether the file is another is told by its text.

use std::{borrow::Cow, collections::BTreeSet, time::Duration};

use deckhand_files::{
    acts::{Id, Over},
    read::is_text,
};
use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    authority::Target,
    caller::Caller,
    command::{
        desk::{Done, UnsavedFate},
        files::{CompareWith, DiskHas, DiskHasNothing, DiskState, DocCompare, DocCompareReply, DocInTab, DocKeep, DocReload, DocRevReply, DocState, DocStateReply, DocTarget, LineEnd, OnDisk},
    },
    error::{ErrorCode, Refusal},
    id::{DocId, TabId},
    limits::DOC_BYTES_MAX,
    number::{Count, Serial},
    text::Sha256,
};
use sha2::Digest as _;

use super::{
    Doc, Docs, about,
    change::{Author, How, may_write, take},
    gone_since, is_readonly, journal, language, may_decide, open,
    recover::{self, Beside, Fetched, Fetches},
    text::Text,
    undo::Whose,
};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Unasked, UnitNo,
        io::{
            Effect, Outside, Pool, Work,
            files::{self, Files, Found, Last},
        },
        on,
    },
    limits::WRITE_AGAIN,
    model::place::Place,
    workspace::{self, Bounds, For, Opened, bounds},
};

pub const NOTHING: OnDisk = OnDisk::Nothing(DiskHasNothing {});
pub fn has(hash: Sha256) -> OnDisk {
    OnDisk::File(DiskHas { hash })
}
pub fn hash_of(text: &[u8]) -> Sha256 {
    Sha256(sha2::Sha256::digest(text).into())
}
impl Doc {
    /// Whether its file still has what its text began from.
    pub(super) fn state(&self) -> DiskState {
        match &self.seen {
            seen if *seen == self.disk => DiskState::Same,
            OnDisk::Nothing(_) => DiskState::Missing,
            OnDisk::File(_) => DiskState::Changed,
        }
    }
}

// ---- reading it

/// Reads a file to open it as a document.
#[derive(Debug, Clone, PartialEq)]
pub struct Reads(pub Place, pub Bounds);
/// A file, and which one it is.
pub struct Read {
    pub place: Place,
    pub opened: Opened,
    pub is: Id,
    pub hash: Sha256,
    /// `None`: it is no text, or the one that somebody knew.
    pub says: Option<Says>,
    /// What saves of it have left there that were cut short.
    pub beside: Option<Beside>,
}
pub struct Says {
    pub text: Text,
    pub line_end: LineEnd,
    pub lossy: bool,
}
impl Work for Reads {
    type Made = Read;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Read, Refusal> {
        read_within(outside.files(), &self.0, &self.1)
    }
}
/// A text that this caller may read.
pub fn read_within(files: &mut dyn Files, place: &Place, bounds: &Bounds) -> Result<Read, Refusal> {
    bounds.look(files)?;
    // (what was read, and not what was there a moment before)
    let mut read = read(files, place, None, |files, found| bounds.judge(files, found))?;
    if read.says.is_none() {
        return Err(Refusal::new(ErrorCode::NotReadable, "This is a binary file. It isn't shown."));
    }
    read.beside = recover::left(files, &read.opened, Some(read.hash));
    Ok(read)
}
fn read(files: &mut dyn Files, place: &Place, known: Option<Sha256>, may: impl FnOnce(&mut dyn Files, &Found) -> Result<(), Refusal>) -> Result<Read, Refusal> {
    let files::Read { bytes, mut is, .. } = files.read(place, DOC_BYTES_MAX as usize, Over::Refuse)?;
    // (as secret as the stricter of its two names)
    is.is.sign_in = is.is.sign_in.max(files.class(place));
    may(files, &Found { real: is.at.clone(), is: Some(is.is.clone()) })?;
    let hash = hash_of(&bytes);
    let says = if known == Some(hash) || !is_text(&bytes) { None } else { Some(Says::of(&bytes)?) };
    Ok(Read { place: place.clone(), opened: Opened { sign_in: is.is.sign_in, real: is.at }, is: is.is.id, hash, says, beside: None })
}
impl Says {
    fn of(bytes: &[u8]) -> Result<Self, Refusal> {
        let text = String::from_utf8_lossy(bytes);
        if text.len() as u64 > DOC_BYTES_MAX {
            return Err(Refusal::new(ErrorCode::TooLarge, "The document would be too large."));
        }
        Ok(Self { text: Text::new(&text), line_end: line_end(&text), lossy: matches!(text, Cow::Owned(_)) })
    }
}
/// Its first line says it for all of them.
fn line_end(text: &str) -> LineEnd {
    let first = text.find('\n').map_or("", |at| &text[..at]);
    if first.ends_with('\r') { LineEnd::Crlf } else { LineEnd::Lf }
}

// ---- looking whether it is another

/// Whether somebody looks at a document's file.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Look {
    #[default]
    No,
    /// `again`: something has happened since they began.
    Goes { again: bool },
    /// Then, since it couldn't be begun.
    Waits(Moment),
}
/// `None`: nothing is there.
#[derive(Debug, Clone, PartialEq)]
struct LooksAgain(Place, Option<Sha256>);
impl Work for LooksAgain {
    type Made = Option<Read>;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Option<Read>, Refusal> {
        let files = outside.files();
        if files.at(&self.0, Last::Followed)?.is.is_none() {
            return Ok(None);
        }
        read(files, &self.0, self.1, |_, _| Ok(())).map(Some)
    }
}
/// Something may have happened to its file.
pub fn look(cx: &mut Cx<'_>, id: DocId) {
    let Ok(doc) = cx.model[Docs].doc(id) else { return };
    let known = if let OnDisk::File(it) = &doc.seen { Some(it.hash) } else { None };
    let look = match doc.look {
        Look::Goes { .. } => Look::Goes { again: true },
        // (its own save says what is there)
        _ if doc.saving.is_some() => Look::Waits(cx.now().mono),
        _ => {
            let work = LooksAgain(doc.opened.real.clone(), known);
            let begun = cx.begin(on::work(work), Looked { doc: id, began: cx.unit() });
            begun.map_or(Look::Waits(cx.now().mono.after(WRITE_AGAIN)), |()| Look::Goes { again: false })
        }
    };
    cx.model[Docs].open.change(&id).expect("just seen").look = look;
}
#[derive(Debug, Clone, PartialEq)]
struct Looked {
    doc: DocId,
    began: UnitNo,
}
impl Unasked for Looked {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model[Docs].doc(self.doc).is_ok()
    }
}
impl Step for Looked {
    type Came = Option<Read>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Option<Read>, Refusal>) -> Outcome<Done> {
        if let Some(doc) = cx.model[Docs].open.change(&self.doc) {
            let again = std::mem::take(&mut doc.look) == Look::Goes { again: true };
            // (what was read while it was being saved can be from before that or from after it)
            let is_old = doc.saving.is_some() || doc.settled >= self.began;
            if let Ok(came) = came
                && !is_old
            {
                sees(cx, self.doc, came);
            }
            if again || is_old {
                look(cx, self.doc);
            }
            open::sweep(cx);
        }
        Ok(Done {}.into())
    }
}
/// This is what its file has now.
pub fn sees(cx: &mut Cx<'_>, id: DocId, came: Option<Read>) {
    let doc = cx.model[Docs].open.change(&id).expect("just seen");
    // (if a link stands in its place now, this one is gone, and that is another. Only a reload goes there)
    let Some(read) = came.filter(|read| read.opened.real == doc.opened.real) else {
        doc.seen = NOTHING;
        return;
    };
    (doc.seen, doc.is) = (has(read.hash), Some(read.is));
    if doc.seen == doc.disk {
        // (as ever)
    } else if let Some((rev, _)) = doc.tried.filter(|(_, tried)| *tried == read.hash) {
        // It is our own: a save of which nobody heard how it ended.
        (doc.saved, doc.unsure, doc.disk, doc.tried) = (Some(rev), Some(rev), doc.seen.clone(), None);
        journal::changed(cx, id);
    } else if let Some(says) = read.says.filter(|says| !says.lossy && !doc.is_unsaved()) {
        // (it fits, since it is no larger than a file may be)
        let core = Author { whose: Whose { caller: Caller::Core {}, tab: None }, by: Serial::from(0) };
        let _ = takes(cx, id, read.hash, says, core);
    }
}
/// The document has its file's text from now on, and counts as saved.
fn takes(cx: &mut Cx<'_>, id: DocId, hash: Sha256, says: Says, author: Author) -> Result<Count, Refusal> {
    let doc = cx.model[Docs].doc(id)?;
    let (edits, now) = (doc.text.to(&says.text), doc.rev);
    // (what was saved, and may not last there, doesn't last any better because it was read again)
    let is_unsure = doc.unsure.is_some() && doc.unsure == doc.saved && doc.disk == has(hash);
    let rev = if edits.is_empty() { now } else { take(cx, id, author, edits, How::Another { is_in_file: true })? };
    let doc = cx.model[Docs].open.change(&id).expect("just seen");
    (doc.saved, doc.unsure, doc.disk, doc.seen, doc.tried) = (Some(rev), is_unsure.then_some(rev), has(hash), has(hash), None);
    (doc.line_end, doc.lossy) = (says.line_end, says.lossy);
    journal::changed(cx, id);
    Ok(rev)
}
/// The folders of all open documents are watched.
pub fn follow(cx: &mut Cx<'_>) {
    let folders: BTreeSet<_> = cx.model[Docs].open.iter().filter_map(|(_, doc)| doc.opened.real.folder()).collect();
    workspace::follows(cx, folders);
}
/// Something may have changed right in these folders.
pub fn heard(cx: &mut Cx<'_>, folders: &[Place]) {
    let docs = cx.model[Docs].open.iter().filter(|(_, doc)| doc.opened.real.folder().is_some_and(|folder| folders.contains(&folder)));
    for id in docs.map(|(id, _)| *id).collect::<Vec<_>>() {
        look(cx, id);
    }
}
pub fn next(docs: &Docs) -> Option<Moment> {
    docs.open
        .iter()
        .filter_map(|(_, doc)| match doc.look {
            Look::Waits(at) if doc.saving.is_none() => Some(at),
            _ => None,
        })
        .min()
}
pub fn due(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let waits = |doc: &Doc| matches!(doc.look, Look::Waits(at) if at <= now) && doc.saving.is_none();
    for id in cx.model[Docs].open.iter().filter(|(_, doc)| waits(doc)).map(|(id, _)| *id).collect::<Vec<_>>() {
        look(cx, id);
    }
}

// ---- what somebody decides about it

/// Whether its unsaved text may go. `losing`: the revision that they agreed to lose.
fn may_lose(cx: &Cx<'_>, id: DocId, losing: Option<Count>) -> Result<(), Refusal> {
    let doc = cx.model[Docs].doc(id)?;
    if doc.saving.is_some() {
        return Err(Refusal::new(ErrorCode::Busy, format!("{} is being saved.", cx.see().named(&doc.place))));
    }
    if !doc.is_unsaved() {
        return Ok(());
    }
    if losing != Some(doc.rev) {
        return Err(Refusal::new(ErrorCode::UnsavedChanges, format!("{} has changes that aren't saved.", cx.see().named(&doc.place))));
    }
    may_decide(cx, id, Some(UnsavedFate::Discard))
}
impl Handle<Docs> for DocReload {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, self.doc, For::Read)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<DocRevReply> {
        may_lose(cx, self.doc, self.losing)?;
        let place = cx.model[Docs].doc(self.doc)?.place.clone();
        let bounds = bounds(cx.model, cx.caller, &place, For::Read)?;
        cx.wait(on::work(Reads(place, bounds)), Reloads { of: self, began: cx.unit() })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Reloads {
    of: DocReload,
    began: UnitNo,
}
impl Step for Reloads {
    type Came = Read;
    type Reply = DocRevReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Read, Refusal>) -> Outcome<DocRevReply> {
        let (id, read) = (self.of.doc, came?);
        may_lose(cx, id, self.of.losing)?;
        if cx.model[Docs].doc(id)?.settled >= self.began {
            // (it was saved meanwhile, and this can be from before)
            return self.of.run(cx);
        }
        let says = read.says.expect("a text");
        if says.lossy {
            // (the text would get what the file doesn't have. v1: `doc_disk_text_not_applied_is_never_clean`)
            return Err(Refusal::new(ErrorCode::NotReadable, format!("{} isn't all UTF-8 any more.", cx.see().named(&read.place))));
        }
        let doc = cx.model[Docs].open.change(&id).expect("just seen");
        (doc.is, doc.opened) = (Some(read.is), read.opened);
        let rev = takes(cx, id, read.hash, says, Author::of(cx))?;
        follow(cx);
        open::sweep(cx);
        Ok(DocRevReply { rev }.into())
    }
}

/// The user's text stays, and what they were told of the file is what it replaces when it is saved.
impl Handle<Docs> for DocKeep {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, self.doc, For::Write)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        may_write(cx, self.doc)?;
        let doc = cx.model[Docs].doc(self.doc)?;
        if doc.state() == DiskState::Same {
            return Err(Refusal::new(ErrorCode::NotNow, format!("{} has what this text began from.", cx.see().named(&doc.place))));
        }
        let doc = cx.model[Docs].open.change(&self.doc).expect("just seen");
        (doc.disk, doc.saved) = (doc.seen.clone(), None);
        journal::changed(cx, self.doc);
        Ok(Done {}.into())
    }
}

impl Handle<Docs> for DocCompare {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, self.doc, For::Read)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<DocCompareReply> {
        let place = cx.model[Docs].doc(self.doc)?.place.clone();
        match self.with {
            CompareWith::Disk => {
                let bounds = bounds(cx.model, cx.caller, &place, For::Read)?;
                cx.wait(on::work(Fetches { copy: None, file: Some((place, bounds)) }), Compares(self))
            }
            CompareWith::Recovery => {
                let copy = Some(recover::newest(cx, cx.model[Docs].doc(self.doc)?)?);
                cx.wait(on::work(Fetches { copy, file: None }), Compares(self))
            }
            CompareWith::Head => Err(Refusal::new(ErrorCode::Unsupported, "What the last commit has is in the file's changes: `changes.diff_file`.")),
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Compares(DocCompare);
impl Step for Compares {
    type Came = Fetched;
    type Reply = DocCompareReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Fetched, Refusal>) -> Outcome<DocCompareReply> {
        let Fetched { text, file } = came?;
        let gone = || Refusal::new(ErrorCode::NotFound, "Its file isn't there any more.");
        let other = if let Some(text) = text { recover::text_of(text)? } else { file.ok_or_else(gone)??.says.expect("a text").text };
        let rev = cx.model[Docs].doc(self.0.doc)?.rev;
        Ok(DocCompareReply { with: self.0.with, rev, text: cx.stream(cx.link(), other.bytes()) }.into())
    }
}

// ---- how it is

/// What the core knows of it. Where the user looks in it, only their window knows.
fn state(cx: &Cx<'_>, id: DocId) -> Result<DocStateReply, Refusal> {
    let (doc, see) = (cx.model[Docs].doc(id)?, cx.see());
    let count = |n: usize| Count::new(n as u64).expect("a text is shorter");
    let lines = 1 + doc.text.bytes().iter().filter(|byte| **byte == b'\n').count();
    Ok(DocStateReply {
        doc: id,
        path: see.file(&doc.place),
        rev: doc.rev,
        line_end: doc.line_end,
        readonly: is_readonly(&see, doc),
        disk: doc.state(),
        lines: count(lines),
        bytes: count(doc.text.len()),
        saved: doc.saved,
        language: language(doc),
        indent: None,
        git: None,
        tab: None,
        shown_as: None,
        line: None,
        column: None,
        selection: None,
        visible: None,
        wrap: None,
    })
}
impl Handle<Docs> for DocState {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let is_begun = cx.has_begun();
        match open::find(cx, &self.target) {
            Ok(id) => about(cx, id, For::Read),
            Err(_) if is_begun => Ok(gone_since()),
            Err(why) => Err(why),
        }
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<DocStateReply> {
        let id = open::find(cx, &self.target)?;
        let tab = if let DocTarget::Tab(it) = &self.target { Some(it.tab) } else { cx.model[Docs].tabs(id).next() };
        match tab.filter(|_| cx.model.engine.window().is_some()) {
            Some(tab) => cx.wait(on::window(tab, Self { target: DocTarget::Tab(DocInTab { tab }) }), Shown { doc: id, tab }),
            None => Ok(state(cx, id)?.into()),
        }
    }
}
/// The window has said where the user looks.
#[derive(Debug, Clone, PartialEq)]
struct Shown {
    doc: DocId,
    tab: TabId,
}
impl Step for Shown {
    type Came = DocStateReply;
    type Reply = DocStateReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<DocStateReply, Refusal>) -> Outcome<DocStateReply> {
        let ours = state(cx, self.doc)?;
        // (a window that doesn't answer keeps nobody from what is known here)
        let Ok(theirs) = came else { return Ok(ours.into()) };
        let DocStateReply { indent, git, shown_as, line, column, selection, visible, wrap, .. } = theirs;
        Ok(DocStateReply { tab: Some(self.tab), indent, git, shown_as, line, column, selection, visible, wrap, ..ours }.into())
    }
}
