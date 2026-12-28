//! Converts v1's workspace, projects, and file-tree preferences into v2's staged SQLite rows.
//!
//! Hard invariants:
//! - Never reads or writes the user's real home/data folders (`Places` + `safe()`).
//! - Refuses to import (`StopReport`) when `workspace.json` is missing, unreadable, structurally damaged,
//!   or superseded/shadowed by a newer or near-empty set-aside copy (`workspace.json.bad-*` / `.bak-*`).
//! - Allocates deterministic fresh v2 `ProjectId`s via `cx.new_id()` and returns `Place -> ProjectId`
//!   for downstream slices without conflating `workspace-ids.json` workspace/checkout IDs.
//! - Rejects Chats, harness account, secret/credential, duplicate, or invalid paths; never authorizes on path guesses.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Component;
use std::time::{SystemTime, UNIX_EPOCH};

use deckhand_core::engine::Cx;
use deckhand_core::model::{Model, place::Place};
use deckhand_core::workspace::{self, BringsProject};
use deckhand_files::credentials::is_secret_path;
use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    id::ProjectId,
    text::Line,
};

use crate::import_v1::read::{
    Lost, Not, V1,
    workspace::{self as v1_ws, Aside, Project as V1Project, Workspace as V1Workspace},
};
use crate::import_v1::{Places, safe};

/// Maximum recent folders kept by v2 (`deckhand_workspace::limits::RECENT_FOLDERS_MAX`).
const RECENT_FOLDERS_MAX: usize = 12;
/// Maximum expanded folders per tree (`deckhand_workspace::limits::FOLDERS_OPEN_MAX`).
const FOLDERS_OPEN_MAX: usize = 256;
/// Maximum distinct tree roots kept for the local window (`deckhand_workspace::limits::TREE_ROOTS_MAX`).
const TREE_ROOTS_MAX: usize = 32;

/// Why the workspace gate stopped the import before touching the staging store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopReport {
    pub reason: String,
    /// Files that the user-facing report must name (`workspace.json`, `workspace.json.bad-*`, ...).
    pub names: Vec<String>,
    pub aside_files: Vec<String>,
}

/// Source entry preserved from `workspace-ids.json` for downstream accounting (never conflated with v2 `ProjectId`s).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceWorkspaceId {
    pub id: i64,
    pub path: String,
}

/// An item intentionally skipped or refused during workspace conversion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedItem {
    pub what: String,
    pub why: String,
}

/// Result of staging v1 workspace/project state into v2's `Workspace` tables.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceImportReport {
    /// Deterministic mapping from canonical project folder to fresh v2 `ProjectId` for downstream slices.
    pub project_ids: BTreeMap<Place, ProjectId>,
    pub projects_listed: usize,
    pub projects_named: usize,
    pub projects_by_hand: usize,
    pub projects_hidden: usize,
    pub projects_forgotten: usize,
    pub selected_project: Option<ProjectId>,
    pub recent_folders: usize,
    pub tree_roots: usize,
    pub expanded_trees: usize,
    pub hides_ignored: Option<bool>,
    /// Source entries read from `workspace-ids.json`, preserved separately from v2 `ProjectId`s.
    pub source_workspace_ids: Vec<SourceWorkspaceId>,
    /// Older set-aside files that were left on disk and must be named in the report.
    pub aside_kept: Vec<String>,
    /// Files that the report must name.
    pub names: Vec<String>,
    /// Unreadable stores or fields encountered (never treated as empty).
    pub unreadable: Vec<Lost>,
    /// Invalid, secret, conflicting, or unsupported entries that were refused/skipped.
    pub skipped: Vec<SkippedItem>,
    /// Unknown keys in `workspace.json` / `workspace-ids.json` (never dropped silently).
    pub unknown_keys: Vec<String>,
    /// Fields/stores intentionally deferred to later slices (sessions, sidebar/layout, docks, workspace-ids).
    pub deferred: Vec<String>,
}

/// Gate decision before opening or writing `<stage>/core.db`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceGate {
    /// Safe to proceed; carries any old set-aside filenames that must still be named in the report.
    GoOn { aside_kept: Vec<String> },
    /// Must stop and ask the user without writing anything to the staging store.
    Stop(StopReport),
}

