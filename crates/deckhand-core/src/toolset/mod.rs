//! The commands and native tools of each caller, with their budgets and pages.

mod help;
mod notices;
mod pages;
#[cfg(test)]
mod proofs;
mod state;

pub use notices::{bell, shows};

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
};

state! {
    pub struct Toolset {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Toolset {}

stubs! {
    desk: AtlasOverview;
}
