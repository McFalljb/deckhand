use std::fs;
use std::path::Path;
use std::process::Command;

use deckhand_core::harness;
use deckhand_core::memory;
use deckhand_core::policy;
use deckhand_core::settings::Settings;
use deckhand_core::updates;
use deckhand_os::places::Folders;
use deckhand_protocol::{
    caller::AgentRole,
    command::desk::{FolderKind, NoticeKind},
    policy::{Act, Decision, Level},
    settings::{Appearance, CloseRule, NoticeSound, NotifyWhen, Setting, TabKind, TextSize},
    text::HarnessId,
};
use serde_json::{Value, json};

use super::notes::open_offline;
use super::settings::{SettingsImportReport, UpdateChecksOutcome, build_v1_policy};
use super::{WorkspaceSettingsOutcome, import_workspace_and_settings};
use crate::import_v1::{Places, read};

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

fn write_workspace(root: &Path, ws: Value, update: Option<&str>) -> Places {
    fs::create_dir_all(root.join("home")).unwrap();
    fs::create_dir_all(root.join("data")).unwrap();
    fs::write(root.join("data/workspace.json"), ws.to_string()).unwrap();
    if let Some(up) = update {
        fs::write(root.join("data/update.json"), up).unwrap();
    }
    places_of(root)
}

fn find_setting(settings: &[Setting], pred: impl Fn(&Setting) -> bool) -> Option<&Setting> {
    settings.iter().find(|s| pred(s))
}

