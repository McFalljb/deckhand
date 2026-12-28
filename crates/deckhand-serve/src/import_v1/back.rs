//! Local Go-back (v2 -> v1) and Coming Back Again (v1 -> v2 or Keep v2) per plan §4.4–§4.5.
//!
//! Hard invariants:
//! - Every path passes `safe()` and `Places::new`'s real-home guard; never touches real user home/data/sockets.
//! - `go_back` verifies exclusive locks & clean stop, leaves v1 files byte-for-byte untouched,
//!   restores any backed-up rewritten profile files (without clobbering manual v2 edits), preserves `v2/`
//!   intact, and marks `v2-switch.json` phase = `rolled_back` (preserving generation & fingerprint).
//! - Coming back again enforces the explicit §4.4 choice between `TakeOverFromV1` (default after
//!   `rolled_back`) and `KeepV2`: jobs and services stay paused (`may_start_core` refuses) until chosen,
//!   the unchosen v2 store is kept as `v2.kept-<generation>/`, and the two stores are NEVER merged
//!   except carrying over forgotten note fingerprints (`FORGOTTEN.md` + prior v2 forgotten).
//! - Every transition is crash-safe and idempotent across retries via on-disk identity & hash checks.

use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use deckhand_core::engine::Cx;
use deckhand_core::memory;
use deckhand_files::read::{Links, Of, open};
use deckhand_files::write::{Lasts, write_atomic};
use deckhand_protocol::error::Refusal;
use serde::{Deserialize, Serialize};

use super::backup::{self, Snapshot};
use super::into::notes::{bring_v1_forgotten, carry_forgotten, open_offline_draft, read_previous_forgotten};
use super::into::settings::{ownership_digest, verify_staged_endpoints};
use super::locks;
use super::look::{self, Processes, Report, digest};
use super::publish;
use super::read::{self, V1};
use super::stop::{self, Control};
use super::switch::{Phase, Record, checkpoint, fingerprint, locked, selected};
use super::{Places, safe};
use crate::io::store::DraftStore;

const PROFILE_BACKUP_MANIFEST: &str = "manifest.json";
const MAX_PROFILE_BYTES: usize = 4 << 20;

/// Explicit §4.4 user choice when returning to v2 after rollback or after v1 changed while v2 was active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReturnChoice {
    /// Import v1 fresh into a new v2 generation, keeping the prior v2 store as `v2.kept-<gen>/`.
    /// Default after `Phase::RolledBack` because v1 was used last.
    TakeOverFromV1,
    /// Keep the existing `v2/` store intact, carrying over only v1's `FORGOTTEN.md` fingerprints.
    KeepV2,
}

/// Read-only inspection of where a data folder stands when v2 starts or returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReturnStatus {
    /// No v1 data and no switch record.
    Fresh,
    /// v1 data present, never switched yet.
    FirstSwitch,
    /// Prepared and v1 unchanged: ready for `may_start_core` to promote to `Active`.
    ReadyToActivate { generation: u64 },
    /// Active and v1 unchanged: normal v2 startup.
    Active { generation: u64 },
    /// Prepared, but v1 changed before v2 ever activated: must re-import as a new generation.
    MustReimport { generation: u64 },
    /// Both v1 and v2 have state (`RolledBack`, or `Active` with v1 changes): user must choose.
    /// Jobs and services remain paused (`may_start_core` refuses) until the choice completes.
    NeedsChoice { generation: u64, phase: Phase, default_choice: ReturnChoice, v1_changed: bool, has_v2_store: bool, jobs_and_services_paused: bool },
    /// Previous switch was interrupted (`Started`, `Publishing`, or `Refused`).
    Interrupted { generation: u64, phase: Phase },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReturnState {
    pub report: Report,
    pub status: ReturnStatus,
    /// Previous v1 app path named read-only in `update.json` (`backup` or `staged`), if present.
    pub previous_v1_app: Option<String>,
}

