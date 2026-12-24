//! Quotas, tokens and cost.

use deckhand_protocol::view::UsageView;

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

stubs! {
    desk: UsageRefresh UsageSetSources;
}
