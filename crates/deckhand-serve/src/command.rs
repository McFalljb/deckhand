//! What `deckhand-core-serve` is asked for on its command line, read in one place, and what it says to that.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use deckhand_files::sqlite;
use deckhand_holder_wire::limits::WIRE;
use deckhand_os::{fd, lock, places, process};
use deckhand_protocol::version::PROTOCOL;
use deckhand_release::Target;

use crate::io::logs;
use crate::launch;
use crate::launch::system::{Manager, System};
use crate::launch::systemd::{self, Linger};
use crate::link::End;
use crate::serve;
use crate::versions::{self, Installed, VERSION};

pub const USAGE: &str = "usage: deckhand-core-serve install --data DIR           install this core and choose it
       deckhand-core-serve use-previous --data DIR      go back: from the core that is on trial to the current one, or from that to the
                                                        one before it. Again, and it is taken back. With --from VERSION: only if that
                                                        is still the one that would be left
       deckhand-core-serve launch --run DIR --data DIR  have a core run, which has its session holder.
                                                        With --again: nobody asked for it, the last one crashed
       deckhand-core-serve serve --run DIR --data DIR   be the core. If there is one already, it ends with 3. With --goes-on: a core
                                                        has become this one, and hands on its lock and its link to the holder
       deckhand-core-serve pair-hub --run DIR --data DIR  exchange public identities over SSH
       deckhand-core-serve check                        what this core is, as JSON
       deckhand-core-serve linger [--enable]            whether programs go on after a logout (Linux)";

#[derive(Debug, PartialEq, Eq)]
pub enum Wish {
    Install {
        data: PathBuf,
    },
    /// `from`: only if that version is the one that is left by it.
    UsePrevious {
        data: PathBuf,
        from: Option<String>,
    },
    /// `again`: the session holder does it by itself, since the last one crashed.
    Launch {
        again: bool,
        run: PathBuf,
        data: PathBuf,
    },
    /// `goes_on`: in the place of a core that was this process until now ([`crate::handover`]).
    Serve {
        goes_on: bool,
        run: PathBuf,
        data: PathBuf,
    },
    PairHub {
        run: PathBuf,
        data: PathBuf,
    },
    Check,
    Linger {
        enable: bool,
    },
}

impl Wish {
    /// `None`: that isn't how it is asked. Everything is said by name, once, and nothing is guessed.
    pub fn read(arguments: &[OsString]) -> Option<Self> {
        let (what, rest) = arguments.split_first()?;
        match (what.to_str()?, rest) {
            ("install", _) => folders(rest, ["--data"]).map(|[data]| Self::Install { data }),
            ("use-previous", [rest @ .., from, version]) if from == "--from" => {
                let from = version.to_str().filter(|version| places::is_version(version))?.to_owned();
                folders(rest, ["--data"]).map(|[data]| Self::UsePrevious { data, from: Some(from) })
            }
            ("use-previous", _) => folders(rest, ["--data"]).map(|[data]| Self::UsePrevious { data, from: None }),
            ("launch", [rest @ .., again]) if again == "--again" => folders(rest, ["--run", "--data"]).map(|[run, data]| Self::Launch { again: true, run, data }),
            ("launch", _) => folders(rest, ["--run", "--data"]).map(|[run, data]| Self::Launch { again: false, run, data }),
            ("serve", [rest @ .., goes_on]) if goes_on == "--goes-on" => folders(rest, ["--run", "--data"]).map(|[run, data]| Self::Serve { goes_on: true, run, data }),
            ("serve", _) => folders(rest, ["--run", "--data"]).map(|[run, data]| Self::Serve { goes_on: false, run, data }),
            ("pair-hub", _) => folders(rest, ["--run", "--data"]).map(|[run, data]| Self::PairHub { run, data }),
            ("check", []) => Some(Self::Check),
            ("linger", []) => Some(Self::Linger { enable: false }),
            ("linger", [enable]) if enable == "--enable" => Some(Self::Linger { enable: true }),
            _ => None,
        }
    }
}

