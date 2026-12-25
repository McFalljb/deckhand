//! One request: what it does, how far that has come, and so how it may end. Each part of this is set when it happens. All but
//! `left` is of this core, and since the last time that it could begin. What is stored of it isn't here: `store`.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

use deckhand_core::engine::testing::What as Left;
use deckhand_protocol::{
    command::Command,
    error::ErrorCode,
    id::RequestId,
    message::{Final, WithRefusal},
    number::Count,
};
use serde_json::Value;

use super::{Breach, store::View};
use crate::lane::{Does, What};

/// What a request says of another one, once it is done.
#[derive(Debug, Clone)]
pub enum About {
    Became(usize),
    /// The other can be refused with this from now on.
    Unwants(usize, ErrorCode),
    Agrees(usize, String),
}

pub struct Asked {
    pub id: RequestId,
    pub who: usize,
    pub command: Command,
    pub does: Vec<Does>,
    pub about: Option<About>,
    /// Why the core may refuse it, whenever it is sent.
    always: Vec<ErrorCode>,
    /// What whoever does the work may say of it, whatever was done by then.
    own_words: Vec<ErrorCode>,
    /// Which of the things that act have left the core. Nothing sets that back, and none leaves once more.
    left: BTreeSet<usize>,
    now: Now,
    /// How often it could begin.
    pub times: usize,
    /// The last end that was said of it, or stored, since it began.
    pub end: Option<Final>,
    /// The number of the last answer that was its end, as this core counts them.
    pub serial: Option<Count>,
    /// Its `result` is to come, and its `finished`.
    pub awaits: (bool, bool),
    /// Its client has read how it ended, or that nobody knows.
    pub is_heard: bool,
}
/// Since it could last begin.
#[derive(Debug, Clone, Default)]
struct Now {
    /// It was sent to this core, and nobody has said or stored its end.
    lives: bool,
    /// Somebody has, in this core.
    ended: bool,
    /// It has or had no link, so it can have ended without a word.
    is_alone: bool,
    /// Which of the things that it does have left. Of one beside it: that this has begun.
    begun: BTreeSet<usize>,
    /// Which are over, and whether they were done. A row: a commit had it.
    came: BTreeMap<usize, bool>,
    /// What the user has agreed to, as long as that is what would be lost.
    agreed: Option<String>,
    /// Nobody wants it any more, since before it was over. Whether something of it was acting then: what that brings counts.
    unwanted: Option<bool>,
    /// Why it may be refused, as the run brought it about.
    reasons: Vec<ErrorCode>,
    /// When it was sent, or something of it last left or came; and the how manieth thing that was in all the run.
    since: (u64, u64),
}

impl fmt::Display for Asked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = if let Command::TerminalSendText(it) = &self.command { it.text.as_str() } else { self.command.name().as_str() };
        write!(f, "{} ({text})", self.id)
    }
}

impl Asked {
    pub fn new(id: RequestId, who: usize, command: Command, does: Vec<Does>, about: Option<About>) -> Self {
        let (always, own_words, left, now, times, end, serial, awaits, is_heard) = Default::default();
        Self { id, who, command, does, about, always, own_words, left, now, times, end, serial, awaits, is_heard }
    }

    // ---- for a lane
    /// Whenever it is sent, this can be why it is refused.
    pub fn because(&mut self, code: ErrorCode) -> &mut Self {
        self.always.push(code);
        self
    }
    /// Whoever does the work can refuse it like that, whatever was done by then.
    pub fn in_own_words(&mut self, codes: impl IntoIterator<Item = ErrorCode>) -> &mut Self {
        self.own_words.extend(codes);
        self
    }
    /// It was sent to this core, and hasn't ended.
    pub fn lives(&self) -> bool {
        self.now.lives
    }
    /// It can have a question to the user open: it has something to lose, and nobody has agreed to that yet.
    pub fn may_ask(&self) -> bool {
        self.now.lives && self.now.agreed.is_none() && self.does.iter().any(|does| does.loses.is_some())
    }
    /// With which code it was refused.
    pub fn refused(&self) -> Option<ErrorCode> {
        self.end.as_ref().and_then(code)
    }

