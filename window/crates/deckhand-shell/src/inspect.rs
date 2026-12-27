//! What Inspect UI points at: while it is on, every component a script described notes where it was
//! drawn and what it is. While it is off, nothing is wrapped, noted or kept.
//!
//! A frame's notes are whole because nothing of it is drawn again from the last one: the window keeps
//! no views ([`Window::set_view_retention`]) and [`crate::Shell`] caches no panel meanwhile.
//!
//! What a field or a surface (a terminal, a page, a file) holds is never noted, only which one it is.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use deckhand_protocol::{
    id::{SessionId, TabId},
    view::{TabShows, Views},
};
use gpui_kit::{
    AnyElement, App, Bounds, Element, ElementId, Entity, EntityId, Global, GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, IntoElement, LayoutId, Pixels, Point, Refineable as _,
    SharedString, Style, StyleRefinement, Styled as _, Window, canvas,
};
use gpui_shell::MaterializeRequest;
use serde_json::Value;

use crate::{
    components::{Layer, Said},
    surface::SurfaceKind,
    telemetry::TimedPanel,
    trust::Origin,
};

/// The script a panel or a mod's pane is drawn by.
#[derive(Clone, PartialEq, Debug)]
pub struct PanelMeta {
    /// `deckhand.<panel>` or `mod.<id>`.
    pub component: SharedString,
    /// `bundled:deckhand`, `user:<panel>` or `mod:<id>`.
    pub provider: SharedString,
    /// Its entry, from the folder of whoever provides it.
    pub file: SharedString,
}

impl PanelMeta {
    /// `name`: the panel's; of a mod's pane, its entry in the mod.
    pub(crate) fn new(origin: &Origin, name: &str) -> Self {
        let (component, provider, file) = match origin {
            Origin::Bundled => (format!("deckhand.{name}"), "bundled:deckhand".into(), format!("panels/{name}/main.js")),
            Origin::UserOverride => (format!("deckhand.{name}"), format!("user:{name}"), format!("panels/{name}/main.js")),
            Origin::Mod(id) => (format!("mod.{id}"), format!("mod:{id}"), format!("mods/{id}/{name}")),
        };
        Self { component: component.into(), provider: provider.into(), file: file.into() }
    }

    /// The window's own ground, which no panel draws.
    fn root() -> Self {
        Self { component: "deckhand.root".into(), provider: "bundled:deckhand".into(), file: "layouts/main.json".into() }
    }
}

/// One component as it was drawn last.
#[derive(Clone, PartialEq, Debug)]
pub struct InspectedNode {
    /// What of it is on screen.
    pub bounds: Bounds<Pixels>,
    pub component: SharedString,
    pub provider: SharedString,
    pub file: SharedString,
    /// The ids of what it is in and its own, from the panel's root: `page/list/new-job`.
    pub path: String,
    pub role: SharedString,
    pub label: SharedString,
    /// The words it shows. Empty for a field and a surface.
    pub visible: SharedString,
    pub props: String,
    /// It only holds others.
    pub is_container: bool,
}

struct Entry {
    node: InspectedNode,
    /// What it is in, of the same layer.
    parent: Option<usize>,
    /// Over all it holds, but under a list that is open.
    hitbox: Option<Hitbox>,
    /// The ground of a layer over the whole window: the root's or a dialog's.
    ground: bool,
    /// Its list is open, over what is around it.
    popup: bool,
}

/// The tabs' names, for the surfaces that show them.
#[derive(Default)]
pub(crate) struct TabNames {
    active: Option<TabId>,
    titles: HashMap<TabId, SharedString>,
    /// The browser tabs' titles. The page says them, and without one they are its
    /// address: they are never noted on that tab's own controls ([`Self::less_page`]).
    pages: HashMap<TabId, SharedString>,
    /// The tab on screen of each session.
    of_session: HashMap<SessionId, TabId>,
}

