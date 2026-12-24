//! A path inside a sandbox isn't one of the machine's, whatever way it is tried.
use deckhand_protocol::text::{FileArg, GuestPath, HostPath};

fn reveal(_: HostPath) {}

fn main() {
    let inside = GuestPath::new("/workspace/a").unwrap();
    reveal(inside.clone());
    reveal(inside.clone().into());
    let _ = FileArg::from(inside);
}
