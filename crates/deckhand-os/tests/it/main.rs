//! The tests of this package in one program: each program more would be linked anew after every change, with all of the package in it.
//! `alone.rs`, which needs a process with one thread, is a program of its own, and shares `started`.

mod framed;
mod lock;
mod places;
mod processes;
mod sockets;
#[cfg(unix)]
mod started;
