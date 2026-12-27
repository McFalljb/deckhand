//! Converts v1's plain read values into v2's SQLite rows inside a staging store before publication.

pub mod notes;
#[cfg(test)]
mod notes_tests;
