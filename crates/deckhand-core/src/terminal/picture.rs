//! A terminal's picture, for a viewer that has nothing of it or too little: all of the screen, and as much above it as fits. The
//! oldest rows go first, then the images, then all rows above. **What can be seen now is never cut.**
//!
//! In Ghostty's own format it is exact, and only for this machine's window. As text that any terminal draws, for a browser or
//! another machine, it lacks what no text can say:
//! - images and protected cells;
//! - prompt marks: what a shell clears at a prompt isn't among the rows above then, as it is here;
//! - the background of the last cell in a row where a wide letter found no room;
//! - that a new size came in the middle of a letter of several: its parts stand in two rows here;
//! - of a cursor that was put away (`ESC 7`, `?1049h`) all but where it is.
//!
//! Three more things that it lacks can come to light on the screen, and then there is a new one (`Lacks`).
//!
//! One that couldn't be made is tried again when its time comes, however many ask.
//!
//! **What it costs** (release build, 200 x 50 cells, all of them coloured): for a browser 2 to 8 ms, for this machine's window 6 to
//! 13, and for another machine, with 2 MiB of text, 10 to 36. So long the core does nothing else. Only what a program can do to
//! its own terminal takes longer (`vt::tests::harm::SLOWEST`).

use std::{collections::BTreeMap, io::Write as _, time::Duration};

use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{
    caller::Caller,
    frame::{Channel, Frame, HEADER_BYTES, SnapshotFormat},
    limits::FRAME_BYTES_MAX,
    message::PictureFormat,
};
use ghostty_sys::{CursorShape, Error, Point, PointSpace, Rgb, Screen, Terminal};

use super::{
    Terminals, size,
    vt::{CONTINUATION_MAX, SCROLLBACK_MAX, Vt},
};
use crate::limits::{PICTURE_AGAIN, PICTURE_AGAIN_MAX, PICTURE_FOR_BROWSER_MAX, PICTURE_FOR_MACHINE_MAX, PICTURE_FOR_WINDOW_MAX};

/// With less than this above the screen, images go before more of it does.
const ROWS_BEFORE_IMAGES: usize = 64 << 10;
/// Rows above the screen that a picture in text has at first. How large they are says how many will fit.
const FIRST_ROWS: usize = 64;

/// So many rows above the screen are seen again if it gets larger, or wider: then its lines take fewer rows.
const ROWS_THAT_COME_BACK: usize = 300;

/// Whom it is for. That says its format and how large it may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum For {
    /// The exact one, for a reader that trusts it.
    Window,
    Browser,
    /// Another machine, and a window here that can't read the exact one.
    Machine,
}
impl For {
    /// `None`: they can't read any that they would get.
    pub fn of(who: &Caller, reads: &[PictureFormat]) -> Option<Self> {
        match who {
            Caller::UserHere {} if reads.contains(&PictureFormat::Ghostty) => Some(Self::Window),
            _ if !reads.contains(&PictureFormat::Vt) => None,
            Caller::UserInBrowser { .. } => Some(Self::Browser),
            _ => Some(Self::Machine),
        }
    }
    pub fn format(self) -> SnapshotFormat {
        if self == Self::Window { SnapshotFormat::Ghostty } else { SnapshotFormat::Vt }
    }
    /// How large all of it may be, in bytes. **And one that is of the screen alone:** in a browser that has no limit of its own.
    fn most(self) -> (usize, usize) {
        match self {
            Self::Window => (PICTURE_FOR_WINDOW_MAX, PICTURE_FOR_WINDOW_MAX),
            Self::Browser => (PICTURE_FOR_BROWSER_MAX, PICTURE_FOR_MACHINE_MAX),
            Self::Machine => (PICTURE_FOR_MACHINE_MAX, PICTURE_FOR_MACHINE_MAX),
        }
    }
}

/// Of its frame, before the picture itself: the head, the offset, the size and the format.
const BEFORE_PICTURE: usize = HEADER_BYTES + 17;
const _: () = assert!(PICTURE_FOR_WINDOW_MAX + BEFORE_PICTURE - HEADER_BYTES == FRAME_BYTES_MAX as usize);

/// There is none in the middle of a sequence that is too long for it. The next attempt is at `at`, whoever asks: that belongs to
/// the terminal.
#[derive(Debug)]
pub(super) struct Later {
    at: Moment,
    pause: Duration,
}
pub(super) type Laters = BTreeMap<(ChildKey, For), Later>;

