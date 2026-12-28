//! Content-addressed packages. Only a worker sees bytes, and publication reads the final copy back.
use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    id::PluginId,
    text::Sha256,
};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::{collections::BTreeMap, sync::Arc, time::Duration};

use super::{
    bad,
    manifest::{self, Manifest},
    stale,
};
use crate::{
    engine::io::{
        Effect, Outside, Pool, Work,
        files::{Files, Inside, Kind, Last, New, NewFile, NewFolder, Reach, folders_above, not_made},
    },
    limits::{PLUGIN_BYTES_MAX, PLUGIN_DEPTH_MAX, PLUGIN_FILES_MAX, PLUGIN_MANIFEST_MAX, PLUGIN_WORKER_MAX},
    model::place::{Place, Way},
};

const MANIFEST: &str = "plugin.toml";
const WORKER: &str = "worker/main.js";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Version {
    pub hash: Sha256,
    pub manifest: Manifest,
    pub worker: bool,
}

pub(super) fn source(data: &Place, id: &PluginId) -> Result<Place, Refusal> {
    if id.machine.is_some() || !manifest::name(id.local.as_str()) {
        return Err(bad("Invalid local plugin id."));
    }
    data.inside(&format!("plugins/{id}")).ok_or_else(large)
}
pub(super) fn copy(data: &Place, id: &PluginId, hash: Sha256) -> Result<Place, Refusal> {
    source(data, id)?;
    data.inside(&format!("v2/packages/{id}/{hash}")).ok_or_else(large)
}
/// A busy worker or a temporary read failure says nothing about the approved copy.
pub(super) fn damaged(why: &Refusal) -> bool {
    matches!(why.code(), ErrorCode::NotFound | ErrorCode::BadArguments | ErrorCode::TooLarge | ErrorCode::Stale)
}
fn large() -> Refusal {
    Refusal::new(ErrorCode::TooLarge, "Plugin package exceeds a size, depth or file count limit.")
}
fn limit(path: &str) -> usize {
    match path {
        MANIFEST => PLUGIN_MANIFEST_MAX,
        WORKER => PLUGIN_WORKER_MAX,
        _ => PLUGIN_BYTES_MAX,
    }
}

pub(super) struct Package {
    pub version: Version,
    pub files: BTreeMap<String, NewFile>,
}
impl Package {
    pub fn proposed(id: &PluginId, files: BTreeMap<String, String>) -> Result<Self, Refusal> {
        Self::of(id, files.into_iter().map(|(name, text)| (name, NewFile { text: Arc::from(text.into_bytes()), mode: 0o600 })).collect())
    }
    pub(super) fn of(id: &PluginId, files: BTreeMap<String, NewFile>) -> Result<Self, Refusal> {
        if files.len() > PLUGIN_FILES_MAX || files.values().map(|f| f.text.len()).sum::<usize>() > PLUGIN_BYTES_MAX {
            return Err(large());
        }
        let mut digest = sha2::Sha256::new();
        digest.update(b"deckhand-plugin\0");
        for (path, file) in &files {
            if path.len() > 4096 || path.split('/').count() > PLUGIN_DEPTH_MAX + 1 || file.text.len() > limit(path) {
                return Err(large());
            }
            if path.contains('\\')
                || path.contains(char::is_control)
                || path.split('/').any(|part| matches!(part, "" | "." | ".."))
                || path.match_indices('/').any(|(n, _)| files.contains_key(&path[..n]))
            {
                return Err(bad("Invalid package path."));
            }
            digest.update((path.len() as u64).to_be_bytes());
            digest.update(path.as_bytes());
            digest.update([u8::from(file.mode & 0o111 != 0)]);
            digest.update((file.text.len() as u64).to_be_bytes());
            digest.update(&file.text);
        }
        let text = |path: &str| {
            files.get(path).and_then(|f| std::str::from_utf8(&f.text).ok()).filter(|s| !s.trim().is_empty() && !s.contains('\0')).ok_or_else(|| bad("Missing or invalid package text file."))
        };
        let worker = files.contains_key(WORKER);
        if worker {
            text(WORKER)?;
        }
        let manifest = manifest::parse(id, text(MANIFEST)?)?;
        let spec = &manifest.spec;
        for path in spec.themes.iter().flatten().map(|t| &t.file).chain(spec.layouts.iter().flatten().map(|l| &l.file)) {
            text(path.as_str())?;
        }
        for pane in spec.panes.iter().flatten() {
            if pane.entry.as_ref().is_some_and(|entry| !files.contains_key(entry.as_str())) {
                return Err(bad("A pane's entry is missing."));
            }
        }
        Ok(Self { version: Version { hash: Sha256(digest.finalize().into()), manifest, worker }, files })
    }
    pub fn new_folder(self, sealed: bool) -> New {
        let files = self
            .files
            .into_iter()
            .map(|(path, mut file)| {
                if sealed {
                    file.mode = if file.mode & 0o111 != 0 { 0o500 } else { 0o400 };
                }
                (Way::new(path).expect("checked"), file)
            })
            .collect();
        New::Folder(NewFolder { mode: 0o700, files })
    }
}

