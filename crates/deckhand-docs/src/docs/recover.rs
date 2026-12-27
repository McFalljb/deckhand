//! What is offered of unsaved text that a core before this one had, and of another program's text that a save put aside.
//!
//! **To bring a text back isn't permission to write over the file.** It comes into the editor, unsaved, and stands on what it began from. If
//! the file has anything else by now, that is a conflict like any other, which only the user ends. A copy goes when they say so, or once the
//! drive has the one that took its place. And it is as secret as its file was when it was made, whatever has become of that.
//!
//! | The file, when somebody looks | What becomes of the copy |
//! |---|---|
//! | has the same text, and its drive has that for sure | it goes |
//! | has what the copy began from, or another text | it is offered, and says which |
//! | is gone | it is offered, to compare; from a folder that is still there for 14 days |
//! | can't be looked at | it is offered as if the file had another text |

use std::{collections::BTreeSet, ffi::OsStr, time::Duration};

use super::{
    Doc, Docs,
    change::{Author, How, may_write, take},
    disk::{self, NOTHING, Read, has, hash_of},
    gone_since,
    journal::{self, At, Copy, END, HEAD_BYTES, Head, NO_HASH, Why},
    open, target,
    text::Text,
};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Unasked, UnitNo,
        io::{
            Effect, Outside, Pool, Work,
            files::{self, Files, Item, Last, Listed},
        },
        on,
    },
    limits::{COPY_BYTES_MAX, COPY_WAIT},
    model::place::{Place, Way},
    views::See,
    workspace::{Bounds, For, Opened, bounds},
};
use deckhand_files::{
    acts::{Hitch, Kind, Over},
    save::{before_left_of, is_left_of},
};
use deckhand_protocol::{
    authority::{Is, Target},
    command::{
        desk::Done,
        files::{DiskState, DocRecover, DocRecoverReply, OnDisk, RecoverAction},
    },
    error::{ErrorCode, Refusal},
    limits::DOC_BYTES_MAX,
    number::Count,
    table::Table,
    text::{Sha256, Wall},
    view::RecoverableRow,
};

// ---- finding them

