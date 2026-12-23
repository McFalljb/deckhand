//! A window without a screen (real text shaping, real Metal frames) over a reference core.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use deckhand_editor::code_editor::CodeEditorView;
use deckhand_editor::doc_store::{DocStore, Document};
use deckhand_editor::doc_sync::DocCommand;
use deckhand_editor::ops::Op;
use deckhand_editor::settings::FileRules;
use gpui_kit::prelude::*;
use gpui_kit::{AnyWindowHandle, App, Bounds, Context, Entity, HeadlessAppContext, Window, WindowBounds, WindowOptions, px, size};
use gpui_platform_apple::AppleTextSystem;

use super::{Core, doc_id};

pub struct Desk {
    pub cx: HeadlessAppContext,
    pub core: Core,
    /// Hard links of the core's file. A save makes the file anew under its own name (atomic rename),
    /// so from then on each of these is a file, and a document, of its own: in `apart`.
    pub links: Vec<&'static str>,
    pub apart: Vec<(&'static str, Core)>,
    pub sent: Rc<RefCell<VecDeque<(String, DocCommand)>>>,
    pub store: Entity<DocStore>,
    /// What every file's rules are; None: they are not known, which a save waits for.
    pub rules: Option<FileRules>,
}

fn ready<T: 'static>(task: gpui_kit::Task<T>) -> T {
    let mut task = std::pin::pin!(task);
    match std::future::Future::poll(task.as_mut(), &mut std::task::Context::from_waker(std::task::Waker::noop())) {
        std::task::Poll::Ready(v) => v,
        std::task::Poll::Pending => panic!("the window did not open"),
    }
}

impl Desk {
    pub fn new(core: Core) -> Self {
        let mut cx = HeadlessAppContext::with_platform(Arc::new(AppleTextSystem::new()), Arc::new(gpui_kit::assets::AllAssets), gpui_kit::platform::current_headless_renderer);
        cx.update(|cx| {
            gpui_kit::init(cx);
            deckhand_kit::init(cx);
            deckhand_editor::init(cx);
        });
        let sent = Rc::new(RefCell::new(VecDeque::new()));
        let out = sent.clone();
        let store = cx.update(|cx| {
            cx.new(|_| {
                DocStore::new(move |id: &str, command: &DocCommand| {
                    out.borrow_mut().push_back((id.to_owned(), command.clone()));
                    true
                })
            })
        });
        cx.update(|cx| store.update(cx, |s, cx| s.link_up(true, cx)));
        Self { cx, core, links: Vec::new(), apart: Vec::new(), sent, store, rules: Some(FileRules::default()) }
    }

    pub fn document(&mut self, path: &str, tab: u64) -> Entity<Document> {
        let (store, rules) = (self.store.clone(), self.rules);
        self.cx.update(|cx| {
            let doc = store.update(cx, |s, cx| s.open(path, tab, cx));
            doc.update(cx, |d, cx| {
                if let Some(rules) = rules.filter(|_| d.rules().is_none()) {
                    let asked = d.ask_rules();
                    d.set_rules(asked, rules, cx);
                }
            });
            doc
        })
    }

