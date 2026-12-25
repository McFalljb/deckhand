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
//! | [`copy`](Files::copy) | the item, each thing in it, and a place where nothing is | how far it came, and each thing that wasn't copied and why |
//! | [`trash`](Files::trash) | the item | it is where it was, or that says where |
//! | [`bring_back`](Files::bring_back) | the item in the Trash, and where it was | it is in the Trash, or that says where |
//! | [`remove`](Files::remove) | the item, and whether it may hold anything | it has another name, and that says which |
//!
//! **Places are real ones** in all acts that change something but `save`: [`Found::real`]. A folder on the way that has become a
//! link is refused.
//!
//! The world has them from `deckhand_files::acts`, over the disk that somebody gives it: this machine's in `deckhand-serve`, and
//! in a domain's test, in a temporary folder; or the made-up one (`testing::disk`), which every `Desk` has.

use std::{fmt, sync::Arc};

pub use deckhand_files::{
    acts::{Hitch, Id, Kind, Over, SignIn, Thing},
    save::Saved,
};
use deckhand_protocol::error::Refusal;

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

    /// Makes this where nothing is, whole or not at all. Its folder has to be there: [`folders_above`].
    fn make(&mut self, at: &Place, what: &New) -> Result<Item, NotDone>;
    /// Moves it there, where nothing is. Another way to write its own name counts as nothing.
    fn move_to(&mut self, item: &Item, to: &Place) -> Result<Item, NotDone>;
    /// Copies it there, where nothing is. Of a folder it copies `holds`, what [`Files::list`] said was in it, without what the
    /// domain took out of that, and nothing else. Links stay links. What can't be copied is said, and the rest goes on.
    fn copy(&mut self, item: &Item, holds: &[Entry], to: &Place) -> Copied;
    fn trash(&mut self, item: &Item) -> Result<Trashed, NotDone>;
    /// To where it was, if nothing is there now, and it is still that one.
    fn bring_back(&mut self, trashed: &Trashed) -> Result<Item, NotDone>;
    /// For good. Only for what Deckhand made itself: all that is a user's goes into the Trash.
    fn remove(&mut self, item: &Item, holding: Holding) -> Result<(), NotDone>;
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
    /// Folders within folders: 0 for one folder alone.
    pub depth: usize,
    /// Whether to go into one.
    pub enters: &'a dyn Fn(&Way) -> bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub folder: Item,
    pub inside: Inside,
    /// Sorted by their names, and right after each folder what is in it.
    pub entries: Vec<Entry>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub way: Way,
    pub is: Thing,
    /// Of a folder.
    pub inside: Option<Inside>,
}
/// Whether all that is in a folder is on a list. **Only of `All` does a name that isn't there mean that nothing has it.**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inside {
    All,
    /// There was more than the list may hold.
    More,
    /// Nobody looked: `Reach` says no.
    Passed,
    Unreadable,
}

pub enum New {
    Folder(NewFolder),
    File(NewFile),
    /// It says this, whatever is there.
    Link(Words),
}
/// With all of this in it: it is there with the last file, and not before.
pub struct NewFolder {
    pub mode: u32,
    /// By their ways. The folders between are made with `mode`, too.
    pub files: Vec<(Way, NewFile)>,
}
#[derive(Clone)]
pub struct NewFile {
    pub text: Arc<[u8]>,
    /// Exactly these permissions.
    pub mode: u32,
}

/// What came of a copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copied {
    /// The copy, as far as it came. `None`: nothing is there.
    pub is: Option<Item>,
    /// So many of what the item holds were looked at. What comes after them wasn't begun.
    pub reached: usize,
    /// Those of them that aren't in the copy. (All in a folder that isn't is missing, too.)
    pub missing: Vec<(Way, Hitch)>,
    /// Why it went no further.
    pub stopped: Option<Hitch>,
}

/// Something in the Trash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trashed {
    pub was: Place,
    /// `None`: the system doesn't say where it is now, so only the user can bring it back.
    pub now: Option<InTrash>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InTrash {
    pub item: Item,
    /// What the Trash of Linux has beside it. It goes with it.
    pub note: Option<Item>,
}

/// What a folder that is removed may hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holding {
    Nothing,
    Anything,
}

/// Makes the folders above a place that aren't there, and says which, the outermost first. If it breaks off, too.
pub fn folders_above(_files: &mut dyn Files, _place: &Place) -> (Vec<Item>, Result<(), NotDone>) {
    todo!("sketch")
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
