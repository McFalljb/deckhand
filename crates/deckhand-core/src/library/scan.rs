//! What is in the library's folders, as workers read them.
//!
//! **No turn waits for a disk.** A folder is read by a worker, each [`Root`] by one of its own, and only if somebody looks at what is in it, asks
//! for it, or needs it for a start. Until that worker is back, everybody has what was known before, and hears that it is being read again.
//!
//! **What a worker brings counts only if it can't be older than what is known:** it was sent since the root leads where it does
//! (`since`), and nobody has said since that something changed there (`changed`). Else it is dropped, and the root is read again.
//!
//! **What couldn't be read isn't gone.** Only what a whole look didn't see is. Of all else the last that was read stays, with the reason why it
//! may be old (`unread`), and then nobody is started with it.

use std::{cell::Cell, collections::BTreeMap, sync::Arc, time::Duration};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::{desk::Done, library::NativeKind},
    error::{ErrorCode, Refusal},
    id::{ChangeId, ProjectId},
    text::{HarnessId, Sha256, Wall},
    view::ViewName,
};
use sha2::Digest as _;

use super::{Folders, Library, News, ROLES, head, list};
use crate::{
    engine::{
        Cx, Now, Outcome, Step, Unasked, UnitNo,
        io::{
            Effect, Outside, Pool, Work,
            files::{self, Files, Inside, Kind, Last, Listed, Reach},
        },
        on,
    },
    ledger,
    model::{
        Model,
        place::{Place, Words},
    },
    workspace::{self, Mains},
};

/// What one worker reads.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Root {
    /// The user's skills.
    Skills,
    /// The user's profiles.
    Instructions,
    /// What a project says for itself, by what stands for it: its profiles. (A skill of a project's is one of the user's that names it. What a
    /// repository brings along is never one by itself.)
    Project(Place),
    /// What a harness keeps itself, for one of its accounts, by the folder of that.
    Own(HarnessId, Option<Place>),
}
/// Where that is.
#[derive(Debug, Clone, Default, PartialEq)]
struct Places {
    /// If this isn't there, nobody can tell what is in it. What is below it is read through no link.
    base: Option<Place>,
    skills: Vec<Place>,
    profiles: Vec<Place>,
}
impl Places {
    /// `None`: there is no such root any more.
    fn of(model: &Model, root: &Root) -> Option<Self> {
        let folders = model[Library].folders.get(&());
        Some(match root {
            Root::Skills => folders?.skills.as_ref().map(|all| Self { base: all.folder(), skills: vec![all.clone()], profiles: vec![] })?,
            Root::Instructions => folders?.instructions.as_ref().map(|all| Self { base: all.folder(), skills: vec![], profiles: all.inside("agents").into_iter().collect() })?,
            Root::Project(main) => Self { base: Some(main.clone()), skills: vec![], profiles: main.inside(".deckhand/agents").into_iter().collect() },
            Root::Own(harness, account) => {
                let own = folders?.own.iter().find(|own| own.is_of(harness, account.as_ref()))?;
                Self { base: None, skills: own.discovered_skills().cloned().collect(), profiles: own.profiles.clone() }
            }
        })
    }
    /// Whether what changed right in this folder can be something of these.
    fn hears_of(&self, folder: &Place) -> bool {
        // (one on the way there can have come or gone, with all that is in it)
        let is_on_the_way = |own: &Place| self.base.as_ref().is_some_and(|base| base.way_to(folder).is_some()) && folder.way_to(own).is_some();
        let is_in = |own: &Place| own.way_to(folder).is_some() || own.folder().as_ref() == Some(folder) || is_on_the_way(own);
        self.skills.iter().chain(&self.profiles).any(is_in)
    }
    /// So many skills, profiles, and things of a harness's own there can be at most: as many as one look brings.
    fn most(&self) -> [usize; 3] {
        let (skills, profiles) = (self.skills.len(), self.profiles.len());
        [ENTRIES_READ_MAX * skills, (PROFILES_MAX + ROLES.len()) * profiles, ENTRIES_READ_MAX * (skills + profiles)]
    }
}

