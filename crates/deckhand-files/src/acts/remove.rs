//! Removing something for good.

use std::{collections::BTreeMap, path::Path};

use super::{Acts, At, DEPTH_MAX, Done, Drive, Entry, Errno, Gate, Hitch, Inside, Item, Kind, Listed, NotDone, OWNERS, Open, Reach, Thing};
use crate::tree::is_unfinished;

/// What goes, by its way from the item, which is there itself with none.
type Goes<'a> = BTreeMap<&'a Path, &'a Thing>;
/// Whether this may go, which has that way from the first. It is asked right before.
pub(super) type May<'a> = &'a dyn Fn(&Path, &Thing) -> Result<(), Hitch>;

impl<D: Drive, G: Gate> Acts<D, G> {
    /// The item, and exactly what is on this list of it. From the first change on nothing has its name, so half of it is never taken
    /// for the whole. There all of it is compared with the list, and only then does the first thing go. What comes meanwhile stays.
    /// A link goes itself, and what it leads to stays.
    pub fn remove<P: AsRef<Path>, W: AsRef<Path>>(&mut self, what: &Listed<P, W>) -> Done<()> {
        self.act(|it| {
            let (goes, Item { at, is }) = (goes(what)?, &what.item);
            let at = at.as_ref();
            let (folder, name) = it.above(at)?;
            if is.kind != Kind::Folder {
                it.step()?;
                return it.goes((&folder, name), is);
            }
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
        let gate = self.gate.clone();
        let may = |way: &Path, is: &Thing| match goes.get(way) {
            _ if !gate.goes_on() => Err(Hitch::Stopped),
            Some(was) if was.is_still(is) => Ok(()),
            _ => Err(Hitch::Changed),
        };
        let Err(why) = self.clear(new, Path::new(""), &may, &mut false) else { return Ok(()) };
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

    /// This goes for good, and first what is in it: each only if it may. `went`: whether anything has, or has another name now.
    pub(super) fn clear(&mut self, at: At<'_, D::Folder>, way: &Path, may: May<'_>, went: &mut bool) -> Result<(), Hitch> {
        let is = match self.drive.about(at.0, at.1) {
            Err(Errno::NOENT) => return Ok(()),
            is => is?,
        };
        may(way, &is)?;
        if is.kind != Kind::Folder {
            let gone = self.goes(at, &is);
            *went |= gone.as_ref().err().is_none_or(|not| not.left.is_some());
            return gone.map_err(|not| not.why);
        }
        let opened = self.open_up(at, &is)?;
        self.clear_folder(at, way, &is, may, went).inspect_err(|_| self.lock(opened, &is))
    }
    fn clear_folder(&mut self, at: At<'_, D::Folder>, way: &Path, is: &Thing, may: May<'_>, went: &mut bool) -> Result<(), Hitch> {
        let folder = self.drive.enter(at.0, at.1)?;
        for name in self.drive.names(&folder, usize::MAX)?.0 {
            self.clear((&folder, &name), &way.join(&name), may, went)?;
        }
        may(way, is)?;
        self.drive.remove_folder(at.0, at.1)?;
        *went = true;
        Ok(())
    }
    /// One thing that isn't a folder goes for good, if it is still this. Others know its name, and could give that to another thing
    /// right after a look. So it gets one that nobody else knows, is looked at there, and goes: nobody ends it between the two.
    pub(super) fn goes(&mut self, at: At<'_, D::Folder>, is: &Thing) -> Done<()> {
        self.look(at, is)?;
        // (what an act is making has such a name)
        if is_unfinished(at.1) {
            return Ok(self.drive.unlink(at.0, at.1)?);
        }
        let aside = self.beside(at.1, "removing");
        let mine = (at.0, &*aside);
        self.drive.rename(at, mine)?;
        let gone = self.look(mine, is).and_then(|_| Ok(self.drive.unlink(mine.0, mine.1)?));
        gone.map_err(|why| NotDone { why, left: self.back(mine, at) })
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
