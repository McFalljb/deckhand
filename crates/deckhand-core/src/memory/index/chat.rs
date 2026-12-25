//! One step with one chat: a worker reads the next part of the newest file that isn't read as far as it goes, and puts in what is worth
//! finding, with how far it came, at once. So a core that was killed goes on there, and nothing is in twice.
//!
//! What was written down is another program's and can change in any way meanwhile. A file goes on where it was read to only if all that
//! stood before that is the same; else it is read anew.

use std::collections::BTreeMap;

use deckhand_files::{
    sqlite::memory::{Behind, Chat, Listed, Other, Owner, Root, SoFar, Step},
    transcript::{Before, Harness, Helper, Indexer, antigravity, copilot, unpacked},
};
use deckhand_protocol::error::{ErrorCode, Refusal};

use super::{Failed, SECOND, joins, place};
use crate::{
    engine::io::{
        Outside,
        files::{Files, Kind, Last, Thing},
    },
    model::place::Place,
};

/// Bytes of a file that a step reads: it takes about 10 ms, and hardly ever 100.
const STEP: usize = if cfg!(test) { 128 << 10 } else { 1 << 20 };
/// Of a line. What is longer has a picture in it, and is passed over.
const LINE_MAX: usize = if cfg!(test) { 512 << 10 } else { 16 << 20 };
/// Of a file that has to be read whole: a packed chat, or Antigravity's list.
pub const WHOLE_MAX: usize = 64 << 20;
/// Two accounts can have different chats under one name. These are the same if so much of them is.
const BEGINNING: usize = 64 << 10;

/// Which folder in a main checkout stands for the one that an agent has worked in, also if that is gone.
pub type Homes = BTreeMap<Place, Place>;

/// What becomes of a file.
enum Found {
    /// Its chat has another name than the file.
    Named(String),
    /// There is no chat of a person's in it.
    Nobodys,
    /// This one has the same chat, and more of it.
    Follows(i64),
    Step(Box<Step>),
}

/// Whether there was one. `since`: what was said in older ones isn't kept.
pub fn step(outside: &mut dyn Outside, since: i64, homes: &Homes) -> Result<bool, Failed> {
    let Some(behind) = outside.index()?.next(since)? else { return Ok(false) };
    let found = look(outside.files(), &behind, homes);
    if outside.cancelled() {
        return Err(Refusal::new(ErrorCode::Cancelled, "Reading the chats was stopped.").into());
    }
    let index = outside.index()?;
    match found {
        Ok(Found::Named(name)) => index.is_named(behind.id, &name),
        Ok(Found::Nobodys) => index.pass_over(behind.id, None),
        Ok(Found::Follows(lead)) => index.pass_over(behind.id, Some(lead)),
        Ok(Found::Step(step)) => index.take_in(&step),
        // (it is locked, or gone since it was listed)
        Err(_) => index.leave(behind.id),
    }?;
    Ok(true)
}

fn look(files: &mut dyn Files, behind: &Behind, homes: &Homes) -> Result<Found, Refusal> {
    if behind.root.sign_in.harness == Harness::Antigravity {
        return of_a_list(files, behind, homes);
    }
    let goes_on = match goes_on(files, behind) {
        Some(from) => Part::read(files, behind, Some(from))?,
        None => None,
    };
    let part = match goes_on {
        Some(part) => part,
        None => Part::beginning(files, behind)?,
    };
    let about = part.indexer.reader().about();
    if part.begins {
        if let Some(name) = about.conversation.as_ref().filter(|name| **name != behind.is.conversation) {
            return Ok(Found::Named(name.clone()));
        }
        let is_a_persons = match part.indexer.reader().is_a_persons() {
            None if !part.is_all => ends_as_a_persons(files, behind)?,
            it => it == Some(true),
        };
        if !is_a_persons || part.is_empty() {
            return Ok(Found::Nobodys);
        }
    }
    let same = the_same(files, behind);
    if let Some(lead) = same.first().filter(|lead| **lead != behind.id) {
        return Ok(Found::Follows(*lead));
    }
    let mut folder = about.folder.clone();
    if folder.is_none() && behind.root.sign_in.harness == Harness::Copilot {
        let beside = behind.is.path.replace("/events.jsonl", "/workspace.yaml");
        let said = text(files, &behind.root, &beside, 0, BEGINNING).ok().and_then(|(said, _)| String::from_utf8(said).ok());
        folder = said.as_deref().and_then(copilot::folder_of_workspace);
    }
    let owner = folder.and_then(|folder| whose(files, &folder, homes));
    Ok(Found::Step(Box::new(part.into_step(behind, same.into_iter().skip(1).collect(), owner))))
}

