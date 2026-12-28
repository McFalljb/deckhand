//! One record outside the stores. Only a verified, locked generation can become active.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};

use deckhand_files::write::{Lasts, write_atomic};
use serde::{Deserialize, Serialize};

use super::Places;
use super::backup::{self, Snapshot};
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

/// An import with both v1 locks held. Only returned after the last save and a verified backup.
pub struct Switch<'a> {
    pub(super) places: &'a [Places; 2],
    pub(super) locks: Locks,
    pub(super) record: Record,
    pub(super) stage_id: Id,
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
        VerifiedStage::verify(self.places, chosen, &self.v1, Some(&self.locks), &expected_name, self.stage_id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SourceStamp {
    link: Id,
    target: Option<(u64, u64, u64, i64, i64)>,
}

/// A verified, privately owned `v2.partial-<generation>` staging directory bound to a locked
/// source and destination identity. Cannot be constructed from an arbitrary path.
pub struct VerifiedStage<'a> {
    places: &'a [Places; 2],
    chosen: &'a Places,
    v1: &'a V1,
    locks: Option<&'a Locks>,
    root: PathBuf,
    root_id: Id,
    name: String,
    stage: PathBuf,
    stage_id: Id,
    /// Open directory descriptor pins `stage_id` in the kernel so `rmdir`+`mkdir` cannot reuse the inode.
    _stage_dir: File,
    sources: BTreeMap<&'static str, Option<SourceStamp>>,
}

const SOURCE_FILES: [&str; 3] = ["workspace.json", "workspace-ids.json", "update.json"];
const STAGE_DB_SIDECARS: [&str; 5] = ["core.db", "core.db-wal", "core.db-shm", "core.db-journal", "core.db.log"];

impl<'a> VerifiedStage<'a> {
    /// Single verifier used by `Switch::verified_stage` (and test fixtures) with no bypass path.
    fn verify(places: &'a [Places; 2], chosen: &'a Places, v1: &'a V1, locks: Option<&'a Locks>, expected_name: &str, expected_stage_id: Id) -> io::Result<Self> {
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

        let data = &chosen.folders.data;
        super::safe(data);
        let root_meta = data.symlink_metadata()?;
        if root_meta.is_symlink() || !root_meta.is_dir() {
            return Err(io::Error::other(format!("data folder is not a real directory: {}", data.display())));
        }
        let root_id = (root_meta.dev(), root_meta.ino());
        let root = data.canonicalize()?;
        if locks::id(&root)? != Some(root_id) {
            return Err(io::Error::other(format!("data folder changed identity: {}", data.display())));
        }

        let stage = root.join(expected_name);
        super::safe(&stage);
        let lstat = stage.symlink_metadata()?;
        if lstat.is_symlink() || !lstat.is_dir() {
            return Err(io::Error::other(format!("stage is not a real directory: {}", stage.display())));
        }
        let stage_dir = OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(&stage)?;
        let stage_meta = stage_dir.metadata()?;
        let actual_stage_id = (stage_meta.dev(), stage_meta.ino());
        if !stage_meta.is_dir() || (lstat.dev(), lstat.ino()) != actual_stage_id {
            return Err(io::Error::other(format!("stage is not a real directory: {}", stage.display())));
        }
        if stage_meta.mode() & 0o077 != 0 {
            return Err(io::Error::other(format!("stage directory must be owner-private (0700): {}", stage.display())));
        }
        if actual_stage_id != expected_stage_id || actual_stage_id.0 != root_id.0 || stage.parent() != Some(&root) {
            return Err(io::Error::other(format!("stage identity does not match switch generation: {}", stage.display())));
        }
        if stage.canonicalize()? != stage {
            return Err(io::Error::other(format!("stage path traverses a symlink: {}", stage.display())));
        }

        check_no_protected_alias(places, &stage, actual_stage_id)?;
        verify_stage_files(&stage, true)?;
        let sources = capture_sources(&root)?;

        Ok(Self { places, chosen, v1, locks, root, root_id, name: expected_name.to_owned(), stage, stage_id: actual_stage_id, _stage_dir: stage_dir, sources })
    }

    #[cfg(test)]
    pub(crate) fn for_test(places: &'a [Places; 2], chosen_idx: usize, v1: &'a V1, stage_name: &str, stage_id: Id) -> io::Result<Self> {
        Self::verify(places, &places[chosen_idx], v1, None, stage_name, stage_id)
    }

