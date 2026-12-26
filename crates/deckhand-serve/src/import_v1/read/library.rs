//! What isn't one file of JSON: skills, plugins, services as they are on the disk, what was adopted, Antigravity's accounts and a few
//! lists. **And what nobody here reads** ([`others`]).
//!
//! v1's approvals are of bytes, so each is held against what is there now. One that is missing, damaged or of other bytes is none.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use deckhand_files::credentials::{is_secret_folder, is_secret_in_package};
use deckhand_files::parsers::frontmatter::{self, BlankFirst, Split};
use deckhand_files::parsers::toml;
use deckhand_files::read::{Links, Of, ReadError};
use deckhand_files::tree::{self, TreeError, TreeLimits, Why};

use super::fields::{At, Stored, Told, parse, stored, words};
use super::ledger::hash;
use super::stores::{self, Stores};
use super::{Entry, Folder, Found, Kind, Lost, MIB, Not, Unread, bytes, each_folder, each_own, folder_names, here, in_folder, is_real, json_at, own};

const KIND: Kind = Kind { links: Links::Refuse, most: 2 * MIB, version: ("", None) };

/// What of the data folder is read, here and in the other modules: each of these and all below it, and the files of [`stores::FILES`].
const READ: &[&str] = &[
    "workspace.json",
    "workspace.json.bad-*",
    "workspace.json.bak-*",
    "recovery/*.djr",
    "jobs/*/state.json",
    "jobs/*/runs",
    "memory-timelines.db*",
    "ledger.json",
    "antigravity/accounts.json",
    "services/*/service.toml",
    "mods/*/*",
    "adoption-backups/*/manifest.json",
    "metrics/codex-skill-seen.txt",
    "metrics/skill-usage.jsonl",
    "metrics/curator-job-*",
    "metrics/nap-drainer-job-seeded",
];

#[derive(Clone, Debug, PartialEq)]
pub struct Library {
    pub skills: Found<Folder<Skill>>,
    pub plugins: Found<Vec<Entry<Defined>>>,
    pub services: Found<Vec<Entry<Defined>>>,
    pub adoptions: Found<Vec<Entry<Adoption>>>,
    pub skill_uses: Found<Vec<SkillUse>>,
    /// The conversation and the skill of each use that v1 has counted already.
    pub skill_uses_seen: Found<Vec<(String, String)>>,
    /// The marks that say that Deckhand made or ended a job of its own, so that it doesn't do it again.
    pub done_once: Found<Vec<String>>,
    pub antigravity: Found<Accounts>,
    /// What else is in the data folder, with its size. Nobody has opened any of it: there are secrets among it.
    pub others: Found<Vec<(String, u64)>>,
}

