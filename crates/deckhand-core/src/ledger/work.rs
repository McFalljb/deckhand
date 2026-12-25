//! A change of files, as a worker does it. The rules are here and nowhere else:
//!
//! 1. [`prepare`] looks at everything first. If one part isn't as somebody said, nothing has been written. Then it keeps the texts that are
//!    about to be replaced, on the drive.
//! 2. [`act`] does one part after the other. It moves away what is to go, and never deletes it. **It writes down how far it is**
//!    ([`Came`]): before a part, that this one begins, and with it what the one before has put where.
//! 3. [`back`] is the one way back, for whatever broke off, at any point: also for a core that was killed, and for an undo. What somebody has
//!    changed since stays, and is named.
//!
//! **What is ours is written down, and not told by how it looks.** So of each part:
//!
//! | The worker wrote | Then |
//! |---|---|
//! | nothing | It never began. Nobody touches it, whatever is there. |
//! | that it is done | What it put there goes, if it is this very thing with this very content. The same text in another file is somebody else's. |
//! | only that it begins | **Here, and only here, content decides:** exactly what the change was to write goes. At most one part is so. |
//!
//! A line is known by its text in its file, also when the file is another one by now: others write that file, and each of their saves makes
//! it anew. An undo of a change that is done goes by content as well: an editor that made the file anew with the same text took nothing away.

use std::{collections::BTreeMap, fmt, sync::Arc, time::Duration};

use deckhand_files::{
    acts::is_own,
    save::{Saved, Why},
    tree::is_unfinished,
};
use deckhand_protocol::{
    command::files::{DiskHas, DiskHasNothing, OnDisk},
    error::{ErrorCode, Refusal},
    id::ChangeId,
    text::Sha256,
};
use serde::{Deserialize, Serialize};

use super::{
    How, Piece,
    image::{self, Image, Seen, hash, look, read},
    line::{Edited, Stood, edit},
    spot::{Known, Spot},
};
use crate::{
    engine::io::{
        Effect, Outside, Pool, Save, Work,
        files::{Copied, DEPTH_MAX, Files, Found, Hitch, Id, Item, Kind, Last, Listed, New, NewFile, NewFolder, NotDone, Reach, Thing, folders_above},
    },
    limits::{FOLDER_DEPTH_MAX, FOLDER_ENTRIES_MAX, HASHED_FILE_BYTES_MAX, KEPT_TEXT_BYTES_MAX},
    model::place::{Place, Way, Words},
};

/// So often is a file read again that others write in the same moment.
const LINE_TRIES: usize = 5;

/// What a change is to do, for the workers. It is known by its change: so it is compared, and so it is printed.
pub(super) struct Order {
    pub change: ChangeId,
    /// Its own folder in the ledger's.
    pub folder: Place,
    pub todo: Vec<Todo>,
    /// Folders that the change had made which this one undoes. They go, if nothing is in them.
    pub tidies: Vec<Place>,
}
impl PartialEq for Order {
    fn eq(&self, other: &Self) -> bool {
        self.change == other.change
    }
}
impl fmt::Debug for Order {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.change)
    }
}
pub(super) enum Todo {
    Whole {
        at: Place,
        was: Image,
        to: To,
        undoes: Option<Ours>,
    },
    Line {
        at: Place,
        was: Option<Sha256>,
        to: Option<Text>,
        stood: Option<Stood>,
        undoes: Option<Ours>,
    },
    Move {
        from: Place,
        is: Moves,
        to: Place,
    },
    /// Whatever is there is right, so nothing is done with it: the user says so. `known`: what the ledger last knew to be there.
    Right {
        at: Place,
        known: Option<Ours>,
    },
    /// Somebody past Deckhand can have changed what should be there. If they did, that is noted.
    Look {
        at: Place,
        ours: Ours,
    },
}
/// What a change left at a place, and where its text is kept. An undo goes to exactly that place, and so does a look.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Ours {
    Whole(Image, Option<Place>),
    /// This line is there.
    Has(Sha256, Option<Place>),
    HasNot(Sha256),
}
pub(super) enum To {
    Nothing,
    New(New),
    /// What is kept there. It goes from there.
    Kept(Place, Image),
    /// The text that is kept there, and stays there.
    Text(Place, Sha256),
}
pub(super) enum Text {
    New(Arc<[u8]>),
    Kept(Place, Sha256),
}
pub(super) enum Moves {
    /// Exactly as somebody saw it.
    Seen(Thing),
    /// This very thing, whatever became of it.
    Itself(Id, Kind),
}
impl To {
    fn image(&self) -> Image {
        match self {
            Self::Nothing => Image::Nothing,
            Self::New(new) => Image::of_new(new),
            Self::Kept(_, image) => *image,
            Self::Text(_, hash) => Image::File(*hash),
        }
    }
}
impl Todo {
    pub fn places(&self) -> impl Iterator<Item = &Place> {
        let (one, other) = match self {
            Self::Whole { at, .. } | Self::Line { at, .. } | Self::Right { at, .. } | Self::Look { at, .. } => (at, None),
            Self::Move { from, to, .. } => (from, Some(to)),
        };
        [one].into_iter().chain(other)
    }
}

/// All was looked at and kept.
#[derive(Debug, PartialEq)]
pub(super) struct Ready {
    pub pieces: Vec<Piece>,
    /// Which things those are.
    pub known: Known,
    /// What each part moves away.
    items: Vec<Option<Item>>,
}
/// Why it can't begin. Nothing was changed.
#[derive(Debug)]
pub(super) struct NotReady {
    pub why: Refusal,
    /// What was found instead of what a change had left there.
    pub found: Option<Box<Instead>>,
}
#[derive(Debug)]
pub(super) enum Instead {
    /// Something of somebody else's: as a change of theirs. `is_kept`: what is needed to take that back is in the folder of this one.
    Theirs { piece: Piece, is_kept: bool },
    /// All is as the change had left it.
    Ours,
}
impl From<Refusal> for NotReady {
    fn from(why: Refusal) -> Self {
        Self { why, found: None }
    }
}
/// A part that couldn't go back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Left {
    pub part: u32,
    pub why: Words,
    /// Somebody else changed it: only they, or the user, can say what is to be there. Else it is tried again.
    pub theirs: bool,
    /// Where something of it came to be though nobody meant that place: somebody moved a folder in that very moment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub astray: Option<Place>,
}
#[derive(Debug)]
pub(super) enum Did {
    /// What each part has made has this place, as the disk writes it.
    All(Vec<Option<Place>>),
    /// It broke off, and went back but for what is left.
    Broke { why: Refusal, left: Vec<Left> },
}

