//! The book: what each request does, and what happened to it, in its order (`Was`). The world says what left the core, what was
//! stored and what was said, and its client says what it has. Nothing in it is the core's word, and nothing is a guess. (Only of
//! two requests that want the very same does the core say which one it did something for, and which one its question is about.)
//!
//! **What may be said of a request now** stands in one place, `Asked::may`: for an answer, for the reply to `request.outcome`,
//! and for doing it once more. It is worked out from the record each time, and names what it misses.
//!
//! | What is said | When it is right |
//! |---|---|
//! | its end, for the first time | *done:* all that it does has come, and nobody had said no before the last of it left. *Refused:* nothing of it was done, and the run gave that reason; or whoever does the work says it in their own words |
//! | its end once more | it is the first one, whole, whatever was said in between. Only after *nobody knows* another can come: from an older store that still has it, or from one that never heard that it was let go of |
//! | it still runs | it was sent to this core, which hasn't said its end |
//! | it never ran; it is done anew | nothing of it was ever done. If they were told that nobody knows: the store never heard that it was let go of (`NotLetGo`, and then `CoreEnded`) |
//! | its answer isn't kept | nothing gives a reason for that yet. It would be a secret, or an answer that is too large |
//! | nobody knows, and it was over | **one of four:** its client said that it has this very answer (`Has`); nobody came for it for an hour, or a limit has a name (`LetGo`); the store is an older one, without this commit (`CoreEnded::lacks`); this commit failed, and the core ended before it was done again (`NotWritten`) |
//! | nobody knows, and it wasn't over | the core ended while something of it had left or was the next to leave (`CoreEnded`); or something of it was done, and the run gave a reason against the rest |
//! | nobody knows, and it had done nothing | the store can't tell it from one that was let go of: a later one of its client was (`Passed`), or the store is an older one |

use std::{collections::BTreeMap, fmt};

use deckhand_core::engine::testing::What as Left;
use deckhand_protocol::{
    command::{Command, desk::RequestOutcomeReply},
    error::{ErrorCode, Refusal},
    id::RequestId,
    message::Final,
    number::Count,
};
use serde_json::Value;

use crate::lane::{Does, What};

#[cfg(test)]
mod tests;

/// Rows by their table and their key, as they are in the store.
pub type Store = BTreeMap<(String, String), String>;

/// One thing that happened to a request.
#[derive(Debug, Clone, PartialEq)]
pub enum Was {
    /// Its client sent it. `anew`: it wasn't running, and nothing of it had ever been done, so it may begin with this.
    Sent {
        anew: bool,
    },
    /// So much of what it does left the core: the nth thing.
    Left(usize),
    /// That is over, and all of it was done, or not. Of a row: the store has it, or hasn't any more.
    Came(usize, bool),
    /// The user is asked first, and agreed to these words.
    Asks,
    Agreed(String),
    /// A cancel or a no was accepted, or whoever asked may do nothing any more.
    Unwanted {
        by_rights: bool,
    },
    /// The first time that somebody said how it ended.
    End(End),
    /// They were told that nobody knows, or that it never ran.
    Unknown,
    NeverRan,
    /// Its client really said that it has the last answer to it.
    Has,
    /// Nobody had a link for it for an hour, or its answer was the oldest of too many.
    LetGo,
    /// A later request of the same client was let go of, and the store only knows up to which.
    Passed,
    /// A commit that had to say something of it failed, or one that says that it was let go of.
    NotWritten,
    NotLetGo,
    /// The store has it. Or a later commit had nothing of it any more, for it was undone.
    Written,
    NotOwed,
    /// `older`: the next one has an older store. `lacks`: what that one says of this request is older, too.
    CoreEnded {
        older: bool,
        lacks: bool,
    },
}
#[derive(Debug, Clone, PartialEq)]
pub enum End {
    /// With its reply, if that is still there.
    Done(Option<Value>),
    Refused(Refusal),
}
impl End {
    pub fn code(&self) -> Option<ErrorCode> {
        if let Self::Refused(it) = self { Some(it.code()) } else { None }
    }
}
impl From<&Final> for End {
    fn from(it: &Final) -> Self {
        match it {
            Final::Ok(it) => Self::Done(Some(value(&it.reply))),
            Final::Refused(it) => Self::Refused(it.refusal.clone()),
        }
    }
}
/// What somebody says of a request.
#[derive(Debug)]
pub enum Says {
    End(End),
    Runs,
    NeverRan,
    NobodyKnows,
}
impl From<&RequestOutcomeReply> for Says {
    fn from(it: &RequestOutcomeReply) -> Self {
        match it {
            RequestOutcomeReply::Done(it) => Self::End(End::Done(value(&it.answer).get("reply").cloned())),
            RequestOutcomeReply::Refused(it) => Self::End(End::Refused(it.refusal.clone())),
            RequestOutcomeReply::Running(_) => Self::Runs,
            RequestOutcomeReply::NotRun(_) => Self::NeverRan,
            RequestOutcomeReply::Unknown(_) => Self::NobodyKnows,
        }
    }
}
fn value(it: &impl serde::Serialize) -> Value {
    serde_json::to_value(it).expect("it was JSON")
}

