//! One step with one chat: a worker reads the next part of its file, and puts in what is worth finding, with how far it came, at once. So a
//! core that was killed goes on there, and nothing is in twice.
//!
//! What was written down is another program's and can change in any way meanwhile. **What is known of a file is known of one state of it:**
//! a step opens it once, and goes on where it was read to if it is in that state still, or has only grown. Else it is read anew.

use deckhand_files::{
    sqlite::memory::{Chat, File, Listed, Owner, SoFar, Stamp, Step, Unpacked, Unpacks},
    transcript::{Harness, Helper, Indexer, Piece, copilot},
};
use deckhand_protocol::error::{ErrorCode, Refusal};
use sha2::{Digest, Sha256};

use super::{Failed, SECOND, look::stamp_of};
use crate::{
    engine::io::{
        Outside,
        files::{self, Files, Last},
    },
    model::place::Place,
    workspace::Mains,
};

/// Bytes of a file that a step reads.
const STEP: usize = if cfg!(test) { 128 << 10 } else { 1 << 20 };
/// The same of what it unpacks to get further.
const UNPACKS: usize = 4 * STEP;
/// Of a line with its end. What is longer has a picture in it, and is passed over.
pub const LINE_MAX: usize = if cfg!(test) { 512 << 10 } else { 16 << 20 };
/// So many pieces a step puts in, but for those of its last line.
const PIECES: usize = 1000;
/// Of a file beside a chat.
const BESIDE_MAX: usize = 64 << 10;
/// Whether a file has only grown, so much at its beginning says, which has whose chat it is, and so much before the place that it was read to.
const BLOCK: usize = 64 << 10;

/// Where a file is: the folder with the chats of one harness and sign-in, and where that really is.
#[derive(Debug, PartialEq)]
pub struct InFolder {
    pub harness: Harness,
    pub real: Place,
}

/// What a round knows of the file that it is at, from one step to the next.
#[derive(Debug, Default, PartialEq)]
pub struct Head {
    is_begun: bool,
    /// Somebody has written to it since it was found.
    pub is_behind: bool,
    /// If it is packed.
    unpacks: Option<Unpacks>,
}
impl Head {
    /// It is read from its start: **once in a round.** Else whoever writes it anew again and again keeps all others waiting.
    fn begins(&mut self) -> Result<(), Refusal> {
        if std::mem::replace(&mut self.is_begun, true) { Err(is_written()) } else { Ok(()) }
    }
}
fn is_written() -> Refusal {
    Refusal::new(ErrorCode::Busy, "Somebody is writing this chat anew.")
}

/// Brings a file on. So much of it is read then, in thousandths, or `None`: there is nothing more to do with it. `since`: chats in which
/// nothing was said since then aren't searched.
///
/// **A round reads one state of a file:** that in which it was found, and what was written behind that is the next round's. Is there another
/// one in its place, it is that one as it is then. So whatever somebody does with it, it is read to its end once, or left.
pub fn step(outside: &mut dyn Outside, folder: &InFolder, (root, file): (i64, &mut Listed), head: &mut Head, since: i64, mains: &Mains) -> Result<Option<usize>, Failed> {
    let mut so_far = outside.index()?.so_far(root, file)?;
    loop {
        let read = read(outside.files(), folder, (root, file), so_far.take(), head, mains);
        if outside.cancelled() {
            return Err(Refusal::new(ErrorCode::Cancelled, "Reading the chats was stopped.").into());
        }
        let step = match read {
            Ok(Some(step)) => step,
            Ok(None) => return Ok(Some(0)),
            // (it is locked, or gone since it was listed, or somebody is writing it anew right now: what was read of it before stays, and the
            // next round tries it again)
            Err(why) => {
                head.is_behind |= why.code() == ErrorCode::Busy;
                return Ok(None);
            }
        };
        // (else all of it is to be here, and is read from its start)
        if outside.index()?.takes(std::slice::from_ref(&step), since)? {
            let of_it = step.so_far.at * 1000 / step.so_far.stamp.size.max(1);
            return Ok((!step.is_end).then_some(of_it.min(999) as usize));
        }
    }
}

