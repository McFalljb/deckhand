//! The one definition of what Deckhand and its clients say to each other (docs/plans/rust-core-rewrite.md §3.7).
//!
//! | To find | Look in |
//! |---|---|
//! | how bytes become messages, and large things travel | [`frame`], [`json`], [`number`], [`limits`], [`stream`] |
//! | the first message and its answer | [`hello`], [`version`] |
//! | every message after it | [`message`] |
//! | the lines of an app tab's program, which has a protocol of its own | [`bridge`] |
//! | every command, with its arguments and reply | [`command`], [`which`] |
//! | why something is refused, and what to do then | [`error`] |
//! | what a client is shown | [`view`], [`table`] |
//! | who asks, what they may, and who decides | [`caller`], [`policy`], [`authority`] |
//! | what confines a program | [`sandbox`] |
//! | which names in its environment say who it is | [`environment`] |
//! | whether something of an earlier Deckhand's is here | [`earlier`] |
//! | what agents do and report, and what they are told | [`activity`], [`agent`], [`news`] |
//! | what agents get of the commands, and how they give them | [`catalogue`] |
//!
//! `deckhand-gen` writes the schema, TypeScript and the plugin SDK's types from these types. That is the feature
//! `export`. Its derives double the time to build, so while you work test without it: `cargo test -p deckhand-protocol`.
//!
//! Every crate waits for this one. A wire type is written with a macro of `macros`, never with serde's derives: those
//! make a reader for each kind of deserializer, a thousand types times.

pub mod activity;
pub mod agent;
pub mod authority;
pub mod bridge;
pub mod caller;
pub mod catalogue;
pub mod command;
pub mod earlier;
pub mod environment;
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
pub mod news;
pub mod number;
pub mod plugin;
pub mod policy;
#[cfg(test)]
mod replica_cases;
#[cfg(test)]
mod sample;
pub mod sandbox;
#[cfg(test)]
mod schema_tests;
pub mod settings;
pub mod stream;
pub mod table;
pub mod text;
pub mod version;
pub mod view;
pub mod which;
#[cfg(test)]
mod wire_tests;
