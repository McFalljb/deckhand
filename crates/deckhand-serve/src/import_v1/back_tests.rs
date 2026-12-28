//! Tests for local Go-back (v2 -> v1) and Coming Back Again (I7 local half per §4.4).

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

use deckhand_core::machines::{self, AwaitingPairing};
use deckhand_core::memory::{self, Owner, Whose};
use deckhand_os::places::Folders;
use deckhand_protocol::error::ErrorCode;
use serde_json::json;

use super::back::{ReturnChoice, ReturnStatus, go_back, inspect_return, keep_v2, record_profile_backup, set_before_profile_restore_hook, set_keep_v2_before_open_hook, take_over_from_v1};
use super::into::machines::import_machines;
use super::into::notes::open_offline;
use super::look::{self, Identity, Process, Processes, Role};
use super::stop::{Control, Request, stop};
use super::switch::{self, Phase};
use super::{Places, may_start_core, publish};

struct BackHome {
    _temp: tempfile::TempDir,
    places: [Places; 2],
    data: PathBuf,
    main_dir: PathBuf,
    profile_path: PathBuf,
}

impl BackHome {
    fn new() -> Self {
        let temp = tempfile::Builder::new().prefix("dh-b-").tempdir_in(fs::canonicalize("/tmp").unwrap()).unwrap();
        let root = temp.path().canonicalize().unwrap();
        let [home, scratch, main_dir] = ["home", "scratch", "main"].map(|n| root.join(n));
        let [data, old] = deckhand_os::places::data_folders(&home);
        for dir in [&home, &scratch, &data, &main_dir.join("memory"), &main_dir.join("instructions/agents"), &root.join("run")] {
            fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).unwrap();
        }
        let places = [(&data, "run"), (&old, "old-run")].map(|(folder, run)| Places::new(&home, Folders { data: folder.clone(), run: root.join(run) }, vec![], &scratch));
        fs::write(
            data.join("workspace.json"),
            json!({
                "v": 1,
                "settings": {"home_dir": main_dir},
                "projects": []
            })
            .to_string(),
        )
        .unwrap();
        fs::write(
            data.join("machines.json"),
            json!({
                "next": 2,
                "machines": [{"no": 1, "name": "Original V1", "target": "me@v1.local", "os": "linux", "arch": "x86_64"}]
            })
            .to_string(),
        )
        .unwrap();
        let profile_path = main_dir.join("instructions/agents/worker.md");
        fs::write(&profile_path, "---\nmode: read-only\n---\nv1 original profile text\n").unwrap();
        Self { _temp: temp, places, data, main_dir, profile_path }
    }

    fn v1_bytes_snapshot(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut map = BTreeMap::new();
        for path in [self.data.join("workspace.json"), self.data.join("machines.json"), self.main_dir.join("memory/FORGOTTEN.md")] {
            if path.is_file() {
                map.insert(path.clone(), fs::read(&path).unwrap());
            }
        }
        map
    }
}

#[derive(Default)]
struct DummySystem {
    live: Vec<Process>,
}

impl Processes for DummySystem {
    fn user(&self) -> u32 {
        42
    }
    fn list(&mut self, _: &Folders) -> io::Result<Vec<Process>> {
        Ok(self.live.clone())
    }
    fn answers(&mut self, socket: &Path) -> io::Result<bool> {
        deckhand_os::sock::is_answered(socket)
    }
}

impl Control for DummySystem {
    fn current(&mut self, pid: i32) -> io::Result<Option<(Identity, i32)>> {
        Ok(self.live.iter().find(|p| p.who.pid == pid).map(|p| (p.who.clone(), p.group)))
    }
    fn signal(&mut self, p: &Identity, _: Request) -> io::Result<()> {
        self.live.retain(|x| &x.who != p);
        Ok(())
    }
    fn wait(&mut self, _: &Identity, _: std::time::Duration) -> io::Result<()> {
        Ok(())
    }
    fn available(&self, _: &Path) -> io::Result<u64> {
        Ok(u64::MAX)
    }
}

/// Helper: runs initial v1 -> v2 import (gen 1) and activates v2.
fn initial_switch_to_v2(h: &BackHome, sys: &mut DummySystem) -> u64 {
    let report = look::check(&h.places, sys).unwrap();
    let sw = stop(&h.places, &report, 16 << 20, sys).unwrap();
    let generation = sw.generation();
    {
        let stage = sw.verified_stage().unwrap();
        let _ = import_machines(&stage).unwrap();
    }
    publish::publish(sw).unwrap();
    let permit = may_start_core(&h.places, sys).unwrap().expect("active permit");
    drop(permit);
    generation
}