    // ---- why it may be refused
    /// The run has brought about that it can be refused with this. (Only what wants a worker or the window can miss it.)
    pub fn may_be(&mut self, code: ErrorCode) {
        let is_for = |which: fn(&Left) -> bool| self.does.iter().any(|does| matches!(&does.what, What::Acts(it) | What::Looks(it) if which(it)));
        let concerns = match code {
            ErrorCode::QueueFull => is_for(|it| !matches!(it, Left::Call(_))) || self.does.iter().any(|does| matches!(does.what, What::File { .. })),
            ErrorCode::NoWindow | ErrorCode::Gone => is_for(|it| matches!(it, Left::Call(_))),
            _ => true,
        };
        if concerns {
            self.reaches(code);
        }
    }
    /// One of its own limits is reached.
    pub fn reaches(&mut self, code: ErrorCode) {
        if !self.now.reasons.contains(&code) {
            self.now.reasons.push(code);
        }
    }
    /// That is over, and it goes on: it wasn't refused with this.
    pub fn is_not(&mut self, code: ErrorCode) {
        if self.surely_lives() {
            self.now.reasons.retain(|it| *it != code);
        }
    }

    // ---- what happens to it
    /// (If nobody heard its end, it can still be at what it was: then it ends for a reason that it had.)
    pub fn begins_anew(&mut self, since: (u64, u64)) {
        let reasons = if self.now.lives { std::mem::take(&mut self.now.reasons) } else { vec![] };
        self.now = Now { lives: true, reasons, since, ..Now::default() };
        // (what was said of the last time says nothing of this one)
        (self.end, self.serial) = (None, None);
        self.times += 1;
        self.is_heard = false;
    }
    pub fn core_ends(&mut self) {
        (self.now, self.awaits, self.serial) = Default::default();
    }
    /// The same, and its client would have heard it otherwise.
    pub fn surely_lives(&self) -> bool {
        self.now.lives && !self.now.is_alone
    }
    /// It has no link, so nobody hears it if it ends; or it has one again.
    pub fn is_alone(&mut self, is_alone: bool) {
        self.now.is_alone = is_alone;
    }
    /// Nobody answered it, and it has a link.
    pub fn lacks_a_result(&self) -> bool {
        self.awaits.0 && !self.now.is_alone
    }
    pub fn since(&self) -> (u64, u64) {
        self.now.since
    }
    pub fn moves(&mut self, since: (u64, u64)) {
        self.now.since = since;
    }
    /// The user says yes to these words. If they are out of date by now, the question is open again.
    pub fn is_agreed(&mut self, words: String, view: &View<'_>) {
        self.now.agreed = Some(words);
        if !self.does.iter().all(|does| self.may_lose(does, view)) {
            self.now.agreed = None;
        }
    }
    /// A cancel or a no was accepted, or its client was away for too long. `by_rights`: or whoever asked may do nothing any
    /// more, and then nothing that comes counts.
    pub fn is_unwanted(&mut self, by_rights: bool) {
        // (or all of it was done)
        if self.now.lives && self.now.unwanted.is_none() && !self.has_made(self.does.len() - 1) {
            let is_out = |nth: &usize| self.acts(*nth) && !self.does[*nth].beside && !self.now.came.contains_key(nth);
            self.now.unwanted = Some(!by_rights && self.now.begun.iter().any(is_out));
        }
    }
    pub fn unwanted(&self) -> bool {
        self.now.unwanted.is_some()
    }
    pub fn leaves(&mut self, nth: usize, since: (u64, u64)) {
        self.now.begun.insert(nth);
        if self.acts(nth) {
            self.left.insert(nth);
        }
        self.waits_since(nth, since);
    }
    pub fn came(&mut self, nth: usize, is_done: bool, since: (u64, u64)) {
        self.now.came.insert(nth, is_done);
        self.waits_since(nth, since);
    }
    /// (What it began beside itself has a time of its own.)
    fn waits_since(&mut self, nth: usize, since: (u64, u64)) {
        if !self.does[nth].beside {
            self.now.since = since;
        }
    }
    /// A commit says that it goes on, or that it is done: so what it does beside itself by then has begun.
    pub fn goes_on(&mut self) {
        let begun = |nth: &usize| self.does[*nth].beside && self.does[..*nth].iter().enumerate().all(|(at, does)| !does.must || self.has_made(at));
        let begun: Vec<_> = (0..self.does.len()).filter(|nth| begun(nth)).collect();
        self.now.begun.extend(begun);
    }
    pub fn ends(&mut self, how: Final) {
        self.is_over();
        self.now.ended = true;
        self.end = Some(how);
    }
    /// This core has said its end, or stored it.
    pub fn has_ended(&self) -> bool {
        self.now.ended
    }
    /// However that was.
    pub fn is_over(&mut self) {
        self.now.lives = false;
    }

