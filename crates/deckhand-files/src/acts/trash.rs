//! Into the Trash, and back.

use std::{
    ffi::OsString,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use super::{Acts, At, Bin, Done, Drive, Errno, Found, Gate, Hitch, Item, NotDone, Open, Thing, cut};

/// So many things of one name the Trash holds.
const NAMES: usize = 1000;

/// Something in the Trash.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InTrash<P = PathBuf> {
    pub item: Item<P>,
    /// What the Trash of Linux has beside it, which says where it was. It goes with it, if nobody has changed it since.
    pub note: Option<Item<P>>,
}

impl<D: Drive, G: Gate> Acts<D, G> {
    /// `None`: the system doesn't say where it is now, so only the user can bring it back.
    pub fn trash(&mut self, at: &Path, is: &Thing) -> Done<Option<InTrash>> {
        self.act(|it| {
            let (folder, name) = it.above(at)?;
            it.step()?;
            // (whatever is in the place of a folder of the Trash, it isn't one)
            let bin = it.drive.bin().map_err(|why| if why == Errno::EXIST { Hitch::NoFolder } else { why.into() })?;
            it.look((&folder, name), is)?;
            match bin {
                Bin::Folders { files, info } => it.trash_into((&folder, name), at, is, [&files, &info]).map(Some),
                Bin::Systems => it.trash_by_system(at, is),
            }
        })
    }

    /// To where it was, if nothing is there now and it is still that one.
    pub fn bring_back<P: AsRef<Path>>(&mut self, now: &InTrash<P>, was: &Path) -> Done<Thing> {
        self.act(|it| {
            let is = it.shift(now.item.at.as_ref(), &now.item.is, was)?;
            // (without the thing it says nothing any more. If it stays, the thing is back all the same)
            if let Some(note) = &now.note
                && let Ok((folder, name)) = it.above(note.at.as_ref())
            {
                let _ = it.clear_note((&folder, name), &note.is);
            }
            Ok(is)
        })
    }

    /// It goes by its name alone, so what went is looked at afterwards. If nobody may look there, it is where the user finds it, and so
    /// is what somebody put in its place in the last moment.
    fn trash_by_system(&mut self, at: &Path, is: &Thing) -> Done<Option<InTrash>> {
        let Some(path) = self.drive.trash(at)? else { return Ok(None) };
        let Ok(Found { real, is: Some(now) }) = self.at(&path, false) else { return Ok(None) };
        if is.is_it(&now) { Ok(Some(InTrash { item: Item { at: real, is: now }, note: None })) } else { Err(NotDone { why: Hitch::Changed, left: Some(real) }) }
    }

    fn trash_into(&mut self, what: At<'_, D::Folder>, was: &Path, is: &Thing, [files_path, info_path]: [&Path; 2]) -> Done<InTrash> {
        let (files, info) = (self.drive.open(files_path)?, self.drive.open(info_path)?);
        if self.drive.about_open(Open::Folder(&files))?.id.dev != is.id.dev {
            return Err(Hitch::OtherDisk.into());
        }
        let text = format!("[Trash Info]\nPath={}\nDeletionDate={}\n", escaped(was), self.drive.local_time());
        for n in 1..NAMES {
            let name = if n == 1 { cut(what.1) } else { OsString::from_iter([cut(what.1), format!(".{n}").into()]) };
            let note_name = OsString::from_iter([&*name, ".trashinfo".as_ref()]);
            let (path, note_path) = (files_path.join(&name), info_path.join(&note_name));
            // (the note comes first, and only where none is: so nobody else gets the name)
            let Some(note) = self.new_note((&info, &note_name), &note_path, &text)? else { continue };
            let done = self.step().map_err(NotDone::from).and_then(|()| self.rename(is, what, (&files, &name), &path));
            let not = match done {
                Ok(now) => return Ok(InTrash { item: Item { at: path, is: now }, note: Some(Item { at: note_path, is: note }) }),
                // (what stays in the Trash keeps its note, so the user can take it back out)
                Err(not) if not.left.is_some() => return Err(not),
                Err(not) => NotDone { left: self.clear_note((&info, &note_name), &note), ..not },
            };
            if not.why != Hitch::Taken || not.left.is_some() {
                return Err(not);
            }
        }
        Err(Hitch::Taken.into())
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
