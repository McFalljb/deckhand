//! Quotas, tokens and cost.

use deckhand_protocol::view::{SettingsView, UsageView};

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
    views::See,
};

state! {
    pub struct Usage {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Usage {}

pub fn usage(_: &See<'_>) -> Option<UsageView> {
    None
}

pub fn in_settings(_: &See<'_>, _: &mut SettingsView) {}

stubs! {
    Usage;
    desk: UsageRefresh UsageSetSources;
}
