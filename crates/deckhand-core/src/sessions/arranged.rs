//! How each client has arranged its window: the columns, the panels, and how its left column is sorted and filtered. **Each has its own,** as
//! it has its own place (`shown`): the window's is stored, but for its filter, and another client's begins as the window's is.
//!
//! What stands in the left column by that, and in which order, `sidebar` says.

use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};

use deckhand_protocol::{
    authority::{Is, Target},
    command::desk::{
        DetailPage, Done, LeftTab, SidebarSection, SidebarView, SortBy, ViewExpandRow, ViewFilter, ViewFocus, ViewFold, ViewLayout, ViewPageDetail, ViewPanel, ViewPanelCollapse, ViewSidebar, ViewSort,
    },
    error::{ErrorCode, Refusal},
    id::{ClientId, PluginId, ServiceId},
    policy::Reach,
    text::Line,
    view::{NavigationView, SidebarFilter},
};
use serde::{Deserialize, Serialize};

use super::{Sessions, Viewer, shown, sidebar};
use crate::{
    engine::{Cx, Handle, Outcome},
    model::{Model, place::Place},
    views::See,
};

const LEFT: (u32, u32) = (200, 480);
const RIGHT: (u32, u32) = (240, 560);
const DRAWER: (u32, u32) = (320, 1600);
/// Of the filter's text, in bytes.
const FILTER_MAX: usize = 200;
/// Of each list here. One more takes the place of the oldest.
const LISTED_MAX: usize = 500;
const PANELS_MAX: usize = 64;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Arranged {
    pub(super) left_open: bool,
    right_open: bool,
    left_width: u32,
    right_width: u32,
    drawer_width: u32,
    drawer_pinned: bool,
    sidebar: SidebarView,
    folded: BTreeSet<SidebarSection>,
    sort: BTreeMap<SidebarSection, SortBy>,
    panels: Vec<Line>,
    collapsed: Vec<Line>,
    expanded: Vec<Place>,
}
impl Default for Arranged {
    fn default() -> Self {
        let (folded, sort, panels, collapsed, expanded) = Default::default();
        let (left_width, right_width, drawer_width) = (300, 320, 420);
        Self { left_open: true, right_open: true, left_width, right_width, drawer_width, drawer_pinned: false, sidebar: SidebarView::Projects, folded, sort, panels, collapsed, expanded }
    }
}
/// What isn't stored of any, the window's neither.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Now {
    filter: Option<SidebarFilter>,
    /// The part of the window that has the keyboard, if none of the panes has it.
    focus: Option<Line>,
    page: Option<DetailPage>,
    plugin: Option<PluginId>,
    service: Option<ServiceId>,
}
fn no_filter() -> SidebarFilter {
    SidebarFilter { text: Line::cleaned(""), running: false, waiting: false, pinned: false, show_hidden: false }
}

