//! What is typed for a program. All of it goes into one input, in the order in which it came: from every viewer, what the
//! terminal answers, and what Deckhand types itself. Each viewer counts its own bytes, so after a lost link it goes on where the
//! core has it, and nothing is typed twice. The holder counts all of them: what it hasn't accepted is kept here, and goes again
//! after its link was lost.
//!
//! **A program that doesn't read:** the holder is told no more than `INPUT_AHEAD_MAX`, so its own buffer is never full, and the
//! rest waits here. With more than `INPUT_WAITS_MAX` the piece that came is dropped, and all that its viewer had sent after it:
//! half a paste with a hole in it would be worse. They are told from where on. Nothing of what waits already is lost.

use std::collections::{BTreeMap, VecDeque};

use deckhand_holder_wire::{
    ChildKey,
    limits::{DATA_MAX, INPUT_HELD_MAX, PIECE_MAX},
    message::{Piece, ToHolder},
    record::{Input, InputState},
};

use super::Sole;
use crate::{
    engine::{Cx, io::Effect},
    limits::{INPUT_AHEAD_MAX, INPUT_WAITS_MAX, TYPISTS_MAX},
};

// (what a shell gets only at its prompt goes into the same buffer, once nothing else waits in it)
const _: () = assert!(INPUT_AHEAD_MAX + DATA_MAX <= INPUT_HELD_MAX);

/// One viewer of this program, by the `run` that it was told: it has it over every link of its.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Typist {
    /// How much of what it typed was taken.
    taken: u64,
    /// Its last piece was dropped, and it was told so.
    was_dropped: bool,
    /// It isn't here. The one with the lowest number has gone first.
    away: Option<u64>,
    /// Its picture may lack something (`picture::Lacks`), so it doesn't go on with that once it is back.
    may_lack: bool,
}

/// What became of a piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typed {
    /// So much of it was new.
    Took(usize),
    /// It was dropped, since the program doesn't read. `again`: as the one before it.
    Dropped { again: bool },
    /// It doesn't go on where the last one ended. Whoever counts wrongly is told where the core is.
    Gap,
}

#[derive(Debug)]
pub struct Typing {
    /// By the holder's count: so much it has accepted, and so much of that is written.
    accepted: u64,
    written: u64,
    /// It was told up to here.
    told: u64,
    /// All from `accepted` on.
    waits: VecDeque<u8>,
    /// It can be told more: there is a link, and it hasn't refused anything since its last word on this child.
    listens: bool,
    /// The program takes no more, and never will.
    is_over: bool,
    typists: BTreeMap<String, Typist>,
    gone: u64,
}

impl Typing {
    /// `input`: as the holder has it now.
    pub fn new(input: Input) -> Self {
        let Input { state, accepted, written } = input;
        Self { accepted, written, told: accepted, waits: VecDeque::new(), listens: true, is_over: state != InputState::Open, typists: BTreeMap::new(), gone: 0 }
    }

    // ---- who types
    /// Somebody who looks at it for the first time.
    pub fn comes(&mut self, run: String) {
        let away = |typists: &BTreeMap<String, Typist>| typists.iter().filter_map(|(run, it)| Some((it.away?, run.clone()))).min();
        while self.typists.len() >= TYPISTS_MAX
            && let Some((_, first)) = away(&self.typists)
        {
            self.typists.remove(&first);
        }
        assert!(self.typists.insert(run, Typist::default()).is_none(), "nobody had it before");
    }
    /// Whoever had this one is back, if it is still known. Whether its picture may lack something.
    pub fn comes_back(&mut self, run: &str) -> Option<bool> {
        let it = self.typists.get_mut(run)?;
        it.away = None;
        Some(it.may_lack)
    }
    /// It can come back.
    pub fn leaves(&mut self, run: &str, may_lack: bool) {
        self.gone += 1;
        if let Some(it) = self.typists.get_mut(run) {
            (it.away, it.may_lack) = (Some(self.gone), may_lack);
        }
    }
    /// How much of what it typed was taken: there it goes on.
    pub fn taken(&self, run: &str) -> u64 {
        self.typists[run].taken
    }

    // ---- what they type
    /// `offset`: how much it had typed before. `counts`: whether it may type here at all. If not, this is taken and thrown away.
    pub fn typed(&mut self, run: &str, offset: u64, bytes: &[u8], counts: bool) -> Typed {
        let typist = self.typists.get_mut(run).expect("it was told this one");
        if offset > typist.taken {
            return Typed::Gap;
        }
        let new = bytes.get((typist.taken - offset) as usize..).unwrap_or_default();
        typist.taken += new.len() as u64;
        if !counts || new.is_empty() || self.puts(new) {
            self.typists.get_mut(run).expect("as above").was_dropped &= new.is_empty();
            return Typed::Took(new.len());
        }
        let typist = self.typists.get_mut(run).expect("as above");
        typist.taken -= new.len() as u64;
        Typed::Dropped { again: std::mem::replace(&mut typist.was_dropped, true) }
    }
    /// The terminal's answers, or what Deckhand types itself: all of it or nothing. False: there is no room.
    pub fn puts(&mut self, bytes: &[u8]) -> bool {
        if self.is_over {
            return true; // nobody will ever read it
        }
        let has_room = self.waits.len() + bytes.len() <= INPUT_WAITS_MAX;
        if has_room {
            self.waits.extend(bytes);
        }
        has_room
    }

