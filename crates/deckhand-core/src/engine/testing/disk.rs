//! A small disk in memory, for whoever tests a domain: a tree with identities, kinds, permissions, times and links, one or
//! more disks in it, room that can run out, a Trash, and somebody else who works on it.
//!
//! It is a [`Drive`], so the acts on it are the ones that the program does: `deckhand_files::acts`. That it does the same as
//! this machine's disk is shown by random steps on both (`engine/proofs/disk.rs`), which has a list of what differs.

use std::{
    any::Any,
    cell::RefCell,
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    io,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    path::{Component, Path, PathBuf},
    rc::Rc,
};

use deckhand_files::{
    acts::{Acts, Bin, Drive, Errno, Gate, Id, Kind, Open, Over, ReadError, SignIn, Sync, Thing, Whole},
    credentials::{Credentials, Places, Sees},
    read::Stamp,
    save::{Saved, Why},
    system::{System, Trash},
};
use sha2::Digest as _;

use super::HOME;
use crate::engine::io::files::Files;

/// Every copy of it is the same disk. It has the user's home, `/w`, and nothing in them.
#[derive(Clone)]
pub struct Disk {
    tree: Rc<RefCell<Tree>>,
    steps: Steps,
}

/// What a disk has. A folder that somebody has open is known by its number, as a real one is.
struct Tree {
    nodes: BTreeMap<u64, Node>,
    /// The highest number that anything had.
    last: u64,
    /// How much still fits. `None`: anything.
    room: Option<u64>,
    /// `World::trouble`: nothing fits, whatever `room` says.
    is_full: bool,
    /// As most disks of a Mac do.
    ignores_case: bool,
    /// The system has a Trash of its own, and doesn't say where it put something.
    trash_says_nothing: bool,
    /// Goes on with each change.
    now: i64,
    /// As it was when the job began.
    credentials: Credentials,
}
struct Node {
    about: Thing,
    holds: Holds,
}
enum Holds {
    File(Vec<u8>),
    /// `gone`: it was removed, and somebody may have it open.
    Folder {
        names: BTreeMap<OsString, u64>,
        gone: bool,
    },
    /// A link says it in its `Thing`, and the others hold nothing.
    Nothing,
}

const ROOT: u64 = 1;
/// The user's mask.
const MASK: u32 = 0o022;
const LINKS_MOST: usize = 40;
const NAME_MOST: usize = 255;
const TODAY: &str = "2026-01-02T03:04:05";
const READ: u32 = 0o400;
const WRITE: u32 = 0o200;
const SEARCH: u32 = 0o100;

impl Default for Disk {
    fn default() -> Self {
        let id = Id { dev: 1, ino: ROOT, born: 0 };
        let about = Thing { id, kind: Kind::Folder, size: 0, written: 0, mode: 0o755, names: 1, link: None, is_mount: true, sign_in: SignIn::No };
        let nodes = [(ROOT, Node { about, holds: Holds::Folder { names: BTreeMap::new(), gone: false } })].into();
        let tree = Tree { nodes, last: ROOT, room: None, is_full: false, ignores_case: false, trash_says_nothing: false, now: 0, credentials: Credentials::default() };
        let disk = Self { tree: Rc::new(RefCell::new(tree)), steps: Steps::default() };
        disk.folder(HOME);
        disk.folder("/w");
        disk
    }
}

// ---- what happens while an act is done

/// Counts the changes of an act, and has something happen between two of them. For the made-up disk and for this machine's.
#[derive(Clone, Default)]
pub struct Steps(Rc<RefCell<Counted>>);
#[derive(Default)]
struct Counted {
    /// Of the act that is done now.
    done: Option<usize>,
    waiting: Vec<(usize, Meanwhile)>,
    is_cancelled: bool,
}
enum Meanwhile {
    Does(Box<dyn FnOnce()>),
    Stops,
    Dies,
}
/// The core was killed: [`until_killed`].
struct Killed;