/// When it can be tried to make one.
pub(super) fn when(all: &Laters, child: ChildKey, whom: For) -> Moment {
    all.get(&(child, whom)).map_or(Moment(0), |later| later.at)
}
/// Makes one for whoever has this channel: its frame, and what the picture lacks. `None`: there is none now, but `when`.
pub(super) fn make(terminals: &mut Terminals, of: (ChildKey, For), channel: Channel, now: Moment) -> Option<(Vec<u8>, Lacks)> {
    let mut frame = vec![0; BEFORE_PICTURE];
    let screen = terminals.screen_mut(of.0)?;
    let (offset, drawn, grid) = (screen.tail.end().offset, draw(&mut screen.vt, of.1, &mut frame), size::grid(screen.vt.size()));
    let Ok(lacks) = drawn else {
        let pause = terminals.no_picture.get(&of).map_or(PICTURE_AGAIN, |later| (2 * later.pause).min(PICTURE_AGAIN_MAX));
        terminals.no_picture.insert(of, Later { at: now.after(pause), pause });
        return None;
    };
    terminals.no_picture.remove(&of);
    let (head, _) = Frame::Snapshot { channel, offset, grid, format: of.1.format(), bytes: &frame[BEFORE_PICTURE..] }.head();
    frame[..BEFORE_PICTURE].copy_from_slice(&head);
    Some((frame, lacks))
}

/// Adds it to `out`, and says what it lacks. An error: there is none now, in the middle of a sequence that is too long. Later
/// there is one.
fn draw(vt: &mut Vt, whom: For, out: &mut Vec<u8>) -> Result<Lacks, Error> {
    let above = match whom.format() {
        SnapshotFormat::Ghostty => exact(vt.terminal(), out, whom.most().0),
        SnapshotFormat::Vt => text(vt, out, whom.most()),
    }?;
    Ok(Lacks::of(vt, whom.format(), above))
}
/// What such a picture of a terminal lacks, and what can be seen later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Lacks {
    /// The screen behind the one that is shown: seen once the program goes back to it.
    behind: bool,
    /// Which rows are one line (`Terminal::has_torn_lines`): seen once there are more or fewer columns than these.
    lines: Option<u16>,
    /// Older rows. A larger window shows rows from above again.
    above: Option<Above>,
}
/// Of a picture without the oldest rows: its columns and rows, and how many rows of whole lines it has above the screen. (Those on
/// the screen don't count: once the program has cleared it, all that another size shows comes down from above.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Above {
    size: (u16, u16),
    whole: usize,
}
impl Lacks {
    /// `above`: how many rows the picture has above the screen.
    fn of(vt: &Vt, format: SnapshotFormat, above: usize) -> Self {
        let it = vt.terminal();
        let is_text = format == SnapshotFormat::Vt;
        let has_all = above >= it.scrollback_rows();
        Self {
            behind: is_text && it.active_screen() == Screen::Alternate,
            lines: (is_text && it.has_torn_lines(ROWS_THAT_COME_BACK)).then(|| it.cols()),
            above: (!has_all).then(|| {
                // (the first line can lack its beginning, and then its rest would be wrapped otherwise)
                let (first, end) = (it.scrollback_rows() - above, it.scrollback_rows());
                let continues = |y: &usize| it.cell(PointSpace::Screen, Point { x: 0, y: *y as u32 }).is_some_and(|cell| cell.row_continues());
                Above { size: (it.cols(), it.rows()), whole: end - (first..end).find(|y| !continues(y)).unwrap_or(end) }
            }),
        }
    }
    /// Whether that shows, now that the terminal is like this.
    pub fn shows(self, vt: &Vt) -> bool {
        let it = vt.terminal();
        self.behind && it.active_screen() == Screen::Primary || self.lines.is_some_and(|columns| columns != it.cols()) || self.above.is_some_and(|above| above.shows(it.cols(), it.rows()))
    }
}
impl Above {
    /// Whether a window of this size can show more than the picture has. In one that is wider a row takes several of
    /// the picture's: each of those but a line's last has text in all columns, or in all but one, if a wide letter came next.
    fn shows(self, columns: u16, rows: u16) -> bool {
        let before = self.size.0;
        let each = if columns > before { usize::from(columns).div_ceil(usize::from(before).saturating_sub(1).max(1)) } else { 1 };
        (columns, rows) != self.size && usize::from(rows) * each > self.whole
    }
}

