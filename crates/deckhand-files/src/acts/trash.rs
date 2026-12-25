//! Into the Trash, and back.

use std::{
    ffi::OsString,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use super::{Acts, At, Bin, Done, Drive, Errno, Found, Gate, Hitch, Kind, NotDone, OWNERS, Open, Thing, cut};

/// So many things of one name the Trash holds.
const NAMES: usize = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trashed {
    pub was: PathBuf,
    /// `None`: the system doesn't say where it is now, so only the user can bring it back.
    pub now: Option<InTrash>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InTrash {
    pub at: PathBuf,
    pub is: Thing,
    /// The note beside it in a [`Bin::Folder`], which says where it was. It goes with it.
    pub note: Option<(PathBuf, Thing)>,
}

impl<D: Drive, G: Gate> Acts<D, G> {
    /// (The folders of the Trash stay, once they are made.)
    pub fn trash(&mut self, at: &Path, is: &Thing) -> Done<Trashed> {
        self.act(|it| {
            let now = match it.drive.bin() {
                Bin::Folder(bin) => Some(it.trash_into(at, is, &bin)?),
                Bin::Systems => it.trash_by_system(at, is)?,
            };
            Ok(Trashed { was: at.into(), now })
        })
    }

    /// To where it was, if nothing is there now and it is still that one.
    pub fn bring_back(&mut self, was: &Path, now: &InTrash) -> Done<Thing> {
        self.act(|it| {
            let is = it.shift(&now.at, &now.is, was)?;
            // (without the thing it says nothing any more. If it stays, the thing is back all the same)
            if let Some((path, note)) = &now.note
                && let Ok((folder, name)) = it.above(path)
            {
                let _ = it.clear_note((&folder, name), note);
            }
            Ok(is)
        })
    }

    /// It goes by its name alone, so what went is looked at afterwards. If nobody may look there, it is where the user finds it, and so
    /// is what somebody put in its place in the last moment.
    fn trash_by_system(&mut self, at: &Path, is: &Thing) -> Done<Option<InTrash>> {
        let (folder, name) = self.above(at)?;
        self.look((&folder, name), is)?;
        self.step()?;
        let Some(path) = self.drive.trash(at)? else { return Ok(None) };
        let Ok(Found { real, is: Some(now) }) = self.at(&path, false) else { return Ok(None) };
        if is.is_it(&now) {
            return Ok(Some(InTrash { at: real, is: now, note: None }));
        }
        let left = match self.above(&real) {
            Ok((bin, its_name)) => self.back((&bin, its_name), (&folder, name)),
            Err(_) => Some(real),
        };
        Err(NotDone { why: Hitch::Changed, left })
    }

    fn trash_into(&mut self, at: &Path, is: &Thing, bin: &Path) -> Done<InTrash> {
        let (folder, name) = self.above(at)?;
        self.look((&folder, name), is)?;
        let (files_path, files_is) = self.bin_folder(&bin.join("files"))?;
        let (info_path, _) = self.bin_folder(&bin.join("info"))?;
        if files_is.id.dev != is.id.dev {
            return Err(Hitch::OtherDisk.into());
        }
        let (files, info) = (self.drive.open(&files_path)?, self.drive.open(&info_path)?);
        let text = format!("[Trash Info]\nPath={}\nDeletionDate={}\n", escaped(at), self.drive.local_time());
        for n in 1..NAMES {
            let new_name = if n == 1 { cut(name) } else { OsString::from_iter([cut(name), format!(".{n}").into()]) };
            let note_name = OsString::from_iter([&*new_name, ".trashinfo".as_ref()]);
            let (path, note_path) = (files_path.join(&new_name), info_path.join(&note_name));
            // (the note comes first, and only where none is: so nobody else gets the name)
            let Some(note) = self.new_note((&info, &note_name), &note_path, &text)? else { continue };
            let done = self.is_free((&files, &new_name)).and_then(|()| self.step()).map_err(NotDone::from);
            match done.and_then(|()| self.rename(is, (&folder, name), (&files, &new_name), &path)) {
                Ok(now) => {
                    // (one that can't be seen now is still ours, and it is looked at again before it goes)
                    let is_ours = self.above(&note_path).and_then(|at| self.look((&at.0, at.1), &note)).map_or_else(|why| !is_others(why), |_| true);
                    return Ok(InTrash { at: path, is: now, note: is_ours.then_some((note_path, note)) });
                }
                // (what stays in the Trash keeps its note)
                Err(not) if not.left.is_some() => return Err(not),
                Err(NotDone { why, .. }) => {
                    let left = self.clear_note((&info, &note_name), &note);
                    if why != Hitch::Taken || left.is_some() {
                        return Err(NotDone { why, left });
                    }
                }
            }
        }
        Err(Hitch::Taken.into())
    }
    /// A folder of the Trash, which is made if it isn't there, with those above it.
    fn bin_folder(&mut self, path: &Path) -> Result<(PathBuf, Thing), Hitch> {
        match self.drive.real(path) {
            Err(Errno::NOENT) => {}
            Ok((_, is)) if is.kind != Kind::Folder => return Err(Hitch::NoFolder),
            found => return Ok(found?),
        }
        let (Some(above), Some(name)) = (path.parent(), path.file_name()) else { return Err(Hitch::NoFolder) };
        let (above, _) = self.bin_folder(above)?;
        let above = self.drive.open(&above)?;
        self.step()?;
        match self.drive.new_folder(&above, name, OWNERS) {
            Err(Errno::EXIST) => {}
            made => made?,
        }
        Ok(self.drive.real(path)?)
    }

    /// `None`: there is one with this name.
    fn new_note(&mut self, at: At<'_, D::Folder>, path: &Path, text: &str) -> Done<Option<Thing>> {
        self.step()?;
        let mut file = match self.drive.new_file(at.0, at.1, 0o600) {
            Err(Errno::EXIST) => return Ok(None),
            file => file?,
        };
        let written = self.drive.write(&mut file, text.as_bytes());
        // (as it was written, so that what somebody else writes into it shows)
        let note = self.drive.about_open(Open::File(&file)).map_err(|why| NotDone { why: why.into(), left: self.left(at) })?;
        let is_there = written.map_err(Hitch::from).and_then(|()| self.found(path, &note).ok_or(Hitch::Changed));
        is_there.map_err(|why| NotDone { why, left: self.clear_note(at, &note) })?;
        Ok(Some(note))
    }
    /// Takes a note away that says nothing any more, if it is still ours. What is left if that can't be.
    fn clear_note(&mut self, at: At<'_, D::Folder>, note: &Thing) -> Option<PathBuf> {
        let _ = self.step();
        match self.look(at, note) {
            Err(why) if is_others(why) => None,
            Ok(_) if self.drive.unlink(at.0, at.1).is_ok() => None,
            _ => self.left(at),
        }
    }
}

/// Whether what was ours is gone, or somebody else's by now.
fn is_others(why: Hitch) -> bool {
    matches!(why, Hitch::Missing | Hitch::Changed)
}

/// As a note has it: each byte that isn't a letter, a digit or one of these as `%` and two digits.
fn escaped(path: &Path) -> String {
    let one = |byte: &u8| match byte {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => char::from(*byte).to_string(),
        byte => format!("%{byte:02X}"),
    };
    path.as_os_str().as_bytes().iter().map(one).collect()
}
