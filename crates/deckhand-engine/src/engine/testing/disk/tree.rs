//! What is on the made-up disk: a tree of things, each known by its number.

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{OsStr, OsString},
    io,
    os::unix::ffi::OsStrExt,
    path::{Component, Path, PathBuf},
    rc::Rc,
};

use deckhand_files::{
    acts::{Errno, Id, Kind, Over, ReadError, SavePolicy, SignIn, Sync, Thing, Was, Whole},
    credentials::{Credentials, Sees},
    read::Stamp,
    save::{Saved, Why},
};
use sha2::Digest as _;

use super::{Locked, drive::Folder};

/// A folder that somebody has open is known by its number, as a real one is.
pub(super) struct Tree {
    pub nodes: BTreeMap<u64, Node>,
    /// The highest number that anything had.
    last: u64,
    /// How much still fits. `None`: anything.
    pub room: Option<u64>,
    /// `World::trouble`: nothing fits, whatever `room` says.
    pub is_full: bool,
    /// As most disks of a Mac do.
    pub ignores_case: bool,
    /// A plain rename writes a name in another way. If not, it does nothing.
    pub respells: bool,
    /// Two names can't be exchanged in one step, as on many network disks.
    pub never_exchanges: bool,
    pub locked: Locked,
    /// `realpath` goes on from what is no folder, as a Mac's does: `file/.` is the file. (Nobody can open it by that name.)
    pub passes_files: bool,
    /// Whether unlisted agent folders are told by their files, as on this machine (`same.rs`).
    pub marks_folders: bool,
    pub trash: Trashes,
    /// Files with another text, and folders with other names, than the disk was given.
    pub unsynced: BTreeSet<u64>,
    /// How far each sync went.
    pub syncs: Vec<Sync>,
    /// Goes on with each change.
    pub now: i64,
    /// As it was when the job began.
    pub credentials: Rc<Credentials>,
    /// So often anything on it may have been changed.
    pub changed: u64,
}
pub(super) struct Node {
    pub about: Thing,
    pub owned: bool,
    pub holds: Holds,
}
/// Which Trash there is: `deckhand_files::acts::Bin`. Its folders are made when something goes there.
pub(super) enum Trashes {
    Folder,
    Systems { says: bool },
}
pub(super) enum Holds {
    File(Vec<u8>),
    /// `gone`: it was removed, and somebody may have it open.
    Folder {
        names: BTreeMap<OsString, u64>,
        gone: bool,
    },
    /// A link says it in its `Thing`, and the others hold nothing.
    Nothing,
}
impl Holds {
    pub fn folder() -> Self {
        Self::Folder { names: BTreeMap::new(), gone: false }
    }
}

pub(super) const ROOT: u64 = 1;
/// The user's mask.
pub(super) const MASK: u32 = 0o022;
const LINKS_MOST: usize = 40;
const NAME_MOST: usize = 255;
pub(super) const READ: u32 = 0o400;
pub(super) const WRITE: u32 = 0o200;
pub(super) const SEARCH: u32 = 0o100;

