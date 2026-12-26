//! Which of Deckhand's skills an agent uses: one that it calls by name, or whose file it reads. A file counts only in a folder that
//! Deckhand puts skills into. The user's and a project's own aren't Deckhand's.

use std::{env, fs, path::Path};

use deckhand_os::places;
use deckhand_protocol::id::SkillId;

/// Below the folder of the notes, or of Deckhand's data. `*`: any name. In each of them a skill has a folder of its own.
const FOLDERS: [&str; 12] = [
    "skills",
    "notes/skills",
    "harness-skills",
    "harness-skills/pi",
    "harness-skills/claude",
    "harness-skills/codex",
    "harness-skills/agy",
    "harness-skills/copilot",
    "harness-skills/pi-projects/*",
    "harness-skills/*-plugin/skills",
    "harness-skills/*-projects/*/skills",
    "antigravity/profiles/*/config/plugins/deckhand-skills/skills",
];

/// As a harness names it, with the name of a plugin of ours before it or without.
pub fn called(name: &str) -> Option<SkillId> {
    let name = match name.split_once(':') {
        Some(("deckhand-skills" | "deckhand-project-skills", name)) => name,
        Some(_) => return None,
        None => name,
    };
    let is_one = name.len() <= 64 && !name.starts_with(['-', '_']) && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_".contains(&b));
    if is_one { SkillId::named(name).ok() } else { None }
}

/// The one whose file this is. A link into such a folder counts, too.
pub fn at(path: &str) -> Option<SkillId> {
    let real = |path: &Path| fs::canonicalize(path).ok().and_then(|real| real.into_os_string().into_string().ok());
    let data = places::account().map(|account| places::data_folders(&account.home)).into_iter().flatten();
    let data = data.flat_map(|data| [places::data_v2(&data), data]).filter_map(|folder| folder.into_os_string().into_string().ok());
    let folders: Vec<_> = env::var("PI_KIT_NOTES_DIR").into_iter().chain(data).filter(|folder| folder.starts_with('/')).collect();
    let folders: Vec<_> = folders.iter().filter_map(|folder| real(Path::new(folder))).chain(folders.iter().cloned()).collect();
    let is_in = |path: &str| folders.iter().find_map(|folder| below(folder, path));
    is_in(path).or_else(|| is_in(&real(Path::new(path))?))
}
pub fn below(folder: &str, path: &str) -> Option<SkillId> {
    let rest = path.strip_prefix(folder.trim_end_matches('/'))?.strip_prefix('/')?;
    let (kept_in, name) = rest.strip_suffix("/SKILL.md")?.rsplit_once('/')?;
    let is_like = |like: &str, part: &str| like.strip_prefix('*').map_or(like == part, |end| part.ends_with(end) && part != "..");
    let fits = |like: &str| like.split('/').count() == kept_in.split('/').count() && like.split('/').zip(kept_in.split('/')).all(|(like, part)| is_like(like, part));
    FOLDERS.iter().find(|like| fits(like)).and_then(|_| called(name))
}
