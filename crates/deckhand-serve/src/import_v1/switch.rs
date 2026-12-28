//! One record outside the stores. Only a verified, locked generation can become active.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};

use deckhand_files::write::{self, Lasts, write_atomic};
use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, RenameFlags};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::Places;
use super::backup::{self, Snapshot};
use super::into::recovery;
use super::into::settings::{ownership_digest, verify_staged_endpoints};
use super::locks::{self, Id, LOCKS, Locks};
use super::look::{self, Process, Processes, Report, digest};
use super::publish::Plan;
use super::read::{self, V1};
use super::stop::{self, Control};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Started,
    Refused,
    Publishing,
    Prepared,
    Active,
    RolledBack,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    pub generation: u64,
    pub phase: Phase,
    pub consent: Report,
    pub fingerprint: String,
    pub writers: Vec<Process>,
    pub previous: Option<Id>,
    pub before: String,
    pub backup: Option<String>,
    pub plan: Option<Plan>,
    /// Last generation that durably recorded profile rewrites (`backups/profiles-<gen>/`).
    /// Inherited across switch attempts and rollback retries; advanced only when new profile backups are durably saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_generation: Option<u64>,
}

impl Record {
    pub fn load(report: &Report) -> io::Result<Option<Self>> {
        let raw = look::record_bytes(&report.data)?;
        if raw.as_deref().map(digest) != report.record {
            return Err(io::Error::other("switch changed; ask again"));
        }
        let Some(raw) = raw else { return Ok(None) };
        let record: Self = serde_json::from_slice(&raw)?;
        if record.generation == 0 || record.consent.data != report.data || record.consent.roots != report.roots {
            return Err(io::Error::other("the chosen folders changed since the switch"));
        }
        Ok(Some(record))
    }

    /// Loads the switch record from `data` while the caller holds `Locks::serialize`.
    pub fn load_locked(data: &Path) -> io::Result<Option<Self>> {
        let Some(raw) = look::record_bytes(data)? else { return Ok(None) };
        let record: Self = serde_json::from_slice(&raw)?;
        if record.generation == 0 || record.consent.data != data {
            return Err(io::Error::other("the chosen folders changed since the switch"));
        }
        Ok(Some(record))
    }

    pub fn save(&self) -> io::Result<()> {
        let bytes = serde_json::to_vec(self)?;
        if bytes.len() > 16 << 20 {
            return Err(io::Error::other("switch record too large"));
        }
        let file = self.consent.data.join("v2-switch.json");
        checkpoint()?;
        #[cfg(test)]
        SAVES.set(SAVES.get() + 1);
        write_atomic(&file, &bytes, 0o600, Lasts::PowerCut).map_err(io::Error::other)?;
        checkpoint()
    }

    pub fn verify_backup(&self) -> io::Result<()> {
        let path = self.consent.data.join(format!("backups/v1-{}/manifest.json", self.generation));
        super::safe(&path);
        let bytes = deckhand_files::read::read_own(&path, 64 << 20).map_err(io::Error::other)?;
        let raw = bytes.ok_or_else(|| io::Error::other("backup manifest missing"))?;
        if Some(digest(&raw)) != self.backup {
            return Err(io::Error::other("backup manifest changed"));
        }
        super::backup::verify(path.parent().unwrap(), &raw)
    }
}

/// All, and only, imported stores that v1 writes alone. Ordered rows, not page layout or WAL state.
pub(super) fn fingerprint(snapshot: &Snapshot, v1: &V1) -> io::Result<String> {
    let mut files = BTreeMap::new();
    for (name, (_, hash)) in &snapshot.files {
        if name.starts_with("job-notes") || name == Path::new("data/antigravity/accounts.json") {
            continue;
        }
        if name.to_string_lossy().starts_with("data/memory-timelines.db") && v1.timelines.as_ref().is_ok_and(|t| t.lost.is_empty()) {
            continue;
        }
        files.insert(name, hash);
    }
    let mut rows = vec![];
    if let Ok(all) = &v1.timelines {
        for (scope, timeline) in &all.it {
            let entries = timeline.entries.iter().map(|(n, e)| (n, e.at, &e.actor, &e.source, &e.text)).collect::<Vec<_>>();
            let blocks = timeline.blocks.iter().map(|(key, b)| (key, b.revision, &b.summary)).collect::<Vec<_>>();
            rows.push((scope, entries, blocks));
        }
    }
    Ok(digest(&serde_json::to_vec(&(files, &snapshot.unreadable, v1.timelines.is_ok(), rows))?))
}

pub(super) fn selected<'a>(places: &'a [Places; 2], report: &Report) -> io::Result<&'a Places> {
    places.iter().find(|place| place.folders.data == report.data).ok_or_else(|| io::Error::other("unknown data folder"))
}

