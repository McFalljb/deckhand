//! The core's two logs. `core.log`, in the runtime folder, is what the core says of itself. `commands.log`, in the data folder,
//! has every event in a line of JSON. **Nothing secret is in either, and no text of the user's:** the engine sees to that in
//! what it says, and [`mistakes_say_where`] in what a panic says.

use std::{
    fs::File,
    io::Write,
    os::{fd::AsFd, unix::fs::MetadataExt},
    panic::{self, PanicHookInfo},
    path::Path,
};

use deckhand_core::engine::io;
use deckhand_os::{
    log::{Log, Stamp},
    places,
};

/// Of both: a longer one becomes an old one, of which two are kept.
const MOST: u64 = 10 << 20;
const OLD: u32 = 2;

pub struct Logs {
    /// `None`: whoever started this core has its words somewhere else, like systemd's journal, or a terminal.
    core: Option<Log>,
    commands: Log,
}

impl Logs {
    /// Whoever starts a core gives it `core.log` as its error output. Then this takes the file over.
    pub fn new(data: &Path, run: &Path) -> Self {
        let core = places::run_v2(run).join("core.log");
        let output = std::io::stderr().as_fd().try_clone_to_owned().and_then(|output| File::from(output).metadata());
        let is_ours = output.is_ok_and(|output| core.symlink_metadata().is_ok_and(|log| (log.dev(), log.ino()) == (output.dev(), output.ino())));
        Self { core: is_ours.then(|| Log::with_output(core, MOST, OLD)), commands: Log::new(places::data_v2(data).join("commands.log"), MOST, OLD) }
    }
}

impl io::Log for Logs {
    fn note(&mut self, line: &str) {
        let line = format!("{} Deckhand: {}", Stamp::now(), line.replace('\n', " "));
        if !self.core.as_mut().is_some_and(|log| log.add(line.as_bytes())) {
            let _ = writeln!(std::io::stderr(), "{line}");
        }
    }
    fn happened(&mut self, line: &[u8]) {
        // (nothing waits for it, and what comes later is more useful than a second try)
        let _ = self.commands.add(line);
    }
}

/// For the whole program, once, before anything can go wrong: a panic says in the log where it was, and what it says itself
/// only if that is in the program's text. Anything else was made from what the program had in its hands.
pub fn mistakes_say_where() {
    panic::set_hook(Box::new(|info| {
        let _ = std::io::stderr().write_all(mistake(info).as_bytes());
    }));
}
fn mistake(info: &PanicHookInfo<'_>) -> String {
    let place = info.location().map(ToString::to_string).unwrap_or_default();
    let words = info.payload().downcast_ref::<&'static str>().map_or(String::new(), |words| format!(": {}", words.replace('\n', " ")));
    format!("{} Deckhand: a mistake at {place}{words}\n", Stamp::now())
}
