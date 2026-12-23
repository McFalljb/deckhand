//! The window's open documents as GPUI entities: [`Document`] drives one [`DocSync`] over a
//! [`DocSink`], and [`DocStore`] has one of them per file, whatever number of views and tabs show it.

use std::cell::{Ref, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use deckhand_wire::doc::DocPatch;
use deckhand_wire::result::CommandResult;
use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Subscription, Task};
use serde::Deserialize;

use crate::doc_sync::{Batch, DocRow, DocSink, DocSync, SyncEvent, ViewId};

/// Message ids of document commands: "doc:<n>".
const ID_PREFIX: &str = "doc:";

/// A row of State's `docs_recoverable`: unsaved text of a file, which the core found when it started.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Recoverable {
    pub journal_id: String,
    pub path: String,
    /// Unix seconds.
    pub created: i64,
    /// The file is another than the one that was edited.
    pub diverged: bool,
    pub missing: bool,
}

/// What the user wants done with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recover {
    Restore,
    Compare,
    Discard,
}

/// How the recoverable text differs from the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comparison {
    pub patch: Rc<str>,
    /// Both texts are compared to their ends: the core gives no more than [`COMPARE_MAX`] of each.
    pub whole: bool,
}

/// `DOC_COMPARE_MAX` (src/core/doc_service.odin): of a text to compare the core gives so much.
pub const COMPARE_MAX: usize = 4 << 20;

/// Whether `text` is all there is, as the core gave it to compare. (One cut within a character is up to
/// three bytes shorter.)
pub fn is_whole(text: &str) -> bool {
    text.len() + 3 < COMPARE_MAX
}

pub struct Document {
    sync: Rc<RefCell<DocSync>>,
    sink: Rc<dyn DocSink>,
    retry: Option<Task<()>>,
    /// The core said this path is a file open already (a link to it): that document has the one
    /// state of both and does the work, and this is another name for it.
    same_as: Option<(Entity<Document>, [Subscription; 2])>,
    recoverable: Option<Recoverable>,
    /// How [`Self::recoverable`] differs from the file, while the user looks at that.
    comparison: Option<Comparison>,
}

impl EventEmitter<SyncEvent> for Document {}
impl EventEmitter<Recover> for Document {}

impl Document {
    fn new(sync: DocSync, sink: Rc<dyn DocSink>) -> Self {
        Self { sync: Rc::new(RefCell::new(sync)), sink, retry: None, same_as: None, recoverable: None, comparison: None }
    }