#[test]
fn go_back_restores_rewritten_profiles_preserves_v1_and_is_idempotent_across_crash() {
    let h = BackHome::new();
    let mut sys = DummySystem::default();
    let gen1 = initial_switch_to_v2(&h, &mut sys);
    assert_eq!(gen1, 1);

    // Simulate v2 rewriting a subagent profile after recording its backup, PLUS a second profile that user edits in v2.
    let orig_bytes = fs::read(&h.profile_path).unwrap();
    let rewritten_bytes = b"---\nmode: read-only\n---\nv2 rewritten profile text\n".to_vec();
    record_profile_backup(&h.places[0], gen1, &h.profile_path, &orig_bytes, &rewritten_bytes).unwrap();
    fs::write(&h.profile_path, &rewritten_bytes).unwrap();

    let edited_profile = h.main_dir.join("instructions/agents/reviewer.md");
    let edited_orig = b"v1 reviewer\n".to_vec();
    let edited_rewritten = b"v2 reviewer\n".to_vec();
    let edited_by_user = b"user customized reviewer in v2\n".to_vec();
    fs::write(&edited_profile, &edited_orig).unwrap();
    record_profile_backup(&h.places[0], gen1, &edited_profile, &edited_orig, &edited_rewritten).unwrap();
    fs::write(&edited_profile, &edited_by_user).unwrap();

    let v1_before = h.v1_bytes_snapshot();
    let v2_ino_before = h.data.join("v2").symlink_metadata().unwrap().ino();

    // Refuse go_back while a v1 or v2 process is alive!
    sys.live.push(Process { who: Identity { pid: 500, birth: 1, program: "deckhand-v1".into(), user: 42 }, role: Role::Holder, group: 500, conversation: None });
    assert!(go_back(&h.places, gen1, &mut sys).is_err(), "go_back must refuse while a process runs");
    sys.live.clear();

    // 1. Crash BEFORE durable rollback intent (checkpoint 0): phase stays Active and ZERO profiles are touched!
    switch::FAULT.set(Some((0, libc::ENOSPC)));
    let pre_err = go_back(&h.places, gen1, &mut sys).unwrap_err();
    assert_eq!(pre_err.raw_os_error(), Some(libc::ENOSPC));
    switch::FAULT.set(None);
    assert_eq!(fs::read(&h.profile_path).unwrap(), rewritten_bytes, "no profile may be modified before durable RolledBack");

    // 2. Crash AFTER durable rollback intent is saved, mid-profile-restore (checkpoint 2):
    //    `may_start_core` MUST refuse so v2 can NEVER start with partially restored profiles!
    switch::FAULT.set(Some((2, libc::ENOSPC)));
    let fault_err = go_back(&h.places, gen1, &mut sys).unwrap_err();
    assert_eq!(fault_err.raw_os_error(), Some(libc::ENOSPC));
    switch::FAULT.set(None);
    assert!(may_start_core(&h.places, &mut sys).is_err(), "v2 must refuse startup after crash mid-profile-restore");

    // 3. Retry go_back completes the interrupted restore cleanly!
    let rep = go_back(&h.places, gen1, &mut sys).unwrap();
    assert_eq!(rep.generation, gen1);
    assert!(!rep.already_rolled_back);
    assert!(rep.v2_preserved);
    assert_eq!(fs::read(&h.profile_path).unwrap(), orig_bytes, "rewritten profile must be restored to exact v1 bytes");
    assert_eq!(fs::read(&edited_profile).unwrap(), edited_by_user, "user-edited profile must never be clobbered");
    assert_eq!(rep.profiles_kept_edited, vec![edited_profile.clone()]);

    // Calling go_back again is completely idempotent!
    let rep2 = go_back(&h.places, gen1, &mut sys).unwrap();
    assert!(rep2.already_rolled_back);
    assert_eq!(rep2.generation, gen1);
    assert_eq!(rep2.fingerprint, rep.fingerprint);
    assert!(rep2.profiles_restored.is_empty());
    assert_eq!(rep2.profiles_already_original, vec![h.profile_path.clone()]);

    // v1 files untouched byte-for-byte; v2/ preserved intact; may_start_core refuses (jobs/services paused)!
    assert_eq!(h.v1_bytes_snapshot(), v1_before);
    assert_eq!(h.data.join("v2").symlink_metadata().unwrap().ino(), v2_ino_before);
    assert!(may_start_core(&h.places, &mut sys).is_err());

    // inspect_return enforces §4.4 choice with TakeOverFromV1 as default after rolled_back!
    let state = inspect_return(&h.places, &mut sys).unwrap();
    assert_eq!(
        state.status,
        ReturnStatus::NeedsChoice { generation: gen1, phase: Phase::RolledBack, default_choice: ReturnChoice::TakeOverFromV1, v1_changed: false, has_v2_store: true, jobs_and_services_paused: true }
    );
}

