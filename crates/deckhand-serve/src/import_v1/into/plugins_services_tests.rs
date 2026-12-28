//! Tests for v1 mods->plugins staging, services inventory, mod-state.json, and setup-templates.json.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::PathBuf;

use deckhand_core::model::place::Place;
use deckhand_core::plugins::{self, UnapprovedHold};
use deckhand_core::services;
use deckhand_os::places::Folders;
use deckhand_protocol::{command::library::Inherited, id::ProjectId, which::TemplatePlace};
use serde_json::json;

use super::notes::open_offline;
use super::plugins_services::{
    MOD_STATE_FILE, PluginPackageStatus, SERVICES_FILE, SETUP_TEMPLATES_FILE, StagedSetupTemplates, import_plugins_services_and_templates, prepare_mods, stage_setup_templates, write_staged_plugin,
    write_staged_plugin_at,
};
use crate::import_v1::{Places, read, switch::VerifiedStage};

struct Fixture {
    _temp: tempfile::TempDir,
    places: [Places; 2],
    data: PathBuf,
    project_dir: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::Builder::new().prefix("dh-ps-").tempdir_in(fs::canonicalize("/tmp").unwrap()).unwrap();
        let root = temp.path().canonicalize().unwrap();
        let [home, scratch, project_dir] = ["home", "scratch", "project"].map(|n| root.join(n));
        let [data, old] = deckhand_os::places::data_folders(&home);
        for dir in [&home, &scratch, &data, &project_dir, &root.join("run")] {
            fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).unwrap();
        }
        let places = [(&data, "run"), (&old, "old-run")].map(|(folder, run)| Places::new(&home, Folders { data: folder.clone(), run: root.join(run) }, vec![], &scratch));
        fs::write(data.join("workspace.json"), json!({"v": 1, "projects": []}).to_string()).unwrap();
        Self { _temp: temp, places, data, project_dir }
    }

    fn make_stage<'a>(&'a self, v1: &'a read::V1, generation: u64) -> VerifiedStage<'a> {
        let name = format!("v2.partial-{generation}");
        let stage_dir = self.data.join(&name);
        fs::DirBuilder::new().mode(0o700).create(&stage_dir).unwrap();
        let meta = stage_dir.symlink_metadata().unwrap();
        VerifiedStage::for_test(&self.places, 0, v1, &name, (meta.dev(), meta.ino())).unwrap()
    }
}

fn sample_mod_toml(id: &str) -> String {
    format!("id = \"{id}\"\nversion = \"1.0.0\"\napi = 1\nname = \"{}\"\ncapabilities = [\"display\"]\n", id.to_ascii_uppercase())
}

