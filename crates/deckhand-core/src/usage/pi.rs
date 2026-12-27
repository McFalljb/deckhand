//! What Pi used, from its chats: nobody is asked, as Pi writes the tokens and the price of each answer down.
//!
//! A worker goes through the folders in small steps. A file that nobody has written to since isn't read again, and of one that has only
//! grown only the rest is. **What is known of a file is known of one state of it:** a read that broke off counts for nothing, and what
//! isn't there any more goes. So each scan ends with all that is there now, and with the sums of that.
//!
//! The user's own chats lie right in a project's folder, and below that those of its helpers. Each of the two has its own bound, so that
//! many helpers never keep the user's chats out of the sums, nor the other way round.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fmt,
    sync::Arc,
    time::Duration,
};

use deckhand_files::{
    sqlite::memory::Stamp,
    transcript::{
        Harness, Object, Usage, parse,
        pi::{self, Line},
    },
};
use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    text::Wall,
};
use sha2::{Digest, Sha256};

use super::sums::{LONGEST, Run, Sums, Turn, sums};
use crate::{
    engine::io::{
        Effect, Outside, Pool, Work,
        files::{Files, Kind, Last, Page, Thing},
    },
    model::place::{Place, Way},
};

/// Things that one look takes in an account's projects, in all together. (Tests have few.)
const OWN_MAX: usize = if cfg!(test) { 60 } else { 80_000 };
/// The same below the projects' folders, newest first.
const HELPERS_MAX: usize = if cfg!(test) { 40 } else { 40_000 };
/// Things of a folder that a step looks at.
const ENTRIES: usize = if cfg!(test) { 7 } else { 4_000 };
/// Folders below a project's, one in the other.
const DEPTH: usize = 3;
/// What is larger isn't read at all.
const FILE_MAX: u64 = if cfg!(test) { 64 << 10 } else { 64 << 20 };
/// After so much a step is over.
const STEP: u64 = if cfg!(test) { 1 << 10 } else { 16 << 20 };
/// Whether a file has only grown, so much at its beginning says, and so much before the place that it was read to.
const BLOCK: u64 = 4 << 10;
const NAME_MAX: usize = 80;
/// A helper whose role nobody says.
const HELPER: &str = "subagent";

/// What is known of the chats, by their real paths.
pub type Chats = BTreeMap<Place, Arc<Chat>>;

