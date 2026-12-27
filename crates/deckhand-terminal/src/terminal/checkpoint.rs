//! A terminal's picture on the drive, `<run>/v2/screens/<key>`: the beginning of what the next core reads back (`adopt`).
//!
//! **The log is the holder's: its last 1 MiB of the output.** So a picture is needed only before that runs over, or once the terminal
//! has another size than the one it was read in. One that has printed little has no file.
//!
//! **The loop takes it, and a worker does the rest:** it packs it, reads it back once, and puts it in the place of the one before. A full
//! disk leaves that one there. Nobody waits for the drive: after a power cut the programs are gone, and so are their screens.
//!
//! **What it costs.** `snapshot` takes 3 to 15 ms, and 30 at most. So there is one in a turn at most, which then reads no output, and none
//! in the first turn after a key. After one that took *t* its terminal has none for 1,000 *t*, and no other for 50 *t*. In the middle of a
//! sequence of more than 9 MiB there is none: it is tried again after the same rest, and the one before stays.
//!
//! **Whatever the terminal showed is in there.** The file is the user's alone (0600 in 0700), a secret place for Deckhand's own tools
//! (`deckhand_files::credentials`), and goes with its child.
//!
//! One frame of zstd with its checksum, at level 1. In it a line of JSON ([`Head`]), and then the picture as Ghostty's library has it.

use std::{cmp::Reverse, collections::BTreeMap, fmt, time::Duration};

use deckhand_holder_wire::{ChildKey, Instance, Moment, launch::Size};
use deckhand_protocol::{
    command::desk::Done,
    error::{ErrorCode, Refusal},
};
use serde::{Deserialize, Serialize};
use zstd::zstd_safe::CParameter;

use super::{Terminals, adopt, look::Look, marks::Marks, vt::Vt};
use crate::{
    engine::{
        Cx, Outcome, Step, Unasked,
        io::{
            Effect, Outside, Pool, Work,
            files::{Files, Item, Last, Listed},
        },
        on,
    },
    limits::{SCREEN_BYTES_MAX, SCREEN_DUE, SCREEN_REST, SCREENS_WAIT},
    model::{Model, place::Place},
};

/// What a [`Head`] and all behind it mean. A picture with another number isn't read.
const FORMAT: u32 = 1;
const LEVEL: i32 = 1;
/// The name of a file while its terminal is read back: `adopt`.
const TRIED: &str = ".tried";
const PAGE: usize = 256;