impl Tree {
    /// Its root, and nothing in it.
    pub fn new() -> Self {
        let id = Id { dev: 1, ino: ROOT, born: 0 };
        let about = Thing { id, kind: Kind::Folder, size: 0, written: 0, mode: 0o755, names: 1, link: None, is_mount: true, sign_in: SignIn::No };
        let nodes = [(ROOT, Node { about, owned: true, holds: Holds::folder() })].into();
        Self {
            nodes,
            last: ROOT,
            room: None,
            is_full: false,
            ignores_case: false,
            respells: true,
            never_exchanges: false,
            locked: Locked::default(),
            passes_files: false,
            marks_folders: false,
            trash: Trashes::Folder,
            unsynced: BTreeSet::new(),
            syncs: vec![],
            now: 0,
            credentials: Rc::default(),
            changed: 0,
        }
    }
    /// To change it.
    pub fn node(&mut self, node: u64) -> &mut Node {
        self.changed += 1;
        self.nodes.get_mut(&node).expect("nothing is forgotten")
    }
    pub fn names_of(&mut self, folder: u64) -> &mut BTreeMap<OsString, u64> {
        let Holds::Folder { names, .. } = &mut self.node(folder).holds else { panic!("it isn't a folder") };
        names
    }
    pub fn tick(&mut self) -> i64 {
        self.now += 1;
        self.now
    }
    /// Something in this folder has.
    pub fn changes(&mut self, folder: u64) {
        self.unsynced.insert(folder);
        self.node(folder).about.written = self.tick();
    }
    pub fn may(&self, node: u64, what: u32) -> Result<(), Errno> {
        let Thing { mode, kind, .. } = self.nodes[&node].about;
        let what = if self.nodes[&node].owned { what } else { what >> 6 };
        if kind == Kind::Other || mode & what == what { Ok(()) } else { Err(Errno::ACCESS) }
    }

    /// What has this name in a folder, as it is written there.
    pub fn child(&self, folder: u64, name: &OsStr, anyway: bool) -> Result<(OsString, u64), Errno> {
        let Holds::Folder { names, .. } = &self.nodes[&folder].holds else { return Err(Errno::NOTDIR) };
        if !anyway {
            self.may(folder, SEARCH)?;
        }
        if name.len() > NAME_MOST {
            return Err(Errno::NAMETOOLONG);
        }
        let folded = |name: &OsStr| name.to_str().map(str::to_lowercase);
        let is_same = |other: &OsStr| folded(other).is_some_and(|other| Some(other) == folded(name));
        let found = names.get_key_value(name).or_else(|| if self.ignores_case { names.iter().find(|(other, _)| is_same(other)) } else { None });
        found.map(|(name, node)| (name.clone(), *node)).ok_or(Errno::NOENT)
    }
    /// Where a path leads. `follows`: also if there is a link at its end. `anyway`: whatever the permissions say.
    pub fn walk(&self, path: &Path, follows: bool, anyway: bool) -> Result<(PathBuf, u64), Errno> {
        self.walk_on(path, follows, anyway, false)
    }
    fn walk_on(&self, path: &Path, follows: bool, anyway: bool, passes_files: bool) -> Result<(PathBuf, u64), Errno> {
        // (not `components`, which drops what wants a folder, too: `file/.`)
        let parts = |path: &OsStr| path.as_bytes().split(|byte| *byte == b'/').rev().map(|part| OsStr::from_bytes(part).to_owned()).collect::<Vec<_>>();
        let (mut left, mut way, mut links) = (parts(path.as_os_str()), vec![], 0);
        while let Some(part) = left.pop() {
            let here = way.last().map_or(ROOT, |(_, node)| *node);
            match part.as_bytes() {
                b"" | b"." if passes_files && self.is_folder(here).is_err() => {}
                b".." if passes_files && self.is_folder(here).is_err() => drop(way.pop()),
                b"" => self.is_folder(here)?,
                dots @ (b"." | b"..") => {
                    self.is_folder(here)?;
                    if !anyway {
                        self.may(here, SEARCH)?;
                    }
                    if dots == b".." {
                        way.pop();
                    }
                }
                _ => {
                    let (name, node) = self.child(here, &part, anyway)?;
                    match &self.nodes[&node].about.link {
                        Some(to) if follows || !left.is_empty() => {
                            links += 1;
                            if links > LINKS_MOST {
                                return Err(Errno::LOOP);
                            }
                            if to.as_bytes().starts_with(b"/") {
                                way.clear();
                            }
                            left.extend(parts(to));
                        }
                        _ => way.push((name, node)),
                    }
                }
            }
        }
        let node = way.last().map_or(ROOT, |(_, node)| *node);
        Ok((way.iter().fold("/".into(), |path: PathBuf, (name, _)| path.join(name)), node))
    }