/// One file, as far as it was read.
#[derive(Debug, Clone, PartialEq)]
pub struct Chat {
    stamp: Stamp,
    /// Up to the end of a line.
    at: u64,
    ends: [u8; 32],
    is_helpers: bool,
    /// As somebody in it says. That counts more than how its folder is called.
    role: Option<String>,
    role_by_place: Option<String>,
    /// Whose model it is that writes a summary: that of the answer before it, or the one that was chosen since.
    now: Option<(Arc<str>, Arc<str>)>,
    /// The first moment in it, and the last.
    span: Option<(i64, i64)>,
    turns: Vec<Turn>,
}
impl Chat {
    fn run(&self) -> Run<'_> {
        let took = self.span.map_or(0, |(first, last)| (last - first) as u64);
        Run { turns: &self.turns, role: self.is_helpers.then(|| self.role.as_ref().or(self.role_by_place.as_ref()).map_or(HELPER, |role| role)), took }
    }
    fn hears(&mut self, line: &[u8]) {
        // (what a program printed is most of a chat, and says nothing here)
        let text = String::from_utf8_lossy(line);
        let has = |word: &str| text.contains(word);
        let wants_role = self.is_helpers && self.role.is_none();
        if !(has("\"usage\"") || has("\"model_change\"") || wants_role && ["\"session\"", "\"custom\"", "\"system\"", "\"developer\"", "\"user\""].into_iter().any(has)) {
            return;
        }
        let Some(object) = parse(line) else { return };
        let written = object.get("timestamp").and_then(|at| at.as_str()?.trim().parse::<jiff::Timestamp>().ok()).map(jiff::Timestamp::as_millisecond);
        let line = pi::line(&object);
        // (the first line says when the chat was made, which can be long before its helper began)
        if !matches!(line, Line::Start(_)) {
            self.spans(written);
        }
        if wants_role {
            self.role = role(&object, &line);
        }
        match line {
            Line::Model { provider, model } => self.runs_on(provider, model),
            Line::Compacted { usage: Some(usage), .. } | Line::BranchSummary { usage: Some(usage) } => self.used(&usage, written),
            Line::Message(message) => {
                let Some(usage) = message.usage else { return };
                if message.provider.is_none_or(|it| it.trim().is_empty()) {
                    return;
                }
                self.runs_on(message.provider, message.model);
                let at = message.time.filter(|at| *at > 0).map(|at| at as i64);
                if usage != Usage::default() {
                    self.spans(at);
                }
                self.used(&usage, at.or(written));
            }
            _ => {}
        }
    }
    fn spans(&mut self, at: Option<i64>) {
        if let Some(at) = at {
            let (first, last) = self.span.unwrap_or((at, at));
            self.span = Some((first.min(at), last.max(at)));
        }
    }
    fn runs_on(&mut self, provider: Option<&str>, model: Option<&str>) {
        let name = |it: Option<&str>| super::limits::cut(it.unwrap_or_default().trim(), NAME_MAX).to_owned();
        let (provider, model) = (name(provider).to_lowercase(), name(model));
        let is_so = self.now.as_ref().is_some_and(|now| (&*now.0, &*now.1) == (&*provider, &*model));
        if !provider.is_empty() && !is_so {
            self.now = Some((provider.into(), model.into()));
        }
    }
    /// Without a moment of its own it was when somebody last wrote to the file.
    fn used(&mut self, usage: &Usage, at: Option<i64>) {
        let Some((provider, model)) = self.now.clone() else { return };
        let tokens = [usage.input, usage.output, usage.cache_read, usage.cache_write].into_iter().flatten().fold(0, u64::saturating_add);
        if tokens > 0 || usage.cost > 0.0 {
            let at = at.unwrap_or(self.stamp.written / 1_000_000);
            self.turns.push(Turn { at, provider, model, tokens, usd: usage.cost.min(1e9) });
        }
    }
}
/// Only whoever may say so: the chat's first line, an extension, or what the helper was told. **Never what a program printed or what it
/// says itself:** a helper that reads another one's instructions isn't that one.
fn role(object: &Object, line: &Line<'_>) -> Option<String> {
    match line {
        Line::Start(_) => pi::role_of(object),
        Line::Custom { data, .. } => pi::role_of((*data)?),
        Line::Instructions { role } => role.clone(),
        Line::Message(message) if message.is_user => message.texts().find_map(pi::active_agent),
        _ => None,
    }
}
/// The role that a helper's folder is named for.
fn role_by_place(sessions: &Place, file: &Place) -> Option<String> {
    // (each run of a helper has a folder: this one is as good as that)
    let run = file.folder()?.inside("run-0/session.jsonl")?;
    let named = Harness::Pi.chat_at(sessions.way_to(&run)?)?;
    Some(named.helper?.role?.to_string())
}