#[test]
fn v1_to_v2_to_v1_to_v2_take_over_preserves_v1_keeps_v2_kept_gen_and_carries_forgotten_without_merging() {
    let h = BackHome::new();
    let mut sys = DummySystem::default();

    // 1. Initial v1 -> v2 (gen 1).
    let gen1 = initial_switch_to_v2(&h, &mut sys);

    // 2. While on v2, user forgets a note AND adds a v2-only machine ("V2 Only Box").
    {
        let mut core = open_offline(&h.places[0], h.data.join("v2/core.db")).unwrap();
        core.try_unit(|cx| {
            cx.lasts();
            memory::brings_forgotten(cx, "secret forgotten during v2 session", None);
            let _ = machines::add_awaiting_pairing(cx, AwaitingPairing { name: "V2 Only Box".into(), target: "me@v2only.local".into(), os: None, arch: None })?;
            Ok(())
        })
        .unwrap()
        .unwrap();
        core.check();
    }

    // 3. Go back to v1 (v2 -> v1).
    go_back(&h.places, gen1, &mut sys).unwrap();
    assert!(may_start_core(&h.places, &mut sys).is_err(), "jobs/services must stay paused while rolled_back");

    // 4. While back in v1, user adds a new FORGOTTEN.md entry AND edits machines.json.
    fs::write(h.main_dir.join("memory/FORGOTTEN.md"), "- secret forgotten during v1 return\n").unwrap();
    fs::write(
        h.data.join("machines.json"),
        json!({
            "next": 3,
            "machines": [{"no": 2, "name": "Fresh V1 Box", "target": "me@fresh-v1.local", "os": "darwin", "arch": "arm64"}]
        })
        .to_string(),
    )
    .unwrap();
    let v1_after_edits = h.v1_bytes_snapshot();

    // 5. Inspect return: NeedsChoice, default = TakeOverFromV1, jobs_and_services_paused = true.
    let state = inspect_return(&h.places, &mut sys).unwrap();
    assert!(matches!(
        state.status,
        ReturnStatus::NeedsChoice { phase: Phase::RolledBack, default_choice: ReturnChoice::TakeOverFromV1, v1_changed: true, has_v2_store: true, jobs_and_services_paused: true, .. }
    ));

    // 6. User chooses TakeOverFromV1 (v1 -> v2 gen 2).
    let took = take_over_from_v1(&h.places, &state.report, 16 << 20, &mut sys, |cx, v1| {
        let mut r = super::into::machines::MachinesImportReport::default();
        super::into::machines::stage_in_unit(cx, v1, &mut r)
    })
    .unwrap();
    assert_eq!(took.generation, 2);
    assert_eq!(took.forgotten_from_v2, 1);
    assert_eq!(took.forgotten_from_v1, 1);
    let kept = took.kept_v2.expect("unchosen v2 store must be kept as v2.kept-2");
    assert_eq!(kept.file_name().unwrap(), "v2.kept-2");

    // 7. v1 files remained BYTE-FOR-BYTE UNTOUCHED!
    assert_eq!(h.v1_bytes_snapshot(), v1_after_edits);

    // 8. Activate gen 2 cleanly via may_start_core!
    let permit = may_start_core(&h.places, &mut sys).unwrap().expect("gen 2 must activate");
    drop(permit);

    // 9. New v2 store has Fresh V1 Box ONLY (NEVER merged "V2 Only Box"!), PLUS BOTH forgotten prints!
    let live_core = open_offline(&h.places[0], h.data.join("v2/core.db")).unwrap();
    let live_machines = machines::awaiting_pairings(live_core.model());
    assert_eq!(live_machines.len(), 1);
    assert_eq!(live_machines[0].name.as_str(), "Fresh V1 Box");
    assert!(!live_machines.iter().any(|m| m.name.as_str() == "V2 Only Box"), "must NEVER merge prior v2 store");
    let live_forgotten: Vec<_> = memory::forgotten(live_core.model()).unwrap().collect();
    assert_eq!(live_forgotten.len(), 2, "must carry BOTH prior v2 forgotten and v1 FORGOTTEN.md");
    assert_eq!(memory::may_be_saved(live_core.model(), &Whose::Of(Owner::Everyone), "secret forgotten during v2 session").unwrap_err().code(), ErrorCode::Forgotten);
    assert_eq!(memory::may_be_saved(live_core.model(), &Whose::Of(Owner::Everyone), "secret forgotten during v1 return").unwrap_err().code(), ErrorCode::Forgotten);

    // 10. Unchosen prior v2 store is preserved intact at `v2.kept-2/core.db` with "V2 Only Box"!
    let kept_core = open_offline(&h.places[0], kept.join("core.db")).unwrap();
    let kept_machines = machines::awaiting_pairings(kept_core.model());
    assert!(kept_machines.iter().any(|m| m.name.as_str() == "V2 Only Box"));
}

#[test]
fn active_v2_with_v1_changes_pauses_and_keep_v2_carries_only_forgotten_without_merging() {
    let h = BackHome::new();
    let mut sys = DummySystem::default();
    let gen1 = initial_switch_to_v2(&h, &mut sys);

    // Someone opens v1 by hand while v2 is Active: modifies machines.json AND adds a FORGOTTEN.md entry.
    fs::write(
        h.data.join("machines.json"),
        json!({
            "next": 9,
            "machines": [{"no": 8, "name": "Hand Edited V1", "target": "me@hand.local", "os": "linux", "arch": "x86_64"}]
        })
        .to_string(),
    )
    .unwrap();
    fs::write(h.main_dir.join("memory/FORGOTTEN.md"), "- hand forgotten in v1 while v2 active\n").unwrap();
    let v1_before = h.v1_bytes_snapshot();

    // may_start_core refuses (jobs/services stay paused) and inspect_return asks the user to choose!
    assert!(may_start_core(&h.places, &mut sys).is_err());
    let state = inspect_return(&h.places, &mut sys).unwrap();
    assert_eq!(
        state.status,
        ReturnStatus::NeedsChoice { generation: gen1, phase: Phase::Active, default_choice: ReturnChoice::KeepV2, v1_changed: true, has_v2_store: true, jobs_and_services_paused: true }
    );

    // Crash once before record save during keep_v2, then retry idempotently!
    switch::FAULT.set(Some((0, libc::ENOSPC)));
    let fault_err = keep_v2(&h.places, &state.report, &mut sys).unwrap_err();
    assert_eq!(fault_err.raw_os_error(), Some(libc::ENOSPC));
    switch::FAULT.set(None);

    let kept = keep_v2(&h.places, &state.report, &mut sys).unwrap();
    assert_eq!(kept.generation, gen1);
    assert!(!kept.already_active);

    // Calling keep_v2 again on the updated report is idempotent!
    let after_state = inspect_return(&h.places, &mut sys).unwrap();
    assert_eq!(after_state.status, ReturnStatus::Active { generation: gen1 });
    let kept2 = keep_v2(&h.places, &after_state.report, &mut sys).unwrap();
    assert!(kept2.already_active);

    // v1 untouched byte-for-byte; may_start_core now succeeds; v2 kept "Original V1" (NO merge of "Hand Edited V1"),
    // AND carried over the new v1 FORGOTTEN.md entry!
    assert_eq!(h.v1_bytes_snapshot(), v1_before);
    let permit = may_start_core(&h.places, &mut sys).unwrap().expect("active after keep_v2");
    drop(permit);

    let live = open_offline(&h.places[0], h.data.join("v2/core.db")).unwrap();
    let awaiting = machines::awaiting_pairings(live.model());
    assert_eq!(awaiting.len(), 1);
    assert_eq!(awaiting[0].name.as_str(), "Original V1", "keep_v2 must never merge v1's machines.json");
    assert_eq!(memory::may_be_saved(live.model(), &Whose::Of(Owner::Everyone), "hand forgotten in v1 while v2 active").unwrap_err().code(), ErrorCode::Forgotten);
}

