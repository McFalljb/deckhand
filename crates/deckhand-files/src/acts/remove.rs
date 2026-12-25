//! Removing something for good.

use std::{ffi::OsStr, path::Path};

use super::{Acts, Done, Drive, Errno, Gate, Hitch, Kind, NotDone, Open, Thing};

/// What a folder that is removed may hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holding {
    Nothing,
    Anything,
}
/// Whether somebody can end it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Stops {
    IfAsked,
    /// What takes away its own half.
    Never,
}

impl<D: Drive, G: Gate> Acts<D, G> {
    /// From the first change on nothing has its name, so half of it is never taken for the whole. A link goes itself, and what it
    /// leads to stays. A folder in which something is mounted stays whole.
    pub fn remove(&mut self, at: &Path, is: &Thing, holding: Holding) -> Done<()> {
        self.act(|it| {
            let (folder, name) = it.above(at)?;
            it.look((&folder, name), is)?;
            if is.kind == Kind::Folder && holding == Holding::Nothing {
                it.step()?;
                return Ok(it.drive.remove_folder(&folder, name)?);
            }
            it.has_no_mount(&folder, name)?;
            let aside = it.aside();
            let aside_path = at.with_file_name(&aside);
            it.rename(is, (&folder, name), (&folder, &aside), &aside_path).or_else(|not| {
                // (a Mac doesn't rename a folder that can't be written to)
                if not.why != Hitch::NoAccess || is.kind != Kind::Folder || is.mode & 0o200 != 0 {
                    return Err(not);
                }
                it.drive.unlock(&folder, name)?;
                it.rename(is, (&folder, name), (&folder, &aside), &aside_path).inspect_err(|_| {
                    if let Ok(same) = it.drive.enter(&folder, name) {
                        let _ = it.drive.set_mode(Open::Folder(&same), is.mode);
                    }
                })
            })?;
            it.clear(&folder, &aside, Stops::IfAsked).map_err(|why| NotDone { why, left: Some(aside_path) })
        })
    }

    /// As far as it can be read.
    fn has_no_mount(&mut self, folder: &D::Folder, name: &OsStr) -> Result<(), Hitch> {
        let is = self.drive.about(folder, name)?;
        if is.is_mount {
            return Err(Hitch::OtherDisk);
        }
        if is.kind == Kind::Folder
            && let Ok(inner) = self.drive.enter(folder, name)
            && let Ok((names, _)) = self.drive.names(&inner, usize::MAX)
        {
            for name in names {
                // (what can't be looked at stops the act once it gets there)
                if let Err(Hitch::OtherDisk) = self.has_no_mount(&inner, &name) {
                    return Err(Hitch::OtherDisk);
                }
            }
        }
        Ok(())
    }

    /// Removes what has this name, with all that is in it, read-only folders too.
    pub(super) fn clear(&mut self, folder: &D::Folder, name: &OsStr, stops: Stops) -> Result<(), Hitch> {
        let is = match self.drive.about(folder, name) {
            Err(Errno::NOENT) => return Ok(()),
            is => is?,
        };
        if is.is_mount {
            return Err(Hitch::OtherDisk);
        }
        if stops == Stops::IfAsked {
            self.step()?;
        }
        if is.kind != Kind::Folder {
            return Ok(self.drive.unlink(folder, name)?);
        }
        if is.mode & 0o700 != 0o700 {
            self.drive.unlock(folder, name)?;
        }
        let inner = self.drive.enter(folder, name)?;
        for name in self.drive.names(&inner, usize::MAX)?.0 {
            self.clear(&inner, &name, stops)?;
        }
        Ok(self.drive.remove_folder(folder, name)?)
    }
}
