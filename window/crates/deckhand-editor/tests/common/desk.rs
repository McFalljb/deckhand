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
use gpui_kit::prelude::*;
use gpui_kit::{AnyWindowHandle, App, Bounds, Context, Entity, HeadlessAppContext, Window, WindowBounds, WindowOptions, px, size};
use gpui_platform_apple::AppleTextSystem;

use super::Core;

pub struct Desk {
    pub cx: HeadlessAppContext,
    pub core: Core,
    pub sent: Rc<RefCell<VecDeque<(String, DocCommand)>>>,
    pub store: Entity<DocStore>,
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
        let mut cx = HeadlessAppContext::with_platform(Arc::new(AppleTextSystem::new()), Arc::new(gpui_kit::assets::Assets), gpui_kit::platform::current_headless_renderer);
        cx.update(|cx| {
            gpui_kit::init(cx);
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
        Self { cx, core, sent, store }
    }

    pub fn document(&mut self, path: &str, tab: u64) -> Entity<Document> {
        let store = self.store.clone();
        self.cx.update(|cx| store.update(cx, |s, cx| s.open(path, tab, cx)))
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
        self.on(window, |window, cx| editor.update(cx, |e, cx| e.focus(window, cx)));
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

    /// One of the core's answers and what it sends the window with it. False: nothing was asked.
    pub fn core_step(&mut self) -> bool {
        let asked = self.sent.borrow_mut().pop_front();
        let Some((id, command)) = asked else { return false };
        let result = self.core.run(&command);
        self.patches();
        let store = self.store.clone();
        assert!(self.cx.update(|cx| store.update(cx, |s, cx| s.on_result(&id, &result, cx))));
        self.cx.run_until_parked();
        true
    }

    pub fn patches(&mut self) {
        for patch in std::mem::take(&mut self.core.patches) {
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
        let (store, rows) = (self.store.clone(), [self.core.row()]);
        self.cx.update(|cx| store.update(cx, |s, cx| s.on_rows(&rows, cx)));
        self.cx.run_until_parked();
    }

    pub fn unsaved(&mut self) -> Vec<String> {
        let store = self.store.clone();
        self.cx.update(|cx| store.read(cx).unsaved().to_vec())
    }
}
