//! Making something new, whole or not at all: beside its place first, then into it.

use std::{ffi::OsStr, path::Path};

use super::{Acts, Done, Drive, Errno, Gate, Hitch, Kind, NotDone, Open, Sync, Thing, remove::Stops};

/// What the user may do with a new folder in any case.
const OWNERS: u32 = 0o700;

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

impl<D: Drive, G: Gate> Acts<D, G> {
    /// Makes this where nothing is. Its folder has to be there. A text is on the disk before its name is, and this waits once until
    /// both are. (Some disks can't promise that. Only [`crate::save`] says so.)
    pub fn make(&mut self, at: &Path, what: &New<'_>) -> Done<Thing> {
        self.act(|it| {
            let (folder, name) = it.above_new(at)?;
            it.is_free(&folder, name)?;
            match what {
                New::Link(to) => {
                    it.step()?;
                    it.drive.new_link(&folder, name, to)?;
                }
                New::Folder { mode, files } if files.is_empty() => {
                    it.step()?;
                    it.drive.new_folder(&folder, name, mode | OWNERS)?;
                }
                _ => {
                    let aside = it.aside();
                    it.make_aside((&folder, name), &aside, at, what).map_err(|not| {
                        let is_left = it.clear(&folder, &aside, Stops::Never).is_err();
                        NotDone { why: not.why, left: not.left.or(is_left.then(|| at.with_file_name(&aside))) }
                    })?;
                }
            }
            Ok(it.drive.about(&folder, name)?)
        })
    }

    /// Under a name of its own until it is whole.
    fn make_aside(&mut self, (folder, name): (&D::Folder, &OsStr), aside: &OsStr, at: &Path, what: &New<'_>) -> Done<()> {
        match what {
            New::File { text, mode } => self.new_file(folder, aside, text, *mode, Sync::InOrder)?,
            New::Folder { mode, files } => {
                self.step()?;
                self.drive.new_folder(folder, aside, mode | OWNERS)?;
                let new = self.drive.enter(folder, aside)?;
                for (way, text, its_mode) in files {
                    let (within, name) = self.folder_of(&new, way, mode | OWNERS)?;
                    self.new_file(within.as_ref().unwrap_or(&new), name, text, *its_mode, Sync::Given)?;
                }
                self.settle(&new, Sync::InOrder)?;
            }
            New::Link(_) => unreachable!("it is made in one step"),
        }
        let is = self.drive.about(folder, aside)?;
        self.rename(&is, (folder, aside), (folder, name), at)?;
        // (it has its name, and stays)
        let _ = self.drive.sync(Open::Folder(folder), Sync::Kept);
        Ok(())
    }
    fn new_file(&mut self, folder: &D::Folder, name: &OsStr, text: &[u8], mode: u32, how: Sync) -> Result<(), Hitch> {
        self.step()?;
        let mut file = self.drive.new_file(folder, name, mode)?;
        self.drive.write(&mut file, text)?;
        if_it_can(self.drive.sync(Open::File(&file), how))
    }
    /// Where a file goes in a new folder, by its way: the folder, which is made if it isn't there, or `None` for that new one
    /// itself, and its name.
    fn folder_of<'p>(&mut self, new: &D::Folder, way: &'p Path, mode: u32) -> Result<(Option<D::Folder>, &'p OsStr), Hitch> {
        let name = way.file_name().ok_or(Hitch::Refused)?;
        let mut within: Option<D::Folder> = None;
        for part in way.parent().into_iter().flatten() {
            let above = within.as_ref().unwrap_or(new);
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
