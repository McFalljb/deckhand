//! Moving something.

use std::{ffi::OsStr, path::Path};

use super::{Acts, Done, Drive, Gate, Hitch, Kind, NotDone, Thing};

impl<D: Drive, G: Gate> Acts<D, G> {
    /// Moves it there, where nothing is. Another way to write its own name counts as nothing, on a disk that takes the two for one
    /// and lists the new one then.
    pub fn move_to(&mut self, from: &Path, is: &Thing, to: &Path) -> Done<Thing> {
        self.act(|it| it.shift(from, is, to))
    }

    pub(super) fn shift(&mut self, from: &Path, is: &Thing, to: &Path) -> Done<Thing> {
        let (old, name) = self.above(from)?;
        self.look((&old, name), is)?;
        if is.kind == Kind::Folder && to.starts_with(from) && to != from {
            return Err(Hitch::IntoItself.into());
        }
        let (new, new_name) = self.above_new(to)?;
        match self.is_free((&new, new_name)) {
            Err(Hitch::Taken) if from.parent() == to.parent() && self.is_only_spelled(&new, new_name, is)? => self.respell(&old, [name, new_name], is, to),
            free => {
                free?;
                self.step()?;
                self.rename(is, (&old, name), (&new, new_name), to)
            }
        }
    }

    /// Whether what has the new name in this folder is the thing itself: the disk doesn't tell `Notes` from `notes`. (A second
    /// name of a file is listed, if it isn't one in another spelling.)
    fn is_only_spelled(&mut self, folder: &D::Folder, new: &OsStr, is: &Thing) -> Result<bool, Hitch> {
        Ok(self.drive.about(folder, new).is_ok_and(|there| is.is_it(&there)) && !self.lists(folder, new)?)
    }
    fn lists(&mut self, folder: &D::Folder, name: &OsStr) -> Result<bool, Hitch> {
        Ok(self.drive.names(folder, usize::MAX)?.0.iter().any(|other| other == name))
    }
    /// Not every disk does it: some only say that they did.
    fn respell(&mut self, folder: &D::Folder, [name, new]: [&OsStr; 2], is: &Thing, to: &Path) -> Done<Thing> {
        self.step()?;
        self.drive.respell(folder, name, new)?;
        let is_listed = self.lists(folder, new);
        match (self.found(to, is), is_listed) {
            (Some(now), Ok(true)) => Ok(now),
            (Some(_), Ok(false)) => Err(Hitch::Taken.into()),
            _ => Err(NotDone { why: Hitch::Changed, left: self.left((folder, new), Some(is.id)) }),
        }
    }
}
