//! What a worker has of files and folders: **acts that somebody wants done, never calls of the system.**
//!
//! Each act that changes something names the thing itself ([`Item`]), looks again right before it acts, never replaces what it
//! didn't name, and says what really came of it, also when it broke off in the middle. No rule of a domain is in it: who may,
//! which folder is a project's, what asks the user. A domain looks, decides, and names what it means.
//!
//! | Act | Names | Broken off in the middle |
//! |---|---|---|
//! | [`read`](Files::read) | a place, and how much | nothing is said |
//! | [`save`](Files::save) | the text that it replaces, or that nothing is there | [`Saved`] |
//! | [`at`](Files::at) | a place | nothing is said |
//! | [`list`](Files::list) | a folder, how many entries, how deep | of each folder: whether all of it is here |
//! | [`make`](Files::make) | a place where nothing is | nothing is there; at most what is `left`, and where |
//! | [`move_to`](Files::move_to) | the item, and a place where nothing is | it is where it was, or that says where |
//! | [`copy`](Files::copy) | the item, each thing in it, and a place where nothing is | how far it came, and each thing that wasn't copied and why; or nothing is there |
//! | [`trash`](Files::trash) | the item | it is where it was, or that says where |
//! | [`bring_back`](Files::bring_back) | the item in the Trash, and where it was | it is in the Trash, or that says where |
//! | [`remove`](Files::remove) | the item, and each thing in it | it has another name, and that says which |
//!
//! **An act names no place where the thing isn't.** It looks there once it is done, and if a folder on the way has been moved
//! meanwhile, it undoes that: [`Hitch::Changed`].
//!
//! **If the core is killed in the middle,** nothing of the user's is lost, or under a name that nobody is shown. What was there
//! before is where it was, or where it was to go, or beside that as `Notes.md.removing-…` or `….moving-…`. What an act was making is
//! under a name like `.tmp-0123456789abcdef` until it is whole, and can be thrown away: `deckhand_files::tree::is_unfinished`.
//!
//! **Places are real ones** in all acts that change something but `save`: [`Found::real`]. A folder on the way that has become a
//! link is refused.
//!
//! **A name that isn't text** is in no [`Place`], so nobody can name such a file by itself: only the folder that it is in. It is
//! moved, copied and trashed with that. A list has it ([`Way`]), so that somebody can show it.
//!
//! The world has them from `deckhand_files::acts`, over the disk that somebody gives it: this machine's in `deckhand-serve`, and
//! in a domain's test, in a temporary folder; or the made-up one (`testing::disk`), which every `Desk` has.

use std::{fmt, io, path::Path, sync::Arc};

use deckhand_files::{
    acts::{self, Acts, Drive, Errno, Gate, ReadError},
    save::Why,
};
pub use deckhand_files::{
    acts::{DEPTH_MAX, Hitch, Id, Inside, Kind, Over, SignIn, Thing},
    save::Saved,
};
use deckhand_protocol::{
    command::files::OnDisk,
    error::{ErrorCode, Refusal},
    limits::DOC_BYTES_MAX,
};

use super::Save;
use crate::model::place::{Place, Way, Words};

