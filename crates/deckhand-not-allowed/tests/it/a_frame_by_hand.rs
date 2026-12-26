//! A domain that writes the frame for the session holder itself.
use deckhand_core::{engine::{Cx, io::Effect}, terminal};
use deckhand_holder_wire::{ChildKey, launch::Launch, message::ToHolder};

fn starts(cx: &mut Cx<'_>, key: ChildKey, launch: Launch) {
    cx.tell_holder(terminal::Sole(()), &ToHolder::Spawn { key, launch }, Effect::Acts).unwrap();
}

fn main() {}