impl Steps {
    /// Somebody else does this right before change number `after` (0 is the first) of the next act that comes that far: its last
    /// look is done.
    pub fn meanwhile(&self, after: usize, does: impl FnOnce() + 'static) {
        self.0.borrow_mut().waiting.push((after, Meanwhile::Does(Box::new(does))));
    }
    /// Its job is cancelled then.
    pub fn stops(&self, after: usize) {
        self.0.borrow_mut().waiting.push((after, Meanwhile::Stops));
    }
    /// The core is killed then: nothing of the act is done after that, and nobody hears of it. `Desk::works` then ends the core as
    /// `Ends::Killed` does. Without a `Desk`: [`until_killed`].
    pub fn dies(&self, after: usize) {
        self.0.borrow_mut().waiting.push((after, Meanwhile::Dies));
    }
    /// What waits doesn't happen.
    pub fn forget(&self) {
        *self.0.borrow_mut() = Counted::default();
    }
    /// Whether all that was to happen has happened. What waits still comes in a later act.
    pub fn all_happened(&self) -> bool {
        self.0.borrow().waiting.is_empty()
    }
    pub(in crate::engine) fn is_cancelled(&self, is_cancelled: bool) {
        self.0.borrow_mut().is_cancelled = is_cancelled;
    }
}
impl Gate for Steps {
    fn through(&self, act: &mut dyn FnMut()) -> bool {
        self.0.borrow_mut().done = Some(0);
        act();
        self.0.borrow_mut().done = None;
        true
    }
    fn goes_on(&self) -> bool {
        let now: Vec<_> = {
            let counted = &mut *self.0.borrow_mut();
            let Some(done) = &mut counted.done else { return !counted.is_cancelled };
            *done += 1;
            counted.waiting.extract_if(.., |(after, _)| *after + 1 == *done).collect()
        };
        for (_, what) in now {
            match what {
                Meanwhile::Does(does) => does(),
                Meanwhile::Stops => self.is_cancelled(true),
                Meanwhile::Dies => {
                    self.0.borrow_mut().done = None;
                    resume_unwind(Box::new(Killed));
                }
            }
        }
        !self.0.borrow().is_cancelled
    }
}
/// `None`: the core was killed in the middle ([`Steps::dies`]).
pub fn until_killed<T>(does: impl FnOnce() -> T) -> Option<T> {
    match catch_unwind(AssertUnwindSafe(does)) {
        Err(why) if <dyn Any>::is::<Killed>(&*why) => None,
        Err(why) => resume_unwind(why),
        Ok(done) => Some(done),
    }
}

/// This machine's disk, for a `Work` of a domain's in a temporary folder: the very hands that the program gives its workers.
/// `home` is where the sign-ins are looked for, and what is trashed goes into a folder in it, never into the user's own Trash.
pub fn real(home: &Path, steps: &Steps) -> impl Files + use<> {
    Acts { drive: System::new(&places_of(home), Trash::Folder(trash_of(home))), gate: steps.clone() }
}
fn places_of(home: &Path) -> Places {
    Places { home: Some(home.into()), data: home.join(".local/share/deckhand"), ..Places::default() }
}
fn trash_of(home: &Path) -> PathBuf {
    home.join(".local/share/Trash")
}

// ---- what a test does

