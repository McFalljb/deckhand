//! Moving something.

use std::{ffi::OsStr, path::Path};

use super::{Acts, Done, Drive, Gate, Hitch, Kind, NotDone, Thing};

impl<D: Drive, G: Gate> Acts<D, G> {
    /// Moves it there, where nothing is. Another way to write its own name counts as nothing, on a disk that takes the two for one.
    pub fn move_to(&mut self, from: &Path, is: &Thing, to: &Path) -> Done<()> {
        self.act(|it| it.shift(from, is, to))
    }

    pub(super) fn shift(&mut self, from: &Path, is: &Thing, to: &Path) -> Done<()> {
        let (old, name) = self.above(from)?;
        self.look((&old, name), is)?;
        if is.kind == Kind::Folder && to.starts_with(from) && to != from {
            return Err(Hitch::IntoItself.into());
        }
        let (new, new_name) = self.above_new(to)?;
        match self.is_free(&new, new_name) {
            Err(Hitch::Taken) if from.parent() == to.parent() && self.is_only_spelled((&new, name, new_name), is)? => self.spell((&new, name, new_name), is, [from, to]),
            free => {
                free?;
                self.rename(is, (&old, name), (&new, new_name), to)
            }
        }
    }

    /// Whether what has the new name in this folder is the thing itself: the disk doesn't tell `Notes` from `notes`. (A second
    /// name of a file is listed.)
    fn is_only_spelled(&mut self, (folder, _, new): (&D::Folder, &OsStr, &OsStr), is: &Thing) -> Result<bool, Hitch> {
        Ok(self.drive.about(folder, new).is_ok_and(|there| is.is_it(&there)) && !self.drive.names(folder, usize::MAX)?.0.iter().any(|name| name == new))
    }
    /// Through a third name: whether a disk renames it in one step, each decides for itself.
    fn spell(&mut self, (folder, name, new): (&D::Folder, &OsStr, &OsStr), is: &Thing, [from, to]: [&Path; 2]) -> Done<()> {
        let aside = self.aside();
        let aside_path = from.with_file_name(&aside);
        self.rename(is, (folder, name), (folder, &aside), &aside_path)?;
        self.rename(is, (folder, &aside), (folder, new), to).map_err(|not| {
            let left = not.left.or_else(|| self.drive.rename((folder, &aside), (folder, name)).is_err().then_some(aside_path));
            NotDone { why: not.why, left }
        })
    }
}