#[test]
fn take_over_refuses_unchanged_active_v2_and_real_home_guard_panics() {
    let h = BackHome::new();
    let mut sys = DummySystem::default();
    let _ = initial_switch_to_v2(&h, &mut sys);
    let state = inspect_return(&h.places, &mut sys).unwrap();
    assert!(matches!(state.status, ReturnStatus::Active { .. }));

    // §4.4: Active v2 with unchanged v1 is NEVER imported over!
    let err = take_over_from_v1(&h.places, &state.report, 16 << 20, &mut sys, |_, _| Ok(())).unwrap_err();
    assert!(err.to_string().contains("never import over active v2"), "unexpected error: {err}");

    // Real-home / outside-temp panic guard preserved without asking the OS for the real account.
    let outside = Path::new("/home/not-a-fixture");
    let ok = h._temp.path();
    assert!(std::panic::catch_unwind(|| Places::new(outside, Folders { data: ok.into(), run: ok.into() }, vec![], &ok.join("scratch"))).is_err());
}

#[test]
fn profile_backup_and_restore_confine_targets_and_refuse_symlinked_parents() {
    let h = BackHome::new();
    let mut sys = DummySystem::default();
    let gen1 = initial_switch_to_v2(&h, &mut sys);

    // 1. Unconfined path outside approved harness profile roots is refused at backup time.
    let outside_profile = h.main_dir.join("notes/secret.md");
    fs::create_dir_all(outside_profile.parent().unwrap()).unwrap();
    let orig = b"original secret\n";
    let rewritten = b"rewritten secret\n";
    fs::write(&outside_profile, rewritten).unwrap();
    assert!(record_profile_backup(&h.places[0], gen1, &outside_profile, orig, rewritten).is_err());

    // 2. Tampering a backup manifest to point at an unconfined user file with matching rewritten hash is refused by go_back.
    let legit_orig = fs::read(&h.profile_path).unwrap();
    let legit_rewritten = b"rewritten worker\n";
    let mut entry = record_profile_backup(&h.places[0], gen1, &h.profile_path, &legit_orig, legit_rewritten).unwrap();
    fs::write(&h.profile_path, legit_rewritten).unwrap();
    fs::write(&outside_profile, legit_rewritten).unwrap();
    let manifest_path = h.data.join(format!("backups/profiles-{gen1}/manifest.json"));
    let orig_manifest = fs::read(&manifest_path).unwrap();
    entry.target = outside_profile.clone();
    fs::write(&manifest_path, serde_json::to_vec(&json!({"entries": [entry]})).unwrap()).unwrap();
    assert!(go_back(&h.places, gen1, &mut sys).is_err(), "tampered unconfined target must be refused");
    assert_eq!(fs::read(&outside_profile).unwrap(), legit_rewritten, "unconfined target must remain untouched");
    fs::write(&manifest_path, orig_manifest).unwrap();

    // 3. Replacing parent directory `instructions/agents` with a symlink after backup is refused by go_back!
    let agents_dir = h.main_dir.join("instructions/agents");
    let redirected = h._temp.path().join("redirected-agents");
    fs::create_dir_all(&redirected).unwrap();
    fs::write(redirected.join("worker.md"), legit_rewritten).unwrap();
    fs::rename(&agents_dir, h.main_dir.join("instructions/agents.real")).unwrap();
    std::os::unix::fs::symlink(&redirected, &agents_dir).unwrap();
    assert!(go_back(&h.places, gen1, &mut sys).is_err(), "symlinked parent directory must be refused");
    assert_eq!(fs::read(redirected.join("worker.md")).unwrap(), legit_rewritten, "redirected file must never be overwritten");
}

#[test]
fn missing_v2_core_db_fails_closed_for_both_keep_v2_and_take_over() {
    let h = BackHome::new();
    let mut sys = DummySystem::default();
    let gen1 = initial_switch_to_v2(&h, &mut sys);
    go_back(&h.places, gen1, &mut sys).unwrap();

    // Add a v1 FORGOTTEN.md entry and delete `v2/core.db` while leaving the `v2/` directory inode intact.
    fs::write(h.main_dir.join("memory/FORGOTTEN.md"), "- never drop this forgotten note\n").unwrap();
    fs::remove_file(h.data.join("v2/core.db")).unwrap();

    let state = inspect_return(&h.places, &mut sys).unwrap();
    assert!(matches!(state.status, ReturnStatus::NeedsChoice { phase: Phase::RolledBack, has_v2_store: true, .. }));

    // keep_v2 must FAIL CLOSED (never silently skip carry_forgotten or mark Active on missing core.db!).
    let keep_err = keep_v2(&h.places, &state.report, &mut sys).unwrap_err();
    assert!(keep_err.to_string().contains("core.db"), "unexpected keep_v2 error: {keep_err}");
    assert!(may_start_core(&h.places, &mut sys).is_err(), "v2 must stay paused after missing core.db refusal");

    // take_over_from_v1 must ALSO FAIL CLOSED (never treat missing prior core.db as zero forgotten prints!).
    let take_err = take_over_from_v1(&h.places, &state.report, 16 << 20, &mut sys, |_, _| Ok(())).unwrap_err();
    assert!(take_err.to_string().contains("core.db"), "unexpected take_over error: {take_err}");
}

