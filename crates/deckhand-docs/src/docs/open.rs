//! Who has a document open, and for how long it is there.
//!
//! | Nobody has it open any more, and | what becomes of it |
//! |---|---|
//! | its text isn't saved | it stays, also without a tab |
//! | it is saved, on a disk that can't promise to keep it | the same as in the last row: until then its copy stays, too |
//! | it is saved, and nobody ever changed it | it goes |
//! | it is saved, and the last one closed it | it goes |
//! | it is saved, somebody changed it, and the last link was lost | it stays as long as that client can come back (`CLIENT_WAIT`): it finds its undo, and whether its last edit was taken. All such documents together have a bound, and the first that was left goes first |

use super::{
    Doc, Docs, View, about, about_place,
    change::Author,
    disk::{self, Read, Reads, has},
    gone_since, journal, may_decide, recover,
    save::{SAVE_WAIT, discard},
};
use crate::{
    engine::{Cx, Handle, Outcome, Step, io::LinkId, on},
    limits::{CLIENT_WAIT, DOCS_LEFT_BYTES_MAX},
    model::place::Place,
    workspace::{For, bounds},
};
use deckhand_protocol::{
    authority::{Is, Target},
    caller::Caller,
    command::{
        desk::UnsavedFate,
        files::{DocClose, DocCloseReply, DocOpen, DocOpenReply, DocTarget},
    },
    error::{ErrorCode, Refusal},
    id::{DocId, TabId},
    number::Count,
    policy::Reach,
    text::Line,
    which::OrAll,
};

// ---- who has it open

/// This client has a view of it from now on, in this tab if there is one. What it had in the tab before goes: a tab shows one
/// document. What others have there stays.
fn attach(cx: &mut Cx<'_>, id: DocId, link: LinkId, tab: Option<TabId>, interactive: bool) {
    let others = cx.model[Docs].views.iter().filter(|((other, of, at), _)| *other != id && *of == link && tab.is_some() && *at == tab);
    for other in others.map(|((other, ..), _)| *other).collect::<Vec<_>>() {
        forget(cx, other, |of, at| of == link && at == tab);
        close_if_done(cx, other);
    }
    let docs = &mut cx.model[Docs];
    if interactive {
        docs.views.change_each(|(doc, of, _), view| view.interactive &= !(*doc == id && *of == link));
    }
    docs.views.insert((id, link, tab), View { interactive });
    seen(cx, id);
    sweep(cx);
}
/// Takes these views of a document away.
pub fn forget(cx: &mut Cx<'_>, id: DocId, which: impl Fn(LinkId, Option<TabId>) -> bool) {
    cx.model[Docs].views.remove_each(|(doc, link, tab), _| *doc == id && which(*link, *tab));
    seen(cx, id);
}
/// This tab shows this file from now on, and no other. Who has the one before open there still has it.
pub fn shows(cx: &mut Cx<'_>, tab: TabId, file: Place) {
    let before = cx.model[Docs].shown.insert(tab, file.clone());
    for place in before.into_iter().chain([file]) {
        if let Some(id) = cx.model[Docs].at(&place) {
            seen(cx, id);
            close_if_done(cx, id);
        }
    }
    sweep(cx);
}
/// Notes whether anybody has it open, and if not, since when. After every change of either.
pub fn seen(cx: &mut Cx<'_>, id: DocId) {
    let left = (!cx.model[Docs].is_had(id)).then_some(cx.now().mono);
    cx.model[Docs].open.change(&id).expect("it is open").left = left;
    if left.is_some() {
        journal::is_left(cx, id);
    }
}
/// The last one closed it, and nothing in it would be lost.
pub fn close_if_done(cx: &mut Cx<'_>, id: DocId) -> bool {
    let is_done = cx.model[Docs].open.get(&id).is_some_and(|doc| doc.left.is_some() && !doc.needs_copy());
    if is_done {
        close(cx, id);
    }
    is_done
}
/// An update succeeded. Give up only the unsaved text the user agreed to, never a later edit or a save in progress.
pub fn discard_for_update(cx: &mut Cx<'_>, id: DocId, rev: Count) {
    if cx.model[Docs].open.get(&id).is_some_and(|doc| doc.rev == rev && doc.is_unsaved()) && !discard(cx, id) {
        close(cx, id);
    }
}
/// It is gone, with all that belongs to it, whatever was in it.
fn close(cx: &mut Cx<'_>, id: DocId) {
    let docs = &mut cx.model[Docs];
    let doc = docs.open.remove(&id).expect("it is open");
    for rev in doc.oldest.get() + 1..=doc.rev.get() {
        docs.history.remove(&(id, Count::new(rev).expect("it was one")));
    }
    docs.views.remove_each(|(of, ..), _| *of == id);
    journal::ends(cx, id, None);
    disk::follow(cx);
}

