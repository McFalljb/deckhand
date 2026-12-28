//! Real installs, launches and sessions. Like lifecycle we replace only the system (no user's account or service manager).
#![cfg(any(target_os = "macos", target_os = "linux"))]

// The lifecycle executable plays many parts. Compile its modules here too, but register only the whole-system tests.
#[path = "../lifecycle/core.rs"]
pub mod core;
#[path = "../lifecycle/gives_way.rs"]
pub mod gives_way;
#[path = "../lifecycle/installs.rs"]
pub mod installs;
#[cfg(target_os = "macos")]
#[path = "../lifecycle/jobs.rs"]
pub mod jobs;
#[path = "../lifecycle/logs.rs"]
pub mod logs;
#[path = "../lifecycle/rig.rs"]
pub mod rig;
#[path = "../lifecycle/stand_in.rs"]
pub mod stand_in;
#[cfg(target_os = "linux")]
#[path = "../lifecycle/steps.rs"]
pub mod steps;
#[path = "../lifecycle/trials.rs"]
pub mod trials;
#[cfg(target_os = "linux")]
#[path = "../lifecycle/units.rs"]
pub mod units;

mod everything;
mod record;
mod updates;

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let words: Vec<_> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["writer", root, key] => return record::writer(root, key.parse().unwrap()),
        ["check"] => {
            let program = std::env::current_exe().unwrap().canonicalize().unwrap();
            let data = program.ancestors().find(|p| p.ends_with("v2/core")).unwrap().ancestors().nth(2).unwrap();
            assert_eq!(deckhand_serve::command::obey(&deckhand_serve::command::Wish::Check, &stand_in::system(data)), std::process::ExitCode::SUCCESS);
            return;
        }
        ["guard"] => stand_in::play(&words),
        ["serve" | "install" | "launch" | "use-previous", ..] => {
            let data = std::path::Path::new(words[words.iter().position(|s| *s == "--data").unwrap() + 1]);
            let root = data.parent().unwrap();
            // SAFETY: the first lines of this single-threaded test executable, before the real core starts workers.
            unsafe {
                std::env::set_var("HOME", root.join("home"));
                std::env::set_var("TMPDIR", root);
                std::env::set_var("XDG_RUNTIME_DIR", data.join("run"));
            }
            stand_in::play(&words)
        }
        _ => {}
    }
    if words.contains(&"--ignored") {
        return;
    }
    let mut ran = false;
    for &(name, run) in updates::TESTS {
        if words.contains(&"--list") {
            println!("{name}: test");
        } else if words.iter().all(|s| s.starts_with('-')) || words.contains(&name) {
            run();
            ran = true;
            println!("test {name} ... ok");
        }
    }
    assert!(ran || words.contains(&"--list"), "no such test: {words:?}");
}