/// Identity and SHA-256 digest of a verified `core.db` installed into a staging directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct InstalledDb {
    pub id: Id,
    pub sha256: String,
    #[serde(default)]
    pub recovery: BTreeMap<String, String>,
}

/// An import with both v1 locks held. Only returned after the last save and a verified backup.
pub struct Switch<'a> {
    pub(super) places: &'a [Places; 2],
    pub(super) locks: Locks,
    pub(super) record: Record,
    pub(super) stage_id: Id,
    pub(super) import_bytes: u64,
    pub(super) ownership_digest: RefCell<String>,
    pub(super) staged_endpoints: RefCell<Vec<String>>,
    pub(super) installed_db: RefCell<Option<InstalledDb>>,
    pub(super) stage_tainted: Cell<bool>,
    pub(super) v1: V1,
}
impl Switch<'_> {
    pub fn source(&self) -> &V1 {
        &self.v1
    }
    pub fn generation(&self) -> u64 {
        self.record.generation
    }
    pub fn data(&self) -> &Path {
        &self.record.consent.data
    }
    pub fn stage(&self) -> PathBuf {
        self.data().join(format!("v2.partial-{}", self.generation()))
    }
    /// Verifies and mints a stage capability owned by this locked switch generation.
    pub fn verified_stage(&self) -> io::Result<VerifiedStage<'_>> {
        let chosen = selected(self.places, &self.record.consent)?;
        let expected_name = format!("v2.partial-{}", self.generation());
        let mut stage = VerifiedStage::verify(
            self.places,
            chosen,
            &self.v1,
            Some(&self.locks),
            &expected_name,
            self.stage_id,
            self.import_bytes,
            Some(&self.ownership_digest),
            Some(&self.staged_endpoints),
            Some(&self.installed_db),
            Some(&self.stage_tainted),
        )?;
        stage.writers = &self.record.writers;
        Ok(stage)
    }
}

/// Hard upper bound on the in-memory staging footprint (serialized image + verification copy).
const MAX_DRAFT_FOOTPRINT: usize = 64 << 20;
const STAGE_DB_SIDECARS: [&str; 5] = ["core.db", "core.db-wal", "core.db-shm", "core.db-journal", "core.db.log"];

/// A verified, privately owned `v2.partial-<generation>` staging directory bound to a locked
/// source and destination identity. Cannot be constructed from an arbitrary path and never
/// exposes a destination pathname for SQLite writes.
pub struct VerifiedStage<'a> {
    places: &'a [Places; 2],
    chosen: &'a Places,
    v1: &'a V1,
    pub(super) writers: &'a [Process],
    locks: Option<&'a Locks>,
    root: PathBuf,
    root_id: Id,
    /// Pinned real data directory descriptor.
    root_dir: File,
    name: String,
    stage: PathBuf,
    stage_id: Id,
    /// Open directory descriptor pins `stage_id` in the kernel so every staging write and strict
    /// `NOREPLACE` install targets this exact directory object.
    stage_dir: File,
    import_bytes: u64,
    ownership_digest: String,
    switch_ownership: Option<&'a RefCell<String>>,
    staged_endpoints: Option<&'a RefCell<Vec<String>>>,
    installed_db: Option<&'a RefCell<Option<InstalledDb>>>,
    stage_tainted: Option<&'a Cell<bool>>,
    installed: Cell<bool>,
}

/// Exclusively created owner-private temporary database file inside a pinned [`VerifiedStage`].
pub(crate) struct PinnedTempDb<'a> {
    stage: &'a VerifiedStage<'a>,
    name: String,
    file: File,
    meta: Metadata,
    id: Id,
    committed: bool,
}

impl Drop for PinnedTempDb<'_> {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        // Only unlink relative to the pinned stage descriptor if the entry still has our exact inode.
        if let Ok(st) = rustix::fs::statat(&self.stage.stage_dir, &self.name, AtFlags::SYMLINK_NOFOLLOW)
            && stat_id(&st) == self.id
        {
            let _ = rustix::fs::unlinkat(&self.stage.stage_dir, &self.name, AtFlags::empty());
        }
    }
}

impl<'a> PinnedTempDb<'a> {
    pub(crate) fn meta(&self) -> &Metadata {
        &self.meta
    }