/// Checks plan §4.4's workspace stop-and-ask rules without writing anything.
pub fn check_gate(places: &Places, v1: &V1) -> WorkspaceGate {
    let data = &places.folders.data;
    safe(data);

    let asides = match &v1.workspaces_aside {
        Ok(here) => Some(here),
        Err(Not::Missing) => None,
        Err(Not::Readable(why)) => {
            return WorkspaceGate::Stop(StopReport { reason: format!("cannot inspect set-aside workspace files: {why}"), names: vec![v1_ws::FILE.into()], aside_files: vec![] });
        }
        Err(Not::Unchanged) => {
            return WorkspaceGate::Stop(StopReport { reason: "data folder changed while reading set-aside workspace files".into(), names: vec![v1_ws::FILE.into()], aside_files: vec![] });
        }
    };
    let aside_names: Vec<String> = asides.map(|h| h.it.iter().map(|a| a.file.name.clone()).collect()).unwrap_or_default();

    let here = match &v1.workspace {
        Ok(here) => here,
        Err(Not::Missing) => {
            let mut names = vec![v1_ws::FILE.into()];
            names.extend(aside_names.clone());
            return WorkspaceGate::Stop(StopReport { reason: "workspace.json is missing".into(), names, aside_files: aside_names });
        }
        Err(Not::Readable(why)) => {
            let mut names = vec![v1_ws::FILE.into()];
            names.extend(aside_names.clone());
            return WorkspaceGate::Stop(StopReport { reason: format!("workspace.json cannot be read: {why}"), names, aside_files: aside_names });
        }
        Err(Not::Unchanged) => {
            return WorkspaceGate::Stop(StopReport { reason: "workspace.json changed while it was read".into(), names: vec![v1_ws::FILE.into()], aside_files: aside_names });
        }
    };

    if let Some(fatal) = fatal_workspace_loss(&here.lost) {
        let mut names = vec![v1_ws::FILE.into()];
        names.extend(aside_names.clone());
        return WorkspaceGate::Stop(StopReport { reason: format!("workspace.json has unreadable {fatal}"), names, aside_files: aside_names });
    }

    if let Some(asides_here) = asides {
        if !asides_here.lost.is_empty() {
            return WorkspaceGate::Stop(StopReport { reason: "a set-aside workspace entry could not be inspected".into(), names: vec![v1_ws::FILE.into()], aside_files: aside_names });
        }
        if !asides_here.it.is_empty() {
            let ws_path = data.join(v1_ws::FILE);
            safe(&ws_path);
            let Some(ws_mtime) = ws_path.metadata().and_then(|m| m.modified()).ok() else {
                let mut names = vec![v1_ws::FILE.into()];
                names.extend(aside_names.clone());
                return WorkspaceGate::Stop(StopReport { reason: "cannot read workspace.json modification time beside set-aside copies".into(), names, aside_files: aside_names });
            };
            let ws_secs = system_time_secs(ws_mtime);
            let newer: Vec<String> = asides_here.it.iter().filter(|aside| is_aside_newer(aside, ws_mtime, ws_secs)).map(|aside| aside.file.name.clone()).collect();
            if !newer.is_empty() {
                return WorkspaceGate::Stop(StopReport { reason: "a set-aside workspace copy is newer than workspace.json".into(), names: newer.clone(), aside_files: aside_names });
            }
            if is_almost_empty(&here.it) {
                return WorkspaceGate::Stop(StopReport { reason: "workspace.json holds almost nothing beside a set-aside copy".into(), names: aside_names.clone(), aside_files: aside_names });
            }
            return WorkspaceGate::GoOn { aside_kept: aside_names };
        }
    }

    WorkspaceGate::GoOn { aside_kept: vec![] }
}

fn fatal_workspace_loss(lost: &[Lost]) -> Option<&str> {
    for item in lost {
        if matches!(
            item.what.as_str(),
            "projects"
                | "settings"
                | "open_sessions"
                | "sidebar"
                | "files"
                | "settings.home_dir"
                | "settings.notes_dir"
                | "settings.chats_dir"
                | "settings.folders"
                | "settings.folders.jobs"
                | "settings.folders.memory"
                | "settings.folders.atlas"
                | "settings.folders.chats"
                | "settings.forgotten_projects"
        ) {
            return Some(&item.what);
        }
    }
    None
}

