//! The copies of unsaved text on this machine's own drive: what was typed is there after a crash, a power cut, an update or a *Quit*.
//!
//! One file each in `v2/recovery`, 0600 in 0700: a line about it ([`Head`]), then the whole text. **None is ever written over.** The next
//! one is made whole under a new name, and only when the drive surely has it does the one before go. So a full disk, or a kill at any
//! step, leaves the last good one. (v1 added each edit to its file. With the whole text there is nothing to play back, and nothing that can
//! be torn. The largest text that is kept takes 8 MiB every 1.5 s while somebody types in it.)
//!
//! `recover` has those of an earlier core.

use std::{collections::BTreeSet, fmt, time::Duration};

use deckhand_files::acts::Hitch;
use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    caller::Caller,
    command::{desk::Done, files::OnDisk},
    error::{ErrorCode, Refusal},
    id::DocId,
    number::Count,
    text::{Sha256, Wall},
    view::Recovery,
};
use serde::{Deserialize, Serialize};

use super::{Doc, Docs, disk::hash_of, recover, text::Text};
use crate::{
    engine::{
        Cx, Outcome, Step, Unasked,
        io::{
            Effect, Outside, Pool, Work,
            files::{self, Files, Item, Last, Listed, New, NewFile, NewFolder},
        },
        on,
    },
    limits::{COPY_BYTES_MAX, WRITE_AGAIN},
    model::{Model, place::Place},
    workspace::For,
};

/// After so much quiet a text is copied.
pub const QUIET: Duration = Duration::from_millis(500);
/// And while somebody goes on typing, so often. The rest of the 2 s that are promised is for the drive.
pub const AT_LEAST_EVERY: Duration = Duration::from_millis(1500);

/// How far the copy of one document's text is.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Journal {
    /// The last one that the drive has.
    pub copy: Option<Item>,
    is_writing: bool,
    /// What isn't in it.
    waits: Option<Waits>,
    /// Why the last try failed, and when the next one is.
    failed: Option<(Refusal, Moment)>,
    /// Its file has it, on a disk that can't promise to keep it (`Saved::NotKept`). So the copy stays, also when the document is closed.
    is_unsure: bool,
}
/// The first and the last change that a copy lacks, and whether it is to be made without waiting for quiet.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Waits {
    first: Moment,
    last: Moment,
    is_hurried: bool,
}
/// Whether all text that isn't in its file is on the drive: whoever ends this core, or has another take over, asks that before.
#[derive(Debug, Clone, PartialEq)]
pub enum Kept {
    All,
    /// It will be in a moment: [`hurry`].
    NotYet,
    /// This one isn't, and nobody knows when it will be. So this core is needed as long as nobody has saved it, or given it up.
    Never(DocId, Refusal),
}

/// What a copy says of itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Head {
    pub path: Place,
    pub rev: Count,
    pub at: Wall,
    /// What the text began from.
    pub base: OnDisk,
    /// Of the text.
    pub hash: Sha256,
    /// The start of the machine that it was made in.
    pub boot: String,
    /// The copy that this one is in the place of. If both are there, a core ended between the two.
    pub instead_of: Option<String>,
}
pub const END: &str = ".txt";
pub fn folder(model: &Model) -> Place {
    model.engine.data().inside("v2/recovery").expect("a folder in ours")
}