#[test]
fn mods_to_plugins_stages_identical_bytes_skips_lua_leaves_matching_and_refuses_hash_mismatch() {
    let fx = Fixture::new();

    // 1. Fresh mod: should be staged to `<stage>/plugins/word-count/` with `mod.toml` -> `plugin.toml` identical bytes.
    let wc_dir = fx.data.join("mods/word-count");
    fs::create_dir_all(wc_dir.join("worker")).unwrap();
    let wc_toml = sample_mod_toml("word-count");
    let wc_worker = "export default { onEvent() {} };\n";
    fs::write(wc_dir.join("mod.toml"), &wc_toml).unwrap();
    fs::write(wc_dir.join("worker/main.js"), wc_worker).unwrap();

    // 2. Lua mod: must be skipped and named, never staged.
    let lua_dir = fx.data.join("mods/old-lua");
    fs::create_dir_all(&lua_dir).unwrap();
    fs::write(lua_dir.join("mod.toml"), sample_mod_toml("old-lua")).unwrap();
    fs::write(lua_dir.join("init.lua"), "return {}\n").unwrap();

    // 3. Existing plugin with MATCHING hash: must be left untouched (no stage copy, same inode).
    let match_mod = fx.data.join("mods/same-one");
    let match_existing = fx.data.join("plugins/same-one");
    fs::create_dir_all(&match_mod).unwrap();
    fs::create_dir_all(&match_existing).unwrap();
    let match_toml = sample_mod_toml("same-one");
    fs::write(match_mod.join("mod.toml"), &match_toml).unwrap();
    fs::write(match_existing.join("plugin.toml"), &match_toml).unwrap();
    let existing_match_ino = match_existing.join("plugin.toml").symlink_metadata().unwrap().ino();

    // 4. Existing plugin with DIFFERENT hash: must NEVER be overwritten and must be named!
    let conflict_mod = fx.data.join("mods/custom-one");
    let conflict_existing = fx.data.join("plugins/custom-one");
    fs::create_dir_all(&conflict_mod).unwrap();
    fs::create_dir_all(&conflict_existing).unwrap();
    fs::write(conflict_mod.join("mod.toml"), sample_mod_toml("custom-one")).unwrap();
    let user_plugin_bytes = format!("{}# user edited v2 version\n", sample_mod_toml("custom-one"));
    fs::write(conflict_existing.join("plugin.toml"), &user_plugin_bytes).unwrap();
    let conflict_ino_before = conflict_existing.join("plugin.toml").symlink_metadata().unwrap().ino();

    // mod-state.json with disabled hold on word-count and blamed hold on same-one.
    fs::write(
        fx.data.join(MOD_STATE_FILE),
        json!({
            "v": 1,
            "mods": {
                "word-count": {"hold": "disabled", "archived": false, "last_error": "", "use_count": 3, "error_count_total": 1, "total_ms": 120, "first_seen_ts": 1700000000, "last_used_ts": 1700001000},
                "same-one": {"hold": "blamed", "archived": false, "last_error": "boom", "use_count": 0, "error_count_total": 2, "total_ms": 0, "first_seen_ts": 1700000000, "last_used_ts": 0}
            }
        })
        .to_string(),
    )
    .unwrap();

    let v1 = read::read(&fx.places[0]);
    let stage = fx.make_stage(&v1, 1);
    let report = import_plugins_services_and_templates(&stage, &BTreeMap::new()).unwrap();

    // `<data dir>/mods/` left completely untouched!
    assert_eq!(fs::read_to_string(wc_dir.join("mod.toml")).unwrap(), wc_toml);
    assert!(!wc_dir.join("plugin.toml").exists());

    // `word-count` staged with IDENTICAL bytes as `plugin.toml`.
    assert_eq!(fs::read_to_string(stage.path().join("plugins/word-count/plugin.toml")).unwrap(), wc_toml);
    assert_eq!(fs::read_to_string(stage.path().join("plugins/word-count/worker/main.js")).unwrap(), wc_worker);
    assert!(!stage.path().join("plugins/word-count/mod.toml").exists());

    // Lua mod skipped and named.
    assert_eq!(report.lua_mods_skipped.len(), 1);
    assert_eq!(report.lua_mods_skipped[0].id, "old-lua");
    assert!(report.names.iter().any(|n| n == "mods/old-lua"));
    assert!(!stage.path().join("plugins/old-lua").exists());

    // Existing matching plugin left completely untouched (same inode, not copied to stage).
    assert_eq!(match_existing.join("plugin.toml").symlink_metadata().unwrap().ino(), existing_match_ino);
    assert!(!stage.path().join("plugins/same-one").exists());
    assert!(report.plugins_imported.iter().any(|p| p.id == "same-one" && p.status == PluginPackageStatus::ExistingMatchedUntouched && p.hold == UnapprovedHold::Blame));

    // Existing conflicting plugin NEVER overwritten, untouched inode & bytes, named and held!
    assert_eq!(fs::read_to_string(conflict_existing.join("plugin.toml")).unwrap(), user_plugin_bytes);
    assert_eq!(conflict_existing.join("plugin.toml").symlink_metadata().unwrap().ino(), conflict_ino_before);
    assert!(!stage.path().join("plugins/custom-one").exists());
    assert_eq!(report.plugin_conflicts.len(), 1);
    assert_eq!(report.plugin_conflicts[0].id, "custom-one");
    assert!(report.names.iter().any(|n| n == "plugins/custom-one"));
    assert_eq!(report.held.get("plugin:custom-one").map(String::as_str), Some("plugins/custom-one"));

    // Reopen core.db: ZERO approved plugins, both valid plugins waiting unapproved with preserved holds.
    let reopened = open_offline(&fx.places[0], stage.path().join("core.db")).unwrap();
    reopened.check();
    assert_eq!(plugins::approved_count(reopened.model()), 0);
    let unapproved = plugins::unapproved_plugins(reopened.model());
    assert_eq!(unapproved.len(), 2);
    for row in &unapproved {
        assert!(plugins::current(reopened.model(), &row.id).is_none(), "nothing may run during import");
    }
    assert!(unapproved.iter().any(|r| r.id.local.as_str() == "word-count" && r.hold == UnapprovedHold::User));
    assert!(unapproved.iter().any(|r| r.id.local.as_str() == "same-one" && r.hold == UnapprovedHold::Blame));
}

