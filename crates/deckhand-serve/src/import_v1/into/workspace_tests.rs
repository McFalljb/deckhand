use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use deckhand_core::harness;
use deckhand_core::memory;
use deckhand_core::model::place::Place;
use deckhand_core::policy;
use deckhand_core::settings::Settings;
use deckhand_core::updates;
use deckhand_core::workspace;
use deckhand_os::places::Folders;
use deckhand_protocol::{
    caller::Caller,
    command::desk::FolderKind,
    id::ProjectId,
    settings::{CloseRule, NoticeSound, NotifyWhen},
    text::HarnessId,
};
use serde_json::{Value, json};

use super::notes::open_offline;
use super::settings::UpdateChecksOutcome;
use super::{LATE_REFUSAL, Snapshot, WorkspaceSettingsOutcome, import_workspace_and_settings, verify_snapshot};
use crate::import_v1::look::{self, Process, Processes};
use crate::import_v1::{Places, VerifiedStage, publish, read, stop, switch};
use crate::io::store::Store;
use deckhand_core::engine::io::Storage;

type TreeImage = BTreeMap<PathBuf, (u32, u64, u64, i64, i64, Vec<u8>)>;

struct ChmodRestore(Vec<(PathBuf, u32)>);
impl Drop for ChmodRestore {
    fn drop(&mut self) {
        for (p, mode) in &self.0 {
            let _ = fs::set_permissions(p, fs::Permissions::from_mode(*mode));
        }
    }
}

#[derive(Default)]
struct QuietWorld;
impl Processes for QuietWorld {
    fn user(&self) -> u32 {
        42
    }
    fn list(&mut self, _folders: &Folders) -> io::Result<Vec<Process>> {
        Ok(vec![])
    }
    fn answers(&mut self, _socket: &Path) -> io::Result<bool> {
        Ok(false)
    }
}
impl stop::Control for QuietWorld {
    fn current(&mut self, _pid: i32) -> io::Result<Option<(look::Identity, i32)>> {
        Ok(None)
    }
    fn signal(&mut self, _who: &look::Identity, _request: stop::Request) -> io::Result<()> {
        Ok(())
    }
    fn wait(&mut self, _who: &look::Identity, _within: std::time::Duration) -> io::Result<()> {
        Ok(())
    }
    fn available(&self, _path: &Path) -> io::Result<u64> {
        Ok(1 << 30)
    }
}

pub(super) fn make_fixture(dir: &Path, variant: Option<&str>) -> Value {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/import-v1/make.py");
    let mut cmd = Command::new("python3");
    cmd.env("HOME", dir).arg("-B").arg(&script).arg(dir);
    if let Some(v) = variant {
        cmd.arg("--variant").arg(v);
    }
    let out = cmd.output().expect("run make.py");
    assert!(out.status.success(), "make.py failed: {}", String::from_utf8_lossy(&out.stderr));
    let expected = fs::read_to_string(dir.join("expected.json")).expect("read expected.json");
    serde_json::from_str(&expected).expect("parse expected.json")
}

pub(super) fn make_each(dir: &Path, variants: &[&str]) {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/import-v1/make.py");
    let mut cmd = Command::new("python3");
    cmd.env("HOME", dir).arg("-B").arg(&script).arg(dir).arg("--each").args(variants);
    let out = cmd.output().expect("run make.py --each");
    assert!(out.status.success(), "make.py --each failed: {}", String::from_utf8_lossy(&out.stderr));
}

pub(super) fn places_pair(root: &Path) -> [Places; 2] {
    let scratch = root.join("scratch");
    fs::create_dir_all(&scratch).unwrap();
    let data = root.join("data");
    let old = root.join("old-data");
    [Places::new(&root.join("home"), Folders { run: data.join("run"), data }, vec![], &scratch), Places::new(&root.join("home"), Folders { run: old.join("run"), data: old }, vec![], &scratch)]
}

pub(super) fn write_workspace_pair(root: &Path, ws: Value, update: Option<&str>) -> [Places; 2] {
    fs::create_dir_all(root.join("home")).unwrap();
    fs::create_dir_all(root.join("data")).unwrap();
    fs::write(root.join("data/workspace.json"), ws.to_string()).unwrap();
    if let Some(up) = update {
        fs::write(root.join("data/update.json"), up).unwrap();
    }
    places_pair(root)
}

/// Synthetic fixture factory routing through the exact same `VerifiedStage` verifier as `Switch::verified_stage`.
pub(super) fn make_stage<'a>(places: &'a [Places; 2], v1: &'a read::V1, generation: u64) -> io::Result<VerifiedStage<'a>> {
    let name = format!("v2.partial-{generation}");
    let dir = places[0].folders.data.join(&name);
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    let meta = dir.symlink_metadata()?;
    VerifiedStage::for_test(places, 0, v1, &name, (meta.dev(), meta.ino()))
}

