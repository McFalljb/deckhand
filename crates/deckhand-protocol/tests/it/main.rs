//! The tests of this package in one program: each program more would be linked anew after every change, with all of the package in it.
//! Two have one of their own: `memory.rs` counts what a whole program asks for, and `not_allowed.rs` starts the compiler.

mod activity;
mod authority;
#[cfg(feature = "export")]
mod catalogue;
mod environment;
#[cfg(feature = "export")]
mod gen_agent;
#[cfg(feature = "export")]
mod generated;
mod given;
mod news;
mod order;
mod sandbox;
mod service_files;
mod toml;
mod v1;
mod v1_authority;
mod v1_commands;
mod v1_tools;