/// One look at all chats: it goes from one step to the next with the job itself.
#[derive(PartialEq)]
pub struct Scan {
    now: Wall,
    /// Of each account, as it is configured. They are looked into one after the other.
    folders: Vec<Place>,
    before: Arc<Chats>,
    /// The folder that is looked into now, where it really is.
    sessions: Option<Place>,
    /// The folders that are left of the user's own chats. The depth: 0 for the one with the projects.
    own: VecDeque<(Place, usize, Option<Way>)>,
    /// Those of helpers: by when something in it was made, and how deep it lies.
    helpers: BTreeSet<(i64, Place, usize)>,
    /// The rest of the one that is looked into.
    rest: Option<(Place, usize, Way)>,
    seen: [usize; 2],
    /// What is to be read, and whether it is a helper's.
    reads: VecDeque<(Place, bool)>,
    found: Chats,
}
/// (Without a path in it: this ends in logs.)
impl fmt::Debug for Scan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PiUsage({} chats, {} to read)", self.found.len(), self.reads.len())
    }
}
#[derive(Debug)]
pub enum Came {
    Goes(Box<Scan>),
    Through { chats: Chats, sums: Sums },
}
impl Work for Box<Scan> {
    type Made = Came;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(120);
    fn work(mut self, outside: &mut dyn Outside) -> Result<Came, Refusal> {
        let is_through = self.step(outside)?;
        if outside.cancelled() {
            return Err(Refusal::new(ErrorCode::Cancelled, "Looking for what Pi used was stopped."));
        }
        if !is_through {
            return Ok(Came::Goes(self));
        }
        let sums = sums(self.found.values().map(|chat| chat.run()), self.now, outside.midnight(self.now));
        Ok(Came::Through { chats: self.found, sums })
    }
}
impl Scan {
    /// `before`: what the last look found.
    pub fn of(folders: Vec<Place>, before: Arc<Chats>, now: Wall) -> Box<Self> {
        let (own, helpers, reads) = (VecDeque::new(), BTreeSet::new(), VecDeque::new());
        Box::new(Self { now, folders, before, sessions: None, own, helpers, rest: None, seen: [0; 2], reads, found: Chats::new() })
    }
    /// Whether there is nothing left to do.
    fn step(&mut self, outside: &mut dyn Outside) -> Result<bool, Refusal> {
        if !self.reads.is_empty() {
            self.reads_some(outside);
        } else if !self.own.is_empty() {
            self.looks_at_own(outside.files())?;
        } else if self.rest.is_some() || !self.helpers.is_empty() {
            self.looks_at_helpers(outside.files());
        } else if let Some(folder) = self.folders.pop() {
            // (many have the folder of their chats elsewhere)
            let found = outside.files().at(&folder, Last::Followed)?;
            self.own.extend(found.is.filter(|is| is.kind == Kind::Folder).map(|_| (found.real.clone(), 0, None)));
            (self.sessions, self.seen) = (Some(found.real), [0; 2]);
        } else {
            return Ok(true);
        }
        Ok(false)
    }
    /// So many more things may be looked at, of the user's own (0) or of helpers.
    fn room(&self, whose: usize) -> usize {
        ENTRIES.min([OWN_MAX, HELPERS_MAX][whose] - self.seen[whose])
    }
    fn looks_at_own(&mut self, files: &mut dyn Files) -> Result<(), Refusal> {
        let (folder, depth, after) = self.own.pop_front().expect("there is one");
        let Page { entries, more } = match files.page(&folder, after.as_ref(), self.room(0)) {
            Ok(page) => page,
            // (a project can go meanwhile. But without the folder of all of them nobody knows anything.)
            Err(why) if depth == 0 => return Err(why),
            Err(_) => return Ok(()),
        };
        self.seen[0] += entries.len();
        for (name, is) in entries {
            let Some(path) = visible(&folder, &name) else { continue };
            match (is.kind, depth) {
                (Kind::Folder, 0) => self.own.push_back((path, 1, None)),
                (Kind::Folder, _) => drop(self.helpers.insert((is.written, path, 1))),
                (Kind::File, 1) => self.found(path, &is, false),
                _ => {}
            }
        }
        if let Some(more) = more {
            self.own.push_front((folder, depth, Some(more)));
        }
        if self.room(0) == 0 {
            self.own.clear();
        }
        Ok(())
    }
    /// The newest folder that is left, wherever it lies: if there is too much, it is what is old that isn't seen.
    fn looks_at_helpers(&mut self, files: &mut dyn Files) {
        let next = self.rest.take().map(|(folder, depth, after)| (folder, depth, Some(after)));
        let next = next.or_else(|| self.helpers.pop_last().map(|(_, folder, depth)| (folder, depth, None)));
        let (folder, depth, after) = next.expect("there is one");
        let Ok(Page { entries, more }) = files.page(&folder, after.as_ref(), self.room(1)) else { return };
        self.seen[1] += entries.len();
        for (name, is) in entries {
            let Some(path) = visible(&folder, &name) else { continue };
            match is.kind {
                Kind::Folder if depth < DEPTH => drop(self.helpers.insert((is.written, path, depth + 1))),
                Kind::File => self.found(path, &is, true),
                _ => {}
            }
        }
        self.rest = more.map(|more| (folder, depth, more));
        if self.room(1) == 0 {
            (self.rest, self.helpers) = (None, BTreeSet::new());
        }
    }
    /// A file. If there is a chat in it that can count, it is read, unless it is known as it is.
    fn found(&mut self, path: Place, is: &Thing, is_helpers: bool) {
        let is_too_old = is.written / 1_000_000 < self.now.ms() - LONGEST;
        if !path.name().ends_with(".jsonl") || is.size == 0 || is.size > FILE_MAX || is_too_old {
            return;
        }
        match self.before.get(&path).filter(|chat| chat.stamp == stamp_of(is)) {
            Some(chat) => drop(self.found.insert(path, chat.clone())),
            None => self.reads.push_back((path, is_helpers)),
        }
    }
    fn reads_some(&mut self, outside: &mut dyn Outside) {
        let sessions = self.sessions.clone().expect("they are in it");
        let mut room = STEP;
        while room > 0
            && !outside.cancelled()
            && let Some((path, is_helpers)) = self.reads.pop_front()
        {
            // (what can't be read whole counts for nothing now, and the next look tries it again)
            if let Ok((chat, read)) = reads(outside.files(), &sessions, &path, is_helpers, self.before.get(&path)) {
                room = room.saturating_sub(read.max(1));
                self.found.insert(path, Arc::new(chat));
            }
        }
    }
}
/// `None`: it is hidden, isn't a chat's, or its name isn't text.
fn visible(folder: &Place, name: &Way) -> Option<Place> {
    let text = name.text()?;
    (!text.starts_with('.') && text != "subagent-artifacts").then(|| name.from(folder))?
}
fn stamp_of(is: &Thing) -> Stamp {
    Stamp { disk: is.id.dev, file: is.id.ino, size: is.size, written: is.written }
}

