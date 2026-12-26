//! What is offered of unsaved text that a core before this one had, and of another program's text that a save put aside.
//!
//! **To bring a text back isn't permission to write over the file.** It comes into the editor, unsaved, and stands on what it began from. If
//! the file has anything else by now, that is a conflict like any other, which only the user ends. A copy goes when they say so, or once the
//! drive has the one that took its place.
//!
//! | The file, when somebody looks | What becomes of the copy |
//! |---|---|
//! | has the same text | it isn't offered, and goes after the next start of the machine: until then the drive may not have the file |
//! | has what the copy began from, or another text | it is offered, and says which |
//! | is gone | it is offered, to compare; from a folder that is still there for 14 days |
//! | can't be looked at | it is offered as if the file had another text |

use std::{collections::BTreeSet, ffi::OsStr, time::Duration};

use deckhand_files::{
    acts::{Kind, Over},
    save::{before_left_of, is_left_of},
};
use deckhand_protocol::{
    authority::{Is, Target},
    command::{
        desk::Done,
        files::{DiskState, DocCompareReply, DocRecover, DocRecoverReply, OnDisk, RecoverAction},
    },
    error::{ErrorCode, Refusal},
    limits::DOC_BYTES_MAX,
    number::Count,
    table::Table,
    text::{Sha256, Wall},
    view::RecoverableRow,
};

use super::{
    about_place,
    change::{Author, How, may_write, take},
    disk::{self, Compares, NOTHING, Read, has, hash_of},
    gone_since,
    journal::{self, END, HEAD_BYTES, Head},
    open,
    text::Text,
};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Unasked, UnitNo,
        io::{
            Effect, Outside, Pool, Work,
            files::{Files, Item, Last},
        },
        on,
    },
    limits::{COPIES_BYTES_MAX, COPY_BYTES_MAX, COPY_WAIT},
    model::place::{Place, Way},
    views::See,
    workspace::{Bounds, For, bounds},
};

