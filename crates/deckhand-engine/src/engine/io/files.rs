//! What a worker has of files and folders: **acts that somebody wants done, never calls of the system.**
//!
//! Each act that changes something names the thing itself ([`Item`]), looks again right before it acts, never replaces what it
//! didn't name, and says what really came of it, also when it broke off in the middle. No rule of a domain is in it: who may,
//! which folder is a project's, what asks the user. A domain looks, decides, and names what it means.
//!
//! | Act | Names | Broken off in the middle |
//! |---|---|---|
//! | [`read`](Files::read), [`chat`](Files::chat) | a place, and how much | nothing is said |
//! | [`read_to_remember`](Files::read_to_remember) | a place, the folder that it has to be right in, and how much | nothing is said |
//! | [`save`](Files::save) | the text that it replaces, or that nothing is there | [`Saved`] |
//! | [`at`](Files::at) | a place | nothing is said |
//! | [`list`](Files::list) | a folder, how many entries, how deep | of each folder: whether all of it is here |
//! | [`page`](Files::page) | a folder, after which name, and how many entries | nothing is said |
//! | [`make`](Files::make) | a place where nothing is | nothing is there, or half of it is `left` |
//! | [`move_to`](Files::move_to) | the item, and a place where nothing is | it is where it was, or `left` |
//! | [`exchange`](Files::exchange) | two items | each is where it was, or both are exchanged; or as `move_to` |
//! | [`copy`](Files::copy) | the item, each thing in it, and a place where nothing is | how far it came, and each thing that wasn't copied and why; or as `make` |
//! | [`trash`](Files::trash) | the item | it is where it was, or `left`: in the Trash with its note |
//! | [`bring_back`](Files::bring_back) | the item in the Trash, and where it was | it is in the Trash, or `left` |
//! | [`remove`](Files::remove) | the item, and each thing in it | it is where it was, or the rest of it is `left` |
//!
//! **An act names no place where the thing isn't.** It looks there once it is done. If the thing isn't there, somebody else was at
//! work in the same moment: [`Hitch::Changed`]. It puts nothing back then, as that could undo what they did, and says what is `left`:
//! [`NotDone::left`] can be the whole thing, or one of theirs. So whoever does anything with it looks first, and it says which one the act
//! was at.
//!
//! **If the core is killed in the middle,** nothing of the user's is lost, or under a name that nobody is shown. What was there
//! before is where it was, or where it was to go, or beside that as `Notes.md.removing-…`. What an act was making is under a name like
//! `.tmp-0123456789abcdef` until it is whole, and can be thrown away: `deckhand_files::tree::is_unfinished`. What a save was about to
//! put back, or to throw away, is in `deckhand_files::save::left_beside`, and is never thrown away unseen.
//!
//! **What none of them can see:**
//! - That somebody changed a file and then gave it back its size and its time, to the nanosecond.
//! - That a program still has a file open which is removed, or saved over. What it writes there from then on is lost.
//! - That one empty folder is there in the place of another, when it is removed.
//! - That somebody looks for the names that only an act knows, and changes what is there right then.
//! - On a disk that can't rename without replacing (some network disks): a file that somebody puts where one is about to go, in the
//!   very moment before it does. It is lost. If the core is killed in that moment, an empty file has the name.
//!
//! **Places are real ones** in all acts that change something but `save`: [`Found::real`]. A folder on the way that has become a
//! link is refused. A `save` follows it, unless it is said which folder it is `within`.
//!
//! **A name that isn't text** is in no [`Place`], so nobody can name such a file by itself: only the folder that it is in. It is
//! moved, copied and trashed with that. A list has it ([`Way`]), so that somebody can show it.
//!
//! The world has them from `deckhand_files::acts`, over the disk that somebody gives it: this machine's in `deckhand-serve`, and
//! in a domain's test, in a temporary folder; or the made-up one (`testing::disk`), which every `Desk` has.

use std::{fmt, io, path::Path, sync::Arc};

