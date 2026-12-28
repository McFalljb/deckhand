//! Linux: the core as this user's own unit, and programs in scopes of their own, so that ending one never ends another. The
//! holder is never in the core's unit: its sessions outlive the core.
//!
//! The unit is for the account's own data folder only, and it runs whatever core is `current`. Nobody here enables it, asks for
//! a password or uses `sudo`.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Instant;

use deckhand_files::read::read_own;
use deckhand_os::places::{self, Cores};

use super::Now;
use super::system::{System, V2};

/// The unit's text. An error: what can't be written in one.
///
/// `Restart`: the holder starts a core again that crashed, and this does it when no holder is there. Both start this same unit,
/// so there is one. The limit is for what those two do, and not for whoever asks for a core ([`start_unit`]). Not after 2, which is an argument that is wrong, and 3, which is another core that runs. `KillMode`: what the
/// core started ends when the core says so, not with it.
pub fn unit_text(core: &Path, run: &Path, data: &Path) -> Result<String, String> {
    if let Some(bad) = core.to_string_lossy().chars().find(|c| r#"$'"\"#.contains(*c)) {
        return Err(format!("systemd can't start {}, because of the {bad} in it", core.display()));
    }
    let [core, run, data] = [(core, false), (run, true), (data, true)].map(|(path, is_argument)| quoted(path, is_argument));
    Ok(format!(
        "# `deckhand-core-serve install` writes this file anew each time. Your own changes go into a file in {}.d/
[Unit]
Description=Deckhand core
StartLimitIntervalSec=60
StartLimitBurst=5

[Service]
Type=exec
ExecStart={} serve --run {} --data {}
Restart=on-failure
RestartSec=2
RestartPreventExitStatus=2 3
KillMode=process
",
        V2.unit, core?, run?, data?
    ))
}

/// One word of a command line in a unit. systemd replaces what begins with `%` everywhere, and with `$` in arguments.
fn quoted(path: &Path, is_argument: bool) -> Result<String, String> {
    let text = path.to_str().filter(|text| text.starts_with('/') && !text.contains(char::is_control));
    let text = text.ok_or_else(|| format!("{} can't be written in a systemd unit", path.display()))?;
    let text = text.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%");
    Ok(format!("\"{}\"", if is_argument { text.replace('$', "$$") } else { text }))
}

pub(crate) fn unit_path(system: &System, home: &Path) -> PathBuf {
    home.join(".config/systemd/user").join(system.names.unit)
}

pub(crate) fn text_for(run: &Path, data: &Path) -> Result<String, String> {
    unit_text(&Cores::of(data).program(places::CURRENT, places::CORE), run, data)
}

/// The unit is otherwise identical: the core starts its own holder, and follows the user's current choice.
pub(crate) const ACCEPT_LINKS: &str = "\n[Install]\nWantedBy=default.target\n";

/// Writes the unit and tells systemd. What a person should know of it, if anything: without a unit a core is started all the
/// same.
pub(crate) fn install_unit(system: &System, systemctl: &Path, data: &Path, until: Instant) -> Result<(), String> {
    let no_unit = |why: String| format!("{why}, so the core gets no systemd unit, and is started without one");
    let (home, run) = system.own(data).map_err(no_unit)?;
    let (path, mut text) = (unit_path(system, home), text_for(&run, data).map_err(no_unit)?);
    // A later install must not undo a receiver's startup, or create it for an ordinary install.
    if read_own(&path, 64 << 10).ok().flatten().is_some_and(|old| old.strip_suffix(ACCEPT_LINKS.as_bytes()) == Some(text.as_bytes())) {
        text.push_str(ACCEPT_LINKS);
    }
    let write = |text: &str| {
        std::fs::create_dir_all(path.parent().expect("it is in a folder")).map_err(|e| e.to_string())?;
        deckhand_files::write::write_atomic(&path, text.as_bytes(), 0o644, deckhand_files::write::Lasts::Crash).map_err(|e| e.to_string())
    };
    write(&text).map_err(|why| no_unit(format!("{} can't be written: {why}", path.display())))?;
    systemctl_user(system, systemctl, &["daemon-reload"], until).map(drop).map_err(|why| format!("systemd doesn't know the core's unit yet: {why}"))
}

/// Whether the unit is there as this version writes it, for these folders. One that somebody else wrote isn't touched.
pub(super) fn has_unit(system: &System, run: &Path, data: &Path) -> bool {
    let there = system.own(data).ok().and_then(|(home, _)| read_own(&unit_path(system, home), 64 << 10).ok()?);
    there.is_some_and(|there| text_for(run, data).is_ok_and(|text| text.as_bytes() == there.strip_suffix(ACCEPT_LINKS.as_bytes()).unwrap_or(&there)))
}

pub(crate) fn systemctl_user(system: &System, systemctl: &Path, words: &[&str], until: Instant) -> Result<String, String> {
    systemctl_until(system, systemctl, words, until, &|| false)
}

pub(crate) fn systemctl_until(system: &System, systemctl: &Path, words: &[&str], until: Instant, stop: &dyn Fn() -> bool) -> Result<String, String> {
    let words: Vec<&OsStr> = ["--user", "--no-ask-password"].iter().chain(words).map(OsStr::new).collect();
    system.ask_until(systemctl, &words, until, stop)
}

/// An error: systemd says that it didn't start it. If it did all the same, there is still one core. If it isn't started `again`
/// by itself, somebody wants a core, and gets one however many have crashed in the last minute.
pub(super) fn start_unit(system: &System, systemctl: &Path, again: bool, until: Instant) -> Result<(), String> {
    if !again {
        let _ = systemctl_user(system, systemctl, &["reset-failed", system.names.unit], until); // (it fails if there is nothing to forget)
    }
    systemctl_user(system, systemctl, &["start", system.names.unit], until).map(drop)
}

