//! A worker that runs something which `launch` didn't make.
use deckhand_core::{engine::io::Outside, launch::Look};
use deckhand_holder_wire::launch::Launch;

fn runs(outside: &mut dyn Outside, launch: Launch) {
    outside.look(&Look(launch)).unwrap();
}

fn main() {}