/// A text that can be brought back.
#[derive(Debug, Clone, PartialEq)]
pub struct Copy {
    item: Item,
    of: Place,
    rev: Count,
    at: Wall,
    bytes: u64,
    base: OnDisk,
    hash: Sha256,
    boot: String,
    /// A save has put it aside (`deckhand_files::save::left_beside`): it is another program's, and isn't in our own folder.
    is_beside: bool,
    /// How its file is beside it. `None`: nobody has looked yet.
    file: Option<File>,
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum File {
    HasIt,
    IsAsBefore,
    HasAnother,
    IsGone { from_a_folder: bool },
}
impl Copy {
    fn new(item: Item, head: Head, text: usize) -> Self {
        let bytes = text as u64;
        Self { item, of: head.path, rev: head.rev, at: head.at, bytes, base: head.base, hash: head.hash, boot: head.boot, is_beside: false, file: None }
    }
    /// What it takes of the room for all of them.
    pub fn bytes(&self) -> u64 {
        if self.is_beside { 0 } else { self.item.is.size }
    }
    pub fn item(&self) -> Option<&Item> {
        Some(&self.item)
    }
    #[cfg(test)]
    pub fn hash_for_tests(&self) -> Sha256 {
        self.hash
    }
    fn is_offered(&self) -> bool {
        self.file.is_some_and(|file| file != File::HasIt)
    }
}

// ---- finding them

/// Reads every copy in our own folder, and says which nobody needs any more. None of the user's files, which can be on a disk that is slow.
#[derive(Debug, Clone, PartialEq)]
struct Scans(Place);
const PAGE: usize = 256;
impl Work for Scans {
    type Made = (Vec<(String, Copy)>, Vec<Item>);
    const POOL: Pool = Pool::Copies;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(60);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let files = outside.files();
        let (mut found, mut replaced, mut after) = (vec![], BTreeSet::new(), None);
        if files.at(&self.0, Last::Itself)?.is.is_none() {
            return Ok((found, vec![]));
        }
        loop {
            let page = files.page(&self.0, after.as_ref(), PAGE)?;
            for (way, is) in page.entries.into_iter().filter(|(_, is)| is.kind == Kind::File) {
                let Some((name, at)) = way.text().and_then(|name| Some((name.strip_suffix(END)?, way.from(&self.0)?))) else { continue };
                // (one that can't be read stays, and isn't offered)
                let item = Item { at, is };
                let Ok((head, text)) = read(files, &item) else { continue };
                replaced.extend(head.instead_of.clone());
                found.push((name.to_owned(), Copy::new(item, head, text.len())));
            }
            after = page.more;
            if after.is_none() {
                break;
            }
        }
        // (a core ended between making the next one and taking this one away)
        let replaced = found.extract_if(.., |(name, _)| replaced.contains(name)).map(|(_, copy)| copy.item).collect();
        Ok((found, replaced))
    }
}
/// One of our own copies, if all of it is there.
fn read(files: &mut dyn Files, copy: &Item) -> Result<(Head, Vec<u8>), Refusal> {
    let broken = || Refusal::new(ErrorCode::NotReadable, "This copy can't be read.");
    let mut bytes = files.read(&copy.at, COPY_BYTES_MAX + HEAD_BYTES as usize, Over::Refuse)?.bytes;
    let line = bytes.iter().position(|byte| *byte == b'\n').ok_or_else(broken)?;
    let head: Head = serde_json::from_slice(&bytes[..line]).map_err(|_| broken())?;
    let text = bytes.split_off(line + 1);
    if hash_of(&text) == head.hash { Ok((head, text)) } else { Err(broken()) }
}
/// Asked at the start, and again when a document is opened if it failed.
pub fn scan(cx: &mut Cx<'_>) {
    if cx.model.docs.is_scanned.get(&()).is_none() {
        let work = Scans(journal::folder(cx.model));
        let _ = cx.begin(on::work(work), Scanned);
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Scanned;
impl Unasked for Scanned {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}
impl Step for Scanned {
    type Came = (Vec<(String, Copy)>, Vec<Item>);
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        if let Ok((found, replaced)) = came
            && cx.model.docs.is_scanned.insert((), ()).is_none()
        {
            let docs = &cx.model.docs;
            let ours: BTreeSet<_> = docs.open.iter().filter_map(|(_, doc)| doc.journal.copy.as_ref().map(|it| &it.at)).chain(docs.litter.iter().map(|(at, _)| at)).cloned().collect();
            for (name, copy) in found.into_iter().filter(|(_, copy)| !ours.contains(&copy.item.at)) {
                offer(cx, name, copy);
            }
            replaced.into_iter().filter(|item| !ours.contains(&item.at)).for_each(|item| journal::goes(cx, item));
        }
        Ok(Done {}.into())
    }
}
/// It is shown as soon as somebody has looked at its file.
fn offer(cx: &mut Cx<'_>, name: String, copy: Copy) {
    let (place, base, hash) = (copy.of.clone(), copy.base.clone(), copy.hash);
    let is_known = copy.file.is_some();
    if cx.model.docs.copies.get(&name).is_none() {
        cx.model.docs.copies.insert(name.clone(), copy);
    }
    if !is_known && cx.begin(on::work(LooksBeside { place, base, hash }), Beside { of: Some(name.clone()) }).is_err() {
        cx.model.docs.copies.change(&name).expect("just put there").file = Some(File::HasAnother);
    }
}

/// How a copy's file is, and what saves of it have left there.
#[derive(Debug, Clone, PartialEq)]
struct LooksBeside {
    place: Place,
    base: OnDisk,
    hash: Sha256,
}
impl Work for LooksBeside {
    type Made = (File, Vec<(String, Copy)>);
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let files = outside.files();
        let found = files.at(&self.place, Last::Followed)?;
        let is = if found.is.is_some() { files.read(&self.place, DOC_BYTES_MAX as usize, Over::Refuse).map(|read| Some(hash_of(&read.bytes))) } else { Ok(None) };
        let file = match &is {
            Ok(None) => File::IsGone { from_a_folder: self.place.folder().is_some_and(|folder| files.at(&folder, Last::Followed).is_ok_and(|it| it.is.is_some())) },
            Ok(Some(hash)) if *hash == self.hash => File::HasIt,
            Ok(Some(hash)) if has(*hash) == self.base => File::IsAsBefore,
            _ => File::HasAnother,
        };
        Ok((file, beside(files, &found.real, is.ok().flatten())))
    }
}
/// What saves of this file have left beside it that were cut short, but for what it has itself.
pub fn beside(files: &mut dyn Files, real: &Place, hash: Option<Sha256>) -> Vec<(String, Copy)> {
    let (Some(folder), name) = (real.folder(), OsStr::new(real.name())) else { return vec![] };
    let page = Way::new(before_left_of(name)).and_then(|before| files.page(&folder, Some(&before), 16).ok());
    let left = page.into_iter().flat_map(|page| page.entries).take_while(|(way, _)| is_left_of(name, way.path().as_os_str()));
    let left: Vec<_> = left.filter(|(_, is)| is.kind == Kind::File).collect();
    let copy = |(way, is): (Way, _)| {
        let item = Item { at: way.from(&folder)?, is };
        let text = files.read(&item.at, DOC_BYTES_MAX as usize, Over::Refuse).ok()?.bytes;
        let its = hash_of(&text);
        let (key, bytes, at) = (way.text()?.to_owned(), text.len() as u64, Wall::at(item.is.written / 1_000_000));
        let copy = Copy { item, of: real.clone(), rev: Count::default(), at, bytes, base: NOTHING, hash: its, boot: String::new(), is_beside: true, file: Some(File::HasAnother) };
        (hash != Some(its)).then_some((key, copy))
    };
    left.into_iter().filter_map(copy).collect()
}
/// These were found beside a file.
pub fn found(cx: &mut Cx<'_>, beside: Vec<(String, Copy)>) {
    for (name, copy) in beside {
        offer(cx, name, copy);
    }
}
/// A save has just put something there.
pub fn looks_beside(cx: &mut Cx<'_>, place: &Place) {
    // (without room, the next one who opens it finds that)
    let _ = cx.begin(on::work(LooksBeside { place: place.clone(), base: NOTHING, hash: Sha256([0; 32]) }), Beside { of: None });
}
/// `of`: the copy whose file this is about.
#[derive(Debug, Clone, PartialEq)]
struct Beside {
    of: Option<String>,
}
impl Unasked for Beside {
    fn still(&self, cx: &Cx<'_>) -> bool {
        self.of.as_ref().is_none_or(|name| cx.model.docs.copies.get(name).is_some())
    }
}
impl Step for Beside {
    type Came = (File, Vec<(String, Copy)>);
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        let (file, beside) = came.unwrap_or((File::HasAnother, vec![]));
        found(cx, beside);
        let Some((name, copy)) = self.of.and_then(|name| Some((name.clone(), cx.model.docs.copies.get(&name)?))) else { return Ok(Done {}.into()) };
        let is_old = cx.now().wall.ms() - copy.at.ms() > COPY_WAIT.as_millis() as i64;
        let is_done = match file {
            File::HasIt => copy.boot != cx.model.engine.boot(),
            File::IsGone { from_a_folder } => from_a_folder && is_old,
            _ => false,
        };
        cx.model.docs.copies.change(&name).expect("just seen").file = Some(file);
        if is_done {
            goes(cx, &name);
        }
        Ok(Done {}.into())
    }
}
fn goes(cx: &mut Cx<'_>, name: &str) {
    if let Some(copy) = cx.model.docs.copies.remove(&name.to_owned()) {
        journal::goes(cx, copy.item);
    }
}

