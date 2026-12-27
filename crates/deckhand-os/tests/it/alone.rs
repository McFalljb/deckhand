//! What needs a process with one thread, as the holder is: forking. The usual test runner gives each test a thread of
//! its own, so this file has a `main`, which runs them on its only one.

#[cfg(unix)]
mod forking;
#[cfg(unix)]
mod started;

fn main() {
    #[cfg(unix)]
    forking::main();
}