/// What a test does, and what somebody else does. It is done whatever the permissions say, and what can't be is the test's mistake.
/// The folders above are made.
impl Disk {
    /// A new file, or this text in the one that is there: it stays the same thing.
    pub fn put(&self, path: impl AsRef<Path>, text: impl Into<Vec<u8>>) {
        let (tree, text) = (&mut *self.tree.borrow_mut(), text.into());
        let there = tree.walk(path.as_ref(), true, true).map(|(_, node)| node);
        let node = there.unwrap_or_else(|_| tree.new_at(path.as_ref(), Holds::File(vec![]), 0o644, None));
        tree.set_text(node, text);
    }
    /// As most programs save: another file with that name, which stays as it was written.
    pub fn put_anew(&self, path: impl AsRef<Path>, text: impl Into<Vec<u8>>) {
        let tree = &mut *self.tree.borrow_mut();
        let (folder, name) = tree.above(path.as_ref());
        tree.drop_at(path.as_ref());
        let node = tree.new_in(folder, name, Holds::File(vec![]), 0o644, None);
        tree.set_text(node, text.into());
    }
    pub fn folder(&self, path: impl AsRef<Path>) {
        self.tree.borrow_mut().folder_at(path.as_ref());
    }
    pub fn link(&self, path: impl AsRef<Path>, to: impl AsRef<Path>) {
        self.tree.borrow_mut().new_at(path.as_ref(), Holds::Nothing, 0, Some(to.as_ref().into()));
    }
    /// A second name of a file.
    pub fn name(&self, path: impl AsRef<Path>, also: impl AsRef<Path>) {
        let tree = &mut *self.tree.borrow_mut();
        let node = tree.there(path.as_ref());
        let (folder, name) = tree.above(also.as_ref());
        assert!(tree.nodes[&node].about.kind == Kind::File, "only a file has a second name");
        assert!(tree.names_of(folder).insert(name, node).is_none(), "it is taken");
        tree.node(node).about.names += 1;
        tree.changes(folder);
    }
    /// A pipe.
    pub fn pipe(&self, path: impl AsRef<Path>) {
        self.tree.borrow_mut().new_at(path.as_ref(), Holds::Nothing, 0, None);
    }
    /// Another disk, in this folder: what was there isn't seen any more.
    pub fn mount(&self, path: impl AsRef<Path>) {
        let tree = &mut *self.tree.borrow_mut();
        tree.drop_at(path.as_ref());
        let node = tree.new_at(path.as_ref(), Holds::Folder { names: BTreeMap::new(), gone: false }, 0o755, None);
        let about = &mut tree.node(node).about;
        (about.id.dev, about.is_mount) = (node, true);
    }
    /// In the place of whatever has that name.
    pub fn rename(&self, from: impl AsRef<Path>, to: impl AsRef<Path>) {
        let tree = &mut *self.tree.borrow_mut();
        let ((old, name), node) = (tree.above(from.as_ref()), tree.there(from.as_ref()));
        tree.names_of(old).remove(&name);
        let (new, name) = tree.above(to.as_ref());
        tree.drop_at(to.as_ref());
        tree.names_of(new).insert(name, node);
        tree.changes(old);
        tree.changes(new);
    }
    /// With all that is in it.
    pub fn delete(&self, path: impl AsRef<Path>) {
        let tree = &mut *self.tree.borrow_mut();
        tree.there(path.as_ref());
        tree.drop_at(path.as_ref());
    }
    /// 0 for a folder that can't be read or written.
    pub fn mode(&self, path: impl AsRef<Path>, mode: u32) {
        let tree = &mut *self.tree.borrow_mut();
        let node = tree.there(path.as_ref());
        tree.node(node).about.mode = mode;
    }
    /// From now on so many bytes fit, and each name takes one, too.
    pub fn has_room(&self, bytes: Option<u64>) {
        self.tree.borrow_mut().room = bytes;
    }
    pub fn ignores_case(&self) {
        self.tree.borrow_mut().ignores_case = true;
    }
    pub fn trash_says_nothing(&self) {
        self.tree.borrow_mut().trash_says_nothing = true;
    }
    /// What happens in the middle of the next act.
    pub fn steps(&self) -> &Steps {
        &self.steps
    }
    /// [`Steps::meanwhile`], on this disk.
    pub fn meanwhile(&self, after: usize, does: impl FnOnce(&Self) + 'static) {
        let disk = self.clone();
        self.steps.meanwhile(after, move || does(&disk));
    }

    /// The text of a file, through links.
    pub fn get(&self, path: impl AsRef<Path>) -> Option<Vec<u8>> {
        let tree = self.tree.borrow();
        let (_, node) = tree.walk(path.as_ref(), true, true).ok()?;
        if let Holds::File(text) = &tree.nodes[&node].holds { Some(text.clone()) } else { None }
    }
    /// Where a path leads, without a link on the way.
    pub fn real(&self, path: impl AsRef<Path>) -> Option<PathBuf> {
        self.tree.borrow().walk(path.as_ref(), true, true).ok().map(|(real, _)| real)
    }
    /// The same for a link itself. With [`Disk::ignores_case`]: as its name is written there.
    pub fn itself(&self, path: impl AsRef<Path>) -> Option<PathBuf> {
        self.tree.borrow().walk(path.as_ref(), false, true).ok().map(|(real, _)| real)
    }
    /// What is there, and not what it leads to.
    pub fn thing(&self, path: impl AsRef<Path>) -> Option<Thing> {
        self.job_begins();
        let tree = self.tree.borrow();
        let (real, node) = tree.walk(path.as_ref(), false, true).ok()?;
        Some(tree.thing(node, &real))
    }
    /// All that is in a folder, a line for each: its way, its permissions, and its text or where it leads.
    pub fn tree(&self, path: impl AsRef<Path>) -> Vec<String> {
        let tree = self.tree.borrow();
        let mut lines = vec![];
        tree.lines(tree.walk(path.as_ref(), true, true).expect("a folder").1, Path::new(""), &mut lines);
        lines
    }

