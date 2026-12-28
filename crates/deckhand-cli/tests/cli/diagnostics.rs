//! `deckhand diagnostics`: offline, live connected, redacted, bounded, and isolated from real `$HOME`.

use std::{fs, os::unix::fs::PermissionsExt};

use deckhand_os::places;
use serde_json::Value;

use crate::rig::{Core, Desk, Running, TOKEN};

#[test]
fn diagnostics_offline_reports_storage_logs_and_redacts_secrets() {
    let desk = Desk::new();
    let run_dir = desk.work().join("custom-run");
    let data_dir = desk.work().join("custom-data");
    fs::create_dir_all(places::run_v2(&run_dir)).unwrap();
    fs::create_dir_all(places::data_v2(&data_dir)).unwrap();
    fs::set_permissions(&run_dir, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(&data_dir, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(places::run_v2(&run_dir), fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(places::data_v2(&data_dir), fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(places::store(&data_dir), b"stub-core-db").unwrap();
    fs::write(
        places::run_v2(&run_dir).join("core.log"),
        "2026-12-28T01:00:00Z Deckhand: started\n\
         2026-12-28T01:00:01Z Deckhand: error with sk-ant-api03-supersecretvalue1234\n",
    )
    .unwrap();
    fs::write(places::run_v2(&run_dir).join("holder.log"), "2026-12-28T01:00:00Z deckhand-core[1]: listens\n").unwrap();
    fs::write(places::data_v2(&data_dir).join("commands.log"), "{\"command\":\"desk.status\"}\n").unwrap();

    let mut cmd = desk.deckhand(&format!("diagnostics --run {} --data {} --json", run_dir.display(), data_dir.display()));
    cmd.env("DECKHAND_CONTROL_TOKEN", "ctrl-secret-never-print");
    let ran = Running::new(&mut cmd).ends();
    assert_eq!(ran.code, Some(0), "stderr: {}", ran.err);
    assert!(ran.err.is_empty(), "stderr: {}", ran.err);
    assert!(!ran.out.contains(TOKEN), "leaked DECKHAND_TOKEN:\n{}", ran.out);
    assert!(!ran.out.contains("ctrl-secret-never-print"), "leaked control token:\n{}", ran.out);
    assert!(!ran.out.contains("sk-ant-api03-supersecretvalue1234"), "leaked API key:\n{}", ran.out);

    let json: Value = serde_json::from_str(&ran.out).expect("valid diagnostics json");
    assert_eq!(json["core"]["reachable"], false);
    assert_eq!(json["core"]["status"], "not found");
    assert_eq!(json["holder"]["status"], "not found");
    assert_eq!(json["storage"]["data_dir_exists"], true);
    assert_eq!(json["storage"]["v2_dir_private"], true);
    assert_eq!(json["storage"]["store_exists"], true);
    assert_eq!(json["storage"]["store_bytes"], 12);
    assert_eq!(json["logs"]["files_read"], 3);
    assert_eq!(json["env"]["DECKHAND_TOKEN"], "set");
    assert_eq!(json["env"]["DECKHAND_CONTROL_TOKEN"], "set");
}

#[test]
fn diagnostics_live_core_reports_connected_and_redacts_token() {
    let core = Core::new();
    let ran = core.desk.run("diagnostics --json");
    assert_eq!(ran.code, Some(0), "stderr: {}", ran.err);
    assert!(ran.err.is_empty(), "stderr: {}", ran.err);
    assert!(!ran.out.contains(TOKEN), "leaked token:\n{}", ran.out);

    let json: Value = serde_json::from_str(&ran.out).expect("valid diagnostics json");
    assert_eq!(json["core"]["socket_exists"], true, "{json}");
    assert_eq!(json["core"]["reachable"], true, "{json}");
    assert_eq!(json["core"]["status"], "connected", "{json}");
    assert_eq!(json["core"]["caller"], "script");
    assert!(json["core"]["commands_available"].as_u64().is_some_and(|n| n > 0), "{json}");
    assert_eq!(json["env"]["DECKHAND_TOKEN"], "set");
}

#[test]
fn diagnostics_text_help_and_usage_errors() {
    let desk = Desk::new();
    let text = desk.run("diagnostics");
    assert_eq!(text.code, Some(0), "stderr: {}", text.err);
    assert!(text.out.contains("Deckhand diagnostics"), "{}", text.out);
    assert!(text.out.contains("Core:"), "{}", text.out);
    assert!(text.out.contains("Holder:"), "{}", text.out);
    assert!(!text.out.contains(TOKEN), "leaked token:\n{}", text.out);

    let help = desk.run("diagnostics --help");
    assert_eq!(help.code, Some(0), "stderr: {}", help.err);
    assert!(help.out.contains("deckhand diagnostics"), "{}", help.out);

    let bad = desk.run("diagnostics --unknown");
    assert_eq!(bad.code, Some(2));
    assert!(bad.err.contains("unknown argument"), "{}", bad.err);
}
