//! Converts v1's plain read values into v2's SQLite rows inside a staging store before publication.

mod docks;
mod jobs;
mod library;
pub mod machines;
#[cfg(test)]
mod machines_tests;
pub mod notes;
#[cfg(test)]
mod notes_tests;
pub mod plugins_services;
#[cfg(test)]
mod plugins_services_tests;
pub(super) mod recovery;
mod sessions;
pub mod settings;
#[cfg(test)]
mod settings_tests;
pub mod workspace;
#[cfg(test)]
mod workspace_tests;

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::sync::{Arc, Mutex};

use deckhand_core::harness;
use deckhand_core::memory;
use deckhand_core::model::place::Place;
use deckhand_core::policy::{self, Policy};
use deckhand_core::settings::{self as core_settings, Settings};
use deckhand_core::updates;
use deckhand_core::workspace::{self as core_workspace, ProjectInfo};
use deckhand_protocol::{caller::Caller, command::desk::FolderKind, id::ProjectId, policy::Policy as PolicyRules, settings::Setting};

use self::settings::{SettingsImportReport, ownership_digest, stage_account_roots, stage_folders, stage_settings_in_unit, verify_staged_endpoints};
use self::workspace::{StopReport, WorkspaceGate, WorkspaceImportReport, check_gate, stage_in_unit};
use crate::import_v1::switch::VerifiedStage;
use crate::io::store::DraftStore;