    /// Everything on it, each folder before what is in it: where, what, and a file's text.
    pub fn all(&self) -> Vec<(PathBuf, Thing, Vec<u8>)> {
        fn within(tree: &Tree, folder: u64, path: &Path, all: &mut Vec<(PathBuf, Thing, Vec<u8>)>) {
            let Holds::Folder { names, .. } = &tree.nodes[&folder].holds else { return };
            for (name, node) in names {
                let (path, it) = (path.join(name), &tree.nodes[node]);
                let text = if let Holds::File(text) = &it.holds { text.clone() } else { vec![] };
                all.push((path.clone(), it.about.clone(), text));
                within(tree, *node, &path, all);
            }
        }
        let mut all = vec![];
        within(&self.tree.borrow(), ROOT, "/".as_ref(), &mut all);
        all
    }
    /// How it is while a job is done.
    pub(super) fn works(&self, is_cancelled: bool, is_full: bool) {
        self.steps.is_cancelled(is_cancelled);
        self.tree.borrow_mut().is_full = is_full;
    }
    /// Where the sign-ins are is looked up once for each job.
    fn job_begins(&self) {
        let credentials = Credentials::on(&*self.tree.borrow(), &places_of(HOME.as_ref()));
        self.tree.borrow_mut().credentials = credentials;
    }
    /// What a worker has of it, for one job.
    pub fn files(&self) -> impl Files + use<> {
        self.job_begins();
        Acts { drive: self.clone(), gate: self.steps.clone() }
    }
}
/// A line of [`Disk::tree`].
pub fn line(way: &Path, kind: Kind, mode: u32, holds: &str) -> String {
    let way = way.display();
    match kind {
        Kind::File => format!("{way} {mode:o}: {holds}"),
        Kind::Folder => format!("{way}/ {mode:o}"),
        Kind::Link => format!("{way} -> {holds}"),
        Kind::Other => format!("{way} |"),
    }
}

impl Tree {
    fn node(&mut self, node: u64) -> &mut Node {
        self.nodes.get_mut(&node).expect("nothing is forgotten")
    }
    fn names_of(&mut self, folder: u64) -> &mut BTreeMap<OsString, u64> {
        let Holds::Folder { names, .. } = &mut self.node(folder).holds else { panic!("it isn't a folder") };
        names
    }
    fn tick(&mut self) -> i64 {
        self.now += 1;
        self.now
    }
    /// Something in this folder has.
    fn changes(&mut self, folder: u64) {
        self.node(folder).about.written = self.tick();
    }
    fn may(&self, node: u64, what: u32) -> Result<(), Errno> {
        let Thing { mode, kind, .. } = self.nodes[&node].about;
        if kind == Kind::Other || mode & what == what { Ok(()) } else { Err(Errno::ACCESS) }
    }

    /// What has this name in a folder, as it is written there.
    fn child(&self, folder: u64, name: &OsStr, anyway: bool) -> Result<(OsString, u64), Errno> {
        let Holds::Folder { names, .. } = &self.nodes[&folder].holds else { return Err(Errno::NOTDIR) };
        if !anyway {
            self.may(folder, SEARCH)?;
        }
        if name.len() > NAME_MOST {
            return Err(Errno::NAMETOOLONG);
        }
        let same = |other: &OsStr| other == name || (self.ignores_case && other.to_string_lossy().to_lowercase() == name.to_string_lossy().to_lowercase());
        let found = names.get_key_value(name).or_else(|| names.iter().find(|(other, _)| same(other)));
        found.map(|(name, node)| (name.clone(), *node)).ok_or(Errno::NOENT)
    }
    /// Where a path leads. `follows`: also if there is a link at its end. `anyway`: whatever the permissions say.
    fn walk(&self, path: &Path, follows: bool, anyway: bool) -> Result<(PathBuf, u64), Errno> {
        let parts = |path: &Path| path.components().rev().map(|part| part.as_os_str().to_owned()).collect::<Vec<_>>();
        let (mut left, mut way, mut links) = (parts(path), vec![], 0);
        while let Some(part) = left.pop() {
            match Path::new(&part).components().next() {
                Some(Component::RootDir) => way.clear(),
                Some(Component::ParentDir) => drop(way.pop()),
                Some(Component::Normal(name)) => {
                    let here = way.last().map_or(ROOT, |(_, node)| *node);
                    let (name, node) = self.child(here, name, anyway)?;
                    match &self.nodes[&node].about.link {
                        Some(to) if follows || !left.is_empty() => {
                            links += 1;
                            if links > LINKS_MOST {
                                return Err(Errno::LOOP);
                            }
                            left.extend(parts(to.as_ref()));
                        }
                        _ => way.push((name, node)),
                    }
                }
                _ => {}
            }
        }
        let node = way.last().map_or(ROOT, |(_, node)| *node);
        Ok((way.iter().fold("/".into(), |path: PathBuf, (name, _)| path.join(name)), node))
    }

    fn is_sign_in(&self, node: u64) -> bool {
        self.credentials.is_sign_in(self.nodes[&node].about.id)
    }
    fn thing(&self, node: u64, path: &Path) -> Thing {
        let about = &self.nodes[&node].about;
        let is_one = |path: &Path, node| self.credentials.is_credential(path) || self.is_sign_in(node);
        let leads = || about.link.is_some() && self.walk(path, true, false).is_ok_and(|(real, node)| is_one(&real, node));
        let sign_in = match about.kind {
            _ if is_one(path, node) || leads() => SignIn::Is,
            Kind::Folder if self.credentials.is_above_one(path) => SignIn::Holds,
            _ => SignIn::No,
        };
        Thing { sign_in, ..about.clone() }
    }