/// How far a part came. Note `n` in the change's folder says it of the part before `n`, and if that is done, that part `n` begins.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Came {
    /// Nobody knows how far.
    Begun,
    /// What it put there, if anything was to come.
    Done(Option<Box<Put>>),
    /// It broke off, and something is where nobody meant it.
    Astray(Place),
    /// Somebody else was there first, so nothing of it was done.
    Not,
    /// The notes are gone. So nobody knows whether it ever began, and nothing goes that could be somebody's.
    #[serde(skip)]
    Unknown,
}
/// Something that a part put in its place.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Put {
    at: Place,
    id: Id,
    /// Which things are in it, if it is a folder: the digest of their names and ids. (Somebody can put their own file into it, with the very
    /// text that ours had.) Not of one that was only moved: with that goes whatever is in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    holds: Option<Sha256>,
}
impl Put {
    fn new(files: &mut dyn Files, now: &Item) -> Result<Self, Refusal> {
        let holds = if now.is.kind == Kind::Folder { Some(holds(&listed(files, now).map_err(|why| refused(&now.at, &why.into()))?)) } else { None };
        Ok(Self { at: spelled(files, now), id: now.is.id, holds })
    }
}
fn holds(list: &Listed) -> Sha256 {
    let all: Vec<_> = list.entries.iter().map(|entry| (entry.way.text(), entry.is.id)).collect();
    hash(&serde_json::to_vec(&all).expect("it is JSON"))
}

// ---- the jobs
macro_rules! work {
    ($job:ident -> $made:ty, $effect:ident, $seconds:literal, |$it:ident, $files:ident| $does:expr) => {
        impl Work for $job {
            type Made = $made;
            const POOL: Pool = Pool::Files;
            const EFFECT: Effect = Effect::$effect;
            const AT_MOST: Duration = Duration::from_secs($seconds);
            fn work(self, outside: &mut dyn Outside) -> Result<$made, Refusal> {
                let ($it, $files) = (self, outside.files());
                Ok($does)
            }
        }
    };
}
#[derive(Debug, PartialEq)]
pub(super) struct Prepare(pub Arc<Order>);
#[derive(Debug, PartialEq)]
pub(super) struct Act(pub Arc<Order>, pub Arc<Ready>);
/// The way back of this change.
#[derive(PartialEq)]
pub(super) struct Back {
    pub change: ChangeId,
    pub folder: Place,
    /// Of so many parts these, each with its number.
    pub parts: usize,
    pub which: Vec<(u32, Piece)>,
}
/// Folders of the ledger's own that nobody needs any more. Which are gone.
#[derive(Debug, PartialEq)]
pub(super) struct Clear(pub Vec<Place>);
work!(Prepare -> Result<Ready, NotReady>, Writes, 60, |it, files| prepare(files, &it.0));
work!(Act -> Did, Acts, 120, |it, files| act(files, &it.0, &it.1));
// (twice is as good as once)
work!(Back -> Vec<Left>, Writes, 120, |it, files| back(files, &it.folder, it.parts, it.which.iter().map(|(n, piece)| (*n, piece)).collect()));
// (it acts: the drive has to know first that nobody needs them)
impl Work for Clear {
    type Made = Vec<bool>;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = Duration::from_secs(120);
    fn work(self, outside: &mut dyn Outside) -> Result<Vec<bool>, Refusal> {
        let gone = self.0.iter().map(|folder| clear(outside.files(), folder)).collect();
        // (one that was only stopped can go)
        if outside.cancelled() { Err(Refusal::new(ErrorCode::Timeout, "It took too long.")) } else { Ok(gone) }
    }
}
impl fmt::Debug for Back {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Back({})", self.change)
    }
}

/// Where what was there before is in the change's own folder: a text, or the thing that was moved away. All texts are in one folder, so that
/// the drive is asked once for all of them.
pub(super) fn kept_at(folder: &Place, part: u32, piece: &Piece) -> Place {
    let is_thing = matches!(piece, Piece::Whole { how: How::Moved, .. } | Piece::Moved { .. } | Piece::Choice { .. });
    folder.inside(&if is_thing { part.to_string() } else { format!("{TEXTS}/{part}") }).expect("a short name")
}
/// The text that a part left in its place.
pub(super) fn left_at(folder: &Place, part: u32) -> Place {
    folder.inside(&format!("{TEXTS}/{}", left(part))).expect("a short name")
}
fn left(part: u32) -> String {
    format!("{part}.left")
}
fn note_at(folder: &Place, n: usize) -> Place {
    folder.inside(&format!("{NOTE}{n}")).expect("a short name")
}
const TEXTS: &str = "texts";
const NOTE: &str = "came-";
/// A note says no more than one place.
const NOTE_BYTES_MAX: usize = 64 << 10;

/// What is at exactly this place. A link that is there is what is there, and not what it leads to; and through a folder that has become a
/// link it would be another place.
fn exactly(files: &mut dyn Files, at: &Place) -> Result<Seen, Refusal> {
    let seen = look(files, at, Last::Itself)?;
    if seen.at == *at { Ok(seen) } else { Err(changed(at)) }
}
/// The text of a file, a line of which is meant. A file that isn't there has none.
fn lines_of(files: &mut dyn Files, at: &Place) -> Result<Option<Vec<u8>>, Refusal> {
    let found = image::at(files, at, Last::Itself)?;
    match found.is {
        _ if found.real != *at => Err(changed(at)),
        None => Ok(None),
        Some(Thing { kind: Kind::File, .. }) => read(files, at, HASHED_FILE_BYTES_MAX).map(Some),
        Some(_) => Err(changed(at)),
    }
}
fn has(text: &[u8], line: Sha256) -> bool {
    text.split(|byte| *byte == b'\n').any(|its| hash(its) == line)
}
/// What is there instead, if it isn't as a change has left it. (Also behind a link that somebody has put above it: this is only a look.)
pub(super) fn instead(files: &mut dyn Files, at: &Place, ours: &Ours) -> Result<Option<Image>, Refusal> {
    let Seen { image, text, .. } = look(files, at, Last::Itself)?;
    let stands = |line: &Sha256| text.as_ref().is_some_and(|text| has(text, *line));
    let is_same = match ours {
        Ours::Whole(ours, _) => image == *ours,
        Ours::Has(line, _) => stands(line),
        Ours::HasNot(line) => !stands(line),
    };
    Ok((!is_same).then_some(image))
}

