//! The window's open documents as GPUI entities: [`Document`] drives one [`DocSync`] over a
//! [`DocSink`], and [`DocStore`] has one of them per file, whatever number of views and tabs show it.

use std::rc::Rc;
use std::time::Instant;

use deckhand_wire::doc::DocPatch;
use deckhand_wire::result::CommandResult;
use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Task};

use crate::doc_sync::{Batch, DocRow, DocSink, DocSync, SyncEvent, ViewId};

/// Message ids of document commands: "doc:<n>".
const ID_PREFIX: &str = "doc:";

pub struct Document {
    sync: DocSync,
    sink: Rc<dyn DocSink>,
    retry: Option<Task<()>>,
}

impl EventEmitter<SyncEvent> for Document {}

impl Document {
    fn new(sync: DocSync, sink: Rc<dyn DocSink>) -> Self {
        Self { sync, sink, retry: None }
    }

    pub fn sync(&self) -> &DocSync {
        &self.sync
    }

    /// Changes the document's state, then sends what there is to send and tells the views:
    /// `doc.update(cx, |d, cx| d.act(cx, |s| s.save()))`.
    pub fn act<R>(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut DocSync) -> R) -> R {
        let out = change(&mut self.sync);
        self.pump(cx);
        out
    }

    /// Batches a view has not taken: nothing to send or to tell.
    pub(crate) fn take_remote(&mut self, view: ViewId) -> Vec<Batch> {
        self.sync.take_remote(view)
    }

    fn pump(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        while let Some((id, command)) = self.sync.poll(now) {
            if !self.sink.send(&format!("{ID_PREFIX}{id}"), &command) {
                self.sync.link_lost();
            }
        }
        self.retry = self.sync.retry_at().map(|at| {
            let wait = cx.background_executor().timer(at.saturating_duration_since(now));
            cx.spawn(async move |this, cx| {
                wait.await;
                let _ = this.update(cx, |this, cx| this.pump(cx));
            })
        });
        for event in self.sync.take_events() {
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
}

impl EventEmitter<StoreEvent> for DocStore {}

impl DocStore {
    /// With no link yet: [`Self::link_up`] when there is one.
    pub fn new(sink: impl DocSink + 'static) -> Self {
        Self { sink: Rc::new(sink), docs: Vec::new(), online: false, unsaved: Vec::new() }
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

    /// The open document of `path`. One whose last tab is closing is not it: that one goes.
    pub fn get(&self, path: &str, cx: &App) -> Option<Entity<Document>> {
        self.docs.iter().find(|d| d.read(cx).sync.path() == path && !d.read(cx).sync.closing()).cloned()
    }

    fn each(&self, cx: &mut Context<Self>, mut change: impl FnMut(&mut DocSync)) {
        for doc in &self.docs {
            doc.update(cx, |d, cx| d.act(cx, &mut change));
        }
    }

    /// The core's `result` message `id`. False: not a document command's.
    pub fn on_result(&mut self, id: &str, result: &CommandResult, cx: &mut Context<Self>) -> bool {
        let Some(id) = id.strip_prefix(ID_PREFIX).and_then(|n| n.parse().ok()) else { return false };
        self.docs.iter().any(|doc| doc.update(cx, |d, cx| d.sync.on_reply(id, Some(result), Instant::now()).then(|| d.pump(cx)).is_some()))
    }

    pub fn on_patch(&mut self, patch: &DocPatch, cx: &mut Context<Self>) {
        for doc in &self.docs {
            if doc.read(cx).sync.doc_id() == patch.doc_id {
                doc.update(cx, |d, cx| d.act(cx, |s| s.on_patch(patch)));
            }
        }
    }

    /// State.docs, when it changed.
    pub fn on_rows(&mut self, rows: &[DocRow], cx: &mut Context<Self>) {
        self.each(cx, |s| {
            if let Some(row) = rows.iter().find(|r| s.is_open() && r.id == s.doc_id()) {
                s.on_row(row);
            }
        });
    }

    pub fn link_lost(&mut self, cx: &mut Context<Self>) {
        self.online = false;
        self.each(cx, DocSync::link_lost);
    }

    /// `same_core`: the core process that ran before the link was lost (hello's core_id).
    pub fn link_up(&mut self, same_core: bool, cx: &mut Context<Self>) {
        self.online = true;
        self.each(cx, |s| s.link_up(same_core));
    }

    /// The files with unsaved changes, for window.facts.
    pub fn unsaved(&self) -> &[String] {
        &self.unsaved
    }

    fn recount(&mut self, cx: &mut Context<Self>) {
        let now: Vec<String> = self.docs.iter().map(|d| &d.read(cx).sync).filter(|s| s.dirty() && !s.discarding()).map(|s| s.path().to_owned()).collect();
        if now != self.unsaved {
            self.unsaved = now.clone();
            cx.emit(StoreEvent::Unsaved(now));
        }
    }
}