/// The copy of a text that its file has, and may lose in a power cut (`Saved::NotKept`), as long as this machine runs. It isn't offered, and
/// takes the place of an older one of that file.
pub fn stays(cx: &mut Cx<'_>, item: Item, head: Head, text: usize) {
    let older = cx.model.docs.copies.iter().filter(|(_, copy)| copy.of == head.path && copy.file == Some(File::HasIt));
    older.map(|(name, _)| name.clone()).collect::<Vec<_>>().iter().for_each(|name| goes(cx, name));
    let copy = Copy { file: Some(File::HasIt), ..Copy::new(item, head, text) };
    cx.model.docs.copies.insert(copy.item.at.name().trim_end_matches(END).to_owned(), copy);
}
/// Whether so many bytes more, and so many less, fit into the room for all copies. One that is offered never makes room, but one of a text
/// that its file has does: the first of them goes first.
pub fn has_room(cx: &mut Cx<'_>, more: u64, less: u64) -> bool {
    while cx.model.docs.copies_bytes() - less + more > COPIES_BYTES_MAX {
        let spare = cx.model.docs.copies.iter().filter(|(_, copy)| copy.file == Some(File::HasIt)).min_by_key(|(_, copy)| copy.at);
        let Some(name) = spare.map(|(name, _)| name.clone()) else { return false };
        goes(cx, &name);
    }
    true
}
/// Offers a text that isn't from here, as if a core before this one had kept it: what it was to be saved as, what it began from, and when
/// it was kept. (`Err`: it isn't, and there is no room, or it can't be begun. What becomes of the writing, the view `recoverable` says.)
pub fn takes_over(cx: &mut Cx<'_>, path: Place, text: &str, base: OnDisk, at: Wall) -> Result<(), Refusal> {
    let hash = hash_of(text.as_bytes());
    if cx.model.docs.copies.iter().any(|(_, copy)| copy.of == path && copy.hash == hash) {
        return Ok(());
    }
    if text.len() > COPY_BYTES_MAX || !has_room(cx, text.len() as u64 + HEAD_BYTES, 0) {
        return Err(Refusal::new(ErrorCode::TooLarge, "There is no room for this copy."));
    }
    let head = Head { path, rev: Count::default(), at, base, hash, boot: String::new(), instead_of: None };
    let keeps = journal::new(cx, head, Text::new(text));
    let head = keeps.head.clone();
    cx.begin(on::work(keeps), TakesOver(head, text.len()))
}
#[derive(Debug, Clone, PartialEq)]
struct TakesOver(Head, usize);
impl Unasked for TakesOver {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}
impl Step for TakesOver {
    type Came = Item;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Item, Refusal>) -> Outcome<Done> {
        if let Ok(item) = came {
            offer(cx, item.at.name().trim_end_matches(END).to_owned(), Copy::new(item, self.0, self.1));
        }
        Ok(Done {}.into())
    }
}