    pub(crate) fn places(&self) -> &Places {
        self.chosen
    }
    pub(crate) fn source(&self) -> &V1 {
        self.v1
    }
    #[cfg(test)]
    pub(crate) fn path(&self) -> &Path {
        &self.stage
    }
    pub(crate) fn db_path(&self) -> PathBuf {
        self.stage.join("core.db")
    }

    /// Re-verifies locks, root/stage directory identity, non-alias invariants, database/sidecar hygiene,
    /// and source file identities. When `require_pristine` is true, refuses any pre-existing `core.db*`.
    pub(crate) fn revalidate(&self, require_pristine: bool) -> io::Result<()> {
        if let Some(locks) = self.locks {
            locks.verify(self.places)?;
        }
        let root_meta = self.root.symlink_metadata()?;
        if root_meta.is_symlink() || !root_meta.is_dir() || (root_meta.dev(), root_meta.ino()) != self.root_id {
            return Err(io::Error::other("data folder identity changed during staging"));
        }
        let stage = self.root.join(&self.name);
        let stage_meta = stage.symlink_metadata()?;
        if stage_meta.is_symlink() || !stage_meta.is_dir() || stage_meta.mode() & 0o077 != 0 || (stage_meta.dev(), stage_meta.ino()) != self.stage_id {
            return Err(io::Error::other("stage directory identity changed during staging"));
        }
        if stage.canonicalize()? != self.stage {
            return Err(io::Error::other("stage path changed during staging"));
        }
        check_no_protected_alias(self.places, &self.stage, self.stage_id)?;
        verify_stage_files(&self.stage, require_pristine)?;
        if capture_sources(&self.root)? != self.sources {
            return Err(io::Error::other("v1 source files changed during staging"));
        }
        Ok(())
    }

    /// Verifies that this stage lies outside every resolved v1 search root (called once workspace.json passed the gate).
    pub(crate) fn verify_private(&self) -> io::Result<()> {
        backup::check_private(self.chosen, self.v1, &[&self.stage])
    }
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

fn verify_stage_files(stage: &Path, require_pristine: bool) -> io::Result<()> {
    for name in STAGE_DB_SIDECARS {
        let path = stage.join(name);
        match path.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
            Ok(meta) => {
                if meta.is_symlink() || !meta.is_file() {
                    return Err(io::Error::other(format!("stage database or sidecar is a symlink or non-regular file: {}", path.display())));
                }
                if meta.nlink() != 1 {
                    return Err(io::Error::other(format!("stage database or sidecar is hardlinked: {}", path.display())));
                }
                if require_pristine {
                    return Err(io::Error::other(format!("stage is not pristine; existing database or sidecar at {}", path.display())));
                }
            }
        }
    }
    for entry in fs::read_dir(stage)? {
        let entry = entry?;
        let path = entry.path();
        let meta = path.symlink_metadata()?;
        if meta.is_symlink() {
            return Err(io::Error::other(format!("unexpected symlink inside stage: {}", path.display())));
        }
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with("core.db") {
            if !meta.is_file() {
                return Err(io::Error::other(format!("stage database entry is not a regular file: {}", path.display())));
            }
            if meta.nlink() != 1 {
                return Err(io::Error::other(format!("stage database entry is hardlinked: {}", path.display())));
            }
            if require_pristine {
                return Err(io::Error::other(format!("stage is not pristine; existing database entry at {}", path.display())));
            }
        }
    }
    Ok(())
}

fn capture_sources(root: &Path) -> io::Result<BTreeMap<&'static str, Option<SourceStamp>>> {
    let mut out = BTreeMap::new();
    for name in SOURCE_FILES {
        let path = root.join(name);
        let stamp = match path.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
            Ok(lm) => {
                let target = path.metadata().ok().map(|m| (m.dev(), m.ino(), m.len(), m.mtime(), m.mtime_nsec()));
                Some(SourceStamp { link: (lm.dev(), lm.ino()), target })
            }
        };
        out.insert(name, stamp);
    }
    Ok(out)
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
pub fn rolled_back(places: &[Places; 2], generation: u64, system: &mut impl Processes) -> io::Result<()> {
    let (_locks, mut record) = locked(places, system)?;
    if record.generation != generation || !matches!(record.phase, Phase::Prepared | Phase::Active | Phase::RolledBack) {
        return Err(io::Error::other("not this generation"));
    }
    record.phase = Phase::RolledBack;
    record.save()
}

#[cfg(test)]
thread_local! {
    pub(super) static SAVES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static FAULT: std::cell::Cell<Option<(usize, i32)>> = const { std::cell::Cell::new(None) };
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