fn system_time_secs(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
        Err(e) => -i64::try_from(e.duration().as_secs()).unwrap_or(i64::MAX),
    }
}

fn is_aside_newer(aside: &Aside, ws_mtime: SystemTime, ws_secs: i64) -> bool {
    aside.at > ws_secs || aside.written.is_some_and(|written| written > ws_mtime)
}

/// Matches plan §4.4: v1 starts empty beside an unreadable file and saves a nearly empty workspace moments later.
fn is_almost_empty(w: &V1Workspace) -> bool {
    w.projects.len() <= 1
        && w.sessions.is_empty()
        && w.history.is_empty()
        && w.atlas.is_none()
        && w.open_files.is_empty()
        && w.settings.home_dir.is_empty()
        && w.sidebar.pinned_projects.is_empty()
        && w.sidebar.hidden_projects.is_empty()
}

/// Converts v1 workspace, projects, file-tree state, and `workspace-ids.json` accounting inside an active `try_unit`.
/// Folders (`settings::stage_folders`) must run before this so `Workspace::own` already knows `Held::Chats`.
pub fn stage_in_unit(cx: &mut Cx<'_>, v1: &V1, aside_kept: Vec<String>, report: &mut WorkspaceImportReport) -> Result<(), Refusal> {
    let here = v1.workspace.as_ref().map_err(|why| Refusal::new(ErrorCode::NotReadable, format!("workspace.json: {why:?}")))?;
    let ws = &here.it;

    for name in aside_kept {
        push_unique(&mut report.aside_kept, name.clone());
        push_unique(&mut report.names, name);
    }
    for key in &here.left {
        push_unique(&mut report.unknown_keys, format!("{}: {key}", v1_ws::FILE));
    }
    for lost in &here.lost {
        if lost.what.starts_with("projects")
            || lost.what.starts_with("selected_project")
            || lost.what.starts_with("sidebar.hidden_projects")
            || lost.what.starts_with("files")
            || lost.what.starts_with("settings.forgotten_projects")
        {
            report.unreadable.push(Lost { what: format!("{}: {}", v1_ws::FILE, lost.what), why: lost.why.clone() });
            push_unique(&mut report.names, v1_ws::FILE.into());
        }
    }

    stage_projects(cx, ws, report)?;
    stage_selected(cx, ws, report)?;
    stage_files_tab(cx, ws, report)?;
    account_workspace_ids(v1, report);
    enumerate_deferred(ws, v1, report);

    Ok(())
}

