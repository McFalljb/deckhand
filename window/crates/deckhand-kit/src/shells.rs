//! Tier 2: whole surfaces. One shape per kind of place, so every panel, form and list in Deckhand
//! opens, filters, saves and closes the same way.
//!
//! - Pages: [`WorkspacePage`], [`ListDetailShell`], [`SettingsShell`], [`InspectorPanel`].
//! - Overlays: [`FormModal`], [`FormSheet`], [`ConfirmModal`], [`InlineEditRow`]. They draw from the
//!   window's [`Overlays`]: an overlay is on screen exactly while its id is open there.
//! - [`held_list`], over the window while a key is held.
//! - [`DataTable`].

mod form;
mod held_list;
mod inline_edit;
mod inspector;
mod list_detail;
mod settings;
mod table;
mod workspace;

pub use form::{ConfirmModal, FormLayer, FormModal, FormSheet, TRAFFIC_LIGHTS_WIDTH, dialog_vertical_margin};
pub(crate) use form::{Dock, card, overlay_layer};
pub use held_list::{HeldOption, held_list};
pub use inline_edit::{InlineEditEvent, InlineEditRow};
pub use inspector::{InspectorPanel, InspectorSection};
pub use list_detail::ListDetailShell;
pub use settings::{SettingRow, SettingsGroup, SettingsNavItem, SettingsShell, filter_settings};
pub use table::{DataTable, DataTableState, Density, TableCell, TableColumn, TableRow, TableRows};
pub use workspace::{Crumb, WorkspacePage};
