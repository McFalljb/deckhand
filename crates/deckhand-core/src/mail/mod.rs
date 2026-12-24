//! Mail between agents of every harness, and what an agent asks its user for.

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
};

state! {
    pub struct Mail {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Mail {}

stubs! {
    agents: AgentSend AgentReply AgentInbox AgentMailApprove AgentMailCancel AgentMailDrop AgentMute AgentHeld ActionItemSet ActionItemAnswer;
}
