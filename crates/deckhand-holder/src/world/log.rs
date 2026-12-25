//! The holder's log, `<run>/v2/holder.log`: a line for what happened, at most two files of a megabyte. What the holder
//! and its helpers say on their error output goes there too, a panic for one.

use std::fmt;
use std::io::Write;
use std::path::Path;

use deckhand_os::log::{self, Stamp};

#[derive(Debug)]
pub(crate) struct Log(log::Log);

impl Log {
    pub fn new(folder: &Path) -> Self {
        Self(log::Log::with_output(folder.join("holder.log"), 1 << 20, 1))
    }

    pub fn say(&mut self, line: fmt::Arguments<'_>) {
        let line = format!("{} deckhand-core[{}]: {}", Stamp::now(), std::process::id(), line.to_string().replace('\n', " "));
        if !self.0.add(line.as_bytes()) {
            let _ = writeln!(std::io::stderr(), "{line}");
        }
    }
}
