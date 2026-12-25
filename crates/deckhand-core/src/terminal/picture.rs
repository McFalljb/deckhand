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
//! Two more things that it lacks can come to light on the screen, and then there is a new one (`Lacks`).

use std::io::Write as _;

use deckhand_protocol::frame::SnapshotFormat;
use ghostty_sys::{CursorShape, Error, Rgb, Screen, Terminal};

use super::vt::{CONTINUATION_MAX, SCROLLBACK_MAX, Vt};

/// With less than this above the screen, images go before more of it does.
const ROWS_BEFORE_IMAGES: usize = 64 << 10;
/// Rows above the screen that a picture in text has at first. How large they are says how many will fit.
const FIRST_ROWS: usize = 64;

/// So many rows above the screen are seen again if it gets larger, or wider: then its lines take fewer rows.
const ROWS_THAT_COME_BACK: usize = 300;

/// Adds it to `out`. `most`: how large it may be, in bytes, and `room` is the same for one that is of the screen alone. An
/// error: there is none now, in the middle of a sequence that is too long. Later there is one.
pub(super) fn draw(vt: &mut Vt, format: SnapshotFormat, out: &mut Vec<u8>, most: usize, room: usize) -> Result<(), Error> {
    match format {
        SnapshotFormat::Ghostty => exact(vt.terminal(), out, most),
        SnapshotFormat::Vt => text(vt, out, most, room),
    }
}
/// What such a picture of a terminal lacks, and what can be seen later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Lacks {
    /// The screen behind the one that is shown: seen once the program goes back to it.
    behind: bool,
    /// Which rows are one line (`Terminal::has_torn_lines`): seen once there are more or fewer columns than these.
    lines: Option<u16>,
}
impl Lacks {
    pub fn of(vt: &Vt, format: SnapshotFormat) -> Self {
        let it = vt.terminal();
        let is_text = format == SnapshotFormat::Vt;
        Self { behind: is_text && it.active_screen() == Screen::Alternate, lines: (is_text && it.has_torn_lines(ROWS_THAT_COME_BACK)).then(|| it.cols()) }
    }
    pub fn any(self) -> bool {
        self != Self::default()
    }
    /// Whether that shows, now that the terminal is like this.
    pub fn shows(self, vt: &Vt) -> bool {
        self.behind && vt.terminal().active_screen() == Screen::Primary || self.lines.is_some_and(|columns| columns != vt.terminal().cols())
    }
}

fn exact(it: &Terminal, out: &mut Vec<u8>, most: usize) -> Result<(), Error> {
    if it.snapshot_into(out, most)? {
        return Ok(());
    }
    // (that is a large one: images, or 20 MiB of scrollback in many colours. So a copy is worth its time)
    let mut copy = Terminal::restore(it.snapshot()?, CONTINUATION_MAX)?;
    while copy.restore_history()? {}
    let mut rows = SCROLLBACK_MAX;
    while rows > ROWS_BEFORE_IMAGES {
        rows /= 2;
        copy.set_scrollback_max(rows);
        if copy.snapshot_into(out, most)? {
            return Ok(());
        }
    }
    let images = copy.kitty_image_limit();
    copy.set_kitty_image_limit(0);
    copy.set_kitty_image_limit(images); // the next ones are shown again
    if copy.snapshot_into(out, most)? {
        return Ok(());
    }
    copy.set_scrollback_max(0);
    if copy.snapshot_into(out, most)? { Ok(()) } else { Err(Error::OutOfSpace) }
}

fn text(vt: &mut Vt, out: &mut Vec<u8>, most: usize, room: usize) -> Result<(), Error> {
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
    if !it.vt_replay_into(0, out, room.saturating_sub(ours))? {
        out.truncate(before);
        return Err(Error::OutOfSpace);
    }
    // (to write it takes ms, so that happens about once: nearly as many rows as fit, if the older ones are like those so far.
    // If they are larger there is one more attempt, with fewer)
    let (most, mut longer) = (most.saturating_sub(ours), Vec::new());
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
    Ok(())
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
