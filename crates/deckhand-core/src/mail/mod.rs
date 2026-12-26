//! Mail between agents of every harness, and what an agent asks its user for. What an agent is told of it goes to its news in
//! `activity`, where `wait` finds it.

use deckhand_protocol::{
    id::TabId,
    table::Table,
    view::{AttentionView, TabRow},
};

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
    views::See,
};

state! {
    pub struct Mail {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Mail {}

/// An agent's panels, what it asks its user to do, and the texts and mail that wait for it.
pub fn in_tabs(_: &See<'_>, _: &mut Table<TabId, TabRow>) {}
pub fn in_attention(_: &See<'_>, _: &mut AttentionView) {}

stubs! {
    Mail;
    agents: AgentSend AgentReply AgentInbox AgentMailApprove AgentMailCancel AgentMailDrop AgentMute AgentHeld ActionItemSet ActionItemWithdraw ActionItemList ActionItemAnswer PanelSet
        PanelRemove PanelAction;
}
