//! The holder's log, `<run>/v2/holder.log`: a line for what happened, at most two files of a megabyte. What the holder
//! and its helpers say on their error output goes there too, a panic for one.

use std::collections::VecDeque;
use std::fmt;
use std::io::Write;
use std::path::Path;

use deckhand_os::log::{self, Stamp};

#[derive(Debug)]
pub(crate) struct Log {
    file: log::Log,
    pending: VecDeque<String>,
}

impl Log {
    pub fn new(folder: &Path) -> Self {
        Self { file: log::Log::with_output(folder.join("holder.log"), 1 << 20, 1), pending: VecDeque::new() }
    }

    /// The writer's stdout is its startup acknowledgement pipe, not a log destination.
    pub(super) fn for_writer(folder: &Path) -> Self {
        Self { file: log::Log::new(folder.join("holder.log"), 1 << 20, 1), pending: VecDeque::new() }
    }

    pub(super) fn flush(&mut self) -> bool {
        while self.pending.front().is_some_and(|old| self.file.add(old.as_bytes())) {
            self.pending.pop_front();
        }
        self.pending.is_empty()
    }

    pub fn say(&mut self, line: fmt::Arguments<'_>) {
        let line = format!("{} deckhand-core[{}]: {}", Stamp::now(), std::process::id(), line.to_string().replace('\n', " "));
        // stderr can be the very same full disk. Keep the most recent diagnostics until a write works.
        if !self.flush() || !self.file.add(line.as_bytes()) {
            let _ = writeln!(std::io::stderr(), "{line}");
            if self.pending.len() == 16 {
                self.pending.pop_front();
            }
            self.pending.push_back(line[..line.floor_char_boundary(4096)].to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_space_keeps_the_last_diagnostics_until_the_next_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing/holder.log");
        let mut holder = Log::for_writer(path.parent().unwrap());
        for n in 0..18 {
            holder.say(format_args!("writer failure {n}"));
        }
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        holder.say(format_args!("space available"));
        holder.say(format_args!("next"));
        let saved = std::fs::read_to_string(path).unwrap();
        let lines = saved.lines().map(|line| line.split_once(": ").unwrap().1).collect::<Vec<_>>();
        let wanted = (2..18).map(|n| format!("writer failure {n}")).chain(["space available".into(), "next".into()]).collect::<Vec<_>>();
        assert_eq!(lines, wanted);
    }
}
