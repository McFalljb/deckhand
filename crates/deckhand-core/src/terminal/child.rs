//! The child behind a terminal: a program that the holder keeps, and how far its output is read here.
//!
//! **The holder's last 1 MiB of its output is all that outlives a core.** So a new one begins with an empty terminal, and reads
//! that. What is gone by then is said in the terminal, in a line. The same line stands where output is missing for any other
//! reason: `misses` is the only place where some is left out. How the program ended stands in the last one, and no later core reads
//! that from anywhere: it writes it anew.
//!
//! **What it asks is answered once.** `told` is how far any core before this one was sent its output: what it asked in that was
//! answered then, or never will be. What comes after it nobody has answered, also if it was printed with no core there.
//!
//! **Its output is read a slice at a time, for 4 ms at most in one turn.** What is left waits, and those with something that waits
//! take turns, 4 ms each (`goes_on`). So a program that prints what takes long to read holds up nobody but itself.
//!
//! **There is no field for its state.** Its record is there from the holder's first word on it until `launch` lets go of it, and
//! its terminal from the same moment until the next turn after that: a command that closes it can still be refused.

use std::{collections::VecDeque, ops::Bound, time::Duration};

use deckhand_holder_wire::{
    ChildKey,
    message::{Piece, ToHolder},
    record::{ChildRecord, Process},
};
use deckhand_protocol::activity::Exit;

use super::{
    Sole, Terminals,
    look::Look,
    typing,
    vt::{Read, Vt},
};
use crate::{
    engine::{Cx, io::Effect},
    limits::OUTPUT_WAITS_MAX,
};

/// Between two looks at the clock. (Some sequences of a few bytes take the emulator a long time.)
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
    record: ChildRecord,
    /// So far its terminal has read its output.
    read: u64,
    /// See above.
    told: u64,
    /// The holder has more, from here on, and isn't asked for it before all is read that waits: what is missing in between has its
    /// place behind that.
    rest: Option<u64>,
    /// The line that says how it ended is there.
    has_last_line: bool,
}
impl Child {
    /// It has ended, and nothing of its output is still to come.
    fn is_over(&self) -> bool {
        matches!(self.record.process, Process::Ended { out_end, .. } if out_end <= self.read)
    }
}

impl Terminals {
    /// Nothing more will be heard of its program. (Of one that has no terminal here nobody reads any output.)
    pub(super) fn is_over(&self, child: ChildKey) -> bool {
        self.children.get(&child).is_none_or(Child::is_over)
    }
    /// Those that have ended, as the holder said it last, and how: also if some of the output never came.
    pub fn ended(&self) -> impl Iterator<Item = (ChildKey, Option<Exit>)> {
        self.children.iter().filter_map(|(key, child)| Some((*key, super::exit(&child.record)?)))
    }
    fn child(&self, key: ChildKey) -> &Child {
        self.children.get(&key).expect("whoever asks has looked")
    }
    /// So far its output has come.
    fn has(&self, child: ChildKey) -> u64 {
        self.child(child).read + self.waits.get(&child).map_or(0, VecDeque::len) as u64
    }
    /// Those whose terminals go in the next turn.
    fn let_go(&self) -> impl Iterator<Item = ChildKey> {
        self.screens.keys().copied().filter(|child| self.children.get(child).is_none())
    }
    pub(super) fn children_have_work(&self) -> bool {
        !self.waits.is_empty() || !self.repaints.is_empty() || self.let_go().next().is_some()
    }
    pub(super) fn check_children(&self) {
        for (key, child) in self.children.iter() {
            let screen = self.screens.get(key).expect("a child has its terminal");
            assert_eq!(screen.tail.end().offset, child.read, "its terminal has read as much as is written down");
        }
        assert!(self.waits.values().all(|waits| (1..=OUTPUT_WAITS_MAX).contains(&waits.len())));
        assert!(self.waits.keys().all(|child| self.screens.contains_key(child)), "something waits for a terminal that isn't there");
    }
}

// ---- what the holder says

/// It is on the holder's list, or the holder has just begun with it. Its output comes from where it was read last. (One that never
/// ran has none.)
pub(super) fn listed(cx: &mut Cx<'_>, key: ChildKey, record: &ChildRecord) {
    let Some(size) = record.size.filter(|_| !matches!(record.process, Process::Failed { .. })) else { return };
    let starts = cx.model.terminal.starts.remove(&key).flatten();
    if let Some(child) = cx.model.terminal.children.change(&key) {
        child.record = record.clone();
    } else {
        let vt = Vt::new(size, &Look::now(cx.model)).expect("there is memory for an empty terminal");
        super::begins(cx, key, vt, 0, record, starts);
        cx.model.terminal.children.insert(key, Child { record: record.clone(), read: 0, told: record.told, rest: None, has_last_line: false });
    }
    cx.model.terminal.children.change(&key).expect("just there").rest = Some(record.output_base);
    asks_for_the_rest(cx, key);
}
fn asks_for_the_rest(cx: &mut Cx<'_>, key: ChildKey) {
    let terminals = &mut cx.model.terminal;
    if terminals.waits.contains_key(&key) || terminals.holder().is_none() {
        return;
    }
    let Some(base) = terminals.children.change(&key).and_then(|child| child.rest.take()) else { return };
    if terminals.child(key).read < base {
        misses(cx, key, base);
    }
    let offset = cx.model.terminal.child(key).read;
    cx.tell_holder(Sole(()), &ToHolder::Confirm { key, offset }, Effect::Looks).expect("it always fits");
}
/// How it stands with it now. (Of one that `launch` has let go of, that can still be on its way.)
pub(super) fn said(cx: &mut Cx<'_>, key: ChildKey, record: &ChildRecord) {
    if let Some(child) = cx.model.terminal.children.change(&key) {
        child.record = record.clone();
    } else if cx.model.terminal.starts.get(&key).is_some() {
        listed(cx, key, record);
    }
}
pub(super) fn printed(cx: &mut Cx<'_>, key: ChildKey, piece: Piece<'_>) {
    if cx.model.terminal.children.get(&key).is_none() {
        return;
    }
    if cx.model.terminal.has(key) < piece.offset {
        misses(cx, key, piece.offset);
    }
    // (and what it has already isn't read twice)
    let new = piece.bytes.get((cx.model.terminal.has(key) - piece.offset) as usize..).unwrap_or_default();
    if new.is_empty() {
        return;
    }
    let waits = &mut cx.model.terminal.waits;
    let is_behind = waits.contains_key(&key);
    if !is_behind {
        waits.insert(key, VecDeque::new());
    }
    waits.get_mut(&key).expect("just there").extend(new);
    if waits[&key].len() > OUTPUT_WAITS_MAX {
        // (half of it, or there would be a line for each piece from now on)
        let to = cx.model.terminal.has(key) - OUTPUT_WAITS_MAX as u64 / 2;
        misses(cx, key, to);
    }
    if !is_behind {
        reads(cx, key);
    }
}

