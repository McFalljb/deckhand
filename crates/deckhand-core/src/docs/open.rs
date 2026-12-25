//! Who has a document open, and for how long it is there.
//!
//! | Nobody has it open any more, and | what becomes of it |
//! |---|---|
//! | its text isn't saved | it stays, also without a tab |
//! | it is saved, and nobody ever changed it | it goes |
//! | it is saved, and the last one closed it | it goes |
//! | it is saved, somebody changed it, and the last link was lost | it stays as long as that client can come back (`CLIENT_WAIT`): it finds its undo, and whether its last edit was taken. All such documents together have a bound, and the first that was left goes first |

use std::{borrow::Cow, time::Duration};

use deckhand_protocol::{
    authority::Target,
    caller::Caller,
    command::files::{DiskHas, DocClose, DocCloseReply, DocOpen, DocOpenReply, DocTarget, LineEnd, OnDisk},
    error::{ErrorCode, Refusal},
    id::{DocId, TabId},
    limits::DOC_BYTES_MAX,
    number::Count,
    text::Sha256,
    which::OrAll,
};
use sha2::Digest as _;

use super::{Doc, SAVE_WAIT, View, about, about_place, change::Author, discard, text::Text};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step,
        io::{Effect, LinkId, Outside, Pool, Work},
        on,
    },
    limits::{CLIENT_WAIT, DOCS_LEFT_BYTES_MAX},
    model::place::Place,
    workspace::For,
};

/// Reads a file to open it as a document.
#[derive(Debug, Clone, PartialEq)]
struct Reads(Place);
pub struct Read {
    place: Place,
    text: Text,
    line_end: LineEnd,
    lossy: bool,
    hash: Sha256,
}
impl Work for Reads {
    type Made = Read;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Read, Refusal> {
        let bytes = outside.read(&self.0, DOC_BYTES_MAX as usize)?;
        if !is_text(&bytes) {
            return Err(Refusal::new(ErrorCode::NotReadable, "This is a binary file. It isn't shown."));
        }
        let text = String::from_utf8_lossy(&bytes);
        if text.len() as u64 > DOC_BYTES_MAX {
            return Err(Refusal::new(ErrorCode::TooLarge, "The document would be too large."));
        }
        let hash = Sha256(sha2::Sha256::digest(&bytes).into());
        Ok(Read { place: self.0, text: Text::new(&text), line_end: line_end(&text), lossy: matches!(text, Cow::Owned(_)), hash })
    }
}
/// v1's rule (`looks_binary`): by its beginning, no zero, and few other bytes that no text has. (A letter that is cut in two
/// there counts, too: up to three bytes, of over 800 that it takes.)
fn is_text(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(8192)];
    let odd = head.iter().filter(|byte| **byte < b' ' && !matches!(byte, b'\n' | b'\r' | b'\t' | 0x1b | 0x0c | 0x08)).count();
    let invalid = head.utf8_chunks().map(|chunk| chunk.invalid().len()).sum::<usize>();
    !head.contains(&0) && (odd + invalid) * 10 <= head.len()
}
/// Its first line says it for all of them.
fn line_end(text: &str) -> LineEnd {
    let first = text.find('\n').map_or("", |at| &text[..at]);
    if first.ends_with('\r') { LineEnd::Crlf } else { LineEnd::Lf }
}

// ---- who has it open