/// `--name FOLDER` for each of the names, in any order. A folder is a whole path, without what makes one folder look like two:
/// it is compared with others.
fn folders<const N: usize>(arguments: &[OsString], names: [&str; N]) -> Option<[PathBuf; N]> {
    let (pairs, rest) = arguments.as_chunks::<2>();
    let value = |name: &str| pairs.iter().find(|[said, _]| said == name).map(|[_, folder]| Path::new(folder)).filter(|folder| folder.is_absolute());
    let all: Vec<PathBuf> = names.iter().filter_map(|name| Some(value(name)?.components().collect())).collect();
    (rest.is_empty() && pairs.len() == N).then_some(all)?.try_into().ok()
}

/// Does it, and says how it went by how it ends: 0, 1 with a sentence for a person, 2 if it was asked wrongly, or
/// [`lock::THERE_IS_ONE`].
pub fn obey(wish: &Wish, system: &System) -> ExitCode {
    let done = match wish {
        Wish::Install { data } => install(system, data).map(|installed| tell("install", &installed)),
        Wish::UsePrevious { data, from } => versions::use_previous(data, from.as_deref()).map(|installed| tell("use-previous", &installed)),
        Wish::Launch { again, run, data } => {
            process::reset_signals();
            process::ignore_broken_pipes(); // one of the system's programs may have ended before it was told anything
            let _ = fd::keep_inherited(); // without the list of what is open, whoever is started lets go of it by itself
            // A launch that hangs where nothing can wait for it, such as in a file system that has gone, ends all the same
            // SAFETY: a system call without conditions. Nobody inherits it.
            unsafe { libc::alarm(2 * system.limit.as_secs().max(1) as u32) };
            launch::launch(system, run, data, *again, Instant::now() + system.limit, &mut |line| {
                let _ = writeln!(std::io::stdout(), "{line}"); // (it goes on if nobody listens any more)
            })
        }
        Wish::Serve { goes_on, run, data } => match serve::serve(system, run, data, *goes_on) {
            Ok(End::ThereIsOne) => return ExitCode::from(lock::THERE_IS_ONE),
            Ok(End::Over) => Ok(()),
            // (whoever started it can have stopped reading, and it ends all the same)
            Err(why) => {
                logs::say(&format!("deckhand-core-serve serve: {why}"));
                return ExitCode::FAILURE;
            }
        },
        Wish::PairHub { run, data } => crate::machines::pair_hub(run, data).map_err(|why| why.problem().1.to_string()),
        Wish::Check => check(),
        Wish::Linger { enable } => linger(system, *enable),
    };
    let word = match wish {
        Wish::Install { .. } => "install",
        Wish::UsePrevious { .. } => "use-previous",
        Wish::Launch { .. } => "launch",
        Wish::Serve { .. } => "serve",
        Wish::PairHub { .. } => "pair-hub",
        Wish::Check => "check",
        Wish::Linger { .. } => "linger",
    };
    done.map_or_else(
        |why| {
            eprintln!("deckhand-core-serve {word}: {why}");
            ExitCode::FAILURE
        },
        |()| ExitCode::SUCCESS,
    )
}

fn install(system: &System, data: &Path) -> Result<Installed, String> {
    let program = std::env::current_exe().map_err(|e| format!("this program can't be found: {e}"))?;
    versions::install(system, data, &program)
}

/// Prints the path of that core's program. What a person should know is no output.
fn tell(word: &str, installed: &Installed) {
    installed.notes.iter().for_each(|note| eprintln!("deckhand-core-serve {word}: {note}"));
    println!("{}", installed.core.display());
}