/// Which of two files with one chat is read: the one with more of it. The last two make it the same one each time.
fn rank(is: &Listed, id: i64) -> (bool, u64, i64, &str, i64) {
    (!is_packed(&is.path), is.stamp.size, is.stamp.written, &is.path, id)
}
/// All files that are the same chat as this one, itself included, and first the one that is read. Of one account all with its name are, and
/// of two those that begin alike.
///
/// A short one can begin like two that differ. So each file goes to the first chat that takes it, in one order for all: whichever of them
/// is looked at, they are divided in the same way, and no account is in two.
fn the_same(files: &mut dyn Files, behind: &Behind) -> Vec<i64> {
    let own = Other { id: behind.id, root: behind.root.clone(), is: behind.is.clone() };
    if behind.others.is_empty() {
        return vec![own.id];
    }
    // (one that nobody can read now doesn't count)
    let mut begins = |it: &Other| text(files, &it.root, &it.is.path, 0, BEGINNING).ok().map(|(bytes, _)| bytes).filter(|bytes| !bytes.is_empty());
    let mut all: Vec<_> = [&own].into_iter().chain(&behind.others).filter_map(|it| Some((it, begins(it)?))).collect();
    all.sort_by(|(a, _), (b, _)| rank(&b.is, b.id).cmp(&rank(&a.is, a.id)));
    let alike = |a: &[u8], b: &[u8]| a.iter().zip(b).all(|(a, b)| a == b);
    let mut chats: Vec<Vec<&(&Other, Vec<u8>)>> = vec![];
    for it in &all {
        let of_account = chats.iter().position(|chat| chat.iter().any(|(other, _)| other.root.sign_in == it.0.root.sign_in));
        match of_account.or_else(|| chats.iter().position(|chat| alike(&chat[0].1, &it.1))) {
            Some(chat) => chats[chat].push(it),
            None => chats.push(vec![it]),
        }
    }
    let its = chats.into_iter().find(|chat| chat.iter().any(|(it, _)| it.id == own.id));
    its.map_or(vec![own.id], |chat| chat.iter().map(|(it, _)| it.id).collect())
}

/// Where it was read to and what the reader knew then, if the file is as it was up to there.
fn goes_on(files: &mut dyn Files, behind: &Behind) -> Option<(Before, Indexer)> {
    let so_far = behind.so_far.as_ref()?;
    let (before, indexer) = (Before::of_bytes(so_far.at, &so_far.before)?, Indexer::of_state(&so_far.reader)?);
    let mut read = |from, most| text(files, &behind.root, &behind.is.path, from, most).ok();
    let (_, now) = read(so_far.at, 1)?;
    if (now.size, now.written) == (so_far.size, so_far.written) {
        return Some((before, indexer));
    }
    // (somebody has written into it: at its end, or anywhere)
    if is_packed(&behind.is.path) {
        return None;
    }
    let mut now = Before::nothing();
    while now.at() < so_far.at {
        let most = (so_far.at - now.at()).min(STEP as u64) as usize;
        let more = read(now.at(), most)?.0;
        now = if more.len() == most { now.and(&more)? } else { return None };
    }
    (now == before).then_some((before, indexer))
}