fn stage_projects(cx: &mut Cx<'_>, ws: &V1Workspace, report: &mut WorkspaceImportReport) -> Result<(), Refusal> {
    // Build hidden set from sidebar.hidden_projects (validated as Place).
    let mut hidden_places = BTreeSet::new();
    for raw in &ws.sidebar.hidden_projects {
        match valid_place(raw) {
            Ok(place) => {
                hidden_places.insert(place);
            }
            Err(why) => report.skipped.push(SkippedItem { what: format!("sidebar.hidden_projects:{raw}"), why }),
        }
    }

    // Build forgotten map first: per v1 `projects_drop_forgotten`, forgotten wins over `projects` if same cwd.
    let mut forgotten_map: BTreeMap<Place, &V1Project> = BTreeMap::new();
    let mut forgotten_order: Vec<Place> = Vec::new();
    for removed in &ws.settings.forgotten_projects {
        match validate_candidate_place(cx.model, &removed.0.cwd, true) {
            Ok(place) => {
                if forgotten_map.insert(place.clone(), &removed.0).is_none() {
                    forgotten_order.push(place);
                }
            }
            Err(why) => report.skipped.push(SkippedItem { what: format!("settings.forgotten_projects:{}", removed.0.cwd), why }),
        }
    }

    let mut seen_folders = BTreeSet::new();
    let mut matched_hidden = BTreeSet::new();

    // 1. Projects in v1's deterministic order.
    for project in &ws.projects {
        let place = match validate_candidate_place(cx.model, &project.cwd, true) {
            Ok(place) => place,
            Err(why) => {
                report.skipped.push(SkippedItem { what: format!("projects:{}", project.cwd), why });
                continue;
            }
        };
        if !seen_folders.insert(place.clone()) {
            report.skipped.push(SkippedItem { what: format!("projects:{}", project.cwd), why: "duplicate project folder".into() });
            continue;
        }
        let forgotten_entry = forgotten_map.get(&place).copied();
        let forgotten = forgotten_entry.is_some();
        // Per v1 `projects_drop_forgotten`, keep the listed project's non-empty name; fall back to forgotten name only if empty.
        let project_name = project.name.trim();
        let raw_name = if !project_name.is_empty() { project_name } else { forgotten_entry.map_or("", |f| f.name.trim()) };
        let by_hand = forgotten_entry.map_or(project.by_hand, |f| f.by_hand || project.by_hand);
        let hidden = hidden_places.contains(&place);
        if insert_project(cx, place.clone(), raw_name, by_hand, hidden, forgotten, report)? && hidden {
            matched_hidden.insert(place);
        }
    }

    // 2. Remaining forgotten projects that weren't in `projects`.
    for place in forgotten_order {
        if !seen_folders.insert(place.clone()) {
            continue;
        }
        let removed = forgotten_map[&place];
        let hidden = hidden_places.contains(&place);
        if insert_project(cx, place.clone(), removed.name.trim(), removed.by_hand, hidden, true, report)? && hidden {
            matched_hidden.insert(place);
        }
    }

    // Report hidden_projects entries that named no listed project (never invent a project).
    for place in hidden_places {
        if !matched_hidden.contains(&place) {
            report.skipped.push(SkippedItem { what: format!("sidebar.hidden_projects:{}", place.told()), why: "does not match any listed project".into() });
        }
    }

    Ok(())
}

fn insert_project(cx: &mut Cx<'_>, place: Place, raw_name: &str, by_hand: bool, hidden: bool, forgotten: bool, report: &mut WorkspaceImportReport) -> Result<bool, Refusal> {
    let name = (!raw_name.is_empty()).then(|| Line::cleaned(raw_name));
    match workspace::brings_project(cx, BringsProject { folder: place.clone(), name: name.clone(), by_hand, hidden, forgotten }) {
        Ok(id) => {
            report.project_ids.insert(place, id);
            if forgotten {
                report.projects_forgotten += 1;
            } else {
                report.projects_listed += 1;
            }
            if name.is_some() {
                report.projects_named += 1;
            }
            if by_hand {
                report.projects_by_hand += 1;
            }
            if hidden {
                report.projects_hidden += 1;
            }
            Ok(true)
        }
        Err(why) if matches!(why.code(), ErrorCode::WrongKind | ErrorCode::NoAccess) => {
            report.skipped.push(SkippedItem { what: format!("project:{}", place.told()), why: why.message().into() });
            Ok(false)
        }
        Err(why) => Err(why),
    }
}

fn stage_selected(cx: &mut Cx<'_>, ws: &V1Workspace, report: &mut WorkspaceImportReport) -> Result<(), Refusal> {
    if ws.selected_project.is_empty() {
        return Ok(());
    }
    let place = match valid_place(&ws.selected_project) {
        Ok(place) => place,
        Err(why) => {
            report.skipped.push(SkippedItem { what: format!("selected_project:{}", ws.selected_project), why });
            return Ok(());
        }
    };
    let Some(&id) = report.project_ids.get(&place) else {
        report.skipped.push(SkippedItem { what: format!("selected_project:{}", ws.selected_project), why: "selected project is not among imported projects".into() });
        return Ok(());
    };
    match workspace::brings_selected(cx, id) {
        Ok(()) => {
            report.selected_project = Some(id);
            Ok(())
        }
        Err(why) if why.code() == ErrorCode::NotFound => {
            report.skipped.push(SkippedItem { what: format!("selected_project:{}", ws.selected_project), why: why.message().into() });
            Ok(())
        }
        Err(why) => Err(why),
    }
}