pub trait Files {
    /// A file, following links. It says which one it read, and where that really is. A sign-in is never read.
    fn read(&mut self, from: &Place, most: usize, over: Over) -> Result<Read, Refusal>;
    /// `deckhand_files::save`, of what is there now, if that is what is to be replaced. The one way to change a file, and to make
    /// a new one with the permissions that the user gives new files.
    fn save(&mut self, save: &Save) -> Saved;
    /// What is at a place, and where that really is. Its folders' links are followed. An error if that can't be told.
    fn at(&mut self, place: &Place, last: Last) -> Result<Found, Refusal>;
    /// What is in a folder, and in those in it. An error if the folder itself can't be read, or isn't one.
    fn list(&mut self, folder: &Place, reach: &Reach<'_>) -> Result<Listed, Refusal>;

    /// Makes this where nothing is, whole or not at all. Its folder has to be there: [`folders_above`]. A text is on the disk when
    /// this returns, as far as the disk can promise that.
    fn make(&mut self, at: &Place, what: &New) -> Result<Item, NotDone>;
    /// Moves it there, where nothing is. Another way to write its own name counts as nothing.
    fn move_to(&mut self, item: &Item, to: &Place) -> Result<Item, NotDone>;
    /// Copies it there, where nothing is. Of a folder it copies `holds`, what [`Files::list`] said was in it, without what the
    /// domain took out of that, and nothing else. Links stay links. What can't be copied is said, and the rest goes on. A cancel or a
    /// full disk ends it, and what was copied by then stays. It gets its name last.
    fn copy(&mut self, item: &Item, holds: &[Entry], to: &Place) -> Result<Copied, NotDone>;
    fn trash(&mut self, item: &Item) -> Result<Trashed, NotDone>;
    /// To where it was, if nothing is there now, and it is still that one.
    fn bring_back(&mut self, trashed: &Trashed) -> Result<Item, NotDone>;
    /// For good: the item and exactly what it `holds`, as [`Files::list`] said. Only for what Deckhand made itself: all that is a
    /// user's goes into the [`trash`](Files::trash).
    ///
    /// The list has to be whole, with no other disk in it. If anything is more than on it, or was changed since, nothing goes
    /// ([`Hitch::Changed`]). An empty list means an empty folder. What comes into it once it is being removed stays, and `left` says
    /// where. If others take the rest of it away meanwhile, it is removed. It never goes through a link: one in it goes itself, and
    /// what it leads to stays.
    fn remove(&mut self, item: &Item, holds: &[Entry]) -> Result<(), NotDone>;
}

/// Something at a place, and not another that has its name.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Item {
    pub at: Place,
    pub is: Thing,
}
/// `deckhand_files::acts::NotDone`, with places.
pub type NotDone = deckhand_files::acts::NotDone<Place>;

pub struct Read {
    pub bytes: Vec<u8>,
    /// Whether there is more of it than `bytes`.
    pub cut: bool,
    pub is: Item,
}

/// Whether a link at the end of a place is meant itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Last {
    Itself,
    /// What it leads to. One that leads nowhere is nothing.
    Followed,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The same place without a link on the way. What isn't there yet is in the folder that is.
    pub real: Place,
    pub is: Option<Thing>,
}

/// How far a list goes.
pub struct Reach<'a> {
    /// How many entries, in all folders together. A folder's own come before those of the folders in it.
    pub entries: usize,
    /// Folders within folders: 0 for one folder alone. Never more than [`DEPTH_MAX`].
    pub depth: usize,
    /// Whether to go into one.
    pub enters: &'a dyn Fn(&Way) -> bool,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Listed {
    pub folder: Item,
    pub inside: Inside,
    /// Sorted by their names, and right after each folder what is in it.
    pub entries: Vec<Entry>,
}
/// `deckhand_files::acts::Entry`: a way, the thing there, and of a folder whether all of it is on the list.
pub type Entry = acts::Entry<Way>;
pub enum New {
    Folder(NewFolder),
    File(NewFile),
    /// It says this, whatever is there.
    Link(Words),
}
/// With all of this in it: it is there with the last file, and not before.
pub struct NewFolder {
    /// The same. The user may do everything with it in any case.
    pub mode: u32,
    /// By their ways. The folders between are made with `mode`, too.
    pub files: Vec<(Way, NewFile)>,
}
#[derive(Clone)]
pub struct NewFile {
    pub text: Arc<[u8]>,
    /// As narrowed by the user's own mask.
    pub mode: u32,
}

/// There is a copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copied {
    pub is: Item,
    /// So many of what the item holds were looked at. What comes after them wasn't begun.
    pub reached: usize,
    /// Those of them that aren't in the copy. (All in a folder that isn't is missing, too.)
    pub missing: Vec<(Way, Hitch)>,
    /// Why it went no further.
    pub stopped: Option<Hitch>,
}

