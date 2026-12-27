//! Every file Deckhand reads or writes: bounds, atomic writes, credential refusal, parsers, transcripts and stores.
//!
//! Elsewhere than on Unix only [`credentials`] is there, for the window, which goes by its names.

#[cfg(unix)]
pub mod accounts;
#[cfg(unix)]
pub mod acts;
pub mod credentials;
#[cfg(unix)]
pub mod git;
#[cfg(unix)]
pub mod json_file;
#[cfg(unix)]
pub mod lock;
#[cfg(unix)]
pub mod package;
#[cfg(unix)]
pub mod parsers;
#[cfg(unix)]
pub mod program;
#[cfg(unix)]
pub mod programs;
#[cfg(unix)]
pub mod read;
#[cfg(unix)]
pub mod save;
#[cfg(unix)]
pub mod sealed;
#[cfg(unix)]
pub mod secrets;
#[cfg(all(unix, feature = "sqlite"))]
pub mod sqlite;
#[cfg(unix)]
pub mod system;
#[cfg(unix)]
pub mod transcript;
#[cfg(unix)]
pub mod tree;
#[cfg(unix)]
pub mod write;

#[cfg(unix)]
#[cfg(test)]
mod syncs;
