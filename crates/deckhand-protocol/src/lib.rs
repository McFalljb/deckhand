//! The one definition of what Deckhand and its clients say to each other (docs/plans/rust-core-rewrite.md §3.7).
//!
//! | To find | Look in |
//! |---|---|
//! | how bytes become messages | [`frame`], [`json`], [`limits`] |
//! | the first message and its answer | [`hello`], [`version`] |
//! | every message after it | [`message`] |
//! | every command, with its arguments and reply | [`command`] |
//! | why something is refused, and what to do then | [`error`] |
//! | what a client is shown | [`view`], [`table`] |
//! | who asks, what they may, and who decides | [`caller`], [`policy`], [`authority`] |
//! | what confines a program | [`sandbox`] |
//! | what agents do and report | [`activity`], [`agent`] |
//!
//! `deckhand-gen` writes the schema, TypeScript and the plugin SDK's types from these types.

pub mod activity;
pub mod agent;
pub mod authority;
pub mod caller;
pub mod command;
pub mod error;
pub mod frame;
#[cfg(feature = "export")]
pub mod r#gen;
pub mod hello;
pub mod id;
pub mod image;
pub mod json;
pub mod limits;
mod macros;
pub mod memory;
pub mod message;
pub mod plugin;
pub mod policy;
#[cfg(test)]
mod sample;
pub mod sandbox;
pub mod settings;
pub mod table;
pub mod text;
pub mod version;
pub mod view;
#[cfg(test)]
mod wire_tests;
