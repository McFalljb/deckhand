//! Publish plugins, keep the earlier store, then publish the new one. Every move has a recognized before and after.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use deckhand_files::acts::{Acts, Drive, Gate, Kind, Open, Sync};
use deckhand_files::package::Package;
use deckhand_files::read::Of;
use deckhand_files::tree::TreeLimits;
use rustix::fs::{AtFlags, Mode, OFlags};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};

use super::Places;
use super::backup::{self, Snapshot};
use super::into::settings::ownership_digest;
use super::locks::{self, Id, Locks};
use super::look::{self, Processes};
use super::read;
use super::switch::{InstalledDb, Phase, Record, Switch, checkpoint, fingerprint, hash_bounded_fd, locked, selected};

#[derive(Serialize, Deserialize)]
pub(super) struct Plan {
    pub after: Id,
    plugins: Vec<Plugin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub db: Option<InstalledDb>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ownership: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Plugin {
    name: String,
    before: Option<Id>,
    after: Id,
    hash: [u8; 32],
}

fn package(dir: &Path) -> io::Result<[u8; 32]> {
    let limits = TreeLimits { entries: 100_000, depth: 64, file_bytes: 64 << 20, bytes: 256 << 20 };
    Package::read(dir, limits, Of::Copy).map(|p| p.hash().0).map_err(|_| io::Error::other(format!("cannot verify plugin {}", dir.display())))
}

fn changed(path: &Path) -> io::Error {
    io::Error::other(format!("unrecognized publication at {}; nothing there was replaced", path.display()))
}

const VERIFY_DB_MAX_BYTES: usize = 64 << 20;

fn verify_installed_db(dir: &Path, expected_dir_id: Id, expected: &InstalledDb) -> io::Result<()> {
    super::safe(dir);
    let dir_file = OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(dir)?;
    let dir_meta = dir_file.metadata()?;
    if !dir_meta.is_dir() || (dir_meta.dev(), dir_meta.ino()) != expected_dir_id {
        return Err(changed(dir));
    }
    for sidecar in ["core.db-wal", "core.db-shm", "core.db-journal", "core.db.log"] {
        match rustix::fs::statat(&dir_file, sidecar, AtFlags::SYMLINK_NOFOLLOW) {
            Err(Errno::NOENT) => {}
            _ => return Err(changed(&dir.join(sidecar))),
        }
    }
    let fd = rustix::fs::openat(&dir_file, "core.db", OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC, Mode::empty()).map_err(|_| changed(&dir.join("core.db")))?;
    let mut file = File::from(fd);
    let meta = file.metadata()?;
    if !meta.is_file() || meta.nlink() != 1 || (meta.dev(), meta.ino()) != expected.id {
        return Err(changed(&dir.join("core.db")));
    }
    let (_len, sha256) = hash_bounded_fd(&mut file, VERIFY_DB_MAX_BYTES).map_err(|_| changed(&dir.join("core.db")))?;
    if sha256 != expected.sha256 {
        return Err(changed(&dir.join("core.db")));
    }
    Ok(())
}

/// The stage belongs to this generation alone. The conversion has finished and checked its rows.
pub fn publish(mut switch: Switch<'_>) -> io::Result<()> {
    let chosen = selected(switch.places, &switch.record.consent)?;
    let root = switch.data().canonicalize()?;
    let stage = root.join(format!("v2.partial-{}", switch.generation()));
    let after = locks::id(&stage)?.ok_or_else(|| changed(&stage))?;
    if after != switch.stage_id || stage.parent() != Some(&root) || locks::id(&root)?.is_none_or(|id| after.0 != id.0) {
        return Err(changed(&stage));
    }
    switch.v1.evidence.verify(&root)?;
    if ownership_digest(chosen, &switch.v1)? != switch.ownership_digest {
        return Err(io::Error::other("account ownership changed before publication"));
    }
    let db = switch.installed_db.into_inner();
    if let Some(installed) = &db {
        verify_installed_db(&stage, after, installed)?;
    }
    let mut plugins = vec![];
    let dest = root.join("plugins");
    let staged = stage.join("plugins");
    locks::id(&dest)?;
    locks::id(&staged)?;
    for path in look::names(&staged)? {
        let name = path.file_name().unwrap().to_str().ok_or_else(|| changed(&path))?.to_owned();
        let to = dest.join(&name);
        let before = locks::id(&to)?;
        let hash = package(&path)?;
        if before.is_some() && package(&to)? != hash {
            return Err(changed(&to));
        }
        let after = locks::id(&path)?.ok_or_else(|| changed(&path))?;
        plugins.push(Plugin { name, before, after, hash });
    }
    switch.locks.verify(switch.places)?;
    switch.record.plan = Some(Plan { after, plugins, db, ownership: Some(switch.ownership_digest) });
    switch.record.phase = Phase::Publishing;
    switch.record.save()?;
    finish(switch.places, switch.locks, switch.record)
}

/// After interruption, inspect all actual names before doing another move. Never use a step counter.
pub fn recover(places: &[Places; 2], system: &mut impl Processes) -> io::Result<()> {
    let (locks, record) = locked(places, system)?;
    match record.phase {
        Phase::Publishing => finish(places, locks, record),
        Phase::Prepared | Phase::Active => verify(&record),
        Phase::Started | Phase::Refused | Phase::RolledBack => Err(io::Error::other("check again before importing")),
    }
}

/// A prepared generation can be activated only where its plan put it. Once active, plugins
/// may be edited or removed independently of the store.
pub(super) fn verify(record: &Record) -> io::Result<()> {
    let root = &record.consent.data;
    let plan = record.plan.as_ref().ok_or_else(|| changed(root))?;
    let store = root.join("v2");
    if locks::id(&store)? != Some(plan.after) {
        return Err(changed(&store));
    }
    if record.phase != Phase::Active {
        let kept = root.join(format!("v2.kept-{}", record.generation));
        if locks::id(&kept)? != record.previous {
            return Err(changed(&kept));
        }
        if let Some(db) = &plan.db {
            verify_installed_db(&store, plan.after, db)?;
        }
        for plugin in &plan.plugins {
            if Path::new(&plugin.name).file_name() != Some(plugin.name.as_ref()) {
                return Err(changed(root));
            }
            let path = root.join("plugins").join(&plugin.name);
            if locks::id(&path)? != plugin.before.or(Some(plugin.after)) || package(&path)? != plugin.hash {
                return Err(changed(&path));
            }
        }
    }
    Ok(())
}

#[derive(Clone)]
struct SwitchGate;
impl Gate for SwitchGate {
    fn through(&self, act: &mut dyn FnMut()) -> bool {
        act();
        true
    }
    fn goes_on(&self) -> bool {
        true
    }
    fn is_stopped(&self) -> bool {
        false
    }
}

fn finish(places: &[Places; 2], mut locks: Locks, mut record: Record) -> io::Result<()> {
    let chosen = selected(places, &record.consent)?;
    let root = chosen.folders.data.canonicalize()?;
    let plan = record.plan.as_ref().ok_or_else(|| changed(&root))?;
    let old = root.join("v2");
    let kept = root.join(format!("v2.kept-{}", record.generation));
    let stage = root.join(format!("v2.partial-{}", record.generation));
    let dest = root.join("plugins");
    let v1 = read::read(chosen);
    let snapshot = Snapshot::of(chosen, &v1)?;
    for dir in [&stage, &kept, &old] {
        snapshot.private(dir)?;
    }
    if fingerprint(&snapshot, &v1)? != record.fingerprint {
        return Err(io::Error::other("v1 changed during publication"));
    }
    if let Some(expected_ownership) = &plan.ownership
        && ownership_digest(chosen, &v1)? != *expected_ownership
    {
        return Err(io::Error::other("account ownership changed during publication"));
    }
    record.verify_backup()?;
    let (live, saved, pending) = (locks::id(&old)?, locks::id(&kept)?, locks::id(&stage)?);
    let done = live == Some(plan.after) && saved == record.previous && pending.is_none();
    let untouched = live == record.previous && saved.is_none();
    if !(done || pending == Some(plan.after) && (untouched || live.is_none() && saved == record.previous)) {
        return Err(changed(&old));
    }
    if let Some(db) = &plan.db {
        let holder = if done { &old } else { &stage };
        verify_installed_db(holder, plan.after, db)?;
    }
    let mut moves = vec![];
    locks::id(&dest)?;
    for plugin in &plan.plugins {
        if Path::new(&plugin.name).file_name() != Some(plugin.name.as_ref()) {
            return Err(changed(&dest));
        }
        let from = stage.join("plugins").join(&plugin.name);
        let to = dest.join(&plugin.name);
        let at = locks::id(&to)?;
        if plugin.before.is_some() {
            if at != plugin.before || package(&to)? != plugin.hash {
                return Err(changed(&to));
            }
        } else if at == Some(plugin.after) && locks::id(&from)?.is_none() {
            if package(&to)? != plugin.hash {
                return Err(changed(&to));
            }
        } else if !done && at.is_none() && locks::id(&from)? == Some(plugin.after) && package(&from)? == plugin.hash {
            moves.push((from, to, plugin.after));
        } else {
            return Err(changed(&to));
        }
    }
    if !moves.is_empty() && !dest.try_exists()? {
        backup::make(&dest)?;
    }
    if untouched && let Some(id) = record.previous {
        moves.push((old.clone(), kept, id));
    }
    if !done {
        moves.push((stage, old.clone(), plan.after));
    }
    let mut acts = Acts { drive: chosen.drive(), gate: SwitchGate };
    for (from, to, id) in moves {
        locks.verify(places)?;
        let thing = acts.at(&from, false)?.is.ok_or_else(|| changed(&from))?;
        if thing.kind != Kind::Folder || (thing.id.dev, thing.id.ino) != id {
            return Err(changed(&from));
        }
        checkpoint()?;
        acts.move_to(&from, &thing, &to).map_err(|e| io::Error::other(format!("cannot publish {}: {:?}", to.display(), e.why)))?;
        checkpoint()?;
        locks.moved(&from, &to);
    }
    locks.verify(places)?;
    verify(&record)?;
    if !plan.plugins.is_empty() {
        let folder = acts.drive.open(&dest)?;
        acts.drive.sync(Open::Folder(&folder), Sync::Given)?;
    }
    record.phase = Phase::Prepared;
    record.save()
}