/// What a step read of a chat, up to the end of a line.
struct Part {
    indexer: Indexer,
    begins: bool,
    before: Before,
    /// Its file, as it was then.
    is: Thing,
    is_all: bool,
    pieces: Vec<deckhand_files::transcript::Piece>,
}
impl Part {
    fn is_empty(&self) -> bool {
        self.indexer.reader().about().turns == 0 && self.indexer.reader().title().is_none()
    }
    /// From its start up to where something was said, however far that is: before that nobody can tell whether there is a chat in it.
    fn beginning(files: &mut dyn Files, behind: &Behind) -> Result<Self, Refusal> {
        let mut part = Self::read(files, behind, None)?.expect("nothing stands before its start");
        while part.is_empty() && !part.is_all {
            let more = Self::read(files, behind, Some((part.before, part.indexer)))?;
            let more = more.ok_or_else(|| Refusal::new(ErrorCode::Busy, "Somebody is writing this chat anew."))?;
            part = Self { begins: true, pieces: [part.pieces, more.pieces].concat(), ..more };
        }
        Ok(part)
    }
    /// `None`: what stands before it is another text by now.
    fn read(files: &mut dyn Files, behind: &Behind, from: Option<(Before, Indexer)>) -> Result<Option<Self>, Refusal> {
        let begins = from.is_none();
        let written = behind.is.stamp.written / SECOND;
        let (before, mut indexer) = from.unwrap_or_else(|| (Before::nothing(), Indexer::new(behind.root.sign_in.harness, written, helper(behind).as_ref())));
        let rest = (before.at() - before.from()) as usize;
        let mut most = STEP;
        let (text, is, is_all) = loop {
            let (mut text, is) = text(files, &behind.root, &behind.is.path, before.from(), rest + most)?;
            let is_all = text.len() < rest + most;
            let end = text.iter().skip(rest).rposition(|byte| *byte == b'\n').map(|at| rest + at + 1);
            if end.is_none() && !is_all && most == STEP {
                most = LINE_MAX;
                continue;
            }
            // Its program may still write the last line. And what is left of one that is too long is no object, so nobody takes it for one.
            text.truncate(end.unwrap_or(if is_all { rest.min(text.len()) } else { text.len() }));
            break (text, is, is_all);
        };
        let Some(before) = before.and(&text) else { return Ok(None) };
        let mut pieces = vec![];
        text[rest..].split(|byte| *byte == b'\n').for_each(|line| indexer.line(line, &mut pieces));
        Ok(Some(Self { indexer, begins, before, is, is_all, pieces }))
    }

    fn into_step(self, behind: &Behind, same: Vec<i64>, owner: Option<Owner>) -> Step {
        let Self { indexer, begins, before, is, is_all, pieces } = self;
        let (reader, about) = (indexer.reader(), indexer.reader().about());
        // (of an old one, or a helper's, only what the chat is)
        let is_kept = behind.whole && behind.is.parent.is_none();
        let counts = |n: u32| if is_kept || is_all { n } else { 0 };
        let written = is.written / SECOND;
        let chat = Chat {
            conversation: behind.is.conversation.clone(),
            owner,
            title: reader.title().map(ToString::to_string),
            model: about.model.as_deref().unwrap_or_default().to_owned(),
            role: about.role.as_deref().unwrap_or_default().to_owned(),
            parent: behind.is.parent.clone(),
            started: about.started.unwrap_or(written),
            ended: about.ended.filter(|_| is_all).unwrap_or(written),
            turns: counts(about.turns),
            failed_calls: counts(about.work.failed_calls.unwrap_or(0) as u32),
        };
        let so_far = is_kept.then(|| SoFar { size: is.size, written: is.written, at: before.at(), before: before.bytes(), reader: indexer.state() });
        let pieces = if is_kept { pieces } else { vec![] };
        Step { id: behind.id, so_far, is_end: is_all || !is_kept, begins: begins || !is_kept, same, chat, pieces }
    }
}

