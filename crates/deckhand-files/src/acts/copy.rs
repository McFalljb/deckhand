//! Copying something, as far as it goes: beside its place first, then into it.

use std::path::{Path, PathBuf};

use super::{Acts, At, Done, Drive, Entry, Gate, Hitch, Inside, Item, Kind, Listed, NotDone, Open, SignIn, Thing, make::Made};

/// So much of a file is copied between two looks at whether it goes on.
const PIECE: usize = 1 << 20;
/// What a copy takes over. (Whose it is and what it may do for its owner's sake, it doesn't.)
const MODE: u32 = 0o777;

/// There is a copy, as far as it came.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Copied {
    pub is: Thing,
    /// So many of the entries were looked at. What comes after them wasn't begun.
    pub reached: usize,
    /// Those of them that aren't in the copy.
    pub missing: Vec<(PathBuf, Hitch)>,
    /// Why it went no further.
    pub stopped: Option<Hitch>,
}

/// A folder and its copy, both open.
struct Both<F> {
    from: F,
    to: F,
    /// As it is now. The copy gets it last: it may not let anything be put into it.
    mode: u32,
}
/// The copy, and of a folder what is needed to go on in it.
type One<F> = (Thing, Option<Both<F>>);
struct Level<'a, F> {
    way: &'a Path,
    both: Both<F>,
}

