//! `agent.interrupt`: cancels an ACP turn (leaving the agent alive), forwards `InterruptTurn` to an integration with
//! `IntegrationAbility::Interrupt`, or refuses with `Unsupported`.

use deckhand_protocol::{
    authority::Target,
    command::{agents::AgentInterrupt, desk::Done},
    error::{ErrorCode, Refusal},
    message::{CallWhat, InterruptTurn},
};

use super::{Acp, channel};
use crate::{
    activity,
    engine::{Cx, Handle, Outcome, Step, on},
    harness,
};

impl Handle<Acp> for AgentInterrupt {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let see = cx.see();
        activity::find(&see, self.agent).map(|agent| activity::target(&see, agent))
    }

    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let agent = activity::find(&cx.see(), self.agent)?;

        // 1. Live ACP channel: send session/cancel (turn ends when server says so or at 10 s timeout), leaving the agent alive.
        if let Some(ch) = channel::channel_of_agent(cx.model, agent).filter(|ch| ch.is_open()) {
            let child = ch.child;
            channel::cancel_turn(cx, child)?;
            return Ok(Done {}.into());
        }

        // 2. Live integration advertising `IntegrationAbility::Interrupt`: forward `InterruptTurn`.
        if let Some(link) = activity::interrupt_link(cx.model, agent) {
            return cx.wait(on::call(Some(link), CallWhat::Interrupt(InterruptTurn {})), Forwarded);
        }

        // 3. Terminal agent without an Interrupt integration: tell the user to press Esc in its terminal.
        if harness::started(cx.model, agent).is_some_and(|its| its.terminal) {
            return Err(Refusal::new(ErrorCode::Unsupported, "This agent runs in a terminal. Press Esc in its terminal."));
        }

        Err(Refusal::new(ErrorCode::Unsupported, "This agent does not support interrupting its turn."))
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Forwarded;

impl Step for Forwarded {
    type Came = Done;
    type Reply = Done;

    fn go_on(self, _: &mut Cx<'_>, came: Result<Done, Refusal>) -> Outcome<Done> {
        came.map(Into::into).map_err(|why| Refusal::new(if why.code().liftable() { ErrorCode::Unsupported } else { why.code() }, why.message()))
    }
}