// ---- what is asked of them

pub fn recoverable(see: &See<'_>) -> Option<Table<String, RecoverableRow>> {
    see.model.docs.is_scanned.get(&())?;
    let row = |(name, copy): (&String, &Copy)| {
        // (whoever may not read it doesn't hear of it)
        crate::workspace::reach(see.model, see.who, &copy.of, For::Read).ok()?;
        let missing = matches!(copy.file?, File::IsGone { .. });
        // (in a folder of the user's own panels: `~/…/ui/*.js`)
        let drawn = copy.of.name().ends_with(".js") && copy.of.path().iter().any(|part| part == "ui");
        let row = RecoverableRow { path: see.file(&copy.of), rev: copy.rev, at: copy.at, bytes: Count::new(copy.bytes)?, diverged: copy.file? == File::HasAnother, missing, drawn };
        Some((name.clone(), row))
    };
    Some(Table(see.model.docs.copies.iter().filter(|(_, copy)| copy.is_offered()).filter_map(row).collect()))
}
fn copy<'a>(cx: &'a Cx<'_>, name: &str) -> Result<&'a Copy, Refusal> {
    let copy = cx.model.docs.copies.get(&name.to_owned()).filter(|copy| copy.is_offered());
    copy.ok_or_else(|| Refusal::new(ErrorCode::NotFound, "There is no such copy any more."))
}

/// Reads a copy, and its file if somebody is to be shown both.
#[derive(Debug, Clone, PartialEq)]
struct Fetches {
    item: Item,
    is_beside: bool,
    file: Option<(Place, Bounds)>,
}
struct Fetched {
    text: Vec<u8>,
    /// `None`: it is gone.
    file: Option<Read>,
}
impl Work for Fetches {
    type Made = Fetched;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Fetched, Refusal> {
        let files = outside.files();
        let text = if self.is_beside { files.read(&self.item.at, DOC_BYTES_MAX as usize, Over::Refuse)?.bytes } else { read(files, &self.item)?.1 };
        let file = match self.file {
            Some((place, bounds)) if files.at(&place, Last::Followed)?.is.is_some() => Some(disk::read_within(files, &place, &bounds)?),
            _ => None,
        };
        Ok(Fetched { text, file })
    }
}
/// The newest copy of this file.
pub fn compares(cx: &mut Cx<'_>, place: &Place, then: Compares) -> Outcome<DocCompareReply> {
    let copies = cx.model.docs.copies.iter().filter(|(_, copy)| copy.of == *place && copy.is_offered());
    let copy = copies.max_by_key(|(_, copy)| copy.at).map(|(_, copy)| copy);
    let Copy { item, is_beside, .. } = copy.ok_or_else(|| Refusal::new(ErrorCode::NotFound, "There is no copy of this file."))?.clone();
    cx.wait(on::work(Fetches { item, is_beside, file: None }), ComparesWith(then))
}
#[derive(Debug, Clone, PartialEq)]
struct ComparesWith(Compares);
impl Step for ComparesWith {
    type Came = Fetched;
    type Reply = DocCompareReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Fetched, Refusal>) -> Outcome<DocCompareReply> {
        let text = text_of(came?.text)?;
        self.0.with(cx, &text)
    }
}
fn text_of(bytes: Vec<u8>) -> Result<Text, Refusal> {
    let text = String::from_utf8(bytes).map_err(|_| Refusal::new(ErrorCode::NotReadable, "This copy isn't all UTF-8."))?;
    Ok(Text::new(&text))
}