/// Absence is a fact only if the folder really could be inspected. No link, even on the way there.
pub(super) fn exists(files: &mut dyn Files, at: &Place) -> Result<bool, Refusal> {
    let found = files.at(at, Last::Itself)?;
    if found.real != *at || found.is.as_ref().is_some_and(|item| item.kind != Kind::Folder) {
        return Err(bad("Expected a plugin folder, not a file or link."));
    }
    Ok(found.is.is_some())
}

pub(super) fn read(files: &mut dyn Files, at: &Place, id: &PluginId) -> Result<Package, Refusal> {
    if !exists(files, at)? {
        return Err(Refusal::new(ErrorCode::NotFound, "Plugin package is missing."));
    }
    let listed = files.list(at, &Reach { entries: PLUGIN_FILES_MAX * (PLUGIN_DEPTH_MAX + 1), depth: PLUGIN_DEPTH_MAX, enters: &|_| true })?;
    if listed.inside != Inside::All {
        return Err(large());
    }
    let mut bytes = BTreeMap::new();
    let mut left = PLUGIN_BYTES_MAX;
    for entry in listed.entries {
        if entry.is.is_mount || entry.is.names != 1 {
            return Err(bad("A plugin may not contain mounts or hard links."));
        }
        if entry.is.kind == Kind::Folder {
            if entry.inside != Some(Inside::All) {
                return Err(large());
            }
            continue;
        }
        if entry.is.kind != Kind::File {
            return Err(bad("A plugin may contain only regular files and folders."));
        }
        let path = entry.way.text().ok_or_else(|| bad("Invalid file name."))?;
        let place = entry.way.from(at).ok_or_else(large)?;
        let max = left.min(limit(path));
        if bytes.len() == PLUGIN_FILES_MAX || entry.is.size > max as u64 {
            return Err(large());
        }
        let read = files.read_to_remember(&place, place.folder().as_ref(), max)?;
        if read.is.at != place || read.is.is != entry.is || read.cut {
            return Err(stale());
        }
        left -= read.bytes.len();
        bytes.insert(path.to_owned(), NewFile { text: read.bytes.into(), mode: entry.is.mode });
    }
    Package::of(id, bytes)
}

#[derive(Debug, PartialEq)]
pub(super) struct Publish {
    pub data: Place,
    pub id: PluginId,
    pub hash: Sha256,
    pub from_source: bool,
}
impl Work for Publish {
    type Made = Version;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Version, Refusal> {
        let files = outside.files();
        let at = copy(&self.data, &self.id, self.hash)?;
        if self.from_source {
            let package = read(files, &source(&self.data, &self.id)?, &self.id)?;
            if package.version.hash != self.hash {
                return Err(stale());
            }
            if !exists(files, &at)? {
                folders_above(files, &at).1.map_err(|e| not_made("Plugin folder", &e))?;
                files.make_kept(&at, &package.new_folder(true)).map_err(|e| not_made("Approved copy", &e))?.1.map_err(|why| not_made("Approved copy", &why.into()))?;
            }
        }
        let published = read(files, &at, &self.id)?.version;
        if published.hash != self.hash {
            return Err(stale());
        }
        Ok(published)
    }
}
