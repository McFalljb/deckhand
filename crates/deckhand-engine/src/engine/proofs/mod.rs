//! The engine's own promises, from frame to frame. What a real domain does with it is proved beside that domain,
//! and what several do with it in `deckhand-core`.

mod disk;
mod ends;
mod life;
mod limits;
mod links;
mod order;
mod questions;
mod store;
mod turn;
mod views;
mod waits;

use std::time::Duration;

use deckhand_protocol::{
    command::{
        Command, CommandName,
        desk::{ConfirmAccept, ConfirmCancel, RequestCancel, RequestOutcome, RequestOutcomeReply},
    },
    policy::{Level, Reach},
    text::Secret,
    view::ViewName,
};

use super::{
    testing::{
        Heard::*,
        inside::{an_agent, full, outcome, row},
        probe::{self, Probe, a_script},
        *,
    },
    *,
};

/// The engine alone, and whoever does what a script says.
static CAST: Cast = cast!();
desk!(CAST);

fn unread(client: &Someone) -> u64 {
    client.views.views().notifications.as_ref().unwrap().unread.get()
}
/// The number with which its title begins.
fn newest(client: &Someone) -> usize {
    client.views.views().notifications.as_ref().unwrap().rows[0].title.as_str().split(' ').next().unwrap().parse().unwrap()
}
fn accept(desk: &mut Desk, client: &mut Someone, asks: Heard) {
    let Asks(ask, _, Some(token)) = asks else { panic!("{asks:?} isn't a question for them") };
    desk.asks(client, ConfirmAccept { ask, token });
}
/// What breaks here is meant to, and nobody has to read of it.
fn silently<R>(what: impl FnOnce() -> R) -> std::thread::Result<R> {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(what));
    std::panic::set_hook(hook);
    done
}
/// Runs a script that a mistake is in. Whether the core has ended, and the request's id.
fn quietly(desk: &mut Desk, client: &Someone, script: &str) -> (bool, RequestId) {
    let id = RequestId { epoch: client.epoch, client: client.run, seq: (900 + script.len() as u64).into() };
    let bytes = write(&ClientMessage::Command(Request { id, command: a_script(script) }));
    let ran = silently(|| desk.core.turn(Event::Said { link: client.link, bytes })).unwrap();
    (ran.is_err(), id)
}