fn snapshot_tree(root: &Path, exclude_name: Option<&str>) -> TreeImage {
    fn walk(dir: &Path, exclude_name: Option<&str>, is_top: bool, out: &mut TreeImage) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for p in paths {
            if is_top && exclude_name.is_some_and(|ex| p.file_name().is_some_and(|n| n == ex)) {
                continue;
            }
            let Ok(meta) = p.symlink_metadata() else { continue };
            if meta.is_symlink() {
                let target = fs::read_link(&p).map(|t| t.to_string_lossy().into_owned().into_bytes()).unwrap_or_default();
                out.insert(p, (meta.mode(), meta.dev(), meta.ino(), meta.mtime(), meta.mtime_nsec(), target));
            } else if meta.is_dir() {
                out.insert(p.clone(), (meta.mode(), meta.dev(), meta.ino(), meta.mtime(), meta.mtime_nsec(), vec![]));
                walk(&p, exclude_name, false, out);
            } else if meta.is_file() {
                let bytes = fs::read(&p).unwrap_or_default();
                out.insert(p, (meta.mode(), meta.dev(), meta.ino(), meta.mtime(), meta.mtime_nsec(), bytes));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, exclude_name, true, &mut out);
    out
}

fn assert_tree_untouched(before: &TreeImage, after: &TreeImage, label: &str) {
    assert_eq!(before.len(), after.len(), "{label}: file count changed");
    for (path, was) in before {
        assert_eq!(after.get(path), Some(was), "{label}: {} changed", path.display());
    }
}

#[test]
fn whole_fixture_imports_projects_and_settings_preserves_counts_ids_and_leaves_v1_untouched() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let says = make_fixture(&root, None);
    let expected = &says["expected"];
    let places = places_pair(&root);

    let before_data = snapshot_tree(&root.join("data"), Some("v2.partial-1"));
    let before_home = snapshot_tree(&root.join("home"), None);

    let v1 = read::read(&places[0]);
    let stage = make_stage(&places, &v1, 1).expect("verified stage");
    let outcome = import_workspace_and_settings(&stage).expect("stage import");
    let WorkspaceSettingsOutcome::Imported(report) = outcome else {
        panic!("expected whole fixture to import cleanly");
    };

    // Every v1 file and directory stays byte-, mode-, and mtime-identical.
    assert_tree_untouched(&before_data, &snapshot_tree(&root.join("data"), Some("v2.partial-1")), "data");
    assert_tree_untouched(&before_home, &snapshot_tree(&root.join("home"), None), "home");

    let journals = expected["recovery"].as_object().unwrap();
    assert_eq!(report.recovery.copies, journals.len());
    let mut copies = BTreeMap::new();
    for entry in fs::read_dir(stage.path().join("recovery")).unwrap() {
        let path = entry.unwrap().path();
        assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o600);
        let raw = fs::read_to_string(path).unwrap();
        let (head, text) = raw.split_once('\n').unwrap();
        let header: Value = serde_json::from_str(head).unwrap();
        assert_eq!(header["hash"], look::digest(text.as_bytes()));
        copies.insert(text.to_owned(), header["path"].clone());
    }
    assert_eq!(copies.len(), journals.len());
    for expected in journals.values() {
        assert_eq!(copies[expected["text"].as_str().unwrap()], expected["path"]);
    }

    // Verify exact project preservation counts & deterministic IDs.
    let expected_projects: Vec<&str> = expected["projects"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    let expected_names = expected["names"].as_object().unwrap();
    let expected_hidden: Vec<&str> = expected["hidden"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert_eq!(report.workspace.projects_listed, expected_projects.len());
    assert_eq!(report.workspace.projects_forgotten, 0);
    assert_eq!(report.workspace.projects_named, expected_names.len());
    assert_eq!(report.workspace.projects_hidden, expected_hidden.len());
    assert_eq!(report.workspace.source_workspace_ids.len(), expected["workspace_ids"].as_object().unwrap().len());
    assert_eq!(report.settings.standing_approvals_imported, 0);
    assert_eq!(report.settings.update_checks, UpdateChecksOutcome::Imported(false));
    assert_eq!(report.settings.memory_enabled, Some(true));
    assert_eq!(report.settings.memory_retention_days, Some(90));
    assert_eq!(report.settings.memory_links, 1);

    // Deferred items are explicitly enumerated rather than silently dropped.
    assert_eq!(report.sessions.pinned, 3);
    assert!(report.sessions.current.is_some());
    assert_eq!((report.sessions.sessions, report.sessions.tabs, report.sessions.chats), (10, 25, 5));
    assert_eq!((report.workspace.docks, report.workspace.recipes), (1, 1));
    assert!(report.settings.deferred.iter().any(|d| d.contains("agent_name")));
    assert_eq!((report.jobs.jobs, report.jobs.runs, report.jobs.retired), (5, 6, 2));

    // Verify ordinary `Store::at` accepts the sealed image with `may_lack == false` (copied-store detection intact).
    let stage_db = stage.path().join("core.db");
    let mut direct_store = Store::at(stage_db.clone());
    let loaded = direct_store.load().expect("ordinary Store::at load");
    assert!(!loaded.may_lack, "installed core.db must match its sealed temp inode");
    drop(direct_store);

    // Reopen committed SQLite store and verify every staged value directly from disk.
    let reopened = open_offline(&places[0], stage_db).unwrap();
    assert_eq!(report.library.choices, expected["project_harnesses"].as_array().unwrap().len());
    assert_eq!(report.library.held["agent profile rewrite awaiting cutover"], "instructions/agents");
    for (key, prefix) in [("tool_choices", "choice["), ("overlays", "overlay:"), ("instruction_plans", "instruction["), ("adoptions", "adoption:"), ("pending", "pending:"), ("rejected", "rejected:")]
    {
        assert_eq!(report.library.held.keys().filter(|item| item.starts_with(prefix)).count(), expected[key].as_array().unwrap().len(), "{key}");
    }
    assert_eq!(report.library.seen as u64, expected["skill_uses_seen"].as_u64().unwrap());
    assert_eq!(report.library.changes as u64, expected["ledger_changes"].as_u64().unwrap());
    assert_eq!(report.machines.imported.len(), expected["machines"].as_object().unwrap().len());
    assert_eq!(report.plugins_services.plugins_imported.len(), expected["plugins"].as_object().unwrap().len());
    let runnable_services = expected["services"].as_object().unwrap().values().filter(|s| s["runs_here"].as_bool() == Some(true)).count();
    assert_eq!(report.plugins_services.services_awaiting_approval.len(), runnable_services);
    assert!(report.plugins_services.held.contains_key("service:later"));
    assert_eq!(report.plugins_services.templates_staged, expected["templates"].as_array().unwrap().len());
    assert!(stage.path().join("setup-templates.json").is_file());
    let machines_snap = super::machines::capture_snapshot(reopened.model());
    assert_eq!((machines_snap.awaiting.len(), machines_snap.paired_count, machines_snap.authorized_peers_count), (report.machines.imported.len(), 0, 0));
    let plugins_snap = super::plugins_services::capture_snapshot(reopened.model());
    assert_eq!(plugins_snap.unapproved_plugins.len(), report.plugins_services.plugins_imported.len());
    assert_eq!((plugins_snap.approved_plugins_count, plugins_snap.approved_services_count), (0, 0));
    use deckhand_core::sessions::{Dormant, stored_desk};
    let desk = stored_desk(reopened.model());
    assert!(desk.tabs.values().all(|tab| tab.agent.is_none() && tab.child.is_none()));
    assert!(desk.dormant.values().any(|tab| matches!(tab, Dormant::Browser { address } if address.told() == "https://example.com/docs")));
    assert!(desk.dormant.values().any(|tab| matches!(tab, Dormant::Agent { fork_from: Some(_), .. })));
    let docks = workspace::stored_docks(reopened.model());
    assert_eq!(docks.0[0].1.resources.len(), 4);
    assert_eq!(docks.0[0].1.identity(), None);
    let jobs = deckhand_core::jobs::stored_history(reopened.model());
    assert!(!jobs.rules.paused);
    assert_eq!(jobs.rules.offered.len(), 2);
    assert_eq!(jobs.rules.limits.day_usd, 10.0);
    assert_eq!(jobs.spending.values().map(|c| c.usd.unwrap()).sum::<f64>(), expected["spent"].as_f64().unwrap());
    let harbor = &jobs.jobs[&deckhand_protocol::id::JobId::named("harbor-report").unwrap()];
    assert!(harbor.handoff_open.contains_key("example-web"));
    assert!(harbor.script_baselines.contains_key("tides"));
    assert!(jobs.runs.values().all(|r| !r.runs() && !r.waits() && r.owes.is_empty()));
    let stored = workspace::stored_projects(reopened.model());
    assert_eq!(stored.len(), expected_projects.len());
    for (idx, path) in expected_projects.iter().enumerate() {
        let place = Place::new(path).unwrap();
        let expected_id = ProjectId::here((idx + 1) as u64);
        assert_eq!(report.workspace.project_ids.get(&place), Some(&expected_id));
        assert!(reopened.model().engine.has_given(expected_id));
        let info = stored.iter().find(|p| p.id == expected_id).expect("stored project");
        assert_eq!(info.folder, place);
        assert_eq!(info.hidden, expected_hidden.contains(path));
        if let Some(want_name) = expected_names.get(*path) {
            assert_eq!(info.name.as_ref().map(|l| l.as_str()), Some(want_name.as_str().unwrap()));
        } else {
            assert_eq!(info.name, None);
        }
    }

    // Verify folders, settings, close rules, policy, memory, and update checks on reopened store.
    assert_eq!(harness::folder(reopened.model(), FolderKind::Main), Some(Place::new(expected["main_folder"].as_str().unwrap()).unwrap()));
    assert_eq!(harness::folder(reopened.model(), FolderKind::Jobs), Some(Place::new(expected["settings"]["folders"]["jobs"].as_str().unwrap()).unwrap()));
    assert!(!updates::checks_enabled(reopened.model()));
    let st = &reopened.model()[Settings];
    assert_eq!(st.colours(), ("warm", false));
    assert!(st.keeps_sessions());
    assert_eq!(st.asks_to_close(deckhand_protocol::settings::TabKind::Shell, None), CloseRule::Always);
    let finished = st.notifies(deckhand_protocol::command::desk::NoticeKind::Finished);
    assert!(!finished.bell);
    assert_eq!(finished.sound, NoticeSound::Tink);
    let waiting = st.notifies(deckhand_protocol::command::desk::NoticeKind::Waiting);
    assert_eq!(waiting.system, NotifyWhen::Always);

    let policies = policy::stored_policies(reopened.model());
    assert!(policies.approvals.is_empty());
    assert_eq!(policies.everywhere.roles[&deckhand_protocol::caller::AgentRole::Atlas].acts[&deckhand_protocol::policy::Act::CloseTab], deckhand_protocol::policy::Decision::Allow);

    let links = memory::linked_pairs(reopened.model());
    assert_eq!(links.len(), 1);
    let _ = HarnessId::new("pi");
}

#[test]
fn switch_owned_verified_stage_end_to_end_and_security_barriers() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();

    // 1. Real Switch -> verified_stage -> import_workspace_and_settings -> publish succeeds cleanly.
    {
        let dir = root.join("e2e");
        let proj = dir.join("home/work/harbor");
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [{"cwd": proj, "name": "Harbor", "added": true}], "settings": {"theme": "warm"}}), None);
        let mut world = QuietWorld;
        let report = look::check(&places, &mut world).unwrap();
        let sw = stop::stop(&places, &report, 1 << 20, &mut world).unwrap();
        let verified = sw.verified_stage().expect("switch mints verified stage");
        let WorkspaceSettingsOutcome::Imported(res) = import_workspace_and_settings(&verified).unwrap() else {
            panic!("expected import");
        };
        assert_eq!(res.workspace.projects_listed, 1);
        drop(verified);
        publish::publish(sw).expect("publish verified stage");

        let live_db = places[0].folders.data.join("v2/core.db");
        let reopened = open_offline(&places[0], live_db.clone()).unwrap();
        assert_eq!(workspace::stored_projects(reopened.model()).len(), 1);
        drop(reopened);

        // 2. Generation 2: stage symlink aliasing the published inactive live v2/ (real SQLite DB!)
        //    refuses BEFORE opening SQLite, leaving live v2/core.db byte-for-byte unchanged.
        let live_v2 = places[0].folders.data.join("v2");
        let live_before = fs::read(&live_db).unwrap();
        let report2 = look::check(&places, &mut world).unwrap();
        let sw2 = stop::stop(&places, &report2, 1 << 20, &mut world).unwrap();
        let stage_path = sw2.stage();
        fs::remove_dir(&stage_path).unwrap();
        symlink(&live_v2, &stage_path).unwrap();

        let err = sw2.verified_stage().err().expect("symlink to live v2 must be refused by Switch::verified_stage");
        assert!(err.to_string().contains("real directory"), "unexpected error: {err}");
        assert_eq!(fs::read(&live_db).unwrap(), live_before, "live v2/core.db must remain byte-for-byte untouched");
    }

    // 3. Swapping stage inode OR mutating workspace.json between verified_stage() and import_workspace_and_settings()
    //    aborts via identity revalidation before writing anything.
    {
        let dir = root.join("swap_stage");
        let proj = dir.join("home/work/harbor");
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [{"cwd": proj, "name": "Harbor", "added": true}], "settings": {}}), None);
        let mut world = QuietWorld;
        let report = look::check(&places, &mut world).unwrap();
        let sw = stop::stop(&places, &report, 1 << 20, &mut world).unwrap();
        let verified = sw.verified_stage().unwrap();

        // Replace stage directory with a different directory inode.
        let stage_path = sw.stage();
        fs::remove_dir(&stage_path).unwrap();
        fs::DirBuilder::new().mode(0o700).create(&stage_path).unwrap();
        let err = import_workspace_and_settings(&verified).expect_err("swapped stage inode must fail revalidation");
        assert!(err.to_string().contains("stage directory identity changed"), "unexpected error: {err}");
        assert!(!stage_path.join("core.db").exists());
    }
    {
        let dir = root.join("source_changed");
        let proj = dir.join("home/work/harbor");
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [{"cwd": proj, "name": "Harbor", "added": true}], "settings": {}}), None);
        let v1 = read::read(&places[0]);
        let verified = make_stage(&places, &v1, 1).unwrap();
        // Mutate workspace.json after verification.
        fs::write(places[0].folders.data.join("workspace.json"), json!({"v": 1, "projects": [], "settings": {}}).to_string()).unwrap();
        let err = import_workspace_and_settings(&verified).expect_err("mutated workspace.json must fail source identity check");
        assert!(err.to_string().contains("v1 source files changed"), "unexpected error: {err}");
        assert!(!verified.path().join("core.db").exists());
    }

    // 4. Hardlinked core.db or core.db-wal inside stage is refused BEFORE opening SQLite, leaving target untouched.
    {
        let dir = root.join("hardlink_db");
        let proj = dir.join("home/work/harbor");
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [{"cwd": proj, "name": "Harbor", "added": true}], "settings": {}}), None);
        let v1 = read::read(&places[0]);
        let external = dir.join("external.db");
        fs::write(&external, b"do-not-touch-hardlink").unwrap();

        let stage1 = make_stage(&places, &v1, 1).unwrap();
        fs::hard_link(&external, stage1.path().join("core.db")).unwrap();
        let err = import_workspace_and_settings(&stage1).expect_err("hardlinked core.db must refuse");
        assert!(err.to_string().contains("hardlinked"), "unexpected error: {err}");
        assert_eq!(fs::read(&external).unwrap(), b"do-not-touch-hardlink");

        let stage2 = make_stage(&places, &v1, 2).unwrap();
        fs::hard_link(&external, stage2.path().join("core.db-wal")).unwrap();
        let err = import_workspace_and_settings(&stage2).expect_err("hardlinked core.db-wal must refuse");
        assert!(err.to_string().contains("hardlinked"), "unexpected error: {err}");
        assert_eq!(fs::read(&external).unwrap(), b"do-not-touch-hardlink");
    }

    // 5. Populated stage (including retry with projects/settings AND pre-existing standing approvals) refuses
    //    BEFORE opening SQLite, leaving core.db byte-for-byte unchanged and creating zero sidecars.
    {
        let dir = root.join("populated_stage");
        let proj = dir.join("home/work/harbor");
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [{"cwd": proj, "name": "Harbor", "added": true}], "settings": {"theme": "warm"}}), None);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let WorkspaceSettingsOutcome::Imported(_) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("first stage should succeed");
        };

        // Inject a standing approval row into the populated DB to verify approval-tainted stages also refuse untouched.
        let stage_db = stage.path().join("core.db");
        let conn = rusqlite::Connection::open(&stage_db).unwrap();
        conn.execute("INSERT INTO rows (\"table\", key, row) VALUES (?1, ?2, ?3)", ("approvals", "\"legacy\"", "{\"act\":\"delete\"}")).unwrap();
        drop(conn);

        let before_entries: Vec<_> = {
            let mut v: Vec<_> = fs::read_dir(stage.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
            v.sort();
            v
        };
        let db_before = fs::read(&stage_db).unwrap();

        // Retry with different settings on the same populated stage must refuse BEFORE opening SQLite.
        let err = import_workspace_and_settings(&stage).expect_err("populated stage retry must refuse");
        assert!(err.to_string().contains("not pristine"), "unexpected error: {err}");
        assert_eq!(fs::read(&stage_db).unwrap(), db_before, "populated stage refusal must leave core.db byte-for-byte unchanged");
        let after_entries: Vec<_> = {
            let mut v: Vec<_> = fs::read_dir(stage.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
            v.sort();
            v
        };
        assert_eq!(after_entries, before_entries, "refusal must create zero sidecars");

        // Fresh VerifiedStage::for_test on the populated dir also refuses immediately.
        let meta = stage.path().symlink_metadata().unwrap();
        let err = VerifiedStage::for_test(&places, 0, &v1, "v2.partial-1", (meta.dev(), meta.ino())).err().expect("for_test on populated stage must refuse");
        assert!(err.to_string().contains("not pristine"), "unexpected error: {err}");
        assert_eq!(fs::read(&stage_db).unwrap(), db_before);
    }

    // 6. Private destination refusal: when v1's configured memory search root covers <data>,
    //    <data>/v2.partial-* is refused before creating core.db.
    {
        let dir = root.join("private_search_root");
        let proj = dir.join("home/work/harbor");
        let places = write_workspace_pair(
            &dir,
            json!({
                "v": 1,
                "projects": [{"cwd": proj, "name": "Harbor", "added": true}],
                "settings": {"folders": {"memory": dir.join("data")}}
            }),
            None,
        );
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let err = import_workspace_and_settings(&stage).expect_err("stage inside v1 memory search root must refuse");
        assert!(err.to_string().contains("v1 searches a private destination"), "unexpected error: {err}");
        assert!(!stage.path().join("core.db").exists());
    }

    // 7. Early & late unit refusal rollback:
    //    (a) bad home_dir refuses in stage_folders leaving ZERO files in stage;
    //    (b) injected late refusal AFTER a verified project insertion leaves ZERO files in stage!
    for (case, bad_home) in [("secret_home", root.join("bad_home_secret/home/.ssh")), ("account_home", root.join("bad_home_acct/home/.claude-work"))] {
        let dir = root.join(format!("bad_home_{case}"));
        let proj = dir.join("home/work/harbor");
        let places = write_workspace_pair(
            &dir,
            json!({
                "v": 1,
                "projects": [{"cwd": proj, "name": "Harbor", "added": true}],
                "settings": {
                    "home_dir": bad_home,
                    "claude_accounts": [{"dir": root.join("bad_home_acct/home/.claude-work"), "label": "work", "added": true}]
                }
            }),
            None,
        );
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let err = import_workspace_and_settings(&stage).expect_err("bad home_dir must refuse");
        assert!(err.to_string().contains("credential") || err.to_string().contains("account"), "{case}: unexpected error: {err}");
        assert!(fs::read_dir(stage.path()).unwrap().next().is_none(), "{case}: refused unit must leave stage completely empty");
    }
    {
        let dir = root.join("late_refusal_after_project");
        let proj = dir.join("home/work/harbor");
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [{"cwd": proj, "name": "Harbor", "added": true}], "settings": {"theme": "warm"}}), None);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        LATE_REFUSAL.set(true);
        let err = import_workspace_and_settings(&stage).expect_err("late refusal after project insertion must fail");
        assert!(err.to_string().contains("injected late refusal"), "unexpected error: {err}");
        assert!(fs::read_dir(stage.path()).unwrap().next().is_none(), "late refusal after project insertion must leave zero files in stage");
    }
}