impl TabNames {
    pub fn of(views: &Views) -> Self {
        let mut names = Self { active: views.desk.as_ref().and_then(|desk| desk.tab), ..Self::default() };
        for (tab, row) in views.tabs.iter().flat_map(|tabs| &tabs.0) {
            let title = || SharedString::from(row.title.to_string());
            if !matches!(row.shows, TabShows::Browser(_)) {
                names.titles.insert(*tab, title());
            } else if !["", "New tab", "Browser"].contains(&row.title.as_str()) {
                names.pages.insert(*tab, title()); // (those are the core's own words)
            }
        }
        names.of_session = views.sessions.iter().flat_map(|sessions| &sessions.0).filter_map(|(session, row)| Some((*session, row.active?))).collect();
        names
    }

    /// Which browser tab a control belongs to, from its own key or an enclosing tab's in `path`.
    fn page_of(&self, path: &[String]) -> Option<(TabId, &str)> {
        path.iter().rev().find_map(|key| {
            let id = ["tab-", "strip-tab-", "tab-tip-", "close-"].into_iter().find_map(|prefix| key.strip_prefix(prefix))?.parse::<TabId>().ok()?;
            self.pages.get(&id).map(|title| (id, title.as_ref()))
        })
    }

    /// `text` on a browser tab's own control, with that tab's id for its title.
    fn less_page(&self, path: &[String], text: SharedString) -> SharedString {
        match self.page_of(path) {
            Some((id, title)) if text.contains(title) => text.replace(title, &id.to_string()).into(),
            _ => text,
        }
    }
}

/// See the module's documentation. Drawing writes through a shared reference: a changed global would
/// have the window drawn again, and that again.
#[derive(Default)]
pub struct InspectRecorder {
    active: bool,
    entries: RefCell<Vec<Entry>>,
    /// The entries that are being drawn, innermost last.
    open: RefCell<Vec<usize>>,
    panels: RefCell<HashMap<EntityId, PanelMeta>>,
    path_stack: RefCell<Vec<String>>,
    /// Whose what is being laid out is, innermost last: a view a panel made is the panel's.
    owners: RefCell<Vec<PanelMeta>>,
    tabs: RefCell<TabNames>,
}

impl Global for InspectRecorder {}

impl InspectRecorder {
    pub fn is_active(cx: &App) -> bool {
        cx.try_global::<Self>().is_some_and(|recorder| recorder.active)
    }

    pub fn set_active(active: bool, window: &mut Window, cx: &mut App) {
        if Self::is_active(cx) == active {
            return;
        }
        let recorder = cx.default_global::<Self>();
        recorder.active = active;
        recorder.clear();
        recorder.panels.take();
        recorder.tabs.take();
        window.set_view_retention(!active);
        window.refresh();
    }

    fn clear(&self) {
        self.entries.borrow_mut().clear();
        self.open.borrow_mut().clear();
        self.path_stack.borrow_mut().clear();
        self.owners.borrow_mut().clear();
    }

    /// Who draws each view, and the tabs there are.
    pub(crate) fn note(&self, panels: impl Iterator<Item = (EntityId, PanelMeta)>, tabs: TabNames) {
        *self.panels.borrow_mut() = panels.collect();
        *self.tabs.borrow_mut() = tabs;
    }

    /// Everything on screen, in the order it was painted.
    pub fn nodes(&self) -> Vec<InspectedNode> {
        self.entries.borrow().iter().map(|entry| entry.node.clone()).collect()
    }

    /// What was painted last at `at`, by its place alone.
    pub fn hit(&self, at: Point<Pixels>) -> Option<InspectedNode> {
        self.topmost(at, |_| true)
    }

    /// [`Self::hit`] for the pointer: also not what a list, a menu or a toast that no script described
    /// covers. On the list of an open dropdown it is the dropdown.
    pub fn hit_in(&self, at: Point<Pixels>, window: &Window) -> Option<InspectedNode> {
        self.topmost(at, |hitbox| hitbox.is_hovered_at(at, window))
    }

