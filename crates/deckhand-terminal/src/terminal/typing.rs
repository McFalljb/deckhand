//! What is typed for a program. All of it goes into one input, in the order in which it came: from every viewer, what the
//! terminal answers, and what Deckhand types itself. Each viewer counts its own bytes, so after a lost link it goes on where the
//! core has it, and nothing is typed twice. The holder counts all of them: what it hasn't accepted is kept here, and goes again
//! after its link was lost.
//!
//! **A program that doesn't read:** the holder is told no more than `INPUT_AHEAD_MAX`, so its own buffer is never full, and the
//! rest waits here. With more than `INPUT_WAITS_MAX` the piece that came is refused, and all that its viewer had sent after it:
//! half a paste with a hole in it would be worse. Nothing of what waits already is lost. **What was refused is counted,** and
//! that is said each time: so a viewer that missed it over a lost link doesn't send it again.
//!
//! **A program that reads no more** takes nothing. (Its input is broken, or it has ended.)

use std::collections::{BTreeMap, VecDeque};

use deckhand_holder_wire::{
    ChildKey,
    limits::{DATA_MAX, INPUT_HELD_MAX, PIECE_MAX},
    message::{Piece, ToHolder},
    record::{Input, InputState},
};
use deckhand_protocol::view::ReportedState;

use super::{Screen, Sole, Terminals, picture::Lacks, vt::Vt};
use crate::{
    engine::{Cx, io::Effect},
    limits::{INPUT_AHEAD_MAX, INPUT_WAITS_MAX, TYPISTS_MAX},
    model::Model,
};

// (what a shell gets only at its prompt goes into the same buffer, once nothing else waits in it)
const _: () = assert!(INPUT_AHEAD_MAX + DATA_MAX <= INPUT_HELD_MAX);

/// One viewer of this program, by the `run` that it was told: it has it over every link of its.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Typist {
    /// How much of what it typed was taken.
    taken: u64,
    /// How often something was refused that it typed, and whether nothing was taken since.
    refused: u64,
    was_refused: bool,
    /// It isn't here. The one with the lowest number has gone first.
    away: Option<u64>,
    /// While it is away: what its picture lacks. `None`: it can't go on with that, for what it lacks has shown.
    picture: Option<Lacks>,
}

/// What became of a piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typed {
    /// So much of it was new.
    Took(usize),
    /// None of it was taken: the program doesn't read. (Or it doesn't go on where the last one ended. Whoever counts wrongly is
    /// told where the core is.) `again`: so it was with the one before it.
    Refused { again: bool },
}
/// Whether the program takes what is typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reads {
    Yes,
    /// Its input is broken, for good.
    NoMore,
    HasEnded,
}
impl Reads {
    fn of(input: Input, has_ended: bool) -> Self {
        match input.state {
            _ if has_ended => Self::HasEnded,
            InputState::Open => Self::Yes,
            _ => Self::NoMore,
        }
    }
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
    pub(super) listens: bool,
    reads: Reads,
    typists: BTreeMap<String, Typist>,
    gone: u64,
    /// So much at the front of `waits` Deckhand typed itself for somebody: the holder was told of it once, and is never told again.
    ours: usize,
}

impl Typing {
    /// `input`: as the holder has it now.
    pub fn new(input: Input, has_ended: bool) -> Self {
        let Input { accepted, written, .. } = input;
        Self { accepted, written, told: accepted, waits: VecDeque::new(), listens: true, reads: Reads::of(input, has_ended), typists: BTreeMap::new(), gone: 0, ours: 0 }
    }
    pub fn reads(&self) -> Reads {
        self.reads
    }

    // ---- who types
    /// Somebody who looks at it for the first time.
    pub fn comes(&mut self, run: String) {
        assert!(self.typists.insert(run, Typist::default()).is_none(), "nobody had it before");
        self.forgets();
    }
    /// Whoever had this one is back, if it is still known. (Nobody takes it from one that is here.) What its picture lacks, if it can
    /// go on with that.
    pub fn comes_back(&mut self, run: &str) -> Option<Option<Lacks>> {
        let it = self.typists.get_mut(run).filter(|it| it.away.is_some())?;
        it.away = None;
        Some(it.picture)
    }
    /// It can come back. `picture`: what that lacks, if it can go on with it.
    pub fn leaves(&mut self, run: &str, picture: Option<Lacks>) {
        self.gone += 1;
        let it = self.typists.get_mut(run).expect("it was told this one");
        (it.away, it.picture) = (Some(self.gone), picture);
        self.forgets();
    }
    /// If they are too many, those go that have been away for longest.
    fn forgets(&mut self) {
        while self.typists.len() > TYPISTS_MAX
            && let Some((_, first)) = self.typists.iter().filter_map(|(run, it)| Some((it.away?, run.clone()))).min()
        {
            self.typists.remove(&first);
        }
    }
    /// The terminal is like this now: what can be seen that the picture of somebody lacks who is away?
    pub fn shows(&mut self, vt: &Vt) {
        self.typists.values_mut().filter(|it| it.picture.is_some_and(|lacks| lacks.shows(vt))).for_each(|it| it.picture = None);
    }
    /// The terminal is another one, whose pictures have nothing to do with those before.
    pub fn is_shown_anew(&mut self) {
        self.typists.values_mut().for_each(|it| it.picture = None);
    }
    /// How much of what it typed was taken, and how often something was refused: there it goes on.
    pub fn stands_for(&self, run: &str) -> (u64, u64) {
        let it = &self.typists[run];
        (it.taken, it.refused)
    }