#[test]
fn deterministic_ids_forgotten_precedence_ordinary_names_and_account_barriers() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let main = root.join("home/deckhand");
    let chats = main.join("chats");
    let p_alpha = root.join("home/work/alpha");
    let p_tokens = root.join("home/work/tokens");
    let p_secrets = root.join("home/work/secrets");
    let p_creds = root.join("home/work/credentials");
    let p_beta = root.join("home/work/beta");
    let p_unnamed = root.join("home/work/unnamed");
    let p_gone = root.join("home/work/gone");
    let p_gone_str = root.join("home/work/gone_string_only");
    let p_secret = root.join("home/.ssh/keys");
    let custom_claude = root.join("home/.claude-work");
    let custom_codex = root.join("home/.codex-work");
    let default_claude = root.join("home/.claude");
    let default_pi = root.join("home/.pi/agent");
    let agy_profile = root.join("data/antigravity/profiles/work");
    let agy_custom = root.join("home/custom-agy-account");
    let agy_removed = root.join("home/removed-agy-account");

    let ws = json!({
        "v": 1,
        "projects": [
            {"cwd": p_alpha, "name": "  Alpha  ", "added": true},
            {"cwd": p_alpha, "name": "Duplicate"},
            {"cwd": p_tokens, "name": "Tokens", "added": true},
            {"cwd": p_secrets, "name": "Secrets", "added": true},
            {"cwd": p_creds, "name": "Creds", "added": true},
            {"cwd": p_beta, "name": "Beta Current", "added": false},
            {"cwd": p_unnamed, "name": "", "added": false},
            {"cwd": chats, "name": "Not A Project", "added": true},
            {"cwd": p_secret, "name": "Secret", "added": true},
            {"cwd": custom_claude, "name": "ClaudeWork", "added": true},
            {"cwd": custom_codex, "name": "CodexWork", "added": true},
            {"cwd": default_claude, "name": "DefaultClaude", "added": true},
            {"cwd": default_pi, "name": "DefaultPi", "added": true},
            {"cwd": agy_profile, "name": "AgyProfile", "added": true},
            {"cwd": agy_custom, "name": "AgyCustom", "added": true},
            {"cwd": agy_removed, "name": "AgyRemoved", "added": true}
        ],
        "selected_project": p_alpha,
        "sidebar": {
            "hidden_projects": [p_alpha, p_beta, p_gone_str, root.join("home/work/unlisted")]
        },
        "files": {
            "recent_folders": [custom_claude, default_claude, agy_custom],
            "checkouts": [{"base": p_tokens, "path": custom_codex}],
            "expanded": [
                {"root": p_tokens, "dirs": ["src/tokens", "src/secrets", "src/credentials"]},
                {"root": custom_claude, "dirs": ["sub"]}
            ]
        },
        "settings": {
            "home_dir": main,
            "claude_accounts": [{"dir": custom_claude, "label": "work", "added": true}],
            "codex_accounts": [{"dir": custom_codex, "label": "work", "added": true}],
            "forgotten_projects": [
                {"cwd": p_beta, "name": "Beta Old Forgotten", "added": true},
                {"cwd": p_unnamed, "name": "Fallback Forgotten", "added": false},
                {"cwd": p_gone, "name": "Gone Only", "added": false},
                p_gone_str
            ],
            "memory_project_links": [
                {"a": p_tokens, "b": p_secrets},
                {"a": p_tokens, "b": custom_claude},
                {"a": p_tokens, "b": agy_custom}
            ]
        }
    });
    let places = write_workspace_pair(&root, ws, None);
    fs::create_dir_all(root.join("data/antigravity")).unwrap();
    fs::write(
        root.join("data/antigravity/accounts.json"),
        json!({
            "accounts": [{"name": "custom", "method": "oauth-personal", "dir": agy_custom}],
            "removedDirs": [agy_removed]
        })
        .to_string(),
    )
    .unwrap();
    let v1 = read::read(&places[0]);

    let stage1 = make_stage(&places, &v1, 1).unwrap();
    let stage2 = make_stage(&places, &v1, 2).unwrap();
    let WorkspaceSettingsOutcome::Imported(r1) = import_workspace_and_settings(&stage1).unwrap() else {
        panic!("expected import");
    };
    let WorkspaceSettingsOutcome::Imported(r2) = import_workspace_and_settings(&stage2).unwrap() else {
        panic!("expected import");
    };

    // Deterministic fresh IDs across repeated conversions.
    assert_eq!(r1.workspace.project_ids, r2.workspace.project_ids);
    // alpha + tokens + secrets + credentials = 4 listed; beta + unnamed + gone + gone_str = 4 forgotten.
    assert_eq!(r1.workspace.projects_listed, 4);
    assert_eq!(r1.workspace.projects_forgotten, 4);
    // alpha + beta (forgotten!) + gone_str (string-only forgotten!) = 3 hidden.
    assert_eq!(r1.workspace.projects_hidden, 3);
    assert_eq!(r1.workspace.selected_project, r1.workspace.project_ids.get(&Place::new(p_alpha.to_str().unwrap()).unwrap()).copied());
    assert_eq!(r1.workspace.recent_folders, 0, "all account roots refused from recent_folders");
    assert_eq!(r1.workspace.tree_roots, 0, "account root refused from checkouts");
    assert_eq!(r1.workspace.expanded_trees, 1, "only p_tokens expanded tree accepted; custom_claude refused");
    assert_eq!(r1.settings.memory_links, 1, "tokens<->secrets accepted; custom_claude & agy_custom refused");

    // Chats, secret path, duplicate, unmatched hidden, and all harness account roots refused & reported.
    assert!(r1.workspace.skipped.iter().any(|s| s.what.contains("chats")));
    assert!(r1.workspace.skipped.iter().any(|s| s.what.contains(".ssh")));
    assert!(r1.workspace.skipped.iter().any(|s| s.what.contains(".claude-work")));
    assert!(r1.workspace.skipped.iter().any(|s| s.what.contains(".codex-work")));
    assert!(r1.workspace.skipped.iter().any(|s| s.what.contains("antigravity/profiles/work")));
    assert!(r1.workspace.skipped.iter().any(|s| s.what.contains("custom-agy-account")));
    assert!(r1.workspace.skipped.iter().any(|s| s.what.contains("removed-agy-account")));
    assert!(r1.workspace.skipped.iter().any(|s| s.why.contains("duplicate")));
    assert!(r1.workspace.skipped.iter().any(|s| s.what.contains("unlisted")));

    // Verify reopened rows: listed non-empty name wins ("Beta Current"), empty listed falls back ("Fallback Forgotten"),
    // forgotten projects preserve hidden=true, and ordinary dirs (src/tokens, src/secrets, src/credentials) survive.
    let reopened = open_offline(&places[0], stage1.path().join("core.db")).unwrap();
    let stored = workspace::stored_projects(reopened.model());
    let alpha = stored.iter().find(|p| p.folder == Place::new(p_alpha.to_str().unwrap()).unwrap()).unwrap();
    assert_eq!(alpha.name.as_ref().map(|l| l.as_str()), Some("Alpha"));
    assert!(alpha.by_hand && alpha.hidden && !alpha.forgotten);
    let beta = stored.iter().find(|p| p.folder == Place::new(p_beta.to_str().unwrap()).unwrap()).unwrap();
    assert_eq!(beta.name.as_ref().map(|l| l.as_str()), Some("Beta Current"), "listed non-empty name must win over forgotten name");
    assert!(beta.forgotten && beta.hidden, "forgotten project must preserve hidden=true");
    let unnamed = stored.iter().find(|p| p.folder == Place::new(p_unnamed.to_str().unwrap()).unwrap()).unwrap();
    assert_eq!(unnamed.name.as_ref().map(|l| l.as_str()), Some("Fallback Forgotten"), "empty listed name falls back to forgotten name");
    assert!(unnamed.forgotten && !unnamed.hidden);
    let gone_str = stored.iter().find(|p| p.folder == Place::new(p_gone_str.to_str().unwrap()).unwrap()).unwrap();
    assert!(gone_str.forgotten && gone_str.hidden, "string-only forgotten project must preserve hidden=true");
    let tokens_place = Place::new(p_tokens.to_str().unwrap()).unwrap();
    assert_eq!(workspace::opened_folders(reopened.model(), &Caller::UserHere {}, &tokens_place), &["src/tokens", "src/secrets", "src/credentials"]);
}

#[test]
fn files_tab_recent_checkouts_expanded_and_hide_ignored_preserved_with_validation() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let proj = root.join("home/work/proj");
    let wt = root.join("home/work/proj-wt");
    let r1 = root.join("home/elsewhere/newest");
    let r2 = root.join("home/elsewhere/older");
    let secret = root.join("home/.aws");

    let ws = json!({
        "v": 1,
        "projects": [{"cwd": proj, "name": "Proj", "added": true}],
        "files": {
            "hide_ignored": true,
            "recent_folders": [r1, r2, proj, secret],
            "checkouts": [
                {"base": proj, "path": wt},
                {"base": proj, "path": proj}
            ],
            "expanded": [
                {"root": proj, "dirs": ["src", "src/sub", "../escape", ".git/hooks", "/abs"]}
            ]
        },
        "settings": {}
    });
    let places = write_workspace_pair(&root, ws, None);
    let v1 = read::read(&places[0]);
    let stage = make_stage(&places, &v1, 1).unwrap();
    let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else {
        panic!("expected import");
    };

    assert_eq!(report.workspace.recent_folders, 2);
    assert_eq!(report.workspace.tree_roots, 1);
    assert_eq!(report.workspace.expanded_trees, 1);
    assert_eq!(report.workspace.hides_ignored, Some(true));
    assert!(report.workspace.skipped.iter().any(|s| s.what.contains("../escape")));
    assert!(report.workspace.skipped.iter().any(|s| s.what.contains(".git/hooks")));
    assert!(report.workspace.skipped.iter().any(|s| s.what.contains(".aws")));
    assert!(report.workspace.skipped.iter().any(|s| s.why.contains("equals base")));

    let reopened = open_offline(&places[0], stage.path().join("core.db")).unwrap();
    let who = Caller::UserHere {};
    let see = deckhand_core::views::See { model: reopened.model(), who: &who, client: None };
    let recent = workspace::recent_folders(&see);
    let recent_names: Vec<&str> = recent.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(recent_names, vec!["newest", "older"]);
    assert!(workspace::hides_ignored(reopened.model(), &who));
    let proj_place = Place::new(proj.to_str().unwrap()).unwrap();
    let wt_place = Place::new(wt.to_str().unwrap()).unwrap();
    assert_eq!(workspace::tree_root(reopened.model(), &who, &proj_place), &wt_place);
    assert_eq!(workspace::opened_folders(reopened.model(), &who, &proj_place), &["src", "src/sub"]);
}

