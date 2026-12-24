//! What an agent may do: its role, preset and scope.

use std::sync::LazyLock;

use deckhand_protocol::{
    policy::{Level, Policy as Rules},
    view::SettingsView,
};

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
    views::See,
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

pub fn in_settings(_: &See<'_>, _: &mut SettingsView) {}

stubs! {
    desk: PolicySet StandingApprovalAdd StandingApprovalRevoke;
}