    /// Writes the verified immutable SQLite image, fsyncs, checks exact length and SHA-256 by bounded
    /// descriptor reads, rechecks all invariants and staged endpoints immediately before strict native
    /// descriptor-relative `NOREPLACE` rename to `core.db`, and syncs the pinned directory.
    /// Any failure taints the owning `Switch` so publication cannot promote an unverified store.
    pub(crate) fn install(mut self, image: &[u8], staged_endpoints: Vec<String>, final_ownership: String, copies: &[recovery::Copy<'_>]) -> io::Result<()> {
        let result = self.install_inner(image, staged_endpoints, final_ownership, copies);
        if result.is_err() {
            self.stage.taint();
        }
        result
    }

    fn install_inner(&mut self, image: &[u8], staged_endpoints: Vec<String>, final_ownership: String, copies: &[recovery::Copy<'_>]) -> io::Result<()> {
        let expected_sha256 = digest(image);
        self.file.write_all(image)?;
        write::sync(&self.file, write::Sync::InOrder)?;

        let after_write = self.file.metadata()?;
        if (after_write.dev(), after_write.ino()) != self.id || after_write.nlink() != 1 || after_write.len() != image.len() as u64 {
            return Err(io::Error::other("temporary database file changed after write"));
        }

        // Verify exact length and SHA-256 by bounded descriptor reads from offset 0.
        self.file.seek(SeekFrom::Start(0))?;
        let (read_len, read_sha256) = hash_bounded_fd(&mut self.file, image.len())?;
        if read_len != image.len() || read_sha256 != expected_sha256 {
            return Err(io::Error::other("written temporary database failed length/SHA-256 readback verification"));
        }

        // Final recheck immediately before strict descriptor-relative NOREPLACE rename.
        self.stage.revalidate_pristine(Some((&self.name, self.id)))?;
        verify_staged_endpoints(self.stage.chosen, self.stage.v1, &staged_endpoints)?;
        if ownership_digest(self.stage.chosen, self.stage.v1, &staged_endpoints)? != final_ownership {
            return Err(io::Error::other("staged endpoint or account ownership drifted before install"));
        }

        let recovery = recovery::write_copies(&self.stage.stage_dir, copies)?;
        #[cfg(test)]
        run_after_last_check_hook(&self.stage.stage)?;

        recovery::verify(&self.stage.stage_dir, &recovery)?;
        rename_noreplace_in(self.stage.stage_dir.as_fd(), &self.name, "core.db")?;
        // From this point on, never unlink by path; leave uncertain partial generations unpublished.
        self.committed = true;

        write::sync(&self.stage.stage_dir, write::Sync::Kept)?;

        // Confirm `core.db` inside our pinned stage descriptor still has our exact inode.
        let installed_st = rustix::fs::statat(&self.stage.stage_dir, "core.db", AtFlags::SYMLINK_NOFOLLOW)?;
        if stat_id(&installed_st) != self.id || installed_st.st_nlink != 1 {
            return Err(io::Error::other("installed core.db identity mismatch inside pinned stage"));
        }

        // Confirm the stage name in the pinned root directory still points to our pinned stage inode.
        let dir_st = rustix::fs::statat(&self.stage.root_dir, &self.stage.name, AtFlags::SYMLINK_NOFOLLOW)?;
        if FileType::from_raw_mode(dir_st.st_mode) != FileType::Directory || stat_id(&dir_st) != self.stage.stage_id {
            return Err(io::Error::other("stage directory identity changed during installation; leaving generation unpublished"));
        }

        let installed = InstalledDb { id: self.id, sha256: expected_sha256, recovery };
        self.stage.installed.set(true);
        if let Some(slot) = self.stage.switch_ownership {
            *slot.borrow_mut() = final_ownership;
        }
        if let Some(slot) = self.stage.staged_endpoints {
            *slot.borrow_mut() = staged_endpoints;
        }
        if let Some(slot) = self.stage.installed_db {
            *slot.borrow_mut() = Some(installed);
        }
        Ok(())
    }
}

impl<'a> VerifiedStage<'a> {
    /// Single verifier used by `Switch::verified_stage` (and test fixtures) with no bypass path.
    #[allow(clippy::too_many_arguments)]
    fn verify(
        places: &'a [Places; 2],
        chosen: &'a Places,
        v1: &'a V1,
        locks: Option<&'a Locks>,
        expected_name: &str,
        expected_stage_id: Id,
        import_bytes: u64,
        switch_ownership: Option<&'a RefCell<String>>,
        staged_endpoints: Option<&'a RefCell<Vec<String>>>,
        installed_db: Option<&'a RefCell<Option<InstalledDb>>>,
        stage_tainted: Option<&'a Cell<bool>>,
    ) -> io::Result<Self> {
        if stage_tainted.is_some_and(Cell::get) {
            return Err(io::Error::other("stage installation failed; refusing to reuse tainted generation"));
        }
        if let Some(locks) = locks {
            locks.verify(places)?;
        }
        if !expected_name.starts_with("v2.partial-")
            || expected_name.len() <= "v2.partial-".len()
            || Path::new(expected_name).components().count() != 1
            || !matches!(Path::new(expected_name).components().next(), Some(Component::Normal(_)))
        {
            return Err(io::Error::other(format!("invalid stage directory name: {expected_name}")));
        }

        // Resolve the chosen data alias once against the locked root identity (§4.1 permits a symlinked data dir),
        // then pin the real directory descriptor and never follow links inside it.
        let data = &chosen.folders.data;
        super::safe(data);
        let root_meta = data.metadata()?;
        if !root_meta.is_dir() {
            return Err(io::Error::other(format!("data folder is not a real directory: {}", data.display())));
        }
        let root_id = (root_meta.dev(), root_meta.ino());
        if let Some(locks) = locks
            && locks.root_id(data) != Some(root_id)
        {
            return Err(io::Error::other(format!("data folder does not match locked root identity: {}", data.display())));
        }
        let root = data.canonicalize()?;
        let root_dir = OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(&root)?;
        let pinned_root_meta = root_dir.metadata()?;
        if !pinned_root_meta.is_dir() || (pinned_root_meta.dev(), pinned_root_meta.ino()) != root_id || locks::id(&root)? != Some(root_id) {
            return Err(io::Error::other(format!("data folder changed identity: {}", data.display())));
        }

        let stage = root.join(expected_name);
        super::safe(&stage);
        let entry_st = rustix::fs::statat(&root_dir, expected_name, AtFlags::SYMLINK_NOFOLLOW)?;
        if FileType::from_raw_mode(entry_st.st_mode) != FileType::Directory {
            return Err(io::Error::other(format!("stage is not a real directory: {}", stage.display())));
        }
        let stage_fd = rustix::fs::openat(&root_dir, expected_name, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty())
            .map_err(|why| io::Error::other(format!("stage is not a real directory: {}: {why}", stage.display())))?;
        let stage_dir = File::from(stage_fd);
        let stage_meta = stage_dir.metadata()?;
        let actual_stage_id = (stage_meta.dev(), stage_meta.ino());
        let euid = rustix::process::geteuid().as_raw();
        if !stage_meta.is_dir() || stat_id(&entry_st) != actual_stage_id {
            return Err(io::Error::other(format!("stage is not a real directory: {}", stage.display())));
        }
        if stage_meta.uid() != euid || stage_meta.mode() & 0o077 != 0 {
            return Err(io::Error::other(format!("stage directory must be owner-private (0700): {}", stage.display())));
        }
        if actual_stage_id != expected_stage_id || actual_stage_id.0 != root_id.0 || stage.parent() != Some(&root) {
            return Err(io::Error::other(format!("stage identity does not match switch generation: {}", stage.display())));
        }

        check_no_protected_alias(places, &stage, actual_stage_id)?;
        verify_stage_dir_pristine(&stage_dir, None)?;
        v1.evidence.verify(&root)?;
        let actual_ownership = ownership_digest(chosen, v1, &[])?;
        if let Some(want) = switch_ownership
            && *want.borrow() != actual_ownership
        {
            return Err(io::Error::other("account ownership changed before staging"));
        }

        Ok(Self {
            places,
            chosen,
            v1,
            writers: &[],
            locks,
            root,
            root_id,
            root_dir,
            name: expected_name.to_owned(),
            stage,
            stage_id: actual_stage_id,
            stage_dir,
            import_bytes,
            ownership_digest: actual_ownership,
            switch_ownership,
            staged_endpoints,
            installed_db,
            stage_tainted,
            installed: Cell::new(false),
        })
    }

    #[cfg(test)]
    pub(crate) fn for_test(places: &'a [Places; 2], chosen_idx: usize, v1: &'a V1, stage_name: &str, stage_id: Id) -> io::Result<Self> {
        Self::for_test_with_budget(places, chosen_idx, v1, stage_name, stage_id, 16 << 20)
    }

    #[cfg(test)]
    pub(crate) fn for_test_with_budget(places: &'a [Places; 2], chosen_idx: usize, v1: &'a V1, stage_name: &str, stage_id: Id, import_bytes: u64) -> io::Result<Self> {
        Self::verify(places, &places[chosen_idx], v1, None, stage_name, stage_id, import_bytes, None, None, None, None)
    }

    fn taint(&self) {
        self.installed.set(true);
        if let Some(tainted) = self.stage_tainted {
            tainted.set(true);
        }
    }

    pub(crate) fn places(&self) -> &Places {
        self.chosen
    }
    pub(crate) fn source(&self) -> &V1 {
        self.v1
    }
    pub(crate) fn draft_budget(&self) -> usize {
        usize::try_from(self.import_bytes).unwrap_or(MAX_DRAFT_FOOTPRINT).min(MAX_DRAFT_FOOTPRINT)
    }
    #[cfg(test)]
    pub(crate) fn path(&self) -> &Path {
        &self.stage
    }
    pub(crate) fn data_root(&self) -> &Path {
        &self.root
    }
    pub(crate) fn stage_dev(&self) -> u64 {
        self.stage_id.0
    }

    /// Re-verifies that the pinned stage directory descriptor still matches the verified directory entry
    /// in `root_dir`, is owned by the current user with private permissions, and is neither tainted nor installed.
    pub(crate) fn verify_stage_dir(&self) -> io::Result<BorrowedFd<'_>> {
        if self.stage_tainted.is_some_and(Cell::get) {
            return Err(io::Error::other("stage installation failed; refusing to reuse tainted generation"));
        }
        if self.installed.get() || self.installed_db.is_some_and(|slot| slot.borrow().is_some()) {
            return Err(io::Error::other("stage is not pristine; core.db was already installed"));
        }
        if let Some(locks) = self.locks {
            locks.verify(self.places)?;
        }
        let euid = rustix::process::geteuid().as_raw();
        let entry_st = rustix::fs::statat(&self.root_dir, &self.name, AtFlags::SYMLINK_NOFOLLOW)?;
        let stage_fd_meta = self.stage_dir.metadata()?;
        if FileType::from_raw_mode(entry_st.st_mode) != FileType::Directory
            || stat_id(&entry_st) != self.stage_id
            || (stage_fd_meta.dev(), stage_fd_meta.ino()) != self.stage_id
            || stage_fd_meta.uid() != euid
            || stage_fd_meta.mode() & 0o077 != 0
        {
            return Err(io::Error::other("stage directory identity changed during staging"));
        }
        Ok(self.stage_dir.as_fd())
    }

    /// Writes a single-component file exclusively inside the pinned stage directory descriptor using
    /// `openat(O_CREAT|O_EXCL|O_NOFOLLOW)` + strict `rename_noreplace_in`, then reads the published file
    /// back through the pinned directory descriptor (never re-resolving the stage pathname).
    pub(crate) fn write_file_noreplace(&self, name: &str, bytes: &[u8]) -> io::Result<Vec<u8>> {
        if name.is_empty() || name == "." || name == ".." || name.contains('/') || name.starts_with("core.db") {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid staged filename"));
        }
        let dir = self.verify_stage_dir()?;
        let euid = rustix::process::geteuid().as_raw();
        let mut raw = [0u8; 8];
        deckhand_os::machine::random(&mut raw);
        let nonce: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        let tmp_name = format!(".{name}.tmp-{nonce}");
        let fd = rustix::fs::openat(dir, &tmp_name, OFlags::RDWR | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::RUSR | Mode::WUSR)?;
        let mut file = File::from(fd);
        let write_result = (|| -> io::Result<()> {
            let meta = file.metadata()?;
            if !meta.is_file() || meta.nlink() != 1 || meta.uid() != euid || meta.mode() & 0o777 != 0o600 || meta.dev() != self.stage_id.0 {
                return Err(io::Error::other("created staged temp file failed ownership/mode checks"));
            }
            file.write_all(bytes)?;
            write::sync(&file, write::Sync::InOrder)?;
            let _ = self.verify_stage_dir()?;
            rename_noreplace_in(dir, &tmp_name, name)?;
            write::sync(&self.stage_dir, write::Sync::Kept)?;
            Ok(())
        })();
        if let Err(err) = write_result {
            let _ = rustix::fs::unlinkat(dir, &tmp_name, AtFlags::empty());
            return Err(err);
        }
        let rd_fd = rustix::fs::openat(dir, name, OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty())?;
        let rd = File::from(rd_fd);
        let rd_meta = rd.metadata()?;
        if !rd_meta.is_file() || rd_meta.nlink() != 1 || rd_meta.uid() != euid || rd_meta.dev() != self.stage_id.0 {
            return Err(io::Error::other("staged file failed identity verification on readback"));
        }
        let mut out = Vec::with_capacity(bytes.len());
        rd.take((bytes.len() as u64).saturating_add(1)).read_to_end(&mut out)?;
        if out.len() != bytes.len() {
            return Err(io::Error::other("staged file size changed on readback"));
        }
        Ok(out)
    }

    /// Re-verifies locks, root/stage directory identity via pinned descriptors, non-alias invariants,
    /// pristine stage contents (allowing at most one in-flight `allowed_temp` nonce file), decode-time
    /// source evidence, and account ownership digest.
    pub(crate) fn revalidate_pristine(&self, allowed_temp: Option<(&str, Id)>) -> io::Result<()> {
        if self.stage_tainted.is_some_and(Cell::get) {
            return Err(io::Error::other("stage installation failed; refusing to reuse tainted generation"));
        }
        if self.installed.get() || self.installed_db.is_some_and(|slot| slot.borrow().is_some()) {
            return Err(io::Error::other("stage is not pristine; core.db was already installed"));
        }
        if let Some(locks) = self.locks {
            locks.verify(self.places)?;
        }
        let data_meta = self.chosen.folders.data.metadata()?;
        let root_fd_meta = self.root_dir.metadata()?;
        if !data_meta.is_dir() || (data_meta.dev(), data_meta.ino()) != self.root_id || (root_fd_meta.dev(), root_fd_meta.ino()) != self.root_id || locks::id(&self.root)? != Some(self.root_id) {
            return Err(io::Error::other("data folder identity changed during staging"));
        }
        let euid = rustix::process::geteuid().as_raw();
        let entry_st = rustix::fs::statat(&self.root_dir, &self.name, AtFlags::SYMLINK_NOFOLLOW)?;
        let stage_fd_meta = self.stage_dir.metadata()?;
        if FileType::from_raw_mode(entry_st.st_mode) != FileType::Directory
            || stat_id(&entry_st) != self.stage_id
            || (stage_fd_meta.dev(), stage_fd_meta.ino()) != self.stage_id
            || stage_fd_meta.uid() != euid
            || stage_fd_meta.mode() & 0o077 != 0
        {
            return Err(io::Error::other("stage directory identity changed during staging"));
        }
        check_no_protected_alias(self.places, &self.stage, self.stage_id)?;
        verify_stage_dir_pristine(&self.stage_dir, allowed_temp)?;
        self.v1.evidence.verify(&self.root)?;
        self.v1.verify_domains(&self.root)?;
        if ownership_digest(self.chosen, self.v1, &[])? != self.ownership_digest {
            return Err(io::Error::other("v1 source files changed (account ownership drifted)"));
        }
        Ok(())
    }

    /// Exclusively creates an owner-private temporary file relative to the pinned stage directory descriptor.
    pub(crate) fn open_temp_db(&self) -> io::Result<PinnedTempDb<'_>> {
        let mut raw = [0u8; 8];
        deckhand_os::machine::random(&mut raw);
        let nonce: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        let name = format!(".core.db.tmp-{nonce}");
        let fd = rustix::fs::openat(&self.stage_dir, &name, OFlags::RDWR | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::RUSR | Mode::WUSR)?;
        let file = File::from(fd);
        let meta = file.metadata()?;
        let euid = rustix::process::geteuid().as_raw();
        if !meta.is_file() || meta.nlink() != 1 || meta.uid() != euid || meta.mode() & 0o777 != 0o600 || meta.dev() != self.stage_id.0 {
            return Err(io::Error::other("created temporary database file failed ownership/mode checks"));
        }
        let id = (meta.dev(), meta.ino());
        Ok(PinnedTempDb { stage: self, name, file, meta, id, committed: false })
    }

