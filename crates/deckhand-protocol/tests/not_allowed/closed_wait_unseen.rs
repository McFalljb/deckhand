//! Whoever does something that can close a `wait` has to look at whose that was: its request needs an answer.
#![deny(unused_must_use)]
use deckhand_protocol::{
    id::RequestId,
    news::{Pieces, Queue},
};

fn wait(queue: &mut Queue<u8>, pieces: &mut impl Pieces, request: RequestId) {
    queue.open_wait(request);
    queue.for_hook(pieces, 1, 1);
    queue.program_ended();
    queue.begins_anew(pieces);
}

fn main() {}
