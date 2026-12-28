//! What the acts need of a disk, as the made-up one has it: each call as the system does it for a program, by its permissions and
//! its room. And a disk that breaks, or a core that is killed, between any two calls.

use std::{
    cell::{Ref, RefMut},
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};

use deckhand_files::{
    acts::{Bin, Drive, Errno, Id, Kind, Open, Over, ReadError, SavePolicy, SignIn, Sync, Thing, Was, Whole, is_own},
    save::{Saved, Why},
};

use super::{
    Disk, HOME, trash_of,
    tree::{Holds, Node, READ, SEARCH, Trashes, Tree, WRITE},
};

/// What the user's clock says.
const TODAY: &str = "2026-01-02T03:04:05";

type Does = Box<dyn FnOnce(&Disk)>;
/// What is to happen between two calls, counted from when it was said.
#[derive(Default)]
pub(super) struct Breaks {
    calls: usize,
    reads: usize,
    others: Vec<(usize, Does)>,
    /// The first one that fails, and how many do.
    fails: Option<(usize, usize)>,
    changes: usize,
    dies: Option<usize>,
}

/// An act asks whether it goes on only between its own steps. The system doesn't, and nobody else does.
impl Disk {
    /// Somebody else does this right before call number `after` from now on (0 is the first), whatever that call is for.
    pub fn at_call(&self, after: usize, does: impl FnOnce(&Self) + 'static) {
        let breaks = &mut *self.breaks.borrow_mut();
        breaks.others.push((breaks.calls + after, Box::new(does)));
    }
    /// How many calls there were since all was well.
    pub fn calls(&self) -> usize {
        self.breaks.borrow().calls
    }
    /// Whole-file reads since all was well, not counting directory listings or metadata.
    pub fn reads(&self) -> usize {
        self.breaks.borrow().reads
    }
    /// After so many calls from now on so many fail.
    pub fn fails(&self, after: usize, times: usize) {
        let breaks = &mut *self.breaks.borrow_mut();
        breaks.fails = Some((breaks.calls + after, times));
    }
    /// After so many changes from now on the core is killed: [`until_killed`](super::until_killed).
    pub fn dies(&self, after: usize) {
        let breaks = &mut *self.breaks.borrow_mut();
        breaks.dies = Some(breaks.changes + after);
    }
    /// Nothing goes wrong any more, and nobody does anything. Whether all went well.
    pub fn is_well(&self) -> bool {
        let Breaks { calls, fails, changes, dies, .. } = self.breaks.take();
        !fails.is_some_and(|(after, _)| calls > after) && !dies.is_some_and(|after| changes > after)
    }

    /// Each call begins with it.
    fn is_called(&self) {
        let now: Vec<_> = {
            let breaks = &mut *self.breaks.borrow_mut();
            breaks.calls += 1;
            breaks.others.extract_if(.., |(after, _)| *after < breaks.calls).collect()
        };
        now.into_iter().for_each(|(_, does)| does(self));
    }
    /// For a call that only looks.
    fn looks(&self) -> Result<Ref<'_, Tree>, Errno> {
        self.is_called();
        let breaks = self.breaks.borrow();
        match breaks.fails {
            Some((after, times)) if breaks.calls > after && breaks.calls - after <= times => Err(Errno::IO),
            _ => Ok(self.tree.borrow()),
        }
    }
    /// For one that changes something.
    fn changes(&self) -> Result<RefMut<'_, Tree>, Errno> {
        drop(self.looks()?);
        let is_dead = {
            let breaks = &mut *self.breaks.borrow_mut();
            breaks.changes += 1;
            breaks.dies.is_some_and(|after| breaks.changes > after)
        };
        if is_dead { self.steps.kill() } else { Ok(self.tree.borrow_mut()) }
    }
}