#[test]
fn failed_takeover_in_started_phase_remains_recoverable_via_retry_keep_v2_or_go_back() {
    use std::os::unix::fs::PermissionsExt;

    // Sub-scenario A: failed takeover (unreadable FORGOTTEN.md leaves Phase::Started) -> repair -> retry take_over_from_v1.
    {
        let h = BackHome::new();
        let mut sys = DummySystem::default();
        let gen1 = initial_switch_to_v2(&h, &mut sys);
        {
            let mut core = open_offline(&h.places[0], h.data.join("v2/core.db")).unwrap();
            core.try_unit(|cx| {
                cx.lasts();
                memory::brings_forgotten(cx, "prior v2 forgotten before failed takeover", None);
                Ok(())
            })
            .unwrap()
            .unwrap();
        }
        go_back(&h.places, gen1, &mut sys).unwrap();
        let forgotten_path = h.main_dir.join("memory/FORGOTTEN.md");
        fs::write(&forgotten_path, "- v1 forgotten after repair\n").unwrap();
        fs::set_permissions(&forgotten_path, fs::Permissions::from_mode(0o000)).unwrap();

        let state = inspect_return(&h.places, &mut sys).unwrap();
        assert!(take_over_from_v1(&h.places, &state.report, 16 << 20, &mut sys, |_, _| Ok(())).is_err());

        // Repair FORGOTTEN.md: phase is Started with prior v2/ intact -> inspect_return offers NeedsChoice (not stranded!).
        fs::set_permissions(&forgotten_path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(may_start_core(&h.places, &mut sys).is_err(), "jobs/services stay paused while Started");
        let after_fail = inspect_return(&h.places, &mut sys).unwrap();
        assert!(matches!(after_fail.status, ReturnStatus::NeedsChoice { phase: Phase::Started, default_choice: ReturnChoice::TakeOverFromV1, has_v2_store: true, jobs_and_services_paused: true, .. }));

        let retried = take_over_from_v1(&h.places, &after_fail.report, 16 << 20, &mut sys, |_, _| Ok(())).unwrap();
        assert_eq!(retried.forgotten_from_v2, 1);
        assert_eq!(retried.forgotten_from_v1, 1);
        assert!(retried.kept_v2.is_some());
        let permit = may_start_core(&h.places, &mut sys).unwrap().expect("retried takeover activates");
        drop(permit);
    }

    // Sub-scenario B: failed takeover (Phase::Started) -> repair -> user chooses keep_v2 instead!
    {
        let h = BackHome::new();
        let mut sys = DummySystem::default();
        let gen1 = initial_switch_to_v2(&h, &mut sys);
        go_back(&h.places, gen1, &mut sys).unwrap();
        let forgotten_path = h.main_dir.join("memory/FORGOTTEN.md");
        fs::write(&forgotten_path, "- carried by keep_v2 after failed takeover\n").unwrap();

        let state = inspect_return(&h.places, &mut sys).unwrap();
        // Simulate populate failing AFTER stop::stop durably wrote Phase::Started.
        let err =
            take_over_from_v1(&h.places, &state.report, 16 << 20, &mut sys, |_, _| Err(deckhand_protocol::error::Refusal::new(ErrorCode::BadArguments, "injected populate failure"))).unwrap_err();
        assert!(err.to_string().contains("injected populate failure"));

        let after_fail = inspect_return(&h.places, &mut sys).unwrap();
        assert!(matches!(after_fail.status, ReturnStatus::NeedsChoice { phase: Phase::Started, has_v2_store: true, .. }));
        let kept = keep_v2(&h.places, &after_fail.report, &mut sys).unwrap();
        assert!(!kept.already_active);
        let permit = may_start_core(&h.places, &mut sys).unwrap().expect("keep_v2 after Started activates cleanly");
        drop(permit);
        let live = open_offline(&h.places[0], h.data.join("v2/core.db")).unwrap();
        assert_eq!(memory::may_be_saved(live.model(), &Whose::Of(Owner::Everyone), "carried by keep_v2 after failed takeover").unwrap_err().code(), ErrorCode::Forgotten);
    }

    // Sub-scenario C: failed takeover (Phase::Started) -> user chooses go_back cleanly.
    {
        let h = BackHome::new();
        let mut sys = DummySystem::default();
        let gen1 = initial_switch_to_v2(&h, &mut sys);
        go_back(&h.places, gen1, &mut sys).unwrap();
        let state = inspect_return(&h.places, &mut sys).unwrap();
        assert!(take_over_from_v1(&h.places, &state.report, 16 << 20, &mut sys, |_, _| { Err(deckhand_protocol::error::Refusal::new(ErrorCode::BadArguments, "injected failure")) }).is_err());
        let after_fail = inspect_return(&h.places, &mut sys).unwrap();
        let rep = go_back(&h.places, after_fail.report.generation, &mut sys).unwrap();
        assert!(rep.v2_preserved);
        let rolled = inspect_return(&h.places, &mut sys).unwrap();
        assert!(matches!(rolled.status, ReturnStatus::NeedsChoice { phase: Phase::RolledBack, has_v2_store: true, .. }));
    }
}

fn make_fifo(path: &Path) {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let c_path = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `c_path` is a valid NUL-terminated path pointing inside our temporary fixture directory.
    let rc = unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) };
    assert_eq!(rc, 0, "mkfifo failed for {}: {}", path.display(), io::Error::last_os_error());
}

