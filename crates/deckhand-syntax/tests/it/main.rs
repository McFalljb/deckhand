//! The tests of this package in one program: each program more would be linked anew after every change, with all of the package in it.

mod common;
#[cfg(unix)] // (it asks the system for the time that this process worked)
mod hostile;
mod reading;
mod v1;