use deckhand_files::{
    acts::{self, Acts, Drive, Errno, Gate, Open, ReadError, SavePolicy, Was},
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
    /// All of a file, for whoever remembers its text, or shows it to somebody else: no secret of any kind is read ([`is_secret`](Files::is_secret)).
    /// `within`: the real folder that it has to be right in, and then it is read through no link. All of that is asked of the open file, before
    /// its first byte.
    fn read_to_remember(&mut self, from: &Place, within: Option<&Place>, most: usize) -> Result<Read, Refusal>;
    /// Opens a chat, to read it in parts. Its harness keeps it where [`read`](Files::read) sees nothing. `root` is the real folder of that
    /// harness's chats: nothing outside it is read, nothing through a link at its end, and no sign-in.
    fn chat<'a>(&'a mut self, chat: &Place, root: &Place) -> Result<Box<dyn Chat + 'a>, Refusal>;
    /// Pin all generations from a single directory snapshot. Only the chosen data root may be an alias.
    fn service_logs(&mut self, _data: &Place, _slug: &str) -> Result<Box<dyn ServiceLogs + '_>, Refusal> {
        Err(Refusal::new(ErrorCode::Unsupported, "This worker cannot read service logs."))
    }
    /// `deckhand_files::save`, of what is there now, if that is what is to be replaced. The one way to change a file, and to make
    /// a new one with the permissions that the user gives new files.
    fn save(&mut self, save: &Save) -> Saved;
    /// The same, if this very thing is still there, and not another with the same text.
    fn save_over(&mut self, is: &Thing, save: &Save) -> Saved;
    /// Like [`Files::save`] / [`Files::save_over`], writing the new or replacement temporary file with exact `0o600`
    /// permissions without modifying any existing inode.
    fn save_private(&mut self, is: Option<&Thing>, save: &Save) -> Saved;
    /// What is at a place, and where that really is. Its folders' links are followed. An error if that can't be told.
    fn at(&mut self, place: &Place, last: Last) -> Result<Found, Refusal>;
    /// Whether this user can write there now, following links.
    fn writable(&mut self, place: &Place) -> bool;
    /// Whether a place is a sign-in's, a key's or another secret's by its name, whatever is there. [`read`](Files::read) refuses only
    /// sign-ins: whoever remembers a text that came in another way than by [`read_to_remember`](Files::read_to_remember) asks this first.
    fn is_secret(&self, place: &Place) -> bool;
    /// How secret what is there is by its name alone. What a link leads to has two names, and [`Thing::sign_in`] is only of the second.
    fn class(&self, place: &Place) -> SignIn;
    /// Whether two names in this folder that differ only in their case are one: the disk says so.
    fn ignores_case(&mut self, folder: &Place) -> Result<bool, Refusal>;
    /// Where an item is, with its name as its folder has it: a disk can take several for one, or write a new one in another way.
    fn spelled(&mut self, item: &Item) -> Result<Place, Refusal>;
    /// What is in a folder, and in those in it. An error if the folder itself can't be read, or isn't one.
    fn list(&mut self, folder: &Place, reach: &Reach<'_>) -> Result<Listed, Refusal>;
    /// The first `most` things in one folder that come after this name: for whoever goes through a large one in small steps. The place is
    /// the real one, and an error if there is a link in it by now.
    fn page(&mut self, folder: &Place, after: Option<&Way>, most: usize) -> Result<Page, Refusal>;

    /// Makes this where nothing is, whole or not at all. Its folder has to be there: [`folders_above`]. A text is on the disk when
    /// this returns, as far as the disk can promise that.
    fn make(&mut self, at: &Place, what: &New) -> Result<Item, NotDone> {
        self.make_kept(at, what).map(|(item, _)| item)
    }
    /// The same for whoever lets go of an older copy then. An error beside the item: it is there, and the drive failed to keep it.
    fn make_kept(&mut self, at: &Place, what: &New) -> Result<(Item, Result<(), Hitch>), NotDone>;
    /// Moves it there, where nothing is. Another way to write its own name counts as nothing.
    fn move_to(&mut self, item: &Item, to: &Place) -> Result<Item, NotDone>;
    /// Gives each the other's name, in one step: a kill leaves both where they were, or both exchanged. A disk that can't do that refuses, and
    /// it is never done in two. The first one, where it is now, and then the other.
    fn exchange(&mut self, a: &Item, b: &Item) -> Result<(Item, Item), NotDone>;
    /// Sets exact permissions on folder `item` via its open handle, refusing symlinks, non-folders, and races.
    fn set_mode(&mut self, item: &Item, mode: u32) -> Result<(), NotDone>;
    /// Copies it there, where nothing is. Of a folder it copies the `entries` that [`Files::list`] said were in it, without what the
    /// domain took out of them, and nothing else. Links stay links. What can't be copied is said, and the rest goes on. A cancel or a
    /// full disk ends it, and what was copied by then stays. It gets its name last.
    fn copy(&mut self, what: &Listed, to: &Place) -> Result<Copied, NotDone>;
    /// Waits until the drive has the item, the `entries` that [`Files::list`] said were in it, and its name, as far as that can promise it.
    /// Nobody else waits for a copy or a move: so whoever lets go of the only other copy of something asks for this first.
    fn keep(&mut self, what: &Listed) -> Result<(), NotDone>;
    /// Whether a successful move to this Trash always tells where the item went. This look makes no folders.
    fn promises_restore(&self) -> bool;
    fn trash(&mut self, item: &Item) -> Result<Trashed, NotDone>;
    /// To where it was, if nothing is there now, and it is still that one.
    fn bring_back(&mut self, trashed: &Trashed) -> Result<Item, NotDone>;
    /// For good: the item and exactly the `entries` that [`Files::list`] said were in it. Only for what Deckhand made itself, and for what
    /// it has a copy of that the drive [keeps](Files::keep): all else that is a user's goes into the [`trash`](Files::trash).
    ///
    /// The list has to be whole, with no other disk in it. If anything is more than on it, or was changed since, nothing goes
    /// ([`Hitch::Changed`]). [`Listed::only`] is a file, or an empty folder. What comes into it once it is being removed stays, and `left` says
    /// where. If others take the rest of it away meanwhile, it is removed. It never goes through a link: one in it goes itself, and
    /// what it leads to stays.
    fn remove(&mut self, what: &Listed) -> Result<(), NotDone>;
}

