//! One step with one chat: a worker reads the next part of the newest file that isn't read as far as it goes, and puts in what is worth
//! finding, with how far it came, at once. So a core that was killed goes on there, and nothing is in twice.
//!
//! What was written down is another program's and can change in any way meanwhile. **What is known of a file is known of one state of it:**
//! a step opens it once, and what it keeps has the stamp that this very file had before the first byte was read. A file goes on where it
//! was read to if it has that stamp still, or if all that stood before that place is the same. Else it is read anew.

use std::collections::BTreeMap;

use deckhand_files::{
    sqlite::memory::{Behind, Chat, File, Midst, Owner, SoFar, Stamp, Step, Within},
    transcript::{Before, Harness, Indexer, Piece, copilot, unpacked},
};
use deckhand_protocol::error::{ErrorCode, Refusal};

use super::{Failed, SECOND, joins, look::stamp_of};
use crate::{
    engine::io::{
        Outside,
        files::{self, Files, Kind, Last},
    },
    model::place::Place,
};

/// Bytes of a file that a step reads.
const STEP: usize = if cfg!(test) { 128 << 10 } else { 1 << 20 };
/// The same if it only looks whether they are as they were. (It is whole blocks of a [`Before`].)
const CHECKS: u64 = 4 * STEP as u64;
/// Of a line. What is longer has a picture in it, and is passed over.
const LINE_MAX: usize = if cfg!(test) { 512 << 10 } else { 16 << 20 };
/// So many pieces a step puts in, but for those of its last line.
const PIECES: usize = 1000;
/// Of a file beside a chat.
const BESIDE_MAX: usize = 64 << 10;
/// Of a packed chat.
pub const WHOLE_MAX: usize = 64 << 20;

/// Which folder in a main checkout stands for the one that an agent has worked in, also if that is gone.
pub type Homes = BTreeMap<Place, Place>;

/// What becomes of a file.
enum Found {
    /// Somebody has written to it, and so far all is as it was.
    Checks(Within),
    /// It isn't.
    IsAnother,
    Step(Box<Step>),
}

/// How many bytes of files that brings it on. `None`: all are read. `since`: chats in which nothing was said since then aren't searched.
pub fn step(outside: &mut dyn Outside, since: i64, homes: &Homes) -> Result<Option<u64>, Failed> {
    let index = outside.index()?;
    let Some(behind) = index.next()? else { return Ok(None) };
    let within = index.within.take().filter(|it| it.id == behind.id);
    let found = look(outside.files(), &behind, within, homes);
    if outside.cancelled() {
        return Err(Refusal::new(ErrorCode::Cancelled, "Reading the chats was stopped.").into());
    }
    let index = outside.index()?;
    let at = behind.so_far.as_ref().map_or(0, |it| it.at);
    let left = behind.file.is.stamp.size.saturating_sub(at);
    Ok(Some(match found {
        Ok(Found::Checks(within)) => {
            index.within = Some(within);
            0
        }
        Ok(Found::IsAnother) => {
            index.is_another(behind.id)?;
            0
        }
        Ok(Found::Step(step)) => {
            let to = step.so_far.as_ref().filter(|_| !step.is_end).map(|it| it.at);
            index.take_in(&[*step], since)?;
            to.map_or(left, |to| to.saturating_sub(at))
        }
        // (it is locked, or gone since it was listed, or somebody is writing it anew right now)
        Err(_) => {
            index.leave(behind.id)?;
            left
        }
    }))
}