#[test]
fn services_and_setup_templates_keep_services_unapproved_and_preserve_pinned_revisions() {
    let fx = Fixture::new();

    // Valid service spec on disk + services.json.
    let svc_dir = fx.data.join("services/lamp");
    fs::create_dir_all(&svc_dir).unwrap();
    let svc_toml = format!("name = \"Lamp\"\nargv = [\"/bin/sleep\", \"600\"]\ncwd = \"{}\"\nstart = \"deckhand\"\nrestart = \"on-failure\"\n", fx.project_dir.display());
    fs::write(svc_dir.join("service.toml"), &svc_toml).unwrap();
    fs::write(
        fx.data.join(SERVICES_FILE),
        json!({
            "v": 1,
            "services": [{"id": "u/lamp", "stopped_by_user": true, "restarts": 4}]
        })
        .to_string(),
    )
    .unwrap();

    // setup-templates.json with rev 2 current and rev 1 historical pinned link!
    let proj_str = fx.project_dir.to_string_lossy().into_owned();
    fs::write(
        fx.data.join(SETUP_TEMPLATES_FILE),
        json!({
            "v": 1,
            "templates": [{
                "id": "writer",
                "rev": 2,
                "name": "Writer",
                "harness": "agy",
                "model": "gemini-pro",
                "selections": [{"id": "skill:new-only", "mode": "on"}],
                "provenance": {"created_from": proj_str},
                "history": [{"rev": 1, "selections": [{"id": "skill:old-pinned", "mode": "on"}]}]
            }],
            "links": [
                {"project_id": proj_str, "template_id": "writer", "mode": "pinned", "pinned_rev": 1, "applied_rev": 1, "overrides": []},
                {"project_id": "chats", "template_id": "writer", "mode": "live", "pinned_rev": 0, "applied_rev": 2, "overrides": []}
            ]
        })
        .to_string(),
    )
    .unwrap();

    let proj_place = Place::new(&proj_str).unwrap();
    let pid = ProjectId::here(7);
    let mut project_ids = BTreeMap::new();
    project_ids.insert(proj_place, pid);

    let v1 = read::read(&fx.places[0]);
    let stage = fx.make_stage(&v1, 1);
    let report = import_plugins_services_and_templates(&stage, &project_ids).unwrap();

    // Service spec untouched, reported awaiting approval, ZERO approved services in core.db!
    assert_eq!(fs::read_to_string(svc_dir.join("service.toml")).unwrap(), svc_toml);
    assert_eq!(report.services_awaiting_approval.len(), 1);
    assert_eq!(report.services_awaiting_approval[0].slug, "lamp");
    assert_eq!(report.services_awaiting_approval[0].stopped_by_user, Some(true));
    assert_eq!(report.services_awaiting_approval[0].restarts, 4);
    assert!(report.services_awaiting_approval[0].needs_approval);
    let reopened = open_offline(&fx.places[0], stage.path().join("core.db")).unwrap();
    assert_eq!(services::total_count(reopened.model()), 0, "no service may be approved or started during import");

    // Setup templates staged to `<stage>/setup-templates.json` with pinned historical rev 1 preserved!
    assert_eq!(report.templates_staged, 1);
    assert_eq!(report.template_links_staged, 2);
    assert_eq!(report.pinned_revisions.len(), 1);
    assert_eq!(report.pinned_revisions[0].pinned_rev, 1);
    assert_eq!(report.pinned_revisions[0].choices.len(), 1);
    assert_eq!(report.pinned_revisions[0].choices[0].tool.as_str(), "skill:old-pinned");
    assert_eq!(report.pinned_revisions[0].choices[0].set, Inherited::On);

    let staged_tpls: StagedSetupTemplates = serde_json::from_slice(&fs::read(stage.path().join(SETUP_TEMPLATES_FILE)).unwrap()).unwrap();
    assert_eq!(staged_tpls.rows.len(), 1);
    assert_eq!(staged_tpls.rows[0].harness.as_str(), "antigravity");
    assert_eq!(staged_tpls.rows[0].rev, 2);
    assert_eq!(staged_tpls.links.len(), 2);
    assert!(staged_tpls.links.iter().any(|l| l.place == TemplatePlace::Project(pid) && l.rev == 1 && l.pinned));
    assert!(staged_tpls.links.iter().any(|l| matches!(l.place, TemplatePlace::Chats(_)) && l.rev == 2 && !l.pinned));
}

