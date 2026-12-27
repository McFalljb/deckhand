//! The adapters of Codex, Antigravity and Copilot.

mod codex;
mod copilot;

pub(crate) use codex::DIALECT;
pub use codex::{Codex, codex_titles};
pub use copilot::{Copilot, copilot_skills};

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
};

state! {
    pub struct Agents {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Agents {}

stubs! {
Agents;}
