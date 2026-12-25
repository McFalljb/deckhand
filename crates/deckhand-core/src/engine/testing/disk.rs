//! A small disk in memory, for whoever tests a domain: a tree with identities, kinds, permissions, times and links, one or
//! more disks in it, room that can run out, a Trash, and somebody else who works on it.
//!
//! It is a [`Drive`], so the acts on it are the ones that the program does: `deckhand_files::acts`. That it does the same as
//! this machine's disk is shown by random steps on both (`proofs::disk`).

use std::{
    cell::RefCell,
    collections::BTreeMap,
    ffi::OsString,
    path::Path,
    rc::Rc,
};

use deckhand_files::acts::Thing;

use crate::engine::io::files::Files;

/// Every copy of it is the same disk.
#[derive(Clone, Default)]
pub struct Disk(Rc<RefCell<Tree>>);

/// What a disk has. A folder that somebody has open is known by its number, as a real one is.
#[derive(Default)]
struct Tree {
    nodes: BTreeMap<u64, Node>,
    /// How much still fits. `None`: anything.
    room: Option<u64>,
    /// As most disks of a Mac do.
    ignores_case: bool,
    /// The Trash says where it put something. If not, only the user can bring it back.
    trash_says: bool,
    /// Goes on with each change.
    now: i64,
    /// How many steps the act that runs has done, and what somebody does once it has done so many.
    steps: usize,
    meanwhile: Vec<(usize, Meanwhile)>,
}
struct Node {
    about: Thing,
    holds: Holds,
}
enum Holds {
    File(Vec<u8>),
    Folder(BTreeMap<OsString, u64>),
    /// A link says it in its `Thing`, and the others hold nothing.
    Nothing,
}
enum Meanwhile {
    /// Somebody else does this.
    Does(Box<dyn FnOnce(&Disk)>),
    /// The core is killed: nothing of the act is done after that, and nobody hears of it.
    Dies,
    /// Its job is cancelled.
    Stops,
}

/// What a test does, and what somebody else does. It is done whatever the permissions say, and what can't be is the test's mistake.
/// The folders above are made.
impl Disk {
    /// A new file, or this text in the one that is there: it stays the same thing.
    pub fn put(&self, _path: &str, _text: impl Into<Vec<u8>>) {
        todo!("sketch")
    }
    /// As most programs save: another file with that name.
    pub fn put_anew(&self, _path: &str, _text: impl Into<Vec<u8>>) {
        todo!("sketch")
    }
    pub fn folder(&self, _path: &str) {
        todo!("sketch")
    }
    pub fn link(&self, _path: &str, _to: &str) {
        todo!("sketch")
    }
    /// A second name of a file.
    pub fn name(&self, _path: &str, _also: &str) {
        todo!("sketch")
    }
    /// A pipe.
    pub fn pipe(&self, _path: &str) {
        todo!("sketch")
    }
    /// Another disk, in this folder.
    pub fn mount(&self, _path: &str) {
        todo!("sketch")
    }
    /// In the place of whatever has that name.
    pub fn rename(&self, _from: &str, _to: &str) {
        todo!("sketch")
    }
    /// With all that is in it.
    pub fn delete(&self, _path: &str) {
        todo!("sketch")
    }
    /// 0 for a folder that can't be read or written.
    pub fn mode(&self, _path: &str, _mode: u32) {
        todo!("sketch")
    }
    /// From now on so many bytes fit, and each name takes one, too.
    pub fn has_room(&self, _bytes: Option<u64>) {
        todo!("sketch")
    }
    pub fn ignores_case(&self) {
        todo!("sketch")
    }
    pub fn trash_says_nothing(&self) {
        todo!("sketch")
    }

    /// Of the next act that changes something: right before its change number `after` (0 is the first), whose last look is done.
    pub fn meanwhile(&self, _after: usize, _does: impl FnOnce(&Self) + 'static) {
        todo!("sketch")
    }
    pub fn stops(&self, _after: usize) {
        todo!("sketch")
    }
    /// `Desk::works` then ends the core as `Ends::Killed` does, and nobody hears of the job.
    pub fn dies(&self, _after: usize) {
        todo!("sketch")
    }

    /// The text of a file, through links.
    pub fn get(&self, _path: &str) -> Option<Vec<u8>> {
        todo!("sketch")
    }
    pub fn thing(&self, _path: &str) -> Option<Thing> {
        todo!("sketch")
    }
    /// All that is in a folder, a line for each: its way, its kind, its permissions, and its text or where it leads.
    pub fn tree(&self, _path: &str) -> Vec<String> {
        todo!("sketch")
    }

    /// What a worker has of it, for a test without a `Desk`.
    pub fn files<T>(&self, _does: impl FnOnce(&mut dyn Files) -> T) -> T {
        todo!("sketch")
    }
}

/// This machine's disk, for a `Work` of a domain's in a temporary folder: the very hands that the program gives its workers.
/// `home` is where the sign-ins and the Trash are looked for.
pub fn real<T>(_home: &Path, _does: impl FnOnce(&mut dyn Files) -> T) -> T {
    todo!("sketch")
}
/// The same, and something happens meanwhile, as in [`Disk::meanwhile`].
pub fn real_meanwhile<T>(_home: &Path, _after: usize, _other: impl FnOnce() + 'static, _does: impl FnOnce(&mut dyn Files) -> T) -> T {
    todo!("sketch")
}
