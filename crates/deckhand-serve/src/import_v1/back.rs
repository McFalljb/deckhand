//! Local Go-back (v2 -> v1) and Coming Back Again (v1 -> v2 or Keep v2) per plan §4.4–§4.5.
//!
//! Hard invariants:
//! - Every path passes `safe()` and `Places::new`'s real-home guard; never touches real user home/data/sockets.
//! - Profile backup & restoration strictly confine targets to approved harness profile roots in production
//!   and traverse every parent directory with descriptor-pinned `O_DIRECTORY | O_NOFOLLOW` handles.
//! - `go_back` verifies exclusive locks & clean stop, records durable `Phase::RolledBack` intent BEFORE
//!   restoring any rewritten profile, leaves v1 files byte-for-byte untouched, and preserves `v2/` intact.
//! - Coming back again enforces the explicit §4.4 choice between `TakeOverFromV1` (default after
//!   `rolled_back`) and `KeepV2`: jobs and services stay paused (`may_start_core` refuses) until chosen,
//!   fails closed if an expected `v2/core.db` is missing, keeps the unchosen v2 store as `v2.kept-<gen>/`,
//!   and NEVER merges the two stores except carrying over forgotten note fingerprints.
//! - Failed takeovers (`Phase::Started` / `Phase::Refused` with intact prior `v2/`) remain cleanly
//!   recoverable via `inspect_return`, `take_over_from_v1`, `keep_v2`, or `go_back`.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use deckhand_core::engine::Cx;
use deckhand_core::memory;
use deckhand_files::write::{self, Sync as WriteSync};
use deckhand_protocol::error::Refusal;
use rustix::fs::{AtFlags, Mode, OFlags};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};

use super::backup::{self, Snapshot};
use super::into::notes::{bring_v1_forgotten, carry_forgotten, open_offline, open_offline_draft, read_previous_forgotten};
use super::into::settings::{ownership_digest, verify_staged_endpoints};
use super::locks::{self, Id};
use super::look::{self, Processes, Report, digest};
use super::publish;
use super::read::{self, V1};
use super::stop::{self, Control};
use super::switch::{Phase, Record, checkpoint, fingerprint, locked, selected};
use super::{Places, safe};
use crate::io::store::DraftStore;

const PROFILE_BACKUP_MANIFEST: &str = "manifest.json";
const MAX_PROFILE_BYTES: usize = 4 << 20;
const MAX_PROFILE_DEPTH: usize = 8;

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
    /// Both v1 and v2 have state (`RolledBack`, `Active` with v1 changes, or an interrupted takeover
    /// whose prior `v2/` store is still intact): user must choose.
    /// Jobs and services remain paused (`may_start_core` refuses) until the choice completes.
    NeedsChoice { generation: u64, phase: Phase, default_choice: ReturnChoice, v1_changed: bool, has_v2_store: bool, jobs_and_services_paused: bool },
    /// Previous switch was interrupted without a prior intact v2 store (`Started`, `Publishing`, or `Refused`).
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
    /// Target profile path on disk (must reside within an approved harness profile root).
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

fn open_dir_nofollow(parent: BorrowedFd<'_>, name: &str, euid: u32) -> io::Result<File> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid directory component"));
    }
    let fd = rustix::fs::openat(parent, name, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty())?;
    let dir = File::from(fd);
    let meta = dir.metadata()?;
    if !meta.is_dir() || meta.uid() != euid {
        return Err(io::Error::other(format!("directory failed ownership/type check: {name}")));
    }
    Ok(dir)
}

fn ensure_private_dir_nofollow(parent: BorrowedFd<'_>, name: &str, expected_dev: u64, euid: u32) -> io::Result<File> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid directory component"));
    }
    match rustix::fs::mkdirat(parent, name, Mode::RWXU) {
        Ok(()) | Err(Errno::EXIST) => {}
        Err(e) => return Err(e.into()),
    }
    let dir = open_dir_nofollow(parent, name, euid)?;
    let meta = dir.metadata()?;
    if (meta.mode() & 0o077) != 0 || meta.dev() != expected_dev {
        return Err(io::Error::other(format!("private directory failed mode/device check: {name}")));
    }
    Ok(dir)
}