    // ---- as a test does it
    fn there(&self, path: &Path) -> u64 {
        self.walk(path, false, true).unwrap_or_else(|_| panic!("nothing is at {}", path.display())).1
    }
    /// Its folder, and its name: as it is written there, if something has it.
    fn above(&mut self, path: &Path) -> (u64, OsString) {
        let (folder, name) = (self.folder_at(path.parent().expect("in a folder")), path.file_name().expect("a name"));
        (folder, self.child(folder, name, true).map_or(name.into(), |(name, _)| name))
    }
    fn folder_at(&mut self, path: &Path) -> u64 {
        if let Ok((_, node)) = self.walk(path, true, true) {
            return node;
        }
        let (above, name) = self.above(path);
        self.new_in(above, name, Holds::Folder { names: BTreeMap::new(), gone: false }, 0o755, None)
    }
    fn new_at(&mut self, path: &Path, holds: Holds, mode: u32, link: Option<OsString>) -> u64 {
        let (folder, name) = self.above(path);
        assert!(self.child(folder, &name, true).is_err(), "{} is taken", path.display());
        self.new_in(folder, name, holds, mode, link)
    }
    fn drop_at(&mut self, path: &Path) {
        if let Ok((real, _)) = self.walk(path, false, true) {
            let (folder, name) = self.above(&real);
            self.drop_name(folder, &name);
        }
    }

    // ---- what both do
    fn new_in(&mut self, folder: u64, name: OsString, holds: Holds, mode: u32, link: Option<OsString>) -> u64 {
        self.last += 1;
        let (ino, now) = (self.last, self.tick());
        let kind = match (&holds, &link) {
            (Holds::File(_), _) => Kind::File,
            (Holds::Folder { .. }, _) => Kind::Folder,
            (_, Some(_)) => Kind::Link,
            _ => Kind::Other,
        };
        let id = Id { dev: self.nodes[&folder].about.id.dev, ino, born: now };
        let about = Thing { id, kind, size: 0, written: now, mode, names: 1, link, is_mount: false, sign_in: SignIn::No };
        self.nodes.insert(ino, Node { about, holds });
        self.names_of(folder).insert(name, ino);
        self.changes(folder);
        ino
    }
    fn set_text(&mut self, node: u64, text: Vec<u8>) {
        let now = self.tick();
        let node = self.node(node);
        let Holds::File(was) = &mut node.holds else { panic!("it isn't a file") };
        (node.about.size, node.about.written, *was) = (text.len() as u64, now, text);
    }
    fn frees(&mut self, bytes: u64) {
        self.room = self.room.map(|room| room + bytes);
    }
    /// With all that is in it.
    fn drop_name(&mut self, folder: u64, name: &OsStr) {
        let node = self.names_of(folder).remove(name).expect("it is there");
        self.changes(folder);
        self.frees(1);
        let it = self.node(node);
        let inner = match &mut it.holds {
            Holds::Folder { names, gone } => {
                *gone = true;
                names.keys().cloned().collect()
            }
            _ => vec![],
        };
        it.about.names -= 1;
        let freed = if it.about.names == 0 { it.about.size } else { 0 };
        self.frees(freed);
        inner.iter().for_each(|name| self.drop_name(node, name));
    }
    fn lines(&self, folder: u64, way: &Path, lines: &mut Vec<String>) {
        let Holds::Folder { names, .. } = &self.nodes[&folder].holds else { panic!("it isn't a folder") };
        for (name, node) in names {
            let (way, Node { about, holds }) = (way.join(name), &self.nodes[node]);
            let holds = match holds {
                Holds::File(text) => String::from_utf8_lossy(text).into_owned(),
                _ => about.link.as_ref().map_or(String::new(), |to| to.to_string_lossy().into_owned()),
            };
            lines.push(line(&way, about.kind, about.mode, &holds));
            if about.kind == Kind::Folder {
                self.lines(*node, &way, lines);
            }
        }
    }