/// `None`: it hasn't come as far as that yet.
fn read(files: &mut dyn Files, folder: &InFolder, (root, file): (i64, &mut Listed), so_far: Option<SoFar>, head: &mut Head, mains: &Mains) -> Result<Option<Step>, Refusal> {
    let mut chat = files.chat(&super::place(&file.path)?, &folder.real)?;
    let is_packed = file.path.ends_with(".zst");
    // (somebody can have written at the end of a plain one, and nothing else)
    let goes_on = |now: Stamp, from: Stamp| now == from || !is_packed && now.may_go_on_from(&from);
    let now = stamp_of(&chat.is()?);
    if !goes_on(now, file.stamp) {
        file.stamp = now;
    }
    let stamp = file.stamp;
    let read = if is_packed { packed(&mut *chat, stamp, so_far, head)? } else { Some(plain(&mut *chat, stamp, so_far, head)?) };
    let then = stamp_of(&chat.is()?);
    if !goes_on(then, now) {
        return Err(is_written());
    }
    head.is_behind = then != stamp;
    drop(chat);
    let Some(text) = read else { return Ok(None) };
    let part = Part::of(text, || Indexer::new(folder.harness, stamp.written / SECOND, helper(folder, file).as_ref()));
    // **Nobody finds a packed chat before somebody has seen that all of it is there:** one that is cut off begins like a whole one.
    let is_proved = part.knows.reader().is_a_persons() == Some(true) && (!is_packed || part.is_end);
    let chat = is_proved.then(|| part.chat(file, stamp, || begun_in(files, folder, file, &part.knows, mains)));
    let so_far = SoFar { stamp, at: part.at, ends: part.ends, reader: part.reader };
    Ok(Some(Step { root, file: file.clone(), begins: part.begins, is_end: part.is_end, so_far, chat, pieces: part.pieces }))
}

/// Some of a chat's text.
pub struct Text {
    /// From where it was read to, and what the reader knew there. `None`: from its start.
    from: Option<(u64, Indexer)>,
    /// Before that place there are `before` bytes in it.
    bytes: Vec<u8>,
    before: usize,
    /// The first block of the file, if that isn't in there.
    first: Option<Vec<u8>>,
    /// It ends there.
    is_all: bool,
}

/// The next part of a file, no further than it went in that state. If it has only grown it goes on, else it begins anew.
fn plain(chat: &mut dyn files::Chat, stamp: Stamp, so_far: Option<SoFar>, head: &mut Head) -> Result<Text, Refusal> {
    let part = |chat: &mut dyn files::Chat, at: u64, most: usize| chat.part(at, most.min(stamp.size.saturating_sub(at) as usize)).map(Some);
    if let Some(so_far) = so_far.filter(|it| stamp == it.stamp || stamp.may_go_on_from(&it.stamp))
        && let Some(indexer) = Indexer::of_state(&so_far.reader)
    {
        let before = BLOCK.min(so_far.at as usize);
        let (bytes, is_all) = lines(before, |most| part(chat, so_far.at - before as u64, most))?.expect("a plain one has it at once");
        // (after the text: whoever writes a file anew begins at its start)
        let first = if so_far.at > BLOCK as u64 { Some(chat.part(0, BLOCK)?) } else { None };
        let text = Text { from: Some((so_far.at, indexer)), bytes, before, first, is_all };
        if text.bytes.len() >= before && text.ends(so_far.at, before) == so_far.ends {
            return Ok(text);
        }
    }
    head.begins()?;
    let (bytes, is_all) = lines(0, |most| part(chat, 0, most))?.expect("a plain one has it at once");
    Ok(Text { from: None, bytes, before: 0, first: None, is_all })
}
/// The next part of a packed one. It goes on if this round has unpacked it that far.
fn packed(chat: &mut dyn files::Chat, stamp: Stamp, so_far: Option<SoFar>, head: &mut Head) -> Result<Option<Text>, Refusal> {
    let so_far = so_far.filter(|it| it.stamp == stamp && head.unpacks.as_ref().is_some_and(|by| by.has(stamp, it.at)));
    let from = so_far.and_then(|it| Some((it.at, Indexer::of_state(&it.reader)?)));
    let at = from.as_ref().map_or(0, |it| it.0);
    if !head.unpacks.as_ref().is_some_and(|by| by.has(stamp, at)) {
        head.begins()?;
        head.unpacks = Some(Unpacks::new(stamp).map_err(|why| Refusal::new(ErrorCode::NotReadable, format!("A chat can't be unpacked: {why}.")))?);
    }
    let by = head.unpacks.as_mut().expect("it is there");
    let mut is_broken = false;
    let read = lines(0, |most| {
        Ok(match by.part(at, most, UNPACKS, |at, most| chat.part(at, most))? {
            Unpacked::Text(text) => Some(text),
            Unpacked::NotYet => None,
            Unpacked::Broken => {
                is_broken = true;
                None
            }
        })
    })?;
    if is_broken {
        // (it is read as far as it goes, and proves nothing: so nobody tries it again before it is another one)
        return Ok(Some(Text { from: None, bytes: vec![], before: 0, first: None, is_all: true }));
    }
    Ok(read.map(|(bytes, is_all)| Text { from, bytes, before: 0, first: None, is_all }))
}
/// A step's bytes, with one end of a line at least after `before` of them, unless that line is too long. And whether these are all.
fn lines(before: usize, mut read: impl FnMut(usize) -> Result<Option<Vec<u8>>, Refusal>) -> Result<Option<(Vec<u8>, bool)>, Refusal> {
    for most in [STEP, LINE_MAX] {
        let Some(bytes) = read(before + most)? else { return Ok(None) };
        let is_all = bytes.len() < before + most;
        if is_all || most == LINE_MAX || bytes[before..].contains(&b'\n') {
            return Ok(Some((bytes, is_all)));
        }
    }
    unreachable!("the second is the last")
}
impl Text {
    /// Hashes of the first block and of the last one before this place, up to which so many of these bytes go.
    fn ends(&self, at: u64, upto: usize) -> Vec<u8> {
        let most = BLOCK.min(at as usize);
        let first = self.first.as_ref().unwrap_or(&self.bytes);
        [first.get(..most).unwrap_or(first), &self.bytes[upto.saturating_sub(most)..upto]].map(Sha256::digest).concat()
    }
}

