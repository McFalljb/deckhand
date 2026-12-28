//! Preserve tab membership by original position. Nobody here starts a child or opens a transcript.
use super::{
    settings::SettingsImportReport,
    workspace::{SkippedItem, WorkspaceImportReport, push_unique, valid_place, validate_candidate_place},
};
use crate::import_v1::{
    read::workspace::{self as old, Agent, Pane, TabKind},
    switch::VerifiedStage,
};
use deckhand_core::{
    activity::Account,
    engine::{Cx, Handle},
    harness::{self, Chosen},
    model::{
        Model,
        place::{Place, Words},
    },
    sessions::{self, Arrangement, Dormant, Navigation, PastChat, RestoredSession, RestoredTab, Sessions, Side},
    workspace::{self, OpenIn},
};
use deckhand_protocol::{
    command::desk::{LeftTab, SidebarSection, SidebarView, SortBy, ViewExpandRow, ViewFold, ViewLayout, ViewPanel, ViewPanelCollapse, ViewSidebar, ViewSort},
    error::Refusal,
    id::{ConversationId, SessionId},
    text::{FileArg, HarnessId, Line, Wall, WebAddress},
    view::{AtlasPage, DocView},
};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Report {
    pub sessions: usize,
    pub tabs: usize,
    pub chats: usize,
    pub pinned: usize,
    pub current: Option<SessionId>,
    pub writer_holds: usize,
}
fn harness(agent: Agent) -> HarnessId {
    HarnessId::new(match agent {
        Agent::Pi => "pi",
        Agent::Claude => "claude",
        Agent::Codex => "codex",
        Agent::Antigravity => "antigravity",
        Agent::Copilot => "copilot",
    })
    .expect("supported harness")
}
fn arrangement(tree: &Pane) -> Arrangement {
    match tree {
        Pane::Leaf(n) => Arrangement::Pane(*n),
        Pane::Split { is_down, ratio, halves } => {
            Arrangement::Split { across: !*is_down, per_mille: (*ratio * 1000.).round() as u16, halves: Box::new([arrangement(&halves[0]), arrangement(&halves[1])]) }
        }
    }
}
fn clean(text: &str) -> String {
    let text = if text.contains("://") { text.split(['?', '#']).next().unwrap_or("") } else { text };
    deckhand_files::secrets::hidden(text).into_owned()
}
fn chosen(model: &Model, id: &HarnessId, explicit: &str, args: &[String], ws: &mut WorkspaceImportReport, what: &str) -> Chosen {
    let mut requested = Chosen { model: (!explicit.is_empty()).then(|| Line::cleaned(&clean(explicit))), flags: args.iter().map(|arg| clean(arg)).collect(), ..Chosen::default() };
    let saved = harness::for_history(model, id, &requested).unwrap_or_else(|| {
        requested.flags.clear();
        harness::for_history(model, id, &requested).unwrap_or_default()
    });
    if saved.flags != args || saved.model != requested.model {
        push_unique(&mut ws.names, old::FILE.into());
        ws.skipped.push(SkippedItem { what: what.into(), why: "kept model choices separately; omitted unsafe or unsupported launch options".into() });
    }
    saved
}
fn account_root(model: &Model, raw: &str) -> Option<Place> {
    let path = Place::new(raw).ok()?;
    workspace::account_roots(model).any(|root| root == &path).then_some(path)
}
fn optional_path(model: &Model, raw: &str, ws: &mut WorkspaceImportReport, what: &str) -> Option<Place> {
    if raw.is_empty() {
        return None;
    }
    validate_candidate_place(model, raw, false).map_err(|_| skip(ws, what)).ok()
}
fn skip(ws: &mut WorkspaceImportReport, what: &str) {
    push_unique(&mut ws.names, old::FILE.into());
    ws.skipped.push(SkippedItem { what: what.into(), why: "cannot safely identify this entry".into() });
}
struct Source<'a> {
    at: Option<OpenIn>,
    id: &'a str,
    dir: &'a str,
    tabs: &'a old::Tabs,
    atlas: Option<&'a old::Atlas>,
    files_only: bool,
}
fn tab(model: &Model, source: &Source<'_>, item: &old::Tab, ws: &mut WorkspaceImportReport) -> Option<RestoredTab> {
    let place = |raw: &str| validate_candidate_place(model, raw, false).ok();
    let folder = |raw: &str| if raw.is_empty() { source.at.as_ref().map(|a| a.folder.clone()).or_else(|| model.engine.data().inside("home")) } else { place(raw) };
    let (title, content) = match &item.kind {
        TabKind::Shell { cwd, title } => (clean(title), Dormant::Shell { folder: folder(cwd)? }),
        TabKind::Agent { agent, id, cwd, account, args } => {
            let id = if id.is_empty() && item.place == 0 { source.id } else { id };
            let conversation = if id.is_empty() { None } else { Some(ConversationId::named(id).ok()?) };
            let account = if account.is_empty() { None } else { Some(account_root(model, account)?) };
            let harness = harness(*agent);
            let atlas = source.atlas.filter(|_| item.place == 0);
            let directory = optional_path(model, source.dir, ws, "session_dir");
            let fork_from = atlas.and_then(|a| a.from.as_deref()).and_then(|p| optional_path(model, p, ws, "home.fork_from"));
            let chosen = Box::new(chosen(model, &harness, atlas.map_or("", |a| &a.model), args, ws, "session tab.args"));
            (harness.as_str().to_owned(), Dormant::Agent { harness, conversation, folder: folder(cwd)?, account, chosen, directory, fork_from })
        }
        TabKind::Editor { path } | TabKind::Markdown { path, .. } => {
            let path = place(path)?;
            let view = if matches!(item.kind, TabKind::Editor { .. }) { DocView::Editor } else { DocView::Page };
            (path.name().into(), Dormant::Document { path, view })
        }
        TabKind::Browser { url, title, .. } => {
            let url = clean(url);
            if !url.starts_with("https://") && !url.starts_with("http://") || url.contains('@') || WebAddress::new(&url).is_err() {
                return None;
            }
            (clean(title), Dormant::Browser { address: Words::new(&url) })
        }
        TabKind::AtlasView { view } => {
            let page = match view.as_str() {
                "inbox" => AtlasPage::Inbox,
                "memory" => AtlasPage::Memory,
                "history_safety" | "log" => AtlasPage::Log,
                _ => return None,
            };
            (format!("{page:?}"), Dormant::Atlas { page })
        }
    };
    let files = source.atlas.is_none()
        && (source.files_only || matches!(item.kind, TabKind::Editor { .. } | TabKind::Markdown { is_in_ide: true, .. }) && (source.tabs.file_panes.is_some() || source.tabs.panes.is_none()));
    let panes = if files { source.tabs.file_panes.as_ref() } else { source.tabs.panes.as_ref() };
    let pane = item.pane.filter(|_| panes.is_some()).unwrap_or(0);
    let active = usize::try_from(source.tabs.active).ok() == Some(item.place);
    let focused = panes.map_or(active, |tree| tree.focused == pane && item.is_shown);
    let stays = matches!(content, Dormant::Atlas { .. }) || item.place == 0 && matches!(content, Dormant::Agent { .. });
    Some(RestoredTab { title: Words::new(&title), content, pane, side: if files { Side::Files } else { Side::Main }, shown: item.is_shown || active, focused, stays })
}
fn session(cx: &mut Cx<'_>, ws: &mut WorkspaceImportReport, report: &mut Report, source: Source<'_>) -> Result<SessionId, Refusal> {
    let mut tabs = vec![];
    for item in &source.tabs.tabs {
        if let Some(saved) = tab(cx.model, &source, item, ws) {
            tabs.push(saved);
        } else {
            skip(ws, "session tab");
        }
    }
    let main = source.tabs.panes.as_ref().map_or(Arrangement::Pane(0), |p| arrangement(&p.tree));
    let files = tabs.iter().any(|tab| tab.side == Side::Files).then(|| source.tabs.file_panes.as_ref().map_or(Arrangement::Pane(0), |p| arrangement(&p.tree)));
    report.tabs += tabs.len();
    report.sessions += 1;
    sessions::brings_session(cx, RestoredSession { atlas: source.atlas.is_some(), files_only: source.files_only, at: source.at, main, files, tabs })
}
fn layout(cx: &mut Cx<'_>, w: &old::Workspace, report: &mut WorkspaceImportReport) -> Result<(), Refusal> {
    let l = &w.layout;
    let side = &w.sidebar;
    let width = |n: f64| n.round() as u32;
    for name in &l.panels {
        if !name.is_empty() {
            let _ = <ViewPanel as Handle<Sessions>>::run(ViewPanel { panel: Line::cleaned(name), open: true }, cx)?;
        }
    }
    for name in &l.collapsed {
        if !name.is_empty() {
            let _ = <ViewPanelCollapse as Handle<Sessions>>::run(ViewPanelCollapse { panel: Line::cleaned(name), collapsed: true }, cx)?;
        }
    }
    let mapped = ViewLayout {
        left_open: l.left_open,
        right_open: l.right_open,
        left_width: l.left_width.map(width),
        right_width: l.right_width.map(width),
        drawer_width: l.drawer_width.map(width),
        drawer_pinned: l.drawer_pinned,
    };
    let _ = <ViewLayout as Handle<Sessions>>::run(mapped, cx)?;
    let view = if side.view == "attention" { SidebarView::Attention } else { SidebarView::Projects };
    let _ = <ViewSidebar as Handle<Sessions>>::run(ViewSidebar { view }, cx)?;
    let section = |name: &str| match name {
        "projects" => Some(SidebarSection::Projects),
        "open" => Some(SidebarSection::Open),
        "sessions" => Some(SidebarSection::Sessions),
        "chats" => Some(SidebarSection::Chats),
        "this_mac" => Some(SidebarSection::ThisMac),
        _ => None,
    };
    for (key, value) in &side.sort {
        let Some(section) = section(key) else {
            skip(report, "sidebar.sort");
            continue;
        };
        let by = match value.as_str() {
            "recent" => SortBy::Recent,
            "name" => SortBy::Name,
            "created" => SortBy::Created,
            "attention" => SortBy::Attention,
            _ => {
                skip(report, "sidebar.sort");
                continue;
            }
        };
        let _ = <ViewSort as Handle<Sessions>>::run(ViewSort { section, by }, cx)?;
    }
    for (key, &folded) in &side.folded {
        let Some(section) = section(key) else {
            skip(report, "sidebar.folded");
            continue;
        };
        let _ = <ViewFold as Handle<Sessions>>::run(ViewFold { section, folded }, cx)?;
    }
    for path in &side.expanded {
        if validate_candidate_place(cx.model, path, true).is_err() {
            skip(report, "sidebar.expanded");
            continue;
        }
        if let Ok(path) = FileArg::new(path) {
            let _ = <ViewExpandRow as Handle<Sessions>>::run(ViewExpandRow { path, expanded: true }, cx)?;
        }
    }
    if side.show_hidden || l.drawer_open {
        report.deferred.push("sidebar.show_hidden / layout.drawer_open (transient window state)".into());
    }
    Ok(())
}
pub(super) fn stage(cx: &mut Cx<'_>, stage: &VerifiedStage<'_>, ws: &mut WorkspaceImportReport, settings: &mut SettingsImportReport, report: &mut Report) -> Result<(), Refusal> {
    let source = stage.source().workspace.as_ref().expect("workspace gate");
    let w = &source.it;
    for item in &source.lost {
        if ["open_sessions", "files_sessions", "home", "claude_sessions", "copilot_sessions", "layout", "sidebar"].iter().any(|part| item.what.starts_with(part)) {
            ws.unreadable.push(item.clone());
            push_unique(&mut ws.names, old::FILE.into());
        }
    }
    for writer in stage.writers {
        let conversation = writer.conversation.as_deref().and_then(|id| ConversationId::named(id).ok());
        let name = conversation.as_ref().map_or("*", |c| c.local.as_str());
        settings.held.insert(format!("conversation:{name}"), "possible writer".into());
        harness::hold_resume(cx, conversation);
    }
    let mut nav = Navigation::default();
    for session_in in &w.sessions {
        let Ok(folder) = validate_candidate_place(cx.model, &session_in.cwd, false) else {
            skip(ws, "open_sessions");
            continue;
        };
        let project = valid_place(&session_in.project).ok().and_then(|p| ws.project_ids.get(&p).copied());
        let at = Some(OpenIn { folder, project, alone: project.is_none() });
        let id = session(cx, ws, report, Source { at, id: &session_in.id, dir: &session_in.session_dir, tabs: &session_in.tabs, atlas: None, files_only: false })?;
        if w.current.as_ref() == Some(&session_in.id) {
            nav.current = Some(id);
        }
    }
    for files in &w.open_files {
        let Ok(folder) = validate_candidate_place(cx.model, &files.folder, true) else {
            skip(ws, "files_sessions");
            continue;
        };
        let project = ws.project_ids.get(&folder).copied();
        let at = Some(OpenIn { folder, project, alone: !files.is_project });
        let id = session(cx, ws, report, Source { at, id: "", dir: "", tabs: &files.tabs, atlas: None, files_only: true })?;
        if files.is_current {
            nav.current = Some(id);
        }
    }
    if let Some(atlas) = &w.atlas {
        session(cx, ws, report, Source { at: None, id: &atlas.id, dir: "", tabs: &atlas.tabs, atlas: Some(atlas), files_only: false })?;
    }
    for past in &w.history {
        let p = &past.about;
        let (Ok(conversation), Ok(folder)) = (ConversationId::named(&p.id), validate_candidate_place(cx.model, if p.cwd.is_empty() { &p.project } else { &p.cwd }, false)) else {
            skip(ws, "history");
            continue;
        };
        // Older Claude rows omitted the default account. Discovery compares folder identities,
        // including for the default account; never substitute an arbitrary remaining account.
        let raw = if past.agent == Agent::Claude && p.account.is_empty() { &w.settings.claude_account_default } else { &p.account };
        let account = if raw.is_empty() && past.agent != Agent::Claude {
            None
        } else {
            let folder =
                if raw.is_empty() { harness::homes(cx.model).find(|(id, _)| *id == "claude").and_then(|(_, home)| account_root(cx.model, home.told().as_str())) } else { account_root(cx.model, raw) };
            if folder.is_none() {
                skip(ws, "history.account");
                harness::hold_resume(cx, Some(conversation.clone()));
                settings.held.entry(format!("conversation:{}", conversation.local.as_str())).or_insert_with(|| "unknown account".into());
            }
            folder.map(|folder| Account { name: Line::cleaned(folder.name()), folder })
        };
        let file = optional_path(cx.model, &p.transcript, ws, "history.transcript");
        let harness = harness(past.agent);
        let chosen = chosen(cx.model, &harness, &p.model, &p.args, ws, "history.args");
        let project = valid_place(&p.project).ok().and_then(|p| ws.project_ids.get(&p).copied());
        let chat =
            PastChat { conversation, folder, harness, account, file, project, changed: Wall::at(p.used.max(0).saturating_mul(1000)), chosen, name: Words::new(&clean(&p.title)), named: p.is_named };
        if sessions::brings_chat(cx, chat).is_ok() {
            report.chats += 1;
        } else {
            skip(ws, "history");
        }
    }
    let mut seen = BTreeSet::new();
    for raw in &w.sidebar.pinned_projects {
        if let Some(id) = valid_place(raw).ok().and_then(|p| ws.project_ids.get(&p).copied()).filter(|id| seen.insert(*id)) {
            nav.projects.push(id);
        } else {
            skip(ws, "sidebar.pinned_projects");
        }
    }
    for (from, to) in [(&w.sidebar.pinned_sessions, &mut nav.pinned), (&w.sidebar.hidden_sessions, &mut nav.hidden)] {
        let mut seen = BTreeSet::new();
        for raw in from {
            if let Some(id) = ConversationId::named(raw).ok().filter(|id| seen.insert(id.clone())) {
                to.push(id);
            } else {
                skip(ws, "sidebar.sessions");
            }
        }
    }
    nav.page = match w.layout.left_tab.as_str() {
        "files" => Some(LeftTab::Files),
        "sessions" => Some(LeftTab::Sessions),
        "jobs" => Some(LeftTab::Jobs),
        "tools" => Some(LeftTab::Tools),
        _ => None,
    };
    report.writer_holds = harness::resume_holds(cx.model).len();
    report.pinned = nav.projects.len() + nav.pinned.len();
    report.current = nav.current;
    layout(cx, w, ws)?;
    sessions::brings_navigation(cx, nav)
}
