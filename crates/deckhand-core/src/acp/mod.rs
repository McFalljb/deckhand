//! The client of the Agent Client Protocol that the adapters share.

use deckhand_protocol::{id::AgentId, number::Serial, table::Table, view::ChatItem};

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
    views::See,
};

state! {
    pub struct Acp {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Acp {}

pub fn chat(_: &See<'_>) -> Option<Table<AgentId, Table<Serial, ChatItem>>> {
    None
}

stubs! {
    Acp;
    agents: AgentInterrupt;
}