#[test]
fn profile_restore_refuses_redirected_base_symlink_and_legacy_manifest_without_base_id() {
    let h = BackHome::new();
    let mut sys = DummySystem::default();
    let gen1 = initial_switch_to_v2(&h, &mut sys);

    let orig_bytes = fs::read(&h.profile_path).unwrap();
    let rewritten_bytes = b"---\nmode: read-only\n---\nv2 rewritten for base test\n".to_vec();
    let entry = record_profile_backup(&h.places[0], gen1, &h.profile_path, &orig_bytes, &rewritten_bytes).unwrap();
    fs::write(&h.profile_path, &rewritten_bytes).unwrap();

    // 1. Replace `<main_dir>` itself with a symlink to another directory holding matching rewritten bytes.
    let redirected_main = h._temp.path().join("redirected-main");
    fs::create_dir_all(redirected_main.join("instructions/agents")).unwrap();
    fs::write(redirected_main.join("instructions/agents/worker.md"), &rewritten_bytes).unwrap();
    let real_main_aside = h._temp.path().join("main-real-aside");
    fs::rename(&h.main_dir, &real_main_aside).unwrap();
    std::os::unix::fs::symlink(&redirected_main, &h.main_dir).unwrap();

    let err = go_back(&h.places, gen1, &mut sys).unwrap_err();
    assert!(err.to_string().contains("base directory identity"), "unexpected redirected-base error: {err}");
    assert_eq!(fs::read(redirected_main.join("instructions/agents/worker.md")).unwrap(), rewritten_bytes, "redirected base target must never be overwritten");

    // Put real `<main_dir>` back.
    fs::remove_file(&h.main_dir).unwrap();
    fs::rename(&real_main_aside, &h.main_dir).unwrap();

    // 2. A legacy manifest entry lacking `base_id` MUST fail closed rather than silently trusting a new anchor.
    let manifest_path = h.data.join(format!("backups/profiles-{gen1}/manifest.json"));
    let good_manifest = fs::read(&manifest_path).unwrap();
    let legacy_manifest = json!({
        "entries": [{
            "backup_rel": entry.backup_rel,
            "target": entry.target,
            "original_sha256": entry.original_sha256,
            "rewritten_sha256": entry.rewritten_sha256,
        }]
    });
    fs::write(&manifest_path, serde_json::to_vec(&legacy_manifest).unwrap()).unwrap();
    assert!(go_back(&h.places, gen1, &mut sys).is_err(), "manifest without base_id must fail closed");
    assert_eq!(fs::read(&h.profile_path).unwrap(), rewritten_bytes);

    // 3. Restoring the valid manifest lets go_back complete cleanly and restore exact original bytes.
    fs::write(&manifest_path, good_manifest).unwrap();
    let rep = go_back(&h.places, gen1, &mut sys).unwrap();
    assert_eq!(rep.profiles_restored, vec![h.profile_path.clone()]);
    assert_eq!(fs::read(&h.profile_path).unwrap(), orig_bytes);
}

#[test]
fn fifo_in_profile_manifest_or_core_db_refuses_without_hanging() {
    // Subcase A: FIFO replacing rewritten profile file refuses immediately without hanging.
    {
        let h = BackHome::new();
        let mut sys = DummySystem::default();
        let gen1 = initial_switch_to_v2(&h, &mut sys);
        let orig = fs::read(&h.profile_path).unwrap();
        let rewritten = b"v2 rewritten\n".to_vec();
        record_profile_backup(&h.places[0], gen1, &h.profile_path, &orig, &rewritten).unwrap();
        fs::remove_file(&h.profile_path).unwrap();
        make_fifo(&h.profile_path);
        assert!(go_back(&h.places, gen1, &mut sys).is_err(), "FIFO profile must fail closed without hanging");
    }

    // Subcase B: FIFO replacing profile backup manifest refuses immediately without hanging.
    {
        let h = BackHome::new();
        let mut sys = DummySystem::default();
        let gen1 = initial_switch_to_v2(&h, &mut sys);
        let orig = fs::read(&h.profile_path).unwrap();
        let rewritten = b"v2 rewritten\n".to_vec();
        record_profile_backup(&h.places[0], gen1, &h.profile_path, &orig, &rewritten).unwrap();
        let manifest_path = h.data.join(format!("backups/profiles-{gen1}/manifest.json"));
        fs::remove_file(&manifest_path).unwrap();
        make_fifo(&manifest_path);
        assert!(go_back(&h.places, gen1, &mut sys).is_err(), "FIFO manifest must fail closed without hanging");
    }

    // Subcase C: FIFO replacing `v2/core.db` refuses both `keep_v2` and `take_over_from_v1` without hanging.
    {
        let h = BackHome::new();
        let mut sys = DummySystem::default();
        let gen1 = initial_switch_to_v2(&h, &mut sys);
        go_back(&h.places, gen1, &mut sys).unwrap();
        let db_path = h.data.join("v2/core.db");
        fs::remove_file(&db_path).unwrap();
        make_fifo(&db_path);
        let state = inspect_return(&h.places, &mut sys).unwrap();
        assert!(keep_v2(&h.places, &state.report, &mut sys).is_err(), "FIFO core.db must fail keep_v2 without hanging");
        assert!(take_over_from_v1(&h.places, &state.report, 16 << 20, &mut sys, |_, _| Ok(())).is_err(), "FIFO core.db must fail take_over without hanging");
    }
}

