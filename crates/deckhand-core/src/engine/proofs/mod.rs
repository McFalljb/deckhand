//! What the engine and several domains promise together, from frame to frame. (The engine's own proofs are in its package.)

mod git;
mod holder;
mod limits;
mod promises;
mod rests;
mod rights;
mod store;
mod told;
mod turns;

use std::time::Duration;

use deckhand_protocol::{
    caller::Caller,
    command::{
        Command, CommandName,
        desk::{ConfirmAccept, ConfirmCancel, NoticeKind, RequestOutcome, RequestOutcomeReply},
    },
    error::{ErrorCode, Refusal},
    id::{AskId, RequestId, StoreEpoch},
    message::{Call, ClientMessage, CoreMessage, EventsSubscribe, Final, Finally, Happened, Request, ResultMessage, Said, Tick, write},
    number::Count,
    policy::{Level, Reach},
    text::{Line, Secret},
    version::PROTOCOL,
    view::{ViewName, ViewRev},
};

use super::{
    ends::Ending,
    io::{Effect, Mark, Peer},
    testing::{Heard::*, *},
    tokens::Token,
    *,
};
use crate::{
    limits::REST,
    model::place::Place,
    probe::{self, Probe, a_script},
    views::See,
};

fn row(desk: &Desk, key: &str) -> Option<String> {
    desk.model()[Probe].row(key).map(String::from)
}
fn outcome(desk: &mut Desk, client: &mut Someone, of: RequestId) -> &'static str {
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
fn full() -> Refusal {
    Refusal::new(ErrorCode::DiskFull, "The disk is full.")
}
fn an_agent() -> Caller {
    Caller::Agent { agent: "agt_1".parse().unwrap(), role: deckhand_protocol::caller::AgentRole::TabAgent }
}