    #[cfg(any(test, feature = "testing"))]
    pub fn knows(&self, run: &str) -> bool {
        self.typists.contains_key(run)
    }

    // ---- what they type
    /// `offset`: how much it had typed before. If there is no room for what its terminal says by itself, that is thrown away.
    pub fn typed(&mut self, run: &str, offset: u64, bytes: &[u8], by_user: bool) -> Typed {
        let taken = self.typists[run].taken;
        let new = if offset <= taken { Some(bytes.get((taken - offset) as usize..).unwrap_or_default()) } else { None };
        let new = new.filter(|new| self.reads == Reads::Yes && (new.is_empty() || self.puts(new) || !by_user));
        let typist = self.typists.get_mut(run).expect("just there");
        match new {
            Some(new) => {
                typist.taken += new.len() as u64;
                typist.was_refused &= new.is_empty();
                Typed::Took(new.len())
            }
            None => {
                typist.refused += 1;
                Typed::Refused { again: std::mem::replace(&mut typist.was_refused, true) }
            }
        }
    }
    /// The terminal's answers, or what Deckhand types itself: all of it or nothing. False: there is no room.
    pub fn puts(&mut self, bytes: &[u8]) -> bool {
        if self.reads != Reads::Yes {
            return true; // nobody will ever read it
        }
        let has_room = self.waits.len() + bytes.len() <= INPUT_WAITS_MAX;
        if has_room {
            self.waits.extend(bytes);
        }
        has_room
    }