// ---- 1. look, and keep
/// What isn't as somebody said, and if a change had left something there, what.
struct Not<'a> {
    why: Refusal,
    of: Option<(Place, &'a Ours)>,
}
impl From<Refusal> for Not<'_> {
    fn from(why: Refusal) -> Self {
        Self { why, of: None }
    }
}
/// By their names in the folder of texts.
type Keeps = Vec<(String, Vec<u8>)>;

fn prepare(files: &mut dyn Files, order: &Order) -> Result<Ready, NotReady> {
    let mut keeps = vec![];
    match looks(files, order, &mut keeps) {
        Ok(ready) => {
            keep_all(files, order, keeps)?;
            Ok(ready)
        }
        Err(Not { why, of: None }) => Err(why.into()),
        // (what can't be told, or not be kept, isn't noted)
        Err(Not { why, of: Some((at, ours)) }) => Err(NotReady { why, found: theirs(files, order, at, ours).ok().map(Box::new) }),
    }
}
/// What stands there instead of what a change had left, as a change of whoever did that. What takes it back is kept.
fn theirs(files: &mut dyn Files, order: &Order, at: Place, ours: &Ours) -> Result<Instead, Refusal> {
    let Some(is) = instead(files, &at, ours)? else { return Ok(Instead::Ours) };
    if files.at(&at, Last::Itself)?.real != at {
        return Err(changed(&at));
    }
    let mut text = |kept: &Place, hash: Sha256| Text::Kept(kept.clone(), hash).read(files, &at).ok();
    let (is_kept, text) = match ours {
        Ours::Whole(Image::Nothing, _) | Ours::HasNot(_) => (true, None),
        Ours::Whole(image, kept) => {
            let text = kept.as_ref().and_then(|kept| text(kept, image.hash()));
            (text.is_some(), text)
        }
        Ours::Has(line, kept) => {
            let text = kept.as_ref().and_then(|kept| text(kept, *line));
            (text.is_some(), text)
        }
    };
    if is_kept {
        keep_all(files, order, text.map(|text| ("0".into(), text)).into_iter().collect())?;
    }
    let line = |was, is| Piece::Line { at: at.clone(), was, is, stood: None, folders: vec![] };
    let piece = match ours {
        Ours::Whole(was, _) => Piece::Whole { at, was: *was, is, how: How::Seen, from: None, folders: vec![] },
        Ours::Has(was, _) => line(Some(*was), None),
        Ours::HasNot(is) => line(None, Some(*is)),
    };
    Ok(Instead::Theirs { piece, is_kept })
}
/// A text that is to be kept has to fit, whether it goes now or with an undo.
fn fits(text: &[u8]) -> Result<(), Refusal> {
    if text.len() > KEPT_TEXT_BYTES_MAX { Err(Refusal::new(ErrorCode::TooLarge, "The file is too large for Deckhand to keep what it says.")) } else { Ok(()) }
}
fn looks<'a>(files: &mut dyn Files, order: &'a Order, keeps: &mut Keeps) -> Result<Ready, Not<'a>> {
    let mut ready = Ready { pieces: vec![], known: Known::default(), items: vec![] };
    // (several lines of one file: each as those before it leave it)
    let mut texts = BTreeMap::new();
    for (n, todo) in order.todo.iter().enumerate() {
        // `keep`: what was there before. `leaves`: what will be there. Without that only what somebody else does there later couldn't be
        // taken back.
        let (piece, item, keep, leaves) = match todo {
            Todo::Whole { at, was, to, undoes } => {
                let is = to.image();
                let is_text = matches!((was, is), (Image::File(_), Image::File(_)));
                let seen = if undoes.is_some() { exactly(files, at) } else { look(files, at, if is_text { Last::Followed } else { Last::Itself }) };
                let Seen { at, is: thing, image, text } = seen?;
                if image != *was {
                    return Err(Not { why: changed(&at), of: undoes.as_ref().map(|ours| (at, ours)) });
                }
                let at = named(files, at, thing.as_ref())?;
                let leaves = match to {
                    To::Nothing | To::New(New::Folder(_) | New::Link(_)) => None,
                    To::New(New::File(file)) => Some(file.text.to_vec()),
                    To::Kept(from, _) | To::Text(from, _) => {
                        let kept = look(files, from, Last::Itself)?;
                        if kept.image != is {
                            return Err(not_kept(&at).into());
                        }
                        kept.text
                    }
                };
                // (somebody else's file can be larger than any that is kept as a text: so an undo moves it away whole)
                let is_large = text.as_ref().is_some_and(|text| fits(text).is_err());
                let how = if is_text && !(is_large && undoes.is_some()) { How::Saved } else { How::Moved };
                if how == How::Saved {
                    text.iter().chain(&leaves).try_for_each(|text| fits(text))?;
                }
                let from = if let To::Kept(from, _) = to { Some(from.clone()) } else { None };
                let folders = missing_above(files, &at)?;
                let item = thing.map(|is| Item { at: at.clone(), is });
                (Piece::Whole { at, was: *was, is, how, from, folders }, item, text.filter(|_| how == How::Saved), leaves)
            }
            Todo::Line { at, was, to, stood, undoes } => {
                let at = if undoes.is_some() { at.clone() } else { image::at(files, at, Last::Followed)?.real };
                if !texts.contains_key(&at) {
                    texts.insert(at.clone(), lines_of(files, &at)?.unwrap_or_default());
                }
                let new = to.as_ref().map(|to| to.read(files, &at)).transpose()?;
                let Some(Edited { text, old }) = edit(&texts[&at], *was, new.as_deref(), *stood) else {
                    return Err(Not { why: changed(&at), of: undoes.as_ref().map(|ours| (at, ours)) });
                };
                if text.len() > HASHED_FILE_BYTES_MAX {
                    return Err(too_large(&at).into());
                }
                let is = image::at(files, &at, Last::Itself)?.is;
                let at = named(files, at, is.as_ref())?;
                let folders = missing_above(files, &at)?;
                texts.insert(at.clone(), text);
                let (keep, stood) = old.unzip();
                keep.iter().chain(&new).try_for_each(|text| fits(text))?;
                (Piece::Line { at, was: *was, is: new.as_deref().map(hash), stood, folders }, None, keep, new)
            }
            Todo::Move { from, is, to } => {
                let (Found { real, is: thing }, there) = (image::at(files, from, Last::Itself)?, image::at(files, to, Last::Itself)?);
                let its = thing.filter(|now| match is {
                    Moves::Seen(was) => was.is_still(now),
                    // (an undo goes to these very places)
                    Moves::Itself(id, kind) => (now.id, now.kind) == (*id, *kind) && (&real, &there.real) == (from, to),
                });
                let Some(thing) = its else { return Err(changed(from).into()) };
                // (another way to write its own name is free)
                if there.is.is_some_and(|there| there.id != thing.id) {
                    return Err(Refusal::new(ErrorCode::AlreadyExists, format!("There is a {} already.", to.name())).into());
                }
                let from = named(files, real, Some(&thing))?;
                let folders = missing_above(files, &there.real)?;
                (Piece::Moved { from: from.clone(), to: there.real, id: thing.id, kind: thing.kind, folders }, Some(Item { at: from, is: thing }), None, None)
            }
            Todo::Right { at, known } => {
                let Seen { at, is, image, text } = exactly(files, at)?;
                text.iter().try_for_each(|text| fits(text))?;
                let mut before = None;
                if let Some(Ours::Whole(was, kept)) = known {
                    // (then that isn't what the user has just looked at)
                    if *was == image {
                        return Err(changed(&at).into());
                    }
                    let keep = kept.as_ref().and_then(|kept| Text::Kept(kept.clone(), was.hash()).read(files, &at).ok());
                    before = (*was == Image::Nothing || keep.is_some()).then_some((*was, keep));
                }
                let (was, keep) = before.unwrap_or((image, None));
                let at = named(files, at, is.as_ref())?;
                (Piece::Whole { at, was, is: image, how: How::Seen, from: None, folders: vec![] }, None, keep, text)
            }
            Todo::Look { at, ours } => return Err(Not { why: changed(at), of: Some((at.clone(), ours)) }),
        };
        keeps.extend(keep.map(|text| (n.to_string(), text)));
        keeps.extend(leaves.filter(|text| fits(text).is_ok()).map(|text| (left(n as u32), text)));
        ready.pieces.push(piece);
        ready.items.push(item);
    }
    ready.pieces.iter().flat_map(Piece::places).try_for_each(|at| ready.known.look(files, at))?;
    are_apart(&ready)?;
    Ok(ready)
}
/// Two parts can turn out to be about one thing: two names of a file, or two that this disk takes for one.
fn are_apart(ready: &Ready) -> Result<(), Refusal> {
    let spots: Vec<Vec<_>> = ready.pieces.iter().map(|piece| piece.places().map(|at| (at, Spot::new(at, &ready.known))).collect()).collect();
    for (n, its) in spots.iter().enumerate() {
        for (other, theirs) in spots[..n].iter().enumerate() {
            let are_lines = matches!((&ready.pieces[n], &ready.pieces[other]), (Piece::Line { at, .. }, Piece::Line { at: there, .. }) if at == there);
            let one = its.iter().find_map(|(at, spot)| theirs.iter().find(|(_, other)| spot.overlaps(other)).map(|(there, _)| (at, there)));
            if let Some((at, there)) = one.filter(|_| !are_lines) {
                return Err(Refusal::new(ErrorCode::Conflict, format!("{} and {} are in one place, so one change can't be about both.", there.name(), at.name())));
            }
        }
    }
    Ok(())
}
/// A place with the name that its folder has for what is there.
fn named(files: &mut dyn Files, at: Place, is: Option<&Thing>) -> Result<Place, Refusal> {
    let (Some(is), Some(folder)) = (is, at.folder()) else { return Ok(at) };
    if files.ignores_case(&folder)? { files.spelled(&Item { at, is: is.clone() }) } else { Ok(at) }
}
/// Its own folder first: so whatever is left of this if the core is killed is in there, and goes with it.
fn keep_all(files: &mut dyn Files, order: &Order, keeps: Keeps) -> Result<(), Refusal> {
    let folder = real(files, &order.folder)?;
    let texts = folder.inside(TEXTS).expect("a short name");
    let mut made = || {
        let (mut new, done) = folders_above(files, &folder);
        done?;
        new.push(files.make(&folder, &New::Folder(NewFolder { mode: 0o700, files: vec![] }))?);
        // (the drive has a folder only once it has its name, too)
        new.into_iter().try_for_each(|new| files.keep(&Listed::only(new)))?;
        if !keeps.is_empty() {
            let file = |(name, text): &(String, Vec<u8>)| (Way::new(name).expect("a short name"), NewFile { text: text.as_slice().into(), mode: 0o600 });
            files.make(&texts, &New::Folder(NewFolder { mode: 0o700, files: keeps.iter().map(file).collect() }))?;
        }
        Ok(())
    };
    made().map_err(|not| refused(&folder, &not))
}
fn real(files: &mut dyn Files, place: &Place) -> Result<Place, Refusal> {
    Ok(files.at(place, Last::Itself)?.real)
}
impl Text {
    fn read(&self, files: &mut dyn Files, of: &Place) -> Result<Vec<u8>, Refusal> {
        match self {
            Self::New(text) => Ok(text.to_vec()),
            Self::Kept(at, is) => read(files, at, KEPT_TEXT_BYTES_MAX).ok().filter(|text| hash(text) == *is).ok_or_else(|| not_kept(of)),
        }
    }
}
/// The folders that aren't there yet, the outermost first.
fn missing_above(files: &mut dyn Files, at: &Place) -> Result<Vec<Place>, Refusal> {
    let mut missing = vec![];
    let mut above = at.folder();
    while let Some(folder) = above {
        match files.at(&folder, Last::Followed)?.is {
            None => above = folder.folder(),
            Some(is) if is.kind == Kind::Folder => break,
            Some(_) => return Err(Refusal::new(ErrorCode::WrongKind, format!("{} isn't a folder.", folder.name()))),
        }
        missing.insert(0, folder);
    }
    Ok(missing)
}

