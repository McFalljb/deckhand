//! A terminal's emulator. What its program prints goes in, in whatever pieces, and out come its screen, what the program is
//! answered, and what it says of itself. This is the only one that answers: a client's copy gets the same bytes and is silent.
//!
//! ```ignore
//! let mut vt = Vt::new(size, &Look::of("deckhand", false))?;
//! vt.feed(sent_to_a_core_before, Read::Again, now);  // it was answered then, or never will be
//! let heard = vt.feed(bytes, Read::First, now);
//! input(child, &heard.answers);                      // all of it, before anything that is typed after it
//! if heard.marks { show(vt.marks().loudest(), vt.marks().prompt()) }
//! input(child, &vt.resize(size, Read::First)?);      // some programs ask to be told of a new size
//! input(child, vt.wear(&Look::of("warm", true)));    // and of new colours
//! let picture = vt.terminal().snapshot()?;           // at any byte, also in the middle of a sequence
//! let mut vt = Vt::of(picture, vt.size(), vt.marks().clone(), &look)?;
//! input(child, &vt.resize(size_of_now, Read::First)?); // nothing happens if it is the same
//! ```
#![cfg_attr(not(test), expect(dead_code, reason = "`viewers` and `child` are its users"))]

use std::{ffi::c_void, ptr::null, slice};

use deckhand_holder_wire::{launch::Size, limits::PIECE_MAX};
use deckhand_protocol::{
    agent::WaitsFor,
    text::{HostPath, Line, Wall},
    view::ReportedState,
};
use ghostty_sys::{Cursor, Error, RenderState, Terminal, raw::*};

use super::{
    look::Look,
    marks::{self, Marks, Prompt},
};

/// Memory for what has scrolled away, not a number of lines. The oldest go a page of memory at a time, so two copies of one
/// terminal can differ in how many of them they still have.
pub const SCROLLBACK_MAX: usize = 20 << 20;
/// The longest beginning of a sequence that a picture can be taken in: the library reads an OSC of 8 MiB, and there is room
/// for what comes before it. In a longer one (only an image sent whole can be that) there is no picture until it ends.
pub const CONTINUATION_MAX: usize = 9 << 20;
/// The library keeps the memory that a long sequence took. After so many bytes it is given back.
const TRIM_EVERY: usize = 1 << 20;

/// Whether what is read is read for the first time. What a program asked in what a core had already been sent isn't answered
/// again: it would take the answer for something typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Read {
    First,
    Again,
}

#[derive(Debug, Default, PartialEq, Eq)]
#[must_use = "the program waits for its answers"]
pub struct Heard {
    /// For the program's input, all of it. It can be long: 30 bytes for each that asked, and a list of questions that is up to
    /// 1 MiB long is answered at its end. What the program doesn't take in time is refused where it goes in, never left out here.
    pub answers: Vec<u8>,
    /// What `marks` says has changed.
    pub marks: bool,
    /// Even two identical prompt marks are two events.
    pub prompt: bool,
}

pub struct Vt {
    terminal: Terminal,
    marks: Marks,
    light: bool,
    /// As it was said last, in whole pixels: the library knows whole cells.
    size: Size,
    /// Bytes since the last trim.
    untrimmed: usize,
}

