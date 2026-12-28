//! Converts v1's plain read values into v2's SQLite rows inside a staging store before publication.

pub mod notes;
#[cfg(test)]
mod notes_tests;
pub mod settings;
#[cfg(test)]
mod settings_tests;
pub mod workspace;
#[cfg(test)]
mod workspace_tests;

use std::collections::BTreeMap;
use std::io;

use deckhand_core::harness;
use deckhand_core::memory;
use deckhand_core::model::{Model, place::Place};
use deckhand_core::policy::{self, Policy};
use deckhand_core::settings::{self as core_settings, Settings};
use deckhand_core::updates;
use deckhand_core::workspace::{self as core_workspace, ProjectInfo};
use deckhand_protocol::{
    caller::Caller,
    command::desk::FolderKind,
    error::{ErrorCode, Refusal},
    id::ProjectId,
    policy::Policy as PolicyRules,
    settings::Setting,
};

use self::settings::{SettingsImportReport, stage_account_roots, stage_folders, stage_settings_in_unit};
use self::workspace::{StopReport, WorkspaceGate, WorkspaceImportReport, check_gate, stage_in_unit};
use crate::import_v1::switch::VerifiedStage;

/// Combined outcome of staging v1 workspace/projects and settings into `<stage>/core.db`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceSettingsOutcome {
    /// Import stopped before writing anything; the user must decide.
    Stopped(StopReport),
    /// Committed cleanly into `<stage>/core.db` and verified on reopen from disk.
    Imported(Box<WorkspaceSettingsReport>),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceSettingsReport {
    pub workspace: WorkspaceImportReport,
    pub settings: SettingsImportReport,
}

impl WorkspaceSettingsReport {
    /// All filenames that the user-facing report must name across workspace and settings.
    pub fn all_names(&self) -> Vec<String> {
        let mut out = self.workspace.names.clone();
        for name in &self.settings.names {
            if !out.contains(name) {
                out.push(name.clone());
            }
        }
        out
    }
}

/// Stages v1 workspace/projects, core settings, policy (zero approvals), setup folders,
/// memory preferences/links, and `update.json` `checks` into a `Switch`-owned `VerifiedStage`.
///
/// Hard guarantees:
/// - Accepts only a `VerifiedStage` minted by `Switch::verified_stage`, never an arbitrary destination path.
/// - Revalidates locks, root/stage identity, non-alias against `v2`/`backups`/`v2.kept-*`, non-symlink/non-hardlinked
///   pristine stage, and v1 source identities before opening SQLite and again after commit/reopen.
/// - Stops with ZERO writes to `stage` if `workspace.json` fails the gate or stage lies inside a v1 search root.
/// - Populates `Held::Account` offline from injected synthetic roots + v1 accounts before staging folders/projects/links.
/// - Runs all mutations inside one atomic `Core::try_unit` (zero partial writes on refusal).
/// - Verifies `core.check()`, drops `Core`, reopens `<stage>/core.db`, and verifies every committed row & count.
pub fn import_workspace_and_settings(stage: &VerifiedStage<'_>) -> io::Result<WorkspaceSettingsOutcome> {
    stage.revalidate(true)?;

    let places = stage.places();
    let v1 = stage.source();

    let aside_kept = match check_gate(places, v1) {
        WorkspaceGate::Stop(stop) => return Ok(WorkspaceSettingsOutcome::Stopped(stop)),
        WorkspaceGate::GoOn { aside_kept } => aside_kept,
    };

    stage.verify_private()?;
    stage.revalidate(true)?;

    let stage_db = stage.db_path();
    let mut core = notes::open_offline(places, stage_db.clone())?;
    let mut ws_report = WorkspaceImportReport::default();
    let mut st_report = SettingsImportReport::default();

    let unit = core
        .try_unit(|cx| {
            cx.lasts();
            ensure_pristine_store(cx.model)?;
            // 0. Populate `Held::Account` offline from synthetic roots & v1 accounts before folders/projects/links.
            stage_account_roots(cx, places, v1, &mut st_report)?;
            // 1. Folders next so `Workspace::own` holds both `Held::Account` and `Held::Chats` before projects.
            stage_folders(cx, v1, &mut st_report)?;
            // 2. Workspace, projects, selected project, file-tree preferences, workspace-ids accounting.
            stage_in_unit(cx, v1, aside_kept, &mut ws_report)?;
            // 3. Settings, policy (zero approvals), memory prefs/links, update checks.
            stage_settings_in_unit(cx, v1, &mut st_report)?;
            Ok(())
        })
        .map_err(|_| io::Error::other("offline core broke during workspace/settings import"))?;
    unit.map_err(|why| io::Error::other(format!("workspace/settings import unit refused: {why}")))?;

    core.check();
    let expected = Snapshot::capture(&core);
    drop(core);

    stage.revalidate(false)?;

    // Reopen from disk and verify every committed row survived intact.
    let reopened = notes::open_offline(places, stage_db)?;
    reopened.check();
    let actual = Snapshot::capture(&reopened);
    verify_snapshot(&expected, &actual, &ws_report, &st_report)?;
    drop(reopened);

    stage.revalidate(false)?;

    Ok(WorkspaceSettingsOutcome::Imported(Box::new(WorkspaceSettingsReport { workspace: ws_report, settings: st_report })))
}