/// How a child's terminal stands on the drive.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Kept {
    /// So far its picture goes, and this size it has. Without one: what the next core would begin with.
    pub offset: u64,
    pub size: Size,
    /// The next one isn't taken before that.
    pub from: Moment,
    /// Something of it can be on the drive.
    pub has_file: bool,
    /// Whatever it printed: the next core is not to read what is before `offset`.
    pub is_due: bool,
}
impl Kept {
    /// Of a terminal that is new.
    pub fn nothing(size: Size) -> Self {
        Self { offset: 0, size, from: Moment(0), has_file: false, is_due: false }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Head {
    format: u32,
    pub holder: Instance,
    pub child: ChildKey,
    /// All output before that is in it.
    pub offset: u64,
    pub size: Size,
    /// The line that says how its program ended is in it, too.
    pub has_last_line: bool,
    pub marks: Marks,
}

impl Terminals {
    /// How much it has printed that the drive hasn't.
    fn unkept(&self, child: ChildKey) -> u64 {
        self.read(child) - self.children.get(&child).expect("whoever asks has looked").kept.offset
    }
    /// Those whose picture doesn't do any more, and when each can have another.
    fn due(&self) -> impl Iterator<Item = (Moment, ChildKey)> {
        let rests = self.kept_from.get(&()).copied().unwrap_or(Moment(0));
        let has_room = self.at_drive.is_empty() && !self.is_reading_back() && self.holder().is_some();
        self.children.iter().filter(move |_| has_room).filter_map(move |(key, child)| {
            let is_other = child.kept.size != self.screen(*key)?.vt.size() && self.read(*key) > 0;
            (child.kept.is_due || is_other || self.unkept(*key) >= SCREEN_DUE).then_some((child.kept.from.max(rests), *key))
        })
    }
    pub(super) fn next_picture(&self) -> Option<Moment> {
        self.due().map(|(at, _)| at).min()
    }
    /// Somebody has it in front of them.
    pub(super) fn is_looked_at(&self, child: ChildKey) -> bool {
        self.viewers.iter().any(|(_, it)| self.shown.get(&it.tab()).is_some_and(|shown| shown.child == child))
    }
}

/// Takes the picture that is due now, if there is one: first of whoever printed most. Whether it did, and so the turn is used up.
pub(super) fn goes_on(cx: &mut Cx<'_>) -> bool {
    if cx.model[Terminals].has_key.remove(&()).is_some() {
        return false;
    }
    let (now, its) = (cx.now().mono, &cx.model[Terminals]);
    let Some((_, child)) = its.due().filter(|(at, _)| *at <= now).max_by_key(|(_, child)| its.unkept(*child)) else { return false };
    takes(cx, child);
    true
}
/// This core ends, and its programs go on: what the next one would miss goes to the drive now, whoever is in front first. `Some`: something
/// is on its way there, so ask again once a job has ended, or then at the latest. A file that was set aside gets its name back, too: this is
/// no crash.
pub fn keeps_screens(cx: &mut Cx<'_>) -> Option<Moment> {
    let now = cx.now().mono;
    let by = cx.model[Terminals].leaves_by.get(&()).copied().unwrap_or(now.after(SCREENS_WAIT));
    cx.model[Terminals].leaves_by.insert((), by);
    loop {
        if now.after(cx.took()) >= by || cx.model[Terminals].holder().is_none() {
            return None;
        }
        adopt::ends(cx);
        let its = &cx.model[Terminals];
        // (each once: what fails now fails again)
        let left = its.children.iter().filter(|(key, child)| child.kept.from != NEVER && (child.kept.is_due || its.unkept(**key) >= SCREEN_DUE));
        let next = left.map(|(key, _)| *key).min_by_key(|key| (!its.is_looked_at(*key), Reverse(its.unkept(*key))));
        if let Some(matters) = its.at_drive.get(&()) {
            return (*matters || next.is_some()).then_some(by);
        }
        let next = next?;
        takes(cx, next);
        cx.model[Terminals].children.change(&next).expect("just there").kept.from = NEVER;
    }
}
const NEVER: Moment = Moment(u64::MAX);
fn takes(cx: &mut Cx<'_>, child: ChildKey) {
    let (began, its) = (cx.took(), &cx.model[Terminals]);
    let (holder, vt) = (its.holder().expect("whoever asks has looked"), &its.screen(child).expect("whoever asks has looked").vt);
    let has_last_line = its.children.get(&child).expect("it is there").has_last_line;
    let head = Head { format: FORMAT, holder, child, offset: its.read(child), size: vt.size(), has_last_line, marks: vt.marks().clone() };
    let picture = vt.terminal().snapshot();
    let ended = cx.took();
    let (now, took) = (cx.now().mono.after(ended), ended - began);
    cx.model[Terminals].kept_from.insert((), now.after(50 * took));
    let kept = &mut cx.model[Terminals].children.change(&child).expect("it is there").kept;
    kept.from = now.after((1_000 * took).max(SCREEN_REST));
    if let Ok(bytes) = picture {
        kept.has_file = true;
        begin(cx, vec![], None, Does::Keep(Box::new((head, bytes))));
    }
}

// ---- on the drive

pub(super) fn folder(model: &Model) -> Place {
    model.engine.setup().socket.folder().and_then(|run| run.inside("screens")).expect("the socket is in a folder of ours")
}
/// All that a worker does there, one after the other: `Terminals::at_drive`.
#[derive(PartialEq)]
struct AtDrive {
    folder: Place,
    /// Nobody needs these any more.
    litter: Vec<ChildKey>,
    /// This one was read back, and gets its name again if it was good: `adopt`.
    settles: Option<(ChildKey, bool)>,
    does: Does,
}
#[derive(PartialEq)]
pub(super) enum Does {
    Nothing,
    /// All files go but those of these.
    Sweeps(Vec<ChildKey>),
    Keep(Box<(Head, Vec<u8>)>),
    /// `told`: more than that no picture can have.
    ReadBack {
        child: ChildKey,
        holder: Instance,
        told: u64,
        look: Box<Look>,
    },
}
/// What came of it.
pub(super) enum Made {
    Nothing,
    /// When each file that is left was written.
    Swept(BTreeMap<ChildKey, i64>),
    /// `None`: there is no picture that is any good.
    Back(Option<Box<Back>>),
    /// A core before this one has died over it.
    Tried,
}
pub(super) struct Back {
    pub vt: Vt,
    pub offset: u64,
    pub has_last_line: bool,
}
impl Work for AtDrive {
    type Made = Made;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Made, Refusal> {
        let at = |child: ChildKey, end: &str| self.folder.inside(&format!("{}{end}", child.get())).expect("a name");
        for child in self.litter {
            ["", TRIED].iter().for_each(|end| removes(outside.files(), &at(child, end)));
        }
        if let Some((child, is_good)) = self.settles {
            let tried = item(outside.files(), &at(child, TRIED)).filter(|_| is_good);
            if tried.is_none_or(|tried| outside.files().move_to(&tried, &at(child, "")).is_err()) {
                removes(outside.files(), &at(child, TRIED));
            }
        }
        match self.does {
            Does::Nothing => Ok(Made::Nothing),
            Does::Sweeps(but) => sweeps(outside.files(), &self.folder, &but).map(Made::Swept),
            Does::Keep(it) => {
                let (head, picture) = *it;
                let packed = pack(&head, &picture);
                // (the one before goes only for one that can be read, and one that is too large can't)
                let bad = || Refusal::new(ErrorCode::Internal, "The picture of a terminal can't be read back.");
                read(&packed, head.holder, head.child, head.offset, &Look::of("deckhand", false)).ok_or_else(bad)?;
                outside.puts_own(&at(head.child, ""), &packed)?;
                // (what a core has died over isn't read any more)
                removes(outside.files(), &at(head.child, TRIED));
                Ok(Made::Nothing)
            }
            Does::ReadBack { child, holder, told, look } => {
                let (own, tried) = (at(child, ""), at(child, TRIED));
                let there = item(outside.files(), &own);
                if item(outside.files(), &tried).is_some() {
                    if there.is_none() {
                        return Ok(Made::Tried);
                    }
                    // (the picture was made after that, and nothing before it is read again)
                    removes(outside.files(), &tried);
                }
                let Some(there) = there else {
                    // (on a full disk it is read back all the same)
                    let _ = outside.puts_own(&tried, b"");
                    return Ok(Made::Back(None));
                };
                outside.files().move_to(&there, &tried).map_err(|_| Refusal::new(ErrorCode::NotReadable, "The picture of a terminal can't be set aside."))?;
                let packed = outside.files().read(&tried, SCREEN_BYTES_MAX, deckhand_files::acts::Over::Refuse)?.bytes;
                Ok(Made::Back(read(&packed, holder, child, told, &look).map(Box::new)))
            }
        }
    }
}
fn item(files: &mut dyn Files, at: &Place) -> Option<Item> {
    Some(Item { at: at.clone(), is: files.at(at, Last::Itself).ok()?.is? })
}
/// (What can't be removed goes with the next holder's list.)
fn removes(files: &mut dyn Files, at: &Place) {
    if let Some(item) = item(files, at) {
        let _ = files.remove(&Listed::only(item));
    }
}
fn sweeps(files: &mut dyn Files, folder: &Place, but: &[ChildKey]) -> Result<BTreeMap<ChildKey, i64>, Refusal> {
    let (mut left, mut after) = (BTreeMap::new(), None);
    if files.at(folder, Last::Itself)?.is.is_none() {
        return Ok(left);
    }
    loop {
        let page = files.page(folder, after.as_ref(), PAGE)?;
        for (way, is) in page.entries {
            let whose = way.text().and_then(|name| ChildKey::new(name.strip_suffix(TRIED).unwrap_or(name).parse().ok()?)).filter(|child| but.contains(child));
            match (whose, way.from(folder)) {
                (Some(child), _) => _ = left.insert(child, is.written),
                (None, Some(at)) => _ = files.remove(&Listed::only(Item { at, is })),
                (None, None) => {}
            }
        }
        after = page.more;
        if after.is_none() {
            return Ok(left);
        }
    }
}
pub(super) fn pack(head: &Head, picture: &[u8]) -> Vec<u8> {
    let mut all = serde_json::to_vec(head).expect("a line");
    all.push(b'\n');
    all.extend_from_slice(picture);
    let mut packer = zstd::bulk::Compressor::new(LEVEL).expect("there is memory for it");
    packer.set_parameter(CParameter::ChecksumFlag(true)).expect("the library knows it");
    packer.compress(&all).expect("there is memory for it")
}
/// `None`: it is of another holder or child, of a format that nobody here knows, or changed, or cut, or can't be.
pub(super) fn read(packed: &[u8], holder: Instance, child: ChildKey, told: u64, look: &Look) -> Option<Back> {
    let mut all = zstd::bulk::decompress(packed, SCREEN_BYTES_MAX + HEAD_BYTES_MAX).ok()?;
    let picture = all.split_off(all.iter().position(|byte| *byte == b'\n')? + 1);
    let head: Head = serde_json::from_slice(&all).ok()?;
    let is_it = (head.format, head.holder, head.child) == (FORMAT, holder, child) && head.offset <= told && head.marks.holds();
    let Head { offset, size, has_last_line, marks, .. } = head;
    is_it.then(|| Vt::of(picture, size, marks, look).ok()).flatten().map(|vt| Back { vt, offset, has_last_line })
}
/// 256 marks with four texts each, of which JSON writes a byte as six at most.
const HEAD_BYTES_MAX: usize = 1 << 20;

/// (Without what was on the screen: this ends in logs.)
impl fmt::Debug for AtDrive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { litter, settles, does, .. } = self;
        write!(f, "AtDrive({does:?}, {settles:?} settles, {litter:?} go)")
    }
}
impl fmt::Debug for Does {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Nothing => f.write_str("Nothing"),
            Self::Sweeps(but) => write!(f, "Sweeps(all but {but:?})"),
            Self::Keep(it) => write!(f, "Keep({:?} up to {})", it.0.child, it.0.offset),
            Self::ReadBack { child, .. } => write!(f, "ReadBack({child:?})"),
        }
    }
}