/// How many rows it has above the screen.
fn exact(it: &Terminal, out: &mut Vec<u8>, most: usize) -> Result<usize, Error> {
    if it.snapshot_into(out, most)? {
        return Ok(it.scrollback_rows());
    }
    // (that is a large one: images, or 20 MiB of scrollback in many colours. So a copy is worth its time)
    let mut copy = Terminal::restore(it.snapshot()?, CONTINUATION_MAX)?;
    while copy.restore_history()? {}
    let mut rows = SCROLLBACK_MAX;
    while rows > ROWS_BEFORE_IMAGES {
        rows /= 2;
        copy.set_scrollback_max(rows);
        if copy.snapshot_into(out, most)? {
            return Ok(copy.scrollback_rows());
        }
    }
    let images = copy.kitty_image_limit();
    copy.set_kitty_image_limit(0);
    copy.set_kitty_image_limit(images); // the next ones are shown again
    if copy.snapshot_into(out, most)? {
        return Ok(copy.scrollback_rows());
    }
    copy.set_scrollback_max(0);
    if copy.snapshot_into(out, most)? { Ok(copy.scrollback_rows()) } else { Err(Error::OutOfSpace) }
}

/// The same. `most`: for all of it, and `room` for one that is of the screen alone.
fn text(vt: &mut Vt, out: &mut Vec<u8>, (most, room): (usize, usize)) -> Result<usize, Error> {
    let end = after_the_rows(vt)?;
    let it = vt.terminal();
    let before = out.len();
    if let Some(saved) = it.saved_cursor() {
        // (each screen has one. The library's text goes to the program's own screen, too, and one way to do that puts the cursor
        // away once more, where it is then)
        for mode in [47, 1047, 1049].into_iter().filter(|mode| it.active_screen() == Screen::Alternate && it.dec_mode(*mode) == Some(true)) {
            write!(out, "\x1b[?{mode}h").expect("into memory");
        }
        write!(out, "\x1b[{};{}H\x1b7", saved.y + 1, saved.x + 1).expect("into memory");
    }
    let (begin, all) = (out.len(), it.scrollback_rows());
    let ours = begin - before + end.len();
    // (what is unfinished can be as large as an image, and then it has no picture until it ends)
    if ours > most || !it.vt_replay_into(0, out, room - ours)? {
        out.truncate(before);
        return Err(Error::OutOfSpace);
    }
    // (to write it takes ms, so that happens about once: nearly as many rows as fit, if the older ones are like those so far.
    // If they are larger there is one more attempt, with fewer)
    let (most, mut longer) = (most - ours, Vec::new());
    let (mut rows, mut next, mut were_too_many) = (0, FIRST_ROWS, false);
    while rows < all && next > rows + rows / 8 {
        if it.vt_replay_into(next, &mut longer, most)? {
            rows = next;
            next = if were_too_many { rows } else { (rows * most / longer.len().max(1) * 7 / 8).min(8 * rows) };
            out.truncate(begin);
            out.append(&mut longer);
        } else if were_too_many {
            break;
        } else {
            (next, were_too_many) = ((rows * next).isqrt(), true);
        }
    }
    out.extend_from_slice(&end);
    Ok(rows)
}
/// What the library's own text leaves out. The colours are only those that the program has set: the others are the viewer's.
fn after_the_rows(vt: &mut Vt) -> Result<Vec<u8>, Error> {
    let cursor = vt.cursor()?;
    let it = vt.terminal();
    let mut out = Vec::new();
    let mut say = |text: std::fmt::Arguments<'_>| write!(out, "\x1b]{text}\x1b\\").expect("into memory");
    let title = it.title();
    if !title.is_empty() {
        say(format_args!("2;{title}"));
    }
    let own = it.own_colors();
    let hex = |Rgb { r, g, b }| format!("rgb:{r:02x}/{g:02x}/{b:02x}");
    own.palette.iter().for_each(|(n, color)| say(format_args!("4;{n};{}", hex(*color))));
    for (n, color) in [(10, own.foreground), (11, own.background), (12, own.cursor)] {
        if let Some(color) = color {
            say(format_args!("{n};{}", hex(color)));
        }
    }
    let shape = match cursor.shape {
        CursorShape::Block | CursorShape::Hollow => 1,
        CursorShape::Underline => 3,
        CursorShape::Bar => 5,
    };
    write!(out, "\x1b[{} q", shape + u8::from(!cursor.blinking)).expect("into memory");
    // (last, since whatever comes next goes on in the middle of it)
    out.extend(it.continuation()?);
    Ok(out)
}

#[cfg(test)]
pub(super) mod tests;
