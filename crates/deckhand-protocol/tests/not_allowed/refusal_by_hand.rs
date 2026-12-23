//! A refusal that a setting can lift names it. Only the two makers can make one, so none goes without.
use deckhand_protocol::error::{ErrorCode, Refusal};

fn main() {
    let _ = Refusal { code: ErrorCode::NotPermitted, message: String::new(), lift: None, detail: None };
}