#[test]
fn settings_defaults_explicit_older_workspace_and_folders() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();

    // 1. Omitted theme & appearance preserve v1's wire defaults (standard / system) and record defaults_used,
    //    distinct from unreadable fields.
    {
        let dir = root.join("defaults");
        let ws = json!({
            "v": 1,
            "projects": [],
            "settings": {
                "terminal_text_size": 14,
                "reduce_motion": true,
                "dim_panes": false,
                "keep_sessions": false,
                "tidy_projects": false,
                "notify": false,
                "bell": {"os": false, "errors": false, "dock": false},
                "setup_seen": true
            }
        });
        let places = write_workspace(&dir, ws, None);
        let v1 = read::read(&places);
        let stage = dir.join("stage");
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&places, &v1, &stage).unwrap() else {
            panic!("expected import");
        };
        assert!(report.settings.unreadable.is_empty());
        assert!(report.settings.defaults_used.iter().any(|d| d.contains("theme -> standard")));
        assert!(report.settings.defaults_used.iter().any(|d| d.contains("appearance -> system")));
        assert_eq!(report.settings.update_checks, UpdateChecksOutcome::DefaultOn);
        assert!(report.settings.setup_seen);

        let reopened = open_offline(&places, stage.join("core.db")).unwrap();
        let see = deckhand_core::views::See { model: reopened.model(), who: &deckhand_protocol::caller::Caller::UserHere {}, client: None };
        let view = deckhand_core::settings::settings(&see);
        assert_eq!(find_setting(&view.settings.0, |s| matches!(s, Setting::Theme(_))), Some(&Setting::Theme(deckhand_protocol::text::Line::cleaned("standard"))));
        assert_eq!(find_setting(&view.settings.0, |s| matches!(s, Setting::Appearance(_))), Some(&Setting::Appearance(Appearance::System)));
        assert_eq!(find_setting(&view.settings.0, |s| matches!(s, Setting::TerminalTextSize(_))), Some(&Setting::TerminalTextSize(0)));
        assert_eq!(find_setting(&view.settings.0, |s| matches!(s, Setting::ReduceMotion(_))), Some(&Setting::ReduceMotion(true)));
        assert_eq!(find_setting(&view.settings.0, |s| matches!(s, Setting::DimPanes(_))), Some(&Setting::DimPanes(false)));
        assert!(!reopened.model()[Settings].keeps_sessions());
        assert!(!deckhand_core::settings::tidies_projects(reopened.model()));
        assert!(!reopened.model()[Settings].atlas_notifies());
        // Legacy bell.os: false suppressed banners across all groups; errors: false without macos silenced sound too.
        assert_eq!(reopened.model()[Settings].notifies(NoticeKind::Waiting).system, NotifyWhen::Never);
        let err_by = reopened.model()[Settings].notifies(NoticeKind::Error);
        assert!(!err_by.bell && err_by.system == NotifyWhen::Never && err_by.sound == NoticeSound::None);
        assert!(updates::checks_enabled(reopened.model()));
        assert!(harness::setup_seen(reopened.model()));
    }

    // 2. Fixture variants: workspace-older (notes_dir + learning_paused), main-folder-none, memory-folder-set.
    make_each(&root, &["workspace-older", "main-folder-none", "memory-folder-set"]);
    {
        let dir = root.join("workspace-older");
        let places = places_of(&dir);
        let v1 = read::read(&places);
        let stage = dir.join("stage");
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&places, &v1, &stage).unwrap() else {
            panic!("workspace-older should import");
        };
        assert_eq!(report.settings.memory_enabled, Some(false), "older learning_paused must win");
        assert!(report.settings.main_folder.is_some());
        let reopened = open_offline(&places, stage.join("core.db")).unwrap();
        let see = deckhand_core::views::See { model: reopened.model(), who: &deckhand_protocol::caller::Caller::UserHere {}, client: None };
        let mut sv = deckhand_core::settings::settings(&see);
        memory::in_settings(&see, &mut sv);
        assert!(!sv.memory_on);
        assert!(harness::folder(reopened.model(), FolderKind::Main).is_some());
    }
    {
        let dir = root.join("main-folder-none");
        let places = places_of(&dir);
        let v1 = read::read(&places);
        let stage = dir.join("stage");
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&places, &v1, &stage).unwrap() else {
            panic!("main-folder-none should import");
        };
        assert_eq!(report.settings.main_folder, None);
        let reopened = open_offline(&places, stage.join("core.db")).unwrap();
        assert_eq!(harness::folder(reopened.model(), FolderKind::Main), None);
        assert!(harness::folder(reopened.model(), FolderKind::Chats).is_some());
    }
    {
        let dir = root.join("memory-folder-set");
        let places = places_of(&dir);
        let v1 = read::read(&places);
        let stage = dir.join("stage");
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&places, &v1, &stage).unwrap() else {
            panic!("memory-folder-set should import");
        };
        assert!(report.settings.folder_overrides.contains_key(&FolderKind::Memory));
        let reopened = open_offline(&places, stage.join("core.db")).unwrap();
        assert_eq!(harness::folder(reopened.model(), FolderKind::Memory), report.settings.folder_overrides.get(&FolderKind::Memory).cloned());
    }
}

