//! One terminal as its session hears it: the window's copy, made from a picture and kept equal by parsing the same bytes, with each
//! new size among them. Pure: what is heard goes in, what to say comes out, and no clock of its own.
//!
//! What came waits here until [`TermStream::pump`] parses it, within a time budget a frame. More than [`CREDIT`] never does: the
//! rest is parsed as it comes, and as long as that takes the session reads on no further, which slows a flood at its source.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use deckhand_protocol::error::Refusal;
use deckhand_protocol::frame::{Grid, SnapshotFormat};
use deckhand_protocol::id::TabId;
use deckhand_session::InTerminal;
use ghostty_sys::Terminal;

use crate::palette::TermPalette;
use crate::snapshot::{self, CONTINUATION_MAX};

/// So many bytes can wait to be parsed.
pub const CREDIT: usize = 256 * 1024;
/// A picture that did not decode is asked for again this much later, not at once.
const SNAP_FAIL_GAP: Duration = Duration::from_secs(1);
/// Parsed this much, the buffer kept for unfinished sequences is given back (CONT_TRIM_EVERY).
const CONT_TRIM_EVERY: usize = 1024 * 1024;
/// Parsed between two looks at the clock.
const SLICE: usize = 16 * 1024;

/// What to tell the session, in this order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outgoing {
    Attach,
    Detach,
    /// Input for the program. `by_itself`: the mouse, or a wheel that turns into arrow keys. Else the user typed it.
    Types {
        by_itself: bool,
        bytes: Vec<u8>,
    },
    /// It has the keyboard, or not any more.
    Focus(bool),
    /// What there is room for.
    Fits(Grid),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamState {
    /// not asked for
    Detached,
    /// waiting for the core, or for the first picture
    Attaching,
    Live,
    /// there is nothing to go on from: attached again by [`TermStream::tick`]
    Stale,
    /// the terminal is gone (or the core has none for the tab)
    Closed,
}

/// What a pump did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pumped {
    /// the terminal changed: draw it
    pub changed: bool,
    /// the copy is another terminal now: what was tied to the old one (a drag, a link) is void
    pub replaced: bool,
    /// Deckhand typed something there: it shows its end
    pub went_down: bool,
    /// the budget ran out with work left: pump again next frame
    pub more: bool,
}

#[derive(Debug)]
enum Waiting {
    /// bytes, and how many of them are parsed
    Data(Vec<u8>, usize),
    Picture(Grid, SnapshotFormat, Vec<u8>),
    Size(Grid),
    Down,
}

pub struct TermStream {
    tab: TabId,
    state: StreamState,
    /// on this link
    on: bool,
    /// ...where the core takes what is typed
    takes: bool,
    /// the copy is of the program that runs there: what follows goes on from it
    shows: bool,
    terminal: Option<Terminal>,
    /// changes with the terminal's content (a cache key)
    generation: u64,
    palette: TermPalette,
    waiting: VecDeque<Waiting>,
    /// bytes in `waiting` that are not parsed: never over [`CREDIT`]
    unread: usize,
    since_trim: usize,
    snap_failed: Option<Instant>,
    /// what the session knows of its place
    fit: Option<Grid>,
    has_keyboard: bool,
    gone: Option<Refusal>,
    out: Vec<Outgoing>,
}

impl TermStream {
    pub fn new(tab: TabId, palette: TermPalette) -> Self {
        Self {
            tab,
            state: StreamState::Detached,
            on: false,
            takes: false,
            shows: false,
            terminal: None,
            generation: 0,
            palette,
            waiting: VecDeque::new(),
            unread: 0,
            since_trim: 0,
            snap_failed: None,
            fit: None,
            has_keyboard: false,
            gone: None,
            out: Vec::new(),
        }
    }

    pub fn tab(&self) -> TabId {
        self.tab
    }

    pub fn state(&self) -> StreamState {
        self.state
    }

    /// Why it is [`StreamState::Closed`].
    pub fn gone(&self) -> Option<&Refusal> {
        self.gone.as_ref()
    }

    pub fn terminal(&self) -> Option<&Terminal> {
        self.terminal.as_ref()
    }

