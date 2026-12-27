//! What the tests of the packages above look at within the engine, and what they do to it there.

use std::time::Duration;

use deckhand_protocol::{
    caller::{AgentRole, Caller},
    command::{
        CommandName,
        desk::{Done as Did, RequestOutcome, RequestOutcomeReply},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, AskId, RequestId},
    message::{CoreMessage, Finally, ResultMessage, Said},
    number::Serial,
    text::Secret,
};

use super::{Desk, Someone, probe::Probe};
use crate::{
    engine::{
        Core, Cx, LinkId, Outcome, Step, Unasked,
        cx::Decided,
        life::At,
        on,
        tokens::{self, Token},
    },
    limits,
    model::Model,
};

/// Nobody's, and it does nothing: for a long line of what goes on next.
#[derive(Debug, Clone, PartialEq)]
pub struct Wake(pub u8);
impl Step for Wake {
    type Came = ();
    type Reply = Did;
    fn go_on(self, _: &mut Cx<'_>, _: Result<(), Refusal>) -> Outcome<Did> {
        Ok(Did {}.into())
    }
}
impl Unasked for Wake {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}
/// Two thousand that wait, twice.
pub fn sleepers(d: &mut Desk) {
    d.does(|cx| (0..4 * limits::UNITS_PER_TURN_MAX).for_each(|n| cx.begin(on::word(Duration::from_secs(2)), Wake((n % 2) as u8)).unwrap()));
}
/// One half of them goes on. Of these a thousand are left for the next turn.
pub fn wake(d: &mut Desk, half: u8) {
    d.does(|cx| cx.end(&(), |it: &Wake| it.0 == half));
}
/// The next turn begins with a thousand units that are left of the last one.
pub fn backlog(d: &mut Desk) {
    sleepers(d);
    wake(d, 0);
}

/// What a script has set: a row of `Probe`'s.
pub fn row(desk: &Desk, key: &str) -> Option<String> {
    desk.model()[Probe].row(key).map(String::from)
}
/// How a request stands, as its client is told when it asks.
pub fn outcome(desk: &mut Desk, client: &mut Someone, of: RequestId) -> &'static str {
    desk.asks(client, RequestOutcome { request: of });
    let said = desk.hears(client).pop().unwrap();
    let CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) = said else { panic!("{said:?}") };
    match answer.read::<RequestOutcome>().unwrap() {
        RequestOutcomeReply::Running(_) => "running",
        RequestOutcomeReply::Done(_) => "done",
        RequestOutcomeReply::Refused(_) => "refused",
        RequestOutcomeReply::NotRun(_) => "not run",
        RequestOutcomeReply::Unknown(_) => "unknown",
    }
}
pub fn full() -> Refusal {
    Refusal::new(ErrorCode::DiskFull, "The disk is full.")
}
pub fn an_agent() -> Caller {
    Caller::Agent { agent: AgentId::here(1), role: AgentRole::TabAgent }
}

/// Who has this token.
pub fn token<'m>(model: &'m Model, it: &Secret) -> Option<&'m Token> {
    model.engine.tokens.get(&tokens::hash(it))
}
/// This one is good from now on.
pub fn gives(cx: &mut Cx<'_>, it: &Secret, token: Token) {
    cx.model.engine.tokens.insert(tokens::hash(it), token);
}
/// How many links there are, also of those who haven't said yet who they are.
pub fn links(model: &Model) -> usize {
    model.engine.links.len()
}
pub fn has_link(model: &Model, link: LinkId) -> bool {
    model.engine.links.get(&link).is_some()
}
/// Where a request is that isn't over: it waits, the user is asked, or it goes on next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum IsAt {
    Waits,
    Asks,
    Next,
}
impl Core {
    pub fn is_at(&self, request: RequestId) -> IsAt {
        match self.life.request(request).at {
            At::Waits(_) => IsAt::Waits,
            At::Asks(_) => IsAt::Asks,
            At::Next => IsAt::Next,
        }
    }
    /// The command of a request that isn't over, if a step of it like this waits.
    pub fn waits_with<S: Step>(&self, request: RequestId, is_it: impl Fn(&S) -> bool) -> Option<CommandName> {
        let waits = self.life.with::<S>().any(|(wait, step)| self.life.wait(wait).of == Some(request) && is_it(step));
        self.life.get(request).filter(|_| waits).map(|it| it.whole.asked.command.name())
    }
    /// What counts the runs of a core over one store.
    pub fn nth_run(&self) -> Serial {
        self.run()
    }
}
impl Desk {
    /// The user answers a question of the engine's. `false`: it doesn't ask this.
    pub fn decide(&mut self, ask: AskId, no: Option<Refusal>) -> bool {
        let Some(question) = self.core.model.engine.asks.get(&ask).cloned() else { return false };
        self.does(|cx| match no {
            None => {
                cx.model.engine.asks.remove(&ask);
                cx.turn.decided.push(Decided::Agreed(question.asked.id, question.seen));
            }
            Some(why) => cx.turn_down(ask, why),
        });
        true
    }
}
