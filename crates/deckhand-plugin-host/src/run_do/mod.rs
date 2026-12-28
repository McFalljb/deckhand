//! `deckhand do`: one script, for whoever calls it.
//!
//! - **Its rights are what was asked for and what its caller may do.** It speaks to the core with its caller's own token, so the core
//!   holds it to that. What `--cap` names is looked at here, before a command leaves: a command does it if a plugin with those
//!   capabilities may send it. The script reaches nothing but through here, so there is no way around it.
//! - **One JSON object on standard output, whatever happens:** `{"ok":true,"result":…}`, with the result as the script made it, or
//!   `{"ok":false,"error":"…"}`. What the script logs goes to standard error. It ends with 0, with 1 if the script failed or its
//!   result reached nobody, and with 2 if it was called wrongly and so never ran.
//! - **If nobody can tell whether a command was done, it says so and ends with 1**, whatever the script made of that. What the script
//!   returned stands beside it: `{"ok":false,"error":"…","result":…}`.
//! - The link to the core is made with the first command, so a script that only computes needs none.

use std::{
    collections::BTreeMap,
    ffi::OsString,
    io::{Write, stdout},
    ops::RangeInclusive,
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    process::ExitCode,
    thread,
    time::{Duration, Instant},
};

use deckhand_client::{Client, Fate, Place};
use deckhand_protocol::{
    authority::{self, Plugins},
    catalogue::{
        Own,
        given::{self, Edge, Named},
        help,
        names::Reader,
    },
    command::{Command, CommandName, agents::ImageData},
    error::{ErrorCode, Refusal},
    json::Typed,
    limits::SCRIPT_BYTES_MAX,
    plugin::PluginCapability,
};
use serde::Deserialize;
use serde_json::Value;

use crate::{
    ask::{Asked, StayedAway, version},
    log::Log,
    sandbox::{self, Budget, Host, NoReply},
    source,
};

const TIME_MS: RangeInclusive<u64> = 100..=600_000;
const MEMORY_MB: RangeInclusive<u64> = 1..=256;
const STEPS: RangeInclusive<u64> = 1000..=1_000_000_000;
const USUAL: [PluginCapability; 3] = [PluginCapability::Display, PluginCapability::ReadState, PluginCapability::Focus];
/// Flags of before, and what is said of each.
const BEFORE: [(&str, &str); 3] = [
    ("timeout", "`--timeout` is `--timeout-ms` now, in milliseconds."),
    ("max-mem-mb", "`--max-mem-mb` is `--max-memory-mb` now."),
    ("max-instructions", "`--max-instructions` is `--max-steps` now."),
];

/// Why there is no result.
#[derive(Debug, PartialEq)]
enum Wrong {
    Call(String),
    Script(String),
    /// The script got to its end, with this result.
    Unknown(String, String),
}

