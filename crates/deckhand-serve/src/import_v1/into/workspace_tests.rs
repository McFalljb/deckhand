use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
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
use super::{WorkspaceSettingsOutcome, import_workspace_and_settings};
use crate::import_v1::{Places, read};

type TreeImage = BTreeMap<PathBuf, (u32, i64, i64, Vec<u8>)>;

struct ChmodRestore(Vec<(PathBuf, u32)>);
impl Drop for ChmodRestore {
    fn drop(&mut self) {
        for (p, mode) in &self.0 {
            let _ = fs::set_permissions(p, fs::Permissions::from_mode(*mode));
        }
    }
}

fn make_fixture(dir: &Path, variant: Option<&str>) -> Value {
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

fn make_each(dir: &Path, variants: &[&str]) {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/import-v1/make.py");
    let mut cmd = Command::new("python3");
    cmd.env("HOME", dir).arg("-B").arg(&script).arg(dir).arg("--each").args(variants);
    let out = cmd.output().expect("run make.py --each");
    assert!(out.status.success(), "make.py --each failed: {}", String::from_utf8_lossy(&out.stderr));
}

fn places_of(root: &Path) -> Places {
    let scratch = root.join("scratch");
    fs::create_dir_all(&scratch).unwrap();
    let data = root.join("data");
    Places::new(&root.join("home"), Folders { run: data.join("run"), data }, vec![], &scratch)
}

fn write_workspace(root: &Path, ws: Value, update: Option<Value>) -> Places {
    fs::create_dir_all(root.join("home")).unwrap();
    fs::create_dir_all(root.join("data")).unwrap();
    fs::write(root.join("data/workspace.json"), ws.to_string()).unwrap();
    if let Some(up) = update {
        fs::write(root.join("data/update.json"), up.to_string()).unwrap();
    }
    places_of(root)
}

fn snapshot_tree(root: &Path) -> TreeImage {
    fn walk(dir: &Path, out: &mut TreeImage) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for p in paths {
            let Ok(meta) = p.symlink_metadata() else { continue };
            if meta.is_symlink() {
                let target = fs::read_link(&p).map(|t| t.to_string_lossy().into_owned().into_bytes()).unwrap_or_default();
                out.insert(p, (meta.mode(), meta.mtime(), meta.mtime_nsec(), target));
            } else if meta.is_dir() {
                out.insert(p.clone(), (meta.mode(), meta.mtime(), meta.mtime_nsec(), vec![]));
                walk(&p, out);
            } else if meta.is_file() {
                let bytes = fs::read(&p).unwrap_or_default();
                out.insert(p, (meta.mode(), meta.mtime(), meta.mtime_nsec(), bytes));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, &mut out);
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
    let places = places_of(&root);

    let before_data = snapshot_tree(&root.join("data"));
    let before_home = snapshot_tree(&root.join("home"));

    let v1 = read::read(&places);
    let stage = root.join("stage");
    let outcome = import_workspace_and_settings(&places, &v1, &stage).expect("stage import");
    let WorkspaceSettingsOutcome::Imported(report) = outcome else {
        panic!("expected whole fixture to import cleanly");
    };

    // v1 trees remain byte-, mode-, and mtime-identical.
    assert_tree_untouched(&before_data, &snapshot_tree(&root.join("data")), "data");
    assert_tree_untouched(&before_home, &snapshot_tree(&root.join("home")), "home");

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
    assert!(report.workspace.deferred.iter().any(|d| d.contains("sidebar.pinned_projects")));
    assert!(report.workspace.deferred.iter().any(|d| d.contains("dry_docks.json")));
    assert!(report.settings.deferred.iter().any(|d| d.contains("agent_name")));
    assert!(report.settings.deferred.iter().any(|d| d.contains("job_limits")));

    // Reopen committed SQLite store and verify every staged value directly from disk.
    let reopened = open_offline(&places, stage.join("core.db")).unwrap();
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
fn deterministic_ids_forgotten_precedence_and_ownership_refusals() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let main = root.join("home/deckhand");
    let chats = main.join("chats");
    let p_alpha = root.join("home/work/alpha");
    let p_beta = root.join("home/work/beta");
    let p_gone = root.join("home/work/gone");
    let p_secret = root.join("home/.ssh/keys");

    let ws = json!({
        "v": 1,
        "projects": [
            {"cwd": p_alpha, "name": "  Alpha  ", "added": true},
            {"cwd": p_alpha, "name": "Duplicate"},
            {"cwd": p_beta, "name": "Beta", "added": false},
            {"cwd": chats, "name": "Not A Project", "added": true},
            {"cwd": p_secret, "name": "Secret", "added": true}
        ],
        "selected_project": p_alpha,
        "sidebar": {
            "hidden_projects": [p_alpha, root.join("home/work/unlisted")]
        },
        "settings": {
            "home_dir": main,
            "forgotten_projects": [
                {"cwd": p_beta, "name": "Beta Forgotten", "added": true},
                {"cwd": p_gone, "name": "Gone Only", "added": false}
            ]
        }
    });
    let places = write_workspace(&root, ws, None);
    let v1 = read::read(&places);

    let stage1 = root.join("stage1");
    let stage2 = root.join("stage2");
    let WorkspaceSettingsOutcome::Imported(r1) = import_workspace_and_settings(&places, &v1, &stage1).unwrap() else {
        panic!("expected import");
    };
    let WorkspaceSettingsOutcome::Imported(r2) = import_workspace_and_settings(&places, &v1, &stage2).unwrap() else {
        panic!("expected import");
    };

    // Deterministic fresh IDs across repeated conversions.
    assert_eq!(r1.workspace.project_ids, r2.workspace.project_ids);
    assert_eq!(r1.workspace.projects_listed, 1);
    assert_eq!(r1.workspace.projects_forgotten, 2);
    assert_eq!(r1.workspace.projects_hidden, 1);
    assert_eq!(r1.workspace.selected_project, r1.workspace.project_ids.get(&Place::new(p_alpha.to_str().unwrap()).unwrap()).copied());

    // Chats, secret path, duplicate, and unmatched hidden entry are all refused & reported.
    assert!(r1.workspace.skipped.iter().any(|s| s.what.contains("chats")));
    assert!(r1.workspace.skipped.iter().any(|s| s.what.contains(".ssh")));
    assert!(r1.workspace.skipped.iter().any(|s| s.why.contains("duplicate")));
    assert!(r1.workspace.skipped.iter().any(|s| s.what.contains("unlisted")));

    // Verify reopened rows: beta became forgotten (v1 projects_drop_forgotten), alpha kept trimmed name & hidden.
    let reopened = open_offline(&places, stage1.join("core.db")).unwrap();
    let stored = workspace::stored_projects(reopened.model());
    let alpha = stored.iter().find(|p| p.folder == Place::new(p_alpha.to_str().unwrap()).unwrap()).unwrap();
    assert_eq!(alpha.name.as_ref().map(|l| l.as_str()), Some("Alpha"));
    assert!(alpha.by_hand && alpha.hidden && !alpha.forgotten);
    let beta = stored.iter().find(|p| p.folder == Place::new(p_beta.to_str().unwrap()).unwrap()).unwrap();
    assert_eq!(beta.name.as_ref().map(|l| l.as_str()), Some("Beta Forgotten"));
    assert!(beta.forgotten && !beta.hidden);
    let gone = stored.iter().find(|p| p.folder == Place::new(p_gone.to_str().unwrap()).unwrap()).unwrap();
    assert!(gone.forgotten && !gone.by_hand);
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
    let places = write_workspace(&root, ws, None);
    let v1 = read::read(&places);
    let stage = root.join("stage");
    let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&places, &v1, &stage).unwrap() else {
        panic!("expected import");
    };

    assert_eq!(report.workspace.recent_folders, 2);
    assert_eq!(report.workspace.tree_roots, 1);
    assert_eq!(report.workspace.expanded_trees, 1);
    assert_eq!(report.workspace.hides_ignored, Some(true));
    // Invalid expanded paths, equal checkout, project-in-recent, and secret folder all skipped/reported.
    assert!(report.workspace.skipped.iter().any(|s| s.what.contains("../escape")));
    assert!(report.workspace.skipped.iter().any(|s| s.what.contains(".git/hooks")));
    assert!(report.workspace.skipped.iter().any(|s| s.what.contains(".aws")));
    assert!(report.workspace.skipped.iter().any(|s| s.why.contains("equals base")));

    let reopened = open_offline(&places, stage.join("core.db")).unwrap();
    let who = Caller::UserHere {};
    let see = deckhand_core::views::See { model: reopened.model(), who: &who, client: None };
    let recent = workspace::recent_folders(&see);
    // Newest-first order preserved.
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
        let places = places_of(&dir);
        let v1 = read::read(&places);
        let stage = dir.join("stage");
        let outcome = import_workspace_and_settings(&places, &v1, &stage).expect("gate returns Stopped, not error");
        let WorkspaceSettingsOutcome::Stopped(stop) = outcome else {
            panic!("{name}: expected workspace gate to stop, got {outcome:?}");
        };
        assert!(!stage.exists(), "{name}: stage directory must not be created when stopped");
        if name.starts_with("workspace-set-aside") {
            assert!(stop.names.iter().any(|n| n.starts_with("workspace.json.bad-")), "{name}: must name aside file, got {:?}", stop.names);
        } else {
            assert!(stop.names.iter().any(|n| n == "workspace.json"), "{name}: must name workspace.json, got {:?}", stop.names);
        }
    }

    // Missing workspace.json also stops without creating stage.
    let missing_root = root.join("missing-ws");
    fs::create_dir_all(missing_root.join("home")).unwrap();
    fs::create_dir_all(missing_root.join("data")).unwrap();
    let places = places_of(&missing_root);
    let v1 = read::read(&places);
    let stage = missing_root.join("stage");
    let WorkspaceSettingsOutcome::Stopped(stop) = import_workspace_and_settings(&places, &v1, &stage).unwrap() else {
        panic!("missing workspace.json must stop");
    };
    assert!(stop.names.iter().any(|n| n == "workspace.json"));
    assert!(!stage.exists());
}

