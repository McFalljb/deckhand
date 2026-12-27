//! A terminal's picture, as the core sends it: a GHOSTSNP, which is an exact copy, or, of another machine's terminal, what draws the
//! same (`vt`), which is not.

use std::fmt;

use deckhand_protocol::frame::{Grid, SnapshotFormat};
use ghostty_sys::Terminal;

/// The core's limits for every terminal (src/core/term.odin).
pub const SCROLLBACK_MAX: usize = 20 * 1024 * 1024;
/// An 8 MiB OSC and its introducer.
pub const CONTINUATION_MAX: usize = 9 * 1024 * 1024;

/// Truncated, corrupt, or not of the size it says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadPicture;

impl fmt::Display for BadPicture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a terminal's picture that does not decode")
    }
}

impl std::error::Error for BadPicture {}

/// The grid a GHOSTSNP body declares, read before the decoder allocates it: after a 10-byte
/// envelope and a 10-byte record header (tag 1), columns and rows as u16.
fn declared_grid(body: &[u8]) -> Option<(u16, u16)> {
    let u16_at = |i: usize| Some(u16::from_le_bytes([*body.get(i)?, *body.get(i + 1)?]));
    if !body.starts_with(b"GHOSTSNP") || u16_at(10)? != 1 {
        return None;
    }
    Some((u16_at(20)?, u16_at(22)?))
}

/// A terminal from its picture, ready to draw and to write to. Its scrollback may still be coming:
/// [`Terminal::restore_history`]. Its limits are Deckhand's; its colours are not set.
pub fn restore(grid: Grid, format: SnapshotFormat, bytes: Vec<u8>) -> Result<Terminal, BadPicture> {
    let grid = (grid.cols, grid.rows);
    let mut terminal = match format {
        SnapshotFormat::Ghostty => {
            if declared_grid(&bytes) != Some(grid) {
                return Err(BadPicture);
            }
            let t = Terminal::restore(bytes, CONTINUATION_MAX).map_err(|_| BadPicture)?;
            if (t.cols(), t.rows()) != grid {
                return Err(BadPicture);
            }
            t
        }
        SnapshotFormat::Vt => {
            let mut t = Terminal::new(grid.0, grid.1).map_err(|_| BadPicture)?;
            limits(&mut t);
            t.write(&bytes);
            t
        }
    };
    limits(&mut terminal);
    Ok(terminal)
}

/// The limits every terminal of Deckhand has (gt_setup).
pub fn limits(t: &mut Terminal) {
    t.set_scrollback_max(SCROLLBACK_MAX);
    // setting it drops an unfinished sequence: only when it is not set yet
    if t.continuation_max() != CONTINUATION_MAX {
        t.set_continuation_max(CONTINUATION_MAX);
    }
    t.refuse_kitty_files();
}
