//! Remote rows are a projection for one viewer, never members of a local workspace or session table.
use super::{Machines, views_of};
use crate::{
    engine::Cx,
    sessions::Viewer,
    views::{See, may_look},
};
use deckhand_protocol::{
    caller::Caller,
    command::desk::LeftTab,
    error::{ErrorCode, Refusal},
    id::{ConversationId, MachineId, ProjectId, SessionId},
    policy::Reach,
    view::{DeskView, PluginView, SessionRow, TabShows, ViewName, Views},
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Selection {
    Project(ProjectId),
    Session(SessionId),
}
impl Selection {
    fn machine(self) -> MachineId {
        match self {
            Self::Project(id) => id.machine,
            Self::Session(id) => id.machine,
        }
        .expect("a mirrored selection")
    }
}

// A files-only session has no main tab. The pinned Atlas session is private to its machine.
fn visible(v: &Views, row: &SessionRow) -> bool {
    row.main.is_some() && !row.tabs.iter().any(|id| v.tabs.as_ref().and_then(|tabs| tabs.0.get(id)).is_some_and(|tab| matches!(tab.shows, TabShows::Atlas(_)) || tab.pinned))
}
fn session(v: &Views, id: SessionId) -> Option<&SessionRow> {
    v.sessions.as_ref()?.0.get(&id).filter(|row| row.session == id && visible(v, row))
}

pub(super) fn clear(cx: &mut Cx<'_>, viewer: Viewer) {
    cx.model[Machines].selected.remove(&viewer);
    if viewer == Viewer::Window {
        cx.model[Machines].restore.remove(&());
    }
}
pub(super) fn remove(cx: &mut Cx<'_>, machine: MachineId) {
    cx.model[Machines].selected.remove_each(|_, selected| selected.machine() == machine);
    cx.model[Machines].restore.remove_each(|_, conversation| conversation.machine == Some(machine));
}

pub(super) fn choose(cx: &mut Cx<'_>, viewer: Viewer, what: Selection) -> Result<(), Refusal> {
    let missing = || Refusal::new(ErrorCode::NotFound, "That item is no longer on this machine.");
    let views = views_of(cx.model, what.machine()).ok_or_else(missing)?;
    let conversation = match what {
        Selection::Project(id) => {
            views.projects.as_ref().and_then(|rows| rows.0.get(&id)).filter(|row| row.project == id).ok_or_else(missing)?;
            None
        }
        Selection::Session(id) => session(views, id).ok_or_else(missing)?.conversation.clone(),
    };
    clear(cx, viewer);
    cx.model[Machines].selected.insert(viewer, what);
    if viewer == Viewer::Window
        && let Some(id) = conversation
    {
        cx.model[Machines].restore.insert((), id);
    }
    Ok(())
}

pub(super) fn refreshed(cx: &mut Cx<'_>, machine: MachineId) {
    let state = &cx.model[Machines];
    let Some(v) = views_of(cx.model, machine) else { return };
    let gone: Vec<_> = state
        .selected
        .iter()
        .filter_map(|(viewer, choice)| {
            if choice.machine() != machine {
                return None;
            }
            let exists = match choice {
                Selection::Session(id) => session(v, *id).is_some_and(|row| *viewer != Viewer::Window || state.restore.get(&()).is_none_or(|c| row.conversation.as_ref() == Some(c))),
                Selection::Project(id) => v.projects.as_ref().is_some_and(|t| t.0.contains_key(id)),
            };
            (!exists).then_some(*viewer)
        })
        .collect();
    let restore = state
        .restore
        .get(&())
        .filter(|id| id.machine == Some(machine))
        .and_then(|id: &ConversationId| v.sessions.as_ref()?.0.values().find(|row| row.conversation.as_ref() == Some(id) && visible(v, row)).map(|row| row.session));
    for viewer in gone {
        cx.model[Machines].selected.remove(&viewer);
    }
    if let Some(id) = restore {
        cx.model[Machines].selected.insert(Viewer::Window, Selection::Session(id));
    }
}

fn show_selection(see: &See<'_>, desk: &mut DeskView) {
    let Some(choice) = see.model[Machines].selected.get(&Viewer::of(see)) else { return };
    let Some(v) = views_of(see.model, choice.machine()) else { return };
    match *choice {
        Selection::Project(id) => desk.project = Some(id),
        Selection::Session(id) => {
            if let Some(row) = session(v, id) {
                desk.session = Some(id);
                desk.tab = row.active.or(row.main);
                desk.project = row.project;
                desk.left_tab = LeftTab::Sessions;
                desk.atlas_open = false;
            }
        }
    }
}

/// Add only the fields of this view. A hub never sees another hub through us.
pub fn fill(view: ViewName, see: &See<'_>, into: &mut Views) {
    if view == ViewName::Tabs
        && let Some(tabs) = into.tabs.as_mut()
    {
        // Forwarded addresses are ephemeral: never persist one in browser history, or project
        // its path or port to another client. The window was given it once, by BrowserOpen.
        for (tab, _) in see.model[Machines].page_tabs.iter() {
            if let Some(row) = tabs.0.get_mut(tab) {
                row.shows = TabShows::Browser(deckhand_protocol::view::BrowserTab {
                    url: String::new(),
                    loading: false,
                    page: deckhand_protocol::command::pages::PageState::Open,
                    private_page: true,
                    per_cent_zoom: 100,
                    error: None,
                    can_go_back: None,
                    can_go_forward: None,
                    downloads: None,
                    agent: None,
                    doing: None,
                    taken_over: None,
                    asks: None,
                    popup: None,
                    popups_blocked: None,
                    find: None,
                    devtools: None,
                    recording: None,
                });
            }
        }
    }
    if view != ViewName::Desk && !deckhand_protocol::view::MIRROR.contains(&view) {
        return;
    }
    if matches!(see.who, Caller::UserElsewhere { .. }) {
        // A peer gets answers to its own commands, never a feed of our questions.
        if view == ViewName::Confirmations {
            into.confirmations = None;
        }
        return;
    }
    if matches!(see.who, Caller::Plugin { .. }) || !see.model[Machines].is_enabled() || !may_look(see, Reach::PairedMachines) {
        return;
    }
    if view == ViewName::Desk {
        if let Some(desk) = &mut into.desk {
            show_selection(see, desk);
        }
        return;
    }
    for (_, link) in see.model[Machines].links.iter() {
        let Some(v) = link.views() else { continue };
        macro_rules! rows {
            ($field:ident, $allow:expr) => {
                if let Some(table) = &v.$field {
                    let target = into.$field.get_or_insert_with(Default::default);
                    target.0.extend(table.0.iter().filter($allow).map(|(id, row)| (id.clone(), row.clone())));
                }
            };
        }
        match view {
            ViewName::Projects => rows!(projects, |(id, row)| **id == row.project),
            ViewName::Sessions => rows!(sessions, |(id, row)| **id == row.session && visible(v, row)),
            ViewName::Panes => rows!(panes, |(id, _)| session(v, **id).is_some()),
            ViewName::Tabs => rows!(tabs, |(id, row)| **id == row.tab && !row.pinned && !matches!(row.shows, TabShows::Atlas(_)) && session(v, row.session).is_some_and(|s| s.tabs.contains(id))),
            ViewName::Agents => rows!(agents, |(id, row)| **id == row.agent && row.session.is_some_and(|s| session(v, s).is_some())),
            ViewName::History => rows!(history, |(id, row)| **id == row.conversation),
            ViewName::Plugins if see.who.is_user() => {
                if let Some(table) = &v.plugins {
                    let target = into.plugins.get_or_insert_with(Default::default);
                    for (id, row) in table.0.iter().filter(|(id, row)| **id == row.about.plugin) {
                        // The mirror is for a window. A browser sees only the host-drawn parts.
                        let data = if matches!(see.who, Caller::UserInBrowser { .. }) { Default::default() } else { row.data.clone() };
                        target.0.insert(id.clone(), PluginView { about: row.about.clone(), shown: row.shown.clone(), data });
                    }
                }
            }
            ViewName::Services => rows!(services, |(id, row)| **id == row.service),
            ViewName::Jobs => {
                if let (Some(jobs), Some(other)) = (&mut into.jobs, &v.jobs) {
                    jobs.jobs.extend(other.jobs.iter().cloned());
                    jobs.unread = jobs.unread.plus(other.unread.get().min(1 << 20));
                }
            }
            // The bell imports only safe notices. Questions belong only to commands sent through this core.
            _ => {}
        }
    }
}

/// Frozen pictures remain visible but are not evidence for a new approval.
pub(super) fn offers(cx: &mut Cx<'_>, machine: MachineId) {
    let live = cx.model[Machines].links.get(&machine).filter(|l| l.state == deckhand_protocol::view::MachineState::Online && l.gate.has_full_on_current() && !l.gate.wants_full());
    let offered = live
        .and_then(|l| l.views()?.plugins.as_ref())
        .into_iter()
        .flat_map(|p| p.0.iter())
        .filter_map(|(id, v)| {
            let row = &v.about;
            (row.plugin == *id && id.machine == Some(machine) && row.state == deckhand_protocol::command::automation::PluginState::Running && row.approved == Some(row.package))
                .then(|| (id.clone(), row.package))
        })
        .collect();
    crate::plugins::remote_offers(cx, machine, offered);
}