/// How a root stands.
#[derive(Debug, Clone, PartialEq)]
pub struct Stands {
    places: Places,
    since: UnitNo,
    changed: UnitNo,
    wanted: bool,
    /// When the worker was sent that is at it.
    sent: Option<UnitNo>,
    /// When the last look that is over began, whatever came of it, and when it was over.
    looked: Option<(UnitNo, Moment)>,
    /// When the last whole look was over.
    pub as_of: Option<Wall>,
    pub holds: Arc<Contents>,
    /// Why the last look didn't see all of it.
    pub problem: Option<Words>,
    /// Then something can be there that isn't among these.
    pub missed: bool,
    /// Not before that, as there was no room for a worker.
    waits: Moment,
}
impl Stands {
    fn new(places: Places, now: UnitNo) -> Self {
        Self { places, since: now, changed: now, wanted: true, sent: None, looked: None, as_of: None, holds: Arc::default(), problem: None, missed: false, waits: Moment(0) }
    }
    pub fn is_being_read(&self) -> bool {
        self.wanted || self.sent.is_some()
    }
    /// A look is over that saw every change that anybody has told of.
    pub fn is_fresh(&self) -> bool {
        self.is_looked_at_since(self.changed)
    }
    /// A look that began then, or later, is over.
    fn is_looked_at_since(&self, unit: UnitNo) -> bool {
        self.looked.is_some_and(|(began, _)| began >= unit)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Contents {
    pub skills: Those<String, head::SkillSays>,
    /// Real, including when nobody has made it yet. Only a worker can follow the way to the main folder.
    pub agents: Option<Place>,
    pub profiles: Those<String, head::ProfileSays>,
    pub archived: Those<String, head::ProfileSays>,
    /// What a harness has itself, by its name and where it is, too: it can have several folders.
    pub own: Those<(NativeKind, String, Place), Native>,
}
pub type Those<K, T> = BTreeMap<K, Known<T>>;
/// One of the two is there.
#[derive(Debug, Clone, PartialEq)]
pub struct Known<T> {
    /// The last that was read.
    pub file: Option<Arc<File<T>>>,
    /// Why the last look couldn't read it.
    pub unread: Option<Words>,
}
#[derive(Clone, PartialEq)]
pub struct File<T> {
    pub at: Place,
    pub says: T,
    pub text: Arc<str>,
    pub hash: Sha256,
    pub written: Wall,
    pub beside: Beside,
}
/// The files beside a skill.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Beside {
    pub count: u32,
    pub bytes: u64,
    /// Some of them, by their ways.
    pub names: Vec<String>,
    /// Single SHA-256 over the sorted `(way, executable, bytes)` manifest for managed skills, if valid.
    pub hash: Option<Sha256>,
    /// Why the companion files beside a managed skill can't be trusted (symlink, hard link, credentials, over limit).
    pub problem: Option<Words>,
}
impl<T: std::fmt::Debug> std::fmt::Debug for File<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "File({:?}, {} bytes)", self.at, self.text.len())
    }
}
/// A skill or a profile of a harness's own.
#[derive(Debug, Clone, PartialEq)]
pub struct Native {
    pub description: String,
    pub format: &'static str,
    /// It is a link itself.
    pub is_link: bool,
    /// One of the folders that lead there is.
    pub under_link: bool,
    /// Where it is without any.
    pub real: Place,
}

// ---- the worker

/// The user's own, beside Deckhand's. (v1: `SUBAGENT_CUSTOM_MAX`)
const PROFILES_MAX: usize = 64;
const ENTRIES_READ_MAX: usize = 1_000;
/// A file that says more is none that an agent could be given.
const BYTES_MAX: usize = 256 * 1024;
const ENTRIES_MAX: usize = 10_000;
/// Files beside a skill that are counted, and how deep.
const BESIDE_MAX: usize = 1_000;
const BESIDE_DEEP: usize = 6;
const BESIDE_NAMED: usize = 50;

