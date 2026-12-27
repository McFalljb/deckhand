//! Claude Code's adapter, over its hooks and plugin.

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
};

state! {
    pub struct Claude {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Claude {}

stubs! {
Claude;}
