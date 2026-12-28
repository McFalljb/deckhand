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
    id::{PluginId, ServiceId},
    policy::Reach,
    text::Line,
    view::{NavigationView, SidebarFilter},
};
use serde::{Deserialize, Serialize};

use super::{Sessions, Viewer, membership::not_now, shown, sidebar};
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
    pub(super) expanded: Vec<Place>,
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
    let found = sessions.arranged.get(&viewer).or_else(|| sessions.window_arranged.get(&())).or_else(|| sessions.arranged.get(&Viewer::Window));
    found.map_or_else(|| Cow::Owned(Arranged::default()), Cow::Borrowed)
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
    if now == was {
        return;
    }
    let by_user = cx.caller.is_user();
    let sessions = &mut cx.model[Sessions];
    if viewer == Viewer::Window && shown::may_store(&mut sessions.window_arranged, by_user) {
        sessions.arranged.remove(&viewer);
        sessions.window_arranged.insert((), now);
    } else {
        sessions.arranged.insert(viewer, now);
    }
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
    let window = of(cx.model, Viewer::Window).into_owned();
    cx.model[Sessions].arranged.insert(viewer, window);
}
pub(super) fn left(cx: &mut Cx<'_>, viewer: Viewer) {
    cx.model[Sessions].arranged.remove(&viewer);
    cx.model[Sessions].arranged_now.remove(&viewer);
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
        // (without either there is no detail, and the page is as it is by itself)
        let page = (self.plugin.is_some() || self.service.is_some()).then_some(self.page);
        changes_now(cx, |it| (it.page, it.plugin, it.service) = (page, self.plugin, self.service));
        done()
    }
}

/// The parts that only show something, or take a name for a file. All others take the user's keys, so only their own hand opens them.
const FOR_EVERYBODY: &[&str] = &["", "files", "files_filter", "sidebar_filter", "changes_message", "editor_find", "term_find"];
/// Atlas's own prompt. Whoever has the keyboard there keeps it, as long as they are at Atlas.
const ATLAS_PROMPT: &str = "agent_input";
/// These take the room of all tabs, as some pages of the left column do (`shown::covers_all`), and as the window draws them
/// (`Shell::page_open`). Behind a `:` stands which part of one. All others are a field, or a sheet over what is still there.
fn covers_all(widget: &str) -> bool {
    let page = widget.split(':').next().unwrap_or_default();
    page.starts_with("settings") || ["atlas", "fleet", "jobs", "services", "usage"].contains(&page) && widget != "atlas:chat"
}
fn focus(model: &Model, viewer: Viewer) -> &str {
    model[Sessions].arranged_now.get(&viewer).and_then(|now| now.focus.as_ref()).map_or("", Line::as_str)
}
/// Somebody sees none of their tabs, since such a part is over them.
pub(super) fn is_covered(model: &Model, viewer: Viewer) -> bool {
    covers_all(focus(model, viewer))
}
pub(super) fn is_at_the_prompt(model: &Model, viewer: Viewer) -> bool {
    focus(model, viewer) == ATLAS_PROMPT
}
fn is_of_atlas(widget: &str) -> bool {
    widget == ATLAS_PROMPT || widget == "atlas" || widget.starts_with("atlas:") || widget.starts_with("atlas_")
}
/// They are at Atlas no more.
pub(super) fn leaves_atlas(cx: &mut Cx<'_>, viewer: Viewer) -> bool {
    if is_of_atlas(focus(cx.model, viewer)) {
        cx.model[Sessions].arranged_now.change(&viewer).expect("its focus is there").focus = None;
        true
    } else {
        false
    }
}
/// The page on which this part is, if that has to show for it.
fn page_of(cx: &Cx<'_>, widget: &str) -> Option<LeftTab> {
    match widget {
        // (the project's settings have a tree, too)
        _ if widget.starts_with("files") && shown::page(cx) != LeftTab::Sessions => Some(shown::page(cx)),
        _ if widget.starts_with("files") => Some(LeftTab::Files),
        "sidebar_filter" | "rename_project" | "rename_session" => Some(LeftTab::Sessions),
        _ => None,
    }
}
impl Handle<Sessions> for ViewFocus {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let (viewer, widget) = (Viewer::of(&cx.see()), self.widget.as_str());
        let takes_away = is_at_the_prompt(cx.model, viewer) || is_covered(cx.model, viewer) || page_of(cx, widget).is_some_and(|page| shown::takes_away(cx, page));
        Ok(Target::new(Reach::AllLocal, Is::Setting { guarded: takes_away || !FOR_EVERYBODY.contains(&widget), window: false }))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        if self.widget.as_str() == ATLAS_PROMPT && !shown::is_at_atlas(cx) {
            return Err(not_now("Atlas isn't open."));
        }
        let (viewer, page) = (Viewer::of(&cx.see()), page_of(cx, self.widget.as_str()));
        let was_covered = is_covered(cx.model, viewer);
        changes_now(cx, |it| it.focus = Some(self.widget).filter(|widget| !widget.as_str().is_empty()));
        if let Some(page) = page {
            // (its field must show)
            changes(cx, |it| it.left_open = true);
            shown::turns_to(cx, page);
        } else if was_covered != is_covered(cx.model, viewer) {
            shown::looks(cx, viewer);
        }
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
