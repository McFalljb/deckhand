//! One terminal's stream from the core (src/core/term_stream.odin has the messages): the window's
//! copy of the terminal, rebuilt from a snapshot and kept equal by parsing the same bytes, with each
//! resize at its byte offset. Pure: frames in, frames out, no sockets and no clock of its own.
//!
//! Flow control: the core sends at most [`CREDIT`] bytes of DATA the window has not taken. Frames
//! wait here until [`TermStream::pump`] parses them, within a time budget a frame, and only then is
//! their credit given back: a flood is slowed at its source and never piles up in the window.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use deckhand_wire::msg::PROTOCOL_VERSION;
use deckhand_wire::{Frame, Kind};
use ghostty_sys::Terminal;
use serde::Deserialize;
use serde_json::json;

use crate::palette::TermPalette;
use crate::snapshot::{self, CONTINUATION_MAX, MAX_COLS, MAX_ROWS};

/// DATA the window may have unread (STREAM_CREDIT).
pub const CREDIT: usize = 256 * 1024;
/// Input goes out in frames of at most this.
const INPUT_FRAME: usize = 64 * 1024;
/// A snapshot that did not decode is asked for again this much later, not at once.
const SNAP_FAIL_GAP: Duration = Duration::from_secs(1);
/// Parsed this much, the buffer kept for unfinished sequences is given back (CONT_TRIM_EVERY).
const CONT_TRIM_EVERY: usize = 1024 * 1024;
/// Parsed between two looks at the clock.
const SLICE: usize = 16 * 1024;

/// What to send the core, in order: `channel` 0 carries JSON as DATA.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outgoing {
    pub channel: u32,
    pub kind: Kind,
    pub payload: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamState {
    /// no stream asked for
    Detached,
    /// waiting for the core's answer, or for the first snapshot
    Attaching,
    Live,
    /// what the copy shows can't be continued: attached again by [`TermStream::tick`]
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
    /// the budget ran out with work left: pump again next frame
    pub more: bool,
}

#[derive(Debug)]
enum Waiting {
    /// bytes, and how many of them are parsed
    Data(Vec<u8>, usize),
    Snapshot(Vec<u8>),
    Resize(Vec<u8>),
}

#[derive(Deserialize)]
struct Resize {
    offset: u64,
    cols: u16,
    rows: u16,
    xpixel: u32,
    ypixel: u32,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Message {
    #[serde(rename = "type")]
    kind: String,
    id: String,
    tab_id: u64,
    channel: u32,
    error: Option<String>,
}

/// The grid and cell size last asked for.
#[derive(Clone, Copy, PartialEq)]
struct Fit {
    cols: u16,
    rows: u16,
    cell: (f32, f32),
}

impl Fit {
    fn of(cols: u16, rows: u16, cell: (f32, f32)) -> Self {
        Self { cols: cols.clamp(2, MAX_COLS), rows: rows.clamp(2, MAX_ROWS), cell }
    }
}

/// Attaches asked for so far, by every stream of the process: no two have the same id, so an answer is
/// never taken for another's, not even for that of an earlier stream of the same tab.
static ATTACHES: AtomicU64 = AtomicU64::new(0);

pub struct TermStream {
    tab_id: u64,
    state: StreamState,
    channel: u32,
    /// the id of the attach that is not answered yet
    pending_attach: Option<String>,
    terminal: Option<Terminal>,
    /// the stream offset the copy has parsed up to
    offset: u64,
    /// changes with the terminal's content (a cache key)
    generation: u64,
    palette: TermPalette,
    waiting: VecDeque<Waiting>,
    /// DATA bytes in `waiting` that are not parsed: never over [`CREDIT`]
    unread: usize,
    /// DATA bytes parsed, their credit not sent yet
    uncredited: usize,
    since_trim: usize,
    snap_failed: Option<Instant>,
    fit: Option<Fit>,
    exit: Option<(i64, i64)>,
    out: Vec<Outgoing>,
}

impl TermStream {
    pub fn new(tab_id: u64, palette: TermPalette) -> Self {
        Self {
            tab_id,
            state: StreamState::Detached,
            channel: 0,
            pending_attach: None,
            terminal: None,
            offset: 0,
            generation: 0,
            palette,
            waiting: VecDeque::new(),
            unread: 0,
            uncredited: 0,
            since_trim: 0,
            snap_failed: None,
            fit: None,
            exit: None,
            out: Vec::new(),
        }
    }

