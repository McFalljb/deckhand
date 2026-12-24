//! The holder's log, `<run>/v2/holder.log`: a line for what happened, at most two files of a megabyte. What the holder
//! and its helpers say on their error output goes there too, a panic for one.
//!
//! A holder that is killed can leave a last line without its end. The next one begins a new line, and whoever reads the file
//! has to live with a broken one.

use std::fmt;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Then it becomes `holder.log.1`, and a new one is begun.
const MOST: u64 = 1 << 20;

#[derive(Debug)]
pub(crate) struct Log {
    path: PathBuf,
    /// `None`: it can't be written, and lines go to the error output.
    file: Option<File>,
}

impl Log {
    pub fn new(folder: &Path) -> Self {
        let mut log = Self { path: folder.join("holder.log"), file: None };
        log.open();
        log
    }

    fn open(&mut self) {
        // through no link, and nothing but a file, which can't hold us up
        let open = || File::options().read(true).append(true).create(true).mode(0o600).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(&self.path);
        self.file = open().ok().filter(|f| f.metadata().is_ok_and(|about| about.is_file()));
        let Some(file) = &mut self.file else { return };
        let _ = rustix::stdio::dup2_stdout(&*file).and_then(|()| rustix::stdio::dup2_stderr(&*file));
        let mut last = *b"\n";
        if file.seek(SeekFrom::End(-1)).is_ok() && file.read_exact(&mut last).is_ok() && last != *b"\n" {
            let _ = file.write_all(b"\n");
        }
    }

    pub fn say(&mut self, line: fmt::Arguments<'_>) {
        self.make_room();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        // in one write, so that lines of two processes don't mix
        let line = format!("{} deckhand-core[{}]: {}\n", Stamp(now), std::process::id(), line.to_string().replace('\n', " "));
        let written = self.file.as_mut().is_some_and(|file| file.write_all(line.as_bytes()).is_ok());
        if !written {
            let _ = std::io::stderr().write_all(line.as_bytes());
        }
    }

    /// Also if somebody else moved it or took it away.
    fn make_room(&mut self) {
        let Some(ours) = self.file.as_ref().and_then(|f| f.metadata().ok()) else { return self.open() };
        let is_there = self.path.symlink_metadata().is_ok_and(|it| (it.dev(), it.ino()) == (ours.dev(), ours.ino()));
        if is_there && ours.len() < MOST {
            return;
        }
        if is_there {
            let _ = std::fs::rename(&self.path, self.path.with_extension("log.1"));
        }
        self.open();
    }
}

/// Seconds since 1970 as `2026-12-24T07:15:00Z`.
struct Stamp(u64);

impl fmt::Display for Stamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (days, seconds) = (self.0 / 86_400, self.0 % 86_400);
        // Years that begin in March end with the day that isn't always there; 400 of them have 146,097 days
        let days = days + 719_468;
        let (era, day) = (days / 146_097, days % 146_097);
        let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
        let day = day - (365 * year + year / 4 - year / 100);
        let month = (5 * day + 2) / 153;
        let (day, month) = (day - (153 * month + 2) / 5 + 1, if month < 10 { month + 3 } else { month - 9 });
        let year = era * 400 + year + u64::from(month <= 2);
        write!(f, "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", seconds / 3_600, seconds / 60 % 60, seconds % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_says_when() {
        for (seconds, text) in [
            (0, "1970-01-01T00:00:00Z"),
            (951_782_399, "2000-02-28T23:59:59Z"),
            (951_782_400, "2000-02-29T00:00:00Z"),
            (1_798_761_599, "2026-12-31T23:59:59Z"),
            (4_107_542_400, "2100-03-01T00:00:00Z"),
        ] {
            assert_eq!(Stamp(seconds).to_string(), text);
        }
    }

    #[test]
    fn a_line_that_was_broken_off_stays_one_of_its_own() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("holder.log");
        for (left, kept) in [("whole\nbroken o", "whole\nbroken o\n"), ("whole\n", "whole\n"), ("", "")] {
            std::fs::write(&path, left).unwrap();
            Log::new(folder.path()).say(format_args!("the next"));
            let text = std::fs::read_to_string(&path).unwrap();
            let next = text.strip_prefix(kept).unwrap_or_else(|| panic!("{text:?}"));
            assert!(next.starts_with("20") && next.ends_with("]: the next\n") && next.lines().count() == 1, "{text:?}");
        }
    }
}
