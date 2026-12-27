//! Companion files beside `SKILL.md`: single-read verification and explicit user trust.
//!
//! - Trust is of the WHOLE set of companion files beside `SKILL.md`: relative paths, owner-executable bits,
//!   and bytes, hashed into one SHA-256 digest (`ASSETS_DOMAIN`).
//! - Bounds: at most 64 files, 2 MiB total bytes, 6 directory levels deep.
//! - Refuses symlinks, hard links (`names > 1`), special files, and credential/sign-in paths.
//! - Every file is read ONCE via `Files::read_to_remember` (open handle + `within`, `O_NOFOLLOW`), and
//!   [`load_trusted_assets`] hands back those exact hashed bytes so later export never reads the disk a second time.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use deckhand_protocol::{
    authority::{Is, Target},
    command::{
        CommandArgs,
        library::{LedgerKind, SkillFiles, SkillProblem, SkillStatus, SkillTrust, SkillsTrusted},
    },
    error::{ErrorCode, Refusal},
    id::SkillId,
    number::Count,
    policy::Reach,
    text::{Line, Sha256, Wall},
    which::{OneSkill, OrAll},
};
use serde::{Deserialize, Serialize};
use sha2::Digest as _;

use super::{
    super::{
        DECKHANDS_OWN, Library,
        head::{self, Head, Of},
        scan::{Beside, Known},
    },
    about_skill, home_or_root, is_deckhands_own, notify_skill_changed, refuse_deckhands_own, skill_item, skills_root,
};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step,
        io::{
            Effect, Outside, Pool, Work,
            files::{Files, Inside, Kind, Last, Reach as ListReach, SignIn},
        },
        on,
    },
    ledger,
    model::{
        Model,
        place::{Place, Words},
    },
};

pub const ASSETS_MAX_FILES: usize = 64;
pub const ASSETS_MAX_BYTES: usize = 2 * 1024 * 1024;
pub const ASSETS_MAX_DEPTH: usize = 6;
const BESIDE_NAMED: usize = 50;
const LIST_ENTRIES_MAX: usize = 4_096;
const SKILL_READ_MAX: usize = 256 * 1024;
const ASSETS_DOMAIN: &[u8] = b"deckhand-skill-assets-v2\0";
const BATCH_DOMAIN: &[u8] = b"deckhand-skill-trust-batch-v2\0";

/// Stored trust record for one skill's companion files (`Library::skill_trust`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trusted {
    pub hash: Sha256,
    pub count: u32,
    pub bytes: u64,
    pub at: Wall,
}

/// One companion file whose bytes were read and hashed in a single pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedAsset {
    pub way: String,
    pub bytes: Arc<[u8]>,
    pub executable: bool,
    pub hash: Sha256,
}

/// The complete, verified set of companion files beside one `SKILL.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedAssets {
    pub hash: Sha256,
    pub count: u32,
    pub bytes: u64,
    pub files: Vec<VerifiedAsset>,
}

/// Names of macOS Finder metadata files ignored beside skills.
fn is_ignored_metadata(name: &str) -> bool {
    name == ".DS_Store" || name == ".localized" || name.starts_with("._")
}

/// Extra credential filenames refused inside skill folders beyond `Files::class >= SignIn::Private`.
/// Explicitly allows benign code/docs like `scripts/tokenize.py` or `references/secret-scanning.md`.
fn is_extra_credential_name(name: &str, is_dir: bool) -> bool {
    let low = name.to_ascii_lowercase();
    if is_dir {
        return matches!(
            low.as_str(),
            ".ssh" | ".gnupg" | ".aws" | ".azure" | ".docker" | ".kube" | ".git" | ".password-store" | ".secret" | ".secrets" | "secret" | "secrets" | "credential" | "credentials"
        );
    }
    if low == ".env" || low.starts_with(".env.") || low.ends_with(".kdbx") {
        return true;
    }
    matches!(
        low.as_str(),
        "auth.json" | "oauth.json" | "mcp-auth.json" | "models-store.json" | "credentials.json" | ".credentials.json" | ".claude.json" | "acp_token.json" | "oauth_creds.json" | "google_accounts.json"
    )
}

/// What a trust worker keeps per skill, regardless of the size of its files.
struct Manifest {
    hash: Sha256,
    count: u32,
    bytes: u64,
}

