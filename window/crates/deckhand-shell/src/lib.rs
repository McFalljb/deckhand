//! The programmable part of the window: panels in JavaScript over the design system, each provider's
//! in a QuickJS runtime of its own.
//!
//! [`Shell`] is all of it: a view that draws the layout and the panels in it. The window around it
//! implements [`HostApi`] (and [`SurfaceHost`], for terminals, editors and pages) and passes on what
//! the core says:
//!
//! ```ignore
//! gpui_kit::init(cx);
//! deckhand_kit::init(cx);
//! deckhand_shell::init(cx);
//! let shell = Shell::open(options, Rc::new(host), window, cx)?;
//! let layer = cx.new(|cx| ProtectedHostLayer::new(shell.clone(), window, cx));
//! // for each time the core's views moved, and then for each time the window has a moment
//! shell.update(cx, |shell, _| shell.came(core, moved));
//! let step = shell.update(cx, |shell, cx| shell.step(core, session.views(), cx));
//! ```
//!
//! Who may do what is in [`trust`](Trust): the window's own panels and the user's send commands as the user, but none that answers
//! for the user; a mod's panes run on the bytes the core approved ([`ModCode`]) alone, see only what a mod
//! may, and can only ask for the mod's own actions.

mod assets;
mod check;
pub mod codegen;
mod components;
mod files;
mod inspect;
mod keys;
mod layout;
mod provider;
mod shell;
mod stamps;
mod surface;
mod telemetry;
mod trust;
mod views;

pub use assets::DeckhandAssets;
pub use check::Report;
pub use files::{ResetMarker, install_guides};
pub use gpui_shell::observe_named_elements;
pub use inspect::{InspectRecorder, InspectedNode, PanelMeta};
pub use keys::Keys;
pub use layout::{Layout, Manifest, SLOTS};
pub use provider::Failure;
pub use shell::{LookOption, ModCode, Shell, ShellEvent, ShellOptions, Watch};
pub use surface::{Chosen, Copied, Finds, HostApi, SurfaceHost, SurfaceKind, SurfaceMount};
pub use trust::{CHOOSE_UI, End, Origin, REVIEW_MOD, Request, SAVE_AND_RENAME, SET_EDITOR, Trust, is_never_a_scripts};

/// Call it once, after `gpui_kit::init` and `deckhand_kit::init`.
pub fn init(cx: &mut gpui_kit::App) {
    gpui_shell::init(cx);
}

#[cfg(test)]
mod tests;