/// Reads one root.
#[derive(Debug, Clone, PartialEq)]
struct Reads {
    root: Root,
    places: Places,
    home: Place,
    mains: Mains,
}
#[derive(Default)]
struct Seen {
    /// The physical managed root, for comparison with removals held by the ledger.
    skill_root: Option<Place>,
    skills: Saw<String, head::SkillSays>,
    agents: Option<Place>,
    profiles: Saw<String, head::ProfileSays>,
    archived: Saw<String, head::ProfileSays>,
    own: Saw<(NativeKind, String, Place), Native>,
    /// Why something can be there that isn't among these.
    missed: Option<Words>,
    /// Why not all that is there is read.
    over: Option<Words>,
}
type Saw<K, T> = Vec<(K, Result<File<T>, Words>)>;
/// One thing in a folder.
struct Entry {
    name: String,
    /// As its folder was named.
    at: Place,
    is_link: bool,
    /// The folder is really another one.
    under_link: bool,
    /// Where it was found, without any link on the way.
    real: Place,
}
struct Text {
    at: Place,
    text: Arc<str>,
    hash: Sha256,
    written: Wall,
}

impl Work for Reads {
    type Made = Seen;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(60);
    fn work(self, outside: &mut dyn Outside) -> Result<Seen, Refusal> {
        if let Some(base) = &self.places.base
            && outside.files().at(base, Last::Followed)?.is.is_none()
        {
            return Err(Refusal::new(ErrorCode::NotFound, "The folder that it is in isn't there."));
        }
        let mut seen = Seen::default();
        if matches!(self.root, Root::Own(..)) {
            let is_shown = |name: &str| !name.is_empty() && !name.starts_with('.');
            let skill = |name: &str, kind| (kind != Kind::File && is_shown(name)).then(|| name.into());
            let profile = |name: &str, kind| {
                let (name, format) = name.rsplit_once('.')?;
                (kind != Kind::Folder && is_shown(name) && ["md", "toml"].contains(&format)).then(|| name.strip_suffix(".agent").unwrap_or(name).into())
            };
            for folder in &self.places.skills {
                for entry in self.entries(outside.files(), &mut seen, folder, skill) {
                    let read = |files: &mut dyn Files| {
                        let real = files.at(&entry.at, Last::Followed)?.real;
                        Ok(a_skill(files, &entry.at, None)?.map(|(text, beside)| a_native(text, beside, real, &entry)))
                    };
                    let key = (NativeKind::Skill, entry.name.clone(), entry.at.clone());
                    saw(&mut seen.own, key, read(outside.files()));
                }
            }
            for folder in &self.places.profiles {
                for entry in self.entries(outside.files(), &mut seen, folder, profile) {
                    let read = |text: Text| (text.at.clone(), text);
                    let file = a_text(outside.files(), &entry.at, None).map(read).map(|(real, text)| Some(a_native(text, Beside::default(), real, &entry)));
                    saw(&mut seen.own, (NativeKind::AgentProfile, entry.name.clone(), entry.at.clone()), file);
                }
            }
            return if outside.cancelled() { Err(Refusal::new(ErrorCode::Cancelled, "There was no time to read all of it.")) } else { Ok(seen) };
        }
        let skill = |name: &str, kind| (kind == Kind::Folder && head::is_name(name)).then(|| name.into());
        let profile = |name: &str, kind| name.strip_suffix(".md").filter(|name| kind != Kind::Folder && head::is_name(name)).map(Into::into);
        for folder in &self.places.skills {
            for entry in self.entries(outside.files(), &mut seen, folder, skill) {
                let read = |files: &mut dyn Files| {
                    let Some((text, beside)) = a_skill(files, &entry.at, Some(&entry.real))? else { return Ok(None) };
                    let mut says = head::SkillSays::read(&text.text, &self.home);
                    says.scope.iter_mut().for_each(|scope| scope.look(files, &self.mains));
                    Ok(Some(a_file(text, says, beside)))
                };
                saw(&mut seen.skills, entry.name.clone(), read(outside.files()));
            }
        }
        for folder in &self.places.profiles {
            let base = self.places.base.as_ref().expect("a managed folder");
            let real = outside.files().at(base, Last::Followed)?.real;
            seen.agents = base.way_to(folder).and_then(|way| real.inside(way));
            let archive = folder.inside(".archived");
            for dir in [Some(folder), archive.as_ref()].into_iter().flatten() {
                for entry in self.entries(outside.files(), &mut seen, dir, profile) {
                    let read = |files: &mut dyn Files| {
                        let text = a_text(files, &entry.at, entry.real.folder().as_ref())?;
                        let effective = super::role(&entry.name).filter(|role| !role.edited(&text.text)).map_or(&*text.text, |role| role.text);
                        let mut says = head::ProfileSays::read(effective, &entry.name, &self.home);
                        says.scope.iter_mut().for_each(|scope| scope.look(files, &self.mains));
                        Ok(Some(a_file(text, says, Beside::default())))
                    };
                    let all = if dir == folder { &mut seen.profiles } else { &mut seen.archived };
                    saw(all, entry.name.clone(), read(outside.files()));
                }
            }
        }
        // (what it didn't come to, it can't tell from what isn't there)
        if outside.cancelled() { Err(Refusal::new(ErrorCode::Cancelled, "There was no time to read all of it.")) } else { Ok(seen) }
    }
}
/// `None`: it is none after all.
fn saw<K, T>(all: &mut Saw<K, T>, key: K, read: Result<Option<File<T>>, Refusal>) {
    all.extend(read.map_err(|why| Words::new(why.message())).transpose().map(|read| (key, read)));
}
impl Reads {
    /// What is in one folder, in the order of the names. `name`: what an entry is called, if it is one.
    fn entries(&self, files: &mut dyn Files, seen: &mut Seen, folder: &Place, name: impl Fn(&str, Kind) -> Option<String>) -> Vec<Entry> {
        let mut misses = |why: &str| seen.missed = seen.missed.take().or(Some(Words::new(why)));
        let list = match list(files, folder) {
            Ok(Some(list)) => list,
            Ok(None) => return vec![],
            Err(why) => {
                misses(why.message());
                return vec![];
            }
        };
        if self.root == Root::Skills {
            seen.skill_root = Some(list.item.at.clone());
        }
        if list.inside != Inside::All {
            misses("There is so much in this folder that not all of it was read.");
        }
        // (that the way to the base, or to the user's own folder, has links in it doesn't matter)
        let base = self.places.base.as_ref().unwrap_or(&self.home);
        let plain = files.at(base, Last::Followed).ok().and_then(|base_is| base_is.real.inside(base.way_to(folder)?));
        let under_link = plain.as_ref().unwrap_or(folder) != &list.item.at;
        if under_link && self.places.base.is_some() {
            misses("There is a link on the way to this folder, and nothing is read through one.");
            return vec![];
        }
        let entry =
            |it: &files::Entry| Some(Entry { name: name(it.way.text()?, it.is.kind)?, at: it.way.from(folder)?, is_link: it.is.kind == Kind::Link, under_link, real: it.way.from(&list.item.at)? });
        let mut entries: Vec<_> = list.entries.iter().filter_map(entry).collect();
        entries.sort_by(|a, b| (&a.name, &a.at).cmp(&(&b.name, &b.at)));
        let most = if self.root == Root::Instructions || matches!(self.root, Root::Project(_)) { PROFILES_MAX } else { ENTRIES_READ_MAX };
        let mut count = 0;
        entries.retain(|it| {
            let is_ours = self.root == Root::Instructions && super::role(&it.name).is_some();
            count += usize::from(!is_ours);
            is_ours || count <= most
        });
        if count > most {
            seen.over = Some(Words::new(&format!("There are {count} in this folder. Only the first {most} by their names are read.")));
        }
        entries
    }
}
/// `None`: there is no such folder.
fn list(files: &mut dyn Files, folder: &Place) -> Result<Option<Listed>, Refusal> {
    if files.at(folder, Last::Followed)?.is.is_none() {
        return Ok(None);
    }
    files.list(folder, &Reach { entries: ENTRIES_MAX, depth: 0, enters: &|_| false }).map(Some)
}
/// The `SKILL.md` in this folder, and what is beside it. `None`: there is none. `real`: where the folder was found, if nothing is read through
/// a link.
fn a_skill(files: &mut dyn Files, folder: &Place, real: Option<&Place>) -> Result<Option<(Text, Beside)>, Refusal> {
    const NAME: &str = "SKILL.md";
    let all = files.list(folder, &Reach { entries: BESIDE_MAX, depth: BESIDE_DEEP, enters: &|way| way.text() != Some(".git") })?;
    if real.is_some_and(|real| all.item.at != *real) {
        return Err(Refusal::new(ErrorCode::NotReadable, format!("{} is a link, and no skill is read through one.", folder.name())));
    }
    let at = all.item.at.inside(NAME).expect("a name in it");
    if files.at(&at, Last::Itself)?.is.is_none() {
        return Ok(None);
    }
    let beside = match real {
        Some(real_dir) => super::skill::trust::scan_beside(files, folder, real_dir),
        None => {
            let mut beside = Beside::default();
            for it in all.entries.iter().filter(|it| it.is.kind == Kind::File && it.way.text() != Some(NAME)) {
                (beside.count, beside.bytes) = (beside.count + 1, beside.bytes + it.is.size);
                beside.names.extend(it.way.text().filter(|_| beside.names.len() < BESIDE_NAMED).map(Into::into));
            }
            beside
        }
    };
    Ok(Some((a_text(files, &at, real)?, beside)))
}
/// `within`: the real folder that it has to be in, if nothing is read through a link. **What a link leads to can be anything,** and somebody can
/// put one there at any moment, so the open file is asked, before its first byte is read.
fn a_text(files: &mut dyn Files, at: &Place, within: Option<&Place>) -> Result<Text, Refusal> {
    let read = files.read_to_remember(at, within, BYTES_MAX)?;
    let hash = Sha256(sha2::Sha256::digest(&read.bytes).into());
    let text = String::from_utf8(read.bytes).map_err(|_| Refusal::new(ErrorCode::NotReadable, format!("{} is no text.", at.name())))?;
    Ok(Text { at: read.is.at, text: text.into(), hash, written: Wall::at(read.is.is.written / 1_000_000) })
}
fn a_file<T>(Text { at, text, hash, written }: Text, says: T, beside: Beside) -> File<T> {
    File { at, says, text, hash, written, beside }
}
fn a_native(text: Text, beside: Beside, real: Place, entry: &Entry) -> File<Native> {
    let is_toml = entry.at.name().ends_with(".toml");
    let description = if is_toml {
        text.text.parse::<toml_edit::DocumentMut>().ok().and_then(|it| Some(it.get("description")?.as_str()?.into()))
    } else {
        head::Head::read(&text.text, head::Of::Profile).ok().and_then(|head| head.text(head::Field::DESCRIPTION).ok().flatten())
    };
    let says = Native { description: description.unwrap_or_default(), format: if is_toml { "toml" } else { "md" }, is_link: entry.is_link, under_link: entry.under_link, real };
    File { at: entry.at.clone(), ..a_file(text, says, beside) }
}