#[test]
fn workspace_gate_stops_with_atomic_no_change_on_broken_and_set_aside_variants() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let variants = ["workspace-cut", "workspace-corrupt", "workspace-empty", "workspace-newer", "workspace-types", "workspace-locked", "workspace-set-aside", "workspace-set-aside-newer"];
    make_each(&root, &variants);
    let mut restore = ChmodRestore(vec![]);
    restore.0.push((root.join("workspace-locked/data/workspace.json"), 0o600));

    for name in variants {
        let dir = root.join(name);
        let places = places_pair(&dir);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let outcome = import_workspace_and_settings(&stage).expect("gate returns Stopped, not error");
        let WorkspaceSettingsOutcome::Stopped(stop) = outcome else {
            panic!("{name}: expected workspace gate to stop, got {outcome:?}");
        };
        assert!(!stage.path().join("core.db").exists(), "{name}: core.db must not be created when stopped");
        if name.starts_with("workspace-set-aside") {
            assert!(stop.names.iter().any(|n| n.starts_with("workspace.json.bad-")), "{name}: must name aside file, got {:?}", stop.names);
        } else {
            assert!(stop.names.iter().any(|n| n == "workspace.json"), "{name}: must name workspace.json, got {:?}", stop.names);
        }
    }

    // Missing workspace.json also stops without creating core.db.
    let missing_root = root.join("missing-ws");
    fs::create_dir_all(missing_root.join("home")).unwrap();
    fs::create_dir_all(missing_root.join("data")).unwrap();
    let places = places_pair(&missing_root);
    let v1 = read::read(&places[0]);
    let stage = make_stage(&places, &v1, 1).unwrap();
    let WorkspaceSettingsOutcome::Stopped(stop) = import_workspace_and_settings(&stage).unwrap() else {
        panic!("missing workspace.json must stop");
    };
    assert!(stop.names.iter().any(|n| n == "workspace.json"));
    assert!(!stage.path().join("core.db").exists());
}

#[test]
fn workspace_set_aside_old_linked_and_unreadable_workspace_ids_go_on_with_reports() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    make_each(&root, &["workspace-set-aside-old", "workspace-linked", "workspace-ids-cut"]);

    // 1. Old set-aside beside full newer workspace: imports cleanly and names the aside file.
    {
        let dir = root.join("workspace-set-aside-old");
        let places = places_pair(&dir);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("workspace-set-aside-old should import");
        };
        assert_eq!(report.workspace.projects_listed, 6);
        assert!(report.workspace.aside_kept.iter().any(|n| n.starts_with("workspace.json.bad-")));
        assert!(report.all_names().iter().any(|n| n.starts_with("workspace.json.bad-")));
    }

    // 2. Symlinked workspace.json: v1 follows it, so import succeeds.
    {
        let dir = root.join("workspace-linked");
        let places = places_pair(&dir);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("workspace-linked should import");
        };
        assert_eq!(report.workspace.projects_listed, 6);
    }

    // 3. Unreadable workspace-ids.json: workspace still imports, workspace-ids.json is named & reported.
    {
        let dir = root.join("workspace-ids-cut");
        let places = places_pair(&dir);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("workspace-ids-cut should still import workspace");
        };
        assert_eq!(report.workspace.projects_listed, 6);
        assert!(report.workspace.source_workspace_ids.is_empty());
        assert!(report.all_names().iter().any(|n| n == "workspace-ids.json"));
        assert!(report.workspace.unreadable.iter().any(|u| u.what == "workspace-ids.json"));
    }
}

#[test]
fn pinned_install_resists_post_check_swap_and_collision_leaving_settings_only_live_store_untouched() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();

    // 1. Deterministic directory swap AFTER the last pre-install check targeting a settings-only inactive v2/ store:
    //    pinned descriptor install MUST NOT touch the settings-only live v2/ tree (bytes, names, modes, inodes, mtimes).
    {
        let dir = root.join("swap_after_last_check");
        // Generation 1: settings-only store (zero projects, zero approvals, theme=warm) published to live v2/.
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [], "settings": {"theme": "warm"}}), None);
        let mut world = QuietWorld;
        let report1 = look::check(&places, &mut world).unwrap();
        let sw1 = stop::stop(&places, &report1, 1 << 20, &mut world).unwrap();
        let stage1 = sw1.verified_stage().unwrap();
        let WorkspaceSettingsOutcome::Imported(_) = import_workspace_and_settings(&stage1).unwrap() else {
            panic!("gen 1 settings-only import should succeed");
        };
        drop(stage1);
        publish::publish(sw1).unwrap();

        let live_v2 = places[0].folders.data.join("v2");
        let live_before = snapshot_tree(&live_v2, None);

        // Generation 2: workspace with a project; swap v2.partial-2 -> symlink to live v2/ AFTER the last pre-install check!
        let proj = dir.join("home/work/harbor");
        fs::write(places[0].folders.data.join("workspace.json"), json!({"v": 1, "projects": [{"cwd": proj, "name": "Harbor", "added": true}], "settings": {"theme": "slate"}}).to_string()).unwrap();
        let report2 = look::check(&places, &mut world).unwrap();
        let sw2 = stop::stop(&places, &report2, 1 << 20, &mut world).unwrap();
        let stage2 = sw2.verified_stage().unwrap();
        let live_target = live_v2.clone();
        let moved_aside = dir.join("moved-stage-2");
        switch::AFTER_LAST_CHECK.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(move |stage_path: &Path| {
                fs::rename(stage_path, &moved_aside)?;
                symlink(&live_target, stage_path)?;
                Ok(())
            }));
        });

        let err = import_workspace_and_settings(&stage2).expect_err("post-check stage swap must fail before confirmation");
        assert!(err.to_string().contains("stage directory identity changed"), "unexpected error: {err}");
        drop(stage2);

        // Compare protected live v2/ tree image BEFORE opening anything for inspection!
        assert_tree_untouched(&live_before, &snapshot_tree(&live_v2, None), "settings-only live v2 after post-check swap");
        // Publication must also refuse because v2.partial-2 is now a symlink.
        assert!(publish::publish(sw2).is_err());
        assert_tree_untouched(&live_before, &snapshot_tree(&live_v2, None), "settings-only live v2 after refused publish");

        // Only AFTER proving the tree image is byte/mode/inode/mtime-identical, reopen with ordinary Store::at.
        let reopened = open_offline(&places[0], live_v2.join("core.db")).unwrap();
        assert!(workspace::stored_projects(reopened.model()).is_empty(), "settings-only live store must have zero leaked projects");
        assert_eq!(reopened.model()[Settings].colours().0, "warm");
    }

    // 2. Collided destination: if `core.db` appears AFTER the last check, strict native NOREPLACE fails closed
    //    and leaves the existing file byte-for-byte untouched.
    {
        let dir = root.join("collision_noreplace");
        let proj = dir.join("home/work/harbor");
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [{"cwd": proj, "name": "Harbor", "added": true}], "settings": {}}), None);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        switch::AFTER_LAST_CHECK.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(|stage_path: &Path| {
                fs::write(stage_path.join("core.db"), b"existing-sentinel-db")?;
                Ok(())
            }));
        });
        let err = import_workspace_and_settings(&stage).expect_err("strict NOREPLACE must refuse existing core.db");
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists, "expected AlreadyExists, got {err}");
        assert_eq!(fs::read(stage.path().join("core.db")).unwrap(), b"existing-sentinel-db");
        let entries: Vec<_> = fs::read_dir(stage.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(entries, vec![std::ffi::OsString::from("core.db")], "pre-rename failure must clean up pinned temp file");
    }
}

#[test]
fn source_drift_before_capability_and_during_publishing_recovery_and_linked_data_root() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();

    // 1. Source drift BEFORE capability creation (`verified_stage` / `for_test`) is caught against decode-time evidence:
    //    workspace.json, antigravity/accounts.json, and antigravity/profiles.
    {
        let dir = root.join("drift_before_cap");
        let proj = dir.join("home/work/harbor");
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [{"cwd": proj, "name": "Harbor", "added": true}], "settings": {}}), None);
        fs::create_dir_all(dir.join("data/antigravity/profiles/work")).unwrap();
        fs::write(dir.join("data/antigravity/accounts.json"), json!({"accounts": [{"name": "work", "method": "oauth-personal"}]}).to_string()).unwrap();

        // Drift in workspace.json between read::read and VerifiedStage creation.
        let v1_ws = read::read(&places[0]);
        fs::write(dir.join("data/workspace.json"), json!({"v": 1, "projects": [], "settings": {}}).to_string()).unwrap();
        let err = make_stage(&places, &v1_ws, 1).err().expect("workspace drift before VerifiedStage must fail");
        assert!(err.to_string().contains("workspace.json"), "unexpected error: {err}");

        // Drift in antigravity/accounts.json between read::read and VerifiedStage creation.
        let v1_agy = read::read(&places[0]);
        fs::write(dir.join("data/antigravity/accounts.json"), json!({"accounts": []}).to_string()).unwrap();
        let err = make_stage(&places, &v1_agy, 2).err().expect("antigravity accounts drift before VerifiedStage must fail");
        assert!(err.to_string().contains("antigravity/accounts.json"), "unexpected error: {err}");

        // Drift in antigravity/profiles inventory between read::read and VerifiedStage creation.
        let v1_prof = read::read(&places[0]);
        fs::create_dir_all(dir.join("data/antigravity/profiles/added-late")).unwrap();
        let err = make_stage(&places, &v1_prof, 3).err().expect("antigravity profiles drift before VerifiedStage must fail");
        assert!(err.to_string().contains("antigravity/profiles"), "unexpected error: {err}");
    }

    // 2. Drift in antigravity/accounts.json during `Publishing` recovery is caught by the separate ownership digest,
    //    and tampering staged `core.db` during `Publishing` recovery is caught by Plan.db `(dev, ino)` + SHA-256!
    {
        let dir = root.join("publishing_recovery_guards");
        let proj = dir.join("home/work/harbor");
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [{"cwd": proj, "name": "Harbor", "added": true}], "settings": {}}), None);
        let mut world = QuietWorld;
        let report = look::check(&places, &mut world).unwrap();
        let sw = stop::stop(&places, &report, 1 << 20, &mut world).unwrap();
        let stage = sw.verified_stage().unwrap();
        let WorkspaceSettingsOutcome::Imported(_) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("expected import");
        };
        let stage_db = stage.path().join("core.db");
        drop(stage);

        // Interrupt publication right after writing Phase::Publishing intent (before moving stage -> v2).
        switch::FAULT.set(Some((2, libc::ENOSPC)));
        assert!(publish::publish(sw).is_err());
        switch::FAULT.set(None);

        // Mutating antigravity/accounts.json during Publishing recovery MUST fail recovery.
        fs::create_dir_all(dir.join("data/antigravity")).unwrap();
        fs::write(dir.join("data/antigravity/accounts.json"), "{}").unwrap();
        let err = publish::recover(&places, &mut world).expect_err("account drift during Publishing recovery must fail");
        assert!(err.to_string().contains("account ownership"), "unexpected error: {err}");
        // Restore antigravity dir to pre-drift state.
        fs::remove_dir_all(dir.join("data/antigravity")).unwrap();

        // Tampering staged core.db bytes during Publishing recovery MUST fail recovery.
        let good_db = fs::read(&stage_db).unwrap();
        let mut bad_db = good_db.clone();
        bad_db[100] ^= 0xff;
        fs::write(&stage_db, &bad_db).unwrap();
        let err = publish::recover(&places, &mut world).expect_err("tampered core.db during Publishing recovery must fail");
        assert!(err.to_string().contains("unrecognized publication"), "unexpected error: {err}");
        // Restore exact original bytes & inode (write back in place keeps inode!).
        fs::write(&stage_db, &good_db).unwrap();

        // Now recovery succeeds cleanly and `may_start_core` accepts it (even if antigravity/accounts.json is created AFTER Prepared!).
        publish::recover(&places, &mut world).unwrap();
        fs::create_dir_all(dir.join("data/antigravity")).unwrap();
        fs::write(dir.join("data/antigravity/accounts.json"), "{}").unwrap();
        assert!(crate::import_v1::may_start_core(&places, &mut world).unwrap().is_some());
    }

    // 3. Symlinked chosen data directory (§4.1) works end-to-end through stop -> verified_stage -> import -> publish -> Store::at.
    {
        let dir = root.join("linked_data_root");
        let real_data = dir.join("real-data");
        let data_link = dir.join("data");
        let old = dir.join("old-data");
        let home = dir.join("home");
        let scratch = dir.join("scratch");
        fs::create_dir_all(&real_data).unwrap();
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&scratch).unwrap();
        symlink(&real_data, &data_link).unwrap();

        let proj = home.join("work/linked-root-proj");
        fs::write(real_data.join("workspace.json"), json!({"v": 1, "projects": [{"cwd": proj, "name": "LinkedRoot", "added": true}], "settings": {"theme": "warm"}}).to_string()).unwrap();
        let places =
            [Places::new(&home, Folders { run: data_link.join("run"), data: data_link.clone() }, vec![], &scratch), Places::new(&home, Folders { run: old.join("run"), data: old }, vec![], &scratch)];

        let mut world = QuietWorld;
        let report = look::check(&places, &mut world).unwrap();
        let sw = stop::stop(&places, &report, 1 << 20, &mut world).unwrap();
        let stage = sw.verified_stage().expect("symlinked chosen data directory must be supported");
        let WorkspaceSettingsOutcome::Imported(res) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("linked data root import should succeed");
        };
        assert_eq!(res.workspace.projects_listed, 1);
        drop(stage);
        publish::publish(sw).unwrap();

        let live_db = real_data.join("v2/core.db");
        let mut store = Store::at(live_db.clone());
        let found = store.load().unwrap();
        assert!(!found.may_lack);
        drop(store);
        let reopened = open_offline(&places[0], live_db).unwrap();
        assert_eq!(workspace::stored_projects(reopened.model()).len(), 1);
    }
}