    // ---- what it does
    fn acts(&self, nth: usize) -> bool {
        matches!(self.does[nth].what, What::Acts(_) | What::Runs(_) | What::File { .. })
    }
    pub fn has_made(&self, nth: usize) -> bool {
        self.now.came.get(&nth) == Some(&true)
    }
    /// Something was done that only this request does, since it began.
    pub fn did(&self) -> bool {
        self.now.begun.iter().any(|nth| self.acts(*nth)) || (0..self.does.len()).any(|nth| self.has_made(nth) && (self.acts(nth) || matches!(self.does[nth].what, What::Row { .. })))
    }
    /// Something of it acts, or has.
    pub fn has_left(&self) -> bool {
        !self.left.is_empty()
    }
    /// Which of the things that it does is the next to come.
    fn next(&self) -> Option<usize> {
        (0..self.does.len()).find(|nth| !self.has_made(*nth) && !self.does[*nth].beside && !matches!(self.does[*nth].what, What::Row { .. } | What::Nothing))
    }
    /// Something of it is out in the world, and hasn't come back.
    pub fn waits_for(&self, which: impl Fn(&What) -> bool) -> bool {
        self.now.lives && self.next().is_some_and(|nth| self.now.begun.contains(&nth) && which(&self.does[nth].what))
    }
    pub fn waits_for_a_worker(&self) -> bool {
        self.now.lives && self.next().is_some_and(|nth| !self.now.begun.contains(&nth) && matches!(self.does[nth].what, What::Acts(Left::Job(_)) | What::Looks(Left::Job(_)) | What::File { .. }))
    }
    /// What acts is the next to leave, or begins beside it.
    pub fn acts_next(&self, view: &View<'_>) -> bool {
        self.next().is_some_and(|nth| self.acts(nth) && self.may_lose(&self.does[nth], view)) || (0..self.does.len()).any(|nth| self.does[nth].beside && !self.left.contains(&nth))
    }
    /// Which of the things that it does this is, if that may leave now.
    pub fn wants(&self, left: &Left) -> Option<usize> {
        let beside = || (0..self.does.len()).find(|nth| self.does[*nth].beside && self.now.begun.contains(nth) && !self.left.contains(nth) && self.does[*nth].is(left));
        let next = self.next().filter(|nth| self.now.lives && !self.unwanted() && !self.now.begun.contains(nth) && !self.left.contains(nth) && self.does[*nth].is(left));
        next.or_else(beside)
    }
    /// Why it doesn't want what it does.
    pub fn why_not(&self, left: &Left) -> Option<&'static str> {
        let nth = self.does.iter().position(|does| does.is(left))?;
        Some(match () {
            () if self.now.begun.contains(&nth) || self.left.contains(&nth) => "whatever acts leaves once",
            () if !self.now.lives => "nothing begins of what is over",
            () if self.unwanted() => "nothing begins of what nobody wants any more",
            () => "one thing is done after the other",
        })
    }
    /// The nth thing leaves, or is written. (`view`: the store as it is just before.)
    pub fn begins(&self, nth: usize, view: &View<'_>) -> Result<(), Breach> {
        let does = &self.does[nth];
        let no = |rule| Err(self.breach(rule, does.kind()));
        let is_a_row = |does: &Does| matches!(does.what, What::Row { .. });
        if is_a_row(does) {
            if !self.now.lives {
                return no("nothing is written of what is over");
            }
            if self.now.unwanted == Some(false) && !does.anyway {
                return no("nothing is written of what nobody wants any more");
            }
        }
        // (rows can be written together. Whatever leaves finds those before it in the store.)
        let is_missing = |(at, before): (usize, &Does)| before.must && if is_a_row(before) { !is_a_row(does) && !before.is_shared() && before.is_in(view) != Some(true) } else { !self.has_made(at) };
        if !does.beside && self.does[..nth].iter().enumerate().any(is_missing) {
            return no("one thing is done after the other");
        }
        if self.may_lose(does, view) { Ok(()) } else { no("whatever is lost by it, the user has agreed to") }
    }
    /// Nothing is lost by it, or that is what the user agreed to last.
    fn may_lose(&self, does: &Does, view: &View<'_>) -> bool {
        let Some(lost) = does.loses.as_ref().and_then(|(table, key)| view.row(table, key)) else { return true };
        let lost: Value = serde_json::from_str(lost).expect("a row is JSON");
        let lost = lost.as_str().map_or(lost.to_string(), String::from);
        self.now.agreed.as_ref().is_some_and(|words| words.contains(&lost))
    }

    // ---- how it ends
    /// Each time that it is sent it has one `result`, unless it runs already. If that wasn't the end, one `finished` follows.
    pub fn is_told(&mut self, result: bool, is_end: bool) -> Result<(), Breach> {
        let awaits = std::mem::take(&mut self.awaits);
        if !(if result { awaits.0 } else { awaits.1 }) {
            return Err(self.breach(if result { "one result each time that it is sent" } else { "one end for one request" }, "answer"));
        }
        self.awaits.1 = !is_end;
        Ok(())
    }
    /// Whether what lives may end like this now. (`view`: the store with what is stored together with the end.)
    pub fn may_end(&self, end: &Final, view: &View<'_>) -> Result<(), &'static str> {
        match code(end) {
            Some(code) => self.may_be_refused(code),
            None if !self.is_made(view) => Err("what is said to be done is done"),
            None if self.now.unwanted == Some(false) && !self.does.iter().any(|does| does.anyway) => Err("what nobody wants any more isn't done"),
            None => Ok(()),
        }
    }
    /// A refusal has a reason that the run gave. Unless somebody says it in their own words, nothing was done then.
    fn may_be_refused(&self, code: ErrorCode) -> Result<(), &'static str> {
        let has_reason = self.always.contains(&code) || self.now.reasons.contains(&code);
        match code {
            _ if self.own_words.contains(&code) => Ok(()),
            ErrorCode::Interrupted if !self.did() => Err("whoever hears that nobody knows had something begun"),
            ErrorCode::Interrupted if self.always.is_empty() && self.now.reasons.is_empty() => Err("nobody knows only if something came between"),
            ErrorCode::Interrupted => Ok(()),
            // (nobody sends it again after that)
            ErrorCode::Cancelled | ErrorCode::Declined if has_reason => Ok(()),
            _ if self.did() => Err("whoever is refused had nothing done"),
            _ if has_reason => Ok(()),
            _ => Err("a refusal has a reason"),
        }
    }
    fn is_made(&self, view: &View<'_>) -> bool {
        self.does.iter().enumerate().all(|(nth, does)| {
            // (what others can take away is as it should be then, too)
            let is_so = if matches!(does.what, What::Row { .. }) { does.is_in(view).unwrap_or(does.is_shared()) } else { self.has_made(nth) };
            is_so || !does.must
        })
    }
    pub fn breach(&self, rule: &'static str, about: &'static str) -> Breach {
        let does: Vec<_> = self.does.iter().map(|it| &it.what).collect();
        Breach { rule, about, why: format!("{self}: {rule} ({about}). It does {does:?}, may always be refused with {:?}, its end was {:?}, and now: {:?}", self.always, self.end, self.now) }
    }
    pub fn breaks(&self, rule: &'static str, about: &'static str) -> ! {
        std::panic::panic_any(self.breach(rule, about))
    }
    /// How it stands, without its name: for the count of different situations.
    pub fn shape(&self) -> Vec<u8> {
        let Now { begun, came, agreed, unwanted, reasons, .. } = &self.now;
        let begun = begun.iter().map(|nth| 10 + *nth as u8);
        let came = came.iter().map(|(nth, done)| 20 + 2 * *nth as u8 + u8::from(*done));
        let rest = [self.does.len() as u8, reasons.len() as u8, u8::from(agreed.is_some()), unwanted.map_or(0, |acted| 1 + u8::from(acted))];
        begun.chain(came).chain(rest).collect()
    }
}
/// With which code that refuses it.
pub fn code(end: &Final) -> Option<ErrorCode> {
    if let Final::Refused(WithRefusal { refusal }) = end { Some(refusal.code()) } else { None }
}