    // ---- as the system does it for a program
    fn takes(&mut self, bytes: u64) -> Result<(), Errno> {
        if self.is_full {
            return Err(Errno::NOSPC);
        }
        if let Some(room) = &mut self.room {
            *room = room.checked_sub(bytes).ok_or(Errno::NOSPC)?;
        }
        Ok(())
    }
    fn is_free(&self, folder: u64, name: &OsStr) -> Result<(), Errno> {
        match self.child(folder, name, false) {
            Err(Errno::NOENT) if matches!(self.nodes[&folder].holds, Holds::Folder { gone: false, .. }) => Ok(()),
            there => there.and(Err(Errno::EXIST)),
        }
    }
    fn add(&mut self, folder: &Folder, name: &OsStr, holds: Holds, mode: u32, link: Option<OsString>) -> Result<u64, Errno> {
        self.is_free(folder.node, name)?;
        self.may(folder.node, WRITE)?;
        self.takes(1)?;
        Ok(self.new_in(folder.node, name.into(), holds, mode & !MASK, link))
    }
    /// The one that is to go, as its folder has it.
    fn going(&self, folder: &Folder, name: &OsStr) -> Result<(OsString, u64), Errno> {
        let found = self.child(folder.node, name, false)?;
        self.may(folder.node, WRITE)?;
        Ok(found)
    }
    fn is_in(&self, node: u64, folder: u64) -> bool {
        node == folder || matches!(&self.nodes[&folder].holds, Holds::Folder { names, .. } if names.values().any(|inner| self.is_in(node, *inner)))
    }
    fn open_file(&self, path: &Path, follows: bool) -> Result<(PathBuf, u64), ReadError> {
        if self.credentials.is_credential(path) {
            return Err(ReadError::Credential);
        }
        let (real, node) = self.walk(path, follows, false)?;
        let kind = self.nodes[&node].about.kind;
        if kind == Kind::Link {
            return Err(ReadError::Link);
        }
        self.may(node, READ)?;
        if kind != Kind::File {
            return Err(ReadError::NotAFile);
        }
        if self.is_sign_in(node) || self.credentials.is_credential(&real) {
            return Err(ReadError::Credential);
        }
        Ok((real, node))
    }
    fn text(&self, node: u64) -> &[u8] {
        let Holds::File(text) = &self.nodes[&node].holds else { panic!("it isn't a file") };
        text
    }
    fn save(&mut self, to: &Path, text: &[u8], instead_of: Option<[u8; 32]>, most: usize) -> Result<Saved, Why> {
        let there = match self.open_file(to, false) {
            Err(ReadError::Missing) => None,
            Err(ReadError::Io(why)) => return Err(Why::Failed(why)),
            Err(why) => return Err(Why::Failed(io::Error::other(why.to_string()))),
            Ok((_, node)) if self.text(node).len() > most => return Err(Why::TooLarge),
            Ok((_, node)) => Some(node),
        };
        if there.map(|node| sha2::Sha256::digest(self.text(node)).into()) != instead_of {
            return Err(Why::Changed);
        }
        if text.len() > most {
            return Err(Why::TooLarge);
        }
        if there.is_some_and(|node| self.may(node, WRITE).is_err()) {
            return Err(Why::ReadOnly);
        }
        let failed = |why: Errno| Why::Failed(why.into());
        let (path, _) = self.walk(to.parent().unwrap_or(to), true, false).map_err(failed)?;
        let folder = self.open(&path).map_err(failed)?;
        let (name, mode) = there.map_or((to.file_name().unwrap_or_default().into(), 0o666 & !MASK), |node| {
            (self.child(folder.node, to.file_name().unwrap_or_default(), false).expect("it is there").0, self.nodes[&node].about.mode)
        });
        self.may(folder.node, WRITE | SEARCH).and_then(|()| self.takes(1 + text.len() as u64)).map_err(failed)?;
        if there.is_some() {
            self.drop_name(folder.node, &name);
        }
        let node = self.new_in(folder.node, name, Holds::File(vec![]), mode, None);
        self.set_text(node, text.into());
        let Thing { id, size, written, mode, .. } = self.nodes[&node].about;
        let stamp = Stamp { dev: id.dev, ino: id.ino, size, written: written.into(), mode };
        // (to have the disk keep a name its folder is opened to be read)
        Ok(self.may(folder.node, READ).map_or_else(|why| Saved::NotKept(stamp, why.into()), |()| Saved::Saved(stamp)))
    }
    fn open(&self, path: &Path) -> Result<Folder, Errno> {
        let mut folder = Folder { node: ROOT, path: "/".into() };
        for part in path.components() {
            match part {
                Component::RootDir => {}
                Component::Normal(name) => folder = self.enter(&folder, name)?,
                _ => return Err(Errno::INVAL),
            }
        }
        Ok(folder)
    }
    fn enter(&self, within: &Folder, name: &OsStr) -> Result<Folder, Errno> {
        let (name, node) = self.child(within.node, name, false)?;
        match self.nodes[&node].about.kind {
            Kind::Folder => self.may(node, SEARCH).map(|()| Folder { node, path: within.path.join(name) }),
            Kind::Link => Err(Errno::LOOP),
            _ => Err(Errno::NOTDIR),
        }
    }
}

