//! An allowlist, not a copy of a home. Preserve the bytes before shutdown and after the last save.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

use deckhand_files::acts::{Drive, Open, Sync};
use deckhand_files::credentials::{is_secret_folder, is_secret_name, is_secret_path};
use deckhand_files::read::{Links, Of, ReadError, open};
use deckhand_files::system::System;
use serde::{Deserialize, Serialize};

use super::look::{digest, names};
use super::read::{self, Not, V1, workspace};
use super::switch::checkpoint;
use super::{Places, safe};

const EXCLUDED: &[&str] = &[
    "tokens.json",
    "handover.json",
    "handover/",
    "web-devices.json",
    "web_push_subscriptions.json",
    "web_push_vapid.json",
    "usage-salt",
    "grants.json",
    "grant-bases/",
    "jobs/approval.key",
    "machines-reachable.grant",
    "run/window.token",
    "browser/profile/",
    "antigravity/profiles/",
    "agent credentials outside the data folder",
];
const STORES: &[&str] = &[
    "workspace.json",
    "ledger.json",
    "ledger-backups",
    "adoption-backups",
    "recovery",
    "mods",
    "skill-asset-manifests.json",
    "metrics/skill-usage.jsonl",
    "metrics/codex-skill-seen.txt",
    "metrics/curator-job-seeded",
    "metrics/curator-job-retired",
    "metrics/nap-drainer-job-seeded",
    "memory-timelines.db",
    "memory-timelines.db-wal",
    "memory-timelines.db-journal",
    "antigravity/accounts.json",
];

#[derive(Default)]
pub(super) struct Snapshot {
    /// Backup name -> (source, digest). Never serialized: no absolute source names in the manifest.
    pub files: BTreeMap<PathBuf, (PathBuf, String)>,
    pub excluded: Vec<PathBuf>,
    pub unreadable: Vec<PathBuf>,
    pub size: u64,
    search: Vec<PathBuf>,
}

/// Resolve existing ancestors too: a missing last component does not make a path private.
pub(super) fn resolved(path: &Path) -> io::Result<PathBuf> {
    safe(path);
    if !path.is_absolute() || path.components().any(|p| p == std::path::Component::ParentDir) {
        return Err(io::Error::other("ambiguous search root"));
    }
    for at in path.ancestors() {
        match at.canonicalize() {
            Ok(real) => return Ok(real.join(path.strip_prefix(at).unwrap())),
            Err(e) if e.kind() == io::ErrorKind::NotFound && !at.is_symlink() => (),
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("cannot resolve search root"))
}

pub(super) fn make(dir: &Path) -> io::Result<()> {
    safe(dir);
    checkpoint()?;
    fs::DirBuilder::new().mode(0o700).create(dir)?;
    checkpoint()
}

fn put(drive: &mut System, path: &Path, bytes: &[u8]) -> io::Result<()> {
    checkpoint()?;
    let parent = drive.open(path.parent().unwrap())?;
    let mut file = drive.new_file(&parent, path.file_name().unwrap(), 0o600)?;
    drive.write(&mut file, bytes)?;
    // The switch record is the one full barrier for this batch.
    drive.sync(Open::File(&file), Sync::Given)?;
    checkpoint()
}

fn bytes(path: &Path) -> io::Result<Vec<u8>> {
    safe(path);
    open(path, Links::Refuse, Of::Deckhand).and_then(|mut file| file.read_unchanged(1 << 30)).map_err(|error| match error {
        ReadError::Io(e) => e,
        other => io::Error::other(other),
    })
}

/// Resolve all roots v1 searches for notes, atlas and skills, from `workspace.json`.
pub(super) fn search_roots(v1: &V1) -> io::Result<Vec<PathBuf>> {
    let workspace = match &v1.workspace {
        Ok(w) if !w.lost.iter().any(|l| l.what.starts_with("settings.folders") || matches!(&*l.what, "settings" | "settings.home_dir" | "settings.notes_dir")) => Some(&w.it),
        Err(Not::Missing) => None,
        _ => return Err(io::Error::other("workspace.json: cannot establish the search roots")),
    };
    let mut roots = vec![];
    if let Some(w) = workspace {
        let main = Path::new(&w.settings.home_dir);
        let folders = &w.settings.folders;
        for configured in [&folders.memory, &folders.atlas] {
            if !configured.is_empty() {
                roots.push(resolved(Path::new(configured))?);
            }
        }
        if !main.as_os_str().is_empty() {
            for part in ["memory", "atlas", "skills"] {
                roots.push(resolved(&main.join(part))?);
            }
        }
    }
    Ok(roots)
}

/// Verify that `v2`, `backups`, every `v2.kept-*`, and each `extra` destination lie outside every resolved v1 search root.
pub(super) fn check_private(place: &Places, v1: &V1, extra: &[&Path]) -> io::Result<()> {
    let roots = search_roots(v1)?;
    let check = |dir: &Path| -> io::Result<()> {
        let real = resolved(dir)?;
        if roots.iter().any(|root| real.starts_with(root) || root.starts_with(&real)) {
            return Err(io::Error::other(format!("v1 searches a private destination: {}", dir.display())));
        }
        Ok(())
    };
    let data = &place.folders.data;
    for kept in names(data)?.iter().filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("v2.kept-")) {
        check(kept)?;
    }
    for dir in ["backups", "v2", "v2/notes"] {
        check(&data.join(dir))?;
    }
    for dir in extra {
        check(dir)?;
    }
    Ok(())
}