/// A rule that was broken, and by what kind of thing: the same two are the same mistake.
#[derive(Debug, Clone, PartialEq)]
pub struct Breach {
    pub rule: &'static str,
    pub about: &'static str,
    pub why: String,
}
pub fn breaks(rule: &'static str, about: &'static str, why: impl Into<String>) -> ! {
    std::panic::panic_any(Breach { rule, about, why: why.into() })
}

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
    record: Vec<Was>,
    /// Why the core may refuse it whenever it is sent; at first, before anything is done; and as the run brought it about.
    always: Vec<ErrorCode>,
    pub at_first: Vec<ErrorCode>,
    reasons: Vec<ErrorCode>,
    /// What whoever does the work may say of it, whatever was done by then.
    pub says: Vec<ErrorCode>,
    /// When it was sent, or something of it last left or came; and the how manieth thing that was in all the run.
    pub since: (u64, u64),
    /// Its `result` is to come, and its `finished`.
    pub awaits: (bool, bool),
    /// The last answer to it, as this core counts them.
    pub serial: Option<Count>,
    /// It has no link, so nobody hears it if this ends.
    pub is_alone: bool,
    /// Its client has read how it ended, or that nobody knows.
    pub is_heard: bool,
}
impl fmt::Display for Asked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = if let Command::TerminalSendText(it) = &self.command { it.text.as_str() } else { self.command.name().as_str() };
        write!(f, "{} ({text})", self.id)
    }
}

