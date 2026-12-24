//! What the simulator does to each domain of the core, and what must stay true of it.

mod acp;
mod acp_harness;
mod agents;
mod atlas;
mod bell;
mod claude;
mod comments;
mod docs;
mod faults;
mod harness;
mod jobs;
mod ledger;
mod library;
mod machines;
mod mail;
mod memory;
mod pi;
mod plugins;
mod scripts;
mod services;
mod sessions;
mod settings;
mod tabhost;
mod updates;
mod usage;
mod viewer;
mod web;
mod workspace;

use crate::lane::AnyLane;

/// All of them, each as new.
pub fn lanes() -> Vec<Box<dyn AnyLane>> {
    vec![Box::<scripts::Scripts>::default(), Box::<faults::Faults>::default(), Box::<bell::Bell>::default()]
}
