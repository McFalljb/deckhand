//! Whoever opens a `wait`, or takes the news along, has to look at whose `wait` that closed: its request needs an answer.
#![deny(unused_must_use)]
use deckhand_protocol::{id::RequestId, news::Queue};

fn wait(queue: &mut Queue, request: RequestId) {
    queue.open_wait(request, &[], true);
    queue.for_hook();
}

fn main() {}