/// What a step read of a chat, up to the end of a line.
struct Part {
    begins: bool,
    at: u64,
    ends: Vec<u8>,
    /// What goes on from there.
    reader: String,
    /// It is read to its end.
    is_end: bool,
    /// What is known by now, also from a last line that hasn't ended.
    knows: Indexer,
    pieces: Vec<Piece>,
}
impl Part {
    fn of(mut text: Text, new: impl FnOnce() -> Indexer) -> Self {
        let (begins, before) = (text.from.is_none(), text.before);
        let (from, mut indexer) = text.from.take().unwrap_or_else(|| (0, new()));
        let end = text.bytes[before..].iter().rposition(|byte| *byte == b'\n').map(|at| before + at + 1);
        let end = end.unwrap_or(if text.is_all { before } else { text.bytes.len() });
        let (mut pieces, mut upto) = (vec![], before);
        for line in text.bytes[before..end].split_inclusive(|byte| *byte == b'\n') {
            if pieces.len() >= PIECES {
                break;
            }
            match line.strip_suffix(b"\n") {
                Some(line) => indexer.line(line, &mut pieces),
                None => indexer.is_in_a_long_line(),
            }
            upto += line.len();
        }
        let (is_end, reader) = (text.is_all && upto == end, indexer.state());
        // Its program may still write its last line. If it looks whole it counts, and is read again with what comes after it.
        let knows = match is_end.then(|| indexer.with_open_end(&text.bytes[end..])).flatten() {
            Some((knows, more)) => {
                pieces.extend(more);
                knows
            }
            None => indexer,
        };
        let at = from + (upto - before) as u64;
        Self { begins, at, ends: text.ends(at, upto), reader, is_end, knows, pieces }
    }
    fn chat(&self, file: &Listed, stamp: Stamp, begun_in: impl FnOnce() -> (Option<String>, Option<Owner>)) -> Chat {
        let (folder, owner) = begun_in();
        let (reader, written) = (self.knows.reader(), stamp.written / SECOND);
        let about = reader.about();
        Chat {
            conversation: about.conversation.clone().unwrap_or_else(|| file.conversation.clone()),
            owner,
            folder,
            title: reader.title().cloned(),
            model: about.model.clone().unwrap_or_default(),
            role: about.role.clone().unwrap_or_default(),
            started: about.started.unwrap_or(written),
            ended: about.ended.unwrap_or(written),
            turns: about.turns,
            work: about.work.clone(),
        }
    }
}