    fn is_folder(&self, node: u64) -> Result<(), Errno> {
        if self.nodes[&node].about.kind == Kind::Folder { Ok(()) } else { Err(Errno::NOTDIR) }
    }

    /// Where a folder is by now. `None`: it was removed.
    pub fn path_of(&self, folder: u64) -> Option<PathBuf> {
        if folder == ROOT {
            return Some("/".into());
        }
        let name_in = |holds: &Holds| if let Holds::Folder { names, .. } = holds { names.iter().find(|(_, node)| **node == folder).map(|(name, _)| name.clone()) } else { None };
        let (above, name) = self.nodes.iter().find_map(|(above, it)| Some((*above, name_in(&it.holds)?)))?;
        Some(self.path_of(above)?.join(name))
    }

    pub fn is_sign_in(&self, node: u64) -> bool {
        self.credentials.is_sign_in(self.nodes[&node].about.id)
    }
    pub fn thing(&self, node: u64, path: &Path) -> Thing {
        let about = &self.nodes[&node].about;
        // (of a link, what it leads to)
        let is_file = about.kind == Kind::File || about.link.is_some() && self.file(path).is_some();
        let credentials = self.credentials.clone();
        let is_ones = |path: &Path| match (self.marks_folders, is_file) {
            (true, true) => credentials.is_credential_file_on(self, path),
            (true, false) => credentials.is_credential_on(self, path),
            (false, true) => credentials.is_credential_file(path),
            (false, false) => credentials.is_credential(path),
        };
        let is_one = |path: &Path, node| is_ones(path) || self.is_sign_in(node);
        let is_ones_name = || self.real(path).is_some_and(|real| is_ones(&real));
        let leads = || about.link.is_some() && (is_ones_name() || self.walk(path, true, false).is_ok_and(|(_, node)| self.is_sign_in(node)));
        let sign_in = match about.kind {
            _ if is_one(path, node) || leads() => SignIn::Is,
            Kind::Folder if self.credentials.is_above_one(path) => SignIn::Holds,
            _ => self.credentials.class_of_no_sign_in(path),
        };
        Thing { sign_in, ..about.clone() }
    }

    // ---- as a test does it
    pub fn there(&self, path: &Path) -> u64 {
        self.walk(path, false, true).unwrap_or_else(|_| panic!("nothing is at {}", path.display())).1
    }
    /// Its folder, and its name: as it is written there, if something has it.
    pub fn above(&mut self, path: &Path) -> (u64, OsString) {
        let (folder, name) = (self.folder_at(path.parent().expect("in a folder")), path.file_name().expect("a name"));
        (folder, self.child(folder, name, true).map_or(name.into(), |(name, _)| name))
    }
    pub fn folder_at(&mut self, path: &Path) -> u64 {
        if let Ok((_, node)) = self.walk(path, true, true) {
            return node;
        }
        let (above, name) = self.above(path);
        self.new_in(above, name, Holds::folder(), 0o755, None)
    }
    pub fn new_at(&mut self, path: &Path, holds: Holds, mode: u32, link: Option<OsString>) -> u64 {
        let (folder, name) = self.above(path);
        assert!(self.child(folder, &name, true).is_err(), "{} is taken", path.display());
        self.new_in(folder, name, holds, mode, link)
    }
    pub fn drop_at(&mut self, path: &Path) {
        if let Ok((real, _)) = self.walk(path, false, true) {
            let (folder, name) = self.above(&real);
            self.drop_name(folder, &name);
        }
    }