#[test]
fn workspace_set_aside_old_linked_and_unreadable_workspace_ids_go_on_with_reports() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    make_each(&root, &["workspace-set-aside-old", "workspace-linked", "workspace-ids-cut"]);

    // 1. Old set-aside beside full newer workspace: imports cleanly and names the aside file.
    {
        let dir = root.join("workspace-set-aside-old");
        let places = places_of(&dir);
        let v1 = read::read(&places);
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&places, &v1, &dir.join("stage")).unwrap() else {
            panic!("workspace-set-aside-old should import");
        };
        assert_eq!(report.workspace.projects_listed, 6);
        assert!(report.workspace.aside_kept.iter().any(|n| n.starts_with("workspace.json.bad-")));
        assert!(report.all_names().iter().any(|n| n.starts_with("workspace.json.bad-")));
    }

    // 2. Symlinked workspace.json: v1 follows it, so import succeeds.
    {
        let dir = root.join("workspace-linked");
        let places = places_of(&dir);
        let v1 = read::read(&places);
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&places, &v1, &dir.join("stage")).unwrap() else {
            panic!("workspace-linked should import");
        };
        assert_eq!(report.workspace.projects_listed, 6);
    }

    // 3. Unreadable workspace-ids.json: workspace still imports, workspace-ids.json is named & reported.
    {
        let dir = root.join("workspace-ids-cut");
        let places = places_of(&dir);
        let v1 = read::read(&places);
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&places, &v1, &dir.join("stage")).unwrap() else {
            panic!("workspace-ids-cut should still import workspace");
        };
        assert_eq!(report.workspace.projects_listed, 6);
        assert!(report.workspace.source_workspace_ids.is_empty());
        assert!(report.all_names().iter().any(|n| n == "workspace-ids.json"));
        assert!(report.workspace.unreadable.iter().any(|u| u.what == "workspace-ids.json"));
    }
}