fn stage_files_tab(cx: &mut Cx<'_>, ws: &V1Workspace, report: &mut WorkspaceImportReport) -> Result<(), Refusal> {
    if let Some(hide) = ws.files.hide_ignored {
        workspace::brings_hides_ignored(cx, hide);
        report.hides_ignored = Some(hide);
    }

    // Recent folders: v1 stores newest-first. Deduplicate and cap at RECENT_FOLDERS_MAX, then insert oldest-to-newest.
    let mut recent = Vec::new();
    let mut seen_recent = BTreeSet::new();
    for raw in &ws.files.recent_folders {
        let place = match validate_candidate_place(cx.model, raw, true) {
            Ok(place) => place,
            Err(why) => {
                report.skipped.push(SkippedItem { what: format!("files.recent_folders:{raw}"), why });
                continue;
            }
        };
        if !seen_recent.insert(place.clone()) {
            continue;
        }
        if recent.len() == RECENT_FOLDERS_MAX {
            report.skipped.push(SkippedItem { what: format!("files.recent_folders:{raw}"), why: format!("exceeds {RECENT_FOLDERS_MAX} recent folder limit") });
            continue;
        }
        recent.push(place);
    }
    for place in recent.into_iter().rev() {
        match workspace::brings_recent(cx, place.clone()) {
            Ok(()) => report.recent_folders += 1,
            Err(why) if matches!(why.code(), ErrorCode::WrongKind | ErrorCode::NoAccess | ErrorCode::AlreadyExists | ErrorCode::TooLarge) => {
                report.skipped.push(SkippedItem { what: format!("files.recent_folders:{}", place.told()), why: why.message().into() });
            }
            Err(why) => return Err(why),
        }
    }

    // Checkouts (tree root overrides): newest-first in v1, so insert oldest-to-newest.
    let mut checkouts = Vec::new();
    let mut seen_bases = BTreeSet::new();
    for item in &ws.files.checkouts {
        let (base, path) = match (validate_candidate_place(cx.model, &item.base, true), validate_candidate_place(cx.model, &item.path, true)) {
            (Ok(base), Ok(path)) => (base, path),
            (Err(why), _) => {
                report.skipped.push(SkippedItem { what: format!("files.checkouts.base:{}", item.base), why });
                continue;
            }
            (_, Err(why)) => {
                report.skipped.push(SkippedItem { what: format!("files.checkouts.path:{}", item.path), why });
                continue;
            }
        };
        if base == path {
            report.skipped.push(SkippedItem { what: format!("files.checkouts:{}", item.base), why: "checkout path equals base folder".into() });
            continue;
        }
        if !seen_bases.insert(base.clone()) {
            continue;
        }
        if checkouts.len() == TREE_ROOTS_MAX {
            report.skipped.push(SkippedItem { what: format!("files.checkouts:{}", item.base), why: format!("exceeds {TREE_ROOTS_MAX} tree root limit") });
            continue;
        }
        checkouts.push((base, path));
    }
    for (base, path) in checkouts.into_iter().rev() {
        match workspace::brings_tree_root(cx, base.clone(), path) {
            Ok(()) => report.tree_roots += 1,
            Err(why) if matches!(why.code(), ErrorCode::BadArguments | ErrorCode::WrongKind | ErrorCode::NoAccess | ErrorCode::TooLarge) => {
                report.skipped.push(SkippedItem { what: format!("files.checkouts:{}", base.told()), why: why.message().into() });
            }
            Err(why) => return Err(why),
        }
    }

    // Expanded directories per tree root: newest-first in v1, so insert oldest-to-newest.
    let mut expanded = Vec::new();
    let mut seen_roots = BTreeSet::new();
    for item in &ws.files.expanded {
        let root = match validate_candidate_place(cx.model, &item.root, false) {
            Ok(root) => root,
            Err(why) => {
                report.skipped.push(SkippedItem { what: format!("files.expanded.root:{}", item.root), why });
                continue;
            }
        };
        if !seen_roots.insert(root.clone()) {
            continue;
        }
        let mut dirs = Vec::new();
        let mut seen_dirs = BTreeSet::new();
        for dir in &item.dirs {
            if !is_safe_rel_dir(cx.model, &root, dir) {
                report.skipped.push(SkippedItem { what: format!("files.expanded:{}:{}", item.root, dir), why: "invalid relative directory path".into() });
                continue;
            }
            if !seen_dirs.insert(dir.clone()) {
                continue;
            }
            if dirs.len() == FOLDERS_OPEN_MAX {
                report.skipped.push(SkippedItem { what: format!("files.expanded:{}:{}", item.root, dir), why: format!("exceeds {FOLDERS_OPEN_MAX} open folder limit") });
                continue;
            }
            dirs.push(dir.clone());
        }
        if dirs.is_empty() {
            continue;
        }
        if expanded.len() == TREE_ROOTS_MAX {
            report.skipped.push(SkippedItem { what: format!("files.expanded:{}", item.root), why: format!("exceeds {TREE_ROOTS_MAX} expanded tree limit") });
            continue;
        }
        expanded.push((root, dirs));
    }
    for (root, dirs) in expanded.into_iter().rev() {
        match workspace::brings_opened(cx, root.clone(), dirs) {
            Ok(()) => report.expanded_trees += 1,
            Err(why) if matches!(why.code(), ErrorCode::BadArguments | ErrorCode::NoAccess | ErrorCode::TooLarge) => {
                report.skipped.push(SkippedItem { what: format!("files.expanded:{}", root.told()), why: why.message().into() });
            }
            Err(why) => return Err(why),
        }
    }

    Ok(())
}

