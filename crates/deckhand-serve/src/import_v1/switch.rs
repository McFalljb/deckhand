//! One record outside the stores. Only a verified, locked generation can become active.

use std::collections::BTreeMap;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use deckhand_files::write::{Lasts, write_atomic};
use serde::{Deserialize, Serialize};

use super::Places;
use super::backup::Snapshot;
use super::locks::{Id, LOCKS, Locks};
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