/// For whoever wants to know before this core is started: another core that is about to give it its place
/// (`versions::trial::About`: **what is read there never changes**), or a release's checks.
fn check() -> Result<(), String> {
    let (sqlite, options) = sqlite::build().map_err(|e| format!("SQLite doesn't work: {e}"))?;
    let about = serde_json::json!({
        "version": VERSION,
        "target": Target::HERE.map(|target| target.to_string()),
        "protocol": PROTOCOL,
        "holder_wire": WIRE,
        "store": sqlite::rows::STEPS,
        "goes_on": true, // it knows `serve --goes-on`
        "sqlite": { "version": sqlite, "options": options },
    });
    println!("{about}");
    Ok(())
}

/// Prints `on`, `off` or `unknown`. If it was to be turned on and isn't: an error, and which of the reasons it is.
fn linger(system: &System, enable: bool) -> Result<(), String> {
    let Manager::Systemd { loginctl, .. } = &system.manager else { return Err("only Linux has that. On a Mac, Deckhand can start at login".into()) };
    let until = Instant::now() + system.limit;
    let (state, why_off) = if enable { systemd::enable_linger(system, loginctl, until) } else { (systemd::linger(system, loginctl, until), String::new()) };
    let (word, why) = match state {
        Linger::On => ("on", None),
        Linger::Off => ("off", Some(why_off)),
        Linger::NoManager => ("unknown", Some("there is no login manager here that has it (systemd's logind)".into())),
        Linger::Unknown(said) => ("unknown", Some(format!("it couldn't be found out: {said}"))),
    };
    println!("{word}");
    why.filter(|_| enable).map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(words: &str) -> Option<Wish> {
        Wish::read(&words.split_whitespace().map(OsString::from).collect::<Vec<_>>())
    }

    #[test]
    fn what_is_asked_for() {
        assert_eq!(read("install --data /d/"), Some(Wish::Install { data: "/d".into() }));
        for words in ["launch --run /r --data /d", "launch --data /d//. --run /r/"] {
            // (as text: a path with a slash at its end is equal to one without)
            let Some(Wish::Launch { again: false, run, data }) = read(words) else { panic!("{words}") };
            assert_eq!((run.to_str(), data.to_str()), (Some("/r"), Some("/d")));
        }
        assert_eq!(read("launch --run /r --data /d --again"), Some(Wish::Launch { again: true, run: "/r".into(), data: "/d".into() }));
        assert_eq!(read("pair-hub --run /r --data /d"), Some(Wish::PairHub { run: "/r".into(), data: "/d".into() }));
        assert_eq!(read("serve --run /r --data /d"), Some(Wish::Serve { goes_on: false, run: "/r".into(), data: "/d".into() }));
        // (this never changes: an older core says it to a newer one, and the other way round)
        assert_eq!(read("serve --run /r --data /d --goes-on"), Some(Wish::Serve { goes_on: true, run: "/r".into(), data: "/d".into() }));
        assert_eq!(read("use-previous --data /d"), Some(Wish::UsePrevious { data: "/d".into(), from: None }));
        assert_eq!(read("use-previous --data /d --from 1.0-0123456789ab"), Some(Wish::UsePrevious { data: "/d".into(), from: Some("1.0-0123456789ab".into()) }));
        assert_eq!((read("check"), read("linger"), read("linger --enable")), (Some(Wish::Check), Some(Wish::Linger { enable: false }), Some(Wish::Linger { enable: true })));
        for wrong in [
            "",
            "install",
            "install --data",
            "install --data d",
            "pair-hub --run /r --data /d --enable",
            "install --data /d --run /r",
            "install --data /d x",
            "use-previous",
            "use-previous --data /d --from",
            "use-previous --data /d --from 1.0",
            "launch --run /r",
            "launch --run /r --run /r",
            "launch --run /r --data /d --ready x",
            "launch --run /r --data /d /e",
            "launch --again",
            "serve --run /r --data /d --again",
            "check x",
            "linger --disable",
            "serve --data /d",
            "connect",
            "svc-run",
            "__detach",
        ] {
            assert_eq!(read(wrong), None, "{wrong}");
        }
    }
}