/// Preserves and accounts for `workspace-ids.json` entries separately without conflating them with v2 `ProjectId`s.
fn account_workspace_ids(v1: &V1, report: &mut WorkspaceImportReport) {
    const FILE: &str = "workspace-ids.json";
    match &v1.stores.workspace_ids {
        Err(Not::Missing) => {}
        Err(Not::Readable(why)) => {
            report.unreadable.push(Lost { what: FILE.into(), why: why.clone() });
            push_unique(&mut report.names, FILE.into());
        }
        Err(Not::Unchanged) => {
            report.unreadable.push(Lost { what: FILE.into(), why: "it changed while it was read".into() });
            push_unique(&mut report.names, FILE.into());
        }
        Ok(here) => {
            for key in &here.left {
                push_unique(&mut report.unknown_keys, format!("{FILE}: {key}"));
            }
            if !here.lost.is_empty() {
                push_unique(&mut report.names, FILE.into());
                for lost in &here.lost {
                    report.unreadable.push(Lost { what: format!("{FILE}: {}", lost.what), why: lost.why.clone() });
                }
            }
            for entry in &here.it.entries {
                report.source_workspace_ids.push(SourceWorkspaceId { id: entry.id, path: entry.path.clone() });
            }
            if !here.it.entries.is_empty() {
                push_unique(&mut report.deferred, "workspace-ids.json (docks/checkout numbering deferred)".into());
            }
        }
    }
}

fn enumerate_deferred(ws: &V1Workspace, v1: &V1, report: &mut WorkspaceImportReport) {
    if !ws.sidebar.pinned_projects.is_empty() {
        push_unique(&mut report.deferred, "sidebar.pinned_projects (sessions slice)".into());
    }
    if !ws.sidebar.pinned_sessions.is_empty() {
        push_unique(&mut report.deferred, "sidebar.pinned_sessions (sessions slice)".into());
    }
    if !ws.sidebar.hidden_sessions.is_empty() {
        push_unique(&mut report.deferred, "sidebar.hidden_sessions (sessions slice)".into());
    }
    if !ws.sidebar.expanded.is_empty() || !ws.sidebar.sort.is_empty() || !ws.sidebar.folded.is_empty() || !ws.sidebar.view.is_empty() || ws.sidebar.show_hidden {
        push_unique(&mut report.deferred, "sidebar arrangement (sessions slice)".into());
    }
    let l = &ws.layout;
    if l.left_open.is_some()
        || l.right_open.is_some()
        || l.left_width.is_some()
        || l.right_width.is_some()
        || !l.left_tab.is_empty()
        || !l.panels.is_empty()
        || !l.collapsed.is_empty()
        || l.drawer_open
        || l.drawer_pinned.is_some()
        || l.drawer_width.is_some()
    {
        push_unique(&mut report.deferred, "layout (sessions slice)".into());
    }
    if !ws.sessions.is_empty() || ws.current.is_some() || !ws.open_files.is_empty() || ws.atlas.is_some() || !ws.history.is_empty() {
        push_unique(&mut report.deferred, "sessions, open_files, atlas, history (sessions slice)".into());
    }
    if !matches!(v1.stores.docks, Err(Not::Missing)) {
        push_unique(&mut report.deferred, "dry_docks.json (docks slice)".into());
    }
}

