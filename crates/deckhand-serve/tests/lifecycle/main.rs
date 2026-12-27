//! A core that is installed, found and started, with the real session holder and on the real system. This program is installed
//! under the core's name. For every command it is the real thing, on a system that the test has made. Only the core that serves is
//! played in most tests (`stand_in.rs`), and notes down how it was started. In `core.rs` that is the real one, too.
//!
//! Each test has a home, a data folder and names of its own, and what it starts ends with it (`rig.rs`). **Nothing here asks
//! this user's systemd for anything:** its programs are played too. Only on macOS the real launchd is asked, for jobs under
//! names of the test's own (`jobs.rs`).
//!
//! It needs the holder's program: `cargo build -p deckhand-holder`.
#![cfg(any(target_os = "macos", target_os = "linux"))]

mod core;
mod gives_way;
mod installs;
#[cfg(target_os = "macos")]
mod jobs;
mod launches;
mod logs;
mod rig;
mod stand_in;
#[cfg(target_os = "linux")]
mod steps;
mod trials;
#[cfg(target_os = "linux")]
mod units;

/// Each is a test, as `cargo nextest` runs it: in a process of its own.
type Tests = &'static [(&'static str, fn())];
const TESTS: &[Tests] = &[
    core::TESTS,
    #[cfg(target_os = "linux")]
    core::KILLED_AT_SOME_STEPS,
    installs::TESTS,
    launches::TESTS,
    logs::TESTS,
    trials::TESTS,
    gives_way::TESTS,
    #[cfg(target_os = "linux")]
    steps::TESTS,
    #[cfg(target_os = "linux")]
    units::TESTS,
    #[cfg(target_os = "macos")]
    jobs::TESTS,
];

/// Those that are too long for every day: `scripts/check-rust.sh long` runs them, as those of other programs that say
/// `#[ignore = "the same for long: …"]`.
const LONG: &[Tests] = &[
    core::LONG_ONES,
    #[cfg(target_os = "linux")]
    core::KILLED_AT_EACH_STEP,
    trials::LONG_ONES,
    gives_way::LONG_ONES,
    #[cfg(target_os = "linux")]
    steps::LONG_ONES,
];

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let words: Vec<_> = args.iter().map(String::as_str).collect();
    if let ["serve" | "hold" | "install" | "use-previous" | "launch" | "check" | "linger" | "tool" | "copy" | "remove" | "store" | "trial" | "log" | "is-killed" | "guard", ..] = &words[..] {
        stand_in::play(&words);
    }
    // as every test program is asked: `--list`, or for the tests with these words in their names, `--exact` for the names
    let has = |flag: &str| words.contains(&flag);
    let all = if has("--ignored") { LONG } else { TESTS }.iter().copied().flatten();
    if has("--list") {
        // (without `--ignored` it is asked for all, those too)
        let long = LONG.iter().copied().flatten().filter(|_| !has("--ignored"));
        all.chain(long).for_each(|(name, _)| println!("{name}: test"));
        return;
    }
    let wanted: Vec<_> = words.iter().filter(|word| !word.starts_with("--")).collect();
    let is_wanted = |name: &str| wanted.is_empty() || wanted.iter().any(|word| if has("--exact") { name == **word } else { name.contains(**word) });
    let tests: Vec<_> = all.filter(|(name, _)| is_wanted(name)).collect();
    assert!(!tests.is_empty(), "no test has such a name: {wanted:?}");
    for (name, test) in tests {
        test();
        println!("test {name} ... ok");
    }
}
