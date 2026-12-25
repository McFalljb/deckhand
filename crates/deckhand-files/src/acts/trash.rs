//! Into the Trash, and back.

use std::{
    ffi::OsString,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

use super::{Acts, Bin, Done, Drive, Errno, Found, Gate, Hitch, Kind, NotDone, Thing};

/// So many things of one name the Trash holds.
const NAMES: usize = 1000;
/// Of a name, so that the number and the end of the note's name fit after it.
const NAME: usize = 200;
const PRIVATE: u32 = 0o700;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trashed<P = PathBuf> {
    pub was: P,
    /// `None`: the system doesn't say where it is now, so only the user can bring it back.
    pub now: Option<InTrash<P>>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InTrash<P = PathBuf> {
    pub at: P,
    pub is: Thing,
    /// The note beside it in a [`Bin::Folder`], which says where it was. It goes with it.
    pub note: Option<(P, Thing)>,
}

impl<D: Drive, G: Gate> Acts<D, G> {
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
    pub fn bring_back(&mut self, was: &Path, now: &InTrash) -> Done<()> {
        self.act(|it| {
            if let Some((path, note)) = &now.note {
                let (folder, name) = it.above(path)?;
                it.look((&folder, name), note)?;
            }
            it.shift(&now.at, &now.is, was)?;
            if let Some((path, _)) = &now.note
                && let Ok((folder, name)) = it.above(path)
            {
                // (without the thing it says nothing any more)
                let _ = it.drive.unlink(&folder, name);
            }
            Ok(())
        })
    }

    /// It goes by its name alone, so what went is looked at afterwards. If nobody may look there, it is where the user finds it.
    fn trash_by_system(&mut self, at: &Path, is: &Thing) -> Done<Option<InTrash>> {
        let (folder, name) = self.above(at)?;
        self.look((&folder, name), is)?;
        self.step()?;
        let Some(path) = self.drive.trash(at)? else { return Ok(None) };
        let Ok(Found { real, is: Some(now) }) = self.at(&path, false) else { return Ok(None) };
        if is.is_it(&now) {
            return Ok(Some(InTrash { at: real, is: now, note: None }));
        }
        let is_back = self.above(&real).is_ok_and(|(bin, its_name)| self.drive.rename((&bin, its_name), (&folder, name)).is_ok());
        Err(NotDone { why: Hitch::Changed, left: (!is_back).then_some(real) })
    }

    /// The note is made first, and only if it isn't there: so nobody else gets the name.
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
            let new_name = numbered(name.as_bytes(), n);
            let note = OsString::from_iter([&*new_name, ".trashinfo".as_ref()]);
            self.step()?;
            let mut file = match self.drive.new_file(&info, &note, 0o600) {
                Err(Errno::EXIST) => continue,
                file => file?,
            };
            let path = files_path.join(&new_name);
            let done = self.drive.write(&mut file, text.as_bytes()).map_err(NotDone::from).and_then(|()| {
                self.is_free(&files, &new_name)?;
                self.look((&folder, name), is)?;
                self.rename(is, (&folder, name), (&files, &new_name), &path)?;
                Ok(InTrash { at: path, is: self.drive.about(&files, &new_name)?, note: Some((info_path.join(&note), self.drive.about(&info, &note)?)) })
            });
            match done {
                Ok(done) => return Ok(done),
                Err(not) => {
                    let _ = self.drive.unlink(&info, &note);
                    if not.why != Hitch::Taken {
                        return Err(not);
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
        match self.drive.new_folder(&above, name, PRIVATE) {
            Err(Errno::EXIST) => {}
            made => made?,
        }
        Ok(self.drive.real(path)?)
    }
}

/// `name`, `name.2`, and so on. A long one is cut.
fn numbered(name: &[u8], n: usize) -> OsString {
    let mut name = match str::from_utf8(name) {
        Ok(text) => text[..text.floor_char_boundary(NAME)].into(),
        Err(_) => name[..name.len().min(NAME)].to_vec(),
    };
    if n > 1 {
        name.extend(format!(".{n}").bytes());
    }
    OsString::from_vec(name)
}
/// As a note has it: each byte that isn't a letter, a digit or one of these as `%` and two digits.
fn escaped(path: &Path) -> String {
    let one = |byte: &u8| match byte {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => char::from(*byte).to_string(),
        byte => format!("%{byte:02X}"),
    };
    path.as_os_str().as_bytes().iter().map(one).collect()
}