#[test]
fn account_aliases_both_directions_uncertain_ownership_and_recency_counter_verification() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();

    // 1. Account aliases in BOTH directions + missing child under symlinked account + ordinary symlinked project kept unrewritten.
    {
        let dir = root.join("account_aliases");
        let home = dir.join("home");
        fs::create_dir_all(home.join("work")).unwrap();

        // Direction 1: configured account is a symlink -> real target; candidate uses real target AND missing child under it.
        let real_claude_target = home.join("real-claude-acct");
        let symlinked_claude_acct = home.join(".claude-link");
        fs::create_dir_all(&real_claude_target).unwrap();
        symlink(&real_claude_target, &symlinked_claude_acct).unwrap();

        // Direction 2: configured account is real; candidate is a symlink to it AND a missing child under that symlink.
        let real_codex_acct = home.join(".codex-real");
        let candidate_symlink_to_codex = home.join("work/codex-alias");
        fs::create_dir_all(&real_codex_acct).unwrap();
        symlink(&real_codex_acct, &candidate_symlink_to_codex).unwrap();

        // Ordinary symlinked project (neither account nor secret): MUST succeed and keep its lexical path unrewritten!
        let real_ordinary = home.join("work/real-ordinary");
        let link_ordinary = home.join("work/link-ordinary");
        fs::create_dir_all(&real_ordinary).unwrap();
        symlink(&real_ordinary, &link_ordinary).unwrap();

        let ws = json!({
            "v": 1,
            "projects": [
                {"cwd": link_ordinary, "name": "OrdinaryLink", "added": true},
                {"cwd": real_claude_target, "name": "Dir1Direct", "added": true},
                {"cwd": real_claude_target.join("missing-sub"), "name": "Dir1MissingSub", "added": true},
                {"cwd": candidate_symlink_to_codex, "name": "Dir2Direct", "added": true},
                {"cwd": candidate_symlink_to_codex.join("missing-sub"), "name": "Dir2MissingSub", "added": true}
            ],
            "settings": {
                "claude_accounts": [{"dir": symlinked_claude_acct, "label": "linked", "added": true}],
                "codex_accounts": [{"dir": real_codex_acct, "label": "real", "added": true}],
                "memory_project_links": [
                    {"a": link_ordinary, "b": real_claude_target},
                    {"a": link_ordinary, "b": candidate_symlink_to_codex}
                ]
            }
        });
        let places = write_workspace_pair(&dir, ws, None);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("expected import");
        };
        assert_eq!(report.workspace.projects_listed, 1, "only ordinary symlinked project may be accepted");
        assert_eq!(report.settings.memory_links, 0, "both aliased account memory links must be refused");
        let want_lexical = Place::new(link_ordinary.to_str().unwrap()).unwrap();
        assert!(report.workspace.project_ids.contains_key(&want_lexical), "stored user path must NOT be rewritten");

        // Setup folder `home_dir` aliasing an account via symlink MUST refuse the unit!
        let dir_home_alias = root.join("home_dir_alias");
        fs::create_dir_all(dir_home_alias.join("home")).unwrap();
        let real_acct = dir_home_alias.join("home/.claude-real");
        let home_alias = dir_home_alias.join("home/deckhand-alias");
        fs::create_dir_all(&real_acct).unwrap();
        symlink(&real_acct, &home_alias).unwrap();
        let places_ha = write_workspace_pair(
            &dir_home_alias,
            json!({
                "v": 1,
                "projects": [],
                "settings": {"home_dir": home_alias, "claude_accounts": [{"dir": real_acct, "label": "real", "added": true}]}
            }),
            None,
        );
        let v1_ha = read::read(&places_ha[0]);
        let stage_ha = make_stage(&places_ha, &v1_ha, 1).unwrap();
        assert!(import_workspace_and_settings(&stage_ha).is_err(), "symlinked home_dir targeting an account must refuse");
    }

    // 2. Uncertain account ownership (unreadable antigravity/accounts.json) refuses rather than assuming no accounts.
    {
        let dir = root.join("uncertain_agy_accounts");
        let proj = dir.join("home/work/harbor");
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [{"cwd": proj, "name": "Harbor", "added": true}], "settings": {}}), None);
        fs::create_dir_all(dir.join("data/antigravity")).unwrap();
        fs::write(dir.join("data/antigravity/accounts.json"), "{corrupt").unwrap();
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let err = import_workspace_and_settings(&stage).expect_err("corrupt antigravity/accounts.json must refuse uncertain ownership");
        assert!(err.to_string().contains("account ownership is uncertain"), "unexpected error: {err}");
        assert!(fs::read_dir(stage.path()).unwrap().next().is_none());
    }

    // 3. Recency counter permutation in `stored_tree_roots` and `stored_opened` is caught by Snapshot verification,
    //    and tiny import budget is enforced cleanly.
    {
        let dir = root.join("recency_and_budget");
        let p1 = dir.join("home/work/p1");
        let p2 = dir.join("home/work/p2");
        let wt1 = dir.join("home/work/p1-wt");
        let wt2 = dir.join("home/work/p2-wt");
        let ws = json!({
            "v": 1,
            "projects": [{"cwd": p1, "added": true}, {"cwd": p2, "added": true}],
            "files": {
                "checkouts": [{"base": p1, "path": wt1}, {"base": p2, "path": wt2}],
                "expanded": [{"root": p1, "dirs": ["src"]}, {"root": p2, "dirs": ["lib"]}]
            },
            "settings": {}
        });
        let places = write_workspace_pair(&dir, ws, None);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("expected import");
        };
        let reopened = open_offline(&places[0], stage.path().join("core.db")).unwrap();
        let who = Caller::UserHere {};
        let p1_place = Place::new(p1.to_str().unwrap()).unwrap();
        let p2_place = Place::new(p2.to_str().unwrap()).unwrap();
        let roots = workspace::stored_tree_roots(reopened.model(), &who);
        let opened = workspace::stored_opened(reopened.model(), &who);
        // p1 was newest in v1, so its recency counter MUST be strictly greater than p2's!
        assert!(roots[&p1_place].1 > roots[&p2_place].1, "newest checkout must have higher recency counter");
        assert!(opened[&p1_place].1 > opened[&p2_place].1, "newest expanded tree must have higher recency counter");

        // Permuting recency counters on either projection MUST be caught by `verify_snapshot`.
        let snap = Snapshot::capture(&reopened);
        let mut permuted_roots = snap.clone();
        let (r1, r2) = (permuted_roots.tree_roots[&p1_place].1, permuted_roots.tree_roots[&p2_place].1);
        permuted_roots.tree_roots.get_mut(&p1_place).unwrap().1 = r2;
        permuted_roots.tree_roots.get_mut(&p2_place).unwrap().1 = r1;
        assert!(verify_snapshot(&snap, &permuted_roots, &report.workspace, &report.settings).is_err(), "permuted tree_roots recency must fail verification");

        let mut permuted_opened = snap.clone();
        let (o1, o2) = (permuted_opened.expanded_trees[&p1_place].1, permuted_opened.expanded_trees[&p2_place].1);
        permuted_opened.expanded_trees.get_mut(&p1_place).unwrap().1 = o2;
        permuted_opened.expanded_trees.get_mut(&p2_place).unwrap().1 = o1;
        assert!(verify_snapshot(&snap, &permuted_opened, &report.workspace, &report.settings).is_err(), "permuted expanded_trees recency must fail verification");

        // Tiny budget (8 KiB -> 4 KiB per copy) must refuse cleanly leaving zero files in stage.
        let stage_tiny_dir = places[0].folders.data.join("v2.partial-99");
        fs::DirBuilder::new().mode(0o700).create(&stage_tiny_dir).unwrap();
        let meta = stage_tiny_dir.symlink_metadata().unwrap();
        let stage_tiny = VerifiedStage::for_test_with_budget(&places, 0, &v1, "v2.partial-99", (meta.dev(), meta.ino()), 8 * 1024).unwrap();
        assert!(import_workspace_and_settings(&stage_tiny).is_err(), "undersized import budget must fail");
        assert!(fs::read_dir(stage_tiny.path()).unwrap().next().is_none());
    }
}

