//! The adapters of Codex, Antigravity and Copilot.

use crate::model::{Domain, rows::state};

state! {
    pub struct Agents {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Agents {}
