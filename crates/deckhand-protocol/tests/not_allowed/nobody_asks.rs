//! There is no caller by default, so nobody can forget to find out who asks.
use deckhand_protocol::caller::Caller;

fn main() {
    let _ = Caller::default();
}