/// Hash the sorted `(way, executable, file_sha256)` manifest one file at a time.
/// Only the export reader keeps the file bytes; the list reader keeps just names.
fn scan_manifest(files: &mut dyn Files, folder: &Place, real: &Place, mut visit: impl FnMut(&str, Vec<u8>, bool, Sha256)) -> Result<Option<Manifest>, Refusal> {
    let found_dir = files.at(folder, Last::Itself)?;
    let Some(dir_is) = found_dir.is else {
        return Err(Refusal::new(ErrorCode::NotFound, format!("Folder {} isn't there.", folder.name())));
    };
    if dir_is.kind == Kind::Link || found_dir.real != *real {
        return Err(Refusal::new(ErrorCode::NotReadable, format!("{} is a link, and no skill files are trusted through one.", folder.name())));
    }
    if dir_is.kind != Kind::Folder {
        return Err(Refusal::new(ErrorCode::WrongKind, format!("{} isn't a folder.", folder.name())));
    }

    let mut list = files.list(real, &ListReach { entries: LIST_ENTRIES_MAX, depth: ASSETS_MAX_DEPTH, enters: &|_| true })?;
    if list.item.at != *real {
        return Err(Refusal::new(ErrorCode::NotReadable, format!("{} changed to a link while reading its files.", folder.name())));
    }
    check_inside(list.inside, folder.name())?;

    list.entries.sort_by(|a, b| a.way.text().cmp(&b.way.text()));
    let mut hasher = sha2::Sha256::new();
    hasher.update(ASSETS_DOMAIN);
    let mut count = 0;
    let mut total_bytes: usize = 0;

    for entry in &list.entries {
        let Some(way_str) = entry.way.text() else {
            return Err(Refusal::new(ErrorCode::NotReadable, format!("A file beside {} has a name that isn't text.", folder.name())));
        };
        let basename = way_str.rsplit('/').next().unwrap_or(way_str);
        // Depth-0 SKILL.md is the skill itself, not a companion file.
        if entry.is.kind == Kind::File && !way_str.contains('/') && way_str.eq_ignore_ascii_case("SKILL.md") {
            continue;
        }
        // Ignore macOS Finder metadata files.
        if entry.is.kind == Kind::File && is_ignored_metadata(basename) {
            continue;
        }

        let depth = way_str.matches('/').count();
        if depth > ASSETS_MAX_DEPTH {
            return Err(Refusal::new(ErrorCode::TooLarge, format!("Files beside {} are nested deeper than {ASSETS_MAX_DEPTH} levels.", folder.name())));
        }

        match entry.is.kind {
            Kind::Link => {
                return Err(Refusal::new(ErrorCode::NotReadable, format!("Symlink {way_str} isn't allowed beside a skill.")));
            }
            Kind::Other => {
                return Err(Refusal::new(ErrorCode::NotReadable, format!("Special file {way_str} isn't allowed beside a skill.")));
            }
            Kind::Folder => {
                if let Some(inside) = entry.inside {
                    check_inside(inside, folder.name())?;
                }
                let at = entry.way.from(real).ok_or_else(|| Refusal::new(ErrorCode::NotReadable, format!("Unreadable folder {way_str}.")))?;
                if files.class(&at) >= SignIn::Private || is_extra_credential_name(basename, true) {
                    return Err(Refusal::new(ErrorCode::CredentialsFile, format!("Folder {way_str} looks like a credential folder and isn't allowed beside a skill.")));
                }
            }
            Kind::File => {
                if entry.is.names > 1 {
                    return Err(Refusal::new(ErrorCode::NotReadable, format!("Hard link {way_str} isn't allowed beside a skill.")));
                }
                let at = entry.way.from(real).ok_or_else(|| Refusal::new(ErrorCode::NotReadable, format!("Unreadable file {way_str}.")))?;
                if files.class(&at) >= SignIn::Private || is_extra_credential_name(basename, false) {
                    return Err(Refusal::new(ErrorCode::CredentialsFile, format!("File {way_str} looks like a credential or sign-in file and isn't allowed beside a skill.")));
                }
                if count >= ASSETS_MAX_FILES {
                    return Err(Refusal::new(ErrorCode::TooLarge, format!("Skill {} has more than {ASSETS_MAX_FILES} companion files.", folder.name())));
                }
                let remaining = ASSETS_MAX_BYTES.saturating_sub(total_bytes);
                if entry.is.size as usize > remaining {
                    return Err(Refusal::new(ErrorCode::TooLarge, format!("Companion files beside {} exceed the 2 MiB limit.", folder.name())));
                }
                // Single open+read with O_NOFOLLOW and parent verification (`within`).
                let parent = at.folder();
                let read = files.read_to_remember(&at, parent.as_ref(), remaining)?;
                if read.is.is.kind != Kind::File {
                    return Err(Refusal::new(ErrorCode::NotReadable, format!("File {way_str} is no longer a regular file.")));
                }
                if read.is.is.names > 1 {
                    return Err(Refusal::new(ErrorCode::NotReadable, format!("Hard link {way_str} isn't allowed beside a skill.")));
                }
                if read.cut || total_bytes.saturating_add(read.bytes.len()) > ASSETS_MAX_BYTES {
                    return Err(Refusal::new(ErrorCode::TooLarge, format!("Companion files beside {} exceed the 2 MiB limit.", folder.name())));
                }
                total_bytes += read.bytes.len();
                let file_hash = Sha256(sha2::Sha256::digest(&read.bytes).into());
                let executable = (read.is.is.mode & 0o100) != 0;
                hasher.update((way_str.len() as u64).to_be_bytes());
                hasher.update(way_str.as_bytes());
                hasher.update([u8::from(executable)]);
                hasher.update(file_hash.0);
                count += 1;
                visit(way_str, read.bytes, executable, file_hash);
            }
        }
    }

    Ok((count > 0).then(|| Manifest { hash: Sha256(hasher.finalize().into()), count: count as u32, bytes: total_bytes as u64 }))
}

