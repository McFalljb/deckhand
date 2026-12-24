//! A log: lines at the end of a file of ours. One that is too long becomes an old one, `<name>.1`, and the oldest goes.
//!
//! Whoever is killed can leave a last line without its end, and a full disk can too. The next line begins a new one, so that
//! only the broken one is lost to whoever reads the file.

use std::ffi::OsString;
use std::fmt;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::places;

#[derive(Debug)]
pub struct Log {
    path: PathBuf,
    /// In bytes. The line that comes after that begins a new file.
    most: u64,
    /// How many old ones are kept.
    old: u32,
    /// Whether what this process says on its output, and those that it starts, goes there too: a panic for one.
    has_output: bool,
    /// `None`: it couldn't be written to. The next line tries again.
    file: Option<File>,
}

impl Log {
    pub fn new(path: PathBuf, most: u64, old: u32) -> Self {
        Self::open_as(Self { path, most, old, has_output: false, file: None })
    }
    /// The same, and it takes this process's output and error output.
    pub fn with_output(path: PathBuf, most: u64, old: u32) -> Self {
        Self::open_as(Self { path, most, old, has_output: true, file: None })
    }
    fn open_as(mut log: Self) -> Self {
        log.open();
        log
    }

    fn open(&mut self) {
        self.file = places::own_file(&self.path).ok();
        let Some(file) = &mut self.file else { return };
        if self.has_output {
            let _ = rustix::stdio::dup2_stdout(&*file).and_then(|()| rustix::stdio::dup2_stderr(&*file));
        }
        let mut last = *b"\n";
        if file.seek(SeekFrom::End(-1)).is_ok() && file.read_exact(&mut last).is_ok() && last != *b"\n" {
            let _ = file.write_all(b"\n");
        }
    }

    /// One line, whose end is put there. In one write, so that lines of two processes don't mix. Whether it is in the file.
    #[must_use]
    pub fn add(&mut self, line: &[u8]) -> bool {
        debug_assert!(!line.contains(&b'\n'), "a line is one line");
        self.make_room();
        let is_written = self.file.as_mut().is_some_and(|file| file.write_all(&[line, b"\n"].concat()).is_ok());
        if !is_written {
            self.file = None;
        }
        is_written
    }

    /// Also if somebody else moved it or took it away.
    fn make_room(&mut self) {
        let Some(ours) = self.file.as_ref().and_then(|file| file.metadata().ok()) else { return self.open() };
        let is_there = self.path.symlink_metadata().is_ok_and(|it| (it.dev(), it.ino()) == (ours.dev(), ours.ino()));
        if is_there && ours.len() < self.most {
            return;
        }
        if is_there {
            for n in (1..=self.old).rev() {
                let _ = std::fs::rename(old(&self.path, n - 1), old(&self.path, n));
            }
        }
        self.open();
    }
}

/// The name that it has when `n` newer ones were begun.
fn old(path: &Path, n: u32) -> PathBuf {
    let mut name = OsString::from(path);
    if n > 0 {
        name.push(format!(".{n}"));
    }
    name.into()
}

/// Seconds since 1970, which are written as `2026-12-24T07:15:00Z`.
#[derive(Clone, Copy, Debug)]
pub struct Stamp(u64);

impl Stamp {
    pub fn now() -> Self {
        Self(SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs())
    }
}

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
            (1_794_502_201, "2026-11-12T16:50:01Z"),
            (1_798_761_599, "2026-12-31T23:59:59Z"),
            (4_107_542_400, "2100-03-01T00:00:00Z"),
        ] {
            assert_eq!(Stamp(seconds).to_string(), text);
        }
    }

    #[test]
    fn a_line_that_was_broken_off_stays_one_of_its_own() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.log");
        for (left, kept) in [("whole\nbroken o", "whole\nbroken o\n"), ("whole\n", "whole\n"), ("", "")] {
            std::fs::write(&path, left).unwrap();
            assert!(Log::new(path.clone(), 100, 1).add(b"the next"));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), format!("{kept}the next\n"));
        }
    }

    /// No line is lost while the files change, and there are never more than so many, each hardly longer than it may be.
    #[test]
    fn a_long_one_becomes_an_old_one() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.log");
        let mut log = Log::new(path.clone(), 100, 2);
        for n in 10..60 {
            assert!(log.add(format!("line {n}").as_bytes()));
        }
        let read = |n| std::fs::read_to_string(old(&path, n)).unwrap();
        let all: Vec<_> = [read(2), read(1), read(0)].concat().lines().map(str::to_owned).collect();
        // (13 lines of 8 bytes are the first that are more than 100)
        assert_eq!(all, (60 - all.len()..60).map(|n| format!("line {n}")).collect::<Vec<_>>());
        assert_eq!((read(2).lines().count(), read(1).lines().count(), std::fs::read_dir(folder.path()).unwrap().count()), (13, 13, 3));
        // somebody else took it away
        std::fs::remove_file(&path).unwrap();
        assert!(log.add(b"another") && read(0) == "another\n" && read(1).lines().count() == 13);
    }
}