fn look(files: &mut dyn Files, behind: &Behind, within: Option<Within>, homes: &Homes) -> Result<Found, Refusal> {
    let mut chat = Open::of(files, &behind.file)?;
    let so_far = match &behind.so_far {
        None => None,
        Some(so_far) => match goes_on(&mut chat, behind.id, so_far, within)? {
            GoesOn::Here(it) => Some(*it),
            GoesOn::Checks(within) => return Ok(Found::Checks(within)),
            GoesOn::IsAnother => return Ok(Found::IsAnother),
        },
    };
    let part = Part::read(&mut chat, behind, so_far)?;
    drop(chat);
    let about = part.indexer.reader().about();
    let mut folder = about.folder.clone();
    if folder.is_none() && behind.file.sign_in.harness == Harness::Copilot {
        folder = beside(files, &behind.file).as_deref().and_then(copilot::folder_of_workspace).map(str::to_owned);
    }
    let owner = folder.and_then(|folder| whose(files, &folder, homes));
    Ok(Found::Step(Box::new(part.into_step(behind, owner))))
}

/// A chat's file, as long as one step has it.
struct Open<'a> {
    file: Box<dyn files::Chat + 'a>,
    is_packed: bool,
    /// As it was right after it was opened.
    is: Stamp,
}
impl<'a> Open<'a> {
    fn of(files: &'a mut dyn Files, file: &File) -> Result<Self, Refusal> {
        let is_packed = file.is.path.ends_with(".zst");
        let mut file = files.chat(&super::place(&file.is.path)?, &super::place(&file.folder)?)?;
        let is = stamp_of(&file.is()?);
        Ok(Self { file, is_packed, is })
    }
    fn text(&mut self, from: u64, most: usize) -> Result<Vec<u8>, Refusal> {
        if !self.is_packed {
            return self.file.part(from, most);
        }
        // STAND-IN until there is a reader that goes on (part R)
        let packed = self.file.part(0, WHOLE_MAX)?;
        unpacked(&packed, from, most).map_err(|why| Refusal::new(ErrorCode::NotReadable, format!("A chat can't be read: {why}.")))
    }
    /// Whether all that was read is of one state of it: meanwhile somebody can have written at its end, and nothing else.
    fn is_the_same(&mut self) -> Result<(), Refusal> {
        let now = stamp_of(&self.file.is()?);
        let is_it = now == self.is || !self.is_packed && now.may_go_on_from(&self.is);
        if is_it { Ok(()) } else { Err(Refusal::new(ErrorCode::Busy, "Somebody is writing this chat anew.")) }
    }
}

/// Where somebody goes on with it, and the state of the file of which all is known that stands before that.
struct Known {
    stamp: Stamp,
    before: Before,
    indexer: Indexer,
}
enum GoesOn {
    Here(Box<Known>),
    Checks(Within),
    IsAnother,
}
fn goes_on(chat: &mut Open<'_>, id: i64, so_far: &SoFar, within: Option<Within>) -> Result<GoesOn, Refusal> {
    let (Some(before), Some(indexer)) = (Before::of_bytes(so_far.at, &so_far.before), Indexer::of_state(&so_far.reader)) else { return Ok(GoesOn::IsAnother) };
    let is = chat.is;
    if is == so_far.stamp {
        return Ok(GoesOn::Here(Box::new(Known { stamp: is, before, indexer })));
    }
    // (somebody has written into it: at its end, or anywhere)
    if chat.is_packed || !is.may_go_on_from(&so_far.stamp) {
        return Ok(GoesOn::IsAnother);
    }
    let (stamp, upto) = match within {
        Some(Within { stamp, is: Midst::Checks(upto), .. }) if is.may_go_on_from(&stamp) => (stamp, upto),
        _ => (is, Before::nothing()),
    };
    let most = (so_far.at - upto.at()).min(CHECKS) as usize;
    let text = chat.text(upto.at(), most)?;
    chat.is_the_same()?;
    Ok(match upto.and(&text) {
        Some(upto) if text.len() == most && upto.at() < so_far.at => GoesOn::Checks(Within { id, stamp, is: Midst::Checks(upto) }),
        Some(upto) if upto == before => GoesOn::Here(Box::new(Known { stamp, before, indexer })),
        _ => GoesOn::IsAnother,
    })
}

