//! What the user set: one row per setting, and the folders that Deckhand uses.

use deckhand_protocol::view::SettingsView;

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
    views::See,
};

state! {
    pub struct Settings {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Settings {}

pub fn settings(_: &See<'_>) -> Option<SettingsView> {
    None
}

stubs! {
    desk: SettingSet SetupOpen FolderSet TokenCopyControl;
}
