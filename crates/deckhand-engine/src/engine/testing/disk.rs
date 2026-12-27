//! A small disk in memory, for whoever tests a domain: a tree with identities, kinds, permissions, times and links, one or
//! more disks in it, room that can run out, a Trash, and somebody else who works on it.
//!
//! It is a [`Drive`](deckhand_files::acts::Drive), so the acts on it are the ones that the program does: `deckhand_files::acts`.
//! That it does the same as this machine's disk is shown by random steps on both (`engine/proofs/disk/same.rs`), which has a list
//! of what differs. This file is what a test does with it.

mod drive;
mod steps;
mod tree;

use std::{
    cell::RefCell,
    ffi::OsString,
    path::{Path, PathBuf},
    rc::Rc,
};

use deckhand_files::{
    acts::{self, Acts, Gate as _, Kind, Sync, Thing},
    credentials::{Credentials, Places},
    system::{System, Trash},
};

pub use self::steps::{Steps, until_killed};
use self::{
    drive::Breaks,
    tree::{Holds, Trashes, Tree},
};
use super::HOME;
use crate::engine::io::files::Files;
use deckhand_protocol::text::Wall;

/// What a system does with a folder that its owner can't write to.
#[derive(Clone, Copy, Default)]
pub struct Locked {
    /// Gives it another name, in the same folder.
    pub renames: bool,
    pub removes: bool,
}

/// Every copy of it is the same disk. It has the user's home, `/w`, and nothing in them.
#[derive(Clone)]
pub struct Disk {
    tree: Rc<RefCell<Tree>>,
    steps: Steps,
    breaks: Rc<RefCell<Breaks>>,
    /// Where the sign-ins are, and after how many changes that was looked up.
    sign_ins: Rc<RefCell<(u64, Rc<Credentials>)>>,
}
impl Default for Disk {
    fn default() -> Self {
        let disk = Self { tree: Rc::new(RefCell::new(Tree::new())), steps: Steps::default(), breaks: Rc::default(), sign_ins: Rc::default() };
        disk.folder(HOME);
        disk.folder("/w");
        disk
    }
}

/// Files, and what happens in the middle of their acts: a worker's git and its programs have the same.
pub trait Stepped: Files {
    fn steps(&self) -> Steps;
}
impl<D> Stepped for Acts<D, Steps>
where
    Self: Files,
{
    fn steps(&self) -> Steps {
        self.gate.clone()
    }
}