// ---- 2. the work
fn act(files: &mut dyn Files, order: &Order, ready: &Ready) -> Did {
    let mut came = vec![];
    if let Err(why) = acts(files, order, ready, &mut came) {
        return Did::Broke { why, left: goes_back(files, &order.folder, &came, (0..).zip(&ready.pieces).collect()) };
    }
    tidy(files, &order.tidies);
    Did::All(came.into_iter().map(|came| if let Came::Done(Some(put)) = came { Some(put.at) } else { None }).collect())
}
/// `came`: how far each part is that has begun.
fn acts(files: &mut dyn Files, order: &Order, ready: &Ready, came: &mut Vec<Came>) -> Result<(), Refusal> {
    for (n, ((todo, piece), item)) in order.todo.iter().zip(&ready.pieces).zip(&ready.items).enumerate() {
        note(files, &order.folder, came)?;
        match act_one(files, &kept_at(&order.folder, n as u32, piece), todo, piece, item.as_ref()) {
            Ok(put) => came.push(Came::Done(put.map(Box::new))),
            Err(broke) => {
                if broke.came == Came::Not {
                    tidy(files, piece.folders());
                }
                came.push(broke.came);
                // (if the core is killed on the way back, the next one knows as much)
                let _ = note(files, &order.folder, came);
                return Err(broke.why);
            }
        }
    }
    note(files, &order.folder, came)
}
/// How far the last part came, before anything else is done.
fn note(files: &mut dyn Files, folder: &Place, came: &[Came]) -> Result<(), Refusal> {
    let at = real(files, &note_at(folder, came.len()))?;
    let text = serde_json::to_vec(&came.last()).expect("it is JSON");
    files.note(&at, &text).map_err(|not| refused(folder, &not))
}
/// How far each of so many parts came, as the worker wrote it down. The rest never began. An error: it can't be told now.
fn noted(files: &mut dyn Files, folder: &Place, parts: usize) -> Result<Vec<Came>, Refusal> {
    if files.at(folder, Last::Itself)?.is.is_none() {
        return Ok(vec![Came::Unknown; parts]);
    }
    let mut came = vec![];
    for n in 0..=parts {
        let at = note_at(folder, n);
        if files.at(&at, Last::Itself)?.is.is_none() {
            break;
        }
        let last: Option<Came> =
            serde_json::from_slice(&read(files, &at, NOTE_BYTES_MAX)?).map_err(|_| Refusal::new(ErrorCode::NotReadable, "What Deckhand wrote down of this change can't be read."))?;
        let is_over = last.as_ref().is_some_and(|last| !matches!(last, Came::Done(_)));
        came.pop();
        came.extend(last);
        if is_over || n == parts {
            break;
        }
        came.push(Came::Begun);
    }
    Ok(came)
}
/// Why one part isn't done, and how far it came.
struct Broke {
    why: Refusal,
    came: Came,
}
impl From<Refusal> for Broke {
    fn from(why: Refusal) -> Self {
        Self { why, came: Came::Begun }
    }
}
impl Broke {
    fn of(at: &Place, not: NotDone) -> Self {
        // (it wasn't so when everything was looked at)
        let is_theirs = not.left.is_none() && matches!(not.why, Hitch::Changed | Hitch::Missing | Hitch::Taken);
        let why = if is_theirs { changed(at) } else { refused(at, &not) };
        Self { why, came: not.left.map_or(if is_theirs { Came::Not } else { Came::Begun }, Came::Astray) }
    }
    /// (a save says it only of what it hasn't touched)
    fn of_save(why: Refusal) -> Self {
        Self { came: if why.code() == ErrorCode::Stale { Came::Not } else { Came::Begun }, why }
    }
    /// What was there before is in the ledger by now. So it isn't true that nothing was done.
    fn after(self, is_away: bool) -> Self {
        if is_away && self.came == Came::Not { Self { came: Came::Begun, ..self } } else { self }
    }
}
fn act_one(files: &mut dyn Files, kept: &Place, todo: &Todo, piece: &Piece, item: Option<&Item>) -> Result<Option<Put>, Broke> {
    match (todo, piece) {
        (Todo::Whole { to, .. }, Piece::Whole { at, was, how: How::Saved, .. }) => {
            let text = match to {
                To::New(New::File(file)) => file.text.clone(),
                To::Text(from, hash) => Text::Kept(from.clone(), *hash).read(files, at)?.into(),
                To::New(_) | To::Kept(..) | To::Nothing => unreachable!("it is a text for a text"),
            };
            save(files, at, None, text, *was).map(Some).map_err(Broke::of_save)
        }
        (Todo::Whole { to, .. }, Piece::Whole { at, was, .. }) => {
            if let Some(item) = item {
                let kept = real(files, kept)?;
                away(files, item, &kept).map_err(|not| Broke::of(at, not))?;
                // (somebody can have changed what is in a folder in the last moment)
                if look(files, &kept, Last::Itself)?.image != *was {
                    return Err(changed(at).into());
                }
            }
            let puts = |files: &mut dyn Files, new: &New| makes(files, at, new).map(Some);
            let done = match to {
                To::Nothing => Ok(None),
                To::New(new) => puts(files, new),
                To::Text(from, hash) => {
                    let text = Text::Kept(from.clone(), *hash).read(files, at)?;
                    let mode = item.filter(|item| item.is.kind == Kind::File).map_or(0o644, |item| item.is.mode);
                    puts(files, &New::File(NewFile { text: text.into(), mode }))
                }
                To::Kept(from, is) => brings(files, from, *is, at).map(Some),
            };
            done.map_err(|broke| broke.after(item.is_some()))
        }
        (Todo::Line { was, to, stood, .. }, Piece::Line { at, .. }) => {
            let new = to.as_ref().map(|to| to.read(files, at)).transpose()?;
            save_line(files, at, |text| edit(text, *was, new.as_deref(), *stood)).map(|()| None).map_err(Broke::of_save)
        }
        (Todo::Move { .. }, Piece::Moved { to, .. }) => {
            let item = item.expect("it was looked at");
            above(files, to)?;
            moved(files, item, to).map(|now| Some(Put { id: now.is.id, at: now.at, holds: None })).map_err(|not| Broke::of(if not.why == Hitch::Taken { to } else { &item.at }, not))
        }
        _ => unreachable!("each piece is of its part"),
    }
}
/// The folders that a part needs. If one can't be made, nothing of the part itself has begun. (Those that were made are its `folders`.)
fn above(files: &mut dyn Files, at: &Place) -> Result<(), Broke> {
    folders_above(files, at).1.map_err(|not| Broke { why: refused(at, &not), came: Came::Not })
}
fn makes(files: &mut dyn Files, at: &Place, new: &New) -> Result<Put, Broke> {
    above(files, at)?;
    let made = files.make(at, new).map_err(|not| Broke::of(at, not))?;
    Ok(Put::new(files, &made)?)
}
/// What is kept goes to its place, if it is still what the row says: before that, and once it is there. (In between somebody can have had
/// their hands on it. Then it is theirs, and in that place.)
fn brings(files: &mut dyn Files, from: &Place, is: Image, to: &Place) -> Result<Put, Broke> {
    if look(files, from, Last::Itself)?.image != is {
        return Err(Broke { why: not_kept(to), came: Came::Not });
    }
    above(files, to)?;
    let now = bring(files, from, to).map_err(|not| Broke::of(to, not))?;
    let put = Put::new(files, &now)?;
    if exactly(files, to).is_ok_and(|seen| seen.image == is) { Ok(put) } else { Err(Broke { why: changed(to), came: Came::Done(Some(Box::new(put))) }) }
}
/// Where the disk has it, in its own words. If it doesn't say, as it was asked for.
fn spelled(files: &mut dyn Files, item: &Item) -> Place {
    named(files, item.at.clone(), Some(&item.is)).unwrap_or_else(|_| item.at.clone())
}
/// Others write that file, too. So what they just wrote is read again.
fn save_line(files: &mut dyn Files, at: &Place, edit: impl Fn(&[u8]) -> Option<Edited>) -> Result<(), Refusal> {
    let mut last = changed(at);
    for _ in 0..LINE_TRIES {
        let was = lines_of(files, at)?;
        let edited = edit(was.as_deref().unwrap_or_default()).ok_or_else(|| changed(at))?;
        if edited.text.len() > HASHED_FILE_BYTES_MAX {
            return Err(too_large(at));
        }
        folders_above(files, at).1.map_err(|not| refused(at, &not))?;
        match save(files, at, None, edited.text.into(), was.map_or(Image::Nothing, |was| Image::of_text(&was))) {
            Err(why) if why.code() == ErrorCode::Stale => last = why,
            done => return done.map(drop),
        }
    }
    Err(last)
}
/// `over`: only of this very file.
fn save(files: &mut dyn Files, at: &Place, over: Option<&Thing>, text: Arc<[u8]>, was: Image) -> Result<Put, Refusal> {
    let instead_of = match was {
        Image::File(hash) => OnDisk::File(DiskHas { hash }),
        _ => OnDisk::Nothing(DiskHasNothing {}),
    };
    let name = at.name();
    let refused = |code, why: String| Err(Refusal::new(code, why));
    let save = Save { to: at.clone(), text, instead_of };
    let saved = if let Some(is) = over { files.save_over(is, &save) } else { files.save(&save) };
    match saved {
        // (what it says now can be lost with the power on a disk that promises nothing. What it said before is kept.)
        Saved::Saved(stamp) | Saved::NotKept(stamp, _) => {
            // (if somebody was there since, it is a number that nothing has with that birthday)
            let its = files.at(at, Last::Itself).ok().and_then(|found| found.is).map(|is| is.id).filter(|id| (id.dev, id.ino) == (stamp.dev, stamp.ino));
            Ok(Put { at: at.clone(), id: its.unwrap_or(Id { dev: stamp.dev, ino: stamp.ino, born: i64::MIN }), holds: None })
        }
        Saved::Untouched(Why::Changed) => Err(changed(at)),
        Saved::Untouched(Why::ReadOnly) => refused(ErrorCode::NoAccess, format!("{name} is read-only.")),
        Saved::Untouched(Why::TooLarge) => refused(ErrorCode::TooLarge, format!("{name} would be too large.")),
        Saved::Untouched(Why::Failed(why)) if matches!(why.kind(), std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded) => refused(ErrorCode::DiskFull, "The disk is full.".into()),
        Saved::Untouched(Why::Failed(why)) => refused(ErrorCode::NoAccess, format!("{name} can't be written: {why}.")),
        Saved::KeptBeside(beside, _) => {
            let beside = beside.file_name().unwrap_or_default().to_string_lossy();
            refused(ErrorCode::Conflict, format!("Somebody saved {name} in the same moment. Another version of it is beside it, as {beside}."))
        }
    }
}