fn read_regular_at(dir: BorrowedFd<'_>, name: &str, euid: u32, max: usize) -> io::Result<(Vec<u8>, u32)> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid filename"));
    }
    let fd = rustix::fs::openat(dir, name, OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty())?;
    let file = File::from(fd);
    let meta = file.metadata()?;
    if !meta.is_file() || meta.nlink() != 1 || meta.uid() != euid {
        return Err(io::Error::other(format!("file failed regular/ownership/hardlink check: {name}")));
    }
    let mut buf = Vec::new();
    file.take((max as u64).saturating_add(1)).read_to_end(&mut buf)?;
    if buf.len() > max {
        return Err(io::Error::other(format!("file exceeds size limit: {name}")));
    }
    Ok((buf, meta.mode() & 0o777))
}

fn write_atomic_at(dir: BorrowedFd<'_>, dir_file: &File, name: &str, bytes: &[u8], mode: u32, euid: u32, with_checkpoints: bool) -> io::Result<()> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid filename"));
    }
    let mut raw = [0u8; 8];
    deckhand_os::machine::random(&mut raw);
    let nonce: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    let tmp_name = format!(".dh-tmp-{nonce}");
    let create_mode = Mode::from_raw_mode((mode & 0o777) as _);
    let fd = rustix::fs::openat(dir, &tmp_name, OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC, create_mode)?;
    let mut file = File::from(fd);
    let result = (|| -> io::Result<()> {
        let meta = file.metadata()?;
        if !meta.is_file() || meta.nlink() != 1 || meta.uid() != euid {
            return Err(io::Error::other("created temp file failed ownership/type check"));
        }
        file.write_all(bytes)?;
        write::sync(&file, WriteSync::InOrder)?;
        if with_checkpoints {
            checkpoint()?;
        }
        rustix::fs::renameat(dir, &tmp_name, dir, name)?;
        write::sync(dir_file, WriteSync::Kept)?;
        if with_checkpoints {
            checkpoint()?;
        }
        Ok(())
    })();
    if let Err(err) = result {
        let _ = rustix::fs::unlinkat(dir, &tmp_name, AtFlags::empty());
        return Err(err);
    }
    Ok(())
}

/// Approved production profile root pairs `(trusted_base_dir, required_no_follow_subpath)`.
fn approved_profile_roots(place: &Places, v1: &V1) -> Vec<(PathBuf, &'static [&'static str])> {
    let mut roots: Vec<(PathBuf, &'static [&'static str])> = Vec::new();
    if let Ok(ws) = &v1.workspace {
        if !ws.it.settings.home_dir.trim().is_empty() {
            let main_dir = PathBuf::from(&ws.it.settings.home_dir);
            roots.push((main_dir.clone(), &["instructions", "agents"]));
            roots.push((main_dir.clone(), &["instructions", "prompts"]));
            roots.push((main_dir, &["atlas"]));
        }
        for project in &ws.it.projects {
            if !project.cwd.trim().is_empty() {
                let cwd = PathBuf::from(&project.cwd);
                roots.push((cwd.clone(), &[".pi", "agents"]));
                roots.push((cwd.clone(), &[".claude", "agents"]));
                roots.push((cwd, &[".deckhand", "agents"]));
            }
        }
    }
    roots.push((place.folders.data.clone(), &["atlas"]));
    roots.push((place.home.clone(), &[".pi", "agent", "agents"]));
    roots.push((place.home.clone(), &[".claude", "agents"]));
    roots.push((place.home.clone(), &[".codex", "agents"]));
    roots.push((place.home.clone(), &[".gemini", "antigravity", "agents"]));
    roots
}