    /// Verifies that this stage lies outside every resolved v1 search root (called once workspace.json passed the gate).
    pub(crate) fn verify_private(&self) -> io::Result<()> {
        backup::check_private(self.chosen, self.v1, &[&self.stage])
    }
}

#[allow(clippy::unnecessary_cast, reason = "st_dev is i32 on macOS and u64 on Linux")]
pub(super) fn stat_id(st: &rustix::fs::Stat) -> Id {
    (st.st_dev as u64, st.st_ino as u64)
}

/// Strict native descriptor-relative no-replace rename inside `dir`.
/// Fails closed if the destination exists or if the OS/filesystem does not support native NOREPLACE.
/// Never falls back to a replace-capable rename.
fn rename_noreplace_in(dir: BorrowedFd<'_>, from: &str, to: &str) -> io::Result<()> {
    if from == to || from.is_empty() || to.is_empty() || from.contains('/') || to.contains('/') {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid descriptor-relative filename"));
    }
    #[cfg(target_os = "macos")]
    {
        if rustix::fs::statat(dir, to, AtFlags::SYMLINK_NOFOLLOW).is_ok() {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("destination already exists: {to}")));
        }
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        rustix::fs::renameat_with(dir, from, dir, to, RenameFlags::NOREPLACE).map_err(|errno| match errno {
            Errno::EXIST => io::Error::new(io::ErrorKind::AlreadyExists, format!("destination already exists: {to}")),
            Errno::NOSYS | Errno::NOTSUP | Errno::INVAL => io::Error::new(io::ErrorKind::Unsupported, format!("filesystem does not support strict NOREPLACE rename ({errno})")),
            other => io::Error::from(other),
        })
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (dir, from, to);
        Err(io::Error::new(io::ErrorKind::Unsupported, "strict NOREPLACE rename unsupported on this platform"))
    }
}

