//! The child behind a terminal: a program that the holder keeps, and how far its output is read here.
//!
//! **What outlives a core is the holder's last 1 MiB of its output, and a picture of what was before that** (`checkpoint`). A new core
//! begins with that (`adopt`), and reads on. What is gone by then is said in the terminal, in a line. The same line stands where output
//! is missing for any other reason: `misses` is the only place where some is left out. How the program ended stands in the last one.
//!
//! **What it asks is answered once.** `told` is how far any core before this one was sent its output: what it asked in that was
//! answered then, or never will be. What comes after it nobody has answered, also if it was printed with no core there.
//!
//! **Its output is read a slice at a time, for 4 ms at most in one turn.** What is left waits, and those with something that waits
//! take turns, 4 ms each (`goes_on`). So a program that prints what takes long to read holds up nobody but itself.
//!
//! **There is no field for its state.** Its row is there from when its program runs, or has ended, until `launch` lets go of it. One
//! that is only starting is in `starts`: nobody asks for its output, and nobody looks at it or types there.

use std::{collections::VecDeque, ops::Bound, time::Duration};

use deckhand_holder_wire::{
    ChildKey,
    message::{Piece, ToHolder},
    record::{ChildRecord, Process},
};
use deckhand_protocol::activity::Exit;

use super::{
    Sole, Terminals, adopt,
    checkpoint::Kept,
    look::Look,
    typing, viewers,
    vt::{Read, Vt},
};
use crate::{
    engine::{Cx, io::Effect},
    limits::OUTPUT_WAITS_MAX,
};

/// Between two looks at the clock: `a_slice`.
const SLICE: usize = 256;
/// How long one turn reads.
const TURN: Duration = Duration::from_millis(4);
/// The numbers of SIGBUS, SIGUSR1 and SIGUSR2. The others are the same on macOS and Linux.
const ITS_OWN: [i32; 3] = if cfg!(target_os = "macos") { [10, 30, 31] } else { [7, 10, 12] };
#[rustfmt::skip]
const SIGNALS: &[(i32, &str)] = &[
    (1, "HUP"), (2, "INT"), (3, "QUIT"), (4, "ILL"), (5, "TRAP"), (6, "ABRT"), (8, "FPE"), (9, "KILL"), (11, "SEGV"), (13, "PIPE"),
    (14, "ALRM"), (15, "TERM"), (24, "XCPU"), (25, "XFSZ"), (ITS_OWN[0], "BUS"), (ITS_OWN[1], "USR1"), (ITS_OWN[2], "USR2"),
];

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Child {
    /// As the holder said it last.
    pub(super) record: ChildRecord,
    /// See above.
    told: u64,
    /// The holder has more, from here on, and isn't asked for it before all is read that waits: what is missing in between has its
    /// place behind that.
    rest: Option<u64>,
    /// The line that says how it ended is there.
    pub(super) has_last_line: bool,
    pub(super) kept: Kept,
}
impl Child {
    /// One that a core before this one had. `rest`: from here on the holder is asked for more.
    pub(super) fn back(record: &ChildRecord, rest: u64, has_last_line: bool, kept: Kept) -> Self {
        Self { record: record.clone(), told: record.told, rest: Some(rest), has_last_line, kept }
    }
    pub(super) fn told(&self) -> u64 {
        self.told
    }
}