/// The open service log files: 0 is current, 1 and 2 are older. Sizes are fixed at the snapshot.
pub trait ServiceLogs {
    fn file(&self, age: usize) -> Option<&Thing>;
    fn part(&mut self, age: usize, from: u64, most: usize) -> Result<Vec<u8>, Refusal>;
}

/// A chat's file that is open. Whatever has its name by now, it stays this one.
pub trait Chat {
    /// The worker's cancellation flag while the open file borrows its files.
    fn cancelled(&self) -> bool;
    /// Which file it is, and how it is right now.
    fn is(&mut self) -> Result<Thing, Refusal>;
    /// So many bytes from this one on, and fewer only at its end.
    fn part(&mut self, from: u64, most: usize) -> Result<Vec<u8>, Refusal>;
}
/// Some of what is in a folder, in the order of the names.
pub struct Page {
    pub entries: Vec<(Way, Thing)>,
    /// There is more, and it comes after this name.
    pub more: Option<Way>,
}

/// Something at a place, and not another that has its name.
pub type Item = acts::Item<Place>;
pub type NotDone = acts::NotDone<Place>;
pub type Left = acts::Left<Place>;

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
/// Something with all that is in it, as somebody saw it.
pub type Listed = acts::Listed<Place, Way>;
/// A way, the thing there, and of a folder whether all of it is on the list.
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
pub type InTrash = acts::InTrash<Place>;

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
        whole(from, Acts::read(self, from.path(), most, over))
    }
    fn read_to_remember(&mut self, from: &Place, within: Option<&Place>, most: usize) -> Result<Read, Refusal> {
        whole(from, self.drive.read_to_remember(from.path(), within.map(Place::path), most))
    }
    fn chat<'a>(&'a mut self, chat: &Place, root: &Place) -> Result<Box<dyn Chat + 'a>, Refusal> {
        let file = self.drive.chat(chat.path(), root.path()).map_err(|why| unread(chat, &why))?;
        Ok(Box::new(OpenChat { drive: &mut self.drive, gate: &self.gate, file, at: chat.clone() }))
    }
    fn service_logs(&mut self, data: &Place, slug: &str) -> Result<Box<dyn ServiceLogs + '_>, Refusal> {
        let denied = |why| refusal(data, why);
        let (real, chosen) = self.drive.real(data.path()).map_err(denied)?;
        let mut dir = self.drive.open(&real).map_err(denied)?;
        if self.drive.about_open(Open::Folder(&dir)).map_err(denied)?.id != chosen.id {
            return Err(Refusal::new(ErrorCode::Stale, "The data folder moved while opening the log."));
        }
        for name in ["services", slug, "logs"] {
            dir = self.drive.enter(&dir, name.as_ref()).map_err(denied)?;
        }
        let locked = self.drive.share_logs(dir).map_err(|why| match why {
            Errno::AGAIN => Refusal::new(ErrorCode::Busy, "The service log is being written. Try again."),
            _ => denied(why),
        })?;
        let mut files = [None, None, None];
        for (slot, name) in files.iter_mut().zip(["current.log", "current.log.1", "current.log.2"]) {
            let file = match self.drive.file(&locked, name.as_ref()) {
                Err(Errno::NOENT) => continue,
                other => other.map_err(denied)?,
            };
            let is = self.drive.about_open(Open::File(&file)).map_err(denied)?;
            if is.names != 1 {
                return Err(Refusal::new(ErrorCode::NoAccess, "The service log has another name."));
            }
            *slot = Some((is, file));
        }
        // Appends never change a pinned prefix, even when the writer renames or unlinks the file.
        drop(locked);
        Ok(Box::new(OpenLogs { drive: &mut self.drive, gate: &self.gate, files }))
    }
    fn save(&mut self, save: &Save) -> Saved {
        saved(self, None, save, SavePolicy::Keep)
    }
    fn save_over(&mut self, is: &Thing, save: &Save) -> Saved {
        saved(self, Some(is.id), save, SavePolicy::Keep)
    }
    fn save_private(&mut self, is: Option<&Thing>, save: &Save) -> Saved {
        saved(self, is.map(|it| it.id), save, SavePolicy::Private)
    }
    fn at(&mut self, at: &Place, last: Last) -> Result<Found, Refusal> {
        let found = Acts::at(self, at.path(), last == Last::Followed).map_err(|why| refusal(at, why))?;
        Ok(Found { real: place(&found.real, at)?, is: found.is })
    }
    fn writable(&mut self, place: &Place) -> bool {
        self.drive.writable(place.path())
    }
    fn is_secret(&self, place: &Place) -> bool {
        Acts::is_secret(self, place.path())
    }
    fn class(&self, place: &Place) -> SignIn {
        Acts::class(self, place.path())
    }
    fn ignores_case(&mut self, folder: &Place) -> Result<bool, Refusal> {
        Acts::ignores_case(self, folder.path()).map_err(|why| refusal(folder, why))
    }
    fn spelled(&mut self, item: &Item) -> Result<Place, Refusal> {
        place(&Acts::spelled(self, item.at.path(), &item.is).map_err(|why| refusal(&item.at, why))?, &item.at)
    }
    fn list(&mut self, folder: &Place, reach: &Reach<'_>) -> Result<Listed, Refusal> {
        let Reach { entries, depth, enters } = *reach;
        let enters = |way: &Path| (enters)(&Way::new(way).expect("something in the folder"));
        let list = Acts::list(self, folder.path(), &acts::Reach { entries, depth, enters: &enters }).map_err(|why| refusal(folder, why))?;
        let entry = |it: acts::Entry| Entry { way: Way::new(it.way).expect("something in the folder"), is: it.is, inside: it.inside };
        Ok(Listed { item: Item { at: place(&list.item.at, folder)?, is: list.item.is }, inside: list.inside, entries: list.entries.into_iter().map(entry).collect() })
    }
    fn page(&mut self, folder: &Place, after: Option<&Way>, most: usize) -> Result<Page, Refusal> {
        let way = |name: std::ffi::OsString| Way::new(name).expect("something in the folder");
        let (entries, more) = Acts::page(self, folder.path(), after.map(|after| after.path().as_os_str()), most).map_err(|why| refusal(folder, why))?;
        Ok(Page { entries: entries.into_iter().map(|(name, is)| (way(name), is)).collect(), more: more.map(way) })
    }

    fn make_kept(&mut self, at: &Place, what: &New) -> Result<(Item, Result<(), Hitch>), NotDone> {
        let made = match what {
            New::Folder(NewFolder { mode, files }) => {
                let files = files.iter().map(|(way, file)| (way.path(), &*file.text, file.mode)).collect();
                Acts::make_kept(self, at.path(), &acts::New::Folder { mode: *mode, files })
            }
            New::File(NewFile { text, mode }) => Acts::make_kept(self, at.path(), &acts::New::File { text, mode: *mode }),
            New::Link(to) => Acts::make_kept(self, at.path(), &acts::New::Link(to.told().as_ref())),
        };
        let (is, kept) = made.map_err(not_done)?;
        Ok((Item { at: at.clone(), is }, kept))
    }
    fn move_to(&mut self, item: &Item, to: &Place) -> Result<Item, NotDone> {
        let is = Acts::move_to(self, item.at.path(), &item.is, to.path()).map_err(not_done)?;
        Ok(Item { at: to.clone(), is })
    }
    fn exchange(&mut self, a: &Item, b: &Item) -> Result<(Item, Item), NotDone> {
        let (is_a, is_b) = Acts::exchange(self, (a.at.path(), &a.is), (b.at.path(), &b.is)).map_err(not_done)?;
        Ok((Item { at: b.at.clone(), is: is_a }, Item { at: a.at.clone(), is: is_b }))
    }
    fn set_mode(&mut self, item: &Item, mode: u32) -> Result<(), NotDone> {
        Acts::set_mode(self, item.at.path(), &item.is, mode).map_err(not_done)
    }
    fn copy(&mut self, what: &Listed, to: &Place) -> Result<Copied, NotDone> {
        let acts::Copied { is, reached, missing, stopped } = Acts::copy(self, what, to.path()).map_err(not_done)?;
        let missing = missing.into_iter().map(|(way, why)| (Way::new(way).expect("it came from one"), why)).collect();
        Ok(Copied { is: Item { at: to.clone(), is }, reached, missing, stopped })
    }
    fn keep(&mut self, what: &Listed) -> Result<(), NotDone> {
        Acts::keep(self, what).map_err(not_done)
    }
    fn promises_restore(&self) -> bool {
        self.drive.promises_restore()
    }
    fn trash(&mut self, item: &Item) -> Result<Trashed, NotDone> {
        let now = Acts::trash(self, item.at.path(), &item.is).map_err(not_done)?;
        let there = |it: acts::Item| Some(Item { at: place(&it.at, &item.at).ok()?, is: it.is });
        let now = now.and_then(|now| Some(InTrash { item: there(now.item)?, note: now.note.map_or(Some(None), |note| there(note).map(Some))? }));
        Ok(Trashed { was: item.at.clone(), now })
    }
    fn bring_back(&mut self, trashed: &Trashed) -> Result<Item, NotDone> {
        let Some(now) = &trashed.now else { return Err(Hitch::Missing.into()) };
        let is = Acts::bring_back(self, now, trashed.was.path()).map_err(not_done)?;
        Ok(Item { at: trashed.was.clone(), is })
    }
    fn remove(&mut self, what: &Listed) -> Result<(), NotDone> {
        Acts::remove(self, what).map_err(not_done)
    }
}