/// `words`: what stands after `do`.
pub fn run(words: &[OsString]) -> ExitCode {
    if words.first().is_some_and(|word| ["--help", "-h", "help"].iter().any(|help| word == help)) {
        return says(help::page(Named::Own(Own::Do), |_| true).trim_end(), 0);
    }
    // (a script can log so many bytes, so none of its lines is left out)
    let (log, written) = Log::open(sandbox::MAX_LOG_TOTAL);
    let ended = catch_unwind(AssertUnwindSafe(|| script(words, log)));
    written.wait();
    let (json, code) = told(ended);
    says(&json, code)
}
fn says(text: &str, code: u8) -> ExitCode {
    let mut out = stdout().lock();
    match writeln!(out, "{text}").and_then(|()| out.flush()) {
        Ok(()) => code.into(),
        Err(why) => {
            // (nobody may read that either)
            let (log, written) = Log::open(1);
            log.say(format!("deckhand do: its result reached nobody: {why}"));
            drop(log);
            written.wait();
            code.max(1).into()
        }
    }
}
fn told(ended: thread::Result<Result<String, Wrong>>) -> (String, u8) {
    let mut returned = String::new();
    let (why, code) = match ended {
        Ok(Ok(result)) => return (format!(r#"{{"ok":true,"result":{result}}}"#), 0),
        Ok(Err(Wrong::Unknown(why, result))) => {
            returned = format!(r#","result":{result}"#);
            (why, 1)
        }
        Ok(Err(Wrong::Script(why))) => (why, 1),
        Ok(Err(Wrong::Call(why))) => (why, 2),
        Err(_) => ("Deckhand made a mistake here. Standard error says which, and what the script did until then is done.".into(), 1),
    };
    (format!(r#"{{"ok":false,"error":{}{returned}}}"#, Value::from(why)), code)
}

fn script(words: &[OsString], log: Log) -> Result<String, Wrong> {
    let Call { file, may, budget, args } = Call::read(words).map_err(Wrong::Call)?;
    if file.ends_with(".lua") {
        return Err(Wrong::Call(format!("{file}: `deckhand do` runs JavaScript, and no Lua any more.")));
    }
    let source = source::read_file(Path::new(&file), SCRIPT_BYTES_MAX).map_err(Wrong::Call)?;
    let source = source::text(source).map_err(Wrong::Script)?;
    let mut desk = Desk { core: None, asked: Asked::default(), may, log };
    let ended = sandbox::run_script(&source, &file, &args, budget, &mut desk);
    match (ended, desk.asked.unanswered()) {
        (Ok(result), Some(StayedAway { command, fate, known })) if fate > Fate::Done => Err(Wrong::Unknown(format!("{command}: {known}"), result)),
        (Err(why), Some(StayedAway { command, known, .. })) if !why.contains(&known) => Err(Wrong::Script(format!("{why}\n{command}: {known}"))),
        (ended, _) => ended.map_err(Wrong::Script),
    }
}

#[derive(Debug)]
struct Call {
    file: String,
    may: Vec<PluginCapability>,
    budget: Budget,
    args: Vec<String>,
}
impl Call {
    fn read(words: &[OsString]) -> Result<Self, String> {
        let words = words.iter().map(|word| word.to_str().map(String::from).ok_or_else(|| format!("{} isn't UTF-8.", word.display()))).collect::<Result<Vec<_>, _>>()?;
        let mut is_value = false;
        for word in words.iter().take_while(|word| *word != "--") {
            let flag = word.strip_prefix("--").map(|flag| flag.split('=').next().unwrap_or_default());
            if let Some((_, now)) = BEFORE.iter().find(|(before, _)| Some(*before) == flag) {
                return Err((*now).into());
            }
            // (whoever types `-h` there wants to read, and not to have a script run)
            if flag.is_none() && !is_value && word.len() > 1 && word.starts_with('-') {
                return Err(format!("There is no flag {} here. What the script gets stands after `--`.", Value::from(word.as_str())));
            }
            is_value = flag.is_some() && !word.contains('=');
        }
        /// As `Own::Do` has them.
        #[derive(Deserialize)]
        struct Its {
            file: String,
            cap: Option<Vec<String>>,
            timeout_ms: Option<u64>,
            max_memory_mb: Option<u64>,
            max_steps: Option<u64>,
            #[serde(default)]
            script_args: Vec<String>,
        }
        let args = Own::Do.entry().args;
        let its = given::words(args, &words, &Shell).and_then(|given| given::values(args, given, &Shell)).map_err(|refusal| refusal.message().to_string())?;
        let its: Its = serde_json::from_value(its.into()).expect("each is of its kind");
        let within = |flag: &str, value: Option<u64>, may: RangeInclusive<u64>| match value {
            Some(value) if !may.contains(&value) => Err(format!("`--{flag}` is {} to {}, and not {value}.", may.start(), may.end())),
            value => Ok(value),
        };
        let usual = Budget::default();
        let budget = Budget {
            time: within("timeout-ms", its.timeout_ms, TIME_MS)?.map_or(usual.time, Duration::from_millis),
            memory_bytes: within("max-memory-mb", its.max_memory_mb, MEMORY_MB)?.map_or(usual.memory_bytes, |mb| (mb as usize) << 20),
            steps: within("max-steps", its.max_steps, STEPS)?.unwrap_or(usual.steps),
        };
        let may = its.cap.map_or(Ok(USUAL.into()), |cap| cap.iter().map(|word| capability(word)).collect::<Result<_, _>>())?;
        Ok(Self { file: its.file, may, budget, args: its.script_args })
    }
}

fn word(capability: PluginCapability) -> String {
    Typed::of(&capability).text().trim_matches('"').into()
}
/// Programs that report their end, and services, are for a plugin that goes on.
fn for_scripts() -> impl Iterator<Item = PluginCapability> {
    PluginCapability::ALL.iter().copied().filter(|it| !matches!(it, PluginCapability::Exec | PluginCapability::Service | PluginCapability::UiOverride))
}
fn capability(named: &str) -> Result<PluginCapability, String> {
    let there = || for_scripts().map(word).collect::<Vec<_>>().join(", ");
    for_scripts().find(|it| word(*it) == named).ok_or_else(|| format!("`--cap` takes {}, and not {}.", there(), Value::from(named)))
}

/// The line that `do` was called with. Its only path is the script's, and that is from the folder that this program is in.
struct Shell;
impl Edge for Shell {
    fn reader(&self) -> Reader<'_> {
        Reader::Line
    }
    fn whole(&self, path: &str) -> Result<String, String> {
        Ok(path.into())
    }
    fn input(&self) -> Result<String, String> {
        Err("`do` takes nothing from standard input.".into())
    }
    fn picture(&self, _: &str) -> Result<ImageData, String> {
        Err("`do` takes no picture.".into())
    }
    fn folder(&self, _: &str) -> Result<BTreeMap<String, String>, String> {
        Err("`do` takes no folder.".into())
    }
}

/// The core and the log, as the script reaches them.
struct Desk {
    core: Option<Client>,
    asked: Asked,
    may: Vec<PluginCapability>,
    log: Log,
}
/// Whether a command leaves here.
fn lets(may: &[PluginCapability], command: CommandName) -> Result<(), Refusal> {
    let refused = |why| Err(Refusal::new(ErrorCode::GivenLess, why));
    match authority::row(command).plugins {
        plugins if plugins.lets(may) => Ok(()),
        Plugins::With(capability) if for_scripts().any(|it| it == capability) => refused(format!("`{command}` needs `--cap {}`, and this script runs without it.", word(capability))),
        _ => refused(format!("No `--cap` lets a script use `{command}`.")),
    }
}
impl Host for Desk {
    fn call(&mut self, command: Command, until: Instant) -> Result<String, NoReply> {
        lets(&self.may, command.name())?;
        let core = match &mut self.core {
            Some(core) => Ok(core),
            none => Place::of_this_program(version()).and_then(|place| Client::connect(place, until)).map(|core| none.insert(core)),
        };
        self.asked.ask(core, command, until)
    }
    fn log(&mut self, line: &str) {
        self.log.say(line.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What stands in the catalogue is what is done here.
    #[test]
    fn its_help_says_what_there_is() {
        let args = Own::Do.entry().args;
        let about = |name: &str| args.iter().find(|arg| arg.name == name).unwrap_or_else(|| panic!("{name}")).about;
        let named: Vec<_> = about("cap").split('`').skip(1).step_by(2).map(capability).collect();
        assert_eq!(named, for_scripts().map(Ok).collect::<Vec<_>>());
        assert_eq!(named[..3], USUAL.map(Ok), "`the first three`");
        for (name, range) in [("timeout_ms", TIME_MS), ("max_memory_mb", MEMORY_MB), ("max_steps", STEPS)] {
            assert!(about(name).ends_with(&format!(": {} to {}", range.start(), range.end())), "{}", about(name));
        }
        for (before, now) in BEFORE {
            let flag = now.split('`').nth(3).unwrap().trim_start_matches("--").replace('-', "_");
            assert!(args.iter().any(|arg| arg.name == flag) && !args.iter().any(|arg| arg.name == before.replace('-', "_")), "{now}");
        }
    }

    #[test]
    fn a_mistake_of_deckhands_gives_an_object_too() {
        let (json, code) = told(catch_unwind(|| panic!("a mistake")));
        assert!(code == 1 && serde_json::from_str::<Value>(&json).unwrap()["error"].as_str().unwrap().contains("Standard error says which"), "{json}");
    }
}
