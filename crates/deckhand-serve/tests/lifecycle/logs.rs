//! What a core says of itself, in a process of its own: its output is what this is about.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Stdio;

use deckhand_core::engine::io::Log;
use deckhand_os::places;
use deckhand_serve::io::logs::{Logs, mistakes_say_where};

use crate::rig::Rig;

pub const TESTS: &[(&str, fn())] = &[("a_cores_words_are_in_its_log_and_no_word_of_the_users", a_cores_words_are_in_its_log_and_no_word_of_the_users)];

const LINES: usize = 1_200;
/// Its number in letters: what differs only in its numbers is the same sentence again.
fn sentence(n: usize) -> String {
    n.to_string().bytes().map(|digit| char::from(digit - b'0' + b'a')).collect()
}

/// The core that is played.
pub fn play(data: &Path, run: &Path) {
    mistakes_say_where();
    let mut logs = Logs::new(data, run);
    let theirs = "a line of the user's".to_owned();
    let _ = std::thread::spawn(move || panic!("{theirs}")).join();
    let _ = std::thread::spawn(|| panic!("a line of the program's")).join();
    for n in 0..LINES {
        logs.note(&format!("{}\n{}", sentence(n), "x".repeat(10_000)));
        logs.happened(format!("{{\"n\":{n},\"x\":\"{}\"}}", "x".repeat(10_000)).as_bytes());
    }
    eprintln!("the last word");
}

fn a_cores_words_are_in_its_log_and_no_word_of_the_users() {
    let rig = Rig::new();
    let place = places::prepare_run(&rig.run).unwrap();
    fs::create_dir_all(places::data_v2(&rig.data)).unwrap();
    let core = |log: Stdio| {
        let mut command = rig.command(&std::env::current_exe().unwrap(), &["log"]);
        command.arg("--run").arg(&rig.run).stderr(log).output().unwrap()
    };
    let read = |path: &Path| {
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600, "{}", path.display());
        fs::read_to_string(path).unwrap()
    };
    let is_whole = |text: &str| {
        let mistakes: Vec<_> = text.lines().filter(|line| line.contains(" Deckhand: a mistake at ")).collect();
        assert!(mistakes.len() == 2 && mistakes.iter().all(|line| line.contains("lifecycle/logs.rs:")), "{mistakes:?}");
        assert!(mistakes[1].ends_with(": a line of the program's") && !text.contains("of the user's"), "{mistakes:?}");
        let mut next = 0;
        for line in text.lines().filter_map(|line| Some(line.split_once("Z Deckhand: ")?.1)) {
            if let Some(missing) = line.strip_suffix(" lines are missing here, for nobody read them") {
                next += missing.parse::<usize>().unwrap();
            } else if let Some(n) = line.strip_suffix(&"x".repeat(10_000)) {
                assert_eq!(n.trim_end(), sentence(next), "each is one line, or was counted");
                next += 1;
            }
        }
        assert!(text.ends_with("the last word\n"));
        next
    };
    // whoever started it gave it another place for its words
    let elsewhere = core(Stdio::piped());
    // (it waits for nobody who reads more slowly than it writes)
    assert!(is_whole(&String::from_utf8(elsewhere.stderr).unwrap()) <= LINES);
    assert!(elsewhere.status.success() && !place.join("core.log").exists());
    // its own file, which gets too long
    let log = place.join("core.log");
    assert!(core(places::own_file(&log).unwrap().into()).status.success());
    let (old, new) = (read(&place.join("core.log.1")), read(&log));
    assert!(is_whole(&(old.clone() + &new)) == LINES && !old.contains("missing here"), "none is missing in a file");
    assert!(old.len() > 10 << 20 && old.len() < 11 << 20 && new.len() < 10 << 20, "{} and {}", old.len(), new.len());
    // both of them had something to say of what happened
    let commands = |name: &str| read(&places::data_v2(&rig.data).join(name));
    let lines = [commands("commands.log.2"), commands("commands.log.1"), commands("commands.log")].concat();
    let all: Vec<_> = lines.lines().map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap()["n"].as_u64().unwrap() as usize).collect();
    assert_eq!(all, (0..LINES).chain(0..LINES).collect::<Vec<_>>());
}
