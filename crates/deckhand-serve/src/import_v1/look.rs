//! The read-only switch screen. Its answer is for exactly one inventory, folder and generation.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};

use deckhand_os::places::Folders;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::locks::{self, Id, LOCKS};
use super::read::{self, V1, workspace::TabKind};
use super::{Places, safe};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Identity {
    pub pid: i32,
    pub birth: u64,
    pub program: String,
    pub user: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Role {
    Window,
    Core {
        unit: bool,
    },
    Holder,
    Supervisor,
    CoreChild,
    HolderChild,
    KeeperChild,
    Job(String),
    Service(String),
    Mod,
    /// Only a match to a service or mod record may bring this one into the list.
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Process {
    pub who: Identity,
    pub role: Role,
    pub group: i32,
    /// For a possible writer without a known conversation hold every resume.
    pub conversation: Option<String>,
}

/// Supplied by the caller. Never enumerate this machine here. The list must include descendants,
/// orphaned keeper terminals and lock owners. Only verified Deckhand programs get Deckhand roles.
pub trait Processes {
    fn user(&self) -> u32;
    fn list(&mut self, folders: &Folders) -> io::Result<Vec<Process>>;
    fn busy(&mut self, file: &Path) -> io::Result<bool> {
        locks::busy(file)
    }
    fn answers(&mut self, socket: &Path) -> io::Result<bool>;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub folder: String,
    pub tabs: Vec<(String, Option<i64>)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct List {
    pub processes: Vec<Process>,
    pub busy: BTreeSet<PathBuf>,
    pub holders: BTreeSet<PathBuf>,
    pub sessions: Vec<Session>,
    pub handed_over: Vec<i64>,
    pub recoveries: BTreeSet<String>,
    #[serde(default)]
    pub intact_recoveries: BTreeMap<String, i64>,
    pub workspace_present: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub data: PathBuf,
    pub has_v1: bool,
    pub generation: u64,
    pub phase: Option<super::switch::Phase>,
    pub running: bool,
    pub list: List,
    pub unreadable: Vec<String>,
    pub unknown: Vec<String>,
    pub(super) roots: BTreeMap<PathBuf, Option<Id>>,
    pub(super) record: Option<String>,
}

pub(super) fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn record_bytes(root: &Path) -> io::Result<Option<Vec<u8>>> {
    let path = root.join("v2-switch.json");
    safe(&path);
    deckhand_files::read::read_own(&path, 16 << 20).map_err(io::Error::other)
}

fn clean(text: &str) -> String {
    text.split(['?', '#']).next().unwrap_or_default().into()
}

pub(super) fn names(dir: &Path) -> io::Result<Vec<PathBuf>> {
    safe(dir);
    let entries = match fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound && !dir.is_symlink() => return Ok(vec![]),
        result => result?,
    };
    let mut paths = vec![];
    for entry in entries {
        if paths.len() >= 100_000 {
            return Err(io::Error::other("too many entries to inspect"));
        }
        paths.push(entry?.path());
    }
    paths.sort();
    Ok(paths)
}

pub(super) fn holders(run: &Path, system: &mut impl Processes) -> io::Result<BTreeSet<PathBuf>> {
    let mut found = BTreeSet::new();
    for path in names(run)? {
        let name = path.file_name().unwrap().to_string_lossy();
        if name.starts_with("holder-") && name.ends_with(".sock") && path.symlink_metadata()?.file_type().is_socket() && system.answers(&path)? {
            found.insert(path);
        }
    }
    Ok(found)
}

pub(super) fn work_locks(data: &Path, system: &mut impl Processes) -> io::Result<BTreeSet<PathBuf>> {
    let mut busy = BTreeSet::new();
    for kind in ["jobs", "services"] {
        for path in names(&data.join(kind))? {
            safe(&path);
            if path.is_dir() && system.busy(&path.join("run.lock"))? {
                busy.insert(path.join("run.lock"));
            }
        }
    }
    Ok(busy)
}

/// Match against *only* the supplied inventory. Neither of these files authorizes a PID lookup.
pub(super) fn processes(place: &Places, stores: &read::stores::Stores, system: &mut impl Processes) -> io::Result<Vec<Process>> {
    let mut leaders = BTreeMap::new();
    if let Ok(services) = &stores.services {
        for service in &services.it.services {
            for p in [&service.instance, &service.previous].into_iter().flatten() {
                if p.pid > 1 && p.pid == p.pgid && p.start_time > 0 {
                    leaders.insert((p.pid, p.start_time as u64), Role::Service(service.id.clone()));
                }
            }
        }
    }
    let mods = place.folders.data.join("mod-execs");
    safe(&mods);
    if let Some(raw) = deckhand_files::read::read_own(&mods, 1 << 20).map_err(io::Error::other)? {
        for line in String::from_utf8(raw).map_err(io::Error::other)?.lines() {
            let (pid, birth) = line.split_once(' ').ok_or_else(|| io::Error::other("unreadable mod-execs"))?;
            leaders.insert((pid.parse().map_err(io::Error::other)?, birth.parse().map_err(io::Error::other)?), Role::Mod);
        }
    }
    let mut all = vec![];
    let mut seen = BTreeSet::new();
    for mut process in system.list(&place.folders)? {
        let who = &process.who;
        if process.role == Role::Other {
            let Some(role) = leaders.get(&(i64::from(who.pid), who.birth)) else { continue };
            if process.group != who.pid {
                return Err(io::Error::other("recorded leader is no longer first in its group"));
            }
            process.role = role.clone();
        }
        if who.user != system.user() || who.pid <= 1 || who.birth == 0 || who.program.is_empty() || !seen.insert(who.pid) {
            return Err(io::Error::other("cannot establish ownership of a running process"));
        }
        all.push(process);
    }
    all.sort();
    Ok(all)
}

pub(super) fn describe(v1: &V1, list: &mut List) {
    if let Ok(workspace) = &v1.workspace {
        list.workspace_present = true;
        let w = &workspace.it;
        let sessions = w.sessions.iter().map(|s| (&s.id, s.cwd.as_str(), &s.tabs));
        for (id, folder, tabs) in sessions.chain(w.atlas.iter().map(|a| (&a.id, "", &a.tabs))) {
            let tabs = tabs
                .tabs
                .iter()
                .map(|t| {
                    let label = match &t.kind {
                        TabKind::Agent { id, agent, .. } => format!("{agent:?}:{}", clean(id)),
                        TabKind::Shell { cwd, .. } => format!("shell:{}", clean(cwd)),
                        TabKind::Browser { url, .. } => format!("browser:{}", clean(url)),
                        TabKind::Editor { .. } => "editor".into(),
                        TabKind::Markdown { .. } => "markdown".into(),
                        TabKind::AtlasView { .. } => "atlas".into(),
                    };
                    (label, t.held)
                })
                .collect();
            list.sessions.push(Session { id: clean(id), folder: clean(folder), tabs });
        }
    }
    if let Ok(copies) = &v1.recovery {
        for entry in &copies.it {
            list.recoveries.insert(entry.name.clone());
            if let Ok(copy) = &entry.holds
                && copy.lost.is_empty()
            {
                list.intact_recoveries.insert(entry.name.clone(), copy.it.revision);
            }
        }
    }
}

/// No lock creation, no in-place database opens. Both paths and both runtime folders are explicit.
pub fn check(places: &[Places; 2], system: &mut impl Processes) -> io::Result<Report> {
    check_with_holder(places, system, &[])
}

/// At restart only the v2 holder's verified instance locks are ours. A shared runtime
/// folder belongs to the selected source, not independently to both data folders.
pub fn check_with_holder(places: &[Places; 2], system: &mut impl Processes, instances: &[fs::File]) -> io::Result<Report> {
    let roots = locks::folders(places)?;
    let inherited = locks::inherited(places, instances)?;
    let shared_run = places[0].folders.run == places[1].folders.run;
    let mut seen = BTreeSet::new();
    let mut candidates = vec![];
    let mut fallback = None;
    for place in places {
        let data = &place.folders.data;
        let Some(id) = roots[data] else { continue };
        if !seen.insert(id) {
            continue;
        }
        fallback.get_or_insert(data);
        let raw = record_bytes(data)?;
        let record = raw.as_deref().map(digest);
        let previous = raw.as_deref().map(serde_json::from_slice::<super::switch::Record>).transpose()?;
        let generation = previous.as_ref().map_or(0, |r| r.generation);
        let phase = previous.map(|r| r.phase);
        let mut list = List { busy: work_locks(data, system)?, ..List::default() };
        if !shared_run {
            list.holders = holders(&place.folders.run, system)?;
        }
        let mut has_lock = false;
        for name in LOCKS {
            let path = data.join(name);
            has_lock |= locks::id(&path)?.is_some();
            let ours = name == LOCKS[1] && inherited.values().any(|file| deckhand_os::lock::is_at(file, &path));
            if !ours && system.busy(&path)? {
                list.busy.insert(path);
            }
        }
        let mut stored = false;
        for name in ["workspace.json", "core", "jobs", "recovery", "memory-timelines.db", "ledger.json", "mods", "mod-execs"].iter().chain(read::stores::FILES) {
            let path = data.join(name);
            safe(&path);
            stored |= path.try_exists()? || path.is_symlink();
        }
        let v1 = read::read(place);
        list.processes = processes(place, &v1.stores, system)?;
        let running = !list.busy.is_empty() || !list.holders.is_empty() || !list.processes.is_empty();
        let has_v1 = stored || has_lock || running;
        if !has_v1 && record.is_none() {
            continue;
        }
        describe(&v1, &mut list);
        let mut unreadable: Vec<_> = v1.unread().iter().map(|lost| clean(&lost.what)).collect();
        let handover = data.join("handover.json");
        safe(&handover);
        match deckhand_files::read::read_own(&handover, 4 << 20) {
            Ok(None) => (),
            Ok(Some(raw)) => {
                let body = raw.splitn(2, |b| *b == b'\n').nth(1).unwrap_or_default();
                let parsed = serde_json::from_slice::<serde_json::Value>(body).ok();
                if let Some(terms) = parsed.as_ref().and_then(|p| p["terminals"].as_array()) {
                    list.handed_over.extend(terms.iter().filter_map(|t| t["term"].as_i64()));
                } else {
                    unreadable.push("handover.json".into());
                }
            }
            Err(_) => unreadable.push("handover.json".into()),
        }
        let mut unknown = v1.stores.left();
        if let Ok(workspace) = v1.workspace {
            unknown.extend(workspace.left);
        }
        let report = Report { data: data.clone(), has_v1, generation, phase, running, list, unreadable, unknown: unknown.iter().map(|key| clean(key)).collect(), roots: roots.clone(), record };
        candidates.push((stored || running || report.record.is_some(), report));
    }
    if roots != locks::folders(places)? {
        return Err(io::Error::other("data folders changed during inspection"));
    }
    // The switch itself can have created locks in an otherwise empty second folder.
    if candidates.len() == 2 && candidates.iter().any(|(_, r)| r.record.is_some()) {
        candidates.retain(|(used, _)| *used);
    }
    let mut report = match candidates.len() {
        0 => Report {
            data: fallback.unwrap_or(&places[0].folders.data).clone(),
            has_v1: false,
            generation: 0,
            phase: None,
            running: false,
            list: List::default(),
            unreadable: vec![],
            unknown: vec![],
            roots,
            record: None,
        },
        1 => candidates.pop().unwrap().1,
        _ => return Err(io::Error::other(format!("v1 data in both {} and {}", candidates[0].1.data.display(), candidates[1].1.data.display()))),
    };
    if shared_run {
        report.list.holders = holders(&places[0].folders.run, system)?;
        report.running |= !report.list.holders.is_empty();
        report.has_v1 |= report.running;
    }
    Ok(report)
}