impl Snapshot {
    pub fn of(place: &Places, v1: &V1) -> io::Result<Self> {
        let data = &place.folders.data;
        let mut this = Self { excluded: EXCLUDED.iter().map(PathBuf::from).collect(), search: search_roots(v1)?, ..Self::default() };
        let workspace = match &v1.workspace {
            Ok(w) if !w.lost.iter().any(|l| l.what.starts_with("settings.folders") || matches!(&*l.what, "settings" | "settings.home_dir" | "settings.notes_dir")) => Some(&w.it),
            Err(Not::Missing) => None,
            _ => return Err(io::Error::other("workspace.json: cannot establish the search roots")),
        };
        if let Some(w) = workspace {
            let main = Path::new(&w.settings.home_dir);
            let folders = &w.settings.folders;
            if !main.as_os_str().is_empty() {
                this.add(&resolved(&main.join("memory"))?, Path::new("notes"), 0)?;
            }
            if !folders.jobs.is_empty() || !main.as_os_str().is_empty() {
                let jobs = if folders.jobs.is_empty() { main.join("jobs") } else { PathBuf::from(&folders.jobs) };
                for path in names(&resolved(&jobs)?)? {
                    if path.extension().is_some_and(|x| x == "md") {
                        this.add(&path, &Path::new("job-notes").join(path.file_name().unwrap()), 0)?;
                    }
                }
            }
        }
        for name in STORES.iter().chain(read::stores::FILES) {
            if !EXCLUDED.contains(name) {
                this.add(&data.join(name), &Path::new("data").join(name), 0)?;
            }
        }
        for path in names(&data.join("jobs"))? {
            safe(&path);
            if path.is_dir() {
                this.add(&path.join("state.json"), &Path::new("data/jobs").join(path.file_name().unwrap()).join("state.json"), 0)?;
            }
        }
        for path in names(data)? {
            let name = path.file_name().unwrap();
            if name.to_str().and_then(workspace::aside_at).is_some() {
                this.add(&path, &Path::new("data").join(name), 0)?;
            }
        }
        for kept in names(data)?.iter().filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("v2.kept-")) {
            this.private(kept)?;
        }
        for dir in ["backups", "v2", "v2/notes"] {
            this.private(&data.join(dir))?;
        }
        Ok(this)
    }

    pub fn private(&self, dir: &Path) -> io::Result<()> {
        let real = resolved(dir)?;
        if self.search.iter().any(|root| real.starts_with(root) || root.starts_with(&real)) {
            return Err(io::Error::other(format!("v1 searches a private destination: {}", dir.display())));
        }
        Ok(())
    }

    fn add(&mut self, path: &Path, name: &Path, depth: usize) -> io::Result<()> {
        safe(path);
        if depth > 64 || self.files.len() >= 100_000 {
            return Err(io::Error::other("incomplete backup inventory"));
        }
        let m = match path.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            result => result?,
        };
        let leaf = name.file_name().unwrap().to_str().ok_or_else(|| io::Error::other("backup name isn't text"))?;
        let follows = matches!(name.to_str(), Some("data/workspace.json" | "data/workspace-ids.json" | "data/update.json" | "data/machines.json" | "data/antigravity/accounts.json"))
            || name.starts_with("data/jobs") && name.components().count() == 4 && leaf == "state.json";
        if is_secret_name(leaf) || is_secret_path(leaf) || is_secret_folder(leaf) || EXCLUDED.contains(&leaf) {
            self.excluded.push(name.into());
        } else if m.is_dir() {
            for file in names(path)? {
                self.add(&file, &name.join(file.file_name().unwrap()), depth + 1)?;
            }
        } else if m.is_symlink() && follows {
            let Ok(real) = path.canonicalize() else {
                self.unreadable.push(name.into());
                return Ok(());
            };
            let target = real.to_string_lossy().to_lowercase();
            let target_path = Path::new(&target);
            let target_secret = is_secret_path(&target)
                || target_path.file_name().and_then(|n| n.to_str()).is_some_and(is_secret_name)
                || target_path.ancestors().any(|part| part.file_name().and_then(|n| n.to_str()).is_some_and(is_secret_folder) || EXCLUDED.iter().any(|excluded| part.ends_with(excluded)));
            if target_secret {
                self.excluded.push(name.into());
            } else if real.is_file() {
                self.add(&real, name, depth + 1)?;
            } else {
                self.unreadable.push(name.into());
            }
        } else if m.is_file() && m.nlink() == 1 && m.mode() & 0o400 != 0 {
            let hash = match bytes(path) {
                Ok(raw) => digest(&raw),
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                    if name.starts_with("data/recovery") || name == Path::new("data/workspace.json") {
                        return Err(io::Error::other(format!("{} cannot be backed up safely; ask before switching", name.display())));
                    }
                    self.unreadable.push(name.into());
                    return Ok(());
                }
                Err(error) => return Err(error),
            };
            self.size = self.size.saturating_add(m.len().max(4096));
            self.files.insert(name.into(), (path.to_owned(), hash));
        } else if name.starts_with("data/recovery") || name == Path::new("data/workspace.json") {
            return Err(io::Error::other(format!("{} cannot be backed up safely; ask before switching", name.display())));
        } else {
            self.unreadable.push(name.into());
        }
        Ok(())
    }

    pub fn verify_earlier(&self) -> io::Result<()> {
        for (key, (path, hash)) in &self.files {
            if (key.starts_with("data/recovery") || key == Path::new("data/workspace.json")) && digest(&bytes(path)?) != *hash {
                return Err(io::Error::other(format!("{} changed; check again", key.display())));
            }
        }
        Ok(())
    }

    pub fn preflight(&self, place: &Places, import_bytes: u64, free: u64) -> io::Result<()> {
        let data = &place.folders.data;
        let device = data.metadata()?.dev();
        for dir in [data.clone(), data.join("backups"), data.join("plugins")] {
            if !dir.try_exists()? && !dir.is_symlink() {
                continue;
            }
            let m = dir.metadata()?;
            if (dir != *data && dir.is_symlink()) || !m.is_dir() || m.dev() != device || m.mode() & 0o200 == 0 || rustix::fs::access(&dir, rustix::fs::Access::WRITE_OK).is_err() {
                return Err(io::Error::other(format!("cannot write on the data disk: {}", dir.display())));
            }
        }
        if free < self.size.saturating_mul(3).saturating_add(import_bytes).saturating_add(1 << 20) {
            return Err(io::Error::other("not enough space for backup and import"));
        }
        Ok(())
    }

    /// Always a new generation. Never remove or reuse even an incomplete copy.
    pub fn save(&self, place: &Places, name: &str, before: bool) -> io::Result<String> {
        let mut drive = place.drive();
        let parent = place.folders.data.canonicalize()?.join("backups");
        let dest = parent.join(name);
        self.private(&dest)?;
        if !parent.try_exists()? {
            make(&parent)?;
        }
        if parent.is_symlink() || parent.metadata()?.dev() != place.folders.data.metadata()?.dev() {
            return Err(io::Error::other("backup folder changed"));
        }
        make(&dest)?;
        let mut files = BTreeMap::new();
        for (key, (path, hash)) in &self.files {
            if before && !key.starts_with("data/recovery") && key != Path::new("data/workspace.json") {
                continue;
            }
            let to = dest.join(key);
            fs::DirBuilder::new().recursive(true).mode(0o700).create(to.parent().unwrap())?;
            let raw = bytes(path)?;
            if digest(&raw) != *hash {
                return Err(io::Error::other(format!("{} changed during backup", key.display())));
            }
            put(&mut drive, &to, &raw)?;
            if digest(&bytes(&to)?) != *hash {
                return Err(io::Error::other("backup verification failed"));
            }
            files.insert(key.clone(), hash.clone());
        }
        let mut unreadable = self.unreadable.clone();
        let timelines = Path::new("data/memory-timelines.db");
        if !before && files.contains_key(timelines) {
            match read::database::Database::of(&dest.join(timelines), &place.scratch) {
                Err(_) => unreadable.push(timelines.into()),
                Ok(db) => {
                    let copy = dest.join("timelines.sqlite");
                    put(&mut drive, &copy, &[])?;
                    match db.backup(&copy) {
                        Ok(()) => {
                            files.insert("timelines.sqlite".into(), digest(&bytes(&copy)?));
                        }
                        Err(e) if deckhand_files::sqlite::is_damage(&e) => {
                            deckhand_files::sqlite::remove(&copy)?;
                            unreadable.push(timelines.into());
                        }
                        Err(e) => return Err(io::Error::other(e)),
                    }
                }
            }
        }
        #[derive(Serialize)]
        struct Manifest<'a> {
            files: BTreeMap<PathBuf, String>,
            excluded: &'a [PathBuf],
            unreadable: &'a [PathBuf],
            warning: &'static str,
        }
        let manifest = Manifest { files, excluded: &self.excluded, unreadable: &unreadable, warning: "workspace.json can contain sign-in addresses; keep this backup private on this disk" };
        let raw = serde_json::to_vec(&manifest)?;
        put(&mut drive, &dest.join("manifest.json"), &raw)?;
        for folder in [&dest, &parent] {
            let open = drive.open(folder)?;
            drive.sync(Open::Folder(&open), Sync::Given)?;
        }
        Ok(digest(&raw))
    }
}

/// Check the files themselves, not just what the manifest claimed at backup time.
pub(super) fn verify(dir: &Path, raw: &[u8]) -> io::Result<()> {
    #[derive(Deserialize)]
    struct Saved {
        files: BTreeMap<PathBuf, String>,
    }
    let saved: Saved = serde_json::from_slice(raw)?;
    let dir = dir.canonicalize()?;
    for (name, hash) in saved.files {
        if !name.components().all(|c| matches!(c, std::path::Component::Normal(_))) {
            return Err(io::Error::other("invalid backup name"));
        }
        let path = dir.join(&name);
        safe(&path);
        if path.canonicalize()? != path || digest(&bytes(&path)?) != hash {
            return Err(io::Error::other(format!("backup changed: {}", name.display())));
        }
    }
    Ok(())
}
