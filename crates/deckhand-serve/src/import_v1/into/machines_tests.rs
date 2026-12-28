//! Tests for v1 `machines.json` -> native v2 `PairStage::NeedsPairing` import.

use std::fs;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::PathBuf;

use deckhand_core::machines::{self, PublicKey};
use deckhand_os::places::Folders;
use deckhand_protocol::{caller::Caller, view::MachineState};
use serde_json::json;

use super::machines::{FILE, import_machines};
use super::notes::open_offline;
use crate::import_v1::{Places, read, switch::VerifiedStage};

struct Fixture {
    _temp: tempfile::TempDir,
    places: [Places; 2],
    data: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::Builder::new().prefix("dh-m-").tempdir_in(fs::canonicalize("/tmp").unwrap()).unwrap();
        let root = temp.path().canonicalize().unwrap();
        let [home, scratch] = ["home", "scratch"].map(|n| root.join(n));
        let [data, old] = deckhand_os::places::data_folders(&home);
        for dir in [&home, &scratch, &data, &root.join("run")] {
            fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).unwrap();
        }
        let places = [(&data, "run"), (&old, "old-run")].map(|(folder, run)| Places::new(&home, Folders { data: folder.clone(), run: root.join(run) }, vec![], &scratch));
        fs::write(data.join("workspace.json"), json!({"v": 1, "projects": []}).to_string()).unwrap();
        Self { _temp: temp, places, data }
    }

    fn make_stage<'a>(&'a self, v1: &'a read::V1, generation: u64) -> VerifiedStage<'a> {
        let name = format!("v2.partial-{generation}");
        let stage_dir = self.data.join(&name);
        fs::DirBuilder::new().mode(0o700).create(&stage_dir).unwrap();
        let meta = stage_dir.symlink_metadata().unwrap();
        VerifiedStage::for_test(&self.places, 0, v1, &name, (meta.dev(), meta.ino())).unwrap()
    }
}

#[test]
fn machines_import_stages_awaiting_pairing_with_no_fake_keys_and_strips_queries() {
    let fx = Fixture::new();
    let bad_query_target = concat!("ssh://alice@evil.local/?tok", "en=supersecret#frag");
    fs::write(
        fx.data.join(FILE),
        json!({
            "next": 4,
            "machines": [
                {"no": 1, "name": "Studio Mac", "target": "me@studio.local", "os": "darwin", "arch": "aarch64", "extra_key": 1},
                {"no": 2, "name": "Linux NUC", "target": "dev@nuc.home.arpa", "os": "linux", "arch": "amd64"},
                {"no": 3, "name": "Leaky", "target": bad_query_target, "os": "linux", "arch": "x86_64"}
            ]
        })
        .to_string(),
    )
    .unwrap();
    let before = fs::read(fx.data.join(FILE)).unwrap();

    let v1 = read::read(&fx.places[0]);
    let stage = fx.make_stage(&v1, 1);
    let report = import_machines(&stage).unwrap();

    // v1 machines.json untouched byte-for-byte.
    assert_eq!(fs::read(fx.data.join(FILE)).unwrap(), before);
    assert!(!report.missing && !report.unreadable_store);
    assert_eq!(report.imported.len(), 2);
    assert_eq!(report.skipped.len(), 1);
    assert!(report.unknown_keys.iter().any(|k| k.contains("extra_key")));

    // Query sign-in and fragment NEVER leak into report strings or debug output!
    let serialized = format!("{report:?}");
    assert!(!serialized.contains("supersecret"), "query token leaked into report: {serialized}");
    assert!(!serialized.contains("#frag"), "fragment leaked into report: {serialized}");
    assert!(!serialized.contains('?'), "query marker leaked into report: {serialized}");

    // Reopen staged core.db and verify native v2 invariants.
    let reopened = open_offline(&fx.places[0], stage.path().join("core.db")).unwrap();
    reopened.check();
    let awaiting = machines::awaiting_pairings(reopened.model());
    assert_eq!(awaiting.len(), 2);
    assert_eq!(awaiting[0].name.as_str(), "Linux NUC");
    assert_eq!(awaiting[0].target.as_str(), "dev@nuc.home.arpa");
    assert_eq!(awaiting[0].os.as_ref().map(|l| l.as_str()), Some("linux"));
    assert_eq!(awaiting[0].arch.as_ref().map(|l| l.as_str()), Some("x86_64"));
    assert_eq!(awaiting[1].name.as_str(), "Studio Mac");
    assert_eq!(awaiting[1].target.as_str(), "me@studio.local");
    assert_eq!(awaiting[1].os.as_ref().map(|l| l.as_str()), Some("macos"));
    assert_eq!(awaiting[1].arch.as_ref().map(|l| l.as_str()), Some("arm64"));

    // ZERO paired records, ZERO fake keys, outbound/inbound auth refused!
    assert!(machines::allowed_peers(reopened.model()).is_empty());
    assert!(machines::machine_for_key(reopened.model(), PublicKey([0u8; 32])).is_none());
    for row in &awaiting {
        assert!(machines::record_of(reopened.model(), row.machine).is_none());
        assert!(machines::outbound_peer(reopened.model(), row.machine).is_none());
        assert!(machines::lets_in(reopened.model(), row.machine).is_err());
    }

    // Local WorkspacesView exposes name, target, OS, and "Pair again"; browser view hides SSH target.
    let who_here = Caller::UserHere {};
    let see_here = deckhand_core::views::See { model: reopened.model(), who: &who_here, client: None };
    let ws_here = machines::workspaces(&see_here).unwrap();
    assert_eq!(ws_here.machines.len(), 2);
    assert!(ws_here.machines.iter().all(|m| m.state == MachineState::Offline && m.problem.as_ref().is_some_and(|p| p.as_str().contains("Pair again"))));
    assert!(ws_here.machines.iter().any(|m| m.address.as_ref().map(|a| a.as_str()) == Some("me@studio.local")));

    let who_browser = Caller::UserInBrowser { device: "dev_test".parse().unwrap() };
    let see_browser = deckhand_core::views::See { model: reopened.model(), who: &who_browser, client: None };
    let ws_browser = machines::workspaces(&see_browser).unwrap();
    assert!(ws_browser.machines.iter().all(|m| m.address.is_none()));
}

