//! The commands and native tools of each caller, with their budgets and pages.

mod help;
mod notices;
#[cfg(test)]
mod proofs;
mod state;

pub use notices::{bell, shows};

use crate::{
    engine::{above, command::stubs},
    model::{Domain, rows::state},
};

state! {
    pub struct Toolset {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Toolset {}

/// What it does for the engine.
pub const FOR_ENGINE: above::Bell = above::Bell { shows: |see, own, about| Box::new(shows(see, own, about)) };

stubs! {
    Toolset;
    desk: AtlasOverview;
}