impl Terminals {
    /// So far its terminal has read its output.
    pub(super) fn read(&self, child: ChildKey) -> u64 {
        self.screen(child).expect("whoever asks has looked").tail.end().offset
    }
    /// So far that has come.
    pub(super) fn has(&self, child: ChildKey) -> u64 {
        self.read(child) + self.waits.get(&child).map_or(0, VecDeque::len) as u64
    }
    /// Some of its output isn't read here yet, of what a core before this one was sent or of what has come: so what its terminal says of its
    /// program is old.
    pub(super) fn is_behind(&self, child: ChildKey) -> bool {
        self.waits.contains_key(&child) || self.is_coming_back(child)
    }
    /// Those that aren't there any more, and whose memory goes in the next turn.
    pub(super) fn let_go(&self) -> impl Iterator<Item = ChildKey> {
        self.screens.keys().copied().filter(|child| self.children.get(child).is_none())
    }
    pub(super) fn check_children(&self) {
        assert!(self.children.iter().all(|(key, _)| self.screens.contains_key(key) && self.starts.get(key).is_none()), "one is there, or only starts");
        self.check_returns();
        assert!(self.typed.iter().all(|(key, _)| self.children.get(key).is_some()), "something is typed for a terminal that isn't there");
        assert!(self.waits.values().all(|waits| (1..=OUTPUT_WAITS_MAX).contains(&waits.len())));
        assert!(self.waits.keys().all(|child| self.screens.contains_key(child)), "something waits for a terminal that isn't there");
    }
}

// ---- what the holder says

/// It is on the holder's list, or its program has just begun. Its output comes from where it was read last.
pub(super) fn listed(cx: &mut Cx<'_>, key: ChildKey, record: &ChildRecord) {
    let terminals = &mut cx.model[Terminals];
    let (starts, rest) = (terminals.starts.remove(&key), Some(record.output_base));
    if record.size.is_some() && record.process == Process::Starting {
        terminals.starts.insert(key, starts.flatten());
    }
    let (Some(size), Process::Running | Process::Ended { .. }) = (record.size, &record.process) else { return };
    if terminals.initial_age_ms.get(&key).is_none() {
        terminals.initial_age_ms.insert(key, record.age_ms);
    }
    if let Some(child) = terminals.children.change(&key) {
        (child.record, child.rest) = (record.clone(), rest);
    } else if starts.is_none() {
        return adopt::listed(cx, key, record);
    } else {
        // (no core before this one was ever asked anything, and none has kept anything)
        let vt = Vt::new(size, &Look::now(cx.model)).expect("there is memory for an empty terminal");
        super::begins(cx, key, vt, 0, record, starts.flatten());
        cx.model[Terminals].children.insert(key, Child { record: record.clone(), told: 0, rest, has_last_line: false, kept: Kept::nothing(size) });
    }
    asks_for_the_rest(cx, key);
}
pub(super) fn asks_for_the_rest(cx: &mut Cx<'_>, key: ChildKey) {
    let terminals = &mut cx.model[Terminals];
    if terminals.waits.contains_key(&key) {
        return;
    }
    let Some(base) = terminals.children.change(&key).and_then(|child| child.rest.take()) else { return };
    if terminals.read(key) < base {
        misses(cx, key, base);
    }
    if cx.model[Terminals].holder().is_none() {
        return;
    }
    let offset = cx.model[Terminals].read(key);
    cx.tell_holder(Sole(()), &ToHolder::Confirm { key, offset }, Effect::Looks).expect("it always fits");
}
/// How it stands with it now. (Of one that `launch` has let go of, that can still be on its way.)
pub(super) fn said(cx: &mut Cx<'_>, key: ChildKey, record: &ChildRecord) {
    if let Some(child) = cx.model[Terminals].children.change(&key) {
        child.record = record.clone();
    } else if let Some(it) = cx.model[Terminals].returns.change(&key) {
        // (its output is asked for from where the list had it: `misses` sees to what is gone since)
        it.record = ChildRecord { output_base: it.record.output_base, ..record.clone() };
    } else if cx.model[Terminals].starts.get(&key).is_some() {
        listed(cx, key, record);
    }
}
pub(super) fn printed(cx: &mut Cx<'_>, key: ChildKey, piece: Piece<'_>) {
    if cx.model[Terminals].children.get(&key).is_none() {
        return;
    }
    if cx.model[Terminals].has(key) < piece.offset {
        misses(cx, key, piece.offset);
    }
    // (and what it has already isn't read twice)
    let new = piece.bytes.get((cx.model[Terminals].has(key) - piece.offset) as usize..).unwrap_or_default();
    if new.is_empty() {
        return;
    }
    let waits = cx.model[Terminals].waits.entry(key).or_default();
    let is_behind = !waits.is_empty();
    waits.extend(new);
    if waits.len() > OUTPUT_WAITS_MAX {
        // (half of it, or there would be a line for each piece from now on)
        let to = cx.model[Terminals].has(key) - OUTPUT_WAITS_MAX as u64 / 2;
        misses(cx, key, to);
    }
    if !is_behind {
        reads(cx, key);
    }
}