// ---- its terminal

/// Its terminal never gets what comes before `to`, and says so. Half a sequence ends there, and so do its colours.
fn misses(cx: &mut Cx<'_>, key: ChildKey, to: u64) {
    let terminals = &mut cx.model.terminal;
    let child = terminals.children.change(&key).expect("whoever asks has looked");
    let missing = to - std::mem::replace(&mut child.read, to);
    if let Some(waits) = terminals.waits.get_mut(&key) {
        waits.drain(..waits.len().min(missing as usize));
        if waits.is_empty() {
            terminals.waits.remove(&key);
        }
    }
    let size = match missing {
        0..1_000 => format!("{missing} B"),
        1_000..1_000_000 => format!("{} KB", missing / 1_000),
        _ => format!("{:.1} MB", missing as f64 / 1e6),
    };
    writes(cx, key, &format!("\x1b[m\r\n[Deckhand: {size} of the output are missing here]\r\n"), to);
}
/// All is read. How it ended is the last that its terminal shows, as in v1.
pub(super) fn says_its_end(cx: &mut Cx<'_>, key: ChildKey, exit: Option<Exit>) {
    let Some(child) = cx.model.terminal.children.change(&key).filter(|child| !child.has_last_line) else { return };
    child.has_last_line = true;
    let read = child.read;
    let how = match exit {
        None => String::new(),
        Some(Exit::Code(code)) => format!(": code {code}"),
        Some(Exit::Signal(signal)) => match SIGNALS.iter().find(|(number, _)| *number == signal) {
            Some((_, name)) => format!(": signal {signal} (SIG{name})"),
            None => format!(": signal {signal}"),
        },
    };
    writes(cx, key, &format!("\r\n\x1b[2m[process exited{how}]\x1b[0m"), read);
    cx.model.terminal.screens.get_mut(&key).expect("a child has its terminal").vt.marks_mut().ended();
}
/// Something of our own, also in the middle of a sequence. It isn't in the output, so whoever looks gets a picture.
fn writes(cx: &mut Cx<'_>, key: ChildKey, text: &str, read: u64) {
    let now = cx.now().wall;
    let screen = cx.model.terminal.screens.get_mut(&key).expect("a child has its terminal");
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
    let Child { mut read, told, record, .. } = cx.model.terminal.child(key).clone();
    while let Some(waits) = cx.model.terminal.waits.get_mut(&key) {
        let (how, most) = if read < told { (Read::Again, told - read) } else { (Read::First, u64::MAX) };
        let slice: Vec<u8> = waits.drain(..a_slice(waits).min(most as usize)).collect();
        if waits.is_empty() {
            cx.model.terminal.waits.remove(&key);
        }
        read += slice.len() as u64;
        super::prints(cx, key, &slice, how, now);
        if cx.took() >= TURN {
            break;
        }
    }
    cx.model.terminal.children.change(&key).expect("just there").read = read;
    super::shows_new(cx, key);
    asks_for_the_rest(cx, key);
    super::tell_end(cx, key, &record);
}

/// What is left to do, a part of it each turn.
pub(super) fn goes_on(cx: &mut Cx<'_>) {
    let gone: Vec<_> = cx.model.terminal.let_go().collect();
    for key in gone {
        cx.model.terminal.waits.remove(&key);
        super::ends(cx, key);
    }
    wears(cx);
    let terminals = &mut cx.model.terminal;
    let after = terminals.read_last.get(&()).map_or(Bound::Unbounded, |last| Bound::Excluded(*last));
    let next = terminals.waits.range((after, Bound::Unbounded)).next().or(terminals.waits.first_key_value()).map(|(key, _)| *key);
    if let Some(key) = next {
        terminals.read_last.insert((), key);
        reads(cx, key);
    }
}
/// All terminals have the colours of now, before any of them reads on, and whichever program asked for that hears of it.
fn wears(cx: &mut Cx<'_>) {
    if cx.model.terminal.repaints.remove(&()).is_none() {
        return;
    }
    let look = Look::now(cx.model);
    let all: Vec<_> = cx.model.terminal.screens.keys().copied().collect();
    for key in all {
        let screen = cx.model.terminal.screens.get_mut(&key).expect("just there");
        let says = screen.vt.wear(&look);
        screen.answers(says);
        typing::send(cx, key);
    }
}

#[cfg(test)]
pub(super) mod tests;