impl Vt {
    /// A new program's.
    pub fn new(size: Size, look: &Look) -> Result<Self, Error> {
        assert!(size.fits(), "whoever reads a size asks it that");
        let mut terminal = Terminal::new(size.columns, size.rows)?;
        // a family of emoji is one character, as in Ghostty
        terminal.set_dec_mode(2027, true);
        let [width, height] = cell(size);
        terminal.resize(size.columns, size.rows, width, height)?;
        Ok(Self::with(terminal, size, Marks::default(), look))
    }
    /// One from a picture, with the size and the marks that it had then: they are kept beside the picture. Refused if picture
    /// and size don't belong together. (80 and 132 columns can be the program's own doing, and leave the pixels as they were:
    /// see `resize`.) The program isn't told of colours that are others by now: `wear` says what it is to hear.
    pub fn of(picture: Vec<u8>, size: Size, marks: Marks, look: &Look) -> Result<Self, Error> {
        let is_its_own = |rows, columns| rows == size.rows && [size.columns, 80, 132].contains(&columns);
        if !size.fits() || !says_its_size(&picture).is_some_and(|(columns, rows)| is_its_own(rows, columns)) {
            return Err(Error::InvalidValue);
        }
        #[cfg(test)]
        RESTORED.set(RESTORED.get() + 1);
        let mut terminal = Terminal::restore(picture, CONTINUATION_MAX)?;
        // (first there is only the screen. What has scrolled away and the images come one by one)
        while terminal.restore_history()? {}
        if is_its_own(terminal.rows(), terminal.cols()) && terminal.pixel_size() == whole(size) { Ok(Self::with(terminal, size, marks, look)) } else { Err(Error::InvalidValue) }
    }
    fn with(mut terminal: Terminal, size: Size, marks: Marks, look: &Look) -> Self {
        terminal.set_scrollback_max(SCROLLBACK_MAX);
        terminal.set_continuation_max(CONTINUATION_MAX);
        // a program can't have the core read a file for it (the library's own default, too)
        terminal.refuse_kitty_files();
        let calls: [(GhosttyTerminalOption, *const c_void); 5] = [
            (GHOSTTY_TERMINAL_OPT_WRITE_PTY, on_answer as *const c_void),
            (GHOSTTY_TERMINAL_OPT_SIZE, on_size as *const c_void),
            (GHOSTTY_TERMINAL_OPT_COLOR_SCHEME, on_scheme as *const c_void),
            (GHOSTTY_TERMINAL_OPT_PROGRAM_STATUS, on_status as *const c_void),
            (GHOSTTY_TERMINAL_OPT_SEMANTIC_PROMPT, on_prompt as *const c_void),
        ];
        for (option, call) in calls {
            // SAFETY: a live terminal, and each function has the type that the header names for its option.
            unsafe { ghostty_terminal_set(terminal.as_raw(), option, call) };
        }
        let mut vt = Self { terminal, marks, light: look.light, size, untrimmed: 0 };
        let _ = vt.wear(look);
        vt
    }

    /// So much memory for what has scrolled away, as with much more of it.
    #[cfg(test)]
    pub fn keeps(&mut self, scrollback: usize) {
        self.terminal.set_scrollback_max(scrollback);
    }
    /// What the program printed next, at most a piece of the holder's.
    pub fn feed(&mut self, bytes: &[u8], read: Read, now: Wall) -> Heard {
        assert!(bytes.len() <= PIECE_MAX, "the holder sends no more at once");
        let ((), heard) = self.listen(read, now, |terminal| terminal.write(bytes));
        self.untrimmed += bytes.len();
        if self.untrimmed >= TRIM_EVERY && self.terminal.at_ground() {
            // (nothing is unfinished here, so nothing is forgotten. The empty OSC does nothing but take the last one's place,
            // whose text the library keeps until then: 8 MiB after a large copy to the clipboard)
            self.terminal.write(b"\x1b]\x07");
            self.terminal.set_continuation_max(0);
            self.terminal.set_continuation_max(CONTINUATION_MAX);
            self.untrimmed = 0;
        }
        heard
    }
    /// What comes back is for the program, if it asked to be told of a new size (mode 2048). Where the terminal has it already
    /// nothing happens: the library would end a program's synchronized output. (A program can have set other columns itself, by
    /// modes 40 and 3. Then the size of before is a new one.)
    pub fn resize(&mut self, size: Size, read: Read) -> Result<Vec<u8>, Error> {
        assert!(size.fits(), "whoever reads a size asks it that");
        if self.has(size) {
            self.size = size;
            return Ok(Vec::new());
        }
        let [width, height] = cell(size);
        // (no mark is made here, so no time is needed)
        let (done, heard) = self.listen(read, Wall::at(0), |terminal| terminal.resize(size.columns, size.rows, width, height));
        done?;
        self.size = size;
        Ok(heard.answers)
    }
    /// Whether the screen itself has this size, as far as whole cells go. It may not have even the one that was said last: a
    /// program can have set other columns since.
    pub fn has(&self, size: Size) -> bool {
        (self.terminal.cols(), self.terminal.rows(), self.terminal.pixel_size()) == (size.columns, size.rows, whole(size))
    }
    /// The colours from now on. Those that the program has set stay. What comes back is for the program, if it asked to be told
    /// (mode 2031), also when it is as light as before: it then asks for the colours again.
    #[must_use = "the program asked to be told"]
    pub fn wear(&mut self, look: &Look) -> &'static [u8] {
        self.light = look.light;
        self.terminal.set_default_colors(look.fg, look.bg, look.cursor, &look.palette);
        match (self.terminal.dec_mode(2031), self.light) {
            (Some(true), true) => b"\x1b[?997;2n",
            (Some(true), false) => b"\x1b[?997;1n",
            _ => b"",
        }
    }

    /// The screen, to look at and to take a picture of.
    pub fn terminal(&self) -> &Terminal {
        &self.terminal
    }
    /// How its cursor looks. (That can be read only of one that may be changed.)
    pub fn cursor(&mut self) -> Result<Cursor, Error> {
        let mut drawn = RenderState::new()?;
        drawn.update(&mut self.terminal)?;
        Ok(drawn.cursor())
    }
    /// As it was said last.
    pub fn size(&self) -> Size {
        self.size
    }
    pub fn title(&self) -> Line {
        Line::cleaned(&self.terminal.title())
    }
    /// Where relative links start, if the program said so. `host`: what this machine is called.
    pub fn folder(&self, host: &str) -> Option<HostPath> {
        marks::folder(&self.terminal.pwd(), host)
    }
    pub fn marks(&self) -> &Marks {
        &self.marks
    }
    /// To say that its program has gone, or that the user has looked.
    pub fn marks_mut(&mut self) -> &mut Marks {
        &mut self.marks
    }

    /// Does something with the terminal, and hears what the library calls back meanwhile. At any other time nobody listens.
    fn listen<T>(&mut self, read: Read, now: Wall, act: impl FnOnce(&mut Terminal) -> T) -> (T, Heard) {
        let mut ear = Ear { marks: &mut self.marks, light: self.light, cell: cell(self.size), read, now, heard: Heard::default() };
        let raw = self.terminal.as_raw();
        // SAFETY: a live terminal. It is told of `ear` only for as long as `act` takes, and nothing else touches `ear` then.
        unsafe { ghostty_terminal_set(raw, GHOSTTY_TERMINAL_OPT_USERDATA, (&raw mut ear).cast()) };
        let done = act(&mut self.terminal);
        // SAFETY: as above.
        unsafe { ghostty_terminal_set(raw, GHOSTTY_TERMINAL_OPT_USERDATA, null()) };
        (done, ear.heard)
    }
}

