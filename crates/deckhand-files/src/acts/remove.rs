//! Removing something for good.

use std::{collections::BTreeMap, path::Path};

use super::{Acts, At, DEPTH_MAX, Done, Drive, Entry, Errno, Gate, Hitch, Inside, Kind, NotDone, OWNERS, Open, Reach, Thing};

/// What goes, by its way from the item, which is there itself with none.
type Goes<'a> = BTreeMap<&'a Path, &'a Thing>;

impl<D: Drive, G: Gate> Acts<D, G> {
    /// The item, and exactly what is on this list of it. From the first change on nothing has its name, so half of it is never taken
    /// for the whole. There all of it is compared with the list, and only then does the first thing go. What comes meanwhile stays.
    /// A link goes itself, and what it leads to stays.
    pub fn remove<W: AsRef<Path>>(&mut self, at: &Path, is: &Thing, holds: &[Entry<W>]) -> Done<()> {
        self.act(|it| {
            let goes = goes(is, holds)?;
            let (folder, name) = it.above(at)?;
            let aside = it.beside(name, "removing");
            let (old, new) = ((&folder, name), (&folder, &*aside));
            it.step()?;
            let was = it.look(old, is)?;
            // (macOS 15 gives a folder that its owner can't write to no other name)
            let is_opened = it.open_up(old, &was)?;
            it.take_away(old, new, &at.with_file_name(&aside), &goes).inspect_err(|_| {
                if is_opened {
                    [old, new].into_iter().for_each(|at| it.lock(at, &was));
                }
            })
        })
    }
    fn take_away(&mut self, old: At<'_, D::Folder>, new: At<'_, D::Folder>, path: &Path, goes: &Goes<'_>) -> Done<()> {
        self.step()?;
        self.rename(goes[Path::new("")], old, new, path)?;
        self.is_all(new, goes).map_err(|why| NotDone { why, left: self.back(new, old) })?;
        self.clear(new, Path::new(""), Some(goes)).map_err(|why| NotDone { why, left: self.left(new) })
    }

    /// Whether this and what is in it is what is on the list, and nothing else.
    fn is_all(&mut self, at: At<'_, D::Folder>, goes: &Goes<'_>) -> Result<(), Hitch> {
        let is = self.look(at, goes[Path::new("")])?;
        if is.kind != Kind::Folder {
            return Ok(());
        }
        let folder = self.drive.enter(at.0, at.1)?;
        let (reach, mut now) = (Reach { entries: goes.len(), depth: DEPTH_MAX, enters: &|_| true }, vec![]);
        let inside = self.list_in(&folder, Path::new(""), &reach, &mut { reach.entries }, &mut now)?;
        let is_same = |entry: &Entry| entry.is_whole() && goes.get(&*entry.way).is_some_and(|was| was.is_still(&entry.is));
        if inside == Inside::All && now.len() + 1 == goes.len() && now.iter().all(is_same) { Ok(()) } else { Err(Hitch::Changed) }
    }

    /// Removes this for good, and first what is in it: only what is on the list, as it was then. Without one, everything: that is for
    /// what this act has made itself, and nobody ends it.
    pub(super) fn clear(&mut self, at: At<'_, D::Folder>, way: &Path, goes: Option<&Goes<'_>>) -> Result<(), Hitch> {
        self.step().or_else(|why| if goes.is_some() { Err(why) } else { Ok(()) })?;
        let is = match self.drive.about(at.0, at.1) {
            Err(Errno::NOENT) => return Ok(()),
            is => is?,
        };
        if goes.is_some_and(|goes| goes.get(way).is_none_or(|was| !was.is_still(&is))) {
            return Err(Hitch::Changed);
        }
        if is.is_mount {
            return Err(Hitch::OtherDisk);
        }
        if is.kind != Kind::Folder {
            return Ok(self.drive.unlink(at.0, at.1)?);
        }
        let is_opened = self.open_up(at, &is)?;
        self.clear_folder(at, way, goes).inspect_err(|_| {
            if is_opened {
                self.lock(at, &is);
            }
        })
    }
    fn clear_folder(&mut self, at: At<'_, D::Folder>, way: &Path, goes: Option<&Goes<'_>>) -> Result<(), Hitch> {
        let folder = self.drive.enter(at.0, at.1)?;
        for name in self.drive.names(&folder, usize::MAX)?.0 {
            self.clear((&folder, &name), &way.join(&name), goes)?;
        }
        self.step().or_else(|why| if goes.is_some() { Err(why) } else { Ok(()) })?;
        Ok(self.drive.remove_folder(at.0, at.1)?)
    }

    /// Lets the user change a folder of theirs that they have locked. Whether it was.
    fn open_up(&mut self, at: At<'_, D::Folder>, is: &Thing) -> Result<bool, Hitch> {
        let is_locked = is.kind == Kind::Folder && is.mode & OWNERS != OWNERS;
        if is_locked {
            self.drive.unlock(at.0, at.1)?;
        }
        Ok(is_locked)
    }
    /// Gives it its permissions back if it stays, and if nobody else has changed them.
    fn lock(&mut self, at: At<'_, D::Folder>, was: &Thing) {
        if self.drive.about(at.0, at.1).is_ok_and(|now| was.is_it(&now) && now.mode == OWNERS)
            && let Ok(folder) = self.drive.enter(at.0, at.1)
        {
            let _ = self.drive.set_mode(Open::Folder(&folder), was.mode);
        }
    }
}

/// By their ways, if the list is whole.
fn goes<'a, W: AsRef<Path>>(is: &'a Thing, holds: &'a [Entry<W>]) -> Result<Goes<'a>, Hitch> {
    if is.is_mount || holds.iter().any(|entry| entry.is.is_mount) {
        return Err(Hitch::OtherDisk);
    }
    if !holds.iter().all(Entry::is_whole) {
        return Err(Hitch::Unlisted);
    }
    Ok([(Path::new(""), is)].into_iter().chain(holds.iter().map(|entry| (entry.way.as_ref(), &entry.is))).collect())
}
