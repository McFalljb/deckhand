//! A change of files, as a worker does it. The rules are here and nowhere else:
//!
//! 1. [`prepare`] looks at everything first. If one part isn't as somebody said, nothing has been written. Then it keeps the texts that are
//!    about to be replaced, on the drive.
//! 2. [`act`] does one part after the other. It moves away what is to go, and never deletes it.
//! 3. [`back`] is the one way back, for whatever broke off, at any point: also for a core that was killed, and for an undo. It goes only
//!    by what is there now. What is exactly what the change wrote goes back. What somebody has changed since stays, and is named.

use std::{collections::BTreeMap, fmt, sync::Arc, time::Duration};

use deckhand_files::save::{Saved, Why};
use deckhand_protocol::{
    command::files::{DiskHas, DiskHasNothing, OnDisk},
    error::{ErrorCode, Refusal},
    id::ChangeId,
    text::Sha256,
};
use serde::{Deserialize, Serialize};

use super::{
    Piece,
    image::{self, Image, Seen, hash, look, read},
    line::{Edited, Stood, edit},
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
    },
    Line {
        at: Place,
        was: Option<Sha256>,
        to: Option<Text>,
        stood: Option<Stood>,
    },
    Move {
        from: Place,
        is: Moves,
        to: Place,
    },
    /// Whatever is there is right, so nothing is done with it. `was`: the last text that is known, and where that is kept.
    Right {
        at: Place,
        was: Option<(Place, Sha256)>,
    },
}
pub(super) enum To {
    Nothing,
    New(New),
    /// What is kept there. It goes from there, if that isn't only a text in the place of another.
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
            Self::Whole { at, .. } | Self::Line { at, .. } | Self::Right { at, .. } => (at, None),
            Self::Move { from, to, .. } => (from, Some(to)),
        };
        [one].into_iter().chain(other)
    }
}

/// All was looked at and kept.
#[derive(Debug, PartialEq)]
pub(super) struct Ready {
    pub pieces: Vec<Piece>,
    /// What each part moves away.
    items: Vec<Option<Item>>,
}
/// Why it can't begin. Nothing was changed.
#[derive(Debug)]
pub(super) struct NotReady {
    pub why: Refusal,
    /// Which part isn't as it was said to be, and what is there.
    pub differs: Option<(u32, Image)>,
}
impl From<Refusal> for NotReady {
    fn from(why: Refusal) -> Self {
        Self { why, differs: None }
    }
}
/// A part that couldn't go back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Left {
    pub part: u32,
    pub why: Words,
    /// Somebody else changed it: only they, or the user, can say what is to be there. Else it is tried again.
    pub theirs: bool,
}
#[derive(Debug)]
pub(super) enum Did {
    All,
    /// It broke off, and went back but for what is left.
    Broke {
        why: Refusal,
        left: Vec<Left>,
    },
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
/// The way back of this change, whose folder this is: of these parts, each with its number.
#[derive(PartialEq)]
pub(super) struct Back(pub ChangeId, pub Place, pub Vec<(u32, Piece)>);
/// Folders of the ledger's own that nobody needs any more. Which are gone.
#[derive(Debug, PartialEq)]
pub(super) struct Clear(pub Vec<Place>);
work!(Prepare -> Result<Ready, NotReady>, Writes, 60, |it, files| prepare(files, &it.0));
work!(Act -> Did, Acts, 120, |it, files| act(files, &it.0, &it.1));
// (twice is as good as once)
work!(Back -> Vec<Left>, Writes, 120, |it, files| back(files, &it.1, it.2.iter().map(|(n, piece)| (*n, piece))));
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
        write!(f, "Back({})", self.0)
    }
}