    /// Where all that was ever typed for it ends, by the holder's count.
    pub(super) fn end(&self) -> u64 {
        self.accepted + self.waits.len() as u64
    }
    /// The holder was told this already, right behind all that it has: `types`.
    fn sent(&mut self, text: &[u8]) {
        assert!(self.told == self.accepted && self.ours == 0, "nothing was on its way");
        text.iter().rev().for_each(|byte| self.waits.push_front(*byte));
        (self.told, self.ours) = (self.told + text.len() as u64, text.len());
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
    pub fn stands(&mut self, input: Input, has_ended: bool) {
        if self.reads != Reads::Yes {
            self.reads = if has_ended { Reads::HasEnded } else { self.reads };
            return;
        }
        if input.accepted < self.accepted {
            return;
        }
        let new = (input.accepted - self.accepted) as usize;
        self.waits.drain(..new.min(self.waits.len()));
        self.ours = self.ours.saturating_sub(new);
        if !self.listens {
            // (what the user typed behind it goes on from there)
            self.waits.drain(..std::mem::take(&mut self.ours));
        }
        (self.accepted, self.written) = (input.accepted, input.written);
        // (if it was refused something, or there was no link, it goes on from what it has)
        self.told = if self.listens { self.told.max(self.accepted) } else { self.accepted };
        self.listens = true;
        self.reads = Reads::of(input, has_ended);
        if self.reads != Reads::Yes {
            (self.told, self.ours) = (self.accepted, 0);
            self.waits = VecDeque::new();
        }
        if self.waits.is_empty() {
            self.waits.shrink_to(PIECE_MAX);
        }
    }
    /// It has refused a piece, and so every one after it, or its link is gone. Its next word says from where on: that comes once some
    /// is written, or over the next link.
    pub fn waits_for_its_word(&mut self) {
        self.listens = false;
    }

    /// So much of this waits that there is room for only so many bytes more. `None`: what the holder wasn't told of it is gone.
    #[cfg(test)]
    pub fn fills(&mut self, with: u8, room: Option<usize>) {
        let rest: Vec<u8> = self.waits.split_off((self.told - self.accepted) as usize).into();
        if let Some(room) = room {
            self.waits.extend(rest);
            self.waits.extend(vec![with; (INPUT_WAITS_MAX - room).saturating_sub(self.waits.len())]);
        } else {
            // (whole pieces of it first: there are 8 MiB, and this isn't optimized)
            let others = rest.chunks(PIECE_MAX).filter(|piece| **piece != [with; PIECE_MAX]).flatten();
            self.waits.extend(others.filter(|byte| **byte != with));
        }
    }
    pub fn check(&self) {
        assert!(self.written <= self.accepted && self.accepted <= self.told && self.told <= self.accepted + self.waits.len() as u64);
        assert!(self.waits.len() <= INPUT_WAITS_MAX && (self.told - self.written) as usize <= INPUT_AHEAD_MAX.max((self.accepted - self.written) as usize));
        assert!(self.reads == Reads::Yes || self.waits.is_empty());
        assert!(self.ours as u64 <= self.told - self.accepted, "what Deckhand types itself never waits here");
        assert!(self.typists.len() <= TYPISTS_MAX || self.typists.values().all(|it| it.away.is_none()));
    }
}

/// Tells the holder what there is for this child, as far as it can be told now.
pub(super) fn send(cx: &mut Cx<'_>, child: ChildKey) {
    counts(cx, child);
    while cx.holder_has_room()
        && let Some((offset, bytes)) = cx.model[Terminals].screen_mut(child).and_then(|screen| screen.typing.next())
    {
        // (it follows from nothing that is stored, so it goes also while the disk is full)
        cx.tell_holder(Sole(()), &ToHolder::Input { key: child, piece: Piece { offset, bytes: &bytes } }, Effect::Looks).expect("a piece fits");
    }
}

// ---- for whoever types for somebody: `harness::composer`, and nobody else

/// How it stands with what a program is typed, and what it says of itself (OSC 7501).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stands {
    /// So many bytes the holder has for it. Its own count, which outlives this core.
    pub accepted: u64,
    /// The program has read all that was ever typed, and can be typed more.
    pub is_read: bool,
    /// Something of what `types` sent is still on its way. If not, `accepted` says whether the holder has it.
    pub sends: bool,
    /// Not all that it printed is read here, so all that follows is old.
    pub is_behind: bool,
    /// It takes a pasted text as one (mode 2004).
    pub takes_pastes: bool,
    /// Whether any part of it says this.
    pub works: bool,
    pub waits: bool,
    pub is_idle: bool,
    pub finished: bool,
}
/// `None`: this core has no terminal of it, or the holder doesn't listen now.
pub fn stands(model: &Model, child: ChildKey) -> Option<Stands> {
    model[Terminals].holder()?;
    let Screen { typing: it, vt, .. } = model[Terminals].screen(child).filter(|screen| screen.typing.listens)?;
    let sends = it.ours > 0 || model[Terminals].typed.get(&child).is_some();
    let is_read = it.reads == Reads::Yes && it.waits.is_empty() && it.written == it.accepted && !sends;
    let is_behind = model[Terminals].is_behind(child);
    let says = |state| vt.marks().says(state);
    let (works, waits, is_idle) = (says(ReportedState::Working), says(ReportedState::Waiting), says(ReportedState::Idle));
    let finished = says(ReportedState::Done) || says(ReportedState::Error);
    Some(Stands { accepted: it.accepted, is_read, sends, is_behind, takes_pastes: vt.terminal().dec_mode(2004) == Some(true), works, waits, is_idle, finished })
}
/// **It leaves with this unit, once that is on the drive, or not at all:** `false`, and nothing of it stays here. If its link goes before the
/// holder has it, nobody sends it again. What became of it is known once `News::Accepted` comes and nothing `sends` any more.
pub fn types(cx: &mut Cx<'_>, child: ChildKey, text: &str) -> bool {
    let Some(Stands { accepted: offset, .. }) = stands(cx.model, child).filter(|it| it.is_read && cx.holder_has_room() && !cx.has_happened()) else { return false };
    cx.tell_holder(Sole(()), &ToHolder::Input { key: child, piece: Piece { offset, bytes: text.as_bytes() } }, Effect::Acts).expect("a piece fits");
    // (`screens` can't be undone, and this unit can)
    cx.model[Terminals].typed.insert(child, text.into());
    cx.model[Terminals].has_key.insert((), ());
    true
}
/// What `types` has sent counts now, before anything else becomes of this child's input. Whoever looks is taken to where it shows.
pub(super) fn counts(cx: &mut Cx<'_>, child: ChildKey) {
    let its = &mut cx.model[Terminals];
    if let Some(text) = its.typed.get(&child).cloned() {
        its.typed.remove(&child);
        its.screen_mut(child).expect("what is let go of takes this along").typing.sent(text.as_bytes());
        super::scrolls_down(cx, child);
    }
}
/// Whether what a user has typed ends with the key that sends off a line: Enter, and not one that only begins a new line in it.
pub(super) fn is_sent_off(bytes: &[u8]) -> bool {
    bytes.ends_with(b"\r") && !bytes.ends_with(b"\x1b\r") || bytes.ends_with(b"\x1b[13u")
}

#[cfg(test)]
pub(super) mod tests;