/// Reads every copy in our own folder, and says which nobody needs any more. None of the user's files, which can be on a disk that is slow.
#[derive(Debug, Clone, PartialEq)]
struct Scans(Place);
const PAGE: usize = 256;
impl Work for Scans {
    type Made = Vec<(String, Copy)>;
    const POOL: Pool = Pool::Copies;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(60);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let files = outside.files();
        let (mut found, mut after) = (vec![], None);
        if files.at(&self.0, Last::Itself)?.is.is_none() {
            return Ok(found);
        }
        loop {
            let page = files.page(&self.0, after.as_ref(), PAGE)?;
            for (way, is) in page.entries.into_iter().filter(|(_, is)| is.kind == Kind::File) {
                let Some((name, at)) = way.text().and_then(|name| Some((name.strip_suffix(END)?, way.from(&self.0)?))) else { continue };
                // (one that can't be read stays, and isn't offered)
                let Ok((head, text)) = read(files, &at) else { continue };
                found.push((name.to_owned(), Copy { head, bytes: text.len() as u64, at: At::There(Item { at, is }), why: Why::Offered(None) }));
            }
            after = page.more;
            if after.is_none() {
                break;
            }
        }
        // (a core ended between making the next one and taking this one away)
        let replaced: BTreeSet<_> = found.iter().flat_map(|(_, copy)| copy.head.instead_of.clone()).collect();
        found.iter_mut().filter(|(name, _)| replaced.contains(name)).for_each(|(_, copy)| copy.why = Why::Goes);
        Ok(found)
    }
}
/// One of our own copies, if all of it is there.
fn read(files: &mut dyn Files, at: &Place) -> Result<(Head, Vec<u8>), Refusal> {
    let broken = || Refusal::new(ErrorCode::NotReadable, "This copy can't be read.");
    let mut bytes = files.read(at, COPY_BYTES_MAX + HEAD_BYTES as usize, Over::Refuse)?.bytes;
    let line = bytes.iter().position(|byte| *byte == b'\n').ok_or_else(broken)?;
    let head: Head = serde_json::from_slice(&bytes[..line]).map_err(|_| broken())?;
    let text = bytes.split_off(line + 1);
    if hash_of(&text) == head.hash { Ok((head, text)) } else { Err(broken()) }
}
/// Asked at the start, and again when a document is opened if it failed.
pub fn scan(cx: &mut Cx<'_>) {
    if cx.model[Docs].is_scanned.is_empty() {
        let _ = cx.begin(on::work(Scans(journal::folder(cx.model))), Scanned);
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Scanned;
impl Unasked for Scanned {}
impl Step for Scanned {
    type Came = Vec<(String, Copy)>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        if let Ok(found) = came {
            cx.model[Docs].is_scanned.insert((), ());
            for (name, copy) in found {
                // (what this core has made meanwhile it knows itself)
                if cx.model[Docs].copies.get(&name).is_none() {
                    cx.model[Docs].copies.insert(name.clone(), copy);
                    looks(cx, &name);
                }
            }
        }
        Ok(Done {}.into())
    }
}
/// It is shown as soon as somebody has looked at its file.
pub fn looks(cx: &mut Cx<'_>, name: &str) {
    let Some(copy) = cx.model[Docs].copies.get(&name.to_owned()).filter(|copy| copy.why == Why::Offered(None)) else { return };
    let look = LooksBeside { place: copy.head.path.clone(), base: copy.head.base.clone(), hash: copy.head.hash };
    if cx.begin(on::work(look), Looks(name.to_owned())).is_err() {
        cx.model[Docs].copies.change(&name.to_owned()).expect("just seen").why = Why::Offered(Some(DiskState::Changed));
    }
}

/// What saves of this file have left there that were cut short.
pub type Beside = (Place, Vec<(String, Copy)>);
/// How a copy's file is, whether its folder is there, and what is beside it.
#[derive(Debug, Clone, PartialEq)]
struct LooksBeside {
    place: Place,
    base: OnDisk,
    hash: Sha256,
}
impl Work for LooksBeside {
    /// Instead of the first: nobody needs the copy any more. Of the last: nobody could look.
    type Made = (Option<DiskState>, bool, Option<Beside>);
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let files = outside.files();
        let found = files.at(&self.place, Last::Followed)?;
        let read = found.is.as_ref().map(|_| files.read(&self.place, DOC_BYTES_MAX as usize, Over::Refuse).map(|read| (hash_of(&read.bytes), read.is)));
        let hash = read.as_ref().and_then(|read| read.as_ref().ok()).map(|(hash, _)| *hash);
        let its = match read {
            None => Some(DiskState::Missing),
            // (a core can have ended before the drive had it for sure)
            Some(Ok((hash, is))) if hash == self.hash => files.keep(&Listed::only(is)).err().map(|_| DiskState::Same),
            Some(Ok((hash, _))) if has(hash) == self.base => Some(DiskState::Same),
            _ => Some(DiskState::Changed),
        };
        let has_folder = self.place.folder().is_some_and(|folder| files.at(&folder, Last::Followed).is_ok_and(|it| it.is.is_some()));
        let sign_in = files.class(&self.place).max(files.class(&found.real));
        Ok((its, has_folder, left(files, &Opened { real: found.real, sign_in }, hash)))
    }
}
/// What saves of this file have left beside it that were cut short, but for what it has itself.
pub fn left(files: &mut dyn Files, opened: &Opened, hash: Option<Sha256>) -> Option<Beside> {
    let real = &opened.real;
    let (folder, name) = (real.folder()?, OsStr::new(real.name()));
    let page = files.page(&folder, Some(&Way::new(before_left_of(name))?), 16).ok()?;
    let left = page.entries.into_iter().take_while(|(way, _)| is_left_of(name, way.path().as_os_str()));
    let left: Vec<_> = left.filter(|(_, is)| is.kind == Kind::File).collect();
    let copy = |(way, is): (Way, _)| {
        let item = Item { at: way.from(&folder)?, is };
        let text = files.read(&item.at, DOC_BYTES_MAX as usize, Over::Refuse).ok()?.bytes;
        let (its, at) = (hash_of(&text), Wall::at(item.is.written / 1_000_000));
        let head = Head { path: real.clone(), opened: Some(opened.clone()), rev: Count::default(), at, base: NOTHING, hash: its, instead_of: vec![] };
        (hash != Some(its)).then_some((way.text()?.to_owned(), Copy { head, bytes: text.len() as u64, at: At::There(item), why: Why::Beside }))
    };
    Some((real.clone(), left.into_iter().filter_map(copy).collect()))
}
/// These are beside this file now, and no others.
pub fn found(cx: &mut Cx<'_>, (real, left): Beside) {
    cx.model[Docs].copies.remove_each(|_, copy| copy.why == Why::Beside && copy.head.path == real);
    left.into_iter().for_each(|(name, copy)| _ = cx.model[Docs].copies.insert(name, copy));
}
/// A save has just put something there.
pub fn looks_beside(cx: &mut Cx<'_>, place: &Place) {
    // (without room, the next one who opens it finds that)
    let _ = cx.begin(on::work(LooksBeside { place: place.clone(), base: NOTHING, hash: NO_HASH }), Looks(String::new()));
}
/// The copy whose file this is about, if there is one.
#[derive(Debug, Clone, PartialEq)]
struct Looks(String);
impl Unasked for Looks {}
impl Step for Looks {
    type Came = <LooksBeside as Work>::Made;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        let (its, has_folder, beside) = came.unwrap_or((Some(DiskState::Changed), false, None));
        beside.into_iter().for_each(|beside| found(cx, beside));
        let now = cx.now().wall.ms();
        if let Some(copy) = cx.model[Docs].copies.change(&self.0).filter(|copy| copy.why == Why::Offered(None)) {
            let is_forgotten = its == Some(DiskState::Missing) && has_folder && now - copy.head.at.ms() > COPY_WAIT.as_millis() as i64;
            copy.why = if its.is_none() || is_forgotten { Why::Goes } else { Why::Offered(its) };
        }
        Ok(Done {}.into())
    }
}

