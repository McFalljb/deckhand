use deckhand_core::harness;
use deckhand_core::memory;
use deckhand_core::model::place::Place;
use deckhand_core::policy;
use deckhand_core::settings::Settings;
use deckhand_core::updates;
use deckhand_protocol::{
    caller::AgentRole,
    command::desk::{FolderKind, NoticeKind},
    policy::{Act, Decision, Level},
    settings::{Appearance, CloseRule, NoticeSound, NotifyWhen, Setting, TabKind, TextSize},
    text::HarnessId,
};
use serde_json::json;

use super::notes::open_offline;
use super::settings::{SettingsImportReport, UpdateChecksOutcome, build_v1_policy};
use super::workspace_tests::{make_each, make_stage, places_pair, write_workspace_pair};
use super::{WorkspaceSettingsOutcome, import_workspace_and_settings};
use crate::import_v1::read;

fn find_setting(settings: &[Setting], pred: impl Fn(&Setting) -> bool) -> Option<&Setting> {
    settings.iter().find(|s| pred(s))
}

#[test]
fn settings_defaults_explicit_older_workspace_and_folders() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();

    // 1. Omitted theme & appearance preserve v1's wire defaults (standard / system) and record defaults_used,
    //    distinct from unreadable fields; redundant <main>/<sub> overrides are stripped from report.folder_overrides.
    {
        let dir = root.join("defaults");
        let main = dir.join("home/deckhand");
        let ws = json!({
            "v": 1,
            "projects": [],
            "settings": {
                "home_dir": main,
                "folders": {"jobs": main.join("jobs")},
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
        let places = write_workspace_pair(&dir, ws, None);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("expected import");
        };
        assert!(report.settings.unreadable.is_empty());
        assert!(report.settings.folder_overrides.is_empty(), "redundant <main>/jobs must be stripped from report.folder_overrides");
        assert!(report.settings.defaults_used.iter().any(|d| d.contains("theme -> standard")));
        assert!(report.settings.defaults_used.iter().any(|d| d.contains("appearance -> system")));
        assert_eq!(report.settings.update_checks, UpdateChecksOutcome::DefaultOn);
        assert!(report.settings.setup_seen);

        let reopened = open_offline(&places[0], stage.path().join("core.db")).unwrap();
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
        assert_eq!(reopened.model()[Settings].notifies(NoticeKind::Waiting).system, NotifyWhen::Never);
        let err_by = reopened.model()[Settings].notifies(NoticeKind::Error);
        assert!(!err_by.bell && err_by.system == NotifyWhen::Never && err_by.sound == NoticeSound::None);
        assert!(updates::checks_enabled(reopened.model()));
        assert!(harness::setup_seen(reopened.model()));
    }

    // 2. Legacy notes_dir without chats_dir -> <home>/Chats; explicit legacy chats_dir preserved;
    //    corrupt chats_dir stops gate; corrupt setup_seen reported.
    {
        let dir = root.join("legacy_notes_only");
        let main = dir.join("home/old-notes");
        let ws = json!({
            "v": 1,
            "projects": [],
            "settings": {"notes_dir": main}
        });
        let places = write_workspace_pair(&dir, ws, None);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("legacy notes_dir without chats_dir should import");
        };
        let want_chats = Place::new(dir.join("home/Chats").to_str().unwrap()).unwrap();
        assert_eq!(report.settings.folder_overrides.get(&FolderKind::Chats), Some(&want_chats));
        let reopened = open_offline(&places[0], stage.path().join("core.db")).unwrap();
        assert_eq!(harness::folder(reopened.model(), FolderKind::Chats), Some(want_chats), "legacy notes_dir without chats_dir must resolve Chats to <home>/Chats");
    }
    {
        let dir = root.join("explicit_chats_dir");
        let main = dir.join("home/old-notes");
        let custom_chats = dir.join("home/my-chats");
        let ws = json!({
            "v": 1,
            "projects": [],
            "settings": {"notes_dir": main, "chats_dir": custom_chats}
        });
        let places = write_workspace_pair(&dir, ws, None);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("explicit legacy chats_dir should import");
        };
        let want_chats = Place::new(custom_chats.to_str().unwrap()).unwrap();
        assert_eq!(report.settings.folder_overrides.get(&FolderKind::Chats), Some(&want_chats));
        let reopened = open_offline(&places[0], stage.path().join("core.db")).unwrap();
        assert_eq!(harness::folder(reopened.model(), FolderKind::Chats), Some(want_chats));
    }
    {
        let dir = root.join("corrupt_chats_dir");
        let ws = json!({
            "v": 1,
            "projects": [],
            "settings": {"notes_dir": dir.join("home/main"), "chats_dir": 123}
        });
        let places = write_workspace_pair(&dir, ws, None);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let WorkspaceSettingsOutcome::Stopped(stop) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("corrupt settings.chats_dir must stop workspace gate");
        };
        assert!(stop.names.iter().any(|n| n == "workspace.json"));
        assert!(!stage.path().join("core.db").exists());
    }
    {
        let dir = root.join("corrupt_setup_seen");
        let ws = json!({
            "v": 1,
            "projects": [],
            "settings": {"setup_seen": "yes"}
        });
        let places = write_workspace_pair(&dir, ws, None);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("corrupt setup_seen should import safely with report");
        };
        assert!(!report.settings.setup_seen);
        assert!(report.settings.unreadable.iter().any(|u| u.what.contains("setup_seen")));
        assert!(report.all_names().iter().any(|n| n == "workspace.json"));
    }

    // 3. Fixture variants: workspace-older (notes_dir + Chats -> <home>/Chats + learning_paused), main-folder-none, memory-folder-set.
    make_each(&root, &["workspace-older", "main-folder-none", "memory-folder-set"]);
    {
        let dir = root.join("workspace-older");
        let places = places_pair(&dir);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("workspace-older should import");
        };
        assert_eq!(report.settings.memory_enabled, Some(false), "older learning_paused must win");
        assert!(report.settings.main_folder.is_some());
        let expected_chats = Place::new(dir.join("home/deckhand/chats").to_str().unwrap()).unwrap();
        let reopened = open_offline(&places[0], stage.path().join("core.db")).unwrap();
        let see = deckhand_core::views::See { model: reopened.model(), who: &deckhand_protocol::caller::Caller::UserHere {}, client: None };
        let mut sv = deckhand_core::settings::settings(&see);
        memory::in_settings(&see, &mut sv);
        assert!(!sv.memory_on);
        assert!(harness::folder(reopened.model(), FolderKind::Main).is_some());
        assert_eq!(harness::folder(reopened.model(), FolderKind::Chats), Some(expected_chats), "workspace-older preserves chats_dir=<main>/chats");
    }
    {
        let dir = root.join("main-folder-none");
        let places = places_pair(&dir);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("main-folder-none should import");
        };
        assert_eq!(report.settings.main_folder, None);
        let reopened = open_offline(&places[0], stage.path().join("core.db")).unwrap();
        assert_eq!(harness::folder(reopened.model(), FolderKind::Main), None);
        assert!(harness::folder(reopened.model(), FolderKind::Chats).is_some());
    }
    {
        let dir = root.join("memory-folder-set");
        let places = places_pair(&dir);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("memory-folder-set should import");
        };
        assert!(report.settings.folder_overrides.contains_key(&FolderKind::Memory));
        let reopened = open_offline(&places[0], stage.path().join("core.db")).unwrap();
        assert_eq!(harness::folder(reopened.model(), FolderKind::Memory), report.settings.folder_overrides.get(&FolderKind::Memory).cloned());
    }
}

