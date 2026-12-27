//! Browser tabs: Chromium's pages, painted off screen into frame rings and drawn by the window
//! (docs/PROTOCOL.md, "Browser tabs").
//!
//! - [`BrowserTabs`]: every browser tab of the window. It answers what the core calls it for, and says through a [`PageLink`] what
//!   each page is like (`tab.report`).
//! - [`BrowserView`]: one tab in a pane, from [`BrowserTabs::view`].
//! - [`PageIs`], [`Who`]: what the owner knows from the views.
//!
//! Without Chromium (no feature `cef`, no unpacked CEF, `DECKHAND_NO_CEF=1`, not macOS on arm64)
//! everything is the same but [`BrowserTabs::available`]: a tab keeps its address and says that
//! there is no browser, and what needs a page is refused.

mod act;
mod agent;
#[cfg(dh_cef)]
mod cef;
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

pub use records::{PageIs, Who};
#[cfg(feature = "test-hooks")]
pub use script::PaintStats;
pub use tabs::{BrowserTabs, BrowserTabsEvent, BrowserTabsOptions, PageLink};
pub use view::BrowserView;