impl Sees for Tree {
    fn real(&self, path: &Path) -> Option<PathBuf> {
        self.walk(path, true, false).ok().map(|(real, _)| real)
    }
    fn file(&self, path: &Path) -> Option<Id> {
        let Thing { kind, id, .. } = self.nodes[&self.walk(path, true, false).ok()?.1].about;
        (kind == Kind::File).then_some(id)
    }
    fn is_folder(&self, path: &Path) -> bool {
        self.walk(path, true, false).is_ok_and(|(_, node)| self.nodes[&node].about.kind == Kind::Folder)
    }
    fn names(&self, folder: &Path) -> Vec<OsString> {
        let Ok((_, node)) = self.walk(folder, true, false) else { return vec![] };
        let Holds::Folder { names, .. } = &self.nodes[&node].holds else { return vec![] };
        if self.may(node, READ | SEARCH).is_ok() { names.keys().cloned().collect() } else { vec![] }
    }
}

/// A folder that is open, and where it was then.
pub struct Folder {
    node: u64,
    path: PathBuf,
}
pub struct File {
    node: u64,
    path: PathBuf,
    at: usize,
}

impl Drive for Disk {
    type Folder = Folder;
    type File = File;

    fn open(&mut self, path: &Path) -> Result<Folder, Errno> {
        self.tree.borrow().open(path)
    }
    fn enter(&mut self, within: &Folder, name: &OsStr) -> Result<Folder, Errno> {
        self.tree.borrow().enter(within, name)
    }
    fn real(&mut self, path: &Path) -> Result<(PathBuf, Thing), Errno> {
        let tree = self.tree.borrow();
        let (real, node) = tree.walk(path, true, false)?;
        let is = tree.thing(node, &real);
        Ok((real, is))
    }
    fn about(&mut self, within: &Folder, name: &OsStr) -> Result<Thing, Errno> {
        let tree = self.tree.borrow();
        let (name, node) = tree.child(within.node, name, false)?;
        Ok(tree.thing(node, &within.path.join(name)))
    }
    fn names(&mut self, folder: &Folder, most: usize) -> Result<(Vec<OsString>, bool), Errno> {
        let tree = self.tree.borrow();
        tree.may(folder.node, READ | SEARCH)?;
        let Holds::Folder { names, .. } = &tree.nodes[&folder.node].holds else { return Err(Errno::NOTDIR) };
        Ok((names.keys().take(most).cloned().collect(), names.len() > most))
    }

    fn new_folder(&mut self, within: &Folder, name: &OsStr, mode: u32) -> Result<(), Errno> {
        self.tree.borrow_mut().add(within, name, Holds::Folder { names: BTreeMap::new(), gone: false }, mode, None).map(drop)
    }
    fn new_link(&mut self, within: &Folder, name: &OsStr, to: &OsStr) -> Result<(), Errno> {
        self.tree.borrow_mut().add(within, name, Holds::Nothing, 0, Some(to.into())).map(drop)
    }
    fn new_file(&mut self, within: &Folder, name: &OsStr, mode: u32) -> Result<File, Errno> {
        let node = self.tree.borrow_mut().add(within, name, Holds::File(vec![]), mode, None)?;
        Ok(File { node, path: within.path.join(name), at: 0 })
    }
    fn rename(&mut self, from: (&Folder, &OsStr), to: (&Folder, &OsStr)) -> Result<(), Errno> {
        let tree = &mut *self.tree.borrow_mut();
        let dev = |tree: &Tree, folder: &Folder| tree.nodes[&folder.node].about.id.dev;
        if dev(tree, from.0) != dev(tree, to.0) {
            return Err(Errno::XDEV);
        }
        let (name, node) = tree.child(from.0.node, from.1, false)?;
        tree.is_free(to.0.node, to.1)?;
        if tree.is_in(to.0.node, node) {
            return Err(Errno::INVAL);
        }
        tree.may(from.0.node, WRITE)?;
        tree.may(to.0.node, WRITE)?;
        // (its `..` changes)
        if from.0.node != to.0.node && tree.nodes[&node].about.kind == Kind::Folder {
            tree.may(node, WRITE)?;
        }
        if tree.nodes[&node].about.is_mount {
            return Err(Errno::BUSY);
        }
        tree.names_of(from.0.node).remove(&name);
        tree.names_of(to.0.node).insert(to.1.into(), node);
        tree.changes(from.0.node);
        tree.changes(to.0.node);
        Ok(())
    }

