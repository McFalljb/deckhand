//! `deckhand-kit`: Deckhand's design system over `gpui-component`.
//!
//! - [`theme`]: 4 looks × dark/light from `window/defaults/themes`, checked by [`contrast`].
//! - [`primitives`]: tier 1, controls.
//! - [`brand`]: Skipper, the mark in full colour.
//! - [`shells`] and [`palette`]: tier 2, whole surfaces. A panel picks one instead of laying out its
//!   own page, dialog or settings.
//! - [`menu`]: what can be done with a thing, at the pointer. [`tree`]: the rows of a file tree.
//! - [`overlay`]: what Escape does, and the unsaved-changes guard.
//! - [`actions`]: every user-facing action, once.
//!
//! Call [`init`] after `gpui_kit::init`, then [`apply_theme`] when the look or appearance changes.

// The theme bridge is one large `json!` object.
#![recursion_limit = "512"]

pub mod actions;
pub mod brand;
pub mod contrast;
pub mod fuzzy;
pub mod menu;
pub mod overlay;
pub mod palette;
pub mod primitives;
pub mod shells;
pub mod theme;
pub mod tree;

pub use actions::{ACTIONS, ActionCategory, ActionSpec, action};
pub use brand::{BrandMark, BrandMarkSize};
pub use fuzzy::{FuzzyMatch, fuzzy_match};
pub use menu::{ContextMenu, MenuEvent, MenuItem};
pub use overlay::{CommitOutcome, DismissOverlay, EscapeOutcome, OverlayEvent, OverlayId, OverlayKind, OverlayStack, Overlays};
pub use palette::{CommandPalette, PaletteEvent, PaletteItem};
pub use primitives::*;
pub use shells::*;
pub use theme::{ActiveTheme, Color, DEFAULT_THEME, DeckhandTheme, KitThemeExt, Palette, Preferences, TextSize, ThemeAppearance, ThemeRegistry, apply_theme, installed_mono, set_preferences};
pub use tree::{LeaveList, TreeList, TreeRow, TreeScroll, list_has_focus};

/// Registers the shipped looks and the kit's keys, and shows the default look.
pub fn init(cx: &mut gpui_kit::App) {
    cx.set_global(ThemeRegistry::builtin());
    overlay::init(cx);
    primitives::init(cx);
    tree::init(cx);
    apply_theme(DEFAULT_THEME, ThemeAppearance::default(), cx);
}