/// Whether a text only takes the place of another. Then the file stays, with its permissions.
fn is_saved(was: Image, is: Image) -> bool {
    matches!((was, is), (Image::File(_), Image::File(_)))
}
/// Where a part's old text is in the change's own folder, or the thing that was moved away. All texts are in one folder, so that the
/// drive is asked once for all of them.
pub(super) fn kept_at(folder: &Place, part: u32, piece: &Piece) -> Place {
    let is_text = match piece {
        Piece::Whole { was, is, .. } => is_saved(*was, *is),
        Piece::Line { .. } => true,
        Piece::Moved { .. } | Piece::Choice { .. } => false,
    };
    folder.inside(&if is_text { format!("{TEXTS}/{part}") } else { part.to_string() }).expect("a short name")
}
/// The text that a part left in its place.
pub(super) fn left_at(folder: &Place, part: u32) -> Place {
    folder.inside(&format!("{TEXTS}/{}", left(part))).expect("a short name")
}
fn left(part: u32) -> String {
    format!("{part}.left")
}
const TEXTS: &str = "texts";
fn real(files: &mut dyn Files, place: &Place) -> Result<Place, Refusal> {
    Ok(files.at(place, Last::Itself)?.real)
}

// ---- 1. look, and keep
fn prepare(files: &mut dyn Files, order: &Order) -> Result<Ready, NotReady> {
    let mut ready = Ready { pieces: vec![], items: vec![] };
    let mut keeps = vec![];
    // (several lines of one file: each as those before it leave it)
    let mut texts = BTreeMap::new();
    for (n, todo) in order.todo.iter().enumerate() {
        let differs = |now, at: &Place| NotReady { why: changed(at), differs: Some((n as u32, now)) };
        let (piece, item, keep, leaves) = match todo {
            Todo::Whole { at, was, to } => {
                let is = to.image();
                let Seen { at, is: thing, image, text } = look(files, at, if is_saved(*was, is) { Last::Followed } else { Last::Itself })?;
                if image != *was {
                    return Err(differs(image, &at));
                }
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
                let from = if let To::Kept(from, _) = to { Some(from.clone()) } else { None };
                let keep = text.filter(|_| is_saved(*was, is));
                let folders = missing_above(files, &at)?;
                (Piece::Whole { at: at.clone(), was: *was, is, from, folders }, thing.map(|is| Item { at, is }), keep, leaves)
            }
            Todo::Line { at, was, to, stood } => {
                let at = image::at(files, at, Last::Followed)?.real;
                if !texts.contains_key(&at) {
                    texts.insert(at.clone(), text_at(files, &at)?);
                }
                let before = &texts[&at];
                let new = to.as_ref().map(|to| to.read(files, &at)).transpose()?;
                let Some(Edited { text, old }) = edit(before, *was, new.as_deref(), *stood) else {
                    return Err(differs(Image::of_text(before), &at));
                };
                let folders = missing_above(files, &at)?;
                texts.insert(at.clone(), text);
                let (keep, stood) = old.unzip();
                (Piece::Line { at, was: *was, is: new.map(|new| hash(&new)), stood, folders }, None, keep, None)
            }
            Todo::Move { from, is, to } => {
                let Found { real: from, is: thing } = image::at(files, from, Last::Itself)?;
                let its = thing.filter(|now| match is {
                    Moves::Seen(was) => was.is_still(now),
                    Moves::Itself(id, kind) => (now.id, now.kind) == (*id, *kind),
                });
                let Some(thing) = its else { return Err(changed(&from).into()) };
                let Found { real: to, is: there } = image::at(files, to, Last::Itself)?;
                // (another way to write its own name is free)
                if there.is_some_and(|there| there.id != thing.id) {
                    return Err(Refusal::new(ErrorCode::AlreadyExists, format!("There is a {} already.", to.name())).into());
                }
                let folders = missing_above(files, &to)?;
                (Piece::Moved { from: from.clone(), to, id: thing.id, kind: thing.kind, folders }, Some(Item { at: from, is: thing }), None, None)
            }
            Todo::Right { at, was } => {
                let Seen { at, image, text, .. } = look(files, at, Last::Itself)?;
                let old = was.as_ref().filter(|(_, was)| text.is_some() && image != Image::File(*was));
                let keep = old.and_then(|(kept, was)| Text::Kept(kept.clone(), *was).read(files, &at).ok());
                let was = keep.as_ref().map_or(image, |text| Image::of_text(text));
                (Piece::Whole { at, was, is: image, from: None, folders: vec![] }, None, keep, text)
            }
        };
        if let Some(text) = keep {
            if text.len() > KEPT_TEXT_BYTES_MAX {
                return Err(Refusal::new(ErrorCode::TooLarge, "The file is too large for Deckhand to keep what it says now.").into());
            }
            keeps.push((n.to_string(), text));
        }
        // (without it only what somebody else does there later can't be taken back)
        if let Some(text) = leaves.filter(|text| text.len() <= KEPT_TEXT_BYTES_MAX) {
            keeps.push((left(n as u32), text));
        }
        ready.pieces.push(piece);
        ready.items.push(item);
    }
    // (its own folder first: so whatever is left of this if the core is killed is in there, and goes with it)
    let folder = real(files, &order.folder)?;
    let texts = folder.inside(TEXTS).expect("a short name");
    let mut made = || {
        let (mut new, done) = folders_above(files, &folder);
        done?;
        new.push(files.make(&folder, &New::Folder(NewFolder { mode: 0o700, files: vec![] }))?);
        // (the drive has a folder only once it has its name, too)
        new.into_iter().try_for_each(|new| files.keep(&Listed::only(new)))?;
        if !keeps.is_empty() {
            let file = |(name, text): (String, Vec<u8>)| (Way::new(name).expect("a short name"), NewFile { text: text.into(), mode: 0o600 });
            files.make(&texts, &New::Folder(NewFolder { mode: 0o700, files: std::mem::take(&mut keeps).into_iter().map(file).collect() }))?;
        }
        Ok(())
    };
    made().map_err(|not| refused(&folder, &not))?;
    Ok(ready)
}
impl Text {
    fn read(&self, files: &mut dyn Files, of: &Place) -> Result<Vec<u8>, Refusal> {
        match self {
            Self::New(text) => Ok(text.to_vec()),
            Self::Kept(at, is) => read(files, at, KEPT_TEXT_BYTES_MAX).ok().filter(|text| hash(text) == *is).ok_or_else(|| not_kept(of)),
        }
    }
}
/// Of lines a file that isn't there and an empty one are the same.
fn text_at(files: &mut dyn Files, at: &Place) -> Result<Vec<u8>, Refusal> {
    match files.at(at, Last::Itself)?.is {
        Some(_) => read(files, at, HASHED_FILE_BYTES_MAX),
        None => Ok(vec![]),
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
    for (n, ((todo, piece), item)) in order.todo.iter().zip(&ready.pieces).zip(&ready.items).enumerate() {
        if let Err(Broke { why, is_theirs }) = act_one(files, &kept_at(&order.folder, n as u32, piece), todo, piece, item.as_ref()) {
            if is_theirs {
                tidy(files, piece.folders());
            }
            let begun = n + usize::from(!is_theirs);
            return Did::Broke { why, left: back(files, &order.folder, (0..).zip(&ready.pieces[..begun])) };
        }
    }
    tidy(files, &order.tidies);
    Did::All
}
/// Why one part isn't done.
struct Broke {
    why: Refusal,
    /// Somebody else was there first, and nothing of it was done. So nothing in that place is the change's, whatever it looks like.
    is_theirs: bool,
}
impl From<Refusal> for Broke {
    fn from(why: Refusal) -> Self {
        Self { why, is_theirs: false }
    }
}
impl Broke {
    fn of(at: &Place, not: &NotDone) -> Self {
        // (it wasn't so when everything was looked at)
        let is_theirs = not.left.is_none() && matches!(not.why, Hitch::Changed | Hitch::Missing | Hitch::Taken);
        Self { why: if is_theirs { changed(at) } else { refused(at, not) }, is_theirs }
    }
    /// (a save says it only of what it hasn't touched)
    fn of_save(why: Refusal) -> Self {
        Self { is_theirs: why.code() == ErrorCode::Stale, why }
    }
}
fn act_one(files: &mut dyn Files, kept: &Place, todo: &Todo, piece: &Piece, item: Option<&Item>) -> Result<(), Broke> {
    match (todo, piece) {
        (Todo::Whole { to, .. }, Piece::Whole { at, was, is, .. }) if is_saved(*was, *is) => {
            let text = match to {
                To::New(New::File(file)) => file.text.clone(),
                To::Kept(from, image) => Text::Kept(from.clone(), image.hash()).read(files, at)?.into(),
                To::Text(from, hash) => Text::Kept(from.clone(), *hash).read(files, at)?.into(),
                To::New(_) | To::Nothing => unreachable!("it becomes a file"),
            };
            save(files, at, text, *was).map_err(Broke::of_save)
        }
        (Todo::Whole { to, .. }, Piece::Whole { at, was, .. }) => {
            if let Some(item) = item {
                let kept = real(files, kept)?;
                away(files, item, &kept).map_err(|not| Broke::of(at, &not))?;
                // (somebody can have changed what is in a folder in the last moment)
                if look(files, &kept, Last::Itself)?.image != *was {
                    return Err(changed(at).into());
                }
            }
            let done = match to {
                To::Nothing => Ok(()),
                To::New(new) => makes(files, at, new),
                To::Text(from, hash) => {
                    let text = Text::Kept(from.clone(), *hash).read(files, at)?;
                    makes(files, at, &New::File(NewFile { text: text.into(), mode: 0o644 }))
                }
                To::Kept(from, _) => bring(files, from, at),
            };
            // (what was there before is in the ledger by now, and goes back)
            done.map_err(|it| Broke { is_theirs: it.is_theirs && item.is_none(), ..it })
        }
        (Todo::Line { was, to, stood, .. }, Piece::Line { at, .. }) => {
            let new = to.as_ref().map(|to| to.read(files, at)).transpose()?;
            save_line(files, at, |text| edit(text, *was, new.as_deref(), *stood)).map_err(Broke::of_save)
        }
        (Todo::Move { .. }, Piece::Moved { to, .. }) => {
            let item = item.expect("it was looked at");
            folders_above(files, to).1.and_then(|()| moved(files, item, to)).map(drop).map_err(|not| Broke::of(if not.why == Hitch::Taken { to } else { &item.at }, &not))
        }
        _ => unreachable!("each piece is of its part"),
    }
}
fn makes(files: &mut dyn Files, at: &Place, new: &New) -> Result<(), Broke> {
    folders_above(files, at).1.and_then(|()| files.make(at, new)).map(drop).map_err(|not| Broke::of(at, &not))
}
/// Others write that file, too. So what they just wrote is read again.
fn save_line(files: &mut dyn Files, at: &Place, edit: impl Fn(&[u8]) -> Option<Edited>) -> Result<(), Refusal> {
    let mut last = changed(at);
    for _ in 0..LINE_TRIES {
        let was = match files.at(at, Last::Itself)?.is {
            Some(_) => Some(read(files, at, HASHED_FILE_BYTES_MAX)?),
            None => None,
        };
        let edited = edit(was.as_deref().unwrap_or_default()).ok_or_else(|| changed(at))?;
        folders_above(files, at).1.map_err(|not| refused(at, &not))?;
        match save(files, at, edited.text.into(), was.map_or(Image::Nothing, |was| Image::of_text(&was))) {
            Err(why) if why.code() == ErrorCode::Stale => last = why,
            done => return done,
        }
    }
    Err(last)
}
fn save(files: &mut dyn Files, at: &Place, text: Arc<[u8]>, was: Image) -> Result<(), Refusal> {
    let instead_of = match was {
        Image::File(hash) => OnDisk::File(DiskHas { hash }),
        _ => OnDisk::Nothing(DiskHasNothing {}),
    };
    let name = at.name();
    let refused = |code, why: String| Err(Refusal::new(code, why));
    match files.save(&Save { to: at.clone(), text, instead_of }) {
        // (what it says now can be lost with the power on a disk that promises nothing. What it said before is kept.)
        Saved::Saved(_) | Saved::NotKept(..) => Ok(()),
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
/// Whatever became of the change, what is there goes back to what was there before, from the last part to the first. What doesn't.
pub(super) fn back<'a>(files: &mut dyn Files, folder: &Place, pieces: impl IntoIterator<Item = (u32, &'a Piece)>) -> Vec<Left> {
    let (mut left, mut pieces) = (vec![], pieces.into_iter().collect::<Vec<_>>());
    while let Some((part, piece)) = pieces.pop() {
        match back_one(files, &kept_at(folder, part, piece), piece) {
            Ok(()) => tidy(files, piece.folders()),
            Err(NotBack { why, theirs }) => left.push(Left { part, why: Words::new(why.message()), theirs }),
        }
    }
    left.reverse();
    left
}
struct NotBack {
    why: Refusal,
    theirs: bool,
}
impl From<Refusal> for NotBack {
    fn from(why: Refusal) -> Self {
        Self { why, theirs: false }
    }
}
fn back_one(files: &mut dyn Files, kept: &Place, piece: &Piece) -> Result<(), NotBack> {
    let theirs = |at: &Place| Err(NotBack { why: changed(at), theirs: true });
    match piece {
        Piece::Whole { at, was, is, from, .. } => {
            let now = look(files, at, Last::Itself)?;
            if now.image == *was {
                return Ok(());
            }
            if is_saved(*was, *is) {
                if now.image != *is {
                    return theirs(at);
                }
                let text = Text::Kept(kept.clone(), was.hash()).read(files, at).map_err(|why| NotBack { why, theirs: true })?;
                return Ok(save(files, at, text.into(), *is)?);
            }
            // (nothing is there: it was moved away, and what was to come hadn't come yet)
            if now.image != *is && now.image != Image::Nothing {
                return theirs(at);
            }
            // (whatever was in that place goes back there, also if somebody changed it in the very last moment)
            if *was != Image::Nothing && files.at(kept, Last::Itself)?.is.is_none() {
                return Err(NotBack { why: not_kept(at), theirs: true });
            }
            if let Some(ours) = now.is {
                put_off(files, &Item { at: now.at, is: ours }, *is, from.as_ref())?;
            }
            if *was == Image::Nothing { Ok(()) } else { bring(files, kept, at).map_err(|it| it.why.into()) }
        }
        Piece::Line { at, was, is, stood, .. } => {
            let text = text_at(files, at)?;
            let stands = |line: Option<Sha256>| line.is_some_and(|line| text.split(|byte| *byte == b'\n').any(|its| hash(its) == line));
            // (it is as before: the old line stands there, or there was none and the new one doesn't)
            if stands(*was) || was.is_none() && !stands(*is) {
                return Ok(());
            }
            let old = was.map(|was| Text::Kept(kept.clone(), was).read(files, at)).transpose().map_err(|why| NotBack { why, theirs: true })?;
            if edit(&text, *is, old.as_deref(), *stood).is_none() {
                return theirs(at);
            }
            Ok(save_line(files, at, |text| edit(text, *is, old.as_deref(), *stood))?)
        }
        Piece::Moved { from, to, id, kind, .. } => {
            let mut its = |at: &Place| files.at(at, Last::Itself).map(|found| found.is.filter(|is| (is.id, is.kind) == (*id, *kind)));
            match its(to)? {
                Some(is) => folders_above(files, from).1.and_then(|()| moved(files, &Item { at: to.clone(), is }, from)).map(drop).map_err(|not| refused(to, &not).into()),
                None if its(from)?.is_some() => Ok(()),
                None => theirs(to),
            }
        }
        Piece::Choice { .. } => unreachable!("no worker has a choice in the store"),
    }
}

// ---- things that move
/// To a place where nothing is. If somebody moved its folder in the last moment, it says where it is now.
fn moved(files: &mut dyn Files, item: &Item, to: &Place) -> Result<Item, NotDone> {
    let not = match files.move_to(item, to) {
        Ok(now) => {
            // (the change is done soon, and that is on the drive)
            let _ = files.keep(&Listed::only(now.clone()));
            return Ok(now);
        }
        Err(not) => not,
    };
    match not.left.as_ref().map(|at| files.at(at, Last::Itself)) {
        Some(Ok(Found { real, is: Some(is) })) if is.id == item.is.id => Ok(Item { at: real, is }),
        _ => Err(not), // (theirs, or nothing: nobody touches it any more)
    }
}
fn listed(files: &mut dyn Files, item: &Item) -> Result<Listed, Hitch> {
    if item.is.kind != Kind::Folder {
        return Ok(Listed::only(item.clone()));
    }
    let list = files.list(&item.at, &Reach { entries: FOLDER_ENTRIES_MAX, depth: FOLDER_DEPTH_MAX, enters: &|_| true }).map_err(|_| Hitch::NoAccess)?;
    if list.item.is.id == item.is.id { Ok(list) } else { Err(Hitch::Changed) }
}
/// All of it, or nothing. What was copied: whoever lets go of that can, for the drive has the copy.
fn copied(files: &mut dyn Files, item: &Item, to: &Place) -> Result<Listed, NotDone> {
    let list = listed(files, item)?;
    let Copied { is, missing, stopped, .. } = files.copy(&list, to)?;
    let copy = listed(files, &is)?;
    let done = stopped.or(missing.first().map(|(_, why)| *why)).map_or(Ok(()), |why| Err(why.into()));
    match done.and_then(|()| files.keep(&copy)) {
        Ok(()) => Ok(list),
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
            let list = copied(files, item, kept)?;
            files.remove(&list)
        }
        done => done.map(drop),
    }
}
/// Out of it, to where nothing is. The copy that another disk gets leaves it there.
fn bring(files: &mut dyn Files, kept: &Place, to: &Place) -> Result<(), Broke> {
    let Found { real, is: Some(is) } = files.at(kept, Last::Itself)? else { return Err(not_kept(to).into()) };
    let item = Item { at: real, is };
    let done = folders_above(files, to).1.and_then(|()| match moved(files, &item, to) {
        Err(NotDone { why: Hitch::OtherDisk, left: None }) => copied(files, &item, to).map(drop),
        done => done.map(drop),
    });
    done.map_err(|not| Broke::of(to, &not))
}
/// What the change itself has put somewhere goes back to where it came `from`. Something new goes for good, and so does a copy.
fn put_off(files: &mut dyn Files, ours: &Item, is: Image, from: Option<&Place>) -> Result<(), NotBack> {
    let not = |not: NotDone| NotBack::from(refused(&ours.at, &not));
    if let Some(from) = from {
        let from = real(files, from)?;
        match moved(files, ours, &from) {
            Err(NotDone { why: Hitch::Taken | Hitch::OtherDisk | Hitch::NoFolder, left: None }) => {}
            done => return done.map(drop).map_err(not),
        }
    }
    // (the list first: what somebody changes before the look shows there, and what they change after it when it is removed)
    let list = listed(files, ours).map_err(|why| not(why.into()))?;
    if look(files, &ours.at, Last::Itself)?.image != is {
        return Err(NotBack { why: changed(&ours.at), theirs: true });
    }
    files.remove(&list).map_err(not)
}
/// Folders that were made for something that is gone again, from the innermost on. One with anything in it stays.
fn tidy(files: &mut dyn Files, folders: &[Place]) {
    for folder in folders.iter().rev() {
        let empty = files.list(folder, &Reach { entries: 1, depth: 0, enters: &|_| false }).ok().filter(|list| list.entries.is_empty());
        if let Some(empty) = empty {
            let _ = files.remove(&empty);
        }
    }
}
/// Whether a folder of the ledger's own is gone. If the core was killed while it went, it has a longer name.
fn clear(files: &mut dyn Files, folder: &Place) -> bool {
    let all = folder.folder().expect("it is in the ledger's own");
    match files.at(&all, Last::Followed) {
        Ok(Found { is: None, .. }) => return true,
        Ok(_) => {}
        Err(_) => return false,
    }
    let Ok(all) = files.list(&all, &Reach { entries: usize::MAX, depth: 0, enters: &|_| false }) else { return false };
    let is_its = |way: &&Way| way.text().is_some_and(|name| name.starts_with(folder.name()));
    all.entries.iter().map(|entry| &entry.way).filter(is_its).filter_map(|way| way.from(&all.item.at)).all(|at| {
        let list = files.list(&at, &Reach { entries: usize::MAX, depth: DEPTH_MAX, enters: &|_| true });
        list.is_ok_and(|list| files.remove(&list).is_ok())
    })
}

// ---- what somebody is told
pub(super) fn changed(at: &Place) -> Refusal {
    Refusal::new(ErrorCode::Stale, format!("Somebody has changed {} since.", at.name()))
}
fn not_kept(at: &Place) -> Refusal {
    Refusal::new(ErrorCode::Gone, format!("What {} was before isn't kept any more.", at.name()))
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