/// A link is gone, and every view that its client had. The client may come back.
pub fn went(cx: &mut Cx<'_>, link: LinkId) {
    let views = cx.model[Docs].views.iter();
    let docs: std::collections::BTreeSet<_> = views.filter(|((_, of, _), _)| *of == link).map(|((doc, ..), _)| *doc).collect();
    for doc in docs {
        forget(cx, doc, |of, _| of == link);
    }
    sweep(cx);
}
/// The documents that nobody has open and that lose nothing: those go that nobody can want any more, and the oldest of the
/// others if they are too many.
pub fn sweep(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let docs = &cx.model[Docs];
    let mut left: Vec<_> = docs.open.iter().filter_map(|(id, doc)| Some((doc.left.filter(|_| !doc.is_unsaved())?, *id))).collect();
    left.sort();
    let mut room = DOCS_LEFT_BYTES_MAX;
    let mut gone = vec![];
    for (since, id) in left.into_iter().rev() {
        let bytes = docs.bytes(id);
        if docs.open.get(&id).is_some_and(|doc| doc.oldest == doc.rev && !doc.needs_copy()) || since.after(CLIENT_WAIT) <= now || bytes > room {
            gone.push(id);
            // (what was left before it doesn't slip in where a large one had no room)
            room = if bytes > room { 0 } else { room };
        } else {
            room -= bytes;
        }
    }
    gone.into_iter().for_each(|id| close(cx, id));
}

// ---- the commands

/// Which file is meant.
fn named(cx: &Cx<'_>, target: &DocTarget) -> Result<Place, Refusal> {
    match target {
        DocTarget::Path(it) => cx.place(&it.path, None),
        DocTarget::Tab(it) => cx.model[Docs].shown.get(&it.tab).cloned().ok_or_else(|| Refusal::new(ErrorCode::NotFound, "This tab shows no document.")),
        DocTarget::Doc(it) => cx.model[Docs].doc(it.doc).map(|doc| doc.place.clone()),
    }
}
/// Which open document is meant.
pub fn find(cx: &Cx<'_>, target: &DocTarget) -> Result<DocId, Refusal> {
    if let DocTarget::Doc(it) = target {
        return cx.model[Docs].doc(it.doc).map(|_| it.doc);
    }
    cx.model[Docs].at(&named(cx, target)?).ok_or_else(|| Refusal::new(ErrorCode::NotFound, "This document isn't open."))
}
/// Whoever is told of every change. Nobody at another machine is.
fn may_attach(who: &Caller) -> bool {
    match who {
        Caller::UserElsewhere { .. } => false,
        Caller::Agent { agent, .. } => agent.machine.is_none(),
        _ => true,
    }
}

