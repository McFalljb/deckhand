//! What isn't one file of JSON: skills, plugins, services as they are on the disk, what was adopted, Antigravity's accounts and a few
//! lists. **And what nobody here reads** ([`others`]).
//!
//! **Nothing that v1 approved counts here; each item asks once more** (plan §4.3).

use std::collections::BTreeSet;
use std::iter::once;
use std::path::{Component, Path, PathBuf};

use deckhand_files::parsers::frontmatter::{self, BlankFirst, Split};
use deckhand_files::parsers::toml;
use deckhand_files::read::Links;

use super::fields::{At, Stored, Told, parse, stored, words};
use super::ledger::hash;
use super::stores::{self, SkillUses, Stores};
use super::{
    DirEvidence, Entry, FileEvidence, Folder, Found, Kind, Lost, MIB, Not, Unread, bytes, each_folder, each_own, folder_names, here, in_folder, json_at, json_at_with_evidence, lines, own,
    probe_profiles, workspace,
};

const KIND: Kind = Kind { links: Links::Refuse, most: 2 * MIB, version: ("", None) };

/// What of the data folder isn't among [`others`]: each of these and all below it, the files of [`stores::FILES`], [`DONE_ONCE`] and the workspaces
/// that were set aside. (Below `mods/<id>/` and `jobs/<id>/runs/` not all is read, but it all counts as known: the first is copied whole, the
/// second is used where it is.)
const READ: &[&str] = &[
    "workspace.json",
    "recovery/*.djr",
    "jobs/*/state.json",
    "jobs/*/runs",
    "memory-timelines.db",
    "memory-timelines.db-wal",
    "memory-timelines.db-journal",
    "ledger.json",
    "antigravity/accounts.json",
    "services/*/service.toml",
    "mods/*/*",
    "adoption-backups/*/manifest.json",
    "metrics/codex-skill-seen.txt",
    "metrics/skill-usage.jsonl",
];
/// The marks that say that Deckhand made or ended a job of its own, so that it doesn't do it again.
const DONE_ONCE: [&str; 3] = ["curator-job-seeded", "curator-job-retired", "nap-drainer-job-seeded"];

#[derive(Clone, Debug, PartialEq)]
pub struct Library {
    pub skills: Found<Folder<Skill>>,
    /// The `mod.toml` or `service.toml` of each, as it is now.
    pub plugins: Found<Vec<Entry<String>>>,
    pub services: Found<Vec<Entry<String>>>,
    pub adoptions: Found<Vec<Entry<Adoption>>>,
    pub skill_uses: Found<Vec<SkillUse>>,
    /// The conversation and the skill of each use that v1 has counted already.
    pub skill_uses_seen: Found<Vec<(String, String)>>,
    /// Which of [`DONE_ONCE`] are there.
    pub done_once: Found<Vec<String>>,
    pub antigravity: Found<Accounts>,
    /// What else is in the data folder, for the user to see what stays there. Nobody has opened any of it: there are secrets among it.
    pub others: Found<Vec<String>>,
}

/// `skills`: the folder, if anybody can tell where it is. `stores`: they say which drafts v1 had made active.
pub fn read(data: &Path, skills: Result<PathBuf, Not>, stores: &Stores) -> Library {
    read_with_evidence(data, skills, stores).0
}

pub(super) fn read_with_evidence(data: &Path, skills: Result<PathBuf, Not>, stores: &Stores) -> (Library, FileEvidence, DirEvidence) {
    let (antigravity, accounts_ev, profiles_ev) = accounts_with_evidence(&data.join("antigravity"));
    let (skill_uses, skill_uses_seen) = activity(data);
    let library = Library {
        skills: skills.and_then(|folder| self::skills(&folder, stores)),
        plugins: defined(&data.join("mods"), "mod.toml"),
        services: defined(&data.join("services"), "service.toml"),
        adoptions: adoptions(data),
        skill_uses,
        skill_uses_seen,
        done_once: markers(data),
        antigravity,
        others: here(|at| others(data, "", at)),
    };
    (library, accounts_ev, profiles_ev)
}

