//! One step with one chat: a worker reads the next part of the newest file that isn't read as far as it goes, and puts in what is worth
//! finding, with how far it came, at once. So a core that was killed goes on there, and nothing is in twice.
//!
//! What was written down is another program's and can change in any way meanwhile. **What is known of a file is known of one state of it:**
//! a step opens it once, and what it keeps has the stamp that this very file had before the first byte was read. A file goes on where it
//! was read to if it has that stamp still, or if all that stood before that place is the same. Else it is read anew.

use std::collections::BTreeMap;

use deckhand_files::{
    sqlite::memory::{Behind, Chat, File, Midst, Owner, SoFar, Stamp, Step, Unpacked, Unpacks, Within},
    transcript::{Before, Harness, Indexer, LinesError, Named, Piece, copilot},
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
/// The same if it only looks whether they are as they were, or unpacks them to get further. (It is whole blocks of a [`Before`].)
const CHECKS: usize = 4 * STEP;
/// Of a line. What is longer has a picture in it, and is passed over.
const LINE_MAX: usize = if cfg!(test) { 512 << 10 } else { 16 << 20 };
/// So many pieces a step puts in, but for those of its last line.
const PIECES: usize = 1000;
/// Of a file beside a chat.
const BESIDE_MAX: usize = 64 << 10;
/// Which folder in a main checkout stands for the one that an agent has worked in, also if that is gone.
pub type Homes = BTreeMap<Place, Place>;

/// What becomes of a file.
enum Found {
    /// So far all is well, and the next step goes on.
    NotYet,
    /// Somebody has written to it, and not only at its end.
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
        Ok((Found::NotYet, within)) => {
            index.within = within;
            0
        }
        Ok((Found::IsAnother, _)) => {
            index.is_another(behind.id)?;
            0
        }
        Ok((Found::Step(step), within)) => {
            let to = step.so_far.as_ref().filter(|_| !step.is_end).map(|it| it.at);
            index.take_in(&[*step], since)?;
            index.within = within;
            to.map_or(left, |to| to.saturating_sub(at))
        }
        // (it is locked, or gone since it was listed, or damaged, or somebody is writing it anew right now)
        Err(_) => {
            index.leave(behind.id)?;
            left
        }
    }))
}

/// And what the next step goes on with, if this one doesn't end it.
fn look(files: &mut dyn Files, behind: &Behind, within: Option<Within>, homes: &Homes) -> Result<(Found, Option<Within>), Refusal> {
    let mut chat = Open::of(files, &behind.file, within)?;
    if behind.so_far.is_none() && !chat.is_whole()? {
        return Ok((Found::NotYet, chat.within(behind.id)));
    }
    let known = match &behind.so_far {
        None => None,
        Some(so_far) => match goes_on(&mut chat, so_far)? {
            Ok(known) => Some(known),
            Err(found) => return Ok((found, chat.within(behind.id))),
        },
    };
    let part = Part::read(&mut chat, behind, known)?;
    let within = chat.within(behind.id);
    drop(chat);
    let Some(part) = part else { return Ok((Found::NotYet, within)) };
    let mut folder = part.knows.reader().about().folder.clone();
    if folder.is_none() && behind.file.sign_in.harness == Harness::Copilot {
        folder = beside(files, &behind.file).as_deref().and_then(copilot::folder_of_workspace);
    }
    let owner = folder.and_then(|folder| whose(files, &folder, homes));
    Ok((Found::Step(Box::new(part.into_step(behind, owner))), within))
}

/// A chat's file, as long as one step has it.
struct Open<'a> {
    file: Box<dyn files::Chat + 'a>,
    is_packed: bool,
    /// As it was right after it was opened.
    is: Stamp,
    /// What an earlier step was in the middle of with it, and how it was when that began: all since then is of that one state, but for
    /// what somebody can have written at its end.
    midst: Option<Midst>,
    began: Stamp,
}
impl<'a> Open<'a> {
    fn of(files: &'a mut dyn Files, file: &File, within: Option<Within>) -> Result<Self, Refusal> {
        let is_packed = file.is.path.ends_with(".zst");
        let mut file = files.chat(&super::place(&file.is.path)?, &super::place(&file.folder)?)?;
        let is = stamp_of(&file.is()?);
        let within = within.filter(|it| is == it.stamp || !is_packed && is.may_go_on_from(&it.stamp));
        let (midst, began) = within.map_or((None, is), |it| (Some(it.is), it.stamp));
        Ok(Self { file, is_packed, is, midst, began })
    }
    fn within(&mut self, id: i64) -> Option<Within> {
        self.midst.take().map(|is| Within { id, stamp: self.began, is })
    }