/// Production-enforced confinement + descriptor-pinned no-follow traversal to a profile file's parent directory.
/// Rejects any path outside approved harness profile roots, any `..` component, and any symlinked ancestor
/// under the trusted base directory.
fn open_confined_profile_parent(place: &Places, v1: &V1, target: &Path) -> io::Result<(File, String)> {
    safe(target);
    if !target.is_absolute() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "profile path must be absolute"));
    }
    if target.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "profile path must not contain '..'"));
    }

    let euid = rustix::process::geteuid().as_raw();
    for (base, sub_parts) in approved_profile_roots(place, v1) {
        let Ok(base_real) = base.canonicalize() else { continue };
        let mut expected_raw = base.clone();
        let mut expected_real = base_real.clone();
        for &part in sub_parts {
            expected_raw.push(part);
            expected_real.push(part);
        }
        let rel = target.strip_prefix(&expected_real).or_else(|_| target.strip_prefix(&expected_raw));
        let Ok(rel) = rel else { continue };

        let mut tail: Vec<&str> = Vec::new();
        let mut valid_tail = true;
        for comp in rel.components() {
            match comp {
                Component::Normal(c) => match c.to_str() {
                    Some(s) if !s.is_empty() && s != "." && s != ".." => tail.push(s),
                    _ => {
                        valid_tail = false;
                        break;
                    }
                },
                _ => {
                    valid_tail = false;
                    break;
                }
            }
        }
        if !valid_tail || tail.is_empty() || tail.len() > MAX_PROFILE_DEPTH {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid relative profile path"));
        }

        // Open the trusted canonical base dir, then walk EVERY subpath and parent component with O_NOFOLLOW!
        let base_fd = rustix::fs::open(&base_real, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())?;
        let mut cur_dir = File::from(base_fd);
        let base_meta = cur_dir.metadata()?;
        if !base_meta.is_dir() || base_meta.uid() != euid {
            return Err(io::Error::other(format!("profile base directory failed ownership check: {}", base_real.display())));
        }
        let (file_name, parent_tail) = tail.split_last().expect("non-empty");
        for &comp in sub_parts.iter().chain(parent_tail.iter()) {
            cur_dir = open_dir_nofollow(cur_dir.as_fd(), comp, euid)?;
        }
        return Ok((cur_dir, (*file_name).to_owned()));
    }

    Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("profile path is outside approved harness profile roots: {}", target.display())))
}