    // ---- the holder
    /// What it is told next.
    fn next(&mut self) -> Option<(u64, Vec<u8>)> {
        let ahead = (self.told - self.written) as usize;
        let begin = (self.told - self.accepted) as usize;
        let count = (self.waits.len() - begin).min(PIECE_MAX).min(INPUT_AHEAD_MAX.saturating_sub(ahead));
        if !self.listens || count == 0 {
            return None;
        }
        let piece = (self.told, self.waits.range(begin..begin + count).copied().collect());
        self.told += count as u64;
        Some(piece)
    }
    /// How its input stands, as it says.
    pub fn stands(&mut self, input: Input) {
        if self.is_over || input.accepted < self.accepted {
            return;
        }
        let new = (input.accepted - self.accepted) as usize;
        self.waits.drain(..new.min(self.waits.len()));
        (self.accepted, self.written) = (input.accepted, input.written);
        // (if it was refused something, or there was no link, it goes on from what it has)
        self.told = if self.listens { self.told.max(self.accepted) } else { self.accepted };
        self.listens = true;
        if input.state != InputState::Open {
            (self.is_over, self.told) = (true, self.accepted);
            self.waits = VecDeque::new();
        }
        if self.waits.is_empty() {
            self.waits.shrink_to(PIECE_MAX);
        }
    }
    /// It has refused a piece, and so every one after it. Its next word says from where on: that comes once some is written.
    pub fn refused(&mut self) {
        self.listens = false;
    }
    /// Its link is gone.
    pub fn is_alone(&mut self) {
        self.listens = false;
    }

    pub fn check(&self) {
        assert!(self.written <= self.accepted && self.accepted <= self.told && self.told <= self.accepted + self.waits.len() as u64);
        assert!(self.waits.len() <= INPUT_WAITS_MAX && (self.told - self.written) as usize <= INPUT_AHEAD_MAX.max((self.accepted - self.written) as usize));
        assert!(!self.is_over || self.waits.is_empty());
        assert!(self.typists.len() <= TYPISTS_MAX || self.typists.values().all(|it| it.away.is_none()));
    }
}

/// Tells the holder what there is for this child, as far as it can be told now.
pub(super) fn send(cx: &mut Cx<'_>, child: ChildKey) {
    while cx.holder_has_room()
        && let Some((offset, bytes)) = cx.model.terminal.screens.get_mut(&child).and_then(|screen| screen.typing.next())
    {
        // (it follows from nothing that is stored, so it goes also while the disk is full)
        cx.tell_holder(Sole(()), &ToHolder::Input { key: child, piece: Piece { offset, bytes: &bytes } }, Effect::Looks).expect("a piece fits");
    }
}

/// Whether the user has typed something in it. What the terminal says of itself, that the mouse moved or that it got the
/// keyboard, isn't typing: not one report, and not several in one piece.
pub fn is_typing(mut bytes: &[u8]) -> bool {
    while let Some(rest) = after_report(bytes) {
        bytes = rest;
    }
    !bytes.is_empty()
}
/// What follows the report that this begins with, if it does.
fn after_report(bytes: &[u8]) -> Option<&[u8]> {
    let rest = bytes.strip_prefix(b"\x1b[")?;
    let numbers = |it: &[u8]| it.iter().take_while(|byte| byte.is_ascii_digit() || **byte == b';').count();
    match rest {
        // the keyboard: mode 1004
        [b'I' | b'O', rest @ ..] => Some(rest),
        // the mouse: mode 1006
        [b'<', rest @ ..] => {
            let (numbers, end) = rest.split_at(numbers(rest));
            let is_report = numbers.iter().any(u8::is_ascii_digit) && matches!(end, [b'M' | b'm', ..]);
            is_report.then(|| &end[1..])
        }
        // mode 1000 alone, where three bytes say it
        [b'M', _, _, _, rest @ ..] => Some(rest),
        // mode 1015
        _ => {
            let (numbers, end) = rest.split_at(numbers(rest));
            let is_report = numbers.split(|byte| *byte == b';').filter(|number| !number.is_empty()).count() == 3 && numbers.iter().filter(|byte| **byte == b';').count() == 2;
            if is_report { end.strip_prefix(b"M") } else { None }
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