#[test]
fn confirm_close_mapping_and_fail_safe_on_corrupt_or_unknown() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();

    // 1. Valid v1 mapping (claude -> all agents, pi -> harness: pi, plus shell/editor/etc.) + unknown rule & unsupported kind.
    {
        let dir = root.join("partial");
        let ws = json!({
            "v": 1,
            "projects": [],
            "settings": {
                "theme": "study06",
                "appearance": "light",
                "text_size": "medium",
                "terminal_text_size": 999,
                "confirm_close": {
                    "claude": "never",
                    "pi": "always",
                    "shell": "bogus_rule",
                    "editor": 42,
                    "atlas_view": "never"
                }
            }
        });
        let places = write_workspace(&dir, ws, None);
        let v1 = read::read(&places);
        let stage = dir.join("stage");
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&places, &v1, &stage).unwrap() else {
            panic!("expected import");
        };
        assert!(report.settings.unsupported.iter().any(|u| u.what.contains("atlas_view")));
        assert!(report.settings.unsupported.iter().any(|u| u.what.contains("bogus_rule")));
        assert!(report.settings.unsupported.iter().any(|u| u.what.contains("terminal_text_size")));
        assert!(report.settings.unreadable.iter().any(|u| u.what.contains("confirm_close.editor")));

        let reopened = open_offline(&places, stage.join("core.db")).unwrap();
        let st = &reopened.model()[Settings];
        assert_eq!(st.colours(), ("deckhand", true));
        let pi = HarnessId::new("pi").unwrap();
        let codex = HarnessId::new("codex").unwrap();
        assert_eq!(st.asks_to_close(TabKind::Agent, Some(&codex)), CloseRule::Never);
        assert_eq!(st.asks_to_close(TabKind::Agent, Some(&pi)), CloseRule::Always);
        // Both unknown rule ("bogus_rule") and corrupt type (42) fail safe to Always!
        assert_eq!(st.asks_to_close(TabKind::Shell, None), CloseRule::Always);
        assert_eq!(st.asks_to_close(TabKind::Editor, None), CloseRule::Always);
        let see = deckhand_core::views::See { model: reopened.model(), who: &deckhand_protocol::caller::Caller::UserHere {}, client: None };
        let view = deckhand_core::settings::settings(&see);
        assert_eq!(find_setting(&view.settings.0, |s| matches!(s, Setting::TextSize(_))), Some(&Setting::TextSize(TextSize::Medium)));
    }

    // 2. Entire confirm_close map corrupt -> every mapped tab kind fails safe to Always.
    {
        let dir = root.join("corrupt_all");
        let ws = json!({
            "v": 1,
            "projects": [],
            "settings": { "confirm_close": "never" }
        });
        let places = write_workspace(&dir, ws, None);
        let v1 = read::read(&places);
        let stage = dir.join("stage");
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&places, &v1, &stage).unwrap() else {
            panic!("expected import");
        };
        assert!(report.settings.unreadable.iter().any(|u| u.what.contains("settings.confirm_close")));
        let reopened = open_offline(&places, stage.join("core.db")).unwrap();
        let st = &reopened.model()[Settings];
        let pi = HarnessId::new("pi").unwrap();
        for (kind, harness) in [
            (TabKind::Agent, None),
            (TabKind::Agent, Some(&pi)),
            (TabKind::Shell, None),
            (TabKind::Editor, None),
            (TabKind::Changes, None),
            (TabKind::Markdown, None),
            (TabKind::Browser, None),
            (TabKind::App, None),
        ] {
            assert_eq!(st.asks_to_close(kind, harness), CloseRule::Always, "{kind:?} must fail safe to Always");
        }
    }
}

