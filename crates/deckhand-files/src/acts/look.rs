//! What is at a place, and what is in a folder. Nothing is changed.

use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};

use super::{Acts, At, DEPTH_MAX, Drive, Errno, Gate, Hitch, Kind, Open, SignIn, Thing};

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Found {
    /// The same path without a link on the way. What isn't there yet is in the folder that is.
    pub real: PathBuf,
    pub is: Option<Thing>,
}

/// How far a list goes.
pub struct Reach<'a> {
    /// How many entries, in all folders together. A folder's own come before those of the folders in it.
    pub entries: usize,
    /// Folders within folders: 0 for one folder alone. Never more than [`DEPTH_MAX`].
    pub depth: usize,
    /// Whether to go into one, by its way from the first.
    pub enters: &'a dyn Fn(&Path) -> bool,
}

/// Whether all that is in a folder is on a list. Only of `All` does a name that isn't there mean that nothing has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Inside {
    All,
    /// There was more than the list may hold.
    More,
    /// Nobody looked: [`Reach`] says no.
    Passed,
    Unreadable,
}

#[derive(Clone, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Entry<W = PathBuf> {
    /// From the folder that was listed.
    pub way: W,
    pub is: Thing,
    /// Of a folder.
    pub inside: Option<Inside>,
}

/// Something at a place, and not another that has its name.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Item<P = PathBuf> {
    pub at: P,
    pub is: Thing,
}

/// Something with all that is in it, as somebody saw it: what is copied, or goes for good.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Listed<P = PathBuf, W = PathBuf> {
    pub item: Item<P>,
    /// Whether that is all.
    pub inside: Inside,
    /// Sorted by their names, and right after each folder what is in it. What isn't to be in a copy is taken out here.
    pub entries: Vec<Entry<W>>,
}
impl<P, W> Listed<P, W> {
    /// Anything but a folder, or an empty one.
    pub fn only(item: Item<P>) -> Self {
        Self { item, inside: Inside::All, entries: vec![] }
    }
    /// Whether nothing more is in it than somebody knows of.
    pub(super) fn is_whole(&self) -> bool {
        self.inside == Inside::All && self.entries.iter().all(|entry| matches!(entry.inside, None | Some(Inside::All)))
    }
}

/// Things by their names, and the name that the rest comes after.
pub type Page = (Vec<(OsString, Thing)>, Option<OsString>);

impl<D: Drive, G: Gate> Acts<D, G> {
    /// What is at a path. `follows`: a link at its end isn't meant itself, but what it leads to. One that leads nowhere is
    /// nothing then. An error if it can't be told.
    pub fn at(&mut self, path: &Path, follows: bool) -> Result<Found, Errno> {
        if follows {
            match self.drive.real(path) {
                Err(Errno::NOENT | Errno::NOTDIR) => {}
                found => return found.map(|(real, is)| Found { real, is: Some(is) }),
            }
        }
        // (what isn't there, by its names from the last one on)
        let (mut above, mut names) = (path, vec![]);
        while let (Some(name), Some(folder)) = (above.file_name(), above.parent()) {
            names.push(name);
            above = folder;
            let (folder, is) = match self.drive.real(folder) {
                Err(Errno::NOENT | Errno::NOTDIR) => continue,
                found => found?,
            };
            let real = names.iter().rev().fold(folder.clone(), |path, name| path.join(name));
            let is = if names.len() == 1 && is.kind == Kind::Folder && !follows { self.there(&folder, name)? } else { None };
            return Ok(Found { real, is });
        }
        self.drive.real(above).map(|(real, is)| Found { real, is: Some(is) })
    }
    /// Whether nobody here remembers what it says: a sign-in, a key, or what is in a folder of secrets under the home folder.
    pub fn is_secret(&self, path: &Path) -> bool {
        self.drive.is_secret(path)
    }
    /// How secret what is there is by its name alone: something that a link leads to has two.
    pub fn class(&self, path: &Path) -> SignIn {
        self.drive.class(path)
    }
    /// Whether two names in this folder that differ only in their case are one.
    pub fn ignores_case(&mut self, folder: &Path) -> Result<bool, Errno> {
        let folder = self.drive.open(folder)?;
        Ok(self.drive.ignores_case(&folder))
    }
    /// The path of this thing as its folder has the name: some disks take several for one ([`Acts::ignores_case`]), and some write a new
    /// one in another way. As it was given, if it isn't there under any that could be meant.
    pub fn spelled(&mut self, path: &Path, is: &Thing) -> Result<PathBuf, Errno> {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else { return Ok(path.into()) };
        let open = self.drive.open(folder)?;
        let names = self.drive.names(&open, usize::MAX)?.0;
        if names.iter().any(|other| other == name) {
            return Ok(path.into());
        }
        // (a file can have a second name there that is another one)
        let is_near = |other: &OsStr| other.eq_ignore_ascii_case(name) || !other.is_ascii() || !name.is_ascii();
        let mut its = names.iter().filter(|other| is_near(other) && self.drive.about(&open, other).is_ok_and(|there| is.is_it(&there)));
        Ok(its.next().map_or(path.into(), |other| folder.join(other)))
    }
    fn there(&mut self, folder: &Path, name: &OsStr) -> Result<Option<Thing>, Errno> {
        let folder = self.drive.open(folder)?;
        match self.drive.about(&folder, name) {
            Err(Errno::NOENT) => Ok(None),
            found => found.map(Some),
        }
    }