/// Takes one away for good.
#[derive(Debug, Clone, PartialEq)]
struct Discards {
    item: Item,
    is_beside: bool,
}
impl Work for Discards {
    type Made = ();
    const POOL: Pool = Pool::Copies;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        if !self.is_beside {
            return journal::clear(outside.files(), self.item);
        }
        // (another program wrote that)
        let trashed = outside.files().trash(&self.item).map(drop);
        trashed.map_err(|not| Refusal::new(ErrorCode::NoAccess, format!("It can't be put into the Trash: {:?}.", not.why)))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Discarded(DocRecover);
impl Step for Discarded {
    type Came = ();
    type Reply = DocRecoverReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<DocRecoverReply> {
        came?;
        cx.model.docs.copies.remove(&self.0.copy);
        Ok(nothing().into())
    }
}
fn nothing() -> DocRecoverReply {
    DocRecoverReply { doc: None, text: None, disk: None, diverged: None, missing: None }
}

impl Handle for DocRecover {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let is_begun = cx.has_begun();
        let what = if self.action == RecoverAction::Compare { For::Read } else { For::Write };
        match copy(cx, &self.copy) {
            Ok(copy) => about_place(cx, &copy.of, what).map(|target| Target { is: Is::Itself, ..target }),
            Err(_) if is_begun => Ok(Target { is: Is::Itself, ..gone_since() }),
            Err(why) => Err(why),
        }
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<DocRecoverReply> {
        let Copy { item, is_beside, of, .. } = copy(cx, &self.copy)?.clone();
        if self.action == RecoverAction::Discard {
            return cx.wait(on::work(Discards { item, is_beside }), Discarded(self));
        }
        let bounds = bounds(cx.model, cx.caller, &of, For::Read)?;
        cx.wait(on::work(Fetches { item, is_beside, file: Some((of, bounds)) }), Recovers { of: self, began: cx.unit() })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Recovers {
    of: DocRecover,
    began: UnitNo,
}
impl Step for Recovers {
    type Came = Fetched;
    type Reply = DocRecoverReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Fetched, Refusal>) -> Outcome<DocRecoverReply> {
        let Fetched { text, file } = came?;
        let copy = copy(cx, &self.of.copy)?.clone();
        let is_other = file.as_ref().is_some_and(|file| has(file.hash) != copy.base);
        if self.of.action == RecoverAction::Compare {
            let missing = file.is_none();
            let text = Some(cx.stream(cx.link(), text.into()));
            let disk = file.and_then(|file| file.says).map(|says| cx.stream(cx.link(), says.text.bytes()));
            return Ok(DocRecoverReply { text, disk, diverged: Some(is_other), missing: Some(missing), ..nothing() }.into());
        }
        let file = file.ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("{} isn't there any more. Compare, and save the text somewhere else.", cx.see().named(&copy.of))))?;
        let text = text_of(text)?;
        let id = match cx.model.docs.at(&copy.of) {
            Some(id) if cx.model.docs.doc(id)?.settled >= self.began => return self.of.run(cx),
            Some(id) => {
                disk::sees(cx, id, Some(file));
                id
            }
            None => open::opens(cx, file),
        };
        let doc = cx.model.docs.doc(id)?;
        if doc.is_unsaved() || doc.saving.is_some() {
            return Err(Refusal::new(ErrorCode::UnsavedChanges, format!("{} is open with changes that aren't saved. Compare first.", cx.see().named(&copy.of))));
        }
        may_write(cx, id)?;
        // (it goes once the drive has the next one)
        cx.model.docs.copies.remove(&self.of.copy);
        let edits = cx.model.docs.doc(id)?.text.to(&text);
        if edits.is_empty() {
            journal::goes(cx, copy.item);
        } else {
            take(cx, id, Author::of(cx), edits, How::Another { is_in_file: false })?;
            let doc = cx.model.docs.open.change(&id).expect("just seen");
            doc.disk = copy.base;
            if let Some(before) = doc.journal.copy.replace(copy.item) {
                journal::goes(cx, before);
            }
        }
        open::close_if_done(cx, id);
        let diverged = cx.model.docs.doc(id).is_ok_and(|doc| doc.state() != DiskState::Same);
        let doc = cx.model.docs.doc(id).is_ok().then_some(id);
        Ok(DocRecoverReply { doc, diverged: Some(diverged), missing: Some(false), ..nothing() }.into())
    }
}