    fn topmost(&self, at: Point<Pixels>, seen: impl Fn(&Hitbox) -> bool) -> Option<InspectedNode> {
        let entries = self.entries.borrow();
        let seen = |entry: &Entry| entry.hitbox.as_ref().is_none_or(&seen);
        let top = entries.iter().rposition(|entry| entry.node.bounds.contains(&at) && (entry.ground || seen(entry)))?;
        if entries[top].ground && !seen(&entries[top]) {
            // something is over all of the layer here: a list that is open in it
            let list = entries[top..].iter().rfind(|entry| entry.popup);
            return Some(list.unwrap_or(&entries[top]).node.clone());
        }
        // one that only holds others, as large as the control it is in, stands for that control
        let whole = |i: &usize| entries[*i].node.bounds == entries[top].node.bounds;
        let mut around = std::iter::successors(Some(top), |i| entries[*i].parent).take_while(whole);
        let best = around.find(|i| !entries[*i].node.is_container).unwrap_or(top);
        Some(entries[best].node.clone())
    }

    /// `None`: nothing of it is on screen.
    fn push(&self, meta: &InspectedMeta, bounds: Bounds<Pixels>, path: &[String], ground: bool, window: &Window) -> Option<usize> {
        let bounds = bounds.intersect(&window.content_mask().bounds);
        if bounds.is_empty() {
            return None;
        }
        let PanelMeta { component, provider, file } = meta.panel.clone().unwrap_or_else(PanelMeta::root);
        let InspectedMeta { role, label, visible, props, is_container, .. } = meta.clone();
        let tabs = self.tabs.borrow();
        let (label, visible) = (tabs.less_page(path, label), tabs.less_page(path, visible));
        let node = InspectedNode { bounds, component, provider, file, path: path.join("/"), role, label, visible, props, is_container };
        let mut entries = self.entries.borrow_mut();
        entries.push(Entry { node, parent: self.open.borrow().last().copied(), hitbox: None, ground, popup: matches!(meta.layer, Some(Layer::Popup)) });
        Some(entries.len() - 1)
    }

    /// Draws what is in the entry, then lays its hitbox over that.
    fn within(at: Option<usize>, window: &mut Window, cx: &mut App, draw: impl FnOnce(&mut Window, &mut App)) {
        let Some(at) = at else { return draw(window, cx) };
        cx.global::<Self>().open.borrow_mut().push(at);
        draw(window, cx);
        cx.global::<Self>().open.borrow_mut().pop();
        cx.global::<Self>().cover(at, window);
    }

    /// Lays the entry's hitbox over all that was drawn until now.
    fn cover(&self, at: usize, window: &mut Window) {
        let mut entries = self.entries.borrow_mut();
        entries[at].hitbox = Some(window.insert_hitbox(entries[at].node.bounds, HitboxBehavior::Normal));
    }
}

/// What a component says it is, before it has a place.
#[derive(Clone)]
pub(crate) struct InspectedMeta {
    /// `None`: the view is none of a panel's own, so it is of whoever's it is drawn in.
    panel: Option<PanelMeta>,
    key: String,
    role: SharedString,
    label: SharedString,
    visible: SharedString,
    props: String,
    is_container: bool,
    layer: Option<Layer>,
}

/// Those that only hold others; a `Row` that can be pressed is a control.
const CONTAINERS: [&str; 16] = [
    "Stack",
    "Row",
    "Card",
    "Section",
    "Panel",
    "ScrollArea",
    "Tooltip",
    "WorkspacePage",
    "ListDetailShell",
    "SettingsGroup",
    "SettingsShell",
    "FormModal",
    "FormSheet",
    "ConfirmModal",
    "CommandPalette",
    "InspectorPanel",
];

/// Their words are the user's own.
const FIELDS: [&str; 6] = ["Input", "SearchInput", "TextArea", "CodeEditor", "InlineEditRow", "Select"];

