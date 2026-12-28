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
use std::fs;
use std::io;
use std::path::Path;

use deckhand_core::harness;
use deckhand_core::memory;
use deckhand_core::model::place::Place;
use deckhand_core::policy::{self, Policy};
use deckhand_core::settings::{self as core_settings, Settings};
use deckhand_core::updates;
use deckhand_core::workspace::{self as core_workspace, ProjectInfo};
use deckhand_protocol::{caller::Caller, command::desk::FolderKind, id::ProjectId, policy::Policy as PolicyRules, settings::Setting};

use self::settings::{SettingsImportReport, stage_folders, stage_settings_in_unit};
use self::workspace::{StopReport, WorkspaceGate, WorkspaceImportReport, check_gate, stage_in_unit};
use crate::import_v1::backup::check_private;
use crate::import_v1::read::V1;
use crate::import_v1::{Places, safe};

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
/// memory preferences/links, and `update.json` `checks` into `<stage>/core.db`.
///
/// Hard guarantees:
/// - Refuses paths outside the test temporary folder in test/debug builds (`safe()`).
/// - Stops with ZERO writes to `stage` if `workspace.json` fails the §4.4 gate.
/// - Checks destination privacy against every resolved v1 search root before creating `stage`.
/// - Runs all mutations inside one atomic `Core::try_unit` (zero partial writes on refusal).
/// - Verifies `core.check()`, drops `Core`, reopens `<stage>/core.db`, and verifies on-disk counts & values.
pub fn import_workspace_and_settings(places: &Places, v1: &V1, stage: &Path) -> io::Result<WorkspaceSettingsOutcome> {
    safe(stage);
    safe(&places.folders.data);

    let aside_kept = match check_gate(places, v1) {
        WorkspaceGate::Stop(stop) => return Ok(WorkspaceSettingsOutcome::Stopped(stop)),
        WorkspaceGate::GoOn { aside_kept } => aside_kept,
    };

    // Decided #10: verify stage, v2, backups, and every v2.kept-* lie outside every resolved v1 search root.
    check_private(places, v1, &[stage])?;
    fs::create_dir_all(stage)?;

    let stage_db = stage.join("core.db");
    let mut core = notes::open_offline(places, stage_db.clone())?;
    let mut ws_report = WorkspaceImportReport::default();
    let mut st_report = SettingsImportReport::default();

    let unit = core
        .try_unit(|cx| {
            cx.lasts();
            // 1. Folders first so `Workspace::own` holds `Held::Chats` before projects are staged.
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

    // Reopen from disk and verify every committed row survived intact.
    let reopened = notes::open_offline(places, stage_db)?;
    reopened.check();
    let actual = Snapshot::capture(&reopened);
    verify_snapshot(&expected, &actual, &ws_report, &st_report)?;
    drop(reopened);

    Ok(WorkspaceSettingsOutcome::Imported(Box::new(WorkspaceSettingsReport { workspace: ws_report, settings: st_report })))
}

#[derive(Debug, PartialEq)]
struct Snapshot {
    projects: Vec<ProjectInfo>,
    selected: Option<ProjectId>,
    recent_count: usize,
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
        let recent = core_workspace::recent_folders(&see);

        let folders = [FolderKind::Main, FolderKind::Jobs, FolderKind::Memory, FolderKind::Atlas, FolderKind::Chats].into_iter().map(|kind| (kind, harness::folder(model, kind))).collect();

        let _ = (&model[Settings], &model[Policy]);
        Self {
            projects: core_workspace::stored_projects(model),
            selected: core_workspace::selected(model, &who),
            recent_count: recent.len(),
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
    if actual.memory_links.len() != st.memory_links {
        return Err(io::Error::other(format!("memory link count mismatch: stored {}, report {}", actual.memory_links.len(), st.memory_links)));
    }
    Ok(())
}