fn open_profile_backup_dir(data_root: &Path, generation: u64, create: bool) -> io::Result<Option<File>> {
    safe(data_root);
    let euid = rustix::process::geteuid().as_raw();
    let data_fd = rustix::fs::open(data_root, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())?;
    let data_dir = File::from(data_fd);
    let data_meta = data_dir.metadata()?;
    if !data_meta.is_dir() || data_meta.uid() != euid {
        return Err(io::Error::other("data directory failed ownership check"));
    }
    let gen_name = format!("profiles-{generation}");
    if create {
        let backups = ensure_private_dir_nofollow(data_dir.as_fd(), "backups", data_meta.dev(), euid)?;
        let gen_dir = ensure_private_dir_nofollow(backups.as_fd(), &gen_name, data_meta.dev(), euid)?;
        Ok(Some(gen_dir))
    } else {
        let backups = match open_dir_nofollow(data_dir.as_fd(), "backups", euid) {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let bmeta = backups.metadata()?;
        if (bmeta.mode() & 0o077) != 0 || bmeta.dev() != data_meta.dev() {
            return Err(io::Error::other("backups directory failed privacy/device check"));
        }
        let gen_dir = match open_dir_nofollow(backups.as_fd(), &gen_name, euid) {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let gmeta = gen_dir.metadata()?;
        if (gmeta.mode() & 0o077) != 0 || gmeta.dev() != data_meta.dev() {
            return Err(io::Error::other("profile backup directory failed privacy/device check"));
        }
        Ok(Some(gen_dir))
    }
}

/// Records an original profile file under `<data dir>/backups/profiles-<generation>/` before or
/// alongside a v2 profile rewrite so `go_back` can restore the exact original bytes safely.
/// Strictly confines `target` to approved harness profile roots with no-follow traversal.
pub fn record_profile_backup(place: &Places, generation: u64, target: &Path, original: &[u8], rewritten: &[u8]) -> io::Result<RewrittenProfile> {
    safe(target);
    if generation == 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "generation must be non-zero"));
    }
    if original.len() > MAX_PROFILE_BYTES || rewritten.len() > MAX_PROFILE_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "profile exceeds size limit"));
    }
    let v1 = read::read(place);
    // Enforce production confinement and no-follow parent traversal at backup time too.
    let _ = open_confined_profile_parent(place, &v1, target)?;

    let euid = rustix::process::geteuid().as_raw();
    let data = place.folders.data.canonicalize()?;
    let gen_dir = open_profile_backup_dir(&data, generation, true)?.expect("created");
    let mut manifest: ProfileBackupManifest = match read_regular_at(gen_dir.as_fd(), PROFILE_BACKUP_MANIFEST, euid, MAX_PROFILE_BYTES) {
        Ok((bytes, _)) => serde_json::from_slice(&bytes).map_err(io::Error::other)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => ProfileBackupManifest::default(),
        Err(e) => return Err(e),
    };

    let original_sha256 = digest(original);
    let rewritten_sha256 = digest(rewritten);
    if let Some(existing) = manifest.entries.iter().find(|e| e.target == target) {
        if existing.original_sha256 == original_sha256 && existing.rewritten_sha256 == rewritten_sha256 {
            return Ok(existing.clone());
        }
        return Err(io::Error::other(format!("conflicting profile backup already exists for {}", target.display())));
    }

    let backup_rel = format!("profile-{}.orig", manifest.entries.len() + 1);
    write_atomic_at(gen_dir.as_fd(), &gen_dir, &backup_rel, original, 0o600, euid, false)?;
    let (verify_bytes, _) = read_regular_at(gen_dir.as_fd(), &backup_rel, euid, MAX_PROFILE_BYTES)?;
    if digest(&verify_bytes) != original_sha256 {
        return Err(io::Error::other("profile backup verification failed"));
    }

    let entry = RewrittenProfile { backup_rel, target: target.to_path_buf(), original_sha256, rewritten_sha256 };
    manifest.entries.push(entry.clone());
    let raw = serde_json::to_vec(&manifest).map_err(io::Error::other)?;
    write_atomic_at(gen_dir.as_fd(), &gen_dir, PROFILE_BACKUP_MANIFEST, &raw, 0o600, euid, false)?;
    Ok(entry)
}

