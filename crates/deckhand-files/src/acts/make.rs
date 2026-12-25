//! Making something new, whole or not at all: beside its place first, then into it.

use std::{collections::BTreeMap, ffi::OsStr, path::Path};

use super::{Acts, At, DEPTH_MAX, Done, Drive, Entry, Errno, Gate, Hitch, Id, Item, Kind, Listed, NotDone, OWNERS, Open, Sync, Thing};

/// Its way, its text and its mode.
pub type NewFile<'a> = (&'a Path, &'a [u8], u32);

/// Each mode is narrowed by the user's own mask, as that of any new file.
pub enum New<'a> {
    /// With these files in it. The folders between are made with this mode, too, which lets the user change them.
    Folder {
        mode: u32,
        files: Vec<NewFile<'a>>,
    },
    File {
        text: &'a [u8],
        mode: u32,
    },
    /// It says this, whatever is there.
    Link(&'a OsStr),
}
impl New<'_> {
    fn has_text(&self) -> bool {
        match self {
            New::Folder { files, .. } => !files.is_empty(),
            New::File { .. } => true,
            New::Link(_) => false,
        }
    }
}

/// What an act has made: which one it is, by its way from the first. Only that goes again. `None`: it couldn't be told, so it stays.
pub(super) type Made<'a> = BTreeMap<&'a Path, Option<Id>>;

