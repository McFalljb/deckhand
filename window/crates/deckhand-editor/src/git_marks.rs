//! The gutter's git marks: lines added, changed or removed against a file's text in HEAD
//! (src/editor_git.odin's git_gutter_update).

use std::ops::Range;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{Rope, RopeExt as _};
use similar::{Algorithm, DiffOp, capture_diff_slices_deadline};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitMarkKind {
    Added,
    Modified,
    /// Lines were removed just above `lines.start` (`lines` is empty).
    Removed,
}

/// A run of marked lines (0-based) of the edited text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitMark {
    pub kind: GitMarkKind,
    pub lines: Range<usize>,
}

impl GitMark {
    /// The bytes of its lines in `text`.
    pub fn bytes(&self, text: &Rope) -> Range<usize> {
        text.line_start_offset(self.lines.start)..text.line_start_offset(self.lines.end)
    }
}

/// Past this the rest is one changed block.
const DIFF_TIME: Duration = Duration::from_millis(500);

/// A line's ending is no change: a file checked out with CRLF has no marks.
pub fn git_marks(head: &str, text: &str) -> Vec<GitMark> {
    let lines = |s| str::split(s, '\n').map(|l: &str| l.strip_suffix('\r').unwrap_or(l)).collect::<Vec<_>>();
    let (a, b) = (lines(head), lines(text));
    capture_diff_slices_deadline(Algorithm::Myers, &a, &b, Some(Instant::now() + DIFF_TIME))
        .into_iter()
        .filter_map(|op| match op {
            DiffOp::Equal { .. } => None,
            DiffOp::Delete { new_index, .. } => Some(GitMark { kind: GitMarkKind::Removed, lines: new_index..new_index }),
            DiffOp::Insert { new_index, new_len, .. } => Some(GitMark { kind: GitMarkKind::Added, lines: new_index..new_index + new_len }),
            DiffOp::Replace { new_index, new_len, .. } => Some(GitMark { kind: GitMarkKind::Modified, lines: new_index..new_index + new_len }),
        })
        .collect()
}
