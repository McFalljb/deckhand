//! The adapter for any other agent that speaks the Agent Client Protocol.

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
};

state! {
    pub struct AcpHarness {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for AcpHarness {}

stubs! {
AcpHarness;}