/// Record of one profile file rewritten during import so `go_back` can restore the exact original bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RewrittenProfile {
    /// Single-component filename under `<data dir>/backups/profiles-<generation>/`.
    pub backup_rel: String,
    /// Target profile path on disk.
    pub target: PathBuf,
    /// SHA-256 hex digest of the exact original bytes before rewrite.
    pub original_sha256: String,
    /// SHA-256 hex digest of the rewritten bytes written for v2.
    pub rewritten_sha256: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileBackupManifest {
    entries: Vec<RewrittenProfile>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GoBackReport {
    pub generation: u64,
    pub fingerprint: String,
    pub already_rolled_back: bool,
    pub v2_preserved: bool,
    pub profiles_restored: Vec<PathBuf>,
    pub profiles_already_original: Vec<PathBuf>,
    /// Profiles the user edited in v2 (neither original nor rewritten hash); never clobbered.
    pub profiles_kept_edited: Vec<PathBuf>,
    pub names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeepV2Report {
    pub generation: u64,
    pub fingerprint: String,
    pub forgotten_added: usize,
    pub already_active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakeOverReport {
    pub generation: u64,
    pub fingerprint: String,
    pub kept_v2: Option<PathBuf>,
    pub forgotten_from_v2: usize,
    pub forgotten_from_v1: usize,
}

fn profile_backup_dir(data: &Path, generation: u64) -> PathBuf {
    data.join(format!("backups/profiles-{generation}"))
}

fn read_regular_bytes(path: &Path, max: usize) -> io::Result<Vec<u8>> {
    safe(path);
    open(path, Links::Refuse, Of::Deckhand).and_then(|mut f| f.read_unchanged(max)).map_err(io::Error::other)
}

/// Records an original profile file under `<data dir>/backups/profiles-<generation>/` before or
/// alongside a v2 profile rewrite so `go_back` can restore the exact original bytes safely.
pub fn record_profile_backup(place: &Places, generation: u64, target: &Path, original: &[u8], rewritten: &[u8]) -> io::Result<RewrittenProfile> {
    safe(target);
    if generation == 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "generation must be non-zero"));
    }
    let data = place.folders.data.canonicalize()?;
    let backups = data.join("backups");
    safe(&backups);
    if !backups.try_exists()? {
        backup::make(&backups)?;
    }
    let dir = profile_backup_dir(&data, generation);
    safe(&dir);
    if !dir.try_exists()? {
        backup::make(&dir)?;
    }
    let manifest_path = dir.join(PROFILE_BACKUP_MANIFEST);
    let mut manifest: ProfileBackupManifest =
        if manifest_path.try_exists()? { serde_json::from_slice(&read_regular_bytes(&manifest_path, MAX_PROFILE_BYTES)?).map_err(io::Error::other)? } else { ProfileBackupManifest::default() };

    let original_sha256 = digest(original);
    let rewritten_sha256 = digest(rewritten);
    if let Some(existing) = manifest.entries.iter().find(|e| e.target == target) {
        if existing.original_sha256 == original_sha256 && existing.rewritten_sha256 == rewritten_sha256 {
            return Ok(existing.clone());
        }
        return Err(io::Error::other(format!("conflicting profile backup already exists for {}", target.display())));
    }

    let backup_rel = format!("profile-{}.orig", manifest.entries.len() + 1);
    let backup_file = dir.join(&backup_rel);
    safe(&backup_file);
    write_atomic(&backup_file, original, 0o600, Lasts::PowerCut).map_err(io::Error::other)?;
    if digest(&read_regular_bytes(&backup_file, MAX_PROFILE_BYTES)?) != original_sha256 {
        return Err(io::Error::other("profile backup verification failed"));
    }

    let entry = RewrittenProfile { backup_rel, target: target.to_path_buf(), original_sha256, rewritten_sha256 };
    manifest.entries.push(entry.clone());
    let raw = serde_json::to_vec(&manifest).map_err(io::Error::other)?;
    write_atomic(&manifest_path, &raw, 0o600, Lasts::PowerCut).map_err(io::Error::other)?;
    Ok(entry)
}