#[cfg(test)]
thread_local!(pub(super) static RESTORED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }); // (how often the library was given one)
/// The columns and rows that a picture says it has, before the library makes room for so many. They are the first that its first record has,
/// number 1 (`ghostty/vt/snapshot.h`): behind the ten bytes that every picture begins with, and ten of the record's own.
pub(super) fn says_its_size(picture: &[u8]) -> Option<(u16, u16)> {
    let number = |at: usize| Some(u16::from_le_bytes([*picture.get(at)?, *picture.get(at + 1)?]));
    (picture.starts_with(b"GHOSTSNP") && number(10)? == 1).then_some((number(20)?, number(22)?))
}
/// How large a cell is, in whole pixels, and 0 where nobody knows.
fn cell(size: Size) -> [u32; 2] {
    [size.width / size.columns, size.height / size.rows].map(u32::from)
}
/// How large all of them are together. That can be less than what there is: a cell is whole pixels.
fn whole(size: Size) -> (u32, u32) {
    let [width, height] = cell(size);
    (u32::from(size.columns) * width, u32::from(size.rows) * height)
}

// ---- what the library calls while it reads. A panic in here ends the core, since it can't pass through C

struct Ear<'a> {
    marks: &'a mut Marks,
    light: bool,
    cell: [u32; 2],
    read: Read,
    now: Wall,
    heard: Heard,
}

/// # Safety
/// `userdata` is what `listen` set, and the reference is gone before the library is called again.
unsafe fn ear<'a>(userdata: *mut c_void) -> Option<&'a mut Ear<'a>> {
    // SAFETY: the caller's promise; null when nobody listens.
    unsafe { userdata.cast::<Ear<'a>>().as_mut() }
}

/// # Safety
/// `text` is one that the library lent for the call.
unsafe fn lent<'a>(text: GhosttyString) -> &'a [u8] {
    // SAFETY: the caller's promise.
    if text.len == 0 { &[] } else { unsafe { slice::from_raw_parts(text.ptr, text.len) } }
}

/// What the program is answered, one whole answer at a time.
unsafe extern "C" fn on_answer(_: GhosttyTerminal, userdata: *mut c_void, data: *const u8, len: usize) {
    // SAFETY: as `ear` and `lent` ask.
    let (Some(ear), answer) = (unsafe { ear(userdata) }, unsafe { lent(GhosttyString { ptr: data, len }) }) else { return };
    if ear.read == Read::First {
        ear.heard.answers.extend_from_slice(answer);
    }
}