impl Handle<Docs> for DocOpen {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let place = named(cx, &self.target)?;
        match cx.model[Docs].at(&place) {
            Some(id) => about(cx, id, For::Read),
            None => about_place(cx, &place, For::Read),
        }
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<DocOpenReply> {
        if self.attach == Some(true) && !may_attach(cx.caller) {
            return Err(Refusal::new(ErrorCode::Unsupported, "A document is kept open only from its own machine."));
        }
        let place = named(cx, &self.target)?;
        match cx.model[Docs].at(&place) {
            Some(id) => Ok(opened(cx, id, &self).into()),
            None => {
                let bounds = bounds(cx.model, cx.caller, &place, For::Read)?;
                cx.wait(on::work(Reads(place, bounds)), Opening(self))
            }
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Opening(DocOpen);
impl Step for Opening {
    type Came = Read;
    type Reply = DocOpenReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Read, Refusal>) -> Outcome<DocOpenReply> {
        let place = named(cx, &self.0.target)?;
        // (somebody else can have opened it meanwhile, or the tab shows another file by now)
        if cx.model[Docs].at(&place).is_some() {
            return self.0.run(cx);
        }
        let mut read = came?;
        if read.place != place {
            return self.0.run(cx);
        }
        recover::scan(cx);
        read.beside.take().into_iter().for_each(|beside| recover::found(cx, beside));
        // (that two names are one file is known only here, once it was read)
        if let Some(id) = cx.model[Docs].which(&read) {
            about(cx, id, For::Read)?;
            let first = cx.model[Docs].doc(id)?.place.clone();
            if let DocTarget::Tab(it) = &self.0.target {
                shows(cx, it.tab, first);
            }
            return Ok(opened(cx, id, &self.0).into());
        }
        let id = opens(cx, read);
        let reply = opened(cx, id, &self.0);
        // (it was only read, and that a tab shows this file doesn't open it)
        if !cx.model[Docs].views.iter().any(|((of, ..), _)| *of == id) {
            close(cx, id);
        }
        Ok(reply.into())
    }
}
/// A document of what was just read, which nobody has open yet.
pub fn opens(cx: &mut Cx<'_>, read: Read) -> DocId {
    let id = cx.new_id();
    let says = read.says.expect("a text");
    let left = (!cx.model[Docs].tabs_of(&read.place).any(|_| true)).then_some(cx.now().mono);
    let doc = Doc::new(read.place, says.text, Count::default(), says.line_end, has(read.hash));
    cx.model[Docs].open.insert(id, Doc { lossy: says.lossy, is: Some(read.is), opened: read.opened, left, ..doc });
    disk::follow(cx);
    id
}
/// It is open: the text for whoever asked, and their view of it.
fn opened(cx: &mut Cx<'_>, id: DocId, ask: &DocOpen) -> DocOpenReply {
    let (link, serial) = (cx.link(), Author::of(cx).by);
    if let Some(link) = link.filter(|_| ask.attach == Some(true)) {
        let tab = match &ask.target {
            DocTarget::Path(_) => None,
            DocTarget::Tab(it) => Some(it.tab),
            DocTarget::Doc(it) => it.for_tab.filter(|tab| cx.model[Docs].tabs(id).any(|at| at == *tab)),
        };
        attach(cx, id, link, tab, ask.interactive == Some(true));
    }
    let docs = &cx.model[Docs];
    let doc = docs.open.get(&id).expect("it is open");
    let mine = docs.since(id, doc.oldest).into_iter().rev().find(|(_, batch)| batch.by == serial).and_then(|(rev, _)| Count::new(rev));
    let readonly = super::is_readonly(&cx.see(), doc);
    let (rev, line_end, oldest_base, saved, bytes) = (doc.rev, doc.line_end, doc.oldest, doc.saved, doc.text.bytes());
    DocOpenReply { doc: id, rev, line_end, readonly, text: cx.stream(link, bytes), serial, oldest_base, saved, mine }
}

impl Handle<Docs> for DocClose {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        if cx.model[Docs].doc(self.doc).is_err() {
            // (of one that never was, `run` says it)
            return Ok(gone_since());
        }
        // (whoever sits here can close what is open here, whatever has become of its project: `may_decide`)
        about(cx, self.doc, For::Read).or_else(|why| if *cx.caller == (Caller::UserHere {}) { Ok(Target::new(Reach::AllLocal, Is::Thing { started: false, taken_over: false })) } else { Err(why) })
    }
    /// It takes only the caller's own views away. A tab shows its file until whoever closes the tab says so: `let_go`.
    fn run(self, cx: &mut Cx<'_>) -> Outcome<DocCloseReply> {
        let (docs, link) = (&cx.model[Docs], cx.link());
        let doc = docs.doc(self.doc)?;
        let only = if let OrAll::This(it) = &self.which { Some(it.tab) } else { None };
        let goes = |of: LinkId, tab: Option<TabId>| Some(of) == link && (only.is_none() || tab == only);
        let stays = docs.who_has(self.doc).any(|(of, tab)| !of.is_some_and(|of| goes(of, tab)));
        let losing = self.losing.filter(|_| doc.is_unsaved());
        if let Some(losing) = losing {
            may_decide(cx, self.doc, Some(UnsavedFate::Discard))?;
            if !stays && losing != doc.rev {
                return Err(Refusal::new(ErrorCode::UnsavedChanges, format!("{} has been changed since.", cx.see().named(&doc.place))));
            }
        }
        let is_unsure = !doc.is_unsaved() && doc.needs_copy();
        let closed = !stays && !is_unsure && (losing.is_some() || !doc.is_unsaved());
        if closed && losing.is_some() && discard(cx, self.doc) {
            // Its file is being written. What becomes of that belongs to it, so all stays as it is until then.
            return cx.wait(on::word(SAVE_WAIT), Closing(self));
        }
        // Nothing refuses it from here on.
        forget(cx, self.doc, goes);
        if closed {
            close(cx, self.doc);
        }
        sweep(cx);
        let why = (!stays && is_unsure).then(|| Line::cleaned("It is saved, but this disk can't promise yet that it lasts. So Deckhand keeps the text for now."));
        Ok(DocCloseReply { closed, why }.into())
    }
}
/// Its text is written, or isn't.
#[derive(Debug, Clone, PartialEq)]
pub struct Closing(DocClose);
impl Step for Closing {
    type Came = ();
    type Reply = DocCloseReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<DocCloseReply> {
        came?;
        // (saved, and with nobody who has it open, it can have gone)
        if cx.model[Docs].doc(self.0.doc).is_err() { Ok(DocCloseReply { closed: true, why: None }.into()) } else { self.0.run(cx) }
    }
}
/// A save of it has ended.
pub fn written(cx: &mut Cx<'_>, id: DocId) {
    cx.end(&(), |step: &Closing| step.0.doc == id);
    sweep(cx);
}

/// A tab is gone, and with it every document that only it showed. Whoever closed it has decided about unsaved text.
pub fn let_go(cx: &mut Cx<'_>, tab: TabId) {
    let docs = &mut cx.model[Docs];
    let had: Vec<_> = docs.open.iter().map(|(id, _)| *id).filter(|id| docs.who_has(*id).any(|(_, at)| at == Some(tab))).collect();
    docs.shown.remove(&tab);
    docs.views.remove_each(|(.., at), _| *at == Some(tab));
    for id in had {
        let docs = &cx.model[Docs];
        // (what isn't saved was given up)
        let stays = docs.is_had(id) || docs.doc(id).is_ok_and(|doc| !doc.is_unsaved() && doc.needs_copy());
        if stays { seen(cx, id) } else { close(cx, id) }
    }
    sweep(cx);
}