fn restore_rewritten_profiles(data: &Path, generation: u64, report: &mut GoBackReport) -> io::Result<()> {
    let dir = profile_backup_dir(data, generation);
    safe(&dir);
    let manifest_path = dir.join(PROFILE_BACKUP_MANIFEST);
    safe(&manifest_path);
    match manifest_path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
        Ok(m) if m.is_symlink() || !m.is_file() => return Err(io::Error::other("profile backup manifest is not a regular file")),
        Ok(_) => {}
    }

    let manifest: ProfileBackupManifest = serde_json::from_slice(&read_regular_bytes(&manifest_path, MAX_PROFILE_BYTES)?).map_err(io::Error::other)?;
    for entry in &manifest.entries {
        if Path::new(&entry.backup_rel).components().count() != 1 || !matches!(Path::new(&entry.backup_rel).components().next(), Some(Component::Normal(_))) {
            return Err(io::Error::other("invalid profile backup filename"));
        }
        safe(&entry.target);
        let backup_file = dir.join(&entry.backup_rel);
        let original = read_regular_bytes(&backup_file, MAX_PROFILE_BYTES)?;
        if digest(&original) != entry.original_sha256 {
            return Err(io::Error::other(format!("profile backup digest mismatch for {}", entry.target.display())));
        }

        let target_meta = entry.target.symlink_metadata()?;
        if target_meta.is_symlink() || !target_meta.is_file() {
            return Err(io::Error::other(format!("rewritten profile target is not a regular file: {}", entry.target.display())));
        }
        let current = read_regular_bytes(&entry.target, MAX_PROFILE_BYTES)?;
        let current_hash = digest(&current);
        if current_hash == entry.original_sha256 {
            report.profiles_already_original.push(entry.target.clone());
            continue;
        }
        if current_hash != entry.rewritten_sha256 {
            // User manually edited this profile in v2: never clobber their edits.
            report.profiles_kept_edited.push(entry.target.clone());
            report.names.push(entry.target.to_string_lossy().into_owned());
            continue;
        }

        let mode = target_meta.permissions().mode() & 0o777;
        let restore_mode = if mode == 0 { 0o600 } else { mode };
        checkpoint()?;
        write_atomic(&entry.target, &original, restore_mode, Lasts::PowerCut).map_err(io::Error::other)?;
        checkpoint()?;
        if digest(&read_regular_bytes(&entry.target, MAX_PROFILE_BYTES)?) != entry.original_sha256 {
            return Err(io::Error::other(format!("restored profile failed verification: {}", entry.target.display())));
        }
        report.profiles_restored.push(entry.target.clone());
    }
    Ok(())
}

fn previous_v1_app(v1: &V1) -> Option<String> {
    let Ok(here) = &v1.stores.update else { return None };
    if !here.it.backup.trim().is_empty() {
        Some(here.it.backup.clone())
    } else if !here.it.staged.trim().is_empty() {
        Some(here.it.staged.clone())
    } else {
        None
    }
}

/// Read-only inspection of switch/rollback state when v2 starts or returns. Never writes to disk.
pub fn inspect_return(places: &[Places; 2], system: &mut impl Processes) -> io::Result<ReturnState> {
    let report = look::check(places, system)?;
    if !report.has_v1 && report.record.is_none() {
        return Ok(ReturnState { report, status: ReturnStatus::Fresh, previous_v1_app: None });
    }
    let chosen = selected(places, &report)?;
    let v1 = read::read(chosen);
    let prev_app = previous_v1_app(&v1);
    let Some(record) = Record::load(&report)? else {
        return Ok(ReturnState { report, status: ReturnStatus::FirstSwitch, previous_v1_app: prev_app });
    };
    let snapshot = Snapshot::of(chosen, &v1)?;
    let fp_now = fingerprint(&snapshot, &v1)?;
    let sources_changed = record.plan.as_ref().and_then(|p| p.v1_sources.as_ref()).is_some_and(|want| v1.evidence.v1_semantic_digest().map_or(true, |now| now != *want));
    let v1_changed = fp_now != record.fingerprint || sources_changed;
    let has_v2_store = record.plan.as_ref().is_some_and(|p| locks::id(&report.data.join("v2")).ok().flatten() == Some(p.after));

    let status = match record.phase {
        Phase::Prepared if !v1_changed => ReturnStatus::ReadyToActivate { generation: record.generation },
        Phase::Prepared => ReturnStatus::MustReimport { generation: record.generation },
        Phase::Active if !v1_changed => ReturnStatus::Active { generation: record.generation },
        Phase::Active => {
            ReturnStatus::NeedsChoice { generation: record.generation, phase: Phase::Active, default_choice: ReturnChoice::KeepV2, v1_changed: true, has_v2_store, jobs_and_services_paused: true }
        }
        Phase::RolledBack => ReturnStatus::NeedsChoice {
            generation: record.generation,
            phase: Phase::RolledBack,
            default_choice: ReturnChoice::TakeOverFromV1,
            v1_changed,
            has_v2_store,
            jobs_and_services_paused: true,
        },
        Phase::Started | Phase::Publishing | Phase::Refused => ReturnStatus::Interrupted { generation: record.generation, phase: record.phase },
    };
    Ok(ReturnState { report, status, previous_v1_app: prev_app })
}