#[test]
fn policy_authority_never_broader_than_intended_and_zero_old_approvals() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();

    for (name, settings_json, end_to_end) in [
        ("bad_level", json!({"permission_level": "godmode"}), true),
        ("corrupt_level", json!({"permission_level": 7}), false),
        ("bad_dial", json!({"permission_level": "free", "dial_atlas_memory": "unrestricted"}), false),
        ("corrupt_dial", json!({"permission_level": "free", "dial_atlas_skills": true}), false),
        ("corrupt_confirm", json!({"permission_level": "free", "confirm": "auto"}), false),
        ("corrupt_caller", json!({"permission_level": "free", "confirm": {"control": "auto"}}), false),
        ("bad_mode", json!({"permission_level": "free", "confirm": {"control": {"delete": "always_allow"}}}), false),
        ("corrupt_mode", json!({"permission_level": "free", "confirm": {"control": {"delete": true}}}), true),
    ] {
        let dir = root.join(name);
        let ws = json!({
            "v": 1,
            "projects": [],
            "settings": settings_json
        });
        let places = write_workspace(&dir, ws, None);
        let v1 = read::read(&places);
        let here = v1.workspace.as_ref().unwrap();
        let mut rpt = SettingsImportReport::default();
        let policy = build_v1_policy(&here.it.settings, &here.lost, &mut rpt);
        assert!(!rpt.unreadable.is_empty() || !rpt.unsupported.is_empty(), "{name}: must report unreadable or unsupported policy entry");
        if matches!(name, "bad_level" | "corrupt_level" | "bad_dial" | "corrupt_dial" | "corrupt_confirm") {
            assert_eq!(policy.level, Level::Strict, "{name}: must tighten to Strict");
        }
        if matches!(name, "corrupt_confirm" | "corrupt_caller" | "bad_mode" | "corrupt_mode") {
            assert_eq!(policy.roles[&AgentRole::Atlas].acts[&Act::Delete], Decision::Ask, "{name}: delete must tighten to Ask");
        }
        if end_to_end {
            let stage = dir.join("stage");
            let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&places, &v1, &stage).unwrap() else {
                panic!("{name}: expected import");
            };
            assert_eq!(report.settings.standing_approvals_imported, 0);
            let reopened = open_offline(&places, stage.join("core.db")).unwrap();
            let stored = policy::stored_policies(reopened.model());
            assert!(stored.approvals.is_empty(), "{name}: no standing approvals may be imported");
            assert_eq!(stored.everywhere, policy, "{name}: persisted policy must match converted policy");
        }
    }

    // 2. Monotonicity check: corrupting any policy field on top of a clean Free workspace NEVER broadens any decision.
    let clean_ws = json!({
        "v": 1,
        "projects": [],
        "settings": {
            "permission_level": "free",
            "confirm": {
                "control": {"tab_close": "auto", "delete": "auto"},
                "panel": {"open_link": "auto"}
            }
        }
    });
    let clean_places = write_workspace(&root.join("mono_clean"), clean_ws.clone(), None);
    let clean_v1 = read::read(&clean_places);
    let clean_here = clean_v1.workspace.as_ref().unwrap();
    let clean_policy = build_v1_policy(&clean_here.it.settings, &clean_here.lost, &mut SettingsImportReport::default());

    for (idx, mutation) in [
        json!({"permission_level": "unknown"}),
        json!({"dial_mods": "unknown"}),
        json!({"dial_atlas_memory": 123}),
        json!({"dial_atlas_skills": false}),
        json!({"confirm": {"control": {"delete": "unknown"}}}),
        json!({"confirm": {"control": 99}}),
        json!({"confirm": []}),
    ]
    .into_iter()
    .enumerate()
    {
        let mut mutated = clean_ws.clone();
        for (k, v) in mutation.as_object().unwrap() {
            mutated["settings"][k] = v.clone();
        }
        let m_places = write_workspace(&root.join(format!("mono_{idx}")), mutated, None);
        let m_v1 = read::read(&m_places);
        let m_here = m_v1.workspace.as_ref().unwrap();
        let mut rpt = SettingsImportReport::default();
        let m_policy = build_v1_policy(&m_here.it.settings, &m_here.lost, &mut rpt);
        // `m_policy.both(&clean_policy) == m_policy` proves m_policy is strictly <= clean_policy everywhere!
        assert_eq!(m_policy.both(&clean_policy), m_policy, "mutation {idx} broadened authority!");
    }
}