type SkillActivity = (Found<Vec<SkillUse>>, Found<Vec<(String, String)>>);
pub(super) fn activity(data: &Path) -> SkillActivity {
    (
        here(|at| lines(&data.join("metrics/skill-usage.jsonl"), 64 * MIB, at, |_, line, at| SkillUse::stored(parse(line.as_bytes()).map_err(|why| at.lose(why)).ok()?, at))),
        here(|at| {
            lines(&data.join("metrics/codex-skill-seen.txt"), 64 * MIB, at, |_, line, at| {
                // (two lines that have grown together aren't one of either)
                let is_id = |of: &str| !of.is_empty() && of.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_.:".contains(&byte));
                let seen = line.strip_suffix('\n').and_then(|line| line.split_once('\t')).filter(|(of, skill)| is_id(of) && is_skill(skill));
                seen.map(|(of, skill)| (of.into(), skill.into())).or_else(|| (at.lose("it isn't a conversation and a skill"), None).1)
            })
        }),
    )
}

pub(super) fn markers(data: &Path) -> Found<Vec<String>> {
    here(|at| {
        let mut is_done = |name: &&str| match bytes(&data.join("metrics").join(name), Links::Refuse, MIB) {
            Err(Not::Missing) => false,
            Err(_) => (at.within(name, |at| at.lose("nobody can tell whether v1 wrote it")), false).1,
            Ok(_) => true,
        };
        Ok(DONE_ONCE.into_iter().filter(|name| is_done(name)).map(Into::into).collect())
    })
}

impl Library {
    pub fn unread(&self, to: &mut Vec<Lost>) {
        self.skills.unread("the folder of skills", to);
        self.plugins.unread("mods/*/mod.toml", to);
        self.services.unread("services/*/service.toml", to);
        self.adoptions.unread("adoption-backups/*/manifest.json", to);
        self.skill_uses.unread("metrics/skill-usage.jsonl", to);
        self.skill_uses_seen.unread("metrics/codex-skill-seen.txt", to);
        self.done_once.unread("metrics", to);
        self.antigravity.unread("antigravity/accounts.json", to);
        self.others.unread("the data folder", to);
    }
}

// ---- skills, plugins, services

/// `<main folder>/skills/<name>/`. v2 uses it where it is, and reads there what else its `SKILL.md` says.
#[derive(Clone, Debug, PartialEq)]
pub struct Skill {
    /// What it is to v1. **Its file can still say `draft`:** v1 made one active that had been used often enough, and left the file as it was.
    pub status: Told<Status>,
    pub version: i64,
}

words! {
    enum Status { Draft = "draft", Active = "active", Stale = "stale", Archived = "archived", }
}

fn is_skill(name: &str) -> bool {
    !name.is_empty() && !name.starts_with(['-', '_']) && name.bytes().all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_'))
}

pub(super) fn skills(folder: &Path, stores: &Stores) -> Found<Folder<Skill>> {
    let uses = |folder: &Path| stores.skill_uses.as_ref().ok()?.it.get(folder.file_name()?.to_str()?);
    in_folder(folder, each_own(folder, is_skill, |folder, at| skill(folder, uses(folder), at)))
}

fn skill(folder: &Path, uses: Option<&SkillUses>, at: &mut At) -> Result<Skill, Not> {
    own(folder)?;
    let text = String::from_utf8(bytes(&folder.join("SKILL.md"), Links::Refuse, 2 * MIB)?).unwrap_or_default();
    let Split::Closed { front, .. } = frontmatter::split(&text, BlankFirst::Block) else {
        return Err(Not::Readable("its SKILL.md isn't text with a frontmatter".into()));
    };
    // (v1 takes the last one, and an indented line is part of another value)
    let word = |key: &str| {
        let mut values = front.lines().filter(|line| !line.starts_with([' ', '\t', '#', '-'])).filter_map(|line| line.split_once(':')).filter(|(name, _)| name.trim_end().eq_ignore_ascii_case(key));
        values.next_back().map(|(_, value)| frontmatter::unquote(value.trim()).to_lowercase())
    };
    let mut status = word("status").map_or(Told(Some(Status::Active)), |word| at.within("status", |at| Told(Status::stored(word.into(), at))));
    let version = word("version").map(|word| word.trim_start_matches("v:").parse().ok().filter(|version| *version > 0));
    let version = version.unwrap_or(Some(1)).unwrap_or_else(|| (at.within("version", |at| at.lose("it is no number")), 1).1);
    // (v1's own name for these very bytes: with others, or as another version, it is a draft again)
    let file = || hash([b"deckhand-ledger-file-v1\0", &(text.len() as u64).to_le_bytes()[..], text.as_bytes()].concat());
    if status == Told(Some(Status::Draft)) && uses.is_some_and(|uses| [uses.graduated_version, uses.last_version] == [version; 2] && uses.draft_hash == file()) {
        status = Told(Some(Status::Active));
    }
    Ok(Skill { status, version })
}