impl Does {
    pub fn is(&self, left: &Left) -> bool {
        match (&self.what, left) {
            (What::Acts(what) | What::Looks(what), left) => what == left,
            (What::Runs(whose), Left::Start(arguments)) => arguments.contains(whose),
            (What::File { at, .. }, Left::Save(to)) => at == to,
            _ => false,
        }
    }
    pub fn kind(&self) -> &'static str {
        match self.what {
            What::Acts(Left::Call(_)) | What::Looks(Left::Call(_)) => "call",
            What::Acts(_) => "act",
            What::Looks(_) => "look",
            What::Runs(_) => "start",
            What::Row { .. } => "row",
            What::File { .. } => "save",
            What::Nothing => "nothing",
        }
    }
    pub fn is_shared(&self) -> bool {
        matches!(self.what, What::Row { shared: true, .. })
    }
    /// Whether the store has this row as it is to be. `None`: it has no such row, or this is none.
    fn is_in(&self, view: &View<'_>) -> Option<bool> {
        let What::Row { table, key, .. } = &self.what else { return None };
        view.row(table, key).map(|row| self.fits(row))
    }
    pub fn fits(&self, row: &str) -> bool {
        let What::Row { has, .. } = &self.what else { return false };
        let row: Value = serde_json::from_str(row).expect("a row is JSON");
        // (all these fields of it, or just this)
        match has {
            Value::Object(fields) => fields.iter().all(|(name, value)| row.get(name) == Some(value)),
            Value::Null => true,
            other => row == *other,
        }
    }
}
