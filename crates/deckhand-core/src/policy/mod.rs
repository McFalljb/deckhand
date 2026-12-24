//! What an agent may do: its role, preset and scope.

use std::sync::LazyLock;

use deckhand_protocol::policy::{Level, Policy as Rules};

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
};

state! {
    pub struct Policy {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Policy {}

impl Policy {
    /// What holds where no project says otherwise. W2-A part 3: until then the preset that a new Deckhand has.
    pub fn everywhere(&self) -> &Rules {
        static NEW: LazyLock<Rules> = LazyLock::new(|| Rules::preset(Level::Balanced));
        &NEW
    }
}

stubs! {
    desk: PolicySet StandingApprovalAdd StandingApprovalRevoke;
}