/// Validates manifest, backup digests, confinement, and no-follow parent descriptors before rollback starts.
fn preflight_rewritten_profiles(place: &Places, v1: &V1, data: &Path, generation: u64) -> io::Result<()> {
    let Some(gen_dir) = open_profile_backup_dir(data, generation, false)? else {
        return Ok(());
    };
    let euid = rustix::process::geteuid().as_raw();
    let (manifest_bytes, _) = match read_regular_at(gen_dir.as_fd(), PROFILE_BACKUP_MANIFEST, euid, MAX_PROFILE_BYTES) {
        Ok(v) => v,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let manifest: ProfileBackupManifest = serde_json::from_slice(&manifest_bytes).map_err(io::Error::other)?;
    for entry in &manifest.entries {
        if Path::new(&entry.backup_rel).components().count() != 1 || !matches!(Path::new(&entry.backup_rel).components().next(), Some(Component::Normal(_))) {
            return Err(io::Error::other("invalid profile backup filename"));
        }
        let (original, _) = read_regular_at(gen_dir.as_fd(), &entry.backup_rel, euid, MAX_PROFILE_BYTES)?;
        if digest(&original) != entry.original_sha256 {
            return Err(io::Error::other(format!("profile backup digest mismatch for {}", entry.target.display())));
        }
        let (parent_dir, file_name) = open_confined_profile_parent(place, v1, &entry.target)?;
        let _ = read_regular_at(parent_dir.as_fd(), &file_name, euid, MAX_PROFILE_BYTES)?;
    }
    Ok(())
}

fn restore_rewritten_profiles(place: &Places, v1: &V1, data: &Path, generation: u64, report: &mut GoBackReport) -> io::Result<()> {
    let Some(gen_dir) = open_profile_backup_dir(data, generation, false)? else {
        return Ok(());
    };
    let euid = rustix::process::geteuid().as_raw();
    let (manifest_bytes, _) = match read_regular_at(gen_dir.as_fd(), PROFILE_BACKUP_MANIFEST, euid, MAX_PROFILE_BYTES) {
        Ok(v) => v,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };

    let manifest: ProfileBackupManifest = serde_json::from_slice(&manifest_bytes).map_err(io::Error::other)?;
    for entry in &manifest.entries {
        if Path::new(&entry.backup_rel).components().count() != 1 || !matches!(Path::new(&entry.backup_rel).components().next(), Some(Component::Normal(_))) {
            return Err(io::Error::other("invalid profile backup filename"));
        }
        let (original, _) = read_regular_at(gen_dir.as_fd(), &entry.backup_rel, euid, MAX_PROFILE_BYTES)?;
        if digest(&original) != entry.original_sha256 {
            return Err(io::Error::other(format!("profile backup digest mismatch for {}", entry.target.display())));
        }

        // Pin parent directory with strict production confinement and no-follow traversal at every component.
        let (parent_dir, file_name) = open_confined_profile_parent(place, v1, &entry.target)?;
        let (current, mode) = read_regular_at(parent_dir.as_fd(), &file_name, euid, MAX_PROFILE_BYTES)?;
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

        let restore_mode = if mode == 0 { 0o600 } else { mode };
        write_atomic_at(parent_dir.as_fd(), &parent_dir, &file_name, &original, restore_mode, euid, true)?;
        let (after_bytes, _) = read_regular_at(parent_dir.as_fd(), &file_name, euid, MAX_PROFILE_BYTES)?;
        if digest(&after_bytes) != entry.original_sha256 {
            return Err(io::Error::other(format!("restored profile failed verification: {}", entry.target.display())));
        }
        report.profiles_restored.push(entry.target.clone());
    }
    Ok(())
}

/// Verifies via pinned no-follow descriptors that `v2_dir` matches `expected_id` and holds a readable
/// regular `core.db` file (never treating a missing database as an empty store).
fn verify_v2_store_db_present(v2_dir: &Path, expected_id: Id) -> io::Result<PathBuf> {
    safe(v2_dir);
    let euid = rustix::process::geteuid().as_raw();
    let dir_fd = rustix::fs::open(v2_dir, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty())?;
    let dir_file = File::from(dir_fd);
    let dir_meta = dir_file.metadata()?;
    if !dir_meta.is_dir() || (dir_meta.dev(), dir_meta.ino()) != expected_id || dir_meta.uid() != euid {
        return Err(io::Error::other("v2 store missing or unrecognized; refusing to continue"));
    }
    let db_fd = rustix::fs::openat(dir_file.as_fd(), "core.db", OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty())
        .map_err(|_| io::Error::other("v2 store is missing core.db; refusing to activate without preserving forgotten prints"))?;
    let db_file = File::from(db_fd);
    let db_meta = db_file.metadata()?;
    if !db_meta.is_file() || db_meta.nlink() != 1 || db_meta.uid() != euid || db_meta.dev() != expected_id.0 {
        return Err(io::Error::other("v2 store core.db failed regular-file/ownership verification"));
    }
    Ok(v2_dir.join("core.db"))
}

fn plan_for_existing_v2(after: Id, v1_sources: Option<String>) -> io::Result<publish::Plan> {
    let val = match v1_sources {
        Some(sources) => serde_json::json!({ "after": after, "plugins": [], "v1_sources": sources }),
        None => serde_json::json!({ "after": after, "plugins": [] }),
    };
    serde_json::from_value(val).map_err(io::Error::other)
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
    let expected_v2 = record.plan.as_ref().map(|p| p.after).or(record.previous);
    let has_v2_store = expected_v2.is_some_and(|want| locks::id(&report.data.join("v2")).ok().flatten() == Some(want));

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
        // A failed takeover before publication leaves the prior v2 store intact on disk; keep jobs/services
        // paused and present the return choice so the user can retry takeover, keep v2, or go back.
        Phase::Started | Phase::Refused if has_v2_store => ReturnStatus::NeedsChoice {
            generation: record.generation,
            phase: record.phase,
            default_choice: ReturnChoice::TakeOverFromV1,
            v1_changed,
            has_v2_store: true,
            jobs_and_services_paused: true,
        },
        Phase::Started | Phase::Publishing | Phase::Refused => ReturnStatus::Interrupted { generation: record.generation, phase: record.phase },
    };
    Ok(ReturnState { report, status, previous_v1_app: prev_app })
}

