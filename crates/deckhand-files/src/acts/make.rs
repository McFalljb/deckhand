//! Making something new, whole or not at all: beside its place first, then into it.

use std::{ffi::OsStr, path::Path};

use super::{Acts, At, DEPTH_MAX, Done, Drive, Errno, Gate, Hitch, Kind, NotDone, OWNERS, Open, Sync, Thing};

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

impl<D: Drive, G: Gate> Acts<D, G> {
    /// Makes this where nothing is. Its folder has to be there. A text is on the disk before its name is, and this waits once until
    /// both are. (Some disks can't promise that. Only [`crate::save`] says so.)
    pub fn make(&mut self, at: &Path, what: &New<'_>) -> Done<Thing> {
        self.act(|it| {
            let (folder, name) = it.above_new(at)?;
            it.is_free((&folder, name))?;
            let aside = it.aside();
            let new = (&folder, &*aside);
            it.step()?;
            let made = match what {
                New::Link(to) => Ok(it.drive.new_link(new.0, new.1, to)?),
                New::File { text, mode } => {
                    let file = it.drive.new_file(new.0, new.1, *mode)?;
                    it.fill(file, text, Sync::InOrder)
                }
                New::Folder { mode, files } => {
                    it.drive.new_folder(new.0, new.1, mode | OWNERS)?;
                    it.fill_folder(new, files, mode | OWNERS)
                }
            };
            let done = made.map_err(NotDone::from).and_then(|()| {
                let is = it.drive.about(new.0, new.1)?;
                it.step()?;
                it.rename(&is, new, (&folder, name), at)
            });
            let is = done.map_err(|not| it.discard(new, not))?;
            if what.has_text() {
                // (it has its name, and stays)
                let _ = it.drive.sync(Open::Folder(&folder), Sync::Kept);
            }
            Ok(is)
        })
    }
    /// What this act has made goes again. What is left if it doesn't.
    pub(super) fn discard(&mut self, made: At<'_, D::Folder>, not: NotDone) -> NotDone {
        let left = not.left.or_else(|| if self.clear(made, Path::new(""), None).is_ok() { None } else { self.left(made) });
        NotDone { left, ..not }
    }

    fn fill(&mut self, mut file: D::File, text: &[u8], how: Sync) -> Result<(), Hitch> {
        self.drive.write(&mut file, text)?;
        if_it_can(self.drive.sync(Open::File(&file), how))
    }
    fn fill_folder(&mut self, at: At<'_, D::Folder>, files: &[NewFile<'_>], folders: u32) -> Result<(), Hitch> {
        if files.is_empty() {
            return Ok(());
        }
        let new = self.drive.enter(at.0, at.1)?;
        for (way, text, mode) in files {
            let (within, name) = self.folder_of(&new, way, folders)?;
            self.step()?;
            let file = self.drive.new_file(within.as_ref().unwrap_or(&new), name, *mode)?;
            self.fill(file, text, Sync::Given)?;
        }
        self.settle(&new, Sync::InOrder)
    }
    /// Where a file goes in a new folder, by its way: the folder, which is made if it isn't there, or `None` for that new one
    /// itself, and its name.
    fn folder_of<'p>(&mut self, new: &D::Folder, way: &'p Path, mode: u32) -> Result<(Option<D::Folder>, &'p OsStr), Hitch> {
        let (Some(name), Some(folders)) = (way.file_name(), way.parent()) else { return Err(Hitch::Refused) };
        if folders.iter().count() > DEPTH_MAX {
            return Err(Hitch::Refused);
        }
        let mut within: Option<D::Folder> = None;
        for part in folders {
            let above = within.as_ref().unwrap_or(new);
            self.step()?;
            match self.drive.new_folder(above, part, mode) {
                Err(Errno::EXIST) => {}
                made => made?,
            }
            within = Some(self.drive.enter(above, part)?);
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

/// Tells a sync that this disk doesn't have from one that failed.
fn if_it_can(synced: Result<(), Errno>) -> Result<(), Hitch> {
    match synced {
        Err(Errno::INVAL | Errno::NOTSUP | Errno::NOTTY | Errno::NOSYS) => Ok(()),
        synced => Ok(synced?),
    }
}