/// This file of each folder in one. (v1 follows no link to any of them.)
fn defined(folder: &Path, file: &str) -> Found<Vec<Entry<String>>> {
    own(folder)?;
    each_folder(folder, |folder, at| {
        own(folder)?;
        let toml = bytes(&folder.join(file), Links::Refuse, 2 * MIB).map_err(|why| if why == Not::Missing { Not::Readable("it isn't there".into()) } else { why })?;
        let toml = String::from_utf8(toml).map_err(|_| Not::Readable("it is no text".into()))?;
        if toml.is_empty() || toml::parse(&toml).is_err() {
            at.lose("it isn't TOML");
        }
        Ok(toml)
    })
}

// ---- what was adopted, what was used

stored! {
    /// What v1 took over from an agent's own folder, or removed. By this it can be given back.
    struct Adoption {
        id: String,
        kind: String,
        harness: String,
        account: String,
        source_path: String,
        dest_path: String,
        archived: Told<bool>,
        /// Where in the entry's own folder there is something to give back. (Nobody here has looked. A link that was removed has only its line below.)
        backup_rel: String,
        ts: i64,
        restored: Told<bool>,
        restored_ts: i64,
        removed_symlinks: Vec<RemovedLink>,
    }
    struct RemovedLink {
        link_path: String,
        target: String,
    }
    struct SkillUse {
        ts: String,
        skill: String,
        version: i64,
        trigger: String,
        harness: String,
        cost_delta_usd: f64,
    }
}

pub(super) fn adoptions(data: &Path) -> Found<Vec<Entry<Adoption>>> {
    each_folder(&data.join("adoption-backups"), adoption)
}
fn adoption(folder: &Path, at: &mut At) -> Result<Adoption, Not> {
    let mut it: Adoption = json_at(&folder.join("manifest.json"), KIND, at)?;
    if it.id.is_empty() {
        return Err(Not::Readable("it has no id".into()));
    }
    if !Path::new(&it.backup_rel).components().all(|part| matches!(part, Component::Normal(_))) {
        at.within("backup_rel", |at| at.lose("it leads out of the entry's own folder"));
        it.backup_rel.clear();
    }
    Ok(it)
}

// ---- Antigravity's accounts

words! {
    enum Approvals { Allow = "allow", Ask = "ask", }
}

stored! {
    /// (the other agents' accounts are in the workspace, and v2 reads this file, too: how each signs in stays in it)
    struct Accounts {
        accounts: Vec<Account>,
        /// Empty: the one called `default`.
        default: String = "defaultAccount",
        /// Folders that the user removed from the list.
        removed: Vec<String> = "removedDirs",
    }
    struct Account {
        name: String,
        label: String,
        method: String,
        /// Its folder, the whole path. (v1's file says only one that isn't among its own profiles.)
        dir: Option<Told<String>>,
        /// `None`: nothing was chosen, and v1 allows then what this agent asks for.
        approvals: Option<Told<Approvals>>,
    }
}

const GOOGLE: &str = "oauth-personal";

/// The one that is always there, those in the file, and the profiles that the file doesn't name: v1 shows them, too.
#[cfg(test)]
pub(super) fn accounts(folder: &Path) -> Found<Accounts> {
    accounts_with_evidence(folder).0
}