/// Local Go-back (v2 -> v1):
/// - Verifies exclusive locks and clean stop (no v1 or v2 process running).
/// - Preflight-checks confined profile backups, then durably records `Phase::RolledBack` BEFORE
///   modifying any profile so a crash mid-restore can never let `may_start_core` boot v2 on mixed profiles.
/// - Leaves all v1 files byte-for-byte untouched and preserves `v2/` cleanly on disk.
/// - Crash-safe and idempotent across retries.
pub fn go_back(places: &[Places; 2], generation: u64, system: &mut impl Processes) -> io::Result<GoBackReport> {
    let (mut locks, mut record) = locked(places, system)?;
    if record.generation != generation {
        return Err(io::Error::other("not this generation"));
    }
    let chosen = selected(places, &record.consent)?;
    let data = record.consent.data.canonicalize()?;
    let v1 = read::read(chosen);
    let mut out = GoBackReport { generation: record.generation, fingerprint: record.fingerprint.clone(), ..GoBackReport::default() };

    match record.phase {
        Phase::Prepared | Phase::Active => {
            if let Some(plan) = &record.plan {
                let live = locks::id(&data.join("v2"))?;
                if live != Some(plan.after) {
                    return Err(io::Error::other("unrecognized v2 store; refusing rollback"));
                }
                out.v2_preserved = true;
            }
            preflight_rewritten_profiles(chosen, &v1, &data, record.generation)?;
            locks.verify(places)?;
            // Durably record rollback intent FIRST so `may_start_core` refuses v2 if interrupted mid-restore.
            record.phase = Phase::RolledBack;
            record.save()?;
            restore_rewritten_profiles(chosen, &v1, &data, record.generation, &mut out)?;
            Ok(out)
        }
        Phase::Publishing => {
            preflight_rewritten_profiles(chosen, &v1, &data, record.generation)?;
            publish::rollback_publishing(places, &mut locks, &mut record)?;
            restore_rewritten_profiles(chosen, &v1, &data, record.generation, &mut out)?;
            out.v2_preserved = locks::id(&data.join("v2"))?.is_some();
            Ok(out)
        }
        Phase::RolledBack => {
            // Idempotent retry: finish any remaining profile restores without modifying generation/fingerprint.
            restore_rewritten_profiles(chosen, &v1, &data, record.generation, &mut out)?;
            out.already_rolled_back = out.profiles_restored.is_empty();
            out.v2_preserved = locks::id(&data.join("v2"))?.is_some();
            Ok(out)
        }
        Phase::Started | Phase::Refused => {
            // Recover from a failed takeover where the prior v2 store is still intact on disk.
            let Some(prev_v2) = record.previous else {
                return Err(io::Error::other("no committed v2 generation to roll back"));
            };
            if locks::id(&data.join("v2"))? != Some(prev_v2) {
                return Err(io::Error::other("unrecognized v2 store; refusing rollback"));
            }
            preflight_rewritten_profiles(chosen, &v1, &data, record.generation)?;
            locks.verify(places)?;
            record.plan = Some(plan_for_existing_v2(prev_v2, None)?);
            record.phase = Phase::RolledBack;
            record.save()?;
            restore_rewritten_profiles(chosen, &v1, &data, record.generation, &mut out)?;
            out.v2_preserved = true;
            Ok(out)
        }
    }
}

