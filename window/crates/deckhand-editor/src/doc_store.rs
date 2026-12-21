//! The window's open documents as GPUI entities: [`Document`] drives one [`DocSync`] over a
//! [`DocSink`], and [`DocStore`] has one of them per file, whatever number of views and tabs show it.

use std::cell::{Ref, RefCell};
use std::rc::Rc;
use std::time::Instant;

use deckhand_wire::doc::DocPatch;
use deckhand_wire::result::CommandResult;
use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Subscription, Task};

use crate::doc_sync::{Batch, DocRow, DocSink, DocSync, SyncEvent, ViewId};

/// Message ids of document commands: "doc:<n>".
const ID_PREFIX: &str = "doc:";

pub struct Document {
    sync: Rc<RefCell<DocSync>>,
    sink: Rc<dyn DocSink>,
    retry: Option<Task<()>>,
    /// The core said this path is a file open already (a link to it): that document has the one
    /// state of both and does the work, and this is another name for it.
    same_as: Option<(Entity<Document>, [Subscription; 2])>,
}

impl EventEmitter<SyncEvent> for Document {}

impl Document {
    fn new(sync: DocSync, sink: Rc<dyn DocSink>) -> Self {
        Self { sync: Rc::new(RefCell::new(sync)), sink, retry: None, same_as: None }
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

    /// Batches a view has not taken: nothing to send or to tell.
    pub(crate) fn take_remote(&mut self, view: ViewId) -> Vec<Batch> {
        self.sync.borrow_mut().take_remote(view)
    }

    fn pump(&mut self, cx: &mut Context<Self>) {
        if let Some((first, _)) = &self.same_as {
            return first.clone().update(cx, |d, cx| d.pump(cx));
        }
        let now = Instant::now();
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
}

impl EventEmitter<StoreEvent> for DocStore {}

impl DocStore {
    /// With no link yet: [`Self::link_up`] when there is one.
    pub fn new(sink: impl DocSink + 'static) -> Self {
        Self { sink: Rc::new(sink), docs: Vec::new(), online: false, unsaved: Vec::new(), rows: Vec::new(), rows_old: false }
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
        cx.subscribe(&doc, |this, doc, event, cx| {
            if *event == SyncEvent::Closed {
                this.docs.retain(|d| *d != doc);
                this.recount(cx);
            }
        })
        .detach();
        self.docs.push(doc.clone());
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
            if !doc.update(cx, |d, _| d.sync.borrow_mut().on_reply(id, Some(result), Instant::now())) {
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

    fn recount(&mut self, cx: &mut Context<Self>) {
        let now: Vec<String> = self.docs.iter().map(|d| d.read(cx).sync()).filter(|s| s.dirty() && !s.discarding()).map(|s| s.path().to_owned()).collect();
        if now != self.unsaved {
            self.unsaved = now.clone();
            cx.emit(StoreEvent::Unsaved(now));
        }
    }
}
