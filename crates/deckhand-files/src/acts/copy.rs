//! Copying something, as far as it goes.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

use super::{Acts, Drive, Gate, Hitch, Kind, Open, SignIn, Thing};

/// So much of a file is copied between two looks at whether it goes on.
const PIECE: usize = 1 << 20;
/// What a copy takes over. (Whose it is and what it may do for its owner's sake, it doesn't.)
const MODE: u32 = 0o777;

/// Something in the item that is to be copied with it: its way from there.
pub type Part<'a> = (&'a Path, &'a Thing);

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Copied {
    /// The copy, as far as it came. `None`: nothing is there.
    pub is: Option<Thing>,
    /// So many of the parts were looked at. What comes after them wasn't begun.
    pub reached: usize,
    /// Those of them that aren't in the copy.
    pub missing: Vec<(PathBuf, Hitch)>,
    /// Why it went no further.
    pub stopped: Option<Hitch>,
}
impl Copied {
    fn not(why: Hitch) -> Self {
        Self { is: None, reached: 0, missing: vec![], stopped: Some(why) }
    }
}

/// A folder and its copy, both open.
struct Both<F> {
    from: F,
    to: F,
    /// As it is now. The copy gets it last: it may not let anything be put into it.
    mode: u32,
}
struct Level<'a, F> {
    way: &'a Path,
    both: Both<F>,
}

impl<D: Drive, G: Gate> Acts<D, G> {
    /// Copies it there, where nothing is, and of what is in it these parts, each folder before what is in it. Links stay links.
    /// What can't be copied is said, and the rest goes on; a full disk ends it. Half of a file is never left. Nobody waits for the
    /// disk to have it.
    pub fn copy(&mut self, from: &Path, is: &Thing, parts: &[Part<'_>], to: &Path) -> Copied {
        self.through(|it| it.copy_it(from, is, parts, to).unwrap_or_else(Copied::not), || Copied::not(Hitch::Stopped))
    }
    fn copy_it(&mut self, from: &Path, is: &Thing, parts: &[Part<'_>], to: &Path) -> Result<Copied, Hitch> {
        let (source, name) = self.above(from)?;
        self.look((&source, name), is)?;
        if is.kind == Kind::Folder && to.starts_with(from) {
            return Err(Hitch::IntoItself);
        }
        let (target, new_name) = self.above_new(to)?;
        self.is_free(&target, new_name)?;
        let mut copied = Copied { is: None, reached: 0, missing: vec![], stopped: None };
        if let Some(both) = self.copy_one((&source, name), is, (&target, new_name))? {
            let mut levels = vec![Level { way: Path::new(""), both }];
            self.copy_parts(parts, &mut levels, &mut copied);
            levels.into_iter().rev().for_each(|level| self.close(level));
        }
        copied.is = self.drive.about(&target, new_name).ok();
        Ok(copied)
    }
    fn copy_parts<'a>(&mut self, parts: &[Part<'a>], levels: &mut Vec<Level<'a, D::Folder>>, copied: &mut Copied) {
        for (way, is) in parts {
            let (above, name) = (way.parent(), way.file_name().unwrap_or_default());
            // (the first one stays open: every way begins there)
            while levels.len() > 1 && levels.last().is_some_and(|level| !way.starts_with(level.way)) {
                levels.pop().into_iter().for_each(|level| self.close(level));
            }
            let done = match levels.last() {
                Some(Level { way, both }) if above == Some(way) => self.copy_one((&both.from, name), is, (&both.to, name)),
                _ => Err(Hitch::NoFolder),
            };
            match done {
                Ok(None) => {}
                Ok(Some(both)) => levels.push(Level { way, both }),
                Err(why @ (Hitch::Stopped | Hitch::Full)) => {
                    copied.stopped = Some(why);
                    return;
                }
                Err(why) => copied.missing.push((way.to_path_buf(), why)),
            }
            copied.reached += 1;
        }
    }
    /// (a copy whose permissions can't be set is open to the user alone, and nobody else)
    fn close(&mut self, Level { both, .. }: Level<'_, D::Folder>) {
        let _ = self.drive.set_mode(Open::Folder(&both.to), both.mode & MODE);
    }

    /// Of a folder, only itself: it and its copy, open.
    fn copy_one(&mut self, from: (&D::Folder, &OsStr), is: &Thing, to: (&D::Folder, &OsStr)) -> Result<Option<Both<D::Folder>>, Hitch> {
        if is.sign_in == SignIn::Is {
            return Err(Hitch::Refused);
        }
        match (is.kind, &is.link) {
            (Kind::Folder, _) => {
                let source = self.drive.enter(from.0, from.1)?;
                let mode = self.look(from, is)?.mode;
                self.step()?;
                self.drive.new_folder(to.0, to.1, 0o700)?;
                return Ok(Some(Both { from: source, to: self.drive.enter(to.0, to.1)?, mode }));
            }
            (Kind::File, _) => self.copy_file(from, is, to)?,
            (Kind::Link, Some(link)) => {
                self.look(from, is)?;
                self.step()?;
                self.drive.new_link(to.0, to.1, link)?;
            }
            _ => return Err(Hitch::Refused),
        }
        Ok(None)
    }
    fn copy_file(&mut self, from: (&D::Folder, &OsStr), is: &Thing, to: (&D::Folder, &OsStr)) -> Result<(), Hitch> {
        let mut source = self.drive.file(from.0, from.1)?;
        self.is_still(&source, is)?;
        self.step()?;
        let mut target = self.drive.new_file(to.0, to.1, 0o600)?;
        self.copy_bytes(&mut source, is, &mut target).inspect_err(|_| {
            // (if it is still ours. What is left if that fails is on the list of what isn't copied)
            if let (Ok(ours), Ok(there)) = (self.drive.about_file(&target), self.drive.about(to.0, to.1))
                && ours.is_it(&there)
            {
                let _ = self.drive.unlink(to.0, to.1);
            }
        })
    }
    fn copy_bytes(&mut self, source: &mut D::File, is: &Thing, target: &mut D::File) -> Result<(), Hitch> {
        let (mut piece, mut size) = (vec![0; PIECE.min(is.size as usize + 1)], 0);
        loop {
            let count = self.drive.read(source, &mut piece)?;
            if count == 0 {
                break;
            }
            size += count as u64;
            // (one that grows is never copied for ever)
            if size > is.size {
                return Err(Hitch::Changed);
            }
            self.drive.write(target, &piece[..count])?;
            self.step()?;
        }
        self.is_still(source, is)?;
        Ok(self.drive.set_mode(Open::File(target), is.mode & MODE)?)
    }
    fn is_still(&mut self, file: &D::File, is: &Thing) -> Result<(), Hitch> {
        if is.is_still(&self.drive.about_file(file)?) { Ok(()) } else { Err(Hitch::Changed) }
    }
}