// ---- when

/// So many are read at once, wherever their roots lead by now: a disk that doesn't answer leaves the other workers to others.
const AT_ONCE: usize = 2;
/// How often what a user looks at is read again, for what other programs change.
const AGAIN: Duration = Duration::from_secs(30);
const NO_ROOM: Duration = Duration::from_secs(2);
/// How long somebody who asks waits for what is there now. Then they get what was known before.
pub const ANSWERS_IN: Duration = Duration::from_secs(5);

/// Those that somebody looks at in a view.
pub fn viewed(model: &Model) -> Vec<Root> {
    let whose = model.engine.links().filter(|(_, link)| link.views.contains(&ViewName::Library)).filter_map(|(_, link)| link.caller.as_ref());
    let mut all: Vec<_> = whose.flat_map(|who| roots(model, list::project_shown(model, who))).collect();
    all.sort();
    all.dedup();
    all
}
pub fn is_there(model: &Model, root: &Root) -> bool {
    Places::of(model, root).is_some()
}
/// Those that have to do with this project, or with none.
pub fn roots(model: &Model, project: Option<ProjectId>) -> Vec<Root> {
    let own = model[Library].folders.iter().flat_map(|(_, all)| &all.own).map(|own| Root::Own(own.harness.clone(), own.folder()));
    let project = project.filter(|project| workspace::is_listed(model, *project).is_ok());
    let project = project.and_then(|project| workspace::main_of(model, project)).cloned().map(Root::Project);
    let all = [Root::Skills, Root::Instructions].into_iter().chain(project).chain(own);
    all.filter(|root| is_there(model, root)).collect()
}
/// These are read from now on, whoever has read them before, as soon as there is a worker for them.
pub fn want(cx: &mut Cx<'_>, roots: &[Root]) {
    let now = cx.unit();
    for root in roots {
        let Some(places) = Places::of(cx.model, root) else { continue };
        let all = &mut cx.model[Library].roots;
        match all.change(root) {
            // (one that was sent in this unit sees what there is after it)
            Some(it) if it.places == places => it.wanted |= it.sent != Some(now),
            _ => drop(all.insert(root.clone(), Stands::new(places, now))),
        }
    }
    begin(cx);
}
/// Whether each of them was looked at since then.
pub fn are_read_since(model: &Model, roots: &[Root], unit: UnitNo) -> bool {
    let its = &model[Library].roots;
    roots.iter().all(|root| !is_there(model, root) || its.get(root).is_some_and(|it| it.is_looked_at_since(unit)))
}
/// Something changed right in one of these folders, or may have.
pub fn changed(cx: &mut Cx<'_>, folders: &[Place]) {
    marks(cx, |it| folders.iter().any(|folder| it.places.hears_of(folder)));
}
/// In the same unit that a save or undo becomes visible, withdraw even a scan still in flight.
pub fn profiles_changed(cx: &mut Cx<'_>, change: ChangeId) {
    let places: Vec<_> = ledger::places_of(cx.model, change).cloned().collect();
    if !places.is_empty() {
        marks(cx, |it| places.iter().any(|at| it.places.hears_of(at) || it.holds.agents.as_ref().is_some_and(|dir| dir.way_to(at).is_some() || at.way_to(dir).is_some())));
    }
}
/// What stands for a folder can be another one now, and each file can name it.
pub fn stand_otherwise(cx: &mut Cx<'_>) {
    settle(cx);
    marks(cx, |it| it.places.base.is_some());
}
fn marks(cx: &mut Cx<'_>, which: impl Fn(&Stands) -> bool) {
    let now = cx.unit();
    let which = cx.model[Library].roots.iter().filter(|(_, it)| which(it)).map(|(root, _)| root.clone()).collect::<Vec<_>>();
    for root in &which {
        if let Some(it) = cx.model[Library].roots.change(root) {
            (it.changed, it.wanted) = (now, true);
        }
    }
    begin(cx);
}
/// Whoever keeps the folders says where they are now.
pub fn reads_from(cx: &mut Cx<'_>, folders: Folders) {
    if cx.model[Library].folders.get(&()) == Some(&folders) {
        return;
    }
    super::give::bump_revision(cx);
    cx.model[Library].folders.insert((), folders);
    settle(cx);
}
/// What somebody looks at can be another now, and where a root leads.
pub fn settle(cx: &mut Cx<'_>) {
    let now = cx.unit();
    let places: BTreeMap<_, _> = cx.model[Library].roots.iter().map(|(root, _)| (root.clone(), Places::of(cx.model, root))).collect();
    let mains: Vec<_> = workspace::mains(cx.model).map(|(_, main)| main.clone()).collect();
    let its = &mut cx.model[Library];
    its.roots.remove_each(|root, _| places[root].is_none() || matches!(root, Root::Project(main) if !mains.contains(main)));
    its.roots.change_each(|root, it| {
        // **Another generation:** whatever is still being read was somewhere else.
        if let Some(Some(places)) = places.get(root).filter(|places| places.as_ref() != Some(&it.places)) {
            *it = Stands::new(places.clone(), now);
        }
    });
    let viewed = viewed(cx.model);
    let before = cx.model[Library].viewed.get(&()).cloned().unwrap_or_default();
    if viewed != before {
        let new: Vec<_> = viewed.iter().filter(|root| !before.contains(root)).cloned().collect();
        cx.model[Library].viewed.insert((), viewed);
        want(cx, &new);
    }
}
fn begin(cx: &mut Cx<'_>) {
    let Now { mono, .. } = cx.now();
    let now = cx.unit();
    let Some(home) = cx.model.engine.home().cloned() else { return };
    let its = &cx.model[Library];
    let ready = its.roots.iter().filter(|(_, it)| it.wanted && it.sent.is_none() && it.waits <= mono);
    let ready: Vec<_> = ready.map(|(root, it)| (root.clone(), it.places.clone(), it.since)).collect();
    let mut room = AT_ONCE.saturating_sub(its.workers.iter().count());
    // (one that didn't end in time is over for whoever waited, and has its place until its disk answers. Nobody hears of that)
    let lost = Cell::new(0);
    cx.is_at_work(|it: &Came| {
        lost.set(lost.get() + usize::from(its.workers.get(&(it.root.clone(), it.sent)).is_none()));
        false
    });
    for (root, places, since) in ready {
        if room == 0 {
            break;
        }
        // (nor does a root get two in one unit: nobody could tell what they bring apart)
        let may = room > lost.get() && cx.model[Library].workers.get(&(root.clone(), now)).is_none();
        // (one whose disk still holds the last worker gets no other, unless it is elsewhere now)
        let may = may && !cx.is_at_work(|it: &Came| it.root == root && it.since == since);
        let reads = Reads { root: root.clone(), places, home: home.clone(), mains: workspace::mains_for_a_worker(cx.model) };
        let is_sent = may && cx.begin(on::work(reads), Came { root: root.clone(), since, sent: now }).is_ok();
        if is_sent {
            cx.model[Library].workers.insert((root.clone(), now), ());
            room -= 1;
        }
        let it = cx.model[Library].roots.change(&root).expect("it was there just now");
        if is_sent { (it.wanted, it.sent) = (false, Some(now)) } else { it.waits = mono.after(NO_ROOM) }
    }
}
/// When there is something to do again.
pub fn next(model: &Model) -> Option<Moment> {
    let its = &model[Library];
    let viewed = viewed(model);
    if its.viewed.get(&()).map_or(!viewed.is_empty(), |before| *before != viewed) {
        return Some(Moment(0));
    }
    let is_full = its.workers.iter().count() >= AT_ONCE;
    let waiting = its.roots.iter().filter(|(_, it)| !is_full && it.wanted && it.sent.is_none()).map(|(_, it)| it.waits);
    let quiet = viewed.iter().filter_map(|root| its.roots.get(root)).filter(|it| !it.is_being_read());
    waiting.chain(quiet.filter_map(|it| it.looked).map(|(_, over)| over.after(AGAIN))).min()
}
pub fn due(cx: &mut Cx<'_>) {
    settle(cx);
    let now = cx.now().mono;
    let is_old = |it: &Stands| it.looked.is_some_and(|(_, over)| over.after(AGAIN) <= now);
    let its = &cx.model[Library].roots;
    let old: Vec<_> = viewed(cx.model).into_iter().filter(|root| its.get(root).is_some_and(|it| !it.is_being_read() && is_old(it))).collect();
    // (which begins with those that had to wait, too)
    want(cx, &old);
}

