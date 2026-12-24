//! The adapter for any other agent that speaks the Agent Client Protocol.

use crate::model::{Domain, rows::state};

state! {
    pub struct AcpHarness {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for AcpHarness {}