#[test]
fn confirm_close_mapping_omitted_pi_default_and_fail_safe_on_corrupt_or_unknown() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let pi = HarnessId::new("pi").unwrap();
    let codex = HarnessId::new("codex").unwrap();

    // 1. claude = never / always with omitted pi MUST preserve Pi = Auto (not inherit Claude!).
    for (case, claude_raw, want_claude) in [("claude_never", json!("never"), CloseRule::Never), ("claude_always", json!("always"), CloseRule::Always), ("claude_corrupt", json!(42), CloseRule::Always)]
    {
        let dir = root.join(case);
        let ws = json!({
            "v": 1,
            "projects": [],
            "settings": { "confirm_close": { "claude": claude_raw } }
        });
        let places = write_workspace_pair(&dir, ws, None);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let WorkspaceSettingsOutcome::Imported(_) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("{case}: expected import");
        };
        let reopened = open_offline(&places[0], stage.path().join("core.db")).unwrap();
        let st = &reopened.model()[Settings];
        assert_eq!(st.asks_to_close(TabKind::Agent, None), want_claude, "{case}: default agent rule");
        assert_eq!(st.asks_to_close(TabKind::Agent, Some(&codex)), want_claude, "{case}: codex inherits claude");
        assert_eq!(st.asks_to_close(TabKind::Agent, Some(&pi)), CloseRule::Auto, "{case}: omitted pi must remain Auto");
    }

    // 2. Explicit pi + unknown rule + corrupt entry + unsupported atlas_view + unreadable theme.
    {
        let dir = root.join("mixed");
        let ws = json!({
            "v": 1,
            "projects": [],
            "settings": {
                "theme": 123,
                "appearance": "light",
                "text_size": "medium",
                "confirm_close": {
                    "claude": "never",
                    "pi": "always",
                    "shell": "bogus_rule",
                    "editor": 42,
                    "atlas_view": "never"
                }
            }
        });
        let places = write_workspace_pair(&dir, ws, None);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("expected import");
        };
        assert!(report.settings.unreadable.iter().any(|u| u.what.contains("settings.theme")));
        assert!(report.settings.defaults_used.iter().all(|d| !d.contains("theme")), "unreadable theme must NOT appear in defaults_used");
        assert!(report.settings.unreadable.iter().any(|u| u.what.contains("confirm_close.editor")));
        assert!(report.settings.unsupported.iter().any(|u| u.what.contains("confirm_close.shell:bogus_rule")));
        assert!(report.settings.unsupported.iter().any(|u| u.what.contains("confirm_close.atlas_view")));

        let reopened = open_offline(&places[0], stage.path().join("core.db")).unwrap();
        let st = &reopened.model()[Settings];
        assert_eq!(st.colours(), ("deckhand", true));
        assert_eq!(st.asks_to_close(TabKind::Agent, Some(&codex)), CloseRule::Never);
        assert_eq!(st.asks_to_close(TabKind::Agent, Some(&pi)), CloseRule::Always);
        assert_eq!(st.asks_to_close(TabKind::Shell, None), CloseRule::Always);
        assert_eq!(st.asks_to_close(TabKind::Editor, None), CloseRule::Always);
        let see = deckhand_core::views::See { model: reopened.model(), who: &deckhand_protocol::caller::Caller::UserHere {}, client: None };
        let view = deckhand_core::settings::settings(&see);
        assert_eq!(find_setting(&view.settings.0, |s| matches!(s, Setting::TextSize(_))), Some(&Setting::TextSize(TextSize::Medium)));
    }

    // 3. Entire confirm_close map corrupt -> every mapped tab kind fails safe to Always.
    {
        let dir = root.join("corrupt_all");
        let ws = json!({
            "v": 1,
            "projects": [],
            "settings": { "confirm_close": "never" }
        });
        let places = write_workspace_pair(&dir, ws, None);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("expected import");
        };
        assert!(report.settings.unreadable.iter().any(|u| u.what.contains("confirm_close")));

        let reopened = open_offline(&places[0], stage.path().join("core.db")).unwrap();
        let st = &reopened.model()[Settings];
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
fn policy_authority_never_broader_than_intended_old_all_free_and_zero_approvals() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();

    // 1. Legacy all-free dials with omitted permission_level preserve Level::Free (matching v1 & rights::Settings::read),
    //    while corrupt/unknown permission_level beside free dials fails closed to Strict.
    {
        let dir = root.join("old_all_free");
        let ws = json!({
            "v": 1,
            "projects": [],
            "settings": {
                "dial_mods": "free",
                "dial_atlas_memory": "free",
                "dial_atlas_skills": "free"
            }
        });
        let places = write_workspace_pair(&dir, ws, None);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("expected import");
        };
        assert_eq!(report.settings.policy_level, Some(Level::Free));
        assert!(report.settings.unreadable.is_empty() && report.settings.unsupported.is_empty());
        let reopened = open_offline(&places[0], stage.path().join("core.db")).unwrap();
        let stored = policy::stored_policies(reopened.model());
        assert_eq!(stored.everywhere.level, Level::Free);
        assert_eq!(stored.everywhere.roles[&AgentRole::Atlas].acts[&Act::Delete], Decision::Allow);
        assert!(stored.approvals.is_empty());
    }
    {
        let dir = root.join("corrupt_level_beside_free_dials");
        let ws = json!({
            "v": 1,
            "projects": [],
            "settings": {
                "permission_level": "godmode",
                "dial_mods": "free",
                "dial_atlas_memory": "free",
                "dial_atlas_skills": "free"
            }
        });
        let places = write_workspace_pair(&dir, ws, None);
        let v1 = read::read(&places[0]);
        let here = v1.workspace.as_ref().unwrap();
        let mut rpt = SettingsImportReport::default();
        let policy = build_v1_policy(&here.it.settings, &here.lost, &mut rpt);
        assert_eq!(policy.level, Level::Strict, "unknown permission_level must override free dials to Strict");
        assert_eq!(policy.roles[&AgentRole::Atlas].acts[&Act::Delete], Decision::Ask);
        assert!(!rpt.unsupported.is_empty());
    }

    // 2. Corrupt/unknown permission_level, dial, or confirm mode ALWAYS tightens and imports 0 approvals.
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
        let places = write_workspace_pair(&dir, ws, None);
        let v1 = read::read(&places[0]);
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
            let stage = make_stage(&places, &v1, 1).unwrap();
            let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else {
                panic!("{name}: expected import");
            };
            assert_eq!(report.settings.standing_approvals_imported, 0);
            let reopened = open_offline(&places[0], stage.path().join("core.db")).unwrap();
            let stored = policy::stored_policies(reopened.model());
            assert!(stored.approvals.is_empty(), "{name}: no standing approvals may be imported");
            assert_eq!(stored.everywhere, policy, "{name}: persisted policy must match converted policy");
        }
    }

    // 3. Monotonicity check: corrupting any policy field on top of a clean Free workspace NEVER broadens any decision.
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
    let clean_places = write_workspace_pair(&root.join("mono_clean"), clean_ws.clone(), None);
    let clean_v1 = read::read(&clean_places[0]);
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
        let m_places = write_workspace_pair(&root.join(format!("mono_{idx}")), mutated, None);
        let m_v1 = read::read(&m_places[0]);
        let m_here = m_v1.workspace.as_ref().unwrap();
        let mut rpt = SettingsImportReport::default();
        let m_policy = build_v1_policy(&m_here.it.settings, &m_here.lost, &mut rpt);
        assert_eq!(m_policy.both(&clean_policy), m_policy, "mutation {idx} broadened authority!");
    }
}

