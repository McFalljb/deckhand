//! An id of one kind isn't one of another.
use deckhand_protocol::{command::desk::SessionFocus, id::TabId};

fn main() {
    let _ = SessionFocus { session: TabId::here(1) };
}