    pub fn tab_id(&self) -> u64 {
        self.tab_id
    }

    pub fn state(&self) -> StreamState {
        self.state
    }

    /// The stream's channel (0: none yet).
    pub fn channel(&self) -> u32 {
        self.channel
    }

    pub fn terminal(&self) -> Option<&Terminal> {
        self.terminal.as_ref()
    }

    /// The copy, to scroll or select in. Its content is the stream's alone to change.
    pub fn terminal_mut(&mut self) -> Option<&mut Terminal> {
        self.terminal.as_mut()
    }

    pub fn offset(&self) -> u64 {
        self.offset
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// DATA bytes received and not parsed.
    pub fn unread(&self) -> usize {
        self.unread
    }

    /// The program's exit code and signal, if a snapshot said it had ended.
    pub fn exit(&self) -> Option<(i64, i64)> {
        self.exit
    }

    /// What to send, oldest first.
    pub fn take_outgoing(&mut self) -> Vec<Outgoing> {
        std::mem::take(&mut self.out)
    }

    /// The invariants (tests run it after every step).
    pub fn check(&self) {
        let queued: usize = self.waiting.iter().map(|w| if let Waiting::Data(b, at) = w { b.len() - at } else { 0 }).sum();
        assert_eq!(queued, self.unread, "unread bytes are the queue's");
        assert!(self.state != StreamState::Live || self.terminal.is_some(), "a live stream has a terminal");
        assert_eq!(self.pending_attach.is_some(), self.state == StreamState::Attaching && self.channel == 0, "an answer is waited for exactly while there is no channel");
        assert!(matches!(self.state, StreamState::Attaching | StreamState::Live | StreamState::Stale) || self.waiting.is_empty(), "nothing waits on a stream that ended");
    }

    fn json(&mut self, message: serde_json::Value) {
        self.out.push(Outgoing { channel: 0, kind: Kind::Data, payload: message.to_string().into_bytes() });
    }

    // ---- attach, detach ----

    /// Asks the core for the terminal. The last copy stays to look at until the snapshot comes.
    pub fn attach(&mut self) {
        if matches!(self.state, StreamState::Attaching | StreamState::Live) {
            return;
        }
        self.detach();
        self.state = StreamState::Attaching;
        let id = format!("t{}.{}", self.tab_id, ATTACHES.fetch_add(1, Ordering::Relaxed) + 1);
        self.json(json!({"v": PROTOCOL_VERSION, "type": "term.attach", "id": id, "tab_id": self.tab_id, "history_lines": 0}));
        self.pending_attach = Some(id);
    }

    /// Ends the stream (a tab hidden for a while costs nothing). The copy stays, frozen. An attach that
    /// is not answered yet is given up: its channel is detached when the answer comes.
    pub fn detach(&mut self) {
        if self.channel != 0 {
            self.detach_channel(self.channel);
        }
        self.end(StreamState::Detached);
    }

    fn detach_channel(&mut self, channel: u32) {
        self.json(json!({"v": PROTOCOL_VERSION, "type": "term.detach", "channel": channel}));
    }

    /// The connection to the core went: no channel of it means anything any more.
    pub fn disconnected(&mut self) {
        self.out.clear();
        self.fit = None; // the next core is told the size again
        if self.state != StreamState::Closed {
            self.end(StreamState::Detached);
        }
    }

    fn end(&mut self, state: StreamState) {
        self.channel = 0;
        self.pending_attach = None;
        self.waiting.clear();
        self.unread = 0;
        self.uncredited = 0;
        self.state = state;
    }

    // ---- from the core ----

    /// `term.attached` and `term.scroll`. True if it was this stream's. The answer to an attach that was
    /// given up is its tab's stream's too: the core has a channel open that nothing reads.
    pub fn on_json(&mut self, text: &str) -> bool {
        let Ok(m) = serde_json::from_str::<Message>(text) else { return false };
        match m.kind.as_str() {
            "term.attached" if m.tab_id == self.tab_id => {
                let opened = m.error.is_none() && m.channel != 0;
                if self.pending_attach.as_ref() == Some(&m.id) {
                    self.pending_attach = None;
                    if opened { self.channel = m.channel } else { self.end(StreamState::Closed) }
                } else if opened && m.channel != self.channel {
                    self.detach_channel(m.channel);
                }
                true
            }
            "term.scroll" if m.channel != 0 && m.channel == self.channel => {
                if let Some(t) = &mut self.terminal {
                    t.scroll_to_bottom();
                }
                true
            }
            _ => false,
        }
    }

    /// A frame. False: not this stream's channel. Nothing is parsed before [`TermStream::pump`].
    pub fn on_frame(&mut self, f: &Frame<'_>, now: Instant) -> bool {
        if self.channel == 0 || f.channel != self.channel {
            return false;
        }
        match Kind::from_u8(f.kind) {
            Some(Kind::Data) => {
                self.unread += f.payload.len();
                self.waiting.push_back(Waiting::Data(f.payload.to_vec(), 0));
                // more than the credit: a core that does not keep to it. Taken at once, so memory
                // stays bounded whoever sends.
                while self.unread > CREDIT {
                    let mut done = Pumped::default();
                    self.step(usize::MAX, now, &mut done);
                }
            }
            Some(Kind::Snapshot) => {
                // it stands for everything before it, which still counts as taken
                self.uncredited += self.unread;
                self.unread = 0;
                self.waiting.clear();
                self.waiting.push_back(Waiting::Snapshot(f.payload.to_vec()));
            }
            Some(Kind::Resize) => self.waiting.push_back(Waiting::Resize(f.payload.to_vec())),
            Some(Kind::Close) => {
                // its last output is still worth showing
                while !self.waiting.is_empty() {
                    let mut done = Pumped::default();
                    self.step(usize::MAX, now, &mut done);
                }
                self.generation += 1;
                self.end(StreamState::Closed);
            }
            Some(Kind::Credit | Kind::Focus) | None => {} // the window's to send; a newer core's
        }
        true
    }

    /// Whether [`TermStream::pump`] has something to do.
    pub fn has_work(&self) -> bool {
        !self.waiting.is_empty() || self.terminal.as_ref().is_some_and(Terminal::restoring)
    }

    /// Parses what waits, then restores scrollback, until the budget is spent (at least a slice).
    /// Then gives the core its credit back. `now` is the clock [`TermStream::tick`] is on; the budget is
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
        self.send_credit();
        done.more = self.has_work();
        done
    }

