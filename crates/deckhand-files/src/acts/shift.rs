//! Moving something.

use std::{ffi::OsStr, path::Path};

use super::{Acts, Done, Drive, Gate, Hitch, Kind, NotDone, Thing};

impl<D: Drive, G: Gate> Acts<D, G> {
    /// Moves it there, where nothing is. Another way to write its own name counts as nothing, on a disk that takes the two for one.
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
            Err(Hitch::Taken) if from.parent() == to.parent() && self.is_only_spelled(&new, new_name, is)? => self.spell(&old, [name, new_name], is, to),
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
    /// In one step, as a Mac does it: so nothing is ever in between. Not every disk does, and what has two names may have the second
    /// one here. Then it goes through a third name, and never over anything.
    fn spell(&mut self, folder: &D::Folder, [name, new]: [&OsStr; 2], is: &Thing, to: &Path) -> Done<Thing> {
        self.step()?;
        if self.look((folder, name), is)?.names > 1 {
            return self.spell_in_two(folder, [name, new], is, to);
        }
        self.drive.respell(folder, name, new)?;
        let is_spelled = self.lists(folder, new);
        if is_spelled == Ok(false) {
            return self.spell_in_two(folder, [name, new], is, to);
        }
        match self.found(to, is) {
            Some(now) if is_spelled.is_ok() => Ok(now),
            _ => Err(NotDone { why: Hitch::Changed, left: if self.drive.respell(folder, new, name).is_ok() { None } else { self.left((folder, new)) } }),
        }
    }
    fn spell_in_two(&mut self, folder: &D::Folder, [name, new]: [&OsStr; 2], is: &Thing, to: &Path) -> Done<Thing> {
        let aside = self.beside(name, "moving");
        self.step()?;
        self.rename(is, (folder, name), (folder, &aside), &to.with_file_name(&aside))?;
        let done = self.step().map_err(NotDone::from).and_then(|()| self.rename(is, (folder, &aside), (folder, new), to));
        done.map_err(|not| NotDone { why: not.why, left: not.left.or_else(|| self.back((folder, &aside), (folder, name))) })
    }
}