impl Asked {
    pub fn new(id: RequestId, who: usize, command: Command, does: Vec<Does>, about: Option<About>) -> Self {
        let (record, always, at_first, reasons, says, since, awaits, serial, is_alone, is_heard) = Default::default();
        Self { id, who, command, does, about, record, always, at_first, reasons, says, since, awaits, serial, is_alone, is_heard }
    }
    /// For a lane: whenever it is sent, this can be why it is refused.
    pub fn because(&mut self, code: ErrorCode) {
        self.always.push(code);
    }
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
        if !self.reasons.contains(&code) {
            self.reasons.push(code);
        }
    }
    /// That is over, and it goes on: it wasn't refused with this.
    pub fn is_not(&mut self, code: ErrorCode) {
        if self.surely_lives() {
            self.reasons.retain(|it| *it != code);
        }
    }

    // ---- the record
    pub fn notes(&mut self, was: Was) {
        if matches!(was, Was::CoreEnded { .. }) {
            (self.awaits, self.serial) = Default::default();
        }
        self.record.push(was);
    }
    /// It is sent, for the first time or once more.
    pub fn is_sent(&mut self, reasons: &[ErrorCode], since: (u64, u64)) {
        let (lives, runs) = (!self.is_new() && self.lives(), !self.is_new() && self.surely_lives());
        let anew = !runs && !self.did();
        if !runs {
            // (one that was let go of can still be at its work: then its end is the only answer)
            self.awaits = (true, lives);
        }
        if anew {
            // (what nobody has said yet can be written down, with the reason that it had)
            let is_said = self.record.iter().any(|it| matches!(it, Was::End(_) | Was::Unknown | Was::NeverRan));
            if is_said {
                self.reasons.clear();
            }
            (self.is_heard, self.is_alone, self.since) = (false, false, since);
            reasons.iter().for_each(|code| self.may_be(*code));
        }
        self.record.push(Was::Sent { anew });
    }
    /// It wasn't sent yet.
    pub fn is_new(&self) -> bool {
        self.record.is_empty()
    }
    /// From the last time on that it was sent and could begin.
    fn now(&self) -> &[Was] {
        &self.record[self.began()..]
    }
    /// How often it could begin.
    pub fn times(&self) -> usize {
        self.record.iter().filter(|it| **it == Was::Sent { anew: true }).count()
    }
    fn began(&self) -> usize {
        self.record.iter().rposition(|it| *it == Was::Sent { anew: true }).expect("it is sent before anything else")
    }
    /// It was sent to this core, and nobody has said its end.
    pub fn lives(&self) -> bool {
        let last = self.record.iter().rev().find(|it| matches!(it, Was::Sent { anew: true } | Was::End(_) | Was::Unknown | Was::NeverRan | Was::CoreEnded { .. }));
        matches!(last, Some(Was::Sent { .. }))
    }
    /// The same, and its client would have heard it otherwise.
    pub fn surely_lives(&self) -> bool {
        self.lives() && !self.is_alone && !self.now().contains(&Was::LetGo)
    }
    /// It can have a question to the user open, for it has something to lose and nobody has agreed to that yet.
    pub fn may_ask(&self) -> bool {
        let word = self.now().iter().rev().find(|it| matches!(it, Was::Asks | Was::Agreed(_)));
        self.lives() && self.does.iter().any(|does| does.loses.is_some()) && !matches!(word, Some(Was::Agreed(_)))
    }
    /// The user says yes to these words. If they are out of date by now, the user is asked again at once.
    pub fn is_agreed(&mut self, words: String, store: &Store) {
        self.notes(Was::Agreed(words));
        if !self.does.iter().all(|does| self.may_lose(does, store)) {
            self.notes(Was::Asks);
        }
    }
    /// Nothing is lost by it, or that is what the user agreed to last.
    fn may_lose(&self, does: &Does, store: &Store) -> bool {
        let Some(lost) = does.loses.as_ref().and_then(|(table, key)| store.get(&(table.to_string(), key.clone()))) else { return true };
        let lost: Value = serde_json::from_str(lost).expect("a row is JSON");
        let lost = lost.as_str().map_or(lost.to_string(), String::from);
        let last = self.now().iter().rev().find_map(|it| if let Was::Agreed(words) = it { Some(words) } else { None });
        last.is_some_and(|words| words.contains(&lost))
    }
    fn acts(&self, nth: usize) -> bool {
        matches!(self.does[nth].what, What::Acts(_) | What::Runs(_) | What::File { .. })
    }
    fn has_begun(&self, nth: usize) -> bool {
        self.now().iter().any(|it| matches!(it, Was::Left(of) if *of == nth))
    }
    pub fn has_made(&self, nth: usize) -> bool {
        has_made(self.now(), nth)
    }
    /// The rows that it wrote once are there again, or aren't.
    pub fn has_rows(&mut self, store: &Store) {
        for nth in 0..self.does.len() {
            let is_there = self.does[nth].is_in(store) == Some(true);
            if self.record.contains(&Was::Came(nth, true)) && matches!(self.does[nth].what, What::Row { shared: false, .. }) && is_there != self.has_made(nth) {
                self.record.push(Was::Came(nth, is_there));
            }
        }
    }
    /// Something was done that only this request does, whenever that was.
    pub fn did(&self) -> bool {
        self.did_in(&self.record)
    }
    fn did_in(&self, record: &[Was]) -> bool {
        record.iter().any(|it| match it {
            Was::Left(nth) => self.acts(*nth),
            Was::Came(nth, done) => *done && (self.acts(*nth) || matches!(self.does[*nth].what, What::Row { .. })),
            // (a no counts also if the disk is full. Then only this core knows of it, and what a later one writes isn't that.)
            Was::End(End::Done(_)) => {
                let mut cores = record.split(|it| matches!(it, Was::CoreEnded { .. }));
                matches!(self.about, Some(About::Unwants(..) | About::Agrees(..))) && cores.any(|core| core.contains(it) && core.contains(&Was::Written))
            }
            _ => false,
        })
    }
    /// A commit had something of it, so it can be let go of.
    pub fn has_a_record(&self) -> bool {
        self.record.iter().any(|it| matches!(it, Was::Written | Was::NotWritten))
    }
    /// What this core has heard of it.
    fn in_this_core(&self, was: &Was) -> bool {
        self.record.iter().rev().take_while(|it| !matches!(it, Was::CoreEnded { .. })).any(|it| it == was)
    }
    /// The store has something of it, or this core has it and couldn't store it yet.
    fn is_kept(&self) -> bool {
        self.record.contains(&Was::Written) || self.in_this_core(&Was::NotWritten)
    }
    /// This core has let go of it, whether or not the store knows.
    pub fn is_let_go(&self) -> bool {
        self.in_this_core(&Was::LetGo)
    }
    /// The first of the things that it does which had still to come by then.
    fn next(&self, now: &[Was]) -> Option<usize> {
        (0..self.does.len()).find(|nth| !has_made(now, *nth) && !matches!(self.does[*nth].what, What::Row { .. } | What::Nothing))
    }
    /// Something of it is out in the world, and hasn't come back.
    pub fn waits_for(&self, which: impl Fn(&What) -> bool) -> bool {
        self.lives() && self.next(self.now()).is_some_and(|nth| self.has_begun(nth) && which(&self.does[nth].what))
    }
    pub fn waits_for_a_worker(&self) -> bool {
        self.next(self.now()).is_some_and(|nth| !self.has_begun(nth) && matches!(self.does[nth].what, What::Acts(Left::Job(_)) | What::Looks(Left::Job(_)) | What::File { .. }))
    }
    /// Nobody wants it any more, since before it was over. Whether something of it was acting then: what that brings still counts.
    pub fn unwanted(&self) -> Option<bool> {
        let now = self.now();
        let (at, by_rights) = now.iter().enumerate().find_map(|(at, it)| match it {
            Was::Unwanted { by_rights } => Some((at, *by_rights)),
            Was::LetGo => Some((at, false)),
            _ => None,
        })?;
        // (or all of it had been done)
        if self.over_at(now).is_some_and(|over| over < at) || now[..at].contains(&Was::Came(self.does.len() - 1, true)) {
            return None;
        }
        let is_out = |nth: &usize| self.acts(*nth) && now[..at].contains(&Was::Left(*nth)) && !now[..at].iter().any(|it| matches!(it, Was::Came(of, _) if of == nth));
        Some(!by_rights && (0..self.does.len()).any(|nth| is_out(&nth)))
    }

    // ---- what it does
    /// Which of the things that it does this is, if that is the next one to leave.
    pub fn wants(&self, left: &Left) -> Option<usize> {
        self.next(self.now()).filter(|nth| self.lives() && self.unwanted().is_none() && !self.has_begun(*nth) && self.does[*nth].is(left))
    }
    /// Why it doesn't want what it does.
    pub fn why_not(&self, left: &Left) -> Option<&'static str> {
        let nth = self.does.iter().position(|does| does.is(left))?;
        Some(match () {
            () if self.has_begun(nth) => "whatever acts leaves once",
            () if !self.lives() => "nothing begins of what is over",
            () if self.unwanted().is_some() => "nothing begins of what nobody wants any more",
            () => "one thing is done after the other",
        })
    }
    /// The nth thing leaves, or is written, in this store.
    pub fn begins(&self, nth: usize, store: &Store) -> Result<(), Breach> {
        let does = &self.does[nth];
        let no = |rule| Err(self.breach(rule, does.kind()));
        self.never_ran(self.began()).or_else(no)?;
        if matches!(does.what, What::Row { .. }) {
            if !self.lives() {
                return no("nothing is written of what is over");
            }
            if self.unwanted() == Some(false) && !does.anyway {
                return no("nothing is written of what nobody wants any more");
            }
            let before = self.does[..nth].iter().enumerate().find(|(at, does)| does.must && !self.has_made(*at) && !matches!(does.what, What::Row { .. }));
            if before.is_some() {
                return no("one thing is done after the other");
            }
        }
        if self.may_lose(does, store) { Ok(()) } else { no("whatever is lost by it, the user has agreed to") }
    }

    // ---- what is said of it
    /// Each time that it is sent it has one `result`, unless it runs already. If that wasn't the end, one `finished` follows.
    pub fn is_told(&mut self, result: bool, is_end: bool) -> Result<(), Breach> {
        let awaits = std::mem::take(&mut self.awaits);
        if !(if result { awaits.0 } else { awaits.1 }) {
            return Err(self.breach(if result { "one result each time that it is sent" } else { "one end for one request" }, "answer"));
        }
        self.awaits.1 = !is_end;
        Ok(())
    }
    /// Whether that may be said of it now. If not: which rule it breaks.
    pub fn may(&self, says: &Says, store: &Store) -> Result<(), Breach> {
        let (about, said) = match says {
            Says::Runs => ("runs", if self.lives() { Ok(()) } else { Err("it runs only in the core that it was sent to, until its end") }),
            Says::NeverRan if self.surely_lives() => ("never ran", Err("what this core has still to end isn't said to have never run")),
            Says::NeverRan => ("never ran", self.never_ran(self.record.len())),
            Says::NobodyKnows if self.surely_lives() => ("unknown", Err("what this core has still to end isn't unknown")),
            Says::NobodyKnows if self.end().is_some_and(is_unknown) => ("unknown", Ok(())),
            // (that is the refusal `interrupted`)
            Says::NobodyKnows if self.end().is_none() => ("unknown", self.may_be_refused(ErrorCode::Interrupted)),
            Says::NobodyKnows => ("unknown", self.nobody_knows().map(drop).ok_or(KNOWN)),
            Says::End(end) => (if end.code().is_some() { "refused" } else { "done" }, self.may_end(end, store)),
        };
        said.map_err(|rule| {
            let breach = self.breach(rule, about);
            Breach { why: format!("{says:?} of {}", breach.why), ..breach }
        })
    }
    fn may_end(&self, end: &End, store: &Store) -> Result<(), &'static str> {
        let had = |all: &[Was]| all.iter().any(|it| matches!(it, Was::End(before) if before == end));
        match self.end() {
            Some(before) if before == end => Ok(()),
            Some(_) if is_unknown(end) => self.nobody_knows().map(drop).ok_or(KNOWN),
            Some(_) => Err("its end is always the same, whole"),
            // (it was refused so before, and nothing was done. That can have been written down, or this core still owes it.)
            None if had(&self.record) && self.is_kept() && !is_unknown(end) => Ok(()),
            None => match end {
                End::Done(None) => Err("its answer is there, and nothing says why it isn't kept"),
                End::Done(Some(_)) if !self.is_made(store) => Err("what is said to be done is done"),
                End::Done(Some(_)) if self.unwanted() == Some(false) && !self.does.iter().any(|does| does.anyway) => Err("what nobody wants any more isn't done"),
                End::Done(Some(_)) => Ok(()),
                End::Refused(why) => self.may_be_refused(why.code()),
            },
        }
    }
    /// A refusal has a reason that the run gave. Unless somebody says it in their own words, nothing was done then.
    fn may_be_refused(&self, code: ErrorCode) -> Result<(), &'static str> {
        let has_reason = [&self.always, &self.at_first, &self.reasons].iter().any(|all| all.contains(&code));
        match code {
            _ if self.says.contains(&code) => Ok(()),
            ErrorCode::Interrupted if self.nobody_knows().is_some() => Ok(()),
            ErrorCode::Interrupted if self.ends_with_a_row() && self.last_came(self.now()).is_some() => Err(KNOWN),
            ErrorCode::Interrupted if !self.did() => Err("whoever hears that nobody knows had something begun"),
            ErrorCode::Interrupted if self.always.is_empty() && self.reasons.is_empty() => Err("nobody knows only if something came between"),
            ErrorCode::Interrupted => Ok(()),
            // (nobody sends it again after that)
            ErrorCode::Cancelled | ErrorCode::Declined if has_reason => Ok(()),
            _ if self.did() => Err("whoever is refused had nothing done"),
            _ if has_reason => Ok(()),
            _ => Err("a refusal has a reason"),
        }
    }
    /// Whether that was so until then.
    fn never_ran(&self, until: usize) -> Result<(), &'static str> {
        let record = &self.record[..until];
        if self.did_in(record) {
            return Err("what did something isn't said to have never run, nor done once more");
        }
        let word = record.iter().rposition(|it| matches!(it, Was::Unknown | Was::NeverRan) || matches!(it, Was::End(end) if is_unknown(end)));
        let was_unsure = word.filter(|at| record[*at] != Was::NeverRan);
        if was_unsure.is_none_or(|from| (from..until).any(|at| self.never_heard(at))) { Ok(()) } else { Err("of what nobody knew before, nobody says that it never ran, nor does it once more") }
    }
    /// The core ends there, and its store never heard that the request was let go of.
    fn never_heard(&self, at: usize) -> bool {
        matches!(self.record[at], Was::CoreEnded { .. }) && owes(&self.record[..at], &Was::NotLetGo)
    }
    /// The entry that says why nobody can tell what became of it. If nothing has come of the last time that it was sent, what
    /// was before that counts still.
    pub fn nobody_knows(&self) -> Option<&Was> {
        let mut until = self.record.len();
        while let Some(from) = self.record[..until].iter().rposition(|it| *it == Was::Sent { anew: true }) {
            if let Some(reason) = self.is_lost(&self.record[from..]) {
                return Some(reason);
            }
            // (the same refusal once more is nothing new, nor is what a later core writes of the time before)
            let is_new = |it: &Was| match it {
                Was::Left(_) | Was::Came(..) | Was::Written | Was::NotWritten | Was::NeverRan => true,
                Was::End(end) => !is_unknown(end) && !self.record[..from].contains(it),
                _ => false,
            };
            if self.record[from..until].iter().take_while(|it| !matches!(it, Was::CoreEnded { .. })).any(is_new) {
                break;
            }
            until = from;
        }
        let of_any = |it: &&Was| matches!(it, Was::Passed | Was::CoreEnded { older: true, .. });
        if self.did() { None } else { self.record.iter().find(of_any) }
    }
    /// The same, from one time on that it was sent. (What was so before its end was known and said is no reason.)
    fn is_lost<'a>(&self, now: &'a [Was]) -> Option<&'a Was> {
        let said = now.iter().rposition(|it| matches!(it, Was::End(end) if !is_unknown(end)));
        let over = self.over_at(now);
        let reasons = now.iter().enumerate().skip(said.unwrap_or_default());
        reasons
            .filter(|(at, it)| match it {
                // (or this core wrote down only that, and couldn't store it)
                Was::Has | Was::LetGo => self.has_a_record() || now[*at..].contains(&Was::NotLetGo) && !now[*at..].iter().any(|it| matches!(it, Was::CoreEnded { .. })),
                Was::CoreEnded { lacks, .. } if over.is_some_and(|over| over < *at) => *lacks || now[..*at].contains(&Was::Written) && owes(&now[..*at], &Was::NotWritten),
                Was::CoreEnded { .. } => self.was_under_way(&now[..*at]),
                _ => false,
            })
            .map(|(_, it)| it)
            .next()
    }
    pub fn owes(&self, which: &Was) -> bool {
        owes(&self.record, which)
    }
    /// Something of it had left, or acts and was the next to leave: the store has to know of that before.
    fn was_under_way(&self, until: &[Was]) -> bool {
        let is_asked = until.iter().rev().find(|it| matches!(it, Was::Asks | Was::Agreed(_))) == Some(&Was::Asks);
        self.did_in(until) || !is_asked && self.next(until).is_some_and(|nth| self.acts(nth))
    }
    /// The first word on how it ended. That nobody knew it is none any more once a core has another store, or one that never heard
    /// why: that one can know.
    pub fn end(&self) -> Option<&End> {
        let can_know = |from: usize| (from..self.record.len()).any(|at| matches!(self.record[at], Was::CoreEnded { lacks: true, .. }) || self.never_heard(at));
        (self.began()..self.record.len()).find_map(|at| match &self.record[at] {
            Was::End(end) if !is_unknown(end) || !can_know(at) => Some(end),
            _ => None,
        })
    }
    /// When all that it does was done, unless somebody can say no after that.
    fn last_came(&self, now: &[Was]) -> Option<usize> {
        let last = self.does.len() - 1;
        now.iter().position(|it| *it == Was::Came(last, true)).filter(|_| self.says.is_empty() && self.does[last].must)
    }
    /// Then its end is stored in the same commit, and it is that it was done.
    fn ends_with_a_row(&self) -> bool {
        self.does.last().is_some_and(|does| matches!(does.what, What::Row { .. }))
    }
    /// When it was over, however that was: its end was said; or stored with its last row; or, if it ends with something else, with
    /// the first commit after that.
    fn over_at(&self, now: &[Was]) -> Option<usize> {
        let stored = self.last_came(now).and_then(|came| (came..now.len()).find(|at| self.ends_with_a_row() || now[*at] == Was::Written));
        let said = now.iter().position(|it| matches!(it, Was::End(_)));
        stored.into_iter().chain(said).min()
    }
    fn is_made(&self, store: &Store) -> bool {
        self.does.iter().enumerate().all(|(nth, does)| {
            // (what others can take away is as it should be then, too)
            let is_so = if let What::Row { shared, .. } = does.what { does.is_in(store).unwrap_or(shared) } else { self.has_made(nth) };
            is_so || !does.must
        })
    }
    fn breach(&self, rule: &'static str, about: &'static str) -> Breach {
        Breach {
            rule,
            about,
            why: format!(
                "{self}: {rule} ({about}). It does {:?}, reasons {:?} {:?} {:?}, and this happened: {:?}",
                self.does.iter().map(|it| &it.what).collect::<Vec<_>>(),
                self.always,
                self.at_first,
                self.reasons,
                self.record
            ),
        }
    }
    /// How it stands, without its name: for the count of different situations.
    pub fn shape(&self) -> impl Iterator<Item = u8> {
        let of = |it: &Was| match it {
            Was::Sent { anew } => u8::from(*anew),
            Was::Left(nth) => 10 + *nth as u8,
            Was::Came(nth, done) => 20 + 2 * *nth as u8 + u8::from(*done),
            Was::End(end) => 50 + end.code().map_or(0, |code| 1 + code as u8),
            Was::CoreEnded { older, lacks } => 4 + 2 * u8::from(*older) + u8::from(*lacks),
            Was::Agreed(_) => 2,
            Was::Unwanted { .. } => 3,
            _ => 0,
        };
        self.now().iter().map(of).chain([self.does.len() as u8, self.reasons.len() as u8]).collect::<Vec<_>>().into_iter()
    }
}
const KNOWN: &str = "somebody knows what became of it, and nothing says why it was let go of";
/// Such a commit had failed by then, and nothing was stored of it since.
fn owes(until: &[Was], which: &Was) -> bool {
    until.iter().rposition(|it| it == which).is_some_and(|last| !until[last..].iter().any(|it| matches!(it, Was::Written | Was::NotOwed)))
}
fn has_made(now: &[Was], nth: usize) -> bool {
    now.iter()
        .rev()
        .find_map(|it| {
            if let Was::Came(of, done) = it
                && *of == nth
            {
                Some(*done)
            } else {
                None
            }
        })
        .unwrap_or(false)
}
fn is_unknown(end: &End) -> bool {
    end.code() == Some(ErrorCode::Interrupted)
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
    /// Whether the store has this row as it is to be. `None`: it has no such row, or this is none.
    pub fn is_in(&self, store: &Store) -> Option<bool> {
        let What::Row { table, key, .. } = &self.what else { return None };
        store.get(&(table.to_string(), key.clone())).map(|row| self.fits(row))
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