    pub fn sync(&self) -> Ref<'_, DocSync> {
        self.sync.borrow()
    }

    /// Becomes another name for `first`, which takes over what this one had.
    fn join(&mut self, first: Entity<Document>, cx: &mut Context<Self>) {
        for event in self.sync.borrow_mut().take_events() {
            cx.emit(event);
        }
        self.retry = None;
        let shared = first.read(cx).sync.clone();
        let mine = std::mem::replace(&mut self.sync, shared).replace(DocSync::new("", 0));
        let follow = [
            cx.subscribe(&first, |_, _, event: &SyncEvent, cx| cx.emit(event.clone())),
            cx.observe(&first, |this, first, cx| {
                this.sync = first.read(cx).sync.clone(); // it may have joined another in turn
                let found = first.read(cx).recoverable.clone();
                this.set_recoverable(found.as_ref(), cx);
                cx.notify();
            }),
        ];
        self.same_as = Some((first.clone(), follow));
        first.update(cx, |d, cx| d.act(cx, |s| s.adopt(mine)));
    }

    /// Changes the document's state, then sends what there is to send and tells the views:
    /// `doc.update(cx, |d, cx| d.act(cx, |s| s.save()))`.
    pub fn act<R>(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut DocSync) -> R) -> R {
        let out = change(&mut self.sync.borrow_mut());
        self.pump(cx);
        out
    }

    /// The file's unsaved text from before the core stopped.
    pub fn recoverable(&self) -> Option<&Recoverable> {
        self.recoverable.as_ref()
    }

    pub fn comparison(&self) -> Option<&Comparison> {
        self.comparison.as_ref()
    }

    /// What the recoverable text changes in the file; None: the user has seen it.
    pub fn set_comparison(&mut self, comparison: Option<Comparison>, cx: &mut Context<Self>) {
        self.comparison = comparison.filter(|_| self.recoverable.is_some());
        cx.notify();
    }

    fn set_recoverable(&mut self, found: Option<&Recoverable>, cx: &mut Context<Self>) {
        if self.recoverable.as_ref() != found {
            (self.recoverable, self.comparison) = (found.cloned(), None);
            cx.notify();
        }
    }

    /// Batches a view has not taken: nothing to send or to tell.
    pub(crate) fn take_remote(&mut self, view: ViewId) -> Vec<Batch> {
        self.sync.borrow_mut().take_remote(view)
    }

    fn pump(&mut self, cx: &mut Context<Self>) {
        if let Some((first, _)) = &self.same_as {
            return first.clone().update(cx, |d, cx| d.pump(cx));
        }
        let now = cx.background_executor().now();
        let mut sync = self.sync.borrow_mut();
        while let Some((id, command)) = sync.poll(now) {
            if !self.sink.send(&format!("{ID_PREFIX}{id}"), &command) {
                sync.link_lost();
            }
        }
        self.retry = sync.retry_at().map(|at| {
            let wait = cx.background_executor().timer(at.saturating_duration_since(now));
            cx.spawn(async move |this, cx| {
                wait.await;
                let _ = this.update(cx, |this, cx| this.pump(cx));
            })
        });
        for event in sync.take_events() {
            cx.emit(event);
        }
        cx.notify();
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreEvent {
    /// The files with unsaved changes are now these (window.facts' `unsaved`).
    Unsaved(Vec<String>),
    /// The user chose what becomes of a document's recoverable text.
    Recover(Entity<Document>, Recover),
}

/// A file that is open.
#[derive(Clone, Debug)]
pub struct OpenDoc {
    /// The path it was opened by here, or else the core's: [`DocStore::get`] finds it by that.
    pub name: String,
    /// Where the core says it is.
    real: Option<String>,
}

impl OpenDoc {
    /// Where it is. Before the core has said so the disk is asked: not on the window's thread.
    pub fn place(&self) -> Option<PathBuf> {
        self.real.as_ref().map(PathBuf::from).or_else(|| deckhand_find::real_path(Path::new(&self.name)))
    }
}

pub struct DocStore {
    sink: Rc<dyn DocSink>,
    docs: Vec<Entity<Document>>,
    online: bool,
    unsaved: Vec<String>,
    /// State.docs as last told: a document finds its row here when the core has said its id.
    rows: Vec<DocRow>,
    /// `rows` are from before the link was lost.
    rows_old: bool,
    recoverable: Vec<Recoverable>,
}

impl EventEmitter<StoreEvent> for DocStore {}

impl DocStore {
    /// With no link yet: [`Self::link_up`] when there is one.
    pub fn new(sink: impl DocSink + 'static) -> Self {
        Self { sink: Rc::new(sink), docs: Vec::new(), online: false, unsaved: Vec::new(), rows: Vec::new(), rows_old: false, recoverable: Vec::new() }
    }

    /// The document of the file at `path` for editor tab `tab` (0: not a tab's), opened if need be.
    pub fn open(&mut self, path: &str, tab: u64, cx: &mut Context<Self>) -> Entity<Document> {
        if let Some(doc) = self.get(path, cx) {
            doc.update(cx, |d, cx| d.act(cx, |s| s.open_tab(tab)));
            return doc;
        }
        let mut sync = DocSync::new(path, tab);
        if !self.online {
            sync.link_lost();
        }
        let doc = cx.new(|_| Document::new(sync, self.sink.clone()));
        cx.observe(&doc, |this, _, cx| this.recount(cx)).detach();
        cx.subscribe(&doc, |this, doc, event: &SyncEvent, cx| {
            if *event == SyncEvent::Closed {
                this.docs.retain(|d| *d != doc);
                this.recount(cx);
            }
        })
        .detach();
        cx.subscribe(&doc, |_, doc, what: &Recover, cx| cx.emit(StoreEvent::Recover(doc, *what))).detach();
        self.docs.push(doc.clone());
        self.tell_recoverable(cx);
        doc.update(cx, |d, cx| d.pump(cx));
        doc
    }

    /// The document opened by this very `path`; only the core knows whether another path is the same
    /// file, and that may change with any save ([`Document::join`]). One whose last tab is closing is
    /// not it: that one goes.
    pub fn get(&self, path: &str, cx: &App) -> Option<Entity<Document>> {
        let is_it = |s: Ref<DocSync>| s.path() == path && !s.closing();
        self.docs.iter().find(|d| is_it(d.read(cx).sync())).cloned()
    }

    fn each(&self, cx: &mut Context<Self>, mut change: impl FnMut(&mut DocSync)) {
        for doc in &self.docs {
            doc.update(cx, |d, cx| d.act(cx, &mut change));
        }
    }

    /// The core's `result` message `id`. False: not a document command's.
    pub fn on_result(&mut self, id: &str, result: &CommandResult, cx: &mut Context<Self>) -> bool {
        let Some(id) = id.strip_prefix(ID_PREFIX).and_then(|n| n.parse().ok()) else { return false };
        for doc in &self.docs {
            let was = doc.read(cx).sync().live_id();
            let at = cx.background_executor().now();
            if !doc.update(cx, |d, _| d.sync.borrow_mut().on_reply(id, Some(result), at)) {
                continue;
            }
            let now = doc.read(cx).sync().live_id();
            if now != was {
                if let Some(first) = self.docs.iter().find(|d| *d != doc && d.read(cx).sync().live_id() == now).cloned() {
                    let doc = doc.clone();
                    self.docs.retain(|d| *d != doc);
                    doc.update(cx, |d, cx| d.join(first, cx));
                    return true;
                }
                if let Some(row) = self.rows.iter().find(|r| r.id == now) {
                    doc.update(cx, |d, _| d.sync.borrow_mut().on_row(row));
                }
                self.tell_recoverable(cx); // (its row has the path the core knows it by)
            }
            doc.update(cx, |d, cx| d.pump(cx));
            return true;
        }
        true // one nobody waits for any more
    }

    pub fn on_patch(&mut self, patch: &DocPatch, cx: &mut Context<Self>) {
        for doc in &self.docs {
            if doc.read(cx).sync().doc_id() == patch.doc_id {
                doc.update(cx, |d, cx| d.act(cx, |s| s.on_patch(patch)));
            }
        }
    }

    /// State.docs, when it changed.
    pub fn on_rows(&mut self, rows: &[DocRow], cx: &mut Context<Self>) {
        (self.rows, self.rows_old) = (rows.to_vec(), false);
        self.each(cx, |s| {
            if let Some(row) = rows.iter().find(|r| s.is_open() && r.id == s.doc_id()) {
                s.on_row(row);
            }
        });
    }

    /// State.docs_recoverable, when it changed.
    pub fn on_recoverable(&mut self, rows: &[Recoverable], cx: &mut Context<Self>) {
        self.recoverable = rows.to_vec();
        self.tell_recoverable(cx);
        cx.notify();
    }

    pub fn recoverable(&self) -> &[Recoverable] {
        &self.recoverable
    }

    fn tell_recoverable(&self, cx: &mut Context<Self>) {
        for doc in &self.docs {
            let found = {
                let sync = doc.read(cx).sync();
                let row = self.rows.iter().find(|r| r.id == sync.live_id() && !r.path.is_empty());
                let path = row.map_or(sync.path(), |r| &r.path);
                self.recoverable.iter().filter(|r| r.path == path).max_by_key(|r| r.created)
            };
            doc.update(cx, |d, cx| d.set_recoverable(found, cx));
        }
    }

    pub fn link_lost(&mut self, cx: &mut Context<Self>) {
        (self.online, self.rows_old) = (false, true);
        self.each(cx, DocSync::link_lost);
    }

    /// `same_core`: the core process that ran before the link was lost (hello's core_id).
    pub fn link_up(&mut self, same_core: bool, cx: &mut Context<Self>) {
        self.online = true;
        if !same_core && self.rows_old {
            self.rows.clear(); // its ids are another core's
        }
        self.each(cx, |s| s.link_up(same_core));
    }

    /// The files with unsaved changes, for window.facts.
    pub fn unsaved(&self) -> &[String] {
        &self.unsaved
    }

    /// What the core says of a document, once it has.
    pub fn row(&self, doc: &Entity<Document>, cx: &App) -> Option<&DocRow> {
        let id = doc.read(cx).sync().live_id();
        self.rows.iter().find(|r| id != 0 && r.id == id && !r.path.is_empty())
    }

    /// The file of a document that is here.
    pub fn file_of(&self, doc: &Entity<Document>, cx: &App) -> OpenDoc {
        OpenDoc { name: doc.read(cx).sync().path().to_owned(), real: self.row(doc, cx).map(|row| row.path.clone()) }
    }

    /// Every file that is open, here or only in the core. `None`: there is no link, and nobody knows.
    pub fn open_files(&self, cx: &App) -> Option<Vec<OpenDoc>> {
        let mut open: Vec<_> = self.docs.iter().filter(|d| !d.read(cx).sync().closing()).map(|d| self.file_of(d, cx)).collect();
        let here = |row: &DocRow| open.iter().any(|file| file.real.as_ref() == Some(&row.path));
        let others: Vec<_> = self.rows.iter().filter(|r| !here(r)).map(|r| OpenDoc { name: r.path.clone(), real: Some(r.path.clone()) }).collect();
        open.extend(others);
        (self.online && !self.rows_old).then_some(open)
    }

    /// The files with unsaved changes in any window, a browser's or one nobody has open now: by the paths
    /// they have here and by the core's, which may be another name of the same file. The core's word counts
    /// where nobody has it open here, or its text is on the way.
    pub fn unsaved_anywhere(&self, cx: &App) -> Vec<String> {
        let here = |id: u64| self.docs.iter().map(|d| d.read(cx).sync()).find(|s| s.live_id() == id);
        let dirty = |r: &&DocRow| here(r.id).map_or(r.dirty, |s| (s.dirty() || r.dirty && r.rev > s.rev()) && !s.discarding());
        self.unsaved.iter().chain(self.rows.iter().filter(dirty).map(|r| &r.path)).cloned().collect()
    }

    /// Every open document with unsaved changes.
    pub fn dirty(&self, cx: &App) -> Vec<Entity<Document>> {
        let dirty = |s: Ref<DocSync>| s.dirty() && !s.discarding() && !s.closing();
        self.docs.iter().filter(|d| dirty(d.read(cx).sync())).cloned().collect()
    }

    /// The ids of the ones that are unsaved in a tab nobody has looked at here yet.
    pub fn dirty_unseen(&self, cx: &App) -> Vec<u64> {
        let here = |id: u64| self.docs.iter().any(|d| d.read(cx).sync().live_id() == id);
        self.rows.iter().filter(|r| r.dirty && !r.tabs.is_empty() && !self.rows_old && !here(r.id)).map(|r| r.id).collect()
    }

    fn recount(&mut self, cx: &mut Context<Self>) {
        let now: Vec<String> = self.docs.iter().map(|d| d.read(cx).sync()).filter(|s| s.dirty() && !s.discarding()).map(|s| s.path().to_owned()).collect();
        if now != self.unsaved {
            self.unsaved = now.clone();
            cx.emit(StoreEvent::Unsaved(now));
        }
    }
}
