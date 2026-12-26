//! Removing something for good.

use std::{collections::BTreeMap, path::Path};

use super::{Acts, At, DEPTH_MAX, Done, Drive, Entry, Errno, Gate, Hitch, Inside, Item, Kind, Left, Listed, NotDone, OWNERS, Open, Reach, Thing};
use crate::tree::is_unfinished;

/// What goes, by its way from the item, which is there itself with none.
type Goes<'a> = BTreeMap<&'a Path, &'a Thing>;
/// Whether this may go, which has that way from the first. It is asked right before.
pub(super) type May<'a> = &'a dyn Fn(&Path, &Thing) -> Result<(), Hitch>;

impl<D: Drive, G: Gate> Acts<D, G> {
    /// The item, and exactly what is on this list of it. A folder first gets a name that says that it is being removed, so half of it is
    /// never taken for the whole. There all of it is compared with the list, and only then does the first thing go. As long as nothing
    /// has gone, it gets its own name back. What comes meanwhile stays. A link goes itself, and what it leads to stays.
    ///
    /// **What this can't see:** that somebody changed a file and then put back its time, to the nanosecond, and its size. That a program
    /// has a file open that goes, and still writes into it: that is lost with the file. That one empty folder is there for another.
    pub fn remove<P: AsRef<Path>, W: AsRef<Path>>(&mut self, what: &Listed<P, W>) -> Done<()> {
        self.act(|it| {
            let (goes, Item { at, is }) = (goes(what)?, &what.item);
            let (folder, name) = it.above(at.as_ref())?;
            it.step()?;
            if is.kind != Kind::Folder {
                return it.goes((&folder, name), is);
            }
            let (inside, was) = it.open_it((&folder, name), is)?;
            // (macOS 15 gives a folder that its owner can't write to no other name)
            it.unlocked(&inside, &was, |it| it.take_away((&folder, name), &inside, &goes))?
        })
    }
    fn take_away(&mut self, old: At<'_, D::Folder>, inside: &D::Folder, goes: &Goes<'_>) -> Done<()> {
        self.step()?;
        let (aside, is, gate) = (self.beside(old.1), goes[Path::new("")], self.gate.clone());
        let new = (old.0, &*aside);
        self.drive.rename(old, new)?;
        let may = |way: &Path, is: &Thing| match goes.get(way) {
            _ if !gate.goes_on() => Err(Hitch::Stopped),
            Some(was) if was.is_still(is) => Ok(()),
            _ => Err(Hitch::Changed),
        };
        let mut went = false;
        let done = self.look(new, is).and_then(|_| self.is_all(inside, goes)).and_then(|()| self.clear(new, Path::new(""), &may, &mut went));
        let Err(why) = done else { return Ok(()) };
        if !went {
            return Err(NotDone { why, left: self.back(new, old, is) });
        }
        // (somebody can have moved it. If others took away the rest of it, it is gone all the same)
        let now = self.drive.path(inside);
        let left = if self.found(&now, is).is_some() { Some(Left { at: now, id: Some(is.id) }) } else { self.left(new, Some(is.id)) };
        left.map_or(Ok(()), |left| Err(NotDone { why, left: Some(left) }))
    }
    /// Whether what is in this folder is what is on the list, and nothing else.
    fn is_all(&mut self, folder: &D::Folder, goes: &Goes<'_>) -> Result<(), Hitch> {
        let (reach, mut now) = (Reach { entries: goes.len(), depth: DEPTH_MAX, enters: &|_| true }, vec![]);
        let inside = self.list_in(folder, Path::new(""), &reach, &mut { reach.entries }, &mut now)?;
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
        let (folder, was) = self.open_it(at, &is)?;
        self.unlocked(&folder, &was, |it| {
            for name in it.drive.names(&folder, usize::MAX)?.0 {
                it.clear((&folder, &name), &way.join(&name), may, went)?;
            }
            may(way, &is)?;
            // (it only takes an empty one)
            it.drive.remove_folder(at.0, at.1)?;
            *went = true;
            Ok(())
        })?
    }
    /// One thing that isn't a folder goes for good, if it is still this. Others know its name, and could give that to another thing
    /// right after a look. So it gets one that nobody else knows, is looked at there, and goes: nobody ends it between the two.
    pub(super) fn goes(&mut self, at: At<'_, D::Folder>, is: &Thing) -> Done<()> {
        self.look(at, is)?;
        // (what an act is making has such a name)
        if is_unfinished(at.1) {
            return Ok(self.drive.unlink(at.0, at.1)?);
        }
        let aside = self.beside(at.1);
        let mine = (at.0, &*aside);
        self.drive.rename(at, mine)?;
        let gone = self.look(mine, is).and_then(|_| Ok(self.drive.unlink(mine.0, mine.1)?));
        gone.map_err(|why| NotDone { why, left: self.back(mine, at, is) })
    }
    /// What has a name that only this act knows gets its own name back. If something has that by now, it says where it is.
    fn back(&mut self, now: At<'_, D::Folder>, was: At<'_, D::Folder>, is: &Thing) -> Option<Left> {
        if self.drive.rename(now, was).is_ok() { None } else { self.left(now, Some(is.id)) }
    }

    /// Does this with an open folder that the user may change. One that they have locked gets its permissions back afterwards, whatever came
    /// of it and wherever it is by then, if nobody else has changed them.
    fn unlocked<T>(&mut self, folder: &D::Folder, was: &Thing, act: impl FnOnce(&mut Self) -> T) -> Result<T, Hitch> {
        let open = was.mode | OWNERS;
        if open == was.mode {
            return Ok(act(self));
        }
        self.drive.set_mode(Open::Folder(folder), open)?;
        let done = act(self);
        if self.drive.about_open(Open::Folder(folder)).is_ok_and(|now| now.mode == open) {
            let _ = self.drive.set_mode(Open::Folder(folder), was.mode);
        }
        Ok(done)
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
