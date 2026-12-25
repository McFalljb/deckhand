//! The holder as a program, on the real system: started, talked to and upgraded as Deckhand does it, by a core and with
//! children that are this same program. What the holder decides is tested without a system (`tests/logic`); here it is
//! whether the system does what the holder believes.
//!
//! Each test has a holder of its own, in a folder of its own. `rig.rs` ends all of it.
#![cfg(any(target_os = "macos", target_os = "linux"))]

mod agent;
mod children;
mod core;
#[path = "../guard/mod.rs"]
mod guard;
mod kills;
mod life;
mod links;
#[cfg(target_os = "macos")]
mod relaunches;
mod rig;
mod services;
mod stand_in;
mod system;
mod takers;
mod upgrades;

/// Each is a test, as `cargo nextest` runs it: in a process of its own.
type Tests = &'static [(&'static str, fn())];
const TESTS: &[Tests] = &[
    children::TESTS,
    services::TESTS,
    links::TESTS,
    life::TESTS,
    upgrades::TESTS,
    kills::TESTS,
    system::TESTS,
    takers::TESTS,
    #[cfg(target_os = "macos")]
    relaunches::TESTS,
];

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let words: Vec<_> = args.iter().map(String::as_str).collect();
    match &words[..] {
        ["agent", words @ ..] => agent::main(words),
        ["window", socket, wish] => stand_in::window(socket, wish),
        #[cfg(target_os = "macos")]
        ["successor", socket, claims] => relaunches::successor(socket, claims),
        ["guard"] => return guard::main(guard::end_all),
        ["is-killed"] => life::is_killed(),
        ["launch", ..] => stand_in::core(&words),
        ["hold", ..] => stand_in::holder(&words),
        _ => {}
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
