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
    testing::{
        Heard::*,
        inside::{an_agent, full, outcome, row},
        *,
    },
    tokens::Token,
    *,
};
use crate::{
    limits::REST,
    model::place::Place,
    probe::{self, Probe, a_script},
    views::See,
};