    // ---- what both do
    pub fn new_in(&mut self, folder: u64, name: OsString, holds: Holds, mode: u32, link: Option<OsString>) -> u64 {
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
        self.nodes.insert(ino, Node { about, owned: true, holds });
        self.names_of(folder).insert(name, ino);
        self.changes(folder);
        if matches!(kind, Kind::File | Kind::Folder) {
            self.unsynced.insert(ino);
        }
        ino
    }
    pub fn set_text(&mut self, node: u64, text: Vec<u8>) {
        self.unsynced.insert(node);
        let now = self.tick();
        let node = self.node(node);
        let Holds::File(was) = &mut node.holds else { panic!("it isn't a file") };
        (node.about.size, node.about.written, *was) = (text.len() as u64, now, text);
    }
    fn frees(&mut self, bytes: u64) {
        self.room = self.room.map(|room| room + bytes);
    }
    /// With all that is in it.
    pub fn drop_name(&mut self, folder: u64, name: &OsStr) {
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
    pub fn all(&self) -> Vec<(PathBuf, Thing, Vec<u8>)> {
        let mut all = vec![];
        self.all_in(ROOT, "/".as_ref(), &mut all);
        all
    }
    fn all_in(&self, folder: u64, path: &Path, all: &mut Vec<(PathBuf, Thing, Vec<u8>)>) {
        let Holds::Folder { names, .. } = &self.nodes[&folder].holds else { return };
        for (name, node) in names {
            let (path, it) = (path.join(name), &self.nodes[node]);
            let text = if let Holds::File(text) = &it.holds { text.clone() } else { vec![] };
            all.push((path.clone(), it.about.clone(), text));
            self.all_in(*node, &path, all);
        }
    }

    // ---- as the system does it for a program
    pub fn takes(&mut self, bytes: u64) -> Result<(), Errno> {
        if self.is_full {
            return Err(Errno::NOSPC);
        }
        if let Some(room) = &mut self.room {
            *room = room.checked_sub(bytes).ok_or(Errno::NOSPC)?;
        }
        Ok(())
    }
    pub fn is_free(&self, folder: u64, name: &OsStr) -> Result<(), Errno> {
        match self.child(folder, name, false) {
            Err(Errno::NOENT) if matches!(self.nodes[&folder].holds, Holds::Folder { gone: false, .. }) => Ok(()),
            there => there.and(Err(Errno::EXIST)),
        }
    }
    pub fn add(&mut self, folder: &Folder, name: &OsStr, holds: Holds, mode: u32, link: Option<OsString>) -> Result<u64, Errno> {
        self.is_free(folder.node, name)?;
        self.may(folder.node, WRITE)?;
        self.takes(1)?;
        Ok(self.new_in(folder.node, name.into(), holds, mode & !MASK, link))
    }
    /// The folder that this path leads to, which is made if it isn't there, with those above it.
    pub fn make_folders(&mut self, path: &Path) -> Result<PathBuf, Errno> {
        match self.walk(path, true, false) {
            Ok((real, node)) if self.is_folder(node).is_ok() => return Ok(real),
            _ => {}
        }
        let (above, name) = path.parent().zip(path.file_name()).ok_or(Errno::EXIST)?;
        let above = self.make_folders(above)?;
        let folder = self.open(&above)?;
        self.add(&folder, name, Holds::folder(), 0o700, None)?;
        Ok(above.join(name))
    }
    /// The one that is to go, as its folder has it.
    pub fn going(&self, folder: &Folder, name: &OsStr) -> Result<(OsString, u64), Errno> {
        let found = self.child(folder.node, name, false)?;
        self.may(folder.node, WRITE)?;
        Ok(found)
    }
    pub fn is_in(&self, node: u64, folder: u64) -> bool {
        node == folder || matches!(&self.nodes[&folder].holds, Holds::Folder { names, .. } if names.values().any(|inner| self.is_in(node, *inner)))
    }
    pub fn open_file(&self, path: &Path, follows: bool) -> Result<(PathBuf, u64), ReadError> {
        let credentials = self.credentials.clone();
        let is_one = |path: &Path| if self.marks_folders { credentials.is_credential_file_on(self, path) } else { credentials.is_credential_file(path) };
        if is_one(path) {
            return Err(ReadError::Credential);
        }
        let (real, node) = self.open_any(path, follows)?;
        if is_one(&real) { Err(ReadError::Credential) } else { Ok((real, node)) }
    }
    pub fn open_to_remember(&self, path: &Path, within: Option<&Path>) -> Result<(PathBuf, u64), ReadError> {
        if self.credentials.is_secret(path) {
            return Err(ReadError::Credential);
        }
        let (real, node) = self.open_any(path, within.is_none())?;
        match within {
            _ if self.credentials.is_secret(&real) => Err(ReadError::Credential),
            Some(within) if real.parent() != Some(within) => Err(ReadError::Elsewhere),
            _ => Ok((real, node)),
        }
    }
    pub fn open_chat(&self, path: &Path, root: &Path) -> Result<(PathBuf, u64), ReadError> {
        let (real, node) = self.open_any(path, false)?;
        if real.starts_with(root) { Ok((real, node)) } else { Err(ReadError::Elsewhere) }
    }
    fn open_any(&self, path: &Path, follows: bool) -> Result<(PathBuf, u64), ReadError> {
        let (real, node) = self.walk(path, follows, false)?;
        let kind = self.nodes[&node].about.kind;
        if kind == Kind::Link {
            return Err(ReadError::Link);
        }
        self.may(node, READ)?;
        if kind != Kind::File {
            return Err(ReadError::NotAFile);
        }
        if self.is_sign_in(node) { Err(ReadError::Credential) } else { Ok((real, node)) }
    }
    pub fn whole(&self, (real, node): (PathBuf, u64), most: usize, over: Over) -> Result<Whole, ReadError> {
        let text = self.text(node);
        let cut = text.len() > most;
        let bytes = match over {
            Over::Refuse if cut => return Err(ReadError::TooLarge),
            Over::Tail => &text[text.len().saturating_sub(most)..],
            _ => &text[..text.len().min(most)],
        };
        Ok(Whole { bytes: bytes.into(), cut, is: self.thing(node, &real), real })
    }
    pub fn text(&self, node: u64) -> &[u8] {
        let Holds::File(text) = &self.nodes[&node].holds else { panic!("it isn't a file") };
        text
    }
    pub fn save(&mut self, to: &Path, text: &[u8], instead_of: Option<Was>, within: Option<Id>, most: usize, policy: SavePolicy) -> Result<Saved, Why> {
        let there = match self.open_file(to, false) {
            Err(ReadError::Missing) => None,
            Err(ReadError::Io(why)) => return Err(Why::Failed(why)),
            Err(why) => return Err(Why::Failed(io::Error::other(why.to_string()))),
            Ok((_, node)) if self.text(node).len() > most => return Err(Why::TooLarge),
            Ok((_, node)) => Some(node),
        };
        let is = instead_of.and_then(|was| was.is);
        if there.map(|node| sha2::Sha256::digest(self.text(node)).into()) != instead_of.map(|was| was.hash) || is.is_some_and(|is| there != Some(is.ino)) {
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
        if within.is_some_and(|within| within != self.nodes[&folder.node].about.id) {
            return Err(Why::Changed);
        }
        let (name, existing_mode) = there.map_or((to.file_name().unwrap_or_default().into(), 0o666 & !MASK), |node| {
            (self.child(folder.node, to.file_name().unwrap_or_default(), false).expect("it is there").0, self.nodes[&node].about.mode)
        });
        let mode = match policy {
            SavePolicy::Keep => existing_mode,
            SavePolicy::Private => 0o600,
        };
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
    pub fn open(&self, path: &Path) -> Result<Folder, Errno> {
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
    pub fn enter(&self, within: &Folder, name: &OsStr) -> Result<Folder, Errno> {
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
        self.walk_on(path, true, false, self.passes_files).ok().map(|(real, _)| real)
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