    /// The copy, to scroll or select in. Its content is the stream's alone to change.
    pub fn terminal_mut(&mut self) -> Option<&mut Terminal> {
        self.terminal.as_mut()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Bytes received and not parsed.
    pub fn unread(&self) -> usize {
        self.unread
    }

    /// What to say, oldest first.
    pub fn take_outgoing(&mut self) -> Vec<Outgoing> {
        std::mem::take(&mut self.out)
    }

    /// The invariants (tests run it after every step).
    pub fn check(&self) {
        let queued: usize = self.waiting.iter().map(|w| if let Waiting::Data(b, at) = w { b.len() - at } else { 0 }).sum();
        assert_eq!(queued, self.unread, "unread bytes are the queue's");
        assert!(!self.shows || self.terminal.is_some(), "a copy that shows it is there");
        assert_eq!(self.state == StreamState::Live, self.on && self.shows, "live is what is on this link and shown");
        assert_eq!(self.gone.is_some(), self.state == StreamState::Closed);
        assert!(!self.ended() || self.waiting.is_empty(), "nothing waits on a stream that ended");
    }

    fn ended(&self) -> bool {
        matches!(self.state, StreamState::Detached | StreamState::Closed)
    }

    // ---- attach, detach ----

    /// Asks for the terminal. The last copy stays to look at until the picture comes.
    pub fn attach(&mut self) {
        if matches!(self.state, StreamState::Attaching | StreamState::Live) {
            return;
        }
        self.detach(); // (the session goes on from what it handed on: nothing of a stale one)
        (self.state, self.gone) = (StreamState::Attaching, None);
        self.out.push(Outgoing::Attach);
    }

    /// Ends the stream (a tab hidden for a while costs nothing). The copy stays, frozen.
    pub fn detach(&mut self) {
        if !self.ended() {
            self.out.push(Outgoing::Detach);
        }
        if self.state != StreamState::Closed {
            self.end(StreamState::Detached);
        }
    }

    /// The session comes back by itself, and says so: until then nothing is taken.
    pub fn link_lost(&mut self) {
        self.on = false;
        if self.state == StreamState::Live {
            self.state = StreamState::Attaching;
        }
    }

    /// The next attach is of somebody the session has not heard of.
    fn end(&mut self, state: StreamState) {
        self.state = state;
        (self.on, self.takes, self.shows) = (false, false, false);
        (self.fit, self.has_keyboard) = (None, false);
        self.waiting.clear();
        self.unread = 0;
    }

    // ---- from the core ----

    /// Nothing is parsed before [`TermStream::pump`]. What typed text never got there is for whoever shows it.
    pub fn hears(&mut self, what: InTerminal, now: Instant) {
        if self.ended() {
            return;
        }
        match what {
            InTerminal::On { is_new, takes, grid: _ } => {
                if is_new {
                    // (the copy of before stays to look at until the picture is there)
                    self.waiting.clear();
                    self.unread = 0;
                    self.shows = false;
                }
                (self.on, self.takes) = (true, takes);
                if is_new || self.state != StreamState::Stale {
                    self.is_shown(self.shows);
                }
            }
            InTerminal::Picture { grid, format, bytes } => {
                // it stands for everything before it
                self.unread = 0;
                self.waiting.clear();
                self.waiting.push_back(Waiting::Picture(grid, format, bytes));
            }
            InTerminal::Bytes(bytes) => {
                self.unread += bytes.len();
                self.waiting.push_back(Waiting::Data(bytes, 0));
                while self.unread > CREDIT {
                    self.step(usize::MAX, now, &mut Pumped::default());
                }
            }
            InTerminal::Size(grid) => self.waiting.push_back(Waiting::Size(grid)),
            InTerminal::GoDown => self.waiting.push_back(Waiting::Down),
            InTerminal::NotTyped { .. } => {}
            InTerminal::Gone(why) => {
                // its last output is still worth showing
                while !self.waiting.is_empty() {
                    self.step(usize::MAX, now, &mut Pumped::default());
                }
                self.generation += 1;
                self.end(StreamState::Closed);
                self.gone = Some(why);
            }
        }
    }

    fn is_shown(&mut self, shows: bool) {
        self.shows = shows;
        self.state = if self.on && shows { StreamState::Live } else { StreamState::Attaching };
    }

    /// Whether [`TermStream::pump`] has something to do.
    pub fn has_work(&self) -> bool {
        !self.waiting.is_empty() || self.terminal.as_ref().is_some_and(Terminal::restoring)
    }

    /// Parses what waits, then restores scrollback, until the budget is spent (at least a slice).
    /// `now` is the clock [`TermStream::tick`] is on; the budget is
    /// real time, whatever that says.
    pub fn pump(&mut self, budget: Duration, now: Instant) -> Pumped {
        let start = Instant::now();
        let mut done = Pumped::default();
        while self.has_work() {
            if self.waiting.is_empty() {
                self.history_step();
                done.changed = true;
            } else {
                self.step(SLICE, now, &mut done);
            }
            if start.elapsed() >= budget {
                break;
            }
        }
        done.more = self.has_work();
        done
    }

    /// Takes the oldest thing waiting, or the first `most` bytes of it.
    fn step(&mut self, most: usize, now: Instant, done: &mut Pumped) {
        let Some(first) = self.waiting.front_mut() else { return };
        if let Waiting::Data(bytes, at) = first {
            let part = &bytes[*at..bytes.len().min(at.saturating_add(most))];
            let n = part.len();
            if self.shows
                && let Some(t) = &mut self.terminal
            {
                t.write(part);
                self.generation += 1;
                self.since_trim += n;
                if self.since_trim >= CONT_TRIM_EVERY && t.at_ground() {
                    t.set_continuation_max(0);
                    t.set_continuation_max(CONTINUATION_MAX);
                    self.since_trim = 0;
                }
                done.changed = true;
            }
            *at += n;
            if *at == bytes.len() {
                self.waiting.pop_front();
            }
            self.unread -= n;
            return;
        }
        match self.waiting.pop_front() {
            Some(Waiting::Picture(grid, format, bytes)) => self.take_picture(grid, format, bytes, now, done),
            Some(Waiting::Size(grid)) => self.take_size(grid, done),
            Some(Waiting::Down) => {
                if let Some(t) = &mut self.terminal {
                    t.scroll_to_bottom();
                    done.went_down = true;
                }
            }
            _ => {}
        }
    }

    fn take_picture(&mut self, grid: Grid, format: SnapshotFormat, bytes: Vec<u8>, now: Instant, done: &mut Pumped) {
        match snapshot::restore(grid, format, bytes) {
            Ok(mut t) => {
                apply_palette(&mut t, &self.palette);
                self.terminal = Some(t);
                self.since_trim = 0;
                self.snap_failed = None;
                self.generation += 1;
                self.is_shown(true);
                *done = Pumped { changed: true, replaced: true, ..*done };
            }
            Err(e) => {
                eprintln!("Deckhand: {}: {e}", self.tab);
                self.snap_failed = Some(now);
                (self.shows, self.state) = (false, StreamState::Stale); // what follows is relative to it
            }
        }
    }

    fn take_size(&mut self, grid: Grid, done: &mut Pumped) {
        if !self.shows {
            return;
        }
        // scrollback still to come can't be applied after a reflow: the rest of the picture first
        self.finish_history();
        if let Some(t) = &mut self.terminal {
            let _ = t.resize(grid.cols, grid.rows, u32::from(grid.width / grid.cols), u32::from(grid.height / grid.rows));
            self.generation += 1;
            done.changed = true;
        }
    }

    fn history_step(&mut self) {
        if let Some(t) = &mut self.terminal {
            if let Err(e) = t.restore_history() {
                eprintln!("Deckhand: {}: a picture's scrollback did not decode: {e}", self.tab);
            }
            self.generation += 1;
        }
    }

    /// Restores all of the scrollback now.
    pub fn finish_history(&mut self) {
        while self.terminal.as_ref().is_some_and(Terminal::restoring) {
            self.history_step();
        }
    }

    /// Attaches a stale stream again, a picture that did not decode at most once a second.
    /// Some: when to call it next.
    pub fn tick(&mut self, now: Instant) -> Option<Instant> {
        if self.state != StreamState::Stale {
            return None;
        }
        let due = self.snap_failed.map_or(now, |at| at + SNAP_FAIL_GAP);
        if now < due {
            return Some(due);
        }
        self.attach();
        None
    }

    // ---- to the core ----

    /// Whether input goes to the program. Not before the picture is there: what it is encoded for (bracketed paste, the
    /// keyboard's and the mouse's modes) is what the copy says, and until then that is the terminal of before, or none.
    pub fn takes_input(&self) -> bool {
        self.state == StreamState::Live && self.takes
    }

    /// Input for the program. Dropped unless [`TermStream::takes_input`]: it is never kept for a
    /// program that may be another by then.
    pub fn input(&mut self, by_itself: bool, bytes: Vec<u8>) {
        if self.takes_input() && !bytes.is_empty() {
            self.out.push(Outgoing::Types { by_itself, bytes });
        }
    }

    /// Who has the keyboard now (the core tells a program that asked). Said once.
    pub fn focus(&mut self, focused: bool) {
        if !self.ended() && std::mem::replace(&mut self.has_keyboard, focused) != focused {
            self.out.push(Outgoing::Focus(focused));
        }
    }

    /// Whether [`TermStream::fits`] would say it.
    pub fn would_fit(&self, grid: Grid) -> bool {
        !self.ended() && self.fit != Some(grid)
    }

    /// The grid the pane has room for, said once for each. The copy follows if the core sizes the terminal so.
    pub fn fits(&mut self, grid: Grid) {
        if self.would_fit(grid) {
            self.fit = Some(grid);
            self.out.push(Outgoing::Fits(grid));
        }
    }

    /// The look changed. (The core sets its own copy's colours: they are not in the stream.)
    pub fn set_palette(&mut self, palette: TermPalette) {
        if self.palette == palette {
            return;
        }
        if let Some(t) = &mut self.terminal {
            apply_palette(t, &palette);
        }
        self.palette = palette;
    }

    pub fn palette(&self) -> &TermPalette {
        &self.palette
    }
}

fn apply_palette(t: &mut Terminal, p: &TermPalette) {
    t.set_default_colors(p.fg, p.bg, p.cursor, &p.colors());
}