    /// At most `most` bytes from this one on, all of the state in which it was opened. Fewer: it ends there. `None`: it is packed, and
    /// that takes one more step.
    fn text(&mut self, from: u64, most: usize) -> Result<Option<Vec<u8>>, Refusal> {
        let text = if self.is_packed {
            let Some(Midst::Unpacks(mut by)) = self.midst.take().filter(|it| matches!(it, Midst::Unpacks(by) if by.has(from))) else {
                // (a core before this one has read some of it)
                self.midst = Some(Midst::Unpacks(Unpacks::new().map_err(unreadable)?));
                return self.text(from, most);
            };
            let text = self.unpacked(&mut by, from, most)?;
            self.midst = Some(Midst::Unpacks(by));
            text
        } else {
            Some(self.file.part(from, most)?)
        };
        self.is_the_same()?;
        Ok(text)
    }
    fn unpacked(&mut self, by: &mut Unpacks, from: u64, most: usize) -> Result<Option<Vec<u8>>, Refusal> {
        match by.part(from, most, CHECKS, |at, most| self.file.part(at, most))? {
            Unpacked::Text(text) => Ok(Some(text)),
            Unpacked::NotYet => Ok(None),
            Unpacked::Broken => Err(unreadable(LinesError::Damaged)),
        }
    }
    /// **Nothing of a packed chat goes in before somebody has seen that all of it is there:** one that is cut off begins like a whole one,
    /// and would stand in its place. `false`: that takes one more step.
    fn is_whole(&mut self) -> Result<bool, Refusal> {
        if !self.is_packed || matches!(self.midst, Some(Midst::Unpacks(_))) {
            return Ok(true);
        }
        let mut by = match self.midst.take() {
            Some(Midst::Proves(by)) => by,
            _ => Unpacks::new().map_err(unreadable)?,
        };
        let is_it = self.unpacked(&mut by, u64::MAX, 1)?.is_some();
        self.is_the_same()?;
        self.midst = Some(if is_it { Midst::Unpacks(Unpacks::new().map_err(unreadable)?) } else { Midst::Proves(by) });
        Ok(is_it)
    }
    /// Meanwhile somebody can have written at the end of a plain one, and nothing else.
    fn is_the_same(&mut self) -> Result<(), Refusal> {
        let now = stamp_of(&self.file.is()?);
        let is_it = now == self.is || !self.is_packed && now.may_go_on_from(&self.is);
        if is_it { Ok(()) } else { Err(is_written_anew()) }
    }
}
fn unreadable(why: LinesError) -> Refusal {
    Refusal::new(ErrorCode::NotReadable, format!("A chat can't be read: {why}."))
}
fn is_written_anew() -> Refusal {
    Refusal::new(ErrorCode::Busy, "Somebody is writing this chat anew.")
}

/// Where somebody goes on with it, and the state of the file of which all is known that stands before that.
struct Known {
    stamp: Stamp,
    before: Before,
    indexer: Indexer,
}
/// Whether it can be read on from there. (An error in it is none: it is what becomes of the file then.)
fn goes_on(chat: &mut Open<'_>, so_far: &SoFar) -> Result<Result<Known, Found>, Refusal> {
    let (Some(before), Some(indexer)) = (Before::of_bytes(so_far.at, &so_far.before), Indexer::of_state(&so_far.reader)) else { return Ok(Err(Found::IsAnother)) };
    if chat.is == so_far.stamp {
        return Ok(Ok(Known { stamp: chat.is, before, indexer }));
    }
    // (somebody has written into it: at its end, or anywhere)
    if chat.is_packed || !chat.is.may_go_on_from(&so_far.stamp) {
        return Ok(Err(Found::IsAnother));
    }
    let upto = match chat.midst.take() {
        Some(Midst::Checks(upto)) => upto,
        _ => {
            chat.began = chat.is;
            Before::nothing()
        }
    };
    let most = usize::try_from(so_far.at - upto.at()).unwrap_or(usize::MAX).min(CHECKS);
    let text = chat.text(upto.at(), most)?.unwrap_or_default();
    Ok(match upto.and(&text) {
        Some(upto) if text.len() == most && upto.at() < so_far.at => {
            chat.midst = Some(Midst::Checks(upto));
            Err(Found::NotYet)
        }
        Some(upto) if upto == before => Ok(Known { stamp: chat.began, before, indexer }),
        _ => Err(Found::IsAnother),
    })
}