#[test]
fn memory_prefs_links_update_checks_and_limits_bad_distinguish_default_from_unreadable() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();

    // 1. Memory links validation + fail-safe atlas_learns on corrupt + update.json unreadable -> OFF.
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
        let places = write_workspace_pair(&dir, ws, Some(r#"{"checks": "nope"}"#));
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else {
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

        let reopened = open_offline(&places[0], stage.path().join("core.db")).unwrap();
        assert!(!updates::checks_enabled(reopened.model()));
        assert_eq!(memory::linked_pairs(reopened.model()).len(), 1);
    }

    // 1b. Explicit update.json {"checks": true} imports as Imported(true).
    {
        let dir = root.join("upd_true");
        let places = write_workspace_pair(&dir, json!({"v": 1, "projects": [], "settings": {}}), Some(r#"{"checks": true}"#));
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("expected import");
        };
        assert_eq!(report.settings.update_checks, UpdateChecksOutcome::Imported(true));
        let reopened = open_offline(&places[0], stage.path().join("core.db")).unwrap();
        assert!(updates::checks_enabled(reopened.model()));
    }

    // 2. Fixture variants: update-cut, update-types, settings-limits-bad.
    make_each(&root, &["update-cut", "update-types", "settings-limits-bad"]);
    for name in ["update-cut", "update-types"] {
        let dir = root.join(name);
        let places = places_pair(&dir);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("{name} should import with update_checks held off");
        };
        assert_eq!(report.settings.update_checks, UpdateChecksOutcome::HeldOffUnreadable, "{name}");
        assert_eq!(report.settings.held.get("update_checks").map(String::as_str), Some("update.json"), "{name}");
        assert!(report.all_names().iter().any(|n| n == "update.json"), "{name}");
        let reopened = open_offline(&places[0], stage.path().join("core.db")).unwrap();
        assert!(!updates::checks_enabled(reopened.model()), "{name}: auto-checks must be off");
    }

    {
        let dir = root.join("settings-limits-bad");
        let places = places_pair(&dir);
        let v1 = read::read(&places[0]);
        let stage = make_stage(&places, &v1, 1).unwrap();
        let WorkspaceSettingsOutcome::Imported(report) = import_workspace_and_settings(&stage).unwrap() else {
            panic!("settings-limits-bad should import non-job settings and hold jobs");
        };
        assert_eq!(report.workspace.projects_listed, 6);
        assert_eq!(report.settings.held.get("jobs").map(String::as_str), Some("workspace.json"));
        assert!(report.all_names().iter().any(|n| n == "workspace.json"));
        assert!(report.settings.unreadable.iter().any(|u| u.what.contains("job_limits")));
    }
}