/// How large it is. Where nobody knows a cell's size there is no answer: a size of 0 is one that programs divide by.
/// CSI 14 t is then answered as cells times a cell's size, as in Ghostty, so it fits 16 t and 18 t. The exact pixels are the PTY's to tell.
unsafe extern "C" fn on_size(terminal: GhosttyTerminal, userdata: *mut c_void, size: *mut GhosttySizeReportSize) -> bool {
    // SAFETY: as `ear` asks.
    let Some(ear) = (unsafe { ear(userdata) }) else { return false };
    let [cell_width, cell_height] = ear.cell;
    if cell_width == 0 || cell_height == 0 {
        return false;
    }
    let [columns, rows] = [GHOSTTY_TERMINAL_DATA_COLS, GHOSTTY_TERMINAL_DATA_ROWS].map(|key| {
        let mut it = 0u16;
        // SAFETY: a live terminal, which may be read in a call. Both keys give a `u16`.
        unsafe { ghostty_terminal_get(terminal, key, (&raw mut it).cast()) };
        it
    });
    // SAFETY: the library's, to be written.
    unsafe { *size = GhosttySizeReportSize { rows, columns, cell_width, cell_height } };
    true
}

unsafe extern "C" fn on_scheme(_: GhosttyTerminal, userdata: *mut c_void, scheme: *mut GhosttyColorScheme) -> bool {
    // SAFETY: as `ear` asks.
    let Some(ear) = (unsafe { ear(userdata) }) else { return false };
    // SAFETY: the library's, to be written.
    unsafe { *scheme = if ear.light { GHOSTTY_COLOR_SCHEME_LIGHT } else { GHOSTTY_COLOR_SCHEME_DARK } };
    true
}

unsafe extern "C" fn on_status(_: GhosttyTerminal, userdata: *mut c_void, report: *const GhosttyTerminalProgramStatus) {
    // SAFETY: as `ear` asks, and a report is there for the call.
    let (Some(ear), report) = (unsafe { ear(userdata) }, unsafe { &*report }) else { return };
    // SAFETY: as `lent` asks.
    let [id, app, title, message] = [report.id, report.app, report.title, report.message].map(|text| unsafe { lent(text) });
    let state = match report.state {
        GHOSTTY_PROGRAM_STATUS_STATE_IDLE => ReportedState::Idle,
        GHOSTTY_PROGRAM_STATUS_STATE_WORKING => ReportedState::Working,
        GHOSTTY_PROGRAM_STATUS_STATE_DONE => ReportedState::Done,
        GHOSTTY_PROGRAM_STATUS_STATE_BLOCKED => ReportedState::Waiting,
        GHOSTTY_PROGRAM_STATUS_STATE_ERROR => ReportedState::Error,
        GHOSTTY_PROGRAM_STATUS_STATE_CLEAR => {
            ear.heard.marks |= ear.marks.clear(id);
            return;
        }
        _ => return,
    };
    let waits_for = match report.kind {
        GHOSTTY_PROGRAM_STATUS_KIND_PERMISSION => Some(WaitsFor::Permission),
        GHOSTTY_PROGRAM_STATUS_KIND_QUESTION => Some(WaitsFor::Question),
        GHOSTTY_PROGRAM_STATUS_KIND_AUTH => Some(WaitsFor::SignIn),
        _ => None,
    };
    ear.marks.say(state, waits_for, u8::try_from(report.progress).ok(), [id, app, title, message], ear.now);
    ear.heard.marks = true;
}

unsafe extern "C" fn on_prompt(_: GhosttyTerminal, userdata: *mut c_void, event: *const GhosttyTerminalSemanticPrompt) {
    // SAFETY: as `ear` asks, and an event is there for the call.
    let (Some(ear), event) = (unsafe { ear(userdata) }, unsafe { &*event }) else { return };
    let prompt = match (event.kind, event.prompt_kind) {
        // a new prompt: whatever ran before has ended
        (GHOSTTY_SEMANTIC_PROMPT_PROMPT_START, GHOSTTY_SEMANTIC_PROMPT_PROMPT_PRIMARY) => {
            ear.heard.marks |= ear.marks.ended();
            ear.heard.prompt = true;
            Prompt::Shown
        }
        (GHOSTTY_SEMANTIC_PROMPT_INPUT_START, _) => Prompt::Shown,
        (GHOSTTY_SEMANTIC_PROMPT_OUTPUT_START, _) => Prompt::Left,
        _ => return,
    };
    ear.heard.marks |= ear.marks.prompts(prompt);
}

#[cfg(test)]
impl Vt {
    /// What holds between any two calls.
    pub(super) fn check(&self) {
        assert_eq!((self.terminal.continuation_max(), self.terminal.scrollback_max()), (CONTINUATION_MAX, Some(SCROLLBACK_MAX)));
        assert!(self.untrimmed < TRIM_EVERY || !self.terminal.at_ground());
        assert!(self.size.fits() && self.terminal.rows() == self.size.rows && [self.size.columns, 80, 132].contains(&self.terminal.cols()));
        assert_eq!(self.terminal.pixel_size(), whole(self.size));
        self.marks.check();
    }
}
#[cfg(test)]
pub(super) mod tests;