    fn send_credit(&mut self) {
        if self.uncredited > 0 && self.channel != 0 {
            let n = u32::try_from(self.uncredited).unwrap_or(u32::MAX);
            self.out.push(Outgoing { channel: self.channel, kind: Kind::Credit, payload: n.to_le_bytes().to_vec() });
            self.uncredited = 0;
        }
    }

    /// Takes the oldest thing waiting, or the first `most` bytes of it.
    fn step(&mut self, most: usize, now: Instant, done: &mut Pumped) {
        let Some(first) = self.waiting.front_mut() else { return };
        if let Waiting::Data(bytes, at) = first {
            let part = &bytes[*at..bytes.len().min(at.saturating_add(most))];
            let n = part.len();
            if self.state == StreamState::Live
                && let Some(t) = &mut self.terminal
            {
                t.write(part);
                self.offset += n as u64;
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
            self.uncredited += n;
            return;
        }
        match self.waiting.pop_front() {
            Some(Waiting::Snapshot(blob)) => self.take_snapshot(&blob, now, done),
            Some(Waiting::Resize(json)) => self.take_resize(&json, done),
            _ => {}
        }
    }

    fn take_snapshot(&mut self, blob: &[u8], now: Instant, done: &mut Pumped) {
        match snapshot::restore(blob) {
            Ok((mut t, meta)) => {
                apply_palette(&mut t, &self.palette);
                // the core sized it otherwise meanwhile: the next layout asks again
                if self.fit.is_some_and(|f| (f.cols, f.rows) != (t.cols(), t.rows())) {
                    self.fit = None;
                }
                self.terminal = Some(t);
                self.offset = meta.offset;
                self.exit = (meta.exited != 0).then_some((meta.exit_code, meta.exit_signal));
                self.since_trim = 0;
                self.snap_failed = None;
                self.generation += 1;
                self.state = StreamState::Live;
                *done = Pumped { changed: true, replaced: true, more: false };
            }
            Err(e) => {
                eprintln!("Deckhand: tab {}: {e}", self.tab_id);
                self.snap_failed = Some(now);
                self.state = StreamState::Stale; // what follows is relative to it
            }
        }
    }

    fn take_resize(&mut self, json: &[u8], done: &mut Pumped) {
        if self.state != StreamState::Live {
            return;
        }
        let Ok(r) = serde_json::from_slice::<Resize>(json) else { return };
        if !(2..=MAX_COLS).contains(&r.cols) || !(2..=MAX_ROWS).contains(&r.rows) {
            return;
        }
        if r.offset != self.offset {
            // never at another byte than the core's: the copy would wrap differently from then on
            eprintln!("Deckhand: tab {}: a resize at offset {}, this copy is at {}: attached again", self.tab_id, r.offset, self.offset);
            self.state = StreamState::Stale;
            return;
        }
        // scrollback still to come can't be applied after a reflow: the rest of the snapshot first
        self.finish_history();
        if let Some(t) = &mut self.terminal {
            let _ = t.resize(r.cols, r.rows, r.xpixel / u32::from(r.cols), r.ypixel / u32::from(r.rows));
            self.generation += 1;
            done.changed = true;
        }
    }

    fn history_step(&mut self) {
        if let Some(t) = &mut self.terminal {
            if let Err(e) = t.restore_history() {
                eprintln!("Deckhand: tab {}: a snapshot's scrollback did not decode: {e}", self.tab_id);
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

    /// Attaches a stale stream again, a snapshot that did not decode at most once a second.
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

    /// Whether input goes to the program. Not before the snapshot of a new channel is applied: what it
    /// is encoded for (bracketed paste, the keyboard's and the mouse's modes) is what the copy says, and
    /// until then that is the terminal of before, or none.
    pub fn takes_input(&self) -> bool {
        self.channel != 0 && self.state == StreamState::Live
    }

    /// Input for the program. Dropped unless [`TermStream::takes_input`]: it is never kept for a
    /// program that may be another by then.
    pub fn input(&mut self, bytes: &[u8]) {
        if !self.takes_input() {
            return;
        }
        for part in bytes.chunks(INPUT_FRAME) {
            self.out.push(Outgoing { channel: self.channel, kind: Kind::Data, payload: part.to_vec() });
        }
    }

    /// The terminal gained or lost the keyboard (the core tells a program that asked).
    pub fn focus(&mut self, focused: bool) {
        if self.channel != 0 {
            self.out.push(Outgoing { channel: self.channel, kind: Kind::Focus, payload: vec![u8::from(focused)] });
        }
    }

    /// Whether [`TermStream::request_size`] would ask for it.
    pub fn would_resize(&self, cols: u16, rows: u16, cell: (f32, f32)) -> bool {
        self.fit != Some(Fit::of(cols, rows, cell))
    }

    /// Asks for the grid the pane fits, once for each. The copy follows when the core's resize comes.
    pub fn request_size(&mut self, cols: u16, rows: u16, cell: (f32, f32)) {
        let fit = Fit::of(cols, rows, cell);
        if self.fit == Some(fit) {
            return;
        }
        self.fit = Some(fit);
        self.json(json!({"v": PROTOCOL_VERSION, "type": "term.resize", "tab_id": self.tab_id, "cols": fit.cols, "rows": fit.rows, "cell_w": cell.0, "cell_h": cell.1}));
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