/// Local Go-back (v2 -> v1):
/// - Verifies exclusive locks and clean stop (no v1 or v2 process running).
/// - Leaves all v1 files byte-for-byte untouched.
/// - Restores any backed-up rewritten profile files (idempotently; never clobbers manual v2 edits).
/// - Preserves `v2/` cleanly on disk and marks `v2-switch.json` phase = `rolled_back`
///   (preserving generation & fingerprint; unwinding interrupted `Publishing` if needed).
/// - Crash-safe and idempotent across retries.
pub fn go_back(places: &[Places; 2], generation: u64, system: &mut impl Processes) -> io::Result<GoBackReport> {
    let (mut locks, mut record) = locked(places, system)?;
    if record.generation != generation {
        return Err(io::Error::other("not this generation"));
    }
    let data = record.consent.data.canonicalize()?;
    let mut out = GoBackReport { generation: record.generation, fingerprint: record.fingerprint.clone(), ..GoBackReport::default() };

    match record.phase {
        Phase::Prepared | Phase::Active => {
            // Verify v2/ matches the recorded generation before marking rolled_back.
            if let Some(plan) = &record.plan {
                let live = locks::id(&data.join("v2"))?;
                if live != Some(plan.after) {
                    return Err(io::Error::other("unrecognized v2 store; refusing rollback"));
                }
                out.v2_preserved = true;
            }
            restore_rewritten_profiles(&data, record.generation, &mut out)?;
            locks.verify(places)?;
            record.phase = Phase::RolledBack;
            record.save()?;
            Ok(out)
        }
        Phase::Publishing => {
            restore_rewritten_profiles(&data, record.generation, &mut out)?;
            publish::rollback_publishing(places, &mut locks, &mut record)?;
            out.v2_preserved = locks::id(&data.join("v2"))?.is_some();
            Ok(out)
        }
        Phase::RolledBack => {
            // Idempotent retry: re-check any remaining profile restores without modifying generation/fingerprint.
            restore_rewritten_profiles(&data, record.generation, &mut out)?;
            out.already_rolled_back = true;
            out.v2_preserved = locks::id(&data.join("v2"))?.is_some();
            Ok(out)
        }
        Phase::Started | Phase::Refused => Err(io::Error::other("no committed v2 generation to roll back")),
    }
}

/// Coming back again — **Keep what v2 had**:
/// - Valid when `phase == RolledBack` OR (`phase == Active` && v1 changed).
/// - Refuses if v1 is still running, if `v2/` is missing or unrecognized, or if `FORGOTTEN.md` is unreadable.
/// - Carries over v1's `FORGOTTEN.md` fingerprints into `v2/core.db` (Decided #8) without merging
///   any other v1 state into `v2/` and without touching any v1 file!
/// - Updates `v2-switch.json` fingerprint & phase = `Active` so `may_start_core` unpauses v2 cleanly.
/// - Crash-safe and idempotent across retries.
pub fn keep_v2(places: &[Places; 2], agreed: &Report, system: &mut impl Processes) -> io::Result<KeepV2Report> {
    let report = look::check(places, system)?;
    if report != *agreed {
        return Err(io::Error::other("switch state changed; ask again"));
    }
    let (locks, mut record) = locked(places, system)?;
    if record.generation != agreed.generation || Some(record.phase) != agreed.phase || record.consent.data != agreed.data {
        return Err(io::Error::other("switch state changed; ask again"));
    }
    let chosen = selected(places, &record.consent)?;
    let data = chosen.folders.data.canonicalize()?;
    let v2_dir = data.join("v2");
    safe(&v2_dir);

    let plan = record.plan.as_ref().ok_or_else(|| io::Error::other("no v2 store to keep; take over from v1 instead"))?;
    if locks::id(&v2_dir)? != Some(plan.after) {
        return Err(io::Error::other("v2 store missing or unrecognized; refusing to keep"));
    }

    let v1 = read::read(chosen);
    let snapshot = Snapshot::of(chosen, &v1)?;
    backup::check_private(chosen, &v1, &[&v2_dir])?;
    let fp_now = fingerprint(&snapshot, &v1)?;
    let sources_now = v1.evidence.v1_semantic_digest()?;
    let sources_changed = plan.v1_sources.as_ref().is_some_and(|want| *want != sources_now);
    let v1_changed = fp_now != record.fingerprint || sources_changed;

    match record.phase {
        Phase::Active if !v1_changed => {
            return Ok(KeepV2Report { generation: record.generation, fingerprint: record.fingerprint, forgotten_added: 0, already_active: true });
        }
        Phase::RolledBack | Phase::Active => {}
        Phase::Prepared | Phase::Started | Phase::Publishing | Phase::Refused => {
            return Err(io::Error::other("cannot keep v2 from this switch phase"));
        }
    }

    // Decided #8: NEVER merge v1 into v2, EXCEPT always carry over v1's FORGOTTEN.md fingerprints!
    let mut forgotten_added = 0usize;
    let v2_db = v2_dir.join("core.db");
    safe(&v2_db);
    if v2_db.symlink_metadata().is_ok() {
        let carry = carry_forgotten(chosen, &v1, &v2_db)?;
        if let Some(held_file) = carry.held {
            return Err(io::Error::other(format!("{held_file} cannot be read; holding v2 activation until repaired")));
        }
        forgotten_added = carry.added;
    }

    locks.verify(places)?;
    record.fingerprint = fp_now.clone();
    if let Some(plan) = &mut record.plan
        && plan.v1_sources.is_some()
    {
        plan.v1_sources = Some(sources_now);
    }
    record.phase = Phase::Active;
    record.save()?;
    Ok(KeepV2Report { generation: record.generation, fingerprint: fp_now, forgotten_added, already_active: false })
}