/// What a worker brings.
#[derive(Debug, Clone, PartialEq)]
struct Came {
    root: Root,
    since: UnitNo,
    sent: UnitNo,
}
impl Step for Came {
    type Came = Seen;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Seen, Refusal>) -> Outcome<Done> {
        let Now { mono, wall } = cx.now();
        cx.model[Library].workers.remove(&(self.root.clone(), self.sent));
        let it = cx.model[Library].roots.change(&self.root).filter(|it| it.since == self.since && it.sent == Some(self.sent));
        let Some(it) = it else {
            begin(cx);
            return Ok(Done {}.into());
        };
        it.sent = None;
        if it.changed > self.sent {
            it.wanted = true;
        } else {
            it.looked = Some((self.sent, mono));
            let mut seen = came.unwrap_or_else(|why| Seen { missed: Some(Words::new(why.message())), ..Seen::default() });
            let missed = seen.missed.as_ref();
            if missed.is_none() {
                it.as_of = Some(wall);
            }
            it.missed = missed.is_some();
            let [skills, profiles, own] = it.places.most();
            let prune = self.root == Root::Skills && seen.missed.is_none() && seen.over.is_none();
            let holds = Contents {
                skills: taken(&it.holds.skills, seen.skills, missed, skills),
                agents: seen.agents.or_else(|| missed.and_then(|_| it.holds.agents.clone())),
                profiles: taken(&it.holds.profiles, seen.profiles, missed, profiles),
                archived: taken(&it.holds.archived, seen.archived, missed, profiles),
                own: taken(&it.holds.own, seen.own, missed, own),
            };
            if *it.holds != holds {
                it.holds = Arc::new(holds);
            }
            let skills_present = prune.then(|| it.holds.clone());
            it.problem = seen.missed.take().or(seen.over);
            if let Some(holds) = skills_present {
                super::skill::trust::prune_missing(cx, &holds.skills, seen.skill_root);
            }
            cx.tell(News::Read);
        }
        begin(cx);
        list::answers(cx);
        super::profile::answers(cx);
        Ok(Done {}.into())
    }
}
impl Unasked for Came {}
/// What is known now. `missed`: why some can be there that aren't among these. Those stay as long as there is room for them beside what was
/// seen: `most`. (Nobody is told that one is gone for that: `Stands::missed` says that nobody knows.)
fn taken<K: Ord + Clone, T>(before: &Those<K, T>, saw: Saw<K, T>, missed: Option<&Words>, most: usize) -> Those<K, T> {
    let known = |name: &K| before.get(name).and_then(|known| known.file.clone());
    let mut now: Those<K, T> = saw
        .into_iter()
        .map(|(name, saw)| match saw {
            Ok(file) => (name, Known { file: Some(Arc::new(file)), unread: None }),
            Err(why) => {
                let file = known(&name);
                (name, Known { file, unread: Some(why) })
            }
        })
        .collect();
    if let Some(why) = missed {
        let unseen: Vec<_> = before.iter().filter(|(name, _)| !now.contains_key(name)).take(most.saturating_sub(now.len())).collect();
        now.extend(unseen.into_iter().map(|(name, known)| (name.clone(), Known { file: known.file.clone(), unread: Some(why.clone()) })));
    }
    now
}
pub fn check(model: &Model) {
    let its = &model[Library];
    assert!(its.workers.iter().count() <= AT_ONCE, "the library has too many workers");
    for (root, it) in its.roots.iter() {
        assert!(it.sent.is_none_or(|sent| its.workers.get(&(root.clone(), sent)).is_some()), "{root:?}: a worker is awaited of which nobody knows");
        let (holds, most) = ([it.holds.skills.len(), it.holds.profiles.len(), it.holds.own.len()], it.places.most());
        assert!(holds.iter().zip(most).all(|(holds, most)| *holds <= most), "{root:?}: it holds {holds:?}, and {most:?} are the most");
        assert!(it.sent.is_none_or(|sent| sent >= it.since), "{root:?}: a worker is awaited that was sent somewhere else");
        assert!(it.is_being_read() || it.looked.is_some_and(|(sent, _)| sent >= it.changed), "{root:?}: something changed, and nobody looks");
        let is_known = |file: bool, unread: bool| assert!(file || unread, "{root:?}: there is something of which nobody knows anything");
        it.holds.skills.values().for_each(|it| is_known(it.file.is_some(), it.unread.is_some()));
        it.holds.profiles.values().chain(it.holds.archived.values()).for_each(|it| is_known(it.file.is_some(), it.unread.is_some()));
        it.holds.own.values().for_each(|it| is_known(it.file.is_some(), it.unread.is_some()));
    }
}
