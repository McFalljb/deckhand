//! Removing something for good.

use std::{collections::BTreeMap, path::Path};

use super::{Acts, At, DEPTH_MAX, Done, Drive, Entry, Errno, Gate, Hitch, Inside, Item, Kind, Listed, NotDone, OWNERS, Open, Reach, Thing};

/// What goes, by its way from the item, which is there itself with none.
type Goes<'a> = BTreeMap<&'a Path, &'a Thing>;

impl<D: Drive, G: Gate> Acts<D, G> {
    /// The item, and exactly what is on this list of it. From the first change on nothing has its name, so half of it is never taken
    /// for the whole. There all of it is compared with the list, and only then does the first thing go. What comes meanwhile stays.
    /// A link goes itself, and what it leads to stays.
    pub fn remove<P: AsRef<Path>, W: AsRef<Path>>(&mut self, what: &Listed<P, W>) -> Done<()> {
        self.act(|it| {
            let (goes, Item { at, is }) = (goes(what)?, &what.item);
            let at = at.as_ref();
            let (folder, name) = it.above(at)?;
            let aside = it.beside(name, "removing");
            let (old, new) = ((&folder, name), (&folder, &*aside));
            it.step()?;
            let was = it.look(old, is)?;
            // (macOS 15 gives a folder that its owner can't write to no other name)
            let opened = it.open_up(old, &was)?;
            it.take_away(old, new, &at.with_file_name(&aside), &goes).inspect_err(|_| it.lock(opened, &was))
        })
    }
    fn take_away(&mut self, old: At<'_, D::Folder>, new: At<'_, D::Folder>, path: &Path, goes: &Goes<'_>) -> Done<()> {
        self.step()?;
        self.rename(goes[Path::new("")], old, new, path).map_err(|not| NotDone { left: not.left.and_then(|_| self.back(new, old)), ..not })?;
        self.is_all(new, goes).map_err(|why| NotDone { why, left: self.back(new, old) })?;
        let Err(why) = self.clear(new, Path::new(""), Some(goes)) else { return Ok(()) };
        // (if others took the rest of it away, it is gone all the same)
        self.left(new).map_or(Ok(()), |left| Err(NotDone { why, left: Some(left) }))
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
        let is_same = |entry: &Entry| matches!(entry.inside, None | Some(Inside::All)) && goes.get(&*entry.way).is_some_and(|was| was.is_still(&entry.is));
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
        let opened = self.open_up(at, &is)?;
        self.clear_folder(at, way, goes).inspect_err(|_| self.lock(opened, &is))
    }
    fn clear_folder(&mut self, at: At<'_, D::Folder>, way: &Path, goes: Option<&Goes<'_>>) -> Result<(), Hitch> {
        let folder = self.drive.enter(at.0, at.1)?;
        for name in self.drive.names(&folder, usize::MAX)?.0 {
            self.clear((&folder, &name), &way.join(&name), goes)?;
        }
        self.step().or_else(|why| if goes.is_some() { Err(why) } else { Ok(()) })?;
        Ok(self.drive.remove_folder(at.0, at.1)?)
    }

    /// Lets the user change a folder of theirs that they have locked. `None`: it wasn't.
    fn open_up(&mut self, at: At<'_, D::Folder>, is: &Thing) -> Result<Option<D::Folder>, Hitch> {
        if is.kind != Kind::Folder || is.mode & OWNERS == OWNERS {
            return Ok(None);
        }
        self.drive.unlock(at.0, at.1)?;
        Ok(Some(self.drive.enter(at.0, at.1)?))
    }
    /// Gives it its permissions back if it stays, wherever it is by now, and if nobody else has changed them.
    fn lock(&mut self, opened: Option<D::Folder>, was: &Thing) {
        if let Some(folder) = opened
            && self.drive.about_open(Open::Folder(&folder)).is_ok_and(|now| now.mode == OWNERS)
        {
            let _ = self.drive.set_mode(Open::Folder(&folder), was.mode);
        }
    }
}

/// By their ways, if the list is whole.
fn goes<P, W: AsRef<Path>>(what: &Listed<P, W>) -> Result<Goes<'_>, Hitch> {
    let goes: Goes<'_> = [(Path::new(""), &what.item.is)].into_iter().chain(what.entries.iter().map(|entry| (entry.way.as_ref(), &entry.is))).collect();
    if goes.values().any(|is| is.is_mount) {
        return Err(Hitch::OtherDisk);
    }
    if what.is_whole() { Ok(goes) } else { Err(Hitch::Unlisted) }
}