/// This client has a view of it from now on, in this tab if there is one. What it had in the tab before goes: a tab shows one
/// document. What others have there stays.
fn attach(cx: &mut Cx<'_>, id: DocId, link: LinkId, tab: Option<TabId>, interactive: bool) {
    if let Some(tab) = tab {
        let others = cx.model.docs.open.iter().filter(|(other, doc)| **other != id && doc.tabs.contains(&tab));
        for other in others.map(|(other, _)| *other).collect::<Vec<_>>() {
            forget(cx, other, |of, at| of == link && at == Some(tab));
            leave(cx, other, tab);
            close_if_done(cx, other);
        }
    }
    let docs = &mut cx.model.docs;
    if interactive {
        docs.views.change_each(|(doc, of, _), view| view.interactive &= !(*doc == id && *of == link));
    }
    docs.views.insert((id, link, tab), View { interactive });
    if let Some(tab) = tab {
        let doc = docs.open.change(&id).expect("it is open");
        if !doc.tabs.contains(&tab) {
            doc.tabs.push(tab);
        }
    }
}
/// Takes these views of a document away, and the tabs in which nobody shows it any more.
pub fn forget(cx: &mut Cx<'_>, id: DocId, which: impl Fn(LinkId, Option<TabId>) -> bool) {
    let gone = cx.model.docs.views.remove_each(|(doc, link, tab), _| *doc == id && which(*link, *tab));
    gone.into_iter().filter_map(|(.., tab)| tab).for_each(|tab| leave(cx, id, tab));
    seen(cx, id);
}
/// The tab doesn't show it any more, unless somebody still has it open there.
fn leave(cx: &mut Cx<'_>, id: DocId, tab: TabId) {
    let docs = &mut cx.model.docs;
    if !docs.views.iter().any(|((doc, _, at), _)| *doc == id && *at == Some(tab)) {
        docs.open.change(&id).expect("it is open").tabs.retain(|it| *it != tab);
    }
    seen(cx, id);
}
/// Notes whether anybody has it open, and if not, since when. After every change of either.
pub fn seen(cx: &mut Cx<'_>, id: DocId) {
    let left = (!cx.model.docs.is_had(id)).then_some(cx.now().mono);
    cx.model.docs.open.change(&id).expect("it is open").left = left;
}
/// The last one closed it, and nothing in it would be lost.
fn close_if_done(cx: &mut Cx<'_>, id: DocId) -> bool {
    let is_done = cx.model.docs.open.get(&id).is_some_and(|doc| doc.left.is_some() && !doc.is_unsaved());
    if is_done {
        close(cx, id);
    }
    is_done
}
/// It is gone, with all that belongs to it, whatever was in it.
fn close(cx: &mut Cx<'_>, id: DocId) {
    let docs = &mut cx.model.docs;
    let doc = docs.open.remove(&id).expect("it is open");
    for rev in doc.oldest.get() + 1..=doc.rev.get() {
        docs.history.remove(&(id, Count::new(rev).expect("it was one")));
    }
    docs.views.remove_each(|(of, ..), _| *of == id);
}