impl<D: Drive, G: Gate> Acts<D, G> {
    /// Copies it there, where nothing is, and of what is in it these entries. Links stay links.
    /// What can't be copied is said, and the rest goes on. A cancel or a full disk ends it, and what was copied stays. Half of a file
    /// is never in it. It gets its name last, so what has that is never the half of something that nobody told. Nobody waits for
    /// the disk to have it.
    pub fn copy<P: AsRef<Path>, W: AsRef<Path>>(&mut self, what: &Listed<P, W>, to: &Path) -> Done<Copied> {
        self.act(|it| {
            let Listed { item: Item { at: from, is }, inside, entries: holds } = what;
            let from = from.as_ref();
            if *inside != Inside::All || holds.iter().any(|entry| entry.inside == Some(Inside::More)) {
                return Err(Hitch::Unlisted.into());
            }
            let (source, name) = it.above(from)?;
            it.look((&source, name), is)?;
            if is.kind == Kind::Folder && to.starts_with(from) {
                return Err(Hitch::IntoItself.into());
            }
            let (target, new_name) = it.above_new(to)?;
            it.is_free((&target, new_name))?;
            let (aside, mut made) = (it.aside(), Made::new());
            let new = (&target, &*aside);
            let mut copied = Copied { is: is.clone(), reached: 0, missing: vec![], stopped: None };
            let done = it.copy_all((&source, name), is, new, holds, &mut made, &mut copied).and_then(|(is, both)| Ok((it.rename(&is, new, (&target, new_name), to)?, both)));
            let (is, both) = done.map_err(|not| it.discard(new, Path::new(""), &made, not))?;
            copied.is = is;
            // (macOS 15 gives a folder that its owner can't write to no other name)
            if let Some(mode) = both.and_then(|both| it.close(&both)) {
                copied.is.mode = mode;
            }
            Ok(copied)
        })
    }
    /// The copy itself, which one that is, and what is in it.
    fn copy_all<'a, W: AsRef<Path>>(&mut self, from: At<'_, D::Folder>, is: &Thing, new: At<'_, D::Folder>, holds: &'a [Entry<W>], made: &mut Made<'a>, copied: &mut Copied) -> Done<One<D::Folder>> {
        let (copy, both) = self.copy_one(from, is, new, Path::new(""), made)?;
        if let Some(both) = &both {
            self.copy_entries(both, holds, made, copied)?;
        }
        // (one that was cancelled gets its name, too)
        let _ = self.step();
        Ok((copy, both))
    }
    fn copy_entries<'a, W: AsRef<Path>>(&mut self, first: &Both<D::Folder>, holds: &'a [Entry<W>], made: &mut Made<'a>, copied: &mut Copied) -> Done<()> {
        let mut levels: Vec<Level<'_, D::Folder>> = vec![];
        for Entry { way, is, inside } in holds {
            let way = way.as_ref();
            let (above, name) = (way.parent().unwrap_or(Path::new("")), way.file_name().unwrap_or_default());
            while let Some(level) = levels.pop_if(|level| !way.starts_with(level.way)) {
                self.close(&level.both);
            }
            let (within, both) = levels.last().map_or((Path::new(""), first), |level| (level.way, &level.both));
            let done = match inside {
                Some(Inside::Unreadable) => Err(Hitch::NoAccess.into()),
                Some(Inside::Passed) => Err(Hitch::Unlisted.into()),
                _ if above != within => Err(Hitch::NoFolder.into()),
                // (half of a file goes again)
                _ => self.copy_one((&both.from, name), is, (&both.to, name), way, made).map_err(|why| self.discard((&both.to, name), way, made, why.into())),
            };
            match done {
                Ok((_, both)) => levels.extend(both.map(|both| Level { way, both })),
                // (nobody can take it away)
                Err(not) if not.left.is_some() => return Err(not.why.into()),
                Err(NotDone { why: why @ (Hitch::Stopped | Hitch::Full), .. }) => {
                    copied.stopped = Some(why);
                    break;
                }
                Err(not) => copied.missing.push((way.into(), not.why)),
            }
            copied.reached += 1;
        }
        while let Some(level) = levels.pop() {
            self.close(&level.both);
        }
        Ok(())
    }
    /// Gives a copy its permissions, and says which. (If they can't be set, it is open to the user alone.)
    fn close(&mut self, both: &Both<D::Folder>) -> Option<u32> {
        let mode = both.mode & MODE;
        self.drive.set_mode(Open::Folder(&both.to), mode).ok().map(|()| mode)
    }

    /// Of a folder, only itself: it and its copy, open. (If it breaks off, half of it is there.)
    fn copy_one<'a>(&mut self, from: At<'_, D::Folder>, is: &Thing, to: At<'_, D::Folder>, way: &'a Path, made: &mut Made<'a>) -> Result<One<D::Folder>, Hitch> {
        if is.sign_in == SignIn::Is {
            return Err(Hitch::Refused);
        }
        match (is.kind, &is.link) {
            (Kind::Folder, _) => {
                let (from, Thing { mode, .. }) = self.open_it(from, is)?;
                let (to, copy) = self.new_folder(to, 0o700, way, made)?;
                Ok((copy, Some(Both { from, to, mode })))
            }
            (Kind::File, _) => {
                let source = self.drive.file(from.0, from.1)?;
                self.is_still(&source, is)?;
                let (target, copy) = self.new_file(to, 0o600, way, made)?;
                self.copy_bytes(source, is, target)?;
                Ok((copy, None))
            }
            (Kind::Link, Some(link)) => {
                self.look(from, is)?;
                Ok((self.new_link(to, link, way, made)?, None))
            }
            _ => Err(Hitch::Refused),
        }
    }
    fn copy_bytes(&mut self, mut source: D::File, is: &Thing, mut target: D::File) -> Result<(), Hitch> {
        let (mut piece, mut size) = (vec![0; PIECE.min(is.size as usize + 1)], 0);
        loop {
            let count = self.drive.read(&mut source, &mut piece)?;
            if count == 0 {
                break;
            }
            size += count as u64;
            // (one that grows is never copied for ever)
            if size > is.size {
                return Err(Hitch::Changed);
            }
            self.drive.write(&mut target, &piece[..count])?;
            self.step()?;
        }
        self.is_still(&source, is)?;
        Ok(self.drive.set_mode(Open::File(&target), is.mode & MODE)?)
    }
    fn is_still(&mut self, file: &D::File, is: &Thing) -> Result<(), Hitch> {
        if is.is_still(&self.drive.about_open(Open::File(file))?) { Ok(()) } else { Err(Hitch::Changed) }
    }
}
