//! App tabs (docs/ENGINE-BRIDGE.md, ported from src/app_tab.odin): a program Deckhand starts as a
//! child that draws into IOSurfaces Deckhand owns and speaks NDJSON on the core's socket.
//!
//! [`AppTabs`] is the window's part of every app tab: it takes the core's messages
//! ([`AppTabs::message`]), answers the app commands and makes an [`AppTabView`] per tab for the
//! pane to show. What it says goes to the core through an [`AppLink`].
//!
//! Life of a tab: Starting (no frame channel yet) → Running (frames) → Stalled (no frame for 2 s,
//! but it answers tab.ping) or Not responding → Exited (its last frame stays, dimmed, under what
//! it printed last and Restart). Exit code 75 restarts it, three times in 30 s at most. Nothing
//! polls: a tab acts when something arrives, or when the nearest of its deadlines passes.

mod keys;
mod output;
mod process;
#[cfg(all(test, unix))]
#[path = "../../tests/program.rs"]
mod program;
mod shot;
mod tabs;
mod view;
mod wire;

pub use tabs::{AppLink, AppTabs, AppTabsOptions, Launch};
pub use view::{AppStatus, AppTabEvent, AppTabView};
pub use wire::{AppBox, Rect};
