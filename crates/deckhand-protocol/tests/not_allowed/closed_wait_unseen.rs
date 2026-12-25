//! Whoever does something that can close a `wait` has to look at whose that was: its request needs an answer.
#![deny(unused_must_use)]
use deckhand_protocol::{id::RequestId, news::Queue};

fn wait(queue: &mut Queue, request: RequestId) {
    queue.open_wait(request, |_| true, true);
    queue.for_hook(1);
    queue.program_ended();
    queue.begins_anew();
}

fn main() {}