// ---- 3. back
/// Whatever became of the change, what it did to these goes back to what was there before, from the last part to the first. What doesn't.
fn back(files: &mut dyn Files, folder: &Place, parts: usize, which: Vec<(u32, &Piece)>) -> Vec<Left> {
    match noted(files, folder, parts) {
        Ok(came) => goes_back(files, folder, &came, which),
        Err(why) => which.into_iter().map(|(part, _)| Left { part, why: Words::new(why.message()), theirs: false, astray: None }).collect(),
    }
}
fn goes_back(files: &mut dyn Files, folder: &Place, came: &[Came], which: Vec<(u32, &Piece)>) -> Vec<Left> {
    let mut left = vec![];
    for (part, piece) in which.into_iter().rev() {
        let Some(came) = came.get(part as usize).filter(|came| **came != Came::Not) else { continue };
        match back_one(files, &kept_at(folder, part, piece), piece, came) {
            Ok(()) => tidy(files, piece.folders()),
            Err(NotBack { why, theirs, astray }) => left.push(Left { part, why: Words::new(why.message()), theirs, astray }),
        }
    }
    left.reverse();
    left
}
struct NotBack {
    why: Refusal,
    theirs: bool,
    astray: Option<Place>,
}
impl From<Refusal> for NotBack {
    fn from(why: Refusal) -> Self {
        Self { theirs: why.code() == ErrorCode::Stale, why, astray: None }
    }
}
impl NotBack {
    /// `at`: where it was to go, or from where.
    fn of(at: &Place, not: NotDone) -> Self {
        // (somebody was faster. If the thing is only gone, the next try says what there is instead)
        let theirs = not.left.is_none() && matches!(not.why, Hitch::Changed | Hitch::Taken);
        Self { why: if theirs { changed(at) } else { refused(at, &not) }, theirs, astray: not.left }
    }
}
fn back_one(files: &mut dyn Files, kept: &Place, piece: &Piece, came: &Came) -> Result<(), NotBack> {
    let theirs = |at: &Place| Err(changed(at).into());
    let mut astray = if let Came::Astray(at) = came { Some(at).filter(|at| **at != real(files, kept).unwrap_or_else(|_| kept.clone())) } else { None };
    // (it never got its name, and nobody else knows that one. If it can't go now, it is like what a kill in that moment leaves)
    if let Some(unfinished) = astray.take_if(|at| is_unfinished(at.name().as_ref()))
        && let Ok(list) = files.list(unfinished, &Reach { entries: usize::MAX, depth: DEPTH_MAX, enters: &|_| true })
    {
        let _ = files.remove(&list);
    }
    match piece {
        Piece::Whole { at, was, is, how, from, .. } => {
            // (nothing of ours is in the right place then)
            if let Some(strange) = astray {
                let there = look(files, strange, Last::Itself)?;
                match there.is {
                    None => {}
                    Some(ours) if there.image == *is => put_off(files, &Item { at: there.at, is: ours }, *is, from.as_ref(), came)?,
                    Some(_) => return Err(NotBack { why: changed(strange), theirs: true, astray: Some(strange.clone()) }),
                }
            }
            let now = exactly(files, at)?;
            if now.image == *was {
                return Ok(());
            }
            let is_ours = now.image == *is
                && match came {
                    Came::Done(put) => put.as_ref().map(|put| put.id) == now.is.as_ref().map(|is| is.id),
                    Came::Begun => true,
                    Came::Astray(_) | Came::Not | Came::Unknown => false,
                };
            if *how == How::Saved {
                let Some(ours) = now.is.filter(|_| is_ours) else { return theirs(at) };
                let text = Text::Kept(kept.clone(), was.hash()).read(files, at).map_err(|why| NotBack { why, theirs: true, astray: None })?;
                return Ok(save(files, at, Some(&ours), text.into(), *is).map(drop)?);
            }
            // (nothing is there: it was moved away, and what was to come hadn't come yet)
            let is_free = now.image == Image::Nothing && *came != Came::Unknown;
            if !is_ours && !is_free {
                return theirs(at);
            }
            // (whatever was in that place goes back there, also if somebody changed it in the very last moment)
            if *was != Image::Nothing && files.at(kept, Last::Itself)?.is.is_none() {
                return Err(NotBack { why: not_kept(at), theirs: true, astray: None });
            }
            if let Some(ours) = now.is {
                put_off(files, &Item { at: now.at, is: ours }, *is, from.as_ref(), came)?;
            }
            if *was == Image::Nothing {
                return Ok(());
            }
            above(files, at).map_err(|broke| broke.why)?;
            bring(files, kept, at).map(drop).map_err(|not| NotBack::of(at, not))
        }
        Piece::Line { at, was, is, stood, .. } => {
            let text = lines_of(files, at)?.unwrap_or_default();
            let stands = |line: Option<Sha256>| line.is_some_and(|line| has(&text, line));
            // (it is as before: the old line stands there, or there was none and the new one doesn't)
            if stands(*was) || was.is_none() && !stands(*is) {
                return Ok(());
            }
            if *came == Came::Unknown {
                return theirs(at);
            }
            let old = was.map(|was| Text::Kept(kept.clone(), was).read(files, at)).transpose().map_err(|why| NotBack { why, theirs: true, astray: None })?;
            if edit(&text, *is, old.as_deref(), *stood).is_none() {
                return theirs(at);
            }
            Ok(save_line(files, at, |text| edit(text, *is, old.as_deref(), *stood))?)
        }
        Piece::Moved { from, to, id, kind, .. } => {
            let mut its = |at: &Place| files.at(at, Last::Itself).map(|found| found.is.filter(|is| (is.id, is.kind) == (*id, *kind)).map(|is| Item { at: found.real, is }));
            let mut now = astray.map(&mut its).transpose()?.flatten();
            if now.is_none() {
                now = its(to)?;
            }
            match now {
                Some(item) => {
                    above(files, from).map_err(|broke| broke.why)?;
                    moved(files, &item, from).map(drop).map_err(|not| NotBack::of(if not.why == Hitch::Taken { from } else { &item.at }, not))
                }
                None if its(from)?.is_some() => Ok(()),
                None => theirs(to),
            }
        }
        Piece::Choice { .. } => unreachable!("no worker has a choice in the store"),
    }
}

