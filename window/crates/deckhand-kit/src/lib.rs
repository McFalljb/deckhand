//! `deckhand-kit`: Deckhand's design system over `gpui-component`.
//!
//! - [`theme`]: 4 looks × dark/light from `window/defaults/themes`, checked by [`contrast`].
//! - [`area`]: Atlas and the Dry Docks in colours of their own.
//! - [`primitives`]: tier 1, controls.
//! - [`brand`]: Skipper, the mark in full colour.
//! - [`shells`] and [`palette`]: tier 2, whole surfaces. A panel picks one instead of laying out its
//!   own page, dialog or settings.
//! - [`menu`]: what can be done with a thing, at the pointer. [`tree`]: the rows of a file tree.
//! - [`row_list`]: a long list of rows under headings, as a search's results.
//! - [`overlay`]: what Escape does, and the unsaved-changes guard.
//! - [`code`]: what a code editor does beyond the component's own.
//! - [`keys`]: who gets a key press.
//! - [`actions`]: every user-facing action, once.
//!
//! Call [`init`] after `gpui_kit::init`, then [`apply_theme`] when the look or appearance changes.

// The theme bridge is one large `json!` object.
#![recursion_limit = "512"]

pub mod actions;
pub mod area;
pub mod brand;
pub mod code;
pub mod contrast;
pub mod fuzzy;
pub mod keys;
pub mod menu;
pub mod overlay;
pub mod palette;
pub mod primitives;
pub mod row_list;
pub mod shells;
pub mod theme;
pub mod tree;

pub use actions::{ACTIONS, ActionCategory, ActionSpec, RunAction, action};
pub use area::{AreaScope, header_bar};
pub use brand::{BrandMark, BrandMarkSize, pi_mark};
pub use code::{CodeCommand, CodeTools, RunCode};
pub use fuzzy::{FuzzyMatch, fuzzy_match};
pub use keys::hear_keys_first;
pub use menu::{ContextMenu, MenuEvent, MenuItem};
pub use overlay::{CommitOutcome, DismissOverlay, EscapeOutcome, OverlayEvent, OverlayId, OverlayKind, OverlayStack, Overlays};
pub use palette::{CommandPalette, PaletteEvent, PaletteItem};
pub use primitives::*;
pub use row_list::{ListRow, RowButton, RowList, RowListEvent};
pub use shells::*;
pub use theme::{
    ActiveTheme, Area, AreaColors, Color, DEFAULT_THEME, DeckhandTheme, KitThemeExt, Palette, Preferences, TextSize, ThemeAppearance, ThemeRegistry, apply_theme, enter_area, installed_mono,
    set_preferences,
};
pub use tree::{LeaveList, TreeList, TreeRow, TreeScroll, list_has_focus};

/// Registers the shipped looks and the kit's keys, and shows the default look.
pub fn init(cx: &mut gpui_kit::App) {
    cx.set_global(ThemeRegistry::builtin());
    overlay::init(cx);
    code::init(cx);
    keys::init(cx);
    apply_theme(DEFAULT_THEME, ThemeAppearance::default(), cx);
}