// ---- what is asked of them
impl Copy {
    /// How its file is, if somebody is to be shown it. What is beside a file is always another text.
    fn its(&self) -> Option<DiskState> {
        match self.why {
            Why::Offered(its) => its,
            Why::Beside => Some(DiskState::Changed),
            Why::Of(_) | Why::Goes => None,
        }
    }
}
pub fn recoverable(see: &See<'_>) -> Option<Table<String, RecoverableRow>> {
    see.model[Docs].is_scanned.get(&())?;
    let row = |(name, copy): (&String, &Copy)| {
        let (its, head) = (copy.its()?, &copy.head);
        // (whoever may not read it doesn't hear of it)
        copy.reach(see.model, see.who, For::Read).ok()?;
        // (in a folder of the user's own panels: `~/…/ui/*.js`)
        let drawn = head.path.name().ends_with(".js") && head.path.path().iter().any(|part| part == "ui");
        let row =
            RecoverableRow { path: see.file(&head.path), rev: head.rev, at: head.at, bytes: Count::new(copy.bytes)?, diverged: its == DiskState::Changed, missing: its == DiskState::Missing, drawn };
        Some((name.clone(), row))
    };
    Some(Table(see.model[Docs].copies.iter().filter_map(row).collect()))
}
/// One that this caller may read. (whether there is another one, nobody is told)
fn copy<'a>(cx: &'a Cx<'_>, name: &str) -> Result<&'a Copy, Refusal> {
    let copy = cx.model[Docs].copies.get(&name.to_owned()).filter(|copy| copy.its().is_some() && copy.reach(cx.model, cx.caller, For::Read).is_ok());
    copy.ok_or_else(|| Refusal::new(ErrorCode::NotFound, "There is no such copy any more."))
}
/// The newest one of a document's file that this caller may read.
pub fn newest(cx: &Cx<'_>, doc: &Doc) -> Result<Copy, Refusal> {
    let is_its = |copy: &&Copy| {
        copy.its().is_some() && (copy.head.path == doc.place || copy.head.opened.as_ref().is_some_and(|it| it.real == doc.opened.real)) && copy.reach(cx.model, cx.caller, For::Read).is_ok()
    };
    let newest = cx.model[Docs].copies.iter().map(|(_, copy)| copy).filter(is_its).max_by_key(|copy| copy.head.at);
    newest.cloned().ok_or_else(|| Refusal::new(ErrorCode::NotFound, "There is no copy of this file."))
}

/// Reads what somebody is to be shown: a copy, a file, or both.
#[derive(Debug, Clone, PartialEq)]
pub struct Fetches {
    pub copy: Option<Copy>,
    pub file: Option<(Place, Bounds)>,
}
pub struct Fetched {
    pub text: Option<Vec<u8>>,
    /// `None`: it is gone.
    pub file: Option<Result<Read, Refusal>>,
}
impl Work for Fetches {
    type Made = Fetched;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Fetched, Refusal> {
        let files = outside.files();
        let text = |copy: Copy| {
            let at = &copy.item().expect("it is there").at;
            if copy.why == Why::Beside { files.read(at, DOC_BYTES_MAX as usize, Over::Refuse).map(|it| it.bytes) } else { read(files, at).map(|it| it.1) }
        };
        let text = self.copy.map(text).transpose()?;
        let file = self.file.and_then(|(place, bounds)| match files.at(&place, Last::Followed) {
            Ok(files::Found { is: None, .. }) => None,
            Ok(_) => Some(disk::read_within(files, &place, &bounds)),
            Err(why) => Some(Err(why)),
        });
        Ok(Fetched { text, file })
    }
}
pub fn text_of(bytes: Vec<u8>) -> Result<Text, Refusal> {
    let text = String::from_utf8(bytes).map_err(|_| Refusal::new(ErrorCode::NotReadable, "This copy isn't all UTF-8."))?;
    Ok(Text::new(&text))
}