fn ensure_pristine_store(model: &Model) -> Result<(), Refusal> {
    let who = Caller::UserHere {};
    let see = deckhand_core::views::See { model, who: &who, client: None };
    let stored_policy = policy::stored_policies(model);
    if !core_workspace::stored_projects(model).is_empty()
        || core_workspace::selected(model, &who).is_some()
        || !core_workspace::recent_folders(&see).is_empty()
        || !core_workspace::stored_tree_roots(model, &who).is_empty()
        || !core_workspace::stored_opened(model, &who).is_empty()
        || core_workspace::hides_ignored(model, &who)
        || !stored_policy.approvals.is_empty()
        || !memory::linked_pairs(model).is_empty()
        || harness::setup_seen(model)
        || harness::folder(model, FolderKind::Main).is_some()
    {
        return Err(Refusal::new(ErrorCode::AlreadyExists, "staging store is already populated"));
    }
    Ok(())
}

#[derive(Debug, PartialEq)]
struct Snapshot {
    projects: Vec<ProjectInfo>,
    selected: Option<ProjectId>,
    recent_folders: Vec<String>,
    tree_roots: BTreeMap<Place, Place>,
    expanded_trees: BTreeMap<Place, Vec<String>>,
    hides_ignored: bool,
    settings: Vec<Setting>,
    policy: PolicyRules,
    standing_approvals: usize,
    folders: BTreeMap<FolderKind, Option<Place>>,
    setup_seen: bool,
    memory_on: bool,
    memory_days: u32,
    memory_links: Vec<(Place, Place)>,
    update_checks: bool,
}

impl Snapshot {
    fn capture(core: &deckhand_core::engine::Core) -> Self {
        let model = core.model();
        let who = Caller::UserHere {};
        let see = deckhand_core::views::See { model, who: &who, client: None };
        let mut settings_view = core_settings::settings(&see);
        memory::in_settings(&see, &mut settings_view);
        let stored_policy = policy::stored_policies(model);
        let recent_folders = core_workspace::recent_folders(&see).into_iter().map(|r| r.folder.as_str().to_owned()).collect();

        let folders = [FolderKind::Main, FolderKind::Jobs, FolderKind::Memory, FolderKind::Atlas, FolderKind::Chats].into_iter().map(|kind| (kind, harness::folder(model, kind))).collect();

        let _ = (&model[Settings], &model[Policy]);
        Self {
            projects: core_workspace::stored_projects(model),
            selected: core_workspace::selected(model, &who),
            recent_folders,
            tree_roots: core_workspace::stored_tree_roots(model, &who),
            expanded_trees: core_workspace::stored_opened(model, &who),
            hides_ignored: core_workspace::hides_ignored(model, &who),
            settings: settings_view.settings.0,
            policy: stored_policy.everywhere,
            standing_approvals: stored_policy.approvals.len(),
            folders,
            setup_seen: harness::setup_seen(model),
            memory_on: settings_view.memory_on,
            memory_days: settings_view.memory_days,
            memory_links: memory::linked_pairs(model),
            update_checks: updates::checks_enabled(model),
        }
    }
}

fn verify_snapshot(expected: &Snapshot, actual: &Snapshot, ws: &WorkspaceImportReport, st: &SettingsImportReport) -> io::Result<()> {
    if expected != actual {
        return Err(io::Error::other("reopened staging store diverged from committed workspace/settings state"));
    }
    if actual.standing_approvals != 0 || st.standing_approvals_imported != 0 {
        return Err(io::Error::other("old standing approvals must never be imported"));
    }
    let expected_total = ws.projects_listed + ws.projects_forgotten;
    if actual.projects.len() != expected_total || ws.project_ids.len() != expected_total {
        return Err(io::Error::other(format!("project count mismatch: stored {}, report {expected_total}", actual.projects.len())));
    }
    for info in &actual.projects {
        if ws.project_ids.get(&info.folder) != Some(&info.id) {
            return Err(io::Error::other(format!("project id map mismatch for {}", info.folder.told())));
        }
    }
    if actual.recent_folders.len() != ws.recent_folders {
        return Err(io::Error::other(format!("recent folder count mismatch: stored {}, report {}", actual.recent_folders.len(), ws.recent_folders)));
    }
    if actual.tree_roots.len() != ws.tree_roots {
        return Err(io::Error::other(format!("tree root count mismatch: stored {}, report {}", actual.tree_roots.len(), ws.tree_roots)));
    }
    if actual.expanded_trees.len() != ws.expanded_trees {
        return Err(io::Error::other(format!("expanded tree count mismatch: stored {}, report {}", actual.expanded_trees.len(), ws.expanded_trees)));
    }
    if actual.memory_links.len() != st.memory_links {
        return Err(io::Error::other(format!("memory link count mismatch: stored {}, report {}", actual.memory_links.len(), st.memory_links)));
    }
    if actual.setup_seen != st.setup_seen {
        return Err(io::Error::other(format!("setup_seen mismatch: stored {}, report {}", actual.setup_seen, st.setup_seen)));
    }
    if actual.folders.get(&FolderKind::Main).and_then(Option::as_ref) != st.main_folder.as_ref() {
        return Err(io::Error::other("main folder mismatch between stored state and report"));
    }
    for (kind, place) in &st.folder_overrides {
        if actual.folders.get(kind).and_then(Option::as_ref) != Some(place) {
            return Err(io::Error::other(format!("folder override mismatch for {kind:?}")));
        }
    }
    Ok(())
}