pub(super) fn now(system: &System, systemctl: &Path, until: Instant) -> Now {
    let Ok(said) = systemctl_user(system, systemctl, &["show", "--property=ActiveState,MainPID,ExecMainStatus", system.names.unit], until) else { return Now::Unknown };
    let value = |name: &str| said.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix('='));
    let number = |name: &str| value(name).and_then(|value| value.parse().ok()).filter(|number| *number != 0);
    match (value("ActiveState"), number("MainPID")) {
        (_, Some(pid)) => Now::Runs(pid),
        // (it is inactive after a clean end, and before the first start)
        (Some(state @ ("failed" | "inactive")), None) => Now::Ended { code: number("ExecMainStatus").or((state == "inactive").then_some(0)), how: format!("the unit is {state}") },
        _ => Now::Unknown, // it is about to be started, for the first time or again
    }
}

/// What comes before a program and its arguments, to have them in a scope with that name. `systemd-run` goes into the scope
/// itself and then becomes the program. An error: it would change one of these words.
pub(super) fn scope<'a>(name: &'a str, command: &[&'a OsStr]) -> Result<Vec<&'a OsStr>, String> {
    // (from version 254 on it replaces what begins with a $, and older ones don't know the word that forbids it)
    if let Some(word) = command.iter().find(|word| word.as_bytes().contains(&b'$')) {
        return Err(format!("systemd-run would change {}, because of the $ in it", word.display()));
    }
    Ok(["--user", "--scope", "--quiet", "--collect", "--unit", name, "--"].into_iter().map(OsStr::new).chain(command.iter().copied()).collect())
}

/// Whether this user's programs go on when they have logged out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Linger {
    On,
    Off,
    /// systemd's logind isn't there, and nobody knows what another one does.
    NoManager,
    /// What was said instead of an answer.
    Unknown(String),
}

/// What a person types to turn it on.
pub const LINGER_COMMAND: &str = "loginctl enable-linger";

pub fn linger(system: &System, loginctl: &Path, until: Instant) -> Linger {
    linger_until(system, loginctl, until, &|| false)
}
fn linger_until(system: &System, loginctl: &Path, until: Instant, stop: &dyn Fn() -> bool) -> Linger {
    let user = rustix::process::getuid().to_string();
    match system.ask_until(loginctl, &["show-user".as_ref(), user.as_ref(), "--property=Linger".as_ref()], until, stop) {
        Ok(said) if said.trim() == "Linger=yes" => Linger::On,
        Ok(said) if said.trim() == "Linger=no" => Linger::Off,
        Ok(said) => Linger::Unknown(format!("loginctl says {}", said.trim())),
        // logind only knows who is there, or lingers
        Err(why) if why.contains("is not logged in or lingering") => Linger::Off,
        Err(why) if !loginctl.is_file() || why.contains("not been booted with systemd") => Linger::NoManager,
        Err(why) => Linger::Unknown(why),
    }
}

/// The user wants it. The system allows it or refuses; nobody is asked for a password. What counts is how it is then. If it is
/// off, why that is.
pub fn enable_linger(system: &System, loginctl: &Path, until: Instant) -> (Linger, String) {
    enable_linger_until(system, loginctl, until, &|| false)
}
pub(crate) fn enable_linger_until(system: &System, loginctl: &Path, until: Instant, stop: &dyn Fn() -> bool) -> (Linger, String) {
    let before = linger_until(system, loginctl, until, stop);
    if matches!(before, Linger::On | Linger::NoManager) {
        return (before, String::new());
    }
    let done = system.ask_until(loginctl, &["--no-ask-password".as_ref(), "enable-linger".as_ref()], until, stop);
    let is_refusal = |why: &String| ["authentication required", "denied", "authorized"].iter().any(|word| why.contains(word));
    let why = match done {
        Ok(_) => "the system says that it is done, and it isn't".into(),
        Err(why) if is_refusal(&why) => format!("the system doesn't allow it without a password. Turn it on yourself: {LINGER_COMMAND} ({why})"),
        Err(why) => format!("it couldn't be turned on: {why}"),
    };
    (linger_until(system, loginctl, until, stop), why)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_comes_out_of_the_unit_as_it_was() {
        let text = unit_text(Path::new("/a b/100%/é"), Path::new("/run $HOME/%h"), Path::new("/d'$$\"q\"\\n")).unwrap();
        let line = text.lines().find(|line| line.starts_with("ExecStart=")).unwrap();
        assert_eq!(line, r#"ExecStart="/a b/100%%/é" serve --run "/run $$HOME/%%h" --data "/d'$$$$\"q\"\\n""#);
    }

    #[test]
    fn what_no_unit_can_say_is_refused() {
        let fine = Path::new("/x");
        for bad in ["relative", "/a\nExecStart=/bin/x", "/a\rb", "/a\0b"] {
            for paths in [[Path::new(bad), fine, fine], [fine, Path::new(bad), fine], [fine, fine, Path::new(bad)]] {
                assert!(unit_text(paths[0], paths[1], paths[2]).is_err(), "{bad:?}");
            }
        }
        assert!(unit_text(Path::new(OsStr::from_bytes(b"/a\xff")), fine, fine).is_err());
        for bad in ["/a$b", "/it's", "/\"q\"", "/a\\b"] {
            assert!(unit_text(Path::new(bad), fine, fine).is_err(), "systemd has no way to say {bad} there");
            unit_text(fine, Path::new(bad), Path::new(bad)).unwrap();
        }
        assert!(scope("s", &["/x".as_ref(), "/a$b".as_ref()]).is_err());
    }
}