#[test]
fn memory_prefs_links_update_checks_and_limits_bad_distinguish_default_from_unreadable() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();

    // 1. Memory links validation + fail-safe atlas_learns on corrupt + update.json explicit true/false/unreadable.
    {
        let dir = root.join("mem_upd");
        let main = dir.join("home/deckhand");
        let chats = main.join("chats");
        let a = dir.join("home/work/a");
        let b = dir.join("home/work/b");
        let secret = dir.join("home/.ssh");
        let ws = json!({
            "v": 1,
            "projects": [{"cwd": a}, {"cwd": b}],
            "settings": {
                "home_dir": main,
                "atlas_learns": "yes",
                "memory_fts_retention_days": -5,
                "memory_project_links": [
                    {"a": a, "b": b},
                    {"a": a, "b": a},
                    {"a": a, "b": chats},
                    {"a": a, "b": secret}
                ]
            }
        });
        // Corrupt update.json checks field -> must fail safe to OFF and hold update_checks.
        let places = write_workspace(&dir, ws, Some(r#"{"checks": "nope"}"#));
        let v1 = read::read(&places);
        let stage = dir.join("stage");
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&places, &v1, &stage).unwrap() else {
            panic!("expected import");
        };
        assert_eq!(report.settings.memory_enabled, Some(false), "corrupt atlas_learns fails safe to false");
        assert_eq!(report.settings.memory_links, 1, "only valid (a, b) link accepted");
        assert!(report.settings.unsupported.iter().any(|u| u.why.contains("itself")));
        assert!(report.settings.unsupported.iter().any(|u| u.why.contains("Chats")));
        assert!(report.settings.unsupported.iter().any(|u| u.why.contains("credential")));
        assert!(report.settings.unsupported.iter().any(|u| u.what.contains("memory_fts_retention_days")));
        assert_eq!(report.settings.update_checks, UpdateChecksOutcome::HeldOffUnreadable);
        assert_eq!(report.settings.held.get("update_checks").map(String::as_str), Some("update.json"));
        assert!(report.all_names().iter().any(|n| n == "update.json"));

        let reopened = open_offline(&places, stage.join("core.db")).unwrap();
        assert!(!updates::checks_enabled(reopened.model()));
        assert_eq!(memory::linked_pairs(reopened.model()).len(), 1);
    }

    // 1b. Explicit update.json {"checks": true} imports as Imported(true).
    {
        let dir = root.join("upd_true");
        let places = write_workspace(&dir, json!({"v": 1, "projects": [], "settings": {}}), Some(r#"{"checks": true}"#));
        let v1 = read::read(&places);
        let stage = dir.join("stage");
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&places, &v1, &stage).unwrap() else {
            panic!("expected import");
        };
        assert_eq!(report.settings.update_checks, UpdateChecksOutcome::Imported(true));
        let reopened = open_offline(&places, stage.join("core.db")).unwrap();
        assert!(updates::checks_enabled(reopened.model()));
    }

    // 2. Fixture variants: update-cut (fail safe off), update-types (fail safe off), settings-limits-bad (goes on, holds jobs).
    make_each(&root, &["update-cut", "update-types", "settings-limits-bad"]);
    for name in ["update-cut", "update-types"] {
        let dir = root.join(name);
        let places = places_of(&dir);
        let v1 = read::read(&places);
        let stage = dir.join("stage");
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&places, &v1, &stage).unwrap() else {
            panic!("{name} should import with update_checks held off");
        };
        assert_eq!(report.settings.update_checks, UpdateChecksOutcome::HeldOffUnreadable, "{name}");
        assert_eq!(report.settings.held.get("update_checks").map(String::as_str), Some("update.json"), "{name}");
        assert!(report.all_names().iter().any(|n| n == "update.json"), "{name}");
        let reopened = open_offline(&places, stage.join("core.db")).unwrap();
        assert!(!updates::checks_enabled(reopened.model()), "{name}: auto-checks must be off");
    }

    {
        let dir = root.join("settings-limits-bad");
        let places = places_of(&dir);
        let v1 = read::read(&places);
        let stage = dir.join("stage");
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&places, &v1, &stage).unwrap() else {
            panic!("settings-limits-bad should import non-job settings and hold jobs");
        };
        assert_eq!(report.workspace.projects_listed, 6);
        assert_eq!(report.settings.held.get("jobs").map(String::as_str), Some("workspace.json"));
        assert!(report.all_names().iter().any(|n| n == "workspace.json"));
        assert!(report.settings.unreadable.iter().any(|u| u.what.contains("job_limits")));
    }
}
