//! **The one door for text into an agent's terminal.** Whatever Deckhand types there for somebody goes through here: a prompt, the line
//! that says that there are comments or a message, `/model` after a restart. No other file does.
//!
//! | Who | Calls |
//! |---|---|
//! | an adapter whose harness runs in a terminal, for `Do::Prompt` | `give`, and `until_taken` for its `On` |
//! | `comments`, `mail`: a fixed line of Deckhand's own | `may`, to say at once why not; then `give` with `within` |
//! | an adapter, for `/model` | `give` with `What::Command` |
//! | whoever gave one and doesn't want it any more | `take_back` |
//! | whoever has the command `agent.held` | `send_first`, `drop_all`, each with the revision that the user saw |
//! | whoever shows the tab | `in_tab` |
//! | whoever waits until an agent is idle | `until_idle` |
//! | whoever gave one | hears `News::Composed` |
//!
//! That the user types in a terminal this domain hears itself.

use std::time::Duration;

use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    caller::Caller,
    error::{ErrorCode, Refusal},
    id::AgentId,
    number::Count,
    text::{Text, Wall},
    view::{AgentTab, HeldWhy},
};
use serde::{Deserialize, Serialize};

use crate::{
    engine::{Cx, On},
    model::Model,
    views::See,
};

/// One text for one agent. No other ever has this name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct HeldId(pub AgentId, pub Count);

/// What somebody wants typed.
#[derive(Debug, Clone, PartialEq)]
pub struct Give {
    pub what: What,
    /// `None`: it waits for as long as it has to. Else it is dropped if it couldn't go within this time.
    pub within: Option<Duration>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum What {
    /// It begins a turn. It is refused if the harness would take it for anything else than words.
    Prompt(Text),
    /// One of the harness's own, which begins no turn. Only an adapter makes one, and never of what somebody else wrote.
    Command(Text),
}
/// What became of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// The agent has it: a turn began with it.
    Taken,
    /// It never got there, and never will.
    Dropped,
    /// It was typed, and nobody knows whether the agent has it. It is never typed again unless the user says so: then this is said once
    /// more of it, as whatever it comes to.
    Unsure,
}

/// A text that waits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Held {
    what: What,
    from: Caller,
    at: Wall,
    until: Option<Wall>,
    /// The program that it is for. With that, or with the conversation in it, it goes.
    child: ChildKey,
}
/// One of each agent, for as long as there is anything to say of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Line {
    /// Goes up with every change of its list, and names the texts.
    revision: Count,
    child: ChildKey,
}

/// Has it typed once the agent can take it, behind those that wait already.
pub fn give(_: &mut Cx<'_>, _: AgentId, _: Give) -> Result<HeldId, Refusal> {
    Err(not_yet())
}
/// Ends when the agent has it. An error: it was dropped, or nobody knows.
pub fn until_taken(_: HeldId, at_most: Duration) -> On<()> {
    crate::engine::on::word(at_most)
}
/// Whether one could go now, by all that is known: also that none waits before it. A text that is given then can still have to wait.
pub fn may(_: &Model, _: AgentId) -> Result<(), HeldWhy> {
    Err(HeldWhy::NotRunning)
}
/// Whoever gave it doesn't want it any more. `false`: it is too late, for it was typed already, or it is gone.
pub fn take_back(_: &mut Cx<'_>, _: HeldId) -> bool {
    false
}
/// The user has the first one typed now, whatever they have typed there themselves. Nothing else is passed over. One that may be there
/// already is typed again.
pub fn send_first(_: &mut Cx<'_>, _: AgentId, _: Count) -> Result<(), Refusal> {
    Err(not_yet())
}
/// The user wants none of them.
pub fn drop_all(_: &mut Cx<'_>, _: AgentId, _: Count) -> Result<(), Refusal> {
    Err(not_yet())
}
/// `held`, `held_why` and `held_revision`. The texts are only for the user.
pub fn in_tab(_: &See<'_>, _: &mut AgentTab) {}

/// Ends when the agent has been idle for 300 ms without a break, and nothing waits for it, neither here nor above (`tables::TO_COME`).
/// An error: `gone`, when another program took its place or none runs; `cancelled`, when `held` was dropped, whose answer it is about.
pub fn until_idle(_: &mut Cx<'_>, _: AgentId, _: Option<HeldId>, _: Duration) -> Result<On<()>, Refusal> {
    Err(not_yet())
}
/// Whoever stands above `harness` and has something for an agent that it will hear of by itself, like `mail`.
pub trait ToCome: Sync {
    fn is_to_come(&self, model: &Model, agent: AgentId) -> bool;
}

fn not_yet() -> Refusal {
    Refusal::new(ErrorCode::NotNow, "This Deckhand can't type into a terminal yet.")
}