// ---- its terminal

/// Its terminal never gets what comes before `to`, and says so. Half a sequence ends there, and so do its colours.
fn misses(cx: &mut Cx<'_>, key: ChildKey, to: u64) {
    let terminals = &mut cx.model[Terminals];
    let missing = to - terminals.read(key);
    terminals.waits.entry(key).and_modify(|waits| drop(waits.drain(..waits.len().min(missing as usize))));
    terminals.waits.retain(|_, waits| !waits.is_empty());
    let size = match missing {
        0..1_000 => format!("{missing} B"),
        1_000..1_000_000 => format!("{} KB", missing / 1_000),
        _ => format!("{:.1} MB", missing as f64 / 1e6),
    };
    writes(cx, key, &format!("\x1b[m\r\n[Deckhand: {size} of the output are missing here]\r\n"), to);
}
/// All is read. How it ended is the last that its terminal shows, as in v1.
pub(super) fn says_its_end(cx: &mut Cx<'_>, key: ChildKey, exit: Option<Exit>) {
    let Some(child) = cx.model[Terminals].children.change(&key).filter(|child| !child.has_last_line) else { return };
    child.has_last_line = true;
    let read = cx.model[Terminals].read(key);
    let how = match exit {
        None => String::new(),
        Some(Exit::Code(code)) => format!(": code {code}"),
        Some(Exit::Signal(signal)) => {
            let name = SIGNALS.iter().find(|(number, _)| *number == signal).map_or(String::new(), |(_, name)| format!(" (SIG{name})"));
            format!(": signal {signal}{name}")
        }
    };
    writes(cx, key, &format!("\r\n\x1b[2m[process exited{how}]\x1b[0m"), read);
    cx.model[Terminals].screen_mut(key).expect("whoever asks has looked").vt.marks_mut().ended();
}
/// Something of our own, also in the middle of a sequence. It isn't in the output, so whoever looks gets a picture.
fn writes(cx: &mut Cx<'_>, key: ChildKey, text: &str, read: u64) {
    let now = cx.now().wall;
    let screen = cx.model[Terminals].screen_mut(key).expect("whoever asks has looked");
    let _ = screen.vt.feed(format!("\x18{text}").as_bytes(), Read::Again, now);
    super::is_anew(cx, key, read);
}
/// So much is read before the next look at the clock, with at most one sequence in it that takes long, however short it is. That is
/// `CSI 65535 b`, which repeats a character (up to 50 ms), and `CSI ? 3 h`, another width for all that is there (up to 20 ms). No
/// other takes 1 ms: `what_a_piece_can_cost`.
fn a_slice(waits: &VecDeque<u8>) -> usize {
    let next = waits.as_slices().0;
    let next = &next[..next.len().min(SLICE)];
    let (mut from, mut has_one) = (0, false);
    for sequence in next.split(|byte| matches!(byte, 0x1b | 0x9b)) {
        let last = sequence.iter().position(|byte| !matches!(byte, ..0x40 | b'[' | 0x7f..));
        // (the first can be the end of one that began before)
        let is_slow = last.is_some_and(|at| sequence[at] == b'b' || matches!(sequence[at], b'h' | b'l') && (from == 0 || sequence[..at].contains(&b'3')));
        if is_slow && std::mem::replace(&mut has_one, true) {
            return from - 1;
        }
        from += sequence.len() + 1;
    }
    next.len()
}
/// Reads what waits for one turn's time, and then shows what is new.
fn reads(cx: &mut Cx<'_>, key: ChildKey) {
    wears(cx);
    let now = cx.now().wall;
    let status = |vt: &Vt| {
        use deckhand_protocol::view::ReportedState::*;
        let alt = vt.terminal().dec_mode(1049) == Some(true) || vt.terminal().dec_mode(47) == Some(true);
        (vt.terminal().dec_mode(2004) == Some(true), alt, vt.marks().prompt(), vt.terminal().pwd(), [Working, Waiting, Idle, Done, Error].map(|state| vt.marks().says(state)))
    };
    let mut fresh_prompt = false;
    let mut live_printed = false;
    let before = status(&cx.model[Terminals].screen(key).expect("it is there").vt);
    let Child { told, record, .. } = cx.model[Terminals].children.get(&key).expect("whoever asks has looked").clone();
    loop {
        let read = cx.model[Terminals].read(key);
        let fence = cx.model[Terminals].submitted.get(&key).copied().unwrap_or_default();
        let Some(waits) = cx.model[Terminals].waits.get_mut(&key) else { break };
        let (how, most) = if read < told { (Read::Again, told - read) } else { (Read::First, u64::MAX) };
        let most = if read < fence { most.min(fence - read) } else { most };
        let slice: Vec<u8> = waits.drain(..a_slice(waits).min(most as usize)).collect();
        if waits.is_empty() {
            cx.model[Terminals].waits.remove(&key);
        }
        let screen = cx.model[Terminals].screen_mut(key).expect("whoever asks has looked");
        let heard = screen.vt.feed(&slice, how, now);
        fresh_prompt |= heard.prompt && how == Read::First && read >= fence;
        live_printed |= how == Read::First && !slice.is_empty();
        screen.tail.printed(&slice);
        screen.answers(&heard.answers);
        typing::send(cx, key);
        if cx.took() >= TURN {
            break;
        }
    }
    let after = status(&cx.model[Terminals].screen(key).expect("it is there").vt);
    if after.1 || after.2.is_some() {
        cx.model[Terminals].settled.insert(key, ());
    }
    if fresh_prompt && after.2 == Some(super::Prompt::Shown) {
        cx.model[Terminals].submitted.remove(&key);
    }
    if before != after || fresh_prompt {
        cx.tell(super::News::Status(key));
    }
    if live_printed {
        cx.tell(super::News::Printed(key));
    }
    viewers::show(cx, key);
    asks_for_the_rest(cx, key);
    super::tell_end(cx, key, &record);
    adopt::begins_next(cx);
}