/// `skills`: the folder, if anybody can tell where it is. `stores`: v1's approvals are there.
pub fn read(data: &Path, skills: Result<PathBuf, Not>, stores: &Stores) -> Library {
    Library {
        skills: skills.and_then(|folder| self::skills(&folder, stores)),
        plugins: plugins(&data.join("mods"), stores),
        services: services(&data.join("services"), stores),
        adoptions: each_folder(&data.join("adoption-backups"), adoption),
        skill_uses: lines(&data.join("metrics/skill-usage.jsonl"), |line, at| SkillUse::stored(parse(line).map_err(|why| at.lose(why)).ok()?, at)),
        skill_uses_seen: lines(&data.join("metrics/codex-skill-seen.txt"), |line, at| {
            // (two lines that have grown together aren't one of either)
            let is_id = |of: &str| !of.is_empty() && of.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_.:".contains(&byte));
            let seen = std::str::from_utf8(line).ok().and_then(|line| line.strip_suffix('\n')?.split_once('\t')).filter(|(of, skill)| is_id(of) && is_skill(skill));
            seen.map(|(of, skill)| (of.into(), skill.into())).or_else(|| (at.lose("it isn't a conversation and a skill"), None).1)
        }),
        done_once: here(|at| Ok(folder_names(&data.join("metrics"), at)?.into_iter().filter(|name| reaches("curator-job-*", name).or(reaches("nap-drainer-job-seeded", name)).is_some()).collect())),
        antigravity: accounts(&data.join("antigravity")),
        others: here(|at| {
            let mut found = vec![];
            others(data, "", at, &mut found).map(|()| found)
        }),
    }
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

// ---- what the user approved

/// `<main folder>/skills/<name>/`. v2 uses it where it is, and reads there what else its `SKILL.md` says.
#[derive(Clone, Debug, PartialEq)]
pub struct Skill {
    /// As its file says. For a draft see [`stores::SkillUses::graduated_version`], too.
    pub status: Told<Status>,
    pub version: i64,
    /// Whether the user trusted its other files, just as they are now. `None`: it has no others.
    pub is_trusted: Option<bool>,
}

words! {
    enum Status { Draft = "draft", Active = "active", Stale = "stale", Archived = "archived", }
}

/// A plugin or a service: its `mod.toml` or `service.toml` as it is now.
#[derive(Clone, Debug, PartialEq)]
pub struct Defined {
    pub toml: String,
    /// Whether the user approved it, and all that belongs to it, just as it is now. Else v1 didn't start it.
    pub is_approved: bool,
}

fn is_skill(name: &str) -> bool {
    !name.is_empty() && !name.starts_with(['-', '_']) && name.bytes().all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_'))
}

fn skills(folder: &Path, stores: &Stores) -> Found<Folder<Skill>> {
    in_folder(folder, each_own(folder, is_skill, |folder, at| skill(folder, stores, at)))
}

fn skill(folder: &Path, stores: &Stores, at: &mut At) -> Result<Skill, Not> {
    own(folder)?;
    // (macOS's own files don't count)
    let is_counted = |path: &str| !path.eq_ignore_ascii_case("SKILL.md") && !path.split('/').any(|name| name == ".DS_Store" || name == ".localized" || name.starts_with("._"));
    let others = files(folder, Of::Copy, is_counted);
    let text = String::from_utf8(bytes(&folder.join("SKILL.md"), Links::Refuse, 2 * MIB)?).unwrap_or_default();
    let Split::Closed { front, .. } = frontmatter::split(&text, BlankFirst::Block) else {
        return Err(Not::Readable("its SKILL.md isn't text with a frontmatter".into()));
    };
    // (v1 takes the last one, and an indented line is part of another value)
    let word = |key: &str| {
        let mut values = front.lines().filter(|line| !line.starts_with([' ', '\t', '#', '-'])).filter_map(|line| line.split_once(':')).filter(|(name, _)| name.trim_end().eq_ignore_ascii_case(key));
        values.next_back().map(|(_, value)| frontmatter::unquote(value.trim()).to_lowercase())
    };
    let status = word("status").map_or(Told(Some(Status::Active)), |word| at.within("status", |at| Told(Status::stored(word.into(), at))));
    let version = word("version").map(|word| word.trim_start_matches("v:").parse().ok().filter(|version| *version > 0));
    let version = version.unwrap_or(Some(1)).unwrap_or_else(|| (at.within("version", |at| at.lose("it is no number")), 1).1);
    let is_trusted = match others {
        Ok(files) if files.is_empty() => None,
        Ok(files) => {
            let list: String = files.iter().map(|(path, (is_executable, bytes))| format!("{path}\0{}\0{}\n", u8::from(*is_executable), hash(bytes))).collect();
            let trusted = stores.skill_files_trusted.as_ref().ok().and_then(|here| here.it.get(folder.file_name()?.to_str()?));
            Some(trusted.is_some_and(|trusted| trusted.manifest_sha256 == Told(Some(hash(list)))))
        }
        Err(why) => {
            at.lose(format_args!("what else is in its folder can't be trusted: {why}"));
            Some(false)
        }
    };
    Ok(Skill { status, version, is_trusted })
}

fn plugins(folder: &Path, stores: &Stores) -> Found<Vec<Entry<Defined>>> {
    each_folder(folder, |folder, at| {
        let mut files =
            files(folder, Of::Deckhand, |path| ["mod.toml", "worker/main.js"].contains(&path) || path.starts_with("ui/") && path.ends_with(".js") && !path.contains("/.")).map_err(Not::Readable)?;
        let mut take = |path: &str| files.remove(path).map(|(_, bytes)| bytes);
        let (toml, worker) = (take("mod.toml").unwrap_or_default(), take("worker/main.js").unwrap_or_default());
        let mut all = b"deckhand-mod-v1\0".to_vec();
        let mut add = |before: &str, bytes: &[u8]| {
            all.extend(format!("{before}{}:", bytes.len()).bytes());
            all.extend(bytes);
        };
        add("", &toml);
        add("\0", b"");
        if !worker.is_empty() {
            add("\0worker\0", &worker);
        }
        for (number, (path, (_, script))) in files.iter().enumerate() {
            add(if number == 0 { "\0ui\0" } else { "" }, &path.as_bytes()["ui/".len()..]);
            add("", script);
        }
        let approved = stores.plugins.as_ref().ok().and_then(|here| here.it.mods.get(folder.file_name()?.to_str()?));
        let is_approved = approved.is_some_and(|plugin| plugin.approved_hash == Told(Some(hash(all))));
        defined(toml, is_approved, at)
    })
}

/// What was approved is in v1's list, which has only those whose hash is right.
fn services(folder: &Path, stores: &Stores) -> Found<Vec<Entry<Defined>>> {
    each_folder(folder, |folder, at| {
        let toml = bytes(&folder.join("service.toml"), Links::Refuse, 2 * MIB)?;
        let id = format!("u/{}", folder.file_name().unwrap_or_default().display());
        let is_approved = stores.services.iter().flat_map(|here| &here.it.services).any(|service| service.id == id && service.toml.as_bytes() == toml);
        defined(toml, is_approved, at)
    })
}

fn defined(toml: Vec<u8>, is_approved: bool, at: &mut At) -> Result<Defined, Not> {
    let toml = String::from_utf8(toml).ok().filter(|toml| !toml.is_empty()).ok_or_else(|| Not::Readable("it isn't there, or is no text".into()))?;
    if toml::parse(&toml).is_err() {
        at.lose("it isn't TOML");
    }
    Ok(Defined { toml, is_approved })
}

/// Those of a folder that are wanted, with whether they can be run. Nothing in it may be a link, and none of them a sign-in or a key.
fn files(folder: &Path, of: Of, is_wanted: impl Fn(&str) -> bool) -> Result<BTreeMap<String, (bool, Vec<u8>)>, String> {
    const LIMITS: TreeLimits = TreeLimits { entries: 10_000, depth: 16, file_bytes: 64 << 20, bytes: 256 << 20 };
    assert!(!is_real(folder), "a build for tests may read nothing of the user who runs it");
    let mut files = BTreeMap::new();
    let read = tree::walk(folder, LIMITS, of, |path, mut file| {
        let refuse = |why| TreeError { path: path.into(), why: Why::Read(why) };
        if is_wanted(path) {
            let (folders, name) = path.rsplit_once('/').unwrap_or(("", path));
            if is_secret_in_package(name) || folders.split('/').any(is_secret_folder) {
                return Err(refuse(ReadError::Credential));
            }
            files.insert(path.to_owned(), (file.stamp().mode & 0o111 != 0, file.read_unchanged(4 * MIB).map_err(refuse)?));
        }
        Ok(())
    });
    read.map(|()| files).map_err(|why| why.to_string())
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
        /// What there is to give back: its place in the entry's own folder.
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

fn adoption(folder: &Path, at: &mut At) -> Result<Adoption, Not> {
    let mut it: Adoption = json_at(&folder.join("manifest.json"), KIND, at)?;
    if it.id.is_empty() {
        return Err(Not::Readable("it has no id".into()));
    }
    let is_inside = Path::new(&it.backup_rel).components().all(|part| matches!(part, Component::Normal(_)));
    if !is_inside || it.archived == Told(Some(true)) && it.restored != Told(Some(true)) && (it.backup_rel.is_empty() || folder.join(&it.backup_rel).symlink_metadata().is_err()) {
        at.within("backup_rel", |at| at.lose("nothing is there to give back"));
        it.backup_rel.clear();
    }
    Ok(it)
}

/// One line each, with its end.
fn lines<T>(file: &Path, one: impl Fn(&[u8], &mut At) -> Option<T>) -> Found<Vec<T>> {
    here(|at| {
        let text = bytes(file, Links::Refuse, 64 * MIB)?;
        let lines = text.split_inclusive(|byte| *byte == b'\n').enumerate().filter(|(_, line)| !line.trim_ascii().is_empty());
        Ok(lines.filter_map(|(number, line)| at.within(format_args!("line {}", number + 1), |at| one(line, at))).collect())
    })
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
        /// Its folder. (v1's file says only one that isn't among its own profiles.)
        dir: Option<Told<String>>,
        /// `None`: nothing was chosen, and v1 allows then what this agent asks for.
        approvals: Option<Told<Approvals>>,
    }
}

/// Those in the file, the one that is always there, and the profiles that the file doesn't name: v1 shows them, too.
pub(super) fn accounts(folder: &Path) -> Found<Accounts> {
    here(|at| {
        let profiles = folder.join("profiles");
        let named = json_at::<Accounts>(&folder.join("accounts.json"), Kind { links: Links::Follow, ..KIND }, at);
        let found = each_folder(&profiles, |_, _| Ok(()));
        let is_name = |name: &str| !name.is_empty() && !name.starts_with('-') && name.bytes().all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-'));
        let mut it = match (named, &found) {
            (Err(Not::Missing), Err(Not::Missing)) => return Err(Not::Missing),
            (Err(Not::Missing), _) => Accounts::default(),
            (named, _) => named?,
        };
        let (mut names, count) = (BTreeSet::new(), it.accounts.len());
        it.accounts.retain(|account| is_name(&account.name) && names.insert(account.name.clone()));
        if it.accounts.len() < count {
            at.within("accounts", |at| at.lose("one has no name, or another one's"));
        }
        let is_whole = at.lost.is_empty();
        let own = |name: &str| profiles.join(name).to_string_lossy().into_owned();
        let found = match found {
            Err(Not::Missing) => vec![],
            found => found?.it.into_iter().map(|profile| profile.name).filter(|name| is_name(name) && !it.removed.contains(&own(name))).collect(),
        };
        for name in ["default".to_owned()].into_iter().chain(found).filter(|name| !names.contains(name)) {
            // (one that can't be read could have been this one, and could have said that it has to ask)
            it.accounts.push(Account { name, approvals: (!is_whole).then_some(Told(None)), ..Account::default() });
        }
        for account in &mut it.accounts {
            let dir = account.dir.get_or_insert_with(|| Told(Some(own(&account.name))));
            if dir.0.as_ref().is_some_and(|dir| !Path::new(dir).is_absolute()) {
                at.within("accounts", |at| at.lose("the folder of one has no full path"));
                dir.0 = None;
            }
        }
        Ok(it)
    })
}

// ---- the rest

/// What is in `folder` of the data folder and isn't read, or not all of it. What nobody reads any part of is one entry.
fn others(data: &Path, folder: &str, at: &mut At, to: &mut Vec<(String, u64)>) -> Result<(), Not> {
    for name in folder_names(&data.join(folder), at)? {
        let path = if folder.is_empty() { name } else { format!("{folder}/{name}") };
        let below = match READ.iter().chain(stores::FILES).filter_map(|known| reaches(known, &path)).max() {
            Some(true) => Ok(()),
            Some(false) if data.join(&path).symlink_metadata().is_ok_and(|about| about.is_dir()) => others(data, &path, at, to),
            _ => size(&data.join(&path)).map(|size| to.push((path.clone(), size))),
        };
        if below.is_err() {
            at.within(&path, |at| at.lose("nobody can tell what is in it"));
        }
    }
    Ok(())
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

/// Of all that is in it. A link is only itself.
fn size(path: &Path) -> Result<u64, Not> {
    let about = path.symlink_metadata()?;
    if !about.is_dir() {
        return Ok(about.len());
    }
    folder_names(path, &mut At::default())?.iter().map(|name| size(&path.join(name))).sum()
}

impl Unread for Skill {}
impl Unread for Defined {}
impl Unread for Adoption {}
impl Unread for Accounts {}
impl<T> Unread for Vec<(String, T)> {}
impl Unread for Vec<SkillUse> {}
