//! Browser tabs: Chromium's pages, painted off screen into frame rings and drawn by the window
//! (docs/PROTOCOL.md, "Browser tabs").
//!
//! - [`BrowserTabs`]: every browser tab of the window. It takes the core's messages, answers its
//!   `tab_host` calls through a [`BrowserLink`], and says what each tab shows (`window.tab_facts`).
//! - [`BrowserView`]: one tab in a pane, from [`BrowserTabs::view`].
//! - [`SessionRecord`]: what the owner tells it of the core's State.
//!
//! Without Chromium (no feature `cef`, no unpacked CEF, `DECKHAND_NO_CEF=1`, not macOS on arm64)
//! everything is the same but [`BrowserTabs::available`]: a tab keeps its address and says that
//! there is no browser, and what needs a page is refused.

#![allow(clippy::result_large_err)] // an Err here is the answer the core gets, made once a call

mod act;
mod agent;
#[cfg(dh_cef)]
mod cef;
mod command;
mod engine;
mod files;
mod keys;
mod overlay;
mod page;
mod plan;
mod polish;
mod records;
#[cfg(feature = "test-hooks")]
mod script;
mod shot;
mod step;
mod tabs;
#[cfg(test)]
mod tests;
mod text;
mod view;

pub use records::{CommentRecord, SessionRecord, TabRecord};
#[cfg(feature = "test-hooks")]
pub use script::PaintStats;
pub use tabs::{BrowserLink, BrowserTabs, BrowserTabsEvent, BrowserTabsOptions};
pub use view::BrowserView;
