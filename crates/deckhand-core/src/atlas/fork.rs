//! Deterministic fork-on-move recovery for Atlas's main conversation.

use deckhand_protocol::version::Release;
use sha2::Digest as _;

use crate::{
    engine::io::files::{Files, Found, Kind, Last, Over, Reach},
    model::place::Place,
};

/// Deckhand's Atlas fork namespace UUID: `6d0b2e51-3c4a-4f0e-9a47-1d8e5b602c73`.
const HOME_FORK_NS: [u8; 16] = [0x6d, 0x0b, 0x2e, 0x51, 0x3c, 0x4a, 0x4f, 0x0e, 0x9a, 0x47, 0x1d, 0x8e, 0x5b, 0x60, 0x2c, 0x73];

/// Minimum Pi version that supports `--fork`.
pub const PI_FORK_MIN_PI: Release = Release { major: 1, minor: 4, patch: 0 };

const HEADER_READ_MAX: usize = 64 * 1024;
const SESSION_DIR_LIST_MAX: usize = 4096;

/// Derives the deterministic UUIDv8 (SHA-256) fork ID for moving `old_id` into `real_cwd`.
/// Every attempt at the same move lands on the exact same ID, even across crashes.
pub fn fork_id(old_id: &str, real_cwd: &str) -> String {
    let mut hasher = sha2::Sha256::new();
    hasher.update(HOME_FORK_NS);
    hasher.update(old_id.as_bytes());
    hasher.update([0u8]);
    hasher.update(real_cwd.as_bytes());
    let digest = hasher.finalize();
    let mut b = [0u8; 16];
    b.copy_from_slice(&digest[..16]);
    // RFC 9562 UUIDv8 + RFC 4122 variant
    b[6] = (b[6] & 0x0f) | 0x80;
    b[8] = (b[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

/// Extracts the session ID from a Pi session filename (`<stamp>_<id>.jsonl` or `<id>.jsonl`).
pub fn session_id_from_name(name: &str) -> Option<String> {
    let stem = name.strip_suffix(".jsonl")?;
    let id = stem.rsplit_once('_').map_or(stem, |(_, id)| id);
    (!id.is_empty()).then(|| id.to_owned())
}

/// Reads ONLY the first line of a Pi JSONL session file and extracts its `cwd` field.
/// Returns `None` if the header is missing, malformed, or lacks a non-empty `cwd`.
pub fn header_cwd(bytes: &[u8]) -> Option<String> {
    let first_line = bytes.split(|b| *b == b'\n').next()?;
    let line = std::str::from_utf8(first_line).ok()?.trim_end_matches('\r');
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    let cwd = value.get("cwd")?.as_str()?.trim();
    (!cwd.is_empty()).then(|| cwd.to_owned())
}

fn is_dir(files: &mut dyn Files, place: &Place) -> bool {
    matches!(files.at(place, Last::Followed), Ok(Found { is: Some(thing), .. }) if thing.kind == Kind::Folder)
}

fn is_file(files: &mut dyn Files, place: &Place) -> bool {
    matches!(files.at(place, Last::Followed), Ok(Found { is: Some(thing), .. }) if thing.kind == Kind::File)
}

fn real_path(files: &mut dyn Files, place: &Place) -> Place {
    files.at(place, Last::Followed).map(|f| f.real).unwrap_or_else(|_| place.clone())
}

/// Finds the session `.jsonl` file for `id` inside `dir`, if present.
pub fn session_file_in(files: &mut dyn Files, dir: &Place, id: &str) -> Option<Place> {
    if id.is_empty() {
        return None;
    }
    let reach = Reach { entries: SESSION_DIR_LIST_MAX, depth: 0, enters: &|_| false };
    let listed = files.list(dir, &reach).ok()?;
    let suffix_under = format!("_{id}.jsonl");
    let exact = format!("{id}.jsonl");
    let mut best: Option<(Place, i64)> = None;
    for entry in listed.entries {
        if entry.is.kind != Kind::File {
            continue;
        }
        let name = entry.way.path().file_name().and_then(|s| s.to_str()).unwrap_or("");
        if name == exact || name.ends_with(&suffix_under) {
            let Some(place) = dir.inside(name) else { continue };
            let mtime = entry.is.written;
            if best.as_ref().is_none_or(|(_, prev)| mtime >= *prev) {
                best = Some((place, mtime));
            }
        }
    }
    best.map(|(place, _)| place)
}

/// How Atlas's main conversation should be resumed or forked on this start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForkDecision {
    /// Start a fresh conversation (no existing file).
    New,
    /// Resume the existing conversation without forking.
    Resume { id: String, path: Place, clear_pending: bool },
    /// A deterministic fork copy already exists on disk — resume it instead of forking again.
    ResumeExistingCopy { target_id: String, path: Place },
    /// Fork `old_path` into `target_id` (leaving `old_path` untouched until Pi writes the copy).
    Fork { old_id: String, old_path: Place, target_id: String },
    /// Main folder disappeared while a fork was pending: revert to the old conversation.
    RevertToOld { old_id: String, old_path: Place },
}

/// Decides whether Atlas's main Chat resumes, forks, resumes an existing copy, or reverts a pending fork.
#[allow(clippy::too_many_arguments)]
pub fn plan_fork(
    files: &mut dyn Files,
    session_dir: &Place,
    current_id: Option<&str>,
    target_cwd: &Place,
    main_folder: Option<&Place>,
    pending_fork_from: Option<&Place>,
    fork_skip: Option<&Place>,
    pi_version: Option<Release>,
) -> ForkDecision {
    let can_fork = pi_version.is_none_or(|v| v >= PI_FORK_MIN_PI) && main_folder.is_none_or(|m| is_dir(files, m));
    let current_path = current_id.and_then(|id| session_file_in(files, session_dir, id));

    let mut clear_pending = false;
    if let Some(from) = pending_fork_from {
        if current_path.is_none() && is_file(files, from) {
            let old_id = session_id_from_name(from.name()).unwrap_or_default();
            if can_fork {
                if let Some(target_id) = current_id.filter(|id| !id.is_empty()) {
                    return ForkDecision::Fork { old_id, old_path: from.clone(), target_id: target_id.to_owned() };
                }
            } else {
                return ForkDecision::RevertToOld { old_id, old_path: from.clone() };
            }
        }
        clear_pending = true;
        if !can_fork {
            return match (current_id, current_path) {
                (Some(id), Some(path)) => ForkDecision::Resume { id: id.to_owned(), path, clear_pending: true },
                _ => ForkDecision::New,
            };
        }
    }

    let (Some(id), Some(path)) = (current_id.filter(|s| !s.is_empty()), current_path) else {
        return ForkDecision::New;
    };
    if !can_fork || fork_skip == Some(&path) {
        return ForkDecision::Resume { id: id.to_owned(), path, clear_pending };
    }

    let Ok(read) = files.read(&path, HEADER_READ_MAX, Over::Head) else {
        return ForkDecision::Resume { id: id.to_owned(), path, clear_pending };
    };
    let Some(hdr_cwd_str) = header_cwd(&read.bytes) else {
        return ForkDecision::Resume { id: id.to_owned(), path, clear_pending };
    };
    let Ok(hdr_cwd_place) = Place::new(&hdr_cwd_str) else {
        return ForkDecision::Resume { id: id.to_owned(), path, clear_pending };
    };

    let real_from = real_path(files, &hdr_cwd_place);
    let real_to = real_path(files, target_cwd);
    if real_from == real_to {
        return ForkDecision::Resume { id: id.to_owned(), path, clear_pending };
    }

    let real_to_str = real_to.path().to_string_lossy();
    let target_id = fork_id(id, &real_to_str);
    if target_id == id {
        return ForkDecision::Resume { id: id.to_owned(), path, clear_pending };
    }

    if let Some(existing) = session_file_in(files, session_dir, &target_id) {
        return ForkDecision::ResumeExistingCopy { target_id, path: existing };
    }

    ForkDecision::Fork { old_id: id.to_owned(), old_path: path, target_id }
}

/// Checks after Atlas's main Chat exits whether a pending fork was never written to disk.
/// If not written, returns `Some((old_id, old_path))` so the caller reverts to `old_id` and records `fork_skip`.
pub fn check_unwritten_fork(files: &mut dyn Files, session_dir: &Place, current_id: Option<&str>, pending_fork_from: Option<&Place>) -> Option<(String, Place)> {
    let from = pending_fork_from?;
    let id = current_id.filter(|s| !s.is_empty())?;
    if session_file_in(files, session_dir, id).is_some() {
        return None;
    }
    let old_id = session_id_from_name(from.name())?;
    Some((old_id, from.clone()))
}