#[cfg(test)]
impl Journal {
    pub fn waiting() -> Self {
        let waits = Waits { first: Moment::default(), last: Moment::default(), is_hurried: false };
        Self { waits: Some(waits), ..Self::default() }
    }
}
impl Doc {
    /// Why its text is kept nowhere but in its file.
    fn unkept(&self, model: &Model) -> Option<(Recovery, Refusal)> {
        let refuse = |why, code, text: &str| Some((why, Refusal::new(code, format!("{} {text}", self.place.name()))));
        if self.is_secret(model) {
            return refuse(Recovery::Sensitive, ErrorCode::CredentialsFile, "can hold a key or a password, so no copy of its text is kept.");
        }
        if self.text.len() > COPY_BYTES_MAX {
            return refuse(Recovery::TooLarge, ErrorCode::TooLarge, "is too large for a copy of its text.");
        }
        self.journal.failed.as_ref().map(|(why, _)| (Recovery::NoRoom, why.clone()))
    }
    fn is_secret(&self, model: &Model) -> bool {
        self.reach(model, &Caller::UserHere {}, For::Journal).is_err()
    }
    fn wants_copy(&self, model: &Model) -> bool {
        (self.is_unsaved() || self.journal.is_unsure) && !self.is_secret(model)
    }
    pub(super) fn recovery(&self, model: &Model) -> Recovery {
        self.unkept(model).map_or(Recovery::Kept, |(why, _)| why)
    }
}
impl Docs {
    pub(super) fn copies_bytes(&self) -> u64 {
        let live = self.open.iter().filter_map(|(_, doc)| doc.journal.copy.as_ref()).chain(self.litter.iter().map(|(_, item)| item));
        live.map(|item| item.is.size).sum::<u64>() + self.copies.iter().map(|(_, copy)| copy.bytes()).sum::<u64>()
    }
}
/// Whether all unsaved text is on the drive.
pub fn are_kept(model: &Model) -> Kept {
    let mut all = Kept::All;
    for (id, doc) in model.docs.open.iter().filter(|(_, doc)| doc.is_unsaved()) {
        if let Some((_, why)) = doc.unkept(model) {
            return Kept::Never(*id, why);
        }
        if doc.journal.copy.is_none() || doc.journal.waits.is_some() || doc.journal.is_writing {
            all = Kept::NotYet;
        }
    }
    all
}
/// Every text that has no copy yet gets one now, and not only after a moment of quiet.
pub fn hurry(cx: &mut Cx<'_>) {
    for id in cx.model.docs.unsaved().collect::<Vec<_>>() {
        is_left(cx, id);
        cx.model.docs.open.change(&id).expect("just seen").journal.failed = None;
    }
    due(cx);
}

/// Its text is another one, or what it began from, or whether it may be kept.
pub fn changed(cx: &mut Cx<'_>, id: DocId) {
    let now = cx.now().mono;
    let journal = &mut cx.model.docs.open.change(&id).expect("it is open").journal;
    journal.waits = Some(Waits { last: now, ..journal.waits.unwrap_or(Waits { first: now, last: now, is_hurried: false }) });
}
/// Its file has a text of it, which may not survive a power cut if that `is_unsure`.
pub fn is_saved(cx: &mut Cx<'_>, id: DocId, is_unsure: bool) {
    cx.model.docs.open.change(&id).expect("it is open").journal.is_unsure = is_unsure;
    changed(cx, id);
}
/// The last one who had it open has left it.
pub fn is_left(cx: &mut Cx<'_>, id: DocId) {
    let journal = &mut cx.model.docs.open.change(&id).expect("it is open").journal;
    journal.waits = journal.waits.map(|waits| Waits { is_hurried: true, ..waits });
}
/// It is closed: its text is saved, or was given up.
pub fn is_closed(cx: &mut Cx<'_>, id: DocId, doc: Doc) {
    let stays = stays(cx.model, &doc);
    if stays.is_some() && doc.journal.waits.is_some() && doc.unkept(cx.model).is_none() {
        // (the only thing that is left to do for it. The next one says that it is in the place of what is there)
        let work = keeps(cx, &doc);
        let _ = cx.begin(on::work(work), Writing { doc: id, stays });
    } else if let Some(copy) = doc.journal.copy {
        let Some((head, bytes)) = stays else { return goes(cx, copy) };
        recover::stays(cx, copy, head, bytes);
    }
}
/// If the copy of what its file has is to stay without the document: what it says of itself, and how long the text is.
fn stays(model: &Model, doc: &Doc) -> Option<(Head, usize)> {
    let OnDisk::File(file) = &doc.disk else { return None };
    let head = Head { hash: file.hash, boot: model.engine.boot().to_owned(), ..head(doc, Wall::at(0)) };
    (doc.journal.is_unsure && !doc.is_unsaved()).then_some((head, doc.text.len()))
}
/// It goes from the drive in a moment.
pub fn goes(cx: &mut Cx<'_>, copy: Item) {
    cx.model.docs.litter.insert(copy.at.clone(), copy);
}