// ---- things that move
/// To a place where nothing is. If it isn't there then, it says where something is that nobody meant: somebody moved the folder in the last
/// moment, or put something else in its place.
fn moved(files: &mut dyn Files, item: &Item, to: &Place) -> Result<Item, NotDone> {
    let now = files.move_to(item, to).map_err(|not| NotDone { left: not.left.map(|at| real(files, &at).unwrap_or(at)), ..not })?;
    // (the change is done soon, and that is on the drive)
    let _ = files.keep(&Listed::only(now.clone()));
    Ok(Item { at: spelled(files, &now), is: now.is })
}
fn listed(files: &mut dyn Files, item: &Item) -> Result<Listed, Hitch> {
    if item.is.kind != Kind::Folder {
        return Ok(Listed::only(item.clone()));
    }
    let list = files.list(&item.at, &Reach { entries: FOLDER_ENTRIES_MAX, depth: FOLDER_DEPTH_MAX, enters: &|_| true }).map_err(|_| Hitch::NoAccess)?;
    if list.item.is.id == item.is.id { Ok(list) } else { Err(Hitch::Changed) }
}
/// All of it, or nothing. What was copied, and the copy: whoever lets go of the first can, for the drive has the other.
fn copied(files: &mut dyn Files, item: &Item, to: &Place) -> Result<(Listed, Item), NotDone> {
    let list = listed(files, item)?;
    let Copied { is, missing, stopped, .. } = files.copy(&list, to)?;
    let copy = listed(files, &is)?;
    let done = stopped.or(missing.first().map(|(_, why)| *why)).map_or(Ok(()), |why| Err(why.into()));
    match done.and_then(|()| files.keep(&copy)) {
        Ok(()) => Ok((list, is)),
        Err(mut not) => {
            if files.remove(&copy).is_err() {
                not.left = Some(is.at);
            }
            Err(not)
        }
    }
}
/// Into the ledger's keeping. From another disk only a copy gets there, and then exactly what was copied goes. (The Trash of a Linux desktop
/// takes nothing from there.)
fn away(files: &mut dyn Files, item: &Item, kept: &Place) -> Result<(), NotDone> {
    match moved(files, item, kept) {
        Err(NotDone { why: Hitch::OtherDisk, left: None }) if !item.is.is_mount => {
            let (list, _) = copied(files, item, kept)?;
            files.remove(&list)
        }
        done => done.map(drop),
    }
}
/// Out of it, to where nothing is, in a folder that is there. The copy that another disk gets leaves it there.
fn bring(files: &mut dyn Files, kept: &Place, to: &Place) -> Result<Item, NotDone> {
    let Ok(Found { real, is: Some(is) }) = files.at(kept, Last::Itself) else { return Err(Hitch::NoAccess.into()) };
    let item = Item { at: real, is };
    match moved(files, &item, to) {
        Err(NotDone { why: Hitch::OtherDisk, left: None }) => copied(files, &item, to).map(|(_, copy)| copy),
        done => done,
    }
}
/// What the change itself has put somewhere goes back to where it came `from`. Something new goes for good, and so does a copy.
fn put_off(files: &mut dyn Files, ours: &Item, is: Image, from: Option<&Place>, came: &Came) -> Result<(), NotBack> {
    let not = |not: NotDone| NotBack::of(&ours.at, not);
    // (the list first: what somebody changes before the look shows there, and what they change after it when it is removed)
    let list = listed(files, ours).map_err(|why| not(why.into()))?;
    if let Came::Done(Some(put)) = came
        && put.holds.is_some_and(|ours| ours != holds(&list))
    {
        return Err(changed(&ours.at).into());
    }
    if let Some(from) = from {
        let from = real(files, from)?;
        match moved(files, ours, &from) {
            Err(NotDone { why: Hitch::Taken | Hitch::OtherDisk | Hitch::NoFolder, left: None }) => {}
            Err(why) => return Err(not(why)),
            Ok(now) if listed(files, &now).is_ok_and(|now| holds(&now) == holds(&list)) && look(files, &from, Last::Itself).is_ok_and(|now| now.image == is) => return Ok(()),
            // (somebody was at it in the last moment. So it is theirs, and goes back to where they had it)
            Ok(now) => {
                let astray = moved(files, &now, &ours.at).err().map(|_| now.at);
                return Err(NotBack { why: changed(&ours.at), theirs: true, astray });
            }
        }
    }
    if look(files, &ours.at, Last::Itself)?.image != is {
        return Err(changed(&ours.at).into());
    }
    files.remove(&list).map_err(not)
}
/// Folders that were made for something that is gone again, from the innermost on. One with anything in it stays.
fn tidy(files: &mut dyn Files, folders: &[Place]) {
    for folder in folders.iter().rev() {
        let empty = files.list(folder, &Reach { entries: 1, depth: 0, enters: &|_| false }).ok().filter(|list| list.entries.is_empty() && list.item.at == *folder);
        if let Some(empty) = empty {
            let _ = files.remove(&empty);
        }
    }
}
/// Whether a folder of the ledger's own is gone. **Only what this change itself can have made goes:** its folder, and that with the ending
/// which it gets while it is being removed, if the core was killed then. What a link leads to never does, whoever has put it there.
fn clear(files: &mut dyn Files, folder: &Place) -> bool {
    let all = folder.folder().expect("it is in the ledger's own");
    let all = match files.at(&all, Last::Itself) {
        Ok(Found { is: None, .. }) => return true,
        Ok(Found { real, is: Some(is) }) if is.kind == Kind::Folder => Item { at: real, is },
        _ => return false,
    };
    let is_same = |list: &Listed, item: &Item| list.item.at == item.at && list.item.is.id == item.is.id;
    let Some(list) = files.list(&all.at, &Reach { entries: usize::MAX, depth: 0, enters: &|_| false }).ok().filter(|list| is_same(list, &all)) else { return false };
    let is_its = |name: &str| name == folder.name() || name.strip_prefix(folder.name()).is_some_and(|rest| rest.len() == REMOVING_BYTES && is_own(name.as_ref()));
    let its = list.entries.iter().filter(|entry| entry.is.kind == Kind::Folder && entry.way.text().is_some_and(is_its));
    let its: Vec<_> = its.filter_map(|entry| Some(Item { at: entry.way.from(&all.at)?, is: entry.is.clone() })).collect();
    its.iter().all(|item| {
        let list = files.list(&item.at, &Reach { entries: usize::MAX, depth: DEPTH_MAX, enters: &|_| true });
        list.is_ok_and(|list| is_same(&list, item) && files.remove(&list).is_ok())
    })
}
/// `.removing-` and a number: `deckhand_files::acts::is_own`.
const REMOVING_BYTES: usize = 10 + 16;