#[test]
fn unreadable_machines_json_is_named_and_never_treated_as_empty() {
    let fx = Fixture::new();
    // Corrupt JSON.
    fs::write(fx.data.join(FILE), "{not valid json").unwrap();
    let v1 = read::read(&fx.places[0]);
    let stage = fx.make_stage(&v1, 1);
    let report = import_machines(&stage).unwrap();
    assert!(!report.missing, "unreadable machines.json must never be reported as missing/empty");
    assert!(report.unreadable_store);
    assert!(report.names.iter().any(|n| n == FILE));
    assert!(!report.unreadable.is_empty());
    assert!(report.imported.is_empty());

    // Unreadable mode 000.
    let fx2 = Fixture::new();
    let path = fx2.data.join(FILE);
    fs::write(&path, r#"{"machines":[]}"#).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let v1_2 = read::read(&fx2.places[0]);
    let stage2 = fx2.make_stage(&v1_2, 1);
    let report2 = import_machines(&stage2).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(!report2.missing);
    assert!(report2.unreadable_store);
    assert!(report2.names.iter().any(|n| n == FILE));
}

#[test]
fn missing_machines_json_is_distinguished_from_unreadable() {
    let fx = Fixture::new();
    let v1 = read::read(&fx.places[0]);
    let stage = fx.make_stage(&v1, 1);
    let report = import_machines(&stage).unwrap();
    assert!(report.missing);
    assert!(!report.unreadable_store);
    assert!(report.names.is_empty());
    assert!(report.unreadable.is_empty());
    assert!(report.imported.is_empty());
}

#[test]
fn valid_machine_target_sanitizes_query_and_fragment_in_display_name() {
    let fx = Fixture::new();
    let noisy_name = concat!("Studio Mac?tok", "en=leakme#secretfrag");
    let query_only_name = concat!("?tok", "en=onlyquery#frag");
    fs::write(
        fx.data.join(FILE),
        json!({
            "next": 3,
            "machines": [
                {"no": 1, "name": noisy_name, "target": "me@studio.local", "os": "darwin", "arch": "arm64"},
                {"no": 2, "name": query_only_name, "target": "me@nuc.local", "os": "linux", "arch": "x86_64"}
            ]
        })
        .to_string(),
    )
    .unwrap();

    let v1 = read::read(&fx.places[0]);
    let stage = fx.make_stage(&v1, 1);
    let report = import_machines(&stage).unwrap();
    assert_eq!(report.imported.len(), 2);
    let dbg = format!("{report:?}");
    for forbidden in ["leakme", "secretfrag", "onlyquery", "?", "#"] {
        assert!(!dbg.contains(forbidden), "leaked {forbidden:?} into report: {dbg}");
    }

    let reopened = open_offline(&fx.places[0], stage.path().join("core.db")).unwrap();
    reopened.check();
    let awaiting = machines::awaiting_pairings(reopened.model());
    assert!(awaiting.iter().any(|m| m.name.as_str() == "Studio Mac"));
    assert!(awaiting.iter().all(|m| !m.name.as_str().contains(['?', '#']) && !m.name.as_str().contains("leakme") && !m.name.as_str().contains("onlyquery")));

    // Browser view must never see query/fragment data in machine names either.
    let who_browser = Caller::UserInBrowser { device: "dev_test".parse().unwrap() };
    let see_browser = deckhand_core::views::See { model: reopened.model(), who: &who_browser, client: None };
    let ws_browser = machines::workspaces(&see_browser).unwrap();
    for m in &ws_browser.machines {
        assert!(!m.name.as_str().contains(['?', '#']), "browser saw unsanitized machine name: {}", m.name);
        assert!(!m.name.as_str().contains("leakme") && !m.name.as_str().contains("onlyquery"));
        assert!(m.address.is_none());
    }
}