#[test]
fn unreadable_mod_state_services_and_setup_templates_fail_closed_and_are_named() {
    let fx = Fixture::new();

    // Valid mod and service on disk, but corrupt mod-state.json, services.json, and setup-templates.json.
    let mod_dir = fx.data.join("mods/alpha");
    fs::create_dir_all(&mod_dir).unwrap();
    fs::write(mod_dir.join("mod.toml"), sample_mod_toml("alpha")).unwrap();

    let svc_dir = fx.data.join("services/beta");
    fs::create_dir_all(&svc_dir).unwrap();
    fs::write(svc_dir.join("service.toml"), format!("name = \"Beta\"\nargv = [\"/bin/sleep\", \"1\"]\ncwd = \"{}\"\nstart = \"deckhand\"\nrestart = \"never\"\n", fx.project_dir.display())).unwrap();

    fs::write(fx.data.join(MOD_STATE_FILE), "{broken").unwrap();
    fs::write(fx.data.join(SERVICES_FILE), "{broken").unwrap();
    fs::write(fx.data.join(SETUP_TEMPLATES_FILE), "{broken").unwrap();

    let v1 = read::read(&fx.places[0]);
    let stage = fx.make_stage(&v1, 1);
    let report = import_plugins_services_and_templates(&stage, &BTreeMap::new()).unwrap();

    // None treated as missing/empty; all three named and fail-closed held!
    assert!(!report.mod_state_missing && report.mod_state_unreadable);
    assert!(!report.services_json_missing && report.services_json_unreadable);
    assert!(!report.templates_missing && report.templates_unreadable);
    for file in [MOD_STATE_FILE, SERVICES_FILE, SETUP_TEMPLATES_FILE] {
        assert!(report.names.iter().any(|n| n == file), "missing {file} from report.names: {:?}", report.names);
    }
    assert_eq!(report.held.get("plugin:alpha").map(String::as_str), Some(MOD_STATE_FILE));
    assert_eq!(report.held.get("service:beta").map(String::as_str), Some(SERVICES_FILE));
    assert!(!stage.path().join(SETUP_TEMPLATES_FILE).exists());

    // Stored plugin record is held disabled (fail closed) and unapproved!
    let reopened = open_offline(&fx.places[0], stage.path().join("core.db")).unwrap();
    let unapproved = plugins::unapproved_plugins(reopened.model());
    assert_eq!(unapproved.len(), 1);
    assert_eq!(unapproved[0].hold, UnapprovedHold::User);
    assert_eq!(plugins::approved_count(reopened.model()), 0);
    assert_eq!(services::total_count(reopened.model()), 0);
}

#[test]
fn malformed_mod_with_plugin_toml_directory_is_held_without_aborting_healthy_mods() {
    let fx = Fixture::new();

    // Malformed mod: valid mod.toml PLUS a directory named `plugin.toml/` containing a file.
    let bad_dir = fx.data.join("mods/bad-dir");
    fs::create_dir_all(bad_dir.join("plugin.toml")).unwrap();
    fs::write(bad_dir.join("mod.toml"), sample_mod_toml("bad-dir")).unwrap();
    fs::write(bad_dir.join("plugin.toml/nested.txt"), "conflict\n").unwrap();

    // Healthy sibling mod must still import cleanly.
    let good_dir = fx.data.join("mods/good-one");
    fs::create_dir_all(&good_dir).unwrap();
    fs::write(good_dir.join("mod.toml"), sample_mod_toml("good-one")).unwrap();

    let v1 = read::read(&fx.places[0]);
    let stage = fx.make_stage(&v1, 1);
    let report = import_plugins_services_and_templates(&stage, &BTreeMap::new()).unwrap();

    assert_eq!(report.held.get("plugin:bad-dir").map(String::as_str), Some("mods/bad-dir"));
    assert!(report.names.iter().any(|n| n == "mods/bad-dir"));
    assert!(!stage.path().join("plugins/bad-dir").exists());

    assert_eq!(report.plugins_imported.len(), 1);
    assert_eq!(report.plugins_imported[0].id, "good-one");
    assert!(stage.path().join("plugins/good-one/plugin.toml").is_file());
}