/// `IconButton` as `icon_button`.
fn role(name: &str) -> SharedString {
    let mut role = String::with_capacity(name.len() + 2);
    for (i, c) in name.char_indices() {
        if i > 0 && c.is_ascii_uppercase() {
            role.push('_');
        }
        role.push(c.to_ascii_lowercase());
    }
    role.into()
}

/// What the component `name` is, whose constructor takes `arguments`. `None` while nobody inspects.
pub(crate) fn capture(name: &'static str, arguments: &[&'static str], request: &mut MaterializeRequest<'_>, said: &Said) -> Option<InspectedMeta> {
    let panel = request.with_window_app(|window, cx| Ok(InspectRecorder::is_active(cx).then(|| cx.global::<InspectRecorder>().panels.borrow().get(&window.current_view()).cloned()))).ok()??;
    let made = |wanted: &str| arguments.iter().position(|own| *own == wanted).map(|i| said.arg_text(i)).filter(|text| !text.is_empty());
    let role = role(name);
    let key = made("id")
        .or_else(|| said.text("id"))
        .map(String::from)
        .or_else(|| if let ElementId::Name(key) = request.element_id() { Some(key.to_string()) } else { None })
        .unwrap_or_else(|| role.to_string());
    let label = ["label", "title", "key", "name"].into_iter().find_map(made).or_else(|| said.text("label")).unwrap_or_default();
    let visible = if FIELDS.contains(&name) {
        SharedString::default()
    } else {
        ["text", "value", "message"].into_iter().find_map(made).or_else(|| (name != "IconButton").then(|| label.clone())).unwrap_or_default()
    };
    let mut props = format!("disabled={} selected={}", request.disabled(), request.selected());
    for name in ["tone", "variant"] {
        if let Some(value) = made(name).or_else(|| said.text(name)) {
            props.push_str(&format!(" {name}={value}"));
        }
    }
    let is_container = CONTAINERS.contains(&name) && request.on_click().is_none();
    let layer = Layer::of(name, request, said);
    Some(InspectedMeta { panel, key, role, label, visible, props, is_container, layer })
}

/// One of the window's own surfaces, by its kind and the tab it shows. `None` while nobody inspects.
pub(crate) fn surface(id: &str, kind: &str, props: &Value, window: &Window, cx: &App) -> Option<InspectedMeta> {
    if !InspectRecorder::is_active(cx) {
        return None;
    }
    let recorder = cx.global::<InspectRecorder>();
    let tabs = recorder.tabs.borrow();
    let session = props["session"].as_str().and_then(|id| id.parse::<SessionId>().ok());
    let tab = props["tab"].as_str().and_then(|id| id.parse::<TabId>().ok()).or_else(|| session.map_or(tabs.active, |session| tabs.of_session.get(&session).copied()));
    let title = |tab: TabId| tabs.titles.get(&tab).filter(|_| SurfaceKind::named(kind) != Some(SurfaceKind::Browser)).cloned().unwrap_or_default();
    let label = tab.map(|tab| format!("{tab} {}", title(tab)).trim_end().to_string());
    Some(InspectedMeta {
        panel: recorder.panels.borrow().get(&window.current_view()).cloned(),
        key: id.into(),
        role: kind.to_string().into(),
        label: label.unwrap_or_default().into(),
        visible: SharedString::default(),
        props: String::new(),
        is_container: false,
        layer: None,
    })
}

/// `element` as it is, or noted as `meta`.
pub(crate) fn noted(meta: Option<InspectedMeta>, element: AnyElement) -> AnyElement {
    match meta {
        Some(meta) => InspectProbe { meta, child: element, path: Vec::new() }.into_any_element(),
        None => element,
    }
}

/// Notes where `child` is drawn. It is laid out as without it.
struct InspectProbe {
    meta: InspectedMeta,
    child: AnyElement,
    /// Known once it is laid out: what is drawn over the window is drawn after what it is in.
    path: Vec<String>,
}