/// All pieces of a chat, just as the index would have them, from its file: for whoever opens it. `each` says whether they want more. The file
/// has to be the one that the index knew, and that very chat.
pub fn pieces(outside: &mut dyn Outside, file: &File, conversation: &str, mut each: impl FnMut(Piece) -> bool) -> Result<(), Refusal> {
    let folder = InFolder { harness: file.sign_in.harness, real: super::place(&file.folder)? };
    let mut unpacks =
        if file.is.path.ends_with(".zst") { Some(Unpacks::new(file.is.stamp).map_err(|why| Refusal::new(ErrorCode::NotReadable, format!("The chat can't be unpacked: {why}.")))?) } else { None };
    let (mut at, mut indexer) = (0, Indexer::new(folder.harness, file.is.stamp.written / SECOND, helper(&folder, &file.is).as_ref()));
    loop {
        if outside.cancelled() {
            return Err(Refusal::new(ErrorCode::Cancelled, "Reading the chat was stopped."));
        }
        let mut chat = outside.files().chat(&super::place(&file.is.path)?, &folder.real)?;
        let now = stamp_of(&chat.is()?);
        if now != file.is.stamp && (unpacks.is_some() || !now.may_go_on_from(&file.is.stamp)) {
            return Err(is_written());
        }
        let read = lines(0, |most| match &mut unpacks {
            None => chat.part(at, most).map(Some),
            Some(by) => match by.part(at, most, UNPACKS, |at, most| chat.part(at, most))? {
                Unpacked::Text(text) => Ok(Some(text)),
                Unpacked::NotYet => Ok(None),
                Unpacked::Broken => Err(Refusal::new(ErrorCode::NotReadable, "The file with this chat is damaged.")),
            },
        })?;
        let Some((bytes, is_all)) = read else { continue };
        let Part { at: upto, is_end, knows, pieces, .. } = Part::of(Text { from: Some((at, indexer)), bytes, before: 0, first: None, is_all }, || unreachable!("it goes on"));
        // (it says so itself in its first lines: what is there by now can be another one's)
        let is_it = knows.reader().about().conversation.as_ref().unwrap_or(&file.is.conversation) == conversation && knows.reader().is_a_persons() != Some(false);
        if !is_it || is_end && knows.reader().is_a_persons().is_none() {
            return Err(Refusal::new(ErrorCode::NotFound, "This chat isn't in its file any more."));
        }
        if !pieces.into_iter().all(&mut each) || is_end {
            return Ok(());
        }
        (at, indexer) = (upto, knows);
    }
}

/// What its place says of a chat that another one started.
fn helper(folder: &InFolder, file: &Listed) -> Option<Helper> {
    folder.harness.chat_at(folder.real.way_to(&super::place(&file.path).ok()?)?)?.helper
}
/// The folder that it says it was begun in, by its real name, and whose it is by that.
fn begun_in(files: &mut dyn Files, folder: &InFolder, file: &Listed, knows: &Indexer, mains: &Mains) -> (Option<String>, Option<Owner>) {
    let said = knows.reader().about().folder.clone();
    let Some(its) = said.or_else(|| copilot::folder_of_workspace(&beside(files, folder, file)?)) else { return (None, None) };
    let real = super::place(&its).ok().and_then(|its| files.at(&its, Last::Followed).ok());
    (real.map(|found| found.real.into()), whose(files, &its, mains))
}
/// What Copilot has said of a chat beside it, in whole lines.
fn beside(files: &mut dyn Files, folder: &InFolder, file: &Listed) -> Option<String> {
    let path = file.path.strip_suffix("/events.jsonl").filter(|_| folder.harness == Harness::Copilot)?;
    let mut beside = files.chat(&super::place(&format!("{path}/workspace.yaml")).ok()?, &folder.real).ok()?;
    let mut text = beside.part(0, BESIDE_MAX).ok()?;
    if text.len() == BESIDE_MAX {
        text.truncate(text.iter().rposition(|byte| *byte == b'\n')?);
    }
    String::from_utf8(text).ok()
}

/// Whose a chat is that was begun in this folder: as `memory::owner_of` says it. `None`: nobody can say.
pub fn whose(files: &mut dyn Files, folder: &str, mains: &Mains) -> Option<Owner> {
    Some(Owner::Project(mains.at(files, &super::place(folder).ok()?)?.into()))
}