#[test]
fn private_destination_refused_and_unit_refusal_is_atomic() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let main = root.join("home/deckhand");
    let proj = root.join("home/work/harbor");
    fs::create_dir_all(main.join("memory")).unwrap();

    // 1. Stage inside v1's search root (<main>/memory/stage) must be refused before creating anything.
    let ws = json!({
        "v": 1,
        "projects": [{"cwd": proj, "name": "Harbor", "added": true}],
        "settings": {"home_dir": main}
    });
    let places = write_workspace(&root, ws, None);
    let v1 = read::read(&places);
    let bad_stage = main.join("memory/stage");
    let err = import_workspace_and_settings(&places, &v1, &bad_stage).expect_err("private destination inside v1 search root must fail");
    assert!(err.to_string().contains("v1 searches a private destination"));
    assert!(!bad_stage.exists());

    // 2. Atomic no-change when a unit fails:
    //    (a) secret home_dir refuses inside stage_folders,
    //    (b) corrupt unread row in `updates` refuses inside stage_settings_in_unit AFTER workspace::stage_in_unit
    //        added a new project, rolling back the whole unit so pre-existing committed rows stay intact.
    let stage = root.join("stage");
    let WorkspaceSettingsOutcome::Imported(initial) = import_workspace_and_settings(&places, &v1, &stage).unwrap() else {
        panic!("initial stage should succeed");
    };
    let initial_projects = {
        let reopened = open_offline(&places, stage.join("core.db")).unwrap();
        workspace::stored_projects(reopened.model())
    };
    assert_eq!(initial_projects.len(), 1);
    assert_eq!(initial_projects[0].name.as_ref().map(|n| n.as_str()), Some("Harbor"));

    // (a) Secret home_dir (~/.ssh) refuses in stage_folders.
    let bad_root = root.join("bad_home");
    let bad_ws = json!({
        "v": 1,
        "projects": [{"cwd": proj, "name": "Other", "added": true}],
        "settings": {"home_dir": root.join("home/.ssh")}
    });
    let bad_places = write_workspace(&bad_root, bad_ws, None);
    let bad_v1 = read::read(&bad_places);
    let err = import_workspace_and_settings(&bad_places, &bad_v1, &stage).expect_err("secret home_dir must refuse");
    assert!(err.to_string().contains("credential"));
    {
        let reopened = open_offline(&places, stage.join("core.db")).unwrap();
        assert_eq!(workspace::stored_projects(reopened.model()), initial_projects, "failed stage_folders must not change projects");
        assert_eq!(harness::folder(reopened.model(), FolderKind::Main), initial.settings.main_folder);
    }

    // (b) Inject an unreadable (future-schema) JSON row into `update_checks` so `open_offline` succeeds,
    //     `workspace::stage_in_unit` stages a brand-new project ("ShouldRollBack"), and then `brings_checks`
    //     refuses with CoreOutdated. Rollback must leave only "Harbor".
    let conn = rusqlite::Connection::open(stage.join("core.db")).unwrap();
    conn.execute("INSERT OR REPLACE INTO rows (\"table\", key, row) VALUES (?1, ?2, ?3)", ("update_checks", "null", "123")).unwrap();
    drop(conn);

    let extra_proj = root.join("home/work/rollback_me");
    let rollback_root = root.join("rollback_src");
    let rollback_ws = json!({
        "v": 1,
        "projects": [{"cwd": extra_proj, "name": "ShouldRollBack", "added": true}],
        "settings": {"home_dir": main}
    });
    let rollback_places = write_workspace(&rollback_root, rollback_ws, None);
    fs::write(rollback_places.folders.data.join("update.json"), r#"{"checks": false}"#).unwrap();
    let rollback_v1 = read::read(&rollback_places);
    let err = import_workspace_and_settings(&rollback_places, &rollback_v1, &stage).expect_err("unread updates row must refuse unit");
    assert!(err.to_string().contains("update preferences"), "unexpected error: {err}");
    {
        let reopened = open_offline(&places, stage.join("core.db")).unwrap();
        assert_eq!(workspace::stored_projects(reopened.model()), initial_projects, "mid-unit refusal in stage_settings must roll back workspace::stage_in_unit completely");
    }
}