pub(super) fn hash_bounded_fd(file: &mut File, max_bytes: usize) -> io::Result<(usize, String)> {
    let mut hasher = Sha256::new();
    let mut total = 0usize;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n);
        if total > max_bytes {
            return Err(io::Error::other(format!("file exceeds bounded read limit ({max_bytes} bytes)")));
        }
        hasher.update(&buf[..n]);
    }
    let hex: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok((total, hex))
}

fn check_no_protected_alias(places: &[Places; 2], stage: &Path, stage_id: Id) -> io::Result<()> {
    for place in places {
        let data = &place.folders.data;
        let Ok(data_real) = data.canonicalize() else { continue };
        if let Ok(m) = data_real.symlink_metadata()
            && (m.dev(), m.ino()) == stage_id
        {
            return Err(io::Error::other(format!("stage aliases data folder {}", data.display())));
        }
        let mut protected = vec![data_real.join("v2"), data_real.join("backups")];
        if let Ok(entries) = look::names(&data_real) {
            for entry in entries {
                if entry.file_name().is_some_and(|n| n.to_string_lossy().starts_with("v2.kept-")) {
                    protected.push(entry);
                }
            }
        }
        for prot in protected {
            if stage == prot || stage.starts_with(&prot) || prot.starts_with(stage) {
                return Err(io::Error::other(format!("stage aliases protected path {}", prot.display())));
            }
            if let Ok(real_prot) = prot.canonicalize()
                && (stage == real_prot || stage.starts_with(&real_prot) || real_prot.starts_with(stage))
            {
                return Err(io::Error::other(format!("stage aliases protected path {}", prot.display())));
            }
            for meta in [prot.symlink_metadata().ok(), prot.metadata().ok()].into_iter().flatten() {
                if (meta.dev(), meta.ino()) == stage_id {
                    return Err(io::Error::other(format!("stage shares inode with protected path {}", prot.display())));
                }
            }
        }
    }
    Ok(())
}