/// Coming back again — **Keep what v2 had**:
/// - Valid when `phase == RolledBack`, `phase == Active` with v1 changes, or recovering from a failed
///   takeover (`phase == Started | Refused`) whose prior `v2/` store is still intact.
/// - Fails closed if v1 is still running, if `v2/` or `v2/core.db` is missing/unrecognized, or if
///   `FORGOTTEN.md` is unreadable (never treating a missing `core.db` as an empty store).
/// - Carries over v1's `FORGOTTEN.md` fingerprints into `v2/core.db` (Decided #8) without merging
///   any other v1 state into `v2/` and without touching any v1 file.
/// - Updates `v2-switch.json` fingerprint & phase = `Active` so `may_start_core` unpauses v2 cleanly.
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

    let expected_v2 = record.plan.as_ref().map(|p| p.after).or(record.previous).ok_or_else(|| io::Error::other("no v2 store to keep; take over from v1 instead"))?;
    let v2_db = verify_v2_store_db_present(&v2_dir, expected_v2)?;

    let v1 = read::read(chosen);
    let snapshot = Snapshot::of(chosen, &v1)?;
    backup::check_private(chosen, &v1, &[&v2_dir])?;
    let fp_now = fingerprint(&snapshot, &v1)?;
    let sources_now = v1.evidence.v1_semantic_digest()?;
    let sources_changed = record.plan.as_ref().and_then(|p| p.v1_sources.as_ref()).is_some_and(|want| *want != sources_now);
    let v1_changed = fp_now != record.fingerprint || sources_changed;

    match record.phase {
        Phase::Active if !v1_changed => {
            return Ok(KeepV2Report { generation: record.generation, fingerprint: record.fingerprint, forgotten_added: 0, already_active: true });
        }
        Phase::RolledBack | Phase::Active | Phase::Started | Phase::Refused => {}
        Phase::Prepared | Phase::Publishing => {
            return Err(io::Error::other("cannot keep v2 from this switch phase"));
        }
    }

    // Verify existing `v2/core.db` opens cleanly and its forgotten table is readable before activation.
    {
        let core = open_offline(chosen, v2_db.clone())?;
        let _ = memory::forgotten(core.model()).map_err(|why| io::Error::other(why.to_string()))?.count();
    }

    // Decided #8: NEVER merge v1 into v2, EXCEPT always carry over v1's FORGOTTEN.md fingerprints!
    let carry = carry_forgotten(chosen, &v1, &v2_db)?;
    if let Some(held_file) = carry.held {
        return Err(io::Error::other(format!("{held_file} cannot be read; holding v2 activation until repaired")));
    }
    let forgotten_added = carry.added;

    locks.verify(places)?;
    record.fingerprint = fp_now.clone();
    match &mut record.plan {
        Some(plan) => {
            if plan.v1_sources.is_some() {
                plan.v1_sources = Some(sources_now);
            }
        }
        None => {
            record.plan = Some(plan_for_existing_v2(expected_v2, Some(sources_now))?);
        }
    }
    record.phase = Phase::Active;
    record.save()?;
    Ok(KeepV2Report { generation: record.generation, fingerprint: fp_now, forgotten_added, already_active: false })
}

/// Coming back again — **Take over from v1 again** (default after `Phase::RolledBack`):
/// - Valid when `phase == RolledBack`, `Active`/`Prepared` with v1 changes, or retrying after a failed
///   takeover (`Started`/`Refused` with intact prior `v2/`).
/// - NEVER imports over an unchanged `Active` v2 store (§4.4).
/// - Fails closed if an expected prior `v2/` or `v2/core.db` is missing so prior forgotten prints are never dropped.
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
    let record = Record::load(agreed)?.ok_or_else(|| io::Error::other("no switch record"))?;
    let expected_old_v2 = record.plan.as_ref().map(|p| p.after).or(record.previous);
    let actual_old_v2 = locks::id(&old_v2)?;
    if expected_old_v2 != actual_old_v2 {
        return Err(io::Error::other("prior v2 store missing or unrecognized; refusing takeover"));
    }
    let had_old_v2 = expected_old_v2.is_some();

    // Read prior v2 forgotten prints from a private read-only scratch copy BEFORE stop/publish touches `v2/`.
    // Fails closed if `v2/core.db` is missing or unreadable!
    let prior_forgotten = if let Some(expected_id) = expected_old_v2 {
        let _ = verify_v2_store_db_present(&old_v2, expected_id)?;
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