#[test]
fn publish_and_recovery_refuse_unverified_db_when_plan_db_absent() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();

    // 1a: Collision after last check taints the switch so neither verified_stage nor publish can proceed.
    {
        let dir = root.join("collision_taint");
        let proj = dir.join("home/work/harbor");
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [{"cwd": proj, "name": "Harbor", "added": true}], "settings": {}}), None);
        let mut world = QuietWorld;
        let report = look::check(&places, &mut world).unwrap();
        let sw = stop::stop(&places, &report, 1 << 20, &mut world).unwrap();
        let stage = sw.verified_stage().unwrap();
        switch::AFTER_LAST_CHECK.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(|stage_path: &Path| {
                fs::write(stage_path.join("core.db"), b"unverified-foreign-db")?;
                Ok(())
            }));
        });
        assert!(import_workspace_and_settings(&stage).is_err());
        drop(stage);
        assert!(sw.verified_stage().is_err(), "tainted switch must refuse fresh verified_stage");
        assert!(publish::publish(sw).is_err(), "publish must never promote an unverified core.db after collision");
        assert!(!places[0].folders.data.join("v2").exists());
    }

    // 1b: Persisted Publishing plan with `db: None` refuses recovery if an unverified core.db appears in stage.
    {
        let dir = root.join("plan_none_publishing");
        let proj = dir.join("home/work/harbor");
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [{"cwd": proj, "name": "Harbor", "added": true}], "settings": {}}), None);
        let mut world = QuietWorld;
        let report = look::check(&places, &mut world).unwrap();
        let sw = stop::stop(&places, &report, 1 << 20, &mut world).unwrap();
        let stage_path = sw.stage();
        switch::FAULT.set(Some((2, libc::ENOSPC)));
        assert!(publish::publish(sw).is_err());
        switch::FAULT.set(None);
        fs::write(stage_path.join("core.db"), b"unverified-during-recovery").unwrap();
        assert!(publish::recover(&places, &mut world).is_err(), "recovery must refuse unverified core.db when plan.db is None");
        assert!(!places[0].folders.data.join("v2").exists());
    }

    // 1c: Persisted Prepared plan with `db: None` refuses activation if an unverified core.db appears in v2.
    {
        let dir = root.join("plan_none_prepared");
        let proj = dir.join("home/work/harbor");
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [{"cwd": proj, "name": "Harbor", "added": true}], "settings": {}}), None);
        let mut world = QuietWorld;
        let report = look::check(&places, &mut world).unwrap();
        let sw = stop::stop(&places, &report, 1 << 20, &mut world).unwrap();
        publish::publish(sw).unwrap();
        fs::write(places[0].folders.data.join("v2/core.db"), b"unverified-in-prepared").unwrap();
        assert!(switch::may_start_core(&places, &mut world).is_err(), "activation must refuse unverified core.db when plan.db is None");
    }
}

#[test]
fn implicit_effective_folders_and_post_stage_endpoint_retarget_are_refused() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();

    // 2a: Implicit `<main>/chats` symlink into `~/.claude` must be refused without any race.
    {
        let dir = root.join("implicit_chats_symlink");
        let main = dir.join("home/deckhand");
        let acct = dir.join("home/.claude");
        fs::create_dir_all(&main).unwrap();
        fs::create_dir_all(&acct).unwrap();
        symlink(&acct, main.join("chats")).unwrap();
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [], "settings": {"home_dir": main}}), None);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        assert!(import_workspace_and_settings(&stage).is_err(), "implicit <main>/chats symlink into an account must refuse");
        assert!(fs::read_dir(stage.path()).unwrap().next().is_none());
    }

    // 2b: Implicit `<home>/Chats` symlink (no home_dir) and `<main>/jobs` symlink into `~/.ssh` must also refuse.
    {
        let dir = root.join("implicit_home_chats_symlink");
        let home = dir.join("home");
        let acct = home.join(".claude");
        fs::create_dir_all(&acct).unwrap();
        symlink(&acct, home.join("Chats")).unwrap();
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [], "settings": {}}), None);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        assert!(import_workspace_and_settings(&stage).is_err(), "implicit <home>/Chats symlink into an account must refuse");
        assert!(fs::read_dir(stage.path()).unwrap().next().is_none());
    }
    {
        let dir = root.join("implicit_main_jobs_secret");
        let main = dir.join("home/deckhand");
        let ssh = dir.join("home/.ssh");
        fs::create_dir_all(&main).unwrap();
        fs::create_dir_all(&ssh).unwrap();
        symlink(&ssh, main.join("jobs")).unwrap();
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [], "settings": {"home_dir": main}}), None);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        assert!(import_workspace_and_settings(&stage).is_err(), "implicit <main>/jobs symlink into ~/.ssh must refuse");
        assert!(fs::read_dir(stage.path()).unwrap().next().is_none());
    }

    // 2c: Retargeting an accepted project/memory-link symlink to an unchanged account after staging must fail publish.
    {
        let dir = root.join("retarget_after_stage");
        let home = dir.join("home");
        let acct = home.join(".claude");
        let real_proj = home.join("work/real-proj");
        let link_proj = home.join("work/link-proj");
        let other_proj = home.join("work/other-proj");
        fs::create_dir_all(&acct).unwrap();
        fs::create_dir_all(&real_proj).unwrap();
        fs::create_dir_all(&other_proj).unwrap();
        symlink(&real_proj, &link_proj).unwrap();
        let ws = json!({
            "v": 1,
            "projects": [{"cwd": link_proj, "added": true}, {"cwd": other_proj, "added": true}],
            "settings": {"memory_project_links": [{"a": link_proj, "b": other_proj}]}
        });
        let places = write_workspace_pair(&dir, ws, None);
        let mut world = QuietWorld;
        let report = look::check(&places, &mut world).unwrap();
        let sw = stop::stop(&places, &report, 1 << 20, &mut world).unwrap();
        let stage = sw.verified_stage().unwrap();
        let WorkspaceSettingsOutcome::Imported(res) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("initial stage should succeed");
        };
        assert_eq!(res.workspace.projects_listed, 2);
        assert_eq!(res.settings.memory_links, 1);
        drop(stage);

        fs::remove_file(&link_proj).unwrap();
        symlink(&acct, &link_proj).unwrap();
        assert!(publish::publish(sw).is_err(), "retargeting accepted endpoint symlink to an account must fail publish");
        assert!(!places[0].folders.data.join("v2").exists());
    }

    // 2d: Retargeting an accepted endpoint symlink during interrupted Publishing must fail recovery.
    {
        let dir = root.join("retarget_during_publishing");
        let home = dir.join("home");
        let acct = home.join(".claude");
        let real_proj = home.join("work/real-proj");
        let link_proj = home.join("work/link-proj");
        fs::create_dir_all(&acct).unwrap();
        fs::create_dir_all(&real_proj).unwrap();
        symlink(&real_proj, &link_proj).unwrap();
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [{"cwd": link_proj, "added": true}], "settings": {}}), None);
        let mut world = QuietWorld;
        let report = look::check(&places, &mut world).unwrap();
        let sw = stop::stop(&places, &report, 1 << 20, &mut world).unwrap();
        let stage = sw.verified_stage().unwrap();
        let WorkspaceSettingsOutcome::Imported(_) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("expected import");
        };
        drop(stage);

        switch::FAULT.set(Some((2, libc::ENOSPC)));
        assert!(publish::publish(sw).is_err());
        switch::FAULT.set(None);

        fs::remove_file(&link_proj).unwrap();
        symlink(&acct, &link_proj).unwrap();
        assert!(publish::recover(&places, &mut world).is_err(), "retargeting accepted endpoint during Publishing must fail recovery");
        assert!(!places[0].folders.data.join("v2").exists());
    }
}

#[test]
fn identical_atomic_accounts_rewrite_recovers_and_real_drift_unstrands() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();

    // 3a: Identical atomic rewrite of antigravity/accounts.json during Publishing recovers and activates cleanly.
    {
        let dir = root.join("atomic_identical_rewrite");
        let proj = dir.join("home/work/harbor");
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [{"cwd": proj, "name": "Harbor", "added": true}], "settings": {}}), None);
        let agy_dir = dir.join("data/antigravity");
        fs::create_dir_all(&agy_dir).unwrap();
        let acc_path = agy_dir.join("accounts.json");
        let acc_bytes = json!({"accounts": [{"name": "work", "method": "oauth-personal"}]}).to_string();
        fs::write(&acc_path, &acc_bytes).unwrap();

        let mut world = QuietWorld;
        let report = look::check(&places, &mut world).unwrap();
        let sw = stop::stop(&places, &report, 1 << 20, &mut world).unwrap();
        let stage = sw.verified_stage().unwrap();
        let WorkspaceSettingsOutcome::Imported(_) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("expected import");
        };
        drop(stage);

        switch::FAULT.set(Some((2, libc::ENOSPC)));
        assert!(publish::publish(sw).is_err());
        switch::FAULT.set(None);

        // Atomic rewrite with identical bytes -> new inode!
        let tmp = agy_dir.join("accounts.json.tmp");
        fs::write(&tmp, &acc_bytes).unwrap();
        fs::rename(&tmp, &acc_path).unwrap();

        publish::recover(&places, &mut world).expect("identical atomic rewrite of accounts.json must not strand recovery");
        assert!(switch::may_start_core(&places, &mut world).unwrap().is_some());
    }

    // 3b: Real semantic drift during untouched Publishing refuses recovery, but rollback unstrands and allows a fresh generation.
    {
        let dir = root.join("drift_rollback_unstrand");
        let proj = dir.join("home/work/harbor");
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [{"cwd": proj, "name": "Harbor", "added": true}], "settings": {}}), None);
        let agy_dir = dir.join("data/antigravity");
        fs::create_dir_all(&agy_dir).unwrap();
        let acc_path = agy_dir.join("accounts.json");
        fs::write(&acc_path, json!({"accounts": [{"name": "work", "method": "oauth-personal"}]}).to_string()).unwrap();

        let mut world = QuietWorld;
        let report = look::check(&places, &mut world).unwrap();
        let sw = stop::stop(&places, &report, 1 << 20, &mut world).unwrap();
        let gen1 = sw.generation();
        let stage = sw.verified_stage().unwrap();
        let WorkspaceSettingsOutcome::Imported(_) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("expected import");
        };
        drop(stage);

        switch::FAULT.set(Some((2, libc::ENOSPC)));
        assert!(publish::publish(sw).is_err());
        switch::FAULT.set(None);

        let new_custom = dir.join("home/new-agy-acct");
        fs::write(&acc_path, json!({"accounts": [{"name": "custom", "method": "oauth-personal", "dir": new_custom}]}).to_string()).unwrap();
        assert!(publish::recover(&places, &mut world).is_err(), "semantic account change must refuse recovery");

        switch::rolled_back(&places, gen1, &mut world).expect("rollback from untouched Publishing must succeed");
        let report2 = look::check(&places, &mut world).unwrap();
        let sw2 = stop::stop(&places, &report2, 1 << 20, &mut world).unwrap();
        assert!(sw2.generation() > gen1);
        let stage2 = sw2.verified_stage().unwrap();
        let WorkspaceSettingsOutcome::Imported(_) = import_workspace_and_settings(&stage2).unwrap() else {
            panic!("fresh generation after rollback should succeed");
        };
        drop(stage2);
        publish::publish(sw2).expect("fresh generation publish must succeed");
        assert!(switch::may_start_core(&places, &mut world).unwrap().is_some());
    }

    // 3c: Mid-move Publishing interruption (`v2` already moved to `v2.kept-<gen>`) with real drift:
    //     rollback refuses foreign `v2`, restores `v2.kept-<gen>` -> `v2` cleanly, and allows fresh generation.
    {
        let dir = root.join("mid_move_rollback_unstrand");
        let proj = dir.join("home/work/harbor");
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [{"cwd": proj, "name": "Harbor", "added": true}], "settings": {}}), None);
        let agy_dir = dir.join("data/antigravity");
        fs::create_dir_all(&agy_dir).unwrap();
        let acc_path = agy_dir.join("accounts.json");
        fs::write(&acc_path, json!({"accounts": [{"name": "work", "method": "oauth-personal"}]}).to_string()).unwrap();

        let mut world = QuietWorld;
        // Generation 1: publish and activate so `v2` exists, then roll back for generation 2.
        let r1 = look::check(&places, &mut world).unwrap();
        let sw1 = stop::stop(&places, &r1, 1 << 20, &mut world).unwrap();
        let gen1 = sw1.generation();
        let st1 = sw1.verified_stage().unwrap();
        let WorkspaceSettingsOutcome::Imported(_) = import_workspace_and_settings(&st1).unwrap() else { panic!() };
        drop(st1);
        publish::publish(sw1).unwrap();
        assert!(switch::may_start_core(&places, &mut world).unwrap().is_some());
        switch::rolled_back(&places, gen1, &mut world).unwrap();

        // Generation 2: interrupt right after moving `v2 -> v2.kept-2` (fault index 3: after plan save (0,1) + first move pre-check (2) -> fault after first move (3)).
        let r2 = look::check(&places, &mut world).unwrap();
        let sw2 = stop::stop(&places, &r2, 1 << 20, &mut world).unwrap();
        let gen2 = sw2.generation();
        let st2 = sw2.verified_stage().unwrap();
        let WorkspaceSettingsOutcome::Imported(_) = import_workspace_and_settings(&st2).unwrap() else { panic!() };
        drop(st2);
        switch::FAULT.set(Some((3, libc::ENOSPC)));
        assert!(publish::publish(sw2).is_err());
        switch::FAULT.set(None);
        assert!(!places[0].folders.data.join("v2").exists(), "old v2 should have moved to v2.kept-2");
        assert!(places[0].folders.data.join(format!("v2.kept-{gen2}/core.db")).exists());

        // Real account drift prevents recovery.
        fs::write(&acc_path, json!({"accounts": [{"name": "changed", "method": "oauth-personal"}]}).to_string()).unwrap();
        assert!(publish::recover(&places, &mut world).is_err());

        // Foreign `v2` directory must NEVER be overwritten by rollback.
        let foreign_v2 = places[0].folders.data.join("v2");
        fs::create_dir(&foreign_v2).unwrap();
        fs::write(foreign_v2.join("foreign"), b"keep").unwrap();
        assert!(switch::rolled_back(&places, gen2, &mut world).is_err(), "rollback must refuse when foreign v2 exists");
        assert_eq!(fs::read(foreign_v2.join("foreign")).unwrap(), b"keep");
        fs::remove_dir_all(&foreign_v2).unwrap();

        // Now rollback restores `v2.kept-2 -> v2` cleanly and a fresh generation succeeds.
        switch::rolled_back(&places, gen2, &mut world).expect("mid-move rollback must restore previous v2");
        assert!(places[0].folders.data.join("v2/core.db").exists());
        assert!(!places[0].folders.data.join(format!("v2.kept-{gen2}")).exists());

        let r3 = look::check(&places, &mut world).unwrap();
        let sw3 = stop::stop(&places, &r3, 1 << 20, &mut world).unwrap();
        assert!(sw3.generation() > gen2);
        let st3 = sw3.verified_stage().unwrap();
        let WorkspaceSettingsOutcome::Imported(_) = import_workspace_and_settings(&st3).unwrap() else { panic!() };
        drop(st3);
        publish::publish(sw3).unwrap();
        assert!(switch::may_start_core(&places, &mut world).unwrap().is_some());
    }
}