fn check_inside(inside: Inside, skill_name: &str) -> Result<(), Refusal> {
    match inside {
        Inside::All => Ok(()),
        Inside::More => Err(Refusal::new(ErrorCode::TooLarge, format!("Skill {skill_name} has more than {ASSETS_MAX_FILES} companion files."))),
        Inside::Passed => Err(Refusal::new(ErrorCode::TooLarge, format!("Files beside {skill_name} are nested deeper than {ASSETS_MAX_DEPTH} levels."))),
        Inside::Unreadable => Err(Refusal::new(ErrorCode::NotReadable, format!("Some files beside {skill_name} can't be read."))),
    }
}

/// Collect the exact bytes hashed in this pass, never a second read of those paths.
pub fn scan_assets(files: &mut dyn Files, folder: &Place, real: &Place) -> Result<Option<VerifiedAssets>, Refusal> {
    let mut assets = Vec::new();
    let manifest = scan_manifest(files, folder, real, |way, bytes, executable, hash| {
        assets.push(VerifiedAsset { way: way.into(), bytes: bytes.into(), executable, hash });
    })?;
    Ok(manifest.map(|Manifest { hash, count, bytes }| VerifiedAssets { hash, count, bytes, files: assets }))
}

/// Deterministic SHA-256 over a sorted batch of `(skill, manifest_hash)` pairs for `skill.trust` with `all: true`.
pub fn batch_digest(items: &[(SkillId, Sha256)]) -> Sha256 {
    let mut sorted: Vec<(&str, Sha256)> = items.iter().map(|(id, h)| (id.local.as_str(), *h)).collect();
    sorted.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut hasher = sha2::Sha256::new();
    hasher.update(BATCH_DOMAIN);
    for (name, hash) in sorted {
        hasher.update((name.len() as u64).to_be_bytes());
        hasher.update(name.as_bytes());
        hasher.update(hash.0);
    }
    Sha256(hasher.finalize().into())
}

/// One-read verification for C7 export: returns the exact hashed bytes ONLY if they match `trusted`.
///
/// Anything other than the exact trusted `(hash, count)` — including untrusted skills, modified files,
/// executable-bit changes, or scan errors (symlinks, hard links, credentials, over-limit) — returns `None`,
/// so the caller hands out only `SKILL.md` text.
pub fn load_trusted_assets(files: &mut dyn Files, folder: &Place, real: &Place, trusted: Option<&Trusted>) -> Option<VerifiedAssets> {
    let trusted = trusted?;
    let verified = scan_assets(files, folder, real).ok()??;
    if verified.hash == trusted.hash && verified.count == trusted.count { Some(verified) } else { None }
}