/// What is left to do, a part of it each turn. `has_time`: something may be read in this one.
pub(super) fn goes_on(cx: &mut Cx<'_>, has_time: bool) {
    let gone: Vec<_> = cx.model[Terminals].let_go().collect();
    for key in gone {
        viewers::ends(cx, key);
        cx.model[Terminals].screens.remove(&key);
        cx.model[Terminals].waits.remove(&key);
        cx.model[Terminals].no_picture.retain(|(of, _), _| *of != key);
    }
    wears(cx);
    let terminals = &mut cx.model[Terminals];
    let after = terminals.read_last.get(&()).map_or(Bound::Unbounded, |last| Bound::Excluded(*last));
    let next = terminals.waits.range((after, Bound::Unbounded)).next().or(terminals.waits.first_key_value()).map(|(key, _)| *key);
    if let Some(key) = next.filter(|_| has_time) {
        terminals.read_last.insert((), key);
        reads(cx, key);
    }
}
/// All terminals have the colours of now, before any of them reads on, and whichever program asked for that hears of it.
fn wears(cx: &mut Cx<'_>) {
    if cx.model[Terminals].repaints.remove(&()).is_none() {
        return;
    }
    let look = Look::now(cx.model);
    for key in cx.model[Terminals].all() {
        let screen = cx.model[Terminals].screen_mut(key).expect("it is there");
        let says = screen.vt.wear(&look);
        screen.answers(says);
        typing::send(cx, key);
    }
}

#[cfg(test)]
pub(super) mod tests;