/// What a step read of a chat, up to the end of a line.
struct Part {
    begins: bool,
    stamp: Stamp,
    before: Before,
    /// What goes on from there.
    state: String,
    /// It is read to its end.
    is_all: bool,
    /// What is known by now, also from a last line that hasn't ended.
    knows: Indexer,
    pieces: Vec<Piece>,
}
impl Part {
    /// `None`: it hasn't come as far as that yet.
    fn read(chat: &mut Open<'_>, behind: &Behind, from: Option<Known>) -> Result<Option<Self>, Refusal> {
        let begins = from.is_none();
        let Known { stamp, before, mut indexer } = from.unwrap_or_else(|| {
            let indexer = Indexer::new(behind.file.sign_in.harness, chat.is.written / SECOND, named(&behind.file).and_then(|it| it.helper).as_ref());
            Known { stamp: chat.is, before: Before::nothing(), indexer }
        });
        let rest = (before.at() - before.from()) as usize;
        let end = |text: &[u8]| text.iter().skip(rest).rposition(|byte| *byte == b'\n').map(|at| rest + at + 1);
        let mut most = rest + STEP;
        let (mut text, mut is_all) = loop {
            let Some(text) = chat.text(before.from(), most)? else { return Ok(None) };
            let is_all = text.len() < most;
            if is_all || end(&text).is_some() || most == rest + LINE_MAX {
                break (text, is_all);
            }
            most = rest + LINE_MAX;
        };
        if text.len() < rest {
            return Err(is_written_anew());
        }
        // (what is left of a line that is too long is no object, so nobody takes it for one)
        let open = text.split_off(end(&text).unwrap_or(if is_all { rest } else { text.len() }));
        let (mut pieces, mut to) = (vec![], rest);
        for line in text[rest..].split_inclusive(|byte| *byte == b'\n') {
            if pieces.len() >= PIECES {
                is_all = false;
                break;
            }
            indexer.line(line.strip_suffix(b"\n").unwrap_or(line), &mut pieces);
            to += line.len();
        }
        let before = before.and(&text[..to]).ok_or_else(is_written_anew)?;
        // Its program may still write its last line. If it looks whole it counts, and is read again with what comes after it.
        let state = indexer.state();
        let knows = match is_all.then(|| indexer.with_open_end(&open)).flatten() {
            Some((knows, more)) => {
                pieces.extend(more);
                knows
            }
            None => indexer,
        };
        Ok(Some(Self { begins, stamp, before, state, is_all, knows, pieces }))
    }

    fn into_step(self, behind: &Behind, owner: Option<Owner>) -> Step {
        let Self { begins, stamp, before, state, is_all, knows, pieces } = self;
        let (reader, written) = (knows.reader(), stamp.written / SECOND);
        let about = reader.about();
        // (the name that is known can be of another text, which was there before this one)
        let place = named(&behind.file).filter(|_| begins && !behind.is_found).map(|it| it.conversation);
        let chat = Chat {
            conversation: about.conversation.clone().or(place).unwrap_or_else(|| behind.file.is.conversation.clone()),
            owner,
            title: reader.title().cloned(),
            model: about.model.clone().unwrap_or_default(),
            role: about.role.clone().unwrap_or_default(),
            started: about.started.unwrap_or(written),
            // (as long as nobody knows its end it stands where its file does)
            ended: about.ended.filter(|_| is_all).unwrap_or(written),
            turns: about.turns,
            work: about.work,
        };
        let so_far = SoFar { stamp, at: before.at(), before: before.bytes(), reader: state };
        Step { id: behind.id, so_far: Some(so_far), is_end: is_all, begins, is_chat: reader.is_a_persons() == Some(true), chat, pieces }
    }
}

/// What its place says of a chat.
fn named(file: &File) -> Option<Named> {
    let way = file.is.path.strip_prefix(&*file.folder)?.strip_prefix('/')?;
    file.sign_in.harness.chat_at(way)
}
/// What Copilot has said of a chat beside it, in whole lines.
fn beside(files: &mut dyn Files, file: &File) -> Option<String> {
    let path = file.is.path.strip_suffix("/events.jsonl")?;
    let mut beside = files.chat(&super::place(&format!("{path}/workspace.yaml")).ok()?, &super::place(&file.folder).ok()?).ok()?;
    let mut text = beside.part(0, BESIDE_MAX).ok()?;
    if text.len() == BESIDE_MAX {
        text.truncate(text.iter().rposition(|byte| *byte == b'\n')?);
    }
    String::from_utf8(text).ok()
}

/// Whose a chat is that was begun in this folder. `None`: nobody can say.
pub fn whose(files: &mut dyn Files, folder: &str, homes: &Homes) -> Option<Owner> {
    let folder = super::place(folder).ok()?;
    let found = files.at(&folder, Last::Followed).ok()?;
    let is_there = found.is.is_some_and(|is| is.kind == Kind::Folder);
    let main = if is_there { joins::main_of(files, &found.real) } else { homes.get(&folder)?.clone() };
    Some(Owner::Project(main.into()))
}