/// Combined outcome of staging v1 workspace/projects and settings into `<stage>/core.db`.
#[derive(Debug, Clone, PartialEq)]
pub enum WorkspaceSettingsOutcome {
    /// Import stopped before writing anything; the user must decide.
    Stopped(StopReport),
    /// Committed cleanly into `<stage>/core.db` and verified on reopen from disk.
    Imported(Box<WorkspaceSettingsReport>),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorkspaceSettingsReport {
    pub workspace: WorkspaceImportReport,
    pub settings: SettingsImportReport,
    pub jobs: jobs::Report,
    pub library: library::Report,
    pub sessions: sessions::Report,
    pub recovery: recovery::Report,
    pub machines: machines::MachinesImportReport,
    pub plugins_services: plugins_services::PluginsServicesReport,
}

impl WorkspaceSettingsReport {
    /// All filenames that the user-facing report must name across workspace and settings.
    pub fn all_names(&self) -> Vec<String> {
        let mut out = self.workspace.names.clone();
        for name in self.settings.names.iter().chain(&self.jobs.names).chain(&self.library.names).chain(&self.recovery.names).chain(&self.machines.names).chain(&self.plugins_services.names) {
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
/// - Never opens SQLite by destination pathname: composes once in a bounded pathless in-memory SQLite store,
///   seals `store.file` to an exclusively created owner-private nonce file inside the pinned stage directory,
///   reloads a disposable writable in-memory copy to verify the complete snapshot & report, writes/fsyncs/hashes
///   the immutable image, and installs it via strict native descriptor-relative `NOREPLACE` rename.
/// - Stops with ZERO writes to `stage` if `workspace.json` fails the gate, stage lies inside a v1 search root,
///   any source evidence drifted since decode, or any unit step refuses.
pub fn import_workspace_and_settings(stage: &VerifiedStage<'_>) -> io::Result<WorkspaceSettingsOutcome> {
    stage.revalidate_pristine(None)?;

    let places = stage.places();
    let v1 = stage.source();

    let aside_kept = match check_gate(places, v1) {
        WorkspaceGate::Stop(stop) => return Ok(WorkspaceSettingsOutcome::Stopped(stop)),
        WorkspaceGate::GoOn { aside_kept } => aside_kept,
    };

    stage.verify_private()?;
    stage.revalidate_pristine(None)?;

    let budget = stage.draft_budget();
    let max_image_bytes = budget / 2;
    if max_image_bytes < 4096 {
        return Err(io::Error::other("import budget too small for staged store and verification copy"));
    }

    // 1. Compose once inside a bounded pathless in-memory SQLite store (zero destination filesystem writes).
    let mut plugins_services = plugins_services::PluginsServicesReport::default();
    let prepared_mods = plugins_services::prepare_mods(stage.data_root(), v1, &mut plugins_services)?;
    plugins_services::inspect_services(v1, &mut plugins_services);

    let draft = Arc::new(Mutex::new(DraftStore::empty(max_image_bytes)));
    let mut core = notes::open_offline_draft(places, Arc::clone(&draft))?;
    let mut ws_report = WorkspaceImportReport::default();
    let mut st_report = SettingsImportReport::default();

    let mut jobs = jobs::Report::default();
    let mut sessions = sessions::Report::default();
    let mut library = library::Report::default();
    let mut machines = machines::MachinesImportReport::default();
    let mut accepted_mods = Vec::new();
    let unit = core
        .try_unit(|cx| {
            cx.lasts();
            // 0. Populate `Held::Account` offline (both lexical & resolved roots) before folders/projects/links.
            stage_account_roots(cx, places, v1, &mut st_report)?;
            // 1. Folders next so `Workspace::own` holds both `Held::Account` and `Held::Chats` before projects.
            stage_folders(cx, v1, &mut st_report)?;
            // 2. Workspace, projects, selected project, file-tree preferences, workspace-ids accounting.
            stage_in_unit(cx, v1, aside_kept, &mut ws_report)?;
            // 3. Settings, policy (zero approvals), memory prefs/links, update checks.
            stage_settings_in_unit(cx, v1, &mut st_report)?;
            jobs::stage(cx, v1, &mut st_report, &mut jobs)?;
            library::stage(cx, v1, &ws_report, &mut library)?;
            sessions::stage(cx, stage, &mut ws_report, &mut st_report, &mut sessions)?;
            machines::stage_in_unit(cx, v1, &mut machines)?;
            accepted_mods = plugins_services::stage_plugins_in_unit(cx, v1, &prepared_mods, &mut plugins_services)?;
            #[cfg(test)]
            maybe_inject_late_refusal(&ws_report)?;
            Ok(())
        })
        .map_err(|_| io::Error::other("offline core broke during workspace/settings import"))?;
    unit.map_err(|why| io::Error::other(format!("workspace/settings import unit refused: {why}")))?;

    core.check();
    let expected = Snapshot::capture(&core);
    drop(core);

    // 2. Create exclusive owner-private nonce file relative to the pinned stage descriptor, bind `store.file`
    //    to its inode metadata, and seal into a SQLite-owned bounded image without allocating a third copy.
    let mut draft = Arc::try_unwrap(draft).map_err(|_| io::Error::other("draft store still referenced"))?.into_inner().map_err(|_| io::Error::other("draft store lock poisoned"))?;
    let temp = stage.open_temp_db()?;
    let (image, expected_file) = draft.seal_into(temp.meta(), max_image_bytes).map_err(io::Error::other)?;
    if image.len().saturating_mul(2) > budget {
        return Err(io::Error::other("serialized store and verification copy exceed admitted import budget"));
    }
    drop(draft);

    // 3. Reload a disposable writable in-memory copy from `&image` to verify the complete snapshot & report
    //    (keeping `image` byte-for-byte immutable).
    let reload_budget = budget.saturating_sub(image.len());
    let reload_store = Arc::new(Mutex::new(DraftStore::from_image(&image, &expected_file, reload_budget).map_err(io::Error::other)?));
    let mut reopened = notes::open_offline_draft(places, Arc::clone(&reload_store))?;
    if reload_store.lock().map_err(|_| io::Error::other("reload store lock poisoned"))?.may_lack() {
        return Err(io::Error::other("serialized staging store failed file-identity verification"));
    }
    reopened
        .try_unit(|cx| {
            deckhand_core::sessions::offline_marks(cx);
            Ok(())
        })
        .map_err(|_| io::Error::other("offline marks failed"))?
        .map_err(|_| io::Error::other("offline marks refused"))?;
    reopened.check();
    let actual = Snapshot::capture(&reopened);
    verify_snapshot(&expected, &actual, &ws_report, &st_report)?;
    jobs.verify(&actual.jobs)?;
    library.verify(&actual)?;
    machines::verify_snapshot(&expected.machines, &actual.machines, &machines)?;
    plugins_services::verify_snapshot(&expected.plugins_services, &actual.plugins_services, &plugins_services)?;
    let desk = &actual.desk;
    if (desk.sessions.len(), desk.tabs.len(), desk.dormant.len(), desk.chats(), desk.current(), desk.pinned(), desk.held.len())
        != (sessions.sessions, sessions.tabs, sessions.tabs, sessions.chats, sessions.current, sessions.pinned, sessions.writer_holds)
    {
        return Err(io::Error::other("session count or writer fence mismatch"));
    }
    let mut staged_endpoints = actual.staged_endpoints();
    let (recovery, copies) = recovery::prepare(reopened.model(), v1, &mut staged_endpoints)?;
    verify_staged_endpoints(places, v1, &staged_endpoints)?;
    let final_ownership = ownership_digest(places, v1, &staged_endpoints)?;
    drop(reopened);
    drop(reload_store);

    // 3b. Write accepted, non-conflicting plugin packages and native setup-templates into `<stage>`
    //     only after all in-memory snapshot and endpoint verifications have passed.
    for idx in accepted_mods {
        let item = &prepared_mods[idx];
        if item.status == plugins_services::PluginPackageStatus::Staged {
            plugins_services::write_staged_plugin(stage, item)?;
        }
    }
    let _ = plugins_services::stage_setup_templates(stage, &ws_report.project_ids, &mut plugins_services)?;

    // 4. Write, fsync, hash-verify, recheck all invariants and staged endpoints, and install via strict native NOREPLACE rename.
    temp.install(&image, staged_endpoints, final_ownership, &copies)?;

    Ok(WorkspaceSettingsOutcome::Imported(Box::new(WorkspaceSettingsReport { workspace: ws_report, settings: st_report, jobs, recovery, library, sessions, machines, plugins_services })))
}

#[cfg(test)]
thread_local! {
    pub(super) static LATE_REFUSAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn maybe_inject_late_refusal(ws_report: &WorkspaceImportReport) -> Result<(), deckhand_protocol::error::Refusal> {
    if LATE_REFUSAL.replace(false) {
        assert!(ws_report.projects_listed > 0, "late refusal test must trigger after a verified project insertion");
        return Err(deckhand_protocol::error::Refusal::new(deckhand_protocol::error::ErrorCode::NoAccess, "injected late refusal after project insertion"));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
struct Snapshot {
    projects: Vec<ProjectInfo>,
    desk: deckhand_core::sessions::StoredDesk,
    docks: (Vec<(deckhand_protocol::id::DockId, core_workspace::Dock)>, Vec<deckhand_protocol::command::files::RecipeRow>),
    selected: Option<ProjectId>,
    recent_folders: Vec<String>,
    tree_roots: BTreeMap<Place, (Place, u64)>,
    expanded_trees: BTreeMap<Place, (Vec<String>, u64)>,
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
    jobs: deckhand_core::jobs::History,
    ledger: deckhand_core::ledger::Past,
    usage: deckhand_core::library::UsageHistory,
    choices: BTreeMap<(Option<ProjectId>, deckhand_protocol::text::HarnessId), harness::Choice>,
    machines: machines::MachinesSnapshot,
    plugins_services: plugins_services::PluginsServicesSnapshot,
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
            desk: deckhand_core::sessions::stored_desk(model),
            docks: core_workspace::stored_docks(model),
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
            jobs: deckhand_core::jobs::stored_history(model),
            ledger: deckhand_core::ledger::stored_past(model),
            usage: deckhand_core::library::stored_usage(model),
            choices: harness::stored_choices(model),
            machines: machines::capture_snapshot(model),
            plugins_services: plugins_services::capture_snapshot(model),
        }
    }

    /// Every accepted lexical path stored into the staged `core.db` (including implicit default folders).
    fn staged_endpoints(&self) -> Vec<String> {
        let mut out = BTreeSet::new();
        for place in self.folders.values().flatten() {
            out.insert(place.told().into_string());
        }
        for session in self.desk.sessions.values() {
            if let Some(at) = session.works_in() {
                out.insert(at.folder.told().into_string());
            }
        }
        out.extend(self.desk.history_and_expanded_paths().map(|place| place.told().into_string()));
        for tab in self.desk.dormant.values() {
            use deckhand_core::sessions::Dormant;
            match tab {
                Dormant::Agent { folder, directory, fork_from, .. } => {
                    out.extend(std::iter::once(folder).chain(directory).chain(fork_from).map(|place| place.told().into_string()));
                }
                Dormant::Shell { folder } => {
                    out.insert(folder.told().into_string());
                }
                Dormant::Document { path, .. } => {
                    out.insert(path.told().into_string());
                }
                _ => {}
            }
        }
        for (_, dock) in &self.docks.0 {
            out.insert(dock.folder.told().into_string());
            for item in &dock.resources {
                out.insert(item.source.as_str().to_owned());
            }
        }
        for recipe in &self.docks.1 {
            for item in &recipe.resources {
                out.insert(item.source.as_str().to_owned());
            }
        }
        for info in &self.projects {
            out.insert(info.folder.told().into_string());
        }
        for recent in &self.recent_folders {
            out.insert(recent.clone());
        }
        for (base, (folder, _)) in &self.tree_roots {
            out.insert(base.told().into_string());
            out.insert(folder.told().into_string());
        }
        for (root, (dirs, _)) in &self.expanded_trees {
            out.insert(root.told().into_string());
            for dir in dirs {
                if let Some(full) = root.inside(dir) {
                    out.insert(full.told().into_string());
                }
            }
        }
        for (a, b) in &self.memory_links {
            out.insert(a.told().into_string());
            out.insert(b.told().into_string());
        }
        out.into_iter().collect()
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
    if (actual.docks.0.len(), actual.docks.1.len()) != (ws.docks, ws.recipes) {
        return Err(io::Error::other("staged dock count mismatch"));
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