fn of(model: &Model, viewer: Viewer) -> Cow<'_, Arranged> {
    let sessions = &model[Sessions];
    let own = if let Viewer::Client(client) = viewer { sessions.arranged.get(&client) } else { None };
    own.or_else(|| sessions.window_arranged.get(&())).map_or_else(|| Cow::Owned(Arranged::default()), Cow::Borrowed)
}
pub(super) fn filter(model: &Model, viewer: Viewer) -> SidebarFilter {
    model[Sessions].arranged_now.get(&viewer).and_then(|now| now.filter.clone()).unwrap_or_else(no_filter)
}
pub(super) fn sort(model: &Model, viewer: Viewer, section: SidebarSection) -> SortBy {
    of(model, viewer).sort.get(&section).copied().unwrap_or(SortBy::Recent)
}
/// Whoever does this has it so from now on, and nobody else.
pub(super) fn changes(cx: &mut Cx<'_>, change: impl FnOnce(&mut Arranged)) {
    let viewer = Viewer::of(&cx.see());
    let was = of(cx.model, viewer).into_owned();
    let mut now = was.clone();
    change(&mut now);
    let sessions = &mut cx.model[Sessions];
    match viewer {
        _ if now == was => {}
        Viewer::Client(client) => _ = sessions.arranged.insert(client, now),
        Viewer::Window => _ = sessions.window_arranged.insert((), now),
    }
}
pub(super) fn keeps_for(sessions: &Sessions, client: ClientId) -> bool {
    let has_own = |own: &Arranged| *own != sessions.window_arranged.get(&()).cloned().unwrap_or_default();
    sessions.arranged.get(&client).is_some_and(has_own) || sessions.arranged_now.get(&Viewer::Client(client)).is_some()
}
fn changes_now(cx: &mut Cx<'_>, change: impl FnOnce(&mut Now)) {
    let viewer = Viewer::of(&cx.see());
    let was = cx.model[Sessions].arranged_now.get(&viewer).cloned().unwrap_or_default();
    let mut now = was.clone();
    change(&mut now);
    if now != was {
        cx.model[Sessions].arranged_now.insert(viewer, now);
    }
}
/// Another client comes for the first time.
pub(super) fn comes(cx: &mut Cx<'_>, viewer: Viewer) {
    if let Viewer::Client(client) = viewer {
        let window = of(cx.model, Viewer::Window).into_owned();
        cx.model[Sessions].arranged.insert(client, window);
    }
}
pub(super) fn left(cx: &mut Cx<'_>, viewer: Viewer) {
    if let Viewer::Client(client) = viewer {
        cx.model[Sessions].arranged.remove(&client);
    }
    cx.model[Sessions].arranged_now.remove(&viewer);
}
pub(super) fn begins(cx: &mut Cx<'_>) {
    // (one that a newer core wrote: the window looks as at first)
    if cx.model[Sessions].window_arranged.has_unread() {
        cx.model[Sessions].window_arranged.let_go_of(|_| true);
    }
}

/// Puts it into a list, or takes it out.
fn put<T: PartialEq>(all: &mut Vec<T>, it: T, is_in: bool, most: usize) {
    let is_there = all.contains(&it);
    if is_in && !is_there {
        if all.len() >= most {
            all.remove(0);
        }
        all.push(it);
    } else if !is_in {
        all.retain(|other| *other != it);
    }
}
fn done() -> Outcome<Done> {
    Ok(Done {}.into())
}
fn named(panel: Line) -> Result<Line, Refusal> {
    if panel.as_str().is_empty() { Err(Refusal::new(ErrorCode::BadArguments, "Say which panel.")) } else { Ok(panel) }
}
impl Handle<Sessions> for ViewLayout {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let within = |width: Option<u32>, (least, most)| width.map(|width| width.clamp(least, most));
        changes(cx, |it| {
            it.left_width = within(self.left_width, LEFT).unwrap_or(it.left_width);
            it.right_width = within(self.right_width, RIGHT).unwrap_or(it.right_width);
            it.drawer_width = within(self.drawer_width, DRAWER).unwrap_or(it.drawer_width);
            it.left_open = self.left_open.unwrap_or(it.left_open);
            it.right_open = self.right_open.unwrap_or(it.right_open);
            it.drawer_pinned = self.drawer_pinned.unwrap_or(it.drawer_pinned);
        });
        done()
    }
}
impl Handle<Sessions> for ViewPanel {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let panel = named(self.panel)?;
        changes(cx, |it| {
            put(&mut it.panels, panel, self.open, PANELS_MAX);
            it.right_open |= self.open;
        });
        done()
    }
}
impl Handle<Sessions> for ViewPanelCollapse {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let panel = named(self.panel)?;
        changes(cx, |it| put(&mut it.collapsed, panel, self.collapsed, PANELS_MAX));
        done()
    }
}
impl Handle<Sessions> for ViewSidebar {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        changes(cx, |it| it.sidebar = self.view);
        done()
    }
}
impl Handle<Sessions> for ViewFold {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        changes(cx, |it| _ = if self.folded { it.folded.insert(self.section) } else { it.folded.remove(&self.section) });
        done()
    }
}
impl Handle<Sessions> for ViewSort {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        changes(cx, |it| _ = it.sort.insert(self.section, self.by));
        done()
    }
}
impl Handle<Sessions> for ViewExpandRow {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::AllLocal, Is::Thing { started: false, taken_over: false }))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let place = cx.place(&self.path, None)?;
        changes(cx, |it| put(&mut it.expanded, place, self.expanded, LISTED_MAX));
        done()
    }
}
impl Handle<Sessions> for ViewFilter {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        changes_now(cx, |it| {
            let was = it.filter.take().unwrap_or_else(no_filter);
            let now = SidebarFilter {
                text: self.text.map_or(was.text, |text| text.cut(FILTER_MAX)),
                running: self.running.unwrap_or(was.running),
                waiting: self.waiting.unwrap_or(was.waiting),
                pinned: self.pinned.unwrap_or(was.pinned),
                show_hidden: self.show_hidden.unwrap_or(was.show_hidden),
            };
            it.filter = Some(now).filter(|now| *now != no_filter());
        });
        done()
    }
}
impl Handle<Sessions> for ViewPageDetail {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        changes_now(cx, |it| (it.page, it.plugin, it.service) = (Some(self.page), self.plugin, self.service));
        done()
    }
}