fn whole(from: &Place, read: Result<acts::Whole, ReadError>) -> Result<Read, Refusal> {
    let whole = read.map_err(|why| unread(from, &why))?;
    Ok(Read { bytes: whole.bytes, cut: whole.cut, is: Item { at: place(&whole.real, from)?, is: whole.is } })
}
struct OpenLogs<'a, D: Drive, G> {
    drive: &'a mut D,
    gate: &'a G,
    files: [Option<(Thing, D::File)>; 3],
}
impl<D: Drive, G: Gate> ServiceLogs for OpenLogs<'_, D, G> {
    fn file(&self, age: usize) -> Option<&Thing> {
        self.files[age].as_ref().map(|(is, _)| is)
    }
    fn part(&mut self, age: usize, from: u64, most: usize) -> Result<Vec<u8>, Refusal> {
        if self.gate.is_stopped() {
            return Err(Refusal::new(ErrorCode::Cancelled, "Reading the service log was cancelled."));
        }
        let (is, file) = self.files[age].as_ref().expect("an open log");
        assert!(from + most as u64 <= is.size);
        self.drive.part(file, from, most).map_err(|why| Refusal::new(code_of(&why), "The service log could not be read."))
    }
}
struct OpenChat<'a, D: Drive, G> {
    gate: &'a G,
    drive: &'a mut D,
    file: D::File,
    at: Place,
}
impl<D: Drive, G: Gate> Chat for OpenChat<'_, D, G> {
    fn cancelled(&self) -> bool {
        self.gate.is_stopped()
    }
    fn is(&mut self) -> Result<Thing, Refusal> {
        self.drive.about_open(Open::File(&self.file)).map_err(|why| refusal(&self.at, why))
    }
    fn part(&mut self, from: u64, most: usize) -> Result<Vec<u8>, Refusal> {
        self.drive.part(&self.file, from, most).map_err(|why| unread(&self.at, &why))
    }
}
fn saved<D: Drive, G: Gate>(files: &mut Acts<D, G>, is: Option<Id>, save: &Save, policy: SavePolicy) -> Saved {
    let instead_of = match &save.instead_of {
        OnDisk::Nothing(_) => None,
        OnDisk::File(file) => Some(Was { hash: file.hash.0, is }),
    };
    let saved = files.save(save.to.path(), &save.text, instead_of, save.within, DOC_BYTES_MAX as usize, policy);
    saved.unwrap_or_else(|| Saved::Untouched(Why::Failed(io::Error::other("This core of Deckhand is ending."))))
}
/// Where something really is, that somebody asked about by this place.
fn place(path: &Path, asked: &Place) -> Result<Place, Refusal> {
    let place = path.to_str().and_then(|path| Place::new(path).ok());
    place.ok_or_else(|| Refusal::new(ErrorCode::NotReadable, format!("{} is in a folder whose name isn't text.", asked.name())))
}
/// (Somebody can have moved it into a folder whose name isn't text. Then this is for the user to read, who finds it.)
fn not_done(not: acts::NotDone) -> NotDone {
    NotDone { why: not.why, left: not.left.and_then(|it| Some(Left { at: Place::new(&it.at.to_string_lossy()).ok()?, id: it.id })) }
}
fn refusal(at: &Place, why: Errno) -> Refusal {
    let name = at.name();
    match why {
        Errno::NOENT => Refusal::new(ErrorCode::NotFound, format!("{name} isn't there.")),
        Errno::NOTDIR => Refusal::new(ErrorCode::WrongKind, format!("{name} isn't a folder.")),
        Errno::CANCELED => Refusal::new(ErrorCode::Cancelled, format!("Looking at {name} was stopped.")),
        // (a Mac keeps the Desktop, Documents, Downloads and other disks for whoever the user allowed)
        Errno::PERM if cfg!(target_os = "macos") => {
            Refusal::new(ErrorCode::NoAccess, format!("macOS doesn't let Deckhand look at {name}. Allow it in System Settings, Privacy & Security, Files and Folders."))
        }
        why => Refusal::new(ErrorCode::NoAccess, format!("{name} can't be looked at: {why}.")),
    }
}
fn unread(file: &Place, why: &ReadError) -> Refusal {
    Refusal::new(code_of(why), format!("{} can't be read: {why}.", file.name()))
}
/// For whoever wanted something new with this name ([`Files::make`]).
pub fn not_made(name: &str, not: &NotDone) -> Refusal {
    let (code, why) = match not.why {
        Hitch::Stopped => (ErrorCode::Cancelled, "it was stopped"),
        Hitch::Taken => (ErrorCode::AlreadyExists, "there is something with that name already"),
        Hitch::Missing | Hitch::NoFolder | Hitch::Changed => (ErrorCode::NotFound, "the folder that it was to be in isn't there any more"),
        Hitch::Full => (ErrorCode::DiskFull, "the disk is full"),
        why => (ErrorCode::NoAccess, &*format!("the system refuses it ({why:?})")),
    };
    let left = not.left.as_ref().map_or(String::new(), |left| format!(" {} is left of it.", left.at.name()));
    Refusal::new(code, format!("{name} can't be made: {why}.{left}"))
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
