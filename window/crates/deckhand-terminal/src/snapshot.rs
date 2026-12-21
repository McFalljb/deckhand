//! Terminal snapshots (src/core/snapshot.odin; docs/plans/background-core.md §5.5): what the core
//! sends at attach, `[meta length u32 LE][meta JSON][body]`. The body is GHOSTSNP, an exact copy, or
//! the VT replay an older or another machine's core sends, which is not.

use std::fmt;

use ghostty_sys::Terminal;
use serde::{Deserialize, Serialize};

pub const GHOSTSNP: &str = "ghostsnp/1";
pub const VT: &str = "vt";
/// A larger meta is refused before it is parsed.
pub const META_MAX: usize = 64 * 1024;
/// The largest grid on the wire (src/holderwire/wire.odin).
pub const MAX_COLS: u16 = 2000;
pub const MAX_ROWS: u16 = 1000;
const MAX_PIXELS: i64 = 65535;

/// The core's limits for every terminal (src/core/term.odin).
pub const SCROLLBACK_MAX: usize = 20 * 1024 * 1024;
/// An 8 MiB OSC and its introducer.
pub const CONTINUATION_MAX: usize = 9 * 1024 * 1024;

/// Beside the terminal: what the core knows about the stream. Unknown fields are ignored.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SnapshotMeta {
    pub format: String,
    /// the stream offset the snapshot is at
    pub offset: u64,
    pub cols: i64,
    pub rows: i64,
    pub xpixel: i64,
    pub ypixel: i64,
    pub exit_code: i64,
    pub exit_signal: i64,
    /// 1 once the process has exited
    pub exited: i64,
    /// not a byte-exact copy
    pub inexact: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotError {
    /// truncated, corrupt, or not what its meta says
    Bad,
    UnknownFormat,
}

impl fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SnapshotError::Bad => "a terminal snapshot that does not decode",
            SnapshotError::UnknownFormat => "a terminal snapshot in a format this window does not know",
        })
    }
}

impl std::error::Error for SnapshotError {}

/// Splits a snapshot into its meta and its body.
pub fn unpack(blob: &[u8]) -> Result<(SnapshotMeta, &[u8]), SnapshotError> {
    let (n, rest) = blob.split_first_chunk::<4>().ok_or(SnapshotError::Bad)?;
    let n = u32::from_le_bytes(*n) as usize;
    if n > META_MAX || n > rest.len() {
        return Err(SnapshotError::Bad);
    }
    let (meta, body) = rest.split_at(n);
    // serde reads an array as a struct's fields in order: only an object is a meta. (Its own nesting
    // limit bounds what the parser does with a hostile one.)
    if meta.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return Err(SnapshotError::Bad);
    }
    let meta: SnapshotMeta = serde_json::from_slice(meta).map_err(|_| SnapshotError::Bad)?;
    let pixels = 0..=MAX_PIXELS;
    if !(1..=i64::from(MAX_COLS)).contains(&meta.cols) || !(1..=i64::from(MAX_ROWS)).contains(&meta.rows) || !pixels.contains(&meta.xpixel) || !pixels.contains(&meta.ypixel) {
        return Err(SnapshotError::Bad);
    }
    Ok((meta, body))
}

pub fn pack(meta: &SnapshotMeta, body: &[u8]) -> Vec<u8> {
    let json = serde_json::to_vec(meta).expect("plain fields");
    let mut out = Vec::with_capacity(4 + json.len() + body.len());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(body);
    out
}

/// The grid a GHOSTSNP body declares, read before the decoder allocates it: after a 10-byte
/// envelope and a 10-byte record header (tag 1), columns and rows as u16.
fn declared_grid(body: &[u8]) -> Option<(u16, u16)> {
    let u16_at = |i: usize| Some(u16::from_le_bytes([*body.get(i)?, *body.get(i + 1)?]));
    if !body.starts_with(b"GHOSTSNP") || u16_at(10)? != 1 {
        return None;
    }
    Some((u16_at(20)?, u16_at(22)?))
}

/// A terminal from a snapshot, ready to draw and to write to. Its scrollback may still be coming:
/// [`Terminal::restore_history`]. Its limits are Deckhand's; its colours are not set.
pub fn restore(blob: &[u8]) -> Result<(Terminal, SnapshotMeta), SnapshotError> {
    let (meta, body) = unpack(blob)?;
    let grid = (meta.cols as u16, meta.rows as u16); // in range: unpack
    let mut terminal = match meta.format.as_str() {
        GHOSTSNP => {
            if declared_grid(body) != Some(grid) {
                return Err(SnapshotError::Bad);
            }
            let t = Terminal::restore(body.to_vec(), CONTINUATION_MAX).map_err(|_| SnapshotError::Bad)?;
            if (t.cols(), t.rows()) != grid {
                return Err(SnapshotError::Bad);
            }
            t
        }
        VT => {
            let mut t = Terminal::new(grid.0, grid.1).map_err(|_| SnapshotError::Bad)?;
            limits(&mut t);
            t.write(body);
            t
        }
        _ => return Err(SnapshotError::UnknownFormat),
    };
    limits(&mut terminal);
    Ok((terminal, meta))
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