#[test]
fn keep_v2_refuses_disappearing_or_swapped_core_db_without_creating_empty_store() {
    // Subcase A: `v2/core.db` disappears AFTER PinnedV2Db::open and BEFORE Store::existing opens it.
    {
        let h = BackHome::new();
        let mut sys = DummySystem::default();
        let gen1 = initial_switch_to_v2(&h, &mut sys);
        go_back(&h.places, gen1, &mut sys).unwrap();
        fs::write(h.main_dir.join("memory/FORGOTTEN.md"), "- must not activate empty replacement\n").unwrap();
        let state = inspect_return(&h.places, &mut sys).unwrap();

        set_keep_v2_before_open_hook(Some(Box::new(|v2_dir| fs::remove_file(v2_dir.join("core.db")))));
        let err = keep_v2(&h.places, &state.report, &mut sys).unwrap_err();
        set_keep_v2_before_open_hook(None);
        assert!(err.to_string().contains("core.db") || err.to_string().contains("does not exist"), "unexpected error: {err}");
        assert!(!h.data.join("v2/core.db").exists(), "keep_v2 must NEVER create a replacement empty core.db");
        assert!(may_start_core(&h.places, &mut sys).is_err(), "v2 must stay paused after disappearing core.db");
    }

    // Subcase B: `v2/core.db` is swapped with a different empty store inode AFTER PinnedV2Db::open.
    {
        let h = BackHome::new();
        let mut sys = DummySystem::default();
        let gen1 = initial_switch_to_v2(&h, &mut sys);
        go_back(&h.places, gen1, &mut sys).unwrap();
        let decoy_dir = h._temp.path().join("decoy-v2");
        fs::create_dir_all(&decoy_dir).unwrap();
        let decoy_db = decoy_dir.join("core.db");
        drop(open_offline(&h.places[0], decoy_db.clone()).unwrap());
        let state = inspect_return(&h.places, &mut sys).unwrap();

        set_keep_v2_before_open_hook(Some(Box::new(move |v2_dir| {
            fs::remove_file(v2_dir.join("core.db"))?;
            fs::rename(&decoy_db, v2_dir.join("core.db"))
        })));
        let err = keep_v2(&h.places, &state.report, &mut sys).unwrap_err();
        set_keep_v2_before_open_hook(None);
        assert!(err.to_string().contains("identity"), "unexpected swap error: {err}");
        assert!(may_start_core(&h.places, &mut sys).is_err(), "v2 must stay paused after swapped core.db");
    }
}

#[test]
fn active_failed_takeover_interrupted_rollback_retry_restores_original_profile_bytes() {
    // Subcase A: Active (gen 1 with rewritten profile) -> v1 changes -> failed takeover (gen 2 Started) ->
    // interrupted rollback (mid-restore crash after durable RolledBack) -> retry restores exact v1 profile bytes!
    {
        let h = BackHome::new();
        let mut sys = DummySystem::default();
        let gen1 = initial_switch_to_v2(&h, &mut sys);
        assert_eq!(gen1, 1);

        let orig_bytes = fs::read(&h.profile_path).unwrap();
        let rewritten_bytes = b"---\nmode: read-only\n---\nv2 rewritten gen1 profile\n".to_vec();
        record_profile_backup(&h.places[0], gen1, &h.profile_path, &orig_bytes, &rewritten_bytes).unwrap();
        fs::write(&h.profile_path, &rewritten_bytes).unwrap();

        // Change v1 while gen 1 is Active so takeover is eligible.
        fs::write(h.main_dir.join("memory/FORGOTTEN.md"), "- changed in v1 while active\n").unwrap();
        let before_takeover = inspect_return(&h.places, &mut sys).unwrap();
        assert!(matches!(before_takeover.status, ReturnStatus::NeedsChoice { generation: 1, phase: Phase::Active, v1_changed: true, .. }));

        // Attempt takeover (gen 2) and fail during populate AFTER stop::stop wrote Started (gen 2).
        let err =
            take_over_from_v1(&h.places, &before_takeover.report, 16 << 20, &mut sys, |_, _| Err(deckhand_protocol::error::Refusal::new(ErrorCode::BadArguments, "injected gen2 populate failure")))
                .unwrap_err();
        assert!(err.to_string().contains("injected gen2 populate failure"));

        let after_fail = inspect_return(&h.places, &mut sys).unwrap();
        assert!(matches!(after_fail.status, ReturnStatus::NeedsChoice { generation: 2, phase: Phase::Started, has_v2_store: true, .. }));
        assert_eq!(fs::read(&h.profile_path).unwrap(), rewritten_bytes);

        // Interrupt go_back(gen 2) AFTER durable RolledBack is saved, mid-profile-restore (checkpoint 2).
        switch::FAULT.set(Some((2, libc::ENOSPC)));
        let fault = go_back(&h.places, 2, &mut sys).unwrap_err();
        assert_eq!(fault.raw_os_error(), Some(libc::ENOSPC));
        switch::FAULT.set(None);
        assert!(may_start_core(&h.places, &mut sys).is_err(), "v2 must refuse startup after interrupted rollback");

        // Retry go_back(gen 2) in Phase::RolledBack -> MUST resolve gen 1's backups and restore original bytes!
        let rep = go_back(&h.places, 2, &mut sys).unwrap();
        assert_eq!(rep.generation, 2);
        assert!(!rep.already_rolled_back);
        assert!(rep.v2_preserved);
        assert_eq!(rep.profiles_restored, vec![h.profile_path.clone()]);
        assert_eq!(fs::read(&h.profile_path).unwrap(), orig_bytes, "retry must restore exact original v1 profile bytes");
    }

    // Subcase B: Active (gen 1 with rewritten profile) -> failed takeover (gen 2 Started) -> Keep v2 ->
    // later go_back(gen 2) STILL preserves profile_generation=1 and restores exact original bytes!
    {
        let h = BackHome::new();
        let mut sys = DummySystem::default();
        let gen1 = initial_switch_to_v2(&h, &mut sys);
        let orig_bytes = fs::read(&h.profile_path).unwrap();
        let rewritten_bytes = b"---\nmode: read-only\n---\nv2 rewritten before keep_v2\n".to_vec();
        record_profile_backup(&h.places[0], gen1, &h.profile_path, &orig_bytes, &rewritten_bytes).unwrap();
        fs::write(&h.profile_path, &rewritten_bytes).unwrap();

        fs::write(h.main_dir.join("memory/FORGOTTEN.md"), "- changed before failed takeover\n").unwrap();
        let before_takeover = inspect_return(&h.places, &mut sys).unwrap();
        assert!(
            take_over_from_v1(&h.places, &before_takeover.report, 16 << 20, &mut sys, |_, _| { Err(deckhand_protocol::error::Refusal::new(ErrorCode::BadArguments, "injected failure")) }).is_err()
        );

        let after_fail = inspect_return(&h.places, &mut sys).unwrap();
        let kept = keep_v2(&h.places, &after_fail.report, &mut sys).unwrap();
        assert_eq!(kept.generation, 2);
        let permit = may_start_core(&h.places, &mut sys).unwrap().expect("active after keep_v2");
        drop(permit);

        let rep = go_back(&h.places, 2, &mut sys).unwrap();
        assert_eq!(rep.profiles_restored, vec![h.profile_path.clone()]);
        assert_eq!(fs::read(&h.profile_path).unwrap(), orig_bytes);
    }
}