fn verify_stage_dir_pristine(stage_dir: &File, allowed_temp: Option<(&str, Id)>) -> io::Result<()> {
    let euid = rustix::process::geteuid().as_raw();
    for name in STAGE_DB_SIDECARS {
        match rustix::fs::statat(stage_dir, name, AtFlags::SYMLINK_NOFOLLOW) {
            Err(Errno::NOENT) => continue,
            Err(e) => return Err(e.into()),
            Ok(st) => {
                let ft = FileType::from_raw_mode(st.st_mode);
                if ft == FileType::Symlink || ft != FileType::RegularFile {
                    return Err(io::Error::other(format!("stage database or sidecar is a symlink or non-regular file: {name}")));
                }
                if st.st_nlink != 1 {
                    return Err(io::Error::other(format!("stage database or sidecar is hardlinked: {name}")));
                }
                return Err(io::Error::other(format!("stage is not pristine; existing database or sidecar: {name}")));
            }
        }
    }

    let iter_fd = rustix::fs::openat(stage_dir, ".", OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())?;
    let dir = Dir::read_from(iter_fd)?;
    let mut saw_allowed_temp = false;
    for entry in dir {
        let entry = entry?;
        let name = entry.file_name();
        let bytes = name.to_bytes();
        if bytes == b"." || bytes == b".." {
            continue;
        }
        let st = rustix::fs::statat(stage_dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
        let ft = FileType::from_raw_mode(st.st_mode);
        if ft == FileType::Symlink {
            return Err(io::Error::other(format!("unexpected symlink inside stage: {}", String::from_utf8_lossy(bytes))));
        }
        if let Some((temp_name, temp_id)) = allowed_temp
            && bytes == temp_name.as_bytes()
        {
            if ft != FileType::RegularFile || st.st_nlink != 1 || st.st_uid != euid || (st.st_mode & 0o777) != 0o600 || stat_id(&st) != temp_id {
                return Err(io::Error::other("temporary database file failed identity check inside stage"));
            }
            saw_allowed_temp = true;
            continue;
        }
        if bytes.starts_with(b"core.db") {
            if ft != FileType::RegularFile {
                return Err(io::Error::other(format!("stage database entry is not a regular file: {}", String::from_utf8_lossy(bytes))));
            }
            if st.st_nlink != 1 {
                return Err(io::Error::other(format!("stage database entry is hardlinked: {}", String::from_utf8_lossy(bytes))));
            }
            return Err(io::Error::other(format!("stage is not pristine; existing database entry: {}", String::from_utf8_lossy(bytes))));
        }
    }
    if allowed_temp.is_some() && !saw_allowed_temp {
        return Err(io::Error::other("temporary database file disappeared from stage"));
    }
    Ok(())
}

/// The core keeps this for its lifetime. A writer of uncertain identity still holds the conversation.
pub struct Permit {
    pub locks: Locks,
    /// Pass a clone to `link::serve` instead of opening the same lock with `link::the_lock`.
    pub core_lock: File,
    writers: Vec<Process>,
}
impl Permit {
    pub fn may_resume(&self, conversation: &str, system: &mut impl Control) -> bool {
        self.writers.iter().filter(|p| p.conversation.as_deref().is_none_or(|id| id == conversation)).all(|p| stop::gone(p, system))
    }
}

pub(super) fn locked(places: &[Places; 2], system: &mut impl Processes) -> io::Result<(Locks, Record)> {
    locked_with_holder(places, system, &[])
}

fn locked_with_holder(places: &[Places; 2], system: &mut impl Processes, instances: &[File]) -> io::Result<(Locks, Record)> {
    let mut locks = Locks::serialize(places)?;
    locks.inherit(places, instances)?;
    let report = look::check_with_holder(places, system, instances)?;
    let record = Record::load(&report)?.ok_or_else(|| io::Error::other("no switch record"))?;
    if report.running {
        return Err(io::Error::other("v1 still running"));
    }
    for name in LOCKS {
        locks.take(places, name)?;
    }
    Ok((locks, record))
}

/// The sole start, schedule and export gate. `None` means a fresh home with no v1 data.
pub fn may_start_core(places: &[Places; 2], system: &mut impl Processes) -> io::Result<Option<Permit>> {
    may_start_core_with_holder(places, system, &[])
}

/// A restart takes back the same instance locks that the previous core gave the holder.
pub fn may_start_core_with_holder(places: &[Places; 2], system: &mut impl Processes, instances: &[File]) -> io::Result<Option<Permit>> {
    let report = look::check_with_holder(places, system, instances)?;
    if !report.has_v1 && report.record.is_none() {
        return Ok(None);
    }
    let (mut locks, mut record) = locked_with_holder(places, system, instances)?;
    if !matches!(record.phase, Phase::Prepared | Phase::Active) {
        return Err(io::Error::other("switch not approved for activation"));
    }
    let chosen = selected(places, &record.consent)?;
    let v1 = read::read(chosen);
    let snapshot = Snapshot::of(chosen, &v1)?;
    if fingerprint(&snapshot, &v1)? != record.fingerprint {
        return Err(io::Error::other("v1 changed; choose again"));
    }
    if let Some(expected_sources) = record.plan.as_ref().and_then(|p| p.v1_sources.as_ref())
        && v1.evidence.v1_semantic_digest()? != *expected_sources
    {
        return Err(io::Error::other("v1 decoded sources changed; choose again"));
    }
    if record.phase == Phase::Prepared
        && let Some(plan) = &record.plan
    {
        verify_staged_endpoints(chosen, &v1, &plan.staged_endpoints)?;
    }
    super::publish::verify(&record)?;
    locks.verify(places)?;
    let core_lock = locks.take_core_lock(&record.consent.data)?;
    if record.phase == Phase::Prepared {
        record.verify_backup()?;
        record.phase = Phase::Active;
        record.save()?;
    }
    Ok(Some(Permit { locks, core_lock, writers: record.writers }))
}

/// Called by rollback after v2 shutdown, before handing control back to v1.
/// Also safely unwinds an interrupted `Phase::Publishing` when on-disk state is recognized,
/// without stranding the switch or overwriting an unrecognized `v2` directory.
pub fn rolled_back(places: &[Places; 2], generation: u64, system: &mut impl Processes) -> io::Result<()> {
    let (mut locks, mut record) = locked(places, system)?;
    if record.generation != generation {
        return Err(io::Error::other("not this generation"));
    }
    match record.phase {
        Phase::Prepared | Phase::Active | Phase::RolledBack => {
            record.phase = Phase::RolledBack;
            record.save()
        }
        Phase::Publishing => super::publish::rollback_publishing(places, &mut locks, &mut record),
        Phase::Started | Phase::Refused => Err(io::Error::other("not this generation")),
    }
}

#[cfg(test)]
type StageHook = Box<dyn FnOnce(&Path) -> io::Result<()>>;

#[cfg(test)]
thread_local! {
    pub(super) static SAVES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static FAULT: std::cell::Cell<Option<(usize, i32)>> = const { std::cell::Cell::new(None) };
    pub(crate) static AFTER_LAST_CHECK: RefCell<Option<StageHook>> = RefCell::new(None);
}

#[cfg(test)]
fn run_after_last_check_hook(stage: &Path) -> io::Result<()> {
    let hook = AFTER_LAST_CHECK.with(|slot| slot.borrow_mut().take());
    if let Some(hook) = hook {
        hook(stage)?;
    }
    Ok(())
}

/// The test can interrupt on either side of a durable write, including after a successful rename.
pub(super) fn checkpoint() -> io::Result<()> {
    #[cfg(test)]
    if let Some((left, code)) = FAULT.get() {
        if left == 0 {
            FAULT.set(None);
            return Err(io::Error::from_raw_os_error(code));
        }
        FAULT.set(Some((left - 1, code)));
    }
    Ok(())
}