    fn file(&mut self, within: &Folder, name: &OsStr) -> Result<File, Errno> {
        let tree = self.tree.borrow();
        let (name, node) = tree.child(within.node, name, false)?;
        let path = within.path.join(name);
        let is = tree.thing(node, &path);
        match is.kind {
            Kind::Link => return Err(Errno::LOOP),
            _ => tree.may(node, READ)?,
        }
        match is {
            Thing { kind: Kind::File, sign_in: SignIn::No, .. } => Ok(File { node, path, at: 0 }),
            Thing { kind: Kind::File, .. } => Err(Errno::ACCESS),
            _ => Err(Errno::LOOP),
        }
    }
    fn about_file(&mut self, file: &File) -> Result<Thing, Errno> {
        Ok(self.tree.borrow().thing(file.node, &file.path))
    }
    fn read(&mut self, file: &mut File, into: &mut [u8]) -> Result<usize, Errno> {
        let tree = self.tree.borrow();
        let rest = tree.text(file.node).get(file.at..).unwrap_or_default();
        let count = rest.len().min(into.len());
        into[..count].copy_from_slice(&rest[..count]);
        file.at += count;
        Ok(count)
    }
    fn write(&mut self, file: &mut File, bytes: &[u8]) -> Result<(), Errno> {
        let tree = &mut *self.tree.borrow_mut();
        tree.takes(bytes.len() as u64)?;
        let text = [tree.text(file.node), bytes].concat();
        tree.set_text(file.node, text);
        Ok(())
    }
    fn set_mode(&mut self, of: Open<'_, Self>, mode: u32) -> Result<(), Errno> {
        let (Open::Folder(Folder { node, .. }) | Open::File(File { node, .. })) = of;
        self.tree.borrow_mut().node(*node).about.mode = mode;
        Ok(())
    }
    /// (what is lost with the power, nobody tests on this one)
    fn sync(&mut self, of: Open<'_, Self>, _: Sync) -> Result<(), Errno> {
        if let Open::Folder(folder) = of { self.tree.borrow().may(folder.node, READ | SEARCH) } else { Ok(()) }
    }

    fn unlink(&mut self, within: &Folder, name: &OsStr) -> Result<(), Errno> {
        let tree = &mut *self.tree.borrow_mut();
        let (name, node) = tree.going(within, name)?;
        if tree.nodes[&node].about.kind == Kind::Folder {
            return Err(Errno::ISDIR);
        }
        tree.drop_name(within.node, &name);
        Ok(())
    }
    fn remove_folder(&mut self, within: &Folder, name: &OsStr) -> Result<(), Errno> {
        let tree = &mut *self.tree.borrow_mut();
        let (name, node) = tree.going(within, name)?;
        match &tree.nodes[&node] {
            Node { about, .. } if about.is_mount => return Err(Errno::BUSY),
            Node { holds: Holds::Folder { names, .. }, .. } if names.is_empty() => {}
            Node { holds: Holds::Folder { .. }, .. } => return Err(Errno::NOTEMPTY),
            _ => return Err(Errno::NOTDIR),
        }
        tree.drop_name(within.node, &name);
        Ok(())
    }
    fn unlock(&mut self, within: &Folder, name: &OsStr) -> Result<(), Errno> {
        let tree = &mut *self.tree.borrow_mut();
        let (_, node) = tree.child(within.node, name, false)?;
        tree.node(node).about.mode = 0o700;
        Ok(())
    }

    fn read_whole(&mut self, path: &Path, most: usize, over: Over) -> Result<Whole, ReadError> {
        let tree = self.tree.borrow();
        let (real, node) = tree.open_file(path, true)?;
        let text = tree.text(node);
        let cut = text.len() > most;
        let bytes = match over {
            Over::Refuse if cut => return Err(ReadError::TooLarge),
            Over::Tail => &text[text.len().saturating_sub(most)..],
            _ => &text[..text.len().min(most)],
        };
        Ok(Whole { bytes: bytes.into(), cut, is: tree.thing(node, &real), real })
    }
    fn save(&mut self, to: &Path, text: &[u8], instead_of: Option<[u8; 32]>, most: usize) -> Saved {
        self.tree.borrow_mut().save(to, text, instead_of, most).unwrap_or_else(Saved::Untouched)
    }
    fn bin(&self) -> Bin {
        if self.tree.borrow().trash_says_nothing { Bin::Systems } else { Bin::Folder(trash_of(HOME.as_ref())) }
    }
    fn trash(&mut self, path: &Path) -> Result<Option<PathBuf>, Errno> {
        self.tree.borrow().walk(path, false, false)?;
        let into = format!("{HOME}/.Trash/{}", self.nonce());
        Disk::rename(self, path, &into);
        Ok(None)
    }

    fn nonce(&mut self) -> String {
        format!("{:016x}", self.tree.borrow_mut().tick())
    }
    fn local_time(&self) -> String {
        TODAY.into()
    }
}