/// Puts what is beside the user's file into the Trash.
#[derive(Debug, Clone, PartialEq)]
struct Discards(Item);
impl Work for Discards {
    type Made = ();
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        match outside.files().trash(&self.0) {
            Ok(_) | Err(files::NotDone { why: Hitch::Missing, .. }) => Ok(()),
            Err(not) => Err(Refusal::new(ErrorCode::NoAccess, format!("It can't be put into the Trash: {:?}.", not.why))),
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Discarded(String);
impl Step for Discarded {
    type Came = ();
    type Reply = DocRecoverReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<DocRecoverReply> {
        came?;
        cx.model[Docs].copies.remove(&self.0);
        Ok(nothing().into())
    }
}
fn nothing() -> DocRecoverReply {
    DocRecoverReply { doc: None, text: None, disk: None, diverged: None, missing: None }
}

impl Handle<Docs> for DocRecover {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let is_begun = cx.has_begun();
        let what = if self.action == RecoverAction::Compare { For::Read } else { For::Write };
        match copy(cx, &self.copy) {
            Ok(copy) => copy.reach(cx.model, cx.caller, what).map(|it| Target { is: Is::Itself, ..target(it) }),
            Err(_) if is_begun => Ok(Target { is: Is::Itself, ..gone_since() }),
            Err(why) => Err(why),
        }
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<DocRecoverReply> {
        let copy = copy(cx, &self.copy)?.clone();
        if self.action == RecoverAction::Discard {
            if copy.why == Why::Beside {
                return cx.wait(on::work(Discards(copy.item().expect("it is there").clone())), Discarded(self.copy));
            }
            cx.model[Docs].copies.change(&self.copy).expect("just seen").why = Why::Goes;
            return Ok(nothing().into());
        }
        let bounds = bounds(cx.model, cx.caller, &copy.head.path, For::Read)?;
        let file = Some((copy.head.path.clone(), bounds));
        cx.wait(on::work(Fetches { copy: Some(copy), file }), Recovers { of: self, began: cx.unit() })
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
        let (text, Copy { head, why, .. }) = (text.expect("a copy"), copy(cx, &self.of.copy)?.clone());
        if self.of.action == RecoverAction::Compare {
            let missing = file.is_none();
            let is_other = file.as_ref().is_some_and(|file| file.as_ref().map_or(true, |file| has(file.hash) != head.base));
            let text = Some(cx.stream(cx.link(), text.into()));
            let disk = file.and_then(|file| file.ok()?.says).map(|says| cx.stream(cx.link(), says.text.bytes()));
            return Ok(DocRecoverReply { text, disk, diverged: Some(is_other), missing: Some(missing), ..nothing() }.into());
        }
        let name = cx.see().named(&head.path);
        let file = file.ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("{name} isn't there any more. Compare, and save the text somewhere else.")))??;
        let text = text_of(text)?;
        let id = match cx.model[Docs].which(&file) {
            Some(id) if cx.model[Docs].doc(id)?.settled >= self.began => return self.of.run(cx),
            Some(id) => {
                disk::sees(cx, id, Some(file));
                id
            }
            None => open::opens(cx, file),
        };
        let doc = cx.model[Docs].doc(id)?;
        if doc.is_unsaved() || doc.saving.is_some() {
            return Err(Refusal::new(ErrorCode::UnsavedChanges, format!("{name} is open with changes that aren't saved. Compare first.")));
        }
        may_write(cx, id)?;
        let edits = cx.model[Docs].doc(id)?.text.to(&text);
        if !edits.is_empty() {
            take(cx, id, Author::of(cx), edits, How::Another { is_in_file: false })?;
            cx.model[Docs].open.change(&id).expect("just seen").disk = head.base;
        }
        if why != Why::Beside {
            // (its document has it from now on, until the drive has the next one)
            let rev = cx.model[Docs].doc(id)?.rev;
            let copy = cx.model[Docs].copies.change(&self.of.copy).expect("just seen");
            (copy.why, copy.head.rev) = (Why::Of(id), rev);
        }
        journal::changed(cx, id);
        open::close_if_done(cx, id);
        let diverged = cx.model[Docs].doc(id).is_ok_and(|doc| doc.state() != DiskState::Same);
        let doc = cx.model[Docs].doc(id).is_ok().then_some(id);
        Ok(DocRecoverReply { doc, diverged: Some(diverged), missing: Some(false), ..nothing() }.into())
    }
}