#[test]
fn profile_edit_saved_between_preflight_and_restore_is_preserved() {
    let h = BackHome::new();
    let mut sys = DummySystem::default();
    let gen1 = initial_switch_to_v2(&h, &mut sys);

    let orig_bytes = fs::read(&h.profile_path).unwrap();
    let rewritten_bytes = b"---\nmode: read-only\n---\nv2 rewritten before editor save\n".to_vec();
    let editor_saved_bytes = b"---\nmode: read-only\n---\nuser edit saved between preflight and restore\n".to_vec();
    record_profile_backup(&h.places[0], gen1, &h.profile_path, &orig_bytes, &rewritten_bytes).unwrap();
    fs::write(&h.profile_path, &rewritten_bytes).unwrap();

    // Preflight sees `rewritten_bytes`, then an editor saves `editor_saved_bytes` right before restore writes.
    let saved_clone = editor_saved_bytes.clone();
    set_before_profile_restore_hook(Some(Box::new(move |target| fs::write(target, &saved_clone))));
    let rep = go_back(&h.places, gen1, &mut sys).unwrap();
    set_before_profile_restore_hook(None);

    assert_eq!(fs::read(&h.profile_path).unwrap(), editor_saved_bytes, "user edit saved after preflight must never be clobbered");
    assert!(rep.profiles_restored.is_empty());
    assert_eq!(rep.profiles_kept_edited, vec![h.profile_path.clone()]);
    assert!(rep.names.contains(&h.profile_path.to_string_lossy().into_owned()));
}

#[test]
fn gen2_profile_backup_after_failed_takeover_and_keep_v2_carries_forward_gen1_profile() {
    let h = BackHome::new();
    let mut sys = DummySystem::default();
    let gen1 = initial_switch_to_v2(&h, &mut sys);

    // 1. Gen 1 rewrites profile A.
    let orig_a = fs::read(&h.profile_path).unwrap();
    let rewritten_a = b"---\nmode: read-only\n---\nv2 gen1 profile A\n".to_vec();
    record_profile_backup(&h.places[0], gen1, &h.profile_path, &orig_a, &rewritten_a).unwrap();
    fs::write(&h.profile_path, &rewritten_a).unwrap();

    // Prepare profile B for gen 2.
    let profile_b = h.main_dir.join("instructions/agents/planner.md");
    let orig_b = b"---\nmode: read-only\n---\nv1 original profile B\n".to_vec();
    let rewritten_b = b"---\nmode: read-only\n---\nv2 gen2 profile B\n".to_vec();
    fs::write(&profile_b, &orig_b).unwrap();

    // 2. v1 changes -> failed takeover (gen 2 Started) -> Keep v2 (gen 2 Active, still owning gen 1 profile A).
    fs::write(h.main_dir.join("memory/FORGOTTEN.md"), "- changed before gen2\n").unwrap();
    let before_takeover = inspect_return(&h.places, &mut sys).unwrap();
    assert!(take_over_from_v1(&h.places, &before_takeover.report, 16 << 20, &mut sys, |_, _| Err(deckhand_protocol::error::Refusal::new(ErrorCode::BadArguments, "injected failure"))).is_err());
    let after_fail = inspect_return(&h.places, &mut sys).unwrap();
    let kept = keep_v2(&h.places, &after_fail.report, &mut sys).unwrap();
    assert_eq!(kept.generation, 2);

    // 3. Gen 2 records backup for profile B -> must carry forward gen 1 profile A into profiles-2!
    record_profile_backup(&h.places[0], 2, &profile_b, &orig_b, &rewritten_b).unwrap();
    fs::write(&profile_b, &rewritten_b).unwrap();

    // 4. Go-back for gen 2 MUST restore BOTH profile A and profile B to their exact v1 original bytes!
    let rep = go_back(&h.places, 2, &mut sys).unwrap();
    assert_eq!(fs::read(&h.profile_path).unwrap(), orig_a, "gen 1 profile A must be carried forward and restored");
    assert_eq!(fs::read(&profile_b).unwrap(), orig_b, "gen 2 profile B must be restored");
    assert!(rep.profiles_restored.contains(&h.profile_path));
    assert!(rep.profiles_restored.contains(&profile_b));
}