// ---- what somebody is told
pub(super) fn changed(at: &Place) -> Refusal {
    Refusal::new(ErrorCode::Stale, format!("Somebody has changed {} since.", at.name()))
}
fn not_kept(at: &Place) -> Refusal {
    Refusal::new(ErrorCode::Gone, format!("What {} was before isn't kept any more.", at.name()))
}
fn too_large(at: &Place) -> Refusal {
    Refusal::new(ErrorCode::TooLarge, format!("{} would be too large for Deckhand to read it again.", at.name()))
}
fn refused(at: &Place, not: &NotDone) -> Refusal {
    let name = at.name();
    let (code, why) = match not.why {
        Hitch::Changed | Hitch::Missing | Hitch::NotEmpty => return changed(at),
        Hitch::Taken => (ErrorCode::AlreadyExists, format!("There is something at {name} already.")),
        Hitch::NoFolder => (ErrorCode::NotFound, format!("The folder for {name} isn't there.")),
        Hitch::IntoItself => (ErrorCode::WrongKind, format!("{name} can't go into itself.")),
        Hitch::OtherDisk => (ErrorCode::NoAccess, format!("{name} is on another disk.")),
        Hitch::Unlisted => (ErrorCode::TooLarge, format!("There is more in {name} than Deckhand can keep.")),
        Hitch::Refused => (ErrorCode::CredentialsFile, format!("Deckhand leaves {name} alone.")),
        Hitch::NoAccess => (ErrorCode::NoAccess, format!("{name} can't be changed.")),
        Hitch::Full => (ErrorCode::DiskFull, "The disk is full.".into()),
        Hitch::Stopped => (ErrorCode::Interrupted, format!("Changing {name} was stopped.")),
        Hitch::Failed(why) => (ErrorCode::NoAccess, format!("{name} can't be changed: {why}.")),
    };
    Refusal::new(code, why)
}