/// A link is gone, and every view that its client had. The client may come back.
pub fn went(cx: &mut Cx<'_>, link: LinkId) {
    let views = cx.model.docs.views.iter();
    let docs: std::collections::BTreeSet<_> = views.filter(|((_, of, _), _)| *of == link).map(|((doc, ..), _)| *doc).collect();
    for doc in docs {
        // (its tabs are still there)
        cx.model.docs.views.remove_each(|(of, at, _), _| *of == doc && *at == link);
        seen(cx, doc);
    }
    sweep(cx);
}
/// The documents that nobody has open and that lose nothing: those go that nobody can want any more, and the oldest of the
/// others if they are too many.
pub fn sweep(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let docs = &cx.model.docs;
    let mut left: Vec<_> = docs.open.iter().filter_map(|(id, doc)| Some((doc.left.filter(|_| !doc.is_unsaved())?, *id))).collect();
    left.sort();
    let mut room = DOCS_LEFT_BYTES_MAX;
    let mut gone = vec![];
    for (since, id) in left.into_iter().rev() {
        let bytes = docs.bytes(id);
        if docs.open.get(&id).is_some_and(|doc| doc.oldest == doc.rev) || since.after(CLIENT_WAIT) <= now || bytes > room {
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
        DocTarget::Tab(it) => cx.model.docs.shown.get(&it.tab).cloned().ok_or_else(|| Refusal::new(ErrorCode::NotFound, "This tab shows no document.")),
    }
}
/// Whoever is told of every change. Nobody at another machine is.
fn may_attach(who: &Caller) -> bool {
    match who {
        Caller::UserElsewhere { .. } => false,
        Caller::Agent { agent, .. } => agent.machine.is_none(),
        _ => true,
    }
}

impl Handle for DocOpen {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about_place(cx, &named(cx, &self.target)?, For::Read)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<DocOpenReply> {
        if self.attach == Some(true) && !may_attach(cx.caller) {
            return Err(Refusal::new(ErrorCode::Unsupported, "A document is kept open only from its own machine."));
        }
        let place = named(cx, &self.target)?;
        match cx.model.docs.at(&place) {
            Some(id) => Ok(opened(cx, id, &self).into()),
            None => cx.wait(on::work(Reads(place)), Opening(self)),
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
        if cx.model.docs.at(&place).is_some() {
            return self.0.run(cx);
        }
        let read = came?;
        if read.place != place {
            return self.0.run(cx);
        }
        let id = cx.new_id();
        let doc = Doc::new(place, read.text, Count::default(), read.line_end, OnDisk::File(DiskHas { hash: read.hash }));
        cx.model.docs.open.insert(id, Doc { lossy: read.lossy, ..doc });
        let reply = opened(cx, id, &self.0);
        // (nobody has it if it was only read)
        seen(cx, id);
        close_if_done(cx, id);
        Ok(reply.into())
    }
}
/// It is open: the text for whoever asked, and their view of it.
fn opened(cx: &mut Cx<'_>, id: DocId, ask: &DocOpen) -> DocOpenReply {
    let (link, serial) = (cx.link(), Author::of(cx).by);
    if let Some(link) = link.filter(|_| ask.attach == Some(true)) {
        let tab = if let DocTarget::Tab(it) = &ask.target { Some(it.tab) } else { None };
        attach(cx, id, link, tab, ask.interactive == Some(true));
        seen(cx, id);
    }
    let docs = &cx.model.docs;
    let doc = docs.open.get(&id).expect("it is open");
    let mine = docs.since(id, doc.oldest).into_iter().rev().find(|(_, batch)| batch.by == serial).and_then(|(rev, _)| Count::new(rev));
    let readonly = super::is_readonly(&cx.see(), doc);
    let (rev, line_end, oldest_base, saved, bytes) = (doc.rev, doc.line_end, doc.oldest, doc.saved, doc.text.bytes());
    DocOpenReply { doc: id, rev, line_end, readonly, text: cx.stream(link, bytes), serial, oldest_base, saved, mine }
}

impl Handle for DocClose {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, self.doc, For::Read)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<DocCloseReply> {
        cx.model.docs.doc(self.doc)?;
        let only = if let OrAll::This(it) = &self.which { Some(it.tab) } else { None };
        if let Some(link) = cx.link() {
            forget(cx, self.doc, |of, tab| of == link && (only.is_none() || tab == only));
        }
        if let Some(tab) = only {
            // (its view can have gone with a link)
            leave(cx, self.doc, tab);
        }
        let doc = cx.model.docs.doc(self.doc)?;
        if doc.left.is_none() || doc.is_unsaved() && self.losing.is_none() {
            return Ok(DocCloseReply { closed: false }.into());
        }
        if doc.is_unsaved() {
            if self.losing != Some(doc.rev) {
                return Err(Refusal::new(ErrorCode::UnsavedChanges, format!("{} has been changed since.", cx.see().named(&doc.place))));
            }
            if discard(cx, self.doc) {
                // Its file is being written. What becomes of that belongs to it, so it stays until then.
                return cx.wait(on::word(SAVE_WAIT), Closing(self));
            }
        }
        close(cx, self.doc);
        Ok(DocCloseReply { closed: true }.into())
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
        self.0.run(cx)
    }
}
/// A save of it has ended.
pub fn written(cx: &mut Cx<'_>, id: DocId) {
    cx.end(&(), |step: &Closing| step.0.doc == id);
    sweep(cx);
}

/// A tab is gone, and with it every document that only it showed. Whoever closed it has decided about unsaved text.
pub fn let_go(cx: &mut Cx<'_>, tab: TabId) {
    let docs = &mut cx.model.docs;
    docs.shown.remove(&tab);
    docs.views.remove_each(|(.., at), _| *at == Some(tab));
    let had: Vec<_> = docs.open.iter().filter(|(_, doc)| doc.tabs.contains(&tab)).map(|(id, _)| *id).collect();
    for id in had {
        cx.model.docs.open.change(&id).expect("just seen").tabs.retain(|it| *it != tab);
        if cx.model.docs.is_had(id) { seen(cx, id) } else { close(cx, id) }
    }
}
