//! A domain that starts a program, or ends one, by itself.
use deckhand_core::{engine::Cx, launch};
use deckhand_holder_wire::launch::Launch;

fn starts(cx: &mut Cx<'_>, launch: Launch) {
    let child = cx.new_child();
    cx.start_child(launch::Sole(()), child, launch).unwrap();
    cx.release_child(launch::Sole(()), child);
}

fn main() {}
