//! Long-running programs that Deckhand keeps running.

use deckhand_protocol::{command::automation::ServiceRow, id::ServiceId, table::Table, view::AttentionView};

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
    views::See,
};

state! {
    pub struct Services {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Services {}

pub fn services(_: &See<'_>) -> Option<Table<ServiceId, ServiceRow>> {
    None
}

pub fn in_attention(_: &See<'_>, _: &mut AttentionView) {}

stubs! {
    Services;
    automation: ServiceList ServiceLogs ServiceStart ServiceStop ServiceRestart ServiceSave ServiceDelete;
}