pub(super) fn accounts_with_evidence(folder: &Path) -> (Found<Accounts>, FileEvidence, DirEvidence) {
    let mut accounts_ev = FileEvidence::Missing;
    let profiles = folder.join("profiles");
    let profiles_before = probe_profiles(&profiles);
    let mut profiles_ev = profiles_before.clone();
    let res = here(|at| {
        let (named, ev) = json_at_with_evidence::<Accounts>(&folder.join("accounts.json"), Kind { links: Links::Follow, ..KIND }, at);
        accounts_ev = ev;
        let found = each_folder(&profiles, |_, _| Ok(()));
        let profiles_after = probe_profiles(&profiles);
        if profiles_after != profiles_before {
            profiles_ev = DirEvidence::Unreadable { entry: None };
            return Err(Not::Unchanged);
        }
        let is_name = |name: &str| (1..=32).contains(&name.len()) && !name.starts_with('-') && name.bytes().all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-'));
        let mut it = match (named, &found) {
            (Err(Not::Missing), Err(Not::Missing)) => return Err(Not::Missing),
            (Err(Not::Missing), _) => Accounts::default(),
            (named, _) => named?,
        };
        let mut names = BTreeSet::new();
        at.retain("accounts", &mut it.accounts, "v1 can't use it, or an earlier one has its name", |it| {
            let can_be = is_name(&it.name) && [GOOGLE, "oauth-business", "gemini-api-key", "agent-platform"].contains(&&*it.method);
            can_be && it.dir.as_ref().is_none_or(|Told(dir)| dir.as_ref().is_some_and(|dir| dir.starts_with('/'))) && names.insert(it.name.clone())
        });
        let is_whole = at.lost.is_empty();
        let own = |name: &str| profiles.join(name).to_string_lossy().into_owned();
        let found = match found {
            Err(Not::Missing) => vec![],
            found => found?.it.into_iter().map(|profile| profile.name).filter(|name| is_name(name) && !it.removed.contains(&own(name))).collect(),
        };
        for name in once("default".to_owned()).chain(found).filter(|name| !names.contains(name)) {
            // (one that can't be read could have been this one, and could have said that it has to ask)
            it.accounts.push(Account { name, method: GOOGLE.into(), approvals: (!is_whole).then_some(Told(None)), ..Account::default() });
        }
        for account in it.accounts.iter_mut().filter(|account| account.dir.is_none() || account.name == "default") {
            account.dir = Some(Told(Some(own(&account.name))));
        }
        it.accounts.sort_by_key(|account| account.name != "default");
        Ok(it)
    });
    (res, accounts_ev, profiles_ev)
}

// ---- the rest

/// What is in `folder` of the data folder and isn't read, or not all of it. What nobody reads any part of is one entry.
fn others(data: &Path, folder: &str, at: &mut At) -> Result<Vec<String>, Not> {
    let mut found = vec![];
    for name in folder_names(&data.join(folder), at)? {
        let path = if folder.is_empty() { name } else { format!("{folder}/{name}") };
        match READ.iter().chain(stores::FILES).filter_map(|known| reaches(known, &path)).max() {
            _ if workspace::aside_at(&path).is_some() || path.strip_prefix("metrics/").is_some_and(|name| DONE_ONCE.contains(&name)) => {}
            Some(true) => {}
            Some(false) if data.join(&path).symlink_metadata().is_ok_and(|about| about.is_dir()) => {
                found.extend(others(data, &path, at).unwrap_or_else(|_| (at.within(&path, |at| at.lose("nobody can tell what is in it")), vec![]).1));
            }
            _ => found.push(path),
        }
    }
    Ok(found)
}

/// Whether `path` is `known` or below it, or else leads to it. `None`: neither.
fn reaches(known: &str, path: &str) -> Option<bool> {
    let mut known = known.split('/');
    for part in path.split('/') {
        let Some(known) = known.next() else { return Some(true) };
        if known != part && !known.split_once('*').is_some_and(|(start, end)| part.len() >= start.len() + end.len() && part.starts_with(start) && part.ends_with(end)) {
            return None;
        }
    }
    Some(known.next().is_none())
}

impl Unread for Skill {}
impl Unread for String {}
impl Unread for Adoption {}
impl Unread for Accounts {}
impl Unread for Vec<(String, String)> {}
impl Unread for Vec<SkillUse> {}
