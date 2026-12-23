//! The one definition of what Deckhand and its clients say to each other (docs/plans/rust-core-rewrite.md §3.7).

#[cfg(feature = "export")]
pub mod r#gen;
pub mod limits;
