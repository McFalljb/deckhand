//! The small languages that Deckhand reads and writes: Markdown's frontmatter, TOML and shell commands.
//!
//! Each works on text of any origin: whatever is in it, they answer and don't panic.

pub mod frontmatter;
pub mod shell;
pub mod toml;