/// What a step read of a chat, up to the end of a line.
struct Part {
    indexer: Indexer,
    begins: bool,
    stamp: Stamp,
    before: Before,
    is_all: bool,
    pieces: Vec<Piece>,
}
impl Part {
    fn read(chat: &mut Open<'_>, behind: &Behind, from: Option<Known>) -> Result<Self, Refusal> {
        let begins = from.is_none();
        let Known { stamp, before, mut indexer } = from.unwrap_or_else(|| {
            let indexer = Indexer::new(behind.file.sign_in.harness, chat.is.written / SECOND);
            Known { stamp: chat.is, before: Before::nothing(), indexer }
        });
        let rest = (before.at() - before.from()) as usize;
        let mut text = chat.text(before.from(), rest + STEP)?;
        let mut is_all = text.len() < rest + STEP;
        let end = |text: &[u8]| text.iter().skip(rest).rposition(|byte| *byte == b'\n').map(|at| rest + at + 1);
        if end(&text).is_none() && !is_all {
            text = chat.text(before.from(), rest + LINE_MAX)?;
            is_all = text.len() < rest + LINE_MAX;
        }
        chat.is_the_same()?;
        // Its program may still write the last line. And what is left of one that is too long is no object, so nobody takes it for one.
        text.truncate(end(&text).unwrap_or(if is_all { rest.min(text.len()) } else { text.len() }));
        let (mut pieces, mut to) = (vec![], rest);
        for line in text.get(rest..).unwrap_or_default().split_inclusive(|byte| *byte == b'\n') {
            if pieces.len() >= PIECES {
                is_all = false;
                break;
            }
            indexer.line(line, &mut pieces);
            to += line.len();
        }
        let before = before.and(&text[..to.min(text.len())]).ok_or_else(|| Refusal::new(ErrorCode::Busy, "Somebody is writing this chat anew."))?;
        Ok(Self { indexer, begins, stamp, before, is_all, pieces })
    }

    fn into_step(self, behind: &Behind, owner: Option<Owner>) -> Step {
        let Self { indexer, begins, stamp, before, is_all, pieces } = self;
        let (reader, about) = (indexer.reader(), indexer.reader().about());
        let is_empty = about.turns == 0 && reader.title().is_none();
        let written = stamp.written / SECOND;
        let chat = Chat {
            conversation: about.conversation.clone().unwrap_or_else(|| behind.file.is.conversation.clone()),
            owner,
            title: reader.title().map(str::to_owned),
            model: about.model.clone().unwrap_or_default(),
            role: about.role.clone().unwrap_or_default(),
            started: about.started.unwrap_or(written),
            // (as long as nobody knows its end it stands where its file does)
            ended: about.ended.filter(|_| is_all).unwrap_or(written),
            turns: about.turns,
            failed_calls: indexer.failed_calls(),
        };
        let so_far = SoFar { stamp, at: before.at(), before: before.bytes(), reader: indexer.state() };
        let is_chat = !is_empty && (behind.file.is.parent.is_some() || reader.is_a_persons() == Some(true));
        Step { id: behind.id, so_far: Some(so_far), is_end: is_all, begins, is_chat, chat, pieces }
    }
}

/// What Copilot has said of a chat beside it.
fn beside(files: &mut dyn Files, file: &File) -> Option<String> {
    let path = file.is.path.strip_suffix("/events.jsonl")?;
    let mut beside = files.chat(&super::place(&format!("{path}/workspace.yaml")).ok()?, &super::place(&file.folder).ok()?).ok()?;
    String::from_utf8(beside.part(0, BESIDE_MAX).ok()?).ok()
}

/// Whose a chat is that was begun in this folder. `None`: nobody can say.
pub fn whose(files: &mut dyn Files, folder: &str, homes: &Homes) -> Option<Owner> {
    let folder = super::place(folder).ok()?;
    let found = files.at(&folder, Last::Followed).ok()?;
    let is_there = found.is.is_some_and(|is| is.kind == Kind::Folder);
    let main = if is_there { joins::main_of(files, &found.real) } else { homes.get(&folder)?.clone() };
    Some(Owner::Project(main.into()))
}
