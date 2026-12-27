//! Other machines: pairing, the mirror, routing, resuming.

use deckhand_protocol::{
    authority::Target,
    caller::Caller,
    command::{
        Command,
        desk::{CountReply, SessionMarkAllRead},
    },
    error::{ErrorCode, Refusal},
    id::MachineId,
    json::Typed,
    message::AgentRequest,
    policy::Reach,
    view::{SettingsView, StartView, WorkspacesView},
};

use crate::{
    engine::{self, Cx, Handle, Outcome, above, command::stubs},
    model::{Domain, Model, rows::state},
    sessions,
    views::See,
};

state! {
    pub struct Machines {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Machines {}

/// What it does for the engine.
pub const FOR_ENGINE: above::Machines = above::Machines { lets_in, about, pass_on, agent_command };
fn not_paired() -> Refusal {
    Refusal::new(ErrorCode::NotAccepting, "This machine isn't paired with that one.")
}
/// Whether this machine is paired. The edge has checked its key.
pub fn lets_in(_model: &Model, _machine: MachineId) -> Result<(), Refusal> {
    #[cfg(any(test, feature = "sim"))]
    if _model[crate::probe::Probe].key_of(&_machine).is_some() {
        return Ok(());
    }
    Err(not_paired())
}
/// What a command for another machine is about, as far as it is known here. This side's gate decides by it, by this
/// side's rights, before anything is passed on. The other one then asks its own.
pub fn about(_: &Model, _: MachineId, command: &Command) -> Target {
    Target::new(Reach::PairedMachines, engine::command::unknown(command.name()))
}
/// Has the other machine do it.
pub fn pass_on(_cx: &mut Cx<'_>, _: MachineId, _: &Command) -> Outcome<Typed> {
    #[cfg(any(test, feature = "sim"))]
    if crate::probe::stands_in(_cx.model) {
        return engine::stand_in::does(_cx, None);
    }
    Err(not_paired())
}
/// Another machine passes on what one of its agents asks. Whom it is of here: `Caller::Agent`, with that machine in its id
/// and no more rights than that machine and this one both give it (`tokens::give`).
pub fn agent_command(_: &mut Cx<'_>, _: &Caller, _: &AgentRequest) -> Result<Caller, Refusal> {
    Err(not_paired())
}

pub fn workspaces(_: &See<'_>) -> Option<WorkspacesView> {
    None
}

pub fn in_start(_: &See<'_>, _: &mut StartView) {}
pub fn in_settings(_: &See<'_>, _: &mut SettingsView) {}

impl Handle<Machines> for SessionMarkAllRead {
    /// (Of the sessions here. Those of the other machines W4-G adds: this is here since it asks them, too.)
    fn run(self, cx: &mut Cx<'_>) -> Outcome<CountReply> {
        Ok(CountReply { count: sessions::sees_all(cx).into() }.into())
    }
}

stubs! {
    Machines;
    desk: MachineSetEnabled MachineSetReachable MachinePair MachineUpdate MachineRepair MachineRemove MachineRename MachineConnect MachineOpenPage
        ConversationResumeCopy;
}
