//! A core that is installed, found and started, with the real session holder and on the real system. The core that serves
//! doesn't exist yet, so this program plays it (`stand_in.rs`): it is installed under the core's name, is the real thing for
//! every other command, and notes down how it was started.
//!
//! Each test has a home, a data folder and names of its own, and what it starts ends with it (`rig.rs`). **Nothing here asks
//! this user's systemd for anything:** its programs are played too. Only on macOS the real launchd is asked, for jobs under
//! names of the test's own (`jobs.rs`).
//!
//! It needs the holder's program: `cargo build -p deckhand-holder`.
#![cfg(any(target_os = "macos", target_os = "linux"))]

mod installs;
#[cfg(target_os = "macos")]
mod jobs;
mod launches;
mod rig;
mod stand_in;
#[cfg(target_os = "linux")]
mod steps;
#[cfg(target_os = "linux")]
mod units;

/// Each is a test, as `cargo nextest` runs it: in a process of its own.
type Tests = &'static [(&'static str, fn())];
const TESTS: &[Tests] = &[
    installs::TESTS,
    launches::TESTS,
    #[cfg(target_os = "linux")]
    steps::TESTS,
    #[cfg(target_os = "linux")]
    units::TESTS,
    #[cfg(target_os = "macos")]
    jobs::TESTS,
];

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let words: Vec<_> = args.iter().map(String::as_str).collect();
    if let ["serve" | "install" | "launch" | "check" | "linger" | "tool" | "copy", ..] = &words[..] {
        stand_in::play(&words);
    }
    let (has, all) = (|word: &str| words.contains(&word), || TESTS.iter().copied().flatten());
    for &(name, test) in all() {
        if has("--ignored") {
        } else if has("--list") {
            println!("{name}: test");
        } else if has(name) || !all().any(|(name, _)| has(name)) {
            test();
            println!("test {name} ... ok");
        }
    }
}