/// Something in the Trash. It can be stored: bringing it back can be another core's.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Trashed {
    pub was: Place,
    /// `None`: the system doesn't say where it is now, so only the user can bring it back.
    pub now: Option<InTrash>,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InTrash {
    pub item: Item,
    /// What the Trash of Linux has beside it. It goes with it, if nobody has changed it since.
    pub note: Option<Item>,
}

/// Makes the folders above a place that aren't there, and says which, the outermost first: also if it breaks off. If one of them
/// isn't a folder, or a link that leads nowhere, whatever is to come there fails.
pub fn folders_above(files: &mut dyn Files, place: &Place) -> (Vec<Item>, Result<(), NotDone>) {
    let (mut missing, mut made) = (vec![], vec![]);
    let mut above = place.folder();
    while let Some(folder) = above {
        match files.at(&folder, Last::Followed) {
            Ok(Found { real, is: None }) => missing.push(real),
            Ok(_) => break,
            Err(_) => return (made, Err(Hitch::NoAccess.into())),
        }
        above = folder.folder();
    }
    for at in missing.iter().rev() {
        match files.make(at, &New::Folder(NewFolder { mode: 0o777, files: vec![] })) {
            Ok(item) => made.push(item),
            Err(NotDone { why: Hitch::Taken, left: None }) => {} // somebody else needs it, too
            Err(not) => return (made, Err(not)),
        }
    }
    (made, Ok(()))
}

// ---- the acts, with places

impl<D: Drive, G: Gate> Files for Acts<D, G> {
    fn read(&mut self, from: &Place, most: usize, over: Over) -> Result<Read, Refusal> {
        let refused = |why: &ReadError| Refusal::new(code_of(why), format!("{} can't be read: {why}.", from.name()));
        let whole = Acts::read(self, from.path(), most, over).map_err(|why| refused(&why))?;
        Ok(Read { bytes: whole.bytes, cut: whole.cut, is: Item { at: place(&whole.real, from)?, is: whole.is } })
    }
    fn save(&mut self, save: &Save) -> Saved {
        let instead_of = match &save.instead_of {
            OnDisk::Nothing(_) => None,
            OnDisk::File(file) => Some(file.hash.0),
        };
        let saved = Acts::save(self, save.to.path(), &save.text, instead_of, DOC_BYTES_MAX as usize);
        saved.unwrap_or_else(|| Saved::Untouched(Why::Failed(io::Error::other("This core of Deckhand is ending."))))
    }
    fn at(&mut self, at: &Place, last: Last) -> Result<Found, Refusal> {
        let found = Acts::at(self, at.path(), last == Last::Followed).map_err(|why| refusal(at, why))?;
        Ok(Found { real: place(&found.real, at)?, is: found.is })
    }
    fn list(&mut self, folder: &Place, reach: &Reach<'_>) -> Result<Listed, Refusal> {
        let Reach { entries, depth, enters } = *reach;
        let enters = |way: &Path| (enters)(&Way::new(way).expect("something in the folder"));
        let list = Acts::list(self, folder.path(), &acts::Reach { entries, depth, enters: &enters }).map_err(|why| refusal(folder, why))?;
        let entry = |it: acts::Entry| Entry { way: Way::new(it.way).expect("something in the folder"), is: it.is, inside: it.inside };
        Ok(Listed { folder: Item { at: place(&list.real, folder)?, is: list.is }, inside: list.inside, entries: list.entries.into_iter().map(entry).collect() })
    }

