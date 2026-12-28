//! The network edge: the only Tokio in Deckhand, on a thread that runs only while something needs it.

pub mod machine;
pub mod quic;
pub mod tcp;
pub mod web;