fn when(model: &Model, doc: &Doc) -> Option<Moment> {
    let Waits { first, last, is_hurried } = doc.journal.waits.filter(|_| !doc.journal.is_writing)?;
    let due = if doc.wants_copy(model) && !is_hurried { last.after(QUIET).min(first.after(AT_LEAST_EVERY)) } else { first };
    Some(doc.journal.failed.as_ref().map_or(due, |(_, again)| due.max(*again)))
}
pub fn next(model: &Model) -> Option<Moment> {
    let litter = (!model.docs.litter.is_empty() && !model.docs.is_clearing.get(&()).is_some()).then(Moment::default);
    model.docs.open.iter().filter_map(|(_, doc)| when(model, doc)).chain(litter).min()
}
pub fn due(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let docs: Vec<_> = cx.model.docs.open.iter().filter(|(_, doc)| when(cx.model, doc).is_some_and(|at| at <= now)).map(|(id, _)| *id).collect();
    for id in docs {
        write(cx, id);
    }
    if !cx.model.docs.litter.is_empty() && !cx.model.docs.is_clearing.get(&()).is_some() {
        let all: Vec<_> = cx.model.docs.litter.iter().map(|(_, item)| item.clone()).collect();
        // (without room for it: they are offered once more after the next start, which harms nobody)
        if cx.begin(on::work(Clears(all.clone())), Cleared(all.clone())).is_ok() {
            cx.model.docs.is_clearing.insert((), ());
        } else {
            all.iter().for_each(|item| _ = cx.model.docs.litter.remove(&item.at));
        }
    }
}
fn write(cx: &mut Cx<'_>, id: DocId) {
    let model = &cx.model;
    let doc = model.docs.doc(id).expect("just seen");
    if !doc.wants_copy(model) {
        let journal = &mut cx.model.docs.open.change(&id).expect("just seen").journal;
        (journal.waits, journal.failed, journal.is_unsure) = (None, None, false);
        if let Some(copy) = journal.copy.take() {
            goes(cx, copy);
        }
        return;
    }
    let old = doc.journal.copy.as_ref().map_or(0, |copy| copy.is.size);
    let more = doc.text.len() as u64 + HEAD_BYTES;
    let begun = if doc.text.len() > COPY_BYTES_MAX {
        // (`unkept` says why. The next change looks again)
        cx.model.docs.open.change(&id).expect("just seen").journal.waits = None;
        return;
    } else if recover::has_room(cx, more, old) {
        let doc = cx.model.docs.doc(id).expect("just seen").clone();
        let stays = stays(cx.model, &doc);
        let work = keeps(cx, &doc);
        cx.begin(on::work(work), Writing { doc: id, stays })
    } else {
        Err(Refusal::new(ErrorCode::DiskFull, "There is no room for one more copy of unsaved text."))
    };
    let again = cx.now().mono.after(WRITE_AGAIN);
    let journal = &mut cx.model.docs.open.change(&id).expect("just seen").journal;
    match begun {
        Ok(()) => (journal.waits, journal.is_writing) = (None, true),
        Err(why) => journal.failed = Some((why, again)),
    }
}
fn keeps(cx: &mut Cx<'_>, doc: &Doc) -> Keeps {
    new(cx, head(doc, cx.now().wall), doc.text.clone())
}
fn head(doc: &Doc, at: Wall) -> Head {
    let instead_of = doc.journal.copy.as_ref().map(|copy| copy.at.name().trim_end_matches(END).to_owned());
    Head { path: doc.place.clone(), rev: doc.rev, at, base: doc.disk.clone(), hash: Sha256([0; 32]), boot: String::new(), instead_of }
}
/// A copy under a new name. What only the core knows, and the text's hash, are filled in here and by the worker.
pub fn new(cx: &mut Cx<'_>, head: Head, text: Text) -> Keeps {
    let at = folder(cx.model).inside(&format!("{}{END}", cx.nonce())).expect("a name");
    Keeps { at, head: Head { boot: cx.model.engine.boot().to_owned(), ..head }, text }
}
/// More than a [`Head`] takes. (a path has at most 4 KiB, and a byte of it at most six in JSON)
pub const HEAD_BYTES: u64 = 32 << 10;

// ---- on the drive