impl InspectProbe {
    /// Runs `draw` as what is in this one.
    fn inside<R>(&mut self, window: &mut Window, cx: &mut App, draw: impl FnOnce(&mut AnyElement, &mut Window, &mut App) -> R) -> R {
        let recorder = cx.global::<InspectRecorder>();
        let around = recorder.path_stack.replace(self.path.clone());
        recorder.owners.borrow_mut().extend(self.meta.panel.clone());
        let out = draw(&mut self.child, window, cx);
        let recorder = cx.global::<InspectRecorder>();
        recorder.path_stack.replace(around);
        if self.meta.panel.is_some() {
            recorder.owners.borrow_mut().pop();
        }
        out
    }
}

impl Element for InspectProbe {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let recorder = cx.global::<InspectRecorder>();
        self.path.clone_from(&recorder.path_stack.borrow());
        self.path.push(self.meta.key.clone());
        if self.meta.panel.is_none() {
            self.meta.panel = recorder.owners.borrow().last().cloned();
        }
        (self.inside(window, cx, |child, window, cx| child.request_layout(window, cx)), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        // a dialog is over the whole window, wherever it is described: its ground is noted right before it
        // is drawn, and covers it right after, before the lists that are open in it
        let over = if let Some(Layer::Over(priority)) = self.meta.layer { Some((priority, Rc::new(Cell::new(None)))) } else { None };
        if let Some((priority, ground)) = &over {
            let (meta, path, ground) = (self.meta.clone(), self.path.clone(), ground.clone());
            defer(*priority, window, cx, move |window, cx| {
                let whole = Bounds { origin: Point::default(), size: window.viewport_size() };
                ground.set(cx.global::<InspectRecorder>().push(&meta, whole, &path, true, window));
            });
        }
        let at = cx.global::<InspectRecorder>().push(&self.meta, bounds, &self.path, false, window);
        self.inside(window, cx, |child, window, cx| InspectRecorder::within(at, window, cx, |window, cx| drop(child.prepaint(window, cx))));
        if let Some((priority, ground)) = over {
            defer(priority, window, cx, move |window, cx| {
                if let Some(ground) = ground.get() {
                    cx.global::<InspectRecorder>().cover(ground, window);
                }
            });
        }
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        self.child.paint(window, cx);
    }
}

/// Runs `note` as what is deferred with `priority` is drawn, in the order it was deferred in.
fn defer(priority: usize, window: &mut Window, cx: &mut App, note: impl FnOnce(&mut Window, &mut App) + 'static) {
    let mut note = canvas(move |_, window, cx| note(window, cx), |_, _, _, _| {}).into_any_element();
    note.layout_as_root(window.viewport_size().into(), window, cx);
    window.defer_draw(note, Point::default(), priority, None);
}

/// The shell's root: what the last frame noted goes before this one is noted.
pub(crate) struct InspectFrameReset(pub AnyElement);

impl Element for InspectFrameReset {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.0.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        let meta = InspectedMeta {
            panel: None,
            key: String::new(),
            role: "window".into(),
            label: SharedString::default(),
            visible: SharedString::default(),
            props: String::new(),
            is_container: true,
            layer: None,
        };
        let recorder = cx.global::<InspectRecorder>();
        recorder.clear();
        let at = recorder.push(&meta, bounds, &["root".into()], true, window);
        InspectRecorder::within(at, window, cx, |window, cx| drop(self.0.prepaint(window, cx)));
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        self.0.paint(window, cx);
    }
}

/// A panel as `cached` draws it, in all the place it is given, but anew each frame.
pub(crate) struct Fresh(AnyElement);

impl Fresh {
    pub fn new(panel: Entity<TimedPanel>) -> Self {
        Self(panel.into_any_element())
    }
}

impl Element for Fresh {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.refine(&StyleRefinement::default().size_full());
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        self.0.layout_as_root(bounds.size.into(), window, cx);
        self.0.prepaint_at(bounds.origin, window, cx);
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        self.0.paint(window, cx);
    }
}