    pub fn window<V: Render + 'static>(&mut self, build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static) -> (AnyWindowHandle, Entity<V>) {
        let bounds = Bounds { origin: Default::default(), size: size(px(800.), px(600.)) };
        let opening = self.cx.update(|cx| {
            gpui_kit::open_window(WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), focus: true, show: false, ..Default::default() }, cx, |window, cx| {
                cx.new(|cx| build(window, cx))
            })
        });
        self.cx.run_until_parked();
        let (handle, view) = ready(opening).expect("open_window");
        (handle, view)
    }

    /// An editor of the core's document in a window, with the keyboard.
    pub fn editor(&mut self, path: &str) -> (AnyWindowHandle, Entity<CodeEditorView>) {
        let doc = self.document(path, 1);
        let (window, view) = self.window(move |window, cx| CodeEditorView::new(doc, window, cx));
        self.settle();
        let editor = self.cx.update(|cx| view.read(cx).editor().clone());
        self.on(window, |window, cx| {
            window.activate_window();
            editor.update(cx, |e, cx| e.focus(window, cx));
        });
        (window, view)
    }

    /// Does something in the window between two frames.
    pub fn on<R>(&mut self, window: AnyWindowHandle, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        use gpui_kit::test::TestWindowExt as _;
        let out = self
            .cx
            .update_window(window, |_, window, cx| {
                window.render_frame(cx);
                let out = act(window, cx);
                window.render_frame(cx);
                out
            })
            .expect("the window is open");
        self.cx.run_until_parked();
        out
    }

    /// Has the window take keys: `press` and `input` draw a frame before and after themselves.
    pub fn keys<R>(&mut self, window: AnyWindowHandle, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        let out = self.cx.update_window(window, |_, window, cx| act(window, cx)).expect("the window is open");
        self.cx.run_until_parked();
        out
    }

    /// One of the core's answers and what it sends the window with it. False: nothing was asked.
    pub fn core_step(&mut self) -> bool {
        let asked = self.sent.borrow_mut().pop_front();
        let Some((id, command)) = asked else { return false };
        let on = |core: &Core| doc_id(&command) == Some(core.id);
        let core = match &command {
            DocCommand::DocOpen { path, .. } => self.apart.iter_mut().find(|(link, _)| link == path).map(|(_, core)| core),
            _ => self.apart.iter_mut().map(|(_, core)| core).find(|core| on(core)),
        };
        let was = self.core.disk.clone();
        let result = core.unwrap_or(&mut self.core).run(&command);
        if result.ok && matches!(command, DocCommand::DocSave { .. }) && on(&self.core) {
            for link in std::mem::take(&mut self.links) {
                let id = 100 + self.apart.len() as u64;
                self.apart.push((link, Core { id, ..Core::new(was.as_deref().unwrap_or_default()) }));
            }
        }
        self.patches();
        let store = self.store.clone();
        assert!(self.cx.update(|cx| store.update(cx, |s, cx| s.on_result(&id, &result, cx))));
        self.cx.run_until_parked();
        if matches!(command, DocCommand::DocOpen { .. }) {
            self.rows();
        }
        true
    }

    pub fn patches(&mut self) {
        for patch in std::iter::once(&mut self.core).chain(self.apart.iter_mut().map(|(_, core)| core)).flat_map(|core| std::mem::take(&mut core.patches)).collect::<Vec<_>>() {
            let store = self.store.clone();
            self.cx.update(|cx| store.update(cx, |s, cx| s.on_patch(&patch, cx)));
            self.cx.run_until_parked();
        }
    }

    pub fn agent(&mut self, serial: u64, ops: Vec<Op>) {
        if !ops.is_empty() {
            let rev = self.core.rev;
            let _ = self.core.edit(serial, rev, &ops, 0);
            self.patches();
        }
    }

    pub fn settle(&mut self) {
        self.cx.run_until_parked();
        while self.core_step() {}
    }

    /// The git marks' delay and the like go by.
    pub fn wait(&mut self, time: Duration) {
        self.cx.advance_clock(time);
        self.cx.run_until_parked();
    }

    pub fn shown(&mut self, view: &Entity<CodeEditorView>) -> String {
        self.cx.update(|cx| view.read(cx).editor().read(cx).text().to_string())
    }

    /// State.docs as the core has it now.
    pub fn rows(&mut self) {
        let store = self.store.clone();
        let rows: Vec<_> = std::iter::once(&self.core).chain(self.apart.iter().map(|(_, core)| core)).map(Core::row).collect();
        self.cx.update(|cx| store.update(cx, |s, cx| s.on_rows(&rows, cx)));
        self.cx.run_until_parked();
    }

    pub fn unsaved(&mut self) -> Vec<String> {
        let store = self.store.clone();
        self.cx.update(|cx| store.read(cx).unsaved().to_vec())
    }
}