/// Makes one copy, and waits until the drive has it.
#[derive(Clone, PartialEq)]
pub struct Keeps {
    pub at: Place,
    pub head: Head,
    pub text: Text,
}
impl Work for Keeps {
    type Made = Item;
    const POOL: Pool = Pool::Copies;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Item, Refusal> {
        let text = self.text.bytes();
        let head = Head { hash: hash_of(&text), ..self.head };
        let mut all = serde_json::to_vec(&head).expect("a line");
        all.push(b'\n');
        all.extend_from_slice(&text);
        let (files, folder) = (outside.files(), self.at.folder().expect("it is in ours"));
        let not_made = |not| files::not_made("A copy of unsaved text", &not);
        if files.at(&folder, Last::Itself)?.is.is_none() {
            let (mut made, above) = files::folders_above(files, &folder);
            above.map_err(not_made)?;
            made.push(files.make(&folder, &New::Folder(NewFolder { mode: 0o700, files: vec![] })).map_err(not_made)?);
            // (their names, too: without them nobody finds the copy after a power cut)
            made.into_iter().try_for_each(|folder| files.keep(&Listed::only(folder))).map_err(not_made)?;
        }
        let (item, kept) = files.make_kept(&self.at, &New::File(NewFile { text: all.into(), mode: 0o600 })).map_err(not_made)?;
        if let Err(why) = kept {
            // (the one before is still there, and stays)
            let _ = files.remove(&Listed::only(item));
            return Err(not_made(why.into()));
        }
        Ok(item)
    }
}
/// (without the text: this ends in logs)
impl fmt::Debug for Keeps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Keeps({} bytes)", self.text.len())
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Writing {
    doc: DocId,
    /// Also when the document is closed: [`stays`].
    stays: Option<(Head, usize)>,
}
impl Unasked for Writing {
    fn still(&self, cx: &Cx<'_>) -> bool {
        self.stays.is_some() || cx.model.docs.doc(self.doc).is_ok()
    }
}
impl Step for Writing {
    type Came = Item;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Item, Refusal>) -> Outcome<Done> {
        let now = cx.now().mono;
        let Some(doc) = cx.model.docs.open.change(&self.doc) else {
            // (it was closed meanwhile)
            match (came, self.stays) {
                (Ok(copy), Some((head, bytes))) => recover::stays(cx, copy, head, bytes),
                (Ok(copy), None) => goes(cx, copy),
                (Err(_), _) => {}
            }
            return Ok(Done {}.into());
        };
        let journal = &mut doc.journal;
        journal.is_writing = false;
        match came {
            Ok(copy) => {
                journal.failed = None;
                if let Some(before) = journal.copy.replace(copy) {
                    goes(cx, before);
                }
            }
            Err(why) => {
                journal.failed = Some((why, now.after(WRITE_AGAIN)));
                journal.waits = journal.waits.or(Some(Waits { first: now, last: now, is_hurried: true }));
            }
        }
        Ok(Done {}.into())
    }
}

/// Takes copies away that nobody needs any more: each only if it is still that one.
#[derive(Debug, Clone, PartialEq)]
pub struct Clears(pub Vec<Item>);
impl Work for Clears {
    type Made = ();
    const POOL: Pool = Pool::Copies;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        self.0.into_iter().for_each(|copy| _ = clear(outside.files(), copy));
        Ok(())
    }
}
/// Whether it is gone.
pub fn clear(files: &mut dyn Files, copy: Item) -> Result<(), Refusal> {
    match files.remove(&Listed::only(copy)) {
        Ok(()) | Err(files::NotDone { why: Hitch::Missing, .. }) => Ok(()),
        Err(not) => Err(Refusal::new(ErrorCode::NoAccess, format!("The copy can't be removed: {:?}.", not.why))),
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Cleared(Vec<Item>);
impl Unasked for Cleared {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}
impl Step for Cleared {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, _: Result<(), Refusal>) -> Outcome<Done> {
        // (what couldn't be removed is offered once more after the next start)
        self.0.iter().for_each(|item| _ = cx.model.docs.litter.remove(&item.at));
        cx.model.docs.is_clearing.remove(&());
        Ok(Done {}.into())
    }
}

pub fn check(model: &Model) {
    let docs = &model.docs;
    let mut places = BTreeSet::new();
    let copies = docs.open.iter().filter_map(|(_, doc)| doc.journal.copy.as_ref()).chain(docs.copies.iter().filter_map(|(_, copy)| copy.item()));
    for copy in copies.chain(docs.litter.iter().map(|(_, item)| item)) {
        assert!(places.insert(&copy.at), "two hold the same copy");
    }
    for (id, doc) in docs.open.iter() {
        let journal = &doc.journal;
        let is_known = doc.wants_copy(model) && (journal.copy.is_some() || journal.is_writing || journal.waits.is_some() || doc.unkept(model).is_some());
        assert!(is_known || !doc.wants_copy(model), "nobody sees to a copy of {id}");
    }
}