#[test]
fn hardlinked_update_json_drift_during_publishing_and_activation_is_refused() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();

    // 4a: Drift during Publishing recovery.
    {
        let dir = root.join("publishing_recovery");
        let proj = dir.join("home/work/harbor");
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [{"cwd": proj, "name": "Harbor", "added": true}], "settings": {}}), Some(r#"{"checks": true}"#));
        let upd = places[0].folders.data.join("update.json");
        fs::hard_link(&upd, places[0].folders.data.join("update-alias.json")).unwrap();

        let mut world = QuietWorld;
        let report = look::check(&places, &mut world).unwrap();
        let sw = stop::stop(&places, &report, 1 << 20, &mut world).unwrap();
        let stage = sw.verified_stage().unwrap();
        let WorkspaceSettingsOutcome::Imported(res) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("expected import");
        };
        assert_eq!(res.settings.update_checks, UpdateChecksOutcome::Imported(true));
        drop(stage);

        switch::FAULT.set(Some((2, libc::ENOSPC)));
        assert!(publish::publish(sw).is_err());
        switch::FAULT.set(None);

        fs::write(&upd, r#"{"checks": false}"#).unwrap();
        assert!(publish::recover(&places, &mut world).is_err(), "recovery must refuse when hardlinked update.json changed from checks=true to false");
    }

    // 4b: Drift between Prepared and activation (`may_start_core`).
    {
        let dir = root.join("prepared_activation");
        let proj = dir.join("home/work/harbor");
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [{"cwd": proj, "name": "Harbor", "added": true}], "settings": {}}), Some(r#"{"checks": true}"#));
        let upd = places[0].folders.data.join("update.json");
        fs::hard_link(&upd, places[0].folders.data.join("update-alias.json")).unwrap();

        let mut world = QuietWorld;
        let report = look::check(&places, &mut world).unwrap();
        let sw = stop::stop(&places, &report, 1 << 20, &mut world).unwrap();
        let stage = sw.verified_stage().unwrap();
        let WorkspaceSettingsOutcome::Imported(_) = import_workspace_and_settings(&stage).unwrap() else { panic!() };
        drop(stage);
        publish::publish(sw).unwrap();

        fs::write(&upd, r#"{"checks": false}"#).unwrap();
        assert!(switch::may_start_core(&places, &mut world).is_err(), "activation must refuse when hardlinked update.json changed after Prepared");
    }
}

#[test]
fn project_at_main_folder_is_preserved_while_chats_itself_is_refused() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let main = root.join("home/deckhand");
    let chats = main.join("chats");
    let chats_alias = root.join("home/work/chats-alias");
    fs::create_dir_all(&chats).unwrap();
    fs::create_dir_all(root.join("home/work")).unwrap();
    symlink(&chats, &chats_alias).unwrap();

    let ws = json!({
        "v": 1,
        "projects": [
            {"cwd": main, "name": "MainDesk", "added": true},
            {"cwd": chats, "name": "ChatsDirect", "added": true},
            {"cwd": chats_alias, "name": "ChatsAlias", "added": true}
        ],
        "settings": {"home_dir": main}
    });
    let places = write_workspace_pair(&root, ws, None);
    let mut world = QuietWorld;
    let report_check = look::check(&places, &mut world).unwrap();
    let sw = stop::stop(&places, &report_check, 1 << 20, &mut world).unwrap();
    let stage = sw.verified_stage().unwrap();
    let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else {
        panic!("expected import");
    };
    assert_eq!(report.workspace.projects_listed, 1, "legitimate project at main folder must be preserved");
    let main_place = Place::new(main.to_str().unwrap()).unwrap();
    assert!(report.workspace.project_ids.contains_key(&main_place), "main folder project must be imported");
    assert_eq!(report.workspace.skipped.len(), 2, "Chats itself and its symlink alias must both be rejected");
    drop(stage);

    publish::publish(sw).unwrap();
    assert!(switch::may_start_core(&places, &mut world).unwrap().is_some());
    let live_core = open_offline(&places[0], places[0].folders.data.join("v2/core.db")).unwrap();
    let stored = workspace::stored_projects(live_core.model());
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].folder, main_place);
    assert_eq!(stored[0].name.as_ref().map(|n| n.as_str()), Some("MainDesk"));
}

#[test]
fn ambiguous_jobs_are_named_and_unknown_spending_holds_every_job() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let main = root.join("home/main");
    let places = write_workspace_pair(&root, json!({"v":1,"settings":{"home_dir":main,"job_limits":{"day":3}}}), None);
    let notes = main.join("jobs");
    fs::create_dir_all(&notes).unwrap();
    for (name, id) in [("a", "first"), ("b", "first"), ("c", "../outside")] {
        fs::write(notes.join(format!("{name}.md")), format!("---\nid: {id}\nenabled: true\nschedule: manual\nfolder: ~\n---\n## Prompt\n{name}\n")).unwrap();
    }
    let run = "jobs/gone/runs/one/meta.json";
    fs::create_dir_all(root.join("data").join(run).parent().unwrap()).unwrap();
    fs::write(root.join("data").join(run), r#"{"job":"gone","started":1,"ended":2,"status":"ok"}"#).unwrap();
    let v1 = read::read(&places[0]);
    let stage = make_stage(&places, &v1, 1).unwrap();
    let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else { panic!() };
    for name in ["b.md", "c.md", run] {
        assert!(report.all_names().iter().any(|n| n.ends_with(name)), "missing {name}");
    }
    assert_eq!(report.settings.held.get("jobs").map(String::as_str), Some(run));
}

#[test]
fn a_spent_skip_survives_reload_and_the_second_note_does_not_choose_the_schedule() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let main = root.join("home/main");
    let places = write_workspace_pair(&root, json!({"v":1,"settings":{"home_dir":main}}), None);
    let notes = main.join("jobs");
    fs::create_dir_all(&notes).unwrap();
    for (name, when) in [("a", "at 2027-01-15 08:00"), ("b", "manual")] {
        fs::write(notes.join(format!("{name}.md")), format!("---\nid: once\nenabled: true\nschedule: \"{when}\"\nfolder: ~\n---\n## Prompt\n{name}\n")).unwrap();
    }
    let dir = root.join("data/jobs/once");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("state.json"), r#"{"last_at":1800000000,"skip_count":3,"skip_reason":"paused","recent":["skipped"]}"#).unwrap();
    let v1 = read::read(&places[0]);
    let stage = make_stage(&places, &v1, 1).unwrap();
    let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else { panic!() };
    let reopened = open_offline(&places[0], stage.path().join("core.db")).unwrap();
    let snap = Snapshot::capture(&reopened);
    assert_eq!(snap.jobs.jobs.len(), 1);
    let job = snap.jobs.jobs.values().next().unwrap();
    assert!(job.used.is_some() && job.next.is_none());
    assert_eq!(job.recent[0].times, 3);
    let mut corrupt = snap.clone();
    corrupt.jobs.jobs.values_mut().next().unwrap().used = None;
    assert!(verify_snapshot(&snap, &corrupt, &report.workspace, &report.settings).is_err());
}

#[test]
fn edited_templates_are_kept_and_an_unfinished_dispatch_stays_paused_even_without_limits() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    make_fixture(&root, Some("own-jobs-edited"));
    let places = places_pair(&root);
    let file = root.join("data/workspace.json");
    let mut ws: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    ws["settings"]["job_limits"] = json!({});
    fs::write(file, ws.to_string()).unwrap();
    let run = root.join("data/jobs/skipped/runs/unfinished");
    fs::create_dir_all(&run).unwrap();
    let v1 = read::read(&places[0]);
    let stage = make_stage(&places, &v1, 1).unwrap();
    let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else { panic!() };
    for id in ["atlas-weekly-curator", "memory-nap-drainer", "skipped"] {
        assert!(report.jobs.held.contains_key(id), "{id}");
    }
    assert_eq!((report.jobs.retired, report.jobs.unknown, report.jobs.paused), (0, 1, false));
    let stage = make_stage(&places, &v1, 2).unwrap();
    fs::write(run.join("meta.json"), "{}").unwrap();
    assert!(import_workspace_and_settings(&stage).is_err());
    assert!(fs::read_dir(stage.path()).unwrap().next().is_none());
}

#[test]
fn a_changed_staged_journal_prevents_publication() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    make_fixture(&root, None);
    let places = places_pair(&root);
    let mut world = QuietWorld;
    let report = look::check(&places, &mut world).unwrap();
    let sw = stop::stop(&places, &report, 16 << 20, &mut world).unwrap();
    let stage = sw.verified_stage().unwrap();
    assert!(matches!(import_workspace_and_settings(&stage).unwrap(), WorkspaceSettingsOutcome::Imported(_)));
    let journal = fs::read_dir(stage.path().join("recovery")).unwrap().next().unwrap().unwrap().path();
    fs::write(journal, "not the same").unwrap();
    drop(stage);
    assert!(publish::publish(sw).is_err());
    assert!(!root.join("data/v2/core.db").exists());
}