    fn make(&mut self, at: &Place, what: &New) -> Result<Item, NotDone> {
        let made = match what {
            New::Folder(NewFolder { mode, files }) => {
                let files = files.iter().map(|(way, file)| (way.path(), &*file.text, file.mode)).collect();
                Acts::make(self, at.path(), &acts::New::Folder { mode: *mode, files })
            }
            New::File(NewFile { text, mode }) => Acts::make(self, at.path(), &acts::New::File { text, mode: *mode }),
            New::Link(to) => Acts::make(self, at.path(), &acts::New::Link(to.told().as_ref())),
        };
        Ok(Item { at: at.clone(), is: made.map_err(not_done)? })
    }
    fn move_to(&mut self, item: &Item, to: &Place) -> Result<Item, NotDone> {
        let is = Acts::move_to(self, item.at.path(), &item.is, to.path()).map_err(not_done)?;
        Ok(Item { at: to.clone(), is })
    }
    fn copy(&mut self, item: &Item, holds: &[Entry], to: &Place) -> Result<Copied, NotDone> {
        let acts::Copied { is, reached, missing, stopped } = Acts::copy(self, item.at.path(), &item.is, holds, to.path()).map_err(not_done)?;
        let missing = missing.into_iter().map(|(way, why)| (Way::new(way).expect("it came from one"), why)).collect();
        Ok(Copied { is: Item { at: to.clone(), is }, reached, missing, stopped })
    }
    fn trash(&mut self, item: &Item) -> Result<Trashed, NotDone> {
        let trashed = Acts::trash(self, item.at.path(), &item.is).map_err(not_done)?;
        let there = |path: &Path, is| Some(Item { at: place(path, &item.at).ok()?, is });
        let now = trashed.now.and_then(|now| {
            let note = now.note.map(|(path, is)| there(&path, is));
            Some(InTrash { item: there(&now.at, now.is)?, note: note.map_or(Some(None), |note| note.map(Some))? })
        });
        Ok(Trashed { was: item.at.clone(), now })
    }
    fn bring_back(&mut self, trashed: &Trashed) -> Result<Item, NotDone> {
        let Some(InTrash { item, note }) = &trashed.now else { return Err(Hitch::Missing.into()) };
        let now = acts::InTrash { at: item.at.path().into(), is: item.is.clone(), note: note.as_ref().map(|note| (note.at.path().into(), note.is.clone())) };
        let is = Acts::bring_back(self, trashed.was.path(), &now).map_err(not_done)?;
        Ok(Item { at: trashed.was.clone(), is })
    }
    fn remove(&mut self, item: &Item, holds: &[Entry]) -> Result<(), NotDone> {
        Acts::remove(self, item.at.path(), &item.is, holds).map_err(not_done)
    }
}

/// Where something really is, that somebody asked about by this place.
fn place(path: &Path, asked: &Place) -> Result<Place, Refusal> {
    let place = path.to_str().and_then(|path| Place::new(path).ok());
    place.ok_or_else(|| Refusal::new(ErrorCode::NotReadable, format!("{} is in a folder whose name isn't text.", asked.name())))
}
/// (Somebody can have moved it into a folder whose name isn't text. Then this is for the user to read, who finds it.)
fn not_done(not: acts::NotDone) -> NotDone {
    NotDone { why: not.why, left: not.left.and_then(|path| Place::new(&path.to_string_lossy()).ok()) }
}
fn refusal(at: &Place, why: Errno) -> Refusal {
    let name = at.name();
    match why {
        Errno::NOENT => Refusal::new(ErrorCode::NotFound, format!("{name} isn't there.")),
        Errno::NOTDIR => Refusal::new(ErrorCode::WrongKind, format!("{name} isn't a folder.")),
        Errno::CANCELED => Refusal::new(ErrorCode::Cancelled, format!("Looking at {name} was stopped.")),
        why => Refusal::new(ErrorCode::NoAccess, format!("{name} can't be looked at: {why}.")),
    }
}
fn code_of(why: &ReadError) -> ErrorCode {
    match why {
        ReadError::Missing => ErrorCode::NotFound,
        ReadError::Credential => ErrorCode::CredentialsFile,
        ReadError::TooLarge => ErrorCode::TooLarge,
        ReadError::Changed => ErrorCode::Busy,
        ReadError::Link | ReadError::NotAFile => ErrorCode::NotReadable,
        ReadError::NotOurs | ReadError::HardLinked | ReadError::Elsewhere | ReadError::Io(_) => ErrorCode::NoAccess,
    }
}

/// (without the texts: this ends in logs)
impl fmt::Debug for New {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Folder(it) => write!(f, "Folder({} files)", it.files.len()),
            Self::File(it) => write!(f, "File({} bytes)", it.text.len()),
            Self::Link(_) => f.write_str("Link"),
        }
    }
}