fn ends(part: &mut dyn FnMut(u64, u64) -> Result<Vec<u8>, Refusal>, at: u64) -> Result<[u8; 32], Refusal> {
    let first = part(0, BLOCK.min(at))?;
    Ok(Sha256::new().chain_update(first).chain_update(part(at.saturating_sub(BLOCK), at)?).finalize().into())
}
/// A chat as it is in one state of its file, and so many bytes were read for that. A last line without its end is still being written.
fn reads(files: &mut dyn Files, sessions: &Place, path: &Place, is_helpers: bool, before: Option<&Arc<Chat>>) -> Result<(Chat, u64), Refusal> {
    let is_written = || Refusal::new(ErrorCode::Busy, "Somebody is writing this chat anew.");
    let mut file = files.chat(path, sessions)?;
    let stamp = stamp_of(&file.is()?);
    if stamp.size > FILE_MAX {
        return Err(Refusal::new(ErrorCode::TooLarge, "This chat is too large."));
    }
    let mut part = |from: u64, upto: u64| match file.part(from, (upto - from) as usize) {
        Ok(bytes) if bytes.len() as u64 == upto - from => Ok(bytes),
        Ok(_) => Err(is_written()),
        Err(why) => Err(why),
    };
    let known = match before.filter(|chat| stamp.may_go_on_from(&chat.stamp)) {
        Some(chat) if ends(&mut part, chat.at)? == chat.ends => Some(Chat { stamp, ..Chat::clone(chat) }),
        _ => None,
    };
    let mut chat = known.unwrap_or_else(|| {
        let role_by_place = role_by_place(sessions, path).filter(|_| is_helpers);
        Chat { stamp, at: 0, ends: [0; 32], is_helpers, role: None, role_by_place, now: None, span: None, turns: vec![] }
    });
    let bytes = part(chat.at, stamp.size)?;
    let whole = bytes.iter().rposition(|byte| *byte == b'\n').map_or(0, |at| at + 1);
    bytes[..whole].split(|byte| *byte == b'\n').for_each(|line| chat.hears(line));
    chat.at += whole as u64;
    chat.ends = ends(&mut part, chat.at)?;
    let then = stamp_of(&file.is()?);
    if then != stamp && !then.may_go_on_from(&stamp) {
        return Err(is_written());
    }
    Ok((chat, bytes.len() as u64))
}