/// Whether a person goes on at its end with what a program began. (Not looked at in the middle: whoever goes on is there at the end.)
fn ends_as_a_persons(files: &mut dyn Files, behind: &Behind) -> Result<bool, Refusal> {
    let from = behind.is.stamp.size.saturating_sub(STEP as u64);
    let (end, _) = text(files, &behind.root, &behind.is.path, from, STEP)?;
    let mut indexer = Indexer::new(behind.root.sign_in.harness, 0, helper(behind).as_ref());
    end.split(|byte| *byte == b'\n').for_each(|line| indexer.line(line, &mut vec![]));
    Ok(indexer.reader().about().turns > 0 && indexer.reader().is_a_persons() == Some(true))
}

/// One of Antigravity's: only its list says anything of it.
fn of_a_list(files: &mut dyn Files, behind: &Behind, homes: &Homes) -> Result<Found, Refusal> {
    let list = summaries(files, &behind.root, antigravity::file_of(Harness::Antigravity, &behind.is.path))?.0;
    let Some(chat) = list.iter().find(|it| it.conversation == behind.is.conversation) else { return Ok(Found::Nobodys) };
    let of_account = |it: &&Other| it.root.sign_in == behind.root.sign_in;
    if let Some(lead) = behind.others.iter().filter(of_account).find(|it| rank(&it.is, it.id) > rank(&behind.is, behind.id)) {
        return Ok(Found::Follows(lead.id));
    }
    let ended = chat.written / SECOND;
    let its = Chat {
        conversation: chat.conversation.clone(),
        owner: chat.folder.as_deref().and_then(|folder| whose(files, folder, homes)),
        title: chat.title.as_ref().map(ToString::to_string),
        model: String::new(),
        role: String::new(),
        parent: chat.parent.clone(),
        started: ended,
        ended,
        turns: 0,
        failed_calls: 0,
    };
    let so_far = its.parent.is_none().then(|| SoFar { size: 0, written: chat.written, at: 0, before: vec![], reader: String::new() });
    let same = behind.others.iter().filter(of_account).map(|it| it.id).collect();
    Ok(Found::Step(Box::new(Step { id: behind.id, so_far, is_end: true, begins: true, same, chat: its, pieces: vec![] })))
}
/// All that are on this list, and its file.
pub fn summaries(files: &mut dyn Files, root: &Root, list: &str) -> Result<(Vec<antigravity::Summary>, Thing), Refusal> {
    let (bytes, is) = files.read_chat(&place(list)?, &place(&root.folder)?, 0, WHOLE_MAX)?;
    let list = antigravity::chats(bytes).map_err(|_| Refusal::new(ErrorCode::NotReadable, "Antigravity's list of chats can't be read."))?;
    Ok((list, is))
}

/// What its place says of a helper's chat.
fn helper(behind: &Behind) -> Option<Helper> {
    let way = behind.is.path.strip_prefix(&*behind.root.folder)?.strip_prefix('/')?;
    behind.root.sign_in.harness.chat_at(way)?.helper
}

/// Whose a chat is that was begun in this folder. `None`: nobody can say.
fn whose(files: &mut dyn Files, folder: &str, homes: &Homes) -> Option<Owner> {
    let folder = place(folder).ok()?;
    let found = files.at(&folder, Last::Followed).ok()?;
    let is_there = found.is.is_some_and(|is| is.kind == Kind::Folder);
    let main = if is_there { joins::main_of(files, &found.real) } else { homes.get(&folder)?.clone() };
    Some(Owner::Project(main.into()))
}

fn is_packed(path: &str) -> bool {
    path.ends_with(".zst")
}
/// A part of a chat's text, and its file.
fn text(files: &mut dyn Files, root: &Root, path: &str, from: u64, most: usize) -> Result<(Vec<u8>, Thing), Refusal> {
    let (chat, folder) = (place(path)?, place(&root.folder)?);
    if !is_packed(path) {
        return files.read_chat(&chat, &folder, from, most);
    }
    let (packed, is) = files.read_chat(&chat, &folder, 0, WHOLE_MAX)?;
    let text = unpacked(&packed, from, most).map_err(|why| Refusal::new(ErrorCode::NotReadable, format!("A chat can't be read: {why}.")))?;
    Ok((text, is))
}