/// Summary of companion files beside a managed skill, produced by `scan.rs` on its worker thread.
pub(crate) fn scan_beside(files: &mut dyn Files, folder: &Place, real: &Place) -> Beside {
    let mut names = Vec::new();
    match scan_manifest(files, folder, real, |way, _, _, _| {
        if names.len() < BESIDE_NAMED {
            names.push(way.into());
        }
    }) {
        Ok(None) => Beside::default(),
        Ok(Some(Manifest { hash, count, bytes })) => Beside { count, bytes, names, hash: Some(hash), problem: None },
        Err(why) => {
            // Keep best-effort visibility into non-empty companion files, with hash=None so it is never trusted.
            let mut beside = Beside { problem: Some(Words::new(why.message())), ..Beside::default() };
            if let Ok(list) = files.list(real, &ListReach { entries: 256, depth: ASSETS_MAX_DEPTH, enters: &|_| true }) {
                for entry in &list.entries {
                    let Some(way) = entry.way.text() else { continue };
                    let base = way.rsplit('/').next().unwrap_or(way);
                    if entry.is.kind == Kind::File && !way.contains('/') && way.eq_ignore_ascii_case("SKILL.md") {
                        continue;
                    }
                    if entry.is.kind == Kind::File && is_ignored_metadata(base) {
                        continue;
                    }
                    if entry.is.kind != Kind::Folder {
                        beside.count += 1;
                        beside.bytes += entry.is.size;
                        if beside.names.len() < BESIDE_NAMED {
                            beside.names.push(way.into());
                        }
                    }
                }
            }
            beside
        }
    }
}

/// Build the wire `SkillFiles` summary for `list.rs`.
pub(crate) fn skill_files(model: &Model, skill: &SkillId, beside: Option<&Beside>) -> SkillFiles {
    let trusted = model[Library].skill_trust.get(skill);
    let count = beside.map_or(0, |b| b.count);
    let bytes = Count::new(beside.map_or(0, |b| b.bytes)).unwrap_or(Count::MAX);
    let hash = beside.and_then(|b| b.hash);
    let has_problem = beside.is_some_and(|b| b.problem.is_some());

    if count == 0 && !has_problem {
        return SkillFiles { count: 0, bytes: Count::default(), trusted: false, changed: false, hash: None };
    }
    match trusted {
        Some(t) if !has_problem && hash == Some(t.hash) && count == t.count => SkillFiles { count, bytes, trusted: true, changed: false, hash },
        Some(_) => SkillFiles { count, bytes, trusted: false, changed: true, hash },
        None => SkillFiles { count, bytes, trusted: false, changed: false, hash },
    }
}

/// Prune stored trust entries ONLY for skills confirmed absent by a complete `Root::Skills` scan
/// (and never while an open change or an undoable removal holds the skill folder).
///
/// A skill with unreadable or malformed `SKILL.md` stays in `present`, so mid-edit syntax errors
/// never erase trust.
pub(crate) fn prune_missing(cx: &mut Cx<'_>, present: &BTreeMap<String, Known<head::SkillSays>>, real_root: Option<Place>) {
    let root = real_root.or_else(|| skills_root(cx.model).ok());
    let removed: BTreeSet<_> = ledger::removed_folders(cx.model, LedgerKind::Skill).collect();
    let missing: Vec<SkillId> = cx.model[Library]
        .skill_trust
        .iter()
        .map(|(id, _)| id.clone())
        .filter(|id| {
            if present.contains_key(id.local.as_str()) {
                return false;
            }
            root.as_ref().and_then(|r| r.inside(id.local.as_str())).is_some_and(|dir| !removed.contains(&dir) && !ledger::is_open(cx.model, &dir))
        })
        .collect();
    for id in missing {
        cx.model[Library].skill_trust.remove(&id);
    }
}

// ---- skill.trust command

#[derive(Debug, Clone, PartialEq)]
enum TrustWhich {
    One(SkillId),
    All,
}