    /// What is in a folder, and in those in it. The path may lead through links: the list says where it really is. An error if the
    /// folder itself can't be read, or if somebody ends it.
    pub fn list(&mut self, path: &Path, reach: &Reach<'_>) -> Result<Listed, Errno> {
        let (at, is) = self.drive.real(path)?;
        if is.kind != Kind::Folder {
            return Err(Errno::NOTDIR);
        }
        let folder = self.drive.open(&at)?;
        if !is.is_it(&self.drive.about_open(Open::Folder(&folder))?) {
            return Err(Errno::STALE);
        }
        let mut list = Listed::only(Item { at, is });
        list.inside = self.list_in(&folder, Path::new(""), reach, &mut { reach.entries }, &mut list.entries)?;
        // (what is in one below can be unreadable. The first is what was asked for)
        if list.inside == Inside::Unreadable { Err(Errno::ACCESS) } else { Ok(list) }
    }
    /// The first `most` things in one folder that come after this name, for whoever goes through a large one by steps, and after which
    /// name there are more. The path is the real one: a folder behind a link is `LOOP`.
    pub fn page(&mut self, path: &Path, after: Option<&OsStr>, most: usize) -> Result<Page, Errno> {
        let folder = self.drive.open(path)?;
        let (names, more) = self.drive.names_after(&folder, after, most)?;
        let more = names.last().filter(|_| more).cloned();
        let mut entries = vec![];
        for name in names {
            match self.drive.about(&folder, &name) {
                Err(Errno::NOENT) => {} // gone meanwhile
                is => entries.push((name, is?)),
            }
        }
        Ok((entries, more))
    }
    /// Opens the very folder that was seen, and says how it is now. (Not all of that: on a Mac an open one doesn't tell that another
    /// disk is mounted there.)
    pub(super) fn open_it(&mut self, at: At<'_, D::Folder>, is: &Thing) -> Result<(D::Folder, Thing), Hitch> {
        let folder = self.drive.enter(at.0, at.1)?;
        let now = self.drive.about_open(Open::Folder(&folder))?;
        if is.is_it(&now) { Ok((folder, now)) } else { Err(Hitch::Changed) }
    }
    /// `way`: how one got here from the first. `left`: so many entries may still come.
    pub(super) fn list_in(&mut self, folder: &D::Folder, way: &Path, reach: &Reach<'_>, left: &mut usize, entries: &mut Vec<Entry>) -> Result<Inside, Errno> {
        if !self.gate.goes_on() {
            return Err(Errno::CANCELED);
        }
        let Ok((names, more)) = self.drive.names(folder, *left) else { return Ok(Inside::Unreadable) };
        *left -= names.len();
        let mut its = vec![];
        for name in names {
            match self.drive.about(folder, &name) {
                Ok(is) => its.push((name, is)),
                Err(Errno::NOENT) => {} // gone meanwhile
                Err(_) => return Ok(Inside::Unreadable),
            }
        }
        let depth = way.iter().count();
        for (name, is) in its {
            let (at, way, is_folder) = (entries.len(), way.join(&name), is.kind == Kind::Folder);
            entries.push(Entry { way: way.clone(), is, inside: is_folder.then_some(Inside::Passed) });
            if is_folder && depth < reach.depth && (reach.enters)(&way) {
                entries[at].inside = Some(if depth == DEPTH_MAX {
                    Inside::More
                } else if let Ok((folder, _)) = self.open_it((folder, &name), &entries[at].is) {
                    self.list_in(&folder, &way, reach, left, entries)?
                } else {
                    Inside::Unreadable
                });
            }
        }
        Ok(if more { Inside::More } else { Inside::All })
    }
}