/// Dot-directories that hold credentials, keys, or git metadata (never ordinary names like `tokens` or `secrets`).
const SECRET_DOT_DIRS: [&str; 10] = [".ssh", ".gnupg", ".aws", ".azure", ".docker", ".kube", ".password-store", ".secret", ".secrets", ".git"];

fn is_secret_dot_dir(name: &str) -> bool {
    SECRET_DOT_DIRS.iter().any(|dir| name.eq_ignore_ascii_case(dir))
}

pub(super) fn is_secret_place(place: &Place) -> bool {
    let text = place.told().into_string();
    if is_secret_path(&text) {
        return true;
    }
    place.path().components().any(|component| matches!(component, Component::Normal(name) if name.to_str().is_some_and(is_secret_dot_dir)))
}

pub(super) fn resolve_place(place: &Place) -> Result<Place, String> {
    let real = crate::import_v1::backup::resolved(place.path()).map_err(|why| format!("cannot resolve path safely: {why}"))?;
    let text = real.to_str().ok_or_else(|| "resolved path is not UTF-8".to_owned())?;
    Place::new(text).map_err(|why| format!("invalid resolved path: {why}"))
}

pub(super) fn overlaps(a: &Place, b: &Place) -> bool {
    a.way_to(b).is_some() || b.way_to(a).is_some()
}

/// Validates a candidate path in BOTH lexical and resolved representations (without rewriting
/// the stored user path) against secret paths, harness account roots, and optionally Chats.
pub(super) fn validate_candidate_place(model: &Model, raw: &str, reject_chats: bool) -> Result<Place, String> {
    let place = valid_place(raw)?;
    let resolved = resolve_place(&place)?;
    if is_secret_place(&resolved) {
        return Err("path resolves to a credential or sign-in location".into());
    }
    if workspace::account_roots(model).any(|acc| overlaps(acc, &place) || overlaps(acc, &resolved)) {
        return Err("path belongs to or aliases a harness account".into());
    }
    if reject_chats && let Some(chats) = workspace::chats(model) {
        let chats_resolved = resolve_place(chats)?;
        // Match deckhand-workspace (`is_where_chats_run`): reject Chats itself (lexical or resolved),
        // never an ancestor such as a legitimate project at the configured main folder.
        if place == *chats || resolved == *chats || place == chats_resolved || resolved == chats_resolved {
            return Err("Chats folder cannot be used here".into());
        }
    }
    Ok(place)
}

pub(super) fn valid_place(raw: &str) -> Result<Place, String> {
    if !raw.starts_with('/') {
        return Err("path is not absolute".into());
    }
    let place = Place::new(raw).map_err(|why| format!("invalid path: {why}"))?;
    if is_secret_place(&place) {
        return Err("path points to a credential or sign-in location".into());
    }
    Ok(place)
}

fn is_safe_rel_dir(model: &Model, root: &Place, rel: &str) -> bool {
    if rel.is_empty() || rel.starts_with('/') || rel.ends_with('/') {
        return false;
    }
    if rel.split('/').any(|part| part.is_empty() || part == "." || part == ".." || is_secret_dot_dir(part)) {
        return false;
    }
    let Some(full) = root.inside(rel) else { return false };
    if is_secret_place(&full) {
        return false;
    }
    let Ok(resolved) = resolve_place(&full) else { return false };
    !is_secret_place(&resolved) && !workspace::account_roots(model).any(|acc| overlaps(acc, &full) || overlaps(acc, &resolved))
}

pub(super) fn push_unique(list: &mut Vec<String>, item: String) {
    if !list.contains(&item) {
        list.push(item);
    }
}