/// Whoever begins it has seen that nothing is there.
pub(super) fn begin(cx: &mut Cx<'_>, litter: Vec<ChildKey>, settles: Option<(ChildKey, bool)>, does: Does) {
    let did = match &does {
        Does::Nothing => Did::Nothing,
        Does::Sweeps(_) => Did::Swept,
        Does::Keep(it) => Did::Kept(it.0.child, it.0.offset, it.0.size),
        Does::ReadBack { child, .. } => Did::ReadBack(*child),
    };
    let matters = settles.is_some() || matches!(does, Does::Keep(_) | Does::ReadBack { .. });
    assert!(cx.model[Terminals].at_drive.insert((), matters).is_none(), "one after the other");
    if let Err(why) = cx.begin(on::work(AtDrive { folder: folder(cx.model), litter, settles, does }), did.clone()) {
        let _ = did.go_on(cx, Err(why));
    }
}
#[derive(Debug, Clone, PartialEq)]
enum Did {
    Nothing,
    Swept,
    Kept(ChildKey, u64, Size),
    ReadBack(ChildKey),
}
impl Unasked for Did {}
impl Step for Did {
    type Came = Made;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Made, Refusal>) -> Outcome<Done> {
        cx.model[Terminals].at_drive.remove(&());
        match (self, came) {
            (Self::Nothing, _) => {}
            (Self::Swept, came) => adopt::swept(cx, if let Ok(Made::Swept(left)) = came { left } else { BTreeMap::new() }),
            (Self::ReadBack(child), came) => adopt::comes(cx, child, came.unwrap_or(Made::Back(None))),
            (Self::Kept(child, offset, size), Ok(_)) => {
                cx.model[Terminals].cant_keep.remove(&());
                if let Some(child) = cx.model[Terminals].children.change(&child) {
                    child.kept = Kept { offset, size, is_due: false, ..child.kept };
                }
            }
            (Self::Kept(..), Err(why)) => {
                if cx.model[Terminals].cant_keep.insert((), ()).is_none() {
                    cx.note(&format!("the screens of terminals can't be kept for the next core: {}", why.code()));
                }
            }
        }
        adopt::begins_next(cx);
        Ok(Done {}.into())
    }
}

#[cfg(test)]
pub(super) mod tests;