/// This machine's disk, for a `Work` of a domain's in a temporary folder: the very hands that the program gives its workers.
/// `home` is where the sign-ins are looked for, and what is trashed goes into a folder in it, never into the user's own Trash.
pub fn real(home: &Path, steps: &Steps) -> impl Stepped + use<> {
    Acts { drive: System::new(&places_of(home), Trash::Folder(trash_of(home))), gate: steps.clone() }
}
fn places_of(home: &Path) -> Places {
    Places { home: Some(home.into()), data: home.join(".local/share/deckhand"), ..Places::default() }
}
fn trash_of(home: &Path) -> PathBuf {
    home.join(".local/share/Trash")
}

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
    /// `Outside::puts_own`, as `deckhand_files::write::own` does it.
    pub fn puts_own(&self, path: &Path, bytes: &[u8]) -> Result<(), acts::Errno> {
        // (a core can be killed right before it)
        self.steps.through(&mut || _ = self.steps.goes_on());
        let tree = &mut *self.tree.borrow_mut();
        tree.takes(bytes.len() as u64 + 1)?;
        tree.make_folders(path.parent().expect("in a folder"))?;
        tree.drop_at(path);
        let node = tree.new_at(path, Holds::File(vec![]), 0o600, None);
        tree.set_text(node, bytes.into());
        Ok(())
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
    /// A pipe or a socket.
    pub fn pipe(&self, path: impl AsRef<Path>) {
        self.tree.borrow_mut().new_at(path.as_ref(), Holds::Nothing, 0, None);
    }
    /// Another disk, in this folder: what was there isn't seen any more.
    pub fn mount(&self, path: impl AsRef<Path>) {
        let tree = &mut *self.tree.borrow_mut();
        tree.drop_at(path.as_ref());
        let node = tree.new_at(path.as_ref(), Holds::folder(), 0o755, None);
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
    /// Neither the user nor their group owns this, so only the last three permission bits apply.
    pub fn not_ours(&self, path: impl AsRef<Path>) {
        let tree = &mut *self.tree.borrow_mut();
        let node = tree.there(path.as_ref());
        tree.node(node).owned = false;
    }
    /// From now on so many bytes fit, and each name takes one, too.
    pub fn has_room(&self, bytes: Option<u64>) {
        self.tree.borrow_mut().room = bytes;
    }
    /// `respells`: a plain rename writes a name in another way, as on a Mac. On Linux it does nothing.
    pub fn ignores_case(&self, respells: bool) {
        let tree = &mut *self.tree.borrow_mut();
        (tree.ignores_case, tree.respells) = (true, respells);
        tree.changed += 1;
    }
    /// From now on two names can't be exchanged in one step.
    pub fn never_exchanges(&self) {
        self.tree.borrow_mut().never_exchanges = true;
    }
    /// What it does with a folder that its owner can't write to. By itself nothing, so that no act counts on it.
    pub fn locked(&self, does: Locked) {
        self.tree.borrow_mut().locked = does;
    }
    /// Whether `realpath` takes `file/.` for the file, as a Mac's does.
    pub fn passes_files(&self, does: bool) {
        self.tree.borrow_mut().passes_files = does;
    }
    /// Whether unlisted agent folders are told by their files, as on this machine.
    pub fn marks_folders(&self, does: bool) {
        self.tree.borrow_mut().marks_folders = does;
    }
    /// What is trashed goes by the system, and not into a folder as on Linux. `says`: whether it tells where it put something.
    pub fn has_the_systems_trash(&self, says: bool) {
        self.tree.borrow_mut().trash = Trashes::Systems { says };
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
        // (as of now. A job that is in its middle keeps what it knows)
        let of_job = self.job_begins();
        let tree = &mut *self.tree.borrow_mut();
        let is = tree.walk(path.as_ref(), false, true).ok().map(|(real, node)| tree.thing(node, &real));
        tree.credentials = of_job;
        is
    }
    /// The same, but it doesn't say whether that is a sign-in.
    pub fn about(&self, path: impl AsRef<Path>) -> Option<Thing> {
        let tree = self.tree.borrow();
        let (_, node) = tree.walk(path.as_ref(), false, true).ok()?;
        Some(tree.nodes[&node].about.clone())
    }
    /// All that is in a folder, a line for each: its way, its permissions, and its text or where it leads.
    pub fn tree(&self, path: impl AsRef<Path>) -> Vec<String> {
        let root = self.real(path).expect("a folder");
        let line = |(at, is, text): &(PathBuf, Thing, Vec<u8>)| {
            let way = at.strip_prefix(&root).ok().filter(|way| !way.as_os_str().is_empty())?.display();
            let to = || is.link.as_ref().unwrap_or(&OsString::new()).to_string_lossy().into_owned();
            Some(match is.kind {
                Kind::File => format!("{way} {:o}: {}", is.mode, String::from_utf8_lossy(text)),
                Kind::Folder => format!("{way}/ {:o}", is.mode),
                Kind::Link => format!("{way} -> {}", to()),
                Kind::Other => format!("{way} |"),
            })
        };
        self.all().iter().filter_map(line).collect()
    }
    /// What in this folder, and whether itself, the disk wasn't given yet: files by their text, folders by the names in them.
    pub fn unsynced(&self, path: impl AsRef<Path>) -> Vec<PathBuf> {
        let is_new = |(at, is, _): &(PathBuf, Thing, Vec<u8>)| at.starts_with(&path) && self.tree.borrow().unsynced.contains(&is.id.ino);
        self.all().into_iter().filter(is_new).map(|(at, ..)| at).collect()
    }
    /// How far each sync went since somebody asked.
    pub fn syncs(&self) -> Vec<Sync> {
        std::mem::take(&mut self.tree.borrow_mut().syncs)
    }
    /// Everything on it, each folder before what is in it: where, what, and a file's text.
    pub fn all(&self) -> Vec<(PathBuf, Thing, Vec<u8>)> {
        self.tree.borrow().all()
    }

    /// How it is while a job is done, and what time it is then at least.
    pub(super) fn works(&self, is_cancelled: bool, is_full: bool, at: Wall) {
        self.steps.is_cancelled(is_cancelled);
        let tree = &mut *self.tree.borrow_mut();
        tree.is_full = is_full;
        tree.now = tree.now.max(at.ms() * 1_000_000);
    }
    /// Where the sign-ins are is looked up once for each job (here only if anything was changed: it takes long). What the one before
    /// knew.
    fn job_begins(&self) -> Rc<Credentials> {
        let (tree, known) = (&mut *self.tree.borrow_mut(), &mut *self.sign_ins.borrow_mut());
        if known.0 != tree.changed {
            *known = (tree.changed, Rc::new(Credentials::on(tree, &places_of(HOME.as_ref()))));
        }
        std::mem::replace(&mut tree.credentials, known.1.clone())
    }
    /// What a worker has of it, for one job.
    pub fn files(&self) -> impl Stepped + use<> {
        self.job_begins();
        Acts { drive: self.clone(), gate: self.steps.clone() }
    }
}