/// Coming back again — **Take over from v1 again** (default after `Phase::RolledBack`):
/// - Valid when `phase == RolledBack`, or `Active`/`Prepared` with v1 changes.
/// - NEVER imports over an unchanged `Active` v2 store (§4.4).
/// - Reads prior `v2/core.db` forgotten fingerprints from a private read-only scratch copy (never mutating `v2/`).
/// - Stops any running v1 via `stop::stop`, backs up v1 to `backups/v1-<new_gen>/`, stages a fresh store
///   in pathless `DraftStore` with BOTH prior v2 forgotten prints AND v1 `FORGOTTEN.md` carried over first
///   (and NEVER merging old v2's other state), installs via strict `NOREPLACE`, and publishes via `publish::publish`
///   which preserves the unchosen prior v2 store as `v2.kept-<new_gen>/`!
pub fn take_over_from_v1(
    places: &[Places; 2],
    agreed: &Report,
    import_bytes: u64,
    system: &mut impl Control,
    populate: impl FnOnce(&mut Cx<'_>, &V1) -> Result<(), Refusal>,
) -> io::Result<TakeOverReport> {
    // Enforce §4.4: never silently import over an unchanged Active v2 store.
    let current = inspect_return(places, system)?;
    if current.report != *agreed {
        return Err(io::Error::other("switch state changed; ask again"));
    }
    match current.status {
        ReturnStatus::NeedsChoice { .. } | ReturnStatus::MustReimport { .. } => {}
        ReturnStatus::Active { .. } => return Err(io::Error::other("v2 is active and v1 has not changed; never import over active v2")),
        ReturnStatus::ReadyToActivate { .. } => return Err(io::Error::other("v2 is already prepared and v1 has not changed")),
        ReturnStatus::Fresh | ReturnStatus::FirstSwitch | ReturnStatus::Interrupted { .. } => {
            return Err(io::Error::other("not in a return-to-v2 state"));
        }
    }

    let chosen = selected(places, agreed)?;
    let data_root = chosen.folders.data.canonicalize()?;
    let old_v2 = data_root.join("v2");
    let had_old_v2 = locks::id(&old_v2)?.is_some();

    // Read prior v2 forgotten prints from a private read-only scratch copy BEFORE stop/publish touches `v2/`.
    let prior_forgotten = if had_old_v2 {
        let v1_pre = read::read(chosen);
        backup::check_private(chosen, &v1_pre, &[&old_v2, &chosen.scratch])?;
        read_previous_forgotten(chosen, &old_v2)?
    } else {
        Vec::new()
    };

    // Stop any running v1, back up v1, mint a fresh generation & `v2.partial-<new_gen>/`.
    let switch = stop::stop(places, agreed, import_bytes, system)?;
    let new_gen = switch.generation();
    let new_fp = {
        let v1 = switch.source();
        let snap = Snapshot::of(chosen, v1)?;
        fingerprint(&snap, v1)?
    };

    let (forgotten_from_v2, forgotten_from_v1) = {
        let stage = switch.verified_stage()?;
        stage.revalidate_pristine(None)?;
        stage.verify_private()?;

        let budget = stage.draft_budget();
        let max_image_bytes = budget / 2;
        if max_image_bytes < 4096 {
            return Err(io::Error::other("import budget too small for staged store and verification copy"));
        }

        let draft = Arc::new(Mutex::new(DraftStore::empty(max_image_bytes)));
        let mut core = open_offline_draft(chosen, Arc::clone(&draft))?;
        let mut v1_forgotten_count = 0usize;
        let mut io_err: Option<io::Error> = None;

        let unit = core
            .try_unit(|cx| {
                cx.lasts();
                // 1. Prior v2 forgotten fingerprints ALWAYS come in FIRST.
                for row in &prior_forgotten {
                    memory::brings_forgotten_row(cx, row.clone());
                }
                // 2. v1 FORGOTTEN.md comes in SECOND (fail-closed if unreadable).
                match bring_v1_forgotten(cx, stage.source()) {
                    Ok(n) => v1_forgotten_count = n,
                    Err(e) => {
                        io_err = Some(e);
                        return Err(Refusal::new(deckhand_protocol::error::ErrorCode::NotReadable, "FORGOTTEN.md cannot be read"));
                    }
                }
                // 3. Populate fresh v1 state (NEVER merging prior v2 projects/sessions/jobs/settings).
                populate(cx, stage.source())?;
                Ok(())
            })
            .map_err(|_| io::Error::other("offline core broke during take-over import"))?;
        if let Some(e) = io_err {
            return Err(e);
        }
        unit.map_err(|why| io::Error::other(format!("take-over import unit refused: {why}")))?;

        core.check();
        let expected_forgotten = memory::forgotten(core.model()).map_err(|w| io::Error::other(w.to_string()))?.count();
        drop(core);

        let mut draft = Arc::try_unwrap(draft).map_err(|_| io::Error::other("draft store still referenced"))?.into_inner().map_err(|_| io::Error::other("draft store lock poisoned"))?;
        let temp = stage.open_temp_db()?;
        let (image, expected_file) = draft.seal_into(temp.meta(), max_image_bytes).map_err(io::Error::other)?;
        if image.len().saturating_mul(2) > budget {
            return Err(io::Error::other("serialized store and verification copy exceed admitted import budget"));
        }
        drop(draft);

        let reload_budget = budget.saturating_sub(image.len());
        let reload_store = Arc::new(Mutex::new(DraftStore::from_image(&image, &expected_file, reload_budget).map_err(io::Error::other)?));
        let reopened = open_offline_draft(chosen, Arc::clone(&reload_store))?;
        if reload_store.lock().map_err(|_| io::Error::other("reload store lock poisoned"))?.may_lack() {
            return Err(io::Error::other("serialized staging store failed file-identity verification"));
        }
        reopened.check();
        let actual_forgotten = memory::forgotten(reopened.model()).map_err(|w| io::Error::other(w.to_string()))?.count();
        if actual_forgotten != expected_forgotten {
            return Err(io::Error::other(format!("carried forgotten count diverged after reload: {actual_forgotten} != {expected_forgotten}")));
        }
        verify_staged_endpoints(chosen, stage.source(), &[])?;
        let final_ownership = ownership_digest(chosen, stage.source(), &[])?;
        drop(reopened);
        drop(reload_store);

        temp.install(&image, vec![], final_ownership)?;
        (prior_forgotten.len(), v1_forgotten_count)
    };

    // Publish atomically moves old `v2/` -> `v2.kept-<new_gen>/` and `v2.partial-<new_gen>/` -> `v2/`.
    publish::publish(switch)?;

    let kept_v2 = if had_old_v2 {
        let kept = data_root.join(format!("v2.kept-{new_gen}"));
        if !kept.is_dir() {
            return Err(io::Error::other(format!("expected kept v2 store at {}", kept.display())));
        }
        Some(kept)
    } else {
        None
    };

    Ok(TakeOverReport { generation: new_gen, fingerprint: new_fp, kept_v2, forgotten_from_v2, forgotten_from_v1 })
}