/// A folder that is open, and where it was then.
pub struct Folder {
    pub(super) node: u64,
    pub(super) path: PathBuf,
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
        self.looks()?.open(path)
    }
    fn enter(&mut self, within: &Folder, name: &OsStr) -> Result<Folder, Errno> {
        self.looks()?.enter(within, name)
    }
    fn share_logs(&mut self, folder: Folder) -> Result<Folder, Errno> {
        Ok(folder)
    }
    fn real(&mut self, path: &Path) -> Result<(PathBuf, Thing), Errno> {
        let tree = self.looks()?;
        let (real, node) = tree.walk(path, true, false)?;
        let is = tree.thing(node, &real);
        Ok((real, is))
    }
    fn writable(&mut self, path: &Path) -> bool {
        self.looks().is_ok_and(|tree| tree.walk(path, true, false).is_ok_and(|(_, node)| tree.may(node, WRITE).is_ok()))
    }
    fn about(&mut self, within: &Folder, name: &OsStr) -> Result<Thing, Errno> {
        let tree = self.looks()?;
        let (name, node) = tree.child(within.node, name, false)?;
        Ok(tree.thing(node, &within.path.join(name)))
    }
    fn names_after(&mut self, folder: &Folder, after: Option<&OsStr>, most: usize) -> Result<(Vec<OsString>, bool), Errno> {
        let tree = self.looks()?;
        tree.may(folder.node, READ | SEARCH)?;
        let Holds::Folder { names, .. } = &tree.nodes[&folder.node].holds else { return Err(Errno::NOTDIR) };
        let mut names = names.keys().filter(|name| after.is_none_or(|after| ***name > *after));
        Ok((names.by_ref().take(most).cloned().collect(), names.next().is_some()))
    }

    fn ignores_case(&mut self, _: &Folder) -> bool {
        self.is_called();
        self.tree.borrow().ignores_case
    }

    fn path(&mut self, folder: &Folder) -> PathBuf {
        self.is_called();
        self.tree.borrow().path_of(folder.node).unwrap_or_else(|| folder.path.clone())
    }

    fn new_folder(&mut self, within: &Folder, name: &OsStr, mode: u32) -> Result<(), Errno> {
        self.changes()?.add(within, name, Holds::folder(), mode, None).map(drop)
    }
    fn new_link(&mut self, within: &Folder, name: &OsStr, to: &OsStr) -> Result<(), Errno> {
        self.changes()?.add(within, name, Holds::Nothing, 0, Some(to.into())).map(drop)
    }
    fn new_file(&mut self, within: &Folder, name: &OsStr, mode: u32) -> Result<File, Errno> {
        let node = self.changes()?.add(within, name, Holds::File(vec![]), mode, None)?;
        Ok(File { node, path: within.path.join(name), at: 0 })
    }
    fn rename(&mut self, from: (&Folder, &OsStr), to: (&Folder, &OsStr)) -> Result<(), Errno> {
        let tree = &mut *self.changes()?;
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
        // (its `..` changes. macOS 15 asks this within a folder, too)
        if tree.nodes[&node].about.kind == Kind::Folder && !(from.0.node == to.0.node && tree.locked.renames) {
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

    fn exchange(&mut self, a: (&Folder, &OsStr), b: (&Folder, &OsStr)) -> Result<(), Errno> {
        let tree = &mut *self.changes()?;
        let ends = [a, b].map(|(folder, name)| tree.child(folder.node, name, false).map(|(name, node)| (folder.node, name, node)));
        let [Ok((folder_a, name_a, node_a)), Ok((folder_b, name_b, node_b))] = ends else { return Err(Errno::NOENT) };
        if tree.nodes[&folder_a].about.id.dev != tree.nodes[&folder_b].about.id.dev {
            return Err(Errno::XDEV);
        }
        if tree.never_exchanges || tree.is_in(folder_b, node_a) || tree.is_in(folder_a, node_b) {
            return Err(Errno::INVAL);
        }
        for (folder, node) in [(folder_a, node_a), (folder_b, node_b)] {
            tree.may(folder, WRITE)?;
            if tree.nodes[&node].about.kind == Kind::Folder && !(folder_a == folder_b && tree.locked.renames) {
                tree.may(node, WRITE)?;
            }
            if tree.nodes[&node].about.is_mount {
                return Err(Errno::BUSY);
            }
        }
        tree.names_of(folder_a).insert(name_a, node_b);
        tree.names_of(folder_b).insert(name_b, node_a);
        tree.changes(folder_a);
        tree.changes(folder_b);
        Ok(())
    }

    fn respell(&mut self, within: &Folder, name: &OsStr, new: &OsStr) -> Result<(), Errno> {
        let tree = &mut *self.changes()?;
        // (from a name to that very one is nothing to do, however it is written there)
        let is_same = name == new;
        let (name, node) = tree.child(within.node, name, false)?;
        match tree.child(within.node, new, false)? {
            (other, there) if there == node && other != name => return Ok(()), // (two names of one file: a system says that it did it)
            (_, there) if there != node => return Err(Errno::EXIST),           // (a system would replace it)
            _ => {}
        }
        tree.may(within.node, WRITE)?;
        // (every Mac asks this, also one that gives such a folder another name)
        if tree.nodes[&node].about.kind == Kind::Folder {
            tree.may(node, WRITE)?;
        }
        if tree.respells && !is_same {
            tree.names_of(within.node).remove(&name);
            tree.names_of(within.node).insert(new.into(), node);
            tree.changes(within.node);
        }
        Ok(())
    }

    fn file(&mut self, within: &Folder, name: &OsStr) -> Result<File, Errno> {
        let tree = self.looks()?;
        let (name, node) = tree.child(within.node, name, false)?;
        // (where the folder is by now: somebody can have moved it to where a sign-in is)
        let path = tree.path_of(within.node).ok_or(Errno::NOENT)?.join(name);
        let is = tree.thing(node, &path);
        match is.kind {
            Kind::Link => return Err(Errno::LOOP),
            _ => tree.may(node, READ)?,
        }
        match is {
            Thing { kind: Kind::File, sign_in: SignIn::No | SignIn::Private | SignIn::Agents, .. } => Ok(File { node, path, at: 0 }),
            Thing { kind: Kind::File, .. } => Err(Errno::ACCESS),
            _ => Err(Errno::LOOP),
        }
    }
    fn about_open(&mut self, of: Open<'_, Self>) -> Result<Thing, Errno> {
        let (Open::Folder(Folder { node, path }) | Open::File(File { node, path, .. })) = of;
        Ok(self.looks()?.thing(*node, path))
    }
    fn read(&mut self, file: &mut File, into: &mut [u8]) -> Result<usize, Errno> {
        let tree = self.looks()?;
        let rest = tree.text(file.node).get(file.at..).unwrap_or_default();
        let count = rest.len().min(into.len());
        into[..count].copy_from_slice(&rest[..count]);
        file.at += count;
        Ok(count)
    }
    fn write(&mut self, file: &mut File, bytes: &[u8]) -> Result<(), Errno> {
        let tree = &mut *self.changes()?;
        tree.takes(bytes.len() as u64)?;
        let text = [tree.text(file.node), bytes].concat();
        tree.set_text(file.node, text);
        Ok(())
    }
    fn set_mode(&mut self, of: Open<'_, Self>, mode: u32) -> Result<(), Errno> {
        let tree = &mut *self.changes()?;
        let node = match of {
            // (a system wants it opened to be read for that)
            Open::Folder(Folder { node, .. }) => tree.may(*node, READ | SEARCH).map(|()| node)?,
            Open::File(File { node, .. }) => node,
        };
        tree.node(*node).about.mode = mode;
        Ok(())
    }
    fn sync(&mut self, of: Open<'_, Self>, how: Sync) -> Result<(), Errno> {
        drop(self.looks()?);
        let tree = &mut *self.tree.borrow_mut();
        let node = match of {
            Open::Folder(Folder { node, .. }) => tree.may(*node, READ | SEARCH).map(|()| node)?,
            Open::File(File { node, .. }) => node,
        };
        tree.unsynced.remove(node);
        tree.syncs.push(how);
        Ok(())
    }

    fn unlink(&mut self, within: &Folder, name: &OsStr) -> Result<(), Errno> {
        assert!(is_own(name), "nothing goes by a name that others know");
        let tree = &mut *self.changes()?;
        let (name, node) = tree.going(within, name)?;
        if tree.nodes[&node].about.kind == Kind::Folder {
            return Err(Errno::ISDIR);
        }
        tree.drop_name(within.node, &name);
        Ok(())
    }
    fn remove_folder(&mut self, within: &Folder, name: &OsStr) -> Result<(), Errno> {
        let tree = &mut *self.changes()?;
        let (name, node) = tree.going(within, name)?;
        match &tree.nodes[&node] {
            Node { about, .. } if about.is_mount => return Err(Errno::BUSY),
            Node { holds: Holds::Folder { names, .. }, .. } if names.is_empty() => {}
            Node { holds: Holds::Folder { .. }, .. } => return Err(Errno::NOTEMPTY),
            _ => return Err(Errno::NOTDIR),
        }
        if !tree.locked.removes {
            tree.may(node, WRITE)?;
        }
        tree.drop_name(within.node, &name);
        Ok(())
    }

    fn read_whole(&mut self, path: &Path, most: usize, over: Over) -> Result<Whole, ReadError> {
        self.breaks.borrow_mut().reads += 1;
        let tree = self.looks()?;
        tree.whole(tree.open_file(path, true)?, most, over)
    }
    fn read_to_remember(&mut self, path: &Path, within: Option<&Path>, most: usize) -> Result<Whole, ReadError> {
        self.breaks.borrow_mut().reads += 1;
        let tree = self.looks()?;
        tree.whole(tree.open_to_remember(path, within)?, most, Over::Refuse)
    }
    fn chat(&mut self, path: &Path, root: &Path) -> Result<File, ReadError> {
        let (path, node) = self.looks()?.open_chat(path, root)?;
        Ok(File { node, path, at: 0 })
    }
    fn part(&mut self, file: &File, from: u64, most: usize) -> Result<Vec<u8>, ReadError> {
        let tree = self.looks()?;
        let text = tree.text(file.node);
        let from = text.len().min(from as usize);
        Ok(text[from..text.len().min(from.saturating_add(most))].into())
    }
    fn save(&mut self, to: &Path, text: &[u8], instead_of: Option<Was>, within: Option<Id>, most: usize, policy: SavePolicy) -> Saved {
        let saved = self.changes().map_err(|why| Why::Failed(why.into())).and_then(|mut tree| tree.save(to, text, instead_of, within, most, policy));
        saved.unwrap_or_else(Saved::Untouched)
    }
    fn promises_restore(&self) -> bool {
        self.looks().is_ok_and(|tree| !matches!(tree.trash, Trashes::Systems { says: false }))
    }
    fn bin(&mut self) -> Result<Bin, Errno> {
        if matches!(self.looks()?.trash, Trashes::Systems { .. }) {
            return Ok(Bin::Systems);
        }
        let (tree, trash) = (&mut *self.changes()?, trash_of(HOME.as_ref()));
        Ok(Bin::Folders { files: tree.make_folders(&trash.join("files"))?, info: tree.make_folders(&trash.join("info"))? })
    }
    fn trash(&mut self, path: &Path) -> Result<Option<PathBuf>, Errno> {
        let says = {
            let tree = self.changes()?;
            let (_, node) = tree.walk(path, false, false)?;
            if tree.nodes[&node].about.id.dev != 1 {
                return Err(Errno::XDEV);
            }
            matches!(tree.trash, Trashes::Systems { says: true })
        };
        let into = PathBuf::from(format!("{HOME}/.Trash/{}", self.nonce()));
        Disk::rename(self, path, &into);
        Ok(says.then_some(into))
    }

    fn is_secret(&self, path: &Path) -> bool {
        let tree = self.tree.borrow();
        let credentials = tree.credentials.clone();
        let is_cred = if tree.marks_folders { credentials.is_credential_on(&*tree, path) } else { credentials.is_credential(path) };
        is_cred || credentials.is_secret_place(path)
    }
    fn class(&self, path: &Path) -> SignIn {
        let tree = self.tree.borrow();
        let credentials = tree.credentials.clone();
        if tree.marks_folders { credentials.class_on(&*tree, path) } else { credentials.class(path) }
    }
    fn nonce(&mut self) -> String {
        format!("{:016x}", self.tree.borrow_mut().tick())
    }
    fn local_time(&self) -> String {
        TODAY.into()
    }
}