#[test]
fn an_unfinished_undo_names_every_protected_member() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let expected = make_fixture(&root, Some("undo-restoring"));
    let places = places_pair(&root);
    let v1 = read::read(&places[0]);
    let stage = make_stage(&places, &v1, 1).unwrap();
    let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else { panic!() };
    let reopened = open_offline(&places[0], stage.path().join("core.db")).unwrap();
    let ledger = deckhand_core::ledger::stored_past(reopened.model());
    assert!(!ledger.review.all);
    assert_eq!(ledger.review.files.len(), 3);
    for path in &ledger.review.files {
        assert!(deckhand_core::ledger::is_open(reopened.model(), path));
    }
    for item in expected["expected"]["held"].as_object().unwrap().keys() {
        assert!(report.all_names().contains(item), "missing {item}");
    }
}

#[test]
fn a_recorded_writer_keeps_the_conversation_closed_even_after_reopening() {
    for writer in [Some("busy"), None] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let project = root.join("home/work");
        let places = write_workspace_pair(&root, json!({"v":1,"projects":[{"cwd":project}],"open_sessions":[{"pi_session_id":"busy","cwd":project,"tabs":[{"kind":"pi"}]}]}), None);
        let mut world = QuietWorld;
        let report = look::check(&places, &mut world).unwrap();
        let mut sw = stop::stop(&places, &report, 16 << 20, &mut world).unwrap();
        sw.record.writers.push(Process {
            who: look::Identity { pid: 100, birth: 1, program: "stand-in".into(), user: 42 },
            role: look::Role::KeeperChild,
            group: 100,
            conversation: writer.map(str::to_owned),
        });
        let stage = sw.verified_stage().unwrap();
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else { panic!() };
        assert!(report.settings.held.contains_key(&format!("conversation:{}", writer.unwrap_or("*"))));
        let reopened = open_offline(&places[0], stage.path().join("core.db")).unwrap();
        let allowed = |name| harness::may_resume(reopened.model(), &deckhand_protocol::id::ConversationId::named(name).unwrap());
        assert!(!allowed("busy"));
        assert_eq!(allowed("other"), writer.is_some());
    }
}

fn staged_chats(stage: &VerifiedStage<'_>) -> Vec<Value> {
    Store::at(stage.path().join("core.db")).load().unwrap().rows.into_iter().filter(|r| r.table == "sessions_history").map(|r| serde_json::from_str(&r.row).unwrap()).collect()
}

#[test]
fn restored_history_and_tabs_keep_only_harmless_launch_options() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let project = root.join("home/work");
    let args = ["--no-alt-screen", "--dangerously-bypass-approvals-and-sandbox"];
    let places = write_workspace_pair(
        &root,
        json!({"v":1,
        "claude_sessions":[{"id":"c","codex":true,"project":project,"args":args},{"id":"d","project":project,"args":["--session-id","not-ours"]}],
        "copilot_sessions":[{"id":"e","project":project,"args":["--allow-all","--yolo"]}],
        "open_sessions":[{"pi_session_id":"c","cwd":project,"tabs":[{"kind":"codex","args":args}]}]}),
        None,
    );
    let v1 = read::read(&places[0]);
    let stage = make_stage(&places, &v1, 1).unwrap();
    let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else { panic!() };
    let chats = staged_chats(&stage);
    assert_eq!(chats.len(), 3);
    for chat in chats {
        let expected = if chat["harness"] == "codex" { json!(["--no-alt-screen"]) } else { Value::Null };
        assert_eq!(chat["chosen"]["flags"], expected);
        assert_ne!(chat["chosen"]["by_user"], true);
    }
    let core = open_offline(&places[0], stage.path().join("core.db")).unwrap();
    let desk = deckhand_core::sessions::stored_desk(core.model());
    let deckhand_core::sessions::Dormant::Agent { chosen, .. } = desk.dormant.values().next().unwrap() else { panic!() };
    assert_eq!(chosen.flags, ["--no-alt-screen"]);
    assert!(!chosen.by_user);
    assert_eq!(report.workspace.skipped.iter().filter(|s| s.what.ends_with(".args")).count(), 4);
}

#[test]
fn restored_legacy_claude_history_has_the_discoverable_account_folder() {
    for configured in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let account = root.join(if configured { "home/.claude-work" } else { "home/.claude" });
        let settings = if configured { json!({"claude_account_default":account,"claude_accounts":[{"dir":account,"label":"Work"}]}) } else { json!({}) };
        let places = write_workspace_pair(&root, json!({"v":1,"settings":settings,"claude_sessions":[{"id":"legacy","project":root.join("home/work")}]}), None);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        assert!(matches!(import_workspace_and_settings(&stage).unwrap(), WorkspaceSettingsOutcome::Imported(_)));
        let chats = staged_chats(&stage);
        assert_eq!(chats[0]["account"]["folder"], json!(account));
        assert_eq!(chats[0]["gone"], true);
    }
}

#[test]
fn restored_skill_metrics_exclude_builtins_and_bound_the_deduplication_window() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let places = write_workspace_pair(&root, json!({"v":1}), None);
    let dir = root.join("data/metrics");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("skill-stats.json"), r#"{"deckhand":{"usage_count":1},"today":{"usage_count":2,"last_used_ts":123}}"#).unwrap();
    fs::write(dir.join("skill-usage.jsonl"), "{\"skill\":\"deckhand-atlas\",\"ts\":\"2020-01-01T00:00:00Z\"}\n").unwrap();
    let mut seen = String::from("a\ttoday\nb\tpeer\n");
    for i in 0..4097 {
        seen.push_str(&format!("old-{i}\told\n"));
    }
    fs::write(dir.join("codex-skill-seen.txt"), seen).unwrap();
    let v1 = read::read(&places[0]);
    let stage = make_stage(&places, &v1, 1).unwrap();
    let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else { panic!() };
    let core = open_offline(&places[0], stage.path().join("core.db")).unwrap();
    let usage = deckhand_core::library::stored_usage(core.model());
    assert_eq!((usage.counts.len(), usage.seen.len()), (1, 4096));
    assert!(usage.seen.keys().any(|(chat, id)| chat == "a" && id.local.as_str() == "today"));
    assert!(usage.seen.keys().all(|(_, id)| id.local.as_str() != "peer"));
    assert!(report.library.names.iter().any(|name| name == "metrics/codex-skill-seen.txt"));
}

#[test]
fn restored_session_metadata_refuses_account_aliases_and_fences_unknown_accounts() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let alias = root.join("home/alias");
    let project = root.join("home/project");
    let unknown = root.join("home/unlisted");
    fs::create_dir_all(root.join("home/.claude")).unwrap();
    symlink(root.join("home/.claude"), &alias).unwrap();
    let places = write_workspace_pair(
        &root,
        json!({"v":1,"home":{"pi_session_id":"atlas","fork_from":alias},
        "open_sessions":[{"pi_session_id":"main","cwd":project,"session_dir":alias,"tabs":[{"kind":"pi"},{"kind":"claude","account":unknown}]}],
        "claude_sessions":[{"id":"unknown","project":project,"account":unknown,"transcript":alias}]}),
        None,
    );
    let v1 = read::read(&places[0]);
    let stage = make_stage(&places, &v1, 1).unwrap();
    let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else { panic!() };
    let chats = staged_chats(&stage);
    assert!(chats[0]["file"].is_null() && chats[0]["account"].is_null());
    let core = open_offline(&places[0], stage.path().join("core.db")).unwrap();
    let desk = deckhand_core::sessions::stored_desk(core.model());
    assert_eq!(desk.dormant.len(), 2);
    assert!(desk.dormant.values().all(|t| matches!(t, deckhand_core::sessions::Dormant::Agent { directory: None, fork_from: None, .. })));
    assert!(!harness::may_resume(core.model(), &deckhand_protocol::id::ConversationId::named("unknown").unwrap()));
    for name in ["history.account", "history.transcript", "session_dir", "home.fork_from"] {
        assert!(report.workspace.skipped.iter().any(|s| s.what == name), "{name}");
    }
}

#[test]
fn restored_session_paths_are_bound_until_publication() {
    for path in ["fork", "dir", "file", "past", "expanded"] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let home = root.join("home");
        fs::create_dir_all(home.join("safe")).unwrap();
        fs::create_dir_all(home.join(".ssh")).unwrap();
        let link = home.join(path);
        symlink(home.join("safe"), &link).unwrap();
        let places = write_workspace_pair(
            &root,
            json!({"v":1,"home":{"pi_session_id":"atlas","fork_from":home.join("fork")},
            "open_sessions":[{"pi_session_id":"main","cwd":home.join("project"),"session_dir":home.join("dir"),"tabs":[{"kind":"pi"}]}],
            "claude_sessions":[{"id":"old","project":home.join("past"),"transcript":home.join("file")}],"sidebar":{"expanded":[home.join("expanded")]}}),
            None,
        );
        let mut world = QuietWorld;
        let report = look::check(&places, &mut world).unwrap();
        let sw = stop::stop(&places, &report, 16 << 20, &mut world).unwrap();
        let stage = sw.verified_stage().unwrap();
        assert!(matches!(import_workspace_and_settings(&stage).unwrap(), WorkspaceSettingsOutcome::Imported(_)));
        drop(stage);
        fs::remove_file(&link).unwrap();
        symlink(home.join(".ssh"), &link).unwrap();
        assert!(publish::publish(sw).is_err(), "{path} escaped ownership verification");
    }
}

#[test]
fn restored_recovery_holds_only_the_oversized_journal_before_install() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    make_fixture(&root, None);
    let places = places_pair(&root);
    let mut v1 = read::read(&places[0]);
    let files = &mut v1.recovery.as_mut().unwrap().it;
    let mut large = files[0].clone();
    large.name = "large.djr".into();
    large.holds.as_mut().unwrap().it.text = "x".repeat((8 << 20) + 1);
    files.push(large);
    let count = files.len() - 1;
    let core = open_offline(&places[0], root.join("synthetic.db")).unwrap();
    let mut paths = vec![];
    let (report, copies) = super::recovery::prepare(core.model(), &v1, &mut paths).unwrap();
    assert_eq!((report.copies, copies.len(), paths.len()), (count, count, count));
    assert!(report.names.contains(&"recovery/large.djr".to_owned()));
}

#[test]
fn restored_domain_rows_never_take_launch_authority() {
    use deckhand_core::{
        model::place::Words,
        sessions::{self, Arrangement, Dormant, PastChat, RestoredSession, RestoredTab, Side},
    };
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let places = write_workspace_pair(&root, json!({"v":1}), None);
    let mut core = open_offline(&places[0], root.join("synthetic.db")).unwrap();
    let folder = Place::new(root.join("home/project").to_str().unwrap()).unwrap();
    let harness = HarnessId::new("codex").unwrap();
    for (arg, by_user) in [("--no-alt-screen", true), ("--dangerously-bypass-approvals-and-sandbox", false), ("--no-daemon", false)] {
        let chosen = harness::Chosen { by_user, flags: vec![arg.into()], ..harness::Chosen::default() };
        let before = sessions::stored_desk(core.model());
        let result = core
            .try_unit(|cx| {
                let past = PastChat {
                    conversation: deckhand_protocol::id::ConversationId::named("old").unwrap(),
                    harness: harness.clone(),
                    account: None,
                    file: None,
                    folder: folder.clone(),
                    project: None,
                    changed: cx.now().wall,
                    chosen: chosen.clone(),
                    name: Words::new(""),
                    named: false,
                };
                let tab = RestoredTab {
                    title: Words::new(""),
                    content: Dormant::Agent { harness: harness.clone(), conversation: None, folder: folder.clone(), account: None, chosen: Box::new(chosen), directory: None, fork_from: None },
                    pane: 0,
                    side: Side::Main,
                    shown: true,
                    focused: true,
                    stays: true,
                };
                let session = RestoredSession { atlas: false, files_only: false, at: None, main: Arrangement::Pane(0), files: None, tabs: vec![tab] };
                Ok((sessions::brings_chat(cx, past).is_err(), sessions::brings_session(cx, session).is_err()))
            })
            .unwrap()
            .unwrap();
        assert_eq!(result, (true, true));
        assert_eq!(sessions::stored_desk(core.model()), before);
    }
}