#[test]
fn template_name_with_only_zero_width_chars_is_rejected_after_line_cleaned() {
    let fx = Fixture::new();
    fs::write(
        fx.data.join(SETUP_TEMPLATES_FILE),
        json!({
            "v": 1,
            "templates": [
                {
                    "id": "zw-only",
                    "rev": 1,
                    "name": "\u{200b}\u{feff}",
                    "harness": "pi",
                    "model": "",
                    "selections": []
                },
                {
                    "id": "healthy",
                    "rev": 1,
                    "name": "Clean Name",
                    "harness": "pi",
                    "model": "\u{200b}",
                    "selections": []
                }
            ],
            "links": []
        })
        .to_string(),
    )
    .unwrap();

    let v1 = read::read(&fx.places[0]);
    let stage = fx.make_stage(&v1, 1);
    let report = import_plugins_services_and_templates(&stage, &BTreeMap::new()).unwrap();

    assert!(report.skipped_templates.iter().any(|s| s.what == "zw-only" && s.why.contains("invalid template name")));
    assert!(report.names.iter().any(|n| n == SETUP_TEMPLATES_FILE));
    assert_eq!(report.templates_staged, 1);

    let staged: StagedSetupTemplates = serde_json::from_slice(&fs::read(stage.path().join(SETUP_TEMPLATES_FILE)).unwrap()).unwrap();
    assert_eq!(staged.rows.len(), 1);
    assert_eq!(staged.rows[0].name.as_str(), "Clean Name");
    assert!(!staged.rows[0].name.as_str().trim().is_empty());
    assert!(staged.rows[0].model.is_none(), "zero-width-only model must normalize to None");
}

#[test]
fn stage_pathname_swap_refuses_plugin_and_template_writes_outside_pinned_stage_fd() {
    let fx = Fixture::new();
    let mod_dir = fx.data.join("mods/alpha");
    let expected_toml = sample_mod_toml("alpha");
    fs::create_dir_all(&mod_dir).unwrap();
    fs::write(mod_dir.join("mod.toml"), &expected_toml).unwrap();
    fs::write(
        fx.data.join(SETUP_TEMPLATES_FILE),
        json!({
            "v": 1,
            "templates": [{"id": "writer", "rev": 1, "name": "Writer", "harness": "pi", "model": "", "selections": []}],
            "links": []
        })
        .to_string(),
    )
    .unwrap();

    let v1 = read::read(&fx.places[0]);
    let stage = fx.make_stage(&v1, 1);

    // Prepare the real `alpha` fixture and obtain the pinned stage descriptor BEFORE swapping the pathname.
    let mut prep_rep = super::plugins_services::PluginsServicesReport::default();
    let prepared = prepare_mods(stage.data_root(), &v1, &mut prep_rep).unwrap();
    assert_eq!(prepared.len(), 1);
    let alpha = &prepared[0];
    let stage_fd = stage.verify_stage_dir().unwrap();
    let stage_dev = stage.stage_dev();

    // Swap the stage pathname to a symlink pointing outside the verified stage dir AFTER obtaining `stage_fd`!
    let stage_path = stage.path().to_path_buf();
    let moved_aside = fx.data.join("v2.moved-aside");
    let outside = fx._temp.path().join("outside-target");
    fs::create_dir_all(&outside).unwrap();
    fs::rename(&stage_path, &moved_aside).unwrap();
    std::os::unix::fs::symlink(&outside, &stage_path).unwrap();

    // Invoke the descriptor-only plugin writer body AFTER swapping: it MUST write exact `plugin.toml`
    // bytes through the pinned fd into `moved_aside/plugins/alpha` and NEVER touch `outside/plugins`!
    write_staged_plugin_at(stage_fd, stage_dev, alpha).unwrap();
    assert_eq!(fs::read(moved_aside.join("plugins/alpha/plugin.toml")).unwrap(), expected_toml.as_bytes());
    assert!(!outside.join("plugins").exists());

    // Checked wrappers still refuse after swap and write ZERO bytes outside.
    assert!(write_staged_plugin(&stage, alpha).is_err());
    let mut rep = super::plugins_services::PluginsServicesReport::default();
    assert!(stage_setup_templates(&stage, &BTreeMap::new(), &mut rep).is_err());
    assert!(!outside.join("plugins").exists());
    assert!(!outside.join(SETUP_TEMPLATES_FILE).exists());
}