#[derive(Debug, Clone, PartialEq)]
struct ScanTrust {
    root: Place,
    home: Place,
    which: TrustWhich,
    current_trust: BTreeMap<SkillId, Trusted>,
}

enum ScannedTrust {
    One { skill: SkillId, dir: Place, verified: Manifest },
    All { valid: Vec<(SkillId, Place, Manifest)>, failed: Vec<(SkillId, String)> },
}

impl Work for ScanTrust {
    type Made = ScannedTrust;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);

    fn work(self, outside: &mut dyn Outside) -> Result<ScannedTrust, Refusal> {
        let found_root = outside.files().at(&self.root, Last::Followed)?;
        let Some(root_is) = found_root.is else {
            return match self.which {
                TrustWhich::One(skill) => Err(Refusal::new(ErrorCode::NotFound, format!("There is no skill {skill}."))),
                TrustWhich::All => Ok(ScannedTrust::All { valid: vec![], failed: vec![] }),
            };
        };
        if root_is.kind != Kind::Folder {
            return Err(Refusal::new(ErrorCode::WrongKind, "The skills folder isn't a folder."));
        }
        let real_root = found_root.real;

        match self.which {
            TrustWhich::One(skill) => {
                let files = outside.files();
                let dir = real_root.inside(skill.local.as_str()).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Invalid skill name."))?;
                let found_dir = files.at(&dir, Last::Itself)?;
                let Some(dir_is) = found_dir.is else {
                    return Err(Refusal::new(ErrorCode::NotFound, format!("There is no skill {skill}.")));
                };
                if dir_is.kind == Kind::Link {
                    return Err(Refusal::new(ErrorCode::NotReadable, format!("{skill} is a link, and no skill files are trusted through one.")));
                }
                if dir_is.kind != Kind::Folder {
                    return Err(Refusal::new(ErrorCode::NotFound, format!("There is no skill {skill}.")));
                }
                let md = found_dir.real.inside("SKILL.md").expect("SKILL.md inside dir");
                let found_md = files.at(&md, Last::Itself)?;
                let Some(md_is) = found_md.is else {
                    return Err(Refusal::new(ErrorCode::NotFound, format!("There is no skill {skill}.")));
                };
                if md_is.kind == Kind::Link {
                    return Err(Refusal::new(ErrorCode::NotReadable, format!("{skill}/SKILL.md is a link.")));
                }
                let read_md = files.read_to_remember(&md, Some(&found_dir.real), SKILL_READ_MAX)?;
                let text = String::from_utf8(read_md.bytes).map_err(|_| Refusal::new(ErrorCode::NotReadable, format!("{skill}/SKILL.md isn't text.")))?;
                Head::read(&text, Of::Skill).map_err(|why| Refusal::new(ErrorCode::NotReadable, format!("{skill}/SKILL.md has an unreadable head: {why}")))?;
                let says = head::SkillSays::read(&text, &self.home);
                if says.status == SkillStatus::Archived {
                    return Err(Refusal::new(ErrorCode::NotNow, format!("Skill {skill} is archived.")));
                }
                let verified =
                    scan_manifest(files, &dir, &found_dir.real, |_, _, _, _| {})?.ok_or_else(|| Refusal::new(ErrorCode::NotNow, format!("Skill {skill} has no companion files to trust.")))?;
                Ok(ScannedTrust::One { skill, dir: found_dir.real, verified })
            }
            TrustWhich::All => {
                let list = outside.files().list(&real_root, &ListReach { entries: 1_000, depth: 0, enters: &|_| false })?;
                let mut names: Vec<String> = list
                    .entries
                    .iter()
                    .filter(|e| e.is.kind == Kind::Folder)
                    .filter_map(|e| e.way.text().map(str::to_string))
                    .filter(|name| head::is_name(name) && !DECKHANDS_OWN.contains(&name.as_str()))
                    .collect();
                names.sort();

                let mut valid = Vec::new();
                let mut failed = Vec::new();
                for name in names {
                    if outside.cancelled() {
                        return Err(Refusal::new(ErrorCode::Cancelled, "Scanning companion files was cancelled."));
                    }
                    let files = outside.files();
                    let Ok(skill) = name.parse::<SkillId>() else { continue };
                    let Some(dir) = real_root.inside(&name) else { continue };
                    let Ok(found_dir) = files.at(&dir, Last::Itself) else { continue };
                    let Some(dir_is) = found_dir.is else { continue };
                    if dir_is.kind != Kind::Folder {
                        continue;
                    }
                    let md = found_dir.real.inside("SKILL.md").expect("SKILL.md inside dir");
                    let Ok(found_md) = files.at(&md, Last::Itself) else { continue };
                    let Some(md_is) = found_md.is else { continue };
                    if md_is.kind != Kind::File {
                        continue;
                    }
                    let Ok(read_md) = files.read_to_remember(&md, Some(&found_dir.real), SKILL_READ_MAX) else { continue };
                    let Ok(text) = String::from_utf8(read_md.bytes) else { continue };
                    if Head::read(&text, Of::Skill).is_err() {
                        continue;
                    }
                    let says = head::SkillSays::read(&text, &self.home);
                    if says.status == SkillStatus::Archived {
                        continue;
                    }
                    match scan_manifest(files, &dir, &found_dir.real, |_, _, _, _| {}) {
                        Ok(None) => {}
                        Ok(Some(verified)) => {
                            let already = self.current_trust.get(&skill).is_some_and(|t| t.hash == verified.hash && t.count == verified.count);
                            if !already {
                                valid.push((skill, found_dir.real, verified));
                            }
                        }
                        Err(why) => {
                            failed.push((skill, why.message().into()));
                        }
                    }
                }
                Ok(ScannedTrust::All { valid, failed })
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct TrustStep {
    cmd: SkillTrust,
}

impl Handle<Library> for SkillTrust {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        match &self.which {
            OrAll::This(OneSkill { skill }) => about_skill(cx, skill),
            OrAll::All(_) => Ok(Target::new(Reach::OwnSession, Is::LibraryItem { granted: false })),
        }
    }

    fn propose(self, cx: &mut Cx<'_>) -> Outcome<SkillsTrusted> {
        let target = match &self.which {
            OrAll::This(OneSkill { skill }) => {
                refuse_deckhands_own(skill)?;
                Some(crate::model::place::Words::new(skill.local.as_str()))
            }
            OrAll::All(_) => None,
        };
        let summary = match &self.which {
            OrAll::This(OneSkill { skill }) => format!("{} {skill}", Self::NAME.about()),
            OrAll::All(_) => Self::NAME.about().into(),
        };
        let proposal = crate::ledger::propose(
            cx,
            crate::ledger::Proposed {
                kind: Line::new("skill").unwrap(),
                summary: crate::model::place::Words::new(&summary),
                why: None,
                preview: None,
                target,
                scope: OrAll::ALL,
                command: self.into(),
                signature: None,
                similar_to: None,
                room: None,
                locked: false,
                conversation: None,
                plugin: None,
            },
        )?;
        Ok(SkillsTrusted { trusted: vec![], failed: vec![], proposal: Some(proposal) }.into())
    }

    fn run(self, cx: &mut Cx<'_>) -> Outcome<SkillsTrusted> {
        let root = skills_root(cx.model)?;
        let home = home_or_root(cx.model);
        let which = match &self.which {
            OrAll::This(OneSkill { skill }) => {
                let name = refuse_deckhands_own(skill)?;
                let dir = root.inside(name).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Invalid skill name."))?;
                if ledger::is_open(cx.model, &dir) {
                    return Err(Refusal::new(ErrorCode::Busy, format!("A change of {skill} isn't over yet.")));
                }
                TrustWhich::One(skill.clone())
            }
            OrAll::All(_) => TrustWhich::All,
        };
        let current_trust = cx.model[Library].skill_trust.iter().map(|(id, t)| (id.clone(), t.clone())).collect();
        let work = ScanTrust { root, home, which, current_trust };
        cx.wait(on::work(work), TrustStep { cmd: self })
    }
}

impl Step for TrustStep {
    type Came = ScannedTrust;
    type Reply = SkillsTrusted;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<ScannedTrust, Refusal>) -> Outcome<SkillsTrusted> {
        let now = cx.now().wall;
        match came? {
            ScannedTrust::One { skill, dir, verified } => {
                if ledger::is_open(cx.model, &dir) {
                    return Err(Refusal::new(ErrorCode::Busy, format!("A change of {skill} isn't over yet.")));
                }
                if let Some(expected) = self.cmd.files
                    && expected != verified.hash
                {
                    return Err(Refusal::new(ErrorCode::Stale, format!("Files beside {skill} changed since you saw them. Review them again before trusting.")));
                }
                let entry = Trusted { hash: verified.hash, count: verified.count, bytes: verified.bytes, at: now };
                cx.model[Library].skill_trust.insert(skill.clone(), entry);
                let change = ledger::chosen_for_good(cx, LedgerKind::Skill, Line::cleaned("trusted"), Line::cleaned(&format!("skill:{skill}")));
                if cx.granted() {
                    ledger::chosen_item(cx, &skill_item(&skill), change)?;
                }
                notify_skill_changed(cx, &dir);
                Ok(SkillsTrusted { trusted: vec![skill], failed: vec![], proposal: None }.into())
            }
            ScannedTrust::All { valid, mut failed } => {
                let mut ready = Vec::new();
                for (skill, dir, verified) in valid {
                    if ledger::is_open(cx.model, &dir) {
                        failed.push((skill, "A change of this skill isn't over yet.".into()));
                        continue;
                    }
                    let already = cx.model[Library].skill_trust.get(&skill).is_some_and(|t| t.hash == verified.hash && t.count == verified.count);
                    if !already {
                        ready.push((skill, dir, verified));
                    }
                }
                if let Some(expected) = self.cmd.files {
                    let pairs: Vec<(SkillId, Sha256)> = ready.iter().map(|(s, _, v)| (s.clone(), v.hash)).collect();
                    if expected != batch_digest(&pairs) {
                        return Err(Refusal::new(ErrorCode::Stale, "Files beside skills changed since you saw them. Review them again before trusting."));
                    }
                }
                let mut trusted_ids = Vec::with_capacity(ready.len());
                for (skill, dir, verified) in ready {
                    cx.model[Library].skill_trust.insert(skill.clone(), Trusted { hash: verified.hash, count: verified.count, bytes: verified.bytes, at: now });
                    notify_skill_changed(cx, &dir);
                    trusted_ids.push(skill);
                }
                if !trusted_ids.is_empty() {
                    ledger::chosen_for_good(cx, LedgerKind::Skill, Line::cleaned("trusted"), Line::cleaned(&format!("{} skill(s)", trusted_ids.len())));
                }
                let failed = failed.into_iter().map(|(skill, why)| SkillProblem { skill, why: Line::cleaned(&why) }).collect();
                Ok(SkillsTrusted { trusted: trusted_ids, failed, proposal: None }.into())
            }
        }
    }
}

pub(super) fn check(model: &Model) {
    for (skill, trusted) in model[Library].skill_trust.iter() {
        assert!(!is_deckhands_own(skill), "Deckhand's own skill {skill} must not have stored trust");
        assert!(trusted.count > 0 && (trusted.count as usize) <= ASSETS_MAX_FILES, "trusted count out of bounds for {skill}: {}", trusted.count);
        assert!((trusted.bytes as usize) <= ASSETS_MAX_BYTES, "trusted bytes out of bounds for {skill}: {}", trusted.bytes);
    }
}

#[test]
fn batch_trust_returns_only_fixed_size_metadata() {
    use crate::engine::testing::{a_worker, disk::Disk};

    fn metadata_only<T>(_: &T) {
        assert!(!std::mem::needs_drop::<T>(), "the worker result must not own file buffers");
    }
    let disk = Disk::default();
    for name in ["one", "two"] {
        disk.put(format!("/w/{name}/SKILL.md"), format!("---\nname: {name}\ndescription: d\n---\n"));
        disk.put(format!("/w/{name}/data"), vec![0; ASSETS_MAX_BYTES]);
    }
    let root = Place::new("/w").unwrap();
    let work = ScanTrust { root: root.clone(), home: root, which: TrustWhich::All, current_trust: BTreeMap::new() };
    let ScannedTrust::All { valid, .. } = work.work(&mut a_worker(disk.files())).unwrap() else { unreachable!() };
    assert_eq!(valid.len(), 2);
    for (_, _, summary) in valid {
        assert_eq!(summary.bytes, ASSETS_MAX_BYTES as u64);
        metadata_only(&summary);
    }
}
