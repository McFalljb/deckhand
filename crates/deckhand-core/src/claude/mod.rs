//! Claude Code's adapter, over its hooks and plugin.

use crate::model::{Domain, rows::state};

state! {
    pub struct Claude {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Claude {}
