//! Writing a document's text to its file. **Three things are never mixed:** what the core has (`rev`), what the file had when somebody looked
//! last (`seen`), and what is on its way there (`saving`). A save that ends says only what became of its own revision.
//!
//! It replaces what the text began from, or what whoever saves has seen and named. If the file has anything else, nothing is written, and it
//! is read again: never by its size and its time, which another program can have put back.

use std::time::Duration;

use deckhand_files::save::{Saved, Why};
use deckhand_protocol::{
    authority::Target,
    command::{
        desk::Done,
        files::{DiskState, DocSave, DocSaveReply, OnDisk},
    },
    error::{ErrorCode, Refusal},
    id::DocId,
    number::Count,
    text::Sha256,
};

use super::{
    AllRules, Docs, News, about,
    change::may_write,
    disk::{Look, has, hash_of, look},
    gone_since, journal, open, recover,
};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Unasked,
        io::{
            Effect, Outside, Pool, Save, Work,
            files::{Files, Kind, Last},
        },
        on,
    },
    model::place::Place,
    workspace::For,
};

/// How long somebody waits for `News::Saved`. It always comes: a save that takes too long is given up before that.
pub const SAVE_WAIT: Duration = Duration::from_secs(120);

/// Writes its text to its file. `News::Saved` follows, maybe of an older revision that is being saved already.
pub fn save(cx: &mut Cx<'_>, id: DocId) -> Result<(), Refusal> {
    begin(cx, id, None)
}
/// `replacing`: what whoever saves has seen in the file.
fn begin(cx: &mut Cx<'_>, id: DocId, replacing: Option<OnDisk>) -> Result<(), Refusal> {
    let doc = cx.model[Docs].doc(id)?;
    if doc.saving.is_some() {
        return Ok(());
    }
    let refuse = |code, why: &str| Err(Refusal::new(code, format!("{} {why}", cx.see().named(&doc.place))));
    if doc.lossy {
        return refuse(ErrorCode::NoAccess, "isn't all UTF-8, so it can only be read here.");
    }
    match doc.state() {
        DiskState::Changed if replacing.is_none() => return refuse(ErrorCode::Conflict, "was changed by another program. Nothing was written."),
        DiskState::Missing if replacing.is_none() => return refuse(ErrorCode::Conflict, "isn't there any more. Nothing was written."),
        _ => {}
    }
    let (rev, text) = (doc.rev, doc.text.bytes());
    let instead_of = replacing.unwrap_or_else(|| doc.disk.clone());
    let mut folders = ExpectedFolders::default();
    for rule in cx.model.given::<AllRules>().0 {
        folders.0.extend(rule.may_say(cx, &doc.opened.real, &instead_of, &text)?.0);
    }
    let hash = hash_of(&text);
    let work = Save { to: doc.opened.real.clone(), text, instead_of, within: None };
    cx.begin(on::work(Writes(work, folders)), Saving { doc: id, rev, hash })?;
    let doc = cx.model[Docs].open.change(&id).expect("just seen");
    (doc.saving, doc.tried) = (Some(rev), Some((rev, hash)));
    Ok(())
}
/// Folders a write relies on: each name must still lead to this real directory at write time.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExpectedFolders(pub Vec<(Place, Place)>);
impl ExpectedFolders {
    pub fn check(&self, files: &mut dyn Files) -> Result<(), Refusal> {
        for (named, real) in &self.0 {
            let at = files.at(named, Last::Followed)?;
            if at.real != *real || !at.is.is_some_and(|is| is.kind == Kind::Folder) {
                return Err(Refusal::new(ErrorCode::Stale, "A folder no longer leads where expected. Nothing was written."));
            }
        }
        Ok(())
    }
}
/// Only the very place that whoever saves may write to: something there, or a folder above it, can have become a link to somewhere else since
/// it was opened. The next look says where it leads, and who may write there is asked anew.
#[derive(Debug, Clone, PartialEq)]
struct Writes(Save, ExpectedFolders);
impl Work for Writes {
    type Made = Saved;
    const POOL: Pool = <Save as Work>::POOL;
    const EFFECT: Effect = <Save as Work>::EFFECT;
    const AT_MOST: Duration = <Save as Work>::AT_MOST;
    fn work(self, outside: &mut dyn Outside) -> Result<Saved, Refusal> {
        let (files, to) = (outside.files(), &self.0.to);
        let above = to.folder().map(|folder| files.at(&folder, Last::Itself).map(|it| (it.real == folder, it.is))).transpose()?;
        if above.as_ref().is_some_and(|(is_itself, _)| !is_itself) || files.at(to, Last::Followed)?.real != *to {
            return Ok(Saved::Untouched(Why::Changed));
        }
        self.1.check(files)?;
        let within = above.and_then(|(_, is)| is).map(|is| is.id);
        Ok(files.save(&Save { within, ..self.0 }))
    }
}
/// Its text isn't wanted any more. A save that waits for its place is taken back, and whoever waits for it is told. Whether
/// there is one that has begun: `News::Saved` follows then.
pub fn discard(cx: &mut Cx<'_>, id: DocId) -> bool {
    let Some(saving) = cx.model[Docs].open.get(&id).and_then(|doc| doc.saving) else { return false };
    if !cx.is_queued(|step: &Saving| step.doc == id && step.rev == saving) {
        return true;
    }
    let doc = cx.model[Docs].open.change(&id).expect("just seen");
    (doc.saving, doc.tried) = (None, None);
    is_over(cx, id, &Err(Refusal::new(ErrorCode::Cancelled, "Its text was discarded.")));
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
        let unit = cx.unit();
        let Some(doc) = cx.model[Docs].open.change(&self.doc).filter(|doc| doc.saving == Some(self.rev)) else {
            // (it was taken back)
            return Ok(Done {}.into());
        };
        (doc.saving, doc.settled) = (None, unit);
        let (place, waits) = (doc.place.clone(), matches!(doc.look, Look::Waits(_)));
        if came.is_ok() {
            // (else a worker may still be at it: `disk::sees`)
            doc.tried = None;
        }
        let name = cx.see().named(&place);
        let refused = |code, why: &str| Err(Refusal::new(code, format!("{name} {why}")));
        let rev = match came {
            Ok(Saved::Saved(_)) => Ok(false),
            Ok(Saved::NotKept(..)) => Ok(true),
            Ok(Saved::Untouched(Why::Changed)) => refused(ErrorCode::Conflict, "was changed by another program. Nothing was written."),
            Ok(Saved::Untouched(Why::ReadOnly)) => refused(ErrorCode::NoAccess, "can't be written to."),
            Ok(Saved::Untouched(Why::TooLarge)) => refused(ErrorCode::TooLarge, "would be too large."),
            Ok(Saved::Untouched(Why::Failed(why))) => refused(ErrorCode::NoAccess, &format!("wasn't saved: {why}")),
            Ok(Saved::KeptBeside(beside, _)) => {
                recover::looks_beside(cx, &place);
                let beside = beside.file_name().unwrap_or_default().to_string_lossy().into_owned();
                refused(ErrorCode::Conflict, &format!("was written by another program at the same moment. The other text is beside it, in {beside}."))
            }
            Err(refusal) => Err(refusal),
        };
        let rev = rev.map(|is_unsure| {
            let doc = cx.model[Docs].open.change(&self.doc).expect("just seen");
            (doc.saved, doc.disk, doc.seen, doc.unsure) = (Some(self.rev), has(self.hash), has(self.hash), is_unsure.then_some(self.rev));
            // (which file it is now, the next look says)
            doc.is = None;
            journal::changed(cx, self.doc);
            self.rev
        });
        if rev.is_err() || waits {
            look(cx, self.doc);
        }
        is_over(cx, self.doc, &rev);
        open::written(cx, self.doc);
        Ok(Done {}.into())
    }
}
fn is_over(cx: &mut Cx<'_>, id: DocId, rev: &Result<Count, Refusal>) {
    let real = cx.model[Docs].open.get(&id).expect("a save of an open document").opened.real.clone();
    cx.tell(News::Saved { doc: id, real, rev: rev.clone() });
    let hash = cx.model[Docs].open.get(&id).and_then(|doc| if let OnDisk::File(it) = &doc.disk { Some(it.hash) } else { None });
    let saved = rev.clone().and_then(|saved| Ok(DocSaveReply { saved, disk: hash.ok_or_else(|| Refusal::new(ErrorCode::Gone, "It isn't open any more."))? }));
    cx.end(&saved, |step: &Saves| step.0.doc == id);
}
impl Unasked for Saving {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model[Docs].open.get(&self.doc).is_some_and(|doc| doc.saving == Some(self.rev))
    }
}

impl Handle<Docs> for DocSave {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        // (saved, and with nobody who has it open, it can have gone while this waited)
        if cx.has_begun() && cx.model[Docs].doc(self.doc).is_err() { Ok(gone_since()) } else { about(cx, self.doc, For::Write) }
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<DocSaveReply> {
        may_write(cx, self.doc)?;
        if cx.model[Docs].doc(self.doc)?.rev != self.rev {
            return Err(Refusal::new(ErrorCode::Stale, "Its text has been changed since."));
        }
        begin(cx, self.doc, self.replacing.clone())?;
        cx.wait(on::word(SAVE_WAIT), Saves(self))
    }
}
/// A save of it is over: of this revision, or of one before it that was on its way already.
#[derive(Debug, Clone, PartialEq)]
struct Saves(DocSave);
impl Step for Saves {
    type Came = Result<DocSaveReply, Refusal>;
    type Reply = DocSaveReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<DocSaveReply> {
        let reply = came??;
        if reply.saved >= self.0.rev {
            return Ok(reply.into());
        }
        // (with what was typed meanwhile: that is there for everybody to see)
        begin(cx, self.0.doc, None)?;
        cx.wait(on::word(SAVE_WAIT), self)
    }
}