/// The parts that only show something, or take a name for a file. All others take the user's keys, so only their own hand opens them.
const FOR_EVERYBODY: &[&str] = &["", "files", "files_filter", "sidebar_filter", "changes_message", "editor_find", "term_find"];
/// Atlas's own prompt. Whoever has the keyboard there keeps it.
const ATLAS_PROMPT: &str = "agent_input";
impl Handle<Sessions> for ViewFocus {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let now = cx.model[Sessions].arranged_now.get(&Viewer::of(&cx.see()));
        let is_typing = now.and_then(|now| now.focus.as_ref()).is_some_and(|focus| focus.as_str() == ATLAS_PROMPT);
        Ok(Target::new(Reach::AllLocal, Is::Setting { guarded: is_typing || !FOR_EVERYBODY.contains(&self.widget.as_str()), window: false }))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let widget = self.widget.as_str();
        let page = match widget {
            // (the project's settings have a tree, too)
            _ if widget.starts_with("files") && shown::page(cx) != LeftTab::Sessions => Some(shown::page(cx)),
            _ if widget.starts_with("files") => Some(LeftTab::Files),
            "sidebar_filter" | "rename_project" | "rename_session" => Some(LeftTab::Sessions),
            _ => None,
        };
        // (its field must show)
        if let Some(page) = page {
            changes(cx, |it| it.left_open = true);
            shown::turns_to(cx, page);
        }
        changes_now(cx, |it| it.focus = Some(self.widget).filter(|widget| !widget.as_str().is_empty()));
        done()
    }
}

pub fn navigation(see: &See<'_>) -> Option<NavigationView> {
    let viewer = Viewer::of(see);
    let it = of(see.model, viewer);
    let now = see.model[Sessions].arranged_now.get(&viewer).cloned().unwrap_or_default();
    let (open, attention) = sidebar::sessions(see);
    Some(NavigationView {
        left_open: it.left_open,
        right_open: it.right_open,
        left_width: it.left_width,
        right_width: it.right_width,
        drawer_width: it.drawer_width,
        drawer_pinned: it.drawer_pinned,
        sidebar: it.sidebar,
        folded: it.folded.iter().copied().collect(),
        sort: it.sort.clone(),
        focus: now.focus,
        filter: now.filter,
        panels: Some(it.panels.clone()),
        collapsed_panels: Some(it.collapsed.clone()),
        expanded: Some(it.expanded.iter().filter_map(|place| see.file_of(place)).collect()),
        page: now.page,
        plugin: now.plugin,
        service: now.service,
        open: Some(open),
        projects: Some(sidebar::projects(see)),
        attention: Some(attention),
        waiting_filtered: Some(sidebar::waiting_filtered(see)).filter(|many| *many > 0),
    })
}
