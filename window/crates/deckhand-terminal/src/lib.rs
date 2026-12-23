//! The native libghostty-vt terminal surface.
//!
//! - [`TermStream`]: one terminal's stream from the core, as this window's own copy of it.
//! - [`TerminalView`]: that copy on screen, with its input (see its docs for how to wire one up).
//! - [`TermPalette`]: the look.

pub mod grid;
pub mod keys;
pub mod links;
pub mod palette;
pub mod search;
pub mod selection;
pub mod snapshot;
pub mod sprites;
pub mod stream;
#[cfg(test)]
#[path = "../../tests/time_budget.rs"]
mod time_budget;
pub mod view;

pub use grid::TermFont;
pub use links::{FileLink, LinkContext, LinkPattern, LinkTarget, TermLink, link_label};
pub use palette::TermPalette;
pub use stream::{Outgoing, Pumped, StreamState, TermStream};
pub use view::{TerminalEvent, TerminalOptions, TerminalView};