impl<D: Drive, G: Gate> Acts<D, G> {
    /// Makes this where nothing is. Its folder has to be there. A text is on the disk before its name is, and this waits once until
    /// both are. (Some disks can't promise that. Only [`crate::save`] says so.)
    pub fn make(&mut self, at: &Path, what: &New<'_>) -> Done<Thing> {
        self.make_and(at, what, Sync::Kept)
    }
    /// Writes a small file where nothing is, for whoever reads after a power cut how far somebody came: **nothing that is done after this
    /// is on the disk without it.** It doesn't wait until the disk has it. (One that can't promise an order gets both at once.)
    pub fn note(&mut self, at: &Path, text: &[u8]) -> Done<()> {
        self.make_and(at, &New::File { text, mode: 0o600 }, Sync::InOrder).map(drop)
    }
    fn make_and(&mut self, at: &Path, what: &New<'_>, then: Sync) -> Done<Thing> {
        self.act(|it| {
            let (folder, name) = it.above_new(at)?;
            it.is_free((&folder, name))?;
            let (aside, mut made) = (it.aside(), Made::new());
            let new = (&folder, &*aside);
            let done = it.make_all(new, what, &mut made).map_err(NotDone::from).and_then(|is| {
                it.step()?;
                it.rename(&is, new, (&folder, name), at)
            });
            let is = done.map_err(|not| it.discard(new, Path::new(""), &made, not))?;
            if what.has_text() {
                // (it has its name, and stays)
                let _ = it.drive.sync(Open::Folder(&folder), then);
            }
            Ok(is)
        })
    }
    fn make_all<'a>(&mut self, new: At<'_, D::Folder>, what: &New<'a>, made: &mut Made<'a>) -> Result<Thing, Hitch> {
        let itself = Path::new("");
        match what {
            New::Link(to) => self.new_link(new, to, itself, made),
            New::File { text, mode } => {
                let (file, is) = self.new_file(new, *mode, itself, made)?;
                self.fill(file, text, Sync::InOrder)?;
                Ok(is)
            }
            New::Folder { mode, files } => {
                let (folder, is) = self.new_folder(new, mode | OWNERS, itself, made)?;
                for (way, text, its_mode) in files {
                    let (within, name) = self.folder_of(&folder, way, mode | OWNERS, made)?;
                    let (file, _) = self.new_file((within.as_ref().unwrap_or(&folder), name), *its_mode, way, made)?;
                    self.fill(file, text, Sync::Given)?;
                }
                if !files.is_empty() {
                    self.settle(&folder, Sync::InOrder)?;
                }
                Ok(is)
            }
        }
    }
    /// What this act has made goes again, but for what isn't that: it stays, and the folder that it is in, which is `left`.
    pub(super) fn discard(&mut self, new: At<'_, D::Folder>, way: &Path, made: &Made<'_>, not: NotDone) -> NotDone {
        // (there is nothing yet, or it has its name)
        if !made.contains_key(way) || not.left.is_some() {
            return not;
        }
        // (nobody ends this)
        let may = |way: &Path, is: &Thing| if made.get(way) == Some(&Some(is.id)) { Ok(()) } else { Err(Hitch::Changed) };
        let left = if self.clear(new, way, &may, &mut false).is_ok() { None } else { self.left(new) };
        NotDone { left, ..not }
    }

    /// Waits until the drive has this, as far as it can promise that: the thing, these entries of it, and its name. For whoever lets go
    /// of another copy after it ([`Acts::copy`] doesn't wait).
    pub fn keep<P: AsRef<Path>, W: AsRef<Path>>(&mut self, what: &Listed<P, W>) -> Done<()> {
        self.act(|it| {
            let Listed { item: Item { at, is }, entries, .. } = what;
            let (folder, name) = it.above(at.as_ref())?;
            it.look((&folder, name), is)?;
            it.give((&folder, name), is)?;
            for Entry { way, is, .. } in entries {
                let at = at.as_ref().join(way);
                let (within, name) = it.above(&at)?;
                it.give((&within, name), is)?;
            }
            Ok(if_it_can(it.drive.sync(Open::Folder(&folder), Sync::Kept))?)
        })
    }
    fn give(&mut self, at: At<'_, D::Folder>, is: &Thing) -> Result<(), Hitch> {
        if_it_can(match is.kind {
            Kind::File => {
                let file = self.drive.file(at.0, at.1)?;
                self.drive.sync(Open::File(&file), Sync::Given)
            }
            Kind::Folder => {
                let folder = self.drive.enter(at.0, at.1)?;
                self.drive.sync(Open::Folder(&folder), Sync::Given)
            }
            Kind::Link | Kind::Other => Ok(()),
        })
    }

    // ---- each of these says which one it has made: the open one, and not whatever has the name when somebody asks
    pub(super) fn new_folder<'a>(&mut self, at: At<'_, D::Folder>, mode: u32, way: &'a Path, made: &mut Made<'a>) -> Result<(D::Folder, Thing), Hitch> {
        self.step()?;
        self.drive.new_folder(at.0, at.1, mode)?;
        let folder = self.drive.enter(at.0, at.1);
        noted(made, way, folder.and_then(|folder| self.drive.about_open(Open::Folder(&folder)).map(|is| (folder, is))))
    }
    pub(super) fn new_file<'a>(&mut self, at: At<'_, D::Folder>, mode: u32, way: &'a Path, made: &mut Made<'a>) -> Result<(D::File, Thing), Hitch> {
        self.step()?;
        let file = self.drive.new_file(at.0, at.1, mode)?;
        noted(made, way, self.drive.about_open(Open::File(&file)).map(|is| (file, is)))
    }
    /// (Nothing opens a link. So this is the first look at it, before anybody else can know its name.)
    pub(super) fn new_link<'a>(&mut self, at: At<'_, D::Folder>, to: &OsStr, way: &'a Path, made: &mut Made<'a>) -> Result<Thing, Hitch> {
        self.step()?;
        self.drive.new_link(at.0, at.1, to)?;
        Ok(noted(made, way, self.drive.about(at.0, at.1).map(|is| ((), is)))?.1)
    }

    fn fill(&mut self, mut file: D::File, text: &[u8], how: Sync) -> Result<(), Hitch> {
        self.drive.write(&mut file, text)?;
        if_it_can(self.drive.sync(Open::File(&file), how))
    }
    /// Where a file goes in a new folder, by its way: the folder, which is made if it isn't there, or `None` for that new one
    /// itself, and its name.
    fn folder_of<'a>(&mut self, new: &D::Folder, way: &'a Path, mode: u32, made: &mut Made<'a>) -> Result<(Option<D::Folder>, &'a OsStr), Hitch> {
        let Some(name) = way.file_name() else { return Err(Hitch::Refused) };
        let folders: Vec<_> = way.ancestors().skip(1).filter_map(|way| Some((way, way.file_name()?))).collect();
        if folders.len() > DEPTH_MAX {
            return Err(Hitch::Refused);
        }
        let mut within: Option<D::Folder> = None;
        for (way, name) in folders.into_iter().rev() {
            let above = within.as_ref().unwrap_or(new);
            within = Some(if made.contains_key(way) { self.drive.enter(above, name)? } else { self.new_folder((above, name), mode, way, made)?.0 });
        }
        Ok((within, name))
    }
    /// Gives the disk the names in a new folder, those of the folders in it first.
    fn settle(&mut self, folder: &D::Folder, how: Sync) -> Result<(), Hitch> {
        for name in self.drive.names(folder, usize::MAX)?.0 {
            if self.drive.about(folder, &name)?.kind == Kind::Folder {
                let inner = self.drive.enter(folder, &name)?;
                self.settle(&inner, Sync::Given)?;
            }
        }
        if_it_can(self.drive.sync(Open::Folder(folder), how))
    }
}

fn noted<'a, T>(made: &mut Made<'a>, way: &'a Path, it: Result<(T, Thing), Errno>) -> Result<(T, Thing), Hitch> {
    made.insert(way, it.as_ref().ok().map(|(_, is)| is.id));
    Ok(it?)
}

/// Tells a sync that this disk doesn't have from one that failed.
fn if_it_can(synced: Result<(), Errno>) -> Result<(), Hitch> {
    match synced {
        Err(Errno::INVAL | Errno::NOTSUP | Errno::NOTTY | Errno::NOSYS) => Ok(()),
        synced => Ok(synced?),
    }
}
